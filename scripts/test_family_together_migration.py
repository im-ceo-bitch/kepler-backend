"""Offline D1-compatible SQL test, no credentials or network."""
from pathlib import Path
from sqlite3 import connect, IntegrityError
import json
import re

from smoke_client_runtime import ROOT

DDL = (ROOT / "migrations/local/client_family.sql").read_text()
MODULE = ROOT / "src/family_http/together"
PROJECTION = (MODULE / "projection.sql").read_text()


def check():
    db = connect(":memory:")
    db.row_factory = lambda cur, row: dict(zip((d[0] for d in cur.description), row))
    db.execute("PRAGMA foreign_keys=ON")
    db.executescript((ROOT / "migrations/baseline/HOTELS_DB.sql").read_text())
    db.execute("PRAGMA foreign_keys=ON")
    db.executescript(DDL.split("-- Block 07.", 1)[0])
    db.executescript("""
        INSERT INTO pilgrims(id,first_name) VALUES(1,'A'),(2,'B'),(3,'C');
        INSERT INTO pilgrim_trips(id,booking_id,pilgrim_id,status) VALUES('T','B',1,'in_trip');
        INSERT INTO family_observers_v2(id,account_id,created_ms,activated_ms) VALUES('O1',1,1,1),('O2',2,1,1),('O3',3,1,1);
        INSERT INTO family_observers_v2(id,created_ms) VALUES('D1',1),('D2',1);
        INSERT INTO family_devices_v2(token_hash,observer_id,expires_ms) VALUES('G1','D1',20000),('G2','D2',20000);
    """)
    db.executescript(DDL)
    db.executescript("""
        INSERT INTO family_rooms_v7 VALUES('R','B',1,10000);
        INSERT INTO family_members_v7 VALUES
           ('a','R','O1','Host',1,0),('b','R','O2','Second',2,1),('c','R','D1','Guest',3,0),('d','R','D2','Guest',4,0);
        INSERT INTO family_codes_v7 VALUES('once','R',100,'c');
        INSERT INTO family_meetings_v7 VALUES('R','a',21.4,39.8,'Gate',1);
        INSERT INTO family_signals_v7 VALUES('c','help',1,10000);
        INSERT INTO family_requests_v7 VALUES('a','b','sound',3,10000,0,NULL),('b','a','nearby',3,10000,0,NULL);
        INSERT INTO family_peers_v7 VALUES('a','c','QUFB',10000),('c','a','QkJC',10000);
    """)
    db.executescript(DDL)
    assert db.execute("PRAGMA foreign_key_check").fetchall() == []

    def query(account=0, device="", now=20):
        result = db.execute(PROJECTION, (account, device, now, '["R"]'))
        return {r["id"]: r for r in result}

    # Run the exact scoped mutations used by the Worker. This exercises CTE
    # shape, local authorization, bind count and trigger effects after upgrade.
    actor = re.search(r'const ACTOR: &str = "([^"]+)"', MODULE.with_suffix(".rs").read_text())[1]
    statements = re.findall(r'scoped\(\s*c,\s*room,\s*"([^"]+)"', (MODULE / "actions.rs").read_text())
    assert len(statements) >= 20
    for statement in statements:
        sql = f"WITH actor AS ({actor}) {statement}"
        params = max(map(int, re.findall(r'\?(\d+)', sql)))
        db.execute("EXPLAIN " + sql, (None,) * params)
    def run(prefix, *args, context=(1,"",10,"R")):
        [statement] = [s for s in statements if s.startswith(prefix)]
        return db.execute(f"WITH actor AS ({actor}) {statement}", (*context,*args)).fetchall()

    assert query()==query(3)==query(0,"unknown")=={}
    assert query(1)["a"]["booking"]=="B" and not query(2)["a"]["booking"]
    assert query(2)["b"]["sound_from"]=="a" and not query(1)["b"]["sound_from"]
    assert query(1)["a"]["nearby_from"]=="b" and not query(0,"G1")["a"]["nearby_from"]
    assert not query(1,now=10001)
    run("INSERT OR IGNORE INTO family_streams_v7","stream",1000,'["b","c"]')
    run("INSERT OR IGNORE INTO family_audience_v7","stream",'["b","c"]')
    assert len(db.execute("SELECT * FROM family_audience_v7").fetchall()) == 2
    assert run("INSERT INTO family_points_v7",21.42,39.83,5,10,42,"stream")==[{"member":"a"}]
    assert not run("INSERT INTO family_points_v7",21.42,39.83,5,11,42,"stream",context=(2,"",11,"R"))
    assert query(1)["a"]["battery"]==query(2)["a"]["battery"]==query(0,"G1")["a"]["battery"]==42
    assert query(0,"G2")["a"]["battery"] is None
    assert query(0,"G2")["a"]["sharing_until"] is None
    assert query(2,now=1001)["a"]["latitude"] is None
    assert not run("DELETE FROM family_members_v7 WHERE id=?5","b",context=(0,"G1",11,"R"))
    try:
        db.execute("INSERT INTO family_codes_v7 VALUES('once','R',1000,NULL)")
        raise AssertionError("A consumed ticket was reissued")
    except IntegrityError:
        pass

    db.execute("UPDATE family_devices_v2 SET upgraded_ms=13,observer_id='O3' WHERE token_hash='G1'")
    assert not query(0,"G1") and query(3)["c"]["me"]=="c"
    assert not db.execute("SELECT * FROM family_peers_v7").fetchall()
    db.execute("UPDATE family_devices_v2 SET upgraded_ms=14,observer_id='O2' WHERE token_hash='G2'")
    assert "d" not in query(2) and query(2)["b"]["me"]=="b"
    db.execute("UPDATE family_members_v7 SET sound=0 WHERE id='b'")
    assert query(2)["b"]["sound_from"] is None
    for statement in [
        "UPDATE pilgrim_trips SET status='completed'",
        "UPDATE pilgrim_trips SET status='cancelled'",
        "UPDATE pilgrim_trips SET pilgrim_id=2",
        "INSERT INTO booking_tombstones(booking_id) VALUES('B')"
    ]:
        db.execute("SAVEPOINT finish")
        db.execute(statement)
        for t in ("rooms","members","requests","signals","points","codes","audience","streams","meetings"):
            assert db.execute(f"SELECT * FROM family_{t}_v7").fetchall()==[],(statement,t)
        db.execute("ROLLBACK TO finish")
        db.execute("RELEASE finish")
    assert run("DELETE FROM family_members_v7 WHERE id=?5","c")==[{"id":"c"}]
    assert query(2)["a"]["battery"]==42
    assert run("DELETE FROM family_members_v7 WHERE id=?5","b")==[{"id":"b"}]
    assert not db.execute("SELECT * FROM family_points_v7").fetchall()
    assert db.execute("SELECT * FROM family_stops_v7").fetchall()
    assert db.execute("PRAGMA foreign_key_check").fetchall()==[]
    print("PASS Together migration, scoped writes, multi-recipient privacy, expiry, session upgrades and physical erasure")


if __name__=="__main__":
    check()
