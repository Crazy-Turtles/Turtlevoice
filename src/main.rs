#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod audio;
mod config;
mod dsp;
mod plugin;
mod rack;
mod speex;
mod state;
mod ui;

fn main() {
    env_logger::init();
    app::run();
}
