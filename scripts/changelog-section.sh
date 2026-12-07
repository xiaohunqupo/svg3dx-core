#!/usr/bin/env bash
# Print the CHANGELOG section for a version (with or without leading v).
# Usage: ./scripts/changelog-section.sh 0.2.6 [path/to/CHANGELOG.md]
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
VERSION="${1:?version required}"
VERSION="${VERSION#v}"
CHANGELOG="${2:-$ROOT/CHANGELOG.md}"

if [[ ! -f "$CHANGELOG" ]]; then
  echo "Missing $CHANGELOG" >&2
  exit 1
fi

awk -v ver="$VERSION" '
  $0 ~ "^## \\[" ver "\\]" { flag=1; print; next }
  flag && /^## \[/ { exit }
  flag { print }
' "$CHANGELOG"
