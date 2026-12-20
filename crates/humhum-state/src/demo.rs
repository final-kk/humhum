use humhum_schema::{
    Articulation, BeatRange, ChordEvent, ChordEventId, ChordQuality, Clip, ClipContent, ClipId,
    CompressorParams, ConstraintId, CrossTrackConstraint, DspKind, DspNodeId, DspSlot, EqBand,
    EqFilterType, EqParams, ExpressionKind, ExpressionLane, ExpressionPoint, GlobalContext,
    KeySignature, MasterBus, MixerChannel, NativeSynthConfig, NativeSynthPreset, NoteId,
    OutputTarget, ProjectState, ScaleMode, SectionId, SectionMarker, SemanticNote, SoundSource,
    SymbolicClip, TempoPoint, TimeSignaturePoint, Track, TrackId, TrackKind,
};
use uuid::Uuid;

fn make_note(
    pitch: u8,
    start_beat: f64,
    duration_beats: f64,
    velocity: f32,
    articulation: Articulation,
) -> SemanticNote {
    SemanticNote {
        channel: 1,
        id: NoteId::new(),
        pitch,
        start_beat,
        duration_beats,
        velocity,
        articulation,
        humanize_offset_ms: 0.0,
        performance: None,
    }
}

/// Builds an out-of-the-box 4-track, 16-beat (4 bars @ 112 BPM) demo arrangement
/// ready for immediate real-time playback, offline bounce, and AI editing.
#[must_use]
pub fn create_demo_project() -> ProjectState {
    let keys_id = TrackId::new();
    let pad_id = TrackId::new();
    let bass_id = TrackId::new();
    let drums_id = TrackId::new();

    let chord_track = vec![
        ChordEvent {
            id: ChordEventId::new(),
            start_beat: 0.0,
            duration_beats: 4.0,
            root_pitch_class: 0, // C
            quality: ChordQuality::Maj7,
            bass_pitch_class: None,
            label: "Cmaj7".to_string(),
        },
        ChordEvent {
            id: ChordEventId::new(),
            start_beat: 4.0,
            duration_beats: 4.0,
            root_pitch_class: 9, // A
            quality: ChordQuality::Min7,
            bass_pitch_class: None,
            label: "Am7".to_string(),
        },
        ChordEvent {
            id: ChordEventId::new(),
            start_beat: 8.0,
            duration_beats: 4.0,
            root_pitch_class: 5, // F
            quality: ChordQuality::Maj7,
            bass_pitch_class: None,
            label: "Fmaj7".to_string(),
        },
        ChordEvent {
            id: ChordEventId::new(),
            start_beat: 12.0,
            duration_beats: 4.0,
            root_pitch_class: 7, // G
            quality: ChordQuality::Dom7,
            bass_pitch_class: None,
            label: "G7".to_string(),
        },
    ];

    let sections = vec![SectionMarker {
        id: SectionId::new(),
        name: "Intro / Groove A".to_string(),
        start_beat: 0.0,
        duration_beats: 16.0,
        color: "#06b6d4".to_string(),
    }];

    // Track 1: Electric Piano (chords + articulated melody)
    let mut keys_notes = Vec::new();
    let chord_voicings: [(f64, [u8; 4]); 4] = [
        (0.0, [60, 64, 67, 71]),  // Cmaj7
        (4.0, [57, 60, 64, 67]),  // Am7
        (8.0, [53, 57, 60, 64]),  // Fmaj7
        (12.0, [55, 59, 62, 65]), // G7
    ];
    for (bar_beat, pitches) in chord_voicings {
        for &p in &pitches {
            keys_notes.push(make_note(p, bar_beat, 1.75, 0.72, Articulation::Normal));
            keys_notes.push(make_note(p, bar_beat + 2.0, 0.75, 0.62, Articulation::Staccato));
        }
    }
    // Melodic top line with expressive articulations
    let melody = [
        (76, 0.5, 1.0, 0.85, Articulation::Legato),
        (79, 1.5, 1.0, 0.88, Articulation::Legato),
        (83, 2.5, 1.25, 0.90, Articulation::Accent),
        (79, 4.5, 1.0, 0.80, Articulation::Legato),
        (76, 5.5, 0.75, 0.78, Articulation::Normal),
        (74, 6.5, 1.25, 0.82, Articulation::Legato),
        (72, 8.5, 1.5, 0.86, Articulation::Legato),
        (76, 10.5, 1.0, 0.82, Articulation::Staccato),
        (74, 12.5, 1.5, 0.88, Articulation::Legato),
        (71, 14.5, 1.25, 0.80, Articulation::Normal),
    ];
    for (p, sb, dur, vel, art) in melody {
        keys_notes.push(make_note(p, sb, dur, vel, art));
    }

    let keys_track = Track {
        id: keys_id,
        input: None,
        name: "Electric Keys".to_string(),
        color: "#10b981".to_string(),
        color_mode: None,
        kind: TrackKind::Instrument,
        source: SoundSource::NativeSynth(NativeSynthConfig::from_preset(
            NativeSynthPreset::ElectricPiano,
        )),
        profile_id: Some("native_keys".to_string()),
        mixer: MixerChannel {
            volume_db: -4.5,
            pan: -0.15,
            mute: false,
            solo: false,
            output_target: OutputTarget::Master,
        },
        sends: Vec::new(),
        dsp_chain: vec![DspSlot {
            id: DspNodeId::new(),
            enabled: true,
            kind: DspKind::ParametricEq(EqParams {
                bands: [
                    EqBand {
                        enabled: true,
                        filter_type: EqFilterType::HighPass,
                        freq_hz: 90.0,
                        gain_db: 0.0,
                        q: 0.707,
                    },
                    EqBand {
                        enabled: true,
                        filter_type: EqFilterType::Bell,
                        freq_hz: 380.0,
                        gain_db: -1.5,
                        q: 1.2,
                    },
                    EqBand {
                        enabled: true,
                        filter_type: EqFilterType::Bell,
                        freq_hz: 2800.0,
                        gain_db: 2.0,
                        q: 1.0,
                    },
                    EqBand {
                        enabled: true,
                        filter_type: EqFilterType::HighShelf,
                        freq_hz: 8000.0,
                        gain_db: 1.5,
                        q: 0.707,
                    },
                ],
            }),
        }],
        clips: vec![Clip {
            id: ClipId::new(),
            name: "EP Progression & Lead".to_string(),
            start_beat: 0.0,
            duration_beats: 16.0,
            muted: false,
            content: ClipContent::Symbolic(SymbolicClip {
                drummer: None,
                midi_events: Vec::new(),
                vocal: None,
                notes: keys_notes,
                expression_lanes: vec![ExpressionLane {
                    kind: ExpressionKind::Dynamics,
                    points: vec![
                        ExpressionPoint { beat: 0.0, value: 0.72 },
                        ExpressionPoint { beat: 8.0, value: 0.88 },
                        ExpressionPoint { beat: 15.5, value: 0.76 },
                    ],
                }],
            }),
        }],
    };

    // Track 2: Warm Pad
    let mut pad_notes = Vec::new();
    for (bar_beat, pitches) in [
        (0.0, [60, 67, 71]),
        (4.0, [57, 64, 67]),
        (8.0, [53, 60, 64]),
        (12.0, [55, 62, 65]),
    ] {
        for p in pitches {
            pad_notes.push(make_note(p, bar_beat, 3.85, 0.55, Articulation::Legato));
        }
    }

    let pad_track = Track {
        id: pad_id,
        input: None,
        name: "Warm Pad".to_string(),
        color: "#6366f1".to_string(),
        color_mode: None,
        kind: TrackKind::Instrument,
        source: SoundSource::NativeSynth(NativeSynthConfig::from_preset(
            NativeSynthPreset::WarmPad,
        )),
        profile_id: Some("native_strings_demo".to_string()),
        mixer: MixerChannel {
            volume_db: -9.0,
            pan: 0.18,
            mute: false,
            solo: false,
            output_target: OutputTarget::Master,
        },
        sends: Vec::new(),
        dsp_chain: vec![DspSlot {
            id: DspNodeId::new(),
            enabled: true,
            kind: DspKind::ParametricEq(EqParams {
                bands: [
                    EqBand {
                        enabled: true,
                        filter_type: EqFilterType::HighPass,
                        freq_hz: 160.0,
                        gain_db: 0.0,
                        q: 0.707,
                    },
                    EqBand {
                        enabled: true,
                        filter_type: EqFilterType::Bell,
                        freq_hz: 520.0,
                        gain_db: -2.0,
                        q: 1.0,
                    },
                    EqBand {
                        enabled: true,
                        filter_type: EqFilterType::Bell,
                        freq_hz: 3200.0,
                        gain_db: -1.5,
                        q: 1.1,
                    },
                    EqBand {
                        enabled: true,
                        filter_type: EqFilterType::LowPass,
                        freq_hz: 9500.0,
                        gain_db: 0.0,
                        q: 0.707,
                    },
                ],
            }),
        }],
        clips: vec![Clip {
            id: ClipId::new(),
            name: "Harmony Swells".to_string(),
            start_beat: 0.0,
            duration_beats: 16.0,
            muted: false,
            content: ClipContent::Symbolic(SymbolicClip {
                drummer: None,
                midi_events: Vec::new(),
                vocal: None,
                notes: pad_notes,
                expression_lanes: Vec::new(),
            }),
        }],
    };

    // Track 3: Pluck Bass (driven by BassFollowChordRoot constraint)
    let mut bass_notes = Vec::new();
    for bar in 0..4 {
        let base = f64::from(bar) * 4.0;
        let root_placeholder = match bar {
            0 => 36,
            1 => 33,
            2 => 29,
            _ => 31,
        };
        bass_notes.push(make_note(
            root_placeholder,
            base,
            1.25,
            0.88,
            Articulation::Normal,
        ));
        bass_notes.push(make_note(
            root_placeholder,
            base + 1.5,
            0.75,
            0.76,
            Articulation::Staccato,
        ));
        bass_notes.push(make_note(
            root_placeholder + 12,
            base + 2.5,
            0.75,
            0.80,
            Articulation::Accent,
        ));
        bass_notes.push(make_note(
            root_placeholder,
            base + 3.5,
            0.45,
            0.70,
            Articulation::Pizzicato,
        ));
    }

    let bass_track = Track {
        id: bass_id,
        input: None,
        name: "Pluck Bass".to_string(),
        color: "#f59e0b".to_string(),
        color_mode: None,
        kind: TrackKind::Instrument,
        source: SoundSource::NativeSynth(NativeSynthConfig::from_preset(
            NativeSynthPreset::PluckBass,
        )),
        profile_id: Some("native_keys".to_string()),
        mixer: MixerChannel {
            volume_db: -3.5,
            pan: 0.0,
            mute: false,
            solo: false,
            output_target: OutputTarget::Master,
        },
        sends: Vec::new(),
        dsp_chain: vec![DspSlot {
            id: DspNodeId::new(),
            enabled: true,
            kind: DspKind::Compressor(CompressorParams {
                threshold_db: -16.0,
                ratio: 4.0,
                attack_ms: 8.0,
                release_ms: 110.0,
                knee_db: 3.0,
                makeup_db: 2.0,
            }),
        }],
        clips: vec![Clip {
            id: ClipId::new(),
            name: "Bass Groove".to_string(),
            start_beat: 0.0,
            duration_beats: 16.0,
            muted: false,
            content: ClipContent::Symbolic(SymbolicClip {
                drummer: None,
                midi_events: Vec::new(),
                vocal: None,
                notes: bass_notes,
                expression_lanes: Vec::new(),
            }),
        }],
    };

    // Track 4: Drum Kit
    let mut drum_notes = Vec::new();
    for bar in 0..4 {
        let base = f64::from(bar) * 4.0;
        // Kick on 1, 2.5, 3
        for offset in [0.0, 1.5, 2.0] {
            drum_notes.push(make_note(36, base + offset, 0.25, 0.92, Articulation::Normal));
        }
        // Snare on 2 and 4
        for offset in [1.0, 3.0] {
            drum_notes.push(make_note(38, base + offset, 0.25, 0.84, Articulation::Accent));
        }
        // 8th-note closed hats + open hat accent on 3.5
        for step in 0..8 {
            let offset = f64::from(step) * 0.5;
            let (pitch, vel) = if step == 7 {
                (46, 0.65)
            } else {
                (42, if step % 2 == 0 { 0.62 } else { 0.42 })
            };
            drum_notes.push(make_note(pitch, base + offset, 0.2, vel, Articulation::Staccato));
        }
    }

    let drums_track = Track {
        id: drums_id,
        input: None,
        name: "Drums".to_string(),
        color: "#ec4899".to_string(),
        color_mode: None,
        kind: TrackKind::Instrument,
        source: SoundSource::NativeSynth(NativeSynthConfig::from_preset(
            NativeSynthPreset::DrumKit,
        )),
        profile_id: None,
        mixer: MixerChannel {
            volume_db: -4.0,
            pan: 0.0,
            mute: false,
            solo: false,
            output_target: OutputTarget::Master,
        },
        sends: Vec::new(),
        dsp_chain: Vec::new(),
        clips: vec![Clip {
            id: ClipId::new(),
            name: "Beat 1".to_string(),
            start_beat: 0.0,
            duration_beats: 16.0,
            muted: false,
            content: ClipContent::Symbolic(SymbolicClip {
                drummer: None,
                midi_events: Vec::new(),
                vocal: None,
                notes: drum_notes,
                expression_lanes: Vec::new(),
            }),
        }],
    };

    ProjectState {
        take_groups: Vec::new(),
        frozen_outputs: Vec::new(),
        schema_version: humhum_schema::CURRENT_SCHEMA_VERSION,
        id: Uuid::new_v4(),
        name: "humhum Demo — Cmaj7 Groove".to_string(),
        global: GlobalContext {
            composition: None,
            imported_midi_tempo: Vec::new(),
            sample_rate: 48_000,
            tempo_map: vec![TempoPoint {
                beat: 0.0,
                bpm: 112.0,
            }],
            time_signatures: vec![TimeSignaturePoint {
                beat: 0.0,
                numerator: 4,
                denominator: 4,
            }],
            key_signature: KeySignature {
                root_pitch_class: 0,
                mode: ScaleMode::Major,
            },
            sections,
            chord_track,
            loop_region: Some(BeatRange {
                start_beat: 0.0,
                end_beat: 16.0,
            }),
            project_end_beat: None,
        },
        master: MasterBus::default(),
        tracks: vec![keys_track, pad_track, bass_track, drums_track],
        automation: vec![],
        audio_routes: vec![],
        constraints: vec![CrossTrackConstraint::BassFollowChordRoot {
            id: ConstraintId::new(),
            track_id: bass_id,
            octave: 2,
            rhythm_step_beats: 0.5,
        }],
    }
}
