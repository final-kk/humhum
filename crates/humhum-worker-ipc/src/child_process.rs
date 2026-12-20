use std::{
    io,
    process::{Child, Command},
};

/// Starts a child whose Windows process tree is tied to an owned job handle.
pub fn spawn_owned(command: &mut Command) -> io::Result<(Child, ChildJob)> {
    let mut child = command.spawn()?;
    match ChildJob::attach(&child) {
        Ok(job) => Ok((child, job)),
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(error)
        }
    }
}

#[cfg(windows)]
pub struct ChildJob {
    _handle: std::os::windows::io::OwnedHandle,
}

#[cfg(not(windows))]
pub struct ChildJob;

impl ChildJob {
    #[cfg(windows)]
    fn attach(child: &Child) -> io::Result<Self> {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows_sys::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        };
        let raw = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        // The unnamed job handle is non-inheritable and remains open only in the owner.
        let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
        // All fields other than LimitFlags are unused for this job configuration.
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if unsafe {
            SetInformationJobObject(
                raw,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                std::mem::size_of_val(&limits) as u32,
            )
        } == 0
            || unsafe { AssignProcessToJobObject(raw, child.as_raw_handle()) } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { _handle: handle })
    }

    #[cfg(not(windows))]
    fn attach(_child: &Child) -> io::Result<Self> {
        Ok(Self)
    }
}
