# TurtleVoice 🐢

A GPUI-based multitrack voice recorder for Windows with realtime per-device DSP processing.

## Windows x64 download

Download **TurtleVoice-0.2.0-windows-x64.exe** from [the latest GitHub release](https://github.com/Crazy-Turtles/Turtlevoice/releases/latest). Run it and select the inputs you want to record. TurtleVoice enables available inputs on first launch for live level meters. Click **Record** to start, then **Stop** to save the recording. The default destination is the **TurtleVoice Recordings** folder in Music.

Recordings stay in memory until you stop. For long sessions, check available memory and save in shorter takes. If you close the window while recording, TurtleVoice stops and saves the take. Wait for the saved path before closing again.

Choose **Recording settings** in the bottom bar for WAV, FLAC, MP3 or Opus. WAV and FLAC support 16 or 24 bits. MP3 and Opus use separate files at 96 to 320 kbps. Select multitrack WAV for automatic microphone recovery with **Split WAV**.

The Windows executable includes FFmpeg. Compressed exports extract it into a temporary directory and remove it after use. If conversion fails, the WAV stays in your recording folder.

## Features

- **Unlimited audio devices** — enumerates all input devices via cpal/WASAPI
- **Realtime level metering** — peak and RMS dB per device, updated ~20fps
- **Per-device DSP chain** — gain, 5-band EQ, HPF/LPF, compressor, noise gate, limiter, RNNoise denoising, mono/stereo
- **Multitrack recording** — single WAV with all tracks interleaved, or separate files per device
- **Config persistence** — remembers enabled devices and filter settings across restarts
- **shadcn-style dark UI** — clean, modern interface

## Filter stack

Select an input or one of its mono sides, then click **+ Add filter**. The numbered cards run left to right and continue on the next row. Use **Earlier** and **Later** to reorder them. **Copy** makes a separate instance, **Off** bypasses it, **Reset** restores defaults and **Remove** deletes it. Drag a slider for broad changes or click its minus and plus buttons for fine adjustments. The order and built-in settings are saved per input.

Try putting gain before a limiter, then moving it after the limiter. The second arrangement can raise levels above the limiter threshold. For peak protection, place the limiter last.

- Adjust gate open and close thresholds, attack, hold and release separately.
- For compressor ducking, enable another input and cycle the sidechain selector. The key follows the other input's peak before processing, once per capture block.
- Expander offers expander and gate presets. Both expander and upward compressor offer peak and RMS detection.
- Choose Speex or RNNoise for noise suppression. RNNoise works best with a 48 kHz session.
- Use **VST 2.x plug-in** to load a trusted x64 effect DLL with matching mono or stereo inputs and outputs. Native plug-ins run inside TurtleVoice and can crash it. The app saves the card and DLL name, but you must reload the DLL and restore its settings after restarting. A mono plug-in combines the stereo inputs. Use separate plug-in instances on split channels.

## Filter presets and recording destinations

Select a microphone or a single split channel and click **Save preset** beside its name. Choose a folder and filename in the Windows Save As dialog. **Load preset** replaces the selected input's stack with the filters from a TurtleVoice JSON preset. Mute, solo, stereo mode, the opposite side of a split microphone and all other inputs stay unchanged. Save your current stack first if you want to keep it.

Presets include the filter order, duplicates, bypass states, sidechain names and settings. Native VST DLLs are never embedded or automatically loaded. Select the matching DLL again to restore its exposed parameter values. Plug-in-specific state outside those parameters is not captured.

Use **Recording folder** in the bottom bar between takes to choose where future WAV recordings go. This setting is separate from the preset save location. Both locations are remembered.

## Stereo microphone channels

Select a stereo input and choose **Split L / R** before recording. TurtleVoice saves the first two input channels as synchronized mono WAV files ending in `_L.wav` and `_R.wav`. Other devices keep their normal export mode. Select **Left mono** or **Right mono** to adjust independent gain, mute, solo, EQ, dynamics and noise suppression. Each card shows its own peak and RMS. The microphone switch controls both channels.

Choose **Merge to stereo** to restore the original stereo settings on the next take, or **Mix to mono** to blend them. Splitting again recalls your two mono presets. Existing recordings are unchanged.

## Split a merged WAV

Choose **Split WAV** in the recorder toolbar, select your file and review the proposed outputs. Click **Export** to create a new folder next to the recording. The source WAV remains intact. No FFmpeg installation is required.

New merged recordings store microphone names, track widths and original frame counts in a private `TV01` RIFF chunk. Each exported file has a numeric prefix and a Windows-safe microphone name. Mono microphones and **Mix to mono** use one channel. Stereo inputs use two. **Split L / R** still writes two individual files at recording time. Microphone names travel with a merged WAV when you share it.

Older recordings and files edited by software that removes metadata have no reliable microphone map. Each channel starts as mono. Use **Pair with next** to group adjacent left and right channels, then **Cycle name** to assign a saved device name. A downmix cannot be reversed.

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
2. An ordered stack of independent processing stages. Split inputs have separate stacks with synchronized noise suppression frames.
3. Samples are appended to a per-track buffer
4. On stop, buffers are written to WAV and optionally encoded to the selected format.

## Building

Set `TURTLEVOICE_FFMPEG` to the absolute path of an x64 FFmpeg executable with FLAC, libmp3lame and libopus support before running Cargo. The release uses the [Gyan FFmpeg 9.0.2 essentials build](https://www.gyan.dev/ffmpeg/builds/) (GPL v3 or later, [license](vendor/FFmpeg-GPLv3.txt), [FFmpeg source](https://github.com/FFmpeg/FFmpeg/tree/n9.0.2)). Cargo embeds the executable at compile time.

```bash
cargo build --release --locked
```

Requires:
- Rust and the MSVC C build tools for SpeexDSP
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

- **No monitoring/playback** — can't listen to devices while recording
- **Hot-plug is polling** — device changes detected every 2 seconds, not event-driven
- **RNNoise is experimental** — frame alignment may cause artifacts at buffer boundaries
- VST 3, AU and NVIDIA Audio Effects are not supported.
- **Windows only** — GPUI supports macOS/Linux but audio code is WASAPI-specific

## Dependencies

- `gpui` 0.3 — GPU-accelerated UI framework
- `cpal` 0.18 — cross-platform audio I/O
- `biquad` 0.6 — DSP biquad filters
- `nnnoiseless` 0.5 — RNNoise denoising
- `hound` 3.5 — WAV file writing
- `serde`/`serde_json` — config serialization
- `parking_lot` — fast RwLock for audio thread

## Third-party source

- `vendor/speexdsp` contains the preprocessing subset of [SpeexDSP 1.2.1](https://downloads.xiph.org/releases/speex/speexdsp-1.2.1.tar.gz) under its included COPYING terms. It is compiled by build.rs.
- `vendor/vst` contains [RustAudio vst-rs](https://github.com/RustAudio/vst-rs/tree/ab74a5682df4fc08e1f78a28fac12aad1ff5fe0b) under its included MIT license. The local version uses the available libloading and num_enum versions and forwards editor idle messages.

## License

Apache-2.0
