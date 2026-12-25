//! macOS menu-bar app `Klacko`.

mod about;
mod agents;
mod app;
mod appkit;
mod menu;
mod net;
mod online;
mod paths;
mod prefs;
mod settings;
mod settings_window;
mod theme;
mod updater;
mod updates;

use std::rc::Rc;

use objc2::MainThreadMarker;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{NSAppearance, NSAppearanceNameDarkAqua, NSApplication};

/// `Klacko -t [dir]` runs the engine self-test and exits before any UI is created.
fn selftest_exit(args: &[String]) -> Option<i32> {
    let index = args.iter().position(|a| a == "-t")?;
    let dir = args
        .get(index + 1)
        .filter(|a| !a.starts_with('-'))
        .map(String::as_str);
    Some(klacko_mac_engine::selftest(dir))
}

/// Creates the owner, installs the menu and Settings handlers, and runs the Cocoa event loop.
/// The app delegate is the owner's target, so AppKit's lifecycle calls reach the owner.
fn run() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let owner = Rc::new(app::App::new(mtm));
    let menu_owner = Rc::clone(&owner);
    menu::set_handler(Box::new(move |act| menu_owner.menu_act(act)));
    let settings_owner = Rc::clone(&owner);
    settings_window::set_handler(Box::new(move |act| settings_owner.settings_act(act)));
    let application = NSApplication::sharedApplication(mtm);
    // Set DarkAqua before the menu is built, so the menu inherits the dark appearance.
    // SAFETY: `NSAppearanceNameDarkAqua` is an AppKit constant that is always defined.
    let dark = unsafe { NSAppearance::appearanceNamed(NSAppearanceNameDarkAqua) }
        .expect("the DarkAqua appearance exists");
    application.setAppearance(Some(&dark));
    application.setDelegate(Some(ProtocolObject::from_ref(owner.target())));
    application.run();
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(code) = selftest_exit(&args) {
        std::process::exit(code);
    }
    run();
}

#[cfg(test)]
mod tests {
    use super::paths;

    #[test]
    fn agent_plist_names_the_menubar_label() {
        let xml = paths::menubar_agent_xml("/Applications/Klacko.app/Contents/MacOS/Klacko");
        let s = String::from_utf8(xml).unwrap();
        assert!(s.contains("<string>io.github.vactuzx-dot.thock.menubar</string>"));
    }
}
