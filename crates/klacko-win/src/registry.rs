//! Settings in HKCU\Software\thock, and this account's start-at-login entry (Run, with the
//! StartupApproved switch that Task Manager writes).

use std::ffi::c_void;

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_DWORD, REG_SZ, REG_VALUE_TYPE, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD,
    RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows::core::PCWSTR;

use crate::win::{APP, module_path, wide};

/// The settings key of this account.
pub const KEY: &str = r"Software\thock";
/// Start-at-login entries.
pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const APPROVED_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

/// A DWORD of the settings key, or `fallback` when it is missing.
pub fn reg_dword(name: &str, fallback: u32) -> u32 {
    let key = wide(KEY);
    let name = wide(name);
    let mut value = 0u32;
    let mut size = 4u32;
    // SAFETY: the value buffer and size are live locals of the size passed; both names are NUL-terminated.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut c_void),
            Some(&mut size),
        )
    };
    if status == ERROR_SUCCESS {
        value
    } else {
        fallback
    }
}

/// A string of the settings key, read into a buffer of `cap` characters. Empty when it cannot be read.
pub fn reg_string(name: &str, cap: usize) -> String {
    let key = wide(KEY);
    let name = wide(name);
    let mut buf = vec![0u16; cap];
    let mut size = (cap * 2) as u32;
    // SAFETY: the buffer and its byte size are live locals; both names are NUL-terminated.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status != ERROR_SUCCESS {
        return String::new();
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// Writes raw bytes under the settings key.
fn reg_set(name: &str, ty: REG_VALUE_TYPE, data: &[u8]) {
    let key = wide(KEY);
    let name = wide(name);
    // SAFETY: `data` is alive for the call and `len` is its length; both names are NUL-terminated.
    unsafe {
        let _ = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            ty.0,
            Some(data.as_ptr().cast()),
            data.len() as u32,
        );
    }
}

/// Writes a DWORD under the settings key.
pub fn reg_set_dword(name: &str, value: u32) {
    reg_set(name, REG_DWORD, &value.to_le_bytes());
}

/// Writes a string, with its terminating NUL, under the settings key.
pub fn reg_set_string(name: &str, value: &str) {
    let bytes: Vec<u8> = wide(value).iter().flat_map(|c| c.to_le_bytes()).collect();
    reg_set(name, REG_SZ, &bytes);
}

/// Whether this account's Run entry exists and is switched on.
pub fn starts_at_login() -> bool {
    let mut state = [0u8; 12];
    let mut size = state.len() as u32;
    let name = wide(APP);
    let approved = wide(APPROVED_KEY);
    // SAFETY: the state buffer and its size are live locals; names are NUL-terminated.
    let switched_off = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(approved.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_BINARY,
            None,
            Some(state.as_mut_ptr().cast()),
            Some(&mut size),
        )
    } == ERROR_SUCCESS
        && state[0] & 1 != 0;
    if switched_off {
        return false;
    }
    let run = wide(RUN_KEY);
    // SAFETY: no output buffers; names are NUL-terminated.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(run.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            None,
            None,
        )
    };
    status == ERROR_SUCCESS
}

/// Adds or removes the Run entry, which starts this executable with `-login`.
pub fn write_login(on: bool) {
    let run = wide(RUN_KEY);
    let name = wide(APP);
    if !on {
        // SAFETY: names are NUL-terminated and live for the call.
        unsafe {
            let _ = RegDeleteKeyValueW(
                HKEY_CURRENT_USER,
                PCWSTR(run.as_ptr()),
                PCWSTR(name.as_ptr()),
            );
        }
        return;
    }
    if let Some(exe) = module_path() {
        reg_set_run(&run, &name, &format!("\"{}\" -login", exe.display()));
    }
}

fn reg_set_run(run: &[u16], name: &[u16], command: &str) {
    let bytes: Vec<u8> = wide(command).iter().flat_map(|c| c.to_le_bytes()).collect();
    // SAFETY: `bytes` is alive for the call; names are NUL-terminated.
    unsafe {
        let _ = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            PCWSTR(run.as_ptr()),
            PCWSTR(name.as_ptr()),
            REG_SZ.0,
            Some(bytes.as_ptr().cast()),
            bytes.len() as u32,
        );
    }
}

/// Removes the start-at-login entries an earlier version left under the old name.
pub fn forget_old_name(name: &str) {
    let run = wide(RUN_KEY);
    let approved = wide(APPROVED_KEY);
    let name = wide(name);
    // SAFETY: names are NUL-terminated and live for the call.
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

/// Removes the StartupApproved entry of Klacko, so a newly enabled start-up entry is not shown as switched off.
pub fn clear_approved() {
    let approved = wide(APPROVED_KEY);
    let name = wide(APP);
    // SAFETY: names are NUL-terminated and live for the call.
    unsafe {
        let _ = RegDeleteKeyValueW(
            HKEY_CURRENT_USER,
            PCWSTR(approved.as_ptr()),
            PCWSTR(name.as_ptr()),
        );
    }
}
