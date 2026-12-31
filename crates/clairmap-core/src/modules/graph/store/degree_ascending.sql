edges AS MATERIALIZED (
    SELECT r.from_entity_id a,r.to_entity_id b,r.relation_type ty,r.identity_attributes_json identity
    FROM grf_relation r INDEXED BY grf_relation_page_keys
    WHERE r.deleted=0 AND r.state<>'rejected' AND r.from_entity_id<>r.to_entity_id
      AND +r.from_entity_id IN (SELECT id FROM live_nodes)
      AND +r.to_entity_id IN (SELECT id FROM live_nodes)
      AND +r.relation_type IN (SELECT value FROM json_each(?9))
), connected AS MATERIALIZED (
    SELECT a id FROM edges UNION SELECT b FROM edges
), zero_page AS MATERIALIZED (
    SELECT id,0 key FROM chosen
    WHERE id NOT IN (SELECT id FROM connected)
      AND (?6='' OR (?6 NOT IN (SELECT id FROM connected) AND id>?6))
    ORDER BY id LIMIT ?7
), enough AS MATERIALIZED (SELECT count(*)>=?7 yes FROM zero_page),
edge_groups AS MATERIALIZED (
    SELECT CASE WHEN ty IN (SELECT value FROM json_each(?8)) THEN min(a,b) ELSE a END lo,
           CASE WHEN ty IN (SELECT value FROM json_each(?8)) THEN max(a,b) ELSE b END hi
    FROM edges WHERE NOT (SELECT yes FROM enough)
    -- 身份属性靠写入时排过序。
    GROUP BY lo,hi,ty,identity
), incidence AS (
    SELECT lo id FROM edge_groups UNION ALL SELECT hi FROM edge_groups
), tally AS MATERIALIZED (SELECT id,count(*) key FROM incidence GROUP BY id),
anchor AS MATERIALIZED (
    SELECT coalesce((SELECT key FROM tally NOT INDEXED WHERE id=?6 LIMIT 1),0) key
), metric AS NOT MATERIALIZED (
    SELECT id,key FROM zero_page WHERE (SELECT yes FROM enough)
    UNION ALL SELECT id,key FROM tally
    WHERE NOT (SELECT yes FROM enough) AND id IN (SELECT id FROM chosen)
    UNION ALL SELECT id,0 FROM chosen
    WHERE NOT (SELECT yes FROM enough) AND id NOT IN (SELECT id FROM tally)
)
