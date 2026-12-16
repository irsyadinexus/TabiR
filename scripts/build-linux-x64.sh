#!/usr/bin/env bash
# Build TabiR for Linux x86_64 (Ubuntu).
#
# Produces:
#   dist/TabiR-x64-linux.tar.gz   portable directory
#   dist/TabiR-x64-linux.deb      Debian/Ubuntu package
#
# Requirements: Rust (with the host x86_64-unknown-linux-gnu target),
# dpkg-deb and objdump. The binary embeds its fonts, colour schemes, locales
# and configuration defaults.
set -euo pipefail

cd "$(dirname "$0")/.."

if [[ "$(uname -s)" != "Linux" ]]; then
    echo "error: the Linux build must run on Linux" >&2
    exit 1
fi

arch="$(uname -m)"
if [[ "$arch" != "x86_64" && "$arch" != "amd64" ]]; then
    echo "error: this script builds Linux x64 only (found $arch)" >&2
    exit 1
fi

if ! command -v dpkg-deb >/dev/null 2>&1; then
    echo "error: dpkg-deb not found; install the dpkg package" >&2
    exit 1
fi

version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -1)
if [[ -z "$version" ]]; then
    echo "error: could not read the package version from Cargo.toml" >&2
    exit 1
fi

cargo build --release "$@"

BIN=target/release/tabir
STAGE=dist/TabiR-x64-linux
DEBROOT=dist/.TabiR-deb
TARBALL=dist/TabiR-x64-linux.tar.gz
DEB=dist/TabiR-x64-linux.deb

if [[ ! -x "$BIN" ]]; then
    echo "error: missing release binary at $BIN" >&2
    exit 1
fi

rm -rf "$STAGE" "$DEBROOT" "$TARBALL" "$DEB"
mkdir -p "$STAGE"

# Portable archive: a self-contained binary plus desktop integration files.
install -m 755 "$BIN" "$STAGE/tabir"
install -m 644 README.md LICENSE "$STAGE/"
install -m 644 assets/linux/tabir.desktop "$STAGE/tabir.desktop"
install -m 644 assets/icon.png "$STAGE/icon.png"
tar -czf "$TARBALL" -C dist "$(basename "$STAGE")"

# Debian package for Ubuntu/Debian x64.
install -Dm755 "$BIN" "$DEBROOT/usr/bin/tabir"
install -Dm644 assets/linux/tabir.desktop "$DEBROOT/usr/share/applications/tabir.desktop"
install -Dm644 assets/icon.png "$DEBROOT/usr/share/icons/hicolor/1024x1024/apps/tabir.png"
install -Dm644 README.md "$DEBROOT/usr/share/doc/tabir/README.md"
install -Dm644 LICENSE "$DEBROOT/usr/share/doc/tabir/copyright"
install -Dm644 assets/OFL.txt "$DEBROOT/usr/share/doc/tabir/OFL.txt"
mkdir -p "$DEBROOT/DEBIAN"

glibc_version=""
if command -v objdump >/dev/null 2>&1; then
    glibc_version="$(
        objdump -T "$BIN" 2>/dev/null \
            | grep -o 'GLIBC_[0-9][0-9.]*' \
            | sed 's/^GLIBC_//' \
            | sort -Vu \
            | tail -n 1 || true
    )"
fi
libc_dep="libc6"
if [[ -n "$glibc_version" ]]; then
    libc_dep="libc6 (>= $glibc_version)"
fi

depends="$libc_dep, libgcc-s1, libx11-6, libxcursor1, libxi6, libxrandr2, libxinerama1, libxxf86vm1, libxrender1, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libwayland-cursor0, libwayland-egl1 | libwayland-egl1-mesa, libgl1, libegl1, libvulkan1"
installed_size=$(du -sk "$DEBROOT" | cut -f1)

cat > "$DEBROOT/DEBIAN/control" <<CONTROL
Package: tabir
Version: $version
Section: x11
Priority: optional
Architecture: amd64
Maintainer: TabiR Contributors <irsyadinexus@users.noreply.github.com>
Installed-Size: $installed_size
Depends: $depends
Recommends: xdg-utils, libnotify-bin, openssh-client
Homepage: https://github.com/irsyadinexus/TabiR
Description: native Rust terminal emulator ported from Tabby
 TabiR is a GPU-accelerated terminal emulator with local shells, SSH,
 serial and telnet sessions, profiles, split panes and session recovery.
CONTROL

dpkg-deb --root-owner-group --build "$DEBROOT" "$DEB"
rm -rf "$DEBROOT"

echo "Built $TARBALL"
echo "Built $DEB"
