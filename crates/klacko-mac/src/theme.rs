//! Terminal brutalist look shared by every window: black, white and one grey.
//! Monospace, ASCII marks, nothing rounded. The square slider, the frames and the keyboard logo
//! live here too.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, MainThreadOnly, class, define_class, msg_send};
use objc2_app_kit::{
    NSBezierPath, NSButton, NSColor, NSFont, NSFontAttributeName, NSForegroundColorAttributeName,
    NSImage, NSParagraphStyleAttributeName, NSPopUpButton, NSSliderCell, NSTextField, NSView,
};
use objc2_foundation::{NSMutableAttributedString, NSPoint, NSRange, NSRect, NSSize, NSString};

/// `NSFontWeightRegular` and `NSFontWeightBold` as plain values (AppKit uses CGFloat weights).
const WEIGHT_REGULAR: f64 = 0.0;
const WEIGHT_BOLD: f64 = 0.4;
/// The square slider knob is 12 pt on a 2 pt track.
const KNOB_SIDE: f64 = 12.0;
const TRACK_HEIGHT: f64 = 2.0;

pub fn bg() -> Retained<NSColor> {
    NSColor::blackColor()
}

pub fn fg() -> Retained<NSColor> {
    NSColor::whiteColor()
}

pub fn dim() -> Retained<NSColor> {
    NSColor::colorWithWhite_alpha(0.55, 1.0)
}

pub fn line() -> Retained<NSColor> {
    NSColor::colorWithWhite_alpha(0.25, 1.0)
}

/// Control outlines: 3:1 against black.
pub fn edge() -> Retained<NSColor> {
    NSColor::colorWithWhite_alpha(0.4, 1.0)
}

/// JetBrains Mono when installed, the system monospace otherwise. Both draw box lines.
pub fn mono(size: f64, bold: bool) -> Retained<NSFont> {
    let name = if bold {
        "JetBrainsMono-Bold"
    } else {
        "JetBrainsMono-Regular"
    };
    if let Some(font) = NSFont::fontWithName_size(&NSString::from_str(name), size) {
        return font;
    }
    let weight = if bold { WEIGHT_BOLD } else { WEIGHT_REGULAR };
    NSFont::monospacedSystemFontOfSize_weight(size, weight)
}

pub fn label(
    mtm: MainThreadMarker,
    text: &str,
    color: &NSColor,
    size: f64,
    bold: bool,
) -> Retained<NSTextField> {
    let field = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    field.setFont(Some(&mono(size, bold)));
    field.setTextColor(Some(color));
    field
}

/// Sets a CALayer's border or background, which AppKit only exposes through the layer.
pub(crate) fn set_layer_color(view: &NSView, key: &str, color: &NSColor) {
    // SAFETY: `layer` and the CALayer setters are standard AppKit messages on a view we own;
    // the CGColor value stays alive for the call because `color` is borrowed for its duration.
    unsafe {
        let layer: Option<Retained<AnyObject>> = msg_send![view, layer];
        if let Some(layer) = layer {
            let cg = color.CGColor();
            match key {
                "border" => {
                    let _: () = msg_send![&*layer, setBorderColor: &*cg];
                }
                _ => {
                    let _: () = msg_send![&*layer, setBackgroundColor: &*cg];
                }
            }
        }
    }
}

/// A square outline from the layer: the bracket look shared by every control.
/// Padding is a space on each side of the monospace title.
fn frame(control: &NSButton) {
    control.setBordered(false);
    control.setWantsLayer(true);
    // SAFETY: borderWidth is a CALayer float property; setting it on our own layer is sound.
    unsafe {
        let layer: Option<Retained<AnyObject>> = msg_send![control, layer];
        if let Some(layer) = layer {
            let _: () = msg_send![&*layer, setBorderWidth: 1.0f64];
        }
    }
    set_layer_color(control, "border", &edge());
    control.setFont(Some(&mono(12.0, false)));
    control
        .heightAnchor()
        .constraintEqualToConstant(24.0)
        .setActive(true);
    control
        .widthAnchor()
        .constraintGreaterThanOrEqualToConstant(28.0)
        .setActive(true);
}

/// A popup button in the bracket look, with its menu in the same mono font.
pub fn popup(control: &NSPopUpButton) {
    frame(control);
    if let Some(menu) = control.menu() {
        // SAFETY: `NSMenu.font` is a plain property setter on the popup's own menu, on the main thread.
        unsafe { menu.setFont(Some(&mono(12.0, false))) };
    }
}

/// The one thing to do next: solid white, with black bold text.
pub fn primary(control: &NSButton) {
    set_layer_color(control, "background", &fg());
    set_layer_color(control, "border", &fg());
    let title = control.title();
    let text = NSMutableAttributedString::from_nsstring(&title);
    let range = NSRange::new(0, text.length());
    let font = mono(12.0, true);
    let font_obj: &AnyObject = &font;
    let bg = bg();
    let bg_obj: &AnyObject = &bg;
    // SAFETY: the attribute names are AppKit's own constants, and the values are the font and colour.
    unsafe {
        text.addAttribute_value_range(NSFontAttributeName, font_obj, range);
        text.addAttribute_value_range(NSForegroundColorAttributeName, bg_obj, range);
    }
    control.setAttributedTitle(&text);
}

/// The logo label: bold 13 pt mono in `fg`. Its lines take `set_keyboard_text` frames.
pub fn keyboard_label(mtm: MainThreadMarker, text: &str) -> Retained<NSTextField> {
    let field = NSTextField::labelWithString(&NSString::from_str(""), mtm);
    set_keyboard_text(&field, text);
    field
}

/// Writes one logo frame. Each line is exactly one glyph cell tall (`ceil(ascender - descender)`),
/// so the box-drawing rows touch.
pub fn set_keyboard_text(field: &NSTextField, text: &str) {
    let font = mono(13.0, true);
    let cell = font.ascender() - font.descender();
    // SAFETY: `NSMutableParagraphStyle` is an AppKit class with a default `new`, and the two line-height
    // setters take a CGFloat; the style is built and read on the main thread.
    let style: Retained<AnyObject> = unsafe { msg_send![class!(NSMutableParagraphStyle), new] };
    unsafe {
        let _: () = msg_send![&*style, setMinimumLineHeight: cell.ceil()];
        let _: () = msg_send![&*style, setMaximumLineHeight: cell.ceil()];
    }
    let attributed = NSMutableAttributedString::from_nsstring(&NSString::from_str(text));
    let range = NSRange::new(0, attributed.length());
    let font_obj: &AnyObject = &font;
    let fg = fg();
    let fg_obj: &AnyObject = &fg;
    let style_obj: &AnyObject = &style;
    // SAFETY: the attribute names are AppKit's own constants; the values are the font, colour and style.
    unsafe {
        attributed.addAttribute_value_range(NSFontAttributeName, font_obj, range);
        attributed.addAttribute_value_range(NSForegroundColorAttributeName, fg_obj, range);
        attributed.addAttribute_value_range(NSParagraphStyleAttributeName, style_obj, range);
    }
    field.setAttributedStringValue(&attributed);
}

pub fn button(mtm: MainThreadMarker, title: &str) -> Retained<NSButton> {
    let control = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str(&format!(" {title} ")),
            None,
            None,
            mtm,
        )
    };
    frame(&control);
    control
}

/// `[ ]` and `[x]` stand in for the checkbox's own box, which has rounded corners.
pub fn checkbox(mtm: MainThreadMarker, title: &str) -> Retained<NSButton> {
    // The leading space is the gap after the box.
    let control = unsafe {
        NSButton::checkboxWithTitle_target_action(
            &NSString::from_str(&format!(" {title}")),
            None,
            None,
            mtm,
        )
    };
    control.setImage(Some(&box_image(false)));
    control.setAlternateImage(Some(&box_image(true)));
    control.setFont(Some(&mono(12.0, false)));
    control
}

/// A 14 pt square outline, with an X when checked.
fn box_image(checked: bool) -> Retained<NSImage> {
    let handler = block2::RcBlock::new(move |_rect: NSRect| -> objc2::runtime::Bool {
        let pen = NSBezierPath::bezierPathWithRect(NSRect::new(
            NSPoint::new(1.5, 1.5),
            NSSize::new(11.0, 11.0),
        ));
        pen.setLineWidth(1.0);
        NSColor::blackColor().setStroke();
        pen.stroke();
        if checked {
            let cross = NSBezierPath::bezierPath();
            cross.moveToPoint(NSPoint::new(4.5, 4.5));
            cross.lineToPoint(NSPoint::new(9.5, 9.5));
            cross.moveToPoint(NSPoint::new(4.5, 9.5));
            cross.lineToPoint(NSPoint::new(9.5, 4.5));
            cross.stroke();
        }
        true.into()
    });
    let image =
        NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(14.0, 14.0), false, &handler);
    image.setTemplate(true);
    image
}

/// `SquareSliderCell`: a 2 pt track with a 12 pt square knob, range 0–100.
pub struct SliderCellIvars;

define_class!(
    // SAFETY: NSSliderCell has no subclassing requirements beyond overriding draw methods.
    #[unsafe(super(NSSliderCell))]
    #[thread_kind = MainThreadOnly]
    #[ivars = SliderCellIvars]
    pub struct SquareSliderCell;

    impl SquareSliderCell {
        #[unsafe(method(drawBarInside:flipped:))]
        fn draw_bar(&self, rect: NSRect, _flipped: bool) {
            let track = NSRect::new(
                NSPoint::new(rect.origin.x, rect.origin.y + rect.size.height / 2.0 - TRACK_HEIGHT / 2.0),
                NSSize::new(rect.size.width, TRACK_HEIGHT),
            );
            line().set();
            NSBezierPath::fillRect(track);
            fg().set();
            let filled = NSRect::new(track.origin, NSSize::new(track.size.width * self.ratio(), TRACK_HEIGHT));
            NSBezierPath::fillRect(filled);
        }

        #[unsafe(method(drawKnob:))]
        fn draw_knob(&self, knob: NSRect) {
            fg().set();
            let side = NSRect::new(
                NSPoint::new(knob.origin.x + knob.size.width / 2.0 - KNOB_SIDE / 2.0,
                             knob.origin.y + knob.size.height / 2.0 - KNOB_SIDE / 2.0),
                NSSize::new(KNOB_SIDE, KNOB_SIDE),
            );
            NSBezierPath::fillRect(side);
        }

        #[unsafe(method(knobRectFlipped:))]
        fn knob_rect(&self, flipped: bool) -> NSRect {
            let track: NSRect = self.barRectFlipped(flipped);
            let x = track.origin.x + (track.size.width - KNOB_SIDE) * self.ratio();
            let y = track.origin.y + track.size.height / 2.0 - KNOB_SIDE / 2.0;
            NSRect::new(NSPoint::new(x, y), NSSize::new(KNOB_SIDE, KNOB_SIDE))
        }
    }
);

impl SquareSliderCell {
    fn ratio(&self) -> f64 {
        let (value, min, max) = (self.doubleValue(), self.minValue(), self.maxValue());
        (value - min) / (max - min)
    }
}

pub fn square_slider(mtm: MainThreadMarker) -> Retained<objc2_app_kit::NSSlider> {
    let cell = SquareSliderCell::alloc(mtm).set_ivars(SliderCellIvars);
    // SAFETY: `init` on a freshly allocated NSSliderCell subclass with its ivars set.
    let cell: Retained<SquareSliderCell> = unsafe { msg_send![super(cell), init] };
    let slider = unsafe {
        objc2_app_kit::NSSlider::sliderWithValue_minValue_maxValue_target_action(
            40.0, 0.0, 100.0, None, None, mtm,
        )
    };
    slider.setCell(Some(&cell));
    // The custom cell replaces the slider's own, so the 0–100 range is set again on the slider.
    slider.setMinValue(0.0);
    slider.setMaxValue(100.0);
    slider.setContinuous(true);
    slider
}

/// The logo: a keyboard drawn in box-drawing characters. One key is down, the cursor blinks.
pub fn keyboard_text(pressed: usize, cursor: bool) -> String {
    let keys: Vec<&str> = (0..5)
        .map(|i| if i == pressed { "██" } else { "  " })
        .collect();
    let mut space = "           ".chars().collect::<Vec<char>>();
    if cursor {
        space[6] = '▌';
    }
    let space: String = space.into_iter().collect();
    [
        "┌──┬──┬──┬──┬──┐".to_string(),
        format!("│{}│", keys.join("│")),
        "├──┼──┼──┴──┴──┤".to_string(),
        format!("│{}│{}│", if pressed == 5 { "██" } else { "  " }, space),
        "└──┴───────────┘".to_string(),
    ]
    .join("\n")
}

/// The sequence the logo types by itself while Settings is on screen (every 0.14 s).
pub fn logo_frame(tick: usize) -> String {
    const SEQUENCE: [usize; 8] = [2, 0, 4, 1, 5, 3, 2, 1];
    keyboard_text(SEQUENCE[tick % 8], tick.is_multiple_of(2))
}
