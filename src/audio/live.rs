use super::*;
use parking_lot::Mutex;
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::mpsc::{self, SyncSender},
};

pub struct Clock {
    #[cfg(test)]
    pub simulate_unplug: AtomicBool,
    pub offset: Duration,
    start: Instant,
    paused: Mutex<(Duration, Option<Instant>)>,
    pub dir: PathBuf,
    pub status: Mutex<String>,
    pub xruns: AtomicU64,
    pub drops: AtomicU64,
    pub marks: AtomicU64,
}
impl Clock {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            #[cfg(test)]
            simulate_unplug: AtomicBool::new(false),
            offset: Duration::ZERO,
            start: Instant::now(),
            paused: Mutex::new((Duration::ZERO, None)),
            dir,
            status: Mutex::new(String::new()),
            xruns: AtomicU64::new(0),
            drops: AtomicU64::new(0),
            marks: AtomicU64::new(0),
        }
    }
    pub fn elapsed(&self) -> Duration {
        let s = self.paused.lock();
        self.offset
            + s.1
                .unwrap_or_else(Instant::now)
                .duration_since(self.start)
                .saturating_sub(s.0)
    }
    pub fn paused(&self) -> bool {
        self.paused.lock().1.is_some()
    }
    pub fn toggle(&self) {
        let mut s = self.paused.lock();
        if let Some(t) = s.1.take() {
            s.0 += t.elapsed()
        } else {
            s.1 = Some(Instant::now())
        }
    }
    pub fn mark(&self) -> std::io::Result<()> {
        self.note("")
    }
    pub fn note(&self, label: &str) -> std::io::Result<()> {
        let label: String = label
            .chars()
            .filter(|c| !c.is_control())
            .take(300)
            .collect();
        let time = self.elapsed().as_secs_f64();
        let n = self.marks.load(Ordering::Relaxed) + 1;
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(self.dir.join("chapters.txt"))?;
        writeln!(f, "{time:.3}\t{time:.3}\tChapter {n} {label}")?;
        f.sync_data()?;
        self.marks.store(n, Ordering::Relaxed);
        Ok(())
    }
    fn report(&self, msg: String) {
        log::warn!("{msg}");
        *self.status.lock() = msg;
    }
}
pub struct Live {
    pub clock: Arc<Clock>,
    pub path: PathBuf,
    pub worker: Option<thread::JoinHandle<Result<(), String>>>,
}

// Windowed sinc with a fixed polyphase table. Histories span device packets.
pub struct Src {
    table: Vec<[f32; 48]>,
    hist: [[f32; 2]; 48],
    pos: usize,
    phase: f64,
    step: f64,
}
impl Src {
    pub fn new(input: u32, output: u32) -> Self {
        let cut = (output as f64 / input as f64).min(1.) * 0.93;
        let table = (0..256)
            .map(|k| {
                let mut co = [0.; 48];
                for (i, c) in co.iter_mut().enumerate() {
                    let x = i as f64 - 23. - k as f64 / 256.;
                    let pi = std::f64::consts::PI;
                    *c = (if x == 0. {
                        cut
                    } else {
                        (x * pi * cut).sin() / (pi * x)
                    } * (0.5 + 0.5 * (pi * x / 24.).cos())) as f32;
                }
                let sum = co.iter().sum::<f32>();
                for c in &mut co {
                    *c /= sum
                }
                co
            })
            .collect();
        Self {
            table,
            hist: [[0.; 2]; 48],
            pos: 0,
            phase: 0.,
            step: output as f64 / input as f64,
        }
    }
    pub fn process(&mut self, data: &[f32], correction: f64, out: &mut Vec<f32>) {
        out.clear();
        let step = self.step * correction;
        for f in data.chunks_exact(2) {
            self.pos = (self.pos + 47) % 48;
            self.hist[self.pos] = [f[0], f[1]];
            self.phase += step;
            while self.phase >= 1. {
                self.phase -= 1.;
                let mut pair = [0.; 2];
                let row = &self.table[((self.phase / step * 256.) as usize).min(255)];
                for (j, &c) in row.iter().enumerate() {
                    let x = self.hist[(self.pos + j) % 48];
                    pair[0] += x[0] * c;
                    pair[1] += x[1] * c;
                }
                out.extend(pair);
            }
        }
    }
}

struct Spool {
    base: PathBuf,
    spec: hound::WavSpec,
    writer: hound::WavWriter<std::io::BufWriter<std::fs::File>>,
    part: u32,
    frames: u64,
}
pub(super) fn part_path(path: &Path, n: u32) -> PathBuf {
    if n == 0 {
        path.into()
    } else {
        path.with_extension(format!("{n:04}.wav"))
    }
}
impl Spool {
    fn new(base: PathBuf, channels: u16, rate: u32) -> Result<Self, String> {
        let spec = hound::WavSpec {
            channels,
            sample_rate: rate,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let writer = create_wav(&base, spec)?;
        Ok(Self {
            base,
            spec,
            writer,
            frames: 0,
            part: 0,
        })
    }
    fn push(&mut self, stereo: &[f32]) -> Result<(), String> {
        let before = self.frames;
        for p in stereo.chunks_exact(2) {
            if self.writer.duration() >= self.spec.sample_rate * 1800 {
                self.part += 1;
                let next = create_wav(&part_path(&self.base, self.part), self.spec)?;
                std::mem::replace(&mut self.writer, next)
                    .finalize()
                    .map_err(|e| e.to_string())?;
            }
            if self.spec.channels == 1 {
                self.writer
                    .write_sample((p[0] + p[1]) * 0.5)
                    .map_err(|e| e.to_string())?
            } else {
                for &x in p {
                    self.writer.write_sample(x).map_err(|e| e.to_string())?
                }
            }
            self.frames += 1;
        }
        let rate = self.spec.sample_rate as u64;
        if before / rate != self.frames / rate {
            self.writer.flush().map_err(|e| e.to_string())?
        }
        Ok(())
    }
}

impl TrackHandle {
    pub(super) fn reader(
        &self,
    ) -> Result<Box<dyn Iterator<Item = Result<f32, String>> + '_>, String> {
        if let Some(runtime) = &self.live {
            let mut index = 0;
            let mut reader = hound::WavReader::open(&runtime.path)
                .map_err(|e| e.to_string())?
                .into_samples::<f32>();
            let mut remaining = self.frames_written.load(Ordering::Relaxed) * self.channels as u64;
            Ok(Box::new(std::iter::from_fn(move || {
                if remaining == 0 {
                    return None;
                }
                remaining -= 1;
                if let Some(x) = reader.next() {
                    return Some(x.map_err(|e| e.to_string()));
                }
                index += 1;
                match hound::WavReader::open(part_path(&runtime.path, index)) {
                    Ok(r) => {
                        reader = r.into_samples();
                        Some(
                            reader
                                .next()
                                .ok_or_else(|| "Empty recovery segment".to_string())
                                .and_then(|x| x.map_err(|e| e.to_string())),
                        )
                    }
                    Err(e) => Some(Err(e.to_string())),
                }
            })))
        } else {
            Ok(Box::new(self.buffer.read().clone().into_iter().map(Ok)))
        }
    }
}

struct Packet {
    data: Vec<f32>,
    time: Duration,
}
fn open_stream(
    device: Device,
    cfg: cpal::SupportedStreamConfig,
    clock: Arc<Clock>,
    name: String,
    tx: SyncSender<Packet>,
    pool: Arc<Mutex<mpsc::Receiver<Vec<f32>>>>,
    failed: Arc<AtomicBool>,
) -> Result<Stream, String> {
    let channels = cfg.channels() as usize;
    let errors = clock.clone();
    let err = move |e: cpal::Error| {
        if e.kind() == cpal::ErrorKind::Xrun {
            errors.xruns.fetch_add(1, Ordering::Relaxed);
            log::warn!("{name} discontinuity at {:?}", errors.elapsed());
            return;
        }
        failed.store(true, Ordering::Release);
        errors.report(format!("{name}: {e}"))
    };
    let send = move |info: &cpal::InputCallbackInfo, size: usize, read: &dyn Fn(usize) -> f32| {
        if clock.paused() {
            return;
        }
        // Hardware integration tests exercise WASAPI scheduling without saving mic content.
        #[cfg(test)]
        let read = {
            let _ = read;
            |i: usize| (i as f32 * 0.05).sin() * 0.1
        };
        let Ok(mut data) = pool.lock().try_recv() else {
            clock.drops.fetch_add(1, Ordering::Relaxed);
            return;
        };
        data.clear();
        for i in (0..size / channels).map(|n| n * channels) {
            let x = read(i);
            data.push(x);
            data.push(if channels == 1 { x } else { read(i + 1) });
        }
        let stamp = info.timestamp();
        let age = stamp.callback.duration_since(stamp.capture);
        let time = clock
            .elapsed()
            .saturating_sub(age.min(Duration::from_secs(1)));
        let _ = tx.try_send(Packet { data, time });
    };
    let sc: StreamConfig = cfg.clone().into();
    let stream = match cfg.sample_format() {
        SampleFormat::F32 => device.build_input_stream(
            sc,
            move |x: &[f32], info| send(info, x.len(), &|i| x[i]),
            err,
            None,
        ),
        SampleFormat::I16 => device.build_input_stream(
            sc,
            move |x: &[i16], info| send(info, x.len(), &|i| x[i] as f32 / 32768.),
            err,
            None,
        ),
        SampleFormat::U16 => device.build_input_stream(
            sc,
            move |x: &[u16], info| send(info, x.len(), &|i| x[i] as f32 / 32768. - 1.),
            err,
            None,
        ),
        _ => return Err("Unsupported microphone sample format".into()),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

// Keep a per-lane queue so a latent insert cannot shift its partner in a split track.
struct Align {
    skip: [usize; 2],
    delay: [usize; 2],
    pending: [std::collections::VecDeque<f32>; 2],
    owed: usize,
}
impl Align {
    fn new(delay: [usize; 2]) -> Self {
        Self {
            delay,
            skip: delay,
            pending: Default::default(),
            owed: 0,
        }
    }
    fn push(&mut self, chain: &mut DspChain, data: &mut Vec<f32>) {
        self.owed += data.len() / 2;
        chain.process_capture(data);
        self.take(data)
    }
    fn take(&mut self, data: &mut Vec<f32>) {
        for p in data.chunks_exact(2) {
            for c in 0..2 {
                if self.skip[c] > 0 {
                    self.skip[c] -= 1
                } else {
                    self.pending[c].push_back(p[c]);
                }
            }
        }
        data.clear();
        while self.owed > 0 && !self.pending.iter().any(|q| q.is_empty()) {
            for q in &mut self.pending {
                data.push(q.pop_front().unwrap())
            }
            self.owed -= 1;
        }
    }
    fn flush(&mut self, chain: &mut DspChain) -> Vec<f32> {
        let mut data = vec![0.; self.delay.into_iter().max().unwrap() * 2];
        chain.process_capture(&mut data);
        data.extend(chain.finish_capture());
        self.take(&mut data);
        data
    }
}
pub fn start(
    device: Device,
    cfg: cpal::SupportedStreamConfig,
    meter: DeviceInfo,
    track: &TrackHandle,
    clock: Arc<Clock>,
    stop: Arc<AtomicBool>,
    index: usize,
    config: &SessionConfig,
    pre: usize,
) -> Result<Live, String> {
    let name = track.device_name.clone();
    let id = device.id().map_err(|e| e.to_string())?;
    let rate = track.sample_rate;
    let path = clock.dir.join(format!("mic-{index}-processed.wav"));
    let mut wet = Spool::new(path.clone(), track.channels, rate)?;
    let mut dry = if config.keep_dry {
        Some(Spool::new(
            clock.dir.join(format!("mic-{index}-dry.wav")),
            cfg.channels().min(2),
            48000,
        )?)
    } else {
        None
    };
    let dsp = track.dsp.clone();
    let frames = track.frames_written.clone();
    let (tx, rx) = mpsc::sync_channel(64);
    let (free, pool) = mpsc::sync_channel(64);
    for _ in 0..64 {
        free.send(Vec::with_capacity(8192)).unwrap()
    }
    let pool = Arc::new(Mutex::new(pool));
    let failed = Arc::new(AtomicBool::new(false));
    let create = {
        let clock = clock.clone();
        let name = name.clone();
        let cfg = cfg.clone();
        let failed = failed.clone();
        move |dev| {
            open_stream(
                dev,
                cfg.clone(),
                clock.clone(),
                name.clone(),
                tx.clone(),
                pool.clone(),
                failed.clone(),
            )
        }
    };
    let mut sends = Vec::new();
    if let Some(id) = &config.monitor_out {
        sends.push(SendBus::new(id, clock.clone())?)
    }
    if config.exclude.as_ref() != Some(&name) {
        if let Some(id) = &config.send_out {
            sends.push(SendBus::new(id, clock.clone())?)
        }
    }
    let mut history: Vec<f32> = meter.history.lock().drain(..).collect();
    history.drain(..history.len().saturating_sub(pre));
    let mut stream = Some(create(device)?);
    let state = clock.clone();
    let worker = thread::spawn(move || {
        let result = (|| -> Result<(), String> {
            let mut align = Align::new(dsp.read().delays());
            let mut src = Src::new(cfg.sample_rate(), 48000);
            let mut export = Src::new(48000, rate);
            let mut stereo = Vec::new();
            let mut converted = Vec::new();
            let mut count = 0u64;
            let mut echo_retry = Instant::now();
            let mut first = true;
            let mut last = Instant::now();
            let mut retry = Instant::now();
            let mut correction = 1.;
            let mut filtered_error = 0.;
            let mut save = |data: &[f32]| -> Result<(), String> {
                if rate == 48000 {
                    wet.push(data)?
                } else {
                    export.process(data, 1., &mut converted);
                    wet.push(&converted)?
                }
                frames.store(wet.frames, Ordering::Relaxed);
                Ok(())
            };
            if !history.is_empty() {
                count = history.len() as u64 / 2;
                if let Some(raw) = &mut dry {
                    raw.push(&history)?
                }
                align.push(&mut dsp.write(), &mut history);
                save(&history)?;
            }
            loop {
                if stop.load(Ordering::Acquire) {
                    stream.take();
                }
                #[cfg(test)]
                if state.simulate_unplug.swap(false, Ordering::AcqRel) {
                    stream.take();
                    failed.store(true, Ordering::Release);
                }
                let packet = match rx.recv_timeout(Duration::from_millis(40)) {
                    Ok(p) => p,
                    Err(_) if stop.load(Ordering::Acquire) => break,
                    Err(_) if state.paused() => {
                        last = Instant::now();
                        continue;
                    }
                    Err(_) => {
                        if (failed.load(Ordering::Acquire)
                            || last.elapsed() > Duration::from_secs(2))
                            && Instant::now() >= retry
                        {
                            stream.take();
                            state.report(format!("{name} disconnected. Retrying..."));
                            retry = Instant::now() + Duration::from_secs(2);
                            if let Some(dev) = cpal::default_host().device_by_id(&id) {
                                if let Ok(s) = create(dev) {
                                    stream = Some(s);
                                    failed.store(false, Ordering::Release);
                                    last = Instant::now();
                                    state.report(format!("{name} reconnected. Check gap."));
                                }
                            }
                        }
                        continue;
                    }
                };
                last = Instant::now();
                let expected = packet.time.as_secs_f64() * 48000.;
                let error = expected - count as f64;
                // Align initial starts and fill missing intervals. Smooth callback jitter separately from drift.
                if error > 4800. || (first && error > 1.) {
                    let mut gap = error.round() as usize;
                    if !first {
                        state.drops.fetch_add(1, Ordering::Relaxed);
                    }
                    while gap > 0 {
                        let n = gap.min(480);
                        stereo.clear();
                        stereo.resize(n * 2, 0.);
                        if let Some(raw) = &mut dry {
                            raw.push(&stereo)?
                        }
                        align.push(&mut dsp.write(), &mut stereo);
                        save(&stereo)?;
                        count += n as u64;
                        gap -= n;
                    }
                    filtered_error = 0.;
                } else {
                    filtered_error += 0.005 * (error - filtered_error);
                    correction = 1. + (filtered_error / 240000.).clamp(-0.001, 0.001);
                }
                first = false;
                src.process(&packet.data, correction, &mut stereo);
                let _ = free.try_send(packet.data);
                count += stereo.len() as u64 / 2;
                if let Some(raw) = &mut dry {
                    raw.push(&stereo)?
                }
                meter.detect(&stereo);
                let mut chain = dsp.write();
                if Instant::now() >= echo_retry {
                    if let Err(e) = chain.start_echo() {
                        state.report(format!("Echo reference unavailable: {e}"));
                        echo_retry = Instant::now() + Duration::from_secs(5);
                    }
                }
                align.push(&mut chain, &mut stereo);
                drop(chain);
                meter.measure(&stereo);
                for send in &mut sends {
                    send.push(&stereo)
                }
                save(&stereo)?;
            }
            save(&align.flush(&mut dsp.write()))?;
            wet.writer.finalize().map_err(|e| e.to_string())?;
            if let Some(raw) = dry {
                raw.writer.finalize().map_err(|e| e.to_string())?
            }
            Ok(())
        })();
        if let Err(e) = &result {
            state.report(format!("{name} stopped: {e}"))
        }
        result
    });
    Ok(Live {
        clock,
        path,
        worker: Some(worker),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disk_checkpoint_and_clock() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("live.wav");
        let mut w = Spool::new(path.clone(), 1, 48000).unwrap();
        w.push(&vec![0.25; 96000]).unwrap();
        let r = hound::WavReader::open(&path).unwrap();
        assert_eq!(r.duration(), 48000);
        assert!(r.into_samples::<f32>().all(|x| x.unwrap() == 0.25));
        let clock = Clock::new(tmp.path().into());
        clock.toggle();
        let t = clock.elapsed();
        clock.mark().unwrap();
        assert_eq!(clock.elapsed(), t);
        clock.toggle();
        assert!(clock.elapsed() >= t);
        assert!(std::fs::read_to_string(tmp.path().join("chapters.txt"))
            .unwrap()
            .contains("Chapter 1"));
    }
    #[test]
    fn conversion_suppresses_aliases() {
        for freq in [1000., 30000.] {
            let data: Vec<_> = (0..96000)
                .flat_map(|i| [(i as f32 * std::f32::consts::TAU * freq / 96000.).sin(), 0.])
                .collect();
            let mut out = Vec::new();
            Src::new(96000, 48000).process(&data, 1., &mut out);
            assert_eq!(out.len(), 96000);
            let rms = (out[100..].iter().map(|x| x * x).sum::<f32>() / 95900.).sqrt();
            if freq > 20000. {
                assert!(rms < 0.01, "{rms}")
            } else {
                assert!(rms > 0.45)
            }
        }
    }
}

// Each input owns a shared-mode render client. Windows sums clients on the chosen endpoint.
struct SendBus {
    _stream: Stream,
    queue: Arc<Mutex<std::collections::VecDeque<[f32; 2]>>>,
    converter: Src,
    buf: Vec<f32>,
}
impl SendBus {
    fn new(id: &str, state: Arc<Clock>) -> Result<Self, String> {
        let dev = cpal::default_host()
            .output_devices()
            .map_err(|e| e.to_string())?
            .find(|d| d.id().is_ok_and(|v| v.to_string() == id))
            .ok_or("Selected output disconnected")?;
        let cfg = dev.default_output_config().map_err(|e| e.to_string())?;
        if cfg.sample_format() != SampleFormat::F32 {
            return Err("Monitoring requires a float output device".into());
        }
        let n = cfg.channels() as usize;
        let rate = cfg.sample_rate();
        let queue = Arc::new(Mutex::new(
            std::collections::VecDeque::<[f32; 2]>::with_capacity(9600),
        ));
        let q = queue.clone();
        let stream = dev
            .build_output_stream(
                cfg.into(),
                move |out: &mut [f32], _| {
                    out.fill(0.);
                    if let Some(mut data) = q.try_lock() {
                        for f in out.chunks_exact_mut(n) {
                            let Some([l, r]) = data.pop_front() else {
                                break;
                            };
                            if n == 1 {
                                f[0] = (l + r) * 0.25
                            } else {
                                f[0] = l * 0.5;
                                f[1] = r * 0.5
                            }
                            #[cfg(test)]
                            f.fill(0.);
                        }
                    }
                },
                move |e| state.report(format!("Monitor failed: {e}")),
                None,
            )
            .map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(Self {
            _stream: stream,
            queue,
            converter: Src::new(48000, rate),
            buf: Vec::new(),
        })
    }
    fn push(&mut self, stereo: &[f32]) {
        self.converter.process(stereo, 1., &mut self.buf);
        let mut q = self.queue.lock();
        for f in self.buf.chunks_exact(2) {
            if q.len() >= 9600 {
                q.pop_front();
            }
            q.push_back([f[0], f[1]]);
        }
    }
}

pub(super) fn mix(session: &RecordingSession, name: &str) -> Result<PathBuf, String> {
    let cfg = &session.config;
    let path = cfg.output_dir.join(format!("{name}_automix.wav"));
    let n = session
        .tracks
        .iter()
        .map(|t| t.frames_written.load(Ordering::Relaxed))
        .max()
        .unwrap_or(0);
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: cfg.sample_rate,
        bits_per_sample: cfg.bit_depth as u16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = rf64::Output::new(
        &path,
        spec,
        n,
        format!(r#"[{{"name":"Auto mix","channels":2,"frames":{n}}}]"#).as_bytes(),
    )?;
    let mut inputs = session
        .tracks
        .iter()
        .map(|t| t.reader())
        .collect::<Result<Vec<_>, _>>()?;
    let mut lanes = vec![(0f32, 0f32, 0f32); session.tracks.len() * 2];
    let attack = 1. / (0.01 * cfg.sample_rate as f32);
    let release = attack / 25.;
    for _ in 0..n {
        let mut total = 0.;
        for (i, (track, reader)) in session.tracks.iter().zip(inputs.iter_mut()).enumerate() {
            let l = reader.next().transpose()?.unwrap_or(0.);
            let r = if track.channels == 1 {
                l
            } else {
                reader.next().transpose()?.unwrap_or(0.)
            };
            for j in 0..if track.split_mono { 2 } else { 1 } {
                let (a, b) = if track.split_mono {
                    let x = [l, r][j];
                    (x, x)
                } else {
                    (l, r)
                };
                let item = &mut lanes[2 * i + j];
                let power = (a * a + b * b) * 0.5;
                item.2 += (power - item.2) * if power > item.2 { attack } else { release };
                item.0 = a;
                item.1 = b;
                total += item.2;
            }
        }
        let mut out = [0., 0.];
        for &(l, r, p) in &lanes {
            let gain = p / total.max(1e-10);
            out[0] += l * gain;
            out[1] += r * gain;
        }
        for x in out {
            w.write_sample(AudioEngine::float_to_int(x, cfg.bit_depth))?
        }
    }
    w.finalize()?;
    Ok(path)
}

#[test]
fn split_denoiser_compensates_delay_and_flushes_tail() {
    use crate::rack::{Kind, Stage};
    let mut chain = DspChain::new(48000);
    let mut stage = Stage::new(1, Kind::Suppress);
    stage.values[0] = 0.;
    let dry = Filters {
        stack: Some(vec![]),
        ..Default::default()
    };
    chain.configure(
        dry.clone(),
        Some(Filters {
            stack: Some(vec![stage]),
            ..dry
        }),
        48000,
    );
    let mut a = Align::new(chain.delays());
    let input: Vec<_> = (0..2531).flat_map(|i| [i as f32 / 3000.; 2]).collect();
    let mut out = vec![];
    for chunk in input.chunks(318) {
        let mut data = chunk.to_vec();
        a.push(&mut chain, &mut data);
        out.extend(data)
    }
    out.extend(a.flush(&mut chain));
    assert_eq!(out, input);
}
