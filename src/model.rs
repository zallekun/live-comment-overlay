//! Shared data model, mirroring the original TypeScript `src/shared/types.ts` and `obs.ts`.
//! JSON field names match the upstream web pages so the embedded overlay/mobile assets work unchanged.

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const MAX_SOURCES: usize = 6;
pub const SAMPLE_GIFT_IMAGE: &str = "https://p16-webcast.tiktokcdn.com/img/maliva/webcast-va/eba3a9bb85c33e017f3648eaf88d7189~tplv-obj.png";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    #[default]
    Tiktok,
    Youtube,
    Twitch,
    Kick,
}

impl Platform {
    pub const ALL: [Platform; 4] = [Platform::Tiktok, Platform::Youtube, Platform::Twitch, Platform::Kick];

    pub fn as_str(self) -> &'static str {
        match self {
            Platform::Tiktok => "tiktok",
            Platform::Youtube => "youtube",
            Platform::Twitch => "twitch",
            Platform::Kick => "kick",
        }
    }

    pub fn from_str(s: &str) -> Option<Platform> {
        match s {
            "tiktok" => Some(Platform::Tiktok),
            "youtube" => Some(Platform::Youtube),
            "twitch" => Some(Platform::Twitch),
            "kick" => Some(Platform::Kick),
            _ => None,
        }
    }

    /// Display name (`PLATFORM_NAME` upstream).
    pub fn name(self) -> &'static str {
        match self {
            Platform::Tiktok => "TikTok",
            Platform::Youtube => "YouTube",
            Platform::Twitch => "Twitch",
            Platform::Kick => "Kick",
        }
    }

    /// Short tag shown in the app list (`TT`, `YT`, `TW`, `KC`).
    pub fn short(self) -> &'static str {
        match self {
            Platform::Tiktok => "TT",
            Platform::Youtube => "YT",
            Platform::Twitch => "TW",
            Platform::Kick => "KC",
        }
    }

    pub fn color(self) -> (u8, u8, u8) {
        match self {
            Platform::Tiktok => (254, 44, 85),
            Platform::Youtube => (255, 0, 51),
            Platform::Twitch => (169, 112, 255),
            Platform::Kick => (83, 252, 24),
        }
    }

    /// Placeholder for the input field.
    pub fn input_hint(self) -> &'static str {
        match self {
            Platform::Tiktok => "Username TikTok atau link live",
            Platform::Youtube => "Link live / video ID / @handle YouTube",
            Platform::Twitch => "Nama channel atau link Twitch",
            Platform::Kick => "Nama channel atau link Kick",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Source {
    pub id: String,
    pub platform: Platform,
    #[serde(default)]
    pub input: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Host,
    Mod,
    Vip,
    Sub,
}

impl Role {
    pub fn label(self) -> &'static str {
        match self {
            Role::Host => "Host",
            Role::Mod => "Mod",
            Role::Vip => "VIP",
            Role::Sub => "Sub",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnState {
    Idle,
    Connecting,
    Connected,
    Reconnecting,
    Offline,
    Ended,
    Error,
}

impl ConnState {
    /// `isBusy` upstream.
    pub fn is_busy(self) -> bool {
        matches!(self, ConnState::Connecting | ConnState::Connected | ConnState::Reconnecting)
    }

    /// `STATE_LABEL` upstream (Indonesian).
    pub fn label(self) -> &'static str {
        match self {
            ConnState::Idle => "Belum terhubung",
            ConnState::Connecting => "Menghubungkan.",
            ConnState::Connected => "Live",
            ConnState::Reconnecting => "Menyambung ulang.",
            ConnState::Offline => "Sedang tidak live",
            ConnState::Ended => "Live telah berakhir",
            ConnState::Error => "Gagal terhubung",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PaidKind {
    Superchat,
    Sticker,
    Member,
    Gift,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PaidInfo {
    pub kind: PaidKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amount: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

/// Text or image emoji inside a comment (`ChatPart` upstream).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "t")]
pub enum ChatPart {
    #[serde(rename = "text")]
    Text { v: String },
    #[serde(rename = "emoji")]
    Emoji { url: String, alt: String },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct GiftInfo {
    pub name: String,
    pub count: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ChatItem {
    pub id: u64,
    pub platform: Platform,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no: Option<u32>,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub nick: String,
    #[serde(default)]
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<Role>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paid: Option<PaidInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parts: Option<Vec<ChatPart>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gift: Option<GiftInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team: Option<u32>,
}

impl ChatItem {
    pub fn new(id: u64, platform: Platform) -> Self {
        Self {
            id,
            platform,
            ..Default::default()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EventKind {
    Join,
    Follow,
    Share,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EventItem {
    pub id: u64,
    pub kind: EventKind,
    pub user: String,
    pub nick: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GiftItem {
    pub id: u64,
    pub user: String,
    pub nick: String,
    pub gift: String,
    pub count: i64,
    pub diamonds: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Stats {
    pub viewers: i64,
    #[serde(rename = "totalViewers")]
    pub total_viewers: i64,
    pub likes: i64,
}

impl Default for Stats {
    fn default() -> Self {
        Self {
            viewers: 0,
            total_viewers: 0,
            likes: 0,
        }
    }
}

/// A batch of new data from one connector.
#[derive(Clone, Debug)]
pub struct Batch {
    pub source: String,
    pub platform: Platform,
    pub stats: Option<Stats>,
    pub chats: Vec<ChatItem>,
    pub gifts: Vec<GiftItem>,
    pub events: Vec<EventItem>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StatusPayload {
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub platform: Platform,
    pub state: ConnState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct StatusWithNo {
    #[serde(flatten)]
    pub status: StatusPayload,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no: Option<u32>,
}

/// Status of one embedded web server (OBS overlay or mobile monitor), shown in Settings.
#[derive(Clone, Debug, Serialize)]
pub struct ServerInfo {
    pub enabled: bool,
    pub urls: Vec<String>,
    pub clients: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RowKind {
    Chat,
    Follow,
    Share,
    Gift,
    /// Only used by the native app list; never sent to web pages (overlay/mobile skip joins).
    Join,
}

/// One row sent to the overlay / mobile pages (`FeedRow` upstream).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FeedRow {
    pub id: String,
    pub t: u64,
    pub platform: Platform,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no: Option<u32>,
    pub kind: RowKind,
    pub nick: String,
    pub user: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parts: Option<Vec<ChatPart>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paid: Option<PaidInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<Role>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<i64>,
}

/* ------------------------------------------------------------------ */
/* OBS overlay configuration                                           */
/* ------------------------------------------------------------------ */

pub const BUBBLES: [&str; 7] = ["none", "dark", "light", "glass", "gradient", "outline", "neon"];
pub const ANIMS: [&str; 7] = ["none", "fade", "slide", "rise", "pop", "bounce", "flip"];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ObsConfig {
    pub bubble: String,
    pub accent: String,
    pub opacity: u32,
    pub radius: u32,
    pub max_width: u32,
    pub clamp: u32,
    pub anim: String,
    pub anim_ms: u32,
    pub size: u32,
    pub gap: u32,
    pub lines: u32,
    pub fade: u32,
    pub align: String,
    pub side: String,
    pub layout: String,
    pub avatar: bool,
    pub badges: bool,
    pub tag: String,
    pub tag_style: String,
    pub gift: bool,
    pub follow: bool,
    pub share: bool,
}

impl Default for ObsConfig {
    fn default() -> Self {
        Self {
            bubble: "dark".into(),
            accent: "#4f9cff".into(),
            opacity: 80,
            radius: 16,
            max_width: 85,
            clamp: 0,
            anim: "pop".into(),
            anim_ms: 350,
            size: 22,
            gap: 8,
            lines: 8,
            fade: 0,
            align: "bottom".into(),
            side: "left".into(),
            layout: "stacked".into(),
            avatar: true,
            badges: true,
            tag: "auto".into(),
            tag_style: "logo".into(),
            gift: true,
            follow: true,
            share: true,
        }
    }
}

fn num_in(v: Option<&Value>, min: f64, max: f64, cur: u32) -> u32 {
    match v.and_then(Value::as_f64) {
        Some(n) if n.is_finite() => n.clamp(min, max).round() as u32,
        _ => cur,
    }
}

fn choice_in(v: Option<&Value>, choices: &[&str], cur: &str) -> String {
    match v.and_then(Value::as_str) {
        Some(s) if choices.contains(&s) => s.to_string(),
        _ => cur.to_string(),
    }
}

fn bool_in(v: Option<&Value>, cur: bool) -> bool {
    match v.and_then(Value::as_bool) {
        Some(b) => b,
        None => cur,
    }
}

/// Merge `patch` into `cur`; unknown or out-of-range values are ignored / clamped (`cleanObs` upstream).
pub fn clean_obs(patch: &Value, cur: &ObsConfig) -> ObsConfig {
    let obj = patch.as_object();
    let get = |k: &str| obj.and_then(|o| o.get(k));
    let mut next = cur.clone();
    next.bubble = choice_in(get("bubble"), &BUBBLES, &cur.bubble);
    if let Some(s) = get("accent").and_then(Value::as_str) {
        if s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit()) {
            next.accent = s.to_string();
        }
    }
    next.opacity = num_in(get("opacity"), 20.0, 100.0, cur.opacity);
    next.radius = num_in(get("radius"), 0.0, 40.0, cur.radius);
    next.max_width = num_in(get("maxWidth"), 30.0, 100.0, cur.max_width);
    next.clamp = num_in(get("clamp"), 0.0, 10.0, cur.clamp);
    next.anim = choice_in(get("anim"), &ANIMS, &cur.anim);
    next.anim_ms = num_in(get("animMs"), 100.0, 1500.0, cur.anim_ms);
    next.size = num_in(get("size"), 8.0, 120.0, cur.size);
    next.gap = num_in(get("gap"), 0.0, 40.0, cur.gap);
    next.lines = num_in(get("lines"), 1.0, 50.0, cur.lines);
    next.fade = num_in(get("fade"), 0.0, 3600.0, cur.fade);
    next.align = choice_in(get("align"), &["bottom", "top"], &cur.align);
    next.side = choice_in(get("side"), &["left", "right"], &cur.side);
    next.layout = choice_in(get("layout"), &["stacked", "inline"], &cur.layout);
    next.avatar = bool_in(get("avatar"), cur.avatar);
    next.badges = bool_in(get("badges"), cur.badges);
    next.tag = choice_in(get("tag"), &["auto", "on", "off"], &cur.tag);
    next.tag_style = choice_in(get("tagStyle"), &["text", "logo"], &cur.tag_style);
    next.gift = bool_in(get("gift"), cur.gift);
    next.follow = bool_in(get("follow"), cur.follow);
    next.share = bool_in(get("share"), cur.share);
    next
}

/* ------------------------------------------------------------------ */
/* Settings                                                            */
/* ------------------------------------------------------------------ */

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct Bounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub sources: Vec<Source>,
    pub mode: String,
    pub theme: String,
    pub chat_style: String,
    pub opacity: f64,
    pub font_size: f64,
    pub hide_avatars: bool,
    pub show_level: bool,
    pub show_team: bool,
    pub source_style: String,
    pub overlay_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overlay_token: Option<String>,
    pub obs: ObsConfig,
    pub mobile_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mobile_token: Option<String>,
    pub auto_check_update: bool,
    pub show_join: bool,
    pub show_follow: bool,
    pub show_share: bool,
    pub show_gift: bool,
    pub no_animation: bool,
    pub disable_gpu: bool,
    pub click_through: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<Bounds>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sign_api_key: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            sources: vec![
                Source { id: "tiktok".into(), platform: Platform::Tiktok, input: String::new() },
                Source { id: "youtube".into(), platform: Platform::Youtube, input: String::new() },
            ],
            mode: "full".into(),
            theme: "dark".into(),
            chat_style: "bubble".into(),
            opacity: 0.92,
            font_size: 13.0,
            hide_avatars: true,
            show_level: true,
            show_team: true,
            source_style: "logo".into(),
            overlay_enabled: false,
            overlay_token: None,
            obs: ObsConfig::default(),
            mobile_enabled: false,
            mobile_token: None,
            auto_check_update: true,
            show_join: true,
            show_follow: true,
            show_share: true,
            show_gift: true,
            no_animation: false,
            disable_gpu: false,
            click_through: false,
            bounds: None,
            sign_api_key: None,
        }
    }
}

/// Clean a source list from untrusted settings JSON (`cleanSources` upstream). Always leaves at least one source.
pub fn clean_sources(raw: Option<&Value>, fallback: Vec<Source>) -> Vec<Source> {
    let Some(arr) = raw.and_then(Value::as_array) else {
        return fallback;
    };
    let mut out: Vec<Source> = Vec::new();
    for r in arr {
        let Some(platform) = r.get("platform").and_then(Value::as_str).and_then(Platform::from_str) else {
            continue;
        };
        let id = match r.get("id") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Number(n)) => n.to_string(),
            _ => continue,
        };
        if id.is_empty() || id.len() > 24 || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            continue;
        }
        if out.len() >= MAX_SOURCES || out.iter().any(|s| s.id == id) {
            continue;
        }
        let input: String = match r.get("input") {
            Some(Value::String(s)) => s.chars().take(200).collect(),
            Some(Value::Number(n)) => n.to_string(),
            Some(Value::Bool(b)) => b.to_string(),
            _ => String::new(),
        };
        out.push(Source { id, platform, input });
    }
    if out.is_empty() {
        fallback
    } else {
        out
    }
}

impl Settings {
    /// Lenient loader mirroring `loadSettings` in the original `settings.ts`.
    pub fn from_json(raw: &Value) -> Settings {
        let mut s = Settings::default();
        let Some(obj) = raw.as_object() else {
            return s;
        };
        // v1.1.x migration: single `username` / `youtubeInput`
        let old = s
            .sources
            .iter()
            .map(|src| {
                let key = if src.platform == Platform::Tiktok { "username" } else { "youtubeInput" };
                let input = obj.get(key).and_then(Value::as_str).unwrap_or("").to_string();
                Source { input, ..src.clone() }
            })
            .collect::<Vec<_>>();
        s.sources = clean_sources(obj.get("sources"), old);

        if let Some(v) = obj.get("mode").and_then(Value::as_str) {
            if v == "full" || v == "compact" {
                s.mode = v.into();
            }
        }
        if let Some(v) = obj.get("theme").and_then(Value::as_str) {
            if v == "dark" || v == "light" {
                s.theme = v.into();
            }
        }
        if let Some(v) = obj.get("chatStyle").and_then(Value::as_str) {
            if v == "bubble" || v == "compact" {
                s.chat_style = v.into();
            }
        }
        if let Some(v) = obj.get("opacity").and_then(Value::as_f64) {
            if v.is_finite() {
                s.opacity = v.clamp(0.3, 1.0);
            }
        }
        if let Some(v) = obj.get("fontSize").and_then(Value::as_f64) {
            if v.is_finite() {
                s.font_size = v.clamp(11.0, 20.0);
            }
        }
        if let Some(v) = obj.get("hideAvatars").and_then(Value::as_bool) {
            s.hide_avatars = v;
        }
        if let Some(v) = obj.get("showLevel").and_then(Value::as_bool) {
            s.show_level = v;
        }
        if let Some(v) = obj.get("showTeam").and_then(Value::as_bool) {
            s.show_team = v;
        }
        if let Some(v) = obj.get("sourceStyle").and_then(Value::as_str) {
            if v == "text" || v == "logo" {
                s.source_style = v.into();
            }
        }
        if let Some(v) = obj.get("overlayEnabled").and_then(Value::as_bool) {
            s.overlay_enabled = v;
        }
        if let Some(v) = obj.get("overlayToken").and_then(Value::as_str) {
            if is_overlay_token(v) {
                s.overlay_token = Some(v.to_string());
            }
        }
        if let Some(v) = obj.get("obs") {
            s.obs = clean_obs(v, &ObsConfig::default());
        }
        if let Some(v) = obj.get("mobileEnabled").and_then(Value::as_bool) {
            s.mobile_enabled = v;
        }
        if let Some(v) = obj.get("mobileToken").and_then(Value::as_str) {
            if is_mobile_token(v) {
                s.mobile_token = Some(v.to_string());
            }
        }
        if let Some(v) = obj.get("autoCheckUpdate").and_then(Value::as_bool) {
            s.auto_check_update = v;
        }
        if let Some(v) = obj.get("showJoin").and_then(Value::as_bool) {
            s.show_join = v;
        }
        if let Some(v) = obj.get("showFollow").and_then(Value::as_bool) {
            s.show_follow = v;
        }
        if let Some(v) = obj.get("showShare").and_then(Value::as_bool) {
            s.show_share = v;
        }
        if let Some(v) = obj.get("showGift").and_then(Value::as_bool) {
            s.show_gift = v;
        }
        if let Some(v) = obj.get("noAnimation").and_then(Value::as_bool) {
            s.no_animation = v;
        }
        if let Some(v) = obj.get("disableGpu").and_then(Value::as_bool) {
            s.disable_gpu = v;
        }
        if let Some(v) = obj.get("clickThrough").and_then(Value::as_bool) {
            s.click_through = v;
        }
        if let Some(b) = obj.get("bounds").and_then(Value::as_object) {
            let g = |k: &str| b.get(k).and_then(Value::as_f64).filter(|n| n.is_finite());
            if let (Some(x), Some(y), Some(width), Some(height)) = (g("x"), g("y"), g("width"), g("height")) {
                if width > 0.0 && height > 0.0 {
                    s.bounds = Some(Bounds { x, y, width, height });
                }
            }
        }
        if let Some(v) = obj.get("signApiKey").and_then(Value::as_str) {
            let k: String = v.trim().chars().take(200).collect();
            if !k.is_empty() {
                s.sign_api_key = Some(k);
            }
        }
        // clickThrough is never restored at startup so the user cannot get locked out of the overlay.
        s.click_through = false;
        s
    }

    /// Normalise user-edited values before saving (`saveSettings` upstream).
    pub fn sanitized(mut self, prev: &Settings) -> Settings {
        self.sources = clean_sources(serde_json::to_value(&self.sources).ok().as_ref(), prev.sources.clone());
        if self.mode != "full" && self.mode != "compact" {
            self.mode = prev.mode.clone();
        }
        if self.theme != "dark" && self.theme != "light" {
            self.theme = prev.theme.clone();
        }
        if self.chat_style != "bubble" && self.chat_style != "compact" {
            self.chat_style = prev.chat_style.clone();
        }
        if !self.opacity.is_finite() {
            self.opacity = prev.opacity;
        }
        self.opacity = self.opacity.clamp(0.3, 1.0);
        if !self.font_size.is_finite() {
            self.font_size = prev.font_size;
        }
        self.font_size = self.font_size.clamp(11.0, 20.0);
        if self.source_style != "text" && self.source_style != "logo" {
            self.source_style = prev.source_style.clone();
        }
        if let Some(t) = &self.overlay_token {
            if !is_overlay_token(t) {
                self.overlay_token = prev.overlay_token.clone();
            }
        }
        if let Some(t) = &self.mobile_token {
            if !is_mobile_token(t) {
                self.mobile_token = prev.mobile_token.clone();
            }
        }
        self.obs = clean_obs(&serde_json::to_value(&self.obs).unwrap_or(Value::Null), &prev.obs);
        self.sign_api_key = self
            .sign_api_key
            .map(|k| k.trim().chars().take(200).collect::<String>())
            .filter(|k| !k.is_empty());
        self
    }
}

pub fn is_overlay_token(s: &str) -> bool {
    s.len() == 32 && s.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

pub fn is_mobile_token(s: &str) -> bool {
    s.len() == 10 && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

/// `sourceNo` upstream: distinguishes multiple live sources of the same platform when more than one is busy.
pub fn source_no(sources: &[Source], state_of: impl Fn(&str) -> Option<ConnState>, id: &str) -> Option<u32> {
    let me = sources.iter().find(|s| s.id == id)?;
    let same: Vec<&Source> = sources.iter().filter(|s| s.platform == me.platform).collect();
    let busy = same.iter().filter(|s| state_of(&s.id).map(|st| st.is_busy()).unwrap_or(false)).count();
    if busy > 1 {
        same.iter().position(|s| s.id == id).map(|i| (i + 1) as u32)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn obs_cleaning_clamps_and_keeps_choices() {
        let cur = ObsConfig::default();
        let next = clean_obs(
            &json!({"opacity": 999, "radius": -5, "bubble": "weird", "accent": "red", "size": 30, "avatar": false, "maxWidth": 10}),
            &cur,
        );
        assert_eq!(next.opacity, 100);
        assert_eq!(next.radius, 0);
        assert_eq!(next.bubble, "dark");
        assert_eq!(next.accent, "#4f9cff");
        assert_eq!(next.size, 30);
        assert!(!next.avatar);
        assert_eq!(next.max_width, 30);
    }

    #[test]
    fn sources_are_cleaned() {
        let fallback = Settings::default().sources;
        let out = clean_sources(
            Some(&json!([
                {"id": "bad id!", "platform": "tiktok"},
                {"id": "ok_1", "platform": "kick", "input": "channel"},
                {"id": "ok_1", "platform": "twitch"},
                {"id": "x2", "platform": "nope"}
            ])),
            fallback.clone(),
        );
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].id, "ok_1");
        assert_eq!(out[0].platform, Platform::Kick);
        assert_eq!(clean_sources(Some(&json!([])), fallback.clone()).len(), fallback.len());
    }

    #[test]
    fn legacy_settings_migrate_and_click_through_resets() {
        let s = Settings::from_json(&json!({
            "username": "@someone", "youtubeInput": "dQw4w9WgXcQ",
            "clickThrough": true, "opacity": 5, "theme": "neon", "overlayToken": "ABC"
        }));
        assert_eq!(s.sources[0].input, "@someone");
        assert_eq!(s.sources[1].input, "dQw4w9WgXcQ");
        assert!(!s.click_through);
        assert_eq!(s.opacity, 1.0);
        assert_eq!(s.theme, "dark");
        assert!(s.overlay_token.is_none());
    }

    #[test]
    fn source_numbering() {
        let sources = vec![
            Source { id: "youtube".into(), platform: Platform::Youtube, input: String::new() },
            Source { id: "tiktok".into(), platform: Platform::Tiktok, input: String::new() },
            Source { id: "yo2".into(), platform: Platform::Youtube, input: String::new() },
        ];
        let state = |id: &str| match id {
            "youtube" => Some(ConnState::Connected),
            "yo2" => Some(ConnState::Connecting),
            _ => Some(ConnState::Connected),
        };
        assert_eq!(source_no(&sources, state, "youtube"), Some(1));
        assert_eq!(source_no(&sources, state, "yo2"), Some(2));
        assert_eq!(source_no(&sources, state, "tiktok"), None);
    }

    #[test]
    fn feed_row_json_shape() {
        let row = FeedRow {
            id: "abc-1".into(),
            t: 5,
            platform: Platform::Tiktok,
            source: Some("tiktok".into()),
            no: None,
            kind: RowKind::Chat,
            nick: "Rani".into(),
            user: "rani".into(),
            text: "hi".into(),
            avatar: None,
            parts: Some(vec![
                ChatPart::Text { v: "a ".into() },
                ChatPart::Emoji { url: "https://x/y.png".into(), alt: "e".into() },
            ]),
            paid: None,
            level: Some(12),
            role: None,
            team: Some(8),
            image: None,
            count: None,
        };
        let v = serde_json::to_value(&row).unwrap();
        assert_eq!(v["id"], "abc-1");
        assert_eq!(v["kind"], "chat");
        assert_eq!(v["parts"][1]["t"], "emoji");
        assert!(v.get("avatar").is_none());
        let cfg = serde_json::to_value(ObsConfig::default()).unwrap();
        assert_eq!(cfg["maxWidth"], 85);
        assert_eq!(cfg["tagStyle"], "logo");
    }
}
