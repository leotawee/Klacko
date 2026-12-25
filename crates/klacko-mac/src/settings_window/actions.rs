//! Control actions: one `ActionTarget` that forwards every control to the owner's handler, and the
//! close observer that stops the logo typing. The `@objc` side of `SettingsWindowController`.

use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::NSControl;
use objc2_foundation::NSObject;

use super::anim::{self, TYPING};

/// Every control action the settings window can send to its owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Enable,
    Slider,
    Pack,
    More,
    Login,
    Privacy,
    Reveal,
    Folder,
    Info,
    Close,
    Quit,
    UpdatePressed,
}

type ActHandler = Option<Box<dyn Fn(Act)>>;

thread_local! {
    static HANDLER: RefCell<ActHandler> = const { RefCell::new(None) };
}

/// Installs the owner's handler. Actions arrive on the main thread.
pub fn set_handler(handler: Box<dyn Fn(Act)>) {
    HANDLER.with(|h| *h.borrow_mut() = Some(handler));
}

fn send(act: Act) {
    HANDLER.with(|h| {
        if let Some(handler) = h.borrow().as_ref() {
            handler(act);
        }
    });
}

define_class!(
    // SAFETY: NSObject subclass with no ivars; each method only forwards to `send` or `anim`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    pub struct ActionTarget;

    impl ActionTarget {
        #[unsafe(method(enableChanged:))]
        fn enable_changed(&self, _sender: Option<&AnyObject>) {
            send(Act::Enable);
        }

        #[unsafe(method(sliderMoved:))]
        fn slider_moved(&self, _sender: Option<&AnyObject>) {
            send(Act::Slider);
        }

        #[unsafe(method(packChanged:))]
        fn pack_changed(&self, _sender: Option<&AnyObject>) {
            send(Act::Pack);
        }

        #[unsafe(method(downloadChosen:))]
        fn download_chosen(&self, _sender: Option<&AnyObject>) {
            send(Act::More);
        }

        #[unsafe(method(loginChanged:))]
        fn login_changed(&self, _sender: Option<&AnyObject>) {
            send(Act::Login);
        }

        #[unsafe(method(openPrivacy:))]
        fn open_privacy(&self, _sender: Option<&AnyObject>) {
            send(Act::Privacy);
        }

        #[unsafe(method(revealThock:))]
        fn reveal_thock(&self, _sender: Option<&AnyObject>) {
            send(Act::Reveal);
        }

        #[unsafe(method(showFolder:))]
        fn show_folder(&self, _sender: Option<&AnyObject>) {
            send(Act::Folder);
        }

        #[unsafe(method(showInfo:))]
        fn show_info(&self, _sender: Option<&AnyObject>) {
            send(Act::Info);
        }

        #[unsafe(method(closePanel:))]
        fn close_panel(&self, _sender: Option<&AnyObject>) {
            send(Act::Close);
        }

        #[unsafe(method(quit:))]
        fn quit(&self, _sender: Option<&AnyObject>) {
            send(Act::Quit);
        }

        #[unsafe(method(updatePressed:))]
        fn update_pressed(&self, _sender: Option<&AnyObject>) {
            send(Act::UpdatePressed);
        }

        #[unsafe(method(spinTick:))]
        fn spin_tick(&self, _timer: Option<&AnyObject>) {
            anim::step(&anim::SPIN);
        }

        #[unsafe(method(logoStep:))]
        fn logo_step(&self, _timer: Option<&AnyObject>) {
            anim::step(&TYPING);
        }

        /// `NSWindowWillCloseNotification`: the logo stops typing when the window closes.
        #[unsafe(method(windowClosed:))]
        fn window_closed(&self, _note: Option<&AnyObject>) {
            anim::stop(&TYPING);
        }
    }
);

impl ActionTarget {
    /// A new target on the main thread.
    pub fn create(mtm: MainThreadMarker) -> Retained<ActionTarget> {
        // SAFETY: `init` on a freshly allocated NSObject subclass with no ivars, on the main thread.
        unsafe { msg_send![ActionTarget::alloc(mtm), init] }
    }
}

/// Points a control's target and action at the shared `ActionTarget`.
pub(super) fn wire(control: &NSControl, target: &ActionTarget, action: Sel) {
    let target: &AnyObject = target;
    // SAFETY: the control keeps its target weakly, and the target lives as long as the settings window.
    unsafe {
        control.setTarget(Some(target));
        control.setAction(Some(action));
    }
}
