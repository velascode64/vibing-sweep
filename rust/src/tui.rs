use std::{
    collections::BTreeMap,
    fs,
    io::{self, stdout},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result};
use crossterm::{
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, MouseButton, MouseEvent,
        MouseEventKind,
    },
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{
    Terminal,
    backend::CrosstermBackend,
    layout::{Constraint, Direction, Layout},
    style::{Color, Style},
    text::Line,
    widgets::{Block, Borders, Clear, List, ListItem, Paragraph, Row, Table, TableState},
};
use walkdir::WalkDir;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Classification {
    Safe,
    Review,
    Protected,
}

impl Classification {
    fn label(self) -> &'static str {
        match self {
            Self::Safe => "Safe",
            Self::Review => "Review",
            Self::Protected => "Protected",
        }
    }
}

#[derive(Clone, Debug)]
struct Item {
    label: Option<String>,
    path: PathBuf,
    size: u64,
    class: Classification,
    is_dir: bool,
    modified: Option<SystemTime>,
    git_info: Option<String>,
}

enum ScanEvent {
    Item(Item),
    Progress {
        path: PathBuf,
        files: u64,
        directories: u64,
        bytes: u64,
    },
    Error(String),
    Done,
}

enum CleanupEvent {
    Progress(String),
    Done {
        results: Vec<(PathBuf, String, bool)>,
        recovered: Option<u64>,
    },
}
impl Item {
    fn name(&self) -> String {
        if let Some(label) = &self.label {
            return label.clone();
        }
        self.path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("/")
            .to_owned()
    }
}

#[derive(Clone, Debug)]
struct Source {
    name: String,
    path: PathBuf,
}

#[derive(Clone, Debug)]
struct Category {
    name: String,
    sources: Vec<Source>,
}

#[derive(Clone, Copy, Debug)]
struct DiskUsage {
    total: u64,
    used: u64,
    free: u64,
}

#[derive(Clone, Debug)]
enum Screen {
    Dashboard,
    Browse { category: String, path: PathBuf },
    Queue,
    Confirm,
    Results,
    Cleaning,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SortMode {
    Size,
    Name,
    Modified,
    Type,
}

impl SortMode {
    fn next(self) -> Self {
        match self {
            Self::Size => Self::Name,
            Self::Name => Self::Modified,
            Self::Modified => Self::Type,
            Self::Type => Self::Size,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Size => "size",
            Self::Name => "name",
            Self::Modified => "modified",
            Self::Type => "type",
        }
    }
}

struct App {
    categories: Vec<Category>,
    screen: Screen,
    items: Vec<Item>,
    queue: BTreeMap<PathBuf, Item>,
    cursor: usize,
    status: String,
    loading: bool,
    rx: Option<Receiver<ScanEvent>>,
    cancel_scan: Option<Arc<AtomicBool>>,
    scan_files: u64,
    scan_directories: u64,
    scan_bytes: u64,
    last_click: Option<(usize, Instant)>,
    history: Vec<(String, PathBuf, usize)>,
    restore_cursor: Option<usize>,
    filter: String,
    filtering: bool,
    sort_mode: SortMode,
    help_open: bool,
    cleanup_results: Vec<String>,
    recovered: Option<u64>,
    disk: Option<DiskUsage>,
    cleanup_rx: Option<Receiver<CleanupEvent>>,
}

pub(crate) fn run() -> Result<()> {
    enable_raw_mode().context("enable terminal raw mode")?;
    let mut out = stdout();
    execute!(out, EnterAlternateScreen, EnableMouseCapture)?;
    let backend = CrosstermBackend::new(out);
    let mut terminal = Terminal::new(backend)?;
    let result = event_loop(&mut terminal);
    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        DisableMouseCapture,
        LeaveAlternateScreen
    )?;
    terminal.show_cursor()?;
    result
}

fn event_loop(terminal: &mut Terminal<CrosstermBackend<io::Stdout>>) -> Result<()> {
    let mut app = App::new();
    app.scan_dashboard();
    loop {
        app.receive_scan();
        app.receive_cleanup();
        terminal.draw(|frame| render(frame, &app))?;
        if !event::poll(Duration::from_millis(80))? {
            continue;
        }
        match event::read()? {
            Event::Key(key) if app.handle_key(key.code)? => return Ok(()),
            Event::Mouse(mouse) => app.handle_mouse(mouse),
            _ => {}
        }
    }
}

impl App {
    fn new() -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"));
        let source = |name: &str, path: PathBuf| Source {
            name: name.into(),
            path,
        };
        let categories = vec![
            Category {
                name: "Xcode".into(),
                sources: vec![
                    source(
                        "DerivedData",
                        home.join("Library/Developer/Xcode/DerivedData"),
                    ),
                    source(
                        "iOS DeviceSupport",
                        home.join("Library/Developer/Xcode/iOS DeviceSupport"),
                    ),
                    source(
                        "Simulator Caches",
                        home.join("Library/Developer/CoreSimulator/Caches"),
                    ),
                    source(
                        "Simulator Devices",
                        home.join("Library/Developer/CoreSimulator/Devices"),
                    ),
                    source(
                        "Managed Simulator Runtimes (protected)",
                        PathBuf::from(
                            "/System/Library/AssetsV2/com_apple_MobileAsset_iOSSimulatorRuntime",
                        ),
                    ),
                ],
            },
            Category {
                name: "Android".into(),
                sources: vec![
                    source("Gradle caches", home.join(".gradle/caches")),
                    source("Gradle wrapper", home.join(".gradle/wrapper/dists")),
                    source("Android cache", home.join(".android/cache")),
                    source("AVDs", home.join(".android/avd")),
                    source("NDK", home.join("Library/Android/sdk/ndk")),
                    source("Build tools", home.join("Library/Android/sdk/build-tools")),
                ],
            },
            Category {
                name: "Python".into(),
                sources: vec![source(
                    "Developer projects",
                    home.join("developer-projects"),
                )],
            },
            Category {
                name: "Repositories".into(),
                sources: vec![source(
                    "Developer projects",
                    home.join("developer-projects"),
                )],
            },
            Category {
                name: "Docker".into(),
                sources: vec![source(
                    "Docker Desktop data (protected)",
                    home.join("Library/Containers/com.docker.docker"),
                )],
            },
            Category {
                name: "Caches".into(),
                sources: vec![source("User Caches", home.join("Library/Caches"))],
            },
            Category {
                name: "Large Files".into(),
                sources: vec![
                    source("Downloads", home.join("Downloads")),
                    source("Developer projects", home.join("developer-projects")),
                ],
            },
        ];
        Self {
            categories,
            screen: Screen::Dashboard,
            items: vec![],
            queue: BTreeMap::new(),
            cursor: 0,
            status: "Ready".into(),
            loading: false,
            rx: None,
            cancel_scan: None,
            scan_files: 0,
            scan_directories: 0,
            scan_bytes: 0,
            last_click: None,
            history: Vec::new(),
            restore_cursor: None,
            filter: String::new(),
            filtering: false,
            sort_mode: SortMode::Size,
            help_open: false,
            cleanup_results: Vec::new(),
            recovered: None,
            disk: disk_usage(&home),
            cleanup_rx: None,
        }
    }
    fn scan_dashboard(&mut self) {
        self.cancel_active_scan();
        self.loading = true;
        self.history.clear();
        self.filter.clear();
        self.filtering = false;
        self.items.clear();
        self.disk = std::env::var_os("HOME")
            .map(PathBuf::from)
            .and_then(|home| disk_usage(&home));
        self.status = "Scanning storage overview…".into();
        self.cursor = 0;
        let categories = self.categories.clone();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let cancelled = Arc::new(AtomicBool::new(false));
        self.cancel_scan = Some(Arc::clone(&cancelled));
        thread::spawn(move || {
            let mut directories = 0;
            let mut bytes = 0;
            for category in categories {
                if cancelled.load(Ordering::Relaxed) {
                    break;
                }
                if category.name == "Docker" {
                    let path = category
                        .sources
                        .first()
                        .map(|source| source.path.clone())
                        .unwrap_or_default();
                    directories += 1;
                    let _ = tx.send(ScanEvent::Item(Item {
                        label: Some(category.name),
                        path: path.clone(),
                        size: 0,
                        class: Classification::Protected,
                        is_dir: true,
                        modified: None,
                        git_info: None,
                    }));
                    let _ = tx.send(ScanEvent::Progress {
                        path,
                        files: 0,
                        directories,
                        bytes,
                    });
                    continue;
                }
                let mut total = 0;
                let mut first = PathBuf::new();
                for source in category.sources {
                    if cancelled.load(Ordering::Relaxed) {
                        break;
                    }
                    if first.as_os_str().is_empty() {
                        first = source.path.clone();
                    }
                    if !source.path.exists() {
                        continue;
                    }
                    if let Ok(Some(item)) = item_for(source.path.clone(), &cancelled) {
                        total += item.size;
                    }
                }
                directories += 1;
                bytes += total;
                let _ = tx.send(ScanEvent::Item(Item {
                    label: Some(category.name),
                    path: first.clone(),
                    size: total,
                    class: Classification::Review,
                    is_dir: true,
                    modified: None,
                    git_info: None,
                }));
                let _ = tx.send(ScanEvent::Progress {
                    path: first,
                    files: 0,
                    directories,
                    bytes,
                });
            }
            let _ = tx.send(ScanEvent::Done);
        });
    }
    fn scan_category(&mut self, category_name: String) {
        if category_name == "Docker" {
            self.scan_docker();
            return;
        }
        if category_name == "Python" {
            self.scan_python_artifacts();
            return;
        }
        if category_name == "Repositories" {
            self.scan_repositories();
            return;
        }
        if category_name == "Large Files" {
            self.scan_large_files();
            return;
        }
        let Some(category) = self
            .categories
            .iter()
            .find(|category| category.name == category_name)
            .cloned()
        else {
            return;
        };
        self.cancel_active_scan();
        self.loading = true;
        self.filter.clear();
        self.filtering = false;
        self.items.clear();
        self.cursor = 0;
        self.scan_files = 0;
        self.scan_directories = 0;
        self.scan_bytes = 0;
        self.status = format!("Scanning {category_name} storage locations…");
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let cancelled = Arc::new(AtomicBool::new(false));
        self.cancel_scan = Some(Arc::clone(&cancelled));
        let display_path = category
            .sources
            .first()
            .map(|source| source.path.clone())
            .unwrap_or_default();
        thread::spawn(move || {
            let files = 0;
            let mut directories = 0;
            let mut bytes = 0;
            for source in category.sources {
                if cancelled.load(Ordering::Relaxed) {
                    break;
                }
                if !source.path.exists() {
                    continue;
                }
                match item_for(source.path.clone(), &cancelled) {
                    Ok(Some(mut item)) => {
                        item.label = Some(source.name);
                        directories += 1;
                        bytes += item.size;
                        let current = item.path.clone();
                        let _ = tx.send(ScanEvent::Item(item));
                        let _ = tx.send(ScanEvent::Progress {
                            path: current,
                            files,
                            directories,
                            bytes,
                        });
                    }
                    Ok(None) => {}
                    Err(error) => {
                        let _ = tx.send(ScanEvent::Error(error.to_string()));
                    }
                }
            }
            let _ = tx.send(ScanEvent::Done);
        });
        self.screen = Screen::Browse {
            category: category_name,
            path: display_path,
        };
    }
    fn scan_docker(&mut self) {
        self.cancel_active_scan();
        self.loading = true;
        self.filter.clear();
        self.filtering = false;
        self.items.clear();
        self.cursor = 0;
        self.status = "Inspecting Docker using docker system df…".into();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        thread::spawn(move || {
            match Command::new("docker")
                .args(["system", "df", "--format", "{{.Type}}|{{.Size}}"])
                .output()
            {
                Ok(output) if output.status.success() => {
                    for line in String::from_utf8_lossy(&output.stdout).lines() {
                        let (kind, size) = line.split_once('|').unwrap_or((line, "unknown"));
                        let item = Item {
                            label: Some(format!("{kind}: {size}")),
                            path: PathBuf::from(format!("docker://{kind}")),
                            size: 0,
                            class: Classification::Protected,
                            is_dir: false,
                            modified: None,
                            git_info: None,
                        };
                        let _ = tx.send(ScanEvent::Item(item));
                    }
                }
                Ok(output) => {
                    let _ = tx.send(ScanEvent::Error(
                        String::from_utf8_lossy(&output.stderr).trim().to_owned(),
                    ));
                }
                Err(error) => {
                    let _ = tx.send(ScanEvent::Error(format!(
                        "Docker Desktop is unavailable: {error}"
                    )));
                }
            }
            let _ = tx.send(ScanEvent::Done);
        });
        self.screen = Screen::Browse {
            category: "Docker".into(),
            path: PathBuf::from("docker system df"),
        };
    }
    fn scan_python_artifacts(&mut self) {
        self.scan_named_directories("Python", |path| {
            matches!(
                path.file_name().and_then(|name| name.to_str()),
                Some(".venv" | "venv" | "env" | "__pycache__")
            )
        });
    }
    fn scan_repositories(&mut self) {
        self.scan_named_directories("Repositories", |path| path.join(".git").exists());
    }
    fn scan_named_directories<F>(&mut self, category: &str, matches: F)
    where
        F: Fn(&Path) -> bool + Send + 'static,
    {
        self.cancel_active_scan();
        self.loading = true;
        self.filter.clear();
        self.filtering = false;
        self.items.clear();
        self.cursor = 0;
        self.scan_files = 0;
        self.scan_directories = 0;
        self.scan_bytes = 0;
        self.status = format!("Finding {category} artifacts…");
        let root = self
            .categories
            .iter()
            .find(|entry| entry.name == category)
            .and_then(|entry| entry.sources.first())
            .map(|source| source.path.clone())
            .unwrap_or_default();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let cancelled = Arc::new(AtomicBool::new(false));
        self.cancel_scan = Some(Arc::clone(&cancelled));
        let title = category.to_owned();
        let display_root = root.clone();
        thread::spawn(move || {
            let mut files = 0;
            let mut directories = 0;
            let mut bytes = 0;
            for entry in WalkDir::new(&root)
                .follow_links(false)
                .into_iter()
                .filter_entry(|entry| !entry.file_name().to_string_lossy().starts_with(".git"))
            {
                if cancelled.load(Ordering::Relaxed) {
                    break;
                }
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(error) => {
                        let _ = tx.send(ScanEvent::Error(error.to_string()));
                        continue;
                    }
                };
                if !entry.file_type().is_dir() {
                    files += 1;
                    continue;
                }
                directories += 1;
                let path = entry.path();
                if !matches(path) {
                    continue;
                }
                match item_for(path.to_path_buf(), &cancelled) {
                    Ok(Some(item)) => {
                        bytes += item.size;
                        let current = item.path.clone();
                        let _ = tx.send(ScanEvent::Item(item));
                        let _ = tx.send(ScanEvent::Progress {
                            path: current,
                            files,
                            directories,
                            bytes,
                        });
                    }
                    Ok(None) => {}
                    Err(error) => {
                        let _ = tx.send(ScanEvent::Error(error.to_string()));
                    }
                }
            }
            let _ = tx.send(ScanEvent::Done);
        });
        self.screen = Screen::Browse {
            category: title,
            path: display_root,
        };
    }
    fn scan_large_files(&mut self) {
        self.cancel_active_scan();
        self.loading = true;
        self.filter.clear();
        self.filtering = false;
        self.items.clear();
        self.cursor = 0;
        self.scan_files = 0;
        self.scan_directories = 0;
        self.scan_bytes = 0;
        self.status = "Scanning files at least 512 MB…".into();
        let roots = self
            .categories
            .iter()
            .find(|category| category.name == "Large Files")
            .map(|category| {
                category
                    .sources
                    .iter()
                    .map(|source| source.path.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let cancelled = Arc::new(AtomicBool::new(false));
        self.cancel_scan = Some(Arc::clone(&cancelled));
        thread::spawn(move || {
            let minimum = 512 * 1024 * 1024;
            let mut files = 0;
            let mut directories = 0;
            let mut bytes = 0;
            for root in roots {
                for entry in WalkDir::new(&root).follow_links(false).into_iter() {
                    if cancelled.load(Ordering::Relaxed) {
                        let _ = tx.send(ScanEvent::Done);
                        return;
                    }
                    let entry = match entry {
                        Ok(entry) => entry,
                        Err(error) => {
                            let _ = tx.send(ScanEvent::Error(error.to_string()));
                            continue;
                        }
                    };
                    if entry.file_type().is_dir() {
                        directories += 1;
                        continue;
                    }
                    if !entry.file_type().is_file() {
                        continue;
                    }
                    files += 1;
                    let metadata = match entry.metadata() {
                        Ok(metadata) => metadata,
                        Err(error) => {
                            let _ = tx.send(ScanEvent::Error(error.to_string()));
                            continue;
                        }
                    };
                    bytes += metadata.len();
                    if metadata.len() >= minimum {
                        let path = entry.into_path();
                        let _ = tx.send(ScanEvent::Item(Item {
                            label: None,
                            class: classify(&path),
                            path: path.clone(),
                            size: metadata.len(),
                            is_dir: false,
                            modified: metadata.modified().ok(),
                            git_info: None,
                        }));
                    }
                    if files % 200 == 0 {
                        let _ = tx.send(ScanEvent::Progress {
                            path: root.clone(),
                            files,
                            directories,
                            bytes,
                        });
                    }
                }
            }
            let _ = tx.send(ScanEvent::Done);
        });
        self.screen = Screen::Browse {
            category: "Large Files".into(),
            path: PathBuf::from("Downloads + developer-projects"),
        };
    }
    fn scan_path(&mut self, category: String, path: PathBuf) {
        self.cancel_active_scan();
        self.loading = true;
        self.filter.clear();
        self.filtering = false;
        self.status = format!("Scanning {}…", path.display());
        self.cursor = 0;
        self.items.clear();
        self.scan_files = 0;
        self.scan_directories = 0;
        self.scan_bytes = 0;
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let scan_path = path.clone();
        let cancelled = Arc::new(AtomicBool::new(false));
        self.cancel_scan = Some(Arc::clone(&cancelled));
        thread::spawn(move || {
            let children = match fs::read_dir(&scan_path) {
                Ok(entries) => entries,
                Err(error) => {
                    let _ = tx.send(ScanEvent::Error(format!(
                        "{}: {error}",
                        scan_path.display()
                    )));
                    let _ = tx.send(ScanEvent::Done);
                    return;
                }
            };
            let mut files = 0;
            let mut directories = 0;
            let mut bytes = 0;
            for entry in children.flatten() {
                if cancelled.load(Ordering::Relaxed) {
                    break;
                }
                match item_for(entry.path(), &cancelled) {
                    Ok(Some(item)) => {
                        if item.is_dir {
                            directories += 1;
                        } else {
                            files += 1;
                        }
                        bytes += item.size;
                        let current = item.path.clone();
                        let _ = tx.send(ScanEvent::Item(item));
                        let _ = tx.send(ScanEvent::Progress {
                            path: current,
                            files,
                            directories,
                            bytes,
                        });
                    }
                    Ok(None) => {}
                    Err(error) => {
                        let _ = tx.send(ScanEvent::Error(error.to_string()));
                    }
                }
            }
            let _ = tx.send(ScanEvent::Done);
        });
        self.screen = Screen::Browse { category, path };
    }
    fn receive_scan(&mut self) {
        let events: Vec<_> = self
            .rx
            .as_ref()
            .map(|rx| rx.try_iter().collect())
            .unwrap_or_default();
        for event in events {
            match event {
                ScanEvent::Item(item) => {
                    self.items.push(item);
                    self.sort_items();
                }
                ScanEvent::Progress {
                    path,
                    files,
                    directories,
                    bytes,
                } => {
                    self.scan_files = files;
                    self.scan_directories = directories;
                    self.scan_bytes = bytes;
                    self.status = format!(
                        "Scanning {} · {directories} folders · {files} files · {}",
                        path.display(),
                        human(bytes)
                    );
                }
                ScanEvent::Error(message) => self.status = format!("Warning: {message}"),
                ScanEvent::Done => {
                    self.loading = false;
                    self.cancel_scan = None;
                    self.rx = None;
                    self.status = format!(
                        "Scanned {} items · {} folders · {} files",
                        self.items.len(),
                        self.scan_directories,
                        self.scan_files
                    );
                    if let Some(cursor) = self.restore_cursor.take() {
                        self.cursor = cursor;
                        self.clamp_cursor();
                    }
                    break;
                }
            }
        }
    }
    fn cancel_active_scan(&mut self) {
        if let Some(cancelled) = &self.cancel_scan {
            cancelled.store(true, Ordering::Relaxed);
        }
    }
    fn selected(&self) -> Option<&Item> {
        self.visible_indices()
            .get(self.cursor)
            .and_then(|index| self.items.get(*index))
    }
    fn visible_indices(&self) -> Vec<usize> {
        let filter = self.filter.to_lowercase();
        self.items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| {
                (filter.is_empty()
                    || item.name().to_lowercase().contains(&filter)
                    || item.path.to_string_lossy().to_lowercase().contains(&filter))
                .then_some(index)
            })
            .collect()
    }
    fn clamp_cursor(&mut self) {
        self.cursor = self
            .cursor
            .min(self.visible_indices().len().saturating_sub(1));
    }
    fn sort_items(&mut self) {
        match self.sort_mode {
            SortMode::Size => self.items.sort_by(|a, b| b.size.cmp(&a.size)),
            SortMode::Name => self.items.sort_by_key(|item| item.name().to_lowercase()),
            SortMode::Modified => self
                .items
                .sort_by_key(|item| std::cmp::Reverse(item.modified)),
            SortMode::Type => self
                .items
                .sort_by_key(|item| (!item.is_dir, item.name().to_lowercase())),
        }
        self.clamp_cursor();
    }
    fn handle_key(&mut self, key: KeyCode) -> Result<bool> {
        if matches!(self.screen, Screen::Confirm) {
            return self.confirm_key(key);
        }
        if matches!(self.screen, Screen::Cleaning) {
            return Ok(key == KeyCode::Char('q'));
        }
        if matches!(self.screen, Screen::Results) {
            if matches!(key, KeyCode::Esc | KeyCode::Enter | KeyCode::Char('b')) {
                self.show_queue();
            }
            return Ok(matches!(key, KeyCode::Char('q')));
        }
        if self.help_open {
            if matches!(key, KeyCode::Esc | KeyCode::Enter | KeyCode::Char('?')) {
                self.help_open = false;
            }
            return Ok(false);
        }
        if self.filtering {
            match key {
                KeyCode::Esc => {
                    self.filtering = false;
                    self.status = "Filter ready".into();
                }
                KeyCode::Enter => {
                    self.filtering = false;
                    self.status = format!("Filter: {}", self.filter);
                }
                KeyCode::Backspace => {
                    self.filter.pop();
                    self.clamp_cursor();
                }
                KeyCode::Char(character) => {
                    self.filter.push(character);
                    self.clamp_cursor();
                }
                _ => {}
            }
            return Ok(false);
        }
        if self.loading && key == KeyCode::Esc {
            self.cancel_active_scan();
            self.status = "Scan cancellation requested".into();
            return Ok(false);
        }
        match key {
            KeyCode::Char('q') => return Ok(true),
            KeyCode::Down => {
                if self.cursor + 1 < self.visible_indices().len() {
                    self.cursor += 1;
                }
            }
            KeyCode::Up => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Char('r') => match self.screen.clone() {
                Screen::Browse { category, path } => self.scan_path(category, path),
                Screen::Dashboard => self.scan_dashboard(),
                Screen::Queue => self.show_queue(),
                Screen::Results => self.show_queue(),
                Screen::Cleaning => {}
                Screen::Confirm => {}
            },
            KeyCode::Enter => self.open(),
            KeyCode::Char(' ') => self.toggle_queue(),
            KeyCode::Char('d') => {
                if !self.queue.is_empty() {
                    self.screen = Screen::Confirm;
                    self.status = "Confirm deletion: Y / N".into();
                }
            }
            KeyCode::Esc if !self.filter.is_empty() => {
                self.filter.clear();
                self.clamp_cursor();
                self.status = "Filter cleared".into();
            }
            KeyCode::Backspace | KeyCode::Char('b') => self.back(),
            KeyCode::Char('s') => {
                self.sort_mode = self.sort_mode.next();
                self.sort_items();
                self.status = format!("Sorted by {}", self.sort_mode.label());
            }
            KeyCode::Char('/') => {
                self.filtering = true;
                self.status = "Filter: type to search · Enter applies · Esc closes".into();
            }
            KeyCode::Char('?') => self.help_open = true,
            KeyCode::Char('1') => self.scan_dashboard(),
            KeyCode::Char('2') => self.show_queue(),
            KeyCode::Char('i') => {
                if let Some(item) = self.selected() {
                    self.status = format!(
                        "{} · {} · {}",
                        item.path.display(),
                        human(item.size),
                        item.class.label()
                    );
                }
            }
            _ => {}
        };
        Ok(false)
    }
    fn handle_mouse(&mut self, mouse: MouseEvent) {
        if matches!(self.screen, Screen::Confirm) {
            return;
        }
        match mouse.kind {
            MouseEventKind::ScrollDown => {
                if self.cursor + 1 < self.visible_indices().len() {
                    self.cursor += 1;
                }
            }
            MouseEventKind::ScrollUp => self.cursor = self.cursor.saturating_sub(1),
            MouseEventKind::Down(MouseButton::Left) if mouse.column < 20 && mouse.row >= 6 => {
                match mouse.row - 6 {
                    0 => self.scan_dashboard(),
                    1 => self.show_queue(),
                    index if (2..9).contains(&index) => {
                        if let Some(category) = self.categories.get((index - 2) as usize) {
                            self.scan_category(category.name.clone());
                        }
                    }
                    _ => {}
                }
            }
            MouseEventKind::Down(button) if mouse.column >= 20 && mouse.row >= 7 => {
                let visible = self.visible_indices();
                let index = (mouse.row - 7) as usize;
                if index >= visible.len() {
                    return;
                }
                if button == MouseButton::Right {
                    self.cursor = index;
                    self.toggle_queue();
                    return;
                }
                if button == MouseButton::Left {
                    let now = Instant::now();
                    let double_click = self.last_click.is_some_and(|(last, at)| {
                        last == index && now.duration_since(at) < Duration::from_millis(450)
                    });
                    self.cursor = index;
                    self.last_click = Some((index, now));
                    if double_click {
                        self.open();
                    }
                }
            }
            _ => {}
        }
    }
    fn confirm_key(&mut self, key: KeyCode) -> Result<bool> {
        match key {
            KeyCode::Char('y') | KeyCode::Enter => {
                self.start_cleanup();
            }
            KeyCode::Char('n') | KeyCode::Esc => {
                self.screen = Screen::Queue;
                self.status = "Cleanup cancelled".into();
            }
            KeyCode::Char('q') => return Ok(true),
            _ => {}
        };
        Ok(false)
    }
    fn open(&mut self) {
        let Some(item) = self.selected().cloned() else {
            return;
        };
        match self.screen.clone() {
            Screen::Dashboard => {
                if let Some(name) = self.selected().map(Item::name) {
                    self.scan_category(name);
                }
            }
            Screen::Browse { category, path } if item.is_dir => {
                self.history.push((category.clone(), path, self.cursor));
                self.scan_path(category, item.path);
            }
            _ => self.status = item.path.display().to_string(),
        }
    }
    fn toggle_queue(&mut self) {
        let Some(item) = self.selected().cloned() else {
            return;
        };
        if item.class == Classification::Protected {
            self.status = "Protected items cannot be queued".into();
            return;
        }
        if self.queue.remove(&item.path).is_none() {
            if self
                .queue
                .keys()
                .any(|queued| item.path.starts_with(queued))
            {
                self.status = "A parent folder is already in the queue".into();
                return;
            }
            self.queue
                .retain(|queued, _| !queued.starts_with(&item.path));
            self.queue.insert(item.path.clone(), item);
            self.status = "Added to cleanup queue".into();
        } else {
            self.status = "Removed from cleanup queue".into();
        }
    }
    fn show_queue(&mut self) {
        self.items = self.queue.values().cloned().collect();
        self.screen = Screen::Queue;
        self.cursor = 0;
        self.status = format!("Queue: {} items", self.items.len());
    }
    fn back(&mut self) {
        match self.screen.clone() {
            Screen::Browse { .. } => {
                if let Some((category, path, cursor)) = self.history.pop() {
                    self.restore_cursor = Some(cursor);
                    self.scan_path(category, path);
                } else {
                    self.scan_dashboard();
                }
            }
            Screen::Queue => self.scan_dashboard(),
            Screen::Results => self.show_queue(),
            _ => {}
        }
    }
    fn start_cleanup(&mut self) {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        let targets: Vec<_> = self.queue.values().cloned().collect();
        self.cleanup_results.clear();
        self.status = format!("Cleaning 0/{}…", targets.len());
        let (tx, rx) = mpsc::channel();
        self.cleanup_rx = Some(rx);
        self.screen = Screen::Cleaning;
        thread::spawn(move || {
            let total = targets.len();
            let before = free_space(&home);
            let mut results = Vec::new();
            for (index, item) in targets.into_iter().enumerate() {
                let _ = tx.send(CleanupEvent::Progress(format!(
                    "Cleaning {}/{}: {}",
                    index + 1,
                    total,
                    item.path.display()
                )));
                let result = cleanup_item(&item, &home);
                match result {
                    Ok(message) => results.push((item.path, message, true)),
                    Err(error) => results.push((item.path, error.to_string(), false)),
                }
            }
            let recovered = before
                .zip(free_space(&home))
                .map(|(before, after)| after.saturating_sub(before));
            let _ = tx.send(CleanupEvent::Done { results, recovered });
        });
    }
    fn receive_cleanup(&mut self) {
        let events: Vec<_> = self
            .cleanup_rx
            .as_ref()
            .map(|rx| rx.try_iter().collect())
            .unwrap_or_default();
        for event in events {
            match event {
                CleanupEvent::Progress(status) => self.status = status,
                CleanupEvent::Done { results, recovered } => {
                    for (path, message, success) in results {
                        self.cleanup_results.push(format!(
                            "{} {}",
                            if success { "✓" } else { "✗" },
                            message
                        ));
                        if success {
                            self.queue.remove(&path);
                        }
                    }
                    self.recovered = recovered;
                    let home = std::env::var_os("HOME")
                        .map(PathBuf::from)
                        .unwrap_or_default();
                    self.disk = disk_usage(&home);
                    self.status = format!(
                        "Cleanup complete · {} item(s) processed",
                        self.cleanup_results.len()
                    );
                    self.cleanup_rx = None;
                    self.screen = Screen::Results;
                    break;
                }
            }
        }
    }
}

fn cleanup_item(item: &Item, home: &Path) -> Result<String> {
    let class = validate_delete_target(&item.path, home)?;
    let current_size = path_size(&item.path)?;
    if current_size != item.size {
        anyhow::bail!(
            "{} — size changed since selection (was {}, now {})",
            item.path.display(),
            human(item.size),
            human(current_size)
        );
    }
    if class == Classification::Safe {
        remove(&item.path)?;
        Ok(format!("Deleted permanently: {}", item.path.display()))
    } else {
        let trash = home.join(".Trash");
        fs::create_dir_all(&trash)?;
        let dest = available_trash_path(&trash, &item.name());
        fs::rename(&item.path, &dest)
            .with_context(|| format!("move {} to Trash", item.path.display()))?;
        Ok(format!("Moved to Trash: {}", item.path.display()))
    }
}

fn free_space(path: &Path) -> Option<u64> {
    let output = Command::new("df")
        .args(["-kP", &path.to_string_lossy()])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let line = String::from_utf8_lossy(&output.stdout)
        .lines()
        .nth(1)?
        .to_owned();
    line.split_whitespace()
        .nth(3)?
        .parse::<u64>()
        .ok()
        .map(|kilobytes| kilobytes * 1024)
}

fn disk_usage(path: &Path) -> Option<DiskUsage> {
    let output = Command::new("df").arg("-kP").arg(path).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let line = String::from_utf8_lossy(&output.stdout)
        .lines()
        .nth(1)?
        .to_owned();
    let columns: Vec<_> = line.split_whitespace().collect();
    let total = columns.get(1)?.parse::<u64>().ok()? * 1024;
    let used = columns.get(2)?.parse::<u64>().ok()? * 1024;
    let free = columns.get(3)?.parse::<u64>().ok()? * 1024;
    Some(DiskUsage { total, used, free })
}

fn validate_delete_target(path: &Path, home: &Path) -> Result<Classification> {
    let resolved = path
        .canonicalize()
        .with_context(|| format!("resolve {}", path.display()))?;
    if resolved == Path::new("/") || resolved == home || resolved.starts_with("/System") {
        anyhow::bail!("refusing to delete protected path: {}", resolved.display());
    }
    let class = classify(&resolved);
    if class == Classification::Protected {
        anyhow::bail!("refusing to delete protected path: {}", resolved.display());
    }
    Ok(class)
}

fn path_size(path: &Path) -> Result<u64> {
    let metadata =
        fs::symlink_metadata(path).with_context(|| format!("read metadata: {}", path.display()))?;
    if metadata.file_type().is_symlink() {
        anyhow::bail!("refusing symbolic link: {}", path.display());
    }
    if metadata.is_file() {
        return Ok(metadata.len());
    }
    let mut total = 0;
    for entry in WalkDir::new(path).follow_links(false).into_iter() {
        let entry = entry.with_context(|| format!("walk {}", path.display()))?;
        if entry.file_type().is_file() {
            total += entry
                .metadata()
                .with_context(|| format!("read metadata: {}", entry.path().display()))?
                .len();
        }
    }
    Ok(total)
}

fn available_trash_path(trash: &Path, name: &str) -> PathBuf {
    let base = trash.join(name);
    if !base.exists() {
        return base;
    }
    let candidate = Path::new(name);
    let stem = candidate
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or(name);
    let extension = candidate
        .extension()
        .and_then(|value| value.to_str())
        .map(|value| format!(".{value}"))
        .unwrap_or_default();
    (1..)
        .map(|suffix| trash.join(format!("{stem} {suffix}{extension}")))
        .find(|path| !path.exists())
        .unwrap_or(base)
}

fn item_for(path: PathBuf, cancelled: &AtomicBool) -> Result<Option<Item>> {
    let metadata = fs::symlink_metadata(&path)
        .with_context(|| format!("read metadata: {}", path.display()))?;
    if metadata.file_type().is_symlink() {
        return Ok(None);
    }
    let is_dir = metadata.is_dir();
    let size = if is_dir {
        let mut total = 0;
        for entry in WalkDir::new(&path).follow_links(false).into_iter() {
            if cancelled.load(Ordering::Relaxed) {
                return Ok(None);
            }
            let entry = match entry {
                Ok(entry) => entry,
                Err(_) => continue,
            };
            if entry.file_type().is_file() {
                if let Ok(metadata) = entry.metadata() {
                    total += metadata.len();
                }
            }
        }
        total
    } else {
        metadata.len()
    };
    let git_info = git_info(&path, is_dir);
    Ok(Some(Item {
        label: None,
        class: classify(&path),
        path,
        size,
        is_dir,
        modified: metadata.modified().ok(),
        git_info,
    }))
}

fn git_info(path: &Path, is_dir: bool) -> Option<String> {
    if !is_dir || !path.join(".git").exists() {
        return None;
    }
    let remote = Command::new("git")
        .args(["-C", &path.to_string_lossy(), "remote", "get-url", "origin"])
        .output()
        .ok();
    let has_remote = remote.is_some_and(|output| output.status.success());
    let status = Command::new("git")
        .args(["-C", &path.to_string_lossy(), "status", "--porcelain"])
        .output()
        .ok();
    let dirty = status.is_some_and(|output| !output.stdout.is_empty());
    Some(format!(
        "Git remote: {} · uncommitted changes: {}",
        if has_remote { "yes" } else { "no" },
        if dirty { "yes" } else { "no" }
    ))
}
fn classify(path: &Path) -> Classification {
    let text = path.to_string_lossy();
    if text.starts_with("/System/")
        || text == "/"
        || text.contains("/Library/Containers/com.docker.docker")
    {
        Classification::Protected
    } else if text.contains("/Library/Caches/")
        || text.contains("/DerivedData/")
        || text.contains("/CoreSimulator/Caches/")
        || text.contains("/.gradle/caches")
        || text.contains("/.gradle/wrapper/dists")
        || text.contains("/.android/cache")
        || text.ends_with("__pycache__")
    {
        Classification::Safe
    } else {
        Classification::Review
    }
}
fn remove(path: &Path) -> Result<()> {
    if path.is_dir() {
        fs::remove_dir_all(path).with_context(|| format!("delete {}", path.display()))?;
    } else {
        fs::remove_file(path).with_context(|| format!("delete {}", path.display()))?;
    }
    Ok(())
}
fn human(size: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut n = size as f64;
    let mut i = 0;
    while n >= 1024.0 && i < 4 {
        n /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{size} B")
    } else {
        format!("{n:.1} {}", U[i])
    }
}
fn modified_label(value: Option<SystemTime>) -> String {
    value
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs().to_string())
        .unwrap_or_else(|| "unknown".to_owned())
}

fn render(frame: &mut ratatui::Frame, app: &App) {
    let area = frame.area();
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(5),
            Constraint::Min(5),
            Constraint::Length(3),
        ])
        .split(area);
    let disk = app
        .disk
        .map(|disk| {
            format!(
                "Mac Storage  {} / {} used · {} free",
                human(disk.used),
                human(disk.total),
                human(disk.free)
            )
        })
        .unwrap_or_else(|| "Mac Storage  unavailable".to_owned());
    frame.render_widget(
        Paragraph::new(Line::from(format!(
            "🧹 VIBING SWEEP   • {}\n{}   • Queue: {} item(s), {}\n{}",
            if app.loading { "Scanning" } else { "Ready" },
            disk,
            app.queue.len(),
            human(app.queue.values().map(|item| item.size).sum()),
            if app.loading {
                "◌ Calculating sizes in background…"
            } else {
                "✓ Ready"
            },
        )))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(if app.loading { "Scanning" } else { "Ready" }),
        ),
        chunks[0],
    );
    let body = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(20), Constraint::Min(40)])
        .split(chunks[1]);
    let side = List::new(
        [
            "1 Dashboard",
            "2 Queue",
            "Xcode",
            "Android",
            "Python",
            "Repositories",
            "Docker",
            "Caches",
            "Large Files",
        ]
        .iter()
        .map(|s| ListItem::new(*s))
        .collect::<Vec<_>>(),
    )
    .block(Block::default().borders(Borders::ALL).title("Storage"));
    frame.render_widget(side, body[0]);
    let title = match &app.screen {
        Screen::Dashboard => "Storage overview".to_owned(),
        Screen::Browse { category, path } => {
            format!("{category} › {}", path.display())
        }
        Screen::Queue => "Cleanup queue".to_owned(),
        Screen::Confirm => "Confirm cleanup".to_owned(),
        Screen::Results => "Cleanup results".to_owned(),
        Screen::Cleaning => "Cleaning selected items".to_owned(),
    };
    render_explorer(frame, app, body[1], &title);
    let footer = if matches!(app.screen, Screen::Confirm) {
        "Y/Enter delete  N/Esc cancel"
    } else {
        "↑↓/wheel Navigate · Enter/double-click Open · Space/right-click Select · B Back · I Info\nD Delete · R Rescan · S Sort · 1 Dashboard · 2 Queue · Q Quit"
    };
    frame.render_widget(
        Paragraph::new(format!("{}\n{}", app.status, footer))
            .block(Block::default().borders(Borders::ALL)),
        chunks[2],
    );
    if matches!(app.screen, Screen::Confirm) {
        render_confirm(frame, app);
    }
    if matches!(app.screen, Screen::Results) {
        render_results(frame, app);
    }
    if matches!(app.screen, Screen::Cleaning) {
        render_cleaning(frame, app);
    }
    if app.help_open {
        render_help(frame);
    }
}

fn centered(area: ratatui::layout::Rect, width: u16, height: u16) -> ratatui::layout::Rect {
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Fill(1),
            Constraint::Length(height.min(area.height)),
            Constraint::Fill(1),
        ])
        .split(area);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Fill(1),
            Constraint::Length(width.min(area.width)),
            Constraint::Fill(1),
        ])
        .split(vertical[1])[1]
}
fn render_confirm(frame: &mut ratatui::Frame, app: &App) {
    let area = centered(frame.area(), 70, 10);
    frame.render_widget(Clear, area);
    let total: u64 = app.queue.values().map(|item| item.size).sum();
    frame.render_widget(Paragraph::new(format!("Delete {} selected item(s) · {} total\n\nSafe caches are deleted permanently. Review items move to Trash and do not free space until Trash is emptied.\n\n[Y / Enter] Confirm cleanup     [N / Esc] Cancel", app.queue.len(), human(total))).block(Block::default().borders(Borders::ALL).title("⚠ Confirm cleanup")), area);
}
fn render_help(frame: &mut ratatui::Frame) {
    let area = centered(frame.area(), 78, 11);
    frame.render_widget(Clear, area);
    frame.render_widget(Paragraph::new("↑/↓ or wheel  Navigate\nEnter or double-click  Open / inspect\nSpace or right-click  Add/remove queue\nB / Backspace  Back     I  Details     D  Delete queue\nR  Rescan     /  Filter     S  Sort     1 Dashboard     2 Queue\nEsc  Cancel filter/modal     Q  Quit\n\nPress Enter, Esc, or ? to close.").block(Block::default().borders(Borders::ALL).title("Keyboard & mouse help")), area);
}
fn render_results(frame: &mut ratatui::Frame, app: &App) {
    let area = centered(frame.area(), 86, 16);
    frame.render_widget(Clear, area);
    let measured = app
        .recovered
        .map(human)
        .unwrap_or_else(|| "unavailable".to_owned());
    let mut lines = vec![
        format!("Measured disk space recovered: {measured}"),
        "".into(),
    ];
    lines.extend(app.cleanup_results.iter().take(9).cloned());
    lines.push("".into());
    lines.push("Enter / Esc returns to Queue".into());
    frame.render_widget(
        Paragraph::new(lines.join("\n")).block(
            Block::default()
                .borders(Borders::ALL)
                .title("Cleanup results"),
        ),
        area,
    );
}
fn render_cleaning(frame: &mut ratatui::Frame, app: &App) {
    let area = centered(frame.area(), 78, 8);
    frame.render_widget(Clear, area);
    frame.render_widget(Paragraph::new(format!("🗑 Cleaning selected items…\n\n{}\n\nPlease wait; results will appear when cleanup completes.", app.status)).block(Block::default().borders(Borders::ALL).title("Cleanup in progress")), area);
}
fn render_explorer(
    frame: &mut ratatui::Frame,
    app: &App,
    area: ratatui::layout::Rect,
    title: &str,
) {
    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(7), Constraint::Length(5)])
        .split(area);
    render_table(frame, app, sections[0], title);
    let details = app
        .selected()
        .map(|item| {
            format!(
                "{} · {} · {} · {}\nPath: {}\nModified (Unix): {}{}",
                item.name(),
                human(item.size),
                if item.is_dir { "Folder" } else { "File" },
                item.class.label(),
                item.path.display(),
                modified_label(item.modified),
                item.git_info
                    .as_ref()
                    .map(|info| format!("\n{info}"))
                    .unwrap_or_default()
            )
        })
        .unwrap_or_else(|| "Select an item to inspect it.".to_owned());
    frame.render_widget(
        Paragraph::new(details).block(Block::default().borders(Borders::ALL).title("Details · I")),
        sections[1],
    );
}
fn render_table(frame: &mut ratatui::Frame, app: &App, area: ratatui::layout::Rect, title: &str) {
    let rows = app
        .visible_indices()
        .into_iter()
        .filter_map(|index| app.items.get(index))
        .map(|i| {
            let q = if app.queue.contains_key(&i.path) {
                "[x]"
            } else {
                "[ ]"
            };
            Row::new(vec![
                q.to_owned(),
                i.name(),
                human(i.size),
                if i.is_dir { "Folder" } else { "File" }.into(),
                i.class.label().into(),
            ])
        });
    let table = Table::new(
        rows,
        [
            Constraint::Length(4),
            Constraint::Min(20),
            Constraint::Length(10),
            Constraint::Length(8),
            Constraint::Length(10),
        ],
    )
    .header(
        Row::new(vec!["Queue", "Name", "Size", "Type", "Status"])
            .style(Style::default().fg(Color::Cyan)),
    )
    .block(Block::default().borders(Borders::ALL).title(format!(
        "{title} · sort: {} · filter: {}{}",
        app.sort_mode.label(),
        if app.filter.is_empty() {
            "—"
        } else {
            &app.filter
        },
        if app.filtering { "_" } else { "" }
    )))
    .row_highlight_style(Style::default().bg(Color::Blue));
    let mut state = TableState::default();
    state.select((!app.visible_indices().is_empty()).then_some(app.cursor));
    frame.render_stateful_widget(table, area, &mut state);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn classification_never_marks_system_or_docker_storage_safe() {
        assert_eq!(
            classify(Path::new("/System/Library/AssetsV2")),
            Classification::Protected
        );
        assert_eq!(
            classify(Path::new(
                "/Users/test/Library/Containers/com.docker.docker"
            )),
            Classification::Protected
        );
        assert_eq!(
            classify(Path::new("/Users/test/Library/Caches/example")),
            Classification::Safe
        );
        assert_eq!(
            classify(Path::new(
                "/Users/test/Library/Developer/CoreSimulator/Caches/data"
            )),
            Classification::Safe
        );
    }

    #[test]
    fn delete_validation_rejects_root() {
        let home = PathBuf::from("/Users/test");
        assert!(validate_delete_target(Path::new("/"), &home).is_err());
    }

    #[test]
    fn filter_matches_name_and_path() {
        let mut app = App::new();
        app.items = vec![Item {
            label: Some("DerivedData".into()),
            path: PathBuf::from("/tmp/derived"),
            size: 1,
            class: Classification::Safe,
            is_dir: true,
            modified: None,
            git_info: None,
        }];
        app.filter = "derived".into();
        assert_eq!(app.visible_indices(), vec![0]);
        app.filter = "missing".into();
        assert!(app.visible_indices().is_empty());
    }

    #[test]
    fn renders_main_layout_in_a_terminal_buffer() -> Result<()> {
        let backend = TestBackend::new(100, 32);
        let mut terminal = Terminal::new(backend)?;
        let app = App::new();
        terminal.draw(|frame| render(frame, &app))?;
        let buffer = terminal.backend().buffer();
        let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
        assert!(text.contains("VIBING SWEEP"));
        assert!(text.contains("Storage"));
        Ok(())
    }
}
