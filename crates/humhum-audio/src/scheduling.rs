#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::HANDLE,
    System::Threading::{
        AVRT_PRIORITY_HIGH, AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsA,
        AvSetMmThreadPriority,
    },
};

#[cfg_attr(not(windows), derive(Default))]
pub(crate) struct ProAudioThread {
    #[cfg(windows)]
    handle: HANDLE,
}

impl ProAudioThread {
    /// Register the calling thread at startup, outside block processing.
    pub(crate) fn register() -> Self {
        #[cfg(windows)]
        {
            let mut index = 0;
            let handle =
                unsafe { AvSetMmThreadCharacteristicsA(c"Pro Audio".as_ptr().cast(), &mut index) };
            if !handle.is_null() {
                unsafe { AvSetMmThreadPriority(handle, AVRT_PRIORITY_HIGH) };
            }
            Self { handle }
        }
        #[cfg(not(windows))]
        {
            Self::default()
        }
    }
}

#[cfg(windows)]
impl Drop for ProAudioThread {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe { AvRevertMmThreadCharacteristics(self.handle) };
        }
    }
}
