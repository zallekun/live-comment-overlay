//! Update check and in-app installer against GitHub Releases.
//!
//! Downloads the release asset for this OS (Windows setup exe, Linux .deb/.tar.gz), then launches the
//! installer and restarts the app. Falls back to the release page when the asset is missing or install fails.

use std::cmp::Ordering;
use std::io::Write;
use std::path::Path;
use std::time::Duration;

use eframe::egui::Context;
use futures_util::StreamExt;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

pub const RELEASES_URL: &str = "https://github.com/zallekun/live-comment-overlay/releases";
const API: &str = "https://api.github.com/repos/zallekun/live-comment-overlay/releases/latest";
const UA: &str = "live-comment-overlay-updater";
const TIMEOUT: Duration = Duration::from_secs(20);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);
const ASSET_WIN: &str = "live-comment-overlay-windows-x86_64-setup.exe";
const ASSET_LINUX_TAR: &str = "live-comment-overlay-linux-x86_64.tar.gz";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateStatus {
    Idle,
    Checking,
    Latest,
    Available,
    Downloading,
    Installing,
    Restarting,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AssetKind {
    WindowsSetup,
    LinuxDeb,
    LinuxTar,
}

#[derive(Clone, Debug)]
pub struct UpdateState {
    pub status: UpdateStatus,
    pub current: &'static str,
    pub latest: Option<String>,
    pub notes: String,
    pub published_at: Option<String>,
    pub message: Option<String>,
    pub asset_url: Option<String>,
    pub asset_name: Option<String>,
    pub progress: Option<(u64, u64)>,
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
            asset_url: None,
            asset_name: None,
            progress: None,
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
                Some(latest) => format!("Versi {latest} tersedia."),
                None => "Versi baru tersedia.".into(),
            },
            UpdateStatus::Downloading => match self.progress {
                Some((got, total)) if total > 0 => format!("Mengunduh pembaruan… {}%", got.saturating_mul(100) / total),
                Some((got, _)) if got > 0 => format!("Mengunduh pembaruan… {} KB", got / 1024),
                _ => "Mengunduh pembaruan…".into(),
            },
            UpdateStatus::Installing => "Memasang pembaruan…".into(),
            UpdateStatus::Restarting => "Pembaruan terpasang. Aplikasi akan dijalankan ulang…".into(),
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

    /// Start one check in the background. Ignored while another job is running.
    pub fn check(&mut self, ctx: &Context) {
        if matches!(
            self.state.status,
            UpdateStatus::Checking | UpdateStatus::Downloading | UpdateStatus::Installing | UpdateStatus::Restarting
        ) {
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

    /// Download and install the available update, then restart (app exits on `Restarting`).
    pub fn install(&mut self, ctx: &Context) {
        if self.state.status != UpdateStatus::Available {
            return;
        }
        let (Some(url), Some(name)) = (self.state.asset_url.clone(), self.state.asset_name.clone()) else {
            self.state.status = UpdateStatus::Error;
            self.state.message = Some("Aset pembaruan untuk sistem ini tidak tersedia. Buka halaman rilis.".into());
            ctx.request_repaint();
            return;
        };
        let base = self.state.clone();
        self.state.status = UpdateStatus::Downloading;
        self.state.message = None;
        self.state.progress = Some((0, 0));
        ctx.request_repaint();
        let client = self.client.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        self.rt.spawn(async move {
            let state = install_latest(&client, &base, &url, &name, &tx, &ctx).await;
            let _ = tx.send(state);
            ctx.request_repaint();
        });
    }
}

fn asset_kind() -> AssetKind {
    #[cfg(target_os = "windows")]
    {
        AssetKind::WindowsSetup
    }
    #[cfg(target_os = "linux")]
    {
        let system = std::env::current_exe()
            .ok()
            .map(|p| p.to_string_lossy().starts_with("/usr/"))
            .unwrap_or(false);
        if system { AssetKind::LinuxDeb } else { AssetKind::LinuxTar }
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        AssetKind::LinuxTar
    }
}

fn pick_asset(assets: &[serde_json::Value], kind: AssetKind) -> Option<(String, String)> {
    let find = |pred: &dyn Fn(&str) -> bool| -> Option<(String, String)> {
        for a in assets {
            let name = a.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let url = a.get("browser_download_url").and_then(|v| v.as_str()).unwrap_or("");
            if !url.is_empty() && pred(name) {
                return Some((name.to_string(), url.to_string()));
            }
        }
        None
    };
    match kind {
        AssetKind::WindowsSetup => find(&|n| n == ASSET_WIN),
        AssetKind::LinuxTar => find(&|n| n == ASSET_LINUX_TAR),
        AssetKind::LinuxDeb => find(&|n| n.starts_with("live-comment-overlay_") && n.ends_with("_amd64.deb")),
    }
}

/// A failed install keeps release info so the notes and release-page link remain visible.
fn fail_state(base: &UpdateState, message: String) -> UpdateState {
    UpdateState {
        status: UpdateStatus::Error,
        current: base.current,
        latest: base.latest.clone(),
        notes: base.notes.clone(),
        published_at: base.published_at.clone(),
        message: Some(message.chars().take(200).collect()),
        asset_url: base.asset_url.clone(),
        asset_name: base.asset_name.clone(),
        progress: None,
    }
}

async fn download_to(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    base: &UpdateState,
    tx: &UnboundedSender<UpdateState>,
    ctx: &Context,
) -> Result<(), String> {
    let res = client
        .get(url)
        .header(reqwest::header::USER_AGENT, UA)
        .timeout(DOWNLOAD_TIMEOUT)
        .send()
        .await
        .map_err(|e| format!("Gagal mengunduh pembaruan: {e}"))?;
    if !res.status().is_success() {
        return Err(format!("Gagal mengunduh pembaruan (HTTP {}).", res.status().as_u16()));
    }
    let total = res.content_length().unwrap_or(0);
    let mut file = std::fs::File::create(dest).map_err(|e| format!("Tidak bisa menyimpan pembaruan: {e}"))?;
    let mut got = 0u64;
    let mut emitted = 0u64;
    let mut stream = res.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("Unduhan terputus: {e}"))?;
        file.write_all(&chunk).map_err(|e| format!("Tidak bisa menyimpan pembaruan: {e}"))?;
        got += chunk.len() as u64;
        if got - emitted >= 512 * 1024 {
            emitted = got;
            let mut st = base.clone();
            st.status = UpdateStatus::Downloading;
            st.message = None;
            st.progress = Some((got, total));
            let _ = tx.send(st);
            ctx.request_repaint();
        }
    }
    let _ = file.flush();
    Ok(())
}

async fn install_latest(
    client: &reqwest::Client,
    base: &UpdateState,
    url: &str,
    asset_name: &str,
    tx: &UnboundedSender<UpdateState>,
    ctx: &Context,
) -> UpdateState {
    let dest = std::env::temp_dir().join(format!("live-comment-overlay-update-{asset_name}"));
    if let Err(msg) = download_to(client, url, &dest, base, tx, ctx).await {
        return fail_state(base, msg);
    }
    let mut installing = base.clone();
    installing.status = UpdateStatus::Installing;
    installing.message = None;
    installing.progress = None;
    let _ = tx.send(installing);
    ctx.request_repaint();

    match run_installer(&dest, asset_name) {
        Ok(()) => {
            let mut done = base.clone();
            done.status = UpdateStatus::Restarting;
            done.message = None;
            done.progress = None;
            done
        }
        Err(msg) => fail_state(base, msg),
    }
}

fn run_installer(dest: &Path, asset_name: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let _ = asset_name;
        launch_windows_update(dest)
    }
    #[cfg(target_os = "linux")]
    {
        if asset_name.ends_with(".deb") {
            let status = std::process::Command::new("pkexec")
                .arg("dpkg")
                .arg("-i")
                .arg(dest)
                .status()
                .map_err(|_| "pkexec tidak tersedia. Pasang lewat terminal atau halaman rilis.".to_string())?;
            if !status.success() {
                return Err("Pemasangan dibatalkan atau gagal. Coba lagi atau unduh dari halaman rilis.".into());
            }
            relaunch_unix()?;
            Ok(())
        } else {
            install_linux_tar(dest)
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = (dest, asset_name);
        Err("Pembaruan otomatis belum didukung di sistem ini. Buka halaman rilis.".into())
    }
}

#[cfg(target_os = "windows")]
fn launch_windows_update(setup: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let setup = setup.to_string_lossy().replace('"', "\"\"");
    // Installer closes this app (taskkill in PrepareToInstall), then its [Run] entry relaunches the new build.
    let cmd = format!("start \"\" /wait \"{setup}\" /SILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS");
    std::process::Command::new("cmd")
        .args(["/C", &cmd])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Gagal menjalankan pemasang: {e}"))
}

#[cfg(target_os = "linux")]
fn relaunch_unix() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("Tidak tahu lokasi aplikasi: {e}"))?;
    let exe = exe.to_string_lossy().replace('\'', "'\\''");
    let script = format!("sleep 2; exec '{exe}' >/dev/null 2>&1 &");
    std::process::Command::new("sh")
        .args(["-c", &script])
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Gagal menjalankan ulang aplikasi: {e}"))
}

#[cfg(target_os = "linux")]
fn install_linux_tar(archive: &Path) -> Result<(), String> {
    let dir = std::env::temp_dir().join("live-comment-overlay-update-extract");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("Tidak bisa menyiapkan folder update: {e}"))?;
    let out = std::process::Command::new("tar")
        .arg("-xzf")
        .arg(archive)
        .arg("-C")
        .arg(&dir)
        .output()
        .map_err(|_| "Perintah tar tidak tersedia. Unduh dari halaman rilis.".to_string())?;
    if !out.status.success() {
        return Err("Gagal membuka arsip pembaruan. Unduh dari halaman rilis.".into());
    }
    let bin = dir.join("live-comment-overlay");
    let current = std::env::current_exe().map_err(|e| format!("Tidak tahu lokasi aplikasi: {e}"))?;
    let tmp = current.with_extension("update-new");
    std::fs::copy(&bin, &tmp).map_err(|e| format!("Tidak bisa menulis pembaruan (izin folder?): {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("Tidak bisa mengatur izin file pembaruan: {e}"))?;
    }
    std::fs::rename(&tmp, &current).map_err(|e| format!("Tidak bisa mengganti aplikasi: {e}"))?;
    relaunch_unix()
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
    fail_state(&UpdateState::default(), message)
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
    let assets = release.get("assets").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let picked = pick_asset(&assets, asset_kind());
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
        asset_name: picked.as_ref().map(|p| p.0.clone()),
        asset_url: picked.map(|p| p.1),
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
    fn update_assets_are_picked_per_platform() {
        let assets: Vec<serde_json::Value> = serde_json::from_str(
            r#"[
                {"name":"live-comment-overlay-linux-x86_64.tar.gz","browser_download_url":"https://x/tar"},
                {"name":"live-comment-overlay_9.9.9_amd64.deb","browser_download_url":"https://x/deb"},
                {"name":"live-comment-overlay-windows-x86_64.zip","browser_download_url":"https://x/zip"},
                {"name":"live-comment-overlay-windows-x86_64-setup.exe","browser_download_url":"https://x/setup"}
            ]"#,
        )
        .unwrap();
        assert_eq!(pick_asset(&assets, AssetKind::WindowsSetup).unwrap().1, "https://x/setup");
        assert_eq!(pick_asset(&assets, AssetKind::LinuxDeb).unwrap().0, "live-comment-overlay_9.9.9_amd64.deb");
        assert_eq!(pick_asset(&assets, AssetKind::LinuxTar).unwrap().1, "https://x/tar");

        let release = parse_release(
            r#"{"tag_name":"v9.9.9","assets":[
                {"name":"live-comment-overlay-linux-x86_64.tar.gz","browser_download_url":"https://x/tar"},
                {"name":"live-comment-overlay_9.9.9_amd64.deb","browser_download_url":"https://x/deb"},
                {"name":"live-comment-overlay-windows-x86_64-setup.exe","browser_download_url":"https://x/setup"}
            ]}"#,
        );
        assert_eq!(release.status, UpdateStatus::Available);
        assert!(release.asset_url.is_some());
        let mut down = release;
        down.status = UpdateStatus::Downloading;
        down.progress = Some((50, 100));
        assert_eq!(down.text(), "Mengunduh pembaruan… 50%");
    }

    #[test]
    fn notes_become_plain_text() {
        let out = plain_notes("## Baru\n- **Foto profil** asli\n* Kedua\n<!-- sembunyi -->\nteks **tebal** biasa");
        assert_eq!(out, "Baru\n• Foto profil asli\n• Kedua\nteks tebal biasa");
        assert_eq!(plain_notes("  <!-- hanya komentar -->  "), "");
    }
}
