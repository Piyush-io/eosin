#!/usr/bin/env bash
# Builds a macOS release in dist/, for GitHub release v<version> of Piyush-io/eosin:
#   Eosin-<version>.dmg                 first installs (scripts/package-mac.sh)
#   Eosin-<version>-macos-<arch>.zip    the update payload: the same Eosin.app, zipped by ditto
#   latest.json                         the update manifest, Ed25519-signed, that the app checks
#   *.sha256                            checksums
# The app reads releases/latest/download/latest.json, so the release must be marked latest.
#
# Signing key: EOSIN_UPDATE_KEY, else ~/.config/eosin/update-signing.key (mode 0600, never in
# the repo). Its public half is RELEASE_KEY in apps/desktop/src/update.rs. A new key is made with
# `target/tools/bin/rune-update-sign keygen --out <file>`; apps signed with the old key then
# reject the new manifests, so keep the key.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

repo="Piyush-io/eosin"
key="${EOSIN_UPDATE_KEY:-$HOME/.config/eosin/update-signing.key}"
if [ ! -f "$key" ]; then
  echo "error: no update signing key at $key" >&2
  exit 1
fi

# Rune's manifest signer, built once from the Rune revision the app pins.
rune_rev="$(sed -n 's/.*anomalyco\/rune", rev = "\([0-9a-f]*\)".*/\1/p' apps/desktop/Cargo.toml | head -1)"
tools="target/tools"
sign="$tools/bin/rune-update-sign"
if [ ! -x "$sign" ] || [ "$(cat "$tools/rune-rev" 2>/dev/null)" != "$rune_rev" ]; then
  cargo install --quiet --locked --git https://github.com/anomalyco/rune --rev "$rune_rev" \
    rune-update --bin rune-update-sign --features manifest-sign --root "$tools" \
    || cargo install --quiet --git https://github.com/anomalyco/rune --rev "$rune_rev" \
      rune-update --bin rune-update-sign --features manifest-sign --root "$tools"
  echo "$rune_rev" > "$tools/rune-rev"
fi

scripts/package-mac.sh
version="$(cargo pkgid -p wsi-desktop | sed 's/.*@//')"
app="target/package/volume/Eosin.app"

case "$(uname -m)" in
  arm64) arch=arm64; target=darwin-aarch64 ;;
  x86_64) arch=x64; target=darwin-x86_64 ;;
  *) echo "error: unknown architecture $(uname -m)" >&2; exit 1 ;;
esac

payload="dist/Eosin-$version-macos-$arch.zip"
rm -f "$payload"
ditto -c -k --keepParent "$app" "$payload"
url="https://github.com/$repo/releases/download/v$version/$(basename "$payload")"

# The sequence only grows: a manifest older than one the app has seen is refused.
"$sign" manifest \
  --app eosin --artifact desktop --channel stable \
  --version "$version" --sequence "$(date +%s)" \
  --target "$target=$payload@$url" \
  --key-file "$key" \
  --out dist/latest.json

for f in "dist/Eosin-$version.dmg" "$payload"; do
  shasum -a 256 "$f" | sed 's|dist/||' > "$f.sha256"
done

cat <<EOF

Release v$version in dist/:
$(cd dist && ls -1 "Eosin-$version.dmg" "Eosin-$version.dmg.sha256" "$(basename "$payload")" "$(basename "$payload").sha256" latest.json | sed 's/^/  /')
Upload all of them to the release, marked latest:
  gh release upload v$version --repo $repo --clobber dist/Eosin-$version.dmg dist/Eosin-$version.dmg.sha256 $payload $payload.sha256 dist/latest.json
EOF
