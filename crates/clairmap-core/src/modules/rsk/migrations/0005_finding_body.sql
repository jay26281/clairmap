-- 分开明细与经常更新的状态列，旧记录的明细由下次重算随记录发布。
CREATE TABLE rsk_finding_body (
  finding_id TEXT PRIMARY KEY,
  payload TEXT NOT NULL,
  created_by TEXT NOT NULL,
  created_hlc INTEGER NOT NULL,
  updated_by TEXT,
  updated_hlc INTEGER,
  deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1))
) STRICT, WITHOUT ROWID;
