"""Local D1 batch emulation. Only synthetic fixtures from the test process."""
import json
import sqlite3
import sys

db = sqlite3.connect("test.sqlite")
db.execute("PRAGMA foreign_keys=ON")
db.row_factory = sqlite3.Row
with db:
    db.execute("BEGIN")
    batch = [
        [dict(row) for row in db.execute(sql, args)]
        for sql, args in json.load(sys.stdin)
    ]
print(json.dumps(batch))
