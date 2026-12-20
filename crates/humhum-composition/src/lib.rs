//! Composition controllers run on immutable inputs. Only the state layer applies
//! their plans, including preview, validation, commit and a single undo boundary.
mod layered;
mod linked;
mod merge;
mod procedural;
mod score;
mod shared;

use humhum_music::{
    alignment,
    structure::{clip, notes, target},
};
use humhum_schema::{ClipId, Command, ProjectState, SemanticNote, TrackId, composition::*};

pub fn start(
    state: &ProjectState,
    model: CompositionModel,
    intent: IntentStrategy,
) -> Result<Composition, String> {
    if let Some(c) = state.global.composition.as_deref() {
        if c.model != model {
            return Err("This project already has a composition model. Create a separate experiment from the same starting material.".into());
        }
        return Ok(Composition {
            intent,
            ..c.clone()
        });
    }
    Ok(Composition {
        model,
        intent,
        phrases: Default::default(),
    })
}

pub struct Plan {
    pub composition: Composition,
    pub commands: Vec<Command>,
    pub summary: String,
}

fn realize(
    state: &ProjectState,
    track_id: TrackId,
    clip_id: ClipId,
    position: f64,
    mut events: Vec<SemanticNote>,
) -> Result<Vec<Command>, String> {
    let c = target(state, track_id, clip_id)?;
    if position < 0. || !position.is_finite() {
        return Err("Clip position outside timeline".into());
    }
    if events.len() > 131072
        || events.iter().any(|n| {
            n.start_beat < 0.
                || n.start_beat >= c.duration_beats
                || n.duration_beats <= 0.
                || !(0.0..=1.).contains(&n.velocity)
                || n.pitch > 127
                || !n.start_beat.is_finite()
                || !n.duration_beats.is_finite()
                || !n.humanize_offset_ms.is_finite()
        })
    {
        return Err("Result would put notes outside the clip or MIDI range. Check pitch, time and velocity.".into());
    }
    let mut commands = vec![];
    if c.start_beat != position {
        commands.push(Command::MoveResizeClip {
            track_id,
            clip_id,
            start_beat: position,
            duration_beats: c.duration_beats,
        });
    }
    if shared::index(notes(c)?) != shared::index(&events) {
        shared::order(&mut events);
        commands.push(Command::ReplaceNotes {
            track_id,
            clip_id,
            notes: events,
        });
    }
    Ok(commands)
}

pub fn program(state: &ProjectState, output: Realization) -> Result<Plan, String> {
    let mut composition = start(
        state,
        CompositionModel::Procedural,
        configured(state)?.intent,
    )?;
    procedural::publish(state, &mut composition, &output)?;
    let c = target(state, output.track_id, output.clip_id)?;
    let commands = realize(state, output.track_id, c.id, c.start_beat, output.notes)?;
    Ok(Plan {
        composition,
        commands,
        summary: format!(
            "Generated {} at program revision {}",
            c.name, output.program.revision
        ),
    })
}

fn configured(state: &ProjectState) -> Result<&Composition, String> {
    state
        .global
        .composition
        .as_deref()
        .ok_or_else(|| "Select a composition model in the laboratory first".into())
}

pub fn edit(state: &ProjectState, edit: EditComposition) -> Result<Plan, String> {
    use CompositionModel::*;
    use Operation::*;
    let EditComposition {
        track_id,
        clip_id,
        operation,
    } = edit;
    let c = target(state, track_id, clip_id)?;
    let current = notes(c)?;
    let mut composition = configured(state)?.clone();
    let mut events = current.to_vec();
    let mut position = c.start_beat;
    let model = composition.model;
    let missing = "Capture this occurrence before changing its base";
    let previous = composition.phrases.get_mut(&clip_id);
    match (model, operation) {
        (_, Bake) => {
            if composition.phrases.remove(&clip_id).is_none() {
                return Err("No layers, links or program to bake".into());
            }
        }
        (
            Score,
            Transform {
                transpose,
                shift_beats,
                velocity_delta,
                note_ids,
            },
        ) => {
            score::transform(
                &mut events,
                &note_ids,
                transpose,
                shift_beats,
                velocity_delta,
            )?;
        }
        (Merge | Layered | Score, Capture { origin }) => {
            if previous.is_some() {
                return Err("Already captured. Bake before replacing the baseline.".into());
            }
            let source = origin.unwrap_or(clip_id);
            clip(state, source)?;
            let base = if model == Score { &[][..] } else { current };
            composition
                .phrases
                .insert(clip_id, shared::capture(source, base));
        }
        (Linked, Bind { links }) => {
            if links.is_empty() {
                composition.phrases.remove(&clip_id);
            } else {
                let mut phrase = shared::capture(clip_id, &[]);
                if let Some(source) = links.iter().find_map(|l| match l {
                    Link::Phrase { source_clip_id, .. } => Some(*source_clip_id),
                    _ => None,
                }) {
                    phrase.origin = composition
                        .phrases
                        .get(&source)
                        .map_or(source, |p| p.origin);
                }
                phrase.links = links;
                linked::bind(state, clip_id, &mut phrase)?;
                composition.phrases.insert(clip_id, phrase);
                linked::order(&composition)?;
                (position, events) = linked::apply(state, clip_id, &composition.phrases[&clip_id])?;
            }
        }
        (Linked, Refresh) => {
            (position, events) = linked::apply(
                state,
                clip_id,
                previous.ok_or("No links for this occurrence")?,
            )?;
        }
        (Layered, RemoveLayer { name }) => {
            let phrase = previous.ok_or(missing)?;
            layered::check_manual(phrase, current)?;
            let index = phrase
                .layers
                .iter()
                .position(|l| l.name == name)
                .ok_or("No layer by that name")?;
            phrase.layers.remove(index);
            events = layered::render(phrase)?;
        }
        (Layered, RecordLayer { name, relative }) => {
            layered::record(previous.ok_or(missing)?, current, name, relative)?;
        }
        (
            Layered,
            SetLayer {
                name,
                enabled,
                index,
            },
        ) => {
            let phrase = previous.ok_or(missing)?;
            layered::check_manual(phrase, current)?;
            layered::configure(phrase, &name, enabled, index)?;
            events = layered::render(phrase)?;
        }
        (
            Merge | Layered,
            Rebase {
                ascending_voices,
                match_fragments,
                source_clip_id,
                resolution,
            },
        ) => {
            if source_clip_id == clip_id {
                return Err("Choose a distinct proposal clip".into());
            }
            let phrase = previous.ok_or(missing)?;
            let source = notes(clip(state, source_clip_id)?.1)?;
            let generated = alignment::align(&phrase.base, source, clip_id, ascending_voices)?;
            if model == Merge {
                events = merge::reconcile(
                    &phrase.base,
                    current,
                    &generated,
                    resolution,
                    match_fragments,
                )?;
                phrase.base = generated;
            } else {
                if resolution != Resolution::Report || match_fragments {
                    return Err("Layered uses layer order. Resolution is a Merge option.".into());
                }
                layered::check_manual(phrase, current)?;
                phrase.base = generated;
                events = layered::render(phrase)?;
            }
        }
        _ => {
            return Err(format!(
                "Operation unavailable for {model:?}. Inspect this project's composition first."
            ));
        }
    }
    let commands = realize(state, track_id, clip_id, position, events)?;
    Ok(Plan {
        composition,
        commands,
        summary: format!("{model:?} · {}", c.name),
    })
}

/// Each link only runs after its sources. Re-evaluate against the new score in
/// topological order, so a section move is visible to harmony and derived phrases.
pub fn order(state: &ProjectState) -> Result<Vec<ClipId>, String> {
    match state.global.composition.as_deref() {
        Some(c) if c.model == CompositionModel::Linked => linked::order(c),
        _ => Ok(vec![]),
    }
}

pub fn follow(state: &ProjectState, id: ClipId) -> Result<Vec<Command>, String> {
    let config = configured(state)?;
    let (t, _) = clip(state, id)?;
    let links = config.phrases.get(&id).ok_or("Missing link target")?;
    let (position, events) = linked::apply(state, id, links)?;
    realize(state, t.id, id, position, events)
}

pub fn validate(state: &ProjectState) -> Result<(), String> {
    let Some(config) = state.global.composition.as_deref() else {
        return Ok(());
    };
    order(state)?;
    for (&id, p) in &config.phrases {
        let (_, c) = clip(state, id)?;
        notes(c)?;
        if (!p.layers.is_empty() && config.model != CompositionModel::Layered)
            || (!p.links.is_empty() && config.model != CompositionModel::Linked)
            || (p.program.is_some() != (config.model == CompositionModel::Procedural))
        {
            return Err(format!("Inconsistent {:?} data on {id}", config.model));
        }
        if let Some(program) = &p.program {
            procedural::validate_inputs(state, config, id, program)?;
        }
    }
    Ok(())
}
