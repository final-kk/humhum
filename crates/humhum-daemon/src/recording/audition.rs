use humhum_compiler::CompiledTempoMap;
use humhum_schema::{BeatRange, ProjectState, TrackKind, takes::AuditionSource};
use std::{io::Cursor, path::Path, sync::Arc};
use tonic::Status;

pub(crate) fn select(
    state: &mut Arc<ProjectState>,
    source: &AuditionSource,
    range: BeatRange,
) -> Result<(), Status> {
    let tempo = CompiledTempoMap::build(state.global.sample_rate, &state.global.tempo_map)
        .map_err(|e| Status::invalid_argument(e.to_string()))?;
    if !range.start_beat.is_finite()
        || !range.end_beat.is_finite()
        || range.start_beat < 0.0
        || range.end_beat <= range.start_beat
        || tempo
            .beat_to_sample(range.end_beat)
            .saturating_sub(tempo.beat_to_sample(range.start_beat))
            > u64::from(tempo.sample_rate) * 8
    {
        return Err(Status::invalid_argument(
            "Choose a beat range of up to eight seconds at the selected project's tempo",
        ));
    }
    let (id, take_id, solo) = match source {
        AuditionSource::Mix | AuditionSource::History { .. } => return Ok(()),
        AuditionSource::Take {
            group_id,
            take_id,
            solo,
        } => (*group_id, Some(*take_id), *solo),
        AuditionSource::Comp { group_id, solo } => (*group_id, None, *solo),
    };
    let published = (!state.frozen_outputs.is_empty()).then(|| Arc::clone(state));
    let state = Arc::make_mut(state);
    let group = state
        .take_groups
        .iter()
        .find(|g| g.id == id)
        .ok_or_else(|| Status::not_found("Unknown take group"))?;
    let track_id = group.track_id;
    let track = state
        .tracks
        .iter_mut()
        .find(|t| t.id == group.track_id)
        .ok_or_else(|| Status::not_found("Missing take track"))?;
    if let Some(id) = take_id {
        let take = group
            .takes
            .iter()
            .find(|t| t.id == id)
            .ok_or_else(|| Status::not_found("Unknown take in group"))?;
        if range.end_beat <= take.start_beat
            || range.start_beat >= take.start_beat + take.duration_beats
        {
            return Err(Status::invalid_argument(
                "Audition range does not intersect the take",
            ));
        }
        track
            .clips
            .retain(|clip| !solo && !group.comp.iter().any(|s| s.owns(clip.id)));
        track.clips.push(take.clone());
    } else if solo {
        track
            .clips
            .retain(|clip| group.comp.iter().any(|s| s.owns(clip.id)));
    }
    if solo {
        for t in &mut state.tracks {
            t.mixer.solo = false;
            if t.kind != TrackKind::Bus {
                t.mixer.mute = t.id != group.track_id;
            }
        }
    }
    if let Some(published) = published {
        // Frozen buses and sidechain-dependent effects may also contain the published take.
        let affected: std::collections::HashSet<_> = published
            .frozen_outputs
            .iter()
            .filter(|port| {
                (port.stale && humhum_state::freeze_uses_track(state, port.track_id, track_id))
                    || humhum_state::frozen_signal_changed(&published, state, port.track_id)
            })
            .map(|port| port.track_id)
            .collect();
        state
            .frozen_outputs
            .retain(|port| !affected.contains(&port.track_id));
    }
    state.take_groups.clear();
    Ok(())
}

pub(crate) fn preview_wav(path: &Path) -> Result<Vec<u8>, String> {
    let audio =
        humhum_audio::assets::load_audio_stereo(path, Some(24_000)).map_err(|e| e.to_string())?;
    if audio.len() > 24_000 * 8 + 1 {
        return Err("Audition exceeded eight seconds".into());
    }
    let mut wav = Cursor::new(Vec::new());
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: 24_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::new(&mut wav, spec).map_err(|e| e.to_string())?;
    for (left, right) in audio.left.iter().zip(&audio.right) {
        for sample in [left, right] {
            writer
                .write_sample((sample.clamp(-1.0, 1.0) * 32767.0).round() as i16)
                .map_err(|e| e.to_string())?;
        }
    }
    writer.finalize().map_err(|e| e.to_string())?;
    Ok(wav.into_inner())
}
