use crate::vst3_ports::Ports;
use crate::MAX_BLOCK_SIZE;
use humhum_worker_ipc::{AUX_BUSES, BusInput};
use humhum_dsp::sanitize_sample;
use humhum_worker_ipc::{FLAG_FLUSH_TAIL, FLAG_PLAYING, SHM_MAX_MIDI_EVENTS, SHM_MAX_PARAM_EVENTS, ShmMidiEvent, ShmParamEvent, Vst3Block, Vst3WorkerProcess};
use rtrb::{Consumer, Producer, RingBuffer};
use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak, mpsc};
use std::thread;
use std::time::{Duration, Instant};

pub const VST3_REALTIME_FRAMES: usize = 128;
const QUEUE_LEN: usize = 8;
const MAX_FALLBACK_DELAY: usize = crate::runtime::MAX_PDC_DELAY_SAMPLES + VST3_REALTIME_FRAMES;
fn channel_resets(channels: u16, output: &mut [ShmMidiEvent], release_keys: bool) -> usize {
    let mut written = 0;
    for channel in 0u8..16 {
        if channels & (1 << channel) == 0 { continue; }
        let mut append = |status: u8, data1, data2| {
            if let Some(event) = output.get_mut(written) {
                *event = ShmMidiEvent { sample_offset: 0, status: status | channel, data1, data2, _pad: 0 };
                written += 1;
            }
        };
        append(0xb0, 64, 0);
        if release_keys { for pitch in 0..128 { append(0x80, pitch, 0); } }
        append(0xb0, 123, 0);
        append(0xb0, 120, 0);
        append(0xe0, 0, 64);
    }
    written
}
const RESET_NOTES: u32 = 1;
const RESET_TAIL: u32 = 2;

#[derive(Clone, Copy)]
pub(crate) struct RealtimeVst3Time {
    pub epoch: u64,
    pub stream_frame: u64,
    pub reset_at_loop: bool,
}

#[derive(Clone, Copy)]
struct Tag {
    output_mask: u16,
    epoch: u64,
    slot_generation: u64,
    start: u64,
    frames: usize,
}

struct Request {
    auxiliary: Ports<VST3_REALTIME_FRAMES>,
    tag: Tag,
    left: [f32; VST3_REALTIME_FRAMES],
    right: [f32; VST3_REALTIME_FRAMES],
    midi: [ShmMidiEvent; SHM_MAX_MIDI_EVENTS],
    midi_len: usize,
    parameters: [ShmParamEvent; SHM_MAX_PARAM_EVENTS],
    parameter_len: usize,
    flags: u32,
    bpm: f64,
    playhead_sample: i64,
    playhead_beat: f64,
}

struct Reply {
    auxiliary: Ports<VST3_REALTIME_FRAMES>,
    tag: Tag,
    left: [f32; VST3_REALTIME_FRAMES],
    right: [f32; VST3_REALTIME_FRAMES],
}

#[derive(Debug, Default, Clone, Copy)]
pub struct RealtimeVst3Stats {
    pub missed_blocks: u64,
    pub late_blocks: u64,
    pub worker_faults: u64,
}

#[derive(Default)]
struct SlotSignals {
    epoch: AtomicU64,
    generation: AtomicU64,
    reset: AtomicU32,
    missed: AtomicU64,
    late: AtomicU64,
    faults: AtomicU64,
}

pub struct RealtimeVst3Slot {
    // Only the audio consumer touches the endpoints. The try-guard also protects setup and
    // device handover from ever accessing the same endpoints concurrently.
    in_use: AtomicBool,
    io: UnsafeCell<AudioEnd>,
    signals: Arc<SlotSignals>,
}

unsafe impl Sync for RealtimeVst3Slot {}

impl RealtimeVst3Slot {
    pub fn stats(&self) -> RealtimeVst3Stats {
        RealtimeVst3Stats {
            missed_blocks: self.signals.missed.load(Ordering::Relaxed),
            late_blocks: self.signals.late.load(Ordering::Relaxed),
            worker_faults: self.signals.faults.load(Ordering::Relaxed),
        }
    }

    pub(crate) fn reset(&self, epoch: u64, flush_tail: bool) {
        self.signals.epoch.store(epoch, Ordering::Release);
        self.signals.generation.fetch_add(1, Ordering::AcqRel);
        self.signals.reset.fetch_or(if flush_tail { RESET_TAIL | RESET_NOTES } else { RESET_NOTES }, Ordering::Release);
    }

    pub(crate) fn reset_monitor(&self, epoch: u64, channels: u16) {
        self.signals.epoch.store(epoch, Ordering::Release);
        self.signals.generation.fetch_add(1, Ordering::AcqRel);
        self.signals.reset.fetch_or(u32::from(channels) << 16, Ordering::Release);
    }

    pub(crate) fn process(
        &self, block: Vst3Block<'_>, timing: RealtimeVst3Time, latency_samples: usize,
        left: &mut [f32], right: &mut [f32], aux: &mut Ports<MAX_BLOCK_SIZE>,
    ) {
        let frames = block.frames.min(left.len()).min(right.len());
        if frames > VST3_REALTIME_FRAMES || self.in_use.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
            left[..frames].fill(0.0);
            right[..frames].fill(0.0);
            self.signals.missed.fetch_add(1, Ordering::Relaxed);
            return;
        }
        struct Release<'a>(&'a AtomicBool);
        impl Drop for Release<'_> { fn drop(&mut self) { self.0.store(false, Ordering::Release); } }
        let _release = Release(&self.in_use);
        let io = unsafe { &mut *self.io.get() };
        let tag = Tag { output_mask: block.output_mask, epoch: timing.epoch, slot_generation: self.signals.generation.load(Ordering::Acquire),
            start: timing.stream_frame, frames };
        self.signals.epoch.store(tag.epoch, Ordering::Release);
        io.process(tag, block, timing.reset_at_loop, latency_samples, left, right, aux, &self.signals);
    }
}

struct AudioEnd {
    requests: Producer<Request>,
    replies: Consumer<Reply>,
    response: Option<Reply>,
    response_started: bool,
    dry: Box<[[f32; 2]]>,
    dry_count: usize,
    origin: u64,
    end: u64,
    epoch: u64,
    slot_generation: u64,
}

impl AudioEnd {
    fn new(requests: Producer<Request>, replies: Consumer<Reply>) -> Self {
        Self { requests, replies, response: None, response_started: false,
            dry: vec![[0.0; 2]; MAX_FALLBACK_DELAY].into_boxed_slice(), dry_count: 0,
            origin: 0, end: 0, epoch: 0, slot_generation: 0 }
    }

    #[allow(clippy::too_many_arguments)]
    fn process(&mut self, tag: Tag, block: Vst3Block<'_>, loop_reset: bool, latency_samples: usize,
        left: &mut [f32], right: &mut [f32], aux: &mut Ports<MAX_BLOCK_SIZE>, signals: &SlotSignals) {
        if tag.epoch != self.epoch || tag.slot_generation != self.slot_generation || tag.start != self.end {
            self.epoch = tag.epoch;
            self.slot_generation = tag.slot_generation;
            self.origin = tag.start;
            self.dry_count = 0;
            self.response = None;
            self.response_started = false;
        }
        self.end = tag.start.saturating_add(tag.frames as u64);
        let mut request = Request {
            auxiliary: Ports::default(), tag, left: [0.0; VST3_REALTIME_FRAMES], right: [0.0; VST3_REALTIME_FRAMES],
            midi: [ShmMidiEvent::default(); SHM_MAX_MIDI_EVENTS], midi_len: 0,
            parameters: [ShmParamEvent::default(); SHM_MAX_PARAM_EVENTS], parameter_len: 0,
            flags: block.flags, bpm: block.bpm, playhead_sample: block.playhead_sample, playhead_beat: block.playhead_beat,
        };
        for input in block.auxiliary_inputs {
            if let Some(port) = request.auxiliary.audio.get_mut(usize::from(input.index).wrapping_sub(1)) {
                request.auxiliary.mask |= 1 << input.index;
                port.left[..tag.frames].copy_from_slice(&input.left[..tag.frames]);
                port.right[..tag.frames].copy_from_slice(&input.right[..tag.frames]);
            }
        }
        if loop_reset {
            request.midi_len = channel_resets(u16::MAX, &mut request.midi, false);
        }
        let midi_count = block.midi.len().min(request.midi.len() - request.midi_len);
        request.midi[request.midi_len..request.midi_len + midi_count].copy_from_slice(&block.midi[..midi_count]);
        request.midi_len += midi_count;
        let left_frames = tag.frames.min(block.left.len());
        let right_frames = tag.frames.min(block.right.len());
        request.left[..left_frames].copy_from_slice(&block.left[..left_frames]);
        request.right[..right_frames].copy_from_slice(&block.right[..right_frames]);
        let overflow = block.parameters.len() > SHM_MAX_PARAM_EVENTS;
        if !overflow {
            request.parameter_len = block.parameters.len();
            request.parameters[..request.parameter_len].copy_from_slice(block.parameters);
        }
        let mut missed = overflow || self.requests.push(request).is_err();
        if missed || midi_count != block.midi.len() {
            signals.reset.fetch_or(RESET_NOTES, Ordering::Release);
            missed = true;
        }

        let dry_delay = latency_samples.min(MAX_FALLBACK_DELAY);
        for i in 0..tag.frames {
            let at = tag.start + i as u64;
            let input = [block.left.get(i).copied().unwrap_or(0.0), block.right.get(i).copied().unwrap_or(0.0)];
            let fallback = if dry_delay == 0 { input } else if self.dry_count < dry_delay {
                [0.0; 2]
            } else {
                self.dry[(at - dry_delay as u64) as usize % MAX_FALLBACK_DELAY]
            };
            self.dry[at as usize % MAX_FALLBACK_DELAY] = input;
            self.dry_count = (self.dry_count + 1).min(MAX_FALLBACK_DELAY);
            let sample = if at - self.origin < VST3_REALTIME_FRAMES as u64 {
                fallback
            } else if let Some(sample) = self.read_sample(at - VST3_REALTIME_FRAMES as u64, signals, aux, i) {
                sample
            } else {
                missed = true;
                fallback
            };
            left[i] = sanitize_sample(sample[0]);
            right[i] = sanitize_sample(sample[1]);
        }
        if missed { signals.missed.fetch_add(1, Ordering::Relaxed); }
    }

    fn read_sample(&mut self, at: u64, signals: &SlotSignals, aux: &mut Ports<MAX_BLOCK_SIZE>, index: usize) -> Option<[f32; 2]> {
        // The output clock decides when a block expires. A reply which missed the first sample
        // never replaces the latter part of a fallback block.
        for _ in 0..=QUEUE_LEN {
            if self.response.is_none() {
                self.response = self.replies.pop().ok();
                self.response_started = false;
            }
            let response = self.response.as_ref()?;
            let tag = response.tag;
            if tag.epoch != self.epoch || tag.slot_generation != self.slot_generation || (tag.start < at && !self.response_started) {
                self.response = None;
                signals.late.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            let offset = at.checked_sub(tag.start)? as usize;
            if offset < tag.frames {
                let mut active = (aux.mask & response.auxiliary.mask) >> 1;
                while active != 0 {
                    let bus = active.trailing_zeros() as usize;
                    if let (Some(dst), Some(src)) = (aux.audio.get_mut(bus), response.auxiliary.audio.get(bus)) {
                        dst.left[index] = src.left[offset];
                        dst.right[index] = src.right[offset];
                    }
                    active &= active - 1;
                }
                let sample = [response.left[offset], response.right[offset]];
                self.response_started = true;
                if offset + 1 == tag.frames { self.response = None; }
                return Some(sample);
            }
            self.response = None;
        }
        None
    }
}

struct DispatchSlot {
    worker: Arc<Vst3WorkerProcess>,
    requests: Consumer<Request>,
    replies: Producer<Reply>,
    endpoint: Weak<RealtimeVst3Slot>,
    signals: Arc<SlotSignals>,
    pending: Option<(u64, Option<Tag>, Instant)>,
}

impl DispatchSlot {
    fn pump(&mut self) {
        if let Some((seq, tag, submitted)) = self.pending {
            let mut left = [0.0; VST3_REALTIME_FRAMES];
            let mut right = [0.0; VST3_REALTIME_FRAMES];
            let epoch = self.signals.epoch.load(Ordering::Acquire);
            let generation = self.signals.generation.load(Ordering::Acquire);
            match unsafe { self.worker.poll_audio(0, seq, &mut left, &mut right) } {
                Ok(None) if submitted.elapsed() < Duration::from_millis(20) => return,
                Ok(Some(_)) => {
                    if let Some(tag) = tag && tag.epoch == epoch && tag.slot_generation == generation {
                        let mut reply = Reply { tag, left, right, auxiliary: Ports::default() };
                        if unsafe { reply.auxiliary.collect(&self.worker, 0, tag.output_mask, tag.frames) }.is_err() {
                            self.signals.faults.fetch_add(1, Ordering::Relaxed);
                        } else if self.replies.push(reply).is_err() {
                            self.signals.late.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
                _ => { self.signals.faults.fetch_add(1, Ordering::Relaxed); }
            }
            self.pending = None;
        }

        let reset = self.signals.reset.swap(0, Ordering::AcqRel);
        if reset != 0 {
            let flags = if reset & RESET_TAIL != 0 { FLAG_FLUSH_TAIL } else { 0 };
            let scoped_channels = (reset >> 16) as u16;
            let channel = scoped_channels.isolate_lowest_one();
            let mut releases = [ShmMidiEvent::default(); SHM_MAX_MIDI_EVENTS];
            let count = if reset & RESET_NOTES != 0 {
                channel_resets(u16::MAX, &mut releases, false)
            } else {
                // Some instruments ignore the channel-mode controllers; explicit note-offs also reach them.
                channel_resets(channel, &mut releases, true)
            };
            let block = Vst3Block { auxiliary_inputs: &[], output_mask: 0, frames: 32, midi: &releases[..count], parameters: &[], left: &[], right: &[], flags,
                bpm: 120.0, playhead_sample: 0, playhead_beat: 0.0 };
            match unsafe { self.worker.submit_audio(0, block) } {
                Ok(seq) => {
                    self.pending = Some((seq, None, Instant::now()));
                    let remaining = if reset & RESET_NOTES != 0 { scoped_channels } else { scoped_channels ^ channel };
                    if remaining != 0 { self.signals.reset.fetch_or(u32::from(remaining) << 16, Ordering::Release); }
                }
                Err(humhum_worker_ipc::IpcRtError::Busy) => { self.signals.reset.fetch_or(reset, Ordering::Release); }
                Err(_) => { self.signals.faults.fetch_add(1, Ordering::Relaxed); }
            }
            return;
        }

        for _ in 0..QUEUE_LEN {
            let Ok(request) = self.requests.pop() else { break; };
            if request.tag.epoch != self.signals.epoch.load(Ordering::Acquire)
                || request.tag.slot_generation != self.signals.generation.load(Ordering::Acquire) { continue; }
            let mut views = [BusInput::default(); AUX_BUSES];
            let block = Vst3Block { auxiliary_inputs: request.auxiliary.views(&mut views, request.tag.frames),
                output_mask: request.tag.output_mask, frames: request.tag.frames, midi: &request.midi[..request.midi_len],
                parameters: &request.parameters[..request.parameter_len],
                left: &request.left, right: &request.right, flags: request.flags & FLAG_PLAYING,
                bpm: request.bpm, playhead_sample: request.playhead_sample, playhead_beat: request.playhead_beat };
            match unsafe { self.worker.submit_audio(0, block) } {
                Ok(seq) => self.pending = Some((seq, Some(request.tag), Instant::now())),
                Err(_) => { self.signals.faults.fetch_add(1, Ordering::Relaxed); }
            }
            break;
        }
    }
}

/// The dispatcher is the sole SHM audio caller for the registered isolated processes.
pub struct RealtimeVst3Dispatcher {
    register: mpsc::Sender<DispatchSlot>,
    retired: Mutex<mpsc::Receiver<DispatchSlot>>,
    shutdown: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl RealtimeVst3Dispatcher {
    pub fn start() -> std::io::Result<Self> {
        let (register, new_slots) = mpsc::channel::<DispatchSlot>();
        let (retire, retired) = mpsc::channel();
        let shutdown = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&shutdown);
        let thread = thread::Builder::new().name("humhum-vst3-audio".into()).spawn(move || {
            let _scheduling = crate::scheduling::ProAudioThread::register();
            let mut slots = Vec::<DispatchSlot>::new();
            while !stop.load(Ordering::Acquire) {
                let mut index = 0;
                while index < slots.len() {
                    if slots[index].endpoint.strong_count() == 0 {
                        if retire.send(slots.swap_remove(index)).is_err() { return; }
                    } else {
                        index += 1;
                    }
                }
                if slots.is_empty() && let Ok(slot) = new_slots.recv_timeout(Duration::from_millis(20)) { slots.push(slot); }
                slots.extend(new_slots.try_iter());
                for slot in &mut slots { slot.pump(); }
                if !slots.is_empty() { thread::sleep(Duration::from_micros(100)); }
            }
        })?;
        Ok(Self { register, retired: Mutex::new(retired), shutdown, thread: Some(thread) })
    }

    pub fn attach(&self, worker: Arc<Vst3WorkerProcess>) -> std::io::Result<Arc<RealtimeVst3Slot>> {
        let (requests, incoming) = RingBuffer::new(QUEUE_LEN);
        let (outgoing, replies) = RingBuffer::new(QUEUE_LEN);
        let signals = Arc::new(SlotSignals::default());
        let endpoint = Arc::new(RealtimeVst3Slot {
            in_use: AtomicBool::new(false), signals: Arc::clone(&signals),
            io: UnsafeCell::new(AudioEnd::new(requests, replies)),
        });
        self.register.send(DispatchSlot { worker, requests: incoming, replies: outgoing,
            endpoint: Arc::downgrade(&endpoint), signals, pending: None })
            .map_err(|_| std::io::Error::other("VST3 audio dispatcher stopped"))?;
        Ok(endpoint)
    }

    pub fn reclaim_retired(&self) {
        let mut drained = Vec::new();
        if let Ok(retired) = self.retired.lock() {
            drained.extend(retired.try_iter());
        }
        if drained.is_empty() {
            return;
        }
        // Detach and shut down retired worker slots in parallel outside `self.retired` and
        // `Vst3WorkerManager.dispatcher` locks so heavy sampler teardown (e.g. 12x Kontakt)
        // never stalls new project plugin `attach()` calls.
        let _ = thread::Builder::new()
            .name("humhum-vst3-slot-reap".into())
            .spawn(move || {
                thread::scope(|scope| {
                    for slot in drained {
                        scope.spawn(move || drop(slot));
                    }
                });
            });
    }
}

impl Drop for RealtimeVst3Dispatcher {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() { let _ = thread.join(); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_wet_audio_uses_aligned_dry_and_late_audio_never_replaces_it() {
        let (requests, mut incoming) = RingBuffer::new(QUEUE_LEN);
        let (mut outgoing, replies) = RingBuffer::new(QUEUE_LEN);
        let signals = SlotSignals::default();
        let mut output = AudioEnd::new(requests, replies);
        let mut process = |epoch, start, samples: &[f32]| {
            let tag = Tag { output_mask: 0, epoch, slot_generation: 0, start, frames: samples.len() };
            let block = Vst3Block { auxiliary_inputs: &[], output_mask: 0, frames: samples.len(), midi: &[], parameters: &[], left: samples, right: samples,
                flags: FLAG_PLAYING, bpm: 120.0, playhead_sample: 0, playhead_beat: 0.0 };
            let mut left = [0.0; 128];
            let mut right = [0.0; 128];
            output.process(tag, block, false, VST3_REALTIME_FRAMES + 6, &mut left, &mut right, &mut Ports::default(), &signals);
            left
        };
        let mut first = [0.0; 64];
        first[0] = 1.0;
        assert!(process(1, 0, &first).iter().all(|&sample| sample == 0.0));
        let first_tag = incoming.pop().unwrap().tag;
        process(1, 64, &[0.0; 64]);
        let second_tag = incoming.pop().unwrap().tag;

        let fallback = process(1, 128, &[0.0; 32]);
        assert_eq!(fallback[6], 1.0);
        assert_eq!(fallback.iter().filter(|&&sample| sample != 0.0).count(), 1);
        outgoing.push(Reply { auxiliary: Ports::default(), tag: first_tag, left: [0.8; 128], right: [0.8; 128] }).ok().unwrap();
        outgoing.push(Reply { auxiliary: Ports::default(), tag: second_tag, left: [0.4; 128], right: [0.4; 128] }).ok().unwrap();
        assert!(process(1, 160, &[0.0; 32]).iter().all(|&sample| sample == 0.0));
        assert_eq!(process(1, 192, &[0.0; 64])[..64], [0.4; 64]);
        assert_eq!(signals.late.load(Ordering::Relaxed), 1);

        outgoing.push(Reply { auxiliary: Ports::default(), tag: Tag { output_mask: 0, epoch: 1, slot_generation: 0, start: 0, frames: 128 }, left: [0.9; 128], right: [0.9; 128] }).ok().unwrap();
        process(2, 0, &[0.0; 128]);
        assert!(process(2, 128, &[0.0; 128]).iter().all(|&sample| sample == 0.0));
        assert_eq!(signals.late.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn native_bus_probe_preserves_independent_stereo_on_offline_and_realtime_transfers() {
        use humhum_worker_ipc::FLAG_OFFLINE;
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../workers/vst3-juce-worker/build/HumHumBusProbe_artefacts/Release/VST3/HumHum Bus Probe.vst3");
        assert!(fixture.exists(), "build the Release JUCE worker and bus probe at {}", fixture.display());
        let worker = Arc::new(Vst3WorkerProcess::spawn(48_000).unwrap());
        let loaded = worker.load_plugin_with_class_id(0, fixture.to_string_lossy().into_owned(), None, None, true).unwrap();
        assert!(loaded.buses.inputs.iter().any(|p| p.index == 1 && p.channels == 2 && p.enabled));
        assert!(loaded.buses.outputs.iter().any(|p| p.index == 1 && p.channels == 2 && p.enabled));
        let dry_l = [0.25; 128];
        let dry_r = [-0.5; 128];
        let key_l = [-0.0625; 128];
        let key_r = [0.125; 128];
        let inputs = [BusInput { index: 1, left: &key_l, right: &key_r }];
        let block = |flags| Vst3Block { auxiliary_inputs: &inputs, output_mask: 2, frames: 128, midi: &[], parameters: &[],
            left: &dry_l, right: &dry_r, flags, bpm: 120., playhead_sample: 0, playhead_beat: 0. };
        let (mut main_l, mut main_r) = ([0.; 128], [0.; 128]);
        let mut aux = Ports::<MAX_BLOCK_SIZE>::default();
        unsafe {
            worker.process_audio_block(0, block(FLAG_OFFLINE), &mut main_l, &mut main_r, 1000).unwrap();
            aux.collect(&worker, 0, 2, 128).unwrap();
        }
        assert_eq!(main_l, key_l);
        assert_eq!(main_r, key_r);
        assert_eq!(aux.audio[0].left[..128], dry_l);
        assert_eq!(aux.audio[0].right[..128], dry_r);
        // A full-size quantum marks JUCE's backing buffer clear. Disconnecting the key
        // on the following block must clear channels previously written through raw pointers.
        let ones = [0.5; MAX_BLOCK_SIZE];
        let wide_inputs = [BusInput { index: 1, left: &ones, right: &ones }];
        let (mut full_l, mut full_r) = ([0.0; MAX_BLOCK_SIZE], [0.0; MAX_BLOCK_SIZE]);
        for input in [&wide_inputs[..], &[][..]] {
            let wide = Vst3Block { frames: MAX_BLOCK_SIZE, auxiliary_inputs: input, left: &ones, right: &ones, ..block(FLAG_OFFLINE) };
            unsafe { worker.process_audio_block(0, wide, &mut full_l, &mut full_r, 1000).unwrap(); }
            let expected = if input.is_empty() { 0.0 } else { 0.5 };
            assert!(full_l.iter().chain(&full_r).all(|&sample| sample == expected));
        }
        let dispatcher = RealtimeVst3Dispatcher::start().unwrap();
        let slot = dispatcher.attach(worker).unwrap();
        aux.clear(2, 128);
        let timing = |stream_frame| RealtimeVst3Time { epoch: 1, stream_frame, reset_at_loop: false };
        slot.process(block(FLAG_PLAYING), timing(0), 128, &mut main_l, &mut main_r, &mut aux);
        let until = Instant::now() + Duration::from_secs(2);
        while unsafe { (&*slot.io.get()).replies.is_empty() } && Instant::now() < until { thread::sleep(Duration::from_millis(1)); }
        crate::rt_test_alloc::without_heap(|| slot.process(block(FLAG_PLAYING), timing(128), 128, &mut main_l, &mut main_r, &mut aux));
        assert_eq!(main_l, key_l);
        assert_eq!(main_r, key_r);
        assert_eq!(aux.audio[0].left[..128], dry_l);
        assert_eq!(aux.audio[0].right[..128], dry_r);
    }

    #[test]
    fn dispatcher_keeps_healthy_audio_available_when_another_worker_exits() {
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-assets/vst3/Dexed.vst3");
        let killed = Arc::new(Vst3WorkerProcess::spawn(48_000).unwrap());
        let healthy = Arc::new(Vst3WorkerProcess::spawn(48_000).unwrap());
        let scan = healthy.scan_plugins(vec![fixture.to_string_lossy().into_owned()]).unwrap();
        let plugin = scan.iter().find(|item| item.is_instrument && item.name == "Dexed").unwrap();
        for process in [&killed, &healthy] {
            process.load_plugin_with_class_id(0, plugin.path.clone(), None, plugin.class_id.clone(), false).unwrap();
        }
        let dispatcher = RealtimeVst3Dispatcher::start().unwrap();
        let first = dispatcher.attach(Arc::clone(&killed)).unwrap();
        let second = dispatcher.attach(Arc::clone(&healthy)).unwrap();
        let note = ShmMidiEvent { sample_offset: 0, status: 0x90, data1: 60, data2: 110, _pad: 0 };
        let run = |slot: &RealtimeVst3Slot, stream_frame, midi: &[ShmMidiEvent]| {
            let mut left = [0.0; VST3_REALTIME_FRAMES];
            let mut right = [0.0; VST3_REALTIME_FRAMES];
            slot.process(Vst3Block { auxiliary_inputs: &[], output_mask: 0, frames: VST3_REALTIME_FRAMES, midi, parameters: &[], left: &[], right: &[],
                flags: FLAG_PLAYING, bpm: 120.0, playhead_sample: stream_frame as i64, playhead_beat: 0.0 },
                RealtimeVst3Time { epoch: 1, stream_frame, reset_at_loop: false }, VST3_REALTIME_FRAMES, &mut left, &mut right, &mut Ports::default());
            left
        };
        killed.kill();
        assert!(run(&first, 0, &[note]).iter().all(|&sample| sample == 0.0));
        run(&second, 0, &[note]);
        let deadline = Instant::now() + Duration::from_secs(1);
        // This test thread owns the audio endpoint. The dispatcher never touches the consumer.
        while unsafe { (&*second.io.get()).replies.is_empty() } && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(1));
        }
        assert!(run(&second, VST3_REALTIME_FRAMES as u64, &[]).iter().any(|sample| sample.abs() > 0.000_001));
        assert_eq!(second.stats().missed_blocks, 0);
    }
}
