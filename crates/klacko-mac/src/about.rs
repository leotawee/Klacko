//! The [i] window: who made this, whose sounds these are, and where to ask for a removal.
//! Built as an ordinary floating panel; the caller centres and shows it.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, class, msg_send, sel};
use objc2_app_kit::{NSFloatingWindowLevel, NSLayoutAttribute, NSTextField, NSView};
use objc2_foundation::{NSEdgeInsets, NSSize, NSString};

use crate::settings::{self, Panel};
use crate::settings_window::stack;
use crate::theme;

const WIDTH: f64 = 340.0;

/// `CFBundleShortVersionString` of the running bundle, or "" when it is missing.
pub fn short_version() -> String {
    // SAFETY: `mainBundle` is a class message and `objectForInfoDictionaryKey:` takes an NSString;
    // The value is an NSString whenever the key is set, which the code below relies on.
    unsafe {
        let bundle: Retained<AnyObject> = msg_send![class!(NSBundle), mainBundle];
        let key = NSString::from_str("CFBundleShortVersionString");
        let value: Option<Retained<NSString>> =
            msg_send![&*bundle, objectForInfoDictionaryKey: &*key];
        value.map(|v| v.to_string()).unwrap_or_default()
    }
}

/// Builds the About panel: a 340 pt floating window, 12 pt text, and a close button.
/// The caller centres it and shows it.
pub fn panel(mtm: MainThreadMarker) -> Retained<Panel> {
    let version = short_version();
    let version_line = format!("Klacko {version}");
    // (text, bright); empty text is a spacer line.
    let lines: [(&str, bool); 11] = [
        (&version_line, true),
        ("made by leotawee", true),
        ("", false),
        ("sounds: monkeytype (GPL-3.0)", false),
        ("nk creams recorded by Glarses", false),
        ("not affiliated with monkeytype", false),
        ("", false),
        ("made for fun, with no harmful intent.", true),
        ("your keys are never stored or sent.", false),
        ("", false),
        ("want something removed?", false),
    ];
    let mut labels: Vec<Retained<NSTextField>> = lines
        .iter()
        .map(|(text, bright)| {
            let color = if *bright { theme::fg() } else { theme::dim() };
            theme::label(mtm, text, &color, 12.0, false)
        })
        .collect();
    labels.push(theme::label(
        mtm,
        "contact@meo.in.th",
        &theme::fg(),
        12.0,
        false,
    ));
    let close = theme::button(mtm, "close");

    let mut views: Vec<&NSView> = labels
        .iter()
        .map(|label| {
            let view: &NSView = label;
            view
        })
        .collect();
    let close_view: &NSView = &close;
    views.push(close_view);

    let content = stack(true, &views, 6.0);
    content.setAlignment(NSLayoutAttribute::Leading);
    content.setEdgeInsets(NSEdgeInsets {
        top: 24.0,
        left: 24.0,
        bottom: 24.0,
        right: 24.0,
    });
    content.setWantsLayer(true);
    // SAFETY: `layer` is the view's own CALayer, and `borderWidth` is a plain CGFloat property.
    unsafe {
        let layer: Option<Retained<AnyObject>> = msg_send![&*content, layer];
        if let Some(layer) = layer {
            // The 1 pt border separates the window from the black Settings window behind it.
            let _: () = msg_send![&*layer, setBorderWidth: 1.0f64];
        }
    }
    theme::set_layer_color(&content, "border", &theme::line());

    let panel = settings::new_panel(mtm, WIDTH, 0.0);
    panel.setTitle(&NSString::from_str("About Klacko"));
    panel.setLevel(NSFloatingWindowLevel);
    let content_view: &NSView = &content;
    panel.setContentView(Some(content_view));
    let fitting = content.fittingSize();
    panel.setContentSize(NSSize::new(WIDTH, fitting.height));
    // The close button targets the panel and its `close` action closes the window.
    let panel_target: &AnyObject = &panel;
    // SAFETY: the close button keeps its target weakly; the panel outlives the button it closes.
    unsafe {
        close.setTarget(Some(panel_target));
        close.setAction(Some(sel!(close)));
    }
    panel
}
