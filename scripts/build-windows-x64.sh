#!/usr/bin/env bash
# Build TabiR for 64-bit Windows (x86_64-pc-windows-gnu).
#
# Requirements:
#   rustup target add x86_64-pc-windows-gnu
#   a x86_64-w64-mingw32 mingw-w64 toolchain (gcc, binutils)
set -euo pipefail

cd "$(dirname "$0")/.."

if [[ -n "${MINGW_PREFIX:-}" ]]; then
    export PATH="$MINGW_PREFIX/bin:$MINGW_PREFIX/usr/bin:$PATH"
elif [[ -d "$HOME/mingw64/usr/bin" ]]; then
    export PATH="$HOME/mingw64/usr/bin:$PATH"
elif [[ -d "$HOME/mingw64/bin" ]]; then
    export PATH="$HOME/mingw64/bin:$PATH"
fi

if ! command -v x86_64-w64-mingw32-gcc >/dev/null 2>&1; then
    echo "error: x86_64-w64-mingw32-gcc not found; set MINGW_PREFIX or install mingw-w64" >&2
    exit 1
fi

cargo build --release --target x86_64-pc-windows-gnu "$@"

mkdir -p dist
rm -f dist/tabby-x64.exe dist/tabby-x86_64.exe
cp target/x86_64-pc-windows-gnu/release/tabir.exe dist/TabiR-x64.exe
rm -rf dist/assets
cp -r assets dist/
echo "Built dist/TabiR-x64.exe"