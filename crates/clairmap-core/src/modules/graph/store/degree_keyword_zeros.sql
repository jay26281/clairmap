-- 只探查有界 ID 前缀。页内每项都确认为零，且游标也在零组时，前缀外的 ID 排不到它们前面。
prefix AS MATERIALIZED (
    SELECT * FROM (SELECT id,0 is_anchor FROM chosen WHERE id>?6 ORDER BY id LIMIT (8*?7))
    UNION ALL SELECT ?6,1 WHERE ?6<>''
), isolated AS MATERIALIZED (
    SELECT p.id,p.is_anchor FROM prefix p
    WHERE NOT EXISTS (
      SELECT 1 FROM grf_relation r INDEXED BY grf_relation_from
      WHERE r.from_entity_id=p.id AND r.deleted=0 AND r.state<>'rejected'
        AND r.from_entity_id<>r.to_entity_id
        AND r.to_entity_id IN (SELECT id FROM live_nodes)
        AND r.relation_type IN (SELECT value FROM json_each(?9))
    ) AND NOT EXISTS (
      SELECT 1 FROM grf_relation r INDEXED BY grf_relation_to
      WHERE r.to_entity_id=p.id AND r.deleted=0 AND r.state<>'rejected'
        AND r.from_entity_id<>r.to_entity_id
        AND r.from_entity_id IN (SELECT id FROM live_nodes)
        AND r.relation_type IN (SELECT value FROM json_each(?9))
    )
), zero_page AS MATERIALIZED (
    SELECT id,0 key FROM isolated WHERE is_anchor=0 AND
        (?6='' OR EXISTS (SELECT 1 FROM isolated WHERE is_anchor=1))
    ORDER BY id LIMIT ?7
)
