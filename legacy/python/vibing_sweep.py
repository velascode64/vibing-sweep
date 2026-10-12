#!/usr/bin/env python3
"""Vibing Sweep: a safe macOS developer-storage CLI."""

from __future__ import annotations

import os
import shutil
import subprocess
from dataclasses import dataclass
from pathlib import Path
from typing import Iterable

import typer
from rich.console import Console
from rich.table import Table

app = typer.Typer(no_args_is_help=False, add_completion=False, help="Find and remove recoverable developer storage.")
xcode_app = typer.Typer(no_args_is_help=True, help="Inspect and clean Xcode storage.")
python_app = typer.Typer(no_args_is_help=True, help="Inspect and clean Python artifacts.")
android_app = typer.Typer(no_args_is_help=True, help="Inspect and clean Android build storage.")
repos_app = typer.Typer(no_args_is_help=True, help="List repositories for review before explicit deletion.")
app.add_typer(xcode_app, name="xcode")
app.add_typer(python_app, name="python")
app.add_typer(android_app, name="android")
app.add_typer(repos_app, name="repos")
console = Console()
HOME = Path.home()
ASSET_ROOT = Path("/System/Library/AssetsV2/com_apple_MobileAsset_iOSSimulatorRuntime")


@app.callback(invoke_without_command=True)
def launch_tui_when_no_command(context: typer.Context) -> None:
    """Launch the persistent TUI when no subcommand is supplied."""
    if context.invoked_subcommand is None:
        from vibing_sweep_tui import VibingSweepApp

        VibingSweepApp().run()


@dataclass(frozen=True)
class Item:
    path: Path
    size: int


def human(size: int) -> str:
    value = float(size)
    for unit in ("B", "KB", "MB", "GB", "TB"):
        if value < 1024 or unit == "TB":
            return f"{value:.1f} {unit}" if unit != "B" else f"{int(value)} B"
        value /= 1024
    return f"{value:.1f} TB"


def size_of(path: Path) -> int:
    if not path.exists() and not path.is_symlink():
        return 0
    if path.is_file() or path.is_symlink():
        try:
            return path.stat().st_size
        except OSError:
            return 0
    total = 0
    for root, dirs, files in os.walk(path, onerror=lambda _: None, followlinks=False):
        dirs[:] = [name for name in dirs if not (Path(root) / name).is_symlink()]
        for name in files:
            try:
                total += (Path(root) / name).stat().st_size
            except OSError:
                pass
    return total


def existing(paths: Iterable[Path]) -> list[Path]:
    return [path for path in paths if path.exists()]


def remove_path(path: Path) -> None:
    if path.is_dir() and not path.is_symlink():
        shutil.rmtree(path)
    else:
        path.unlink()


def safe_delete_target(path: Path) -> Path:
    resolved = path.expanduser().resolve()
    if resolved in {Path("/"), HOME, ASSET_ROOT} or str(resolved).startswith("/System/"):
        raise typer.BadParameter(f"Refusing to delete protected or broad path: {resolved}")
    if not resolved.exists():
        raise typer.BadParameter(f"Path does not exist: {resolved}")
    return resolved


def show_items(title: str, items: list[Item]) -> None:
    table = Table(title=title)
    table.add_column("Size", justify="right", style="cyan")
    table.add_column("Path")
    for item in items:
        table.add_row(human(item.size), str(item.path))
    console.print(table)
    console.print(f"[bold]Total: {human(sum(item.size for item in items))}[/bold]")


def planned_delete(apply: bool, targets: list[Path]) -> bool:
    if not targets:
        console.print("[yellow]Nothing found.[/yellow]")
        return False
    if not apply:
        console.print("[yellow]Dry run. Add --apply to execute this deletion.[/yellow]")
        return False
    return True


@app.command()
def inventory(
    root: list[Path] = typer.Option(None, "--root", help="Folder to inspect; repeatable."),
    minimum_mb: int = typer.Option(512, min=1, help="Only show files at least this large."),
    limit: int = typer.Option(30, min=1, max=200),
    include_dev_artifacts: bool = typer.Option(False, "--include-dev-artifacts", help="Include .git and dependency folders."),
) -> None:
    """List the largest files; replaces the noisy bigfiles.txt report."""
    roots = root or [HOME / "Downloads", HOME / "Library", HOME / "developer-projects"]
    minimum = minimum_mb * 1024 * 1024
    found: list[Item] = []
    for folder in existing(roots):
        console.print(f"Scanning {folder} …")
        for base, dirs, files in os.walk(folder, onerror=lambda _: None, followlinks=False):
            dirs[:] = [name for name in dirs if not (Path(base) / name).is_symlink()]
            if not include_dev_artifacts:
                dirs[:] = [name for name in dirs if name not in {".git", "node_modules", "venv", ".venv", "__pycache__"}]
            for name in files:
                path = Path(base) / name
                try:
                    size = path.stat().st_size
                except OSError:
                    continue
                if size >= minimum:
                    found.append(Item(path, size))
    show_items("Largest files", sorted(found, key=lambda item: item.size, reverse=True)[:limit])


@app.command("delete")
def delete(
    path: list[Path] = typer.Option(..., "--path", help="Exact file or folder to delete; repeatable."),
    apply: bool = typer.Option(False, "--apply", help="Permanently delete the reviewed paths."),
) -> None:
    """Permanently delete exact, reviewed paths; previews by default."""
    targets = [safe_delete_target(item) for item in path]
    show_items("Deletion plan", [Item(item, size_of(item)) for item in targets])
    if planned_delete(apply, targets):
        for item in targets:
            remove_path(item)
        console.print("[green]Selected paths deleted.[/green]")


@app.command()
def caches(apply: bool = typer.Option(False, "--apply", help="Delete after showing the plan.")) -> None:
    """Remove the contents of user-level cache directories."""
    cache_root = HOME / "Library/Caches"
    targets = list(cache_root.iterdir()) if cache_root.is_dir() else []
    show_items("User cache folders", [Item(path, size_of(path)) for path in targets])
    if planned_delete(apply, targets):
        for path in targets:
            remove_path(path)
        console.print("[green]User caches removed.[/green]")


def python_targets(root: Path, include_venvs: bool) -> list[Path]:
    targets: list[Path] = []
    for base, dirs, _ in os.walk(root):
        for name in dirs:
            path = Path(base) / name
            if name == "__pycache__":
                targets.append(path)
            elif include_venvs and name in {"venv", ".venv"} and ((path / "pyvenv.cfg").exists() or (path / "bin/activate").exists()):
                targets.append(path)
    return targets


@python_app.command("report")
def python_report(root: Path = typer.Option(HOME / "developer-projects", exists=True, file_okay=False)) -> None:
    """Show Python caches and virtual environments below ROOT."""
    show_items("Python artifacts", [Item(path, size_of(path)) for path in python_targets(root, True)])


@python_app.command("clean")
def python_clean(
    root: Path = typer.Option(HOME / "developer-projects", exists=True, file_okay=False),
    venvs: bool = typer.Option(False, "--venvs", help="Include virtual environments."),
    apply: bool = typer.Option(False, "--apply"),
) -> None:
    """Delete __pycache__; virtual environments require --venvs."""
    targets = python_targets(root, venvs)
    show_items("Python cleanup plan", [Item(path, size_of(path)) for path in targets])
    if planned_delete(apply, targets):
        for path in targets:
            remove_path(path)
        console.print("[green]Python artifacts removed.[/green]")


@xcode_app.command("report")
def xcode_report() -> None:
    """Show Xcode data and managed Simulator runtime assets."""
    user_paths = existing([
        HOME / "Library/Developer/Xcode/DerivedData",
        HOME / "Library/Developer/Xcode/iOS DeviceSupport",
        HOME / "Library/Developer/CoreSimulator/Caches",
        HOME / "Library/Developer/CoreSimulator/Devices",
    ])
    show_items("Xcode user data", [Item(path, size_of(path)) for path in user_paths])
    assets = [Item(path, size_of(path)) for path in ASSET_ROOT.glob("*.asset")] if ASSET_ROOT.is_dir() else []
    show_items("Managed iOS Simulator runtime assets", sorted(assets, key=lambda item: item.size, reverse=True))
    console.print("[yellow]Assets under /System/Library are managed by macOS. Do not delete them directly.[/yellow]")
    console.print("Run 'xcode runtimes' after restarting if Simulator services are unavailable.")


@xcode_app.command("clean")
def xcode_clean(
    derived_data: bool = typer.Option(False, "--derived-data"),
    device_support: bool = typer.Option(False, "--device-support"),
    simulator_caches: bool = typer.Option(False, "--simulator-caches"),
    apply: bool = typer.Option(False, "--apply"),
) -> None:
    """Clean selected Xcode data. Explicit flags prevent accidental deletion."""
    candidates = [
        (derived_data, HOME / "Library/Developer/Xcode/DerivedData"),
        (device_support, HOME / "Library/Developer/Xcode/iOS DeviceSupport"),
        (simulator_caches, HOME / "Library/Developer/CoreSimulator/Caches"),
    ]
    targets = existing(path for selected, path in candidates if selected)
    if not targets:
        raise typer.BadParameter("Choose at least one cleanup flag.")
    show_items("Xcode cleanup plan", [Item(path, size_of(path)) for path in targets])
    if planned_delete(apply, targets):
        for path in targets:
            remove_path(path)
        console.print("[green]Selected Xcode data removed.[/green]")


@xcode_app.command("runtimes")
def xcode_runtimes(apply: bool = typer.Option(False, "--apply", help="Delete outdated registered runtimes.")) -> None:
    """Ask Apple's simctl to remove outdated registered runtimes."""
    command = ["xcrun", "simctl", "runtime", "delete", "--outdated"]
    if not apply:
        command.append("--dry-run")
    result = subprocess.run(command, text=True, capture_output=True)
    console.print(result.stdout or result.stderr)
    raise typer.Exit(result.returncode)


@app.command()
def docker(apply: bool = typer.Option(False, "--apply", help="Remove unused Docker data.")) -> None:
    """Preview or remove unused Docker data using Docker's CLI."""
    if not apply:
        console.print("[yellow]Preview only. Docker reports current usage below.[/yellow]")
        console.print("Re-run with --apply to execute 'docker system prune --all --volumes'.")
        raise typer.Exit(subprocess.run(["docker", "system", "df"]).returncode)
    raise typer.Exit(subprocess.run(["docker", "system", "prune", "--all", "--volumes", "--force"]).returncode)


ANDROID_PATHS = {
    "gradle-cache": HOME / ".gradle/caches",
    "gradle-wrapper": HOME / ".gradle/wrapper/dists",
    "android-cache": HOME / ".android/cache",
    "avds": HOME / ".android/avd",
    "ndk": HOME / "Library/Android/sdk/ndk",
    "build-tools": HOME / "Library/Android/sdk/build-tools",
}


@android_app.command("report")
def android_report() -> None:
    """Show Android SDK, emulator, and Gradle storage."""
    show_items("Android storage", [Item(path, size_of(path)) for path in existing(ANDROID_PATHS.values())])


@android_app.command("clean")
def android_clean(
    gradle_cache: bool = typer.Option(False, "--gradle-cache"),
    gradle_wrapper: bool = typer.Option(False, "--gradle-wrapper"),
    android_cache: bool = typer.Option(False, "--android-cache"),
    apply: bool = typer.Option(False, "--apply"),
) -> None:
    """Clean selected rebuildable Android caches."""
    selected = [
        (gradle_cache, ANDROID_PATHS["gradle-cache"]),
        (gradle_wrapper, ANDROID_PATHS["gradle-wrapper"]),
        (android_cache, ANDROID_PATHS["android-cache"]),
    ]
    targets = existing(path for enabled, path in selected if enabled)
    if not targets:
        raise typer.BadParameter("Choose at least one cleanup flag.")
    show_items("Android cleanup plan", [Item(path, size_of(path)) for path in targets])
    if planned_delete(apply, targets):
        for path in targets:
            remove_path(path)
        console.print("[green]Selected Android caches removed.[/green]")


@repos_app.command("report")
def repos_report(root: Path = typer.Option(HOME / "developer-projects", exists=True, file_okay=False)) -> None:
    """List top-level repositories and whether each has an origin remote."""
    table = Table(title=f"Projects in {root}")
    table.add_column("Size", justify="right", style="cyan")
    table.add_column("Remote")
    table.add_column("Path")
    for path in sorted((item for item in root.iterdir() if item.is_dir()), key=size_of, reverse=True):
        git_dir = path / ".git"
        remote = "—"
        if git_dir.exists():
            result = subprocess.run(["git", "-C", str(path), "remote", "get-url", "origin"], text=True, capture_output=True)
            remote = "yes" if result.returncode == 0 else "no"
        table.add_row(human(size_of(path)), remote, str(path))
    console.print(table)
    console.print("Use the exact-path 'delete' command only after reviewing a project and its backup.")


if __name__ == "__main__":
    app()
