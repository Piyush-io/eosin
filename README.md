# Eosin

A native, fast viewer for whole-slide pathology images. Open a folder of cases, compare
stains side by side, measure in microns, count cells. Slides stay on your machine.

Eosin is written in Rust on [Rune](https://github.com/anomalyco/rune) (GPU UI, Metal on
macOS) and reads slides through [OpenSlide](https://openslide.org) 4.

It is a research build. It is not a medical device and is not for diagnosis.

## Install (macOS)

1. Download the DMG from [Releases](https://github.com/Piyush-io/eosin/releases/latest) and
   drag Eosin to Applications.
2. Open Eosin. The first time, macOS blocks it, because the app is not notarized yet.
3. Open System Settings, then Privacy & Security, and click **Open Anyway**.

Needs Apple silicon and macOS 13 or later.

Windows and Linux: coming soon. The code builds for both (see [docs/platforms.md](docs/platforms.md)).

## Count cells

Press **T** and draw a box. Eosin outlines each nucleus and shows the count. On a brown (DAB)
nuclear stain such as Ki-67 it also shows the percent positive. **Esc** clears it.

This is an estimate for research use only. Look at the outlines before you use a number.

Checked against public labelled images that were not used for tuning (errors are per image):

| Stain | Images | Count, median error | Positive share, median error |
|---|---|---|---|
| Ki-67, breast ([DeepLIIF](https://zenodo.org/records/4751737)) | 66 | 14% | 4.8 points (12.9 at the 90th percentile) |
| H&E, breast and brain ([Curie](https://zenodo.org/records/3552674)) | 34 | 15% (78% at the 90th percentile) | – |

- It needs a slide with a pixel size, scanned at 0.75 µm a pixel or finer (about 20x).
- One box holds up to 4 mm².
- Thick, blurred or crowded tissue is counted less well.
- The method is classical: it separates the dyes and finds the nuclei. It uses no trained model.

## Settings and shortcuts

Press **⌘,** for the settings: the minimap, preparing slides ahead, updates, and
the storage that prepared slides take. **?** opens the shortcuts. Click one to give it other keys.

## Updates

Eosin updates itself on macOS.

- It looks for a new release when it opens, then every 5 minutes.
  **Eosin > Check for Updates…** looks now.
- It downloads the new version in the background. It installs it only if the release
  signature and the file checksum are correct.
- When the update is ready, **Restart to update** shows at the right of the top bar.
  If you quit Eosin instead, the update installs as it closes.
- The check is a plain download from GitHub Releases. Eosin sends nothing else.
  GitHub sees only what it sees for any download.
- To turn automatic checks off, open **Settings > General**. `WSI_NO_UPDATE=1` turns the
  updater off completely.
- A copy built with `scripts/install-mac.sh` does not update itself. Only the release DMG does.

## Build from source

Needs Rust 1.99.1 (`rust-toolchain.toml`) and OpenSlide 4 (`brew install openslide`).

```sh
scripts/install-mac.sh      # builds, installs ~/Applications/Eosin.app and ~/.local/bin/eosin
scripts/package-mac.sh      # builds dist/Eosin-<version>.dmg with OpenSlide inside
scripts/release-mac.sh      # the DMG, the update payload and the signed latest.json
```

`release-mac.sh` signs `latest.json` with the key in `~/.config/eosin/update-signing.key`.
Never commit or share that key. At the end it prints the `gh release upload` command for
the release `v<version>`. That release must be the latest one on GitHub.

## Agents

In Eosin's menu, choose **Eosin > Set Up Agents…**. Or run:

```sh
/Applications/Eosin.app/Contents/MacOS/eosin setup
```

Then restart your agents. Setup adds:

- the `eosin` command, linked into a folder on your PATH (the app also does this when it starts);
- a skill in `~/.agents/skills` and, for Claude Code, `~/.claude/skills`;
- an MCP server in Claude Desktop and Cursor, when they are installed.

It changes nothing else in those files. `eosin setup --remove` takes it all away.
`eosin skill` prints the skill.

An agent with a shell opens slides with `eosin open <folder or slides>` and drives the viewer
with `eosin ctl`. For any other MCP client, the server is `eosin mcp`:
`claude mcp add eosin -- eosin mcp`, or
`{ "mcpServers": { "eosin": { "command": "eosin", "args": ["mcp"] } } }`.

The MCP server works with Eosin closed: it opens, compares, measures and counts by itself.
When the Eosin window is open, it drives that window instead, so you can watch.

In the window, the reader allows an agent's screenshots once per session. With Eosin closed
there is no window to ask in: an agent you gave the server to can see the slides it opens.

## Layout

| Path | What |
|---|---|
| `apps/desktop` | the viewer (`eosin-viewer`) |
| `apps/cli` | `eosin`: control commands, agent setup and the MCP server |
| `crates/agents` | what `eosin setup` installs, and the skill |
| `crates/image` | a plain picture and its resampling |
| `crates/slide` | OpenSlide access, tile pyramid cache |
| `crates/render` | tile loading and display adjustments |
| `crates/cells` | counts nuclei, and how many are positive |
| `crates/count` | counts the cells in a box of an open slide |
| `crates/cells-wasm` | the cell counter for the browser |
| `crates/library` | cases and stains from folder and file names |
| `crates/control` | the local control channel |
| `crates/capture` | the viewing log (after Pathology-CoT) |
| `crates/places` | per-OS app folders |
| `site` | the website |

## License

MIT. Release builds include OpenSlide (LGPL-2.1) as a separate library, with its license.

The name on the start screen is drawn from the font Covered By Your Grace by Kimberly Geswein (SIL Open Font License 1.1).
The icons are OpenCode's (MIT, Anomaly) and Keyline Icons (MIT).
