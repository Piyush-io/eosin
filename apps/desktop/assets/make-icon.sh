#!/usr/bin/env bash
# Regenerates the app icons from icon.svg: icon.icns (macOS) and icon.png (Windows, 512 px).
# Linux uses icon.svg itself. Needs rsvg-convert (brew install librsvg) and iconutil.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
set_dir="$(mktemp -d)/icon.iconset"
mkdir -p "$set_dir"
for size in 16 32 128 256 512; do
  rsvg-convert -w "$size" -h "$size" "$here/icon.svg" -o "$set_dir/icon_${size}x${size}.png"
  rsvg-convert -w $((size * 2)) -h $((size * 2)) "$here/icon.svg" -o "$set_dir/icon_${size}x${size}@2x.png"
done
iconutil -c icns "$set_dir" -o "$here/icon.icns"
rsvg-convert -w 512 -h 512 "$here/icon.svg" -o "$here/icon.png"
rm -rf "$(dirname "$set_dir")"
echo "wrote $here/icon.icns and $here/icon.png"
