#!/bin/bash
set -euo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
BUNDLE="$ROOT/dist/Cadence Presence.app"
[[ "$(uname -s)" == Darwin ]] || { echo "DMG packaging requires macOS." >&2; exit 1; }
for tool in python3 hdiutil cargo lipo ditto shasum; do
    command -v "$tool" >/dev/null 2>&1 || { echo "Required packaging tool missing: $tool" >&2; exit 1; }
done
cd -- "$ROOT"
# Rebuild even when a bundle exists: smoke checks reject stale release copies.
cargo build --release --locked --target-dir "$ROOT/target"
VERSION="$(python3 -c 'import plistlib,sys; print(plistlib.load(open(sys.argv[1],"rb"))["CFBundleShortVersionString"])' "$ROOT/packaging/macos/Info.plist")"
ARCH="$(lipo -archs "$ROOT/target/release/cadence-presence")"
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Unsupported version: $VERSION" >&2; exit 1; }
[[ "$ARCH" == arm64 || "$ARCH" == x86_64 ]] || { echo "Expected one native Mach-O architecture, got: $ARCH" >&2; exit 1; }
DMG="$ROOT/dist/Cadence-Presence-$VERSION-macos-$ARCH.dmg"
for output in "$DMG" "$DMG.sha256"; do
    if [[ -e "$output" || -L "$output" ]]; then
        echo "Refusing to replace existing output: $output" >&2
        exit 1
    fi
done
if [[ ! -e "$BUNDLE" && ! -L "$BUNDLE" ]]; then
    bash "$ROOT/scripts/build-macos.sh"
fi
bash "$ROOT/scripts/check-macos-bundle.sh"
# Same filesystem as the final output, so non-clobbering hard-link publication works.
WORK="$(mktemp -d "$ROOT/dist/.cadence-dmg.XXXXXX")"
cleanup() {
    python3 - "$WORK" <<'PY'
import shutil, sys
shutil.rmtree(sys.argv[1])
PY
}
trap cleanup EXIT
mkdir "$WORK/stage"
ditto "$BUNDLE" "$WORK/stage/Cadence Presence.app"
ln -s /Applications "$WORK/stage/Applications"
hdiutil create -volname "Cadence Presence" -srcfolder "$WORK/stage" -format UDZO "$WORK/package.dmg"
bash "$ROOT/scripts/check-macos-dmg.sh" "$WORK/package.dmg"
# Hard links publish without clobbering any destination created during the build.
ln "$WORK/package.dmg" "$DMG"
(cd "$ROOT/dist" && shasum -a 256 "$(basename "$DMG")") > "$WORK/checksum"
ln "$WORK/checksum" "$DMG.sha256"
echo "Built local non-notarized $ARCH package: $DMG"
