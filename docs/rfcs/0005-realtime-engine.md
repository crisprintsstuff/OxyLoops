# RFC 0005 — Real-time block audio engine, device controls and typing keyboard
Implemented (PR #5)

## Motivation
Whole-song background rendering (`Song::mix`) averages 119–205 ms at 32 bars,
blocks auditioning during playback, prevents smooth live parameter tweaks and
locks the desktop app to the OS default output device and buffer size. Moving to
a streaming block engine unblocks live instruments, routable mixing and longer
arrangements while keeping the audio callback allocation-free in safe Rust.

## Proposal
Add a device-free, zero-allocation block renderer
(`oxyloops_song::realtime::LiveEngine`, 256-frame internal blocks at 48 kHz)
sharing the same drum, tone, sample and insert DSP math as offline WAV export.
Run `LiveEngine` directly inside the CPAL output callback using safe, wait-free
primitives: an `AtomicU64` single-producer/single-consumer command ring for
transport and live notes, a three-state `AtomicU8` double-buffered mailbox so a
worker pre-allocates replacement `Song` snapshots and effect buffers and drops
old ones off the callback thread, and `AtomicU32`/`AtomicU64` telemetry for peak
meters, playhead, callback CPU load and xruns.

Preserve active delay, reverb, EQ and compressor state across parameter edits
to keep live tweaking click-free, and smooth lane and master gain changes over
~5 ms. Keep raw library and sampler previews dry and independent of mixer
inserts.

Add session-only **Audio settings** (output device picker, buffer size presets
`Auto`, `128`, `256`, `512`, `1024`, `2048`, live CPU/xrun diagnostics and
reconnect) and a **Typing keyboard** toggle (`Z..M` / `Q..U` for two-octave
pitched lanes, `Z X C V B N` for the six drum lanes). Keep the v4 project JSON
schema unchanged so no device names or local preferences enter project files.

## Tradeoffs and open questions
Internal DSP remains fixed at 48 kHz with linear resampling to non-48 kHz
devices. Offline WAV export keeps loop-primed periodic wrapping while live
playback lets tails decay continuously across loop seams. Output device and
buffer choices remain session-only until a separate user-configuration RFC.
Should RFC 0006 prioritize dynamic tracks or variable-length patterns first?
