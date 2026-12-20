use humhum_music::diff::{compare, performance};
use humhum_schema::{ClipContent, ProjectState, SoundSource};
use serde_json::{Value, json};

pub fn observe(before: &ProjectState, after: &ProjectState) -> Value {
    let first = performance(before);
    let last = performance(after);
    let d = compare(&first, &last);
    let mut tracks = vec![];
    let mut different = 0;
    for t in &after.tracks {
        let original = before.tracks.iter().find(|x| x.id == t.id);
        let instrument = match &t.source {
            SoundSource::NativeSynth(s) => format!("{:?}", s.preset),
            SoundSource::ExternalVst3(s) => s
                .instrument_selection
                .as_ref()
                .map(|i| i.name.clone())
                .unwrap_or_else(|| s.plugin_name.clone()),
            SoundSource::AudioPlayer => "Audio".into(),
            SoundSource::None => "—".into(),
            SoundSource::Sampler(_) => "Sampler".into(),
            SoundSource::Vocal(_) => "Vocal".into(),
        };
        let notes: Vec<_> = last
            .iter()
            .filter(|((id, _), _)| *id == t.id)
            .map(|(k, n)| {
                let status = match first.get(k) {
                    None => "new",
                    Some(prev) if prev == n => "same",
                    _ => "changed",
                };
                json!([
                    n.start_beat,
                    n.duration_beats,
                    n.pitch,
                    (n.velocity * 127.).round(),
                    status
                ])
            })
            .collect();
        let mut written = vec![];
        for c in &t.clips {
            if let ClipContent::Symbolic(s) = &c.content {
                for n in &s.notes {
                    let pitch = last.get(&(t.id, n.id)).map(|n| n.pitch);
                    if pitch != Some(n.pitch) {
                        different += 1;
                    }
                    written.push(json!([
                        c.start_beat + n.start_beat,
                        n.duration_beats,
                        n.pitch,
                        pitch
                    ]));
                }
            }
        }
        let clips:Vec<_>=t.clips.iter().map(|c|json!({"id":c.id,"name":c.name,"start":c.start_beat,"duration":c.duration_beats})).collect();
        tracks.push(json!({"name":t.name,"id":t.id,"changed":original!=Some(t),"notes":notes,"written":written,"clips":clips,"instrument":instrument}));
    }
    let removed: Vec<_> = before
        .tracks
        .iter()
        .filter(|t| !after.tracks.iter().any(|a| a.id == t.id))
        .map(|t| &t.name)
        .collect();
    let prior: Vec<_> = first
        .iter()
        .filter(|(k, n)| last.get(k) != Some(n))
        .map(|((id, _), n)| json!([n.start_beat, n.duration_beats, n.pitch, id]))
        .collect();
    json!({"tracks":tracks,"removed":removed,"prior":prior,"sections":after.global.sections,
        "chords":after.global.chord_track,"initialChords":before.global.chord_track,"tempo":after.global.tempo_map,"meters":after.global.time_signatures,
        "automation":after.automation.len(),"composition":after.global.composition,
        "notes":last.len(),"diff":{"added":d.added,"removed":d.removed,"pitches":d.pitches,"onsets":d.onsets,"durations":d.durations,"velocities":d.velocities,"expression":d.expression,"unresolved":different}})
}

/// Only attributes actually changed by the intervention are tested. A subsequent
/// reharmonization need not invalidate an independently changed velocity.
pub fn retention(before: &ProjectState, manual: &ProjectState, current: &ProjectState) -> Value {
    let a = performance(before);
    let b = performance(manual);
    let c = performance(current);
    let mut totals = std::collections::BTreeMap::<&str, [usize; 2]>::new();
    let mut track = |key, kept: bool| {
        let entry = totals.entry(key).or_default();
        entry[0] += usize::from(kept);
        entry[1] += 1;
    };
    for (id, n) in &b {
        let next = c.get(id);
        let Some(prior) = a.get(id) else {
            track("added", next == Some(n));
            continue;
        };
        macro_rules! changed{($($field:ident),*)=>{$(
          if prior.$field!=n.$field{track(stringify!($field),next.is_some_and(|v|v.$field==n.$field));}
        )*}}
        changed!(
            pitch,
            start_beat,
            duration_beats,
            velocity,
            articulation,
            performance,
            humanize_offset_ms,
            channel
        );
    }
    for k in a.keys().filter(|k| !b.contains_key(k)) {
        track("removed", !c.contains_key(k));
    }
    json!(totals)
}

/// Show co-occurrence, not inferred causality. Compare the resolved music and
/// the route's stored relationships on each side of a stage independently.
pub fn transition(before: &ProjectState, after: &ProjectState) -> Value {
    let first = performance(before);
    let last = performance(after);
    let mut rows = vec![];
    for t in &after.tracks {
        for c in &t.clips {
            let prior = before
                .tracks
                .iter()
                .flat_map(|t| &t.clips)
                .find(|v| v.id == c.id);
            let a = before
                .global
                .composition
                .as_ref()
                .and_then(|s| s.phrases.get(&c.id));
            let b = after
                .global
                .composition
                .as_ref()
                .and_then(|s| s.phrases.get(&c.id));
            let notes = |clip: &humhum_schema::Clip, source: &humhum_music::diff::Performance| {
                let mut events = humhum_music::diff::Performance::new();
                if let ClipContent::Symbolic(data) = &clip.content {
                    for note in &data.notes {
                        let key = (t.id, note.id);
                        if let Some(n) = source.get(&key) {
                            events.insert(key, n.clone());
                        }
                    }
                }
                events
            };
            let d = compare(
                &prior.map(|v| notes(v, &first)).unwrap_or_default(),
                &notes(c, &last),
            );
            if a == b && prior == Some(c) && d == Default::default() {
                continue;
            }
            rows.push(json!({"track":t.name,"clip":c.name,"id":c.id,"metadata":a!=b,
                "links":b.map(|p|&p.links),"program":b.and_then(|p|p.program.as_ref().map(|v|v.revision)),
                "layers":b.map(|p|p.layers.iter().filter(|l|l.enabled).map(|l|&l.name).collect::<Vec<_>>()),
                "baseChanged":a.map(|p|&p.base)!=b.map(|p|&p.base),
                "added":d.added,"removed":d.removed,"pitch":d.pitches,"onset":d.onsets,"duration":d.durations,"velocity":d.velocities,"expression":d.expression}));
        }
    }
    let remaining: std::collections::HashSet<_> = after
        .tracks
        .iter()
        .flat_map(|t| t.clips.iter().map(|c| c.id))
        .collect();
    for t in &before.tracks {
        for c in t.clips.iter().filter(|c| !remaining.contains(&c.id)) {
            let removed = if let ClipContent::Symbolic(data) = &c.content {
                data.notes
                    .iter()
                    .filter(|note| first.contains_key(&(t.id, note.id)))
                    .count()
            } else {
                0
            };
            rows.push(
                json!({"track":t.name, "clip":c.name, "id":c.id,"deleted":true,"removed":removed}),
            );
        }
    }
    json!(rows)
}

/// Resolve on demand. One stage can have many commits, and a batch has only one parent diff.
pub fn commit(store: &humhum_state::ProjectStore, head: &str) -> crate::Result<Value> {
    use crate::{err, worktree::Base};
    let current = Base::from_store(store, Some(head))?;
    let mut cursor = None;
    loop {
        let page = store
            .history(humhum_schema::history::ListProjectHistoryArgs {
                limit: Some(100),
                cursor,
                ..Default::default()
            })
            .map_err(err)?;
        if let Some(entry) = page.commits.iter().find(|c| c.hash == head) {
            let parent = entry.parents.first().ok_or("初始提交没有可比较的父版本")?;
            let previous = Base::from_store(store, Some(parent))?;
            return Ok(json!({"parent":parent,"head":head,"summary":entry.summary,
                "changes": transition(&previous.state, &current.state)}));
        }
        cursor = Some(page.next_cursor.ok_or("没有对应的提交")?);
    }
}
