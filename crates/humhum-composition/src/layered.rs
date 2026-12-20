use crate::shared::{index, order, pitch};
use humhum_schema::{
    SemanticNote,
    composition::{Layer, Phrase},
};
use std::collections::BTreeMap;

pub fn render(phrase: &Phrase) -> Result<Vec<SemanticNote>, String> {
    let mut result: BTreeMap<_, _> = phrase.base.iter().map(|n| (n.id, n.clone())).collect();
    for layer in phrase.layers.iter().filter(|l| l.enabled) {
        let before = index(&layer.before);
        let after = index(&layer.after);
        for (id, a) in &before {
            let Some(b) = after.get(id) else {
                result.remove(id);
                continue;
            };
            if a == b {
                continue;
            }
            let Some(n) = result.get_mut(id) else {
                return Err(format!(
                    "Layer '{}' needs missing note {id}. Review the split, enable its parent layer or bake current work.",
                    layer.name
                ));
            };
            if layer.relative {
                n.pitch = pitch(i32::from(n.pitch) + i32::from(b.pitch) - i32::from(a.pitch))?;
                n.start_beat = humhum_schema::numeric::beat_sum(
                    n.start_beat,
                    humhum_schema::numeric::beat_sum(b.start_beat, -a.start_beat),
                );
                n.duration_beats = humhum_schema::numeric::beat_sum(
                    n.duration_beats,
                    humhum_schema::numeric::beat_sum(b.duration_beats, -a.duration_beats),
                );
                n.velocity += b.velocity - a.velocity;
                n.humanize_offset_ms += b.humanize_offset_ms - a.humanize_offset_ms;
            } else {
                if a.pitch != b.pitch {
                    n.pitch = b.pitch;
                }
                if a.start_beat != b.start_beat {
                    n.start_beat = b.start_beat;
                }
                if a.duration_beats != b.duration_beats {
                    n.duration_beats = b.duration_beats;
                }
                if a.velocity != b.velocity {
                    n.velocity = b.velocity;
                }
                if a.humanize_offset_ms != b.humanize_offset_ms {
                    n.humanize_offset_ms = b.humanize_offset_ms;
                }
            }
            if a.channel != b.channel {
                n.channel = b.channel;
            }
            if a.performance != b.performance {
                n.performance.clone_from(&b.performance);
            }
            if a.articulation != b.articulation {
                n.articulation.clone_from(&b.articulation);
            }
        }
        for (id, n) in after {
            if !before.contains_key(&id) && result.insert(id, n.clone()).is_some() {
                return Err(format!("Layer '{}' adds duplicate note {id}", layer.name));
            }
        }
    }
    let mut notes = result.into_values().collect::<Vec<_>>();
    order(&mut notes);
    Ok(notes)
}

pub fn record(
    phrase: &mut Phrase,
    current: &[SemanticNote],
    name: String,
    relative: bool,
) -> Result<(), String> {
    if name.trim().is_empty() || name.len() > 160 || phrase.layers.iter().any(|l| l.name == name) {
        return Err("Give this layer a unique name (1..160 bytes)".into());
    }
    let previous = render(phrase)?;
    let left = index(&previous);
    let right = index(current);
    let before = previous
        .iter()
        .filter(|n| right.get(&n.id).copied() != Some(*n))
        .cloned()
        .collect::<Vec<_>>();
    let after = current
        .iter()
        .filter(|n| left.get(&n.id).copied() != Some(*n))
        .cloned()
        .collect::<Vec<_>>();
    if before.is_empty() && after.is_empty() {
        return Err("No manual changes since the last layer".into());
    }
    phrase.layers.push(Layer {
        name,
        relative,
        enabled: true,
        before,
        after,
    });
    Ok(())
}

pub fn check_manual(phrase: &Phrase, current: &[SemanticNote]) -> Result<(), String> {
    if index(&render(phrase)?) != index(current) {
        return Err(
            "Unrecorded manual edits. Use record_layer before changing the stack or base.".into(),
        );
    }
    Ok(())
}

pub fn configure(
    phrase: &mut Phrase,
    name: &str,
    enabled: Option<bool>,
    position: Option<usize>,
) -> Result<(), String> {
    let old = phrase
        .layers
        .iter()
        .position(|l| l.name == name)
        .ok_or_else(|| format!("Unknown layer {name}"))?;
    let to = position.unwrap_or(old);
    if to >= phrase.layers.len() {
        return Err("Layer index out of range (zero based)".into());
    }
    let mut layer = phrase.layers.remove(old);
    if let Some(on) = enabled {
        layer.enabled = on;
    }
    phrase.layers.insert(to, layer);
    Ok(())
}
