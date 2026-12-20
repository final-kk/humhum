use crate::device::{input_device, select_host};
use cpal::traits::{DeviceTrait, StreamTrait};
use humhum_schema::TrackId;
use humhum_schema::device::{AudioInput, AudioSettings};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

#[cfg(test)]
mod routing_tests {
    use super::*;
    use humhum_schema::device::AudioInput;
    use humhum_schema::TrackId;

    #[test]
    fn dual_mono_capture_preserves_each_input_and_stereo_channel_order() {
        let folder = std::env::temp_dir().join(format!("humhum-input-test-{}", TrackId::new()));
        std::fs::create_dir(&folder).unwrap();
        let routes = [
            AudioInput::Mono { channel: 1 },
            AudioInput::Mono { channel: 2 },
            AudioInput::Stereo { left: 2, right: 1 },
        ].map(|input| {
            let track_id = TrackId::new();
            AudioCaptureFile { track_id, path: folder.join(format!("{track_id}.wav")), input }
        });
        let mut files = CaptureWriters::create(&routes, 48_000, 2).unwrap();
        for frame in [[0.25, -0.5], [0.75, 0.125]] {
            files.write_frame(&frame).unwrap();
        }
        files.finish().unwrap();
        for (route, expected) in routes.iter().zip([
            vec![0.25, 0.75], vec![-0.5, 0.125], vec![-0.5, 0.25, 0.125, 0.75],
        ]) {
            let mut wav = hound::WavReader::open(&route.path).unwrap();
            assert_eq!(wav.duration(), 2);
            assert_eq!(wav.samples::<f32>().collect::<Result<Vec<_>, _>>().unwrap(), expected);
            std::fs::remove_file(&route.path).unwrap();
        }
        assert!(CaptureWriters::create(&routes, 48_000, 1).is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }
}

#[derive(Clone, Copy)]
pub struct CapturedMidi {
    pub time_micros: u64,
    pub status: u8,
    pub key: u8,
    pub velocity: u8,
}

pub struct CapturedTake {
    pub audio: Vec<AudioCaptureFile>,
    pub audio_frames: u64,
    pub audio_rate: u32,
    pub midi: Vec<CapturedMidi>,
    pub elapsed: Duration,
}

pub struct AudioCaptureFile {
    pub track_id: TrackId,
    pub path: PathBuf,
    pub input: AudioInput,
}

struct CaptureWriter {
    writer: hound::WavWriter<std::io::BufWriter<std::fs::File>>,
    left: usize,
    right: Option<usize>,
}

struct CaptureWriters(Vec<CaptureWriter>);

impl CaptureWriters {
    fn create(routes: &[AudioCaptureFile], rate: u32, channels: u16) -> Result<Self, String> {
        let writers = routes.iter().map(|route| {
            let (left, right) = route.input.channels(channels)
                .map_err(|error| format!("Track {}: {error}", route.track_id))?;
            let mut spec = crate::offline::wav_spec(rate, true);
            spec.channels = if right.is_some() { 2 } else { 1 };
            let writer = hound::WavWriter::create(&route.path, spec).map_err(|error| error.to_string())?;
            Ok(CaptureWriter { writer, left, right })
        }).collect::<Result<Vec<_>, String>>()?;
        Ok(Self(writers))
    }

    fn write_frame(&mut self, frame: &[f32]) -> Result<(), String> {
        for route in &mut self.0 {
            let write = |writer: &mut hound::WavWriter<_>, index| {
                let value = *frame.get(index).ok_or("Input channel layout changed during capture")?;
                writer.write_sample::<f32>(value).map_err(|error| error.to_string())
            };
            write(&mut route.writer, route.left)?;
            if let Some(right) = route.right { write(&mut route.writer, right)?; }
        }
        Ok(())
    }

    fn finish(self) -> Result<(), String> {
        for route in self.0 { route.writer.finalize().map_err(|error| error.to_string())?; }
        Ok(())
    }
}

mod session;
pub use session::Recorder;

#[derive(Clone)]
struct CaptureFlags {
    stop: Arc<AtomicBool>,
    clock: Arc<CaptureClock>,
}

impl CaptureFlags {
    fn duration(&self) -> Duration {
        Duration::from_micros(self.clock.elapsed_micros().saturating_sub(self.clock.began_at.load(Ordering::Acquire)))
    }
}

// One atomic order defines when a callback is admitted and when Finish closes the take.
// The high bits identify one pending transport start, low bits count admitted writers.
const WRITER_STEP: u64 = 2;
const TICKET_SHIFT: u32 = 16;
const WRITERS_MASK: u64 = (1 << TICKET_SHIFT) - 2;

struct InputBlock<'a> {
    clock: &'a CaptureClock,
    recording: bool,
}

impl Drop for InputBlock<'_> {
    fn drop(&mut self) {
        if self.recording { self.clock.state.fetch_sub(WRITER_STEP, Ordering::Release); }
    }
}

pub struct CaptureClock {
    origin: Instant,
    generation: AtomicU64,
    state: AtomicU64,
    observed: AtomicU64,
    began_at: AtomicU64,
}

impl Default for CaptureClock {
    fn default() -> Self {
        Self { origin: Instant::now(), generation: AtomicU64::default(), state: AtomicU64::default(),
            observed: AtomicU64::default(), began_at: AtomicU64::default() }
    }
}

impl CaptureClock {
    fn elapsed_micros(&self) -> u64 { self.origin.elapsed().as_micros() as u64 }
    fn observe(&self) { self.observed.store(self.elapsed_micros(), Ordering::Release); }
    fn reserve(&self) -> u64 {
        let ticket = self.generation.fetch_add(1, Ordering::Relaxed).wrapping_add(1) << TICKET_SHIFT;
        self.observe();
        self.state.store(ticket, Ordering::Release);
        ticket
    }
    pub(crate) fn begin(&self, ticket: u64) -> bool {
        if self.state.load(Ordering::Acquire) != ticket { return false; }
        // The device owner updates a monotonic timestamp off the real-time thread.
        self.began_at.store(self.observed.load(Ordering::Acquire), Ordering::Release);
        self.state.compare_exchange(ticket, ticket | 1, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
    fn input_block(&self) -> InputBlock<'_> {
        let recording = self.state.try_update(Ordering::AcqRel, Ordering::Acquire, |state| {
            if state & 1 == 0 || state & WRITERS_MASK == WRITERS_MASK { None } else { Some(state + WRITER_STEP) }
        }).is_ok();
        InputBlock { clock: self, recording }
    }

    fn close(&self) -> (bool, Duration) {
        let previous = self.state.fetch_and(WRITERS_MASK, Ordering::AcqRel);
        let running = previous & 1 != 0;
        let elapsed = if running { self.elapsed_micros().saturating_sub(self.began_at.load(Ordering::Acquire)) } else { 0 };
        (running, Duration::from_micros(elapsed))
    }

    fn cancel_pending_start(&self) {
        let pending = self.state.load(Ordering::Acquire);
        if pending != 0 && pending & (WRITERS_MASK | 1) == 0 {
            let _ = self.state.compare_exchange(pending, 0, Ordering::AcqRel, Ordering::Acquire);
        }
    }

    fn publishing(&self) -> bool { self.state.load(Ordering::Acquire) & WRITERS_MASK != 0 }
    pub(crate) fn is_recording(&self) -> bool { self.state.load(Ordering::Acquire) & 1 != 0 }
    #[cfg(any(windows, test))]
    fn running(&self) -> bool { self.is_recording() }
}

#[derive(Clone, Copy)]
pub struct RecordPlayback {
    pub start_beat: f64,
    pub cycle: Option<humhum_schema::BeatRange>,
    pub count_clicks: u32,
    pub click_period_samples: u32,
    pub clicks_per_bar: u8,
}

#[derive(Clone, Copy, Default)]
struct InputSample { value: f32, recording: bool }

#[derive(Clone, Copy)]
struct InputMidi { message: CapturedMidi, recording: bool }

fn open_input(
    settings: &AudioSettings,
    sender: rtrb::Producer<InputSample>,
    flags: CaptureFlags,
    overflow: Arc<AtomicBool>,
) -> Result<(cpal::Stream, u32, u16), String> {
    let host = select_host(settings.backend)?;
    let input = input_device(&host, settings.input_device.as_deref())?;
    let default = input.default_input_config().map_err(|error| error.to_string())?;
    let supported = match settings.sample_rate {
        Some(rate) if rate != default.sample_rate() => input.supported_input_configs().map_err(|error| error.to_string())?
            .filter(|range| range.min_sample_rate() <= rate && rate <= range.max_sample_rate())
            .max_by_key(|range| (range.channels(), range.sample_format() == default.sample_format()))
            .map(|config| config.with_sample_rate(rate))
            .ok_or_else(|| format!("Selected input does not support {rate} Hz"))?,
        _ => default,
    };
    let format = supported.sample_format();
    let config = supported.config();
    let rate = config.sample_rate;
    let stream = match format {
        cpal::SampleFormat::F32 => build_input::<f32>(&input, config, sender, flags, overflow),
        cpal::SampleFormat::I16 => build_input::<i16>(&input, config, sender, flags, overflow),
        cpal::SampleFormat::I32 => build_input::<i32>(&input, config, sender, flags, overflow),
        cpal::SampleFormat::I24 => build_input::<cpal::I24>(&input, config, sender, flags, overflow),
        cpal::SampleFormat::U16 => build_input::<u16>(&input, config, sender, flags, overflow),
        other => return Err(format!("Unsupported capture format: {other:?}")),
    }?;
    stream.play().map_err(|error| error.to_string())?;
    Ok((stream, rate, config.channels))
}

fn build_input<T: cpal::SizedSample + cpal::Sample>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut sender: rtrb::Producer<InputSample>,
    flags: CaptureFlags,
    overflow: Arc<AtomicBool>,
) -> Result<cpal::Stream, String>
where f32: cpal::FromSample<T> {
    let channels = config.channels.max(1) as usize;
    let overrun = Arc::clone(&overflow);
    device.build_input_stream(config, move |data: &[T], _| {
        if flags.stop.load(Ordering::Acquire) { return; }
        let block = flags.clock.input_block();
        for frame in data.chunks_exact(channels) {
            if sender.slots() < channels {
                overrun.store(true, Ordering::Relaxed);
                break;
            }
            for sample in frame { let _ = sender.push(InputSample { value: sample.to_sample::<f32>(), recording: block.recording }); }
        }
    }, move |_| overflow.store(true, Ordering::Relaxed), None).map_err(|error| error.to_string())
}

fn open_midi(
    settings: &AudioSettings,
    sender: rtrb::Producer<InputMidi>,
    flags: CaptureFlags,
    overflow: Arc<AtomicBool>,
) -> Result<midir::MidiInputConnection<rtrb::Producer<InputMidi>>, String> {
    let midi = midir::MidiInput::new("humhum MIDI recording").map_err(|error| error.to_string())?;
    let selected = midi.ports().into_iter().find(|port| settings.midi_device.as_ref().is_none_or(|id| port.id() == *id))
        .ok_or("No selected MIDI input is available")?;
    midi.connect(&selected, "humhum", move |_, data, sender| {
        if flags.stop.load(Ordering::Acquire) { return; }
        let block = flags.clock.input_block();
        let message = match data {
            [status, key, value] if matches!(status & 0xf0, 0x80 | 0x90 | 0xa0 | 0xb0 | 0xe0) => Some((*status, *key, *value)),
            [status, key] if matches!(status & 0xf0, 0xc0 | 0xd0) => Some((*status, *key, 0)),
            _ => None,
        };
        if let Some((status, key, velocity)) = message {
            let event = CapturedMidi { time_micros: flags.duration().as_micros() as u64, status, key, velocity };
            if sender.push(InputMidi { message: event, recording: block.recording }).is_err() { overflow.store(true, Ordering::Relaxed); }
        }
    }, sender).map_err(|error| error.to_string())
}
