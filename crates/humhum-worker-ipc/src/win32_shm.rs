use crate::shm_layout::{
    FLAG_OFFLINE, MAX_VST3_SLOTS, SHM_MAGIC, SHM_MAX_BLOCK_SIZE, SHM_MAX_MIDI_EVENTS,
    SHM_MAX_PARAM_EVENTS, SHM_PROTOCOL_VERSION, SLOT_STATE_EMPTY, SLOT_STATE_FAULTED,
    SLOT_STATE_READY, ShmHeader, ShmPluginSlot, ShmRegion, Vst3Block, shm_region_byte_size,
};
use crate::IpcRtError;
use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::ptr::{NonNull, null_mut};
use std::sync::atomic::{AtomicBool, Ordering, fence};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, GetLastError, HANDLE,
    INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
    PAGE_READWRITE, UnmapViewOfFile,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE,
    PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, INFINITE, SetEvent, WaitForSingleObject,
};

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

pub struct Win32Event {
    handle: HANDLE,
}

unsafe impl Send for Win32Event {}
unsafe impl Sync for Win32Event {}

impl Win32Event {
    pub fn create(name: &str) -> io::Result<Self> {
        let wide = to_wide_null(name);
        let handle = unsafe { CreateEventW(null_mut(), 0, 0, wide.as_ptr()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { handle })
    }

    #[inline]
    pub fn signal(&self) {
        unsafe {
            SetEvent(self.handle);
        }
    }

    #[inline]
    pub fn wait_ms(&self, timeout_ms: u32) -> bool {
        let res = unsafe { WaitForSingleObject(self.handle, timeout_ms) };
        res == WAIT_OBJECT_0
    }
}

impl Drop for Win32Event {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                CloseHandle(self.handle);
            }
        }
    }
}

pub struct ShmHostRegion {
    mapping: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    base: NonNull<u8>,
    max_slots: usize,
    mapped_bytes: usize,
}

unsafe impl Send for ShmHostRegion {}
unsafe impl Sync for ShmHostRegion {}

impl ShmHostRegion {
    pub fn create(name: &str, sample_rate: u32) -> io::Result<Self> {
        Self::create_with_slots(name, sample_rate, MAX_VST3_SLOTS)
    }

    pub fn create_with_slots(name: &str, sample_rate: u32, max_slots: usize) -> io::Result<Self> {
        if !(1..=MAX_VST3_SLOTS).contains(&max_slots) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("SHM slot count {max_slots} must be in 1..={MAX_VST3_SLOTS}"),
            ));
        }
        let total_size = shm_region_byte_size(max_slots);
        let size_high = ((total_size as u64) >> 32) as u32;
        let size_low = (total_size as u64 & 0xFFFF_FFFF) as u32;
        let wide = to_wide_null(name);

        let mapping = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                null_mut(),
                PAGE_READWRITE,
                size_high,
                size_low,
                wide.as_ptr(),
            )
        };
        if mapping.is_null() {
            return Err(io::Error::last_os_error());
        }

        let view = unsafe { MapViewOfFile(mapping, FILE_MAP_ALL_ACCESS, 0, 0, total_size) };
        if view.Value.is_null() {
            let err = io::Error::last_os_error();
            unsafe {
                CloseHandle(mapping);
            }
            return Err(err);
        }

        // Zero memory and initialize ShmHeader & the active `max_slots` slot fields in place.
        unsafe {
            std::ptr::write_bytes(view.Value.cast::<u8>(), 0, total_size);
            ShmRegion::init_dynamic_in_place(view.Value.cast::<u8>(), sample_rate, max_slots);
        }

        let Some(base) = NonNull::new(view.Value.cast::<u8>()) else {
            return Err(io::Error::other("MapViewOfFile returned null pointer"));
        };

        Ok(Self {
            mapping,
            view,
            base,
            max_slots,
            mapped_bytes: total_size,
        })
    }

    #[inline]
    #[must_use]
    pub fn max_slots(&self) -> usize {
        self.max_slots
    }

    #[inline]
    #[must_use]
    pub fn mapped_bytes(&self) -> usize {
        self.mapped_bytes
    }

    #[inline]
    pub fn header(&self) -> &ShmHeader {
        unsafe { self.base.cast::<ShmHeader>().as_ref() }
    }

    #[inline]
    pub fn slots(&self) -> &[ShmPluginSlot] {
        unsafe {
            std::slice::from_raw_parts(
                self.base
                    .as_ptr()
                    .add(std::mem::size_of::<ShmHeader>())
                    .cast::<ShmPluginSlot>(),
                self.max_slots,
            )
        }
    }

    pub fn verify_magic(&self) -> bool {
        let h = self.header();
        h.magic == SHM_MAGIC
            && h.protocol_version == SHM_PROTOCOL_VERSION
            && h.max_slots == self.max_slots as u32
    }

    pub fn set_slot_empty(&self, slot_idx: usize) {
        if let Some(slot) = self.slots().get(slot_idx) {
            slot.slot_state.store(SLOT_STATE_EMPTY, Ordering::Release);
            slot.reported_latency_samples.store(0, Ordering::Release);
        }
    }

    pub fn slot_latency(&self, slot_idx: usize) -> u32 {
        self.slots()
            .get(slot_idx)
            .map_or(0, |s| s.reported_latency_samples.load(Ordering::Acquire))
    }

    pub fn slot_state(&self, slot_idx: usize) -> u32 {
        self.slots()
            .get(slot_idx)
            .map_or(SLOT_STATE_EMPTY, |s| s.slot_state.load(Ordering::Acquire))
    }

    fn slot_ptr(&self, slot_idx: usize) -> Result<*mut ShmPluginSlot, IpcRtError> {
        if slot_idx >= self.max_slots {
            return Err(IpcRtError::SlotNotReady);
        }
        Ok(unsafe {
            self.base
                .as_ptr()
                .add(std::mem::size_of::<ShmHeader>())
                .cast::<ShmPluginSlot>()
                .add(slot_idx)
        })
    }

    /// # Safety
    /// Only one host thread may submit and collect audio for this mapping.
    pub unsafe fn submit_audio(&self, slot_idx: usize, block: Vst3Block<'_>, req_event: &Win32Event) -> Result<u64, IpcRtError> {
        if block.parameters.len() > SHM_MAX_PARAM_EVENTS { return Err(IpcRtError::AutomationCapacity); }
        let header = self.header();
        if header.shutdown_flag.load(Ordering::Acquire) != 0 {
            return Err(IpcRtError::WorkerDead);
        }
        let slot = self.slot_ptr(slot_idx)?;
        let (state, request, response) = unsafe { (
            (*slot).slot_state.load(Ordering::Acquire),
            (*slot).req_seq.load(Ordering::Relaxed),
            (*slot).resp_seq.load(Ordering::Acquire),
        ) };
        check_ready(state)?;
        if response != request || header.active_slot_cmd.load(Ordering::Acquire) >= 0 {
            return Err(IpcRtError::Busy);
        }

        let n = block.frames.min(SHM_MAX_BLOCK_SIZE);
        let mut input_mask = 0u32;
        if u32::from(block.output_mask) & !0xfe != 0 { return Err(IpcRtError::InvalidBus); }
        for input in block.auxiliary_inputs {
            if !(1..=crate::AUX_BUSES).contains(&usize::from(input.index))
                || input_mask & (1 << input.index) != 0 || input.left.len() < n || input.right.len() < n {
                return Err(IpcRtError::InvalidBus);
            }
            input_mask |= 1 << input.index;
        }
        let midi_n = block.midi.len().min(SHM_MAX_MIDI_EVENTS);
        let next_seq = request.wrapping_add(1);
        unsafe {
            (*slot).num_frames = n as u32;
            (*slot).input_bus_mask = input_mask;
            (*slot).output_bus_mask = u32::from(block.output_mask);
            for input in block.auxiliary_inputs {
                let bus = &mut (&mut (*slot).aux_inputs)[usize::from(input.index) - 1];
                bus.left[..n].copy_from_slice(&input.left[..n]);
                bus.right[..n].copy_from_slice(&input.right[..n]);
            }
            (*slot).midi_event_count = midi_n as u32;
            (*slot).parameter_count = block.parameters.len() as u32;
            (*slot).flags = block.flags;
            (*slot).bpm = block.bpm;
            (*slot).playhead_sample = block.playhead_sample;
            (*slot).playhead_beat = block.playhead_beat;
            (&mut (*slot).midi_events)[..midi_n].copy_from_slice(&block.midi[..midi_n]);
            (&mut (*slot).parameters)[..block.parameters.len()].copy_from_slice(block.parameters);
            let left = &mut (&mut (*slot).in_l)[..n];
            let right = &mut (&mut (*slot).in_r)[..n];
            let left_frames = n.min(block.left.len());
            let right_frames = n.min(block.right.len());
            left[..left_frames].copy_from_slice(&block.left[..left_frames]);
            left[left_frames..].fill(0.0);
            right[..right_frames].copy_from_slice(&block.right[..right_frames]);
            right[right_frames..].fill(0.0);
            (*slot).req_seq.store(next_seq, Ordering::Release);
        }
        header.active_slot_cmd.store(slot_idx as i32, Ordering::SeqCst);

        fence(Ordering::SeqCst);
        if header.worker_waiting.load(Ordering::SeqCst) != 0 {
            req_event.signal();
        }
        Ok(next_seq)
    }

    /// # Safety
    /// The same host thread must have submitted this sequence and must collect before reusing it.
    pub unsafe fn poll_audio(&self, slot_idx: usize, seq: u64, left: &mut [f32], right: &mut [f32]) -> Result<Option<u32>, IpcRtError> {
        let slot = self.slot_ptr(slot_idx)?;
        unsafe {
            if (*slot).resp_seq.load(Ordering::Acquire) != seq {
                return Ok(None);
            }
            check_ready((*slot).slot_state.load(Ordering::Acquire))?;
            let n = ((*slot).num_frames as usize).min(SHM_MAX_BLOCK_SIZE).min(left.len()).min(right.len());
            left[..n].copy_from_slice(&(&(*slot).out_l)[..n]);
            right[..n].copy_from_slice(&(&(*slot).out_r)[..n]);
            Ok(Some((*slot).reported_latency_samples.load(Ordering::Acquire)))
        }
    }

    /// Synchronous slot processing for offline work.
    ///
    /// # Safety
    /// The caller holds the slot between its successful poll and the next submission.
    pub unsafe fn read_aux_output(&self, slot_idx: usize, bus: u16, left: &mut [f32], right: &mut [f32]) -> Result<(), IpcRtError> {
        if !(1..=crate::AUX_BUSES).contains(&usize::from(bus)) { return Err(IpcRtError::InvalidBus); }
        let slot = self.slot_ptr(slot_idx)?;
        unsafe {
            if (*slot).output_bus_mask & (1 << bus) == 0 { return Err(IpcRtError::InvalidBus); }
            let n = ((*slot).num_frames as usize).min(SHM_MAX_BLOCK_SIZE).min(left.len()).min(right.len());
            let port = &(&(*slot).aux_outputs)[usize::from(bus) - 1];
            left[..n].copy_from_slice(&port.left[..n]);
            right[..n].copy_from_slice(&port.right[..n]);
        }
        Ok(())
    }

    /// Synchronous slot processing for offline work.
    ///
    /// # Safety
    /// Caller must ensure only a single audio execution thread invokes this at a time.
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn process_slot_rt(
        &self,
        slot_idx: usize,
        block: Vst3Block<'_>,
        out_l: &mut [f32],
        out_r: &mut [f32],
        req_event: &Win32Event,
        resp_event: &Win32Event,
        timeout_ms: u32,
    ) -> Result<u32, IpcRtError> {
        let frames = block.frames.min(SHM_MAX_BLOCK_SIZE);
        let spin_iters = if block.flags & FLAG_OFFLINE != 0 { 4_000 } else { 400 };
        let result = (|| {
            let seq = unsafe { self.submit_audio(slot_idx, block, req_event)? };
            let slot = self.slot_ptr(slot_idx)?;
            let response = unsafe { &(*slot).resp_seq };
            for _ in 0..spin_iters {
                if response.load(Ordering::Acquire) == seq {
                    return unsafe { self.poll_audio(slot_idx, seq, out_l, out_r) }?.ok_or(IpcRtError::Timeout);
                }
                std::hint::spin_loop();
            }
            let waiting = &self.header().host_waiting;
            let deadline = Instant::now() + Duration::from_millis(u64::from(timeout_ms));
            loop {
                waiting.store(1, Ordering::SeqCst);
                if response.load(Ordering::SeqCst) == seq {
                    waiting.store(0, Ordering::Release);
                    return unsafe { self.poll_audio(slot_idx, seq, out_l, out_r) }?.ok_or(IpcRtError::Timeout);
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    waiting.store(0, Ordering::Release);
                    return Err(IpcRtError::Timeout);
                }
                resp_event.wait_ms(remaining.as_millis().max(1) as u32);
            }
        })();
        if result.is_err() {
            out_l.iter_mut().take(frames).for_each(|sample| *sample = 0.0);
            out_r.iter_mut().take(frames).for_each(|sample| *sample = 0.0);
        }
        result
    }
}

fn check_ready(state: u32) -> Result<(), IpcRtError> {
    match state {
        SLOT_STATE_READY => Ok(()),
        SLOT_STATE_FAULTED => Err(IpcRtError::SlotFaulted),
        _ => Err(IpcRtError::SlotNotReady),
    }
}

impl Drop for ShmHostRegion {
    fn drop(&mut self) {
        self.header().shutdown_flag.store(1, Ordering::Release);
        unsafe {
            if !self.view.Value.is_null() {
                UnmapViewOfFile(self.view);
            }
            if !self.mapping.is_null() {
                CloseHandle(self.mapping);
            }
        }
    }
}

pub struct NamedPipeServer {
    pipe: HANDLE,
    io_event: HANDLE,
    read_buf: Vec<u8>,
}

unsafe impl Send for NamedPipeServer {}

impl NamedPipeServer {
    pub fn create(pipe_name: &str) -> io::Result<Self> {
        let wide = to_wide_null(pipe_name);
        let pipe = unsafe {
            CreateNamedPipeW(
                wide.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                1,
                512 * 1024,
                512 * 1024,
                0,
                null_mut(),
            )
        };
        if pipe == INVALID_HANDLE_VALUE || pipe.is_null() {
            return Err(io::Error::last_os_error());
        }

        let io_event = unsafe { CreateEventW(null_mut(), 1, 0, null_mut()) };
        if io_event.is_null() {
            let err = io::Error::last_os_error();
            unsafe {
                CloseHandle(pipe);
            }
            return Err(err);
        }

        Ok(Self {
            pipe,
            io_event,
            read_buf: Vec::with_capacity(4096),
        })
    }

    pub(crate) fn wait_for_connection(
        &self,
        timeout: Duration,
        cancel: Option<&AtomicBool>,
    ) -> io::Result<()> {
        let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
        ov.hEvent = self.io_event;
        let ok = unsafe { ConnectNamedPipe(self.pipe, &mut ov) };
        if ok != 0 {
            return Ok(());
        }
        let err = unsafe { GetLastError() };
        if err == ERROR_PIPE_CONNECTED {
            return Ok(());
        }
        if err != ERROR_IO_PENDING {
            return Err(io::Error::from_raw_os_error(err as i32));
        }

        self.wait_io(&mut ov, Instant::now() + timeout, cancel)?;
        Ok(())
    }

    pub(crate) fn write_line(
        &self,
        line: &str,
        timeout: Duration,
        cancel: Option<&AtomicBool>,
    ) -> io::Result<()> {
        let mut payload = Vec::with_capacity(line.len() + 1);
        payload.extend_from_slice(line.as_bytes());
        if !payload.ends_with(b"\n") {
            payload.push(b'\n');
        }

        let mut offset = 0usize;
        let deadline = Instant::now() + timeout;
        while offset < payload.len() {
            let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
            ov.hEvent = self.io_event;
            let mut written = 0u32;
            let chunk = &payload[offset..];
            let ok = unsafe {
                WriteFile(
                    self.pipe,
                    chunk.as_ptr(),
                    chunk.len().min(u32::MAX as usize) as u32,
                    &mut written,
                    &mut ov,
                )
            };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                if err != ERROR_IO_PENDING {
                    return Err(io::Error::from_raw_os_error(err as i32));
                }
                written = self.wait_io(&mut ov, deadline, cancel)?;
            }
            if written == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "VST3 worker pipe write returned zero bytes",
                ));
            }
            offset += written as usize;
        }
        Ok(())
    }

    pub(crate) fn read_line(
        &mut self,
        timeout: Duration,
        cancel: Option<&AtomicBool>,
    ) -> io::Result<String> {
        let deadline = Instant::now() + timeout;
        let mut temp = [0u8; 8192];

        loop {
            if let Some(pos) = self.read_buf.iter().position(|&b| b == b'\n') {
                let mut line_bytes: Vec<u8> = self.read_buf.drain(..=pos).collect();
                if line_bytes.ends_with(b"\n") {
                    line_bytes.pop();
                }
                if line_bytes.ends_with(b"\r") {
                    line_bytes.pop();
                }
                return String::from_utf8(line_bytes)
                    .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e));
            }

            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "named pipe read timed out",
                ));
            }

            let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
            ov.hEvent = self.io_event;
            let mut bytes_read = 0u32;
            let ok = unsafe {
                ReadFile(
                    self.pipe,
                    temp.as_mut_ptr(),
                    temp.len() as u32,
                    &mut bytes_read,
                    &mut ov,
                )
            };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                if err != ERROR_IO_PENDING {
                    return Err(io::Error::from_raw_os_error(err as i32));
                }
                bytes_read = self.wait_io(&mut ov, deadline, cancel)?;
            }

            if bytes_read == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "VST3 worker closed control pipe",
                ));
            }
            self.read_buf
                .extend_from_slice(&temp[..bytes_read as usize]);
        }
    }

    fn wait_io(
        &self,
        operation: &mut OVERLAPPED,
        deadline: Instant,
        cancel: Option<&AtomicBool>,
    ) -> io::Result<u32> {
        let mut bytes = 0;
        let error = loop {
            if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
                break io::Error::new(io::ErrorKind::Interrupted, "VST3 scan cancelled");
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break io::Error::new(
                    io::ErrorKind::TimedOut,
                    "VST3 worker pipe deadline exceeded",
                );
            }
            let ms = remaining.as_millis().clamp(
                1,
                if cancel.is_some() {
                    50
                } else {
                    u128::from(INFINITE - 1)
                },
            ) as u32;
            match unsafe { WaitForSingleObject(self.io_event, ms) } {
                WAIT_OBJECT_0 => {
                    return if unsafe { GetOverlappedResult(self.pipe, operation, &mut bytes, 0) }
                        != 0
                    {
                        Ok(bytes)
                    } else {
                        Err(io::Error::last_os_error())
                    };
                }
                WAIT_TIMEOUT => {}
                _ => break io::Error::last_os_error(),
            }
        };
        // The kernel can still access the OVERLAPPED and its buffers until cancellation completes.
        unsafe {
            CancelIoEx(self.pipe, operation);
            GetOverlappedResult(self.pipe, operation, &mut bytes, 1);
        }
        Err(error)
    }
}

impl Drop for NamedPipeServer {
    fn drop(&mut self) {
        unsafe {
            DisconnectNamedPipe(self.pipe);
            if !self.pipe.is_null() && self.pipe != INVALID_HANDLE_VALUE {
                CloseHandle(self.pipe);
            }
            if !self.io_event.is_null() {
                CloseHandle(self.io_event);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fault_on_the_current_reply_is_reported_immediately() {
        let tag = uuid::Uuid::new_v4();
        let host = ShmHostRegion::create(&format!("Local\\humhum-test-shm-{tag}"), 48_000).unwrap();
        let request = Win32Event::create(&format!("Local\\humhum-test-req-{tag}")).unwrap();
        let reply = Win32Event::create(&format!("Local\\humhum-test-reply-{tag}")).unwrap();
        host.slots()[0].slot_state.store(SLOT_STATE_READY, Ordering::Release);
        host.header().worker_waiting.store(1, Ordering::Release);
        let mut left = [0.5; 32];
        let mut right = [0.5; 32];
        let mapping = host.mapping as usize;
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let view = unsafe { MapViewOfFile(mapping as HANDLE, FILE_MAP_ALL_ACCESS, 0, 0, std::mem::size_of::<ShmRegion>()) };
                assert!(!view.Value.is_null());
                assert!(request.wait_ms(3_000));
                let slot = unsafe { &(*view.Value.cast::<ShmRegion>()).slots[0] };
                let seq = slot.req_seq.load(Ordering::Acquire);
                assert_ne!(seq, 0);
                slot.slot_state.store(SLOT_STATE_FAULTED, Ordering::Release);
                slot.resp_seq.store(seq, Ordering::Release);
                reply.signal();
                unsafe { UnmapViewOfFile(view); }
            });
            let received = unsafe {
                host.process_slot_rt(0, Vst3Block { auxiliary_inputs: &[], output_mask: 0,
                    frames: 32, midi: &[], parameters: &[], left: &[], right: &[], flags: FLAG_OFFLINE,
                    bpm: 120.0, playhead_sample: 0, playhead_beat: 0.0,
                }, &mut left, &mut right, &request, &reply, 3_000)
            };
            assert_eq!(received, Err(IpcRtError::SlotFaulted));
        });
        assert_eq!(left, [0.0; 32]);
        assert_eq!(right, [0.0; 32]);
    }

    #[test]
    fn single_slot_shm_maps_only_header_plus_one_slot_and_bounds_checks() {
        let tag = uuid::Uuid::new_v4();
        let host = ShmHostRegion::create_with_slots(
            &format!("Local\\humhum-test-single-shm-{tag}"),
            48_000,
            1,
        )
        .unwrap();
        let req = Win32Event::create(&format!("Local\\humhum-test-single-req-{tag}")).unwrap();
        assert_eq!(host.max_slots(), 1);
        assert_eq!(host.mapped_bytes(), shm_region_byte_size(1));
        assert!(host.verify_magic());
        assert_eq!(host.slots().len(), 1);
        host.slots()[0]
            .slot_state
            .store(SLOT_STATE_READY, Ordering::Release);

        let block = Vst3Block {
            auxiliary_inputs: &[],
            output_mask: 0,
            frames: 32,
            midi: &[],
            parameters: &[],
            left: &[],
            right: &[],
            flags: FLAG_OFFLINE,
            bpm: 120.0,
            playhead_sample: 0,
            playhead_beat: 0.0,
        };
        let out_of_bounds = unsafe { host.submit_audio(1, block, &req) };
        assert_eq!(out_of_bounds, Err(IpcRtError::SlotNotReady));
    }
}
