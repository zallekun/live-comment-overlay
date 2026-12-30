//! TikTok Live chat through `piratetok-live-rs` (pure Rust, no Node), mapped to the same events and
//! behaviour as upstream `tiktok.ts`.
//!
//! The library fetches the room id + `ttwid` and keeps a websocket alive internally. We run it with
//! `max_retries(0)` and do our own reconnect loop so every status (connected / reconnecting / waiting for host /
//! ended) is published exactly like the original desktop app.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;

use piratetok_live_rs::errors::TikTokLiveError;
use piratetok_live_rs::http::api::{fetch_room_info, FetchParams};
use piratetok_live_rs::structs::events::TikTokLiveEvent;
use piratetok_live_rs::structs::proto::gift_types::GiftDetails;
use piratetok_live_rs::structs::proto::messages::{
    WebcastChatMessage, WebcastGiftMessage, WebcastLikeMessage, WebcastMemberMessage, WebcastRoomUserSeqMessage, WebcastSocialMessage,
};
use piratetok_live_rs::structs::proto::types::{CommonMessageData, EmoteData, FansClubData, FansClubMember, Image, PayGrade, UserHonor};
use piratetok_live_rs::structs::proto::user::UserIdentity;
use piratetok_live_rs::TikTokLive;

use super::emoji::convert_tiktok_emoji;
use super::{backoff_ms, Env};
use crate::model::*;

const MAX_PENDING_CHATS: usize = 500;
const MAX_PENDING_EVENTS: usize = 20;
const SEEN_CAP: usize = 100_000;
const MSG_ID_CAP: usize = 5000;
const FIRST_TRIES: u32 = 3;
const MAX_ATTEMPTS: u32 = 40;
const MAX_RETRY_DELAY_MS: u64 = 60_000;
const MAX_OFFLINE_HITS: u32 = 8;
const OFFLINE_RETRY_MS: u64 = 15_000;
const GIFT_CACHE_CAP: usize = 2000;
/// Room info refresh period for viewer/like counts (TikTok often skips `RoomUserSeq` events).
const VIEWER_POLL_SECS: u64 = 15;
/// ControlAction.STREAM_SUSPENDED: the stream stopped temporarily, it is not over.
const STREAM_SUSPENDED: i32 = 4;
/// ControlAction.STREAM_ENDED.
const STREAM_ENDED: i32 = 3;

/// Upstream `normalizeUsername`: accept a plain username, `@name`, or any `tiktok.com/@name/...` link.
pub fn normalize_username(input: &str) -> Option<String> {
    let mut u = input.trim();
    let lower = u.to_ascii_lowercase();
    if let Some(pos) = lower.find("tiktok.com/@") {
        let rest = &u[pos + "tiktok.com/@".len()..];
        u = rest.split(|c: char| c == '/' || c == '?' || c == '#' || c.is_whitespace()).next().unwrap_or("");
    }
    let u = u.trim_start_matches('@').trim();
    let u = u.split(|c: char| c == '?' || c == '#' || c == '/').next().unwrap_or("");
    let len = u.chars().count();
    if (2..=24).contains(&len) && u.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.') {
        Some(u.to_string())
    } else {
        None
    }
}

/// First usable https image URL (HEIC is skipped: Chromium-based viewers cannot draw it).
fn image_url(img: &Image) -> Option<String> {
    for raw in &img.url_list {
        let s = raw.trim();
        if s.is_empty() || s.to_ascii_lowercase().contains(".heic") {
            continue;
        }
        if s.len() >= 8 && s[..8].eq_ignore_ascii_case("https://") {
            return Some(s.to_string());
        }
        if s.len() >= 7 && s[..7].eq_ignore_ascii_case("http://") {
            return Some(format!("https://{}", &s[7..]));
        }
    }
    None
}

fn avatar_of(u: &UserIdentity) -> Option<String> {
    [u.avatar_thumb.as_ref(), u.avatar_medium.as_ref(), u.avatar_large.as_ref()]
        .into_iter()
        .flatten()
        .find_map(image_url)
}

fn valid_level(v: i64) -> Option<u32> {
    if (1..=200).contains(&v) { Some(v as u32) } else { None }
}

/// Gifter level: `user.pay_grade.level`, falling back to `user_honor.level`.
fn gift_level_of(u: Option<&UserIdentity>) -> Option<u32> {
    let u = u?;
    u.pay_grade.as_ref().and_then(|p: &PayGrade| valid_level(p.level)).or_else(|| u.user_honor.as_ref().and_then(|h: &UserHonor| valid_level(h.level as i64)))
}

/// Team (fans club) level: `fans_club.data.level`, falling back to `fans_club_info.fans_level`.
fn team_level_of(u: Option<&UserIdentity>) -> Option<u32> {
    let u = u?;
    u.fans_club
        .as_ref()
        .and_then(|fc: &FansClubMember| fc.data.as_ref())
        .and_then(|d: &FansClubData| valid_level(d.level as i64))
        .or_else(|| u.fans_club_info.as_ref().and_then(|f| valid_level(f.fans_level)))
}

#[derive(Default, Clone)]
struct UserInfo {
    /// Dedupe key (numeric user id when present).
    key: String,
    /// Displayed identifier stored in `ChatItem.user` (the @username).
    user: String,
    nick: String,
    avatar: Option<String>,
}

fn user_info(u: Option<&UserIdentity>) -> UserInfo {
    let Some(u) = u else {
        return UserInfo::default();
    };
    let unique = u.unique_id.trim();
    let user = if !unique.is_empty() {
        unique.to_string()
    } else if u.user_id != 0 {
        u.user_id.to_string()
    } else {
        String::new()
    };
    let key = if u.user_id != 0 { u.user_id.to_string() } else { user.clone() };
    let nick = if u.nickname.trim().is_empty() { user.clone() } else { u.nickname.trim().to_string() };
    UserInfo {
        key,
        user,
        nick,
        avatar: avatar_of(u),
    }
}

fn conv_into(s: &str, codes: &mut u32, converted: &mut u32, unknown: &mut Vec<String>) -> String {
    let r = convert_tiktok_emoji(s);
    *codes += r.codes;
    *converted += r.converted;
    unknown.extend(r.unknown);
    r.text
}

#[derive(Debug, Default, PartialEq, Eq)]
struct BuiltChat {
    text: String,
    parts: Option<Vec<ChatPart>>,
    codes: u32,
    converted: u32,
    unknown: Vec<String>,
}

/// `place_in_comment` counts UTF-16 code units like JavaScript's `String.prototype.slice`.
/// Returns the byte offset; an index that splits a surrogate pair snaps to the start of the character.
fn utf16_to_byte(s: &str, idx: usize) -> usize {
    let mut units = 0usize;
    for (bi, ch) in s.char_indices() {
        if units >= idx {
            return bi;
        }
        units += ch.len_utf16();
        if units > idx {
            return bi;
        }
    }
    s.len()
}

/// Compose a TikTok comment: built-in `[xxx]` emoji codes become Unicode emoji, and picture emotes from `emotes`
/// are inserted as image parts at their `place_in_comment` position.
fn build_chat(raw: &str, emotes: &[EmoteData]) -> BuiltChat {
    let units = raw.encode_utf16().count();
    let mut items: Vec<(usize, String, String)> = Vec::new();
    for e in emotes {
        let Some(details) = e.emote.as_ref() else { continue };
        let Some(url) = details.image.as_ref().and_then(image_url) else { continue };
        let at = (e.place_in_comment.max(0) as usize).min(units);
        items.push((at, url, details.emote_id.clone()));
    }
    items.sort_by_key(|(at, _, _)| *at);

    let mut out = BuiltChat::default();
    if items.is_empty() {
        out.text = conv_into(raw, &mut out.codes, &mut out.converted, &mut out.unknown);
        return out;
    }

    fn add_text(s: &str, out: &mut BuiltChat, parts: &mut Vec<ChatPart>) {
        if s.is_empty() {
            return;
        }
        let c = conv_into(s, &mut out.codes, &mut out.converted, &mut out.unknown);
        out.text.push_str(&c);
        if let Some(ChatPart::Text { v }) = parts.last_mut() {
            v.push_str(&c);
        } else {
            parts.push(ChatPart::Text { v: c });
        }
    }

    let mut parts: Vec<ChatPart> = Vec::new();
    let mut pos = 0usize;
    for (at, url, alt) in items {
        let at = utf16_to_byte(raw, at).max(pos);
        add_text(&raw[pos..at], &mut out, &mut parts);
        pos = at;
        parts.push(ChatPart::Emoji { url, alt });
    }
    add_text(&raw[pos..], &mut out, &mut parts);
    out.text = out.text.trim().to_string();
    out.parts = Some(parts);
    out
}

struct State {
    chats: Vec<ChatItem>,
    gifts: Vec<GiftItem>,
    events: Vec<EventItem>,
    stats: Stats,
    stats_dirty: bool,
    seq: u64,
    msg_ids: VecDeque<i64>,
    msg_set: HashSet<i64>,
    joined: HashSet<String>,
    seen: HashSet<String>,
    gift_map: HashMap<i64, (String, i64, Option<String>)>,
    // diagnostics
    room_id: String,
    chat_received: u64,
    chat_shown: u64,
    chat_dup: u64,
    chat_empty: u64,
    emoji_codes: u64,
    emoji_converted: u64,
    emoji_unknown: HashMap<String, u64>,
    last_error: String,
}

impl State {
    fn new() -> Self {
        Self {
            chats: Vec::new(),
            gifts: Vec::new(),
            events: Vec::new(),
            stats: Stats::default(),
            stats_dirty: false,
            seq: 0,
            msg_ids: VecDeque::new(),
            msg_set: HashSet::new(),
            joined: HashSet::new(),
            seen: HashSet::new(),
            gift_map: HashMap::new(),
            room_id: String::new(),
            chat_received: 0,
            chat_shown: 0,
            chat_dup: 0,
            chat_empty: 0,
            emoji_codes: 0,
            emoji_converted: 0,
            emoji_unknown: HashMap::new(),
            last_error: String::new(),
        }
    }

    fn is_dup(&mut self, msg_id: i64) -> bool {
        if msg_id == 0 {
            return false;
        }
        if self.msg_set.contains(&msg_id) {
            return true;
        }
        self.msg_set.insert(msg_id);
        self.msg_ids.push_back(msg_id);
        while self.msg_ids.len() > MSG_ID_CAP {
            if let Some(old) = self.msg_ids.pop_front() {
                self.msg_set.remove(&old);
            }
        }
        false
    }

    fn mark_seen(&mut self, key: &str) {
        if key.is_empty() || self.seen.len() >= SEEN_CAP || self.seen.contains(key) {
            return;
        }
        self.seen.insert(key.to_string());
        if self.seen.len() as i64 > self.stats.total_viewers {
            self.stats.total_viewers = self.seen.len() as i64;
            self.stats_dirty = true;
        }
    }

    fn set_viewers(&mut self, v: i64) {
        if v <= 0 {
            return;
        }
        self.stats.viewers = v;
        if v > self.stats.total_viewers {
            self.stats.total_viewers = v;
        }
        self.stats_dirty = true;
    }

    /// Apply a snapshot from `room/info` (fallback when live events do not carry counts).
    fn apply_room_info(&mut self, viewers: i64, total: i64, likes: i64) {
        let mut changed = false;
        if viewers > 0 && viewers != self.stats.viewers {
            self.stats.viewers = viewers;
            changed = true;
        }
        if viewers > self.stats.total_viewers {
            self.stats.total_viewers = viewers;
            changed = true;
        }
        if total > self.stats.total_viewers {
            self.stats.total_viewers = total;
            changed = true;
        }
        if likes > self.stats.likes {
            self.stats.likes = likes;
            changed = true;
        }
        if changed {
            self.stats_dirty = true;
        }
    }

    fn push_chat(&mut self, u: Option<&UserIdentity>, raw: &str, emotes: &[EmoteData]) {
        self.chat_received += 1;
        let built = build_chat(raw, emotes);
        let mut text = built.text;
        let parts = built.parts;
        if text.is_empty() && parts.is_none() {
            // An emote without a readable image is still shown instead of dropped.
            if emotes.is_empty() {
                self.chat_empty += 1;
                return;
            }
            text = "[emote]".to_string();
        }
        self.emoji_codes += built.codes as u64;
        self.emoji_converted += built.converted as u64;
        for name in built.unknown {
            if self.emoji_unknown.contains_key(&name) || self.emoji_unknown.len() < 40 {
                *self.emoji_unknown.entry(name).or_insert(0) += 1;
            }
        }
        let info = user_info(u);
        self.mark_seen(&info.key);
        let level = gift_level_of(u);
        let team = team_level_of(u);
        let nick = if !info.nick.is_empty() {
            info.nick
        } else if !info.user.is_empty() {
            info.user.clone()
        } else {
            "Penonton".to_string()
        };
        self.seq += 1;
        self.chats.push(ChatItem {
            user: info.user,
            nick,
            text,
            avatar: info.avatar,
            level,
            team,
            parts,
            ..ChatItem::new(self.seq, Platform::Tiktok)
        });
        if self.chats.len() > MAX_PENDING_CHATS {
            self.chats.remove(0);
        }
        self.chat_shown += 1;
    }

    fn push_gift(&mut self, m: &WebcastGiftMessage) {
        let g: Option<&GiftDetails> = m.gift_details.as_ref();
        let gift_id = g.map(|g| g.id).filter(|id| *id != 0).unwrap_or(m.gift_id as i64);
        let cached = self.gift_map.get(&gift_id).cloned();
        let detail_name = g.map(|g| g.gift_name.trim()).filter(|s| !s.is_empty()).map(str::to_string);
        let name = detail_name
            .clone()
            .or_else(|| cached.as_ref().map(|c| c.0.clone()))
            .unwrap_or_else(|| if gift_id != 0 { format!("Gift #{gift_id}") } else { "Gift".to_string() });
        let per = g
            .map(|g| g.diamond_count as i64)
            .filter(|d| *d > 0)
            .or_else(|| cached.as_ref().map(|c| c.1))
            .unwrap_or(0);
        let image = g
            .and_then(|g| {
                g.gift_image
                    .as_ref()
                    .and_then(image_url)
                    .or_else(|| g.icon.as_ref().and_then(image_url))
                    .or_else(|| g.preview_image.as_ref().and_then(image_url))
            })
            .or_else(|| cached.as_ref().and_then(|c| c.2.clone()));
        if detail_name.is_some() && gift_id != 0 && self.gift_map.len() < GIFT_CACHE_CAP {
            self.gift_map.insert(gift_id, (name.clone(), per, image.clone()));
        }
        let info = user_info(m.user.as_ref());
        self.mark_seen(&info.key);
        let count = m.repeat_count.max(1) as i64;
        let nick = if !info.nick.is_empty() { info.nick } else { info.user.clone() };
        self.seq += 1;
        self.gifts.push(GiftItem {
            id: self.seq,
            user: info.user,
            nick,
            gift: name,
            count,
            diamonds: per * count,
            avatar: info.avatar,
            image,
        });
        if self.gifts.len() > 30 {
            self.gifts.remove(0);
        }
    }

    fn push_event(&mut self, kind: EventKind, info: &UserInfo) {
        let mut nick = if !info.nick.is_empty() { info.nick.clone() } else { info.user.clone() };
        if nick.is_empty() {
            // Follow/share without a name are still shown; joins without a name are skipped.
            if kind == EventKind::Join {
                return;
            }
            nick = "Seseorang".to_string();
        }
        self.seq += 1;
        self.events.push(EventItem {
            id: self.seq,
            kind,
            user: info.user.clone(),
            nick,
            avatar: info.avatar.clone(),
        });
        if self.events.len() > MAX_PENDING_EVENTS {
            self.events.remove(0);
        }
    }

    fn on_like(&mut self, m: &WebcastLikeMessage) {
        let total = m.total_like_count;
        let inc = m.like_count as i64;
        if total > 0 {
            self.stats.likes = self.stats.likes.max(total);
        } else if inc > 0 {
            self.stats.likes += inc;
        }
        self.mark_seen(&user_info(m.user.as_ref()).key);
        self.stats_dirty = true;
    }

    fn on_room_user_seq(&mut self, m: &WebcastRoomUserSeqMessage) {
        let v = m.viewer_count;
        let tu = m.total_user;
        if v <= 0 && tu <= 0 {
            return;
        }
        if v > 0 {
            self.set_viewers(v);
        }
        if tu > 0 && tu > self.stats.total_viewers {
            self.stats.total_viewers = tu;
            self.stats_dirty = true;
        }
    }

    fn on_member(&mut self, m: &WebcastMemberMessage) {
        let info = user_info(m.user.as_ref());
        self.mark_seen(&info.key);
        // Join notice: once per user; ignore "leave" messages.
        let left = m.action == 2;
        let jkey = if !info.key.is_empty() {
            info.key.clone()
        } else if !info.nick.is_empty() {
            format!("n:{}", info.nick)
        } else {
            String::new()
        };
        if !left && !jkey.is_empty() && !self.joined.contains(&jkey) && self.joined.len() < SEEN_CAP {
            self.joined.insert(jkey);
            self.push_event(EventKind::Join, &info);
        }
        if m.member_count > 0 {
            self.set_viewers(m.member_count as i64);
        }
    }

    fn on_social(&mut self, m: &WebcastSocialMessage) {
        let kind = match m.action {
            1 => EventKind::Follow,
            3 => EventKind::Share,
            _ => return,
        };
        let info = user_info(m.user.as_ref());
        self.mark_seen(&info.key);
        self.push_event(kind, &info);
    }

    fn flush(&mut self, env: &Env, source: &str) {
        let mut stats = if self.stats_dirty {
            self.stats_dirty = false;
            Some(self.stats.clone())
        } else {
            None
        };
        env.flush(source, Platform::Tiktok, &mut self.chats, &mut self.gifts, &mut self.events, &mut stats);
    }

    fn note(&self) -> String {
        let mut unknown: Vec<(&String, &u64)> = self.emoji_unknown.iter().collect();
        unknown.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
        let unknown_text = if unknown.is_empty() {
            "-".to_string()
        } else {
            unknown.iter().take(12).map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(", ")
        };
        format!(
            "room: {room}\nchat: diterima {recv}, tampil {shown}, ganda {dup}, kosong {empty}\nemoji: kode {codes}, dikonversi {conv}, belum dikenal: {unknown}\npenonton {v}, total {t}, like {l}\nKesalahan terakhir: {err}",
            room = if self.room_id.is_empty() { "-" } else { &self.room_id },
            recv = self.chat_received,
            shown = self.chat_shown,
            dup = self.chat_dup,
            empty = self.chat_empty,
            codes = self.emoji_codes,
            conv = self.emoji_converted,
            unknown = unknown_text,
            v = self.stats.viewers,
            t = self.stats.total_viewers,
            l = self.stats.likes,
            err = if self.last_error.is_empty() { "-" } else { &self.last_error },
        )
    }
}

fn report(env: &Env, source: &str, username: &str, st: &State, status: &str) {
    env.diag.set(source, format!("TikTok @{username} | status: {status}\n{}", st.note()));
}

/// Map a connect error to a friendly Indonesian message, mirroring `friendlyError` upstream.
pub fn friendly_error(e: &TikTokLiveError) -> (ConnState, String, bool) {
    match e {
        TikTokLiveError::UserNotFound(_) | TikTokLiveError::ProfileNotFound(_) => {
            (ConnState::Error, "Username tidak ditemukan. Periksa penulisannya.".into(), false)
        }
        TikTokLiveError::HostNotOnline(_) => (ConnState::Offline, "Akun ini sedang tidak live.".into(), false),
        TikTokLiveError::TikTokBlocked(m) if m.contains("429") => (
            ConnState::Error,
            "Terlalu banyak permintaan. Tunggu beberapa menit lalu coba lagi, atau isi API key di Pengaturan.".into(),
            false,
        ),
        TikTokLiveError::TikTokBlocked(_) | TikTokLiveError::ApiError(_) | TikTokLiveError::RoomIdMissing | TikTokLiveError::DeviceBlocked | TikTokLiveError::InvalidResponse(_) => (
            ConnState::Error,
            "TikTok belum memberikan data live akun ini. Periksa username dan pastikan akunnya sedang live, lalu coba lagi sebentar lagi.".into(),
            true,
        ),
        TikTokLiveError::AgeRestricted(_) | TikTokLiveError::ProfilePrivate(_) => {
            (ConnState::Error, "Live ini dibatasi sehingga chat tidak bisa dibaca.".into(), false)
        }
        TikTokLiveError::Http(_) | TikTokLiveError::WebSocket(_) | TikTokLiveError::Io(_) | TikTokLiveError::ConnectionClosed | TikTokLiveError::Proxy(_) => {
            (ConnState::Error, "Tidak ada koneksi internet atau TikTok tidak bisa dijangkau.".into(), true)
        }
        other => {
            let detail: String = other.to_string().chars().take(120).collect();
            (ConnState::Error, format!("Gagal terhubung: {detail}"), true)
        }
    }
}

fn common_id(common: &Option<CommonMessageData>) -> i64 {
    common.as_ref().map(|c| c.msg_id).unwrap_or(0)
}

enum LoopEnd {
    Ended,
    Suspended,
    Drop(String),
}

struct ViewerUpdate {
    viewers: i64,
    total: i64,
    likes: i64,
}

pub async fn run(env: Env, source: String, input: String) {
    let platform = Platform::Tiktok;
    if input.trim().is_empty() {
        env.status(&source, platform, ConnState::Error, Some("Masukkan username TikTok terlebih dahulu."), None, None);
        return;
    }
    let Some(username) = normalize_username(&input) else {
        env.status(&source, platform, ConnState::Error, Some("Username tidak ditemukan. Periksa penulisannya."), None, None);
        return;
    };
    if !env.active.claim(&format!("tiktok:{}", username.to_ascii_lowercase()), &source) {
        env.status(&source, platform, ConnState::Error, Some("Akun ini sudah tersambung di baris lain."), Some(&username), None);
        return;
    }

    let mut st = State::new();
    let mut ever = false;
    let mut first_tries: u32 = 0;
    let mut attempts: u32 = 0;
    let mut offline_hits: u32 = 0;

    'outer: loop {
        if ever {
            env.status(&source, platform, ConnState::Reconnecting, Some(&format!("Menyambung ulang (percobaan {attempts}).")), Some(&username), None);
            report(&env, &source, &username, &st, "reconnecting");
        } else if first_tries > 0 {
            env.status(&source, platform, ConnState::Connecting, Some(&format!("Mencoba lagi ({}/{}).", first_tries + 1, FIRST_TRIES)), Some(&username), None);
            report(&env, &source, &username, &st, "connecting");
        } else {
            env.status(&source, platform, ConnState::Connecting, None, Some(&username), None);
            report(&env, &source, &username, &st, "connecting");
        }

        let builder = TikTokLive::builder(&username).max_retries(0).timeout(Duration::from_secs(15));
        let connect = tokio::time::timeout(Duration::from_secs(45), builder.connect()).await;
        if let Ok(Ok(mut stream)) = connect {
            ever = true;
            offline_hits = 0;
            attempts = 0;
            first_tries = 0;
            env.status(&source, platform, ConnState::Connected, None, Some(&username), None);
            report(&env, &source, &username, &st, "connected");

            let mut flush_tick = tokio::time::interval(Duration::from_millis(250));
            flush_tick.tick().await;
            let (poll_tx, mut poll_rx) = tokio::sync::mpsc::channel::<ViewerUpdate>(8);
            let mut poller: Option<tokio::task::JoinHandle<()>> = None;
            let end: LoopEnd = loop {
                tokio::select! {
                    _ = flush_tick.tick() => st.flush(&env, &source),
                    Some(upd) = poll_rx.recv() => st.apply_room_info(upd.viewers, upd.total, upd.likes),
                    ev = stream.next_event() => {
                        match ev {
                            Ok(TikTokLiveEvent::Connected { room_id }) => {
                                st.room_id = room_id.clone();
                                // Seed + refresh viewer counts from room info: RoomUserSeq is not always sent.
                                if poller.is_none() && !room_id.is_empty() {
                                    let tx = poll_tx.clone();
                                    poller = Some(tokio::spawn(async move {
                                        loop {
                                            let params = FetchParams { timeout: Duration::from_secs(8), ..Default::default() };
                                            if let Ok(info) = fetch_room_info(&room_id, params).await {
                                                let upd = ViewerUpdate { viewers: info.viewers, total: info.total_viewers, likes: info.likes };
                                                if tx.try_send(upd).is_err() && tx.is_closed() {
                                                    break;
                                                }
                                            }
                                            tokio::time::sleep(Duration::from_secs(VIEWER_POLL_SECS)).await;
                                        }
                                    }));
                                }
                            }
                            Ok(TikTokLiveEvent::Chat(m)) => {
                                if st.is_dup(common_id(&m.common)) {
                                    st.chat_dup += 1;
                                } else {
                                    st.push_chat(m.user.as_ref(), &m.comment, &m.emotes);
                                }
                            }
                            Ok(TikTokLiveEvent::EmoteChat(m)) => {
                                if st.is_dup(common_id(&m.common)) {
                                    st.chat_dup += 1;
                                } else {
                                    st.push_chat(m.user.as_ref(), "", &m.emote_list);
                                }
                            }
                            Ok(TikTokLiveEvent::Gift(m)) => {
                                // Combo gifts (type 1) are shown only once their streak finishes.
                                if m.is_streak_over() && !st.is_dup(common_id(&m.common)) {
                                    st.push_gift(&m);
                                }
                            }
                            Ok(TikTokLiveEvent::Like(m)) => {
                                if !st.is_dup(common_id(&m.common)) {
                                    st.on_like(&m);
                                }
                            }
                            Ok(TikTokLiveEvent::RoomUserSeq(m)) => st.on_room_user_seq(&m),
                            Ok(TikTokLiveEvent::Member(m)) => {
                                if !st.is_dup(common_id(&m.common)) {
                                    st.on_member(&m);
                                }
                            }
                            Ok(TikTokLiveEvent::Social(m)) => {
                                if !st.is_dup(common_id(&m.common)) {
                                    st.on_social(&m);
                                }
                            }
                            Ok(TikTokLiveEvent::Control(m)) => {
                                // The library also emits `LiveEnded` for every control message; only these two end the session.
                                if m.action == STREAM_SUSPENDED {
                                    break LoopEnd::Suspended;
                                }
                                if m.action == STREAM_ENDED {
                                    break LoopEnd::Ended;
                                }
                            }
                            Ok(TikTokLiveEvent::Disconnected) => break LoopEnd::Drop("koneksi ditutup TikTok".into()),
                            // Convenience duplicates (Join/Follow/Share/LiveEnded), Reconnecting and niche events are ignored.
                            Ok(_) => {}
                            Err(e) => break LoopEnd::Drop(format!("koneksi ditutup: {e}")),
                        }
                    }
                }
            };
            if let Some(h) = poller.take() {
                h.abort();
            }
            st.flush(&env, &source);
            drop(stream);

            match end {
                LoopEnd::Ended => {
                    env.status(&source, platform, ConnState::Ended, Some("Live telah berakhir."), Some(&username), None);
                    report(&env, &source, &username, &st, "ended");
                    return;
                }
                LoopEnd::Suspended => {
                    offline_hits += 1;
                    if offline_hits > MAX_OFFLINE_HITS {
                        env.status(&source, platform, ConnState::Ended, Some("Live telah berakhir."), Some(&username), None);
                        report(&env, &source, &username, &st, "ended");
                        return;
                    }
                    st.last_error = "Live terhenti sementara".into();
                    env.status(
                        &source,
                        platform,
                        ConnState::Reconnecting,
                        Some("Live terhenti. Menunggu host kembali."),
                        Some(&username),
                        None,
                    );
                    report(&env, &source, &username, &st, "menunggu host");
                    tokio::time::sleep(Duration::from_millis(OFFLINE_RETRY_MS)).await;
                    continue 'outer;
                }
                LoopEnd::Drop(reason) => {
                    st.last_error = format!("Terputus: {reason}");
                    attempts += 1;
                    if attempts > MAX_ATTEMPTS {
                        env.status(
                            &source,
                            platform,
                            ConnState::Error,
                            Some("Koneksi terputus. Klik Hubungkan untuk mencoba lagi."),
                            Some(&username),
                            None,
                        );
                        report(&env, &source, &username, &st, "error");
                        return;
                    }
                    let delay = backoff_ms(attempts, 2000, MAX_RETRY_DELAY_MS);
                    env.status(
                        &source,
                        platform,
                        ConnState::Reconnecting,
                        Some(&format!("Terputus. Mencoba lagi dalam {} detik.", delay / 1000)),
                        Some(&username),
                        None,
                    );
                    report(&env, &source, &username, &st, "reconnecting");
                    tokio::time::sleep(Duration::from_millis(delay)).await;
                    continue 'outer;
                }
            }
        }

        // Connect failed (or timed out).
        let err = match connect {
            Ok(Err(e)) => e,
            Err(_) => TikTokLiveError::ConnectionClosed,
            Ok(Ok(_)) => unreachable!("handled above"),
        };
        let (state, msg, retry) = friendly_error(&err);
        st.last_error = err.to_string().chars().take(200).collect();

        if !ever {
            if retry && first_tries + 1 < FIRST_TRIES {
                first_tries += 1;
                report(&env, &source, &username, &st, "connecting");
                tokio::time::sleep(Duration::from_millis(2500)).await;
                continue 'outer;
            }
            env.status(&source, platform, state, Some(&msg), Some(&username), None);
            report(&env, &source, &username, &st, if state == ConnState::Offline { "offline" } else { "error" });
            return;
        }
        if state == ConnState::Offline {
            offline_hits += 1;
            if offline_hits > MAX_OFFLINE_HITS {
                env.status(&source, platform, ConnState::Ended, Some("Live telah berakhir."), Some(&username), None);
                report(&env, &source, &username, &st, "ended");
                return;
            }
            env.status(
                &source,
                platform,
                ConnState::Reconnecting,
                Some("Live terhenti. Menunggu host kembali."),
                Some(&username),
                None,
            );
            report(&env, &source, &username, &st, "menunggu host");
            tokio::time::sleep(Duration::from_millis(OFFLINE_RETRY_MS)).await;
            continue 'outer;
        }
        attempts += 1;
        if attempts > MAX_ATTEMPTS {
            env.status(
                &source,
                platform,
                ConnState::Error,
                Some("Koneksi terputus. Klik Hubungkan untuk mencoba lagi."),
                Some(&username),
                None,
            );
            report(&env, &source, &username, &st, "error");
            return;
        }
        let delay = backoff_ms(attempts, 2000, MAX_RETRY_DELAY_MS);
        env.status(
            &source,
            platform,
            ConnState::Reconnecting,
            Some(&format!("Mencoba lagi dalam {} detik.", delay / 1000)),
            Some(&username),
            None,
        );
        report(&env, &source, &username, &st, "reconnecting");
        tokio::time::sleep(Duration::from_millis(delay)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(url: &str) -> Image {
        Image {
            url_list: vec![url.to_string()],
            ..Default::default()
        }
    }

    #[test]
    fn usernames_are_normalised() {
        assert_eq!(normalize_username("@Some_User").as_deref(), Some("Some_User"));
        assert_eq!(normalize_username("  https://www.tiktok.com/@someone/live?x=1 ").as_deref(), Some("someone"));
        assert_eq!(normalize_username("tiktok.com/@a.b_c?foo"), Some("a.b_c".to_string()));
        assert_eq!(normalize_username("plainuser"), Some("plainuser".to_string()));
        assert_eq!(normalize_username("@x"), None);
        assert_eq!(normalize_username("bad name"), None);
        assert_eq!(normalize_username(""), None);
    }

    #[test]
    fn chat_mixes_codes_and_picture_emotes() {
        // No emotes: codes only.
        let r = build_chat("Halo [laughcry] [entah]", &[]);
        assert_eq!(r.text, "Halo 😂 [entah]");
        assert!(r.parts.is_none());
        assert_eq!((r.codes, r.converted), (2, 1));
        assert_eq!(r.unknown, vec!["entah".to_string()]);

        // Picture emote inserted at place_in_comment (byte index).
        let emote = EmoteData {
            place_in_comment: 5,
            emote: Some(piratetok_live_rs::structs::proto::types::EmoteDetails {
                emote_id: "love".into(),
                image: Some(image("http://cdn.example/e.png")),
            }),
        };
        let r = build_chat("Halo [laughcry]!", &[emote]);
        assert_eq!(r.text, "Halo 😂!");
        let parts = r.parts.unwrap();
        assert_eq!(parts.len(), 3);
        assert!(matches!(&parts[0], ChatPart::Text { v } if v == "Halo "));
        assert!(matches!(&parts[1], ChatPart::Emoji { url, alt } if url == "https://cdn.example/e.png" && alt == "love"));
        assert!(matches!(&parts[2], ChatPart::Text { v } if v == "😂!"));
        assert_eq!((r.codes, r.converted), (1, 1));

        // Unknown emote id is not a code: stays literal text.
        assert_eq!(build_chat("[emote]", &[]).text, "[emote]");
        // `place_in_comment` is a UTF-16 offset (like JS slice): "Halo 😀!" = 4 + 1 + 2 + 1 units.
        let emote_at = |at: i32| EmoteData {
            place_in_comment: at,
            emote: Some(piratetok_live_rs::structs::proto::types::EmoteDetails {
                emote_id: "e".into(),
                image: Some(image("https://cdn.example/2.png")),
            }),
        };
        let r = build_chat("Halo 😀!", &[emote_at(7)]);
        assert_eq!(r.text, "Halo 😀!");
        let parts = r.parts.unwrap();
        assert_eq!(parts.len(), 3);
        assert!(matches!(&parts[0], ChatPart::Text { v } if v == "Halo 😀"));
        assert!(matches!(&parts[1], ChatPart::Emoji { alt, .. } if alt == "e"));
        assert!(matches!(&parts[2], ChatPart::Text { v } if v == "!"));
        // An offset inside the surrogate pair snaps before the emoji; beyond the end goes last.
        let r = build_chat("Halo 😀!", &[emote_at(6), emote_at(99)]);
        let parts = r.parts.unwrap();
        assert_eq!(parts.len(), 4);
        assert!(matches!(&parts[0], ChatPart::Text { v } if v == "Halo "));
        assert!(matches!(&parts[1], ChatPart::Emoji { .. }));
        assert!(matches!(&parts[2], ChatPart::Text { v } if v == "😀!"));
        assert!(matches!(&parts[3], ChatPart::Emoji { .. }));
    }

    fn user(uid: i64, unique: &str, nick: &str) -> UserIdentity {
        UserIdentity {
            user_id: uid,
            unique_id: unique.into(),
            nickname: nick.into(),
            avatar_thumb: Some(image("https://cdn.example/a.webp")),
            ..Default::default()
        }
    }

    #[test]
    fn chat_message_maps_user_level_and_team() {
        let mut st = State::new();
        let mut u = user(42, "budi", "Budi");
        u.pay_grade = Some(PayGrade {
            level: 12,
            ..Default::default()
        });
        u.fans_club = Some(FansClubMember {
            data: Some(FansClubData {
                level: 8,
                ..Default::default()
            }),
            ..Default::default()
        });
        let m = WebcastChatMessage {
            user: Some(u),
            comment: "Halo kak [smile]".into(),
            ..Default::default()
        };
        st.push_chat(m.user.as_ref(), &m.comment, &m.emotes);
        assert_eq!(st.chats.len(), 1);
        let c = &st.chats[0];
        assert_eq!(c.platform, Platform::Tiktok);
        assert_eq!(c.user, "budi");
        assert_eq!(c.nick, "Budi");
        assert_eq!(c.text, "Halo kak 🙂");
        assert_eq!(c.level, Some(12));
        assert_eq!(c.team, Some(8));
        assert_eq!(c.avatar.as_deref(), Some("https://cdn.example/a.webp"));
        assert_eq!(c.id, 1);
        assert!(st.seen.contains("42"));
        assert_eq!(st.stats.total_viewers, 1);

        // Fallback level from user_honor and team from fans_club_info; missing nick uses username.
        let mut u2 = user(43, "sari", "");
        u2.user_honor = Some(UserHonor {
            level: 27,
            ..Default::default()
        });
        u2.fans_club_info = Some(piratetok_live_rs::structs::proto::types::FansClubInfo {
            fans_level: 3,
            ..Default::default()
        });
        st.push_chat(Some(&u2), "hai", &[]);
        assert_eq!(st.chats[1].nick, "sari");
        assert_eq!(st.chats[1].level, Some(27));
        assert_eq!(st.chats[1].team, Some(3));

        // Empty comments are dropped; unknown picture-only emotes keep the "[emote]" placeholder.
        st.push_chat(Some(&u2), "", &[]);
        assert_eq!(st.chats.len(), 2);
        assert_eq!(st.chat_empty, 1);
        let no_img = EmoteData {
            place_in_comment: 0,
            emote: Some(piratetok_live_rs::structs::proto::types::EmoteDetails {
                emote_id: "x".into(),
                image: None,
            }),
        };
        st.push_chat(Some(&u2), "", &[no_img]);
        assert_eq!(st.chats.len(), 3);
        assert_eq!(st.chats[2].text, "[emote]");
    }

    #[test]
    fn gifts_wait_for_streak_end_and_use_cache() {
        let mut st = State::new();
        let combo = WebcastGiftMessage {
            user: Some(user(7, "rani", "Rani")),
            repeat_count: 5,
            repeat_end: 0,
            gift_details: Some(GiftDetails {
                id: 5655,
                gift_name: "Rose".into(),
                diamond_count: 1,
                gift_type: 1,
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(!combo.is_streak_over());
        // The event loop would skip it; push_gift itself does not filter, so only streak-over ones reach it.
        let done = WebcastGiftMessage {
            repeat_count: 5,
            repeat_end: 1,
            ..combo.clone()
        };
        assert!(done.is_streak_over());
        st.push_gift(&done);
        assert_eq!(st.gifts.len(), 1);
        let g = &st.gifts[0];
        assert_eq!(g.gift, "Rose");
        assert_eq!(g.count, 5);
        assert_eq!(g.diamonds, 5);
        assert_eq!(g.nick, "Rani");
        assert_eq!(g.user, "rani");

        // Later event without details reuses the cached name/diamonds.
        let bare = WebcastGiftMessage {
            user: Some(user(8, "andi", "Andi")),
            gift_id: 5655,
            repeat_count: 1,
            ..Default::default()
        };
        st.push_gift(&bare);
        assert_eq!(st.gifts[1].gift, "Rose");
        assert_eq!(st.gifts[1].diamonds, 1);
    }

    #[test]
    fn social_member_and_stats_events() {
        let mut st = State::new();
        let follow = WebcastSocialMessage {
            user: Some(user(1, "a", "A")),
            action: 1,
            ..Default::default()
        };
        st.on_social(&follow);
        let share = WebcastSocialMessage {
            user: Some(user(2, "b", "B")),
            action: 3,
            ..Default::default()
        };
        st.on_social(&share);
        let other = WebcastSocialMessage {
            user: Some(user(3, "c", "C")),
            action: 9,
            ..Default::default()
        };
        st.on_social(&other);
        assert_eq!(st.events.len(), 2);
        assert_eq!(st.events[0].kind, EventKind::Follow);
        assert_eq!(st.events[1].kind, EventKind::Share);

        // Joins are deduped per user; leave messages are ignored.
        let member = WebcastMemberMessage {
            user: Some(user(5, "dewi", "Dewi")),
            member_count: 120,
            action: 0,
            ..Default::default()
        };
        st.on_member(&member);
        st.on_member(&member);
        let leave = WebcastMemberMessage {
            action: 2,
            ..member.clone()
        };
        st.on_member(&leave);
        assert_eq!(st.events.iter().filter(|e| e.kind == EventKind::Join).count(), 1);
        assert_eq!(st.stats.viewers, 120);
        assert_eq!(st.stats.total_viewers, 120);

        let ruseq = WebcastRoomUserSeqMessage {
            viewer_count: 340,
            total_user: 900,
            ..Default::default()
        };
        st.on_room_user_seq(&ruseq);
        assert_eq!(st.stats.viewers, 340);
        assert_eq!(st.stats.total_viewers, 900);

        // Room-info snapshot fills stats when no viewer event arrives and never lowers totals.
        let mut snap = State::new();
        snap.apply_room_info(77, 150, 1234);
        assert_eq!((snap.stats.viewers, snap.stats.total_viewers, snap.stats.likes), (77, 150, 1234));
        assert!(snap.stats_dirty);
        snap.stats_dirty = false;
        snap.apply_room_info(90, 120, 1000);
        assert_eq!((snap.stats.viewers, snap.stats.total_viewers, snap.stats.likes), (90, 150, 1234));
        assert!(snap.stats_dirty);
        snap.stats_dirty = false;
        snap.apply_room_info(0, 0, 0);
        assert!(!snap.stats_dirty);

        let like = WebcastLikeMessage {
            total_like_count: 50_000,
            user: Some(user(6, "eko", "Eko")),
            ..Default::default()
        };
        st.on_like(&like);
        assert_eq!(st.stats.likes, 50_000);
        st.on_like(&WebcastLikeMessage {
            like_count: 25,
            total_like_count: 0,
            ..Default::default()
        });
        assert_eq!(st.stats.likes, 50_025);
    }

    #[test]
    fn duplicate_message_ids_are_dropped() {
        let mut st = State::new();
        assert!(!st.is_dup(100));
        assert!(st.is_dup(100));
        assert!(!st.is_dup(0));
        assert!(!st.is_dup(0));
        assert!(!st.is_dup(101));
    }

    #[test]
    fn errors_map_to_friendly_messages() {
        let (state, msg, retry) = friendly_error(&TikTokLiveError::UserNotFound("x".into()));
        assert_eq!(state, ConnState::Error);
        assert_eq!(msg, "Username tidak ditemukan. Periksa penulisannya.");
        assert!(!retry);

        let (state, msg, retry) = friendly_error(&TikTokLiveError::HostNotOnline("x".into()));
        assert_eq!(state, ConnState::Offline);
        assert_eq!(msg, "Akun ini sedang tidak live.");
        assert!(!retry);

        let (state, msg, retry) = friendly_error(&TikTokLiveError::TikTokBlocked("http 429".into()));
        assert_eq!(state, ConnState::Error);
        assert!(msg.contains("Terlalu banyak permintaan"));
        assert!(!retry);

        let (_, msg, retry) = friendly_error(&TikTokLiveError::TikTokBlocked("http 403".into()));
        assert!(msg.contains("TikTok belum memberikan data live"));
        assert!(retry);

        let (_, msg, retry) = friendly_error(&TikTokLiveError::ConnectionClosed);
        assert!(msg.contains("Tidak ada koneksi internet"));
        assert!(retry);
    }
}
