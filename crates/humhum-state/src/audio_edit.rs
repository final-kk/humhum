use crate::StateError;
use crate::clip_edit::{seconds_between, split_clip};
use humhum_schema::media::{
    CrossfadeEvents, EditAudioEvent, EditTimelineRange, RangeAction, RelinkAudioMedia,
};
use humhum_schema::{
    AudioClip, Clip, ClipContent, ClipId, NoteId, ProjectState, TempoPoint, Track, TrackId,
};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

use humhum_schema::numeric::beat_sum;

fn invalid(message: &str) -> StateError {
    StateError::Validation(message.into())
}

fn event_mut(
    state: &mut ProjectState,
    track_id: TrackId,
    clip_id: ClipId,
) -> Result<&mut Clip, StateError> {
    state
        .tracks
        .iter_mut()
        .find(|t| t.id == track_id)
        .ok_or(StateError::TrackNotFound(track_id))?
        .clips
        .iter_mut()
        .find(|c| c.id == clip_id)
        .ok_or(StateError::ClipNotFound { track_id, clip_id })
}

fn audio_mut(event: &mut Clip) -> Result<&mut AudioClip, StateError> {
    match &mut event.content {
        ClipContent::Audio(audio) => Ok(audio),
        _ => Err(invalid("select an audio event")),
    }
}

pub(crate) fn change_event(
    state: &mut ProjectState,
    edit: EditAudioEvent,
) -> Result<(), StateError> {
    let tempo = state.global.tempo_map.clone();
    let event = event_mut(state, edit.track_id, edit.clip_id)?;
    let changes = edit.changes;
    if changes == Default::default() {
        audio_mut(event)?;
        return Ok(());
    }
    let old_end = beat_sum(event.start_beat, event.duration_beats);
    let start = changes.left_beat.unwrap_or(event.start_beat);
    let end = changes.right_beat.unwrap_or(old_end);
    if !(start.is_finite() && end.is_finite() && start >= 0.0 && end > start) {
        return Err(invalid("audio event edges must form a positive interval"));
    }
    let left_change = seconds_between(&tempo, event.start_beat, start);
    let original_start = event.start_beat;
    let right_change = seconds_between(&tempo, end, old_end);
    let event_audio = audio_mut(event)?;
    if let Some(warp)=&mut event_audio.warp {
        warp.offset_beats+=start-original_start;
        if let Some(new_trim)=changes.source_start_sec {
            let shift=((new_trim-event_audio.trim_start_sec-left_change)*f64::from(warp.source_rate)).round() as i64;
            for a in &mut warp.anchors {
                a.frame=a.frame.checked_add_signed(shift).ok_or_else(||invalid("warp anchor moved outside the source"))?;
            }
        }
    }
    let previous = event_audio.window();
    let mut window = previous;
    let elapsed =
        (previous.fade_in_elapsed_sec.unwrap_or(previous.leading_sec) + left_change).max(0.0);
    window.trailing_sec = (previous.trailing_sec + right_change).max(0.0);
    let trim = changes
        .source_start_sec
        .unwrap_or(event_audio.trim_start_sec + left_change);
    if !trim.is_finite() || trim < 0.0 {
        return Err(invalid("audio edit precedes the beginning of the source"));
    }
    if changes.source_start_sec.is_some() || previous.leading_sec + left_change < 0.0 {
        window.original_trim_sec = trim;
        window.leading_sec = 0.0;
    } else {
        window.leading_sec += left_change;
    }
    let fade_elapsed = if changes.fade_in_ms.is_some() {
        0.0
    } else {
        elapsed
    };
    window.fade_in_elapsed_sec = (fade_elapsed != window.leading_sec).then_some(fade_elapsed);
    if let Some(value) = changes.gain_db {
        event_audio.gain_db = value;
    }
    if let Some(value) = changes.fade_in_ms {
        event_audio.fade_in_ms = value;
    }
    if let Some(value) = changes.fade_out_ms {
        event_audio.fade_out_ms = value;
        window.trailing_sec = 0.0;
    }
    event_audio.trim_start_sec = trim;
    event_audio.source_window =
        (window.leading_sec != 0.0 || window.trailing_sec != 0.0 || fade_elapsed != 0.0)
            .then_some(window);
    event.start_beat = start;
    if changes.left_beat.is_some() || changes.right_beat.is_some() {
        event.duration_beats = beat_sum(end, -start);
    }
    Ok(())
}

pub(crate) fn crossfade(state: &mut ProjectState, args: CrossfadeEvents) -> Result<(), StateError> {
    let left = event_mut(state, args.track_id, args.left_clip_id)?;
    let left_start = left.start_beat;
    let end = left_start + left.duration_beats;
    let right = event_mut(state, args.track_id, args.right_clip_id)?;
    let start = right.start_beat;
    if args.left_clip_id == args.right_clip_id
        || start < left_start
        || start >= end
        || start + right.duration_beats < end
    {
        return Err(invalid(
            "crossfade needs a left and a right audio event overlapping at their facing edges",
        ));
    }
    let length = (seconds_between(&state.global.tempo_map, start, end) * 1000.0) as f32;
    for (clip_id, fade_in_ms, fade_out_ms) in [
        (args.left_clip_id, None, Some(length)),
        (args.right_clip_id, Some(length), None),
    ] {
        change_event(
            state,
            EditAudioEvent {
                track_id: args.track_id,
                clip_id,
                changes: humhum_schema::media::AudioEventChanges {
                    fade_in_ms,
                    fade_out_ms,
                    ..Default::default()
                },
            },
        )?;
    }
    Ok(())
}

pub(crate) fn relink(state: &mut ProjectState, args: RelinkAudioMedia) -> Result<(), StateError> {
    let path = std::path::Path::new(&args.replacement_path);
    if humhum_paths::validate_relative(&args.replacement_path).is_err() || !args.replacement_path.starts_with("media/")
        || !path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("wav") || ext.eq_ignore_ascii_case("flac"))
    {
        return Err(invalid("relink requires a project media WAV or FLAC reference"));
    }
    let source = state
        .tracks
        .iter()
        .filter(|t| t.id == args.track_id)
        .flat_map(|t| &t.clips)
        .chain(
            state
                .take_groups
                .iter()
                .filter(|g| g.track_id == args.track_id)
                .flat_map(|g| &g.takes),
        )
        .find(|c| c.id == args.clip_id)
        .ok_or(StateError::ClipNotFound {
            track_id: args.track_id,
            clip_id: args.clip_id,
        })?;
    let ClipContent::Audio(audio) = &source.content else {
        return Err(invalid("select an audio event"));
    };
    let original = audio.file_path.clone();
    for clip in state.all_clips_mut() {
        if let ClipContent::Audio(audio) = &mut clip.content
            && audio.file_path == original
        {
            audio.generation = None;
            audio.file_path.clone_from(&args.replacement_path);
        }
    }
    Ok(())
}

fn piece_id(operation: ClipId, original: ClipId, role: &[u8]) -> ClipId {
    let seed = Uuid::new_v5(&operation.as_uuid(), original.as_uuid().as_bytes());
    ClipId::from_uuid(Uuid::new_v5(&seed, role))
}

pub(crate) fn reidentify_notes(clip: &mut Clip) {
    let ClipContent::Symbolic(content) = &mut clip.content else {
        return;
    };
    let mapping: HashMap<_, _> = content
        .notes
        .iter()
        .map(|n| {
            (
                n.id,
                NoteId::from_uuid(Uuid::new_v5(&clip.id.as_uuid(), n.id.as_uuid().as_bytes())),
            )
        })
        .collect();
    for note in &mut content.notes {
        note.id = mapping[&note.id];
        if let Some(p) = &mut note.performance {
            p.transition_from = p.transition_from.and_then(|id| mapping.get(&id).copied());
        }
    }
    if let Some(score) = &mut content.vocal {
        for syllable in &mut score.syllables {
            for id in &mut syllable.note_ids {
                if let Some(replacement) = mapping.get(id) { *id = *replacement; }
            }
        }
        score.vibrato = std::mem::take(&mut score.vibrato)
            .into_iter()
            .filter_map(|(id, value)| Some((*mapping.get(&id)?, value)))
            .collect();
    }
}

pub(crate) fn edit_range(
    state: &mut ProjectState,
    operation_id: ClipId,
    edit: EditTimelineRange,
) -> Result<(), StateError> {
    let tracks: HashSet<_> = edit.track_ids.iter().copied().collect();
    if tracks.is_empty()
        || tracks.len() != edit.track_ids.len()
        || tracks
            .iter()
            .any(|id| !state.tracks.iter().any(|t| t.id == *id))
    {
        return Err(invalid(
            "range edit needs a list of distinct existing tracks",
        ));
    }
    let range = edit.range;
    let destination = match edit.operation {
        RangeAction::Delete => None,
        RangeAction::CopyTo { destination_beat } | RangeAction::MoveTo { destination_beat } => {
            Some(destination_beat)
        }
    };
    if !(range.start_beat.is_finite()
        && range.end_beat.is_finite()
        && range.start_beat >= 0.0
        && range.end_beat > range.start_beat)
        || destination.is_some_and(|beat| !beat.is_finite() || beat < 0.0)
    {
        return Err(invalid("invalid range edit positions"));
    }
    let mut hits = 0;
    for track in state
        .tracks
        .iter_mut()
        .filter(|track| tracks.contains(&track.id))
    {
        hits += splice_track(
            track,
            operation_id,
            &edit,
            destination,
            &state.global.tempo_map,
            &mut state.take_groups,
            None,
        )?;
    }
    if hits == 0 {
        return Err(invalid("range contains no events on the selected tracks"));
    }
    Ok(())
}

pub(crate) fn splice_track(
    track: &mut Track,
    op: ClipId,
    edit: &EditTimelineRange,
    destination: Option<f64>,
    tempo: &[TempoPoint],
    groups:&mut [humhum_schema::takes::TakeGroup],
    only:Option<&HashSet<ClipId>>,
) -> Result<usize, StateError> {
    let mut hits = 0;
    let copy = matches!(edit.operation, RangeAction::CopyTo { .. });
    for mut clip in std::mem::take(&mut track.clips) {
        let first = edit.range.start_beat.max(clip.start_beat);
        let last = edit
            .range
            .end_beat
            .min(beat_sum(clip.start_beat,clip.duration_beats));
        if last <= first || only.is_some_and(|members|!members.contains(&clip.id)) {
            track.clips.push(clip);
            continue;
        }
        hits += 1;
        let id = clip.id;
        if copy {
            track.clips.push(clip.clone());
        }
        if first > clip.start_beat {
            let middle = split_clip(&mut clip, first, piece_id(op, id, b"middle"), tempo)?;
            if !copy {
                crate::takes::register_child(groups,track.id,id,middle.id);
                track.clips.push(clip);
            }
            clip = middle;
        }
        if last < beat_sum(clip.start_beat, clip.duration_beats) {
            let mut after = split_clip(&mut clip, last, piece_id(op, id, b"after"), tempo)?;
            if !copy {
                crate::takes::register_child(groups,track.id,id,after.id);
                reidentify_notes(&mut after);
                track.clips.push(after);
            }
        }
        if let Some(beat) = destination {
            clip.start_beat = beat_sum(beat, beat_sum(first, -edit.range.start_beat));
            if copy {
                clip.id = piece_id(op, id, b"copy");
            } else {
                crate::takes::detach(groups,track.id,clip.id);
            }
            if clip.id != id {
                reidentify_notes(&mut clip);
            }
            track.clips.push(clip);
        } else {
            crate::takes::detach(groups,track.id,clip.id);
        }
    }
    Ok(hits)
}
