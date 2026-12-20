use humhum_api::HumhumClient;
use humhum_schema::{SoundSource, vocal::*};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

fn split(score: &SubmitVocalScore) -> Vec<VocalSyllableInput> {
    match &score.lyrics {
        VocalLyricsInput::Text { text } => text
            .chars()
            .filter(|c| !c.is_whitespace() && !"，。、；？！：,.!?;:".contains(*c))
            .enumerate()
            .map(|(i, c)| VocalSyllableInput {
                note_keys: score
                    .notes
                    .get(i)
                    .map(|n| vec![n.note_key.clone()])
                    .unwrap_or_default(),
                text: c.to_string(),
                language: None,
                pronunciation: None,
                phonemes: vec![],
                pronunciation_locked: false,
            })
            .collect(),
        VocalLyricsInput::Syllables { syllables } => syllables.clone(),
    }
}
fn preflight(notes: &[VocalNoteInput], words: &[VocalSyllableInput], duration: f64) -> Vec<Value> {
    let mut errors = vec![];
    let mut cursor = 0;
    let mut end = 0.;
    let mut seen = HashSet::new();
    for (i, w) in words.iter().enumerate() {
        if w.note_keys.is_empty() {
            errors.push(json!({"word":i+1,"text":w.text,"reason":"missing onset"}));
        }
        for (j, k) in w.note_keys.iter().enumerate() {
            let Some(n) = notes.get(cursor) else {
                errors.push(json!({"word":i+1,"note":k,"reason":"missing note"}));
                continue;
            };
            let reason = if &n.note_key != k || !seen.insert(k) {
                Some("non-unique or out-of-order binding")
            } else if n.start_beat < end - 1e-8 {
                Some("overlapping notes")
            } else if j > 0 && (n.start_beat - end).abs() > 1e-8 {
                Some("melisma notes must touch")
            } else if n.duration_beats <= 0. || n.start_beat + n.duration_beats > duration + 1e-8 {
                Some("note outside clip")
            } else {
                None
            };
            if let Some(r) = reason {
                errors.push(json!({"word":i+1,"text":w.text,"note":k,"start":n.start_beat,"previous_end":end,"reason":r}));
            }
            end = n.start_beat + n.duration_beats;
            cursor += 1;
        }
    }
    if cursor != notes.len() || cursor == 0 {
        errors.push(
            json!({"reason":"unbound notes or empty line","notes":notes.len(),"bound":cursor}),
        );
    }
    errors
}

pub(super) async fn compile(
    client: &mut HumhumClient,
    mut input: CompileVocalPhrase,
) -> Result<Value, String> {
    let score = &mut input.score;
    let snapshot = client
        .get_project_state()
        .await
        .map_err(|e| e.to_string())?;
    let state = &snapshot.state;
    let tempo =
        humhum_compiler::CompiledTempoMap::build(state.global.sample_rate, &state.global.tempo_map)
            .map_err(|e| e.to_string())?;
    let (voice, origin, duration) = match &score.destination {
        VocalDestination::NewTrack {
            voice,
            start_beat,
            duration_beats,
            ..
        } => (voice.clone(), *start_beat, *duration_beats),
        d => {
            let (track, clip) = d.ids();
            let t = state
                .tracks
                .iter()
                .find(|t| t.id == track)
                .ok_or("missing singer track")?;
            let SoundSource::Vocal(v) = &t.source else {
                return Err("not a singer track".into());
            };
            if let VocalDestination::NewClip {
                start_beat,
                duration_beats,
                ..
            } = d
            {
                (v.clone(), *start_beat, *duration_beats)
            } else {
                let c = t
                    .clips
                    .iter()
                    .find(|c| c.id == clip)
                    .ok_or("missing singer clip")?;
                (v.clone(), c.start_beat, c.duration_beats)
            }
        }
    };
    let mut words = split(score);
    let mut issues = preflight(&score.notes, &words, duration);
    if !issues.is_empty() {
        return Ok(json!({"error":"Vocal phrase has invalid note bindings","issues":issues}));
    }
    let mut controls = HashMap::new();
    for c in input.controls {
        if controls.insert(c.note_key.clone(), c).is_some() {
            return Err("duplicate word control".into());
        }
    }
    let mut units = vec![];
    let mut keys = vec![];
    let mut found = HashMap::new();
    let mut seen = HashSet::new();
    {
        let cache = client
            .pronunciation_cache
            .lock()
            .map_err(|e| e.to_string())?;
        for w in &words {
            let unit = VocalPronunciationInput {
                text: w.text.clone(),
                language: w.language.clone(),
                pronunciation: w.pronunciation.clone(),
                phonemes: w.phonemes.iter().map(|p| p.symbol.clone()).collect(),
            };
            let key = json!([
                snapshot.project_version.as_ref().map(|v| &v.session_id),
                voice,
                unit
            ])
            .to_string();
            keys.push(key.clone());
            if !seen.insert(key.clone()) {
                continue;
            }
            if let Some(check) = cache.get(&key) {
                found.insert(key, check.clone());
            } else {
                units.push((key, unit))
            }
        }
    }
    for batch in units.chunks(64) {
        let (v, _) = client
            .vocal_operation(&VocalAction::CheckPronunciation {
                args: VocalPronunciationArgs {
                    voice: voice.clone(),
                    units: batch.iter().map(|(_, v)| v.clone()).collect(),
                },
            })
            .await
            .map_err(|e| e.to_string())?;
        let checks: Vec<VocalPronunciationCheck> =
            serde_json::from_value(v["units"].clone()).map_err(|e| e.to_string())?;
        if checks.len() != batch.len() {
            return Err("incomplete pronunciation response".into());
        }
        let mut cache = client
            .pronunciation_cache
            .lock()
            .map_err(|e| e.to_string())?;
        if cache.len() > 8192 {
            cache.clear()
        }
        for ((k, _), check) in batch.iter().zip(checks) {
            if check.error.is_none() {
                cache.insert(k.clone(), check.clone());
            }
            found.insert(k.clone(), check);
        }
    }
    let ms = |beat| tempo.beat_to_seconds(origin + beat) * 1000.;
    let mut previous = 0.;
    let mut prior_length = 0.;
    let mut cursor = 0;
    let mut adjusted = vec![];
    for (i, w) in words.iter_mut().enumerate() {
        let notes = &mut score.notes[cursor..cursor + w.note_keys.len()];
        cursor += notes.len();
        let ctl = controls.remove(&w.note_keys[0]).unwrap_or_default();
        let check = &found[&keys[i]];
        let onset = ms(notes[0].start_beat);
        if let Some(factor) = ctl.emphasis {
            if !(0.0..=3.0).contains(&factor) {
                return Err("emphasis requires 0..3".into());
            }
            for n in notes.iter_mut() {
                n.velocity = (n.velocity * factor).clamp(0., 1.);
            }
        }
        let last = &mut notes[notes.len() - 1];
        let mut end = ms(last.start_beat + last.duration_beats);
        if let Some(breath) = ctl.breath_ms {
            if !(0.0..=2000.).contains(&breath) || end - breath - ms(last.start_beat) < 40. {
                issues.push(
                    json!({"word":i+1,"text":w.text,"reason":"breath leaves less than 40ms"}),
                );
            } else if breath > 0. {
                let (mut lo, mut hi) = (0., last.duration_beats);
                for _ in 0..48 {
                    let mid = (lo + hi) * 0.5;
                    if ms(last.start_beat + mid) < end - breath {
                        lo = mid
                    } else {
                        hi = mid
                    }
                }
                last.duration_beats = hi;
                end = ms(last.start_beat + hi);
            }
        }
        let gap = onset - previous;
        let space = if gap > 1e-5 { gap } else { prior_length };
        let max_lead = (space * 0.4 - 12.).clamp(0., 160.);
        let duration = end - onset;
        prior_length = duration;
        previous = end;
        let problem = |reason: &str| json!({"word":i+1,"text":w.text,"note":w.note_keys[0],"start":notes[0].start_beat,"reason":reason});
        if let Some(e) = &check.error {
            issues.push(problem(e));
            continue;
        }
        let lead = ctl.consonant_ms.or(input.consonant_ms);
        if !w.phonemes.is_empty() {
            if w.phonemes
                .iter()
                .any(|p| p.start_ms.is_some_and(|t| t < -space || t >= duration))
            {
                issues.push(problem(
                    "phoneme boundary outside syllable or preceding segment",
                ));
            }
            continue;
        }
        if lead.is_none() && ctl.vowel_offset_ms.is_none() {
            continue;
        }
        let Some(vowel) = check.vowel_index else {
            issues.push(problem("no vowel alignment for unit"));
            continue;
        };
        let requested = ctl.vowel_offset_ms.unwrap_or(0.);
        if lead.is_some_and(|v| v < 0.) {
            issues.push(problem("negative consonant duration"));
            continue;
        }
        let consonant = if vowel > 0 {
            lead.unwrap_or(50.).max(16. * vowel as f64)
        } else {
            0.
        };
        let first = (requested - consonant).min(0.).max(-max_lead);
        let target = if vowel == 0 {
            first
        } else {
            requested.max(first + 16. * vowel as f64)
        };
        if target + 16. * (check.phonemes.len() - vowel) as f64 > duration * 0.55 {
            issues.push(problem("too little time for aligned vowel"));
            continue;
        }
        if (requested - target).abs() > 0.01 || (first - (requested - consonant)).abs() > 0.01 {
            adjusted.push(json!({"word":i+1,"vowel_ms":target,"start_ms":first}));
        }
        w.phonemes = check
            .phonemes
            .iter()
            .enumerate()
            .map(|(j, s)| VocalPhoneme { duration_percent:None,
                symbol: s.clone(),
                start_ms: if j == 0 {
                    Some(first)
                } else if j <= vowel {
                    Some(first + (target - first) * j as f64 / vowel as f64)
                } else {
                    None
                },
            })
            .collect();
    }
    if !controls.is_empty() {
        return Err(format!("Unknown syllable onsets {:?}", controls.keys()));
    }
    if !issues.is_empty() {
        return Ok(json!({"error":"Correct the listed syllables","issues":issues}));
    }
    score.lyrics = VocalLyricsInput::Syllables { syllables: words };
    let (check, _) = client
        .vocal_operation(&VocalAction::CheckScore {
            score: score.clone(),
            preceding: vec![],
        })
        .await
        .map_err(|e| e.to_string())?;
    if check["version"] != json!(snapshot.project_version) {
        return Err("project changed during phrase compilation".into());
    }
    let mut compiled = json!(score);
    let dest = compiled["destination"]
        .as_object_mut()
        .ok_or("missing destination")?;
    if matches!(score.destination, VocalDestination::NewTrack { .. }) {
        dest.remove("track_id");
    }
    if !matches!(score.destination, VocalDestination::ReplaceClip { .. }) {
        dest.remove("clip_id");
    }
    Ok(
        json!({"score":compiled,"adjusted":adjusted,"check":check,"dictionary_queries":units.len(),"cached_or_repeated":keys.len()-units.len()}),
    )
}
