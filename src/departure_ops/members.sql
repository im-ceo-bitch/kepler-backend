SELECT m.uid AS id,m.role,m.version,m.token,m.cashier,m.guide,m.manager,m.dutyMask,
  coalesce(nullif(trim(p.display_name),''),nullif(trim(p.first_name||' '||p.last_name),''),
    (SELECT email_normalized FROM iumrah_client_account_emails WHERE pilgrim_id=p.id AND verified_at IS NOT NULL LIMIT 1)) AS label
FROM kb_staff_departure a
JOIN kb_staff_member m ON m.org=a.org
JOIN kb_people b ON b.uid=m.uid JOIN pilgrims p ON p.id=b.pid
WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND a.manager=1
ORDER BY m.role='owner' DESC,label,m.uid LIMIT 502
