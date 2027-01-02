# Changelog

All notable changes to OxyLoops are documented here.

## 0.0.1

- First packaged release under dual `MIT OR Apache-2.0` licensing with bundled font notices (`LICENSE-FONTS`), original OxyLoops app icons, `--version` / `-V` flags, Windows GUI subsystem builds, Inno Setup installer and portable ZIP, universal ad-hoc signed macOS DMG, Linux portable tarball and Flatpak bundle, standalone browser HTML, and `SHA256SUMS.txt` checksums.
- Version 9 project schema with lossless v1–v8 migration, `OXYP v1` out-of-process plugin bridge (`oxyloops-plugin-worker` with built-in FM synth, chorus, bitcrusher, and optional external C99 CLAP 1.2 adapter template), transient beat slicer, and pitch-independent WSOLA time-stretching / pitch shifting (RFC 0010).
- Version 8 long waveform audio clips (up to 180 s), MIDI 1.0 device I/O & CC learn, Format 0/1 `.mid` import/export, wait-free audio recording (`InputRing`), live-only metronome click, sandboxed `.oxyloops.zip` project bundles, mixer stem export, crash-recovery autosave, and cross-platform CI (RFC 0009).
- Version 7 decoupled routable mixer tracks (`1–32`), DAG sends, solo-independent sidechain compression, piecewise dB faders, 7-band RBJ parametric EQ, Saturator, SVF Filter, and universal tension-curved automation clips (RFC 0008).
- Version 6 dynamic channel rack, variable-length multi-channel patterns, freeform zoomable playlist, docked sample browser, choke groups, DAHDSR envelopes, clean-room 3-Osc PolyBLEP/SVF synth, and 128-note zoomable Piano Roll (RFC 0006–0007).
- Real-time 256-frame block engine (`LiveEngine`), wait-free CPAL callback, audio device/buffer settings, live DSP CPU/xrun diagnostics, typing-keyboard playing, local WAV library, and ordered insert chains (RFC 0001–0005).
