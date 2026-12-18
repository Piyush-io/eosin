# Eosin

A native, fast viewer for whole-slide pathology images. Open a folder of cases, compare
stains side by side, measure in microns. Slides stay on your machine.

Eosin is written in Rust on [Rune](https://github.com/anomalyco/rune) (GPU UI, Metal on
macOS) and reads slides through [OpenSlide](https://openslide.org) 4.

It is a research build. It is not a medical device and is not for diagnosis.

## Install (macOS)

Download `Eosin-0.1.0.dmg` from [Releases](https://github.com/Piyush-io/eosin/releases) and
drag Eosin to Applications. The build is not notarized yet: the first time, right-click
Eosin and choose Open.

Windows and Linux: coming soon. The code builds for both (see [docs/platforms.md](docs/platforms.md)).

## Build from source

Needs Rust 1.99.1 (`rust-toolchain.toml`) and OpenSlide 4 (`brew install openslide`).

```sh
scripts/install-mac.sh      # builds, installs ~/Applications/Eosin.app and ~/.local/bin/eosin
scripts/package-mac.sh      # builds dist/Eosin-<version>.dmg with OpenSlide inside
```

## Agents

The `eosin` command drives a running viewer: open slides, zoom, pan, switch, compare,
measure, screenshot. It also runs an MCP server:

```sh
claude mcp add eosin -- eosin mcp
```

Screenshots for an agent are allowed by the reader once per session.

## Layout

| Path | What |
|---|---|
| `apps/desktop` | the viewer (`eosin-viewer`) |
| `apps/cli` | `eosin`: control commands and the MCP server |
| `crates/slide` | OpenSlide access, tile pyramid cache |
| `crates/render` | tile loading and display adjustments |
| `crates/library` | cases and stains from folder and file names |
| `crates/control` | the local control channel |
| `crates/capture` | the viewing log (after Pathology-CoT) |
| `crates/places` | per-OS app folders |
| `site` | the website |

## License

MIT. Release builds include OpenSlide (LGPL-2.1) as a separate library, with its license.
