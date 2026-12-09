-- 有证关系与投影进度（project.db，ADR-0045 D152/D154/D155）。
-- 关系与证据是 D 类；投影进度是 L 类。迁移不扫描提及载荷。项目状态由同一步的 initialize_at 初始化。

-- 基础端点保留身份；当前规范端点可以为空。端点变化不重发关系 ID，隐藏或退役不清证据。
-- 属性是经本体校验的有序属性对数组，身份属性与普通属性分开；来源是契约代码集合。
CREATE TABLE grf_relation (
  id                       TEXT    PRIMARY KEY,
  relation_type            TEXT    NOT NULL,
  from_basis_id            TEXT    NOT NULL,
  to_basis_id              TEXT    NOT NULL,
  from_entity_id           TEXT,
  to_entity_id             TEXT,
  identity_attributes_json TEXT   NOT NULL DEFAULT '[]',
  attributes_json          TEXT    NOT NULL DEFAULT '[]',
  state                    TEXT    NOT NULL,
  confidence               REAL    NOT NULL CHECK (confidence >= 0 AND confidence <= 1),
  sources_json             TEXT    NOT NULL DEFAULT '[]',
  created_by               TEXT    NOT NULL,
  created_hlc              INTEGER NOT NULL CHECK (created_hlc >= 0),
  updated_by               TEXT,
  updated_hlc              INTEGER CHECK (updated_hlc >= 0),
  deleted                  INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1))
) STRICT;
CREATE INDEX grf_relation_type ON grf_relation (relation_type, id);
CREATE INDEX grf_relation_from ON grf_relation (from_entity_id, id);
CREATE INDEX grf_relation_to ON grf_relation (to_entity_id, id);
CREATE INDEX grf_relation_from_basis ON grf_relation (from_basis_id, id);
CREATE INDEX grf_relation_to_basis ON grf_relation (to_basis_id, id);

-- role 区分端点和其他证据用途；各代次与载荷修订、入库 HLC、可信观测时间的语义与实体证据相同。
-- 每段区间从提及接口核对，不保存原文。
CREATE TABLE grf_relation_evidence (
  relation_id         TEXT    NOT NULL,
  mention_id          TEXT    NOT NULL,
  role                TEXT    NOT NULL,
  document_id         TEXT    NOT NULL,
  evidence_generation INTEGER NOT NULL CHECK (evidence_generation >= 0),
  payload_revision    INTEGER NOT NULL CHECK (payload_revision >= 0),
  payload_revision_by TEXT,
  source              TEXT    NOT NULL,
  observed_ms         INTEGER,
  ingest_hlc          INTEGER CHECK (ingest_hlc >= 0),
  created_by          TEXT    NOT NULL,
  created_hlc         INTEGER NOT NULL CHECK (created_hlc >= 0),
  updated_by          TEXT,
  updated_hlc         INTEGER CHECK (updated_hlc >= 0),
  deleted             INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
  PRIMARY KEY (relation_id, mention_id, role)
) STRICT, WITHOUT ROWID;
CREATE INDEX grf_relation_evidence_document ON grf_relation_evidence (document_id, relation_id);
CREATE INDEX grf_relation_evidence_page ON grf_relation_evidence (relation_id, document_id, mention_id, role);
CREATE INDEX grf_relation_evidence_mention ON grf_relation_evidence (mention_id);

-- pending_input / published_input 保存各自完整的版本化快照：解析代次、生产分区提交、规则指纹、策略及两层截断标记。
-- 尚未发布或没有待办时，对应快照为空；未完整的待办不抹掉上一次发布。状态 current 只表示完整发布的当前输入。
-- reason 是固定原因码（如 partial_parse），不存错误原文。三个已发布的快捷列与发布快照同事务更新：
-- published_generation 是所读的解析代次，published_ruleset 是规则集指纹，published_extract_task 是对应抽取提交的任务 ID。
-- 重试须重验当前输入、自己认领的待处理版本与图代次，不能只凭待办状态覆盖发布。
CREATE TABLE grf_doc_projection (
  document_id            TEXT    PRIMARY KEY,
  published_input        TEXT,
  pending_input          TEXT,
  state                  TEXT    NOT NULL,
  reason                 TEXT,
  published_generation   INTEGER CHECK (published_generation >= 0),
  published_ruleset      TEXT,
  published_extract_task TEXT
) STRICT, WITHOUT ROWID;
CREATE INDEX grf_doc_projection_state ON grf_doc_projection (state, document_id);

-- 项目级回填覆盖与水位。phase 取 current、backfill_required 或 pending；reason 为固定原因码。
-- 初始代次为 0：无提及为 current 且扫描完成；有提及为 backfill_required。读取不初始化或启动回填。
-- generation 是供读游标和写入复核的项目图代次，不是某个文档的解析代次。
-- target_input 记录本轮回填目标（如规则配置），policy_revision 记录仲裁策略版本；
-- scan_after_document_id 是已扫描并登记到的稳定文档 ID，scan_complete 表示目标登记已扫到末尾。
-- 计数是本轮目标、已匹配发布与待处理的文档数；成为 current 前仍须核对目标覆盖及较晚失效。
CREATE TABLE grf_projection_state (
  key                    TEXT    PRIMARY KEY CHECK (key = 'project'),
  phase                  TEXT    NOT NULL,
  generation             INTEGER NOT NULL DEFAULT 0 CHECK (generation >= 0),
  reason                 TEXT,
  target_input           TEXT,
  scan_after_document_id TEXT,
  scan_complete          INTEGER NOT NULL DEFAULT 0 CHECK (scan_complete IN (0, 1)),
  policy_revision        INTEGER CHECK (policy_revision >= 1),
  target_documents       INTEGER NOT NULL DEFAULT 0 CHECK (target_documents >= 0),
  published_documents    INTEGER NOT NULL DEFAULT 0 CHECK (published_documents >= 0),
  pending_documents      INTEGER NOT NULL DEFAULT 0 CHECK (pending_documents >= 0)
) STRICT, WITHOUT ROWID;
