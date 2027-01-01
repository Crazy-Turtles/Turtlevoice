use crate::{
    rack::Kind::{self, *},
    speex::Canceller,
};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use parking_lot::Mutex;
use std::{
    collections::VecDeque,
    sync::Arc,
    time::{Duration, Instant},
};

// WASAPI renders captured through CPAL's output-endpoint loopback.
// Keep only the recent reference in memory. Never write it to disk.
struct Reference {
    data: VecDeque<i16>,
    end: u64,
    updated: Instant,
}
pub struct EchoPath {
    _stream: cpal::Stream,
    history: Arc<Mutex<Reference>>,
    cursor: u64,
    states: [Canceller; 2],
}
impl EchoPath {
    pub fn open() -> Result<Self, String> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("No playback device")?;
        let cfg = device.default_output_config().map_err(|e| e.to_string())?;
        if cfg.sample_format() != cpal::SampleFormat::F32 {
            return Err("Loopback requires float output".into());
        }
        let history = Arc::new(Mutex::new(Reference {
            data: VecDeque::with_capacity(48000),
            end: 0,
            updated: Instant::now(),
        }));
        let shared = history.clone();
        let channels = cfg.channels() as usize;
        let rate = cfg.sample_rate();
        let mut phase = 0;
        let stream = device
            .build_input_stream(
                cfg.into(),
                move |data: &[f32], _| {
                    let mut r = shared.lock();
                    for f in data.chunks_exact(channels) {
                        let x = (f.iter().sum::<f32>() / channels as f32 * 16384.) as i16;
                        phase += 48000;
                        while phase >= rate {
                            phase -= rate;
                            if r.data.len() == 48000 {
                                r.data.pop_front();
                            }
                            r.data.push_back(x);
                            r.end += 1;
                        }
                    }
                    r.updated = Instant::now();
                },
                |e| log::error!("Speaker reference failed: {e}"),
                None,
            )
            .map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(Self {
            _stream: stream,
            history,
            cursor: 0,
            states: [Canceller::new(), Canceller::new()],
        })
    }
    pub fn apply(&mut self, data: &mut [f32], delay: f32, mix: f32) {
        let lag = (delay * 48.) as u64;
        for f in data.chunks_exact_mut(960) {
            let mut reference = [0; 480];
            {
                let r = self.history.lock();
                if r.updated.elapsed() > Duration::from_millis(150) || r.end < lag + 480 {
                    self.cursor = 0;
                    continue;
                }
                let latest = r.end - lag - 480;
                if self.cursor == 0 || latest.abs_diff(self.cursor) > 2400 {
                    self.cursor = latest
                }
                if self.cursor + 480 > r.end {
                    continue;
                }
                let offset = (self.cursor - (r.end - r.data.len() as u64)) as usize;
                for (i, x) in reference.iter_mut().enumerate() {
                    *x = r.data[offset + i]
                }
                self.cursor += 480;
            }
            for c in 0..2 {
                let input = std::array::from_fn(|i| (f[i * 2 + c] * 16384.) as i16);
                let out = self.states[c].run(&input, &reference);
                for i in 0..480 {
                    let x = &mut f[2 * i + c];
                    *x += mix * (out[i] as f32 / 16384. - *x);
                }
            }
        }
    }
}

// Complementary one-pole bands sum exactly to dry input at unity.
// Use shared stereo power detectors to avoid image shifts.
pub struct Voice {
    low: [[f32; 2]; 5],
    power: [f32; 6],
    gain: [f32; 6],
    delay: Vec<[f32; 6]>,
    pos: usize,
    quiet: usize,
}
impl Voice {
    pub fn new(rate: u32, room: bool) -> Self {
        Self {
            low: [[0.; 2]; 5],
            power: [0.; 6],
            gain: [1.; 6],
            delay: vec![[0.; 6]; if room { rate as usize / 5 + 1 } else { 0 }],
            pos: 0,
            quiet: 0,
        }
    }
    pub fn run(&mut self, kind: Kind, v: [f32; 6], rate: f32, data: &mut [f32]) {
        let smooth = |ms: f32| 1. - (-1000. / (rate * ms)).exp();
        let lin = |db: f32| 10f32.powf(db / 20.);
        let poles = [180., 500., 1400., 3500., 7800.]
            .map(|hz| 1. - (-std::f32::consts::TAU * hz / rate).exp());
        let high =
            1. - (-std::f32::consts::TAU * if kind == DeEss { v[0] } else { 2800. } / rate).exp();
        let late = if kind == Room {
            10f32.powf(-6. * v[2] / v[1].max(1.)) * v[0] / 100.
        } else {
            0.
        };
        let floor = lin(v[3]);
        let lag = ((v[2] * rate / 1000.) as usize).min(self.delay.len());
        let fast = smooth(2.);
        let slow = smooth(65.);
        let avg = smooth(if kind == Level { 120. } else { 8. });
        let params = v.map(lin);
        for frame in data.chunks_exact_mut(2) {
            let mut residual = [frame[0], frame[1]];
            if kind == Room {
                let past = self.delay[(self.pos + self.delay.len() - lag) % self.delay.len()];
                frame.fill(0.);
                for b in 0..6 {
                    let mut band = residual;
                    if b < 5 {
                        for c in 0..2 {
                            self.low[b][c] += poles[b] * (residual[c] - self.low[b][c]);
                            band[c] = self.low[b][c];
                            residual[c] -= band[c];
                        }
                    }
                    let p = (band[0] * band[0] + band[1] * band[1]) * 0.5;
                    self.power[b] += avg * (p - self.power[b]);
                    let target = (1. - late * past[b] / self.power[b].max(1e-12)).clamp(floor, 1.);
                    self.gain[b] +=
                        if target > self.gain[b] { fast } else { slow } * (target - self.gain[b]);
                    for c in 0..2 {
                        frame[c] += band[c] * (1. + (self.gain[b] - 1.) * v[4] / 100.);
                    }
                }
                self.delay[self.pos] = self.power;
                self.pos = (self.pos + 1) % self.delay.len();
                continue;
            }
            for c in 0..2 {
                self.low[0][c] += high * (frame[c] - self.low[0][c]);
                residual[c] -= self.low[0][c];
            }
            for (i, p) in [
                frame[0] * frame[0] + frame[1] * frame[1],
                residual[0] * residual[0] + residual[1] * residual[1],
            ]
            .into_iter()
            .enumerate()
            {
                self.power[i] += avg * (p * 0.5 - self.power[i]);
            }
            let rms = self.power[0].sqrt();
            let hiss = self.power[1].sqrt();
            let target = match kind {
                DeEss if hiss > params[1] && hiss > rms * 0.35 => (params[1] / hiss).max(params[2]),
                Breath if rms < params[0] && hiss > rms * 0.45 => params[1],
                Level if rms > params[2] => {
                    self.quiet = 0;
                    (params[0] / rms).clamp(0.1, params[1])
                }
                Level => {
                    self.quiet += 1;
                    if self.quiet < (rate * 0.3) as usize {
                        self.gain[0]
                    } else {
                        1.
                    }
                }
                _ => 1.,
            };
            let a = if kind == Level {
                smooth(if target > self.gain[0] { 500. } else { 80. })
            } else if target < self.gain[0] {
                fast
            } else {
                slow
            };
            self.gain[0] += a * (target - self.gain[0]);
            for c in 0..2 {
                frame[c] +=
                    (self.gain[0] - 1.) * if kind == DeEss { residual[c] } else { frame[c] };
            }
        }
    }
}

#[test]
fn room_tails_and_bypass() {
    let input: Vec<_> = (0..48000)
        .flat_map(|i| {
            let x = (i as f32 * 0.12).sin() * if i < 8000 { 0.7 } else { 0.07 };
            [x, -x]
        })
        .collect();
    for mix in [0., 100.] {
        let mut v = Voice::new(48000, true);
        let mut data = input.clone();
        v.run(Room, [80., 650., 50., -12., mix, 0.], 48000., &mut data);
        assert!(data.chunks_exact(2).all(|f| f[0] == -f[1]));
        if mix == 0. {
            assert!(data.iter().zip(&input).all(|(a, b)| (a - b).abs() < 1e-6))
        } else {
            let power = |d: &[f32]| d[18000..21000].iter().map(|x| x * x).sum::<f32>();
            assert!(power(&data) < power(&input) * 0.8)
        }
    }
}
