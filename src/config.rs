use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceState {
    /// cpal device name (used as stable-ish identifier)
    pub name: String,
    /// whether the user has enabled recording on this device
    pub enabled: bool,
    /// per-device filter settings
    pub filters: Filters,
    #[serde(default)]
    pub mono_channels: Option<[Filters; 2]>,
    /// display order / track order
    pub track_index: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Filters {
    #[serde(default)]
    pub stack: Option<Vec<crate::rack::Stage>>,
    // Gain
    pub gain_db: f32,
    pub mute: bool,
    pub solo: bool,

    // EQ
    pub eq_low_gain_db: f32,      // ~120 Hz shelf
    pub eq_low_mid_gain_db: f32,  // ~400 Hz peak
    pub eq_mid_gain_db: f32,      // ~1.5 kHz peak
    pub eq_high_mid_gain_db: f32, // ~4 kHz peak
    pub eq_high_gain_db: f32,     // ~10 kHz shelf
    pub eq_enabled: bool,

    // High-pass / low-pass
    pub highpass_hz: f32,
    pub lowpass_hz: f32,
    pub highpass_enabled: bool,
    pub lowpass_enabled: bool,

    // Noise gate
    pub gate_threshold_db: f32,
    pub gate_attack_ms: f32,
    pub gate_release_ms: f32,
    pub gate_enabled: bool,

    // Compressor
    pub comp_threshold_db: f32,
    pub comp_ratio: f32,
    pub comp_attack_ms: f32,
    pub comp_release_ms: f32,
    pub comp_makeup_db: f32,
    pub comp_enabled: bool,

    // Limiter
    pub limiter_ceiling_db: f32,
    pub limiter_enabled: bool,

    // Noise suppression (RNNoise)
    pub denoise_enabled: bool,
    pub denoise_strength: f32, // 0..1

    // Stereo / mono
    pub mono: bool,
    #[serde(default)]
    pub split_mono: bool,
    pub monitor: bool, // listen to device while recording

    pub output_volume: f32, // monitoring volume
}

impl Default for Filters {
    fn default() -> Self {
        Self {
            stack: None,
            gain_db: 0.0,
            mute: false,
            solo: false,
            eq_low_gain_db: 0.0,
            eq_low_mid_gain_db: 0.0,
            eq_mid_gain_db: 0.0,
            eq_high_mid_gain_db: 0.0,
            eq_high_gain_db: 0.0,
            eq_enabled: true,
            highpass_hz: 80.0,
            lowpass_hz: 18000.0,
            highpass_enabled: true,
            lowpass_enabled: true,
            gate_threshold_db: -50.0,
            gate_attack_ms: 5.0,
            gate_release_ms: 100.0,
            gate_enabled: false,
            comp_threshold_db: -20.0,
            comp_ratio: 3.0,
            comp_attack_ms: 10.0,
            comp_release_ms: 100.0,
            comp_makeup_db: 0.0,
            comp_enabled: false,
            limiter_ceiling_db: -1.0,
            limiter_enabled: true,
            denoise_enabled: false,
            denoise_strength: 0.8,
            mono: false,
            split_mono: false,
            monitor: false,
            output_volume: 0.8,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionConfig {
    #[serde(default)]
    pub keep_dry: bool,
    #[serde(default)]
    pub pre_roll: bool,
    #[serde(default)]
    pub auto_mix: bool,
    #[serde(default)]
    pub monitor_out: Option<String>,
    #[serde(default)]
    pub send_out: Option<String>,
    #[serde(default)]
    pub exclude: Option<String>,
    pub sample_rate: u32,
    #[serde(default = "default_bitrate")]
    pub bitrate: u32,
    pub bit_depth: u32,          // 16 or 24
    pub channels_per_track: u32, // 1 mono or 2 stereo per device
    pub format: OutputFormat,
    pub output_dir: PathBuf,
    pub single_file: bool,
    pub file_name_pattern: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OutputFormat {
    Wav,
    Flac,
    Mp3,
    Opus,
    Aac,
}

fn default_bitrate() -> u32 {
    192
}
impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            sample_rate: 48000,
            bitrate: default_bitrate(),
            bit_depth: 24,
            pre_roll: false,
            auto_mix: false,
            monitor_out: None,
            send_out: None,
            exclude: None,
            keep_dry: false,
            channels_per_track: 2,
            format: OutputFormat::Wav,
            output_dir: dirs::audio_dir()
                .or_else(dirs::document_dir)
                .unwrap_or_else(|| PathBuf::from("."))
                .join("TurtleVoice Recordings"),
            single_file: true,
            file_name_pattern: "turtlevoice_{timestamp}".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub devices: Vec<DeviceState>,
    pub session: SessionConfig,
    #[serde(default)]
    pub preset_dir: Option<PathBuf>,
    pub ui_theme: String,
    pub ui_scale: f32,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            devices: Vec::new(),
            session: SessionConfig::default(),
            preset_dir: None,
            ui_theme: "dark".to_string(),
            ui_scale: 1.0,
        }
    }
}

impl DeviceState {
    pub fn side(&self, index: usize) -> Filters {
        let mut f = self
            .mono_channels
            .as_ref()
            .map(|pair| &pair[index])
            .unwrap_or(&self.filters)
            .clone();
        if self.mono_channels.is_none() {
            if let Some(stages) = &mut f.stack {
                for s in stages {
                    s.plugin = None;
                }
            }
        }
        f.mono = false;
        f.split_mono = false;
        f
    }
    pub fn set_filters(&mut self, side: Option<usize>, filters: Filters) {
        if let Some(index) = side {
            let mut pair = [self.side(0), self.side(1)];
            pair[index] = filters;
            self.mono_channels = Some(pair);
        } else {
            self.filters = filters;
            if self.filters.split_mono && self.mono_channels.is_none() {
                self.mono_channels = Some([self.side(0), self.side(1)]);
            }
        }
    }
}

impl OutputFormat {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Wav => "WAV",
            Self::Flac => "FLAC",
            Self::Mp3 => "MP3",
            Self::Aac => "AAC",
            Self::Opus => "Opus",
        }
    }
}
impl SessionConfig {
    pub fn quality_label(&self) -> String {
        match self.format {
            OutputFormat::Mp3 | OutputFormat::Opus | OutputFormat::Aac => {
                format!("{} kbps", self.bitrate)
            }
            _ => format!("{} bit", self.bit_depth),
        }
    }
}
