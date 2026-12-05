#![cfg_attr(
    all(windows, feature = "desktop", not(test)),
    windows_subsystem = "windows"
)]

mod area;
#[cfg(feature = "ble")]
mod ble_connection;
mod breaks;
#[cfg(feature = "desktop")]
mod cli;
mod core;
#[cfg(feature = "desktop")]
mod device;
mod editor;
#[cfg(feature = "ble")]
mod p0;
#[cfg(feature = "ble")]
mod p2;
mod picture;
#[cfg(any(feature = "desktop", test))]
mod print_job;

#[cfg(feature = "desktop")]
mod quality;
mod raster;
mod retired;
#[cfg(feature = "desktop")]
mod service;
mod stock;
mod storage;
mod symbol;
mod table;
mod text_layout;
mod thermal_font;
#[cfg(feature = "desktop")]
mod ui;
mod workbook;

#[cfg(feature = "desktop")]
fn main() {
    let cli = std::env::args_os().nth(1).is_some_and(|first| {
        !(cfg!(target_os = "macos") && first.to_string_lossy().starts_with("-psn_"))
    });
    let data = storage::path("")
        .and_then(|dir| {
            std::fs::create_dir_all(&dir)
                .and_then(|_| tempfile::NamedTempFile::new_in(&dir))
                .map_err(|e| format!("无法写入 {}：{e}", dir.display()))?;
            retired::clean_library(&dir)?;
            Ok(dir)
        })
        .unwrap_or_else(|reason| {
            if !cli {
                rfd::MessageDialog::new()
                    .set_title("无法打开本机数据")
                    .set_description(&reason)
                    .set_level(rfd::MessageLevel::Error)
                    .show();
            }
            eprintln!("{reason}");
            std::process::exit(1);
        });
    if cli {
        #[cfg(windows)]
        {
            #[link(name = "kernel32")]
            extern "system" {
                fn AttachConsole(process: u32) -> i32;
            }
            unsafe {
                AttachConsole(u32::MAX);
            }
        }
        if let Err(reason) = cli::run() {
            eprintln!("{reason}");
            std::process::exit(1);
        }
        return;
    }
    use dioxus::desktop::{Config, LogicalSize, WindowBuilder};
    dioxus::LaunchBuilder::desktop()
        .with_cfg(
            Config::new()
                .with_data_directory(data.join("webview"))
                .with_exits_when_last_window_closes(true)
                .with_window(
                    WindowBuilder::new()
                        .with_title(env!("CARGO_PKG_NAME"))
                        .with_maximized(true)
                        .with_inner_size(LogicalSize::new(1240.0, 830.0))
                        .with_min_inner_size(LogicalSize::new(520.0, 560.0)),
                ),
        )
        .launch(ui::App);
}
#[cfg(not(feature = "desktop"))]
fn main() {
    eprintln!("Rebuild with the desktop feature enabled.");
}
