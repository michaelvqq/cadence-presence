#!/usr/bin/env python3
"""Bounded packaging failure tests: no real Cargo, hdiutil, app or GUI."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parent.parent


class PackageTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="cadence-package-test-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        for directory in ["scripts", "packaging/macos", "Art/Generated", "target/release", "bin"]:
            (self.root / directory).mkdir(parents=True)
        for name in ["build-macos.sh", "check-macos-bundle.sh", "build-macos-dmg.sh", "check-macos-dmg.sh"]:
            source = ROOT / "scripts" / name
            self.assertTrue(source.exists(), f"missing packaging behavior: {name}")
            shutil.copyfile(source, self.root / "scripts" / name)
        shutil.copyfile(ROOT / "packaging/macos/Info.plist", self.root / "packaging/macos/Info.plist")
        shutil.copyfile(ROOT / "Art/Generated/cadence-presence-icon.icns",
                        self.root / "Art/Generated/cadence-presence-icon.icns")
        self.log = self.root / "calls"
        self.env = dict(os.environ, PATH=f"{self.root / 'bin'}:{os.environ['PATH']}",
                        CALLS=str(self.log), MODE="")
        self.tool("cargo", 'echo cargo >> "$CALLS"\n'
                  '[[ "$MODE" != cargo ]] || exit 71\n'
                  'mkdir -p target/release\nprintf binary > target/release/cadence-presence\n'
                  'chmod +x target/release/cadence-presence\n'
                  'printf helper > target/release/cadence-media-query\n'
                  'chmod +x target/release/cadence-media-query\n')
        self.tool("lipo", "echo arm64\n")
        self.tool("hdiutil", 'echo "$1" >> "$CALLS"\n'
                  '[[ "$MODE" != "$1" ]] || exit 72\n'
                  'if [[ "$1" == create ]]; then\n'
                  '  [[ "$*" == *"-format UDZO"* && "$*" != *"-ov"* ]] || exit 73\n'
                  '  for last; do :; done\nprintf fake-dmg > "$last"\nfi\n'
                  'if [[ "$1" == attach ]]; then\n'
                  '  [[ "$*" == *"-readonly -nobrowse"* ]] || exit 74\n'
                  '  while [[ "$1" != -mountpoint ]]; do shift; done\n'
                  '  cp -R "dist/Cadence Presence.app" "$2/"\n'
                  '  ln -s /Applications "$2/Applications"\n'
                  '  if [[ "$MODE" == corrupt ]]; then printf bad > "$2/Cadence Presence.app/Contents/Resources/cadence-presence-icon.icns"; fi\n'
                  'fi\n')

    def tool(self, name, body):
        path = self.root / "bin" / name
        path.write_text("#!/bin/bash\nset -e\n" + body)
        path.chmod(0o755)

    def run_package(self, mode=""):
        self.env["MODE"] = mode
        return subprocess.run(["/bin/bash", str(self.root / "scripts/build-macos-dmg.sh")],
                              cwd=self.root, env=self.env, capture_output=True, text=True, timeout=30)

    def calls(self):
        return self.log.read_text().splitlines() if self.log.exists() else []

    def test_cargo_failure_creates_no_bundle_or_dmg(self):
        self.assertNotEqual(self.run_package("cargo").returncode, 0)
        self.assertEqual(self.calls(), ["cargo"])
        self.assertFalse((self.root / "dist").exists())

    def test_missing_hdiutil_fails_before_cargo(self):
        restricted = self.root / "restricted"
        restricted.mkdir()
        for name in ["dirname", "uname", "cargo", "python3"]:
            os.symlink(shutil.which(name, path=self.env["PATH"]), restricted / name)
        self.env["PATH"] = str(restricted)
        output = self.run_package()
        self.assertNotEqual(output.returncode, 0)
        self.assertIn("hdiutil", output.stderr)
        self.assertEqual(self.calls(), [])

    def test_stale_bundle_is_rejected_without_replacement(self):
        bundle = self.root / "dist/Cadence Presence.app"
        (bundle / "Contents/MacOS").mkdir(parents=True)
        binary = bundle / "Contents/MacOS/cadence-presence"
        binary.write_text("stale")
        binary.chmod(0o755)
        self.assertNotEqual(self.run_package().returncode, 0)
        self.assertNotIn("create", self.calls())
        self.assertEqual(binary.read_text(), "stale")

    def test_bundle_checker_rejects_missing_corrupt_and_stale_inputs(self):
        built = subprocess.run(["/bin/bash", str(self.root / "scripts/build-macos.sh")],
                               cwd=self.root, env=self.env, capture_output=True, text=True, timeout=30)
        self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
        contents = self.root / "dist/Cadence Presence.app/Contents"
        icon = contents / "Resources/cadence-presence-icon.icns"
        plist = contents / "Info.plist"
        binary = contents / "MacOS/cadence-presence"
        cases = [(icon, None), (icon, b""), (icon, b"not-icns"),
                 (icon, b"icns\x00\x00\x00\x09x"),
                 (plist, plist.read_bytes().replace(b"CFBundleIconFile", b"MissingIconKey")),
                 (plist, plist.read_bytes().replace(b"reads playback", b"WRONG playback")),
                 (binary, b"stale-binary")]
        for path, replacement in cases:
            with self.subTest(path=path, replacement=replacement):
                original = path.read_bytes()
                if replacement is None:
                    path.unlink()
                else:
                    path.write_bytes(replacement)
                checked = subprocess.run(["/bin/bash", str(self.root / "scripts/check-macos-bundle.sh")],
                                         cwd=self.root, env=self.env, capture_output=True, text=True, timeout=10)
                self.assertNotEqual(checked.returncode, 0, checked.stdout + checked.stderr)
                path.write_bytes(original)
                path.chmod(0o755 if path == binary else 0o644)
        binary.write_text("stale-binary")
        self.assertNotEqual(self.run_package().returncode, 0)
        self.assertNotIn("create", self.calls())

    def test_existing_dmg_and_checksum_are_not_overwritten(self):
        dist = self.root / "dist"
        dist.mkdir()
        dmg = dist / "Cadence-Presence-0.1.2-macos-arm64.dmg"
        for output in [dmg, Path(str(dmg) + ".sha256")]:
            with self.subTest(output=output):
                output.write_text("keep")
                self.assertNotEqual(self.run_package().returncode, 0)
                self.assertEqual(output.read_text(), "keep")
                self.assertNotIn("create", self.calls())
                output.unlink()

    def test_create_verify_and_attach_errors_propagate(self):
        # Separate fixtures keep each build independent and outputs unmodified.
        for mode in ["create", "verify", "attach"]:
            with self.subTest(mode=mode):
                fixture = PackageTests()
                fixture.setUp()
                try:
                    output = fixture.run_package(mode)
                    self.assertNotEqual(output.returncode, 0, output.stdout + output.stderr)
                    self.assertIn(mode, fixture.calls())
                    if mode == "attach":
                        self.assertIn("detach", fixture.calls())
                    else:
                        self.assertNotIn("detach", fixture.calls())
                finally:
                    fixture.doCleanups()

    def test_bad_mounted_icon_detaches_and_does_not_publish(self):
        output = self.run_package("corrupt")
        self.assertNotEqual(output.returncode, 0, output.stdout + output.stderr)
        self.assertIn("detach", self.calls())
        self.assertFalse(list((self.root / "dist").glob("*.dmg")))

    def test_unsupported_architecture_is_not_mislabeled(self):
        self.tool("lipo", "echo 'arm64 x86_64'\n")
        checked = self.run_package()
        self.assertNotEqual(checked.returncode, 0)
        self.assertIn("Expected one native Mach-O architecture", checked.stderr)
        self.assertNotIn("create", self.calls())

    def test_success_has_checksum_and_detaches(self):
        output = self.run_package()
        self.assertEqual(output.returncode, 0, output.stdout + output.stderr)
        self.assertEqual(self.calls().count("detach"), 1)
        dmg = self.root / "dist/Cadence-Presence-0.1.2-macos-arm64.dmg"
        self.assertTrue(dmg.exists())
        checked = subprocess.run(["shasum", "-a", "256", "-c", dmg.name + ".sha256"],
                                 cwd=dmg.parent, capture_output=True, text=True, timeout=10)
        self.assertEqual(checked.returncode, 0, checked.stderr)

    def test_bundle_requires_exact_native_helper(self):
        built = subprocess.run(["/bin/bash", str(self.root / "scripts/build-macos.sh")],
                               cwd=self.root, env=self.env, capture_output=True, text=True, timeout=30)
        self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
        helper = self.root / "dist/Cadence Presence.app/Contents/MacOS/cadence-media-query"
        self.assertTrue(helper.is_file(), "native helper missing from bundle")
        self.assertEqual(helper.read_bytes(), (self.root / "target/release/cadence-media-query").read_bytes())
        original = helper.read_bytes()
        for replacement in [None, b"stale-helper"]:
            if replacement is None:
                helper.unlink()
            else:
                helper.write_bytes(replacement)
                helper.chmod(0o755)
            checked = subprocess.run(["/bin/bash", str(self.root / "scripts/check-macos-bundle.sh")],
                                     cwd=self.root, env=self.env, capture_output=True, text=True, timeout=10)
            self.assertNotEqual(checked.returncode, 0, checked.stdout + checked.stderr)
            helper.write_bytes(original)
            helper.chmod(0o755)


if __name__ == "__main__":
    unittest.main()
