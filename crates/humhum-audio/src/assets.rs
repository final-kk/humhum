use crate::error::AudioError;
use humhum_compiler::CompiledAudioClip;
use humhum_schema::diagnostics::TrackIssue;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct AudioClipBuffer {
    pub sample_rate: u32,
    pub left: Vec<f32>,
    pub right: Vec<f32>,
}

impl AudioClipBuffer {
    #[must_use]
    pub fn len(&self) -> usize {
        self.left.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.left.is_empty()
    }
}

mod source;
pub(crate) mod sampler;
mod warp;
mod stream;
use source::Source;
pub use stream::StreamStats;
use stream::{Region, Streaming};

#[derive(Debug, Clone)]
enum Prepared {
    Small(Arc<AudioClipBuffer>),
    Large(Arc<Source>),
}
#[derive(Debug, Clone)]
enum PlaybackAsset {
    Small(Arc<AudioClipBuffer>),
    Stream(usize),
}

/// Published on the control thread and read without file access by the audio graph.
#[derive(Debug, Clone, Default)]
pub struct AudioAssetSnapshot {
    pub(crate) banks:HashMap<humhum_schema::TrackId,Arc<sampler::Bank>>,
    clips: Vec<(String, PlaybackAsset)>,
    streams: Option<Arc<Streaming>>,
    issues: Vec<TrackIssue>,
}

impl AudioAssetSnapshot {
    pub fn track_issues(&self) -> &[TrackIssue] {
        &self.issues
    }

    fn asset(&self, path: &str) -> Option<&PlaybackAsset> {
        self.clips
            .binary_search_by(|(p, _)| p.as_str().cmp(path))
            .ok()
            .and_then(|i| self.clips.get(i))
            .map(|(_, asset)| asset)
    }

    pub fn find(&self, file_path: &str) -> Option<&AudioClipBuffer> {
        match self.asset(file_path) {
            Some(PlaybackAsset::Small(buf)) => Some(buf),
            _ => None,
        }
    }

    pub(crate) fn visit(
        &self,
        path: &str,
        start: u64,
        count: usize,
        mut read: impl FnMut(usize, &[f32], &[f32]),
    ) {
        match self.asset(path) {
            Some(PlaybackAsset::Small(buf)) => {
                let start = (start.min(buf.len() as u64)) as usize;
                let end = start.saturating_add(count).min(buf.len());
                if let (Some(left), Some(right)) =
                    (buf.left.get(start..end), buf.right.get(start..end))
                {
                    read(0, left, right);
                }
            }
            Some(PlaybackAsset::Stream(id)) => {
                if let Some(streams) = &self.streams {
                    streams.visit(*id, start, count, read);
                }
            }
            None => {}
        }
    }
    pub(crate) fn note_position(&self, start: u64) {
        if let Some(s) = &self.streams {
            s.note_position(start);
        }
    }
    pub(crate) fn begin_render_block(&self) {
        if let Some(streams) = &self.streams { streams.begin_render_block(); }
    }
    pub(crate) fn stream_position(&self) -> u64 {
        self.streams.as_ref().map_or(0, |s| s.position())
    }
    pub(crate) fn prepare_seek(&self, start: u64) -> Result<(), AudioError> {
        self.streams
            .as_ref()
            .map_or(Ok(()), |s| s.prepare_seek(start))
    }
    pub fn set_loop(&self, start: Option<u64>) -> Result<(), AudioError> {
        self.streams.as_ref().map_or(Ok(()), |s| s.set_loop(start))
    }
    pub fn prime(&self, start: u64) -> Result<(), AudioError> {
        self.streams.as_ref().map_or(Ok(()), |s| s.prime(start))
    }
    pub fn streaming_stats(&self) -> Option<StreamStats> {
        self.streams.as_ref().map(|s| s.stats())
    }
    pub(crate) fn reader_lifetime(&self) -> Option<std::sync::Weak<()>> {
        self.streams.as_ref().map(|stream| stream.readers_open())
    }
    pub(crate) fn prepare_rebind(&self, previous: &Self) -> Result<(), AudioError> {
        if let (Some(next), Some(old)) = (&self.streams, &previous.streams) {
            next.prepare_rebind(old)?;
        }
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct AudioAssetCache {
    banks:HashMap<humhum_schema::TrackId,CachedBank>,
    cache: HashMap<(String, u32), Prepared>,
    stream: std::sync::Weak<Streaming>,
}

#[derive(Debug)]
struct CachedBank {
    config:humhum_schema::creation::SampleInstrument,
    stamps:Vec<(u64,std::time::SystemTime)>,
    rate:u32,
    bank:Arc<sampler::Bank>,
}

impl AudioAssetCache {
    pub fn prepare_plan(&mut self,plan:&humhum_compiler::CompiledPlan,realtime:bool)->Result<AudioAssetSnapshot,AudioError> {
        self.prepare_plan_with_policy(plan, realtime, false)
    }

    pub fn prepare_live_plan(&mut self, plan: &humhum_compiler::CompiledPlan) -> Result<AudioAssetSnapshot, AudioError> {
        self.prepare_plan_with_policy(plan, true, true)
    }

    fn prepare_plan_with_policy(&mut self, plan: &humhum_compiler::CompiledPlan, realtime: bool, allow_asset_errors: bool) -> Result<AudioAssetSnapshot, AudioError> {
        let mut assets = self.prepare(&plan.audio_clips, plan.sample_rate, realtime, allow_asset_errors)?;
        for node in &plan.nodes {
            let humhum_compiler::CompiledNodeKind::Sampler { track_id, config, .. } = &node.kind else { continue };
            match self.prepare_bank(*track_id, config, plan.sample_rate) {
                Ok(bank) => { assets.banks.insert(*track_id, bank); }
                Err(error) if allow_asset_errors => assets.issues.push(TrackIssue {
                    track_id: Some(*track_id),
                    code: "sampler_load_failed".into(),
                    label: "Sampler".into(),
                    message: error.to_string(),
                }),
                Err(error) => return Err(error),
            }
        }
        self.banks.retain(|id,_|assets.banks.contains_key(id));
        Ok(assets)
    }

    fn prepare_bank(&mut self, track_id: humhum_schema::TrackId, config: &humhum_schema::creation::SampleInstrument, rate: u32) -> Result<Arc<sampler::Bank>, AudioError> {
        let stamps = config.zones.iter().map(|zone| {
            let metadata = std::fs::metadata(&zone.file_path)
                .map_err(|error| AudioError::Asset(format!("{}: {error}", zone.file_path)))?;
            Ok((metadata.len(), metadata.modified()?))
        }).collect::<Result<Vec<_>, AudioError>>()?;
        if let Some(cached) = self.banks.get(&track_id)
            && cached.config == *config && cached.rate == rate && cached.stamps == stamps
        {
            return Ok(Arc::clone(&cached.bank));
        }
        let bank = Arc::new(sampler::Bank::load(config, rate)?);
        self.banks.insert(track_id, CachedBank { config: config.clone(), stamps, rate, bank: Arc::clone(&bank) });
        Ok(bank)
    }
    pub fn decoded(&self, path: &str, rate: u32) -> Option<Arc<AudioClipBuffer>> {
        match self.cache.get(&(path.to_owned(), rate)) {
            Some(Prepared::Small(buffer)) => Some(Arc::clone(buffer)),
            _ => None,
        }
    }

    pub fn streaming_stats(&self) -> Option<StreamStats> {
        self.stream.upgrade().map(|s| s.stats())
    }

    pub fn prepare_snapshot(
        &mut self,
        clips: &[CompiledAudioClip],
        rate: u32,
    ) -> Result<AudioAssetSnapshot, AudioError> {
        self.prepare(clips, rate, true, false)
    }
    pub fn prepare_offline(
        &mut self,
        clips: &[CompiledAudioClip],
        rate: u32,
    ) -> Result<AudioAssetSnapshot, AudioError> {
        self.prepare(clips, rate, false, false)
    }

    fn prepare(
        &mut self,
        clips: &[CompiledAudioClip],
        rate: u32,
        realtime: bool,
        allow_asset_errors: bool,
    ) -> Result<AudioAssetSnapshot, AudioError> {
        const SMALL_FRAMES: u64 = 262_144;
        const SMALL_BUDGET: u64 = 4_194_304;
        let mut entries = std::collections::BTreeMap::new();
        let mut sources = Vec::new();
        let mut regions = Vec::new();
        let mut budget = SMALL_BUDGET;
        let mut keep = std::collections::HashSet::new();
        let mut issues = Vec::new();
        for clip in clips {
            let result = (|| -> Result<(), AudioError> {
            let key = if clip.warp.is_some() {
                use sha2::{Digest,Sha256};
                let mut hash=Sha256::new();
                std::io::copy(&mut std::fs::File::open(&clip.file_path)?, &mut hash)?;
                (format!("{}:{:x}",clip.asset_key(),hash.finalize()),rate)
            } else { (clip.file_path.clone(), rate) };
            keep.insert(key.clone());
            let asset = match entries.entry(clip.asset_key().to_owned()) {
                std::collections::btree_map::Entry::Occupied(slot) => slot.into_mut(),
                std::collections::btree_map::Entry::Vacant(slot) => {
                    let path = Path::new(&clip.file_path);
                    let (_, _, duration) = audio_file_info(path)?;
                    let frames = clip.warp.as_ref().and_then(|w|w.points.last().map(|p|p.1))
                        .unwrap_or_else(||(duration * f64::from(rate)).ceil() as u64);
                    let small = frames <= SMALL_FRAMES && frames <= budget;
                    let prepared = match self.cache.get(&key) {
                        Some(prepared) if matches!(prepared, Prepared::Small(_)) == small => {
                            prepared.clone()
                        }
                        _ => {
                            let prepared = if let Some(warp)=&clip.warp {
                                let src=warp::render(path,rate,warp)?;
                                if small {
                                    let buffer=src.reader()?.page(&src,rate,0,frames as usize)?;
                                    Prepared::Small(Arc::new(buffer))
                                } else {Prepared::Large(Arc::new(src))}
                            } else if small {
                                Prepared::Small(Arc::new(load_audio_stereo(path, Some(rate))?))
                            } else {
                                Prepared::Large(Arc::new(Source::open(path)?))
                            };
                            self.cache.insert(key, prepared.clone());
                            prepared
                        }
                    };
                    if small {
                        budget -= frames;
                    }
                    slot.insert(match prepared {
                        Prepared::Small(buf) => PlaybackAsset::Small(buf),
                        Prepared::Large(src) => {
                            let id = sources.len();
                            sources.push(src);
                            PlaybackAsset::Stream(id)
                        }
                    })
                }
            };
            if let PlaybackAsset::Stream(id) = asset {
                regions.push(Region {
                    asset: *id,
                    start: clip.start_sample,
                    end: clip.end_sample,
                    trim: clip.trim_start_samples,
                });
            }
            Ok(())
            })();
            if let Err(error) = result {
                if !allow_asset_errors {
                    return Err(error);
                }
                issues.push(TrackIssue {
                    track_id: Some(clip.track_id),
                    code: "audio_clip_load_failed".into(),
                    label: Path::new(&clip.file_path).file_name().map_or_else(|| clip.file_path.clone(), |name| name.to_string_lossy().into_owned()),
                    message: error.to_string(),
                });
            }
        }
        self.cache.retain(|key, _| keep.contains(key));
        let streams = if sources.is_empty() {
            None
        } else {
            Some(Arc::new(Streaming::new(sources, regions, rate, realtime)?))
        };
        self.stream = streams
            .as_ref()
            .map_or_else(std::sync::Weak::new, Arc::downgrade);
        Ok(AudioAssetSnapshot {
            banks:HashMap::new(),
            clips: entries.into_iter().collect(),
            streams,
            issues,
        })
    }
}

pub fn load_audio_stereo(path: &Path, target_sr: Option<u32>) -> Result<AudioClipBuffer, AudioError> {
    let source = match path.extension().and_then(std::ffi::OsStr::to_str) {
        Some(extension) if extension.eq_ignore_ascii_case("flac") => decode_flac(path),
        _ => decode_wav(path),
    }.map_err(|error| AudioError::Asset(format!("{}: {error}", path.display())))?;
    let target = target_sr.unwrap_or(source.sample_rate);
    if source.sample_rate == target || source.len() < 2 {
        return Ok(source);
    }
    let ratio = f64::from(source.sample_rate) / f64::from(target);
    let frames = source.len();
    let out_frames = ((frames as f64) / ratio).ceil() as usize;
    let mut left = Vec::with_capacity(out_frames);
    let mut right = Vec::with_capacity(out_frames);
    for index in 0..out_frames {
        let position = index as f64 * ratio;
        let near = (position.floor() as usize).min(frames - 1);
        let far = (near + 1).min(frames - 1);
        let fraction = (position - near as f64) as f32;
        left.push(source.left[near] + (source.left[far] - source.left[near]) * fraction);
        right.push(source.right[near] + (source.right[far] - source.right[near]) * fraction);
    }
    Ok(AudioClipBuffer { sample_rate: target, left, right })
}

pub fn audio_file_info(path: &Path) -> Result<(u32, u32, f64), AudioError> {
    let (channels, rate, frames) = if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("flac")) {
        let mut reader = claxon::FlacReader::open(path).map_err(|error| AudioError::Asset(error.to_string()))?;
        let info = reader.streaminfo();
        let frames = match info.samples {
            Some(count) => count,
            None => reader.samples().try_fold(0_u64, |n, sample| sample.map(|_| n + 1))
                .map_err(|error| AudioError::Asset(error.to_string()))? / u64::from(info.channels.max(1)),
        };
        (info.channels, info.sample_rate, frames)
    } else {
        let reader = hound::WavReader::open(path)?;
        let spec = reader.spec();
        (u32::from(spec.channels), spec.sample_rate, u64::from(reader.duration()))
    };
    if channels == 0 || rate == 0 {
        return Err(AudioError::Asset(format!("invalid audio stream in {}", path.display())));
    }
    Ok((channels, rate, frames as f64 / f64::from(rate)))
}

/// Control-thread waveform query. Only the requested bins are held in memory.
pub fn source_extrema(path: &Path, start: u64, count: u64, bins: usize) -> Result<Vec<[f32; 2]>, AudioError> {
    if count == 0 || !(1..=4096).contains(&bins) { return Err(AudioError::Asset("invalid waveform range".into())); }
    let size = (bins as u64).min(count) as usize;
    let mut extrema = vec![[f32::INFINITY, f32::NEG_INFINITY]; size];
    let mut add = |frame: u64, value: f32| {
        let bin = ((u128::from(frame) * size as u128) / u128::from(count)) as usize;
        let value = if value.is_finite() { value } else { 0.0 };
        extrema[bin][0] = extrema[bin][0].min(value);
        extrema[bin][1] = extrema[bin][1].max(value);
    };
    visit_source(path,start,count,&mut add)?;
    if extrema.iter().any(|pair| !pair[0].is_finite()) { return Err(AudioError::Asset("truncated source waveform".into())); }
    Ok(extrema)
}

/// Read time-mapped waveform bins in a single pass, including deliberately empty bins.
pub fn source_peaks(path: &Path, edges: &[u64]) -> Result<Vec<f32>, AudioError> {
    if edges.len() < 2 || edges.windows(2).any(|w| w[1] < w[0]) {
        return Err(AudioError::Asset("invalid waveform edges".into()));
    }
    let start = edges[0];
    let count = edges[edges.len() - 1] - start;
    let mut peaks = vec![0.0_f32; edges.len() - 1];
    if count > 0 {
        let mut bin = 0;
        visit_source(path, start, count, &mut |i, sample| {
            let frame = start + i;
            while bin + 1 < edges.len() && frame >= edges[bin + 1] {
                bin += 1;
            }
            if let Some(peak) = peaks.get_mut(bin) {
                *peak = peak.max(sample.abs()).min(1.0);
            }
        })?;
    }
    Ok(peaks)
}

fn visit_source(
    path: &Path,
    start: u64,
    count: u64,
    add: &mut impl FnMut(u64, f32),
) -> Result<(), AudioError> {
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("flac"))
    {
        let mut reader =
            claxon::FlacReader::open(path).map_err(|e| AudioError::Asset(e.to_string()))?;
        let info = reader.streaminfo();
        let scale = 2_f32.powi(info.bits_per_sample as i32 - 1);
        for (index, value) in reader.samples().enumerate() {
            let sample = value.map_err(|e| AudioError::Asset(e.to_string()))?;
            let frame = index as u64 / u64::from(info.channels);
            if frame < start {
                continue;
            }
            if frame - start >= count {
                break;
            }
            add(frame - start, sample as f32 / scale);
        }
    } else {
        let mut reader = hound::WavReader::open(path)?;
        let spec = reader.spec();
        reader.seek(
            start
                .try_into()
                .map_err(|_| AudioError::Asset("WAV seek exceeds RIFF limits".into()))?,
        )?;
        let channels = u64::from(spec.channels);
        let sample_count = count
            .checked_mul(channels)
            .ok_or_else(|| AudioError::Asset("waveform range too large".into()))?;
        match spec.sample_format {
            hound::SampleFormat::Int => {
                let mut samples = reader.samples::<i32>();
                let scale = 2_f32.powi(i32::from(spec.bits_per_sample) - 1);
                for i in 0..sample_count {
                    let sample = samples
                        .next()
                        .ok_or_else(|| AudioError::Asset("truncated WAV".into()))??;
                    add(i / channels, sample as f32 / scale);
                }
            }
            hound::SampleFormat::Float => {
                let mut samples = reader.samples::<f32>();
                for i in 0..sample_count {
                    let sample = samples
                        .next()
                        .ok_or_else(|| AudioError::Asset("truncated WAV".into()))??;
                    add(i / channels, sample);
                }
            }
        }
    }
    Ok(())
}

fn decode_wav(path: &Path) -> Result<AudioClipBuffer, AudioError> {
    let mut reader = hound::WavReader::open(path)?;
    let spec = reader.spec();
    let channels = spec.channels.max(1) as usize;

    let interleaved: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader
            .samples::<f32>()
            .collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let max_val = (1_i64 << (spec.bits_per_sample.saturating_sub(1))) as f32;
            reader
                .samples::<i32>()
                .map(|sample| sample.map(|value| value as f32 / max_val.max(1.0)))
                .collect::<Result<_, _>>()?
        }
    };

    Ok(deinterleave(&interleaved, spec.sample_rate, channels))
}

fn decode_flac(path: &Path) -> Result<AudioClipBuffer, AudioError> {
    let mut reader = claxon::FlacReader::open(path).map_err(|error| AudioError::Asset(error.to_string()))?;
    let info = reader.streaminfo();
    let denominator = (1_u64 << info.bits_per_sample.saturating_sub(1)) as f32;
    let interleaved = reader.samples().map(|sample| sample.map(|value| value as f32 / denominator))
        .collect::<Result<Vec<_>, _>>().map_err(|error| AudioError::Asset(error.to_string()))?;
    Ok(deinterleave(&interleaved, info.sample_rate, info.channels as usize))
}

fn deinterleave(interleaved: &[f32], sample_rate: u32, channels: usize) -> AudioClipBuffer {
    let frames = interleaved.len() / channels;
    let mut left = Vec::with_capacity(frames);
    let mut right = Vec::with_capacity(frames);
    for f in 0..frames {
        let base = f * channels;
        let l = interleaved[base];
        let r = if channels >= 2 { interleaved[base + 1] } else { l };
        left.push(l);
        right.push(r);
    }

    AudioClipBuffer { sample_rate, left, right }
}
