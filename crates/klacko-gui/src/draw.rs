//! Cairo painting for the settings window. Everything is drawn by hand, so the look is fixed
//! and independent of the GTK theme.

use crate::State;
use gtk::cairo::{self, Context, FontSlant, FontWeight, ImageSurface, LineCap, LineJoin};

pub const WIN_W: f64 = 420.0;
pub const PAD: f64 = 24.0;

const MONO: &str = "DejaVu Sans Mono";
const FG: f64 = 1.0;
const DIM: f64 = 0.55;
const LINE: f64 = 0.25;
const EDGE: f64 = 0.4;
const NOTICE_W: f64 = 372.0;
/// Baselines of rows 0..=6 before the notice offset is applied.
const ROWS: [f64; 7] = [130.0, 157.0, 186.0, 215.0, 251.0, 295.0, 325.0];
const LOGO_ORDER: [usize; 8] = [2, 0, 4, 1, 5, 3, 2, 1];

thread_local! {
    /// Scratch context used only for text measurement, so layout never needs the window.
    static SCRATCH: Context = Context::new(
        ImageSurface::create(cairo::Format::ARgb32, 1, 1).expect("scratch surface"),
    ).expect("scratch context");
}

#[derive(Clone, Copy, Default)]
struct Ext {
    adv: f64,
    yb: f64,
    h: f64,
}

fn select(cr: &Context, size: f64, bold: bool) {
    let weight = if bold {
        FontWeight::Bold
    } else {
        FontWeight::Normal
    };
    cr.select_font_face(MONO, FontSlant::Normal, weight);
    cr.set_font_size(size);
}

fn ext(cr: &Context, s: &str, size: f64, bold: bool) -> Ext {
    select(cr, size, bold);
    cr.text_extents(s)
        .map(|e| Ext {
            adv: e.x_advance(),
            yb: e.y_bearing(),
            h: e.height(),
        })
        .unwrap_or_default()
}

/// Advance width of `text` at `size`, measured on the scratch context.
pub fn measure(text: &str, size: f64, bold: bool) -> f64 {
    SCRATCH.with(|cr| ext(cr, text, size, bold).adv)
}

/// Greedy word wrap of a notice into lines no wider than `NOTICE_W` at 12px.
pub fn wrap_notice(text: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    let mut col = 0.0;
    for w in text.split(' ').filter(|w| !w.is_empty()) {
        let ww = measure(w, 12.0, false);
        let next = if col > 0.0 {
            col + measure(" ", 12.0, false) + ww
        } else {
            ww
        };
        if next > NOTICE_W && col > 0.0 {
            lines.push(std::mem::take(&mut cur));
            cur.push_str(w);
            col = ww;
        } else {
            if col > 0.0 {
                cur.push(' ');
            }
            cur.push_str(w);
            col = next;
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

/// Extra window height needed by the notice block.
pub fn notice_extra(lines: usize) -> i32 {
    if lines > 0 {
        22 + (lines as i32 - 1) * 18
    } else {
        0
    }
}

pub fn row_y(row: usize, extra: i32) -> f64 {
    ROWS[row] + if row >= 5 { f64::from(extra) } else { 0.0 }
}

pub fn buttons_y(extra: i32) -> f64 {
    360.0 + f64::from(extra)
}

pub fn sep2_y(extra: i32) -> f64 {
    273.0 + f64::from(extra)
}

pub fn button_w(title: &str) -> f64 {
    (measure(title, 12.0, false) + 18.0).max(28.0)
}

pub fn more_box() -> (f64, f64) {
    (
        120.0,
        measure("download a monkeytype pack", 12.0, false) + 30.0,
    )
}

pub fn pack_box(pack_shown: &str) -> (f64, f64) {
    let label = if pack_shown.is_empty() {
        "sound pack"
    } else {
        pack_shown
    };
    (120.0, measure(label, 12.0, false) + 30.0)
}

pub fn update_title(newest: &str, updating: bool) -> String {
    if updating {
        "downloading...".to_string()
    } else if !newest.is_empty() {
        format!("update to {newest}")
    } else {
        "check for updates".to_string()
    }
}

/// (x0, x1, y) of the volume track.
pub fn slider_track(extra: i32) -> (f64, f64, f64) {
    (120.0, 340.0, row_y(2, extra))
}

pub fn volume_from_x(x: f64) -> i32 {
    let t = (x - 120.0) / (340.0 - 120.0);
    if t < 0.0 {
        0
    } else if t > 1.0 {
        100
    } else {
        (t * 100.0 + 0.5) as i32
    }
}

pub fn in_rect(px: f64, py: f64, x: f64, y: f64, w: f64, h: f64) -> bool {
    px >= x && px <= x + w && py >= y && py <= y + h
}

struct Txt<'a> {
    s: &'a str,
    size: f64,
    bold: bool,
    bright: bool,
    right: Option<f64>,
}

fn text_at(cr: &Context, x: f64, yc: f64, t: &Txt) {
    let e = ext(cr, t.s, t.size, t.bold);
    cr.set_source_rgb(
        if t.bright { FG } else { DIM },
        if t.bright { FG } else { DIM },
        if t.bright { FG } else { DIM },
    );
    let px = t.right.map_or(x, |r| r - e.adv);
    cr.move_to(px, yc - e.yb - e.h / 2.0);
    // ext() left the font selected for this text, so show_text uses the same face.
    cr.show_text(t.s).ok();
}

fn frame_box(cr: &Context, x: f64, y: f64, w: f64, h: f64, invert: bool) {
    cr.set_line_width(1.0);
    cr.rectangle(x + 0.5, y + 0.5, w, h);
    if invert {
        cr.set_source_rgb(FG, FG, FG);
        cr.fill_preserve().ok();
        cr.set_source_rgb(FG, FG, FG);
        cr.stroke().ok();
    } else {
        cr.set_source_rgb(EDGE, EDGE, EDGE);
        cr.stroke().ok();
    }
}

fn glyph_button(cr: &Context, x: f64, y: f64, glyph: &str, hovered: bool) {
    frame_box(cr, x, y, 28.0, 24.0, hovered);
    let e = ext(cr, glyph, 12.0, false);
    if hovered {
        cr.set_source_rgb(0.0, 0.0, 0.0);
    } else {
        cr.set_source_rgb(FG, FG, FG);
    }
    cr.move_to(x + 14.0 - e.adv / 2.0, y + 12.0 - e.yb - e.h / 2.0);
    cr.show_text(glyph).ok();
}

fn draw_check(cr: &Context, x: f64, y: f64, checked: bool) {
    cr.set_line_width(1.0);
    cr.rectangle(x + 0.5, y + 0.5, 13.0, 13.0);
    cr.set_source_rgb(FG, FG, FG);
    cr.stroke().ok();
    if checked {
        cr.move_to(x + 3.5, y + 3.5);
        cr.line_to(x + 10.5, y + 10.5);
        cr.move_to(x + 10.5, y + 3.5);
        cr.line_to(x + 3.5, y + 10.5);
        cr.stroke().ok();
    }
}

fn draw_popup(cr: &Context, x: f64, w: f64, yc: f64, title: &str) {
    frame_box(cr, x, yc - 12.0, w, 24.0, false);
    text_at(
        cr,
        x + 9.0,
        yc,
        &Txt {
            s: title,
            size: 12.0,
            bold: false,
            bright: true,
            right: None,
        },
    );
    let ax = x + w - 12.5;
    let ay = yc;
    cr.set_source_rgb(FG, FG, FG);
    cr.set_line_width(1.4);
    cr.set_line_cap(LineCap::Round);
    cr.set_line_join(LineJoin::Round);
    cr.move_to(ax - 3.5, ay - 2.0);
    cr.line_to(ax, ay + 2.0);
    cr.line_to(ax + 3.5, ay - 2.0);
    cr.stroke().ok();
}

fn draw_button(
    cr: &Context,
    anchor: f64,
    yc: f64,
    title: &str,
    right: bool,
    active: bool,
    hovered: bool,
) {
    let padded = format!(" {title} ");
    let w = button_w(title);
    let x = if right { anchor - w } else { anchor };
    let lit = active && hovered;
    frame_box(cr, x, yc - 12.0, w, 24.0, lit);
    let e = ext(cr, &padded, 12.0, false);
    let c = if lit {
        0.0
    } else if !active {
        DIM
    } else {
        FG
    };
    cr.set_source_rgb(c, c, c);
    cr.move_to(x + (w - e.adv) / 2.0, yc - e.yb - e.h / 2.0);
    cr.show_text(&padded).ok();
}

/// Pixel-art logo. `tick` drives the key-press animation and the blinking cursor.
fn draw_logo(cr: &Context, tick: u32) {
    let pressed = LOGO_ORDER[tick as usize % 8];
    let cursor = tick.is_multiple_of(2);
    let (x0, y0, cw, rh) = (27.0, 20.3, 7.9, 16.4);
    let bx = |i: usize| x0 + (i as f64 + 0.5) * cw;
    let by = |j: usize| y0 + (j as f64 + 0.5) * rh;

    cr.set_source_rgb(FG, FG, FG);
    cr.set_line_width(1.0);
    for j in [0usize, 2, 4] {
        cr.move_to(bx(0), by(j) + 0.5);
        cr.line_to(bx(15), by(j) + 0.5);
        cr.stroke().ok();
    }
    for k in [0usize, 3, 6, 9, 12, 15] {
        let stop = if matches!(k, 0 | 3 | 15) {
            by(4)
        } else {
            by(2)
        };
        let x = bx(k) + 0.5;
        cr.move_to(x, by(0));
        cr.line_to(x, stop);
        cr.stroke().ok();
    }
    if pressed < 5 {
        let l = bx(pressed * 3) + 0.5 * cw;
        let r = bx(pressed * 3 + 3) - 0.5 * cw;
        cr.rectangle(l, by(1) - rh / 2.0 + 1.5, r - l, rh - 3.0);
    } else {
        let l = bx(0) + 0.5 * cw;
        let r = bx(3) - 0.5 * cw;
        cr.rectangle(l, by(3) - rh / 2.0 + 1.5, r - l, rh - 3.0);
    }
    cr.fill().ok();
    if cursor {
        cr.rectangle(
            x0 + 9.0 * cw + 1.0,
            by(3) - rh / 2.0 + 2.0,
            cw * 0.45,
            rh - 4.0,
        );
        cr.fill().ok();
    }
}

fn separator(cr: &Context, y: f64) {
    cr.set_source_rgb(LINE, LINE, LINE);
    cr.set_line_width(1.0);
    cr.move_to(PAD, y);
    cr.line_to(WIN_W - PAD, y);
    cr.stroke().ok();
}

/// Paint the whole settings window from `s`.
pub fn paint(cr: &Context, s: &State) {
    let e = s.notice_extra;
    cr.set_source_rgb(0.0, 0.0, 0.0);
    cr.paint().ok();

    draw_logo(cr, s.logo_tick);
    text_at(
        cr,
        173.0,
        47.0,
        &Txt {
            s: "Klacko",
            size: 20.0,
            bold: true,
            bright: true,
            right: None,
        },
    );
    text_at(
        cr,
        173.0,
        83.0,
        &Txt {
            s: "typing sound · monkeytype style",
            size: 11.0,
            bold: false,
            bright: false,
            right: None,
        },
    );

    glyph_button(cr, WIN_W - 14.0 - 28.0, 14.0, "x", s.hover_close);
    glyph_button(
        cr,
        WIN_W - 14.0 - 28.0 - 8.0 - 28.0,
        14.0,
        "i",
        s.hover_info,
    );

    separator(cr, 107.5);

    let mark = if !s.enabled {
        "[ ]"
    } else if s.npacks == 0 {
        "[!]"
    } else if !s.running {
        "[.]"
    } else {
        "[x]"
    };
    let what = if !s.enabled {
        "off"
    } else if s.npacks == 0 {
        "no sound pack - download one below"
    } else if !s.running {
        "starting..."
    } else {
        "running"
    };
    let bold_mark = true;
    text_at(
        cr,
        PAD,
        row_y(0, e),
        &Txt {
            s: mark,
            size: 13.0,
            bold: bold_mark,
            bright: true,
            right: None,
        },
    );
    text_at(
        cr,
        PAD + measure(mark, 13.0, bold_mark) + 8.0,
        row_y(0, e),
        &Txt {
            s: what,
            size: 12.0,
            bold: false,
            bright: false,
            right: None,
        },
    );

    draw_check(cr, PAD, row_y(1, e) - 7.0, s.enabled);
    text_at(
        cr,
        PAD + 22.0,
        row_y(1, e),
        &Txt {
            s: "play sound when i type",
            size: 12.0,
            bold: false,
            bright: true,
            right: None,
        },
    );

    let (x0, x1, vy) = slider_track(e);
    text_at(
        cr,
        0.0,
        vy,
        &Txt {
            s: "volume",
            size: 12.0,
            bold: false,
            bright: false,
            right: Some(PAD + 84.0),
        },
    );
    cr.set_source_rgb(LINE, LINE, LINE);
    cr.set_line_width(2.0);
    cr.move_to(x0, vy + 0.5);
    cr.line_to(x1, vy + 0.5);
    cr.stroke().ok();
    let shown = if s.volume_drag >= 0 {
        s.volume_drag
    } else {
        s.volume
    };
    let f = f64::from(shown);
    cr.set_source_rgb(FG, FG, FG);
    cr.move_to(x0, vy + 1.0);
    cr.line_to(x0 + (x1 - x0) * f / 100.0, vy + 1.0);
    cr.set_line_width(2.0);
    cr.stroke().ok();
    let knob = x0 + (x1 - x0) * f / 100.0;
    cr.rectangle(knob - 6.0, vy - 6.0, 12.0, 12.0);
    cr.fill().ok();
    text_at(
        cr,
        0.0,
        vy,
        &Txt {
            s: &format!("{shown}%"),
            size: 12.0,
            bold: false,
            bright: false,
            right: Some(WIN_W - PAD),
        },
    );

    text_at(
        cr,
        0.0,
        row_y(3, e),
        &Txt {
            s: "sound pack",
            size: 12.0,
            bold: false,
            bright: false,
            right: Some(PAD + 84.0),
        },
    );
    let (px, pw) = pack_box(&s.pack_shown);
    let pack_label = if s.pack_shown.is_empty() {
        "sound pack"
    } else {
        &s.pack_shown
    };
    draw_popup(cr, px, pw, row_y(3, e), pack_label);

    text_at(
        cr,
        0.0,
        row_y(4, e),
        &Txt {
            s: "get more",
            size: 12.0,
            bold: false,
            bright: false,
            right: Some(PAD + 84.0),
        },
    );
    let (mx, mw) = more_box();
    draw_popup(cr, mx, mw, row_y(4, e), "download a monkeytype pack");
    if s.downloading || s.updating {
        let sx = mx + mw + 14.0;
        let sy = row_y(4, e);
        let a = f64::from(s.spin) * 0.7;
        cr.set_source_rgb(FG, FG, FG);
        cr.set_line_width(2.0);
        cr.arc(sx, sy, 6.0, a, a + 4.2);
        cr.stroke().ok();
    }

    if !s.notice_lines.is_empty() {
        let mut top = 284.0;
        for line in &s.notice_lines {
            text_at(
                cr,
                PAD,
                top,
                &Txt {
                    s: line,
                    size: 12.0,
                    bold: false,
                    bright: false,
                    right: None,
                },
            );
            top += 18.0;
        }
    }

    // Inherits the line width set for the popup chevron, as in C.
    let sy = sep2_y(e) + 0.5;
    cr.set_source_rgb(LINE, LINE, LINE);
    cr.move_to(PAD, sy);
    cr.line_to(WIN_W - PAD, sy);
    cr.stroke().ok();

    draw_check(cr, PAD, row_y(5, e) - 7.0, s.login_on);
    text_at(
        cr,
        PAD + 22.0,
        row_y(5, e),
        &Txt {
            s: "start Klacko at login",
            size: 12.0,
            bold: false,
            bright: true,
            right: None,
        },
    );

    text_at(
        cr,
        PAD,
        row_y(6, e),
        &Txt {
            s: &format!("version {}", crate::VERSION),
            size: 12.0,
            bold: false,
            bright: false,
            right: None,
        },
    );
    let title = update_title(&s.newest, s.updating);
    draw_button(
        cr,
        WIN_W - PAD,
        row_y(6, e),
        &title,
        true,
        !s.updating,
        false,
    );

    draw_button(
        cr,
        PAD,
        buttons_y(e),
        "show sounds folder",
        false,
        true,
        false,
    );
    draw_button(
        cr,
        WIN_W - PAD,
        buttons_y(e),
        "quit Klacko",
        true,
        true,
        false,
    );
}
