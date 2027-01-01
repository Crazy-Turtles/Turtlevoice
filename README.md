# TurtleVoice 🐢

A GPUI-based multitrack voice recorder for Windows with realtime per-device DSP processing.

## Windows x64 download

Download the portable executable from [the latest GitHub release](https://github.com/Crazy-Turtles/Turtlevoice/releases/latest). Run it and select the inputs you want to record. TurtleVoice enables available inputs on first launch for live level meters. Click **Record** to start, then **Stop** to write the WAV files. The default destination is the **TurtleVoice Recordings** folder in Music.

Recordings stay in memory until you stop. For long sessions, check available memory and save in shorter takes. If you close the window while recording, TurtleVoice stops and saves the take. Wait for the saved path before closing again.

## Features

- **Unlimited audio devices** — enumerates all input devices via cpal/WASAPI
- **Realtime level metering** — peak and RMS dB per device, updated ~20fps
- **Per-device DSP chain** — gain, 5-band EQ, HPF/LPF, compressor, noise gate, limiter, RNNoise denoising, mono/stereo
- **Multitrack recording** — single WAV with all tracks interleaved, or separate files per device
- **Config persistence** — remembers enabled devices and filter settings across restarts
- **shadcn-style dark UI** — clean, modern interface

## Stereo microphone channels

Select a stereo input and choose **Split L / R** before recording. TurtleVoice saves the first two input channels as synchronized mono WAV files ending in `_L.wav` and `_R.wav`. Other devices keep their normal export mode. Select **Left mono** or **Right mono** to adjust independent gain, mute, solo, EQ, dynamics and noise suppression. Each card shows its own peak and RMS. The microphone switch controls both channels.

Choose **Merge to stereo** to restore the original stereo settings on the next take, or **Mix to mono** to blend them. Splitting again recalls your two mono presets. Existing recordings are unchanged.

## Architecture

```
src/
├── main.rs          # Entry point
├── app.rs           # GPUI app state and window setup
├── audio.rs         # cpal device enumeration, capture, recording engine
├── config.rs        # Serializable config types (devices, filters, session)
├── dsp.rs           # Real-time DSP filter chain (biquad + nnnoiseless)
├── state.rs         # Config file persistence (%APPDATA%/turtlevoice/config.json)
└── ui.rs            # GPUI render implementation
```

## Audio Pipeline

Each enabled device gets:
1. A cpal stream at the native input rate, resampled to the session rate
2. A `DspChain` that processes samples in the audio callback:
   - EQ (5-band: low shelf, low-mid peak, mid peak, high-mid peak, high shelf)
   - High-pass / low-pass filters
   - Noise gate (envelope follower)
   - Compressor (envelope follower)
   - Gain staging
   - Limiter
   - Mono downmix
   - RNNoise neural denoising (optional, frame-based)
3. Samples are appended to a per-track buffer
4. On stop, buffers are written to WAV (multitrack or separate files)

## Building

```bash
cargo build --release --locked
```

Requires:
- Rust nightly or stable
- Windows 10/11 with WASAPI audio
- GPU supporting Direct3D 11 (for GPUI rendering)

## Configuration

Config is stored at `%APPDATA%\turtlevoice\config.json`:

```json
{
  "devices": [
    {
      "name": "Microphone (Realtek)",
      "enabled": true,
      "filters": { ... },
      "track_index": 0
    }
  ],
  "session": {
    "sample_rate": 48000,
    "bit_depth": 24,
    "channels_per_track": 2,
    "format": "Wav",
    "output_dir": "C:\\Users\\...\\Music\\TurtleVoice Recordings",
    "single_file": true,
    "file_name_pattern": "turtlevoice_{timestamp}"
  }
}
```

## Limitations

- **FLAC/MP3 not implemented** — falls back to WAV
- **No monitoring/playback** — can't listen to devices while recording
- **Hot-plug is polling** — device changes detected every 2 seconds, not event-driven
- **RNNoise is experimental** — frame alignment may cause artifacts at buffer boundaries
- **No VST/AU plugin support**
- **Windows only** — GPUI supports macOS/Linux but audio code is WASAPI-specific

## Dependencies

- `gpui` 0.3 — GPU-accelerated UI framework
- `cpal` 0.18 — cross-platform audio I/O
- `biquad` 0.6 — DSP biquad filters
- `nnnoiseless` 0.5 — RNNoise denoising
- `hound` 3.5 — WAV file writing
- `serde`/`serde_json` — config serialization
- `parking_lot` — fast RwLock for audio thread

## License

Apache-2.0
