//! Per-reader evidence for optimistic note edits. Only projected, delivered rows count.
use humhum_schema::{ClipId, Command, NoteId, ProjectVersion, SemanticNote, TrackId};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};

pub type Target = (TrackId, ClipId);
pub type Notes = HashMap<NoteId, SemanticNote>;

#[derive(Default)]
struct Read {
    at: Option<ProjectVersion>,
    notes: Notes,
    total: Option<usize>,
}

#[derive(Default)]
struct Ledger {
    at: Option<ProjectVersion>,
    clips: HashMap<Target, Read>,
}

#[derive(Clone, Default)]
pub struct NoteReads(Arc<Mutex<Ledger>>);

impl NoteReads {
    pub fn observe(
        &self,
        tool: &str,
        response: &Value,
        unsliced: bool,
        total: Option<usize>,
    ) -> Result<(), String> {
        if !matches!(tool, "get_clip" | "get_vocal_clip" | "query_notes") {
            return Ok(());
        }
        let version: ProjectVersion =
            serde_json::from_value(response["version"].clone()).map_err(|e| e.to_string())?;
        let mut ledger = self.0.lock().map_err(|_| "note read ledger unavailable")?;
        if ledger
            .at
            .as_ref()
            .is_some_and(|v| v.branch != version.branch || v.session_id != version.session_id)
        {
            ledger.clips.clear();
        }
        ledger.at = Some(version.clone());
        let mut add = |track: &Value,
                       clip: &Value,
                       rows: &Value,
                       total: Option<usize>|
         -> Result<(), String> {
            if !rows.is_array() {
                return Ok(());
            }
            let target: Target = serde_json::from_value(serde_json::json!([track, clip]))
                .map_err(|e| e.to_string())?;
            let rows: Vec<SemanticNote> =
                serde_json::from_value(rows.clone()).map_err(|e| e.to_string())?;
            let read = ledger.clips.entry(target).or_default();
            if read.at.as_ref() != Some(&version) {
                *read = Read {
                    at: Some(version.clone()),
                    ..Default::default()
                };
            }
            if let Some(count) = total {
                read.total = Some(count)
            }
            read.notes.extend(rows.into_iter().map(|n| (n.id, n)));
            Ok(())
        };
        if tool == "get_vocal_clip" {
            let notes = &response["clip"]["content"]["notes"];
            add(
                &response["track_id"],
                &response["clip_id"],
                notes,
                notes.as_array().map(Vec::len),
            )?;
        } else if tool == "get_clip" {
            add(
                &response["track_id"],
                &response["id"],
                &response["notes"],
                total.filter(|_| unsliced),
            )?;
        } else if let Some(tracks) = response["tracks"].as_array() {
            for track in tracks {
                for clip in track["clips"].as_array().into_iter().flatten() {
                    add(&track["track_id"], &clip["clip_id"], &clip["notes"], None)?;
                }
            }
        }
        Ok(())
    }

    pub fn needs_compare(&self, version: &ProjectVersion) -> Result<bool, String> {
        let ledger = self.0.lock().map_err(|_| "note read ledger unavailable")?;
        Ok(ledger
            .clips
            .values()
            .filter_map(|c| c.at.as_ref())
            .any(|v| {
                v != version && v.branch == version.branch && v.session_id == version.session_id
            }))
    }

    pub fn validate(
        &self,
        commands: &[Command],
        version: &ProjectVersion,
        current: &HashMap<Target, Notes>,
    ) -> Result<(), String> {
        let ledger = self.0.lock().map_err(|_| "note read ledger unavailable")?;
        let mut created = HashSet::new();
        let mut inserted = HashSet::new();
        let mut stack: Vec<_> = commands.iter().rev().collect();
        while let Some(cmd) = stack.pop() {
            let target = match cmd {
                Command::Batch { commands } => {
                    stack.extend(commands.iter().rev());
                    continue;
                }
                Command::AddClip { track_id, clip, .. } => {
                    created.insert((*track_id, clip.id));
                    continue;
                }
                Command::InsertNotes {
                    track_id,
                    clip_id,
                    notes,
                } => {
                    inserted.extend(notes.iter().map(|n| (*track_id, *clip_id, n.id)));
                    continue;
                }
                Command::EditComposition(edit) => (edit.track_id, edit.clip_id),
                Command::RealizeProgram(output) => (output.track_id, output.clip_id),
                Command::ReplaceNotes {
                    track_id, clip_id, ..
                }
                | Command::PatchNotes {
                    track_id, clip_id, ..
                }
                | Command::DeleteNotes {
                    track_id, clip_id, ..
                } => (*track_id, *clip_id),
                _ => continue,
            };
            if created.contains(&target) {
                continue;
            }
            let conflict = |reason: &str| {
                format!(
                    "note read conflict on clip {}: {reason}; read get_clip again and replan",
                    target.1
                )
            };
            let read = ledger.clips.get(&target).filter(|_| {
                ledger.at.as_ref().is_some_and(|v| {
                    v.branch == version.branch && v.session_id == version.session_id
                })
            });
            let unchanged = read.and_then(|r| r.at.as_ref()) == Some(version);
            let before = |id: &NoteId| {
                read.and_then(|r| r.notes.get(id))
                    .ok_or_else(|| conflict(&format!("unread note {id}")))
            };
            match cmd {
                Command::EditComposition(edit) if matches!(&edit.operation, humhum_schema::composition::Operation::Transform{note_ids,..} if !note_ids.is_empty()) => {
                    if let humhum_schema::composition::Operation::Transform { note_ids, .. } =
                        &edit.operation
                    {
                        for id in note_ids {
                            if inserted.contains(&(target.0, target.1, *id)) {
                                continue;
                            }
                            let old = before(id)?;
                            if !unchanged
                                && current.get(&target).and_then(|c| c.get(id)) != Some(old)
                            {
                                return Err(conflict(&format!("note {id} changed or removed")));
                            }
                        }
                    }
                }
                // Capture copies an existing phrase into metadata, without replacing
                // any score data. A preceding capture elsewhere can advance HEAD.
                Command::EditComposition(edit)
                    if matches!(
                        edit.operation,
                        humhum_schema::composition::Operation::Capture { .. }
                    ) =>
                {
                    if !read.is_some_and(|r| {
                        r.total == Some(r.notes.len())
                            && (unchanged || current.get(&target) == Some(&r.notes))
                    }) {
                        return Err(conflict("capture needs a complete, unchanged phrase"));
                    }
                }
                Command::ReplaceNotes { .. }
                | Command::EditComposition(_)
                | Command::RealizeProgram(_) => {
                    if !unchanged || !read.is_some_and(|r| r.total == Some(r.notes.len())) {
                        return Err(conflict(
                            "whole-clip composition or replace_notes requires every note on the current version",
                        ));
                    }
                }
                Command::PatchNotes { patches, .. } => {
                    for p in patches {
                        let id = p.note_id;
                        if inserted.contains(&(target.0, target.1, id)) {
                            continue;
                        }
                        let old = before(&id)?;
                        if !unchanged {
                            let n = current
                                .get(&target)
                                .and_then(|c| c.get(&id))
                                .ok_or_else(|| conflict(&format!("missing note {id}")))?;
                            macro_rules! check {
                                ($($field:ident),*) => {
                                    $(if p.$field.is_some() && old.$field != n.$field {
                                        return Err(conflict(&format!(
                                            "note {id} changed {} (read {}, current {})",
                                            stringify!($field), old.$field, n.$field
                                        )))
                                    })*
                                };
                            }
                            check!(channel, pitch, velocity, start_beat, duration_beats);
                        }
                    }
                }
                Command::DeleteNotes { note_ids, .. } => {
                    for id in note_ids {
                        if inserted.contains(&(target.0, target.1, *id)) {
                            continue;
                        }
                        let old = before(id)?;
                        if !unchanged && current.get(&target).and_then(|c| c.get(id)) != Some(old) {
                            return Err(conflict(&format!("note {id} changed or removed")));
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use humhum_schema::composition::{EditComposition, Operation};
    use serde_json::json;
    #[test]
    fn targeted_transform_checks_real_notes_across_unrelated_commits() {
        let ledger = NoteReads::default();
        let track_id = TrackId::new();
        let clip_id = ClipId::new();
        let other = ClipId::new();
        let id = NoteId::new();
        let n: SemanticNote = serde_json::from_value(
            json!({"id":id,"start_beat":0.0,"duration_beats":1.0,"pitch":60,"velocity":0.7}),
        )
        .unwrap();
        let mut v = ProjectVersion {
            session_id: "instance".into(),
            branch: "main".into(),
            head_commit: "a".into(),
            revision: 1,
            sequence: 1,
        };
        ledger
            .observe(
                "get_clip",
                &json!({"version":v,"track_id":track_id,"id":clip_id,"notes":[n]}),
                true,
                Some(1),
            )
            .unwrap();
        v.sequence += 1;
        v.revision += 1;
        ledger
            .observe(
                "get_clip",
                &json!({"version":v,"track_id":track_id,"id":other,"notes":[]}),
                true,
                Some(0),
            )
            .unwrap();
        let command = |ids| {
            Command::EditComposition(Box::new(EditComposition {
                track_id,
                clip_id,
                operation: Operation::Transform {
                    note_ids: ids,
                    transpose: 1,
                    shift_beats: 0.,
                    velocity_delta: 0,
                },
            }))
        };
        let mut live = HashMap::from([((track_id, clip_id), Notes::from([(id, n)]))]);
        let capture = Command::EditComposition(Box::new(EditComposition {
            track_id,
            clip_id,
            operation: Operation::Capture { origin: None },
        }));
        ledger
            .validate(std::slice::from_ref(&capture), &v, &live)
            .unwrap();
        assert!(
            ledger
                .validate(std::slice::from_ref(&capture), &v, &HashMap::new())
                .is_err()
        );
        assert!(ledger.needs_compare(&v).unwrap());
        ledger.validate(&[command(vec![id])], &v, &live).unwrap();
        assert!(ledger.validate(&[command(vec![])], &v, &live).is_err());
        live.get_mut(&(track_id, clip_id))
            .unwrap()
            .get_mut(&id)
            .unwrap()
            .pitch += 2;
        assert!(ledger.validate(&[command(vec![id])], &v, &live).is_err());
        assert!(ledger.validate(&[capture], &v, &live).is_err());
    }
}
