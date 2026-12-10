-- ADR-0050 D167：本机项目问答（R 类）。在 SQLCipher 项目库内保留题目、定位、模型往返与记账。
-- 所有行的主键均由核心分配 UUIDv7；可交给模型的短引用句柄另存且绑定到轮。
-- JSON 内容由核心按契约编码。含原始值的列也只经受审计的项目库写入口写入。

CREATE TABLE qa_conversation (
  conversation_id  TEXT    PRIMARY KEY,
  title            TEXT    NOT NULL CHECK (length(CAST(title AS BLOB)) BETWEEN 1 AND 256),
  activity_hlc     INTEGER NOT NULL CHECK (activity_hlc >= 0),
  tool_attempts    INTEGER NOT NULL DEFAULT 0 CHECK (tool_attempts >= 0),
  tool_read_bytes  INTEGER NOT NULL DEFAULT 0 CHECK (tool_read_bytes >= 0),
  tool_elapsed_ms  INTEGER NOT NULL DEFAULT 0 CHECK (tool_elapsed_ms >= 0),
  created_by       TEXT    NOT NULL,
  created_hlc      INTEGER NOT NULL,
  updated_by       TEXT,
  updated_hlc      INTEGER,
  deleted          INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1))
) STRICT, WITHOUT ROWID;

CREATE INDEX qa_conversation_activity
  ON qa_conversation (activity_hlc DESC, conversation_id DESC) WHERE deleted = 0;

CREATE TABLE qa_turn (
  turn_id                TEXT    PRIMARY KEY,
  conversation_id        TEXT    NOT NULL,
  op_id                  TEXT    NOT NULL UNIQUE,
  retry_of               TEXT,
  context_turn_ids_json  TEXT    NOT NULL DEFAULT '[]',
  question               TEXT    NOT NULL CHECK (length(CAST(question AS BLOB)) BETWEEN 1 AND 8192),
  about_json             TEXT,
  -- 模型快照只含配置 ID、显示名、协议、模型标识、模板与有效参数，另记配置修订。
  model_snapshot_json    TEXT    NOT NULL,
  config_revision        INTEGER NOT NULL,
  status                 TEXT    NOT NULL,
  reason                 TEXT,
  cancel_requested       INTEGER NOT NULL DEFAULT 0 CHECK (cancel_requested IN (0, 1)),
  egress_attempted       INTEGER NOT NULL DEFAULT 0 CHECK (egress_attempted IN (0, 1)),
  elapsed_ms             INTEGER CHECK (elapsed_ms >= 0),
  counts_json            TEXT    NOT NULL,
  -- 完成时与答段、引用同事务发布。来源集合含从历史轮复用的依赖。
  answer_kind            TEXT,
  answer_gaps_json       TEXT    NOT NULL DEFAULT '[]',
  queries_json           TEXT    NOT NULL DEFAULT '[]',
  source_versions_json   TEXT    NOT NULL DEFAULT '[]',
  created_by             TEXT    NOT NULL,
  created_hlc            INTEGER NOT NULL,
  updated_by             TEXT,
  updated_hlc            INTEGER,
  deleted                INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
  CHECK ((status = 'completed') = (answer_kind IS NOT NULL))
) STRICT, WITHOUT ROWID;

CREATE INDEX qa_turn_history
  ON qa_turn (conversation_id, created_hlc DESC, turn_id DESC) WHERE deleted = 0;
CREATE UNIQUE INDEX qa_turn_live
  ON qa_turn (conversation_id) WHERE status = 'running' AND deleted = 0;

CREATE TABLE qa_segment (
  segment_id        TEXT    PRIMARY KEY,
  turn_id           TEXT    NOT NULL,
  ordinal           INTEGER NOT NULL CHECK (ordinal >= 0),
  text              TEXT    NOT NULL CHECK (length(CAST(text AS BLOB)) > 0),
  citation_ids_json TEXT    NOT NULL,
  created_by        TEXT    NOT NULL,
  created_hlc       INTEGER NOT NULL,
  updated_by        TEXT,
  updated_hlc       INTEGER,
  deleted           INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
  UNIQUE (turn_id, ordinal)
) STRICT, WITHOUT ROWID;

CREATE TABLE qa_citation (
  citation_record_id   TEXT    PRIMARY KEY,
  turn_id              TEXT    NOT NULL,
  citation_id          TEXT    NOT NULL,
  source_type          TEXT    NOT NULL,
  object_id            TEXT    NOT NULL,
  source_location_json TEXT   NOT NULL,
  created_by           TEXT    NOT NULL,
  created_hlc          INTEGER NOT NULL,
  updated_by           TEXT,
  updated_hlc          INTEGER,
  deleted              INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
  UNIQUE (turn_id, citation_id)
) STRICT, WITHOUT ROWID;

CREATE TABLE qa_exchange (
  exchange_id          TEXT    PRIMARY KEY,
  turn_id              TEXT    NOT NULL,
  ordinal              INTEGER NOT NULL CHECK (ordinal >= 0),
  config_id            TEXT    NOT NULL,
  config_revision      INTEGER NOT NULL,
  protocol             TEXT    NOT NULL,
  model                TEXT    NOT NULL,
  template_version     TEXT    NOT NULL,
  tool_contract_version TEXT   NOT NULL,
  structured           TEXT    NOT NULL,
  parameters_json      TEXT    NOT NULL,
  context_tokens       INTEGER NOT NULL CHECK (context_tokens > 0),
  max_output_tokens    INTEGER NOT NULL CHECK (max_output_tokens > 0),
  destination          TEXT    NOT NULL,
  -- 只留实际准入的原值负载、规范化输入摘要及来源版本，无配置地址、请求头或 API Key。
  input_digest         TEXT,
  admitted_payload_json TEXT,
  source_versions_json TEXT    NOT NULL DEFAULT '[]',
  -- 只在通过校验后写入模型输出。
  model_output         TEXT,
  status               TEXT    NOT NULL,
  reason               TEXT,
  finished_hlc         INTEGER,
  elapsed_ms           INTEGER CHECK (elapsed_ms >= 0),
  input_tokens         INTEGER CHECK (input_tokens >= 0),
  output_tokens        INTEGER CHECK (output_tokens >= 0),
  created_by           TEXT    NOT NULL,
  created_hlc          INTEGER NOT NULL,
  updated_by           TEXT,
  updated_hlc          INTEGER,
  deleted              INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
  UNIQUE (turn_id, ordinal)
) STRICT, WITHOUT ROWID;

CREATE TABLE qa_budget (
  reservation_id      TEXT    PRIMARY KEY,
  turn_id             TEXT    NOT NULL,
  tool_ordinal        INTEGER NOT NULL CHECK (tool_ordinal >= 0),
  -- 一行就是一次尝试。未结算时，累计预算仍扣除预留量。
  reserved_read_bytes INTEGER NOT NULL CHECK (reserved_read_bytes >= 0),
  reserved_elapsed_ms INTEGER NOT NULL CHECK (reserved_elapsed_ms >= 0),
  read_bytes          INTEGER CHECK (read_bytes BETWEEN 0 AND reserved_read_bytes),
  elapsed_ms          INTEGER CHECK (elapsed_ms BETWEEN 0 AND reserved_elapsed_ms),
  admitted_bytes      INTEGER CHECK (admitted_bytes >= 0),
  settled_hlc         INTEGER,
  created_by          TEXT    NOT NULL,
  created_hlc         INTEGER NOT NULL,
  updated_by          TEXT,
  updated_hlc         INTEGER,
  deleted             INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
  UNIQUE (turn_id, tool_ordinal)
) STRICT, WITHOUT ROWID;
