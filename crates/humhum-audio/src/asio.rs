use humhum_schema::device::{AudioDeviceInfo, AudioSettings};
use std::cell::UnsafeCell;
use std::ffi::{OsStr, c_void};
use std::os::windows::{ffi::OsStrExt, process::CommandExt};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::ptr::{NonNull, null_mut};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
    PAGE_READWRITE, UnmapViewOfFile,
};

const MAGIC: u32 = 0x4841_5349;
const VERSION: u32 = 2;
const CAPACITY: usize = 16_384;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const MAX_CHANNELS: usize = 16;
type Frame = [f32; MAX_CHANNELS];

#[repr(C, align(64))]
struct Ring {
    read: AtomicU32,
    write: AtomicU32,
    samples: UnsafeCell<[Frame; CAPACITY]>,
}

impl Ring {
    fn available(&self) -> usize {
        self.write.load(Ordering::Acquire).wrapping_sub(self.read.load(Ordering::Relaxed)) as usize
    }

    fn occupied(&self) -> usize {
        self.write.load(Ordering::Relaxed).wrapping_sub(self.read.load(Ordering::Acquire)) as usize
    }

    fn push_output(&self, samples: &[f32], channels: usize) {
        let mut head = self.write.load(Ordering::Relaxed);
        for frame in samples.chunks_exact(channels) {
            let slot = head as usize & (CAPACITY - 1);
            // This process is the sole output producer and uses only space released by the reader.
            unsafe { (&mut (*self.samples.get())[slot])[..channels].copy_from_slice(frame); }
            head = head.wrapping_add(1);
        }
        self.write.store(head, Ordering::Release);
    }

    fn read_input(&self, mut consume: impl FnMut(Frame) -> Result<(), String>) -> Result<usize, String> {
        let count = self.available().min(CAPACITY);
        let mut head = self.read.load(Ordering::Relaxed);
        for _ in 0..count {
            let slot = head as usize & (CAPACITY - 1);
            // The driver cannot write over a slot until the reader releases it below.
            consume(unsafe { (*self.samples.get())[slot] })?;
            head = head.wrapping_add(1);
        }
        self.read.store(head, Ordering::Release);
        Ok(count)
    }
}

#[repr(C, align(64))]
struct Shared {
    magic: u32,
    version: u32,
    stop: AtomicU32,
    status: AtomicU32,
    buffer_frames: AtomicU32,
    input_channels: AtomicU32,
    output_channels: AtomicU32,
    capture: AtomicU32,
    xruns: AtomicU32,
    overruns: AtomicU32,
    error: UnsafeCell<[u8; 256]>,
    output: Ring,
    input: Ring,
}

const _: () = {
    assert!(std::mem::size_of::<Ring>() == 1_048_640);
    assert!(std::mem::size_of::<Shared>() == 2_097_600);
    assert!(std::mem::offset_of!(Shared, output) == 320);
    assert!(std::mem::offset_of!(Shared, input) == 1_048_960);
};

struct Mapping {
    view: NonNull<Shared>,
    handle: HANDLE,
    reader_active: AtomicBool,
}

// Both process sides only touch samples in slots exclusively owned by the
// producer or consumer, with Release/Acquire publication of each index.
unsafe impl Send for Mapping {}
unsafe impl Sync for Mapping {}

impl Mapping {
    fn open(name: &OsStr) -> Result<Self, String> {
        let name: Vec<u16> = name.encode_wide().chain(std::iter::once(0)).collect();
        let size = std::mem::size_of::<Shared>();
        let handle = unsafe { CreateFileMappingW(INVALID_HANDLE_VALUE, null_mut(), PAGE_READWRITE, 0, size as u32, name.as_ptr()) };
        if handle.is_null() { return Err(std::io::Error::last_os_error().to_string()); }
        let address = unsafe { MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, size) };
        let Some(view) = NonNull::new(address.Value.cast::<Shared>()) else {
            let error = std::io::Error::last_os_error().to_string();
            unsafe { CloseHandle(handle); }
            return Err(error);
        };
        unsafe {
            std::ptr::write_bytes(view.as_ptr().cast::<u8>(), 0, size);
            std::ptr::addr_of_mut!((*view.as_ptr()).magic).write(MAGIC);
            std::ptr::addr_of_mut!((*view.as_ptr()).version).write(VERSION);
        }
        Ok(Self { view, handle, reader_active: AtomicBool::new(false) })
    }

    fn shared(&self) -> &Shared {
        unsafe { self.view.as_ref() }
    }

    fn error(&self) -> String {
        // The worker publishes the error bytes before publishing status=2.
        let raw = unsafe { &*self.shared().error.get() };
        String::from_utf8_lossy(raw.split(|byte| *byte == 0).next().unwrap_or_default()).into_owned()
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        unsafe {
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.view.as_ptr().cast::<c_void>() });
            CloseHandle(self.handle);
        }
    }
}

fn executable() -> Option<PathBuf> {
    let executable = std::env::var_os("HUMHUM_ASIO_WORKER").map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok().map(|exe| exe.with_file_name("humhum-asio-io-worker.exe")))?;
    executable.is_file().then_some(executable)
}

pub(crate) fn devices() -> Result<Vec<AudioDeviceInfo>, String> {
    let executable = executable().ok_or("The isolated ASIO worker is missing")?;
    let output = Command::new(executable).arg("--list").creation_flags(CREATE_NO_WINDOW)
        .output().map_err(|error| error.to_string())?;
    if !output.status.success() { return Err("Could not enumerate ASIO drivers".into()); }
    Ok(String::from_utf8_lossy(&output.stdout).lines().filter_map(|line| {
        let (id, name) = line.split_once('\t')?;
        Some(AudioDeviceInfo { id: id.into(), name: name.into(), sample_rates: vec![], buffer_min: None, buffer_max: None, channels: None })
    }).collect())
}

pub(crate) struct Output {
    mapping: Arc<Mapping>,
    child: Child,
    name: String,
    frames: usize,
    rate: u32,
}

impl Output {
    pub(crate) fn open(settings: &AudioSettings, rate: u32) -> Result<Self, String> {
        let installed = devices()?;
        let selected = settings.output_device.as_ref().or(settings.input_device.as_ref());
        let device = installed.iter().find(|device| selected.is_none_or(|id| &device.id == id))
            .ok_or("No selected ASIO driver is installed")?;
        if settings.input_device.as_ref().is_some_and(|input| input != &device.id) {
            return Err("ASIO input and output must use the same driver".into());
        }
        let unique = format!("Local\\humhum-asio-{}", uuid::Uuid::new_v4());
        let mapping = Arc::new(Mapping::open(OsStr::new(&unique))?);
        let child = Command::new(executable().ok_or("The isolated ASIO worker is missing")?)
            .args(["--stream", &unique, &device.id, &rate.to_string(),
                &settings.buffer_size.unwrap_or(0).to_string(), &std::process::id().to_string()])
            .creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
            .spawn().map_err(|error| error.to_string())?;
        let mut output = Self { mapping, child, name: device.name.clone(), frames: 0, rate };
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let shared = output.mapping.shared();
            match shared.status.load(Ordering::Acquire) {
                1 => {
                    output.frames = shared.buffer_frames.load(Ordering::Acquire) as usize;
                    if !(1..=MAX_CHANNELS).contains(&output.channels()) { return Err("Invalid ASIO output channel count".into()); }
                    if !(1..=4096).contains(&output.frames) { return Err("Invalid ASIO stream buffer size".into()); }
                    return Ok(output);
                }
                2 => return Err(output.mapping.error()),
                _ if Instant::now() > deadline => return Err("ASIO worker did not open the device within five seconds".into()),
                _ if output.child.try_wait().ok().flatten().is_some() => return Err("ASIO worker exited while opening the device".into()),
                _ => std::thread::sleep(Duration::from_millis(5)),
            }
        }
    }

    pub(crate) fn name(&self) -> &str { &self.name }
    pub(crate) fn channels(&self) -> usize { self.mapping.shared().output_channels.load(Ordering::Acquire) as usize }

    pub(crate) fn capture(&self) -> Option<CaptureEndpoint> {
        (self.mapping.shared().input_channels.load(Ordering::Acquire) > 0)
            .then(|| CaptureEndpoint { mapping: Arc::clone(&self.mapping), rate: self.rate })
    }

    pub(crate) fn run(&mut self, stop: &AtomicBool, mut process: impl FnMut(&mut [f32]), mut on_xruns: impl FnMut(u32)) {
        let channels = self.channels();
        let mut samples = vec![0.0; self.frames * channels];
        let mut observed = Instant::now();
        while !stop.load(Ordering::Acquire) {
            let shared = self.mapping.shared();
            if shared.status.load(Ordering::Acquire) != 1 { break; }
            if observed.elapsed() >= Duration::from_millis(100) {
                if self.child.try_wait().ok().flatten().is_some() {
                    shared.stop.store(1, Ordering::Release);
                    break;
                }
                observed = Instant::now();
            }
            if shared.output.occupied() < self.frames {
                process(&mut samples);
                shared.output.push_output(&samples, channels);
                on_xruns(shared.xruns.load(Ordering::Relaxed));
            } else {
                std::thread::sleep(Duration::from_micros(300));
            }
        }
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        self.mapping.shared().stop.store(1, Ordering::Release);
        let deadline = Instant::now() + Duration::from_millis(500);
        while matches!(self.child.try_wait(), Ok(None)) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        if matches!(self.child.try_wait(), Ok(None)) { let _ = self.child.kill(); }
        let _ = self.child.wait();
    }
}

#[derive(Clone)]
pub struct CaptureEndpoint {
    mapping: Arc<Mapping>,
    rate: u32,
}

impl CaptureEndpoint {
    pub fn channels(&self) -> u16 { self.mapping.shared().input_channels.load(Ordering::Acquire) as u16 }

    pub(crate) fn open(self) -> Result<Capture, String> {
        let shared = self.mapping.shared();
        if shared.status.load(Ordering::Acquire) != 1 || shared.stop.load(Ordering::Acquire) != 0 {
            return Err("ASIO input is disconnected".into());
        }
        if self.mapping.reader_active.swap(true, Ordering::AcqRel) {
            return Err("The current ASIO input already has a recorder".into());
        }
        // One recorder is managed by the daemon, so only it consumes the input ring.
        shared.input.read.store(shared.input.write.load(Ordering::Acquire), Ordering::Release);
        let overruns = shared.overruns.load(Ordering::Acquire);
        Ok(Capture { endpoint: self, overruns })
    }
}

pub(crate) struct Capture {
    endpoint: CaptureEndpoint,
    overruns: u32,
}

impl Capture {
    pub(crate) fn rate(&self) -> u32 { self.endpoint.rate }
    pub(crate) fn channels(&self) -> u16 {
        self.endpoint.mapping.shared().input_channels.load(Ordering::Acquire) as u16
    }

    pub(crate) fn set_running(&self, active: bool) {
        self.endpoint.mapping.shared().capture.store(u32::from(active), Ordering::Release);
    }

    pub(crate) fn read(&self, mut consume: impl FnMut(&[f32]) -> Result<(), String>) -> Result<usize, String> {
        let shared = self.endpoint.mapping.shared();
        if shared.status.load(Ordering::Acquire) != 1 || shared.stop.load(Ordering::Acquire) != 0
            || shared.overruns.load(Ordering::Acquire) != self.overruns {
            return Err("ASIO input overflowed or the driver disconnected".into());
        }
        let channels = usize::from(self.channels()).min(MAX_CHANNELS);
        shared.input.read_input(|frame| consume(&frame[..channels]))
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.set_running(false);
        self.endpoint.mapping.reader_active.store(false, Ordering::Release);
    }
}

#[cfg(test)]
pub(crate) fn loopback_capture(channels: u16) -> (Capture, impl FnMut(&[f32])) {
    let name = format!("Local\\humhum-asio-input-test-{}", uuid::Uuid::new_v4());
    let mapping = Arc::new(Mapping::open(OsStr::new(&name)).unwrap());
    mapping.shared().status.store(1, Ordering::Release);
    mapping.shared().input_channels.store(u32::from(channels), Ordering::Release);
    let capture = CaptureEndpoint { mapping: Arc::clone(&mapping), rate: 48_000 }.open().unwrap();
    (capture, move |samples| mapping.shared().input.push_output(samples, usize::from(channels)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sixteen_channel_asio_mapping_preserves_native_channel_order() {
        let name = format!("Local\\humhum-asio-test-{}", uuid::Uuid::new_v4());
        let mapping = Mapping::open(OsStr::new(&name)).unwrap();
        let ring = &mapping.shared().output;
        let input: Vec<_> = (0..32).map(|i| i as f32 / 32.).collect();
        ring.push_output(&input, MAX_CHANNELS);
        let mut output = Vec::new();
        assert_eq!(ring.read_input(|frame| { output.extend(frame); Ok(()) }).unwrap(), 2);
        assert_eq!(input, output);
        assert_eq!(ring.occupied(), 0);
    }
}
