use super::AppState;
use crate::{
    config::Filters,
    rack::{Kind, Stage},
};
use gpui::{Context, PathPromptOptions};
use serde::{Deserialize, Serialize};
#[cfg(test)]
use std::fs;
use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
};

const MAX_BYTES: usize = 2 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct Preset {
    turtlevoice_preset: u32,
    stages: Vec<Stage>,
}

impl Preset {
    fn capture(filters: &Filters) -> Self {
        let mut stages = filters.stages();
        for stage in &mut stages {
            if let Some(plugin) = stage.plugin.take() {
                stage.vst_settings = Some(plugin.snapshot());
            }
        }
        Self {
            turtlevoice_preset: 1,
            stages,
        }
    }
    fn validate(&self) -> Result<(), String> {
        if self.turtlevoice_preset != 1 {
            return Err("Unsupported TurtleVoice preset version.".into());
        }
        if self.stages.len() > 256 {
            return Err("This preset exceeds 256 filters.".into());
        }
        for stage in &self.stages {
            let invalid = stage
                .kind
                .params()
                .iter()
                .enumerate()
                .any(|(i, p)| !(p.min..=p.max).contains(&stage.values[i]));
            if invalid || (stage.kind == Kind::Gate && stage.values[0] > stage.values[1]) {
                return Err(format!("Invalid {} settings.", stage.kind.name()));
            }
        }
        Ok(())
    }
    fn read(path: &Path) -> Result<Self, String> {
        let mut data = Vec::new();
        File::open(path)
            .and_then(|f| f.take((MAX_BYTES + 1) as u64).read_to_end(&mut data))
            .map_err(|e| e.to_string())?;
        if data.len() > MAX_BYTES {
            return Err("Preset exceeds 2 MB.".into());
        }
        let mut preset: Self = serde_json::from_slice(&data)
            .map_err(|_| "Choose a TurtleVoice filter preset (.json).")?;
        preset.validate()?;
        // IDs belong to the destination editor. Imported IDs cannot collide.
        for (index, stage) in preset.stages.iter_mut().enumerate() {
            stage.id = index as u64 + 1;
        }
        Ok(preset)
    }
    fn write(&self, mut path: PathBuf) -> Result<PathBuf, String> {
        self.validate()?;
        let data = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        if data.len() > MAX_BYTES {
            return Err("Preset exceeds 2 MB.".into());
        }
        let explicit = path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("json"));
        if !explicit {
            path.as_mut_os_string().push(".json");
            File::create_new(&path)
                .and_then(|mut f| f.write_all(&data))
                .map_err(|e| format!("{}: {e}", path.display()))?;
        } else {
            if path.exists() && Self::read(&path).is_err() {
                return Err("Choose another name. This file is not a TurtleVoice preset.".into());
            }
            let mut temp = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))
                .map_err(|e| e.to_string())?;
            temp.write_all(&data)
                .and_then(|_| temp.as_file().sync_all())
                .map_err(|e| e.to_string())?;
            temp.persist(&path).map_err(|e| e.to_string())?;
        }
        Ok(path)
    }
}

impl AppState {
    fn preset_target(&self) -> Option<(String, Option<usize>)> {
        let name = self.selected_device.as_ref()?;
        let devices = self.audio.devices.read();
        let d = devices.iter().find(|d| d.name == *name)?;
        Some((name.clone(), d.is_split().then_some(self.side)))
    }
    fn remember_preset(&mut self, path: &Path) {
        self.audio.config.write().preset_dir = path.parent().map(Path::to_owned);
        self.dirty = true;
    }
    pub fn save_preset(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.picking_file {
            return;
        }
        let Some((name, side)) = self.preset_target() else {
            return;
        };
        let preset = Preset::capture(&self.get_filters(&name));
        let dir = self
            .audio
            .config
            .read()
            .preset_dir
            .clone()
            .filter(|d| d.is_dir())
            .or_else(dirs::document_dir)
            .unwrap_or_default();
        let label: String = name
            .chars()
            .take(54)
            .map(|c| {
                if c.is_alphanumeric() || c == ' ' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let channel = match side {
            Some(0) => " - Left",
            Some(_) => " - Right",
            None => "",
        };
        let picker =
            cx.prompt_for_new_path(&dir, Some(&format!("TurtleVoice - {label}{channel}.json")));
        self.picking_file = true;
        self.error_message = None;
        cx.spawn(async move |this, cx| {
            let result = match picker.await {
                Ok(Ok(Some(path))) => {
                    cx.background_executor()
                        .spawn(async move { preset.write(path).map(Some) })
                        .await
                }
                Ok(Err(e)) => Err(e.to_string()),
                _ => Ok(None),
            };
            let _ = this.update(cx, |state, cx| {
                state.picking_file = false;
                match result {
                    Ok(Some(path)) => {
                        state.remember_preset(&path);
                        state.notice = Some(format!("Preset saved to {}", path.display()));
                    }
                    Err(e) => state.error_message = Some(e),
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn install_preset(
        &mut self,
        target: (String, Option<usize>),
        path: &Path,
        preset: Preset,
        cx: &mut Context<Self>,
    ) {
        if self.preset_target().as_ref() != Some(&target) || self.busy {
            self.error_message = Some("Input changed. Select it again to load the preset.".into());
        } else {
            let mut filters = self.get_filters(&target.0);
            let vst = preset.stages.iter().any(|s| s.kind == Kind::Vst);
            filters.stack = Some(preset.stages);
            self.drag = None;
            self.picker = false;
            self.stack_scroll.set_offset(Default::default());
            self.apply_filters(&target.0, target.1, filters, cx);
            self.remember_preset(path);
            let filename = path.file_name().unwrap_or_default().to_string_lossy();
            self.notice = Some(format!(
                "Loaded {filename}{}",
                if vst {
                    "  /  Reload VST DLLs to restore their parameters"
                } else {
                    ""
                }
            ));
        }
    }

    pub fn load_preset(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.picking_file {
            return;
        }
        let Some(target) = self.preset_target() else {
            return;
        };
        self.picking_file = true;
        self.error_message = None;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Load filter preset".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = match picker.await {
                Ok(Ok(Some(paths))) if !paths.is_empty() => {
                    let path = paths[0].clone();
                    cx.background_executor()
                        .spawn(async move { Preset::read(&path).map(|p| Some((path, p))) })
                        .await
                }
                Ok(Err(e)) => Err(e.to_string()),
                _ => Ok(None),
            };
            let _ = this.update(cx, |state, cx| {
                state.picking_file = false;
                match result {
                    Ok(Some((path, preset))) => {
                        state.install_preset(target, &path, preset, cx);
                    }
                    Err(e) => state.error_message = Some(e),
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn recording_folder(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.picking_file || self.recording {
            return;
        }
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Save recordings here".into()),
        });
        self.picking_file = true;
        self.error_message = None;
        cx.spawn(async move |this, cx| {
            let result = picker.await;
            let _ = this.update(cx, |state, cx| {
                state.picking_file = false;
                match result {
                    Ok(Ok(Some(paths))) if !paths.is_empty() => {
                        let path = &paths[0];
                        if path.is_dir() {
                            state.audio.config.write().session.output_dir = path.clone();
                            state.dirty = true;
                            state.notice = Some(format!("Recordings folder: {}", path.display()));
                        } else {
                            state.error_message = Some("Choose a recording folder.".into());
                        }
                    }
                    Ok(Err(e)) => state.error_message = Some(e.to_string()),
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
pub(super) fn check_target(state: &mut AppState, cx: &mut Context<AppState>) {
    use crate::{audio::DeviceInfo, config::DeviceState};
    let original = state.get_filters("Test input");
    let preset = Preset::capture(&original);
    let target = state.preset_target().unwrap();
    let second = DeviceState {
        name: "Other".into(),
        enabled: false,
        track_index: 1,
        mono_channels: None,
        filters: Filters {
            split_mono: true,
            mute: true,
            solo: true,
            ..Default::default()
        },
    };
    state
        .audio
        .devices
        .write()
        .push(DeviceInfo::test_input(second.clone()));
    state.audio.config.write().devices.push(second.clone());
    state.selected_device = Some("Other".into());
    state.side = 1;
    let path = Path::new("test.json");
    state.install_preset(target, path, preset, cx);
    assert!(state.error_message.take().is_some());
    assert_eq!(state.get_filters("Other"), second.side(1));
    let target = state.preset_target().unwrap();
    state.install_preset(target, path, Preset::capture(&original), cx);
    let cfg = state.audio.config.read();
    assert_eq!(cfg.devices[0].filters, original);
    assert_eq!(cfg.devices[1].filters, second.filters);
    assert_eq!(cfg.devices[1].side(0), second.side(0));
    let applied = cfg.devices[1].side(1);
    assert!(applied.mute && applied.solo);
    assert_eq!(applied.stages(), original.stages());
    println!("Preset isolated to the right side of the second mic");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preset_round_trip_preserves_only_the_stack() {
        let root = std::env::temp_dir().join(format!("turtlevoice-preset-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let mut gain = Stage::new(1, Kind::Gain);
        gain.set(0, -3.);
        let mut other = Stage::new(2, Kind::Gain);
        other.enabled = false;
        let mut duck = Stage::new(3, Kind::Compressor);
        duck.sidechain = Some("Input B".into());
        let filters = Filters {
            mute: true,
            split_mono: true,
            stack: Some(vec![gain, other, duck]),
            ..Default::default()
        };
        let path = Preset::capture(&filters).write(root.join("Voice")).unwrap();
        assert_eq!(path, root.join("Voice.json"));
        assert_eq!(Preset::read(&path).unwrap().stages, filters.stages());
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("mute") && !text.contains("split_mono"));
        assert!(Preset::capture(&filters).write(root.join("Voice")).is_err());
        fs::remove_file(path).unwrap();
        fs::remove_dir(root).unwrap();
    }
    #[test]
    fn rejects_invalid_files_and_out_of_range_values() {
        let mut p = Preset::capture(&Filters::default());
        p.turtlevoice_preset = 2;
        assert!(p.validate().is_err());
        p.turtlevoice_preset = 1;
        p.stages[0].values[0] = 9999.;
        assert!(p.validate().is_err());
        assert!(serde_json::from_str::<Preset>("{}").is_err());
    }
}
