WITH sums AS (
 SELECT coalesce(sum(CASE WHEN kind='opening' THEN amount END),0) openingMinor,
 coalesce(sum(CASE WHEN witness IS NOT 'iu9' AND kind IN ('collect','bankReceipt') THEN amount END),0) receivedMinor,
 coalesce(sum(CASE WHEN kind='refund' THEN amount END),0) refundedMinor,
 coalesce(sum(CASE WHEN kind IN ('settle','expense') THEN amount WHEN witness='iu9' THEN -amount END),0) expenseMinor,
 coalesce(sum(CASE WHEN witness IS NOT 'iu9' AND kind IN ('collect','bankReceipt') AND created>=unixepoch()-86400 THEN amount END),0) dayMinor,
 coalesce(sum(CASE WHEN witness IS NOT 'iu9' AND kind IN ('collect','bankReceipt') AND created>=unixepoch()-604800 THEN amount END),0) weekMinor,
 coalesce(sum(CASE WHEN witness IS NOT 'iu9' AND kind IN ('collect','bankReceipt') AND created>=unixepoch()-2592000 THEN amount END),0) monthMinor
 FROM kb_fin_event WHERE org=?3
)
SELECT sums.*,coalesce((SELECT sum(remaining) FROM kb_fin_pending WHERE org=?3 AND kind='invoice'),0)
  +coalesce((SELECT sum(outstanding) FROM kb_pay_departure WHERE org=?3),0) payableMinor
 FROM sums WHERE EXISTS(SELECT 1 FROM kb_fin_permitted WHERE hash=?1 AND device=?2 AND org=?3 AND role='owner')
