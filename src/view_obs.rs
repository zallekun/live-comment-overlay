//! OBS overlay settings page, live preview of the overlay look (`feed.css`) and sample rows for OBS.

use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Color32, Context, CornerRadius, CursorIcon, FontId, Galley, Layout, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, UiBuilder,
    Vec2, pos2, vec2,
};
use eframe::egui::text::LayoutJob;

use crate::app::App;
use crate::feed::{now_ms, LiveFeed};
use crate::model::*;
use crate::ui::{self, Btn, Icon};
use crate::view_main::hue_of;
use crate::view_settings::{caption, group_with, server_status};

const BUBBLE_OPTS: [(&str, &str); 7] = [
    ("Gelap", "dark"),
    ("Terang", "light"),
    ("Kaca", "glass"),
    ("Gradasi", "gradient"),
    ("Garis tepi", "outline"),
    ("Neon", "neon"),
    ("Tanpa bubble", "none"),
];
const ANIM_OPTS: [(&str, &str); 7] = [
    ("Pop up", "pop"),
    ("Memantul", "bounce"),
    ("Geser", "slide"),
    ("Naik", "rise"),
    ("Balik", "flip"),
    ("Memudar", "fade"),
    ("Mati", "none"),
];
const ACCENTS: [&str; 6] = ["#4f9cff", "#ff5a6a", "#ff8b2b", "#35c98a", "#b06cff", "#ffd23f"];
/// The preview renders the overlay at 62% scale, like `zoom: 0.62` in the original stylesheet.
const ZOOM: f32 = 0.62;

/// Sample comments for the preview (`SAMPLES` in `ObsPage.tsx`).
struct Sample {
    platform: Platform,
    kind: RowKind,
    nick: &'static str,
    user: &'static str,
    text: &'static str,
    level: Option<u32>,
    team: Option<u32>,
    count: i64,
}

const SAMPLES: [Sample; 5] = [
    Sample { platform: Platform::Tiktok, kind: RowKind::Chat, nick: "Rani", user: "a1", text: "Halo kak, semangat live-nya!", level: Some(12), team: Some(8), count: 1 },
    Sample { platform: Platform::Tiktok, kind: RowKind::Gift, nick: "Bagas", user: "b7", text: "Rose", level: None, team: None, count: 5 },
    Sample {
        platform: Platform::Tiktok,
        kind: RowKind::Chat,
        nick: "Dewi Lestari",
        user: "c4",
        text: "Ini komentar yang cukup panjang, supaya batas lebar bubble dan jumlah barisnya kelihatan",
        level: Some(27),
        team: None,
        count: 1,
    },
    Sample { platform: Platform::Tiktok, kind: RowKind::Follow, nick: "Yoga", user: "d2", text: "", level: None, team: None, count: 1 },
    Sample { platform: Platform::Tiktok, kind: RowKind::Share, nick: "Nadia", user: "e5", text: "", level: None, team: None, count: 1 },
];

/* ------------------------------------------------------------------ */
/* Helpers                                                             */
/* ------------------------------------------------------------------ */

/// `0.35 detik` style, Indonesian decimal comma (`toLocaleString('id-ID')` upstream).
pub fn fmt_seconds_id(ms: u32) -> String {
    let s = format!("{:.2}", ms as f64 / 1000.0);
    let s = s.trim_end_matches('0').trim_end_matches('.').replace('.', ",");
    format!("{s} detik")
}

/// `accentVars` from `feed.js`: accent, shifted second gradient colour and readable text colour.
fn accent_vars(hex: &str) -> (Color32, Color32, Color32) {
    let a = ui::hex_color(hex);
    let [r, g, b, _] = a.to_array();
    let lum = (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32) / 255.0;
    let second = Color32::from_rgb(
        (r as f32 * 0.55 + b as f32 * 0.35).min(255.0).round() as u8,
        (g as f32 * 0.6).min(255.0).round() as u8,
        (b as f32 * 0.7 + r as f32 * 0.3).min(255.0).round() as u8,
    );
    let on = if lum > 0.68 { ui::c(0x12141b) } else { Color32::WHITE };
    (a, second, on)
}

fn tier_level(n: u32) -> usize {
    match n {
        0..=9 => 1,
        10..=19 => 2,
        20..=29 => 3,
        30..=39 => 4,
        _ => 5,
    }
}

fn level_color(n: u32) -> Color32 {
    let (a, b) = match tier_level(n) {
        1 => (0xc4d2e2, 0x93a9c1),
        2 => (0x8fd6ff, 0x4ba6f5),
        3 => (0x8ff0bd, 0x37c581),
        4 => (0xffdc7a, 0xffae2e),
        _ => (0xffa9d2, 0xff5f9e),
    };
    ui::mix(ui::c(a), ui::c(b), 0.45)
}

fn team_color(n: u32) -> Color32 {
    if n >= 30 {
        ui::mix(ui::c(0xd6244f), ui::c(0xff6a3d), 0.45)
    } else if n >= 15 {
        ui::mix(ui::c(0xe03e1a), ui::c(0xff6a3d), 0.45)
    } else {
        ui::mix(ui::c(0xe8590c), ui::c(0xf7762b), 0.45)
    }
}

fn platform_colors(pl: Platform) -> (Color32, Color32) {
    match pl {
        Platform::Tiktok => (ui::c(0x25f4ee), ui::c(0x06222b)),
        Platform::Youtube => (ui::c(0xff0033), Color32::WHITE),
        Platform::Twitch => (ui::c(0x9146ff), Color32::WHITE),
        Platform::Kick => (ui::c(0x53fc18), ui::c(0x0b1f04)),
    }
}

fn initials_of(nick: &str) -> String {
    match nick.chars().next() {
        Some(ch) => ch.to_uppercase().collect(),
        None => "?".into(),
    }
}

/* ------------------------------------------------------------------ */
/* Preview style                                                       */
/* ------------------------------------------------------------------ */

struct PStyle {
    fs: f32,
    fill: Option<Color32>,
    border: Option<Stroke>,
    text: Color32,
    /// 0 = hsl(hue 85% 76%), 1 = dark text hsl(hue 70% 36%), 2 = inherit text colour.
    name_mode: u8,
    glow: Option<Color32>,
    shadow: bool,
    radius: f32,
    pad: (f32, f32, f32),
}

fn preview_style(cfg: &ObsConfig) -> PStyle {
    let fs = cfg.size as f32 * ZOOM;
    let a = (cfg.opacity as f32 / 100.0).clamp(0.0, 1.0);
    let (accent, accent2, on_accent) = accent_vars(&cfg.accent);
    let radius = cfg.radius as f32 * ZOOM;
    let padded = (0.75 * fs, 0.42 * fs, 0.5 * fs);
    match cfg.bubble.as_str() {
        "none" => PStyle { fs, fill: None, border: None, text: Color32::WHITE, name_mode: 0, glow: None, shadow: true, radius: 0.0, pad: (0.0, 0.0, 0.0) },
        "light" => PStyle { fs, fill: Some(ui::fade(Color32::WHITE, a)), border: None, text: ui::c(0x171a22), name_mode: 1, glow: None, shadow: false, radius, pad: padded },
        "glass" => PStyle {
            fs,
            fill: Some(ui::fade(ui::mix(Color32::WHITE, ui::c(0xbecdeb), 0.42), a * 0.34)),
            border: Some(Stroke::new(1.0, ui::fade(Color32::WHITE, 0.38))),
            text: Color32::WHITE,
            name_mode: 0,
            glow: None,
            shadow: false,
            radius,
            pad: padded,
        },
        "gradient" => PStyle {
            fs,
            fill: Some(ui::fade(ui::mix(accent, accent2, 0.45), a)),
            border: None,
            text: on_accent,
            name_mode: 2,
            glow: None,
            shadow: false,
            radius,
            pad: padded,
        },
        "outline" => PStyle {
            fs,
            fill: Some(ui::fade(ui::c(0x0c0e14), a * 0.6)),
            border: Some(Stroke::new(2.0, accent)),
            text: Color32::WHITE,
            name_mode: 0,
            glow: None,
            shadow: false,
            radius,
            pad: padded,
        },
        "neon" => PStyle {
            fs,
            fill: Some(ui::fade(ui::c(0x080910), a)),
            border: Some(Stroke::new(1.5, accent)),
            text: Color32::WHITE,
            name_mode: 0,
            glow: Some(accent),
            shadow: false,
            radius,
            pad: padded,
        },
        _ => PStyle {
            fs,
            fill: Some(ui::fade(ui::c(0x11141c), a)),
            border: None,
            text: Color32::WHITE,
            name_mode: 0,
            glow: None,
            shadow: false,
            radius,
            pad: padded,
        },
    }
}

/* ------------------------------------------------------------------ */
/* Preview primitives                                                  */
/* ------------------------------------------------------------------ */

enum Prim {
    Rect { r: Rect, cr: CornerRadius, fill: Option<Color32>, stroke: Option<Stroke>, glow: Option<Color32> },
    Circle { c: Pos2, r: f32, fill: Color32 },
    Icon { c: Pos2, r: f32, icon: Icon, color: Color32 },
    Text { pos: Pos2, g: Arc<Galley>, color: Color32, shadow: Option<Arc<Galley>> },
}

struct Xf {
    origin: Pos2,
    scale: Vec2,
    offset: Vec2,
}

impl Xf {
    /// `p` is relative to the row's top-left corner; the transform scales it and moves it to `origin`.
    fn p(&self, p: Pos2) -> Pos2 {
        self.origin + p.to_vec2() * self.scale + self.offset
    }
    fn rect(&self, r: Rect) -> Rect {
        Rect::from_two_pos(self.p(r.min), self.p(r.max))
    }
}

fn paint_prims(painter: &egui::Painter, prims: &[Prim], xf: &Xf) {
    for pr in prims {
        match pr {
            Prim::Rect { r, cr, fill, stroke, glow } => {
                let rr = xf.rect(*r);
                if let Some(g) = glow {
                    for i in 1..=4 {
                        let e = i as f32 * 1.6;
                        painter.rect_stroke(rr.expand(e * 0.9), *cr, Stroke::new(e, ui::fade(*g, 0.22 / i as f32)), StrokeKind::Outside);
                    }
                }
                if let Some(f) = fill {
                    painter.rect_filled(rr, *cr, *f);
                }
                if let Some(s) = stroke {
                    let rr2 = xf.rect(r.shrink(s.width * 0.5));
                    painter.rect_stroke(rr2, *cr, *s, StrokeKind::Inside);
                }
            }
            Prim::Circle { c, r, fill } => {
                let k = ((xf.scale.x + xf.scale.y) * 0.5).clamp(0.05, 1.3);
                painter.circle_filled(xf.p(*c), *r * k, *fill);
            }
            Prim::Icon { c, r, icon, color } => {
                let k = ((xf.scale.x + xf.scale.y) * 0.5).clamp(0.05, 1.3);
                ui::paint_icon(painter, xf.p(*c), *r * k, *icon, *color);
            }
            Prim::Text { pos, g, color, shadow } => {
                let p = xf.p(*pos);
                if let Some(sg) = shadow {
                    painter.galley(p + vec2(1.4, 1.4), sg.clone(), Color32::BLACK);
                }
                painter.galley(p, g.clone(), *color);
            }
        }
    }
}

fn push_avatar(ui: &Ui, prims: &mut Vec<Prim>, nick: &str, user: &str, x: f32, y: f32, d: f32, em: f32, alpha: f32) {
    let key = if user.is_empty() { nick } else { user };
    let h = hue_of(key);
    let fill = ui::fade(ui::hsl(h, 0.45, 0.42), alpha);
    let c = pos2(x + d * 0.5, y + d * 0.5);
    prims.push(Prim::Circle { c, r: d * 0.5, fill });
    let letter = initials_of(nick);
    let g = ui::lay(ui, &letter, 0.8 * em, Color32::WHITE);
    prims.push(Prim::Text {
        pos: c - g.size() * 0.5,
        g,
        color: ui::fade(Color32::WHITE, alpha),
        shadow: None,
    });
}

/// Build the painted primitives of one overlay row, relative to the row's top-left corner.
/// `alpha` fades every colour (entry animation). Returns `(prims, width, height)`.
fn build_row(ui: &Ui, cfg: &ObsConfig, s: &Sample, max_w: f32, show_tag: bool, alpha: f32) -> (Vec<Prim>, f32, f32) {
    let st = preview_style(cfg);
    let em = st.fs;
    let a = |col: Color32| ui::fade(col, alpha);
    let mut prims: Vec<Prim> = Vec::new();
    let avatar = cfg.avatar;
    let av_d = 1.75 * em;
    let av_gap = 0.4 * em;
    let av_w = if avatar { av_d + av_gap } else { 0.0 };
    let bubble_max = (max_w - av_w).max(30.0);
    let none = cfg.bubble == "none";
    let mk_gal = |text: &str, fs: f32, col: Color32, wrap: f32| -> Arc<Galley> {
        if wrap > 0.0 {
            ui.painter().layout_job(LayoutJob::simple(text.to_string(), FontId::proportional(fs), col, wrap))
        } else {
            ui::lay(ui, text, fs, col)
        }
    };
    let mk_shadow = |text: &str, fs: f32, wrap: f32| -> Option<Arc<Galley>> {
        if !st.shadow {
            return None;
        }
        let col = Color32::from_black_alpha(215);
        Some(if wrap > 0.0 {
            ui.painter().layout_job(LayoutJob::simple(text.to_string(), FontId::proportional(fs), col, wrap))
        } else {
            ui::lay(ui, text, fs, col)
        })
    };

    /* ---------- notices: gift, follow, share ---------- */
    if matches!(s.kind, RowKind::Follow | RowKind::Share | RowKind::Gift) {
        let is_gift = s.kind == RowKind::Gift;
        let (label, bg, fg, icon, icon_col) = match s.kind {
            RowKind::Gift => (
                if s.count > 1 { format!("{} mengirim {} ×{}", s.nick, s.text, s.count) } else { format!("{} mengirim {}", s.nick, s.text) },
                ui::mix(ui::c(0xffd45e), ui::c(0xff9f43), 0.45),
                ui::c(0x2e1500),
                Icon::Gift,
                ui::c(0xb4480a),
            ),
            RowKind::Follow => (format!("{} mulai mengikuti", s.nick), ui::c(0x1f6fe0), Color32::WHITE, Icon::Heart, ui::c(0x1f6fe0)),
            _ => (format!("{} membagikan live", s.nick), ui::c(0x0b7d4c), Color32::WHITE, Icon::Heart, ui::c(0x0b7d4c)),
        };
        let icon_d = if is_gift { 2.0 * em } else { 1.6 * em };
        let (pad_l, pad_t, pad_b, pad_r, radius) = if none {
            (0.0, 0.0, 0.0, 0.0, 0.0)
        } else if is_gift {
            (0.8 * em, 0.4 * em, 0.45 * em, 0.8 * em, st.radius)
        } else {
            (0.35 * em, 0.3 * em, 0.3 * em, 0.95 * em, 1.15 * em)
        };
        let gap = 0.5 * em;
        let wrap = (bubble_max - pad_l - pad_r - icon_d - gap).max(20.0);
        let body = mk_gal(&label, st.fs, a(fg), wrap);
        let body_shadow = mk_shadow(&label, st.fs, wrap);
        let cw = icon_d + gap + body.size().x;
        let ch = body.size().y.max(icon_d);
        let bw = (cw + pad_l + pad_r).min(bubble_max);
        let bh = ch + pad_t + pad_b;
        let row_h = bh.max(if avatar { av_d } else { 0.0 });
        if avatar {
            push_avatar(ui, &mut prims, s.nick, s.user, 0.0, row_h - av_d, av_d, em, alpha);
        }
        let bx = av_w;
        if !none {
            prims.push(Prim::Rect {
                r: Rect::from_min_size(pos2(bx, 0.0), vec2(bw, bh)),
                cr: CornerRadius::same(radius.round().clamp(0.0, 255.0) as u8),
                fill: Some(a(bg)),
                stroke: None,
                glow: None,
            });
        }
        let ic = pos2(bx + pad_l + icon_d * 0.5, bh * 0.5);
        prims.push(Prim::Circle { c: ic, r: icon_d * 0.5, fill: a(Color32::WHITE) });
        prims.push(Prim::Icon { c: ic, r: icon_d * 0.27, icon, color: a(icon_col) });
        prims.push(Prim::Text {
            pos: pos2(bx + pad_l + icon_d + gap, (bh - body.size().y) * 0.5),
            g: body,
            color: a(fg),
            shadow: body_shadow,
        });
        return (prims, av_w + bw, row_h);
    }

    /* ---------- regular chat row ---------- */
    let (px, pt, pb) = if none { (0.0, 0.0, 0.0) } else { st.pad };
    let cw = (bubble_max - px * 2.0).max(24.0);
    let stacked = cfg.layout != "inline";
    let hfs = if stacked { st.fs * 0.84 } else { st.fs };
    let hue = hue_of(if s.user.is_empty() { s.nick } else { s.user });
    let name_col = match st.name_mode {
        1 => ui::hsl(hue, 0.70, 0.36),
        2 => st.text,
        _ => ui::hsl(hue, 0.85, 0.76),
    };

    struct Chip {
        w: f32,
        h: f32,
        g: Arc<Galley>,
        bg: Color32,
        radius: u8,
        text_x: f32,
        icon: Option<(Icon, Color32, f32, f32)>, // icon, colour, radius, centre x
    }
    let plain = |w: f32, h: f32, g: Arc<Galley>| Chip { w, h, g, bg: Color32::TRANSPARENT, radius: 0, text_x: 0.0, icon: None };
    let mut chips: Vec<Chip> = Vec::new();
    if show_tag {
        let (bg, fg) = platform_colors(s.platform);
        let own = 0.68 * hfs;
        let pad = 0.45 * own;
        let g = mk_gal(s.platform.short(), own, a(fg), 0.0);
        let h = 1.6 * own;
        chips.push(Chip { w: g.size().x + pad * 2.0, h, g, bg: a(bg), radius: (0.45 * own).round() as u8, text_x: pad, icon: None });
    }
    if cfg.badges {
        if let Some(lv) = s.level {
            let own = 0.78 * hfs;
            let pad = 0.55 * own;
            let g = mk_gal(&lv.to_string(), own, a(ui::c(0x10131a)), 0.0);
            let h = 1.55 * own;
            let w = (g.size().x + pad * 2.0).max(2.0 * own);
            let tx = (w - g.size().x) * 0.5;
            chips.push(Chip { w, h, g, bg: a(level_color(lv)), radius: (h * 0.5).round() as u8, text_x: tx, icon: None });
        }
        if let Some(tv) = s.team {
            let own = 0.78 * hfs;
            let g = mk_gal(&tv.to_string(), own, a(Color32::WHITE), 0.0);
            let h = 1.55 * own;
            let pad_l = 1.8 * own;
            let pad_r = 0.65 * own;
            chips.push(Chip {
                w: pad_l + g.size().x + pad_r,
                h,
                g,
                bg: a(team_color(tv)),
                radius: (h * 0.5).round() as u8,
                text_x: pad_l,
                icon: Some((Icon::Heart, a(Color32::WHITE), 0.62 * own, 0.66 * own)),
            });
        }
    }
    {
        let g = mk_gal(s.nick, hfs, a(name_col), 0.0);
        let w = g.size().x;
        let h = g.size().y;
        chips.push(plain(w, h, g));
    }

    // Flow layout of the header chips.
    let chip_gap = 0.3 * hfs;
    let mut places: Vec<(usize, f32)> = Vec::with_capacity(chips.len());
    let mut row_ws: Vec<f32> = Vec::new();
    let mut row_hs: Vec<f32> = Vec::new();
    let (mut fx, mut row) = (0.0f32, 0usize);
    for ch in &chips {
        if fx > 0.0 && fx + ch.w > cw + 0.01 {
            row += 1;
            fx = 0.0;
        }
        if row_ws.len() <= row {
            row_ws.push(0.0);
            row_hs.push(0.0);
        }
        places.push((row, fx));
        row_ws[row] = row_ws[row].max(fx + ch.w);
        row_hs[row] = row_hs[row].max(ch.h);
        fx += ch.w + chip_gap;
    }
    let mut row_ys: Vec<f32> = Vec::with_capacity(row_hs.len());
    let mut acc = 0.0;
    for h in &row_hs {
        row_ys.push(acc);
        acc += *h;
    }
    let head_h = acc;
    let head_w = row_ws.iter().cloned().fold(0.0f32, f32::max);

    // Body text.
    let has_body = !s.text.is_empty();
    let body = if has_body { Some(mk_gal(s.text, st.fs, a(st.text), cw)) } else { None };
    let body_shadow = if has_body { mk_shadow(s.text, st.fs, cw) } else { None };
    let body_w = body.as_ref().map(|g| g.size().x).unwrap_or(0.0);
    let body_h = body.as_ref().map(|g| g.size().y).unwrap_or(0.0);
    let head_gap = if has_body { if stacked { 0.12 * em } else { 0.16 * em } } else { 0.0 };
    let inner_w = head_w.max(body_w);
    let inner_h = head_h + head_gap + body_h;
    let bw = (inner_w + px * 2.0).min(bubble_max);
    let bh = inner_h + pt + pb;
    let row_h = bh.max(if avatar { av_d } else { 0.0 });

    if avatar {
        push_avatar(ui, &mut prims, s.nick, s.user, 0.0, row_h - av_d, av_d, em, alpha);
    }
    let bx = av_w;
    let bubble = Rect::from_min_size(pos2(bx, 0.0), vec2(bw, bh));
    if !none {
        let r = st.radius.round().clamp(0.0, 255.0) as u8;
        let tail = (st.radius.min(5.0 * ZOOM)).round().clamp(0.0, 255.0) as u8;
        let cr = CornerRadius {
            nw: r,
            ne: r,
            sw: if cfg.side == "right" { r } else { tail },
            se: if cfg.side == "right" { tail } else { r },
        };
        prims.push(Prim::Rect { r: bubble, cr, fill: st.fill.map(a), stroke: None, glow: st.glow.map(a) });
        if let Some(mut b) = st.border {
            b.color = a(b.color);
            prims.push(Prim::Rect { r: bubble, cr, fill: None, stroke: Some(b), glow: None });
        }
    }
    // Header chips.
    for (i, ch) in chips.iter().enumerate() {
        let (r_idx, x) = places[i];
        let rh = row_hs[r_idx];
        let y = row_ys[r_idx] + (rh - ch.h) * 0.5;
        let ox = bx + px + x;
        if ch.bg != Color32::TRANSPARENT {
            prims.push(Prim::Rect {
                r: Rect::from_min_size(pos2(ox, pt + y), vec2(ch.w, ch.h)),
                cr: CornerRadius::same(ch.radius),
                fill: Some(ch.bg),
                stroke: None,
                glow: None,
            });
        }
        if let Some((icon, col, ir, ix)) = ch.icon {
            prims.push(Prim::Icon { c: pos2(ox + ix, pt + y + ch.h * 0.5), r: ir, icon, color: col });
        }
        let ty = pt + y + (ch.h - ch.g.size().y) * 0.5;
        prims.push(Prim::Text {
            pos: pos2(ox + ch.text_x, ty),
            g: ch.g.clone(),
            color: a(name_col),
            shadow: None,
        });
    }
    if let Some(b) = body {
        prims.push(Prim::Text {
            pos: pos2(bx + px, pt + head_h + head_gap),
            g: b,
            color: a(st.text),
            shadow: body_shadow,
        });
    }
    (prims, av_w + bw, row_h)
}

/* ------------------------------------------------------------------ */
/* Entry animation helpers                                             */
/* ------------------------------------------------------------------ */

fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

fn ease_out_back(t: f32) -> f32 {
    const C1: f32 = 1.70158;
    const C3: f32 = C1 + 1.0;
    let u = t - 1.0;
    1.0 + C3 * u * u * u + C1 * u * u
}

fn entry_alpha(anim: &str, t: f32) -> f32 {
    match anim {
        "fade" => ease_out_cubic(t),
        "pop" => (t / 0.35).min(1.0),
        "bounce" => {
            if t < 0.45 {
                ((t / 0.45) * 1.4).min(1.0)
            } else {
                1.0
            }
        }
        _ => (t / 0.4).min(1.0),
    }
}

/// Screen-space offset and scale for an entering row (CSS keyframes of `feed.css`, approximated).
fn entry_motion(anim: &str, t: f32, em: f32, side_right: bool) -> (Vec2, Vec2) {
    match anim {
        "slide" => {
            let e = ease_out_cubic(t);
            (vec2(if side_right { 1.0 } else { -1.0 } * (1.0 - e) * 2.5 * em, 0.0), vec2(1.0, 1.0))
        }
        "rise" => {
            let e = ease_out_cubic(t);
            (vec2(0.0, (1.0 - e) * 1.4 * em), vec2(1.0, 1.0))
        }
        "pop" => {
            let s = 0.55 + 0.45 * ease_out_back(t);
            (vec2(0.0, 0.0), vec2(s, s))
        }
        "bounce" => {
            let (y, s) = if t < 0.45 {
                let u = t / 0.45;
                (1.6 + (-0.45 - 1.6) * ease_out_cubic(u), 0.9 + 0.1 * u)
            } else if t < 0.70 {
                let u = (t - 0.45) / 0.25;
                (-0.45 + (0.18 + 0.45) * u, 1.0)
            } else {
                let u = (t - 0.70) / 0.30;
                (0.18 + (0.0 - 0.18) * ease_out_cubic(u), 1.0)
            };
            (vec2(0.0, y * em), vec2(s, s))
        }
        "flip" => {
            let sy = (0.08 + 0.92 * ease_out_back(t)).max(0.02);
            (vec2(0.0, 0.0), vec2(1.0, sy))
        }
        _ => (vec2(0.0, 0.0), vec2(1.0, 1.0)),
    }
}

/* ------------------------------------------------------------------ */
/* Sample rows for "Kirim contoh ke OBS" (`sampleRows` upstream)       */
/* ------------------------------------------------------------------ */

pub fn obs_sample_rows(feed: &LiveFeed) -> Vec<FeedRow> {
    let t = now_ms();
    let mk = |kind: RowKind, nick: &str, user: &str, text: &str, level: Option<u32>, team: Option<u32>, count: Option<i64>, image: Option<String>| FeedRow {
        id: feed.next_id(),
        t,
        platform: Platform::Tiktok,
        source: None,
        no: None,
        kind,
        nick: nick.to_string(),
        user: user.to_string(),
        text: text.to_string(),
        avatar: None,
        parts: None,
        paid: None,
        level,
        role: None,
        team,
        image,
        count,
    };
    vec![
        mk(RowKind::Chat, "Rani", "contoh1", "Halo kak, semangat live-nya!", Some(12), Some(8), None, None),
        mk(RowKind::Gift, "Bagas", "contoh2", "mengirim Rose", None, None, Some(5), Some(SAMPLE_GIFT_IMAGE.to_string())),
        mk(RowKind::Follow, "Yoga", "contoh4", "", None, None, None, None),
        mk(RowKind::Share, "Nadia", "contoh5", "", None, None, None, None),
        mk(
            RowKind::Chat,
            "Dewi Lestari",
            "contoh3",
            "Ini contoh komentar yang lebih panjang untuk melihat batas lebar bubble dan cara teksnya turun ke baris berikutnya.",
            Some(27),
            None,
            None,
            None,
        ),
    ]
}

/* ------------------------------------------------------------------ */
/* Impl: preview + page                                                */
/* ------------------------------------------------------------------ */

impl App {
    pub(crate) fn preview_add(&mut self, ctx: &Context) {
        let keep = (self.settings.obs.lines as usize).clamp(1, 4);
        let idx = self.sample_idx % SAMPLES.len();
        self.sample_idx = self.sample_idx.wrapping_add(1);
        self.preview_rows.push(idx);
        self.preview_born.push(Some(Instant::now()));
        while self.preview_rows.len() > keep {
            self.preview_rows.remove(0);
            self.preview_born.remove(0);
        }
        ctx.request_repaint();
    }

    fn obs_preview(&mut self, ui: &mut Ui, ctx: &Context, cfg: &ObsConfig) {
        // Restart the entry animation when the look changes (like the `useEffect` in ObsPage.tsx).
        let sig = (cfg.anim.clone(), cfg.anim_ms, cfg.bubble.clone());
        if sig != self.preview_cfg_sig {
            self.preview_cfg_sig = sig;
            self.preview_pending = Some(Instant::now() + Duration::from_millis(120));
            ctx.request_repaint_after(Duration::from_millis(130));
        }
        if let Some(t) = self.preview_pending {
            if Instant::now() >= t {
                self.preview_pending = None;
                self.preview_add(ctx);
            }
        }
        let keep = (cfg.lines as usize).clamp(1, 4);
        while self.preview_rows.len() > keep {
            self.preview_rows.remove(0);
            self.preview_born.remove(0);
        }

        let p = *ui::upal(ui);
        let w = ui.available_width();
        let h = 236.0;
        let (stage, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
        let clip = ui.painter().with_clip_rect(stage);
        let stage_cr = CornerRadius::same(12);

        // Backdrop resembling a game scene so bubble opacity is visible.
        let top = ui::c(0x5c86b8);
        let bot = ui::c(0xc99e8d);
        let strips = 18;
        for i in 0..strips {
            let t0 = i as f32 / strips as f32;
            let t1 = (i + 1) as f32 / strips as f32;
            let r = Rect::from_min_max(pos2(stage.left(), stage.top() + h * t0), pos2(stage.right(), stage.top() + h * t1 + 1.0));
            clip.rect_filled(r, 0.0, ui::mix(top, bot, (t0 + t1) * 0.5));
        }
        clip.add(egui::Shape::ellipse_filled(pos2(stage.left() + w * 0.25, stage.top() + h * 0.80), vec2(w * 0.32, h * 0.30), ui::c(0x2f6a4c)));
        clip.add(egui::Shape::ellipse_filled(pos2(stage.left() + w * 0.85, stage.top() + h * 0.84), vec2(w * 0.38, h * 0.28), ui::c(0x27594a)));
        clip.rect_filled(
            Rect::from_min_max(pos2(stage.left(), stage.bottom() - h * 0.26), pos2(stage.right(), stage.bottom())),
            0.0,
            ui::c(0x1c3a2c),
        );

        let content = Rect::from_min_max(
            pos2(stage.left() + 16.0, stage.top() + 14.0),
            pos2(stage.right() - 16.0, stage.bottom() - 14.0),
        );
        let max_w = (content.width() * (cfg.max_width.clamp(30, 100) as f32 / 100.0)).max(60.0);
        let show_tag = cfg.tag == "on";
        let now = Instant::now();
        let em = cfg.size as f32 * ZOOM;

        struct Built {
            prims: Vec<Prim>,
            w: f32,
            h: f32,
            anim: Option<f32>,
        }
        let count = self.preview_rows.len();
        let mut built: Vec<Built> = Vec::with_capacity(count);
        for (i, &si) in self.preview_rows.iter().enumerate() {
            let s = &SAMPLES[si % SAMPLES.len()];
            let born = self.preview_born.get(i).copied().flatten();
            let mut alpha = 1.0;
            let mut anim_t: Option<f32> = None;
            if let (Some(b), true) = (born, cfg.anim != "none") {
                let dur = (cfg.anim_ms as f32 / 1000.0).max(0.05);
                let t = ((now.saturating_duration_since(b)).as_secs_f32() / dur).clamp(0.0, 1.0);
                if t < 1.0 {
                    alpha = entry_alpha(&cfg.anim, t);
                    anim_t = Some(t);
                    ctx.request_repaint_after(Duration::from_millis(16));
                }
            }
            let (prims, rw, rh) = build_row(ui, cfg, s, max_w, show_tag, alpha);
            built.push(Built { prims, w: rw, h: rh, anim: anim_t });
        }

        let gap = cfg.gap as f32 * ZOOM;
        let total_h: f32 = built.iter().map(|b| b.h).sum::<f32>() + gap * (built.len().saturating_sub(1)) as f32;
        let mut y = if cfg.align == "top" { content.top() } else { content.bottom() - total_h };
        for b in &built {
            let x = if cfg.side == "right" { content.right() - b.w } else { content.left() };
            let (offset, scale) = match b.anim {
                Some(t) => entry_motion(cfg.anim.as_str(), t, em, cfg.side == "right"),
                None => (vec2(0.0, 0.0), vec2(1.0, 1.0)),
            };
            let xf = Xf {
                origin: pos2(x, y),
                scale,
                offset,
            };
            paint_prims(&clip, &b.prims, &xf);
            y += b.h + gap;
        }

        // Mask the square corners of the clipped backdrop with the page background, then add a thin border.
        ui.painter()
            .rect_stroke(stage.shrink(0.5), stage_cr, Stroke::new(10.0, p.bg), StrokeKind::Inside);
        ui.painter()
            .rect_stroke(stage.shrink(1.0), stage_cr, Stroke::new(1.0, ui::fade(p.line, 0.9)), StrokeKind::Inside);

        // "Coba animasi" button floating in the top-right corner of the stage.
        let play_rect = Rect::from_min_size(pos2(stage.right() - 8.0 - 112.0, stage.top() + 8.0), vec2(112.0, 28.0));
        let mut child = ui.new_child(UiBuilder::new().max_rect(play_rect).layout(Layout::right_to_left(Align::Center)));
        if ui::btn_small(&mut child, "Coba animasi", Btn::Soft, true, false).clicked() {
            self.preview_add(ctx);
        }
        ui.add_space(8.0);
    }

    fn send_sample_to_obs(&mut self) {
        let feed = self.feed.clone();
        self.rt.spawn(async move {
            for row in obs_sample_rows(&feed) {
                feed.send_rows(vec![row]);
                tokio::time::sleep(Duration::from_millis(700)).await;
            }
        });
    }

    pub(crate) fn page_obs(&mut self, ui: &mut Ui, ctx: &Context) {
        let s = self.settings.clone();
        let cfg = s.obs.clone();
        let info = self.overlay_info.clone();
        let url = info.urls.first().cloned();

        /* ---------- activation + address ---------- */
        let mut toggle: Option<bool> = None;
        let mut send_test = false;
        let mut copy_key: Option<String> = None;
        group_with(
            ui,
            None,
            if s.overlay_enabled {
                None
            } else {
                Some("Nyalakan untuk mendapatkan alamat yang dipasang di OBS.")
            },
            |ui| {
                toggle = ui::toggle_row(ui, "Aktifkan overlay", None, s.overlay_enabled, "overlayEnabled");
                if s.overlay_enabled {
                    if let Some(u) = &url {
                        ui.add_space(4.0);
                        ui::steps(
                            ui,
                            &[
                                "Di OBS, tambah source Browser.",
                                "Tempel alamat ini di kolom URL.",
                                "Atur ukurannya, misalnya 500 × 700. Tampilannya diatur dari halaman ini.",
                            ],
                        );
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                            let copied = matches!(&self.copied, Some((k, t)) if k == "overlay-url" && t.elapsed().as_millis() <= 1_500);
                            if ui::btn(ui, if copied { "Tersalin" } else { "Salin alamat" }, Btn::Primary, true).clicked() {
                                copy_key = Some(u.clone());
                            }
                            if ui::btn(ui, "Kirim contoh ke OBS", Btn::Soft, true).clicked() {
                                send_test = true;
                            }
                        });
                    }
                    ui.add_space(6.0);
                    server_status(ui, &info, "Belum ada OBS yang terhubung", |_| "OBS terhubung".to_string());
                }
            },
        );
        if let Some(v) = toggle {
            self.patch(ctx, |st| st.overlay_enabled = v);
        }
        if let Some(u) = copy_key {
            ctx.copy_text(u);
            self.copied = Some(("overlay-url".into(), Instant::now()));
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if send_test {
            self.send_sample_to_obs();
        }

        /* ---------- preview ---------- */
        self.obs_preview(ui, ctx, &cfg);

        /* ---------- bubble ---------- */
        group_with(ui, Some("Bubble"), None, |ui| {
            let p = *ui::upal(ui);
            if let Some(v) = ui::choices_grid(ui, "obsBubble", &BUBBLE_OPTS, &cfg.bubble) {
                self.patch(ctx, |st| st.obs.bubble = v.into());
            }
            if matches!(cfg.bubble.as_str(), "gradient" | "outline" | "neon") {
                ui.add_space(4.0);
                caption(ui, "Warna");
                let mut list: Vec<String> = ACCENTS.iter().map(|a| a.to_string()).collect();
                if !list.iter().any(|a| a.eq_ignore_ascii_case(&cfg.accent)) {
                    list.push(cfg.accent.clone());
                }
                let mut chosen: Option<String> = None;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    for a in &list {
                        let (rect, resp) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
                        let center = rect.center();
                        let on = a.eq_ignore_ascii_case(&cfg.accent);
                        if on {
                            ui.painter().circle_stroke(center, 12.0, Stroke::new(2.0, p.text));
                        }
                        ui.painter().circle_filled(center, 9.0, ui::hex_color(a));
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        if resp.clicked() && !on {
                            chosen = Some(a.clone());
                        }
                    }
                });
                if let Some(a) = chosen {
                    self.patch(ctx, |st| st.obs.accent = a);
                }
            }
            ui.add_space(4.0);
            let mut mw = cfg.max_width.clamp(30, 100);
            if ui::slider_row(ui, "Panjang maksimal", &format!("{mw}% lebar"), &mut mw, 30..=100, 5) {
                self.patch(ctx, |st| st.obs.max_width = mw);
            }
            let mut cl = cfg.clamp.min(10);
            let cl_text = if cl == 0 { "Tanpa batas".to_string() } else { format!("{cl} baris") };
            if ui::slider_row(ui, "Baris teks maksimal", &cl_text, &mut cl, 0..=10, 1) {
                self.patch(ctx, |st| st.obs.clamp = cl);
            }
            if cfg.bubble != "none" {
                let mut op = cfg.opacity.clamp(20, 100);
                if ui::slider_row(ui, "Kepekatan", &format!("{op}%"), &mut op, 20..=100, 5) {
                    self.patch(ctx, |st| st.obs.opacity = op);
                }
                let mut rd = cfg.radius.min(40);
                if ui::slider_row(ui, "Lengkung sudut", &format!("{rd} px"), &mut rd, 0..=40, 1) {
                    self.patch(ctx, |st| st.obs.radius = rd);
                }
            }
        });

        /* ---------- entry animation ---------- */
        group_with(
            ui,
            Some("Animasi masuk"),
            if cfg.anim == "none" {
                Some("Tanpa animasi, overlay paling ringan untuk komputer spesifikasi rendah.")
            } else {
                None
            },
            |ui| {
                if let Some(v) = ui::choices_grid(ui, "obsAnim", &ANIM_OPTS, &cfg.anim) {
                    self.patch(ctx, |st| st.obs.anim = v.into());
                }
                if cfg.anim != "none" {
                    ui.add_space(4.0);
                    let mut ms = cfg.anim_ms.clamp(100, 1500);
                    let text = fmt_seconds_id(ms);
                    if ui::slider_row(ui, "Durasi", &text, &mut ms, 100..=1500, 50) {
                        self.patch(ctx, |st| st.obs.anim_ms = ms);
                    }
                }
            },
        );

        /* ---------- position and size ---------- */
        group_with(ui, Some("Posisi dan ukuran"), None, |ui| {
            if let Some(v) = ui::segmented(ui, "obsSide", &[("Kiri", "left"), ("Kanan", "right")], &cfg.side) {
                self.patch(ctx, |st| st.obs.side = v.into());
            }
            ui.add_space(3.0);
            if let Some(v) = ui::segmented(ui, "obsAlign", &[("Bawah", "bottom"), ("Atas", "top")], &cfg.align) {
                self.patch(ctx, |st| st.obs.align = v.into());
            }
            ui.add_space(3.0);
            if let Some(v) = ui::segmented(ui, "obsLayout", &[("Di atas", "stacked"), ("Sebaris", "inline")], &cfg.layout) {
                self.patch(ctx, |st| st.obs.layout = v.into());
            }
            ui.add_space(6.0);
            let mut sz = cfg.size.clamp(12, 60);
            if ui::slider_row(ui, "Ukuran teks", &format!("{sz} px"), &mut sz, 12..=60, 1) {
                self.patch(ctx, |st| st.obs.size = sz);
            }
            let mut gp = cfg.gap.min(40);
            if ui::slider_row(ui, "Jarak antar komentar", &format!("{gp} px"), &mut gp, 0..=40, 1) {
                self.patch(ctx, |st| st.obs.gap = gp);
            }
            let mut ln = cfg.lines.clamp(1, 30);
            if ui::slider_row(ui, "Jumlah komentar", &format!("Maks. {ln}"), &mut ln, 1..=30, 1) {
                self.patch(ctx, |st| st.obs.lines = ln);
            }
            let mut fd = cfg.fade.min(120);
            let fd_text = if fd == 0 { "Tidak".to_string() } else { format!("{fd} detik") };
            if ui::slider_row(ui, "Hilang otomatis", &fd_text, &mut fd, 0..=120, 5) {
                self.patch(ctx, |st| st.obs.fade = fd);
            }
        });

        /* ---------- what is shown ---------- */
        group_with(
            ui,
            Some("Yang ditampilkan"),
            Some("Semua komentar tampil tanpa penyaring kata. Jangan perlihatkan alamat overlay di siaran."),
            |ui| {
                if let Some(v) = ui::toggle_row(ui, "Foto profil", None, cfg.avatar, "obsAvatar") {
                    self.patch(ctx, |st| st.obs.avatar = v);
                }
                if let Some(v) = ui::toggle_row(ui, "Level dan badge team", None, cfg.badges, "obsBadges") {
                    self.patch(ctx, |st| st.obs.badges = v);
                }
                if let Some(v) = ui::toggle_row(ui, "Gift", None, cfg.gift, "obsGift") {
                    self.patch(ctx, |st| st.obs.gift = v);
                }
                if let Some(v) = ui::toggle_row(ui, "Follow", None, cfg.follow, "obsFollow") {
                    self.patch(ctx, |st| st.obs.follow = v);
                }
                if let Some(v) = ui::toggle_row(ui, "Share", None, cfg.share, "obsShare") {
                    self.patch(ctx, |st| st.obs.share = v);
                }
                ui.add_space(4.0);
                if let Some(v) = ui::segmented(ui, "obsTag", &[("Otomatis", "auto"), ("Selalu", "on"), ("Mati", "off")], &cfg.tag) {
                    self.patch(ctx, |st| st.obs.tag = v.into());
                }
                if cfg.tag != "off" {
                    ui.add_space(4.0);
                    if let Some(v) = ui::segmented(ui, "obsTagStyle", &[("Logo", "logo"), ("Singkatan", "text")], &cfg.tag_style) {
                        self.patch(ctx, |st| st.obs.tag_style = v.into());
                    }
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seconds_use_indonesian_decimal_comma() {
        assert_eq!(fmt_seconds_id(350), "0,35 detik");
        assert_eq!(fmt_seconds_id(1500), "1,5 detik");
        assert_eq!(fmt_seconds_id(1000), "1 detik");
        assert_eq!(fmt_seconds_id(100), "0,1 detik");
    }

    #[test]
    fn accent_vars_choose_readable_text() {
        let (_, _, on_light) = accent_vars("#ffd23f");
        assert_eq!(on_light, ui::c(0x12141b));
        let (_, _, on_dark) = accent_vars("#4f9cff");
        assert_eq!(on_dark, Color32::WHITE);
    }

    #[test]
    fn entry_animations_start_and_end_cleanly() {
        assert!(entry_alpha("fade", 0.0) <= 0.001);
        assert!((entry_alpha("fade", 1.0) - 1.0).abs() < 0.001);
        assert!((entry_alpha("pop", 0.5) - 1.0).abs() < 0.001);
        for anim in ["pop", "bounce", "slide", "rise", "flip", "fade"] {
            let (off, scale) = entry_motion(anim, 1.0, 13.0, false);
            assert!(off.length() < 0.8, "{anim}: {off:?}");
            assert!((scale.x - 1.0).abs() < 0.02 && (scale.y - 1.0).abs() < 0.02, "{anim}: {scale:?}");
        }
    }

    #[test]
    fn preview_style_follows_bubble_choice() {
        let mut cfg = ObsConfig::default();
        cfg.bubble = "gradient".into();
        cfg.accent = "#ffd23f".into();
        let st = preview_style(&cfg);
        assert_eq!(st.text, ui::c(0x12141b));
        assert_eq!(st.name_mode, 2);
        cfg.bubble = "light".into();
        let st = preview_style(&cfg);
        assert_eq!(st.text, ui::c(0x171a22));
        assert_eq!(st.name_mode, 1);
        cfg.bubble = "none".into();
        let st = preview_style(&cfg);
        assert!(st.fill.is_none() && st.shadow && st.radius == 0.0);
    }

    #[test]
    fn sample_rows_cover_every_notice_kind() {
        let feed = LiveFeed::new(Settings::default().sources);
        let rows = obs_sample_rows(&feed);
        assert_eq!(rows.len(), 5);
        assert_eq!(rows.iter().filter(|r| r.kind == RowKind::Chat).count(), 2);
        assert!(rows.iter().any(|r| r.kind == RowKind::Gift && r.count == Some(5)));
        assert!(rows.iter().any(|r| r.kind == RowKind::Follow));
        assert!(rows.iter().any(|r| r.kind == RowKind::Share));
        let ids: std::collections::HashSet<_> = rows.iter().map(|r| r.id.clone()).collect();
        assert_eq!(ids.len(), 5);
    }
}
