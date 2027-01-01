# TurtleVoice 🐢

A GPUI-based multitrack voice recorder for Windows with realtime per-device DSP processing.

## Windows x64 download

Download **TurtleVoice-0.3.0-windows-x64.exe** from [the latest GitHub release](https://github.com/Crazy-Turtles/Turtlevoice/releases/latest). Run it and select the inputs you want to record. TurtleVoice enables available inputs on first launch for live level meters. Click **Record** to start, then **Stop** to save the recording. The default destination is the **TurtleVoice Recordings** folder in Music.

## Recording a podcast

Choose **Recording folder** and **Recording settings** before starting. Archive, Podcast and Voice provide starting settings. WAV and FLAC support 16 or 24 bits. MP3, AAC in M4A and Opus use separate files at 96 to 320 kbps. Select multitrack WAV for automatic microphone recovery with **Split WAV**. Large PCM exports switch to RF64 automatically.

- Enable **Keep dry WAVs** for a separate copy before filters, mute and solo. These copies include muted voices and use 48 kHz floating-point WAV. Only enable this when everyone has agreed to recording. Allow about 1.38 GB per stereo mic per hour for each 48 kHz floating-point copy, plus export space.
- **2 s pre-roll** keeps a rolling buffer of enabled live inputs. The take starts with the available shared history. **Save auto mix** writes a gain-sharing stereo mix alongside individual tracks.
- Click **Headphones** to cycle playback endpoints. **Mix-minus** sends the mix to a different output and omits the entire device selected under **Exclude**. Route that output into your call software. Sends operate during capture. Use headphones to prevent feedback.
- During recording use **Pause**, **Resume** and **Mark**. **Paste marker note** creates a chapter from copied text. Find the timestamp labels in `chapters.txt` and device statistics in `report.json` in the Session folder. Driver discontinuities merit a listening check even when no queue overflow was observed.
- Each input has a worker, clock correction, a bounded capture queue and rolling 30-minute recovery WAVs. Headers update about once a second. **Recover session** in Recording settings reads checkpointed processed WAVs from an interrupted Session folder and exports to the currently selected recording folder. The last uncheckpointed audio can be lost. Normal successful exports remove the processed checkpoints. Wait for export to finish before closing.

## Room and speaker echo

**Room reverb reduction** reduces late decay in six frequency bands with linked stereo detection. Try the defaults first. Use a lighter setting if speech sounds thin. This cannot fully remove early reflections. **Speaker echo cancellation** uses the Windows default playback endpoint as a temporary reference during recording. The playback signal stays in memory. Put this filter before dynamics. Keep monitoring off the reference endpoint and start a fresh take after switching playback devices. The preview meter alone cannot demonstrate echo removal.

Other rack options include de-essing, breath reduction, speech leveling, hum notches, parametric EQ and a voice probability gate. Set latency-producing inserts before the take. Recording aligns split lanes using starting RNNoise and reported VST delays. Changing latency mid-take can shift timing.

## Podcast Studio

Click **Studio** at the bottom and choose one or more audio files. The first file supplies the clickable waveform and 20-second previews. Move the cursor to the end of a selection, click **Set end**, then select its beginning and enable **Trim to range**. Batch jobs use whole files. Speed affects previews only. Compare original, processed and removed sound.

Select spectral cleanup or offline DeepFilterNet. Normalize targets -16 or -19 LUFS with a -1.5 dBTP target. **Local transcript** produces TXT and SRT with Whisper Tiny. **Label L/R speakers** estimates the dominant stereo side and requires a different speaker on each channel. Review uncertain speech and overlapping voices manually.

**Export selected files** writes a stereo WAV mix, the selected encoded format if applicable, and a silence and loudness analysis in a fresh Studio folder per source. Studio processes stereo 16-bit intermediates. Retain original multitrack recordings for archival use. Cancel takes effect between files.

The standalone Windows file embeds FFmpeg, DeepFilterNet and Whisper with its model and helper runtimes. They run locally from private temporary folders removed after use. Security software must allow temporary programs. No separate app installation or adjacent tools are required.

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
- Choose Speex or RNNoise for noise suppression. RNNoise runs at 48 kHz internally for both export rates.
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
1. A cpal stream at the native input rate, resampled to 48 kHz for processing
2. An ordered stack of independent processing stages. Split inputs have separate stacks with synchronized noise suppression frames.
3. Workers write recovery segments to disk at the selected output rate
4. On stop, segments stream into PCM WAV or RF64. Compressed exports are decoded to check for errors before the intermediate WAV is removed.

## Building

Set `TURTLEVOICE_FFMPEG` to the absolute path of an x64 FFmpeg executable with FLAC, libmp3lame and libopus support before running Cargo. The release uses the [Gyan FFmpeg 9.0.2 essentials build](https://www.gyan.dev/ffmpeg/builds/) (GPL v3 or later, [license](vendor/FFmpeg-GPLv3.txt), [FFmpeg source](https://github.com/FFmpeg/FFmpeg/tree/n9.0.2)). Cargo embeds the executable at compile time.

Run the following in PowerShell with a licensed Visual Studio installation including the x64 CRT and OpenMP redistributables. The preparation script downloads pinned helper packages, checks their SHA-256 values and stages the helper runtime files under target/models. Run it again after cleaning the build directory.

```powershell
./prepare-studio.ps1
$env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = "-C target-feature=+crt-static"
cargo build --release --locked --target x86_64-pc-windows-msvc
```

The executable accepts `--self-test` to exercise the embedded audio tools using generated test audio, and `--licenses` for bundled notices on redirected stdout.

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

- Monitoring and speaker loopback require float-capable WASAPI output endpoints.
- **Hot-plug is polling** — device changes detected every 2 seconds, not event-driven
- Clock correction reduces drift between devices. Hardware synchronization remains preferable for phase-sensitive work.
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

- [DeepFilterNet 0.5.6](https://github.com/Rikorose/DeepFilterNet/releases/tag/v0.5.6) with its [MIT notice](vendor/DeepFilterNet-LICENSE).
- [whisper.cpp b5907](https://github.com/ggml-org/whisper.cpp/releases/tag/b5907) with [its notice](vendor/whisper-LICENSE) and [multilingual Whisper Tiny Q5_1](https://huggingface.co/ggerganov/whisper.cpp) with the [model notice](vendor/whisper-model-LICENSE).
- Windows helper processes use Microsoft Visual C++ redistributable components.

- `vendor/speexdsp` contains the preprocessing subset of [SpeexDSP 1.2.1](https://downloads.xiph.org/releases/speex/speexdsp-1.2.1.tar.gz) under its included COPYING terms. It is compiled by build.rs.
- `vendor/vst` contains [RustAudio vst-rs](https://github.com/RustAudio/vst-rs/tree/ab74a5682df4fc08e1f78a28fac12aad1ff5fe0b) under its included MIT license. The local version uses the available libloading and num_enum versions and forwards editor idle messages.

## License

Apache-2.0
