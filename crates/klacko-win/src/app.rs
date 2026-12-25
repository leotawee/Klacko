//! Process state shared by the window thread, the keyboard hook and the settings window. All of it
//! lives on the window thread (the hook is installed there too), so one thread-local holds it.
//! Worker threads never touch it: they post messages carrying their results.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;

use klacko_core::packs::Pack;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{HBRUSH, HFONT};
use windows::Win32::UI::WindowsAndMessaging::HHOOK;

use crate::audio::Audio;

/// Window messages, numbered as offsets from WM_APP.
pub const WM_TRAY: u32 = 0x8000 + 1; // WM_APP + 1
pub const WM_PACK_DONE: u32 = 0x8000 + 2;
pub const WM_CHECKED: u32 = 0x8000 + 3;
pub const WM_FETCHED: u32 = 0x8000 + 4;
pub const WM_SHOW: u32 = 0x8000 + 5;
pub const WM_AUDIO_LOST: u32 = 0x8000 + 6;

/// Timers of the hidden window and of the Settings window.
pub const TIMER_UPDATES: usize = 1;
pub const TIMER_LOGO: usize = 2;
pub const TIMER_SPIN: usize = 3;
pub const TIMER_RETRY: usize = 4;

pub struct App {
    pub window: Cell<HWND>,
    pub settings: Cell<HWND>,
    pub hook: Cell<HHOOK>,
    pub packs_dir: RefCell<PathBuf>,
    pub packnames: RefCell<Vec<String>>,
    pub taskbar_created: Cell<u32>,
    pub pack: RefCell<Pack>,
    pub audio: RefCell<Option<Audio>>,
    /// The output the engine was opened on (empty when unknown).
    pub device: RefCell<String>,
    pub volume: Cell<u32>,
    pub enabled: Cell<bool>,
    /// Which virtual keys are held, so auto-repeat stays silent.
    pub down: [Cell<bool>; 256],
    pub downloading: Cell<bool>,
    pub updating: Cell<bool>,
    /// A released version above this one, or empty.
    pub newest: RefCell<String>,
    /// Version last announced in a notice, so the same one is not announced twice.
    pub announced: RefCell<String>,
    /// The row under the mouse on the Settings window, or -1.
    pub hover: Cell<i32>,
    /// The last thing worth saying: a download or an update check.
    pub notice: RefCell<String>,
    pub logo_tick: Cell<u32>,
    pub spin: Cell<u32>,
    pub asking: Cell<bool>,
    pub mono: Cell<HFONT>,
    pub mono_bold: Cell<HFONT>,
    pub bg_brush: Cell<HBRUSH>,
}

thread_local! {
    static APP: App = App {
        window: Cell::new(HWND::default()),
        settings: Cell::new(HWND::default()),
        hook: Cell::new(HHOOK::default()),
        packs_dir: RefCell::new(PathBuf::new()),
        packnames: RefCell::new(Vec::new()),
        pack: RefCell::new(Pack::default()),
        audio: RefCell::new(None),
        device: RefCell::new(String::new()),
        taskbar_created: Cell::new(0),
        volume: Cell::new(40),
        enabled: Cell::new(true),
        down: std::array::from_fn(|_| Cell::new(false)),
        downloading: Cell::new(false),
        updating: Cell::new(false),
        newest: RefCell::new(String::new()),
        announced: RefCell::new(String::new()),
        hover: Cell::new(-1),
        notice: RefCell::new(String::new()),
        logo_tick: Cell::new(0),
        spin: Cell::new(0),
        asking: Cell::new(false),
        mono: Cell::new(HFONT::default()),
        mono_bold: Cell::new(HFONT::default()),
        bg_brush: Cell::new(HBRUSH::default()),
    };
}

/// Runs `f` with the process state. Callers must not hold a borrow across a nested call.
pub fn with<R>(f: impl FnOnce(&App) -> R) -> R {
    APP.with(f)
}
