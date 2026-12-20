use humhum_schema::{ClipId, NoteId, SemanticNote, composition::Phrase};
use std::collections::BTreeMap;

pub fn capture(origin: ClipId, notes: &[SemanticNote]) -> Phrase {
    Phrase {
        origin,
        base: notes.to_vec(),
        links: vec![],
        bindings: Default::default(),
        layers: vec![],
        program: None,
    }
}

pub fn index(notes: &[SemanticNote]) -> BTreeMap<NoteId, &SemanticNote> {
    notes.iter().map(|n| (n.id, n)).collect()
}

pub fn pitch(pitch: i32) -> Result<u8, String> {
    if !(0..=127).contains(&pitch) {
        return Err(format!("Pitch {pitch} outside MIDI range"));
    }
    Ok(pitch as u8)
}

pub fn velocity(v: f32, delta: i32) -> Result<f32, String> {
    if delta == 0 {
        return Ok(v);
    }
    let value = (v * 127.).round() as i32 + delta;
    if !(1..=127).contains(&value) {
        return Err(format!("Velocity {value} outside MIDI range 1..127"));
    }
    Ok(value as f32 / 127.)
}

pub fn order(notes: &mut [SemanticNote]) {
    notes.sort_by(|a, b| {
        a.start_beat
            .total_cmp(&b.start_beat)
            .then(a.pitch.cmp(&b.pitch))
            .then(a.id.cmp(&b.id))
    });
}
