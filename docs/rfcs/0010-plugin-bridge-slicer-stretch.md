# RFC 0010 — Out-of-process plugin bridge, beat slicer and WSOLA time-stretching
Implemented (PR #12)

## Motivation
Through version 8, OxyLoops provides built-in instruments, a routable 32-track
mixer, 7-band parametric EQ, automation clips, MIDI I/O, long audio clips, ZIP
bundles, and cross-platform CI. Three major workstation workflows remained
missing:

1. Hosting external instrument and effect plugins safely without violating the
   workspace-wide `unsafe_code = "forbid"` rule or risking audio-thread crashes.
2. Transient-based beat slicing for percussive loops inside the Sampler/Instrument
   view.
3. Pitch-independent time-stretching and pitch shifting for Playlist `AudioClip`
   regions so loops can be fitted cleanly to project bars and tempo.

## Proposal
Introduce the **version 9 JSON** project schema (`crates/song/src/lib.rs`) with
lossless v1–v8 migration and zero new external Rust crate dependencies:

1. **`OXYP v1` out-of-process plugin bridge**
   - `crates/song/src/plugin.rs`: pure safe Rust protocol framing (`OXYP` magic,
     version `1`, 4-byte little-endian length prefix, `4 MiB` max payload),
     portable `PluginFormat` (`Clap`, `Vst3`), `PluginKind` (`Instrument`,
     `Effect`), `PluginParam`, `PluginSpec` (path-traversal-free validation,
     defaults for built-in FM synth, chorus, and bitcrusher),
     `PluginProcessor` trait, deterministic binding IDs, and the lock-free,
     zero-allocation `PluginRtBridge` slot table.
   - `PluginRtBridge::exchange_block` captures the caller's dry input frames
     before writing the worker's wet response into `buf`, preserving dry audio
     when the worker is busy, bypassed, or crashes mid-block.
   - `crates/plugin-worker`: standalone workspace binary inheriting
     `unsafe_code = "forbid"` and depending only on `oxyloops-song`. Serves
     `OXYP v1` over stdio with clean-room built-in plugins
     (`org.oxyloops.bridge.fm-synth`, `org.oxyloops.bridge.chorus`,
     `org.oxyloops.bridge.bitcrusher`, plus `org.oxyloops.bridge.crash-test`
     for deterministic subprocess crash-isolation tests) and base64 JSON state
     persistence.
   - `extras/clap-bridge/`: standalone optional C99 CLAP 1.2 adapter template
     intentionally kept outside the Cargo workspace so native C FFI never enters
     any Rust crate.
   - `crates/desktop/src/plugin_host.rs`: session-only `PluginConfig`
     (`custom_dirs`, `external_bridge`), OS plugin directory discovery
     (Linux/macOS/Windows + `$CLAP_PATH`), background `oxyloops-plugin-ipc`
     thread, crash detection, `restart_bridge`, and `OfflinePluginSession` for
     WAV/stem export. Host paths stay strictly outside project JSON.

2. **Transient beat slicer (`crates/song/src/slicer.rs`)**
   - Pure safe Rust RMS + High-Frequency Content (HFC) onset detection informed
     by Bello et al. (2005), *A Tutorial on Onset Detection in Music Signals*.
   - Up to `MAX_SLICES = 64` markers with `snap_to_zero_crossing`, per-slice
     pitch (`-24..=24 st`), gain (`0..=125%`), reverse, configurable
     sensitivity, minimum slice length (`15..=500 ms`), de-click fade
     (`0..=20 ms`), root MIDI note, and `fit_bars`.
   - Shared `VoiceKind::Slice` rendering path between `LiveEngine` and
     `render_channel_offline` for parity, plus `Song::dump_slicer_to_pattern` to
     write chromatic slice trigger notes across the active pattern.

3. **Pitch-independent WSOLA time-stretching (`crates/song/src/stretch.rs`)**
   - Pure safe Rust stereo-linked WSOLA time-scale modification informed by
     Verhelst & Roelands (1993), *An Overlap-Add Technique Based on Waveform
     Similarity (WSOLA) for High Quality Time-Scale Modification of Speech*,
     paired with 4-point Catmull-Rom pitch resampling (`0.25x..=4.0x` ratio,
     `-24..=24 st` pitch shift).
   - `AudioClip` gains `stretch_mode`, `stretch_ratio`, and `pitch_semitones`,
     with `Song::fit_audio_clip_to_bars` and stretch-aware
     `trim_audio_clip_left_from`.
   - `UpdatePreparer` keeps a bounded 32-entry stretch cache off the audio
     thread and swaps pre-stretched buffers into `LiveEngine` via
     `PreparedUpdate` with zero CPAL callback allocations or drops.

4. **Version 9 schema & automation**
   - `Generator::Plugin`, `EffectKind::Plugin` / `Effect::Plugin(PluginSpec)`
     (`Effect::defaults()` replaces `Effect::DEFAULTS` so `Effect` can hold
     portable plugin specs without losing stack-only built-in processing in
     `ChainState::process_block_with_plugins`).
   - `AutomationTarget::ChannelPluginParam` and
     `AutomationTarget::InsertPluginParam` exposed in the Playlist `+ Auto`
     menu, plugin instrument editor, and plugin FX panel.
   - Lossless migration reads v1–v8 JSON (and `.oxyloops.zip` bundles) directly
     into version 9.

5. **Desktop UI**
   - **Instrument** view (`ui/sampler.rs`, `ui/slicer.rs`, `ui/plugin.rs`):
     **Sampler | Slicer** mode toggle for sampled channels with draggable amber
     `S1..SN` markers, zero-crossing snap, slice audition, per-slice inspector,
     and **Dump to pattern**; plugin instrument editor with format/status badge,
     `Restart bridge`, plugin selector, parameter sliders, `+ Auto`, and MIDI
     `Learn`.
   - **Arrangement** (`ui/playlist.rs`): **WSOLA**, **Ratio**, **Pitch**, and
     **Fit 1b / 2b / 4b** controls on selected audio clips (plus context menu),
     `WSOLA` clip badges, and stretch-scaled waveform previews.
   - **Mixer** (`ui/rack.rs`): `+ Plugin FX` submenu, slot `display_title()`,
     plugin FX parameter reset to `PluginParam::default`, and inline
     `plugin_fx_panel`.
   - **Settings** modal (`ui/settings.rs`): **Audio & MIDI | Plugins** tabs
     keeping existing `840–860 px` modal width; **Plugins** tab shows bridge
     status, session-only helper path picker, `Restart bridge`, OS scan dirs
     (shortened with `~/`), session-only `Add folder…` / `Rescan`, and the
     discovered plugin catalog table.
   - CLI preview flags: `--slicer`, `--stretch`, and `--plugins` synthesize
     demo content without bundled recordings.

## Tradeoffs
- Out-of-process stdio IPC adds minor latency and cannot expose native plugin
  GUIs yet, in exchange for full crash isolation, dry-input safety on faults,
  and keeping `unsafe_code = "forbid"` across every Rust crate.
- Built-in `oxyloops-plugin-worker` exercises the full IPC, state persistence,
  and crash-isolation pipeline out of the box without shipping any third-party
  plugin binaries or proprietary SDKs.
- WSOLA pre-stretching trades bounded off-thread memory (32-entry cache in
  `UpdatePreparer`) for glitch-free, zero-allocation live playback and parity
  with offline renders.
- `Effect` drops `Copy` due to `Effect::Plugin(PluginSpec)`; built-in DSP paths
  match `&slot.effect` onto stack locals to stay zero-allocation on the audio
  callback.

## Open questions
- Should a future RFC add a dedicated shared-memory ring buffer transport for
  lower-latency external plugin blocks once real third-party CLAP plugins are
  tested across OSes?
- Should plugin parameters support formatted unit strings (e.g., `Hz`, `dB`,
  `%`) reported in `OXYP v1` descriptors?
- How should future macOS notarization and Windows code signing package the
  optional external C99 CLAP bridge helper binary?

## Verification & Physical / External-Plugin QA Checklist
Automated checks and CI (Linux x86-64 local + GitHub Actions Ubuntu/Windows/macOS):
- [x] `oxyloops-song` unit tests covering v8→v9 migration, beat slicer onset
  detection/zero-crossing/dump/live parity, WSOLA stretch/pitch/live parity,
  and `OXYP v1` framing/validation/`PluginRtBridge` dry-input preservation.
- [x] `oxyloops-plugin-worker` subprocess integration tests covering handshake,
  probe, FM synth audio/param/state reload, chorus/bitcrusher FX, real crash
  isolation (exit code `42` with dry buffer intact), and
  `Song::render_stereo_with_plugins`.
- [x] C99 syntax check (`cc -std=c99 -Wall -Wextra -fsyntax-only`) on
  `extras/clap-bridge/oxyloops_clap_bridge.c`.
- [x] Desktop UI interaction test (`rfc0010_slicer_stretch_plugins_and_settings_ui_workflow`),
  7-mode `render_timing` benchmarks (dry, `--effects`, `--synth`, `--mixer`,
  `--audio-clips`, `--slicer`, `--stretch`), web build + Playwright test, and
  visually inspected 1440×960 headless Xvfb screenshots (`--slicer`,
  `--stretch`, `--plugins`).

Measured release `render_timing` on Linux x86-64 (10 offline renders averaged per bar count; 1,000 live 256-frame blocks = 5.33 s vs 5,333 µs block budget; callback DSP wall time only, separate from OS/hardware latency):

| Mode | 1 bar | 8 bars | 32 bars | Live avg | Live max | % budget (avg / max) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| dry | 21.7 ms | 143.1 ms | 386.0 ms | 258.1 µs | 701.7 µs | 4.84% / 13.16% |
| `--effects` | 28.6 ms | 177.9 ms | 551.1 ms | 270.3 µs | 474.7 µs | 5.07% / 8.90% |
| `--synth` | 109.7 ms | 879.6 ms | 3872.7 ms | 370.8 µs | 998.6 µs | 6.95% / 18.72% |
| `--mixer` | 54.3 ms | 398.8 ms | 1458.0 ms | 319.0 µs | 1000.9 µs | 5.98% / 18.77% |
| `--audio-clips` | 25.6 ms | 189.1 ms | 438.9 ms | 275.3 µs | 575.3 µs | 5.16% / 10.79% |
| `--slicer` | 26.5 ms | 153.6 ms | 472.1 ms | 268.0 µs | 2576.0 µs | 5.03% / 48.30% |
| `--stretch` | 87.6 ms | 261.7 ms | 501.7 ms | 262.7 µs | 451.8 µs | 4.93% / 8.47% |

Pending maintainer / hardware QA (not tested in sandbox or CI):
- [ ] Physical audio interface playback & listening evaluation of WSOLA stretch
  artifacts on drums, vocals, and harmonic loops.
- [ ] Physical audio listening evaluation of Beat Slicer de-click and zero-crossing
  behavior across real acoustic break recordings.
- [ ] Compiling, linking, and running `extras/clap-bridge/oxyloops_clap_bridge.c`
  against real third-party native CLAP 1.2 plugin bundles on Linux, macOS, and
  Windows (and designing a future VST3 adapter outside the workspace).
- [ ] Interactive OS file/folder pickers for external bridge helper and custom
  plugin scan directories across desktop portals, Windows, and macOS.
