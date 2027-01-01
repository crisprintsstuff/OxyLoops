# RFC 0003 — Sampler, waveform and mixer
Implemented (PR #3)

## Motivation
Let a musician replace a generated voice with a local recording, cut a playable
region and balance the arrangement without having to manage sample paths.

## Proposal
Offer one WAV per instrument, preserving the lane's notes and bank links.
Percussion triggers one-shots. Bass and Keys transpose from the lowest key
of the piano roll and respect note lengths. Select the playback range on the
original waveform. Apply optional reverse, edge fades and tuning at playback.
Removing the sample restores the synthesizer. Changes participate in undo.

A dedicated mixer controls the same lane state as the arrangement. Meter
post-fader peaks by playback position and add a master output level. Keep
the device callback independent of sample decoding, metering and synthesis.

Version 3 JSON embeds the complete imported audio as Base64 little-endian
16-bit PCM with rate, channels, filename and edit parameters. Never reference
external paths during load. Continue reading v1 and v2. Saved projects include
audio outside the trimmed range. Do not distribute recordings without permission.

## Tradeoffs
Limit input to 10 seconds of mono or stereo WAV at 8–96 kHz for this sampler.
Embedded PCM makes snapshots larger and quantizes high-resolution files.
Long-form audio tracks need separate streaming and media management.
Should the next iteration prioritize slicing, time stretching or a sample library?
