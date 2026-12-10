-- D165：只增加结构，不扫描旧行。生命周期与回收是本机事实；子件抑制是可同步的事实。
CREATE TABLE ing_doc_lifecycle (
  document_id TEXT PRIMARY KEY,
  visibility  TEXT NOT NULL CHECK (visibility IN ('current', 'history', 'deleted')),
  epoch_hlc   INTEGER NOT NULL CHECK (epoch_hlc > 0),
  epoch_by    TEXT NOT NULL
) STRICT, WITHOUT ROWID;

CREATE TABLE ing_gc_pending (
  object_id      TEXT PRIMARY KEY,
  document_id    TEXT NOT NULL,
  epoch_hlc      INTEGER NOT NULL CHECK (epoch_hlc > 0),
  epoch_by       TEXT NOT NULL,
  phase          TEXT NOT NULL CHECK (phase IN ('queued', 'unlink_pending')),
  op_id          TEXT,
  attempts       INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
  retry_after_ms INTEGER NOT NULL DEFAULT 0 CHECK (retry_after_ms >= 0),
  CHECK (phase != 'unlink_pending' OR op_id IS NOT NULL)
) STRICT, WITHOUT ROWID;
CREATE INDEX ing_gc_pending_due ON ing_gc_pending(retry_after_ms, object_id);

-- edge_id 由边类型、无损成员名/流名与同名序号确定；成员可复用已有稳定 ID。备用数据流的旧出处 ID 含批次，不能直接复用。
-- 不用批次或批内 ordinal 当边键。另带子件内容身份：同名位置换了字节，不因此抑制新内容。
CREATE TABLE ing_child_suppression (
  parent_document_id TEXT NOT NULL,
  relation           TEXT NOT NULL,
  edge_id            TEXT NOT NULL,
  child_document_id  TEXT NOT NULL,
  created_by         TEXT NOT NULL,
  created_hlc        INTEGER NOT NULL CHECK (created_hlc > 0),
  updated_by         TEXT,
  updated_hlc        INTEGER,
  deleted            INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
  PRIMARY KEY (parent_document_id, relation, edge_id, child_document_id),
  CHECK ((updated_by IS NULL) = (updated_hlc IS NULL))
) STRICT, WITHOUT ROWID;
