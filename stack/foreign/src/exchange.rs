//! Two files or folders that change places in one step: at no moment is either name missing. `std` can
//! only rename over a file or an empty folder, and two renames leave a moment between them.

use std::ffi::{CString, c_char, c_int, c_uint};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// `RENAME_SWAP` of `<sys/stdio.h>` on macOS and `RENAME_EXCHANGE` of `<stdio.h>` on Linux.
const EXCHANGE: c_uint = 2;

/// `AT_FDCWD`: a path that is not absolute is from the current folder.
#[cfg(target_os = "linux")]
const HERE: c_int = -100;

unsafe extern "C" {
    #[cfg(target_os = "macos")]
    fn renamex_np(from: *const c_char, to: *const c_char, flags: c_uint) -> c_int;
    #[cfg(target_os = "linux")]
    fn renameat2(from_folder: c_int, from: *const c_char, to_folder: c_int, to: *const c_char, flags: c_uint) -> c_int;
}

/// Makes `a` what `b` was and `b` what `a` was. Both have to be there, in one file system that can do
/// this (APFS, ext4, btrfs and XFS can). After an error both are as they were.
pub fn exchange(a: &Path, b: &Path) -> io::Result<()> {
    let text = |path: &Path| CString::new(path.as_os_str().as_bytes());
    let (a, b) = (text(a)?, text(b)?);
    // SAFETY: both are texts with a zero at the end that outlive the call, which only reads them.
    #[cfg(target_os = "macos")]
    let result = unsafe { renamex_np(a.as_ptr(), b.as_ptr(), EXCHANGE) };
    // SAFETY: as above.
    #[cfg(target_os = "linux")]
    let result = unsafe { renameat2(HERE, a.as_ptr(), HERE, b.as_ptr(), EXCHANGE) };
    if result == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}
