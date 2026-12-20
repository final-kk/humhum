use crate::offline::{Capture, OfflineBounceEngine, pcm24, wav_spec};
use crate::{AudioError, Vst3AudioBridge};
use flacenc::component::BitRepr;
use flacenc::error::Verify;
use humhum_compiler::CompiledPlan;
use humhum_schema::media::{ExportAudioArgs, ExportAudioResult, ExportFormat};
use std::fs::File;
use std::io::{BufWriter, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

pub fn export(
    plan: &CompiledPlan,
    args: &ExportAudioArgs,
    bridge: Option<Arc<Vst3AudioBridge>>,
) -> Result<ExportAudioResult, AudioError> {
    encode_project(plan,args,bridge,false)
}

/// Start the exported PCM at timeline beat zero, including compensation for master lookahead.
pub fn export_aligned(plan:&CompiledPlan,args:&ExportAudioArgs,bridge:Option<Arc<Vst3AudioBridge>>)->Result<ExportAudioResult,AudioError>{
    encode_project(plan,args,bridge,true)
}

fn encode_project(plan:&CompiledPlan,args:&ExportAudioArgs,bridge:Option<Arc<Vst3AudioBridge>>,aligned:bool)->Result<ExportAudioResult,AudioError>{
    let start = Instant::now();
    let path = Path::new(&args.path);
    let parent = path.parent().filter(|_| path.is_absolute())
        .ok_or_else(|| AudioError::Asset("export requires an absolute output path".into()))?;
    if !path.extension().and_then(std::ffi::OsStr::to_str).is_some_and(|extension| extension.eq_ignore_ascii_case(args.format.extension())) {
        return Err(AudioError::Asset(format!("output extension must be .{}", args.format.extension())));
    }
    std::fs::create_dir_all(parent)?;
    let stem_dir = path.with_extension("stems");
    if args.stems && stem_dir.exists() {
        return Err(AudioError::Asset("a stems directory already exists at this path".into()));
    }
    let temporary = tempfile::tempdir_in(parent)?;
    let raw = temporary.path().join("mix-float.wav");
    let raw_stems = temporary.path().join("raw-stems");
    let final_stems = temporary.path().join("stems");
    if args.stems {
        std::fs::create_dir(&raw_stems)?;
        std::fs::create_dir(&final_stems)?;
    }
    let bounce = OfflineBounceEngine::render_capture(plan, args.range, Capture {
        windows: &[],
        master: Some(&raw), stems: args.stems.then_some(raw_stems.as_path()), stem_tracks: None, float: true, align_excerpt: aligned,
    }, bridge)?;
    let mut report = bounce.telemetry;
    let requested_gain = args.target_lufs.filter(|_| report.integrated_lufs > -69.9)
        .map(|target| target - report.integrated_lufs);
    let headroom = -1.0 - report.true_peak_dbtp;
    let peak_limited = requested_gain.is_some_and(|gain| gain > headroom);
    let gain_db = requested_gain.map_or(0., |gain| gain.min(headroom));
    let gain = 10_f32.powf(gain_db / 20.);

    let encoded = temporary.path().join(format!("mix.{}", args.format.extension()));
    let mut delivered = humhum_dsp::LoudnessMeter::new(plan.sample_rate as f32);
    let mut correlation = humhum_dsp::analyzer::ProgrammeCorrelation::default();
    encode(&raw, &encoded, args.format, plan.sample_rate, gain, Some((&mut delivered, &mut correlation)))?;
    let mut stems = Vec::new();
    if args.stems {
        for track in &plan.track_metas {
            let raw = raw_stems.join(format!("{}.wav", track.track_id));
            let stem = format!("{}.{}", track.track_id, args.format.extension());
            encode(&raw, &final_stems.join(&stem), args.format, plan.sample_rate, 1.0, None)?;
            stems.push(stem_dir.join(stem).to_string_lossy().into_owned());
        }
        std::fs::rename(&final_stems, &stem_dir)?;
    }
    if let Err(error) = std::fs::rename(&encoded, path) {
        if args.stems {
            let _ = std::fs::rename(&stem_dir, final_stems);
        }
        return Err(error.into());
    }
    if gain_db != 0. {
        for band in &mut report.spectrum_bands { band.magnitude_db += gain_db; }
        for peak in &mut report.waveform_peaks { *peak *= gain; }
    }
    report.stereo_correlation = correlation.correlation();
    report.integrated_lufs = delivered.integrated_lufs();
    report.true_peak_dbtp = delivered.true_peak_dbtp();
    report.peak_dbfs = delivered.peak_dbfs();
    report.short_term_lufs_max = delivered.short_term_lufs_max();
    Ok(ExportAudioResult {
        version: None,
        path: PathBuf::from(path).to_string_lossy().into_owned(),
        stems,
        telemetry: report,
        target_lufs: args.target_lufs,
        peak_limited,
        normalization_gain_db: gain_db,
        render_ms: start.elapsed().as_millis() as u64,
    })
}

fn encode(source: &Path, destination: &Path, format: ExportFormat, rate: u32, gain: f32, mut meters: Option<(&mut humhum_dsp::LoudnessMeter, &mut humhum_dsp::analyzer::ProgrammeCorrelation)>) -> Result<(), AudioError> {
    let mut reader = hound::WavReader::open(source)?;
    let mut left = None;
    let samples = reader.samples::<f32>().map(|sample| sample.map(|value| {
        let value = value * gain;
        if let Some((meter, correlation)) = meters.as_mut() {
            let pcm = if matches!(format, ExportFormat::Wav32Float) { value } else { pcm24(value) as f32 / 8_388_608. };
            if let Some(l) = left.take() {
                meter.process(&[l], &[pcm]);
                correlation.process(&[l], &[pcm]);
            } else {
                left = Some(pcm);
            }
        }
        value
    }));
    match format {
        ExportFormat::Wav24 => {
            let mut output = hound::WavWriter::create(destination, wav_spec(rate, false))?;
            for sample in samples { output.write_sample(pcm24(sample?))?; }
            output.finalize()?;
        }
        ExportFormat::Wav32Float => {
            let mut output = hound::WavWriter::create(destination, wav_spec(rate, true))?;
            for sample in samples { output.write_sample(sample?)?; }
            output.finalize()?;
        }
        ExportFormat::Flac => {
            encode_flac(samples, destination, rate)?;
        }
    }
    Ok(())
}

fn encode_flac(
    mut samples: impl Iterator<Item = Result<f32, hound::Error>>,
    destination: &Path,
    rate: u32,
) -> Result<(), AudioError> {
    use flacenc::source::{Context, Fill, FrameBuf};
    let config = flacenc::config::Encoder::default()
        .into_verified()
        .map_err(|(_, error)| AudioError::Asset(error.to_string()))?;
    let mut header = flacenc::component::Stream::new(rate as usize, 2, 24).map_err(codec_error)?;
    header
        .stream_info_mut()
        .set_block_sizes(config.block_size, config.block_size)
        .map_err(codec_error)?;
    let mut frame = FrameBuf::with_size(2, config.block_size).map_err(codec_error)?;
    let mut context = Context::new(24, 2);
    let mut input = Vec::with_capacity(config.block_size * 2);
    let mut bits = flacenc::bitsink::ByteSink::new();
    header.write(&mut bits).map_err(codec_error)?;
    let mut output = BufWriter::new(File::create(destination)?);
    output.write_all(bits.as_slice())?;
    for index in 0.. {
        input.clear();
        for sample in samples.by_ref().take(config.block_size * 2) {
            input.push(pcm24(sample?));
        }
        if input.is_empty() {
            break;
        }
        (&mut frame, &mut context)
            .fill_interleaved(&input)
            .map_err(codec_error)?;
        let encoded =
            flacenc::encode_fixed_size_frame(&config, &frame, index, header.stream_info())
                .map_err(codec_error)?;
        bits.clear();
        encoded.write(&mut bits).map_err(codec_error)?;
        output.write_all(bits.as_slice())?;
        header.stream_info_mut().update_frame_info(&encoded);
    }
    // STREAMINFO is fixed size. Rewrite it after the final frame to publish the digest and accurate seek metadata.
    header
        .stream_info_mut()
        .set_md5_digest(&context.md5_digest());
    header
        .stream_info_mut()
        .set_total_samples(context.total_samples());
    bits.clear();
    header.write(&mut bits).map_err(codec_error)?;
    output.rewind()?;
    output.write_all(bits.as_slice())?;
    output.flush()?;
    Ok(())
}

fn codec_error(error: impl std::fmt::Display) -> AudioError {
    AudioError::Asset(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::{AudioAssetCache, load_audio_stereo};
    use humhum_compiler::CompiledAudioClip;

    #[test]
    fn full_length_flac_is_lossless_and_seekable_as_paged_media() {
        let tmp = tempfile::tempdir().unwrap();
        let wav = tmp.path().join("in.wav");
        let flac = tmp.path().join("out.flac");
        let mut writer = hound::WavWriter::create(&wav, wav_spec(48000, true)).unwrap();
        let frames = 300003;
        for i in 0..frames {
            let v = ((i % 4096) as f32 - 2048.) / 8192.;
            writer.write_sample(v).unwrap();
            writer.write_sample(-v).unwrap();
        }
        writer.finalize().unwrap();
        encode(&wav, &flac, ExportFormat::Flac, 48000, 1., None).unwrap();
        let source = load_audio_stereo(&wav, None).unwrap();
        let decoded = load_audio_stereo(&flac, None).unwrap();
        assert_eq!(decoded.len(), frames as usize);
        let key = flac.to_string_lossy().into_owned();
        let region = CompiledAudioClip {
            warp: None,
            track_id: humhum_schema::TrackId::new(),
            fade_in_elapsed_samples: 0,
            fade_out_remaining_samples: 0,
            start_sample: 0,
            end_sample: frames,
            trim_start_samples: 0,
            file_path: key.clone(),
            gain_linear: 1.,
            fade_in_samples: 0,
            fade_out_samples: 0,
        };
        let assets = AudioAssetCache::default()
            .prepare_offline(&[region], 48000)
            .unwrap();
        for start in [0, 270000, 16382, frames - 130] {
            assets.prime(start).unwrap();
            let mut read = 0;
            assets.visit(&key, start, 128, |offset, left, right| {
                for j in 0..left.len() {
                    let i = start as usize + offset + j;
                    assert_eq!(decoded.left[i], left[j]);
                    assert_eq!(decoded.right[i], right[j]);
                    assert!((left[j] - source.left[i]).abs() <= 2.0 / 8_388_608.);
                }
                read += left.len();
            });
            assert_eq!(read, 128);
        }
        assert_eq!(assets.streaming_stats().unwrap().missing_frames, 0);
    }
}
