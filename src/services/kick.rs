//! Kick chat through the public web Pusher channel, ported from `kick.ts`.

use std::collections::{HashSet, VecDeque};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

use super::{backoff_ms, Env};
use crate::model::*;

const CHANNEL_URL: &str = "https://kick.com/api/v2/channels/";
const REALTIME_URL: &str = "https://web.kick.com/api/v1/realtime/connection";
const MAX_PENDING: usize = 500;
const IDS_CAP: usize = 5000;
const MAX_ATTEMPTS: u32 = 40;
const READY_TIMEOUT: Duration = Duration::from_secs(15);
const QUIET_AFTER: Duration = Duration::from_secs(45);
const DEAD_AFTER: Duration = Duration::from_secs(90);

static PUSHER: LazyLock<Mutex<(String, String)>> = LazyLock::new(|| Mutex::new(("34bf7a0ff419a2a775b9".to_string(), "us2".to_string())));

fn pusher_credentials() -> (String, String) {
    PUSHER.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub fn parse_channel(input: &str) -> Option<String> {
    let s = input.trim();
    let lower = s.to_ascii_lowercase();
    let name: &str = if let Some(pos) = lower.find("kick.com/") {
        let rest = &s[pos + "kick.com/".len()..];
        let rest = rest.strip_prefix("popout/").or_else(|| rest.strip_prefix("popout/")).unwrap_or(rest);
        rest.split(|c: char| c == '/' || c == '?' || c == '#' || c.is_whitespace()).next().unwrap_or("")
    } else {
        s.trim_start_matches('@')
    };
    let name = name.to_ascii_lowercase().replace('_', "-");
    let len = name.chars().count();
    if (2..=40).contains(&len) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        Some(name)
    } else {
        None
    }
}

/// Replace `[emote:ID:name]` with image parts and the readable name in the fallback text.
pub fn kick_parts(text: &str) -> (String, Option<Vec<ChatPart>>) {
    let mut parts: Vec<ChatPart> = Vec::new();
    let mut at = 0usize;
    let mut rest = text;
    while let Some(start) = rest.find("[emote:") {
        let abs = at + start;
        let after = &text[abs + "[emote:".len()..];
        let Some(end_rel) = after.find(']') else { break };
        let inner = &after[..end_rel];
        let Some((id, name)) = inner.split_once(':') else {
            // not a valid marker; skip past it
            at = abs + "[emote:".len();
            rest = &text[at..];
            continue;
        };
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
            at = abs + "[emote:".len();
            rest = &text[at..];
            continue;
        }
        if abs > at {
            parts.push(ChatPart::Text { v: text[at..abs].to_string() });
        }
        parts.push(ChatPart::Emoji {
            url: format!("https://files.kick.com/emotes/{id}/fullsize"),
            alt: if name.is_empty() { "emote".to_string() } else { name.to_string() },
        });
        at = abs + "[emote:".len() + end_rel + 1;
        rest = &text[at..];
    }
    if parts.is_empty() {
        return (text.to_string(), None);
    }
    if at < text.len() {
        parts.push(ChatPart::Text { v: text[at..].to_string() });
    }
    let readable: String = parts
        .iter()
        .map(|p| match p {
            ChatPart::Text { v } => v.as_str(),
            ChatPart::Emoji { alt, .. } => alt.as_str(),
        })
        .collect();
    (readable, Some(parts))
}

fn value_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn value_i64(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

struct State {
    chats: Vec<ChatItem>,
    gifts: Vec<GiftItem>,
    stats: Option<Stats>,
    seq: u64,
    ids: VecDeque<String>,
    id_set: HashSet<String>,
    title: String,
}

impl State {
    fn new() -> Self {
        Self {
            chats: Vec::new(),
            gifts: Vec::new(),
            stats: None,
            seq: 0,
            ids: VecDeque::new(),
            id_set: HashSet::new(),
            title: String::new(),
        }
    }

    fn is_dup(&mut self, id: &str) -> bool {
        if id.is_empty() {
            return false;
        }
        if self.id_set.contains(id) {
            return true;
        }
        self.id_set.insert(id.to_string());
        self.ids.push_back(id.to_string());
        while self.ids.len() > IDS_CAP {
            if let Some(old) = self.ids.pop_front() {
                self.id_set.remove(&old);
            }
        }
        false
    }

    fn push_chat(&mut self, mut item: ChatItem) {
        self.seq += 1;
        item.id = self.seq;
        item.platform = Platform::Kick;
        self.chats.push(item);
        if self.chats.len() > MAX_PENDING {
            self.chats.remove(0);
        }
    }

    fn push_special(&mut self, user: String, nick: String, amount: &str, text: &str) {
        self.push_chat(ChatItem {
            user,
            nick,
            text: text.to_string(),
            paid: Some(PaidInfo {
                kind: PaidKind::Member,
                amount: Some(amount.to_string()),
                image: None,
            }),
            ..ChatItem::new(0, Platform::Kick)
        });
    }

    fn push_gift(&mut self, user: String, nick: String, gift: String) {
        self.seq += 1;
        self.gifts.push(GiftItem {
            id: self.seq,
            user,
            nick,
            gift,
            count: 1,
            diamonds: 0,
            avatar: None,
            image: None,
        });
        if self.gifts.len() > 50 {
            self.gifts.remove(0);
        }
    }
}

fn read_live(live: &Value, st: &mut State) {
    let title = live.get("session_title").and_then(Value::as_str).unwrap_or("");
    st.title = title.chars().take(120).collect();
    if let Some(v) = live.get("viewer_count").and_then(value_i64) {
        st.stats = Some(Stats {
            viewers: v,
            total_viewers: 0,
            likes: 0,
        });
    }
}

fn handle_event(event: &str, d: &Value, st: &mut State, use_parts: bool) {
    match event {
        "ChatMessageEvent" => {
            let sender = &d["sender"];
            let nick = sender.get("username").and_then(Value::as_str).unwrap_or("").to_string();
            let content = d.get("content").and_then(Value::as_str).unwrap_or("");
            let id = value_str(&d["id"]);
            if nick.is_empty() || content.is_empty() || st.is_dup(&id) {
                return;
            }
            let badges = sender.pointer("/identity/badges").and_then(Value::as_array).cloned().unwrap_or_default();
            let has = |name: &str| badges.iter().any(|b| b.get("type").and_then(Value::as_str) == Some(name));
            let role = if has("broadcaster") {
                Some(Role::Host)
            } else if has("moderator") {
                Some(Role::Mod)
            } else if has("vip") {
                Some(Role::Vip)
            } else if has("subscriber") || has("founder") {
                Some(Role::Sub)
            } else {
                None
            };
            let mut msg = kick_parts(content);
            // Chatroom-ID fallback exists because Kick is blocked: emote images would be blocked too.
            if !use_parts {
                msg.1 = None;
            }
            let sender_id = value_str(&sender["id"]);
            st.push_chat(ChatItem {
                user: if sender_id.is_empty() { nick.clone() } else { sender_id },
                nick,
                text: msg.0,
                parts: msg.1,
                role,
                ..ChatItem::new(0, Platform::Kick)
            });
        }
        "SubscriptionEvent" => {
            let u = d.get("username").and_then(Value::as_str).unwrap_or("");
            if !u.is_empty() {
                let months = value_i64(&d["months"]).unwrap_or(0);
                let text = if months > 1 { format!("berlangganan {months} bulan") } else { "mulai berlangganan".to_string() };
                st.push_special(u.to_string(), u.to_string(), "Subscribe", &text);
            }
        }
        "GiftedSubscriptionsEvent" => {
            let to: Vec<String> = d
                .get("gifted_usernames")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(value_str).filter(|s| !s.is_empty()).collect())
                .unwrap_or_default();
            let nick = {
                let g = d.get("gifter_username").and_then(Value::as_str).unwrap_or("");
                if g.is_empty() { "Anonim".to_string() } else { g.to_string() }
            };
            if !to.is_empty() {
                let text = if to.len() == 1 {
                    format!("menghadiahkan langganan ke {}", to[0])
                } else {
                    format!("menghadiahkan {} langganan", to.len())
                };
                st.push_special(nick.clone(), nick, "Hadiah sub", &text);
            }
        }
        "StreamHostEvent" => {
            let host = d.get("host_username").and_then(Value::as_str).unwrap_or("");
            if !host.is_empty() {
                let n = value_i64(&d["number_viewers"]).unwrap_or(0);
                st.push_special(host.to_string(), host.to_string(), "Host", &format!("datang bersama {n} penonton"));
            }
        }
        "KicksGifted" => {
            let sender = &d["sender"];
            let nick = sender.get("username").and_then(Value::as_str).unwrap_or("").to_string();
            let gift = &d["gift"];
            if nick.is_empty() || !gift.is_object() {
                return;
            }
            let txid = value_str(&d["gift_transaction_id"]);
            if !txid.is_empty() && st.is_dup(&txid) {
                return;
            }
            let name = gift.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("Gift");
            let amount = value_i64(&gift["amount"]).unwrap_or(0);
            let sender_id = value_str(&sender["id"]);
            st.push_gift(if sender_id.is_empty() { nick.clone() } else { sender_id }, nick, format!("{name} ({amount} Kicks)"));
        }
        _ => {}
    }
}

async fn lookup(env: &Env, channel: &str) -> Result<Value, (ConnState, String)> {
    let res = env
        .client
        .get(format!("{CHANNEL_URL}{channel}"))
        .header("Accept", "application/json")
        .timeout(Duration::from_secs(12))
        .send()
        .await;
    let res = match res {
        Ok(r) => r,
        Err(_) => {
            return Err((
                ConnState::Error,
                "Kick tidak bisa dibuka dari internet ini. Bila kick.com juga tidak terbuka di browser, provider kamu memblokirnya.".into(),
            ))
        }
    };
    let status = res.status();
    if status.as_u16() == 404 {
        return Err((ConnState::Error, "Channel Kick tidak ditemukan. Periksa namanya.".into()));
    }
    let body = res.json::<Value>().await.unwrap_or(Value::Null);
    if !status.is_success() || body.get("chatroom").map(|v| v.is_object()).unwrap_or(false) == false {
        return Err((
            ConnState::Error,
            format!("Kick menolak permintaan (kode {}). Coba lagi beberapa menit lagi.", status.as_u16()),
        ));
    }
    Ok(body)
}

async fn ask_key(env: &Env) -> Result<(), ()> {
    let res = env
        .client
        .post(REALTIME_URL)
        .header("Accept", "application/json")
        .header("Content-Type", "application/json")
        .json(&json!({ "capabilities": { "accepted_providers": [{ "provider": "pusher" }] } }))
        .timeout(Duration::from_secs(12))
        .send()
        .await
        .map_err(|_| ())?;
    let body = res.json::<Value>().await.map_err(|_| ())?;
    let conns = body.pointer("/data/connections").and_then(Value::as_array).cloned().unwrap_or_default();
    for conn in conns {
        if conn.get("provider").and_then(Value::as_str) != Some("pusher") {
            continue;
        }
        let creds = &conn["credentials"];
        let key = creds.get("app_key").and_then(Value::as_str).unwrap_or("");
        let cluster = creds.get("cluster").and_then(Value::as_str).unwrap_or("");
        let key_ok = (10..=40).contains(&key.len()) && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        let cluster_ok = (2..=12).contains(&cluster.len()) && cluster.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        if key_ok && cluster_ok {
            *PUSHER.lock().unwrap_or_else(|e| e.into_inner()) = (key.to_string(), cluster.to_string());
            return Ok(());
        }
    }
    Err(())
}

enum Outcome {
    Drop(String),
    Terminal(ConnState, String),
}

pub async fn run(env: Env, source: String, input: String) {
    let platform = Platform::Kick;
    let Some(channel) = parse_channel(&input) else {
        env.status(&source, platform, ConnState::Error, Some("Nama channel tidak dikenali. Isi nama channel atau tempel link-nya."), None, None);
        return;
    };
    if !env.active.claim(&format!("kick:{channel}"), &source) {
        env.status(&source, platform, ConnState::Error, Some("Channel ini sudah tersambung di baris lain."), Some(&channel), None);
        return;
    }

    let mut attempts: u32 = 0;
    let mut ever = false;
    let mut st = State::new();
    let mut channel_id: i64 = 0;
    let mut room: i64 = 0;
    let mut label = channel.clone();
    let mut last_error = String::new();

    loop {
        if ever {
            env.status(&source, platform, ConnState::Reconnecting, Some(&format!("Menyambung ulang (percobaan {attempts}).")), Some(&label), Some(&st.title));
        } else {
            env.status(&source, platform, ConnState::Connecting, None, Some(&label), Some(&st.title));
        }

        // Resolve the chatroom on every (re)connect, like the original prepare() does.
        room = 0;
        channel_id = 0;
        if channel.chars().all(|c| c.is_ascii_digit()) {
            room = channel.parse::<i64>().unwrap_or(0);
        } else {
            match lookup(&env, &channel).await {
                Ok(info) => {
                    let live = &info["livestream"];
                    if live.is_null() || !live.is_object() {
                        env.status(&source, platform, ConnState::Offline, Some("Channel ini sedang tidak live."), Some(&label), None);
                        report(&env, &source, &channel, "offline");
                        return;
                    }
                    room = info.pointer("/chatroom/id").and_then(value_i64).unwrap_or(0);
                    channel_id = info.get("id").and_then(value_i64).unwrap_or(0);
                    if room == 0 {
                        env.status(&source, platform, ConnState::Error, Some("Chat channel ini tidak bisa dibaca."), Some(&label), None);
                        report(&env, &source, &channel, "chat tidak bisa dibaca");
                        return;
                    }
                    if let Some(u) = info.pointer("/user/username").and_then(Value::as_str).filter(|u| !u.is_empty()) {
                        label = u.to_string();
                    }
                    read_live(live, &mut st);
                }
                Err((state, msg)) => {
                    env.status(&source, platform, state, Some(&msg), Some(&label), Some(&st.title));
                    report(&env, &source, &channel, &msg);
                    return;
                }
            }
        }

        let (key, cluster) = pusher_credentials();
        let url = format!("wss://ws-{cluster}.pusher.com/app/{key}?protocol=7&client=js&version=8.4.0&flash=false");
        let connect = tokio::time::timeout(Duration::from_secs(12), tokio_tungstenite::connect_async(url.as_str())).await;
        let mut ws = match connect {
            Ok(Ok((ws, _))) => ws,
            _ => {
                last_error = "gagal menyambung ke chat Kick".into();
                if !retry(&env, &source, platform, &label, &st.title, &mut attempts, ever, &last_error).await {
                    return;
                }
                continue;
            }
        };

        let started = Instant::now();
        let mut ready = false;
        let mut key_asked = false;
        let mut offline_hits: u32 = 0;
        let mut last_data = Instant::now();
        let mut flush_tick = tokio::time::interval(Duration::from_millis(250));
        flush_tick.tick().await;
        let mut watchdog = tokio::time::interval(Duration::from_secs(15));
        watchdog.tick().await;
        let mut refresh_tick = tokio::time::interval(Duration::from_secs(60));
        refresh_tick.tick().await;
        let mut outbox: Vec<String> = Vec::new();

        let outcome: Outcome = loop {
            let mut failed = false;
            for text in outbox.drain(..) {
                if ws.send(Message::Text(text.into())).await.is_err() {
                    failed = true;
                    break;
                }
            }
            if failed {
                break Outcome::Drop("koneksi ditutup".into());
            }
            tokio::select! {
                _ = flush_tick.tick() => {
                    env.flush(&source, platform, &mut st.chats, &mut st.gifts, &mut Vec::new(), &mut st.stats);
                }
                _ = refresh_tick.tick() => {
                    if ready && channel_id != 0 {
                        match lookup(&env, &channel).await {
                            Ok(info) => {
                                let live = &info["livestream"];
                                if live.is_object() {
                                    offline_hits = 0;
                                    read_live(live, &mut st);
                                    env.status(&source, platform, ConnState::Connected, None, Some(&label), Some(&st.title));
                                } else {
                                    offline_hits += 1;
                                    if offline_hits >= 2 {
                                        break Outcome::Terminal(ConnState::Ended, "Live telah berakhir.".into());
                                    }
                                }
                            }
                            Err(_) => {}
                        }
                    }
                }
                _ = watchdog.tick() => {
                    if !ready {
                        if started.elapsed() >= READY_TIMEOUT {
                            break Outcome::Drop("tidak ada jawaban".into());
                        }
                    } else {
                        let quiet = last_data.elapsed();
                        if quiet > DEAD_AFTER {
                            last_error = "Terputus: koneksi mati".into();
                            break Outcome::Drop("koneksi mati".into());
                        } else if quiet > QUIET_AFTER {
                            outbox.push("{\"event\":\"pusher:ping\",\"data\":{}}".into());
                        }
                    }
                }
                msg = ws.next() => {
                    match msg {
                        None | Some(Err(_)) => break Outcome::Drop("koneksi ditutup".into()),
                        Some(Ok(Message::Text(txt))) => {
                            last_data = Instant::now();
                            let Ok(m) = serde_json::from_str::<Value>(txt.as_str()) else { continue };
                            let event_raw = m.get("event").and_then(Value::as_str).unwrap_or("");
                            let event = event_raw.strip_prefix("App\\Events\\").unwrap_or(event_raw);
                            let d: Value = match m.get("data") {
                                Some(Value::String(s)) => serde_json::from_str(s).unwrap_or(Value::Null),
                                Some(v) => v.clone(),
                                None => Value::Null,
                            };
                            match event {
                                "pusher:ping" => outbox.push("{\"event\":\"pusher:pong\",\"data\":{}}".into()),
                                "pusher:pong" => {}
                                "pusher:connection_established" => {
                                    let mut channels = vec![format!("chatrooms.{room}.v2"), format!("chatroom_{room}")];
                                    if channel_id != 0 {
                                        channels.push(format!("channel_{channel_id}"));
                                    }
                                    for ch in channels {
                                        let sub = json!({"event": "pusher:subscribe", "data": {"auth": "", "channel": ch}});
                                        outbox.push(sub.to_string());
                                    }
                                }
                                "pusher_internal:subscription_succeeded" => {
                                    if !ready {
                                        ready = true;
                                        attempts = 0;
                                        ever = true;
                                        env.status(&source, platform, ConnState::Connected, None, Some(&label), Some(&st.title));
                                    }
                                }
                                "pusher:error" => {
                                    let code = value_i64(&d["code"]).unwrap_or(0);
                                    if (4000..4100).contains(&code) && !key_asked {
                                        key_asked = true;
                                        match ask_key(&env).await {
                                            Ok(()) => break Outcome::Drop("kunci chat Kick diperbarui".into()),
                                            Err(()) => break Outcome::Terminal(ConnState::Error, "Kick mengubah sistem chat-nya. Periksa pembaruan aplikasi.".into()),
                                        }
                                    } else if code != 0 {
                                        break Outcome::Drop(format!("pusher {code}: {}", d.get("message").and_then(Value::as_str).unwrap_or("")));
                                    }
                                }
                                _ => handle_event(event, &d, &mut st, channel_id != 0),
                            }
                        }
                        Some(Ok(Message::Ping(_))) => {}
                        Some(Ok(Message::Close(_))) => break Outcome::Drop("koneksi ditutup".into()),
                        Some(Ok(_)) => {}
                    }
                }
            }
        };

        env.flush(&source, platform, &mut st.chats, &mut st.gifts, &mut Vec::new(), &mut st.stats);
        match outcome {
            Outcome::Terminal(state, msg) => {
                env.status(&source, platform, state, Some(&msg), Some(&label), Some(&st.title));
                report(&env, &source, &channel, &msg);
                return;
            }
            Outcome::Drop(reason) => {
                last_error = format!("Terputus: {reason}");
                report(&env, &source, &channel, &last_error);
                if !retry(&env, &source, platform, &label, &st.title, &mut attempts, ever, &last_error).await {
                    return;
                }
            }
        }
    }
}

/// Returns true when the connector should try again, false when attempts are exhausted.
async fn retry(
    env: &Env,
    source: &str,
    platform: Platform,
    label: &str,
    title: &str,
    attempts: &mut u32,
    ever: bool,
    last_error: &str,
) -> bool {
    *attempts += 1;
    let limit = if ever { MAX_ATTEMPTS } else { 3 };
    if *attempts > limit {
        let msg = if ever { "Koneksi terputus. Klik Hubungkan untuk mencoba lagi." } else { "Tidak bisa tersambung. Periksa internet, lalu klik Hubungkan lagi." };
        env.status(source, platform, ConnState::Error, Some(msg), Some(label), Some(title));
        env.diag.set(source, format!("{} | status: error | channel: {label}\nKesalahan terakhir: {last_error}", platform.name()));
        return false;
    }
    let delay = backoff_ms(*attempts, 2000, 60_000);
    env.status(
        source,
        platform,
        if ever { ConnState::Reconnecting } else { ConnState::Connecting },
        Some(&format!("Mencoba lagi dalam {} detik.", delay / 1000)),
        Some(label),
        Some(title),
    );
    tokio::time::sleep(Duration::from_millis(delay)).await;
    true
}

fn report(env: &Env, source: &str, channel: &str, detail: &str) {
    env.diag.set(source, format!("Kick | channel: {channel}\n{detail}"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_parsing() {
        assert_eq!(parse_channel("https://kick.com/Some_One?x=1").as_deref(), Some("some-one"));
        assert_eq!(parse_channel("kick.com/popout/Foo").as_deref(), Some("foo"));
        assert_eq!(parse_channel("@Bar").as_deref(), Some("bar"));
        assert_eq!(parse_channel("123456").as_deref(), Some("123456"));
        assert_eq!(parse_channel("x"), None);
        assert_eq!(parse_channel("bad channel!"), None);
    }

    #[test]
    fn kick_emotes() {
        let (text, parts) = kick_parts("hi [emote:123:pepe] bye [emote:9:cat]");
        assert_eq!(text, "hi pepe bye cat");
        let p = parts.unwrap();
        assert!(matches!(&p[0], ChatPart::Text { v } if v == "hi "));
        assert!(matches!(&p[1], ChatPart::Emoji { url, alt } if url == "https://files.kick.com/emotes/123/fullsize" && alt == "pepe"));
        assert!(matches!(&p[2], ChatPart::Text { v } if v == " bye "));
        assert!(matches!(&p[3], ChatPart::Emoji { alt, .. } if alt == "cat"));
        assert_eq!(kick_parts("plain text"), ("plain text".to_string(), None));
    }
}
