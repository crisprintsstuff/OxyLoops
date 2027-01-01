# RFC 0004 — Local sample library and mixer inserts
Implemented (PR #4)

## Motivation
Compare recordings without changing the project, then shape individual lanes
or the full mix. A musician should be able to bypass processing and change
the order of inserts while listening.

## Proposal
Choose a local folder, scan WAV filenames in subfolders, filter by relative
path and preview the selected recording. Only an explicit load changes the
selected instrument. Keep browsing state in the session. Never store folder
paths or request file access based on project data.

Each lane and the master have up to eight ordered inserts. Each slot has
independent parameters and bypass. A separate bypass switches the whole
chain. Offer three-band EQ, stereo-linked compression, stereo reverb and
feedback delay. The lane chain precedes the fader, volume automation and
pan. Process the sum through the master inserts before limiting and output
level. Preview the raw sample independently of these inserts.

Read v1–v3 as dry projects. Save v4 JSON with embedded audio, ordered slots,
parameters and bypass flags. Reject invalid settings before replacing a song.

## Tradeoffs and questions
The transport and WAV export are loops. Prime the processors with preceding
loop audio to carry tails across the seam. No extra bars are appended.
Rendering on the worker bounds callback work but adds edit latency as more
inserts are enabled. Should the next milestone include send buses and shared
returns, or focus on incremental rendering first?
