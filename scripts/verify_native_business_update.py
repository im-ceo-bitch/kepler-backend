#!/usr/bin/env python3
import argparse,hashlib,json
from pathlib import Path
from zipfile import ZipFile
MANIFEST='contracts/native-business-update-manifest.json'
def sha(b):return hashlib.sha256(b).hexdigest()
def hash_file(p):return sha(p.read_bytes()) if p.is_file() else None
def verify(archive,root):
    with ZipFile(archive) as current:
        if json.loads(current.read(MANIFEST)).get('format')=='iumrah-master-12-v1':
            from verify_master12 import verify as verify12
            target, count=verify12(archive,root)
            if target!='server':raise ValueError('Target mismatch')
            print('PASS: Master 12 server, checked',count,'files')
            return
    root=root.resolve()
    protected={'wrangler.json','wrangler.toml','wrangler.jsonc','Cargo.lock','Cargo.toml','STAGE','scripts/apply_update.py','scripts/test_update.py','scripts/quality_gate.sh','scripts/release_foundation.py','scripts/check_preview.py'}
    with ZipFile(archive) as z:
        names=z.namelist()
        if len(names)!=len(set(names)) or z.testzip():raise ValueError('Invalid ZIP')
        for n in names:
            if n.startswith(('.github/','.git/')) or n in protected or '\\' in n or any(p in ('','.','..') for p in n.split('/')) or root not in (root/n).resolve().parents:
                raise ValueError('Protected or unexpected path: '+n)
        m=json.loads(z.read(MANIFEST))
        if m['format']!='kepler-native-business-v1' or set(names)!=set(m['files'])|{MANIFEST}:raise ValueError('Manifest mismatch')
        for n,row in m['files'].items():
            if sha(z.read(n))!=row['sha256']:raise ValueError('Payload hash mismatch: '+n)
            if hash_file(root/n) not in (row['before'],row['sha256'],*row.get('accepted_preimages',[])):raise ValueError('UNKNOWN source revision: '+n)
        for n,h in m['anchors'].items():
            if hash_file(root/n)!=h:raise ValueError('UNKNOWN relevant schema/contract: '+n)
    print('PASS: known preimages, complete payload, no workflow/config changes; nothing extracted')
if __name__=='__main__':
    p=argparse.ArgumentParser(description='Read-only preflight');p.add_argument('archive',type=Path);p.add_argument('--root',type=Path,required=True)
    a=p.parse_args()
    try:verify(a.archive,a.root)
    except (OSError,ValueError,KeyError) as e:p.exit(1,'STOP: '+str(e)+'\n')
