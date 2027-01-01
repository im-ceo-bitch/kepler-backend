SELECT created/86400 day,
 sum(iif(witness IS NOT 'iu9' AND kind IN ('collect','bankReceipt'),amount,0)) receivedMinor,
 sum(iif(witness='iu9' AND kind IN ('collect','bankReceipt'),amount,0)) supplierRefundMinor,
 sum(iif(kind='refund',amount,0)) refundedMinor,
 sum(iif(kind IN ('expense','settle'),amount,0)) expenseMinor
 FROM kb_fin_event WHERE org=?3 AND created>=(unixepoch()/86400-29)*86400
 AND kind IN ('collect','bankReceipt','refund','expense','settle')
 AND EXISTS(SELECT 1 FROM kb_fin_permitted WHERE hash=?1 AND device=?2 AND org=?3 AND role='owner')
 GROUP BY day ORDER BY day DESC
