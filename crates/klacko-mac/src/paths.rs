//! Fixed identifiers and locations. The bundle id, LaunchAgent labels and notification name are
//! stored on users' machines, so changing one orphans existing preferences, agents or listeners.

use std::path::{Path, PathBuf};

use objc2_foundation::NSBundle;

/// Bundle id and daemon label; also the NSUserDefaults domain.
pub const DOMAIN: &str = "io.github.vactuzx-dot.thock";
/// LaunchAgent label of the menu-bar app.
pub const MENUBAR_LABEL: &str = "io.github.vactuzx-dot.thock.menubar";
/// Distributed notification that asks a running copy to show Settings.
pub const SHOW_SETTINGS: &str = "io.github.vactuzx-dot.thock.showSettings";
pub const PRIVACY_PANE: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";
pub const RELEASES: &str = "https://github.com/leotawee/Klacko/releases/latest";

/// `~/Library/LaunchAgents/<MENUBAR_LABEL>.plist`.
pub fn menubar_plist() -> PathBuf {
    home()
        .join("Library/LaunchAgents")
        .join(format!("{MENUBAR_LABEL}.plist"))
}

/// Pre-rename LaunchAgent plist, removed by migration.
pub fn legacy_agent_plist() -> PathBuf {
    home()
        .join("Library/LaunchAgents")
        .join(format!("{DOMAIN}.plist"))
}

/// Pre-rename daemon bundle, removed by migration.
pub fn legacy_daemon_bundle() -> PathBuf {
    home().join("Applications/ThockDaemon.app")
}

/// `~/Library/Application Support/thock/packs`.
pub fn packs_dir() -> PathBuf {
    home().join("Library/Application Support/thock/packs")
}

pub fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}

/// The `.app` bundle this process runs from, as `NSBundle.mainBundle` reports it. Unlike
/// `current_exe`, this is the bundle's own absolute path, so relaunch, updates and the LaunchAgent
/// all see the same path.
pub fn bundle_path() -> PathBuf {
    PathBuf::from(NSBundle::mainBundle().bundlePath().to_string())
}

/// The Klacko executable inside `bundle`, the program the LaunchAgent runs. `None` when `bundle`
/// is relative: launchd would resolve a relative program against its own working directory.
pub fn bundle_executable(bundle: &Path) -> Option<PathBuf> {
    bundle
        .is_absolute()
        .then(|| bundle.join("Contents/MacOS/Klacko"))
}

/// Bytes the app writes to its LaunchAgent plist. Pure: `exe` is the Klacko executable path.
pub fn menubar_agent_xml(exe: &str) -> Vec<u8> {
    let mut s = String::new();
    s.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    s.push_str("<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n");
    s.push_str("<plist version=\"1.0\">\n<dict>\n");
    s.push_str("\t<key>AbandonProcessGroup</key>\n\t<true/>\n");
    s.push_str("\t<key>KeepAlive</key>\n\t<dict>\n\t\t<key>SuccessfulExit</key>\n\t\t<false/>\n\t</dict>\n");
    s.push_str(&format!(
        "\t<key>Label</key>\n\t<string>{MENUBAR_LABEL}</string>\n"
    ));
    s.push_str("\t<key>ProgramArguments</key>\n\t<array>\n");
    s.push_str(&format!("\t\t<string>{}</string>\n", xml_escape(exe)));
    s.push_str("\t</array>\n");
    s.push_str("\t<key>RunAtLoad</key>\n\t<true/>\n");
    s.push_str("</dict>\n</plist>\n");
    s.into_bytes()
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menubar_agent_xml_names_label_and_escapes_exe() {
        let xml = String::from_utf8(menubar_agent_xml("/Apps/Tom & Jerry/Klacko")).unwrap();
        assert!(xml.contains(&format!("<string>{MENUBAR_LABEL}</string>")));
        assert!(xml.contains("<string>/Apps/Tom &amp; Jerry/Klacko</string>"));
        assert!(!xml.contains("Tom & Jerry"));
    }

    #[test]
    fn bundle_executable_is_the_program_inside_the_bundle() {
        assert_eq!(
            bundle_executable(Path::new("/Applications/Klacko.app")),
            Some(PathBuf::from(
                "/Applications/Klacko.app/Contents/MacOS/Klacko"
            ))
        );
    }

    #[test]
    fn bundle_executable_refuses_a_relative_bundle() {
        assert_eq!(bundle_executable(Path::new("Klacko.app")), None);
    }
}
