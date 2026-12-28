# RFC 0002 — Native song editing
Draft for discussion

## Motivation
A single repeating beat cannot express a song. Musicians need to arrange
reusable phrases, play chords and balance individual parts on a timeline.

## Proposal
Use an egui/winit desktop shell around a display-independent song library.
Each bar on each instrument lane references a one-bar pattern or is empty.
Keep four pattern banks per lane. Edits update every use of the same phrase.
Use six synthesized drum lanes and two pitched instruments with independent
level, pan, mute and solo. Share timing and synthesis between stereo WAV
export and device playback. Separate the editing and playback threads.

Store a version 2 JSON document. Read the browser's version 1 as one bar,
preserving all six voices. Keep the browser format and engine available.
Never silently replace an existing file.

## Tradeoffs and questions
Start with up to 32 bars of 4/4 and a sixteenth-note grid. Pre-rendering
a bounded song costs memory and introduces edit latency. Measure that cost
before extending the limit. Should the next iteration support long audio
regions, continuous automation or variable-length phrases first?

## Volume automation
Store an initial gain percentage and 32 end-of-bar values per lane.
Interpolate linearly in song mode, including on drum tails crossing bars.
Pattern audition ignores timeline automation. A neutral envelope is 100%
at every boundary. Shortening a song preserves hidden clips and gain points.
