//! Live chat connectors and their lifecycle manager.
//!
//! Each connector runs as an independent Tokio task. Publishing goes through the shared `LiveFeed`, which fans out
//! to the native UI, the OBS overlay and the mobile monitor page.

pub mod emoji;
pub mod kick;
pub mod tiktok;
pub mod twitch;
pub mod youtube;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::runtime::Handle;
use tokio::task::JoinHandle;

use crate::feed::LiveFeed;
use crate::model::*;

pub const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/128.0.0.0 Safari/537.36";

/// Map of "platform:channel" -> Source.id so the same live cannot be connected twice.
#[derive(Clone, Default)]
pub struct ActiveRegistry(Arc<Mutex<HashMap<String, String>>>);

impl ActiveRegistry {
    /// Returns false when another source already owns the key.
    pub fn claim(&self, key: &str, source: &str) -> bool {
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        match map.get(key) {
            Some(owner) if owner != source => false,
            _ => {
                map.insert(key.to_string(), source.to_string());
                true
            }
        }
    }

    pub fn release_source(&self, source: &str) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).retain(|_, owner| owner != source);
    }
}

/// Diagnostics text per source, shown in the native diagnostics tab.
#[derive(Clone, Default)]
pub struct DiagStore(Arc<Mutex<HashMap<String, String>>>);

impl DiagStore {
    pub fn set(&self, source: &str, text: impl Into<String>) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).insert(source.to_string(), text.into());
    }

    pub fn get(&self, source: &str) -> String {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).get(source).cloned().unwrap_or_default()
    }
}

#[derive(Clone)]
pub struct Env {
    pub feed: Arc<LiveFeed>,
    pub client: reqwest::Client,
    pub active: ActiveRegistry,
    pub diag: DiagStore,
}

impl Env {
    pub fn status(&self, source: &str, platform: Platform, state: ConnState, message: Option<&str>, username: Option<&str>, title: Option<&str>) {
        self.feed.publish_status(StatusPayload {
            source: source.to_string(),
            title: title.filter(|t| !t.is_empty()).map(str::to_string),
            platform,
            state,
            message: message.filter(|m| !m.is_empty()).map(str::to_string),
            username: username.filter(|u| !u.is_empty()).map(str::to_string),
        });
    }

    pub fn flush(&self, source: &str, platform: Platform, chats: &mut Vec<ChatItem>, gifts: &mut Vec<GiftItem>, events: &mut Vec<EventItem>, stats: &mut Option<Stats>) {
        if chats.is_empty() && gifts.is_empty() && events.is_empty() && stats.is_none() {
            return;
        }
        let batch = Batch {
            source: source.to_string(),
            platform,
            stats: stats.take(),
            chats: std::mem::take(chats),
            gifts: std::mem::take(gifts),
            events: std::mem::take(events),
        };
        self.feed.publish_batch(batch);
    }
}

pub struct Services {
    pub env: Env,
    rt: Handle,
    tasks: Mutex<HashMap<String, JoinHandle<()>>>,
}

impl Services {
    pub fn new(feed: Arc<LiveFeed>, client: reqwest::Client, rt: Handle) -> Arc<Self> {
        Arc::new(Self {
            env: Env {
                feed,
                client,
                active: ActiveRegistry::default(),
                diag: DiagStore::default(),
            },
            rt,
            tasks: Mutex::new(HashMap::new()),
        })
    }

    pub fn connect(self: &Arc<Self>, id: &str, platform: Platform, input: &str) {
        self.abort(id);
        self.env.active.release_source(id);
        let env = self.env.clone();
        let source = id.to_string();
        let input = input.to_string();
        let handle = self.rt.spawn(async move {
            match platform {
                Platform::Tiktok => tiktok::run(env, source, input).await,
                Platform::Youtube => youtube::run(env, source, input).await,
                Platform::Twitch => twitch::run(env, source, input).await,
                Platform::Kick => kick::run(env, source, input).await,
            }
        });
        self.tasks.lock().unwrap_or_else(|e| e.into_inner()).insert(id.to_string(), handle);
    }

    pub fn disconnect(&self, id: &str, platform: Platform) {
        self.abort(id);
        self.env.active.release_source(id);
        self.env.status(id, platform, ConnState::Idle, None, None, None);
    }

    pub fn is_running(&self, id: &str) -> bool {
        self.tasks.lock().unwrap_or_else(|e| e.into_inner()).get(id).map(|h| !h.is_finished()).unwrap_or(false)
    }

    fn abort(&self, id: &str) {
        if let Some(handle) = self.tasks.lock().unwrap_or_else(|e| e.into_inner()).remove(id) {
            handle.abort();
        }
    }

    /// Disconnect every task (used when a source is removed).
    pub fn stop_all(&self) {
        let handles: Vec<JoinHandle<()>> = self.tasks.lock().unwrap_or_else(|e| e.into_inner()).drain().map(|(_, h)| h).collect();
        for h in handles {
            h.abort();
        }
        self.env.active.release_source("");
    }
}

/// Exponential backoff shared by the connectors: 2s, 4s, 8s ... capped at `max_ms`.
pub fn backoff_ms(attempts: u32, initial_ms: u64, max_ms: u64) -> u64 {
    let shift = attempts.saturating_sub(1).min(20);
    initial_ms.saturating_mul(1u64 << shift).min(max_ms)
}

/// Extract `name` from inputs like `https://www.twitch.tv/name`, `@name`, `name`.
pub fn host_path<'a>(input: &'a str, hosts: &[&str]) -> Option<&'a str> {
    let lower = input.to_ascii_lowercase();
    for host in hosts {
        if let Some(pos) = lower.find(host) {
            let rest = &input[pos + host.len()..];
            let rest = rest.trim_start_matches('/');
            return Some(rest);
        }
    }
    None
}

/// Sleep helper so connectors can be aborted promptly (abort cancels the future anyway).
pub async fn pause(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await;
}
