"""Persistent Textual interface for Vibing Sweep."""

from __future__ import annotations

import os
import shutil
import subprocess
import threading
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path
from typing import Callable

from textual import on, work
from textual.app import App, ComposeResult
from textual.binding import Binding
from textual.containers import Horizontal, Vertical
from textual.screen import ModalScreen
from textual.widgets import Button, DataTable, Footer, Header, Input, Label, ListItem, ListView, ProgressBar, Static

from vibing_sweep import ANDROID_PATHS, ASSET_ROOT, HOME, human, remove_path, safe_delete_target, size_of


SAFE_PREFIXES = (
    HOME / "Library/Developer/Xcode/DerivedData",
    HOME / "Library/Developer/Xcode/iOS DeviceSupport",
    HOME / "Library/Developer/CoreSimulator/Caches",
    HOME / "Library/Caches",
    HOME / ".gradle/caches",
    HOME / ".gradle/wrapper/dists",
    HOME / ".android/cache",
)
PROTECTED_PREFIXES = (Path("/System"), ASSET_ROOT)


@dataclass(frozen=True)
class Source:
    name: str
    path: Path
    category: str


@dataclass
class ExplorerItem:
    path: Path
    size: int
    modified: float
    kind: str
    classification: str
    error: str | None = None

    @property
    def name(self) -> str:
        return self.path.name or str(self.path)


SOURCES: dict[str, list[Source]] = {
    "Xcode": [
        Source("DerivedData", HOME / "Library/Developer/Xcode/DerivedData", "Xcode"),
        Source("iOS DeviceSupport", HOME / "Library/Developer/Xcode/iOS DeviceSupport", "Xcode"),
        Source("Simulator Caches", HOME / "Library/Developer/CoreSimulator/Caches", "Xcode"),
        Source("Simulator Devices", HOME / "Library/Developer/CoreSimulator/Devices", "Xcode"),
        Source("Managed Simulator Runtimes", ASSET_ROOT, "Xcode"),
    ],
    "Android": [
        Source("Gradle Caches", ANDROID_PATHS["gradle-cache"], "Android"),
        Source("Gradle Wrapper", ANDROID_PATHS["gradle-wrapper"], "Android"),
        Source("Android Cache", ANDROID_PATHS["android-cache"], "Android"),
        Source("AVDs", ANDROID_PATHS["avds"], "Android"),
        Source("NDK", ANDROID_PATHS["ndk"], "Android"),
        Source("Build Tools", ANDROID_PATHS["build-tools"], "Android"),
    ],
    "Python": [Source("Developer Projects", HOME / "developer-projects", "Python")],
    "Repositories": [Source("Developer Projects", HOME / "developer-projects", "Repositories")],
    "Caches": [Source("User Caches", HOME / "Library/Caches", "Caches")],
    "Large Files": [Source("Downloads", HOME / "Downloads", "Large Files"), Source("Developer Projects", HOME / "developer-projects", "Large Files")],
}

NAVIGATION_ITEMS = ["Dashboard", "Xcode", "Android", "Docker", "Python", "Repositories", "Caches", "Large Files", "Queue"]
NAVIGATION_IDS = {f"nav-{label.lower().replace(' ', '-')}": label for label in NAVIGATION_ITEMS}


def is_within(path: Path, parent: Path) -> bool:
    try:
        path.resolve().relative_to(parent.resolve())
        return True
    except (ValueError, OSError):
        return False


def classify(path: Path) -> str:
    resolved = path.expanduser().resolve()
    if resolved == Path("/") or any(is_within(resolved, prefix) for prefix in PROTECTED_PREFIXES):
        return "Protected"
    if any(is_within(resolved, prefix) for prefix in SAFE_PREFIXES) or resolved.name == "__pycache__":
        return "Safe"
    return "Review"


def modified_at(path: Path) -> float:
    try:
        return path.stat().st_mtime
    except OSError:
        return 0


def list_children(path: Path, cancel: threading.Event, update: Callable[[str, int, int, int], None]) -> list[ExplorerItem]:
    entries: list[ExplorerItem] = []
    try:
        children = list(path.iterdir())
    except OSError as error:
        return [ExplorerItem(path, 0, 0, "Inaccessible", "Protected", str(error))]
    file_count = 0
    directory_count = 0
    identified = 0
    for child in children:
        if cancel.is_set():
            break
        try:
            if child.is_symlink():
                continue
            kind = "Folder" if child.is_dir() else "File"
            if kind == "Folder":
                directory_count += 1
            else:
                file_count += 1
            size = size_of(child)
            identified += size
            entries.append(ExplorerItem(child, size, modified_at(child), kind, classify(child)))
        except OSError as error:
            entries.append(ExplorerItem(child, 0, 0, "Inaccessible", classify(child), str(error)))
        update(str(child), file_count, directory_count, identified)
    return entries


class ConfirmDeleteScreen(ModalScreen[bool]):
    """Confirmation dialog that keeps destructive actions explicit."""

    CSS = """
    ConfirmDeleteScreen { align: center middle; }
    #confirm { width: 70; height: auto; border: thick $warning; background: $surface; padding: 1 2; }
    #confirm-buttons { height: 3; align: right middle; }
    #confirm Button { margin-left: 1; }
    """

    def __init__(self, count: int, total: int) -> None:
        super().__init__()
        self.count = count
        self.total = total

    def compose(self) -> ComposeResult:
        with Vertical(id="confirm"):
            yield Label("Confirm cleanup", classes="dialog-title")
            yield Static(f"{self.count} selected item(s), {human(self.total)} total.\n\nSafe caches are deleted permanently. Review items move to Trash and will not free disk space until the Trash is emptied. Protected items are skipped.")
            with Horizontal(id="confirm-buttons"):
                yield Button("Cancel", id="cancel")
                yield Button("Clean selected", id="confirm-delete", variant="error")

    @on(Button.Pressed)
    def close_dialog(self, event: Button.Pressed) -> None:
        self.dismiss(event.button.id == "confirm-delete")


class HelpScreen(ModalScreen[None]):
    CSS = """
    HelpScreen { align: center middle; }
    #help { width: 76; height: auto; border: thick $primary; background: $surface; padding: 1 2; }
    """

    def compose(self) -> ComposeResult:
        with Vertical(id="help"):
            yield Label("Keyboard shortcuts", classes="dialog-title")
            yield Static("↑/↓  Navigate     Enter  Open     Space  Add/remove queue\nB/Backspace  Back     I  Details     D  Clean queue\nR  Rescan     /  Filter     S  Sort     Tab  Switch panels\nQ  Quit       Esc  Cancel scan or clear filter")
            yield Button("Close", id="close-help")

    @on(Button.Pressed)
    def close_dialog(self) -> None:
        self.dismiss(None)


class VibingSweepApp(App[None]):
    """Mac developer-storage explorer with a reviewable cleanup queue."""

    TITLE = "Vibing Sweep"
    SUB_TITLE = "Developer storage explorer"
    CSS = """
    Screen { background: #10131a; color: #d7dde8; }
    Header { background: #172033; color: #e8efff; }
    #storage { height: 4; padding: 0 2; background: #172033; }
    #disk-label { color: #aab8d5; }
    #disk-progress { margin-top: 1; }
    #body { height: 1fr; }
    #sidebar { width: 24; border-right: solid #2f3d5c; padding: 1; }
    #sidebar-title { color: #86b7ff; text-style: bold; margin-bottom: 1; }
    ListView { height: 1fr; }
    ListItem { padding: 0 1; }
    ListItem.-highlight { background: #253b66; }
    #queue-count { margin-top: 1; color: #f5c06c; }
    #content { width: 1fr; padding: 1; }
    #location { color: #86b7ff; text-style: bold; }
    #path { color: #9ba7bb; margin-bottom: 1; }
    #filter { margin-bottom: 1; }
    DataTable { height: 1fr; border: solid #2f3d5c; }
    #details { height: 8; margin-top: 1; border: solid #2f3d5c; padding: 0 1; color: #bdc7d8; }
    #status { height: 2; padding: 0 2; background: #172033; color: #9ee6b8; }
    .dialog-title { text-style: bold; color: #f5c06c; margin-bottom: 1; }
    """

    BINDINGS = [
        Binding("q", "quit", "Quit"),
        Binding("enter", "open", "Open"),
        Binding("space", "toggle_queue", "Select"),
        Binding("b,backspace", "back", "Back"),
        Binding("i", "show_info", "Info"),
        Binding("d", "confirm_delete", "Delete"),
        Binding("r", "rescan", "Rescan"),
        Binding("slash", "focus_filter", "Filter"),
        Binding("s", "change_sort", "Sort"),
        Binding("tab", "switch_panel", "Panels"),
        Binding("escape", "cancel_or_clear", "Cancel"),
        Binding("question_mark", "show_help", "Help"),
    ]

    def __init__(self) -> None:
        super().__init__()
        self.current_category = "Dashboard"
        self.current_path: Path | None = None
        self.history: list[Path | None] = []
        self.items: list[ExplorerItem] = []
        self.queue: dict[Path, ExplorerItem] = {}
        self.sort_mode = "size"
        self.filter_text = ""
        self.cancel_scan = threading.Event()
        self.scan_generation = 0

    def compose(self) -> ComposeResult:
        yield Header(show_clock=False)
        with Vertical(id="storage"):
            yield Static("Reading disk usage…", id="disk-label")
            yield ProgressBar(total=100, show_eta=False, id="disk-progress")
        with Horizontal(id="body"):
            with Vertical(id="sidebar"):
                yield Static("STORAGE", id="sidebar-title")
                yield ListView(*[ListItem(Label(label), id=f"nav-{label.lower().replace(' ', '-')}") for label in NAVIGATION_ITEMS], id="navigation")
                yield Static("Queue: 0 items", id="queue-count")
            with Vertical(id="content"):
                yield Static("STORAGE OVERVIEW", id="location")
                yield Static("", id="path")
                yield Input(placeholder="Filter current listing (/)", id="filter")
                yield DataTable(id="explorer", cursor_type="row", zebra_stripes=True)
                yield Static("Select an item to inspect it.", id="details")
        yield Static("Ready", id="status")
        yield Footer()

    def on_mount(self) -> None:
        table = self.query_one("#explorer", DataTable)
        table.add_columns("Queue", "Name", "Size", "Type", "Status", "Modified")
        self.query_one("#filter", Input).display = False
        self.refresh_disk()
        self.show_dashboard()

    def refresh_disk(self) -> None:
        usage = shutil.disk_usage(HOME)
        percent = round(usage.used / usage.total * 100)
        self.query_one("#disk-label", Static).update(f"Mac Storage  {human(usage.used)} / {human(usage.total)} used · {human(usage.free)} free")
        self.query_one("#disk-progress", ProgressBar).update(progress=percent)

    def set_status(self, message: str) -> None:
        self.query_one("#status", Static).update(message)

    def set_loading(self, loading: bool) -> None:
        self.query_one("#explorer", DataTable).loading = loading

    def update_queue_count(self) -> None:
        total = sum(item.size for item in self.queue.values())
        self.query_one("#queue-count", Static).update(f"Queue: {len(self.queue)} items · {human(total)}")

    def show_dashboard(self) -> None:
        self.current_category = "Dashboard"
        self.current_path = None
        self.history.clear()
        self.query_one("#location", Static).update("STORAGE OVERVIEW")
        self.query_one("#path", Static).update("Category sizes are scanned in the background.")
        self.start_scan_dashboard()

    @work(thread=True, exclusive=True, group="scan")
    def start_scan_dashboard(self) -> None:
        self.cancel_scan.set()
        self.cancel_scan = threading.Event()
        cancel = self.cancel_scan
        self.call_from_thread(self.set_loading, True)
        rows: list[ExplorerItem] = []
        for category, sources in SOURCES.items():
            if cancel.is_set():
                return
            total = 0
            for source in sources:
                if source.path.exists():
                    self.call_from_thread(self.set_status, f"Scanning {category}: {source.path}")
                    total += size_of(source.path)
            rows.append(ExplorerItem(Path(category), total, 0, "Category", "Review"))
        self.call_from_thread(self.apply_items, rows, "Dashboard scan complete")

    def show_category(self, category: str) -> None:
        if category == "Dashboard":
            self.show_dashboard()
            return
        if category == "Queue":
            self.show_queue()
            return
        if category == "Docker":
            self.show_docker()
            return
        self.current_category = category
        self.current_path = None
        self.history.clear()
        self.query_one("#location", Static).update(category.upper())
        self.query_one("#path", Static).update("Storage locations")
        self.start_scan_sources(category)

    @work(thread=True, exclusive=True, group="scan")
    def start_scan_sources(self, category: str) -> None:
        self.cancel_scan.set()
        self.cancel_scan = threading.Event()
        self.call_from_thread(self.set_loading, True)
        rows: list[ExplorerItem] = []
        for source in SOURCES[category]:
            if self.cancel_scan.is_set():
                return
            if not source.path.exists():
                continue
            self.call_from_thread(self.set_status, f"Scanning {source.name}: {source.path}")
            rows.append(ExplorerItem(source.path, size_of(source.path), modified_at(source.path), "Folder", classify(source.path)))
        self.call_from_thread(self.apply_items, rows, f"{category} scan complete")

    def open_path(self, path: Path) -> None:
        if not path.is_dir() or path.is_symlink():
            self.show_details_for_path(path)
            return
        if self.current_path is not None:
            self.history.append(self.current_path)
        self.current_path = path
        self.query_one("#location", Static).update(f"{self.current_category.upper()} › {path.name}")
        self.query_one("#path", Static).update(str(path))
        self.start_scan_directory(path)

    @work(thread=True, exclusive=True, group="scan")
    def start_scan_directory(self, path: Path) -> None:
        self.cancel_scan.set()
        self.cancel_scan = threading.Event()
        cancel = self.cancel_scan
        self.call_from_thread(self.set_loading, True)

        def progress(current: str, files: int, directories: int, identified: int) -> None:
            self.call_from_thread(self.set_status, f"Scanning {current} · {directories} folders · {files} files · {human(identified)}")

        rows = list_children(path, cancel, progress)
        if not cancel.is_set():
            self.call_from_thread(self.apply_items, rows, f"Scanned {len(rows)} items")

    def apply_items(self, items: list[ExplorerItem], status: str) -> None:
        self.items = items
        self.refresh_table()
        self.set_loading(False)
        self.set_status(status)

    def filtered_items(self) -> list[ExplorerItem]:
        filter_text = self.filter_text.lower()
        rows = [item for item in self.items if filter_text in item.name.lower()]
        if self.sort_mode == "name":
            return sorted(rows, key=lambda item: item.name.lower())
        if self.sort_mode == "modified":
            return sorted(rows, key=lambda item: item.modified, reverse=True)
        if self.sort_mode == "type":
            return sorted(rows, key=lambda item: (item.kind, -item.size))
        return sorted(rows, key=lambda item: item.size, reverse=True)

    def refresh_table(self) -> None:
        table = self.query_one("#explorer", DataTable)
        table.clear(columns=False)
        for item in self.filtered_items():
            selected = "[x]" if item.path in self.queue else "[ ]"
            modified = datetime.fromtimestamp(item.modified).strftime("%Y-%m-%d") if item.modified else "—"
            status = item.classification if not item.error else "Error"
            table.add_row(selected, item.name, human(item.size), item.kind, status, modified, key=str(item.path))
        if table.row_count:
            table.focus()

    def selected_item(self) -> ExplorerItem | None:
        table = self.query_one("#explorer", DataTable)
        try:
            row_key = str(table.coordinate_to_cell_key(table.cursor_coordinate).row_key.value)
        except Exception:
            return None
        return next((item for item in self.items if str(item.path) == row_key), None)

    def show_details_for_path(self, path: Path) -> None:
        item = next((candidate for candidate in self.items if candidate.path == path), None)
        if item is None:
            return
        details = [
            f"{item.name} · {human(item.size)} · {item.kind} · {item.classification}",
            str(item.path),
            f"Modified: {datetime.fromtimestamp(item.modified).strftime('%Y-%m-%d %H:%M') if item.modified else 'unknown'}",
        ]
        if item.error:
            details.append(f"Error: {item.error}")
        if item.path.is_dir() and (item.path / ".git").exists():
            remote = subprocess.run(["git", "-C", str(item.path), "remote", "get-url", "origin"], text=True, capture_output=True)
            dirty = subprocess.run(["git", "-C", str(item.path), "status", "--porcelain"], text=True, capture_output=True)
            details.append(f"Git remote: {'yes' if remote.returncode == 0 else 'no'} · uncommitted changes: {'yes' if dirty.stdout.strip() else 'no'}")
        self.query_one("#details", Static).update("\n".join(details))

    def show_queue(self) -> None:
        self.current_category = "Queue"
        self.current_path = None
        self.query_one("#location", Static).update("CLEANUP QUEUE")
        self.query_one("#path", Static).update("Review selections before cleanup.")
        self.apply_items(list(self.queue.values()), f"Queue contains {len(self.queue)} item(s)")

    @work(thread=True, exclusive=True, group="scan")
    def show_docker(self) -> None:
        self.current_category = "Docker"
        self.current_path = None
        self.call_from_thread(self.query_one("#location", Static).update, "DOCKER")
        self.call_from_thread(self.query_one("#path", Static).update, "Docker-managed storage is never deleted directly.")
        result = subprocess.run(["docker", "system", "df", "--format", "{{.Type}}|{{.Size}}"], text=True, capture_output=True)
        if result.returncode:
            self.call_from_thread(self.apply_items, [], "Docker Desktop is not available")
            return
        rows = [ExplorerItem(Path(name), 0, 0, "Docker", "Review", size) for name, _, size in (line.partition("|") for line in result.stdout.splitlines())]
        self.call_from_thread(self.apply_items, rows, "Docker usage report complete")

    @on(ListView.Selected)
    def navigate(self, event: ListView.Selected) -> None:
        category = NAVIGATION_IDS.get(str(event.item.id))
        if category:
            self.show_category(category)

    @on(DataTable.RowHighlighted)
    def inspect_highlighted(self, event: DataTable.RowHighlighted) -> None:
        item = self.selected_item()
        if item:
            self.show_details_for_path(item.path)

    @on(DataTable.RowSelected)
    def inspect_selected(self, event: DataTable.RowSelected) -> None:
        self.action_open()

    @on(Input.Changed)
    def filter_rows(self, event: Input.Changed) -> None:
        self.filter_text = event.value
        self.refresh_table()

    def action_open(self) -> None:
        item = self.selected_item()
        if item is None:
            return
        if self.current_category == "Dashboard":
            self.show_category(item.name)
        elif item.kind == "Folder":
            self.open_path(item.path)
        else:
            self.show_details_for_path(item.path)

    def action_toggle_queue(self) -> None:
        item = self.selected_item()
        if item is None:
            return
        if item.classification == "Protected":
            self.notify("Protected system-managed items cannot be queued.", severity="warning")
            return
        if item.path in self.queue:
            self.queue.pop(item.path)
            self.set_status(f"Removed {item.name} from queue")
        else:
            for queued in list(self.queue):
                if is_within(item.path, queued):
                    self.notify("A parent folder is already in the queue.", severity="warning")
                    return
                if is_within(queued, item.path):
                    self.queue.pop(queued)
            self.queue[item.path] = item
            self.set_status(f"Queued {item.name}")
        self.update_queue_count()
        self.refresh_table()

    def action_back(self) -> None:
        if self.history:
            path = self.history.pop()
            if path is not None:
                self.current_path = path
                self.open_path(path)
                if self.history:
                    self.history.pop()
            return
        if self.current_category not in {"Dashboard", "Queue"}:
            self.show_category(self.current_category)
        else:
            self.show_dashboard()

    def action_rescan(self) -> None:
        if self.current_path is not None:
            self.start_scan_directory(self.current_path)
        else:
            self.show_category(self.current_category)

    def action_focus_filter(self) -> None:
        field = self.query_one("#filter", Input)
        field.display = True
        field.focus()

    def action_change_sort(self) -> None:
        modes = ["size", "name", "modified", "type"]
        self.sort_mode = modes[(modes.index(self.sort_mode) + 1) % len(modes)]
        self.refresh_table()
        self.set_status(f"Sorted by {self.sort_mode}")

    def action_switch_panel(self) -> None:
        if self.focused is self.query_one("#explorer", DataTable):
            self.query_one("#navigation", ListView).focus()
        else:
            self.query_one("#explorer", DataTable).focus()

    def action_show_info(self) -> None:
        item = self.selected_item()
        if item:
            self.show_details_for_path(item.path)
            self.query_one("#details", Static).focus()

    def action_show_help(self) -> None:
        self.push_screen(HelpScreen())

    def action_cancel_or_clear(self) -> None:
        field = self.query_one("#filter", Input)
        if field.value:
            field.value = ""
            field.display = False
            self.query_one("#explorer", DataTable).focus()
            self.set_status("Filter cleared")
            return
        self.cancel_scan.set()
        self.set_loading(False)
        self.set_status("Scan cancellation requested")

    def action_confirm_delete(self) -> None:
        if not self.queue:
            self.notify("The cleanup queue is empty.", severity="warning")
            return
        total = sum(item.size for item in self.queue.values())
        self.push_screen(ConfirmDeleteScreen(len(self.queue), total), self.handle_delete_confirmation)

    def handle_delete_confirmation(self, confirmed: bool) -> None:
        if confirmed:
            self.delete_queue()

    @work(thread=True, exclusive=True, group="delete")
    def delete_queue(self) -> None:
        before = shutil.disk_usage(HOME).free
        results: list[str] = []
        targets = list(self.queue.values())
        for index, item in enumerate(targets, start=1):
            self.call_from_thread(self.set_status, f"Cleaning {index}/{len(targets)}: {item.path}")
            try:
                target = safe_delete_target(item.path)
                risk = classify(target)
                if risk == "Protected":
                    results.append(f"Skipped protected: {target}")
                    continue
                if risk == "Safe":
                    remove_path(target)
                    results.append(f"Deleted: {target}")
                else:
                    trash = HOME / ".Trash"
                    trash.mkdir(exist_ok=True)
                    destination = trash / target.name
                    suffix = 1
                    while destination.exists():
                        destination = trash / f"{target.stem} {suffix}{target.suffix}"
                        suffix += 1
                    shutil.move(str(target), str(destination))
                    results.append(f"Moved to Trash: {target}")
                self.queue.pop(item.path, None)
            except Exception as error:
                results.append(f"Failed: {item.path} — {error}")
        after = shutil.disk_usage(HOME).free
        recovered = max(0, after - before)
        self.call_from_thread(self.finish_deletion, results, recovered)

    def finish_deletion(self, results: list[str], recovered: int) -> None:
        self.update_queue_count()
        self.refresh_disk()
        self.query_one("#details", Static).update("Cleanup results:\n" + "\n".join(results[-5:]) + f"\nMeasured disk space recovered: {human(recovered)}")
        self.set_status(f"Cleanup complete · measured recovered space: {human(recovered)}")
        self.action_rescan()

    def action_quit(self) -> None:
        self.cancel_scan.set()
        self.exit()

    def on_unmount(self) -> None:
        self.cancel_scan.set()
