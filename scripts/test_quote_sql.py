#!/usr/bin/env python3
"""Exact source SQL; transactional and cross-connection write-race test."""
import json,sqlite3,tempfile,threading,unittest
from pathlib import Path
from test_migration_sql import sql
Q=sql('quote_gateway_http.rs')
class QuoteSql(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory();self.addCleanup(self.tmp.cleanup)
        self.file=Path(self.tmp.name)/'d1.sqlite'
        self.db=sqlite3.connect(self.file);self.addCleanup(self.db.close)
        self.db.execute('CREATE TABLE pilgrim_trips(id TEXT PRIMARY KEY, booking_id TEXT UNIQUE, pricing_snapshot_json TEXT, updated_at TEXT)')
        self.db.execute(Q['SCHEMA']);self.db.execute(Q['INDEX']);self.db.commit()
    def add(self,id='booking',price='{}'):
        self.db.execute('INSERT INTO pilgrim_trips VALUES(?,?,?,?)',(id,id,price,'old'));self.db.commit()
    @staticmethod
    def commit(db,id='booking',qid='q1',cost=100):
        value=json.dumps({'quoteId':qid,'totals':{'supplierCostUsd':cost}})
        with db:
            db.execute('BEGIN IMMEDIATE')
            db.execute(Q['QUEUE'],(id,qid,'v1',value,'now'))
            db.execute(Q['ATTACH'],(id,qid,'now'))
            db.execute(Q['CLEAR'],(id,qid))
    def report(self,id='booking'):
        return self.db.execute('SELECT pricing_snapshot_json FROM pilgrim_trips WHERE booking_id=?',(id,)).fetchone()[0]
    def test_immutable(self):
        self.add();self.commit(self.db);self.commit(self.db,cost=1);self.commit(self.db,qid='other')
        self.assertEqual(json.loads(self.report())['totals']['supplierCostUsd'],100)
        self.assertEqual(self.db.execute('SELECT COUNT(*) FROM pending_package_pricing_reports').fetchone()[0],0)
    def test_pending_then_mirror_created(self):
        self.commit(self.db);self.commit(self.db,qid='other')
        self.assertEqual(self.db.execute('SELECT quote_id FROM pending_package_pricing_reports').fetchone()[0],'q1')
        self.add();self.commit(self.db,qid='other');self.assertEqual(self.report(),'{}')
        self.commit(self.db,cost=1);self.assertEqual(json.loads(self.report())['totals']['supplierCostUsd'],100)
    def test_rollback(self):
        self.add();self.db.execute('CREATE TRIGGER fail BEFORE UPDATE ON pilgrim_trips BEGIN SELECT RAISE(ABORT, "test"); END;')
        with self.assertRaises(sqlite3.IntegrityError):self.commit(self.db)
        self.assertEqual(self.report(),'{}');self.assertEqual(self.db.execute('SELECT COUNT(*) FROM pending_package_pricing_reports').fetchone()[0],0)
    def test_invalid_legacy_report_is_not_overwritten(self):
        self.add(price='legacy-non-json');self.commit(self.db)
        self.assertEqual(self.report(),'legacy-non-json')
    def test_two_concurrent_proofs(self):
        self.add();barrier=threading.Barrier(2);errors=[]
        def write(q):
            try:
                with sqlite3.connect(self.file,timeout=15) as db:
                    barrier.wait(timeout=5);self.commit(db,qid=q)
            except Exception as e:errors.append(e)
        threads=[threading.Thread(target=write,args=(q,)) for q in ['first','second']]
        for t in threads:t.start()
        for t in threads:t.join(20)
        self.assertFalse(errors);self.assertFalse(any(t.is_alive() for t in threads))
        winner=json.loads(self.report())['quoteId'];self.assertIn(winner,['first','second'])
        self.commit(self.db,qid='third')
        self.assertEqual(json.loads(self.report())['quoteId'],winner)
if __name__=='__main__':unittest.main()
