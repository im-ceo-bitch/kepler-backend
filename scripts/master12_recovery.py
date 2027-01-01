"""Offline Business disaster-recovery drill. Synthetic databases only, no live inputs."""
from __future__ import annotations

import ast
from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path
import re
import sqlite3
import sys
from tempfile import TemporaryDirectory
from time import monotonic

ROOT = Path(__file__).resolve().parents[1]
FOUNDATION = ("business_identity.sql", "business02.sql", "business09.sql", "business10.sql")
# The recovery procedure is only rehearsed against this reviewed additive set.
# Extend after reviewing new columns, erasures, balances and outbound queues.
REVIEWED_RELEASE = "005fadc6ab111f874d8f31cb712bea805575085676d24745b30ab8818eed009d"
TENANTS = ("drill-alpha", "drill-beta")
MARKER = 0x4B423132  # Local simulation only. Never set on a live database.
DEPOSIT = (43000, 27000)
PRICE = 150000


class Rejected(Exception):
    """Only fixed, non-sensitive diagnostic codes may leave the rehearsal."""


def require(ok, code):
    if not ok:
        raise Rejected(code)


def reviewed_plan(root=ROOT):
    """Read the pinned foundation without executing workflow code."""
    workflow = root / ".github/workflows/deploy-iumrah-backend.yml"
    migrations = root / "migrations"
    manifest = migrations / "business-additive-release.json"
    require(not any(p.is_symlink() for p in (workflow, manifest, migrations)), "unsafe_plan")
    source = workflow.read_text(encoding="utf-8")
    match = re.search(r"(?ms)^\s*migrations\s*=\s*(\{[^{}]+\})\s*\n\s*db=sqlite3.connect", source)
    require(match, "unknown_foundation")
    pins = ast.literal_eval(match[1])
    require(tuple(pins) == FOUNDATION, "unknown_foundation")
    release = json.loads(manifest.read_bytes())
    require(release["format"] == "kepler-business-additive-v1", "unknown_release")
    canonical = json.dumps(release["migrations"], sort_keys=True, separators=(",", ":")).encode()
    require(hashlib.sha256(canonical).hexdigest() == REVIEWED_RELEASE, "unreviewed_plan")
    require([item["file"] for item in release["migrations"][13:]] == ["business24_pilot.sql", "business25_active_sandbox.sql", "business26_team_permissions.sql"],
            "unreviewed_pilot_plan")
    last = 10
    for item in release["migrations"]:
        name = item["file"]
        match = re.fullmatch(r"business([1-9][0-9]+)(?:_[a-z0-9_]+)?\.sql", name)
        require(match and int(match[1]) > last, "invalid_sequence")
        last = int(match[1])
        pins[name] = item["sha256"]
    scripts = []
    for name, digest in pins.items():
        path = migrations / name
        require(path.is_file() and not path.is_symlink(), "invalid_migration")
        content = path.read_bytes()
        require(hashlib.sha256(content).hexdigest() == digest, "migration_drift")
        scripts.append(content.decode("utf-8"))
    return tuple(scripts)


def schema_hash(db):
    rows = db.execute("""SELECT type,name,sql FROM sqlite_schema
        WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' ORDER BY type,name""")
    return hashlib.sha256(json.dumps(rows.fetchall()).encode("utf-8")).digest()


def verify_identity(db, expected):
    require(db.execute("PRAGMA application_id").fetchone() == (MARKER,), "not_drill")
    require(db.execute("PRAGMA integrity_check").fetchall() == [("ok",)], "integrity")
    require(db.execute("PRAGMA foreign_key_check").fetchone() is None, "foreign_keys")
    require(db.execute("SELECT realm FROM kb_identity_realm").fetchall() == [("business-v1",)], "realm")
    orgs = tuple(r[0] for r in db.execute("SELECT id FROM kb_org ORDER BY id"))
    require(orgs == expected == TENANTS, "tenant_mismatch")


def post(db, org, event, amount):
    db.execute("""INSERT INTO kb_fin_event(org,id,actor,kind,amount,sale,group_id,target,note,fingerprint)
        VALUES(?,?,?,'collect',?,'shared-sale','departure',?,'','synthetic')""",
        (org, event, org, amount, org))
    db.execute("INSERT INTO kb_cash_book(org,id,currency,native_minor) VALUES(?,?,'USD',?)",
               (org, event, amount))
    # The synthetic Uzbek company attests the new cumulative receipt explicitly.
    db.execute("""INSERT INTO kb_sale_portal_payment(org,sale,actor,version,last_entry,amount,evidence,checked)
        SELECT org,sale,actor,version,last_entry,paid,'synthetic-receipt-evidence',unixepoch()
        FROM kb_sale_portal_state WHERE org=? AND sale='shared-sale' AND region='uz'""", (org,))


def fixture(plan):
    db = sqlite3.connect(":memory:")
    try:
        db.execute("PRAGMA foreign_keys=ON")
        db.execute(f"PRAGMA application_id={MARKER}")
        for script in plan:
            db.executescript(script)
        with db:
            # Identical sale, document slot and receipt IDs in different companies.
            for org, amount in zip(TENANTS, DEPOSIT):
                db.execute("INSERT INTO kb_people(uid) VALUES(?)", (org,))
                db.execute("""INSERT INTO kb_org(id,owner,request_key,initial_hash,name,slug)
                    VALUES(?,?,'request','hash','DRILL',?)""", (org, org, org))
                db.execute("INSERT INTO kb_draft VALUES(?,?,1)",
                           (org, json.dumps({"country": "UZ" if org == TENANTS[0] else "TR"})))
                db.execute("""INSERT INTO kb_active_sale(org,id,actor,group_id,group_revision,product_id,title,
                    category,start_day,deadline_day,party,unit_minor,capacity,state,contact)
                    VALUES(?,'shared-sale',?,'departure',1,'product','DRILL','comfort',30000,29990,1,?,5,
                    'reserved','synthetic')""", (org, org, PRICE))
                db.execute("""INSERT INTO kb_active_traveler(org,sale,slot,data,revision)
                    VALUES(?,'shared-sale',1,'synthetic',1)""", (org,))
                # Opaque random bytes model the storage layer, never a real passport.
                blob = os.urandom(1024)
                db.execute("""INSERT INTO kb_active_pdf(org,sale,slot,version,page_count,byte_count,digest,ciphertext)
                    VALUES(?,'shared-sale',1,1,1,?,?,?)""",
                    (org, len(blob), hashlib.sha256(blob).hexdigest(), blob.hex()))
                db.execute("""INSERT INTO kb_scan_event(org,sale,slot,revision,kind,method,days)
                    VALUES(?,'shared-sale',1,1,'verified','pdf',7)""", (org,))
                if org == TENANTS[0]:
                    db.execute("""INSERT INTO kb_sale_portal VALUES(
                        ?,'shared-sale',?,'uz',1,1,'synthetic-invoice-evidence',?,?,unixepoch())""",
                        (org, org, "a" * 64, PRICE))
                post(db, org, "deposit", amount)
                db.execute("""INSERT INTO kb_connect_invite(org,sale,id,actor,token_hash,token_cipher,expires)
                    VALUES(?,'shared-sale','one',?,?,'synthetic',unixepoch()+3600)""", (org, org, org))
                db.execute("""INSERT INTO kb_trip_proof(
                    challenge,org,sale,invite,slot,traveler_version,access_hash,access_until)
                    VALUES(?,?,'shared-sale','one',1,1,?,unixepoch()+1200)""",
                    (os.urandom(32).hex(), org, os.urandom(32).hex()))
                for channel in ("sms", "whatsapp"):
                    db.execute("""INSERT INTO kb_connect_delivery(org,sale,invite,channel,attempt)
                        VALUES(?,'shared-sale','one',?,?)""", (org, channel, org + channel))
            db.execute("""INSERT INTO kb_pilot_scope
                (country,agency,supplier,component,mode,approved_at,enabled_until,evidence)
                VALUES('UZ',?,?,'hotel','hybrid',unixepoch(),unixepoch()+3600,?)""",
                (*TENANTS, "d" * 64))
        verify_identity(db, TENANTS)
        return db
    except BaseException:
        db.close()
        raise


def projection(db):
    """Compare accounting, custody and erasure state, not just row counts."""
    result = []
    for org in TENANTS:
        money = db.execute("""SELECT total,paid,total-paid FROM kb_collection_balance
            WHERE org=? AND id='shared-sale'""", (org,)).fetchall()
        cash = db.execute("SELECT account,currency,units,book FROM kb_cash_pocket WHERE org=?", (org,)).fetchall()
        ledger = db.execute("SELECT id,amount FROM kb_fin_event WHERE org=? ORDER BY seq", (org,)).fetchall()
        require(len(money) == 1 and cash == [(org, "USD", money[0][1], money[0][1])]
                and sum(amount for _, amount in ledger) == money[0][1], "ledger_mismatch")
        docs = db.execute("""SELECT byte_count,digest,ciphertext FROM kb_active_pdf
            WHERE org=? AND sale='shared-sale' AND slot=1""", (org,)).fetchall()
        access = db.execute("SELECT coalesce(readable,0) FROM kb_scan_presence WHERE org=?", (org,)).fetchall()
        require(access == [(int(bool(docs)),)], "scan_access")
        for count, digest, value in docs:
            require(re.fullmatch(r"[0-9a-f]{2048}", value), "pdf_mismatch")
            raw = bytes.fromhex(value)
            require(count == len(raw) and hashlib.sha256(raw).hexdigest() == digest, "pdf_mismatch")
        jobs = db.execute("""SELECT channel,state FROM kb_connect_job WHERE org=? UNION ALL
            SELECT channel,state FROM kb_messenger_job WHERE org=? ORDER BY channel""", (org,org)).fetchall()
        result.append((money[0], ledger, [row[1] for row in docs], jobs))
    return result


@dataclass(frozen=True)
class Checkpoint:
    digest: bytes
    schema: bytes
    tenants: tuple[str, ...]
    size: int


def reserve_file(path):
    # No overwrites, even for an empty file or dangling symlink.
    try:
        os.close(os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600))
    except FileExistsError:
        raise Rejected("destination_exists") from None


def backup(db, path):
    require(not db.in_transaction, "uncommitted_source")
    verify_identity(db, TENANTS)
    projection(db)
    reserve_file(path)
    copy = sqlite3.connect(path)
    try:
        db.backup(copy)
        verify_identity(copy, TENANTS)
        schema = schema_hash(copy)
        require(schema == schema_hash(db) and projection(copy) == projection(db), "copy_mismatch")
    finally:
        copy.close()
    content = path.read_bytes()
    return Checkpoint(hashlib.sha256(content).digest(), schema, TENANTS, len(content))


def reconcile(db):
    """Apply known, independently sourced post-backup facts in a single transaction.

    In this drill only the first organization has a later receipt, withdrawn
    passport and revoked invitation. No actual payment or notification is sent.
    """
    org = TENANTS[0]
    with db:
        # Lost revocation history must never reactivate a pilot permission.
        db.execute("UPDATE kb_pilot_scope SET revoked=1 WHERE revoked=0")
        require(db.execute("SELECT revoked FROM kb_pilot_scope").fetchall() == [(1,)], "pilot_scope")
        db.execute("""INSERT INTO kb_scan_event(org,sale,slot,revision,kind,method)
            VALUES(?,'shared-sale',1,2,'withdrawn','erase')
            ON CONFLICT(org,sale,slot,revision,kind) DO NOTHING""", (org,))
        db.execute("""UPDATE kb_connect_invite SET revoked=unixepoch()
            WHERE org=? AND sale='shared-sale' AND id='one' AND revoked IS NULL""", (org,))
        if db.execute("SELECT 1 FROM kb_fin_event WHERE org=? AND id='final'", (org,)).fetchone() is None:
            post(db, org, "final", PRICE - DEPOSIT[0])
        require(db.execute("SELECT org FROM kb_trip_verified").fetchall() == [(TENANTS[1],)], "stale_grant")
        require(db.execute("SELECT count(*) FROM kb_trip_proof WHERE org=?", (org,)).fetchone() == (0,),
                "stale_proof")
        require(db.execute("SELECT count(*) FROM kb_sale_portal_state WHERE ready=1 AND reconciled=1")
                .fetchone() == (2,), "portal_mismatch")
        require(projection(db)[0] == ((PRICE, PRICE, 0),
                [("deposit", DEPOSIT[0]), ("final", PRICE - DEPOSIT[0])], [],
                [("sms", "withdrawn"), ("whatsapp", "withdrawn")]), "post_backup_mismatch")


def restore(path, seal, destination, expected, plan):
    """Publish a *new drill file* only after all gates, in a private temp directory."""
    require(seal.tenants == TENANTS and not path.is_symlink() and path.is_file(), "wrong_source")
    require(path.stat().st_size == seal.size, "size_mismatch")
    data = path.read_bytes()
    require(hashlib.sha256(data).digest() == seal.digest, "corrupt_copy")
    with TemporaryDirectory(prefix="verify-", dir=destination.parent) as staging:
        candidate = Path(staging) / "candidate.sqlite"
        reserve_file(candidate)
        # Use the same bytes that passed the checksum, not a second read.
        candidate.write_bytes(data)
        db = sqlite3.connect(candidate)
        try:
            db.execute("PRAGMA foreign_keys=ON")
            verify_identity(db, seal.tenants)
            require(schema_hash(db) == seal.schema, "schema_drift")
            before = projection(db)
            for script in plan:
                db.executescript(script)
            require(schema_hash(db) == seal.schema and projection(db) == before, "migration_replay")
            # All external dispatch is absent. Reconcile withdrawals before exposure.
            reconcile(db)
            reconcile(db)  # a lost confirmation must not duplicate a receipt
            require(projection(db) == expected and expected[1] == before[1], "reconciliation_failed")
            verify_identity(db, seal.tenants)
        finally:
            db.close()
        # Hard link is atomic and cannot replace an existing destination.
        try:
            os.link(candidate, destination)
        except FileExistsError:
            raise Rejected("destination_exists") from None


def drill():
    plan = reviewed_plan()
    source = fixture(plan)
    try:
        with TemporaryDirectory(prefix="business-recovery-") as directory:
            path = Path(directory) / "snapshot.sqlite"
            destination = Path(directory) / "restored.sqlite"
            before = projection(source)
            require(all(item[0] == (PRICE, amount, PRICE - amount) and len(item[2]) == 1
                        and item[3] == [("sms", "pending"), ("whatsapp", "pending")]
                        for item, amount in zip(before, DEPOSIT)), "invalid_source")
            start = monotonic()
            seal = backup(source, path)
            backup_ms = round((monotonic() - start) * 1000)
            # Simulate a committed delta after the checkpoint followed by a lost primary.
            reconcile(source)
            expected = projection(source)
            source.close()
            start = monotonic()
            restore(path, seal, destination, expected, plan)
            recovered = sqlite3.connect(destination.as_uri() + "?mode=ro", uri=True)
            try:
                verify_identity(recovered, TENANTS)
                require(projection(recovered) == expected, "reopen_failed")
            finally:
                recovered.close()
            restore_ms = round((monotonic() - start) * 1000)
    finally:
        source.close()
    return {"mode":"synthetic-sqlite", "migrations":len(plan), "companies":len(TENANTS),
            "confirmed_receipts":3, "erased_scans":1, "surviving_scans":1, "withdrawn_jobs":2,
            "backup_ms":backup_ms, "restore_and_reconcile_ms":restore_ms, "ok":True}


if __name__ == "__main__":
    try:
        require(len(sys.argv) == 1, "no_external_inputs")
        print(json.dumps(drill(), sort_keys=True))
    except Rejected as exc:
        sys.exit("Recovery rehearsal rejected: " + str(exc))
    except Exception:
        sys.exit("Recovery rehearsal failed. Check the local schema and isolated runner.")
