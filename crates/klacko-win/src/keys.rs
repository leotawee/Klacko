//! Keyboard: the low-level hook plays one sound per key press. It keeps only which keys are down,
//! so auto-repeat stays silent; nothing typed is stored or sent.

use std::cell::Cell;

use klacko_core::keys;
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_BACK, VK_CAPITAL, VK_DOWN, VK_ESCAPE, VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LSHIFT, VK_LWIN,
    VK_RCONTROL, VK_RETURN, VK_RIGHT, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, HC_ACTION, KBDLLHOOKSTRUCT, WM_KEYDOWN, WM_SYSKEYDOWN,
};

use crate::app;
use crate::audio;

/// Keys that have their own sound name, as (virtual key, sound name). The names are the ones the
/// macOS app uses; `keys::index_of_name` turns them into the shared special index.
const SPECIALS: [(u32, &str); 18] = [
    (VK_RETURN.0 as u32, "return"),
    (VK_TAB.0 as u32, "tab"),
    (VK_SPACE.0 as u32, "space"),
    (VK_BACK.0 as u32, "delete"),
    (VK_ESCAPE.0 as u32, "escape"),
    (VK_LEFT.0 as u32, "left"),
    (VK_RIGHT.0 as u32, "right"),
    (VK_UP.0 as u32, "up"),
    (VK_DOWN.0 as u32, "down"),
    (VK_LSHIFT.0 as u32, "shift"),
    (VK_RSHIFT.0 as u32, "shift"),
    (VK_LCONTROL.0 as u32, "control"),
    (VK_RCONTROL.0 as u32, "control"),
    (VK_LMENU.0 as u32, "option"),
    (VK_RMENU.0 as u32, "option"),
    (VK_LWIN.0 as u32, "command"),
    (VK_RWIN.0 as u32, "command"),
    (VK_CAPITAL.0 as u32, "capslock"),
];

thread_local! {
    /// xorshift state, seeded from the clock on first use.
    static RANDOM: Cell<u32> = const { Cell::new(0) };
}

/// Next value of the xorshift generator: a different sound even for presses in one clock tick.
fn next_random() -> u32 {
    RANDOM.with(|state| {
        let mut x = state.get();
        if x == 0 {
            // SAFETY: GetTickCount has no arguments and cannot fail.
            x = unsafe { GetTickCount() } | 1;
        }
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        state.set(x);
        x
    })
}

/// The shared special index of a virtual key, or 0 for an ordinary key.
fn special_index(vk: u32) -> u8 {
    SPECIALS
        .iter()
        .find(|(key, _)| *key == vk)
        .map_or(0, |(_, name)| keys::index_of_name(name))
}

/// Plays the sound for one key press: its own file when there is one, silence for modifiers
/// without one, otherwise a random generic sound.
fn key_down(vk: u32) {
    let special = special_index(vk);
    let picked = app::with(|a| {
        a.pack
            .borrow()
            .pick(special, |n| next_random() as usize % n)
    });
    if let Some(index) = picked {
        audio::play_sound(index);
    }
}

/// Low-level keyboard hook. Only the first press of a key plays; the state of every key is kept
/// so that auto-repeat is ignored. Called on the window thread.
pub extern "system" fn on_key(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: with HC_ACTION the system passes a KBDLLHOOKSTRUCT in lParam for this call.
        let k = unsafe { &*(l.0 as *const KBDLLHOOKSTRUCT) };
        let press = w.0 as u32 == WM_KEYDOWN || w.0 as u32 == WM_SYSKEYDOWN;
        if (k.vkCode as usize) < 256 {
            app::with(|a| {
                let slot = &a.down[k.vkCode as usize];
                if press && a.enabled.get() && !slot.get() {
                    key_down(k.vkCode);
                }
                slot.set(press);
            });
        }
    }
    // SAFETY: the hook chain expects every call to be passed on.
    unsafe { CallNextHookEx(None, code, w, l) }
}
