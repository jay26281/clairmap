-- 语义分析（llm 模块，global.db，ADR-0041 D107–D109）：本机的模型配置。L 类（本机状态：不同步、不随项目导出）。
-- 模型配置是本机的、跨项目的：同一台机器上的项目共用。API Key 与口令本一样放在加密的全局库里（SQLCipher，红线 8），
-- 只经标准输入或环境变量交给核心（LLM-001），不进审计细节、日志、错误信息与命令输出。
-- 枚举型文本列不加 CHECK（取值由应用层校验，与其他模块一致）。一经发布不得修改；结构变化另起 0002。

CREATE TABLE llm_config (
  -- 配置 ID（UUIDv7，加入时生成；--replace 覆盖同名配置时换新 ID）。
  config_id      TEXT    PRIMARY KEY,
  -- 配置名（用户起的，[A-Za-z0-9._-]，1–64 个字符；审计细节里用它指代配置）。
  name           TEXT    NOT NULL CHECK (length(name) BETWEEN 1 AND 64),
  -- 判重用的小写配置名。
  name_key       TEXT    NOT NULL,
  -- 协议：openai / anthropic。
  protocol       TEXT    NOT NULL,
  -- Base URL（规范化后：小写主机，没有末尾的 /，没有用户信息、查询与片段）。
  base_url       TEXT    NOT NULL,
  -- 模型名（发给服务的 model 字段）。
  model          TEXT    NOT NULL CHECK (length(model) BETWEEN 1 AND 256),
  -- 去向类别：local / self-hosted / online（D107）。
  kind           TEXT    NOT NULL,
  -- 去向类别是否由用户声明（--kind）；未声明时按地址推断。
  kind_declared  INTEGER NOT NULL CHECK (kind_declared IN (0, 1)),
  -- 能力档位（1–4）；还没测过且没有指定时为空。
  tier           INTEGER CHECK (tier BETWEEN 1 AND 4),
  -- 档位来源：probe / manual / online；没有档位时为空。
  tier_source    TEXT,
  -- 结构化输出的方式：json_schema / tool_schema / strict_parse；没测过为空。
  structured     TEXT,
  -- 测得的速度（千分之一 token/秒，整数存）；没测过为空。
  prompt_mtps    INTEGER CHECK (prompt_mtps >= 0),
  generate_mtps  INTEGER CHECK (generate_mtps >= 0),
  -- 测得的可用上下文长度（token）；没测过为空。
  context_tokens INTEGER CHECK (context_tokens >= 0),
  -- API Key 的 UTF-8 字节；没有为空。
  api_key        BLOB    CHECK (api_key IS NULL OR length(api_key) BETWEEN 1 AND 4096),
  -- 是否默认配置（至多一条，由下面的部分唯一索引保证）。
  is_default     INTEGER NOT NULL DEFAULT 0 CHECK (is_default IN (0, 1)),
  created_hlc    INTEGER NOT NULL CHECK (created_hlc > 0),
  -- 最近一次 llm test 的时间；没测过为空。
  tested_hlc     INTEGER
) STRICT, WITHOUT ROWID;
CREATE UNIQUE INDEX llm_config_name ON llm_config(name_key);
CREATE UNIQUE INDEX llm_config_default ON llm_config(is_default) WHERE is_default = 1;
