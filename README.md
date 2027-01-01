# OxyLoops

OxyLoops is a clean-room digital audio workstation project. The native Rust
prototype lets you play local samples, build beats and chords, arrange linked
patterns, mix eight lanes and export a stereo loop. The original browser sequencer remains available.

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
   version 4 JSON file. **Open** reads v1 browser and v2–v3 desktop files. The
   browser only reads version 1. Use a fresh filename for each save or export.
   There is no autosave. **Export song WAV** renders all active bars as
   48 kHz 16-bit stereo, even while auditioning a pattern.

## Sample library

In **Library**, choose a folder or drop one onto the window. You can also
run `cargo run --release -- --library /path/to/samples`. OxyLoops searches
the folder and its subfolders for WAV files. The scan skips nested symbolic
links and stops after 50,000 directory entries. Use **Refresh** after adding
files, or choose a smaller folder if the browser reports a scan limit.

- Search by filename or folder. Star a file to include it in **Favorites**.
  Folder choice and favorites last for the current session.
- Select a file or use the up/down keys outside the search field. The
  waveform, duration, sample rate and channels describe the original file.
  With transport stopped, use **Preview** or turn on **Auto-preview**.
  Previews bypass all mixer processing and leave the project unchanged.
- Choose **Destination**, then **Load into** to replace that instrument's
  source and open the sampler. This keeps the existing patterns, tuning and
  mixer settings. Undo restores the prior source. A WAV that fails decoding
  cannot be loaded.

## Sampler

Select a lane in **Sampler**, then drop a WAV onto the window or choose
**Import WAV**. A dot marks each lane that has a recording. The new voice
uses that lane's notes and linked clips. In **Arrange**, click **Edit WAV** on
a sampled lane to return to its controls.

- Drag near either waveform boundary or type source frame numbers. The In
  frame is included and the Out frame is excluded. The overview combines
  both channels and stays in source order even when **Reverse** is active.
- Set fades in playback milliseconds and tune in semitones. Changing pitch
  also changes speed. Stop transport to **Audition region** independently
  of the mixer. **Reset region** clears trim, reverse and fades. **Restore
  synth** removes the imported sound from that lane.
- Drum steps play the selected region as one-shots. Bass and Keys pitch the
  sample up from the lowest key and cut playback at the end of each note.
- Use mono or stereo WAV up to 10 seconds and 12 MiB, at 8–96 kHz. Supported
  inputs are PCM 8/16/24/32-bit and 32-bit float. Imported audio is stored at
  the source rate in 16-bit PCM. The source file stays unchanged.

**Before sharing a project**, remember that version 4 embeds the entire
recording, including audio outside the trimmed region. You can move the
original WAV after saving. Projects are limited to 48 MiB.

## Mixer

Drag the eight colored faders or type percentages. Double-click a fader to
reset it. Level, pan, mute and solo are shared with **Arrange**. The master
fader adjusts final playback and export after the mix's soft limiter. The
stereo meters show post-fader peaks from 1,024-frame windows during playback.
A lane can exceed 0 dBFS before limiting.

### Insert effects

Select any channel heading, including **Master**, then click an effect to
append it. Each chain holds up to eight inserts. Audio passes through the list
from top to bottom. Select a row to edit its parameters. Use **Up** and
**Down** to reorder, uncheck a row to bypass one insert, or use **Bypass all**
to compare the chain with the dry signal. **Reset** restores the selected
effect's defaults. **×** removes it. Changes can be undone.

| Effect | Controls |
| --- | --- |
| EQ | Boost or cut low, mid and high bands by up to 18 dB. Crossovers are 220 Hz and 3.2 kHz. |
| Compressor | Linked stereo peak detection with threshold, ratio, attack, release and makeup gain. |
| Reverb | Set decay time, high-frequency damping and wet percentage. |
| Delay | Set the time in sixteenth notes at project tempo or turn off sync for milliseconds. Adjust feedback and wet percentage. |

Lane inserts precede level, automation and pan. Master inserts process the
combined signal before the limiter and master fader. Song and pattern playback
use the same processing as WAV export. Echoes and reverb wrap across the loop
boundary, so exporting a song preserves its exact bar count. Version 4 stores
insert order, settings and bypass state. Earlier projects start with empty chains.

This prototype processes live playback and edits in 256-frame blocks at
48 kHz directly inside a wait-free audio callback, preserving active effect
tails across live parameter tweaks. Instrument lanes remain fixed. Live
recording, external plugins and MIDI devices are future work.

## Audio settings and typing keyboard

Open **Audio** in the top bar (or click the CPU readout in the bottom-right
status bar) to choose an output device, pick a buffer size (`Auto`, `128`,
`256`, `512`, `1024`, or `2048` frames) and inspect live sample rate, channel
count, callback count, DSP CPU load and xruns. CPU % measures time spent inside
the audio callback, separate from OS or hardware output latency. Device and
buffer choices stay local to the session and are never saved in project files.

With **Keys** enabled in the transport bar (outside text fields and modals),
you can play the selected instrument live while stopped or during playback:

- **Bass & Keys**: lower octave `Z S X D C V G B H N J M`, upper octave
  `Q 2 W 3 E R 5 T 6 Y 7 U`.
- **Drums (Kick–Low tom)**: `Z X C V B N`.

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

See the [roadmap](docs/ROADMAP.md), [native arranger](docs/rfcs/0002-native-arranger.md), [sampler and mixer](docs/rfcs/0003-sampler-mixer.md),
[library and effects](docs/rfcs/0004-library-effects.md), [real-time engine](docs/rfcs/0005-realtime-engine.md) and [contribution guide](CONTRIBUTING.md).
