use crate::{MonitorHandle, MonitorIngress};
use humhum_schema::TrackId;
use humhum_schema::device::TrackInput;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

/// Owned exclusively by the capture thread. Samples reach the graph before
/// any recording calibration, trimming or file encoding.
pub struct CaptureMonitor {
    ingress: MonitorIngress,
    audio: Vec<MonitorRoute>,
    midi: Vec<(TrackId, Option<u8>)>,
    meter_frames: u32,
    meter_period: u32,
}

struct MonitorRoute {
    id: TrackId,
    input: humhum_schema::device::AudioInput,
    left: usize,
    right: Option<usize>,
    peak: Arc<AtomicU32>,
    peak_in_window: f32,
}

#[derive(Clone)]
pub struct CaptureMonitorStatus {
    pub handle: MonitorHandle,
    meters: Vec<(TrackId, Arc<AtomicU32>)>,
}

impl CaptureMonitorStatus {
    pub fn input_peaks(&self) -> Vec<(TrackId, f32)> {
        self.meters
            .iter()
            .map(|(id, peak)| (*id, f32::from_bits(peak.load(Ordering::Relaxed))))
            .collect()
    }
}

impl CaptureMonitor {
    pub fn new(
        ingress: MonitorIngress,
        routes: &[(TrackId, TrackInput)],
    ) -> (Self, CaptureMonitorStatus) {
        let mut audio = Vec::new();
        let mut midi = Vec::new();
        let mut meters = Vec::new();
        for &(id, input) in routes {
            match input {
                TrackInput::Audio { channels } => {
                    let peak = Arc::new(AtomicU32::new(0));
                    meters.push((id, Arc::clone(&peak)));
                    audio.push(MonitorRoute {
                        id,
                        input: channels,
                        left: 0,
                        right: None,
                        peak,
                        peak_in_window: 0.0,
                    });
                }
                TrackInput::Midi { channel } => midi.push((id, channel)),
            }
        }
        let handle = ingress.handle();
        let meter_period = (ingress.sample_rate() / 25).max(1);
        (
            Self {
                ingress,
                audio,
                midi,
                meter_frames: 0,
                meter_period,
            },
            CaptureMonitorStatus { handle, meters },
        )
    }

    pub(crate) fn wants_audio(&self) -> bool {
        !self.audio.is_empty()
    }
    pub(crate) fn wants_midi(&self) -> bool {
        !self.midi.is_empty()
    }

    pub(crate) fn prepare(
        &mut self,
        rate: u32,
        channels: u16,
        midi_open: bool,
    ) -> Result<(), String> {
        if self.wants_midi() && !midi_open {
            return Err("The active capture session has no MIDI input".into());
        }
        if self.wants_audio() && rate != self.ingress.sample_rate() {
            return Err(format!(
                "Input runs at {rate} Hz and monitoring output at {} Hz",
                self.ingress.sample_rate()
            ));
        }
        for route in &mut self.audio {
            (route.left, route.right) = route
                .input
                .channels(channels)
                .map_err(|error| format!("Track {}: {error}", route.id))?;
        }
        Ok(())
    }

    pub(crate) fn audio_frame(&mut self, frame: &[f32]) {
        self.meter_frames += 1;
        let publish = self.meter_frames >= self.meter_period;
        if publish {
            self.meter_frames = 0;
        }
        for route in &mut self.audio {
            let Some(&l) = frame.get(route.left) else {
                continue;
            };
            let r = route
                .right
                .and_then(|index| frame.get(index).copied())
                .unwrap_or(l);
            route.peak_in_window = route.peak_in_window.max(l.abs()).max(r.abs());
            if publish {
                route
                    .peak
                    .store(route.peak_in_window.to_bits(), Ordering::Relaxed);
                route.peak_in_window = 0.0;
            }
            self.ingress.push_audio(route.id, [l, r]);
        }
    }

    pub(crate) fn midi_message(&mut self, message: [u8; 3]) {
        for &(id, channel) in &self.midi {
            if channel.is_none_or(|channel| channel == (message[0] & 15) + 1) {
                self.ingress.push_midi(id, message);
            }
        }
    }
}
