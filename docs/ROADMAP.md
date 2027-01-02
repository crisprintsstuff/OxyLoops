# OxyLoops roadmap

Last updated 2027-01-01. MIDI I/O, audio recording, long audio clips, ZIP project bundles, stem export, autosave/recovery and cross-platform CI merged (PR #11). Out-of-process plugin bridge, beat slicer and WSOLA time-stretching (RFC 0010) under review.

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
- [x] Real-time 256-frame block engine, wait-free CPAL callback, audio device/buffer settings, live CPU/xrun diagnostics and typing-keyboard playing
- [x] Dynamic channel rack (up to 32 channels), unified variable-length patterns (up to 16 bars), Step/Piano Roll on any channel, and v5 JSON with v1–v4 migration
- [x] Freeform zoomable playlist (sub-bar snap, clip trim/tile/mute, Make unique, Split by channel, loop-range ruler brackets) and docked sample browser sidebar
- [x] Version 6 projects (`192` ticks/bar, MIDI `0..=127`, per-note pan/slide, v1–v5 migration), choke groups, DAHDSR sampler/synth envelopes, clean-room 3-osc PolyBLEP/SVF synth and **Instrument** view
- [x] Deep 128-note zoomable Piano Roll UI (triplet/sub-step snap, drag-resize, marquee multi-select, move/copy-drag, ghost notes, slide-note drawing/toggle, per-note Velocity and Pan lanes)
- [x] Version 7 projects with decoupled routable mixer tracks (`1..=32`, DAG buses, sends, solo-independent sidechain triggers, piecewise dB faders `0..=125`), 7-band RBJ parametric EQ, Saturator, SVF Filter, sidechain Compressor, and universal tension-curved automation clips
- [x] Version 8 projects with long waveform audio clips (up to 180 s), MIDI 1.0 device I/O & CC learn, Format 0/1 `.mid` import/export, wait-free audio input recording, live-only metronome click, `.oxyloops.zip` project bundles, mixer stem export, crash-recovery autosave, and cross-platform CI
- [x] Version 9 projects with `OXYP v1` out-of-process plugin bridge (`oxyloops-plugin-worker`, built-in FM synth/chorus/bitcrusher, optional external C99 CLAP 1.2 adapter template), transient beat slicer, and pitch-independent WSOLA time-stretching / pitch shifting
- [x] Engine, document, interaction, screenshot and virtual output checks

## Remaining work

- [ ] **RFC 0009 physical QA**: Maintainer hardware listening, microphone recording, physical USB MIDI controller, and Windows/macOS interactive dialog verification (checklist in `docs/rfcs/0009-midi-recording-bundles-ci.md`)
- [ ] **RFC 0010 physical / external-plugin QA**: WSOLA & beat-slicer listening tests, compiling/testing `extras/clap-bridge/` against real third-party CLAP 1.2 plugins, and interactive OS plugin folder/helper dialogs (checklist in `docs/rfcs/0010-plugin-bridge-slicer-stretch.md`)
- [ ] **`v0.0.1` release PR**: Add suite-matching Apache-2.0 license, set workspace version `0.0.1`, add release notes/workflow matching `OxyBrush`/`OxyBrush-Beta`/`OxyStudio`

Third-party project compatibility would need a separate clean-room proposal.
