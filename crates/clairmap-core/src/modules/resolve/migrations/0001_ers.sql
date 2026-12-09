-- 实体、归属、别名、仲裁与决定（project.db，ADR-0045 D151/D154/D155）。
-- 决定是 O 类，其余是 D 类；引用靠模块接口验证，不建外键。不扫描旧提及，也不填充派生表。

-- 最小头可独立读取；信封存原始已签名的 JCS 字节，未知修订保留原字节但不参加重放。
-- 目标列只做索引；多目标及复杂依赖从已验证的信封重建。签名、顺序、分叉检测由写入层负责。
CREATE TABLE ers_decision (
  id                 TEXT    PRIMARY KEY,
  project_id         TEXT    NOT NULL,
  client_id          TEXT    NOT NULL,
  seq                INTEGER NOT NULL CHECK (seq BETWEEN 1 AND 9007199254740991),
  hlc                INTEGER NOT NULL CHECK (hlc >= 0),
  envelope_version   INTEGER NOT NULL CHECK (envelope_version >= 1),
  ontology_version   INTEGER NOT NULL CHECK (ontology_version >= 1),
  ontology_revision  INTEGER NOT NULL CHECK (ontology_revision >= 1),
  source             TEXT    NOT NULL,
  kind               TEXT    NOT NULL,
  envelope_jcs       BLOB    NOT NULL CHECK (length(envelope_jcs) > 0),
  target_entity_id   TEXT,
  target_relation_id TEXT,
  target_mention_id  TEXT,
  target_document_id TEXT,
  UNIQUE (client_id, seq)
) STRICT;
CREATE INDEX ers_decision_hlc ON ers_decision (hlc, client_id, id);
CREATE INDEX ers_decision_entity ON ers_decision (target_entity_id, hlc, client_id, id)
  WHERE target_entity_id IS NOT NULL;
CREATE INDEX ers_decision_relation ON ers_decision (target_relation_id, hlc, client_id, id)
  WHERE target_relation_id IS NOT NULL;
CREATE INDEX ers_decision_mention ON ers_decision (target_mention_id, hlc, client_id, id)
  WHERE target_mention_id IS NOT NULL;
CREATE INDEX ers_decision_document ON ers_decision (target_document_id, hlc, client_id, id)
  WHERE target_document_id IS NOT NULL;

CREATE TRIGGER ers_decision_no_update BEFORE UPDATE ON ers_decision
BEGIN SELECT RAISE(ABORT, 'ers_decision is append-only'); END;
CREATE TRIGGER ers_decision_no_delete BEFORE DELETE ON ers_decision
BEGIN SELECT RAISE(ABORT, 'ers_decision is append-only'); END;

-- 每条是一个基础身份；没有归并时 canonical_id 为自身，即使没有当前支持也保留身份。
-- 显示用的名称和值只留在加密库中；状态和来源使用契约代码，由应用层校验。
CREATE TABLE ers_entity (
  id               TEXT    PRIMARY KEY,
  entity_type      TEXT    NOT NULL,
  identity_kind    TEXT    NOT NULL,
  canon_v          INTEGER CHECK (canon_v >= 1),
  normalized       TEXT,
  canonical_id     TEXT    NOT NULL,
  label            TEXT,
  state            TEXT    NOT NULL,
  confidence       REAL    NOT NULL CHECK (confidence >= 0 AND confidence <= 1),
  sources_json     TEXT    NOT NULL DEFAULT '[]',
  anchor_entity_id TEXT,
  created_by       TEXT    NOT NULL,
  created_hlc      INTEGER NOT NULL CHECK (created_hlc >= 0),
  updated_by       TEXT,
  updated_hlc      INTEGER CHECK (updated_hlc >= 0),
  deleted          INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
  CHECK (normalized IS NULL OR canon_v IS NOT NULL)
) STRICT;
CREATE INDEX ers_entity_canonical ON ers_entity (canonical_id, id);
CREATE INDEX ers_entity_type ON ers_entity (entity_type, id);
CREATE INDEX ers_entity_anchor ON ers_entity (anchor_entity_id, id) WHERE anchor_entity_id IS NOT NULL;

-- 基础身份与提及的支持槽；分拆后的基础身份与归并后的有效身份独立记录。
-- 代次是证据所属的解析代次；载荷修订由提及权威接口给出。以 HLC 作为修订时，客户端 ID 区分同一 HLC 的不同修订。
-- 入库 HLC 指权威提及的创建时间，并非派生行创建或资料观测时间；没有可信观测时间时不填。
-- 不保存原文或区间；从提及接口读取，并按已存修订判定可用性。
CREATE TABLE ers_entity_mention (
  basis_entity_id     TEXT    NOT NULL,
  mention_id          TEXT    NOT NULL,
  support_role        TEXT    NOT NULL,
  document_id         TEXT    NOT NULL,
  evidence_generation INTEGER NOT NULL CHECK (evidence_generation >= 0),
  payload_revision    INTEGER NOT NULL CHECK (payload_revision >= 0),
  payload_revision_by TEXT,
  partition_entity_id TEXT,
  effective_entity_id TEXT,
  source              TEXT    NOT NULL,
  ingest_hlc          INTEGER CHECK (ingest_hlc >= 0),
  observed_ms         INTEGER,
  created_by          TEXT    NOT NULL,
  created_hlc         INTEGER NOT NULL CHECK (created_hlc >= 0),
  updated_by          TEXT,
  updated_hlc         INTEGER CHECK (updated_hlc >= 0),
  deleted             INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
  PRIMARY KEY (basis_entity_id, mention_id, support_role)
) STRICT, WITHOUT ROWID;
CREATE INDEX ers_entity_mention_mention ON ers_entity_mention (mention_id);
CREATE INDEX ers_entity_mention_document ON ers_entity_mention (document_id, effective_entity_id);
CREATE INDEX ers_entity_mention_effective ON ers_entity_mention
  (effective_entity_id, document_id, mention_id, support_role, basis_entity_id);
CREATE INDEX ers_entity_mention_partition ON ers_entity_mention (partition_entity_id)
  WHERE partition_entity_id IS NOT NULL;

-- 名称按原归属和来源提及保留独立行；旧身份别名只存旧 ID，不复制旧规范值。
-- 出处未同步到时仍可查别名；删除或压住派生项均置墓碑。
CREATE TABLE ers_alias (
  id              TEXT    PRIMARY KEY,
  basis_entity_id TEXT    NOT NULL,
  alias_kind      TEXT    NOT NULL,
  name            TEXT,
  legacy_id       TEXT,
  mention_id      TEXT,
  provenance_id   TEXT,
  source          TEXT    NOT NULL,
  created_by      TEXT    NOT NULL,
  created_hlc     INTEGER NOT NULL CHECK (created_hlc >= 0),
  updated_by      TEXT,
  updated_hlc     INTEGER CHECK (updated_hlc >= 0),
  deleted         INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
  CHECK ((name IS NOT NULL AND legacy_id IS NULL AND mention_id IS NOT NULL)
      OR (name IS NULL AND legacy_id IS NOT NULL))
) STRICT;
CREATE INDEX ers_alias_entity ON ers_alias (basis_entity_id, id);
CREATE INDEX ers_alias_legacy ON ers_alias (legacy_id, id) WHERE legacy_id IS NOT NULL;

-- 按竞争键、已验证的解释槽和提及记录仲裁。无现存提及的人工选择直接查决定日志。
CREATE TABLE ers_arbitration (
  document_id         TEXT    NOT NULL,
  block_id            TEXT    NOT NULL,
  span_start          INTEGER NOT NULL CHECK (span_start >= 0),
  span_end            INTEGER NOT NULL CHECK (span_end > span_start),
  interpretation_slot TEXT    NOT NULL,
  mention_id          TEXT    NOT NULL,
  won                 INTEGER NOT NULL CHECK (won IN (0, 1)),
  reason              TEXT    NOT NULL,
  ruleset_fp          TEXT    NOT NULL,
  policy_revision     INTEGER NOT NULL CHECK (policy_revision >= 1),
  decision_id         TEXT,
  created_by          TEXT    NOT NULL,
  created_hlc         INTEGER NOT NULL CHECK (created_hlc >= 0),
  updated_by          TEXT,
  updated_hlc         INTEGER CHECK (updated_hlc >= 0),
  deleted             INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
  PRIMARY KEY (document_id, block_id, span_start, span_end, interpretation_slot, mention_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX ers_arbitration_mention ON ers_arbitration (mention_id);
CREATE INDEX ers_arbitration_decision ON ers_arbitration (decision_id) WHERE decision_id IS NOT NULL;
