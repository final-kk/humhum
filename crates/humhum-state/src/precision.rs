use humhum_schema::{
    Clip, ClipContent, NoteId, ProjectState, SemanticNote, SymbolicClip,
    precision::{EditScope, NoteField, NoteRegion},
};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

mod approval;
mod impact;
pub use approval::review;
pub use impact::impact;

fn scope_path(dir: &Path, branch: &str) -> Result<PathBuf, String> {
    let path = dir.join(format!(
        "edit-scope-{:x}.json",
        Sha256::digest(branch.as_bytes())
    ));
    for p in [dir, path.as_path()] {
        if let Err(e) = humhum_paths::reject_link(p)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            return Err(e.to_string());
        }
    }
    Ok(path)
}

pub fn load(dir: &Path, branch: &str) -> Result<EditScope, String> {
    match std::fs::read(scope_path(dir, branch)?) {
        Ok(raw) => serde_json::from_slice(&raw).map_err(|e| format!("无法核对编辑保护范围：{e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(EditScope::default()),
        Err(e) => Err(e.to_string()),
    }
}

pub fn save(dir: &Path, branch: &str, scope: &EditScope) -> Result<(), String> {
    humhum_paths::write_json(&scope_path(dir, branch)?, scope).map_err(|e| e.to_string())
}

pub fn clip<'a>(
    project: &'a ProjectState,
    region: &NoteRegion,
) -> Result<(&'a Clip, &'a SymbolicClip), String> {
    let c = project
        .tracks
        .iter()
        .find(|t| t.id == region.track_id)
        .and_then(|t| t.clips.iter().find(|c| c.id == region.clip_id))
        .ok_or_else(|| format!("保护片段 {} 已移除或移动。请用户重新选择。", region.clip_id))?;
    let ClipContent::Symbolic(content) = &c.content else {
        return Err("所选片段没有可编辑的音符。".into());
    };
    Ok((c, content))
}

fn inside(c: &Clip, n: &SemanticNote, r: &NoteRegion) -> bool {
    use humhum_schema::numeric::{beat_sum, neighboring};
    let at = beat_sum(c.start_beat, n.start_beat);
    let end = beat_sum(at, n.duration_beats);
    (at >= r.range.start_beat || neighboring(at, r.range.start_beat))
        && (end <= r.range.end_beat || neighboring(end, r.range.end_beat))
}

pub fn select(project: &ProjectState, r: &mut NoteRegion) -> Result<(), String> {
    r.range = humhum_schema::numeric::range(r.range)?;
    if r.fields.is_empty() {
        return Err("请选择有效拍范围和允许修改的字段。".into());
    }
    let (c, content) = clip(project, r)?;
    let ids: HashSet<_> = r.note_ids.iter().copied().collect();
    let mut notes = Vec::new();
    for n in &content.notes {
        let at = humhum_schema::numeric::beat_sum(c.start_beat, n.start_beat);
        if !(ids.is_empty() || ids.contains(&n.id))
            || at >= r.range.end_beat
            || humhum_schema::numeric::beat_sum(at, n.duration_beats) <= r.range.start_beat
        {
            continue;
        }
        if !inside(c, n, r) {
            return Err(format!(
                "音符 {} 跨越选区，需扩展至 {:.4}–{:.4} 拍或排除该音。",
                n.id,
                at,
                at + n.duration_beats
            ));
        }
        notes.push(n.id);
    }
    if notes.is_empty() || (!ids.is_empty() && notes.len() != r.note_ids.len()) {
        return Err("选区音符已变化，请重新选择。".into());
    }
    // A selected index must mean the same note in the UI, pitch vector and partial adoption.
    let by_id = index(content);
    notes.sort_by(|x, y| {
        let a = by_id[x];
        let b = by_id[y];
        a.start_beat
            .total_cmp(&b.start_beat)
            .then(a.pitch.cmp(&b.pitch))
            .then_with(|| x.to_string().cmp(&y.to_string()))
    });
    r.note_ids = notes;
    Ok(())
}

/// Protection is keyed by actual note IDs. Ranges are display coordinates and
/// must follow those IDs across structural edits and undo, without widening a selection.
pub fn locate_locks(project: &ProjectState, scope: &mut EditScope) {
    for lock in &mut scope.locked {
        let Ok((c, content)) = clip(project, lock) else {
            continue;
        };
        let notes = index(content);
        let mut start = f64::INFINITY;
        let mut end = f64::NEG_INFINITY;
        for id in &lock.note_ids {
            let Some(note) = notes.get(id) else {
                // Leave the original record removable even when the source is missing.
                start = f64::INFINITY;
                break;
            };
            let at = humhum_schema::numeric::beat_sum(c.start_beat, note.start_beat);
            start = start.min(at);
            end = end.max(at + note.duration_beats);
        }
        if start < end && !lock.fields.contains(&NoteField::Timing) {
            lock.range.start_beat = start;
            lock.range.end_beat = end;
        }
    }
}

/// Reuse full note protection to compare the score, lyrics and resolved performance.
/// Edits elsewhere, including changes to the mix, stay in the current project.
pub fn verify_candidate_notes(
    source: &ProjectState,
    current: &ProjectState,
    selection: &NoteRegion,
) -> Result<(), String> {
    use NoteField::*;
    if source.id != current.id || selection.note_ids.is_empty() {
        return Err("试听来源与当前工程或选区不符，请重新生成。".into());
    }
    let mut target = selection.clone();
    target.fields = vec![Pitch, Timing, Velocity, Performance, Channel];
    let scope = EditScope {
        editable: None,
        locked: vec![target],
    };
    verify(&scope, source, current)
        .map_err(|_| "试听后，所选音符、歌词或演奏已改变。请在当前工程重新生成试听。".into())
}

fn restore_fields(dst: &mut SemanticNote, old: &SemanticNote, fields: &[NoteField]) {
    for field in fields {
        match field {
            NoteField::Pitch => dst.pitch = old.pitch,
            NoteField::Velocity => dst.velocity = old.velocity,
            NoteField::Timing => {
                dst.start_beat = old.start_beat;
                dst.duration_beats = old.duration_beats;
            }
            NoteField::Channel => dst.channel = old.channel,
            NoteField::Performance => {
                dst.performance.clone_from(&old.performance);
                dst.articulation.clone_from(&old.articulation);
                dst.humanize_offset_ms = old.humanize_offset_ms;
            }
        }
    }
}

fn index(content: &SymbolicClip) -> HashMap<NoteId, &SemanticNote> {
    content.notes.iter().map(|n| (n.id, n)).collect()
}

/// Only erase authorized differences from a copy. Anything left over, including
/// lyrics, routing, automation and plugin state, is an edit outside the selection.
pub fn verify(
    scope: &EditScope,
    before: &ProjectState,
    after: &ProjectState,
) -> Result<(), String> {
    let played = (!scope.locked.is_empty()).then(|| {
        use humhum_music::diff::performance;
        (performance(before), performance(after))
    });
    for lock in &scope.locked {
        let (a, old) = clip(before, lock)?;
        let (b, new) = clip(after, lock)?;
        let from = index(old);
        let to = index(new);
        if lock.note_ids.is_empty() {
            return Err("保护记录缺少音符身份。".into());
        }
        for id in &lock.note_ids {
            let (Some(x), Some(y)) = (from.get(id), to.get(id)) else {
                return Err(format!("已锁定音符 {id} 不可删除或重建。"));
            };
            let mut test = (*y).clone();
            restore_fields(&mut test, x, &lock.fields);
            let lyric = |s: &SymbolicClip| {
                s.vocal
                    .as_ref()
                    .and_then(|v| v.syllables.iter().find(|word| word.note_ids.contains(id)))
                    .cloned()
            };
            if test != **y
                || (lock.fields.contains(&NoteField::Timing) && a.start_beat != b.start_beat)
                || lyric(old) != lyric(new)
            {
                return Err(format!("音符 {id} 或歌词已锁定，需由用户解锁。"));
            }
            if let Some((previous, current)) = &played {
                let key = (lock.track_id, *id);
                match (previous.get(&key), current.get(&key)) {
                    (Some(left), Some(right)) => {
                        let mut check = right.clone();
                        restore_fields(&mut check, left, &lock.fields);
                        if check != *right {
                            return Err(format!(
                                "音符 {id} 的实际演奏会改变，锁定字段 {:?}。请检查和弦跟随、跨轨约束和片段边界。",
                                lock.fields
                            ));
                        }
                    }
                    (None, None) => {}
                    _ => return Err(format!("锁定音符 {id} 的演奏事件将出现或消失。")),
                }
            }
        }
    }
    let Some(r) = &scope.editable else {
        return Ok(());
    };
    let (_, src) = clip(before, r)?;
    let (dest, dst) = clip(after, r)?;
    if src.notes.len() != dst.notes.len() {
        return Err(format!(
            "选区仅允许修改属性，音符数 {} → {}，请保留原 ID。",
            src.notes.len(),
            dst.notes.len()
        ));
    }
    let allowed: HashSet<_> = r.note_ids.iter().copied().collect();
    let actual = index(dst);
    for old in &src.notes {
        let Some(&n) = actual.get(&old.id) else {
            return Err(format!("音符 {} 将被删除，可能丢失歌词或奏法。", old.id));
        };
        if old == n {
            continue;
        }
        let mut residual = n.clone();
        if allowed.contains(&old.id) && inside(dest, n, r) && inside(dest, old, r) {
            restore_fields(&mut residual, old, &r.fields)
        }
        if residual != *old {
            let left = serde_json::json!(old);
            let right = serde_json::json!(residual);
            let fields = left
                .as_object()
                .into_iter()
                .chain(right.as_object())
                .flat_map(|o| o.keys())
                .filter(|k| left[*k] != right[*k])
                .collect::<std::collections::BTreeSet<_>>();
            return Err(format!(
                "音符 {} 修改越界，涉及 {fields:?}。仅允许 {:?}，需用户调整选区或字段。",
                old.id, r.fields
            ));
        }
    }
    let mut remaining = after.clone();
    let t = remaining
        .tracks
        .iter_mut()
        .find(|t| t.id == r.track_id)
        .ok_or("轨道已移除")?;
    let c = t
        .clips
        .iter_mut()
        .find(|c| c.id == r.clip_id)
        .ok_or("片段已移除")?;
    if let ClipContent::Symbolic(s) = &mut c.content {
        s.notes.clone_from(&src.notes)
    }
    if remaining != *before {
        let affected: Vec<_> = remaining
            .tracks
            .iter()
            .filter(|t| !before.tracks.contains(t))
            .map(|t| t.name.as_str())
            .take(6)
            .collect();
        return Err(format!(
            "选区外还有变化。受影响轨道 {affected:?}，请保留歌词、时间线、音色、路由与自动化。"
        ));
    }
    Ok(())
}

/// Collapse successive preview edits into one patch per original note. A later
/// version may undo an earlier change, so only differences from the score count.
pub fn candidate_patches(
    score: &ProjectState,
    preview: &ProjectState,
    selection: &NoteRegion,
) -> Result<Vec<humhum_schema::command::NotePatch>, String> {
    use humhum_schema::command::NotePatch;
    let before = index(clip(score, selection)?.1);
    let after = index(clip(preview, selection)?.1);
    let mut patches = Vec::new();
    for id in &selection.note_ids {
        let (Some(a), Some(b)) = (before.get(id), after.get(id)) else {
            return Err("试听音符已删除。".into());
        };
        if a != b {
            patches.push(NotePatch {
                note_id: *id,
                pitch: (a.pitch != b.pitch).then_some(b.pitch),
                start_beat: (a.start_beat != b.start_beat).then_some(b.start_beat),
                duration_beats: (a.duration_beats != b.duration_beats).then_some(b.duration_beats),
                velocity: None,
                channel: None,
            });
        }
    }
    Ok(patches)
}

pub fn variant(
    project: &ProjectState,
    r: &NoteRegion,
    v: &humhum_schema::precision::AuditionVariant,
) -> Result<Vec<humhum_schema::command::NotePatch>, String> {
    use humhum_schema::{command::NotePatch, precision::Variation};
    let (c, src) = clip(project, r)?;
    let ids: HashSet<_> = r.note_ids.iter().copied().collect();
    let mut notes: Vec<_> = src.notes.iter().filter(|n| ids.contains(&n.id)).collect();
    notes.sort_by(|a, b| {
        a.start_beat
            .total_cmp(&b.start_beat)
            .then(a.pitch.cmp(&b.pitch))
            .then_with(|| a.id.to_string().cmp(&b.id.to_string()))
    });
    if notes.is_empty() || notes.len() != ids.len() {
        return Err("选区已变化。".into());
    }
    if v.pitches.is_some() == v.transform.is_some()
        || v.pitches.as_ref().is_some_and(|p| p.len() != notes.len())
    {
        return Err(format!("请给出 {} 个音高或一种变奏。", notes.len()));
    }
    let mut changes = Vec::new();
    let mut rng = match v.transform {
        Some(Variation::Motif { seed, .. }) => seed,
        _ => 0,
    };
    let mut last_delta = 0;
    for (i, &note) in notes.iter().enumerate() {
        let mut p = i32::from(note.pitch);
        let at = humhum_schema::numeric::beat_sum(c.start_beat, note.start_beat);
        let mut start = None;
        let mut duration = None;
        match v.transform {
            None => p = i32::from(v.pitches.as_ref().ok_or("缺少音高")?[i]),
            Some(Variation::Transpose { semitones }) => p += i32::from(semitones),
            Some(Variation::Invert { axis }) => p = 2 * i32::from(axis) - p,
            Some(Variation::Retrograde) => p = i32::from(notes[notes.len() - 1 - i].pitch),
            Some(Variation::Stretch { factor }) => {
                let onset = r.range.start_beat + (at - r.range.start_beat) * factor;
                let len = note.duration_beats * factor;
                if !factor.is_finite() || factor <= 0. || onset + len > r.range.end_beat + 1e-8 {
                    return Err("伸缩结果超出允许范围。".into());
                }
                start = Some(onset - c.start_beat);
                duration = Some(len);
            }
            Some(Variation::Motif {
                radius,
                low,
                high,
                preserve_downbeats,
                ..
            }) => {
                if low > high || high > 127 || radius == 0 {
                    return Err("请指定有效音域与非零变化幅度。".into());
                }
                let downbeat = project
                    .global
                    .time_signatures
                    .iter()
                    .rev()
                    .find(|m| m.beat <= at)
                    .is_some_and(|m| {
                        let bar = (at - m.beat) * f64::from(m.denominator)
                            / (4. * f64::from(m.numerator));
                        (bar - bar.round()).abs() < 1e-8
                    });
                if !preserve_downbeats || !downbeat {
                    if i == 0 || notes[i - 1].start_beat != note.start_beat {
                        rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                        last_delta = (rng % (2 * u32::from(radius) + 1)) as i32 - i32::from(radius);
                    }
                    p = (p + last_delta).clamp(low.into(), high.into());
                }
            }
        }
        if !(0..=127).contains(&p) {
            return Err(format!("第 {} 个音高 {p} 超出 MIDI 范围。", i + 1));
        }
        if p == i32::from(note.pitch) && start.is_none() {
            continue;
        }
        changes.push(NotePatch {
            note_id: note.id,
            pitch: (p != i32::from(note.pitch)).then_some(p as u8),
            start_beat: start,
            duration_beats: duration,
            velocity: None,
            channel: None,
        });
    }
    if changes.is_empty() {
        return Err("与原版相同。".into());
    }
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use humhum_schema::{
        BeatRange,
        precision::{AuditionVariant, Variation},
    };
    fn bass_lock(p: &ProjectState, field: NoteField) -> EditScope {
        let track = &p.tracks[2];
        let mut r = NoteRegion {
            track_id: track.id,
            clip_id: track.clips[0].id,
            range: BeatRange {
                start_beat: 0.,
                end_beat: 4.,
            },
            note_ids: vec![],
            fields: vec![field],
        };
        select(p, &mut r).unwrap();
        EditScope {
            editable: None,
            locked: vec![r],
        }
    }

    #[test]
    fn cumulative_candidate_drops_reverted_pitches_and_keeps_new_timing() {
        use humhum_schema::Command;
        let score = crate::create_demo_project();
        let selection = bass_lock(&score, NoteField::Pitch).locked.remove(0);
        let preview = |source: &ProjectState, transform| {
            let patches = variant(source, &selection, &AuditionVariant {
                name: "change".into(), pitches: None, transform: Some(transform), mix: vec![],
            }).unwrap();
            crate::ProjectStore::evaluate_command(source, Command::PatchNotes {
                track_id: selection.track_id, clip_id: selection.clip_id, patches,
            }).unwrap().0
        };
        let first = preview(&score, Variation::Transpose { semitones: 2 });
        let second = preview(&first, Variation::Stretch { factor: 0.5 });
        let final_take = preview(&second, Variation::Transpose { semitones: -2 });
        let patches = candidate_patches(&score, &final_take, &selection).unwrap();
        assert_eq!(patches.len(), selection.note_ids.len());
        assert!(patches.iter().all(|p| p.pitch.is_none() && p.duration_beats.is_some()));
        let rebuilt = crate::ProjectStore::evaluate_command(&score, Command::PatchNotes {
            track_id: selection.track_id, clip_id: selection.clip_id, patches,
        }).unwrap().0;
        assert_eq!(rebuilt, final_take);
    }

    #[test]
    fn candidate_checks_selected_notes_including_resolved_pitch_and_placement() {
        let p = crate::create_demo_project();
        let selection = bass_lock(&p, NoteField::Pitch).locked.remove(0);
        let mut changed = p.clone();
        changed.tracks[3].mixer.volume_db = -10.;
        verify_candidate_notes(&p, &changed, &selection).unwrap();
        changed.global.chord_track[0].root_pitch_class = 2;
        assert!(verify_candidate_notes(&p, &changed, &selection).is_err());
        let mut moved = p.clone();
        moved.tracks[2].clips[0].start_beat += 1.;
        assert!(verify_candidate_notes(&p, &moved, &selection).is_err());
    }

    #[test]
    fn pitch_lock_catches_harmony_only_change_to_performance() {
        let p = crate::create_demo_project();
        let mut changed = p.clone();
        changed.global.chord_track[0].root_pitch_class = 2;
        assert_eq!(p.tracks, changed.tracks);
        assert!(verify(&bass_lock(&p, NoteField::Pitch), &p, &changed).is_err());
        verify(&bass_lock(&p, NoteField::Velocity), &p, &changed).unwrap();
    }

    #[test]
    fn pitch_lock_survives_insertion_but_absolute_time_lock_blocks_it() {
        use humhum_schema::media::{BarInsertion, InsertBars};
        let p = crate::create_demo_project();
        let (moved, _) = crate::ProjectStore::new(p.clone())
            .preview_command(humhum_schema::Command::InsertBars(InsertBars {
                inserts: vec![BarInsertion { at: 1, count: 2 }],
                crossing: Default::default(),
                extend_sections: false,
                extend_vocals: false,
            }))
            .unwrap();
        assert_eq!(moved.tracks[2].clips[0].start_beat, 8.);
        let mut scope = bass_lock(&p, NoteField::Pitch);
        verify(&scope, &p, &moved).unwrap();
        let original = scope.locked[0].note_ids.clone();
        locate_locks(&moved, &mut scope);
        assert_eq!(scope.locked[0].range.start_beat, 8.);
        select(&moved, &mut scope.locked[0]).unwrap();
        assert_eq!(scope.locked[0].note_ids, original);
        locate_locks(&p, &mut scope);
        assert_eq!(scope.locked[0].range.start_beat, 0.);
        assert!(verify(&bass_lock(&p, NoteField::Timing), &p, &moved).is_err());
    }

    #[test]
    fn chorus_transpose_and_second_verse_bass_velocity_keep_every_other_field() {
        let p = crate::create_demo_project();
        for (i, field) in [(0, NoteField::Pitch), (2, NoteField::Velocity)] {
            let t = &p.tracks[i];
            let c = &t.clips[0];
            let mut r = NoteRegion {
                track_id: t.id,
                clip_id: c.id,
                range: BeatRange {
                    start_beat: 8.,
                    end_beat: 16.,
                },
                note_ids: vec![],
                fields: vec![field],
            };
            select(&p, &mut r).unwrap();
            let scope = EditScope {
                editable: Some(r.clone()),
                locked: vec![],
            };
            let mut expected = p.clone();
            let ClipContent::Symbolic(ref mut notes) = expected.tracks[i].clips[0].content else {
                panic!()
            };
            for n in &mut notes.notes {
                if n.start_beat >= 8. {
                    if i == 0 {
                        n.pitch += 2
                    } else {
                        n.velocity *= 0.8
                    }
                }
            }
            let mut patches = variant(
                &p,
                &r,
                &AuditionVariant {
                    name: "chorus".into(),
                    pitches: None,
                    transform: Some(Variation::Transpose { semitones: 2 }),
                    mix: vec![],
                },
            )
            .unwrap();
            if i == 2 {
                for n in &mut patches {
                    n.pitch = None;
                    n.velocity = Some(
                        notes
                            .notes
                            .iter()
                            .find(|x| x.id == n.note_id)
                            .unwrap()
                            .velocity,
                    );
                }
            }
            let (after, _) = crate::ProjectStore::new(p.clone())
                .preview_command(humhum_schema::Command::PatchNotes {
                    track_id: t.id,
                    clip_id: c.id,
                    patches,
                })
                .unwrap();
            verify(&scope, &p, &after).unwrap();
            let sorted = |mut state: ProjectState| {
                if let ClipContent::Symbolic(s) = &mut state.tracks[i].clips[0].content {
                    s.notes.sort_by_key(|n| n.id.to_string());
                }
                state
            };
            if i == 2 {
                // Expected edited velocities are six-place decimal values.
                for n in &mut notes.notes {
                    if n.start_beat >= 8. {
                        n.velocity = (n.velocity * 1e6).round() / 1e6;
                    }
                }
            }
            assert_eq!(sorted(after), sorted(expected));
        }
    }
    #[test]
    fn crossing_boundary_is_explicit_and_overlapping_notes_are_selected_by_identity() {
        let mut p = crate::create_demo_project();
        let t = &mut p.tracks[0];
        let c = &mut t.clips[0];
        let ClipContent::Symbolic(s) = &mut c.content else {
            panic!()
        };
        let mut second = s.notes[0].clone();
        second.id = NoteId::new();
        let mut r = NoteRegion {
            track_id: t.id,
            clip_id: c.id,
            range: BeatRange {
                start_beat: 0.5,
                end_beat: 4.,
            },
            note_ids: vec![second.id],
            fields: vec![NoteField::Pitch],
        };
        s.notes.push(second);
        assert!(select(&p, &mut r).unwrap_err().contains("跨越"));
        r.range.start_beat = 0.;
        select(&p, &mut r).unwrap();
        assert_eq!(r.note_ids.len(), 1);
        let patch = variant(
            &p,
            &r,
            &AuditionVariant {
                name: "second".into(),
                pitches: Some(vec![79]),
                transform: None,
                mix: vec![],
            },
        )
        .unwrap();
        assert_eq!(patch[0].note_id, r.note_ids[0]);
    }
    #[test]
    fn only_selected_pitch_can_change_and_locks_survive_reopen() {
        let p = crate::create_demo_project();
        let track = &p.tracks[0];
        let c = &track.clips[0];
        let mut r = NoteRegion {
            track_id: track.id,
            clip_id: c.id,
            range: BeatRange {
                start_beat: 0.,
                end_beat: 16.,
            },
            note_ids: vec![],
            fields: vec![NoteField::Pitch],
        };
        select(&p, &mut r).unwrap();
        r.note_ids.truncate(1);
        let mut scope = EditScope {
            editable: Some(r.clone()),
            locked: vec![],
        };
        let mut changed = p.clone();
        let ClipContent::Symbolic(ref mut s) = changed.tracks[0].clips[0].content else {
            panic!()
        };
        s.notes[0].pitch += 1;
        verify(&scope, &p, &changed).unwrap();
        let mut leaked = changed.clone();
        leaked.tracks[1].name = "oops".into();
        assert!(verify(&scope, &p, &leaked).is_err());
        let ClipContent::Symbolic(ref mut s) = leaked.tracks[0].clips[0].content else {
            panic!()
        };
        s.notes[0].velocity = 0.53;
        assert!(
            verify(&scope, &p, &leaked)
                .unwrap_err()
                .contains("velocity")
        );
        scope.locked.push(r);
        let dir = tempfile::tempdir().unwrap();
        save(dir.path(), "main", &scope).unwrap();
        assert!(verify(&load(dir.path(), "main").unwrap(), &p, &changed).is_err());
        assert_eq!(load(dir.path(), "other").unwrap(), EditScope::default());
    }
}
