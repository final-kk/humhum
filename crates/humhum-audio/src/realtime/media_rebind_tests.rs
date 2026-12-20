use super::*;
use humhum_compiler::{RawMidiKind, SampleMidiEvent};
use std::path::Path;

use super::media_fixture as fixture;

fn audio_plan(path: &Path) -> Arc<CompiledPlan> {
    let project = fixture::project(&[path.to_owned()], 12);
    Arc::new(humhum_compiler::compile(&project, 1, &Default::default()).unwrap())
}

fn assets(graph: &CompiledPlan) -> Arc<AudioAssetSnapshot> {
    Arc::new(
        crate::AudioAssetCache::default()
            .prepare_snapshot(&graph.audio_clips, graph.sample_rate)
            .unwrap(),
    )
}

#[test]
fn media_rebind_preserves_phrase_generation_live_resources_and_playhead() {
    let project = humhum_state::create_demo_project();
    let track = project.tracks[0].id;
    let initial = Arc::new(humhum_compiler::compile(&project, 1, &Default::default()).unwrap());
    let samples = Arc::new(AudioAssetSnapshot::default());
    let bridge = Arc::new(Vst3AudioBridge::with_isolated_slots(Vec::new()));
    let engine = RealtimeAudioEngine::start_with_vst3(
        initial.clone(),
        samples.clone(),
        true,
        Some(bridge.clone()),
    )
    .unwrap();
    let before = engine.plan_swap.load_full();
    let mut changed = (*initial).clone();
    changed.total_samples += 128;
    assert!(
        engine
            .rebind_media(&initial, Arc::new(changed), samples.clone())
            .is_err()
    );
    let mut executor = AudioGraphExecutor::prepare(&initial, Some(bridge.clone()), false).unwrap();
    let mut active = Some(before.clone());
    let mut cursor = TransportCursor {
        sample_pos: 12_345,
        ..Default::default()
    };
    let (mut sender, mut receiver) = rtrb::RingBuffer::new(8);
    let start = PhraseStart {
        id: 13,
        generation: before.generation,
        track_id: track,
        total_frames: 4096,
    };
    assert!(sender.push(RealtimeCommand::PhraseBegin(start)).is_ok());
    let event = SampleMidiEvent {
        sample_offset: 140,
        channel: 1,
        kind: RawMidiKind::NoteOn {
            pitch: 72,
            velocity: 0.9,
        },
    };
    assert!(sender.push(RealtimeCommand::PhraseEvent(13, event)).is_ok());
    drain_commands(&mut receiver, &mut cursor, &mut executor, &before);
    let (mut left, mut right) = ([0.0; 128], [0.0; 128]);
    let mut meter = RealtimeMeterFrame::default();
    executor.process_block(
        &initial,
        &samples,
        &mut cursor,
        &mut left,
        &mut right,
        &mut meter,
    );
    assert!(left.iter().all(|v| *v == 0.0));
    let replacement = Arc::new((*initial).clone());
    let receipt = engine
        .rebind_media(&initial, replacement.clone(), samples.clone())
        .unwrap();
    assert!(
        engine
            .rebind_media(&initial, replacement.clone(), samples.clone())
            .is_err()
    );
    let next = engine.plan_swap.load_full();
    assert_eq!(next.generation, before.generation);
    assert!(Arc::ptr_eq(&next.resources, &before.resources));
    assert!(Arc::ptr_eq(&next.capture_clock, &before.capture_clock));
    assert!(Arc::ptr_eq(next.vst3.as_ref().unwrap(), &bridge));
    assert_eq!(next.graph.pdc_report, before.graph.pdc_report);
    crate::rt_test_alloc::without_heap(|| {
        bind_audio_plan(&mut executor, &mut active, &next);
        drain_commands(&mut receiver, &mut cursor, &mut executor, &next);
    });
    assert_eq!(executor.phrase.current().unwrap().id, 13);
    executor.process_block(
        &replacement,
        &samples,
        &mut cursor,
        &mut left,
        &mut right,
        &mut meter,
    );
    assert!(left[12..].iter().any(|v| v.abs() > 1e-5));
    assert!(!cursor.is_playing);
    assert_eq!(cursor.sample_pos, 12_345);
    receipt.wait(Duration::from_secs(1)).unwrap();
}

#[test]
fn media_rebind_waits_for_old_stream_handles_and_keeps_the_running_custom_loop() {
    let temp = tempfile::tempdir().unwrap();
    let old_dir = temp.path().join("A");
    std::fs::create_dir(&old_dir).unwrap();
    let original = old_dir.join("stream.wav");
    fixture::pcm_fixture(&original, 12 * 48_000, 1);
    let second = temp.path().join("B.wav");
    let third = temp.path().join("C.wav");
    std::fs::copy(&original, &second).unwrap();
    std::fs::copy(&original, &third).unwrap();
    let a = audio_plan(&original);
    let pinned_reader = assets(&a);
    let engine = RealtimeAudioEngine::start(a.clone(), pinned_reader.clone(), true).unwrap();
    engine
        .send_transport(TransportCommand::Seek { beat: 18.0 })
        .unwrap();
    engine
        .send_transport(TransportCommand::SetLoop {
            enabled: true,
            range: Some(humhum_schema::BeatRange {
                start_beat: 18.0,
                end_beat: 18.5,
            }),
        })
        .unwrap();
    engine.send_transport(TransportCommand::Play).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while pinned_reader.stream_position() < 9 * 48_000 {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
    }
    let relocated = |path: &Path| {
        let mut graph = (*a).clone();
        graph.audio_clips[0].file_path = path.to_str().unwrap().into();
        Arc::new(graph)
    };
    let b = relocated(&second);
    let receipt = engine.rebind_media(&a, b.clone(), assets(&b)).unwrap();
    assert!(
        receipt.wait(Duration::from_millis(40)).is_err(),
        "old reader is still deliberately pinned"
    );
    let c = relocated(&third);
    let active = assets(&c);
    let final_receipt = engine.rebind_media(&b, c, active.clone()).unwrap();
    // The reaper may have already dropped A's plan, but A's own reader still exists.
    assert!(!final_receipt.complete());
    drop(pinned_reader);
    final_receipt.wait(Duration::from_secs(2)).unwrap();
    std::fs::rename(&old_dir, temp.path().join("MovedOriginal")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut wraps = 0;
    let mut previous = 9.0;
    while wraps < 2 {
        assert!(Instant::now() < deadline, "custom transport loop lost");
        if let Some(frame) = engine.poll_latest_telemetry() {
            assert!(frame.transport.is_playing && frame.transport.loop_enabled);
            assert!(frame.master_peak_l > 1e-5);
            let pos = frame.transport.playhead_sec;
            assert!((9.0..9.26).contains(&pos));
            if pos < previous {
                wraps += 1;
            }
            previous = pos;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(active.streaming_stats().unwrap().missing_frames, 0);
}
