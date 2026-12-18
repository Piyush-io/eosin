#!/usr/bin/env bash
# Builds Eosin and installs it as ~/Applications/Eosin.app, with its icon, through Rune's
# installer (stage, sign ad hoc, swap atomically, relaunch), and installs the `eosin` command
# line to ~/.local/bin (EOSIN_BIN_DIR to change it) so agents can reach the viewer.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
rune="${RUNE_DIR:-$root/.vendor-ref/rune}"
cd "$root"
cargo build --release -p wsi-desktop -p wsi-cli

# The app was "WSI Viewer" before it was named: take the old bundle and command out of the way.
old_app="$HOME/Applications/WSI Viewer.app"
if [ -d "$old_app" ]; then
  osascript -e 'quit app "WSI Viewer"' >/dev/null 2>&1 || true
  rm -rf "$old_app"
fi

"$rune/scripts/mac-app" \
  --name Eosin \
  --id io.github.piyush-io.eosin \
  --exe eosin-viewer \
  --bin target/release/eosin-viewer \
  --icon apps/desktop/assets/icon.icns

bin_dir="${EOSIN_BIN_DIR:-$HOME/.local/bin}"
mkdir -p "$bin_dir"
install -m 755 target/release/eosin "$bin_dir/eosin"
case ":$PATH:" in *":$bin_dir:"*) ;; *) echo "note: $bin_dir is not on your PATH" ;; esac

cat <<EOF

Installed Eosin and $bin_dir/eosin.
Give an agent the viewer's tools (it starts the viewer itself when it isn't open):
  Claude Code   claude mcp add eosin -- eosin mcp
  JSON config   { "mcpServers": { "eosin": { "command": "eosin", "args": ["mcp"] } } }
EOF
