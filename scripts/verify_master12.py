#!/usr/bin/env python3
"""Check a Master 12 update or its installed files. Never extract or change files.

Use --sha256 with the ZIP checksum obtained independently from the publisher.
Without it, a matching manifest establishes consistency, not provenance.
"""
import argparse
import hashlib
import json
from pathlib import Path
import re
import stat
import unicodedata
import zipfile
import zlib


MANIFESTS = {
    "server": "contracts/native-business-update-manifest.json",
    "mobile": "Docs/Stability/master-12-manifest.json",
}


def digest(stream):
    result = hashlib.sha256()
    for chunk in iter(lambda: stream.read(1024 * 1024), b""):
        result.update(chunk)
    return result.hexdigest()


def checksum(value):
    if not isinstance(value, str) or not re.fullmatch(r"[a-fA-F0-9]{64}", value):
        raise ValueError("Invalid SHA-256")
    return value.lower()


def checksums(values):
    if not isinstance(values, list):
        raise ValueError("Expected an array of SHA-256 values")
    return {checksum(value) for value in values}


def object_without_duplicates(pairs):
    result = {}
    for name, value in pairs:
        if name in result:
            raise ValueError(f"Duplicate manifest key {name!r}")
        result[name] = value
    return result


def portable(part):
    return unicodedata.normalize("NFD", part.casefold())


def check_paths(names):
    # Case and Unicode aliases may refer to the same file on Apple devices.
    tree = {}
    for name in names:
        parts = name.split("/")
        if (any(c in name for c in "\\:") or any(ord(c) < 32 for c in name)
                or any(part in ("", ".", "..") or part.endswith((" ", "."))
                       or portable(part) == ".git" for part in parts)):
            raise ValueError(f"Unsafe path {name!r}")
        directory = tree
        for index, part in enumerate(parts):
            key = portable(part)
            leaf = index == len(parts) - 1
            if key not in directory:
                directory[key] = (part, None if leaf else {})
            elif leaf or directory[key][0] != part or directory[key][1] is None:
                raise ValueError(f"Duplicate or conflicting path {name!r}")
            directory = directory[key][1]


def local_digest(root, name, index):
    # A missing exact path on Linux can still overwrite a local edit on APFS.
    # Inspect only directories leading to the requested file, once per checkout.
    path = root
    for part in name.split("/"):
        if path not in index:
            directory = {}
            for entry in path.iterdir():
                directory.setdefault(portable(entry.name), []).append(entry.name)
            index[path] = directory
        matches = index[path].get(portable(part), [])
        if not matches:
            return None
        if len(matches) != 1 or unicodedata.normalize("NFD", matches[0]) != unicodedata.normalize("NFD", part):
            raise ValueError(f"Ambiguous checkout path {name!r}")
        path = path / matches[0]
        mode = path.lstat().st_mode
        if stat.S_ISLNK(mode):
            raise ValueError(f"Symbolic link at {path}")
    if not stat.S_ISREG(mode):
        raise ValueError(f"Expected a regular file at {path}")
    with path.open("rb") as stream:
        return digest(stream)


def read_manifest(bundle):
    items = bundle.infolist()
    check_paths(info.orig_filename for info in items)
    for info in items:
        # Other unzip tools can honor alternate names or Unix links encoded
        # outside the central file name and mode checked by Python.
        extra = info.extra
        while extra:
            tag = int.from_bytes(extra[:2], "little")
            length = int.from_bytes(extra[2:4], "little")
            if len(extra) < 4 + length or tag in (0x7075, 0x000D, 0x756E):
                raise ValueError(f"Ambiguous ZIP metadata {info.orig_filename!r}")
            extra = extra[4 + length:]
        kind = stat.S_IFMT(info.external_attr >> 16)
        if (info.orig_filename != info.filename or kind not in (0, stat.S_IFREG)
                or info.external_attr & 0x410 or info.flag_bits & 1
                or info.compress_type not in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED)):
            raise ValueError(f"Unsupported ZIP entry {info.orig_filename!r}")
    names = set(bundle.namelist())
    matches = names.intersection(MANIFESTS.values())
    if len(matches) != 1:
        raise ValueError("Expected a single Master 12 manifest")
    path = matches.pop()
    if bundle.getinfo(path).file_size > 16 * 1024 * 1024:
        raise ValueError("Oversized manifest")
    data = bundle.read(path)
    manifest = json.loads(data.decode("utf-8"), object_pairs_hook=object_without_duplicates)
    if (not isinstance(manifest, dict) or manifest.get("format") != "iumrah-master-12-v1"
            or not isinstance(manifest.get("target"), str)
            or MANIFESTS.get(manifest["target"]) != path):
        raise ValueError("Unexpected manifest format or target")
    files, anchors = manifest["files"], manifest["anchors"]
    if (not isinstance(files, dict) or not files or not isinstance(anchors, dict)
            or path in files or names != set(files) | {path}):
        raise ValueError("Unregistered or missing ZIP files")
    check_paths([*names, *anchors])
    return manifest, path, hashlib.sha256(data).hexdigest()


def verify(archive, root, installed=False, sha256=None):
    archive, root = Path(archive), Path(root)
    if root.is_symlink() or not root.is_dir():
        raise ValueError("Expected an existing checkout directory")
    root = root.resolve(strict=True)
    if archive.is_symlink() or not archive.is_file():
        raise ValueError("Expected a regular ZIP file")
    with archive.open("rb") as source:
        if sha256 is not None and digest(source) != checksum(sha256):
            raise ValueError("ZIP SHA-256 mismatch")
        source.seek(0)
        with zipfile.ZipFile(source) as bundle:
            manifest, path, current = read_manifest(bundle)
            index = {}
            previous = checksums(manifest["previous_manifests"])
            known = {current} if installed else {None, current, *previous}
            if local_digest(root, path, index) not in known:
                raise ValueError(f"Unexpected local manifest {path}")
            for name, values in manifest["anchors"].items():
                if local_digest(root, name, index) not in checksums(values):
                    raise ValueError(f"Unknown or missing base file {name!r}")
            for name, row in manifest["files"].items():
                if not isinstance(row, dict):
                    raise ValueError(f"Invalid file record {name!r}")
                after = checksum(row["sha256"])
                before = None if row["before"] is None else checksum(row["before"])
                history = checksums(row.get("accepted_preimages", []))
                with bundle.open(name) as payload:
                    if digest(payload) != after:
                        raise ValueError(f"ZIP payload mismatch {name!r}")
                allowed = {after} if installed else {before, after, *history}
                if local_digest(root, name, index) not in allowed:
                    raise ValueError(f"Unknown or missing local file {name!r}")
            return manifest["target"], len(manifest["files"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("--root", type=Path, required=True, help="Existing repository root")
    parser.add_argument("--installed", action="store_true", help="Require all final hashes on disk")
    parser.add_argument("--sha256", help="Expected SHA-256 of the complete ZIP")
    args = parser.parse_args()
    try:
        target, count = verify(args.archive, args.root, args.installed, args.sha256)
    except (OSError, ValueError, TypeError, KeyError, RuntimeError, EOFError,
            zipfile.BadZipFile, zlib.error) as error:
        parser.exit(1, f"STOP: {error}\n")
    phase = "installed" if args.installed else "preflight"
    trust = "ZIP SHA-256 matched" if args.sha256 else "external ZIP SHA-256 not supplied"
    print(f"PASS: {target} {phase}, {count} files, {trust}. No files changed.")


if __name__ == "__main__":
    main()
