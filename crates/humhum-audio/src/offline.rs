use crate::assets::AudioAssetCache;
use crate::error::AudioError;
use crate::runtime::{AudioGraphExecutor, MAX_BLOCK_SIZE, TransportCursor};
use crate::vst3_bridge::Vst3AudioBridge;
use humhum_compiler::CompiledPlan;
use humhum_dsp::{
    analyzer::ProgrammeCorrelation, LoudnessMeter, MaskingAnalyzer, SpectrumAnalyzer, linear_to_db,
};
use humhum_schema::{
    AudioTelemetry, BeatRange, RealtimeMeterFrame, SPECTRUM_BAND_COUNT, TrackId, TrackTelemetry,
};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;
use std::collections::{HashMap, HashSet};

// Propagate audible origins in graph order, across pre/post sends and PDC delays.
// Sidechain control and zero-gain ordering edges do not mix the source into the output.
fn signal_origins(plan: &CompiledPlan) -> HashMap<TrackId, HashSet<usize>> {
    let mut buffers = vec![HashSet::new(); plan.buffer_count];
    for node in &plan.nodes {
        let mut roots = HashSet::new();
        for input in &node.inputs {
            if input.input_bus == 0 && (input.gain_l != 0.0 || input.gain_r != 0.0) {
                roots.extend(buffers[input.source_buffer_idx].iter().copied());
            }
        }
        if roots.is_empty() {
            roots.insert(node.output_buffer_idx);
        }
        buffers[node.output_buffer_idx] = roots;
    }
    plan.track_metas.iter().filter_map(|track| {
        Some((track.track_id, buffers[track.output_buffer_idx?].clone()))
    }).collect()
}

#[derive(Debug, Clone)]
pub struct BounceResult {
    pub windows: Vec<humhum_schema::telemetry::WindowMetrics>,
    pub telemetry: AudioTelemetry,
    pub wav_path: Option<String>,
    pub render_ms: u64,
    pub total_frames: usize,
}

/// Headless super-realtime offline bounce & telemetry analyzer (no audio hardware required).
pub struct OfflineBounceEngine;

pub(crate) struct Capture<'a> {
    pub windows: &'a [BeatRange],
    pub master: Option<&'a Path>,
    pub stems: Option<&'a Path>,
    pub stem_tracks: Option<&'a [TrackId]>,
    pub float: bool,
    pub align_excerpt: bool,
}

impl OfflineBounceEngine {
    /// Writes each selected, pre-fader output at unity gain in local timeline time.
    pub fn freeze_outputs(
        plan: &CompiledPlan,
        track_id: TrackId,
        outputs: &[(humhum_schema::freeze::FreezePort, std::path::PathBuf)],
        bridge: Option<Arc<Vst3AudioBridge>>,
    ) -> Result<(), AudioError> {
        let meta = plan
            .track_metas
            .iter()
            .find(|t| t.track_id == track_id)
            .ok_or(AudioError::InvalidGraph("freeze track is missing"))?;
        let mut writers = Vec::with_capacity(outputs.len());
        let mut end = 0;
        for (port, path) in outputs {
            let buffer = if port.bus_index == 0 {
                meta.pre_fader_buffer_idx
            } else {
                port.instance_id
                    .and_then(|id| plan.plugin_output_buffers.get(&id))
                    .and_then(|ports| {
                        ports
                            .iter()
                            .find(|(i, _)| *i == port.bus_index)
                            .map(|(_, b)| *b)
                    })
            }
            .ok_or(AudioError::InvalidGraph(
                "requested freeze port is not routed",
            ))?;
            let delay = plan
                .nodes
                .iter()
                .find(|n| n.output_buffer_idx == buffer)
                .ok_or(AudioError::InvalidGraph("freeze buffer is missing"))?
                .cumulative_latency_samples as u64;
            end = end.max(plan.total_samples.saturating_add(delay));
            writers.push((
                buffer,
                delay,
                hound::WavWriter::create(path, wav_spec(plan.sample_rate, true))?,
            ));
        }
        let assets = AudioAssetCache::default().prepare_plan(plan, false)?;
        let mut graph = AudioGraphExecutor::prepare(plan, bridge, true)?;
        let mut cursor = TransportCursor {
            is_playing: true,
            sample_pos: 0,
            loop_enabled: false,
            loop_range_override: None,
            is_recording: false,
        };
        let (mut left, mut right) = ([0.0; MAX_BLOCK_SIZE], [0.0; MAX_BLOCK_SIZE]);
        let mut meter = RealtimeMeterFrame::default();
        let mut start = 0;
        while start < end {
            let frames = (end - start).min(MAX_BLOCK_SIZE as u64) as usize;
            assets.prime(start)?;
            graph.process_block(
                plan,
                &assets,
                &mut cursor,
                &mut left[..frames],
                &mut right[..frames],
                &mut meter,
            );
            if let Some(error) = graph.take_offline_fault() {
                return Err(error.into());
            }
            for (buffer, delay, writer) in &mut writers {
                let (l, r) = graph
                    .track_buffer_slice(*buffer, frames)
                    .ok_or(AudioError::InvalidGraph("freeze buffer is unavailable"))?;
                let first = delay.saturating_sub(start).min(frames as u64) as usize;
                let last = (plan.total_samples + *delay)
                    .saturating_sub(start)
                    .min(frames as u64) as usize;
                for i in first..last {
                    writer.write_sample(l[i])?;
                    writer.write_sample(r[i])?;
                }
            }
            start += frames as u64;
        }
        for (_, _, writer) in writers {
            writer.finalize()?;
        }
        Ok(())
    }

    pub fn render_and_analyze(
        plan: &CompiledPlan,
        range_beats: Option<BeatRange>,
        wav_out: Option<&Path>,
    ) -> Result<BounceResult, AudioError> {
        Self::render_and_analyze_with_vst3(plan, range_beats, wav_out, None)
    }

    pub fn render_and_analyze_with_vst3(
        plan: &CompiledPlan,
        range_beats: Option<BeatRange>,
        wav_out: Option<&Path>,
        vst3_bridge: Option<Arc<Vst3AudioBridge>>,
    ) -> Result<BounceResult, AudioError> {
        Self::render_master(plan, range_beats, wav_out, vst3_bridge, false, &[])
    }

    pub fn render_excerpt(
        plan: &CompiledPlan,
        range: BeatRange,
        wav_out: &Path,
        vst3_bridge: Option<Arc<Vst3AudioBridge>>,
    ) -> Result<BounceResult, AudioError> {
        Self::render_master(plan, Some(range), Some(wav_out), vst3_bridge, true, &[])
    }

    pub fn render_master(
        plan: &CompiledPlan,
        range_beats: Option<BeatRange>,
        wav_out: Option<&Path>,
        vst3_bridge: Option<Arc<Vst3AudioBridge>>,
        align_excerpt: bool,
        windows: &[BeatRange],
    ) -> Result<BounceResult, AudioError> {
        let staged = wav_out.map(stage_master).transpose()?;
        let bounce = Self::render_capture(plan, range_beats, Capture {
            windows,
            master: staged.as_ref().map(tempfile::NamedTempFile::path),
            stems: None, stem_tracks: None, float: false, align_excerpt,
        }, vst3_bridge)?;
        match (staged, wav_out) {
            (Some(file), Some(path)) => publish_master(bounce, file, path),
            _ => Ok(bounce),
        }
    }

    pub fn render_with_stems(
        plan: &CompiledPlan,
        range: Option<BeatRange>,
        master: &Path,
        stems: &Path,
        tracks: &[TrackId],
        vst3_bridge: Option<Arc<Vst3AudioBridge>>,
    ) -> Result<BounceResult, AudioError> {
        Self::render_stem_windows(plan,range,master,stems,tracks,vst3_bridge,(&[],false))
    }

    pub fn render_stem_windows(
        plan: &CompiledPlan,
        range: Option<BeatRange>,
        master: &Path,
        stems: &Path,
        tracks: &[TrackId],
        vst3_bridge: Option<Arc<Vst3AudioBridge>>,
        measurement: (&[BeatRange], bool),
    ) -> Result<BounceResult, AudioError> {
        let staged_master = stage_master(master)?;
        let parent = output_parent(stems);
        std::fs::create_dir_all(parent)?;
        let staged_stems = tempfile::tempdir_in(parent)?;
        let bounce = Self::render_capture(plan, range, Capture {
            master: Some(staged_master.path()), stems: Some(staged_stems.path()),
            stem_tracks: Some(tracks), float: false, windows: measurement.0, align_excerpt: measurement.1,
        }, vst3_bridge)?;
        let filenames = std::fs::read_dir(staged_stems.path())?
            .map(|entry| entry.map(|entry| entry.file_name()))
            .collect::<Result<Vec<_>, _>>()?;
        let created_directory = match std::fs::create_dir(stems) {
            Ok(()) => true,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists && stems.is_dir() => false,
            Err(error) => return Err(error.into()),
        };
        let mut published = Vec::new();
        let result = (|| {
            for filename in filenames {
                let path = stems.join(&filename);
                tempfile::TempPath::try_from_path(staged_stems.path().join(filename))?
                    .persist_noclobber(&path).map_err(|error| error.error)?;
                published.push(path);
            }
            publish_master(bounce, staged_master, master)
        })();
        if result.is_err() {
            for path in published {
                std::fs::remove_file(path)?;
            }
            if created_directory {
                std::fs::remove_dir(stems)?;
            }
        }
        result
    }

    pub(crate) fn render_capture(
        plan: &CompiledPlan,
        range_beats: Option<BeatRange>,
        capture: Capture<'_>,
        vst3_bridge: Option<Arc<Vst3AudioBridge>>,
    ) -> Result<BounceResult, AudioError> {
        let start_wall = Instant::now();
        let sr = plan.sample_rate.max(8_000);
        let sr_f = sr as f32;

        let (start_sample, end_sample) = match range_beats {
            Some(r) if r.end_beat > r.start_beat => (
                plan.tempo_map.beat_to_sample(r.start_beat),
                plan.tempo_map.beat_to_sample(r.end_beat),
            ),
            _ => (0, plan.total_samples),
        };
        if end_sample <= start_sample {
            return Err(AudioError::EmptyRange);
        }

        let pdc_tail = plan.pdc_report.total_latency_samples as u64;
        if capture.windows.len() > 128 {
            return Err(AudioError::Capacity { resource: "measurement windows", required: capture.windows.len(), limit: 128 });
        }
        let mut windows = Vec::with_capacity(capture.windows.len());
        for &range in capture.windows {
            if !range.start_beat.is_finite() || !range.end_beat.is_finite() || range.start_beat < 0.0 {
                return Err(AudioError::InvalidGraph("invalid measurement window"));
            }
            let a = plan.tempo_map.beat_to_sample(range.start_beat);
            let b = plan.tempo_map.beat_to_sample(range.end_beat);
            if a < start_sample || b > end_sample || a >= b {
                return Err(AudioError::InvalidGraph("measurement windows must fit within the bounce"));
            }
            let delay = if capture.align_excerpt { 0 } else { pdc_tail };
            windows.push((range, (a - start_sample + delay) as usize, (b - start_sample + delay) as usize,
                LoudnessMeter::new(sr_f)));
        }
        let (preroll, render_samples) = if capture.align_excerpt {
            (start_sample + pdc_tail, end_sample - start_sample)
        } else {
            (0, (end_sample - start_sample) + pdc_tail)
        };

        let mut asset_cache = AudioAssetCache::default();
        let assets = asset_cache.prepare_plan(plan, false)?;

        let mut executor = AudioGraphExecutor::prepare(plan, vst3_bridge, true)?;
        let mut cursor = TransportCursor {
            is_playing: true,
            sample_pos: if capture.align_excerpt { 0 } else { start_sample },
            loop_enabled: false,
            loop_range_override: None,
            is_recording: false,
        };

        let mut master_lufs = LoudnessMeter::new(sr_f);
        let mut master_spec = SpectrumAnalyzer::new(sr_f);
        let mut master_corr = ProgrammeCorrelation::default();
        let mut master_sq_sum = 0.0_f64;

        let track_count = plan.track_metas.len();
        struct TrackAcc {
            id: TrackId,
            name: String,
            buf_idx: Option<usize>,
            lufs: LoudnessMeter,
            spec: SpectrumAnalyzer,
            peak_lin: f32,
            sq_sum: f64,
            writer: Option<hound::WavWriter<std::io::BufWriter<std::fs::File>>>,
            stem_delay: usize,
        }
        let mut track_accs: Vec<TrackAcc> = Vec::with_capacity(track_count);
        for meta in &plan.track_metas {
            track_accs.push(TrackAcc {
                id: meta.track_id,
                name: meta.track_name.clone(),
                buf_idx: meta.output_buffer_idx,
                lufs: LoudnessMeter::new(sr_f),
                spec: SpectrumAnalyzer::new(sr_f),
                peak_lin: 0.0,
                sq_sum: 0.0,
                writer: capture.stems
                    .filter(|_| capture.stem_tracks.is_none_or(|tracks| tracks.contains(&meta.track_id)))
                    .map(|directory| hound::WavWriter::create(
                        directory.join(format!("{}.wav", meta.track_id)), wav_spec(sr, true),
                    )).transpose()?,
                stem_delay: plan.pdc_report.total_latency_samples.saturating_sub(meta.post_fader_latency_samples),
            });
        }
        for acc in &mut track_accs {
            if let Some(writer) = &mut acc.writer {
                for _ in 0..acc.stem_delay.min(render_samples as usize) {
                    writer.write_sample(0.0_f32)?;
                    writer.write_sample(0.0_f32)?;
                }
            }
        }

        let mut wav_writer = if let Some(path) = capture.master {
            if let Some(parent) = path.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent)?;
            }
            Some(hound::WavWriter::create(path, wav_spec(sr, capture.float))?)
        } else {
            None
        };

        let mut out_l = [0.0_f32; MAX_BLOCK_SIZE];
        let mut out_r = [0.0_f32; MAX_BLOCK_SIZE];
        let mut dummy_meter = RealtimeMeterFrame::default();
        while cursor.sample_pos < preroll {
            let chunk = (preroll - cursor.sample_pos).min(MAX_BLOCK_SIZE as u64) as usize;
            assets.prime(cursor.sample_pos)?;
            executor.process_block(plan, &assets, &mut cursor, &mut out_l[..chunk], &mut out_r[..chunk], &mut dummy_meter);
            if let Some(fault) = executor.take_offline_fault() {
                return Err(fault.into());
            }
        }
        let mut remaining = render_samples as usize;
        let mut total_written = 0usize;
        let mut waveform_peaks = vec![0.0_f32; 128];

        while remaining > 0 {
            let chunk = remaining.min(MAX_BLOCK_SIZE);
            assets.prime(cursor.sample_pos)?;
            executor.process_block(
                plan,
                &assets,
                &mut cursor,
                &mut out_l[..chunk],
                &mut out_r[..chunk],
                &mut dummy_meter,
            );
            if let Some(fault) = executor.take_offline_fault() {
                return Err(fault.into());
            }

            master_lufs.process(&out_l[..chunk], &out_r[..chunk]);
            for (_, start, end, meter) in &mut windows {
                let a = start.saturating_sub(total_written);
                let b = end.saturating_sub(total_written).min(chunk);
                if a < b {
                    meter.process(&out_l[a..b], &out_r[a..b]);
                }
            }
            master_spec.process(&out_l[..chunk], &out_r[..chunk]);
            master_corr.process(&out_l[..chunk], &out_r[..chunk]);

            for i in 0..chunk {
                let l = out_l[i];
                let r = out_r[i];
                let index = (total_written + i) as u128 * waveform_peaks.len() as u128 / u128::from(render_samples);
                if let Some(peak) = waveform_peaks.get_mut(index as usize) {
                    *peak = peak.max(l.abs()).max(r.abs());
                }
                master_sq_sum += f64::from(l * l + r * r) * 0.5;
                if let Some(writer) = wav_writer.as_mut() {
                    if capture.float {
                        writer.write_sample(l)?;
                        writer.write_sample(r)?;
                    } else {
                        writer.write_sample(pcm24(l))?;
                        writer.write_sample(pcm24(r))?;
                    }
                }
            }

            for acc in &mut track_accs {
                if let Some(buf_idx) = acc.buf_idx
                    && let Some((tl, tr)) = executor.track_buffer_slice(buf_idx, chunk)
                {
                    acc.lufs.process_loudness(tl, tr);
                    acc.spec.process(tl, tr);
                    for i in 0..chunk {
                        acc.peak_lin = acc.peak_lin.max(tl[i].abs()).max(tr[i].abs());
                        acc.sq_sum += f64::from(tl[i] * tl[i] + tr[i] * tr[i]) * 0.5;
                        if total_written + i + acc.stem_delay < render_samples as usize
                            && let Some(writer) = &mut acc.writer
                        {
                            writer.write_sample(tl[i])?;
                            writer.write_sample(tr[i])?;
                        }
                    }
                } else if let Some(writer) = &mut acc.writer {
                    let available = (render_samples as usize).saturating_sub(total_written + acc.stem_delay);
                    for _ in 0..chunk.min(available) {
                        writer.write_sample(0.0_f32)?;
                        writer.write_sample(0.0_f32)?;
                    }
                }
            }

            total_written += chunk;
            remaining -= chunk;
        }

        if let Some(writer) = wav_writer {
            writer.finalize()?;
        }
        for track in &mut track_accs {
            if let Some(writer) = track.writer.take() {
                writer.finalize()?;
            }
        }

        master_spec.flush();
        let peak_dbfs = master_lufs.peak_dbfs();
        let true_peak_dbtp = master_lufs.true_peak_dbtp();
        let integrated_lufs = master_lufs.integrated_lufs();
        let short_term_lufs_max = master_lufs.short_term_lufs_max();
        let rms_db = linear_to_db((master_sq_sum / (total_written.max(1) as f64)).sqrt() as f32);
        let dynamic_range_lu = (peak_dbfs - rms_db).max(0.0);
        let stereo_correlation = master_corr.correlation();
        let spectrum_bands = master_spec.to_spectrum_bands();

        let mut track_metrics = Vec::with_capacity(track_accs.len());
        let mut masking_inputs: Vec<(TrackId, String, [f32; SPECTRUM_BAND_COUNT])> =
            Vec::with_capacity(track_accs.len());

        for mut acc in track_accs {
            acc.spec.flush();
            let t_rms = linear_to_db((acc.sq_sum / (total_written.max(1) as f64)).sqrt() as f32);
            let t_peak = linear_to_db(acc.peak_lin);
            let t_lufs = acc.lufs.integrated_lufs();
            let dom_hz = acc.spec.dominant_freq_hz();

            let avg_bands = acc.spec.to_spectrum_bands();
            let mut band_arr = [-90.0_f32; SPECTRUM_BAND_COUNT];
            for (idx, sb) in avg_bands.iter().enumerate().take(SPECTRUM_BAND_COUNT) {
                band_arr[idx] = sb.magnitude_db;
            }
            if t_rms > -65.0 {
                masking_inputs.push((acc.id, acc.name.clone(), band_arr));
            }

            track_metrics.push(TrackTelemetry {
                track_id: acc.id,
                track_name: acc.name,
                peak_dbfs: t_peak,
                rms_dbfs: t_rms,
                integrated_lufs: t_lufs,
                dominant_freq_hz: dom_hz,
            });
        }

        let origins = signal_origins(plan);
        let masking_hotspots = MaskingAnalyzer::analyze(
            &masking_inputs, master_spec.band_centers_hz(),
            |a, b| origins.get(&a).zip(origins.get(&b)).is_some_and(|(x, y)| x.is_disjoint(y)),
        );

        Ok(BounceResult {
            windows: windows.into_iter().map(|(range,a,b,meter)| humhum_schema::telemetry::WindowMetrics {
                start_seconds:a as f64 / f64::from(sr),end_seconds:b as f64 / f64::from(sr),
                range, seconds: (b-a) as f64 / f64::from(sr), peak_dbfs: meter.peak_dbfs(),
                true_peak_dbtp: meter.true_peak_dbtp(), integrated_lufs: meter.integrated_lufs(),
            }).collect(),
            telemetry: AudioTelemetry {
                skipped_plugins: Vec::new(),
                duration_sec: (total_written as f64) / f64::from(sr),
                sample_rate: sr,
                peak_dbfs,
                true_peak_dbtp,
                integrated_lufs,
                short_term_lufs_max,
                dynamic_range_lu,
                stereo_correlation,
                spectrum_bands,
                track_metrics,
                masking_hotspots,
                waveform_peaks,
            },
            wav_path: capture.master.map(|p| p.to_string_lossy().into_owned()),
            render_ms: start_wall.elapsed().as_millis() as u64,
            total_frames: total_written,
        })
    }
}

fn output_parent(path: &Path) -> &Path {
    path.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."))
}

fn stage_master(path: &Path) -> Result<tempfile::NamedTempFile, AudioError> {
    let parent = output_parent(path);
    std::fs::create_dir_all(parent)?;
    Ok(tempfile::NamedTempFile::new_in(parent)?)
}

fn publish_master(mut bounce: BounceResult, file: tempfile::NamedTempFile, path: &Path) -> Result<BounceResult, AudioError> {
    file.persist(path).map_err(|error| error.error)?;
    bounce.wav_path = Some(path.to_string_lossy().into_owned());
    Ok(bounce)
}

pub(crate) fn wav_spec(sample_rate: u32, float: bool) -> hound::WavSpec {
    hound::WavSpec {
        channels: 2,
        sample_rate,
        bits_per_sample: if float { 32 } else { 24 },
        sample_format: if float { hound::SampleFormat::Float } else { hound::SampleFormat::Int },
    }
}

pub(crate) fn pcm24(sample: f32) -> i32 {
    (sample.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use humhum_compiler::{Vst3CompileContext, compile_with_vst3};
    use humhum_schema::media::{ExportAudioArgs, ExportFormat};
    use humhum_schema::{DspKind, DspNodeId, DspSlot, PluginInstanceId, Vst3PluginConfig};
    use humhum_worker_ipc::IpcRtError;
    use std::collections::HashMap;

    #[test]
    fn window_meters_follow_full_context_and_do_not_change_the_master() {
        let project = humhum_state::create_demo_project();
        let plan = compile_with_vst3(&project, 7, &HashMap::new(), None).unwrap();
        let full = BeatRange { start_beat: 0., end_beat: 5. };
        let inner = BeatRange { start_beat: 1.25, end_beat: 4.75 };
        let pass = OfflineBounceEngine::render_master(&plan, Some(full), None, None, true,
            &[full, inner, inner]).unwrap();
        let single = OfflineBounceEngine::render_master(&plan, Some(inner), None, None, true, &[]).unwrap();
        assert_eq!(pass.windows.len(), 3);
        assert!((pass.windows[1].end_seconds-pass.windows[1].start_seconds-pass.windows[1].seconds).abs()<1e-8);
        assert_eq!(pass.windows[0].integrated_lufs, pass.telemetry.integrated_lufs);
        assert_eq!(pass.windows[0].true_peak_dbtp, pass.telemetry.true_peak_dbtp);
        assert_eq!(pass.windows[1].peak_dbfs, pass.windows[2].peak_dbfs);
        assert!(pass.windows[1].peak_dbfs > -75.0);
        assert!((pass.windows[1].integrated_lufs - single.telemetry.integrated_lufs).abs() < 0.1);
        assert!(OfflineBounceEngine::render_master(&plan, Some(inner), None, None, true, &[full]).is_err());
    }

    #[test]
    fn failed_plugin_blocks_leave_outputs_unpublished_and_can_be_retried() {
        let mut project = humhum_state::create_demo_project();
        let instance_id = PluginInstanceId::new();
        project.master.dsp_chain = vec![DspSlot {
            id: DspNodeId::new(),
            enabled: true,
            kind: DspKind::ExternalVst3(Vst3PluginConfig {
                instance_id, plugin_id: "test-effect".into(), installation_id:"fixture".into(),plugin_path:String::new(),
                class_id: None, plugin_name: "Test effect".into(), vendor: String::new(),
                is_instrument: false, reported_latency_samples: 0, state_blob: None,
                instrument_selection: None,
            }),
        }];
        let context = Vst3CompileContext { slots: HashMap::from([(instance_id, (0, 0))]), ..Default::default() };
        let plan = compile_with_vst3(&project, 7, &HashMap::new(), Some(&context)).unwrap();
        let end_sample = 2 * MAX_BLOCK_SIZE + 32;
        let range = Some(BeatRange {
            start_beat: 0.0,
            end_beat: plan.tempo_map.sample_to_beat(end_sample as u64),
        });
        let output = tempfile::tempdir().unwrap();
        let master = output.path().join("master.wav");
        let stems = master.with_extension("stems");
        let old_master = b"previous master";
        std::fs::write(&master, old_master).unwrap();
        let args = ExportAudioArgs {
            path: master.to_string_lossy().into_owned(), format: ExportFormat::Wav24,
            sample_rate: plan.sample_rate, target_lufs: None, stems: true, range,
        };

        for (start_sample, cause) in [(MAX_BLOCK_SIZE, IpcRtError::Timeout), (2 * MAX_BLOCK_SIZE, IpcRtError::SlotFaulted)] {
            let bridge = Arc::new(Vst3AudioBridge::with_test_failure(start_sample as i64, cause));
            let analysis = OfflineBounceEngine::render_with_stems(
                &plan, range, &master, &stems, &[plan.track_metas[0].track_id], Some(bridge.clone()),
            );
            for result in [analysis.map(|_| ()), crate::export::export(&plan, &args, Some(bridge)).map(|_| ())] {
                let Err(AudioError::Vst3Render(fault)) = result else { panic!("expected VST3 fault: {result:?}") };
                assert_eq!(fault.revision, 7);
                assert_eq!(fault.instance_id, instance_id);
                assert_eq!(fault.start_sample, start_sample as u64);
                assert_eq!(fault.end_sample, end_sample.min(start_sample + MAX_BLOCK_SIZE) as u64);
                assert_eq!(fault.cause, cause);
                assert_eq!(std::fs::read(&master).unwrap(), old_master);
                assert!(!stems.exists());
            }
        }

        let bridge = Arc::new(Vst3AudioBridge::with_test_failure(i64::MAX, IpcRtError::Timeout));
        let exported = crate::export::export(&plan, &args, Some(bridge)).unwrap();
        assert_eq!(exported.stems.len(), plan.track_metas.len());
        for path in std::iter::once(exported.path).chain(exported.stems) {
            assert_eq!(hound::WavReader::open(path).unwrap().duration(), end_sample as u32);
        }
    }
}
