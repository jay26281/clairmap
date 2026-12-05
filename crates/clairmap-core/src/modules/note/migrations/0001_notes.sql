-- 随手记（nte 模块，project.db，ADR-0032）：笔记与它的版本。两张表都是 S 类（可同步事实，带五列元数据）。
-- 笔记的内容是一个文档（ing 模块的 ing_document，UTF-8 文本，出处 method=note）；这里只记“有这么一条笔记”与它的各个版本。
-- 本模块的表不引用 ing_ 的表（ARC-005）：document_id、provenance_id 是文本 ID，一致性由应用层经 ingest 的公开接口保证。
-- 没有自增整数与单列整数主键；稳定的笔记 ID 不存可变的“当前版本号”，当前版本是 (created_hlc, created_by, version_id) 最大的一行
-- （切片 10 的编辑只追加新版本行）。version_id 是 UUIDv7。
-- 枚举型文本列不加 CHECK。一经发布不得修改；结构变化另起 0002。

CREATE TABLE nte_note (
  note_id     TEXT    PRIMARY KEY,
  created_by  TEXT    NOT NULL,
  created_hlc INTEGER NOT NULL CHECK (created_hlc > 0),
  updated_by  TEXT,
  updated_hlc INTEGER,
  deleted     INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
  CHECK ((updated_by IS NULL) = (updated_hlc IS NULL))
) STRICT, WITHOUT ROWID;

CREATE TABLE nte_note_version (
  note_id       TEXT    NOT NULL,
  version_id    TEXT    NOT NULL,
  document_id   TEXT    NOT NULL,
  provenance_id TEXT    NOT NULL,
  created_by    TEXT    NOT NULL,
  created_hlc   INTEGER NOT NULL CHECK (created_hlc > 0),
  updated_by    TEXT,
  updated_hlc   INTEGER,
  deleted       INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
  CHECK ((updated_by IS NULL) = (updated_hlc IS NULL)),
  PRIMARY KEY (note_id, version_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX nte_note_version_document ON nte_note_version(document_id);
