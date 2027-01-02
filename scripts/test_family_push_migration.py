"""Exercise production SQL in isolation. No Worker, keys or network required."""
import re
import sqlite3
import uuid

from test_family_together_migration import DDL, ROOT, MODULE

ACTOR = re.search(r'const ACTOR: &str = "([^"]+)"', MODULE.with_suffix(".rs").read_text())[1]
ENQUEUE = f"WITH actor AS ({ACTOR}) " + (MODULE / "push/enqueue.sql").read_text()
CLAIM = (MODULE / "push/claim.sql").read_text()
LIVE = (MODULE / "push/live.sql").read_text()


def check():
    db = sqlite3.connect(":memory:")
    db.row_factory = sqlite3.Row
    db.executescript((ROOT / "migrations/baseline/HOTELS_DB.sql").read_text())
    db.execute("PRAGMA foreign_keys=ON")
    db.executescript(DDL.split("-- Block 08.", 1)[0])
    db.executescript("""
        INSERT INTO pilgrims(id,first_name) VALUES(1,'A'),(2,'B');
        INSERT INTO iumrah_account_sessions(token_hash,pilgrim_id,created_at,last_used_at,expires_at)
          VALUES('S1',1,'1970','1970','2099'),('S2',2,'1970','1970','2099');
        INSERT INTO pilgrim_trips(id,booking_id,pilgrim_id,status) VALUES('T','B',1,'in_trip');
        INSERT INTO family_observers_v2(id,account_id,created_ms,activated_ms)
          VALUES('O1',1,1,1),('O2',2,1,1);
        INSERT INTO family_observers_v2(id,created_ms) VALUES('D',1);
        INSERT INTO family_devices_v2(token_hash,observer_id,expires_ms) VALUES('G','D',200000);
        INSERT INTO family_rooms_v7 VALUES('R','B',1,190000);
        INSERT INTO family_members_v7 VALUES
           ('a','R','O1','Host',1,0),('b','R','O2','Second',2,1),('c','R','D','Guest',3,1);
    """)
    db.executescript(DDL)
    db.executescript("""
        INSERT INTO family_push_versions_v8 VALUES('X',1,'A',1),('Y',1,'B',1),('Z',1,'C',1);
        INSERT INTO family_push_devices_v8 VALUES
           ('X','O1','S1',NULL,'token1','development','ru'),
           ('Y','O2','S2',NULL,'token2','production','ru'),
           ('Z','D',NULL,'G','token3','production','ru');
        INSERT INTO family_requests_v7 VALUES('a','c','sound',10,120010,0,NULL);
    """)

    def enqueue(at, kind, target=""):
        db.execute(ENQUEUE, (1, "", at, "R", kind, target, at + 120000))

    def claim(key, now=20, principal=""):
        return [r["event_id"] for r in db.execute(CLAIM, (key, now, "R", principal))]

    def live(event, lease="", auth="", now=20):
        return db.execute(LIVE, (event, now, lease, auth)).fetchone()

    enqueue(10, "askSound", "c")
    enqueue(10, "askSound", "c")
    db.executescript(DDL)
    assert not claim("outside", principal="O2")
    event, = claim("worker")
    assert uuid.UUID(event).version == 4
    assert not claim("other"), "lease stolen"
    assert live(event, "worker")["device_token"] == "token3"
    assert not live(event, "other")
    assert not live(event, auth="S2")
    assert live(event, auth="G")
    db.execute("UPDATE family_devices_v2 SET expires_ms=20 WHERE token_hash='G'")
    assert not live(event, auth="G") and not live(event, "worker")
    db.execute("UPDATE family_devices_v2 SET expires_ms=200000 WHERE token_hash='G'")
    db.execute("INSERT INTO family_requests_v7 VALUES('b','c','sound',15,120015,0,NULL)")
    assert not live(event, auth="G") and not live(event, "worker")
    db.execute("DELETE FROM family_requests_v7 WHERE sender='b'")
    assert not live(event, auth="G", now=120010)
    retry, = claim("retry", now=30021)
    assert retry == event and not live(event, "worker", now=30021)
    assert live(event, "retry", now=30021)
    db.execute("UPDATE family_push_outbox_v8 SET state='sent',lease=NULL WHERE event_id=?", (event,))
    assert live(event, auth="G") and not claim("again", now=80000)
    db.execute("UPDATE family_requests_v7 SET dismissed=1")
    assert not live(event, "retry", now=30021) and not live(event, auth="G")
    db.execute("DELETE FROM family_push_outbox_v8")

    db.execute("INSERT INTO family_signals_v7 VALUES('a','help',11,150000)")
    enqueue(11, "help")
    events = claim("alert")
    assert len(events) == 2
    assert {live(e, "alert")["device_token"] for e in events} == {"token2", "token3"}
    db.execute("UPDATE family_signals_v7 SET kind='ok'")
    assert not any(live(e, "alert") for e in events)
    db.execute("INSERT INTO family_meetings_v7 VALUES('R','a',21,39,'Place',12)")
    enqueue(12, "meeting")
    events = claim("meeting")
    assert len(events) == 2
    db.execute("UPDATE family_meetings_v7 SET at_ms=13")
    assert not any(live(e, "meeting") for e in events)
    enqueue(13, "meeting")
    m2, = claim("meeting", principal="O2")
    m3, = claim("meeting", principal="D")
    assert live(m2, "meeting") and live(m3, "meeting")
    db.execute("UPDATE iumrah_account_sessions SET expires_at='1969' WHERE token_hash='S2'")
    assert not live(m2, "meeting") and not live(m2, auth="S2")
    db.execute("UPDATE iumrah_account_sessions SET revoked_at='1970' WHERE token_hash='S2'")
    assert not db.execute("SELECT 1 FROM family_push_devices_v8 WHERE installation='Y'").fetchone()
    db.execute("UPDATE family_devices_v2 SET upgraded_ms=30,observer_id='O2' WHERE token_hash='G'")
    assert not live(m3, "meeting") and not live(m3, auth="G")
    assert not db.execute("SELECT 1 FROM family_push_outbox_v8").fetchone()
    assert not db.execute("PRAGMA foreign_key_check").fetchall()
    print("PASS v7 upgrade, scoped delivery, duplicate suppression, leases, stale requests and revoked sessions")


if __name__ == "__main__":
    check()
