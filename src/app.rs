use std::sync::Arc;
use std::time::Duration;

use gpui::{AppContext, Context, TaskExt};
use gpui_platform::application;

use crate::audio::AudioEngine;
use crate::config::Filters;
use crate::state::ConfigStore;

pub struct AppState {
    pub audio: Arc<AudioEngine>,
    pub side: usize,
    pub selected_device: Option<String>,
    pub recording: bool,
    pub elapsed_seconds: u32,
    pub error_message: Option<String>,
    pub save_path: Option<String>,
    pub initialized: bool,
    pub busy: bool,
    dirty: bool,
    pub drag: Option<crate::ui::Drag>,
}

impl AppState {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let store = ConfigStore::new();
        let config = store.load();
        let audio = Arc::new(AudioEngine::new(config));

        // Defer heavy audio init to background so window shows immediately
        let audio_clone = audio.clone();
        cx.spawn(async move |this, cx| {
            // Run blocking audio init on background executor
            cx.background_executor()
                .spawn(async move {
                    audio_clone.enumerate_devices_public();

                    // Auto-enable all devices on first run
                    let needs_init = {
                        let cfg = audio_clone.config.read();
                        cfg.devices.is_empty()
                    };
                    if needs_init {
                        let device_names: Vec<String> = {
                            let devices = audio_clone.devices.read();
                            devices.iter().map(|d| d.name.clone()).collect()
                        };
                        {
                            let mut cfg = audio_clone.config.write();
                            for name in device_names {
                                cfg.devices.push(crate::config::DeviceState {
                                    name,
                                    enabled: true,
                                    filters: Filters::default(),
                                    mono_channels: None,
                                    track_index: 0,
                                });
                            }
                        }
                        audio_clone.enumerate_devices_public();
                    }

                    // Start monitoring enabled devices
                    let devices = audio_clone.devices.read().clone();
                    for dev in &devices {
                        if dev.state.as_ref().map(|s| s.enabled).unwrap_or(false) {
                            let _ = audio_clone.start_monitor(&dev.name);
                        }
                    }
                })
                .await;
            let _ = this.update(cx, |state, cx| {
                state.initialized = true;
                // Auto-select first device
                let devices = state.audio.devices.read();
                state.selected_device = devices.first().map(|d| d.name.clone());
                drop(devices);
                cx.notify();
            });
        })
        .detach();

        // Timer for UI updates (elapsed time, level refresh)
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
            if this
                .update(cx, |state, cx| {
                    state.tick(cx);
                })
                .is_err()
            {
                break;
            }
        })
        .detach();

        Self {
            audio,
            side: 0,
            selected_device: None,
            recording: false,
            elapsed_seconds: 0,
            error_message: None,
            save_path: None,
            initialized: false,
            busy: false,
            dirty: false,
            drag: None,
        }
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        if self.dirty && self.drag.is_none() {
            self.persist();
        }
        if self.initialized {
            let devices = self.audio.devices.read();
            if !devices
                .iter()
                .any(|d| Some(&d.name) == self.selected_device.as_ref())
            {
                self.selected_device = devices.first().map(|d| d.name.clone());
                self.drag = None;
            }
        }
        if self.recording && !self.busy {
            if let Some(session) = self.audio.recording.read().as_ref() {
                self.elapsed_seconds = session.start_time.elapsed().as_secs() as u32;
            }
        }
        cx.notify();
    }

    pub fn toggle_device(&mut self, name: &str, cx: &mut Context<Self>) {
        if self.busy || self.recording || !self.initialized {
            return;
        }
        let devices = self.audio.devices.read().clone();
        let dev = devices.iter().find(|d| d.name == name);
        let currently_enabled = dev
            .and_then(|d| d.state.as_ref())
            .map(|s| s.enabled)
            .unwrap_or(false);
        let new_enabled = !currently_enabled;

        self.audio.toggle_device(name, new_enabled);

        {
            let mut devs = self.audio.devices.write();
            if let Some(d) = devs.iter_mut().find(|d| d.name == name) {
                let mut state = d
                    .state
                    .clone()
                    .unwrap_or_else(|| crate::config::DeviceState {
                        name: name.to_string(),
                        enabled: false,
                        filters: Filters::default(),
                        mono_channels: None,
                        track_index: 0,
                    });
                state.enabled = new_enabled;
                d.state = Some(state);
            }
        }

        if new_enabled {
            let audio = self.audio.clone();
            let name_owned = name.to_string();
            cx.background_executor()
                .spawn(async move {
                    let _ = audio.start_monitor(&name_owned);
                })
                .detach();
        } else {
            self.audio.stop_monitor(name);
        }

        if let Err(err) = self.audio.save_config() {
            self.error_message = Some(err);
        }
        cx.notify();
    }

    pub fn update_filters(&mut self, name: &str, filters: Filters, cx: &mut Context<Self>) {
        let side = self
            .audio
            .devices
            .read()
            .iter()
            .find(|d| d.name == name && d.is_split())
            .map(|_| self.side);
        self.apply_filters(name, side, filters, cx);
    }
    pub fn apply_filters(
        &mut self,
        name: &str,
        side: Option<usize>,
        filters: Filters,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let updated = self.audio.update_device_filters(name, side, filters);
        if let Some(d) = self
            .audio
            .devices
            .write()
            .iter_mut()
            .find(|d| d.name == name)
        {
            d.state = Some(updated);
        }
        self.dirty = true;
        cx.notify();
    }

    fn persist(&mut self) {
        if let Err(err) = self.audio.save_config() {
            self.error_message = Some(err);
        }
        self.dirty = false;
    }
    pub fn transport(&mut self, cx: &mut Context<Self>) {
        if self.busy || !self.initialized {
            return;
        }
        let stopping = self.recording;
        self.busy = true;
        self.error_message = None;
        self.save_path = None;
        let audio = self.audio.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    if stopping {
                        audio.stop_recording().map(Some)
                    } else {
                        let result = audio.start_recording();
                        if result.is_err() {
                            audio.resume_monitors();
                        }
                        result.map(|_| None)
                    }
                })
                .await;
            let _ = this.update(cx, |state, cx| {
                state.busy = false;
                state.recording = false;
                match result {
                    Ok(Some(path)) => state.save_path = Some(path.display().to_string()),
                    Ok(None) => {
                        state.recording = true;
                        state.elapsed_seconds = 0;
                    }
                    Err(e) => state.error_message = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn refresh_devices(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.recording || !self.initialized {
            return;
        }
        self.initialized = false;
        let audio = self.audio.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .spawn(async move {
                    audio.enumerate_devices_public();
                    audio.resume_monitors();
                })
                .await;
            let _ = this.update(cx, |state, cx| {
                state.initialized = true;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
pub fn run() {
    application()
        .with_quit_mode(gpui::QuitMode::LastWindowClosed)
        .run(|cx: &mut gpui::App| {
            let bounds =
                gpui::Bounds::centered(None, gpui::size(gpui::px(1100.0), gpui::px(720.0)), cx);
            cx.open_window(
                gpui::WindowOptions {
                    window_min_size: Some(gpui::size(gpui::px(730.), gpui::px(480.))),
                    window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                    titlebar: Some(gpui::TitlebarOptions {
                        title: Some("TurtleVoice".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                |window, cx| {
                    let view = cx.new(AppState::new);
                    let weak = view.downgrade();
                    window.on_window_should_close(cx, move |_, cx| {
                        weak.update(cx, |state, cx| {
                            if state.busy {
                                return false;
                            }
                            if state.recording {
                                state.transport(cx);
                                return false;
                            }
                            if state.dirty {
                                state.persist();
                            }
                            state.audio.shutdown();
                            true
                        })
                        .unwrap_or(true)
                    });
                    view
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}
