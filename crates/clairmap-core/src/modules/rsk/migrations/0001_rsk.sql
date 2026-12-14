-- ADR-0053：风险派生数据只保存引用与固定结构，迁移不扫描图谱。
CREATE TABLE rsk_finding (
  id TEXT PRIMARY KEY,
  canonical_id TEXT NOT NULL,
  anchor_kind TEXT NOT NULL,
  anchor_key TEXT NOT NULL,
  finding_type TEXT NOT NULL,
  rule TEXT NOT NULL,
  severity INTEGER NOT NULL,
  score REAL NOT NULL,
  band TEXT NOT NULL,
  display_state TEXT NOT NULL,
  accepted_until TEXT,
  active INTEGER NOT NULL CHECK (active IN (0, 1)),
  model_only INTEGER NOT NULL CHECK (model_only IN (0, 1)),
  fingerprint TEXT NOT NULL,
  payload TEXT NOT NULL,
  last_seen INTEGER NOT NULL,
  created_by TEXT NOT NULL,
  created_hlc INTEGER NOT NULL,
  updated_by TEXT,
  updated_hlc INTEGER,
  deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1))
) STRICT, WITHOUT ROWID;
CREATE INDEX rsk_finding_canonical ON rsk_finding(canonical_id, id);
CREATE INDEX rsk_finding_anchor ON rsk_finding(anchor_kind, anchor_key, id);
CREATE INDEX rsk_finding_type ON rsk_finding(finding_type, id);
CREATE INDEX rsk_finding_band ON rsk_finding(band, id);
CREATE INDEX rsk_finding_display ON rsk_finding(display_state, severity DESC, score DESC, id DESC);
CREATE INDEX rsk_finding_severity ON rsk_finding(severity DESC, score DESC, id DESC) WHERE id=canonical_id;
CREATE INDEX rsk_finding_score ON rsk_finding(score DESC, severity DESC, id DESC) WHERE id=canonical_id;
CREATE INDEX rsk_finding_recent ON rsk_finding(last_seen DESC, id DESC) WHERE id=canonical_id;

CREATE TABLE rsk_finding_evidence (
  finding_id TEXT NOT NULL,
  reference_key TEXT NOT NULL,
  document_id TEXT,
  payload TEXT NOT NULL,
  last_seen INTEGER NOT NULL,
  created_by TEXT NOT NULL,
  created_hlc INTEGER NOT NULL,
  updated_by TEXT,
  updated_hlc INTEGER,
  deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
  PRIMARY KEY (finding_id, reference_key)
) STRICT, WITHOUT ROWID;
CREATE INDEX rsk_finding_evidence_document ON rsk_finding_evidence(document_id, finding_id);

CREATE TABLE rsk_finding_subject (
  finding_id TEXT NOT NULL,
  entity_id TEXT NOT NULL,
  role TEXT NOT NULL,
  client_asset INTEGER NOT NULL CHECK (client_asset IN (0, 1)),
  created_by TEXT NOT NULL,
  created_hlc INTEGER NOT NULL,
  updated_by TEXT,
  updated_hlc INTEGER,
  deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
  PRIMARY KEY (finding_id, entity_id, role)
) STRICT, WITHOUT ROWID;
CREATE INDEX rsk_finding_subject_entity ON rsk_finding_subject(entity_id, finding_id);

CREATE TABLE rsk_doc_profile (
  document_id TEXT PRIMARY KEY,
  input_revision TEXT NOT NULL,
  counters TEXT NOT NULL,
  exclusions TEXT NOT NULL
) STRICT, WITHOUT ROWID;

CREATE TABLE rsk_value_ref (
  entity_id TEXT NOT NULL,
  document_id TEXT NOT NULL,
  category TEXT NOT NULL,
  PRIMARY KEY (entity_id, document_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX rsk_value_ref_document ON rsk_value_ref(document_id, entity_id);

CREATE TABLE rsk_decision (
  id TEXT PRIMARY KEY,
  finding_id TEXT NOT NULL,
  client_id TEXT NOT NULL,
  seq INTEGER NOT NULL CHECK (seq BETWEEN 1 AND 9007199254740991),
  hlc INTEGER NOT NULL CHECK (hlc >= 0),
  envelope TEXT NOT NULL,
  UNIQUE (client_id, seq)
) STRICT, WITHOUT ROWID;
CREATE INDEX rsk_decision_finding ON rsk_decision(finding_id, hlc, client_id, seq);

CREATE TABLE rsk_pending (
  kind TEXT NOT NULL CHECK (kind IN ('document', 'entity')),
  scope_id TEXT NOT NULL,
  reason TEXT NOT NULL,
  queued_hlc INTEGER NOT NULL,
  error_class TEXT,
  PRIMARY KEY (kind, scope_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX rsk_pending_order ON rsk_pending(error_class, queued_hlc, kind, scope_id);

CREATE TABLE rsk_state (
  key TEXT PRIMARY KEY CHECK (key = 'project'),
  fingerprint TEXT,
  target_fingerprint TEXT,
  mode TEXT,
  generation INTEGER NOT NULL DEFAULT 0,
  graph_generation INTEGER,
  target_graph_generation INTEGER,
  exclusions TEXT NOT NULL DEFAULT '{}',
  entity_exclusions TEXT NOT NULL DEFAULT '{}',
  project_pii INTEGER NOT NULL DEFAULT 0
) STRICT, WITHOUT ROWID;
INSERT INTO rsk_state(key) VALUES ('project');
