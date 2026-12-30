#!/usr/bin/env python3
"""Read-only integrity gate for the installed server, before provider credentials are used."""
from hashlib import sha256
import json
from pathlib import Path

def check(root):
    manifest = json.loads((root/'contracts/native-business-update-manifest.json').read_text())
    if manifest.get('target')!='server' or manifest.get('format')!='iumrah-master-12-v1':
        raise ValueError('Unexpected release')
    expected={name:[info['sha256']] for name,info in manifest['files'].items()}
    expected.update(manifest['anchors'])
    workflow='.github/workflows/deploy-iumrah-backend.yml'
    template='docs/release-master12/deploy-iumrah-backend.yml'
    if (root/workflow).read_bytes()!=(root/template).read_bytes():
        raise ValueError('Install the reviewed Master 12 workflow before deployment')
    for name, hashes in expected.items():
        path=root/name
        if (path.is_symlink() or root not in path.resolve().parents or not path.is_file()
                or sha256(path.read_bytes()).hexdigest() not in hashes):
            raise ValueError('Unexpected file or missing release input: '+name)
    print('PASS installed Master 12 source integrity and workflow',len(expected))

if __name__=='__main__':
    check(Path(__file__).resolve().parents[1])
