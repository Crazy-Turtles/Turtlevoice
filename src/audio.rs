mod live;
mod rf64;
pub mod split;
pub mod studio;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, Host, SampleFormat, Stream, StreamConfig};
use parking_lot::RwLock;

use crate::config::{AppConfig, DeviceState, Filters, OutputFormat, SessionConfig};
use crate::dsp::DspChain;

// ---------------------------------------------------------------------------
// Device info for UI
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct DeviceInfo {
    history: Arc<parking_lot::Mutex<std::collections::VecDeque<f32>>>,
    endpoint: Option<cpal::DeviceId>,
    pub clip: Arc<AtomicU32>,
    pub name: String,
    pub is_default: bool,
    pub channels: u16,
    pub sample_rate: u32,
    pub state: Option<DeviceState>,
    pub peak_db: Arc<AtomicU32>,
    pub rms_db: Arc<AtomicU32>,
    detector: Arc<AtomicU32>,
    pub lanes: Arc<[Meter; 2]>,
    preview: Arc<RwLock<Option<DspChain>>>,
    pub is_capturing: Arc<AtomicBool>,
}

pub struct Meter {
    peak: AtomicU32,
    rms: AtomicU32,
}
impl Meter {
    fn new() -> Self {
        Self {
            peak: AtomicU32::new(f32::NEG_INFINITY.to_bits()),
            rms: AtomicU32::new(f32::NEG_INFINITY.to_bits()),
        }
    }
    pub fn levels(&self) -> (f32, f32) {
        (
            f32::from_bits(self.peak.load(Ordering::Relaxed)),
            f32::from_bits(self.rms.load(Ordering::Relaxed)),
        )
    }
    fn update(&self, data: &[f32], side: usize) {
        let mut peak = 0f32;
        let mut sum = 0f64;
        for pair in data.chunks_exact(2) {
            let x = pair[side];
            peak = peak.max(x.abs());
            sum += (x as f64).powi(2);
        }
        let rms = (sum / (data.len() / 2).max(1) as f64).sqrt() as f32;
        self.peak
            .store((20. * peak.log10()).to_bits(), Ordering::Relaxed);
        self.rms
            .store((20. * rms.log10()).to_bits(), Ordering::Relaxed);
    }
}
impl DeviceInfo {
    pub fn is_split(&self) -> bool {
        self.channels >= 2 && self.state.as_ref().is_some_and(|s| s.filters.split_mono)
    }
    fn measure(&self, data: &[f32]) {
        if data.is_empty() {
            return;
        }
        AudioEngine::update_levels_f32(data, &self.peak_db, &self.rms_db);
        for (side, m) in self.lanes.iter().enumerate() {
            m.update(data, side);
        }
    }
    fn detect(&self, samples: &[f32]) {
        if samples.iter().any(|x| x.abs() >= 0.999) {
            self.clip.store(100, Ordering::Relaxed);
        } else {
            let _ = self
                .clip
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |x| x.checked_sub(1));
        }
        self.detector.store(
            samples
                .iter()
                .fold(0f32, |peak, x| peak.max(x.abs()))
                .to_bits(),
            Ordering::Relaxed,
        );
    }
    fn sources(devices: &[DeviceInfo]) -> Vec<(String, Arc<AtomicU32>)> {
        devices
            .iter()
            .map(|d| (d.name.clone(), d.detector.clone()))
            .collect()
    }
    fn configure_preview(&self, state: &DeviceState, devices: &[DeviceInfo]) {
        let mut preview = self.preview.write();
        let chain = preview.get_or_insert_with(|| DspChain::new(48000));
        chain.set_sources(Self::sources(devices));
        configure_chain(
            chain,
            state,
            std::slice::from_ref(state),
            48000,
            self.channels >= 2 && state.filters.split_mono,
        );
    }
    pub fn peak_db(&self) -> f32 {
        f32::from_bits(self.peak_db.load(Ordering::Relaxed))
    }
    pub fn rms_db(&self) -> f32 {
        f32::from_bits(self.rms_db.load(Ordering::Relaxed))
    }
}

// ---------------------------------------------------------------------------
// Recording session
// ---------------------------------------------------------------------------

pub struct RecordingSession {
    pub config: SessionConfig,

    pub tracks: Vec<TrackHandle>,

    pub stop_flag: Arc<AtomicBool>,
}

pub struct TrackHandle {
    split_mono: bool,
    pub device_name: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub buffer: Arc<RwLock<Vec<f32>>>,
    pub dsp: Arc<RwLock<DspChain>>,
    pub live: Option<live::Live>,
    pub frames_written: Arc<AtomicU64>,
}

// ---------------------------------------------------------------------------
// Audio engine
// ---------------------------------------------------------------------------

pub struct AudioEngine {
    host: Host,
    pub devices: Arc<RwLock<Vec<DeviceInfo>>>,
    pub recording: Arc<RwLock<Option<RecordingSession>>>,
    pub config: Arc<RwLock<AppConfig>>,
    device_streams: Arc<RwLock<HashMap<String, Stream>>>,
    stop_tx: std::sync::mpsc::Sender<()>,
    _monitor_thread: thread::JoinHandle<()>,
}

impl AudioEngine {
    pub fn new(config: AppConfig) -> Self {
        let host = Host::default();
        let devices = Arc::new(RwLock::new(Vec::new()));
        let recording = Arc::new(RwLock::new(None));
        let config = Arc::new(RwLock::new(config));
        let device_streams = Arc::new(RwLock::new(HashMap::new()));

        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
        let monitor_thread = {
            let devices = devices.clone();
            let config = config.clone();
            thread::spawn(move || {
                let host = Host::default();
                Self::monitor_loop(host, devices, config, stop_rx);
            })
        };

        Self {
            host,
            devices,
            recording,
            config,
            device_streams,
            stop_tx,
            _monitor_thread: monitor_thread,
        }
    }

    fn monitor_loop(
        host: Host,
        devices: Arc<RwLock<Vec<DeviceInfo>>>,
        config: Arc<RwLock<AppConfig>>,
        stop_rx: std::sync::mpsc::Receiver<()>,
    ) {
        let mut last_enum = Instant::now();
        loop {
            if !matches!(
                stop_rx.try_recv(),
                Err(std::sync::mpsc::TryRecvError::Empty)
            ) {
                break;
            }
            if last_enum.elapsed() > Duration::from_secs(2) {
                Self::enumerate_devices(&host, &devices, &config);
                last_enum = Instant::now();
            }
            thread::sleep(Duration::from_millis(100));
        }
    }

    fn enumerate_devices(
        host: &Host,
        devices: &Arc<RwLock<Vec<DeviceInfo>>>,
        config: &Arc<RwLock<AppConfig>>,
    ) {
        let default_device = host.default_input_device();
        let default_id = default_device.and_then(|d| d.id().ok());

        // Preserve existing atomics so audio callbacks keep writing to them
        let existing: HashMap<_, _> = devices
            .read()
            .iter()
            .map(|d| (d.name.clone(), d.clone()))
            .collect();
        let mut new_devices = Vec::new();
        if let Ok(input_devices) = host.input_devices() {
            let list: Vec<_> = input_devices.map(|d| (d.to_string(), d)).collect();
            let saved = config.read().devices.clone();
            for (base, device) in &list {
                let endpoint = device.id().ok();
                let mut name = base.clone();
                if let Some(id) = &endpoint {
                    use std::hash::{Hash, Hasher};
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    id.to_string().hash(&mut h);
                    let tagged = format!("{} [{:08x}]", base, h.finish() as u32);
                    if list.iter().filter(|(n, _)| n == base).count() > 1
                        || saved.iter().any(|d| d.name == tagged)
                        || existing.contains_key(&tagged)
                    {
                        name = tagged;
                    }
                }
                let cfg = device.default_input_config().ok();
                let (channels, sample_rate) = cfg
                    .as_ref()
                    .map(|c| (c.channels(), c.sample_rate()))
                    .unwrap_or((2, 48000));

                let is_default = endpoint.is_some() && endpoint == default_id;

                // Reuse existing atomics if device was already present
                let (peak_db, rms_db, is_capturing) = existing
                    .get(&name)
                    .map(|d| (d.peak_db.clone(), d.rms_db.clone(), d.is_capturing.clone()))
                    .unwrap_or_else(|| {
                        (
                            Arc::new(AtomicU32::new(f32::NEG_INFINITY.to_bits())),
                            Arc::new(AtomicU32::new(f32::NEG_INFINITY.to_bits())),
                            Arc::new(AtomicBool::new(false)),
                        )
                    });

                new_devices.push(DeviceInfo {
                    endpoint,
                    history: existing
                        .get(&name)
                        .map(|d| d.history.clone())
                        .unwrap_or_default(),
                    clip: existing
                        .get(&name)
                        .map(|d| d.clip.clone())
                        .unwrap_or_default(),
                    detector: existing
                        .get(&name)
                        .map(|d| d.detector.clone())
                        .unwrap_or_default(),
                    lanes: existing
                        .get(&name)
                        .map(|d| d.lanes.clone())
                        .unwrap_or_else(|| Arc::new([Meter::new(), Meter::new()])),
                    preview: existing
                        .get(&name)
                        .map(|d| d.preview.clone())
                        .unwrap_or_default(),
                    name,
                    is_default,
                    channels,
                    sample_rate,
                    state: None,
                    peak_db,
                    rms_db,
                    is_capturing,
                });
            }
        }

        new_devices.sort_by(|a, b| b.is_default.cmp(&a.is_default).then(a.name.cmp(&b.name)));

        let mut current = devices.write();
        let cfg = config.read();
        for dev in &mut new_devices {
            dev.state = cfg.devices.iter().find(|d| d.name == dev.name).cloned();
        }
        *current = new_devices;
    }

    /// Force re-enumeration of devices
    pub fn outputs(&self) -> Vec<(String, String)> {
        self.host
            .output_devices()
            .into_iter()
            .flatten()
            .filter_map(|d| Some((d.id().ok()?.to_string(), d.to_string())))
            .collect()
    }
    pub fn enumerate_devices_public(&self) {
        let host = Host::default();
        Self::enumerate_devices(&host, &self.devices, &self.config);
    }

    fn find_device(&self, name: &str) -> Result<Device, String> {
        let id = self
            .devices
            .read()
            .iter()
            .find(|d| d.name == name)
            .and_then(|d| d.endpoint.clone())
            .ok_or("Input endpoint unavailable")?;
        self.host
            .device_by_id(&id)
            .ok_or_else(|| format!("Device '{}' not found", name))
    }

    fn update_levels_f32(data: &[f32], peak: &AtomicU32, rms: &AtomicU32) {
        let mut max_peak = 0.0f32;
        let mut sum_sq = 0.0f64;
        for &s in data {
            let a = s.abs();
            if a > max_peak {
                max_peak = a;
            }
            sum_sq += (s as f64) * (s as f64);
        }
        let rms_val = if data.is_empty() {
            0.0
        } else {
            (sum_sq / data.len() as f64).sqrt() as f32
        };
        let peak_db = if max_peak > 0.0 {
            20.0 * max_peak.log10()
        } else {
            f32::NEG_INFINITY
        };
        let rms_db = if rms_val > 0.0 {
            20.0 * rms_val.log10()
        } else {
            f32::NEG_INFINITY
        };
        peak.store(peak_db.to_bits(), Ordering::Relaxed);
        rms.store(rms_db.to_bits(), Ordering::Relaxed);
    }

    /// Start monitoring a device (level meter only, no recording)
    pub fn start_monitor(&self, device_name: &str) -> Result<(), String> {
        let device = self.find_device(device_name)?;
        let config = device.default_input_config().map_err(|e| e.to_string())?;
        let stream_config: StreamConfig = config.clone().into();
        let sample_format = config.sample_format();

        let meter = self
            .devices
            .read()
            .iter()
            .find(|d| d.name == device_name)
            .cloned()
            .ok_or("Device not found")?;
        let is_capturing = meter.is_capturing.clone();
        if let Some(state) = &meter.state {
            meter.configure_preview(state, &self.devices.read());
        }
        let channels = config.channels() as usize;
        let mut convert = live::Src::new(config.sample_rate(), 48000);
        let mut converted = Vec::new();
        let mut scratch = Vec::new();
        let settings = self.config.clone();
        let mut monitor = move |data: &[f32]| {
            scratch.clear();
            for frame in data.chunks_exact(channels) {
                scratch.push(frame[0]);
                scratch.push(*frame.get(1).unwrap_or(&frame[0]));
            }
            convert.process(&scratch, 1., &mut converted);
            std::mem::swap(&mut scratch, &mut converted);
            if let Some(cfg) = settings.try_read() {
                let mut h = meter.history.lock();
                if cfg.session.pre_roll {
                    h.extend(scratch.iter().copied());
                    let n = h.len().saturating_sub(192000);
                    h.drain(..n);
                } else {
                    h.clear()
                }
            }
            meter.detect(&scratch);
            if let Some(processor) = meter.preview.write().as_mut() {
                processor.process_capture(&mut scratch);
            }
            meter.measure(&scratch);
        };
        let device_name_owned = device_name.to_string();
        let err_fn = move |err: cpal::Error| {
            // Buffer underruns are common on Bluetooth/wireless devices - log but don't spam
            if !err.to_string().contains("underrun") && !err.to_string().contains("overrun") {
                log::error!("Monitor stream error on '{}': {}", device_name_owned, err);
            }
        };

        let stream = match sample_format {
            SampleFormat::F32 => device.build_input_stream(
                stream_config,
                move |data: &[f32], _| monitor(data),
                err_fn,
                None,
            ),
            SampleFormat::I16 => device.build_input_stream(
                stream_config,
                move |data: &[i16], _| {
                    monitor(&data.iter().map(|&x| x as f32 / 32768.).collect::<Vec<_>>())
                },
                err_fn,
                None,
            ),
            SampleFormat::U16 => device.build_input_stream(
                stream_config,
                move |data: &[u16], _| {
                    monitor(
                        &data
                            .iter()
                            .map(|&x| x as f32 / 32768. - 1.)
                            .collect::<Vec<_>>(),
                    )
                },
                err_fn,
                None,
            ),
            _ => return Err("Unsupported sample format".into()),
        }
        .map_err(|e| e.to_string())?;

        stream.play().map_err(|e| e.to_string())?;
        self.device_streams
            .write()
            .insert(device_name.to_string(), stream);
        is_capturing.store(true, Ordering::Relaxed);
        Ok(())
    }

    pub fn stop_monitor(&self, device_name: &str) {
        self.device_streams.write().remove(device_name);
        if let Some(d) = self.devices.read().iter().find(|d| d.name == device_name) {
            d.is_capturing.store(false, Ordering::Relaxed);
            d.detect(&[]);
            *d.preview.write() = None;
            for m in d.lanes.iter() {
                m.update(&[], 0);
            }
            d.peak_db
                .store(f32::NEG_INFINITY.to_bits(), Ordering::Relaxed);
            d.rms_db
                .store(f32::NEG_INFINITY.to_bits(), Ordering::Relaxed);
        }
    }

    pub fn resume_monitors(&self) {
        let devices = self.devices.read().clone();
        for d in devices {
            if d.state.is_some_and(|s| s.enabled) && !d.is_capturing.load(Ordering::Relaxed) {
                if let Err(err) = self.start_monitor(&d.name) {
                    log::warn!("{err}");
                }
            }
        }
    }
    /// Start recording with all enabled devices
    pub fn start_recording(&self) -> Result<(), String> {
        let mut rec_guard = self.recording.write();
        if rec_guard.is_some() {
            return Err("Already recording".into());
        }

        let config = self.config.read().session.clone();
        let connected = self.devices.read().clone();
        let enabled_devices: Vec<DeviceState> = self
            .config
            .read()
            .devices
            .iter()
            .filter(|d| d.enabled && connected.iter().any(|c| c.name == d.name))
            .cloned()
            .collect();

        if config.monitor_out.is_some() && config.monitor_out == config.send_out {
            return Err("Choose separate outputs for headphones and mix-minus.".into());
        }
        if enabled_devices.is_empty() {
            return Err("No devices enabled for recording".into());
        }

        // Stop monitor streams for devices we're about to record
        // (some audio APIs don't allow simultaneous capture on same device)
        for dev_state in &enabled_devices {
            self.stop_monitor(&dev_state.name);
        }

        std::fs::create_dir_all(&config.output_dir).map_err(|e| e.to_string())?;
        let dir = tempfile::Builder::new()
            .prefix("Session-")
            .tempdir_in(&config.output_dir)
            .map_err(|e| e.to_string())?;
        std::fs::write(
            dir.path().join("inputs.json"),
            serde_json::to_vec_pretty(&enabled_devices).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        let pre = if config.pre_roll {
            connected
                .iter()
                .filter(|d| enabled_devices.iter().any(|v| v.name == d.name))
                .map(|d| d.history.lock().len())
                .min()
                .unwrap_or(0)
        } else {
            0
        };
        let mut timeline = live::Clock::new(dir.keep());
        timeline.offset = Duration::from_secs_f64(pre as f64 / 96000.);
        let clock = Arc::new(timeline);
        if config.send_out.is_some()
            && !enabled_devices
                .iter()
                .any(|d| Some(&d.name) == config.exclude.as_ref())
        {
            return Err("Select the guest input to exclude from mix-minus".into());
        }
        std::fs::write(
            clock.dir.join("session.json"),
            serde_json::to_vec_pretty(&config).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        let mut tracks = Vec::new();
        let stop_flag = Arc::new(AtomicBool::new(false));

        struct Startup(Option<Arc<AtomicBool>>);
        impl Drop for Startup {
            fn drop(&mut self) {
                if let Some(stop) = &self.0 {
                    stop.store(true, Ordering::Release)
                }
            }
        }
        let mut startup = Startup(Some(stop_flag.clone()));
        for dev_state in &enabled_devices {
            let device = self.find_device(&dev_state.name)?;
            let input_config = device.default_input_config().map_err(|e| e.to_string())?;
            let sample_rate = config.sample_rate;
            let split_mono = dev_state.filters.split_mono && input_config.channels() >= 2;
            let channels = if !split_mono
                && (input_config.channels() == 1
                    || dev_state.filters.mono
                    || config.channels_per_track == 1)
            {
                1
            } else {
                2
            };

            let meter = connected
                .iter()
                .find(|d| d.name == dev_state.name)
                .unwrap()
                .clone();
            let buffer = Arc::new(RwLock::new(Vec::new()));
            let dsp = Arc::new(RwLock::new(DspChain::new(48000)));
            let frames_written = Arc::new(AtomicU64::new(0));

            {
                let mut d = dsp.write();
                d.set_sources(DeviceInfo::sources(&connected));
                configure_chain(&mut d, dev_state, &enabled_devices, 48000, split_mono);
            }

            dsp.write().start_echo()?;
            let mut track = TrackHandle {
                split_mono,
                device_name: dev_state.name.clone(),
                sample_rate,
                channels,
                buffer,
                dsp,
                live: None,
                frames_written,
            };
            track.live = Some(live::start(
                device,
                input_config,
                meter,
                &track,
                clock.clone(),
                stop_flag.clone(),
                tracks.len() + 1,
                &config,
                pre,
            )?);
            tracks.push(track);
        }
        startup.0 = None;
        let session = RecordingSession {
            config,

            tracks,

            stop_flag,
        };

        *rec_guard = Some(session);
        Ok(())
    }

    pub fn stop_recording(&self) -> Result<std::path::PathBuf, String> {
        let mut rec_guard = self.recording.write();
        let mut session = rec_guard.take().ok_or("Not recording")?;
        drop(rec_guard);
        session.stop_flag.store(true, Ordering::Relaxed);
        let mut errors = Vec::new();
        let clock = session.tracks[0].live.as_ref().unwrap().clock.clone();
        for track in &mut session.tracks {
            let worker = track.live.as_mut().unwrap().worker.take().unwrap();
            if let Err(e) = worker
                .join()
                .unwrap_or_else(|_| Err("Audio worker terminated".into()))
            {
                errors.push(e)
            }
            if let Some(d) = self
                .devices
                .read()
                .iter()
                .find(|d| d.name == track.device_name)
            {
                d.detect(&[]);
            }
        }
        self.resume_monitors();
        if !errors.is_empty() {
            return Err(format!(
                "Recovery WAVs in {}. {}",
                clock.dir.display(),
                errors.join(", ")
            ));
        }
        if session
            .tracks
            .iter()
            .any(|t| t.frames_written.load(Ordering::Relaxed) == 0)
        {
            return Err(format!(
                "An input received no frames. Recovery WAVs in {}",
                clock.dir.display()
            ));
        }
        let result = self
            .write_output(&session)
            .map_err(|e| format!("Recovery WAVs in {}. {e}", clock.dir.display()))?;
        let report = serde_json::json!({"output":result,"device_discontinuities":clock.xruns.load(Ordering::Relaxed),"capture_gaps":clock.drops.load(Ordering::Relaxed),"status":clock.status.lock().clone(),"inputs":session.tracks.iter().map(|t|serde_json::json!({"name":t.device_name,"frames":t.frames_written.load(Ordering::Relaxed),"channels":t.channels,"sample_rate":t.sample_rate})).collect::<Vec<_>>()});
        std::fs::write(clock.dir.join("report.json"), report.to_string())
            .map_err(|e| format!("Saved {} but could not write report: {e}", result.display()))?;
        if clock.drops.load(Ordering::Relaxed) > 0 || !clock.status.lock().is_empty() {
            return Err(format!(
                "Saved {} with capture warnings. Check {}",
                result.display(),
                clock.dir.display()
            ));
        }
        for track in &session.tracks {
            let path = &track.live.as_ref().unwrap().path;
            let segments = track
                .frames_written
                .load(Ordering::Relaxed)
                .div_ceil(1800 * track.sample_rate as u64);
            for n in 0..segments {
                let _ = std::fs::remove_file(live::part_path(path, n as u32));
            }
        }
        Ok(result)
    }
    pub fn clock(&self) -> Option<Arc<live::Clock>> {
        Some(
            self.recording
                .read()
                .as_ref()?
                .tracks
                .first()?
                .live
                .as_ref()?
                .clock
                .clone(),
        )
    }

    fn write_output(&self, session: &RecordingSession) -> Result<std::path::PathBuf, String> {
        let config = &session.config;
        let timestamp = chrono::Local::now().format("%Y%m%d_%H%M%S_%3f");
        let file_name = config
            .file_name_pattern
            .replace("{timestamp}", &timestamp.to_string());

        std::fs::create_dir_all(&config.output_dir).map_err(|e| e.to_string())?;

        let mut export = Self::write_files(session, &file_name)?;
        if export.len() == 1 {
            Ok(export.remove(0))
        } else {
            Ok(config.output_dir.clone())
        }
    }
    fn write_files(
        session: &RecordingSession,
        file_name: &str,
    ) -> Result<Vec<std::path::PathBuf>, String> {
        let mut paths = Self::wav_paths(session, file_name)?;
        if session.config.auto_mix {
            paths.push(live::mix(session, file_name)?);
        }
        if matches!(session.config.format, OutputFormat::Wav) {
            return Ok(paths);
        }
        let encoder = Encoder::unpack().map_err(|e| {
            format!(
                "WAV retained in {}. Encoder setup failed: {e}",
                session.config.output_dir.display()
            )
        })?;
        let mut converted = Vec::new();
        for path in &paths {
            converted.push(encode(&encoder, path, &session.config).map_err(|e| {
                format!(
                    "WAV retained in {}. {e}",
                    session.config.output_dir.display()
                )
            })?);
        }
        for path in paths {
            std::fs::remove_file(path).map_err(|e| {
                format!("Encoded successfully. Could not remove temporary WAV: {e}")
            })?;
        }
        Ok(converted)
    }
    #[cfg(test)]
    fn write_wav(
        session: &RecordingSession,
        file_name: &str,
    ) -> Result<std::path::PathBuf, String> {
        let mut paths = Self::wav_paths(session, file_name)?;
        if paths.len() == 1 {
            Ok(paths.remove(0))
        } else {
            Ok(session.config.output_dir.clone())
        }
    }
    fn wav_paths(
        session: &RecordingSession,
        file_name: &str,
    ) -> Result<Vec<std::path::PathBuf>, String> {
        let config = &session.config;

        let mut paths = Vec::new();
        let mut joined = Vec::new();
        for (index, track) in session.tracks.iter().enumerate() {
            if config.single_file
                && !track.split_mono
                && matches!(config.format, OutputFormat::Wav | OutputFormat::Flac)
            {
                joined.push(track);
                continue;
            }
            let name: String = track
                .device_name
                .chars()
                .take(64)
                .map(|c| if c.is_alphanumeric() { c } else { '_' })
                .collect();

            let outputs: &[(&str, usize)] = if track.split_mono {
                &[("_L", 0), ("_R", 1)]
            } else {
                &[("", 0)]
            };
            for &(suffix, offset) in outputs {
                let path = config
                    .output_dir
                    .join(format!("{file_name}_{}_{name}{suffix}.wav", index + 1));
                let spec = hound::WavSpec {
                    channels: if track.split_mono { 1 } else { track.channels },
                    sample_rate: track.sample_rate,
                    bits_per_sample: config.bit_depth as u16,
                    sample_format: hound::SampleFormat::Int,
                };
                let mut writer = rf64::Output::new(&path,spec,track.frames_written.load(Ordering::Relaxed),&serde_json::to_vec(&[serde_json::json!({"name":format!("{}{suffix}",track.device_name),"channels":spec.channels,"frames":track.frames_written.load(Ordering::Relaxed)})]).map_err(|e|e.to_string())?)?;
                let stride = if track.split_mono { 2 } else { 1 };
                for value in track.reader()?.skip(offset).step_by(stride) {
                    let sample = value?;
                    writer
                        .write_sample(Self::float_to_int(sample, config.bit_depth))
                        .map_err(|e| e.to_string())?;
                }
                writer.finalize().map_err(|e| e.to_string())?;
                paths.push(path);
            }
        }
        if !joined.is_empty() {
            let path = config.output_dir.join(format!("{}.wav", file_name));
            let total_channels: u16 = joined.iter().map(|t| t.channels).sum();
            let spec = hound::WavSpec {
                channels: total_channels,
                sample_rate: config.sample_rate,
                bits_per_sample: config.bit_depth as u16,
                sample_format: hound::SampleFormat::Int,
            };

            let max_frames = joined
                .iter()
                .map(|t| t.frames_written.load(Ordering::Relaxed))
                .max()
                .unwrap_or(0) as usize;

            let mut writer = rf64::Output::new(
                &path,
                spec,
                max_frames as u64,
                &split::layout(&joined).map_err(|e| e.to_string())?,
            )?;
            let mut buffers = joined
                .iter()
                .map(|track| track.reader())
                .collect::<Result<Vec<_>, _>>()?;
            for _ in 0..max_frames {
                for (track, reader) in joined.iter().zip(buffers.iter_mut()) {
                    for _ in 0..track.channels {
                        let sample = reader.next().transpose()?.unwrap_or(0.);
                        writer
                            .write_sample(Self::float_to_int(sample, config.bit_depth))
                            .map_err(|e| e.to_string())?;
                    }
                }
            }

            writer.finalize().map_err(|e| e.to_string())?;
            if !rf64::large(spec, max_frames as u64) {
                split::append_layout(&path, &joined).map_err(|e| {
                    format!(
                        "Audio saved to {} but microphone names could not be embedded: {e}",
                        path.display()
                    )
                })?;
            }
            paths.push(path);
        }
        Ok(paths)
    }

    fn float_to_int(sample: f32, bit_depth: u32) -> i32 {
        let clamped = sample.clamp(-1.0, 1.0);
        match bit_depth {
            16 => (clamped * 32767.0) as i32,
            24 => (clamped * 8388607.0) as i32,
            32 => (clamped * 2147483647.0) as i32,
            _ => (clamped * 32767.0) as i32,
        }
    }

    pub fn update_device_filters(
        &self,
        name: &str,
        side: Option<usize>,
        filters: Filters,
    ) -> DeviceState {
        let (updated, devices) = {
            let mut cfg = self.config.write();
            if !cfg.devices.iter().any(|d| d.name == name) {
                cfg.devices.push(DeviceState {
                    name: name.into(),
                    enabled: false,
                    filters: Filters::default(),
                    mono_channels: None,
                    track_index: 0,
                });
            }
            let dev = cfg.devices.iter_mut().find(|d| d.name == name).unwrap();
            dev.set_filters(side, filters);
            (dev.clone(), cfg.devices.clone())
        };
        if let Some(session) = self.recording.read().as_ref() {
            let active: Vec<_> = devices
                .into_iter()
                .filter(|d| session.tracks.iter().any(|t| t.device_name == d.name))
                .collect();
            for track in &session.tracks {
                if let Some(dev) = active.iter().find(|d| d.name == track.device_name) {
                    configure_chain(
                        &mut track.dsp.write(),
                        dev,
                        &active,
                        48000,
                        track.split_mono,
                    );
                }
            }
        } else {
            let inputs = self.devices.read();
            if let Some(d) = inputs.iter().find(|d| d.name == name) {
                d.configure_preview(&updated, &inputs);
            }
        }
        updated
    }
    pub fn toggle_device(&self, device_name: &str, enabled: bool) {
        let mut cfg = self.config.write();
        if let Some(dev) = cfg.devices.iter_mut().find(|d| d.name == device_name) {
            dev.enabled = enabled;
        } else {
            cfg.devices.push(DeviceState {
                name: device_name.into(),
                enabled,
                filters: Filters::default(),
                mono_channels: None,
                track_index: 0,
            });
        }
    }

    pub fn save_config(&self) -> Result<(), String> {
        let store = crate::state::ConfigStore::new();
        let cfg = self.config.read().clone();
        store.save(&cfg).map_err(|e| e.to_string())
    }

    pub fn shutdown(&self) {
        let _ = self.stop_tx.send(());
        if self.recording.read().is_some() {
            if let Ok(session) = self.stop_recording() {
                log::info!("Auto-saved recording to {:?}", session);
            }
        }
    }
}

fn configure_chain(
    chain: &mut DspChain,
    device: &DeviceState,
    active: &[DeviceState],
    rate: u32,
    split: bool,
) {
    let solo = active.iter().any(|d| {
        if d.filters.split_mono {
            d.side(0).solo || d.side(1).solo
        } else {
            d.filters.solo
        }
    });
    let apply = |mut f: Filters| {
        f.mute |= solo && !f.solo;
        f
    };
    if split {
        chain.configure(apply(device.side(0)), Some(apply(device.side(1))), rate);
    } else {
        chain.configure(apply(device.filters.clone()), None, rate);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn split_device() -> DeviceState {
        DeviceState {
            name: "Mic".into(),
            track_index: 0,
            enabled: true,
            mono_channels: None,
            filters: Filters {
                split_mono: true,
                highpass_enabled: false,
                lowpass_enabled: false,
                eq_enabled: false,
                limiter_enabled: false,
                ..Filters::default()
            },
        }
    }
    #[test]
    fn previous_split_settings_seed_both_channels() {
        let mut previous = serde_json::to_value(split_device()).unwrap();
        previous.as_object_mut().unwrap().remove("mono_channels");
        previous["filters"]["gain_db"] = serde_json::json!(4.0);
        let mut dev: DeviceState = serde_json::from_value(previous).unwrap();
        assert_eq!(dev.side(0).gain_db, 4.);
        assert_eq!(dev.side(1).gain_db, 4.);
        let mut left = dev.side(0);
        left.gain_db = -6.;
        dev.set_filters(Some(0), left);
        assert_eq!(dev.side(1).gain_db, 4.);
        assert_eq!(dev.filters.gain_db, 4.);
    }
    #[test]
    fn split_gain_meters_and_solo_are_independent() {
        let mut dev = split_device();
        let mut left = dev.side(0);
        left.gain_db = 20. * 2f32.log10();
        dev.set_filters(Some(0), left);
        let mut chain = DspChain::new(48000);
        configure_chain(&mut chain, &dev, std::slice::from_ref(&dev), 48000, true);
        let mut data = vec![0.25, 0., -0.25, 0.125];
        chain.process_capture(&mut data);
        assert_eq!(data, [0.5, 0., -0.5, 0.125]);
        let meters = [Meter::new(), Meter::new()];
        for (i, m) in meters.iter().enumerate() {
            m.update(&data, i);
        }
        let (lp, lr) = meters[0].levels();
        let (rp, rr) = meters[1].levels();
        assert!((lp + 6.02).abs() < 0.01 && (lr - lp).abs() < 0.01);
        assert!((rp + 18.06).abs() < 0.01 && (rr + 21.07).abs() < 0.01);
        let mut right = dev.side(1);
        right.solo = true;
        dev.set_filters(Some(1), right);
        configure_chain(&mut chain, &dev, std::slice::from_ref(&dev), 48000, true);
        chain.process_capture(&mut data);
        assert_eq!(data, [0., 0., 0., 0.125]);
    }
    #[test]
    fn merge_preserves_stereo_and_both_mono_presets() {
        let mut dev = split_device();
        let mut stereo = dev.filters.clone();
        stereo.split_mono = false;
        let mut right = dev.side(1);
        right.highpass_enabled = true;
        right.highpass_hz = 240.;
        right.gain_db = -9.;
        dev.set_filters(Some(1), right.clone());
        let left = dev.side(0);
        dev.set_filters(None, stereo.clone());
        let mut restored: DeviceState =
            serde_json::from_str(&serde_json::to_string(&dev).unwrap()).unwrap();
        assert_eq!(restored.filters, stereo);
        stereo.split_mono = true;
        restored.set_filters(None, stereo);
        assert_eq!(restored.side(0), left);
        assert_eq!(restored.side(1), right);
    }
    #[test]
    fn denoise_on_one_side_keeps_the_other_in_sync() {
        let mut dev = split_device();
        let mut right = dev.side(1);
        right.denoise_enabled = true;
        dev.set_filters(Some(1), right);
        let mut chain = DspChain::new(48000);
        configure_chain(&mut chain, &dev, std::slice::from_ref(&dev), 48000, true);
        let mut output = Vec::new();
        for _ in 0..7 {
            let mut packet = vec![0.25; 256];
            chain.process_capture(&mut packet);
            output.extend(packet);
        }
        output.extend(chain.finish_capture());
        assert_eq!(output.len(), 7 * 256);
        assert!(output
            .chunks_exact(2)
            .all(|p| p[0] == 0.25 && p[1].is_finite()));
    }

    #[test]
    #[ignore = "requires FFmpeg"]
    fn recording_formats() {
        let dir = std::env::temp_dir().join(format!("tv-formats-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        for (i, format) in [
            OutputFormat::Wav,
            OutputFormat::Flac,
            OutputFormat::Mp3,
            OutputFormat::Opus,
            OutputFormat::Aac,
        ]
        .into_iter()
        .enumerate()
        {
            for channels in [1, 2] {
                let rate = if channels == 1 && !matches!(format, OutputFormat::Opus) {
                    44100
                } else {
                    48000
                };
                let samples: Vec<f32> = (0..rate * channels as u32)
                    .map(|j| (j as f32 * 0.05).sin() * 0.3)
                    .collect();
                let session = RecordingSession {
                    config: SessionConfig {
                        output_dir: dir.clone(),
                        sample_rate: rate,
                        bit_depth: if channels == 1 { 16 } else { 24 },
                        format: format.clone(),
                        ..Default::default()
                    },
                    stop_flag: Arc::new(AtomicBool::new(true)),
                    tracks: vec![TrackHandle {
                        split_mono: false,
                        device_name: "Mic".into(),
                        channels,
                        sample_rate: rate,
                        buffer: Arc::new(RwLock::new(samples)),
                        frames_written: Arc::new(AtomicU64::new(rate as u64)),
                        live: None,
                        dsp: Arc::new(RwLock::new(DspChain::new(rate))),
                    }],
                };
                let files =
                    AudioEngine::write_files(&session, &format!("take-{i}-{channels}")).unwrap();
                let check = Encoder::unpack().unwrap();
                let probe = std::process::Command::new(check.path())
                    .args(["-hide_banner", "-i"])
                    .arg(&files[0])
                    .args(["-f", "null", "-"])
                    .output()
                    .unwrap();
                let log = String::from_utf8_lossy(&probe.stderr);
                let line = log.lines().find(|l| l.contains("Audio:")).unwrap();
                println!("{line}");
                assert!(
                    probe.status.success()
                        && line.contains(&format!("{rate} Hz"))
                        && line.contains(if channels == 1 { "mono" } else { "stereo" })
                );
                assert!(line.contains(["pcm_s", "flac", "mp3", "opus", "aac"][i]));
                if i > 0 {
                    assert!(!files[0].with_extension("wav").exists());
                }
                std::fs::remove_file(&files[0]).unwrap();
            }
        }
        std::fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn split_stereo_and_switch_back_in_both_export_modes() {
        let dir = std::env::temp_dir().join(format!("tv-split-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let mut session = RecordingSession {
            config: SessionConfig {
                output_dir: dir.clone(),
                bit_depth: 16,
                ..SessionConfig::default()
            },

            stop_flag: Arc::new(AtomicBool::new(true)),
            tracks: vec![TrackHandle {
                split_mono: true,
                device_name: "Mic".into(),
                channels: 2,
                sample_rate: 48000,
                buffer: Arc::new(RwLock::new(vec![1., -1., 0.5, -0.25])),
                frames_written: Arc::new(AtomicU64::new(2)),
                live: None,
                dsp: Arc::new(RwLock::new(DspChain::new(48000))),
            }],
        };
        let check = |path: std::path::PathBuf, channels, expected: &[i16]| {
            let r = hound::WavReader::open(&path).unwrap();
            assert_eq!(r.spec().channels, channels);
            assert_eq!(r.spec().sample_rate, 48000);
            assert_eq!(
                r.into_samples::<i16>()
                    .map(Result::unwrap)
                    .collect::<Vec<_>>(),
                expected
            );
            std::fs::remove_file(path).unwrap();
        };
        for single in [true, false] {
            session.config.single_file = single;
            session.tracks[0].split_mono = true;
            assert_eq!(AudioEngine::write_wav(&session, "take").unwrap(), dir);
            check(dir.join("take_1_Mic_L.wav"), 1, &[32767, 16383]);
            check(dir.join("take_1_Mic_R.wav"), 1, &[-32767, -8191]);
            session.tracks[0].split_mono = false;
            check(
                AudioEngine::write_wav(&session, "take").unwrap(),
                2,
                &[32767, -32767, 16383, -8191],
            );
        }
        std::fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn wav_preserves_track_order_and_pads_short_inputs() {
        let track = |samples: Vec<f32>| TrackHandle {
            split_mono: false,
            device_name: String::new(),
            channels: 1,
            sample_rate: 48000,
            frames_written: Arc::new(AtomicU64::new(samples.len() as u64)),
            buffer: Arc::new(RwLock::new(samples)),
            live: None,
            dsp: Arc::new(RwLock::new(DspChain::new(48000))),
        };
        let session = RecordingSession {
            config: SessionConfig {
                output_dir: std::env::temp_dir(),
                bit_depth: 16,
                ..SessionConfig::default()
            },

            stop_flag: Arc::new(AtomicBool::new(true)),
            tracks: vec![track(vec![1., 0.5]), track(vec![-1.])],
        };
        let path =
            AudioEngine::write_wav(&session, &format!("tv-test-{}", std::process::id())).unwrap();
        let reader = hound::WavReader::open(&path).unwrap();
        assert_eq!(reader.spec().channels, 2);
        let values: Vec<_> = reader.into_samples::<i16>().map(Result::unwrap).collect();
        std::fs::remove_file(path).unwrap();
        assert_eq!(values, [32767, -32767, 16383, 0]);
    }
}

fn create_wav(
    path: &std::path::Path,
    spec: hound::WavSpec,
) -> Result<hound::WavWriter<std::io::BufWriter<std::fs::File>>, String> {
    let file = std::fs::File::create_new(path).map_err(|e| format!("{}: {e}", path.display()))?;
    hound::WavWriter::new(std::io::BufWriter::new(file), spec).map_err(|e| e.to_string())
}

#[cfg(test)]
mod ffmpeg_tests;

#[cfg(test)]
impl DeviceInfo {
    pub fn test_input(state: DeviceState) -> Self {
        Self {
            endpoint: None,
            history: Default::default(),
            clip: Default::default(),
            name: state.name.clone(),
            is_default: true,
            channels: 2,
            sample_rate: 48000,
            state: Some(state),
            peak_db: Arc::new(AtomicU32::new(0)),
            rms_db: Arc::new(AtomicU32::new(0)),
            detector: Default::default(),
            lanes: Arc::new([Meter::new(), Meter::new()]),
            preview: Default::default(),
            is_capturing: Default::default(),
        }
    }
}

// Keep the private directory alive until every output for this take is encoded.
struct Encoder(tempfile::TempDir);

impl Encoder {
    fn unpack() -> Result<Self, String> {
        let dir = tempfile::Builder::new()
            .prefix("TurtleVoice-")
            .tempdir()
            .map_err(|e| e.to_string())?;
        std::fs::write(
            dir.path().join("ffmpeg.exe"),
            include_bytes!(env!("TV_EMBEDDED_ENCODER")),
        )
        .map_err(|e| e.to_string())?;
        Ok(Self(dir))
    }
    fn path(&self) -> std::path::PathBuf {
        self.0.path().join("ffmpeg.exe")
    }
}

fn encode(
    encoder: &Encoder,
    input: &std::path::Path,
    cfg: &SessionConfig,
) -> Result<std::path::PathBuf, String> {
    use std::os::windows::process::CommandExt;
    let (ext, codec) = match cfg.format {
        OutputFormat::Flac => ("flac", "flac"),
        OutputFormat::Mp3 => ("mp3", "libmp3lame"),
        OutputFormat::Aac => ("m4a", "aac"),
        OutputFormat::Opus => ("opus", "libopus"),
        OutputFormat::Wav => return Ok(input.to_owned()),
    };
    let path = input.with_extension(ext);
    let mut cmd = std::process::Command::new(encoder.path());
    cmd.creation_flags(0x08000000)
        .args(["-nostdin", "-v", "error", "-n", "-i"])
        .arg(input)
        .args(["-map", "0:a:0", "-c:a", codec]);
    if ext == "flac" {
        cmd.args(["-compression_level", "8"]);
    } else {
        cmd.args(["-b:a", &format!("{}k", cfg.bitrate)]);
    }
    let result = cmd.arg(&path).output().map_err(|e| e.to_string())?;
    if !result.status.success() {
        return Err(String::from_utf8_lossy(&result.stderr)
            .chars()
            .take(240)
            .collect());
    }
    let check = std::process::Command::new(encoder.path())
        .creation_flags(0x08000000)
        .args(["-nostdin", "-v", "error", "-xerror", "-i"])
        .arg(&path)
        .args(["-map", "0:a:0", "-f", "null", "-"])
        .output()
        .map_err(|e| e.to_string())?;
    if !check.status.success() {
        return Err(format!(
            "Encoded audio failed decode check: {}",
            String::from_utf8_lossy(&check.stderr)
        ));
    }
    Ok(path)
}

#[cfg(test)]
#[test]
#[ignore = "Windows hardware integration using synthetic samples only"]
fn hardware_transport() {
    let dir = tempfile::tempdir().unwrap();
    let engine = AudioEngine::new(AppConfig::default());
    engine.enumerate_devices_public();
    let devices = engine.devices.read().clone();
    println!(
        "{} capture endpoints, {} outputs",
        devices.len(),
        engine.outputs().len()
    );
    assert!(!devices.is_empty());
    let mut count = 0;
    for d in devices.iter().take(2) {
        let mut f = Filters::default();
        f.stack = Some(vec![
            crate::rack::Stage::new(3, crate::rack::Kind::Echo),
            crate::rack::Stage::new(1, crate::rack::Kind::Room),
            crate::rack::Stage::new(2, crate::rack::Kind::Suppress),
        ]);
        engine.update_device_filters(&d.name, None, f);
        engine.toggle_device(&d.name, true);
        count += 1;
    }
    {
        let mut cfg = engine.config.write();
        cfg.session.output_dir = dir.path().to_owned();
        cfg.session.auto_mix = true;
        cfg.session.monitor_out = engine.outputs().first().map(|x| x.0.clone());
        cfg.session.send_out = engine.outputs().get(1).map(|x| x.0.clone());
        cfg.session.exclude = Some(devices[0].name.clone());
        cfg.session.keep_dry = true;
        cfg.session.sample_rate = 44100;
    }
    engine.start_recording().unwrap();
    thread::sleep(Duration::from_millis(800));
    let clock = engine.clock().unwrap();
    clock.toggle();
    clock.mark().unwrap();
    thread::sleep(Duration::from_millis(250));
    clock.toggle();
    thread::sleep(Duration::from_millis(900));
    let result = engine.stop_recording();
    engine.shutdown();
    println!(
        "device discontinuities {}, gaps {} / {}",
        clock.xruns.load(Ordering::Relaxed),
        clock.drops.load(Ordering::Relaxed),
        clock.status.lock()
    );
    result.unwrap();
    for i in 1..=count {
        let f = clock.dir.join(format!("mic-{i}-dry.wav"));
        let r = hound::WavReader::open(f).unwrap();
        println!("dry frames {}", r.duration());
        assert!((60000..115000).contains(&r.duration()));
    }
    let files: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    assert_eq!(files.len(), 2);
    for path in files {
        let plan = split::Plan::open(path).unwrap();
        plan.export().unwrap();
    }
}

impl AudioEngine {
    pub fn recover(&self, folder: &std::path::Path) -> Result<std::path::PathBuf, String> {
        let bytes = std::fs::read(folder.join("inputs.json"))
            .map_err(|_| "Select a Session folder containing inputs.json")?;
        if bytes.len() > 16 * 1024 * 1024 {
            return Err("Input manifest too large".into());
        }
        let inputs: Vec<DeviceState> = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        if inputs.is_empty() || inputs.len() > 128 {
            return Err("Invalid input manifest".into());
        }
        let mut config = self.config.read().session.clone();
        config.file_name_pattern = "recovered_{timestamp}".into();
        config.format = OutputFormat::Wav;
        let mut tracks = Vec::new();
        let clock = Arc::new(live::Clock::new(folder.into()));
        for (index, input) in inputs.iter().enumerate() {
            let path = folder.join(format!("mic-{}-processed.wav", index + 1));
            if !path.is_file() {
                continue;
            }
            let mut count = 0;
            let mut spec = None;
            for part in 0..10000 {
                let file = live::part_path(&path, part);
                if !file.is_file() {
                    break;
                }
                let reader = hound::WavReader::open(file).map_err(|e| e.to_string())?;
                let s = reader.spec();
                if s.sample_format != hound::SampleFormat::Float
                    || s.bits_per_sample != 32
                    || !matches!(s.channels, 1 | 2)
                    || !matches!(s.sample_rate, 44100 | 48000)
                    || spec.is_some_and(|old| old != s)
                {
                    return Err("Invalid session audio".into());
                }
                spec = Some(s);
                count += reader.duration() as u64;
            }
            if count == 0 {
                continue;
            }
            let s = spec.unwrap();
            if !tracks.is_empty() && s.sample_rate != config.sample_rate {
                return Err("Inconsistent rates".into());
            }
            config.sample_rate = s.sample_rate;
            tracks.push(TrackHandle {
                device_name: input.name.clone(),
                split_mono: input.filters.split_mono && s.channels == 2,
                channels: s.channels,
                sample_rate: s.sample_rate,
                frames_written: Arc::new(AtomicU64::new(count)),
                buffer: Default::default(),
                dsp: Arc::new(RwLock::new(DspChain::new(48000))),
                live: Some(live::Live {
                    path,
                    clock: clock.clone(),
                    worker: None,
                }),
            });
        }
        if tracks.is_empty() {
            return Err("No checkpointed processed tracks found. Successful exports remove temporary tracks.".into());
        }
        self.write_output(&RecordingSession {
            config,
            tracks,
            stop_flag: Arc::new(AtomicBool::new(true)),
        })
    }
}

#[test]
fn recover_checkpoint_to_different_location() {
    let source = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    let mic = DeviceState {
        name: "Guest".into(),
        enabled: true,
        filters: Filters::default(),
        mono_channels: None,
        track_index: 0,
    };
    std::fs::write(
        source.path().join("inputs.json"),
        serde_json::to_vec(&[mic]).unwrap(),
    )
    .unwrap();
    let spec = hound::WavSpec {
        sample_format: hound::SampleFormat::Float,
        channels: 1,
        sample_rate: 44100,
        bits_per_sample: 32,
    };
    for part in 0..2 {
        let mut w = create_wav(
            &live::part_path(&source.path().join("mic-1-processed.wav"), part),
            spec,
        )
        .unwrap();
        w.write_sample(0.25f32).unwrap();
        w.finalize().unwrap();
    }
    let mut config = AppConfig::default();
    config.session.output_dir = dest.path().to_owned();
    let engine = AudioEngine::new(config);
    engine.shutdown();
    let result = engine.recover(source.path()).unwrap();
    assert_eq!(result.parent(), Some(dest.path()));
    let reader = hound::WavReader::open(&result).unwrap();
    assert_eq!(reader.duration(), 2);
    assert_eq!(reader.spec().sample_rate, 44100);
    let plan = split::Plan::open(result).unwrap();
    assert_eq!(plan.mics[0].name, "Guest");
}

#[test]
#[ignore = "Windows endpoint restart with synthetic input"]
fn reconnect_with_pre_roll() {
    let dir = tempfile::tempdir().unwrap();
    let engine = AudioEngine::new(AppConfig::default());
    engine.enumerate_devices_public();
    let meter = engine.devices.read()[0].clone();
    engine.toggle_device(&meter.name, true);
    {
        let mut cfg = engine.config.write();
        cfg.session.pre_roll = true;
        cfg.session.output_dir = dir.path().into();
    }
    meter.history.lock().extend(vec![0.125; 192000]);
    engine.start_recording().unwrap();
    let clock = engine.clock().unwrap();
    assert_eq!(clock.offset, Duration::from_secs(2));
    thread::sleep(Duration::from_millis(500));
    clock.simulate_unplug.store(true, Ordering::Release);
    thread::sleep(Duration::from_millis(1400));
    let result = engine.stop_recording();
    engine.shutdown();
    println!("restart result {result:?}");
    assert!(clock.status.lock().contains("reconnected"));
    assert!(result.unwrap_err().contains("capture warnings"));
    let path = engine.recover(&clock.dir).unwrap();
    let r = hound::WavReader::open(path).unwrap();
    assert!(r.duration() > 48000 * 3);
}
