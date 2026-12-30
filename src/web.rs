//! Local HTTP + Server-Sent Events servers for the OBS overlay (`/overlay`, localhost) and the phone monitor page
//! (`/`, LAN). A faithful port of `src/main/webServer.ts`: same ports, paths, auth rules, headers, CSP and SSE protocol.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, mpsc, watch};
use tokio::task::JoinHandle;

use crate::feed::{FeedEvent, LiveFeed};
use crate::model::{ObsConfig, ServerInfo};
use crate::settings::SettingsStore;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const PORT_TRIES: u16 = 10;
const MAX_CLIENTS: usize = 12;
const PING_MS: u64 = 15_000;

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src https: data:; connect-src 'self'; base-uri 'none'; form-action 'none'";

const OVERLAY_HTML: &str = include_str!("../assets/web/overlay.html");
const MOBILE_HTML: &str = include_str!("../assets/web/mobile.html");

fn asset(name: &str) -> Option<(&'static str, &'static str)> {
    // Only `[a-z.]+` names are accepted, and only the embedded web assets can be served.
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_lowercase() || c == '.') {
        return None;
    }
    Some(match name {
        "badges.css" => ("text/css", include_str!("../assets/web/badges.css")),
        "feed.css" => ("text/css", include_str!("../assets/web/feed.css")),
        "feed.js" => ("text/javascript", include_str!("../assets/web/feed.js")),
        "stream.js" => ("text/javascript", include_str!("../assets/web/stream.js")),
        "overlay.css" => ("text/css", include_str!("../assets/web/overlay.css")),
        "overlay.js" => ("text/javascript", include_str!("../assets/web/overlay.js")),
        "mobile.css" => ("text/css", include_str!("../assets/web/mobile.css")),
        "mobile.js" => ("text/javascript", include_str!("../assets/web/mobile.js")),
        _ => return None,
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    Local,
    Lan,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Overlay,
    Mobile,
}

#[derive(Clone, Copy)]
pub struct ServerOpts {
    pub scope: Scope,
    pub port: u16,
    pub path: &'static str,
    pub page: Page,
}

static NEXT_CLIENT_ID: AtomicU64 = AtomicU64::new(1);

/// Constant-time string comparison for tokens.
pub fn safe_equal(a: &str, b: &str) -> bool {
    let (x, y) = (a.as_bytes(), b.as_bytes());
    if x.len() != y.len() {
        return false;
    }
    let mut diff = 0u8;
    for i in 0..x.len() {
        diff |= x[i] ^ y[i];
    }
    diff == 0
}

/// Loopback, 10/8, 172.16/12, 192.168/16, link-local, and CGNAT (100.64/10).
pub fn is_private_ip(addr: &str) -> bool {
    let ip = addr.strip_prefix("::ffff:").unwrap_or(addr);
    if ip == "::1" {
        return true;
    }
    let parts: Vec<u16> = ip.split('.').filter_map(|p| p.parse::<u16>().ok()).collect();
    if parts.len() != 4 || parts.iter().any(|n| *n > 255) {
        return false;
    }
    let (a, b) = (parts[0], parts[1]);
    a == 127
        || a == 10
        || (a == 192 && b == 168)
        || (a == 172 && (16..=31).contains(&b))
        || (a == 169 && b == 254)
        || (a == 100 && (64..=127).contains(&b))
}

/// IPv4 addresses of this computer on the local network. Virtual adapters (Hyper-V, WSL, VPN) go last.
pub fn lan_addresses() -> Vec<String> {
    let mut found: Vec<(u8, String)> = Vec::new();
    let Ok(ifaces) = if_addrs::get_if_addrs() else {
        return Vec::new();
    };
    for iface in ifaces {
        let if_addrs::IfAddr::V4(v4) = iface.addr else { continue };
        let ip = v4.ip;
        if ip.is_loopback() || ip.is_link_local() || !is_private_ip(&ip.to_string()) {
            continue;
        }
        let name = iface.name.to_lowercase();
        let virtual_nic = ["vethernet", "virtual", "vmware", "vbox", "hyper-v", "wsl", "docker", "tailscale", "zerotier", "hamachi", "vpn", "tun", "tap"]
            .iter()
            .any(|k| name.contains(k));
        let rank = (if virtual_nic { 10 } else { 0 }) + if ip.octets()[0] == 192 && ip.octets()[1] == 168 { 0 } else { 1 };
        found.push((rank, ip.to_string()));
    }
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, ip)| ip).collect()
}

fn strip_port(host: &str) -> &str {
    match host.rsplit_once(':') {
        Some((h, p)) if !h.is_empty() && !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => h,
        _ => host,
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
                match hex {
                    Some(b) => {
                        out.push(b);
                        i += 3;
                    }
                    None => {
                        out.push(bytes[i]);
                        i += 1;
                    }
                }
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_query(query: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        map.entry(percent_decode(k)).or_insert_with(|| percent_decode(v));
    }
    map
}

pub fn sse_frame(event: &str, data: &str) -> String {
    format!("event: {event}\ndata: {data}\n\n")
}

/// Serialise a feed event for SSE. Returns `(event_name, json)`; `None` for events that are not sent to pages.
pub fn event_payload(ev: &FeedEvent) -> Option<(&'static str, String)> {
    match ev {
        FeedEvent::Rows(rows) => Some(("rows", serde_json::to_string(rows).ok()?)),
        FeedEvent::Join(_) => None,
        FeedEvent::Config(cfg) => Some(("config", serde_json::to_string(cfg).ok()?)),
        FeedEvent::Stats { source, stats } => Some(("stats", json!({ "source": source, "stats": stats }).to_string())),
        FeedEvent::Status(list) => Some(("status", serde_json::to_string(list).ok()?)),
        FeedEvent::Clear { source } => Some(("clear", json!({ "source": source }).to_string())),
    }
}

struct Running {
    stop_tx: watch::Sender<bool>,
    accept_task: JoinHandle<()>,
    pump_task: JoinHandle<()>,
    ping_task: JoinHandle<()>,
    clients: Arc<Mutex<HashMap<u64, mpsc::Sender<Arc<str>>>>>,
}

struct State {
    running: Option<Running>,
    port: u16,
    error: Option<String>,
    clients: Arc<AtomicUsize>,
}

struct ConnCtx {
    opts: ServerOpts,
    feed: Arc<LiveFeed>,
    store: Arc<SettingsStore>,
    clients: Arc<Mutex<HashMap<u64, mpsc::Sender<Arc<str>>>>>,
    client_count: Arc<AtomicUsize>,
    stop_rx: watch::Receiver<bool>,
}

pub struct WebServer {
    opts: ServerOpts,
    feed: Arc<LiveFeed>,
    store: Arc<SettingsStore>,
    state: Mutex<State>,
}

impl WebServer {
    pub fn new(opts: ServerOpts, feed: Arc<LiveFeed>, store: Arc<SettingsStore>) -> Self {
        Self {
            opts,
            feed,
            store,
            state: Mutex::new(State {
                running: None,
                port: 0,
                error: None,
                clients: Arc::new(AtomicUsize::new(0)),
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn token(&self) -> String {
        let s = self.store.get();
        match self.opts.page {
            Page::Overlay => s.overlay_token.unwrap_or_default(),
            Page::Mobile => s.mobile_token.unwrap_or_default(),
        }
    }

    /// Turn the server on or off. Safe to call repeatedly from the UI thread.
    pub async fn apply(&self, enabled: bool) {
        if enabled {
            self.start().await;
        } else {
            self.stop();
        }
    }

    async fn start(&self) {
        {
            let st = self.lock();
            if st.running.is_some() {
                return;
            }
        }
        let host = match self.opts.scope {
            Scope::Local => "127.0.0.1",
            Scope::Lan => "0.0.0.0",
        };
        let base = self.opts.port;
        let mut listener: Option<(TcpListener, u16)> = None;
        let mut fatal: Option<String> = None;
        for p in base..base.saturating_add(PORT_TRIES) {
            match TcpListener::bind((host, p)).await {
                Ok(l) => {
                    listener = Some((l, p));
                    break;
                }
                Err(e) => {
                    let addr_taken = e.kind() == std::io::ErrorKind::AddrInUse || e.kind() == std::io::ErrorKind::PermissionDenied;
                    if !addr_taken {
                        // Windows reports reserved Hyper-V port ranges as WSAEACCES (10013).
                        let reserved = e.raw_os_error() == Some(10013) || e.raw_os_error() == Some(10048);
                        if !reserved {
                            fatal = Some(format!("Server gagal dijalankan: {}", e.to_string().chars().take(100).collect::<String>()));
                            break;
                        }
                    }
                }
            }
        }
        let Some((listener, port)) = listener else {
            let mut st = self.lock();
            st.error = Some(fatal.unwrap_or_else(|| format!("Port {base}-{} sedang dipakai program lain.", base + PORT_TRIES - 1)));
            return;
        };

        let clients: Arc<Mutex<HashMap<u64, mpsc::Sender<Arc<str>>>>> = Arc::new(Mutex::new(HashMap::new()));
        let client_count = Arc::new(AtomicUsize::new(0));
        let (stop_tx, stop_rx) = watch::channel(false);
        let ctx = Arc::new(ConnCtx {
            opts: self.opts,
            feed: self.feed.clone(),
            store: self.store.clone(),
            clients: clients.clone(),
            client_count: client_count.clone(),
            stop_rx: stop_rx.clone(),
        });

        // Accept loop
        let accept_stop = stop_rx.clone();
        let accept_ctx = ctx.clone();
        let accept_task = tokio::spawn(async move {
            let mut stop = accept_stop;
            loop {
                tokio::select! {
                    _ = stop.changed() => break,
                    res = listener.accept() => {
                        match res {
                            Ok((stream, _addr)) => {
                                let c = accept_ctx.clone();
                                tokio::spawn(async move { handle_conn(stream, c).await });
                            }
                            Err(_) => {
                                tokio::time::sleep(Duration::from_millis(50)).await;
                            }
                        }
                    }
                }
            }
        });

        // Feed pump: serialises each event once and fans out to every connected page.
        let pump_feed = self.feed.clone();
        let pump_clients = clients.clone();
        let pump_stop = stop_rx.clone();
        let page = self.opts.page;
        let pump_task = tokio::spawn(async move {
            let mut rx = pump_feed.subscribe();
            let mut stop = pump_stop;
            loop {
                tokio::select! {
                    _ = stop.changed() => break,
                    ev = rx.recv() => {
                        let ev = match ev {
                            Ok(ev) => ev,
                            Err(broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(broadcast::error::RecvError::Closed) => break,
                        };
                        if matches!(ev, FeedEvent::Config(_)) && page != Page::Overlay {
                            continue;
                        }
                        let Some((name, data)) = event_payload(&ev) else { continue };
                        let frame: Arc<str> = Arc::from(sse_frame(name, &data));
                        let mut map = pump_clients.lock().unwrap_or_else(|e| e.into_inner());
                        map.retain(|_id, tx| match tx.try_send(frame.clone()) {
                            Ok(()) => true,
                            Err(mpsc::error::TrySendError::Full(_)) => true, // slow page: skip this event, keep the page
                            Err(mpsc::error::TrySendError::Closed(_)) => false,
                        });
                    }
                }
            }
        });

        // Keep-alive ping every 15 s
        let ping_clients = clients.clone();
        let ping_stop = stop_rx.clone();
        let ping_task = tokio::spawn(async move {
            let frame: Arc<str> = Arc::from(sse_frame("ping", "1"));
            let mut stop = ping_stop;
            let mut tick = tokio::time::interval(Duration::from_millis(PING_MS));
            tick.tick().await;
            loop {
                tokio::select! {
                    _ = stop.changed() => break,
                    _ = tick.tick() => {
                        let map = ping_clients.lock().unwrap_or_else(|e| e.into_inner());
                        for tx in map.values() {
                            let _ = tx.try_send(frame.clone());
                        }
                    }
                }
            }
        });

        let mut st = self.lock();
        st.running = Some(Running {
            stop_tx,
            accept_task,
            pump_task,
            ping_task,
            clients,
        });
        st.port = port;
        st.error = None;
        st.clients = client_count;
    }

    fn stop(&self) {
        let mut st = self.lock();
        let running = st.running.take();
        st.port = 0;
        st.error = None;
        if let Some(r) = running {
            let _ = r.stop_tx.send(true);
            r.accept_task.abort();
            r.pump_task.abort();
            r.ping_task.abort();
            r.clients.lock().unwrap_or_else(|e| e.into_inner()).clear();
            st.clients.store(0, Ordering::SeqCst);
        }
    }

    /// Close every currently open page (e.g. after resetting the mobile token).
    pub fn kick(&self) {
        let st = self.lock();
        if let Some(r) = &st.running {
            r.clients.lock().unwrap_or_else(|e| e.into_inner()).clear();
        }
    }

    pub fn status(&self) -> ServerInfo {
        let st = self.lock();
        if st.running.is_none() {
            return ServerInfo {
                enabled: false,
                urls: Vec::new(),
                clients: 0,
                error: st.error.clone(),
            };
        }
        let hosts: Vec<String> = match self.opts.scope {
            Scope::Local => vec!["127.0.0.1".to_string()],
            Scope::Lan => lan_addresses(),
        };
        let token = self.token();
        let urls = hosts
            .iter()
            .map(|h| format!("http://{h}:{}{}?token={}", st.port, self.opts.path, token))
            .collect::<Vec<_>>();
        let error = st.error.clone().or_else(|| {
            if hosts.is_empty() {
                Some("Komputer ini belum terhubung ke jaringan WiFi atau LAN.".to_string())
            } else {
                None
            }
        });
        ServerInfo {
            enabled: true,
            urls,
            clients: st.clients.load(Ordering::SeqCst),
            error,
        }
    }

    pub fn port(&self) -> u16 {
        self.lock().port
    }
}

impl Drop for WebServer {
    fn drop(&mut self) {
        self.stop();
    }
}

async fn respond(stream: &mut TcpStream, code: u16, content_type: &str, body: &str) {
    let reason = match code {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: {content_type}; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: {CSP}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(body.as_bytes()).await;
    let _ = stream.shutdown().await;
}

async fn handle_conn(mut stream: TcpStream, ctx: Arc<ConnCtx>) {
    let _ = stream.set_nodelay(true);
    let remote = stream.peer_addr().map(|a| a.ip().to_string()).unwrap_or_default();

    // Read request head (bounded).
    let mut buf: Vec<u8> = Vec::with_capacity(2048);
    let mut tmp = [0u8; 2048];
    loop {
        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
        if buf.len() > 32 * 1024 {
            respond(&mut stream, 400, "text/plain", "Bad request").await;
            return;
        }
        match tokio::time::timeout(Duration::from_secs(10), stream.read(&mut tmp)).await {
            Ok(Ok(n)) if n > 0 => buf.extend_from_slice(&tmp[..n]),
            _ => return,
        }
    }
    let head = String::from_utf8_lossy(&buf);
    let mut lines = head.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split(' ');
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("/");
    let mut host = String::new();
    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("host") {
                host = v.trim().to_string();
            }
        }
    }

    // Only private network clients, and Host must be a local address (prevents DNS rebinding).
    let host_only = strip_port(&host);
    let host_ok = host_only == "localhost"
        || match ctx.opts.scope {
            Scope::Local => host_only == "127.0.0.1",
            Scope::Lan => is_private_ip(host_only),
        };
    if !is_private_ip(&remote) || !host_ok {
        return respond(&mut stream, 403, "text/plain", "Forbidden").await;
    }
    if method != "GET" {
        return respond(&mut stream, 405, "text/plain", "Method not allowed").await;
    }

    let (raw_path, query) = target.split_once('?').unwrap_or((target, ""));
    let path = raw_path.to_string();

    // Assets carry no data, so they need no token.
    if let Some(name) = path.strip_prefix("/assets/") {
        if let Some((ctype, body)) = asset(name) {
            return respond(&mut stream, 200, ctype, body).await;
        }
        // fall through: unknown asset → 404 below (unless path collides with page path, which it cannot)
    }

    if path != ctx.opts.path && path != "/events" {
        return respond(&mut stream, 404, "text/plain", "Not found").await;
    }

    let token = parse_query(query).get("token").cloned().unwrap_or_default();
    let expected = {
        let s = ctx.store.get();
        match ctx.opts.page {
            Page::Overlay => s.overlay_token.clone().unwrap_or_default(),
            Page::Mobile => s.mobile_token.clone().unwrap_or_default(),
        }
    };
    if !safe_equal(&token, &expected) {
        return respond(
            &mut stream,
            403,
            "text/plain",
            "Kode di alamat ini salah atau sudah diganti. Ambil alamat terbaru dari Pengaturan aplikasi.",
        )
        .await;
    }

    if path == ctx.opts.path {
        let html = match ctx.opts.page {
            Page::Overlay => OVERLAY_HTML,
            Page::Mobile => MOBILE_HTML,
        };
        return respond(&mut stream, 200, "text/html", html).await;
    }

    // ----- /events : Server-Sent Events -----
    let mut cur = ctx.client_count.load(Ordering::SeqCst);
    loop {
        if cur >= MAX_CLIENTS {
            return respond(&mut stream, 503, "text/plain", "Terlalu banyak halaman terbuka.").await;
        }
        match ctx.client_count.compare_exchange(cur, cur + 1, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => break,
            Err(c) => cur = c,
        }
    }

    let snap = ctx.feed.snapshot();
    let mut init = json!({
        "version": VERSION,
        "rows": snap.rows,
        "stats": snap.stats,
        "status": snap.status,
    });
    if ctx.opts.page == Page::Overlay {
        let cfg: ObsConfig = ctx.store.get().obs;
        if let Some(obj) = init.as_object_mut() {
            obj.insert("config".into(), serde_json::to_value(cfg).unwrap_or(Value::Null));
        }
    }
    let init_frame = format!("retry: 2000\n{}", sse_frame("init", &init.to_string()));

    let (mut reader, mut writer) = stream.into_split();
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-store\r\nConnection: keep-alive\r\nX-Content-Type-Options: nosniff\r\n\r\n";
    if writer.write_all(head.as_bytes()).await.is_err() {
        ctx.client_count.fetch_sub(1, Ordering::SeqCst);
        return;
    }

    let (tx, mut rx) = mpsc::channel::<Arc<str>>(1024);
    let id = NEXT_CLIENT_ID.fetch_add(1, Ordering::Relaxed);
    ctx.clients.lock().unwrap_or_else(|e| e.into_inner()).insert(id, tx);

    let clients = ctx.clients.clone();
    let counter = ctx.client_count.clone();
    let mut stop = ctx.stop_rx.clone();
    tokio::spawn(async move {
        let ok = writer.write_all(init_frame.as_bytes()).await.is_ok();
        if ok {
            loop {
                tokio::select! {
                    _ = stop.changed() => break,
                    msg = rx.recv() => match msg {
                        Some(frame) => {
                            if writer.write_all(frame.as_bytes()).await.is_err() {
                                break;
                            }
                        }
                        None => break,
                    }
                }
            }
        }
        let _ = writer.shutdown().await;
        drop(reader);
        clients.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
        counter.fetch_sub(1, Ordering::SeqCst);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{FeedRow, Platform, RowKind};

    #[test]
    fn private_ip_rules() {
        assert!(is_private_ip("127.0.0.1"));
        assert!(is_private_ip("::ffff:192.168.1.20"));
        assert!(is_private_ip("10.1.2.3"));
        assert!(is_private_ip("172.16.0.1"));
        assert!(is_private_ip("172.31.255.255"));
        assert!(!is_private_ip("172.32.0.1"));
        assert!(is_private_ip("100.64.0.1"));
        assert!(!is_private_ip("8.8.8.8"));
        assert!(!is_private_ip("localhost"));
        assert!(!is_private_ip("192.168.1"));
    }

    #[test]
    fn tokens_compare_constant_time() {
        assert!(safe_equal("abc", "abc"));
        assert!(!safe_equal("abc", "abd"));
        assert!(!safe_equal("abc", "abcd"));
    }

    #[test]
    fn query_and_host_parsing() {
        let q = parse_query("token=abc123&x=a%20b");
        assert_eq!(q.get("token").map(String::as_str), Some("abc123"));
        assert_eq!(q.get("x").map(String::as_str), Some("a b"));
        assert_eq!(strip_port("127.0.0.1:38457"), "127.0.0.1");
        assert_eq!(strip_port("localhost"), "localhost");
        assert_eq!(strip_port("192.168.1.9:80"), "192.168.1.9");
    }

    #[test]
    fn assets_are_restricted() {
        assert!(asset("feed.js").is_some());
        assert!(asset("overlay.css").is_some());
        assert!(asset("feed.d.ts").is_none());
        assert!(asset("../Cargo.toml").is_none());
        assert!(asset("Feed.js").is_none());
    }

    #[test]
    fn event_payloads_match_protocol() {
        let row = FeedRow {
            id: "s-1".into(),
            t: 1,
            platform: Platform::Twitch,
            source: Some("tw".into()),
            no: Some(1),
            kind: RowKind::Chat,
            nick: "A".into(),
            user: "a".into(),
            text: "hi".into(),
            avatar: None,
            parts: None,
            paid: None,
            level: None,
            role: None,
            team: None,
            image: None,
            count: None,
        };
        assert!(matches!(event_payload(&FeedEvent::Rows(vec![row])), Some(("rows", _))));
        assert!(event_payload(&FeedEvent::Join(FeedRow {
            id: "s-2".into(),
            t: 1,
            platform: Platform::Twitch,
            source: None,
            no: None,
            kind: RowKind::Join,
            nick: "A".into(),
            user: "a".into(),
            text: String::new(),
            avatar: None,
            parts: None,
            paid: None,
            level: None,
            role: None,
            team: None,
            image: None,
            count: None,
        }))
        .is_none());
        let (name, data) = event_payload(&FeedEvent::Clear { source: "tw".into() }).unwrap();
        assert_eq!(name, "clear");
        assert_eq!(data, r#"{"source":"tw"}"#);
    }
}
