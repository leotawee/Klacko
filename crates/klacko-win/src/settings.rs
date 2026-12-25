//! The Settings window. Same look as the macOS app: black, white, one grey, monospace, square
//! outlines, no title bar. Rows are painted here and found again by their y position. The trackbar and
//! the pack list are real controls, so dragging, the keyboard and the dropdown keep working; they are
//! restyled to match. Shown on start and by a left-click on the tray icon. Closing only hides it.
//! Every action goes through tray::command().

use std::ffi::c_void;

use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, ClientToScreen,
    CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreateSolidBrush, DEFAULT_CHARSET,
    DeleteDC, DeleteObject, EndPaint, FF_MODERN, FIXED_PITCH, FW_BOLD, FW_REGULAR, FillRect,
    FrameRect, GetTextExtentPoint32W, GetTextMetricsW, HDC, InvalidateRect, OUT_DEFAULT_PRECIS,
    PAINTSTRUCT, SRCCOPY, SelectObject, SetBkColor, SetBkMode, SetTextColor, TEXTMETRICW,
    TRANSPARENT, TextOutW,
};
use windows::Win32::UI::Controls::{
    ICC_BAR_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, SetWindowTheme, TB_ENDTRACK,
    TBM_SETPOS, TBM_SETRANGE, TBM_SETTICFREQ, TBS_HORZ, TBS_NOTICKS, TRACKBAR_CLASSW,
    WM_MOUSELEAVE,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, ReleaseCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CB_ADDSTRING, CB_GETCURSEL, CB_RESETCONTENT, CB_SETCURSEL, CBN_DROPDOWN,
    CBN_SELCHANGE, CBS_DROPDOWNLIST, CS_DBLCLKS, CW_USEDEFAULT, CreatePopupMenu, CreateWindowExW,
    DefWindowProcW, DestroyMenu, GetClientRect, GetDlgCtrlID, GetDlgItem, HMENU, HTCAPTION,
    IDC_ARROW, IDC_HAND, KillTimer, LoadCursorW, LoadIconW, MF_STRING, RegisterClassW, SW_HIDE,
    SW_SHOW, SendMessageW, SetCursor, SetForegroundWindow, SetTimer, ShowWindow, TPM_RETURNCMD,
    TrackPopupMenu, WM_COMMAND, WM_CTLCOLORBTN, WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX,
    WM_CTLCOLORSTATIC, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_NCLBUTTONDOWN, WM_TIMER, WS_CHILD,
    WS_CLIPCHILDREN, WS_EX_LEFT, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
    WS_VSCROLL,
};
use windows::core::PCWSTR;

/// Win32 values the bindings do not export under these names: the trackbar's TBM_GETPOS is WM_USER + 0.
const TBM_GETPOS: u32 = 0x0400;
/// MAKEINTRESOURCE(1): the icon resource id, as an atom-style pointer.
pub fn int_resource(id: u16) -> PCWSTR {
    PCWSTR(id as usize as *const u16)
}
/// MAKELONG(lo, hi) for a 16-bit low and high word.
fn make_long(lo: u16, hi: u16) -> isize {
    (lo as u32 | ((hi as u32) << 16)) as isize
}

use crate::app::{self, TIMER_LOGO, TIMER_SPIN};
use crate::audio;
use crate::packs;
use crate::registry;
use crate::tray::{
    self, ID_ABOUT, ID_ENABLED, ID_FOLDER, ID_GET, ID_LOGIN, ID_PACK, ID_QUIT, ID_UPDATE,
};

use crate::win::{APP, wide};
use klacko_core::packs::ONLINE;

/// Control ids on the Settings window.
pub const G_VOLUME: i32 = 3;
pub const G_PACK: i32 = 4;

const FG: COLORREF = COLORREF(0x00FF_FFFF); // RGB(255,255,255)
const DIM: COLORREF = COLORREF(0x008C_8C8C); // RGB(140,140,140)
const LINE: COLORREF = COLORREF(0x0040_4040); // RGB(64,64,64)
const EDGE: COLORREF = COLORREF(0x0066_6666); // RGB(102,102,102): control outlines, 3:1 against black
const BG: COLORREF = COLORREF(0x0000_0000);
const WIN_W: i32 = 420;
const PAD: i32 = 20;
const ROW_H: i32 = 24;
const STEP: i32 = 36;
const TOP: i32 = 116; // first row, under the header

/// Rows of the window, in paint order. R_COUNT is the last drawn row; the close and about boxes sit
/// after it.
pub const R_STATUS: i32 = 0;
pub const R_ENABLED: i32 = 1;
pub const R_VOLUME: i32 = 2;
pub const R_PACK: i32 = 3;
pub const R_DOWNLOAD: i32 = 4;
pub const R_NOTICE: i32 = 5;
pub const R_LOGIN: i32 = 6;
pub const R_UPDATE: i32 = 7;
pub const R_OPEN_FOLDER: i32 = 8;
pub const R_QUIT: i32 = 9;
pub const R_COUNT: i32 = 10;
pub const R_CLOSE: i32 = 11;
pub const R_ABOUT: i32 = 12;

fn row_y(row: i32) -> i32 {
    TOP + row * STEP
}

fn close_rect() -> RECT {
    RECT {
        left: WIN_W - PAD - ROW_H,
        top: PAD,
        right: WIN_W - PAD,
        bottom: PAD + ROW_H,
    }
}

/// The about box sits left of the close box, as on macOS.
fn about_rect() -> RECT {
    RECT {
        left: WIN_W - PAD - ROW_H - 32,
        top: PAD,
        right: WIN_W - PAD - 32,
        bottom: PAD + ROW_H,
    }
}

fn row_rect(row: i32) -> RECT {
    RECT {
        left: PAD,
        top: row_y(row),
        right: WIN_W - PAD,
        bottom: row_y(row) + ROW_H,
    }
}

fn logo_rect() -> RECT {
    RECT {
        left: PAD,
        top: PAD,
        right: PAD + 140,
        bottom: PAD + 80,
    }
}

fn contains(r: &RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

/// What the mouse is over: a row, the close or about box, or -1.
fn hit(x: i32, y: i32) -> i32 {
    if contains(&close_rect(), x, y) {
        return R_CLOSE;
    }
    if contains(&about_rect(), x, y) {
        return R_ABOUT;
    }
    if !(PAD..WIN_W - PAD).contains(&x) {
        return -1;
    }
    for row in 0..R_COUNT {
        if y >= row_y(row) - 4 && y < row_y(row) + ROW_H + 4 {
            return row;
        }
    }
    -1
}

/// Rows that do something when clicked; the download row not while a download runs.
fn clickable(target: i32) -> bool {
    let downloading = app::with(|a| a.downloading.get());
    let updating = app::with(|a| a.updating.get());
    matches!(
        target,
        R_CLOSE | R_ABOUT | R_ENABLED | R_OPEN_FOLDER | R_QUIT | R_LOGIN
    ) || (target == R_DOWNLOAD && !downloading)
        || (target == R_UPDATE && !updating)
}

fn status_text() -> &'static str {
    app::with(|a| {
        if !a.enabled.get() {
            "off"
        } else if a.downloading.get() {
            "downloading sounds..."
        } else if !a.pack.borrow().has_generic() {
            "no sound pack - download one below"
        } else if a.audio.borrow().is_none() {
            "no audio output available"
        } else {
            "running"
        }
    })
}

/// The last thing worth saying, shown on the notice row.
pub fn say(text: String) {
    app::with(|a| *a.notice.borrow_mut() = text);
    let settings = app::with(|a| a.settings.get());
    if !settings.is_invalid() {
        // SAFETY: the Settings window is alive while its handle is stored here.
        unsafe {
            let _ = InvalidateRect(Some(settings), None, false);
        }
    }
}

/// Moves the trackbar to the current volume and repaints.
pub fn sync() {
    let settings = app::with(|a| a.settings.get());
    if settings.is_invalid() {
        return;
    }
    let slider = dlg(settings, G_VOLUME);
    let volume = app::with(|a| a.volume.get());
    // SAFETY: the slider is a child of the live Settings window.
    unsafe {
        SendMessageW(
            slider,
            TBM_SETPOS,
            Some(WPARAM(1)),
            Some(LPARAM(volume as isize)),
        );
        let _ = InvalidateRect(Some(settings), None, false);
    }
}

fn dlg(parent: HWND, id: i32) -> HWND {
    // SAFETY: the parent is a live window that owns the child with this id.
    unsafe { GetDlgItem(Some(parent), id) }.unwrap_or_default()
}

/// Refills the pack list only when packs on disk may have changed (window opened, dropdown opened,
/// download finished): rebuilding it on every notification would reselect the saved pack while the
/// user is still choosing.
pub fn fill_packs() {
    let settings = app::with(|a| a.settings.get());
    if settings.is_invalid() {
        return;
    }
    let list = dlg(settings, G_PACK);
    // SAFETY: the combo box is a child of the live Settings window; the title strings are alive for each call.
    unsafe { SendMessageW(list, CB_RESETCONTENT, None, None) };
    let wanted = registry::reg_string("pack", 64);
    let n = packs::list_packs();
    let names = app::with(|a| a.packnames.borrow().clone());
    let mut selected: isize = -1;
    for (i, folder) in names.iter().take(n).enumerate() {
        let title = wide(&packs::pack_title(folder));
        // SAFETY: `title` is NUL-terminated and alive for the call.
        unsafe {
            SendMessageW(
                list,
                CB_ADDSTRING,
                None,
                Some(LPARAM(title.as_ptr() as isize)),
            )
        };
        if *folder == wanted {
            selected = i as isize;
        }
    }
    // SAFETY: the combo box is live; CB_SETCURSEL takes the index as WPARAM.
    unsafe {
        SendMessageW(list, CB_SETCURSEL, Some(WPARAM(selected as usize)), None);
        let _ = EnableWindow(list, n > 0);
        let _ = InvalidateRect(Some(settings), None, false);
    }
}

/// Shows the Settings window and brings it to the front.
pub fn open_settings() {
    let settings = app::with(|a| a.settings.get());
    if settings.is_invalid() {
        return;
    }
    fill_packs();
    sync();
    // SAFETY: the window is live.
    unsafe {
        let _ = ShowWindow(settings, SW_SHOW);
        let _ = SetForegroundWindow(settings);
    }
}

// ---- painting ------------------------------------------------------------------

/// Text with an explicit length: TextOutW with -1 drew nothing on the old toolchain.
fn draw_text(dc: HDC, x: i32, y: i32, text: &str, color: COLORREF) {
    let units = wide(text);
    let len = units.len() - 1;
    // SAFETY: `dc` is a live device context for the paint; the text buffer is alive for the call.
    unsafe {
        SetTextColor(dc, color);
        let _ = TextOutW(dc, x, y, &units[..len]);
    }
}

fn text_size(dc: HDC, text: &str) -> (i32, i32) {
    let units = wide(text);
    let mut size = windows::Win32::Foundation::SIZE::default();
    // SAFETY: `dc` is live; the buffer is alive for the call.
    unsafe {
        let _ = GetTextExtentPoint32W(dc, &units[..units.len() - 1], &mut size);
    }
    (size.cx, size.cy)
}

fn fill(dc: HDC, r: &RECT, color: COLORREF) {
    // SAFETY: the brush is created and deleted within this call; `dc` and the rectangle are live.
    unsafe {
        let brush = CreateSolidBrush(color);
        FillRect(dc, r, brush);
        let _ = DeleteObject(brush.into());
    }
}

fn draw_outline(dc: HDC, r: &RECT, color: COLORREF) {
    // SAFETY: the brush is created and deleted within this call; `dc` and the rectangle are live.
    unsafe {
        let brush = CreateSolidBrush(color);
        FrameRect(dc, r, brush);
        let _ = DeleteObject(brush.into());
    }
}

/// A square outline with the title inside; white and inverted while the mouse is over it.
fn draw_button(dc: HDC, row: i32, title: &str, enabled_row: bool) {
    let r = row_rect(row);
    let lit = enabled_row && app::with(|a| a.hover.get()) == row;
    if lit {
        fill(dc, &r, FG);
    }
    draw_outline(dc, &r, if lit { FG } else { EDGE });
    let (_, cy) = text_size(dc, title);
    draw_text(
        dc,
        r.left + 12,
        r.top + (ROW_H - cy) / 2,
        title,
        if !enabled_row {
            DIM
        } else if lit {
            BG
        } else {
            FG
        },
    );
}

fn draw_row(dc: HDC, row: i32) {
    let r = row_rect(row);
    match row {
        R_STATUS => {
            let enabled = app::with(|a| a.enabled.get());
            let downloading = app::with(|a| a.downloading.get());
            let ready = app::with(|a| a.pack.borrow().has_generic() && a.audio.borrow().is_some());
            // [x] running, [ ] off, [!] no sound pack, [.] downloading
            let mark = if !enabled {
                "[ ]"
            } else if downloading {
                "[.]"
            } else if !ready {
                "[!]"
            } else {
                "[x]"
            };
            draw_text(dc, r.left, r.top, mark, FG);
            draw_text(dc, r.left + 48, r.top, status_text(), FG);
        }
        R_ENABLED => {
            let enabled = app::with(|a| a.enabled.get());
            draw_text(
                dc,
                r.left,
                r.top,
                if enabled {
                    "[x] play sound when i type"
                } else {
                    "[ ] play sound when i type"
                },
                FG,
            );
        }
        R_VOLUME => {
            draw_text(dc, r.left, r.top, "volume", DIM);
            let volume = app::with(|a| a.volume.get());
            let percent = format!("{volume}%");
            let boxr = RECT {
                left: r.right - 48,
                top: r.top,
                right: r.right,
                bottom: r.top + ROW_H,
            };
            draw_outline(dc, &boxr, EDGE);
            let (cx, _) = text_size(dc, &percent);
            draw_text(dc, boxr.right - 12 - cx, r.top, &percent, FG);
        }
        R_PACK => draw_text(dc, r.left, r.top, "sound pack", DIM),
        R_DOWNLOAD => {
            let downloading = app::with(|a| a.downloading.get());
            draw_button(
                dc,
                row,
                if downloading {
                    "downloading..."
                } else {
                    "download a monkeytype pack"
                },
                !downloading,
            );
        }
        R_OPEN_FOLDER => draw_button(dc, row, "show sounds folder", true),
        R_NOTICE => {
            let downloading = app::with(|a| a.downloading.get());
            let notice = app::with(|a| a.notice.borrow().clone());
            if downloading {
                let spin = app::with(|a| {
                    let n = a.spin.get();
                    a.spin.set(n.wrapping_add(1));
                    n
                });
                let glyph = ['|', '/', '-', '\\'][(spin % 4) as usize];
                draw_text(dc, r.left, r.top, &format!("{glyph} {notice}"), DIM);
            } else {
                draw_text(dc, r.left, r.top, &notice, DIM);
            }
        }
        R_LOGIN => draw_text(
            dc,
            r.left,
            r.top,
            if registry::starts_at_login() {
                "[x] start Klacko at login"
            } else {
                "[ ] start Klacko at login"
            },
            FG,
        ),
        R_UPDATE => {
            let newest = app::with(|a| a.newest.borrow().clone());
            let updating = app::with(|a| a.updating.get());
            let title = if !newest.is_empty() {
                if updating {
                    format!("downloading {newest}...")
                } else {
                    format!("update to {newest}")
                }
            } else if updating {
                "checking for updates...".to_string()
            } else {
                format!("check for updates - version {}", env!("CARGO_PKG_VERSION"))
            };
            draw_button(dc, row, &title, !updating);
        }
        R_QUIT => draw_button(dc, row, "quit Klacko", true),
        _ => {}
    }
}

/// The logo of the macOS app: a keyboard in box-drawing characters, one key down, a cursor.
fn draw_logo(dc: HDC) {
    const ORDER: [usize; 8] = [2, 0, 4, 1, 5, 3, 2, 1];
    let tick = app::with(|a| a.logo_tick.get());
    let pressed = ORDER[(tick % 8) as usize];
    let key = |i: usize| {
        if i == pressed {
            "\u{2588}\u{2588}"
        } else {
            "  "
        }
    };
    let lines = [
        "┌──┬──┬──┬──┬──┐".to_string(),
        format!("│{}│{}│{}│{}│{}│", key(0), key(1), key(2), key(3), key(4)),
        "├──┼──┼──┴──┴──┤".to_string(),
        format!(
            "│{}│      {}    │",
            key(5),
            if tick % 2 == 1 { ' ' } else { '\u{258c}' }
        ),
        "└──┴───────────┘".to_string(),
    ];
    // SAFETY: `dc` is live and the font is selected in it by the caller.
    let mut metrics = TEXTMETRICW::default();
    // SAFETY: the control is a live child of the Settings window; the message carries no pointers.
    unsafe {
        let _ = GetTextMetricsW(dc, &mut metrics);
    }
    for (i, line) in lines.iter().enumerate() {
        draw_text(dc, PAD, PAD + i as i32 * metrics.tmHeight, line, FG);
    }
}

fn paint(dc: HDC, client: RECT) {
    let bg = app::with(|a| a.bg_brush.get());
    // SAFETY: `dc` is live; the brush is the window's background brush.
    unsafe {
        FillRect(dc, &client, bg);
        SetBkMode(dc, TRANSPARENT);
    }
    let mono = app::with(|a| a.mono.get());
    let mono_bold = app::with(|a| a.mono_bold.get());
    // SAFETY: the fonts are live for the window's lifetime; selecting them into `dc` is paint-scoped.
    unsafe { SelectObject(dc, mono.into()) };
    draw_logo(dc);
    // SAFETY: the font outlives the window and is selected only into this paint's device context.
    unsafe { SelectObject(dc, mono_bold.into()) };
    draw_text(dc, PAD + 148, PAD + 22, "Klacko", FG);
    // SAFETY: the font outlives the window and is selected only into this paint's device context.
    unsafe { SelectObject(dc, mono.into()) };
    draw_text(dc, PAD + 148, PAD + 48, "typing sound", DIM);
    draw_text(dc, PAD + 148, PAD + 64, "monkeytype style", DIM);

    let close = close_rect();
    let close_lit = app::with(|a| a.hover.get()) == R_CLOSE;
    if close_lit {
        fill(dc, &close, FG);
    }
    draw_outline(dc, &close, if close_lit { FG } else { EDGE });
    draw_text(
        dc,
        close.left + 9,
        close.top + 5,
        "x",
        if close_lit { BG } else { FG },
    );

    let about = about_rect();
    let about_lit = app::with(|a| a.hover.get()) == R_ABOUT;
    if about_lit {
        fill(dc, &about, FG);
    }
    draw_outline(dc, &about, if about_lit { FG } else { EDGE });
    draw_text(
        dc,
        about.left + 13,
        about.top + 5,
        "i",
        if about_lit { BG } else { FG },
    );

    // one rule under the header
    draw_outline(
        dc,
        &RECT {
            left: PAD,
            top: TOP - 12,
            right: WIN_W - PAD,
            bottom: TOP - 11,
        },
        LINE,
    );
    for row in 0..R_COUNT {
        draw_row(dc, row);
    }
}

fn on_paint(h: HWND) {
    let mut ps = PAINTSTRUCT::default();
    // SAFETY: `h` is the window receiving WM_PAINT; the paint structure is a live local.
    let screen = unsafe { BeginPaint(h, &mut ps) };
    let mut client = RECT::default();
    // SAFETY: `client` is a live local.
    unsafe {
        let _ = GetClientRect(h, &mut client);
    }
    let (w, height) = (client.right, client.bottom);
    // SAFETY: the bitmap and memory DC are created here, selected for the paint and deleted after it.
    unsafe {
        let dc = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, w, height);
        let old = SelectObject(dc, bitmap.into());
        let mono = app::with(|a| a.mono.get());
        let font = SelectObject(dc, mono.into());
        paint(dc, client);
        let _ = BitBlt(screen, 0, 0, w, height, Some(dc), 0, 0, SRCCOPY);
        SelectObject(dc, font);
        SelectObject(dc, old);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(dc);
        let _ = EndPaint(h, &ps);
    }
}

// ---- input ---------------------------------------------------------------------

/// Stores the trackbar's position as the volume and saves it.
fn save_volume(slider: HWND) {
    // SAFETY: `slider` is the trackbar child of the live Settings window.
    let pos = unsafe { SendMessageW(slider, TBM_GETPOS, None, None) }.0 as u32;
    app::with(|a| a.volume.set(pos));
    audio::apply_volume();
    registry::reg_set_dword("volume", pos);
    let settings = app::with(|a| a.settings.get());
    // SAFETY: the Settings window is live.
    unsafe {
        let _ = InvalidateRect(Some(settings), None, false);
    }
}

fn on_settings_command(control: HWND, notification: u32) {
    // SAFETY: `control` is a child window of the Settings window.
    let id = unsafe { GetDlgCtrlID(control) };
    if id == G_PACK && notification == CBN_DROPDOWN {
        fill_packs(); // a pack may have been added to the folder while the window was open
    } else if id == G_PACK && notification == CBN_SELCHANGE {
        // SAFETY: the combo box is live.
        let index = unsafe { SendMessageW(control, CB_GETCURSEL, None, None) }.0;
        if index >= 0 && (index as usize) < packs::list_packs() {
            tray::command(ID_PACK + index as i32);
        }
    } else {
        return;
    }
    tray::tray(windows::Win32::UI::Shell::NIM_MODIFY);
    sync();
}

fn online_menu() -> HMENU {
    // SAFETY: a new popup menu is owned by the caller, which destroys it.
    let list = unsafe { CreatePopupMenu() }.unwrap_or_default();
    for (i, (_, name)) in ONLINE.iter().enumerate() {
        let title = wide(name);
        // SAFETY: `title` is NUL-terminated and alive for the call.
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

/// The download row drops the list under itself, like the pull-down on macOS. A menu rather than a
/// second combo box: there, moving with the arrow keys already chooses, and would start downloads.
fn show_packs() {
    let list = online_menu();
    let settings = app::with(|a| a.settings.get());
    let mut p = POINT {
        x: PAD,
        y: row_y(R_DOWNLOAD) + ROW_H,
    };
    // SAFETY: the window is live; `p` is a live local the call converts in place.
    unsafe {
        let _ = ClientToScreen(settings, &mut p);
    }
    // SAFETY: the menu and window are live; TPM_RETURNCMD makes the call return the chosen id.
    let id = unsafe { TrackPopupMenu(list, TPM_RETURNCMD, p.x, p.y, None, settings, None) }.0;
    // SAFETY: the menu was created above and is not used afterwards.
    unsafe {
        let _ = DestroyMenu(list);
    }
    if id != 0 {
        tray::command(id);
    }
}

fn click(x: i32, y: i32) {
    let row = hit(x, y);
    if !clickable(row) {
        return;
    }
    match row {
        R_CLOSE => {
            let settings = app::with(|a| a.settings.get());
            // SAFETY: the window is live.
            unsafe {
                let _ = ShowWindow(settings, SW_HIDE);
            }
            return;
        }
        R_ABOUT => {
            tray::command(ID_ABOUT);
            return;
        }
        R_ENABLED => tray::command(ID_ENABLED),
        R_DOWNLOAD => {
            if !app::with(|a| a.downloading.get()) {
                show_packs();
            }
        }
        R_OPEN_FOLDER => tray::command(ID_FOLDER),
        R_UPDATE => tray::command(ID_UPDATE),
        R_LOGIN => tray::command(ID_LOGIN),
        R_QUIT => tray::command(ID_QUIT),
        _ => {}
    }
    tray::tray(windows::Win32::UI::Shell::NIM_MODIFY);
    sync();
}

/// Black background and white text for the two real controls and for every child of the pack list.
fn control_colors(dc: HDC) -> LRESULT {
    let bg = app::with(|a| a.bg_brush.get());
    // SAFETY: `dc` is the device context Windows passes to the control-colour message.
    unsafe {
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, FG);
        SetBkColor(dc, BG);
    }
    LRESULT(bg.0 as isize)
}

/// Window procedure of the Settings window.
pub extern "system" fn on_settings(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    const WM_CLOSE: u32 = 0x0010;
    const WM_SHOWWINDOW: u32 = 0x0018;
    const WM_ERASEBKGND: u32 = 0x0014;
    const WM_PAINT: u32 = 0x000F;
    const WM_HSCROLL: u32 = 0x0114;
    let (x, y) = (
        (l.0 & 0xFFFF) as i16 as i32,
        ((l.0 >> 16) & 0xFFFF) as i16 as i32,
    );
    match m {
        WM_CLOSE => {
            // SAFETY: the window is live.
            unsafe {
                let _ = ShowWindow(h, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_SHOWWINDOW => {
            // SAFETY: the window is live; no callback, the window procedure handles WM_TIMER.
            unsafe {
                if w.0 != 0 {
                    SetTimer(Some(h), TIMER_LOGO, 140, None);
                } else {
                    let _ = KillTimer(Some(h), TIMER_LOGO);
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            match w.0 {
                TIMER_LOGO => {
                    app::with(|a| a.logo_tick.set(a.logo_tick.get().wrapping_add(1)));
                    let logo = logo_rect();
                    // SAFETY: the window is live.
                    unsafe {
                        let _ = InvalidateRect(Some(h), Some(&logo), false);
                    }
                }
                TIMER_SPIN => {
                    let row = row_rect(R_NOTICE);
                    // SAFETY: the window is live.
                    unsafe {
                        let _ = InvalidateRect(Some(h), Some(&row), false);
                    }
                    if !app::with(|a| a.downloading.get()) {
                        // SAFETY: the window is live.
                        unsafe {
                            let _ = KillTimer(Some(h), TIMER_SPIN);
                        }
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1), // the whole window is painted in one go, no flicker
        WM_PAINT => {
            on_paint(h);
            LRESULT(0)
        }
        WM_HSCROLL if l.0 != 0 => {
            // The trackbar reports here, not through WM_COMMAND.
            let slider = HWND(l.0 as *mut c_void);
            if (w.0 & 0xFFFF) as u32 == TB_ENDTRACK {
                save_volume(slider);
            } else {
                // SAFETY: the slider is the trackbar child of this window.
                let pos = unsafe { SendMessageW(slider, TBM_GETPOS, None, None) }.0 as u32;
                app::with(|a| a.volume.set(pos));
                audio::apply_volume();
                // SAFETY: the window is live.
                unsafe {
                    let _ = InvalidateRect(Some(h), None, false);
                }
            }
            LRESULT(0)
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORBTN => {
            control_colors(HDC(w.0 as *mut c_void))
        }
        WM_COMMAND if l.0 != 0 => {
            // l is 0 for menu commands; this window has no menu.
            on_settings_command(HWND(l.0 as *mut c_void), ((w.0 >> 16) & 0xFFFF) as u32);
            // SAFETY: default processing for a message this window does not otherwise handle.
            unsafe { DefWindowProcW(h, m, w, l) }
        }
        WM_MOUSEMOVE => {
            let target = hit(x, y);
            // SAFETY: the cursor is a system resource; no pointers are passed except the constant ids.
            unsafe {
                SetCursor(
                    LoadCursorW(
                        None,
                        if clickable(target) {
                            IDC_HAND
                        } else {
                            IDC_ARROW
                        },
                    )
                    .ok(),
                )
            };
            if target != app::with(|a| a.hover.get()) {
                app::with(|a| a.hover.set(target));
                // SAFETY: the window is live; the tracking struct is a live local.
                unsafe {
                    let _ = InvalidateRect(Some(h), None, false);
                    let mut leave = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: h,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut leave);
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            app::with(|a| a.hover.set(-1));
            // SAFETY: the window is live.
            unsafe {
                let _ = InvalidateRect(Some(h), None, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            // SAFETY: the window is live.
            unsafe {
                SetFocus(Some(h)).ok();
            }
            if clickable(hit(x, y)) {
                click(x, y);
            } else {
                // The window has no title bar: a press on empty space moves it, as on macOS.
                // SAFETY: the window is live; the caption hit-test code is a constant.
                unsafe {
                    let _ = ReleaseCapture();
                    SendMessageW(h, WM_NCLBUTTONDOWN, Some(WPARAM(HTCAPTION as usize)), None);
                }
            }
            LRESULT(0)
        }
        // SAFETY: default processing for everything else.
        _ => unsafe { DefWindowProcW(h, m, w, l) },
    }
}

// ---- creation ------------------------------------------------------------------

/// Creates a child control with the monospace font and no Windows visual style.
fn add_control(
    parent: HWND,
    class: PCWSTR,
    style: u32,
    pos: (i32, i32, i32, i32),
    id: i32,
    text: &str,
) -> HWND {
    let (x, y, w, h) = pos;
    let text = wide(text);
    // SAFETY: the parent is live; the class and text are NUL-terminated and alive for the call.
    let instance =
        // SAFETY: GetModuleHandleW(NULL) names this executable and takes no pointers.
        unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleW(PCWSTR::null()) }
            .map(HINSTANCE::from)
            .unwrap_or_default();
    // SAFETY: as above; the menu slot carries the control id.
    let control = unsafe {
        CreateWindowExW(
            WS_EX_LEFT,
            class,
            PCWSTR(text.as_ptr()),
            WS_CHILD | WS_VISIBLE | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(style),
            x,
            y,
            w,
            h,
            Some(parent),
            Some(windows::Win32::UI::WindowsAndMessaging::HMENU(
                id as usize as *mut c_void,
            )),
            Some(instance),
            None,
        )
    }
    .unwrap_or_default();
    let mono = app::with(|a| a.mono.get());
    // SAFETY: the control was just created and is live.
    unsafe {
        SendMessageW(
            control,
            windows::Win32::UI::WindowsAndMessaging::WM_SETFONT,
            Some(WPARAM(mono.0 as usize)),
            Some(LPARAM(1)),
        );
        let _ = SetWindowTheme(control, PCWSTR::null(), PCWSTR::null());
    }
    control
}

/// Creates the Settings window, its fonts and its two real controls. Left hidden until shown.
pub fn create_settings(instance: HINSTANCE) {
    // SAFETY: the common-controls init struct is a live local.
    unsafe {
        let controls = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES,
        };
        let _ = InitCommonControlsEx(&controls);
    }
    let face = wide("Consolas");
    // SAFETY: the face name is NUL-terminated and alive for the call; each font is deleted at exit with the process.
    let (mono, mono_bold, bg) = unsafe {
        (
            CreateFontW(
                -15,
                0,
                0,
                0,
                FW_REGULAR.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                (FIXED_PITCH.0 | FF_MODERN.0) as u32,
                PCWSTR(face.as_ptr()),
            ),
            CreateFontW(
                -19,
                0,
                0,
                0,
                FW_BOLD.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                (FIXED_PITCH.0 | FF_MODERN.0) as u32,
                PCWSTR(face.as_ptr()),
            ),
            CreateSolidBrush(BG),
        )
    };
    app::with(|a| {
        a.mono.set(mono);
        a.mono_bold.set(mono_bold);
        a.bg_brush.set(bg);
    });
    let class_name = wide("KlackoSettings");
    let title = wide(APP);
    // SAFETY: the resource id is a constant and the shared icon is never destroyed.
    let icon = unsafe { LoadIconW(Some(instance), int_resource(1)) }.unwrap_or_default();
    let wc = windows::Win32::UI::WindowsAndMessaging::WNDCLASSW {
        style: CS_DBLCLKS,
        lpfnWndProc: Some(on_settings),
        hInstance: instance,
        hIcon: icon,
        hbrBackground: bg,
        lpszClassName: PCWSTR(class_name.as_ptr()),
        ..Default::default()
    };
    // SAFETY: the class name and procedure are alive for the registration.
    unsafe { RegisterClassW(&wc) };
    let want_h = row_y(R_QUIT) + ROW_H + PAD;
    let parent = app::with(|a| a.window.get());
    // SAFETY: the parent is the live hidden window; strings are NUL-terminated and alive for the call.
    let settings = unsafe {
        CreateWindowExW(
            Default::default(),
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            WIN_W,
            want_h,
            Some(parent),
            None,
            Some(instance),
            None,
        )
    }
    .unwrap_or_default();
    if settings.is_invalid() {
        return;
    }
    app::with(|a| a.settings.set(settings));
    // Right of the "volume" label, like the pack list; the percentage is painted in the last 48 px.
    let slider = add_control(
        settings,
        TRACKBAR_CLASSW,
        (TBS_HORZ | TBS_NOTICKS) | WS_TABSTOP.0,
        (
            PAD + 120,
            row_y(R_VOLUME) + 1,
            WIN_W - 2 * PAD - 120 - 48,
            ROW_H - 2,
        ),
        G_VOLUME,
        "",
    );
    // SAFETY: the slider was just created on the live Settings window.
    unsafe {
        SendMessageW(
            slider,
            TBM_SETRANGE,
            Some(WPARAM(1)),
            Some(LPARAM(make_long(0, 100))),
        );
        SendMessageW(slider, TBM_SETTICFREQ, Some(WPARAM(20)), None);
    }
    // A standard list, not owner-drawn: its dropdown, keyboard and selection are already proven to work.
    let combo = wide("COMBOBOX");
    add_control(
        settings,
        PCWSTR(combo.as_ptr()),
        CBS_DROPDOWNLIST as u32 | WS_TABSTOP.0 | WS_VSCROLL.0,
        (PAD + 120, row_y(R_PACK) - 3, WIN_W - 2 * PAD - 120, 200),
        G_PACK,
        "",
    );
}
