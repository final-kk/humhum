use crate::identity::occurrence_note;
use humhum_schema::{ClipId, NoteId, SemanticNote};
use std::collections::{BTreeMap, BTreeSet};

/// Keep authoritative identity first. For another clip, a unique onset in a voice
/// can identify a transposition. A chord with multiple equally plausible matches
/// needs a decision instead of arbitrarily pairing by index.
pub fn align(
    base: &[SemanticNote],
    proposed: &[SemanticNote],
    occurrence: ClipId,
    ascending_voices: bool,
) -> Result<Vec<SemanticNote>, String> {
    let ids: BTreeSet<_> = base.iter().map(|n| n.id).collect();
    let mut used: BTreeSet<_> = proposed
        .iter()
        .map(|n| n.id)
        .filter(|id| ids.contains(id))
        .collect();
    let mut positions = BTreeMap::<(u8, i64), Vec<&SemanticNote>>::new();
    for n in base {
        positions.entry(onset(n)).or_default().push(n);
    }
    let mut mapped = BTreeMap::<NoteId, NoteId>::new();
    let mut candidates = BTreeMap::<_, Vec<&SemanticNote>>::new();
    for n in proposed.iter().filter(|n| !ids.contains(&n.id)) {
        candidates.entry(onset(n)).or_default().push(n);
    }
    for (at, mut future) in candidates {
        let Some(past) = positions.get_mut(&at) else {
            continue;
        };
        past.retain(|n| !used.contains(&n.id));
        if past.is_empty() {
            continue;
        }
        if ascending_voices && future.len() == past.len() {
            future.sort_by_key(|n| n.pitch);
            past.sort_by_key(|n| n.pitch);
            if !past
                .windows(2)
                .chain(future.windows(2))
                .any(|w| w[0].pitch == w[1].pitch)
            {
                for (n, old) in future.iter().zip(past) {
                    mapped.insert(n.id, old.id);
                }
                continue;
            }
        }
        // Match unambiguous pitches first. A single same-time unmatched pair
        // remains identifiable even when the pitch changed.
        let mut frequencies = [0usize; 256];
        for n in &future {
            frequencies[n.pitch as usize] += 1;
        }
        for n in &future {
            if frequencies[n.pitch as usize] != 1 {
                continue;
            }
            let mut options = past.iter().filter(|m| m.pitch == n.pitch);
            if let Some(m) = options.next()
                && options.next().is_none()
            {
                used.insert(m.id);
                mapped.insert(n.id, m.id);
            }
        }
        future.retain(|n| !mapped.contains_key(&n.id));
        past.retain(|n| !used.contains(&n.id));
        if future.is_empty() || past.is_empty() {
            continue;
        }
        if future.len() != 1 || past.len() != 1 {
            return Err(format!(
                "Ambiguous voice at beat {}. Preserve source IDs, or choose ascending_voices for equal-sized chords with distinct pitches.",
                future[0].start_beat
            ));
        }
        mapped.insert(future[0].id, past[0].id);
    }
    for n in proposed {
        mapped.entry(n.id).or_insert_with(|| {
            if ids.contains(&n.id) {
                n.id
            } else {
                occurrence_note(occurrence, n.id)
            }
        });
    }
    proposed
        .iter()
        .map(|n| {
            let mut out = n.clone();
            out.id = mapped[&n.id];
            if let Some(p) = &mut out.performance
                && let Some(from) = p.transition_from
            {
                p.transition_from = Some(
                    *mapped
                        .get(&from)
                        .ok_or_else(|| format!("Unmapped articulation source {from}"))?,
                );
            }
            Ok(out)
        })
        .collect()
}

fn onset(n: &SemanticNote) -> (u8, i64) {
    (n.channel, (n.start_beat * 1_000_000.).round() as i64)
}
