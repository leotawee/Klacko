//! Downloading online packs on a worker thread. The files and the pack swap come from klacko-core;
//! this file supplies the HTTPS fetch and posts WM_PACK_DONE to the window thread.

use std::path::Path;

use klacko_core::download::{Fetch, MAX_FILE, download_pack};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::CreateThread;

use crate::app::{self, WM_PACK_DONE};
use crate::http;
use crate::win::{hwnd, post};

/// Host and path prefix of the pinned sounds directory.
const SOUNDS_HOST: &str = "raw.githubusercontent.com";

/// Worker: downloads online pack `index` into `packs_dir`, then posts the outcome. Everything it
/// needs is passed in: `app` state is thread-local, so a worker would read an empty one.
fn run(window: usize, packs_dir: &Path, index: usize) {
    let outcome = http::session([15_000; 4])
        .and_then(|session| http::connect(&session, SOUNDS_HOST).map(|conn| (session, conn)))
        .map(|(session, conn)| {
            let mut fetch = |url: &str| {
                let path = url
                    .strip_prefix(&format!("https://{SOUNDS_HOST}"))
                    .unwrap_or(url);
                let (status, body) = http::fetch(&conn, path, MAX_FILE);
                match status {
                    200 => Fetch::Data(body),
                    404 => Fetch::NotFound,
                    _ => Fetch::Failed,
                }
            };
            let result = download_pack(packs_dir, index, &mut fetch);
            drop(session);
            result
        })
        .unwrap_or_else(|| Err("no connection".into()));
    let count = outcome.unwrap_or(0);
    post(hwnd(window), WM_PACK_DONE, count, index as isize);
}

/// Starts a download of online pack `index`, unless one is already running.
pub fn start_download(index: usize) {
    if app::with(|a| a.downloading.get()) {
        return;
    }
    let (window, packs_dir) =
        app::with(|a| (a.window.get().0 as usize, a.packs_dir.borrow().clone()));
    let thread = spawn(move || run(window, &packs_dir, index));
    if thread {
        app::with(|a| a.downloading.set(true));
    }
}

/// Runs `work` on a new thread that is closed right away.
pub fn spawn(work: impl FnOnce() + Send + 'static) -> bool {
    let boxed: Box<Box<dyn FnOnce() + Send>> = Box::new(Box::new(work));
    let raw = Box::into_raw(boxed) as *mut std::ffi::c_void;
    // SAFETY: the trampoline reclaims the box exactly once on the new thread; the pointer is not used after the call.
    let handle = unsafe {
        CreateThread(
            None,
            0,
            Some(trampoline),
            Some(raw),
            Default::default(),
            None,
        )
    };
    match handle {
        Ok(h) => {
            // SAFETY: the handle is ours and is only closed here.
            unsafe {
                let _ = CloseHandle(h);
            }
            true
        }
        Err(_) => {
            // SAFETY: the thread was never created, so nothing else owns the box.
            drop(unsafe { Box::from_raw(raw as *mut Box<dyn FnOnce() + Send>) });
            false
        }
    }
}

unsafe extern "system" fn trampoline(raw: *mut std::ffi::c_void) -> u32 {
    // SAFETY: `raw` came from Box::into_raw in `spawn` and is consumed only here.
    let work = unsafe { Box::from_raw(raw as *mut Box<dyn FnOnce() + Send>) };
    work();
    0
}
