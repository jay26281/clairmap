-- 保留旧发现、证据和处置。等旧资料的摘要回填或撤下后，再按新计数复核。
ALTER TABLE rsk_state ADD COLUMN project_pii_recheck INTEGER NOT NULL DEFAULT 0
  CHECK (project_pii_recheck IN (0, 1));
CREATE INDEX rsk_doc_profile_unindexed ON rsk_doc_profile(document_id) WHERE indexed=0;
CREATE INDEX rsk_value_ref_unindexed ON rsk_value_ref(document_id) WHERE indexed=0;
UPDATE rsk_state SET project_pii_recheck=1 WHERE key='project' AND (
  EXISTS(SELECT 1 FROM rsk_doc_profile WHERE indexed=0)
  OR EXISTS(SELECT 1 FROM rsk_value_ref WHERE indexed=0)
  OR (pii_values=0 AND EXISTS(
    SELECT 1 FROM rsk_finding
    WHERE finding_type='bulk_pii_exposure' AND anchor_kind='project' AND id=canonical_id AND active=1
  ))
);
