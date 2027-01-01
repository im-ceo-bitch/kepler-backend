SELECT m.uid id,m.role,m.cashier,
 CASE WHEN a.role='owner' OR m.uid=a.uid THEN coalesce(
  (SELECT email_normalized FROM iumrah_client_account_emails WHERE pilgrim_id=p.pid AND verified_at IS NOT NULL LIMIT 1),m.uid)
 ELSE (CASE m.role WHEN 'owner' THEN 'Владелец' ELSE 'Кассир' END)||' · '||substr(m.uid,-6) END label
FROM kb_fin_permitted a JOIN kb_fin_permitted_members m ON a.org=m.org JOIN kb_people p ON p.uid=m.uid
WHERE a.hash=?1 AND a.device=?2 AND a.org=?3
 AND (a.role='owner' OR m.role='owner' OR m.cashier=1 OR a.uid=m.uid)
ORDER BY m.role='owner' DESC,label,m.uid
