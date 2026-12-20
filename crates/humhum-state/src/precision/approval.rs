use super::impact::Impact;
use humhum_music::diff::{compare, performance};
use humhum_schema::{
    ApprovalReview, Clip, ClipContent, ProjectState, SemanticNote, SymbolicClip, Track,
    approval::{
        ChordReview, ClipReview, GlobalChange, NoteCounts, NoteEdit, PlayedCounts, ReviewChange,
        ReviewNote, TrackReview,
    },
};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::Hash;

// Global limits per approval, not per track or clip.
const TRACK_LIMIT: usize = 128;
const CLIP_LIMIT: usize = 512;
const NOTE_LIMIT: usize = 2048;
const CHORD_LIMIT: usize = 256;

pub fn review(before: &ProjectState, after: &ProjectState) -> ApprovalReview {
    analyze(before, after, None)
}

// Match by identity, retaining project order rather than the hash table's iteration order.
fn changed<'a, T: PartialEq, I: Eq + Hash>(
    before: &'a [T],
    after: &'a [T],
    id: impl Fn(&T) -> I,
    mut visit: impl FnMut(Option<&'a T>, Option<&'a T>, &'a T, ReviewChange),
) {
    let mut next: HashMap<_, _> = after.iter().map(|item| (id(item), item)).collect();
    for old in before {
        match next.remove(&id(old)) {
            Some(new) if new == old => {}
            Some(new) => visit(Some(old), Some(new), new, ReviewChange::Updated),
            None => visit(Some(old), None, old, ReviewChange::Removed),
        }
    }
    if !next.is_empty() {
        for new in after.iter().filter(|item| next.contains_key(&id(item))) {
            visit(None, Some(new), new, ReviewChange::Added);
        }
    }
}

fn project_changes(
    before: &ProjectState,
    after: &ProjectState,
    automation: bool,
) -> ApprovalReview {
    let a = &before.global;
    let b = &after.global;
    let mut summary = ApprovalReview {
        meter: a.time_signatures.clone(),
        master: before.master != after.master,
        structure: before
            .tracks
            .iter()
            .map(|t| t.id)
            .ne(after.tracks.iter().map(|t| t.id)),
        ..Default::default()
    };
    for (kind, differs) in [
        (GlobalChange::ProjectName, before.name != after.name),
        (
            GlobalChange::Constraints,
            before.constraints != after.constraints,
        ),
        (GlobalChange::Takes, before.take_groups != after.take_groups),
        (
            GlobalChange::FrozenOutputs,
            before.frozen_outputs != after.frozen_outputs,
        ),
        (GlobalChange::Composition, a.composition != b.composition),
        (GlobalChange::SampleRate, a.sample_rate != b.sample_rate),
        (
            GlobalChange::Tempo,
            a.tempo_map != b.tempo_map || a.imported_midi_tempo != b.imported_midi_tempo,
        ),
        (GlobalChange::Meter, a.time_signatures != b.time_signatures),
        (GlobalChange::Key, a.key_signature != b.key_signature),
        (GlobalChange::Sections, a.sections != b.sections),
        (GlobalChange::LoopRegion, a.loop_region != b.loop_region),
        (
            GlobalChange::ProjectEnd,
            a.project_end_beat != b.project_end_beat,
        ),
    ] {
        if differs {
            summary.global.push(kind);
        }
    }
    if automation && !before.automation.is_empty() {
        let lanes: HashSet<_> = after
            .automation
            .iter()
            .map(|lane| (lane.track_id, lane.target))
            .collect();
        summary.removed_automation = before
            .automation
            .iter()
            .filter(|lane| !lanes.contains(&(lane.track_id, lane.target)))
            .count();
    }
    changed(
        &a.chord_track,
        &b.chord_track,
        |c| c.id,
        |old, new, chord, _| {
            summary.chord_count += 1;
            if summary.chord_count <= CHORD_LIMIT {
                summary.chords.push(ChordReview {
                    before: old.map(|c| c.label.clone()),
                    after: new.map(|c| c.label.clone()),
                    beat: chord.start_beat,
                });
            } else {
                summary.truncated = true;
            }
        },
    );
    summary
}

// Ordinary command previews share the comparison but need no review rows or metadata.
pub(super) fn analyze(
    before: &ProjectState,
    after: &ProjectState,
    legacy: Option<&mut Impact>,
) -> ApprovalReview {
    let detailed = legacy.is_none();
    let automation = before.automation != after.automation;
    let mut summary = if detailed {
        project_changes(before, after, automation)
    } else {
        ApprovalReview::default()
    };
    summary.automation = automation;
    summary.routing = before.audio_routes != after.audio_routes;
    let played = compare(&performance(before), &performance(after));
    let names: HashMap<_, _> = before
        .tracks
        .iter()
        .chain(&after.tracks)
        .map(|t| (t.id, &t.name))
        .collect();
    let mut buses = BTreeSet::new();
    let mut builder = Builder { summary, legacy };
    changed(
        &before.tracks,
        &after.tracks,
        |t| t.id,
        |old, new, track, change| {
            if detailed || old.is_some() {
                for t in old.into_iter().chain(new) {
                    let output = match t.mixer.output_target {
                        humhum_schema::OutputTarget::Bus { bus_id } => Some(bus_id),
                        _ => None,
                    };
                    let targets = t.sends.iter().map(|s| s.target_bus).chain(output);
                    buses.extend(targets.filter_map(|id| names.get(&id).copied()));
                }
            }
            builder.track(old, new, track, change);
        },
    );
    let mut summary = builder.summary;
    summary.shared |= summary.track_count > 0
        && [before, after]
            .iter()
            .any(|s| !s.audio_routes.is_empty() || !s.master.dsp_chain.is_empty());
    if let Some(impact) = builder.legacy {
        impact.played = played;
        impact.shared_buses = buses.into_iter().cloned().collect();
    } else {
        summary.shared |= !buses.is_empty() || summary.master || summary.routing;
        summary.truncated |= buses.len() > TRACK_LIMIT;
        summary.shared_buses = buses.into_iter().take(TRACK_LIMIT).cloned().collect();
        summary.played = PlayedCounts {
            added: played.added,
            removed: played.removed,
            pitches: played.pitches,
            onsets: played.onsets,
            durations: played.durations,
            velocities: played.velocities,
            expression: played.expression,
        };
    }
    summary
}

struct Builder<'a> {
    summary: ApprovalReview,
    legacy: Option<&'a mut Impact>,
}

impl Builder<'_> {
    fn track(
        &mut self,
        old: Option<&Track>,
        new: Option<&Track>,
        track: &Track,
        change: ReviewChange,
    ) {
        let mut row = TrackReview {
            change,
            ..Default::default()
        };
        if let (Some(a), Some(b)) = (old, new) {
            row.source = a.source != b.source || a.profile_id != b.profile_id;
            row.mixer = a.mixer.volume_db != b.mixer.volume_db
                || a.mixer.pan != b.mixer.pan
                || a.mixer.mute != b.mixer.mute
                || a.mixer.solo != b.mixer.solo;
            row.effects = a.dsp_chain != b.dsp_chain;
            row.routing = a.sends != b.sends
                || (self.legacy.is_none()
                    && (a.mixer.output_target != b.mixer.output_target || a.input != b.input));
            row.structure = a.kind != b.kind
                || a.name != b.name
                || a.color != b.color
                || a.color_mode != b.color_mode;
        } else {
            row.structure = true;
            row.routing = !track.sends.is_empty()
                || (self.legacy.is_none()
                    && !matches!(
                        track.mixer.output_target,
                        humhum_schema::OutputTarget::Master
                    ));
        }
        self.summary.track_count += 1;
        self.summary.sources += usize::from(row.source);
        self.summary.mixers += usize::from(row.mixer);
        self.summary.effects += usize::from(row.effects);
        self.summary.routing |= row.routing;
        self.summary.shared |= old
            .into_iter()
            .chain(new)
            .any(|t| !t.sends.is_empty() || !t.dsp_chain.is_empty());
        self.summary.added_tracks += usize::from(old.is_none());
        self.summary.removed_tracks += usize::from(new.is_none());
        let a = old.map_or(&[][..], |t| t.clips.as_slice());
        let b = new.map_or(&[][..], |t| t.clips.as_slice());
        row.structure |= a.iter().map(|c| c.id).ne(b.iter().map(|c| c.id));
        changed(
            a,
            b,
            |c| c.id,
            |old, new, clip, change| {
                let mut detail = self.clip(old, new, clip, change);
                if self.legacy.is_some() {
                    return;
                }
                row.structure |= detail.structure;
                add_counts(&mut row.notes, detail.notes);
                if self.summary.clip_count <= CLIP_LIMIT {
                    detail.name = clip.name.clone();
                    row.clips.push(detail);
                } else {
                    self.summary.truncated = true;
                }
            },
        );
        if self.legacy.is_some() {
            return;
        }
        self.summary.structure |= row.structure;
        if self.summary.track_count <= TRACK_LIMIT {
            row.name = track.name.clone();
            self.summary.tracks.push(row);
        } else {
            self.summary.truncated = true;
        }
    }

    fn clip(
        &mut self,
        old: Option<&Clip>,
        new: Option<&Clip>,
        clip: &Clip,
        change: ReviewChange,
    ) -> ClipReview {
        self.summary.clip_count += 1;
        self.summary.added_clips += usize::from(old.is_none());
        self.summary.removed_clips += usize::from(new.is_none());
        let a = old.and_then(symbolic);
        let b = new.and_then(symbolic);
        let mut row = ClipReview {
            change,
            start_beat: clip.start_beat,
            structure: match (old, new) {
                (Some(x), Some(y)) => {
                    x.name != y.name
                        || x.start_beat != y.start_beat
                        || x.duration_beats != y.duration_beats
                        || x.muted != y.muted
                        || match (a, b) {
                            (Some(s), Some(t)) => s.drummer != t.drummer,
                            _ => x.content != y.content,
                        }
                }
                _ => true,
            },
            vocal: a.and_then(|s| s.vocal.as_ref()) != b.and_then(|s| s.vocal.as_ref()),
            controllers: a.map_or(&[][..], |s| s.midi_events.as_slice())
                != b.map_or(&[][..], |s| s.midi_events.as_slice())
                || a.map_or(&[][..], |s| s.expression_lanes.as_slice())
                    != b.map_or(&[][..], |s| s.expression_lanes.as_slice()),
            ..Default::default()
        };
        self.summary.lyric_clips += usize::from(row.vocal);
        self.summary.controllers += usize::from(row.controllers);
        let original_name = old.map_or("", |c| c.name.as_str());
        if row.vocal
            && let Some(voice) = a.and_then(|s| s.vocal.as_ref())
        {
            let next: HashSet<_> = b
                .and_then(|s| s.vocal.as_ref())
                .into_iter()
                .flat_map(|v| &v.syllables)
                .flat_map(|s| s.note_ids.iter().map(|id| (*id, &s.text)))
                .collect();
            for syllable in &voice.syllables {
                let lost = syllable
                    .note_ids
                    .iter()
                    .filter(|id| !next.contains(&(**id, &syllable.text)))
                    .count();
                row.lost_bindings += lost;
                if let Some(impact) = &mut self.legacy {
                    impact.lost_lyric(original_name, &syllable.text, lost);
                }
            }
            self.summary.lost_bindings += row.lost_bindings;
        }
        let start = old.map_or(0., |c| c.start_beat);
        changed(
            a.map_or(&[][..], |s| s.notes.as_slice()),
            b.map_or(&[][..], |s| s.notes.as_slice()),
            |n| n.id,
            |before, after, _, _| {
                let counts = &mut row.notes;
                counts.total += 1;
                counts.added += usize::from(before.is_none());
                counts.removed += usize::from(after.is_none());
                let mut expression = false;
                if let (Some(n), Some(m)) = (before, after) {
                    counts.pitch += usize::from(n.pitch != m.pitch);
                    counts.velocity += usize::from(n.velocity != m.velocity);
                    counts.timing += usize::from(
                        n.start_beat != m.start_beat || n.duration_beats != m.duration_beats,
                    );
                    expression = n.performance != m.performance
                        || n.humanize_offset_ms != m.humanize_offset_ms
                        || n.articulation != m.articulation
                        || n.channel != m.channel;
                    counts.expression += usize::from(expression);
                }
                let lost = before.is_some_and(|n| {
                    (n.performance.is_some() && after.is_none_or(|m| m.performance.is_none()))
                        || (!n.articulation.is_normal()
                            && after.is_none_or(|m| m.articulation.is_normal()))
                        || (n.humanize_offset_ms != 0.
                            && after.is_none_or(|m| m.humanize_offset_ms == 0.))
                });
                self.summary.removed_expression += usize::from(lost);
                if let Some(impact) = &mut self.legacy {
                    if let (Some(n), None) = (before, after) {
                        impact.removed_note(original_name, start, n, lost);
                    }
                } else if self.summary.notes.total + counts.total <= NOTE_LIMIT {
                    row.edits.push(NoteEdit {
                        before: before.map(|n| note(n, start)),
                        after: after.map(|n| note(n, clip.start_beat)),
                        expression,
                    });
                } else {
                    self.summary.truncated = true;
                }
            },
        );
        add_counts(&mut self.summary.notes, row.notes);
        row
    }
}

fn note(n: &SemanticNote, start: f64) -> ReviewNote {
    ReviewNote {
        beat: start + n.start_beat,
        duration: n.duration_beats,
        pitch: n.pitch,
        velocity: n.velocity,
        channel: n.channel,
    }
}

fn symbolic(clip: &Clip) -> Option<&SymbolicClip> {
    match &clip.content {
        ClipContent::Symbolic(score) => Some(score),
        _ => None,
    }
}

fn add_counts(sum: &mut NoteCounts, counts: NoteCounts) {
    sum.total += counts.total;
    sum.added += counts.added;
    sum.removed += counts.removed;
    sum.pitch += counts.pitch;
    sum.velocity += counts.velocity;
    sum.timing += counts.timing;
    sum.expression += counts.expression;
}

#[cfg(test)]
mod tests {
    use super::*;
    use humhum_schema::{
        Articulation, NoteId, OutputTarget, SoundSource,
        automation::{AutomationLane, AutomationTarget},
        vocal::{VocalScore, VocalSyllable},
    };

    fn keys(project: &mut ProjectState) -> &mut SymbolicClip {
        let ClipContent::Symbolic(clip) = &mut project.tracks[0].clips[0].content else {
            panic!("missing keys score")
        };
        clip
    }

    #[test]
    fn ordinary_preview_skips_review_collections_and_retains_original_impact_rules() {
        let mut before = crate::create_demo_project();
        before.master.dsp_chain.clear();
        before.tracks[0].dsp_chain.clear();
        let mut after = before.clone();
        after.global.chord_track[0].label = "Dmaj7".into();
        after.tracks[0].mixer.output_target = OutputTarget::Bus {
            bus_id: after.tracks[1].id,
        };
        after.tracks[0].clips[0].name = "New name".into();
        keys(&mut after).notes.remove(0);
        let mut impact = Impact::default();
        let summary = analyze(&before, &after, Some(&mut impact));
        assert_eq!(summary.notes.removed, 1);
        assert_eq!(summary.tracks.capacity(), 0);
        assert_eq!(summary.meter.capacity(), 0);
        assert_eq!(summary.chords.capacity(), 0);
        assert_eq!(summary.shared_buses.capacity(), 0);
        let impact = crate::precision::impact(&before, &after);
        assert!(!impact.routing && !impact.shared);
        assert!(impact.details[0].starts_with(&before.tracks[0].clips[0].name));
        assert!(impact.shared_buses.contains(&after.tracks[1].name));
        let r = review(&before, &after);
        assert!(r.routing && r.shared);
        assert_eq!(r.notes.removed, impact.removed);
        assert_eq!(r.chord_count, 1);
        assert_eq!(r.tracks[0].clips[0].name, "New name");
    }

    #[test]
    fn counts_once_per_note_and_groups_absolute_positions_without_ids() {
        let mut before = crate::create_demo_project();
        before.tracks[0].clips[0].start_beat = 8.;
        let mut after = before.clone();
        let notes = &mut keys(&mut after).notes;
        notes[0].pitch += 1;
        notes[0].velocity = 0.5;
        notes[0].start_beat += 0.25;
        notes[0].duration_beats -= 0.25;
        notes[0].channel = 2;
        notes[1].id = NoteId::new();
        notes[1].pitch -= 1;
        notes.reverse();
        let r = review(&before, &after);
        assert_eq!((r.track_count, r.clip_count), (1, 1));
        assert!(!r.structure);
        assert_eq!(
            r.notes,
            NoteCounts {
                total: 3,
                added: 1,
                removed: 1,
                pitch: 1,
                velocity: 1,
                timing: 1,
                expression: 1
            }
        );
        assert_eq!(r.meter, before.global.time_signatures);
        assert_eq!(r.tracks[0].notes, r.notes);
        let row = &r.tracks[0].clips[0];
        assert_eq!(row.notes, r.notes);
        assert_eq!(row.edits[0].before.as_ref().unwrap().beat, 8.);
        assert_eq!(row.edits[0].after.as_ref().unwrap().beat, 8.25);
        assert!(row.edits[1].after.is_none() && row.edits[2].before.is_none());
        let json = serde_json::to_string(&r).unwrap();
        assert!(!json.contains(&keys(&mut before).notes[0].id.to_string()));
        assert_eq!(serde_json::from_str::<ApprovalReview>(&json).unwrap(), r);
    }

    #[test]
    fn moving_a_clip_does_not_rewrite_every_stored_note() {
        let before = crate::create_demo_project();
        let mut after = before.clone();
        after.tracks[0].clips[0].start_beat += 8.;
        let r = review(&before, &after);
        assert!(r.structure && r.tracks[0].structure && r.tracks[0].clips[0].structure);
        assert_eq!(r.notes.total, 0);
        assert!(r.global.is_empty());
    }

    #[test]
    fn changed_lyrics_and_removed_articulation_have_distinct_counts() {
        let mut before = crate::create_demo_project();
        let clip = keys(&mut before);
        clip.notes[0].articulation = Articulation::Accent;
        clip.notes[1].humanize_offset_ms = 5.;
        clip.vocal = Some(VocalScore {
            syllables: vec![VocalSyllable {
                note_ids: vec![clip.notes[0].id, clip.notes[1].id],
                text: "啊".into(),
                language: None,
                pronunciation: None,
                phonemes: Vec::new(),
                pronunciation_locked: false,
            }],
            ..Default::default()
        });
        let mut after = before.clone();
        let clip = keys(&mut after);
        clip.vocal.as_mut().unwrap().syllables[0].text = "啦".into();
        clip.notes[0].articulation = Articulation::Normal;
        clip.notes.remove(1);
        let r = review(&before, &after);
        assert_eq!((r.lyric_clips, r.lost_bindings), (1, 2));
        assert_eq!((r.notes.expression, r.removed_expression), (1, 2));
        assert_eq!(r.tracks[0].clips[0].lost_bindings, 2);
        let impact = crate::precision::impact(&before, &after);
        assert_eq!((impact.expression, impact.lost_bindings), (2, 2));
    }

    #[test]
    fn isolated_chord_change_has_indirect_pitches_only() {
        let before = crate::create_demo_project();
        let mut after = before.clone();
        after.global.chord_track[0].label = "Dmaj7".into();
        after.global.chord_track[0].root_pitch_class = 2;
        let r = review(&before, &after);
        assert_eq!((r.chord_count, r.notes.total, r.track_count), (1, 0, 0));
        assert_eq!(r.chords[0].before.as_deref(), Some("Cmaj7"));
        assert_eq!(r.chords[0].after.as_deref(), Some("Dmaj7"));
        assert!(r.played.pitches > 0 && r.global.is_empty());
    }

    #[test]
    fn global_fields_are_reported_once_in_display_order() {
        let before = crate::create_demo_project();
        let mut after = before.clone();
        after.name.push('!');
        after.global.time_signatures[0].numerator = 7;
        after.global.sample_rate += 100;
        after.global.sections.clear();
        let r = review(&before, &after);
        assert_eq!(r.meter, before.global.time_signatures);
        assert_eq!(
            serde_json::to_value(&r.global).unwrap(),
            serde_json::json!(["project_name", "sample_rate", "meter", "sections"])
        );
        assert_eq!((r.track_count, r.notes.total, r.chord_count), (0, 0, 0));
    }

    #[test]
    fn track_removal_is_not_reported_as_a_source_replacement_or_mixer_change() {
        let mut before = crate::create_demo_project();
        before.automation.push(AutomationLane {
            track_id: Some(before.tracks[0].id),
            target: AutomationTarget::Volume,
            points: vec![],
        });
        let mut after = before.clone();
        after.automation.clear();
        let removed = after.tracks.remove(0);
        let bus = after.tracks[1].clone();
        let track = &mut after.tracks[0];
        track.mixer.output_target = OutputTarget::Bus { bus_id: bus.id };
        track.mixer.volume_db -= 1.;
        track.source = SoundSource::None;
        let r = review(&before, &after);
        assert_eq!(
            (r.track_count, r.removed_tracks, r.removed_clips),
            (2, 1, removed.clips.len())
        );
        assert_eq!(r.tracks[0].change, ReviewChange::Removed);
        assert_eq!((r.sources, r.mixers, r.removed_automation), (1, 1, 1));
        assert!(r.shared && r.routing && r.automation);
        assert_eq!(r.shared_buses, [bus.name]);
    }

    #[test]
    fn bounded_details_do_not_truncate_totals_or_late_risks() {
        let mut before = crate::create_demo_project();
        let clip = keys(&mut before);
        let mut note = clip.notes[0].clone();
        note.articulation = Articulation::Normal;
        clip.notes = (1..=NOTE_LIMIT + 1)
            .map(|index| {
                note.id = NoteId::from_uuid(uuid::Uuid::from_u128(index as u128));
                note.clone()
            })
            .collect();
        clip.notes[NOTE_LIMIT].articulation = Articulation::Legato;
        let mut after = before.clone();
        keys(&mut after).notes.clear();
        let r = review(&before, &after);
        assert!(r.truncated);
        assert_eq!(r.tracks[0].clips[0].edits.len(), NOTE_LIMIT);
        assert_eq!(r.notes.removed, NOTE_LIMIT + 1);
        assert_eq!(r.removed_expression, 1);
        assert_eq!(r, review(&before, &after));
    }
}
