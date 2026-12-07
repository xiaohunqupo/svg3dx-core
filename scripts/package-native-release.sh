#!/usr/bin/env bash
# Assemble a native release zip for Linux (CI / local).
# Usage: ./scripts/package-native-release.sh <version> <out-dir>
# Expects prior: cargo build -p svg3dx-ffi-c --release, cmake dump_json Release.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
VERSION="${1:?version required (e.g. 0.2.6)}"
OUT_DIR="${2:?output directory required}"
mkdir -p "$OUT_DIR"
OUT_DIR="$(cd "$OUT_DIR" && pwd)"
TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"

STAGE="$OUT_DIR/stage"
ZIP_NAME="svg3dx-core-v${VERSION}-linux-x64.zip"
rm -rf "$STAGE"
mkdir -p "$STAGE/include" "$STAGE/lib" "$STAGE/bin"

cp "$ROOT/cpp/include/svg3dx.h" "$STAGE/include/"
cp "$TARGET_DIR/release/libsvg3dx_core.so" "$STAGE/lib/"

DUMP="$ROOT/cpp/build/dump_json"
if [[ ! -f "$DUMP" ]]; then
  DUMP="$ROOT/cpp/build/Release/dump_json"
fi
cp "$DUMP" "$STAGE/bin/dump_json"
chmod +x "$STAGE/bin/dump_json"

cat >"$STAGE/README.txt" <<EOF
svg3dx-core v${VERSION} — Linux x64 native C ABI

Contents:
  include/svg3dx.h
  lib/libsvg3dx_core.so
  bin/dump_json

Smoke:
  ./bin/dump_json path/to/file.svg3dx --dll ./lib/libsvg3dx_core.so

Toolchain: ${TOOLCHAIN_NOTE:-unspecified}

Docs: https://github.com/xiaohunqupo/svg3dx-core
crates.io: https://crates.io/crates/svg3dx-core
EOF

(
  cd "$STAGE"
  zip -r "$OUT_DIR/$ZIP_NAME" include lib bin README.txt
)
echo "Wrote $OUT_DIR/$ZIP_NAME"
