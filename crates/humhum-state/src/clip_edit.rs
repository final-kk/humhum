use crate::error::StateError;
use humhum_schema::numeric::{Domain, beat_sum};
use humhum_schema::vocal::VocalPoint;
use humhum_schema::{Clip, ClipContent, ClipId, ExpressionPoint, SymbolicClip, TempoPoint};

pub(crate) fn split_clip(
    left: &mut Clip,
    beat: f64,
    right_id: ClipId,
    tempo: &[TempoPoint],
) -> Result<Clip, StateError> {
    let offset = beat_sum(beat, -left.start_beat);
    if !offset.is_finite() || offset <= 0.0 || offset >= left.duration_beats {
        return Err(StateError::Validation(
            "split must be inside the clip".into(),
        ));
    }
    let mut right = left.clone();
    let end_beat = beat_sum(left.start_beat, left.duration_beats);
    right.id = right_id;
    right.start_beat = beat;
    right.duration_beats = beat_sum(right.duration_beats, -offset);
    left.duration_beats = offset;
    match (&mut left.content, &mut right.content) {
        (ClipContent::Symbolic(left), ClipContent::Symbolic(right)) => {
            split_symbolic(left, right, offset)?
        }
        (ClipContent::Audio(left_audio), ClipContent::Audio(right_audio)) => {
            if let Some(warp)=&mut right_audio.warp {warp.offset_beats+=offset;}
            let window = left_audio.window();
            let elapsed = seconds_between(tempo, left.start_beat, beat);
            let leading_sec = window.leading_sec + elapsed;
            left_audio.source_window = Some(humhum_schema::project::AudioSourceWindow {
                trailing_sec: window.trailing_sec + seconds_between(tempo, beat, end_beat),
                ..window
            });
            right_audio.trim_start_sec = window.original_trim_sec + leading_sec;
            right_audio.source_window = Some(humhum_schema::project::AudioSourceWindow {
                leading_sec,
                fade_in_elapsed_sec: window.fade_in_elapsed_sec.map(|seconds| seconds + elapsed),
                ..window
            });
        }
        _ => unreachable!("right clip is cloned from left"),
    }
    Ok(right)
}

fn split_symbolic(
    left: &mut SymbolicClip,
    right: &mut SymbolicClip,
    offset: f64,
) -> Result<(), StateError> {
    if let Some(recipe) = &mut left.drummer {
        recipe.locked_ranges.retain_mut(|r| {r.end_beat=r.end_beat.min(offset); r.end_beat>r.start_beat});
    }
    if let Some(recipe) = &mut right.drummer {
        recipe.locked_ranges.retain_mut(|r| {
            r.start_beat = (beat_sum(r.start_beat, -offset)).max(0.);
            r.end_beat = beat_sum(r.end_beat, -offset);
            r.end_beat > r.start_beat
        });
    }
    left.midi_events.retain(|event| event.beat < offset);
    right.midi_events.retain_mut(|event| {
        if event.beat < offset { return false; }
        event.beat = beat_sum(event.beat,-offset);
        true
    });
    left.notes.retain_mut(|note| {
        if note.start_beat >= offset {
            return false;
        }
        note.duration_beats = note.duration_beats.min(beat_sum(offset, -note.start_beat));
        true
    });
    right.notes.retain_mut(|note| {
        let end = beat_sum(note.start_beat, note.duration_beats);
        if end <= offset {
            return false;
        }
        let start = note.start_beat.max(offset);
        note.start_beat = beat_sum(start, -offset);
        if start == offset {
            note.duration_beats = beat_sum(end, -start);
        }
        true
    });
    for (left, right) in left
        .expression_lanes
        .iter_mut()
        .zip(&mut right.expression_lanes)
    {
        let Some(last) = left.points.last() else {
            continue;
        };
        let before = left.points.iter().rev().find(|point| point.beat <= offset);
        let after = left.points.iter().find(|point| point.beat >= offset);
        let value = match (before, after) {
            (Some(a), Some(b)) if a.beat < b.beat => {
                a.value + (b.value - a.value) * ((offset - a.beat) / (b.beat - a.beat)) as f32
            }
            (Some(a), _) => a.value,
            (_, Some(b)) => b.value,
            _ => last.value,
        };
        let value = Domain::Unit.f32(value).map_err(StateError::Validation)?;
        left.points.retain(|point| point.beat < offset);
        left.points.push(ExpressionPoint {
            beat: offset,
            value,
        });
        right.points.retain_mut(|point| {
            if point.beat <= offset {
                return false;
            }
            point.beat = beat_sum(point.beat, -offset);
            true
        });
        right.points.insert(0, ExpressionPoint { beat: 0.0, value });
    }
    if let (Some(left_score), Some(right_score)) = (&mut left.vocal, &mut right.vocal) {
        crate::vocal::retain_notes(left_score, &left.notes.iter().map(|note| note.id).collect());
        crate::vocal::retain_notes(
            right_score,
            &right.notes.iter().map(|note| note.id).collect(),
        );
        left_score.tuning.regions = left_score
            .tuning
            .regions
            .iter()
            .filter(|r| r.start_beat < offset)
            .map(|r| crate::vocal::slice(r, r.start_beat, r.end_beat.min(offset), 0.))
            .collect();
        right_score.tuning.regions = right_score
            .tuning
            .regions
            .iter()
            .filter(|r| r.end_beat > offset)
            .map(|r| crate::vocal::slice(r, r.start_beat.max(offset), r.end_beat, offset))
            .collect();
        for (parameter, first) in &mut left_score.curves {
            let Some(second) = right_score.curves.get_mut(parameter) else {
                continue;
            };
            let index = first.partition_point(|point| point.beat < offset);
            let (before, after) = (
                index.checked_sub(1).and_then(|i| first.get(i)),
                first.get(index),
            );
            let value = match (before, after) {
                (Some(a), Some(b)) => {
                    a.value + (b.value - a.value) * ((offset - a.beat) / (b.beat - a.beat)) as f32
                }
                (Some(point), None) | (None, Some(point)) => point.value,
                (None, None) => continue,
            };
            let value = crate::numeric::vocal_domain(*parameter)
                .f32(value)
                .map_err(StateError::Validation)?;
            first.truncate(index);
            first.push(VocalPoint {
                beat: offset,
                value,
            });
            second.retain_mut(|point| {
                if point.beat <= offset {
                    return false;
                }
                point.beat = beat_sum(point.beat, -offset);
                true
            });
            second.insert(0, VocalPoint { beat: 0.0, value });
        }
    }
    Ok(())
}

pub(crate) fn seconds_between(tempo: &[TempoPoint], start: f64, end: f64) -> f64 {
    if end < start { return -seconds_between(tempo, end, start); }
    let mut beat = start;
    let mut bpm = tempo
        .iter()
        .rev()
        .find(|point| point.beat <= start)
        .map_or(120.0, |point| point.bpm);
    let mut seconds = 0.0;
    for point in tempo
        .iter()
        .filter(|point| point.beat > start && point.beat < end)
    {
        seconds += (point.beat - beat) * 60.0 / bpm;
        beat = point.beat;
        bpm = point.bpm;
    }
    seconds + (end - beat) * 60.0 / bpm
}
