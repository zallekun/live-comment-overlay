//! Application state, event handling and the root window of the native UI.
//! Mirrors `src/renderer/src/App.tsx` and `src/main/index.ts` from the original Electron app.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, CentralPanel, Color32, Context, CornerRadius, CursorIcon, Frame, Layout, Pos2, Rect, ResizeDirection, Sense, Stroke,
    StrokeKind, Ui, UiBuilder, ViewportCommand, pos2, vec2,
};
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use tokio::sync::broadcast::error::TryRecvError;

use crate::avatars::Avatars;
use crate::feed::{now_ms, FeedEvent, FeedSnapshot, LiveFeed};
use crate::model::*;
use crate::services::Services;
use crate::settings::SettingsStore;
use crate::tray::{Tray, TrayAction};
use crate::ui::{self, Icon};
use crate::updater::Updater;
use crate::view_main::ChatLayout;
use crate::web::WebServer;

pub const DEFAULT_W: f32 = 400.0;
pub const DEFAULT_H: f32 = 640.0;
pub const MIN_W: f32 = 260.0;
pub const MIN_H: f32 = 180.0;
pub const PAD: f32 = 10.0;
const TICKER_MS: u64 = 10_000;
const JOIN_MIN_MS: u64 = 1_500;
const TOAST_MS: u128 = 1_500;
const MAX_CHATS: usize = 300;
pub(crate) const MAX_GIFTS: usize = 15;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    List,
    Tampilan,
    Komentar,
    Jendela,
    Obs,
    Mobile,
    Koneksi,
    Performa,
    Pembaruan,
    Diagnostik,
    Tentang,
}

impl Page {
    pub fn title(self) -> &'static str {
        match self {
            Page::List => "Pengaturan",
            Page::Tampilan => "Tampilan",
            Page::Komentar => "Komentar",
            Page::Jendela => "Jendela & pintasan",
            Page::Obs => "Overlay OBS",
            Page::Mobile => "Pantau lewat HP",
            Page::Koneksi => "Koneksi",
            Page::Performa => "Performa",
            Page::Pembaruan => "Pembaruan",
            Page::Diagnostik => "Diagnostik",
            Page::Tentang => "Tentang & dukungan",
        }
    }
}

/// Live connection information of one source.
#[derive(Clone)]
pub struct LiveRow {
    pub platform: Platform,
    pub state: ConnState,
    pub message: Option<String>,
    pub title: Option<String>,
    pub username: Option<String>,
    pub no: Option<u32>,
    pub stats: Stats,
}

impl Default for LiveRow {
    fn default() -> Self {
        Self {
            platform: Platform::Tiktok,
            state: ConnState::Idle,
            message: None,
            title: None,
            username: None,
            no: None,
            stats: Stats::default(),
        }
    }
}

/// One entry of the gift strip.
pub struct GiftView {
    pub id: u64,
    pub source: String,
    pub nick: String,
    pub gift: String,
    pub count: i64,
    pub t: u64,
}

/// Latest "penonton bergabung" note (TikTok only), shown for 10 seconds.
pub struct JoinNote {
    pub source: String,
    pub nick: String,
    pub t: u64,
}

pub struct AppDeps {
    pub client: reqwest::Client,
    pub store: Arc<SettingsStore>,
    pub feed: Arc<LiveFeed>,
    pub services: Arc<Services>,
    pub overlay: Arc<WebServer>,
    pub mobile: Arc<WebServer>,
    pub rt: tokio::runtime::Handle,
}

fn empty_info() -> ServerInfo {
    ServerInfo {
        enabled: false,
        urls: Vec::new(),
        clients: 0,
        error: None,
    }
}

pub struct App {
    pub(crate) store: Arc<SettingsStore>,
    pub(crate) feed: Arc<LiveFeed>,
    pub(crate) services: Arc<Services>,
    pub(crate) overlay: Arc<WebServer>,
    pub(crate) mobile: Arc<WebServer>,
    pub(crate) rt: tokio::runtime::Handle,
    pub(crate) rx: tokio::sync::broadcast::Receiver<FeedEvent>,

    pub(crate) settings: Settings,
    pub(crate) page: Option<Page>,
    pub(crate) inputs: HashMap<String, String>,
    pub(crate) lives: HashMap<String, LiveRow>,
    pub(crate) chats: Vec<ChatItem>,
    pub(crate) gifts: Vec<GiftView>,
    pub(crate) ticker: Option<JoinNote>,
    pub(crate) layout_cache: HashMap<u64, ChatLayout>,
    pub(crate) avatars: Avatars,
    pub(crate) updater: Updater,
    update_auto_at: Option<Instant>,
    pub(crate) local_seq: u64,

    pub(crate) overlay_info: ServerInfo,
    pub(crate) mobile_info: ServerInfo,
    pub(crate) picked_host: usize,
    pub(crate) copied: Option<(String, Instant)>,
    pub(crate) sample_idx: usize,
    pub(crate) preview_rows: Vec<usize>,
    pub(crate) preview_born: Vec<Option<Instant>>,
    pub(crate) preview_pending: Option<Instant>,
    pub(crate) preview_cfg_sig: (String, u32, String),
    pub(crate) diag: HashMap<String, String>,
    pub(crate) mem_mb: Option<u64>,
    pub(crate) app_started: Instant,
    pub(crate) gpu_at_open: bool,

    pub(crate) tray: Option<Tray>,
    pub(crate) hotkey_toggle: Option<u32>,
    pub(crate) hotkey_click: Option<u32>,
    hotkeys: Option<GlobalHotKeyManager>,
    pub(crate) window_visible: bool,
    pub(crate) quit: bool,
    pub(crate) last_outer: Option<Bounds>,
    pub(crate) bounds_dirty: bool,
    pub(crate) next_slow_poll: Instant,
    next_mem_poll: Instant,
    next_bounds_save: Instant,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, deps: AppDeps) -> Self {
        let settings = deps.store.get();
        let gpu_at_open = settings.disable_gpu;
        let preview_anim = settings.obs.anim.clone();
        let preview_ms = settings.obs.anim_ms;
        let preview_bubble = settings.obs.bubble.clone();
        ui::apply_style(&cc.egui_ctx, settings.theme == "dark", settings.font_size as f32);
        let rx = deps.feed.subscribe();
        let inputs = settings.sources.iter().map(|s| (s.id.clone(), s.input.clone())).collect();
        let overlay_info = deps.overlay.status();
        let mobile_info = deps.mobile.status();
        let (hotkeys, hotkey_toggle, hotkey_click) = register_hotkeys();

        let now = Instant::now();
        let avatars = Avatars::new(deps.client.clone(), deps.rt.clone());
        let updater = Updater::new(deps.client, deps.rt.clone());
        let update_auto_at = settings.auto_check_update.then(|| now + Duration::from_secs(8));
        let mut app = Self {
            store: deps.store,
            feed: deps.feed,
            services: deps.services,
            overlay: deps.overlay,
            mobile: deps.mobile,
            rt: deps.rt,
            rx,
            settings,
            page: None,
            inputs,
            lives: HashMap::new(),
            chats: Vec::new(),
            gifts: Vec::new(),
            ticker: None,
            layout_cache: HashMap::new(),
            avatars,
            updater,
            update_auto_at,
            local_seq: 0,
            overlay_info,
            mobile_info,
            picked_host: 0,
            copied: None,
            sample_idx: 3,
            preview_rows: vec![0, 1, 2],
            preview_born: vec![None, None, None],
            preview_pending: None,
            preview_cfg_sig: (preview_anim.clone(), preview_ms, preview_bubble.clone()),
            diag: HashMap::new(),
            mem_mb: None,
            app_started: now,
            gpu_at_open,
            tray: Tray::new(),
            hotkey_toggle,
            hotkey_click,
            hotkeys,
            window_visible: true,
            quit: false,
            last_outer: None,
            bounds_dirty: false,
            next_slow_poll: now,
            next_mem_poll: now,
            next_bounds_save: now + Duration::from_secs(1),
        };
        let snap = app.feed.snapshot();
        app.ingest_snapshot(snap);
        app.poll_diag();
        app
    }

    pub fn shutdown(&mut self) {
        self.save_bounds_now();
        let _ = self.store.update(|s| s.click_through = false);
        self.services.stop_all();
    }

    /* -------------------------------------------------------------- */
    /* Feed events                                                     */
    /* -------------------------------------------------------------- */

    fn next_local(&mut self) -> u64 {
        self.local_seq += 1;
        self.local_seq
    }

    fn chat_from_row(&mut self, row: &FeedRow) -> ChatItem {
        let id = self.next_local();
        let text = match &row.parts {
            Some(parts) if !parts.is_empty() => parts
                .iter()
                .map(|p| match p {
                    ChatPart::Text { v } => v.as_str(),
                    ChatPart::Emoji { alt, .. } => alt.as_str(),
                })
                .collect::<String>(),
            _ => row.text.clone(),
        };
        ChatItem {
            id,
            platform: row.platform,
            source: row.source.clone(),
            no: row.no,
            user: row.user.clone(),
            nick: row.nick.clone(),
            text,
            avatar: row.avatar.clone(),
            level: row.level,
            role: row.role,
            paid: row.paid.clone(),
            parts: None,
            notice: None,
            gift: None,
            team: row.team,
        }
    }

    /// Convert one feed row into a chat row + optional gift-strip entry. Returns `None` for hidden kinds.
    fn accept_row(&mut self, row: &FeedRow, gifts_newest_first: bool) -> Option<GiftView> {
        match row.kind {
            RowKind::Join => None,
            RowKind::Chat => {
                let c = self.chat_from_row(row);
                self.chats.push(c);
                None
            }
            RowKind::Follow => {
                if !self.settings.show_follow {
                    return None;
                }
                let mut c = self.chat_from_row(row);
                c.notice = Some("follow".into());
                c.text.clear();
                self.chats.push(c);
                None
            }
            RowKind::Share => {
                if !self.settings.show_share {
                    return None;
                }
                let mut c = self.chat_from_row(row);
                c.notice = Some("share".into());
                c.text.clear();
                self.chats.push(c);
                None
            }
            RowKind::Gift => {
                if !self.settings.show_gift {
                    return None;
                }
                let name = row.text.strip_prefix("mengirim ").unwrap_or(&row.text).to_string();
                let count = row.count.unwrap_or(1).max(1);
                let mut c = self.chat_from_row(row);
                c.notice = Some("gift".into());
                c.gift = Some(GiftInfo { name: name.clone(), count, image: row.image.clone() });
                c.text.clear();
                self.chats.push(c);
                let id = self.next_local();
                let gv = GiftView {
                    id,
                    source: row.source.clone().unwrap_or_default(),
                    nick: row.nick.clone(),
                    gift: name,
                    count,
                    t: row.t,
                };
                let _ = gifts_newest_first;
                Some(gv)
            }
        }
    }

    fn ingest_snapshot(&mut self, snap: FeedSnapshot) {
        let mut fresh_gifts: Vec<GiftView> = Vec::new();
        for row in &snap.rows {
            if let Some(g) = self.accept_row(row, false) {
                fresh_gifts.push(g);
            }
        }
        // snapshot rows are oldest → newest; the strip shows newest first.
        fresh_gifts.reverse();
        fresh_gifts.append(&mut self.gifts);
        fresh_gifts.truncate(MAX_GIFTS);
        self.gifts = fresh_gifts;
        if self.chats.len() > MAX_CHATS {
            let cut = self.chats.len() - MAX_CHATS;
            self.chats.drain(0..cut);
        }
        for (src, st) in snap.stats {
            self.lives.entry(src).or_default().stats = st;
        }
        self.apply_status(snap.status);
    }

    fn apply_status(&mut self, list: Vec<StatusWithNo>) {
        for s in list {
            if !self.settings.sources.iter().any(|x| x.id == s.status.source) {
                continue;
            }
            let live = self.lives.entry(s.status.source.clone()).or_default();
            live.platform = s.status.platform;
            live.state = s.status.state;
            live.message = s.status.message.clone();
            live.title = s.status.title.clone();
            if s.status.username.is_some() {
                live.username = s.status.username.clone();
            }
            live.no = s.no;
        }
    }

    fn handle_event(&mut self, ev: FeedEvent) {
        match ev {
            FeedEvent::Rows(rows) => {
                let mut fresh: Vec<GiftView> = Vec::new();
                for row in &rows {
                    if let Some(g) = self.accept_row(row, true) {
                        fresh.push(g);
                    }
                }
                if self.chats.len() > MAX_CHATS {
                    let cut = self.chats.len() - MAX_CHATS;
                    self.chats.drain(0..cut);
                }
                if !fresh.is_empty() {
                    fresh.reverse();
                    fresh.append(&mut self.gifts);
                    fresh.truncate(MAX_GIFTS);
                    self.gifts = fresh;
                }
            }
            FeedEvent::Join(row) => {
                if !self.settings.show_join {
                    return;
                }
                let has_tiktok = self.settings.sources.iter().any(|s| {
                    s.platform == Platform::Tiktok && self.lives.get(&s.id).map(|l| l.state.is_busy()).unwrap_or(false)
                });
                if !has_tiktok {
                    return;
                }
                let now = now_ms();
                if let Some(cur) = &self.ticker {
                    if now.saturating_sub(cur.t) < JOIN_MIN_MS {
                        return;
                    }
                }
                self.ticker = Some(JoinNote {
                    source: row.source.clone().unwrap_or_default(),
                    nick: row.nick.clone(),
                    t: now,
                });
            }
            FeedEvent::Config(_) => {}
            FeedEvent::Stats { source, stats } => {
                if self.settings.sources.iter().any(|s| s.id == source) {
                    self.lives.entry(source).or_default().stats = stats;
                }
            }
            FeedEvent::Status(list) => self.apply_status(list),
            FeedEvent::Clear { source } => {
                self.clear_chats_for(&source);
                self.gifts.retain(|g| g.source != source);
                if self.ticker.as_ref().map(|t| t.source == source).unwrap_or(false) {
                    self.ticker = None;
                }
            }
        }
    }

    fn drain_events(&mut self, ctx: &Context) {
        loop {
            match self.rx.try_recv() {
                Ok(ev) => self.handle_event(ev),
                Err(TryRecvError::Lagged(_)) => continue,
                Err(_) => break,
            }
        }
        let now = now_ms();
        if let Some(t) = &self.ticker {
            if now.saturating_sub(t.t) > TICKER_MS || !self.settings.show_join {
                self.ticker = None;
            }
        }
        let tick = self.ticker_visible();
        ctx.request_repaint_after(Duration::from_millis(if tick { 100 } else { 200 }));
    }

    pub(crate) fn ticker_visible(&self) -> bool {
        match &self.ticker {
            Some(t) => self.settings.show_join && now_ms().saturating_sub(t.t) <= TICKER_MS,
            None => false,
        }
    }

    pub(crate) fn clear_chats_for(&mut self, source: &str) {
        self.chats.retain(|c| c.source.as_deref() != Some(source));
    }

    /* -------------------------------------------------------------- */
    /* Source actions                                                  */
    /* -------------------------------------------------------------- */

    pub(crate) fn connect_source(&mut self, ctx: &Context, src: &Source, raw_input: &str) {
        let text = raw_input.trim().to_string();
        if text.is_empty() {
            return;
        }
        self.clear_chats_for(&src.id);
        self.gifts.retain(|g| g.source != src.id);
        if self.ticker.as_ref().map(|t| t.source == src.id).unwrap_or(false) {
            self.ticker = None;
        }
        {
            let live = self.lives.entry(src.id.clone()).or_default();
            live.platform = src.platform;
            live.state = ConnState::Connecting;
            live.message = None;
            live.title = None;
            live.username = None;
            live.stats = Stats::default();
        }
        self.inputs.insert(src.id.clone(), text.clone());
        let mut next = self.settings.clone();
        if let Some(s) = next.sources.iter_mut().find(|s| s.id == src.id) {
            s.input = text.clone();
        }
        self.apply_settings(ctx, next);
        self.services.connect(&src.id, src.platform, &text);
    }

    pub(crate) fn disconnect_source(&mut self, src: &Source) {
        self.services.disconnect(&src.id, src.platform);
        if let Some(l) = self.lives.get_mut(&src.id) {
            l.state = ConnState::Idle;
            l.message = None;
        }
    }

    pub(crate) fn remove_source(&mut self, ctx: &Context, id: &str) {
        if self.settings.sources.len() <= 1 {
            return;
        }
        let Some(src) = self.settings.sources.iter().find(|s| s.id == id).cloned() else {
            return;
        };
        self.services.disconnect(&src.id, src.platform);
        self.clear_chats_for(&src.id);
        self.gifts.retain(|g| g.source != src.id);
        self.inputs.remove(&src.id);
        self.lives.remove(&src.id);
        let mut next = self.settings.clone();
        next.sources.retain(|s| s.id != id);
        self.apply_settings(ctx, next);
    }

    pub(crate) fn add_source(&mut self, ctx: &Context, platform: Platform) {
        if self.settings.sources.len() >= MAX_SOURCES {
            return;
        }
        let prefix = &platform.as_str()[..2];
        let mut salt: u64 = 0;
        let mut id = format!("{prefix}{}", base36(now_ms() + salt));
        while self.settings.sources.iter().any(|s| s.id == id) || self.inputs.contains_key(&id) {
            salt += 1;
            id = format!("{prefix}{}", base36(now_ms() + salt * 7919));
        }
        let mut next = self.settings.clone();
        next.sources.push(Source {
            id: id.clone(),
            platform,
            input: String::new(),
        });
        self.inputs.insert(id, String::new());
        self.apply_settings(ctx, next);
    }

    /* -------------------------------------------------------------- */
    /* Settings pipeline                                               */
    /* -------------------------------------------------------------- */

    pub(crate) fn apply_settings(&mut self, ctx: &Context, next: Settings) {
        let prev = self.settings.clone();
        if next == prev {
            return;
        }
        let saved = self.store.update(|s| *s = next);
        self.settings = saved.clone();

        if saved.obs != prev.obs {
            self.feed.emit_config(saved.obs.clone());
        }
        if saved.overlay_enabled != prev.overlay_enabled {
            let web = self.overlay.clone();
            let on = saved.overlay_enabled;
            self.rt.spawn(async move {
                web.apply(on).await;
            });
            self.overlay_info = empty_info();
            self.next_slow_poll = Instant::now();
        }
        if saved.mobile_enabled != prev.mobile_enabled {
            let web = self.mobile.clone();
            let on = saved.mobile_enabled;
            self.rt.spawn(async move {
                web.apply(on).await;
            });
            self.mobile_info = empty_info();
            self.picked_host = 0;
            self.next_slow_poll = Instant::now();
        }
        if saved.click_through != prev.click_through {
            ctx.send_viewport_cmd(ViewportCommand::MousePassthrough(saved.click_through));
            if let Some(t) = &mut self.tray {
                t.set_state(self.window_visible, saved.click_through, self.mem_mb);
            }
        }
        if saved.theme != prev.theme || saved.font_size != prev.font_size {
            ui::apply_style(ctx, saved.theme == "dark", saved.font_size as f32);
            self.layout_cache.clear();
        }
        if saved.sources != prev.sources {
            self.feed.set_sources(saved.sources.clone());
        }
        if saved.mode != prev.mode
            || saved.chat_style != prev.chat_style
            || saved.hide_avatars != prev.hide_avatars
            || saved.show_level != prev.show_level
            || saved.show_team != prev.show_team
            || saved.source_style != prev.source_style
            || saved.show_follow != prev.show_follow
            || saved.show_share != prev.show_share
            || saved.show_gift != prev.show_gift
        {
            self.layout_cache.clear();
            if !saved.show_follow {
                self.chats.retain(|c| c.notice.as_deref() != Some("follow"));
            }
            if !saved.show_share {
                self.chats.retain(|c| c.notice.as_deref() != Some("share"));
            }
            if !saved.show_gift {
                self.chats.retain(|c| c.notice.as_deref() != Some("gift"));
                self.gifts.clear();
            }
            if saved.mode != "full" {
                self.gifts.clear();
            }
            if !saved.show_join {
                self.ticker = None;
            }
        }
    }

    pub(crate) fn set_click_through(&mut self, ctx: &Context, on: bool) {
        let mut next = self.settings.clone();
        next.click_through = on;
        self.apply_settings(ctx, next);
    }

    pub(crate) fn toggle_visible(&mut self, ctx: &Context) {
        self.window_visible = !self.window_visible;
        ctx.send_viewport_cmd(ViewportCommand::Visible(self.window_visible));
        if let Some(t) = &mut self.tray {
            t.set_state(self.window_visible, self.settings.click_through, self.mem_mb);
        }
        ctx.request_repaint();
    }

    /* -------------------------------------------------------------- */
    /* Polling: servers, diagnostics, memory, hotkeys, tray, bounds    */
    /* -------------------------------------------------------------- */

    pub(crate) fn refresh_servers(&mut self) {
        self.overlay_info = self.overlay.status();
        self.mobile_info = self.mobile.status();
        let n = self.mobile_info.urls.len();
        if n == 0 {
            self.picked_host = 0;
        } else if self.picked_host >= n {
            self.picked_host = 0;
        }
    }

    fn poll_diag(&mut self) {
        let mut d = HashMap::new();
        for s in &self.settings.sources {
            let text = self.services.env.diag.get(&s.id);
            if !text.trim().is_empty() {
                d.insert(s.id.clone(), text);
            }
        }
        self.diag = d;
    }

    fn poll_hotkeys(&mut self, ctx: &Context) {
        while let Ok(ev) = GlobalHotKeyEvent::receiver().try_recv() {
            if ev.state != HotKeyState::Pressed {
                continue;
            }
            if Some(ev.id()) == self.hotkey_toggle {
                self.toggle_visible(ctx);
            } else if Some(ev.id()) == self.hotkey_click {
                let on = !self.settings.click_through;
                self.set_click_through(ctx, on);
            }
        }
    }

    fn poll_tray(&mut self, ctx: &Context) {
        let actions = match &mut self.tray {
            Some(t) => {
                let a = t.poll();
                t.set_state(self.window_visible, self.settings.click_through, self.mem_mb);
                a
            }
            None => return,
        };
        for a in actions {
            match a {
                TrayAction::ToggleVisible => self.toggle_visible(ctx),
                TrayAction::SetClickThrough(v) => self.set_click_through(ctx, v),
                TrayAction::Quit => {
                    self.quit = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        }
    }

    /// Track the window's outer rectangle every frame; persisted at most once a second and on exit.
    fn poll_outer(&mut self, ctx: &Context) {
        if !self.window_visible {
            return;
        }
        let outer = ctx.input(|i| i.viewport().outer_rect);
        let Some(r) = outer else { return };
        let (w, h) = (r.width() as f64, r.height() as f64);
        if !w.is_finite() || !h.is_finite() || w < MIN_W as f64 - 2.0 || h < MIN_H as f64 - 2.0 {
            return;
        }
        let b = Bounds {
            x: r.min.x as f64,
            y: r.min.y as f64,
            width: w,
            height: h,
        };
        if bounds_changed(&self.last_outer, &b) {
            self.last_outer = Some(b);
            self.bounds_dirty = true;
        }
    }

    fn save_bounds_now(&mut self) {
        let Some(b) = self.last_outer else { return };
        if self.settings.bounds == Some(b) {
            self.bounds_dirty = false;
            return;
        }
        let saved = self.store.update(|s| s.bounds = Some(b));
        self.settings.bounds = saved.bounds;
        self.bounds_dirty = false;
    }

    /* -------------------------------------------------------------- */
    /* Header                                                          */
    /* -------------------------------------------------------------- */

    fn aggregate_status(&self) -> (ConnState, &'static str) {
        let mut best: Option<ConnState> = None;
        let mut first_non_idle: Option<ConnState> = None;
        for s in &self.settings.sources {
            let Some(st) = self.lives.get(&s.id).map(|l| l.state) else {
                continue;
            };
            if st == ConnState::Connected {
                return (ConnState::Connected, ConnState::Connected.label());
            }
            if st == ConnState::Reconnecting {
                best = Some(ConnState::Reconnecting);
            } else if st == ConnState::Connecting && best != Some(ConnState::Reconnecting) {
                best = Some(ConnState::Connecting);
            }
            if st != ConnState::Idle && first_non_idle.is_none() {
                first_non_idle = Some(st);
            }
        }
        let st = best.or(first_non_idle).unwrap_or(ConnState::Idle);
        (st, st.label())
    }

    fn header(&mut self, ui: &mut Ui, ctx: &Context) {
        let p = *ui::upal(ui);
        let w = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(vec2(w, 32.0), Sense::hover());

        // Drag handle (left part of the header, clear of the buttons).
        let drag_rect = Rect::from_min_max(rect.min, pos2((rect.right() - 100.0).max(rect.left() + 40.0), rect.bottom()));
        let drag = ui.interact(drag_rect, ui.id().with("title-drag"), Sense::click_and_drag());
        if drag.drag_started() {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        if drag.double_clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
        }

        // Status pill.
        let (st, label) = self.aggregate_status();
        let g = ui::lay(ui, label, 12.0, p.text);
        let pill_w = 9.0 + 7.0 + 6.0 + g.size().x + 10.0;
        let ph = 24.0;
        let pr = Rect::from_min_size(pos2(rect.left() + 2.0, rect.center().y - ph * 0.5), vec2(pill_w, ph));
        let (bg, fg) = match st {
            ConnState::Connected => (p.live, p.on_live),
            ConnState::Connecting | ConnState::Reconnecting => (ui::fade(p.text, 0.07), p.gift),
            ConnState::Error | ConnState::Offline | ConnState::Ended => (ui::fade(p.text, 0.07), p.danger),
            ConnState::Idle => (ui::fade(p.text, 0.06), p.muted),
        };
        let painter = ui.painter();
        painter.rect_filled(pr, CornerRadius::same(12), bg);
        if matches!(st, ConnState::Connecting | ConnState::Reconnecting) {
            // simple three-dot pulse so the user sees that something is happening
            let t = (ctx.input(|i| i.time) * 2.2) as f32;
            let cy = pr.center().y;
            for i in 0..3 {
                let a = 0.35 + 0.65 * (0.5 + 0.5 * (t - i as f32 * 0.55).sin());
                painter.circle_filled(pos2(pr.left() + 13.0 + i as f32 * 5.0, cy), 2.0, ui::fade(fg, a));
            }
            ctx.request_repaint_after(Duration::from_millis(80));
        } else {
            painter.circle_filled(pos2(pr.left() + 13.0, pr.center().y), 3.5, fg);
        }
        painter.galley(pos2(pr.left() + 22.0, pr.center().y - g.size().y * 0.5), g, fg);

        // Click-through badge.
        if self.settings.click_through {
            let bg2 = ui::lay(ui, "Click-through aktif", 11.0, p.accent);
            let bw = bg2.size().x + 16.0;
            let bx = pr.right() + 6.0;
            if bx + bw <= drag_rect.right() + 8.0 {
                let br = Rect::from_min_size(pos2(bx, rect.center().y - 10.0), vec2(bw, 20.0));
                ui.painter().rect_filled(br, CornerRadius::same(10), ui::fade(p.accent, 0.18));
                ui.painter().galley(pos2(bx + 8.0, br.center().y - bg2.size().y * 0.5), bg2, p.accent);
            }
        }

        // Right-side buttons: gear, minimize, close.
        let mut right = ui.new_child(UiBuilder::new().max_rect(rect).layout(Layout::right_to_left(Align::Center)));
        right.spacing_mut().item_spacing.x = 2.0;
        let close = ui::icon_btn(&mut right, Icon::Close, false, true).on_hover_text("Keluar");
        if close.clicked() {
            self.quit = true;
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        let min = ui::icon_btn(&mut right, Icon::Minus, false, false).on_hover_text("Kecilkan");
        if min.clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
        }
        let gear = ui::icon_btn(&mut right, Icon::Gear, self.page.is_some(), false).on_hover_text("Pengaturan");
        if gear.clicked() {
            self.page = if self.page.is_some() { None } else { Some(Page::List) };
        }
    }

    /* -------------------------------------------------------------- */
    /* Window edge resizing                                            */
    /* -------------------------------------------------------------- */

    fn resize_edges(&mut self, ctx: &Context, full: Rect) {
        if self.settings.click_through || self.quit {
            return;
        }
        let (ptr, pressed) = ctx.input(|i| (i.pointer.hover_pos(), i.pointer.primary_pressed()));
        let Some(pos) = ptr else { return };
        if !full.contains(pos) {
            return;
        }
        const M: f32 = 5.0;
        let nl = pos.x <= full.left() + M;
        let nr = pos.x >= full.right() - M;
        let nt = pos.y <= full.top() + M;
        let nb = pos.y >= full.bottom() - M;
        if !(nl || nr || nt || nb) {
            return;
        }
        let (dir, icon) = match (nt, nb, nl, nr) {
            (true, _, true, _) => (ResizeDirection::NorthWest, CursorIcon::ResizeNwSe),
            (true, _, _, true) => (ResizeDirection::NorthEast, CursorIcon::ResizeNeSw),
            (_, true, true, _) => (ResizeDirection::SouthWest, CursorIcon::ResizeNeSw),
            (_, true, _, true) => (ResizeDirection::SouthEast, CursorIcon::ResizeNwSe),
            (true, _, _, _) => (ResizeDirection::North, CursorIcon::ResizeVertical),
            (_, true, _, _) => (ResizeDirection::South, CursorIcon::ResizeVertical),
            (_, _, true, _) => (ResizeDirection::West, CursorIcon::ResizeHorizontal),
            _ => (ResizeDirection::East, CursorIcon::ResizeHorizontal),
        };
        ctx.set_cursor_icon(icon);
        if pressed {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
        }
    }
}

impl eframe::App for App {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        if self.quit {
            return;
        }
        self.drain_events(ctx);
        self.updater.poll();
        if self.updater.state().status == crate::updater::UpdateStatus::Restarting {
            self.quit = true;
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }

        let now = Instant::now();
        if self.update_auto_at.is_some_and(|at| now >= at) {
            self.update_auto_at = None;
            self.updater.check(ctx);
        }
        if now >= self.next_slow_poll {
            self.next_slow_poll = now + Duration::from_millis(700);
            self.refresh_servers();
            self.poll_diag();
        }
        if now >= self.next_mem_poll {
            self.next_mem_poll = now + Duration::from_secs(3);
            self.mem_mb = process_memory_mb();
        }
        if now >= self.next_bounds_save {
            self.next_bounds_save = now + Duration::from_secs(1);
            if self.bounds_dirty {
                self.save_bounds_now();
            }
        }
        if let Some((_, t)) = &self.copied {
            if t.elapsed().as_millis() > TOAST_MS {
                self.copied = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
        // Keep the diagnostics page reasonably fresh while it is open.
        if self.page == Some(Page::Diagnostik) {
            if now.duration_since(self.app_started).as_millis() % 1000 < 250 {
                self.poll_diag();
            }
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        self.poll_outer(ctx);
        self.poll_hotkeys(ctx);
        self.poll_tray(ctx);

        let p = *ui::cpal(ctx);
        let mut root_rect = Rect::NOTHING;
        CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
            let full = ui.max_rect();
            root_rect = full;
            ui.set_opacity(self.settings.opacity as f32);
            let painter = ui.painter().clone();
            painter.rect_filled(full, CornerRadius::same(12), p.bg);
            painter.rect_stroke(full.shrink(0.5), CornerRadius::same(12), Stroke::new(1.0, p.line), StrokeKind::Inside);

            let content = Rect::from_min_max(pos2(full.left() + PAD, full.top() + 6.0), pos2(full.right() - PAD, full.bottom() - 6.0));
            let mut cui = ui.new_child(UiBuilder::new().max_rect(content).layout(Layout::top_down(Align::Min)));
            cui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            self.header(&mut cui, ctx);
            match self.page {
                None => self.main_view(&mut cui, ctx),
                Some(_) => self.settings_view(&mut cui, ctx),
            }
        });
        self.resize_edges(ctx, root_rect);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.shutdown();
    }
}

/* ------------------------------------------------------------------ */
/* Free helpers                                                        */
/* ------------------------------------------------------------------ */

fn register_hotkeys() -> (Option<GlobalHotKeyManager>, Option<u32>, Option<u32>) {
    let Ok(manager) = GlobalHotKeyManager::new() else {
        return (None, None, None);
    };
    let mods = Some(Modifiers::CONTROL | Modifiers::SHIFT);
    let hk_toggle = HotKey::new(mods, Code::KeyO);
    let toggle_id = hk_toggle.id();
    let toggle_ok = manager.register(hk_toggle).is_ok();
    let hk_click = HotKey::new(mods, Code::KeyC);
    let click_id = hk_click.id();
    let click_ok = manager.register(hk_click).is_ok();
    (Some(manager), if toggle_ok { Some(toggle_id) } else { None }, if click_ok { Some(click_id) } else { None })
}

pub fn base36(mut n: u64) -> String {
    const D: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n == 0 {
        return "0".into();
    }
    let mut out = Vec::new();
    while n > 0 {
        out.push(D[(n % 36) as usize]);
        n /= 36;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

pub fn bounds_changed(a: &Option<Bounds>, b: &Bounds) -> bool {
    match a {
        Some(o) => (o.x - b.x).abs() > 1.0 || (o.y - b.y).abs() > 1.0 || (o.width - b.width).abs() > 1.0 || (o.height - b.height).abs() > 1.0,
        None => true,
    }
}

/// Whether the saved window rectangle is at least partly on a visible screen.
pub fn bounds_visible(b: &Bounds) -> bool {
    if !(b.width.is_finite() && b.height.is_finite() && b.x.is_finite() && b.y.is_finite()) {
        return false;
    }
    if b.width < MIN_W as f64 || b.height < MIN_H as f64 {
        return false;
    }
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
        };
        unsafe {
            let sx = GetSystemMetrics(SM_XVIRTUALSCREEN) as f64;
            let sy = GetSystemMetrics(SM_YVIRTUALSCREEN) as f64;
            let sw = GetSystemMetrics(SM_CXVIRTUALSCREEN) as f64;
            let sh = GetSystemMetrics(SM_CYVIRTUALSCREEN) as f64;
            if sw <= 0.0 || sh <= 0.0 {
                return false;
            }
            // Require the title bar area to be reachable so the window can always be grabbed again.
            let left = b.x.max(sx);
            let right = (b.x + b.width).min(sx + sw);
            let top = b.y.max(sy);
            let bottom = (b.y + 32.0).min(sy + sh);
            (right - left) >= 80.0 && (bottom - top) >= 20.0
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        true
    }
}

#[cfg(target_os = "windows")]
fn process_memory_mb() -> Option<u64> {
    use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    unsafe {
        let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) != 0 {
            Some(((pmc.WorkingSetSize as u64) / (1024 * 1024)).max(1))
        } else {
            None
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn process_memory_mb() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base36_is_lowercase_alnum() {
        assert_eq!(base36(0), "0");
        assert_eq!(base36(35), "z");
        assert_eq!(base36(36), "10");
        assert!(base36(1_700_000_000_000).chars().all(|c| c.is_ascii_digit() || c.is_ascii_lowercase()));
    }

    #[test]
    fn bounds_change_detection() {
        let b = Bounds { x: 10.0, y: 20.0, width: 400.0, height: 600.0 };
        assert!(bounds_changed(&None, &b));
        assert!(!bounds_changed(&Some(b), &b));
        let moved = Bounds { x: 11.5, ..b };
        assert!(bounds_changed(&Some(b), &moved));
    }
}

