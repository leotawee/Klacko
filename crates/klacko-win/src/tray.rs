//! Tray icon, the tray menu, the single command dispatcher, and the window procedure of the hidden
//! window. Every action goes through `command`, whichever control triggered it.

use klacko_core::packs::ONLINE;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DefWindowProcW, DestroyMenu, DestroyWindow, GetCursorPos, HMENU,
    IDYES, LoadIconW, MB_ICONINFORMATION, MB_ICONWARNING, MB_YESNO, MF_CHECKED, MF_GRAYED,
    MF_POPUP, MF_SEPARATOR, MF_STRING, MessageBoxW, PostQuitMessage, RegisterWindowMessageW,
    SW_SHOWNORMAL, SetForegroundWindow, SetTimer, TPM_RIGHTBUTTON, TrackPopupMenu, WM_COMMAND,
    WM_CREATE, WM_DESTROY, WM_LBUTTONUP, WM_RBUTTONUP, WM_TIMER,
};
use windows::core::PCWSTR;

use crate::app::{
    self, TIMER_RETRY, TIMER_UPDATES, WM_AUDIO_LOST, WM_CHECKED, WM_FETCHED, WM_PACK_DONE, WM_SHOW,
    WM_TRAY,
};
use crate::audio;
use crate::download;
use crate::packs;
use crate::registry;
use crate::settings;
use crate::update;
use crate::win::{APP, wide};

/// Command ids. Volume ids run from ID_VOLUME + 20 to ID_VOLUME + 100; packs from ID_PACK, downloads from ID_GET.
pub const ID_ENABLED: i32 = 1;
pub const ID_FOLDER: i32 = 2;
pub const ID_SETTINGS: i32 = 3;
pub const ID_ABOUT: i32 = 4;
pub const ID_QUIT: i32 = 5;
pub const ID_UPDATE: i32 = 6;
pub const ID_LOGIN: i32 = 7;
pub const ID_VOLUME: i32 = 100;
pub const ID_PACK: i32 = 300;
pub const ID_GET: i32 = 400;

/// The GitHub releases page.
const RELEASES_URL: &str = "https://github.com/leotawee/Klacko/releases/latest";

/// Adds, updates or removes the tray icon, with the tip the state calls for.
pub fn tray(message: windows::Win32::UI::Shell::NOTIFY_ICON_MESSAGE) {
    let window = app::with(|a| a.window.get());
    // SAFETY: GetModuleHandleW(NULL) names this executable and takes no pointers.
    let module = unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleW(PCWSTR::null()) }
        .map(Into::into)
        .unwrap_or_default();
    // SAFETY: the icon resource id is a constant; the loaded icon is shared and not destroyed.
    let icon =
        // SAFETY: the resource id is a constant and the shared icon is never destroyed.
        unsafe { LoadIconW(Some(module), crate::settings::int_resource(1)) }.unwrap_or_default();
    let tip = app::with(|a| {
        if a.downloading.get() {
            "Klacko: downloading sounds"
        } else if !a.enabled.get() {
            "Klacko: off"
        } else if a.pack.borrow().has_generic() {
            "Klacko: on"
        } else {
            "Klacko: no sound pack"
        }
    });
    let mut data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: icon,
        ..Default::default()
    };
    for (slot, unit) in data.szTip.iter_mut().zip(wide(tip)) {
        *slot = unit;
    }
    // SAFETY: `data` is a live local with the fields the call reads.
    unsafe {
        let _ = Shell_NotifyIconW(message, &data);
    }
}

/// Shows the tray menu at the cursor.
fn show_menu() {
    let window = app::with(|a| a.window.get());
    // SAFETY: each menu is created here and destroyed below; strings are NUL-terminated and alive for each call.
    unsafe {
        let menu = CreatePopupMenu().unwrap_or_default();
        let volumes = CreatePopupMenu().unwrap_or_default();
        let list = CreatePopupMenu().unwrap_or_default();
        let enabled = app::with(|a| a.enabled.get());
        let volume = app::with(|a| a.volume.get());
        let text = |s: &str| wide(s);
        let typing = text("Typing sound");
        let _ = AppendMenuW(
            menu,
            MF_STRING
                | if enabled {
                    MF_CHECKED
                } else {
                    Default::default()
                },
            ID_ENABLED as usize,
            PCWSTR(typing.as_ptr()),
        );
        for v in (20..=100).step_by(20) {
            let label = text(&format!("{v}%"));
            let flags = MF_STRING
                | if volume == v {
                    MF_CHECKED
                } else {
                    Default::default()
                };
            let _ = AppendMenuW(
                volumes,
                flags,
                (ID_VOLUME + v as i32) as usize,
                PCWSTR(label.as_ptr()),
            );
        }
        let vol_title = text("Volume");
        let _ = AppendMenuW(
            menu,
            MF_POPUP,
            volumes.0 as usize,
            PCWSTR(vol_title.as_ptr()),
        );
        let n = packs::list_packs();
        let names = app::with(|a| a.packnames.borrow().clone());
        for (i, folder) in names.iter().take(n).enumerate() {
            let title = text(&packs::pack_title(folder));
            let _ = AppendMenuW(
                list,
                MF_STRING,
                (ID_PACK + i as i32) as usize,
                PCWSTR(title.as_ptr()),
            );
        }
        let list_title = text("Sound pack");
        let list_flags = MF_POPUP
            | if n == 0 {
                MF_GRAYED
            } else {
                Default::default()
            };
        let _ = AppendMenuW(
            menu,
            list_flags,
            list.0 as usize,
            PCWSTR(list_title.as_ptr()),
        );
        let settings_title = text("Settings...");
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            ID_SETTINGS as usize,
            PCWSTR(settings_title.as_ptr()),
        );
        let downloading = app::with(|a| a.downloading.get());
        let get_title = text("Download a pack");
        let get_flags = MF_POPUP
            | if downloading {
                MF_GRAYED
            } else {
                Default::default()
            };
        let _ = AppendMenuW(
            menu,
            get_flags,
            online_menu().0 as usize,
            PCWSTR(get_title.as_ptr()),
        );
        let folder_title = text("Open sounds folder");
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            ID_FOLDER as usize,
            PCWSTR(folder_title.as_ptr()),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let updating = app::with(|a| a.updating.get());
        let update_title = text("Check for updates");
        let _ = AppendMenuW(
            menu,
            MF_STRING
                | if updating {
                    MF_GRAYED
                } else {
                    Default::default()
                },
            ID_UPDATE as usize,
            PCWSTR(update_title.as_ptr()),
        );
        let about_title = text("About Klacko");
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            ID_ABOUT as usize,
            PCWSTR(about_title.as_ptr()),
        );
        let quit_title = text("Quit");
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            ID_QUIT as usize,
            PCWSTR(quit_title.as_ptr()),
        );
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        // Otherwise the menu does not close on an outside click.
        let _ = SetForegroundWindow(window);
        let _ = TrackPopupMenu(menu, TPM_RIGHTBUTTON, p.x, p.y, None, window, None);
        let _ = DestroyMenu(menu);
    }
}

/// The download menu: one entry per online pack.
fn online_menu() -> HMENU {
    // SAFETY: the menu is owned by the caller, which hands it to a parent menu that destroys it.
    let list = unsafe { CreatePopupMenu() }.unwrap_or_default();
    for (i, (_, name)) in ONLINE.iter().enumerate() {
        let title = wide(name);
        // SAFETY: the title is NUL-terminated and alive for the call.
        unsafe {
            let _ = AppendMenuW(
                list,
                MF_STRING,
                (ID_GET + i as i32) as usize,
                PCWSTR(title.as_ptr()),
            );
        }
    }
    list
}

/// Runs the action of one command id, then refreshes the tray and the Settings window.
pub fn command(id: i32) {
    if id == ID_ENABLED {
        let on = !app::with(|a| a.enabled.get());
        app::with(|a| a.enabled.set(on));
        registry::reg_set_dword("enabled", on as u32);
    } else if id > ID_VOLUME && id <= ID_VOLUME + 100 {
        let volume = (id - ID_VOLUME) as u32;
        app::with(|a| a.volume.set(volume));
        audio::apply_volume();
        registry::reg_set_dword("volume", volume);
    } else if (ID_PACK..ID_PACK + 50).contains(&id) {
        let name = app::with(|a| a.packnames.borrow().get((id - ID_PACK) as usize).cloned());
        if let Some(name) = name {
            registry::reg_set_string("pack", &name);
        }
        packs::reload();
    } else if id == ID_SETTINGS {
        settings::open_settings();
        return;
    } else if (ID_GET..ID_GET + ONLINE.len() as i32).contains(&id) {
        if app::with(|a| a.downloading.get()) {
            return;
        }
        let index = (id - ID_GET) as usize;
        settings::open_settings(); // the progress and the result are shown there
        settings::say(format!("downloading {}...", ONLINE[index].1));
        download::start_download(index);
        let settings_window = app::with(|a| a.settings.get());
        if !settings_window.is_invalid() {
            // SAFETY: the Settings window is live.
            unsafe { SetTimer(Some(settings_window), app::TIMER_SPIN, 120, None) };
        }
    } else if id == ID_LOGIN {
        let on = !registry::starts_at_login();
        registry::reg_set_dword("login", on as u32);
        if on {
            // SAFETY: the Run approval key is only cleared, which Windows allows.
            registry::clear_approved();
        }
        registry::write_login(on);
    } else if id == ID_FOLDER {
        let dir = app::with(|a| a.packs_dir.borrow().clone());
        let verb = wide("open");
        let path = wide(&dir.to_string_lossy());
        // SAFETY: strings are NUL-terminated and alive for the call.
        unsafe {
            ShellExecuteW(
                None,
                PCWSTR(verb.as_ptr()),
                PCWSTR(path.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
        }
    } else if id == ID_UPDATE {
        // Install what is already known, else look.
        settings::open_settings();
        let newest = app::with(|a| a.newest.borrow().clone());
        if !newest.is_empty() {
            update::offer_update();
        } else {
            settings::say("checking for updates...".to_string());
            update::start_check(true);
        }
    } else if id == ID_ABOUT {
        let text = wide(concat!(
            "Klacko ",
            env!("CARGO_PKG_VERSION"),
            "\nmade by leotawee\n\n",
            "sounds: Monkeytype (GPL-3.0)\nnk creams recorded by Glarses\n",
            "not affiliated with Monkeytype\n\n",
            "made for fun, with no harmful intent.\nyour keys are never stored or sent.\n\n",
            "want something removed?\ncontact@meo.in.th",
        ));
        let title = wide("About Klacko");
        let window = app::with(|a| a.window.get());
        // SAFETY: the window is live; strings are NUL-terminated and alive for the call.
        unsafe {
            MessageBoxW(
                Some(window),
                PCWSTR(text.as_ptr()),
                PCWSTR(title.as_ptr()),
                MB_ICONINFORMATION,
            );
        }
    } else if id == ID_QUIT {
        let window = app::with(|a| a.window.get());
        // SAFETY: the window is live; it is destroyed here and nowhere else.
        unsafe {
            let _ = DestroyWindow(window);
        }
        return;
    }
    tray(NIM_MODIFY);
    settings::sync();
}

/// Opens the GitHub releases page in the browser.
pub fn open_release_page() {
    let verb = wide("open");
    let url = wide(RELEASES_URL);
    // SAFETY: strings are NUL-terminated and alive for the call.
    unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(url.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// Window procedure of the hidden window: tray messages, commands, timers and the worker results.
pub extern "system" fn on_message(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let taskbar = app::with(|a| a.taskbar_created.get());
    if m == WM_CREATE {
        let registered = wide("TaskbarCreated");
        // SAFETY: the name is NUL-terminated and alive for the call.
        let id = unsafe { RegisterWindowMessageW(PCWSTR(registered.as_ptr())) };
        app::with(|a| a.taskbar_created.set(id));
        return LRESULT(0);
    }
    if m == WM_TRAY && (l.0 as u32 & 0xFFFF) == WM_RBUTTONUP {
        show_menu();
    } else if m == WM_TRAY && (l.0 as u32 & 0xFFFF) == WM_LBUTTONUP {
        settings::open_settings();
    } else if m == WM_COMMAND {
        command((w.0 & 0xFFFF) as i32);
    } else if m == WM_TIMER && w.0 == TIMER_UPDATES {
        // SAFETY: the window is live; no callback, the window procedure handles WM_TIMER.
        unsafe { SetTimer(Some(h), TIMER_UPDATES, 24 * 60 * 60 * 1000, None) };
        update::start_check(false);
    } else if m == WM_CHECKED {
        on_checked(w.0 != 0, l.0 != 0);
    } else if m == WM_FETCHED {
        app::with(|a| a.updating.set(false));
        settings::sync();
        if w.0 != 0 {
            update::run_installer();
        } else {
            settings::say("could not install the update".to_string());
            let text = wide(
                "The update could not be installed.\n\nOpen the downloads page to install it yourself?",
            );
            let title = wide(APP);
            let settings_window = app::with(|a| a.settings.get());
            let owner = if settings_window.is_invalid() {
                h
            } else {
                settings_window
            };
            // SAFETY: the owner is a live window; strings are NUL-terminated and alive for the call.
            let answer = unsafe {
                MessageBoxW(
                    Some(owner),
                    PCWSTR(text.as_ptr()),
                    PCWSTR(title.as_ptr()),
                    MB_YESNO | MB_ICONWARNING,
                )
            };
            if answer == IDYES {
                open_release_page();
            }
        }
    } else if m == WM_PACK_DONE {
        on_pack_done(w.0, l.0 as usize);
    } else if m == WM_AUDIO_LOST {
        audio::audio_close();
        settings::sync();
    } else if m == WM_SHOW {
        settings::open_settings();
    } else if m == WM_TIMER && w.0 == TIMER_RETRY {
        retry();
    } else if m == WM_DESTROY {
        tray(NIM_DELETE);
        let settings_window = app::with(|a| a.settings.get());
        if !settings_window.is_invalid() {
            // SAFETY: the Settings window is live.
            unsafe {
                let _ = DestroyWindow(settings_window);
            }
        }
        // SAFETY: posting the quit message to the current thread has no pointers.
        unsafe { PostQuitMessage(0) };
    } else if taskbar != 0 && m == taskbar {
        tray(NIM_ADD); // Explorer restarted
    } else {
        // SAFETY: default processing for everything else.
        return unsafe { DefWindowProcW(h, m, w, l) };
    }
    LRESULT(0)
}

/// WM_CHECKED: an update check finished. `answered` says GitHub replied; `asked` says the user wants
/// the answer either way.
fn on_checked(answered: bool, asked: bool) {
    app::with(|a| a.updating.set(false));
    let found = update::take_found();
    app::with(|a| *a.newest.borrow_mut() = found.clone());
    if !found.is_empty() {
        settings::say(format!("version {found} is available"));
    } else if asked {
        settings::say(
            if answered {
                "you have the latest version"
            } else {
                "could not check for updates"
            }
            .to_string(),
        );
    }
    settings::sync();
    let announce = app::with(|a| {
        let mut announced = a.announced.borrow_mut();
        if !found.is_empty() && (asked || *announced != found) {
            *announced = found.clone();
            true
        } else {
            false
        }
    });
    if announce {
        update::offer_update();
    }
}

/// WM_PACK_DONE: a download finished. `count` sounds arrived (0 on failure) for online pack `index`.
fn on_pack_done(count: usize, index: usize) {
    app::with(|a| a.downloading.set(false));
    if count > 0 {
        registry::reg_set_string("pack", &crate::packs::pack_folder(index));
    }
    let name = ONLINE[index].1;
    if count > 0 && packs::reload() {
        settings::say(format!("got {count}: {name}"));
    } else {
        settings::say(if count > 0 {
            format!("cannot play {name}")
        } else {
            format!("could not download {name}")
        });
    }
    tray(NIM_MODIFY);
    settings::sync();
    settings::fill_packs();
}

/// WM_TIMER on the hidden window, every 3 s: an audio device that appeared, or a pack that was copied
/// into the folder, is picked up without a restart.
fn retry() {
    let (enabled, has_generic, audio_on, downloading, device) = app::with(|a| {
        (
            a.enabled.get(),
            a.pack.borrow().has_generic(),
            a.audio.borrow().is_some(),
            a.downloading.get(),
            a.device.borrow().clone(),
        )
    });
    let now = if enabled && has_generic {
        audio::default_device()
    } else {
        String::new()
    };
    if has_generic && audio_on && !now.is_empty() && now != device {
        audio::audio_close(); // switched outputs
    }
    let audio_on = app::with(|a| a.audio.borrow().is_some());
    if enabled && !downloading && has_generic && !audio_on {
        // The sounds are loaded already.
        if audio::audio_open() {
            settings::sync();
        } else {
            audio::audio_close();
        }
    } else if enabled && !downloading && !has_generic && packs::list_packs() > 0 {
        if packs::reload() {
            tray(NIM_MODIFY);
            settings::fill_packs();
        }
        settings::sync();
    }
}
