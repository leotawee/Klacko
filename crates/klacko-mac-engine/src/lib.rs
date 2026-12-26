#![cfg(target_os = "macos")]
//! macOS keyboard "thock" engine.
//!
//! A listen-only CGEventTap turns key presses into sounds from a klacko-core pack; a
//! default-output AudioUnit renders the mixer. Everything runs on the main thread: the engine
//! lives in a thread-local, so `start`, `stop`, and `set_volume` must be called there.
//! Dropping the engine stops the event tap and the timer first, then the AudioUnit, and only
//! then frees the pack, so the render callback never sees a freed pack.

mod audio;
mod ffi;
mod tap;

use std::cell::RefCell;
use std::ffi::{CStr, c_char};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use klacko_core::keys;
use klacko_core::mixer::Mixer;
use klacko_core::packs::{self, Pack};

use audio::Output;
use ffi::*;

const PREFS: &CStr = c"io.github.vactuzx-dot.thock";
const DEFAULT_VOLUME: f64 = 0.4;
/// Seconds without a key press before audio IO stops. Restarting it delays the next sound by about
/// 30 ms, so short pauses in typing must not reach this; an open silent unit costs under 0.5% CPU.
const IDLE_STOP_SECS: f64 = 60.0;
const HOUSEKEEPING_SECS: f64 = 5.0;
/// Keycode and the sound-file stem it plays. Stems are normalized before the index lookup.
const SPECIAL_KEYS: &[(i64, &str)] = &[
    (36, "return"),
    (48, "tab"),
    (49, "space"),
    (51, "delete"),
    (53, "escape"),
    (55, "command"),
    (54, "command"),
    (56, "shift"),
    (60, "shift"),
    (57, "capslock"),
    (58, "option"),
    (61, "option"),
    (59, "control"),
    (62, "control"),
    (63, "fn"),
    (123, "left"),
    (124, "right"),
    (125, "down"),
    (126, "up"),
];

/// Engine status codes.
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThockStatus {
    Ok = 0,
    NoAudio = 1,
    NoPermission = 2,
    NoPack = 3,
}

/// Volume as f32 bits; read by the render callback on CoreAudio's thread.
static GAIN: AtomicU32 = AtomicU32::new(0);

/// The pack and mixer that the render callback reads. Heap-allocated so its address is stable.
struct Shared {
    mixer: Mixer,
    pack: Pack,
}

struct State {
    // Declaration order matters: `output` must drop before `shared`, so the render callback
    // cannot read the pack after it is freed.
    output: Output,
    shared: Box<Shared>,
    tap: CFRef,
    tap_src: CFRef,
    housekeeper: CFRef,
    keymap: Vec<(i64, u8)>,
    flags_seen: u64,
    last_press: f64,
}

impl Drop for State {
    fn drop(&mut self) {
        tap::release_housekeeper(self.housekeeper);
        tap::release_tap(self.tap, self.tap_src);
    }
}

thread_local! {
    static ENGINE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Runs `f` on the engine state if one exists and is not already borrowed.
fn with_engine<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    ENGINE.with(|e| {
        let mut slot = e.try_borrow_mut().ok()?;
        slot.as_mut().map(f)
    })
}

fn now() -> f64 {
    // SAFETY: no arguments; returns the current absolute time.
    unsafe { CFAbsoluteTimeGetCurrent() }
}

/// Starts the engine, restarting it if already running. Must be called on the main thread.
pub fn start() -> ThockStatus {
    stop();
    // SAFETY: AXIsProcessTrusted takes no arguments and does not prompt.
    if unsafe { AXIsProcessTrusted() } == 0 {
        return ThockStatus::NoPermission;
    }
    prefs_synchronize();
    set_volume(pref_volume());
    let Some(dir) = default_dir() else {
        return ThockStatus::NoPack;
    };
    let pack = packs::load(&dir);
    if pack.sounds.is_empty() || !pack.has_generic() {
        return ThockStatus::NoPack;
    }
    let shared = Box::new(Shared {
        mixer: Mixer::new(),
        pack,
    });
    let Some(output) = Output::open(&shared) else {
        return ThockStatus::NoAudio;
    };
    let Some((tap, tap_src)) = tap::open_tap() else {
        return ThockStatus::NoPermission;
    };
    let Some(housekeeper) = tap::open_housekeeper() else {
        tap::release_tap(tap, tap_src);
        return ThockStatus::NoAudio;
    };
    let keymap = build_keymap();
    let state = State {
        output,
        shared,
        tap,
        tap_src,
        housekeeper,
        keymap,
        flags_seen: 0,
        last_press: 0.0,
    };
    ENGINE.with(|e| *e.borrow_mut() = Some(state));
    ThockStatus::Ok
}

/// Stops the tap, the timer and the audio, then frees the pack. No-op when not running.
pub fn stop() {
    let taken = ENGINE.with(|e| e.borrow_mut().take());
    drop(taken);
}

pub fn running() -> bool {
    ENGINE.with(|e| e.borrow().is_some())
}

/// Sets the output gain. Values are clamped to 0..=1 (NaN passes through, as in C).
pub fn set_volume(volume: f64) {
    let v = volume.clamp(0.0, 1.0);
    GAIN.store((v as f32).to_bits(), Ordering::Relaxed);
}

/// Plays every pack sound twice and reports how many came out. Returns a `ThockStatus` value.
pub fn selftest(dir: Option<&str>) -> i32 {
    let (dir, shown) = match dir {
        Some(d) => (PathBuf::from(d), d.to_owned()),
        None => {
            let base = packs_base();
            let Some(found) = base.as_deref().and_then(pick_pack_dir) else {
                eprintln!(
                    "thock: no sound pack in {} — download one from Klacko › Settings",
                    base.unwrap_or_default().display()
                );
                return ThockStatus::NoPack as i32;
            };
            let shown = found.display().to_string();
            (found, shown)
        }
    };
    let pack = packs::load(&dir);
    if pack.sounds.is_empty() || !pack.has_generic() {
        eprintln!("thock: need at least one generic .wav in {}", dir.display());
        return ThockStatus::NoPack as i32;
    }
    let n = pack.sounds.len();
    let shared = Box::new(Shared {
        mixer: Mixer::new(),
        pack,
    });
    set_volume(pref_volume());
    let Some(output) = Output::open(&shared) else {
        eprintln!("thock: cannot open the audio output");
        return ThockStatus::NoAudio as i32;
    };
    let mut played = 0;
    for i in 0..2 * n {
        let index = i % n;
        let pcm = &shared.pack.sounds[index];
        let started = (output.running() || output.start()) && shared.mixer.play(index);
        let seconds = pcm.frames() as f64 / f64::from(pcm.rate) + 0.15;
        // SAFETY: pumps the default run-loop mode for `seconds`; the mode constant is a global.
        unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, seconds, 0) };
        // Every voice must be free after the pump, not just voice 0.
        if started && shared.mixer.active() == 0 {
            played += 1;
        }
    }
    println!("thock: played {played}/{} sounds from {shown}", 2 * n);
    drop(output);
    drop(shared);
    if played == 2 * n {
        ThockStatus::Ok as i32
    } else {
        ThockStatus::NoAudio as i32
    }
}

/// Owned Core Foundation reference; released on drop.
struct OwnedCf(CFRef);

impl OwnedCf {
    fn string(s: &CStr) -> Option<Self> {
        // SAFETY: `s` is NUL-terminated; a NULL allocator selects the default.
        let r = unsafe {
            CFStringCreateWithCString(std::ptr::null_mut(), s.as_ptr(), CF_STRING_ENCODING_UTF8)
        };
        Self::wrap(r)
    }

    fn wrap(r: CFRef) -> Option<Self> {
        (!r.is_null()).then_some(Self(r))
    }
}

impl Drop for OwnedCf {
    fn drop(&mut self) {
        // SAFETY: `self.0` is a non-NULL reference this value owns; released once.
        unsafe { CFRelease(self.0) };
    }
}

fn prefs_synchronize() {
    if let Some(app) = OwnedCf::string(PREFS) {
        // SAFETY: `app.0` is a live CFString.
        unsafe { CFPreferencesAppSynchronize(app.0) };
    }
}

fn pref_value(key: &CStr) -> Option<OwnedCf> {
    let k = OwnedCf::string(key)?;
    let app = OwnedCf::string(PREFS)?;
    // SAFETY: both arguments are live CFStrings for the call.
    OwnedCf::wrap(unsafe { CFPreferencesCopyAppValue(k.0, app.0) })
}

/// `volume` preference, defaulting to 0.4 and clamped to 0..=1.
fn pref_volume() -> f64 {
    let Some(value) = pref_value(c"volume") else {
        return DEFAULT_VOLUME;
    };
    // SAFETY: `value.0` is a live CF object; both IDs are process-wide type queries.
    let is_number = unsafe { CFGetTypeID(value.0) == CFNumberGetTypeID() };
    if !is_number {
        return DEFAULT_VOLUME;
    }
    let mut number: f64 = 0.0;
    // SAFETY: `number` is a valid f64 out-slot for a CFNumber read as Float64.
    if unsafe { CFNumberGetValue(value.0, CF_NUMBER_FLOAT64, (&raw mut number).cast()) } == 0 {
        return DEFAULT_VOLUME;
    }
    number.clamp(0.0, 1.0)
}

/// `pack` preference: the name of a pack folder, if set and it is a string.
fn pref_pack() -> Option<String> {
    let value = pref_value(c"pack")?;
    // SAFETY: `value.0` is a live CF object.
    if unsafe { CFGetTypeID(value.0) } != unsafe { CFStringGetTypeID() } {
        return None;
    }
    let mut buf = [0 as c_char; 1024];
    // SAFETY: `buf` is writable for its full length; success means it holds a NUL-terminated string.
    if unsafe {
        CFStringGetCString(
            value.0,
            buf.as_mut_ptr(),
            buf.len() as isize,
            CF_STRING_ENCODING_UTF8,
        )
    } == 0
    {
        return None;
    }
    // SAFETY: CFStringGetCString succeeded, so `buf` is NUL-terminated.
    unsafe { CStr::from_ptr(buf.as_ptr()) }
        .to_str()
        .ok()
        .map(str::to_owned)
}

fn packs_base() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/Application Support/thock/packs"))
}

fn default_dir() -> Option<PathBuf> {
    pick_pack_dir(&packs_base()?)
}

/// The preferred pack folder if it names a non-dotfile directory inside `base`; otherwise the
/// alphabetically first non-dotfile directory.
fn pick_pack_dir(base: &Path) -> Option<PathBuf> {
    let names: Vec<String> = fs::read_dir(base)
        .ok()?
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    let chosen = choose_pack(names, pref_pack().as_deref())?;
    Some(base.join(chosen))
}

/// `preferred` when it is one of `names`, else the first name in sorted order. Dotfiles and download
/// scratch folders are never packs.
fn choose_pack(mut names: Vec<String>, preferred: Option<&str>) -> Option<String> {
    names.retain(|name| !name.starts_with('.') && !packs::is_scratch(name));
    names.sort();
    match preferred {
        Some(p) if names.iter().any(|name| name == p) => Some(p.to_string()),
        _ => names.into_iter().next(),
    }
}

/// Keycode to special index, computed once at start so callbacks never allocate.
fn build_keymap() -> Vec<(i64, u8)> {
    SPECIAL_KEYS
        .iter()
        .map(|&(code, stem)| (code, keys::index_of_name(&packs::norm_name(stem))))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::choose_pack;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn default_pick_skips_download_scratch_folders() {
        let picked = choose_pack(names(&["click0-y.old", "click1-x.part", "pack"]), None);
        assert_eq!(picked.as_deref(), Some("pack"));
    }

    #[test]
    fn preferred_scratch_folder_is_not_picked() {
        let picked = choose_pack(names(&["aaa", "click1-x.part"]), Some("click1-x.part"));
        assert_eq!(picked.as_deref(), Some("aaa"));
    }

    #[test]
    fn preferred_pack_wins_when_present() {
        let picked = choose_pack(names(&["aaa", "pack"]), Some("pack"));
        assert_eq!(picked.as_deref(), Some("pack"));
    }
}
