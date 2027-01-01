use biquad::coefficients::{Coefficients, Type};
use biquad::frequency::ToHertz;
use biquad::Biquad;
use biquad::DirectForm1;
use biquad::Q_BUTTERWORTH_F32;
use nnnoiseless::DenoiseState;

use crate::config::Filters;

type BiquadF32 = DirectForm1<f32>;

use crate::{
    rack::{Kind::*, Stage},
    speex::Suppressor,
};
use std::sync::{
    atomic::{AtomicU32, Ordering},
    Arc,
};

pub struct DspChain {
    filters: Filters,
    sample_rate: f32,
    nodes: Vec<Node>,
    pending: Vec<f32>,
    right: Option<Box<DspChain>>,
    scratch: Vec<f32>,
    sources: Vec<(String, Arc<AtomicU32>)>,
}
impl DspChain {
    pub fn new(rate: u32) -> Self {
        let mut chain = Self {
            filters: Filters::default(),
            sample_rate: rate as f32,
            nodes: Vec::new(),
            pending: Vec::new(),
            right: None,
            scratch: Vec::new(),
            sources: Vec::new(),
        };
        chain.update_filters(Filters::default(), rate);
        chain
    }
    pub fn set_sources(&mut self, sources: Vec<(String, Arc<AtomicU32>)>) {
        self.sources = sources;
        self.bind_sources();
    }
    fn bind_sources(&mut self) {
        for n in &mut self.nodes {
            n.source = n.stage.sidechain.as_ref().and_then(|name| {
                self.sources
                    .iter()
                    .find(|(key, _)| key == name)
                    .map(|(_, v)| v.clone())
            });
        }
        if let Some(right) = &mut self.right {
            right.set_sources(self.sources.clone());
        }
    }
    pub fn update_filters(&mut self, filters: Filters, rate: u32) {
        let mut old = std::mem::take(&mut self.nodes);
        self.nodes = filters
            .stages()
            .into_iter()
            .map(|stage| {
                if self.sample_rate == rate as f32 {
                    if let Some(index) = old.iter().position(|n| {
                        n.stage.id == stage.id
                            && n.stage.kind == stage.kind
                            && n.stage.speex == stage.speex
                    }) {
                        let mut node = old.swap_remove(index);
                        if node.stage != stage {
                            if matches!(
                                stage.kind,
                                Equalizer | FiveBand | HighPass | LowPass | Bell | Hum
                            ) {
                                return Node::new(stage, rate);
                            }
                            node.stage = stage;
                        }
                        return node;
                    }
                }
                Node::new(stage, rate)
            })
            .collect();
        self.filters = filters;
        self.sample_rate = rate as f32;
        self.bind_sources();
    }
    pub fn configure(&mut self, left: Filters, right: Option<Filters>, rate: u32) {
        if self.filters != left || self.sample_rate != rate as f32 {
            self.update_filters(left, rate);
        }
        if let Some(f) = right {
            let other = self.right.get_or_insert_with(|| Box::new(Self::new(rate)));
            if other.filters != f || other.sample_rate != rate as f32 {
                other.update_filters(f, rate);
            }
        } else {
            self.right = None;
        }
        self.bind_sources();
    }
    pub fn delays(&self) -> [usize; 2] {
        fn lane(chain: &DspChain) -> usize {
            chain
                .nodes
                .iter()
                .filter(|n| n.stage.enabled)
                .map(|n| match n.stage.kind {
                    Suppress if !n.stage.speex => 480,
                    Vst => n
                        .stage
                        .plugin
                        .as_ref()
                        .map(|p| p.latency())
                        .unwrap_or_default(),
                    _ => 0,
                })
                .sum()
        }
        let left = lane(self);
        [left, self.right.as_deref().map(lane).unwrap_or(left)]
    }
    pub fn start_echo(&mut self) -> Result<(), String> {
        for node in &mut self.nodes {
            if node.stage.enabled && node.stage.kind == Echo && node.echo.is_none() {
                node.echo = Some(Box::new(crate::podcast::EchoPath::open()?));
            }
        }
        if let Some(r) = &mut self.right {
            r.start_echo()?
        }
        Ok(())
    }
    fn needs_frames(&self) -> bool {
        self.nodes
            .iter()
            .any(|n| n.stage.enabled && matches!(n.stage.kind, Suppress | Echo | VoiceGate))
    }
    /// Process interleaved stereo samples in-place.
    /// Input: [L0,R0,L1,R1,...]
    pub fn process_capture(&mut self, samples: &mut Vec<f32>) {
        // Keep incomplete RNNoise frames across arbitrary WASAPI packet boundaries.
        if !self.pending.is_empty() {
            samples.splice(0..0, self.pending.drain(..));
        }
        if self.needs_frames() || self.right.as_ref().is_some_and(|r| r.needs_frames()) {
            let end = samples.len() / 960 * 960;
            self.pending.extend(samples.drain(end..));
        }
        self.process_block(samples);
    }
    pub fn finish_capture(&mut self) -> Vec<f32> {
        let mut tail = std::mem::take(&mut self.pending);
        let len = tail.len();
        if len > 0 {
            tail.resize(960, 0.);
            self.process_block(&mut tail);
            tail.truncate(len);
        }
        tail
    }
    pub fn process_block(&mut self, samples: &mut [f32]) {
        if let Some(right) = self.right.as_mut() {
            // Each processor sees only its own input, including dynamics detectors.
            self.scratch.clear();
            for frame in samples.chunks_exact_mut(2) {
                self.scratch.extend_from_slice(&[frame[1], frame[1]]);
                frame[1] = frame[0];
            }
            right.process_lane(&mut self.scratch);
            self.process_lane(samples);
            for (frame, r) in samples
                .chunks_exact_mut(2)
                .zip(self.scratch.chunks_exact(2))
            {
                frame[1] = r[0];
            }
        } else {
            self.process_lane(samples);
        }
    }

    fn process_lane(&mut self, samples: &mut [f32]) {
        if self.filters.mute {
            samples.fill(0.);
            return;
        }
        for node in &mut self.nodes {
            if node.stage.enabled {
                node.process(samples, self.sample_rate);
            }
        }
        for frame in samples.chunks_exact_mut(2) {
            if self.filters.mono {
                frame.fill((frame[0] + frame[1]) * 0.5);
            }
            for x in frame {
                *x = x.clamp(-1., 1.);
            }
        }
    }
}

struct Node {
    stage: Stage,
    eq: Vec<[BiquadF32; 2]>,
    env: f32,
    open: bool,
    hold: usize,
    power: f32,
    source: Option<Arc<AtomicU32>>,
    voice: Option<Box<crate::podcast::Voice>>,
    echo: Option<Box<crate::podcast::EchoPath>>,
    previous: Option<Box<[[f32; 480]; 2]>>,
    rn: Option<[Box<DenoiseState<'static>>; 2]>,
    speex: Option<[Suppressor; 2]>,
}
fn linear(db: f32) -> f32 {
    10f32.powf(db / 20.)
}
impl Node {
    fn new(stage: Stage, rate: u32) -> Self {
        let v = stage.values;
        let mut eq = Vec::new();
        let mut add = |ty, hz: f32, q| {
            if hz < rate as f32 / 2. && hz > 0. {
                if let Ok(c) = Coefficients::<f32>::from_params(ty, (rate as f32).hz(), hz.hz(), q)
                {
                    eq.push([DirectForm1::new(c), DirectForm1::new(c)]);
                }
            }
        };
        match stage.kind {
            Equalizer => {
                add(Type::LowShelf(v[0]), 100., 0.7);
                add(Type::PeakingEQ(v[1]), 1000., 0.7);
                add(Type::HighShelf(v[2]), 10000., 0.7);
            }
            FiveBand => {
                add(Type::LowShelf(v[0]), 120., 0.7);
                add(Type::PeakingEQ(v[1]), 400., 1.);
                add(Type::PeakingEQ(v[2]), 1500., 1.);
                add(Type::PeakingEQ(v[3]), 4000., 1.);
                add(Type::HighShelf(v[4]), 10000., 0.7);
            }
            Bell => add(Type::PeakingEQ(v[1]), v[0], v[2]),
            Hum => {
                for i in 1..=4 {
                    add(Type::Notch, v[0] * i as f32, v[1])
                }
            }
            HighPass => add(Type::HighPass, v[0], Q_BUTTERWORTH_F32),
            LowPass => add(Type::LowPass, v[0], Q_BUTTERWORTH_F32),
            _ => {}
        }
        let rn = ((stage.kind == Suppress && !stage.speex) || stage.kind == VoiceGate)
            .then(|| [DenoiseState::new(), DenoiseState::new()]);
        let speex = (stage.kind == Suppress && stage.speex)
            .then(|| [Suppressor::new(rate), Suppressor::new(rate)]);
        Self {
            voice: matches!(stage.kind, Room | Level | DeEss | Breath)
                .then(|| Box::new(crate::podcast::Voice::new(rate, stage.kind == Room))),
            echo: None,
            env: if stage.kind == Gate { 0. } else { 1. },
            stage,
            eq,
            open: false,
            hold: 0,
            power: 0.,
            source: None,
            previous: rn.as_ref().map(|_| Box::new([[0.; 480]; 2])),
            rn,
            speex,
        }
    }
    fn process(&mut self, samples: &mut [f32], rate: f32) {
        let v = self.stage.values;
        let kind = self.stage.kind;
        let coeff = |ms: f32| {
            if ms <= 0. {
                0.
            } else {
                (-1000. / (rate * ms)).exp()
            }
        };
        match kind {
            Room | Level | DeEss | Breath => {
                self.voice.as_mut().unwrap().run(kind, v, rate, samples)
            }
            Echo => {
                if let Some(path) = &mut self.echo {
                    path.apply(samples, v[0], v[1] / 100.)
                }
            }
            Vst => {
                if let Some(effect) = &self.stage.plugin {
                    effect.process(samples, rate);
                }
            }
            Gain | Invert => {
                let scale = if kind == Invert { -1. } else { linear(v[0]) };
                for s in samples {
                    *s *= scale;
                }
            }
            Equalizer | FiveBand | LowPass | HighPass | Bell | Hum => {
                for pair in &mut self.eq {
                    for f in samples.chunks_exact_mut(2) {
                        f[0] = pair[0].run(f[0]);
                        f[1] = pair[1].run(f[1]);
                    }
                }
            }
            VoiceGate => {
                let states = self.rn.as_mut().unwrap();
                for block in samples.chunks_exact_mut(960) {
                    let mut probability = 0f32;
                    for c in 0..2 {
                        let input: [f32; 480] = std::array::from_fn(|i| block[2 * i + c] * 32768.);
                        let mut tmp = [0.; 480];
                        probability = probability.max(states[c].process_frame(&mut tmp, &input));
                    }
                    if probability * 100. >= v[0] {
                        self.hold = (v[1] * rate / 1000.) as usize;
                    }
                    for pair in block.chunks_exact_mut(2) {
                        let target = if self.hold > 0 { 1. } else { linear(v[2]) };
                        self.env = target
                            + (self.env - target)
                                * coeff(if target > self.env { 3. } else { v[3] });
                        self.hold = self.hold.saturating_sub(1);
                        pair[0] *= self.env;
                        pair[1] *= self.env;
                    }
                }
            }
            Suppress => {
                for block in samples.chunks_exact_mut(960) {
                    for c in 0..2 {
                        if let Some(states) = &mut self.rn {
                            let mut input = [0.; 480];
                            let mut output = [0.; 480];
                            for i in 0..480 {
                                input[i] = block[i * 2 + c] * 32768.;
                            }
                            states[c].process_frame(&mut output, &input);
                            for i in 0..480 {
                                let x = &mut block[i * 2 + c];
                                let dry = std::mem::replace(
                                    &mut self.previous.as_mut().unwrap()[c][i],
                                    *x,
                                );
                                *x = dry + (output[i] / 32768. - dry) * v[0] / 100.;
                            }
                        }
                        if let Some(states) = &mut self.speex {
                            let scale = 32767. / block.iter().map(|x| x.abs()).fold(1., f32::max);
                            let mut data = [0i16; 480];
                            for i in 0..480 {
                                data[i] = (block[i * 2 + c] * scale) as i16;
                            }
                            states[c].run(&mut data, v[1].round() as i32);
                            for i in 0..480 {
                                block[i * 2 + c] = data[i] as f32 / scale;
                            }
                        }
                    }
                }
            }
            Gate => {
                let close = linear(v[0]);
                let open = linear(v[1]);
                let attack = 1. / (rate * v[2] / 1000.).max(1.);
                let release = 1. / (rate * v[4] / 1000.).max(1.);
                for f in samples.chunks_exact_mut(2) {
                    let level = f[0].abs().max(f[1].abs());
                    if level >= open {
                        self.open = true;
                    }
                    if self.open {
                        if level >= close {
                            self.hold = (v[3] * rate / 1000.) as usize;
                        } else if self.hold > 0 {
                            self.hold -= 1;
                        } else {
                            self.open = false;
                        }
                    }
                    self.env = if self.open {
                        (self.env + attack).min(1.)
                    } else {
                        (self.env - release).max(0.)
                    };
                    f[0] *= self.env;
                    f[1] *= self.env;
                }
            }
            Limiter => {
                let max = linear(v[0]);
                let release = coeff(v[1]);
                for f in samples.chunks_exact_mut(2) {
                    let target = max / f[0].abs().max(f[1].abs()).max(max);
                    self.env = target.min(1. + (self.env - 1.) * release);
                    f[0] *= self.env;
                    f[1] *= self.env;
                }
            }
            Compressor | Expander | Upward => {
                let attack = coeff(v[2]);
                let release = coeff(v[3]);
                let rms = coeff(10.);
                let key = self
                    .source
                    .as_ref()
                    .map(|a| f32::from_bits(a.load(Ordering::Relaxed)));
                for f in samples.chunks_exact_mut(2) {
                    let mut level = f[0].abs().max(f[1].abs());
                    if kind == Compressor && self.stage.sidechain.is_some() {
                        level = key.unwrap_or(0.);
                    }
                    if kind != Compressor && !self.stage.peak {
                        self.power = rms * self.power + (1. - rms) * level * level;
                        level = self.power.sqrt();
                    }
                    let delta = 20. * level.max(0.000001).log10() - v[1];
                    let db = match kind {
                        Compressor => -delta.max(0.) * (1. - 1. / v[0].max(1.)),
                        Expander => delta.min(0.) * (v[0] - 1.),
                        _ => {
                            let k = v[5];
                            let under = if k > 0. && delta.abs() < k / 2. {
                                (delta - k / 2.).powi(2) / (2. * k)
                            } else {
                                (-delta).max(0.)
                            };
                            (under * (1. - v[0])).min(60.)
                        }
                    };
                    let target = linear(v[4] + db);
                    let a = if (kind != Compressor) == (target > self.env) {
                        attack
                    } else {
                        release
                    };
                    self.env = target + (self.env - target) * a;
                    f[0] *= self.env;
                    f[1] *= self.env;
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn denoise_accepts_small_packets_without_losing_samples() {
        let mut d = DspChain::new(48000);
        d.update_filters(
            Filters {
                denoise_enabled: true,
                ..Filters::default()
            },
            48000,
        );
        let mut total = 0;
        for _ in 0..7 {
            let mut data = vec![0.01; 256];
            d.process_capture(&mut data);
            total += data.len();
        }
        assert_eq!(total, 960);
        assert_eq!(total + d.finish_capture().len(), 7 * 256);
    }
    #[test]
    fn stereo_filters_do_not_leak() {
        let mut d = DspChain::new(48000);
        d.update_filters(Filters::default(), 48000);
        let mut samples = [0.; 256];
        samples[0] = 0.8;
        d.process_block(&mut samples);
        assert!(samples[0] > 0.);
        assert!(samples.chunks_exact(2).all(|frame| frame[1] == 0.));
    }
    #[test]
    fn limiter_follows_gain() {
        let mut d = DspChain::new(48000);
        d.update_filters(
            Filters {
                gain_db: 18.,
                limiter_ceiling_db: -6.,
                ..Filters::default()
            },
            48000,
        );
        let mut samples = [0.8; 256];
        d.process_block(&mut samples);
        assert!(samples.iter().all(|v| v.abs() <= 0.502));
    }
}

#[cfg(test)]
mod stack_tests {
    use super::*;
    fn run(stages: Vec<Stage>, input: f32) -> f32 {
        let mut chain = DspChain::new(48000);
        chain.update_filters(
            Filters {
                stack: Some(stages),
                ..Default::default()
            },
            48000,
        );
        let mut data = vec![input; 960];
        chain.process_capture(&mut data);
        assert!(data.iter().all(|s| s.is_finite()));
        data[0]
    }
    #[test]
    fn gain_order_duplicates_and_bypass() {
        let mut gain = Stage::new(1, Gain);
        gain.set(0, 6.);
        let limiter = Stage::new(2, Limiter);
        let before = run(vec![gain.clone(), limiter.clone()], 0.4);
        let after = run(vec![limiter, gain.clone()], 0.4);
        assert!((before - 0.5012).abs() < 0.001 && (after - 0.798).abs() < 0.001);
        let mut other = gain.clone();
        other.id = 3;
        assert!((run(vec![gain.clone(), other.clone()], 0.1) - 0.398).abs() < 0.001);
        other.enabled = false;
        assert!((run(vec![gain, other], 0.1) - 0.1995).abs() < 0.001);
        assert_eq!(run(vec![], 0.2), 0.2);
    }
    #[test]
    fn every_builtin_accepts_audio_and_round_trips() {
        for kind in crate::rack::Kind::ALL {
            if kind == Vst {
                continue;
            }
            let stage = Stage::new(1, kind);
            let settings = Filters {
                stack: Some(vec![stage.clone()]),
                ..Default::default()
            };
            let restored: Filters =
                serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
            assert_eq!(restored, settings);
            run(vec![stage], 0.25);
        }
        let mut speex = Stage::new(1, Suppress);
        speex.speex = true;
        run(vec![speex], 0.25);
        assert_eq!(run(vec![Stage::new(1, Invert)], 0.25), -0.25);
    }
    #[test]
    fn gate_respects_hold_and_close_threshold() {
        let mut g = Stage::new(1, Gate);
        g.values = [-40., -20., 0., 2., 0., 0.];
        let mut chain = DspChain::new(48000);
        chain.update_filters(
            Filters {
                stack: Some(vec![g]),
                ..Default::default()
            },
            48000,
        );
        let mut data = [0.02; 2];
        chain.process_block(&mut data);
        assert_eq!(data, [0.; 2]);
        chain.process_block(&mut [0.25; 2]);
        let mut mid = [0.02; 2];
        chain.process_block(&mut mid);
        assert_eq!(mid, [0.02; 2]);
        let mut tail = [0.001; 200];
        chain.process_block(&mut tail);
        assert_eq!(tail[191], 0.001);
        assert_eq!(tail[192], 0.);
    }
    #[test]
    fn compressor_ducks_from_another_input() {
        let mut chain = DspChain::new(48000);
        let key = Arc::new(AtomicU32::new(1f32.to_bits()));
        chain.set_sources(vec![("other".into(), key.clone())]);
        let mut stage = Stage::new(1, Compressor);
        stage.sidechain = Some("other".into());
        chain.update_filters(
            Filters {
                stack: Some(vec![stage]),
                ..Default::default()
            },
            48000,
        );
        let mut samples = vec![0.1; 48000];
        chain.process_capture(&mut samples);
        assert!(samples[47999] < 0.02);
        key.store(0, Ordering::Relaxed);
        samples.fill(0.1);
        chain.process_capture(&mut samples);
        assert!(samples[47999] > 0.099);
    }
}
