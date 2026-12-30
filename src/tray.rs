//! System tray icon (Windows). On other platforms tray support is a no-op and the shortcut keys remain available.
//! Mirrors the Electron tray menu: toggle overlay, click-through, memory usage and quit.

/// Actions requested by the user from the tray.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayAction {
    ToggleVisible,
    SetClickThrough(bool),
    Quit,
}

/// Decode a PNG into `(rgba, width, height)`.
pub fn load_icon_rgba(data: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(data));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let raw = &buf[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => raw.to_vec(),
        png::ColorType::Rgb => raw.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => raw.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        png::ColorType::Grayscale => raw.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return None,
    };
    Some((rgba, info.width, info.height))
}

#[cfg(target_os = "windows")]
mod platform {
    use super::{TrayAction, load_icon_rgba};
    use tray_icon::menu::{CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

    const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

    pub struct Tray {
        icon: TrayIcon,
        toggle: MenuItem,
        click: CheckMenuItem,
        mem: MenuItem,
        quit: MenuItem,
        last: (bool, bool, Option<u64>),
    }

    impl Tray {
        pub fn new() -> Option<Self> {
            let toggle = MenuItem::with_id("toggle", "Sembunyikan overlay", true, None);
            let click = CheckMenuItem::with_id("clickthrough", "Click-through (Ctrl+Shift+C)", true, false, None);
            let sep1 = PredefinedMenuItem::separator();
            let mem = MenuItem::with_id("mem", "Memori aplikasi: - MB", false, None);
            let sep2 = PredefinedMenuItem::separator();
            let quit = MenuItem::with_id("quit", "Keluar", true, None);
            let items: [&dyn IsMenuItem; 6] = [&toggle, &click, &sep1, &mem, &sep2, &quit];
            let menu = Menu::with_items(&items).ok()?;

            let mut builder = TrayIconBuilder::new()
                .with_tooltip("Live Comment Overlay")
                .with_menu(Box::new(menu))
                .with_menu_on_left_click(false);
            if let Some((rgba, w, h)) = load_icon_rgba(ICON_PNG) {
                if let Ok(icon) = tray_icon::Icon::from_rgba(rgba, w, h) {
                    builder = builder.with_icon(icon);
                }
            }
            let icon = builder.build().ok()?;
            Some(Self {
                icon,
                toggle,
                click,
                mem,
                quit,
                last: (true, false, None),
            })
        }

        pub fn poll(&mut self) -> Vec<TrayAction> {
            let mut out = Vec::new();
            while let Ok(ev) = MenuEvent::receiver().try_recv() {
                if &ev.id == self.toggle.id() {
                    out.push(TrayAction::ToggleVisible);
                } else if &ev.id == self.click.id() {
                    out.push(TrayAction::SetClickThrough(self.click.is_checked()));
                } else if &ev.id == self.quit.id() {
                    out.push(TrayAction::Quit);
                }
            }
            while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
                // A double click also produces two normal clicks; only handle `Click` to avoid toggling three times.
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = ev
                {
                    out.push(TrayAction::ToggleVisible);
                }
            }
            out
        }

        pub fn set_state(&mut self, visible: bool, click_through: bool, mem_mb: Option<u64>) {
            if self.last == (visible, click_through, mem_mb) {
                return;
            }
            self.last = (visible, click_through, mem_mb);
            self.toggle.set_text(if visible { "Sembunyikan overlay" } else { "Tampilkan overlay" });
            if self.click.is_checked() != click_through {
                self.click.set_checked(click_through);
            }
            let mem_text = match mem_mb {
                Some(n) => format!("Memori aplikasi: {n} MB"),
                None => "Memori aplikasi: - MB".to_string(),
            };
            self.mem.set_text(mem_text);
            let tip = if click_through {
                "Live Comment Overlay (click-through aktif)"
            } else {
                "Live Comment Overlay"
            };
            let _ = self.icon.set_tooltip(Some(tip));
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod platform {
    use super::TrayAction;

    pub struct Tray;

    impl Tray {
        pub fn new() -> Option<Self> {
            None
        }
        pub fn poll(&mut self) -> Vec<TrayAction> {
            Vec::new()
        }
        pub fn set_state(&mut self, _visible: bool, _click_through: bool, _mem_mb: Option<u64>) {}
    }
}

pub use platform::Tray;
