//! Run with FFMPEG set to the executable path, or ffmpeg on PATH.
use super::*;
use std::process::Command;

#[test]
#[ignore = "requires FFmpeg"]
fn separate_merged_wavs() {
    let ffmpeg = std::env::var_os("FFMPEG").unwrap_or_else(|| "ffmpeg".into());
    let dir =
        std::path::PathBuf::from("target").join(format!("ffmpeg-check-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    println!("Artifacts: {}", dir.display());
    let mut compared = 0;
    for (name, rate, bits, widths) in [
        ("stereo", 48000, 24, &[2u16][..]),
        ("two_mono", 44100, 16, &[1, 1]),
        ("two_stereo", 48000, 24, &[2, 2]),
        ("mixed", 48000, 24, &[1, 2, 1, 2]),
        ("eight", 48000, 32, &[2, 2, 2, 2]),
        ("odd", 44100, 24, &[2, 1]),
    ] {
        let frames = rate as usize + 37;
        let mut tracks = Vec::new();
        let mut expected = Vec::new();
        for (index, &channels) in widths.iter().enumerate() {
            let count = frames - index * 317;
            let mut samples = Vec::new();
            let base = expected.len();
            for _ in 0..channels {
                expected.push(vec![0i32; frames]);
            }
            for i in 0..count {
                for lane in base..expected.len() {
                    let freq = 223. + lane as f32 * 139.;
                    let x = match i {
                        0 => {
                            if lane % 2 == 0 {
                                1.
                            } else {
                                -1.
                            }
                        }
                        1..=120 => {
                            if i == lane + 2 {
                                0.875
                            } else {
                                0.
                            }
                        }
                        5000..=5500 => 0.,
                        _ => {
                            (i as f32 * std::f32::consts::TAU * freq / rate as f32).sin()
                                * (0.15 + lane as f32 * 0.08)
                        }
                    };
                    samples.push(x);
                    expected[lane][i] = AudioEngine::float_to_int(x, bits);
                }
            }
            tracks.push(TrackHandle {
                split_mono: false,
                device_name: format!("Input{index}"),
                channels,
                sample_rate: rate,
                stream: None,
                buffer: Arc::new(RwLock::new(samples)),
                frames_written: Arc::new(AtomicU64::new(count as u64)),
                dsp: Arc::new(RwLock::new(DspChain::new(rate))),
            });
        }
        let session = RecordingSession {
            config: SessionConfig {
                output_dir: dir.clone(),
                sample_rate: rate,
                bit_depth: bits,
                single_file: true,
                ..SessionConfig::default()
            },
            start_time: Instant::now(),
            stop_flag: Arc::new(AtomicBool::new(true)),
            tracks,
        };
        let merged = AudioEngine::write_wav(&session, name).unwrap();
        let mut cmd = Command::new(&ffmpeg);
        cmd.args(["-nostdin", "-v", "error", "-i"]).arg(&merged);
        let paths: Vec<_> = (0..expected.len())
            .map(|i| dir.join(format!("{name}_ch{i}.wav")))
            .collect();
        for (i, path) in paths.iter().enumerate() {
            cmd.args([
                "-map",
                "0:a:0",
                "-af",
                &format!("pan=mono|c0=c{i}"),
                "-c:a",
                &format!("pcm_s{bits}le"),
            ])
            .arg(path);
        }
        let mut pairs = Vec::new();
        if name == "two_stereo" {
            for first in [0, 2] {
                let path = dir.join(format!("pair_{first}.wav"));
                cmd.args([
                    "-map",
                    "0:a:0",
                    "-af",
                    &format!("pan=stereo|c0=c{first}|c1=c{}", first + 1),
                    "-c:a",
                    "pcm_s24le",
                ])
                .arg(&path);
                pairs.push((first, path));
            }
        }
        let result = cmd.output().expect("Set FFMPEG to an ffmpeg executable");
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        for (first, path) in pairs {
            let reader = hound::WavReader::open(path).unwrap();
            assert_eq!(reader.spec().channels, 2);
            assert_eq!(reader.spec().sample_rate, rate);
            assert_eq!(reader.spec().bits_per_sample, 24);
            let stereo: Vec<_> = reader.into_samples::<i32>().map(Result::unwrap).collect();
            assert_eq!(stereo.len(), frames * 2);
            for (i, &x) in stereo.iter().enumerate() {
                assert_eq!(x, expected[first + i % 2][i / 2]);
            }
            println!("PASS stereo pair {first} and {}", first + 1);
        }
        for (lane, path) in paths.iter().enumerate() {
            let reader = hound::WavReader::open(path).unwrap();
            assert_eq!(reader.spec().channels, 1);
            assert_eq!(reader.spec().bits_per_sample, bits as u16);
            assert_eq!(reader.spec().sample_rate, rate);
            let actual: Vec<_> = reader.into_samples::<i32>().map(Result::unwrap).collect();
            assert_eq!(actual.len(), frames);
            for (i, (got, want)) in actual.iter().zip(&expected[lane]).enumerate() {
                assert_eq!(got, want, "{name} channel {lane} sample {i}");
                compared += 1;
            }
        }
        println!(
            "PASS {name}: {} channels, {bits} bit, {rate} Hz, {frames} frames",
            paths.len()
        );
    }
    println!("Verified {compared} samples");
}
