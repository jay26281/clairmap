# 插件规范 v1（初稿）

> 对应需求：PLG-001–PLG-006、SBX-001、SBX-006。Schema：`plugin.manifest`、`plugin.initialize-params`、`plugin.process-params`、`plugin.process-result`。

## 1. 插件类型

| 类型 | 输入 | 输出 | 例子 |
|---|---|---|---|
| `parser` | 文件字节（base64）与格式提示 | IR 文档（`ir.document`） | 长尾格式解析 |
| `extractor` | 一组块 | 提及与候选关系 | 资产清单、权限矩阵（PLG-004、PLG-005） |
| `enricher` | 实体 | 属性与候选关系 | 资产重要性判定 |
| `exporter` | 查询结果 | 文件字节（base64） | 定制报表 |
| `risk_rule` | 实体与关系图 | 发现 | 风险规则（GRF-002） |

插件只返回 JSON，由核心按 Schema 校验后落库；插件不直接访问数据库（PLG-002）。

`risk_rule`（ADR-0053 D183）：内置的风险规则不经插件，是核心进程内的检测器加声明式风险规则包（findings.md 第 7 节）。插件形态留给第三方与用户自己的逻辑（M3 起）：输入是图谱的只读快照，输出发现草稿（契约 `risk.finding-draft`），核心严格校验后落库、标来源“插件”，与内置检测器同一套发现 ID、证据引用与生命周期。

## 2. 清单 `plugin.toml`

| 字段 | 说明 |
|---|---|
| `manifest_version` | 清单格式版本，当前为 1 |
| `id` | 全局唯一 ID，反向域名形式，如 `clairmap.asset-inventory` |
| `name`、`version`、`description` | 名称、语义化版本、说明 |
| `kinds` | 插件类型，可多个 |
| `api_version` | 兼容的插件接口主版本 |
| `entry` | 入口命令（相对插件目录的路径）与参数 |
| `accepts` | 解析器：支持的格式；抽取器：适用的块类型或表格特征 |
| `permissions` | 申请的权限。v1 只定义 `llm_request`（经核心代为调用模型，M2），其余一律不授予 |
| `sha256` | 入口文件的 SHA-256，加载前校验 |
| `signature` | 官方插件的签名（Ed25519） |
| `limits` | 申请的内存、超时与输出上限，不得超过全局上限（`sandbox.memory_mb`、`sandbox.timeout_secs`、`sandbox.max_output_mb`） |

```toml
manifest_version = 1
id = "clairmap.asset-inventory"
name = "资产清单解析"
version = "0.1.0"
kinds = ["extractor"]
api_version = 1
accepts = ["table"]
sha256 = "<入口文件的 SHA-256>"

[entry]
command = "bin/asset-inventory"
args = []
```

## 3. 协议

- JSON-RPC 2.0，经插件进程的 stdin / stdout 交换，每条消息一行 JSON（以 `\n` 分隔，消息内不含换行）。stderr 只用于插件自身的诊断输出，只计字节数，不经脱敏层记录。
- 方法：

| 方法 | 方向 | 参数 / 结果 |
|---|---|---|
| `initialize` | 核心 → 插件 | `plugin.initialize-params`；插件返回自身版本与实际支持的类型 |
| `process` | 核心 → 插件 | `plugin.process-params` → `plugin.process-result` |
| `cancel` | 核心 → 插件（通知） | `task_id` |
| `shutdown` | 核心 → 插件 | 无；插件清理后退出 |
| `progress` | 插件 → 核心（通知） | `task_id`、已完成比例 |

- `process` 的 `input` 与 `output` 按插件类型对应第 1 节的数据结构；核心校验 `output`，未知字段、超限或类型不符一律判为失败（SBX-006）。
- 三种消息（请求、结果、通知）都拒绝未知字段。
- 字节内容用 base64 编码；单条消息上限 8 MiB，超出是协议违规，终止插件，不截断。

## 4. 生命周期

安装（拷贝到 `plugins/<id>/<version>/`）→ 校验 `sha256` 与签名 → 用户显式信任未签名的第三方插件，并查看其申请的权限（PLG-003）→ 启用 → 每个任务启动一个插件进程，插件进程就是一种由核心启动的 worker（与解析 worker 同等隔离：无网络、无文件系统）→ `initialize` → 一次 `process`（一次初始化、一个任务，适用于全部插件类型）→ `shutdown` 或超时强杀。Windows 上插件可执行文件不在 WER 排除登记里时，该插件不留转储这一项拿不到，怎样满足随插件切片定。

## 5. 兼容性

- `api_version` 主版本不同的插件拒绝加载。
- 新增可选字段不升主版本；插件应忽略看不懂的输入字段，核心对插件输出则严格校验。
- 插件开发套件（PLG-006）提供：清单与消息的 Schema、偏移换算函数（ir.md 第 6 节）、本地调试器，以及兼容性测试。
