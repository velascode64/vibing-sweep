# Vibing Sweep (Rust)

This directory contains the active implementation: an interactive Ratatui
cleanup TUI plus a parallel inventory scanner with bounded top-K results, so it
does not retain every discovered file in RAM.

```sh
cargo run --release
```

Use `cargo run --release -- inventory …` for the non-interactive top-files
scanner. The Rust TUI uses `↑↓`, `Enter`, `Space`, `D`, `R`, `S`, `1`, `2`,
and `Q` for navigation, queueing, cleanup, refresh, sorting, dashboard, queue,
and quit respectively.

The Python/Textual implementation remains available under `../legacy/python/`
as a behavior reference.
