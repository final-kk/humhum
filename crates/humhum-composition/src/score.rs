use crate::shared::{pitch, velocity};
use humhum_schema::{NoteId, SemanticNote};
use std::collections::BTreeSet;

pub fn transform(
    notes: &mut [SemanticNote],
    ids: &[NoteId],
    semitones: i16,
    shift: f64,
    delta: i16,
) -> Result<(), String> {
    let mut specified: BTreeSet<_> = ids.iter().copied().collect();
    for n in notes {
        if !ids.is_empty() && !specified.remove(&n.id) {
            continue;
        }
        n.pitch = pitch(i32::from(n.pitch) + i32::from(semitones))?;
        n.start_beat = humhum_schema::numeric::beat_sum(n.start_beat, shift);
        n.velocity = velocity(n.velocity, i32::from(delta))?;
    }
    if let Some(id) = specified.first() {
        return Err(format!("Unknown note {id}"));
    }
    Ok(())
}
