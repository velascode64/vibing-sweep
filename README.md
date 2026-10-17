# Vibing Sweep

Mac storage is painful, especially when the hardware is expensive. With vibecoding across all kinds of apps, my disk fills up fast and I end up spending hours figuring out what I can safely delete. There are plenty of tools out there that do this, many of them paid. This one is free and built the way I like to clean. It helped me recover almost 150GB together with Disk Manager. Hope it helps you too.

## What It Does
- Lists genuinely large files in the folders you choose
- Cleans Python caches and optional virtual environments
- Cleans user caches
- Inspects Xcode data and Simulator runtime assets
- Removes selected Xcode build data
- Asks Apple's own `simctl` tool to remove outdated registered Simulator runtimes
- Inspects Android SDK, emulator, and Gradle storage; cleans only selected rebuildable caches
- Lists repositories and their backup status for manual review
- Previews or cleans unused Docker data

## Development

The active implementation is Rust. It provides the interactive Ratatui cleanup
workflow and the performance-critical inventory scanner. Build and run it from
`rust/`:

```bash
cd rust
cargo run --release -- inventory --root "$HOME/developer-projects" --minimum-mb 512 --limit 20
```

It walks scan roots concurrently and retains only the requested top results in
memory. Development artifacts such as `.git`, `node_modules`, and Python
virtual environments are skipped by default; pass `--include-dev-artifacts` to
include them.

## Python legacy implementation

The original Typer/Textual TUI is preserved under `legacy/python/` while the
remaining features are migrated. It has not been deleted.

```bash
cd legacy/python
python3 -m venv .venv
source .venv/bin/activate
python -m pip install -e .
./vibing-sweep.sh
```

## Usage

Launch the Rust terminal interface:

```bash
cd rust
cargo run --release
```

Run the fast Rust inventory scan:

```bash
cd rust
cargo run --release -- inventory --root "$HOME/Downloads" --minimum-mb 512 --limit 20
```

The Rust TUI queues selected artifacts, confirms cleanup, permanently removes
only explicitly safe rebuildable caches, and moves review items to macOS Trash.
System-managed Simulator assets and Docker Desktop internals are protected.

## Safety Disclosure
This script can delete important files if you use it carelessly. Read every line, understand what it does, and use the dry-run option first. If anything is unclear, ask an agent to explain what is happening before you run it on your system.

## Notes
- Built for macOS. It uses `xcrun` and macOS paths for caches.
- The legacy TUI uses [Typer](https://typer.tiangolo.com/), [Textual](https://textual.textualize.io/), and Rich. The Rust scanner uses Clap, Rayon, and WalkDir.
- `node_modules` cleanup has intentionally been removed.
- Simulator assets under `/System/Library/AssetsV2` are reported but never deleted directly.

## License
MIT License. See `LICENSE`.
