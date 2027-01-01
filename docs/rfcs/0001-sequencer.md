# RFC 0001 — A playable pattern
Implemented (PR #1)

## Motivation
Let someone create a drum loop from silence, change the feel while listening,
then reopen the editable pattern or use its audio in another session.

## Proposal
Start with one bar in 4/4. Six percussion voices share sixteen subdivisions.
Pair a grid with a detail view for dynamics and timbre. Highlight beats in groups
of four. Delay even-numbered steps for swing. Keep all synthesis and timing
in a safe Rust library suitable for a future native host. Use an offline browser
shell to test the workflow without an installer.

Save explicit versioned JSON snapshots. Reject incompatible snapshots before
changing the session. Render 48 kHz mono PCM with tails folded over the boundary
so a repeated bar sounds continuous. Use that buffer for playback and export.

## Tradeoffs and open questions
Rebuilding a short loop simplifies timing and export parity. Full songs will
need incremental, block-based rendering. Does the next milestone prioritize
melodic editing, sample import or arranging multiple patterns? Defer native
device selection, plugin hosting and third-party project formats.
