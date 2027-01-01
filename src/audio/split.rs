//! TurtleVoice stores the microphone order in a private, padded RIFF chunk.
//! Standard WAV players skip the chunk and read ordinary interleaved PCM.
#[cfg(test)]
use super::create_wav;
use super::TrackHandle;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};

const ID: &[u8; 4] = b"TV01";
const MAX_BYTES: usize = 1024 * 1024;

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Mic {
    pub name: String,
    pub channels: u16,
    frames: u64,
}

pub(super) fn append_layout(path: &Path, tracks: &[&TrackHandle]) -> io::Result<()> {
    let bytes = layout(tracks)?;
    append(path, bytes)
}
pub(super) fn layout(tracks: &[&TrackHandle]) -> io::Result<Vec<u8>> {
    let layout: Vec<_> = tracks
        .iter()
        .map(|t| Mic {
            name: t.device_name.clone(),
            channels: t.channels,
            frames: t.frames_written.load(Ordering::Relaxed),
        })
        .collect();
    let bytes = serde_json::to_vec(&layout)?;
    if bytes.len() > MAX_BYTES {
        return Err(io::Error::other("Microphone list too large"));
    }
    Ok(bytes)
}
fn append(path: &Path, bytes: Vec<u8>) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).open(path)?;
    let end = file.seek(SeekFrom::End(0))?;
    let size = u32::try_from(end + (end % 2) + bytes.len() as u64 + (bytes.len() % 2) as u64)
        .map_err(|_| io::Error::other("WAV exceeds RIFF size limit"))?;
    if end % 2 == 1 {
        file.write_all(&[0])?;
    }
    file.write_all(ID)?;
    file.write_all(&(bytes.len() as u32).to_le_bytes())?;
    file.write_all(&bytes)?;
    if bytes.len() % 2 == 1 {
        file.write_all(&[0])?;
    }
    file.seek(SeekFrom::Start(4))?;
    file.write_all(&size.to_le_bytes())
}

fn read_layout(file: &mut File) -> io::Result<Option<Vec<Mic>>> {
    let len = file.metadata()?.len();
    let mut header = [0; 12];
    file.read_exact(&mut header)?;
    if &header[..4] != b"RIFF" || &header[8..] != b"WAVE" {
        return Err(io::Error::other("Choose a RIFF WAV recording."));
    }
    let mut pos = 12;
    while pos + 8 <= len {
        file.seek(SeekFrom::Start(pos))?;
        let mut chunk = [0; 8];
        file.read_exact(&mut chunk)?;
        let size = u32::from_le_bytes(chunk[4..].try_into().unwrap()) as u64;
        if pos + 8 + size > len {
            return Err(io::Error::other("Truncated WAV chunk"));
        }
        if &chunk[..4] == ID {
            if size > MAX_BYTES as u64 {
                return Err(io::Error::other("Invalid microphone list size"));
            }
            let mut body = vec![0; size as usize];
            file.read_exact(&mut body)?;
            return Ok(Some(serde_json::from_slice(&body)?));
        }
        pos += 8 + size + size % 2;
    }
    Ok(None)
}

#[derive(Clone)]
pub struct Plan {
    pub path: PathBuf,
    pub mics: Vec<Mic>,
    pub embedded: bool,
    pub spec: hound::WavSpec,
    frames: u64,
}
impl Plan {
    pub fn open(path: PathBuf) -> Result<Self, String> {
        if let Some(r) = super::rf64::Reader::open(&path).map_err(|e| e.to_string())? {
            let plan = Self {
                path,
                mics: serde_json::from_slice(&r.layout).map_err(|e| e.to_string())?,
                embedded: true,
                spec: r.spec,
                frames: r.frames,
            };
            plan.validate()?;
            return Ok(plan);
        }
        let mut file = File::open(&path).map_err(|e| e.to_string())?;
        let layout = read_layout(&mut file).map_err(|e| e.to_string())?;
        file.rewind().map_err(|e| e.to_string())?;
        let reader = hound::WavReader::new(io::BufReader::new(file)).map_err(|e| e.to_string())?;
        let spec = reader.spec();
        if spec.sample_format != hound::SampleFormat::Int
            || !matches!(spec.bits_per_sample, 16 | 24 | 32)
            || spec.channels == 0
            || spec.channels > 256
            || spec.sample_rate == 0
            || spec.sample_rate > 768000
        {
            return Err("Choose a 16, 24 or 32-bit PCM WAV with up to 256 channels.".into());
        }
        let frames = reader.duration() as u64;
        let embedded = layout.is_some();
        let mics = layout.unwrap_or_else(|| {
            (0..spec.channels)
                .map(|_| Mic {
                    name: String::new(),
                    channels: 1,
                    frames,
                })
                .collect()
        });
        let plan = Self {
            path,
            mics,
            embedded,
            spec,
            frames,
        };
        plan.validate()?;
        Ok(plan)
    }

    fn validate(&self) -> Result<(), String> {
        if self
            .mics
            .iter()
            .any(|m| !matches!(m.channels, 1 | 2) || m.frames > self.frames)
            || self.mics.iter().map(|m| m.channels as usize).sum::<usize>()
                != self.spec.channels as usize
        {
            return Err("The microphone layout does not match the WAV channels.".into());
        }
        Ok(())
    }

    pub fn toggle_pair(&mut self, index: usize) {
        if self.embedded {
            return;
        }
        if self.mics[index].channels == 2 {
            self.mics[index].channels = 1;
            self.mics.insert(
                index + 1,
                Mic {
                    name: String::new(),
                    channels: 1,
                    frames: self.frames,
                },
            );
        } else if self.mics.get(index + 1).is_some_and(|m| m.channels == 1) {
            self.mics.remove(index + 1);
            self.mics[index].channels = 2;
        }
    }

    pub fn output_name(&self, index: usize) -> String {
        let mic = &self.mics[index];
        let label: String = mic
            .name
            .chars()
            .take(80)
            .map(|c| {
                if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                    '_'
                } else {
                    c
                }
            })
            .collect();
        let label = label.trim_matches([' ', '.']);
        format!(
            "{:02} - {}.wav",
            index + 1,
            if label.is_empty() { "Input" } else { label }
        )
    }

    pub fn export(&self) -> Result<PathBuf, String> {
        self.validate()?;
        let mut samples: Box<dyn Iterator<Item = Result<i32, String>>> = if let Some(mut r) =
            super::rf64::Reader::open(&self.path).map_err(|e| e.to_string())?
        {
            if r.spec != self.spec || r.frames != self.frames {
                return Err("RF64 changed".into());
            }
            Box::new(std::iter::repeat_with(move || {
                r.sample().map_err(|e| e.to_string())
            }))
        } else {
            let r = hound::WavReader::open(&self.path).map_err(|e| e.to_string())?;
            if r.spec() != self.spec || r.duration() as u64 != self.frames {
                return Err("WAV changed".into());
            }
            Box::new(
                r.into_samples::<i32>()
                    .map(|x| x.map_err(|e| e.to_string())),
            )
        };
        let stem: String = self
            .path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .chars()
            .take(72)
            .collect();
        let folder = (1..=999)
            .find_map(|i| {
                let suffix = if i == 1 {
                    String::new()
                } else {
                    format!(" ({i})")
                };
                let dir = self
                    .path
                    .with_file_name(format!("{stem} - microphones{suffix}"));
                match fs::create_dir(&dir) {
                    Ok(()) => Some(Ok(dir)),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => None,
                    Err(e) => Some(Err(e.to_string())),
                }
            })
            .ok_or("Too many existing export folders")??;
        let mut writers = Vec::new();
        for (i, m) in self.mics.iter().enumerate() {
            let spec = hound::WavSpec {
                channels: m.channels,
                ..self.spec
            };
            writers.push(super::rf64::Output::new(
                &folder.join(self.output_name(i)),
                spec,
                m.frames,
                &serde_json::to_vec(&[m]).map_err(|e| e.to_string())?,
            )?);
        }

        for frame in 0..self.frames {
            for (mic, writer) in self.mics.iter().zip(&mut writers) {
                for _ in 0..mic.channels {
                    let sample = samples
                        .next()
                        .ok_or("Incomplete audio frame")?
                        .map_err(|e| e.to_string())?;
                    // Multitrack export pads shorter devices with trailing silence.
                    if frame < mic.frames {
                        writer.write_sample(sample).map_err(|e| e.to_string())?;
                    }
                }
            }
        }
        for writer in writers {
            writer.finalize().map_err(|e| e.to_string())?;
        }
        Ok(folder)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        audio::{AudioEngine, RecordingSession},
        config::SessionConfig,
        dsp::DspChain,
    };
    use parking_lot::RwLock;
    use std::sync::{
        atomic::{AtomicBool, AtomicU64},
        Arc,
    };

    fn track(name: &str, channels: u16, buf: Vec<f32>) -> TrackHandle {
        TrackHandle {
            device_name: name.into(),
            channels,
            sample_rate: 48000,
            split_mono: false,
            live: None,
            frames_written: Arc::new(AtomicU64::new((buf.len() / channels as usize) as u64)),
            buffer: Arc::new(RwLock::new(buf)),
            dsp: Arc::new(RwLock::new(DspChain::new(48000))),
        }
    }
    #[test]
    fn split_named_mono_and_stereo_preserves_samples_and_lengths() {
        let root = std::env::temp_dir().join(format!("tv-named-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        for bits in [16, 24, 32] {
            let session = RecordingSession {
                config: SessionConfig {
                    output_dir: root.clone(),
                    bit_depth: bits,
                    ..SessionConfig::default()
                },

                stop_flag: Arc::new(AtomicBool::new(true)),
                tracks: vec![
                    track("Desk Mic", 1, vec![0.5, -0.25]),
                    track("Headset (USB)", 2, vec![1., -1., 0., 0.125, -0.5, 0.75]),
                ],
            };
            let path = AudioEngine::write_wav(&session, &format!("demo-{bits}")).unwrap();
            let original = fs::read(&path).unwrap();
            assert_eq!(
                u32::from_le_bytes(original[4..8].try_into().unwrap()) as usize + 8,
                original.len()
            );
            let plan = Plan::open(path.clone()).unwrap();
            assert!(plan.embedded);
            assert_eq!(plan.output_name(0), "01 - Desk Mic.wav");
            assert_eq!(plan.output_name(1), "02 - Headset (USB).wav");
            let dir = plan.export().unwrap();
            assert_ne!(dir, plan.export().unwrap());
            for (i, t) in session.tracks.iter().enumerate() {
                let reader = hound::WavReader::open(dir.join(plan.output_name(i))).unwrap();
                assert_eq!(reader.spec().channels, t.channels);
                assert_eq!(reader.spec().sample_rate, t.sample_rate);
                assert_eq!(reader.spec().bits_per_sample, bits as u16);
                assert_eq!(
                    reader
                        .into_samples::<i32>()
                        .map(Result::unwrap)
                        .collect::<Vec<_>>(),
                    t.buffer
                        .read()
                        .iter()
                        .map(|&v| AudioEngine::float_to_int(v, bits))
                        .collect::<Vec<_>>()
                );
            }
            assert_eq!(fs::read(path).unwrap(), original);
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn legacy_wav_allows_manual_pairing_and_safe_duplicate_names() {
        let root = std::env::temp_dir().join(format!("tv-old-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let path = root.join("old.wav");
        let mut writer = create_wav(
            &path,
            hound::WavSpec {
                sample_rate: 44100,
                channels: 3,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        for v in [1, 2, 3, 4, 5, 6] {
            writer.write_sample(v as i16).unwrap();
        }
        writer.finalize().unwrap();
        let mut plan = Plan::open(path).unwrap();
        assert!(!plan.embedded);
        plan.toggle_pair(1);
        plan.toggle_pair(1);
        plan.toggle_pair(0);
        for m in &mut plan.mics {
            m.name = "../../Mic:01".into();
        }
        let dir = plan.export().unwrap();
        for (i, expected) in [vec![1, 2, 4, 5], vec![3, 6]].iter().enumerate() {
            let output = dir.join(plan.output_name(i));
            assert_eq!(output.parent(), Some(dir.as_path()));
            let reader = hound::WavReader::open(output).unwrap();
            assert_eq!(
                &reader
                    .into_samples::<i16>()
                    .map(Result::unwrap)
                    .collect::<Vec<_>>(),
                expected
            );
        }
        fs::remove_dir_all(root).unwrap();
    }
}
