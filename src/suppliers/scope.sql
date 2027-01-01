SELECT a.uid,a.role,a.org,h.* FROM kb_staff_supplier a JOIN kb_supplier_head h ON a.org IN (h.supplier,h.agency)
 WHERE a.hash=?1 AND a.device=?2 AND a.org=?3 AND h.agreement=?4
