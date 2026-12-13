# 规范文档集

> 状态：v1 初稿（M0），待评审（ARC-008）。
> 字段级定义以 `schemas/` 中由 `clairmap-contracts` 生成的 JSON Schema 为准；本目录描述概念、规则与约束。二者冲突时以 Schema 为准，并修正文档。

| 规范 | 内容 | 主要需求 | Schema |
|---|---|---|---|
| [crypto.md](crypto.md) | 密钥层级、密钥文件、数据目录、对象与数据库加密、算法套件、删除 | SEC-*、PLT-005/006/007 | `keystore.*` |
| [storage.md](storage.md) | 加密库与表约定、记录元数据、唯一写入口与审计、迁移、静态规则（`cargo xtask arch`） | SEC-005/006、ARC-005/009、LOG-001–003、NFR-005/006 | — |
| [ingest.md](ingest.md) | 导入与加密对象存储：标识派生、对象写入协议与崩溃一致性、请求与根路径、判定与原因码、批次与续导、随手记、名称不可信 | ING-001–008、ING-010–012、NTE-001/002、SEC-004/006/011、NFR-005 | `cli.import-*`、`cli.batch-*`、`cli.doc-*`、`cli.note-add-*` |
| [ir.md](ir.md) | 文档中间表示：块、定位、偏移、块 ID、质量标记 | PRS-001/002/004/005/007/009/010/011 | `ir.document` |
| [ontology.md](ontology.md) | 实体与关系类型、ID 规则、规范化、提及、证据、决定 | ERS-001–006、ERS-010、EXT-005–EXT-008、EXT-012、EXT-013、LLM-004、GRF-001、GRF-002 | `ontology.*` |
| [sandbox.md](sandbox.md) | 沙箱能力与等级、worker 生命周期、核心与 worker 的协议、按范围读取、输出校验、任务状态机与尝试记录、init 与 doctor 的沙箱步骤 | SBX-*、LOG-005、PRS-013 | `worker.*` |
| [plugin.md](plugin.md) | 插件类型、清单、协议、生命周期、隔离 | PLG-001–006 | `plugin.*` |
| [rule-pack.md](rule-pack.md) | 规则包格式、匹配器、校验器、样例、加载检查与限额、签名、内置包与写法约束 | EXT-001–006、EXT-011、EXT-012、EXT-013 | `rules.pack` |
| [log-events.md](log-events.md) | 审计事件、哈希链、检查点、脱敏、处理记录 | LOG-001–008 | `log.audit-event` |
| [findings.md](findings.md) | 风险发现：九类发现的判定口径、数据模型与稳定 ID、置信度与评分、生命周期与人工处置、风险规则包、增量计算、导出与评测 | GRF-002/003/007/008、RPT-001/002 | `cli.finding-*`、`risk.pack`、`rsk.decision-envelope` |
| [command-api.md](command-api.md) | 命令模型、JSON 输出、错误码与退出码、交互规则 | PLT-009、ARC-007、MCP-002 | `cli.*` |
| [gui.md](gui.md) | 桌面界面：信息架构、页面、交互、安全相关的呈现、视觉系统、扩展机制、分期（v1 初稿，2026-12-07） | PLT-004、PLT-017、PRV-*、ING-015/016、NTE-006/007、GRF-005、ERS-008、LOG-007、SEC-008/012 | — |
| [sync.md](sync.md) | 可同步数据设计（M1 起遵守）；同步协议提纲（M4 前定稿） | ARC-009、SYN-* | `ontology.decision-op` |

## 通用约定

- **编码**：UTF-8，无 BOM；行尾 LF。
- **时间**：RFC 3339、UTC、毫秒精度，如 `2026-11-28T08:30:00.000Z`。需要跨端排序的地方另带 HLC 时间戳（见 sync.md）。
- **哈希与签名的输入**：JSON 先按 RFC 8785（JCS）规范化再计算；字段拼接用 `0x00` 分隔。
- **ID 前缀**：文档 `doc_`、出处 `prv_`、块 `blk_`、提及 `men_`、文档标签 `dtg_`、实体 `ent_`、关系 `rel_`、发现 `fnd_`，后接 32 位小写十六进制（128 位）。项目、客户端、操作、批次、笔记、任务、审计事件使用 UUIDv7 的标准文本形式。
- **版本**：每个契约有主版本号，Schema 文件名为 `<名称>.v<主版本>.schema.json`，`$id` 为 `urn:clairmap:schema:<名称>:v<主版本>`。
  - 新增可选字段：不升主版本。
  - 删除字段、改变类型或含义：升主版本，保留旧版 Schema，并提供数据迁移（NFR-006）。
- **不可信输入**：worker 输出、插件输出、模型输出、导入的规则包与配置文件，解析时拒绝未知字段，校验失败即视为失败并告警（SBX-006）；worker 输出的分层规则见 sandbox.md 第 11 节。
