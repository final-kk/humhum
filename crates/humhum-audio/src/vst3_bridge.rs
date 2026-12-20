use crate::{MAX_BLOCK_SIZE, vst3_ports::Ports};
use arc_swap::ArcSwapOption;
use humhum_dsp::sanitize_sample;
use humhum_worker_ipc::{
    FLAG_FLUSH_TAIL, FLAG_OFFLINE, FLAG_PLAYING, IpcRtError, ShmMidiEvent, Vst3WorkerProcess,
    Vst3Block,
};
use crate::vst3_realtime::{RealtimeVst3Slot, RealtimeVst3Time};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Lock-free real-time bridge between `AudioGraphExecutor` and an out-of-process `Vst3WorkerProcess`.
///
/// Uses Retired Worker Reclamation (`retired_workers`) so the real-time audio thread never drops
/// the final `Arc<Vst3WorkerProcess>` (which would close handles / join threads / deallocate).
pub struct Vst3AudioBridge {
    worker_swap: ArcSwapOption<Vst3WorkerProcess>,
    isolated_slots: Option<Box<[Arc<RealtimeVst3Slot>]>>,
    retired_workers: Mutex<VecDeque<Arc<Vst3WorkerProcess>>>,
    fault_count: AtomicU64,
    rt_timeout_ms: u32,
    offline_timeout_ms: u32,
    #[cfg(test)]
    test_failure: Option<(i64, IpcRtError)>,
}

impl Default for Vst3AudioBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl Vst3AudioBridge {
    #[must_use]
    pub fn new() -> Self {
        Self {
            worker_swap: ArcSwapOption::empty(),
            isolated_slots: None,
            retired_workers: Mutex::new(VecDeque::new()),
            fault_count: AtomicU64::new(0),
            rt_timeout_ms: 35,
            offline_timeout_ms: 15_000,
            #[cfg(test)]
            test_failure: None,
        }
    }

    #[must_use]
    pub fn with_worker(worker: Arc<Vst3WorkerProcess>) -> Self {
        let bridge = Self::new();
        bridge.swap_worker(Some(worker));
        bridge
    }

    #[must_use]
    pub fn with_isolated_slots(slots: Vec<Arc<RealtimeVst3Slot>>) -> Self {
        Self {
            isolated_slots: Some(slots.into_boxed_slice()),
            ..Self::new()
        }
    }

    pub(crate) fn is_realtime(&self) -> bool {
        self.isolated_slots.is_some()
    }

    pub(crate) fn reset_realtime(&self, epoch: u64, flush_tail: bool) {
        if let Some(slots) = &self.isolated_slots {
            for slot in slots { slot.reset(epoch, flush_tail); }
        }
    }

    pub(crate) fn reset_monitored_slot(&self, index: usize, epoch: u64, channels: u16) {
        if let Some(slot) = self.isolated_slots.as_ref().and_then(|slots| slots.get(index)) {
            slot.reset_monitor(epoch, channels);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn process_realtime_slot(&self, slot_idx: usize, block: Vst3Block<'_>, timing: RealtimeVst3Time,
        latency_samples: usize, aux: &mut Ports<MAX_BLOCK_SIZE>, out_l: &mut [f32], out_r: &mut [f32]) {
        if let Some(slot) = self.isolated_slots.as_ref().and_then(|slots| slots.get(slot_idx)) {
            slot.process(block, timing, latency_samples, out_l, out_r, aux);
        } else {
            out_l[..block.frames].fill(0.0);
            out_r[..block.frames].fill(0.0);
        }
    }

    #[cfg(test)]
    pub(crate) fn with_test_failure(at_sample: i64, cause: IpcRtError) -> Self {
        Self { test_failure: Some((at_sample, cause)), ..Self::new() }
    }

    /// Control-thread method: swaps the active VST3 worker atomically and keeps old `Arc`s
    /// on the control thread until the audio thread releases its guard (`strong_count == 1`).
    pub fn swap_worker(&self, new_worker: Option<Arc<Vst3WorkerProcess>>) {
        let prev = self.worker_swap.swap(new_worker);
        if let Ok(mut q) = self.retired_workers.lock() {
            if let Some(p) = prev {
                q.push_back(p);
            }
            reclaim_retired(&mut q);
        }
    }

    pub fn reclaim_retired_workers(&self) {
        if let Ok(mut q) = self.retired_workers.lock() {
            reclaim_retired(&mut q);
        }
    }

    #[must_use]
    pub fn fault_count(&self) -> u64 {
        self.fault_count.load(Ordering::Relaxed)
    }

    pub fn reset_fault_count(&self) {
        self.fault_count.store(0, Ordering::Relaxed);
    }

    #[must_use]
    pub fn current_worker(&self) -> Option<Arc<Vst3WorkerProcess>> {
        self.worker_swap.load_full()
    }

    /// Synchronous VST3 slot processing for an offline worker.
    ///
    /// # Safety invariant
    /// Only one audio execution thread at a time may invoke `process_slot` on a given `Vst3AudioBridge`.
    #[allow(clippy::too_many_arguments)]
    pub fn process_slot(
        &self,
        slot_idx: usize,
        frames: usize,
        midi: &[ShmMidiEvent],
        in_l: &[f32],
        in_r: &[f32],
        out_l: &mut [f32],
        out_r: &mut [f32],
        is_offline: bool,
        is_playing: bool,
        flush_tail: bool,
        bpm: f64,
        playhead_sample: i64,
        playhead_beat: f64,
    ) -> Result<(), IpcRtError> {
        let mut flags = 0u32;
        if is_offline {
            flags |= FLAG_OFFLINE;
        }
        if is_playing {
            flags |= FLAG_PLAYING;
        }
        if flush_tail {
            flags |= FLAG_FLUSH_TAIL;
        }
        self.process_synchronous(slot_idx, Vst3Block { auxiliary_inputs: &[], output_mask: 0,
            frames, midi, parameters: &[], left: in_l, right: in_r, flags, bpm, playhead_sample, playhead_beat,
        }, out_l, out_r, None)
    }

    pub(crate) fn process_synchronous(&self, slot_idx: usize, block: Vst3Block<'_>, out_l: &mut [f32], out_r: &mut [f32], aux: Option<&mut Ports<MAX_BLOCK_SIZE>>) -> Result<(), IpcRtError> {
        let frames = block.frames;
        let output_mask = block.output_mask;
        #[cfg(test)]
        if let Some((at_sample, cause)) = self.test_failure {
            if block.playhead_sample == at_sample {
                return Err(cause);
            }
            out_l[..frames].copy_from_slice(&block.left[..frames]);
            out_r[..frames].copy_from_slice(&block.right[..frames]);
            return Ok(());
        }
        let guard = self.worker_swap.load();
        let Some(proc) = guard.as_ref() else {
            out_l[..frames].fill(0.0);
            out_r[..frames].fill(0.0);
            return Err(IpcRtError::SlotNotReady);
        };
        let is_offline = block.flags & FLAG_OFFLINE != 0;

        let timeout = if is_offline {
            self.offline_timeout_ms
        } else {
            self.rt_timeout_ms
        };

        let res = unsafe {
            proc.process_audio_block(
                slot_idx,
                block,
                out_l,
                out_r,
                timeout,
            )
        };

        match res {
            Ok(_) => {
                if let Some(aux) = aux { unsafe { aux.collect(proc, slot_idx, output_mask, frames)?; } }
                for i in 0..frames {
                    out_l[i] = sanitize_sample(out_l[i]);
                    out_r[i] = sanitize_sample(out_r[i]);
                }
                Ok(())
            }
            Err(error) => {
                self.fault_count.fetch_add(1, Ordering::Relaxed);
                out_l[..frames].fill(0.0);
                out_r[..frames].fill(0.0);
                Err(if is_offline && error == IpcRtError::Timeout && !proc.is_alive() {
                    IpcRtError::WorkerDead
                } else {
                    error
                })
            }
        }
    }
}

fn reclaim_retired(queue: &mut VecDeque<Arc<Vst3WorkerProcess>>) {
    while let Some(front) = queue.front() {
        if Arc::strong_count(front) == 1 {
            queue.pop_front();
        } else {
            break;
        }
    }
}
