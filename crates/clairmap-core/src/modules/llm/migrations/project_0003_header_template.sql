-- D117：用户亲自确认的项目映射（S 类）。键是物理单行表头指纹，不保存表头原文、样例值或块 ID。
CREATE TABLE llm_header_template (
  fingerprint BLOB    PRIMARY KEY CHECK (length(fingerprint) = 32),
  mapping     TEXT    NOT NULL,
  created_by  TEXT    NOT NULL,
  created_hlc INTEGER NOT NULL CHECK (created_hlc > 0),
  updated_by  TEXT,
  updated_hlc INTEGER,
  deleted     INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
  CHECK ((updated_by IS NULL) = (updated_hlc IS NULL))
) STRICT, WITHOUT ROWID;

-- 全部使用项目模板的任务没有模型调用记录，也要按解析代次去重。
ALTER TABLE llm_job ADD COLUMN header_generation INTEGER CHECK (header_generation >= 0);
