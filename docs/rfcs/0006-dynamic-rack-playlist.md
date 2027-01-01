# RFC 0006 — Dynamic channel rack, variable multi-channel patterns and freeform playlist
Draft for review (Part 1 merged in PR #6; Part 2 under review)

## Motivation
Fixed eight-lane projects, four per-lane banks (`A`–`D`), one-bar patterns,
32-bar paged timelines and drum-only step rows prevent arranging full
multi-section songs or melodic percussion/808 lines. Switching full-screen to
browse samples also slows sound selection.

## Proposal
Split delivery into two pull requests sharing a single **version 5 JSON**
document so the saved schema does not churn:

- **Part 1 (PR 6a — model, engine, rack & patterns)**:
  - Dynamic `channels: Vec<Channel>` (1–32) with stable IDs, names, colors,
    `Generator` presets (`kick`–`low_tom`, `bass`, `keys`), optional embedded
    `Sample`, insert chains, mix controls and `VolumeCurve`.
  - Unified, variable-length multi-channel `patterns: Vec<Pattern>` (1–64
    patterns, 1–16 bars each) storing notes by channel ID (`BTreeMap<u32, Vec<Note>>`).
  - Both **Step sequencer** and **Piano roll** available on every channel,
    enabling pitched/gated drum and sampler lines alongside synths.
  - Lossless migration from v1 browser and v2–v4 desktop JSON into v5, keeping
    `LiveEngine` zero-allocation and wait-free with dynamic per-channel chains.
- **Part 2 (PR 6b — freeform playlist & docked browser)**:
  - Track-agnostic, zoomable playlist UI (up to 256 bars, sub-bar snap, clip
    trim/tile, clip mute, **Make unique**, **Split by channel** and loop-range
    ruler brackets).
  - Toggleable docked left sample browser sidebar alongside Arrange, Sampler
    and Mixer, with session-only folder paths and favorites.

## Tradeoffs and open questions
Piano roll range remains two octaves (24 pitches) until RFC 0007 expands to 128
MIDI notes with triplets and slide notes. Mixer routing stays 1-to-1 per
channel until RFC 0008 introduces decoupled buses, sends and sidechain routing.
Embedded 16-bit PCM stays within the 48 MiB project cap until RFC 0009 moves to
zipped project bundles.
