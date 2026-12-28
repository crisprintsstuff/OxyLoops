# OxyLoops

OxyLoops is a clean-room digital audio workstation project. Its first playable
prototype is a one-bar percussion sequencer with a headless Rust engine and an
offline browser interface.

## Try it

Open the built `dist/OxyLoops.html` in a desktop browser with WebAssembly,
Web Audio and Web Workers enabled. The file includes the engine. You can move
it to another folder and run it without a server.

1. Click an instrument name to audition it. Click squares to place or remove hits.
2. Press Space to play or pause. Stop rewinds. Adjust tempo or swing while listening.
3. Use the colored level sliders, M for mute and S for solo. Mute takes priority.
4. Select a row and adjust its pitch and decay. Drag in the velocity editor to
   set a hit's strength. Zero removes the hit. The arrow keys, Home and End
   also work on a focused velocity bar.
5. Undo with Ctrl/Cmd+Z. Add Shift to redo. The last 100 edits are kept in memory.
6. **Save project** downloads editable JSON. **Open** restores it. Save before
   closing, as there is no autosave yet. **Export WAV** renders one repeating
   bar at 48 kHz in 16-bit mono with the current mix.

The initial project is silent. Export becomes available when a hit is audible.
The interface targets desktop widths. Small screens may need horizontal scrolling.

## Build

Use Rust 1.94.0 via rustup, Python 3.10+ and the matching wasm-bindgen CLI.
Run these commands from the repository root.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.114 --locked
python3 scripts/build.py
```

The first build needs access to the Rust package registry. The app itself makes
no network requests. Only the source is tracked.

See the [roadmap](docs/ROADMAP.md), [design proposal](docs/rfcs/0001-sequencer.md)
and [contribution guide](CONTRIBUTING.md).
