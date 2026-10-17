# Product Definition: Vibing Sweep TUI

**Product:** Vibing Sweep  
**Platform:** macOS  
**Language:** Rust  
**UI Framework:** Ratatui + Crossterm  
**Type:** Interactive Terminal Application (TUI)  
**Priority:** MVP — Simple, fast and functional

## 1. Product Overview

Vibing Sweep is an interactive macOS storage cleaner designed for software developers.

The application helps developers identify, inspect, select, and delete files that consume significant disk space, including Xcode artifacts, Android builds, Docker resources, Python environments, caches, and old repositories.

**The main requirement is to transform the existing command-based CLI into a persistent Terminal User Interface (TUI).**

Users must be able to perform the entire workflow without leaving the application, executing separate commands, or manually copying file paths.

The experience should feel like a lightweight desktop file manager running inside the terminal.

### Core principles

- **Stay inside the app:** All navigation, scanning, inspection, and cleanup must happen within one persistent TUI session.
- **Visual feedback:** Every operation must communicate its status with loaders, progress indicators, and contextual messages.
- **Full visibility:** Always show which directories and files the application is inspecting or deleting.
- **Keyboard first:** Navigate and execute actions using intuitive keyboard shortcuts.
- **Safe by default:** Nothing gets deleted without explicit selection and confirmation.
- **Fast exploration:** Sort files and directories by size so users can immediately identify the largest storage consumers.

## 2. Existing Codebase

The legacy implementation uses Python, Typer, Textual, and Rich. The active implementation uses Rust; Python remains under `legacy/python/` as a behavior reference during migration.

It already includes scanners and cleanup functions for:

| Module | Existing functionality |
|---|---|
| Inventory | Detect large files |
| Xcode | DerivedData, DeviceSupport, Simulator caches and runtimes |
| Android | Gradle caches, SDK tools, AVDs |
| Python | Virtual environments and `__pycache__` |
| Docker | Docker storage inspection and cleanup |
| Repositories | Repository size and Git remote inspection |
| System Caches | User-level macOS cache inspection |
| Delete | Explicit file and directory deletion |

### Implementation requirement

Preserve the legacy behavior and safety rules in Rust services for scanning, classification, queue validation, and deletion. The TUI calls those services directly.

Keep the Python/Typer application available as the legacy implementation while Rust becomes the default.

Running `vibing-sweep` without arguments launches the Rust interactive application.

## 3. Main Application Layout

The UI should resemble a desktop file explorer with a sidebar, main content area, contextual details panel, and bottom status bar.

### Main screen

```text
╭──────────────────────────────────────────────────────────────╮
│ 🧹 VIBING SWEEP                             ● Ready         │
│ Mac Storage  420 GB / 512 GB used                            │
│ ████████████████████░░░░░ 82%                               │
├─────────────────┬────────────────────────────────────────────┤
│                 │                                            │
│  📊 Dashboard   │  STORAGE OVERVIEW                          │
│                 │                                            │
│  📁 Explorer    │  Category                   Size           │
│  🛠 Xcode       │  ───────────────────────────────────────   │
│  🤖 Android     │  > Xcode                   32.4 GB         │
│  🐳 Docker      │    Android                 18.2 GB         │
│  🐍 Python      │    Docker                  12.5 GB         │
│  📦 Repos       │    Repositories            42.1 GB         │
│  🗂 Caches      │    System Caches            8.3 GB         │
│  🔎 Large Files │                                            │
│                 │  Potentially recoverable: 113.5 GB        │
│  🗑 Queue (3)   │                                            │
├─────────────────┴────────────────────────────────────────────┤
│ ✓ Scan complete · 428 items analyzed                         │
│ ↑↓ Navigate  Enter Open  Space Select  D Delete  Q Quit      │
╰──────────────────────────────────────────────────────────────╯
```

*All sizes displayed in the mockups are illustrative.*

### UI requirements

- Header: app name, disk capacity, used space, and status indicator.
- Sidebar: available storage categories.
- Main panel: current directory or category contents.
- Details panel: selected file or folder metadata.
- Footer: contextual keyboard shortcuts and operation status.
- Modal dialogs: confirmations, errors, and operation summaries.
- Scrollable lists with clear focus and highlighted selections.
- Adaptive layout for smaller terminal windows.

Use consistent icons, colors, borders, and spacing. Unicode symbols can be used where emojis cause terminal alignment issues.

## 4. Explorer — Primary Interaction

This is the most important feature.

When the user opens a category, they must see its directories and files, ordered from largest to smallest.

### Explorer screen

```text
╭──────────────────────────────────────────────────────────────╮
│ 📁 Xcode > DerivedData                                       │
│ Path: ~/Library/Developer/Xcode/DerivedData                  │
├──────────────────────────────────────────────────────────────┤
│     Name                   Size       Type       Status      │
│ ──────────────────────────────────────────────────────────── │
│ [ ] 📁 Rehabbit-xyz       12.8 GB     Folder     Review      │
│ [x] 📁 Kontigo-abc         8.2 GB     Folder     Safe        │
│ [ ] 📁 ExpoBuild           4.3 GB     Folder     Safe        │
│ [ ] 📄 build.db            1.1 GB     File       Review      │
│                                                              │
├──────────────────────────────────────────────────────────────┤
│ 📍 Selected: 8.2 GB     🗑 Queue: 1 item                     │
│ Enter Open  Space Select  I Info  D Delete  B Back           │
╰──────────────────────────────────────────────────────────────╯
```

### Required functionality

**Directory navigation**

- Enter a category, directory, or subdirectory.
- Navigate recursively down to individual files.
- Navigate backward without losing the current selection.
- Display breadcrumb navigation and the current absolute path.
- Expand and collapse folders where appropriate.
- Preserve scroll and focus position when returning to a previous screen.

**File inspection**

The selected item should display:

- File or directory name.
- Absolute filesystem path.
- Recursive total size for directories.
- File type.
- Last modified date.
- Cleanup classification: Safe, Review, or Protected.
- Relevant metadata, such as Git status for repositories.

Pressing `I` opens or focuses the details panel.

**Sorting**

- Default: largest to smallest.
- Optional: name, modification date, and type.
- Provide a quick text filter to find items within the current directory.

**Selection**

- Space selects or deselects a file or directory.
- Multiple items can be selected across categories.
- Selected items remain in a global cleanup queue.
- Selected size is updated immediately.
- Prevent double-counting if a parent directory and one of its children are both selected.

The user should be able to inspect an entire directory, remove some items from the selection, and delete only the desired items.

## 5. Scanning and Progress Feedback

Every potentially slow operation must be visible to the user.

**The interface must never appear frozen while scanning.**

### Scanning UI

```text
╭──────────────────────────────────────────────────────────────╮
│ 🔎 SCANNING DEVELOPER STORAGE                                │
├──────────────────────────────────────────────────────────────┤
│ ◉ Scanning Xcode DerivedData...                              │
│                                                              │
│ ⠋ Calculating directory sizes                                │
│                                                              │
│ Current path:                                                │
│ /Users/user/Library/Developer/Xcode/DerivedData/Rehabbit      │
│                                                              │
│ Directories scanned: 1,284                                   │
│ Files scanned:       8,492                                   │
│ Data identified:     18.4 GB                                 │
│                                                              │
│ [Esc] Cancel                                                 │
╰──────────────────────────────────────────────────────────────╯
```

### Requirements

- Use animated spinners during indeterminate operations.
- Show determinate progress bars only when reliable total progress is known.
- Show the currently scanned path.
- Display live counts of scanned files and directories.
- Show the current operation: scanning, calculating, inspecting, deleting, or refreshing.
- Display success, warning, error, and cancellation states.
- Support canceling a scan without crashing the application.
- Keep the UI responsive while background workers perform filesystem operations.
- Show partial results progressively when possible.

**Important:** Directory size calculation can be expensive. Cache scan results within the session, avoid repeated full-tree scans, and invalidate affected sizes after deletion.

Permissions errors and inaccessible directories must be reported rather than silently represented as empty results.

## 6. Cleanup Queue

Users should be able to select multiple items and review them before deletion.

### Queue screen

```text
╭──────────────────────────────────────────────────────────────╮
│ 🗑 CLEANUP QUEUE                                             │
├──────────────────────────────────────────────────────────────┤
│ ✓ Xcode/DerivedData/Kontigo       8.2 GB                     │
│ ✓ Python/project-a/.venv          2.1 GB                     │
│ ✓ Android/.gradle/caches          4.3 GB                     │
│                                                              │
│ Selected: 3 items                                            │
│ Total selected size: 14.6 GB                                 │
│                                                              │
│ [ Remove ]  [ Clear Queue ]  [ Delete Selected ]              │
╰──────────────────────────────────────────────────────────────╯
```

### Deletion behavior

Before deleting:

1. Validate every selected path.
2. Check whether the item still exists and whether its size changed.
3. Check protected-path and risk rules.
4. Display the full deletion plan and total selected size.
5. Require explicit confirmation.
6. Execute deletion with visible progress.
7. Show the result for every item, including failures.
8. Refresh affected categories and update disk usage.

For regular files and project directories, offer moving to Trash as the default reversible action.

For rebuildable caches, allow permanent deletion after confirmation.

Clearly explain that moving items to Trash does not immediately free disk space. Never report queued or trashed bytes as actual recovered disk capacity.

### Deletion progress

```text
🗑 Cleaning selected items...

✓ Removed Python/.venv         2.1 GB
✓ Removed Gradle caches        4.3 GB
⠋ Deleting DerivedData...

Current path:
~/Library/Developer/Xcode/DerivedData/Kontigo

Completed: 2 / 3
```

After completion, show actual disk space before and after the operation, alongside the results. Treat measured free-space changes as the source of truth rather than simply summing item sizes.

## 7. Safety Requirements

Existing deletion safeguards should be preserved and strengthened.

Classify items into three groups:

- **Safe:** Known rebuildable caches and temporary build artifacts. Still require confirmation.
- **Review:** Repositories, virtual environments, downloaded files, simulators, SDK components, and other data that may be important.
- **Protected:** System-managed assets, critical folders, system roots, and prohibited deletion targets.

### Additional constraints

- Never delete `/`, the home directory, `/System`, or other protected system paths.
- Never directly delete macOS-managed Simulator runtime assets under `/System/Library/AssetsV2`.
- Manage Simulator runtimes through Apple's supported tools.
- Inspect Git remote and uncommitted changes before allowing repository deletion.
- Do not assume a Git remote means every local file has been backed up.
- Docker cleanup must use Docker commands, not direct deletion of its internal storage.
- Do not execute the existing broad Docker prune operation with `--all --volumes` as an automatic default.
- Do not follow symlinks into unintended directories.
- Handle permission failures and partially completed deletions gracefully.
- Never use elevated privileges automatically.
- Nothing gets deleted just by navigating or scanning.

The TUI must not bypass these protections.

## 8. Keyboard Navigation

| Shortcut | Action |
|---|---|
| `↑ / ↓` | Move through items |
| `Enter` | Open directory or inspect file |
| `Space` | Select/deselect item |
| `Backspace / B` | Go back |
| `I` | View item details |
| `D` | Open deletion confirmation for selected items |
| `R` | Rescan current category |
| `/` | Search/filter current listing |
| `S` | Change sorting |
| `Tab` | Switch panels |
| `Esc` | Close modal or cancel operation |
| `?` | Help |
| `Q` | Quit application |

Keyboard shortcuts must appear in the footer and adapt to the current screen.

Mouse support through Crossterm is welcome but not required for the MVP.

## 9. Technical Architecture

Implementation structure:

- **CLI Entry Point:** Clap launches Ratatui when no subcommand is provided.
- **TUI Application:** Persistent Ratatui application owns navigation, state, dialogs, widgets, and input events.
- **Scanner Services:** Rust filesystem, Xcode, Android, Python, repository, cache, and Docker inspection logic.
- **Explorer State:** Tracks current path, navigation history, sorting, focus, and scan results.
- **Cleanup Queue:** Stores selected paths and calculated sizes, with deduplication and validation.
- **Deletion Service:** Executes approved cleanup operations safely and reports per-item results.

### Implementation details

Use:

- `ratatui` for layouts, tables, modals, progress/status views, and rendering.
- `crossterm` for keyboard, mouse, terminal lifecycle, and event polling.
- Rust standard-library filesystem/process APIs, `walkdir`, and Rayon for scanning.
- A macOS-compatible Trash integration for reversible deletion.

Move filesystem scans and long-running commands into background workers so rendering and keyboard input remain responsive.

Reuse existing functions such as `size_of`, `python_targets`, `safe_delete_target`, and the predefined Xcode/Android paths, refactoring their interfaces where necessary.

Do not build a new scanner from scratch unless the existing implementation cannot support interactive navigation or efficient size calculation.

## 10. MVP Scope and Acceptance Criteria

### Must have

- [x] `vibing-sweep` opens a persistent Ratatui interface.
- [x] Sidebar with all existing scanner categories.
- [x] Disk usage overview using real filesystem measurements.
- [x] Visible scanning loaders, current paths, counters, and operation statuses.
- [x] File and directory explorer with recursive navigation.
- [x] Listings sorted by size descending.
- [x] Full path and size visible during inspection.
- [x] Multi-selection across directories and categories.
- [x] Global cleanup queue with total selected size.
- [x] Safe deletion with explicit confirmation and per-item results.
- [x] Rescan and UI refresh without restarting.
- [x] Keyboard-first navigation.
- [x] Responsive terminal layout with consistent icons.
- [x] Existing Typer commands continue working from `legacy/python/`.

### Out of scope for MVP

- Cloud storage scanning.
- Automatic cleanup schedules.
- AI-based file classification.
- Background daemon.
- Disk usage history.
- Custom plugins.
- Complex configuration screens.
- Graphical desktop application outside the terminal.

## 11. Definition of Done

The feature is complete when a user can:

1. Run `vibing-sweep`.
2. See current disk usage and available cleanup categories.
3. Select Xcode and watch a live scan.
4. See folders sorted by size, with their paths and cleanup classifications.
5. Enter a directory and inspect individual files.
6. Select multiple files or folders.
7. Navigate to another category without losing selections.
8. Review all selections in a cleanup queue.
9. Confirm and execute the cleanup.
10. See which files were deleted, any errors, and the updated disk usage.
11. Continue navigating and scanning **without leaving the application**.

**Final implementation priority:** Optimize for a reliable, responsive, visually clear TUI. Reuse existing Python functionality, keep the architecture small, and do not introduce unnecessary features.
