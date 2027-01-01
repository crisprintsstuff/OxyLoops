# OxyLoops roadmap

Last updated 2027-01-01. Freeform zoomable playlist and docked sample browser merged (PR #7). Instrument view, v6 projects, choke groups, DAHDSR envelopes and 3-Osc Synth (RFC 0007 part 1) under review.

## Usable today

- [x] Browser percussion sequencer with project snapshots and mono WAV export
- [x] Native egui application, CPAL playback and stereo WAV export
- [x] Eight instrument lanes with four linked banks and up to 32 bars
- [x] Clip editing, step grid, two polyphonic piano rolls and pattern audition
- [x] Level, pan, mute, solo and linear song volume automation
- [x] Undo and redo, safe new-file saves and browser project import
- [x] Short WAV import, trim, reverse, edge fades and embedded v3 projects
- [x] Dedicated eight-lane mixer, stereo meters and master output
- [x] Local WAV search, favorites, dry preview and lane assignment
- [x] Reorderable lane and master inserts with EQ, compressor, reverb and delay
- [x] Version 4 projects with bypass state and migration from v1–v3
- [x] Real-time 256-frame block engine, wait-free CPAL callback, audio device/buffer settings, live CPU/xrun diagnostics and typing-keyboard playing
- [x] Dynamic channel rack (up to 32 channels), unified variable-length patterns (up to 16 bars), Step/Piano Roll on any channel, and v5 JSON with v1–v4 migration
- [x] Freeform zoomable playlist (sub-bar snap, clip trim/tile/mute, Make unique, Split by channel, loop-range ruler brackets) and docked sample browser sidebar
- [x] Version 6 projects (`192` ticks/bar, MIDI `0..=127`, per-note pan/slide, v1–v5 migration), choke groups, DAHDSR sampler/synth envelopes, clean-room 3-osc PolyBLEP/SVF synth and **Instrument** view
- [x] Engine, document, interaction, screenshot and virtual output checks

## Remaining work

- [ ] **RFC 0007 part 2 — Deep 128-note zoomable Piano Roll UI**: Full 128-note zoomable piano roll (triplets, drag-resize, multi-select, ghost notes, slide-note editing, per-note velocity/pan lanes) on top of the v6 schema
- [ ] **RFC 0008 — Routable mixer, parametric EQ & universal automation clips**: Decoupled mixer tracks with buses, sends, sidechain and dB faders, 7-band parametric EQ plus saturation/filter FX, and arbitrary-target automation clips
- [ ] **RFC 0009 — MIDI, audio recording, project bundles & cross-platform CI**: MIDI I/O, live audio recording, long audio tracks, zipped project bundles, stem export, autosave/recovery, physical device listening, and Windows/macOS CI
- [ ] **RFC 0010 — Out-of-process plugin hosting & beat slicing**: CLAP/VST3 plugin bridge keeping `unsafe_code = "forbid"` in the workspace, transient beat slicing, and pitch-independent time-stretching

Third-party project compatibility would need a separate clean-room proposal.
