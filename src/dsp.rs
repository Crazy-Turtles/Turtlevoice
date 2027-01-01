use biquad::coefficients::{Coefficients, Type};
use biquad::frequency::ToHertz;
use biquad::Biquad;
use biquad::DirectForm1;
use biquad::Q_BUTTERWORTH_F32;
use nnnoiseless::DenoiseState;

use crate::config::Filters;

type BiquadF32 = DirectForm1<f32>;

pub struct DspChain {
    filters: Filters,
    sample_rate: f32,

    highpass: Option<[BiquadF32; 2]>,
    lowpass: Option<[BiquadF32; 2]>,
    eq_low: Option<[BiquadF32; 2]>,
    eq_low_mid: Option<[BiquadF32; 2]>,
    eq_mid: Option<[BiquadF32; 2]>,
    eq_high_mid: Option<[BiquadF32; 2]>,
    eq_high: Option<[BiquadF32; 2]>,

    gate_env: f32,
    comp_env: f32,
    limiter_env: f32,

    denoise_l: Option<Box<DenoiseState<'static>>>,
    denoise_r: Option<Box<DenoiseState<'static>>>,

    gain_linear: f32,
    pending: Vec<f32>,
    right: Option<Box<DspChain>>,
    scratch: Vec<f32>,
}

impl DspChain {
    pub fn new(sample_rate: u32) -> Self {
        let mut chain = Self {
            filters: Filters::default(),
            sample_rate: sample_rate as f32,
            highpass: None,
            lowpass: None,
            eq_low: None,
            eq_low_mid: None,
            eq_mid: None,
            eq_high_mid: None,
            eq_high: None,
            gate_env: 1.0,
            comp_env: 1.0,
            limiter_env: 1.0,
            denoise_l: None,
            denoise_r: None,
            gain_linear: 1.0,
            pending: Vec::new(),
            right: None,
            scratch: Vec::new(),
        };
        chain.rebuild_filters();
        chain
    }

    pub fn update_filters(&mut self, filters: Filters, sample_rate: u32) {
        self.filters = filters;
        self.sample_rate = sample_rate as f32;
        self.rebuild_filters();
        self.gain_linear = 10f32.powf(self.filters.gain_db / 20.0);
    }

    fn make_biquad(
        filter_type: Type<f32>,
        freq_hz: f32,
        q: f32,
        gain_db: f32,
        sr: f32,
    ) -> Option<[BiquadF32; 2]> {
        if freq_hz <= 0.0 || freq_hz >= sr * 0.5 {
            return None;
        }
        let ty = match filter_type {
            Type::PeakingEQ(_) => Type::PeakingEQ(gain_db),
            Type::LowShelf(_) => Type::LowShelf(gain_db),
            Type::HighShelf(_) => Type::HighShelf(gain_db),
            _ => filter_type,
        };
        let coeffs = Coefficients::<f32>::from_params(ty, sr.hz(), freq_hz.hz(), q).ok()?;
        Some([DirectForm1::new(coeffs), DirectForm1::new(coeffs)])
    }

    fn rebuild_filters(&mut self) {
        let sr = self.sample_rate;
        let f = &self.filters;

        self.highpass = if f.highpass_enabled && f.highpass_hz > 0.0 {
            Self::make_biquad(Type::HighPass, f.highpass_hz, Q_BUTTERWORTH_F32, 0.0, sr)
        } else {
            None
        };

        self.lowpass = if f.lowpass_enabled && f.lowpass_hz > 0.0 {
            Self::make_biquad(Type::LowPass, f.lowpass_hz, Q_BUTTERWORTH_F32, 0.0, sr)
        } else {
            None
        };

        if f.eq_enabled {
            self.eq_low = Self::make_biquad(Type::LowShelf(0.0), 120.0, 0.7, f.eq_low_gain_db, sr);
            self.eq_low_mid =
                Self::make_biquad(Type::PeakingEQ(0.0), 400.0, 1.0, f.eq_low_mid_gain_db, sr);
            self.eq_mid =
                Self::make_biquad(Type::PeakingEQ(0.0), 1500.0, 1.0, f.eq_mid_gain_db, sr);
            self.eq_high_mid =
                Self::make_biquad(Type::PeakingEQ(0.0), 4000.0, 1.0, f.eq_high_mid_gain_db, sr);
            self.eq_high =
                Self::make_biquad(Type::HighShelf(0.0), 10000.0, 0.7, f.eq_high_gain_db, sr);
        } else {
            self.eq_low = None;
            self.eq_low_mid = None;
            self.eq_mid = None;
            self.eq_high_mid = None;
            self.eq_high = None;
        }

        if f.denoise_enabled && self.denoise_l.is_none() {
            self.denoise_l = Some(DenoiseState::new());
            self.denoise_r = Some(DenoiseState::new());
        }
        if !f.denoise_enabled {
            self.denoise_l = None;
            self.denoise_r = None;
        }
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
    }
    fn needs_frames(&self) -> bool {
        self.filters.denoise_enabled && self.filters.denoise_strength > 0.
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
        let f = &self.filters;
        if f.mute {
            samples.fill(0.0);
            return;
        }

        let frames = samples.len() / 2;

        for i in 0..frames {
            let l_idx = i * 2;
            let r_idx = i * 2 + 1;
            let mut l = samples[l_idx];
            let mut r = samples[r_idx];

            // EQ
            if let Some(ref mut bq) = self.eq_low {
                l = bq[0].run(l);
                r = bq[1].run(r);
            }
            if let Some(ref mut bq) = self.eq_low_mid {
                l = bq[0].run(l);
                r = bq[1].run(r);
            }
            if let Some(ref mut bq) = self.eq_mid {
                l = bq[0].run(l);
                r = bq[1].run(r);
            }
            if let Some(ref mut bq) = self.eq_high_mid {
                l = bq[0].run(l);
                r = bq[1].run(r);
            }
            if let Some(ref mut bq) = self.eq_high {
                l = bq[0].run(l);
                r = bq[1].run(r);
            }

            // HPF / LPF
            if let Some(ref mut bq) = self.highpass {
                l = bq[0].run(l);
                r = bq[1].run(r);
            }
            if let Some(ref mut bq) = self.lowpass {
                l = bq[0].run(l);
                r = bq[1].run(r);
            }

            // Noise Gate
            if f.gate_enabled {
                let peak = l.abs().max(r.abs());
                let thresh = 10f32.powf(f.gate_threshold_db / 20.0);
                let attack_coeff = (-1.0 / (f.gate_attack_ms / 1000.0 * self.sample_rate)).exp();
                let release_coeff = (-1.0 / (f.gate_release_ms / 1000.0 * self.sample_rate)).exp();
                let coeff = if peak > thresh {
                    attack_coeff
                } else {
                    release_coeff
                };
                self.gate_env =
                    coeff * self.gate_env + (1.0 - coeff) * if peak > thresh { 1.0 } else { 0.0 };
                l *= self.gate_env;
                r *= self.gate_env;
            }

            // Compressor
            if f.comp_enabled {
                let peak = l.abs().max(r.abs());
                let thresh = 10f32.powf(f.comp_threshold_db / 20.0);
                {
                    let over_db = 20.0 * (peak / thresh).max(1.).log10();
                    let reduction_db = over_db * (1.0 - 1.0 / f.comp_ratio);
                    let makeup = 10f32.powf(f.comp_makeup_db / 20.0);
                    let target_gain = 10f32.powf(-reduction_db / 20.0) * makeup;
                    let attack_coeff =
                        (-1.0 / (f.comp_attack_ms / 1000.0 * self.sample_rate)).exp();
                    let release_coeff =
                        (-1.0 / (f.comp_release_ms / 1000.0 * self.sample_rate)).exp();
                    let coeff = if target_gain < self.comp_env {
                        attack_coeff
                    } else {
                        release_coeff
                    };
                    self.comp_env = coeff * self.comp_env + (1.0 - coeff) * target_gain;
                    l *= self.comp_env;
                    r *= self.comp_env;
                }
            }

            l *= self.gain_linear;
            r *= self.gain_linear;
            // Limiter
            if f.limiter_enabled {
                let ceiling = 10f32.powf(f.limiter_ceiling_db / 20.0);
                let peak = l.abs().max(r.abs());
                {
                    let target_gain = ceiling / peak.max(ceiling);
                    let coeff = if target_gain < self.limiter_env {
                        0.0
                    } else {
                        0.999
                    };
                    self.limiter_env = coeff * self.limiter_env + (1.0 - coeff) * target_gain;
                    l *= self.limiter_env;
                    r *= self.limiter_env;
                }
            }

            // Mono
            if f.mono {
                let mono = (l + r) * 0.5;
                samples[l_idx] = mono.clamp(-1.0, 1.0);
                samples[r_idx] = mono.clamp(-1.0, 1.0);
            } else {
                samples[l_idx] = l.clamp(-1.0, 1.0);
                samples[r_idx] = r.clamp(-1.0, 1.0);
            }
        }

        // RNNoise denoise (frame-based, process after other filters)
        if f.denoise_enabled && f.denoise_strength > 0.0 {
            self.process_denoise(samples);
        }
    }

    fn process_denoise(&mut self, samples: &mut [f32]) {
        const FRAME_SIZE: usize = 480;
        let total_frames = samples.len() / 2;
        let mut offset = 0;

        while offset + FRAME_SIZE <= total_frames {
            // Extract left and right channel frames
            let mut l_input = [0.0f32; FRAME_SIZE];
            let mut r_input = [0.0f32; FRAME_SIZE];
            let mut l_output = [0.0f32; FRAME_SIZE];
            let mut r_output = [0.0f32; FRAME_SIZE];

            for i in 0..FRAME_SIZE {
                let idx = (offset + i) * 2;
                l_input[i] = samples[idx] * 32768.;
                r_input[i] = samples[idx + 1] * 32768.;
            }

            // Process left channel
            if let Some(ref mut state) = self.denoise_l {
                state.process_frame(&mut l_output, &l_input);
                let strength = self.filters.denoise_strength;
                for i in 0..FRAME_SIZE {
                    let idx = (offset + i) * 2;
                    samples[idx] =
                        l_output[i] / 32768. * strength + samples[idx] * (1.0 - strength);
                }
            }

            // Process right channel
            if let Some(ref mut state) = self.denoise_r {
                state.process_frame(&mut r_output, &r_input);
                let strength = self.filters.denoise_strength;
                for i in 0..FRAME_SIZE {
                    let idx = (offset + i) * 2 + 1;
                    samples[idx] =
                        r_output[i] / 32768. * strength + samples[idx] * (1.0 - strength);
                }
            }

            offset += FRAME_SIZE;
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
