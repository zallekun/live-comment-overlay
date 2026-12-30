//! YouTube live chat via InnerTube, ported from `youtube.ts` without the heavy `youtubei.js` dependency.
//!
//! Flow:
//! 1. Channel targets: GET `/@handle/live` and follow the canonical `watch?v=ID` when the page says it is live.
//! 2. GET the watch page, read `ytInitialData` + `ytInitialPlayerResponse` (title, author, views, chat continuation).
//! 3. Long-poll `POST /youtubei/v1/live_chat/get_live_chat?prettyPrint=false` with the continuation token.
//! 4. Refresh the watch page every 60 s for total views, likes and concurrent viewers.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::Env;
use crate::model::*;

const MAX_PENDING_CHATS: usize = 500;
const MAX_ATTEMPTS: u32 = 40;
const FETCH_TIMEOUT: Duration = Duration::from_secs(10);
const REFRESH_EVERY: Duration = Duration::from_secs(60);
const SHOWN_CAP: usize = 20_000;
const SEEN_CAP: usize = 100_000;
const CLIENT_VERSION: &str = "2.20240726.00.00";
const CONSENT_COOKIE: &str = "CONSENT=YES+1; SOCS=CAI";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Video(String),
    Channel(String),
}

fn is_watch_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

fn is_id11(s: &str) -> bool {
    s.len() == 11 && s.chars().all(is_watch_char)
}

fn take_watch_id(after: &str) -> Option<String> {
    let id: String = after.chars().take(11).collect();
    if !is_id11(&id) {
        return None;
    }
    // Must not be followed by another word/hyphen character (mirrors the (?![\w-]) lookahead).
    if let Some(next) = after.chars().nth(11) {
        if is_watch_char(next) {
            return None;
        }
    }
    Some(id)
}

pub fn parse_target(input: &str) -> Option<Target> {
    let s = input.trim();
    if s.is_empty() {
        return None;
    }
    let lower = s.to_ascii_lowercase();

    // Video links first.
    let video_markers = ["v=", "youtu.be/", "youtube.com/live/", "youtube.com/shorts/", "youtube.com/embed/", "youtube.com/video/"];
    for marker in video_markers {
        if let Some(pos) = lower.find(marker) {
            // `v=` is only valid as a query parameter (preceded by ? or &)
            if marker == "v=" {
                let prev_ok = pos == 0 || matches!(s.as_bytes().get(pos - 1), Some(b'?') | Some(b'&'));
                if !prev_ok {
                    continue;
                }
            }
            if let Some(id) = take_watch_id(&s[pos + marker.len()..]) {
                return Some(Target::Video(id));
            }
        }
    }

    // Channel links.
    if let Some(pos) = lower.find("youtube.com/@") {
        let rest = &s[pos + "youtube.com/@".len()..];
        let handle: String = rest.chars().take_while(|c| is_watch_char(*c) || *c == '.').collect();
        if handle.len() >= 2 {
            return Some(Target::Channel(format!("@{handle}")));
        }
    }
    if let Some(pos) = lower.find("youtube.com/channel/") {
        let idpart: String = s[pos + "youtube.com/channel/".len()..].chars().take_while(|c| is_watch_char(*c)).collect();
        if idpart.starts_with("UC") && idpart.len() >= 3 {
            return Some(Target::Channel(format!("channel/{idpart}")));
        }
    }

    // Bare forms.
    if s.starts_with("UC") && s.chars().all(is_watch_char) && s.len() >= 10 {
        return Some(Target::Channel(format!("channel/{s}")));
    }
    if s.starts_with('@') {
        let handle = &s[1..];
        if (3..=40).contains(&handle.chars().count()) && handle.chars().all(|c| is_watch_char(c) || c == '.') {
            return Some(Target::Channel(s.to_string()));
        }
        return None;
    }
    if is_id11(s) {
        return Some(Target::Video(s.to_string()));
    }
    let len = s.chars().count();
    if (3..=40).contains(&len) && s.chars().all(|c| is_watch_char(c) || c == '.') {
        return Some(Target::Channel(format!("@{s}")));
    }
    None
}

/// Extract `{...}` JSON following `name = ` (or `name":`) in an HTML page, balancing braces and skipping strings.
pub fn extract_embedded_json(html: &str, name: &str) -> Option<Value> {
    let bytes = html.as_bytes();
    let mut from = 0usize;
    while let Some(rel) = html[from..].find(name) {
        let idx = from + rel;
        from = idx + name.len();
        let mut i = from;
        // optional closing quote for `"name":`
        if i < bytes.len() && bytes[i] == b'"' {
            i += 1;
        }
        while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
            i += 1;
        }
        if i >= bytes.len() || (bytes[i] != b'=' && bytes[i] != b':') {
            continue;
        }
        i += 1;
        while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'{' {
            continue;
        }
        if let Some(v) = scan_json(html, i) {
            return Some(v);
        }
    }
    None
}

fn scan_json(text: &str, start: usize) -> Option<Value> {
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    let mut in_str = false;
    let mut escape = false;
    let mut i = start;
    while i < bytes.len() {
        let c = bytes[i];
        if in_str {
            if escape {
                escape = false;
            } else if c == b'\\' {
                escape = true;
            } else if c == b'"' {
                in_str = false;
            }
        } else {
            match c {
                b'"' => in_str = true,
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return serde_json::from_str::<Value>(&text[start..=i]).ok();
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    None
}

/// Parse strings like "1.234", "1,2K", "1,2 rb", "3.4M" into a number.
pub fn parse_count_str(v: &str) -> Option<i64> {
    let lower = v.trim().to_ascii_lowercase();
    let chars: Vec<char> = lower.chars().collect();
    let mut i = 0;
    while i < chars.len() && !chars[i].is_ascii_digit() {
        i += 1;
    }
    if i >= chars.len() {
        return None;
    }
    let start = i;
    while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.' || chars[i] == ',') {
        i += 1;
    }
    let token: String = chars[start..i].iter().collect();
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    let rest: String = chars[i..].iter().take(2).collect();
    let (mult, consumed): (f64, usize) = if rest.starts_with("rb") {
        (1e3, 2)
    } else if rest.starts_with("jt") {
        (1e6, 2)
    } else if rest.starts_with('k') {
        (1e3, 1)
    } else if rest.starts_with('m') {
        (1e6, 1)
    } else {
        (1.0, 0)
    };
    if consumed > 0 {
        // A unit letter must not be the start of a longer word (e.g. "1.2 million" still works, "1.2k" works).
        if rest.chars().nth(consumed).map(|c| c.is_ascii_alphabetic()).unwrap_or(false) && rest != "rb" && rest != "jt" {
            // e.g. "1.2kg" is not a count suffix; fall through without multiplier
        }
        let num = token.replace(',', ".");
        let n = num.parse::<f64>().ok()?;
        if n.is_finite() {
            return Some((n * mult).round() as i64);
        }
    }
    let n = token.replace(['.', ','], "").parse::<i64>().ok()?;
    Some(n)
}

pub fn parse_count(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f.round() as i64)),
        Value::String(s) => parse_count_str(s),
        _ => None,
    }
}

fn text_of(x: &Value) -> String {
    match x {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        Value::Object(_) => {
            if let Some(s) = x.get("simpleText").and_then(Value::as_str) {
                return s.trim().to_string();
            }
            if let Some(runs) = x.get("runs").and_then(Value::as_array) {
                let mut out = String::new();
                for r in runs {
                    if let Some(t) = r.get("text").and_then(Value::as_str) {
                        out.push_str(t);
                    }
                }
                if !out.is_empty() {
                    return out.trim().to_string();
                }
            }
            if let Some(s) = x.get("content").and_then(Value::as_str) {
                return s.trim().to_string();
            }
            if let Some(t) = x.get("text").and_then(Value::as_str) {
                return t.trim().to_string();
            }
            String::new()
        }
        _ => String::new(),
    }
}

/// Breadth-first search for the first value under an object key.
fn find_key<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v {
        Value::Object(map) => {
            if let Some(x) = map.get(key) {
                return Some(x);
            }
            for val in map.values() {
                if let Some(found) = find_key(val, key) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => {
            for val in arr {
                if let Some(found) = find_key(val, key) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn https_url(url: &str) -> Option<String> {
    let u = url.trim();
    if u.starts_with("//") {
        Some(format!("https:{u}"))
    } else if u.len() >= 8 && u[..8].eq_ignore_ascii_case("https://") {
        Some(u.to_string())
    } else if u.len() >= 7 && u[..7].eq_ignore_ascii_case("http://") {
        Some(format!("https://{}", &u[7..]))
    } else {
        None
    }
}

fn emoji_image(img: &Value, min_width: i64) -> Option<String> {
    let list: Vec<&Value> = if let Some(a) = img.as_array() {
        a.iter().collect()
    } else if let Some(a) = img.get("thumbnails").and_then(Value::as_array) {
        a.iter().collect()
    } else if let Some(a) = img.get("sources").and_then(Value::as_array) {
        a.iter().collect()
    } else {
        Vec::new()
    };
    let width = |t: &Value| t.get("width").and_then(Value::as_i64).unwrap_or(0);
    let pick = list.iter().find(|t| width(t) >= min_width).or_else(|| list.last())?;
    https_url(pick.get("url").and_then(Value::as_str).unwrap_or(""))
}

fn is_custom_emoji_id(id: &str) -> bool {
    if id.contains('/') {
        return true;
    }
    let mut run = 0;
    for c in id.chars() {
        if c.is_ascii_alphabetic() {
            run += 1;
            if run >= 2 {
                return true;
            }
        } else {
            run = 0;
        }
    }
    false
}

/// Read a YouTube message (`runs` array) into plain text + optional image-emoji parts.
pub fn read_message(x: &Value) -> (String, Option<Vec<ChatPart>>) {
    let Some(runs) = x.get("runs").and_then(Value::as_array) else {
        return (text_of(x), None);
    };
    if runs.is_empty() {
        return (text_of(x), None);
    }
    let mut parts: Vec<ChatPart> = Vec::new();
    let mut text = String::new();
    let mut has_image = false;
    let add_text = |v: &str, text: &mut String, parts: &mut Vec<ChatPart>| {
        if v.is_empty() {
            return;
        }
        text.push_str(v);
        if let Some(ChatPart::Text { v: last }) = parts.last_mut() {
            last.push_str(v);
        } else {
            parts.push(ChatPart::Text { v: v.to_string() });
        }
    };
    for r in runs {
        let Some(e) = r.get("emoji").filter(|e| e.is_object()) else {
            let t = r.get("text").and_then(Value::as_str).unwrap_or("");
            add_text(t, &mut text, &mut parts);
            continue;
        };
        let id = e
            .get("emojiId")
            .and_then(Value::as_str)
            .or_else(|| e.get("emoji_id").and_then(Value::as_str))
            .or_else(|| r.get("text").and_then(Value::as_str))
            .unwrap_or("");
        let shortcut = e
            .get("shortcuts")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(Value::as_str)
            .unwrap_or("");
        let custom = e.get("isCustomEmoji").and_then(Value::as_bool).unwrap_or(false)
            || e.get("is_custom").and_then(Value::as_bool).unwrap_or(false)
            || e.get("is_custom_emoji").and_then(Value::as_bool).unwrap_or(false)
            || is_custom_emoji_id(id);
        if !custom {
            let t = if !id.is_empty() { id } else { shortcut };
            add_text(t, &mut text, &mut parts);
            continue;
        }
        match e.get("image").and_then(|img| emoji_image(img, 32)) {
            Some(url) => {
                has_image = true;
                parts.push(ChatPart::Emoji {
                    url,
                    alt: shortcut.to_string(),
                });
                text.push_str(shortcut);
            }
            None => add_text(shortcut, &mut text, &mut parts),
        }
    }
    (text.trim().to_string(), if has_image { Some(parts) } else { None })
}

#[derive(Debug, Default, Clone)]
pub struct WatchInfo {
    pub title: String,
    pub author: String,
    pub total_views: Option<i64>,
    pub viewers: Option<i64>,
    pub likes: Option<i64>,
    pub is_live: Option<bool>,
    pub chat_continuation: Option<String>,
}

pub fn parse_watch(html: &str) -> WatchInfo {
    let mut info = WatchInfo::default();
    let data = extract_embedded_json(html, "ytInitialData");
    let player = extract_embedded_json(html, "ytInitialPlayerResponse");

    if let Some(p) = &player {
        if let Some(vd) = p.get("videoDetails") {
            info.title = vd.get("title").and_then(Value::as_str).unwrap_or("").to_string();
            info.author = vd.get("author").and_then(Value::as_str).unwrap_or("").to_string();
            info.total_views = vd.get("viewCount").and_then(parse_count);
        }
        if let Some(b) = p
            .pointer("/microformat/playerMicroformatRenderer/liveBroadcastDetails")
            .filter(|v| v.is_object())
        {
            info.is_live = b.get("isLiveNow").and_then(Value::as_bool);
            if info.is_live.is_none() && b.get("endTimestamp").is_none() {
                info.is_live = Some(true);
            }
        }
    }

    if let Some(d) = &data {
        // Primary info (title, views, likes) lives under the first videoPrimaryInfoRenderer.
        let primary = d
            .pointer("/contents/twoColumnWatchNextResults/results/results/contents/0/videoPrimaryInfoRenderer")
            .or_else(|| find_key(d, "videoPrimaryInfoRenderer"));
        if let Some(vp) = primary {
            if info.title.is_empty() {
                info.title = text_of(&vp["title"]);
            }
            let vc = &vp["viewCount"]["videoViewCountRenderer"];
            info.viewers = parse_count(&vc["originalViewCount"]).or_else(|| {
                // "1,234 watching now" is in viewCount.runs / simpleText
                let s = text_of(&vc["viewCount"]);
                let lower = s.to_lowercase();
                if lower.contains("watching") || lower.contains("menonton") {
                    parse_count_str(&s)
                } else {
                    None
                }
            });
            // Likes: current view model or the older renderer.
            let like_vm = find_key(d, "segmentedLikeDislikeButtonViewModel")
                .and_then(|v| v.pointer("/likeButtonViewModel/likeButtonViewModel/toggleButtonViewModel/toggleButtonViewModel/defaultButtonViewModel/buttonViewModel/title"));
            let like_old = find_key(d, "segmentedLikeDislikeButtonRenderer")
                .and_then(|v| v.pointer("/likeButton/toggleButtonRenderer/defaultText/simpleText"));
            info.likes = like_vm.and_then(parse_count).or_else(|| like_old.and_then(parse_count));
        }

        // Live chat continuation from `conversationBar.liveChatRenderer.continuations[0]`.
        let bar = d
            .pointer("/contents/twoColumnWatchNextResults/conversationBar/liveChatRenderer")
            .or_else(|| find_key(d, "liveChatRenderer"));
        if let Some(lc) = bar {
            let direct = lc.pointer("/continuations/0/reloadContinuationData/continuation").and_then(Value::as_str);
            info.chat_continuation = direct
                .map(str::to_string)
                .or_else(|| {
                    lc.get("continuations")
                        .and_then(Value::as_array)
                        .and_then(|arr| arr.iter().find_map(|c| find_key(c, "continuation").and_then(Value::as_str).map(str::to_string)))
                })
                .or_else(|| find_key(lc, "continuation").and_then(Value::as_str).map(str::to_string));
        }
    }
    if info.title.chars().count() > 120 {
        info.title = info.title.chars().take(120).collect();
    }
    info
}

fn is_live_html(html: &str) -> bool {
    // Prefer the precise player flag when present; fall back to the raw flags used by the original app.
    if let Some(p) = extract_embedded_json(html, "ytInitialPlayerResponse") {
        if let Some(b) = p.pointer("/microformat/playerMicroformatRenderer/liveBroadcastDetails") {
            if let Some(v) = b.get("isLiveNow").and_then(Value::as_bool) {
                return v;
            }
        }
    }
    html.contains("\"isLiveNow\":true") || html.contains("\"isLive\":true")
}

pub fn canonical_video_id(html: &str) -> Option<String> {
    let rel = html.find("rel=\"canonical\"")?;
    let after_rel = &html[rel..];
    let watch = after_rel.find("watch?v=")?;
    let after = &after_rel[watch + "watch?v=".len()..];
    let id: String = after.chars().take(11).collect();
    if is_id11(&id) {
        Some(id)
    } else {
        None
    }
}

/* ------------------------------------------------------------------ */
/* Global shown-item registry                                          */
/* ------------------------------------------------------------------ */

struct Shown {
    map: HashMap<String, String>,
    order: VecDeque<String>,
}

static SHOWN: LazyLock<Mutex<Shown>> = LazyLock::new(|| {
    Mutex::new(Shown {
        map: HashMap::new(),
        order: VecDeque::new(),
    })
});

fn claim_shown(item_id: &str, source: &str) -> bool {
    if item_id.is_empty() {
        return true;
    }
    let mut g = SHOWN.lock().unwrap_or_else(|e| e.into_inner());
    if g.map.contains_key(item_id) {
        return false;
    }
    g.map.insert(item_id.to_string(), source.to_string());
    g.order.push_back(item_id.to_string());
    while g.order.len() > SHOWN_CAP {
        if let Some(old) = g.order.pop_front() {
            g.map.remove(&old);
        }
    }
    true
}

fn release_shown(source: &str) {
    let mut g = SHOWN.lock().unwrap_or_else(|e| e.into_inner());
    let Shown { map, order } = &mut *g;
    map.retain(|_, owner| owner != source);
    order.retain(|id| map.contains_key(id));
}

/* ------------------------------------------------------------------ */
/* HTTP helpers                                                        */
/* ------------------------------------------------------------------ */

fn friendly_reqwest(e: &reqwest::Error) -> (ConnState, String) {
    if e.is_timeout() || e.is_connect() || e.is_request() {
        (ConnState::Error, "Tidak ada koneksi internet atau YouTube tidak bisa dijangkau.".into())
    } else {
        (ConnState::Error, format!("Gagal terhubung ke YouTube: {}", e.to_string().chars().take(120).collect::<String>()))
    }
}

async fn find_live_video(env: &Env, path: &str) -> Result<Option<String>, (ConnState, String)> {
    let url = format!("https://www.youtube.com/{path}/live");
    let res = env
        .client
        .get(&url)
        .header("User-Agent", super::UA)
        .header("Accept-Language", "en-US,en;q=0.9")
        .header("Cookie", CONSENT_COOKIE)
        .timeout(FETCH_TIMEOUT)
        .send()
        .await
        .map_err(|e| friendly_reqwest(&e))?;
    let status = res.status();
    if status.as_u16() == 404 {
        return Err((ConnState::Error, "Channel atau video tidak ditemukan. Periksa link atau handle-nya.".into()));
    }
    if !status.is_success() {
        return Err((ConnState::Error, format!("Gagal terhubung ke YouTube: HTTP {}", status.as_u16())));
    }
    let html = res.text().await.map_err(|e| friendly_reqwest(&e))?;
    let Some(id) = canonical_video_id(&html) else {
        return Ok(None);
    };
    if is_live_html(&html) {
        Ok(Some(id))
    } else {
        Ok(None)
    }
}

async fn fetch_watch_html(env: &Env, video_id: &str) -> Result<String, (ConnState, String)> {
    let res = env
        .client
        .get(format!("https://www.youtube.com/watch?v={video_id}&hl=en&gl=US"))
        .header("User-Agent", super::UA)
        .header("Accept-Language", "en-US,en;q=0.9")
        .header("Cookie", CONSENT_COOKIE)
        .timeout(FETCH_TIMEOUT)
        .send()
        .await
        .map_err(|e| friendly_reqwest(&e))?;
    let status = res.status();
    if !status.is_success() {
        return Err((ConnState::Error, format!("Gagal terhubung ke YouTube: HTTP {}", status.as_u16())));
    }
    res.text().await.map_err(|e| friendly_reqwest(&e))
}

async fn fetch_chat(env: &Env, video_id: &str, continuation: &str) -> Result<Value, ()> {
    let body = json!({
        "context": { "client": { "clientName": "WEB", "clientVersion": CLIENT_VERSION, "hl": "en", "gl": "US" } },
        "continuation": continuation,
    });
    let res = env
        .client
        .post("https://www.youtube.com/youtubei/v1/live_chat/get_live_chat?prettyPrint=false")
        .header("User-Agent", super::UA)
        .header("Accept-Language", "en-US,en;q=0.9")
        .header("Cookie", CONSENT_COOKIE)
        .header("Origin", "https://www.youtube.com")
        .header("Referer", format!("https://www.youtube.com/watch?v={video_id}"))
        .header("X-YouTube-Client-Name", "1")
        .header("X-YouTube-Client-Version", CLIENT_VERSION)
        .json(&body)
        .timeout(Duration::from_secs(25))
        .send()
        .await
        .map_err(|_| ())?;
    if !res.status().is_success() {
        return Err(());
    }
    res.json::<Value>().await.map_err(|_| ())
}

/// Pick the next continuation token and how long to wait before polling (ms).
fn next_continuation(lc: &Value) -> Option<(String, u64)> {
    let arr = lc.get("continuations")?.as_array()?;
    let mut timed: Option<(String, u64)> = None;
    let mut other: Option<(String, u64)> = None;
    for c in arr {
        if let Some(d) = c.get("invalidationContinuationData") {
            if let Some(tok) = d.get("continuation").and_then(Value::as_str) {
                return Some((tok.to_string(), 0));
            }
        }
        if timed.is_none() {
            if let Some(d) = c.get("timedContinuationData") {
                if let Some(tok) = d.get("continuation").and_then(Value::as_str) {
                    let wait = d.get("timeoutMs").and_then(Value::as_i64).unwrap_or(5000).clamp(500, 10_000) as u64;
                    timed = Some((tok.to_string(), wait));
                }
            }
        }
        if other.is_none() {
            if let Some(d) = c.get("reloadContinuationData") {
                if let Some(tok) = d.get("continuation").and_then(Value::as_str) {
                    other = Some((tok.to_string(), 500));
                }
            }
        }
    }
    timed.or(other)
}

/* ------------------------------------------------------------------ */
/* State + message mapping                                             */
/* ------------------------------------------------------------------ */

struct YtState {
    chats: Vec<ChatItem>,
    stats: Stats,
    stats_dirty: bool,
    seen: HashSet<String>,
    avatars: HashMap<String, String>,
    seq: u64,
    video_id: String,
    label: String,
    title: String,
    yt_total: Option<i64>,
    peak: i64,
    item_types: HashMap<String, u32>,
    refresh_log: VecDeque<String>,
}

impl YtState {
    fn new() -> Self {
        Self {
            chats: Vec::new(),
            stats: Stats::default(),
            stats_dirty: false,
            seen: HashSet::new(),
            avatars: HashMap::new(),
            seq: 0,
            video_id: String::new(),
            label: String::new(),
            title: String::new(),
            yt_total: None,
            peak: 0,
            item_types: HashMap::new(),
            refresh_log: VecDeque::new(),
        }
    }

    fn count_type(&mut self, kind: &str) {
        if self.item_types.contains_key(kind) || self.item_types.len() < 40 {
            *self.item_types.entry(kind.to_string()).or_insert(0) += 1;
        }
    }

    fn recompute_total(&mut self) {
        let floor = (self.peak as usize).max(self.seen.len()).max(self.stats.viewers.max(0) as usize) as i64;
        let total = self.yt_total.unwrap_or(0).max(floor);
        if total != self.stats.total_viewers {
            self.stats.total_viewers = total;
            self.stats_dirty = true;
        }
    }

    fn set_viewers(&mut self, v: i64) {
        self.stats.viewers = v;
        self.stats_dirty = true;
        if v > self.peak {
            self.peak = v;
        }
        self.recompute_total();
    }

    fn mark_seen(&mut self, id: &str) {
        if id.is_empty() || self.seen.contains(id) || self.seen.len() >= SEEN_CAP {
            return;
        }
        self.seen.insert(id.to_string());
        self.recompute_total();
    }

    fn apply_watch(&mut self, info: &WatchInfo) {
        if !info.title.is_empty() {
            self.title = info.title.chars().take(120).collect();
        }
        if !info.author.is_empty() {
            self.label = info.author.clone();
        }
        if let Some(t) = info.total_views {
            self.yt_total = Some(t);
        }
        if let Some(v) = info.viewers {
            self.set_viewers(v);
        }
        if let Some(l) = info.likes {
            if l >= 0 && l != self.stats.likes {
                self.stats.likes = l;
                self.stats_dirty = true;
            }
        }
        self.recompute_total();
    }

    fn push_chat(&mut self, mut item: ChatItem) {
        self.seq += 1;
        item.id = self.seq;
        item.platform = Platform::Youtube;
        if self.chats.len() >= MAX_PENDING_CHATS {
            self.chats.remove(0);
        }
        self.chats.push(item);
    }

    fn handle_action(&mut self, action: &Value, source: &str) {
        let Some(item) = action.get("addChatItemAction").and_then(|a| a.get("item")).and_then(Value::as_object) else {
            return;
        };
        for (kind, val) in item {
            self.handle_item(kind, val, source);
        }
    }

    fn handle_item(&mut self, kind: &str, val: &Value, source: &str) {
        self.count_type(kind);
        let item_id = match val.get("id") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Number(n)) => n.to_string(),
            _ => String::new(),
        };
        if !item_id.is_empty() && !claim_shown(&item_id, source) {
            return;
        }

        // Header-based renderers carry author info inside `header.liveChatSponsorshipsHeaderRenderer`.
        let header = val
            .pointer("/header/liveChatSponsorshipsHeaderRenderer")
            .filter(|v| v.is_object())
            .unwrap_or(val);

        let (text, parts, paid): (String, Option<Vec<ChatPart>>, Option<PaidInfo>) = match kind {
            "liveChatTextMessageRenderer" => {
                let (t, p) = read_message(&val["message"]);
                (t, p, None)
            }
            "liveChatPaidMessageRenderer" => {
                let (t, p) = read_message(&val["message"]);
                let amount = text_of(&val["purchaseAmount"]);
                (
                    t,
                    p,
                    Some(PaidInfo {
                        kind: PaidKind::Superchat,
                        amount: if amount.is_empty() { None } else { Some(amount) },
                        image: None,
                    }),
                )
            }
            "liveChatPaidStickerRenderer" => {
                let amount = text_of(&val["purchaseAmount"]);
                (
                    String::new(),
                    None,
                    Some(PaidInfo {
                        kind: PaidKind::Sticker,
                        amount: if amount.is_empty() { None } else { Some(amount) },
                        image: emoji_image(&val["sticker"], 72),
                    }),
                )
            }
            "liveChatMembershipItemRenderer" => {
                let sub = &val["headerSubtext"];
                let (t, p) = if sub.get("runs").and_then(Value::as_array).map(|a| !a.is_empty()).unwrap_or(false) {
                    read_message(sub)
                } else {
                    read_message(&val["headerPrimaryText"])
                };
                (
                    t,
                    p,
                    Some(PaidInfo {
                        kind: PaidKind::Member,
                        amount: None,
                        image: None,
                    }),
                )
            }
            "liveChatSponsorshipsGiftPurchaseAnnouncementRenderer" | "liveChatSponsorshipsGiftRedemptionAnnouncementRenderer" => {
                let (t, p) = {
                    let m = header.get("primaryText").or_else(|| val.get("message")).or_else(|| val.get("primaryText"));
                    match m {
                        Some(m) => read_message(m),
                        None => (String::new(), None),
                    }
                };
                let img = emoji_image(&header["image"], 72).or_else(|| emoji_image(&val["giftImage"], 72));
                (
                    t,
                    p,
                    Some(PaidInfo {
                        kind: PaidKind::Gift,
                        amount: None,
                        image: img,
                    }),
                )
            }
            _ => return,
        };

        if text.is_empty() && parts.is_none() && paid.is_none() {
            return;
        }

        let nick = {
            let n = text_of(&val["authorName"]);
            if !n.is_empty() {
                n
            } else {
                let n = text_of(&header["authorName"]);
                if n.is_empty() { "Penonton".to_string() } else { n }
            }
        };
        let user = {
            let id = val
                .pointer("/authorChannelId/value")
                .or_else(|| val.get("authorExternalChannelId"))
                .or_else(|| header.pointer("/authorChannelId/value"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if id.is_empty() { nick.clone() } else { id.to_string() }
        };
        let avatar = val
            .pointer("/authorPhoto/thumbnails/0/url")
            .or_else(|| header.pointer("/authorPhoto/thumbnails/0/url"))
            .and_then(Value::as_str)
            .and_then(https_url)
            .or_else(|| self.avatars.get(&nick).cloned());
        if let Some(a) = &avatar {
            if self.avatars.contains_key(&nick) || self.avatars.len() < 5000 {
                self.avatars.insert(nick.clone(), a.clone());
            }
        }
        self.mark_seen(&user);
        self.push_chat(ChatItem {
            user,
            nick,
            text,
            parts,
            avatar,
            paid,
            ..ChatItem::new(0, Platform::Youtube)
        });
    }
}

fn set_connecting(env: &Env, source: &str, ever: bool, attempts: u32, st: &YtState) {
    if ever {
        env.status(
            source,
            Platform::Youtube,
            ConnState::Reconnecting,
            Some(&format!("Menyambung ulang (percobaan {attempts}).")),
            Some(&st.label),
            Some(&st.title),
        );
    } else {
        env.status(source, Platform::Youtube, ConnState::Connecting, None, None, None);
    }
}

fn write_report(env: &Env, source: &str, st: &YtState, state: &str, extra: &str) {
    let mut lines = Vec::new();
    lines.push(format!("Status: {state} | video: {} | channel: {}", if st.video_id.is_empty() { "-" } else { &st.video_id }, if st.label.is_empty() { "-" } else { &st.label }));
    lines.push(format!(
        "Stats terbaca: penonton {}, total {}, like {}",
        st.stats.viewers, st.stats.total_viewers, st.stats.likes
    ));
    lines.push(format!(
        "Sumber total: view_count YouTube={} | puncak penonton={} | akun unik berkomentar={}",
        st.yt_total.map(|v| v.to_string()).unwrap_or_else(|| "tidak ada".into()),
        st.peak,
        st.seen.len()
    ));
    if !extra.is_empty() {
        lines.push(extra.to_string());
    }
    lines.push("[tipe item chat yang diterima]".into());
    if st.item_types.is_empty() {
        lines.push("(belum ada)".into());
    } else {
        let mut pairs: Vec<(&String, &u32)> = st.item_types.iter().collect();
        pairs.sort_by(|a, b| b.1.cmp(a.1));
        for (k, v) in pairs {
            lines.push(format!("{k}: {v}"));
        }
    }
    lines.push(format!("[pembaruan total/like tiap {} detik]", REFRESH_EVERY.as_secs()));
    if st.refresh_log.is_empty() {
        lines.push("(belum ada)".into());
    } else {
        for r in &st.refresh_log {
            lines.push(r.clone());
        }
    }
    env.diag.set(source, lines.join("\n"));
}

enum PollEnd {
    Ended,
    Error,
}

pub async fn run(env: Env, source: String, input: String) {
    let platform = Platform::Youtube;
    let Some(target) = parse_target(&input) else {
        env.status(&source, platform, ConnState::Error, Some("Masukkan link live, video ID, atau @handle YouTube."), None, None);
        return;
    };

    let mut st = YtState::new();
    let mut attempts: u32 = 0;
    let mut ever = false;

    'connect: loop {
        set_connecting(&env, &source, ever, attempts, &st);

        // 1. Resolve the video id.
        let video_id = match &target {
            Target::Video(id) => id.clone(),
            Target::Channel(path) => match find_live_video(&env, path).await {
                Ok(Some(id)) => id,
                Ok(None) => {
                    env.status(&source, platform, ConnState::Offline, Some("Channel atau video ini sedang tidak live."), None, None);
                    write_report(&env, &source, &st, "offline", "Channel sedang tidak live.");
                    return;
                }
                Err((state, msg)) => {
                    if ever && state == ConnState::Error {
                        if !reconnect(&env, &source, &st, &mut attempts, &msg).await {
                            return;
                        }
                        continue 'connect;
                    }
                    env.status(&source, platform, state, Some(&msg), None, None);
                    write_report(&env, &source, &st, "error", &msg);
                    return;
                }
            },
        };

        if !env.active.claim(&format!("youtube:{video_id}"), &source) {
            env.status(
                &source,
                platform,
                ConnState::Error,
                Some("Live ini sudah tersambung di baris lain. Untuk live kedua di channel yang sama, tempel link videonya."),
                None,
                None,
            );
            return;
        }
        st.video_id = video_id.clone();

        // 2. Watch page: live check, metadata and the first chat continuation.
        let html = match fetch_watch_html(&env, &video_id).await {
            Ok(h) => h,
            Err((_, msg)) => {
                if ever {
                    if !reconnect(&env, &source, &st, &mut attempts, &msg).await {
                        return;
                    }
                    continue 'connect;
                }
                env.status(&source, platform, ConnState::Error, Some(&msg), Some(&st.label), Some(&st.title));
                write_report(&env, &source, &st, "error", &msg);
                return;
            }
        };
        let info = parse_watch(&html);
        if info.is_live == Some(false) {
            env.status(&source, platform, ConnState::Offline, Some("Channel atau video ini sedang tidak live."), Some(&st.label), Some(&st.title));
            write_report(&env, &source, &st, "offline", "Video bukan live.");
            return;
        }
        let Some(mut continuation) = info.chat_continuation.clone() else {
            env.status(
                &source,
                platform,
                ConnState::Error,
                Some("Live chat dimatikan atau tidak tersedia untuk live ini."),
                Some(&st.label),
                Some(&st.title),
            );
            write_report(&env, &source, &st, "error", "Live chat tidak tersedia.");
            return;
        };

        st.apply_watch(&info);
        attempts = 0;
        ever = true;
        env.status(&source, platform, ConnState::Connected, None, Some(&st.label), Some(&st.title));
        flush_state(&env, &source, &mut st);
        write_report(&env, &source, &st, "connected", "");

        // 3. Chat polling loop.
        let mut last_refresh = Instant::now();
        let mut last_refresh_result = String::new();
        let end: PollEnd = loop {
            if last_refresh.elapsed() >= REFRESH_EVERY {
                last_refresh = Instant::now();
                let stamp = time_stamp();
                match fetch_watch_html(&env, &video_id).await {
                    Ok(h) => {
                        let wi = parse_watch(&h);
                        let before_total = st.yt_total;
                        let before_likes = st.stats.likes;
                        st.apply_watch(&wi);
                        let d_total = match (st.yt_total, before_total) {
                            (Some(a), Some(b)) => format!(" ({}{})", if a >= b { "+" } else { "" }, a - b),
                            _ => String::new(),
                        };
                        let d_likes = if st.stats.likes != before_likes {
                            format!(" ({}{})", if st.stats.likes >= before_likes { "+" } else { "" }, st.stats.likes - before_likes)
                        } else {
                            String::new()
                        };
                        last_refresh_result = format!(
                            "{stamp} total={}{} like={}{} penonton={}",
                            st.yt_total.map(|v| v.to_string()).unwrap_or_else(|| "-".into()),
                            d_total,
                            st.stats.likes,
                            d_likes,
                            wi.viewers.map(|v| v.to_string()).unwrap_or_else(|| "-".into())
                        );
                    }
                    Err((_, msg)) => {
                        last_refresh_result = format!("{stamp} gagal: {}", msg.chars().take(80).collect::<String>());
                    }
                }
                st.refresh_log.push_back(last_refresh_result.clone());
                while st.refresh_log.len() > 8 {
                    st.refresh_log.pop_front();
                }
                write_report(&env, &source, &st, "connected", "");
            }

            let resp = match fetch_chat(&env, &video_id, &continuation).await {
                Ok(v) => v,
                Err(()) => break PollEnd::Error,
            };
            let Some(lc) = resp.pointer("/continuationContents/liveChatContinuation") else {
                // No liveChatContinuation: chat has ended (stream ended or chat disabled mid-way).
                break PollEnd::Ended;
            };
            if let Some(actions) = lc.get("actions").and_then(Value::as_array) {
                for action in actions {
                    st.handle_action(action, &source);
                }
            }
            let Some((tok, wait_ms)) = next_continuation(lc) else {
                break PollEnd::Ended;
            };
            continuation = tok;
            flush_state(&env, &source, &mut st);
            if wait_ms > 0 {
                tokio::time::sleep(Duration::from_millis(wait_ms)).await;
            }
        };

        flush_state(&env, &source, &mut st);
        match end {
            PollEnd::Ended => {
                env.status(&source, platform, ConnState::Ended, Some("Live telah berakhir."), Some(&st.label), Some(&st.title));
                write_report(&env, &source, &st, "ended", "Live chat berakhir.");
                return;
            }
            PollEnd::Error => {
                let msg = "Koneksi chat YouTube terputus.";
                if !reconnect(&env, &source, &st, &mut attempts, msg).await {
                    return;
                }
                continue 'connect;
            }
        }
    }
}

async fn reconnect(env: &Env, _source: &str, st: &YtState, attempts: &mut u32, reason: &str) -> bool {
    *attempts += 1;
    if *attempts > MAX_ATTEMPTS {
        env.status(_source, Platform::Youtube, ConnState::Error, Some("Koneksi terputus. Klik Hubungkan untuk mencoba lagi."), Some(&st.label), Some(&st.title));
        write_report(env, _source, st, "error", reason);
        return false;
    }
    let delay = super::backoff_ms(*attempts, 3000, 60_000);
    env.status(
        _source,
        Platform::Youtube,
        ConnState::Reconnecting,
        Some(&format!("Terputus. Mencoba lagi dalam {} detik.", delay / 1000)),
        Some(&st.label),
        Some(&st.title),
    );
    write_report(env, _source, st, "reconnecting", reason);
    tokio::time::sleep(Duration::from_millis(delay)).await;
    true
}

fn flush_state(env: &Env, source: &str, st: &mut YtState) {
    let mut stats = if st.stats_dirty {
        st.stats_dirty = false;
        Some(st.stats.clone())
    } else {
        None
    };
    env.flush(source, Platform::Youtube, &mut st.chats, &mut Vec::new(), &mut Vec::new(), &mut stats);
}

fn time_stamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let day = secs % 86_400;
    format!("{:02}:{:02}:{:02}", day / 3600, (day % 3600) / 60, day % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_are_recognised() {
        assert_eq!(parse_target("https://www.youtube.com/watch?v=jfKfPfyJRdk"), Some(Target::Video("jfKfPfyJRdk".into())));
        assert_eq!(parse_target("https://youtu.be/jfKfPfyJRdk?t=3"), Some(Target::Video("jfKfPfyJRdk".into())));
        assert_eq!(parse_target("https://www.youtube.com/live/jfKfPfyJRdk"), Some(Target::Video("jfKfPfyJRdk".into())));
        assert_eq!(parse_target("jfKfPfyJRdk"), Some(Target::Video("jfKfPfyJRdk".into())));
        assert_eq!(parse_target("https://www.youtube.com/@LofiGirl/live"), Some(Target::Channel("@LofiGirl".into())));
        assert_eq!(parse_target("@Some_Handle"), Some(Target::Channel("@Some_Handle".into())));
        assert_eq!(parse_target("SomeHandle"), Some(Target::Channel("@SomeHandle".into())));
        assert_eq!(parse_target("UC1234567890abcdefghijkl"), Some(Target::Channel("channel/UC1234567890abcdefghijkl".into())));
        assert_eq!(parse_target("not a link at all"), None);
        assert_eq!(parse_target(""), None);
    }

    #[test]
    fn counts_are_parsed() {
        assert_eq!(parse_count_str("1.234"), Some(1234));
        assert_eq!(parse_count_str("1,2K"), Some(1200));
        assert_eq!(parse_count_str("1,2 rb"), Some(1200));
        assert_eq!(parse_count_str("3.4M"), Some(3_400_000));
        assert_eq!(parse_count_str("2.942 watching now"), Some(2942));
        assert_eq!(parse_count_str("1.234.567"), Some(1_234_567));
        assert_eq!(parse_count_str("tidak ada"), None);
        assert_eq!(parse_count(&json!("651847126")), Some(651_847_126));
        assert_eq!(parse_count(&json!(15)), Some(15));
    }

    #[test]
    fn embedded_json_is_extracted() {
        let html = r#"<html><script>var ytInitialData = {"a":{"b":"}"},"c":[1,2]}; var x = 1;</script>"#;
        let v = extract_embedded_json(html, "ytInitialData").unwrap();
        assert_eq!(v["a"]["b"], "}");
        assert_eq!(v["c"][1], 2);
        assert!(extract_embedded_json("<html></html>", "ytInitialData").is_none());
    }

    #[test]
    fn watch_page_parsing() {
        let html = r#"
        <link rel="canonical" href="https://www.youtube.com/watch?v=jfKfPfyJRdk">
        <script>var ytInitialPlayerResponse = {"videoDetails":{"title":"Judul","author":"Channel","viewCount":"367682","isLiveContent":true},"microformat":{"playerMicroformatRenderer":{"liveBroadcastDetails":{"isLiveNow":true}}}};</script>
        <script>var ytInitialData = {"contents":{"twoColumnWatchNextResults":{"results":{"results":{"contents":[{"videoPrimaryInfoRenderer":{"title":{"runs":[{"text":"Judul"}]},"viewCount":{"videoViewCountRenderer":{"originalViewCount":"2942","viewCount":{"simpleText":"2,942 watching now"}}},"videoActions":{"menuRenderer":{"topLevelButtons":[{"segmentedLikeDislikeButtonViewModel":{"likeButtonViewModel":{"likeButtonViewModel":{"toggleButtonViewModel":{"toggleButtonViewModel":{"defaultButtonViewModel":{"buttonViewModel":{"title":"999"}}}}}}}}]}}}}]}},"conversationBar":{"liveChatRenderer":{"continuations":[{"reloadContinuationData":{"continuation":"TOKEN123"}}]}}}}};</script>
        "#;
        let w = parse_watch(html);
        assert_eq!(w.title, "Judul");
        assert_eq!(w.author, "Channel");
        assert_eq!(w.total_views, Some(367_682));
        assert_eq!(w.viewers, Some(2942));
        assert_eq!(w.likes, Some(999));
        assert_eq!(w.is_live, Some(true));
        assert_eq!(w.chat_continuation.as_deref(), Some("TOKEN123"));
        assert_eq!(canonical_video_id(html).as_deref(), Some("jfKfPfyJRdk"));
        assert!(is_live_html(html));
    }

    #[test]
    fn messages_with_emoji_are_read() {
        let msg = json!({"runs":[
            {"text":"Halo "},
            {"emoji":{"emojiId":"😀","shortcuts":["😀"],"isCustomEmoji":false}},
            {"text":" "},
            {"emoji":{"emojiId":"UCxxx/abc","shortcuts":[":party:"],"isCustomEmoji":true,"image":{"thumbnails":[{"url":"//cdn/x.png","width":48}]}}}
        ]});
        let (text, parts) = read_message(&msg);
        assert_eq!(text, "Halo 😀 :party:");
        let p = parts.unwrap();
        assert_eq!(p.len(), 2);
        assert!(matches!(&p[0], ChatPart::Text { v } if v == "Halo 😀 "));
        assert!(matches!(&p[1], ChatPart::Emoji { url, alt } if url == "https://cdn/x.png" && alt == ":party:"));
    }

    #[test]
    fn continuations_prefer_invalidation() {
        let lc = json!({"continuations":[
            {"timedContinuationData":{"continuation":"T","timeoutMs":12000}},
            {"invalidationContinuationData":{"continuation":"I","timeoutMs":10000}}
        ]});
        assert_eq!(next_continuation(&lc), Some(("I".into(), 0)));
        let lc2 = json!({"continuations":[{"timedContinuationData":{"continuation":"T","timeoutMs":12000}}]});
        assert_eq!(next_continuation(&lc2), Some(("T".into(), 10_000)));
        assert!(next_continuation(&json!({"continuations":[]})).is_none());
    }

    #[test]
    fn chat_response_items_are_mapped() {
        let mut st = YtState::new();
        let resp = json!({"continuationContents":{"liveChatContinuation":{"actions":[
            {"addChatItemAction":{"item":{"liveChatTextMessageRenderer":{
                "id":"c1","message":{"runs":[{"text":"hai"}]},
                "authorName":{"simpleText":"Budi"},"authorChannelId":{"value":"UCbudi"},
                "authorPhoto":{"thumbnails":[{"url":"https://yt/avatar.jpg"}]}
            }}}},
            {"addChatItemAction":{"item":{"liveChatPaidMessageRenderer":{
                "id":"c2","message":{"runs":[{"text":"Mantap"}]},"purchaseAmount":"Rp 10.000",
                "authorName":{"simpleText":"Sari"},"authorChannelId":{"value":"UCsari"}
            }}}},
            {"addChatItemAction":{"item":{"liveChatMembershipItemRenderer":{
                "id":"c3","headerSubtext":{"runs":[{"text":"Member baru"}]},
                "authorName":{"simpleText":"Andi"},"authorChannelId":{"value":"UCandi"}
            }}}},
            {"addChatItemAction":{"item":{"liveChatViewerEngagementMessageRenderer":{"id":"x"}}}},
            {"markChatItemsByAuthorAsDeletedAction":{"deletedStateMessage":{"runs":[{"text":"x"}]}}}
        ],"continuations":[{"invalidationContinuationData":{"continuation":"NEXT"}}]}}});
        let lc = &resp["continuationContents"]["liveChatContinuation"];
        for a in lc["actions"].as_array().unwrap() {
            st.handle_action(a, "youtube");
        }
        assert_eq!(st.chats.len(), 3);
        assert_eq!(st.chats[0].nick, "Budi");
        assert_eq!(st.chats[0].user, "UCbudi");
        assert_eq!(st.chats[0].text, "hai");
        assert_eq!(st.chats[0].avatar.as_deref(), Some("https://yt/avatar.jpg"));
        assert!(st.chats[0].paid.is_none());
        assert_eq!(st.chats[1].paid.as_ref().unwrap().kind, PaidKind::Superchat);
        assert_eq!(st.chats[1].paid.as_ref().unwrap().amount.as_deref(), Some("Rp 10.000"));
        assert_eq!(st.chats[2].paid.as_ref().unwrap().kind, PaidKind::Member);
        assert_eq!(st.chats[2].text, "Member baru");
        assert_eq!(next_continuation(lc), Some(("NEXT".into(), 0)));

        // Same item id again (YouTube replays history on reconnect) must be skipped.
        let before = st.chats.len();
        st.handle_action(&lc["actions"][0], "youtube");
        assert_eq!(st.chats.len(), before);
    }

    #[test]
    fn totals_never_drop_below_floor() {
        let mut st = YtState::new();
        st.yt_total = Some(100);
        st.set_viewers(150);
        assert_eq!(st.stats.total_viewers, 150);
        st.yt_total = Some(500);
        st.recompute_total();
        assert_eq!(st.stats.total_viewers, 500);
    }
}
