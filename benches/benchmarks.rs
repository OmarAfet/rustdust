use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use criterion::{black_box, criterion_group, criterion_main, BenchmarkId, Criterion};
use tempfile::TempDir;

use rustdust::cache::{self, CacheEntry};
use rustdust::format::{format_duration, format_size};
use rustdust::scan::{self, TargetDir};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Create a directory tree with configurable depth, breadth, and file count.
/// Each file is 4 KB to approximate real build artifacts.
fn create_dir_tree(root: &std::path::Path, depth: u32, breadth: u32, files_per_dir: u32) {
    for i in 0..files_per_dir {
        fs::write(root.join(format!("file_{i}.dat")), vec![0u8; 4096]).unwrap();
    }
    if depth > 0 {
        for i in 0..breadth {
            let sub = root.join(format!("sub_{i}"));
            fs::create_dir(&sub).unwrap();
            create_dir_tree(&sub, depth - 1, breadth, files_per_dir);
        }
    }
}

/// Create `project_count` fake Rust projects plus `noise_dirs` non-Rust
/// directories that the scanner must traverse and skip.
fn create_fake_rust_projects(root: &std::path::Path, project_count: u32, noise_dirs: u32) {
    for i in 0..project_count {
        let project = root.join(format!("project_{i}"));
        fs::create_dir(&project).unwrap();
        fs::write(project.join("Cargo.toml"), "[package]\nname = \"fake\"").unwrap();

        let src = project.join("src");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("main.rs"), "fn main() {}").unwrap();

        // target/ with a realistic tree: depth 3, breadth 4, 6 files
        // → ~510 files per project (closer to a real target/ directory)
        let target = project.join("target");
        fs::create_dir(&target).unwrap();
        create_dir_tree(&target, 3, 4, 6);
    }

    // Non-Rust directories the scanner has to walk through
    for i in 0..noise_dirs {
        let noise = root.join(format!("other_{i}"));
        fs::create_dir(&noise).unwrap();
        create_dir_tree(&noise, 2, 3, 4);
    }
}

// ---------------------------------------------------------------------------
// format_size
// ---------------------------------------------------------------------------

fn bench_format_size(c: &mut Criterion) {
    let mut group = c.benchmark_group("format_size");

    let cases: &[(&str, u64)] = &[
        ("zero", 0),
        ("bytes", 512),
        ("kilobytes", 150 * 1024),
        ("megabytes", 350 * 1024 * 1024),
        ("gigabytes", 2 * 1024 * 1024 * 1024),
    ];

    for &(label, bytes) in cases {
        group.bench_with_input(BenchmarkId::new("value", label), &bytes, |b, &val| {
            b.iter(|| format_size(black_box(val)));
        });
    }

    group.finish();
}

// ---------------------------------------------------------------------------
// format_duration
// ---------------------------------------------------------------------------

fn bench_format_duration(c: &mut Criterion) {
    let mut group = c.benchmark_group("format_duration");

    let cases: [(&str, Duration); 3] = [
        ("milliseconds", Duration::from_millis(42)),
        ("seconds", Duration::from_secs_f64(3.7)),
        ("minutes", Duration::from_secs(125)),
    ];

    for (label, d) in &cases {
        group.bench_with_input(BenchmarkId::new("value", label), d, |b, d| {
            b.iter(|| format_duration(black_box(*d)));
        });
    }

    group.finish();
}

// ---------------------------------------------------------------------------
// dir_size  (parallel recursive fs walk)
// ---------------------------------------------------------------------------

fn bench_dir_size(c: &mut Criterion) {
    let mut group = c.benchmark_group("dir_size");

    // Small: depth 3, breadth 4, 6 files  →  ~510 files, 84 dirs
    let small = TempDir::new().unwrap();
    create_dir_tree(small.path(), 3, 4, 6);

    group.bench_function("small_tree_510_files", |b| {
        b.iter(|| scan::dir_size(black_box(small.path())));
    });

    // Medium: depth 4, breadth 4, 8 files  →  ~2728 files, 340 dirs
    let medium = TempDir::new().unwrap();
    create_dir_tree(medium.path(), 4, 4, 8);

    group.sample_size(50);
    group.bench_function("medium_tree_2728_files", |b| {
        b.iter(|| scan::dir_size(black_box(medium.path())));
    });

    // Large: depth 4, breadth 5, 10 files  →  ~7810 files, 780 dirs
    let large = TempDir::new().unwrap();
    create_dir_tree(large.path(), 4, 5, 10);

    group.sample_size(20);
    group.bench_function("large_tree_7810_files", |b| {
        b.iter(|| scan::dir_size(black_box(large.path())));
    });

    group.finish();
}

// ---------------------------------------------------------------------------
// find_rust_targets  (full parallel scan)
// ---------------------------------------------------------------------------

fn bench_find_rust_targets(c: &mut Criterion) {
    let mut group = c.benchmark_group("find_rust_targets");
    group.sample_size(10);

    // 50 projects (~25,000 files in targets) + 30 noise dirs (~1200 files)
    let tmp = TempDir::new().unwrap();
    create_fake_rust_projects(tmp.path(), 50, 30);

    // Without cache
    group.bench_function("50_projects_no_cache", |b| {
        b.iter(|| {
            let (tx, rx) = crossbeam_channel::unbounded();
            let cache = HashMap::new();
            scan::find_rust_targets(black_box(tmp.path()), tx, &cache);
            rx.into_iter().collect::<Vec<TargetDir>>()
        });
    });

    // Build a warm cache from a first scan
    let (tx, rx) = crossbeam_channel::unbounded();
    scan::find_rust_targets(tmp.path(), tx, &HashMap::new());
    let results: Vec<TargetDir> = rx.into_iter().collect();

    let warm_cache: HashMap<PathBuf, CacheEntry> = results
        .iter()
        .filter_map(|t| {
            cache::get_mtime(&t.path).map(|mtime| {
                (
                    t.path.clone(),
                    CacheEntry {
                        size: t.size,
                        mtime,
                    },
                )
            })
        })
        .collect();

    // With warm cache — should skip dir_size recomputation
    group.bench_function("50_projects_warm_cache", |b| {
        b.iter(|| {
            let (tx, rx) = crossbeam_channel::unbounded();
            scan::find_rust_targets(black_box(tmp.path()), tx, &warm_cache);
            rx.into_iter().collect::<Vec<TargetDir>>()
        });
    });

    group.finish();
}

// ---------------------------------------------------------------------------
// get_mtime  (single metadata syscall)
// ---------------------------------------------------------------------------

fn bench_get_mtime(c: &mut Criterion) {
    let tmp = TempDir::new().unwrap();
    let file = tmp.path().join("probe.txt");
    fs::write(&file, "x").unwrap();

    c.bench_function("get_mtime", |b| {
        b.iter(|| cache::get_mtime(black_box(&file)));
    });
}

// ---------------------------------------------------------------------------
// cache serde round-trip (postcard — binary format)
// ---------------------------------------------------------------------------

fn bench_cache_serde(c: &mut Criterion) {
    let mut group = c.benchmark_group("cache_serde");

    // 2000 entries — realistic for a prolific Rust developer
    let cache: HashMap<PathBuf, CacheEntry> = (0..2000)
        .map(|i| {
            (
                PathBuf::from(format!("/home/user/projects/project_{i}/target")),
                CacheEntry {
                    size: (i + 1) * 1024 * 1024,
                    mtime: 1_700_000_000 + i,
                },
            )
        })
        .collect();

    let bytes = postcard::to_allocvec(&cache).unwrap();

    group.bench_function("postcard_serialize_2000", |b| {
        b.iter(|| postcard::to_allocvec(black_box(&cache)).unwrap());
    });

    group.bench_function("postcard_deserialize_2000", |b| {
        b.iter(|| postcard::from_bytes::<HashMap<PathBuf, CacheEntry>>(black_box(&bytes)).unwrap());
    });

    // Comparison: serde_json (previous format)
    let json = serde_json::to_string(&cache).unwrap();

    group.bench_function("json_serialize_2000", |b| {
        b.iter(|| serde_json::to_string(black_box(&cache)).unwrap());
    });

    group.bench_function("json_deserialize_2000", |b| {
        b.iter(|| serde_json::from_str::<HashMap<PathBuf, CacheEntry>>(black_box(&json)).unwrap());
    });

    group.finish();
}

// ---------------------------------------------------------------------------

criterion_group!(
    benches,
    bench_format_size,
    bench_format_duration,
    bench_dir_size,
    bench_find_rust_targets,
    bench_get_mtime,
    bench_cache_serde,
);
criterion_main!(benches);
