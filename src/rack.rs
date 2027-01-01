use crate::config::Filters;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Gain,
    Gate,
    Compressor,
    Limiter,
    Expander,
    Upward,
    Equalizer,
    Invert,
    Suppress,
    FiveBand,
    HighPass,
    LowPass,
    Room,
    Echo,
    DeEss,
    Breath,
    Level,
    Hum,
    Bell,
    VoiceGate,
    Vst,
}
use Kind::*;

pub struct Param {
    pub label: &'static str,
    pub unit: &'static str,
    pub min: f32,
    pub max: f32,
    pub step: f32,
    pub default: f32,
}
const fn p(
    label: &'static str,
    unit: &'static str,
    min: f32,
    max: f32,
    step: f32,
    default: f32,
) -> Param {
    Param {
        label,
        unit,
        min,
        max,
        step,
        default,
    }
}
const fn db(name: &'static str, min: f32, max: f32, default: f32) -> Param {
    p(name, "dB", min, max, 0.1, default)
}
const fn ms(name: &'static str, max: f32, default: f32) -> Param {
    p(name, "ms", 1., max, 1., default)
}
const OUTPUT: Param = db("Output gain", -32., 32., 0.);
impl Kind {
    pub const ALL: [Kind; 21] = [
        Gain, Suppress, Gate, Compressor, Limiter, Expander, Upward, Equalizer, Invert, FiveBand,
        HighPass, LowPass, Room, Echo, DeEss, Breath, Level, Hum, Bell, VoiceGate, Vst,
    ];
    pub fn name(self) -> &'static str {
        match self {
            VoiceGate => "Voice-activated gate",
            Room => "Room reverb reduction",
            Echo => "Speaker echo cancellation",
            DeEss => "De-esser",
            Breath => "Breath reduction",
            Level => "Speech leveler",
            Hum => "Hum notch",
            Bell => "Parametric EQ",
            Vst => "VST 2.x plug-in",
            Gain => "Gain",
            Gate => "Noise gate",
            Compressor => "Compressor",
            Limiter => "Limiter",
            Expander => "Expander",
            Upward => "Upward compressor",
            Equalizer => "3-band EQ",
            Invert => "Invert polarity",
            Suppress => "Noise suppression",
            FiveBand => "5-band EQ",
            HighPass => "High-pass",
            LowPass => "Low-pass",
        }
    }
    pub fn params(self) -> &'static [Param] {
        const GAIN: [Param; 1] = [db("Gain", -30., 30., 0.)];
        const GATE: [Param; 5] = [
            db("Close threshold", -96., 0., -32.),
            db("Open threshold", -96., 0., -26.),
            p("Attack", "ms", 0., 10000., 1., 25.),
            p("Hold", "ms", 0., 10000., 1., 200.),
            p("Release", "ms", 0., 10000., 1., 150.),
        ];
        const COMP: [Param; 5] = [
            p("Ratio", ":1", 1., 32., 0.1, 10.),
            db("Threshold", -60., 0., -18.),
            ms("Attack", 500., 6.),
            ms("Release", 1000., 60.),
            OUTPUT,
        ];
        const EXP: [Param; 5] = [
            p("Ratio", ":1", 1., 20., 0.1, 2.),
            db("Threshold", -60., 0., -40.),
            ms("Attack", 100., 10.),
            ms("Release", 1000., 50.),
            OUTPUT,
        ];
        const UP: [Param; 6] = [
            p("Ratio", ":1", 0., 1., 0.01, 0.5),
            db("Threshold", -60., 0., -20.),
            ms("Attack", 100., 10.),
            ms("Release", 1000., 50.),
            OUTPUT,
            db("Knee width", 0., 20., 10.),
        ];
        const LIMIT: [Param; 2] = [db("Threshold", -60., 0., -6.), ms("Release", 1000., 60.)];
        const EQ: [Param; 3] = [
            db("Low", -20., 20., 0.),
            db("Mid", -20., 20., 0.),
            db("High", -20., 20., 0.),
        ];
        const FIVE: [Param; 5] = [
            db("120 Hz", -20., 20., 0.),
            db("400 Hz", -20., 20., 0.),
            db("1.5 kHz", -20., 20., 0.),
            db("4 kHz", -20., 20., 0.),
            db("10 kHz", -20., 20., 0.),
        ];
        const NOISE: [Param; 2] = [
            p("Strength", "%", 0., 100., 1., 100.),
            db("Suppression", -60., 0., -30.),
        ];
        const HP: [Param; 1] = [p("Cutoff", "Hz", 20., 2000., 1., 80.)];
        const LP: [Param; 1] = [p("Cutoff", "Hz", 100., 22000., 10., 18000.)];
        match self {
            Gain => &GAIN,
            Gate => &GATE,
            Compressor => &COMP,
            Limiter => &LIMIT,
            Expander => &EXP,
            Upward => &UP,
            Equalizer => &EQ,
            FiveBand => &FIVE,
            Suppress => &NOISE,
            Room => {
                const P: [Param; 5] = [
                    p("Strength", "%", 0., 100., 1., 50.),
                    ms("Decay", 2000., 400.),
                    ms("Delay", 150., 50.),
                    db("Floor", -24., 0., -6.),
                    p("Mix", "%", 0., 100., 1., 100.),
                ];
                &P
            }
            Echo => {
                const P: [Param; 2] = [
                    ms("Reference delay", 200., 10.),
                    p("Mix", "%", 0., 100., 1., 100.),
                ];
                &P
            }
            DeEss => {
                const P: [Param; 3] = [
                    p("Frequency", "Hz", 2500., 11000., 100., 5500.),
                    db("Threshold", -60., 0., -30.),
                    db("Reduction", -24., 0., -8.),
                ];
                &P
            }
            Breath => {
                const P: [Param; 2] = [
                    db("Threshold", -70., -15., -38.),
                    db("Reduction", -30., 0., -9.),
                ];
                &P
            }
            Level => {
                const P: [Param; 3] = [
                    db("Target RMS", -36., -10., -20.),
                    db("Max gain", 0., 20., 9.),
                    db("Speech floor", -70., -25., -45.),
                ];
                &P
            }
            Hum => {
                const P: [Param; 2] = [
                    p("Frequency", "Hz", 45., 65., 1., 50.),
                    p("Q", "", 2., 60., 1., 25.),
                ];
                &P
            }
            Bell => {
                const P: [Param; 3] = [
                    p("Frequency", "Hz", 30., 18000., 10., 1000.),
                    db("Gain", -24., 24., 0.),
                    p("Q", "", 0.1, 16., 0.1, 1.),
                ];
                &P
            }
            VoiceGate => {
                const P: [Param; 4] = [
                    p("Voice probability", "%", 1., 99., 1., 55.),
                    ms("Hold", 2000., 250.),
                    db("Closed gain", -80., 0., -18.),
                    ms("Release", 1000., 100.),
                ];
                &P
            }
            Vst | Invert => &[],
            HighPass => &HP,
            LowPass => &LP,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stage {
    #[serde(skip)]
    pub plugin: Option<crate::plugin::Effect>,
    #[serde(default)]
    pub plugin_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vst_settings: Option<crate::plugin::Parameters>,
    #[serde(default)]
    pub auto_open: bool,
    pub id: u64,
    pub kind: Kind,
    pub enabled: bool,
    pub values: [f32; 6],
    pub peak: bool,
    pub gate_preset: bool,
    pub sidechain: Option<String>,
    pub speex: bool,
}
impl Stage {
    pub fn new(id: u64, kind: Kind) -> Self {
        let mut values = [0.; 6];
        for (i, param) in kind.params().iter().enumerate() {
            values[i] = param.default;
        }
        Self {
            plugin: None,
            auto_open: false,
            plugin_name: String::new(),
            vst_settings: None,
            id,
            kind,
            values,
            enabled: true,
            peak: false,
            gate_preset: false,
            sidechain: None,
            speex: false,
        }
    }
    pub fn set(&mut self, index: usize, value: f32) {
        let param = &self.kind.params()[index];
        self.values[index] = value.clamp(param.min, param.max);
        if self.kind == Gate {
            if index == 0 {
                self.values[1] = self.values[1].max(self.values[0]);
            }
            if index == 1 {
                self.values[0] = self.values[0].min(self.values[1]);
            }
        }
    }
}
impl Filters {
    pub fn stages(&self) -> Vec<Stage> {
        if let Some(chain) = &self.stack {
            return chain.clone();
        }
        // Legacy settings keep their original processing order until edited.
        let mut stages = Vec::new();
        let mut add = |kind, values: &[f32]| {
            let mut stage = Stage::new(stages.len() as u64 + 1, kind);
            stage.values[..values.len()].copy_from_slice(values);
            stages.push(stage);
        };
        if self.eq_enabled {
            add(
                FiveBand,
                &[
                    self.eq_low_gain_db,
                    self.eq_low_mid_gain_db,
                    self.eq_mid_gain_db,
                    self.eq_high_mid_gain_db,
                    self.eq_high_gain_db,
                ],
            );
        }
        if self.highpass_enabled {
            add(HighPass, &[self.highpass_hz]);
        }
        if self.lowpass_enabled {
            add(LowPass, &[self.lowpass_hz]);
        }
        if self.gate_enabled {
            add(
                Gate,
                &[
                    self.gate_threshold_db,
                    self.gate_threshold_db,
                    self.gate_attack_ms,
                    0.,
                    self.gate_release_ms,
                ],
            );
        }
        if self.comp_enabled {
            add(
                Compressor,
                &[
                    self.comp_ratio,
                    self.comp_threshold_db,
                    self.comp_attack_ms,
                    self.comp_release_ms,
                    self.comp_makeup_db,
                ],
            );
        }
        add(Gain, &[self.gain_db]);
        if self.limiter_enabled {
            add(Limiter, &[self.limiter_ceiling_db, 21.]);
        }
        if self.denoise_enabled {
            add(Suppress, &[self.denoise_strength * 100.]);
        }
        stages
    }
    pub fn edit_stack(&mut self, edit: impl FnOnce(&mut Vec<Stage>)) {
        let mut stages = self.stages();
        edit(&mut stages);
        self.stack = Some(stages);
    }
}
