//! Klacko settings window: a GTK3 window that drives the `klacko` CLI and never links
//! klacko-core.

mod draw;
mod parse;

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use std::cell::RefCell;
use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

const GAPP: &str = "io.github.leotawee.klacko";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// All GUI state. Borrows are kept short; GTK calls happen only after a borrow ends.
pub(crate) struct State {
    pub(crate) cli: String,
    pub(crate) enabled: bool,
    pub(crate) running: bool,
    pub(crate) updating: bool,
    pub(crate) downloading: bool,
    pub(crate) tried_start: bool,
    pub(crate) login_on: bool,
    pub(crate) volume: i32,
    pub(crate) volume_drag: i32,
    pub(crate) npacks: i32,
    pub(crate) pack_folder: String,
    pub(crate) pack_shown: String,
    pub(crate) notice_lines: Vec<String>,
    pub(crate) notice_extra: i32,
    pub(crate) newest: String,
    pub(crate) installed: Vec<(String, String)>,
    pub(crate) online: Vec<(String, String)>,
    pub(crate) pending_menu: Option<gdk::Event>,
    pub(crate) hover_info: bool,
    pub(crate) hover_close: bool,
    pub(crate) logo_tick: u32,
    pub(crate) spin: u32,
    pub(crate) win: Option<gtk::ApplicationWindow>,
    pub(crate) area: Option<gtk::DrawingArea>,
    pub(crate) about: Option<gtk::Window>,
    pub(crate) app: Option<gtk::Application>,
}

impl State {
    fn new(cli: String) -> Self {
        State {
            cli,
            enabled: true,
            running: false,
            updating: false,
            downloading: false,
            tried_start: false,
            login_on: false,
            volume: 40,
            volume_drag: -1,
            npacks: 0,
            pack_folder: String::new(),
            pack_shown: String::new(),
            notice_lines: Vec::new(),
            notice_extra: 0,
            newest: String::new(),
            installed: Vec::new(),
            online: Vec::new(),
            pending_menu: None,
            hover_info: false,
            hover_close: false,
            logo_tick: 0,
            spin: 0,
            win: None,
            area: None,
            about: None,
            app: None,
        }
    }
}

thread_local! {
    static ST: RefCell<State> = RefCell::new(State::new(find_cli()));
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    ST.with(|st| f(&mut st.borrow_mut()))
}

fn get<R>(f: impl FnOnce(&State) -> R) -> R {
    ST.with(|st| f(&st.borrow()))
}

fn queue_draw() {
    let area = get(|s| s.area.clone());
    if let Some(a) = area {
        a.queue_draw();
    }
}

/// Show `text` as the notice line(s) and grow the window to fit.
fn say(text: &str) {
    let text = cap(text, 255);
    let (win, extra) = with(|s| {
        s.notice_lines = if text.is_empty() {
            Vec::new()
        } else {
            draw::wrap_notice(text)
        };
        s.notice_extra = draw::notice_extra(s.notice_lines.len());
        (s.win.clone(), s.notice_extra)
    });
    if let Some(w) = win {
        w.resize(draw::WIN_W as i32, 400 + extra);
    }
    queue_draw();
}

fn cap(s: &str, max: usize) -> &str {
    parse::cap(s, max)
}

fn first_line(s: &str) -> &str {
    parse::first_line(s)
}

/// Run `klacko <args>` asynchronously. `done` receives the exit status and merged output.
fn run_argv(args: &[&str], done: impl FnOnce(i32, String) + 'static) {
    let cli = get(|s| s.cli.clone());
    let mut argv: Vec<&OsStr> = vec![OsStr::new(&cli)];
    argv.extend(args.iter().map(|a| OsStr::new(*a)));
    let flags = gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_MERGE;
    match gio::Subprocess::newv(&argv, flags) {
        Err(e) => done(-1, e.message().to_string()),
        Ok(sp) => {
            let sp2 = sp.clone();
            sp.communicate_utf8_async(None, gio::Cancellable::NONE, move |res| match res {
                Err(e) => done(-1, e.message().to_string()),
                Ok((out, _)) => done(
                    sp2.exit_status(),
                    out.map(|o| o.to_string()).unwrap_or_default(),
                ),
            });
        }
    }
}

fn run_quiet(args: &[&str]) {
    run_argv(args, on_action);
}

fn on_action(_rc: i32, out: String) {
    let line = first_line(&out);
    if !line.is_empty() && !line.starts_with("klacko:") {
        say(line);
    }
    refresh();
}

fn refresh() {
    run_argv(&["status", "-m"], on_status);
    run_argv(&["packs", "-m"], on_installed_list);
}

fn on_status(rc: i32, out: String) {
    if rc != 0 {
        return;
    }
    let start = with(|s| {
        if let Some(v) = parse::status_value(&out, "enabled") {
            s.enabled = v == "1";
        }
        if let Some(v) = parse::status_value(&out, "running") {
            s.running = v == "1";
        }
        if let Some(v) = parse::status_value(&out, "volume") {
            s.volume = parse::atoi(v);
        }
        if let Some(v) = parse::status_value(&out, "pack") {
            s.pack_folder = v.to_string();
        }
        if let Some(v) = parse::status_value(&out, "packs") {
            s.npacks = parse::atoi(v);
        }
        if let Some(v) = parse::status_value(&out, "login") {
            s.login_on = v == "1";
        }
        s.pack_shown = s.pack_folder.clone();
        if let Some((_, t)) = s.installed.iter().find(|(f, _)| *f == s.pack_folder) {
            s.pack_shown = t.clone();
        }
        let start = s.enabled && !s.running && !s.tried_start;
        if start {
            s.tried_start = true;
        }
        start
    });
    if start {
        run_argv(&["start"], on_start_report);
    }
    queue_draw();
}

fn on_start_report(rc: i32, out: String) {
    let line = first_line(&out);
    if rc != 0 && !line.is_empty() {
        say(line);
    }
    refresh();
}

fn on_installed_list(rc: i32, out: String) {
    if rc != 0 {
        return;
    }
    with(|s| s.installed = parse::installed(&out));
    queue_draw();
}

fn on_download_done(rc: i32, out: String) {
    with(|s| s.downloading = false);
    let line = first_line(&out);
    if rc == 0 && !line.is_empty() {
        say(line);
    } else if rc != 0 {
        say(if line.is_empty() {
            "download failed"
        } else {
            line
        });
    }
    refresh();
    queue_draw();
}

fn download_chosen(i: usize) {
    let picked = with(|s| {
        let item = s.online.get(i).cloned();
        if item.is_some() {
            s.downloading = true;
        }
        item
    });
    let Some((folder, title)) = picked else {
        return;
    };
    say(&format!("downloading {title}..."));
    queue_draw();
    run_argv(&["download", folder.as_str()], on_download_done);
}

fn on_online_list(rc: i32, out: String) {
    if rc != 0 {
        return;
    }
    let (ev, titles) = with(|s| {
        s.online = parse::online(&out);
        let ev = if s.online.is_empty() {
            None
        } else {
            s.pending_menu.take()
        };
        s.pending_menu = None;
        let titles: Vec<String> = s
            .online
            .iter()
            .map(|(f, t)| if t.is_empty() { f.clone() } else { t.clone() })
            .collect();
        (ev, titles)
    });
    let Some(ev) = ev else { return };
    let menu = dark_menu();
    for (i, title) in titles.iter().enumerate() {
        let item = gtk::MenuItem::with_label(title);
        item.connect_activate(move |_| download_chosen(i));
        menu.append(&item);
    }
    menu.show_all();
    menu.popup_at_pointer(Some(&ev));
}

fn show_more_menu(ev: gdk::Event) {
    with(|s| s.pending_menu = Some(ev));
    run_argv(&["download", "--list"], on_online_list);
}

fn dark_menu() -> gtk::Menu {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        add_css("menu, menuitem { background: black; color: white; font-family: 'DejaVu Sans Mono'; font-size: 12px; }\n");
    });
    gtk::Menu::new()
}

fn show_pack_menu(at: &gdk::Event) {
    let menu = dark_menu();
    let installed = get(|s| s.installed.clone());
    if installed.is_empty() {
        let item = gtk::MenuItem::with_label("(no packs installed)");
        item.set_sensitive(false);
        menu.append(&item);
    } else {
        for (folder, title) in installed {
            let label = if title.is_empty() {
                folder.clone()
            } else {
                title
            };
            let item = gtk::MenuItem::with_label(&label);
            item.connect_activate(move |_| run_quiet(&["pack", folder.as_str()]));
            menu.append(&item);
        }
    }
    menu.show_all();
    menu.popup_at_pointer(Some(at));
}

fn on_update_check(rc: i32, out: String) {
    let newest_empty = with(|s| {
        s.updating = false;
        s.newest.clear();
        if rc == 0 {
            s.newest = parse::newest_from(&out).to_string();
        }
        s.newest.is_empty()
    });
    if rc == 0 && newest_empty {
        say("up to date");
    } else if rc != 0 {
        say("cannot check for updates");
    }
    queue_draw();
}

fn on_update_done(_rc: i32, out: String) {
    with(|s| {
        s.updating = false;
        s.newest.clear();
    });
    let line = parse::last_line(&out);
    say(if line.is_empty() {
        "update failed or was cancelled"
    } else {
        line
    });
    refresh();
}

fn check_updates() {
    with(|s| s.updating = true);
    say("checking for updates...");
    queue_draw();
    run_argv(&["update", "--check"], on_update_check);
}

fn apply_update() {
    let newest = with(|s| {
        s.updating = true;
        s.newest.clone()
    });
    say(&format!("downloading {newest}..."));
    queue_draw();
    run_argv(&["update", "--yes"], on_update_done);
}

fn open_folder() {
    run_argv(&["folder"], on_folder_found);
}

fn on_folder_found(rc: i32, out: String) {
    if rc != 0 || out.is_empty() {
        return;
    }
    // Spawns xdg-open directly; the CLI is not involved once the folder is known.
    // The path is the whole first line: a folder can hold spaces.
    let dir = cap(out.lines().next().unwrap_or(""), 4095);
    if dir.is_empty() {
        return;
    }
    let _ = gio::Subprocess::newv(
        &[OsStr::new("xdg-open"), OsStr::new(dir)],
        gio::SubprocessFlags::NONE,
    );
}

fn quit_klacko() {
    run_argv(&["stop"], on_stop_quit);
}

fn on_stop_quit(_rc: i32, _out: String) {
    if let Some(app) = get(|s| s.app.clone()) {
        app.quit();
    }
}

fn about_markup() -> String {
    format!(
        "Klacko {VERSION}\nmade by leotawee\n\n<span foreground='#8c8c8c'>sounds: monkeytype (GPL-3.0)\nnk creams recorded by Glarses\nnot affiliated with monkeytype\n\n</span>made for fun, with no harmful intent.\n<span foreground='#8c8c8c'>your keys are never stored or sent.\n\nwant something removed?</span>\ncontact@meo.in.th"
    )
}

fn show_about() {
    let existing = get(|s| s.about.clone());
    let w = match existing {
        Some(w) => w,
        None => {
            let about_css = "* { background: black; color: white; font-family: 'DejaVu Sans Mono'; font-size: 12px; padding: 24px; }\n";
            let w = gtk::Window::new(gtk::WindowType::Toplevel);
            w.set_title("About Klacko");
            w.set_keep_above(true);
            w.set_resizable(false);
            let label = gtk::Label::new(None);
            label.set_widget_name("about");
            let prov = gtk::CssProvider::new();
            prov.load_from_data(about_css.as_bytes())
                .expect("built-in CSS");
            label
                .style_context()
                .add_provider(&prov, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
            label.set_markup(&about_markup());
            w.add(&label);
            w.connect_delete_event(|w, _| {
                w.hide();
                glib::Propagation::Stop
            });
            with(|s| s.about = Some(w.clone()));
            w
        }
    };
    w.show_all();
    w.present();
}

fn add_css(css: &str) {
    let prov = gtk::CssProvider::new();
    prov.load_from_data(css.as_bytes()).expect("built-in CSS");
    if let Some(screen) = gdk::Screen::default() {
        gtk::StyleContext::add_provider_for_screen(
            &screen,
            &prov,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

enum Act {
    Nothing,
    Hide,
    About,
    Quiet(&'static [&'static str]),
    VolumeStart(i32),
    PackMenu,
    MoreMenu,
    Update { apply: bool },
    Folder,
    Quit,
    Drag,
}

fn decide(s: &State, x: f64, y: f64) -> Act {
    let e = s.notice_extra;
    let hit = |rx, ry, w, h| draw::in_rect(x, y, rx, ry, w, h);
    if hit(draw::WIN_W - 14.0 - 28.0, 14.0, 28.0, 24.0) {
        return Act::Hide;
    }
    if hit(draw::WIN_W - 14.0 - 28.0 - 8.0 - 28.0, 14.0, 28.0, 24.0) {
        return Act::About;
    }
    let row = (0..7)
        .rev()
        .find(|&i| y > draw::row_y(i, e) - 16.0 && y < draw::row_y(i, e) + 16.0);
    match row {
        Some(1) => {
            return Act::Quiet(if s.enabled { &["off"] } else { &["on"] });
        }
        Some(2) => {
            let (x0, x1, _) = draw::slider_track(e);
            if x >= x0 - 8.0 && x <= x1 + 8.0 {
                return Act::VolumeStart(draw::volume_from_x(x));
            }
            return Act::Nothing;
        }
        _ => {}
    }
    let (px, pw) = draw::pack_box(&s.pack_shown);
    if hit(px, draw::row_y(3, e) - 12.0, pw, 24.0) {
        return Act::PackMenu;
    }
    let (mx, mw) = draw::more_box();
    if hit(mx, draw::row_y(4, e) - 12.0, mw, 24.0) {
        return if s.downloading {
            Act::Nothing
        } else {
            Act::MoreMenu
        };
    }
    if row == Some(5) {
        return Act::Quiet(if s.login_on {
            &["login", "off"]
        } else {
            &["login", "on"]
        });
    }
    let title = draw::update_title(&s.newest, s.updating);
    let uw = draw::button_w(&title);
    let ux = draw::WIN_W - draw::PAD - uw;
    if hit(ux, draw::row_y(6, e) - 12.0, uw, 24.0) {
        return if s.updating {
            Act::Nothing
        } else {
            Act::Update {
                apply: !s.newest.is_empty(),
            }
        };
    }
    let fw = draw::button_w("show sounds folder");
    if hit(draw::PAD, draw::buttons_y(e) - 12.0, fw, 24.0) {
        return Act::Folder;
    }
    let qw = draw::button_w("quit Klacko");
    if hit(
        draw::WIN_W - draw::PAD - qw,
        draw::buttons_y(e) - 12.0,
        qw,
        24.0,
    ) {
        return Act::Quit;
    }
    Act::Drag
}

fn event_of(ev: &gdk::EventButton) -> gdk::Event {
    (**ev).clone()
}

fn on_button(ev: &gdk::EventButton) -> glib::Propagation {
    if ev.event_type() == gdk::EventType::ButtonRelease {
        let released = with(|s| {
            let d = s.volume_drag;
            if d >= 0 {
                s.volume_drag = -1;
                Some(d)
            } else {
                None
            }
        });
        if let Some(d) = released {
            run_quiet(&["volume", d.to_string().as_str()]);
            queue_draw();
        }
        return glib::Propagation::Stop;
    }
    if ev.button() != 1 {
        return glib::Propagation::Proceed;
    }
    let (x, y) = ev.position();
    let (xr, yr) = ev.root();
    let time = ev.time();
    let act = get(|s| decide(s, x, y));
    let win = get(|s| s.win.clone());
    match act {
        Act::Nothing => {}
        Act::Hide => {
            if let Some(w) = win {
                w.hide();
            }
        }
        Act::About => show_about(),
        Act::Quiet(args) => run_quiet(args),
        Act::VolumeStart(v) => {
            with(|s| s.volume_drag = v);
            queue_draw();
        }
        Act::PackMenu => show_pack_menu(&event_of(ev)),
        Act::MoreMenu => show_more_menu(event_of(ev)),
        Act::Update { apply } => {
            if apply {
                apply_update();
            } else {
                check_updates();
            }
        }
        Act::Folder => open_folder(),
        Act::Quit => quit_klacko(),
        Act::Drag => {
            if let Some(w) = win {
                w.begin_move_drag(ev.button() as i32, xr as i32, yr as i32, time);
            }
        }
    }
    glib::Propagation::Stop
}

fn on_motion(ev: &gdk::EventMotion) -> glib::Propagation {
    let (x, y) = ev.position();
    with(|s| {
        s.hover_info = draw::in_rect(
            x,
            y,
            draw::WIN_W - 14.0 - 28.0 - 8.0 - 28.0,
            14.0,
            28.0,
            24.0,
        );
        s.hover_close = draw::in_rect(x, y, draw::WIN_W - 14.0 - 28.0, 14.0, 28.0, 24.0);
        if s.volume_drag >= 0 {
            s.volume_drag = draw::volume_from_x(x);
        }
    });
    queue_draw();
    glib::Propagation::Proceed
}

fn on_key(ev: &gdk::EventKey) -> glib::Propagation {
    if ev.keyval() == gdk::keys::constants::Escape {
        if let Some(w) = get(|s| s.win.clone()) {
            w.hide();
        }
        return glib::Propagation::Stop;
    }
    glib::Propagation::Proceed
}

fn logo_pulse() -> glib::ControlFlow {
    with(|s| {
        s.logo_tick = s.logo_tick.wrapping_add(1);
        if s.downloading || s.updating {
            s.spin = s.spin.wrapping_add(1);
        }
    });
    queue_draw();
    glib::ControlFlow::Continue
}

fn activate(app: &gtk::Application) {
    if let Some(w) = get(|s| s.win.clone()) {
        w.present();
        return;
    }
    add_css("window, about { background-color: black; }\n");
    let win = gtk::ApplicationWindow::new(app);
    win.set_title("Klacko");
    win.set_decorated(false);
    win.set_resizable(false);
    win.set_default_size(draw::WIN_W as i32, 400);
    let area = gtk::DrawingArea::new();
    win.add(&area);
    area.add_events(
        gdk::EventMask::BUTTON_PRESS_MASK
            | gdk::EventMask::BUTTON_RELEASE_MASK
            | gdk::EventMask::POINTER_MOTION_MASK
            | gdk::EventMask::BUTTON1_MOTION_MASK,
    );
    area.connect_draw(|_, cr| {
        get(|s| draw::paint(cr, s));
        glib::Propagation::Proceed
    });
    area.connect_button_press_event(|_, ev| on_button(ev));
    area.connect_button_release_event(|_, ev| on_button(ev));
    area.connect_motion_notify_event(|_, ev| on_motion(ev));
    win.connect_focus_in_event(|_, _| {
        refresh();
        glib::Propagation::Proceed
    });
    win.connect_key_press_event(|_, ev| on_key(ev));
    glib::timeout_add_local(Duration::from_millis(140), logo_pulse);
    with(|s| {
        s.app = Some(app.clone());
        s.win = Some(win.clone());
        s.area = Some(area);
    });
    refresh();
    win.show_all();
    win.present();
}

/// Resolve the CLI: a sibling `klacko` next to this binary if executable, else PATH lookup.
fn find_cli() -> String {
    if let Some(p) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("klacko")))
        && let Ok(md) = std::fs::metadata(&p)
        && md.is_file()
        && md.permissions().mode() & 0o111 != 0
    {
        return p.to_string_lossy().into_owned();
    }
    "klacko".to_string()
}

fn main() -> glib::ExitCode {
    let app = gtk::Application::new(Some(GAPP), gio::ApplicationFlags::empty());
    app.connect_activate(activate);
    app.run_with_args::<&str>(&[])
}
