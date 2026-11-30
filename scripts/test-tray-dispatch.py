#!/usr/bin/env python3
"""Headless test seam: exact pinned crate source + appended in-crate test only.

No registry edits or product dependency fork. Native dispatch is crate-private,
so a fresh temporary lib test build gives the test access to that entry point.
"""
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import tomllib

root = Path(__file__).resolve().parents[1]
host = next(line.split(": ", 1)[1] for line in
            subprocess.check_output(["rustc", "-vV"], text=True).splitlines() if line.startswith("host:"))
metadata = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--locked", "--offline", "--format-version=1",
     "--filter-platform", host], cwd=root))
package = next(p for p in metadata["packages"]
               if p["name"] == "tray-icon" and p["version"] == "0.21.2")
source = Path(package["manifest_path"]).parent
scratch = root / "target" / "tray-dispatch"
scratch.mkdir(parents=True, exist_ok=True)
with tempfile.TemporaryDirectory(prefix="source-", dir=scratch) as directory:
    work = Path(directory)
    (work / "src").mkdir()
    for path in (source / "src").iterdir():
        if path.name != "lib.rs":
            (work / "src" / path.name).symlink_to(path)
    original = (source / "src/lib.rs").read_bytes()
    print(f"exact_source={source / 'src/lib.rs'} sha256={hashlib.sha256(original).hexdigest()}", flush=True)
    appendix = f'''
extern crate self as tray_icon;
#[path = {json.dumps(str(root / "src/tray_events.rs"))}]
mod startup;
#[cfg(test)]
#[path = {json.dumps(str(root / "tests/fixtures/tray_dispatch.rs"))}]
mod reliability_dispatch;
'''
    (work / "src/lib.rs").write_bytes(original + appendix.encode())
    # Remove upstream example-only dev dependencies; all runtime dependency
    # declarations and native source paths remain exactly the pinned crate's.
    manifest = (source / "Cargo.toml").read_text()
    manifest = re.sub(r"(?ms)^\[(?:[^\]\n]*\.)?dev-dependencies[^\]\n]*\]\n.*?(?=^\[|\Z)", "", manifest)
    # Mirror the app's disabled default feature; do not resolve Linux-only
    # optional libxdo for this macOS-only dispatch build.
    manifest = manifest.replace('default = ["libxdo"]', 'default = []').replace(
        'libxdo = ["muda/libxdo"]', 'libxdo = []')
    (work / "Cargo.toml").write_text(manifest)
    (work / "Cargo.lock").write_bytes((root / "Cargo.lock").read_bytes())
    env = dict(os.environ, CARGO_TARGET_DIR=str(scratch))
    command = ["cargo", "test", "--offline", "--no-default-features",
               "--manifest-path", str(work / "Cargo.toml"), "--lib",
               "reliability_dispatch", "--", "--nocapture", "--test-threads=1"]
    if os.environ.get("CADENCE_TRAY_LEAKS"):
        built = subprocess.run(command[:1] + command[1:command.index("--")] + ["--no-run",
                               "--message-format=json"], env=env, capture_output=True, text=True, check=True)
        binaries = [json.loads(line)["executable"] for line in built.stdout.splitlines()
                    if json.loads(line).get("executable")]
        command = ["/usr/bin/leaks", "--atExit", "--", binaries[-1],
                   "reliability_dispatch", "--nocapture", "--test-threads=1"]
    subprocess.run(command, env=env, check=True)
    baseline = tomllib.loads((root / "Cargo.lock").read_text())["package"]
    resolved = tomllib.loads((work / "Cargo.lock").read_text())["package"]
    identities = {(p["name"], p["version"], p.get("source")) for p in baseline}
    assert all(p["name"] == "tray-icon" or
               (p["name"], p["version"], p.get("source")) in identities for p in resolved), \
        "isolated dispatch build resolved a dependency outside the app lock"
