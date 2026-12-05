-- 解析结果（prs 模块，project.db，ADR-0035 D54；docs/specs/sandbox.md 第 12.3、13 节）：每个（文档、代次）一行结果摘要、
-- 落库的 IR 块与外部引用。
--
-- 表类别：三张都是 L 类（本机状态，不同步，不随项目导出，不带五列元数据）。ADR-0035 D54 第 8 点说 `prs_` 的数据是派生数据、
-- 可以由原文件重算、同步时不传；storage.md 第 3.1 节里“派生结论（D 类）”指的是实体、关系、发现这类各端重算的结论，
-- 而解析结果是本机 worker 的运行产物：它与同为本机状态的任务表（job_task、job_attempt）一一对应，由本机的解析器登记与
-- 沙箱等级决定，换代时整代删除而不是按 (HLC, 客户端 ID) 合并——五列元数据与墓碑对它没有意义。所以按 L 类建表，
-- 同模块内的外键（prs_block → prs_result、prs_external_ref → prs_result）是 L 类表唯一允许的外键。
-- 以后若要同步 IR（sync.md 第 5 节 presently 写着“IR（块）同步：是”，与 D54 冲突，由主会话裁决），另起迁移按“建新表、拷贝、换名”做。
--
-- 约定：主键与跨表引用都是文本 ID，没有自增整数与单列整数主键；枚举型文本列不加 CHECK（新增取值不改表）；
-- 时间用 HLC（INTEGER）；块文本、键路径、识别出的格式名都是资料里的文本（不可信），只存在这个加密库里，
-- 不进审计、日志与错误信息。一经发布不得修改；结构变化另起 0002。

-- 结果摘要：每个（文档、代次）一行。失败的尝试不写这里（原因在尝试记录 job_attempt 里）。
-- state 为 current（生效）、superseded（被新一代取代；块已删，只留这一行）、unsupported（认得出但这一版不能解析；没有块）。
CREATE TABLE prs_result (
  -- 文档 ID（ing_document.document_id，文本引用；不建外键，ARC-005）。
  document_id    TEXT    NOT NULL,
  -- 代次（job_task.generation）。
  generation     INTEGER NOT NULL CHECK (generation >= 0),
  -- 状态。
  state          TEXT    NOT NULL,
  -- 对应的任务（job_task.task_id，文本引用）。
  task_id        TEXT    NOT NULL,
  -- 解析器标识与版本（核心的解析器登记）；unsupported 为空。
  parser_id      TEXT,
  parser_version TEXT,
  -- 识别出的格式（ir.document.format.detected，untrusted）；unsupported 时是魔数族名。
  detected       TEXT,
  -- 文本类文档的编码（TextEncoding 的序列化文本）；二进制为空。
  encoding       TEXT,
  -- 声明的扩展名（核心规范化后的小写 ASCII）；没有为空。
  declared_extension TEXT,
  -- 扩展名与识别结果不符（PRS-002）。
  extension_mismatch INTEGER NOT NULL DEFAULT 0 CHECK (extension_mismatch IN (0, 1)),
  -- 质量标记的 JSON 数组（QualityFlag 的序列化，有序）；没有为空。
  quality        TEXT,
  -- 落库的块数、因限额略去的块数与字节数（done.stats）。
  blocks         INTEGER NOT NULL DEFAULT 0 CHECK (blocks >= 0),
  omitted_blocks INTEGER NOT NULL DEFAULT 0 CHECK (omitted_blocks >= 0),
  omitted_bytes  INTEGER NOT NULL DEFAULT 0 CHECK (omitted_bytes >= 0),
  -- 外部引用数（prs_external_ref 里这一代的行数，冗余一列便于列表）。
  external_refs  INTEGER NOT NULL DEFAULT 0 CHECK (external_refs >= 0),
  -- 写入这一行的写事务的 HLC 与客户端 ID（不是五列元数据，只为排查）。
  created_hlc    INTEGER NOT NULL CHECK (created_hlc > 0),
  created_by     TEXT    NOT NULL,
  PRIMARY KEY (document_id, generation)
) STRICT, WITHOUT ROWID;
CREATE INDEX prs_result_state ON prs_result(state, document_id, generation);
CREATE INDEX prs_result_task ON prs_result(task_id);

-- 块：主键（文档、代次、到达序号），（文档、代次、块 ID）唯一（块落库以它为键，不跨文档覆盖，sandbox.md 第 11.3 节）。
-- 下一代成功时整代删除（D54 第 5 点）。
CREATE TABLE prs_block (
  document_id TEXT    NOT NULL,
  generation  INTEGER NOT NULL CHECK (generation >= 0),
  -- 到达序号，从 0 起（阅读顺序）。
  seq         INTEGER NOT NULL CHECK (seq >= 0),
  -- 块 ID（ir.md 第 5 节，核心计算）。
  block_id    TEXT    NOT NULL CHECK (length(block_id) = 36),
  -- 父块的到达序号（表格 → 单元格等）；没有为空。一定小于 seq。
  parent_seq  INTEGER CHECK (parent_seq IS NULL OR parent_seq >= 0),
  -- 块类型（BlockKind::type 的序列化文本：paragraph、heading、…）。
  kind        TEXT    NOT NULL,
  -- 块类型的属性，JSON 对象（level、rows、columns、row、column、key、language、name 等）；没有为空。untrusted。
  attrs       TEXT,
  -- 块文本；表格容器为空串。untrusted。
  text        TEXT    NOT NULL DEFAULT '',
  -- 定位（ir.md 第 4 节）：page、sheet、cell、slide、line_start、line_end、member 为列；bbox 与 source_span 以 JSON 文本存。
  page        INTEGER CHECK (page IS NULL OR page >= 1),
  sheet       TEXT,
  cell        TEXT,
  slide       INTEGER CHECK (slide IS NULL OR slide >= 1),
  line_start  INTEGER CHECK (line_start IS NULL OR line_start >= 1),
  line_end    INTEGER CHECK (line_end IS NULL OR line_end >= line_start),
  member      TEXT,
  bbox        TEXT,
  source_span TEXT,
  -- 隐藏原因（HiddenReason 的序列化文本，不带引号：row、very_hidden_sheet…）；可见为空。
  hidden      TEXT,
  -- 文本来源（TextOrigin 的序列化文本，不带引号：native、ocr、strings）。
  origin      TEXT    NOT NULL,
  -- OCR 置信度 × 1,000,000 的整数（0–1000000）；没有为空。
  confidence  INTEGER CHECK (confidence IS NULL OR (confidence >= 0 AND confidence <= 1000000)),
  PRIMARY KEY (document_id, generation, seq),
  FOREIGN KEY (document_id, generation) REFERENCES prs_result(document_id, generation) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
CREATE UNIQUE INDEX prs_block_id ON prs_block(document_id, generation, block_id);

-- 外部引用（PRS-005；本切片的解析器几乎不产出，表先建好）。
CREATE TABLE prs_external_ref (
  document_id TEXT    NOT NULL,
  generation  INTEGER NOT NULL CHECK (generation >= 0),
  -- 到达序号，从 0 起。
  seq         INTEGER NOT NULL CHECK (seq >= 0),
  -- 引用类型（ExternalRefKind 的序列化文本）。
  kind        TEXT    NOT NULL,
  -- 引用目标（URL、UNC 路径等），原样记录，绝不访问。untrusted。
  target      TEXT    NOT NULL,
  -- 出现该引用的块的到达序号；没有为空。
  block_seq   INTEGER CHECK (block_seq IS NULL OR block_seq >= 0),
  PRIMARY KEY (document_id, generation, seq),
  FOREIGN KEY (document_id, generation) REFERENCES prs_result(document_id, generation) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
