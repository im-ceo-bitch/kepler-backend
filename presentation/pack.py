"""Refresh only the isolated presentation engine after a local Rust/WASM rebuild."""
from pathlib import Path
import hashlib,json,shutil,subprocess,sys
Here=Path(__file__).resolve().parent
def pack():
    subprocess.run([sys.executable,str(Here/'make_schema.py'),'--check'],check=True)
    engine=Here/'engine'
    engine.mkdir(exist_ok=True)
    for name in ('index.js','index_bg.wasm'):
        shutil.copyfile(Here.parent/'build'/name,engine/name)
    files=sorted(Here.glob("*.mjs"))+[Here/'wrangler.json',engine/'index.js',engine/'index_bg.wasm']
    data={str(file.relative_to(Here)): hashlib.sha256(file.read_bytes()).hexdigest() for file in files}
    (Here/'release.json').write_text(json.dumps(data,indent=2)+"\n")
if __name__=="__main__":
    pack()
