//! Menu-bar status item, its menu, the main menu bar and the template icon. Actions reach the
//! owner through `set_handler`.

use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSBezierPath, NSColor, NSImage, NSMenu, NSMenuItem, NSSlider, NSStatusBar,
    NSTextAlignment, NSTextField, NSView,
};
use objc2_app_kit::{NSApplicationDelegate, NSMenuDelegate};
use objc2_foundation::{NSObject, NSPoint, NSRect, NSSize, NSString};

use crate::theme;

/// Every menu-bar action the owner handles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuAct {
    Launch,
    Reopen,
    Tick,
    Drain,
    MenuOpened,
    Toggle,
    Volume,
    PackChosen(usize),
    DownloadChosen(usize),
    OpenSoundsFolder,
    About,
    OpenSettings,
    OpenPrivacy,
    Update,
    Quit,
}

type MenuHandler = Option<Box<dyn Fn(MenuAct) -> bool>>;

thread_local! {
    static HANDLER: RefCell<MenuHandler> = const { RefCell::new(None) };
}

/// Installs the owner's handler. The reopen handler's `bool` is the app's answer (true).
pub fn set_handler(handler: Box<dyn Fn(MenuAct) -> bool>) {
    HANDLER.with(|h| *h.borrow_mut() = Some(handler));
}

fn send(act: MenuAct) -> bool {
    HANDLER.with(|h| h.borrow().as_ref().is_some_and(|handler| handler(act)))
}

define_class!(
    // SAFETY: NSObject subclass with no ivars; each method forwards to `send`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    pub struct MenuTarget;

    unsafe impl NSObjectProtocol for MenuTarget {}

    unsafe impl NSApplicationDelegate for MenuTarget {}

    unsafe impl NSMenuDelegate for MenuTarget {}

    impl MenuTarget {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _notification: Option<&AnyObject>) {
            send(MenuAct::Launch);
        }

        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn should_handle_reopen(&self, _app: Option<&AnyObject>, _visible: bool) -> bool {
            send(MenuAct::Reopen)
        }

        #[unsafe(method(menuNeedsUpdate:))]
        fn menu_needs_update(&self, _menu: Option<&AnyObject>) {
            send(MenuAct::MenuOpened);
        }

        #[unsafe(method(showSettings:))]
        fn show_settings(&self, _notification: Option<&AnyObject>) {
            send(MenuAct::OpenSettings);
        }

        #[unsafe(method(tick:))]
        fn tick(&self, _timer: Option<&AnyObject>) {
            send(MenuAct::Tick);
        }

        #[unsafe(method(toggleSound:))]
        fn toggle_sound(&self, _sender: Option<&AnyObject>) {
            send(MenuAct::Toggle);
        }

        #[unsafe(method(sliderMoved:))]
        fn slider_moved(&self, _sender: Option<&AnyObject>) {
            send(MenuAct::Volume);
        }

        #[unsafe(method(packChosen:))]
        fn pack_chosen(&self, sender: Option<&AnyObject>) {
            send(MenuAct::PackChosen(tag_of(sender)));
        }

        #[unsafe(method(menuDownloadChosen:))]
        fn menu_download_chosen(&self, sender: Option<&AnyObject>) {
            send(MenuAct::DownloadChosen(tag_of(sender)));
        }

        #[unsafe(method(drainOutbox:))]
        fn drain_outbox(&self, _arg: Option<&AnyObject>) {
            send(MenuAct::Drain);
        }

        #[unsafe(method(openSoundsFolder:))]
        fn open_sounds_folder(&self, _sender: Option<&AnyObject>) {
            send(MenuAct::OpenSoundsFolder);
        }

        #[unsafe(method(showAbout:))]
        fn show_about(&self, _sender: Option<&AnyObject>) {
            send(MenuAct::About);
        }

        #[unsafe(method(openSettings:))]
        fn open_settings(&self, _sender: Option<&AnyObject>) {
            send(MenuAct::OpenSettings);
        }

        #[unsafe(method(openPrivacy:))]
        fn open_privacy(&self, _sender: Option<&AnyObject>) {
            send(MenuAct::OpenPrivacy);
        }

        #[unsafe(method(updatePressed:))]
        fn update_pressed(&self, _sender: Option<&AnyObject>) {
            send(MenuAct::Update);
        }

        #[unsafe(method(quit:))]
        fn quit(&self, _sender: Option<&AnyObject>) {
            send(MenuAct::Quit);
        }
    }
);

/// The item's `tag`, which carries the pack index for the pack menus.
fn tag_of(sender: Option<&AnyObject>) -> usize {
    sender
        .and_then(|item| item.downcast_ref::<NSMenuItem>())
        .map_or(0, |item| item.tag().max(0) as usize)
}

/// The menu items and controls the owner updates. The status item itself is retained by the bar.
pub struct Menu {
    pub toggle: Retained<NSMenuItem>,
    pub slider: Retained<NSSlider>,
    pub slider_label: Retained<NSTextField>,
    pub privacy: Retained<NSMenuItem>,
    pub pack_item: Retained<NSMenuItem>,
    pub pack_menu_item: Retained<NSMenuItem>,
    pub download_menu_item: Retained<NSMenuItem>,
    pub update_item: Retained<NSMenuItem>,
}

pub(crate) fn item(
    mtm: MainThreadMarker,
    title: &str,
    action: Option<Sel>,
    key: &str,
    target: &MenuTarget,
) -> Retained<NSMenuItem> {
    let title = NSString::from_str(title);
    let key = NSString::from_str(key);
    // SAFETY: `initWithTitle:action:keyEquivalent:` on a freshly allocated NSMenuItem. The action
    // selector is one this menu's `MenuTarget` implements.
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &title, action, &key)
    };
    // SAFETY: the target is the `MenuTarget` the owner keeps alive for the whole run.
    unsafe { item.setTarget(Some(target)) };
    item
}

/// Adds `child` to `parent`.
fn add(parent: &NSMenu, child: &NSMenuItem) {
    parent.addItem(child);
}

fn separator(mtm: MainThreadMarker) -> Retained<NSMenuItem> {
    NSMenuItem::separatorItem(mtm)
}

/// The volume row: "volume" label, slider and the percentage, in a 240 × 26 view.
fn volume_item(
    mtm: MainThreadMarker,
    target: &MenuTarget,
    slider: &NSSlider,
    label: &NSTextField,
) -> Retained<NSMenuItem> {
    let item = item(mtm, "Volume", None, "", target);
    let view = NSView::initWithFrame(
        NSView::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(240.0, 26.0)),
    );
    let title = theme::label(mtm, "volume", &theme::dim(), 12.0, false);
    title.setFrame(NSRect::new(
        NSPoint::new(16.0, 5.0),
        NSSize::new(60.0, 16.0),
    ));
    slider.setFrame(NSRect::new(
        NSPoint::new(80.0, 0.0),
        NSSize::new(124.0, 26.0),
    ));
    // SAFETY: the target is the `MenuTarget` the owner keeps alive; `sliderMoved:` is implemented there.
    unsafe {
        slider.setTarget(Some(target));
        slider.setAction(Some(sel!(sliderMoved:)));
    }
    label.setFrame(NSRect::new(
        NSPoint::new(206.0, 5.0),
        NSSize::new(28.0, 16.0),
    ));
    label.setAlignment(NSTextAlignment::Right);
    view.addSubview(&title);
    view.addSubview(slider);
    view.addSubview(label);
    item.setView(Some(&view));
    item
}

/// Installs the main menu bar with one "Klacko" item: Settings, Hide, Quit.
/// Hide goes through the responder chain (nil target), as `#selector(NSApplication.hide(_:))` does.
pub fn install_main_menu(mtm: MainThreadMarker, target: &MenuTarget) {
    let app_menu = NSMenu::new(mtm);
    add(
        &app_menu,
        &item(mtm, "Settings…", Some(sel!(openSettings:)), ",", target),
    );
    app_menu.addItem(&NSMenuItem::separatorItem(mtm));
    let title = NSString::from_str("Hide Klacko");
    let key = NSString::from_str("h");
    // SAFETY: `initWithTitle:action:keyEquivalent:` on a freshly allocated NSMenuItem. `hide:` is
    // implemented by NSApplication, reached through the responder chain (no explicit target).
    let hide = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &title,
            Some(sel!(hide:)),
            &key,
        )
    };
    add(&app_menu, &hide);
    app_menu.addItem(&NSMenuItem::separatorItem(mtm));
    add(
        &app_menu,
        &item(mtm, "Quit Klacko", Some(sel!(quit:)), "q", target),
    );

    let app_item = item(mtm, "Klacko", None, "", target);
    app_item.setSubmenu(Some(&app_menu));
    let main_menu = NSMenu::new(mtm);
    add(&main_menu, &app_item);
    NSApplication::sharedApplication(mtm).setMainMenu(Some(&main_menu));
}

/// Builds the status item and its menu, with `target` as every action's target.
pub fn build(mtm: MainThreadMarker, target: &MenuTarget) -> Menu {
    let slider = theme::square_slider(mtm);
    let slider_label = theme::label(mtm, "", &theme::dim(), 12.0, false);

    let toggle = item(
        mtm,
        "Typing sound: On",
        Some(sel!(toggleSound:)),
        "",
        target,
    );
    let volume = volume_item(mtm, target, &slider, &slider_label);
    let pack_menu_item = item(mtm, "Sound pack", None, "", target);
    let download_menu_item = item(mtm, "Download a pack", None, "", target);
    let folder = item(
        mtm,
        "Open sounds folder",
        Some(sel!(openSoundsFolder:)),
        "",
        target,
    );
    let about = item(mtm, "About Klacko", Some(sel!(showAbout:)), "", target);
    let privacy = item(
        mtm,
        "Accessibility permission needed — open Settings…",
        Some(sel!(openPrivacy:)),
        "",
        target,
    );
    let pack_item = item(
        mtm,
        "No sound pack — open Settings…",
        Some(sel!(openSettings:)),
        "",
        target,
    );
    let settings = item(mtm, "Settings…", Some(sel!(openSettings:)), ",", target);
    let update_item = item(
        mtm,
        "Check for updates",
        Some(sel!(updatePressed:)),
        "",
        target,
    );
    let quit = item(mtm, "Quit Klacko", Some(sel!(quit:)), "q", target);

    let menu = NSMenu::new(mtm);
    menu.setDelegate(Some(ProtocolObject::from_ref(target)));
    let separator_top = separator(mtm);
    let separator_bottom = separator(mtm);
    for child in [
        &*toggle,
        &*volume,
        &*separator_top,
        &*pack_menu_item,
        &*download_menu_item,
        &*folder,
        &*about,
        &*separator_bottom,
        &*privacy,
        &*pack_item,
        &*settings,
        &*update_item,
        &*quit,
    ] {
        add(&menu, child);
    }

    // -2 is NSSquareStatusItemLength.
    let status_item = NSStatusBar::systemStatusBar().statusItemWithLength(-2.0);
    if let Some(button) = status_item.button(mtm) {
        button.setImage(Some(&icon()));
    }
    status_item.setMenu(Some(&menu));
    // The status bar retains its items; the `Menu` keeps the controls the owner updates.
    std::mem::forget(status_item);

    Menu {
        toggle,
        slider,
        slider_label,
        privacy,
        pack_item,
        pack_menu_item,
        download_menu_item,
        update_item,
    }
}

/// The 18 pt template icon: two keys (the pressed one filled) above a space bar with a cursor.
pub fn icon() -> Retained<NSImage> {
    let handler = block2::RcBlock::new(|_rect: NSRect| {
        draw_icon();
        Bool::YES
    });
    let image =
        NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(18.0, 18.0), false, &handler);
    image.setTemplate(true);
    image
}

fn draw_icon() {
    let pen = NSBezierPath::bezierPath();
    pen.setLineWidth(1.5);
    for x in [1.0, 12.5] {
        pen.appendBezierPathWithRect(NSRect::new(NSPoint::new(x, 10.5), NSSize::new(4.5, 4.5)));
    }
    pen.appendBezierPathWithRect(NSRect::new(NSPoint::new(1.0, 2.5), NSSize::new(16.0, 4.5)));
    NSColor::blackColor().setStroke();
    pen.stroke();
    NSColor::blackColor().setFill();
    NSBezierPath::fillRect(NSRect::new(NSPoint::new(6.75, 10.5), NSSize::new(4.5, 4.5)));
    NSBezierPath::fillRect(NSRect::new(NSPoint::new(13.0, 3.75), NSSize::new(2.0, 2.0)));
}

/// Makes the target object for the menu, its timer and the app delegate role.
pub fn target(mtm: MainThreadMarker) -> Retained<MenuTarget> {
    // SAFETY: `init` on an allocated MenuTarget; the class has no ivars.
    unsafe { msg_send![MenuTarget::alloc(mtm), init] }
}

#[cfg(test)]
mod tests {
    use super::MenuTarget;
    use objc2::{ClassType, sel};

    /// Every selector the menu, its timer, the app delegate and the notification centre send to
    /// the target must be implemented by it.
    #[test]
    fn menu_target_implements_every_selector_it_is_sent() {
        let class = MenuTarget::class();
        for selector in [
            sel!(applicationDidFinishLaunching:),
            sel!(applicationShouldHandleReopen:hasVisibleWindows:),
            sel!(menuNeedsUpdate:),
            sel!(showSettings:),
            sel!(tick:),
            sel!(toggleSound:),
            sel!(sliderMoved:),
            sel!(packChosen:),
            sel!(menuDownloadChosen:),
            sel!(drainOutbox:),
            sel!(openSoundsFolder:),
            sel!(showAbout:),
            sel!(openSettings:),
            sel!(openPrivacy:),
            sel!(updatePressed:),
            sel!(quit:),
        ] {
            assert!(class.responds_to(selector), "{selector:?}");
        }
    }
}
