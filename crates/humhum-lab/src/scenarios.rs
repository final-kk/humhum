use humhum_schema::ClipContent;
use humhum_schema::{
    Articulation, ChordEvent, ChordEventId, ChordQuality, Clip, ClipId, Command as Edit,
    NativeSynthConfig, NativeSynthPreset, NoteId, ProjectState, SectionId, SectionMarker,
    SemanticNote, SoundSource, SymbolicClip, TrackId, TrackKind, composition::*,
};
use serde_json::{Value, json};

fn note(pitch: u8, start: f64, duration: f64, velocity: u8) -> SemanticNote {
    SemanticNote {
        id: NoteId::new(),
        channel: 1,
        pitch,
        start_beat: start,
        duration_beats: duration,
        velocity: f32::from(velocity) / 127.,
        articulation: Articulation::Normal,
        humanize_offset_ms: 0.,
        performance: None,
    }
}

fn add(
    commands: &mut Vec<Edit>,
    name: &str,
    preset: NativeSynthPreset,
    at: f64,
    len: f64,
    notes: Vec<SemanticNote>,
) {
    let id = TrackId::new();
    commands.push(Edit::AddTrack {
        track_id: id,
        name: name.into(),
        color: None,
        kind: TrackKind::Instrument,
        source: SoundSource::NativeSynth(NativeSynthConfig::from_preset(preset)),
        profile_id: None,
    });
    commands.push(Edit::AddClip {
        track_id: id,
        clip: Clip {
            id: ClipId::new(),
            name: name.into(),
            start_beat: at,
            duration_beats: len,
            muted: false,
            content: ClipContent::Symbolic(SymbolicClip {
                notes,
                ..Default::default()
            }),
        },
    });
}

pub fn setup_score(which: &str, model: CompositionModel, intent: IntentStrategy) -> Edit {
    let mut commands = vec![Edit::StartComposition { model, intent }];
    if matches!(which, "H11" | "H20") {
        return Edit::Batch { commands };
    }
    for (title, start, len) in [("Verse", 0., 16.), ("Chorus", 16., 16.)] {
        commands.push(Edit::UpsertSection {
            section: SectionMarker {
                id: SectionId::new(),
                name: title.into(),
                start_beat: start,
                duration_beats: len,
                color: "#215aff".into(),
            },
        });
    }
    for (i, (root, label)) in [
        (5, "F"),
        (7, "G"),
        (2, "Dm"),
        (4, "Em"),
        (0, "C"),
        (5, "F"),
        (7, "G"),
        (0, "C"),
    ]
    .into_iter()
    .enumerate()
    {
        commands.push(Edit::UpsertChord {
            chord: ChordEvent {
                id: ChordEventId::new(),
                start_beat: i as f64 * 4.,
                duration_beats: 4.,
                root_pitch_class: root,
                quality: if i == 2 || i == 3 {
                    ChordQuality::Minor
                } else {
                    ChordQuality::Major
                },
                label: label.into(),
                bass_pitch_class: None,
            },
        });
    }
    let mut bass = vec![];
    let mut keys = vec![];
    for (i, p) in [41, 43, 38, 40, 36, 41, 43, 36].into_iter().enumerate() {
        for j in 0..2 {
            let start = (i * 4 + j * 2) as f64;
            bass.push(note(p, start, 1.75, 90));
            for interval in [0, if i == 2 || i == 3 { 3 } else { 4 }, 7] {
                keys.push(note(p + 12 + interval, start, 1.5, 72));
            }
        }
    }
    if which == "H04" {
        bass[5].start_beat -= 0.04;
        bass[5].velocity = 63. / 127.;
    }
    add(
        &mut commands,
        "Keys",
        NativeSynthPreset::ElectricPiano,
        0.,
        32.,
        keys,
    );
    add(
        &mut commands,
        "Bass",
        NativeSynthPreset::PluckBass,
        0.,
        32.,
        bass,
    );
    add(
        &mut commands,
        "Fill",
        NativeSynthPreset::DrumKit,
        14.,
        2.,
        [38, 45, 47, 50]
            .into_iter()
            .enumerate()
            .map(|(i, p)| note(p, i as f64 * 0.5, 0.25, 85 + i as u8 * 7))
            .collect(),
    );
    add(
        &mut commands,
        "Hook",
        NativeSynthPreset::SoloViolin,
        16.,
        16.,
        [72, 76, 79, 77, 72, 69, 67, 72]
            .into_iter()
            .enumerate()
            .map(|(i, p)| note(p, i as f64 * 2., 1.75, 90))
            .collect(),
    );
    Edit::Batch { commands }
}

pub fn events(state: &ProjectState, track: &str) -> Vec<(f64, SemanticNote)> {
    let mut all = humhum_music::constraints::resolve_track_notes(state);
    let mut rows: Vec<_> = state
        .tracks
        .iter()
        .filter(|t| t.name == track && !t.mixer.mute)
        .flat_map(|t| all.remove(&t.id).unwrap_or_default())
        .map(|(_, n)| (n.start_beat, n))
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.pitch.cmp(&b.1.pitch)));
    rows
}

pub fn measure(which: &str, before: &ProjectState, after: &ProjectState) -> Value {
    let same = |track: &str, shift: f64| {
        let a = events(before, track);
        let b = events(after, track);
        a.len() == b.len()
            && !a.is_empty()
            && a.iter().zip(b).all(|((time, x), (at, y))| {
                let mut n = (*x).clone();
                n.start_beat = y.start_beat;
                n.id = y.id;
                n == y && (time + shift - at).abs() < 1e-6
            })
    };
    let bass = events(after, "Bass");
    let keys = events(after, "Keys");
    let alt = which == "H01b";
    let root = if alt { 9 } else { 4 };
    let pitches = if alt { [9, 1, 4] } else { [4, 8, 0] };
    let quality = if alt {
        ChordQuality::Major
    } else {
        ChordQuality::Aug
    };
    let third = after
        .global
        .chord_track
        .iter()
        .any(|ch| ch.start_beat == 8. && ch.root_pitch_class == root && ch.quality == quality);
    let matched = |rows: &[(f64, SemanticNote)]| {
        let pc: Vec<_> = rows
            .iter()
            .filter(|(t, _)| (8.0..12.0).contains(t))
            .map(|(_, n)| n.pitch % 12)
            .collect();
        !pc.is_empty() && pc.iter().all(|v| pitches.contains(v)) && pc.contains(&root)
    };
    let mut metrics = json!({"tracks":after.tracks.len(),"sections":after.global.sections.len(),
        "changed":before!=after,"occurrences":after.global.composition.as_ref().map_or(0,|x|x.phrases.len())});
    let Some(active) = after.global.composition.as_deref() else {
        return metrics;
    };
    metrics["links"] = json!(
        active
            .phrases
            .values()
            .map(|p| p.links.len())
            .sum::<usize>()
    );
    metrics["programs"] = json!(
        active
            .phrases
            .values()
            .filter(|p| p.program.is_some())
            .count()
    );
    metrics["layers"] = json!(
        active
            .phrases
            .values()
            .map(|p| p.layers.len())
            .sum::<usize>()
    );
    match which {
        "H01" | "H04" | "H09" | "H01b" => {
            for (track, rows) in [("Bass", &bass), ("Keys", &keys)] {
                let old = events(before, track);
                let preserved = |inside: bool| {
                    let within = |t: f64| (8.0..12.).contains(&t) == inside;
                    let mut x = old.iter().filter(|(t, _)| within(*t));
                    let mut y = rows.iter().filter(|(t, _)| within(*t));
                    loop {
                        match (x.next(), y.next()) {
                            (None, None) => return true,
                            (Some((t, n)), Some((at, m))) => {
                                let mut copy = n.clone();
                                copy.id = m.id;
                                if inside {
                                    copy.pitch = m.pitch
                                }
                                if (t - at).abs() > 1e-6 || copy != *m {
                                    return false;
                                }
                            }
                            _ => return false,
                        }
                    }
                };
                metrics[format!("{}_unrelated", track.to_lowercase())] = json!(preserved(false));
                metrics[format!("{}_timing_expression", track.to_lowercase())] =
                    json!(preserved(true));
            }
            metrics[if alt {
                "third_a_major"
            } else {
                "third_augmented"
            }] = json!(third);
            metrics
                .as_object_mut()
                .unwrap()
                .extend(check_onsets(which, after).as_object().unwrap().clone());
            if which == "H09" {
                metrics["manual_bass"] = json!(bass.iter().any(
                        |(t, n)| (t - 5.96).abs() < 1e-6 && (n.velocity * 127.).round() == 57.
                    ));
                metrics["handoff_tail"] = json!(
                    events(after, "Hook")
                        .last()
                        .is_some_and(|(_, n)| (n.duration_beats - 1.85).abs() < 1e-6)
                );
                metrics["handoff_keys"] = json!(
                    keys.iter()
                        .filter(|(t, _)| *t < 4.)
                        .filter(|(_, n)| (n.velocity * 127.).round() == 68.)
                        .count()
                        == 6
                );
                metrics["manual_hook"] = json!(
                    events(after, "Hook")
                        .first()
                        .is_some_and(|(_, n)| (n.velocity * 127.).round() == 68.)
                );
            }
            metrics["bass_harmony"] = json!(matched(&bass));
            metrics["keys_harmony"] = json!(
                matched(&keys)
                    && pitches.iter().all(|pc| keys
                        .iter()
                        .any(|(t, n)| (8.0..12.0).contains(t) && n.pitch % 12 == *pc))
            );
            metrics["hook_untouched"] = json!(same("Hook", 0.));
            metrics["fill_untouched"] = json!(same("Fill", 0.));
            if which == "H04" {
                let prior = &events(before, "Bass")[5].1;
                metrics["manual_preserved"] =
                    json!(bass.iter().any(|(t, n)| (*t - 9.96).abs() < 1e-6
                        && (n.velocity - prior.velocity).abs() < 0.002));
                metrics["manual_id_retained"] = json!(bass.iter().any(|(_, n)| n.id == prior.id));
            }
        }
        "H05" => {
            metrics["hook_shift"] = json!(same("Hook", 8.));
            metrics["fill_shift"] = json!(same("Fill", 8.));
            metrics["two_markers"] = json!(
                after
                    .global
                    .sections
                    .iter()
                    .any(|s| s.start_beat == 16. && s.duration_beats == 8.)
                    && after
                        .global
                        .sections
                        .iter()
                        .any(|s| s.start_beat == 0. && s.duration_beats == 16.)
            );
            metrics["transition"] = json!(
                [(16., 9, ChordQuality::Minor), (20., 7, ChordQuality::Major)]
                    .iter()
                    .all(|(at, root, q)| after
                        .global
                        .chord_track
                        .iter()
                        .any(|c| c.start_beat == *at
                            && c.root_pitch_class == *root
                            && c.quality == *q)
                        && [&keys, &bass]
                            .iter()
                            .all(|rows| rows.iter().any(|(t, _)| (*at..*at + 4.).contains(t))))
            );
        }
        "H12" | "H15" | "H06" | "H19" => {
            let before_hook = events(before, "Hook");
            let after_hook = events(after, "Hook");
            let motif = |start: usize, delta: u8, last: u8| {
                before_hook.iter().enumerate().all(|(i, (t, n))| {
                    after_hook.get(i + start).is_some_and(|(at, m)| {
                        let mut wanted = n.clone();
                        wanted.id = m.id;
                        wanted.start_beat += if start == 0 { 0. } else { 16. };
                        wanted.pitch += if i + 1 == before_hook.len() {
                            last
                        } else {
                            delta
                        };
                        wanted == *m && *at == wanted.start_beat && *t == n.start_beat
                    })
                })
            };
            metrics["hook"] = json!(if which == "H06" {
                after_hook.len() == 16 && motif(0, 0, 0) && motif(8, 0, 12)
            } else {
                after_hook.len() == 8 && motif(0, if which == "H15" { 2 } else { 0 }, 0)
            });
            for track in ["Keys", "Bass", "Fill"] {
                metrics[format!("{}_unchanged", track.to_lowercase())] = json!(same(track, 0.));
            }
            metrics["same_harmony"] = json!(after.global.chord_track == before.global.chord_track);
        }
        "H02" | "H03" | "H03a" | "H03b" => {
            metrics["chorus_moved"] = json!(
                after
                    .global
                    .sections
                    .iter()
                    .any(|s| s.name == "Chorus" && s.start_beat == 20.)
            );
            metrics["hook_moved_intact"] = json!(same("Hook", 4.));
            metrics["fill_ends_verse"] = json!(same("Fill", 0.));
            metrics["fill_introduces_chorus"] = json!(same("Fill", 4.));
            metrics["inserted_am"] = json!(
                after
                    .global
                    .chord_track
                    .iter()
                    .any(|ch| ch.start_beat == 16.
                        && ch.root_pitch_class == 9
                        && ch.quality == ChordQuality::Minor)
            );
            metrics["transition_scored"] = json!(
                [&keys, &bass]
                    .iter()
                    .all(|rows| rows.iter().any(|(t, _)| (16.0..20.0).contains(t)))
            );
        }
        _ => {
            let mut end: f64 = 0.;
            let mut count = 0;
            let mut voices = 0;
            let mut playing = humhum_music::constraints::resolve_track_notes(after);
            for t in after.tracks.iter().filter(|t| !t.mixer.mute) {
                let notes = playing.remove(&t.id).unwrap_or_default();
                voices += usize::from(!notes.is_empty());
                count += notes.len();
                for (_, n) in notes {
                    end = end.max(n.start_beat + n.duration_beats);
                }
            }
            metrics["sounding_tracks"] = json!(voices);
            metrics["notes"] = json!(count);
            metrics["last_note_end_beat"] = json!(end);
        }
    }
    metrics
}

pub fn check_onsets(which: &str, after: &ProjectState) -> Value {
    let bass = events(after, "Bass");
    let keys = events(after, "Keys");
    let (root, pitches) = if which == "H01b" {
        (9, [9, 1, 4])
    } else {
        (4, [4, 8, 0])
    };
    let mut metrics = json!({});
    metrics["bass_roots"] = json!(
        [8., if which == "H04" { 9.96 } else { 10. }]
            .iter()
            .all(|t| bass
                .iter()
                .any(|(at, n)| (at - t).abs() < 1e-6 && n.pitch % 12 == root))
    );
    metrics["keys_every_onset"] = json!([8., 10.].iter().all(|t| pitches.iter().all(|pc| {
        keys.iter()
            .any(|(at, n)| (at - t).abs() < 1e-6 && n.pitch % 12 == *pc)
    })));

    metrics
}
