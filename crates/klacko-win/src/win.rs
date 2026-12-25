//! Helpers shared by the Windows modules: UTF-16 strings, module and temp paths, posting messages.

use std::ffi::{OsString, c_void};
use std::iter::once;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;

use windows::Win32::Foundation::{HWND, LPARAM, MAX_PATH, WPARAM};
use windows::Win32::Storage::FileSystem::GetTempPathW;
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

/// Window class and product name.
pub const APP: &str = "Klacko";

/// NUL-terminated UTF-16 for passing to Win32.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(once(0)).collect()
}

/// A window handle from the number a worker thread was given (HWND is not `Send`).
pub fn hwnd(raw: usize) -> HWND {
    HWND(raw as *mut c_void)
}

/// Queues a message for `hwnd`. Posting never runs the window procedure, so it is safe while
/// application state is borrowed.
pub fn post(hwnd: HWND, msg: u32, w: usize, l: isize) {
    // SAFETY: PostMessageW only queues the message; a stale handle makes it fail.
    let _ = unsafe { PostMessageW(Some(hwnd), msg, WPARAM(w), LPARAM(l)) };
}

/// Full path of this executable, when Windows reports one that fits MAX_PATH.
pub fn module_path() -> Option<PathBuf> {
    let mut buf = [0u16; MAX_PATH as usize];
    // SAFETY: the buffer is a live array of the length passed.
    let n = unsafe { GetModuleFileNameW(None, &mut buf) } as usize;
    (n > 0 && n < MAX_PATH as usize).then(|| PathBuf::from(OsString::from_wide(&buf[..n])))
}

/// The user's temp folder, when it fits within MAX_PATH - 64.
pub fn temp_dir() -> Option<PathBuf> {
    let mut buf = [0u16; MAX_PATH as usize];
    // SAFETY: the buffer is a live array of the length passed.
    let n = unsafe { GetTempPathW(Some(&mut buf)) } as usize;
    (n > 0 && n < MAX_PATH as usize - 64).then(|| PathBuf::from(OsString::from_wide(&buf[..n])))
}
