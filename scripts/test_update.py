import hashlib
import json
import tempfile
import unittest
import zipfile
from pathlib import Path
from apply_update import apply, validate


def sha(value):
    return hashlib.sha256(value).hexdigest()


class DeltaTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        (self.root / 'STAGE').write_text('02\n')
        (self.root / 'src').mkdir()
        (self.root / 'src/lib.rs').write_bytes(b'old')
        self.archive = self.root / 'kepler-backend-update-03.zip'

    def make(self, entries=None, base='02', target='03', before=None, after=None, duplicate=False, extra=False):
        entries = entries if entries is not None else {'src/lib.rs': b'new'}
        manifest = {'schema': 1, 'base_stage': base, 'target_stage': target, 'files': {}}
        for name, data in entries.items():
            manifest['files'][name] = {'before': sha(b'old') if name == 'src/lib.rs' else None, 'after': sha(data)}
        if before is not None:
            manifest['files']['src/lib.rs']['before'] = before
        if after is not None:
            manifest['files']['src/lib.rs']['after'] = after
        with zipfile.ZipFile(self.archive, 'w') as z:
            z.writestr('update-manifest.json', json.dumps(manifest))
            for name, data in entries.items():
                z.writestr(name, data)
            if duplicate:
                z.writestr('SRC/lib.rs', b'x')
            if extra:
                z.writestr('src/extra.rs', b'x')

    def reject(self):
        with self.assertRaises((ValueError, zipfile.BadZipFile)):
            validate(self.root, self.archive)
        self.assertEqual((self.root / 'src/lib.rs').read_bytes(), b'old')
        self.assertEqual((self.root / 'STAGE').read_text(), '02\n')

    def test_valid(self):
        self.make({'src/lib.rs': b'new', 'crates/x/src/lib.rs': b'x'})
        apply(self.root, self.archive)
        self.assertEqual((self.root / 'src/lib.rs').read_bytes(), b'new')
        self.assertEqual((self.root / 'STAGE').read_text(), '03\n')
        self.assertFalse(self.archive.exists())

    def test_wrong_stage(self):
        self.make(base='01'); self.reject()

    def test_skip_stage(self):
        self.make(target='04'); self.reject()

    def test_hash(self):
        self.make(after='wrong'); self.reject()

    def test_base_hash(self):
        self.make(before='wrong'); self.reject()

    def test_duplicate(self):
        self.make(duplicate=True); self.reject()

    def test_extra(self):
        self.make(extra=True); self.reject()

    def test_traversal(self):
        self.make({'src/../Cargo.toml': b'x'}); self.reject()

    def test_absolute(self):
        self.make({'/src/lib.rs': b'x'}); self.reject()

    def test_workflow(self):
        self.make({'.github/workflows/ci.yml': b'x'}); self.reject()

    def test_script(self):
        self.make({'scripts/apply_update.py': b'x'}); self.reject()

    def test_config(self):
        self.make({'wrangler.json': b'x'}); self.reject()

    def test_js(self):
        self.make({'src/legacy.js': b'x'}); self.reject()

    def test_secret(self):
        self.make({'src/.env': b'x'}); self.reject()

    def test_symlink_destination(self):
        (self.root / 'crates').symlink_to(self.root / 'src', target_is_directory=True)
        self.make({'crates/a.rs': b'x'}); self.reject()

    def test_symlink_member(self):
        self.make({'src/link.rs': b'foo'})
        with zipfile.ZipFile(self.archive, 'r') as z:
            manifest = z.read('update-manifest.json')
        with zipfile.ZipFile(self.archive, 'w') as z:
            z.writestr('update-manifest.json', manifest)
            entry = zipfile.ZipInfo('src/link.rs')
            entry.create_system = 3
            entry.external_attr = 0o120777 << 16
            z.writestr(entry, b'foo')
        self.reject()

    def test_big_file(self):
        self.make({'src/large.rs': b'x' * (8 * 1024 * 1024 + 1)}); self.reject()

    def test_no_manifest(self):
        with zipfile.ZipFile(self.archive, 'w') as z:
            z.writestr('src/lib.rs', b'x')
        self.reject()


if __name__ == '__main__':
    unittest.main()
