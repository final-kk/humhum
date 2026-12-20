use humhum_api::{
    HumhumClient,
    note_reads::{Notes, Target},
};
use humhum_schema::{
    Command, ProjectVersion, SemanticNote,
    query::{GetClipArgs, ProjectQuery, QueryPage},
};
use std::collections::HashMap;

pub async fn validate_reads(
    client: &mut HumhumClient,
    commands: &[Command],
    version: ProjectVersion,
) -> Result<(), String> {
    let mut current: HashMap<Target, Notes> = HashMap::new();
    if client.note_reads.needs_compare(&version)? {
        let mut stack: Vec<_> = commands.iter().collect();
        while let Some(command) = stack.pop() {
            let (track_id, clip_id) = match command {
                Command::Batch { commands } => {
                    stack.extend(commands);
                    continue;
                }
                Command::EditComposition(edit)
                    if matches!(
                        edit.operation,
                        humhum_schema::composition::Operation::Capture { .. }
                    ) =>
                {
                    (&edit.track_id, &edit.clip_id)
                }
                Command::EditComposition(edit) if matches!(&edit.operation,humhum_schema::composition::Operation::Transform{note_ids,..} if !note_ids.is_empty()) => {
                    (&edit.track_id, &edit.clip_id)
                }
                Command::PatchNotes {
                    track_id, clip_id, ..
                }
                | Command::DeleteNotes {
                    track_id, clip_id, ..
                } => (track_id, clip_id),
                _ => continue,
            };
            let key = (*track_id, *clip_id);
            if current.contains_key(&key) {
                continue;
            }
            let mut page = QueryPage {
                limit: Some(1024),
                cursor: None,
            };
            let mut notes = Notes::new();
            loop {
                let r = client
                    .query_project(&ProjectQuery::GetClip(GetClipArgs {
                        track_id: *track_id,
                        clip_id: *clip_id,
                        beat_range: None,
                        page: page.clone(),
                    }))
                    .await
                    .map_err(|e| e.to_string())?;
                if r["version"] != serde_json::json!(version) {
                    return Err("note read conflict: retry get_clip after project changed".into());
                }
                let rows: Vec<SemanticNote> =
                    serde_json::from_value(r["notes"].clone()).map_err(|e| e.to_string())?;
                notes.extend(rows.into_iter().map(|n| (n.id, n)));
                page.cursor = r["next_cursor"].as_str().map(String::from);
                if page.cursor.is_none()
                    || Some(notes.len() as u64) == r["total_note_count"].as_u64()
                {
                    break;
                }
            }
            current.insert(key, notes);
        }
    }
    client.note_reads.validate(commands, &version, &current)
}
