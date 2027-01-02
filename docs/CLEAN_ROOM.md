# Independent implementation and source log

Design from user goals, common audio concepts, public documentation and
published research. Implement behavior independently. Record the source,
what it informed and how it was tested. Cite research beside relevant code.

Do not consult proprietary source, leaks, disassembly, decompiled material or
copyleft implementations of the features under development. Do not copy
branding, interface layouts, product-specific feature names, icons, sounds or
presets. Use original assets or document compatible permissions and attribution.
Use permissively licensed dependencies. Propose any third-party format research
separately before starting. No circumvention or proprietary project fixtures.

## First sequencer

- The maintainer requested an independently implemented workstation under the
  name OxyLoops. OxyBrush's [agent guide](https://github.com/crisprintsstuff/OxyBrush/blob/main/AGENTS.md)
  and [contribution guide](https://github.com/crisprintsstuff/OxyBrush/blob/main/CONTRIBUTING.md)
  informed the workflow and headless architecture. The OxyStudio README
  established the existing suite context.
- The design in RFC 0001 uses common 4/4 subdivisions and synthesis techniques.
  The voices use generated oscillators and deterministic noise with amplitude
  envelopes. The layout and waveform mark were designed for this project.
  No external product implementation, sample pack, project file or reference
  screenshot was used.
- Engine tests check timing, tail wrapping, silence, determinism and WAV size.
  Browser tests exercise the editing and export workflow.

## Native arranger

The maintainer supplied a workstation screenshot to explain the need for
parallel parts, timeline clips, pitched notes and automation. No image data,
third-party implementation, artwork, preset, music or proprietary format was
imported. The native UI extends the existing OxyLoops color system and uses
a lane-based editor with linked banks. Bass and keys use original harmonic
oscillators. The shell uses egui's default font bundle (including Ubuntu Font
Licence and OFL assets) and CPAL for device access. Preserve applicable notices
when distributing binaries. See RFC 0002 and the song and editor tests.

## Sampler and mixer

The feature request and RFC 0003 informed the workflow. The wave overview,
controls, faders and meters were implemented directly with egui geometry.
The file reader uses the [hound 3.5.1 public API](https://docs.rs/hound/3.5.1/hound/)
(Apache-2.0) and project storage uses
[base64 0.22.1](https://docs.rs/base64/0.22.1/base64/) (MIT or Apache-2.0).
Tests generate PCM and float buffers locally. No recordings are bundled.

## Local library and insert chains

The maintainer requested WAV browsing, EQ, compression, reverb and delay.
RFC 0004 records the workflow. The implementation uses the Rust standard
library for indexing and the existing WAV importer. The DSP uses complementary
one-pole filters, stereo-linked gain smoothing, a damped feedback network
and a circular delay line. All code and controls were designed for this
project. No external effect implementation, recording or preset was used.
Generated pulses and deterministic test buffers check timing, gain,
ordering, bypass, stereo tails and round trips.

## Real-time block engine and device controls

RFC 0005 replaces full-song pre-rendering during live playback with a
256-frame stateful block engine (`oxyloops_song::realtime::LiveEngine`) and
zero-allocation wait-free communication using only the Rust standard library
atomics, mutex-guarded three-state mailboxes and the existing CPAL 0.15.3 API.
Drum, tone, sample and insert math are shared directly with offline export. No
new dependencies, external audio engine implementations or third-party key-map
assets were imported. Parity tests verify block output matches offline renders,
and unit/interaction tests cover command encoding, mailbox reclamation,
resampling, live edit tail continuity, typing-keyboard playing and modal
controls.

## Dynamic channel rack and variable patterns

RFC 0006 part 1 replaces fixed eight-lane arrays and four per-lane pattern
banks with dynamic `channels: Vec<Channel>`, unified variable-length
`patterns: Vec<Pattern>`, `playlist_tracks` and `clips` in version 5 JSON.
Both Step sequencer and Piano roll operate on any channel using the existing
synthesizer, sampler and insert processors. Lossless v1–v4 migration splits
only per-lane banks with differing clip schedules. No new dependencies or
external implementations were added. Tests cover v1–v4 migration parity,
dynamic channel reordering/deletion, multi-bar pattern resizing, splitting,
clip tiling/muting, live block parity and synthetic UI rendering.

## Freeform playlist and docked sample browser

RFC 0006 part 2 replaces the paged 8-bar arrangement grid with a zoomable,
synchronized 2D scrollable playlist (`crates/desktop/src/ui/playlist.rs`) and
adds a toggleable docked left sample browser sidebar (`crates/desktop/src/ui/browser.rs`).
All timeline geometry, snap/zoom math, edge trim/tile handles, loop-range
ruler brackets, vector favorite stars and context actions were implemented
directly with egui primitives on top of the existing version 5 schema (no
schema change and no new dependencies). Song helpers handle loop clamping,
phase-preserving left-edge trimming and audio-identical `split_clip_by_channel`.
Tests cover loop clamping, clip trim/resize, split audio parity, UI controls
and session-only browser path isolation.

## Choke groups, DAHDSR envelopes, 3-Osc Synth and v6 projects

RFC 0007 part 1 upgrades projects to version 6 JSON (`192` ticks/bar, MIDI
pitches `0..=127`, per-note `pan` and `slide`, lossless v1–v5 migration), adds
per-channel choke groups (`cut` / `cut_by` `0..=16` with 4 ms linear fade), a
zero-allocation DAHDSR envelope state machine (`crates/song/src/synth.rs`), and
a clean-room 3-oscillator subtractive synthesizer (`Generator::Synth`) with four
original presets (`Init Saw`, `Sub Bass`, `Warm Pad`, `Pluck Lead`).

- Saw and Square anti-aliasing uses PolyBLEP polynomial corrections informed by
  Välimäki & Huovilainen (2007), *Oscillator and Filter Algorithms for Virtual
  Analog Synthesis*, Computer Music Journal 31(3), 19–33.
- The 2-pole filter (`LowPass`, `BandPass`, `HighPass`) uses linear trapezoidal
  integration informed by Andrew Simper (2013), *Linear Trapezoidal Integrated
  State Variable Filter*, Cytomic.
- Both live 256-frame blocks and stateful offline channel renders share
  `build_voice_kind` and `step_voice` in `crates/song/src/realtime.rs`.
- All controls, envelope curve plots and mini waveform icons were built directly
  with egui primitives. No new dependencies, third-party presets, external synth
  code or recordings were added. Tests cover v5 migration and v6 round trips,
  audible-only choke groups, DAHDSR shaping, synth presets and filter modes,
  slides/triplets/per-note pan, live-to-offline parity and Instrument UI state.

## Deep 128-note zoomable Piano Roll UI

RFC 0007 part 2 replaces the temporary 24-row Piano Roll step grid with a full
128-note (`0..=127`) 2D scrollable and zoomable canvas
(`crates/desktop/src/ui/pianoroll.rs`) built directly with egui primitives on
top of the existing version 6 JSON schema (no schema change and no new
dependencies). It adds pinned live-synced ruler and piano keys, triplet/sub-step
snap (`Bar`–`1/32T` and `Off`), overlap-safe `Song` note editing helpers
(`place_note`, `delete_notes`, `resize_note_right`, `resize_note_left_from`,
`move_notes_from`, `toggle_notes_slide`, `duplicate_notes`), marquee and Shift
multi-select, ghost notes, vector slide-note icons, and per-note **Velocity**
and **Pan** lanes. All view preferences stay session-only. Tests cover
overlap-safe note edits, boundary clamping, keyboard shortcuts, undo/redo,
ghost/slide rendering, and session-only isolation.

## Routable mixer, parametric EQ and universal automation clips

RFC 0008 upgrades projects to version 7 JSON with decoupled `mixer_tracks`
(buses, acyclic sends via Kahn's topological sort, solo-independent sidechain
trigger sends, piecewise dB faders `0..=125` matching `0..=100` linearly) and
universal tension-curved `auto_clips` targeting channel, synth filter, mixer
track, send, insert slot, and master parameters.

- 7-band Parametric EQ biquad coefficients (`LowCut`, `LowShelf`, `Peak`,
  `HighShelf`, `HighCut`) are informed by Robert Bristow-Johnson (2005),
  *Cookbook formulae for audio EQ biquad filter coefficients*.
- The insert `Filter` (`LowPass`, `BandPass`, `HighPass`) uses linear
  trapezoidal 2-pole State-Variable Filter integration informed by Andrew
  Simper (2013), *Linear Trapezoidal Integrated State Variable Filter*, Cytomic.
- The `Saturator` uses hyperbolic tangent soft clipping with a complementary
  1.2 kHz one-pole tilt filter. Sidechain compression reuses the existing
  stereo-linked peak follower with an external key buffer.
- All mixer routing (`RoutingTable`, `track_bufs`, `sc_bufs`), interactive
  log-frequency EQ plotting, and playlist automation curves were written
  independently with egui primitives and Rust `std`. No new dependencies,
  external DSP libraries, proprietary presets, or recordings were added.
- Tests cover v1–v6 migration, dB fader curves, DAG routing and cycle
  rejection, soloed sidechain ducking, steady-state EQ/Saturator/Filter DSP
  versus analytical response, universal automation curves, `< 1e-4` live-to-
  offline parity, and desktop UI workflows.

## MIDI, audio recording, project bundles and cross-platform CI

RFC 0009 upgrades projects to version 8 JSON with `audio_assets` (up to 180 s
shared `Arc` PCM), straight-grid Playlist `audio_clips`, and `midi_mappings`.

- Standard MIDI 1.0 message parsing/encoding and Format 0/1 SMF file I/O
  (`crates/song/src/midi.rs`) were implemented independently from the public
  *MIDI 1.0 Detailed Specification* and *Standard MIDI Files 1.0* format.
- Real-time cross-platform MIDI device access uses the public
  [`midir` 0.11.2 API](https://docs.rs/midir/0.11.2/midir/) (MIT; uses
  existing `alsa` Apache-2.0/MIT on Linux, `windows`/`parking_lot` on Windows,
  and `coremidi` 0.9.2 MIT on macOS).
- Self-contained `.oxyloops.zip` bundles and stem archives
  (`crates/song/src/bundle.rs`) implement a minimal reader/writer informed by
  the public PKWARE *ZIP File Format Specification (APPNOTE.TXT)* (STORE `0`
  and DEFLATE `8` only), using `flate2` 1.2.0 (MIT OR Apache-2.0) and
  `crc32fast` 1.5.6 (MIT OR Apache-2.0), with strict path validation, CRC-32
  checks, and bounded inflation.
- Newly locked transitive platform crates (`coremidi`, `coremidi-sys`,
  `dlopen2`, `android-build`, `java-locator`, `jni-min-helper`,
  `process_path`, `windows`, `windows-core`) were verified permissive (MIT,
  MIT/Apache-2.0, or MIT OR Apache-2.0).
- Wait-free audio recording (`InputRing`) and crash-recovery autosave
  (`RecoveryStore`) use only Rust `std` atomics/threads and existing `cpal`
  and `tempfile` crates. All UI controls and waveform clip rendering use egui
  primitives and synthetic test inputs.
- Tests cover v7→v8 migration, `AudioClip` trim/GC and live-to-offline parity,
  MIDI/SMF round trips and CC mapping, bundle round trips, zip-slip/CRC
  rejection, stem rendering/ZIP export, live-only metronome click, `InputRing`
  wrap/overflow/finalization, `RecoveryStore`, and desktop UI workflows.

## Out-of-process plugin bridge, beat slicer and WSOLA stretching

RFC 0010 upgrades projects to version 9 JSON with lossless v1–v8 migration,
adding zero new external Rust crate dependencies and preserving
`unsafe_code = "forbid"` across the entire workspace (including
`crates/plugin-worker`).

- Transient beat slicing (`crates/song/src/slicer.rs`) uses RMS energy and
  High-Frequency Content (HFC) onset detection informed by Bello, Daudet,
  Abdallah, Duxbury, Davies & Sandler (2005), *A Tutorial on Onset Detection in
  Music Signals*, IEEE Transactions on Speech and Audio Processing 13(5),
  1035–1047. Zero-crossing snapping, de-click fades, and `VoiceKind::Slice`
  were written independently in safe Rust.
- Pitch-independent time-stretching (`crates/song/src/stretch.rs`) implements
  stereo-linked Waveform Similarity Overlap-Add (WSOLA) informed by Verhelst &
  Roelands (1993), *An Overlap-Add Technique Based on Waveform Similarity
  (WSOLA) for High Quality Time-Scale Modification of Speech*, IEEE ICASSP 1993,
  paired with 4-point Catmull-Rom pitch resampling.
- The `OXYP v1` length-prefixed JSON IPC protocol (`crates/song/src/plugin.rs`)
  and standalone stdio worker (`crates/plugin-worker`) were written
  independently with clean-room built-in FM synth, chorus, bitcrusher, and
  crash-test processors using only Rust `std` and `oxyloops-song`.
- The optional standalone C99 CLAP adapter template
  (`extras/clap-bridge/oxyloops_clap_bridge.c`) targets the public
  MIT-licensed *CLAP 1.2* specification and lives outside the Cargo workspace
  so native C FFI never enters any Rust crate.
- Tests use exclusively synthetic generated audio buffers and cover v8→v9
  migration, transient detection/zero-crossing/dump/live parity, WSOLA
  duration/pitch/live parity, `OXYP v1` framing/dry-input preservation, real
  subprocess crash isolation (exit code `42`), and desktop UI workflows.

## Release packaging and artwork (v0.0.1)

- Original OxyLoops application icons (`packaging/icons/oxyloops.png`,
  `oxyloops-{16..512}.png`, `oxyloops.ico`) were generated programmatically
  with Python Pillow from the project's own `#101116` / `#1B1D25` / `#30333F`
  palette and six-bar `#C2F77F` waveform mark (`[4, 9, 14, 6, 11, 4]` from
  `web/index.html` and `crates/desktop/src/ui.rs`). No third-party icon assets
  were used.
- OxyLoops is dual-licensed `MIT OR Apache-2.0` (`LICENSE-MIT`,
  `LICENSE-APACHE`), matching `OxyBrush`, `OxyBrush-Beta`, and `OxyStudio`.
- `LICENSE-FONTS` reproduces the verbatim license notices for the fonts bundled
  by `eframe 0.31.1` / `epaint_default_fonts 0.31.1` (`Hack-Regular`,
  `Ubuntu-Light`, `NotoEmoji-Regular`, and `emoji-icon-font`).
- Release packaging (`packaging/` and `.github/workflows/release.yml`) adapts
  the suite's existing Inno Setup, universal macOS DMG, portable Linux tarball,
  Flatpak, and SHA-256 verification flow with no new Rust dependencies.


