use super::*;
use crate::model;
pub(super) const VARS: [(&str, Param, f32); 4] = [
    ("energy", Param::EnergyDb, -24.),
    ("breathiness", Param::BreathinessDb, -42.),
    ("voicing", Param::VoicingDb, -19.),
    ("tension", Param::TensionDb, 0.),
];

pub(super) fn speaker_id(p: &Path) -> String {
    p.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .trim_end_matches(".emb")
        .to_string()
}
pub(super) fn capabilities(
    bank: &Path,
    cfg: &Acoustic,
    tokens: &Tokens,
) -> Result<(Vec<Param>, VocalCapabilities)> {
    let mut params = vec![Param::PitchCents, Param::GainDb];
    let mut cap = VocalCapabilities::default();
    let path = bank_file(bank, bank, &cfg.acoustic)?;
    if fs::metadata(&path).map_err(error)?.len() == 0 {
        return Ok((Vec::new(), cap));
    }
    let a = model::inspect(&path).map_err(error)?;
    if !a.inputs.contains("f0") || !a.outputs.iter().any(|s| s == "mel") {
        return Err("missing DiffSinger acoustic f0 input or mel output".into());
    }
    cap.seeded = a.random;
    cap.breath = tokens.phones.contains_key("AP");
    cap.steps = a.inputs.contains("steps");
    cap.speedup = a.inputs.contains("speedup");
    if a.inputs.contains("depth") {
        cap.max_depth_permille =
            Some((cfg.max_depth.unwrap_or(0.6).clamp(0., 1.) * 1000.).round() as u16)
    }
    if a.inputs.contains("spk_embed") && cfg.speakers.len() > 1 {
        for p in &cfg.speakers {
            let file = bank_file(bank, bank, &p.with_extension("emb"))?;
            let size = fs::metadata(file).map_err(error)?.len();
            if size == 0 || !size.is_multiple_of(4) {
                return Err("bad speaker dimensions".into());
            }
            cap.speakers.push(speaker_id(p));
        }
        params.push(Param::SpeakerMix);
    }
    for (key, k) in [
        ("gender", Param::FormantSemitones),
        ("velocity", Param::PronunciationSpeed),
    ] {
        if a.inputs.contains(key) {
            params.push(k)
        }
    }
    for (key, k, _) in VARS {
        if a.inputs.contains(key) {
            params.push(k)
        }
    }
    for part in ["dsdur", "dspitch", "dsvariance"] {
        let sub = bank.join(part);
        if !sub.join("dsconfig.yaml").is_file() {
            continue;
        }
        let c: Predictor = yaml(&sub.join("dsconfig.yaml"))?;
        let file = match part {
            "dspitch" => c.pitch,
            "dsvariance" => c.variance,
            _ => c.dur,
        };
        let Some(file) = file else { continue };
        cap.breath &= Tokens::load(bank, &sub, &c.phonemes, None)?
            .phones
            .contains_key("AP");
        if part == "dsdur" {
            continue;
        }
        let m = model::inspect(&bank_file(bank, &sub, &file)?).map_err(error)?;
        cap.prediction_steps |= m.inputs.contains("steps");
        if part == "dspitch" {
            cap.pitch = m.outputs.iter().any(|x| x == "pitch_pred");
            cap.pitch_retake = cap.pitch && m.random && m.inputs.contains("retake");
            if cap.pitch && m.inputs.contains("expr") {
                params.push(Param::PitchExpression)
            }
        } else {
            for (name, k, _) in VARS {
                if params.contains(&k) && m.outputs.contains(&format!("{name}_pred")) {
                    cap.predicted.push(k)
                }
            }
            cap.variance_retake =
                !cap.predicted.is_empty() && m.random && m.inputs.contains("retake");
        }
    }
    Ok((params, cap))
}
pub fn compatible_vocoders(
    roots: &[PathBuf],
    bank: &Path,
    default: &Path,
) -> BTreeMap<String, PathBuf> {
    let mut out = BTreeMap::new();
    let Ok(a) = yaml::<Acoustic>(&bank.join("dsconfig.yaml")) else {
        return out;
    };
    let Ok(b) = yaml::<serde_yaml_ng::Value>(&default.join("vocoder.yaml")) else {
        return out;
    };
    for root in roots {
        let shared = root.join("vocoders");
        let mut dirs = vec![shared.clone()];
        if let Ok(list) = fs::read_dir(&shared) {
            dirs.extend(list.flatten().map(|e| e.path()))
        }
        for dir in dirs {
            let Ok(folder) = dir.canonicalize() else {
                continue;
            };
            if !folder.starts_with(root.canonicalize().unwrap_or_else(|_| root.clone()))
                || folder == default
            {
                continue;
            }
            let path = folder.join("vocoder.yaml");
            let Ok(v) = yaml::<Vocoder>(&path) else {
                continue;
            };
            let Ok(c) = yaml::<serde_yaml_ng::Value>(&path) else {
                continue;
            };
            if a.check_format(&v).is_err()
                || [
                    "sample_rate",
                    "hop_size",
                    "num_mel_bins",
                    "win_size",
                    "fft_size",
                    "mel_scale",
                    "mel_base",
                    "mel_fmin",
                    "mel_fmax",
                ]
                .iter()
                .any(|k| c[*k].is_null() || c[*k] != b[*k])
            {
                continue;
            }
            if let Some(id) = c["name"].as_str()
                && let Ok(p) = bank_file(&folder, &folder, &v.model)
                && model::inspect(&p).is_ok_and(|m| {
                    m.inputs.len() == 2
                        && m.inputs.contains("f0")
                        && m.inputs.contains("mel")
                        && m.outputs.iter().any(|x| x == "waveform")
                })
            {
                out.entry(id.into()).or_insert(folder);
            }
        }
    }
    out
}
pub(super) fn clock(q: &VocalSynthesisRequest, t: f64) -> (f64, f64) {
    let i = q.clock.partition_point(|p| p[0] <= t).saturating_sub(1);
    let [s, b, r] = q.clock.get(i).copied().unwrap_or([0., 0., 1.]);
    (b + (t - s) * r, r)
}
pub(super) fn region(
    q: &VocalSynthesisRequest,
    k: Param,
    t: f64,
) -> Option<(&VocalRegion, f32, f32)> {
    let (b, r) = clock(q, t);
    let rs = &q.tuning.regions;
    let i = rs.partition_point(|p| p.parameter < k || (p.parameter == k && p.start_beat <= b));
    let p = rs.get(i.checked_sub(1)?)?;
    if p.parameter != k {
        return None;
    }
    let x = p.sample(b)?;
    let [left, right] = p.fade_trim_beats.unwrap_or_default();
    let w = if p.fade_ms == 0 {
        1.
    } else {
        ((b - p.start_beat + left).min(p.end_beat - b + right) * 1000. / r / f64::from(p.fade_ms))
            .clamp(0., 1.) as f32
    };
    Some((p, x, w))
}
pub(super) fn value(q: &VocalSynthesisRequest, k: Param, t: f64, base: f32, delta: f32) -> f32 {
    let direct = matches!(
        k,
        Param::SpeakerMix
            | Param::PitchExpression
            | Param::PronunciationSpeed
            | Param::FormantSemitones
    );
    let original = if direct {
        curve(q, k, t, base)
    } else {
        base + delta + curve(q, k, t, 0.)
    };
    if let Some((p, x, w)) = region(q, k, t) {
        let target = if direct || p.mode == CurveMode::Absolute {
            x
        } else {
            base + delta + x
        };
        return if w == 1. {
            target
        } else {
            original + (target - original) * w
        };
    }
    original
}
pub(super) fn vibration(v: VocalVibrato, elapsed: f64, length: f64) -> f32 {
    let t = elapsed - f64::from(v.delay_ms) / 1000.;
    if t <= 0. || elapsed >= length {
        return 0.;
    }
    let env = |ms: u16, s: f64| {
        if ms == 0 {
            1.
        } else {
            (s * 1000. / f64::from(ms)).clamp(0., 1.)
        }
    };
    let wave = (std::f64::consts::TAU * t * f64::from(v.rate_hz)
        + f64::from(v.phase_deg).to_radians())
    .sin();
    (env(v.attack_ms, t)
        * env(v.release_ms, length - elapsed)
        * wave
        * (1. + wave.signum() * f64::from(v.asymmetry) / 100.)) as f32
        * v.depth_cents
}
pub(super) fn restore(output: &mut [f32], original: &[f32], mask: &[bool]) {
    for ((x, base), change) in output.iter_mut().zip(original).zip(mask) {
        if !change {
            *x = *base
        }
    }
}
pub(super) struct Frames<'a> {
    pub q: &'a VocalSynthesisRequest,
    pub rate: f64,
    pub padding: usize,
    pub n: usize,
}
impl Frames<'_> {
    pub fn time(&self, i: usize) -> f64 {
        (i as f64 - self.padding as f64) / self.rate
    }
    pub fn lane(&self, k: Param, base: f32) -> Vec<f32> {
        (0..self.n)
            .map(|i| value(self.q, k, self.time(i), base, 0.))
            .collect()
    }
    pub fn mask(&self, id: NoteId, end: NoteId) -> Result<Vec<bool>> {
        let get = |id| {
            self.q
                .notes
                .iter()
                .find(|n| n.id == id)
                .ok_or("retake note missing")
        };
        let a = get(id)?.start_seconds;
        let z = get(end)?;
        Ok((0..self.n)
            .map(|i| (a..z.start_seconds + z.duration_seconds).contains(&self.time(i)))
            .collect())
    }
    pub fn note(&self, i: usize) -> &humhum_schema::vocal::VocalTimedNote {
        let n = &self.q.notes;
        &n[n.partition_point(|p| p.start_seconds <= self.time(i))
            .saturating_sub(1)]
    }
    pub fn vibrato(&self, i: usize) -> f32 {
        let note = self.note(i);
        note.vibrato.map_or(0., |v| {
            vibration(v, self.time(i) - note.start_seconds, note.duration_seconds)
        })
    }
}
pub(super) fn validate_capabilities(
    params: &[Param],
    c: &VocalCapabilities,
    q: &VocalSynthesisRequest,
) -> Result<()> {
    let t = &q.tuning;
    let s = &t.setup;
    if s.prediction_steps.is_some() && !c.prediction_steps
        || s.steps.is_some() && !c.steps
        || s.speedup.is_some() && !c.speedup
        || s.depth_permille
            .is_some_and(|d| c.max_depth_permille.is_none_or(|m| d > m))
        || s.seed != 0 && !c.seeded
        || !c.breath && !t.breaths.is_empty()
        || s.score_pitch && !c.pitch
        || s.manual_variance && c.predicted.is_empty()
        || s.speaker_weights.keys().any(|id| !c.speakers.contains(id))
        || [&s.speaker, &s.blend]
            .into_iter()
            .flatten()
            .any(|id| !c.speakers.contains(id))
        || s.intensity_percent > 0
            && !params
                .iter()
                .any(|k| matches!(k, Param::EnergyDb | Param::TensionDb | Param::BreathinessDb))
        || t.regions.iter().any(|r| !params.contains(&r.parameter))
        || t.takes.values().any(|take| {
            take.scope != TakeScope::Variance && !c.pitch_retake
                || take.scope != TakeScope::Pitch && !c.variance_retake
        })
    {
        return Err("selected singer does not support the requested tuning or retake".into());
    }
    Ok(())
}

pub(super) fn english_ending(ending: &str, last: &str) -> &'static [&'static str] {
    let unvoiced = matches!(last, "p" | "f" | "k" | "th" | "s" | "sh" | "ch" | "t");
    match ending {
        "ing" => &["ih", "ng"],
        "ed" if matches!(last, "d" | "t") => &["ih", "d"],
        "ed" if unvoiced => &["t"],
        "ed" => &["d"],
        _ if matches!(last, "s" | "z" | "sh" | "zh" | "ch" | "jh") => &["ih", "z"],
        _ if unvoiced => &["s"],
        _ => &["z"],
    }
}
pub(super) fn contextual_reading<'a>(
    q: &VocalSynthesisRequest,
    s: &'a VocalSyllable,
) -> Option<&'a str> {
    if s.pronunciation.is_some()
        || s.pronunciation_locked
        || !s.phonemes.is_empty()
        || s.language.as_ref().unwrap_or(&q.voice.language) != "zh"
    {
        return s.pronunciation.as_deref();
    }
    if !matches!(
        s.text.as_str(),
        "行" | "重" | "乐" | "长" | "还" | "觉" | "得" | "着"
    ) {
        return None;
    }
    let pos = q
        .notes
        .iter()
        .position(|n| s.note_ids.first() == Some(&n.id))?;
    let neighbor = |index: usize| {
        q.notes
            .get(index)
            .and_then(|n| q.syllables.iter().find(|x| x.note_ids.contains(&n.id)))
            .map(|s| s.text.as_str())
            .unwrap_or("")
    };
    match (
        neighbor(pos.wrapping_sub(1)),
        s.text.as_str(),
        neighbor(pos + s.note_ids.len()),
    ) {
        ("银" | "一" | "同", "行", _) | (_, "行", "业" | "列") => Some("hang"),
        (_, "重", "新" | "复" | "来" | "逢" | "叠" | "庆") => Some("chong"),
        ("音" | "声" | "奏", "乐", _) | (_, "乐", "队" | "器" | "谱") => Some("yue"),
        ("成" | "生", "长", _) | (_, "长", "大") => Some("zhang"),
        (_, "还", "给" | "原" | "钱") => Some("huan"),
        ("睡", "觉", _) => Some("jiao"),
        (_, "得", "去" | "要") => Some("dei"),
        (_, "着", "火" | "急") => Some("zhao"),
        _ => None,
    }
}
