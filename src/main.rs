use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::process;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use crossbeam_channel::{select, tick, unbounded};
use dialoguer::MultiSelect;

use rustdust::cache;
use rustdust::cli;
use rustdust::format::{format_duration, format_size};
use rustdust::scan::{self, TargetDir};
use rustdust::ui::HighlightTheme;

fn main() {
    if let Err(e) = run() {
        eprintln!("Error: {e}");
        process::exit(1);
    }
}

fn run() -> Result<()> {
    let args = match cli::parse_args() {
        Some(args) => args,
        None => return Ok(()),
    };

    if args.clear_cache {
        cache::clear_cache();
        return Ok(());
    }

    if !args.root.is_dir() {
        anyhow::bail!("{} is not a directory", args.root.display());
    }

    let cache = if args.fresh {
        HashMap::new()
    } else {
        cache::load_cache()
    };

    eprintln!(
        "Scanning for Rust \x1b[33mtarget/\x1b[0m directories in \x1b[36m{}\x1b[0m...{}",
        args.root.display(),
        if args.fresh { " (fresh)" } else { "" },
    );

    let start = Instant::now();
    let (tx, rx) = unbounded();
    let root = args.root;
    thread::spawn(move || {
        scan::find_rust_targets(&root, tx, &cache);
    });

    const SPINNER: &[char] = &['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
    let mut targets: Vec<TargetDir> = Vec::new();
    let mut frame = 0usize;
    let ticker = tick(Duration::from_millis(80));

    loop {
        select! {
            recv(rx) -> msg => match msg {
                Ok(target) => targets.push(target),
                Err(_) => break, // channel closed — scan complete
            },
            recv(ticker) -> _ => {
                eprint!(
                    "\r\x1b[K {} Scanning... {} found ({})",
                    SPINNER[frame % SPINNER.len()],
                    targets.len(),
                    format_duration(start.elapsed()),
                );
                let _ = io::stderr().flush();
                frame += 1;
            },
        }
    }

    eprint!("\r\x1b[K"); // clear spinner line
    let elapsed = start.elapsed();

    if targets.is_empty() {
        println!(
            "No Rust target/ directories found. ({})",
            format_duration(elapsed)
        );
        return Ok(());
    }

    targets.sort_by_key(|t| std::cmp::Reverse(t.size));

    // Save cache with current scan results
    let cache_entries: Vec<_> = targets.iter().map(|t| (t.path.as_path(), t.size)).collect();
    cache::save_cache(&cache_entries);

    let total_size: u64 = targets.iter().map(|t| t.size).sum();
    println!(
        "Found {} \x1b[33mtarget/\x1b[0m {} totaling \x1b[32;1m{}\x1b[0m ({})\n",
        targets.len(),
        if targets.len() == 1 {
            "directory"
        } else {
            "directories"
        },
        format_size(total_size),
        format_duration(elapsed),
    );

    let items: Vec<String> = targets
        .iter()
        .map(|t| format!("{} ({})", t.path.display(), format_size(t.size)))
        .collect();

    let selections = MultiSelect::with_theme(&HighlightTheme)
        .with_prompt("Select directories to delete (Space to toggle, Enter to confirm)")
        .items(&items)
        .interact()
        .context("Failed to display selection dialog")?;

    if selections.is_empty() {
        println!("Nothing selected.");
        return Ok(());
    }

    let to_free: u64 = selections.iter().map(|&i| targets[i].size).sum();
    println!(
        "\nDeleting {} {} to free {}...\n",
        selections.len(),
        if selections.len() == 1 {
            "directory"
        } else {
            "directories"
        },
        format_size(to_free),
    );

    let mut freed = 0u64;
    for &idx in &selections {
        let target = &targets[idx];
        eprint!("  Removing {}... ", target.path.display());
        io::stderr().flush()?;
        match fs::remove_dir_all(&target.path) {
            Ok(()) => {
                freed += target.size;
                eprintln!("done ({})", format_size(target.size));
            }
            Err(e) => eprintln!("failed: {e}"),
        }
    }

    println!("\nFreed {}", format_size(freed));
    Ok(())
}
