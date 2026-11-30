#!/usr/bin/env python3
"""Real Cargo/helper layout tests without player queries, GUI, or dependencies."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]


class NativeBuildTests(unittest.TestCase):
    def test_profiles_relocation_and_missing_output_recovery(self):
        with tempfile.TemporaryDirectory(prefix="cadence-native-build-") as directory:
            root = Path(directory)
            (root / "src/platform").mkdir(parents=True)
            (root / "Cargo.toml").write_text(
                '[package]\nname="native-build-fixture"\nversion="0.0.0"\nedition="2021"\n')
            (root / "src/main.rs").write_text("fn main() {}\n")
            shutil.copyfile(ROOT / "build.rs", root / "build.rs")
            shutil.copyfile(ROOT / "src/platform/media_query.m", root / "src/platform/media_query.m")
            target = root / "custom-target"
            host = next(line.split(": ", 1)[1] for line in subprocess.check_output(
                ["rustc", "-vV"], text=True).splitlines() if line.startswith("host:"))
            for profile, triple in [("debug", None), ("release", None), ("debug", host)]:
                command = ["cargo", "build", "--offline", "--target-dir", str(target)]
                if profile == "release":
                    command.append("--release")
                if triple:
                    command.extend(["--target", triple])
                for attempt in range(2):
                    subprocess.run(command, cwd=root, check=True, capture_output=True, timeout=60)
                    helper = (target / triple if triple else target) / profile / "cadence-media-query"
                    self.assertTrue(helper.is_file(), f"{profile} helper missing after build {attempt}")
                    self.assertTrue(os.access(helper, os.X_OK))
                    relocated = root / f"relocated-{profile}.app/Contents/MacOS"
                    relocated.mkdir(parents=True, exist_ok=True)
                    destination = relocated / helper.name
                    shutil.copyfile(helper, destination)
                    destination.chmod(0o755)
                    # Invalid selector returns a finite diagnostic before any lookup/send.
                    result = subprocess.run([str(destination), "invalid-selector"],
                                            capture_output=True, timeout=3, check=False)
                    self.assertEqual(result.returncode, 1)
                    self.assertEqual(result.stderr, b"")
                    self.assertEqual(json.loads(result.stdout),
                                     {"error": {"code": -1700, "stage": "lookup"}})
                    if attempt == 0:
                        modified = helper.stat().st_mtime_ns
                        subprocess.run(command, cwd=root, check=True, capture_output=True, timeout=60)
                        self.assertEqual(helper.stat().st_mtime_ns, modified,
                                         "cached Cargo build rewrote an unchanged helper")
                        # A byte-identical sibling that lost execute bits must be
                        # repaired whenever the build script runs (touching an input
                        # forces a rerun; a plain chmod alone does not invalidate it).
                        helper.chmod(0o644)
                        (root / "src/platform/media_query.m").touch()
                        subprocess.run(command, cwd=root, check=True, capture_output=True, timeout=60)
                        self.assertTrue(os.access(helper, os.X_OK),
                                        "non-executable sibling was not repaired")
                        # A symlinked sibling must be replaced, never written through.
                        sentinel = root / "symlink-target-sentinel"
                        sentinel.write_bytes(b"sentinel must remain untouched")
                        helper.unlink()
                        helper.symlink_to(sentinel)
                        (root / "src/platform/media_query.m").touch()
                        subprocess.run(command, cwd=root, check=True, capture_output=True, timeout=60)
                        self.assertFalse(helper.is_symlink(),
                                         "symlinked sibling was not replaced")
                        self.assertTrue(os.access(helper, os.X_OK))
                        self.assertEqual(sentinel.read_bytes(), b"sentinel must remain untouched",
                                         "build wrote through a symlinked sibling")
                        helper.unlink()  # Only this fixture's owned output.


if __name__ == "__main__":
    unittest.main()
