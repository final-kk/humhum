use humhum_audio::RealtimeAudioEngine;
use humhum_schema::TransportCommand;
use std::{
    thread,
    time::{Duration, Instant},
};

pub fn timed_seeks(engine: &RealtimeAudioEngine, range_secs: u32) -> (Vec<u128>, Vec<u128>) {
    let mut seek_to_meter = Vec::new();
    let mut seek_prepare = Vec::new();
    let mut rng = 0x23dbab3a_u32;
    let mut previous = range_secs + 1;
    for _ in 0..31 {
        rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
        let mut target = (rng % range_secs) + 1;
        if target.abs_diff(previous) < 8 {
            target = (target + range_secs * 4 / 9) % range_secs + 1;
        }
        previous = target;
        let tick = Instant::now();
        engine
            .send_transport(TransportCommand::Seek {
                beat: f64::from(target) * 2.0,
            })
            .unwrap();
        seek_prepare.push(tick.elapsed().as_micros());
        loop {
            if let Some(frame) = engine.poll_latest_telemetry() {
                let offset = frame.transport.playhead_sec - f64::from(target);
                if (0.0..2.0).contains(&offset) && frame.master_peak_l > 1e-6 {
                    break;
                }
            }
            assert!(
                tick.elapsed() < Duration::from_secs(2),
                "seek to {target}s timed out"
            );
            thread::sleep(Duration::from_millis(1));
        }
        seek_to_meter.push(tick.elapsed().as_micros());
    }
    seek_prepare.sort_unstable();
    seek_to_meter.sort_unstable();
    (seek_prepare, seek_to_meter)
}
