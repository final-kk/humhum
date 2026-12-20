use crate::error::StateError;
use humhum_schema::{
    ClipId, NoteId, SemanticNote, SymbolicClip,
    vocal::{
        CurveMode, SubmitVocalScore, VocalEdit, VocalLyricsInput, VocalParameter, VocalPoint,
        VocalRegion, VocalScore, VocalSyllable, vocal_note_id,
    },
};
use std::collections::{HashMap, HashSet};

pub(crate) fn build_score(
    input: SubmitVocalScore,
    clip: ClipId,
) -> Result<SymbolicClip, StateError> {
    if input.notes.is_empty() || input.notes.len() > 4096 {
        return Err(invalid("a vocal submission requires 1–4096 notes"));
    }
    let mut keys = HashMap::new();
    let mut notes = Vec::with_capacity(input.notes.len());
    let mut vocal = VocalScore {
        curves: input.curves,
        ..Default::default()
    };
    for note in input.notes {
        let id = vocal_note_id(clip, &note.note_key);
        if note.note_key.trim().is_empty() || keys.insert(note.note_key, id).is_some() {
            return Err(invalid("vocal note keys must be nonempty and unique"));
        }
        if let Some(vibrato) = note.vibrato {
            vocal.vibrato.insert(id, vibrato);
        }
        notes.push(SemanticNote {
            channel: 1,
            id,
            pitch: note.pitch,
            start_beat: note.start_beat,
            duration_beats: note.duration_beats,
            velocity: note.velocity,
            articulation: Default::default(),
            humanize_offset_ms: 0.0,
            performance: None,
        });
    }
    notes.sort_by(|a, b| a.start_beat.total_cmp(&b.start_beat).then(a.id.cmp(&b.id)));
    vocal.syllables = match input.lyrics {
        VocalLyricsInput::Text { text } => {
            let units: Vec<_> = text.chars().filter(|c| c.is_alphanumeric()).collect();
            if units.len() != notes.len() {
                return Err(StateError::Validation(format!(
                    "{} lyric units for {} vocal notes; use explicit syllables for melisma",
                    units.len(),
                    notes.len()
                )));
            }
            units
                .into_iter()
                .zip(&notes)
                .map(|(text, note)| VocalSyllable {
                    text: text.to_string(),
                    note_ids: vec![note.id],
                    language: None,
                    pronunciation: None,
                    phonemes: Vec::new(),
                    pronunciation_locked: false,
                })
                .collect()
        }
        VocalLyricsInput::Syllables { syllables } => syllables
            .into_iter()
            .map(|s| {
                let note_ids = s
                    .note_keys
                    .into_iter()
                    .map(|key| {
                        keys.get(&key).copied().ok_or_else(|| {
                            StateError::Validation(format!("unknown vocal note key '{key}'"))
                        })
                    })
                    .collect::<Result<_, _>>()?;
                Ok(VocalSyllable {
                    note_ids,
                    text: s.text,
                    language: s.language,
                    pronunciation: s.pronunciation,
                    phonemes: s.phonemes,
                    pronunciation_locked: s.pronunciation_locked,
                })
            })
            .collect::<Result<_, StateError>>()?,
    };
    Ok(SymbolicClip {
        drummer: None,
        midi_events: Vec::new(),
        notes,
        expression_lanes: Vec::new(),
        vocal: Some(vocal),
    })
}

pub(crate) fn apply_edits(score: &mut VocalScore, edits: Vec<VocalEdit>) {
    use humhum_schema::vocal::*;
    for edit in edits {
        match edit {
            VocalEdit::SetSetup { setup } => score.tuning.setup = setup,
            VocalEdit::SetBreath {
                note_id,
                duration_ms,
            } => {
                if duration_ms == 0 {
                    score.tuning.breaths.remove(&note_id);
                } else {
                    score.tuning.breaths.insert(note_id, duration_ms);
                }
            }
            VocalEdit::SetTake { note_id, take } => {
                if let Some(take) = take {
                    score.tuning.takes.insert(note_id, take);
                } else {
                    score.tuning.takes.remove(&note_id);
                }
            }
            VocalEdit::Paint { region } => {
                let mut out = Vec::new();
                for r in score.tuning.regions.drain(..) {
                    if r.parameter != region.parameter
                        || r.end_beat <= region.start_beat
                        || r.start_beat >= region.end_beat
                    {
                        out.push(r);
                        continue;
                    }
                    if r.start_beat < region.start_beat {
                        out.push(slice(&r, r.start_beat, region.start_beat, 0.));
                    }
                    if r.end_beat > region.end_beat {
                        out.push(slice(&r, region.end_beat, r.end_beat, 0.));
                    }
                }
                if region.mode != CurveMode::Auto {
                    out.push(region);
                }
                out.sort_by(|a, b| {
                    a.parameter
                        .cmp(&b.parameter)
                        .then(a.start_beat.total_cmp(&b.start_beat))
                });
                score.tuning.regions = out;
            }
            VocalEdit::SetSyllable { mut syllable } => {
                if let Some(old) = score
                    .syllables
                    .iter_mut()
                    .find(|x| x.note_ids.first() == syllable.note_ids.first())
                {
                    if old.pronunciation_locked
                        && syllable.pronunciation_locked
                        && syllable.pronunciation.is_none()
                        && syllable.phonemes.is_empty()
                    {
                        syllable.pronunciation.clone_from(&old.pronunciation);
                        syllable.phonemes.clone_from(&old.phonemes);
                    }
                    *old = syllable;
                } else {
                    score.syllables.push(syllable);
                }
            }
            VocalEdit::DeleteSyllable { first_note_id } => {
                score
                    .syllables
                    .retain(|x| x.note_ids.first() != Some(&first_note_id));
            }
            VocalEdit::SetCurve {
                parameter,
                mut points,
            } => {
                points.sort_by(|a, b| a.beat.total_cmp(&b.beat));
                if points.is_empty() {
                    score.curves.remove(&parameter);
                } else {
                    score.curves.insert(parameter, points);
                }
            }
            VocalEdit::SetVibrato { note_id, value } => {
                if let Some(value) = value {
                    score.vibrato.insert(note_id, value);
                } else {
                    score.vibrato.remove(&note_id);
                }
            }
        }
    }
}

pub(crate) fn retain_notes(score: &mut VocalScore, notes: &HashSet<NoteId>) {
    for syllable in &mut score.syllables {
        syllable.note_ids.retain(|id| notes.contains(id));
    }
    score.syllables.retain(|s| !s.note_ids.is_empty());
    score.tuning.breaths.retain(|id, _| notes.contains(id));
    score
        .tuning
        .takes
        .retain(|id, t| notes.contains(id) && notes.contains(&t.end_note_id));
    score.vibrato.retain(|id, _| notes.contains(id));
}

pub(crate) fn validate_score(score: &VocalScore, notes: &[SemanticNote]) -> Result<(), StateError> {
    let ids: HashSet<_> = notes.iter().map(|n| n.id).collect();
    if ids.len() != notes.len() {
        return Err(invalid("vocal note IDs must be unique"));
    }
    let mut ordered: Vec<_> = notes.iter().collect();
    ordered.sort_by(|a, b| a.start_beat.total_cmp(&b.start_beat));
    if ordered
        .windows(2)
        .any(|pair| pair[0].start_beat + pair[0].duration_beats > pair[1].start_beat + 1e-7)
    {
        return Err(invalid("vocal notes must be monophonic"));
    }
    let order: HashMap<_, _> = ordered
        .iter()
        .enumerate()
        .map(|(i, note)| (note.id, i))
        .collect();
    let t = &score.tuning;
    let s = &t.setup;
    if t.regions
        .iter()
        .any(|r| r.mode == CurveMode::Auto || r.points.is_empty())
        || t.regions.windows(2).any(|w| {
            w[0].parameter > w[1].parameter
                || (w[0].parameter == w[1].parameter && w[0].end_beat > w[1].start_beat)
        })
    {
        return Err(invalid(
            "vocal regions must be ordered and disjoint per parameter",
        ));
    }
    if !s.speaker_weights.is_empty()
        && (s.speaker_weights.len() > 64
            || s.speaker_weights.values().any(|n| *n > 1000)
            || !s.speaker_weights.values().any(|n| *n > 0))
    {
        return Err(invalid(
            "speaker weights must be between 0 and 1000 with positive sum",
        ));
    }
    if s.seed >= 16_777_215
        || s.steps.is_some_and(|n| !(1..=100).contains(&n))
        || s.prediction_steps.is_some_and(|n| !(1..=100).contains(&n))
        || s.speedup.is_some_and(|n| !(1..=1000).contains(&n))
        || s.depth_permille.is_some_and(|n| n > 1000)
        || s.split_ms.is_some_and(|n| !(50..=10000).contains(&n))
        || s.padding_ms.is_some_and(|n| !(20..=2000).contains(&n))
        || s.max_preroll_ms.is_some_and(|n| n > 1000)
        || s.max_overlap_ms.is_some_and(|n| n > 1000)
        || s.intensity_percent > 100
        || [&s.speaker, &s.blend, &s.vocoder]
            .into_iter()
            .flatten()
            .any(|k| {
                k.is_empty()
                    || k.len() > 255
                    || k.contains(['/', char::from(92), ':'])
                    || matches!(k.as_str(), "." | "..")
            })
        || t.regions.iter().map(|r| r.points.len()).sum::<usize>() > 32768
        || t.regions.len() > 1024
        || t.breaths
            .iter()
            .any(|(id, n)| !ids.contains(id) || !(1..=5000).contains(n))
        || t.takes.iter().any(|(id, t)| {
            !ids.contains(id)
                || !ids.contains(&t.end_note_id)
                || order[id] > order[&t.end_note_id]
                || t.seed == 0
                || t.seed >= 16_777_215
        })
    {
        return Err(invalid("invalid vocal settings, take or breath"));
    }
    for id in t.breaths.keys() {
        let i = order[id];
        if ordered
            .get(i + 1)
            .is_none_or(|n| n.start_beat <= ordered[i].start_beat + ordered[i].duration_beats)
        {
            return Err(invalid("inhalation requires a gap after the selected note"));
        }
    }
    let mut end = None;
    for n in &ordered {
        if let Some(take) = t.takes.get(&n.id) {
            if end.is_some_and(|last| order[&n.id] <= last) {
                return Err(invalid("overlapping retakes"));
            }
            end = Some(order[&take.end_note_id]);
        }
    }
    let mut assigned = HashSet::new();
    for syllable in &score.syllables {
        if syllable.text.trim().is_empty()
            || syllable.note_ids.is_empty()
            || syllable.language.as_ref().is_some_and(|lang| {
                lang.is_empty()
                    || lang.len() > 24
                    || !lang.bytes().all(|byte| {
                        byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'
                    })
            })
            || syllable.phonemes.len() > 64
            || syllable
                .note_ids
                .iter()
                .any(|id| !ids.contains(id) || !assigned.insert(*id))
        {
            return Err(invalid(
                "each vocal syllable requires text and unique existing note IDs",
            ));
        }
        if syllable
            .note_ids
            .windows(2)
            .any(|pair| order[&pair[0]] + 1 != order[&pair[1]])
        {
            return Err(invalid("melisma notes must be adjacent and in score order"));
        }
        let mut last = f64::NEG_INFINITY;
        if syllable
            .phonemes
            .first()
            .and_then(|p| p.start_ms)
            .is_some_and(|ms| ms > 0.)
        {
            return Err(invalid(
                "the initial phone can start at or before the note onset",
            ));
        }
        for phoneme in &syllable.phonemes {
            if phoneme
                .duration_percent
                .is_some_and(|n| !(10..=500).contains(&n))
                || phoneme.symbol.trim().is_empty()
            {
                return Err(invalid(
                    "phonemes require a symbol and a duration weight of 10–500 percent",
                ));
            }
            if let Some(ms) = phoneme.start_ms {
                if !ms.is_finite() || ms <= last {
                    return Err(invalid("vocal phoneme boundaries must increase"));
                }
                last = ms;
            }
        }
    }
    for (param, points) in &score.curves {
        if points.len() > 8192
            || points.iter().any(|p| {
                !p.beat.is_finite()
                    || p.beat < 0.0
                    || !valid_value(*param, humhum_schema::vocal::CurveMode::Offset, p.value)
            })
            || points.windows(2).any(|p| p[0].beat >= p[1].beat)
        {
            return Err(invalid(
                "vocal curve points must have unique finite increasing beats",
            ));
        }
    }
    for (id, vib) in &score.vibrato {
        if !ids.contains(id)
            || vib.phase_deg.unsigned_abs() > 360
            || vib.asymmetry.unsigned_abs() > 95
            || vib.link_percent.unsigned_abs() > 100
            || !(0.1..=20.0).contains(&vib.rate_hz)
            || !(0.0..=400.0).contains(&vib.depth_cents)
            || !(0.0..=10_000.0).contains(&vib.delay_ms)
        {
            return Err(invalid("invalid vocal vibrato"));
        }
    }
    Ok(())
}

fn invalid(message: &str) -> StateError {
    StateError::Validation(message.into())
}

pub(crate) fn valid_value(k: VocalParameter, m: CurveMode, x: f32) -> bool {
    use VocalParameter::*;
    match k {
        PitchCents if m == CurveMode::Absolute => (0.0..=12700.).contains(&x),
        PitchCents => x.abs() <= 12700.,
        PitchExpression | SpeakerMix => (0.0..=1.).contains(&x),
        PronunciationSpeed => (0.1..=5.).contains(&x),
        FormantSemitones => x.abs() <= 24.,
        _ => x.abs() <= 160.,
    }
}
pub(crate) fn slice(r: &VocalRegion, start: f64, end: f64, shift: f64) -> VocalRegion {
    let mut points = Vec::new();
    if let Some(value) = r.value(start) {
        points.push(VocalPoint {
            beat: start - shift,
            value,
        });
    }
    points.extend(
        r.points
            .iter()
            .filter(|p| p.beat > start && p.beat < end)
            .map(|p| VocalPoint {
                beat: p.beat - shift,
                value: p.value,
            }),
    );
    if let Some(value) = r.value(end) {
        points.push(VocalPoint {
            beat: end - shift,
            value,
        });
    }
    let fade_trim_beats = (r.fade_ms != 0).then(|| {
        let [a, b] = r.fade_trim_beats.unwrap_or_default();
        [a + (start - r.start_beat), b + (r.end_beat - end)]
    });
    VocalRegion {
        start_beat: start - shift,
        end_beat: end - shift,
        points,
        fade_trim_beats,
        ..r.clone()
    }
}
