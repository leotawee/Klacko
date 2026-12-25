// Paths, the settings file and the small file helpers every command shares. The settings file
// is read and written line by line, each read capped at 255 bytes and split at newlines.

use std::fs::{self, DirBuilder, Permissions};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};

pub const HELPER: &str = "/usr/local/libexec/klacko-keys";
pub const REPO: &str = "https://github.com/leotawee/Klacko";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The largest file the engine reads whole (downloads and update archives).
pub const MAX_DOWNLOAD: u64 = 64 << 20;

pub fn home() -> PathBuf {
    match std::env::var_os("HOME") {
        Some(h) if !h.is_empty() => PathBuf::from(h),
        _ => PathBuf::from("/tmp"), // HOME is always set in a user session
    }
}

// Commands that touch the settings or packs need HOME; only `version` and `about` work without it.
pub fn has_home() -> bool {
    home_set(std::env::var_os("HOME").as_deref())
}

// Pure so the missing/empty cases are testable without touching the process env.
fn home_set(home: Option<&std::ffi::OsStr>) -> bool {
    matches!(home, Some(h) if !h.is_empty())
}

pub fn packs_dir() -> PathBuf {
    home().join(".local/share/klacko/packs")
}

pub fn settings_path() -> PathBuf {
    home().join(".config/klacko/settings")
}

pub fn state_dir() -> PathBuf {
    home().join(".local/state/klacko")
}

// A user-writable runtime dir; without XDG_RUNTIME_DIR a per-uid /tmp name avoids one user's
// lock file colliding with (or being pre-planted to attack) another's.
pub fn lock_path() -> PathBuf {
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(x) if !x.is_empty() => PathBuf::from(x).join("klacko.lock"),
        _ => {
            // SAFETY: getuid has no preconditions and cannot fail.
            let uid = unsafe { libc::getuid() };
            PathBuf::from(format!("/tmp/klacko-{uid}.lock"))
        }
    }
}

pub fn is_dir(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_dir())
}

fn mkdir(dir: &Path) {
    let _ = DirBuilder::new().mode(0o755).create(dir); // EEXIST is fine
}

// mkdir -p for the parents of a file path (the file itself is not created).
pub fn mkdir_parents(file: &Path) {
    if let Some(parent) = file.parent() {
        for dir in parent.ancestors().collect::<Vec<_>>().into_iter().rev() {
            if !dir.as_os_str().is_empty() {
                mkdir(dir);
            }
        }
    }
}

// mkdir -p for a directory path, the directory included.
pub fn mkdir_dir(dir: &Path) {
    let _ = DirBuilder::new().recursive(true).mode(0o755).create(dir);
}

// Recursive remove, used for abandoned ".part" folders and the update scratch directory.
pub fn rmtree(path: &Path) {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => {
            let _ = fs::remove_dir_all(path);
        }
        Ok(_) => {
            let _ = fs::remove_file(path);
        }
        Err(_) => {}
    }
}

// Lines as fgets(…, 256) returns them: each ends at a newline or after 255 bytes.
fn c_lines(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = data;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let end = rest
            .iter()
            .position(|&b| b == b'\n')
            .map_or(rest.len(), |p| p + 1)
            .min(255);
        let (line, tail) = rest.split_at(end);
        rest = tail;
        Some(line)
    })
}

// A line without its CR/LF, as strcspn(line, "\r\n") cuts it.
fn trim_line(line: &[u8]) -> &[u8] {
    let end = line
        .iter()
        .position(|&b| b == b'\r' || b == b'\n')
        .unwrap_or(line.len());
    &line[..end]
}

// The value of the first "key=value" line with this key, or None.
pub fn read_setting(key: &str) -> Option<String> {
    let data = fs::read(settings_path()).ok()?;
    for line in c_lines(&data) {
        let line = trim_line(line);
        if let Some(eq) = line.iter().position(|&b| b == b'=')
            && &line[..eq] == key.as_bytes()
        {
            return Some(String::from_utf8_lossy(&line[eq + 1..]).into_owned());
        }
    }
    None
}

// Replaces one key in the settings file, keeping the other lines and the file's order. A
// repeated key is dropped after its first occurrence.
pub fn set_setting(key: &str, value: &str) {
    let file = settings_path();
    mkdir_parents(&file);
    let mut tmp = file.clone().into_os_string();
    tmp.push(".new");
    let input = fs::read(&file).unwrap_or_default();
    let mut out: Vec<u8> = Vec::new();
    let mut written = false;
    for line in c_lines(&input) {
        let trimmed = trim_line(line);
        let is_key = trimmed
            .iter()
            .position(|&b| b == b'=')
            .is_some_and(|eq| &trimmed[..eq] == key.as_bytes());
        if is_key {
            if !written {
                out.extend_from_slice(format!("{key}={value}\n").as_bytes());
            }
            written = true;
        } else {
            out.extend_from_slice(line);
        }
    }
    if !written {
        out.extend_from_slice(format!("{key}={value}\n").as_bytes());
    }
    if fs::write(&tmp, &out).is_ok() {
        let _ = fs::rename(&tmp, &file);
    }
}

// The settings the engine and the commands use, with their defaults (volume 40, no pack).
pub struct Settings {
    pub volume: f64,
    pub pack: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            volume: 40.0,
            pack: String::new(),
        }
    }
}

// strtod that must consume the whole string, after the leading white space strtod skips.
fn c_strtod(s: &str) -> Option<f64> {
    s.trim_start_matches([' ', '\t', '\n', '\x0b', '\x0c', '\r'])
        .parse::<f64>()
        .ok()
}

impl Settings {
    // Applies volume and pack from the file. A key that is absent keeps its current value.
    pub fn load(&mut self) {
        if let Some(v) = read_setting("volume").as_deref().and_then(c_strtod) {
            // NaN passes through the clamp unchanged.
            self.volume = v.clamp(0.0, 100.0);
        }
        if let Some(p) = read_setting("pack") {
            self.pack = p;
        }
    }

    // Sound is on unless the setting is exactly "0" (an absent setting is on).
    pub fn enabled() -> bool {
        read_setting("enabled").is_none_or(|v| v != "0")
    }
}

// Writes a whole file and sets its mode; a failed write leaves nothing behind.
pub fn write_file(path: &Path, data: &[u8], mode: u32) -> bool {
    let ok = fs::write(path, data).is_ok();
    let _ = fs::set_permissions(path, Permissions::from_mode(mode));
    if !ok {
        let _ = fs::remove_file(path);
    }
    ok
}

// Reads a whole file, capped at MAX_DOWNLOAD. None on any failure.
pub fn slurp(path: &Path) -> Option<Vec<u8>> {
    if fs::metadata(path).ok()?.len() > MAX_DOWNLOAD {
        return None;
    }
    fs::read(path).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_set_rejects_missing_and_empty() {
        assert!(!home_set(None));
        assert!(!home_set(Some(std::ffi::OsStr::new(""))));
        assert!(home_set(Some(std::ffi::OsStr::new("/root"))));
    }
}
