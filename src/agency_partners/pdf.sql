SELECT c.document FROM kb_partner_editor a
 JOIN kb_partner_contract c ON a.org=c.org
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND c.partner=?4 AND c.id=?5
