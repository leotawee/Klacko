//! Listen-only keyboard tap, its callbacks, and the 5 s housekeeping timer.
//! All of it runs on the main run loop; nothing here may panic across the C boundary.

use std::ffi::c_void;
use std::ptr;

use crate::ffi::*;
use crate::{HOUSEKEEPING_SECS, IDLE_STOP_SECS, State, now, stop, with_engine};

/// `kCGSessionEventTap`: the session tap that the C and Swift sources use. `0` is the HID tap.
const TAP_SESSION: u32 = 1;
const TAP_HEAD_INSERT: u32 = 0;
const TAP_LISTEN_ONLY: u32 = 1;
const EVENT_KEY_DOWN: u32 = 10;
const EVENT_FLAGS_CHANGED: u32 = 12;
const EVENT_TAP_DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE;
const EVENT_MASK: u64 = (1u64 << EVENT_KEY_DOWN) | (1u64 << EVENT_FLAGS_CHANGED);
const FIELD_AUTOREPEAT: u32 = 8;
const FIELD_KEYCODE: u32 = 9;
const FLAG_ALPHA_SHIFT: u64 = 0x0001_0000;

/// Modifier keycode and the CGEventFlags bit it toggles.
const MODIFIERS: &[(i64, u64)] = &[
    (56, 0x0002_0000),
    (60, 0x0002_0000),
    (55, 0x0010_0000),
    (54, 0x0010_0000),
    (58, 0x0008_0000),
    (61, 0x0008_0000),
    (59, 0x0004_0000),
    (62, 0x0004_0000),
    (57, FLAG_ALPHA_SHIFT),
    (63, 0x0080_0000),
];

/// Creates the tap and adds it to the main run loop. Returns (tap, source) or None.
pub fn open_tap() -> Option<(CFRef, CFRef)> {
    // SAFETY: `on_event` is a valid callback; no user info is passed.
    let tap = unsafe {
        CGEventTapCreate(
            TAP_SESSION,
            TAP_HEAD_INSERT,
            TAP_LISTEN_ONLY,
            EVENT_MASK,
            on_event,
            ptr::null_mut(),
        )
    };
    if tap.is_null() {
        return None;
    }
    // SAFETY: `tap` is a live Mach port returned above.
    let src = unsafe { CFMachPortCreateRunLoopSource(ptr::null_mut(), tap, 0) };
    if src.is_null() {
        release_tap(tap, ptr::null_mut());
        return None;
    }
    // SAFETY: the main run loop and the common-modes constant are process-wide globals.
    unsafe {
        CFRunLoopAddSource(CFRunLoopGetMain(), src, kCFRunLoopCommonModes);
        CGEventTapEnable(tap, true);
    }
    Some((tap, src))
}

/// Disables and frees a tap made by `open_tap`. `src` may be NULL when the source was never created.
pub fn release_tap(tap: CFRef, src: CFRef) {
    // SAFETY: `tap` and a non-NULL `src` come from `open_tap` and are released exactly once, here.
    unsafe {
        CGEventTapEnable(tap, false);
        if !src.is_null() {
            CFRunLoopRemoveSource(CFRunLoopGetMain(), src, kCFRunLoopCommonModes);
            CFRelease(src);
        }
        CFMachPortInvalidate(tap);
        CFRelease(tap);
    }
}

/// Schedules the 5 s housekeeping timer on the main run loop. Returns NULL on failure.
pub fn open_housekeeper() -> Option<CFRef> {
    // SAFETY: NULL allocator and context select the defaults; `housekeeping` is a valid callback.
    let timer = unsafe {
        CFRunLoopTimerCreate(
            ptr::null_mut(),
            CFAbsoluteTimeGetCurrent() + HOUSEKEEPING_SECS,
            HOUSEKEEPING_SECS,
            0,
            0,
            housekeeping,
            ptr::null_mut(),
        )
    };
    if timer.is_null() {
        return None;
    }
    // SAFETY: `timer` is live and the main run loop is a process-wide global.
    unsafe { CFRunLoopAddTimer(CFRunLoopGetMain(), timer, kCFRunLoopCommonModes) };
    Some(timer)
}

/// Removes, invalidates and releases the housekeeping timer made by `open_housekeeper`.
pub fn release_housekeeper(timer: CFRef) {
    // SAFETY: `timer` comes from `open_housekeeper` and is released exactly once, here.
    unsafe {
        CFRunLoopRemoveTimer(CFRunLoopGetMain(), timer, kCFRunLoopCommonModes);
        CFRunLoopTimerInvalidate(timer);
        CFRelease(timer);
    }
}

extern "C" fn on_event(_proxy: *mut c_void, kind: u32, event: CFRef, _info: *mut c_void) -> CFRef {
    if kind == EVENT_TAP_DISABLED_BY_TIMEOUT {
        if let Some(tap) = with_engine(|s| s.tap) {
            // SAFETY: the tap is the live port owned by the engine state.
            unsafe { CGEventTapEnable(tap, true) };
        }
        return event;
    }
    with_engine(|s| match kind {
        EVENT_KEY_DOWN => {
            if field(event, FIELD_AUTOREPEAT) == 0 {
                let special = s.special_of(field(event, FIELD_KEYCODE));
                s.press(special);
            }
        }
        EVENT_FLAGS_CHANGED => s.flags_changed(event),
        _ => {}
    });
    event
}

extern "C" fn housekeeping(_timer: CFRef, _info: *mut c_void) {
    let stop_engine = with_engine(|s| {
        // SAFETY: the tap is the live port owned by the engine state.
        if !unsafe { CGEventTapIsEnabled(s.tap) } {
            return true;
        }
        if now() - s.last_press > IDLE_STOP_SECS && s.output.running() {
            s.output.stop();
        }
        false
    })
    .unwrap_or(false);
    if stop_engine {
        stop();
    }
}

fn field(event: CFRef, which: u32) -> i64 {
    // SAFETY: `event` is the live event handed to the tap callback.
    unsafe { CGEventGetIntegerValueField(event, which) }
}

fn random_below(upper: usize) -> usize {
    // SAFETY: plain libSystem call with no pointer arguments.
    unsafe { arc4random_uniform(upper as u32) as usize }
}

impl State {
    /// Index of the special file for a keycode, or 0 (generic) when the key has none.
    pub(crate) fn special_of(&self, code: i64) -> u8 {
        self.keymap
            .iter()
            .find(|(key, _)| *key == code)
            .map_or(0, |&(_, index)| index)
    }

    /// Picks a sound for this key and plays it. Modifier keys with no own file stay silent.
    pub(crate) fn press(&mut self, special: u8) {
        if let Some(sound) = self.shared.pack.pick(special, random_below) {
            self.play(sound);
        }
    }

    fn play(&mut self, sound: usize) -> bool {
        self.last_press = now();
        if !self.output.running() && !self.output.start() {
            return false;
        }
        self.shared.mixer.play(sound)
    }

    fn flags_changed(&mut self, event: CFRef) {
        // SAFETY: `event` is the live event handed to the tap callback.
        let flags = unsafe { CGEventGetFlags(event) };
        let code = field(event, FIELD_KEYCODE);
        for &(key, flag) in MODIFIERS {
            let toggled = (flags ^ self.flags_seen) & flag != 0;
            // Caps Lock toggles on both presses, so it counts when the bit is cleared too.
            let pressed = (flags & flag) != 0 || flag == FLAG_ALPHA_SHIFT;
            if key == code && toggled && pressed {
                let special = self.special_of(code);
                self.press(special);
            }
        }
        self.flags_seen = flags;
    }
}
