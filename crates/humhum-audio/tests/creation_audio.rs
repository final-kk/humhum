use humhum_audio::{AudioGraphExecutor, TransportCursor, assets::AudioAssetCache};
use humhum_compiler::compile;
use humhum_schema::{creation::*, *};
use humhum_state::{ProjectStore, load_project_dir, save_project_dir};
use std::path::Path;

const RATE: u32 = 24000;
fn wave(path: &Path, signal: impl Fn(f64) -> f32) {
    let mut writer = hound::WavWriter::create(
        path,
        hound::WavSpec {
            channels: 1,
            sample_rate: RATE,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        },
    )
    .unwrap();
    for frame in 0..RATE * 3 {
        writer
            .write_sample(signal(f64::from(frame) / f64::from(RATE)))
            .unwrap();
    }
    writer.finalize().unwrap();
}
fn render(project: &ProjectState, realtime: bool, start: f64, end: f64) -> Vec<f32> {
    let plan = compile(project, 1, &Default::default()).unwrap();
    let assets = AudioAssetCache::default()
        .prepare_plan(&plan, realtime)
        .unwrap();
    let mut graph = AudioGraphExecutor::prepare(&plan, None, !realtime).unwrap();
    let from = plan.tempo_map.beat_to_sample(start);
    let to = plan.tempo_map.beat_to_sample(end);
    let mut cursor = TransportCursor {
        is_playing: true,
        loop_enabled: false,
        sample_pos: from,
        ..Default::default()
    };
    let mut pcm = Vec::new();
    while pcm.len() < (to - from) as usize {
        let (mut left, mut right) = ([0.; 151], [0.; 151]);
        graph.process_block(
            &plan,
            &assets,
            &mut cursor,
            &mut left,
            &mut right,
            &mut RealtimeMeterFrame::default(),
        );
        pcm.extend(left);
    }
    pcm.truncate((to - from) as usize);
    pcm
}
fn tone(hz: f64, t: f64) -> f32 {
    (std::f64::consts::TAU * hz * t).sin() as f32 * 0.45
}
fn hz(pcm: &[f32], start: usize, n: usize) -> f64 {
    let segment = &pcm[start..start + n];
    assert!(segment.iter().map(|x| x.abs()).sum::<f32>() > n as f32 * 0.008);
    let crossings = segment
        .windows(2)
        .filter(|w| w[0] <= 0. && w[1] > 0.)
        .count();
    crossings as f64 * f64::from(RATE) / n as f64
}
fn project() -> ProjectState {
    let mut state = ProjectState::new("creation sound");
    state.global.sample_rate = RATE;
    state.global.tempo_map = vec![TempoPoint {
        beat: 0.,
        bpm: 120.,
    }];
    state.global.loop_region = None;
    state.master.dsp_chain.clear();
    state
}
fn add(store: &mut ProjectStore, source: SoundSource, content: ClipContent) -> (TrackId, ClipId) {
    let track_id = TrackId::new();
    let clip_id = ClipId::new();
    store
        .apply_command(Command::Batch {
            commands: vec![
                Command::AddTrack {
                    track_id,
                    name: "test".into(),
                    color: None,
                    kind: if matches!(source, SoundSource::AudioPlayer) {
                        TrackKind::Audio
                    } else {
                        TrackKind::Instrument
                    },
                    source,
                    profile_id: None,
                },
                Command::AddClip {
                    track_id,
                    clip: Clip {
                        id: clip_id,
                        name: "take".into(),
                        muted: false,
                        start_beat: 0.,
                        duration_beats: 4.,
                        content,
                    },
                },
            ],
        })
        .unwrap();
    (track_id, clip_id)
}
#[test]
fn sampler_dispatches_keys_and_velocity_and_remains_playable_after_moving_package() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = [tmp.path().join("low.wav"), tmp.path().join("high.wav")];
    wave(&paths[0], |t| tone(220., t));
    wave(&paths[1], |t| tone(330., t));
    let zones = paths
        .iter()
        .enumerate()
        .map(|(i, p)| SampleZone {
            id: ClipId::new(),
            file_path: p.to_string_lossy().into_owned(),
            root: 60,
            low: 60,
            high: 72,
            min_velocity: if i == 0 { 1 } else { 65 },
            max_velocity: if i == 0 { 64 } else { 127 },
            start_frame: 100,
            end_frame: Some(12100),
            mode: if i == 0 {
                SampleMode::Loop
            } else {
                SampleMode::OneShot
            },
        })
        .collect();
    let notes = [
        (60, 0., 0.4, 0.35),
        (60, 1., 0.1, 0.9),
        (72, 2., 0.8, 0.4),
        (59, 3., 0.3, 0.9),
    ]
    .map(
        |(pitch, start_beat, duration_beats, velocity)| SemanticNote {
            id: NoteId::new(),
            pitch,
            start_beat,
            duration_beats,
            velocity,
            channel: 1,
            articulation: Default::default(),
            humanize_offset_ms: 0.,
            performance: None,
        },
    )
    .to_vec();
    let mut store = ProjectStore::new(project());
    add(
        &mut store,
        SoundSource::Sampler(SampleInstrument { zones }),
        ClipContent::Symbolic(SymbolicClip {
            notes,
            ..Default::default()
        }),
    );
    let state = store.current_state();
    let original = render(&state, false, 0., 4.);
    assert!((hz(&original, 500, 3000) - 220.).abs() < 8.);
    assert!((hz(&original, 15000, 3000) - 330.).abs() < 8.);
    assert!((hz(&original, 25500, 6500) - 440.).abs() < 5.);
    assert!(original[37000..].iter().all(|x| x.abs() < 0.0001));
    let blobs = humhum_state::BlobStore::new();
    let package = tmp.path().join("instrument");
    save_project_dir(&state, &blobs, &package).unwrap();
    let moved = tmp.path().join("moved");
    std::fs::rename(&package, &moved).unwrap();
    for path in paths {
        std::fs::remove_file(path).unwrap();
    }
    let (mut restored, _) = load_project_dir(&moved).unwrap();
    restored.update_media_paths(|p| {
        assert!(p.starts_with("media/"));
        *p=moved.join(&*p).display().to_string();
        Ok::<_,std::io::Error>(())
    }).unwrap();
    assert_eq!(render(&restored, true, 0., 4.), original);
}
#[test]
fn warped_pulses_and_pitch_survive_tempo_change_cut_seek_and_reopen() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("tone.wav");
    wave(&path, |t| {
        if (0.30..0.8).contains(&t) || (1.30..1.80).contains(&t) {
            tone(220., t)
        } else {
            0.
        }
    });
    let mut state = project();
    state
        .global
        .tempo_map
        .push(TempoPoint { beat: 2., bpm: 60. });
    let mut store = ProjectStore::new(state);
    let warp = AudioWarp {
        source_rate: RATE,
        offset_beats: 0.,
        semitones: 3.,
        anchors: vec![
            WarpAnchor { frame: 0, beat: 0. },
            WarpAnchor {
                frame: 48000,
                beat: 4.,
            },
        ],
    };
    let (track_id, clip_id) = add(
        &mut store,
        SoundSource::AudioPlayer,
        ClipContent::Audio(AudioClip {
            generation: None,
            file_path: path.to_string_lossy().into_owned(),
            gain_db: 0.,
            trim_start_sec: 0.,
            fade_in_ms: 0.,
            fade_out_ms: 0.,
            source_window: None,
            warp: Some(warp),
        }),
    );
    let pcm = render(&store.current_state(), false, 0., 4.);
    let target = 220. * 2f64.powf(3. / 12.);
    for (expected, start) in [(0.3, 0usize), (1.6, 24000usize)] {
        let onset = pcm[start..].iter().position(|x| x.abs() > 0.04).unwrap() + start;
        assert!(
            (onset as f64 / f64::from(RATE) - expected).abs() < 0.045,
            "burst at {onset}"
        );
        assert!((hz(&pcm, onset + 2000, 6000) - target).abs() < 5.);
    }
    store
        .apply_command(Command::SplitClip {
            track_id,
            clip_id,
            split_beat: 2.,
            right_clip_id: ClipId::new(),
        })
        .unwrap();
    let blobs = humhum_state::BlobStore::new();
    let package = tmp.path().join("warp");
    save_project_dir(&store.current_state(), &blobs, &package).unwrap();
    std::fs::remove_file(path).unwrap();
    let (mut restored, _) = load_project_dir(&package).unwrap();
    restored.update_media_paths(|p| {
        assert!(p.starts_with("media/"));
        *p=package.join(&*p).display().to_string();
        Ok::<_,std::io::Error>(())
    }).unwrap();
    assert_eq!(pcm, render(&restored, true, 0., 4.));
    assert_eq!(pcm[24000..], render(&restored, false, 2., 4.));
}
