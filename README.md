<p align="center">
  <img src="assets/icon.png" alt="Ikon Live Comment Overlay" width="128" height="128">
</p>

<h1 align="center">Live Comment Overlay</h1>
<p align="center"><em>Native Rust — tanpa Electron/Node</em></p>

[![CI](https://github.com/zallekun/live-comment-overlay/actions/workflows/ci.yml/badge.svg)](https://github.com/zallekun/live-comment-overlay/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/zallekun/live-comment-overlay)](https://github.com/zallekun/live-comment-overlay/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

Port native Rust dari [live-comment-overlay](https://github.com/MasAjie12/live-comment-overlay) (v1.3.0): chat live TikTok, YouTube, Twitch, dan Kick untuk overlay desktop, OBS Browser Source, dan halaman monitor HP. Tanpa Electron/Node — satu binary Rust.

![Preview Live Comment Overlay](assets/screenshots/preview-hero.png)

## Tangkapan Layar

| Tampilan utama | Pengaturan |
| --- | --- |
| ![Tampilan utama](assets/screenshots/main.png) | ![Pengaturan](assets/screenshots/settings.png) |

| Overlay OBS | Pantau lewat HP |
| --- | --- |
| ![Overlay OBS](assets/screenshots/overlay-obs.png) | ![Pantau lewat HP](assets/screenshots/pantau-hp.png) |

| Pembaruan |
| --- |
| ![Pembaruan](assets/screenshots/pembaruan.png) |

## Unduh

Ambil binary terbaru di [halaman Releases](https://github.com/zallekun/live-comment-overlay/releases/latest):

- Windows: `live-comment-overlay-windows-x86_64-setup.exe` (installer per-user, tanpa admin) atau `live-comment-overlay-windows-x86_64.zip` (portable).
- Linux: `live-comment-overlay-linux-amd64.deb` (Debian/Ubuntu, terpasang di menu aplikasi) atau `live-comment-overlay-linux-x86_64.tar.gz` (portable).

Pasang `.deb`:

```bash
sudo apt install ./live-comment-overlay-linux-amd64.deb
```

## Fitur

- Hingga 6 sumber komentar (TikTok, YouTube, Twitch, Kick) dengan status koneksi dan diagnostik per sumber.
- Overlay desktop always-on-top: opacity, click-through, ukuran & posisi tersimpan, tearing/animasi, ikon tray (Windows).
- Tombol cepat global: `Ctrl+Shift+O` tampil/sembunyi overlay, `Ctrl+Shift+C` click-through. (Tray hanya di Windows; tombol cepat tetap jalan di OS lain.)
- Overlay OBS lewat server lokal: `http://127.0.0.1:38457/overlay` (Browser Source).
- Halaman monitor HP lewat WiFi: `http://<IP-LAN>:38480/?token=<token>` plus QR di Pengaturan → Pantau lewat HP. Token bisa diganti dari halaman itu.
- Foto profil asli di daftar komentar native (diunduh dari URL avatar, crop lingkaran 96×96; inisial jadi fallback saat memuat/gagal).
- Halaman Pengaturan → Pembaruan: cek versi terbaru di GitHub Releases, catatan rilis, tombol "Perbarui sekarang" (unduh + pasang + jalankan ulang otomatis), tombol "Halaman rilis" ke browser, dan opsi "Periksa saat aplikasi dibuka" (cek 8 detik setelah start).
- Satu instance saja per folder data: instance kedua di Windows menampilkan dialog info lalu keluar; di Unix memakai kunci `flock` di `<data_dir>/single-instance.lock`.
- Pengaturan kompatibel dengan versi Electron: `%APPDATA%\live-comment-overlay\settings.json` (Windows) atau `~/.config/live-comment-overlay/settings.json` (Linux/macOS). Override folder data dengan env `LCO_DATA_DIR`.

## Build di Windows (tanpa Visual Studio/MSVC)

Butuh toolchain GNU: `rustup default stable-x86_64-pc-windows-gnu` dan MinGW-w64 (MSYS2) untuk `dlltool.exe`/`as.exe` serta DLL-nya. Salin dari `msys64\ucrt64\bin` (atau `mingw64\bin`) ke:

```
%USERPROFILE%\.rustup\toolchains\stable-x86_64-pc-windows-gnu\lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained
```

file `dlltool.exe`, `as.exe`, `libiconv-2.dll`, `libintl-8.dll` (dan DLL dependensi lain yang diminta). Lalu build:

```powershell
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:USERPROFILE\.rustup\toolchains\stable-x86_64-pc-windows-gnu\lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained;$env:Path"
cargo build --release
```

Hasil: `target\release\live-comment-overlay.exe`. Tutup aplikasi yang sedang jalan sebelum rebuild.

Dengan Visual Studio Build Tools (MSVC) terpasang, `cargo build --release` juga jalan langsung.

## Build di Linux

Dependensi sistem (Debian/Ubuntu):

```bash
sudo apt install build-essential pkg-config libssl-dev libx11-dev libxcb1-dev libxkbcommon-dev libwayland-dev libgtk-3-dev libayatana-appindicator3-dev
cargo build --release
```

(Tray di Linux butuh appindicator; tanpa itu overlay dan tombol cepat tetap jalan. Paket nama bisa beda per distro.)

## Test

```bash
cargo test
```

## Rilis

Push tag `vX.Y.Z` (mis. `v1.3.1`) untuk memicu workflow [Release](.github/workflows/release.yml): build Windows + Linux, paket portable, installer Windows (Inno Setup), paket `.deb`, lalu publikasi GitHub Release beserta asetnya. Workflow [CI](.github/workflows/ci.yml) menjalankan `cargo test` di Windows dan Linux untuk setiap push/PR ke `main`.

## Struktur Proyek

```
src/
  main.rs            entry point + penjaga single-instance
  app.rs             state aplikasi, navigasi halaman, loop update
  model.rs           tipe data komentar/sumber/platform
  settings.rs        settings.json kompatibel Electron
  feed.rs            agregasi komentar dari sumber
  services/          klien TikTok, YouTube, Twitch, Kick + emoji
  web.rs             server HTTP lokal (OBS overlay, monitor HP)
  ui.rs / tray.rs / view_*.rs   UI native, overlay desktop, tray
  avatars.rs         unduh + cache foto profil
  updater.rs         cek versi, unduh, dan pasang pembaruan GitHub Releases
  single_instance.rs kunci satu instance (Windows mutex / Unix flock)
assets/web/          aset overlay, monitor HP, dan OBS dari upstream
assets/screenshots/  tangkapan layar untuk README
installer/           skrip installer Windows (Inno Setup)
packaging/linux/     desktop entry untuk paket .deb
.github/workflows/   CI dan release otomatis
```

## Catatan

- Pembaruan tersedia langsung dari menu Pengaturan → Pembaruan ("Perbarui sekarang"): Windows mengunduh installer dan memasangnya senyap, Linux `.deb` memasang lewat `pkexec` (atau `.tar.gz` mengganti binary portable), lalu aplikasi dijalankan ulang. Bila gagal, tautan halaman rilis tetap tersedia.
- Belum ada code signing, jadi Windows SmartScreen bisa memberi peringatan saat pertama jalan.
- Format `settings.json` dan token URL kompatibel dengan versi Electron.

## Lisensi & Kredit

MIT — lihat [LICENSE](LICENSE). Proyek ini adalah port Rust dari [MasAjie12/live-comment-overlay](https://github.com/MasAjie12/live-comment-overlay) oleh AS GAME; aset web di `assets/web/` berasal dari proyek upstream.
