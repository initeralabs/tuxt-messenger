# SPDX-License-Identifier: MPL-2.0
"""Exercise the test launcher without Cargo, GTK or a daemon."""
from pathlib import Path
import runpy
import tempfile
import unittest
from unittest.mock import Mock, patch


launcher = runpy.run_path(str(Path(__file__).resolve().parents[1] / "tools/gui-reload.py"))


class Reload(unittest.TestCase):
    def test_styles_do_not_restart_demo(self):
        sources = launcher["sources"]
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            src = root / "apps/gui/src"
            src.mkdir(parents=True)
            (src / "classic.css").touch()
            self.assertEqual(sources(root), {})
            (src / "main.rs").touch()
            (root / "Cargo.lock").touch()
            self.assertEqual(len(sources(root)), 2)

    def test_failed_build_preserves_demo_until_success(self):
        first, second = Mock(), Mock(returncode=0)
        first.poll.return_value = None
        second.poll.return_value = 0
        build = Mock(side_effect=[0, 1, 0])
        launch = Mock(side_effect=[first, second])

        def snapshot(_root):
            first.terminate.assert_not_called()
            return object()

        run = launcher["run"]
        with patch.dict(run.__globals__, sources=snapshot, build=build, launch=launch, time=Mock()):
            self.assertEqual(run(False), 0)
        first.terminate.assert_called_once()
        self.assertEqual(launch.call_count, 2)

    def test_live_runs_once(self):
        gui = Mock()
        gui.poll.return_value = gui.wait.return_value = 0
        with patch("subprocess.run", return_value=Mock(returncode=0)) as build, \
                patch("subprocess.Popen", return_value=gui) as launch:
            self.assertEqual(launcher["run"](True), 0)
        live_build, gui_build = build.call_args_list
        self.assertEqual(live_build.args[0], [
            "cargo", "build", "--locked", "-p", "tuxtd", "-p", "tuxt-cli",
            "--target-dir", "target", "--profile", "gui-test",
        ])
        self.assertIn("gui-test", gui_build.args[0])
        self.assertEqual(gui_build.args[0][-3:], ["--", "--cfg", "tuxt_test_reload"])
        launch.assert_called_once()
        self.assertEqual(launch.call_args.args[0], [launcher["GUI"]])
        self.assertEqual(launch.call_args.kwargs["env"]["TUXT_TEST_RELOAD"], "1")
        gui.wait.assert_called_once()


if __name__ == "__main__":
    unittest.main()
