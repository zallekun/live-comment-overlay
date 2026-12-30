//! Twitch chat via anonymous IRC-over-WebSocket (`wss://irc-ws.chat.twitch.tv:443`), ported from `twitch.ts` + `chatSocket.ts`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::tungstenite::Message;

use super::{backoff_ms, Env};
use crate::model::*;

const IRC_URL: &str = "wss://irc-ws.chat.twitch.tv:443";
const JOIN_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_PENDING: usize = 500;
const IDS_CAP: usize = 5000;
const MAX_ATTEMPTS: u32 = 40;
const READY_TIMEOUT: Duration = Duration::from_secs(15);
const QUIET_AFTER: Duration = Duration::from_secs(45);
const DEAD_AFTER: Duration = Duration::from_secs(90);

pub fn parse_channel(input: &str) -> Option<String> {
    let s = input.trim();
    let lower = s.to_ascii_lowercase();
    let name: &str = if let Some(pos) = lower.find("twitch.tv/") {
        let rest = &s[pos + "twitch.tv/".len()..];
        let rest = rest.strip_prefix("popout/").or_else(|| rest.strip_prefix("moderator/")).unwrap_or(rest);
        rest.split(|c: char| c == '/' || c == '?' || c == '#' || c.is_whitespace()).next().unwrap_or("")
    } else {
        s.trim_start_matches(|c| c == '@' || c == '#')
    };
    let name = name.to_ascii_lowercase();
    if (2..=25).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        Some(name)
    } else {
        None
    }
}

#[derive(Debug, Default, Clone)]
pub struct IrcMessage {
    pub tags: HashMap<String, String>,
    pub nick: String,
    pub command: String,
    pub text: String,
}

fn unescape_tag(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut chars = v.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('s') => out.push(' '),
                Some(':') => out.push(';'),
                Some('r') => {}
                Some('n') => out.push('\n'),
                Some('\\') => out.push('\\'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `@tags :nick!user@host COMMAND params :trailing`
pub fn parse_irc(line: &str) -> Option<IrcMessage> {
    let mut rest = line;
    let mut tags = HashMap::new();
    if let Some(after) = rest.strip_prefix('@') {
        let (tag_part, after) = after.split_once(' ')?;
        rest = after;
        for pair in tag_part.split(';') {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            tags.insert(k.to_string(), unescape_tag(v));
        }
    }
    let mut nick = String::new();
    if let Some(after) = rest.strip_prefix(':') {
        let (prefix, after) = after.split_once(' ')?;
        nick = prefix.split('!').next().unwrap_or("").to_string();
        rest = after;
    }
    let (command, params) = rest.split_once(' ').unwrap_or((rest, ""));
    let text = if let Some(t) = params.strip_prefix(':') {
        t
    } else {
        match params.find(" :") {
            Some(i) => &params[i + 2..],
            None => "",
        }
    };
    Some(IrcMessage {
        tags,
        nick,
        command: command.to_string(),
        text: text.to_string(),
    })
}

/// Emote image parts using Twitch's emote tag (`id:from-to,from-to/...`); positions are Unicode code points.
pub fn emote_parts(text: &str, tag: &str) -> Option<Vec<ChatPart>> {
    if tag.is_empty() {
        return None;
    }
    let mut spots: Vec<(usize, usize, String)> = Vec::new();
    for entry in tag.split('/') {
        let (id, ranges) = entry.split_once(':').unwrap_or((entry, ""));
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            continue;
        }
        for range in ranges.split(',') {
            if let Some((a, b)) = range.split_once('-') {
                if let (Ok(from), Ok(to)) = (a.parse::<usize>(), b.parse::<usize>()) {
                    if to >= from {
                        spots.push((from, to, id.to_string()));
                    }
                }
            }
        }
    }
    spots.sort_by_key(|(from, _, _)| *from);
    let chars: Vec<char> = text.chars().collect();
    let mut parts: Vec<ChatPart> = Vec::new();
    let mut at = 0usize;
    for (from, to, id) in spots {
        if from < at || to >= chars.len() {
            continue;
        }
        if from > at {
            parts.push(ChatPart::Text { v: chars[at..from].iter().collect() });
        }
        parts.push(ChatPart::Emoji {
            url: format!("https://static-cdn.jtvnw.net/emoticons/v2/{id}/default/dark/2.0"),
            alt: chars[from..=to].iter().collect(),
        });
        at = to + 1;
    }
    if parts.is_empty() {
        return None;
    }
    if at < chars.len() {
        parts.push(ChatPart::Text { v: chars[at..].iter().collect() });
    }
    Some(parts)
}

pub fn role_of(badges: &str) -> Option<Role> {
    let has = |name: &str| format!(",{badges}").contains(&format!(",{name}/"));
    if has("broadcaster") {
        Some(Role::Host)
    } else if has("moderator") || has("lead_moderator") {
        Some(Role::Mod)
    } else if has("vip") {
        Some(Role::Vip)
    } else if has("subscriber") || has("founder") {
        Some(Role::Sub)
    } else {
        None
    }
}

fn tier_of(plan: &str) -> &'static str {
    match plan {
        "Prime" => "Prime",
        "3000" => "Tier 3",
        "2000" => "Tier 2",
        _ => "Tier 1",
    }
}

struct State {
    channel: String,
    chats: Vec<ChatItem>,
    gifts: Vec<GiftItem>,
    seq: u64,
    ids: VecDeque<String>,
    id_set: HashSet<String>,
    mass_gifts: HashSet<String>,
}

impl State {
    fn new(channel: &str) -> Self {
        Self {
            channel: channel.to_string(),
            chats: Vec::new(),
            gifts: Vec::new(),
            seq: 0,
            ids: VecDeque::new(),
            id_set: HashSet::new(),
            mass_gifts: HashSet::new(),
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
        item.platform = Platform::Twitch;
        self.chats.push(item);
        if self.chats.len() > MAX_PENDING {
            self.chats.remove(0);
        }
    }

    fn push_special(&mut self, user: String, nick: String, amount: String, text: String) {
        self.push_chat(ChatItem {
            user,
            nick,
            text,
            paid: Some(PaidInfo {
                kind: PaidKind::Member,
                amount: Some(amount),
                image: None,
            }),
            ..ChatItem::new(0, Platform::Twitch)
        });
    }
}

enum Step {
    None,
    Ready,
    Drop(String),
    Terminal(ConnState, String),
    Send(String),
}

fn notice(type_: &str, tags: &HashMap<String, String>, st: &mut State) -> Option<(&'static str, String)> {
    let t = |k: &str| tags.get(k).map(String::as_str).unwrap_or("");
    match type_ {
        "sub" => Some(("Subscribe", format!("berlangganan dengan {}", tier_of(t("msg-param-sub-plan"))))),
        "resub" => {
            let months = if t("msg-param-cumulative-months").is_empty() { "1" } else { t("msg-param-cumulative-months") };
            Some(("Subscribe", format!("berlangganan {months} bulan dengan {}", tier_of(t("msg-param-sub-plan")))))
        }
        "submysterygift" => {
            let id = if t("msg-param-community-gift-id").is_empty() { t("msg-param-origin-id") } else { t("msg-param-community-gift-id") };
            if !id.is_empty() {
                st.mass_gifts.insert(id.to_string());
            }
            let count = if t("msg-param-mass-gift-count").is_empty() { "1" } else { t("msg-param-mass-gift-count") };
            Some(("Hadiah sub", format!("menghadiahkan {count} langganan {}", tier_of(t("msg-param-sub-plan")))))
        }
        "subgift" => {
            let id = if t("msg-param-community-gift-id").is_empty() { t("msg-param-origin-id") } else { t("msg-param-community-gift-id") };
            if !id.is_empty() && st.mass_gifts.contains(id) {
                return None;
            }
            let to = if t("msg-param-recipient-display-name").is_empty() { "penonton" } else { t("msg-param-recipient-display-name") };
            Some(("Hadiah sub", format!("menghadiahkan langganan ke {to}")))
        }
        "raid" => {
            let n = t("msg-param-viewerCount").parse::<i64>().unwrap_or(0);
            Some(("Raid", format!("datang bersama {n} penonton")))
        }
        _ => None,
    }
}

fn handle_line(line: &str, st: &mut State) -> Step {
    let Some(m) = parse_irc(line) else {
        return Step::None;
    };
    let cmd = m.command.as_str();
    let tags = &m.tags;
    let tag = |k: &str| tags.get(k).map(String::as_str).unwrap_or("");
    if cmd == "PING" {
        return Step::Send(format!("PONG :{}", m.text));
    }
    let type_ = tag("msg-id");
    if cmd == "ROOMSTATE" {
        return Step::Ready;
    }
    if cmd == "RECONNECT" {
        return Step::Drop("diminta Twitch".into());
    }
    if cmd == "NOTICE" && (type_.contains("suspended") || type_.contains("banned")) {
        return Step::Terminal(ConnState::Error, "Channel Twitch ini tidak tersedia.".into());
    }
    if cmd != "PRIVMSG" && cmd != "USERNOTICE" {
        return Step::None;
    }
    if st.is_dup(tag("id")) {
        return Step::None;
    }
    let login = {
        let l = tag("login");
        if l.is_empty() { m.nick.clone() } else { l.to_string() }
    };
    let nick = {
        let d = tag("display-name");
        if d.is_empty() { login.clone() } else { d.to_string() }
    };
    let user = {
        let u = tag("user-id");
        if u.is_empty() { login.clone() } else { u.to_string() }
    };
    if cmd == "USERNOTICE" {
        if let Some((label, body)) = notice(type_, tags, st) {
            st.push_special(user.clone(), nick.clone(), label.to_string(), body);
        }
        if m.text.is_empty() {
            return Step::None;
        }
    }
    // "/me" is sent as \x01ACTION ...\x01
    let raw = m.text.as_str();
    let text = raw.strip_prefix("\u{1}ACTION ").and_then(|r| r.strip_suffix('\u{1}')).unwrap_or(raw);
    let bits = tag("bits").parse::<i64>().unwrap_or(0);
    let parts = emote_parts(text, tag("emotes"));
    st.push_chat(ChatItem {
        user,
        nick,
        text: text.to_string(),
        parts,
        role: role_of(tag("badges")),
        paid: if bits > 0 {
            Some(PaidInfo {
                kind: PaidKind::Superchat,
                amount: Some(format!("{bits} Bits")),
                image: None,
            })
        } else {
            None
        },
        ..ChatItem::new(0, Platform::Twitch)
    });
    Step::None
}

enum Outcome {
    Drop(String),
    Terminal(ConnState, String),
}

pub async fn run(env: Env, source: String, input: String) {
    let platform = Platform::Twitch;
    let Some(channel) = parse_channel(&input) else {
        env.status(&source, platform, ConnState::Error, Some("Nama channel tidak dikenali. Isi nama channel atau tempel link-nya."), None, None);
        return;
    };
    if !env.active.claim(&format!("twitch:{channel}"), &source) {
        env.status(&source, platform, ConnState::Error, Some("Channel ini sudah tersambung di baris lain."), Some(&channel), None);
        return;
    }

    let mut attempts: u32 = 0;
    let mut ever = false;
    let mut st = State::new(&channel);
    let mut last_error = String::new();

    loop {
        if ever {
            env.status(&source, platform, ConnState::Reconnecting, Some(&format!("Menyambung ulang (percobaan {attempts}).")), Some(&channel), None);
        } else {
            env.status(&source, platform, ConnState::Connecting, None, Some(&channel), None);
        }

        let connect = tokio::time::timeout(Duration::from_secs(12), tokio_tungstenite::connect_async(IRC_URL)).await;
        let mut ws = match connect {
            Ok(Ok((ws, _))) => ws,
            Ok(Err(e)) => {
                last_error = format!("gagal menyambung: {e}");
                attempts += 1;
                let limit = if ever { MAX_ATTEMPTS } else { 3 };
                if attempts > limit {
                    env.status(&source, platform, ConnState::Error, Some("Tidak bisa tersambung. Periksa internet, lalu klik Hubungkan lagi."), Some(&channel), None);
                    return;
                }
                let delay = backoff_ms(attempts, 2000, 60_000);
                env.status(
                    &source,
                    platform,
                    if ever { ConnState::Reconnecting } else { ConnState::Connecting },
                    Some(&format!("Mencoba lagi dalam {} detik.", delay / 1000)),
                    Some(&channel),
                    None,
                );
                tokio::time::sleep(Duration::from_millis(delay)).await;
                continue;
            }
            Err(_) => {
                last_error = "waktu koneksi habis".into();
                attempts += 1;
                let limit = if ever { MAX_ATTEMPTS } else { 3 };
                if attempts > limit {
                    env.status(&source, platform, ConnState::Error, Some("Tidak bisa tersambung. Periksa internet, lalu klik Hubungkan lagi."), Some(&channel), None);
                    return;
                }
                let delay = backoff_ms(attempts, 2000, 60_000);
                env.status(
                    &source,
                    platform,
                    if ever { ConnState::Reconnecting } else { ConnState::Connecting },
                    Some(&format!("Mencoba lagi dalam {} detik.", delay / 1000)),
                    Some(&channel),
                    None,
                );
                tokio::time::sleep(Duration::from_millis(delay)).await;
                continue;
            }
        };

        let anon = 10_000 + (rand::random::<u32>() % 80_000);
        let opening = [
            "CAP REQ :twitch.tv/tags twitch.tv/commands".to_string(),
            format!("NICK justinfan{anon}"),
            format!("JOIN #{channel}"),
        ];
        let mut send_failed = false;
        for text in opening {
            if ws.send(Message::Text(text.into())).await.is_err() {
                send_failed = true;
                break;
            }
        }
        if send_failed {
            continue;
        }

        let started = Instant::now();
        let mut ready = false;
        let mut last_data = Instant::now();
        let mut flush_tick = tokio::time::interval(Duration::from_millis(250));
        flush_tick.tick().await;
        let mut watchdog = tokio::time::interval(Duration::from_secs(15));
        watchdog.tick().await;
        let mut outbox: Vec<String> = Vec::new();

        let outcome: Outcome = loop {
            // Deliver any queued protocol replies first.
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
                    env.flush(&source, platform, &mut st.chats, &mut st.gifts, &mut Vec::new(), &mut None);
                }
                _ = watchdog.tick() => {
                    if !ready {
                        if started.elapsed() >= JOIN_TIMEOUT {
                            break Outcome::Terminal(ConnState::Error, "Channel Twitch tidak ditemukan. Periksa namanya.".into());
                        }
                    } else {
                        let quiet = last_data.elapsed();
                        if quiet > DEAD_AFTER {
                            last_error = "Terputus: koneksi mati".into();
                            break Outcome::Drop("koneksi mati".into());
                        } else if quiet > QUIET_AFTER {
                            outbox.push("PING :lco".into());
                        }
                    }
                }
                msg = ws.next() => {
                    match msg {
                        None => break Outcome::Drop("koneksi ditutup".into()),
                        Some(Err(e)) => {
                            last_error = format!("{e}");
                            break Outcome::Drop("koneksi ditutup".into());
                        }
                        Some(Ok(Message::Text(txt))) => {
                            last_data = Instant::now();
                            let mut ended: Option<Outcome> = None;
                            for line in txt.as_str().split("\r\n") {
                                if line.is_empty() { continue; }
                                match handle_line(line, &mut st) {
                                    Step::None => {}
                                    Step::Send(s) => outbox.push(s),
                                    Step::Ready => {
                                        if !ready {
                                            ready = true;
                                            attempts = 0;
                                            ever = true;
                                            env.status(&source, platform, ConnState::Connected, None, Some(&channel), None);
                                        }
                                    }
                                    Step::Drop(reason) => {
                                        ended = Some(Outcome::Drop(reason));
                                        break;
                                    }
                                    Step::Terminal(state, msg) => {
                                        ended = Some(Outcome::Terminal(state, msg));
                                        break;
                                    }
                                }
                            }
                            if let Some(o) = ended {
                                break o;
                            }
                        }
                        Some(Ok(Message::Ping(_))) => {
                            // tungstenite replies to WebSocket ping frames automatically when flushing.
                        }
                        Some(Ok(Message::Close(_))) => break Outcome::Drop("koneksi ditutup".into()),
                        Some(Ok(_)) => {}
                    }
                }
            }
        };

        env.flush(&source, platform, &mut st.chats, &mut st.gifts, &mut Vec::new(), &mut None);
        match outcome {
            Outcome::Terminal(state, msg) => {
                env.status(&source, platform, state, Some(&msg), Some(&channel), None);
                report(&env, &source, platform, &channel, &msg, &last_error, false);
                return;
            }
            Outcome::Drop(reason) => {
                last_error = format!("Terputus: {reason}");
                report(&env, &source, platform, &channel, &reason, &last_error, true);
                attempts += 1;
                let limit = if ever { MAX_ATTEMPTS } else { 3 };
                if attempts > limit {
                    let msg = if ready { "Koneksi terputus. Klik Hubungkan untuk mencoba lagi." } else { "Tidak bisa tersambung. Periksa internet, lalu klik Hubungkan lagi." };
                    env.status(&source, platform, ConnState::Error, Some(msg), Some(&channel), None);
                    return;
                }
                let delay = backoff_ms(attempts, 2000, 60_000);
                env.status(
                    &source,
                    platform,
                    if ever { ConnState::Reconnecting } else { ConnState::Connecting },
                    Some(&format!("Mencoba lagi dalam {} detik.", delay / 1000)),
                    Some(&channel),
                    None,
                );
                tokio::time::sleep(Duration::from_millis(delay)).await;
            }
        }
    }
}

fn report(env: &Env, source: &str, platform: Platform, channel: &str, state: &str, last_error: &str, reconnect: bool) {
    let text = format!(
        "{platform:?} | status: {state} | channel: {channel} | mode: {}\nKesalahan terakhir: {last_error}",
        if reconnect { "menyambung ulang" } else { "berhenti" },
        platform = platform.name(),
    );
    env.diag.set(source, text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_parsing() {
        assert_eq!(parse_channel("https://www.twitch.tv/Foo_Bar?x=1").as_deref(), Some("foo_bar"));
        assert_eq!(parse_channel("@SomeOne").as_deref(), Some("someone"));
        assert_eq!(parse_channel("twitch.tv/popout/ChannelName/chat").as_deref(), Some("channelname"));
        assert_eq!(parse_channel("https://twitch.tv/moderator/Abc").as_deref(), Some("abc"));
        assert_eq!(parse_channel("x"), None);
        assert_eq!(parse_channel("twitch.tv/"), None);
        assert_eq!(parse_channel("bad name"), None);
    }

    #[test]
    fn irc_parsing() {
        let m = parse_irc("@badge-info=;badges=broadcaster/1;display-name=Foo\\sBar;emotes=25:0-4,6-10;id=abc :foo!foo@foo.tmi.twitch.tv PRIVMSG #chan :Kappa Keepo :D").unwrap();
        assert_eq!(m.nick, "foo");
        assert_eq!(m.command, "PRIVMSG");
        assert_eq!(m.text, "Kappa Keepo :D");
        assert_eq!(m.tags.get("display-name").map(String::as_str), Some("Foo Bar"));
        assert_eq!(m.tags.get("id").map(String::as_str), Some("abc"));
        let p = parse_irc("PING :tmi.twitch.tv").unwrap();
        assert_eq!(p.command, "PING");
        assert_eq!(p.text, "tmi.twitch.tv");
        let r = parse_irc(":tmi.twitch.tv ROOMSTATE #chan").unwrap();
        assert_eq!(r.command, "ROOMSTATE");
        assert!(!r.tags.contains_key("id"));
    }

    #[test]
    fn emote_and_role() {
        let parts = emote_parts("Kappa Keepo", "25:0-4/1902:6-10").unwrap();
        assert_eq!(parts.len(), 3);
        assert!(matches!(&parts[0], ChatPart::Emoji { url, alt } if url.contains("/25/") && alt == "Kappa"));
        assert!(matches!(&parts[2], ChatPart::Emoji { alt, .. } if alt == "Keepo"));
        assert!(emote_parts("hi", "").is_none());
        assert_eq!(role_of("broadcaster/1,subscriber/0"), Some(Role::Host));
        assert_eq!(role_of("moderator/1,vip/1"), Some(Role::Mod));
        assert_eq!(role_of("vip/1,subscriber/1"), Some(Role::Vip));
        assert_eq!(role_of("subscriber/12"), Some(Role::Sub));
        assert_eq!(role_of("glhf-pledge/1"), None);
    }
}
