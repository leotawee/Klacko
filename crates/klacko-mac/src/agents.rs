//! Login item and the menu-bar LaunchAgent: their launchd state, and removal of the pre-rename
//! daemon. Every function here runs `launchctl` or writes under `~/Library`, so
//! callers keep them off the main thread.

use std::fs;

use crate::paths;

unsafe extern "C" {
    fn getuid() -> u32;
}

fn uid() -> u32 {
    // SAFETY: `getuid` takes no arguments, reads no memory and cannot fail.
    unsafe { getuid() }
}

/// Runs `/bin/launchctl` and returns its exit code and stdout followed by stderr.
fn launchctl(args: &[&str]) -> (i32, String) {
    match std::process::Command::new("/bin/launchctl")
        .args(args)
        .output()
    {
        Ok(out) => {
            let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
            text.push_str(&String::from_utf8_lossy(&out.stderr));
            (out.status.code().unwrap_or(-1), text)
        }
        Err(_) => (-1, String::new()),
    }
}

/// `launchctl print-disabled` writes `=> disabled`; older macOS writes `=> true`.
fn is_disabled(label: &str, listing: &str) -> bool {
    ["disabled", "true"]
        .iter()
        .any(|value| listing.contains(&format!("\"{label}\" => {value}")))
}

/// Whether the menu-bar agent starts at login. True unless launchd marks it disabled.
pub fn starts_at_login() -> bool {
    let gui = format!("gui/{}", uid());
    let (_, listing) = launchctl(&["print-disabled", &gui]);
    !is_disabled(paths::MENUBAR_LABEL, &listing)
}

/// Enables or disables the menu-bar agent at login.
pub fn set_starts_at_login(on: bool) {
    let target = format!("gui/{}/{}", uid(), paths::MENUBAR_LABEL);
    launchctl(&[if on { "enable" } else { "disable" }, &target]);
}

/// Writes the menu-bar LaunchAgent for the app bundle's executable when its bytes differ. The write
/// is atomic: a temp file renamed over the plist, so a crash never leaves a half-written agent.
pub fn sync_menubar() -> std::io::Result<()> {
    let exe = paths::bundle_executable(&paths::bundle_path()).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "the app bundle path is not absolute",
        )
    })?;
    let xml = paths::menubar_agent_xml(&exe.to_string_lossy());
    let plist = paths::menubar_plist();
    if fs::read(&plist).ok().as_deref() == Some(xml.as_slice()) {
        return Ok(());
    }
    if let Some(dir) = plist.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = plist.with_extension("plist.tmp");
    fs::write(&tmp, &xml)?;
    fs::rename(&tmp, &plist)
}

/// Removes the pre-rename daemon: boots it out, then deletes its LaunchAgent and app bundle.
/// Does nothing when the legacy agent is absent.
pub fn migrate_legacy_daemon() {
    let legacy = paths::legacy_agent_plist();
    if !legacy.exists() {
        return;
    }
    let target = format!("gui/{}/{}", uid(), paths::DOMAIN);
    launchctl(&["bootout", &target]);
    let _ = fs::remove_file(&legacy);
    let _ = fs::remove_dir_all(paths::legacy_daemon_bundle());
}

#[cfg(test)]
mod tests {
    use super::is_disabled;

    #[test]
    fn disabled_in_current_format() {
        let listing =
            "disabled services = {\n\t\"io.github.vactuzx-dot.thock.menubar\" => disabled\n}";
        assert!(is_disabled("io.github.vactuzx-dot.thock.menubar", listing));
    }

    #[test]
    fn disabled_in_older_format() {
        let listing = "\t\"io.github.vactuzx-dot.thock.menubar\" => true";
        assert!(is_disabled("io.github.vactuzx-dot.thock.menubar", listing));
    }

    #[test]
    fn enabled_or_absent_is_not_disabled() {
        let listing =
            "\t\"io.github.vactuzx-dot.thock.menubar\" => enabled\n\t\"other.agent\" => disabled";
        assert!(!is_disabled("io.github.vactuzx-dot.thock.menubar", listing));
        assert!(!is_disabled("io.github.vactuzx-dot.thock.menubar", ""));
    }
}
