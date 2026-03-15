# rustdust

Find and clean Rust `target/` directories to free disk space.

```sh
cargo install --git https://github.com/omarafet/rustdust.git
```

## Performance

- **Parallel traversal + parallel size calculation** — rayon work-stealing across both discovery and per-directory sizing
- **macOS `getattrlistbulk`** — batches `readdir` + `stat` into a single syscall
- **Binary cache** — postcard serialization with mtime invalidation, repeat scans are near-instant

## Usage

```sh
rustdust              # scan from $HOME
rustdust ~/projects   # scan a specific directory
rustdust --fresh      # ignore cache, recalculate all sizes
```

```
Found 3 target/ directories totaling 7.82 GB (379ms)

Select directories to delete (Space to toggle, Enter to confirm):
 > [x] ~/projects/big-app/target (6.48 GB)
   [ ] ~/projects/web-api/target (1.17 GB)
   [ ] ~/projects/cli-tool/target (169.64 MB)
  ...
```

## License

[MIT](LICENSE)
