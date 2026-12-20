use serde::Serialize;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Worker {
    pid: u32,
    name: String,
    bytes: u64,
}
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Sample {
    cpu: Option<f64>,
    available: u64,
    total: u64,
    committed: u64,
    limit: u64,
    private_bytes: u64,
    workers: Vec<Worker>,
    disk_bps: Option<f64>,
    partial: bool,
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::collections::{HashMap, HashSet};
    use windows_sys::Win32::{
        Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE},
        System::{Diagnostics::ToolHelp::*, ProcessStatus::*, Threading::*},
    };

    struct Owned(HANDLE);
    impl Drop for Owned {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
    fn clock(t: FILETIME) -> u64 {
        (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
    }
    struct Last {
        at: Instant,
        idle: u64,
        all: u64,
        io: HashMap<u32, u64>,
    }
    static PRIOR: Mutex<Option<Last>> = Mutex::new(None);

    pub(super) fn measure(pid: u32, advance: bool) -> Result<Sample, String> {
        // Desktop and daemon can be siblings. Walk their actual process trees to avoid counting other sessions.
        unsafe {
            let mut perf: PERFORMANCE_INFORMATION = std::mem::zeroed();
            let mut idle = std::mem::zeroed();
            let mut kernel = std::mem::zeroed();
            let mut user = std::mem::zeroed();
            if GetPerformanceInfo(&mut perf, size_of::<PERFORMANCE_INFORMATION>() as u32) == 0
                || GetSystemTimes(&mut idle, &mut kernel, &mut user) == 0
            {
                return Err(std::io::Error::last_os_error().to_string());
            }
            let pages = perf.PageSize as u64;
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return Err(std::io::Error::last_os_error().to_string());
            }
            let snapshot = Owned(snapshot);
            let mut p: PROCESSENTRY32W = std::mem::zeroed();
            p.dwSize = size_of::<PROCESSENTRY32W>() as u32;
            let mut rows = vec![];
            if Process32FirstW(snapshot.0, &mut p) == 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            loop {
                let name = String::from_utf16_lossy(
                    &p.szExeFile[..p
                        .szExeFile
                        .iter()
                        .position(|c| *c == 0)
                        .unwrap_or(p.szExeFile.len())],
                );
                rows.push((p.th32ProcessID, p.th32ParentProcessID, name));
                if Process32NextW(snapshot.0, &mut p) == 0 {
                    break;
                }
            }
            let mut group = HashSet::from([std::process::id()]);
            if pid > 0 {
                group.insert(pid);
            }
            loop {
                let n = group.len();
                for (id, parent, _) in &rows {
                    if group.contains(parent) {
                        group.insert(*id);
                    }
                }
                if n == group.len() {
                    break;
                }
            }
            let mut workers = vec![];
            let mut io = HashMap::new();
            let mut partial = false;
            for (id, _, name) in rows.into_iter().filter(|(id, _, _)| group.contains(id)) {
                let raw = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, id);
                if raw.is_null() {
                    partial = true;
                    continue;
                }
                let handle = Owned(raw);
                let mut mem: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
                mem.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
                if K32GetProcessMemoryInfo(handle.0, (&raw mut mem).cast(), mem.cb) != 0 {
                    workers.push(Worker {
                        pid: id,
                        name,
                        bytes: mem.PrivateUsage as u64,
                    });
                } else {
                    partial = true
                }
                let mut count = std::mem::zeroed();
                if GetProcessIoCounters(handle.0, &mut count) != 0 {
                    io.insert(id, count.ReadTransferCount + count.WriteTransferCount);
                }
            }
            workers.sort_by_key(|w| std::cmp::Reverse(w.bytes));
            let now = Last {
                at: Instant::now(),
                idle: clock(idle),
                all: clock(kernel) + clock(user),
                io,
            };
            let mut prior = PRIOR.lock().map_err(|e| e.to_string())?;
            let cpu = prior.as_ref().and_then(|old| {
                let period = now.all.saturating_sub(old.all);
                (period > 0).then(|| {
                    (1. - now.idle.saturating_sub(old.idle) as f64 / period as f64).clamp(0., 1.)
                })
            });
            let disk_bps = prior.as_ref().map(|old| {
                let delta = now
                    .io
                    .iter()
                    .filter_map(|(pid, n)| old.io.get(pid).map(|v| n.saturating_sub(*v)))
                    .sum::<u64>();
                delta as f64 / now.at.duration_since(old.at).as_secs_f64().max(0.001)
            });
            if advance {
                *prior = Some(now)
            }
            Ok(Sample {
                cpu,
                available: perf.PhysicalAvailable as u64 * pages,
                total: perf.PhysicalTotal as u64 * pages,
                committed: perf.CommitTotal as u64 * pages,
                limit: perf.CommitLimit as u64 * pages,
                private_bytes: workers.iter().map(|w| w.bytes).sum(),
                workers,
                disk_bps,
                partial,
            })
        }
    }
}

async fn sample(pid: u32, advance: bool) -> Result<Sample, String> {
    #[cfg(windows)]
    {
        tokio::task::spawn_blocking(move || platform::measure(pid, advance))
            .await
            .map_err(|e| e.to_string())?
    }
    #[cfg(not(windows))]
    {
        let _ = (pid, advance);
        Err("系统资源采集暂仅支持 Windows".into())
    }
}

#[tauri::command]
pub(crate) async fn studio_performance(
    state: tauri::State<'_, Arc<crate::DesktopState>>,
) -> Result<Sample, String> {
    let pid = state.status.lock().await.pid;
    sample(pid, true).await
}

static DSP: Mutex<Vec<(Instant, f32, u64)>> = Mutex::new(Vec::new());
pub(super) fn observe(load: f32, xruns: u64) {
    if let Ok(mut history) = DSP.lock() {
        let now = Instant::now();
        if history.len() > 20_000 {
            history.retain(|(t, _, _)| now.duration_since(*t) < Duration::from_secs(300));
        }
        history.push((now, load, xruns));
    }
}

pub(crate) struct Baseline {
    pid: u32,
    at: Instant,
    sample: Sample,
    xruns: u64,
}
pub(crate) async fn baseline(mut client: humhum_api::HumhumClient) -> Result<Baseline, String> {
    let pid = client
        .get_daemon_info()
        .await
        .map_err(|e| e.to_string())?
        .pid;
    let sample = sample(pid, false).await?;
    let xruns = DSP
        .lock()
        .map_err(|e| e.to_string())?
        .last()
        .map_or(0, |v| v.2);
    Ok(Baseline {
        pid,
        at: Instant::now(),
        sample,
        xruns,
    })
}
pub(crate) async fn describe(before: Baseline) -> Result<serde_json::Value, String> {
    let after = sample(before.pid, false).await?;
    let history = DSP.lock().map_err(|e| e.to_string())?;
    let peak = history
        .iter()
        .rev()
        .take_while(|v| v.0 >= before.at)
        .map(|v| v.1)
        .reduce(f32::max)
        .or_else(|| history.last().map(|v| v.1));
    let xruns = history.last().map_or(0, |v| v.2);
    Ok(serde_json::json!({
        "availableMiB":after.available>>20,"privateMiB":after.private_bytes>>20,
        "privateDeltaMiB":(after.private_bytes as i64-before.sample.private_bytes as i64)/1048576,
        "peak":peak,"xruns":xruns.saturating_sub(before.xruns),"totalXruns":xruns,
        "systemCpu":after.cpu,"partial":after.partial||before.sample.partial,
    }))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    #[test]
    fn process_reading_includes_desktop_and_memory_only_observations_do_not_advance_cpu() {
        let pid = std::process::id();
        let a = platform::measure(pid, true).unwrap();
        assert!(a.total > 0 && a.available <= a.total && a.limit > 0);
        assert!(a.workers.iter().any(|p| p.pid == pid && p.bytes > 0));
        assert_eq!(
            a.workers.iter().map(|p| p.bytes).sum::<u64>(),
            a.private_bytes
        );
        std::thread::sleep(Duration::from_millis(40));
        let b = platform::measure(pid, false).unwrap();
        assert!(b.cpu.is_some_and(|f| (0.0..=1.0).contains(&f)));
        assert!(b.disk_bps.is_some_and(|n| n.is_finite() && n >= 0.0));
    }
}
