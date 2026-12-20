use crate::constraints::resolve_track_notes;
use humhum_schema::{NoteId, ProjectState, SemanticNote, TrackId};
use std::collections::BTreeMap;

/// These are resolved score events, before articulation lowering, plugins and mixing.
pub type Performance = BTreeMap<(TrackId, NoteId), SemanticNote>;

pub fn performance(state: &ProjectState) -> Performance {
    resolve_track_notes(state)
        .into_iter()
        .flat_map(|(track, events)| events.into_iter().map(move |(_, n)| ((track, n.id), n)))
        .collect()
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct PerformanceDiff {
    pub added: usize,
    pub removed: usize,
    pub pitches: usize,
    pub onsets: usize,
    pub durations: usize,
    pub velocities: usize,
    pub expression: usize,
}

pub fn compare(before: &Performance, after: &Performance) -> PerformanceDiff {
    let mut changes = PerformanceDiff::default();
    for (id, n) in before {
        let Some(next) = after.get(id) else {
            changes.removed += 1;
            continue;
        };
        changes.pitches += usize::from(n.pitch != next.pitch);
        changes.onsets += usize::from(n.start_beat != next.start_beat);
        changes.durations += usize::from(n.duration_beats != next.duration_beats);
        changes.velocities += usize::from(n.velocity != next.velocity);
        changes.expression += usize::from(
            n.performance != next.performance
                || n.articulation != next.articulation
                || n.humanize_offset_ms != next.humanize_offset_ms
                || n.channel != next.channel,
        );
    }
    changes.added = after.keys().filter(|id| !before.contains_key(*id)).count();
    changes
}

/// Copy only when constraints actually need realization. Keep clip-local notation
/// and expression intact and put pattern-only events in a separate editable clip.
pub fn editable(state: &ProjectState) -> std::borrow::Cow<'_, ProjectState> {
    use humhum_schema::{Clip, ClipContent, ClipId, SymbolicClip};
    if state.constraints.is_empty() {
        return std::borrow::Cow::Borrowed(state);
    }
    let mut live = resolve_track_notes(state);
    let mut out = state.clone();
    for track in &mut out.tracks {
        let events = live.remove(&track.id).unwrap_or_default();
        let mut pitches: BTreeMap<_, _> = events.iter().map(|(_, n)| (n.id, n.pitch)).collect();
        for clip in &mut track.clips {
            if !clip.muted
                && let ClipContent::Symbolic(data) = &mut clip.content
            {
                for n in &mut data.notes {
                    if let Some(p) = pitches.remove(&n.id) {
                        n.pitch = p;
                    }
                }
            }
        }
        if pitches.is_empty() {
            continue;
        }
        let notes: Vec<_> = events
            .into_iter()
            .filter_map(|(_, n)| pitches.contains_key(&n.id).then_some(n))
            .collect();
        let duration_beats = notes
            .iter()
            .map(|n| n.start_beat + n.duration_beats)
            .fold(0., f64::max);
        track.clips.push(Clip {
            id: ClipId::from_uuid(uuid::Uuid::new_v5(
                &track.id.as_uuid(),
                b"resolved arrangement",
            )),
            muted: false,
            name: "Resolved harmony".into(),
            start_beat: 0.,
            duration_beats,
            content: ClipContent::Symbolic(SymbolicClip {
                notes,
                ..Default::default()
            }),
        });
    }
    out.constraints.clear();
    out.global.composition = None;
    std::borrow::Cow::Owned(out)
}
