-- 导入的规则包、启停与全局词典（ext 模块，global.db，ADR-0039 D96、D97；docs/specs/storage.md 第 3 节）。
--
-- 表类别：三张都是 R 类（本机注册，带五列元数据，销毁时物理删除）。
-- 约定（同项目库的 ext 模块）：主键与跨表引用都是文本 ID，没有自增整数与单列整数主键；枚举型文本列不加 CHECK；
-- 时间用 HLC（INTEGER）；规则包与词典的原文只存在加密库里，不进审计、日志与错误信息（LOG-004）。
-- 一经发布不得修改；结构变化另起 0002。

-- 导入的规则包（R 类）：source 为导入时的 TOML 原文；内置包不在这里。
CREATE TABLE ext_rule_pack (
  -- 包 ID。
  pack_id     TEXT    PRIMARY KEY,
  -- 版本。
  version     TEXT    NOT NULL,
  -- 规则包文本的摘要（64 位小写十六进制）。
  digest      TEXT    NOT NULL CHECK (length(digest) = 64),
  -- 导入时的 TOML 原文。
  source      TEXT    NOT NULL,
  -- 是否带有效签名。
  signed      INTEGER NOT NULL CHECK (signed IN (0, 1)),
  -- 签名密钥的标识（公钥指纹）；没有签名时为空。
  key_id      TEXT,
  -- 是否启用（样例失败或编译失败的包可以导入、不能启用）。
  enabled     INTEGER NOT NULL CHECK (enabled IN (0, 1)),
  -- 规则数。
  rules       INTEGER NOT NULL CHECK (rules >= 0),
  -- 创建该记录的客户端 ID 与 HLC 时间戳。
  created_by  TEXT    NOT NULL,
  created_hlc INTEGER NOT NULL CHECK (created_hlc >= 0),
  -- 最后修改的客户端 ID 与 HLC 时间戳；没有修改过为空。
  updated_by  TEXT,
  updated_hlc INTEGER,
  -- 墓碑。
  deleted     INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1))
) STRICT;

-- 内置或导入的整包 / 单条规则的启停（R 类）：rule_ref 为 <包 ID> 或 <包 ID>/<规则 ID>。
CREATE TABLE ext_rule_override (
  -- 整包或单条规则的引用。
  rule_ref    TEXT    PRIMARY KEY,
  -- 是否启用。
  enabled     INTEGER NOT NULL CHECK (enabled IN (0, 1)),
  -- 创建该记录的客户端 ID 与 HLC 时间戳。
  created_by  TEXT    NOT NULL,
  created_hlc INTEGER NOT NULL CHECK (created_hlc >= 0),
  -- 最后修改的客户端 ID 与 HLC 时间戳；没有修改过为空。
  updated_by  TEXT,
  updated_hlc INTEGER,
  -- 墓碑。
  deleted     INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1))
) STRICT, WITHOUT ROWID;

-- 全局词典（R 类）：列与 ext_project_dict 相同。
CREATE TABLE ext_dictionary (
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
