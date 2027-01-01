SELECT uid,org,role,owner,id,actor,group_id,group_revision,party,unit_minor,start_day,deadline_day,revision,
 total,reductionMinor,paid,request_id,requested,legacy,phase,currency,now,receipts,data,canCreate,canRefresh,
 EXISTS(SELECT 1 FROM kb_collection_unresolved u WHERE u.org=?3 AND u.sale=?4) blocked
 FROM kb_collection_permitted WHERE hash=?1 AND device=?2 AND org=?3 AND id=?4
