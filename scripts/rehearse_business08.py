"""Offline, read-only to the caller. Git patches exist ONLY in a disposable mirror."""
import argparse,csv,hashlib,json,os,shutil,subprocess,tempfile,zipfile
from pathlib import Path

CONTRACT=Path(__file__).resolve().parents[1]/'contracts/business03'
WORKFLOWS={'.github/workflows/'+v+'.yml' for v in ('airline-price-monitors','deploy-iumrah-backend')}
def digest(path):
    with path.open('rb') as f:return hashlib.file_digest(f,'sha256').hexdigest()
def require(condition,msg):
    if not condition:raise ValueError(msg)
def scan(root):
    seen={}
    for f in root.rglob('*'):
        relative=f.relative_to(root)
        if '.git' in relative.parts:continue
        require(not f.is_symlink(),'symbolic link present')
        if f.is_file():seen[relative.as_posix()]=digest(f)
    return seen
def plan(before,expected):
    require({p for p in expected if not p.startswith('Backend/')}==WORKFLOWS,'invalid workflow scope')
    require({p for p in before if p.startswith('Backend/')}=={p for p in expected if p.startswith('Backend/')},'Backend inventory drift')
    for p,d in expected.items():
        require('..' not in Path(p).parts and before.get(p)==d,'hash drift: '+p)
    return sorted(expected)
def residual(root,inventory):
    archives={}
    references=[]
    for p in inventory:
        if p.endswith('.zip'):
            with zipfile.ZipFile(root/p) as archive:
                count=sum('Backend' in Path(m.filename).parts and not m.is_dir() for m in archive.infolist())
                if count:archives[p]=count
        if p.endswith(('.yml','.yaml','.py','.swift','.sh','.js','.ts','.mjs','.rb')) and b'Backend/' in (root/p).read_bytes():
            references.append(p)
    return dict(embedded_backend=archives,dependencies=sorted(references))
def run(root):
    root=root.resolve(strict=True)
    expected=json.loads((CONTRACT/'scope08.json').read_text())
    before=scan(root)
    targets=plan(before,expected)
    keep={p:h for p,h in before.items() if p not in expected}
    with tempfile.TemporaryDirectory() as parent:
        temp=Path(parent)
        require(not temp.is_relative_to(root),'temp inside source')
        work=temp/'mirror'
        work.mkdir()
        for p in before:
            (work/p).parent.mkdir(exist_ok=True,parents=True)
            shutil.copyfile(root/p,work/p)
        require(scan(work)==before,'snapshot changed')
        env={'PATH':os.environ['PATH'],'HOME':parent,'GIT_CONFIG_NOSYSTEM':'1','GIT_CONFIG_GLOBAL':os.devnull,'LC_ALL':'C'}
        def git(*args):
            return subprocess.run(['git','-c','core.autocrlf=false','-c','core.hooksPath=/dev/null',*args],env=env,cwd=work,stdout=subprocess.PIPE,stderr=subprocess.PIPE,check=True).stdout
        git('init','-q')
        git('add','-f','--',*targets)
        tree=git('write-tree').strip().decode()
        git('rm','--cached','-q','-f','--',*targets)
        patch=temp/'cleanup.patch'
        patch.write_bytes(git('diff','--cached','--binary','--no-renames','--full-index',tree,'--'))
        git('read-tree',tree)
        git('update-index','--refresh')
        git('apply','--check','--index',str(patch))
        git('apply','--index',str(patch))
        after=scan(work)
        require(after==keep,'unplanned change')
        report=residual(work,after)
        git('apply','--check','--reverse','--index',str(patch))
        git('apply','--reverse','--index',str(patch))
        require(scan(work)==before and git('write-tree').strip().decode()==tree,'rollback mismatch')
        require(scan(root)==before,'source drift')
        return dict(removed_in_mirror=len(targets),unchanged=len(keep),restored=len(before),
                    source_unchanged=True,patch_exported=False,release='BLOCKED',**report)
if __name__=='__main__':
    a=argparse.ArgumentParser()
    a.add_argument('mobile',type=Path)
    print(json.dumps(run(a.parse_args().mobile),indent=2))
