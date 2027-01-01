edge_groups AS MATERIALIZED (
    SELECT
      CASE WHEN r.relation_type IN (SELECT value FROM json_each(?8)) THEN min(r.from_entity_id,r.to_entity_id) ELSE r.from_entity_id END a,
      CASE WHEN r.relation_type IN (SELECT value FROM json_each(?8)) THEN max(r.from_entity_id,r.to_entity_id) ELSE r.to_entity_id END b
    FROM grf_relation r INDEXED BY grf_relation_page_keys
    WHERE r.deleted=0 AND r.state<>'rejected' AND r.from_entity_id<>r.to_entity_id
      AND +r.from_entity_id IN (SELECT id FROM live_nodes)
      AND +r.to_entity_id IN (SELECT id FROM live_nodes)
      AND +r.relation_type IN (SELECT value FROM json_each(?9))
    -- 身份属性靠写入时排过序。
    GROUP BY a,b,r.relation_type,r.identity_attributes_json
), incidence AS (
    SELECT a id FROM edge_groups
    UNION ALL SELECT b FROM edge_groups
), tally AS MATERIALIZED (
    SELECT id,count(*) key FROM incidence GROUP BY id
), anchor AS MATERIALIZED (
    SELECT coalesce((SELECT key FROM tally NOT INDEXED WHERE id=?6 LIMIT 1),0) key
), positive_page AS MATERIALIZED (
    SELECT id,key FROM tally
    WHERE (?6='' OR key<(SELECT key FROM anchor) OR (key=(SELECT key FROM anchor) AND id>?6))
    ORDER BY key DESC,id LIMIT ?7
), metric AS NOT MATERIALIZED (
    SELECT id,key FROM positive_page
    UNION ALL SELECT id,0 FROM live_nodes
    WHERE (SELECT count(*) FROM positive_page) < ?7 AND id NOT IN (SELECT id FROM tally)
)
