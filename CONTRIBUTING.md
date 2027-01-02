# Contributing to OxyLoops

Start with [the clean-room policy and source log](docs/CLEAN_ROOM.md).
Use a feature branch and send a pull request. Sign off your own commits
with `git commit -s` under the [Developer Certificate of Origin](https://developercertificate.org/).
Explain the reason for a change in the commit body.

Propose changes to workflows, public APIs or saved formats in a short RFC
under `docs/rfcs/`. Include the motivation, design, tradeoffs and open questions.
Allow at least a week for review before merging a proposal. Feedback from
musicians on editing and timing is particularly helpful.

## Checks

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
python3 scripts/build.py
python3 scripts/test_web.py
```

The last check needs Python Playwright and Chromium. Install with
`python3 -m pip install playwright` in a virtual environment and
`python3 -m playwright install chromium` if there is no system Chromium.
Inspect `target/editor.png` for layout regressions. Include engine tests for DSP
changes, browser checks for interactions and measurements for performance work.
Report which devices and operating systems you actually tested.

## Native checks

Follow the desktop prerequisites in the README. The workspace tests include
synthetic egui input and device-independent audio conversion. Also run

```sh
cargo build --release
cargo run --release -p oxyloops-song --example render_timing
cargo run --release -- --screenshot target/studio.png
```

Use a fresh output path for screenshots. On headless Linux use
`xvfb-run -a -s '-screen 0 1440x960x24' target/release/oxyloops --screenshot target/studio.png`.
Capture mode disables audio device initialization. With a configured output,
`cargo test -p oxyloops-desktop device_smoke_test -- --ignored` verifies
callback progress with a silent buffer. Physical listening tests are separate.

To inspect the instrument/sampler or mixer, add `--sampler`, `--synth` or
`--mixer` to the native screenshot command. A project JSON can be passed before
any option. Use a synthetic source for visuals. Check that projects still play
after the source WAV moves and that newly introduced DSP matches the meter
tests.

For the library view, use `--library /path/to/test-folder --screenshot target/library.png`.
For the docked browser sidebar, use `--browser /path/to/test-folder --screenshot target/browser.png`.
For the 128-note Piano Roll view, use `--pianoroll --screenshot target/pianoroll.png`
(or `--pianoroll pan` to open directly on the per-note Pan lane).
Use synthetic WAV files and inspect the output for private path information.
For the audio settings modal, use `--audio --screenshot target/audio.png`
(or `--plugins --screenshot target/plugins.png` for the **Plugins** tab).
For the beat slicer or WSOLA stretched playlist demo, use
`--slicer --screenshot target/slicer.png` or
`--stretch --screenshot target/stretch.png`.
To build both the desktop app and out-of-process worker, use
`cargo build --release --locked -p oxyloops-desktop -p oxyloops-plugin-worker`,
and syntax-check the optional C99 CLAP adapter template with
`cc -std=c99 -Wall -Wextra -fsyntax-only extras/clap-bridge/oxyloops_clap_bridge.c`.
For a mixer, synth, slicer or stretch comparison, run the dry benchmark above,
then repeat with
`cargo run --release -p oxyloops-song --example render_timing -- --effects`,
`cargo run --release -p oxyloops-song --example render_timing -- --synth`,
`cargo run --release -p oxyloops-song --example render_timing -- --mixer`,
`cargo run --release -p oxyloops-song --example render_timing -- --audio-clips`,
`cargo run --release -p oxyloops-song --example render_timing -- --slicer` and
`cargo run --release -p oxyloops-song --example render_timing -- --stretch`.
`--effects` enables the four classic processors on the master, `--synth` swaps
the melodic starter slots to the 3-Osc Synth, `--mixer` exercises a Drum
Bus, Reverb send, soloed sidechain compression, 7-band Parametric EQ,
Saturator, Filter and automation clips, `--audio-clips` adds two stereo
long audio clips routed through mixer tracks, `--slicer` slices a synthetic
break and triggers slice notes, and `--stretch` renders WSOLA time-stretched
and pitch-shifted audio clips; all modes also measure 1,000 live 256-frame
blocks (~5.33 s of audio) against the 5,333 µs block budget. Report the
measured project length and distinguish render time and callback DSP load from
device latency.
