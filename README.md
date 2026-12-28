# OxyLoops

OxyLoops is a clean-room digital audio workstation project. The native Rust
prototype lets you build beats and chords, arrange linked patterns, draw volume
fades and export a stereo loop. The original browser sequencer remains available.

## Build and run the desktop app

Install Rust with rustup. This workspace pins 1.94.0. On Debian or Ubuntu
install a linker, pkg-config and ALSA development files
(`build-essential pkg-config libasound2-dev`). Use an X11 or Wayland session
with OpenGL support. The Linux file picker uses an XDG desktop portal.
The first build downloads dependencies.

```sh
cargo run --release
cargo run --release -- my-project.json
```

The executable is `target/release/oxyloops` on Linux. The app uses the default
audio output. If unavailable you can still edit and export. Only Linux x86-64
has been exercised so far.

## Make a song

1. The project starts silent with bank A placed in bar 1 on each lane. Click
   drum pads to toggle hits. Select Bass or Keys for a two-octave piano roll.
   Use **Focus editor** for more room. Click an instrument or key to audition
   while stopped. Set Length in sixteenth notes before adding pitched notes.
   Click an occupied note to remove it. The velocity strip edits all notes
   starting at that step in the selected lane.
2. **Space** plays or pauses. **Stop** rewinds. Click a bar number to seek.
   Drag numeric fields or click to type. **Pattern** loops the current bank
   across all instruments. **Song** loops the arrangement.
3. Choose A–D. **Duplicate** copies the selected instrument's phrase into
   an unused bank. Click an empty bar to place it. Every instance of that
   lane and letter shares edits. Click an existing clip to select it or
   Shift-click to replace. Drag within a lane to move, Shift-drag to copy
   and right-click to erase. Placing a clip extends the song. Use Prev/Next
   to page through 32 bars. Reducing Bars retains the hidden clips.
4. Set level and pan per lane. Mute overrides solo. **Volume automation**
   edits the selected instrument in Song mode. Drag near a bar boundary to
   set a percentage of the lane level. The line interpolates between points.
5. Undo with Ctrl/Cmd+Z and redo with Shift added. **Save as** creates a new
   version 2 JSON file. **Open** also reads version 1 browser projects. The
   browser only reads version 1. Use a fresh filename for each save or export.
   There is no autosave. **Export song WAV** renders all active bars as
   48 kHz 16-bit stereo, even while auditioning a pattern.

This prototype renders edits on a worker thread. Long projects can take
longer to update during playback. Instrument lanes are fixed. Recorded audio,
sample import, external plugins and MIDI devices are future work.

## Browser prototype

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

### Build the browser version

Use Rust 1.94.0 via rustup, Python 3.10+ and the matching wasm-bindgen CLI.
Run these commands from the repository root.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.114 --locked
python3 scripts/build.py
```

The first build needs access to the Rust package registry. The app itself makes
no network requests. Only the source is tracked.

See the [roadmap](docs/ROADMAP.md), [native design proposal](docs/rfcs/0002-native-arranger.md)
and [contribution guide](CONTRIBUTING.md).
