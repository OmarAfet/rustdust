use std::env;
use std::path::PathBuf;

/// Parsed command-line arguments.
pub struct CliArgs {
    /// Ignore the cache and recalculate all directory sizes.
    pub fresh: bool,
    /// Delete the cache file and exit.
    pub clear_cache: bool,
    /// Root directory to scan (defaults to `$HOME`).
    pub root: PathBuf,
}

/// Parses CLI arguments. Returns `None` if `--help` was shown.
pub fn parse_args() -> Option<CliArgs> {
    let mut fresh = false;
    let mut clear_cache = false;
    let mut root = None;

    for arg in env::args().skip(1) {
        match arg.as_str() {
            "--fresh" | "-f" => fresh = true,
            "--clear-cache" => clear_cache = true,
            "--version" | "-V" => {
                println!("rustdust {}", env!("CARGO_PKG_VERSION"));
                return None;
            }
            "--help" | "-h" => {
                println!("Usage: rustdust [OPTIONS] [directory]");
                println!();
                println!(
                    "Scan for Rust target/ directories and interactively delete them to free space."
                );
                println!();
                println!("If no directory is given, scans from $HOME.");
                println!();
                println!("Options:");
                println!("  --fresh,         -f  Ignore cache and recalculate all sizes");
                println!("  --clear-cache        Delete the cache file and exit");
                println!("  --version,       -V  Show version");
                println!("  --help,          -h  Show this help");
                return None;
            }
            _ => root = Some(PathBuf::from(arg)),
        }
    }

    let root = root.unwrap_or_else(|| {
        env::var("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("."))
    });

    Some(CliArgs {
        fresh,
        clear_cache,
        root,
    })
}
