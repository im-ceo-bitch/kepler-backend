"""Local preflight and post-install tests for server and Business manifests."""
import hashlib
from importlib.util import module_from_spec, spec_from_file_location
import json
from pathlib import Path
import stat
import subprocess
import sys
import tempfile
import unittest
import warnings
from zipfile import ZipFile, ZipInfo, ZIP_DEFLATED, BadZipFile


HERE = Path(__file__).resolve().parent
SERVER = HERE / "verify_master12.py"

spec = spec_from_file_location("master12", SERVER)
update = module_from_spec(spec)
spec.loader.exec_module(update)


def sha(payload):
    return hashlib.sha256(payload).hexdigest()


def write(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)


class UpdateVerification(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.base = Path(temp.name)
        self.root = self.base / "checkout"
        self.archive = self.base / "update.zip"
        self.files = {"src/a.txt": b"final", "new/b.txt": b"added"}
        self.anchor = "config/fixed"
        self.manifest = {
            "format": "iumrah-master-12-v1",
            "target": "server",
            "files": {
                "src/a.txt": {"before": sha(b"base"), "sha256": sha(b"final"),
                              "accepted_preimages": [sha(b"earlier")]},
                "new/b.txt": {"before": None, "sha256": sha(b"added")},
            },
            "anchors": {self.anchor: [sha(b"fixed"), sha(b"alternate")]},
            "previous_manifests": [sha(b"previous")],
        }
        write(self.root / self.anchor, b"fixed")
        write(self.root / "src/a.txt", b"base")
        self.pack()

    def pack(self, target="server", raw=None, extras=(), skipped=()):
        self.contract = update.MANIFESTS[target]
        self.data = raw if raw is not None else json.dumps(self.manifest).encode()
        with ZipFile(self.archive, "w", compression=ZIP_DEFLATED) as bundle:
            bundle.writestr(self.contract, self.data)
            for name, payload in self.files.items():
                if name not in skipped:
                    bundle.writestr(name, payload)
            for info, data in extras:
                bundle.writestr(info, data)

    def check(self, **kwargs):
        return update.verify(self.archive, self.root, **kwargs)

    def reject(self, **kwargs):
        with self.assertRaises((ValueError, BadZipFile, OSError, KeyError)):
            self.check(**kwargs)

    def cli(self, script, *args, valid=True):
        response = subprocess.run(
            [sys.executable, "-B", str(script), str(self.archive), "--root", str(self.root), *args],
            capture_output=True, text=True, timeout=10,
        )
        self.assertEqual(response.returncode, 0 if valid else 1, response)
        self.assertIn("PASS:" if valid else "STOP:", response.stdout + response.stderr)
        self.assertNotIn("Traceback", response.stderr)

    def test_both_scripts_check_each_phase_and_never_extract(self):
        for script, target in [(SERVER, "server"), (SERVER, "mobile")]:
            with self.subTest(target=target):
                self.manifest["target"] = target
                self.pack(target)
                expected = sha(self.archive.read_bytes()).upper()
                self.cli(script, "--sha256", expected)
                self.cli(script, "--sha256", sha(b"wrong"), valid=False)
                self.cli(script, "--installed", valid=False)
                self.assertFalse((self.root / self.contract).exists())
                self.assertFalse((self.root / "new").exists())
                self.assertEqual((self.root / "src/a.txt").read_bytes(), b"base")
                write(self.root / self.contract, self.data)
                self.reject(installed=True)
                for name, data in self.files.items():
                    write(self.root / name, data)
                self.cli(script, "--installed", "--sha256", expected)
                self.assertEqual(self.check(), (target, 2))
                (self.root / self.contract).unlink()
                (self.root / "new/b.txt").unlink()
                (self.root / "new").rmdir()
                write(self.root / "src/a.txt", b"base")

    def test_preimages_and_protected_inputs(self):
        write(self.root / "src/a.txt", b"earlier")
        write(self.root / self.anchor, b"alternate")
        write(self.root / self.contract, b"previous")
        self.check()
        self.reject(installed=True)
        for name in [self.anchor, "src/a.txt", self.contract, "new/b.txt"]:
            with self.subTest(file=name):
                path = self.root / name
                previous = path.read_bytes() if path.exists() else None
                write(path, b"manual edit")
                self.reject()
                path.unlink()
                if name in (self.anchor, "src/a.txt"):
                    self.reject()
                if previous is not None:
                    write(path, previous)
        self.check()

    def test_installed_requires_current_manifest_and_every_final_hash(self):
        for name, data in self.files.items():
            write(self.root / name, data)
        self.reject(installed=True)
        write(self.root / self.contract, b"previous")
        self.reject(installed=True)
        write(self.root / self.contract, self.data)
        self.check(installed=True)
        write(self.root / "src/a.txt", b"earlier")
        self.reject(installed=True)
        self.check()
        write(self.root / "src/a.txt", b"final")
        (self.root / self.anchor).unlink()
        self.reject(installed=True)

    def test_rejects_unregistered_missing_or_modified_payload(self):
        with warnings.catch_warnings():
            warnings.simplefilter("ignore", UserWarning)
            for name in ["src/a.txt", "src/A.txt", "extra.bin", "src", "src/a.txt/child"]:
                self.pack(extras=[(name, b"final")])
                self.reject()
        self.pack(skipped=["new/b.txt"])
        self.reject()
        self.files["new/b.txt"] = b"modified"
        self.pack()
        self.reject()
        self.archive.write_bytes(self.archive.read_bytes()[:-10])
        self.cli(SERVER, valid=False)

    def test_even_registered_unsafe_paths_and_aliases_fail(self):
        for name in ["../escape", "new/../../else", "/root", "C:/a", r"new\bad",
                     "new//bad", "new/./bad", ".git/config", "src/a.txt/child",
                     "new/B.txt", "new/b.txt.", "new/b.txt ", "new"]:
            with self.subTest(name=name):
                self.files[name] = b"test"
                self.manifest["files"][name] = {"before": None, "sha256": sha(b"test")}
                self.pack()
                self.reject()
                del self.files[name]
                del self.manifest["files"][name]
        self.assertFalse((self.base / "escape").exists())
        self.manifest["anchors"] = {"../external": [sha(b"x")]}
        write(self.base / "external", b"x")
        self.pack()
        self.reject()

    def test_duplicate_json_wrong_target_and_unsafe_history_fail(self):
        self.pack(raw=self.data.replace(b'"files":', b'"files": {}, "files":'))
        self.reject()
        self.pack(target="mobile")
        self.reject()
        self.manifest["files"]["src/a.txt"]["accepted_preimages"] = [None]
        self.pack()
        self.reject()
        self.pack(raw=b"{}")
        self.cli(SERVER, valid=False)

    def test_local_root_file_ancestor_anchor_and_manifest_links_fail(self):
        for name in ["src/a.txt", "new", self.anchor, self.contract]:
            with self.subTest(name=name):
                path = self.root / name
                dest = self.base / "external"
                old = path.read_bytes() if path.exists() else None
                if old is not None:
                    path.unlink()
                path.parent.mkdir(parents=True, exist_ok=True)
                if name == "new":
                    dest.mkdir()
                else:
                    write(dest, old if old is not None else b"previous")
                path.symlink_to(dest)
                self.reject()
                path.unlink()
                dest.rmdir() if dest.is_dir() else dest.unlink()
                if old is not None:
                    write(path, old)
        (self.base / "link").symlink_to(self.root)
        self.root = self.base / "link"
        self.reject()

    def test_local_alias_of_a_new_file_is_a_conflict(self):
        write(self.root / "New/B.txt", b"manual edit")
        self.reject()

    def test_archive_aliases_and_unicode_alternate_path_metadata_fail(self):
        for name in ["résumé", "re\u0301sume\u0301"]:
            self.files[name] = b"x"
            self.manifest["files"][name] = {"before": None, "sha256": sha(b"x")}
        self.pack()
        self.reject()
        for name in ["résumé", "re\u0301sume\u0301"]:
            del self.files[name]
            del self.manifest["files"][name]
        member = ZipInfo("new/b.txt")
        member.extra = bytes.fromhex("7570010001")
        self.pack(skipped=["new/b.txt"], extras=[(member, b"added")])
        self.reject()

    def test_zip_special_files_are_rejected_even_with_matching_hash(self):
        for kind in [stat.S_IFLNK, stat.S_IFDIR, stat.S_IFIFO, stat.S_IFCHR]:
            member = ZipInfo("new/b.txt")
            member.create_system = 3
            member.external_attr = (kind | 0o755) << 16
            self.pack(skipped=["new/b.txt"], extras=[(member, b"added")])
            self.reject()


if __name__ == "__main__":
    unittest.main()
