//! Streaming PCM writer for recordings that exceed the RIFF byte counter.
use hound::WavSpec;
use std::{
    fs::File,
    io::{self, BufReader, BufWriter, Read, Write},
    path::Path,
};
pub struct Writer {
    file: BufWriter<File>,
    bytes: usize,
    left: u64,
}
pub fn large(s: WavSpec, n: u64) -> bool {
    n * s.channels as u64 * (s.bits_per_sample / 8) as u64 > u32::MAX as u64 - 2_000_000
}
impl Writer {
    pub fn new(path: &Path, s: WavSpec, n: u64, layout: &[u8]) -> io::Result<Self> {
        let mut file = BufWriter::new(File::create_new(path)?);
        let stride = s.channels * (s.bits_per_sample / 8);
        let size = n * stride as u64;
        let riff = 72 + size + size % 2 + 8 + layout.len() as u64 + (layout.len() % 2) as u64;
        file.write_all(b"RF64")?;
        file.write_all(&u32::MAX.to_le_bytes())?;
        file.write_all(b"WAVEds64")?;
        file.write_all(&28u32.to_le_bytes())?;
        for x in [riff, size, n] {
            file.write_all(&x.to_le_bytes())?
        }
        file.write_all(&0u32.to_le_bytes())?;
        file.write_all(b"fmt ")?;
        file.write_all(&16u32.to_le_bytes())?;
        for x in [1u16, s.channels] {
            file.write_all(&x.to_le_bytes())?
        }
        for x in [s.sample_rate, s.sample_rate * stride as u32] {
            file.write_all(&x.to_le_bytes())?
        }
        for x in [stride, s.bits_per_sample] {
            file.write_all(&x.to_le_bytes())?
        }
        file.write_all(b"TV01")?;
        file.write_all(&(layout.len() as u32).to_le_bytes())?;
        file.write_all(layout)?;
        if layout.len() % 2 == 1 {
            file.write_all(&[0])?
        }
        file.write_all(b"data")?;
        file.write_all(&u32::MAX.to_le_bytes())?;
        Ok(Self {
            file,
            bytes: (s.bits_per_sample / 8) as usize,
            left: size,
        })
    }
    pub fn sample(&mut self, x: i32) -> io::Result<()> {
        self.left = self
            .left
            .checked_sub(self.bytes as u64)
            .ok_or_else(|| io::Error::other("RF64 length exceeded"))?;
        self.file.write_all(&x.to_le_bytes()[..self.bytes])
    }
    pub fn finish(mut self) -> io::Result<()> {
        use std::io::Seek;
        if self.left != 0 {
            return Err(io::Error::other("Incomplete RF64"));
        }
        if self.file.stream_position()? % 2 == 1 {
            self.file.write_all(&[0])?
        }
        self.file.flush()
    }
}
pub struct Reader {
    pub spec: WavSpec,
    pub frames: u64,
    pub layout: Vec<u8>,
    file: BufReader<File>,
}
impl Reader {
    pub fn open(path: &Path) -> io::Result<Option<Self>> {
        let mut file = BufReader::new(File::open(path)?);
        let mut h = [0; 80];
        file.read_exact(&mut h[..4])?;
        if &h[..4] != b"RF64" {
            return Ok(None);
        }
        file.read_exact(&mut h[4..])?;
        let invalid = || io::Error::other("Expected TurtleVoice PCM RF64");
        if &h[8..16] != b"WAVEds64"
            || &h[48..52] != b"fmt "
            || &h[56..58] != [1, 0]
            || &h[72..76] != b"TV01"
        {
            return Err(invalid());
        }
        let spec = WavSpec {
            channels: u16::from_le_bytes([h[58], h[59]]),
            sample_rate: u32::from_le_bytes(h[60..64].try_into().unwrap()),
            bits_per_sample: u16::from_le_bytes([h[70], h[71]]),
            sample_format: hound::SampleFormat::Int,
        };
        let frames = u64::from_le_bytes(h[36..44].try_into().unwrap());
        let size = u64::from_le_bytes(h[28..36].try_into().unwrap());
        let len = u32::from_le_bytes(h[76..80].try_into().unwrap()) as usize;
        if len > 1048576
            || !(1..=256).contains(&spec.channels)
            || !matches!(spec.bits_per_sample, 16 | 24 | 32)
            || !(1..=768000).contains(&spec.sample_rate)
            || frames.checked_mul(spec.channels as u64 * (spec.bits_per_sample / 8) as u64)
                != Some(size)
            || file
                .get_ref()
                .metadata()?
                .len()
                .saturating_sub(88 + (len + len % 2) as u64)
                < size
        {
            return Err(invalid());
        }
        let mut layout = vec![0; len];
        file.read_exact(&mut layout)?;
        let mut tail = [0; 9];
        file.read_exact(&mut tail[1 - len % 2..])?;
        if &tail[1..5] != b"data" {
            return Err(invalid());
        }
        Ok(Some(Self {
            spec,
            frames,
            layout,
            file,
        }))
    }
    pub fn sample(&mut self) -> io::Result<i32> {
        let mut b = [0; 4];
        let skip = 4 - (self.spec.bits_per_sample / 8) as usize;
        self.file.read_exact(&mut b[skip..])?;
        Ok(i32::from_le_bytes(b) >> (8 * skip))
    }
}

pub enum Output {
    Small(hound::WavWriter<BufWriter<File>>),
    Large(Writer),
}
impl Output {
    pub fn new(path: &Path, s: WavSpec, n: u64, layout: &[u8]) -> Result<Self, String> {
        if large(s, n) {
            Writer::new(path, s, n, layout)
                .map(Self::Large)
                .map_err(|e| e.to_string())
        } else {
            super::create_wav(path, s).map(Self::Small)
        }
    }
    pub fn write_sample(&mut self, x: i32) -> Result<(), String> {
        match self {
            Self::Small(w) => w.write_sample(x).map_err(|e| e.to_string()),
            Self::Large(w) => w.sample(x).map_err(|e| e.to_string()),
        }
    }
    pub fn finalize(self) -> Result<(), String> {
        match self {
            Self::Small(w) => w.finalize().map_err(|e| e.to_string()),
            Self::Large(w) => w.finish().map_err(|e| e.to_string()),
        }
    }
}

#[test]
fn rf64_round_trip() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("take.wav");
    let spec = WavSpec {
        channels: 2,
        bits_per_sample: 24,
        sample_rate: 48000,
        sample_format: hound::SampleFormat::Int,
    };
    assert!(large(spec, 800000000));
    let mut w = Writer::new(
        &file,
        spec,
        2,
        br#"[{"name":"Host","channels":2,"frames":2}]"#,
    )
    .unwrap();
    for x in [-8000000, 23, 77, 99] {
        w.sample(x).unwrap()
    }
    w.finish().unwrap();
    let plan = super::split::Plan::open(file).unwrap();
    let out = plan.export().unwrap();
    let pcm = hound::WavReader::open(out.join(plan.output_name(0)))
        .unwrap()
        .into_samples::<i32>()
        .map(Result::unwrap)
        .collect::<Vec<_>>();
    assert_eq!(pcm, [-8000000, 23, 77, 99])
}

#[test]
fn long_header_matches_file_size() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("long.wav");
    let spec = WavSpec {
        channels: 8,
        bits_per_sample: 24,
        sample_rate: 48000,
        sample_format: hound::SampleFormat::Int,
    };
    let n = 48000u64 * 4000;
    let mut w = Writer::new(&path, spec, n, b"[]").unwrap();
    w.file.flush().unwrap();
    drop(w);
    let h = std::fs::read(&path).unwrap();
    assert_eq!(
        u64::from_le_bytes(h[28..36].try_into().unwrap()),
        4608000000
    );
    assert_eq!(
        u64::from_le_bytes(h[20..28].try_into().unwrap()) + 8,
        4608000000 + h.len() as u64
    );
    assert!(Reader::open(&path).is_err());
}
