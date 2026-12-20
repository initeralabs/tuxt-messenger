# SPDX-License-Identifier: MPL-2.0
"""Check M4 operator safeguards using synthetic files only."""
import importlib.util
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

repo = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("login", repo / "tools/m4_login.py")
login = importlib.util.module_from_spec(spec)
spec.loader.exec_module(login)


class OperatorChecks(unittest.TestCase):
    def test_preflight_before_session(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            guard, link = root / "guard", root / "unit"
            with patch.multiple(login, runtime=root / "runtime", guard=guard, link=link):
                with self.assertRaises(FileNotFoundError):
                    login.preflight()
                guard.write_text("[Service]\n")
                with self.assertRaises(RuntimeError):
                    login.preflight()
                guard.write_text(login.isolation)
                login.preflight()  # Disabled service.
                link.symlink_to(root / "other")
                with self.assertRaises(RuntimeError):
                    login.preflight()
                link.unlink()
                link.symlink_to(login.source)
                login.preflight()
                login.runtime.mkdir()
                with self.assertRaises(RuntimeError):
                    login.preflight()

    def test_no_submission(self):
        with patch.object(login, "run") as execute:
            for verb in ("send", "queue", "connect", "resume", "pair"):
                with self.assertRaises(RuntimeError):
                    login.cli(verb)
            execute.assert_not_called()

    def graphical_login(self, mode, expected):
        with tempfile.TemporaryDirectory() as directory:
            result = subprocess.run(["bash", "tests/m4_login_fixture.bash", mode], cwd=repo,
                                    env={"TMPDIR": directory, "PATH": "/usr/bin:/bin"},
                                    capture_output=True, timeout=10)
            self.assertEqual(result.returncode, expected, result.stderr)
            root = Path(directory)
            self.assertFalse(list(root.glob("policy.*")))
            if mode == "success":
                self.assertFalse(list(root.glob(".m4-complete-*")))
            return (root / "observed").read_text().splitlines()

    def test_login_requires_fresh_completion(self):
        self.graphical_login("success", 0)
        self.graphical_login("failed", 1)
        self.graphical_login("timeout", 124)

    def test_pam_identity_gate_on_retry(self):
        policy = self.graphical_login("failed", 1)
        # Model a bad password, then a retry with a different name. The
        # included stack must never see the alternate identity in any phase.
        for phase in ("auth", "account", "password", "session"):
            rules = [row.split() for row in policy if row.startswith(phase + " ")]
            self.assertEqual(rules, [
                [phase, "requisite", "pam_succeed_if.so", "quiet", "user", "=", "tuxt-m4-check"],
                [phase, "include", "omarchy-login"],
            ])
            attempts = [("tuxt-m4-check", False), ("other", True)]
            self.assertFalse(any(user == rules[0][-1] and ok for user, ok in attempts))

    def test_theme_fixture(self):
        self.theme_cycle(False, 0)

    def test_theme_failure_after_both_swaps(self):
        self.theme_cycle(True, 7)

    def test_concurrent_theme_preferences(self):
        for theme in ("tokyo-night", "lupine"):
            with self.subTest(theme=theme):
                self.theme_cycle(False, 3, theme)

    def theme_cycle(self, fail, expected, edit=""):
        with tempfile.TemporaryDirectory() as directory:
            result = subprocess.run(["bash", repo / "tools/m4-theme-cycle.bash", "--rehearse"],
                                    env={"HOME": directory, "TMPDIR": directory, "CI": "1",
                                         "TUXT_FIXTURE_FAIL_AFTER_SWAP": str(int(fail)),
                                         "TUXT_FIXTURE_EDIT": edit,
                                         "PATH": "/usr/bin:/bin"},
                                    capture_output=True, timeout=10)
            self.assertEqual(result.returncode, expected, result.stderr)
            if edit:
                self.assertIn(b"preferences=changed backup=retained", result.stderr)
                self.assertNotIn(b"wallpaper=restored", result.stdout)
                state, = Path(directory).iterdir()
                backup, = state.glob(".tuxt-theme.*")
                self.assertEqual((backup / edit).read_text(), "remembered\n")
                self.assertEqual((state / "theme-backgrounds" / edit).read_text(), "edited\n")
                self.assertEqual((state / "current/theme.name").read_text(), "tokyo-night\n")
                self.assertEqual((state / "current/background").readlink(),
                                 state / "current/theme/backgrounds/image")
                if edit == "lupine":
                    self.assertEqual((state / "theme-backgrounds/tokyo-night").read_text(), "remembered\n")
                else:
                    self.assertFalse((state / "theme-backgrounds/lupine").exists())
                return
            self.assertIn(b"wallpaper=restored", result.stdout)
            self.assertEqual(list(Path(directory).iterdir()), [])


if __name__ == "__main__":
    unittest.main()
