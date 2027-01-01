-- 一元 + 保留覆盖索引顺序扫描，避免把两端的 IN 展开为组合查找。
edge_groups AS MATERIALIZED (
    SELECT
      CASE WHEN r.relation_type IN (SELECT value FROM json_each(?8)) THEN min(r.from_entity_id,r.to_entity_id) ELSE r.from_entity_id END a,
      CASE WHEN r.relation_type IN (SELECT value FROM json_each(?8)) THEN max(r.from_entity_id,r.to_entity_id) ELSE r.to_entity_id END b
    FROM grf_relation r INDEXED BY grf_relation_page_keys
    WHERE r.deleted=0 AND r.state<>'rejected' AND r.from_entity_id<>r.to_entity_id
      AND +r.relation_type IN (SELECT value FROM json_each(?9))
      AND ((+r.from_entity_id IN (SELECT id FROM chosen) AND +r.to_entity_id IN (SELECT id FROM live_nodes))
        OR (+r.to_entity_id IN (SELECT id FROM chosen) AND +r.from_entity_id IN (SELECT id FROM live_nodes)))
    -- 身份属性靠写入时排过序。
    GROUP BY a,b,r.relation_type,r.identity_attributes_json
), incidence AS (
    SELECT a id,1 contribution,0 selected FROM edge_groups
    UNION ALL SELECT b,1,0 FROM edge_groups
    UNION ALL SELECT id,0,1 FROM chosen
), metric AS MATERIALIZED (
    SELECT id,sum(contribution) key FROM incidence GROUP BY id HAVING max(selected)=1
), anchor AS MATERIALIZED (SELECT key FROM metric NOT INDEXED WHERE id=?6 LIMIT 1)
