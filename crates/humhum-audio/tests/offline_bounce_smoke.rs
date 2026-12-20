use humhum_audio::OfflineBounceEngine;
use humhum_compiler::compile;
use humhum_schema::{
    Articulation, Clip, ClipContent, ClipId, DspKind, DspNodeId, DspSlot, LimiterParams,
    NativeSynthConfig, NativeSynthPreset, NoteId, ProjectState, SemanticNote, SoundSource,
    TempoPoint, Track, TrackId, TrackKind,
};
use humhum_state::create_demo_project;
use std::collections::HashMap;

#[test]
fn masking_compares_independent_tracks_but_not_their_returns_or_parents() {
    use humhum_schema::project::{OutputTarget, SendRoute};
    let mut state = create_demo_project();
    let mut voice = state.tracks.remove(0);
    voice.dsp_chain.clear();
    voice.sends.clear();
    voice.mixer = Default::default();
    let mut other = voice.clone();
    other.id = TrackId::new();
    for clip in &mut other.clips {
        clip.id = ClipId::new();
        if let ClipContent::Symbolic(data) = &mut clip.content {
            for n in &mut data.notes { n.id = NoteId::new(); }
        }
    }
    let mut bus = voice.clone();
    bus.kind = TrackKind::Bus;
    bus.source = SoundSource::None;
    bus.clips.clear();
    bus.id = TrackId::new();
    let mut parent = bus.clone();
    parent.id = TrackId::new();
    let mut send = bus.clone();
    send.id = TrackId::new();
    voice.mixer.output_target = OutputTarget::Bus { bus_id: bus.id };
    bus.mixer.output_target = OutputTarget::Bus { bus_id: parent.id };
    voice.sends.push(SendRoute { target_bus: send.id, pre_fader: true, gain_db: 0.0 });
    let independent = other.id;
    let original = voice.id;
    state.tracks = vec![voice, other, bus, parent, send];
    let plan = compile(&state, 1, &HashMap::new()).unwrap();
    let result = OfflineBounceEngine::render_and_analyze(&plan, None, None).unwrap();
    let pairs = result.telemetry.masking_hotspots;
    assert!(pairs.iter().any(|p| [p.track_a_id, p.track_b_id].contains(&original)));
    assert!(pairs.iter().all(|p| [p.track_a_id, p.track_b_id].contains(&independent)));
}

#[test]
fn every_native_synth_renders_past_the_meter_frame_capacity() {
    let mut state = ProjectState::new("Large synth session");
    let mut keys = humhum_state::create_demo_project().tracks.remove(0);
    keys.dsp_chain.clear();
    keys.sends.clear();
    keys.mixer = Default::default();
    state.master.dsp_chain.clear();
    state.global.tempo_map = vec![TempoPoint { beat: 0.0, bpm: 120.0 }];
    let samples_per_beat = f64::from(state.global.sample_rate) / 2.0;
    for count in [96, 97, 128] {
        while state.tracks.len() < count {
            let mut track = keys.clone();
            track.id = TrackId::new();
            let clip = &mut track.clips[0];
            clip.id = ClipId::new();
            clip.start_beat = (3 * state.tracks.len()) as f64 / samples_per_beat;
            let ClipContent::Symbolic(symbolic) = &mut clip.content else { panic!("expected demo keys") };
            symbolic.notes.truncate(1);
            symbolic.notes[0].id = NoteId::new();
            symbolic.notes[0].start_beat = 0.0;
            state.tracks.push(track);
        }
        let plan = compile(&state, 1, &HashMap::new()).unwrap();
        let mut executor = humhum_audio::AudioGraphExecutor::prepare(&plan, None, false).unwrap();
        let mut cursor = humhum_audio::TransportCursor { is_playing: true, ..Default::default() };
        let mut meters = humhum_schema::RealtimeMeterFrame::default();
        let mut left = [0.0; 512];
        let mut right = [0.0; 512];
        executor.process_block(&plan, &Default::default(), &mut cursor, &mut left, &mut right, &mut meters);
        let temp = tempfile::tempdir().unwrap();
        let stems = temp.path().join("stems");
        let tracks: Vec<_> = state.tracks.iter().map(|track| track.id).collect();
        OfflineBounceEngine::render_with_stems(
            &plan, Some(humhum_schema::BeatRange { start_beat: 0.0, end_beat: 0.03125 }),
            &temp.path().join("master.wav"), &stems, &tracks, None,
        ).unwrap();
        assert_eq!(std::fs::read_dir(&stems).unwrap().count(), count);
        let mut onsets = Vec::with_capacity(count);
        for id in tracks {
            let track = plan.track_metas.iter().find(|meta| meta.track_id == id).unwrap();
            let (left, right) = executor.track_buffer_slice(track.output_buffer_idx.unwrap(), 512).unwrap();
            let wav = humhum_audio::assets::load_audio_stereo(&stems.join(format!("{id}.wav")), None).unwrap();
            assert_eq!(&wav.left[..512], left, "left stem for {id}");
            assert_eq!(&wav.right[..512], right, "right stem for {id}");
            onsets.push(wav.left.iter().position(|value| value.abs() > 0.00001).expect("audible stem"));
        }
        for (index, onset) in onsets.iter().enumerate() {
            assert!(onset.abs_diff(onsets[0] + 3 * index) <= 1, "incorrect onset for track {index} of {count}");
        }
    }
}

#[test]
fn demo_project_offline_bounce_produces_valid_wav_and_telemetry() {
    let demo = create_demo_project();
    let plan = compile(&demo, 1, &HashMap::new()).expect("compile demo");

    let wav_path = std::env::temp_dir()
        .join("humhum_smoke_tests")
        .join("demo_smoke.wav");
    let bounce = OfflineBounceEngine::render_and_analyze(&plan, None, Some(&wav_path))
        .expect("offline bounce succeeds without audio device");

    assert!(wav_path.exists(), "rendered WAV file must exist");
    let reader = hound::WavReader::open(&wav_path).expect("valid WAV header");
    assert_eq!(reader.spec().channels, 2);
    assert_eq!(reader.spec().sample_rate, 48_000);
    assert!(reader.len() > 48_000, "rendered WAV must not be empty");

    let tel = &bounce.telemetry;
    assert!(
        tel.integrated_lufs > -45.0 && tel.integrated_lufs < -1.0,
        "unexpected demo LUFS: {}",
        tel.integrated_lufs
    );
    assert!(tel.true_peak_dbtp <= 0.5, "limiter should cap true peak");
    assert_eq!(tel.spectrum_bands.len(), 64);
    assert_eq!(tel.track_metrics.len(), 4);
    assert!(tel
        .spectrum_bands
        .iter()
        .all(|b| b.magnitude_db.is_finite() && b.center_hz > 0.0));

    let _ = std::fs::remove_file(wav_path);
}

#[test]
fn pdc_parallel_paths_impulse_phase_alignment() {
    // Two identical percussive tracks starting at beat 0.0; Track A has a 64-sample LookaheadLimiter,
    // Track B has zero inherent DSP latency. The compiler must insert a 64-sample PdcDelay on Track B
    // so both soloed bounces peak at the exact same sample offset!
    let make_state = |solo_a: bool, solo_b: bool| {
        let mut state = ProjectState::new("PDC Alignment");
        state.master.dsp_chain.clear();
        state.global.tempo_map = vec![TempoPoint {
            beat: 0.0,
            bpm: 120.0,
        }];

        let note = SemanticNote {
            channel: 1,
            id: NoteId::new(),
            pitch: 36,
            start_beat: 0.1,
            duration_beats: 0.5,
            velocity: 0.9,
            articulation: Articulation::Normal,
            humanize_offset_ms: 0.0,
            performance: None,
        };

        state.tracks.push(Track {
            id: TrackId::new(),
            input: None,
            name: "Track A".into(),
            color: "#10b981".into(),
            color_mode: None,
            kind: TrackKind::Instrument,
            source: SoundSource::NativeSynth(NativeSynthConfig::from_preset(
                NativeSynthPreset::DrumKit,
            )),
            profile_id: None,
            mixer: humhum_schema::MixerChannel {
                solo: solo_a,
                ..Default::default()
            },
            sends: Vec::new(),
            dsp_chain: vec![DspSlot {
                id: DspNodeId::new(),
                enabled: true,
                kind: DspKind::Limiter(LimiterParams {
                    ceiling_db: -0.5,
                    release_ms: 50.0,
                    lookahead_samples: 64,
                }),
            }],
            clips: vec![Clip {
                id: ClipId::new(),
                name: "Kick A".into(),
                start_beat: 0.0,
                duration_beats: 2.0,
                muted: false,
                content: ClipContent::Symbolic(humhum_schema::SymbolicClip {
                    drummer: None,
                    midi_events: Vec::new(),
                    vocal: None,
                    notes: vec![note.clone()],
                    expression_lanes: Vec::new(),
                }),
            }],
        });

        state.tracks.push(Track {
            id: TrackId::new(),
            input: None,
            name: "Track B".into(),
            color: "#3b82f6".into(),
            color_mode: None,
            kind: TrackKind::Instrument,
            source: SoundSource::NativeSynth(NativeSynthConfig::from_preset(
                NativeSynthPreset::DrumKit,
            )),
            profile_id: None,
            mixer: humhum_schema::MixerChannel {
                solo: solo_b,
                ..Default::default()
            },
            sends: Vec::new(),
            dsp_chain: Vec::new(),
            clips: vec![Clip {
                id: ClipId::new(),
                name: "Kick B".into(),
                start_beat: 0.0,
                duration_beats: 2.0,
                muted: false,
                content: ClipContent::Symbolic(humhum_schema::SymbolicClip {
                    drummer: None,
                    midi_events: Vec::new(),
                    vocal: None,
                    notes: vec![note],
                    expression_lanes: Vec::new(),
                }),
            }],
        });
        state
    };

    let tmp = std::env::temp_dir().join("humhum_pdc_align_test");
    let wav_a = tmp.join("solo_a.wav");
    let wav_b = tmp.join("solo_b.wav");

    let plan_a = compile(&make_state(true, false), 1, &HashMap::new()).unwrap();
    let plan_b = compile(&make_state(false, true), 2, &HashMap::new()).unwrap();

    assert_eq!(plan_a.pdc_report.total_latency_samples, 64);
    assert_eq!(plan_b.pdc_report.total_latency_samples, 64);

    OfflineBounceEngine::render_and_analyze(&plan_a, None, Some(&wav_a)).unwrap();
    OfflineBounceEngine::render_and_analyze(&plan_b, None, Some(&wav_b)).unwrap();

    let first_nonzero_sample = |p: &std::path::Path| -> usize {
        let mut r = hound::WavReader::open(p).unwrap();
        let samples: Vec<i32> = r.samples::<i32>().map(|s| s.unwrap()).collect();
        samples
            .as_chunks::<2>()
            .0
            .iter()
            .position(|lr| lr[0].abs() > 100 || lr[1].abs() > 100)
            .expect("must find non-zero onset")
    };

    let onset_a = first_nonzero_sample(&wav_a);
    let onset_b = first_nonzero_sample(&wav_b);
    assert_eq!(
        onset_a, onset_b,
        "PDC must align Track A (limiter) and Track B (compensated) to the exact same sample!"
    );

    let _ = std::fs::remove_dir_all(tmp);
}
