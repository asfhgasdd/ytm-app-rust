#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod config;
mod discord_rpc;
mod fonts;
mod hotkeys;
mod images;
mod model;
mod offline;
mod popup;
mod render;
mod tray;
mod ui;
mod video;
#[cfg(windows)]
mod video_mf;
mod ytmusic;

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();

    // Keep Tokio thread pool compact (2 worker threads) for ultra-low RAM footprint
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .thread_name("ytm-async")
        .build()
        .expect("Failed creating Tokio runtime");

    ui::run_app(rt);
}
