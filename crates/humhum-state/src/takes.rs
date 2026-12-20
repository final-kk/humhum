use crate::{StateError, audio_edit::reidentify_notes, clip_edit::{seconds_between, split_clip}};
use humhum_schema::{BeatRange, Clip, ClipContent, ClipId, ProjectState, TempoPoint};
use humhum_schema::takes::{CompEdit, CompSegment, EditTakeComp, TakeGroup, TakeSelection};
use std::collections::HashSet;
use uuid::Uuid;

fn invalid(message: &str) -> StateError { StateError::Validation(message.into()) }

pub(crate) fn register_child(
    groups: &mut [TakeGroup],
    track: humhum_schema::TrackId,
    source: ClipId,
    child: ClipId,
) {
    if let Some(segment) = groups
        .iter_mut()
        .filter(|g| g.track_id == track)
        .flat_map(|g| &mut g.comp)
        .find(|s| s.owns(source))
    {
        segment.children.push(child);
    }
}

pub(crate) fn detach(groups: &mut [TakeGroup], track: humhum_schema::TrackId, id: ClipId) {
    for group in groups.iter_mut().filter(|g| g.track_id == track) {
        group.comp.retain_mut(|segment| {
            if segment.clip_id == id {
                let Some(next) = segment.children.pop() else {
                    return false;
                };
                segment.clip_id = next;
            } else {
                segment.children.retain(|child| *child != id);
            }
            true
        });
    }
}

pub(crate) fn validate(state: &ProjectState) -> Result<(), StateError> {
    let mut ids = HashSet::new();
    let mut owned = HashSet::new();
    for group in &state.take_groups {
        if !ids.insert(group.id) || group.takes.is_empty() || !state.tracks.iter().any(|track| track.id == group.track_id) {
            return Err(invalid("Invalid recording group or missing track"));
        }
        for segment in &group.comp {
            source(group, &segment.selection)?;
            if std::iter::once(segment.clip_id).chain(segment.children.iter().copied()).any(|id|!owned.insert(id)) {
                return Err(invalid("Comp playback event belongs to multiple selections"));
            }
        }
    }
    Ok(())
}

fn source<'a>(group: &'a TakeGroup, pick: &TakeSelection) -> Result<&'a Clip, StateError> {
    let take = group.takes.iter().find(|clip| clip.id == pick.take_id).ok_or_else(|| invalid("Take ID does not belong to this group"))?;
    let BeatRange { start_beat: start, end_beat: end } = pick.range;
    if !start.is_finite() || !end.is_finite() || start < take.start_beat || start >= end
        || end > take.start_beat + take.duration_beats + 1e-9
        || !pick.crossfade_ms.is_finite() || !(0.0..=10_000.0).contains(&pick.crossfade_ms) {
        return Err(invalid("Selected range or crossfade exceeds the source take"));
    }
    Ok(take)
}

/// Construct playback clips from immutable originals so each new comp generation starts at source precision.
fn materialize(group: &TakeGroup, tempo: &[TempoPoint]) -> Result<Vec<Clip>, StateError> {
    let mut clips = Vec::with_capacity(group.comp.len());
    let mut ends: Vec<f64> = group.comp.iter().map(|s| s.selection.range.end_beat).collect();
    for (index, segment) in group.comp.iter().enumerate() {
        let incoming = &segment.selection;
        source(group, incoming)?;
        if index > 0 && incoming.range.start_beat < group.comp[index - 1].selection.range.end_beat {
            return Err(invalid("Comp ranges must be in order and must not intersect"));
        }
        if incoming.crossfade_ms == 0.0 { continue; }
        let Some(previous) = index.checked_sub(1).and_then(|i| group.comp.get(i)) else {
            return Err(invalid("A crossfade needs a preceding take segment"));
        };
        let left = source(group, &previous.selection)?;
        if !matches!(left.content, ClipContent::Audio(_)) || previous.selection.range.end_beat != incoming.range.start_beat {
            return Err(invalid("Crossfades require two adjacent audio selections"));
        }
        let start = incoming.range.start_beat;
        let mut lo = start;
        let mut hi = incoming.range.end_beat.min(left.start_beat + left.duration_beats);
        let duration = f64::from(incoming.crossfade_ms) * 0.001;
        if seconds_between(tempo, start, hi) + 1e-10 < duration { return Err(invalid("Insufficient source overlap for the crossfade")); }
        for _ in 0..48 {
            let mid = (lo + hi) * 0.5;
            if seconds_between(tempo, start, mid) < duration { lo = mid; } else { hi = mid; }
        }
        ends[index - 1] = hi;
    }
    for (i, segment) in group.comp.iter().enumerate() {
        let take = source(group, &segment.selection)?;
        let mut clip = take.clone();
        let start = segment.selection.range.start_beat;
        if start > clip.start_beat {
            clip = split_clip(&mut clip, start, segment.clip_id, tempo)?;
        }
        if ends[i] < clip.start_beat + clip.duration_beats - 1e-10 {
            split_clip(&mut clip, ends[i], segment.clip_id, tempo)?;
        }
        clip.id = segment.clip_id;
        clip.muted = false;
        if let ClipContent::Audio(audio) = &mut clip.content {
            let mut window = audio.window();
            if segment.selection.crossfade_ms > 0.0 {
                audio.fade_in_ms = segment.selection.crossfade_ms;
                window.fade_in_elapsed_sec = Some(0.0);
            }
            if let Some(next) = group.comp.get(i + 1).filter(|s| s.selection.crossfade_ms > 0.0) {
                audio.fade_out_ms = next.selection.crossfade_ms;
                window.trailing_sec = 0.0;
            }
            audio.source_window = Some(window);
        }
        reidentify_notes(&mut clip);
        clips.push(clip);
    }
    Ok(clips)
}

pub(crate) fn add(state: &mut ProjectState, group: TakeGroup) -> Result<(), StateError> {
    if group.takes.is_empty() || group.comp.is_empty() || group.comp.iter().any(|s|!s.children.is_empty()) || state.take_groups.iter().any(|g| g.id == group.id) {
        return Err(invalid("A new recorded take group needs unique ID, original takes and an initial comp"));
    }
    let clips = materialize(&group, &state.global.tempo_map)?;
    let track = state.tracks.iter_mut().find(|t| t.id == group.track_id).ok_or(StateError::TrackNotFound(group.track_id))?;
    track.clips.extend(clips);
    state.take_groups.push(group);
    Ok(())
}

pub(crate) fn edit(
    state: &mut ProjectState,
    op: ClipId,
    change: EditTakeComp,
) -> Result<humhum_schema::TrackId, StateError> {
    let track_id = state
        .take_groups
        .iter()
        .find(|g| g.id == change.group_id)
        .ok_or_else(|| invalid("Unknown recording group"))?
        .track_id;
    let track = state
        .tracks
        .iter_mut()
        .find(|t| t.id == track_id)
        .ok_or(StateError::TrackNotFound(track_id))?;
    let ranges: Vec<_> = match &change.edit {
        CompEdit::Select { selection } => vec![selection.range],
        CompEdit::ReplaceAll { selections } => selections.iter().map(|p| p.range).collect(),
    };
    for (i, range) in ranges.into_iter().enumerate() {
        let competitors: HashSet<_> = state
            .take_groups
            .iter()
            .filter(|g| g.track_id == track_id && g.id != change.group_id)
            .flat_map(|g| &g.comp)
            .flat_map(|s| std::iter::once(s.clip_id).chain(s.children.iter().copied()))
            .collect();
        if !competitors.is_empty() {
            let operation = ClipId::from_uuid(Uuid::new_v5(
                &op.as_uuid(),
                format!("other-comp-{i}").as_bytes(),
            ));
            let edit = humhum_schema::media::EditTimelineRange {
                track_ids: vec![track_id],
                range,
                operation: humhum_schema::media::RangeAction::Delete,
            };
            crate::audio_edit::splice_track(
                track,
                operation,
                &edit,
                None,
                &state.global.tempo_map,
                &mut state.take_groups,
                Some(&competitors),
            )?;
        }
    }
    let group = state
        .take_groups
        .iter_mut()
        .find(|g| g.id == change.group_id)
        .ok_or_else(|| invalid("Unknown recording group"))?;
    let mut visible = Vec::new();
    for segment in &group.comp {
        for event in track.clips.iter().filter(|c| segment.owns(c.id)) {
            let mut pick = segment.selection.clone();
            pick.range.start_beat = pick.range.start_beat.max(event.start_beat);
            pick.range.end_beat = pick
                .range
                .end_beat
                .min(event.start_beat + event.duration_beats);
            if pick.range.start_beat >= pick.range.end_beat {
                continue;
            }
            if pick.range.start_beat > segment.selection.range.start_beat {
                pick.crossfade_ms = 0.;
            }
            visible.push((pick, event.clone()));
        }
    }
    visible.sort_by(|a, b| a.0.range.start_beat.total_cmp(&b.0.range.start_beat));
    let mut previous_end = None;
    for (pick, _) in &mut visible {
        if previous_end != Some(pick.range.start_beat) {
            pick.crossfade_ms = 0.;
        }
        previous_end = Some(pick.range.end_beat);
    }
    let picks = match change.edit {
        CompEdit::Select { selection } => {
            source(group, &selection)?;
            let mut picks = Vec::new();
            for (pick, _) in &visible {
                if pick.range.end_beat <= selection.range.start_beat
                    || pick.range.start_beat >= selection.range.end_beat
                {
                    picks.push(pick.clone());
                } else {
                    if pick.range.start_beat < selection.range.start_beat {
                        let mut left = pick.clone();
                        left.range.end_beat = selection.range.start_beat;
                        picks.push(left);
                    }
                    if pick.range.end_beat > selection.range.end_beat {
                        let mut right = pick.clone();
                        right.range.start_beat = selection.range.end_beat;
                        right.crossfade_ms = 0.0;
                        picks.push(right);
                    }
                }
            }
            picks.push(selection);
            picks.sort_by(|a, b| a.range.start_beat.total_cmp(&b.range.start_beat));
            picks
        }
        CompEdit::ReplaceAll { selections } => selections,
    };
    let old_ids: HashSet<_> = group
        .comp
        .iter()
        .flat_map(|s| std::iter::once(s.clip_id).chain(s.children.iter().copied()))
        .collect();
    group.comp = picks
        .into_iter()
        .enumerate()
        .map(|(i, selection)| CompSegment {
            clip_id: ClipId::from_uuid(Uuid::new_v5(&op.as_uuid(), &(i as u64).to_be_bytes())),
            selection,
            children: vec![],
        })
        .collect();
    let mut clips = materialize(group, &state.global.tempo_map)?;
    for (segment, clip) in group.comp.iter_mut().zip(&mut clips) {
        if let Some((_, kept)) = visible.iter().find(|(pick, existing)| {
            *pick == segment.selection
                && (existing.start_beat - clip.start_beat).abs() < 1e-10
                && (existing.duration_beats - clip.duration_beats).abs() < 1e-10
        }) {
            segment.clip_id = kept.id;
            *clip = kept.clone();
        }
    }
    track.clips.retain(|clip| !old_ids.contains(&clip.id));
    track.clips.extend(clips);
    Ok(track.id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProjectStore;
    use humhum_schema::{AudioClip, Command, SoundSource, TrackId, TrackKind};

    #[test]
    fn reselect_after_split_trim_copy_and_punch_replaces_only_owned_material() {
        use humhum_schema::media::{AudioEventChanges, EditAudioEvent, EditTimelineRange, RangeAction};
        let track_id = TrackId::new();
        let group_id = ClipId::new();
        let range = |a, b| BeatRange {
            start_beat: a,
            end_beat: b,
        };
        let take = |name: &str, start: f64, end: f64| Clip {
            id: ClipId::new(),
            name: name.into(),
            muted: false,
            start_beat: start,
            duration_beats: end - start,
            content: ClipContent::Audio(AudioClip {
                generation: None,
                warp: None,
                file_path: format!("{name}.wav"),
                trim_start_sec: 0.,
                gain_db: 0.,
                fade_in_ms: 0.,
                fade_out_ms: 0.,
                source_window: None,
            }),
        };
        let a = take("first", 4., 8.);
        let b = take("second", 4., 8.);
        let punch = take("punch", 6., 7.);
        let select = |id, range| TakeSelection {
            take_id: id,
            range,
            crossfade_ms: 0.,
        };
        let event = ClipId::new();
        let right = ClipId::new();
        let mut store = ProjectStore::new(ProjectState::new("Edited recording"));
        store
            .apply_command(Command::AddTrack {
                track_id,
                name: "Audio".into(),
                color: None,
                kind: TrackKind::Audio,
                source: SoundSource::AudioPlayer,
                profile_id: None,
            })
            .unwrap();
        store
            .apply_command(Command::AddRecordedTakes {
                group: TakeGroup {
                    id: group_id,
                    track_id,
                    takes: vec![a.clone(), b.clone()],
                    comp: vec![CompSegment {
                        clip_id: event,
                        children: vec![],
                        selection: select(a.id, range(4., 8.)),
                    }],
                },
            })
            .unwrap();
        store
            .apply_command(Command::SplitClip {
                track_id,
                clip_id: event,
                right_clip_id: right,
                split_beat: 5.,
            })
            .unwrap();
        store
            .apply_command(Command::EditAudioEvent(EditAudioEvent {
                track_id,
                clip_id: event,
                changes: AudioEventChanges {
                    left_beat: Some(4.125),
                    ..Default::default()
                },
            }))
            .unwrap();
        let edit_range = |r, operation| Command::EditTimelineRange {
            operation_id: ClipId::new(),
            edit: EditTimelineRange {
                track_ids: vec![track_id],
                range: r,
                operation,
            },
        };
        store
            .apply_command(edit_range(
                range(5., 6.),
                RangeAction::CopyTo {
                    destination_beat: 10.,
                },
            ))
            .unwrap();
        store
            .apply_command(Command::Batch {
                commands: vec![
                    edit_range(range(6., 7.), RangeAction::Delete),
                    Command::AddRecordedTakes {
                        group: TakeGroup {
                            id: ClipId::new(),
                            track_id,
                            takes: vec![punch.clone()],
                            comp: vec![CompSegment {
                                clip_id: ClipId::new(),
                                children: vec![],
                                selection: select(punch.id, range(6., 7.)),
                            }],
                        },
                    },
                ],
            })
            .unwrap();
        let choose = |r| Command::EditTakeComp {
            operation_id: ClipId::new(),
            edit: EditTakeComp {
                group_id,
                edit: CompEdit::Select {
                    selection: select(b.id, r),
                },
            },
        };
        store.apply_command(choose(range(4.5, 5.5))).unwrap();
        let sources = |state: &ProjectState, beat: f64| {
            state.tracks[0]
                .clips
                .iter()
                .filter(|c| c.start_beat <= beat && beat < c.start_beat + c.duration_beats)
                .map(|c| c.name.clone())
                .collect::<Vec<_>>()
        };
        let state = store.current_state();
        assert!(sources(&state, 4.05).is_empty());
        for (beat, name) in [
            (4.2, "first"),
            (5.2, "second"),
            (5.8, "first"),
            (6.5, "punch"),
            (7.3, "first"),
            (10.4, "first"),
        ] {
            assert_eq!(sources(&state, beat), [name], "beat {beat}");
        }
        store.apply_command(choose(range(6.25, 6.75))).unwrap();
        let after = store.current_state();
        for (beat, name) in [
            (6.1, "punch"),
            (6.5, "second"),
            (6.9, "punch"),
            (10.4, "first"),
        ] {
            assert_eq!(sources(&after, beat), [name]);
        }
        assert_eq!(store.undo().unwrap().state.tracks, state.tracks);
    }

    #[test]
    fn replace_middle_from_another_pass_crossfade_undo_and_archive_all_three_sources() {
        let dir = tempfile::tempdir().unwrap();
        let source_dir = tempfile::tempdir().unwrap();
        let mut store = ProjectStore::new(ProjectState::new("Comp"));
        let track_id = TrackId::new();
        store.apply_command(Command::AddTrack { track_id, name: "Input".into(), color: None, kind: TrackKind::Audio,
            source: SoundSource::AudioPlayer, profile_id: None }).unwrap();
        let id = ClipId::new();
        let takes: Vec<_> = (0..3u8).map(|pass| {
            let path = source_dir.path().join(format!("{pass}.wav"));
            std::fs::write(&path, [pass]).unwrap();
            Clip { id: ClipId::new(), name: pass.to_string(), start_beat: 4., duration_beats: 4., muted: false,
                content: ClipContent::Audio(AudioClip { generation: None, warp: None, file_path: path.to_string_lossy().into_owned(), trim_start_sec: 0.,
                    gain_db: 0., fade_in_ms: 0., fade_out_ms: 0., source_window: None }) }
        }).collect();
        let left = takes[0].id;
        let middle = takes[1].id;
        let whole = TakeSelection { take_id: left, range: BeatRange { start_beat: 4., end_beat: 8. }, crossfade_ms: 0. };
        store.apply_command(Command::AddRecordedTakes { group: TakeGroup { id, track_id, takes,
            comp: vec![CompSegment { clip_id: ClipId::new(), children:vec![], selection: whole }] } }).unwrap();
        let before = store.head_commit().to_owned();
        store.apply_command(Command::EditTakeComp { operation_id: ClipId::new(), edit: EditTakeComp { group_id: id,
            edit: CompEdit::Select { selection: TakeSelection { take_id: middle, range: BeatRange { start_beat: 5., end_beat: 7. }, crossfade_ms: 10. } } } }).unwrap();
        let state = store.current_state();
        let clips = &state.tracks[0].clips;
        assert_eq!(clips.len(), 3);
        assert!((clips[0].duration_beats - 1.02).abs() < 1e-9);
        let ClipContent::Audio(middle) = &clips[1].content else { panic!() };
        assert_eq!((middle.trim_start_sec, middle.fade_in_ms), (0.5, 10.));
        assert_eq!(state.take_groups[0].takes.len(), 3);
        store.save_to_dir(dir.path()).unwrap();
        drop(source_dir);
        let mut restored = ProjectStore::load_from_dir(dir.path()).unwrap();
        for (i, t) in restored.current_state().take_groups[0].takes.iter().enumerate() {
            let ClipContent::Audio(a) = &t.content else { panic!() };
            assert_eq!(std::fs::read(dir.path().join(&a.file_path)).unwrap(), [i as u8]);
        }
        restored.undo().unwrap();
        assert_eq!(restored.head_commit(), before);
        assert_eq!(restored.current_state().tracks[0].clips.len(), 1);
        restored.redo().unwrap();
        assert_eq!(restored.current_state().tracks[0].clips.len(), 3);
    }
}
