mod presets;
use std::sync::Arc;
use std::time::Duration;

use gpui::{AppContext, Context, TaskExt};
use gpui_platform::application;

use crate::audio::AudioEngine;
use crate::config::Filters;
use crate::state::ConfigStore;

use crate::audio::studio;
pub struct AppState {
    pub project: Option<studio::Project>,
    pub playback: Option<studio::Playback>,
    pub outputs: Vec<(String, String)>,
    pub editors: Vec<crate::plugin::Interface>,
    pub split_plan: Option<crate::audio::split::Plan>,
    pub splitting: bool,
    pub audio: Arc<AudioEngine>,
    pub side: usize,
    pub quality: bool,
    pub picker: bool,
    pub stack_scroll: gpui::ScrollHandle,
    pub selected_device: Option<String>,
    pub recording: bool,
    pub elapsed_seconds: u32,
    pub error_message: Option<String>,
    pub save_path: Option<String>,
    pub notice: Option<String>,
    pub picking_file: bool,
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
            let (outputs, errors) = cx
                .background_executor()
                .spawn(async move {
                    let mut errors = Vec::new();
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
                            if let Err(e) = audio_clone.start_monitor(&dev.name) {
                                errors.push(format!("{}: {e}", dev.name))
                            }
                        }
                    }
                    (audio_clone.outputs(), errors)
                })
                .await;
            let _ = this.update(cx, |state, cx| {
                state.outputs = outputs;
                if !errors.is_empty() {
                    state.error_message = Some(errors.join(", "));
                }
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

        Self::from_audio(audio)
    }
    fn from_audio(audio: Arc<AudioEngine>) -> Self {
        Self {
            audio,
            project: None,
            playback: None,
            side: 0,
            quality: false,
            picker: false,
            stack_scroll: gpui::ScrollHandle::new(),
            outputs: vec![],
            editors: vec![],
            split_plan: None,
            splitting: false,
            selected_device: None,
            recording: false,
            elapsed_seconds: 0,
            error_message: None,
            save_path: None,
            notice: None,
            picking_file: false,
            initialized: false,
            busy: false,
            dirty: false,
            drag: None,
        }
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        self.editors.retain_mut(|e| e.poll());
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
            if let Some(clock) = self.audio.clock() {
                self.elapsed_seconds = clock.elapsed().as_secs() as u32;
                let drops = clock.drops.load(std::sync::atomic::Ordering::Relaxed);
                let status = clock.status.lock().clone();
                let xruns = clock.xruns.load(std::sync::atomic::Ordering::Relaxed);
                if xruns > 0 {
                    self.notice = Some(format!(
                        "{xruns} audio driver discontinuities. Check the session report."
                    ))
                }
                if drops > 0 || !status.is_empty() {
                    self.error_message = Some(format!("{status}  •  {drops} capture gaps"));
                }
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
            cx.spawn(async move |this, cx| {
                if let Err(e) = cx
                    .background_executor()
                    .spawn(async move { audio.start_monitor(&name_owned) })
                    .await
                {
                    let _ = this.update(cx, |s, cx| {
                        s.error_message = Some(e);
                        cx.notify()
                    });
                }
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
    pub fn choose_wav(&mut self, cx: &mut Context<Self>) {
        if self.recording || self.busy || self.picking_file {
            return;
        }
        self.drag = None;
        self.error_message = None;
        self.notice = None;
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose merged WAV".into()),
        });
        self.busy = true;
        self.splitting = true;
        cx.spawn(async move |this, cx| {
            let result = match picker.await {
                Ok(Ok(Some(paths))) if !paths.is_empty() => {
                    let path = paths[0].clone();
                    cx.background_executor()
                        .spawn(async move { crate::audio::split::Plan::open(path).map(Some) })
                        .await
                }
                Ok(Err(e)) => Err(e.to_string()),
                _ => Ok(None),
            };
            let _ = this.update(cx, |state, cx| {
                state.busy = false;
                state.splitting = false;
                match result {
                    Ok(Some(plan)) => {
                        state.split_plan = Some(plan);
                        state.save_path = None;
                    }
                    Ok(None) => {}
                    Err(e) => {
                        state.error_message = Some(e);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn export_wav(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.recording {
            return;
        }
        let Some(plan) = self.split_plan.clone() else {
            return;
        };
        self.error_message = None;
        self.busy = true;
        self.splitting = true;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { plan.export() })
                .await;
            let _ = this.update(cx, |state, cx| {
                state.busy = false;
                state.splitting = false;
                match result {
                    Ok(dir) => {
                        state.split_plan = None;
                        state.save_path = Some(dir.display().to_string());
                        cx.reveal_path(&dir);
                    }
                    Err(e) => state.error_message = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub fn transport(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.picking_file || !self.initialized {
            return;
        }
        let stopping = self.recording;
        self.busy = true;
        self.error_message = None;
        self.save_path = None;
        if !stopping {
            self.notice = None;
        }
        let audio = self.audio.clone();
        cx.spawn(async move |this, cx| {
            let clock = if stopping { audio.clock() } else { None };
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
                    Ok(Some(path)) => {
                        let n = clock
                            .map(|c| c.xruns.load(std::sync::atomic::Ordering::Relaxed))
                            .unwrap_or_default();
                        state.notice = (n > 0).then(|| {
                            format!("Saved with {n} driver discontinuities. {}", path.display())
                        });
                        state.save_path = Some(path.display().to_string());
                    }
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
            let outputs = cx
                .background_executor()
                .spawn(async move {
                    audio.enumerate_devices_public();
                    audio.resume_monitors();
                    audio.outputs()
                })
                .await;
            let _ = this.update(cx, |state, cx| {
                state.outputs = outputs;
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
                            if state.busy || state.picking_file {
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

impl AppState {
    pub fn toggle_plugin(&mut self, plugin: crate::plugin::Effect, cx: &mut Context<Self>) {
        let index = self
            .editors
            .iter()
            .position(|e| e.effect == plugin)
            .unwrap_or_else(|| {
                self.editors.push(crate::plugin::Interface::new(plugin));
                self.editors.len() - 1
            });
        self.error_message = self.editors[index].toggle().err();
        cx.notify();
    }
    pub fn choose_plugin(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(name) = self.selected_device.clone() else {
            return;
        };
        let side = self.side;
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Load trusted x64 VST2 DLL".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = picker.await else {
                return;
            };
            let Some(path) = paths.first() else {
                return;
            };
            let _ = this.update(cx, |state, cx| {
                if state.selected_device.as_ref() != Some(&name) || state.side != side || state.busy
                {
                    return;
                }
                let Some(stage) = state
                    .get_filters(&name)
                    .stages()
                    .into_iter()
                    .find(|s| s.id == id && s.kind == crate::rack::Kind::Vst)
                else {
                    return;
                };
                let rate = state.audio.config.read().session.sample_rate;
                match crate::plugin::Effect::load(path, rate as f32) {
                    Ok(effect) => {
                        state.error_message = None;
                        let restored = stage
                            .vst_settings
                            .as_ref()
                            .is_some_and(|settings| effect.restore(settings));
                        state.edit_effects(cx, |list| {
                            if let Some(s) = list.iter_mut().find(|s| s.id == id) {
                                s.plugin_name = path
                                    .file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .into_owned();
                                if !restored {
                                    s.vst_settings = None;
                                }
                                s.plugin = Some(effect.clone());
                            }
                        });
                        if stage.auto_open {
                            state.toggle_plugin(effect, cx);
                        }
                    }
                    Err(e) => state.error_message = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
pub mod interaction;

impl AppState {
    pub fn open_studio(&mut self, cx: &mut Context<Self>) {
        if self.recording || self.busy || self.picking_file {
            return;
        }
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Select audio for Studio".into()),
        });
        self.busy = true;
        self.error_message = None;
        self.notice = None;
        self.quality = false;
        self.save_path = None;
        cx.spawn(async move |this, cx| {
            let result = match picker.await {
                Ok(Ok(Some(paths))) if !paths.is_empty() => {
                    cx.background_executor()
                        .spawn(async move { studio::inspect(paths).map(Some) })
                        .await
                }
                Ok(Err(e)) => Err(e.to_string()),
                _ => Ok(None),
            };
            let _ = this.update(cx, |s, cx| {
                s.busy = false;
                match result {
                    Ok(project) => s.project = project,
                    Err(e) => s.error_message = Some(e),
                }
                cx.notify()
            });
        })
        .detach();
    }
    pub fn studio_action(&mut self, action: studio::Action, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(project) = self.project.clone() else {
            return;
        };
        studio::stop();
        self.playback = None;
        self.busy = true;
        self.error_message = None;
        self.notice = None;
        project
            .cancel
            .store(false, std::sync::atomic::Ordering::Release);
        let cfg = self.audio.config.read().session.clone();
        let dir = cfg.output_dir.display().to_string();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { project.run(action, &cfg) })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.busy = false;
                match result {
                    Ok(Some(p)) => match p.play() {
                        Ok(()) => s.playback = Some(p),
                        Err(e) => s.error_message = Some(e),
                    },
                    Ok(None) => s.notice = Some(format!("Studio exports saved in {dir}")),
                    Err(e) => s.error_message = Some(e),
                }
                cx.notify()
            });
        })
        .detach();
    }
}

impl AppState {
    pub fn recover(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.recording || self.picking_file {
            return;
        }
        let pick = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose interrupted Session folder".into()),
        });
        self.busy = true;
        self.error_message = None;
        self.notice = None;
        let audio = self.audio.clone();
        cx.spawn(async move |this, cx| {
            let result = match pick.await {
                Ok(Ok(Some(paths))) if !paths.is_empty() => {
                    cx.background_executor()
                        .spawn(async move { audio.recover(&paths[0]).map(Some) })
                        .await
                }
                Ok(Err(e)) => Err(e.to_string()),
                _ => Ok(None),
            };
            let _ = this.update(cx, |s, cx| {
                s.busy = false;
                match result {
                    Ok(Some(p)) => s.save_path = Some(p.display().to_string()),
                    Err(e) => s.error_message = Some(e),
                    _ => {}
                }
                cx.notify()
            });
        })
        .detach();
    }
}
