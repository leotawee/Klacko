//! Windows Installer custom actions for windows/installer.wxs.
//! Exports CloseKlacko, LaunchKlacko and ForgetKlacko. Each takes the MSI handle and returns a Windows
//! Installer result code.

use windows::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
use windows::Win32::System::ApplicationInstallationAndServicing::{MSIHANDLE, MsiGetPropertyW};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RegDeleteKeyValueW};
use windows::Win32::System::Threading::{
    CreateProcessW, OpenProcess, PROCESS_ACCESS_RIGHTS, PROCESS_CREATION_FLAGS,
    PROCESS_INFORMATION, PROCESS_TERMINATE, STARTUPINFOW, TerminateProcess, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
};
use windows::core::{PCWSTR, PWSTR};

/// Windows Installer's MSIHANDLE: a 32-bit handle value.
type MsiHandle = u32;

/// The Run key and the StartupApproved key of this account.
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

/// NUL-terminated UTF-16 of a string.
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Ends the running Klacko the way the tray menu's Quit does: a close to its window, then its own
/// cleanup runs. Windows Installer cannot replace a running exe and Klacko has no window the user could
/// close, so the installer does this before it checks for files in use.
#[unsafe(no_mangle)]
pub extern "system" fn CloseKlacko(_install: MsiHandle) -> u32 {
    // 0.1.11 and earlier used the window class ThocKey: an upgrade must stop that copy too.
    let current = wide("Klacko");
    let old = wide("ThocKey");
    // SAFETY: both class strings are NUL-terminated and alive for the call; a null title matches any.
    let found = unsafe { FindWindowW(PCWSTR(current.as_ptr()), PCWSTR::null()) }
        .ok()
        .filter(|h| !h.is_invalid())
        .or_else(|| {
            // SAFETY: both strings are NUL-terminated and alive for the call; a null title matches any window.
            unsafe { FindWindowW(PCWSTR(old.as_ptr()), PCWSTR::null()) }
                .ok()
                .filter(|h| !h.is_invalid())
        });
    let Some(window) = found else {
        return 0;
    };
    let mut pid = 0u32;
    // SAFETY: the window handle came from FindWindowW; `pid` is a live local.
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    // SAFETY: plain query of a process by id; the returned handle is closed below.
    let process = unsafe {
        OpenProcess(
            PROCESS_ACCESS_RIGHTS(0x0010_0000 | PROCESS_TERMINATE.0),
            false,
            pid,
        )
    }
    .ok();
    // SAFETY: the window is live; WM_CLOSE carries no pointers.
    let _ = unsafe {
        PostMessageW(
            Some(window),
            WM_CLOSE,
            Default::default(),
            Default::default(),
        )
    };
    // Klacko keeps nothing in memory, so a copy that will not exit is ended instead of left to block the installer.
    if let Some(process) = process {
        // SAFETY: the process handle is ours and is closed below.
        if unsafe { WaitForSingleObject(process, 5000) } == WAIT_TIMEOUT {
            // SAFETY: as above.
            let _ = unsafe { TerminateProcess(process, 0) };
        }
        // SAFETY: the handle is ours and is closed exactly once.
        let _ = unsafe { CloseHandle(process) };
    }
    0
}

/// An uninstalled Klacko must not stay in the account's start-up list. Not run on upgrades, so the
/// choice made in Settings survives them.
#[unsafe(no_mangle)]
pub extern "system" fn ForgetKlacko(_install: MsiHandle) -> u32 {
    let run = wide(RUN);
    let approved = wide(APPROVED);
    let names = [wide("Klacko"), wide("ThocKey")];
    for name in &names {
        // SAFETY: key and value names are NUL-terminated and alive for the call. Deleting a missing value is harmless.
        unsafe {
            let _ = RegDeleteKeyValueW(
                HKEY_CURRENT_USER,
                PCWSTR(run.as_ptr()),
                PCWSTR(name.as_ptr()),
            );
            let _ = RegDeleteKeyValueW(
                HKEY_CURRENT_USER,
                PCWSTR(approved.as_ptr()),
                PCWSTR(name.as_ptr()),
            );
        }
    }
    0
}

/// Starts the copy that was just installed, as the macOS package's postinstall does.
#[unsafe(no_mangle)]
pub extern "system" fn LaunchKlacko(install: MsiHandle) -> u32 {
    const MAX_PATH: usize = 260;
    let property = wide("INSTALLFOLDER");
    let mut folder = [0u16; MAX_PATH - 16];
    let mut size = folder.len() as u32;
    // SAFETY: the property name is NUL-terminated; the buffer and its size are live locals.
    let result = unsafe {
        MsiGetPropertyW(
            MSIHANDLE(install),
            PCWSTR(property.as_ptr()),
            Some(PWSTR(folder.as_mut_ptr())),
            Some(&mut size),
        )
    };
    if result != 0 {
        return result;
    }
    let folder_text = String::from_utf16_lossy(&folder[..size as usize]);
    let exe = wide(&format!("{folder_text}Klacko.exe"));
    let folder_w = wide(&folder_text);
    let startup = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut process = PROCESS_INFORMATION::default();
    // SAFETY: the application path, working directory and startup info are NUL-terminated or live locals for the call.
    let started = unsafe {
        CreateProcessW(
            PCWSTR(exe.as_ptr()),
            None,
            None,
            None,
            false,
            PROCESS_CREATION_FLAGS(0),
            None,
            PCWSTR(folder_w.as_ptr()),
            &startup,
            &mut process,
        )
    };
    if started.is_err() {
        return 1;
    }
    // SAFETY: the handles were returned by CreateProcessW and are closed exactly once.
    unsafe {
        let _ = CloseHandle(process.hProcess);
        let _ = CloseHandle(process.hThread);
    }
    0
}
