#![cfg(windows)]
#[path = "fixtures/long_media.rs"]
mod fixtures;
#[path = "fixtures/seek.rs"]
mod seek_probe;
use fixtures::{pcm_fixture, project};
use humhum_audio::AudioAssetCache;
use std::time::Instant;

fn peak_working_set() -> usize {
    use windows_sys::Win32::System::{
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::GetCurrentProcess,
    };
    let mut counters: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
    let len = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    counters.cb = len;
    let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, len) };
    assert_ne!(ok, 0);
    counters.PeakWorkingSetSize
}

#[test]
#[ignore = "writes 12.44 GB and plays 24 unique stereo tracks on the production real-time clock for 30 minutes"]
fn realtime_24_tracks_for_30_minutes_and_31_random_seeks() {
    use humhum_audio::RealtimeAudioEngine;
    use humhum_schema::TransportCommand;
    use std::{sync::Arc, thread, time::Duration};
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetPriorityClass, NORMAL_PRIORITY_CLASS, SetPriorityClass,
    };
    unsafe {
        let process = GetCurrentProcess();
        assert_ne!(SetPriorityClass(process, NORMAL_PRIORITY_CLASS), 0);
        assert_eq!(GetPriorityClass(process), NORMAL_PRIORITY_CLASS);
    }
    eprintln!(
        "headless streaming QA: pid={} Windows priority class Normal",
        std::process::id()
    );
    let directory = tempfile::tempdir().unwrap();
    let frames = 48_000 * 1800;
    let source_dir = std::env::var_os("HUMHUM_REALTIME_FIXTURE_DIR").map(std::path::PathBuf::from);
    let files = (0..24)
        .map(|i| {
            let path = directory.path().join(format!("track-{i}.wav"));
            if let Some(dir) = &source_dir {
                let source = dir.join(format!("track-{i}.wav"));
                assert_eq!(source.metadata().unwrap().len(), 44 + u64::from(frames) * 6);
                std::fs::hard_link(source, &path).unwrap();
            } else {
                pcm_fixture(&path, frames, i);
            }
            path
        })
        .collect::<Vec<_>>();
    let state = project(&files, 1800);
    let graph = Arc::new(humhum_compiler::compile(&state, 1, &Default::default()).unwrap());
    let assets = Arc::new(
        AudioAssetCache::default()
            .prepare_snapshot(&graph.audio_clips, 48_000)
            .unwrap(),
    );
    let engine = RealtimeAudioEngine::start(graph, assets.clone(), true).unwrap();
    let start = Instant::now();
    engine.send_transport(TransportCommand::Play).unwrap();
    let mut last = 0.0;
    let mut cache_peak = 0;
    let mut checkpoints = 0;
    let mut silent_frames = 0_u64;
    let mut observed = 0_u64;
    let mut xruns = 0;
    let mut continuous_peak = 0.0_f32;
    while last < 1800.0 {
        assert!(
            start.elapsed().as_secs() < 3600,
            "transport stalled at {last}"
        );
        if let Some(frame) = engine
            .poll_latest_telemetry()
            .filter(|f| f.transport.is_playing)
        {
            assert!(frame.transport.playhead_sec >= last);
            last = frame.transport.playhead_sec;
            if last < 1800.0 {
                observed += 1;
                if frame.master_peak_l < 1e-7 {
                    silent_frames += 1;
                }
                continuous_peak = continuous_peak.max(frame.master_peak_l);
            }
            xruns = xruns.max(frame.xrun_count);
            let stats = assets.streaming_stats().unwrap();
            cache_peak = cache_peak.max(stats.peak_buffered_bytes);
            if last as u64 / 60 > checkpoints {
                checkpoints = last as u64 / 60;
                eprintln!(
                    "realtime checkpoint audio_sec={last:.3} wall_sec={:.3} cache_peak_bytes={cache_peak} peak_process_working_set_bytes={} missing_source_frames={} reported_xruns={xruns}",
                    start.elapsed().as_secs_f64(),
                    peak_working_set(),
                    stats.missing_frames
                );
                eprintln!(
                    "stream health: missing_render_blocks={} max_refill_us={} max_worker_idle_us={}",
                    stats.missing_render_blocks, stats.max_refill_us, stats.max_worker_idle_us
                );
            }
        }
        thread::sleep(Duration::from_millis(10));
    }
    let duration = start.elapsed();
    let continuous = assets.streaming_stats().unwrap();
    eprintln!(
        "continuous: tracks=24 pcm24_stereo_hz=48000 frames={frames} wall_sec={:.3} cache_peak_bytes={cache_peak} peak_process_working_set_bytes={} pages_read={} missing_source_frames={} headless_reported_xruns={xruns} observed_meter_frames={observed} silent_meter_frames={silent_frames} peak={continuous_peak}",
        duration.as_secs_f64(),
        peak_working_set(),
        continuous.pages_read,
        continuous.missing_frames
    );
    assert!(
        continuous.error.is_none()
            && continuous.missing_frames == 0
            && continuous_peak > 0.001
            && silent_frames == 0
    );
    assert!(continuous.peak_buffered_bytes <= 256 * 1024 * 1024);
    let (seek_prepare, seek_to_meter) = seek_probe::timed_seeks(&engine, 1750);
    let final_stats = assets.streaming_stats().unwrap();
    cache_peak = cache_peak.max(final_stats.peak_buffered_bytes);
    eprintln!(
        "31 deterministic random seeks: control_prefetch_p50_us={} p95_us={} max_us={} send_to_first_non_silent_60hz_meter_p50_us={} p95_us={} max_us={} cache_peak_bytes={cache_peak} peak_process_working_set_bytes={} missing_source_frames={} wall_sec={:.3}",
        seek_prepare[15],
        seek_prepare[29],
        seek_prepare[30],
        seek_to_meter[15],
        seek_to_meter[29],
        seek_to_meter[30],
        peak_working_set(),
        final_stats.missing_frames,
        start.elapsed().as_secs_f64()
    );
    assert!(final_stats.error.is_none() && final_stats.missing_frames == 0);
    assert!(cache_peak <= 256 * 1024 * 1024 + 24 * 4 * 16_384 * 8);
}
