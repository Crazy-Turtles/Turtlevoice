#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod audio;
mod config;
mod dsp;
mod plugin;
mod podcast;
mod rack;
mod speex;
mod state;
mod ui;

fn main() {
    env_logger::init();
    if std::env::args().nth(1).as_deref() == Some("--licenses") {
        println!(
            "{}",
            concat!(
                include_str!("../vendor/whisper-LICENSE"),
                include_str!("../vendor/whisper-model-LICENSE"),
                include_str!("../vendor/DeepFilterNet-LICENSE"),
                include_str!("../vendor/FFmpeg-GPLv3.txt"),
                include_str!("../vendor/speexdsp/COPYING")
            )
        );
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--self-test") {
        audio::studio::self_check();
        return;
    }
    app::run();
}
