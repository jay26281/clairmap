-- D200：升级时为旧模型词条补登资料来源。表初始化在本步骤的同一事务中运行。
-- 只认与旧词条原文精确对应、且能用写入修订证明已经收词的表头发布记录。
-- 逐词核对旧生产任务的完成记录与现存发布。活提及的更新可证明重新发布，墓碑的更新只表示退役。
-- 其他活资料的旧任务输入如无法排除同词收录，现存的重复发布不足以证明来源完整。
-- 有活来源的词条照旧生效；已证实的来源全已注销的词条停用，保留注销原因。
-- 证据缺失或有歧义的词条登记为来源未知，继续生效。旧库的升级起点和备份由数据库层登记。

CREATE TABLE ext_model_dict_source (
  dict_id        TEXT    NOT NULL,
  term_key       TEXT    NOT NULL CHECK (term_key <> ''),
  term_text      TEXT    NOT NULL CHECK (term_text <> ''),
  -- 空字符串专用于升级时无法补登来源的词条。其余值是资料 ID。
  document_id    TEXT    NOT NULL,
  -- 只有因来源注销而打的墓碑会留作词条的停用原因。
  source_deleted INTEGER NOT NULL DEFAULT 0 CHECK (source_deleted IN (0, 1)),
  created_by     TEXT    NOT NULL,
  created_hlc    INTEGER NOT NULL CHECK (created_hlc >= 0),
  updated_by     TEXT,
  updated_hlc    INTEGER,
  deleted        INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
  CHECK ((updated_by IS NULL) = (updated_hlc IS NULL)),
  CHECK (source_deleted = 0 OR (deleted = 1 AND document_id <> '')),
  PRIMARY KEY (dict_id, term_key, document_id)
) STRICT, WITHOUT ROWID;

CREATE INDEX ext_model_dict_source_document
    ON ext_model_dict_source (document_id) WHERE deleted = 0;
