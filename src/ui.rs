//! Shared look & feel for the native UI: palette, egui style, painted buttons and small drawing helpers.
//! Mirrors the colour tokens and component styles of the original `styles.css`.

use eframe::egui::{
    self, Align, Color32, Context, CornerRadius, CursorIcon, FontId, Frame, Layout, Margin, Painter, Pos2, Response, RichText, Sense,
    Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};
use eframe::egui::text::LayoutJob;

/* ------------------------------------------------------------------ */
/* Colours                                                             */
/* ------------------------------------------------------------------ */

pub const fn c(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// Same colour, faded: all channels (including alpha) are multiplied by `a` (0..=1).
pub fn fade(color: Color32, a: f32) -> Color32 {
    color.gamma_multiply(a.clamp(0.0, 1.0))
}

/// Blend in straight (unmultiplied) sRGB: `t=0` → `a`, `t=1` → `b`.
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let (a, b) = (a.to_srgba_unmultiplied(), b.to_srgba_unmultiplied());
    let m = |i: usize| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgba_unmultiplied(m(0), m(1), m(2), m(3))
}

/// Parse `#rrggbb` (falls back to accent blue).
pub fn hex_color(s: &str) -> Color32 {
    let b = s.as_bytes();
    if b.len() == 7 && b[0] == b'#' {
        let p = |i: usize| u8::from_str_radix(std::str::from_utf8(&b[i..i + 2]).unwrap_or("00"), 16).unwrap_or(0);
        Color32::from_rgb(p(1), p(3), p(5))
    } else {
        c(0x4f9cff)
    }
}

pub fn hsl(h: f32, s: f32, l: f32) -> Color32 {
    let h = ((h % 360.0) + 360.0) % 360.0 / 360.0;
    let (s, l) = (s.clamp(0.0, 1.0), l.clamp(0.0, 1.0));
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let conv = |mut t: f32| -> f32 {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    let f = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(f(conv(h + 1.0 / 3.0)), f(conv(h)), f(conv(h - 1.0 / 3.0)))
}

#[derive(Clone, Copy)]
pub struct Pal {
    pub dark: bool,
    pub bg: Color32,
    pub surface: Color32,
    pub raised: Color32,
    pub line: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub live: Color32,
    pub on_live: Color32,
    pub ok: Color32,
    pub gift: Color32,
    pub danger: Color32,
}

pub const DARK: Pal = Pal {
    dark: true,
    bg: c(0x15171c),
    surface: c(0x1e2128),
    raised: c(0x2a2e37),
    line: c(0x2c3039),
    text: c(0xf1f3f7),
    muted: c(0xa0a8b6),
    accent: c(0x4f9cff),
    on_accent: c(0x06182e),
    live: c(0xff5a6a),
    on_live: c(0x2b0408),
    ok: c(0x4fd39a),
    gift: c(0xffbf47),
    danger: c(0xff8585),
};

pub const LIGHT: Pal = Pal {
    dark: false,
    bg: c(0xf3f5f9),
    surface: c(0xffffff),
    raised: c(0xe6eaf1),
    line: c(0xdde2ea),
    text: c(0x1a1e27),
    muted: c(0x5c6575),
    accent: c(0x1f6fe0),
    on_accent: c(0xffffff),
    live: c(0xdc2440),
    on_live: c(0xffffff),
    ok: c(0x0f7d4e),
    gift: c(0x8f5a00),
    danger: c(0xc22638),
};

pub fn pal(dark: bool) -> &'static Pal {
    if dark { &DARK } else { &LIGHT }
}

/// Palette of the style currently installed on `ui`.
pub fn upal(ui: &Ui) -> &'static Pal {
    pal(ui.visuals().dark_mode)
}

pub fn cpal(ctx: &Context) -> &'static Pal {
    pal(ctx.style().visuals.dark_mode)
}

/// Install fonts, spacing and widget visuals for the chosen theme. `font_px` is the user's chat font size.
pub fn apply_style(ctx: &Context, dark: bool, font_px: f32) {
    let p = pal(dark);
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (egui::TextStyle::Small, FontId::proportional((font_px - 2.0).max(9.0))),
            (egui::TextStyle::Body, FontId::proportional(font_px)),
            (egui::TextStyle::Button, FontId::proportional(font_px)),
            (egui::TextStyle::Heading, FontId::proportional(font_px + 5.0)),
            (egui::TextStyle::Monospace, FontId::monospace(11.0)),
        ]
        .into();
        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.spacing.button_padding = vec2(10.0, 5.0);
        style.spacing.interact_size = vec2(36.0, 28.0);
        style.spacing.indent = 14.0;

        let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        v.dark_mode = dark;
        v.override_text_color = None;
        v.panel_fill = Color32::TRANSPARENT;
        v.window_fill = p.surface;
        v.window_stroke = Stroke::new(1.0, p.line);
        v.window_corner_radius = CornerRadius::same(12);
        v.menu_corner_radius = CornerRadius::same(10);
        v.extreme_bg_color = p.bg;
        v.faint_bg_color = p.bg;
        v.code_bg_color = p.raised;
        v.hyperlink_color = p.accent;
        v.warn_fg_color = p.gift;
        v.error_fg_color = p.danger;
        v.selection.bg_fill = fade(p.accent, 0.35);
        v.selection.stroke = Stroke::NONE;
        v.widgets.noninteractive.bg_fill = p.surface;
        v.widgets.noninteractive.weak_bg_fill = p.surface;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
        v.widgets.noninteractive.corner_radius = CornerRadius::same(10);
        v.widgets.inactive.bg_fill = p.raised;
        v.widgets.inactive.weak_bg_fill = p.raised;
        v.widgets.inactive.bg_stroke = Stroke::NONE;
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text);
        v.widgets.inactive.corner_radius = CornerRadius::same(10);
        v.widgets.hovered.bg_fill = mix(p.raised, p.text, 0.08);
        v.widgets.hovered.weak_bg_fill = mix(p.raised, p.text, 0.08);
        v.widgets.hovered.bg_stroke = Stroke::NONE;
        v.widgets.hovered.fg_stroke = Stroke::new(1.0, p.text);
        v.widgets.hovered.corner_radius = CornerRadius::same(10);
        v.widgets.active.bg_fill = mix(p.raised, p.text, 0.14);
        v.widgets.active.weak_bg_fill = mix(p.raised, p.text, 0.14);
        v.widgets.active.bg_stroke = Stroke::NONE;
        v.widgets.active.fg_stroke = Stroke::new(1.0, p.text);
        v.widgets.active.corner_radius = CornerRadius::same(10);
        v.widgets.open.bg_fill = p.raised;
        v.widgets.open.weak_bg_fill = p.raised;
        v.widgets.open.bg_stroke = Stroke::NONE;
        v.widgets.open.fg_stroke = Stroke::new(1.0, p.text);
        v.widgets.open.corner_radius = CornerRadius::same(10);
        style.visuals = v;
    });
}

/* ------------------------------------------------------------------ */
/* Text layout helpers                                                 */
/* ------------------------------------------------------------------ */

pub fn font(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn mono(size: f32) -> FontId {
    FontId::monospace(size)
}

pub fn lay(ui: &Ui, text: impl Into<String>, size: f32, color: Color32) -> std::sync::Arc<egui::Galley> {
    ui.painter().layout_no_wrap(text.into(), font(size), color)
}

pub fn lay_mono(ui: &Ui, text: impl Into<String>, size: f32, color: Color32) -> std::sync::Arc<egui::Galley> {
    ui.painter().layout_no_wrap(text.into(), mono(size), color)
}

pub fn lay_wrap(ui: &Ui, text: &str, size: f32, color: Color32, width: f32) -> std::sync::Arc<egui::Galley> {
    ui.painter().layout_job(LayoutJob::simple(text.to_string(), font(size), color, width.max(10.0)))
}

/// Paint a single line of small muted text and return the used height.
pub fn small_text(ui: &mut Ui, text: &str, size: f32, color: Color32) -> f32 {
    let g = lay(ui, text, size, color);
    let (rect, _) = ui.allocate_exact_size(g.size(), Sense::hover());
    let h = g.size().y;
    ui.painter().galley(rect.min, g, color);
    h
}

/// Wrapped paragraph (body text).
pub fn para(ui: &mut Ui, text: &str, size: f32, color: Color32) {
    let w = ui.available_width();
    let g = lay_wrap(ui, text, size, color, w);
    let (rect, _) = ui.allocate_exact_size(g.size(), Sense::hover());
    ui.painter().galley(rect.min, g, color);
}

pub fn note(ui: &mut Ui, text: &str) {
    let p = *upal(ui);
    para(ui, text, 11.5, p.muted);
}

/// Ordered steps rendered as a wrapped text block.
pub fn steps(ui: &mut Ui, items: &[&str]) {
    let body: String = items.iter().enumerate().map(|(i, t)| format!("{}. {}", i + 1, t)).collect::<Vec<_>>().join("\n");
    let p = *upal(ui);
    para(ui, &body, 12.0, p.text);
}

/* ------------------------------------------------------------------ */
/* Painted icons                                                       */
/* ------------------------------------------------------------------ */

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Gear,
    Minus,
    Close,
    ChevronRight,
    ChevronLeft,
    Eye,
    Users,
    Heart,
    Gift,
    Check,
}

/// Draw an icon inside a square of half-size `r` centred at `center`.
pub fn paint_icon(painter: &Painter, center: Pos2, r: f32, icon: Icon, color: Color32) {
    let w = (r * 0.2).max(1.2);
    match icon {
        Icon::Gear => {
            painter.circle_stroke(center, r * 0.48, Stroke::new(w, color));
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::TAU / 8.0;
                let (s, co) = a.sin_cos();
                painter.line_segment(
                    [center + vec2(co, s) * r * 0.64, center + vec2(co, s) * r * 0.98],
                    Stroke::new(w * 1.3, color),
                );
            }
            painter.circle_filled(center, r * 0.15, color);
        }
        Icon::Minus => {
            painter.line_segment([center + vec2(-r * 0.62, 0.0), center + vec2(r * 0.62, 0.0)], Stroke::new(w * 1.1, color));
        }
        Icon::Close => {
            let d = r * 0.52;
            painter.line_segment([center + vec2(-d, -d), center + vec2(d, d)], Stroke::new(w * 1.1, color));
            painter.line_segment([center + vec2(-d, d), center + vec2(d, -d)], Stroke::new(w * 1.1, color));
        }
        Icon::ChevronRight => {
            painter.line_segment([center + vec2(-r * 0.22, -r * 0.44), center + vec2(r * 0.26, 0.0)], Stroke::new(w * 1.1, color));
            painter.line_segment([center + vec2(r * 0.26, 0.0), center + vec2(-r * 0.22, r * 0.44)], Stroke::new(w * 1.1, color));
        }
        Icon::ChevronLeft => {
            painter.line_segment([center + vec2(r * 0.22, -r * 0.44), center + vec2(-r * 0.26, 0.0)], Stroke::new(w * 1.1, color));
            painter.line_segment([center + vec2(-r * 0.26, 0.0), center + vec2(r * 0.34, r * 0.44)], Stroke::new(w * 1.1, color));
        }
        Icon::Eye => {
            let mut pts: Vec<Pos2> = Vec::with_capacity(34);
            for i in 0..=16 {
                let t = i as f32 / 16.0;
                let x = -r * 0.92 + t * r * 1.84;
                let y = -(1.0 - (2.0 * t - 1.0).powi(2)).max(0.0).sqrt() * r * 0.52;
                pts.push(center + vec2(x, y));
            }
            for i in (1..16).rev() {
                let t = i as f32 / 16.0;
                let x = -r * 0.92 + t * r * 1.84;
                let y = (1.0 - (2.0 * t - 1.0).powi(2)).max(0.0).sqrt() * r * 0.52;
                pts.push(center + vec2(x, y));
            }
            painter.add(egui::Shape::closed_line(pts, Stroke::new(w * 0.85, color)));
            painter.circle_filled(center, r * 0.27, color);
        }
        Icon::Users => {
            let back = fade(color, 0.55);
            painter.circle_filled(center + vec2(r * 0.44, -r * 0.3), r * 0.27, back);
            painter.rect_filled(
                egui::Rect::from_center_size(center + vec2(r * 0.44, r * 0.4), vec2(r * 0.78, r * 0.54)),
                CornerRadius::same(6),
                back,
            );
            painter.circle_filled(center + vec2(-r * 0.2, -r * 0.32), r * 0.3, color);
            painter.rect_filled(
                egui::Rect::from_center_size(center + vec2(-r * 0.2, r * 0.42), vec2(r * 0.86, r * 0.56)),
                CornerRadius::same(6),
                color,
            );
        }
        Icon::Heart => {
            let hr = r * 0.33;
            painter.circle_filled(center + vec2(-hr * 0.86, -r * 0.2), hr, color);
            painter.circle_filled(center + vec2(hr * 0.86, -r * 0.2), hr, color);
            painter.add(egui::Shape::convex_polygon(
                vec![center + vec2(-r * 0.9, -r * 0.02), center + vec2(r * 0.9, -r * 0.02), center + vec2(0.0, r * 0.86)],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Gift => {
            let rw = r * 0.27;
            painter.circle_stroke(center + vec2(-rw * 0.95, -r * 0.68), rw, Stroke::new(w * 0.9, color));
            painter.circle_stroke(center + vec2(rw * 0.95, -r * 0.68), rw, Stroke::new(w * 0.9, color));
            painter.rect_filled(
                egui::Rect::from_center_size(center + vec2(0.0, -r * 0.32), vec2(r * 1.56, r * 0.34)),
                CornerRadius::same(2),
                color,
            );
            painter.rect_filled(
                egui::Rect::from_center_size(center + vec2(0.0, r * 0.3), vec2(r * 1.26, r * 0.78)),
                CornerRadius::same(2),
                color,
            );
        }
        Icon::Check => {
            painter.line_segment([center + vec2(-r * 0.5, 0.0), center + vec2(-r * 0.12, r * 0.38)], Stroke::new(w * 1.15, color));
            painter.line_segment([center + vec2(-r * 0.12, r * 0.38), center + vec2(r * 0.55, -r * 0.4)], Stroke::new(w * 1.15, color));
        }
    }
}

/* ------------------------------------------------------------------ */
/* Buttons                                                             */
/* ------------------------------------------------------------------ */

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Btn {
    Primary,
    Soft,
    Quiet,
}

pub fn btn(ui: &mut Ui, label: &str, kind: Btn, enabled: bool) -> Response {
    btn_sized(ui, label, kind, enabled, false, 0.0, 30.0, 13.0)
}

pub fn btn_small(ui: &mut Ui, label: &str, kind: Btn, enabled: bool, active: bool) -> Response {
    btn_sized(ui, label, kind, enabled, active, 0.0, 26.0, 12.0)
}

#[allow(clippy::too_many_arguments)]
pub fn btn_sized(ui: &mut Ui, label: &str, kind: Btn, enabled: bool, active: bool, min_w: f32, height: f32, font_size: f32) -> Response {
    let p = *upal(ui);
    let pad_x = if height >= 30.0 { 12.0 } else { 9.0 };
    let galley = lay(ui, label, font_size, p.text);
    let w = (galley.size().x + pad_x * 2.0).max(min_w);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(w, height), sense);
    let hovered = enabled && resp.hovered();
    let down = enabled && resp.is_pointer_button_down_on();
    let cr = CornerRadius::same((height * 0.33).round().clamp(6.0, 11.0) as u8);

    let (bg, ink, border) = match kind {
        Btn::Primary => {
            if !enabled {
                (mix(p.raised, p.accent, 0.28), mix(p.muted, p.accent, 0.15), Stroke::NONE)
            } else if down {
                (mix(p.accent, Color32::BLACK, 0.12), p.on_accent, Stroke::NONE)
            } else if hovered {
                (mix(p.accent, Color32::WHITE, 0.13), p.on_accent, Stroke::NONE)
            } else {
                (p.accent, p.on_accent, Stroke::NONE)
            }
        }
        Btn::Soft => {
            if !enabled {
                (p.raised, p.muted, Stroke::new(1.0, p.line))
            } else if active {
                (
                    mix(p.surface, p.accent, 0.2),
                    p.accent,
                    Stroke::new(1.0, fade(p.accent, 0.55)),
                )
            } else if down {
                (mix(p.raised, p.text, 0.14), p.text, Stroke::new(1.0, p.line))
            } else if hovered {
                (mix(p.raised, p.text, 0.08), p.text, Stroke::new(1.0, p.line))
            } else {
                (p.raised, p.text, Stroke::new(1.0, p.line))
            }
        }
        Btn::Quiet => {
            if !enabled {
                (Color32::TRANSPARENT, p.muted, Stroke::NONE)
            } else if active {
                (fade(p.accent, 0.17), p.accent, Stroke::NONE)
            } else if down {
                (fade(p.text, 0.14), p.text, Stroke::NONE)
            } else if hovered {
                (fade(p.text, 0.08), p.text, Stroke::NONE)
            } else {
                (Color32::TRANSPARENT, p.text, Stroke::NONE)
            }
        }
    };
    let painter = ui.painter();
    if bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, cr, bg);
    }
    if border != Stroke::NONE {
        painter.rect_stroke(rect.shrink(0.5), cr, border, StrokeKind::Inside);
    }
    painter.galley(rect.center() - galley.size() * 0.5, galley, ink);
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

/// 30×30 icon button used in the header and on input rows.
pub fn icon_btn(ui: &mut Ui, icon: Icon, active: bool, danger_hover: bool) -> Response {
    let p = *upal(ui);
    let (rect, resp) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
    let hovered = resp.hovered();
    let (bg, ink) = if hovered && danger_hover {
        (p.live, Color32::WHITE)
    } else if active && hovered {
        (fade(p.accent, 0.26), p.accent)
    } else if active {
        (fade(p.accent, 0.17), p.accent)
    } else if hovered {
        (fade(p.text, 0.09), p.text)
    } else {
        (Color32::TRANSPARENT, p.muted)
    };
    let painter = ui.painter();
    if bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, CornerRadius::same(9), bg);
    }
    let c = if hovered && danger_hover { Color32::WHITE } else if hovered { p.text } else { ink };
    paint_icon(painter, rect.center(), 7.5, icon, c);
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

/* ------------------------------------------------------------------ */
/* Toggle switch                                                       */
/* ------------------------------------------------------------------ */

/// Paint the switch only (no interaction). `t` 0..1 = off..on.
pub fn paint_switch(painter: &Painter, rect: egui::Rect, t: f32, p: &Pal) {
    let cr = CornerRadius::same((rect.height() * 0.5).round() as u8);
    let bg = mix(mix(p.raised, p.line, 0.6), p.accent, t);
    painter.rect_filled(rect, cr, bg);
    let rad = rect.height() * 0.5 - 3.0;
    let x = rect.left() + rect.height() * 0.5 + t * (rect.width() - rect.height());
    painter.circle_filled(pos2(x, rect.center().y), rad, if t > 0.5 { if p.dark { p.text } else { Color32::WHITE } } else { p.muted });
}

/// A full-width settings row: title, optional description and a switch on the right.
/// Returns `Some(new_value)` when the user toggled it.
pub fn toggle_row(ui: &mut Ui, title: &str, desc: Option<&str>, value: bool, id_salt: &str) -> Option<bool> {
    let p = *upal(ui);
    let w = ui.available_width();
    let title_g = lay(ui, title, 13.5, p.text);
    let desc_g = desc.map(|d| lay_wrap(ui, d, 11.5, p.muted, w - 52.0));
    let text_h = title_g.size().y + desc_g.as_ref().map(|g| g.size().y + 2.0).unwrap_or(0.0);
    let h = text_h.max(22.0) + 12.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let hovered = resp.hovered();
    if hovered {
        ui.painter().rect_filled(rect.expand2(vec2(4.0, 0.0)), CornerRadius::same(8), fade(p.text, 0.05));
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let top = rect.center().y - text_h * 0.5;
    ui.painter().galley(pos2(rect.left() + 2.0, top), title_g, p.text);
    if let Some(g) = desc_g {
        let dy = g.size().y + 2.0;
        ui.painter().galley(pos2(rect.left() + 2.0, top + text_h - dy + 1.0), g, p.muted);
    }
    let sw = egui::Rect::from_min_size(pos2(rect.right() - 42.0, rect.center().y - 11.0), vec2(38.0, 22.0));
    let t = ui.ctx().animate_bool_with_time(ui.id().with((id_salt, "sw")), value, 0.12);
    paint_switch(ui.painter(), sw, t, &p);
    if resp.clicked() {
        Some(!value)
    } else {
        None
    }
}

/* ------------------------------------------------------------------ */
/* Segmented control                                                   */
/* ------------------------------------------------------------------ */

/// Full-width segmented control. `options` are `(label, value)`. Returns the newly chosen value.
pub fn segmented(ui: &mut Ui, id_salt: &str, options: &[(&'static str, &'static str)], current: &str) -> Option<&'static str> {
    let p = *upal(ui);
    let w = ui.available_width();
    let h = 34.0;
    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let outer = CornerRadius::same(10);
    ui.painter().rect_filled(rect, outer, fade(p.text, if p.dark { 0.05 } else { 0.04 }));
    ui.painter().rect_stroke(rect.shrink(0.5), outer, Stroke::new(1.0, p.line), StrokeKind::Inside);
    let n = options.len().max(1) as f32;
    let seg_w = (w - 6.0) / n;
    let mut picked = None;
    for (i, (label, value)) in options.iter().enumerate() {
        let r = egui::Rect::from_min_size(pos2(rect.left() + 3.0 + i as f32 * seg_w, rect.top() + 3.0), vec2(seg_w, h - 6.0));
        let resp = ui.interact(r, ui.id().with((id_salt, "seg", i)), Sense::click());
        let on = *value == current;
        let hovered = resp.hovered();
        if on {
            let bg = if p.dark { p.raised } else { p.surface };
            ui.painter().rect_filled(r, CornerRadius::same(8), bg);
            ui.painter().rect_stroke(r.shrink(0.5), CornerRadius::same(8), Stroke::new(1.0, p.line), StrokeKind::Inside);
        } else if hovered {
            ui.painter().rect_filled(r, CornerRadius::same(8), fade(p.text, 0.05));
        }
        let col = if on { if p.dark { p.text } else { p.accent } } else { p.muted };
        let g = lay(ui, *label, 12.5, col);
        ui.painter().galley(r.center() - g.size() * 0.5, g, col);
        if hovered {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if resp.clicked() && !on {
            picked = Some(*value);
        }
    }
    picked
}

/* ------------------------------------------------------------------ */
/* Choice grid (OBS bubble style, entry animation)                     */
/* ------------------------------------------------------------------ */

/// Grid of choice buttons (`choices` upstream). `options` are `(label, value)`. Returns the newly chosen value.
pub fn choices_grid(ui: &mut Ui, id_salt: &str, options: &[(&'static str, &'static str)], current: &str) -> Option<&'static str> {
    let p = *upal(ui);
    let w = ui.available_width();
    let n = options.len();
    if n == 0 {
        return None;
    }
    let cols = ((w / 104.0).floor() as usize).clamp(2, 4).min(n);
    let gap = 6.0;
    let cell_w = (w - gap * (cols as f32 - 1.0)) / cols as f32;
    let cell_h = 34.0;
    let rows = (n + cols - 1) / cols;
    let total_h = rows as f32 * cell_h + (rows as f32 - 1.0) * gap;
    let (rect, _) = ui.allocate_exact_size(vec2(w, total_h), Sense::hover());
    let mut picked = None;
    for (i, (label, value)) in options.iter().enumerate() {
        let col = i % cols;
        let row = i / cols;
        let r = egui::Rect::from_min_size(
            pos2(rect.left() + col as f32 * (cell_w + gap), rect.top() + row as f32 * (cell_h + gap)),
            vec2(cell_w, cell_h),
        );
        let resp = ui.interact(r, ui.id().with((id_salt, "choice", i)), Sense::click());
        let on = *value == current;
        let hovered = resp.hovered();
        ui.painter().rect_filled(r, CornerRadius::same(9), p.bg);
        if on {
            ui.painter()
                .rect_stroke(r.shrink(1.0), CornerRadius::same(8), Stroke::new(2.0, p.accent), StrokeKind::Inside);
        } else if hovered {
            ui.painter().rect_filled(r, CornerRadius::same(9), fade(p.text, 0.06));
        }
        let col_txt = if on || hovered { p.text } else { p.muted };
        let g = lay(ui, *label, 12.0, col_txt);
        ui.painter().galley(r.center() - g.size() * 0.5, g, col_txt);
        if hovered {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if resp.clicked() && !on {
            picked = Some(*value);
        }
    }
    picked
}

/* ------------------------------------------------------------------ */
/* Slider row                                                          */
/* ------------------------------------------------------------------ */

/// Label + current value on one line and a full-width slider below it. Returns true when the value changed.
pub fn slider_row(ui: &mut Ui, label: &str, value_text: &str, value: &mut u32, range: std::ops::RangeInclusive<u32>, step: u32) -> bool {
    let p = *upal(ui);
    let w = ui.available_width();
    let lg = lay(ui, label, 13.0, p.text);
    let vg = lay(ui, value_text, 12.5, p.muted);
    let (rect, _) = ui.allocate_exact_size(vec2(w, 22.0), Sense::hover());
    ui.painter().galley(pos2(rect.left() + 2.0, rect.center().y - lg.size().y * 0.5), lg, p.text);
    ui.painter().galley(pos2(rect.right() - 2.0 - vg.size().x, rect.center().y - vg.size().y * 0.5), vg, p.muted);
    let before = *value;
    let slider_w = (w - 10.0).max(40.0);
    let mut v = *value;
    ui.scope(|ui| {
        ui.spacing_mut().slider_width = slider_w;
        ui.add(
            egui::Slider::new(&mut v, range)
                .show_value(false)
                .step_by(step.max(1) as f64)
                .trailing_fill(true),
        );
    });
    *value = v;
    *value != before
}

/* ------------------------------------------------------------------ */
/* Cards, separators, links, misc                                      */
/* ------------------------------------------------------------------ */

/// Rounded surface card with a 1px border.
pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let p = *upal(ui);
    Frame::NONE
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(12))
        .show(ui, add)
        .inner
}

/// Card with a small muted title above it (settings groups).
pub fn group<R>(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let p = *upal(ui);
    ui.add_space(2.0);
    small_text(ui, title, 11.5, p.muted);
    ui.add_space(1.0);
    let r = card(ui, add);
    ui.add_space(8.0);
    r
}

pub fn hsep(ui: &mut Ui) {
    let p = *upal(ui);
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, 1.0), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, p.line);
}

/// Text link; returns the response so the caller can open the URL.
pub fn link(ui: &mut Ui, text: &str) -> Response {
    let p = *upal(ui);
    let hover_id = ui.id().with(("link", text));
    // Use a provisional layout to reserve the size, then paint the real colour.
    let probe = lay(ui, text, 12.5, p.accent);
    let size = probe.size() + vec2(0.0, 2.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let hovered = resp.hovered();
    let col = if hovered { mix(p.accent, Color32::WHITE, 0.22) } else { p.accent };
    let g = lay(ui, text, 12.5, col);
    let _ = hover_id;
    ui.painter().galley(pos2(rect.left(), rect.top()), g, col);
    ui.painter().line_segment([pos2(rect.left(), rect.bottom() - 1.0), pos2(rect.right(), rect.bottom() - 1.0)], Stroke::new(1.0, fade(col, 0.6)));
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

/// Small key-cap like label (`Ctrl+Shift+O`).
pub fn kbd(ui: &mut Ui, text: &str) {
    let p = *upal(ui);
    let g = lay_mono(ui, text, 10.5, p.text);
    let (rect, _) = ui.allocate_exact_size(g.size() + vec2(14.0, 8.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(6), p.raised);
    ui.painter().rect_stroke(rect.shrink(0.5), CornerRadius::same(6), Stroke::new(1.0, p.line), StrokeKind::Inside);
    ui.painter().galley(rect.center() - g.size() * 0.5, g, p.text);
}

/// Row showing a title (left) and a key-cap (right); used in "Tombol cepat" and shortcut hints.
pub fn kbd_row(ui: &mut Ui, title: &str, keys: &str) {
    let p = *upal(ui);
    let w = ui.available_width();
    let g = lay(ui, title, 13.0, p.text);
    let kg = lay_mono(ui, keys, 10.5, p.text);
    let h = (g.size().y.max(kg.size().y + 8.0)) + 10.0;
    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    ui.painter().galley(pos2(rect.left() + 2.0, rect.center().y - g.size().y * 0.5), g, p.text);
    let kw = kg.size() + vec2(14.0, 8.0);
    let kr = egui::Rect::from_min_size(pos2(rect.right() - kw.x, rect.center().y - kw.y * 0.5), kw);
    ui.painter().rect_filled(kr, CornerRadius::same(6), p.raised);
    ui.painter().rect_stroke(kr.shrink(0.5), CornerRadius::same(6), Stroke::new(1.0, p.line), StrokeKind::Inside);
    ui.painter().galley(kr.center() - kg.size() * 0.5, kg, p.text);
}

/// Navigation row (settings list, community links): title + summary + chevron.
pub fn nav_row(ui: &mut Ui, title: &str, summary: &str) -> Response {
    let p = *upal(ui);
    let w = ui.available_width();
    let title_g = lay(ui, title, 13.5, p.text);
    let sum_g = lay_wrap(ui, summary, 11.5, p.muted, w - 36.0);
    let text_h = title_g.size().y + sum_g.size().y + 2.0;
    let h = text_h + 14.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect.expand2(vec2(4.0, 0.0)), CornerRadius::same(9), fade(p.text, 0.05));
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let x = rect.left() + 4.0;
    let top = rect.center().y - text_h * 0.5;
    let title_h = title_g.size().y;
    ui.painter().galley(pos2(x, top), title_g, p.text);
    ui.painter().galley(pos2(x, top + title_h + 2.0), sum_g, p.muted);
    let cc = if resp.hovered() { p.text } else { p.muted };
    paint_icon(ui.painter(), pos2(rect.right() - 12.0, rect.center().y), 5.0, Icon::ChevronRight, cc);
    resp
}

/// Simple read-only label with an explicit size/colour.
pub fn label(ui: &mut Ui, text: &str, size: f32, color: Color32) -> Response {
    ui.add(egui::Label::new(RichText::new(text).size(size).color(color)))
}

/// Pill with text, returning its size so callers can lay out inline badges.
pub fn pill(ui: &mut Ui, text: &str, size: f32, bg: Color32, fg: Color32, radius: u8) -> Response {
    let g = lay(ui, text, size, fg);
    let sz: Vec2 = g.size() + vec2(12.0, 4.0);
    let (rect, resp) = ui.allocate_exact_size(sz, Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(radius), bg);
    ui.painter().galley(rect.center() - g.size() * 0.5, g, fg);
    resp
}

/// Helper to make an egui `Ui` with a given layout inside an explicit rectangle.
pub fn child_ui<'a>(ui: &'a mut Ui, rect: egui::Rect, layout: Layout) -> Ui {
    ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout))
}
