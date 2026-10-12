# Vibing Sweep (Rust)

This directory contains the replacement implementation. It starts with the
performance-critical inventory scanner: a parallel filesystem walk with a
bounded top-K result set, so it does not retain every discovered file in RAM.

```sh
cargo run --release
```

Use `cargo run --release -- inventory …` for the non-interactive top-files
scanner. The Rust TUI uses `↑↓`, `Enter`, `Space`, `D`, `R`, `S`, `1`, `2`,
and `Q` for navigation, queueing, cleanup, refresh, sorting, dashboard, queue,
and quit respectively.

The Python/Textual implementation remains available under `../legacy/python/`
while feature parity is completed.
