//! Typed AppKit and Foundation calls the owner makes: activation, quitting, opening files and URLs,
//! the modal alert and the single-instance check. Each function wraps one AppKit or Foundation call.

use std::path::Path;

use objc2::MainThreadMarker;
use objc2_app_kit::{NSAlert, NSApplication, NSRunningApplication, NSWorkspace};
use objc2_foundation::{NSArray, NSString, NSURL};

use crate::paths;

/// `NSAlertFirstButtonReturn`.
const FIRST_BUTTON: isize = 1000;

/// Brings Klacko to the front: `[NSApp activateIgnoringOtherApps:YES]`.
#[allow(deprecated)] // `activate` needs macOS 14, and the app still targets older systems.
pub fn activate(mtm: MainThreadMarker) {
    NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
}

/// `[NSApp terminate:nil]`.
pub fn terminate(mtm: MainThreadMarker) {
    NSApplication::sharedApplication(mtm).terminate(None);
}

/// Opens a URL string with NSWorkspace.
pub fn open_url(url: &str) {
    if let Some(url) = NSURL::URLWithString(&NSString::from_str(url)) {
        NSWorkspace::sharedWorkspace().openURL(&url);
    }
}

/// Selects `path` in a Finder window: `activateFileViewerSelectingURLs:`.
pub fn reveal(path: &Path) {
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    NSWorkspace::sharedWorkspace()
        .activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&[url]));
}

/// Shows an NSAlert with `buttons` and returns the chosen button's index (0 for the first).
pub fn alert(mtm: MainThreadMarker, message: &str, info: &str, buttons: &[&str]) -> isize {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(message));
    alert.setInformativeText(&NSString::from_str(info));
    for button in buttons {
        alert.addButtonWithTitle(&NSString::from_str(button));
    }
    activate(mtm);
    alert.runModal() - FIRST_BUTTON
}

/// True when another copy with the app's bundle id is running: any running copy whose pid differs
/// from ours. Our own entry may be absent at launch, so a plain count is not enough.
pub fn other_instances_running() -> bool {
    let me = std::process::id() as i32;
    NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(
        paths::DOMAIN,
    ))
    .iter()
    .any(|app| app.processIdentifier() != me)
}
