import unittest
from types import SimpleNamespace

from textual.widgets import DataTable

from pathlib import Path

from vibing_sweep_tui import ExplorerItem, HOME, VibingSweepApp, classify


class TestApp(VibingSweepApp):
    """Avoid scanning the real disk while exercising the initial layout."""

    def show_dashboard(self) -> None:
        self.current_category = "Dashboard"
        self.items = [ExplorerItem(Path("README.md").resolve(), 100, 0, "File", "Review")]
        self.refresh_table()

    def show_category(self, category: str) -> None:
        self.current_category = category


class TuiLayoutTests(unittest.IsolatedAsyncioTestCase):
    def test_classification_keeps_user_paths_selectable(self) -> None:
        self.assertEqual(classify(HOME / "Library/Caches"), "Safe")
        self.assertEqual(classify(Path("/System/Library")), "Protected")

    async def test_mounts_with_the_explorer_table(self) -> None:
        app = TestApp()
        async with app.run_test() as pilot:
            await pilot.pause()
            table = app.query_one("#explorer", DataTable)
            self.assertEqual(len(table.columns), 6)
            self.assertEqual(app.current_category, "Dashboard")

    async def test_space_adds_the_highlighted_item_to_the_queue(self) -> None:
        app = TestApp()
        async with app.run_test() as pilot:
            await pilot.pause()
            await pilot.press("space")
            self.assertEqual(len(app.queue), 1)

    async def test_sidebar_event_uses_the_item_identifier(self) -> None:
        app = TestApp()
        async with app.run_test() as pilot:
            await pilot.pause()
            app.navigate(SimpleNamespace(item=SimpleNamespace(id="nav-xcode")))
            self.assertEqual(app.current_category, "Xcode")
