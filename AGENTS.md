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
