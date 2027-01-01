"""Run production Finance HTTP dispatch against synthetic sessions and local SQLite.

Usage from backend root: python3 -B scripts/finance_qa/run.py
Optional --swift path/to/AgencyFinance.swift checks fields and scalar types.
This is a host test, not a compilation of the Worker SDK or the iOS target.
It does not call any provider, production database or external API.
"""
import argparse
import json
from pathlib import Path
import re
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import uuid


HERE = Path(__file__).resolve().parent
OWNER_SALE = "11111111-1111-4111-a111-111111111111"
STAFF_SALE = "22222222-2222-4222-a222-222222222222"
GROUP = "33333333-3333-4333-A333-333333333333"


def prepare(src, out):
    (out / "src").mkdir()
    for name in ("finance_command", "finance_http", "active_sale_payment_projection"):
        shutil.copyfile(src / (name + ".rs"), out / "src" / (name + ".rs"))
    shutil.copytree(src / "finance", out / "src/finance")
    for source in ("active_sandbox/finance.sql", "sale_workspace/clock.sql"):
        (out / "src" / source).parent.mkdir(exist_ok=True)
        shutil.copyfile(src / source, out / "src" / source)
    shutil.copyfile(HERE / "adapter.rs", out / "src/main.rs")
    shutil.copyfile(HERE / "Cargo.toml.in", out / "Cargo.toml")
    shutil.copyfile(HERE / "d1.py", out / "d1.py")
    for action in ("test", "build"):
        subprocess.run(["cargo", action, "--offline", "--target-dir", "target"], cwd=out, check=True)


def fixture(backend, out):
    sys.path.insert(0, str(backend / "scripts"))
    from test_active_sale import ActiveSaleSQL
    case = ActiveSaleSQL()
    case.setUp()
    for sale, user in ((OWNER_SALE, case.a), (STAFF_SALE, case.b)):
        case.new(sale, user, party=2, cap=50)
        case.contact(sale, 1, user)
        case.traveler(sale, 2, 1, user)
        case.traveler(sale, 3, 2, user)
        assert case.reserve(sale, 4, user) == [(sale,)]
    case.db.execute("UPDATE kb_active_sale SET group_id=?", (GROUP,))
    case.db.execute("UPDATE kb_planning SET id=? WHERE kind='departure'", (GROUP,))
    for prefix in (14,15,16,17,18,19,20,21,22,23,24,25):
        case.db.executescript(next((backend/"migrations").glob(f"business{prefix}_*.sql")).read_text())
    case.db.commit()
    db = sqlite3.connect(out / "test.sqlite")
    case.db.backup(db)
    db.close()
    case.doCleanups()
    return {"owner": case.a, "staff": case.b, "other": case.c}


def schema(path):
    # This DTO contains only simple stored properties, nested structs, arrays,
    # and optionals. Deliberately reject unknown types instead of guessing.
    defs = {}
    # A computed property (e.g. SandboxSummary.valid) is not a JSON field.
    source = re.sub(r'(?m)^[ \t]*var \w+\s*:\s*\w+\s*\{', ' {', path.read_text())
    for match in re.finditer(r'(?=struct\s+(\w+)[^{]*\{([^{}]*))', source):
        name, block = match.groups()
        attrs = {}
        for row in block.splitlines():
            val = re.search(r'^\s*(?:let|var)\s+([a-zA-Z0-9_, ]+):\s*([a-zA-Z0-9_\[\]?]+)', row)
            if val:
                for prop in val[1].split(','):
                    attrs[prop.strip()] = val[2]
        defs[name] = attrs
    assert {"AgencyFinance", "Entry", "Sale", "Totals", "Account", "GroupRow", "Member"} <= set(defs)
    return defs


def validate(models, payload, t="AgencyFinance", path="root"):
    if t.endswith("?") and payload is None:
        return
    t = t.rstrip("?")
    if t.startswith("["):
        assert type(payload) is list, (path, t, payload)
        for n, item in enumerate(payload):
            validate(models, item, t[1:-1], path + f"[{n}]")
    elif t in ("String", "Bool", "Int"):
        assert type(payload) is {"String": str, "Bool": bool, "Int": int}[t], (path, t, payload)
    else:
        assert type(payload) is dict and models[t], (path, t, payload)
        for key, typ in models[t].items():
            validate(models, payload.get(key), typ, path + "." + key)


def exercise(out, actors, models):
    counts = {"dispatch": 0, "snapshots": 0, "committed": 0}
    revision = None

    def call(actor="owner", *parts, body=None, status=200, org="agency", device=None):
        auth, bound = actors[actor]
        request = dict(hash=auth, device=device or bound, org=org, method="POST" if body else "GET",
                       parts=list(parts), body=body)
        raw = subprocess.check_output(["target/debug/test-business-finance-http"], cwd=out,
                                      input=json.dumps(request, ensure_ascii=False).encode())
        answer = json.loads(raw)
        counts["dispatch"] += 1
        assert answer["status"] == status, (request, answer, status)
        data = answer["data"]
        assert data["ok"] == (status == 200)
        if status == 200:
            assert data["org"] == org
            if not body and parts != ("revision",):
                counts["snapshots"] += 1
                if models:
                    validate(models, data)
        return data

    def post(kind, amount=0, actor="owner", status=200, note="", **fields):
        nonlocal revision
        cmd = dict(revision=revision, id=str(uuid.uuid4()), kind=kind, amountMinor=amount,
                   note=note, **fields)
        result = call(actor, "entries", body=cmd, status=status)
        if status == 200:
            assert cmd["id"] == result["id"] and type(result["seq"]) is int
            revision += 1
            counts["committed"] += 1
        return cmd

    first = call()
    revision = first["revision"]
    assert first["owner"] and first["mode"] == "owner"
    assert first["totals"]["salesMinor"] == first["totals"]["dueMinor"] == 40000
    assert first["totals"]["unpaidGroups"] == 1 and len(first["sales"]) == 2
    operator = call("staff")
    assert operator["totals"] is None and operator["groups"] == []
    assert not operator["canCollect"] and operator["canRequest"]
    assert [s["id"] for s in operator["sales"]] == [STAFF_SALE]
    call(org="unknown", status=403)
    call(device=actors["staff"][1], status=403)
    call("owner", "page", "-1", status=400)
    call("owner", "group", "bad", "0", status=404)
    assert call("owner", "revision")["revision"] == revision
    post("policy", actor="staff", target="hybrid", status=409)
    post("collect", 100, "staff", saleID=STAFF_SALE, status=409)
    post("collect", 0, saleID=STAFF_SALE, status=422)
    post("opening", 5000, target="bank", note="Входящий остаток")
    post("opening", 100, target="bank", note="Повтор", status=409)
    post("policy", target="managers")
    receipt = post("collect", 7000, "staff", saleID=STAFF_SALE)
    call("staff", "entries", body=receipt)
    call("staff", "entries", body={**receipt, "amountMinor": 1}, status=409)
    call("staff", "entries", body={**receipt, "id": str(uuid.uuid4())}, status=409)
    post("collect", 13001, "staff", saleID=STAFF_SALE, status=409)
    post("collect", 100, "staff", saleID=OWNER_SALE, status=409)
    partial = call("other")
    assert partial["totals"]["partialGroups"] == 1 and partial["totals"]["cashMinor"] == 7000
    assert partial["revision"] == revision
    post("recoverCash", 7000, source="staff", note="Возврат", status=409)
    post("recoverCash", 7000, source="staff", status=422)
    transfer = post("handover", 7000, "staff", target="owner")
    post("handover", 1, "staff", target="owner", status=409)
    assert call("staff")["accounts"][0]["pendingMinor"] == 7000
    post("accept", actor="staff", reference=transfer["id"], status=409)
    post("accept", reference=transfer["id"])
    post("accept", reference=transfer["id"], status=409)
    post("deposit", 5000, bankReference="bank-deposit-1")
    shift = call()["shift"]
    assert shift == dict(openingMinor=0, incomingMinor=7000, outgoingMinor=5000, expectedMinor=2000, since=None)
    post("count", 2000)
    post("count", 1999, status=409)
    post("count", 1999, note="Разница при сверке")
    post("policy", target="cashier")
    post("grant", target="staff")
    cashier = call("staff")
    assert cashier["cashier"] and cashier["canCollect"] and cashier["totals"] is None
    req = post("request", 20000, saleID=OWNER_SALE)
    assert call("staff")["pending"][0]["id"] == req["id"]
    post("collect", 19999, "staff", saleID=OWNER_SALE, reference=req["id"], status=409)
    post("collect", 20000, "staff", saleID=OWNER_SALE, reference=req["id"])
    assert call("staff")["accounts"][0]["balanceMinor"] == 20000
    hand = post("handover", 20000, "staff", target="owner")
    post("accept", reference=hand["id"])
    post("revoke", target="staff")
    assert not call("staff")["cashier"]
    req = post("request", 13000, "staff", saleID=STAFF_SALE)
    post("cancel", reference=req["id"])
    post("bankReceipt", 13000, saleID=STAFF_SALE, note="Платёж 123", bankReference="receipt-123")
    paid = call("owner", "group", GROUP.lower(), "0")
    assert paid["totals"]["paidGroups"] == 1 and paid["totals"]["dueMinor"] == 0
    assert paid["totals"]["bankMinor"] == 23000 and paid["totals"]["cashMinor"] == 22000
    assert len(call("owner", "sale", OWNER_SALE, "0")["sales"]) == 1
    post("refund", 501, saleID=STAFF_SALE, source="bank", note="Частичный возврат")
    invoice = post("invoice", 800, groupID=GROUP, note="Отель, счёт 456")
    post("settle", 300, reference=invoice["id"], source="owner")
    middle = call()
    assert middle["totals"]["payableMinor"] == middle["pending"][0]["amountMinor"] == 500
    post("cancel", reference=invoice["id"], status=409)
    post("settle", 501, reference=invoice["id"], source="bank", status=409)
    post("settle", 500, reference=invoice["id"], source="bank")
    post("expense", 251, groupID=GROUP, source="bank", note="Трансфер")
    post("expense", 1000000, source="bank", note="Превышение остатка", status=409)
    final = call()
    assert final["shift"]["openingMinor"] == 2000 and final["shift"]["expectedMinor"] == 21700
    assert final["totals"]["dueMinor"] == final["totals"]["refundedMinor"] == 501
    assert final["totals"]["payableMinor"] == 0
    assert final["totals"]["expenseMinor"] == final["groups"][0]["expenseMinor"] == 1051
    assert final["totals"]["cashMinor"] + final["totals"]["bankMinor"] == 5000 + 40000 - 501 - 1051
    assert final["revision"] == revision and final["pending"] == []
    assert len(final["entries"]) == counts["committed"]
    assert not call("other", "page", "1")["entries"]
    # An owner can confirm the bank without closing the personal shift.
    def pocket(s, account, currency):
        return next(x for x in s["pockets"] if x["account"] == account and x["currency"] == currency)
    def check(s, account):
        return next(x for x in s["checks"] if x["account"] == account)
    bank = final["totals"]["bankMinor"]
    post("bankCheck", bank, "staff", note="Statement", counts={"USD": bank}, status=409)
    post("bankCheck", bank, counts={"USD": bank}, status=422)
    audit = post("bankCheck", bank, counts={"USD": bank}, note="Confirmed bank")
    call("other", "entries", body=audit)
    snap = call()
    assert snap["entries"][0]["id"] == audit["id"] and snap["shift"] == final["shift"]
    assert check(snap, "bank")["balanced"] and not check(snap, "bank")["dirty"]
    assert not check(snap, "owner")["balanced"] and check(snap, "owner")["dirty"]
    assert all(x["account"] == "staff" for x in call("staff")["checks"])
    assert all(x["bankReference"] is None for x in call("staff")["entries"])

    # The outstanding 501 cents consist of USD 2.01 by bank, SAR 11.25 cash.
    mixed = dict(saleID=STAFF_SALE, currency="SAR", nativeMinor=1125, rateMicros=3750000,
                 bankPartMinor=201, bankReference="Bank-Split.123", note="Split receipt")
    post("collect", 300, **dict(mixed,bankReference="receipt-123"),status=409)
    post("collect", 300, **dict(mixed,bankPartMinor=202),status=409)
    post("collect", 300, **dict(mixed,bankReference=" "),status=422)
    post("collect", 301, **mixed,status=422)
    post("collect", 300, **dict(mixed,rateMicros=-1),status=422)
    post("collect", 300, **dict(mixed,currency="XYZ"),status=422)
    post("collect", 300, **mixed, actor="staff",status=409)
    assert call()["revision"] == revision and call()["totals"]["dueMinor"] == 501
    cmd=post("collect", 300, **mixed)
    revision += 1
    call("other","entries",body=cmd)
    call("owner","entries",body=dict(cmd,bankReference="Bank-Split.124"),status=409)
    after=call()
    assert after["revision"] == revision and after["totals"]["dueMinor"] == 0
    assert [v["kind"] for v in after["entries"][:2]] == ["bankReceipt","collect"]
    assert all(v["splitID"] == cmd["id"] for v in after["entries"][:2])
    assert pocket(after,"owner","SAR")["bookMinor"] == 300
    assert check(after,"bank")["dirty"] and after["recentDays"][0]["receivedMinor"] == 40501
    post("deposit", 100, bankReference="bank-split.123", status=409)
    post("deposit", 100, status=422)
    post("deposit", 21701, bankReference="other-ref", status=409)
    post("expense",100,source="owner",note="cost",currency="SAR",nativeMinor=400,status=409)
    post("count", 22000, note="Missing SAR",status=409)
    post("count", 22000, counts={"USD":21700,"SAR":1124},status=409)
    post("count", 22000, counts={"USD":21700,"SAR":1124},note="Short SAR")
    issue=check(call(),"owner")
    assert not issue["balanced"] and issue["discrepancies"] == [dict(currency="SAR",expectedMinor=1125,actualMinor=1124)]
    ok=post("count",22000,counts={"USD":21700,"SAR":1125})
    call("owner","entries",body=dict(ok,counts={"SAR":1125,"USD":21700}))
    assert check(call(),"owner")["balanced"]
    post("deposit",100,bankReference="FX-1",currency="SAR",nativeMinor=375)
    bank+=201
    post("bankCheck",bank+100,note="Statement 2",counts={"USD":bank,"SAR":375})
    post("refund",100,source="bank",currency="SAR",nativeMinor=375,saleID=STAFF_SALE,note="refund")
    post("policy",target="managers")
    post("collect",100,"staff",saleID=STAFF_SALE,currency="UZS",nativeMinor=1250000,rateMicros=12500000000)
    send=post("handover",60,"staff",currency="UZS",nativeMinor=750000,target="owner")
    post("handover",41,"staff",currency="UZS",nativeMinor=512500,target="owner",status=409)
    post("handover",1,"staff",target="owner",status=409)
    assert pocket(call(),"staff","UZS")["pendingMinor"]==750000
    post("accept",reference=send["id"])
    assert pocket(call(),"owner","UZS")["amountMinor"]==750000
    post("expense",60,source="owner",currency="UZS",nativeMinor=750000,note="Transport",groupID=GROUP)
    assert pocket(call(),"owner","UZS")["amountMinor"]==0
    assert call()["totals"]["paidGroups"]==1
    assert call()["revision"]==revision
    # Check stable pagination when bank checks and receipts are interleaved.
    for i in range(19):
        post("bankCheck",bank,note=f"Check {i}",counts={"USD":bank})
    full=call()["entries"]+call("owner","page","1")["entries"]
    assert len(full)>50 and len({v["id"] for v in full})==len(full)
    assert all(x["kind"]!="bankCheck" for x in call("staff")["entries"])
    # Half-up valuation at entry, no rounding loss on the final outgoing unit.
    post("refund", 3, note="3 cents", source="owner", saleID=OWNER_SALE)
    post("collect", 2, currency="EUR", nativeMinor=5, rateMicros=2000000, saleID=OWNER_SALE, status=422)
    post("collect", 3, currency="EUR", nativeMinor=5, rateMicros=2000000, saleID=OWNER_SALE)
    post("expense", 1, currency="EUR", nativeMinor=2, source="owner", note="First portion")
    post("expense", 2, currency="EUR", nativeMinor=3, source="owner", note="Last portion")
    assert pocket(call(),"owner","EUR")["bookMinor"] == 0
    assert call()["totals"]["dueMinor"] == 0
    assert call()["revision"] == revision
    assert not call("staff").get("recentDays")
    with sqlite3.connect(out / "test.sqlite") as db:
        assert db.execute("PRAGMA foreign_key_check").fetchall() == []
        for table in ("kb_cash_audit","kb_cash_book"):
            for sql in ("DELETE FROM " + table, "UPDATE " + table + " SET org=org"):
                try:
                    db.execute(sql)
                except sqlite3.IntegrityError as error:
                    assert "IMMUTABLE_CASH_" in str(error)
                else:
                    raise AssertionError("Immutable journal changed")
    # An administrator with cashier duty still has the company admin role
    # on the directory endpoint. Finance must describe only cash custody.
    def assign(mask):
        with sqlite3.connect(out / "test.sqlite") as db:
            db.execute("""INSERT INTO kb_team_assignment(org,invitation_id,version,mask,explicit_duties,issuer)
                SELECT org,id,version+1,?,1,'owner' FROM kb_invitation
                WHERE org='agency' AND member='staff' AND revoked IS NULL""", (mask,))
    for mask in (9, 12):
        assign(mask)
        teller = call("staff")
        assert teller["cashier"] and not teller["canRequest"]
        assert not teller["sales"] and not teller["groups"] and not teller["totals"]
        assert not teller.get("sandbox") and call("staff", "revision").get("sandboxRevision") is None
        assert next(m for m in teller["members"] if m["id"] == "staff")["role"] == "viewer"
    assign(4)
    call("staff", status=403)
    call("staff", "revision", status=403)
    assign(2)
    seller = call("staff")
    assert seller["canRequest"] and not seller["cashier"] and not seller["totals"]
    assert call("staff", "revision")["sandboxRevision"] == seller["sandbox"]["revision"]
    print("Finance dispatch passed", counts, "Swift model checked" if models else "")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--backend", type=Path, default=HERE.parents[1])
    parser.add_argument("--swift", type=Path)
    args = parser.parse_args()
    if not __debug__:
        parser.error("Run without -O so Python assertions execute")
    with tempfile.TemporaryDirectory(prefix="finance-tests-") as tmp:
        out = Path(tmp)
        prepare(args.backend / "src", out)
        actors = fixture(args.backend, out)
        exercise(out, actors, schema(args.swift) if args.swift else None)


if __name__ == "__main__":
    main()
