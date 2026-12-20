use super::*;
use crate::recording_monitor::CaptureMonitor;
use std::sync::{Mutex, mpsc};
use std::thread::JoinHandle;

type Reply<T> = mpsc::Sender<Result<T, String>>;

enum Request {
    CheckMonitor(Vec<(TrackId, AudioInput)>, bool, u32, Reply<()>),
    Prepare(Vec<AudioCaptureFile>, bool, Reply<()>),
    Monitor(Option<CaptureMonitor>, Reply<()>),
    Finish(Reply<CapturedTake>),
}

/// A single device owner serves both input monitoring and consecutive takes.
/// The capture callback only tags/enqueues input. Disk and graph fan-out run on its consumer.
pub struct Recorder {
    requests: mpsc::Sender<Request>,
    flags: CaptureFlags,
    failure: Arc<Mutex<Option<String>>>,
    owner: Option<JoinHandle<()>>,
}

impl Recorder {
    pub fn open(settings: AudioSettings, clock: Arc<CaptureClock>, #[cfg(windows)] asio: Option<crate::asio::CaptureEndpoint>) -> Result<Self, String> {
        let flags = CaptureFlags { stop: Arc::new(AtomicBool::new(false)), clock };
        let (requests, rx) = mpsc::channel();
        let failure = Arc::new(Mutex::new(None));
        let worker_failure = Arc::clone(&failure);
        let shared = flags.clone();
        let owner = std::thread::Builder::new().name("humhum-capture".into()).spawn(move || {
            let mut device = Device::new(settings, shared, #[cfg(windows)] asio);
            if let Err(error) = device.run(&rx)
                && let Ok(mut last) = worker_failure.lock() { *last = Some(error); }
        }).map_err(|error| error.to_string())?;
        Ok(Self { requests, flags, owner: Some(owner), failure })
    }

    fn request<T>(&self, make: impl FnOnce(Reply<T>) -> Request) -> Result<T, String> {
        let (reply, result) = mpsc::channel();
        self.requests.send(make(reply)).map_err(|_| self.failure().unwrap_or_else(|| "Capture worker disconnected".into()))?;
        result.recv().map_err(|_| self.failure().unwrap_or_else(|| "Capture stopped before completing request".into()))?
    }

    pub fn failure(&self) -> Option<String> { self.failure.lock().ok().and_then(|value| value.clone()) }

    pub fn prepare_take(&self, files: Vec<AudioCaptureFile>, midi: bool) -> Result<(), String> {
        self.request(|reply| Request::Prepare(files, midi, reply))
    }

    pub fn start(&self, engine: &crate::AudioEngineSlot, playback: RecordPlayback) -> Result<(), crate::AudioError> {
        engine.begin_record(self.flags.clock.reserve(), playback)
    }

    pub fn set_monitor(&self, monitor: Option<CaptureMonitor>) -> Result<(), String> {
        self.request(|reply| Request::Monitor(monitor, reply))
    }

    pub fn check_monitor(&self, audio: Vec<(TrackId, AudioInput)>, midi: bool, output_rate: u32) -> Result<(), String> {
        self.request(|reply| Request::CheckMonitor(audio, midi, output_rate, reply))
    }

    pub fn finish(&self) -> Result<CapturedTake, String> {
        self.flags.clock.cancel_pending_start();
        self.request(Request::Finish)
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.flags.clock.close();
        self.flags.stop.store(true, Ordering::Release);
        if let Some(owner) = self.owner.take() { let _ = owner.join(); }
    }
}

struct Take {
    files: Vec<AudioCaptureFile>,
    writers: CaptureWriters,
    frames: u64,
    midi_enabled: bool,
    events: Vec<CapturedMidi>,
}

#[derive(Default)]
struct Sink {
    monitor: Option<CaptureMonitor>,
    take: Option<Take>,
}

impl Sink {
    fn audio(&mut self, frame: &[f32], recording: bool) -> Result<(), String> {
        if let Some(monitor) = &mut self.monitor { monitor.audio_frame(frame); }
        if recording && let Some(take) = &mut self.take {
            take.writers.write_frame(frame)?;
            take.frames += 1;
        }
        Ok(())
    }

    fn midi(&mut self, input: InputMidi) {
        let event = input.message;
        if let Some(monitor) = &mut self.monitor { monitor.midi_message([event.status, event.key, event.velocity]); }
        if input.recording && let Some(take) = &mut self.take && take.midi_enabled { take.events.push(event); }
    }
}

struct Device {
    settings: AudioSettings,
    flags: CaptureFlags,
    overflow: Arc<AtomicBool>,
    stream: Option<cpal::Stream>,
    midi: Option<midir::MidiInputConnection<rtrb::Producer<InputMidi>>>,
    samples: Option<rtrb::Consumer<InputSample>>,
    events: Option<rtrb::Consumer<InputMidi>>,
    frame: Vec<InputSample>,
    decoded: Vec<f32>,
    rate: u32,
    channels: u16,
    #[cfg(windows)]
    asio: Option<crate::asio::CaptureEndpoint>,
    #[cfg(windows)]
    native: Option<crate::asio::Capture>,
    #[cfg(windows)]
    exclusive: Option<crate::wasapi_output::ExclusiveInput>,
}

impl Device {
    fn new(settings: AudioSettings, flags: CaptureFlags, #[cfg(windows)] asio: Option<crate::asio::CaptureEndpoint>) -> Self {
        Self { settings, flags, overflow: Arc::new(AtomicBool::new(false)), stream: None, midi: None,
            samples: None, events: None, frame: vec![], decoded: vec![], rate: 0, channels: 0,
            #[cfg(windows)] asio, #[cfg(windows)] native: None, #[cfg(windows)] exclusive: None }
    }

    fn open_audio(&mut self) -> Result<(u32, u16), String> {
        #[cfg(windows)]
        match self.settings.backend {
            humhum_schema::device::AudioBackend::Asio => {
                let source = self.asio.clone().ok_or("The selected ASIO device exposes no input channels")?.open()?;
                let format = (source.rate(), source.channels());
                source.set_running(true);
                self.native = Some(source);
                return Ok(format);
            }
            humhum_schema::device::AudioBackend::WasapiExclusive => {
                let source = crate::wasapi_output::ExclusiveInput::open(&self.settings)?;
                let format = (source.rate(), source.channels());
                self.exclusive = Some(source);
                return Ok(format);
            }
            _ => {}
        }
        let (writer, reader) = rtrb::RingBuffer::new(128 * 1024);
        let (stream, rate, channels) = open_input(&self.settings, writer, self.flags.clone(), Arc::clone(&self.overflow))?;
        self.stream = Some(stream);
        self.samples = Some(reader);
        Ok((rate, channels))
    }

    fn ensure(&mut self, audio: bool, midi: bool) -> Result<(), String> {
        if audio && self.channels == 0 {
            (self.rate, self.channels) = self.open_audio()?;
            self.frame.resize(usize::from(self.channels), InputSample::default());
            self.decoded.resize(self.frame.len(), 0.0);
        }
        if midi && self.midi.is_none() {
            let (writer, reader) = rtrb::RingBuffer::new(4096);
            self.midi = Some(open_midi(&self.settings, writer, self.flags.clone(), Arc::clone(&self.overflow))?);
            self.events = Some(reader);
        }
        Ok(())
    }

    #[cfg(windows)]
    fn drain_native(&mut self, sink: &mut Sink, recording: bool, wait_ms: u32) -> Result<(), String> {
        if let Some(capture) = &self.native { capture.read(|frame| sink.audio(frame, recording))?; }
        if let Some(capture) = &mut self.exclusive { capture.read(wait_ms, |frame| sink.audio(frame, recording))?; }
        Ok(())
    }

    fn drain_queued(&mut self, sink: &mut Sink) -> Result<(), String> {
        if self.overflow.load(Ordering::Acquire) { return Err("Input buffer overflow or device disconnected".into()); }
        if let Some(rx) = &mut self.samples {
            let frames = rx.slots().checked_div(self.frame.len()).ok_or("Missing capture channel layout")?;
            for _ in 0..frames {
                rx.pop_entire_slice(&mut self.frame).map_err(|_| "Incomplete capture frame")?;
                for (out, sample) in self.decoded.iter_mut().zip(&self.frame) { *out = sample.value; }
                sink.audio(&self.decoded, self.frame[0].recording)?;
            }
        }
        if let Some(rx) = &mut self.events {
            for _ in 0..rx.slots() { if let Ok(event) = rx.pop() { sink.midi(event); } }
        }
        Ok(())
    }

    fn finish_take(&mut self, sink: &mut Sink) -> Result<CapturedTake, String> {
        let (was_recording, elapsed) = self.flags.clock.close();
        // Native endpoints publish hardware packets. Consume only what is already readable
        // at this boundary, without waiting for the following device period.
        #[cfg(windows)]
        self.drain_native(sink, was_recording, 0)?;
        #[cfg(not(windows))]
        let _ = was_recording;
        // CPAL/MIDI callbacks stamp their whole publication before entering the queue.
        // A callback admitted before close may still own the final, partly published block.
        while self.flags.clock.publishing() {
            self.drain_queued(sink)?;
            std::thread::yield_now();
        }
        self.drain_queued(sink)?;
        let take = sink.take.take().ok_or("No active take")?;
        take.writers.finish()?;
        Ok(CapturedTake { audio: take.files, audio_frames: take.frames, audio_rate: self.rate, midi: take.events, elapsed })
    }

    fn run(&mut self, rx: &mpsc::Receiver<Request>) -> Result<(), String> {
        let mut sink = Sink::default();
        while !self.flags.stop.load(Ordering::Acquire) {
            self.flags.clock.observe();
            #[cfg(windows)]
            self.drain_native(&mut sink, self.flags.clock.running(), 4)?;
            self.drain_queued(&mut sink)?;
            match rx.recv_timeout(Duration::from_millis(1)) {
                Ok(Request::CheckMonitor(audio, midi, output_rate, reply)) => {
                    let result = self.ensure(!audio.is_empty(), midi).and_then(|()| {
                        if !audio.is_empty() && self.rate != output_rate {
                            return Err(format!("Input runs at {} Hz and output at {output_rate} Hz", self.rate));
                        }
                        for (track, input) in audio { input.channels(self.channels).map_err(|e| format!("Track {track}: {e}"))?; }
                        Ok(())
                    });
                    let _ = reply.send(result);
                }
                Ok(Request::Prepare(files, midi, reply)) => {
                    let result = self.ensure(!files.is_empty(), midi).and_then(|()| {
                        if sink.take.is_some() { return Err("A take is already prepared".into()); }
                        let writers = CaptureWriters::create(&files, self.rate, self.channels)?;
                        sink.take = Some(Take { files, writers, frames: 0, midi_enabled: midi, events: vec![] });
                        Ok(())
                    });
                    let _ = reply.send(result);
                }
                Ok(Request::Monitor(mut monitor, reply)) => {
                    let result = (|| {
                        if let Some(selected) = &mut monitor {
                            self.ensure(selected.wants_audio(), selected.wants_midi())?;
                            selected.prepare(self.rate, self.channels, self.midi.is_some())?;
                        }
                        sink.monitor = monitor;
                        Ok(())
                    })();
                    let _ = reply.send(result);
                }
                Ok(Request::Finish(reply)) => {
                    if sink.take.is_none() {
                        let _ = reply.send(Err("No active take".into()));
                        continue;
                    }
                    match self.finish_take(&mut sink) {
                        Ok(captured) => { let _ = reply.send(Ok(captured)); }
                        Err(error) => {
                            let _ = reply.send(Err(error.clone()));
                            return Err(error);
                        }
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_requested_before_the_scheduled_start_cannot_open_a_late_take() {
        let clock = CaptureClock::default();
        let ticket = clock.reserve();
        clock.cancel_pending_start();
        assert!(!clock.begin(ticket));
        assert_eq!(clock.close(), (false, Duration::ZERO));
    }

    #[cfg(windows)]
    #[test]
    fn stopping_collects_only_the_native_audio_already_published_at_the_boundary() {
        let clock = Arc::new(CaptureClock::default());
        let flags = CaptureFlags { stop: Arc::new(AtomicBool::default()), clock: Arc::clone(&clock) };
        let mut device = Device::new(AudioSettings::default(), flags, None);
        let (capture, mut publish) = crate::asio::loopback_capture(2);
        device.native = Some(capture);
        device.channels = 2;
        device.rate = 48_000;
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("asio-tail.wav");
        let files = vec![AudioCaptureFile { track_id: TrackId::new(), path: file.clone(),
            input: AudioInput::Stereo { left: 1, right: 2 } }];
        let mut sink = Sink { monitor: None, take: Some(Take { writers: CaptureWriters::create(&files, 48_000, 2).unwrap(),
            files, frames: 0, midi_enabled: false, events: Vec::new() }) };
        assert!(clock.begin(clock.reserve()));
        publish(&[0.25, -0.25, 0.5, -0.5]);
        let take = device.finish_take(&mut sink).unwrap();
        publish(&[0.9, 0.9]);
        device.drain_native(&mut sink, false, 0).unwrap();
        assert_eq!(take.audio_frames, 2);
        let pcm = hound::WavReader::open(file).unwrap().into_samples::<f32>().collect::<Result<Vec<_>,_>>().unwrap();
        assert_eq!(pcm, [0.25, -0.25, 0.5, -0.5]);
    }

    #[test]
    fn stopping_waits_for_an_admitted_input_block_and_excludes_later_input() {
        let clock = Arc::new(CaptureClock::default());
        let flags = CaptureFlags { stop: Arc::new(AtomicBool::default()), clock: Arc::clone(&clock) };
        let mut device = Device::new(AudioSettings::default(), flags, #[cfg(windows)] None);
        let (mut pcm, pcm_rx) = rtrb::RingBuffer::new(16);
        let (mut midi, midi_rx) = rtrb::RingBuffer::new(16);
        device.samples = Some(pcm_rx);
        device.events = Some(midi_rx);
        device.rate = 48_000;
        device.channels = 2;
        device.frame.resize(2, InputSample::default());
        device.decoded.resize(2, 0.0);
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("tail.wav");
        let files = vec![AudioCaptureFile { track_id: TrackId::new(), path: file.clone(),
            input: AudioInput::Stereo { left: 1, right: 2 } }];
        let mut sink = Sink { monitor: None, take: Some(Take { writers: CaptureWriters::create(&files, 48_000, 2).unwrap(),
            files, frames: 0, midi_enabled: true, events: Vec::new() }) };
        let ticket = clock.reserve();
        assert!(clock.begin(ticket));
        let (entered, wait) = mpsc::channel();
        let captured = std::thread::scope(|scope| {
            scope.spawn(|| {
                let admitted = clock.input_block();
                assert!(admitted.recording);
                entered.send(()).unwrap();
                // Simulate a callback which sampled the old record gate but has not published its data.
                while clock.running() { std::thread::yield_now(); }
                for value in [0.25, -0.5, 0.75, -0.125] {
                    assert!(pcm.push(InputSample { value, recording: admitted.recording }).is_ok());
                }
                let event = |key| CapturedMidi { status:0x90, key, velocity:80, time_micros:0 };
                assert!(midi.push(InputMidi { message:event(60), recording:admitted.recording }).is_ok());
                drop(admitted);
                let after = clock.input_block();
                assert!(!after.recording);
                for value in [0.99, 0.99] { assert!(pcm.push(InputSample { value, recording:after.recording }).is_ok()); }
                assert!(midi.push(InputMidi { message:event(61), recording:after.recording }).is_ok());
            });
            wait.recv().unwrap();
            device.finish_take(&mut sink).unwrap()
        });
        assert_eq!(captured.audio_frames, 2);
        assert_eq!(captured.midi.iter().map(|ev|ev.key).collect::<Vec<_>>(), [60]);
        let pcm = hound::WavReader::open(file).unwrap().into_samples::<f32>().collect::<Result<Vec<_>,_>>().unwrap();
        assert_eq!(pcm, [0.25, -0.5, 0.75, -0.125]);
    }
}
