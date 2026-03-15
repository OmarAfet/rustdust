use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use crossbeam_channel::Sender;
use rayon::prelude::*;

use crate::cache::{self, CacheEntry};

/// Directories that virtually never contain Rust projects.
const SKIP_DIRS: &[&str] = &[
    "node_modules",
    "Library",
    "Applications",
    "Pictures",
    "Movies",
    "Music",
    "Photos",
];

/// A discovered Rust `target/` directory and its total size in bytes.
pub struct TargetDir {
    /// Absolute path to the `target/` directory.
    pub path: PathBuf,
    /// Total size of all files within the directory, in bytes.
    pub size: u64,
}

/// Recursively scan `dir` for Rust projects and send each discovered `target/` through `tx`.
///
/// Uses rayon for parallel subdirectory exploration. Cargo.toml presence is detected
/// during directory iteration to avoid extra syscalls.
pub fn find_rust_targets(dir: &Path, tx: Sender<TargetDir>, cache: &HashMap<PathBuf, CacheEntry>) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return,
    };

    let mut subdirs = Vec::new();
    let mut has_cargo_toml = false;
    let mut target_path: Option<PathBuf> = None;

    for entry in entries.flatten() {
        // Use file_type() which reads d_type from readdir — no extra syscall
        let ft = match entry.file_type() {
            Ok(ft) => ft,
            Err(_) => continue,
        };

        if ft.is_symlink() {
            continue;
        }

        let name = entry.file_name();
        let name_str = name.to_string_lossy();

        if !ft.is_dir() {
            // Detect Cargo.toml during iteration — avoids a separate exists() syscall
            if name_str == "Cargo.toml" {
                has_cargo_toml = true;
            }
            continue;
        }

        if name_str.starts_with('.') || SKIP_DIRS.contains(&name_str.as_ref()) {
            continue;
        }

        if name_str == "target" {
            target_path = Some(entry.path());
            continue;
        }

        subdirs.push(entry.path());
    }

    if let Some(path) = target_path {
        if has_cargo_toml {
            let size = cached_or_compute_size(&path, cache);
            let _ = tx.send(TargetDir { path, size });
        } else {
            // Not a Rust project target — recurse into it
            subdirs.push(path);
        }
    }

    // Explore subdirectories in parallel via rayon's work-stealing pool.
    subdirs.into_par_iter().for_each_with(tx, |tx, subdir| {
        find_rust_targets(&subdir, tx.clone(), cache);
    });
}

fn cached_or_compute_size(path: &Path, cache: &HashMap<PathBuf, CacheEntry>) -> u64 {
    if let (Some(entry), Some(mtime)) = (cache.get(path), cache::get_mtime(path)) {
        if entry.mtime == mtime {
            return entry.size;
        }
    }
    dir_size(path)
}

/// Compute directory size using parallel recursive traversal.
///
/// On macOS, uses `getattrlistbulk` to batch readdir+stat into a single syscall.
/// On other platforms, uses rayon + crossbeam (diskus pattern).
pub fn dir_size(path: &Path) -> u64 {
    let (tx, rx) = crossbeam_channel::unbounded();

    #[cfg(target_os = "macos")]
    bulk_stat::dir_size_walk(path, tx);

    #[cfg(not(target_os = "macos"))]
    dir_size_walk(path, tx);

    rx.iter().sum()
}

/// Standard parallel directory size walk (fallback / non-macOS).
fn dir_size_walk(path: &Path, tx: Sender<u64>) {
    let entries = match fs::read_dir(path) {
        Ok(e) => e,
        Err(_) => return,
    };

    let mut subdirs = Vec::new();

    for entry in entries.flatten() {
        let ft = match entry.file_type() {
            Ok(ft) => ft,
            Err(_) => continue,
        };
        if ft.is_dir() {
            subdirs.push(entry.path());
        } else if ft.is_file() {
            // entry.metadata() uses fstatat on Unix — avoids full path resolution
            if let Ok(meta) = entry.metadata() {
                let _ = tx.send(meta.len());
            }
        }
    }

    subdirs.into_par_iter().for_each_with(tx, |tx, subdir| {
        dir_size_walk(&subdir, tx.clone());
    });
}

// ---------------------------------------------------------------------------
// macOS: batched metadata via getattrlistbulk
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
mod bulk_stat {
    use std::ffi::{CString, OsStr};
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};

    use crossbeam_channel::Sender;
    use rayon::prelude::*;

    // --- macOS constants (from <sys/attr.h> and <sys/vnode.h>) ---

    const ATTR_BIT_MAP_COUNT: u16 = 5;
    const ATTR_CMN_RETURNED_ATTRS: u32 = 0x80000000;
    const ATTR_CMN_NAME: u32 = 0x00000001;
    const ATTR_CMN_OBJTYPE: u32 = 0x00000008;
    const ATTR_FILE_DATALENGTH: u32 = 0x00000200;

    /// Regular file (VREG from <sys/vnode.h>)
    const VREG: u32 = 1;
    /// Directory (VDIR from <sys/vnode.h>)
    const VDIR: u32 = 2;

    /// 128 KB attribute buffer — matches dumac's optimal size for APFS.
    const BUF_SIZE: usize = 128 * 1024;

    /// Fixed-size header per entry: length(4) + returned_attrs(20) + name_ref(8) + obj_type(4)
    const ENTRY_HEADER: usize = 4 + 20 + 8 + 4;

    #[repr(C)]
    struct Attrlist {
        bitmapcount: u16,
        reserved: u16,
        commonattr: u32,
        volattr: u32,
        dirattr: u32,
        fileattr: u32,
        forkattr: u32,
    }

    extern "C" {
        fn getattrlistbulk(
            dirfd: libc::c_int,
            alist: *mut Attrlist,
            attr_buf: *mut libc::c_void,
            attr_buf_size: libc::size_t,
            options: u64,
        ) -> libc::c_int;
    }

    /// Walk a directory tree using macOS `getattrlistbulk` for batched metadata.
    /// Falls back to standard `dir_size_walk` if the directory cannot be opened.
    pub fn dir_size_walk(path: &Path, tx: Sender<u64>) {
        let c_path = match CString::new(path.as_os_str().as_bytes()) {
            Ok(p) => p,
            Err(_) => return super::dir_size_walk(path, tx),
        };

        // SAFETY: c_path is a valid null-terminated C string. O_RDONLY opens
        // the directory for reading only. The fd is closed before returning.
        let fd = unsafe { libc::open(c_path.as_ptr(), libc::O_RDONLY) };
        if fd < 0 {
            return super::dir_size_walk(path, tx);
        }

        let subdirs = read_dir_bulk(fd, path, &tx);

        // SAFETY: fd is a valid open file descriptor obtained from open() above.
        unsafe {
            libc::close(fd);
        }

        subdirs.into_par_iter().for_each_with(tx, |tx, subdir| {
            dir_size_walk(&subdir, tx.clone());
        });
    }

    /// Read all entries from an open directory fd using getattrlistbulk.
    /// Sends file sizes through `tx` and returns subdirectories to recurse into.
    fn read_dir_bulk(fd: libc::c_int, parent: &Path, tx: &Sender<u64>) -> Vec<PathBuf> {
        let mut attrlist = Attrlist {
            bitmapcount: ATTR_BIT_MAP_COUNT,
            reserved: 0,
            commonattr: ATTR_CMN_RETURNED_ATTRS | ATTR_CMN_NAME | ATTR_CMN_OBJTYPE,
            volattr: 0,
            dirattr: 0,
            fileattr: ATTR_FILE_DATALENGTH,
            forkattr: 0,
        };

        let mut buf = vec![0u8; BUF_SIZE];
        let mut subdirs = Vec::new();

        loop {
            // SAFETY: fd is a valid directory descriptor from open(). attrlist is a
            // properly initialized attribute request. buf is a writable buffer of
            // BUF_SIZE bytes. getattrlistbulk writes packed entry records into buf
            // and returns the number of entries, 0 at end-of-directory, or -1 on error.
            let count = unsafe {
                getattrlistbulk(
                    fd,
                    &mut attrlist,
                    buf.as_mut_ptr().cast::<libc::c_void>(),
                    BUF_SIZE,
                    0,
                )
            };

            if count <= 0 {
                break; // 0 = end of directory, <0 = error (accept partial results)
            }

            let mut offset = 0usize;
            for _ in 0..count as usize {
                if offset + 4 > BUF_SIZE {
                    break;
                }

                let entry_len =
                    u32::from_ne_bytes(buf[offset..offset + 4].try_into().unwrap()) as usize;

                if entry_len < ENTRY_HEADER || offset + entry_len > BUF_SIZE {
                    break;
                }

                parse_entry(&buf[offset..offset + entry_len], parent, tx, &mut subdirs);
                offset += entry_len;
            }
        }

        subdirs
    }

    /// Parse a single entry record from the getattrlistbulk buffer.
    ///
    /// Buffer layout per entry:
    /// ```text
    /// [0..4)    u32   length
    /// [4..24)   attribute_set_t  returned_attrs (5 × u32)
    /// [24..32)  attrreference_t  name  (i32 data_offset + u32 data_length)
    /// [32..36)  u32   obj_type  (VREG=1, VDIR=2, VLNK=5, …)
    /// [36..44)  i64   data_length  — only present for files when returned
    /// [variable] name string (null-terminated, at name_ref_pos + data_offset)
    /// ```
    fn parse_entry(entry: &[u8], parent: &Path, tx: &Sender<u64>, subdirs: &mut Vec<PathBuf>) {
        if entry.len() < ENTRY_HEADER {
            return;
        }

        // returned_attrs.fileattr is the 4th u32 in the attribute_set (offset 16..20)
        let returned_fileattr = u32::from_ne_bytes(entry[16..20].try_into().unwrap());

        // Name: attrreference at offset 24. data_offset is relative to this position.
        let name_data_offset = i32::from_ne_bytes(entry[24..28].try_into().unwrap());

        // Object type at offset 32
        let obj_type = u32::from_ne_bytes(entry[32..36].try_into().unwrap());

        // Resolve name string location (24 + data_offset)
        let name_start = match 24usize.checked_add(name_data_offset as usize) {
            Some(s) if s < entry.len() => s,
            _ => return,
        };
        let name_slice = &entry[name_start..];
        let name_len = name_slice
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(name_slice.len());
        let name_bytes = &name_slice[..name_len];

        // getattrlistbulk should exclude . and .., but guard against it
        if name_bytes == b"." || name_bytes == b".." {
            return;
        }

        match obj_type {
            VREG if returned_fileattr & ATTR_FILE_DATALENGTH != 0
                && entry.len() >= ENTRY_HEADER + 8 =>
            {
                let len = i64::from_ne_bytes(entry[36..44].try_into().unwrap());
                if len > 0 {
                    let _ = tx.send(len as u64);
                }
            }
            VDIR => {
                let name = OsStr::from_bytes(name_bytes);
                subdirs.push(parent.join(name));
            }
            _ => {} // symlinks, sockets, etc. — skip
        }
    }
}
