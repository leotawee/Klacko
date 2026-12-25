//! Settings window state that needs no AppKit: status mark, volume label and spinner frames.
//! The window controls in `settings_window` are wired in on top of these.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSAppearance, NSAppearanceNameDarkAqua, NSWindow};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use crate::theme;

/// `EngineState` as the settings window shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineState {
    On,
    Off,
    NeedsPermission,
    NeedsPack,
    NoAudio,
}

/// The status row: `(mark, text, show_permission_rows)`, as `SettingsWindowController.refresh`.
pub fn status(state: EngineState) -> (&'static str, &'static str, bool) {
    match state {
        EngineState::On => ("[x]", "running", false),
        EngineState::NeedsPermission => ("[!]", "needs accessibility permission", true),
        EngineState::NeedsPack => ("[!]", "no sound pack — download one below", false),
        EngineState::NoAudio => ("[!]", "no audio output available", false),
        EngineState::Off => ("[ ]", "off", false),
    }
}

/// The volume label next to the slider, from the 0–100 slider value.
pub fn volume_percent(slider: f64) -> i64 {
    slider.round() as i64
}

/// The spinner shown while a pack downloads: `|`, `/`, `-`, `\`, one step per 0.12 s tick.
pub fn spinner_char(tick: usize) -> char {
    ['|', '/', '-', '\\'][tick % 4]
}

/// The borderless settings panel: black, no system frame, can become key so its controls work.
pub const PANEL_WIDTH: f64 = 420.0;
pub const PANEL_HEIGHT: f64 = 460.0;

/// A borderless, opaque, dark-appearance panel that survives closing. The caller sets the title
/// and content.
pub fn new_panel(mtm: MainThreadMarker, width: f64, height: f64) -> Retained<Panel> {
    let rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(width, height));
    // SAFETY: `initWithContentRect:styleMask:backing:defer:` on a freshly allocated Panel;
    // styleMask 0 is borderless and backing 2 is buffered.
    let panel: Retained<Panel> = unsafe {
        msg_send![Panel::alloc(mtm), initWithContentRect: rect, styleMask: 0usize, backing: 2usize, defer: false]
    };
    // SAFETY: the panel is ours and must survive closing, so AppKit must not release it on close.
    unsafe { panel.setReleasedWhenClosed(false) };
    panel.setMovableByWindowBackground(true);
    panel.setBackgroundColor(Some(&theme::bg()));
    panel.setOpaque(true);
    // SAFETY: reads AppKit's DarkAqua appearance name constant, which is always defined.
    let dark = unsafe { NSAppearance::appearanceNamed(NSAppearanceNameDarkAqua) }
        .expect("the DarkAqua appearance exists");
    // SAFETY: `setAppearance:` takes an NSAppearance; the panel is ours and on the main thread.
    unsafe {
        let _: () = msg_send![&*panel, setAppearance: &*dark];
    }
    panel
}

define_class!(
    // SAFETY: NSWindow allows subclassing; the overrides are the key-window query and Esc.
    #[unsafe(super(NSWindow))]
    #[thread_kind = MainThreadOnly]
    pub struct Panel;

    impl Panel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            true
        }

        /// Esc closes the panel: `cancelOperation:` is the Cocoa responder action for Escape.
        #[unsafe(method(cancelOperation:))]
        fn cancel_operation(&self, _sender: Option<&AnyObject>) {
            self.close();
        }
    }
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_marks_and_texts() {
        assert_eq!(status(EngineState::On), ("[x]", "running", false));
        assert!(status(EngineState::NeedsPermission).2);
        assert_eq!(status(EngineState::Off).0, "[ ]");
    }

    #[test]
    fn spinner_cycles_through_four_marks() {
        let marks: String = (0..5).map(spinner_char).collect();
        assert_eq!(marks, "|/-\\|");
    }
}
