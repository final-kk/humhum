use humhum_compiler::tempo::CompiledTempoMap;
use humhum_schema::{
    Clip, ClipContent, GlobalContext,
    vocal::{
        VOCAL_PROTOCOL_VERSION, VocalSyllable, VocalSynthesisRequest, VocalTimedNote,
        VocalTimedPoint, VocalVoice,
    },
};
use std::collections::HashSet;

pub struct Phrase {
    pub start_seconds: f64,
    pub start_beat: f64,
    pub end_beat: f64,
    pub request: VocalSynthesisRequest,
}

pub fn build_phrases(
    global: &GlobalContext,
    clip: &Clip,
    voice: &VocalVoice,
) -> Result<Vec<Phrase>, String> {
    let ClipContent::Symbolic(symbolic) = &clip.content else {
        return Err("singing requires a symbolic clip".into());
    };
    let tempo = CompiledTempoMap::build(global.sample_rate, &global.tempo_map)
        .map_err(|e| e.to_string())?;
    let mut notes: Vec<_> = symbolic
        .notes
        .iter()
        .filter(|n| n.start_beat < clip.duration_beats)
        .collect();
    notes.sort_by(|a, b| a.start_beat.total_cmp(&b.start_beat).then(a.id.cmp(&b.id)));
    if let Some(pair) = notes
        .windows(2)
        .find(|p| p[0].start_beat + p[0].duration_beats > p[1].start_beat + 1e-7)
    {
        return Err(format!(
            "overlapping vocal notes {} and {}",
            pair[0].id, pair[1].id
        ));
    }
    let tuning = symbolic
        .vocal
        .as_ref()
        .map(|s| s.tuning.clone())
        .unwrap_or_default();
    let mut groups = Vec::new();
    let mut first = 0;
    for i in 1..notes.len() {
        let end = clip.start_beat + notes[i - 1].start_beat + notes[i - 1].duration_beats;
        let start = clip.start_beat + notes[i].start_beat;
        let shared_syllable = symbolic.vocal.as_ref().is_some_and(|v| {
            v.syllables
                .iter()
                .any(|s| s.note_ids.contains(&notes[i - 1].id) && s.note_ids.contains(&notes[i].id))
        });
        if !shared_syllable
            && !tuning.breaths.contains_key(&notes[i - 1].id)
            && tempo.beat_to_seconds(start) - tempo.beat_to_seconds(end)
                >= f64::from(tuning.setup.split_ms.unwrap_or(250)) / 1000.
        {
            groups.push(&notes[first..i]);
            first = i;
        }
    }
    if first < notes.len() {
        groups.push(&notes[first..]);
    }
    let mut phrases = Vec::new();
    let mut previous_end = 0.0_f64;
    for group in groups {
        let start_beat = clip.start_beat + group[0].start_beat;
        let last = group[group.len() - 1];
        let end_beat =
            clip.start_beat + (last.start_beat + last.duration_beats).min(clip.duration_beats);
        let origin = tempo.beat_to_seconds(start_beat);
        let ids: HashSet<_> = group.iter().map(|n| n.id).collect();
        let mut syllables = Vec::new();
        let mut assigned = HashSet::new();
        if let Some(vocal) = &symbolic.vocal {
            for syllable in &vocal.syllables {
                let mut current = syllable.clone();
                current.note_ids.retain(|id| ids.contains(id));
                if !current.note_ids.is_empty() {
                    assigned.extend(current.note_ids.iter().copied());
                    syllables.push(current);
                }
            }
        }
        for note in group {
            if !assigned.contains(&note.id) {
                syllables.push(VocalSyllable {
                    note_ids: vec![note.id],
                    text: match voice.language.as_str() {
                        "zh" => "啊",
                        "ja" => "あ",
                        _ => "ah",
                    }
                    .into(),
                    language: None,
                    pronunciation: None,
                    phonemes: Vec::new(),
                    pronunciation_locked: false,
                });
            }
        }
        let timed = group
            .iter()
            .map(|note| {
                let start = tempo.beat_to_seconds(clip.start_beat + note.start_beat);
                let end = tempo.beat_to_seconds(
                    clip.start_beat
                        + (note.start_beat + note.duration_beats).min(clip.duration_beats),
                );
                VocalTimedNote {
                    id: note.id,
                    pitch: note.pitch,
                    start_seconds: start - origin,
                    duration_seconds: end - start,
                    velocity: note.velocity,
                    vibrato: symbolic
                        .vocal
                        .as_ref()
                        .and_then(|v| v.vibrato.get(&note.id).copied()),
                }
            })
            .collect();
        let mut local = tuning.clone();
        local.breaths.retain(|k, _| ids.contains(k));
        local.takes.retain(|k, _| ids.contains(k));
        if local.takes.values().any(|t| !ids.contains(&t.end_note_id)) {
            return Err("retake must stay within one phrase".into());
        }
        local.regions.retain(|r| {
            r.start_beat < end_beat - clip.start_beat && r.end_beat > start_beat - clip.start_beat
        });
        let mut clock = vec![[
            0.,
            start_beat - clip.start_beat,
            tempo.bpm_at_sample(tempo.beat_to_sample(start_beat)) / 60.,
        ]];
        for seg in &tempo.segments {
            if seg.start_beat > start_beat && seg.start_beat < end_beat {
                clock.push([
                    seg.start_sec - origin,
                    seg.start_beat - clip.start_beat,
                    seg.bpm / 60.,
                ]);
            }
        }
        let curves = symbolic
            .vocal
            .iter()
            .flat_map(|v| &v.curves)
            .filter_map(|(kind, points)| {
                if points.is_empty() {
                    return None;
                }
                let start = start_beat - clip.start_beat;
                let end = end_beat - clip.start_beat;
                let left = points.partition_point(|p| p.beat < start).saturating_sub(1);
                let right = (points.partition_point(|p| p.beat <= end) + 1).min(points.len());
                let mut knots = points[left..right].to_vec();
                for seg in &tempo.segments {
                    let b = seg.start_beat - clip.start_beat;
                    let i = knots.partition_point(|p| p.beat < b);
                    if i > 0 && i < knots.len() && knots[i].beat > b {
                        let (a, z) = (knots[i - 1], knots[i]);
                        knots.insert(
                            i,
                            humhum_schema::vocal::VocalPoint {
                                beat: b,
                                value: a.value
                                    + (z.value - a.value)
                                        * ((b - a.beat) / (z.beat - a.beat)) as f32,
                            },
                        );
                    }
                }
                Some((
                    *kind,
                    knots
                        .iter()
                        .map(|p| VocalTimedPoint {
                            seconds: tempo.beat_to_seconds(clip.start_beat + p.beat) - origin,
                            value: p.value,
                        })
                        .collect(),
                ))
            })
            .collect();
        phrases.push(Phrase {
            start_seconds: origin,
            start_beat,
            end_beat,
            request: VocalSynthesisRequest {
                tuning: local,
                clock,
                protocol_version: VOCAL_PROTOCOL_VERSION,
                voice: voice.clone(),
                leading_space_seconds: (origin - previous_end).max(0.0),
                notes: timed,
                syllables,
                curves,
            },
        });
        previous_end = tempo.beat_to_seconds(end_beat);
    }
    Ok(phrases)
}
