use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

/// A cached directory size entry with its last-known modification time.
#[derive(Serialize, Deserialize)]
pub struct CacheEntry {
    /// Total size of the directory in bytes.
    pub size: u64,
    /// Modification time (seconds since Unix epoch) used for invalidation.
    pub mtime: u64,
}

fn cache_path() -> Option<PathBuf> {
    // XDG on Unix, %LOCALAPPDATA% on Windows, $HOME/.cache fallback
    env::var("XDG_CACHE_HOME")
        .ok()
        .or_else(|| {
            env::var("LOCALAPPDATA").ok() // Windows
        })
        .or_else(|| env::var("HOME").ok().map(|h| format!("{h}/.cache")))
        .map(|base| PathBuf::from(base).join("rustdust").join("cache.bin"))
}

/// Load the cache from disk. Returns an empty map if the file is missing or corrupt.
pub fn load_cache() -> HashMap<PathBuf, CacheEntry> {
    let Some(path) = cache_path() else {
        return HashMap::new();
    };
    fs::read(&path)
        .ok()
        .and_then(|bytes| postcard::from_bytes(&bytes).ok())
        .unwrap_or_default()
}

/// Persist scan results to the cache file, recording each path's current mtime.
pub fn save_cache(entries: &[(&Path, u64)]) {
    let Some(path) = cache_path() else { return };

    let cache: HashMap<&Path, CacheEntry> = entries
        .iter()
        .filter_map(|&(p, size)| get_mtime(p).map(|mtime| (p, CacheEntry { size, mtime })))
        .collect();

    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    match postcard::to_allocvec(&cache) {
        Ok(bytes) => {
            if let Err(e) = fs::write(&path, bytes) {
                eprintln!("Warning: failed to save cache: {e}");
            }
        }
        Err(e) => eprintln!("Warning: failed to serialize cache: {e}"),
    }
}

/// Delete the cache file from disk.
pub fn clear_cache() {
    if let Some(path) = cache_path() {
        match fs::remove_file(&path) {
            Ok(()) => println!("Cache cleared."),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                println!("No cache to clear.");
            }
            Err(e) => eprintln!("Failed to clear cache: {e}"),
        }
    }
}

/// Get a path's modification time as seconds since Unix epoch.
pub fn get_mtime(path: &Path) -> Option<u64> {
    fs::symlink_metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
}
