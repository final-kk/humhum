#[path = "fixtures/long_media.rs"]
mod fixtures;
#[path = "fixtures/seek.rs"]
mod seek_probe;
use fixtures::{pcm_fixture, project};
use humhum_audio::{AudioAssetCache, AudioGraphExecutor, MAX_BLOCK_SIZE, TransportCursor};
use humhum_schema::RealtimeMeterFrame;
use std::time::Instant;

#[test]
fn two_missing_tracks_count_one_render_block_on_every_invocation_including_repeated_seeks() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("unprimed.wav");
    pcm_fixture(&path, 48_000 * 12, 3);
    let graph =
        humhum_compiler::compile(&project(&[path.clone(), path], 12), 1, &Default::default())
            .unwrap();
    let assets = AudioAssetCache::default()
        .prepare_offline(&graph.audio_clips, 48_000)
        .unwrap();
    let mut executor = AudioGraphExecutor::prepare(&graph, None, true).unwrap();
    let mut cursor = TransportCursor {
        is_playing: true,
        ..Default::default()
    };
    let (mut left, mut right) = ([0.0; 128], [0.0; 128]);
    let mut meter = RealtimeMeterFrame::default();
    for (invocation, start) in [480_000, 480_128, 480_128].into_iter().enumerate() {
        cursor.sample_pos = start;
        executor.process_block(
            &graph,
            &assets,
            &mut cursor,
            &mut left,
            &mut right,
            &mut meter,
        );
        let stats = assets.streaming_stats().unwrap();
        assert_eq!(stats.missing_frames, (invocation as u64 + 1) * 2 * 128);
        assert_eq!(stats.missing_render_blocks, invocation as u64 + 1);
    }
}

#[test]
fn long_media_seek_and_rate_conversion_match_resident_reference_at_page_boundaries() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("source.wav");
    pcm_fixture(&path, 48_000 * 9, 7);
    let mut state = project(std::slice::from_ref(&path), 9);
    state.global.sample_rate = 44_100;
    let plan = humhum_compiler::compile(&state, 1, &Default::default()).unwrap();
    let assets = AudioAssetCache::default()
        .prepare_offline(&plan.audio_clips, 44_100)
        .unwrap();
    let reference = humhum_audio::assets::load_audio_stereo(&path, Some(44_100)).unwrap();
    let mut exec = AudioGraphExecutor::prepare(&plan, None, true).unwrap();
    let mut meter = RealtimeMeterFrame::default();
    let mut cursor = TransportCursor {
        is_playing: true,
        ..Default::default()
    };
    let mut gain = None;
    for start in [0, 16_380, 311_295, 80_000, 16_380] {
        let (mut left, mut right) = ([0.; 128], [0.; 128]);
        cursor.sample_pos = start;
        assets.prime(start).unwrap();
        exec.process_block(
            &plan,
            &assets,
            &mut cursor,
            &mut left,
            &mut right,
            &mut meter,
        );
        let scale = *gain.get_or_insert_with(|| left[0] / reference.left[start as usize]);
        assert!(scale > 0.);
        for i in 0..128 {
            assert!((left[i] - reference.left[start as usize + i] * scale).abs() < 1e-6);
            assert!((right[i] - reference.right[start as usize + i] * scale).abs() < 1e-6);
        }
    }
    let stats = assets.streaming_stats().unwrap();
    assert_eq!(stats.missing_frames, 0);
    assert!(stats.buffered_bytes <= 4 * 16_384 * 8);
}

#[test]
#[ignore = "writes 12.44 GB of unique fixture files and renders the entire 30-minute arrangement"]
fn twenty_four_stereo_tracks_for_thirty_minutes() {
    let directory = tempfile::tempdir().unwrap();
    let frames = 48_000 * 30 * 60;
    let files: Vec<_> = (0..24)
        .map(|i| {
            let path = directory.path().join(format!("track-{i}.wav"));
            pcm_fixture(&path, frames, i);
            path
        })
        .collect();
    let state = project(&files, 1800);
    let plan = humhum_compiler::compile(&state, 1, &Default::default()).unwrap();
    let assets = AudioAssetCache::default()
        .prepare_offline(&plan.audio_clips, 48_000)
        .unwrap();
    let mut exec = AudioGraphExecutor::prepare(&plan, None, true).unwrap();
    let mut cursor = TransportCursor {
        is_playing: true,
        ..Default::default()
    };
    let mut meter = RealtimeMeterFrame::default();
    let (mut left, mut right) = ([0.; MAX_BLOCK_SIZE], [0.; MAX_BLOCK_SIZE]);
    let mut max_bytes = 0;
    let mut measured_pages = 0;
    let mut peak = 0.0_f32;
    let start = Instant::now();
    while cursor.sample_pos < u64::from(frames) {
        let count = ((u64::from(frames) - cursor.sample_pos) as usize).min(MAX_BLOCK_SIZE);
        assets.prime(cursor.sample_pos).unwrap();
        exec.process_block(
            &plan,
            &assets,
            &mut cursor,
            &mut left[..count],
            &mut right[..count],
            &mut meter,
        );
        peak = peak.max(meter.master_peak_l);
        if cursor.sample_pos / 16_384 != measured_pages {
            measured_pages = cursor.sample_pos / 16_384;
            max_bytes = max_bytes.max(assets.streaming_stats().unwrap().buffered_bytes);
        }
    }
    let stats = assets.streaming_stats().unwrap();
    eprintln!(
        "24 x 1800s stereo PCM24 48kHz: frames={frames} source_bytes={} cache_peak={} page_reads={} missing={} wall={:.2}s peak={peak}",
        u64::from(frames) * 24 * 6,
        max_bytes,
        stats.pages_read,
        stats.missing_frames,
        start.elapsed().as_secs_f64()
    );
    assert!(peak > 0.001 && peak.is_finite());
    assert_eq!(stats.missing_frames, 0);
    assert!(max_bytes <= 24 * 4 * 16_384 * 8);
}

#[test]
#[ignore = "creates 24 unique streaming tracks, seeks 31 times and plays across three loop boundaries"]
fn short_realtime_multitrack_seek_and_loop() {
    use humhum_audio::RealtimeAudioEngine;
    use humhum_schema::{BeatRange, TransportCommand};
    use std::{sync::Arc, thread, time::Duration};
    let directory = tempfile::tempdir().unwrap();
    let existing = std::env::var_os("HUMHUM_REALTIME_FIXTURE_DIR").map(std::path::PathBuf::from);
    let files = (0..24)
        .map(|i| {
            let dir = existing.as_deref().unwrap_or(directory.path());
            let path = dir.join(format!("track-{i}.wav"));
            if existing.is_none() {
                pcm_fixture(&path, 48_000 * 90, i);
            }
            path
        })
        .collect::<Vec<_>>();
    let graph =
        Arc::new(humhum_compiler::compile(&project(&files, 90), 1, &Default::default()).unwrap());
    let assets = Arc::new(
        AudioAssetCache::default()
            .prepare_snapshot(&graph.audio_clips, 48_000)
            .unwrap(),
    );
    let engine = RealtimeAudioEngine::start(graph, assets.clone(), true).unwrap();
    engine.send_transport(TransportCommand::Play).unwrap();
    let (control, meter) = seek_probe::timed_seeks(&engine, 85);
    engine
        .send_transport(TransportCommand::Seek { beat: 9. })
        .unwrap();
    engine
        .send_transport(TransportCommand::SetLoop {
            enabled: true,
            range: Some(BeatRange {
                start_beat: 8.,
                end_beat: 10.,
            }),
        })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut previous = 4.5;
    let mut wraps = 0;
    while wraps < 3 {
        assert!(
            Instant::now() < deadline,
            "did not cross three loop boundaries"
        );
        if let Some(frame) = engine
            .poll_latest_telemetry()
            .filter(|f| f.transport.loop_enabled)
        {
            let now = frame.transport.playhead_sec;
            if now < previous && (4.0..4.2).contains(&now) && previous > 4.8 {
                assert!(frame.master_peak_l > 1e-6);
                wraps += 1;
            }
            previous = now;
        }
        thread::sleep(Duration::from_millis(1));
    }
    let stats = assets.streaming_stats().unwrap();
    eprintln!(
        "short RT: 24 tracks; 31 seeks control_p50_us={} p95_us={} max_us={} to_non_silent_meter_p50_us={} p95_us={} max_us={}; loop_wraps={wraps} missing_source_frames={} missing_render_blocks={} peak_cache_bytes={} max_refill_us={}",
        control[15],
        control[29],
        control[30],
        meter[15],
        meter[29],
        meter[30],
        stats.missing_frames,
        stats.missing_render_blocks,
        stats.peak_buffered_bytes,
        stats.max_refill_us
    );
    assert!(stats.error.is_none() && stats.missing_frames == 0 && stats.missing_render_blocks == 0);
}
