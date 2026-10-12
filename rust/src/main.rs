use std::{cmp::Reverse, collections::BinaryHeap, path::PathBuf};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use rayon::prelude::*;
use walkdir::{DirEntry, WalkDir};

mod tui;

const DEFAULT_LIMIT: usize = 30;
const DEFAULT_MINIMUM_MB: u64 = 512;

#[derive(Debug, Parser)]
#[command(
    name = "vibing-sweep",
    about = "Find recoverable developer storage without loading the whole inventory into memory"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// List the largest files under one or more roots.
    Inventory {
        /// Folder to inspect. Can be repeated. Defaults to Downloads, Library, and developer-projects.
        #[arg(long = "root")]
        roots: Vec<PathBuf>,
        /// Only show files of at least this size.
        #[arg(long, default_value_t = DEFAULT_MINIMUM_MB)]
        minimum_mb: u64,
        /// Number of files to retain and display.
        #[arg(long, default_value_t = DEFAULT_LIMIT, value_parser = parse_limit)]
        limit: usize,
        /// Include .git, node_modules, Python virtual environments, and __pycache__.
        #[arg(long)]
        include_dev_artifacts: bool,
    },
}

#[derive(Debug, Clone, Eq, Ord, PartialEq, PartialOrd)]
struct Candidate {
    size: u64,
    path: PathBuf,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Some(Command::Inventory {
            roots,
            minimum_mb,
            limit,
            include_dev_artifacts,
        }) => inventory(roots, minimum_mb, limit, include_dev_artifacts),
        None => tui::run(),
    }
}

fn parse_limit(value: &str) -> Result<usize, String> {
    let limit = value
        .parse::<usize>()
        .map_err(|_| "limit must be a whole number".to_owned())?;
    if (1..=200).contains(&limit) {
        Ok(limit)
    } else {
        Err("limit must be between 1 and 200".to_owned())
    }
}

fn inventory(
    roots: Vec<PathBuf>,
    minimum_mb: u64,
    limit: usize,
    include_dev_artifacts: bool,
) -> Result<()> {
    let roots = if roots.is_empty() {
        default_roots()
    } else {
        roots
    };
    let minimum = minimum_mb
        .checked_mul(1024 * 1024)
        .context("minimum size is too large")?;

    let existing_roots: Vec<_> = roots.into_iter().filter(|path| path.exists()).collect();
    if existing_roots.is_empty() {
        anyhow::bail!("none of the requested scan roots exist");
    }

    eprintln!(
        "Scanning {} root(s) with {} worker(s)…",
        existing_roots.len(),
        rayon::current_num_threads()
    );

    let top = existing_roots
        .par_iter()
        .flat_map_iter(|root| {
            WalkDir::new(root)
                .follow_links(false)
                .into_iter()
                .filter_entry(|entry| should_descend(entry, include_dev_artifacts))
                .filter_map(Result::ok)
        })
        .filter_map(|entry| candidate_from(entry, minimum))
        .fold(
            || BinaryHeap::<Reverse<Candidate>>::with_capacity(limit + 1),
            |mut heap, candidate| {
                retain_largest(&mut heap, candidate, limit);
                heap
            },
        )
        .reduce(
            || BinaryHeap::with_capacity(limit + 1),
            |mut left, right| {
                for Reverse(candidate) in right {
                    retain_largest(&mut left, candidate, limit);
                }
                left
            },
        );

    let mut results: Vec<_> = top
        .into_iter()
        .map(|Reverse(candidate)| candidate)
        .collect();
    results.sort_unstable_by(|a, b| b.cmp(a));

    println!("Size       Path");
    for result in results {
        println!("{:<10} {}", human_size(result.size), result.path.display());
    }
    Ok(())
}

fn default_roots() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"));
    ["Downloads", "Library", "developer-projects"]
        .into_iter()
        .map(|segment| home.join(segment))
        .collect()
}

fn should_descend(entry: &DirEntry, include_dev_artifacts: bool) -> bool {
    if include_dev_artifacts || entry.depth() == 0 {
        return true;
    }
    !matches!(
        entry.file_name().to_str(),
        Some(".git" | "node_modules" | "venv" | ".venv" | "__pycache__")
    )
}

fn candidate_from(entry: DirEntry, minimum: u64) -> Option<Candidate> {
    if !entry.file_type().is_file() {
        return None;
    }
    let size = entry.metadata().ok()?.len();
    (size >= minimum).then(|| Candidate {
        size,
        path: entry.into_path(),
    })
}

fn retain_largest(heap: &mut BinaryHeap<Reverse<Candidate>>, candidate: Candidate, limit: usize) {
    if heap.len() < limit {
        heap.push(Reverse(candidate));
        return;
    }
    if heap.peek().is_some_and(|smallest| candidate > smallest.0) {
        heap.pop();
        heap.push(Reverse(candidate));
    }
}

fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::{Candidate, human_size, retain_largest};
    use std::{cmp::Reverse, collections::BinaryHeap, path::PathBuf};

    #[test]
    fn keeps_only_the_largest_candidates() {
        let mut heap = BinaryHeap::new();
        for size in [1, 9, 2, 7] {
            retain_largest(
                &mut heap,
                Candidate {
                    size,
                    path: PathBuf::from(size.to_string()),
                },
                2,
            );
        }
        let mut sizes: Vec<_> = heap.into_iter().map(|Reverse(item)| item.size).collect();
        sizes.sort_unstable();
        assert_eq!(sizes, [7, 9]);
    }

    #[test]
    fn formats_sizes_for_humans() {
        assert_eq!(human_size(1024 * 1024 * 2), "2.0 MB");
    }
}
