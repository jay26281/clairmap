-- 提及、文档标签与抽取状态（ext 模块，project.db，ADR-0039 D94；docs/specs/storage.md 第 3 节）。
--
-- 表类别（ADR-0027 第 1 条）：
--   ext_mention、ext_doc_tag、ext_project_dict 是 S 类（可同步事实，带五列元数据，删除用墓碑）；
--   ext_doc_state、ext_ruleset 是 L 类（本机状态，不同步，不随项目导出，不带五列元数据）。
-- 约定（同 prs 模块）：主键与跨表引用都是文本 ID，没有自增整数与单列整数主键；枚举型文本列不加 CHECK（新增取值不改表）；
-- 时间用 HLC（INTEGER）；提及的原文与规范值、标签都是资料里的文本（不可信），只存在这个加密库里，
-- 不进审计、日志与错误信息（LOG-004）。一经发布不得修改；结构变化另起 0002。

-- 提及（S 类，ADR-0039 D94）：ID 所含字段与 raw 写入后不改；其余随重抽取更新；消失的打墓碑。
-- 同一区间不同类型是不同的提及 ID，全部保留（仲裁在切片 9）；同一区间同一类型被两条规则命中，ID 相同、只留一行。
CREATE TABLE ext_mention (
  -- 提及 ID（men_ 加 32 位十六进制）：由块 ID、区间、附加区间、抽取器 ID@版本与类型派生，不含提及的值。
  mention_id        TEXT    PRIMARY KEY CHECK (length(mention_id) = 36),
  -- 文档 ID（ing_document.document_id，文本引用；不建外键，ARC-005）。
  document_id       TEXT    NOT NULL,
  -- 块 ID（prs_block.block_id，文本引用）。
  block_id          TEXT    NOT NULL CHECK (length(block_id) = 36),
  -- 主区间在块文本内的起止字节偏移（左闭右开）。
  span_start        INTEGER NOT NULL CHECK (span_start >= 0),
  span_end          INTEGER NOT NULL CHECK (span_end > span_start),
  -- 复合提及的附加区间，JSON 数组（MentionPart 的序列化，按顺序）；没有时为空。
  parts             TEXT,
  -- 实体类型（EntityType 的序列化文本）。
  entity_type       TEXT    NOT NULL,
  -- 原文：主区间的文本，复合提及另把附加区间的原文按顺序以制表符接在后面（只用于显示，ID 不用它）。至多 16 KiB。
  raw               TEXT    NOT NULL CHECK (length(CAST(raw AS BLOB)) <= 16384),
  -- 规范值；规范值规则需要 worker 侧信息而暂缺时为空（带属性 canon_pending = worker）。
  normalized        TEXT,
  -- 规范值所用的规范化版本（CANON_VERSION）；normalized 为空时为空。
  canon_v           INTEGER CHECK (canon_v IS NULL OR canon_v >= 1),
  -- 抽取器 ID 与版本（内置规则引擎是 clairmap.rules 与引擎版本）。
  extractor_id      TEXT    NOT NULL,
  extractor_version TEXT    NOT NULL,
  -- 命中的规则（<包 ID>/<规则 ID>）。
  rule              TEXT,
  -- 规则包版本。
  pack_version      TEXT,
  -- 置信度，0–1。
  confidence        REAL    NOT NULL CHECK (confidence >= 0 AND confidence <= 1),
  -- 属性，JSON 数组（AttributePair 的序列化）；保留属性 example、partial、unbound 也在其中。
  attributes        TEXT    NOT NULL DEFAULT '[]',
  -- 保留标记列（与 attributes 里的同名属性一致，便于筛选）：示例值与占位符。
  example           INTEGER NOT NULL DEFAULT 0 CHECK (example IN (0, 1)),
  -- 掩码值。
  partial           INTEGER NOT NULL DEFAULT 0 CHECK (partial IN (0, 1)),
  -- 裸端口（没有绑定到主机）。
  unbound           INTEGER NOT NULL DEFAULT 0 CHECK (unbound IN (0, 1)),
  -- 父提及 ID（嵌套提及）；没有时为空。
  parent_id         TEXT    CHECK (parent_id IS NULL OR length(parent_id) = 36),
  -- 创建该记录的客户端 ID 与 HLC 时间戳。
  created_by        TEXT    NOT NULL,
  created_hlc       INTEGER NOT NULL CHECK (created_hlc >= 0),
  -- 最后修改的客户端 ID 与 HLC 时间戳；没有修改过为空。
  updated_by        TEXT,
  updated_hlc       INTEGER,
  -- 墓碑：同一文档重抽取后不再出现的提及置 1，之后又出现则复活为 0。
  deleted           INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1))
) STRICT;
CREATE INDEX ext_mention_doc ON ext_mention (document_id);
CREATE INDEX ext_mention_block ON ext_mention (block_id);
CREATE INDEX ext_mention_value ON ext_mention (entity_type, normalized) WHERE deleted = 0;
CREATE INDEX ext_mention_parent ON ext_mention (parent_id) WHERE parent_id IS NOT NULL;

-- 文档级分类标签（S 类）：YARA 与只打标签的规则。同一标签的两种来源（rule、yara）各自更新。
CREATE TABLE ext_doc_tag (
  -- 标签 ID（dtg_ 加 32 位十六进制）：由文档 ID、来源、规则与标签派生。
  tag_id       TEXT    PRIMARY KEY CHECK (length(tag_id) = 36),
  -- 文档 ID（文本引用）。
  document_id  TEXT    NOT NULL,
  -- 标签。
  tag          TEXT    NOT NULL,
  -- 来源：rule（关键词 / 正则规则）或 yara。
  source       TEXT    NOT NULL,
  -- 命中的规则（<包 ID>/<规则 ID>）。
  rule         TEXT    NOT NULL,
  -- 规则包版本。
  pack_version TEXT    NOT NULL,
  -- 创建该记录的客户端 ID 与 HLC 时间戳。
  created_by   TEXT    NOT NULL,
  created_hlc  INTEGER NOT NULL CHECK (created_hlc >= 0),
  -- 最后修改的客户端 ID 与 HLC 时间戳；没有修改过为空。
  updated_by   TEXT,
  updated_hlc  INTEGER,
  -- 墓碑。
  deleted      INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1))
) STRICT, WITHOUT ROWID;
CREATE INDEX ext_doc_tag_doc ON ext_doc_tag (document_id);

-- 每份文档最近一次抽取与分类的状态（L 类，不同步、不随项目导出）。
CREATE TABLE ext_doc_state (
  -- 文档 ID。
  document_id         TEXT    PRIMARY KEY,
  -- 最近一次抽取所读的解析代次。
  parse_generation    INTEGER NOT NULL CHECK (parse_generation >= 0),
  -- 抽取代次（job_task.generation，kind = extract）。
  extract_generation  INTEGER NOT NULL CHECK (extract_generation >= 0),
  -- 最近一次抽取所用规则集的指纹（64 位小写十六进制）。
  ruleset_fp          TEXT    NOT NULL CHECK (length(ruleset_fp) = 64),
  -- 规范化版本（CANON_VERSION）。
  canon_v             INTEGER NOT NULL CHECK (canon_v >= 1),
  -- 引擎版本。
  engine_version      TEXT    NOT NULL,
  -- 落库的提及数。
  mentions            INTEGER NOT NULL CHECK (mentions >= 0),
  -- 被降噪压掉、不落库的候选数。
  suppressed          INTEGER NOT NULL DEFAULT 0 CHECK (suppressed >= 0),
  -- 因超长或无效丢弃的候选数。
  dropped             INTEGER NOT NULL DEFAULT 0 CHECK (dropped >= 0),
  -- 候选数达到每份文档上限而截断。
  truncated           INTEGER NOT NULL DEFAULT 0 CHECK (truncated IN (0, 1)),
  -- 对应的任务 ID（job_task.task_id，文本引用）。
  task_id             TEXT    NOT NULL,
  -- 提交这次抽取的写事务的 HLC。
  extracted_hlc       INTEGER NOT NULL CHECK (extracted_hlc >= 0),
  -- 最近一次分类所用 YARA 规则集的摘要；没做过分类为空。
  yara_digest         TEXT    CHECK (yara_digest IS NULL OR length(yara_digest) = 64),
  -- 分类任务对应的解析代次；没做过分类为空。
  classify_generation INTEGER CHECK (classify_generation IS NULL OR classify_generation >= 0),
  -- 提交这次分类的写事务的 HLC；没做过分类为空。
  classified_hlc      INTEGER,
  -- 分类被跳过的原因（输入超过 extract.yara_max_mb 等）；没跳过为空。
  classify_skipped    TEXT
) STRICT, WITHOUT ROWID;

-- 用过的规则集（L 类）：每次抽取运行登记一次，已有则不重复写。
CREATE TABLE ext_ruleset (
  -- 规则集指纹（64 位小写十六进制）。
  ruleset_fp        TEXT    PRIMARY KEY CHECK (length(ruleset_fp) = 64),
  -- 引擎版本。
  engine_version    TEXT    NOT NULL,
  -- 规范化版本。
  canon_v           INTEGER NOT NULL CHECK (canon_v >= 1),
  -- 本体修订号（ONTOLOGY_REVISION）。
  ontology_revision INTEGER NOT NULL CHECK (ontology_revision >= 1),
  -- 启用的规则包清单，JSON（ID、版本、文本摘要、是否签名）。
  packs             TEXT    NOT NULL,
  -- 词典、平台注册表与词表的清单，JSON（ID、版本、摘要）。
  dictionaries      TEXT    NOT NULL,
  -- 第一次用到它的写事务的 HLC。
  first_used_hlc    INTEGER NOT NULL CHECK (first_used_hlc >= 0)
) STRICT, WITHOUT ROWID;

-- 项目级词典（S 类，D97）：项目词典常含客户的系统名与人名，只存在加密的项目库里。
CREATE TABLE ext_project_dict (
  -- 词典 ID。
  dict_id     TEXT    PRIMARY KEY,
  -- 版本。
  version     TEXT    NOT NULL,
  -- 用途（DictionaryKind 的序列化文本）。
  kind        TEXT    NOT NULL,
  -- 词典文本的摘要（64 位小写十六进制）。
  digest      TEXT    NOT NULL CHECK (length(digest) = 64),
  -- 导入时的 TOML 原文。
  source      TEXT    NOT NULL,
  -- 是否带有效签名。
  signed      INTEGER NOT NULL CHECK (signed IN (0, 1)),
  -- 是否启用。
  enabled     INTEGER NOT NULL CHECK (enabled IN (0, 1)),
  -- 创建该记录的客户端 ID 与 HLC 时间戳。
  created_by  TEXT    NOT NULL,
  created_hlc INTEGER NOT NULL CHECK (created_hlc >= 0),
  -- 最后修改的客户端 ID 与 HLC 时间戳；没有修改过为空。
  updated_by  TEXT,
  updated_hlc INTEGER,
  -- 墓碑（dict remove）。
  deleted     INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1))
) STRICT;
