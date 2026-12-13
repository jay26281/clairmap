-- 旧失败目标没有记录具体原因，按内部错误呈现，最近一次尝试仍可由作业记录读取。
ALTER TABLE sch_doc_state ADD COLUMN failure_reason TEXT
  CHECK (failure_reason IN ('source_unavailable', 'ir_unreadable', 'target_too_large', 'integrity', 'internal'));
UPDATE sch_doc_state SET failure_reason = 'internal' WHERE status = 'failed';
