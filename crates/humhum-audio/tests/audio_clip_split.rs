use humhum_audio::{AudioGraphExecutor, TransportCursor, assets::AudioAssetCache};
use humhum_compiler::compile;
use humhum_schema::{
    AudioClip, Clip, ClipContent, ClipId, Command, ProjectState, RealtimeMeterFrame, SoundSource,
    TempoPoint, TrackId, TrackKind,
};
use humhum_state::ProjectStore;

fn render(state: &ProjectState, rate: u32) -> Vec<[f32; 2]> {
    let mut state = state.clone();
    state.global.sample_rate = rate;
    let plan = compile(&state, 1, &Default::default()).unwrap();
    let assets = AudioAssetCache::default()
        .prepare_snapshot(&plan.audio_clips, rate)
        .unwrap();
    let mut graph = AudioGraphExecutor::prepare(&plan, None, false).unwrap();
    let mut cursor = TransportCursor {
        is_playing: true,
        ..Default::default()
    };
    let mut meter = RealtimeMeterFrame::default();
    let mut pcm = Vec::new();
    while cursor.sample_pos < plan.tempo_map.beat_to_sample(0.9) {
        let (mut left, mut right) = ([0.0; 193], [0.0; 193]);
        graph.process_block(
            &plan,
            &assets,
            &mut cursor,
            &mut left,
            &mut right,
            &mut meter,
        );
        pcm.extend(left.into_iter().zip(right).map(|(l, r)| [l, r]));
    }
    pcm
}

#[test]
fn cuts_preserve_source_frames_and_overlapping_fades_at_every_render_rate() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source.wav");
    let mut writer = hound::WavWriter::create(
        &source,
        hound::WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        },
    )
    .unwrap();
    for frame in 0..48_000 {
        writer
            .write_sample(((frame % 97) as f32 - 48.0) / 100.0)
            .unwrap();
    }
    writer.finalize().unwrap();
    let mut state = ProjectState::new("Two cuts inside overlapping fades");
    state.global.loop_region = None;
    state.global.tempo_map = vec![
        TempoPoint {
            beat: 0.0,
            bpm: 127.3,
        },
        TempoPoint {
            beat: 0.35791,
            bpm: 97.7,
        },
    ];
    state.master.dsp_chain.clear();
    let mut track = humhum_state::create_demo_project().tracks.remove(0);
    let track_id = TrackId::new();
    let clip_id = ClipId::new();
    track.id = track_id;
    track.kind = TrackKind::Audio;
    track.source = SoundSource::AudioPlayer;
    track.profile_id = None;
    track.mixer = Default::default();
    track.dsp_chain.clear();
    track.sends.clear();
    track.clips = vec![Clip {
        id: clip_id,
        name: "Source".into(),
        start_beat: 0.09327,
        duration_beats: 0.71319,
        muted: false,
        content: ClipContent::Audio(AudioClip {
            generation: None,
            warp: None,
            file_path: source.to_string_lossy().into_owned(),
            trim_start_sec: 0.012345,
            gain_db: -2.7,
            fade_in_ms: 330.1,
            fade_out_ms: 295.3,
            source_window: None,
        }),
    }];
    state.tracks.push(track);
    let mut store = ProjectStore::new(state.clone());
    let first_right = ClipId::new();
    for (left, right, beat) in [
        (clip_id, first_right, 0.29513),
        (first_right, ClipId::new(), 0.48872),
    ] {
        store
            .apply_command(Command::SplitClip {
                track_id,
                clip_id: left,
                split_beat: beat,
                right_clip_id: right,
            })
            .unwrap();
    }
    let package = directory.path().join("split");
    store.save_to_dir(&package).unwrap();
    let restored = ProjectStore::load_from_dir(&package)
        .unwrap()
        .current_state();
    let mut restored=(*restored).clone();
    restored.update_media_paths(|p|{
        assert!(p.starts_with("history/assets/"));
        *p=package.join(&*p).display().to_string();
        Ok::<_,std::io::Error>(())
    }).unwrap();
    for rate in [44_100, 48_000, 96_000] {
        let expected = render(&state, rate);
        let actual = render(&restored, rate);
        assert!(expected.iter().any(|frame| frame[0].abs() > 0.05));
        assert_eq!(expected.len(), actual.len());
        let mismatch = expected
            .iter()
            .zip(actual)
            .position(|(before, after)| *before != after);
        assert_eq!(mismatch, None, "first changed PCM frame at {rate} Hz");
    }
    store.undo().unwrap();
    store.undo().unwrap();
    assert_eq!(store.current_state().tracks, state.tracks);
}
