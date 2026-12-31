-- 仅保存当前候选的短键。标签与规范值在需要文字筛选或排序时读取。
CREATE INDEX ers_entity_page_keys ON ers_entity (entity_type, confidence DESC, id, state)
WHERE id=canonical_id AND deleted=0 AND state<>'rejected';
