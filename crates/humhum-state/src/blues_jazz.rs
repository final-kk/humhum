use humhum_schema::{
    Articulation, BeatRange, ChordEvent, ChordEventId, ChordQuality, Clip, ClipContent, ClipId,
    CompressorParams, ConstraintId, CrossTrackConstraint, DspKind, DspNodeId, DspSlot, EqBand,
    EqFilterType, EqParams, ExpressionKind, ExpressionLane, ExpressionPoint, GlobalContext,
    KeySignature, LimiterParams, MasterBus, MixerChannel, NativeSynthConfig, NativeSynthPreset,
    NoteId, OutputTarget, ProjectState, ScaleMode, SectionId, SectionMarker, SemanticNote,
    SendRoute, SoundSource, SymbolicClip, TempoPoint, TimeSignaturePoint, Track, TrackId,
    TrackKind,
};
use uuid::Uuid;

fn n(
    pitch: u8,
    start_beat: f64,
    duration_beats: f64,
    velocity: f32,
    articulation: Articulation,
    humanize_offset_ms: f32,
) -> SemanticNote {
    SemanticNote {
        channel: 1,
        id: NoteId::new(),
        pitch: pitch.clamp(0, 127),
        start_beat,
        duration_beats: duration_beats.max(0.05),
        velocity: velocity.clamp(0.05, 1.0),
        articulation,
        humanize_offset_ms,
        performance: None,
    }
}

fn eq_slot(hp_hz: f32, lo_freq: f32, lo_gain: f32, hi_freq: f32, hi_gain: f32) -> DspSlot {
    DspSlot {
        id: DspNodeId::new(),
        enabled: true,
        kind: DspKind::ParametricEq(EqParams {
            bands: [
                EqBand {
                    enabled: true,
                    filter_type: EqFilterType::HighPass,
                    freq_hz: hp_hz,
                    gain_db: 0.0,
                    q: 0.707,
                },
                EqBand {
                    enabled: true,
                    filter_type: EqFilterType::Bell,
                    freq_hz: lo_freq,
                    gain_db: lo_gain,
                    q: 1.1,
                },
                EqBand {
                    enabled: true,
                    filter_type: EqFilterType::Bell,
                    freq_hz: hi_freq,
                    gain_db: hi_gain,
                    q: 1.0,
                },
                EqBand {
                    enabled: false,
                    filter_type: EqFilterType::HighShelf,
                    freq_hz: 9000.0,
                    gain_db: 0.0,
                    q: 0.707,
                },
            ],
        }),
    }
}

fn comp_slot(threshold_db: f32, ratio: f32, makeup_db: f32) -> DspSlot {
    DspSlot {
        id: DspNodeId::new(),
        enabled: true,
        kind: DspKind::Compressor(CompressorParams {
            threshold_db,
            ratio,
            attack_ms: 14.0,
            release_ms: 140.0,
            knee_db: 4.0,
            makeup_db,
        }),
    }
}

fn make_chord(
    start_beat: f64,
    duration_beats: f64,
    root_pc: u8,
    quality: ChordQuality,
    label: &str,
) -> ChordEvent {
    ChordEvent {
        id: ChordEventId::new(),
        start_beat,
        duration_beats,
        root_pitch_class: root_pc,
        quality,
        bass_pitch_class: None,
        label: label.to_string(),
    }
}

fn build_chord_track_360() -> Vec<ChordEvent> {
    // 12-bar Bb Jazz-Blues cycle (48 beats) + 24-beat intro + 16-beat outro tag = 360 beats
    // Intro (0..24): Bb7 vamp + turnaround
    let mut chords = vec![
        make_chord(0.0, 8.0, 10, ChordQuality::Dom7, "Bb7"),
        make_chord(8.0, 8.0, 3, ChordQuality::Dom7, "Eb7"),
        make_chord(16.0, 4.0, 0, ChordQuality::Min7, "Cm7"),
        make_chord(20.0, 4.0, 5, ChordQuality::Dom7, "F7"),
    ];

    // 6.5 choruses from beat 24..336 (6 full 48-beat choruses = 288 beats, then 24-beat half chorus)
    let twelve_bar: [(f64, f64, u8, ChordQuality, &str); 15] = [
        (0.0, 4.0, 10, ChordQuality::Dom7, "Bb7"),
        (4.0, 4.0, 3, ChordQuality::Dom7, "Eb7"),
        (8.0, 4.0, 10, ChordQuality::Dom7, "Bb7"),
        (12.0, 2.0, 5, ChordQuality::Min7, "Fm7"),
        (14.0, 2.0, 10, ChordQuality::Dom7, "Bb7"),
        (16.0, 4.0, 3, ChordQuality::Dom7, "Eb7"),
        (20.0, 4.0, 4, ChordQuality::Dim, "Edim7"),
        (24.0, 4.0, 10, ChordQuality::Dom7, "Bb7"),
        (28.0, 4.0, 7, ChordQuality::Dom7, "G7"),
        (32.0, 4.0, 0, ChordQuality::Min7, "Cm7"),
        (36.0, 4.0, 5, ChordQuality::Dom7, "F7"),
        (40.0, 2.0, 10, ChordQuality::Dom7, "Bb7"),
        (42.0, 2.0, 7, ChordQuality::Dom7, "G7"),
        (44.0, 2.0, 0, ChordQuality::Min7, "Cm7"),
        (46.0, 2.0, 5, ChordQuality::Dom7, "F7"),
    ];

    let mut base = 24.0;
    while base < 312.0 {
        for &(off, dur, pc, qual, lbl) in &twelve_bar {
            chords.push(make_chord(base + off, dur, pc, qual, lbl));
        }
        base += 48.0;
    }

    // Head Out & Outro Tag (312..360)
    for &(off, dur, pc, qual, lbl) in &twelve_bar {
        if base + off < 352.0 {
            let clamped = dur.min(352.0 - (base + off));
            chords.push(make_chord(base + off, clamped, pc, qual, lbl));
        }
    }
    chords.push(make_chord(352.0, 8.0, 10, ChordQuality::Maj7, "Bb9"));
    chords
}

fn chord_root_at(chords: &[ChordEvent], beat: f64) -> u8 {
    chords
        .iter()
        .find(|c| beat >= c.start_beat && beat < c.start_beat + c.duration_beats)
        .map_or(10, |c| c.root_pitch_class)
}

fn chord_tones_at(chords: &[ChordEvent], beat: f64) -> [u8; 4] {
    let ch = chords
        .iter()
        .find(|c| beat >= c.start_beat && beat < c.start_beat + c.duration_beats);
    let (r, q) = ch.map_or((10, ChordQuality::Dom7), |c| (c.root_pitch_class, c.quality));
    let intervals = match q {
        ChordQuality::Dom7 => [0, 4, 7, 10],
        ChordQuality::Maj7 => [0, 4, 7, 11],
        ChordQuality::Min7 => [0, 3, 7, 10],
        ChordQuality::Dim => [0, 3, 6, 9],
        _ => [0, 4, 7, 10],
    };
    [
        r + intervals[0],
        r + intervals[1],
        r + intervals[2],
        r + intervals[3],
    ]
}

fn slice_into_section_clips(
    prefix: &str,
    sections: &[(f64, f64, &str)],
    all_notes: &[SemanticNote],
    add_dynamics: bool,
) -> Vec<Clip> {
    let mut clips = Vec::new();
    for &(sec_start, sec_end, sec_label) in sections {
        let mut local_notes = Vec::new();
        for note in all_notes {
            if note.start_beat >= sec_start - 1e-6 && note.start_beat < sec_end - 1e-6 {
                let mut cloned = note.clone();
                cloned.id = NoteId::new();
                cloned.start_beat -= sec_start;
                cloned.duration_beats = cloned.duration_beats.min(sec_end - note.start_beat);
                if cloned.duration_beats > 0.04 {
                    local_notes.push(cloned);
                }
            }
        }
        if local_notes.is_empty() {
            continue;
        }
        let dur = sec_end - sec_start;
        let lanes = if add_dynamics {
            vec![ExpressionLane {
                kind: ExpressionKind::Dynamics,
                points: vec![
                    ExpressionPoint { beat: 0.0, value: 0.65 },
                    ExpressionPoint {
                        beat: dur * 0.5,
                        value: 0.88,
                    },
                    ExpressionPoint {
                        beat: (dur - 0.5).max(0.5),
                        value: 0.72,
                    },
                ],
            }]
        } else {
            Vec::new()
        };
        clips.push(Clip {
            id: ClipId::new(),
            name: format!("{prefix} · {sec_label}"),
            start_beat: sec_start,
            duration_beats: dur,
            muted: false,
            content: ClipContent::Symbolic(SymbolicClip {
                drummer: None,
                midi_events: Vec::new(),
                vocal: None,
                notes: local_notes,
                expression_lanes: lanes,
            }),
        });
    }
    clips
}

#[allow(clippy::too_many_arguments)]
fn build_instrument_track(
    name: &str,
    color: &str,
    preset: NativeSynthPreset,
    profile_id: Option<&str>,
    bus_id: TrackId,
    volume_db: f32,
    pan: f32,
    dsp_chain: Vec<DspSlot>,
    sends: Vec<SendRoute>,
    clips: Vec<Clip>,
) -> Track {
    Track {
        id: TrackId::new(),
        input: None,
        name: name.to_string(),
        color: color.to_string(),
        color_mode: None,
        kind: TrackKind::Instrument,
        source: SoundSource::NativeSynth(NativeSynthConfig::from_preset(preset)),
        profile_id: profile_id.map(str::to_string),
        mixer: MixerChannel {
            volume_db,
            pan,
            mute: false,
            solo: false,
            output_target: OutputTarget::Bus { bus_id },
        },
        sends,
        dsp_chain,
        clips,
    }
}

/// Creates a full 32-track (28 instrument tracks + 4 mix buses), 360-beat (~186.2s / 3m06s @ 116 BPM)
/// Bb Blues + Jazz suite project exercising multi-bus PDC, cross-track constraints,
/// semantic articulations, expression curves, and diverse native synth presets.
#[must_use]
pub fn create_blues_jazz_suite_project() -> ProjectState {
    let chords = build_chord_track_360();

    let sec_defs: [(f64, f64, &str, &str); 7] = [
        (0.0, 24.0, "Intro Vamp", "#38bdf8"),
        (24.0, 72.0, "Head A", "#10b981"),
        (72.0, 168.0, "Sax & Keys Solos", "#8b5cf6"),
        (168.0, 264.0, "Blues Guitar Solo", "#f59e0b"),
        (264.0, 312.0, "Shout Chorus", "#ec4899"),
        (312.0, 344.0, "Head Out", "#14b8a6"),
        (344.0, 360.0, "Outro Tag", "#64748b"),
    ];

    let sections: Vec<SectionMarker> = sec_defs
        .iter()
        .map(|&(sb, eb, name, col)| SectionMarker {
            id: SectionId::new(),
            name: name.to_string(),
            start_beat: sb,
            duration_beats: eb - sb,
            color: col.to_string(),
        })
        .collect();

    let clip_windows: Vec<(f64, f64, &str)> = sec_defs
        .iter()
        .map(|&(sb, eb, name, _)| (sb, eb, name))
        .collect();

    // 4 Mix Buses
    let rhythm_bus_id = TrackId::new();
    let keys_bus_id = TrackId::new();
    let horns_bus_id = TrackId::new();
    let strings_bus_id = TrackId::new();

    let rhythm_bus = Track {
        id: rhythm_bus_id,
        input: None,
        name: "Rhythm Bus".into(),
        color: "#f59e0b".into(),
        color_mode: None,
        kind: TrackKind::Bus,
        source: SoundSource::None,
        profile_id: None,
        mixer: MixerChannel {
            volume_db: -1.5,
            pan: 0.0,
            mute: false,
            solo: false,
            output_target: OutputTarget::Master,
        },
        sends: Vec::new(),
        dsp_chain: vec![
            eq_slot(30.0, 95.0, 1.5, 4200.0, 1.0),
            comp_slot(-16.0, 2.5, 1.0),
        ],
        clips: Vec::new(),
    };

    let keys_bus = Track {
        id: keys_bus_id,
        input: None,
        name: "Keys & Guitars Bus".into(),
        color: "#10b981".into(),
        color_mode: None,
        kind: TrackKind::Bus,
        source: SoundSource::None,
        profile_id: None,
        mixer: MixerChannel {
            volume_db: -2.0,
            pan: 0.0,
            mute: false,
            solo: false,
            output_target: OutputTarget::Master,
        },
        sends: Vec::new(),
        dsp_chain: vec![
            eq_slot(95.0, 380.0, -1.5, 3200.0, 1.5),
            comp_slot(-18.0, 2.2, 0.5),
        ],
        clips: Vec::new(),
    };

    let horns_bus = Track {
        id: horns_bus_id,
        input: None,
        name: "Horns & Brass Bus".into(),
        color: "#ec4899".into(),
        color_mode: None,
        kind: TrackKind::Bus,
        source: SoundSource::None,
        profile_id: None,
        mixer: MixerChannel {
            volume_db: -2.5,
            pan: 0.0,
            mute: false,
            solo: false,
            output_target: OutputTarget::Master,
        },
        sends: Vec::new(),
        dsp_chain: vec![
            eq_slot(110.0, 520.0, -1.5, 2800.0, 2.0),
            comp_slot(-16.0, 3.0, 1.0),
            DspSlot {
                id: DspNodeId::new(),
                enabled: true,
                kind: DspKind::Limiter(LimiterParams {
                    ceiling_db: -2.0,
                    release_ms: 90.0,
                    lookahead_samples: 64,
                }),
            },
        ],
        clips: Vec::new(),
    };

    let strings_bus = Track {
        id: strings_bus_id,
        input: None,
        name: "Strings & Ambience Bus".into(),
        color: "#6366f1".into(),
        color_mode: None,
        kind: TrackKind::Bus,
        source: SoundSource::None,
        profile_id: None,
        mixer: MixerChannel {
            volume_db: -4.0,
            pan: 0.0,
            mute: false,
            solo: false,
            output_target: OutputTarget::Master,
        },
        sends: Vec::new(),
        dsp_chain: vec![
            eq_slot(140.0, 440.0, -2.0, 5500.0, 1.0),
            comp_slot(-20.0, 2.0, 0.5),
        ],
        clips: Vec::new(),
    };

    let ambience_send = vec![SendRoute {
        target_bus: strings_bus_id,
        gain_db: -18.0,
        pre_fader: false,
    }];

    // Generate musical tracks across 360 beats
    // 1. Drums (5 dedicated kit lanes)
    let mut kick_notes = Vec::new();
    let mut snare_notes = Vec::new();
    let mut ride_notes = Vec::new();
    let mut hat_notes = Vec::new();
    let mut crash_notes = Vec::new();

    for bar in 0..90 {
        let b = f64::from(bar) * 4.0;
        // Swing Ride: 1, 2, 2+2/3 (triplet swing ~0.66), 3, 4, 4+2/3
        ride_notes.push(n(51, b, 0.45, 0.78, Articulation::Normal, 0.0));
        ride_notes.push(n(51, b + 1.0, 0.35, 0.68, Articulation::Normal, 0.0));
        ride_notes.push(n(59, b + 1.66, 0.25, 0.58, Articulation::Staccato, 4.0));
        ride_notes.push(n(51, b + 2.0, 0.45, 0.76, Articulation::Normal, 0.0));
        ride_notes.push(n(51, b + 3.0, 0.35, 0.68, Articulation::Normal, 0.0));
        ride_notes.push(n(59, b + 3.66, 0.25, 0.60, Articulation::Staccato, 4.0));

        // Hi-hat pedal chick on 2 and 4
        hat_notes.push(n(44, b + 1.0, 0.2, 0.72, Articulation::Staccato, 0.0));
        hat_notes.push(n(44, b + 3.0, 0.2, 0.75, Articulation::Staccato, 0.0));

        // Feathering kick on 1, 3 + blues syncopation in Shout/Solo sections
        kick_notes.push(n(36, b, 0.35, 0.75, Articulation::Normal, 0.0));
        if bar >= 18 {
            kick_notes.push(n(36, b + 2.0, 0.3, 0.65, Articulation::Normal, 0.0));
            if bar % 4 == 3 {
                kick_notes.push(n(36, b + 3.66, 0.25, 0.72, Articulation::Accent, 2.0));
            }
        }

        // Cross-stick rimshot in Intro/Head, Snare backbeat & comping later
        if bar < 18 {
            snare_notes.push(n(37, b + 1.0, 0.2, 0.62, Articulation::Staccato, 3.0));
            snare_notes.push(n(37, b + 3.0, 0.2, 0.66, Articulation::Staccato, 2.0));
        } else {
            snare_notes.push(n(38, b + 1.0, 0.25, 0.78, Articulation::Normal, 2.0));
            snare_notes.push(n(38, b + 3.0, 0.25, 0.82, Articulation::Accent, 2.0));
            if bar % 2 == 1 {
                snare_notes.push(n(38, b + 2.66, 0.2, 0.52, Articulation::Spiccato, 5.0));
            }
        }

        // Section transitions: Crash + Tom fills at bar boundaries
        if matches!(bar, 0 | 6 | 18 | 42 | 66 | 78 | 86) {
            crash_notes.push(n(49, b, 1.5, 0.80, Articulation::Accent, 0.0));
        }
        if matches!(bar, 5 | 17 | 41 | 65 | 77) {
            crash_notes.push(n(45, b + 2.66, 0.3, 0.68, Articulation::Normal, 0.0));
            crash_notes.push(n(43, b + 3.0, 0.3, 0.72, Articulation::Normal, 0.0));
            crash_notes.push(n(41, b + 3.66, 0.3, 0.76, Articulation::Accent, 0.0));
        }
    }

    // 2. Bass Section (3 tracks)
    let mut upright_notes = Vec::new();
    let mut elec_bass_notes = Vec::new();
    let mut sub_bass_notes = Vec::new();
    for beat_idx in 0..356 {
        let bf = f64::from(beat_idx);
        let root = chord_root_at(&chords, bf);
        let tones = chord_tones_at(&chords, bf);
        let step_in_bar = beat_idx % 4;
        let walk_pc = match step_in_bar {
            0 => root,
            1 => tones[1],
            2 => tones[2],
            _ => (chord_root_at(&chords, bf + 1.0) + 11) % 12, // chromatic leading tone
        };
        let upright_midi = 36 + (walk_pc % 12);
        upright_notes.push(n(
            upright_midi,
            bf,
            0.88,
            if step_in_bar == 0 { 0.88 } else { 0.76 },
            Articulation::Normal,
            2.0,
        ));
        if beat_idx >= 72 && beat_idx % 2 == 0 {
            elec_bass_notes.push(n(
                36 + (root % 12),
                bf,
                0.75,
                0.78,
                Articulation::Staccato,
                0.0,
            ));
        }
        if beat_idx % 4 == 0 {
            sub_bass_notes.push(n(24 + (root % 12), bf, 3.5, 0.62, Articulation::Legato, 0.0));
        }
    }

    // 3. Keys & Guitars (8 tracks)
    let mut rhodes_comp_notes = Vec::new();
    let mut rhodes_solo_notes = Vec::new();
    let mut wurli_notes = Vec::new();
    let mut organ_chords_notes = Vec::new();
    let mut organ_licks_notes = Vec::new();
    let mut archtop_notes = Vec::new();
    let mut blues_lead_notes = Vec::new();
    let mut blues_counter_notes = Vec::new();

    // Bb Blues Scale pitch classes: Bb(10), Db(1), Eb(3), E(4), F(5), Ab(8)
    let blues_scale = [70_u8, 73, 75, 76, 77, 80, 82];

    for bar in 0..89 {
        let b = (bar as f64) * 4.0;
        let ct = chord_tones_at(&chords, b);

        // Rhodes Charleston comping rhythm (beat 0 and beat 1.66)
        for &offset in &[0.0_f64, 1.66] {
            for &pc in &[ct[1], ct[2], ct[3]] {
                rhodes_comp_notes.push(n(
                    60 + (pc % 12),
                    b + offset,
                    if offset == 0.0 { 1.1 } else { 0.85 },
                    0.66,
                    Articulation::Normal,
                    3.0,
                ));
            }
        }

        // Hammond B3 sustained pad chords
        for &pc in &[ct[0], ct[1], ct[3]] {
            organ_chords_notes.push(n(
                48 + (pc % 12),
                b,
                3.75,
                0.58,
                Articulation::Legato,
                0.0,
            ));
        }

        // Wurlitzer syncopated blues stabs
        if bar % 2 == 0 {
            wurli_notes.push(n(60 + (ct[1] % 12), b + 2.66, 0.45, 0.72, Articulation::Staccato, 4.0));
            wurli_notes.push(n(60 + (ct[3] % 12), b + 2.66, 0.45, 0.72, Articulation::Staccato, 4.0));
        }

        // Archtop Freddie-Green style 4-to-the-bar quarter chord strums
        for q in 0..4 {
            let qf = b + f64::from(q);
            archtop_notes.push(n(48 + (ct[1] % 12), qf, 0.42, 0.58, Articulation::Staccato, 2.0));
            archtop_notes.push(n(48 + (ct[3] % 12), qf, 0.42, 0.56, Articulation::Staccato, 2.0));
        }

        // Rhodes Solo (bars 18..42 = beats 72..168)
        if (18..42).contains(&bar) {
            for step in 0..4 {
                let idx = (bar * 3 + step * 2) % blues_scale.len();
                let pitch = blues_scale[idx];
                rhodes_solo_notes.push(n(
                    pitch,
                    b + (step as f64) + if step % 2 == 1 { 0.16 } else { 0.0 },
                    0.75,
                    0.82,
                    if step == 3 { Articulation::Accent } else { Articulation::Legato },
                    4.0,
                ));
            }
        }

        // Hammond Licks (bars 18..42 and Shout Chorus 66..78)
        if (18..42).contains(&bar) || (66..78).contains(&bar) {
            let p1 = blues_scale[(bar % 5) + 1];
            let p2 = blues_scale[(bar + 2) % blues_scale.len()];
            organ_licks_notes.push(n(p1, b + 1.66, 0.55, 0.74, Articulation::Normal, 0.0));
            organ_licks_notes.push(n(p2, b + 2.5, 0.75, 0.78, Articulation::Accent, 0.0));
        }

        // Blues Lead Guitar Solo (bars 42..66 = beats 168..264) & outro fills
        if (42..66).contains(&bar) || bar >= 84 {
            for step in [0.0, 0.66, 1.5, 2.66, 3.33] {
                let idx = (bar * 5 + (step * 3.0) as usize) % blues_scale.len();
                let pitch = blues_scale[idx] - 12;
                blues_lead_notes.push(n(
                    pitch,
                    b + step,
                    0.58,
                    0.85,
                    if step > 2.0 { Articulation::Accent } else { Articulation::Legato },
                    5.0,
                ));
            }
            // Counter guitar call-and-response
            if bar % 2 == 1 {
                blues_counter_notes.push(n(58 + (ct[1] % 12), b + 3.0, 0.85, 0.66, Articulation::Legato, 0.0));
            }
        }
    }

    // 4. Horns & Brass (8 tracks: Head melody + Shout chorus + harmonic pads)
    let mut lead_tpt_notes = Vec::new();
    let mut tpt2_notes = Vec::new();
    let mut alto_sax_notes = Vec::new();
    let mut tenor_sax_notes = Vec::new();
    let mut bari_sax_notes = Vec::new();
    let mut tbn1_notes = Vec::new();
    let mut tbn2_notes = Vec::new();
    let mut muted_tpt_notes = Vec::new();

    // Classic Bb Blues head riff pattern per 2 bars
    for bar in 0..89 {
        let b = (bar as f64) * 4.0;
        let ct = chord_tones_at(&chords, b);
        let in_head_or_shout = (6..18).contains(&bar) || (66..86).contains(&bar);

        if in_head_or_shout {
            let lead_p1 = 70 + (ct[0] % 12);
            let lead_p2 = 70 + (ct[3] % 12);
            lead_tpt_notes.push(n(lead_p1, b, 0.65, 0.86, Articulation::Accent, 0.0));
            lead_tpt_notes.push(n(lead_p2, b + 0.66, 0.85, 0.82, Articulation::Legato, 2.0));
            lead_tpt_notes.push(n(lead_p1 + 3, b + 2.0, 1.25, 0.88, Articulation::Accent, 0.0));

            tpt2_notes.push(n(lead_p1 - 4, b, 0.65, 0.78, Articulation::Accent, 0.0));
            tpt2_notes.push(n(lead_p2 - 5, b + 0.66, 0.85, 0.75, Articulation::Legato, 2.0));
            tpt2_notes.push(n(lead_p1 - 2, b + 2.0, 1.25, 0.80, Articulation::Accent, 0.0));

            alto_sax_notes.push(n(60 + (ct[2] % 12), b, 1.5, 0.78, Articulation::Legato, 0.0));
            alto_sax_notes.push(n(60 + (ct[1] % 12), b + 2.0, 1.5, 0.80, Articulation::Normal, 0.0));

            tenor_sax_notes.push(n(55 + (ct[1] % 12), b, 1.5, 0.78, Articulation::Legato, 0.0));
            tenor_sax_notes.push(n(55 + (ct[3] % 12), b + 2.0, 1.5, 0.82, Articulation::Accent, 0.0));

            bari_sax_notes.push(n(36 + (ct[0] % 12), b, 1.5, 0.80, Articulation::Staccato, 0.0));
            bari_sax_notes.push(n(36 + (ct[2] % 12), b + 2.0, 1.5, 0.78, Articulation::Normal, 0.0));

            tbn1_notes.push(n(48 + (ct[3] % 12), b, 1.8, 0.76, Articulation::Legato, 0.0));
            tbn2_notes.push(n(48 + (ct[1] % 12), b, 1.8, 0.74, Articulation::Legato, 0.0));
        } else if (18..42).contains(&bar) {
            // Tenor Sax takes solo chorus in bars 18..42
            for step in 0..4 {
                let p = blues_scale[(bar * 2 + step) % blues_scale.len()] - 12;
                tenor_sax_notes.push(n(p, b + (step as f64), 0.85, 0.84, Articulation::Legato, 3.0));
            }
            // Muted Trumpet Harmon commentary on turnarounds
            if bar % 4 == 3 {
                muted_tpt_notes.push(n(70 + (ct[3] % 12), b + 1.66, 0.65, 0.72, Articulation::Staccato, 0.0));
                muted_tpt_notes.push(n(70 + (ct[1] % 12), b + 2.66, 0.90, 0.76, Articulation::Legato, 0.0));
            }
        } else {
            // Soft background horn swells during guitar solo / outro
            if bar % 2 == 0 {
                tbn1_notes.push(n(48 + (ct[3] % 12), b, 3.5, 0.56, Articulation::Legato, 0.0));
                tbn2_notes.push(n(48 + (ct[1] % 12), b, 3.5, 0.54, Articulation::Legato, 0.0));
                bari_sax_notes.push(n(36 + (ct[0] % 12), b, 3.5, 0.58, Articulation::Legato, 0.0));
            }
            if !(6..86).contains(&bar) {
                muted_tpt_notes.push(n(70 + (ct[1] % 12), b + 1.0, 1.2, 0.72, Articulation::Legato, 0.0));
            }
        }
    }

    // 5. Strings & Vibraphone (4 tracks)
    let mut strings_hi_notes = Vec::new();
    let mut strings_mid_notes = Vec::new();
    let mut cello_notes = Vec::new();
    let mut vibes_notes = Vec::new();

    for bar in 0..89 {
        let b = (bar as f64) * 4.0;
        let ct = chord_tones_at(&chords, b);
        if bar % 2 == 0 {
            strings_hi_notes.push(n(72 + (ct[3] % 12), b, 7.6, 0.54, Articulation::Legato, 0.0));
            strings_mid_notes.push(n(60 + (ct[1] % 12), b, 7.6, 0.52, Articulation::Legato, 0.0));
            cello_notes.push(n(48 + (ct[0] % 12), b, 7.6, 0.58, Articulation::Legato, 0.0));
        }
        // Jazz Vibraphone shimmering arpeggio color
        vibes_notes.push(n(72 + (ct[1] % 12), b + 0.66, 1.2, 0.62, Articulation::Normal, 0.0));
        vibes_notes.push(n(72 + (ct[3] % 12), b + 2.66, 1.2, 0.64, Articulation::Normal, 0.0));
    }

    // Outro final Bb9 chord hold (352..360)
    lead_tpt_notes.push(n(82, 352.0, 7.5, 0.88, Articulation::Accent, 0.0));
    rhodes_comp_notes.push(n(62, 352.0, 7.5, 0.72, Articulation::Legato, 0.0));
    upright_notes.push(n(34, 352.0, 7.5, 0.88, Articulation::Legato, 0.0));

    let electric_bass_track = build_instrument_track(
        "Electric Blues Bass",
        "#fbbf24",
        NativeSynthPreset::PluckBass,
        Some("native_keys"),
        rhythm_bus_id,
        -12.5,
        0.0,
        vec![eq_slot(35.0, 120.0, 1.5, 1100.0, 1.0)],
        Vec::new(),
        slice_into_section_clips("ElBass", &clip_windows, &elec_bass_notes, false),
    );
    let elec_bass_id = electric_bass_track.id;

    let lead_tpt_track = build_instrument_track(
        "Lead Trumpet",
        "#f43f5e",
        NativeSynthPreset::JazzBrass,
        Some("native_strings_demo"),
        horns_bus_id,
        -11.0,
        -0.12,
        vec![eq_slot(180.0, 800.0, -1.5, 3400.0, 2.0)],
        ambience_send.clone(),
        slice_into_section_clips("LeadTpt", &clip_windows, &lead_tpt_notes, true),
    );
    let lead_tpt_id = lead_tpt_track.id;

    let strings_hi_track = build_instrument_track(
        "Warm Strings High",
        "#818cf8",
        NativeSynthPreset::WarmPad,
        Some("native_strings_demo"),
        strings_bus_id,
        -15.5,
        -0.35,
        vec![eq_slot(220.0, 650.0, -2.0, 6000.0, 1.5)],
        Vec::new(),
        slice_into_section_clips("StrHi", &clip_windows, &strings_hi_notes, true),
    );
    let strings_hi_id = strings_hi_track.id;

    let tracks = vec![
        // 4 Buses
        rhythm_bus,
        keys_bus,
        horns_bus,
        strings_bus,
        // 8 Rhythm Tracks
        build_instrument_track(
            "Jazz Kick",
            "#ef4444",
            NativeSynthPreset::DrumKit,
            None,
            rhythm_bus_id,
            -9.5,
            0.0,
            vec![eq_slot(30.0, 65.0, 2.0, 3200.0, 1.0)],
            Vec::new(),
            slice_into_section_clips("Kick", &clip_windows, &kick_notes, false),
        ),
        build_instrument_track(
            "Snare & Rimshot",
            "#f97316",
            NativeSynthPreset::DrumKit,
            None,
            rhythm_bus_id,
            -11.5,
            0.08,
            vec![eq_slot(110.0, 220.0, 1.5, 4500.0, 1.5)],
            ambience_send.clone(),
            slice_into_section_clips("Snare", &clip_windows, &snare_notes, false),
        ),
        build_instrument_track(
            "Swing Ride Cymbal",
            "#eab308",
            NativeSynthPreset::DrumKit,
            None,
            rhythm_bus_id,
            -12.5,
            0.28,
            vec![eq_slot(450.0, 1200.0, -1.5, 7200.0, 2.0)],
            Vec::new(),
            slice_into_section_clips("Ride", &clip_windows, &ride_notes, false),
        ),
        build_instrument_track(
            "Hi-Hat Foot Chick",
            "#facc15",
            NativeSynthPreset::DrumKit,
            None,
            rhythm_bus_id,
            -15.0,
            -0.24,
            Vec::new(),
            Vec::new(),
            slice_into_section_clips("Hat", &clip_windows, &hat_notes, false),
        ),
        build_instrument_track(
            "Crash & Toms",
            "#fb923c",
            NativeSynthPreset::DrumKit,
            None,
            rhythm_bus_id,
            -13.5,
            -0.15,
            Vec::new(),
            ambience_send.clone(),
            slice_into_section_clips("Toms", &clip_windows, &crash_notes, false),
        ),
        build_instrument_track(
            "Upright Walking Bass",
            "#d97706",
            NativeSynthPreset::UprightBass,
            Some("native_keys"),
            rhythm_bus_id,
            -9.0,
            0.0,
            vec![
                eq_slot(35.0, 110.0, 2.0, 750.0, 1.0),
                comp_slot(-18.0, 3.2, 1.5),
            ],
            Vec::new(),
            slice_into_section_clips("Upright", &clip_windows, &upright_notes, false),
        ),
        electric_bass_track,
        build_instrument_track(
            "Sub Bass Anchor",
            "#b45309",
            NativeSynthPreset::PluckBass,
            None,
            rhythm_bus_id,
            -16.5,
            0.0,
            Vec::new(),
            Vec::new(),
            slice_into_section_clips("Sub", &clip_windows, &sub_bass_notes, false),
        ),
        // 8 Keys & Guitar Tracks
        build_instrument_track(
            "Rhodes Comp L",
            "#10b981",
            NativeSynthPreset::ElectricPiano,
            Some("native_keys"),
            keys_bus_id,
            -13.0,
            -0.38,
            vec![eq_slot(110.0, 340.0, -1.5, 2800.0, 1.5)],
            ambience_send.clone(),
            slice_into_section_clips("Rhodes", &clip_windows, &rhodes_comp_notes, true),
        ),
        build_instrument_track(
            "Rhodes Solo",
            "#34d399",
            NativeSynthPreset::ElectricPiano,
            Some("native_keys"),
            keys_bus_id,
            -11.5,
            -0.12,
            vec![comp_slot(-18.0, 2.5, 1.0)],
            ambience_send.clone(),
            slice_into_section_clips("RhSolo", &clip_windows, &rhodes_solo_notes, true),
        ),
        build_instrument_track(
            "Wurlitzer Riffs",
            "#059669",
            NativeSynthPreset::ElectricPiano,
            Some("native_keys"),
            keys_bus_id,
            -15.5,
            0.26,
            Vec::new(),
            Vec::new(),
            slice_into_section_clips("Wurli", &clip_windows, &wurli_notes, false),
        ),
        build_instrument_track(
            "Hammond B3 Chords",
            "#14b8a6",
            NativeSynthPreset::HammondOrgan,
            Some("native_strings_demo"),
            keys_bus_id,
            -14.5,
            0.40,
            vec![eq_slot(130.0, 480.0, -1.5, 3600.0, 1.0)],
            Vec::new(),
            slice_into_section_clips("B3Pad", &clip_windows, &organ_chords_notes, true),
        ),
        build_instrument_track(
            "Hammond B3 Licks",
            "#2dd4bf",
            NativeSynthPreset::HammondOrgan,
            Some("native_keys"),
            keys_bus_id,
            -13.5,
            0.18,
            Vec::new(),
            Vec::new(),
            slice_into_section_clips("B3Lick", &clip_windows, &organ_licks_notes, false),
        ),
        build_instrument_track(
            "Jazz Archtop Guitar",
            "#22c55e",
            NativeSynthPreset::BluesGuitar,
            Some("native_keys"),
            keys_bus_id,
            -14.0,
            0.34,
            vec![eq_slot(140.0, 420.0, -1.0, 2400.0, 1.0)],
            Vec::new(),
            slice_into_section_clips("Archtop", &clip_windows, &archtop_notes, false),
        ),
        build_instrument_track(
            "Blues Lead Guitar",
            "#84cc16",
            NativeSynthPreset::BluesGuitar,
            Some("native_keys"),
            keys_bus_id,
            -10.5,
            0.10,
            vec![
                eq_slot(120.0, 750.0, 1.5, 3200.0, 2.0),
                comp_slot(-16.0, 3.0, 1.5),
            ],
            ambience_send.clone(),
            slice_into_section_clips("BlsLead", &clip_windows, &blues_lead_notes, true),
        ),
        build_instrument_track(
            "Blues Guitar Counter",
            "#65a30d",
            NativeSynthPreset::BluesGuitar,
            Some("native_keys"),
            keys_bus_id,
            -15.0,
            -0.28,
            Vec::new(),
            Vec::new(),
            slice_into_section_clips("BlsCtr", &clip_windows, &blues_counter_notes, false),
        ),
        // 8 Horns & Brass Tracks
        lead_tpt_track,
        build_instrument_track(
            "Trumpet 2 Harmony",
            "#fb7185",
            NativeSynthPreset::JazzBrass,
            Some("native_strings_demo"),
            horns_bus_id,
            -13.0,
            0.16,
            Vec::new(),
            Vec::new(),
            slice_into_section_clips("Tpt2", &clip_windows, &tpt2_notes, false),
        ),
        build_instrument_track(
            "Alto Saxophone",
            "#ec4899",
            NativeSynthPreset::JazzBrass,
            Some("native_strings_demo"),
            horns_bus_id,
            -13.0,
            -0.30,
            vec![eq_slot(160.0, 600.0, -1.0, 2600.0, 1.5)],
            Vec::new(),
            slice_into_section_clips("AltoSax", &clip_windows, &alto_sax_notes, false),
        ),
        build_instrument_track(
            "Tenor Saxophone",
            "#d946ef",
            NativeSynthPreset::JazzBrass,
            Some("native_strings_demo"),
            horns_bus_id,
            -11.0,
            0.22,
            vec![comp_slot(-17.0, 2.8, 1.0)],
            ambience_send.clone(),
            slice_into_section_clips("Tenor", &clip_windows, &tenor_sax_notes, true),
        ),
        build_instrument_track(
            "Baritone Saxophone",
            "#a855f7",
            NativeSynthPreset::JazzBrass,
            Some("native_strings_demo"),
            horns_bus_id,
            -13.5,
            -0.18,
            Vec::new(),
            Vec::new(),
            slice_into_section_clips("BariSax", &clip_windows, &bari_sax_notes, false),
        ),
        build_instrument_track(
            "Trombone 1",
            "#c084fc",
            NativeSynthPreset::JazzBrass,
            Some("native_strings_demo"),
            horns_bus_id,
            -13.5,
            0.35,
            Vec::new(),
            Vec::new(),
            slice_into_section_clips("Tbn1", &clip_windows, &tbn1_notes, false),
        ),
        build_instrument_track(
            "Trombone 2",
            "#9333ea",
            NativeSynthPreset::JazzBrass,
            Some("native_strings_demo"),
            horns_bus_id,
            -14.5,
            -0.35,
            Vec::new(),
            Vec::new(),
            slice_into_section_clips("Tbn2", &clip_windows, &tbn2_notes, false),
        ),
        build_instrument_track(
            "Muted Trumpet",
            "#f472b6",
            NativeSynthPreset::JazzBrass,
            Some("native_keys"),
            horns_bus_id,
            -13.5,
            0.20,
            vec![eq_slot(350.0, 1800.0, 2.5, 4200.0, 1.0)],
            Vec::new(),
            slice_into_section_clips("MuteTpt", &clip_windows, &muted_tpt_notes, false),
        ),
        // 4 Strings & Color Tracks
        strings_hi_track,
        build_instrument_track(
            "Warm Strings Mid",
            "#6366f1",
            NativeSynthPreset::WarmPad,
            Some("native_strings_demo"),
            strings_bus_id,
            -16.5,
            0.35,
            Vec::new(),
            Vec::new(),
            slice_into_section_clips("StrMid", &clip_windows, &strings_mid_notes, false),
        ),
        build_instrument_track(
            "Cello Swells",
            "#4f46e5",
            NativeSynthPreset::WarmPad,
            Some("native_strings_demo"),
            strings_bus_id,
            -16.0,
            -0.20,
            Vec::new(),
            Vec::new(),
            slice_into_section_clips("Cello", &clip_windows, &cello_notes, false),
        ),
        build_instrument_track(
            "Jazz Vibraphone",
            "#38bdf8",
            NativeSynthPreset::ElectricPiano,
            Some("native_keys"),
            strings_bus_id,
            -14.0,
            0.45,
            vec![eq_slot(220.0, 900.0, 1.0, 5200.0, 1.5)],
            Vec::new(),
            slice_into_section_clips("Vibes", &clip_windows, &vibes_notes, false),
        ),
    ];

    ProjectState {
        take_groups: Vec::new(),
        frozen_outputs: Vec::new(),
        schema_version: humhum_schema::CURRENT_SCHEMA_VERSION,
        id: Uuid::new_v4(),
        name: "Midnight on Basin Street — Bb Blues-Jazz Suite (32 Tracks)".to_string(),
        global: GlobalContext {
            composition: None,
            imported_midi_tempo: Vec::new(),
            sample_rate: 48_000,
            tempo_map: vec![TempoPoint {
                beat: 0.0,
                bpm: 116.0,
            }],
            time_signatures: vec![TimeSignaturePoint {
                beat: 0.0,
                numerator: 4,
                denominator: 4,
            }],
            key_signature: KeySignature {
                root_pitch_class: 10, // Bb
                mode: ScaleMode::Mixolydian,
            },
            sections,
            chord_track: chords,
            loop_region: Some(BeatRange {
                start_beat: 0.0,
                end_beat: 360.0,
            }),
            project_end_beat: None,
        },
        master: MasterBus {
            volume_db: -2.0,
            dsp_chain: vec![
                eq_slot(28.0, 180.0, -1.0, 6500.0, 1.2),
                comp_slot(-14.0, 2.2, 1.5),
                DspSlot {
                    id: DspNodeId::new(),
                    enabled: true,
                    kind: DspKind::Limiter(LimiterParams {
                        ceiling_db: -1.0,
                        release_ms: 85.0,
                        lookahead_samples: 64,
                    }),
                },
            ],
        },
        tracks,
        automation: vec![],
        audio_routes: vec![],
        constraints: vec![
            CrossTrackConstraint::BassFollowChordRoot {
                id: ConstraintId::new(),
                track_id: elec_bass_id,
                octave: 2,
                rhythm_step_beats: 1.0,
            },
            CrossTrackConstraint::RegisterAvoidance {
                id: ConstraintId::new(),
                target_track_id: strings_hi_id,
                reference_track_id: lead_tpt_id,
                min_semitone_gap: 5,
            },
        ],
    }
}
