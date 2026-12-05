-- 文件导入（ing 模块，project.db，ADR-0032、docs/specs/ingest.md）：文档（内容身份）、对象文件事实、批次、出处与批内条目。
-- 表类别：ing_document、ing_batch、ing_provenance 是 S 类（可同步事实，带五列元数据）；
-- ing_object、ing_batch_run、ing_item 是 L 类（本机状态，不同步，不随项目导出，不带五列元数据）。
-- 没有自增整数与单列整数主键：跨表引用一律是文本 ID，一致性靠应用层与 `check`；seq、ordinal 只是普通列。
-- 枚举型文本列（kind、state、method、entry、status、reason）不加 CHECK：新增取值不需要改表（原因码只追加，读取方容忍未知值）。
-- 路径、文件名、来源、URL 都是资料里的文本（不可信），只存在这个加密库里；id 前缀以外的名字不进审计、日志与错误信息。
-- 一经发布不得修改；结构变化另起 0002。（切片 2 发布之前仍可修订：这一版加入了 ing_batch_run.dirs_not_recursive，
-- 并把 Zone.Identifier 的说明改成现行做法；发布之后不得再改。）

-- 文档：一份内容一行（内容身份）。document_id = "doc_" + hex(object_id)[0..32]，两端一致；object_id = HMAC(项目 ID 密钥, SHA-256(明文))。
-- 同步合并时 document_id、object_id、sha256、size 四项必须一致，不一致告警。sha256 只存这里（不进对象路径与文件名）。
CREATE TABLE ing_document (
  document_id TEXT    PRIMARY KEY,
  object_id   TEXT    NOT NULL UNIQUE,
  sha256      TEXT    NOT NULL CHECK (length(sha256) = 64),
  size        INTEGER NOT NULL CHECK (size >= 0),
  created_by  TEXT    NOT NULL,
  created_hlc INTEGER NOT NULL CHECK (created_hlc > 0),
  updated_by  TEXT,
  updated_hlc INTEGER,
  deleted     INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
  CHECK ((updated_by IS NULL) = (updated_hlc IS NULL))
) STRICT;
CREATE INDEX ing_document_created ON ing_document(created_hlc, document_id);

-- 本机对象文件事实：对象 ID 就是 objects/ab/cd/ 下的文件名。key_id 取自对象头部（DEK 轮换时按它找需要重加密的对象）。
CREATE TABLE ing_object (
  object_id   TEXT    PRIMARY KEY,
  document_id TEXT    NOT NULL,
  key_id      TEXT    NOT NULL,
  stored_size INTEGER NOT NULL CHECK (stored_size >= 0)
) STRICT, WITHOUT ROWID;
CREATE INDEX ing_object_document ON ing_object(document_id);

-- 批次身份：kind 为 import 或 note；source 为 NULL 表示没有填来源；导入时间由 created_hlc 的墙钟毫秒显示。
CREATE TABLE ing_batch (
  batch_id     TEXT    PRIMARY KEY,
  kind         TEXT    NOT NULL,
  source       TEXT,
  on_duplicate TEXT    NOT NULL,
  created_by   TEXT    NOT NULL,
  created_hlc  INTEGER NOT NULL CHECK (created_hlc > 0),
  updated_by   TEXT,
  updated_hlc  INTEGER,
  deleted      INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
  CHECK ((updated_by IS NULL) = (updated_hlc IS NULL))
) STRICT;
CREATE INDEX ing_batch_created ON ing_batch(kind, created_hlc, batch_id);

-- 本机运行结果：state 只存 running 与 done（“中断”是派生状态：running 而没有存活的长操作）。
-- request 是规范化请求 JSON（含绝对路径，只在加密库里），request_key 是它的 HMAC，用来判断“同一个导入请求”；笔记批次没有请求。
-- 各计数在每个组事务里增量更新（运行中给 batch list 看实时进度），收尾以 ing_item 聚合的重算为准。
CREATE TABLE ing_batch_run (
  batch_id        TEXT    PRIMARY KEY,
  state           TEXT    NOT NULL,
  request         TEXT,
  request_key     TEXT,
  runs            INTEGER NOT NULL DEFAULT 1 CHECK (runs >= 1),
  started_ms      INTEGER NOT NULL,
  finished_ms     INTEGER,
  files_seen      INTEGER NOT NULL DEFAULT 0 CHECK (files_seen >= 0),
  imported        INTEGER NOT NULL DEFAULT 0 CHECK (imported >= 0),
  duplicate       INTEGER NOT NULL DEFAULT 0 CHECK (duplicate >= 0),
  skipped         INTEGER NOT NULL DEFAULT 0 CHECK (skipped >= 0),
  failed          INTEGER NOT NULL DEFAULT 0 CHECK (failed >= 0),
  dirs_skipped    INTEGER NOT NULL DEFAULT 0 CHECK (dirs_skipped >= 0),
  dirs_not_recursive INTEGER NOT NULL DEFAULT 0 CHECK (dirs_not_recursive >= 0),
  bytes_new       INTEGER NOT NULL DEFAULT 0 CHECK (bytes_new >= 0),
  bytes_dup       INTEGER NOT NULL DEFAULT 0 CHECK (bytes_dup >= 0),
  repaired        INTEGER NOT NULL DEFAULT 0 CHECK (repaired >= 0),
  omitted_skipped INTEGER NOT NULL DEFAULT 0 CHECK (omitted_skipped >= 0)
) STRICT, WITHOUT ROWID;
CREATE INDEX ing_batch_run_request ON ing_batch_run(request_key, state);

-- 出处：一份内容每“出现”一次一行。provenance_id = "prv_" + hex(HMAC(项目 ID 密钥, "prov" 0x00 批次 ID 0x00 源文件绝对路径的编码字节))[0..32]，
-- 批内确定，续导幂等；ordinal 是批内遍历序号，同一组事务内 HLC 并列时“首次出现”由 (created_hlc, created_by, ordinal, provenance_id) 最小者决定。
-- method：file（导入根本身是文件）、folder（在目录根之下）、note（随手记，没有路径）。abs_path 是展示形式（有损转换），
-- path_raw 是有损时的无损字节（Unix 原始字节，Windows WTF-8）；rel_path 相对导入根。
-- zone_raw 是 Windows 的 Zone.Identifier 备用数据流原始字节（至多 4096 字节，原样保存作为证据，即使解析整体忽略也在；
-- 可能含带令牌的下载地址，按敏感值对待）；origin_url（HostUrl）、referrer_url（ReferrerUrl）、zone_id（ZoneId）是核心在边界上
-- 按纯字符串规则从它解析出来的结果（D31，红线 2 的唯一例外，解析函数在平台层）；格式异常整体忽略，解析出的三列为空而原始字节仍在；
-- 非 Windows 平台或文件没有这个数据流时四列都为空。
CREATE TABLE ing_provenance (
  provenance_id    TEXT    PRIMARY KEY,
  batch_id         TEXT    NOT NULL,
  document_id      TEXT    NOT NULL,
  method           TEXT    NOT NULL,
  ordinal          INTEGER NOT NULL CHECK (ordinal >= 0),
  rel_path         TEXT,
  abs_path         TEXT,
  path_raw         BLOB,
  file_name        TEXT,
  size             INTEGER CHECK (size IS NULL OR size >= 0),
  file_modified_ms INTEGER,
  file_created_ms  INTEGER,
  source           TEXT,
  origin_url       TEXT,
  referrer_url     TEXT,
  zone_id          INTEGER,
  zone_raw         BLOB CHECK (zone_raw IS NULL OR length(zone_raw) <= 4096),
  created_by       TEXT    NOT NULL,
  created_hlc      INTEGER NOT NULL CHECK (created_hlc > 0),
  updated_by       TEXT,
  updated_hlc      INTEGER,
  deleted          INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
  CHECK ((updated_by IS NULL) = (updated_hlc IS NULL))
) STRICT;
CREATE INDEX ing_provenance_document ON ing_provenance(document_id, created_hlc, ordinal);
CREATE INDEX ing_provenance_batch ON ing_provenance(batch_id, ordinal);

-- 批内条目结果：(batch_id, item_key) 主键，item_key 与 provenance_id 同源（去掉 "prv_" 的 32 位十六进制）；
-- seq 是遍历序号，entry 为 file、dir、link；笔记批次的条目 path 为空串。path 同样是展示形式，path_raw 是有损时的无损字节。
-- 续导时失败项重试后覆盖旧行；finished_ms 用来挑出“最近提交的条目”复核对象。
CREATE TABLE ing_item (
  batch_id      TEXT    NOT NULL,
  item_key      TEXT    NOT NULL,
  seq           INTEGER NOT NULL CHECK (seq >= 0),
  entry         TEXT    NOT NULL,
  status        TEXT    NOT NULL,
  reason        TEXT,
  provenance_id TEXT,
  document_id   TEXT,
  path          TEXT    NOT NULL DEFAULT '',
  path_raw      BLOB,
  size          INTEGER CHECK (size IS NULL OR size >= 0),
  finished_ms   INTEGER NOT NULL,
  PRIMARY KEY (batch_id, item_key)
) STRICT;
CREATE INDEX ing_item_status ON ing_item(batch_id, status, seq);
CREATE INDEX ing_item_recent ON ing_item(batch_id, finished_ms);
