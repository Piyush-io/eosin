# Platforms

Eosin is one Rust codebase for macOS, Windows and Linux. Rune draws through Metal on macOS,
DX12 on Windows and Vulkan on Linux. Slides are read through OpenSlide 4.

**Releases are macOS only for now.** The Windows and Linux code stays in the tree and
in the checks below, but nothing is packaged or offered for them until OpenSlide 4 is
bundled (see Open work).

## What differs per platform

| | macOS | Windows | Linux |
|---|---|---|---|
| GPU | Metal | DX12 | Vulkan (X11 or Wayland) |
| Control channel | Unix socket, 0700 folder | named pipe `\\.\pipe\eosin-control-<user>` | Unix socket, 0700 folder |
| Pyramid cache | `~/Library/Caches/Eosin` | `%LOCALAPPDATA%\Eosin` | `$XDG_CACHE_HOME/Eosin` |
| Saved work | `~/Library/Application Support/Eosin` | `%APPDATA%\Eosin` | `$XDG_DATA_HOME/Eosin` |
| App icon | `assets/icon.icns` | `assets/icon.png` | `assets/icon.svg` |
| Hex (voice) | PATH, then where Hex links itself | PATH (`hex.exe`) | PATH |
| Updates | yes, from GitHub Releases (`apps/desktop/src/update.rs`) | not yet | not yet |

Folder logic is in `crates/places`, the channel in `crates/control/src/channel.rs`. Folders
from before the rename (`wsi-viewer`) move to `Eosin` the first time the app or `eosin` runs.

## Building

| | Command | Checked |
|---|---|---|
| macOS | `scripts/install-mac.sh` (builds, installs `~/Applications/Eosin.app` and `~/.local/bin/eosin`) | yes |
| Linux | `scripts/check-linux.sh` (clippy and tests in Docker, Fedora 43) | see below |
| Windows | `cargo build --release` with OpenSlide 4 found by pkg-config; `scripts/check-windows.sh` type-checks from macOS | type-check only, see below |

Installable packages come from Rune's `rune bundle` (`.app`/`.dmg`, `.msix`/`.zip`,
`.deb`/`.AppImage`/`.tar.gz`). It reads `[package.metadata.rune.bundle]` in
`apps/desktop/Cargo.toml`; pass `--icon apps/desktop/assets/icon.png` on Windows and
`--icon apps/desktop/assets/icon.svg` on Linux. Put the `eosin` command beside
`eosin-viewer` in the package (`--resource`), so `launch_viewer` finds the viewer.

## Open work

- **OpenSlide 4 on Linux and Windows.** The slide crate needs OpenSlide 4 (its decode cache).
  Fedora 40+ ships it; Debian 13 and Ubuntu 25.10 still ship 3.4.1. Packages should carry
  OpenSlide 4 from `openslide-bin` (its prebuilt Linux and Windows libraries) next to the
  binaries instead of relying on the system's.
- **Windows build.** `openslide-sys` finds OpenSlide through pkg-config, which a Windows
  machine has to provide (for example a `openslide.pc` written for the `openslide-bin`
  folder). The Windows code paths are type-checked from macOS, not run.
- **No CI yet.** A macOS, Windows and Linux build matrix belongs in CI once the repo has a
  remote.
- **iOS, Android, web.** Not planned until a pure-Rust reader covers the common formats
  (SVS and tiled TIFF first): OpenSlide does not run there.
