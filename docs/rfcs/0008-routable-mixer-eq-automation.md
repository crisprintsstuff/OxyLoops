# RFC 0008 — Routable mixer, parametric EQ, sidechain and universal automation clips
Implemented (PR #10)

## Motivation
Through version 6, OxyLoops ties every insert rack directly to a single channel
with no submix buses, aux sends, or sidechain compression. Mixer faders stop at
`100%` (`0.0 dB`) without headroom boost or dB scale readouts, insert EQ is
limited to a fixed 3-band crossover, and song automation only covers a linear
per-bar volume curve on channels. Mixing real songs needs decoupled mixer tracks
with arbitrary DAG routing, surgical multi-band EQ, saturation and filtering,
kick-to-bass sidechain ducking, and automation clips that modulate any mixer,
synth, or insert parameter cleanly in both live playback and WAV export.

## Proposal
Introduce the **version 7 JSON** schema (`crates/song/src/lib.rs`) with zero
new dependencies and `unsafe_code = "forbid"`:

- **Decoupled mixer graph & sends**:
  - `mixer_tracks: Vec<MixerTrack>` (`1..=32`), each with stable `id`, `name`,
    `color`, `inserts: Chain`, `level: u8` (`0..=125`), `pan: i8`, `mute`,
    `solo`, `to_master: bool` (default `true`), and `sends: Vec<SendRoute>`
    (up to `8` per track, `amount: 0..=100`, `sidechain: bool`).
  - `Channel` stores `mixer_track: u32` (default `level: 100`, `inserts` moved
    to `MixerTrack`).
  - `Song::mixer_topological_order()` enforces an acyclic DAG via Kahn's
    algorithm; `validate()` rejects unknown tracks, self-sends, duplicate
    destinations, and cycles. `would_create_send_cycle` disables invalid send
    targets in the UI.
  - `sidechain: true` sends feed the target's sidechain key buffer whenever
    `!trk.mute && (trk.level > 0 || has_level_auto)` — even while another track
    is soloed — while audio sends, `to_master`, and track meters remain gated
    on `track_audible`.
- **Piecewise dB fader curve (`0..=125`)**:
  - `fader_to_gain(level)` is linear `level * 0.01` across `0..=100` (exact
    v1–v6 parity) and `+0.24 dB/step` across `101..=125` (`125 ≈ +6.0 dB`).
  - `normalized_to_fader_gain(norm)` maps `[0.0..=1.0]` through the same curve
    (`0.8 = 0.0 dB`, `1.0 = +6.0 dB`).
- **Expanded insert DSP (`crates/song/src/effects.rs`)**:
  - **7-band Parametric EQ** (`Effect::ParametricEq`): RBJ Cookbook biquads
    (`LowCut`, `LowShelf`, `Peak`, `HighShelf`, `HighCut`), `20 Hz..20 kHz`,
    `-18..+18 dB`, `Q 0.5..10.0`, plus `parametric_eq_response_db` for the
    interactive log-frequency response canvas.
  - **Saturator** (`Effect::Saturator`): soft `tanh` drive with normalized
    output, 1.2 kHz tilt tone control, output gain (`-12..+12 dB`), and wet mix.
  - **Filter** (`Effect::Filter`): Andrew Simper (2013) linear trapezoidal
    2-pole SVF (`Off`, `LowPass`, `BandPass`, `HighPass`) with cutoff,
    resonance, pre-drive, and wet mix.
  - **Sidechain Compressor**: `sidechain: bool` on `Effect::Compressor`
    keys envelope detection from the target track's summed sidechain buffer via
    `process_block_with_key` / `process_with_key`.
  - All new insert processors keep persistent inline state in `ChainState` and
    run zero-alloc via `ChainState::process_block_ex`.
- **Universal automation clips**:
  - `auto_clips: Vec<AutomationClip>` (`0..=256`, up to `256` breakpoints each)
    placed on playlist tracks alongside pattern clips.
  - `AutomationTarget` covers `ChannelLevel`, `ChannelPan`, `SynthCutoff`,
    `SynthResonance`, `TrackLevel`, `TrackPan`, `TrackSend`, `InsertParam`, and
    `MasterLevel`.
  - Breakpoints support tension-shaped curves (`u.powf(2^(tension * 2))`),
    double-click add, drag move, right-click delete, header move, and
    proportional right-edge resize.
  - Both `LiveEngine::render_chunk` and `Song::mix` / `render_channel_offline`
    evaluate automation quantized to `BLOCK = 256`-frame boundaries for tight
    live-to-offline parity (`< 1e-4`), snapping active automated gains in
    `LiveEngine` while preserving 5 ms smoothing on manual drags.
  - Tracks with active sidechain keys or `InsertParam` automation run a 2-pass
    `ChainState` warm-up offline so loop boundaries match live playback.
- **Lossless v1–v6 migration**:
  - `migrate_v6` preserves each channel's `id`, creates a dedicated `MixerTrack`
    carrying its `name`, `color`, `inserts`, `level`, `pan`, `mute`, and `solo`
    (`to_master: true`), and resets migrated `Channel` gain/pan/mute/solo to
    neutral (`100`, `0`, `false`, `false`). `migrate_v5` and `migrate_v4` build
    `LegacySongV6` and delegate to `migrate_v6`. v1 sets `mixer_tracks`
    level/mute/solo directly.
- **UI updates (`crates/desktop/src/`)**:
  - **Mixer**: decoupled mixer strips + pinned `Master`, **`+ Bus`**,
    `M`/`S`/`Mst` toggles, send badges (`-> N`, `SC N`, `Bus`), dB scale ticks,
    `0..=125` faders, `format_db` readout, and `Track & Sends` routing card in
    the rack.
  - **Rack**: all 7 FX buttons, interactive 7-band log-frequency EQ canvas with
    draggable nodes and band inspector, Saturator, Filter, and Sidechain toggle.
  - **Channel Rack & Playlist**: `Trk` selector in Channel Rack row 2,
    **`+ Auto`** creator menu, painted tension curves and breakpoint editing on
    playlist tracks. Session-only UI state (`selected_auto_clip`, `auto_drag`,
    `eq_band`) stays outside project JSON.

## Tradeoffs and open questions
- Evaluating automation at `BLOCK = 256`-frame steps (~5.3 ms at 48 kHz) keeps
  live DSP overhead low and guarantees deterministic live-to-offline parity, at
  the cost of coarse zippering only on extreme instantaneous step jumps.
- Sidechain and insert-parameter automation offline warm-up runs two passes of
  `ChainState` across the loop, which increases offline render time for heavily
  automated buses while keeping dry and unautomated tracks fast.
- Multi-slot automation UI currently exposes uniform clip tension from the
  toolbar slider; per-segment tension handles can be added in a follow-up.
- Sidechain sends currently tap post-insert/post-fader audio. Pre-fader send
  taps and stereo wet/dry bus latency compensation are left open for review.

## Verification
- Unit and live-vs-offline parity tests (`< 1e-4`) in `crates/song/src/tests.rs`
  covering v1–v6 migration, dB faders, DAG routing & cycle rejection, soloed
  sidechain ducking, Parametric EQ/Saturator/Filter DSP, and universal
  automation clips.
- Desktop interaction tests in `crates/desktop/src/ui.rs` covering `+ Bus`,
  sends, all new FX panels, automation clip editing, `Delete`, undo/redo, and
  v7 round-trip without leaking session state.
- `render_timing` benchmarks across dry, `--effects`, `--synth`, and `--mixer`
  modes, plus simulated ALSA `null` smoke test, web checks, and headless Xvfb
  screenshots.
