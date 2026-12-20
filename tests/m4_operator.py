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

    def test_theme_fixture(self):
        with tempfile.TemporaryDirectory() as directory:
            result = subprocess.run(["bash", repo / "tools/m4-theme-cycle.bash", "--rehearse"],
                                    env={"HOME": directory, "TMPDIR": directory, "CI": "1",
                                         "PATH": "/usr/bin:/bin"},
                                    capture_output=True, check=True, timeout=10)
            self.assertIn(b"wallpaper=restored", result.stdout)
            self.assertEqual(list(Path(directory).iterdir()), [])


if __name__ == "__main__":
    unittest.main()
