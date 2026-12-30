fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/icon.ico");
        // ponytail: embed ikon hanya jika windres tersedia (GNU toolchain tanpa MinGW binutils dilewati).
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
            let found = std::process::Command::new("windres")
                .arg("--version")
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
                || std::process::Command::new("x86_64-w64-mingw32-windres")
                    .arg("--version")
                    .output()
                    .map(|o| o.status.success())
                    .unwrap_or(false);
            if !found {
                println!("cargo:warning=windres tidak ditemukan; ikon exe tidak di-embed");
                return;
            }
        }
        winresource::WindowsResource::new()
            .set_icon("assets/icon.ico")
            .compile()
            .expect("gagal embed ikon exe");
    }
}
