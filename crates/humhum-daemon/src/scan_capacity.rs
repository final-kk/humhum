use std::io;
use std::num::NonZeroUsize;

#[cfg(not(windows))]
pub(crate) fn available_cores() -> io::Result<NonZeroUsize> {
    std::thread::available_parallelism()
}

#[cfg(windows)]
pub(crate) fn available_cores() -> io::Result<NonZeroUsize> {
    use windows_sys::Win32::System::Threading::{
        GetActiveProcessorGroupCount, GetCurrentProcess, GetProcessAffinityMask,
        GetProcessDefaultCpuSets, GetProcessGroupAffinity,
    };
    let reported = std::thread::available_parallelism()?.get();
    let mut mask = 0;
    let mut system = 0;
    let mut selected = 0;
    // SAFETY: the current-process pseudo handle needs no CloseHandle. All
    // output pointers refer to local storage, with the documented buffer sizes.
    unsafe {
        let process = GetCurrentProcess();
        if GetProcessAffinityMask(process, &mut mask, &mut system) == 0 {
            return Err(io::Error::last_os_error());
        }
        // An affinity mask describes only one processor group. Do not truncate
        // an unrestricted multi-group process to the size of its primary group.
        let mut groups = GetActiveProcessorGroupCount();
        if groups > 1 {
            let mut ids = vec![0u16; usize::from(groups)];
            if GetProcessGroupAffinity(process, &mut groups, ids.as_mut_ptr()) == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        let ok = GetProcessDefaultCpuSets(process, std::ptr::null_mut(), 0, &mut selected);
        if ok == 0 && selected == 0 {
            return Err(io::Error::last_os_error());
        }
        let allowed = if groups == 1 && mask != 0 {
            (mask & system).count_ones() as usize
        } else {
            reported
        };
        let mut cores = reported.min(allowed);
        if selected > 0 {
            cores = cores.min(selected as usize);
        }
        NonZeroUsize::new(cores).ok_or_else(|| io::Error::other("no available logical processors"))
    }
}

#[cfg(all(test, windows))]
#[test]
fn available_cores_respects_process_affinity() {
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetProcessAffinityMask, SetProcessAffinityMask,
    };

    // Change affinity only in a child running this test alone. The other tests
    // in the parent process must keep their normal scheduling environment.
    const CHILD: &str = "HUMHUM_TEST_SCAN_AFFINITY_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                std::thread::current().name().unwrap(),
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }

    let mut mask = 0usize;
    let mut system = 0usize;
    // SAFETY: all outputs are local variables and the mask is a subset of
    // the child process's original mask. It expires with the test process.
    unsafe {
        let process = GetCurrentProcess();
        assert_ne!(GetProcessAffinityMask(process, &mut mask, &mut system), 0);
        let allowed = mask & system;
        if allowed != 0 {
            let first = 1usize << allowed.trailing_zeros();
            assert_ne!(SetProcessAffinityMask(process, first), 0);
            assert_eq!(available_cores().unwrap().get(), 1);
        }
    }
}
