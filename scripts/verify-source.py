#!/usr/bin/env python3
"""Verify archive and backend source hashes, without extracting or executing them."""
import argparse, hashlib, json, pathlib, zipfile
p=argparse.ArgumentParser(); p.add_argument('archive_dir',type=pathlib.Path); a=p.parse_args()
root=pathlib.Path(__file__).resolve().parents[1]/'contracts'
archives=json.loads((root/'source-archives.json').read_text()); files=json.loads((root/'source-files.json').read_text())
for info in archives:
    path=a.archive_dir/info['filename']
    if hashlib.sha256(path.read_bytes()).hexdigest()!=info['sha256']: raise SystemExit('Archive mismatch: '+path.name)
    with zipfile.ZipFile(path) as z:
        for row in (f for f in files if f['role']==info['role']):
            data=z.read(info['backend_prefix']+row['path'].removeprefix('Backend/'))
            if len(data)!=row['bytes'] or hashlib.sha256(data).hexdigest()!=row['sha256']: raise SystemExit('File mismatch: '+row['path'])
print(f'Verified {len(archives)} archives and {len(files)} backend file records')
