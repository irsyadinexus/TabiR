#!/usr/bin/env bash
# Build the per-machine TabiR Windows installer with NSIS.
#
# Requirements:
#   makensis (NSIS 3)
#   dist/TabiR-x64 staged by scripts/build-windows-x64.sh and the release
#   packaging step (TabiR-x64.exe, assets, README.md, LICENSE)
set -euo pipefail

cd "$(dirname "$0")/.."

if ! command -v makensis >/dev/null 2>&1; then
    echo "error: makensis not found; install NSIS 3" >&2
    exit 1
fi

if [[ ! -x dist/TabiR-x64/TabiR-x64.exe ]]; then
    echo "error: dist/TabiR-x64/TabiR-x64.exe not found; stage the release files first" >&2
    exit 1
fi

version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -1)
if [[ -z "$version" ]]; then
    echo "error: could not read the package version from Cargo.toml" >&2
    exit 1
fi

makensis -V2 -DVERSION="$version" installer/windows/tabir.nsi
echo "Built dist/TabiR-x64-setup.exe (TabiR $version)"
