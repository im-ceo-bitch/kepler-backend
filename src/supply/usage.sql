-- No buyer identifiers in the result. Split the paths for independent
-- indexed lookups on the physical resource and on the annual agreement.
SELECT day,sum(physical) physical,sum(allocated) allocated FROM (
 SELECT day,sum(quantity) physical,0 allocated FROM kb_supply_use
  WHERE listing=?1 AND day BETWEEN CAST(?4 AS INTEGER) AND CAST(?5 AS INTEGER) GROUP BY day
 UNION ALL
 SELECT day,0 physical,sum(quantity) allocated FROM kb_supply_use
  WHERE agency=?2 AND contract=?3 AND day BETWEEN CAST(?4 AS INTEGER) AND CAST(?5 AS INTEGER) GROUP BY day
) GROUP BY day
