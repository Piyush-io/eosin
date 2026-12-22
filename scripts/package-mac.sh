#!/usr/bin/env bash
# Builds dist/Eosin-<version>.dmg: Eosin.app with the viewer, the `eosin` command and
# OpenSlide 4 (openslide-bin, one self-contained universal library) inside, signed ad hoc.
# The machine that opens it needs nothing else installed.
#
# MAC_APP_SIGN=<identity> signs with a Developer ID instead of ad hoc (not notarized either way).
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

openslide_bin_version=4.0.1.2
openslide_bin="openslide-bin-$openslide_bin_version-macos-arm64-x86_64"
openslide_url="https://github.com/openslide/openslide-bin/releases/download/v$openslide_bin_version/$openslide_bin.tar.xz"
identity="${MAC_APP_SIGN:--}"

version="$(cargo pkgid -p wsi-desktop | sed 's/.*@//')"
cargo build --release -p wsi-desktop -p wsi-cli

# OpenSlide, cached under target/ so a rebuild doesn't download it again.
vendor="target/vendor"
if [ ! -f "$vendor/$openslide_bin/lib/libopenslide.1.dylib" ]; then
  mkdir -p "$vendor"
  curl -fsSL "$openslide_url" | tar -xJ -C "$vendor"
fi

stage="target/package/Eosin.app"
rm -rf "target/package" && mkdir -p "$stage/Contents/"{MacOS,Frameworks,Resources/licenses}
contents="$stage/Contents"

cp "$vendor/$openslide_bin/lib/libopenslide.1.dylib" "$contents/Frameworks/"
cp -R "$vendor/$openslide_bin/licenses/." "$contents/Resources/licenses/"
cp LICENSE "$contents/Resources/licenses/Eosin"
cp apps/desktop/assets/icon.icns "$contents/Resources/icon.icns"

# Both binaries load OpenSlide from the bundle, not from Homebrew.
for exe in eosin-viewer eosin; do
  out="$contents/MacOS/$exe"
  cp "target/release/$exe" "$out"
  strip -S "$out"
  linked="$(otool -L "$out" | awk '/libopenslide/ { print $1 }')"
  if [ -n "$linked" ] && [ "$linked" != "@rpath/libopenslide.1.dylib" ]; then
    install_name_tool -change "$linked" "@rpath/libopenslide.1.dylib" "$out"
  fi
  install_name_tool -add_rpath "@executable_path/../Frameworks" "$out"
done

# What Finder offers to open with Eosin: the extensions the library reads.
extensions="$(sed -n 's/^pub const SLIDE_EXTENSIONS.*= &\[\(.*\)\];/\1/p' crates/library/src/lib.rs | tr -d '" ' | tr ',' '\n' | sed 's|.*|<string>&</string>|' | tr -d '\n')"
if [ -z "$extensions" ]; then
  echo "error: no SLIDE_EXTENSIONS in crates/library/src/lib.rs" >&2
  exit 1
fi

cat > "$contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Eosin</string>
  <key>CFBundleDisplayName</key><string>Eosin</string>
  <key>CFBundleIdentifier</key><string>io.github.piyush-io.eosin</string>
  <key>CFBundleExecutable</key><string>eosin-viewer</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.medical</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key><string>Whole-slide image</string>
      <key>CFBundleTypeRole</key><string>Viewer</string>
      <key>LSHandlerRank</key><string>Alternate</string>
      <key>CFBundleTypeExtensions</key>
      <array>$extensions</array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key><string>Folder of slides</string>
      <key>CFBundleTypeRole</key><string>Viewer</string>
      <key>LSHandlerRank</key><string>Alternate</string>
      <key>LSItemContentTypes</key>
      <array><string>public.folder</string></array>
    </dict>
  </array>
  <key>NSDesktopFolderUsageDescription</key><string>Eosin opens the slides you keep on your Desktop. It only reads them.</string>
  <key>NSDocumentsFolderUsageDescription</key><string>Eosin opens the slides you keep in Documents. It only reads them.</string>
  <key>NSDownloadsFolderUsageDescription</key><string>Eosin opens the slides you keep in Downloads. It only reads them.</string>
  <key>NSRemovableVolumesUsageDescription</key><string>Eosin opens slides on external drives. It only reads them.</string>
  <key>NSNetworkVolumesUsageDescription</key><string>Eosin opens slides on network shares. It only reads them.</string>
</dict>
</plist>
EOF

# Sign inside out: the library, the helper command, then the app.
codesign --force --sign "$identity" --timestamp=none "$contents/Frameworks/libopenslide.1.dylib"
codesign --force --sign "$identity" --timestamp=none "$contents/MacOS/eosin"
codesign --force --sign "$identity" --timestamp=none "$stage"
codesign --verify --strict --deep "$stage"

# Check: nothing may still point at Homebrew.
if otool -L "$contents/MacOS/"* | grep -q /opt/homebrew; then
  echo "error: a binary still links a Homebrew library" >&2
  exit 1
fi

mkdir -p dist
dmg="dist/Eosin-$version.dmg"
volume="target/package/volume"
mkdir -p "$volume"
mv "$stage" "$volume/"
ln -s /Applications "$volume/Applications"
rm -f "$dmg"
hdiutil create -quiet -volname "Eosin $version" -srcfolder "$volume" -fs HFS+ -format ULFO "$dmg"
echo "$dmg ($(du -h "$dmg" | cut -f1))"
