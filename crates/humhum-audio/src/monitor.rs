use crate::AudioError;
use crossbeam_utils::atomic::AtomicCell;
use humhum_compiler::{CompiledNodeKind, CompiledPlan};
use humhum_schema::TrackId;
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

const AUDIO_QUEUE: usize = 4096;
const MIDI_QUEUE: usize = 256;

#[derive(Debug, Clone, Copy, Default)]
pub struct MonitorStats {
    pub active: bool,
    pub dropped_audio_frames: u64,
    pub dropped_midi_events: u64,
    pub underrun_frames: u64,
    pub queued_frames: usize,
    pub graph_latency_samples: usize,
    pub output_buffer_frames: u32,
}

#[derive(Default)]
struct Counters {
    pushed: AtomicU64,
    consumed: AtomicU64,
    audio_drops: AtomicU64,
    midi_drops: AtomicU64,
    underruns: AtomicU64,
    reset_midi: AtomicBool,
}

struct Signals {
    active: AtomicBool,
    rows: Vec<Arc<Counters>>,
    graph_latency: AtomicUsize,
    output_buffer: Arc<AtomicU32>,
}

#[derive(Clone)]
pub struct MonitorHandle(Arc<Signals>);

impl MonitorHandle {
    pub fn stats(&self) -> MonitorStats {
        let mut result = MonitorStats {
            active: self.0.active.load(Ordering::Acquire),
            graph_latency_samples: self.0.graph_latency.load(Ordering::Relaxed),
            output_buffer_frames: self.0.output_buffer.load(Ordering::Relaxed),
            ..Default::default()
        };
        for row in &self.0.rows {
            result.dropped_audio_frames += row.audio_drops.load(Ordering::Relaxed);
            result.dropped_midi_events += row.midi_drops.load(Ordering::Relaxed);
            result.underrun_frames += row.underruns.load(Ordering::Relaxed);
            if result.active {
                let queued = row.pushed.load(Ordering::Relaxed).saturating_sub(row.consumed.load(Ordering::Relaxed));
                result.queued_frames = result.queued_frames.max(queued.min(AUDIO_QUEUE as u64) as usize);
            }
        }
        result
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind { Audio, Midi }

fn source_kind(plan: &CompiledPlan, id: TrackId) -> Option<Kind> {
    plan.nodes.iter().find_map(|node| match node.kind {
        CompiledNodeKind::AudioClipPlayer { track_id, .. } if track_id == id => Some(Kind::Audio),
        CompiledNodeKind::Synth { track_id, .. } | CompiledNodeKind::Sampler {track_id,..} | CompiledNodeKind::Vst3Instrument { track_id, slot_idx: Some(_), .. }
            if track_id == id => Some(Kind::Midi),
        _ => None,
    })
}

enum Input {
    Audio(Producer<[f32; 2]>),
    Midi(Producer<[u8; 3]>),
}

struct Sender {
    id: TrackId,
    input: Input,
    counters: Arc<Counters>,
}

pub struct MonitorIngress {
    sample_rate: u32,
    handle: MonitorHandle,
    tracks: Vec<Sender>,
}

impl MonitorIngress {
    pub fn sample_rate(&self) -> u32 { self.sample_rate }
    pub fn handle(&self) -> MonitorHandle { self.handle.clone() }
    pub fn stats(&self) -> MonitorStats { self.handle.stats() }

    fn track(&mut self, id: TrackId) -> Option<&mut Sender> {
        if !self.handle.0.active.load(Ordering::Acquire) { return None; }
        let index = self.tracks.binary_search_by_key(&id, |row| row.id).ok()?;
        self.tracks.get_mut(index)
    }

    pub fn push_audio(&mut self, id: TrackId, frame: [f32; 2]) -> bool {
        let Some(sender) = self.track(id) else { return false; };
        let Input::Audio(input) = &mut sender.input else { return false; };
        if input.push(frame).is_err() {
            sender.counters.audio_drops.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        sender.counters.pushed.fetch_add(1, Ordering::Relaxed);
        true
    }

    pub fn push_midi(&mut self, id: TrackId, message: [u8; 3]) -> bool {
        let Some(sender) = self.track(id) else { return false; };
        let Input::Midi(input) = &mut sender.input else { return false; };
        if !matches!(message[0] & 0xf0, 0x80..=0xe0) || message[1] > 127 || message[2] > 127 {
            return false;
        }
        if input.push(message).is_err() {
            sender.counters.midi_drops.fetch_add(1, Ordering::Relaxed);
            // A dropped note-off must not leave a sounding voice behind.
            sender.counters.reset_midi.store(true, Ordering::Release);
            return false;
        }
        true
    }
}

impl Drop for MonitorIngress {
    fn drop(&mut self) { self.handle.0.active.store(false, Ordering::Release); }
}

enum Output {
    Audio { receiver: Consumer<[f32; 2]>, primed: bool },
    Midi { receiver: Consumer<[u8; 3]>, channels: u16 },
}

struct Receiver {
    id: TrackId,
    output: Output,
    counters: Arc<Counters>,
}

pub(crate) struct MonitorReceiver {
    tracks: Vec<Receiver>,
    signals: Arc<Signals>,
    stopped: bool,
}

impl MonitorReceiver {
    pub(crate) fn active(&self) -> bool { self.signals.active.load(Ordering::Acquire) }

    fn track(&mut self, id: TrackId) -> Option<&mut Receiver> {
        if self.stopped { return None; }
        let index = self.tracks.binary_search_by_key(&id, |row| row.id).ok()?;
        self.tracks.get_mut(index)
    }

    pub(crate) fn mix_audio(&mut self, id: TrackId, left: &mut [f32], right: &mut [f32], muted: bool) {
        let Some(row) = self.track(id) else { return; };
        let Output::Audio { receiver, primed } = &mut row.output else { return; };
        let frames = left.len().min(right.len());
        let mut consumed = 0;
        for (l, r) in left.iter_mut().zip(right) {
            let Ok([in_l, in_r]) = receiver.pop() else { break; };
            if !muted {
                *l = humhum_dsp::sanitize_sample(*l + in_l);
                *r = humhum_dsp::sanitize_sample(*r + in_r);
            }
            consumed += 1;
        }
        *primed |= consumed != 0;
        row.counters.consumed.fetch_add(consumed, Ordering::Relaxed);
        if *primed && consumed < frames as u64 {
            row.counters.underruns.fetch_add(frames as u64 - consumed, Ordering::Relaxed);
        }
    }

    pub(crate) fn midi(&mut self, id: TrackId, budget: usize, mut emit: impl FnMut([u8; 3])) {
        let Some(row) = self.track(id) else { return; };
        let Output::Midi { receiver, channels } = &mut row.output else { return; };
        for _ in 0..budget.min(MIDI_QUEUE) {
            let Ok(message) = receiver.pop() else { break; };
            emit(message);
            *channels |= 1 << (message[0] & 15);
        }
    }

    pub(crate) fn discard_midi(&mut self, id: TrackId) -> u16 {
        let Some(row) = self.track(id) else { return 0; };
        let Output::Midi { receiver, channels } = &mut row.output else { return 0; };
        if let Ok(chunk) = receiver.read_chunk(receiver.slots()) { chunk.commit_all(); }
        std::mem::take(channels)
    }

    pub(crate) fn cleanup(&mut self, stopping: bool, mut release: impl FnMut(TrackId, u16)) {
        if self.stopped { return; }
        for row in &mut self.tracks {
            if let Output::Midi { receiver, channels } = &mut row.output {
                let overflow = row.counters.reset_midi.swap(false, Ordering::AcqRel);
                if overflow || stopping {
                    if *channels != 0 { release(row.id, std::mem::take(channels)); }
                    if overflow {
                        let available = receiver.slots();
                        if let Ok(chunk) = receiver.read_chunk(available) { chunk.commit_all(); }
                        row.counters.midi_drops.fetch_add(available as u64, Ordering::Relaxed);
                    }
                }
            }
        }
        self.stopped = stopping;
    }
}

pub(crate) struct MonitorSession {
    routes: Vec<(TrackId, Kind)>,
    handle: MonitorHandle,
    next: AtomicCell<Option<Box<MonitorReceiver>>>,
    retired: AtomicCell<Option<Box<MonitorReceiver>>>,
}

const _: () = assert!(AtomicCell::<Option<Box<MonitorReceiver>>>::is_lock_free());

impl MonitorSession {
    pub(crate) fn new(plan: &CompiledPlan, tracks: &[TrackId], output_buffer: Arc<AtomicU32>) -> Result<(Arc<Self>, MonitorIngress), AudioError> {
        let mut ids = tracks.to_vec();
        ids.sort_unstable();
        if ids.is_empty() || ids.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(AudioError::Device("monitoring requires distinct audio or instrument tracks".into()));
        }
        let mut routes = Vec::with_capacity(ids.len());
        let mut senders = Vec::with_capacity(ids.len());
        let mut receivers = Vec::with_capacity(ids.len());
        let mut rows = Vec::with_capacity(ids.len());
        for id in ids {
            let kind = source_kind(plan, id).ok_or_else(|| AudioError::Device(format!("track {id} has no available monitor source")))?;
            let counters = Arc::new(Counters::default());
            let (input, output) = match kind {
                Kind::Audio => {
                    let (tx, rx) = RingBuffer::new(AUDIO_QUEUE);
                    (Input::Audio(tx), Output::Audio { receiver: rx, primed: false })
                }
                Kind::Midi => {
                    let (tx, rx) = RingBuffer::new(MIDI_QUEUE);
                    (Input::Midi(tx), Output::Midi { receiver: rx, channels: 0 })
                }
            };
            routes.push((id, kind));
            senders.push(Sender { id, input, counters: Arc::clone(&counters) });
            receivers.push(Receiver { id, output, counters: Arc::clone(&counters) });
            rows.push(counters);
        }
        let signals = Arc::new(Signals { active: AtomicBool::new(true), rows,
            graph_latency: AtomicUsize::new(plan.pdc_report.total_latency_samples), output_buffer });
        let handle = MonitorHandle(Arc::clone(&signals));
        let session = Self { routes, handle: handle.clone(),
            next: AtomicCell::new(Some(Box::new(MonitorReceiver { tracks: receivers, signals, stopped: false }))),
            retired: AtomicCell::new(None) };
        Ok((Arc::new(session), MonitorIngress { sample_rate: plan.sample_rate, handle, tracks: senders }))
    }

    pub(crate) fn compatible(&self, plan: &CompiledPlan) -> bool {
        self.handle.0.active.load(Ordering::Acquire)
            && self.routes.iter().all(|&(id, kind)| source_kind(plan, id) == Some(kind))
    }

    pub(crate) fn set_latency(&self, samples: usize) { self.handle.0.graph_latency.store(samples, Ordering::Relaxed); }
    pub(crate) fn stop(&self) { self.handle.0.active.store(false, Ordering::Release); }
    pub(crate) fn take(&self) -> Option<Box<MonitorReceiver>> { self.next.take() }
    pub(crate) fn retire(&self, receiver: Box<MonitorReceiver>) { self.retired.store(Some(receiver)); }
}
