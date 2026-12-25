//! Layout helpers for the settings rows: stacks, full-width rows, dividers and the 84 pt label row.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_app_kit::{NSLayoutAttribute, NSPopUpButton, NSStackView, NSTextAlignment, NSView};
use objc2_foundation::{NSArray, NSString};

use crate::theme;
use klacko_core::packs;

/// `NSStackView` with the given views, orientation and spacing.
pub(crate) fn stack(vertical: bool, views: &[&NSView], spacing: f64) -> Retained<NSStackView> {
    let array = NSArray::from_slice(views);
    let orientation: isize = if vertical { 1 } else { 0 };
    // SAFETY: `stackViewWithViews:` takes an NSArray of NSViews, and `setOrientation:` takes an
    // NSUserInterfaceLayoutOrientation (0 horizontal, 1 vertical); both run on the main thread.
    let stack: Retained<NSStackView> =
        unsafe { msg_send![class!(NSStackView), stackViewWithViews: &*array] };
    unsafe {
        let _: () = msg_send![&*stack, setOrientation: orientation];
    }
    stack.setSpacing(spacing);
    stack
}

/// Full width: no autoresizing masks and a minimum width of 360 pt.
pub(super) fn wide(row: &NSStackView) {
    row.setTranslatesAutoresizingMaskIntoConstraints(false);
    row.widthAnchor()
        .constraintGreaterThanOrEqualToConstant(360.0)
        .setActive(true);
}

/// The divider: an `NSBox` of type `.separator`, which AppKit draws as a separator line.
pub(super) fn separator() -> Retained<NSView> {
    // SAFETY: `NSBox` is an NSView subclass; the box is created with `new` on the main thread and its
    // type is set to `.separator` (2) before it is shown. The cast only narrows the static type.
    unsafe {
        let boxed: Retained<AnyObject> = msg_send![class!(NSBox), new];
        let _: () = msg_send![&*boxed, setBoxType: 2usize];
        Retained::cast_unchecked(boxed)
    }
}

/// `row(label, second, third?)`: an 84 pt right-aligned dim label, then the controls, centred.
pub(super) fn row(
    mtm: MainThreadMarker,
    label: &str,
    second: &NSView,
    third: Option<&NSView>,
) -> Retained<NSStackView> {
    let text = theme::label(mtm, label, &theme::dim(), 12.0, false);
    text.setAlignment(NSTextAlignment::Right);
    text.widthAnchor()
        .constraintEqualToConstant(84.0)
        .setActive(true);
    let mut views: Vec<&NSView> = vec![&text, second];
    if let Some(t) = third {
        views.push(t);
    }
    let row = stack(false, &views, 12.0);
    row.setAlignment(NSLayoutAttribute::CenterY);
    wide(&row);
    row
}

/// Fills the "get more" popup with the download entry and the online pack names.
pub(super) fn fill_more(popup: &NSPopUpButton) {
    popup.removeAllItems();
    popup.addItemWithTitle(&NSString::from_str("download a monkeytype pack"));
    for (_, name) in packs::ONLINE {
        popup.addItemWithTitle(&NSString::from_str(name));
    }
    popup.selectItemAtIndex(0);
}
