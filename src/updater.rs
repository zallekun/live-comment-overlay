//! Update check against the official GitHub Releases (manual download only).
//!
//! The original Electron app can download and launch its NSIS installer. The native port deliberately stops at
//! checking and showing release notes: the user opens the release page and downloads the new build manually.

use std::cmp::Ordering;
use std::time::Duration;

use eframe::egui::Context;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

pub const RELEASES_URL: &str = "https://github.com/MasAjie12/live-comment-overlay/releases";
const API: &str = "https://api.github.com/repos/MasAjie12/live-comment-overlay/releases/latest";
const UA: &str = "live-comment-overlay-updater";
const TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateStatus {
    Idle,
    Checking,
    Latest,
    Available,
    Error,
}

#[derive(Clone, Debug)]
pub struct UpdateState {
    pub status: UpdateStatus,
    pub current: &'static str,
    pub latest: Option<String>,
    pub notes: String,
    pub published_at: Option<String>,
    pub message: Option<String>,
}

impl Default for UpdateState {
    fn default() -> Self {
        Self {
            status: UpdateStatus::Idle,
            current: crate::web::VERSION,
            latest: None,
            notes: String::new(),
            published_at: None,
            message: None,
        }
    }
}

impl UpdateState {
    /// Status line shown on the Pembaruan page.
    pub fn text(&self) -> String {
        if let Some(message) = &self.message {
            return message.clone();
        }
        match self.status {
            UpdateStatus::Idle => "Belum diperiksa.".into(),
            UpdateStatus::Checking => "Memeriksa versi terbaru…".into(),
            UpdateStatus::Latest => "Aplikasi ini sudah versi terbaru.".into(),
            UpdateStatus::Available => match &self.latest {
                Some(latest) => format!("Versi {latest} tersedia. Unduh manual dari halaman rilis."),
                None => "Versi baru tersedia. Unduh manual dari halaman rilis.".into(),
            },
            UpdateStatus::Error => "Gagal memeriksa pembaruan.".into(),
        }
    }
}

pub struct Updater {
    client: reqwest::Client,
    rt: tokio::runtime::Handle,
    tx: UnboundedSender<UpdateState>,
    rx: UnboundedReceiver<UpdateState>,
    state: UpdateState,
}

impl Updater {
    pub fn new(client: reqwest::Client, rt: tokio::runtime::Handle) -> Self {
        let (tx, rx) = unbounded_channel();
        Self {
            client,
            rt,
            tx,
            rx,
            state: UpdateState::default(),
        }
    }

    pub fn state(&self) -> &UpdateState {
        &self.state
    }

    /// Collect a finished check. Returns `true` when the state changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(state) = self.rx.try_recv() {
            self.state = state;
            changed = true;
        }
        changed
    }

    /// Start one check in the background. Ignored while another check is still running.
    pub fn check(&mut self, ctx: &Context) {
        if self.state.status == UpdateStatus::Checking {
            return;
        }
        self.state = UpdateState {
            status: UpdateStatus::Checking,
            ..UpdateState::default()
        };
        ctx.request_repaint();
        let client = self.client.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        self.rt.spawn(async move {
            let state = check_latest(&client).await;
            let _ = tx.send(state);
            ctx.request_repaint();
        });
    }
}

async fn check_latest(client: &reqwest::Client) -> UpdateState {
    let res = client
        .get(API)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .header(reqwest::header::USER_AGENT, UA)
        .timeout(TIMEOUT)
        .send()
        .await;
    let res = match res {
        Ok(r) => r,
        Err(e) => {
            let message = if e.is_timeout() || e.is_connect() {
                "Tidak ada koneksi internet.".to_string()
            } else {
                format!("Gagal memeriksa pembaruan: {e}")
            };
            return error_state(message);
        }
    };
    let status = res.status();
    if status.as_u16() == 403 || status.as_u16() == 429 {
        return error_state("GitHub sedang membatasi permintaan. Coba lagi nanti.".into());
    }
    if status.as_u16() == 404 {
        return UpdateState {
            status: UpdateStatus::Latest,
            ..UpdateState::default()
        };
    }
    if !status.is_success() {
        return error_state(format!("GitHub tidak bisa diperiksa (HTTP {}).", status.as_u16()));
    }
    match res.text().await {
        Ok(body) => parse_release(&body),
        Err(_) => error_state("Jawaban GitHub tidak bisa dibaca.".into()),
    }
}

fn error_state(message: String) -> UpdateState {
    UpdateState {
        status: UpdateStatus::Error,
        message: Some(message.chars().take(200).collect()),
        ..UpdateState::default()
    }
}

fn parse_release(body: &str) -> UpdateState {
    let Ok(release) = serde_json::from_str::<serde_json::Value>(body) else {
        return error_state("Jawaban GitHub tidak bisa dibaca.".into());
    };
    let raw = release.get("tag_name").and_then(|v| v.as_str()).unwrap_or("");
    let latest = raw.strip_prefix('v').unwrap_or(raw).to_string();
    let notes: String = release
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .chars()
        .take(20_000)
        .collect::<String>()
        .trim()
        .to_string();
    let published_at = release
        .get("published_at")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let status = match compare_versions(&latest, crate::web::VERSION) {
        Ok(Ordering::Greater) => UpdateStatus::Available,
        Ok(_) => UpdateStatus::Latest,
        Err(e) => return error_state(e),
    };
    UpdateState {
        status,
        latest: Some(latest),
        notes,
        published_at,
        ..UpdateState::default()
    }
}

/// Compare semantic versions `X.Y.Z` (an optional leading `v` is accepted), like the upstream updater.
pub fn compare_versions(a: &str, b: &str) -> Result<Ordering, String> {
    fn parse(v: &str) -> Option<[u64; 3]> {
        let v = v.strip_prefix('v').unwrap_or(v);
        let mut parts = v.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next()?.parse().ok()?;
        let patch = parts.next()?.parse().ok()?;
        if parts.next().is_some() {
            return None;
        }
        Some([major, minor, patch])
    }
    let bad = |v: &str| format!("Format versi tidak dikenali: {}", v.chars().take(30).collect::<String>());
    let x = parse(a).ok_or_else(|| bad(a))?;
    let y = parse(b).ok_or_else(|| bad(b))?;
    Ok(x.cmp(&y))
}

fn strip_html_comments(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 4..];
        match after.find("-->") {
            Some(end) => rest = &after[end + 3..],
            None => {
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

fn strip_bold(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(start) = rest.find("**") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        match after.find("**") {
            Some(end) => {
                out.push_str(&after[..end]);
                rest = &after[end + 2..];
            }
            None => {
                out.push_str("**");
                rest = after;
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Release notes (Markdown) as tidy plain text, mirroring `plainNotes` upstream.
pub fn plain_notes(md: &str) -> String {
    let cleaned = strip_html_comments(md);
    let lines: Vec<String> = cleaned
        .lines()
        .map(|line| {
            let mut t = line;
            if t.starts_with('#') {
                t = t.trim_start_matches('#').trim_start();
            }
            let bullet = t.starts_with("* ") || t.starts_with("- ");
            if let Some(rest) = t.strip_prefix("* ").or_else(|| t.strip_prefix("- ")) {
                t = rest;
            }
            let t = strip_bold(t);
            if bullet { format!("• {t}") } else { t }
        })
        .filter(|line| !line.trim().is_empty())
        .collect();
    lines.join("\n").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_numerically() {
        assert_eq!(compare_versions("v1.3.0", "1.3.0").unwrap(), Ordering::Equal);
        assert_eq!(compare_versions("1.4.0", "1.3.9").unwrap(), Ordering::Greater);
        assert_eq!(compare_versions("1.10.0", "1.9.9").unwrap(), Ordering::Greater);
        assert_eq!(compare_versions("1.2.9", "1.3.0").unwrap(), Ordering::Less);
        assert!(compare_versions("1.3", "1.3.0").is_err());
        assert!(compare_versions("1.3.0-beta", "1.3.0").is_err());
    }

    #[test]
    fn release_json_marks_newer_version_available() {
        let st = parse_release(
            r###"{"tag_name":"v9.9.9","body":"## Baru\n- **Foto profil** asli\n<!-- internal -->","published_at":"2026-12-30T00:00:00Z"}"###,
        );
        assert_eq!(st.status, UpdateStatus::Available);
        assert_eq!(st.latest.as_deref(), Some("9.9.9"));
        assert!(st.text().contains("9.9.9"));
        assert_eq!(st.published_at.as_deref(), Some("2026-12-30T00:00:00Z"));

        let same = parse_release(r#"{"tag_name":"v1.3.0","body":"catatan"}"#);
        assert_eq!(same.status, UpdateStatus::Latest);
        assert_eq!(same.text(), "Aplikasi ini sudah versi terbaru.");

        let broken = parse_release(r#"{"tag_name":"bukan-versi"}"#);
        assert_eq!(broken.status, UpdateStatus::Error);
    }

    #[test]
    fn notes_become_plain_text() {
        let out = plain_notes("## Baru\n- **Foto profil** asli\n* Kedua\n<!-- sembunyi -->\nteks **tebal** biasa");
        assert_eq!(out, "Baru\n• Foto profil asli\n• Kedua\nteks tebal biasa");
        assert_eq!(plain_notes("  <!-- hanya komentar -->  "), "");
    }
}
