CREATE TABLE cls_human (
  document_id TEXT NOT NULL,
  slot TEXT NOT NULL,
  value TEXT NOT NULL,
  basis TEXT NOT NULL,
  value_id TEXT NOT NULL,
  created_by TEXT NOT NULL,
  created_hlc INTEGER NOT NULL,
  updated_by TEXT,
  updated_hlc INTEGER,
  deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
  PRIMARY KEY (document_id, slot)
) STRICT, WITHOUT ROWID;

CREATE TABLE cls_batch (
  batch_id TEXT PRIMARY KEY,
  category TEXT,
  tags_json TEXT NOT NULL,
  created_by TEXT NOT NULL,
  created_hlc INTEGER NOT NULL,
  updated_by TEXT,
  updated_hlc INTEGER,
  deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1))
) STRICT, WITHOUT ROWID;

CREATE TABLE cls_rule (
  document_id TEXT PRIMARY KEY,
  category TEXT,
  category_basis TEXT,
  sensitivity TEXT,
  sensitivity_basis TEXT
) STRICT, WITHOUT ROWID;
