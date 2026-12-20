use humhum_schema::{ClipId, NoteId};
use uuid::Uuid;

/// A copy in a different occurrence can be regenerated without renumbering its events.
pub fn occurrence_note(occurrence: ClipId, source: NoteId) -> NoteId {
    NoteId::from_uuid(Uuid::new_v5(
        &occurrence.as_uuid(),
        source.as_uuid().as_bytes(),
    ))
}

pub fn generated_note(occurrence: ClipId, key: &str) -> NoteId {
    NoteId::from_uuid(Uuid::new_v5(
        &occurrence.as_uuid(),
        format!("event:{key}").as_bytes(),
    ))
}
