use super::*;
use std::{
    fs,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
};
type Result<T> = std::result::Result<T, String>;
#[derive(Default, Clone)]
pub struct Project {
    pub files: Vec<PathBuf>,
    pub wave: Vec<f32>,
    pub seconds: f64,
    pub cursor: f64,
    pub end: Option<f64>,
    pub speed: usize,
    pub normalize: bool,
    pub ai: bool,
    pub speech: bool,
    pub stereo: bool,
    pub trim: bool,
    pub target: i32,
    pub cancel: Arc<AtomicBool>,
    pub progress: Arc<RwLock<String>>,
}
#[derive(Clone, Copy, PartialEq)]
pub enum Action {
    Raw,
    Clean,
    Removed,
    Export,
}
fn run(cmd: &mut Command) -> Result<String> {
    let out = cmd
        .creation_flags(0x08000000)
        .output()
        .map_err(|e| e.to_string())?;
    let log = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        return Err(format!(
            "Audio tool failed ({}). {}",
            out.status,
            log.lines().rev().take(3).collect::<Vec<_>>().join(" ")
        ));
    }
    Ok(log.into_owned())
}
fn ff(enc: &Encoder, path: &Path) -> Command {
    let mut c = Command::new(enc.path());
    c.args([
        "-nostdin",
        "-hide_banner",
        "-nostats",
        "-v",
        "error",
        "-xerror",
        "-n",
        "-protocol_whitelist",
        "file,pipe",
        "-i",
    ])
    .arg(path)
    .args(["-map", "0:a:0", "-vn"]);
    c
}
pub fn inspect(files: Vec<PathBuf>) -> Result<Project> {
    let enc = Encoder::unpack()?;

    // Peak per 50 ms, never retain the full decoded recording in memory.
    run(ff(&enc,&files[0]).args(["-af","aformat=channel_layouts=mono,aresample=16000,asetnsamples=n=800:p=1,astats=metadata=1:reset=1,ametadata=print:key=lavfi.astats.Overall.Peak_level:file=peaks.txt","-f","null","-"]).current_dir(enc.0.path()))?;
    let text = fs::read_to_string(enc.0.path().join("peaks.txt")).map_err(|e| e.to_string())?;
    let peaks: Vec<_> = text
        .lines()
        .filter_map(|l| {
            l.strip_prefix("lavfi.astats.Overall.Peak_level=")?
                .parse::<f32>()
                .ok()
        })
        .map(|db| 10f32.powf(db / 40.).clamp(0., 1.))
        .collect();
    if peaks.is_empty() {
        return Err("No audio frames found".into());
    }
    let wave = peaks
        .chunks(peaks.len().div_ceil(120))
        .map(|p| p.iter().copied().fold(0., f32::max))
        .collect();
    Ok(Project {
        files,
        wave,
        seconds: peaks.len() as f64 / 20.,
        target: -16,
        normalize: true,
        ..Default::default()
    })
}
fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    fs::write(path, bytes).map_err(|e| e.to_string())
}
fn runtimes(root: &Path) -> Result<()> {
    macro_rules! extract {
        ($name:literal) => {
            write(
                &root.join($name),
                include_bytes!(concat!("../../target/models/", $name)),
            )?
        };
    }
    extract!("vcruntime140.dll");
    extract!("vcruntime140_1.dll");
    extract!("msvcp140.dll");
    extract!("vcomp140.dll");
    Ok(())
}
fn transcribe(enc: &Encoder, src: &Path, dir: &Path, stereo: bool) -> Result<()> {
    let root = enc.0.path();
    runtimes(root)?;
    macro_rules! unpack{($($name:literal),*)=>{$(write(&root.join($name),include_bytes!(concat!("../../target/models/whisper/Release/",$name)))?;)*}}
    unpack!(
        "whisper-cli.exe",
        "whisper.dll",
        "ggml.dll",
        "ggml-base.dll",
        "ggml-cpu-x64.dll",
        "ggml-cpu-haswell.dll"
    );
    write(
        &root.join("model.bin"),
        include_bytes!("../../target/models/ggml-tiny-q5_1.bin"),
    )?;
    let wav = root.join("speech.wav");
    run(ff(enc, src)
        .args([
            "-ar",
            "16000",
            "-ac",
            if stereo { "2" } else { "1" },
            "-c:a",
            "pcm_s16le",
        ])
        .arg(&wav))?;
    let mut cmd = Command::new(root.join("whisper-cli.exe"));
    cmd.current_dir(root).args([
        "-m",
        "model.bin",
        "-l",
        "auto",
        "-osrt",
        "-otxt",
        "-of",
        "transcript",
        "-f",
        "speech.wav",
    ]);
    if stereo {
        cmd.arg("-di");
    }
    run(&mut cmd)?;
    for ext in ["txt", "srt"] {
        let n = format!("transcript.{ext}");
        fs::copy(root.join(&n), dir.join(n)).map_err(|e| e.to_string())?;
    }
    Ok(())
}
fn enhance(enc: &Encoder, src: &Path) -> Result<PathBuf> {
    let root = enc.0.path();
    runtimes(root)?;
    let tool = root.join("deep-filter.exe");
    write(
        &tool,
        include_bytes!("../../target/models/deep-filter-0.5.6-x86_64-pc-windows-msvc.exe"),
    )?;
    let mut reader = hound::WavReader::open(src).map_err(|e| e.to_string())?;
    let spec = reader.spec();
    let ch = spec.channels as usize;
    let result = root.join("clean.wav");
    let mut writer = create_wav(&result, spec)?;
    let mut samples = reader.samples::<i16>();
    let mut history = Vec::new();
    // Bound inference memory and warm each chunk with the previous second.
    loop {
        let block = samples
            .by_ref()
            .take(ch * 48000 * 30)
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        if block.is_empty() {
            break;
        }
        let input = root.join("block.wav");
        let output = root.join("out/block.wav");
        let mut w = hound::WavWriter::create(&input, spec).map_err(|e| e.to_string())?;
        for &x in history.iter().chain(&block) {
            w.write_sample(x / 2).map_err(|e| e.to_string())?
        }
        for _ in 0..ch * 4800 {
            w.write_sample(0i16).map_err(|e| e.to_string())?
        }
        w.finalize().map_err(|e| e.to_string())?;
        run(Command::new(&tool).current_dir(root).args([
            "-D",
            "-a",
            "24",
            "-o",
            "out",
            "block.wav",
        ]))?;
        let r = hound::WavReader::open(&output).map_err(|e| e.to_string())?;
        let cleaned = r
            .into_samples::<i16>()
            .skip(history.len())
            .take(block.len())
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        if cleaned.len() != block.len() {
            return Err("DeepFilterNet truncated the take".into());
        }
        for x in cleaned {
            writer
                .write_sample(x.saturating_mul(2))
                .map_err(|e| e.to_string())?
        }
        history = block[block.len().saturating_sub(ch * 48000)..].to_vec();
        fs::remove_file(output).map_err(|e| e.to_string())?;
    }
    writer.finalize().map_err(|e| e.to_string())?;
    Ok(result)
}

#[link(name = "winmm")]
extern "system" {
    fn PlaySoundW(name: *const u16, module: usize, flags: u32) -> i32;
}
pub fn stop() {
    unsafe {
        PlaySoundW(std::ptr::null(), 0, 0);
    }
}
pub struct Playback(tempfile::TempDir);
impl Playback {
    pub fn play(&self) -> Result<()> {
        use std::os::windows::ffi::OsStrExt;
        let path: Vec<_> = self
            .0
            .path()
            .join("listen.wav")
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect();
        if unsafe { PlaySoundW(path.as_ptr(), 0, 0x20003) } == 0 {
            return Err("Playback unavailable".into());
        }
        Ok(())
    }
}
impl Project {
    pub fn run(&self, action: Action, cfg: &SessionConfig) -> Result<Option<Playback>> {
        let preview = matches!(action, Action::Raw | Action::Clean | Action::Removed);
        let batch = self.files.len() > 1;
        for (index, path) in self.files.iter().enumerate() {
            if self.cancel.load(Ordering::Acquire) {
                return Err("Batch cancelled".into());
            }
            *self.progress.write() = format!(
                "File {} of {}   {}",
                index + 1,
                self.files.len(),
                path.file_name().unwrap_or_default().to_string_lossy()
            );
            let enc = Encoder::unpack()?;
            let root = enc.0.path();
            let mut cmd = ff(&enc, path);
            let original = root.join("original.wav");
            if preview {
                cmd.args(["-ss", &self.cursor.to_string(), "-t", "20"]);
            } else if self.trim && !batch {
                let end = self.end.unwrap_or(self.seconds);
                if end <= self.cursor {
                    return Err("Select an end after the start".into());
                }
                cmd.args([
                    "-ss",
                    &self.cursor.to_string(),
                    "-t",
                    &(end - self.cursor).to_string(),
                ]);
            }
            run(cmd
                .args(["-ar", "48000", "-ac", "2", "-c:a", "pcm_s16le"])
                .arg(&original))?;
            let clean = if self.ai && action != Action::Raw {
                enhance(&enc, &original)?
            } else {
                original.clone()
            };
            let mut filter = if self.ai || action == Action::Raw {
                "anull".to_string()
            } else {
                "highpass=f=75,afftdn=nr=10:nf=-45".to_string()
            };
            if action == Action::Removed {
                let diff = root.join("difference.wav");
                run(Command::new(enc.path())
                    .args(["-v", "error", "-i"])
                    .arg(&original)
                    .arg("-i")
                    .arg(&clean)
                    .args([
                        "-filter_complex",
                        &format!(
                            "[1:a]{filter},volume=-1[neg];[0:a][neg]amix=inputs=2:normalize=0"
                        ),
                        "-c:a",
                        "pcm_s16le",
                    ])
                    .arg(&diff))?;
                filter = "anull".into();
            }
            let input = if action == Action::Removed {
                root.join("difference.wav")
            } else {
                clean
            };
            if self.normalize && action != Action::Removed {
                filter += &format!(",loudnorm=I={}:TP=-1.5:LRA=11", self.target)
            }
            if preview {
                filter += &format!(",atempo={}", [1., 1.25, 1.5, 2., 0.75][self.speed]);
                run(ff(&enc, &input)
                    .args(["-af", &filter, "-ar", "48000", "-c:a", "pcm_s16le"])
                    .arg(root.join("listen.wav")))?;
                return Ok(Some(Playback(enc.0)));
            }
            fs::create_dir_all(&cfg.output_dir).map_err(|e| e.to_string())?;
            let folder = tempfile::Builder::new()
                .prefix("Studio-")
                .tempdir_in(&cfg.output_dir)
                .map_err(|e| e.to_string())?;
            let folder = folder.keep();
            let wav = folder.join("episode.wav");
            run(ff(&enc, &input)
                .args([
                    "-af",
                    &filter,
                    "-ar",
                    &cfg.sample_rate.to_string(),
                    "-c:a",
                    if cfg.bit_depth == 24 {
                        "pcm_s24le"
                    } else {
                        "pcm_s16le"
                    },
                ])
                .arg(&wav))?;
            let audio = super::encode(&enc, &wav, cfg)?;
            let report = run(ff(&enc, &audio).args([
                "-v",
                "info",
                "-af",
                "silencedetect=n=-45dB:d=0.65,loudnorm=print_format=json",
                "-f",
                "null",
                "-",
            ]))?;
            write(
                &folder.join("analysis.txt"),
                format!("Source {}\n{}", path.display(), report).as_bytes(),
            )?;
            if self.speech {
                transcribe(&enc, &wav, &folder, self.stereo)?
            }
        }
        Ok(None)
    }
}

#[test]
fn studio_batch_ai_and_playback() {
    self_check()
}
pub fn self_check() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("test.wav");
    let mut w = create_wav(
        &file,
        hound::WavSpec {
            channels: 2,
            bits_per_sample: 16,
            sample_rate: 48000,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .unwrap();
    for i in 0..96000 {
        let v = if i < 48000 {
            ((i as f32 * 0.03).sin() * 10000.) as i16
        } else {
            0
        };
        w.write_sample(v).unwrap();
        w.write_sample(0i16).unwrap()
    }
    w.finalize().unwrap();
    let mut p = inspect(vec![file.clone(), file]).unwrap();
    assert_eq!(p.seconds, 2.);
    let cfg = SessionConfig {
        output_dir: dir.path().into(),
        ..Default::default()
    };
    for a in [Action::Raw, Action::Clean, Action::Removed] {
        let temp = p.run(a, &cfg).unwrap().unwrap();
        let wav = hound::WavReader::open(temp.0.path().join("listen.wav")).unwrap();
        assert!(wav.duration() > 90000);
    }
    p.ai = true;
    p.speech = true;
    p.stereo = true;
    p.run(Action::Export, &cfg).unwrap();
    let mut count = 0;
    for e in std::fs::read_dir(dir.path()).unwrap() {
        let f = e.unwrap().path();
        if f.is_dir() {
            count += 1;
            assert!(f.join("transcript.srt").exists());
            assert!(f.join("transcript.txt").exists());
            let report = std::fs::read_to_string(f.join("analysis.txt")).unwrap();
            assert!(report.contains("input_tp"));
            assert!(report.contains("silence_start"));
            assert_eq!(
                hound::WavReader::open(f.join("episode.wav"))
                    .unwrap()
                    .duration(),
                96000
            );
        }
    }
    assert_eq!(count, 2);
}

#[test]
#[ignore = "requires the local spoken QA fixture"]
fn spoken_transcript() {
    let file = PathBuf::from("target/models/speech-test.wav")
        .canonicalize()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut p = inspect(vec![file]).unwrap();
    p.ai = true;
    p.speech = true;
    let cfg = SessionConfig {
        output_dir: dir.path().into(),
        format: OutputFormat::Aac,
        ..Default::default()
    };
    p.run(Action::Export, &cfg).unwrap();
    let folder = fs::read_dir(dir.path())
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let text = fs::read_to_string(folder.join("transcript.txt"))
        .unwrap()
        .to_lowercase();
    println!("{text}");
    assert!(text.contains("podcast") && text.contains("fox"));
    assert!(folder.join("episode.m4a").is_file());
}
