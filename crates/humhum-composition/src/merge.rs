use crate::shared::{index, order};
use humhum_schema::{SemanticNote, composition::Resolution};

pub fn reconcile(
    base: &[SemanticNote],
    manual: &[SemanticNote],
    generated: &[SemanticNote],
    resolution: Resolution,
    match_fragments: bool,
) -> Result<Vec<SemanticNote>, String> {
    if match_fragments {
        let (base, manual) = fragments(base, manual, generated, resolution)?;
        return reconcile(&base, &manual, generated, resolution, false);
    }
    let (b, u, g) = (index(base), index(manual), index(generated));
    let ids = b
        .keys()
        .chain(u.keys())
        .chain(g.keys())
        .collect::<std::collections::BTreeSet<_>>();
    let mut result = Vec::new();
    let mut conflicts = Vec::new();
    for id in ids {
        let (old, left, right) = (b.get(id).copied(), u.get(id).copied(), g.get(id).copied());
        let mut conflict = |field: &str| {
            if resolution == Resolution::Report && conflicts.len() < 12 {
                conflicts.push(format!("{id}.{field}"));
            }
            resolution == Resolution::Generated
        };
        let value = if old == left {
            right.cloned()
        } else if old == right || left == right {
            left.cloned()
        } else if let (Some(a), Some(m), Some(n)) = (old, left, right) {
            let mut next = m.clone();
            macro_rules! field {
                ($key:ident) => {
                    if m.$key == a.$key
                        || (n.$key != a.$key && m.$key != n.$key && conflict(stringify!($key)))
                    {
                        next.$key = n.$key.clone();
                    }
                };
            }
            field!(pitch);
            field!(velocity);
            field!(start_beat);
            field!(duration_beats);
            field!(channel);
            field!(articulation);
            field!(humanize_offset_ms);
            field!(performance);
            Some(next)
        } else if conflict("presence") {
            right.cloned()
        } else {
            left.cloned()
        };
        if let Some(n) = value {
            result.push(n);
        }
    }
    if !conflicts.is_empty() {
        return Err(format!(
            "Musical conflicts: {}. Preview resolution manual and generated separately. Only conflicting fields differ.",
            conflicts.join(", ")
        ));
    }
    order(&mut result);
    Ok(result)
}

// Only an explicit request permits carrying edits over a change in articulation count.
// A split is unambiguous only when every piece exactly tiles the original span.
fn fragments(
    base: &[SemanticNote],
    manual: &[SemanticNote],
    generated: &[SemanticNote],
    resolution: Resolution,
) -> Result<(Vec<SemanticNote>, Vec<SemanticNote>), String> {
    let past = index(base);
    let future = index(generated);
    let mut before = base.to_vec();
    let mut left = manual.to_vec();
    let mut positions = std::collections::BTreeMap::new();
    let tick = |t: f64| (t * 1_000_000.).round() as i64;
    for n in generated {
        positions
            .entry((n.channel, n.pitch, tick(n.start_beat)))
            .or_insert_with(Vec::new)
            .push(n);
    }
    for (i, old) in base.iter().enumerate() {
        let Some(first) = future.get(&old.id) else {
            continue;
        };
        if first.start_beat != old.start_beat || first.duration_beats >= old.duration_beats {
            continue;
        }
        let end = tick(old.start_beat + old.duration_beats);
        let mut at = tick(first.start_beat + first.duration_beats);
        let mut children = vec![];
        while at < end {
            let Some(pieces) = positions.get(&(first.channel, first.pitch, at)) else {
                break;
            };
            if pieces.len() != 1 || past.contains_key(&pieces[0].id) {
                break;
            }
            let n = pieces[0];
            let next = tick(n.start_beat + n.duration_beats);
            if next <= at || next > end {
                break;
            }
            children.push(n);
            at = next;
        }
        if children.is_empty() || at != end {
            continue;
        }
        let Some(j) = left.iter().position(|m| m.id == old.id) else {
            match resolution {
                Resolution::Report => {
                    return Err(format!(
                        "Manual deletion conflicts with split of {}",
                        old.id
                    ));
                }
                Resolution::Generated => continue,
                Resolution::Manual => {
                    before.extend(children.into_iter().cloned());
                    continue;
                }
            }
        };
        let mut m = left[j].clone();
        if m.start_beat != old.start_beat
            || m.duration_beats != old.duration_beats
            || m.performance != old.performance
        {
            match resolution {
                Resolution::Report => {
                    return Err(format!(
                        "Manual timing or expression conflicts with split of {}",
                        old.id
                    ));
                }
                Resolution::Generated => {
                    m.start_beat = old.start_beat;
                    m.performance = old.performance.clone();
                    left[j] = m.clone();
                }
                Resolution::Manual => {
                    before.extend(children.into_iter().cloned());
                    before[i].duration_beats = first.duration_beats;
                    left[j] = m;
                    continue;
                }
            }
        }
        before[i].duration_beats = first.duration_beats;
        left[j].duration_beats = first.duration_beats;
        for child in children {
            let project = |mut copy: SemanticNote| {
                copy.id = child.id;
                copy.start_beat = child.start_beat;
                copy.duration_beats = child.duration_beats;
                copy
            };
            before.push(project(old.clone()));
            left.push(project(m.clone()));
        }
    }
    Ok((before, left))
}
