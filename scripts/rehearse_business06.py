"""Offline test of the Rust CLI with real schema definitions and synthetic rows."""
from pathlib import Path
import hashlib,sqlite3,subprocess,tempfile
root=Path(__file__).resolve().parents[1]
tool=root/'tools/kepler-data'
subprocess.run(['cargo','build','--locked'],cwd=tool,check=True)
binary=tool/'target/debug/kepler-data'
with tempfile.TemporaryDirectory() as tmp:
    t=Path(tmp)
    def run(mode,src,dst,success=True):
        r=subprocess.run([binary,mode,t/src,t/dst],capture_output=True,text=True)
        assert (r.returncode==0)==success,(mode,r.stderr)
        if success:assert (t/dst/'SHA256SUMS').exists()
    def hashes(folder):
        return {f.name:hashlib.sha256(f.read_bytes()).hexdigest() for f in (t/folder).glob('*.sqlite')}
    run('bootstrap','-','new')
    old=t/'old'
    old.mkdir()
    for binding in ['HOTELS_DB','BOOKINGS_DB','FLIGHTS_DB']:
        db=sqlite3.connect(old/(binding+'.sqlite'))
        db.executescript((root/'migrations/baseline'/(binding+'.sql')).read_text())
        if binding=='HOTELS_DB':
            db.execute('ALTER TABLE team_members ADD COLUMN bio_ru TEXT')
            db.execute("INSERT INTO pilgrims(id,first_name,last_name,display_name) VALUES(123456,'Example','Only','Test')")
        db.commit()
        db.close()
    original=hashes('old')
    run('backup','old','legacy-backup')
    run('restore','legacy-backup','legacy-restore')
    run('upgrade','old','one')
    run('upgrade','one','two')
    run('backup','two','backup')
    run('restore','backup','restored')
    assert hashes('old')==original
    for name in ('legacy-restore','one','two','restored'):
        db=sqlite3.connect(t/name/'HOTELS_DB.sqlite')
        assert db.execute("SELECT display_name FROM pilgrims WHERE id=123456").fetchone()==('Test',)
        assert db.execute('PRAGMA foreign_key_check').fetchall()==[]
        db.close()
    run('upgrade','one','two',False)
    with (t/'backup/HOTELS_DB.sqlite').open('ab') as f:f.write(b'corrupt')
    run('restore','backup','bad',False)
    (old/'HOTELS_DB.sqlite').write_bytes((old/'FLIGHTS_DB.sqlite').read_bytes())
    run('upgrade','old','mixed',False)
    print('PASS bootstrap, partial legacy upgrade, rerun, source unchanged, backup, restore, tamper, wrong binding, overwrite guard')
