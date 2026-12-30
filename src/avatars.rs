//! Remote profile pictures for the native comment list.
//!
//! Images are downloaded off the UI thread, centre-cropped to a small square and uploaded as egui textures.
//! A URL is requested at most once; failures simply fall back to the initials avatar.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use eframe::egui::{ColorImage, Context, TextureHandle, TextureId, TextureOptions};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

const AVATAR_PX: usize = 96;
const MAX_BYTES: usize = 2 * 1024 * 1024;
const FETCH_TIMEOUT: Duration = Duration::from_secs(10);
/// Failed and loaded URLs are remembered; the caller prunes old entries once the map grows past this.
pub const PRUNE_AT: usize = 400;

type Fetched = (String, Option<ColorImage>);

pub struct Avatars {
    client: reqwest::Client,
    rt: tokio::runtime::Handle,
    tx: UnboundedSender<Fetched>,
    rx: UnboundedReceiver<Fetched>,
    textures: HashMap<String, TextureHandle>,
    failed: HashSet<String>,
    loading: HashSet<String>,
}

impl Avatars {
    pub fn new(client: reqwest::Client, rt: tokio::runtime::Handle) -> Self {
        let (tx, rx) = unbounded_channel();
        Self {
            client,
            rt,
            tx,
            rx,
            textures: HashMap::new(),
            failed: HashSet::new(),
            loading: HashSet::new(),
        }
    }

    /// Upload finished downloads as textures. Call once per frame before painting the chat list.
    pub fn poll(&mut self, ctx: &Context) {
        while let Ok((url, image)) = self.rx.try_recv() {
            self.loading.remove(&url);
            match image {
                Some(image) => {
                    let tex = ctx.load_texture(format!("avatar:{url}"), image, TextureOptions::LINEAR);
                    self.textures.insert(url, tex);
                }
                None => {
                    self.failed.insert(url);
                }
            }
        }
    }

    /// Texture of `url`, starting a background download on first use. `None` while loading or on failure.
    pub fn texture_id(&mut self, url: &str, ctx: &Context) -> Option<TextureId> {
        if let Some(tex) = self.textures.get(url) {
            return Some(tex.id());
        }
        if self.failed.contains(url) || self.loading.contains(url) {
            return None;
        }
        // Avatars come from live-platform feeds; only plain HTTPS URLs are fetched natively.
        let valid = url.len() <= 2048
            && reqwest::Url::parse(url)
                .map(|u| u.scheme() == "https" && u.host_str().is_some())
                .unwrap_or(false);
        if !valid {
            self.failed.insert(url.to_string());
            return None;
        }
        self.loading.insert(url.to_string());
        let client = self.client.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let key = url.to_string();
        self.rt.spawn(async move {
            let image = fetch_avatar(&client, &key).await;
            let _ = tx.send((key, image));
            ctx.request_repaint();
        });
        None
    }

    pub fn len(&self) -> usize {
        self.textures.len() + self.failed.len() + self.loading.len()
    }

    pub fn prune(&mut self, keep: &HashSet<String>) {
        self.textures.retain(|url, _| keep.contains(url));
        self.failed.retain(|url| keep.contains(url));
    }
}

async fn fetch_avatar(client: &reqwest::Client, url: &str) -> Option<ColorImage> {
    let res = client
        .get(url)
        .timeout(FETCH_TIMEOUT)
        .header(reqwest::header::ACCEPT, "image/webp,image/png,image/jpeg,image/*;q=0.8")
        .send()
        .await
        .ok()?;
    if !res.status().is_success() || res.content_length().unwrap_or(0) > MAX_BYTES as u64 {
        return None;
    }
    let bytes = res.bytes().await.ok()?;
    if bytes.len() > MAX_BYTES {
        return None;
    }
    tokio::task::spawn_blocking(move || decode_avatar(&bytes)).await.ok().flatten()
}

fn decode_avatar(bytes: &[u8]) -> Option<ColorImage> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    // Profile pictures are small; refuse oversized/decompression-bomb inputs before allocating.
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode().ok()?;
    let img = img
        .resize_to_fill(AVATAR_PX as u32, AVATAR_PX as u32, image::imageops::FilterType::Triangle)
        .to_rgba8();
    Some(ColorImage::from_rgba_unmultiplied([AVATAR_PX, AVATAR_PX], img.as_raw()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_png_to_square_rgba() {
        let img = decode_avatar(include_bytes!("../assets/icon.png")).expect("icon is a valid PNG");
        assert_eq!(img.size, [AVATAR_PX, AVATAR_PX]);
        assert_eq!(img.pixels.len(), AVATAR_PX * AVATAR_PX);
        assert!(img.pixels.iter().any(|p| p.a() > 0), "decoded avatar must not be empty");
    }

    #[test]
    fn rejects_garbage() {
        assert!(decode_avatar(b"").is_none());
        assert!(decode_avatar(b"<html>not an image</html>").is_none());
    }

    #[test]
    fn invalid_urls_are_never_fetched() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let mut a = Avatars::new(reqwest::Client::new(), rt.handle().clone());
        let ctx = Context::default();
        assert!(a.texture_id("http://example.com/a.png", &ctx).is_none());
        assert!(a.texture_id("https://example.com/a.png", &ctx).is_none());
        assert_eq!(a.len(), 2, "both URLs should be remembered as failed/loading");
        drop(rt);
    }
}
