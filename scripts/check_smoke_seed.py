#!/usr/bin/env python3
"""Verify the exact synthetic SQL files used by the HTTP smoke test, offline."""
import json
import sqlite3
import tempfile
from pathlib import Path
from smoke_identity import build_seed, FIX

with tempfile.TemporaryDirectory(prefix='kepler-seed-check-') as directory:
    directory = Path(directory)
    build_seed(directory, json.loads((FIX / 'flight-parity.json').read_text()))
    for name, required in [('hotels', ['pilgrims', 'iumrah_accounts', 'iumrah_account_sessions', 'curated_flight_offers', 'hotels', 'flight_calendar_fares']), ('bookings', ['staff_recovery_state'])]:
        with sqlite3.connect(':memory:') as db:
            db.execute('PRAGMA foreign_keys=ON')
            db.executescript((directory / f'{name}.sql').read_text())
            assert db.execute('PRAGMA foreign_key_check').fetchall() == [], name
            for table in required:
                assert db.execute(f'SELECT COUNT(*) FROM {table}').fetchone()[0] > 0, table
            assert db.execute('PRAGMA integrity_check').fetchone() == ('ok',), name
        print(f'PASS: {name} exact smoke-test SQL seed, foreign keys and required data')
