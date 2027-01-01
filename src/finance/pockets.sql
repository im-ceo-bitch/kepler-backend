WITH a AS MATERIALIZED (SELECT uid,role FROM kb_fin_permitted WHERE hash=?1 AND device=?2 AND org=?3),
 visible AS MATERIALIZED (
  SELECT p.* FROM kb_pay_pocket p JOIN a ON a.uid=p.account OR a.role='owner' WHERE p.org=?3
 ), accounts(account) AS (
  SELECT uid FROM a UNION SELECT 'bank' FROM a WHERE role='owner' UNION SELECT account FROM visible
 )
SELECT account,currency,units amountMinor,book bookMinor,held pendingMinor,held_book pendingBookMinor FROM visible
UNION ALL SELECT account,'USD',0,0,0,0 FROM accounts k
 WHERE NOT EXISTS(SELECT 1 FROM visible p WHERE p.account=k.account AND p.currency='USD')
ORDER BY account,currency
