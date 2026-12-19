# SPDX-License-Identifier: MPL-2.0
"""Collect cached third-party notices for the locked Arch CLI preview."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
TARGET = "x86_64-unknown-linux-gnu"
BINARIES = {"tuxt": "tuxt-cli", "tuxtd": "tuxtd"}
PREFIXES = ("license", "licence", "notice", "copyright", "copying", "unlicense")


def cargo(command, *args):
    return subprocess.check_output(
        ["cargo", command, "--locked", "--offline", *args], cwd=ROOT, text=True, timeout=120
    )


def dependencies():
    # Metadata supplies source paths. Use each production root's actual
    # normal edges rather than workspace-wide feature unification.
    metadata = json.loads(cargo("metadata", "--format-version", "1", "--filter-platform", TARGET))
    packages = {}
    for package in metadata["packages"]:
        key = (package["name"], package["version"])
        if key in packages:
            raise ValueError(f"Ambiguous Cargo package {key}")
        packages[key] = package
    for binary, root in BINARIES.items():
        tree = cargo("tree", "-p", root, "--target", TARGET, "--edges", "normal",
                     "--prefix", "none", "--format", "{p}", "--charset", "ascii")
        keys = set()
        for line in tree.splitlines():
            if not line.strip():
                continue
            name, version, *_ = line.split()
            key = name, version.removeprefix("v")
            if packages[key]["id"] not in metadata["workspace_members"]:
                keys.add(key)
        if not keys:
            raise ValueError(f"No third-party dependencies for {binary}")
        yield binary, [packages[key] for key in sorted(keys)]


def notices(package):
    root = Path(package["manifest_path"]).parent
    declared = package["license_file"]
    paths = {p for p in root.rglob("*") if p.name.lower().startswith(PREFIXES) and p.is_file()}
    if declared:
        paths.add(root / declared)
    files = {}
    for path in sorted(paths):
        if not path.resolve().is_relative_to(root.resolve()):
            raise ValueError("Notice outside the package directory")
        files[path.relative_to(root).as_posix()] = path.read_bytes()

    issues = []
    if not package["license"] and not declared:
        issues.append("Missing license declaration")
    if not any("/" not in name and name.lower().startswith(("license", "licence", "copying"))
               for name in files) and not declared:
        issues.append("Missing upstream license file")
    if any(not data.strip() for data in files.values()):
        issues.append("Empty notice file")
    if "LICENSE-MIT" in files and files["LICENSE-MIT"] == files.get("LICENSE-APACHE"):
        issues.append("Identical LICENSE-MIT and LICENSE-APACHE files")
    return files, issues


def generate(output):
    output.mkdir(parents=True, exist_ok=True)
    inventory = {"target": TARGET, "binaries": {}}
    for binary, packages in dependencies():
        rows = inventory["binaries"][binary] = []
        bundle = bytearray(f"Tuxt third-party notices for {binary} ({TARGET})\n"
                           "Normal Cargo dependencies, including procedural macros.\n"
                           "Cached source notices can include optional components.\n".encode())
        for package in packages:
            files, issues = notices(package)
            identity = f"{package['name']} {package['version']}"
            row = {"package": identity, "license": package["license"], "source": package["source"],
                   "review": issues, "files": {}}
            rows.append(row)
            bundle.extend(f"\n=== {identity} ===\nLicense: {package['license'] or 'see file'}\n".encode())
            for issue in issues:
                bundle.extend(f"REVIEW REQUIRED: {issue}\n".encode())
            for name, data in files.items():
                row["files"][name] = hashlib.sha256(data).hexdigest()
                bundle.extend(f"\n--- {name} ---\n".encode())
                bundle.extend(data)
                bundle.extend(b"\n")
        (output / f"{binary}.txt").write_bytes(bundle)
    (output / "inventory.json").write_text(json.dumps(inventory, indent=2, sort_keys=True) + "\n")
    return inventory["binaries"]


def test():
    with tempfile.TemporaryDirectory() as temp:
        first, second = Path(temp) / "first", Path(temp) / "second"
        inventory = generate(first)
        generate(second)
        for name in ("tuxtd.txt", "tuxt.txt", "inventory.json"):
            assert (first / name).read_bytes() == (second / name).read_bytes()
        assert str(ROOT).encode() not in (first / "inventory.json").read_bytes()
        for binary, rows in inventory.items():
            bundle = (first / f"{binary}.txt").read_bytes()
            assert b"LICENSE-UNICODE" in bundle
            assert all(row["files"] or row["review"] for row in rows)
            assert all(f"=== {row['package']} ===".encode() in bundle for row in rows)
        assert (ROOT / "packaging/arch/SQLCipher.LICENSE").read_bytes() in (first / "tuxtd.txt").read_bytes()
        assert b"sqlcipher/LICENSE" not in (first / "tuxt.txt").read_bytes()
        assert not any(row["review"] for row in inventory["tuxt"])
        # Changes require an explicit review of the release checklist.
        assert {row["package"] for row in inventory["tuxtd"] if row["review"]} == {
            "bluesdp 0.1.1", "custom_debug 0.6.2", "custom_debug_derive 0.6.2", "macaddr 1.0.1"
        }
    print("Offline notice checks passed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument("--output", type=Path)
    action.add_argument("--test", action="store_true")
    parser.add_argument("--strict", action="store_true", help="fail on unresolved review items")
    args = parser.parse_args()
    if args.test:
        if args.strict:
            parser.error("--strict requires --output")
        test()
        return
    inventory = generate(args.output)
    pending = False
    for binary, rows in inventory.items():
        print(f"{binary}: {len(rows)} third-party dependencies")
        for row in rows:
            for issue in row["review"]:
                print(f"  Review {row['package']}: {issue}")
                pending = True
    if args.strict and pending:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
