//! The app owner: engine state, menu bar, Settings, downloads and launch. The update flow
//! lives in `updates`, and the AppKit calls in `appkit`.
//!
//! Background work (pack download, update check and install, launchctl reads) runs on plain
//! threads and posts its result to `OUTBOX`; the menu target's `drainOutbox:` applies it on the
//! main thread, so AppKit is only touched there.

use std::cell::{Cell, OnceCell, RefCell};
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::thread;

use klacko_core::packs::{self, ONLINE};
use klacko_mac_engine::ThockStatus;
use objc2::rc::Retained;
use objc2::{MainThreadMarker, sel};
use objc2_app_kit::{NSMenu, NSMenuItem, NSPopUpButton};
use objc2_foundation::NSObjectNSThreadPerformAdditions;
use objc2_foundation::{
    NSDictionary, NSDistributedNotificationCenter, NSNotificationSuspensionBehavior, NSNumber,
    NSObject, NSString, NSTimer,
};

use crate::appkit;
use crate::menu::{self, Menu, MenuAct, MenuTarget};
use crate::online;
use crate::paths;
use crate::prefs;
use crate::settings::{EngineState, Panel, volume_percent};
use crate::settings_window::{Act, Settings};
use crate::updater::{Answer, Release};
use crate::{about, agents};

/// Work finished off the main thread, waiting for the menu target to apply it.
pub(crate) enum Event {
    Checked(Answer, bool),
    Installed(bool, String),
    Downloaded {
        result: Result<usize, String>,
        name: String,
        folder: String,
    },
}

static OUTBOX: Mutex<Vec<Event>> = Mutex::new(Vec::new());
/// The menu target, which `drainOutbox:` is performed on. Set once in `App::new`; the target lives
/// as long as the app does.
static WAKE: AtomicPtr<NSObject> = AtomicPtr::new(std::ptr::null_mut());

/// Queues `event` and asks the main thread to apply it now (not on the next tick). Callable from
/// any thread.
pub(crate) fn post(event: Event) {
    if let Ok(mut outbox) = OUTBOX.lock() {
        outbox.push(event);
    }
    // SAFETY: `WAKE` is null or the menu target, which `App` owns for the whole run. The call
    // queues `drainOutbox:` on the main thread and does not wait.
    if let Some(target) = unsafe { WAKE.load(Ordering::Acquire).as_ref() } {
        unsafe {
            target.performSelectorOnMainThread_withObject_waitUntilDone(
                sel!(drainOutbox:),
                None,
                false,
            );
        }
    }
}

fn drain() -> Vec<Event> {
    OUTBOX
        .lock()
        .map(|mut outbox| std::mem::take(&mut *outbox))
        .unwrap_or_default()
}

/// The owner of every window and the engine. Shared through `Rc`; its fields use interior
/// mutability so no borrow is held across a modal alert.
pub struct App {
    pub(crate) mtm: MainThreadMarker,
    target: Retained<MenuTarget>,
    pub(crate) menu: OnceCell<Menu>,
    pub(crate) settings: OnceCell<Settings>,
    about: RefCell<Option<Retained<Panel>>>,
    status: Cell<Option<ThockStatus>>,
    pub(crate) pending: RefCell<Option<Release>>,
    pub(crate) updating: Cell<bool>,
    pub(crate) downloading: Cell<bool>,
    pub(crate) clock: Cell<u64>,
    settings_ticks: Cell<u64>,
    pub(crate) next_check: Cell<Option<u64>>,
    packs: RefCell<Vec<String>>,
}

/// The default pack's id in `ONLINE` (Monkeytype's "nk creams").
const DEFAULT_PACK_ID: u32 = 4;

impl App {
    pub fn new(mtm: MainThreadMarker) -> App {
        let target = menu::target(mtm);
        WAKE.store(
            Retained::as_ptr(&target).cast::<NSObject>().cast_mut(),
            Ordering::Release,
        );
        App {
            mtm,
            target,
            menu: OnceCell::new(),
            settings: OnceCell::new(),
            about: RefCell::new(None),
            status: Cell::new(None),
            pending: RefCell::new(None),
            updating: Cell::new(false),
            downloading: Cell::new(false),
            clock: Cell::new(0),
            settings_ticks: Cell::new(0),
            next_check: Cell::new(None),
            packs: RefCell::new(Vec::new()),
        }
    }

    pub fn target(&self) -> &MenuTarget {
        &self.target
    }

    pub(crate) fn settings(&self) -> &Settings {
        self.settings.get_or_init(|| {
            let settings = Settings::build(self.mtm, &about::short_version());
            settings.spin(false);
            settings
        })
    }

    fn settings_visible(&self) -> bool {
        self.settings.get().is_some_and(|s| s.window.isVisible())
    }

    /// The engine's state as the UI shows it.
    pub fn engine_state(&self) -> EngineState {
        if !prefs::enabled() {
            return EngineState::Off;
        }
        match self.status.get() {
            None | Some(ThockStatus::Ok) => EngineState::On,
            Some(ThockStatus::NoPermission) => EngineState::NeedsPermission,
            Some(ThockStatus::NoPack) => EngineState::NeedsPack,
            Some(ThockStatus::NoAudio) => EngineState::NoAudio,
        }
    }

    /// Starts or restarts the engine and records why it is off, if it is.
    fn attempt_start(&self) {
        let before = self.engine_state();
        self.status.set(Some(klacko_mac_engine::start()));
        let after = self.engine_state();
        if before == EngineState::NeedsPermission && after != EngineState::NeedsPermission {
            self.refresh();
            self.open_settings();
            if after == EngineState::NeedsPack {
                self.offer_default_pack();
            }
        } else if before != after {
            self.refresh();
        }
    }

    /// Writes the menu and, when Settings is on screen, the Settings window.
    /// The launch-at-login state is read only here, and only while Settings is visible.
    pub(crate) fn refresh(&self) {
        let state = self.engine_state();
        let Some(menu) = self.menu.get() else {
            return;
        };
        let title = if prefs::enabled() {
            "Typing sound: On"
        } else {
            "Typing sound: Off"
        };
        menu.toggle.setTitle(&NSString::from_str(title));
        menu.privacy
            .setHidden(state != EngineState::NeedsPermission);
        menu.pack_item.setHidden(state != EngineState::NeedsPack);
        let volume = prefs::volume() * 100.0;
        menu.slider.setDoubleValue(volume);
        menu.slider_label
            .setStringValue(&NSString::from_str(&format!("{}%", volume_percent(volume))));
        if self.settings_visible() {
            self.settings()
                .refresh(state, agents::starts_at_login(), self.downloading.get());
        }
    }

    /// Rebuilds the pack submenus. Runs when the menu opens, so the disk is scanned once per open.
    fn reload_pack_menus(&self) {
        let Some(menu) = self.menu.get() else {
            return;
        };
        let installed = packs::list(&paths::packs_dir());
        let current = prefs::string("pack");
        let packs_menu = NSMenu::new(self.mtm);
        for (index, folder) in installed.iter().enumerate() {
            let title = packs::title(folder);
            let item = self.menu_item(&title, sel!(packChosen:), index);
            item.setState(isize::from(current.as_deref() == Some(folder.as_str())));
            packs_menu.addItem(&item);
        }
        menu.pack_menu_item.setSubmenu(Some(&packs_menu));
        menu.pack_menu_item.setEnabled(!installed.is_empty());

        let downloads = NSMenu::new(self.mtm);
        for (index, (_, name)) in ONLINE.iter().enumerate() {
            downloads.addItem(&self.menu_item(name, sel!(menuDownloadChosen:), index));
        }
        menu.download_menu_item.setSubmenu(Some(&downloads));
        menu.download_menu_item.setEnabled(!self.downloading.get());
        *self.packs.borrow_mut() = installed;
    }

    fn menu_item(
        &self,
        title: &str,
        action: objc2::runtime::Sel,
        tag: usize,
    ) -> Retained<NSMenuItem> {
        let item = menu::item(self.mtm, title, Some(action), "", &self.target);
        item.setTag(tag as isize);
        item
    }

    fn apply_enabled(&self, on: bool) {
        prefs::set_bool("enabled", on);
        if on {
            self.attempt_start();
        } else {
            self.status.set(None);
            klacko_mac_engine::stop();
        }
        self.refresh();
    }

    fn set_volume(&self, percent: f64) {
        prefs::set_double("volume", percent / 100.0);
        klacko_mac_engine::set_volume(percent / 100.0);
        if let Some(menu) = self.menu.get() {
            menu.slider.setDoubleValue(percent);
            menu.slider_label
                .setStringValue(&NSString::from_str(&format!(
                    "{}%",
                    volume_percent(percent)
                )));
        }
        if let Some(settings) = self.settings.get() {
            settings.slider.setDoubleValue(percent);
            settings.set_volume_label(percent);
        }
    }

    /// Settings is shown, refreshed and brought to the front.
    pub(crate) fn open_settings(&self) {
        let settings = self.settings();
        settings.refresh(
            self.engine_state(),
            agents::starts_at_login(),
            self.downloading.get(),
        );
        settings.set_typing(true);
        settings.window.makeKeyAndOrderFront(None);
        appkit::activate(self.mtm);
    }

    /// Shows the About panel. The panel is cloned out of the cell first, so no borrow is held
    /// across AppKit calls.
    fn show_about(&self) {
        let panel = self
            .about
            .borrow_mut()
            .get_or_insert_with(|| about::panel(self.mtm))
            .clone();
        panel.center();
        panel.makeKeyAndOrderFront(None);
        appkit::activate(self.mtm);
    }

    /// Menu-bar actions. Returns the handler's answer, used only by the reopen callback.
    pub fn menu_act(&self, act: MenuAct) -> bool {
        match act {
            MenuAct::Launch => self.did_launch(),
            MenuAct::Reopen => {
                self.open_settings();
                return true;
            }
            MenuAct::Tick => self.tick(),
            MenuAct::Drain => self.apply_outbox(),
            MenuAct::MenuOpened => {
                self.refresh();
                self.reload_pack_menus();
            }
            MenuAct::Toggle => self.apply_enabled(!prefs::enabled()),
            MenuAct::Volume => {
                if let Some(menu) = self.menu.get() {
                    self.set_volume(menu.slider.doubleValue());
                }
            }
            MenuAct::PackChosen(index) => {
                let folder = self.packs.borrow().get(index).cloned();
                if let Some(folder) = folder {
                    prefs::set_string("pack", &folder);
                    self.attempt_start();
                }
            }
            MenuAct::DownloadChosen(index) => {
                self.open_settings();
                self.download(index);
            }
            MenuAct::OpenSoundsFolder => self.show_folder(),
            MenuAct::About => self.show_about(),
            MenuAct::OpenSettings => self.open_settings(),
            MenuAct::OpenPrivacy => appkit::open_url(paths::PRIVACY_PANE),
            MenuAct::Update => self.update_pressed(),
            MenuAct::Quit => appkit::terminate(self.mtm),
        }
        false
    }

    /// Settings-window actions, dispatched from the controls' targets.
    pub fn settings_act(&self, act: Act) {
        let settings = self.settings();
        match act {
            Act::Enable => self.apply_enabled(settings.enable.state() == 1),
            Act::Slider => self.set_volume(settings.slider.doubleValue()),
            Act::Pack => {
                if let Some(folder) = selected_pack(&settings.pack_popup) {
                    prefs::set_string("pack", &folder);
                    self.attempt_start();
                }
            }
            Act::More => {
                let index = settings.more_popup.indexOfSelectedItem();
                settings.reset_more();
                if index > 0 {
                    self.download(index as usize - 1);
                }
            }
            Act::Login => agents::set_starts_at_login(settings.login.state() == 1),
            Act::Privacy => appkit::open_url(paths::PRIVACY_PANE),
            Act::Reveal => appkit::reveal(&app_bundle()),
            Act::Folder => self.show_folder(),
            Act::Info => self.show_about(),
            Act::Close => settings.window.close(),
            Act::Quit => appkit::terminate(self.mtm),
            Act::UpdatePressed => self.update_pressed(),
        }
    }

    fn show_folder(&self) {
        let dir = paths::packs_dir();
        let _ = std::fs::create_dir_all(&dir);
        appkit::reveal(&dir);
    }

    /// Launch: menu bar, single instance, defaults, Settings, timer, first run.
    fn did_launch(&self) {
        menu::install_main_menu(self.mtm, &self.target);
        if appkit::other_instances_running() {
            // SAFETY: posts the show-settings notification to the running copy with no object and
            // no user info, then quits this copy.
            unsafe {
                NSDistributedNotificationCenter::defaultCenter()
                    .postNotificationName_object_userInfo_deliverImmediately(
                        &NSString::from_str(paths::SHOW_SETTINGS),
                        None,
                        None,
                        true,
                    );
            }
            appkit::terminate(self.mtm);
            return;
        }
        // SAFETY: the observer is the menu target, which implements `showSettings:` and lives for
        // the whole run; the notification is delivered immediately.
        unsafe {
            NSDistributedNotificationCenter::defaultCenter()
                .addObserver_selector_name_object_suspensionBehavior(
                    &self.target,
                    sel!(showSettings:),
                    Some(&NSString::from_str(paths::SHOW_SETTINGS)),
                    None,
                    NSNotificationSuspensionBehavior::DeliverImmediately,
                );
        }

        if !prefs::has_key("enabled") {
            prefs::set_bool("enabled", true);
        }
        if !prefs::has_key("volume") {
            prefs::set_double("volume", prefs::DEFAULT_VOLUME);
        }
        agents::migrate_legacy_daemon();
        let _ = agents::sync_menubar();

        let _ = self.menu.set(menu::build(self.mtm, &self.target));
        let _ = self.settings();

        if prefs::enabled() {
            self.attempt_start();
        }
        self.refresh();
        // SAFETY: the repeating one-second timer sends `tick:` to the menu target on the main
        // thread; the target lives for the whole run and the run loop keeps the timer.
        let timer = unsafe {
            NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
                1.0,
                &self.target,
                sel!(tick:),
                None,
                true,
            )
        };
        timer.setTolerance(0.5);
        self.show_after_update();
        self.first_run();
        self.schedule_updates();
    }

    /// The one-second tick: applies background results, retries the engine, runs the scheduled
    /// update check and refreshes Settings every fifth tick while it is open.
    fn tick(&self) {
        self.apply_outbox();
        if prefs::enabled() && !klacko_mac_engine::running() {
            self.attempt_start();
        }
        let clock = self.clock.get() + 1;
        self.clock.set(clock);
        if let Some(due) = self.next_check.get().filter(|&due| clock >= due) {
            self.check_for_updates(false);
            self.next_check.set(Some(due + 86_400));
        }
        if !self.settings_visible() {
            return;
        }
        let ticks = self.settings_ticks.get();
        if ticks.is_multiple_of(5) {
            self.refresh();
        }
        self.settings_ticks.set(ticks + 1);
    }

    /// Applies every background result queued in `OUTBOX`; runs on the main thread.
    fn apply_outbox(&self) {
        for event in drain() {
            self.apply(event);
        }
    }

    fn apply(&self, event: Event) {
        match event {
            Event::Checked(answer, asked) => self.checked(answer, asked),
            Event::Installed(ok, version) => self.installed(ok, &version),
            Event::Downloaded {
                result,
                name,
                folder,
            } => self.downloaded(result, &name, &folder),
        }
    }

    /// Starts a pack download on a thread and marks Settings as busy.
    fn download(&self, index: usize) {
        if self.downloading.get() {
            return;
        }
        let Some((id, name)) = ONLINE.get(index).copied() else {
            return;
        };
        let folder = packs::folder_name(id, name);
        let name = name.to_string();
        self.downloading.set(true);
        self.settings().spin(true);
        let dir = paths::packs_dir();
        thread::spawn(move || {
            objc2::rc::autoreleasepool(|_| {
                let result = online::install(&dir, index);
                post(Event::Downloaded {
                    result,
                    name,
                    folder,
                });
            });
        });
    }

    /// Applies a finished download: reloads the popup, selects the new pack and reports the result.
    fn downloaded(&self, result: Result<usize, String>, name: &str, folder: &str) {
        self.downloading.set(false);
        let settings = self.settings();
        settings.spin(false);
        let count = result.unwrap_or(0);
        settings.reload_packs((count > 0).then_some(folder));
        if count > 0 {
            prefs::set_string("pack", folder);
            self.attempt_start();
            settings.say(&format!("downloaded {count} recordings of “{name}”"));
        } else {
            settings.say(&format!("could not download “{name}” from github.com"));
        }
    }

    /// First launch: Settings opens; a missing grant triggers the system prompt, and a missing
    /// pack is offered.
    fn first_run(&self) {
        if !prefs::enabled() || self.engine_state() == EngineState::On {
            return;
        }
        self.open_settings();
        match self.engine_state() {
            EngineState::NeedsPermission => prompt_accessibility(),
            EngineState::NeedsPack => self.offer_default_pack(),
            _ => {}
        }
    }

    fn offer_default_pack(&self) {
        if !packs::list(&paths::packs_dir()).is_empty() {
            return;
        }
        let answer = appkit::alert(
            self.mtm,
            "Download the default sound pack?",
            "Klacko plays Monkeytype’s “nk creams” recordings: 6 short WAV files downloaded from Monkeytype’s repository on GitHub. Other packs are in Settings.",
            &["Download", "Not now"],
        );
        if answer != 0 {
            return;
        }
        if let Some(index) = ONLINE.iter().position(|(id, _)| *id == DEFAULT_PACK_ID) {
            self.download(index);
        }
    }
}

/// The folder name of the selected pack, from the `representedObject` set when the popup was built.
fn selected_pack(popup: &NSPopUpButton) -> Option<String> {
    let item = popup.selectedItem()?;
    item.representedObject()?
        .downcast::<NSString>()
        .ok()
        .map(|s| s.to_string())
}

/// Asks macOS to show the Accessibility prompt, which also lists Klacko in the Accessibility pane.
fn prompt_accessibility() {
    let key = NSString::from_str("AXTrustedCheckOptionPrompt");
    let yes = NSNumber::numberWithBool(true);
    // SAFETY: a one-entry dictionary, `@{"AXTrustedCheckOptionPrompt": @YES}`; `key` and `yes`
    // outlive the call and the dictionary is only read by AppKit.
    let options: Retained<NSDictionary<NSString, NSNumber>> = unsafe {
        NSDictionary::dictionaryWithObject_forKey(
            &yes,
            objc2::runtime::ProtocolObject::from_ref(&*key),
        )
    };
    // SAFETY: `AXIsProcessTrustedWithOptions` reads the dictionary it is given and does not keep it.
    unsafe {
        AXIsProcessTrustedWithOptions(Retained::as_ptr(&options).cast::<c_void>());
    }
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrustedWithOptions(options: *const c_void) -> u8;
}

/// The `.app` bundle that holds this executable, from the main bundle.
pub fn app_bundle() -> PathBuf {
    paths::bundle_path()
}
