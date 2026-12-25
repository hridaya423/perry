import os
from pathlib import Path
import subprocess
import tempfile
import unittest


SIGNER = Path(__file__).with_name("sign-distribution.sh")
REQUIRED_CODE_PATHS = (
    "Contents/MacOS/Perry",
    "Contents/MacOS/perry-mcp",
    "Contents/MacOS/perry-voice",
    "Contents/Frameworks/Sparkle.framework",
    "Contents/Frameworks/Sparkle.framework/Versions/Current/Sparkle",
    "Contents/Frameworks/Sparkle.framework/Versions/Current/Autoupdate",
    "Contents/Frameworks/Sparkle.framework/Versions/Current/Updater.app",
    "Contents/Frameworks/Sparkle.framework/Versions/Current/Updater.app/Contents/MacOS/Updater",
    "Contents/Frameworks/Sparkle.framework/Versions/Current/XPCServices/Downloader.xpc",
    "Contents/Frameworks/Sparkle.framework/Versions/Current/XPCServices/Downloader.xpc/Contents/MacOS/Downloader",
    "Contents/Frameworks/Sparkle.framework/Versions/Current/XPCServices/Installer.xpc",
    "Contents/Frameworks/Sparkle.framework/Versions/Current/XPCServices/Installer.xpc/Contents/MacOS/Installer",
)
SIGN_ORDER = (
    "Contents/MacOS/perry-mcp",
    "Contents/MacOS/perry-voice",
    "Contents/Frameworks/Sparkle.framework/Versions/Current/XPCServices/Installer.xpc",
    "Contents/Frameworks/Sparkle.framework/Versions/Current/XPCServices/Downloader.xpc",
    "Contents/Frameworks/Sparkle.framework/Versions/Current/Autoupdate",
    "Contents/Frameworks/Sparkle.framework/Versions/Current/Updater.app",
    "Contents/Frameworks/Sparkle.framework",
)


class DistributionSigningTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory(prefix="perry-signing-test-")
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name)
        self.app = self.root / "Perry.app"
        for name, version in (("Sparkle", "B"),):
            versions = self.app / f"Contents/Frameworks/{name}.framework/Versions"
            (versions / version).mkdir(parents=True)
            (versions / "Current").symlink_to(version)
        for relative_path in REQUIRED_CODE_PATHS:
            path = self.app / relative_path
            if path.suffix in {".framework", ".app", ".xpc"}:
                path.mkdir(parents=True, exist_ok=True)
            else:
                path.parent.mkdir(parents=True, exist_ok=True)
                path.touch()
        self.entitlements = self.root / "Perry.entitlements"
        self.entitlements.write_text("entitlements", encoding="utf-8")
        commands = self.root / "commands"
        commands.mkdir()
        codesign = commands / "codesign"
        codesign.write_text(
            "#!/bin/sh\n"
            "for argument in \"$@\"; do\n"
            "  printf '%s\\t' \"$argument\" >> \"${CODESIGN_CAPTURE}\"\n"
            "done\n"
            "printf '\\n' >> \"${CODESIGN_CAPTURE}\"\n"
            "if [ -n \"${CODESIGN_FAIL_TARGET:-}\" ]; then\n"
            "  for argument in \"$@\"; do\n"
            "    [ \"${argument}\" = \"${CODESIGN_FAIL_TARGET}\" ] && exit 23\n"
            "  done\n"
            "fi\n"
            "exit 0\n",
            encoding="utf-8",
        )
        codesign.chmod(0o755)
        self.capture = self.root / "codesign-calls"
        self.environment = dict(
            os.environ,
            PATH=f"{commands}:/usr/bin:/bin",
            CODESIGN_CAPTURE=str(self.capture),
            CODESIGN_FAIL_TARGET="",
        )

    def run_signer(self, fail_target=""):
        environment = dict(self.environment, CODESIGN_FAIL_TARGET=fail_target)
        return subprocess.run(
            ["/bin/sh", str(SIGNER), str(self.app), "TEST IDENTITY", str(self.entitlements)],
            env=environment,
            capture_output=True,
            text=True,
            timeout=10,
        )

    def captured_calls(self):
        if not self.capture.exists():
            return []
        return [line.split("\t")[:-1] for line in self.capture.read_text(encoding="utf-8").splitlines()]

    def test_signs_required_code_leaf_to_parent_and_app_last(self):
        result = self.run_signer()
        self.assertEqual(result.returncode, 0, result.stderr)
        calls = self.captured_calls()
        expected_targets = [str(self.app / relative_path) for relative_path in SIGN_ORDER]
        expected_targets.append(str(self.app))
        self.assertEqual([call[-1] for call in calls], expected_targets)
        for call in calls:
            self.assertIn("--force", call)
            self.assertIn("--timestamp", call)
            options_index = call.index("--options")
            self.assertEqual(call[options_index + 1], "runtime")
            sign_index = call.index("--sign")
            self.assertEqual(call[sign_index + 1], "TEST IDENTITY")
            self.assertNotIn("--deep", call)
        self.assertIn("--preserve-metadata=entitlements", calls[3])
        self.assertTrue(all("--preserve-metadata=entitlements" not in call for call in calls[:3] + calls[4:-1]))
        self.assertIn("--entitlements", calls[-1])
        self.assertEqual(calls[-1][calls[-1].index("--entitlements") + 1], str(self.entitlements))
        self.assertTrue(all("--entitlements" not in call for call in calls[:-1]))

    def test_sign_failure_stops_before_app_seal(self):
        failure_target = str(self.app / SIGN_ORDER[3])
        result = self.run_signer(failure_target)
        self.assertNotEqual(result.returncode, 0)
        calls = self.captured_calls()
        self.assertEqual([call[-1] for call in calls], [str(self.app / path) for path in SIGN_ORDER[:4]])
        self.assertNotIn(str(self.app), [call[-1] for call in calls])

    def test_missing_nested_code_fails_before_any_sign(self):
        missing_target = self.app / REQUIRED_CODE_PATHS[-1]
        missing_target.unlink()
        result = self.run_signer()
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.captured_calls(), [])

    def test_broken_framework_version_link_fails_before_any_sign(self):
        current = self.app / "Contents/Frameworks/Sparkle.framework/Versions/Current"
        current.unlink()
        current.symlink_to("missing-version")
        result = self.run_signer()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("missing nested code object", result.stderr)
        self.assertEqual(self.captured_calls(), [])


if __name__ == "__main__":
    unittest.main()
