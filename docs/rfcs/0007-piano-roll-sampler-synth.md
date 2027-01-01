# RFC 0007 — Deep piano roll, sampler envelopes, choke groups and 3-oscillator synth
Draft for review (Part 1 merged in PR #8; Part 2 under review)

## Motivation
Version 5 songs store notes at 1/16-step resolution across two octaves (`0..=23`),
without per-note panning, slide/portamento events, choke groups for overlapping
percussion, sampler amplitude envelopes, or a general-purpose subtractive synth.
Musicians need higher rhythmic resolution (triplets and fine timing), full MIDI
pitch range (`0..=127`), expressive sampler shaping, hi-hat/808 choke behavior,
and a clean-room multi-oscillator synthesizer that renders identically in live
playback and offline WAV export.

## Proposal
Split delivery into two pull requests sharing a single **version 6 JSON** schema
so the saved format does not churn:

- **Part 1 (PR #8 — merged — v6 schema, choke groups, DAHDSR, 3-Osc Synth & Instrument UI)**:
  - **Version 6 JSON** (`crates/song/src/lib.rs`):
    - `192` ticks per bar (`12` ticks per 16th step, cleanly divisible by 3 for
      triplets and 4 for straight subdivisions).
    - Full MIDI pitch range (`0..=127`), with root pitch `60` (`C4`) for drums,
      keys, samples and synth, and `36` (`C2`) for the starter Bass voice.
    - Per-note `pan` (`-100..=100`) and `slide: bool` flags.
    - Lossless migration from v1, v2–v4 and v5 into v6 JSON.
    - Per-channel `cut` / `cut_by` (`0..=16`), `envelope` (`Envelope` DAHDSR),
      and `synth` (`SynthPatch`).
    - New `Generator::Synth` (available from `+ Channel` and `--synth`;
      `Song::default()` keeps the 8 classic starters via `Generator::STARTERS`).
  - **Choke groups**: `cut` / `cut_by` (`0 = Off`, `1..=16`) apply a 4 ms
    (`192` frames at 48 kHz) linear fade to older voices on matching groups.
    Only audible, non-slide triggers emit choke events.
  - **DAHDSR envelopes** (`crates/song/src/synth.rs`): Delay, Attack, Hold,
    Decay, Sustain and Release stage machine (`EnvelopeState`) with zero
    allocation. Optional on sampled channels (preserving legacy 1-step drum
    one-shot behavior when disabled) and always active on `Generator::Synth`.
  - **Clean-room 3-oscillator subtractive synth** (`crates/song/src/synth.rs`):
    - Three oscillators (`Sine`, `Triangle`, `Saw`, `Square`, `Noise`) with
      coarse semitone (`-24..=24`), fine cents (`-50..=50`), level (`0..=100%`)
      and stereo pan (`-100..=100`).
    - PolyBLEP anti-aliasing on `Saw` and `Square` oscillators following
      Välimäki & Huovilainen (2007), *Oscillator and Filter Algorithms for
      Virtual Analog Synthesis*, Computer Music Journal 31(3), 19–33.
    - Linear trapezoidal 2-pole State-Variable Filter (`Off`, `LowPass`,
      `BandPass`, `HighPass`) with cutoff, resonance, bipolar envelope amount
      and dedicated ADSR filter envelope following Andrew Simper (2013),
      *Linear Trapezoidal Integrated State Variable Filter*, Cytomic.
    - Four original starter presets: `Init Saw`, `Sub Bass`, `Warm Pad` and
      `Pluck Lead`.
  - **Shared stateful DSP**: `build_voice_kind` and `step_voice` in
    `crates/song/src/realtime.rs` drive both `LiveEngine` (256-frame zero-alloc
    live blocks) and `render_channel_offline` (2-pass offline loop export).
    `Song::mix` retains the fast `phrase_cache` path for plain straight-step
    channels and routes channels with synth, DAHDSR, chokes, slides, per-note
    pan or sub-step timing through `render_channel_offline`.
  - **Instrument view** (`crates/desktop/src/ui/sampler.rs`, `ui/synth.rs`):
    top-bar tab renamed from **Sampler** to **Instrument** (keeping
    `View::Sampler` and `--sampler`, plus `--synth`). Adds the Choke group bar,
    reusable DAHDSR curve display, sampler envelope controls, and the 3-Osc
    Synth editor with painted mini waveform icons.

- **Part 2 (PR 7b — under review — Deep 128-note zoomable Piano Roll UI)**:
  - Expand the Piano Roll editor to a full 128-note zoomable, scrollable canvas
    (`crates/desktop/src/ui/pianoroll.rs`) with synchronized pinned ruler and
    piano keys, triplet/sub-step snap (`Bar`–`1/32T` & `Off`), drag-resize on
    left/right note edges, marquee/Shift multi-select, move/copy-drag,
    transpose/nudge keyboard shortcuts, ghost notes from other channels in the
    active pattern, slide-note drawing/toggling with vector triangle icons, and
    per-note **Velocity** and **Pan** lanes editing the v6 schema introduced in
    Part 1.
  - Overlap-safe editing helpers on `Song` (`place_note`, `delete_notes`,
    `resize_note_right`, `resize_note_left_from`, `move_notes_from`,
    `toggle_notes_slide`, `duplicate_notes`).
  - Session-only UI preferences (snap, horizontal/vertical zoom, ghost toggle,
    lane choice, selection) stay outside project JSON.

## Tradeoffs and open questions
- Retaining `phrase_cache` for plain straight-step channels keeps legacy project
  export fast while stateful channels pay only for the voices they use.
- Per-channel choke groups follow single-group `cut`/`cut_by` semantics; multi-group
  choke matrices are deferred until requested.
- Piano roll notes remain non-overlapping per `(slide, pitch)` tuple; right/left
  edge drags stop at neighbor boundaries while note placement/moves trim or
  drop overlapped unselected notes. Multi-channel editing inside one Piano Roll
  canvas (editing ghost notes directly) is deferred.
- Sampler pitch transposition uses linear interpolation without antialiasing
  oversampling; very high upward transpositions or extreme filter resonances
  may warrant oversampling in a future RFC.
- Mixer routing remains 1-to-1 per channel until RFC 0008.
