, tasks AS MATERIALIZED (
 SELECT json_extract(j.value,'$.component') AS kind,json_extract(j.value,'$.groupID') AS team,
        json_extract(j.value,'$.status') AS status,m.uid AS assignee
 FROM kb_departure_ops b,json_each(b.payload,'$.tasks') j
 LEFT JOIN kb_departure_member m ON m.org=b.org AND m.uid=json_extract(j.value,'$.assigneeID')
   AND m.token=json_extract(j.value,'$.memberToken')
 WHERE b.org=?3 AND b.departure=?4
), required(kind) AS (
 SELECT j.value FROM a,json_each('["flight","hotel","transfer","visa","meal","ziyarat"]') j
 WHERE (j.value<>'meal' OR a.meals=1) AND (j.value<>'ziyarat' OR a.ziyarat=1)
), occupied AS MATERIALIZED (
 SELECT g.group_id,g.binding,g.details
 FROM kb_journey_schedule g WHERE g.org=?3 AND g.departure=?4 AND g.assigned>0
), roster AS (
 SELECT count(*) AS travelers,coalesce(sum(r.verified),0) AS verified,
   count(r.group_id) AS assigned,coalesce(sum(r.attendance='present'),0) AS present,
   count(r.issue) AS issues
 FROM kb_journey_roster r WHERE r.org=?3 AND r.departure=?4
), docs AS (
 SELECT count(*) FILTER (WHERE d.kind='ticket') AS tickets,
   count(*) FILTER (WHERE d.kind='voucher') AS vouchers,
   count(*) FILTER (WHERE d.kind='visa') AS visas
 FROM kb_active_sale s JOIN kb_fulfillment_document d ON d.org=s.org AND d.sale=s.id AND d.departure=s.group_id
 WHERE s.org=?3 AND s.group_id=?4 AND s.state='reserved'
), sales AS MATERIALIZED (
 SELECT id,paid,total,party FROM kb_collection_balance WHERE org=?3 AND group_id=?4
), cash_checks AS MATERIALIZED (
 SELECT account FROM kb_pay_open_checks WHERE org=?3 AND departure=?4
), supplier AS MATERIALIZED (
 SELECT cost+fees-refunds AS net,openCount,outstanding FROM kb_pay_departure WHERE org=?3 AND departure=?4
), pending AS MATERIALIZED (
 SELECT id,kind,note,remaining,seq FROM kb_fin_pending
 WHERE org=?3 AND ((group_id=?4 AND kind IN ('request','invoice')) OR
  (kind='handover' AND source IN (SELECT account FROM cash_checks)))
), order_log AS (
 SELECT * FROM kb_close_event WHERE org=?3 AND departure=?4
 AND (action IN ('gather','depart','return') OR (SELECT owner FROM a)=1)
 ORDER BY revision DESC LIMIT 60
)
SELECT a.*,roster.*,docs.*,
 EXISTS(SELECT 1 FROM kb_supply_order q WHERE q.agency=?3 AND q.departure=?4
   AND q.status IN ('held','requested','quoted','pending','cancelPending'))
   OR (a.phase='returned' AND EXISTS(SELECT 1 FROM supplier WHERE openCount>0 OR outstanding<>0)) AS openOrders,
 EXISTS(SELECT 1 FROM kb_active_sale s JOIN kb_collection_unresolved c ON c.org=s.org AND c.sale=s.id
   WHERE s.org=?3 AND s.group_id=?4) AS openPayments,
 (SELECT coalesce(sum(party),0) FROM sales) AS people,
 (SELECT count(*) FROM tasks WHERE status IS NOT 'done' AND (kind<>'cash' OR a.mode IN ('hybrid','iumrah') OR a.phase IN ('returned','closed'))) AS openTasks,
 (SELECT count(*) FROM tasks WHERE assignee IS NULL) AS unassigned,
 (SELECT count(*) FROM occupied) AS groups,
 (SELECT json_group_array(json_object('id',group_id,'details',details)) FROM occupied WHERE details IS NOT NULL) AS meetings,
 (SELECT count(*) FROM occupied WHERE binding IS NULL) AS missingGuide,
 EXISTS(SELECT 1 FROM occupied g,required r WHERE NOT EXISTS(
     SELECT 1 FROM tasks t WHERE t.kind=r.kind AND (t.team IS NULL OR t.team=g.group_id))) AS missingService,
 (SELECT json_group_array(json_object('id',id,'action',
   iif(action='reopen' AND phase='planned','regroup',action),'actorID',actor,'note',note,
   'created',created,'amountMinor',amount,'paidMinor',paid,'expenseMinor',expense,'profitMinor',profit,
   'reference',reference)) FROM order_log) AS history,
 (SELECT fingerprint FROM kb_close_event WHERE org=?3 AND departure=?4 AND id=?5 AND actor=a.uid
    AND (a.owner=1 OR action IN ('gather','depart','return'))) AS prior,
 CASE WHEN a.owner=1 THEN (
 SELECT json_patch(json_object('currency','USD','sales',count(*),
  'saleIDs',json((SELECT json_group_array(id) FROM (SELECT id FROM sales ORDER BY id LIMIT 1000))),
  'paidSales',count(*) FILTER (WHERE total=paid),
  'totalMinor',coalesce(sum(total),0),'paidMinor',coalesce(sum(paid),0),
  'dueMinor',coalesce(sum(max(total-paid,0)),0),
  'refundedMinor',(SELECT coalesce(sum(amount),0) FROM kb_fin_event
     WHERE org=?3 AND group_id=?4 AND kind='refund'),
  'expenseMinor',(SELECT coalesce(sum(amount),0) FROM kb_fin_event
     WHERE org=?3 AND group_id=?4 AND kind IN ('expense','settle'))+coalesce((SELECT net FROM supplier),0),
  'payableMinor',(SELECT coalesce(sum(remaining),0) FROM pending WHERE kind='invoice')
    +coalesce((SELECT outstanding FROM supplier),0),
  'openInvoices',(SELECT count(*) FROM pending WHERE kind='invoice'),
  'pendingCash',iif(a.phase='closed',0,(SELECT count(*) FROM pending WHERE kind IN ('request','handover'))),
  'uncounted',iif(a.phase='closed',0,(SELECT count(*) FROM cash_checks))
  ),json_object('review',EXISTS(SELECT 1 FROM sales x LEFT JOIN kb_sale_portal_state p ON p.org=?3 AND p.sale=x.id
     WHERE p.ready IS NOT 1 OR p.reconciled IS NOT 1),
  'reconcile',EXISTS(SELECT 1 FROM sales WHERE paid<0 OR paid>total)
     OR coalesce(sum(paid),0)<>(SELECT coalesce(sum(iif(kind='refund',-amount,amount)),0)
       FROM kb_fin_event WHERE org=?3 AND group_id=?4 AND kind IN ('collect','bankReceipt','refund')),
  'invoices',json((SELECT json_group_array(json_object('id',id,'note',note,'remainingMinor',remaining))
     FROM (SELECT * FROM pending WHERE kind='invoice' ORDER BY seq LIMIT 1000))),
  'debts',json((SELECT json_group_array(json_object('saleID',id,'dueMinor',total-paid))
     FROM (SELECT * FROM sales WHERE total>paid ORDER BY id LIMIT 1000))),
  'issues',json((SELECT json_group_array(json_object('id',id,'kind',action,'note',note,'amountMinor',amount,
    'saleID',reference,'created',created)) FROM (SELECT * FROM kb_close_issue WHERE org=?3 AND departure=?4
     ORDER BY revision LIMIT 1000)))
 )) FROM sales
 ) END AS financial
FROM a CROSS JOIN roster CROSS JOIN docs
