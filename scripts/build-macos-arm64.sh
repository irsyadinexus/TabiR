#!/usr/bin/env bash
# Build TabiR for Apple Silicon macOS (aarch64-apple-darwin).
#
# Requires macOS, Xcode Command Line Tools, and Rust. The resulting app bundle
# is unsigned; sign and notarize it separately for distribution.
set -euo pipefail

cd "$(dirname "$0")/.."

TARGET=aarch64-apple-darwin
APP=dist/TabiR.app
ZIP=dist/TabiR-arm64.app.zip
DMG=dist/TabiR-arm64.dmg
export MACOSX_DEPLOYMENT_TARGET=26.0

if [[ "$(uname -s)" != "Darwin" ]]; then
    echo "error: the macOS build must run on macOS" >&2
    exit 1
fi

if (( $(sw_vers -productVersion | cut -d. -f1) < 26 )); then
    echo "error: the macOS build requires macOS 26 or later" >&2
    exit 1
fi

if ! rustup target list --installed | grep -qx "$TARGET"; then
    rustup target add "$TARGET"
fi

cargo build --release --target "$TARGET" "$@"

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
if [[ -z "$version" ]]; then
    echo "error: could not read the package version from Cargo.toml" >&2
    exit 1
fi

rm -rf "$APP" "$ZIP" "$DMG"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources/assets"
cp "target/$TARGET/release/tabir" "$APP/Contents/MacOS/tabir"
cp assets/macos/Info.plist "$APP/Contents/Info.plist"
sed -i '' "s/__VERSION__/$version/g" "$APP/Contents/Info.plist"
iconset="$(mktemp -d)/TabiR.iconset"
mkdir -p "$iconset"
for size in 16 32 128 256 512; do
    sips -z "$size" "$size" assets/icon.png \
        --out "$iconset/icon_${size}x${size}.png" >/dev/null
    sips -z "$((size * 2))" "$((size * 2))" assets/icon.png \
        --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$APP/Contents/Resources/icon.icns"
rm -rf "$(dirname "$iconset")"
cp -R assets/. "$APP/Contents/Resources/assets/"
cp README.md LICENSE "$APP/Contents/Resources/"
chmod +x "$APP/Contents/MacOS/tabir"

ditto -c -k --sequesterRsrc --keepParent "$APP" "$ZIP"

# A standard drag-to-install disk image: the app plus an Applications symlink.
dmg_stage=$(mktemp -d)
ditto "$APP" "$dmg_stage/TabiR.app"
ln -s /Applications "$dmg_stage/Applications"
printf '%s\n' \
    "Drag TabiR.app to the Applications folder." \
    "" \
    "The app is unsigned. After copying it to /Applications, run:" \
    "  xattr -dr com.apple.quarantine /Applications/TabiR.app" \
    > "$dmg_stage/Installation.txt"
hdiutil create -volname "TabiR" -srcfolder "$dmg_stage" -ov -format UDZO "$DMG"
rm -rf "$dmg_stage"
hdiutil verify "$DMG"

# Verify the image mounts and contains the app and drag-to-Applications link.
mountpoint=$(mktemp -d)
hdiutil attach "$DMG" -readonly -nobrowse -mountpoint "$mountpoint" -quiet
trap 'hdiutil detach "$mountpoint" -force -quiet >/dev/null 2>&1 || true; rm -rf "$mountpoint"' EXIT
[[ -x "$mountpoint/TabiR.app/Contents/MacOS/tabir" ]]
[[ -L "$mountpoint/Applications" ]]
hdiutil detach "$mountpoint" -quiet
rm -rf "$mountpoint"
trap - EXIT

echo "Built $ZIP"
echo "Built $DMG"
