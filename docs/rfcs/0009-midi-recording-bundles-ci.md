# RFC 0009 — MIDI, audio recording, project bundles and cross-platform CI
Implemented (PR #11)

## Motivation
Through version 7, OxyLoops supports live keyboard playing, short embedded WAV
samples (<= 10 s), and single-file JSON saves/exports, but lacks hardware MIDI
I/O, Standard MIDI File (`.mid`) exchange, live audio input recording, long
waveform audio clips on the Playlist, self-contained ZIP project bundles,
per-track stem export, crash-recovery autosave, and cross-platform CI. Adding
these capabilities moves OxyLoops closer to daily studio usability while
preserving `unsafe_code = "forbid"`, zero callback allocations, strict path
isolation, and lossless v1–v7 project migration.

## Proposal
Introduce the **version 8 JSON** schema (`crates/song/src/lib.rs`) alongside
three focused modules and cross-platform GitHub Actions CI:

1. **Dependencies (permissively licensed)**
   - `crates/song`: `flate2 = "1.2"` (`MIT OR Apache-2.0`) and
     `crc32fast = "1.5"` (`MIT OR Apache-2.0`) for PKWARE ZIP archives.
   - `crates/desktop`: `midir = "0.11"` (`MIT`) for real-time MIDI I/O (macOS
     uses `coremidi` `MIT`, Linux uses existing `alsa`, Windows uses existing
     `windows` + `parking_lot`).

2. **Long audio assets & Playlist audio clips (`v8` schema)**
   - `AudioAsset` (`crates/song/src/sample.rs`, up to `MAX_AUDIO_SECS = 180` s,
     shared `Arc` PCM with up to 4096 peak overview bins, 16-bit WAV round-trip).
   - `AudioClip` (`MAX_AUDIO_ASSETS = 32`, `MAX_AUDIO_CLIPS = 128`) placed on
     Playlist tracks in straight-grid ticks (`swing = 0`), routed to any
     `mixer_track` before inserts/faders/pan/sends/meters, with phase-preserving
     left-edge trim (`trim_audio_clip_left_from`) and automatic asset GC on delete.
   - Shared `audio_clip_frame` guarantees live-to-offline parity (`< 1e-4`).

3. **MIDI 1.0 codec, SMF I/O, live MIDI & CC learn (`crates/song/src/midi.rs`, `crates/desktop/src/midi.rs`)**
   - Clean-room MIDI 1.0 message parser/encoder (`NoteOn` vel=0 normalized to
     `NoteOff`, `ControlChange`, `PitchBend`, realtime `Clock`/`Start`/`Continue`/`Stop`).
   - Format 0 & 1 Standard MIDI File reader/writer (`SMF_PPQN = 48` matching
     `TICKS_PER_BAR = 192`), clamping pitches `0..=127` / velocity `1..=100` and
     rejecting SMPTE timecode cleanly.
   - Project-stored `midi_mappings: Vec<MidiCcMapping>` (`MAX_MIDI_MAPPINGS = 64`)
     applying normalized targets via `Song::apply_normalized_target`.
   - Session-only `MidiConfig` (ports, Omni/channel filter, Thru, Quantize rec)
     kept strictly outside project JSON.

4. **Wait-free audio input recording & live metronome**
   - `InputRing` (`REC_RING_CAP = 131_072` fixed `Box<[AtomicU32]>`) allocated
     once off the audio thread; CPAL input callback (`F32`/`I16`/`U16`/`I32`)
     pushes samples with zero allocations and zero locks while tracking peaks
     and dropped counts.
   - Background worker drains captured audio up to `MAX_AUDIO_SECS` into an
     `AudioAsset` + Playlist `AudioClip` on Stop/Pause.
   - `Command::SetMetronome(bool)` (tag `11`) triggers a live-only decaying sine
     click (`1200 Hz` downbeat, `800 Hz` beats 2–4) after master limiting and
     meters; offline exports never include the click.

5. **PKWARE ZIP project bundles & stem export (`crates/song/src/bundle.rs`)**
   - Self-contained `.oxyloops.zip` (`oxyloops-bundle-v1`): `project.json`
     (DEFLATE, stripped of inline base64 audio) plus `audio/ch-*.wav` and
     `audio/asset-*.wav` (STORE). `Song::load_any` auto-detects `PK\x03\x04`.
   - Strict security checks: UTF-8 non-empty relative paths (rejecting `..`,
     leading `/`/`\`, `\`, `:`, NUL, duplicates), `Read::take(entry_cap + 1)`
     anti-zip-bomb caps (`128` entries, `64 MiB`/entry, `256 MiB` total), and
     CRC-32 verification on every entry. Never reads host filesystem paths.
   - `Song::render_stems(true)` exports post-insert, post-fader audible mixer
     tracks plus `00-master.wav` to either a single `.zip` or an empty folder
     using atomic `write_new` (refusing any existing destination).

6. **Autosave & crash recovery (`crates/desktop/src/recovery.rs`)**
   - Atomic background `.oxyloops.zip` + `recovery.meta.json` snapshot every
     30 s after edits (disabled in `--screenshot` capture mode).
   - Startup modal offers **Recover unsaved session**, **Discard recovery**, or
     **Keep for later**; clean exit / discard-and-close clears the store.

7. **Cross-platform CI (`.github/workflows/ci.yml`)**
   - `fmt-clippy` (`ubuntu-latest`): `cargo fmt --all --check` and
     `cargo clippy --workspace --all-targets -- -D warnings`.
   - `test` (`ubuntu-latest`, `windows-latest`, `macos-latest` on `macos-15-intel`
     plus an `aarch64-apple-darwin` cross-build):
     `cargo test --workspace --locked` and `cargo build --release --locked -p oxyloops-desktop`.
   - `web` (`ubuntu-latest`): installs cached `wasm-bindgen-cli 0.2.114`, then
     runs `scripts/build.py` + `scripts/test_web.py`.
   - `headless-desktop` (`ubuntu-latest`): `render_timing` (`dry`, `--mixer`,
     `--audio-clips`) + Xvfb `1440×960` screenshot artifact with software OpenGL
     (`libxkbcommon-x11-0` + Mesa).

## Physical Device Listening & Hardware QA Checklist

Maintainer verification required before tagging `v0.0.1`:
- [ ] Play back multi-bar Song & Pattern loops on physical speakers/headphones
      (confirm no clicks/pops, verify live metronome click vs offline WAV export).
- [ ] Test audio buffer sizes `128`, `256`, `512`, `1024`, `2048` on real
      Windows (WASAPI), macOS (CoreAudio), and Linux (PipeWire/ALSA) outputs.
- [ ] Record a live microphone / line-in take via **Rec (Audio)** + **Play**,
      verify waveform alignment, peak meter response, and zero unexpected drops.
- [ ] Connect a physical USB MIDI keyboard/controller: verify Note On/Off,
      velocity scaling, MIDI Thru, channel filtering, quantized note recording,
      and **+ Learn CC** binding save/reload.
- [ ] Save and re-open `.oxyloops.zip` bundles after moving/deleting original
      WAVs, verify exported stem WAVs align sample-accurately in an external DAW,
      and verify crash recovery prompt after terminating an unsaved session.

## Open Questions
- Should future releases stream audio assets > 180 s directly from disk (with
  explicit user directory permission) instead of keeping PCM resident in `Arc`?
- Should MIDI clock output (`0xF8`/`0xFA`/`0xFC`) sync external hardware drum
  machines in a follow-up RFC?
- Should per-take latency compensation (manual ms offset) be added after
  gathering physical round-trip recording measurements?
