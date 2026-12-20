use humhum_schema::{creation::*, *};

fn check_range(range: BeatRange) -> Result<(), String> {
    if !range.start_beat.is_finite()
        || !range.end_beat.is_finite()
        || range.start_beat < 0.
        || range.end_beat <= range.start_beat
        || range.end_beat - range.start_beat > 256.
    {
        return Err("请选择不超过 256 拍的有效范围".into());
    }
    Ok(())
}

fn append(
    notes: &mut Vec<SemanticNote>,
    range: BeatRange,
    beat: f64,
    length: f64,
    pitch: u8,
    velocity: f32,
    channel: u8,
) {
    if beat < range.start_beat || beat >= range.end_beat {
        return;
    }
    notes.push(SemanticNote {
        id: NoteId::new(),
        pitch,
        channel,
        start_beat: beat - range.start_beat,
        duration_beats: length.min(range.end_beat - beat),
        velocity: velocity.clamp(0.01, 1.),
        articulation: Articulation::Normal,
        humanize_offset_ms: 0.,
        performance: None,
    });
}

struct Pulse {
    beat: f64,
    length: f64,
    number: usize,
    pulses: usize,
    bar_end: f64,
}

// Anchor to the actual meter change, including a shortened measure before a new signature.
fn pulses(global: &GlobalContext, range: BeatRange) -> Vec<Pulse> {
    let mut pulses = vec![];
    for (i, m) in global.time_signatures.iter().enumerate() {
        let end = global
            .time_signatures
            .get(i + 1)
            .map_or(range.end_beat, |p| p.beat)
            .min(range.end_beat);
        if end <= range.start_beat || m.beat >= end {
            continue;
        }
        let bar = f64::from(m.numerator) * 4. / f64::from(m.denominator);
        let compound = m.denominator == 8 && m.numerator >= 6 && m.numerator % 3 == 0;
        let count = usize::from(m.numerator) / if compound { 3 } else { 1 };
        let unit = bar / count as f64;
        let mut start = m.beat + ((range.start_beat - m.beat).max(0.) / bar).floor() * bar;
        while start < end - 1e-9 {
            for number in 0..count {
                let beat = start + number as f64 * unit;
                if beat < end && beat + unit > range.start_beat {
                    pulses.push(Pulse {
                        beat,
                        length: unit.min(end - beat),
                        number,
                        pulses: count,
                        bar_end: (start + bar).min(end),
                    });
                }
            }
            start += bar;
        }
    }
    pulses
}

fn variation(seed: u32, beat: f64, lane: u32) -> f32 {
    let mut x = seed ^ ((beat * 960.).round() as u32).wrapping_mul(0x9e3779b9) ^ lane;
    x ^= x >> 16;
    x = x.wrapping_mul(0x45d9f3b);
    x ^= x >> 16;
    x as f32 / u32::MAX as f32
}

pub fn drum_notes(
    global: &GlobalContext,
    range: BeatRange,
    settings: DrumSettings,
) -> Result<Vec<SemanticNote>, String> {
    check_range(range)?;
    if [settings.density, settings.intensity, settings.swing]
        .iter()
        .any(|v| !(0.0..=1.0).contains(v))
    {
        return Err("鼓手参数应介于 0 与 1 之间".into());
    }
    let mut notes = vec![];
    for p in pulses(global, range) {
        let section = global
            .sections
            .iter()
            .find(|s| s.start_beat <= p.beat && p.beat < s.start_beat + s.duration_beats);
        let chorus = section
            .is_some_and(|s| s.name.contains("副歌") || s.name.to_lowercase().contains("chorus"));
        let density = (settings.density + if chorus { 0.2 } else { 0. }).min(1.);
        let strength = 0.45 + settings.intensity * 0.45 + if chorus { 0.08 } else { 0. };
        let mut hit = |pitch, delay: f64, accent: f32| {
            append(
                &mut notes,
                range,
                p.beat + delay * p.length,
                p.length * 0.18,
                pitch,
                strength * accent,
                10,
            )
        };
        if p.number % 2 == 0 {
            hit(36, 0., 1.);
        } else {
            hit(38, 0., 0.96);
        }
        let downbeat = section.is_some_and(|s| (s.start_beat - p.beat).abs() < 1e-8);
        hit(if downbeat && chorus { 49 } else { 42 }, 0., 0.72);
        if variation(settings.seed, p.beat, 42) < density {
            hit(42, 0.5 + 0.16 * f64::from(settings.swing), 0.48);
        }
        if density > 0.65 && variation(settings.seed, p.beat, 36) < density - 0.35 {
            hit(36, 0.75, 0.58);
        }
        let section_end = section.map_or(range.end_beat, |s| s.start_beat + s.duration_beats);
        if settings.fills && p.number + 1 == p.pulses && (p.bar_end - section_end).abs() < 1e-8 {
            hit(45, 0.5, 0.76);
            hit(47, 0.75, 0.88);
        }
    }
    Ok(notes)
}

fn harmony(global: &GlobalContext, beat: f64) -> (u8, u8, &'static [u8]) {
    let chord = global
        .chord_track
        .iter()
        .rev()
        .find(|c| c.start_beat <= beat && beat < c.start_beat + c.duration_beats);
    let root = chord.map_or(global.key_signature.root_pitch_class, |c| {
        c.root_pitch_class
    });
    let minor = matches!(
        global.key_signature.mode,
        ScaleMode::Minor | ScaleMode::Dorian | ScaleMode::Phrygian
    );
    let quality = chord.map_or(
        if minor {
            ChordQuality::Minor
        } else {
            ChordQuality::Major
        },
        |c| c.quality,
    );
    let intervals = humhum_music::structure::chord_intervals(quality);
    (
        root,
        chord.and_then(|c| c.bass_pitch_class).unwrap_or(root),
        intervals,
    )
}

pub fn arrange_drums(
    project: &ProjectState,
    track_id: TrackId,
    clip_id: ClipId,
    range: BeatRange,
    recipe: DrumRecipe,
) -> Result<Command, String> {
    let track = project
        .tracks
        .iter()
        .find(|t| t.id == track_id)
        .ok_or("找不到鼓轨")?;
    let clip = track
        .clips
        .iter()
        .find(|c| c.id == clip_id)
        .ok_or("找不到鼓片段")?;
    let ClipContent::Symbolic(content) = &clip.content else {
        return Err("请选择音符片段".into());
    };
    if range.start_beat < clip.start_beat
        || range.end_beat > clip.start_beat + clip.duration_beats + 1e-9
    {
        return Err("鼓手范围超出片段".into());
    }
    let from = range.start_beat - clip.start_beat;
    let end = range.end_beat - clip.start_beat;
    let ids: Vec<_> = content
        .notes
        .iter()
        .filter(|n| {
            (from..end).contains(&n.start_beat)
                && [36, 38, 42, 45, 47, 49].contains(&n.pitch)
                && !recipe.protects(n.pitch, n.start_beat)
        })
        .map(|n| n.id)
        .collect();
    let mut notes = drum_notes(&project.global, range, recipe.settings)?;
    notes.retain_mut(|n| {
        n.start_beat += from;
        !recipe.protects(n.pitch, n.start_beat)
    });
    let mut commands = vec![];
    if !ids.is_empty() {
        commands.push(Command::DeleteNotes {
            track_id,
            clip_id,
            note_ids: ids,
        });
    }
    if !notes.is_empty() {
        commands.push(Command::UpsertNotes {
            track_id,
            clip_id,
            notes,
        });
    }
    commands.push(Command::SetDrumRecipe {
        track_id,
        clip_id,
        recipe,
    });
    Ok(Command::Batch { commands })
}

pub fn arrangements(
    project: &ProjectState,
    request: &ArrangementRequest,
) -> Result<Vec<ArrangementCandidate>, String> {
    check_range(request.range)?;
    if request.parts.is_empty()
        || request
            .parts
            .iter()
            .enumerate()
            .any(|(i, p)| request.parts[..i].contains(p))
    {
        return Err("请选择互不重复的编配声部".into());
    }
    let mut options = vec![];
    for (style, name) in ["留白", "切分", "推进"].into_iter().enumerate() {
        let mut commands = vec![];
        let mut first = None;
        for part in &request.parts {
            let (preset, label) = match part {
                ArrangementPart::Piano => (NativeSynthPreset::AcousticPiano, "钢琴"),
                ArrangementPart::Bass => (NativeSynthPreset::UprightBass, "贝斯"),
                ArrangementPart::Drums => (NativeSynthPreset::DrumKit, "鼓"),
            };
            let mut notes = vec![];
            if *part == ArrangementPart::Drums {
                notes = drum_notes(
                    &project.global,
                    request.range,
                    DrumSettings {
                        seed: request.seed,
                        intensity: [0.35, 0.65, 0.95][style],
                        density: [0.15, 0.6, 0.95][style],
                        swing: [0., 0.5, 0.1][style],
                        fills: style != 0,
                    },
                )?;
            } else {
                for p in pulses(&project.global, request.range) {
                    if style == 0 && p.number != 0 {
                        continue;
                    }
                    let beat = (p.beat
                        + if style == 1 && p.number % 2 == 1 {
                            p.length * 0.5
                        } else {
                            0.
                        })
                    .max(request.range.start_beat);
                    let (root, bass, intervals) = harmony(&project.global, beat);
                    let length = if style == 0 {
                        p.bar_end - beat
                    } else {
                        p.length * 0.43
                    };
                    match part {
                        ArrangementPart::Bass => {
                            append(&mut notes, request.range, beat, length, 36 + bass, 0.78, 1)
                        }
                        ArrangementPart::Piano => {
                            for (index, tone) in intervals.iter().enumerate() {
                                let delay = if style == 2 {
                                    p.length * index as f64 / intervals.len() as f64
                                } else {
                                    0.
                                };
                                append(
                                    &mut notes,
                                    request.range,
                                    beat + delay,
                                    length,
                                    60 + root + tone,
                                    0.55 + 0.18 * variation(request.seed, beat, index as u32),
                                    1,
                                );
                            }
                        }
                        ArrangementPart::Drums => unreachable!(),
                    }
                }
            }
            let (track_id, id) = (TrackId::new(), ClipId::new());
            first.get_or_insert((track_id, id));
            commands.push(Command::AddTrack {
                track_id,
                name: label.into(),
                color: None,
                kind: TrackKind::Instrument,
                source: SoundSource::NativeSynth(NativeSynthConfig::from_preset(preset)),
                profile_id: None,
            });
            commands.push(Command::AddClip {
                track_id,
                clip: Clip {
                    id,
                    name: format!("{label} · {name}"),
                    muted: false,
                    start_beat: request.range.start_beat,
                    duration_beats: request.range.end_beat - request.range.start_beat,
                    content: ClipContent::Symbolic(SymbolicClip {
                        notes,
                        ..Default::default()
                    }),
                },
            });
        }
        let (first_track, first_clip) = first.ok_or("请选择声部")?;
        options.push(ArrangementCandidate {
            name: name.into(),
            command: Command::Batch { commands },
            first_track,
            first_clip,
        });
    }
    Ok(options)
}
