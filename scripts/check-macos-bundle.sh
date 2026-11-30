#!/bin/bash
set -euo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
BUNDLE="${1:-$ROOT/dist/Cadence Presence.app}"
test -x "$BUNDLE/Contents/MacOS/cadence-presence"
test -x "$BUNDLE/Contents/MacOS/cadence-media-query"
ARCH="$(lipo -archs "$BUNDLE/Contents/MacOS/cadence-presence")"
[[ "$ARCH" == arm64 || "$ARCH" == x86_64 ]]
[[ "$(lipo -archs "$BUNDLE/Contents/MacOS/cadence-media-query")" == "$ARCH" ]]
/usr/bin/plutil -lint "$BUNDLE/Contents/Info.plist"
python3 - "$BUNDLE" "$ROOT" <<'PY'
import plistlib
import sys
from pathlib import Path

bundle, root = map(Path, sys.argv[1:])
with open(bundle / "Contents/Info.plist", "rb") as source:
    info = plistlib.load(source)
expected = {
    "CFBundleExecutable": "cadence-presence",
    "CFBundleName": "Cadence Presence",
    "CFBundleDisplayName": "Cadence Presence",
    "CFBundleIdentifier": "app.cadence-presence.desktop",
    "CFBundlePackageType": "APPL",
    "CFBundleShortVersionString": "0.1.2",
    "CFBundleVersion": "3",
    "CFBundleIconFile": "cadence-presence-icon.icns",
    "LSUIElement": True,
}
for key, value in expected.items():
    assert info.get(key) == value, (key, info.get(key), value)
assert info.get("NSAppleEventsUsageDescription"), "missing Automation explanation"
assert (bundle / "Contents/Info.plist").read_bytes() == (root / "packaging/macos/Info.plist").read_bytes(), "stale metadata"
icon = (bundle / "Contents/Resources" / info["CFBundleIconFile"]).read_bytes()
assert len(icon) > 8 and icon[:4] == b"icns", "invalid ICNS"
assert int.from_bytes(icon[4:8], "big") == len(icon), "invalid ICNS size"
assert icon == (root / "Art/Generated/cadence-presence-icon.icns").read_bytes(), "stale icon"
assert (bundle / "Contents/MacOS/cadence-presence").read_bytes() == (root / "target/release/cadence-presence").read_bytes(), "stale executable"
helper = bundle / "Contents/MacOS/cadence-media-query"
assert not helper.is_symlink(), "helper must be a regular executable"
assert helper.read_bytes() == (root / "target/release/cadence-media-query").read_bytes(), "stale native helper"
print("Bundle executables, native architecture, exact metadata and approved ICNS smoke checks passed (no launch).")
PY
