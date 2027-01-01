SELECT r.account,r.changed,r.note,r.balanced,r.dirty,r.actual-r.expected differenceMinor,r.differences discrepancies
 FROM kb_cash_latest r JOIN kb_fin_permitted a ON a.org=r.org AND (a.role='owner' OR a.uid=r.account)
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND (r.account IN (a.uid,'bank') OR EXISTS(
  SELECT 1 FROM kb_fin_movement m WHERE m.org=r.org AND m.account=r.account)) ORDER BY r.account
