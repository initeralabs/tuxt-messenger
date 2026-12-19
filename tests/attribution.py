# SPDX-License-Identifier: MPL-2.0
"""Collect cached third-party notices for the locked Arch CLI preview."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]
TARGET = "x86_64-unknown-linux-gnu"
BINARIES = {"tuxt": "tuxt-cli", "tuxtd": "tuxtd"}
PREFIXES = ("license", "licence", "notice", "copyright", "copying", "unlicense")


# Reviewed crates.io archive and Cargo.toml.orig SHA-256 pairs. Only these
# precise manifests expressly offering the Apache option are covered here.
APACHE_CHOICES = {
    ("custom_debug", "0.6.2"): (
        "2da7d1ad9567b3e11e877f1d7a0fa0360f04162f94965fc4448fbed41a65298e",
        "35970a92e4f043f8f6c17f8c6cdfe119f78ed7c82852b0e3a25b0d62b7e04800",
    ),
    ("custom_debug_derive", "0.6.2"): (
        "a707ceda8652f6c7624f2be725652e9524c815bf3b9d55a0b2320be2303f9c11",
        "e0b265a4fb79a6c8fca2f42ff5910e7358a5c6ea29d702c56d90929e46343094",
    ),
    ("macaddr", "1.0.1"): (
        "baee0bbc17ce759db233beb01648088061bf678383130602a298e6998eedb2d8",
        "47a48cfb2e93855b0d638b12b0da3fbf7bd13e17b3ccdf72d8475e0c607ae3d9",
    ),
}
SPDX_SHA256 = "074e6e32c86a4c0ef8b3ed25b721ca23aca83df277cd88106ef7177c354615ff"
MACADDR_SHA256 = "53297eaaac87f6c139b2a6b8e94be8bcb594b7debcb13d12a22c2d1ad79718a5"


BLUESDP = ("bluesdp", "0.1.1")
BLUESDP_ARCHIVE = "65c60412d3f6d5d65cf171e722d5756e1ce02770522dbc1625cdeefe41c14d9b"
BLUESDP_MANIFEST = "c47f2c434a094dfb396d625ca5941442b81d3e4f32d5ac42e3037ff895240bac"
BLUESDP_SRC = "58b19fb84acce1c474de3a2b067703f62dddb6e79c2318217e60d6a1982e90d5"
BLUESDP_TERMS = "f878d932ef7dda5e2e66a7012388559e69e78088504ff99a88d7ca81426610ae"
BLUESDP_REVIEW = "Missing upstream copyright notice (MIT terms supplied by Tuxt)"


def supplement_bluesdp(package, files):
    root = Path(package["manifest_path"]).parent
    # Cargo recorded a dirty checkout. Pin the reviewed source separately.
    digest = hashlib.sha256()
    for path in sorted((root / "src").rglob("*")):
        if path.is_file():
            digest.update(path.relative_to(root).as_posix().encode() + b"\0")
            digest.update(hashlib.sha256(path.read_bytes()).digest())
    terms = (ROOT / "packaging/arch/attribution/bluesdp-MIT.txt").read_bytes()
    if (files or package["license"] != "MIT"
            or package["source"] != "registry+https://github.com/rust-lang/crates.io-index"
            or package["checksum"] != BLUESDP_ARCHIVE
            or hashlib.sha256((root / "Cargo.toml.orig").read_bytes()).hexdigest() != BLUESDP_MANIFEST
            or digest.hexdigest() != BLUESDP_SRC
            or hashlib.sha256(terms).hexdigest() != BLUESDP_TERMS):
        raise ValueError("Review changed bluesdp evidence")
    files["bluesdp-MIT.txt"] = terms


def cargo(command, *args):
    return subprocess.check_output(
        ["cargo", command, "--locked", "--offline", *args], cwd=ROOT, text=True, timeout=120
    )


def dependencies():
    # Metadata supplies source paths. Use each production root's actual
    # normal edges rather than workspace-wide feature unification.
    metadata = json.loads(cargo("metadata", "--format-version", "1", "--filter-platform", TARGET))
    locked = tomllib.loads((ROOT / "Cargo.lock").read_text())["package"]
    checksums = {(p["name"], p["version"], p.get("source")): p.get("checksum") for p in locked}
    packages = {}
    for package in metadata["packages"]:
        key = (package["name"], package["version"])
        if key in packages:
            raise ValueError(f"Ambiguous Cargo package {key}")
        package["checksum"] = checksums[(*key, package["source"])]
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


def reviewed_choice(package, files):
    key = package["name"], package["version"]
    if key not in APACHE_CHOICES:
        return None
    root = Path(package["manifest_path"]).parent
    original = (root / "Cargo.toml.orig").read_bytes()
    if (package["source"] != "registry+https://github.com/rust-lang/crates.io-index"
            or (package["checksum"], hashlib.sha256(original).hexdigest()) != APACHE_CHOICES[key]
            or package["license"] != "Apache-2.0 OR MIT"
            or tomllib.loads(original.decode())["package"]["license"] != package["license"]):
        raise ValueError(f"Review changed license evidence for {key}")
    if package["name"] == "macaddr":
        # Retain both upstream names and all copyright text, even though
        # the contents match. We use the explicitly named Apache copy.
        for name in ("LICENSE-APACHE", "LICENSE-MIT"):
            if hashlib.sha256(files.get(name, b"")).hexdigest() != MACADDR_SHA256:
                raise ValueError("Review changed macaddr notice")
        return "Apache-2.0 via upstream LICENSE-APACHE (LICENSE-MIT contains the same text)"
    if files:
        raise ValueError(f"Review new upstream notices for {key}")
    spdx = (ROOT / "packaging/arch/attribution/Apache-2.0.txt").read_bytes()
    if hashlib.sha256(spdx).hexdigest() != SPDX_SHA256:
        raise ValueError("Review changed SPDX license text")
    files["Apache-2.0.txt"] = spdx
    return "Apache-2.0 via SPDX text supplied by Tuxt (Arch licenses 20240728-1, no upstream license file)"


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

    choice = reviewed_choice(package, files)
    issues = []
    if not package["license"] and not declared:
        issues.append("Missing license declaration")
    if (package["name"], package["version"]) == BLUESDP:
        supplement_bluesdp(package, files)
        issues.append(BLUESDP_REVIEW)
    elif not any("/" not in name and name.lower().startswith(("license", "licence", "copying"))
               for name in files) and not declared and not choice:
        issues.append("Missing upstream license file")
    if any(not data.strip() for data in files.values()):
        issues.append("Empty notice file")
    if "LICENSE-MIT" in files and files["LICENSE-MIT"] == files.get("LICENSE-APACHE") and not choice:
        issues.append("Identical LICENSE-MIT and LICENSE-APACHE files")
    return files, issues, choice


def generate(output):
    output.mkdir(parents=True, exist_ok=True)
    inventory = {"target": TARGET, "binaries": {}}
    for binary, packages in dependencies():
        rows = inventory["binaries"][binary] = []
        bundle = bytearray(f"Tuxt third-party notices for {binary} ({TARGET})\n"
                           "Normal Cargo dependencies, including procedural macros.\n"
                           "Cached source notices can include optional components.\n".encode())
        for package in packages:
            files, issues, choice = notices(package)
            identity = f"{package['name']} {package['version']}"
            row = {"package": identity, "license": package["license"], "source": package["source"],
                   "review": issues, "files": {}, "choice": choice, "checksum": package["checksum"]}
            rows.append(row)
            bundle.extend(f"\n=== {identity} ===\nLicense: {package['license'] or 'see file'}\n".encode())
            if choice:
                bundle.extend(f"Selected license: {choice}\n".encode())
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
            "bluesdp 0.1.1"
        }
        sdp = next(row for row in inventory["tuxtd"] if row["package"] == "bluesdp 0.1.1")
        assert sdp["review"] == [BLUESDP_REVIEW]
        assert sdp["files"] == {"bluesdp-MIT.txt": BLUESDP_TERMS}
        terms = (ROOT / "packaging/arch/attribution/bluesdp-MIT.txt").read_bytes()
        assert terms in (first / "tuxtd.txt").read_bytes()
        assert terms not in (first / "tuxt.txt").read_bytes()
        selected = {row["package"]: row for row in inventory["tuxtd"] if row["choice"]}
        assert set(selected) == {" ".join(key) for key in APACHE_CHOICES}
        for name, row in selected.items():
            assert row["choice"].encode() in (first / "tuxtd.txt").read_bytes()
            if name == "macaddr 1.0.1":
                assert row["files"]["LICENSE-APACHE"] == row["files"]["LICENSE-MIT"] == MACADDR_SHA256
            else:
                assert row["files"] == {"Apache-2.0.txt": SPDX_SHA256}
        # Reject changed archive evidence or a mismatched upstream copy.
        for binary, packages in dependencies():
            if binary != "tuxtd":
                continue
            for package in packages:
                key = package["name"], package["version"]
                if key == BLUESDP:
                    for change, files in (({"license": "other"}, {}), ({}, {"NOTICE": b"new"})):
                        try:
                            supplement_bluesdp(dict(package, **change), files)
                        except ValueError:
                            pass
                        else:
                            raise AssertionError("Unreviewed bluesdp evidence accepted")
                elif key not in APACHE_CHOICES:
                    continue
                try:
                    notices(dict(package, checksum=""))
                except ValueError:
                    pass
                else:
                    raise AssertionError("Unreviewed archive accepted")
                if package["name"] == "macaddr":
                    try:
                        reviewed_choice(package, {"LICENSE-APACHE": b"changed"})
                    except ValueError:
                        pass
                    else:
                        raise AssertionError("Changed upstream text accepted")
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
