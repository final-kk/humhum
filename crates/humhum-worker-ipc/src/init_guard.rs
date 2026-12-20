use crate::process::IpcError;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

pub const NI_PRODUCT_SCAN_MUTEX_NAME: &str = r"Local\HumHum-NiProductScan";

const DEFAULT_INIT_GATE_TIMEOUT: Duration = Duration::from_secs(180);
const STALE_LOCK_AGE_THRESHOLD: Duration = Duration::from_secs(2);
const DEFAULT_RECHECK_DELAY: Duration = Duration::from_millis(250);
const DEFAULT_TRANSIENT_STALL_WINDOW: Duration = Duration::from_secs(3);
const QUARANTINE_RETENTION: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const BOOST_INIT_DONE: u32 = 2;

static QUARANTINE_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockCorruptionKind {
    HalfCreated { len: u64 },
    Uninitialized { init_state: u32 },
    AbandonedLocked { lock_state: u32 },
    StalledTransientLock { lock_state: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuarantinedLock {
    pub original: PathBuf,
    pub quarantined: PathBuf,
    pub kind: LockCorruptionKind,
    pub age_ms: u128,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoostIpcHealReport {
    pub quarantined: Vec<QuarantinedLock>,
    pub blocked_external: Vec<PathBuf>,
    pub errors: Vec<String>,
}

impl BoostIpcHealReport {
    #[must_use]
    pub fn format_blocked_diagnostics(&self) -> Option<String> {
        if self.blocked_external.is_empty() {
            return None;
        }
        let paths = self
            .blocked_external
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        Some(format!(
            "Native Instruments interprocess lock is held by another active process: {paths}"
        ))
    }
}

/// Returns `true` when a `.vst3` bundle exposes Steinberg's static `moduleinfo.json`
/// manifest, allowing JUCE/hosts to inspect it without `LoadLibrary` / `InitDll`.
#[must_use]
pub fn has_vst3_moduleinfo_json(path: &Path) -> bool {
    path.is_dir()
        && path
            .join("Contents")
            .join("Resources")
            .join("moduleinfo.json")
            .is_file()
}

/// Returns `true` when the module belongs to Native Instruments families known to
/// run `ProductScan` over `installed_products` and `boost_interprocess` locks on init.
#[must_use]
pub fn is_ni_product_scan_module(plugin_path: &str) -> bool {
    let lower_path = plugin_path.to_ascii_lowercase();
    if lower_path.contains("native instruments") {
        return true;
    }
    let Some(stem) = Path::new(plugin_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
    else {
        return false;
    };
    const PREFIXES: &[&str] = &[
        "kontakt",
        "komplete kontrol",
        "guitar rig",
        "maschine",
        "battery",
        "reaktor",
        "massive",
        "fm8",
        "absynth",
    ];
    PREFIXES.iter().any(|prefix| stem.starts_with(prefix))
}

fn gate_mutex_name(plugin_path: &str) -> String {
    if is_ni_product_scan_module(plugin_path) {
        return NI_PRODUCT_SCAN_MUTEX_NAME.to_owned();
    }
    let normalized = fs::canonicalize(plugin_path)
        .unwrap_or_else(|_| PathBuf::from(plugin_path))
        .to_string_lossy()
        .to_ascii_lowercase();
    let hash = fnv1a_64(normalized.as_bytes());
    format!(r"Local\HumHum-Vst3Init-{hash:016x}")
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// Cross-process serialization gate protecting `LoadLibrary`/`InitDll` for modules
/// sharing process-hostile global or filesystem locks.
pub struct PluginInitGate {
    #[cfg(windows)]
    _inner: WindowsMutexLease,
    #[cfg(not(windows))]
    _inner: LocalGateLease,
}

impl PluginInitGate {
    pub fn acquire(
        plugin_path: &str,
        timeout: Duration,
        cancel: Option<&AtomicBool>,
    ) -> Result<Self, IpcError> {
        let name = gate_mutex_name(plugin_path);
        let budget = if timeout.is_zero() {
            DEFAULT_INIT_GATE_TIMEOUT
        } else {
            timeout
        };
        #[cfg(windows)]
        {
            Ok(Self {
                _inner: WindowsMutexLease::acquire(&name, budget, cancel)?,
            })
        }
        #[cfg(not(windows))]
        {
            Ok(Self {
                _inner: LocalGateLease::acquire(&name, budget, cancel)?,
            })
        }
    }
}

#[cfg(windows)]
struct WindowsMutexLease {
    handle: std::os::windows::io::OwnedHandle,
}

#[cfg(windows)]
impl WindowsMutexLease {
    fn acquire(name: &str, timeout: Duration, cancel: Option<&AtomicBool>) -> Result<Self, IpcError> {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows_sys::Win32::Foundation::{WAIT_ABANDONED_0, WAIT_OBJECT_0, WAIT_TIMEOUT};
        use windows_sys::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};

        let wide: Vec<u16> = OsStr::new(name)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let raw = unsafe { CreateMutexW(std::ptr::null(), 0, wide.as_ptr()) };
        if raw.is_null() {
            return Err(IpcError::Io(io::Error::last_os_error()));
        }
        let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
        let deadline = Instant::now() + timeout;
        loop {
            if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
                return Err(IpcError::Io(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "VST3 initialization cancelled",
                )));
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            let step_ms = remaining.as_millis().clamp(1, 250) as u32;
            match unsafe { WaitForSingleObject(handle.as_raw_handle(), step_ms) } {
                WAIT_OBJECT_0 => return Ok(Self { handle }),
                WAIT_ABANDONED_0 => {
                    tracing::warn!(mutex = %name, "acquired abandoned VST3 initialization mutex");
                    return Ok(Self { handle });
                }
                WAIT_TIMEOUT => {
                    if Instant::now() >= deadline {
                        return Err(IpcError::Timeout(timeout));
                    }
                }
                _ => return Err(IpcError::Io(io::Error::last_os_error())),
            }
        }
    }
}

#[cfg(windows)]
impl Drop for WindowsMutexLease {
    fn drop(&mut self) {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Threading::ReleaseMutex;
        unsafe {
            ReleaseMutex(self.handle.as_raw_handle());
        }
    }
}

#[cfg(not(windows))]
mod local_gate {
    use super::*;
    use std::collections::HashMap;
    use std::sync::{Arc, Condvar, Mutex, OnceLock};

    struct LocalGateState {
        held: Mutex<bool>,
        cv: Condvar,
    }

    pub struct LocalGateLease {
        state: Arc<LocalGateState>,
    }

    impl LocalGateLease {
        pub fn acquire(
            name: &str,
            timeout: Duration,
            cancel: Option<&AtomicBool>,
        ) -> Result<Self, IpcError> {
            static GATES: OnceLock<Mutex<HashMap<String, Arc<LocalGateState>>>> = OnceLock::new();
            let registry = GATES.get_or_init(|| Mutex::new(HashMap::new()));
            let state = {
                let mut map = registry.lock().map_err(|_| IpcError::Poisoned)?;
                Arc::clone(map.entry(name.to_owned()).or_insert_with(|| {
                    Arc::new(LocalGateState {
                        held: Mutex::new(false),
                        cv: Condvar::new(),
                    })
                }))
            };
            let deadline = Instant::now() + timeout;
            let mut held = state.held.lock().map_err(|_| IpcError::Poisoned)?;
            while *held {
                if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
                    return Err(IpcError::Io(io::Error::new(
                        io::ErrorKind::Interrupted,
                        "VST3 initialization cancelled",
                    )));
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Err(IpcError::Timeout(timeout));
                }
                let wait_for = remaining.min(Duration::from_millis(100));
                let (next, _) = state
                    .cv
                    .wait_timeout(held, wait_for)
                    .map_err(|_| IpcError::Poisoned)?;
                held = next;
            }
            *held = true;
            drop(held);
            Ok(Self { state })
        }
    }

    impl Drop for LocalGateLease {
        fn drop(&mut self) {
            if let Ok(mut held) = self.state.held.lock() {
                *held = false;
                self.state.cv.notify_one();
            }
        }
    }
}

#[cfg(not(windows))]
use local_gate::LocalGateLease;

/// Performs a single pre-batch NI `boost_interprocess` lock heal if any module in `paths`
/// belongs to Native Instruments, serialized under `NI_PRODUCT_SCAN_MUTEX_NAME`.
///
/// Running this once before spawning a project-open batch avoids probing transient `.lock`
/// files while sibling workers are concurrently streaming samples in `setStateInformation`.
pub fn heal_ni_locks_for_batch<'a>(
    paths: impl IntoIterator<Item = &'a str>,
) -> Result<Option<(Duration, BoostIpcHealReport)>, IpcError> {
    let mut first_ni_path = None;
    for path in paths {
        if is_ni_product_scan_module(path) {
            first_ni_path = Some(path);
            break;
        }
    }
    let Some(ni_path) = first_ni_path else {
        return Ok(None);
    };
    let started = Instant::now();
    let _gate = PluginInitGate::acquire(ni_path, DEFAULT_INIT_GATE_TIMEOUT, None)?;
    let report = heal_ni_boost_interprocess_locks();
    Ok(Some((started.elapsed(), report)))
}

/// Inspects `%ProgramData%\boost_interprocess` for Native Instruments lock files left
/// half-created, uninitialized, or abandoned locked, and atomically quarantines them.
pub fn heal_ni_boost_interprocess_locks() -> BoostIpcHealReport {
    #[cfg(windows)]
    {
        let root = boost_interprocess_root();
        let Some(quarantine) = QUARANTINE_DIR.get() else {
            return BoostIpcHealReport {errors: vec!["插件隔离目录尚未初始化".into()],..Default::default()};
        };
        let report = inspect_and_heal_boost_interprocess_in(
            &root,
            quarantine,
            SystemTime::now(),
            DEFAULT_RECHECK_DELAY,
            DEFAULT_TRANSIENT_STALL_WINDOW,
        );
        for item in &report.quarantined {
            tracing::warn!(
                original = %item.original.display(),
                quarantined = %item.quarantined.display(),
                kind = ?item.kind,
                age_ms = item.age_ms,
                "quarantined corrupted Native Instruments boost_interprocess lock"
            );
        }
        for blocked in &report.blocked_external {
            tracing::warn!(
                lock_path = %blocked.display(),
                "Native Instruments boost_interprocess lock is locked by an active process"
            );
        }
        for error in &report.errors {
            tracing::warn!(%error, "failed while inspecting boost_interprocess lock");
        }
        report
    }
    #[cfg(not(windows))]
    {
        BoostIpcHealReport::default()
    }
}

#[cfg(windows)]
fn boost_interprocess_root() -> PathBuf {
    std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
        .join("boost_interprocess")
}

#[cfg(windows)]
static QUARANTINE_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

#[cfg(windows)]
pub fn set_quarantine_dir(path: PathBuf) -> io::Result<()> {
    if !path.is_absolute() {
        return Err(io::Error::other("插件隔离目录必须为绝对路径"));
    }
    QUARANTINE_DIR.set(path).map_err(|_| io::Error::other("插件隔离目录已初始化"))
}

#[cfg(windows)]
fn is_ni_transient_lock(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower
        .strip_suffix(".lock")
        .is_some_and(|stem| stem.len() == 8 && stem.bytes().all(|b| b.is_ascii_hexdigit()))
}

#[cfg(windows)]
fn is_ni_named_mutex(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    !lower.ends_with(".bak")
        && (lower.starts_with("kontakt ")
            || lower.starts_with("komplete kontrol")
            || lower.starts_with("_ni_"))
}

#[cfg(windows)]
fn is_ni_lock_filename(name: &str) -> bool {
    is_ni_transient_lock(name) || is_ni_named_mutex(name)
}

#[cfg(windows)]
#[derive(Clone, Copy)]
struct LockSnapshot {
    len: u64,
    bytes: [u8; 12],
    mtime: Option<SystemTime>,
}

#[cfg(windows)]
fn read_snapshot_from_file(mut file: fs::File) -> io::Result<LockSnapshot> {
    let meta = file.metadata()?;
    let len = meta.len();
    let mtime = meta.modified().ok();
    let mut bytes = [0_u8; 12];
    let mut filled = 0_usize;
    while filled < bytes.len() {
        let n = file.read(&mut bytes[filled..])?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    let effective_len = if filled < bytes.len() {
        filled as u64
    } else {
        len
    };
    Ok(LockSnapshot {
        len: effective_len,
        bytes,
        mtime,
    })
}

#[cfg(windows)]
fn read_lock_snapshot(path: &Path) -> io::Result<Option<LockSnapshot>> {
    use std::os::windows::fs::OpenOptionsExt;
    match fs::OpenOptions::new().read(true).share_mode(7).open(path) {
        Ok(file) => read_snapshot_from_file(file).map(Some),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

#[cfg(windows)]
enum ExclusiveProbe {
    Opened(fs::File, LockSnapshot),
    SharingViolation,
    NotFound,
}

#[cfg(windows)]
fn probe_exclusive(path: &Path) -> io::Result<ExclusiveProbe> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Foundation::ERROR_SHARING_VIOLATION;
    match fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(path)
    {
        Ok(file) => {
            let snap = read_snapshot_from_file(file.try_clone()?)?;
            Ok(ExclusiveProbe::Opened(file, snap))
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(ExclusiveProbe::NotFound),
        Err(err) if err.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32) => {
            Ok(ExclusiveProbe::SharingViolation)
        }
        Err(err) => Err(err),
    }
}

#[cfg(windows)]
fn snapshot_age_ms(mtime: Option<SystemTime>, now: SystemTime) -> u128 {
    mtime
        .and_then(|t| now.duration_since(t).ok())
        .map_or(0, |d| d.as_millis())
}

#[cfg(windows)]
fn quarantine_lock_file(
    path: &Path,
    subdir_name: &str,
    file_name: &str,
    quarantine_dir: &Path,
    now: SystemTime,
) -> io::Result<PathBuf> {
    let stamp = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let seq = QUARANTINE_SEQ.fetch_add(1, Ordering::Relaxed);
    let dest_name = format!("{subdir_name}-{file_name}-{stamp}-{seq}.bak");

    fs::create_dir_all(quarantine_dir)?;
    let dest = quarantine_dir.join(dest_name);
    // If the app directory is on another volume, report the failure and leave the lock untouched.
    fs::rename(path, &dest)?;
    Ok(dest)
}

#[cfg(windows)]
fn prune_old_quarantine(dir: &Path, now: SystemTime) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("bak"))
        {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let Ok(modified) = meta.modified() else {
            continue;
        };
        if now
            .duration_since(modified)
            .is_ok_and(|age| age > QUARANTINE_RETENTION)
        {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(windows)]
pub fn inspect_and_heal_boost_interprocess_in(
    root: &Path,
    quarantine_dir: &Path,
    now: SystemTime,
    recheck_delay: Duration,
    transient_stall_window: Duration,
) -> BoostIpcHealReport {
    let mut report = BoostIpcHealReport::default();
    if !root.is_dir() {
        return report;
    }

    prune_old_quarantine(quarantine_dir, now);

    let Ok(subdirs) = fs::read_dir(root) else {
        return report;
    };
    for subdir in subdirs.flatten() {
        let subdir_path = subdir.path();
        let Ok(file_type) = subdir.file_type() else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }
        let subdir_name = subdir.file_name().to_string_lossy().into_owned();

        let Ok(files) = fs::read_dir(&subdir_path) else {
            continue;
        };
        for entry in files.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if !kind.is_file() {
                continue;
            }
            let file_name = entry.file_name().to_string_lossy().into_owned();
            if !is_ni_lock_filename(&file_name) {
                continue;
            }
            let path = entry.path();
            inspect_single_lock(
                &path,
                &subdir_name,
                &file_name,
                quarantine_dir,
                now,
                recheck_delay,
                transient_stall_window,
                &mut report,
            );
        }
    }
    report
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn inspect_single_lock(
    path: &Path,
    subdir_name: &str,
    file_name: &str,
    quarantine_dir: &Path,
    now: SystemTime,
    recheck_delay: Duration,
    transient_stall_window: Duration,
    report: &mut BoostIpcHealReport,
) {
    let mut snap = match read_lock_snapshot(path) {
        Ok(Some(snap)) => snap,
        Ok(None) => return,
        Err(err) => {
            report.errors.push(format!("{}: {err}", path.display()));
            return;
        }
    };

    let age_ms = snapshot_age_ms(snap.mtime, now);
    let recent = snap
        .mtime
        .and_then(|t| now.duration_since(t).ok())
        .is_some_and(|age| age < STALE_LOCK_AGE_THRESHOLD);

    // Tier 1: half-created (< 12 bytes)
    if snap.len < 12 {
        if recent && !recheck_delay.is_zero() {
            std::thread::sleep(recheck_delay);
            match read_lock_snapshot(path) {
                Ok(Some(updated)) => snap = updated,
                Ok(None) => return,
                Err(err) => {
                    report.errors.push(format!("{}: {err}", path.display()));
                    return;
                }
            }
        }
        if snap.len < 12 {
            try_quarantine(
                path,
                subdir_name,
                file_name,
                quarantine_dir,
                now,
                LockCorruptionKind::HalfCreated { len: snap.len },
                snapshot_age_ms(snap.mtime, now),
                report,
            );
            return;
        }
    }

    if snap.len != 12 {
        return;
    }

    // Tier 2: expanded to 12 bytes, m_init != 2
    let mut init_state = u32::from_le_bytes(snap.bytes[0..4].try_into().unwrap());
    if init_state != BOOST_INIT_DONE {
        if recent && !recheck_delay.is_zero() {
            std::thread::sleep(recheck_delay);
            match read_lock_snapshot(path) {
                Ok(Some(updated)) => snap = updated,
                Ok(None) => return,
                Err(err) => {
                    report.errors.push(format!("{}: {err}", path.display()));
                    return;
                }
            }
            if snap.len != 12 {
                if snap.len < 12 {
                    try_quarantine(
                        path,
                        subdir_name,
                        file_name,
                        quarantine_dir,
                        now,
                        LockCorruptionKind::HalfCreated { len: snap.len },
                        snapshot_age_ms(snap.mtime, now),
                        report,
                    );
                }
                return;
            }
            init_state = u32::from_le_bytes(snap.bytes[0..4].try_into().unwrap());
        }
        if init_state != BOOST_INIT_DONE {
            try_quarantine(
                path,
                subdir_name,
                file_name,
                quarantine_dir,
                now,
                LockCorruptionKind::Uninitialized { init_state },
                snapshot_age_ms(snap.mtime, now),
                report,
            );
            return;
        }
    }

    // Tier 3: initialized (m_init == 2), spinlock word m_mut != 0
    let lock_state = u32::from_le_bytes(snap.bytes[4..8].try_into().unwrap());
    if lock_state == 0 {
        return;
    }

    match probe_exclusive(path) {
        Ok(ExclusiveProbe::NotFound) => {}
        Ok(ExclusiveProbe::Opened(file, fresh)) => {
            drop(file);
            if fresh.len < 12 {
                try_quarantine(
                    path,
                    subdir_name,
                    file_name,
                    quarantine_dir,
                    now,
                    LockCorruptionKind::HalfCreated { len: fresh.len },
                    age_ms,
                    report,
                );
                return;
            }
            if fresh.len != 12 {
                return;
            }
            let fresh_init = u32::from_le_bytes(fresh.bytes[0..4].try_into().unwrap());
            let fresh_lock = u32::from_le_bytes(fresh.bytes[4..8].try_into().unwrap());
            if fresh_init != BOOST_INIT_DONE {
                try_quarantine(
                    path,
                    subdir_name,
                    file_name,
                    quarantine_dir,
                    now,
                    LockCorruptionKind::Uninitialized {
                        init_state: fresh_init,
                    },
                    age_ms,
                    report,
                );
            } else if fresh_lock != 0 {
                try_quarantine(
                    path,
                    subdir_name,
                    file_name,
                    quarantine_dir,
                    now,
                    LockCorruptionKind::AbandonedLocked {
                        lock_state: fresh_lock,
                    },
                    age_ms,
                    report,
                );
            }
        }
        Ok(ExclusiveProbe::SharingViolation) => {
            if is_ni_transient_lock(file_name) {
                let started = Instant::now();
                let mut observed_lock = lock_state;
                while started.elapsed() < transient_stall_window {
                    let sleep_for = transient_stall_window
                        .saturating_sub(started.elapsed())
                        .min(Duration::from_millis(200));
                    if !sleep_for.is_zero() {
                        std::thread::sleep(sleep_for);
                    }
                    match probe_exclusive(path) {
                        Ok(ExclusiveProbe::NotFound) => return,
                        Ok(ExclusiveProbe::Opened(file, fresh)) => {
                            drop(file);
                            if fresh.len == 12 {
                                let fresh_init =
                                    u32::from_le_bytes(fresh.bytes[0..4].try_into().unwrap());
                                let fresh_lock =
                                    u32::from_le_bytes(fresh.bytes[4..8].try_into().unwrap());
                                if fresh_init == BOOST_INIT_DONE && fresh_lock == 0 {
                                    return;
                                }
                                observed_lock = fresh_lock;
                            }
                            try_quarantine(
                                path,
                                subdir_name,
                                file_name,
                                quarantine_dir,
                                now,
                                LockCorruptionKind::AbandonedLocked {
                                    lock_state: observed_lock,
                                },
                                age_ms,
                                report,
                            );
                            return;
                        }
                        Ok(ExclusiveProbe::SharingViolation) => {
                            if let Ok(Some(cur)) = read_lock_snapshot(path)
                                && cur.len == 12
                            {
                                let cur_init =
                                    u32::from_le_bytes(cur.bytes[0..4].try_into().unwrap());
                                let cur_lock =
                                    u32::from_le_bytes(cur.bytes[4..8].try_into().unwrap());
                                if cur_init == BOOST_INIT_DONE && cur_lock == 0 {
                                    return;
                                }
                                observed_lock = cur_lock;
                            }
                        }
                        Err(err) => {
                            report.errors.push(format!("{}: {err}", path.display()));
                            return;
                        }
                    }
                }
                try_quarantine(
                    path,
                    subdir_name,
                    file_name,
                    quarantine_dir,
                    now,
                    LockCorruptionKind::StalledTransientLock {
                        lock_state: observed_lock,
                    },
                    age_ms,
                    report,
                );
            } else {
                report.blocked_external.push(path.to_path_buf());
            }
        }
        Err(err) => {
            report.errors.push(format!("{}: {err}", path.display()));
        }
    }
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn try_quarantine(
    path: &Path,
    subdir_name: &str,
    file_name: &str,
    quarantine_dir: &Path,
    now: SystemTime,
    kind: LockCorruptionKind,
    age_ms: u128,
    report: &mut BoostIpcHealReport,
) {
    match quarantine_lock_file(path, subdir_name, file_name, quarantine_dir, now) {
        Ok(quarantined) => {
            report.quarantined.push(QuarantinedLock {
                original: path.to_path_buf(),
                quarantined,
                kind,
                age_ms,
            });
        }
        Err(err) => {
            report.errors.push(format!(
                "quarantine {} failed: {err}",
                path.display()
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(tag: &str) -> Self {
            let seq = QUARANTINE_SEQ.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "humhum_init_guard_{tag}_{}_{nanos}_{seq}",
                std::process::id()
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn moduleinfo_and_ni_module_classification() {
        let dir = TestDir::new("moduleinfo");
        let modern = dir.path().join("Modern.vst3");
        let res = modern.join("Contents").join("Resources");
        fs::create_dir_all(&res).unwrap();
        assert!(!has_vst3_moduleinfo_json(&modern));
        fs::write(res.join("moduleinfo.json"), "{}").unwrap();
        assert!(has_vst3_moduleinfo_json(&modern));

        let mono = dir.path().join("Kontakt 8.vst3");
        fs::write(&mono, b"dll").unwrap();
        assert!(!has_vst3_moduleinfo_json(&mono));

        assert!(is_ni_product_scan_module(
            r"C:\Program Files\Common Files\VST3\Kontakt 8.vst3"
        ));
        assert!(is_ni_product_scan_module(
            r"C:\Program Files\Common Files\VST3\Komplete Kontrol.vst3"
        ));
        assert!(is_ni_product_scan_module(
            r"C:\Program Files\Common Files\VST3\Guitar Rig 7.vst3"
        ));
        assert!(is_ni_product_scan_module(
            r"C:\Program Files\Common Files\VST3\FM8.vst3"
        ));
        assert!(!is_ni_product_scan_module(
            r"C:\Program Files\Common Files\VST3\Dexed.vst3"
        ));
    }

    #[test]
    fn init_gate_serializes_same_ni_family_and_allows_distinct_plugins() {
        let ni = gate_mutex_name("Kontakt 8.vst3");
        assert_eq!(ni, NI_PRODUCT_SCAN_MUTEX_NAME);
        assert_eq!(ni, gate_mutex_name("FM8.vst3"));
        assert_ne!(ni, gate_mutex_name("Dexed.vst3"));

        // A real desktop may be loading NI libraries. Exercise contention on
        // private gates from a second thread since Windows mutexes are recursive.
        let dir = TestDir::new("gate");
        let first = dir.path().join("First.vst3");
        let second = dir.path().join("Second.vst3");
        let first = first.to_str().unwrap();
        let second = second.to_str().unwrap();
        let timeout = Duration::from_secs(2);
        let held = PluginInitGate::acquire(first, timeout, None).unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let _other = PluginInitGate::acquire(second, timeout, None).unwrap();
                assert!(matches!(
                    PluginInitGate::acquire(first, Duration::from_millis(50), None),
                    Err(IpcError::Timeout(_))
                ));
            });
        });
        drop(held);
        let _again = PluginInitGate::acquire(first, timeout, None).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn boost_ipc_quarantines_corrupted_locks_and_preserves_healthy_and_external_locks() {
        use std::os::windows::fs::OpenOptionsExt;

        let temp = TestDir::new("boost_ipc");
        let root = temp.path().join("boost_interprocess");
        let boot = root.join("1C000000");
        let quarantine = temp.path().join("quarantine");
        fs::create_dir_all(&boot).unwrap();

        let healthy = boot.join("Kontakt 8_scan_mtx");
        let healthy_bytes = [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        fs::write(&healthy, healthy_bytes).unwrap();

        let unrelated = boot.join("some_other_app.lock");
        fs::write(&unrelated, []).unwrap();

        let half_created = boot.join("7bf6d1d3.lock");
        fs::write(&half_created, []).unwrap();

        let uninitialized = boot.join("33446003.lock");
        fs::write(&uninitialized, [0_u8; 12]).unwrap();

        let abandoned = boot.join("deadbeef.lock");
        fs::write(&abandoned, [2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]).unwrap();

        let external = boot.join("Komplete Kontrol_scan_mtx");
        fs::write(&external, [2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]).unwrap();
        let _external_holder = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(7)
            .open(&external)
            .unwrap();

        let now = SystemTime::now() + Duration::from_secs(10);
        let report = inspect_and_heal_boost_interprocess_in(
            &root,
            &quarantine,
            now,
            Duration::ZERO,
            Duration::ZERO,
        );

        assert!(report.errors.is_empty(), "errors: {:?}", report.errors);
        assert!(healthy.is_file(), "healthy NI lock must remain");
        assert!(unrelated.is_file(), "non-NI file must remain untouched");
        assert!(
            external.is_file(),
            "persistent NI lock held by active process must not be deleted"
        );
        assert_eq!(report.blocked_external, vec![external.clone()]);

        assert!(!half_created.exists());
        assert!(!uninitialized.exists());
        assert!(!abandoned.exists());
        assert_eq!(report.quarantined.len(), 3);
        assert!(report.quarantined.iter().all(|q| q.quarantined.is_file()));
        assert!(report.quarantined.iter().any(|q| {
            q.original == half_created && q.kind == LockCorruptionKind::HalfCreated { len: 0 }
        }));
        assert!(report.quarantined.iter().any(|q| {
            q.original == uninitialized
                && q.kind == LockCorruptionKind::Uninitialized { init_state: 0 }
        }));
        assert!(report.quarantined.iter().any(|q| {
            q.original == abandoned
                && q.kind == LockCorruptionKind::AbandonedLocked { lock_state: 1 }
        }));
    }

    #[test]
    fn pre_batch_ni_heal_skips_batches_without_ni_modules() {
        let res = heal_ni_locks_for_batch([
            r"C:\Program Files\Common Files\VST3\Dexed.vst3",
            r"C:\Program Files\Common Files\VST3\Surge XT.vst3",
        ])
        .unwrap();
        assert!(res.is_none());
    }
}
