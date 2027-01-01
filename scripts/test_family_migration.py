"""Offline checks for a v2 -> v3 -> v4 -> v6 upgrade, isolated consent and physical erasure."""
from itertools import product
from pathlib import Path
from sqlite3 import connect, IntegrityError
import json

ROOT = Path(__file__).resolve().parents[1]
DDL = (ROOT / "migrations/local/client_family.sql").read_text()


def check():
    db = connect(":memory:")
    db.execute("PRAGMA foreign_keys=ON")
    db.executescript((ROOT / "migrations/baseline/HOTELS_DB.sql").read_text())
    db.execute("PRAGMA foreign_keys=ON")
    db.executescript(DDL.split("-- Block 03.", 1)[0] + """
        CREATE UNIQUE INDEX family_grant_v2 ON family_invitations_v2(booking_id,observer_id)
          WHERE state IN ('active','pending');
        INSERT INTO pilgrims(id,first_name) VALUES (1,'a'),(2,'b'),(3,'c'),(4,'d');
        INSERT INTO pilgrim_trips(id,booking_id,pilgrim_id,status) VALUES('t','B',1,'in_trip');
        INSERT INTO family_observers_v2(id,account_id,created_ms,activated_ms) VALUES ('x',3,1,2),('y',4,1,2);
        INSERT INTO family_invitations_v2(id,code_hash,owner_id,booking_id,observer_id,state,created_ms,expires_ms,changed_ms)
          VALUES ('a','a',1,'B','x','active',1,2,2);
    """)
    db.executescript(DDL)
    policy = "SELECT policy_json,deadline_ms FROM family_permissions_v3 WHERE invitation_id='a'"
    value, deadline = db.execute(policy).fetchone()
    assert json.loads(value) == {"rights":["status","route"],"duration":"trip","locationPaused":False}
    assert deadline is None
    db.execute("INSERT INTO family_participants_v3 VALUES ('B',1,2,1)")
    db.executemany("""INSERT INTO family_invitations_v2
        (id,code_hash,owner_id,booking_id,observer_id,state,created_ms,expires_ms,changed_ms)
        VALUES (?1,?1,?2,'B',?3,'active',1,2,2)""", [('b',2,'x'),('c',1,'y')])
    db.executemany("""INSERT INTO family_permissions_v3(invitation_id,policy_json,edited_ms,member_ms)
        VALUES (?1,?2,2,?3)""", [('b','{"rights":["location","history"],"duration":"day"}',1),
                                ('c','{"rights":["location"],"duration":"day"}',0)])
    db.executescript(DDL)
    try:
        db.execute("""INSERT INTO family_invitations_v2
            (id,code_hash,owner_id,booking_id,observer_id,state,created_ms,expires_ms,changed_ms)
            VALUES ('duplicate','duplicate',1,'B','x','active',1,2,2)""")
        raise AssertionError("Duplicate grant")
    except IntegrityError:
        pass

    def points():
        return db.execute("SELECT invitation_id, measured_ms FROM family_points_v3 ORDER BY 1,2").fetchall()

    def measure(grant, at, revision=1):
        db.execute("INSERT INTO family_points_v3 VALUES(?,?,?,1000,21.5,39.5,50,NULL)",(grant,revision,at))

    # A stream belongs to one person and observer. Test actual removal,
    # not merely the absence of a field in the network projection.
    db.execute("SAVEPOINT locator")
    for invite in ("b","c"):
        db.execute("INSERT INTO family_streams_v6 VALUES(?,1,?,3,1000,1000)",(invite,invite*64))
        for t in (12,13):
            measure(invite,t)
        db.execute("INSERT INTO family_arrivals_v6 VALUES(?,1,'city','makkah',?,12,1000)",
                   (invite,invite*64))
        db.execute("INSERT INTO family_requests_v6 VALUES(?,1,'refresh',15,1000,0)",(invite,))
    assert points() == [('b',12),('b',13),('c',13)]
    for statement, affected in [
        ("UPDATE family_permissions_v3 SET paused=1,revision=revision+1 WHERE invitation_id='b'",['b']),
        ("DELETE FROM family_participants_v3 WHERE participant_id=2",['b']),
        ("UPDATE family_invitations_v2 SET state='expired' WHERE id='c'",['c']),
        ("DELETE FROM family_permissions_v3 WHERE invitation_id='c'",['c']),
        ("DELETE FROM family_invitations_v2 WHERE id='c'",['c']),
        ("UPDATE pilgrim_trips SET status='ready_to_travel'",['b','c']),
        ("UPDATE pilgrim_trips SET status='completed'",['b','c']),
        ("INSERT INTO booking_tombstones(booking_id) VALUES('B')",['b','c']),
    ]:
        db.execute("SAVEPOINT locator_change")
        db.execute(statement)
        for table in ("family_streams_v6","family_arrivals_v6","family_points_v3","family_requests_v6"):
            ids = set(row[0] for row in db.execute(f"SELECT invitation_id FROM {table}"))
            assert ids == {"b","c"} - set(affected), (statement,table,ids)
        db.execute("ROLLBACK TO locator_change")
        db.execute("RELEASE locator_change")
    db.execute("DELETE FROM family_streams_v6 WHERE until_ms<=1000")
    assert points()==[]
    assert db.execute("SELECT count(*) FROM family_arrivals_v6").fetchone()==(0,)
    assert db.execute("SELECT count(*) FROM family_stops_v6").fetchone()==(2,)
    assert db.execute("SELECT count(*) FROM family_requests_v6 WHERE answered=0").fetchone()==(0,)
    db.execute("ROLLBACK TO locator")
    db.execute("RELEASE locator")
    print("PASS locator migration, no unapproved history, separate grants, natural and forced erasure")

    for t in [12,13]:
        for grant in ['b','c']:
            measure(grant,t)
    assert points() == [('b',12),('b',13),('c',13)]
    db.execute("UPDATE family_permissions_v3 SET paused=1,revision=revision+1 WHERE invitation_id='b'")
    assert points() == [('c',13)]
    db.execute("UPDATE family_permissions_v3 SET paused=0,revision=revision+1 WHERE invitation_id='b'")
    measure('b',14,3)
    db.execute("DELETE FROM family_participants_v3 WHERE booking_id='B' AND participant_id=2")
    assert points() == [('c',13)]
    assert db.execute("SELECT state FROM family_invitations_v2 WHERE id='b'").fetchone() == ('revoked',)
    db.execute("DELETE FROM family_permissions_v3 WHERE invitation_id='a'")
    db.executescript(DDL)
    assert db.execute(policy).fetchone() is None, "Migration resurrected missing permission"
    db.execute("INSERT INTO family_signals_v4 VALUES('c',1,'help',1,5000)")
    for statement in [
        "UPDATE pilgrim_trips SET status='completed'",
        "UPDATE pilgrim_trips SET status='cancelled'",
        "UPDATE pilgrim_trips SET pilgrim_id=2",
        "INSERT INTO booking_tombstones(booking_id) VALUES('B')",
        "UPDATE family_invitations_v2 SET state='revoked' WHERE id='c'",
        "UPDATE family_invitations_v2 SET state='declined' WHERE id='c'",
        "UPDATE family_invitations_v2 SET state='expired' WHERE id='c'",
        "DELETE FROM family_invitations_v2 WHERE id='c'",
    ]:
        db.execute("SAVEPOINT before_stop")
        db.execute(statement)
        assert points() == [], statement
        assert db.execute("SELECT * FROM family_signals_v4").fetchone() is None, statement
        assert db.execute("SELECT * FROM family_recaps_v4").fetchone() is None, statement
        db.execute("ROLLBACK TO before_stop")
        db.execute("RELEASE before_stop")
    # Only the unpaused opt-in in effect at completion may survive. Even
    # an explicit summary right on a never-accepted invitation is insufficient.
    for consent, paused, state, terminal, deadline in product(
        [True,False], [1,0], ['active','issued','revoked','declined'],
        ['completed','cancelled'], [1,4102444800000]
    ):
        db.execute("SAVEPOINT before_close")
        rights = ['route','flights'] + (['summary'] if consent else [])
        access = json.dumps(dict(rights=rights,duration='trip'))
        db.execute("""UPDATE family_permissions_v3 SET paused=?,policy_json=?,deadline_ms=?
            WHERE invitation_id='c'""",(paused,access,deadline))
        db.execute("UPDATE family_invitations_v2 SET state=? WHERE id='c'",(state,))
        db.execute("UPDATE pilgrim_trips SET status=? WHERE booking_id='B'",(terminal,))
        marker = db.execute("SELECT 1 FROM family_recaps_v4 WHERE invitation_id='c'").fetchone()
        assert bool(marker) == (consent and not paused and state=='active' and terminal=='completed' and deadline>1)
        db.execute("ROLLBACK TO before_close")
        db.execute("RELEASE before_close")
    db.execute("""UPDATE family_permissions_v3 SET revision=2,deadline_ms=4102444800000,
        policy_json='{"duration":"trip","rights":["signals","location","summary"]}' WHERE invitation_id='c'""")
    assert db.execute("SELECT * FROM family_signals_v4").fetchone() is None
    db.execute("INSERT INTO family_signals_v4 VALUES('c',2,'arrived',1,5000)")
    measure('c',16,2)
    db.execute("UPDATE pilgrim_trips SET status='completed'")
    db.executescript(DDL)
    assert points()==[] and db.execute("SELECT * FROM family_signals_v4").fetchone() is None
    assert db.execute("SELECT invitation_id,revision FROM family_recaps_v4").fetchall()==[('c',2)]
    for statement in [
        "UPDATE pilgrim_trips SET status='cancelled'",
        "UPDATE pilgrim_trips SET status='in_trip'",
        "UPDATE pilgrim_trips SET pilgrim_id=2",
        "INSERT INTO booking_tombstones(booking_id) VALUES('B')",
        "UPDATE family_invitations_v2 SET state='revoked' WHERE id='c'",
        "UPDATE family_invitations_v2 SET state='declined' WHERE id='c'",
        "DELETE FROM family_permissions_v3 WHERE invitation_id='c'",
    ]:
        db.execute("SAVEPOINT after_finish")
        db.execute(statement)
        assert db.execute("SELECT * FROM family_recaps_v4").fetchone() is None, statement
        db.execute("ROLLBACK TO after_finish")
        db.execute("RELEASE after_finish")
    db.executescript("""
        INSERT INTO trip_flights(booking_id,direction,flight_number,status,verified_at,scheduled_arrival_utc)
            VALUES('B','return','XY 321','scheduled','2026-01-01T00:00:00Z','2026-01-01T12:00:00Z');
        UPDATE trip_flights SET scheduled_arrival_utc='2026-01-01T15:00:00+03:00',
            last_checked_at='2026-01-01T02:00:00Z';
    """)
    assert db.execute("SELECT changed_at FROM family_flight_updates_v4").fetchone()==(None,)
    db.executescript("""
        UPDATE trip_flights SET scheduled_arrival_utc='2026-01-01T15:20:00+03:00',
            last_checked_at='2026-01-01T03:00:00Z';
        UPDATE trip_flights SET status='landed',last_checked_at='2026-01-01T12:22:00Z';
        UPDATE trip_flights SET status='Landed',last_checked_at='2026-01-01T12:25:00Z';
    """)
    db.executescript(DDL)
    assert db.execute("SELECT changed_at,observed_at FROM family_flight_updates_v4").fetchall()==[
        ('2026-01-01T03:00:00Z','2026-01-01T12:22:00Z')]
    db.execute("UPDATE trip_flights SET verified_at=NULL")
    assert not db.execute("SELECT * FROM family_flight_updates_v4").fetchall()
    print("PASS: report erasure, opt-in recap migration, terminal withdrawal and stable flight observations")
    assert not db.execute("PRAGMA foreign_key_check").fetchall()
    print("PASS: v2 migration replay, separate participants, duplicate grants, point retention and erasure")


if __name__ == "__main__":
    check()
