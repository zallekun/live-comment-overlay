//! Settings pages (list + Tampilan, Komentar, Jendela, Mobile, Koneksi, Performa, Diagnostik, Tentang).
//! The OBS overlay page lives in `view_obs.rs`. Mirrors `settings/*.tsx` of the original app.

use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Color32, Context, CornerRadius, CursorIcon, FontId, Label, Layout, Margin, OpenUrl, Rect, RichText, ScrollArea, Sense,
    Stroke, TextEdit, Ui, UiBuilder, ViewportCommand, pos2, vec2,
};

use crate::app::{App, Page};
use crate::model::*;
use crate::settings::new_short_token;
use crate::ui::{self, Btn, Icon};

pub const URL_TIKTOK: &str = "https://www.tiktok.com/@masajie12";
pub const URL_DISCORD: &str = "https://discord.gg/E6PY8bBGnT";
pub const URL_DONATE: &str = "https://sociabuzz.com/masaji12/tribe";
pub const URL_RELEASES: &str = "https://github.com/zallekun/live-comment-overlay/releases";
pub const URL_EULER: &str = "https://www.eulerstream.com";

/* ------------------------------------------------------------------ */
/* Small shared helpers                                                */
/* ------------------------------------------------------------------ */

/// Format a whole number without trailing `.0` (for `fontSize`, percentages, ...).
pub fn fmt_num(v: f64) -> String {
    if (v.fract()).abs() < 0.005 {
        format!("{}", v.round() as i64)
    } else {
        format!("{v}")
    }
}

/// Settings card group: optional muted title, optional note, then a rounded card.
pub(crate) fn group_with(ui: &mut Ui, title: Option<&str>, note: Option<&str>, add: impl FnOnce(&mut Ui)) {
    let p = *ui::upal(ui);
    ui.add_space(2.0);
    if let Some(t) = title {
        ui::small_text(ui, t, 11.5, p.muted);
        ui.add_space(1.0);
    }
    if let Some(n) = note {
        ui::note(ui, n);
        ui.add_space(2.0);
    }
    ui::card(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        add(ui);
    });
    ui.add_space(8.0);
    let _ = p;
}

/// Left-aligned 13px caption line (label of an input or segmented control).
pub(crate) fn caption(ui: &mut Ui, text: &str) {
    let p = *ui::upal(ui);
    let g = ui::lay(ui, text, 13.0, p.text);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), g.size().y.max(18.0) + 2.0), Sense::hover());
    ui.painter().galley(pos2(rect.left() + 2.0, rect.center().y - g.size().y * 0.5), g, p.text);
}

/// Caption + full-width segmented control. Returns the newly picked value.
pub(crate) fn seg_labeled(ui: &mut Ui, label: &str, id: &str, options: &[(&'static str, &'static str)], current: &str) -> Option<&'static str> {
    caption(ui, label);
    ui::segmented(ui, id, options, current)
}

/// Label on the left, muted value on the right (read-only info rows).
pub(crate) fn kv_row(ui: &mut Ui, label: &str, value: &str) {
    let p = *ui::upal(ui);
    let w = ui.available_width();
    let lg = ui::lay(ui, label, 13.0, p.text);
    let vg = ui::lay(ui, value, 12.5, p.muted);
    let (rect, _) = ui.allocate_exact_size(vec2(w, 28.0), Sense::hover());
    ui.painter().galley(pos2(rect.left() + 2.0, rect.center().y - lg.size().y * 0.5), lg, p.text);
    ui.painter().galley(pos2(rect.right() - 2.0 - vg.size().x, rect.center().y - vg.size().y * 0.5), vg, p.muted);
}

/// Text on the left (title + optional description) and a button on the right. Returns true when the button was clicked.
pub(crate) fn row_button(ui: &mut Ui, title: &str, desc: Option<&str>, button: &str, kind: Btn) -> bool {
    let p = *ui::upal(ui);
    let w = ui.available_width();
    let tg = ui::lay(ui, title, 13.0, p.text);
    let dg = desc.map(|d| ui::lay_wrap(ui, d, 11.5, p.muted, (w - 120.0).max(60.0)));
    let tg_h = tg.size().y;
    let th = tg_h + dg.as_ref().map(|g| g.size().y + 1.0).unwrap_or(0.0);
    let h = th + 10.0;
    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let top = rect.center().y - th * 0.5;
    ui.painter().galley(pos2(rect.left() + 2.0, top), tg, p.text);
    if let Some(g) = &dg {
        ui.painter().galley(pos2(rect.left() + 2.0, top + tg_h + 1.0), g.clone(), p.muted);
    }
    let br = Rect::from_min_max(pos2((rect.right() - 118.0).max(rect.left()), rect.top()), rect.max);
    let mut ch = ui.new_child(UiBuilder::new().max_rect(br).layout(Layout::right_to_left(Align::Center)));
    ui::btn(&mut ch, button, kind, true).clicked()
}

fn back_button(ui: &mut Ui, label: &str) -> bool {
    let p = *ui::upal(ui);
    let g = ui::lay(ui, label, 12.5, p.muted);
    let w = 22.0 + g.size().x + 12.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 26.0), Sense::click());
    let hovered = resp.hovered();
    if hovered {
        ui.painter().rect_filled(rect, CornerRadius::same(8), ui::fade(p.text, 0.07));
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let col = if hovered { p.text } else { p.muted };
    ui::paint_icon(ui.painter(), pos2(rect.left() + 10.0, rect.center().y), 6.0, Icon::ChevronLeft, col);
    let g2 = ui::lay(ui, label, 12.5, col);
    ui.painter().galley(pos2(rect.left() + 22.0, rect.center().y - g2.size().y * 0.5), g2, col);
    resp.clicked()
}

fn centered_para(ui: &mut Ui, text: &str, size: f32, color: Color32) {
    let w = ui.available_width();
    let g = ui::lay_wrap(ui, text, size, color, (w - 16.0).max(80.0));
    let (rect, _) = ui.allocate_exact_size(vec2(w, g.size().y), Sense::hover());
    ui.painter().galley(pos2(rect.center().x - g.size().x * 0.5, rect.top()), g, color);
}

fn radio_row(ui: &mut Ui, label: &str, selected: bool) -> bool {
    let p = *ui::upal(ui);
    let w = ui.available_width();
    let g = ui::lay(ui, label, 13.0, p.text);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 32.0), Sense::click());
    let hovered = resp.hovered();
    if hovered {
        ui.painter().rect_filled(rect.expand2(vec2(4.0, 0.0)), CornerRadius::same(8), ui::fade(p.text, 0.05));
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    ui.painter().galley(pos2(rect.left() + 2.0, rect.center().y - g.size().y * 0.5), g, p.text);
    let c = pos2(rect.right() - 14.0, rect.center().y);
    ui.painter().circle_stroke(c, 7.0, Stroke::new(1.5, if selected { p.accent } else { p.muted }));
    if selected {
        ui.painter().circle_filled(c, 3.8, p.accent);
    }
    resp.clicked() && !selected
}

fn host_of(url: &str) -> String {
    let rest = url.strip_prefix("http://").or_else(|| url.strip_prefix("https://")).unwrap_or(url);
    let host = rest.split('/').next().unwrap_or(rest);
    let host = host.rsplit('@').next().unwrap_or(host);
    match host.rfind(':') {
        Some(i) if !host[i + 1..].contains(']') => host[..i].to_string(),
        _ => host.to_string(),
    }
}

/// QR code matrix as rows of booleans (`true` = dark module).
pub fn qr_matrix(text: &str) -> Option<Vec<Vec<bool>>> {
    let code = qrcode::QrCode::with_error_correction_level(text, qrcode::EcLevel::M).ok()?;
    let w = code.width();
    let colors = code.to_colors();
    if colors.len() != w * w {
        return None;
    }
    Some((0..w).map(|y| (0..w).map(|x| colors[y * w + x] == qrcode::Color::Dark).collect()).collect())
}

/* ------------------------------------------------------------------ */
/* Impl                                                                */
/* ------------------------------------------------------------------ */

impl App {
    /// Persist a modified copy of the settings through the common pipeline.
    pub(crate) fn patch(&mut self, ctx: &Context, f: impl FnOnce(&mut Settings)) {
        let mut next = self.settings.clone();
        f(&mut next);
        self.apply_settings(ctx, next);
    }

    /// Copy `text` to the clipboard and remember it for the "Tersalin" flash.
    pub(crate) fn copy_btn(&mut self, ui: &mut Ui, ctx: &Context, key: &str, text: &str, label: &str, kind: Btn, small: bool) {
        let copied = matches!(&self.copied, Some((k, t)) if k == key && t.elapsed().as_millis() <= 1_500);
        let face = if copied { "Tersalin" } else { label };
        let resp = if small {
            ui::btn_small(ui, face, kind, true, false)
        } else {
            ui::btn(ui, face, kind, true)
        };
        if resp.clicked() {
            ctx.copy_text(text.to_string());
            self.copied = Some((key.to_string(), Instant::now()));
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    pub(crate) fn settings_view(&mut self, ui: &mut Ui, ctx: &Context) {
        let Some(page) = self.page else { return };
        let p = *ui::upal(ui);
        let mut go_back = false;
        if page != Page::List {
            go_back = back_button(ui, "Pengaturan");
            ui.add_space(2.0);
        }
        let title = page.title();
        let g = ui::lay(ui, title, 18.0, p.text);
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), g.size().y + 8.0), Sense::hover());
        ui.painter().galley(pos2(rect.left() + 2.0, rect.center().y - g.size().y * 0.5), g, p.text);
        ui.add_space(2.0);
        if go_back {
            self.page = Some(Page::List);
            return;
        }
        let h = (ui.available_height() - 2.0).max(40.0);
        ScrollArea::vertical()
            .id_salt(("settings-scroll", title))
            .max_height(h)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.set_width(ui.available_width());
                match page {
                    Page::List => self.page_list(ui),
                    Page::Tampilan => self.page_tampilan(ui, ctx),
                    Page::Komentar => self.page_komentar(ui, ctx),
                    Page::Jendela => self.page_jendela(ui, ctx),
                    Page::Obs => self.page_obs(ui, ctx),
                    Page::Mobile => self.page_mobile(ui, ctx),
                    Page::Koneksi => self.page_koneksi(ui, ctx),
                    Page::Performa => self.page_performa(ui, ctx),
                    Page::Pembaruan => self.page_pembaruan(ui, ctx),
                    Page::Diagnostik => self.page_diag(ui, ctx),
                    Page::Tentang => self.page_tentang(ui, ctx),
                }
                ui.add_space(6.0);
            });
    }

    /* -------------------------------------------------------------- */
    /* List                                                            */
    /* -------------------------------------------------------------- */

    fn page_list(&mut self, ui: &mut Ui) {
        let s = self.settings.clone();
        let key_set = s.sign_api_key.as_deref().map(|k| !k.trim().is_empty()).unwrap_or(false);
        let groups: [(&str, Vec<(&str, String, Page)>); 3] = [
            (
                "Aplikasi",
                vec![
                    (
                        "Tampilan",
                        format!(
                            "Tema {}, teks {} px",
                            if s.theme == "dark" { "gelap" } else { "terang" },
                            fmt_num(s.font_size)
                        ),
                        Page::Tampilan,
                    ),
                    ("Komentar", "Foto profil, badge, notifikasi".into(), Page::Komentar),
                    (
                        "Jendela & pintasan",
                        if s.click_through {
                            "Click-through aktif".into()
                        } else {
                            "Click-through, tombol cepat".into()
                        },
                        Page::Jendela,
                    ),
                ],
            ),
            (
                "Siaran",
                vec![
                    (
                        "Overlay OBS",
                        if s.overlay_enabled { "Aktif".into() } else { "Tampilkan komentar ke penonton".into() },
                        Page::Obs,
                    ),
                    (
                        "Pantau lewat HP",
                        if s.mobile_enabled { "Aktif".into() } else { "Baca komentar dari HP".into() },
                        Page::Mobile,
                    ),
                ],
            ),
            (
                "Sistem",
                vec![
                    (
                        "Koneksi",
                        if key_set {
                            "API key terisi".into()
                        } else {
                            "API key TikTok (opsional)".into()
                        },
                        Page::Koneksi,
                    ),
                    ("Performa", "Animasi, GPU, memori".into(), Page::Performa),
                    ("Pembaruan", self.update_summary(), Page::Pembaruan),
                    ("Diagnostik", "Periksa masalah komentar".into(), Page::Diagnostik),
                    ("Tentang & dukungan", "Donasi, komunitas".into(), Page::Tentang),
                ],
            ),
        ];
        for (title, items) in &groups {
            let p = *ui::upal(ui);
            ui.add_space(2.0);
            ui::small_text(ui, title, 11.5, p.muted);
            ui.add_space(1.0);
            let mut clicked: Option<Page> = None;
            ui::card(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (i, (name, sum, page)) in items.iter().enumerate() {
                    if i > 0 {
                        ui::hsep(ui);
                    }
                    if ui::nav_row(ui, name, sum).clicked() {
                        clicked = Some(*page);
                    }
                }
            });
            ui.add_space(8.0);
            if let Some(pg) = clicked {
                self.page = Some(pg);
                return;
            }
        }
    }

    /* -------------------------------------------------------------- */
    /* Tampilan                                                        */
    /* -------------------------------------------------------------- */

    fn page_tampilan(&mut self, ui: &mut Ui, ctx: &Context) {
        let s = self.settings.clone();
        group_with(ui, Some("Tema"), None, |ui| {
            if let Some(v) = seg_labeled(ui, "Warna", "theme", &[("Gelap", "dark"), ("Terang", "light")], &s.theme) {
                self.patch(ctx, |st| st.theme = v.into());
            }
            ui.add_space(4.0);
            let mut pct = (s.opacity * 100.0).round().clamp(30.0, 100.0) as u32;
            if ui::slider_row(ui, "Kepekatan jendela", &format!("{pct}%"), &mut pct, 30..=100, 5) {
                self.patch(ctx, |st| st.opacity = pct as f64 / 100.0);
            }
        });
        group_with(ui, Some("Tata letak"), None, |ui| {
            let mut fs = s.font_size.round().clamp(11.0, 20.0) as u32;
            if ui::slider_row(ui, "Ukuran teks", &format!("{fs} px"), &mut fs, 11..=20, 1) {
                self.patch(ctx, |st| st.font_size = fs as f64);
            }
            ui.add_space(4.0);
            if let Some(v) = seg_labeled(ui, "Bentuk komentar", "chatStyle", &[("Bubble", "bubble"), ("Ringkas", "compact")], &s.chat_style) {
                self.patch(ctx, |st| st.chat_style = v.into());
            }
            ui.add_space(4.0);
            if let Some(v) = seg_labeled(ui, "Isi jendela", "mode", &[("Lengkap", "full"), ("Komentar saja", "compact")], &s.mode) {
                self.patch(ctx, |st| st.mode = v.into());
            }
        });
    }

    /* -------------------------------------------------------------- */
    /* Komentar                                                        */
    /* -------------------------------------------------------------- */

    fn page_komentar(&mut self, ui: &mut Ui, ctx: &Context) {
        let s = self.settings.clone();
        group_with(ui, Some("Di setiap komentar"), None, |ui| {
            if let Some(v) = ui::toggle_row(ui, "Foto profil", None, !s.hide_avatars, "hideAvatars") {
                self.patch(ctx, |st| st.hide_avatars = !v);
            }
            if let Some(v) = ui::toggle_row(ui, "Level gift dan peran", Some("Peran: Host, Mod, VIP, Sub di Twitch dan Kick"), s.show_level, "showLevel") {
                self.patch(ctx, |st| st.show_level = v);
            }
            if let Some(v) = ui::toggle_row(ui, "Badge team (love orange)", Some("Hanya komentar TikTok"), s.show_team, "showTeam") {
                self.patch(ctx, |st| st.show_team = v);
            }
            ui.add_space(4.0);
            if let Some(v) = seg_labeled(ui, "Penanda platform", "sourceStyle", &[("Logo", "logo"), ("Singkatan", "text")], &s.source_style) {
                self.patch(ctx, |st| st.source_style = v.into());
            }
        });
        group_with(
            ui,
            Some("Notifikasi TikTok"),
            Some("Penanda platform muncul saat beberapa live tersambung bersamaan. Pengaturan ini tidak mengubah overlay OBS."),
            |ui| {
                if let Some(v) = ui::toggle_row(ui, "Follow", Some("Di daftar komentar"), s.show_follow, "showFollow") {
                    self.patch(ctx, |st| st.show_follow = v);
                }
                if let Some(v) = ui::toggle_row(ui, "Share", Some("Di daftar komentar"), s.show_share, "showShare") {
                    self.patch(ctx, |st| st.show_share = v);
                }
                if let Some(v) = ui::toggle_row(ui, "Gift", Some("Di daftar komentar"), s.show_gift, "showGift") {
                    self.patch(ctx, |st| st.show_gift = v);
                }
                if let Some(v) = ui::toggle_row(ui, "Penonton bergabung", Some("Di baris paling bawah"), s.show_join, "showJoin") {
                    self.patch(ctx, |st| st.show_join = v);
                }
            },
        );
    }

    /* -------------------------------------------------------------- */
    /* Jendela & pintasan                                              */
    /* -------------------------------------------------------------- */

    fn page_jendela(&mut self, ui: &mut Ui, ctx: &Context) {
        let s = self.settings.clone();
        group_with(
            ui,
            Some("Click-through"),
            Some("Saat aktif, jendela ini tidak bisa diklik. Matikan dengan Ctrl+Shift+C atau lewat ikon di dekat jam."),
            |ui| {
                if let Some(v) = ui::toggle_row(ui, "Klik menembus jendela", Some("Agar tidak mengganggu game"), s.click_through, "clickThrough") {
                    self.patch(ctx, |st| st.click_through = v);
                }
            },
        );
        group_with(ui, Some("Tombol cepat"), None, |ui| {
            ui::kbd_row(ui, "Tampilkan atau sembunyikan", "Ctrl+Shift+O");
            ui::kbd_row(ui, "Click-through", "Ctrl+Shift+C");
        });
    }

    /* -------------------------------------------------------------- */
    /* Koneksi                                                         */
    /* -------------------------------------------------------------- */

    fn page_koneksi(&mut self, ui: &mut Ui, ctx: &Context) {
        let s = self.settings.clone();
        group_with(
            ui,
            Some("TikTok"),
            Some("Tidak wajib. Isi bila TikTok sering gagal tersambung karena terlalu banyak permintaan. Berlaku saat menghubungkan berikutnya."),
            |ui| {
                if ui::link(ui, "Buat API key di eulerstream.com").clicked() {
                    ctx.open_url(OpenUrl::new_tab(URL_EULER));
                }
                ui.add_space(4.0);
                caption(ui, "API key Euler Stream");
                let mut buf = s.sign_api_key.clone().unwrap_or_default();
                let resp = ui.add(
                    TextEdit::singleline(&mut buf)
                        .password(true)
                        .hint_text("Kosongkan jika tidak punya")
                        .desired_width(ui.available_width())
                        .margin(Margin::symmetric(9, 7))
                        .font(FontId::proportional(13.0)),
                );
                if resp.changed() {
                    let val = buf.trim().to_string();
                    self.patch(ctx, |st| st.sign_api_key = if val.is_empty() { None } else { Some(val) });
                }
                ui.add_space(2.0);
            },
        );
    }

    /* -------------------------------------------------------------- */
    /* Performa                                                        */
    /* -------------------------------------------------------------- */

    fn page_performa(&mut self, ui: &mut Ui, ctx: &Context) {
        let s = self.settings.clone();
        let saving = s.no_animation && s.hide_avatars && s.obs.anim == "none" && !s.obs.avatar;
        group_with(
            ui,
            Some("Mode hemat"),
            Some("Mematikan animasi dan foto profil di aplikasi dan di overlay OBS sekaligus."),
            |ui| {
                if let Some(on) = ui::toggle_row(ui, "Hemat memori", Some("Untuk komputer dengan spesifikasi rendah"), saving, "saving") {
                    self.patch(ctx, |st| {
                        st.no_animation = on;
                        st.hide_avatars = on;
                        st.obs.anim = if on { "none" } else { "pop" }.into();
                        st.obs.avatar = !on;
                    });
                }
            },
        );
        group_with(ui, Some("Atur satu per satu"), None, |ui| {
            if let Some(v) = ui::toggle_row(ui, "Animasi di aplikasi", None, !s.no_animation, "appAnim") {
                self.patch(ctx, |st| st.no_animation = !v);
            }
            if let Some(v) = ui::toggle_row(ui, "Animasi di overlay OBS", None, s.obs.anim != "none", "obsAnim") {
                self.patch(ctx, |st| {
                    st.obs.anim = if v { "pop" } else { "none" }.into();
                });
            }
            if let Some(v) = ui::toggle_row(ui, "Akselerasi GPU", Some("Matikan bila tampilan berkedip atau GPU lemah"), !s.disable_gpu, "gpu") {
                self.patch(ctx, |st| st.disable_gpu = !v);
            }
            if s.disable_gpu != self.gpu_at_open {
                ui.add_space(4.0);
                ui::hsep(ui);
                ui.add_space(4.0);
                if row_button(ui, "Berlaku setelah aplikasi dibuka ulang", None, "Buka ulang", Btn::Primary) {
                    self.relaunch(ctx);
                }
                ui::note(ui, "Tutup lalu buka lagi aplikasi untuk menerapkan.");
            }
        });
        group_with(ui, None, None, |ui| {
            let mem = match self.mem_mb {
                Some(m) => format!("{m} MB"),
                None => "…".into(),
            };
            kv_row(ui, "Memori terpakai", &mem);
        });
    }

    /// Spawn a fresh copy of this executable after a short delay, then close this instance.
    fn relaunch(&mut self, ctx: &Context) {
        let Ok(exe) = std::env::current_exe() else { return };
        let exe = exe.to_string_lossy().to_string();
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let cmd = format!("ping -n 2 127.0.0.1 > nul & start \"\" \"{exe}\"");
            let _ = std::process::Command::new("cmd").args(["/C", &cmd]).creation_flags(CREATE_NO_WINDOW).spawn();
        }
        #[cfg(not(target_os = "windows"))]
        {
            let script = format!("sleep 1; '{}' >/dev/null 2>&1 &", exe.replace('\'', "'\\''"));
            let _ = std::process::Command::new("sh").args(["-c", &script]).spawn();
        }
        self.quit = true;
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    /* -------------------------------------------------------------- */
    /* Diagnostik                                                      */
    /* -------------------------------------------------------------- */

    fn page_diag(&mut self, ui: &mut Ui, ctx: &Context) {
        let sources = self.settings.sources.clone();
        let mut any = false;
        for src in &sources {
            let Some(text) = self.diag.get(&src.id).cloned() else { continue };
            if text.trim().is_empty() {
                continue;
            }
            any = true;
            let name = match src.platform {
                Platform::Tiktok => {
                    let uname = self
                        .lives
                        .get(&src.id)
                        .and_then(|l| l.username.clone())
                        .filter(|u| !u.is_empty())
                        .unwrap_or_else(|| src.input.trim().to_string());
                    if uname.is_empty() {
                        "TikTok".to_string()
                    } else if uname.starts_with('@') {
                        format!("TikTok {uname}")
                    } else {
                        format!("TikTok @{uname}")
                    }
                }
                other => other.name().to_string(),
            };
            let copied = matches!(&self.copied, Some((k, t)) if *k == format!("diag-{}", src.id) && t.elapsed().as_millis() <= 1_500);
            let mut clicked_copy = false;
            group_with(
                ui,
                Some(&name),
                Some("Laporan berisi hitungan komentar dari sumber ini. Salin dan lampirkan bila melaporkan masalah."),
                |ui| {
                    let mut buf = text.clone();
                    ui.add_space(2.0);
                    egui::Frame::NONE
                        .fill(ui::upal(ui).bg)
                        .stroke(Stroke::new(1.0, ui::upal(ui).line))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            ScrollArea::vertical()
                                .id_salt(("diag-box", &src.id))
                                .max_height(200.0)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.add(
                                        TextEdit::multiline(&mut buf)
                                            .font(FontId::monospace(11.0))
                                            .text_color(ui::upal(ui).text)
                                            .desired_width(f32::INFINITY)
                                            .frame(false),
                                    );
                                });
                        });
                    ui.add_space(4.0);
                    let label = if copied { "Tersalin" } else { "Salin" };
                    if row_button(ui, "Laporan lengkap", Some("Lampirkan saat melaporkan masalah"), label, Btn::Soft) {
                        clicked_copy = true;
                    }
                },
            );
            if clicked_copy {
                self.copied = Some((format!("diag-{}", src.id), Instant::now()));
                ctx.copy_text(text.clone());
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
        if !any {
            group_with(
                ui,
                Some("TikTok"),
                Some("Hubungkan ke live TikTok untuk melihat hitungan komentarnya."),
                |_ui| {},
            );
        }
    }

    /* -------------------------------------------------------------- */
    /* Pembaruan                                                       */
    /* -------------------------------------------------------------- */

    fn update_summary(&self) -> String {
        let st = self.updater.state();
        if st.status == crate::updater::UpdateStatus::Available {
            if let Some(latest) = &st.latest {
                return format!("Versi {latest} tersedia");
            }
        }
        format!("Versi {}", crate::web::VERSION)
    }

    fn page_pembaruan(&mut self, ui: &mut Ui, ctx: &Context) {
        use crate::updater::UpdateStatus;
        let st = self.updater.state().clone();
        let s = self.settings.clone();
        let mut check = false;
        let mut install = false;
        let mut open_releases = false;
        let busy = matches!(st.status, UpdateStatus::Downloading | UpdateStatus::Installing | UpdateStatus::Restarting);

        group_with(ui, Some("Versi terpasang"), None, |ui| {
            kv_row(ui, "Versi terpasang", st.current);
            ui.add_space(2.0);
            let col = match st.status {
                UpdateStatus::Available => {
                    let p = *ui::upal(ui);
                    p.accent
                }
                UpdateStatus::Error => {
                    let p = *ui::upal(ui);
                    p.danger
                }
                _ => {
                    let p = *ui::upal(ui);
                    p.muted
                }
            };
            ui::para(ui, &st.text(), 12.5, col);
            if let Some(published) = &st.published_at {
                if st.status == UpdateStatus::Available || st.status == UpdateStatus::Latest {
                    ui.add_space(2.0);
                    ui::note(ui, &format!("Rilis: {published}"));
                }
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui::btn(ui, "Periksa pembaruan", Btn::Primary, st.status != UpdateStatus::Checking && !busy).clicked() {
                    check = true;
                }
                if st.status == UpdateStatus::Available {
                    if ui::btn(ui, "Perbarui sekarang", Btn::Primary, true).clicked() {
                        install = true;
                    }
                } else if busy {
                    let label = match st.status {
                        UpdateStatus::Downloading => "Mengunduh…",
                        UpdateStatus::Installing => "Memasang…",
                        _ => "Menjalankan ulang…",
                    };
                    ui::btn(ui, label, Btn::Primary, false);
                }
                if ui::btn(ui, "Halaman rilis", Btn::Soft, true).clicked() {
                    open_releases = true;
                }
            });
        });

        let notes = crate::updater::plain_notes(&st.notes);
        if !notes.is_empty() {
            let title = match &st.latest {
                Some(latest) if st.status != UpdateStatus::Error => format!("Yang baru di {latest}"),
                _ => "Catatan versi ini".into(),
            };
            group_with(ui, Some(&title), None, |ui| {
                ui::para(ui, &notes, 12.0, {
                    let p = *ui::upal(ui);
                    p.text
                });
            });
        }

        let mut auto = None;
        group_with(ui, None, None, |ui| {
            if let Some(v) = ui::toggle_row(
                ui,
                "Periksa saat aplikasi dibuka",
                Some("Hanya memeriksa; pasang lewat tombol Perbarui sekarang di halaman ini."),
                s.auto_check_update,
                "auto-check-update",
            ) {
                auto = Some(v);
            }
        });
        if let Some(v) = auto {
            self.patch(ctx, |st| st.auto_check_update = v);
        }
        if check {
            self.updater.check(ctx);
        }
        if install {
            self.updater.install(ctx);
        }
        if open_releases {
            ctx.open_url(OpenUrl::new_tab(URL_RELEASES));
        }
    }

    /* -------------------------------------------------------------- */
    /* Tentang & dukungan                                              */
    /* -------------------------------------------------------------- */

    fn page_tentang(&mut self, ui: &mut Ui, ctx: &Context) {
        let p = *ui::upal(ui);
        group_with(ui, None, None, |ui| {
            ui::para(
                ui,
                &format!(
                    "Live Comment Overlay {} dibuat oleh AS GAME. Aplikasi ini gratis. Bila terbantu, kamu bisa mendukung pengembangannya.",
                    crate::web::VERSION
                ),
                13.0,
                p.text,
            );
            ui.add_space(6.0);
            if ui::btn(ui, "Donasi via SociaBuzz", Btn::Primary, true).clicked() {
                ctx.open_url(OpenUrl::new_tab(URL_DONATE));
            }
        });
        let mut open: Option<&'static str> = None;
        group_with(ui, Some("Komunitas"), None, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if ui::nav_row(ui, "Discord", "Komunitas pengguna dan pengembang").clicked() {
                open = Some(URL_DISCORD);
            }
            ui::hsep(ui);
            if ui::nav_row(ui, "TikTok AS GAME", "Info pembaruan dan tips siaran").clicked() {
                open = Some(URL_TIKTOK);
            }
        });
        if ui::link(ui, "Halaman rilis GitHub").clicked() {
            open = Some(URL_RELEASES);
        }
        ui.add_space(8.0);
        if let Some(url) = open {
            ctx.open_url(OpenUrl::new_tab(url));
        }
    }

    /* -------------------------------------------------------------- */
    /* Pantau lewat HP                                                 */
    /* -------------------------------------------------------------- */

    fn page_mobile(&mut self, ui: &mut Ui, ctx: &Context) {
        let s = self.settings.clone();
        let info = self.mobile_info.clone();
        let mut toggle: Option<bool> = None;
        let mut copy_url: Option<String> = None;
        let mut new_pick: Option<usize> = None;

        group_with(
            ui,
            None,
            if s.mobile_enabled {
                None
            } else {
                Some("Komentar, gift, dan jumlah penonton bisa dibaca dari browser HP. HP dan komputer harus memakai WiFi yang sama.")
            },
            |ui| {
                toggle = ui::toggle_row(ui, "Aktifkan halaman HP", None, s.mobile_enabled, "mobileEnabled");
                if s.mobile_enabled {
                    if let Some(url) = info.urls.get(self.picked_host).or_else(|| info.urls.first()).cloned() {
                        ui.add_space(6.0);
                        ui::hsep(ui);
                        ui.add_space(8.0);
                        // QR code in a white rounded box.
                        let qs = 184.0;
                        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), qs + 24.0), Sense::hover());
                        let box_rect = Rect::from_center_size(rect.center(), vec2(qs + 24.0, qs + 24.0));
                        ui.painter().rect_filled(box_rect, CornerRadius::same(14), Color32::WHITE);
                        if let Some(m) = qr_matrix(&url) {
                            let n = m.len() as f32;
                            let cell = qs / n;
                            let ox = rect.center().x - qs * 0.5;
                            let oy = rect.center().y - qs * 0.5;
                            let dark = ui::c(0x111111);
                            for (y, row) in m.iter().enumerate() {
                                for (x, on) in row.iter().enumerate() {
                                    if *on {
                                        let r = Rect::from_min_size(
                                            pos2((ox + x as f32 * cell).floor(), (oy + y as f32 * cell).floor()),
                                            vec2(cell.ceil(), cell.ceil()),
                                        );
                                        ui.painter().rect_filled(r, 0.0, dark);
                                    }
                                }
                            }
                        }
                        ui.add_space(8.0);
                        centered_para(ui, "Pindai dengan kamera HP, atau buka alamat ini di browser:", 12.5, p_muted(ui));
                        ui.add_space(2.0);
                        ui.add(
                            Label::new(RichText::new(&url).size(12.5).color(p_accent(ui)))
                                .selectable(true)
                                .wrap(),
                        );
                        ui.add_space(6.0);
                        let copied = matches!(&self.copied, Some((k, t)) if k == "mobile-url" && t.elapsed().as_millis() <= 1_500);
                        let face = if copied { "Tersalin" } else { "Salin alamat" };
                        ui.allocate_ui_with_layout(vec2(ui.available_width(), 30.0), Layout::top_down(Align::Center), |ui| {
                            if ui::btn_small(ui, face, Btn::Soft, true, false).clicked() {
                                copy_url = Some(url.clone());
                            }
                        });
                    }
                    ui.add_space(6.0);
                    let idle = "Belum ada HP yang terhubung".to_string();
                    server_status(ui, &info, &idle, |n| format!("{n} perangkat terhubung"));
                }
            },
        );
        if let Some(v) = toggle {
            self.patch(ctx, |st| st.mobile_enabled = v);
        }
        if let Some(url) = copy_url {
            ctx.copy_text(url);
            self.copied = Some(("mobile-url".into(), Instant::now()));
            ctx.request_repaint_after(Duration::from_millis(100));
        }

        if s.mobile_enabled && info.urls.len() > 1 {
            group_with(
                ui,
                Some("Jaringan"),
                Some("Komputer ini tersambung ke beberapa jaringan. Bila halaman tidak terbuka di HP, coba alamat lain."),
                |ui| {
                    for (i, u) in info.urls.iter().enumerate() {
                        if radio_row(ui, &host_of(u), i == self.picked_host) {
                            new_pick = Some(i);
                        }
                    }
                },
            );
        }
        if let Some(i) = new_pick {
            self.picked_host = i;
        }

        if s.mobile_enabled {
            group_with(ui, Some("Tidak bisa dibuka di HP?"), None, |ui| {
                ui::steps(
                    ui,
                    &[
                        "Pastikan HP memakai WiFi yang sama, bukan data seluler.",
                        "Bila Windows menampilkan izin Firewall, pilih Izinkan untuk jaringan pribadi.",
                        "WiFi tamu atau WiFi umum sering memblokir sambungan antar perangkat.",
                    ],
                );
            });
            let mut reset = false;
            group_with(
                ui,
                Some("Keamanan"),
                Some("Siapa pun di WiFi yang sama dan punya alamat ini bisa membaca komentar, tetapi tidak bisa mengendalikan aplikasi."),
                |ui| {
                    reset = row_button(ui, "Ganti kode alamat", Some("HP yang sedang terhubung akan terputus"), "Ganti", Btn::Soft);
                },
            );
            if reset {
                self.patch(ctx, |st| st.mobile_token = Some(new_short_token()));
                self.mobile.kick();
                self.refresh_servers();
            }
        }
    }
}

fn p_muted(ui: &Ui) -> Color32 {
    ui::upal(ui).muted
}

fn p_accent(ui: &Ui) -> Color32 {
    ui::upal(ui).accent
}

/// Status line of an embedded web server: error (danger), active clients (ok) or idle (muted).
pub(crate) fn server_status(ui: &mut Ui, info: &ServerInfo, idle: &str, active: impl Fn(usize) -> String) {
    let p = *ui::upal(ui);
    let Some(err) = info.error.as_deref().filter(|e| !e.trim().is_empty()) else {
        let (dot, text) = if info.enabled && info.clients > 0 {
            (p.ok, active(info.clients))
        } else if info.enabled {
            (p.muted, idle.to_string())
        } else {
            return;
        };
        status_line(ui, dot, &text);
        return;
    };
    let err = err.to_string();
    status_line(ui, p.danger, &err);
}

fn status_line(ui: &mut Ui, dot: Color32, text: &str) {
    let p = *ui::upal(ui);
    let w = ui.available_width();
    let g = ui::lay_wrap(ui, text, 12.0, p.muted, (w - 20.0).max(60.0));
    let h = g.size().y.max(16.0);
    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    ui.painter().circle_filled(pos2(rect.left() + 7.0, rect.top() + h * 0.5), 3.5, dot);
    ui.painter().galley(pos2(rect.left() + 18.0, rect.top() + (h - g.size().y) * 0.5), g, p.muted);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_format_without_trailing_zero() {
        assert_eq!(fmt_num(13.0), "13");
        assert_eq!(fmt_num(13.5), "13.5");
        assert_eq!(fmt_num(20.0), "20");
    }

    #[test]
    fn host_extraction_handles_ports_and_paths() {
        assert_eq!(host_of("http://192.168.1.5:38480/?token=abc"), "192.168.1.5");
        assert_eq!(host_of("http://my-pc.local:38480/"), "my-pc.local");
        assert_eq!(host_of("http://[fe80::1]:38480/"), "[fe80::1]");
    }

    #[test]
    fn qr_matrix_has_finder_patterns() {
        let m = qr_matrix("http://192.168.1.5:38480/?token=abcdefghjk").expect("qr");
        let n = m.len();
        assert!(n >= 21);
        assert!(m.iter().all(|r| r.len() == n));
        // Top-left finder pattern: 7x7 dark border with 3x3 dark centre.
        assert!(m[0][0] && m[0][6] && m[6][0] && m[6][6]);
        assert!(!m[1][1]);
        assert!(m[2][2] && m[3][3] && m[4][4]);
    }
}
