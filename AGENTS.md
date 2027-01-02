# OxyLoops agent guide

Read CONTRIBUTING.md and docs/CLEAN_ROOM.md first. Keep docs, the roadmap
and relevant tests current. Run the checks in CONTRIBUTING.md before committing.
Use feature branches and leave merging to a maintainer.

- crates/engine owns sample timing, synthesis, mixing and WAV output.
  Keep it safe Rust with no windowing, GPU, browser or audio device dependencies.
- crates/web adapts the engine for WebAssembly. Keep unsafe Rust forbidden
  throughout the workspace. Review dependency licenses before adding packages.
- web/ owns editing, history and Web Audio playback. Keep expensive playback
  work in the worker. Add no network access or telemetry.
- Make project edits undoable. Validate snapshots before replacing the session.
  Retain readers for existing versions when changing the schema. Save to new
  downloads and never overwrite input files in place.
- scripts/build.py generates the standalone app. Edit the source, never dist/.

## Native desktop

- crates/song owns the versioned song, v1 import, timing of linked clips,
  envelopes and stereo rendering. Keep it device-free and window-free.
- crates/desktop owns egui/winit, device playback, undo, file dialogs and
  background jobs. Keep file writes atomic and refuse existing destinations.
  Never block or allocate in the CPAL callback.
- Review RFC 0002. Inspect a fresh native screenshot and run the desktop
  interaction tests with each UI change. Measure DSP work with the render_timing
  example. Document what ran and distinguish simulated from physical devices.

## Sample projects

Read RFC 0003 before editing the sampler or mixer. Keep source audio immutable
and shared across history entries. Preserve support for v1, v2 and v3 files.
Never resolve sample paths from a project. Use generated test inputs and
keep private recordings out of source, test fixtures and screenshots.

## Library and inserts

Read RFC 0004 for the v4 project schema. Only user-selected local directories
belong in the session library. Keep paths out of project documents and scans
off the UI thread. Run insert DSP in the song renderer and keep the callback
allocation-free. Exercise both dry and processed render benchmarks, including
loop boundaries, ordering, bypass and project reloads.

## Real-time block engine

Read RFC 0005 before changing `crates/song/src/realtime.rs` or
`crates/desktop/src/audio.rs`. Keep live block rendering zero-allocation and
keep all buffer allocations and drops off the CPAL callback thread using
wait-free queues/mailboxes. Keep device and buffer choices session-only and out
of project documents. Measure both offline renders and 256-frame live blocks
with `render_timing` (dry and `--effects`).

## Dynamic channel rack and patterns

Read RFC 0006 before changing the v5 schema in `crates/song/src/lib.rs` or
`crates/desktop/src/ui.rs`. Preserve lossless v1–v4 project loading into v5
JSON. Keep `LiveEngine` voice rebinding keyed by stable `channel.id` so
reordering or deleting channels never reads stale sample bounds or drops
buffers on the CPAL callback. Keep Step sequencer and Piano roll usable on
every channel. Keep freeform playlist clip operations clamped with
`clamp_loop_range` and phase-preserving `trim_clip_left_from` /
`split_clip_by_channel`, and keep docked sample browser folder paths, zoom,
snap and selection strictly session-only (outside project JSON).

## Instrument DSP and v6 projects

Read RFC 0007 before changing `crates/song/src/synth.rs`, v6 note timing or
the **Instrument** view (`crates/desktop/src/ui/sampler.rs`, `ui/synth.rs`).
Preserve lossless v1–v5 migration into version 6 JSON (`192` ticks/bar, MIDI
pitches `0..=127`, per-note `pan` and `slide`). Emit choke events only from
audible non-slide triggers, keep DAHDSR and 3-Osc Synth voice DSP shared via
`build_voice_kind` / `step_voice` between `LiveEngine` and
`render_channel_offline` for parity, and keep the CPAL callback
allocation-free. Benchmark `render_timing` dry, `--effects` and `--synth`.
Keep Piano Roll note edits routed through the overlap-safe `Song` helpers
(`place_note`, `move_notes_from`, `resize_note_*`, `toggle_notes_slide`,
`delete_notes`, `duplicate_notes`), and keep Piano Roll snap, zoom, ghost,
lane and selection state strictly session-only (outside project JSON).

## Routable mixer, EQ and automation (v7)

Read RFC 0008 before changing `mixer_tracks`, sends, `auto_clips`,
`crates/song/src/effects.rs`, or `crates/desktop/src/ui/{mixer,rack,playlist}.rs`.
Preserve lossless v1–v6 migration into version 7 JSON (`mixer_tracks` own
inserts, level, pan, mute, solo, `to_master`, and acyclic `sends`; `channels`
default to `level: 100` and route via `mixer_track`). Keep `LiveEngine`
topological routing and automation flags precomputed in `RoutingTable` off the
audio thread, keep `track_bufs` / `sc_bufs` pre-allocated with zero callback
allocations or drops, keep sidechain sends active when `!trk.mute && trk.level > 0`
even while another track is soloed, and keep automation quantized to `BLOCK = 256`
frames for live-to-offline parity (`< 1e-4`). Benchmark `render_timing` dry,
`--effects`, `--synth` and `--mixer`. Keep `selected_auto_clip`, `auto_drag` and
`eq_band` strictly session-only (outside project JSON).

## MIDI, audio recording, bundles and CI (v8)

Read RFC 0009 before changing `crates/song/src/{midi,bundle,sample}.rs`,
`crates/desktop/src/{midi,recovery,audio}.rs`, `ui/settings.rs`, or
`.github/workflows/ci.yml`. Preserve lossless v1–v7 migration into version 8
JSON (`audio_assets`, `audio_clips`, `midi_mappings`). Keep `AudioClip`
rendering shared via `audio_clip_frame` on the straight grid (`swing = 0`),
keep `InputRing` capture lock-free/zero-allocation in the CPAL input callback,
keep the metronome click live-only (excluded from offline renders/meters),
and keep ZIP bundle extraction strictly sandboxed (no host paths, no `..`,
CRC-32 verified, bounded inflate). Never overwrite existing files during stem
or MIDI export. Keep MIDI ports, channel filter, Thru, quantize, recording arm
and audio-clip UI selection strictly session-only (outside project JSON).
Benchmark `render_timing` dry, `--effects`, `--synth`, `--mixer` and
`--audio-clips`.

## Out-of-process plugins, beat slicer and WSOLA stretch (v9)

Read RFC 0010 before changing `crates/song/src/{plugin,slicer,stretch}.rs`,
`crates/plugin-worker/`, `extras/clap-bridge/`, `crates/desktop/src/plugin_host.rs`,
or `crates/desktop/src/ui/{slicer,plugin,settings}.rs`. Preserve lossless v1–v8
migration into version 9 JSON (`Generator::Plugin`, `Effect::Plugin`,
`Channel::slicer`, `AudioClip::stretch_mode`/`stretch_ratio`/`pitch_semitones`,
`ChannelPluginParam`, `InsertPluginParam`). Keep `unsafe_code = "forbid"` in
every workspace crate including `crates/plugin-worker` (keep C FFI strictly in
`extras/clap-bridge/` outside Cargo). Keep `PluginRtBridge::exchange_block`
lock-free/zero-allocation and capture dry input before writing wet output. Keep
WSOLA pre-stretching off the audio thread via `UpdatePreparer`'s bounded
32-entry cache, and keep `slicer_mode`, `selected_slice`, `slice_drag`,
`settings_tab`, plugin scan directories, and external bridge helper paths
strictly session-only (outside project JSON). Benchmark `render_timing` dry,
`--effects`, `--synth`, `--mixer`, `--audio-clips`, `--slicer` and `--stretch`.


