use super::{
    local::{SourceAttachment, audio_attachment},
    render_audio,
};
use hound::{SampleFormat, WavReader, WavSpec, WavWriter};
use humhum_api::HumhumClient;
use humhum_schema::{
    ProjectState,
    agent::{ListenArgs, ListenSample},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    io::{Cursor, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

// Leave space for the protocol envelope, labels and base64 padding.
const REQUEST_PCM: u64 = 13_500_000;
const MAX_TRANSFER_PCM: u64 = 96 * 1024 * 1024;
const MAX_SCRATCH_PCM: u64 = 1024 * 1024 * 1024;
const MAX_SAFE_INDEX: u64 = 9_007_199_254_740_991;

mod matching;

enum Audio {
    File(PathBuf),
    Attachment(PathBuf),
    Project(Uuid, Option<humhum_schema::BeatRange>),
}

#[derive(Clone, Copy, Default)]
struct Window {
    start: Option<f64>,
    end: Option<f64>,
    tail: Option<f64>,
    gain_db: f64,
}

impl Window {
    fn frames(self, frames: u32, rate: u32) -> Result<(u32, u32), String> {
        let frame = |s: f64| (s * f64::from(rate)).round() as u32;
        if [self.start, self.end, self.tail]
            .into_iter()
            .flatten()
            .any(|s| !s.is_finite() || s < 0.)
            || self.tail.is_some() && (self.start.is_some() || self.end.is_some())
        {
            return Err("请用有效的非负秒数，last_seconds 与起止秒数不能混用。".into());
        }
        let start = self.tail.map_or_else(
            || frame(self.start.unwrap_or(0.)),
            |t| frames.saturating_sub(frame(t)),
        );
        let end = self.end.map_or(frames, |t| frame(t).min(frames));
        if end <= start {
            return Err("选取的听辨时间范围为空或超出音频长度。".into());
        }
        Ok((start, end))
    }

    fn label(self) -> String {
        if let Some(t) = self.tail {
            return format!(" · 末尾 {t}s");
        }
        if self.start.is_none() && self.end.is_none() {
            return String::new();
        }
        format!(
            " · {}s–{}",
            self.start.unwrap_or(0.),
            self.end.map_or("结束".into(), |n| format!("{n}s"))
        )
    }
}

struct Part {
    start: f64,
    end: f64,
    wav: Vec<u8>,
}

pub(super) struct EncodedSample {
    pub metadata: Value,
    pub wav: Vec<u8>,
}

// The sidecar normally removes these files as soon as it reads them. Keep a
// host guard for cancellation during encoding, a stale approval or a lost pipe.
pub(super) struct Transfer {
    session: PathBuf,
    relative: String,
    count: usize,
}

impl Transfer {
    fn write(storage: &Path, input: &mut Value, samples: Vec<EncodedSample>) -> Result<Self, String> {
        let session = storage.parent().ok_or("缺少会话目录。")?;
        let root = humhum_paths::ensure_directory(session, "listen-renders").map_err(|e| e.to_string())?;
        let id = Uuid::new_v4();
        let name = format!("listen-{id}");
        let folder = root.join(&name);
        fs::create_dir(&folder).map_err(|e| e.to_string())?;
        let mut guard = Self {
            session: session.to_owned(),
            relative: format!("listen-renders/{name}"),
            count: 0,
        };
        let mut windows = Vec::with_capacity(samples.len());
        for EncodedSample { mut metadata, wav } in samples {
            let path = humhum_paths::resolve_under(&folder, &format!("{}.wav", guard.count))
                .map_err(|e| e.to_string())?;
            let mut file = fs::File::create_new(path).map_err(|e| e.to_string())?;
            guard.count += 1;
            file.write_all(&wav).map_err(|e| e.to_string())?;
            metadata["sha256"] = json!(format!("{:x}", Sha256::digest(&wav)));
            windows.push(metadata);
        }
        input["transferId"] = json!(id);
        input["samples"] = Value::Array(windows);
        Ok(guard)
    }
}

impl Drop for Transfer {
    fn drop(&mut self) {
        let Ok(folder) = humhum_paths::resolve_under(&self.session, &self.relative) else { return };
        if !folder.is_dir() { return; }
        for n in 0..self.count {
            if let Ok(path) = humhum_paths::resolve_under(&folder, &format!("{n}.wav")) {
                let _ = fs::remove_file(path);
            }
        }
        let _ = fs::remove_dir(folder);
    }
}

struct Sample {
    id: Uuid,
    index: i64,
    name: String,
    audio: Audio,
    window: Window,
}

pub(super) struct Listening {
    transcription:bool,
    query: String,
    blind: bool,
    comparison: bool,
    match_loudness: bool,
    samples: Vec<Sample>,
}

pub(super) fn project_asset_name(project: &ProjectState, id: Uuid) -> Option<&str> {
    if id == project.id {
        return Some("工程混音");
    }
    if let Some(section) = project
        .global
        .sections
        .iter()
        .find(|section| section.id.as_uuid() == id)
    {
        return Some(&section.name);
    }
    project.tracks.iter().find_map(|track| {
        if track.id.as_uuid() == id {
            return Some(track.name.as_str());
        }
        track
            .clips
            .iter()
            .find(|clip| clip.id.as_uuid() == id)
            .map(|clip| clip.name.as_str())
    })
}

fn number_samples(samples: Vec<ListenSample>) -> Result<Vec<(i64, ListenSample)>, String> {
    let mut reserved = HashSet::with_capacity(samples.len());
    for sample in &samples {
        if let Some(index) = sample.index
            && (index.unsigned_abs() > MAX_SAFE_INDEX || !reserved.insert(index))
        {
            return Err(format!(
                "请为听辨样本 {} 使用独立且有效的整数 index（收到 {}）。",
                sample.id, index
            ));
        }
    }

    let mut next_index = 1;
    let numbered = samples
        .into_iter()
        .map(|sample| {
            let index = sample.index.unwrap_or_else(|| {
                while reserved.contains(&next_index) {
                    next_index += 1;
                }
                let index = next_index;
                next_index += 1;
                index
            });
            (index, sample)
        })
        .collect();
    Ok(numbered)
}

fn reference_stem(storage: &Path, id: Uuid) -> Result<Option<PathBuf>, String> {
    let Some(session) = storage.parent() else {return Ok(None)};
    let mut path = session.to_path_buf();
    for part in ["sources", "stems", &format!("{id}.wav")] {
        path.push(part);
        if !path.try_exists().map_err(|e| e.to_string())? { return Ok(None); }
        humhum_paths::reject_link(&path).map_err(|e| e.to_string())?;
    }
    Ok(Some(path))
}

impl Listening {
    pub(super) fn only_attachments(&self) -> bool {
        self.samples.iter().all(|sample| matches!(sample.audio, Audio::Attachment(_)))
    }

    pub(super) async fn prepare(
        storage_root: &std::path::Path,
        client: &mut HumhumClient,
        storage: &Path,
        attachment_directory: &Path,
        attachments: &[SourceAttachment],
        args: ListenArgs,
    ) -> Result<Self, String> {
        if (!args.transcription && args.query.trim().is_empty()) || args.samples.is_empty() {
            return Err("请提供听辨问题和至少一段音频。".into());
        }
        let comparison = args.samples.len()>1 && !args.independent;
        if args.match_loudness==Some(true) && !comparison {
            return Err("等响比较需要至少两个同组候选。".into());
        }
        let indexed_samples = number_samples(args.samples)?;
        let mut project = None;
        let mut samples = Vec::with_capacity(indexed_samples.len());
        for (index, sample) in indexed_samples {
            let error = |message| format!("片段 {}（{}）：{message}", index, sample.id);
            let (name, audio) = if let Some(attachment) =
                audio_attachment(attachment_directory, attachments, sample.id).await.map_err(error)?
            {
                (attachment.1.to_owned(), Audio::Attachment(attachment.0))
            } else if let Some(path) = reference_stem(storage, sample.id).map_err(error)? {
                ("参考资料分离片段".to_owned(), Audio::Attachment(path))
            } else if let Some(path)=super::precision::audio(storage_root,sample.id)? {
                ("局部候选".into(),Audio::File(path))
            } else if let Some((path, name)) = render_audio::find_asset(storage, sample.id)
                .await
                .map_err(error)?
            {
                (name, Audio::File(path))
            } else if let Some((path, name)) =
                super::media::artifact_audio_path(storage_root, sample.id)
            {
                (name, Audio::File(path))
            } else {
                let state = match &project {
                    Some(state) => state,
                    None => {
                        let response = client
                            .get_project_state()
                            .await
                            .map_err(|e| error(e.to_string()))?;
                        project.insert(response.state)
                    }
                };
                let name = project_asset_name(state, sample.id).ok_or_else(|| {
                    error("找不到所选音频。请使用会话资料、工程或渲染回执中可见的 ID。".into())
                })?;
                let range = match (sample.bars, sample.beats) {
                    (None, None) => None,
                    (Some(bars), None) => {
                        Some(render_audio::bar_range(&state.global.time_signatures, bars).map_err(error)?)
                    }
                    (None, Some([start_beat, end_beat]))
                        if start_beat >= 0.0 && end_beat > start_beat =>
                    {
                        Some(humhum_schema::BeatRange {
                            start_beat,
                            end_beat,
                        })
                    }
                    _ => return Err(error("请指定一组有效的工程小节或拍位。".into())),
                };
                let label = range.map_or_else(
                    || name.to_owned(),
                    |r| format!("{name} · {}–{} 拍", r.start_beat, r.end_beat),
                );
                (label, Audio::Project(sample.id, range))
            };
            if (sample.bars.is_some() || sample.beats.is_some())
                && (matches!(audio, Audio::File(_) | Audio::Attachment(_))
                    || sample.start_seconds.is_some()
                    || sample.end_seconds.is_some()
                    || sample.last_seconds.is_some())
            {
                return Err(error(
                    "小节或拍位只适用于当前工程素材，不能与秒数混用。已渲染文件请使用秒数。".into(),
                ));
            }
            let gain_db = sample.gain_db.unwrap_or(0.0);
            if !gain_db.is_finite() || gain_db > 0.0 {
                return Err(error("电平匹配只允许非正增益。".into()));
            }
            samples.push(Sample {
                id: sample.id,
                index,
                name: match sample.label.filter(|label| !label.trim().is_empty()) {
                    Some(label) => format!("{label} ({name})"),
                    None => name,
                },
                audio,
                window: Window {
                    start: sample.start_seconds,
                    end: sample.end_seconds,
                    tail: sample.last_seconds,
                    gain_db,
                },
            });
        }
        Ok(Self {
            transcription:args.transcription,
            query: if args.transcription {"逐段独立听写能辨认的歌词。用片段内时间标出听不清的字，不猜测或补全。".into()}else{args.query},
            blind: args.blind||args.transcription,
            comparison,
            match_loudness: comparison && args.match_loudness.unwrap_or(true),
            samples,
        })
    }

    pub(super) fn review(&self) -> Vec<Value> {
        self.samples
            .iter()
            .map(|sample| json!({ "summary": format!("片段 {} · {}{}", sample.index, sample.name, sample.window.label()) }))
            .collect()
    }

    // Keep binary data out of the sidecar protocol. A content block must remain one window.
    pub(super) async fn decision_files(self, client:&mut HumhumClient, storage:&Path) -> Result<Vec<PathBuf>,String> {
        let mut remaining = MAX_TRANSFER_PCM;
        let mut files = Vec::new();
        for sample in self.samples {
            let mut parts = sample.encode(client,storage,remaining).await?;
            if parts.len()!=1 { return Err("判断输入过长，请缩短单个音频窗口。".into()); }
            let part = parts.remove(0);
            remaining = remaining.checked_sub(part.wav.len() as u64).ok_or("判断音频过大")?;
            let path = storage.join(format!("{}.wav",Uuid::new_v4()));
            tokio::fs::write(&path,part.wav).await.map_err(|e|e.to_string())?;
            files.push(path);
        }
        Ok(files)
    }

    pub(super) async fn transfer(
        self,
        client: &mut HumhumClient,
        storage: &Path,
    ) -> Result<(Value, Transfer), String> {
        let mut input = json!({
            "query": self.query, "transcription": self.transcription, "comparison": self.comparison
        });
        let samples = self.encode(client, storage).await?;
        let storage = storage.to_owned();
        tokio::task::spawn_blocking(move || {
            let guard = Transfer::write(&storage, &mut input, samples)?;
            Ok((input, guard))
        }).await.map_err(|e| e.to_string())?
    }

    pub(super) async fn encode(
        self,
        client: &mut HumhumClient,
        storage: &Path,
    ) -> Result<Vec<EncodedSample>, String> {
        let mut remaining = MAX_TRANSFER_PCM;
        let mut parts_for_group = Vec::with_capacity(self.samples.len());
        for sample in self.samples {
            let parts = sample.encode(client, storage, remaining).await?;
            if self.comparison && parts.len()!=1 {
                return Err("比较组过长。请对所有候选使用相同的较短时间窗。".into());
            }
            for part in parts {
                remaining -= part.wav.len() as u64;
                parts_for_group.push((sample.id, sample.index, sample.name.clone(), match sample.audio {Audio::Project(_,r)=>(true,r),_=>(false,None)},part));
            }
        }
        let matching = self.match_loudness;
        tokio::task::spawn_blocking(move || {
            let levels = if matching {
                parts_for_group.iter().map(|(_,_,_,_,p)| matching::level(&p.wav)).collect::<Result<Vec<_>,_>>()?
            } else { Vec::new() };
            let target = levels.iter().copied().reduce(f32::min);
            let mut samples = Vec::new();
            for (i,(id,index,name,(live,range),mut part)) in parts_for_group.into_iter().enumerate() {
                let gain = if let Some(target)=target {
                    Some(matching::attenuate(&mut part.wav,levels[i],target)?)
                } else { None };
                let metadata = json!({
                    "id":id,"liveProject":live, "start":part.start, "end":part.end, "range":range,
                    "matchGainDb":gain, "inputLufs":levels.get(i), "targetLufs":target,
                    "index": index, "label":if self.blind { format!("{:.3}–{:.3}s",part.start,part.end) } else {format!("{name} · {:.3}–{:.3}s",part.start,part.end)},
                });
                samples.push(EncodedSample { metadata, wav: part.wav });
            }
            Ok::<_,String>(samples)
        }).await.map_err(|e|e.to_string())?
    }
}

impl Sample {
    async fn encode(
        &self,
        client: &mut HumhumClient,
        storage: &Path,
        remaining: u64,
    ) -> Result<Vec<Part>, String> {
        let result = match &self.audio {
            Audio::File(path) | Audio::Attachment(path) => read_audio(path.clone(), remaining, self.window).await,
            Audio::Project(id, range) => {
                let directory = render_audio::ScratchRender::new(storage)
                    .await
                    .map_err(|e| self.error(e))?;
                let path = directory.path().join("audio.wav");
                let destination = path
                    .to_str()
                    .ok_or_else(|| self.error("无法表示音频输出路径。"))?;
                client
                    .render_audition_range(&id.to_string(), *range, destination, MAX_SCRATCH_PCM)
                    .await
                    .map_err(|e| self.error(e.to_string()))?;
                read_audio(path, remaining, self.window).await
            }
        };
        result.map_err(|e| self.error(e))
    }

    fn error(&self, message: impl std::fmt::Display) -> String {
        format!("片段 {}（{}）：{message}", self.index, self.id)
    }
}

pub(super) fn supported_wav(spec: WavSpec) -> bool {
    matches!(spec.channels, 1 | 2)
        && spec.sample_rate > 0
        && match spec.sample_format {
            SampleFormat::Int => matches!(spec.bits_per_sample, 8 | 16 | 24 | 32),
            SampleFormat::Float => spec.bits_per_sample == 32,
        }
}

async fn read_audio(path: PathBuf, remaining: u64, window: Window) -> Result<Vec<Part>, String> {
    tokio::task::spawn_blocking(move || encode_wav(&path, remaining, window))
        .await
        .map_err(|error| error.to_string())?
}

fn encode_wav(path: &Path, remaining: u64, window: Window) -> Result<Vec<Part>, String> {
    let mut source = WavReader::open(path).map_err(|e| format!("无法读取 WAV：{e}"))?;
    let spec = source.spec();
    if !supported_wav(spec) || source.duration() == 0 {
        return Err("需要可读取的单声道或立体声 PCM/float WAV。".into());
    }
    let (start, end) = window.frames(source.duration(), spec.sample_rate)?;
    let bytes_per_frame = u64::from(spec.channels) * 2;
    let max_frames = ((REQUEST_PCM - 44) / bytes_per_frame) as u32;
    // Share two seconds at internal boundaries so transients are heard in context.
    let overlap = spec.sample_rate.saturating_mul(2).min(max_frames / 4);
    let count = 1
        + (end - start)
            .saturating_sub(max_frames)
            .div_ceil(max_frames - overlap);
    let total = u64::from(end - start) + u64::from(count - 1) * u64::from(overlap);
    let per_part = total.div_ceil(u64::from(count)) as u32;
    let size = total * bytes_per_frame + u64::from(count) * 44;
    if size > remaining {
        return Err(
            "选区超过本地音频传输预算，请指定 start_seconds/end_seconds 或 last_seconds。".into(),
        );
    }

    let gain = 10_f64.powf(window.gain_db / 20.0);
    let mut parts = Vec::with_capacity(count as usize);
    let mut offset = start;
    while offset < end {
        source.seek(offset).map_err(|e| e.to_string())?;
        let frames = (end - offset).min(per_part);
        let count = u64::from(frames) * u64::from(spec.channels);
        let mut buffer = Cursor::new(Vec::with_capacity((count * 2 + 44) as usize));
        let format = WavSpec {
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
            ..spec
        };
        let mut output = WavWriter::new(&mut buffer, format).map_err(|e| e.to_string())?;
        let quantize = |amplitude: f64| (amplitude.clamp(-1.0, 1.0) * 32768.0).round() as i16;
        let samples: Box<dyn Iterator<Item = Result<i16, hound::Error>>> =
            match (spec.sample_format, spec.bits_per_sample) {
                (SampleFormat::Int, 16) => Box::new(source.samples::<i16>()),
                (SampleFormat::Int, bits) => {
                    let scale = (1u64 << (bits - 1)) as f64;
                    Box::new(
                        source
                            .samples::<i32>()
                            .map(move |sample| sample.map(|v| quantize(f64::from(v) / scale))),
                    )
                }
                (SampleFormat::Float, _) => Box::new(
                    source
                        .samples::<f32>()
                        .map(|sample| sample.map(|v| quantize(f64::from(v)))),
                ),
            };
        let mut written = 0;
        for sample in samples.take(count as usize) {
            output
                .write_sample((f64::from(sample.map_err(|e| e.to_string())?) * gain).round() as i16)
                .map_err(|e| e.to_string())?;
            written += 1;
        }
        if written != count {
            return Err("WAV 音频帧不完整。".into());
        }
        output.finalize().map_err(|e| e.to_string())?;
        parts.push(Part {
            start: f64::from(offset) / f64::from(spec.sample_rate),
            end: f64::from(offset + frames) / f64::from(spec.sample_rate),
            wav: buffer.into_inner(),
        });
        offset += frames;
        if offset < end {
            offset -= overlap;
        }
    }
    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(index: Option<i64>) -> ListenSample {
        ListenSample {
            beats: None,
            bars: None,
            id: Uuid::new_v4(),
            index,
            label: None,
            start_seconds: None,
            end_seconds: None,
            last_seconds: None,
            gain_db: None,
        }
    }

    #[test]
    fn cancelled_listen_cleans_only_its_own_windows() {
        let session = tempfile::tempdir().unwrap();
        let storage = session.path().join("listen-renders");
        let original = session.path().join("original.wav");
        let mut writer = WavWriter::create(&original, WavSpec {
            channels: 1, sample_rate: 48_000, bits_per_sample: 16, sample_format: SampleFormat::Int,
        }).unwrap();
        writer.write_sample(100i16).unwrap();
        writer.finalize().unwrap();
        let wav = fs::read(&original).unwrap();
        let make_sample = || EncodedSample {
            metadata: json!({"index":7, "label":"片段", "liveProject":true, "matchGainDb":-1.25}),
            wav: wav.clone(),
        };
        let mut input = json!({"query":"听辨"});
        let guard = Transfer::write(&storage, &mut input, vec![make_sample(), make_sample()]).unwrap();
        let folder = storage.join(format!("listen-{}", input["transferId"].as_str().unwrap()));
        assert_eq!(fs::read(folder.join("1.wav")).unwrap(), wav);
        let part = &input["samples"][0];
        assert_eq!(part["sha256"], format!("{:x}", Sha256::digest(&wav)));
        assert_eq!(part["matchGainDb"], -1.25);
        assert_eq!(part["liveProject"], true);
        assert_eq!(part["index"], 7);
        assert!(part.get("wav").is_none());
        fs::remove_file(folder.join("0.wav")).unwrap();
        drop(guard);
        assert!(!folder.exists());
        assert_eq!(fs::read(original).unwrap(), wav);
    }

    #[test]
    fn crop_and_match_stereo_without_changing_original_asset() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("master.wav");
        let spec = WavSpec {
            channels: 2,
            sample_rate: 48000,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        };
        let mut w = WavWriter::create(&path, spec).unwrap();
        for i in 0i16..2400 {
            w.write_sample(i).unwrap();
            w.write_sample(-i).unwrap();
        }
        w.finalize().unwrap();
        let window = Window {
            tail: None,
            start: Some(0.01),
            end: Some(0.02),
            gain_db: 20. * 0.5f64.log10(),
        };
        let clipped = encode_wav(&path, 2000, window).unwrap();
        let mut r = WavReader::new(Cursor::new(&clipped[0].wav)).unwrap();
        assert_eq!(r.duration(), 480);
        assert_eq!(
            r.samples::<i16>()
                .take(2)
                .map(Result::unwrap)
                .collect::<Vec<_>>(),
            [240, -240]
        );
        assert_eq!(WavReader::open(&path).unwrap().duration(), 2400);
        assert!(encode_wav(&path, 2000, Window::default()).is_err());
        assert!(
            encode_wav(
                &path,
                REQUEST_PCM,
                Window {
                    start: Some(1.),
                    ..window
                }
            )
            .is_err()
        );
    }

    #[test]
    fn crop_before_size_check_and_preserve_stereo_frames() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("sample.wav");
        let mut w = WavWriter::create(
            &path,
            WavSpec {
                sample_rate: 100,
                channels: 2,
                bits_per_sample: 16,
                sample_format: SampleFormat::Int,
            },
        )
        .unwrap();
        for i in 0..400i16 {
            w.write_sample(i).unwrap();
        }
        w.finalize().unwrap();
        let tail = Window {
            tail: Some(0.1),
            ..Default::default()
        };
        let parts = encode_wav(&path, 84, tail).unwrap();
        assert_eq!(parts[0].start, 1.9);
        let mut wav = WavReader::new(Cursor::new(&parts[0].wav)).unwrap();
        assert_eq!(wav.duration(), 10);
        assert_eq!(wav.samples::<i16>().next().unwrap().unwrap(), 380);
        assert!(
            Window {
                start: Some(2.),
                ..tail
            }
            .frames(200, 100)
            .is_err()
        );
        assert!(
            Window {
                start: Some(3.),
                ..Default::default()
            }
            .frames(200, 100)
            .is_err()
        );
    }

    #[test]
    fn four_minutes_fit_bounded_overlapping_requests() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("long.wav");
        let mut w = WavWriter::create(
            &path,
            WavSpec {
                channels: 2,
                sample_rate: 48000,
                bits_per_sample: 16,
                sample_format: SampleFormat::Int,
            },
        )
        .unwrap();
        for _ in 0..240 * 48000 * 2 {
            w.write_sample(1i16).unwrap();
        }
        w.finalize().unwrap();
        let parts = encode_wav(&path, MAX_TRANSFER_PCM, Window::default()).unwrap();
        assert_eq!(parts.len(), 4);
        assert_eq!(parts[0].start, 0.);
        assert_eq!(parts.last().unwrap().end, 240.);
        for p in parts.windows(2) {
            assert!((p[0].end - p[1].start - 2.).abs() < 1e-6);
        }
        assert!(parts.iter().all(|p| p.wav.len() as u64 <= REQUEST_PCM));
        assert!(encode_wav(&path, 240 * 48000 * 4, Window::default()).is_err());
    }

    #[test]
    fn automatic_numbers_respect_later_explicit_indices_and_order() {
        let mut first = sample(None);
        first.label = Some("初稿".into());
        let samples = vec![first, sample(Some(1)), sample(None), sample(Some(-3))];
        let numbered = number_samples(samples).unwrap();
        assert_eq!(
            numbered.iter().map(|(index, _)| *index).collect::<Vec<_>>(),
            [2, 1, 3, -3]
        );
        assert_eq!(numbered[0].1.label.as_deref(), Some("初稿"));
        assert!(number_samples(vec![sample(Some(4)), sample(Some(4))]).is_err());
        assert!(number_samples(vec![sample(Some(i64::MIN))]).is_err());
    }
}
