//! Main view: source rows, "Tambah live", gift strip, chat list, join ticker and watermark.
//! Mirrors `App.tsx`, `SourceCard`, `GiftStrip`, `CommentList` and `EventTicker` of the original app.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use eframe::egui::{
    self, Align, Color32, Context, CornerRadius, FontId, Galley, Key, Layout, Margin, Mesh, Painter, Pos2, Rect, ScrollArea, Sense,
    Stroke, StrokeKind, TextEdit, TextureId, Ui, pos2, vec2,
};
use eframe::egui::text::{LayoutJob, TextFormat};

use crate::app::{App, GiftView, LiveRow, MAX_GIFTS};
use crate::avatars::{Avatars, PRUNE_AT};
use crate::model::*;
use crate::ui::{self, Btn, Icon, Pal};

#[derive(Default)]
pub struct ChatLayout {
    pub key: u64,
    pub body: Option<Arc<Galley>>,
    pub compact: Option<Arc<Galley>>,
}

fn cache_key(width: f32, dark: bool) -> u64 {
    ((width * 8.0).round().max(0.0) as u64) | ((dark as u64) << 60)
}

/* ------------------------------------------------------------------ */
/* Small helpers                                                       */
/* ------------------------------------------------------------------ */

pub fn compact_num(n: i64) -> String {
    if n < 10_000 {
        n.to_string()
    } else if n < 1_000_000 {
        format!("{}k", trim1(n as f64 / 1_000.0))
    } else {
        format!("{}Jt", trim1(n as f64 / 1_000_000.0))
    }
}

fn trim1(v: f64) -> String {
    let s = format!("{:.1}", v);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

pub fn truncate_chars(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(n).collect();
        out.push('…');
        out
    }
}

fn initials(nick: &str, user: &str) -> String {
    let src = if nick.trim().is_empty() { user } else { nick };
    let words: Vec<&str> = src.split_whitespace().filter(|w| !w.is_empty()).collect();
    let mut out = String::new();
    for w in words.iter().take(2) {
        if let Some(ch) = w.chars().next() {
            out.extend(ch.to_uppercase());
        }
    }
    if out.is_empty() {
        "?".into()
    } else {
        out
    }
}

pub fn hue_of(s: &str) -> f32 {
    let mut h: u32 = 0;
    for ch in s.chars() {
        h = (h.wrapping_mul(31).wrapping_add(ch as u32)) % 360;
    }
    h as f32
}

fn name_color(nick: &str, user: &str, p: &Pal) -> Color32 {
    let key = if nick.trim().is_empty() { user } else { nick };
    let h = hue_of(key);
    if p.dark {
        ui::hsl(h, 0.72, 0.76)
    } else {
        ui::hsl(h, 0.68, 0.36)
    }
}

fn tag_colors(pl: Platform) -> (Color32, Color32) {
    match pl {
        Platform::Tiktok => (ui::c(0x25f4ee), ui::c(0x06222b)),
        Platform::Youtube => (ui::c(0xff0033), Color32::WHITE),
        Platform::Twitch => (ui::c(0x9146ff), Color32::WHITE),
        Platform::Kick => (ui::c(0x53fc18), ui::c(0x0b1f04)),
    }
}

fn level_color(n: u32) -> Color32 {
    let (a, b) = match n {
        0..=9 => (0xc4d2e2, 0x93a9c1),
        10..=19 => (0x8fd6ff, 0x4ba6f5),
        20..=29 => (0x8ff0bd, 0x37c581),
        30..=39 => (0xffdc7a, 0xffae2e),
        _ => (0xffa9d2, 0xff5f9e),
    };
    ui::mix(ui::c(a), ui::c(b), 0.45)
}

fn team_color(n: u32) -> Color32 {
    if n >= 30 {
        ui::mix(ui::c(0xd6244f), ui::c(0xff6a3d), 0.5)
    } else if n >= 15 {
        ui::mix(ui::c(0xe03e1a), ui::c(0xff6a3d), 0.5)
    } else {
        ui::mix(ui::c(0xe8590c), ui::c(0xf7762b), 0.5)
    }
}

fn role_color(role: Role) -> Color32 {
    match role {
        Role::Host => ui::c(0xd3264f),
        Role::Mod => ui::c(0x0b7d4c),
        Role::Vip => ui::c(0xb0359f),
        Role::Sub => ui::c(0x6d4bd8),
    }
}

/// Text, background and foreground colour of the "paid" pill (`paidLabel` upstream).
pub fn paid_style(paid: &PaidInfo, p: &Pal) -> (String, Color32, Color32) {
    let amount = paid.amount.clone().map(|a| a.trim().to_string()).filter(|a| !a.is_empty());
    match paid.kind {
        PaidKind::Member => (amount.unwrap_or_else(|| "Member baru".into()), ui::c(0x63e0a0), ui::c(0x03301b)),
        PaidKind::Gift => (amount.map(|a| format!("Gift {a}")).unwrap_or_else(|| "Gift".into()), ui::c(0xffbf47), ui::c(0x1d1300)),
        PaidKind::Sticker => (amount.map(|a| format!("Sticker {a}")).unwrap_or_else(|| "Sticker".into()), ui::c(0xffbf47), ui::c(0x1d1300)),
        PaidKind::Superchat => (amount.unwrap_or_else(|| "Super Chat".into()), p.accent, p.on_accent),
    }
}

pub fn fit_galley(ui: &Ui, text: &str, size: f32, color: Color32, max_w: f32) -> Arc<Galley> {
    let g = ui::lay(ui, text, size, color);
    if g.size().x <= max_w || text.is_empty() {
        return g;
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let s: String = chars[..mid].iter().collect::<String>() + "…";
        if ui::lay(ui, s, size, color).size().x <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let s: String = chars[..lo].iter().collect::<String>() + "…";
    ui::lay(ui, s, size, color)
}

fn text_job(max_w: f32, fs: f32) -> LayoutJob {
    let mut job = LayoutJob::simple(String::new(), FontId::proportional(fs), Color32::WHITE, max_w);
    job.sections.clear();
    job.text.clear();
    job
}

fn job_part(job: &mut LayoutJob, text: &str, fs: f32, color: Color32) {
    if text.is_empty() {
        return;
    }
    job.append(
        text,
        0.0,
        TextFormat {
            font_id: FontId::proportional(fs),
            color,
            ..Default::default()
        },
    );
}

fn job_part_bg(job: &mut LayoutJob, text: &str, fs: f32, color: Color32, bg: Color32) {
    if text.is_empty() {
        return;
    }
    job.append(
        text,
        0.0,
        TextFormat {
            font_id: FontId::proportional(fs),
            color,
            background: bg,
            ..Default::default()
        },
    );
}

fn flow_place(x: &mut f32, y: &mut f32, row_h: &mut f32, max_w: f32, w: f32, h: f32) -> (f32, f32) {
    const GAP: f32 = 4.0;
    if *x > 0.0 && *x + w > max_w + 0.5 {
        *x = 0.0;
        *y += *row_h + GAP;
        *row_h = 0.0;
    }
    let pos = (*x, *y);
    *x += w + GAP;
    *row_h = row_h.max(h);
    pos
}

/* ------------------------------------------------------------------ */
/* Painted pills                                                       */
/* ------------------------------------------------------------------ */

struct PillSpec {
    g: Arc<Galley>,
    bg: Color32,
    fg: Color32,
    w: f32,
    h: f32,
    pad_x: f32,
    radius: u8,
    icon: Option<(Icon, Color32, f32)>,
    tip: Option<String>,
}

impl PillSpec {
    #[allow(clippy::too_many_arguments)]
    fn new(ui: &Ui, text: &str, font_size: f32, bg: Color32, fg: Color32, pad_x: f32, h: f32, radius: u8, icon: Option<(Icon, Color32, f32)>, tip: Option<String>) -> Self {
        let g = ui::lay(ui, text, font_size, fg);
        let icon_w = icon.map(|(_, _, s)| s + 3.0).unwrap_or(0.0);
        let w = pad_x * 2.0 + icon_w + g.size().x;
        Self { g, bg, fg, w, h, pad_x, radius, icon, tip }
    }

    fn paint(&self, painter: &egui::Painter, pos: egui::Pos2) {
        let r = Rect::from_min_size(pos, vec2(self.w, self.h));
        painter.rect_filled(r, CornerRadius::same(self.radius), self.bg);
        let mut tx = r.left() + self.pad_x;
        if let Some((icon, col, s)) = self.icon {
            ui::paint_icon(painter, pos2(tx + s * 0.5, r.center().y), s * 0.55, icon, col);
            tx += s + 3.0;
        }
        let ty = r.center().y - self.g.size().y * 0.5;
        let tw = self.g.size().x;
        painter.galley(pos2(tx, ty), self.g.clone(), self.fg);
        // Re-tint: galleys carry their own colour, which was set to `fg` when laid out.
        let _ = tw;
    }
}

enum HeadItem {
    Pill(PillSpec),
    Name(Arc<Galley>),
}

/* ------------------------------------------------------------------ */
/* Chat row painting                                                   */
/* ------------------------------------------------------------------ */

fn build_compact_job(item: &ChatItem, st: &Settings, p: &Pal, multi: bool, width: f32) -> LayoutJob {
    let fs = st.font_size as f32;
    let mut job = text_job(width, fs);
    let small = (fs - 1.5).max(9.0);
    if multi {
        let (bg, fg) = tag_colors(item.platform);
        let label = match item.no {
            Some(n) => format!("{}{}", item.platform.short(), n),
            None => item.platform.short().to_string(),
        };
        job_part_bg(&mut job, &format!(" {label} "), small, fg, bg);
        job_part(&mut job, " ", fs, p.text);
    }
    if st.show_level {
        if let Some(lv) = item.level {
            job_part_bg(&mut job, &format!(" {lv} "), small, ui::c(0x10131a), level_color(lv));
            job_part(&mut job, " ", fs, p.text);
        }
        if let Some(role) = item.role {
            job_part_bg(&mut job, &format!(" {} ", role.label()), small, Color32::WHITE, role_color(role));
            job_part(&mut job, " ", fs, p.text);
        }
    }
    if st.show_team {
        if let Some(team) = item.team {
            job_part_bg(&mut job, &format!(" team {team} "), small, Color32::WHITE, team_color(team));
            job_part(&mut job, " ", fs, p.text);
        }
    }
    if let Some(paid) = &item.paid {
        let (label, bg, fg) = paid_style(paid, p);
        job_part_bg(&mut job, &format!(" {label} "), small, fg, bg);
        job_part(&mut job, " ", fs, p.text);
    }
    let nc = name_color(&item.nick, &item.user, p);
    job_part(&mut job, &format!("{} ", item.nick), fs, nc);
    job_part(&mut job, &item.text, fs, p.text);
    job
}

/// Draw a circular avatar from a square texture (centre-cropped, 24-segment fan).
fn paint_avatar_image(painter: &Painter, center: Pos2, radius: f32, tex: TextureId) {
    const N: usize = 24;
    let mut mesh = Mesh::default();
    mesh.texture_id = tex;
    mesh.vertices.push(egui::epaint::Vertex {
        pos: center,
        uv: pos2(0.5, 0.5),
        color: Color32::WHITE,
    });
    for i in 0..=N {
        let a = std::f32::consts::TAU * i as f32 / N as f32;
        let (s, c) = a.sin_cos();
        mesh.vertices.push(egui::epaint::Vertex {
            pos: pos2(center.x + c * radius, center.y + s * radius),
            uv: pos2(0.5 + 0.5 * c, 0.5 + 0.5 * s),
            color: Color32::WHITE,
        });
    }
    for i in 1..=N as u32 {
        mesh.indices.extend_from_slice(&[0, i, i + 1]);
    }
    painter.add(mesh);
}

#[allow(clippy::too_many_arguments)]
fn paint_chat_row(
    ui: &mut Ui,
    cache: &mut HashMap<u64, ChatLayout>,
    avatars: &mut Avatars,
    st: &Settings,
    p: &Pal,
    item: &ChatItem,
    row_w: f32,
    multi: bool,
) {
    let fs = st.font_size as f32;
    let dark = p.dark;

    /* ---------- compact style: one wrapped rich line ---------- */
    if st.chat_style == "compact" {
        let key = cache_key(row_w, dark);
        let entry = cache.entry(item.id).or_default();
        if entry.key != key || entry.compact.is_none() {
            let job = build_compact_job(item, st, p, multi, (row_w - 6.0).max(40.0));
            entry.key = key;
            entry.compact = Some(ui.painter().layout_job(job));
            entry.body = None;
        }
        let g = entry.compact.clone().unwrap();
        let h = g.size().y + 6.0;
        let (rect, _) = ui.allocate_exact_size(vec2(row_w, h), Sense::hover());
        ui.painter().galley(pos2(rect.left() + 3.0, rect.top() + 3.0), g, p.text);
        return;
    }

    /* ---------- bubble style ---------- */
    let notice = item.notice.as_deref();
    let show_avatar = !st.hide_avatars;
    let av_d = 34.0;
    let av_gap = 8.0;
    let content_max = (row_w - if show_avatar { av_d + av_gap } else { 0.0 }).max(80.0);
    let pad_x = 10.0;
    let wrap_w = (content_max - pad_x * 2.0).max(40.0);

    let (text_col, fill, border, icon): (Color32, Option<Color32>, Option<Stroke>, Option<(Icon, Color32, f32)>) = match notice {
        Some("gift") => (ui::c(0x2e1500), Some(ui::mix(ui::c(0xffd45e), ui::c(0xff9f43), 0.5)), None, Some((Icon::Gift, ui::c(0x2e1500), 9.0))),
        Some("follow") => (Color32::WHITE, Some(ui::c(0x1f6fe0)), None, Some((Icon::Heart, Color32::WHITE, 8.0))),
        Some("share") => (Color32::WHITE, Some(ui::c(0x0b7d4c)), None, Some((Icon::Heart, Color32::WHITE, 8.0))),
        _ => {
            let paid = item.paid.is_some();
            let b = if paid {
                Some(Stroke::new(1.5, ui::c(0xffbf47)))
            } else {
                Some(Stroke::new(1.0, p.line))
            };
            (p.text, Some(p.surface), b, None)
        }
    };
    let notice_w = icon.map(|(_, _, s)| s * 2.0 + 6.0).unwrap_or(0.0);
    let body_wrap = (wrap_w - notice_w).max(40.0);

    let key = cache_key(wrap_w, dark);
    let entry = cache.entry(item.id).or_default();
    if entry.key != key {
        entry.key = key;
        entry.compact = None;
        entry.body = match notice {
            Some("gift") => {
                let mut job = text_job(body_wrap, fs);
                let gname = item.gift.as_ref().map(|g| g.name.clone()).unwrap_or_default();
                let count = item.gift.as_ref().map(|g| g.count).unwrap_or(1);
                job_part(&mut job, &item.nick, fs, text_col);
                job_part(&mut job, " mengirim ", fs, text_col);
                job_part(&mut job, &gname, fs, text_col);
                if count > 1 {
                    job_part(&mut job, &format!(" ×{count}"), fs, text_col);
                }
                Some(ui.painter().layout_job(job))
            }
            Some("follow") => {
                let mut job = text_job(body_wrap, fs);
                job_part(&mut job, &item.nick, fs, text_col);
                job_part(&mut job, " mulai mengikuti", fs, text_col);
                Some(ui.painter().layout_job(job))
            }
            Some("share") => {
                let mut job = text_job(body_wrap, fs);
                job_part(&mut job, &item.nick, fs, text_col);
                job_part(&mut job, " membagikan live", fs, text_col);
                Some(ui.painter().layout_job(job))
            }
            _ => {
                if item.text.is_empty() {
                    None
                } else {
                    let job = LayoutJob::simple(item.text.clone(), FontId::proportional(fs), p.text, body_wrap);
                    Some(ui.painter().layout_job(job))
                }
            }
        };
    }
    let body = entry.body.clone();
    let painter = ui.painter().clone();

    /* ---------- notice card ---------- */
    if notice.is_some() {
        let Some(bg) = fill else { return };
        let bw = body.as_ref().map(|b| b.size().x).unwrap_or(0.0) + notice_w + pad_x * 2.0;
        let bh = body.as_ref().map(|b| b.size().y).unwrap_or(16.0) + 16.0;
        let (rect, _) = ui.allocate_exact_size(vec2(row_w, bh), Sense::hover());
        let bubble = Rect::from_min_size(rect.min, vec2(bw.min(content_max), bh));
        painter.rect_filled(bubble, CornerRadius::same(10), bg);
        if let Some((ic, col, s)) = icon {
            ui::paint_icon(&painter, pos2(bubble.left() + pad_x + s * 0.5, bubble.center().y), s * 0.55, ic, col);
        }
        if let Some(b) = body {
            painter.galley(pos2(bubble.left() + pad_x + notice_w, bubble.top() + 8.0), b, text_col);
        }
        return;
    }

    /* ---------- regular chat bubble ---------- */
    let name_gal = fit_galley(ui, &item.nick, fs, name_color(&item.nick, &item.user, p), wrap_w);
    let mut items: Vec<HeadItem> = Vec::new();
    if multi {
        let (bg, fg) = tag_colors(item.platform);
        let label = match item.no {
            Some(n) => format!("{}{}", item.platform.short(), n),
            None => item.platform.short().to_string(),
        };
        items.push(HeadItem::Pill(PillSpec::new(ui, &label, 10.0, bg, fg, 5.0, 18.0, 5, None, None)));
    }
    if st.show_level {
        if let Some(lv) = item.level {
            items.push(HeadItem::Pill(PillSpec::new(ui, &lv.to_string(), 10.5, level_color(lv), ui::c(0x10131a), 6.0, 18.0, 6, None, Some(format!("Level gift {lv}")))));
        }
        if let Some(role) = item.role {
            items.push(HeadItem::Pill(PillSpec::new(ui, role.label(), 10.5, role_color(role), Color32::WHITE, 6.0, 18.0, 9, None, None)));
        }
    }
    if st.show_team {
        if let Some(team) = item.team {
            items.push(HeadItem::Pill(PillSpec::new(
                ui,
                &team.to_string(),
                10.5,
                team_color(team),
                Color32::WHITE,
                6.0,
                18.0,
                9,
                Some((Icon::Heart, Color32::WHITE, 8.0)),
                Some(format!("Level team {team}")),
            )));
        }
    }
    if let Some(paid) = &item.paid {
        let (label, bg, fg) = paid_style(paid, p);
        let label = if label.chars().count() > 24 { truncate_chars(&label, 24) } else { label };
        items.push(HeadItem::Pill(PillSpec::new(ui, &label, 10.5, bg, fg, 7.0, 18.0, 9, None, None)));
    }
    items.push(HeadItem::Name(name_gal));

    // First pass: flow layout of the header (no painting yet, the bubble must be painted underneath).
    let mut placed: Vec<(f32, f32, f32, f32)> = Vec::with_capacity(items.len());
    let (mut fx, mut fy, mut row_h, mut head_w) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for it in &items {
        let (w, h) = match it {
            HeadItem::Pill(pl) => (pl.w, pl.h),
            HeadItem::Name(g) => (g.size().x, g.size().y.max(18.0)),
        };
        let (x, y) = flow_place(&mut fx, &mut fy, &mut row_h, wrap_w, w, h);
        placed.push((x, y, w, h));
        head_w = head_w.max(x + w);
    }
    let head_h = fy + row_h;
    let body_w = body.as_ref().map(|b| b.size().x).unwrap_or(0.0);
    let body_h = body.as_ref().map(|b| b.size().y).unwrap_or(0.0);
    let pad_top = 6.0;
    let pad_bottom = 7.0;
    let gap = if body.is_some() { 4.0 } else { 0.0 };
    let bw = (head_w.max(body_w) + pad_x * 2.0).min(content_max);
    let bh = pad_top + head_h + gap + body_h + pad_bottom;
    let total_h = bh.max(if show_avatar { av_d } else { 0.0 });
    let (rect, _) = ui.allocate_exact_size(vec2(row_w, total_h), Sense::hover());
    let origin = rect.min;

    if show_avatar {
        let key_text = if item.nick.trim().is_empty() { &item.user } else { &item.nick };
        let h = hue_of(key_text);
        let center = pos2(origin.x + av_d * 0.5, origin.y + av_d * 0.5 + 1.0);
        painter.circle_filled(center, av_d * 0.5, ui::hsl(h, 0.42, 0.42));
        let tex = item
            .avatar
            .as_deref()
            .filter(|u| !u.trim().is_empty())
            .and_then(|u| avatars.texture_id(u, ui.ctx()));
        if let Some(tex) = tex {
            paint_avatar_image(&painter, center, av_d * 0.5, tex);
        } else {
            let ini = initials(&item.nick, &item.user);
            let ig = ui::lay(ui, &ini, 12.5, Color32::WHITE);
            painter.galley(center - ig.size() * 0.5, ig, Color32::WHITE);
        }
    }
    let bx = origin.x + if show_avatar { av_d + av_gap } else { 0.0 };
    let bubble = Rect::from_min_size(pos2(bx, origin.y), vec2(bw, bh));
    if let Some(bg) = fill {
        painter.rect_filled(bubble, CornerRadius { nw: 4, ne: 14, sw: 14, se: 14 }, bg);
    }
    if let Some(stroke) = border {
        painter.rect_stroke(bubble.shrink(stroke.width * 0.5), CornerRadius { nw: 4, ne: 14, sw: 14, se: 14 }, stroke, StrokeKind::Inside);
    }

    // Second pass: paint header items and register badge tooltips.
    for (i, (it, &(x, y, w, h))) in items.iter().zip(placed.iter()).enumerate() {
        let ip = pos2(bubble.left() + pad_x + x, bubble.top() + pad_top + y);
        match it {
            HeadItem::Pill(pl) => {
                pl.paint(&painter, ip);
                if let Some(tip) = &pl.tip {
                    let r = Rect::from_min_size(ip, vec2(w, h));
                    let _ = ui.interact(r, ui.id().with(("badge", item.id, i)), Sense::hover()).on_hover_text(tip.clone());
                }
            }
            HeadItem::Name(g) => {
                painter.galley(pos2(ip.x, ip.y + (h - g.size().y) * 0.5), g.clone(), p.text);
            }
        }
    }
    if let Some(b) = body {
        painter.galley(pos2(bubble.left() + pad_x, bubble.top() + pad_top + head_h + gap), b, p.text);
    }
}

/* ------------------------------------------------------------------ */
/* Impl: main view                                                     */
/* ------------------------------------------------------------------ */

impl App {
    pub(crate) fn main_view(&mut self, ui: &mut Ui, ctx: &Context) {
        if self.settings.mode == "full" {
            self.sources_card(ui, ctx);
            if self.settings.sources.len() < MAX_SOURCES {
                self.add_row(ui, ctx);
            }
            if !self.gifts.is_empty() {
                self.gifts_strip(ui);
            }
        }
        let banner = self.updater.state().status == crate::updater::UpdateStatus::Available;
        if banner {
            self.update_banner(ui, ctx);
        }
        let tick = self.ticker_visible();
        let reserve = 18.0 + 6.0 + if tick { 22.0 + 6.0 } else { 0.0 };
        let list_h = (ui.available_height() - reserve).max(40.0);
        self.chat_list(ui, list_h);
        if tick {
            self.draw_ticker(ui);
        }
        self.watermark(ui);
    }

    fn tag_logo(&mut self, ui: &mut Ui, platform: Platform, no: Option<u32>) {
        let (bg, fg) = tag_colors(platform);
        let label = match no {
            Some(n) => format!("{}{}", platform.short(), n),
            None => platform.short().to_string(),
        };
        let g = ui::lay(ui, &label, 10.0, fg);
        let w = (g.size().x + 10.0).max(30.0);
        let (rect, _) = ui.allocate_exact_size(vec2(w, 30.0), Sense::hover());
        let sq = Rect::from_center_size(rect.center(), vec2(w, 22.0));
        ui.painter().rect_filled(sq, CornerRadius::same(6), bg);
        ui.painter().galley(rect.center() - g.size() * 0.5, g, fg);
    }

    fn sources_card(&mut self, ui: &mut Ui, ctx: &Context) {
        let sources = self.settings.sources.clone();
        let count = sources.len();
        ui::card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 7.0;
            for (i, src) in sources.iter().enumerate() {
                if i > 0 {
                    ui::hsep(ui);
                }
                self.source_row(ui, ctx, src, count);
            }
        });
    }

    fn stat(ui: &mut Ui, icon: Icon, text: &str, p: &Pal) {
        let g = ui::lay(ui, text, 11.5, p.muted);
        let w = 12.0 + 3.0 + g.size().x;
        let (rect, _) = ui.allocate_exact_size(vec2(w, 20.0), Sense::hover());
        ui::paint_icon(ui.painter(), pos2(rect.left() + 6.0, rect.center().y), 5.0, icon, p.muted);
        ui.painter().galley(pos2(rect.left() + 15.0, rect.center().y - g.size().y * 0.5), g, p.muted);
    }

    fn source_row(&mut self, ui: &mut Ui, ctx: &Context, src: &Source, count: usize) {
        let p = *ui::upal(ui);
        let live = self.lives.get(&src.id).cloned();
        let state = live.as_ref().map(|l| l.state).unwrap_or(ConnState::Idle);
        let row_w = ui.available_width();

        if state.is_busy() {
            let live = live.unwrap_or_default();
            let name = display_name(&live, src);
            let full_mode = self.settings.mode == "full";
            let can_stats = state == ConnState::Connected
                && full_mode
                && live.platform != Platform::Twitch
                && !(live.platform == Platform::Kick && live.stats.viewers == 0);
            let show_viewers = can_stats && live.stats.viewers > 0;
            let show_total = show_viewers && live.platform != Platform::Kick && live.stats.total_viewers > 0;
            let show_likes = show_viewers && live.platform != Platform::Kick && live.stats.likes > 0;
            let st_stats = live.stats.clone();
            let no = live.no;
            let plat = live.platform;
            let btn_label = if state == ConnState::Connected { "Putuskan" } else { "Batal" };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                self.tag_logo(ui, src.platform, no);
                let avail_name = (ui.available_width() - 150.0).max(36.0);
                let ng = fit_galley(ui, &name, 13.5, p.text, avail_name);
                let (r, _) = ui.allocate_exact_size(vec2(ng.size().x, 30.0), Sense::hover());
                ui.painter().galley(pos2(r.left(), r.center().y - ng.size().y * 0.5), ng, p.text);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 7.0;
                    if ui::btn_small(ui, btn_label, Btn::Quiet, true, false).clicked() {
                        self.disconnect_source(src);
                    }
                    if show_likes {
                        Self::stat(ui, Icon::Heart, &compact_num(st_stats.likes), &p);
                    }
                    if show_total {
                        Self::stat(ui, Icon::Users, &compact_num(st_stats.total_viewers), &p);
                    }
                    if show_viewers {
                        Self::stat(ui, Icon::Eye, &compact_num(st_stats.viewers), &p);
                    }
                });
            });
            if let Some(title) = live.title.as_deref().filter(|t| !t.is_empty()) {
                let tg = fit_galley(ui, title, 11.5, p.muted, row_w);
                let (r, _) = ui.allocate_exact_size(tg.size(), Sense::hover());
                ui.painter().galley(r.min, tg, p.muted);
            }
            if let Some(msg) = live.message.as_deref().filter(|m| !m.is_empty()) {
                let col = if matches!(state, ConnState::Connecting | ConnState::Reconnecting) { p.gift } else { p.danger };
                let g = ui::lay_wrap(ui, msg, 11.5, col, row_w);
                let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
                ui.painter().galley(r.min, g, col);
            }
            return;
        }

        // Not busy: platform tag + input + "Hubungkan" (+ remove when more than one source).
        let has_remove = count > 1;
        let btn_w = 86.0;
        let rem_w = if has_remove { 30.0 } else { 0.0 };
        let gaps = 8.0 * if has_remove { 3.0 } else { 2.0 };
        let edit_w = (row_w - 30.0 - btn_w - rem_w - gaps - 20.0).max(40.0);
        let mut buf = self.inputs.get(&src.id).cloned().unwrap_or_default();
        let mut submit = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            self.tag_logo(ui, src.platform, None);
            let resp = ui.add(
                TextEdit::singleline(&mut buf)
                    .hint_text(src.platform.input_hint())
                    .desired_width(edit_w)
                    .margin(Margin::symmetric(8, 6))
                    .font(FontId::proportional(13.0))
                    .frame(true),
            );
            if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                submit = true;
            }
            let can = !buf.trim().is_empty();
            if ui::btn_sized(ui, "Hubungkan", Btn::Primary, can, false, btn_w, 30.0, 13.0).clicked() {
                submit = true;
            }
            if has_remove {
                let rm = ui::icon_btn(ui, Icon::Close, false, true).on_hover_text("Hapus sumber");
                if rm.clicked() {
                    self.remove_source(ctx, &src.id);
                }
            }
        });
        if buf != self.inputs.get(&src.id).cloned().unwrap_or_default() {
            self.inputs.insert(src.id.clone(), buf.clone());
        }
        if submit && !buf.trim().is_empty() {
            self.connect_source(ctx, src, &buf);
            return;
        }
        if let Some(msg) = live.as_ref().and_then(|l| l.message.as_deref()).filter(|m| !m.is_empty()) {
            let g = ui::lay_wrap(ui, msg, 11.5, p.danger, row_w);
            let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
            ui.painter().galley(r.min, g, p.danger);
        }
    }

    fn add_row(&mut self, ui: &mut Ui, ctx: &Context) {
        let p = *ui::upal(ui);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            let g = ui::lay(ui, "Tambah live", 12.0, p.muted);
            let (r, _) = ui.allocate_exact_size(vec2(g.size().x + 2.0, 26.0), Sense::hover());
            ui.painter().galley(pos2(r.left(), r.center().y - g.size().y * 0.5), g, p.muted);
            for plat in Platform::ALL {
                let label = format!("{} · {}", plat.short(), plat.name());
                if ui::btn_small(ui, &label, Btn::Soft, true, false).clicked() {
                    self.add_source(ctx, plat);
                }
            }
        });
    }

    fn gifts_strip(&mut self, ui: &mut Ui) {
        let p = *ui::upal(ui);
        let row_w = ui.available_width();
        struct GPill {
            nick: Arc<Galley>,
            cnt: Arc<Galley>,
            x: f32,
            y: f32,
            w: f32,
            tip: String,
        }
        let items: Vec<(String, i64, String)> = self.gifts.iter().take(MAX_GIFTS).map(|g: &GiftView| (g.nick.clone(), g.count, g.gift.clone())).collect();
        let mut placed: Vec<GPill> = Vec::with_capacity(items.len());
        let (mut x, mut y) = (0.0f32, 0.0f32);
        for (nick, count, gift) in &items {
            let ngal = fit_galley(ui, &truncate_chars(nick, 18), 12.5, p.text, 120.0);
            let cgal = ui::lay(ui, format!("×{count}"), 12.0, p.gift);
            let w = 8.0 + 12.0 + 4.0 + ngal.size().x + 5.0 + cgal.size().x + 9.0;
            if x > 0.0 && x + w > row_w {
                x = 0.0;
                y += 26.0 + 5.0;
            }
            placed.push(GPill { nick: ngal, cnt: cgal, x, y, w, tip: gift.clone() });
            x += w + 6.0;
        }
        let total_h = y + 26.0;
        let (rect, _) = ui.allocate_exact_size(vec2(row_w, total_h), Sense::hover());
        for (i, pl) in placed.iter().enumerate() {
            let r = Rect::from_min_size(pos2(rect.left() + pl.x, rect.top() + pl.y), vec2(pl.w, 26.0));
            ui.painter().rect_filled(r, CornerRadius::same(9), ui::mix(p.surface, p.gift, 0.10));
            ui.painter().rect_stroke(r.shrink(0.5), CornerRadius::same(9), Stroke::new(1.0, ui::fade(p.gift, 0.28)), StrokeKind::Inside);
            ui::paint_icon(ui.painter(), pos2(r.left() + 8.0 + 6.0, r.center().y), 6.0, Icon::Gift, p.gift);
            let nx = r.left() + 8.0 + 12.0 + 4.0;
            ui.painter().galley(pos2(nx, r.center().y - pl.nick.size().y * 0.5), pl.nick.clone(), p.text);
            ui.painter().galley(pos2(nx + pl.nick.size().x + 5.0, r.center().y - pl.cnt.size().y * 0.5), pl.cnt.clone(), p.gift);
            let resp = ui.interact(r, ui.id().with(("gift-pill", i)), Sense::hover());
            let _ = resp.on_hover_text(pl.tip.clone());
        }
    }

    fn chat_list(&mut self, ui: &mut Ui, h: f32) {
        let p = *ui::upal(ui);
        let active = self
            .settings
            .sources
            .iter()
            .any(|s| self.lives.get(&s.id).map(|l| l.state.is_busy()).unwrap_or(false));
        if self.chats.is_empty() {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
            let msg = if active {
                "Menunggu komentar pertama…"
            } else {
                "Isi akun yang sedang live di atas, lalu klik Hubungkan."
            };
            let g = ui::lay_wrap(ui, msg, 12.5, p.muted, (rect.width() - 40.0).max(80.0));
            let y = rect.top() + (h * 0.38 - g.size().y * 0.5).max(4.0);
            ui.painter().galley(pos2(rect.center().x - g.size().x * 0.5, y), g, p.muted);
            return;
        }
        ScrollArea::vertical()
            .id_salt("chat-list")
            .max_height(h)
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                self.paint_chats(ui);
            });
    }

    fn paint_chats(&mut self, ui: &mut Ui) {
        let row_w = ui.available_width();
        let st = self.settings.clone();
        let p = *ui::upal(ui);
        let mut set: HashSet<Platform> = HashSet::new();
        for c in &self.chats {
            set.insert(c.platform);
            if set.len() > 1 {
                break;
            }
        }
        let multi = st.sources.len() > 1 || set.len() > 1;
        let ctx = ui.ctx().clone();
        self.avatars.poll(&ctx);
        let chats = &self.chats;
        let cache = &mut self.layout_cache;
        let avatars = &mut self.avatars;
        for item in chats.iter() {
            paint_chat_row(ui, cache, avatars, &st, &p, item, row_w, multi);
        }
        if cache.len() > chats.len() + 80 {
            let ids: HashSet<u64> = chats.iter().map(|c| c.id).collect();
            cache.retain(|k, _| ids.contains(k));
        }
        if avatars.len() > PRUNE_AT {
            let keep: HashSet<String> = chats.iter().filter_map(|c| c.avatar.clone()).collect();
            avatars.prune(&keep);
        }
    }

    /// Compact "new version" bar above the chat list, opening the Pembaruan page.
    fn update_banner(&mut self, ui: &mut Ui, ctx: &Context) {
        let st = self.updater.state();
        if st.status != crate::updater::UpdateStatus::Available {
            return;
        }
        let Some(latest) = st.latest.clone() else { return };
        let p = *ui::upal(ui);
        let label = format!("Versi {latest} tersedia");
        let g = ui::lay(ui, &label, 12.0, p.accent);
        let link = ui::lay(ui, "Lihat", 12.0, p.accent);
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
        let bg = if resp.hovered() { 0.10 } else { 0.07 };
        if resp.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        ui.painter().rect_filled(rect, CornerRadius::same(8), ui::fade(p.accent, bg));
        let x = rect.left() + 10.0;
        ui.painter().galley(pos2(x, rect.center().y - g.size().y * 0.5), g.clone(), p.accent);
        let lx = x + g.size().x + 8.0;
        ui.painter().galley(pos2(lx, rect.center().y - link.size().y * 0.5), link, p.accent);
        if resp.clicked() {
            self.page = Some(crate::app::Page::Pembaruan);
        }
    }

    fn draw_ticker(&mut self, ui: &mut Ui) {
        let p = *ui::upal(ui);
        let Some(t) = &self.ticker else { return };
        let row_w = ui.available_width();
        let ng = fit_galley(ui, &t.nick, 11.5, p.text, (row_w - 90.0).max(40.0));
        let rg = ui::lay(ui, " bergabung", 11.5, p.muted);
        let (rect, _) = ui.allocate_exact_size(vec2(row_w, 22.0), Sense::hover());
        ui.painter().circle_filled(pos2(rect.left() + 5.0, rect.center().y), 3.0, p.accent);
        let x = rect.left() + 15.0;
        ui.painter().galley(pos2(x, rect.center().y - ng.size().y * 0.5), ng.clone(), p.text);
        ui.painter().galley(pos2(x + ng.size().x, rect.center().y - rg.size().y * 0.5), rg, p.muted);
    }

    fn watermark(&mut self, ui: &mut Ui) {
        let p = *ui::upal(ui);
        let g = ui::lay(ui, "Live Comment Overlay · oleh AS GAME", 11.0, p.muted);
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
        ui.painter()
            .galley(pos2(rect.center().x - g.size().x * 0.5, rect.center().y - g.size().y * 0.5), g, p.muted);
    }
}

fn display_name(live: &LiveRow, src: &Source) -> String {
    if let Some(u) = live.username.as_deref().filter(|u| !u.is_empty()) {
        if src.platform == Platform::Tiktok && !u.starts_with('@') {
            format!("@{u}")
        } else {
            u.to_string()
        }
    } else if let Some(t) = live.title.as_deref().filter(|t| !t.is_empty()) {
        t.to_string()
    } else if !src.input.trim().is_empty() {
        src.input.trim().to_string()
    } else {
        match src.platform {
            Platform::Tiktok => "@username".into(),
            _ => src.platform.name().to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_number_format() {
        assert_eq!(compact_num(0), "0");
        assert_eq!(compact_num(9999), "9999");
        assert_eq!(compact_num(10_000), "10k");
        assert_eq!(compact_num(12_345), "12.3k");
        assert_eq!(compact_num(1_250_000), "1.2Jt");
        assert_eq!(compact_num(2_000_000), "2Jt");
    }

    #[test]
    fn hue_and_initials() {
        assert_eq!(hue_of(""), 0.0);
        assert!((0.0..360.0).contains(&hue_of("Rani")));
        assert_eq!(initials("dewi lestari", "x"), "DL");
        assert_eq!(initials("", "rani"), "R");
        assert_eq!(initials("", ""), "?");
    }

    #[test]
    fn paid_labels_follow_upstream() {
        let p = &ui::DARK;
        let paid = |kind, amount: Option<&str>| PaidInfo { kind, amount: amount.map(str::to_string), image: None };
        assert_eq!(paid_style(&paid(PaidKind::Member, None), p).0, "Member baru");
        assert_eq!(paid_style(&paid(PaidKind::Member, Some("Rp 10.000")), p).0, "Rp 10.000");
        assert_eq!(paid_style(&paid(PaidKind::Gift, None), p).0, "Gift");
        assert_eq!(paid_style(&paid(PaidKind::Gift, Some("5")), p).0, "Gift 5");
        assert_eq!(paid_style(&paid(PaidKind::Sticker, Some("10")), p).0, "Sticker 10");
        assert_eq!(paid_style(&paid(PaidKind::Superchat, None), p).0, "Super Chat");
    }

    #[test]
    fn truncate_is_char_safe() {
        assert_eq!(truncate_chars("abc", 5), "abc");
        assert_eq!(truncate_chars("abcdef", 3), "abc…");
        assert_eq!(truncate_chars("éééé", 2), "éé…");
    }
}
