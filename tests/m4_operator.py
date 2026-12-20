# SPDX-License-Identifier: MPL-2.0
"""Check M4 operator safeguards using synthetic files only."""
from contextlib import redirect_stdout
import importlib.util
import io
import sys
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

repo = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("login", repo / "tools/m4_login.py")
login = importlib.util.module_from_spec(spec)
spec.loader.exec_module(login)


class InstalledReceive(unittest.TestCase):
    def setUp(self):
        # Load only the definitions, never the live or rehearsal entry point.
        script = (repo / "tools/m4-installed-receive.bash").read_text()
        source = script.split("<<'PY'\n", 1)[1].rsplit("\nPY", 1)[0]
        namespace = {"__name__": "fixture"}
        with patch.object(sys, "argv", ["fixture", "--rehearse"]), patch.object(sys, "path", sys.path[:]):
            exec(source, namespace)
        self.receive = namespace["receive"]
        self.calls = []
        self.output = io.StringIO()
        self.status = dict(revision=7, locked=False, configured=True, paused=True,
                           pbap=False, ancs=False, map=False, mns=False, permission_required=False)
        self.responses = {"connect": {"connected": True}, "pause": {"connected": False},
                          "status": self.status, "outbox": dict(revision=7, truncated=False, rows=[])}

    def call(self, command, *args):
        self.calls.append(command)
        self.assertEqual(args, () if command == "status" else ("--revision", "7"))
        response = self.responses[command]
        if isinstance(response, Exception):
            raise response
        return response

    def exercise(self, monitor=lambda _: None):
        with redirect_stdout(self.output):
            self.receive(self.call, monitor, 7)

    def test_status_timeout_after_connect(self):
        self.responses["status"] = subprocess.TimeoutExpired("status", 18)
        with self.assertRaises(subprocess.TimeoutExpired):
            self.exercise()
        self.assertEqual(self.calls, ["connect", "pause", "status"])
        self.assertEqual(self.output.getvalue(), "closeout=unconfirmed\n")

    def test_connect_timeout_still_pauses_once(self):
        self.responses["connect"] = TimeoutError()
        with self.assertRaises(TimeoutError):
            self.exercise(lambda _: self.fail("monitor started"))
        self.assertEqual(self.calls, ["connect", "pause", "status", "outbox"])

    def test_monitor_failure_preserves_denial(self):
        self.status.update(permission_required=True, denial_stage="listing")
        def interrupted(_):
            raise TimeoutError
        with self.assertRaises(TimeoutError):
            self.exercise(interrupted)
        self.assertEqual(self.calls, ["connect", "pause", "status", "outbox"])
        self.assertEqual(self.output.getvalue(), "denial=listing\ncloseout=paused_empty\n")

    def test_rejected_pause_has_no_unscoped_fallback(self):
        self.responses["pause"] = subprocess.CalledProcessError(1, "pause")
        with self.assertRaises(subprocess.CalledProcessError):
            self.exercise()
        self.assertEqual(self.calls, ["connect", "pause"])
        self.assertEqual(self.output.getvalue(), "closeout=unconfirmed\n")

    def test_invalid_closeout_never_reports_success(self):
        for change in (dict(revision=8), dict(paused=False), dict(map=None), dict(permission_required=None)):
            with self.subTest(change=change):
                self.responses["status"] = dict(self.status, **change)
                with self.assertRaises(RuntimeError):
                    self.exercise()
                self.assertNotIn("paused_empty", self.output.getvalue())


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
