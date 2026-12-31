# Changelog

Semua perubahan penting dicatat di file ini. Format mengikuti [Keep a Changelog](https://keepachangelog.com/id/1.1.0/) dan proyek ini memakai [Semantic Versioning](https://semver.org/lang/id/).

## [1.3.4] - 2026-12-31

### Ditambahkan

- Pembaruan dalam aplikasi di Pengaturan → Pembaruan: tombol "Perbarui sekarang" mengunduh aset rilis sesuai OS dengan progres, memasangnya (installer senyap di Windows; `.deb` via `pkexec` atau ganti binary portable di Linux), lalu menjalankan ulang aplikasi.

### Diperbaiki

- Pemeriksaan pembaruan kini memakai repo rilis `zallekun/live-comment-overlay` (sebelumnya masih menunjuk repo upstream).

## [1.3.3] - 2026-12-30

### Diperbaiki

- Emote TikTok dengan kode baru (set Rocky/Rosie/Jollie/Sage, mis. `[rockyproud]`) dan alias emoji lama kini dikonversi ke emoji Unicode, bukan tampil sebagai teks kode.
- Jumlah penonton TikTok diambil dari `room/info` saat tersambung lalu diperbarui tiap 15 detik, sehingga tetap tampil walau TikTok tidak mengirim event `RoomUserSeq`.

## [1.3.2] - 2026-12-30

### Diperbaiki

- Ikon exe Windows di-embed lewat `build.rs` (`winresource` + `assets/icon.ico`) sehingga shortcut Start Menu/Desktop dan file exe menampilkan ikon aplikasi.
- Paket `.deb` menjalankan `gtk-update-icon-cache` dan `update-desktop-database` saat dipasang agar ikon langsung muncul di menu aplikasi.

## [1.3.1] - 2026-12-30

### Ditambahkan

- Installer Windows (`live-comment-overlay-windows-x86_64-setup.exe`, Inno Setup, per-user tanpa admin, shortcut Start Menu/Desktop, uninstaller).
- Paket Debian/Ubuntu (`live-comment-overlay_<versi>_amd64.deb`) dengan desktop entry dan ikon.
- Ikon aplikasi baru (`assets/icon.png`, `assets/icon.ico`) dan tangkapan layar/preview di README.

### Diubah

- Build rilis Linux dijalankan di Ubuntu 22.04 agar kompatibel dengan distro dengan glibc lebih lama.

## [1.3.0] - 2026-12-30

Rilis awal port native Rust dari live-comment-overlay v1.3.0.

### Ditambahkan

- Chat live TikTok, YouTube, Twitch, dan Kick hingga 6 sumber dengan status koneksi dan diagnostik per sumber.
- Overlay desktop always-on-top (opacity, click-through, ukuran/posisi tersimpan, animasi, tray Windows).
- Tombol cepat global `Ctrl+Shift+O` dan `Ctrl+Shift+C`.
- Server overlay OBS lokal di `http://127.0.0.1:38457/overlay`.
- Halaman monitor HP lewat WiFi dengan QR dan token yang bisa diganti.
- Pengaturan kompatibel versi Electron (`settings.json`), termasuk override folder data via `LCO_DATA_DIR`.
- Foto profil asli di daftar komentar native dengan cache tekstur dan fallback inisial.
- Halaman Pengaturan → Pembaruan: cek versi GitHub Releases, catatan rilis, tautan halaman rilis, dan opsi cek saat aplikasi dibuka.
- Penjaga single-instance per folder data (named mutex di Windows, `flock` di Unix).
- Workflow GitHub Actions untuk CI (test Windows + Linux) dan rilis otomatis berbasis tag.
