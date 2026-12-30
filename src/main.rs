#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

mod app;
mod avatars;
mod feed;
mod model;
mod services;
mod settings;
mod single_instance;
mod tray;
mod ui;
mod updater;
mod view_main;
mod view_obs;
mod view_settings;
mod web;

use std::sync::Arc;
use std::time::Duration;

use eframe::egui;

use crate::app::{App, AppDeps, DEFAULT_H, DEFAULT_W, MIN_H, MIN_W};
use crate::feed::LiveFeed;
use crate::services::{Services, UA};
use crate::settings::SettingsStore;
use crate::web::{Page, Scope, ServerOpts, WebServer};

fn load_icon() -> Option<egui::IconData> {
    let (rgba, width, height) = tray::load_icon_rgba(include_bytes!("../assets/icon.png"))?;
    Some(egui::IconData { rgba, width, height })
}

fn main() {
    // Held for the whole process lifetime; the OS releases the lock when the process exits.
    let Some(_instance) = single_instance::SingleInstance::acquire() else {
        return;
    };
    let store = Arc::new(SettingsStore::open());
    let settings = store.get();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("gagal membuat runtime tokio");
    let client = reqwest::Client::builder()
        .user_agent(UA)
        .connect_timeout(Duration::from_secs(15))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());

    let feed = Arc::new(LiveFeed::new(settings.sources.clone()));
    let services = Services::new(feed.clone(), client.clone(), rt.handle().clone());
    let overlay = Arc::new(WebServer::new(
        ServerOpts {
            scope: Scope::Local,
            port: 38457,
            path: "/overlay",
            page: Page::Overlay,
        },
        feed.clone(),
        store.clone(),
    ));
    let mobile = Arc::new(WebServer::new(
        ServerOpts {
            scope: Scope::Lan,
            port: 38480,
            path: "/",
            page: Page::Mobile,
        },
        feed.clone(),
        store.clone(),
    ));

    if settings.overlay_enabled {
        let web = overlay.clone();
        rt.spawn(async move {
            web.apply(true).await;
        });
    }
    if settings.mobile_enabled {
        let web = mobile.clone();
        rt.spawn(async move {
            web.apply(true).await;
        });
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([DEFAULT_W, DEFAULT_H])
        .with_min_inner_size([MIN_W, MIN_H])
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_title("Live Comment Overlay");
    if let Some(b) = settings.bounds {
        if app::bounds_visible(&b) {
            viewport = viewport
                .with_inner_size([b.width as f32, b.height as f32])
                .with_position([b.x as f32, b.y as f32]);
        }
    }
    if let Some(icon) = load_icon() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        hardware_acceleration: if settings.disable_gpu {
            eframe::HardwareAcceleration::Off
        } else {
            eframe::HardwareAcceleration::Preferred
        },
        ..Default::default()
    };

    let deps = AppDeps {
        client,
        store: store.clone(),
        feed: feed.clone(),
        services: services.clone(),
        overlay: overlay.clone(),
        mobile: mobile.clone(),
        rt: rt.handle().clone(),
    };
    let result = eframe::run_native(
        "Live Comment Overlay",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(cc, deps)))),
    );
    if let Err(e) = result {
        eprintln!("gagal menjalankan jendela: {e}");
    }

    // Tidy up: stop every connector and close the embedded web servers before the runtime goes away.
    services.stop_all();
    let _ = rt.block_on(async {
        overlay.apply(false).await;
        mobile.apply(false).await;
    });
    rt.shutdown_timeout(Duration::from_millis(800));
}
