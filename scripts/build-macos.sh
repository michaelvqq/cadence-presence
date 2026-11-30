#!/bin/bash
set -euo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
BUNDLE="$ROOT/dist/Cadence Presence.app"

if [[ "$(uname -s)" != "Darwin" ]]; then
    echo "Cadence Presence bundling requires macOS." >&2
    exit 1
fi
if [[ -e "$BUNDLE" || -L "$BUNDLE" ]]; then
    echo "Refusing to replace existing output: $BUNDLE" >&2
    echo "Move it aside before rebuilding; no existing bundle was changed." >&2
    exit 1
fi

if ! command -v python3 >/dev/null 2>&1; then
    echo "Python 3 (python3) is required for bundle smoke checks." >&2
    exit 1
fi

cd -- "$ROOT"
# Fix the target directory so an inherited CARGO_TARGET_DIR cannot redirect copies.
cargo build --release --locked --target-dir "$ROOT/target"
/usr/bin/plutil -lint "$ROOT/packaging/macos/Info.plist"
test -x "$ROOT/target/release/cadence-presence"
test -x "$ROOT/target/release/cadence-media-query"
mkdir -p -- "$ROOT/dist"
# Non-recursive mkdir refuses a destination created since the check above.
mkdir -- "$BUNDLE"
mkdir -p -- "$BUNDLE/Contents/MacOS"
mkdir -p -- "$BUNDLE/Contents/Resources"
cp -- "$ROOT/target/release/cadence-presence" "$BUNDLE/Contents/MacOS/cadence-presence"
cp -- "$ROOT/target/release/cadence-media-query" "$BUNDLE/Contents/MacOS/cadence-media-query"
cp -- "$ROOT/packaging/macos/Info.plist" "$BUNDLE/Contents/Info.plist"
cp -- "$ROOT/Art/Generated/cadence-presence-icon.icns" "$BUNDLE/Contents/Resources/cadence-presence-icon.icns"
bash "$ROOT/scripts/check-macos-bundle.sh"
echo "Built development bundle: $BUNDLE"
