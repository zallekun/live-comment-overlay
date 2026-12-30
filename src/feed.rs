//! Live feed: keeps the last rows/stats/status for overlay and mobile pages and broadcasts feed events.
//! Mirrors `src/main/liveFeed.ts` and `src/main/bus.ts` from the original app.

use std::collections::HashMap;
use std::sync::{Mutex, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use tokio::sync::broadcast;

use crate::model::*;

/// Number of most recent rows kept in memory so newly opened pages are not empty.
pub const BUFFER_ROWS: usize = 200;

#[derive(Clone, Debug)]
pub enum FeedEvent {
    Rows(Vec<FeedRow>),
    /// Join notifications are shown only in the native app list, never sent to overlay/mobile (upstream behaviour).
    Join(FeedRow),
    Config(ObsConfig),
    Stats { source: String, stats: Stats },
    Status(Vec<StatusWithNo>),
    Clear { source: String },
}

impl FeedEvent {
    pub fn name(&self) -> &'static str {
        match self {
            FeedEvent::Rows(_) => "rows",
            FeedEvent::Join(_) => "join",
            FeedEvent::Config(_) => "config",
            FeedEvent::Stats { .. } => "stats",
            FeedEvent::Status(_) => "status",
            FeedEvent::Clear { .. } => "clear",
        }
    }
}

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn https(u: Option<&String>) -> Option<String> {
    u.filter(|s| s.len() >= 8 && s[..8].eq_ignore_ascii_case("https://")).cloned()
}

fn clip(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn clean_parts(parts: &Option<Vec<ChatPart>>) -> Option<Vec<ChatPart>> {
    let list = parts.as_ref()?;
    let out: Vec<ChatPart> = list
        .iter()
        .filter(|p| match p {
            ChatPart::Text { .. } => true,
            ChatPart::Emoji { url, .. } => https(Some(url)).is_some(),
        })
        .take(40)
        .map(|p| match p {
            ChatPart::Text { v } => ChatPart::Text { v: clip(v, 500) },
            ChatPart::Emoji { url, alt } => ChatPart::Emoji { url: url.clone(), alt: clip(alt, 40) },
        })
        .collect();
    if out.is_empty() { None } else { Some(out) }
}

/// Convert one batch into feed rows. Returns `(web_rows, join_rows)`.
pub fn to_rows(batch: &Batch, next_id: &mut dyn FnMut() -> String, now: u64, no: Option<u32>) -> (Vec<FeedRow>, Vec<FeedRow>) {
    let mut web: Vec<FeedRow> = Vec::new();
    let mut joins: Vec<FeedRow> = Vec::new();
    for c in &batch.chats {
        web.push(FeedRow {
            id: next_id(),
            t: now,
            platform: c.platform,
            source: Some(batch.source.clone()),
            no,
            kind: RowKind::Chat,
            nick: clip(&c.nick, 60),
            user: clip(&c.user, 80),
            text: clip(&c.text, 500),
            avatar: https(c.avatar.as_ref()),
            parts: clean_parts(&c.parts),
            paid: c.paid.clone(),
            level: c.level,
            role: c.role,
            team: c.team,
            image: None,
            count: None,
        });
    }
    for e in &batch.events {
        let kind = match e.kind {
            EventKind::Join => RowKind::Join,
            EventKind::Follow => RowKind::Follow,
            EventKind::Share => RowKind::Share,
        };
        let row = FeedRow {
            id: next_id(),
            t: now,
            platform: batch.platform,
            source: Some(batch.source.clone()),
            no,
            kind,
            nick: clip(&e.nick, 60),
            user: clip(&e.user, 80),
            text: String::new(),
            avatar: https(e.avatar.as_ref()),
            parts: None,
            paid: None,
            level: None,
            role: None,
            team: None,
            image: None,
            count: None,
        };
        if kind == RowKind::Join {
            joins.push(row);
        } else {
            web.push(row);
        }
    }
    for g in &batch.gifts {
        web.push(FeedRow {
            id: next_id(),
            t: now,
            platform: batch.platform,
            source: Some(batch.source.clone()),
            no,
            kind: RowKind::Gift,
            nick: clip(&g.nick, 60),
            user: clip(&g.user, 80),
            text: format!("mengirim {}", clip(&g.gift, 60)),
            avatar: https(g.avatar.as_ref()),
            parts: None,
            paid: None,
            level: None,
            role: None,
            team: None,
            image: https(g.image.as_ref()),
            count: Some(g.count),
        });
    }
    (web, joins)
}

#[derive(Default)]
struct Inner {
    rows: Vec<FeedRow>,
    stats: HashMap<String, Stats>,
    status: HashMap<String, StatusPayload>,
    seq: u64,
}

pub struct LiveFeed {
    inner: Mutex<Inner>,
    tx: broadcast::Sender<FeedEvent>,
    sources: RwLock<Vec<Source>>,
    session: String,
}

#[derive(Clone)]
pub struct FeedSnapshot {
    pub rows: Vec<FeedRow>,
    pub stats: HashMap<String, Stats>,
    pub status: Vec<StatusWithNo>,
}

impl LiveFeed {
    pub fn new(sources: Vec<Source>) -> Self {
        let (tx, _) = broadcast::channel(2048);
        let ms = now_ms();
        Self {
            inner: Mutex::new(Inner::default()),
            tx,
            sources: RwLock::new(sources),
            // unique per-session prefix: a long-lived OBS page discards rows whose id it has already seen
            session: format!("{:x}", ms),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<FeedEvent> {
        self.tx.subscribe()
    }

    pub fn set_sources(&self, sources: Vec<Source>) {
        *self.sources.write().unwrap_or_else(|e| e.into_inner()) = sources;
    }

    pub fn snapshot(&self) -> FeedSnapshot {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let sources = self.sources.read().unwrap_or_else(|e| e.into_inner()).clone();
        FeedSnapshot {
            rows: inner.rows.clone(),
            stats: inner.stats.clone(),
            status: Self::status_list(&inner, &sources),
        }
    }

    pub fn stats_of(&self, source: &str) -> Option<Stats> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).stats.get(source).cloned()
    }

    fn status_list(inner: &Inner, sources: &[Source]) -> Vec<StatusWithNo> {
        let state_of = |id: &str| inner.status.get(id).map(|s| s.state);
        sources
            .iter()
            .filter_map(|s| {
                inner.status.get(&s.id).map(|st| StatusWithNo {
                    status: st.clone(),
                    no: source_no(sources, state_of, &s.id),
                })
            })
            .collect()
    }

    /// Number distinguishing multiple busy sources on the same platform.
    fn no_of(&self, source: &str) -> Option<u32> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let sources = self.sources.read().unwrap_or_else(|e| e.into_inner());
        let state_of = |id: &str| inner.status.get(id).map(|s| s.state);
        source_no(&sources, state_of, source)
    }

    fn make_id(inner: &mut Inner, session: &str) -> String {
        inner.seq += 1;
        format!("{session}-{}", inner.seq)
    }

    /// Generate the next unique row id (also used by sample/test rows).
    pub fn next_id(&self) -> String {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        Self::make_id(&mut inner, &self.session)
    }

    pub fn publish_status(&self, status: StatusPayload) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let before = inner.status.get(&status.source).map(|s| s.state);
        let sources = self.sources.read().unwrap_or_else(|e| e.into_inner()).clone();
        let source = status.source.clone();
        // Starting to connect to a new live: comments from the previous live are no longer relevant.
        if status.state == ConnState::Connecting && before != Some(ConnState::Connecting) {
            let statschanged = inner.stats.remove(&source).is_some();
            let _ = statschanged;
            inner.rows.retain(|r| r.source.as_deref() != Some(source.as_str()));
            let _ = self.tx.send(FeedEvent::Clear { source: source.clone() });
        }
        inner.status.insert(source, status);
        let list = Self::status_list(&inner, &sources);
        let _ = self.tx.send(FeedEvent::Status(list));
    }

    pub fn publish_batch(&self, batch: Batch) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let sources = self.sources.read().unwrap_or_else(|e| e.into_inner()).clone();
        let state_of = |id: &str| inner.status.get(id).map(|s| s.state);
        let no = source_no(&sources, state_of, &batch.source);
        if let Some(st) = &batch.stats {
            inner.stats.insert(batch.source.clone(), st.clone());
            let _ = self.tx.send(FeedEvent::Stats {
                source: batch.source.clone(),
                stats: st.clone(),
            });
        }
        if batch.chats.is_empty() && batch.gifts.is_empty() && batch.events.is_empty() {
            return;
        }
        let now = now_ms();
        let session = self.session.clone();
        let seq = &mut inner.seq;
        let mut gen = || {
            *seq += 1;
            format!("{session}-{seq}")
        };
        let (web, joins) = to_rows(&batch, &mut gen, now, no);
        if !web.is_empty() {
            inner.rows.extend(web.iter().cloned());
            if inner.rows.len() > BUFFER_ROWS {
                let cut = inner.rows.len() - BUFFER_ROWS;
                inner.rows.drain(0..cut);
            }
            let _ = self.tx.send(FeedEvent::Rows(web));
        }
        for j in joins {
            let _ = self.tx.send(FeedEvent::Join(j));
        }
    }

    /// Send rows only to currently open pages without storing them (overlay test comments).
    pub fn send_rows(&self, rows: Vec<FeedRow>) {
        if !rows.is_empty() {
            let _ = self.tx.send(FeedEvent::Rows(rows));
        }
    }

    pub fn emit_config(&self, cfg: ObsConfig) {
        let _ = self.tx.send(FeedEvent::Config(cfg));
    }

    pub fn add_join_for_test(&self, row: FeedRow) {
        let _ = self.tx.send(FeedEvent::Join(row));
    }

    pub fn is_empty_source(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(platform: Platform, text: &str) -> ChatItem {
        ChatItem {
            user: "u".into(),
            nick: "N".into(),
            text: text.into(),
            avatar: Some("http://insecure/avatar.png".into()),
            parts: Some(vec![
                ChatPart::Text { v: "hi ".into() },
                ChatPart::Emoji { url: "http://insecure/e.png".into(), alt: "e".into() },
            ]),
            ..ChatItem::new(1, platform)
        }
    }

    #[test]
    fn to_rows_filters_and_clips() {
        let mut seq_n = 0;
        let mut gen = || {
            seq_n += 1;
            format!("s-{seq_n}")
        };
        let batch = Batch {
            source: "tiktok".into(),
            platform: Platform::Tiktok,
            stats: None,
            chats: vec![chat(Platform::Tiktok, &"x".repeat(600))],
            gifts: vec![GiftItem {
                id: 2,
                user: "g".into(),
                nick: "G".into(),
                gift: "Rose".into(),
                count: 3,
                diamonds: 3,
                avatar: None,
                image: Some("https://cdn/rose.png".into()),
            }],
            events: vec![
                EventItem { id: 3, kind: EventKind::Join, user: "j".into(), nick: "J".into(), avatar: None },
                EventItem { id: 4, kind: EventKind::Follow, user: "f".into(), nick: "F".into(), avatar: None },
            ],
        };
        let (web, joins) = to_rows(&batch, &mut gen, 1000, Some(2));
        assert_eq!(web.len(), 3);
        assert_eq!(joins.len(), 1);
        assert_eq!(web[0].kind, RowKind::Chat);
        assert_eq!(web[0].text.chars().count(), 500);
        assert!(web[0].avatar.is_none());
        let parts = web[0].parts.as_ref().unwrap();
        assert_eq!(parts.len(), 1);
        assert!(matches!(parts[0], ChatPart::Text { .. }));
        assert_eq!(web[0].no, Some(2));
        assert_eq!(web[0].source.as_deref(), Some("tiktok"));
        assert_eq!(web[1].kind, RowKind::Follow);
        assert_eq!(web[2].kind, RowKind::Gift);
        assert_eq!(web[2].text, "mengirim Rose");
        assert_eq!(web[2].count, Some(3));
    }

    #[test]
    fn feed_clears_on_new_connecting_and_buffers_rows() {
        let sources = vec![Source { id: "a".into(), platform: Platform::Tiktok, input: String::new() }];
        let feed = LiveFeed::new(sources);
        let mut rx = feed.subscribe();
        let st = |state| StatusPayload {
            source: "a".into(),
            title: None,
            platform: Platform::Tiktok,
            state,
            message: None,
            username: Some("user".into()),
        };
        feed.publish_status(st(ConnState::Connecting));
        feed.publish_status(st(ConnState::Connected));
        let batch = Batch {
            source: "a".into(),
            platform: Platform::Tiktok,
            stats: Some(Stats { viewers: 10, total_viewers: 10, likes: 5 }),
            chats: vec![chat(Platform::Tiktok, "hello")],
            gifts: vec![],
            events: vec![],
        };
        feed.publish_batch(batch.clone());
        assert_eq!(feed.snapshot().rows.len(), 1);
        assert_eq!(feed.snapshot().rows[0].id, format!("{}-1", feed.session));
        assert_eq!(feed.snapshot().rows[0].text, "hello");

        // reconnect: connecting clears rows of this source
        feed.publish_status(st(ConnState::Connecting));
        assert!(feed.snapshot().rows.is_empty());
        let mut saw_clear = false;
        while let Ok(ev) = rx.try_recv() {
            if matches!(ev, FeedEvent::Clear { .. }) {
                saw_clear = true;
            }
        }
        assert!(saw_clear);

        // buffer cap
        let mut inner = feed.inner.lock().unwrap();
        inner.status.insert(
            "a".into(),
            StatusPayload {
                source: "a".into(),
                title: None,
                platform: Platform::Tiktok,
                state: ConnState::Connected,
                message: None,
                username: None,
            },
        );
        drop(inner);
        for i in 0..250 {
            feed.publish_batch(Batch {
                source: "a".into(),
                platform: Platform::Tiktok,
                stats: None,
                chats: vec![chat(Platform::Tiktok, &format!("m{i}"))],
                gifts: vec![],
                events: vec![],
            });
        }
        let snap = feed.snapshot();
        assert_eq!(snap.rows.len(), BUFFER_ROWS);
        assert_eq!(snap.rows.last().unwrap().text, "m249");
    }
}
