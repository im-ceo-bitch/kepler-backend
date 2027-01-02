"""Execute the current Care handler's actual SQL in an empty local SQLite DB."""
import json, re, sqlite3, uuid
from pathlib import Path
src=(Path(__file__).resolve().parents[2]/'src/care_http.rs').read_text()
def sql(name):
    m=re.search(r'pub const '+name+r':\s*&str\s*=\s*(?:r#)?"(.*?)"#?;',src,re.S)
    assert m, name
    return m[1]
for retry in (False,True):
    db=sqlite3.connect(':memory:')
    db.execute(sql('SCHEMA'))
    db.execute(sql('KEY_INDEX'))
    key=str(uuid.uuid4())
    payload=json.dumps({'clientRequestID':key} if retry else {})
    for i in range(2):
        args=['fixture']*32
        args[0]='fixture-'+str(i)
        args[28]=payload
        db.execute(sql('INSERT'),args)
        db.commit()
    n=db.execute('SELECT COUNT(*) FROM iumrah_care_package_requests').fetchone()[0]
    assert n == (1 if retry else 2)
    if retry:
        row=db.execute(sql('EXISTING'),[key]).fetchone()
        assert row[0]=='fixture-0' and row[4]==payload
    db.close()
    print('PASS repeated INSERT, UUID supplied =',retry,'rows =',n)
