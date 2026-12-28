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
