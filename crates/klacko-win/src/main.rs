//! Klacko for Windows x64: a tray icon that plays a sound for every key press. The low-level hook
//! only looks at which key went down; nothing is stored or sent.
//!
//! Packs: %APPDATA%\thock\packs\<name>\*.wav (same naming rules as the macOS app).
//! Settings: HKCU\Software\thock (enabled, volume 0..100, pack).
//! Klacko.exe -t : load the pack, play every sound, exit 0 when all of them finished.
//! Updates: an installed copy looks at the newest GitHub release; a press on "Yes" downloads its
//! MSI, checks the signature and hands it to Windows Installer.

#![windows_subsystem = "windows"]

mod app;
mod audio;
mod download;
mod http;
mod keys;
mod packs;
mod registry;
mod settings;
mod tray;
mod update;
mod win;

use std::os::windows::ffi::OsStrExt;

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, MAX_PATH};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcess, Sleep, TerminateProcess};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, CreateWindowExW, DestroyWindow, DispatchMessageW,
    FindWindowW, GetMessageW, MB_ICONERROR, MB_ICONQUESTION, MB_YESNO, MSG, MessageBoxW,
    PostMessageW, RegisterClassW, SetTimer, SetWindowsHookExW, TranslateMessage,
    UnhookWindowsHookEx, WH_KEYBOARD_LL, WNDCLASSW, WS_OVERLAPPED,
};
use windows::core::PCWSTR;

use app::{TIMER_RETRY, TIMER_UPDATES, WM_SHOW};
use win::{APP, wide};

/// Default pack, offered on first run: index into the online list (nk creams).
const DEFAULT_PACK: usize = 3;

/// Ends the process without tearing XAudio2 down: releasing it, or letting it unload while its
/// threads run, now and then never returns (seen in a Windows 11 VM), and a Klacko stuck there keeps
/// a new one from starting. Nothing is left to save: settings are written as they change.
fn leave(code: u32) -> ! {
    // SAFETY: terminating the current process has no memory preconditions; TerminateProcess on
    // oneself never returns, the loop below only covers a failed call.
    // SAFETY: terminating the current process takes no pointers; the loop covers a failed call.
    unsafe {
        let _ = TerminateProcess(GetCurrentProcess(), code);
    }
    loop {
        // SAFETY: Sleep takes no pointers.
        unsafe { Sleep(u32::MAX) };
    }
}

/// `Klacko.exe -t`: load the pack, play every sound once, and exit 0 when all of them finished.
fn selftest() -> u32 {
    if !packs::reload() {
        return 1;
    }
    let n = app::with(|a| a.pack.borrow().sounds.len());
    let mut played = 0usize;
    for i in 0..n {
        if audio::play_sound(i) {
            played += 1;
        }
    }
    // SAFETY: Sleep takes no pointers.
    unsafe { Sleep(2000) };
    let want = n.min(klacko_core::mixer::VOICES);
    let done = played == want && audio::all_voices_idle();
    leave(if done { 0 } else { 1 })
}

/// Creates the hidden window that owns the tray icon, the timers and the keyboard hook.
fn create_window(instance: windows::Win32::Foundation::HINSTANCE) -> Option<HWND> {
    let class = wide(APP);
    let wc = WNDCLASSW {
        lpfnWndProc: Some(tray::on_message),
        hInstance: instance,
        lpszClassName: PCWSTR(class.as_ptr()),
        ..Default::default()
    };
    // SAFETY: the class name buffer is alive for the call; the procedure is a valid window procedure.
    unsafe { RegisterClassW(&wc) };
    // SAFETY: the class is registered above; the title and class strings are NUL-terminated and alive.
    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            PCWSTR(class.as_ptr()),
            PCWSTR(class.as_ptr()),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )
    }
    .ok()?;
    (!hwnd.is_invalid()).then_some(hwnd)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let packs_dir = match std::env::var_os("APPDATA") {
        Some(appdata) if appdata.encode_wide().count() < MAX_PATH as usize - 80 => {
            let dir = std::path::PathBuf::from(appdata)
                .join("thock")
                .join("packs");
            let _ = std::fs::create_dir_all(&dir);
            dir
        }
        _ => std::process::exit(1),
    };
    // SAFETY: COM is initialized once per process on this thread, before any COM call.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    app::with(|a| {
        *a.packs_dir.borrow_mut() = packs_dir;
        a.enabled.set(registry::reg_dword("enabled", 1) != 0);
        a.volume.set(registry::reg_dword("volume", 40).min(100));
    });

    if args == ["-t"] {
        std::process::exit(selftest() as i32);
    }
    let at_login = args == ["-login"];
    // SAFETY: the name is NUL-terminated and alive for the call; the returned handle stays open
    // until the process ends.
    // SAFETY: the name is NUL-terminated and alive for the call; the handle stays open until exit.
    let mutex = unsafe { CreateMutexW(None, false, PCWSTR(wide(r"Local\thock").as_ptr())) };
    // SAFETY: reads the error code set by the CreateMutexW call above on this thread.
    let already = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    if already {
        // Opened again: show the running copy's Settings.
        let class = wide(APP);
        // SAFETY: both strings are NUL-terminated and alive for the call.
        let other =
            // SAFETY: both strings are NUL-terminated and alive for the call; a null title matches any window.
            unsafe { FindWindowW(PCWSTR(class.as_ptr()), PCWSTR::null()) }.unwrap_or_default();
        if !other.is_invalid() && !at_login {
            // SAFETY: plain calls with no pointers beyond the handle.
            unsafe {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                let _ = PostMessageW(Some(other), WM_SHOW, Default::default(), Default::default());
            }
        }
        return;
    }
    drop(mutex);
    std::process::exit(run(at_login));
}

/// The main run after the single-instance check. Returns the process exit code.
fn run(at_login: bool) -> i32 {
    // SAFETY: GetModuleHandleW(NULL) returns this executable's module handle.
    let instance = unsafe { GetModuleHandleW(PCWSTR::null()) }
        .map(Into::into)
        .unwrap_or_default();
    let Some(window) = create_window(instance) else {
        return 1;
    };
    app::with(|a| a.window.set(window));
    settings::create_settings(instance);
    let ready = packs::reload();
    // SAFETY: the hook procedure is a valid callback; the module handle is this executable's.
    let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keys::on_key), Some(instance), 0) };
    let Ok(hook) = hook else {
        // SAFETY: the window is alive; MessageBoxW only displays text.
        unsafe {
            MessageBoxW(
                Some(window),
                PCWSTR(wide("Windows refused the keyboard hook.").as_ptr()),
                PCWSTR(wide(APP).as_ptr()),
                MB_ICONERROR,
            )
        };
        return 1;
    };
    app::with(|a| a.hook.set(hook));
    tray::tray(windows::Win32::UI::Shell::NIM_ADD);
    if !ready && packs::list_packs() == 0 {
        let text = wide("Download the default sound pack (nk creams) from Monkeytype on GitHub?");
        // SAFETY: the window is alive; the strings are NUL-terminated and alive for the call.
        let answer = unsafe {
            MessageBoxW(
                Some(window),
                PCWSTR(text.as_ptr()),
                PCWSTR(wide(APP).as_ptr()),
                MB_YESNO | MB_ICONQUESTION,
            )
        };
        if answer == windows::Win32::UI::WindowsAndMessaging::IDYES {
            tray::command(tray::ID_GET + DEFAULT_PACK as i32);
        }
    }
    // At login Klacko stays in the tray, unless something needs doing or it is a new version.
    let fresh = registry::reg_string("lastVersion", 32) != env!("CARGO_PKG_VERSION");
    if fresh {
        registry::reg_set_string("lastVersion", env!("CARGO_PKG_VERSION"));
    }
    if !at_login || !ready || fresh {
        settings::open_settings();
    }
    if update::installed() {
        // Older builds named the start-up entry ThocKey; drop it and write the new name.
        // The user's choice lives in Software\thock "login", which stays untouched.
        registry::forget_old_name("ThocKey");
        registry::write_login(registry::reg_dword("login", 1) != 0);
        // SAFETY: the window is alive; no callback is given, so the window procedure handles WM_TIMER.
        unsafe { SetTimer(Some(window), TIMER_UPDATES, 10_000, None) };
    }
    // SAFETY: the window is alive; no callback is given, so the window procedure handles WM_TIMER.
    unsafe { SetTimer(Some(window), TIMER_RETRY, 3_000, None) };

    let mut message = MSG::default();
    // SAFETY: `message` is a live local; GetMessageW fills it on each call.
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        // SAFETY: the message came straight from GetMessageW.
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    let settings_window = app::with(|a| a.settings.get());
    // SAFETY: the handles were created by this process and are only destroyed here.
    unsafe {
        if !settings_window.is_invalid() {
            let _ = DestroyWindow(settings_window);
        }
        let _ = UnhookWindowsHookEx(hook);
    }
    leave(0)
}
