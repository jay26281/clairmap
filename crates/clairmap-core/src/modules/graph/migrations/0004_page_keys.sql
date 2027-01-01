-- 只保存当前非自环边的分组键。方向由端点顺序表达。
CREATE INDEX grf_relation_page_keys ON grf_relation
  (from_entity_id, to_entity_id, relation_type, identity_attributes_json, state)
WHERE deleted=0 AND state<>'rejected' AND from_entity_id<>to_entity_id;
