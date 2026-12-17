-- 标记和资料范围筛选只读取仍有效的出处，索引覆盖资料与发现的关联。
DROP INDEX rsk_finding_evidence_document;
CREATE INDEX rsk_finding_evidence_document ON rsk_finding_evidence(document_id, finding_id) WHERE deleted=0;
