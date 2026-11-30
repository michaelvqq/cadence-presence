#!/bin/bash
set -euo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
DMG="${1:?Usage: check-macos-dmg.sh path/to/package.dmg}"
hdiutil verify "$DMG"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/cadence-dmg-check.XXXXXX")"
MOUNT="$WORK/volume"
mkdir "$MOUNT"
ATTACHED=0
cleanup() {
    local status=$?
    trap - EXIT
    if [[ "$ATTACHED" == 1 ]]; then
        if ! hdiutil detach "$MOUNT"; then
            echo "Could not detach verification mount: $MOUNT" >&2
            echo "Retaining mount directory for diagnosis: $WORK" >&2
            exit 1
        fi
    fi
    python3 - "$WORK" <<'PY'
import shutil, sys
shutil.rmtree(sys.argv[1])
PY
    exit "$status"
}
trap cleanup EXIT
# Even a failed attach can have mounted a device before reporting an error.
ATTACHED=1
hdiutil attach -readonly -nobrowse -mountpoint "$MOUNT" "$DMG"
bash "$ROOT/scripts/check-macos-bundle.sh" "$MOUNT/Cadence Presence.app"
[[ -L "$MOUNT/Applications" && "$(readlink "$MOUNT/Applications")" == /Applications ]]
python3 - "$MOUNT" "$ROOT" <<'PY'
import hashlib, pathlib, sys
mount, root = map(pathlib.Path, sys.argv[1:])
for relative, source in [
    ("MacOS/cadence-presence", root / "target/release/cadence-presence"),
    ("MacOS/cadence-media-query", root / "target/release/cadence-media-query"),
    ("Resources/cadence-presence-icon.icns", root / "Art/Generated/cadence-presence-icon.icns"),
]:
    data = (mount / "Cadence Presence.app/Contents" / relative).read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    assert digest == hashlib.sha256(source.read_bytes()).hexdigest(), relative
    print(f"Mounted {relative} SHA-256: {digest}")
print("Read-only no-browse package inspection passed; /Applications symlink verified. No launch.")
PY
