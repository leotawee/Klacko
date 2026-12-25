//! Per-frame label animations: the spinner beside "get more" and the typing logo. Their timers
//! send `spinTick:` / `logoStep:` to the shared target on the main thread.

use std::cell::RefCell;
use std::thread::LocalKey;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2_app_kit::NSTextField;
use objc2_foundation::{NSString, NSTimer};

use super::actions::ActionTarget;
use crate::{settings, theme};

/// Puts one frame's text on a label.
pub(super) type Render = fn(&NSTextField, &str);

/// A plain label: the frame is the whole text.
fn plain(label: &NSTextField, text: &str) {
    label.setStringValue(&NSString::from_str(text));
}

/// The spinner's frames: `|`, `/`, `-`, `\`.
fn spinner_text(tick: usize) -> String {
    settings::spinner_char(tick).to_string()
}

/// A running animation: its timer, label and frame source. `lead` is how far the frame index
/// trails the tick: the spinner draws frame 0 on its first tick, the logo draws frame 1 first.
pub(super) struct Anim {
    label: Retained<NSTextField>,
    timer: Retained<NSTimer>,
    tick: usize,
    lead: usize,
    frame: fn(usize) -> String,
    render: Render,
}

pub(super) type Slot = RefCell<Option<Anim>>;

thread_local! {
    pub(super) static SPIN: Slot = const { RefCell::new(None) };
    pub(super) static TYPING: Slot = const { RefCell::new(None) };
}

/// How one animation ticks: its timer interval, frame lead, frame source and label writer.
struct Kind {
    interval: f64,
    lead: usize,
    frame: fn(usize) -> String,
    render: Render,
    selector: fn() -> Sel,
}

const SPINNER: Kind = Kind {
    interval: 0.12,
    lead: 1,
    frame: spinner_text,
    render: plain,
    selector: || objc2::sel!(spinTick:),
};

const LOGO: Kind = Kind {
    interval: 0.14,
    lead: 0,
    frame: theme::logo_frame,
    render: theme::set_keyboard_text,
    selector: || objc2::sel!(logoStep:),
};

/// Starts the spinner on `label` every 0.12 s, unless it is already running. Nothing is drawn
/// until the first tick.
pub(super) fn start_spinner(label: &Retained<NSTextField>, target: &ActionTarget) {
    start(&SPIN, label, target, &SPINNER);
}

/// Starts the typing logo on `label` every 0.14 s, unless it is already running.
pub(super) fn start_typing(label: &Retained<NSTextField>, target: &ActionTarget) {
    start(&TYPING, label, target, &LOGO);
}

fn start(
    slot: &'static LocalKey<Slot>,
    label: &Retained<NSTextField>,
    target: &ActionTarget,
    kind: &Kind,
) {
    slot.with(|s| {
        if s.borrow().is_some() {
            return;
        }
        let target: &AnyObject = target;
        // SAFETY: the run loop retains the timer; `target` is kept alive by `Settings`.
        let timer = unsafe {
            NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
                kind.interval,
                target,
                (kind.selector)(),
                None,
                true,
            )
        };
        *s.borrow_mut() = Some(Anim {
            label: label.clone(),
            timer,
            tick: 0,
            lead: kind.lead,
            frame: kind.frame,
            render: kind.render,
        });
    });
}

/// Invalidates `slot`'s timer and returns its label, or `None` when it was not running.
pub(super) fn stop(slot: &'static LocalKey<Slot>) -> Option<Retained<NSTextField>> {
    slot.with(|s| {
        let anim = s.borrow_mut().take()?;
        anim.timer.invalidate();
        Some(anim.label)
    })
}

/// Advances `slot`'s animation one frame. Called from its timer on the main thread.
pub(super) fn step(slot: &'static LocalKey<Slot>) {
    slot.with(|s| {
        if let Some(anim) = s.borrow_mut().as_mut() {
            anim.tick += 1;
            let text = (anim.frame)(anim.tick - anim.lead);
            (anim.render)(&anim.label, &text);
        }
    });
}
