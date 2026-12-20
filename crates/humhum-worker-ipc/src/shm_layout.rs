use std::sync::atomic::{AtomicI32, AtomicU32, AtomicU64};

pub const SHM_MAGIC: u32 = 0x4855_4D56; // "HUMV"
pub const SHM_PROTOCOL_VERSION: u32 = 4;
pub const AUX_BUSES: usize = humhum_schema::routing::MAX_PLUGIN_BUSES - 1;
pub const MAX_VST3_SLOTS: usize = 128;
pub const SHM_MAX_BLOCK_SIZE: usize = 512;
pub const SHM_MAX_MIDI_EVENTS: usize = 256;
pub const SHM_MAX_PARAM_EVENTS: usize = 2048;

pub const SLOT_STATE_EMPTY: u32 = 0;
pub const SLOT_STATE_READY: u32 = 1;
pub const SLOT_STATE_FAULTED: u32 = 2;
pub const SLOT_STATE_UNLOADING: u32 = 3;

pub const FLAG_OFFLINE: u32 = 1 << 0;
pub const FLAG_PLAYING: u32 = 1 << 1;
pub const FLAG_FLUSH_TAIL: u32 = 1 << 2;

#[repr(C, align(64))]
pub struct ShmHeader {
    pub magic: u32,
    pub protocol_version: u32,
    pub max_slots: u32,
    pub max_block_size: u32,
    pub sample_rate: u32,
    pub worker_pid: u32,
    pub active_slot_cmd: AtomicI32,
    pub shutdown_flag: AtomicU32,
    pub worker_waiting: AtomicU32,
    pub host_waiting: AtomicU32,
    pub heartbeat_seq: AtomicU64,
    pub total_processed_blocks: AtomicU64,
    pub _pad: u64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShmMidiEvent {
    pub sample_offset: u32,
    pub status: u8,
    pub data1: u8,
    pub data2: u8,
    pub _pad: u8,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct ShmParamEvent {
    pub param_id: u32,
    pub sample_offset: u32,
    pub value: f32,
}

pub struct Vst3Block<'a> {
    pub auxiliary_inputs: &'a [BusInput<'a>],
    pub output_mask: u16,
    pub frames: usize,
    pub midi: &'a [ShmMidiEvent],
    pub parameters: &'a [ShmParamEvent],
    pub left: &'a [f32],
    pub right: &'a [f32],
    pub flags: u32,
    pub bpm: f64,
    pub playhead_sample: i64,
    pub playhead_beat: f64,
}

#[derive(Clone, Copy, Default)]
pub struct BusInput<'a> {
    pub index: u16,
    pub left: &'a [f32],
    pub right: &'a [f32],
}

#[repr(C)]
pub struct ShmStereoBus {
    pub left: [f32; SHM_MAX_BLOCK_SIZE],
    pub right: [f32; SHM_MAX_BLOCK_SIZE],
}

#[repr(C, align(64))]
pub struct ShmPluginSlot {
    pub slot_state: AtomicU32,
    pub reported_latency_samples: AtomicU32,
    pub last_process_us: AtomicU32,
    pub num_frames: u32,
    pub req_seq: AtomicU64,
    pub resp_seq: AtomicU64,
    pub midi_event_count: u32,
    pub flags: u32,
    pub bpm: f64,
    pub playhead_sample: i64,
    pub playhead_beat: f64,
    pub midi_events: [ShmMidiEvent; SHM_MAX_MIDI_EVENTS],
    pub in_l: [f32; SHM_MAX_BLOCK_SIZE],
    pub in_r: [f32; SHM_MAX_BLOCK_SIZE],
    pub out_l: [f32; SHM_MAX_BLOCK_SIZE],
    pub out_r: [f32; SHM_MAX_BLOCK_SIZE],
    pub parameter_count: u32,
    pub parameters: [ShmParamEvent; SHM_MAX_PARAM_EVENTS],
    pub _parameter_pad: [u8; 60],
    pub input_bus_mask: u32,
    pub output_bus_mask: u32,
    pub _bus_pad: [u8; 56],
    pub aux_inputs: [ShmStereoBus; AUX_BUSES],
    pub aux_outputs: [ShmStereoBus; AUX_BUSES],
}

#[repr(C, align(64))]
pub struct ShmRegion {
    pub header: ShmHeader,
    pub slots: [ShmPluginSlot; MAX_VST3_SLOTS],
}

#[must_use]
pub const fn shm_region_byte_size(max_slots: usize) -> usize {
    std::mem::size_of::<ShmHeader>() + max_slots * std::mem::size_of::<ShmPluginSlot>()
}

impl ShmRegion {
    /// Initializes a zeroed dynamic-slot SHM buffer (`ShmHeader` + `max_slots` slots) in place
    /// without forming a full `MAX_VST3_SLOTS` reference over a smaller mapping.
    ///
    /// # Safety
    /// Caller must provide 64-byte aligned, exclusively writable, zero-initialized memory of at
    /// least `shm_region_byte_size(max_slots)` bytes, with `1 <= max_slots <= MAX_VST3_SLOTS`.
    pub unsafe fn init_dynamic_in_place(base_ptr: *mut u8, sample_rate: u32, max_slots: usize) {
        debug_assert!((1..=MAX_VST3_SLOTS).contains(&max_slots));
        let header = unsafe { &mut *base_ptr.cast::<ShmHeader>() };
        header.magic = SHM_MAGIC;
        header.protocol_version = SHM_PROTOCOL_VERSION;
        header.max_slots = max_slots as u32;
        header.max_block_size = SHM_MAX_BLOCK_SIZE as u32;
        header.sample_rate = sample_rate;
        header.worker_pid = 0;
        header.active_slot_cmd = AtomicI32::new(-1);
        header.shutdown_flag = AtomicU32::new(0);
        header.worker_waiting = AtomicU32::new(0);
        header.host_waiting = AtomicU32::new(0);
        header.heartbeat_seq = AtomicU64::new(0);
        header.total_processed_blocks = AtomicU64::new(0);
        header._pad = 0;

        let slots_ptr = unsafe {
            base_ptr
                .add(std::mem::size_of::<ShmHeader>())
                .cast::<ShmPluginSlot>()
        };
        for idx in 0..max_slots {
            let slot = unsafe { &mut *slots_ptr.add(idx) };
            slot.slot_state = AtomicU32::new(SLOT_STATE_EMPTY);
            slot.reported_latency_samples = AtomicU32::new(0);
            slot.last_process_us = AtomicU32::new(0);
            slot.num_frames = 0;
            slot.req_seq = AtomicU64::new(0);
            slot.resp_seq = AtomicU64::new(0);
            slot.midi_event_count = 0;
            slot.parameter_count = 0;
            slot.flags = 0;
            slot.bpm = 120.0;
            slot.playhead_sample = 0;
            slot.playhead_beat = 0.0;
        }
    }

    /// Initializes a zeroed full `ShmRegion` in place so callers never place the >1 MiB struct on stack.
    ///
    /// # Safety
    /// Caller must provide valid, exclusively writable, zero-initialized memory of at least `size_of::<ShmRegion>()`.
    pub unsafe fn init_in_place(ptr: *mut Self, sample_rate: u32) {
        unsafe { Self::init_dynamic_in_place(ptr.cast::<u8>(), sample_rate, MAX_VST3_SLOTS) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{align_of, offset_of, size_of};

    #[test]
    fn verify_c_abi_layout_exact_sizes_and_offsets() {
        assert_eq!(align_of::<ShmHeader>(), 64);
        assert_eq!(size_of::<ShmHeader>(), 64);
        assert_eq!(offset_of!(ShmHeader, magic), 0);
        assert_eq!(offset_of!(ShmHeader, protocol_version), 4);
        assert_eq!(offset_of!(ShmHeader, max_slots), 8);
        assert_eq!(offset_of!(ShmHeader, max_block_size), 12);
        assert_eq!(offset_of!(ShmHeader, sample_rate), 16);
        assert_eq!(offset_of!(ShmHeader, worker_pid), 20);
        assert_eq!(offset_of!(ShmHeader, active_slot_cmd), 24);
        assert_eq!(offset_of!(ShmHeader, shutdown_flag), 28);
        assert_eq!(offset_of!(ShmHeader, worker_waiting), 32);
        assert_eq!(offset_of!(ShmHeader, host_waiting), 36);
        assert_eq!(offset_of!(ShmHeader, heartbeat_seq), 40);
        assert_eq!(offset_of!(ShmHeader, total_processed_blocks), 48);
        assert_eq!(offset_of!(ShmHeader, _pad), 56);

        assert_eq!(size_of::<ShmMidiEvent>(), 8);
        assert_eq!(align_of::<ShmMidiEvent>(), 4);

        assert_eq!(align_of::<ShmPluginSlot>(), 64);
        assert_eq!(size_of::<ShmParamEvent>(), 12);
        assert_eq!(align_of::<ShmParamEvent>(), 4);
        assert_eq!(size_of::<ShmStereoBus>(), 4096);
        assert_eq!(offset_of!(ShmPluginSlot, input_bus_mask), 34944);
        assert_eq!(offset_of!(ShmPluginSlot, aux_inputs), 35008);
        assert_eq!(offset_of!(ShmPluginSlot, aux_outputs), 63680);
        assert_eq!(size_of::<ShmPluginSlot>(), 92352);
        assert_eq!(offset_of!(ShmPluginSlot, slot_state), 0);
        assert_eq!(offset_of!(ShmPluginSlot, reported_latency_samples), 4);
        assert_eq!(offset_of!(ShmPluginSlot, last_process_us), 8);
        assert_eq!(offset_of!(ShmPluginSlot, num_frames), 12);
        assert_eq!(offset_of!(ShmPluginSlot, req_seq), 16);
        assert_eq!(offset_of!(ShmPluginSlot, resp_seq), 24);
        assert_eq!(offset_of!(ShmPluginSlot, midi_event_count), 32);
        assert_eq!(offset_of!(ShmPluginSlot, flags), 36);
        assert_eq!(offset_of!(ShmPluginSlot, bpm), 40);
        assert_eq!(offset_of!(ShmPluginSlot, playhead_sample), 48);
        assert_eq!(offset_of!(ShmPluginSlot, playhead_beat), 56);
        assert_eq!(offset_of!(ShmPluginSlot, midi_events), 64);
        assert_eq!(offset_of!(ShmPluginSlot, in_l), 2_112);
        assert_eq!(offset_of!(ShmPluginSlot, in_r), 4_160);
        assert_eq!(offset_of!(ShmPluginSlot, out_l), 6_208);
        assert_eq!(offset_of!(ShmPluginSlot, out_r), 8_256);
        assert_eq!(offset_of!(ShmPluginSlot, parameter_count), 10_304);
        assert_eq!(offset_of!(ShmPluginSlot, parameters), 10_308);

        assert_eq!(align_of::<ShmRegion>(), 64);
        assert_eq!(offset_of!(ShmRegion, header), 0);
        assert_eq!(offset_of!(ShmRegion, slots), 64);
        assert_eq!(size_of::<ShmRegion>(), 64 + MAX_VST3_SLOTS * size_of::<ShmPluginSlot>());
        assert_eq!(shm_region_byte_size(1), 64 + 92_352);
        assert_eq!(shm_region_byte_size(MAX_VST3_SLOTS), size_of::<ShmRegion>());
    }
}
