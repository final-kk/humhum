use crate::shared::{capture, index};
use humhum_music::structure::{clip, notes, target};
use humhum_schema::{
    ProjectState,
    composition::{Composition, Realization},
};
use std::collections::BTreeSet;

pub fn publish(
    project: &ProjectState,
    config: &mut Composition,
    result: &Realization,
) -> Result<(), String> {
    let c = target(project, result.track_id, result.clip_id)?;
    let program = &result.program;
    validate_inputs(project, config, c.id, program)?;
    let current = notes(c)?;
    let previous = config.phrases.get(&c.id);
    let revision = previous
        .and_then(|p| p.program.as_ref())
        .map_or(0, |p| p.revision);
    if revision.checked_add(1) != Some(program.revision) {
        return Err("Generator changed. Read the current revision before publishing.".into());
    }
    if !result.replace_manual
        && previous.map_or(!current.is_empty(), |p| index(current) != index(&p.base))
    {
        return Err("Manual notes are present. Compare in preview and explicitly confirm replacement or choose an empty occurrence.".into());
    }
    let mut phrase = capture(c.id, &result.notes);
    phrase.program = Some(program.clone());
    config.phrases.insert(c.id, phrase);
    Ok(())
}

pub fn validate_inputs(
    project: &ProjectState,
    config: &Composition,
    id: humhum_schema::ClipId,
    program: &humhum_schema::composition::Program,
) -> Result<(), String> {
    if program.revision == 0
        || program.source.trim().is_empty()
        || program.source.len() > 131072
        || program.parameters.values().any(|v| !v.is_finite())
        || program.input_hash.len() != 64
        || !program.input_hash.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return Err("Invalid source, parameters or input fingerprint".into());
    }
    let mut seen = BTreeSet::new();
    let mut todo = program.inputs.clone();
    while let Some(input) = todo.pop() {
        if input == id {
            return Err("Generator input cycle. Use another source clip.".into());
        }
        if seen.insert(input) {
            clip(project, input)?;
            if let Some(parent) = config.phrases.get(&input).and_then(|p| p.program.as_ref()) {
                todo.extend(parent.inputs.iter().copied());
            }
        }
    }

    Ok(())
}
