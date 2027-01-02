# OxyLoops external CLAP 1.2 bridge (`OXYP v1`)

This standalone C99 adapter lives outside the Cargo workspace so every Rust
crate in OxyLoops keeps `unsafe_code = "forbid"` and cross-platform CI does not
require external C/SDK headers.

## Wire protocol (`OXYP v1`)

Each frame on `stdin` / `stdout` has a 10-byte little-endian header followed by
a UTF-8 JSON payload (`<= 4 MiB`):

| Offset | Size | Field |
| --- | --- | --- |
| 0 | 4 | ASCII magic `"OXYP"` |
| 4 | 2 | Protocol version `1` (`u16` LE) |
| 6 | 4 | JSON payload length (`u32` LE) |

Messages match `oxyloops_song::plugin::IpcMessage` (`Hello` / `HelloAck`,
`Probe` / `ProbeResult`, `Load` / `LoadResult`, `SetParam`, `GetState` /
`StateResult`, `Process` / `ProcessResult`, `Unload`, `Shutdown`).

## Building

Syntax-check on Linux/macOS:

```sh
cc -std=c99 -Wall -Wextra -fsyntax-only extras/clap-bridge/oxyloops_clap_bridge.c
```

Compile as a standalone binary:

```sh
cc -std=c99 -O2 -Wall -Wextra extras/clap-bridge/oxyloops_clap_bridge.c -ldl -o oxyloops-clap-bridge
```

To instantiate real third-party CLAP bundles, place the MIT-licensed
[CLAP 1.2 headers](https://github.com/free-audio/clap) on your include path and
wire `clap_entry.get_factory(CLAP_PLUGIN_FACTORY_ID)` into the `Load` and
`Process` handlers. Point **Settings → Plugins → External bridge helper** at
your compiled helper binary (session-only; never saved into project JSON).
