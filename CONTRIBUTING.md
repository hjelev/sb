# Contributing

Bug reports and pull requests are welcome on [GitHub](https://github.com/hjelev/sb/issues).

## Build and run

You need Rust 1.88 or newer.

```bash
cargo run               # development build
cargo build --release   # release build: target/release/sb
cargo install --path .  # install your build
```

## Before opening a pull request

CI runs these checks:

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

## Project structure

- `src/main.rs`: app state, event loop, orchestration, and top-level workflows
- `src/app_input.rs`: input editing helpers
- `src/app_meta.rs`: permissions/owner/group metadata helpers
- `src/app_render_cache.rs`: entry render-cache generation
- `src/app_search.rs`: built-in search and path-filter matching helpers
- `src/app_files.rs`: file-type classification helpers
- `src/app_sizes.rs`: folder-size and aggregate-size scanning helpers
- `src/app_git.rs`: Git status/background cache helpers
- `src/app_archive.rs`: archive mount and preview lifecycle helpers
- `src/plugin/`: Lua plugin system
- `src/integration/`: integration catalog, probing, rows, and install flow
- `src/ui/`: CLI output, icons, panels, search spans, and status rendering
- `src/util/`: shared formatting helpers
- `Cargo.toml`: dependencies and release profile settings
- `docs/`: the website ([sb.masoko.net](https://sb.masoko.net)) and the documentation pages
- `packaging/`: `.deb` build script and the AUR package
- `flake.nix`: Nix package and development shell (`nix develop`)
- `examples/plugins/`: sample plugins, built into the binary

## Updating the AUR package

After a release is published, from a clone of `ssh://aur@aur.archlinux.org/shell-buddy-bin.git`:

```bash
/path/to/sb/packaging/aur/update.sh 0.15.4   # the released version
cp /path/to/sb/packaging/aur/PKGBUILD .
makepkg --printsrcinfo > .SRCINFO
git add PKGBUILD .SRCINFO
git commit -m "Update to 0.15.4" && git push
```
