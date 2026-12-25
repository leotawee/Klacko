//! Updates from GitHub releases. Nothing is installed without a "Yes": the signed MSI is written to
//! the temp folder and msiexec runs it with /qb; windows/installer.wxs closes this copy, replaces it
//! and starts the new one, refusing anything older than what is installed.

use std::path::PathBuf;
use std::sync::Mutex;

use klacko_core::update;
use windows::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_ICONQUESTION, MB_ICONWARNING, MB_SETFOREGROUND, MB_YESNO, MessageBoxW,
};
use windows::core::PCWSTR;

use crate::app::{self, WM_CHECKED, WM_FETCHED};
use crate::download::spawn;
use crate::http;
use crate::win::{APP, hwnd, post, temp_dir, wide};

/// GitHub repository path of the releases.
const REPO_PATH: &str = "/leotawee/Klacko";
/// Largest MSI accepted; the download is buffered whole in memory, so this caps that.
const MAX_MSI: usize = 16 << 20;
/// Largest signature accepted: the size of an Ed25519 signature plus one byte to detect overflow.
const MAX_SIG: usize = 65;

/// The worker's answer to a check, read by the window thread after WM_CHECKED.
static FOUND: Mutex<String> = Mutex::new(String::new());
/// The verified MSI path, written by the worker before WM_FETCHED.
static PACKAGE: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Whether this copy is the one the MSI installed. Only that copy updates itself; a build folder is left alone.
pub fn installed() -> bool {
    let Some(local) = std::env::var_os("LOCALAPPDATA") else {
        return false;
    };
    let Some(exe) = crate::win::module_path() else {
        return false;
    };
    let home = PathBuf::from(local)
        .join("Programs")
        .join("Klacko")
        .join("Klacko.exe");
    exe.to_string_lossy()
        .eq_ignore_ascii_case(&home.to_string_lossy())
}

/// A session and a connection to github.com, with timeouts so a stalled network cannot hang the update check.
fn github() -> Option<(http::Handle, http::Handle)> {
    let session = http::session([15_000, 15_000, 15_000, 30_000])?;
    let conn = http::connect(&session, "github.com")?;
    Some((session, conn))
}

/// Worker: asks GitHub for the newest release. releases/latest answers with a redirect to
/// .../releases/tag/v<version>; that version is kept only if it is newer than this build.
fn check(window: usize, asked: bool) {
    let mut answered = false;
    let mut found = String::new();
    if let Some((session, conn)) = github() {
        if let Some(request) = http::Request::get(&conn, &format!("{REPO_PATH}/releases/latest"))
            && request.without_redirects()
            && request.send()
            && let Some(location) = request.location()
            && let Some(pos) = location.find("/releases/tag/v")
        {
            let version = &location[pos + "/releases/tag/v".len()..];
            if update::parse(version).is_some() {
                answered = true;
                if update::newer(version, env!("CARGO_PKG_VERSION")) {
                    found = version.to_string();
                }
            }
        }
        drop(conn);
        drop(session);
    }
    *FOUND.lock().unwrap_or_else(|e| e.into_inner()) = found;
    post(hwnd(window), WM_CHECKED, answered as usize, asked as isize);
}

/// Worker: downloads the MSI of `newest` and its signature; writes the MSI to the temp folder only if
/// the signature matches.
fn get_update(window: usize, newest: String) {
    let mut ok = false;
    if let Some((session, conn)) = github() {
        let base =
            format!("{REPO_PATH}/releases/download/v{newest}/Klacko-{newest}-windows-x64.msi");
        let (status, msi) = http::fetch(&conn, &base, MAX_MSI);
        if status == 200 {
            let (sig_status, signature) = http::fetch(&conn, &format!("{base}.sig"), MAX_SIG);
            if sig_status == 200
                && update::signed(&msi, &signature)
                && let Some(dir) = temp_dir()
            {
                let path = dir.join(format!("Klacko-{newest}-windows-x64.msi"));
                if std::fs::write(&path, &msi).is_ok() {
                    *PACKAGE.lock().unwrap_or_else(|e| e.into_inner()) = Some(path);
                    ok = true;
                }
            }
        }
        drop(conn);
        drop(session);
    }
    post(hwnd(window), WM_FETCHED, ok as usize, 0);
}

/// Starts a worker of `kind` unless an update step is already running. Checks clear `newest` first.
pub fn start_check(asked: bool) {
    if app::with(|a| a.updating.get()) {
        return;
    }
    app::with(|a| a.newest.borrow_mut().clear());
    let window = app::with(|a| a.window.get()).0 as usize;
    if spawn(move || check(window, asked)) {
        app::with(|a| a.updating.set(true));
    }
}

/// Starts the download of the newest version found.
pub fn start_get(newest: String) {
    if app::with(|a| a.updating.get()) {
        return;
    }
    let window = app::with(|a| a.window.get()).0 as usize;
    if spawn(move || get_update(window, newest)) {
        app::with(|a| a.updating.set(true));
    }
}

/// Reads the result of the last check, for WM_CHECKED.
pub fn take_found() -> String {
    std::mem::take(&mut *FOUND.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Shows the "update available" question and starts the download on Yes.
pub fn offer_update() {
    let newest = app::with(|a| a.newest.borrow().clone());
    if app::with(|a| a.asking.get() || a.updating.get()) || newest.is_empty() {
        return;
    }
    let text = wide(&format!(
        "Klacko {newest} is available.\n\nDownload it, install it and restart?"
    ));
    app::with(|a| a.asking.set(true));
    let window = app::with(|a| a.window.get());
    // SAFETY: the window is alive; the strings are NUL-terminated and alive for the call.
    let answer = unsafe {
        MessageBoxW(
            Some(window),
            PCWSTR(text.as_ptr()),
            PCWSTR(wide(APP).as_ptr()),
            MB_YESNO | MB_ICONQUESTION | MB_SETFOREGROUND,
        )
    };
    app::with(|a| a.asking.set(false));
    if answer == IDYES {
        start_get(newest);
    }
    crate::settings::sync();
}

/// Starts Windows Installer on the downloaded MSI, or tells the user it could not start.
pub fn run_installer() {
    let package = PACKAGE.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let started = package.and_then(|path| {
        let system = std::env::var_os("SystemRoot")?;
        let msiexec = PathBuf::from(system).join("System32").join("msiexec.exe");
        std::process::Command::new(msiexec)
            .arg("/i")
            .arg(path)
            .arg("/qb")
            .spawn()
            .ok()
    });
    if started.is_none() {
        let window = app::with(|a| a.window.get());
        // SAFETY: the window is alive; the strings are static NUL-terminated text.
        unsafe {
            MessageBoxW(
                Some(window),
                PCWSTR(wide("Could not start Windows Installer.").as_ptr()),
                PCWSTR(wide(APP).as_ptr()),
                MB_ICONWARNING,
            );
        }
    }
}
