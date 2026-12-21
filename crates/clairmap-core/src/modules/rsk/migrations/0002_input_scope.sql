-- 可重建的资料反查。只存实体 ID、项目 HMAC 或固定种类。
CREATE TABLE rsk_input_scope (
  document_id TEXT NOT NULL,
  scope_key TEXT NOT NULL,
  PRIMARY KEY (document_id, scope_key)
) STRICT, WITHOUT ROWID;
CREATE INDEX rsk_input_scope_key ON rsk_input_scope(scope_key, document_id);
CREATE TABLE rsk_exclusion_scope (
  scope_key TEXT NOT NULL,
  subject_kind TEXT NOT NULL,
  subject_id TEXT NOT NULL,
  reason TEXT NOT NULL,
  count INTEGER NOT NULL,
  PRIMARY KEY (scope_key, subject_kind, subject_id, reason)
) STRICT, WITHOUT ROWID;
CREATE INDEX rsk_exclusion_subject ON rsk_exclusion_scope(subject_kind, subject_id, reason, count);
CREATE INDEX rsk_finding_statistics ON rsk_finding(finding_type,severity,band,display_state,accepted_until)
  WHERE deleted=0 AND id=canonical_id;
CREATE INDEX rsk_finding_fingerprint ON rsk_finding(fingerprint,id) WHERE active=1 AND id=canonical_id;
ALTER TABLE rsk_doc_profile ADD COLUMN indexed INTEGER NOT NULL DEFAULT 0 CHECK (indexed IN (0, 1));
CREATE INDEX rsk_doc_profile_indexed ON rsk_doc_profile(document_id) WHERE indexed=1;
ALTER TABLE rsk_doc_profile ADD COLUMN pii_summary TEXT;
CREATE INDEX rsk_doc_profile_pii ON rsk_doc_profile(document_id) WHERE pii_summary IS NOT NULL;
ALTER TABLE rsk_value_ref ADD COLUMN high_confidence INTEGER NOT NULL DEFAULT 0 CHECK (high_confidence IN (0, 1));
ALTER TABLE rsk_value_ref ADD COLUMN indexed INTEGER NOT NULL DEFAULT 0 CHECK (indexed IN (0, 1));
ALTER TABLE rsk_state ADD COLUMN pii_values INTEGER NOT NULL DEFAULT 0;
ALTER TABLE rsk_state ADD COLUMN pii_sensitive INTEGER NOT NULL DEFAULT 0;
ALTER TABLE rsk_state ADD COLUMN pii_high INTEGER NOT NULL DEFAULT 0;
ALTER TABLE rsk_state ADD COLUMN pii_triples INTEGER NOT NULL DEFAULT 0;
ALTER TABLE rsk_state ADD COLUMN pii_rule_documents INTEGER NOT NULL DEFAULT 0;
