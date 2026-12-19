# SPDX-License-Identifier: MPL-2.0
"""Exercise split package payloads and setup policy without a live user manager."""
from pathlib import Path
import json
import os
import shutil
import subprocess
import tempfile

repo = Path(__file__).resolve().parent.parent
arch = repo / "packaging/arch"


def stage(root):
    # Use existing debug builds as stand-ins for the release payload.
    target = root / "target/release"
    target.mkdir(parents=True)
    subprocess.run(["python3", "-I", "-B", repo / "tests/attribution.py",
                    "--strict", "--output", root / "notices"], cwd=repo, check=True, timeout=90)
    for binary in ("tuxt", "tuxtd"):
        (target / binary).symlink_to(repo / "target/debug" / binary)
    for name in ("tuxt-daemon", "tuxt-cli"):
        subprocess.run(["bash", "-euc", 'source "$startdir/PKGBUILD"; "package_$1"', "_", name],
                       env=dict(HOME=str(root), PATH="/usr/bin:/bin", pkgdir=str(root / name),
                                srcdir=str(root), startdir=str(arch)), check=True)
        licenses = root / name / "usr/share/licenses" / name
        assert (licenses / "LICENSE").is_file()
        expected = (root / "notices" / ("tuxtd.txt" if name == "tuxt-daemon" else "tuxt.txt")).read_bytes()
        assert expected and (licenses / "THIRD-PARTY.txt").read_bytes() == expected
    assert not (root / "tuxt-cli/usr/bin/tuxtd").exists()
    assert not (root / "tuxt-daemon/usr/bin/tuxt").exists()
    unit = root / "tuxt-daemon/usr/lib/systemd/user/tuxtd.service"
    assert "ExecStart=/usr/bin/tuxtd" in unit.read_text()
    assert "WantedBy=default.target" in unit.read_text()
    # Verify the installed notice against the exact bundled native source.
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--offline", "--format-version", "1",
         "--filter-platform", "x86_64-unknown-linux-gnu"], cwd=repo, timeout=30))
    source, = (Path(package["manifest_path"]).parent for package in metadata["packages"]
               if package["name"] == "libsqlite3-sys")
    notice = root / "tuxt-daemon/usr/share/licenses/tuxt-daemon/SQLCipher.LICENSE"
    assert notice.read_bytes() == (source / "sqlcipher/LICENSE").read_bytes()


def policy(root):
    tools = root / "tools"
    tools.mkdir()
    for tool, action in (("systemctl", "exit 0"),
                         ("tuxt", 'if [[ $1 == setup ]]; then exit "$FAIL"; fi')):
        script = tools / tool
        script.write_text(f'#!/bin/bash\necho "{tool} $*" >> "$TRACE"\n{action}\n')
        script.chmod(0o700)
    for tool in ("timeout", "bash", "sleep"):
        (tools / tool).symlink_to(Path("/usr/bin") / tool)
    trace = root / "trace"
    for args, fail, last in [([], 0, "enable"), (["--no-autostart"], 0, "disable"),
                             ([], 1, None)]:
        trace.write_text("")
        result = subprocess.run([root / "tuxt-cli/usr/bin/tuxt-setup", *args],
                                env=dict(HOME=str(root), PATH=str(tools), TRACE=str(trace), FAIL=str(fail)),
                                capture_output=True, timeout=5)
        assert result.returncode == fail
        expected = ["systemctl --user start tuxtd.service", "tuxt status", "tuxt setup"]
        if last:
            expected.append(f"systemctl --user {last} tuxtd.service")
        assert trace.read_text().splitlines() == expected

    # A wedged status probe must never call setup or enable startup.
    trace.write_text("")
    (tools / "tuxt").write_text('#!/bin/bash\necho "$1" >> "$TRACE"\nexec sleep 90\n')
    result = subprocess.run([root / "tuxt-cli/usr/bin/tuxt-setup"],
                            env=dict(HOME=str(root), PATH=str(tools), TRACE=str(trace)),
                            capture_output=True, timeout=15)
    assert result.returncode == 1
    assert trace.read_text().splitlines() == ["systemctl --user start tuxtd.service", "status"]


def lifecycle(root):
    image = root / "image"
    marker = image / "home/test/.local/share/tuxt/history.db"
    marker.parent.mkdir(parents=True)
    data = os.urandom(64)
    marker.write_bytes(data)
    for _ in range(2):
        for name in ("tuxt-daemon", "tuxt-cli"):
            shutil.copytree(root / name, image, dirs_exist_ok=True)
        for binary in ("tuxt", "tuxtd"):
            assert os.access(image / "usr/bin" / binary, os.X_OK)
        assert marker.read_bytes() == data
    for name in ("tuxt-cli", "tuxt-daemon"):
        package = root / name
        for item in package.rglob("*"):
            if item.is_file():
                (image / item.relative_to(package)).unlink()
    assert marker.read_bytes() == data and not any((image / "usr/bin").iterdir())


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        stage(root)
        policy(root)
        lifecycle(root)
    print("Isolated package staging and setup policy passed")
