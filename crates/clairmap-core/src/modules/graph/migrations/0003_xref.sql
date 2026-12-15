-- ADR-0054 S3。只创建空表和索引，后台从已有发布补齐画像。
CREATE TABLE grf_xref_profile (
  mention_id TEXT PRIMARY KEY,
  document_id TEXT NOT NULL,
  target_key TEXT,
  scope_key TEXT,
  entity_id TEXT NOT NULL,
  fact TEXT NOT NULL,
  created_by TEXT NOT NULL,
  created_hlc INTEGER NOT NULL CHECK (created_hlc >= 0),
  updated_by TEXT,
  updated_hlc INTEGER CHECK (updated_hlc >= 0),
  deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1))
) STRICT, WITHOUT ROWID;
CREATE INDEX grf_xref_profile_doc ON grf_xref_profile (document_id, mention_id) WHERE deleted=0;
CREATE INDEX grf_xref_profile_target ON grf_xref_profile (target_key, document_id, scope_key, mention_id) WHERE deleted=0;
CREATE INDEX grf_xref_profile_scope ON grf_xref_profile (scope_key, target_key, mention_id) WHERE deleted=0;
CREATE INDEX grf_xref_profile_entity ON grf_xref_profile (entity_id, mention_id) WHERE deleted=0;

CREATE TABLE grf_xref_descriptor (
  mention_id TEXT PRIMARY KEY,
  document_id TEXT NOT NULL,
  target_key TEXT NOT NULL,
  fact TEXT NOT NULL,
  created_by TEXT NOT NULL,
  created_hlc INTEGER NOT NULL CHECK (created_hlc >= 0),
  updated_by TEXT,
  updated_hlc INTEGER CHECK (updated_hlc >= 0),
  deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1))
) STRICT, WITHOUT ROWID;
CREATE INDEX grf_xref_descriptor_doc ON grf_xref_descriptor (document_id, mention_id) WHERE deleted=0;
CREATE INDEX grf_xref_descriptor_target ON grf_xref_descriptor (target_key, mention_id) WHERE deleted=0;

-- 关系墓碑保留桶归属，历史查询仍能分辨依据。桶版本随输入变更推进。
CREATE TABLE grf_xref_edge (
  relation_id TEXT PRIMARY KEY,
  bucket_key TEXT NOT NULL,
  from_entity_id TEXT NOT NULL,
  to_entity_id TEXT NOT NULL,
  confidence REAL NOT NULL,
  candidate TEXT,
  created_by TEXT NOT NULL,
  created_hlc INTEGER NOT NULL CHECK (created_hlc >= 0),
  updated_by TEXT,
  updated_hlc INTEGER CHECK (updated_hlc >= 0),
  deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1))
) STRICT, WITHOUT ROWID;
CREATE INDEX grf_xref_edge_bucket ON grf_xref_edge (bucket_key, relation_id) WHERE candidate IS NOT NULL;
CREATE INDEX grf_xref_edge_pair ON grf_xref_edge (from_entity_id, to_entity_id, confidence DESC, relation_id)
  WHERE candidate IS NOT NULL;

CREATE TABLE grf_xref_bucket (
  bucket_key TEXT PRIMARY KEY,
  pending_revision INTEGER NOT NULL,
  published_revision INTEGER NOT NULL DEFAULT 0,
  pending INTEGER NOT NULL DEFAULT 1 CHECK (pending IN (0, 1)),
  diagnostics TEXT NOT NULL DEFAULT '{}'
) STRICT, WITHOUT ROWID;
CREATE INDEX grf_xref_bucket_due ON grf_xref_bucket (bucket_key) WHERE pending=1;
