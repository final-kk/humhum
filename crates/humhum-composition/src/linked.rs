use crate::shared::pitch;
use humhum_music::structure::{chord_at, clip, notes};
use humhum_schema::{
    ClipId, ProjectState, SemanticNote,
    composition::{Composition, FollowField, Link, Phrase},
};
use std::collections::{BTreeMap, BTreeSet};

/// Topological order is stable for independent occurrences and bounded even on malformed projects.
pub fn order(config: &Composition) -> Result<Vec<ClipId>, String> {
    let mut count = BTreeMap::new();
    let mut outgoing = BTreeMap::<_, Vec<_>>::new();
    for (&id, p) in &config.phrases {
        let n = count.entry(id).or_insert(0usize);
        for link in &p.links {
            if let Link::Phrase { source_clip_id, .. } = link
                && config.phrases.contains_key(source_clip_id)
            {
                *n += 1;
                outgoing.entry(*source_clip_id).or_default().push(id);
            }
        }
    }
    let mut ready = count
        .iter()
        .filter(|(_, n)| **n == 0)
        .map(|(&id, _)| id)
        .collect::<BTreeSet<_>>();
    let mut sorted = Vec::new();
    while let Some(id) = ready.pop_first() {
        sorted.push(id);
        for next in outgoing.get(&id).into_iter().flatten() {
            if let Some(n) = count.get_mut(next) {
                *n -= 1;
                if *n == 0 {
                    ready.insert(*next);
                }
            }
        }
    }
    if sorted.len() != count.len() {
        return Err(format!(
            "Cyclic phrase dependency involving {:?}",
            count.iter().find(|(_, n)| **n != 0).map(|(id, _)| id)
        ));
    }
    Ok(sorted)
}

/// Establish correspondence once. Sorting after a pitch or timing change must
/// never make a different voice inherit the next update.
pub fn bind(project: &ProjectState, id: ClipId, phrase: &mut Phrase) -> Result<(), String> {
    let current = notes(clip(project, id)?.1)?;
    if phrase
        .links
        .iter()
        .any(|l| matches!(l, Link::Voicing { .. } | Link::Harmony { .. }))
    {
        phrase.base = current.to_vec();
    }
    for link in &phrase.links {
        if let Link::Phrase { source_clip_id, .. } = link {
            let from = notes(clip(project, *source_clip_id)?.1)?;
            if current.len() != from.len() {
                return Err("Select phrases with the same event count".into());
            }
            phrase.bindings.insert(
                *source_clip_id,
                current
                    .iter()
                    .zip(from)
                    .map(|(a, b)| (a.id, b.id))
                    .collect(),
            );
        }
    }
    Ok(())
}

pub fn apply(
    project: &ProjectState,
    id: ClipId,
    phrase: &Phrase,
) -> Result<(f64, Vec<SemanticNote>), String> {
    let links = &phrase.links;
    let (_, c) = clip(project, id)?;
    let mut start = c.start_beat;
    let mut current = notes(c)?.to_vec();
    let mut anchored = false;
    let mut owned = BTreeSet::new();
    for link in links {
        if let Link::Section {
            section_id,
            offset_beats,
        } = link
        {
            if anchored {
                return Err("Only one section anchor per occurrence".into());
            }
            let section = project
                .global
                .sections
                .iter()
                .find(|s| s.id == *section_id)
                .ok_or_else(|| format!("Missing section {section_id}. Rebind or detach."))?;
            start = humhum_schema::numeric::beat_sum(section.start_beat, *offset_beats);
            anchored = true;
        }
    }
    for link in links {
        match link {
            Link::Phrase {
                source_clip_id,
                transpose,
                fields,
            } => {
                if fields.is_empty() {
                    return Err("Select pitch, velocity or timing to follow".into());
                }
                let source = notes(clip(project, *source_clip_id)?.1)?;
                if source.len() != current.len() {
                    return Err(format!(
                        "Phrase {source_clip_id} changed shape. Check correspondence before following."
                    ));
                }
                let pairs = phrase
                    .bindings
                    .get(source_clip_id)
                    .ok_or("Missing phrase correspondence. Bind again.")?;
                let source = crate::shared::index(source);
                for n in &mut current {
                    let from = pairs
                        .get(&n.id)
                        .and_then(|id| source.get(id))
                        .ok_or("Linked identity changed. Verify the new phrase and rebind.")?;
                    for &field in fields {
                        if !owned.insert((n.id, field)) {
                            return Err(format!("Overlapping links for {}.{field:?}", n.id));
                        }
                        match field {
                            FollowField::Pitch => {
                                n.pitch = pitch(i32::from(from.pitch) + i32::from(*transpose))?
                            }
                            FollowField::Velocity => n.velocity = from.velocity,
                            FollowField::Timing => {
                                n.start_beat = from.start_beat;
                                n.duration_beats = from.duration_beats;
                            }
                        }
                    }
                }
            }
            Link::Section { .. } | Link::Harmony { .. } | Link::Voicing { .. } => {}
        }
    }
    let reference = crate::shared::index(&phrase.base);
    for link in links {
        if let Link::Voicing {
            inversion,
            note_ids,
        } = link
        {
            let mut wanted = note_ids.iter().copied().collect::<BTreeSet<_>>();
            let mut groups = BTreeMap::<_, Vec<_>>::new();
            for (i, n) in current.iter().enumerate() {
                if !note_ids.is_empty() && !wanted.remove(&n.id) {
                    continue;
                }
                if !owned.insert((n.id, FollowField::Pitch)) {
                    return Err(format!("Overlapping pitch links for {}", n.id));
                }
                let original = reference
                    .get(&n.id)
                    .ok_or("New voice. Rebind before voicing.")?;
                groups
                    .entry((n.start_beat * 1_000_000.).round() as i64)
                    .or_default()
                    .push((original.pitch, i));
            }
            if !wanted.is_empty() {
                return Err(format!("Voiced note removed: {wanted:?}"));
            }
            for mut group in groups.into_values() {
                group.sort_unstable();
                let (low, index) = group[0];
                let beat = start + current[index].start_beat;
                if group.len() < 2 || group.windows(2).any(|pair| pair[0].0 == pair[1].0) {
                    return Err(format!(
                        "Voicing at beat {beat} requires distinct simultaneous pitches. Use harmony for a single voice or select note_ids."
                    ));
                }
                let chord = chord_at(project, beat)
                    .ok_or_else(|| format!("Missing chord at beat {beat}"))?;
                let tones = humhum_music::structure::chord_intervals(chord.quality);
                let inv = usize::from(*inversion);
                let first = tones
                    .get(inv)
                    .ok_or_else(|| format!("Invalid inversion at beat {beat}"))?;
                let pc = i32::from(chord.root_pitch_class) + i32::from(*first);
                let root = i32::from(low) + (pc - i32::from(low) + 6).rem_euclid(12)
                    - 6
                    - i32::from(*first);
                for (j, (_, index)) in group.into_iter().enumerate() {
                    let slot = j + inv;
                    current[index].pitch = pitch(
                        root + i32::from(tones[slot % tones.len()])
                            + 12 * (slot / tones.len()) as i32,
                    )?;
                }
            }
        }
        if let Link::Harmony {
            semitones,
            note_ids,
        } = link
        {
            let mut wanted = note_ids.iter().copied().collect::<BTreeSet<_>>();
            for n in &mut current {
                if !note_ids.is_empty() && !wanted.remove(&n.id) {
                    continue;
                }
                if !owned.insert((n.id, FollowField::Pitch)) {
                    return Err(format!("Overlapping pitch links for {}", n.id));
                }
                let beat = start + n.start_beat;
                let chord = chord_at(project, beat)
                    .ok_or_else(|| format!("No active chord at beat {beat}. Add one or detach."))?;
                let pc = (i32::from(chord.bass_pitch_class.unwrap_or(chord.root_pitch_class))
                    + i32::from(*semitones))
                .rem_euclid(12);
                let anchor = i32::from(reference.get(&n.id).map_or(n.pitch, |base| base.pitch));
                n.pitch = pitch(anchor + (pc - anchor + 6).rem_euclid(12) - 6)?;
            }
            if !wanted.is_empty() {
                return Err(format!("Linked note removed: {wanted:?}"));
            }
        }
    }
    Ok((start, current))
}
