-- 记录准备阶段发现的一个上游阻塞资料；待办戳、图谱代次和规则指纹限定提示的有效范围。
ALTER TABLE rsk_pending ADD COLUMN upstream_wait TEXT
  CHECK (upstream_wait IS NULL OR json_valid(upstream_wait));
CREATE INDEX rsk_pending_upstream_wait ON rsk_pending(scope_id)
  WHERE kind='document' AND error_class IS NULL AND upstream_wait IS NOT NULL;
