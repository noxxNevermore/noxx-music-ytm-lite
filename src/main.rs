#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

mod app;
mod audio;
mod audio_cache;
mod config;
mod cover_cache;
mod discord_rpc;
mod history;
mod lyrics;
mod media;
mod single_instance;
mod tray;
mod ui;
mod ytm;
mod ytm_auth;

use anyhow::{bail, Result};
use iced::{Settings, Size};

use crate::app::AppState;

async fn run_interactive_login() -> Result<()> {
    if ytm::is_logged_in().await? {
        println!(
            "Already logged in (token stored in {}).",
            ytm::storage_dir().display()
        );
        return Ok(());
    }

    let code = ytm::start_device_login().await?;
    println!("=== YouTube Account Login ===");
    println!("1. Open: {}", code.verification_url);
    println!("2. Enter code: {}", code.user_code);
    println!("Waiting for confirmation in browser...");

    ytm::finish_device_login(&code).await?;
    println!(
        "Login successful! Session saved in {}.",
        ytm::storage_dir().display()
    );
    Ok(())
}

fn run_cli_command(cmd: &str) -> Result<()> {
    #[cfg(target_os = "windows")]
    unsafe {
        let _ = windows_sys::Win32::System::Console::AttachConsole(
            windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS,
        );
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    rt.block_on(async move {
        match cmd {
            "login" => run_interactive_login().await,
            "cookies" => {
                let Some(path) = std::env::args().nth(2) else {
                    bail!("usage: ytm-lite cookies <path-to-cookies.txt>");
                };
                ytm::set_cookies_from_file(std::path::Path::new(&path)).await?;
                println!(
                    "YouTube cookies saved in {}.",
                    ytm::storage_dir().display()
                );
                Ok(())
            }
            "logout" => {
                ytm::logout().await?;
                println!("Logged out.");
                Ok(())
            }
            _ => unreachable!(),
        }
    })
}

struct CompactTokioExecutor(tokio::runtime::Runtime);

impl iced::Executor for CompactTokioExecutor {
    fn new() -> std::io::Result<Self> {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .max_blocking_threads(4)
            .enable_all()
            .build()
            .map(Self)
    }

    fn spawn(&self, future: impl std::future::Future<Output = ()> + Send + 'static) {
        drop(self.0.spawn(future));
    }

    fn enter<R>(&self, f: impl FnOnce() -> R) -> R {
        let _guard = self.0.enter();
        f()
    }
}

fn main() -> Result<()> {
    if let Some(arg) = std::env::args().nth(1) {
        if matches!(arg.as_str(), "login" | "cookies" | "logout") {
            return run_cli_command(&arg);
        }
    }

    let (_single_instance_guard, single_instance_rx) = match single_instance::acquire() {
        single_instance::AcquireResult::Primary { guard, wakeup_rx } => (guard, wakeup_rx),
        single_instance::AcquireResult::SecondaryNotified => return Ok(()),
    };

    if std::env::var_os("WGPU_BACKEND").is_none() {
        std::env::set_var("WGPU_BACKEND", "gl");
    }
    if std::env::var_os("WGPU_POWER_PREF").is_none() {
        std::env::set_var("WGPU_POWER_PREF", "low");
    }

    let settings = Settings {
        default_font: ui::theme::system_font(),
        ..Settings::default()
    };

    let app_icon = load_app_icon();

    iced::application(AppState::title, AppState::update, AppState::view)
        .executor::<CompactTokioExecutor>()
        .settings(settings)
        .window(iced::window::Settings {
            size: Size::new(960.0, 640.0),
            min_size: Some(Size::new(720.0, 480.0)),
            decorations: false,
            exit_on_close_request: false,
            icon: app_icon,
            ..iced::window::Settings::default()
        })
        .centered()
        .theme(AppState::theme)
        .subscription(AppState::subscription)
        .run_with(move || AppState::boot_with_wakeup(Some(single_instance_rx)))
        .map_err(|err| anyhow::anyhow!("failed to run iced application: {err}"))
}

fn load_app_icon() -> Option<iced::window::Icon> {
    const ICON_PNG: &[u8] = include_bytes!("../No Internet Connectionmin.png");
    let img = image::load_from_memory(ICON_PNG).ok()?;
    let rgba = img
        .resize_exact(64, 64, image::imageops::FilterType::Triangle)
        .to_rgba8()
        .into_raw();
    iced::window::icon::from_rgba(rgba, 64, 64).ok()
}
