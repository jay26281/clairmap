-- 语义分析（llm 模块，project.db，ADR-0041 D110–D113）：模型任务队列、调用记录与候选。
-- 本模块的表不引用 ing_、prs_、nte_ 的表（ARC-005）：document_id、block_id 是文本 ID，一致性由应用层经各模块的公开接口保证。
-- 枚举型文本列不加 CHECK。一经发布不得修改；结构变化另起 0002。

-- 队列的开关（LLM-009 暂停）：至多一行，queue_id 固定为 'queue'。L 类。
CREATE TABLE llm_queue (
  queue_id    TEXT    PRIMARY KEY CHECK (queue_id = 'queue'),
  paused      INTEGER NOT NULL CHECK (paused IN (0, 1)),
  updated_hlc INTEGER NOT NULL CHECK (updated_hlc > 0)
) STRICT, WITHOUT ROWID;

-- 模型任务：一个文档的一种任务（LLM-009）。主键叫 run_id 而不叫 job_id：`job_` 是 infra 的表前缀（ARC-005 R1）。L 类：本机的执行状态，不同步。
CREATE TABLE llm_job (
  run_id        TEXT    PRIMARY KEY,
  -- 任务：classify / header_map / note_extract / block_extract。
  task          TEXT    NOT NULL,
  document_id   TEXT    NOT NULL,
  -- 优先级：0 低、1 普通、2 高。
  priority      INTEGER NOT NULL CHECK (priority BETWEEN 0 AND 2),
  -- 状态：queued / running / done / failed / cancelled。暂停是队列级的（llm_queue），不改任务状态。
  state         TEXT    NOT NULL,
  -- 用户固定的配置名（--config）；为空时按档位路由。
  pinned_config TEXT,
  -- 实际使用的配置名、模型名与模板版本（开始执行时写入）。
  config_name   TEXT,
  model         TEXT,
  template      TEXT,
  -- 分块总数与已完成的块数（开始执行时算出总数）。
  chunks_total  INTEGER NOT NULL DEFAULT 0 CHECK (chunks_total >= 0),
  chunks_done   INTEGER NOT NULL DEFAULT 0 CHECK (chunks_done >= 0),
  -- 估算的输入与输出 token 数（用于剩余时间）。
  est_tokens    INTEGER NOT NULL DEFAULT 0 CHECK (est_tokens >= 0),
  -- 失败的类别（只有类别，不含内容与地址）。
  error_class   TEXT,
  created_hlc   INTEGER NOT NULL CHECK (created_hlc > 0),
  updated_hlc   INTEGER NOT NULL CHECK (updated_hlc > 0)
) STRICT, WITHOUT ROWID;
CREATE INDEX llm_job_pick ON llm_job(state, priority DESC, created_hlc, run_id);
CREATE INDEX llm_job_document ON llm_job(document_id, task, created_hlc);

-- 模型调用记录（LOG-006）：每次调用一行，发出前先写 sending，返回后改为终态。L 类：明文只在项目库里（红线 1）。
CREATE TABLE llm_call (
  call_id       TEXT    PRIMARY KEY,
  run_id        TEXT    NOT NULL REFERENCES llm_job(run_id) ON DELETE CASCADE,
  -- 块序号（从 0 起）与本块的第几次尝试（从 1 起）。
  chunk         INTEGER NOT NULL CHECK (chunk >= 0),
  attempt       INTEGER NOT NULL CHECK (attempt >= 1),
  config_name   TEXT    NOT NULL,
  protocol      TEXT    NOT NULL,
  model         TEXT    NOT NULL,
  -- 去向类别与这次连接时复核的地址类别（loopback / private / public；没连上为空）。
  kind          TEXT    NOT NULL,
  address_class TEXT,
  template      TEXT    NOT NULL,
  -- 调用参数（JSON：温度、输出上限、结构化方式等；不含 Key 与地址）。
  params        TEXT    NOT NULL,
  -- 输入（系统提示 + 用户消息）的 SHA-256。
  input_sha256  TEXT    NOT NULL,
  -- 发给模型的用户消息（明文，含被分析的文本）。
  request       TEXT    NOT NULL,
  -- 模型的原始输出（截到 64 KiB）；没有为空。
  output        TEXT,
  -- 状态：sending / ok / invalid_output / error / cancelled。
  status        TEXT    NOT NULL,
  error_class   TEXT,
  prompt_tokens INTEGER CHECK (prompt_tokens >= 0),
  output_tokens INTEGER CHECK (output_tokens >= 0),
  duration_ms   INTEGER CHECK (duration_ms >= 0),
  created_hlc   INTEGER NOT NULL CHECK (created_hlc > 0)
) STRICT, WITHOUT ROWID;
CREATE INDEX llm_call_job ON llm_call(run_id, chunk, attempt);

-- 候选（D 类：派生结论，带五列元数据，不同步）：通过落地校验的与被拒绝的都记，拒绝的带原因（LLM-004）。
-- 候选停在这里，不进入提及层（ADR-0041 D113）；对外只有“按文档取候选”的窄接口。
CREATE TABLE llm_candidate (
  candidate_id  TEXT    PRIMARY KEY,
  run_id        TEXT    NOT NULL,
  call_id       TEXT    NOT NULL,
  document_id   TEXT    NOT NULL,
  task          TEXT    NOT NULL,
  -- 种类：entity / relation / classification / column。
  kind          TEXT    NOT NULL,
  -- 类型（实体类型、关系类型、分类维度、列类型）。
  label         TEXT    NOT NULL,
  -- 值（实体原文、分类值、列序号等）。
  value         TEXT    NOT NULL,
  -- 落地位置：块 ID 与块内字符偏移、长度；分类候选为空。
  block_id      TEXT,
  char_offset   INTEGER CHECK (char_offset >= 0),
  char_length   INTEGER CHECK (char_length >= 0),
  -- 证据原文（关系的依据句；实体同值）。
  evidence      TEXT,
  -- 关系的两端（实体原文）。
  from_text     TEXT,
  to_text       TEXT,
  -- 状态：accepted / rejected；拒绝原因。
  state         TEXT    NOT NULL,
  reason        TEXT,
  config_name   TEXT    NOT NULL,
  model         TEXT    NOT NULL,
  template      TEXT    NOT NULL,
  created_by    TEXT    NOT NULL,
  created_hlc   INTEGER NOT NULL CHECK (created_hlc > 0),
  updated_by    TEXT,
  updated_hlc   INTEGER,
  deleted       INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
  CHECK ((updated_by IS NULL) = (updated_hlc IS NULL))
) STRICT, WITHOUT ROWID;
CREATE INDEX llm_candidate_document ON llm_candidate(document_id, task, run_id);
CREATE INDEX llm_candidate_job ON llm_candidate(run_id);
