use humhum_compiler::CompiledTempoMap;
use humhum_schema::{
    BeatRange, Clip, ClipContent, ClipId, ProjectState, device::CalibrationMeasurement,
};
use std::path::Path;
use tonic::Status;

pub(super) fn measure(
    state: &ProjectState,
    tempo: &CompiledTempoMap,
    reference_id: ClipId,
    recorded_id: ClipId,
    range: BeatRange,
    applied: i32,
) -> Result<CalibrationMeasurement, Status> {
    let start = tempo.beat_to_seconds(range.start_beat);
    let end = tempo.beat_to_seconds(range.end_beat);
    if reference_id == recorded_id
        || !range.start_beat.is_finite()
        || !range.end_beat.is_finite()
        || range.start_beat < 0.0
        || end <= start
        || end - start > 2.0
    {
        return Err(Status::invalid_argument(
            "Choose two distinct audio clips and a calibration interval of up to two seconds",
        ));
    }
    let peak = |id| {
        let clip = state
            .all_clips()
            .find(|c| c.id == id)
            .ok_or_else(|| Status::not_found("Unknown calibration clip"))?;
        impulse(tempo, clip, start, end)
    };
    let reference_peak_sample = peak(reference_id)?;
    let recorded_peak_sample = peak(recorded_id)?;
    let measured_delay_samples = (i128::from(recorded_peak_sample)
        - i128::from(reference_peak_sample))
    .try_into()
    .map_err(|_| Status::invalid_argument("Implausible device delay"))?;
    Ok(CalibrationMeasurement {
        sample_rate: tempo.sample_rate,
        reference_peak_sample,
        recorded_peak_sample,
        measured_delay_samples,
        suggested_offset_samples: applied.saturating_add(measured_delay_samples),
    })
}

fn impulse(tempo: &CompiledTempoMap, clip: &Clip, from: f64, to: f64) -> Result<u64, Status> {
    let ClipContent::Audio(audio) = &clip.content else {
        return Err(Status::invalid_argument("Calibration requires audio clips"));
    };
    let path = Path::new(&audio.file_path);
    let (_, rate, duration) = humhum_audio::assets::audio_file_info(path)
        .map_err(|e| Status::failed_precondition(e.to_string()))?;
    let clip_time = tempo.beat_to_seconds(clip.start_beat);
    let start = (audio.trim_start_sec + (from - clip_time).max(0.0)) * f64::from(rate);
    let clip_end = tempo.beat_to_seconds(clip.start_beat + clip.duration_beats);
    let end = ((audio.trim_start_sec + to.min(clip_end) - clip_time).min(duration)
        * f64::from(rate))
    .round() as u64;
    let first = start.round() as u64;
    if end <= first {
        return Err(Status::invalid_argument(
            "Calibration range misses an audio clip",
        ));
    }
    let mut peak = 0.0f32;
    let mut peak_frame = first;
    let mut energy = 0.0f64;
    for block in (first..end).step_by(4096) {
        let n = (end - block).min(4096);
        let frames = humhum_audio::assets::source_extrema(path, block, n, n as usize)
            .map_err(|e| Status::failed_precondition(e.to_string()))?;
        for (i, [min, max]) in frames.into_iter().enumerate() {
            let value = min.abs().max(max.abs());
            energy += f64::from(value).powi(2);
            if value > peak {
                peak = value;
                peak_frame = block + i as u64;
            }
        }
    }
    let rms = (energy / (end - first) as f64).sqrt();
    if peak < 0.003 || f64::from(peak) < 4.0 * rms {
        return Err(Status::failed_precondition(
            "No isolated calibration impulse detected in the range",
        ));
    }
    let at = clip_time + peak_frame as f64 / f64::from(rate) - audio.trim_start_sec;
    Ok((at.max(0.0) * f64::from(tempo.sample_rate)).round() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use humhum_schema::{AudioClip, TempoPoint};

    #[test]
    fn returns_signed_sample_difference_after_source_trim() {
        let dir = tempfile::tempdir().unwrap();
        let pulse = |name: &str, at: u32, trim: u32| {
            let path = dir.path().join(format!("{name}.wav"));
            let mut writer = hound::WavWriter::create(
                &path,
                hound::WavSpec {
                    channels: 1,
                    sample_rate: 48_000,
                    bits_per_sample: 16,
                    sample_format: hound::SampleFormat::Int,
                },
            )
            .unwrap();
            for i in 0..12_000 {
                writer
                    .write_sample(if i == at { -25_000_i16 } else { 0 })
                    .unwrap();
            }
            writer.finalize().unwrap();
            Clip {
                id: ClipId::new(),
                name: name.into(),
                start_beat: 4.,
                duration_beats: 0.4,
                muted: false,
                content: ClipContent::Audio(AudioClip {
                    generation: None,
                    warp: None,
                    file_path: path.to_string_lossy().into_owned(),
                    trim_start_sec: f64::from(trim) / 48_000.,
                    gain_db: 0.,
                    fade_in_ms: 0.,
                    fade_out_ms: 0.,
                    source_window: None,
                }),
            }
        };
        let mut state = (*humhum_state::ProjectStore::with_demo().current_state()).clone();
        let reference = pulse("ref", 2400, 100);
        let recorded = pulse("loop", 2880, 100);
        let (r, c) = (reference.id, recorded.id);
        state.tracks[0].clips.extend([reference, recorded]);
        let tempo = CompiledTempoMap::build(
            48_000,
            &[TempoPoint {
                beat: 0.,
                bpm: 120.,
            }],
        )
        .unwrap();
        let range = BeatRange {
            start_beat: 4.,
            end_beat: 4.4,
        };
        let report = measure(&state, &tempo, r, c, range, 32).unwrap();
        assert_eq!(report.reference_peak_sample, 96_000 + 2300);
        assert_eq!(
            (
                report.measured_delay_samples,
                report.suggested_offset_samples
            ),
            (480, 512)
        );
        assert_eq!(
            measure(&state, &tempo, c, r, range, 0)
                .unwrap()
                .measured_delay_samples,
            -480
        );
    }
}
