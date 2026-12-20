//! Avoid sharing writable inodes. Block cloning, where supported, preserves independent copies.
use std::{fs, io, path::Path};
pub fn copy_independent(source: &Path, target: &Path) -> io::Result<u64> {
    let mut input = fs::File::open(source)?;
    let mut output = fs::File::create_new(target)?;
    let size = input.metadata()?.len();
    // Windows clones whole allocation units only. Leave the unaligned tail to io::copy.
    let prefix = if cfg!(windows) {
        size / 65536 * 65536
    } else {
        size
    };
    if size >= 65536 && clone_extents(&input, &output, prefix) {
        use io::{Seek, SeekFrom};
        if prefix == size {
            return Ok(size);
        }
        input.seek(SeekFrom::Start(prefix))?;
        output.seek(SeekFrom::Start(prefix))?;
        return Ok(prefix + io::copy(&mut input, &mut output)?);
    }
    output.set_len(0)?;
    io::copy(&mut input, &mut output)
}
#[cfg(windows)]
fn clone_extents(input: &fs::File, output: &fs::File, size: u64) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::{
        IO::DeviceIoControl,
        Ioctl::{DUPLICATE_EXTENTS_DATA, FSCTL_DUPLICATE_EXTENTS_TO_FILE},
    };
    if output.set_len(size).is_err() {
        return false;
    }
    let request = DUPLICATE_EXTENTS_DATA {
        FileHandle: input.as_raw_handle(),
        SourceFileOffset: 0,
        TargetFileOffset: 0,
        ByteCount: size as i64,
    };
    let mut returned = 0;
    // Both handles and the input buffer outlive the synchronous, non-overlapped call.
    unsafe {
        DeviceIoControl(
            output.as_raw_handle(),
            FSCTL_DUPLICATE_EXTENTS_TO_FILE,
            (&raw const request).cast(),
            size_of_val(&request) as u32,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        ) != 0
    }
}
#[cfg(target_os = "linux")]
fn clone_extents(input: &fs::File, output: &fs::File, _size: u64) -> bool {
    use std::os::fd::AsRawFd;
    unsafe extern "C" {
        fn ioctl(fd: i32, request: std::ffi::c_ulong, ...) -> i32;
    }
    // FICLONE takes a source fd, and writes only to the newly created target.
    unsafe { ioctl(output.as_raw_fd(), 0x40049409, input.as_raw_fd()) == 0 }
}
#[cfg(not(any(target_os = "linux", windows)))]
fn clone_extents(_: &fs::File, _: &fs::File, _: u64) -> bool {
    false
}

#[test]
fn independent_unaligned_tail_and_no_overwrite() {
    let temp = tempfile::tempdir().unwrap();
    let src = temp.path().join("source");
    let dst = temp.path().join("target");
    let input: Vec<u8> = (0..=255).cycle().take(3 * 65536 + 123).collect();
    fs::write(&src, &input).unwrap();
    assert_eq!(copy_independent(&src, &dst).unwrap(), input.len() as u64);
    assert!(copy_independent(&src, &dst).is_err());
    assert_eq!(fs::read(&dst).unwrap(), input);
    fs::write(&dst, [0; 128]).unwrap();
    assert_eq!(fs::read(&src).unwrap(), input);
}
