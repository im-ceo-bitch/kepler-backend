SELECT org,sale,slot FROM (
 SELECT org,sale,slot FROM kb_scan_lease WHERE expires<=unixepoch() ORDER BY expires LIMIT 16
)
UNION ALL
SELECT org,sale,slot FROM (
 SELECT org,sale,slot FROM kb_scan_presence WHERE expires IS NULL
 AND (jpeg=1 OR latest IS NOT NULL) LIMIT 4
)
