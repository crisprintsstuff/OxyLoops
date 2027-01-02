# OxyLoops

OxyLoops is a clean-room digital audio workstation project. The native Rust
prototype lets you play local samples, build beats and chords on a dynamic
channel rack with variable-length multi-channel patterns, mix channels with
ordered inserts and export a stereo loop. The original browser sequencer remains available.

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

1. Projects start with eight starter channels (Kick–Low tom, Bass and Keys),
   one 1-bar pattern (**Pattern 1**) placed in bar 1 on **Track 1**. Use
   **+ Channel**, **Dup**, **Up**, **Down** and **Del** to manage up to 32
   channels. Switch between **Step sequencer** and **Piano roll** on any
   channel (including drums and samplers). Use **Focus editor** (or launch
   with `cargo run --release -- --pianoroll`) for a taller canvas. Click a
   channel name or piano key to audition live. In the 128-note **Piano roll**,
   choose **Snap** (`Bar`–`1/32T` triplets or `Off`), set note **Len** in ticks
   (`12` = 1/16, `16` = 1/8T, `48` = beat), zoom horizontally/vertically with
   `-` / `+` (or Ctrl/Cmd+scroll and Alt+scroll), toggle **Ghosts** and **Draw
   slide**, click empty space to add a note, right-click to delete,
   double-click to toggle slide, drag edges to resize, drag empty space to
   box-select, Shift-drag to copy, use Arrow keys to transpose/nudge
   (`Shift+Up/Down` by octave), `Ctrl/Cmd+A` to select all, and switch between
   per-note **Velocity** and **Pan** lanes (`--pianoroll pan`).
2. **Space** plays or pauses. **Stop** rewinds. Click a bar number to seek.
   Drag numeric fields or click to type. **Pattern** loops the active pattern
   across all channels. **Song** loops the arrangement.
3. Use the pattern dropdown, **+ Pat**, **Clone**, **Split**, **×**, inline
   pattern name and **Bars** (`1–16`) to build variable-length multi-channel
   patterns. Multi-bar patterns scroll horizontally with bar dividers. In the
   freeform **Arrangement** timeline, choose **Snap** (`Bar`, `Beat`, `1/16`)
   and adjust **Zoom** with `-` / `+` or Ctrl/Cmd+scroll. Click an empty lane
   to place the active pattern, click a clip to select it, drag to move
   (Shift-drag copies), drag left/right edges to trim or tile with preserved
   phase, Alt-click to mute, Shift-click to replace, press Delete to remove,
   or right-click for **Make unique**, **Split by channel**, mute, replace,
   duplicate and delete. Drag on the bar ruler (or click **Loop**) to set a
   loop range with brackets; double-click or right-click the ruler to clear it.
   Use **+ Track** to add up to 32 playlist tracks. **Bars** grows up to 256.
4. Set level and pan per channel. Mute overrides solo. **Vol auto**
   edits the selected channel in Song mode directly beneath the playlist at
   matching zoom and scroll. Drag near a bar boundary to set a percentage of
   the channel level. The line interpolates between points.
5. Undo with Ctrl/Cmd+Z and redo with Shift added. **Save** writes either a
   version 9 JSON file (out-of-process plugin specs, beat slicer markers, WSOLA
   stretch/pitch settings, long `audio_assets`/`audio_clips`, `midi_mappings`,
   routable `mixer_tracks`, sends/sidechain, dB faders, 7-band parametric EQ,
   universal `auto_clips`, `192` ticks/bar, MIDI `0..=127`, per-note pan/slide,
   choke groups, DAHDSR envelopes and 3-Osc Synth patches) or a self-contained
   **`.oxyloops.zip` project bundle** (WAV entries + base64-free `project.json`).
   **Open…** reads v1 browser files, v2–v8 desktop JSON, and `.oxyloops.zip`
   bundles. The browser only reads version 1. Use a fresh filename for each save
   or export. Background **autosave** writes a private crash-recovery bundle
   every 30 s after edits (cleared on save or clean exit). **Export** renders
   all active bars to **Master WAV**, **Mixer Stems (.zip)**, **Mixer Stems
   (folder)**, or a **MIDI file (.mid)** without overwriting existing files.

## Sample library

Click **Browser** (or press **F8**) to toggle the docked left sample browser
sidebar alongside **Arrange**, **Instrument** and **Mixer** (launch directly
with `cargo run --release -- --browser /path/to/samples`), or switch to
full-screen **Library** (`--library /path/to/samples`). Choose a folder or drop
one onto the window. OxyLoops searches the folder and its subfolders for WAV
files. The scan skips nested symbolic links and stops after 50,000 directory
entries. Use **Refresh** / **Reload** after adding files, or choose a smaller
folder if the browser reports a scan limit.

- Search by filename or folder. Star a file to include it in **Favorites**.
  Folder choice and favorites last for the current session.
- In the sidebar, click to select/preview, double-click (or use **Load ->**) to
  load into the selected channel without leaving your view, or click **+ Chan**
  to append a new sampler channel.
- Select a file or use the up/down keys outside the search field. The
  waveform, duration, sample rate and channels describe the original file.
  With transport stopped, use **Preview** or turn on **Auto-preview**.
  Previews bypass all mixer processing and leave the project unchanged.
- Choose **Destination**, then **Load into** to replace that channel's
  source, or click **New channel** to append a new sampler channel. Both open
  **Instrument** and support undo. A WAV that fails decoding cannot be loaded.

## Instrument (Sampler, DAHDSR, Choke groups & 3-Osc Synth)

Open **Instrument** (CLI `--sampler` or `--synth`) to shape any channel. A dot
(`•`) marks sampled channels and a tilde (`~`) marks **3-Osc Synth** channels.
Every channel includes a **Choke group** bar (`Cut` / `Cut by` `0..=16`,
`0 = Off`, **Cut self** and **Clear**) that fades cut voices over 4 ms.

### Sampler and DAHDSR envelope

Select a channel in **Instrument**, then drop a WAV onto the window or choose
**Import WAV**. The new voice uses that channel's notes across all patterns. In
**Arrange**, click **Edit WAV** on a sampled channel to return to its controls.

- Drag near either waveform boundary or type source frame numbers. The In
  frame is included and the Out frame is excluded. The overview combines
  both channels and stays in source order even when **Reverse** is active.
- Set fades in playback milliseconds and tune in semitones. Changing pitch
  also changes speed. Stop transport to **Audition region** independently
  of the mixer. **Reset region** clears trim, reverse and fades. **Restore
  synth** removes the imported sound from that channel.
- Toggle **Enable envelope** in the **DAHDSR Amplitude Envelope** card to shape
  Delay, Attack, Hold, Decay, Sustain and Release on any sampled channel. When
  disabled, drum channels keep playing 1-step hits as one-shots and longer
  piano-roll notes gate playback. Pitched samples root at **C4** (MIDI 60).
- Use mono or stereo WAV up to 10 seconds and 12 MiB, at 8–96 kHz. Supported
  inputs are PCM 8/16/24/32-bit and 32-bit float. Imported audio is stored at
  the source rate in 16-bit PCM. The source file stays unchanged.

### 3-Osc Synth

Add a **3-Osc Synth** channel from **+ Channel** (or launch directly with
`cargo run --release -- --synth`) and click **Edit synth** in **Arrange** or
open **Instrument**.

- Three PolyBLEP-based oscillators (`Sine`, `Triangle`, `Saw`, `Square`,
  `Noise`) with **Coarse** (`-24..=24 st`), **Fine** (`-50..=50 ct`), **Level**
  and stereo **Pan**.
- Linear trapezoidal 2-pole **Filter** (`Off`, `Low-pass`, `Band-pass`,
  `High-pass`) with cutoff, resonance, bipolar envelope amount and ADSR filter
  envelope, plus an always-active **Amp DAHDSR** envelope and curve display.
- Starter presets: **Init Saw**, **Sub Bass**, **Warm Pad** and **Pluck Lead**.
  Click **Audition C4** to hear the patch live.

**Before sharing a project**, remember that version 9 embeds the entire
recording, including audio outside the trimmed region. You can move the
original WAV after saving. Projects are limited to 48 MiB.

## Mixer

Route channels to decoupled mixer tracks (`1–32`) using the **`T#`** selector
in the Channel Rack, or click **`+ Bus`** in **Mixer** to add submix and FX
send buses. Drag faders (`0..=125%`, linear to `0.0 dB` and `+0.24 dB/step`
up to `+6.0 dB`) or double-click to reset (`100%` Master/Bus, `80%` channel
track). Toggle **M** (mute), **S** (solo) and **Mst** (route to Master), add
acyclic **Sends** in the right-hand **Track & Sends** panel, and toggle **SC**
on a send to drive a target **Compressor**'s sidechain input (even when another
track is soloed). **Master** stays pinned on the right with a soft limiter.

### Insert effects

Select any mixer track header (including **Master**) or launch with `--mixer`
to open the insert rack. Each chain holds up to eight inserts ordered top to
bottom. Use **Up** / **Down** to reorder, uncheck to bypass one slot, **Bypass**
/ **Bypass all** to compare dry, **Reset** to restore defaults, or **×** to remove.

| Effect | Controls |
| --- | --- |
| 3-Band EQ | Boost or cut low, mid and high bands by up to 18 dB. Crossovers are 220 Hz and 3.2 kHz. |
| Parametric EQ | Interactive 7-band RBJ biquad plot (`20 Hz–20 kHz`, `-18..+18 dB`, `Q 0.5–10.0`) with LowCut, LowShelf, Peak, HighShelf and HighCut. |
| Compressor | Linked stereo peak detection (with optional **Sidechain input**), threshold, ratio, attack, release and makeup gain. |
| Saturator | Soft `tanh` drive, 1.2 kHz tilt tone, output trim (`-12..+12 dB`) and wet mix. |
| Filter | Linear trapezoidal 2-pole SVF (`Off`, `Low-pass`, `Band-pass`, `High-pass`) with cutoff, resonance, pre-drive and wet mix. |
| Reverb | Set decay time, high-frequency damping and wet percentage. |
| Delay | Set the time in sixteenth notes at project tempo or turn off sync for milliseconds. Adjust feedback and wet percentage. |
| Plugin FX | Host out-of-process `OXYP v1` effect plugins (built-in chorus/bitcrusher or external bridge helper) with per-param automation. |

Track inserts precede fader, pan, meters and sends. Master inserts process the
combined signal before the limiter and master fader. In **Arrangement**, click
**`+ Auto`** to create tension-curved automation clips modulating any channel
volume/pan, synth cutoff/resonance, plugin parameter, mixer track
volume/pan/send, active insert parameter, or master volume. Double-click an
automation clip to add breakpoints, drag nodes to shape curves, right-click
nodes to remove, drag the header to move, and drag the right edge to scale
proportionally.

This prototype processes live playback and edits in 256-frame blocks at
48 kHz directly inside a wait-free audio callback, preserving active effect
tails across live parameter tweaks.

## Audio settings and typing keyboard

Open **Audio** in the top bar (or click the CPU readout in the bottom-right
status bar) to choose an output device, pick a buffer size (`Auto`, `128`,
`256`, `512`, `1024`, or `2048` frames) and inspect live sample rate, channel
count, callback count, DSP CPU load and xruns. CPU % measures time spent inside
the audio callback, separate from OS or hardware output latency. Device and
buffer choices stay local to the session and are never saved in project files.

With **Keys** enabled in the transport bar (outside text fields and modals),
you can play live while stopped or during playback:

- **Piano roll / Bass & Keys**: lower octave `Z S X D C V G B H N J M`, upper
  octave `Q 2 W 3 E R 5 T 6 Y 7 U`.
- **Drums in Step mode**: `Z X C V B N`.

## Audio clips, recording, MIDI and bundles (v8)

- **Long waveform audio clips**: Click **+ Audio** in the **Arrangement**
  toolbar (or drop a WAV longer than 10 s onto the window) to import mono or
  stereo WAV files up to **180 s** (`64 MiB`). Clips run on the straight grid
  (`swing = 0`), route to any mixer track (`T#`) before inserts/faders/sends,
  and support drag-to-move, right-edge resize, phase-preserving left-edge trim,
  gain/mute controls, and automatic asset cleanup on delete.
- **Audio recording & metronome**: Choose **Input** inside **Audio** settings
  to monitor the input peak meter through a wait-free ring buffer (`InputRing`,
  zero callback allocations). Arm **Rec** in **Audio** mode and press **Play**
  to record a take straight onto the Playlist. Toggle **Click** for a live-only
  metronome click (`1200 Hz` downbeat, `800 Hz` beats 2–4) excluded from
  offline WAV and stem exports.
- **MIDI I/O, `.mid` files & CC learn**: Open **Audio** settings to pick MIDI
  input/output ports, filter channel (`Omni` or `1–16`), toggle **Thru** and
  **Quantize rec**, and bind hardware knobs via **+ Learn CC**. Arm **Rec** in
  **Notes** mode to record live notes from MIDI or the typing keyboard. Use the
  Piano Roll **MIDI** menu (or top-bar **Export**) to import/export
  Standard MIDI Files (Format 0/1 `.mid`). MIDI port choices remain
  session-only; CC mappings save inside version 9 projects.
- **Bundles, stems & CI**: Save portable `.oxyloops.zip` archives (strictly
  sandboxed with CRC-32 checks and bounded inflation) and export post-fader
  mixer stems plus `00-master.wav`. GitHub Actions (`.github/workflows/ci.yml`)
  runs `fmt`/`clippy`, Linux/Windows/macOS tests and release builds, web
  Playwright checks, and headless desktop screenshots + `render_timing` smoke
  runs. Local verification here ran on **Linux x86-64** only; physical speaker,
  microphone, and USB MIDI testing remain tracked in RFC 0009.

## Out-of-process plugins, beat slicer and WSOLA stretching (v9)

- **Beat Slicer (`--slicer`)**: On any sampled channel in **Instrument**,
  switch from **Sampler** to **Slicer** for RMS + HFC transient onset detection,
  draggable amber slice markers (`S1..SN`), zero-crossing snap, per-slice pitch/
  gain/reverse, slice audition, and **Dump to pattern** onto chromatic MIDI
  notes.
- **WSOLA time-stretching & pitch shifting (`--stretch`)**: Select any Playlist
  `AudioClip` to toggle **WSOLA**, adjust **Ratio** (`0.25x–4.0x`) and **Pitch**
  (`-24..+24 st`) independently, or click **Fit 1b / 2b / 4b** to match project
  tempo. Pre-stretching runs off the audio thread in a bounded 32-entry cache.
- **Out-of-process plugin bridge (`--plugins`)**: Add **Plugin** instrument
  channels or **+ Plugin FX** mixer inserts hosted in the standalone
  `oxyloops-plugin-worker` subprocess over `OXYP v1` stdio IPC, keeping
  `unsafe_code = "forbid"` across the entire Rust workspace and preserving dry
  input if a worker faults or crashes. Includes clean-room built-in FM synth,
  chorus, and bitcrusher processors plus an optional standalone C99 CLAP 1.2
  adapter template under `extras/clap-bridge/`. Open **Settings -> Plugins**
  for session-only scan folders and external helper paths. Testing in this
  environment covers Linux x86-64 and the built-in worker only; compiling and
  running real third-party CLAP bundles remains tracked in RFC 0010.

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
[library and effects](docs/rfcs/0004-library-effects.md), [real-time engine](docs/rfcs/0005-realtime-engine.md),
[dynamic rack and playlist](docs/rfcs/0006-dynamic-rack-playlist.md),
[instruments and v6 projects](docs/rfcs/0007-piano-roll-sampler-synth.md),
[routable mixer, EQ and automation](docs/rfcs/0008-routable-mixer-eq-automation.md),
[MIDI, recording, bundles and CI](docs/rfcs/0009-midi-recording-bundles-ci.md),
[plugin bridge, slicer and WSOLA stretch](docs/rfcs/0010-plugin-bridge-slicer-stretch.md) and [contribution guide](CONTRIBUTING.md).

## Releases and licensing

Prebuilt packages for published tags (`Windows` setup EXE & portable ZIP,
universal `macOS` DMG, `Linux` portable tarball & Flatpak, standalone browser
HTML, and `SHA256SUMS.txt`) are produced by `.github/workflows/release.yml`.
Query the installed binary version with `oxyloops --version` (or
`oxyloops-plugin-worker --version`).

OxyLoops is dual-licensed under the [MIT License](LICENSE-MIT) or the
[Apache License 2.0](LICENSE-APACHE), matching the rest of the Oxy suite.
Bundled UI font notices are recorded in [LICENSE-FONTS](LICENSE-FONTS).
