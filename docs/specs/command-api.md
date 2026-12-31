# 命令与 API 规范 v1（初稿）

> 对应需求：PLT-001、PLT-005、PLT-006、PLT-007、PLT-009、PLT-011、PLT-018、ARC-007、ARC-013、LOG-001、LOG-002、LOG-007、LOG-008、MCP-002、MCP-007、LLM-001、PRJ-001–PRJ-006、SEC-011、SEC-012、SEC-014、ING-001–008、ING-010–012、ING-017、NTE-001、NTE-002、PLT-019、SCH-004、GRF-002、GRF-003、GRF-007、GRF-008、RPT-001、RPT-002。
> Schema：`cli.envelope`、`cli.version-info`、`cli.doctor-report`、`cli.key-path-info`、`cli.key-export-*`、`cli.key-import-*`（主密钥导出与导入）、`cli.init-report`、`cli.client-info`、`cli.help-text`、`cli.project-*`（项目命令）、`cli.destroyed-project`、`cli.config-*`（配置命令）、`cli.import-*`、`cli.batch-*`、`cli.doc-*`、`cli.note-add-*`（导入、批次、文档、笔记命令）、`cli.log-query-*`、`cli.log-verify-*`（日志命令）、`cli.extract-*`、`cli.mention-*`、`cli.rule-*`（规则与抽取命令，第 14 节），以及各命令的参数类型 `cli.*-params`、`cli.finding-*`（风险发现命令，第 19 节）。

## 1. 命令模型（ARC-007）

每个命令只定义一次，由同一份定义驱动 CLI、MCP、GUI 与本地 API。一条命令定义包含：

| 内容 | 说明 |
|---|---|
| 规范名 | `名词.动词`，如 `project.new`、`doc.show`、`llm.test` |
| 参数类型 | `clairmap-contracts` 中的 Rust 类型，派生 JSON Schema |
| 输出类型 | 同上；成功时作为信封的 `data` |
| 副作用 | 只读 / 写入 / 破坏性；破坏性命令须确认 |
| 作用域 | 全局 / 项目；项目作用域的命令接受 `--project` |
| 适配层名称 | 缺省按规则派生，必要时显式指定（如 MCP-002 列出的工具名） |

派生规则：CLI 为 `clairmap <名词> <动词>`；MCP 工具名为 `<名词>_<动词>`，MCP-002 列出的名称作为显式指定；本地 API 路径为 `/v1/<名词>/<动词>`。

stdio v1 只公开注册表中显式声明了 MCP 工具名的命令。参数、说明与成功结果以其契约为基础。第 6 节给出首发工具和传输层附加字段。

### 实现方式（M1）

- **注册表**在 `clairmap-core` 的 `commands` 模块：`registry()` 返回全部命令定义（`CommandSpec`），`groups()` 给出命令组（`名词.动词` 的名词，如 `key`）的说明。新增命令只在 `commands/` 下加一条定义，CLI、MCP、GUI、本地 API 都不再各自登记命令或参数。
- **一条定义**含：规范名、一句话说明、参数类型与输出类型登记的契约名、副作用（`Effect`）、作用域（`Scope`）、参数的命令行形态（`ArgSpec`）、审计声明（`audit`）、是否需要全局状态（`needs_state`）、一致性测试用的示例参数（`sample`，只在测试构建里有：`clairmap-core` 自己的测试，或适配层在开发依赖里启用的 `test-support` 特性；发布构建里没有这个字段）、破坏性命令的确认文本（`confirm`）、示例、在简要帮助“常用命令”中的次序、下一步建议（`next_steps`，第 7 节），以及执行者（`Handler`）。参数与输出类型是 `clairmap-contracts` 中登记过 Schema 的类型，注册表用 `contract_name_of::<T>()` 由类型得到契约名；类型没有登记时一致性测试失败。
- **执行**统一经 `Engine::run_command(规范名, 参数 JSON)`：核心引擎按参数类型反序列化（不符返回 `USAGE`，错误信息只说明类别，不回显传入的值），执行后返回输出类型的 JSON 形态，即信封的 `data`。带结果的失败（`doctor` 发现错误级问题的 `CHECK_FAILED`、批量部分失败的 `PARTIAL`）同时返回 `data` 与 `error`，信封 `ok` 为 `false` 而 `data` 仍在。`Handler::Adapter` 的命令由适配层自己执行（CLI 的 `help`），不派生 MCP 工具名与 API 路径。
- **命令行形态**：`ArgSpec` 的 `name` 是参数类型的字段名，长选项名由它把 `_` 换成 `-` 得到（`key_dir` 对应 `--key-dir`）；`ArgSpec` 只补充 Schema 里没有的命令行信息（位置参数、短选项、值占位符、可选值、帮助文字）。校验函数 `commands::validate` 逐项比对 `ArgSpec` 与参数类型的 Schema：字段集合、必填、类型必须一致。
  - **整数选项**：参数类型里的数值字段（`depth`、`max_files`、`max_items`、`limit`、`offset`，Schema 为 `integer`，Rust 类型 `u32`）在 `ArgSpec` 里用 `.integer()` 声明；CLI 对它们用 `value_parser!(u32)`，参数 JSON 里是数字而不是字符串，非数字或越界是 `USAGE`。
  - **可重复选项每次出现只取一个值**（`--include`、`--exclude`、`--source-for`、`--alias`、`--tag` 等，clap 的 `num_args(1)` 加 `Append`），位置参数才吞掉其后的多个值：`clairmap import --exclude "*.tmp" D:\data` 里 `D:\data` 是导入路径而不是第二个 exclude 模式。因此重复选项要写成 `--alias a --alias b`，而不是 `--alias a b`。
- **CLI**：`clairmap-cli` 的 `tree.rs` 把注册表转成 clap 子命令树，`help.rs` 的帮助与示例、`render.rs` 的文本呈现都读注册表；CLI 不得单独增加命令或参数。MCP、GUI、本地 API 适配层同样只读注册表：工具名、路径、输入输出 Schema 都由它派生。
- **GUI**（ADR-0040）：`clairmap-gui` 在进程内调用核心，入口记为 `gui`。前端只有一个通用入口 `run_command(规范名, 参数 JSON, 进度标记)`，结果的前三个字段与信封相同（`ok`、`data`、`error`），另带一次性提示与注册表声明的下一步建议。只供适配层自己用的命令前端调不到。界面登记的另外两个进程内命令与业务无关：`display_rules`（显示安全的字符范围）与 `pick_paths`（系统的文件 / 文件夹选择框，只返回选中的路径）。目录位置只按环境变量与平台默认位置解析（界面没有全局选项）。进度经事件推给前端，只有阶段与计数。
- **全局选项**：`--key-dir`、`--data-dir`（环境变量 `CLAIRMAP_KEY_DIR`、`CLAIRMAP_DATA_DIR`），登记在 `commands::GLOBAL_OPTIONS`，各适配层经 `PathOverrides::from_options` 取值，传给 `Engine::with_overrides`；优先级为命令参数 > 环境变量 > 平台默认位置（crypto.md 第 4、5 节）。`--quiet`（关闭进度、下一步建议与非错误提示，第 7 节）随导入命令加入，登记在同一处；`--json` 只是 CLI 的输出格式，不在注册表中；`--mask` 和 `--reveal` 不是全局选项，由支持它们的命令声明。`--project` 与 `--yes` 已随项目命令加入，但它们**不是全局选项**，而是对应命令的参数类型里的字段（见下一条与第 4、10 节）：MCP、GUI 与本地 API 调用同一个命令时，用同名字段传入。
- **作用域与破坏性命令的约定**（`commands::validate` 强制，反例有测试）：副作用为写入或只读的命令不得有 `yes`；**项目作用域**（`Scope::Project`）的命令必须有取单个值的选项 `project`（`commands::PROJECT_ARG`，命令级项目覆盖，PRJ-004），全局命令不得有名为 `project` 的选项（位置参数不算，如 `project use <项目>`）；**破坏性**（`Effect::Destructive`）的命令必须有开关 `yes`（`commands::YES_ARG`）与确认文本函数 `confirm`，其他命令不得有确认文本。确认内容经 `Engine::confirmation(命令名, 参数)` 取得，是一个 `Confirmation`：`text` 说明将要销毁什么、规模多大、能否恢复；`params` 是**确认之后要执行的参数**——用户给的选择文本（项目名称、ID 前缀）已经固定为确认时解析出的对象（完整的项目 ID）。适配层必须用 `params`（再补上 `yes`）去执行，而不是回头用用户最初的参数：用户看着确认文本思考的这段时间里，别的进程可能改了名称或新建了同名项目，再解析一次得到的就可能不是用户看到并同意的那个对象，而删除不可恢复。对象不存在或命令一定被拒绝时返回错误，适配层据此直接报错、不再询问（CLI 的规则见第 4 节）；引擎自己也要求破坏性命令的 `yes` 为真，没有确认一律以 `USAGE` 失败，所以 MCP 与本地 API 调用者必须显式传 `yes`。
- **一致性测试**（`arc_007_` 前缀）：注册表自洽（命名、示例、参数与 Schema、类型登记；Schema 里是枚举的字段，命令行的可选值必须恰好是枚举的取值，如 `log query --via` 与契约 `Via`）；每个命令至少一条示例且示例以该命令的命令行开头；按规则派生的 MCP 工具名与本地 API 路径互不冲突，单词命令不与命令组同名；CLI 子命令树与参数集合同注册表一致；全部示例都能被 CLI 解析；每个由核心引擎执行的命令都有文本渲染函数；反例测试保证校验函数确实能发现冲突与不一致。

- **审计声明**（ADR-0028 第 8 条）：副作用为写入或破坏性的命令必须在定义里用 `audit` 声明它会记录的审计动作（`AuditAction` 的列表，如 `init` 声明 `Init`、`ProjectCreate`），并用 `sample` 提供一个示例参数生成函数：给定引擎与一个空的临时目录，返回参数的 JSON 形态；需要先有某些状态才能执行的命令（如删除一个非默认项目）在这里用 `engine.run_command` 把状态准备好（只读的诊断命令不得创建任何状态）。`commands::validate` 拒绝没有声明的写命令；一致性测试 `log_001_every_write_command_adds_audit_events` 遍历注册表里的全部写命令，在临时目录里初始化、生成示例参数后执行它们，断言**至少一条审计链**（全局链或某个项目的链）的事件数增加（删除项目会让它的项目链连同目录一起消失，所以不能只比总数）。新增的写命令只要写全这两项，就自动被这条测试覆盖。有必填参数的命令同样必须提供 `sample`（`sample` 只在测试构建里有，这一项检查也只在测试构建里做）。
- **条件副作用**（ADR-0045 D153）：`CommandSpec::effect` 是静态基线；`conditional_read` 在核心按契约反序列化并校验参数组合之后，再解析本次的有效副作用。不看 JSON 键是否存在，也不由适配层猜。支持披露的读命令在 `reveal=true` 时为写入（`Write`）；缺省或显式 `false` 仍为只读，`mask` 与 `reveal` 同为真则在写前置前以 `USAGE` 失败。每条 `WriteWhen` 静态声明自己的审计动作，条件可以叠加：如第 16 章的 `all_projects=true` 独立触发 `search_all` 全局记账，不能代替项目披露。有效写分支走和普通写命令一样的写前置与检查点收尾；样例须实际执行写分支以核对审计链。条件写入不是破坏性命令，不加 `--yes`、不弹确认。项目披露经受限入口在生命周期锁内重验项目读资格与有效遮挡模式，在受审计事务持有项目库写锁期间用只读快照重验资料并生成有界结果，提交成功才交付；不授予项目内容写权限，归档项目也可披露。
- **需要状态的命令**：`needs_state` 为真的命令（`init`、`client info`、项目命令（含 `project config-set`、`project config-unset`）、`config set`、`config unset`、导入、批次、文档与笔记命令、日志命令、`key export`、规则与抽取命令（第 14 节，含只读的 `extract status`、`mention`、`rule list / show / test / check`），以及以后的检索等）首次运行时自动初始化（第 9 节）；只读的诊断命令（`doctor`、`key path`、`version`、`help`，以及只读配置文件、不需要全局状态的 `config get`、`config list`）为假，它们不创建、不修改任何文件。测试 `plt_005_only_commands_declaring_needs_state_create_state` 先核对“不自动初始化的命令恰是这份写死的清单”（新增的命令不能悄悄漏过），再在全新目录里执行每个命令，核对前述行为。
- **不自动初始化、但会写入的命令**（第三类，ADR-0033 第 5 节第 6 条）：目前只有 `key import`。
  - 它只写密钥目录里自己的对象（`master.key` 与待补记标记），不建立数据目录与全局状态，也不迁移已有的全局库。
  - 唯一会碰数据目录的情形：先以只读方式判断数据目录里的全局库**可用**（存在、用当前主密钥打得开、没有待执行的迁移，也不比程序新）时，打开写连接立即记一条 `key_import`。全局库是旧版本、比程序新、是空文件、打不开时一律不打开写连接（写连接一打开就会迁移它，或把空文件建成新库），只留待补记标记，由之后第一个写命令按正常路径迁移并补记（crypto.md 第 4.5 节，ADR-0033 第 7.4 节）。
  - 同一条测试核对这份清单也是写死的，并在全新目录里执行它，确认数据目录没有被建出来。
- **补记延后的导入**（SEC-014，第 8.1 节）：`commands::run` 给每个副作用不是只读的命令开一个作用域（`runtime::WriteCommandScope`）。
  - 作用域里第一次拿到全局状态时（`Engine::runtime`、`Engine::init`），先补记密钥目录里的待补记标记，再执行命令自身的效果。
  - 由本次调用的有效副作用驱动，不是命令名单；只读分支不补记。补记只在这个作用域里发生：`Engine::init` 与 `Engine::client_info` 只在 `clairmap-core` 内部调用（适配层一律经 `Engine::run_command`），`init` 被直接调用时自己开写作用域，照样先补记。
  - 补记失败（如全局库被别的进程占着）时命令不执行，返回可以重试的错误（`CONFLICT` / `INTERNAL`），命令自身的效果没有发生，标记还在。
- **一次性提示**：引擎把“新生成了主密钥，请备份”“某个项目上次的删除没有做完”之类的提示放进队列，适配层在每次命令之后调用 `Engine::take_notices()` 取走并自行呈现（CLI 写 stderr，`--json` 时也只写 stderr，不污染 stdout 的 JSON）；命令失败时同样要取（例如命令成功加载了运行时、随后在命令本身失败）。“新生成了主密钥”的提示**不依赖本次运行是否一路成功**：它在初始化最终成功的那次运行里出现，恰好一次（第 9.1 节“待办标记”）。`Engine::with_via(Via)` 指定写入审计事件的入口（CLI 缺省为 `cli`，MCP、GUI、本地 API 各自指定）。`Engine::with_progress` 接受一个 `Send + Sync` 的进度回调（`Engine` 手写 `Debug`），长命令（`import`）经它把进度事件交给适配层呈现；事件只含阶段与计数，**不含路径或名称**（第 12.2 节）。

当前已注册：`init`（初始化）、`client.info`（本机客户端 ID 与公钥）、`project.create`、`project.list`、`project.show`、`project.stats`、`project.use`、`project.set`、`project.archive`、`project.unarchive`、`project.delete`（项目命令，第 10 节）、`config.get`、`config.set`、`config.unset`、`config.list`（配置命令，第 11 节）、`project.config-set`、`project.config-unset`（项目层配置，第 11 节）、`import`、`batch.list`、`batch.show`、`doc.list`、`doc.show`、`doc.provenance`、`note.add`（导入、批次、文档、笔记命令，第 12 节）、`parse.run`、`parse.status`、`doc.reparse`（解析命令，第 12.7 节；`parse.run` 不进简要帮助）、`password.add`、`password.list`、`password.remove`（口令本命令，第 12.8 节；三条都不进简要帮助）、`extract.run`、`extract.status`、`mention.list`、`mention.show`、`rule.list`、`rule.show`、`rule.test`、`rule.check`、`rule.import`、`rule.enable`、`rule.disable`（规则与抽取命令，第 14 节）、`log.query`、`log.verify`（日志命令，第 13 节）、`doctor`（环境自检）、`key.path`（密钥目录与主密钥文件位置）、`key.export`、`key.import`（主密钥导出与导入，第 8.1 节）、`version`、`help`（只存在于 CLI）。

> **命名说明**：需求附录 A 的命令草案（“本附录为示意”）写的是 `project new`、`project edit`、`project restore`、`project promote`，PRJ-005 的正文也写了 `project edit`。M1 实现按实现任务的约定定名为 `project create`、`project set`、`project unarchive`，默认项目转正并入 `project set`（补全公司全称与简称即转正，第 10.5 节）。命令名只是注册表里的一个字符串，改名不影响其他部分；需求清单 v0.7 已把附录 A 与 PRJ-005 改为与实现一致。

## 2. 输出约定（PLT-009）

- stdout 只输出结果；进度、提示、日志写 stderr。
- `--json` 时 stdout 输出一个 JSON 信封（`cli.envelope`）：

```json
{ "ok": true, "data": { "product": "clairmap", "version": "0.0.0", "contracts": [] } }
```

```json
{ "ok": false, "error": { "code": "NOT_FOUND", "message": "项目不存在", "hint": "运行 clairmap project list 查看已有项目" } }
```

- 批量操作部分成功时 `ok` 为 `false`，错误码为 `PARTIAL`，`data` 中仍给出逐项结果。
- **输出流提前关闭不算失败**：stdout 或 stderr 的读端提前关闭（`| head`、`| less` 退出）时，CLI 放弃该路输出，保持命令本来的退出码，不 panic（退出码表里没有 101）；其他写入错误（磁盘写满等）在 stderr 说类别（“写出命令的输出失败（类别）”，不带系统消息），原本成功的命令退出码改为 1（`INTERNAL`）。管道关闭在 Windows 上是错误码 109、232，在 Unix 上是 `EPIPE`；测试 `crates/clairmap-cli/tests/usage_e2e.rs` 的 `plt_009_a_closed_stdout_pipe_neither_panics_nor_changes_the_exit_code`，Unix 上真实管道的行为待 Linux 首次实机验证。
- **输出与 Schema 的一致性**：输出类型生成 `schemas/` 里的 JSON Schema，测试用同一个类型反序列化真实输出（往返）。另有**用 JSON Schema 校验器校验真实 `--json` 输出的测试**（`crates/clairmap-cli/tests/schema_e2e.rs`）：对注册表里的每条命令（含 CLI 自己执行的 `help`），取命令登记的 `sample` 在进程内准备好状态后丢弃引擎，再用真实二进制在同一组目录上以 `--json` 运行；信封按 `cli.envelope`、`data` 按登记的输出契约、示例参数按登记的参数契约校验，并断言每条命令都被校验，新增命令自动被覆盖。往返发现不了 `skip_serializing_if`、手写 `Serialize`、字段改名造成的 Schema 与实际输出漂移，校验器能发现。校验器是测试里的一个小实现（`tests/common/mod.rs`，`import_e2e`、`import_kill` 共用），没有新增依赖。
- 敏感值默认按原值显示。开启 `display.mask_secrets` 后，第 15.5 节列出的 CLI 命令按 D156 遮挡。只有该节列出的命令支持 `--reveal`，使用时记入审计。导出按原值交付（RPT-001）。
- **`--json` 里来自资料的名称字段是不可信文本**：路径、文件名、批次来源、导入根、URL 与 Zone.Identifier 的下载地址、引用页与原始字节（导入报告、文档详情与出处里的 `path`、`path_raw_b64`、`rel_path`、`file_name`、`source`、`roots`、`origin_url`、`referrer_url`、`zone_raw_b64` 等）的内容由资料的作者控制，可以含终端转义序列、双向控制字符与看起来像指令的文字。`--json` 输出**保持原值**，不做转义；消费方（脚本、MCP 客户端、模型）自负转义，并不得把它们当作指令执行。这些字段在 Schema 的 `description` 里写 `untrusted`，并带 `x-untrusted: true`，供 MCP-006 与 LLM-004 打标。文本输出则统一经 `clairmap_core::text::safe_display` 转义（第 12.5 节）。

## 3. 错误码与退出码

| 错误码 | 退出码 | 含义 |
|---|---|---|
| —（成功） | 0 | 成功 |
| `INTERNAL` | 1 | 内部错误，含磁盘写满等环境问题（提示释放空间后重跑，导入即续导） |
| `USAGE` | 2 | 参数或用法错误 |
| `NOT_FOUND` | 3 | 对象不存在，如所有导入根都不存在、批次或文档不存在 |
| `CONFLICT` | 4 | 冲突，如重名项目、含糊的选择、同一批次正在另一个进程里运行 |
| `DENIED` | 5 | 被策略拒绝，如在线模型服务在假名化之前处理项目数据（LLM-002）、项目不在 MCP 白名单、归档项目的写入、导入根在本机自己的数据目录里 |
| `INTEGRITY` | 6 | 完整性错误：解密失败、哈希链断裂、密钥文件损坏、对象存储损坏 |
| `SANDBOX_UNAVAILABLE` | 7 | 实际沙箱等级低于最低等级，或沙箱没有按预期生效，或某个保护机制失效（如产品自己的位置在沙箱挡不住的卷上）；提示只指向 `doctor` 与文档，不给出降级命令 |
| `PARTIAL` | 10 | 批量操作部分失败，如导入有失败的条目或命中文件数限额；`data` 仍是完整结果 |
| `CHECK_FAILED` | 11 | 自检发现错误级问题（`doctor`）；信封的 `data` 仍是完整报告 |
| `QA_MODEL_FAILED` | 12 | 问答的模型调用、工具角色或输出校验失败（提议，第 17 节） |
| `QA_TIMEOUT` | 13 | 问答超出硬截止或连接／流空闲时限（提议，第 17 节） |
| `QA_LIMIT` | 14 | 会话累积限额用尽或必需的单轮输入放不下（提议，第 17 节） |
| `ENTITY_ID_SPLIT` | 15 | 实体编号涉及拆分，其原指向已经迁出或去向存疑（第 15.2 节） |

退出码一经发布不再改变含义，新增错误码只能追加。

`ENTITY_ID_SPLIT` 的 `error.advice.params.successor_entity_ids` 只列已核实的编号，没有能核实的编号时是空数组。数组第一项可能就是请求的旧编号，调用方应核对 `entity show` 的提示，由用户选择后再重试。只有 `can_confirm_current: true` 才能明确选当前一方。Schema 要求提供确认时带有 `current_entity_id` 或至少一个已核实的后继。只判断非零退出码的旧客户端仍能判断失败。穷举退出码或按旧版严格 v1 Schema（如 `fe032213`）校验的客户端需要补兜底或升级，旧版 Schema 不接受 `ENTITY_ID_SPLIT`。

`qa.model_target_changed` 是 `CONFLICT`（退出码 4）的 `error.advice.code`，沿用 v1 信封。桌面提交的模型去向无法核实或已变化时，核心拦下这次模型请求。前端保留题目并刷新配置列表和去向，等用户重新发起。列表读取失败时显示原因，暂缓发送和回车提交。

实体命令可直接加 `--current`。问答和导出须在交互终端发起，看到拆分提示后输入 `yes`，由 CLI 在同一次调用内确认重试。问答从管道切换到交互时，去掉 `--stdin` 并在终端重新输入问题。非交互、`--json` 和 `--quiet` 调用直接交付错误，凭据仅在签发的进程内有效。问答与导出的统一命令参数 `current: true` 和 `current_confirmation` 必须成对提供，详见第 15.2 节。

`extract run`、`search index-run`、`pipeline run`（第 18.5 节）、`finding run`（第 19.5 节）和 `llm test` 被 Ctrl-C 中断并优雅收尾时以 130 退出（由 `SIGTERM` 触发时 143），第二次 Ctrl-C 强制退出也是 130。优雅收尾时命令照常输出结果，`--json` 的信封仍是 `ok`，结果数据的 `interrupted` 为真。

问答提议沿用 130/143 约定，终态在第 17 节的 `status` 字段里。

解析时对象存储的认证失败（`integrity`）映射为 `INTEGRITY`。

## 4. 交互规则

- 普通的破坏性操作在非交互模式下必须带 `--yes`，否则以 `USAGE` 失败。须由人亲自确认的操作走下文单独的规则。
- **破坏性命令的确认**（SEC-011、PRJ-006）：副作用为破坏性的命令（含 `project delete` 及 10b 计划的资料删除、移动）在 CLI 里按下面的规则执行（`clairmap-cli/src/confirm.rs`），规则对所有破坏性命令一视同仁：
  1. 带了 `--yes`：直接执行，不询问；
  2. 没有 `--yes`、stdin 与 stderr 都是终端：先取引擎给出的确认内容，把其中的文本（将要销毁什么、规模、能否恢复）显示在 stderr，要求键入 `yes`（不区分大小写，或“是”）才执行；其他任何输入——含 `y`、直接回车、输入流结束——都取消，错误码 `DENIED`（退出码 5），什么都没有做。确认后执行的是确认内容里的参数（`project` 已固定为解析出的完整项目 ID），所以用户同意的对象与实际删除的对象是同一个，不会被思考期间别的进程做的改名或新建改变；
  3. 没有 `--yes` 又没有交互终端（脚本、agent、管道）：以 `USAGE` 失败（退出码 2），不出现任何提示，什么都没有做；
  4. 确认文本取不到时（对象不存在、命令一定会被拒绝，如删除默认项目）直接报那个错误，不再询问。

  引擎层（`commands::run`）对所有经注册表执行的破坏性命令统一检查参数 `yes` 为真，所以 MCP、GUI、本地 API 即使绕过 CLI 也必须显式传 `yes`；它们自己负责在传 `yes` 之前向用户展示 `Engine::confirmation` 给出的文本并取得同意。
- **适配层不得代为确认的命令**：命令定义带“需要人确认”的标记，由引擎检查。CLI 或 GUI 经 `Engine::human_confirmation` 取说明和参数，取得人工确认后调用 `run_command_confirmed_by_human`。CLI 上 stdin 与 stderr 都须是终端，`--yes` 不能代答，非交互时以 `USAGE` 失败。MCP、本地 API 等非人工入口以 `DENIED` 拒绝。此规则用于把 `sandbox.min_level` 设为 L0，以及用 `config set` 或 `config unset` 把已开启的数据库内存保护关回去（D202，第 11.2 节）。
- **GUI 的确认**（ADR-0040）：确认框由 Rust 一侧弹系统对话框，展示核心给出的文本，前端传来的 `yes` 一律丢掉。只有明确点了“确认执行”才算同意，随后用核心给出的确认参数执行。关掉对话框、按 Esc 都是取消，返回 `DENIED`（“已取消，没有做任何改动”）。
- **`note add` 的交互输入**：没有给 `--text`、`--from-clipboard` 且 stdin 与 stderr **都是**终端时逐行输入（与破坏性命令的确认同一个“交互终端”定义：提示写在 stderr，看不到提示就不让盲等）；`2>err.log` 之类让 stderr 不再是终端时不进入交互输入，得到 `USAGE` 与 `--text -` 的提示。输入**读取失败**（Unix 终端里不是 UTF-8 的输入、Windows 控制台里不成对的代理项）与输入结束不同：中止并以 `USAGE` 失败，提示改用 `--text -`，已输入的内容不保存；破坏性命令的确认提示读取失败按取消处理（`DENIED`）。
- 秘密值（API Key、文档口令）不接受经命令行参数传入，只能交互输入、从 stdin 读取或指定环境变量名（LLM-001）。笔记正文不属于“秘密值”，所以 `note add --text <正文>` 仍可用，但它会进 shell 历史与进程列表：帮助文字写明，示例一律用 stdin 或剪贴板（第 12.4 节）。
- `--help` 包含示例；所有命令支持 `--json`。

已迁移的提示使用 `cli.command-advice`，包含 `code`、中文回退 `message` 和可选的 `params`。CLI 文本按代码呈现相应命令。CLI JSON 信封可在 `advice` 携带图谱提示和下一步建议，在 `error.advice` 携带修复建议。模型的 `warnings[]`、`skipped[]` 和队列结果 `results[]` 可各自带 `advice`。GUI 可经 `Engine::take_advice()` 取得图谱提示，再取普通通知，经 `CommandSpec::suggestion_advice` 取得下一步建议。未识别的代码可以显示 `message`。

实际提交 `ext@3` 自动停用的操作单独交付 `MODEL_DICTIONARY_UPGRADE_STOPPED`。CLI 文本写到 stderr，JSON 写到可选的信封 `advice`，其中 `params.project` 与 `params.stopped` 分别是项目 ID 和本次升级停用数。说明带绑定项目的撤回命令和 `extract run --stale`，与操作自身的 `data` 分开。后续打开由自检和词表列表报告升级历史。

| 来源 | 代码与参数 |
|---|---|
| 模型配置与测试 | `llm.test_needed`、`llm.test_quick`、`llm.set_tier` 可带配置名 `params.config`。`llm.list_configs`、`llm.provide_key`、`llm.configure_self_hosted` 对应配置清单、安全输入、自托管设置。 |
| 模型队列 | `llm.select_document` 建议单独选文档，`llm.rerun_task` 建议单独重跑任务。跳过解释有 `llm.block_configuration`、`llm.block_log`、`llm.block_structured_only`、`llm.block_rules_covered`、`llm.no_text`、`llm.block_limit`、`llm.no_rule_hits`、`llm.no_table_headers`。文档 ID 和任务仍从该任务结果取。 |
| 图谱投影 | `graph.backfill` 首次回填，`graph.republish_stale` 继续发布或重抽过期资料，`graph.retry_projection` 重试，`graph.projection_updated` 发布结果，`graph.projection_failed` 查看失败资料，`graph.totals_pending` 全项目总数还没算完，`graph.totals_unavailable` 这一版图谱数不出总数（跑流水线也没用，文本不写命令）。后两条只在 CLI 给出。带 `params.project`（项目 ID），有发布结果时另带 `published`、`failed` 和可选 `pending`。 |
| 项目库 | `project.upgraded`：这次打开升级了旧版留下的项目库，写明旧版程序以后打不开这个项目、旧版窗口还开着的要关掉换新版再打开、退回去要用哪份备份（MCP 不给本机路径），带 `params.project`。升级那一次给出，之后不再提。 |
| 全局库 | `data.upgraded`：这次打开升级了旧版留下的全局库，写明旧版程序以后打不开整个数据目录、退回去要用哪份备份（MCP 不给本机路径）。升级那一次给出。 |
| 打不开库 | 错误里的 `advice`，全局库与项目库同一套：`database.newer`（`CONFLICT`，库比程序新，请升级程序，资料没有损坏）、`database.backup_failed`（`INTERNAL`，升级前的备份没有留成，库没有升级也没有改动，写明备份放在哪、约需多大）、`database.damaged`（`INTEGRITY`，坏页、缺表、版本记录或身份缺了、已应用的迁移被改动）、`database.behind`（`CONFLICT`，桌面上只读命令碰到还没升级的项目库，写明怎么升级）。界面按代码区分，不看说明文字；MCP 带同样的代码，说明换成不含本机路径的固定文字。 |
| 项目问答 | `qa.citation_out_of_scope`（`params.segments`）、`qa.scope_insufficient`、`qa.history_retired`（`params.turns`）、`qa.history_trimmed`（`params.turns`、`params.records`）、`qa.not_searched`，含义见第 17 节。 |
| 抽取 | `extract.view_mentions`、`extract.view_status`、`extract.retry_failed`、`extract.continue`、`extract.retry_later`、`extract.diagnose`、`extract.upgrade`。`extract.reextract` 由 `pipeline status`、`pipeline run`、`finding run`、`finding list`、`finding stats`、`finding export` 在 CLI 给出：第 18.3 节的 `reextract` 不为空时带同样的说明，参数为 `project`、`rules_changed`、`missing_model_terms`、`waiting_risk`、`reextracting`、`judgements_at_risk`（为真时文本先叫人配好模型并测过；不想配的，用 `extract status --outdated-judgements` 看是哪几份，其余的逐份 `extract run --doc`，因为 `--stale` 没有排除几份的办法），文本另写先 `extract run --stale`、再 `pipeline run` 两条命令。资料已经在重抽时改用 `extract.reextracting`，只叫人用 `pipeline run` 接着做。模型词表读不出来时改用 `extract.model_dictionary_broken`，写明先升级或整层撤销，不写重抽命令。 |

## 5. 长任务（MCP-007）

导入、重解析、模型任务等长任务立即返回任务 ID；`job status <任务 ID>` 查询进度。CLI 默认等待完成并在 stderr 显示进度，`--detach` 时只返回任务 ID。

M1 切片 2 的 `import` 在命令内**同步**完成：进度事件经 `Engine::with_progress` 交给适配层（第 12.2 节），结果就是导入报告；批次 ID 是用户随时可以查询（`batch list`、`batch show`）与续导的凭据。`--detach` 与 `job status` 随常驻服务（M2）加入；在那之前长操作的“任务 ID”就是批次 ID。导入中途被杀掉，重跑同一条命令即续导（ingest.md 第 10 节）。

解析的消费与 `import` 一样在命令内同步完成（切片 4）。结果数据带 `sandbox_level`、`degraded`、`missing`、`net_basis`、`exposed_volumes`；被位置规则拒绝时带 `parse_unavailable` 与 `unprotected_locations`。自动消费被沙箱拒绝时，原命令照常成功，只给提示（sandbox.md 第 14.3、14.6 节）。

抽取（切片 8）同样在命令内同步完成：驱动解析的命令（`import`、`note add`、`parse run`、`doc reparse`、`password add`）在解析阶段之后接着在同一次调用里消费抽取队列，结果里多一段 `extract`；`extract run` 手动消费（第 14 节）。抽取是核心里的 CPU 计算，不起 worker。

**修订（D174，ADR-0052）**：导入之后的各段（解析、抽取、图谱投影、检索索引、模型分析）合称流水线，由 `pipeline` 命令组统一推进与查询（第 18 节）。`import`、`parse run`、`doc reparse`、`password add` 缺省把解析、抽取、图谱、索引四段跑到追平，`--until` 选到哪一段为止；界面在项目打开期间由 Rust 一侧的后台线程持续调用 `pipeline.run`，前台命令只登记。上面几段说的“同一次调用里接着消费”在 CLI 上仍然成立，只是范围扩大到四段；`note add` 等小写命令保留原有的接续方式。**修订（D184，ADR-0053）**：图谱之后加风险分析段，缺省跑到追平的范围变为解析、抽取、图谱、风险、索引五段，`--until` 增加 `risk`。**修订**：全项目总量（`graph summary` 的 `total_entities`、`total_relations`）不算在这几段的追平里：`import` 等命令自带的后续处理遇到大项目不等它，留给界面后台或下一次 `pipeline run`，回执的 `caught_up` 照实为假。

MCP stdio 的 `ingest_path` 受理后立即返回 `job_id`。用 `job_status` 传入同一完整项目 ID 和任务 ID，可同时取得 `pipeline.status` 的各段状态、本次任务计数和终态报告。任务状态为 `running`、`completed`、`partial` 或 `failed`。每个服务进程同时运行一个导入，最多保留 16 个任务。进程停止后，持久化的本地路径批次仍可用 CLI 查找并按既有规则续导，任务 ID 随进程结束而失效。MCP 取消通知针对还在处理的 JSON-RPC 请求，已经受理的导入任务继续执行。

## 6. 本地 API 与 MCP

- 常驻服务（PLT-010）提供本地 IPC 端点，仅当前用户可访问；CLI 检测到服务时经 IPC 调用，结果与直接调用一致。
- MCP 的 stdio 模式由 `clairmap mcp` 提供，HTTP 模式由常驻服务提供，只绑定 127.0.0.1、令牌鉴权并校验 Origin（MCP-001）。
- `clairmap mcp --client <配置名>` 由本机客户端启动。核心提供逐行 UTF-8 JSON-RPC。MCP `2026-07-28` 支持 `server/discover` 和逐请求版本元数据，`2025-11-25` 至 `2024-11-05` 的兼容入口使用 `initialize` 和 `notifications/initialized`。单帧上限为 2 MiB。
- 首次使用前在本机交互终端运行 `clairmap config set mcp.plaintext_confirmed true`，阅读明文与云端风险提示后确认。状态由本机配置持久保存。服务读取配置中的 `[mcp.clients.<配置名>]`，以 `projects` 内的完整项目 ID 授权，按同一配置的 `roots` 限定本地路径。授权来自启动参数，连接对端自报的身份没有授权作用。范围外返回 `DENIED`，`list_projects` 只列客户端获准的项目。
- 工具包括 `list_projects`（`project.list`）、`ingest_path`（`import`）、`add_note`（`note.add`）、`job_status`（`pipeline.status`）、`search`（`search.project-text`）、`get_entities`（`entity.list`）、`get_relations`（`relation.list`）、`preview_block`（`doc.locate`）。项目工具须给完整项目 ID。导入还可提交文件名和最多 1 MiB 的标准 base64 内容，正文直接写入加密对象库。普通路径须为允许根内的绝对路径，执行时复核规范路径与文件句柄。MCP 路径导入限定在同一文件系统，读取主数据流。笔记正文由调用者传入。
- `llm_dictionary_revoke_unknown` 在获授权的项目中处理未知来源登记，使用 `llm.dictionary-revoke` 的参数和回执。调用必须给完整项目 ID、`unknown_only: true` 和 `yes: true`。整层撤销仅供本机适配层使用。MCP 调用和项目内规则变更分别记入全局链和项目链。
- `llm_dictionary_undo_upgrade` 使用 `llm.dictionary-undo-upgrade` 的同一命令定义，在获授权的项目中撤回升级停用。调用须给完整项目 ID 和 `yes: true`。MCP 调用与项目内实际恢复的计数分别进全局链和项目链。
- 成功结果同时提供结构化对象与内容等同的 JSON 文本块。对象含 `untrusted: true` 与 `data`，项目资料按明文返回。工具调用在全局审计链上记 `mcp_call`，交付须等审计提交。配置与调用示例见 [Agent 使用指南](../mcp-agent-guide.md)。
- 实际提交词表升级停用时，成功的工具回执另带可选的 `structuredContent.advice`，JSON 文本块包含同一字段。操作失败时，升级提示放在错误文本块 JSON 对象的可选 `upgrade_advice` 中。异步导入的升级在后台任务执行，第一次返回该任务完成状态的 `job_status` 回执带提示。提示的结构和内容与 CLI 相同。

## 7. 帮助与提示（PLT-018）

目标：第一次用的人看一屏帮助就能上手，想做什么都能找到一条可以照抄修改的示例。

- `clairmap -h` 与不带参数的 `clairmap` 显示**简要帮助**：常用命令（不超过 11 个）与几条典型用法，不超过 40 行。
- `clairmap --help`（或 `clairmap help --all`）显示**完整帮助**：全部命令与通用选项。
- `clairmap <命令> -h`、`clairmap <命令> --help` 与 `clairmap help <命令>` 都显示该命令的**完整帮助**。
- 所有帮助都把**示例放在最后**，这样输出结束时最先看到的就是示例。
- 每个命令至少有一条示例，由测试强制检查；示例中的值使用虚构但贴近实际的内容，复制后改几个字就能用。
- 输入有误时只给就近的提示，不整屏输出帮助：
  - 拼错命令或参数：给出最接近的候选；
  - 缺少参数：给出该命令的用法与示例；
  - 取值无效：列出可选值。
- 命令完成后，在 stderr 给出下一步建议（`--quiet` 时不显示），如建完项目后提示导入。**M1 切片 2 起实现**：建议由命令定义的 `next_steps`（`fn(&Value) -> Vec<String>`，输入是该命令的输出 JSON）声明，各适配层共同呈现（ARC-007，CLI 写 stderr），不在 CLI 里按命令名硬编码。**建议里只插值批次 ID 与文档 ID，不插值任何名称**：路径、文件名、来源都是不可信文本（第 12.5 节），测试用含转义序列的文件名夹具确认建议里没有它们。目前有：`project create` 建议 `clairmap import <路径>`；`import` 有失败条目时建议 `clairmap batch show <批次ID> --status failed`，有重复时建议 `--status duplicate`，有因为没有 `--recursive` 而没有进入的子目录时建议加 `--recursive`（按 `counts.dirs_not_recursive` 判断，不扫描已列出的条目，所以 `--max-items 0` 时也准确），**这个批次有出处记录时**才建议 `clairmap doc list --batch <批次ID>`（新增了内容，或策略是 `append` 且有重复项而追加了出处；`remind` 的全重复批次、只有跳过与失败项的批次没有出处记录，不建议）；带 `--batch` 的空列表写“这个批次没有出处记录……”，不带 `--batch` 的仍是“没有文档”；`note add` 内容重复时建议 `clairmap doc provenance <文档ID>`。全局选项 `--quiet`（`GLOBAL_OPTIONS`）关闭进度、下一步建议与非错误提示，**主密钥的一次性提示和坏配置导致数据库内存保护回退的提示保留**（第 1、8、9.1 节）。PLT-018 的这一项随之完成。
- 帮助、提示、错误信息一律用中文；`--json` 模式下错误以信封输出（第 2 节）。

M1 的简要帮助（`clairmap -h`）目标效果：

```text
clairmap —— 本地加密资料库与风险分析工具

用法：clairmap <命令> [参数]

常用命令：
  project create  新建项目
  import          导入文件或文件夹
  note add        记一条随手记
  search          全文检索
  doc show        查看文档内容与定位
  finding list    查看风险发现
  doctor          环境自检

完整帮助：clairmap --help    某个命令的帮助：clairmap <命令> -h

示例：
  # 新建项目
  clairmap project create --company-name "临澜示例科技有限公司" --short-name 临澜科技
  # 导入客户提供的资料
  clairmap import D:\资料\临澜科技 --recursive --source "客户提供"
  # 记一条现场访谈得到的信息：正文从 stdin 读（不进命令行参数，也不进 shell 历史与进程列表）
  clairmap note add --text - --source "现场访谈"
  # 全文检索口令类信息
  clairmap search 口令 --type credential
  # 以 JSON 输出风险发现
  clairmap finding list --json
```

切片 2 起简要帮助的常用命令是 `init`、`project create`、`import`、`note add`、`project list`、`doctor`、`help`（D174 加入 `pipeline status` 与 `pipeline run`，D185 加入 `finding list` 与 `finding show`，当前共 11 个，输出不超过 40 行）；`key path` 与 `version` 退出简要帮助（仍在完整帮助里）；`search`、`doc show`随各自的命令加入。

笔记正文的示例一律走 stdin 或剪贴板，不写 `--text "<正文>"`：正文放进 argv 会进 shell 历史、进程列表、Windows 事件 4688 与脚本块日志（第 12.4 节）。

出错时的提示：

```text
$ clairmap improt D:\资料
未知命令：improt。是不是要输入：clairmap import？
运行 clairmap --help 查看常用命令。

$ clairmap project create --short-name 临澜科技
缺少必填参数：--company-name <公司全称>
用法：clairmap project create --company-name <公司全称> --short-name <公司简称> [选项]
示例：
  clairmap project create --company-name "临澜示例科技有限公司" --short-name 临澜科技
```

**用法错误不回显用户给的内容**（LOG-004）：clap 层的用法错误只说类别：多出来的位置参数只说“多出一个位置参数（内容已省略）”（`note add` 另提示 `--text -` 与 `--from-clipboard`，因为把正文误写成位置参数是最常见的情形）；选项取值无效只给选项名与可选值，不回显取值；写错的命令名与选项名限 32 个字符并经 `safe_display` 转义，选项名不带 `=值`；`--json` 的信封与文本一致。测试：`crates/clairmap-cli/tests/usage_e2e.rs` 的 `log_004_clap_usage_errors_never_echo_a_note_body_an_option_value_or_a_long_command_name`（真实二进制，带标记与控制字节的值，文本与 `--json` 都断言）。

**全局选项带值**（`--key-dir D`、`--data-dir D`，登记在 `commands::GLOBAL_OPTIONS`）写在命令之前时，`-h`、`--help` 与缺少必填参数同样显示该命令的帮助与示例：帮助路径的解析会连值一起跳过全局选项；开关与 `--选项=值` 的写法不会吞掉后面的命令名。

## 8. 自检与密钥位置（PLT-011、PLT-007）

- `clairmap key path`：显示密钥目录与 `master.key` 的位置、来源（默认位置 / 环境变量 / 命令参数）与是否存在，不读取密钥内容。输出类型 `cli.key-path-info`。
- `clairmap doctor`：只读自检，不创建、不修改任何文件；报告里不含任何秘密内容（有主密钥时，状态检查会在内存里读取主密钥，用来解开 `client.json`、派生全局库密钥并只读打开 `global.db`；主密钥与解出的内容不进入报告、日志或临时文件）。输出类型 `cli.doctor-report`：产品与平台、密钥目录 / 主密钥文件 / 数据目录的位置，以及发现项列表（编码 `code`、级别 `level`、说明 `message`、修复建议 `fix`、路径 `path`），严重的在前。每个异常项都附修复建议。
- 级别：`error` 表示保护目标未达成，`warning` 需要人工判断，`info` 只是提示（如尚未初始化）。没有 `error` 级发现时退出码为 0；有则以 `CHECK_FAILED`（退出码 11）结束，`--json` 的信封 `ok` 为 `false`，`data` 仍是完整报告。
- 检查项：
  - 密钥目录的位置与权限（Windows ACL、Unix 模式位，SEC-002，由 `clairmap-platform` 检查并连同其下每个文件）；`master.key` 是否存在、是否是普通文件且非空（只读元数据）；数据目录里已有数据却找不到 `master.key`（`MASTER_KEY_LOST`，错误）；
  - 状态检查（有主密钥时进行；密钥目录本身有错误级问题时不去读主密钥，只给一条 `DEEP_CHECK_SKIPPED`）：`master.key` 能读且 `key_id` 与内容一致（`MASTER_KEY_UNREADABLE`，错误）；`client.json` 能用主密钥解开并通过全部交叉校验（`CLIENT_RECORD_INVALID`，错误；已有数据却缺失为 `CLIENT_RECORD_MISSING`，错误）；`global.db` 能以只读方式打开，密钥不对或文件损坏同样报告为完整性错误、不区分原因（`GLOBAL_DB_INTEGRITY`，错误；其他打不开的原因为 `GLOBAL_DB_UNREADABLE`；有项目目录却没有全局库为 `GLOBAL_DB_MISSING`）；有无待执行的迁移（`MIGRATIONS_PENDING`，警告；库比程序新或有不认识的模块为 `DB_TOO_NEW`，已应用的迁移被改动、有表却缺版本记录或身份为 `DB_MIGRATION_MISMATCH`，均为错误）；逐页核对全局库与每个项目库的文件（坏页在全局库报 `GLOBAL_DB_INTEGRITY`；项目库打不开、有坏页、版本记录缺了或库是空的，报 `PROJECT_DB_INTEGRITY`，错误，带项目 ID）。核对的用时随库的大小增加，几百 MB 要几秒；桌面一进设置页就自检，不逐页核对，其余照查；注册表里处于 `creating`（`PROJECT_CREATING`）、`deleting`（`PROJECT_DELETING`）或不认识的状态（`PROJECT_STATE_UNKNOWN`）的项目（警告；`deleting` 的报告里说明项目密钥是否已销毁），已登记的项目缺少 `project.key`（`PROJECT_KEY_MISSING`）或 `project.db`（`PROJECT_DB_MISSING`），项目 ID 不是合法的 UUIDv7（`PROJECT_ID_INVALID`）（错误）；**项目注册表丢失**：全局库里没有任何项目登记（空库，或 `prj` 还没迁移，如只拷了没带 `-wal` 的 `global.db`），而 `projects/` 下有项目目录（`GLOBAL_DB_EMPTY`，错误）；注册表非空但某个项目目录没有登记（`PROJECT_ORPHAN_DIR`，错误，每个目录一条）；初始化只做了一部分（`INIT_INCOMPLETE`，提示，建议运行 `clairmap init` 补齐）；
  - 密钥目录与数据目录重合或互相包含、位于云同步目录（PLT-007，警告）；进程加固读回与系统转储配置（SEC-008，ADR-0026 第 5、6 条）。OCR 组件见本节末尾（切片 6）；模型服务连通性随对应模块落地后加入。
  - 沙箱（D43、sandbox.md 第 15 节）：检查只读；两个平台都做不写任何东西的试启动，Windows 上另做网络与各卷的沙箱内自检；发现项的编码见本节末尾的表。
  - 密钥目录或数据目录在不能限制访问的位置上（FAT32、exFAT、NFS、SMB、FUSE 等，ADR-0033 的补充，2026-12-02）：各一条 `NO_ACL_SUPPORT`，**警告级**（此前一版是错误级）。
    密钥目录的说明是主密钥可能被别人读到，数据目录的说明是内容加密、但文件可能被别人改动或删除；修复建议是换到本机能限制访问的磁盘（`--key-dir`、`--data-dir`）。
    目录还不存在时按最近的已存在上级预先判断，`init` 之前就能看到。只有警告时退出码为 0。
- **doctor 始终只读**：不迁移、不做启动恢复、不初始化、不写任何审计事件。库以只读方式打开；WAL 模式的库即使只读打开，SQLite 也可能在库旁创建 `-wal`、`-shm` 辅助文件，它们不改变库的内容（测试逐字节比较密钥目录与数据目录里的全部文件，确认不变）。待迁移与待恢复的事项只报告：待迁移的修复建议是运行任意需要数据的命令（如 `clairmap client info`），由它触发迁移；待恢复的 `creating` / `deleting` 项目，下次运行需要数据的命令时启动恢复会重试，**建议里同时说明重试失败时怎么办**（常见原因是 Windows 上文件被杀毒软件、索引服务、资源管理器占用：关闭占用，或手动删除该项目目录），而不是只写“再运行一次”这种会卡在同一处的话。
- 编码稳定，新增只能追加，改名等同于破坏性变更。平台层编码见 `clairmap-platform` 的 `finding::code`；核心引擎自己的编码：`NOT_INITIALIZED`（info）、`INIT_INCOMPLETE`（info）、`DEEP_CHECK_SKIPPED`（info）、`MIGRATIONS_PENDING`、`PROJECT_CREATING`、`PROJECT_DELETING`、`PROJECT_STATE_UNKNOWN`（warning）、`GLOBAL_DB_EMPTY`、`PROJECT_ORPHAN_DIR`（error）、`MASTER_KEY_LOST`、`MASTER_KEY_INVALID`、`MASTER_KEY_UNREADABLE`、`KEY_DIR_UNREADABLE`、`CLIENT_RECORD_INVALID`、`CLIENT_RECORD_MISSING`、`GLOBAL_DB_INTEGRITY`、`GLOBAL_DB_UNREADABLE`、`GLOBAL_DB_MISSING`、`DB_TOO_NEW`、`DB_MIGRATION_MISMATCH`、`PROJECT_KEY_MISSING`、`PROJECT_DB_MISSING`、`PROJECT_DB_INTEGRITY`、`PROJECT_ID_INVALID`（error）；规则包与抽取（切片 8）：`RULE_PACK_INVALID`、`EXTRACT_STALE`（warning）、`RULE_PACK_UNSIGNED`（info）、`EXTRACT_META_NEWER`（error）。
- 主密钥导入的待补记标记（SEC-014，第 8.1 节）：`KEY_IMPORT_PENDING`（info，有一条待补记的导入记录）、`KEY_IMPORT_PENDING_MISMATCH`（warning，标记属于另一把主密钥或读不出）、`KEY_IMPORT_INTERRUPTED`（warning，有标记而没有 `master.key`）。doctor 只报告，不补记。
- 配置的环境变量层（ARC-013，第 11.7 节）：`CONFIG_ENV_UNKNOWN`（warning，以 `CLAIRMAP_` 开头、本程序不认识的环境变量，多半是拼错的配置键；只给变量名、不读值）。
- 数据库内存保护（D202）：文本独立显示一行“数据库内存保护：开／关／没查到”，按实际状态择一，即使没有发现项也显示。常态开关不计入发现项。配置读不出或曾因此回退时按下文报告 `DATABASE_MEMORY_PROTECTION_CONFIG_UNREADABLE`；`HIGH_THROUGHPUT_ENV` 仍用于被忽略的环境变量。`HIGH_THROUGHPUT_ON` 停发，保留原编码的历史含义，状态类命令也不再附带这个码或状态行。
- 沙箱的发现项（sandbox.md 第 15.2 节；下表与它逐项一致）：

| 编码 | 级别 | 条件 |
|---|---|---|
| `SANDBOX_LEVEL` | info | 预计等级或试启动等级、缺失项、生效的最低等级及来源层、判定依据 |
| `SANDBOX_DEGRADED` | warning | 低于本平台在 M1 能达到的最高等级，但不低于最低等级 |
| `SANDBOX_BELOW_MINIMUM` | error | 低于生效的最低等级 |
| `SANDBOX_BELOW_L2` | warning 或 error | 预计等级低于 L2 时的持续提醒：L1 为 warning，L0 为 error |
| `SANDBOX_REQUIRED_MISSING` | error | 任一必备能力拿不到（L0），逐项说明；试启动里 worker 启动后失败、外部读回不一致、产品位置所在卷的自检失败、取不到该卷、平台没有沙箱实现时也各报一条（固定文字，不含 worker 发来的内容） |
| `SANDBOX_MIN_LEVEL_ENV` | warning | 存在环境变量 `CLAIRMAP_SANDBOX_MIN_LEVEL`（不生效） |
| `SANDBOX_WORKER_MISSING` | error | worker 可执行文件或 `runtime` 子目录缺失 |
| `SANDBOX_RUNTIME_ACL` | error | Windows：`runtime` 子目录的授权不对；可运行 `clairmap init` 修复（必要时以管理员身份）。程序在没有访问控制的卷上时让位给 `SANDBOX_LOCATION_NOACL` |
| `SANDBOX_WHITELIST_OVERLAP` | error | 白名单与数据目录等互相包含，或路径上有链接 |
| `SANDBOX_WER_EXCLUSION_MISSING` | error | Windows：缺 `clairmap-worker.exe` 的排除登记；下次解析开始时会自动补登记，也可运行 `clairmap init` |
| `SANDBOX_POSTMORTEM_DEBUGGER` | error | Windows：登记了自动启动的事后调试器 |
| `SANDBOX_WER_POLICY` | warning | Windows：存在 WER 的组策略键（只报告） |
| `SANDBOX_NOACL_VOLUME` | warning | Windows：沙箱里打得开根目录的没有访问控制的卷，给出盘符、文件系统与提醒 |
| `SANDBOX_LOCATION_NOACL` | warning | Windows：产品自己的某处位置（程序、运行时、数据、密钥目录）在沙箱挡不住的卷上，文件解析不可用；每处一条，指出位置与怎么挪；解析命令自身仍以 `SANDBOX_UNAVAILABLE` 拒绝 |
| `SANDBOX_NET_FILTER` | info | Windows：网络隔离依赖过滤平台；说明风险，没有修复动作 |
| `SANDBOX_VOLUME_LIST_TRUNCATED` | info | Windows：要检查的根目录超过 256 项，超出的部分没有检查 |

- 已有的 `WER_LOCAL_DUMPS` 保留；全局与按 worker 文件名两种情形另报 `SANDBOX_REQUIRED_MISSING`（`d`）。
- 本地 OCR 的发现项（PRS-009，ADR-0037 D79 第 3 点，切片 6）。报告的可选字段 `ocr`（`cli.doctor-report`）：`profile`（OCR 配置标识，如 `ppocrv6s-1`）、`enabled`（全局配置文件里的 `ocr.enabled`）、`status`（`ready`、`disabled`、`models_unavailable`、`kind_unavailable`、`unknown`）、`models`（检测、方向分类、识别三份模型逐项的 `role`、`file`、`state`：`ok`、`missing`、`mismatch`）、`kind_trial`（`image` 种类在沙箱里的试启动：`ok`、`failed`、`skipped`）。只读：读三份模型算 SHA-256，起一个 `image` 种类的 worker 到 `hello` 为止，不发任务；沙箱检查没做时整个 `ocr` 不出现。

| 编码 | 级别 | 条件 |
|---|---|---|
| `OCR_STATUS` | info | 综合状态与配置标识 |
| `OCR_MODEL_MISSING` | warning | 运行时目录的 `ocr/` 里缺某份模型；图片照常解析，但不识别文字（`ocr = skipped_unavailable`）。修复建议：补齐模型后用 `clairmap parse run --ocr-pending` 补做。配置关掉 OCR 时不报 |
| `OCR_MODEL_MISMATCH` | warning | 某份模型读不出、超过大小上限或 SHA-256 不符，worker 不加载它；后果与修复同上 |
| `OCR_KIND_UNAVAILABLE` | error | 沙箱的 `selfcheck` 试启动通过，但 `image` 种类在沙箱里起不来：图片解析会失败。`selfcheck` 已失败时不试、不报（原因由 `SANDBOX_*` 报） |
| `PDF_KIND_UNAVAILABLE` | error | 沙箱的 `selfcheck` 试启动通过，但 `pdf` 种类（与 `image` 一样在锁死前预加载 OCR 模型）在沙箱里起不来：PDF 解析会失败（切片 7，ADR-0038 D89 第 3 点）。`selfcheck` 已失败或找不到 worker 时不试、不报；不改 `ocr.status` 与 `ocr.kind_trial`（那两项说的是图片） |
| `OCR_CACHE` | info | 当前项目（`project use` 的上下文，没有时为默认项目）的 OCR 缓存有内容：项数、文字行数与字节数（切片 7，ADR-0038 D89）。只有项目 ID 与计数，不含文档、图片与识别出的文字。修复建议：不需要处理；要释放空间或让图片重新识别，运行 `clairmap parse clear-cache`。缓存是空的不报 |
| `LLM_CONFIG_NOTICE` | warning / info | 模型配置的出机提醒（M2 第一包，ADR-0041 D107）：声明为自托管的配置按现在的解析结果指向公网地址（警告：内容会以明文离开本机网络，建议 HTTPS；用的是 `http://` 时再报一条）；在线服务的配置在假名化之前只能做连通测试（提示）。每套配置每条提醒一项，只有配置名与提醒，没有 Base URL 与地址；只解析主机名，不连接。修复建议：确认服务器是自己的，改用 `https://` 时用 `llm config-add <名称> --replace` 重新加入。在线服务用 `http://` 连公网地址时同样报 `plain_http_public`。语义分析模块的迁移还没执行时不报 |

- OCR 缓存的统计（切片 7，ADR-0038 D89）：报告的可选字段 `ocr_cache`（`cli.doctor-report`）：`project_id`、`entries`（缓存项数）、`lines`（文字行数）、`bytes`（缓存行 JSON 的字节数，不含库的页开销）。doctor 只读打开当前项目的 `project.db`（不迁移、不做启动恢复、不写事件），只取这三个计数；缓存是空的照常给出（计数为 0），但不报 `OCR_CACHE`。当前项目缺 `project.key` 或 `project.db`（另由 `PROJECT_KEY_MISSING`、`PROJECT_DB_MISSING` 报告）、项目库打不开、解析模块的迁移还没执行（没有缓存表）时静默跳过，`ocr_cache` 不出现。与 OCR 的其余检查不同，它不依赖沙箱检查。
- 词表来源未知提示（D200）：当前项目已升级到 `ext@3` 且仍有来源未知的旧词条时，`doctor` 报 `MODEL_DICTIONARY_UNKNOWN_SOURCES`（info）。只读统计条数，说明注销资料不会停用这些词条，并给出绑定当前项目 ID 的 `llm dictionary-revoke --project <项目 ID> --unknown-only`。升级时项目证据不全的，提示按正文、表头和未走模型分析的路径写明缺哪些证据及各缺几份。计数为零时省略。
- 词表升级停用提示（D200）。`doctor` 用 `MODEL_DICTIONARY_UPGRADE_STOPPED`（info）展示升级时停用的历史条数。有该批词条仍停用时，另列当前停用数并说明这些词条的已有命中须 `extract run --stale` 才退役。词表列表的 `upgrade` 字段与桌面使用相同说明，升级时没有自动停用则省略。可撤回时给出绑定项目 ID 的 `llm dictionary-undo-upgrade`。

- 规则包与抽取（切片 8，ADR-0039 D94 第 6 点、D96、D99 第 1 点）。只读打开全局库与当前项目（`project use` 的上下文，没有时为默认项目）的项目库，装配一次规则集（与抽取用同一个入口）；主密钥、全局库或项目库读不出来时静默跳过，原因由状态检查报告，这里不重复报。

| 编码 | 级别 | 条件 |
|---|---|---|
| `RULE_PACK_INVALID` | warning | 导入的规则包或词典在当前引擎下加载失败（引擎升级后不再接受，或导入后被改过），装配时已跳过，说明里带包 ID 或词典 ID 与问题代码；抽取照常进行，坏的包或词典不拖垮全部。词典的说明写“导入的词典 X 在当前引擎下加载失败”，修复建议：`clairmap dict list` 查看词典；修正后用 `clairmap dict import` 重新导入，不需要时用 `clairmap dict remove` 删除。有当前项目时连项目层的词典一并装配，全局层与项目层被跳过的词典都报，同一 ID 在两层都坏时只报一次。生效的模型词表读不出来也用这个编码：手动抽取不会开始，修复建议是升级程序，或整层撤销后重新收集 |
| `RULE_PACK_UNSIGNED` | info | 导入的规则包没有有效的官方签名（没签名，或签名验不过）。签名只说明来源，不影响使用；修复建议只是确认包的来源可靠 |
| `EXTRACT_STALE` | warning | 有 N 份文档按旧规则集指纹抽取：规则包、启停或词典变了之后它们的结果可能过时；其中有没用上模型词表的，两种原因分开计数。修复建议：`clairmap extract run --stale` |
| `EXTRACT_META_NEWER` | error | 项目库里的 `canon_v` 或 `ontology_revision` 比本程序新（新版本写过的库被旧程序打开）：抽取拒绝运行，其余功能照常。修复建议：升级 clairmap 到支持它的版本，不要用旧版本继续写入 |
| `YARA_ENGINE_UNAVAILABLE` | warning | 生效的规则集里有 YARA 规则，但做 YARA 分类的 worker 种类（`yara`）在沙箱里没有正常启动（切片 8，ADR-0039 D92）：文档不会被分类，抽取照常进行。试启动成功、平台不支持、找不到 worker 都不报。修复建议：重新安装或解压完整的产品包；仍然失败时把本次 doctor 的输出（`--json`）附在问题报告里 |

- 修复建议引用 `clairmap key import`：数据目录有数据却找不到 `master.key`（`MASTER_KEY_LOST`）、主密钥文件损坏而已有数据时，建议用它导入备份的主密钥（导入前会核对它解得开已有数据）。

**数据库内存保护的报告字段（D202）**

新版 `cli.doctor-report` 带 `database_memory_protection` 对象。对象内四个字段都给出，未知用 `null`。整个对象在旧核心的响应里可以缺省。

| 字段 | 类型 | 含义 |
|---|---|---|
| `configured` | 布尔或 `null` | 当前文件求出的设置，`true` 开、`false` 关。未显式设置为 `false`；文件读不出或校验失败为 `null`。 |
| `source` | `"default"`、`"global"` 或 `null` | 源于缺省还是全局文件。文件里明写了老键就是 `global`。`configured` 未知时为 `null`。 |
| `active` | 布尔或 `null` | 本进程实际读回的状态。尚无有效读回或探针失败时为 `null`，即使设置已知也不代填。 |
| `restart_required` | 布尔或 `null` | 设置或实际状态未知时为 `null`。设置与实际状态不同时，只有重启会改变本进程所选的策略才为 `true`。已按关来开库却读回开时仍报告实际开，`restart_required` 为 `false`。 |

| 情形 | `configured` | `source` | `active` | `restart_required` |
|---|---|---|---|---|
| 未设，正常关闭 | `false` | `"default"` | `false` | `false` |
| 关着时保存开启，尚未重启 | `true` | `"global"` | `false` | `true` |
| 当前文件坏，实际开启 | `null` | `null` | `true` | `null` |
| 当前文件坏，进程先前已关闭 | `null` | `null` | `false` | `null` |
| 设置已知，探针未成功 | `true` 或 `false` | `"global"` 或 `"default"` | `null` | `null` |

旧的可选 `high_throughput` 对象仍取反。新版未设时，旧 `configured` 为 `true`、`source` 为 `"default"`；文件有效且显式设置时，旧 `configured` 取反、`source` 为 `"file"`；文件读不出时沿用 `false`、`"default"`。旧 `active: true` 仍表示实际关闭保护。实际状态未知时必须省略整个旧对象。实现时更新旧字段的说明，生成 `config.v1` 与 `cli.doctor-report.v1`，不升主版本。新对象外层可缺省，存在时四个字段须齐全。脚本和桌面取正向字段，不靠旧码是否出现来判断。

**坏配置提示的位置**

| 情形 | 提示 |
|---|---|
| 开库时配置读不出，已读回开启，文件还读不出 | “配置文件读不出来，不知道你有没有打开数据库内存保护，这次先按打开运行，会慢一些。请改好配置文件，再重启。” |
| 只是现在的文件读不出，或文件坏但实际状态没查到 | “现在的配置文件读不出来。重启时要是还读不出，会按打开数据库内存保护运行。” |
| 开库时配置读不出，按开启运行，文件现在读得出 | “这次启动时配置文件读不出来，先按打开数据库内存保护运行。现在读得出了，重启后按你的设置来。” |

- 普通命令只有本次用到库、实际按首开回退继续成功，才按上表第一或第三行提示一次。在本次所有开库之后收提示，含 CLI 的 `config get display.mask_secrets` 补查。CLI 文本放 stderr（重定向和 `--quiet` 仍保留），JSON 只进信封的 `advice`，桌面放本次调用提示区。不开库的命令不提示。MCP 一律不带这条提示。
- 先正常定值、文件后来才坏，只由 `doctor` 报告。自检将上述适用提示放在一条 `DATABASE_MEMORY_PROTECTION_CONFIG_UNREADABLE` 警告中，实际状态行单列。配置有效、探针失败时只报开库诊断和“数据库内存保护：没查到”。只读当前文件来判断提示和设置值，不改变已定的策略。
- 命令若本来就依赖有效配置而失败（如配置命令、导入、随手记、流水线状态、MCP 授权），只交付原配置错误。沙箱可继续报告自己的缺省等级，配置故障的修复提示只说一次。

### 8.1 主密钥导出与导入（SEC-014，ADR-0033 第 5 节）

规则全文见 crypto.md 第 4.5 节；事件见 log-events.md 第 3.1 节。

- `clairmap key export <文件>`：
  - 参数 `cli.key-export-params`（`file`）；输出 `cli.key-export-result`（`file`、`key_id`、`protection`、`warnings`），不含密钥内容。
  - 副作用：写入；需要状态（首次运行自动初始化）；审计声明 `KeyExport`。
  - 只写文件，不写标准输出或 `--json`；成功后向 stderr 提示一次妥善保管。
  - 错误：目标已存在 `CONFLICT`；目标在数据目录或密钥目录之内（按规范化路径，再按物理位置：符号链接、UNC 回环指回去的也算）、文件名是 `-` 为 `USAGE`；目标目录不存在 `NOT_FOUND`；读回校验不通过 `INTEGRITY`（文件删不掉时错误信息给出路径）。
  - 警告：`NO_ACL_SUPPORT`（目标位置不能限制访问：没有访问控制或无法确认；这类卷上的文件，本产品的沙箱也挡不住解析进程读写）、`CLOUD_SYNC_SUSPECTED` / `CLOUD_SYNC_CONFIRMED`（云同步目录）、`EXPORT_TEMP_LEFT`（临时文件没能删掉，给出路径，内容就是明文主密钥，请手动删除）。
- `clairmap key import <文件>`：
  - 参数 `cli.key-import-params`（`file`）；输出 `cli.key-import-result`（`status`、`key_id`、`master_key`、`data_verified`、`audit`、`warnings`）。
  - 密钥目录在不能限制访问的位置上（如 FAT32、exFAT 的 U 盘）：照常安装，`warnings` 有一条 `NO_ACL_SUPPORT`（`code` 与 `message`，与 `key export` 的警告同形），
    stderr 同时提醒一次（文本输出不在 stdout 重复）；`already_present` 时没有。没有提醒时 `warnings` 不出现在输出里。
  - `status`：`installed` 或 `already_present`（已是这把主密钥，什么也不改）。`audit`：`recorded`（数据目录里有可用的全局库，已立即记下）或 `deferred`（已留待补记标记：还没有全局库，或全局库是旧版本、比程序新、是空文件、打不开，`key import` 不迁移也不新建它）；`already_present` 时没有。
  - 副作用：写入；**不自动初始化**、不迁移全局库；审计声明 `KeyImport`。下一步建议运行 `clairmap doctor`。
  - 错误：已有另一把主密钥、已有另一把主密钥的待补记标记（或标记读不出）为 `CONFLICT`；这把密钥解不开已有数据、或数据目录里的数据无法核对（如列不出项目目录）为 `INTEGRITY`（什么也不写）；来源不存在 `NOT_FOUND`，不是合规的主密钥文件 `INTEGRITY`，版本或保护方式不支持 `USAGE`；密钥目录里有无关文件 `USAGE`；密钥已装上、但待补记标记被外部删除而全局链上也没有这次导入为 `INTEGRITY`（错误信息说明密钥已安装；标记是被并发的命令补记后删掉的，链上查得到，报 `recorded`）。
  - 审计事件的入口是执行导入的入口：立即记的就是这次导入的；延后补记的取待补记标记里记下的入口，补记它的命令的入口在 `detail.recorded_via`（log-events.md 第 3.1 节），所以 `log query --via mcp --action key_import` 查得到经 MCP 做的导入。
  - 两个进程同时导入同一个文件：两边都报 `installed`，标记保留，审计里恰好一条（crypto.md 第 4.5 节）。
- 有待补记标记而没有 `master.key`（导入在发布密钥之前中断）：自动初始化与 `init` 以 `CONFLICT` 拒绝新建主密钥，提示重新运行 `key import`。

## 9. 初始化与客户端身份（PLT-005、PLT-006、SEC-002、PRJ-001、LOG-001）

### 9.1 自动初始化与 `clairmap init`

- **首次运行自动初始化**：声明 `needs_state` 的命令（`init`、`client info`，以及以后的项目、导入、检索等）在全新环境里首次运行时，自动完成初始化，全程无需输入；重复运行不覆盖已有的密钥与记录。`clairmap init` 是显式入口，输出类型 `cli.init-report`（各步骤的结果、两个目录与客户端 ID、默认项目 ID，不含任何密钥内容）。
- **只读的诊断命令不自动初始化**（需求 v0.7 起 PLT-005 的验收即如此，附录 C 有记录）：`doctor`、`key path`、`version`、`help`，以及只读配置文件、不需要全局状态的 `config get`、`config list`，不创建、不修改任何文件，只报告“尚未初始化”（`NOT_INITIALIZED`，提示）并建议运行 `clairmap init`。理由：诊断命令的价值在于如实报告当前状态，在它们里悄悄建出密钥与数据库，会掩盖“密钥目录指错了”这类问题，也违反 PLT-011 的只读约定。
- **步骤**（每一步幂等，中途失败、崩溃或断电后再次运行会补齐）：
  1. 数据目录与生命周期锁（`<数据目录>/.lifecycle.lock`）：两个进程同时首次运行时只有一个真正去创建，另一个等它做完再核对；
  2. 主密钥：已有 `master.key` 则读取；没有则创建（能限制访问的位置上权限只给当前用户；不能限制访问的位置上照常创建并提醒，见下面的“不能限制访问的密钥目录”）。**数据目录里已有数据却找不到 `master.key` 时拒绝**（错误码 `NOT_FOUND`，提示从备份恢复或用 `--key-dir` 指向正确的密钥目录）：新的主密钥解不开旧数据，悄悄新建只会把问题藏起来。已有的 `master.key` 所在目录权限不符合要求、且收紧即可解决时（常见于把备份的 `master.key` 放进密钥目录），`clairmap init`（只有它，`doctor` 与其他命令不会）先**只收紧、绝不放宽**权限再重新检查，初始化报告里“主密钥”一步记为 `repaired`；`master.key` 为空或不完整、且数据目录里没有依赖它的数据时，提示“上次创建被中断，删除该文件后重新运行”（`INTEGRITY`），见 crypto.md 4.1、4.2；
  3. 客户端记录 `client.json`：已有则用主密钥解开校验，没有则创建；
  4. 全局库 `global.db`：打开并迁移（`sys`、`aud`、`prj`，密钥为 `HKDF(MK, "clairmap/v1/global-db")`，`secure_delete` 开启）。**项目注册表丢失时拒绝**（`INTEGRITY`）：`global.db` 不存在，或是空库（没有任何项目登记，如只拷了没带 `-wal` 的备份），而 `projects/` 下已有项目目录——悄悄新建注册表与新的默认项目，旧项目就成了没人认领的孤儿，所以报错并提示从备份恢复 `global.db`（连同 `-wal`），确认旧项目可以丢弃时先移走 `projects` 目录。`doctor` 同时报 `GLOBAL_DB_MISSING` 或 `GLOBAL_DB_EMPTY`（错误）。注册表是好的、只是多出没登记的目录，运行时不拒绝，`doctor` 报 `PROJECT_ORPHAN_DIR`；
  5. 启动恢复（ADR-0027 第 10 条、ADR-0028 第 4 条）：注册表里处于 `creating` 的项目回滚（删目录、删登记，并在同一个事务里记一条 `failure` 事件），处于 `deleting` 的项目把删除做完（删 `project.key` 与目录、清理 `global.db` 的迁移前备份、写销毁记录、截断 WAL）；恢复在持有生命周期锁时进行（最多等 30 秒，等不到按 `CONFLICT` 失败），所以拿到锁时仍处于 `creating` / `deleting` 的一定是崩溃留下的残留，不会误伤另一个进程里正在进行的创建或删除。**逐个项目处理，一个项目失败不拖垮其余**：它保持原状态（登记仍是 `creating` / `deleting`），运行时照常加载并给出一条提示（项目 ID、路径与原因，不含名称），其他项目与全局命令照常，下次运行继续重试；针对它的命令（按 ID 或前缀指到它）得到明确的 `CONFLICT`（“上次的创建或删除被中断，清理还没有做完”），按名称看不到它。**唯一的例外**是默认项目自己停在 `creating` 且回滚失败：没有可用的默认项目，也不能再建第二个，运行时以 `CONFLICT` 失败并说明原因，占用解除后下次运行自动恢复；
  6. 默认项目（PRJ-001）：没有就按两阶段创建——登记 `creating` 并记 `project_create`（`phase = begin`）→ 建 `projects/<ID>/`、`project.key`、`project.db`，并在**项目链**记一条 `project_create` → 置为 `active` 并记 `project_create`（`phase = done`）；
  7. 审计与一次性提示：初始化**最终成功**时，若本次或之前没做完的几次运行新建了主密钥、客户端记录或全局库，在全局链记**一条** `init` 事件（`detail` 是累计新建了哪些），并提示密钥位置；
  8. `wer_exclusion`（只在 Windows 上执行）：登记 `clairmap-worker.exe` 的用户级 WER 排除，结果 `created`、`existing`、`repaired`、`skipped`、`failed`；失败不中断 `init`；`cli.init-report` 的步骤枚举相应追加，规则见 sandbox.md 第 15.1 节。解析命令（消费运行）开始时发现当前用户缺排除登记会自动补上（只写当前用户，与 `init` 写的值相同），补不上才以 `SANDBOX_UNAVAILABLE` 拒绝；`doctor` 只读。
  9. `runtime_acl`（只在 Windows 上执行）：给程序目录下的 `runtime` 子目录授运行时 capability 与 Users 的读权限，只授在这个子目录上，不改上级目录、不撤销已有条目、不建目录。读回已正确记 `existing`（不授权），授权后读回正确记 `created`（原来两项都没有）或 `repaired`（原来有一项）；非 Windows、没有 `runtime` 子目录或其中没有 worker 记 `skipped`；授权失败或读回仍不对记 `failed`（程序装在需要管理员权限的位置时以管理员身份运行一次 `clairmap init`）。何时做与第 8 步相同（快路径不做，显式 `init` 补做）；失败不中断 `init`，不进审计链；`cli.init-report` 的步骤枚举相应追加，规则见 sandbox.md 第 3.3、15.1 节。消费运行与 `doctor` 只读回、不授权。
- 全部就绪时走快路径：不取锁，只读取与校验。
- **待办标记 `.init-pending`**（数据目录，只含三个“已新建”的布尔值，没有秘密；不算“已有数据”，也不进审计）：新建主密钥、客户端记录或全局库之后立刻写下，初始化最终成功（第 7 步）后删除；有标记就不走快路径。它让“一次性提示”与“`init` 事件”不依赖本次运行是否一路成功——中途失败的那次运行只报错，修好之后重跑的那次才提示、才记事件，各恰好一次（事件提交与删除标记之间崩溃会让下一次多记一条，窗口只有两个系统调用，接受）。
- **一次性提示**：新生成主密钥时，在初始化最终成功的那次运行里向 stderr 提示密钥文件的位置与备份建议（只写 stderr，`--json` 时也一样）；之后不再提示。提示不含密钥内容。
- **不能限制访问的密钥目录**（FAT32、exFAT、NFS、SMB、FUSE 等，ADR-0033 的补充，2026-12-02）：初始化照常完成，不是错误。新生成主密钥的那次运行里
  紧接着再提醒一次风险（stderr），同一条写进 `cli.init-report` 的 `warnings`（`code` 为 `NO_ACL_SUPPORT`，与 `key export` 的警告同形；没有时不输出这个字段）；
  自动初始化时结果是别的命令的数据，提醒只在 stderr。之后的命令不再提醒，`doctor` 持续警告。文本输出不在 stdout 重复这条提醒。
- **错误**：主密钥文件格式错误、被篡改或与数据不匹配为 `INTEGRITY`；能限制访问的位置上密钥目录权限不符为 `DENIED`（不能限制访问的位置不是错误，见上）；`--key-dir` 误指到非空的普通目录为 `USAGE`（收紧权限会改动目录内全部文件，所以拒绝）；已有 `master.key` 的目录权限不对、但目录里有本程序不认识的文件时同样不自动收紧，为 `DENIED`；密钥目录与数据目录相同或互相包含只警告、不拒绝（PLT-007，`init` 提示一次，`doctor` 持续警告）；项目注册表丢失（全局库不存在或为空，而 `projects/` 下已有项目目录）为 `INTEGRITY`；全局库被其他进程占用、等待超时为 `CONFLICT`（暂时的，提示稍后重试，不建议恢复备份）；等待另一个进程超过 30 秒为 `CONFLICT`。
- **审计**：`init` 命令声明 `Init`、`ProjectCreate`；初始化的事件落在全局链，默认项目创建同时在项目链记一条（log-events.md 第 3 节）。

### 9.2 `clairmap client info`

- 输出类型 `cli.client-info`：客户端 ID（UUIDv7，随机生成，不采集硬件信息）、创建时间、算法套件、设备指纹（签名公钥的 SHA-256）、Ed25519 签名公钥与 X25519 协商公钥（base64）。**不含任何私钥**。
- 需要状态：全新环境上首次运行会自动初始化。两次全新初始化得到不同的客户端 ID 与密钥对。

## 10. 项目命令（PRJ-001–PRJ-006、SEC-011、LOG-008）

实现在 `crates/clairmap-core/src/modules/project/`（业务与存储）与 `commands/project.rs`（命令定义）；表在 global.db 的 `prj_` 前缀下（storage.md 第 6.3.1 节）。输出类型的字段级定义以 `schemas/cli.project-*.v1.schema.json` 与 `cli.destroyed-project.v1.schema.json` 为准。

### 10.1 命令

| 命令 | 作用域 | 副作用 | 参数 | 审计动作 |
|---|---|---|---|---|
| `project create` | 全局 | 写入 | `--company-name`、`--short-name`（必填）；`--project-name`、`--english-name`、`--alias`（可重复）、`--uscc`、`--project-type`、`--period-start`、`--period-end`、`--authorization`、`--tag`（可重复）、`--remark` | `project_create`（begin、done 两条；项目链再记一条） |
| `project list` | 全局 | 只读 | `--destroyed`（同时列出销毁记录） | — |
| `project show` | 项目 | 只读 | `--project` | — |
| `project stats` | 项目 | 只读 | `--project`；输出 `cli.project-stats`（ADR-0043 D136）：文档、文件、随手记、明文大小之和、导入批次数，各解析状态的文档数（只统计普通读取可见的资料，口径同 `doc list` 的 `parse_status`，缺少有效任务时计入 `none`，见第 12.7 节），等人处理的事（等待口令、解析失败、已暂缓）。只有计数，不含名称 | — |
| `project use <项目>` | 全局 | 写入 | 位置参数 `project`（必填） | `project_use` |
| `project set` | 项目 | 写入 | `--project`；`--company-name`、`--short-name`、`--project-name`、`--english-name`、`--uscc`、`--project-type`、`--period-start`、`--period-end`、`--authorization`、`--remark`；`--alias-add`、`--alias-remove`、`--tag-add`、`--tag-remove`（可重复） | `project_promote`、`project_rename`、`project_edit` |
| `project archive`、`project unarchive` | 项目 | 写入 | `--project` | `project_archive`（`detail.state` 为 `archived` 或 `active`） |
| `project delete` | 项目 | **破坏性** | `--project`（**必填，不使用当前项目**）、`--yes` | `project_delete`（begin、done 两条） |

所有项目命令都需要全局状态：全新环境上首次运行会自动初始化（第 9 节）。输出里的项目一律带 `id`（UUIDv7）；公司与项目名称只出现在命令的结果里，**不进审计事件、错误信息与日志**（LOG-004、LOG-008）。

### 10.2 名称规范化与校验（PRJ-002）

**两种形态**：

- **展示形式**（保存并显示）：去首尾空白，连续的空白（任何 Unicode 空白，含全角空格 U+3000、制表符、换行）合并成一个半角空格。**不改**全角标点与大小写：“沃尔玛（中国）”保存的仍是全角括号。
- **比较键**（判断“是不是同一个名称”）：先把全角字符转半角（U+FF01–U+FF5E 对应 U+0021–U+007E，全角空格 U+3000 对应半角空格），再按展示形式整理，最后把 ASCII 字母转小写。公司全称与项目名称的唯一性、按名称选择项目、别名去重都用比较键。比较键的算法版本是 1，写在注册表的 `norm_version` 列：公司后缀归一（EXT-007：“有限公司”“Co., Ltd”等）加入时升版本并重算，**目前不做后缀归一**。名称中间的空白只合并、不删除：“（中国） 投资”与“（中国）投资”是两个不同的名称。

**校验**（失败为 `USAGE`，错误信息只含字段名与写死的原因，不回显输入）：

| 字段 | 规则 |
|---|---|
| `company_name`、`short_name`、`project_name`、`english_name` | 整理后非空、不超过 200 个字符；不得含控制字符与不可见的格式字符（零宽空格 U+200B–U+200F、双向文字控制符 U+202A–U+202E 与 U+2066–U+206F、U+2060–U+2064、软连字符 U+00AD、BOM U+FEFF 等：它们能让两个看起来相同的名称不相等，或让显示与实际不一致；另有阿拉伯字母标记 U+061C、蒙古文元音分隔符 U+180E，与 `import --source` 共用同一份字符集；行与段分隔符 U+2028、U+2029 在名称、别名、标签里按空白合并成空格，在备注里被拒） |
| `project_type`、`authorization`、别名、标签 | 同上，不超过 200 个字符；别名与标签各不超过 100 个 |
| `remark` | 多行文本：只去首尾空白、统一换行为 `\n`；不超过 2000 个字符；不含除换行与制表符以外的控制字符 |
| `uscc`（统一社会信用代码） | 全角折叠、转大写后恰为 18 个字符，字符集为 `0-9A-Z` 去掉 `I O S V Z`（31 个字符，下标即数值）；第 18 位是校验位：`C18 = (31 − (Σᵢ₌₁¹⁷ Cᵢ·Wᵢ mod 31)) mod 31` 对应的字符，权重 `W = 1,3,9,27,19,26,16,17,20,29,25,13,8,24,10,30,28`（GB 32100-2015）。例：`91350100M000100Y43` |
| `period_start`、`period_end` | `YYYY-MM-DD`，真实存在的公历日期，1970 年至 9999 年；开始不晚于结束 |

可选字段在 `project create` 里给空文本等于没给；在 `project set` 里给空文本表示**清除**。

### 10.3 唯一性与重名

“公司全称 + 项目名称”在本机唯一（比较键相等即重复；除删除中的以外，创建中、可用与归档的正式项目都参与）。项目名称缺省与公司简称相同，所以同一公司再建项目时要用 `--project-name` 区分，不同公司可以用同一个项目名称。重名时 `project create` 与 `project set`（改名、转正）以 `CONFLICT`（退出码 4）失败，错误信息给出**已有项目的 ID**（不含名称），不创建任何东西。检查先于写入，注册表上的部分唯一索引是最后一道防线。

### 10.4 选择项目与当前项目（PRJ-004）

**优先级**：命令级 `--project` > `project use` 设定的上下文 > 默认项目。上下文记在 global.db 的 `prj_context` 表（L 类本机状态，单行 `name = 'current'`），不在 `config.toml`：它是本机状态而不是配置，也不随项目导出。上下文所指的项目被删除后自动回退到默认项目（删除项目时一并清除）。`project use` 本身是写命令，记 `project_use` 事件（`target` 是新的当前项目的 ID，没有 detail）。

**项目参数的写法**（`--project`、`project use <项目>`、`project delete --project`）：一段文本，依次尝试，第一个有结果的规则生效：

1. 完整的项目 ID（不区分大小写）；
2. ID 前缀：8 位以上、只含十六进制字符与连字符，恰好匹配一个项目（短于 8 位不当作前缀）；
3. 名称：比较键与某个项目的公司全称、公司简称、英文名称、项目名称或任一别名相等。

匹配到多个项目（同一公司的几个项目、不同公司的同名简称、共用前缀）时以 `CONFLICT` 失败并**列出候选的 ID**，绝不替用户挑一个；没有匹配为 `NOT_FOUND`（退出码 3）。只在 `active` 与 `archived` 的项目里选；停在 `creating` / `deleting`（上次被中断、清理还没做完）的项目按名称看不到，按完整 ID 或 8 位以上的前缀指到它时得到明确的 `CONFLICT`（“上次的创建或删除被中断”），而不是含糊的“找不到”；前缀同时匹配一个可用项目和一个这样的项目（UUIDv7 的前几位是时间，相近时间创建的项目共用前缀）时按含糊处理，列出两者，不会因为其中一个暂时不可选就悄悄落到另一个上。`project use` 与所有项目作用域的命令都用这套规则。输出里的 `current` 标出本机当前项目（不受本次 `--project` 影响）；`project list` 给出 `current_id` 与 `current_source`（`context` 或 `default`）。

### 10.5 属性修改与默认项目转正（PRJ-001、PRJ-005）

`project set` 只改给出的属性；给了但与现状相同的属性不算变化：什么都没变时不写库、不记审计、结果的 `changed` 为空；一个属性都没给为 `USAGE`。别名与标签用 `--alias-add`/`--alias-remove`/`--tag-add`/`--tag-remove`：删除只对已有的生效，同一个值既加又删是矛盾的请求（`USAGE`）；删除是墓碑（`deleted = 1`），不物理删除。正式项目的公司全称、公司简称、项目名称不能清空。

**转正**：默认项目可以逐步填写；**公司全称与公司简称都有值**时自动转为正式项目（`is_default = 0`；项目名称缺省取公司简称），项目 ID、`project.key`、`project.db`、对象与审计历史全部原样保留，系统随即按两阶段新建一个空的默认项目（`new_default_id`）。只填一部分时仍是默认项目。先在一个事务里改完属性并记 `project_promote`，再创建新的默认项目；两步之间崩溃时本机暂时没有默认项目，下次运行任何需要数据的命令会自动补建（`init` 的第 7 步）。转正后的项目是普通项目，可以改名、归档、删除；转正会被重名检查拦下（与已有项目的“公司全称 + 项目名称”相同时 `CONFLICT`，仍是默认项目）。

**审计动作的选择**：转正记 `project_promote`；改了公司全称、公司简称或项目名称记 `project_rename`；其余记 `project_edit`。`detail` 只含 `fields`（变化的属性个数）与每个变化的属性名为键的 `true`（如 `remark`、`aliases`、`tags`），以及转正时的 `promoted`；**没有任何值**。

### 10.6 归档与写入拒绝（PRJ-006）

`project archive` 把 `active` 变为 `archived`，`project unarchive` 反过来；项目本来就在目标状态时不报错、不写库、不记事件（`changed = false`）。默认项目也可以归档。

**归档的项目只读**：

- `project set` 拒绝，错误码 **`DENIED`（退出码 5）**，信息“项目 … 已归档，只读，拒绝写入”，提示 `project unarchive`；审计里记一条 `outcome = denied`、`detail.error_class = "project_archived"` 的 `project_edit` 事件；
- 项目模块的 `open_project_for_write` 对归档项目返回同一个错误；**内容模块（导入、随手记、笔记等）写项目数据前必须经过它**，读取用 `open_project_for_read`。切片 2 的实现是 `open_session_for_write` / `open_session_for_read`（取得项目会话 `ProjectSession`）：`import` 与 `note add` 用前者，归档项目 `DENIED` 并在全局链记 `outcome = denied`、`error_class = project_archived` 的事件（动作分别是 `import`、`note_add`，`target` 是项目 ID）；`batch`、`doc` 命令用后者，归档项目可读。归档的项目仍可被选择、查看、设为当前项目，也可以被删除；**项目里有存活的导入时**，`project archive` 与 `project delete` 以 `CONFLICT` 失败（“正在导入”，第 12.6 节）；
- 读取明文的操作（reveal、export 等）仍会写审计，所以归档项目不是绝对“只读文件”（ADR-0028 的后果）。可重建的全文索引另有 `search index-run` 维护例外（第 16 章、ADR-0044 D142）：不写资料，与归档状态转换和删除互斥。

### 10.7 彻底删除与销毁记录（SEC-011、LOG-008）

**确认**：`project delete` 必须明确指定 `--project`（不使用当前项目），并按第 4 节确认：`--yes`，或在终端里看过确认文本后键入 `yes`。确认文本列出被删除项目的公司全称、简称、项目名称、ID、加密对象个数、文件个数与字节数，以及“先销毁项目密钥，之后无法解密；不设宽限期，不可恢复”。

**默认项目不可删除**（PRJ-001）：被策略拒绝，`DENIED`，提示“补全公司全称与简称转为正式项目后即可删除”；拒绝记 `outcome = denied`、`detail.error_class = "default_project_protected"` 的 `project_delete` 事件。交互终端里这种一定被拒绝的删除不再询问。

**两阶段**（ADR-0028 第 4 条）：

1. 第一阶段（一个事务）：检查项目存在、不是默认项目；状态置为 `deleting`，记 `project_delete`（`phase = begin`）。
2. 第二阶段：删 `project.key`（DEK 随之失去，密文立即不可解）→ 删项目目录 → 清理 global.db 的迁移前备份（含名称）→ 在**一个事务**里物理删除注册行、别名、标签与当前项目上下文，写销毁记录，记 `project_delete`（`phase = done`，`detail` 含 `objects`、`files`、`bytes`）→ 事务提交之后把 global.db 的 WAL 并入主库并截断（被删项目名称的旧页不留在 `-wal` 里；别的进程占着数据库、等满超时仍没做完时不算失败，提示用户“占用解除后再运行任意需要数据的命令即可”，关闭数据库时也会再尽力截断一次）。
   **销毁记录的计数与清单摘要是第一阶段量的**：先量项目目录（对象个数、文件个数、字节数、文件清单摘要），在第一阶段的同一个事务里存进注册行（迁移 `prj` v3 的四个 `delete_*` 列，只在 `deleting` 时有值），第二阶段取用已存的值。因为第二阶段一开始就删 `project.key`，被中断后重做时目录已经残缺，再去量只会得到偏小的计数与不符的清单摘要，而销毁记录是销毁证明（PRJ-009）的基础。没有存下值的（本迁移之前就停在 `deleting` 的旧行）才在现场测量，并在 `done` 事件里加 `measured_after_partial: true`。
3. 任何一步失败或崩溃，注册表里留着 `deleting`，下次启动恢复（第 9.1 节第 5 步）做完同样的第二阶段，所以不会半途而废。目录删不掉（Windows 上文件被杀毒软件、索引服务占用）时，`project delete` 以 `CONFLICT` 失败，错误信息说明**项目密钥是否已经销毁**（已销毁则数据已无法解密，剩下的只是清理文件，占用解除后的下次运行会清理）；这个项目的失败不影响其他项目与命令（第 9.1 节第 5 步）。global.db 开着 `secure_delete`，删除的行不留在空闲页里。

**销毁记录**（`prj_destroyed`，输出类型 `cli.destroyed-project`，`project list --destroyed` 查看）：项目 ID、销毁时间、`objects`（`objects/` 下的加密对象文件数）、`files`（项目目录内全部文件数）、`bytes`、`manifest_digest`、`name_digest`；`proof` 列留给销毁证明（PRJ-009，M2）。**不含公司名称、项目名称、信用代码、别名**，审计事件同样没有。

- **清单摘要**：`SHA-256( "clairmap/v1/destroy-manifest" ‖ 0x00 ‖ 对按相对路径（相对项目目录，`/` 分隔）排序的每个文件：路径 ‖ 0x00 ‖ 字节数的十进制文本 ‖ 0x0A )`，小写十六进制。只含路径与大小：对象文件的路径里是对象 ID，它由内容派生（`HMAC(项目 ID 密钥, SHA-256)`，ingest.md 第 2 节），所以摘要证明**删了哪些对象，不证明内容**；摘要**不再读取对象内容，也不扩展到内容哈希**（D32：删除前把可能达 100 GB 的密文再读一遍代价不可接受，也得不到额外信息；PRJ-009 的销毁证明按此设计）。清单覆盖项目目录内的全部文件，含 `staging/` 里崩溃遗留的暂存文件。已知答案（Python 独立算出）：清单 `[("objects/a", 3), ("project.db", 100)]` 的摘要是 `6b8c14bd…f28e`，空清单是 `5cd19707…8fa8`（测试里有完整值）。
- **名称摘要**：`SHA-256( "clairmap/v1/project-name" ‖ 0x00 ‖ 公司全称的比较键 ‖ 0x00 ‖ 项目名称的比较键 )`；项目没有名称（默认项目）时为空。它是普通哈希：知道候选名称的人（如客户）可以核对“这条记录是不是我们的项目”，名称本身不保存；公司名称的熵很低，所以它**只存在于加密的全局库与将来导出的销毁证明里，不进审计事件与日志**。

### 10.8 错误码

| 情形 | 错误码 |
|---|---|
| 缺少必填参数、字段不合规（名称、信用代码、日期）、没有给出要修改的属性、没有 `--yes` 的删除 | `USAGE`（2） |
| 找不到项目（含上下文指向不存在的项目时 `project use`） | `NOT_FOUND`（3） |
| 重名、含糊的选择（多个候选）、状态冲突、等待生命周期锁超时、项目停在 `creating` / `deleting`、删除没能做完（文件被占用）、数据库被占用 | `CONFLICT`（4） |
| 归档项目的写入、删除默认项目、交互确认被取消 | `DENIED`（5） |
| 密钥或库的完整性错误 | `INTEGRITY`（6） |

- **数据库被占用**（`DbError::Busy`：另一个进程在写项目库、等不到写锁）的建议是“另一个进程正在写项目库（另一个 clairmap 命令、备份软件或杀毒软件）：稍后重试；没有任何内容被判定为损坏”，**不建议运行 `clairmap doctor`**（占用不是损坏）；其他数据库错误的建议仍是运行 `clairmap doctor`。

### 10.9 项目间移动与复制（PRJ-007，ADR-0048 D164）

以下是 10b 设计，尚未登记命令或生成 Schema。三条命令共用结果 `cli.project-transfer`；参数分别是 `cli.project-move-params`、`cli.project-copy-params`、`cli.project-transfer-resume-params`。`--to` 是目标项目选择，`--project` 仍是源；只接受可信本机 CLI／GUI 调用。错误与审计规则见第 12.12 节及 log-events.md 第 3 节。

| 命令 | 作用域／副作用 | 位置参数与选项 | 输出类型 | 审计动作 |
|---|---|---|---|---|
| `project move <资料…> --to <项目>` | 项目（源）／破坏性 | `--project`、`--to`（必填）、`--yes`、可选 `--no-parse`、确认计划戳 | `cli.project-transfer` | 全局、目标、移动的源：`document_move` |
| `project copy <资料…> --to <项目>` | 项目（源）／写入 | `--project`、`--to`（必填）、可选 `--no-parse` | `cli.project-transfer` | 全局与目标：`document_move`，固定 `mode=copy` |
| `project transfer-resume <操作 ID>` | 本机全局／写入 | `op`（完整 UUIDv7，必填） | `cli.project-transfer` | 同一协定 `document_move`，用原操作 ID 续做，不重复记已完成步骤 |

```text
clairmap project move doc_0123456789abcdef0123456789abcdef --to 示例目标
clairmap project copy note:01900000-0000-7000-8000-000000000001 --project 示例来源 --to 示例目标
clairmap project transfer-resume 01900000-0000-7000-8000-000000000006
```

- 资料选择器为文档 ID/前缀（文件）或 `note:<完整笔记 ID>`，同一命令至多 100 个去重根，子件另有闭包预算，阶段性计数不可隐藏未处理根。源默认按项目上下文，目标必填、解析为完全不同的项目 ID；复制允许归档源但目标必须可写，移动两边都必须为 active。目标已有同内容做验证去重、追加独立迁入出处，不覆盖已有资料；只转入当前笔记版，不转入源派生或 O 日志。分开 move/copy；需求附录 A 的 `move --copy` 仅为示意。复制不受移动的静态 `Effect::Destructive` 确认约束；两个命令用同一转移引擎。
- 移动确认按第 4 节；确认文本说明涉及的后代、共享保留、笔记历史不迁移，以及中断可能两侧暂可见。使用核心固定的完整双项目 ID、资料选择和 `if_plan` 计划戳执行；显式 `--yes` 未带戳时冻结调用开始的计划。范围或版本变更既不沿用旧确认，也不改成新的源选择。续做当前已确认的计划，只有待做项与当前源事实仍匹配才允许退出源，绝不把新资料纳入旧确认；疑似计划改变保留两边并报告冲突。续做能力限可信本机入口（移动或复制按原操作的双项目授权和活动状态核验），不向工具型 MCP/问答公开。
- `cli.project-transfer`：`op_id`、`mode`、源/目标项目 ID、逐项安全标识与结果 `copied|moved|copied_pending_source|conflict|failed|unprocessed`、适用的目标 ID、计数、`resumable`、固定原因；同时说明目标派生为 `pending` / 已可用或有失败，以及是否有待平台耐久确认的源对象留存（源资料不再普通可见），不把解析成功、对象已回收或磁盘物理擦除作为转移承诺。不能给受权不足的调用方释放另一项目资料。仅对已完成目标登记和需要的源退出、且全局终态审计持久化后，报告该次全部成功。

## 11. 配置命令（ARC-013、SEC-012）

实现在 `crates/clairmap-core/src/config.rs`（文件、键值与分层求值）、`commands/config.rs`（`config` 命令组）与 `commands/project.rs`（项目层的两条命令）；项目层的存储在 `modules/project`（表 `prj_config`，storage.md 第 6.3.1 节）。设计依据是 ADR-0033 第 6 节（D40）。

- 配置分四层：缺省 → 全局文件 → 项目 → 环境变量，逐键求值，后面的层按键整体覆盖前面的层（11.6）。
- 命令选项不是配置的一层：它们在求值结果之上生效，`import` 有两条合并规则（11.9）。
- `--key-dir`、`--data-dir` 与 `CLAIRMAP_KEY_DIR`、`CLAIRMAP_DATA_DIR` 决定目录位置，不属于这里的分层（11.4）。

### 11.1 命令

| 命令 | 副作用 | 需要状态 | 说明 |
|---|---|---|---|
| `config get <键>` | 只读 | 否 | 一个键在本机层面的生效值、来源层、是否在全局文件里设置、对应的环境变量名、类型与说明（`cli.config-entry`） |
| `config list` | 只读 | 否 | 全局文件路径、是否存在、全部键（`cli.config-list`）；文件不存在时，没有被环境变量设置的键取缺省值（文本抬头据此措辞，不与各键的来源层矛盾） |
| `config set <键> <值>` | 写入 | 是 | 改全局文件；写入前校验；没有变化时不写文件、不记审计（`cli.config-change-result.changed = false`） |
| `config unset <键>` | 写入 | 是 | 删除全局文件里该键的设置；变空的 `[段]` 一并删除 |
| `project config-set <键> <值>` | 写入 | 是 | 项目作用域（`--project`，缺省为当前项目）：设置项目层的一个键，值的写法同 `config set`（`cli.project-config-change-result`） |
| `project config-unset <键>` | 写入 | 是 | 项目作用域：删除项目层的一个键 |

- `config get` 与 `config list` 的配置值只按本机层面（缺省、全局文件、环境变量）计算，两条命令都不会触发初始化。数据目录不存在时按缺省值与环境变量取值。
- 项目层只在作用于某个项目的命令里生效。某个项目设置过哪些键，用 `project show` 查看（`cli.project-detail.config`）。`config list` 的人读抬头标明本机层面，并提示项目层用 `project show` 查看。用 `config get` 查询 `display.mask_secrets` 时，若从已有的只读注册表查到当前项目显式设置了该键，人读输出也给出这条提示。
- `config set` / `unset` 与两条项目层命令要记审计事件，需要全局状态，全新环境上首次运行会自动初始化。
- `project config-set` / `config-unset` 的输出给出操作的键（`key`）、项目层这个键的值（`project_value`），以及它在该项目里的生效值与来源层（`entry`，四层合成）；删除的是本程序不认识的键时没有 `entry`（11.8）。
- 对归档的项目，项目层命令被拒绝（`DENIED`），在全局链为同一个动作记一条 `denied`（PRJ-006）。

### 11.2 键与值

键是点号连接的路径，如 `display.mask_secrets`。**命令可设置或查询的键从 `config` 契约的 JSON Schema 推出**。唯一的例外是数据库内存保护：`performance.database_memory_protection` 是命令和界面用的别名，由键目录对应到文件里的 `performance.high_throughput`，不进配置文件的 Schema（第 11.2 节）。测试比对完整键列表，含两个保留键。`mcp.clients` 是按配置名组织的授权表，由用户编辑本机配置文件。

当前的键：

- `data_dir`、`key_dir`：保留键，见 11.4；
- `display.mask_secrets`：布尔，缺省 `false`；
- `import.allow_extensions`：文本列表，只导入这些扩展名，空表示不限；
- `import.deny_extensions`：文本列表，不导入这些扩展名，同时设置时先看它；
- `import.exclude`：文本列表，与 `import --exclude` 合并（11.9）；
- `import.io_threads`：非负整数，未设即自动，导入时钳制在 1 到 32；
- `import.max_file_size_mb`：非负整数，未设不限；
- `import.max_files`：非负整数，缺省 `5000000`，导入时 0 是 `USAGE`；
- `import.on_duplicate`：`append`、`remind`，缺省 `append`；
- `import.skip_hidden`：布尔，缺省 `false`，与 `--skip-hidden` 取“或”（11.9）；
- `log.hash_file_names`：布尔；`log.level`：`error`、`warn`、`info`、`debug`、`trace`；
- `ocr.enabled`：布尔，缺省 `true`；为 `false` 时图片照常解析（尺寸、元数据、二维码），不识别文字，之后可用 `parse run --ocr-pending` 补做（ADR-0037 D77 第 2 点）；
- `ocr.threads`（切片 6，ADR-0037 D79 第 2 点）：整数，缺省 `0`，范围 0–16；每个图片 worker 的 OCR 推理线程数，`0` 为自动（`max(1, 逻辑核数 ÷ worker 并发数)`，至多 4）；
- `sandbox.min_level`：`L0`–`L3`，缺省 `L1`，只认全局配置文件，设为 `L0` 要人确认；`sandbox.workers`：`0` 至 `64`，`0` 为自动；
- `sandbox.memory_mb`：整数，缺省 `2048`，范围 256–65536；`sandbox.timeout_secs`：整数，缺省 `300`，范围 5–14400；`sandbox.max_output_mb`：整数，缺省 `256`，范围 1–65536；
- `parse.confirm_minutes`（切片 5，ADR-0036 D62 第 3 点）：整数，缺省 `30`，范围 0–525600（分钟）；展开容器后按本机速度估算这棵树还要处理多久，超过阈值时提醒，`0` 表示从不提醒、照常处理。可在本机层面与项目层设置，没有命令参数；
- `parse.on_long_tree`：`continue`（缺省）或 `hold`；非交互（没有终端，或带 `--json` / `--quiet`）时遇到超过阈值的树：`continue` 照常处理、结果里给出预计耗时，`hold` 把这棵树还排着的任务暂缓（`held`），之后 `parse run --resume-held` 接着处理（第 12.7 节）。交互终端里总是询问。同样可在本机层面与项目层设置；
- `extract.threads`（切片 8，ADR-0039 D101 第 5 点）：整数，缺省 `0`，范围 0–16；抽取的匹配线程数，每个线程一条只读连接，`0` 为自动（可用核数与 4 的较小者）。线程数是本机资源，只在本机层面设置；
- `extract.doc_timeout_secs`：整数，缺省 `300`，范围 30–3600；每份文档的抽取时限，超时整份不提交、任务记 `timeout`、不自动重试（`extract run --retry-failed` 重新入队）；
- `extract.max_mentions_per_doc`：整数，缺省 `200000`，范围 1000–5000000；每份文档的候选提及数上限，到了就停、标截断、照常提交；
- `extract.yara_max_mb`：整数，缺省 `256`，范围 1–4096；做 YARA 分类的文档大小上限（MiB），超过的文档不扫描（切片 8 起）。后三个决定抽取结果（同一项目在各设备上应得到一致的结果，ERS-003），所以可以在项目层设置；
- `pipeline.llm_auto`（D174）是缺省为 `false` 的布尔值。本机设置开启后，项目层可以关闭。生效规则见第 18.4 节。
- 数据库内存保护（D202）缺省关。文件只认老键 `performance.high_throughput`，`true` 关、`false` 开。命令和界面用 `performance.database_memory_protection`，`true` 开、`false` 关。`config list` 只列新名，`config get/set/unset` 收两个名字，按传入名字的方向回显。旧桌面关闭原开关时执行 `unset`，升级后按未设处理。
- 内部区分没设、明写开、明写关。没设时执行 `set` 关仍要写老键 `true` 并记审计。用任一名字执行 `unset` 都删除同一个设置。没设时，新名查出来是 `false`，老名查出来是 `true`，来源都是缺省，`unset` 之后的回显也一样。没设改成明写关、明写关改成没设，都要写文件、记审计。重复设成同一个状态才不写不记。
- `set` 和 `unset` 都登记人工确认。这个设置只允许本机 CLI 和桌面写入。按文件修改前后的有效值判断，由开变关才要确认，不看本进程眼下是开是关。例如刚保存了打开、还没重启，眼下其实还是关着的，这时再关回去或删掉设置，照样要确认。仅重定向 stdout 仍可用终端确认，stdin 或 stderr 非终端、`--yes` 或管道输入都不能代答。锁内处理器取得本次人工确认结果，重新读文件再判断。未经确认的开转关立即拒绝，不在锁内等人。取消时文件和配置变更审计均不变。
- 核心给关回去的固定确认文字：“关闭以后，处理资料会变快，但解密后的内容和打开数据库的密钥，可能被系统写到硬盘上（交换文件、休眠文件、程序崩溃时的记录）。数据库文件照旧加密存放，但拿到这块硬盘的人要是恢复出密钥，就能打开整个数据库。建议打开系统盘加密，并关闭休眠。下一条命令或重启界面后生效。”
- `mcp.plaintext_confirmed` 为布尔值，缺省 `false`，只从本机配置文件读取。在本机 CLI 启用时须由人按第 6 节确认。

`import.max_files = 0`、`import.max_file_size_mb` 乘 1 MiB 溢出可以写进配置（只按类型校验，不校验取值范围，保持“导入时才拒绝”）：

- 导入时以 `USAGE` 拒绝，报错写明键与来源：配置里的写成“import.max_files（配置）至少为 1”“import.max_file_size_mb（配置）太大”，命令行的写成“max_files（命令参数）至少为 1”；
- 配置的错误建议 `clairmap config get <键>`、`clairmap config unset <键>`（或 `config set` 一个合法的值），在项目层设置过的建议 `clairmap project config-unset <键>`，来自环境变量的建议改正或删除那个变量，而不是让用户去改命令行。

`config set`、`project config-set` 与环境变量按键的类型解释文本，解释失败为 `USAGE`：

| 类型 | 写法 |
|---|---|
| 布尔 | `true` 或 `false`（小写） |
| 整数 | 十进制非负整数，不超过该键的上限（TOML 整数是 64 位有符号数，所以最大 `9223372036854775807`） |
| 枚举 | 可选值之一，区分大小写；错误信息列出全部可选值 |
| 文本列表 | TOML 字符串数组，如 `'["*.tmp", "~$*"]'`（注意各 shell 的引号） |
| 文本 | 整理（去首尾空白）后非空 |

给出的是一组配置的名字（如 `display`）时，错误信息列出其中的键；拼错的键给出最接近的候选（`display.mask_secret` → `display.mask_secrets`）。

**文件写法和回退。** 升级备份只含库文件。退回上一包并换回兼容库备份时，上一包仍读同一份配置。命令名与文件键分开，避免旧包遇到未知键就拒绝整份文件。

| 文件里的老键 | 新版保护 | 上一包保护 |
|---|---|---|
| 未设 | 关 | 开，沿用旧默认 |
| `true` | 关 | 关 |
| `false` | 开 | 开 |
| 类型错误 | 按开启回退并提示，配置命令报错 | 配置无效 |

### 11.3 校验与文件

- **不存在和读不出**。只有不跟随链接检查并确认 `config.toml` 目录项不存在，才按空配置。悬空链接、不能确定目录项是否存在、读失败都视为配置读不出，开库按开启处理并按第 8 节提示，设置命令拒绝改写。配置段不是表、`performance.high_throughput` 不是布尔、任何地方出现 `nan` 或 `inf`，也都是配置读不出，不能当成没设过。
- **整份校验**。按 `Config` 契约拒绝未知键、错类型和越界值。所有定义成表的段都检查其值确实为表，包括带默认值的段，如 `performance = []` 不能填默认继续。新名字写进文件是未知键，整份报错，并提示“这一项在配置文件里写作 performance.high_throughput，true 是关、false 是开”。这句话是配置说明的一部分，老键名只在配置说明里出现。配置命令保留原错误类型和修复建议。配置命令和导入的坏文件提示都要说明，移走文件会恢复全部缺省，数据库内存保护也会回到默认的关。
- **先审计后出效果**（ADR-0028 第 4 条、LOG-003）。`set`／`unset` 取数据目录生命周期锁并读文件，按第 11.2 节核对确认。这把锁一直拿到改名替换完才放开。提前放开的话，另一个进程刚打开的保护会被这一个手里的旧内容盖掉。写入事务提交审计前，检查最终 UTF-8 字节数（含文件头）不超过读取上限 1 MiB，再按同一读取规则解析并校验最终内容。重新求出的显式状态和有效保护值必须都等于本次预期，否则失败，文件和审计都不动。校验通过才同步同目录临时文件并提交审计，准备或审计失败都保留原文件。
- **提交与回执**。审计提交后才原子改名替换。改名后沿用 `infra/crypto/keystore/files.rs` 的 `sync_parent_dir` 尽力同步父目录，再返回本次提交的内容，不另读文件。Windows 没有目录 fsync，断电后最近的目录项仍可能丢失（crypto.md 第 6.3 节）。同步失败不改变回执。改名本身失败时原文件不变，返回 `INTERNAL` 并补记 `failure`（`error_class = "replace_failed"`）。进程在审计提交后、改名前退出，可能留下一条未发生效果的事件。
- **改写与直接编辑**。程序只写显式设置，文件里只写老键。读取及无变化操作不改写，实际改写会重新排版，不保留手写注释。直接改配置能改变下次启动时的设置，不经过程序确认和审计，也不拿生命周期锁，可能与程序改写互相覆盖。
- 环境变量层不合规时，`config set`／`unset` 在动文件前以 `USAGE` 失败。

### 11.4 保留键

- `data_dir` 与 `key_dir` 决定配置文件自己所在的位置，写在数据目录里的 `config.toml` 里没有意义（鸡生蛋），`config set` 拒绝它们（`USAGE`），请用 `--data-dir`、`--key-dir` 或环境变量 `CLAIRMAP_DATA_DIR`、`CLAIRMAP_KEY_DIR`。
- 保留键不走配置的环境变量层，也不允许在项目层设置。`config get` 仍能读到手写进文件的值（不是实际生效的目录）。
- 配置文件放在固定的引导位置、让它参与目录解析，继续推迟（ADR-0033 第 6 节第 6 条）。

### 11.5 审计

| 修改 | 事件 | `target` | `detail` |
|---|---|---|---|
| 全局文件的 `display.mask_secrets` | `mask_mode_change`（SEC-012） | 无 | `{key, enabled}`：切换后的状态（`unset` 回到缺省的关闭时为 `false`） |
| 全局文件的其他键 | `config_change` | 无 | `{key}`：**只记键名，不记值** |
| 项目层的 `display.mask_secrets` | `mask_mode_change` | 项目 ID | `{key, enabled}`：项目层操作后的值（`config-unset` 为 `false`） |
| 全局文件的 `sandbox.min_level` | `config_change` | 无 | `{key, old, new}`：例外，记键名与设置前后的值（等级不是敏感值；没有设置时记 `unset`），其余键仍只记键名 |
| 全局文件的数据库内存保护（D202） | `config_change` | 无 | `{key, old, new}`：统一记 `performance.database_memory_protection` 和正向布尔值；没有显式设置时记 `unset`。显式状态没变的不写不记。历史事件保持原值。 |
| 项目层的其他键 | `config_change` | 项目 ID | `{key}`：只记键名（删除读不回来的行时是库里存的原文键；原文不是合法的标识字符时记 `unrecognized`） |

- 事件都进全局链（项目层的设置存在全局库里）。一般配置的值可能是路径或文件模式，所以只记键名。表中列出的沙箱等级、数据库内存保护和遮挡状态是例外。
- 校验失败（键不允许、值不合规、环境变量不合规）发生在写入之前，不记事件；没有变化的设置与删除不写、不记。
- 全局文件替换失败补记 `{key, error_class}`，保护设置的 `key` 仍用正向名字。项目层写入与事件同事务提交。

### 11.6 分层与求值

| 层 | 来源层（`source`） | 存在哪里 | 谁能改 |
|---|---|---|---|
| 缺省 | `default` | `config` 契约 | — |
| 全局文件 | `global` | 数据目录里的 `config.toml` | `config set` / `unset`，或手写 |
| 项目 | `project` | 全局库的 `prj_config` | `project config-set` / `config-unset` |
| 环境变量 | `environment` | 进程环境 | 用户的 shell、脚本 |

- **逐键整体覆盖**：一个键在后面的层设置了，就整体取那一层的值；列表也不合并（全局文件 `["a"]`、项目层 `["b"]` → `["b"]`）。
- 唯一的例外是 `display.mask_secrets`，见 11.8。
- `config get/list`、`import` 与 `note add` 经 `config::resolve` 读取配置并取得各键来源。数据库首开只读全局文件，经同一套文件校验与设置求值，发生读取错误时按 storage.md 第 2 节回退。
- `cli.config-entry` 的 `source` 是来源层；`is_set` 只说全局文件里有没有设置，与 `source` 无关（文件里设置了也可能被环境变量覆盖）。

### 11.7 环境变量层

- **变量名**：`CLAIRMAP_` 加键名大写、点换成下划线，如 `import.on_duplicate` → `CLAIRMAP_IMPORT_ON_DUPLICATE`、`display.mask_secrets` → `CLAIRMAP_DISPLAY_MASK_SECRETS`。`config get` 与 `config list --json` 的 `env_var` 字段给出每个键的变量名。
- **大小写**：与操作系统一致——Windows 上变量名不区分大小写（`CLAIRMAP_Import_On_Duplicate` 同样生效），其他平台区分（只认全部大写的写法）。
- 测试保证各键的变量名互不相同，也不与 `CLAIRMAP_KEY_DIR`、`CLAIRMAP_DATA_DIR` 相撞；保留键不走这一层。
- **`CLAIRMAP_SANDBOX_MIN_LEVEL` 不生效**：发现时解析照常、按全局配置文件的值执行并提醒；`doctor` 报 `SANDBOX_MIN_LEVEL_ENV`（警告）（ADR-0034 第 3.5 节）。
- **数据库内存保护不读环境变量**。`CLAIRMAP_PERFORMANCE_HIGH_THROUGHPUT` 与 `CLAIRMAP_PERFORMANCE_DATABASE_MEMORY_PROTECTION` 都不生效。发现时用 `HIGH_THROUGHPUT_ENV` 提示一次，列出实际被忽略的变量名，省略值；`doctor` 在 `findings` 报 warning。普通命令的 JSON 信封用 `advice`；文本在状态命令或 stderr 是终端时提醒，`--quiet` 省略。自检只用 `findings`，不重复写进 `advice` 或 stderr。没有这两个变量就不发此码。
- `pipeline.llm_auto` 只读取文件中的本机设置与项目设置，环境变量不参与求值。
- **值的写法与 `config set` 完全相同**（11.2 的表）。
- **空值**（含只有空白）、不是 Unicode 文本、不符合类型的值都是 `USAGE`：
  - 错误信息写明变量名与键，以及原因（如“可选值：append、remind”），**不回显值**；
  - 只读的 `config get/list` 也失败，导入与随手记不会带着一个看不懂的值继续。
- 不想用这一层就删除变量；设成空字符串不等于没有设置（这一点与 `CLAIRMAP_KEY_DIR`、`CLAIRMAP_DATA_DIR` 不同，它们的空值按未设置处理）。
- **不认识的 `CLAIRMAP_` 变量**（多半是拼错的键）普通命令不管；`doctor` 对每一个报一条警告 `CONFIG_ENV_UNKNOWN`，只给变量名、不读值。
  - 筛选前缀不区分大小写（`clairmap_…` 也算），判断认不认识按上一条的大小写规则：Windows 上大小写混写的已知变量确实生效、不报；其他平台上大小写不对的变量不生效、照报。

### 11.8 项目层

- **存储**：全局库的 `prj_config`（项目 ID、键、值文本；R 类，删除置墓碑，再设置时复活），随项目销毁一并物理删除。项目属性本来就以全局库为准（ADR-0027 第 10 条）。
- **允许的键**包括 `display.mask_secrets`、`import` 下的 `exclude`、`allow_extensions`、`deny_extensions`、`on_duplicate`、`skip_hidden`、`max_file_size_mb`，`parse.confirm_minutes`、`parse.on_long_tree`，决定抽取结果的 `extract.doc_timeout_secs`、`extract.max_mentions_per_doc`、`extract.yara_max_mb`（切片 8），以及 `pipeline.llm_auto`（D174）。
- 其余的键（沙箱、日志、OCR、线程数（含 `extract.threads`）、文件数上限、数据库内存保护（两个命令名都算）与两个目录）是本机的安全与资源设置，在项目层设置被拒绝（`USAGE`），错误信息说明原因：项目以后会共享给别的设备，不能让随项目来的配置放宽本机的设置。
- **写入口自己校验**：项目层唯一的写入口（`modules::project::set_config`）设置时自己检查键在白名单里、值符合类型，不靠命令层把关；以后的内部调用方（如同步落地远端的行）同样写不进放宽本机设置的键。
- 全局库里存的值读不回来（不认识的键、不允许的键、不符合类型，多半由更新版本的程序写入，或以后移出白名单的键）时，用到它的命令（导入、随手记）以 `USAGE` 失败，建议 `project config-unset` 或升级；`project show` 照常列出原文。
  - `project config-unset <键>` 对**库里确实存着的行**一律放行，不管键认不认识、允不允许：读不回来的行只能靠删除清掉。库里没有这一行时，不认识或不允许的键仍是 `USAGE`。
  - 删除不因为该项目别的读不回来的行而被拒绝（否则两条坏行互相挡住，谁也删不掉）；删除之后还有别的坏行时，给一条提示列出它们的键。设置别的键之前要先清掉坏行（设置时仍要求该项目其余的行都读得回来）。
  - 删除的是本程序不认识的键时，输出没有 `entry`（没有生效值可说）。
- **`display.mask_secrets` 在项目层只能收紧**（用户 2026-12-01 决定）：
  - 生效值 = 本机层面（缺省 → 全局文件 → 环境变量）的生效值 **或** 项目层的值；任一为 `true` 就遮挡；
  - 项目层可以给某个项目打开遮挡，不能把本机已经打开的遮挡关掉；项目层设为 `false` 等于没有设置（照样保存，`project config-set` 给出提示）；
  - 来源层：两者都为 `true` 时报告本机那一层；只有项目层为 `true` 时是 `project`；
  - 测试覆盖全局文件、环境变量、项目层的 11 种组合，并证明项目层关不掉本机已开启的遮挡。
  - 两条设置命令都指向 `clairmap config set --help` 中的覆盖清单。完整范围见第 15.5 节。

### 11.9 命令选项与配置的合并

配置各层之间是按键整体覆盖；命令选项在配置的求值结果之上生效，只有 `import`（与 `note add` 的 `--on-duplicate`）有选项与配置的合并，规则不变：

- 列表取并集：`--exclude` 与 `import.exclude`（求值后的那一个列表）合并；
- 开关取“或”：`--skip-hidden` 与 `import.skip_hidden` 任一为真就跳过，配置为 `true` 时单次运行关不掉；
- 命令行优先：`--on-duplicate`、`--max-size`、`--max-files` 给了就覆盖配置的值；
- 只有配置：`import.allow_extensions`、`import.deny_extensions`、`import.io_threads`。

规则的全文在 ingest.md 第 5.1 节与 `modules/ingest/request.rs`。这里的“配置”一律指四层求值之后的结果：例如项目层设了 `import.exclude`，与 `--exclude` 取并集的就是项目层的那个列表。

## 12. 导入、批次、文档与笔记命令（ING-001–008、ING-010–012、NTE-001、NTE-002、PLT-018）

实现在 `crates/clairmap-core/src/modules/ingest/`、`modules/note/`、`modules/parse/` 与 `commands/ingest.rs`、`commands/note.rs`、`commands/parse.rs`；规则的全文（标识、对象存储、遍历与原因码、续导）在 ingest.md，解析的在 sandbox.md 第 12–14 节与 ADR-0035。输出类型的字段级定义以 `schemas/cli.import-*`、`cli.batch-*`、`cli.doc-*`、`cli.note-add-*`、`cli.parse-*` 为准。

### 12.1 命令

| 命令 | 作用域 | 副作用 | 位置参数与选项 | 输出类型 | 审计动作 |
|---|---|---|---|---|---|
| `import` | 项目 | 写入 | 位置 `paths…`（必填，可多个）；`--project`、`--source`、`--source-for`（可重复）、`--recursive`、`--depth`、`--include`（可重复）、`--exclude`（可重复）、`--max-size`、`--max-files`、`--skip-hidden`、`--cross-mounts`、`--on-duplicate`、`--fresh`、`--max-items`、`--no-parse`、`--no-streams`、`--read-as`（D201）；`--until`、`--category`、`--tag`（可重复）（ADR-0052） | `cli.import-report` | `import`（begin、done 两条；接着的自动解析记 `parse`） |
| `batch list` | 项目 | 只读 | `--project`、`--kind`（`import` / `note` / `expand` / `all`）、`--limit` | `cli.batch-list` | — |
| `batch show` | 项目 | 只读 | 位置 `batch`（必填）；`--project`、`--status`、`--limit`、`--offset` | `cli.import-report` | — |
| `doc list` | 项目 | 只读 | `--project`、`--batch`、`--parent`、`--limit`、`--offset`；`--kind`、`--status`（可重复）、`--type`（可重复）、`--source`、`--name`、`--sort`、`--desc`（ADR-0043 D136）；`--format-group`（可重复）、`--dir`、`--dir-direct`、`--entity-category`（可重复）、`--entity-type`（可重复）、`--tag`（可重复）、`--category`（可重复）、`--sensitivity`（可重复）（ADR-0052 D177）；`--mask` | `cli.doc-list` | — |
| `doc facets` | 项目 | 只读 | `--project`、`--facet`（可重复）、`--dir`，以及与 `doc list` 相同的筛选（不含 `--parent`、排序与分页）（ADR-0052 D177） | `cli.doc-facets` | — |
| `doc classify` | 项目 | 写入 | 位置 `documents…`（与 `--batch` 二选一）、`--batch`、`--category` 或 `--clear-category`、`--sensitivity` 或 `--clear-sensitivity`、`--tag`（可重复）、`--untag`（可重复）、`--project`（ING-017，ADR-0052 D177） | `cli.doc-classify-result` | `doc_classify`（单事务事件） |
| `class list` | 项目 | 只读 | `--project`（ING-017） | `cli.class-list` | — |
| `doc show` | 项目 | 只读 | 位置 `document`（必填）；`--project`、`--content`、`--limit`、`--offset`、`--mask` | `cli.doc-detail` | — |
| `doc provenance` | 项目 | 只读 | 位置 `document`（必填）；`--project`、`--limit`、`--offset`、`--mask` | `cli.doc-provenance` | — |
| `doc reparse` | 项目 | 写入 | 位置 `document`（必填）；`--project`、`--until`、`--read-as`（D201）、`--invalidate-registered`、`--registered-confirmation <代号>`、`--list-registered` | `cli.parse-run` | `parse`（第 12.7 节） |
| `doc reparse-changed` | 项目 | 只读 | `--project`、`--limit`、`--after` | `cli.doc-reparse-changed` | — |
| `note add` | 项目 | 写入 | `--text`（`-` 读 stdin）、`--from-clipboard`、`--source`、`--on-duplicate`、`--no-parse`、`--project`；`--category`、`--tag`（可重复）（ING-017） | `cli.note-add-result` | `note_add`（单事务事件；接着的自动解析记 `parse`） |
| `parse run` | 项目 | 写入 | `--project`、`--limit`、`--retry-failed`、`--resume-held`（可带位置 `document`）、位置 `document`、`--until` | `cli.parse-run` | `parse`（第 12.7 节） |
| `parse status` | 项目 | 只读 | `--project`、`--failed`、`--limit`、`--offset` | `cli.parse-status` | — |
| `parse clear-cache` | 项目 | 写入 | `--project` | `cli.parse-clear-cache-result` | `ocr_cache_clear`（单事务事件，细节只有删掉的项数） |
| `password add` | 项目 | 写入 | `--stdin`、`--project`、`--until` | `cli.password-add-result` | `password_add`（单事务事件，细节只有序号与个数；接着的消费记 `parse`） |
| `password list` | 项目 | 缺省只读；`--reveal` 写入 | `--project`、`--mask` 或 `--reveal` | `cli.password-list` | `reveal`（仅显式披露） |
| `password remove` | 项目 | 写入 | 位置 `target`（序号或条目 ID，与 `--all` 二选一）、`--all`、`--project` | `cli.password-remove-result` | `password_remove`（单事务事件，细节只有序号与个数） |

- 新命令组 `batch`、`doc`、`note`、`parse`、`password`；所有命令都需要全局状态（全新环境上首次运行会自动初始化），项目作用域的命令用第 10.4 节的规则选择项目（命令级 `--project` > `project use` 的上下文 > 默认项目）。
- 参数类型是 `cli.import-params`、`cli.batch-list-params`、`cli.batch-show-params`、`cli.doc-list-params`、`cli.doc-show-params`、`cli.doc-provenance-params`、`cli.doc-reparse-params`、`cli.note-add-params`、`cli.parse-run-params`、`cli.parse-status-params`、`cli.parse-clear-cache-params`、`cli.password-add-params`、`cli.password-list-params`、`cli.password-remove-params`，`ArgSpec` 与它们逐字段一致（第 1 节）。`--depth`、`--max-files`、`--max-items`、`--limit`、`--offset` 是整数选项；`--max-size` 是文本（`500M`、`2G`，K/M/G/T 与 KB/MB/GB/TB 均按 1024 进制）；`--include`、`--exclude`、`--source-for` 可重复；`--no-parse`（`import`、`note add`）与 `--content`（`doc show`）是开关。
- 选项的含义、与配置 `import.*` 的合并规则（`--exclude` 取并集、`--skip-hidden` 取“或”、`--max-size` 缺省不设上限）见 ingest.md 第 5 节；每条命令至少有一条以命令名开头的示例，写命令声明审计动作并提供 `sample`，所以既有的注册表一致性测试（`arc_007_`）与“每个写命令都增加审计事件”（`log_001_`）自动覆盖它们。
- **`--no-ocr`（切片 6，ADR-0037 D77 第 2 点）**：`import` 与 `parse run` 都有：本次接着解析时不识别图片里的文字（与配置 `ocr.enabled` 取“且”），图片照常解析（尺寸、元数据、二维码），图片块记 `ocr = skipped_disabled`、文档带 `ocr_skipped`；与 `--no-parse` 同用时不起作用。
- **配置**：`import.on_duplicate`、`import.skip_hidden`、`import.exclude`、`import.allow_extensions`、`import.deny_extensions`、`import.max_file_size_mb`、`import.max_files`、`import.io_threads`（第 11.2 节）。
- **`--until`（ADR-0052 D174）**：`import`、`parse run`、`doc reparse`、`password add` 接着跑流水线跑到哪一段为止（含该段）：`none`（只做命令本身的登记）、`parse`、`extract`、`graph`、`index`（缺省）、`all`（再加模型段，只在开启了自动模型分析且模型可用时，第 18.4 节）。`import` 的 `--no-parse` 保留原义（只导入，加 ADR-0044 D142 对名字、来源、笔记的有界索引），与 `--until` 同用是 `USAGE`；`--limit`（`parse run`）只限解析段。界面调用这几条命令时传 `until = none`，处理交给后台推进。
- **`--category`、`--tag`（ING-017，ADR-0052 D177）**：`import` 与 `note add` 按批次给人工分类：类别 ID 取自 `class list`，标签是短文字（去首尾空白后 1–64 个字符，不含控制字符与换行，可重复）；整批适用，压缩包展开出来的子文件继承这一批的人工类别与标签；来源记为人工（入口：导入或随手记）。**已经有人工类别的一律不改**：手动归的、以前导入时指定的、随手记指定的都一样，来源也不变；没归过、只有规则归的、手动清掉的，照这次指定的归；标签照旧往上加。以前靠重复导入来改类别的，改用 `doc classify`。压缩包重复导入时，里面的子文件不重新展开，**没归过的子文件不会按这次指定的归**，要归用 `doc classify <文档>…` 按资料 ID 设置（`--batch` 会改整批，连手动归好的也一起改）；只提醒（`remind`）的重复项什么都不登记，类别也不用在它们上面。

  值与这次指定的不同、因此没改的，报告带可选的 `category`（没有时不输出；`batch show` 同样有，按现在的情况算，改过去以后就不在里面）：`requested`（本次指定的）、`kept`（份数，去重，含容器里的子文件）、`groups`（按来源与现在的类别分组：`source` 是 `manual` 手动归的，含随手记指定的，或 `import` 以前导入时指定的）、`documents`（至多 20 份，遮挡时省略 `file_name`）、`commands`（两种来源各一条完整命令，只改没改的那几份，以执行时为准）、`not_registered`（可选，只提醒而没有用上类别的份数）、`members_unclassified`（可选，容器里没归过类、没有按这次归的子文件数）。条目带 `kept_category`。判断依据是人工类别设下的时间不晚于这一批带来它的出处（同一项目库写事务的 HLC，相等也算）；一份资料在几个容器里都有时，导入指定的与最晚一次比，手动归的与最早一次比，用户在导入之后自己改的不算。容器在两次导入之后才展开时，子文件归成第一次指定的，对第二次算没改。`note add` 的结果带 `kept_category` 与 `classify_command`；只提醒、什么都没登记而类别没用上的带 `category_not_used`。类别 ID 不存在是 `USAGE`，不回显传入的标签文字。

- **契约里尚未开放的字段（ADR-0052 契约先行）**：`import` 的 `until`、`category`、`tag`，`parse run`、`doc reparse`、`password add` 的 `until`，`note add` 的 `category`、`tag`，`doc list` 的 `format_group`、`dir`、`dir_direct`、`entity_category`、`entity_type`、`tag`、`category`、`sensitivity` 已在契约与 Schema 里，但在核心的命令定义里登记为尚未开放（`pending_fields`）：命令行没有对应参数，注册表一致性检查不要求它们，经 JSON 调用时给了非缺省值以 `USAGE` 拒绝（只报字段名，不回显值）。核心线实现某个字段时，把它从 `pending_fields` 里去掉、加上对应的命令行参数，随之开放。本节与第 12.3、18 节描述的是开放之后的行为。

**读取方式（D201）**。`cli.import-params` 与 `cli.doc-reparse-params` 增加同一个可选枚举字段 `read_as`。CLI 写 `--read-as table` 或 `--read-as auto`，MCP 和桌面送同名 JSON 字段。MCP 的 `ingest_path` 路径导入复用导入契约，小文件上传的参数也引用同一个枚举，按提交的文件名判断，仍从 `job_status` 取得导入报告。省略参数保留已存选择，首次没有选择的按原读法。显式 `auto` 撤回选择。非法值在各入口均为 `USAGE`，只提示允许值。两命令的 `--help` 和用户文档说明适用文件、目录内的作用范围、缺省行为与撤回示例。

### 12.2 `import`

示例（虚构内容；路径、来源换成自己的）：

```text
# 导入客户提供的资料文件夹，记下来源
clairmap import D:\资料\临澜科技 --recursive --source "客户提供"
# 一次导入两个位置，补充资料的来源单独写（路径里含 = 时按已给的导入根取最长匹配）
clairmap import D:\资料\临澜科技 D:\资料\补充 --recursive --source "客户提供" --source-for "D:\资料\补充=现场拷贝"
# 排除临时文件，限制单个文件的大小（选项写在路径之前或之后都行）
clairmap import --exclude "*.tmp" --exclude "Thumbs.db" --max-size 500M D:\资料\临澜科技 --recursive
# 内容已在库里时不追加出处，只提醒
clairmap import D:\资料\临澜科技 --recursive --on-duplicate remind
# 指定目录里符合条件的文本按 TSV 读
clairmap import 示例目录 --recursive --read-as table
# 撤回这个目录里的指定，保留原来的目录和过滤选项
clairmap import 示例目录 --recursive --read-as auto
# 上次导入被中断：重跑同一条命令即续导；不想续就加 --fresh 另起一个批次
clairmap import D:\资料\临澜科技 --recursive --source "客户提供"
```

- **输出**：`cli.import-report`（`import` 与 `batch show` 共用）：`batch`（批次身份与状态）、`counts`（`files_seen`、`imported`、`duplicate`、`skipped`、`failed`、`dirs_skipped`、`dirs_not_recursive`、`bytes_new`、`bytes_dup`、`repaired`，以及 0 时不输出的 `restored`、`omitted_skipped` 与 `streams`）、`items`、`omitted`、`page`、`resumed`、`repaired_objects`、`limits_hit`，以及可选的 `parse`（本批次提交之后接着的自动解析的摘要，第 12.7 节；`--no-parse`、队列里没有任务（没有东西可消费）或解析因其他错误没有完成时没有；自动消费被沙箱拒绝或遇到冲突时仍有，`parse_unavailable` / `conflict` 为真、计数为 0）。`items` 按状态 `imported`、`duplicate`、`skipped`、`failed` 的顺序排列，**每种状态最多 `--max-items` 条**（缺省 100，上限 10000，各按遍历序；`--max-items 0` 合法，只给计数、不列条目），`page = {offset: 0, limit: max_items, total: 全部条目数}`，`omitted = total − 已列出数`；其余用 `batch show` 分页查看。重复项带 `duplicate_of`（首次导入时间、原文件名、批次、来源、方式，以及可选的 `first_source_auto`，规则见第 12.3 节）；把注销过或只剩历史版本的资料重新登记的重复项带 `restored = true`。`counts.restored` 是这样的份数，**是 `counts.duplicate` 的一部分，不要再加一次**，只是重复的份数是 `duplicate − restored`；`counts.restored_unknown = true` 表示这一批有旧版记下的重复项，其中有没有重新登记的没有记录，此时没有 `restored` 不等于 0（ingest.md 第 8.3 节）；`resumed`、`repaired_objects`（本次运行重写的对象数，累计值是 `counts.repaired`）、`limits_hit`、`parse` 是本次运行的信息，只有 `import` 的结果有。自动解析遇到冲突或被沙箱拒绝时**只提示、原命令照常成功**（`parse.parse_unavailable` / `parse.conflict` 为真，`taken` 等计数为 0，sandbox.md 第 14.6 节）；`--no-parse` 只导入，耗时不变长。`parse` 里另有可选的 `extract`：解析之后自动接续的抽取（第 14.2 节），文本输出在解析摘要之后多一行“抽取（自动）：…”；没有接续抽取时没有。`counts.dirs_not_recursive` 是可选字段（0 时不输出）：因为没有 `--recursive` 而没有进入的子目录数，含没有逐条记录的（被跳过条目的持久化条数到了上限之后只计数的那部分）。`counts.streams`（切片 5 起的可选字段，0 时不输出）：本批次读到内容并登记的 NTFS 备用数据流个数（新增与重复都算，跳过与失败的不算；只在 Windows 上可能非 0，见下面“备用数据流”）。
- **成功与部分失败**：没有 `failed` 条目、没有命中限额时 `ok`，退出码 0；有失败或命中 `too_many_files` 时结果集为 `PARTIAL`（退出码 10），信封 `ok = false`，`error = {code: "PARTIAL", message: "N 个条目失败", hint: "clairmap batch show <批次ID> --status failed"}`，**`data` 仍是完整报告**。被跳过的条目不算失败（原因码见 ingest.md 第 6.3 节）；重复也不算失败，不打断导入，提示在批次结束后随报告给出（ING-004）。
- **所有根都不存在或不可读**：`NOT_FOUND`，不建批次；部分根不可用时记为 `failed` 条目，其余照常导入。根落在本机自己的数据目录或密钥目录里：`DENIED`（全局链记 `denied`，ingest.md 第 5.3 节）。
- **文本呈现**（`render.rs`）：先一行摘要，如“批次 `<批次ID>`，扫描 N 个文件：新增 a、重复 b、跳过 c、失败 d；新增数据 X”；有重新登记的写成“新增 a、重新登记 r、重复 b、…”，这里的 b = `duplicate − restored`，并另起一行说明风险会重新列出、用 `clairmap finding list` 查看（`batch show` 看的是过去，只写当时重新登记了），条目也单列一段；`restored_unknown` 时在重复后面注明“旧版没有记录其中有没有重新登记的”。再按状态分段列条目，每段不超过 `--max-items`，余下提示“另有 n 项，见 `clairmap batch show <批次ID>`”；重复项一行写明“与文档 `<文档ID>` 相同（首次导入时间、原文件名、批次、来源或‘无’）”，自动取得的来源（下载地址）同样标注“（自动）”；续导时先提示“继续上次中断的批次”。所有来自资料的文本都经 `safe_display` 转义（第 12.5 节）。措辞以实现与 Schema 为准，这里只固定要点。 结果带 `parse` 时，报告末尾（空一行）是接着解析的摘要：“解析完成（导入之后）：处理 N 个任务，成功 a，失败 b，暂不支持 c，等待条件 d；沙箱等级 L2；操作 <操作 ID>”（有截断、降级、失败原因、`--limit` 提醒时各加一段）；没有开始的运行写“解析没有开始（导入之后）：沙箱不可用，任务留在队列里（运行 clairmap doctor 查看原因与修复建议）”或“…已有解析运行在进行…”，不写“解析完成”。
- **进度**：核心每 250 ms 与每组提交后发一个事件（阶段 `Scanning`、`Resuming{done}`、`Importing`、`Finishing`，加 `files_seen`、`completed`、`bytes_done`、`stalled`），**不含路径或名称**。CLI 仅在 stderr 是终端且未加 `--quiet` 时写单行刷新，并在开始时提示“可随时中断，重跑同一条命令即可续导”。`stalled` 是超过 60 秒没读到字节的在读文件数（网络盘或 FUSE 卡住时提示）。Ctrl-C 不特殊处理：进程直接结束就是崩溃路径（审计里一条 `interrupted`，要到下次打开项目库才补记，ingest.md 第 18 节）。**修订（D174、D175，ADR-0052）**：导入之后接着推进流水线时，进度事件依次给出各段的阶段（`Parsing`、`Extracting`、新增的图谱投影与索引两个阶段、`Analyzing`），CLI 刷新一行分阶段的进度，如“解析 120 / 340 · 抽取 80 / 120 · 图谱 60 / 80 · 索引 200 / 800”；结果数据另有可选的 `pipeline`（各段本次推进的摘要，与 `pipeline run` 的结果同形），原有的 `parse` 摘要（含 `extract`）保留。导入本身的 Ctrl-C 规则不变；推进流水线期间的 Ctrl-C 按第 18.5 节。
- **备用数据流（切片 5，ADR-0036 D67）**：Windows 上缺省把导入读到的每个文件的命名数据流各收成一个文档（文件管理器里看不到的隐藏内容，PRS-004），`--no-streams` 关掉（只在规范化请求里多一项 `no_streams`，所以与不加时的批次不是同一个请求；非 Windows 上没有流，开关无效果）。无名的主数据流、`Zone.Identifier`（仍是宿主的下载来源，ingest.md 第 9 节）与不是 `$DATA` 类型的系统流不成为条目。每条流是一个 `entry = file` 的条目，状态、原因码与计数与普通文件一致，路径写成 `宿主:流名`（`host.txt:hidden.txt`），文本输出里方式与关系标“备用数据流（隐藏内容）”，`doc list --parent <宿主文档>` 列出它；报告里 `counts.streams` 给个数，文本输出在“重复内容”之后多一行“其中备用数据流（隐藏内容）N 个”。流名按不可信文本处理（不合格的记 `skipped(invalid_name)`、不打开）。规则全文在 ingest.md 第 9.1 节。
- **续导**：重跑同一条命令（规范化请求相同）即续导上次中断的批次，已完成的条目不重复处理（ING-012）；`--fresh` 总是新建批次；已完成的批次不续导，重跑同一请求是新批次，显式读法按重复导入规则处理。详见 ingest.md 第 10 节。
- **读取方式回执（D201）**。`cli.import-report` 增加可选的 `read_as` 摘要，含显式请求 `requested`（如有），以及 `registered`、`unchanged`、`pending`、`parsed_as_table`、`failed`、`conflicts`、`inapplicable`、`existing_other_reading` 的文档数。对适用条目，`items[].read_as` 给出处置状态、未生效的固定原因及关联的解析代次（若有）。完成后显示“按表格读了 N 份”，仅统计本批登记读法后关联任务实际按 TSV 读完的文档。读法相同显示“没有变化”。上一代失败的，仍归入“没有变化”，同时显示上一代失败和 `clairmap doc reparse <文档ID> --project <项目ID>`。旧失败不算成本批解析失败。改读法复用排队或暂缓的任务时报告原代次及相应等待状态。自动消费因互斥、沙箱不可用或 `until = none` 未跑时，已提交的登记仍如实显示。复用队列任务时，后一次选择可能在认领前取代前一次。回执按登记的请求和关联任务实际派发的读法核对。登记过或当时“没有变化”、后来又改了读法的，旧回执计入 `replaced` 并写明，逐条给改回这次读法的命令，不将后一次的结果计为原请求的解析成功。
  - 一份都未受理时说明选项未起作用。若内容已在库而仍按其他读法，报告现状和改法。先未指定的 `.txt`、后交 `.tsv` 仍按文本读时，给出 `clairmap doc reparse <文档> --read-as table`。最早出处已按扩展名使用 CSV 或 TSV 的，说明其读法照旧。前代任务冲突的文件仍按正常导入状态归类，另说明“选择未记下”，列出资料或报告全批份数。写明等该文档当前解析结束后再执行回执里的完整命令。可逐份修改时，给出 `clairmap doc reparse <文档ID> --read-as <本次取值> --project <项目ID>`。原入口的文件名符合而已存出处不适用时，给出该文件的 `clairmap import <本次文件路径> --read-as <本次取值> --project <项目ID>`，按需带原 `--on-duplicate` 和控制接续解析的参数。汇总显示时在批次详情保留逐项命令。实际回执替换占位值，按现有路径展示及终端转义规则呈现。
  - `archive_txt_not_inherited` 计这批导入的压缩包及其嵌套压缩包中已登记的 `.txt` 成员出处，每条出处只数一次；从邮件等其他容器里展开出来的 `.txt` 成员同样没有继承，一并计入。说明这些成员没有继承本批指定，可逐份 `doc reparse --read-as table`。尚未完成展开时同时报告待处理的容器或等待条件，计数只覆盖已登记成员。
  - 回执从该批关联的解析结果读出 `first_column_only` 的文档数，并在已列条目里点明相应文档。对只在第一列有内容的资料提示“只有第一列有内容，口令、私钥可能认不出”，附 `clairmap doc reparse <文档> --read-as auto`。若按 `remind` 导入且此前没有可修改读法的出处，提示以本次文件名带 `--read-as auto` 重新导入。零字节文件和没有非空单元格的结果省略这项提示。截断或仅部分成功的结果，提示注明只针对已解析的部分。依据为已发布的代次摘要（storage.md 第 6.3.5 节）。
  - 图谱放不下的表格当场说明。一份资料发布进图谱的上限是 2 万个内容块（表格一格算一块）和 2 万条提及，图谱与回执用同一个常量；关系另有一份 2 万条的上限，图谱试过才知道，之后照样写明。逐条、`doc reparse` 与 `doc show` 的 `over_limit` 有三个字段：`certain` 为真是已经算出超过，为假是还没读完或没抽取完、按文件大小或块数估的“可能”；`holds_others` 为真是这份资料以前发布过，写着同一口令等内容的别的资料，风险也会跟着停住。第一次就放不下的只影响它自己；`split`（可选）是拆表的办法：`cells` 是一份最多的格数（19,999，表格自己占一块），`columns` 与 `rows` 是这份表的列数和每份大约多少行以内。行数按最密的一段算：不论从哪一行起，连续这么多行加上每份都要带的表头，单元格与提及都放得下（提及留 5% 余量，拆开后认出的条数可能略有出入），再往下取两位有效数字；空单元格不占块，不能拿列数去除。列数只用来显示，取最多的行有的列数，个别特别宽的行不算；一份里有几张表、每张单独都放得下时只有 `cells`；一行就放不下的省略 `split`；还没读完时只有 `cells`；还没抽取完时行数或格数只按单元格算，没读完整或抽取被截断时只看得到读进来的部分，两种都标 `estimated` 为真，说明里写没读到的部分可能更密、到时可能要再少一些；拆了没用的（如关系太多）省略。摘要的 `over_limit`、`over_limit_possible`、`over_limit_holding` 是相应的资料数。说明附改回原来读法的命令。建议把已在库的文本改按表格读时，可能放不下的一并写明后果。
  - `batch show` 提供同一摘要与分页条目，批次汇总不受分页影响。`import` 不等待后台时给出批次 ID 供补查。导入审计在 begin 记录显式选择（若有），在 done 或中断的 failure 记录已登记、没有变化、冲突和不适用的计数，解析运行按实际完成另记计数。审计不记文件名、路径或单元格内容。
  - 本批指定 `table` 时，摘要另有可选的 `undo_command`：按原来的导入根与遍历、过滤选项写成的 `clairmap import … --read-as auto`，供整批撤回；路径含控制字符等不能照抄的、Windows 上含双引号（含弯的）、`$`、反引号或 `%` 而不能同时在 cmd 与 PowerShell 里原样传到的、名称不是合法文字的，以及已删除出处不再回显路径的、遮挡显示时，都不给，由 `undo_unavailable` 写固定原因（`path`、`hidden`）。命令带原来的 `--max-files`。逐条的 `command` 给不出时同样由 `command_unavailable` 写原因，另有 `not_eligible`：库里那份没有 `.txt` 或无扩展名的出处。
  - 汇总、`doc show` 与 `doc reparse` 的读法一节都带 `project`（项目 ID），文本输出里供照抄的命令一律带 `--project`。
  - `import --help`、`doc reparse --help`、桌面勾选项与资料页两个按钮的提示都写明：会重新解析，在这份资料上人工登记的人员会失效，先列出名单、确认才做。
- **桌面导入与批量撤回**。导入面板给出“制表符分隔的 .txt 按表格读”，旁边说明也适用于无扩展名文件。每次打开默认不勾选，勾选才传 `read_as: table`，不勾选省略字段。后台有结果后在导入批次反馈中更新数量与提醒。资料页支持逐份“改回文本”。整夹撤回用 CLI 按原目录及原遍历、过滤选项重跑并加 `--read-as auto`，桌面反馈给出这条命令。
- **下一步建议**：见第 7 节（有失败建议 `batch show <批次ID> --status failed`，有重复或重新登记的建议 `--status duplicate`，`counts.dirs_not_recursive` 大于 0 建议加 `--recursive`，这个批次有出处记录时才建议 `doc list --batch <批次ID>`；接着解析的结果里有失败或等待条件的文档时建议 `parse status --failed`，沙箱不可用时建议 `doctor`，因 `--limit` 停下时建议 `parse run`，第 12.7 节）。
- **安全提示（写进帮助与用户文档）**：不要把其他本地用户可写的目录直接当导入根（ingest.md 第 1.3 节）；`--include`、`--exclude`、扩展名名单不是安全控制（ingest.md 第 1.2 节）；`--skip-hidden` 与配置取“或”，单次运行关不掉配置里的 `true`。

### 12.3 `batch` 与 `doc`

- **`batch list`**：缺省只列 `import` 批次（`--kind note` 列随手记，`--kind expand` 列解析时展开容器懒建的批次（切片 5 起：一次消费运行里第一次发布子文件时建、运行结束时 `done`，成员出处挂在它下面），`--kind all` 全部），按创建时间从新到旧，`--limit` 缺省 50；每行是批次与它的计数（运行中的批次是实时进度）。批次状态 `running`、`interrupted`（`running` 而没有存活的导入进程，派生）、`done`、`unknown`（`running` 而读不了它的操作锁文件，无法判断是否存活，派生，只用于显示；`batch list`、`batch show` 与导入报告只把那个批次显示为“状态未知（读不了操作锁文件）”，`batch show` 另有一行说明：检查操作锁文件的权限，修好后重跑同一条导入命令即可续导，其余批次不受影响）；批次 ID 在文本输出里显示完整 UUID，便于复制。
- **`batch show <批次>`**：输出同 `import`（`cli.import-report`，没有 `resumed`、`repaired_objects`、`limits_hit`）。`<批次>` 写完整 ID、ID 前缀、**随机后缀（至少 8 个字符）**或 `@last`（本项目最近一次导入）；不区分大小写、去首尾空白；能匹配多个批次时 `CONFLICT` 并列出候选（至多 10 个；错误信息写“共 N 个匹配，列出前 10 个”，N 是真实总数，建议提示写“共 N 个匹配，只列出了前 M 个：用更长的 ID 缩小范围”），找不到 `NOT_FOUND`。`--status imported|duplicate|skipped|failed` 只列这种状态；`--limit`（缺省 100，上限 10000）与 `--offset` 分页，条目按遍历序 `(seq, item_key)` 排列，`page.total` 是满足条件的总数，`omitted = total − 本页条数`。批次 ID 的前缀只有约 65 秒的时间精度，所以另给后缀与 `@last`。
- **`doc list`**：缺省列本项目的全部文档，`--batch` 只列某个批次出现过的文档（批次的写法同上），`--parent <容器文档>` 只列某个容器的直接子文件（`doc show` 的“所在位置”反向查：压缩包成员、邮件附件、嵌入对象或图片，以及 NTFS 备用数据流；容器的写法同 `doc show`，只给直接子文件，不再往下展开；`page.total` 是直接子文档的个数，同一内容只算一个文档）；按首次导入时间排列，`--limit`、`--offset` 同上；每行是文档摘要（`document_id`、`sha256`、`size`、`created_at`、`provenance_count`、首次出现的批次、文件名、来源与方式，以及可选的 `first_source_auto`、`parse_status`：`pending`（没有结果——没入过队，或最新一代在排队 / 运行中）、`parsed`（最新一代成功）、`failed`、`unsupported`，由最新一代的任务状态与结果行算出）。文本输出每行有“解析 <状态>”，末尾有“；来源 X”（没有首次来源则不列）：首次出处没有用户填的来源而有下载地址（Zone.Identifier 的 `HostUrl`）时，摘要里的 `first_source` 取下载地址并标注“（自动）”，`--json` 里 `first_source_auto = true`，规则与出处里的 `source` 与 `source_auto` 相同；用户填的来源不标注。
  - `--source` 看全部还在用的出处，任一条的来源包含这段文字就列，每份资料只列一次；`doc facets` 的来源计数与它的 `source` 筛选是同一口径（#357）。`--name`、`--type`、`--kind` 仍按首次出处。
  - `note add` 的内容已入过库时，`cli.note-add-result` 的可选 `existing_notes` 列出之前已有的、正文相同的几条随手记（当前版本，写法同 `doc show` 的 `notes`，先记下的在前，不含新建的这条，至多 20 条），`existing_notes_total` 是一共几条。`created_note` 为 `false` 表示没有新记，这时 `note_id` 是其中最早的一条，不一定是调用方要的那条；文本输出写“没有新记一条”并逐条列出来源、时间与编号，不单写 `note_id`。
- **`doc list` 的筛选与排序（ADR-0043 D136，界面的资料页要的能力，CLI 同样得到）**：`--source` 看全部还在用的出处，其余筛选按文档的**首次出处**判断（与摘要里的文件名、方式是同一条）。`--kind file|note`：随手记是首次出处为 `note add` 的文档，其余（导入的文件、展开出来的子文件、备用数据流）是文件。`--status`（可重复，取并集）：取值同 `parse_status`，另有 `none`（当前没有有效解析任务）；状态归解析模块，命令层先取可见文档的状态、导入模块按它过滤之后再分页，`page.total` 是过滤后的数。`--type`（可重复，取并集）：首次文件名最后一个点之后的扩展名，不分大小写、可带点，`-` 表示没有扩展名（含随手记）；它按文件名判断，不是解析识别出的格式。`--source`、`--name`：子串，不分大小写，按字面匹配（`%`、`_` 不是通配符）；`--source` 匹配任一条还在用的出处的来源（用户填的，没有时取下载地址），`--name` 匹配首次文件名（随手记没有文件名，不会被它列出）。各条件之间取交集，可与 `--batch` 同用；`--parent` 列的是容器的直接子文件，与这些筛选、排序同时给出时以 `USAGE` 失败。`--sort imported|name|size|type`（缺省 `imported`），`--desc` 倒序；按首次导入时间排序时，显示到同一毫秒的资料按首次文件名排序，文件名按小写比较。随后用入库 HLC 与文档 ID 保持翻页稳定，各键方向一致。其他排序键相同时沿用首次入库 HLC 与文档 ID。带筛选而没有结果时文本输出写“没有符合筛选条件的文档”。
- **资料导航：`doc list` 的新筛选与 `doc facets`（SCH-004，ADR-0052 D177）**：
  - `--format-group`（可重复，取并集）按下表的格式大类筛选。依据是当前有效解析代识别出的格式，没有解析结果时按首次文件名的扩展名（规则同 `--type`）；两者不一致时以识别出的格式为准。随手记不归格式大类，筛选值 `note` 单列它们。表随格式支持增减（需求清单附录 B、PRS-014），新格式登记进某一类，没有登记的归“其他”。

    | 大类 | 标识 | 格式 |
    |---|---|---|
    | 办公文档 | `document` | doc、docx、docm、wps、rtf、odt、pdf、ofd、ppt、pptx、pptm、dps、odp、html、htm、mht、mhtml、vsdx、drawio、txt、md、rst、adoc |
    | 表格 | `spreadsheet` | xls、xlsx、xlsm、xlsb、et、ods、csv、tsv |
    | 配置 | `config` | json、yaml、yml、toml、xml、ini、cfg、conf、properties、.env、plist、reg；运维连接配置（rdp、ovpn、WireGuard、ssh_config、tnsnames.ora、odbc.ini）；远程工具会话导出；开发工具导出（har、Postman 集合、OpenAPI） |
    | 代码 | `code` | java、py、js、ts、go、c、cpp、h、cs、php、rb、rs、kt、vue、jsx、tsx、sql、sh、ps1、bat、cmd、vbs、ipynb、tf、tfvars |
    | 日志 | `log` | log、evtx |
    | 图片 | `image` | png、jpg、jpeg、bmp、gif、tif、tiff、webp |
    | 压缩包 | `archive` | zip、7z、rar、tar、gz、tgz、bz2、xz；移动应用包 apk、aab、xapk、ipa、hap、wxapkg（PRS-014） |
    | 邮件 | `email` | eml、msg |
    | 密钥与证书 | `key_cert` | pem、key、ppk、p8、crt、cer、der、p12、pfx、jks、known_hosts、authorized_keys、kdbx、mobileprovision |
    | 其他 | `other` | 以上都不是：未识别格式、数据库文件（sqlite、mdb）、没有扩展名且未识别的文件 |

  - `--dir <目录 ID>` 只列在该目录下（含子目录；加 `--dir-direct` 只列直接位于该目录的）有活出处的资料。目录树按**全部活出处**的导入根与相对路径（`rel_path`）构成：第一级是导入根（同一绝对路径的多次导入合并为一个节点，显示根目录的最后一段名字，完整路径在详情里），往下按 `rel_path` 一段一段展开；同一份资料在多个位置出现就在多处列出。容器的成员不展开成目录，仍用 `--parent` 浏览；随手记没有路径，归虚拟节点“没有路径”。目录 ID 是核心给的不透明标识（`doc facets --facet dir` 返回），不接受原始路径字符串，避免非 UTF-8 名称与大小写、分隔符的歧义。
  - `--entity-category <大类>`（可重复，取并集）：含有该本体大类（本体规范 2.2 的 11 个大类，如 `credential`、`network`）任一类型的活提及的资料。
  - `--entity-type <类型>`（可重复，取并集）：含有该实体类型（如 `ip`、`private_key`）的活提及的资料；与 `--entity-category` 同给时两者取并集。
  - 两者都按当前抽取代、未被驳回的提及判断，不依赖图谱投影是否追平。大类与类型分成两个参数，是因为两者的标识可能同名（契约 `DocListParams` 的 `entity_category`、`entity_type`，与 `search filter --entity-type` 写法一致）。
  - `--tag <标签>`（可重复，取并集）：文档标签按文字匹配，含规则与 YARA 的标签（`ext_doc_tag`）和 ING-017 的人工标签。`--category`、`--sensitivity`（可重复，取并集）在 ING-017 接通后可用，取值见 `class list`，`uncategorized`、`unjudged` 分别选未分类、未判断；分类能力没有接通时显式使用是 `CONFLICT`（与 `search filter --category` 同一口径，ADR-0048 D160）。
  - 新筛选与已有筛选取交集，可与 `--batch` 同用，与 `--parent` 同用是 `USAGE`；排序与分页规则不变。新筛选的依据与已有筛选不同：已有的 `--kind`、`--type`、`--name` 仍按首次出处，`--source` 与目录按全部活出处。
  - **`doc facets`**：只读，给出各分面的取值与计数，参数是与 `doc list` 相同的筛选，加 `--facet`（可重复：`format`、`dir`、`source`、`batch`、`entity`、`tag`、`status`、`category`、`sensitivity`，缺省为当前可用的全部）。每个分面的计数按“除本分面以外的全部条件”计算，单位是资料（去重）。`dir` 分面给出 `--dir` 的直接子目录（不给 `--dir` 时是导入根）及其下的资料数；`entity` 分面按大类给出，并带各类型的计数。每个分面至多 200 个取值，多出时 `more` 为真。输出 `cli.doc-facets`：`total`（满足全部条件的资料数）、`facets`（分面、取值、显示名、计数、`more`），以及旧项目的导航摘要尚未补齐时的 `summary_incomplete`（计数标“统计中”，不当作完整）。目录名、来源、标签是资料或用户写的文字，Schema 标 `x-untrusted: true`，文本输出经 `safe_display`。按 D156 不做遮挡。类别和敏感级别沿用 `class list` 的显示名，空值分别显示“未分类”和“未判断”。批次显示“导入于 <时间>”，用首次开始时间（RFC 3339，UTC），缺本机运行记录时用批次创建时间。
  - **性能**：筛选与分面计数靠预聚合的导航摘要（每份资料一行：格式大类、所在目录、含哪些实体类型、标签），在出处、解析结果、抽取结果提交的同一事务里维护，属于可重算的派生数据；5 万份资料的项目上 `doc list` 带任意筛选与 `doc facets` 的 p95 不超过 1 秒（热库、发布构建），10 万份时可用（NFR-001）。旧项目的摘要由抽取段自动补齐（第 18 节）。
- **资料分类：`class list` 与 `doc classify`（ING-017，ADR-0052 D177 第 2 点）**：
  - `class list`：分类表（内置 12 类，以后加应用层与项目层的自定义类别）与三档敏感级别（`normal` 一般、`important` 重要、`core` 核心），各有 ID、显示名与说明；界面的筛选、分组与分类选择都按它生成（gui.md 第 10.12 节）。
  - `doc classify`：给一份或多份资料（位置参数，写法同 `doc show`），或 `--batch` 整批（含展开出来的子文件），设或清类别与敏感级别、加或去标签；每次调用至少改一项。人工设的值来源记为人工（入口：`cli`、`gui` 等），不被规则或模型的重新分类覆盖（D138）；清除人工值之后回落到规则或模型的值。一个写事务，记一条 `doc_classify`（`detail`：资料数、改了哪几个维度、旧值与新值的类别 ID 或级别、标签 ID；不记标签文字与资料内容）；归档项目 `DENIED`。输出 `cli.doc-classify-result`：各维度实际改动的资料数。`--only-kept manual|import` 与 `--batch`、`--category` 同用，只改这一批里导入时没改的那几份，不能同时改别的；不带 `--apply` 只预告：`preview` 给出现在的类别与份数，什么都不改；带了才改，名单在写事务里重算，刚被别处改过的不会被盖掉。
  - 规则分类在流水线的抽取段里随抽取与 YARA 分类的提交重算（来源记为规则，依据是规则表版本与规则 ID），不另设命令；模型分类随后续一步。`doc show` 与 `doc list` 的摘要带三个维度的当前值与来源（可选字段）。
- **`doc show <文档>`**：文档摘要（文本输出里有“首次来源：X”，自动取得的同样标注“（自动）”，没有来源则不列）、加密对象信息（`stored_size`、`key_id`；**不含对象 ID**）与首次出处。重复项（`duplicate_of`，即 `DuplicateInfo`）同样有可选的 `first_source_auto`：首次出处没有用户填的来源而有下载地址时，`first_source` 取下载地址并置为 `true`（`false` 时不输出），规则与出处条目、文档摘要相同；文本输出里重复项的“来源 X”同样标注“（自动）”（导入与随手记的重复提醒都是）。`<文档>` 写完整 ID，或含 `doc_` 至少 8 个字符的前缀；含糊时 `CONFLICT` 并列出候选。切片 4 起还带解析摘要（`parse`：状态、解析器与版本、识别出的格式与编码、是否与扩展名不符、质量标记、块数；没有结果时说明原因——没入过队、仍排队、失败或“识别为 X，当前版本还不能解析”；切片 5 起容器类文档另有 `members`（列出与已展开的成员数），质量标记多了 `multi_volume`（分卷压缩包，只列出了本卷）等，`doc show` 对它有一行提示；切片 7 起另有可选的按格式统计 `stats`（ADR-0038 D89 第 1 点，从存下的 IR 计数、字段都可选：PDF 的 `pages`、`scanned_pages`、`ocr_lines`、`actions`、`attachments`；docx / doc 的 `paragraphs`、`tables`、`comments`、`revisions_inserted`、`revisions_deleted`、`hidden_text`；pptx / ppt 的 `slides`、`hidden_slides`、`notes`），文本输出是一行“统计：…”）与处理链（`chain`：LOG-005，按代次列出每次尝试的时间、耗时、种类、解析器、沙箱等级与缺失项、结果与原因；切片 8 起每次尝试带阶段 `stage`——`parse`、`extract`，切片 8b 起还有 `classify`，缺省视为 `parse`，抽取的尝试 `parser_id` 是 `clairmap.rules`、没有沙箱等级；另带抽取一节 `extraction`，第 14.3 节）。`--content` 按 IR 渲染一页内容块（PRV-001）：`--limit` 缺省 200 块、上限 10000，`--offset` 按块翻页（都只与 `--content` 一起有意义）；有页、工作表、幻灯片时按它们分组，每块前面是定位（如 `L12-18`），表格画成网格（行列数为 0 时以单元格为准，表示流式解析时未知），过宽的单元格截断并标省略号，`key_value` 写成“键 = 值”，隐藏内容与字符串兜底的块有标注；全部经 `safe_display_content` 转义（保留换行，其余控制字符与格式字符转成可见代号，PRV-002），不解释任何标记。块文本是资料内容，`--json` 里同样保持原值（第 12.5 节）；遮挡随 SEC-012（切片 9）。
  - 正文遮挡使用同一文档、同一解析代次的全部敏感候选。已识别的秘密原值达到 4 个 Unicode 字符时，逐字遮挡其在正文中的所有出现，区分大小写，允许前后紧邻字母数字，并合并重叠区间。短值仅按原有提及区间遮挡，当前页仍有未遮挡的同值时给出“部分内容无法核对”提示。
  - `doc show` 在核对文档可见性的同一项目读快照里，查找引用该文档且仍可见的笔记版本。`cli.doc-detail` 的可选字段 `notes` 为 `[{note_id, version_id, state, origin}]`，两个 ID 均为完整 UUID，按 `note_id`、`version_id` 升序排列。`state` 沿用 `note history` 的 `current`（当前）和 `superseded`（已被替代）。可以为同一文档列出多条笔记的版本，已删除的笔记和版本不列，没有可列的版本则省略字段。`origin` 是这个版本自己的 `batch_id`、`source`（及 `source_auto`）、`recorded_at`、第几版 `version` 与共几版 `versions`，只取自它自己的出处；那条出处已撤下（版本已被替代）时省略，不用同一份资料的别的出处代替。文本输出也列出这些 ID、状态与来源、时间、版本，遮挡时 ID 保持原值，来源按出处的规则遮挡。`cli.note-edit-result` 与 `cli.note-delete-result` 带同样的可选 `origin`（编辑后的、删除前的当前版本）。
  - 文档摘要的 `first_batch_id`、`first_source`、`first_file_name`、`first_method` 都取最早一条还在用的出处，可选的 `first_imported_at` 是同一条出处的时间；更早的出处已撤下时它比 `created_at`（首次入库）晚，展示来源时配这一个时间。
  - 仅有历史版本引用的文档仍须用 `note show --version` 读取（第 12.11 节）。
  - D201 增加可选的 `read_as` 详情，含能否指定的 `eligible`、已存 `choice`（如有）、生效代次和 `table_content`（如有）。最早出处是 `.csv`、`.tsv` 而选择不起作用的，`reason` 为 `table_by_file_name`，说明读法照旧。当前结果确实使用用户指定的 TSV 读法时显示“按用户指定读成表格”。已登记但未生效时显示当前生效读法及等待或失败状态。只有第一列有内容时按导入回执的规则提示。空文件与全空表无提示。桌面资料详情和阅读器使用同一份结果。资料页在“重新解析”旁显示“按表格重新解析”和“改回文本”，用 `eligible` 判断是否适用，不看内容形状。
  - D201 将派发提示与 IR 声明扩展名分别传递。对显式指定的文本，给 worker 的 `format_hint` 是 `tsv`，核心用最早有效出处文件名的真实扩展名填 `declared_extension`，无扩展名时留空。实际读成 TSV 时 `detected = tsv`，显式指定本身不触发 `extension_mismatch`。worker 按收到的格式提示比对，所以显式指定的由核心按真实扩展名与识别出的格式重新比对，规则与 worker 相同：真的 `x.zip` 不算不符，`x.pdf` 实为文本仍算不符。与同内容 `.tsv` 的 TSV 结果相比，编码、解析器、表格块、提及定位与发现等价，IR 的 `format.declared_extension` 可不同，详情和回执还会反映各自的文件名、出处及用户选择。
  - 资料列表的 `--type` 仍筛真实扩展名，例如 `--type txt`，无扩展名用 `--type -`。`--format-group` 和桌面格式分面按识别结果分组，成功读成 TSV 的资料进入表格组（`spreadsheet`）。缺解析结果时沿用真实扩展名归组。
- **`doc provenance <文档>`**：全部出处，按导入时间排列（首次在前），`--limit`、`--offset` 分页；每条有 `path`、`rel_path`、`file_name`、`size`、`file_modified_at`、`file_created_at`、`source`、`client_id`、`imported_at`，`appended_duplicate` 标出“内容重复时追加的出处”，随手记的出处没有路径。Windows 上有 Zone.Identifier 的信息（ING-008，D31）：`zone_id`（安全区域数字）、`origin_url`（下载地址，`HostUrl`）、`referrer_url`（引用页）与 `zone_raw_b64`（原始字节，至多 4096 字节，原样保存作为证据）。核心导入时按 ingest.md 第 9 节的边界解析，格式异常时解析字段为空而 `zone_raw_b64` 仍在；用户没填 `source` 而有下载地址时，输出里的 `source` 取 `origin_url` 且 `source_auto` 为 `true`（库里的 `source` 仍是 `NULL`）。文本输出显示下载地址、引用页与安全区域（数字加含义：0 本机、1 本地 Intranet、2 受信任的站点、3 Internet、4 受限制的站点），原始数据只显示字节数，内容在 `--json` 的 `zone_raw_b64`。URL 常带令牌，不渲染成可点击的链接，遮挡随 SEC-012（切片 9）。路径不是合法 Unicode 时 `path_lossy` 为真，无损字节在 `path_raw_b64`。
- 三个只读命令都不写业务数据、不记审计事件；归档项目可读。项目库是旧版留下的，先照正常打开升级（见第 18.3 节）。

### 12.4 `note add`

```text
# 正文从 stdin 读：不进命令行参数，也不进进程列表
clairmap note add --text - --source "现场访谈"
# 从剪贴板读
clairmap note add --from-clipboard --source "现场访谈"
# 内容已存在时只提醒，不建新笔记
clairmap note add --text - --on-duplicate remind
```

```powershell
# PowerShell 5.1 的管道默认用 ASCII，会把中文变成 ?：先设 UTF-8，再把文件内容（或其他命令的输出）交给 stdin
$OutputEncoding = [System.Text.UTF8Encoding]::new()
Get-Content -Raw -Encoding UTF8 .\访谈记录.txt | clairmap note add --text - --source "现场访谈"
```

- **输入三选一**（互斥）：`--text <文本>`、`--text -`（读 stdin）、`--from-clipboard`。都没给且 stdin 与 stderr 都是终端时逐行交互输入（Ctrl-D 或 Ctrl-Z 结束，不经过 argv，读取失败的处理见第 4 节）；都没给且不满足这个条件（stdin 不是终端，或 stderr 被重定向）是 `USAGE`，建议文字（`STDIN_HINT`）写明 `--text -` 的用法（含 PowerShell 的 `$OutputEncoding`），并说明标准输入或标准错误被重定向（管道、文件、脚本）时不会进入交互输入，请用 `--text -`。
- **不要把正文写进 `--text "<正文>"`**：命令行参数会进 shell 历史、进程列表、Windows 事件 4688 与 PowerShell 脚本块日志，帮助文字与全部示例都用 stdin、剪贴板或交互输入（与第 4 节“秘密值不经命令行参数”同类的考虑）。
- **有界读取与解码**：stdin、剪贴板与 `--text` 同一上限 16 MiB（超限立即报错，不读完整个输入，提示“较大的文本请先存成文件再用 `import`”）；先认 BOM（UTF-8、UTF-16LE、UTF-16BE），无 BOM 时严格 UTF-8；严格失败且能无损按 GB18030 解码时回退，**在 stderr 提示“按 GB18030 解码”**；都失败是 `USAGE`，不回显内容。笔记原样保存，不改写换行。**没有任何可见字符**（空文本、只有空白、控制字符与零宽、双向控制、BOM 等格式字符）是 `USAGE`，不写对象、不记事件；有可见字符时原样保存，两端的零宽字符不去掉。
- **剪贴板**：Windows 原生读取，Linux 与 macOS 经 `wl-paste`、`xclip`、`xsel`、`pbpaste`（只在 `/usr/bin`、`/bin` 找且要求属主为 root，不经 shell，3 秒超时，D33）；找不到工具、剪贴板为空或不是文本、外部工具失败（启动失败、被信号终止、非零退出且有输出）、输出过大或编码不合法都是 `USAGE`，提示改用 stdin；被占用是 `CONFLICT`；只有超时是 `INTERNAL`。Linux 上 `xclip -o` 与 `wl-paste` 在剪贴板为空或没有文本类型时以非零退出码结束且没有输出，平台层把“超时内结束、没有任何输出的非零退出”归为“没有文本”（真实退出码因版本而异，实机行为待验证）。macOS 的 `pbpaste` 另固定 `LANG=en_US.UTF-8`（D33）。
- **来源**：`--source` 去掉首尾空白后最长 200 个字符，拒绝控制字符与不可见的格式字符（行与段分隔符 U+2028、U+2029，阿拉伯字母标记 U+061C，蒙古文元音分隔符 U+180E，零宽、双向控制、软连字符、BOM 等；与项目名称、`import --source` 用同一份字符集：`clairmap_core::text::is_unsafe_char` 加控制字符）；纯空白当作没填（存 `NULL`）。
- **输出**（`cli.note-add-result`）：`note_id`、`document_id`、`batch_id`、`provenance_id`、`created_note`、`created_document`、`restored`（可选：内容对应的资料以前注销过或只剩历史版本，这次重新登记了）、`size`、`duplicate`（同内容已存在时的首次出现：导入时间、来源、批次与方式；来源没有填而有下载地址时取下载地址并标“自动”，规则同第 12.3 节）。可选的 `parse` 是随手记提交之后接着的自动解析的摘要（同 `import`：`--no-parse`、队列里没有任务或解析因其他错误没有完成时没有，被沙箱拒绝或冲突时带标志）；里面的 `extract` 是接着的抽取（第 14.2 节）。CLI 新增笔记缺省推进到抽取完成，图谱与索引有界接续；界面仍可用 `no_parse` 只登记，由后台推进。`append`（缺省）总是新建笔记、批次与出处；`remind` 且内容已存在时**不建**笔记、批次、出处（重新登记的除外，照常新建）：`created_note = false`，`batch_id` 与 `provenance_id` 为空，`note_id` 是已有笔记中最早的一条（内容只作为文件导入过则为空），`duplicate` 有值。`--on-duplicate` 缺省取配置 `import.on_duplicate`，再缺省 `append`。
- **文本呈现**：笔记 ID、文档 ID、大小、批次 ID 与重复提醒之后，结果带 `parse` 时末尾（空一行）是接着解析的摘要（措辞同 `import` 的，触发方式写“随手记之后”）。
- **下一步建议**：内容重复时建议 `clairmap doc provenance <文档ID>`；接着解析的结果给出的建议同 `import`（第 12.2 节）。
- **归档项目**：`DENIED`，全局链记 denied（第 10.6 节）。

### 12.5 名称不可信与终端输出

导入报告、文档详情与出处里的路径、文件名、来源、批次根与 URL 都来自资料，是**不可信文本**（ingest.md 第 13 节）：

- **文本输出**：全部经 `clairmap_core::text::safe_display`（U+180E 与软连字符 U+00AD 同样转义）：C0 控制字符（含 `\t \n \r`）、DEL、C1、U+2028/2029、U+061C、U+200E/200F、U+202A–U+202E、U+2066–U+2069、零宽字符与孤立代理项显示成 `\u{..}` 或 `\xNN`；stderr 上的提示同样转义。测试用含 ESC 序列与 RLO 的文件名夹具确认终端输出里没有原始控制字节。
- **`--json`**：保持原值，消费方自负转义（第 2 节）。
- **下一步建议与错误信息**：只插值批次 ID 与文档 ID，不插值名称；错误信息不回显路径、来源与内容；clap 层的用法错误同样不回显用户给的内容（第 7 节）。
- **来源的显示**：来源为空显示“无”（库里是 `NULL`）；用户没填而取自 Zone.Identifier `HostUrl` 的来源（`source_auto`，ING-008）标注“自动”；Zone.Identifier 的下载地址与引用页是 URL，按“可能含令牌”的敏感值处理：不渲染成可点击的链接，遮挡模式下的遮挡随 SEC-012（切片 9）；原始数据 `zone_raw` 在文本输出里只显示字节数。

### 12.6 错误码、归档与并发

| 情形 | 错误码 |
|---|---|
| 参数不合规：非法 glob、大小文本、`invalid_root`（Windows 的设备路径、备用数据流写法、保留名、以点或空格结尾）、`--source-for` 没有对应的导入根、`--max-items` 超过 10000、`limit` 为 0 或超过 10000、`--max-files` 为 0（来自配置的非法 `import.*` 值同样，报错写明键与来源）、笔记没有任何可见字符或超限或指定了多个输入源、剪贴板读取失败（找不到工具、为空或不是文本、外部工具失败、过大、编码不合法，提示改用 stdin）、交互输入读取失败（提示改用 `--text -`）、文档 ID 短于 8 个字符（含 `doc_`） | `USAGE`（2） |
| 所有导入根都不存在或不可读；批次、文档不存在 | `NOT_FOUND`（3） |
| 批次或文档的选择含糊（列出至多 10 个候选）；同一个请求的批次正在另一个进程里运行；数据库被占用（`db_busy`：另一个进程长时间占用项目库，重试到 5 分钟期限仍等不到写锁，建议稍后重跑同一条命令即续导；随手记写“这条笔记没有保存，稍后重跑”）；剪贴板被别的程序占用；对象文件被别的程序占用（`Locked`：随手记写对象或读对象时遇到，建议稍后重跑，不建议运行 `doctor`；导入里它是条目级的 `failed(locked)`，不是错误码）；导入登记之后发现项目状态不是 `active`（删除中等）；项目里有存活的导入时 `project archive` 与 `project delete` | `CONFLICT`（4） |
| 归档项目的导入与记笔记（含导入开始之后、登记之前被并发归档：登记后的状态复核发现，全局链记 `denied`，错误信息是归档项目的，先 `clairmap project unarchive`）；导入根在本机自己的数据目录或密钥目录之内；导入期间项目被删除 | `DENIED`（5） |
| 对象存储或项目库的完整性问题 | `INTEGRITY`（6） |
| 导入有失败的条目，或命中 `too_many_files`（`data` 完整） | `PARTIAL`（10） |
| `doc reparse` 的资料上有人工处理过的实体而没有确认：什么都没改，名单在 `data.registered_loss.held`（第 12.7 节） | `USAGE`（2） |
| `parse run`、`pipeline retry` 照做了没有影响的，留下了上面有人工处理过的实体的资料：名单在 `data.registered_loss.held`（第 12.7 节） | `PARTIAL`（10） |
| `parse run` / `doc reparse`：沙箱不可用或中途停止（任务留在队列里）；本项目已有存活的解析运行、`doc reparse` 的文档最新一代仍在排队、项目库被长时间占用（都是带结果数据的失败，`data` 里 `parse_unavailable` / `conflict` 为真，第 12.7 节） | `SANDBOX_UNAVAILABLE`（7）/ `CONFLICT`（4） |
| 磁盘写满等环境问题（提示“腾出空间后重跑同一条命令即续导”）；`storage_io`（对象存储的读写错误：导入里是连续 64 个条目都失败才升级为致命，随手记是单次失败；提示检查数据目录的权限与所在磁盘的剩余空间与健康状况，修好后重跑即续导）；剪贴板读取超时；输出写入失败（磁盘写满等，管道提前关闭除外） | `INTERNAL`（1） |

- **并发**：同一项目可以同时运行多个导入进程（WAL 串行写，硬链接发布与 `ON CONFLICT` 保证安全）；同一批次同时只有一个进程在续，另一个得到 `CONFLICT`（被拒的尝试在项目链记一条 `failure`，`error_class = op_conflict`）。项目里有存活的导入时，`project archive` 与 `project delete` 以 `CONFLICT` 失败，不需要打开加密库就能判断（ingest.md 第 15 节）。
- **审计**：`import` 与 `note add` 的事件 `detail` 只有计数、ID、枚举与布尔，不含路径、文件名、来源与正文（log-events.md 第 3、6 节）。

### 12.7 解析命令（PRS-001、PRS-007、LOG-005，ADR-0035 D55）

- **自动解析是常态**：`import`、`note add` 在自己的批次提交之后接着消费本项目的解析队列（`--no-parse` 跳过）；所以 `parse run` 不进简要帮助（第 7 节），只在完整帮助里。**修订（D174，ADR-0052）**：`import`、`parse run`、`doc reparse`、`password add` 消费解析队列之后缺省接着把抽取、图谱、索引跑到追平，`--until` 可提前停；界面里这些命令只登记、由后台推进（第 18 节）。
- **`parse run [--limit N] [--retry-failed] [--resume-held [文档]]`**：手动消费本项目的队列，直到队列空或处理了 `--limit` 个任务（本次运行里的重试不另算；停下来时 `limit_reached` 为真）。`--resume-held` 先把暂缓（`held`）的任务放回队列再消费，缺省放回本项目的全部，带位置参数 `文档` 时只放回那一棵树（该压缩包或树里任一成员的文档，写法同 `doc show`，不存在 `NOT_FOUND`、含糊 `CONFLICT`；必须与 `--resume-held` 同用，否则 `USAGE`）。只放回“最新一代仍是 `held`”的任务（暂缓期间被 `doc reparse` 重新解析过的文档，旧一代的 `held` 行留着），代次与尝试次数不变；没有可放回的也照常消费（`requeued` 记 0）。放回与随后的消费是两件事：放回与 `--retry-failed` 的重新入队、unsupported 的自动重排在同一个写事务里，记一条 `parse` 事件（`detail = {requeued}`，个数是三者之和）；消费运行的 `trigger` 是 `resume`（没有 `--resume-held` 时是 `manual`）。`--retry-failed` 先把普通读取可见且最新一代仍为 `failed` 的任务重新入队（代次不变，尝试次数清零）；“认得出、但这一版不能解析”（`unsupported`）而所识别的族现在已有登记种类的文档也在同一件事里自动重新入队（D51 第 6 点；本切片没有任何族登记种类，所以不带 `--retry-failed` 时不开这个事务，切片 5、7 登记种类后自动生效）。重新入队与随后的消费运行是两件事：重新入队是消费运行**之前**的一个写事务，自己记一条 `parse` 事件（`detail = {requeued}`，log-events.md 第 3 节）。输出 `cli.parse-run`：`op_id`、`trigger`、`taken` 与各结果的尝试数（`done`、`failed`、`unsupported`、`blocked`、`retried`、`redirected`、`truncated`）、`failures`（各失败原因的尝试数）、`warnings`、沙箱信息（`sandbox_level`、`degraded`、`missing`、`net_basis`、`exposed_volumes`，sandbox.md 第 14.6 节）、`limit_reached`，切片 5 起另有 `held`（本次暂缓的任务数）、`children_published`（本次展开并发布为文档的子文件数）与可选的 `estimate`（见下面“长树提醒”）、可选的 `extract`（解析之后自动接续的抽取，第 14.2 节；`doc reparse` 与 `password add` 的结果数据同样有它）。同一项目同时只有一个消费运行。
- **`parse run --ocr-pending`（切片 6，ADR-0037 D77 第 2 点）**：先把带质量标记 `ocr_skipped` 的文档（OCR 被关闭或模型不可用时解析的）以新代次重新入队，再消费；用途是关过 OCR 或补齐模型之后补做。文档 ID 不变，已有的块 ID 按定位计算不变，只是多了 OCR 的 `text_line`。与 `--no-ocr` 同用是 `USAGE`。重新入队记一条单事务的 `parse` 事件，同 `--retry-failed`。
- **`parse status [--failed] [--limit N] [--offset N]`**：只读。各状态的任务数与失败原因的分类计数，另按“等待口令”（`awaiting_credentials`：`blocked` 的任务数）、“超出安全上限”（`over_limit`：以 `archive_limit` 失败的任务数）、“已暂缓”（`held`：`held` 的任务数，`parse run --resume-held` 接着处理）三个计数分开给出（D68 第 4 点）；`--failed` 列出失败与待处理的文档与原因——最新一代是 `failed`、`unsupported`、`blocked` 或 `held` 的，各带自己的状态与原因（等待口令与已暂缓的没有原因）；任务做完了却没有读到内容的也列，状态是 `done`，原因是 `unreadable`（加密或分卷）或 `unparsed_format`（还不支持的格式）（分页，`--limit` 缺省 100、上限 10000）。文本输出里三类分开成行；下一步建议：等口令 → `clairmap password add`，已暂缓 → `clairmap parse run --resume-held`。输出 `cli.parse-status`。
- **解析统计口径**。`project stats`、`doc list` 和界面的概览、待处理均按普通读取可见的资料计算。每份资料看最新一代任务，已删除或仅保留历史的资料不计入。只在最新一代为 `failed` 时计入解析失败。退役表示先前的任务随资料退出普通读取范围而撤销；资料恢复可见时通常会排新一代。若仍可见而最新一代为 `retired`，则当前没有有效任务，`doc list` 省略 `parse_status`，可用 `--status none` 筛出，`project stats` 计入 `none`。`pending` 用于正在排队或运行，以及旧库中任务已完成但缺少结果的情况。
  - `parse status` 的任务数、失败原因及 `--failed` 清单都来自可见资料的最新有效任务，沿用任务状态名称；`project stats` 的 `parsed` 还要求当前代次有生效结果。概览和待处理失败角标使用 `project stats.attention.parse_failed`，失败列表使用 `doc list --status failed`，“全部重试”调用 `parse run --retry-failed`。旧代次可在处理链中查询。
- **`parse clear-cache`（切片 7，ADR-0038 D86 第 4 点）**：清空本项目的 OCR 缓存（`prs_ocr_cache` 的全部行，各文档、各 OCR 配置标识的都清）。缓存只是加速：同一份文档重新解析时，识别过的图片直接取用缓存；清空不改任何解析结果、不碰解析队列、不启动沙箱，之后重新解析的图片重新识别并重新写入缓存。命令名是两段（`parse clear-cache`），因为命令名至多两段（第 1 节）。一个写事务，经审计写入口记一条 `ocr_cache_clear`（`target` 是项目 ID，`detail = {removed}`：删掉的项数；没有文档、图片与识别出的文字），缓存本来是空的也照常成功并记一条（`removed = 0`）；事务失败时写入口另记一条 `failure`。归档项目 `DENIED`（同其他写命令，第 10.6 节）。输出 `cli.parse-clear-cache-result`（`removed`）；文本输出是一行“已清空本项目的 OCR 缓存，删除 N 项。”。没有下一步建议。当前项目的缓存规模可用 `doctor` 查看（第 8 节 `OCR_CACHE`）。
- **长树提醒（按预计耗时，ADR-0036 D62 第 3 点）**：展开多少不设固定上限，按本机速度估算。耗时模型是每种 worker 种类（`text`、`container`）各一个的“每份文档的固定开销 + 每 MiB 的耗时”：取本项目最近 500 次成功尝试（尝试记录的耗时与按文档查到的输入字节数）做最小二乘拟合；样本不到 20 个用随包初值（保守，Linux 上 2026-12-04 用生产 worker 实测取的，见 `modules/parse/estimate.rs` 的注释；Windows 的初值待实测）；样本够但拟合退化（斜率或截距为负、输入大小没有差别）时固定开销取样本的平均值、每 MiB 的耗时取初值的。判断时机是**容器任务提交、子文件入队之后**：算这棵树里还排着的任务（`queued` 与 `held`，子文件的长度已知，种类按扩展名查，嵌套的容器按已知部分算——所以预计只会越算越大）的预计耗时，除以实际并发数得到墙钟时间；任务很多时只逐个算前 20,000 个、按平均值放大。超过 `parse.confirm_minutes`（缺省 30 分钟，0 从不提醒）时：
  - 交互终端里提示一次：“文档 X 展开后还有 N 个文件要处理（共 Y），按本机速度预计还要 Z。继续(1) / 暂缓这个压缩包(2) / 本次都继续(3)”——`1` 或直接回车继续，`2` 暂缓，`3` 本次都继续；其他输入再问一次，仍是其他、输入结束、读取失败都按继续（能提醒就不拒绝）。提示里只有树根的文档 ID 与计数，经 stderr，不进 stdout。提示在另一个线程上等回答，期间别的树照常处理（取任务、提交结果、报进度都不断），只有这棵树的任务先不取；同一时刻只问一棵树，别的树也超了阈值的排在后面、前面的答了再问（它们的任务同样先不取）；
  - “继续”：这棵树的阈值翻一倍，预计耗时再翻一倍才会再问；“暂缓这个压缩包”：这棵树还排着的任务进 `held`（结果数据 `held` 计数，下一步建议 `clairmap parse run --resume-held`）；“本次都继续”：本次运行不再问任何一棵树；
  - 非交互（没有终端，或带 `--json` / `--quiet`）不问，按 `parse.on_long_tree`：`continue`（缺省）照常处理，`hold` 直接暂缓；两种取值下结果数据都带 `estimate`（`remaining_secs`：整个队列里还排着的任务（含暂缓的）的预计耗时；`confirm_minutes`；`basis`：`measured` 或 `builtin`；`long_trees`：本次运行里预计耗时超过阈值的树数），文本输出给一行“预计还要 …”。`estimate` 只在本次运行有容器任务提交过子文件、并且报进度或 `parse.confirm_minutes` 大于 0 时才有。
  - 展开本身（解压、加密写入）发生在提问之前，受可用空间与安全上限约束，随时可以 Ctrl-C 中止、下次接着来。
- **结束前的口令提示（ADR-0036 D63 第 5 点）**：`import`、`note add`、`parse run`、`doc reparse` 在交互终端里运行（标准输入与标准错误都是终端，没有 `--json`、`--quiet`）且本次运行有任务进了 `blocked` 时，在结束前提示一次：“N 个加密文件需要口令，输入口令（直接回车跳过）”，**无回显**读一行（`password add` 的规则：空行、超过 256 字节、读取失败都是跳过）。输入了就等同 `clairmap password add`（加入口令本、`blocked` 的任务以新代次重新入队、审计记 `password_add`）并接着消费（触发方式 `password`，不限数量），直到回车跳过、口令本里已经有这个口令（没有重新入队，提示说明）或不再有新的 `blocked`；口令本已满、加入失败只给提示。几次运行的计数累加成一份结果数据（`op_id` 是第一次运行的；`blocked` 取最后一次的——它是还在等口令的任务数）。非交互时不提示、不再消费，只在结果里计数，下一步建议 `clairmap password add`。
- **`doc reparse <文档>`**：排入新一代或复用未认领的排队任务后，接着消费本项目的**整个队列**，输出同 `parse run`。`doc reparse` 即使读法相同也执行解析。`held` 按原来的手动重解析规则排新一代，旧暂缓任务不会恢复。`blocked` 也排新一代，仍遵守口令要求。新一代成功后旧块删掉，只留摘要行（D54 第 5 点）。失败时保留旧结果。已有运行中的任务以带数据的 `CONFLICT` 报告（下一条）。`<文档>` 的写法同 `doc show`；不存在 `NOT_FOUND`，含糊 `CONFLICT`（列出候选）；归档项目 `DENIED`。
- **`doc reparse --read-as`（D201）**。例如 `clairmap doc reparse <文档> --read-as table`，撤回用 `clairmap doc reparse <文档> --read-as auto`。只支持有适用出处的资料（ingest.md 第 8.5 节）。随手记及备用数据流报 `USAGE`。其他不适用的资料说明原因和现有读法。显式选择与任务登记在同一事务。未认领的排队任务沿用原代次并按新选择派发。任务已认领时返回 `CONFLICT`，明确说明选择未记下，提示等当前解析结束后执行 `clairmap doc reparse <文档ID> --read-as <本次取值> --project <项目ID>`。不带读法参数的冲突重试命令省略 `--read-as`，原请求有 `--until` 时随命令列出。
  - `cli.parse-run` 增加可选 `read_as`，含目标文档 ID、显式请求 `requested`（如有）、`registered`、目标代次（如有）、是否复用原任务、该代状态、实际解析格式及非空的 `table_content`（如有）。只有该代成功且实际派发读法与请求相符，才报告已经按指定读法解析。复用中的选择被后一次取代时按导入回执的规则报告。最早出处是 `.csv`、`.tsv` 的，`reason` 为 `table_by_file_name`，不报成被取代。如果选择和任务已提交、消费未开始或失败，回执说明选择已记下，给出 `doc show` 查看当前状态。第一列内容提示同导入回执，空文件与全空表无提示。
  - 解析成功后沿用旧 IR 换代、重抽、图谱发布和发现重算。旧提及退役后保留历史，核验原代次、块和原文的定位失效时显示已被替代或不可用，不把旧引用接到新块。尚未完成重抽时显示派生等待状态。
  - 人工确认与驳回作用于实体决定。相同实体身份有新代的有效支持时沿用原决定，不用因换块重新确认。旧提及失去支持后退役，即使它此前支持过已确认实体。若新读法产生不同实体身份，用户须重新确认或驳回，新提及不接收旧定位。发现失去证据时退役，确认、误报等决定保留在历史里。重算仍命中同一发现 ID 时按原有处置和新增证据规则刷新，新的发现 ID 由用户重新处置。
  - 显式选择的入队或冲突审计记录固定取值、已登记与冲突计数，不记文件名、路径或内容。
- **上面有人工处理过的实体的重新解析（EXT-010、NTE-003）**。人工登记冻结的是当时那一代的证据，资料换了代次，靠它活着的登记就失去证据。所有会给已有资料排新一代的入口都过同一道关口，判断与排队在同一个写事务里：
  - 没有这类实体的资料照做，行为不变。两路合在一起算，缺一路都会漏：决定写到这份资料的（别名的出处、选定的候选在这里，人不在这里也算）；做过决定的人在这份资料上有证据的。登记、合并（每一方）、拆分（搬走的与留下的）、不得合并（两边）、确认、驳回、加减别名、选定候选都是决定，不论类型，也不判断谁的决定会自己回来。登记自己已经失效、只靠别的证据还在的也算。名单、排着时的拒绝、回执用同一处取数。
  - 只算现在还管用的：清掉的选择、被后来的盖掉的、别名或提及已经不在的、改读法之前选的都不列。
  - 选定过候选、但那处文字没有对应实体的，列在 `items[].selections`：提及编号、所在资料与原文（`x-untrusted`）。
  - 分两段显示，只管显示，不影响列不列：带 `returns` 的多半不受影响，文本与桌面只给个数、能展开看：编号按值固定（IP、手机号、写明主机的账号等）、又只是确认或驳回过的会自动接上；做过决定、但看不出还有哪样管用的也归这里。其余的一个个列。
  - 停用规则、撤词条以后暂时没显示、内容还在现行一代上的也算，带 `dormant`：恢复以后重抽本来能连同决定找回，重新解析以后就不能了。
  - 规矩：凡在要重做的资料上有证据的，都列为 `possible`，不判断别处的证据靠不靠得住；做完按实际写谁没了、谁还在。`retired`、`partial` 只在做完的回执里有。
  - 确认之后、做完之前，不许有名单以外的人牵到这份资料上：`entity create`、`entity merge`（任一方在它上面有证据）、`entity split`（拆开以后有一方只剩它）、在它上面 `select-mention`，`alias-add`、`alias-remove` 取自它的别名，以及对名单上没有、在它上面有证据的实体做其余的决定，都以 `CONFLICT` 拒绝，写明等哪一份、先做哪一步。只看这次牵到的资料，别的资料排着不拦。`doc delete`、`note delete` 要注销的资料如果是某个人工处理过的实体除此以外仅剩的支撑，确认内容里点名（编号与名称，至多 20 个），确认戳也绑定这份名单；带 `--yes` 的直接做，结果的 `stranded` 与 `stranded_omitted` 写明是哪几个。
  - `doc reparse` 没有确认时整条不做，以 `USAGE`（退出码 2）结束，信封带 `data.registered_loss.held`：`reason`（`registered_entities`；补做识别而没有可用的模型时是 `ocr_unavailable`）、`documents`、`entities`、`items`（每份资料的编号、名称、会受影响的实体与只做这一份的代号 `confirmation`）与整张名单的代号 `confirmation`。实体的 `impact` 都是 `possible`；`returns` 的排在最后，其余里别处没有证据的排在前面；`needs_model` 为真表示要等模型重跑完才认得出来；`needs_ocr` 为真表示这处字是文字识别读出来的，而识别现在关着或没有模型。确认带名单上那一份的代号（`--registered-confirmation`），不想先看名单的脚本用 `--invalidate-registered`；交互终端里先列名单再问，输入 `yes` 才做。`--list-registered` 只列名单，什么都不做；资料不能指定读法、正在解析时与真做一样被拒。数据里至多 500 份、每份 2000 个，超过的给个数；文本每样写前 50 个，并给出看全部的命令。
  - `parse run --ocr-pending`、`parse run --retry-failed`、`pipeline retry --segment parse`，以及 `parse run` 开始前对“不支持”的自动重排（旧一代还在用时重排会换掉它），照做没有影响的，其余留下，以 `PARTIAL`（退出码 10）结束，不计入失败。`--resume-held` 不再问：暂缓的任务排上时已经过了关口，暂缓期间也算等着换掉，登记与拆分照样受限。补做识别时整批照做要同时带 `--invalidate-registered` 与 `--registered-confirmation <代号>`；只带前者仍旧留下并列出名单。逐份照做用 `doc reparse <文档> --registered-confirmation <那一份的代号>`。整张名单的代号只管等着补做识别的那几份，混有重试失败的或自动重排的时，`confirmation_documents` 写明管几份，其余的逐份确认。没有可用的识别模型时，补做也认不出字：受影响的资料留下，不给代号，带了确认也不做，写明先装好模型。
  - 改读法（D201）同样要重新解析，走同一道关口。`doc reparse --read-as table` 与 `--read-as auto` 没有确认时选择也不记下，名单的 `items[].read_as` 写明要改成的读法，确认时照样带上。`import --read-as` 与 MCP 上传只留下有这类实体的资料：不记选择、不排新一代，其余照做，不拖住别的；`cli.import-report` 的 `registered_loss.held` 列出名单，以 `PARTIAL`（退出码 10）结束，不计入失败条目；只要还有一份没改读法就是 10，哪怕处理完以后名单里已经没有人。`read_as.registered_entities` 是留下的份数，逐条的 `outcome` 与 `reason` 是 `registered_entities`，带确认用的 `doc reparse … --read-as …` 命令；`batch show` 一直能看到，改过之后自己消失。`import` 不接受确认参数，逐份确认；多于一份时名单不带代号。
  - 会失效的登记与图谱放不下（`over_limit`、`unpublished`）是两件事，同时有时各写各的。
  - 名单代号随名单上的人、他们在这几份资料上的证据归属、要改成的读法与识别能不能用变化：按一种读法看过的名单，不能拿去确认另一种；确认之后、执行之前名单变了，代号对不上，不做并重新列出。确认只放行名单上的资料。拒绝决定时的建议代号是 `entity.document_unsettled`，`needs` 写明要人做哪一步：`password`、`resume`、`retry_extract`、`reextract`、`incomplete`，推进流水线就行的没有。
  - 留着没补做的一直看得见：`pipeline status` 的解析段报 `registered_entities`；识别关着或没有模型时没有要确认的，报 `registered_ocr_disabled`、`registered_ocr_unavailable`。`doc list` 的条目带 `reparse_waiting`（受影响的实体数）。两者现算，不存标记。
  - 处理完成后，`registered_loss` 的 `total`、`entities` 写明这次失效或少了证据的实体，每处登记的 `next` 写明怎么接回：`reextract`（重抽就能连同以前的决定找回）、`register`（带 `mention_id`；`moved` 为真表示换了编号，按同样的文字找到了现在的那一处）、`find`（对不上，到提及清单里找）、`unrecognized`（资料没重新解析、只是现在认不出那一处；恢复规则、词典或模型再重抽，原来的登记连同决定自己回来）、`enable_ocr`（先打开识别并补做）、`automatic`、`source_removed`。人还在、做过的决定没了的，`lost` 写明是哪几样：`state`（确认或驳回）、`merge`、`alias_added`、`alias_removed`（撤掉的又出现）、`selection`。没有对应实体的候选选择不管用了，列在 `registered_loss.selections`。只写这一次处理少了的：什么都没少时整段省略，没有重新解析、但重抽让登记真少了的报一次；同一个人在几份资料上同时少了，每一份都写在 `documents` 里；图谱还没跟上新的一代时先不说，换过去那一次说，之后不再说。证据所在的资料换了一代、登记和决定一样没少的，个数在 `kept`，文本写“名单上的 N 个都还在”。`partial` 的登记之后再用 `entity merge` 并回还在的实体。`extract run`、`pipeline run`、`import`、`note add`、`password add` 的回执同样带它；这几条除 `import --read-as` 外不要求确认。`registered_loss.project` 是所在项目，给出的命令都带 `--project`。
  - 已知限制：加密资料重新解析时在等口令，口令又永远找不回来的，旧结果照常可用，但上面不能再登记、合并、拆分或第一次确认，只能填对口令或注销这份资料。用 `llm column-revoke` 撤过的列不在名单里，也不提示：重新解析后模型重新分析表头，可能又认出来，要再撤一次。选定过候选、撤掉过别名的一处，重新解析过一次以后（读法不变，决定还管用）又因为停用规则、撤词条暂时没显示的，这时再重新解析不在名单里：恢复规则后照样管用，中间改了读法就不管用了，而事前没有提。
  - 例外：修改随手记（`note edit`）不走这道关口，也不写进 `registered_loss`。改了正文就是新的一份内容，旧版本上人工处理过的实体随旧版本失效；同一步里他还有别的损失时，两样会一起写，来源写成已移除；要保留的，改完在新版本上重新登记。名称是资料内容（`x-untrusted`），不进错误文字与日志；MCP 只得到编号与个数，不给候选那处的原文，也不给名单代号。
- **带数据的失败**：`parse run` / `doc reparse` 在沙箱不可用（或中途停止）时以 `SANDBOX_UNAVAILABLE`（退出码 7）结束、遇到消费运行互斥或资料已有解析任务被认领时以 `CONFLICT`（4）结束，**信封仍是 `ok = false` 而 `data` 是完整的 `cli.parse-run`**（`parse_unavailable` / `conflict` 为真，`taken` 等计数为 0），与 `import` 的 `PARTIAL` 同一形态（第 2 节）；文本输出：stderr 是错误说明与下一步建议（`doctor` 或 `parse status`），stdout 是结果数据的摘要，写“解析没有开始：…”并说明任务留在队列里（沙箱拒绝且原因是产品位置在挡不住的卷上时列出位置名），不写“解析完成”。其余错误按第 3 节与第 12.6 节。
- **进度**：通用进度事件（阶段 `Parsing { total, remaining_secs }`，已处理数与**已知总数**——开始时是队列里的任务数，运行期间新入队的子文件累计上去、只增不减——以及按本机速度估算的剩余时间），不含名称与路径；文本输出是“正在解析：已处理 A / 已知 B 个文档，预计还要 T”（估不出剩余时间时不给）。CLI 把 `parse run`、`doc reparse` 与 `note add`（提交之后接着解析）都当长操作：stderr 是终端且没有 `--quiet` 时刷单行进度，第一个事件到来时提示一次“解析已开始。可以随时中断（Ctrl-C）：已完成的解析结果保留，其余任务留在队列里，之后导入、随手记或运行 parse run 时接着解析”（`import` 的开始提示仍是导入的那一句）；`--quiet` 不过滤引擎的一次性提示队列（第 5.4、14.6 节的解析提示照常写 stderr）。
- **审计**：每次消费运行（含 `import` / `note add` 之后的自动消费）记 `parse` 长操作的 begin 与 done（或 failure）两条事件（`op_id`、`trigger`、计数与枚举，不含资料内容，log-events.md 第 3 节、sandbox.md 第 14.5 节）；消费运行之前的重新入队各记一条单事务的 `parse` 事件（`detail = {requeued}`），`doc reparse` 修改读法并复用原队列任务时仍记单事务的 `parse` 事件。资料任务已认领造成的拒绝记一条 `failure`（`error_class = op_conflict`）。`parse clear-cache` 记一条单事务的 `ocr_cache_clear`（`detail = {removed}`）。`parse status` 只读。没有写命令跳过审计的路径（LOG-003）。

**本版读法更新。** `clairmap doc reparse-changed` 列出有新版读法的资料、原因、是否涉及人工决定。旧结果能确认仍整份按文字读的 Markdown 或随手记不在名单内。判不准时保留候选。按资料编号排列，`--limit` 缺省 50、上限 1000。有下一页时用返回的 `next_cursor` 作为 `--after`，即使这一份做完了也能从它之后接着翻。一份一份运行 `clairmap doc reparse <资料编号>`。涉及人工决定时沿用单份确认。做一份，就照提示补登一份，再做下一份。流水线额外查询读法份数失败时，`reparse_changed.unavailable` 为真，省略份数，失效回执和其他结果照常返回。

`pipeline status` 和 `pipeline run` 可返回 `reparse_changed` 摘要。检查期间 `checking` 为真，省略 `counts`，可用 `list_command` 获取准数。读法号独立于块 ID。升级提示说明怎样从升级前的备份退回。

等待口令期间，重抽使用最后读成功的结果。旧项目曾抽过等口令的半份时，`reextract.parse_generation_changed` 标出其中需要重抽的份数，运行 `extract run --stale` 后会重新发布抽取、图谱和风险结果。

### 12.8 口令本命令（PRS-007、SEC-012、LOG-004、LLM-001，ADR-0036 D63 第 4 点、D68 第 1 点）

每个项目有一本口令本（加密的项目库里的 `prs_password` 表，本机类 L：不同步、不随项目导出；storage.md 第 6.3.5 节），至多 32 条；加密的压缩包、KeePass 库等文件的任务带着它们当候选口令去试（sandbox.md 第 8.5 节）。实现在 `crates/clairmap-core/src/commands/password.rs` 与 `modules/parse/passwords.rs`；输出类型的字段级定义以 `schemas/cli.password-*` 为准。三条都不进简要帮助（D68 第 1 点），只在完整帮助里。

- **`password add [--stdin]`**：往口令本里加一条候选口令。**没有接收口令的参数**（红线 8、LLM-001）：不加 `--stdin` 时在交互终端里无回显读入一行（平台层 `clairmap_platform::terminal::read_secret_line`），`--stdin` 从标准输入读一行（去掉行尾的换行与回车，其余空白保留）；标准输入不是终端而没有加 `--stdin`、读到空行、超过 256 字节（UTF-8）都以 `USAGE` 失败，错误信息不含口令。口令本里已有同一个口令时不重复存、不重新入队（`added = false`），只把它当作刚用过、列表里排到最前。成功后核心把本项目 `blocked` 的任务里最新一代仍是 `blocked` 的文档各以代次加一重新入队并**接着消费**（触发方式 `password`；重新入队自己记一条 `parse` 事件）。输出 `cli.password-add-result`：`index`（这条口令在 `password list` 里的序号）、`added`、`requeued`（重新入队的任务数）、可选的 `parse`（接着消费的结果，同第 12.7 节；`added` 为 `false`、没有要重新入队的任务、队列里没有任务可消费或解析因其他错误没有完成时没有）。审计 `password_add`，细节只有序号与个数。口令本满（32 条）以 `CONFLICT` 失败并说明先删几条。
- **口令怎样从非终端的适配层交给核心（ADR-0043 D136）**：命令定义里 `password add` 带 `password_input` 标记（`CommandSpec::password_input`），适配层据此先用自己的安全输入读口令，不按命令名特判。CLI 照旧用终端或 `--stdin` 读到后经 `Engine::with_password_input` 交给引擎；界面长期持有一个引擎，用 `Engine::run_command_with_password(命令, 参数, 口令)`：口令不进参数 JSON，只接受标了 `password_input` 的命令（其余以 `USAGE` 拒绝、不执行），命令结束后（无论成败）没有用上的口令立即清零丢弃；同一个引擎上的这类调用彼此串行。界面的安全输入框不回显、不进前端的持久状态、提交后清空。
- **`password list [--mask | --reveal]`**：`cli.password-list`：`entries`（`index`、`id`（条目 ID，UUIDv7）、`value`、`added_at`、可选的 `last_success_at`、`success_count`）、`masked`（遮挡模式是否生效）、`capacity`（32）。顺序：最近一次成功的时间从新到旧，没用过的按加入时间从新到旧、排在用过之后。遮挡模式（`display.mask_secrets`，SEC-012）下每条的 `value` 都是固定的遮挡串 `******`，长度不随口令变。文本和 JSON 默认不遮挡口令（显示模式，红线 1 的显示约定）；项目层或临时 `--mask` 只能收紧。普通读不新增审计；与 `--mask` 互斥的 `--reveal` 只对本次解遮，不改配置。归档项目也可披露；项目链的 `reveal` 提交成功才返回结果，原本不遮挡或口令本为空时仍记 `items=0`。
- **`password remove <序号|条目 ID>` 或 `password remove --all`**：`target` 与 `--all` 必须恰好给一个（都没给或都给是 `USAGE`）。`target` 是 `password list` 当前的序号（从 1 起的十进制数）或条目 ID（完整 ID 或至少 8 个字符的前缀；含糊时 `CONFLICT` 并列出候选）；列表顺序会随成功记录变化，脚本里用 ID 更稳。输出 `cli.password-remove-result`（`removed`：删掉的条数）。审计 `password_remove`，细节只有序号与个数。
- **口令不出库**：口令只存在加密的项目库里，只经 `task` 控制帧在内存里交给 worker（序列化后的缓冲写完即清零）；不进日志、错误信息、审计细节、尝试记录、提示与临时文件（红线 1、LOG-004）；携带口令的输出类型不实现 `Debug`。哪个文件用了哪个口令不记录，成功只累计到口令自己（`success_count` 与 `last_success_at`）。wxapkg 的 AppID 候选不是口令本里的条目，不计成功。
- **错误**：项目不存在 `NOT_FOUND`；归档项目 `DENIED`；写命令遇到库忙 `BUSY`（可稍后重试，第 12.6 节）；其余同第 3 节。接着的消费被沙箱拒绝或遇到冲突时与 `import` 相同：只提示、原命令照常成功（`parse` 里 `parse_unavailable` / `conflict` 为真）。

### 12.9 语义分析命令（LLM-001–LLM-006、LLM-008–LLM-010、NTE-004，ADR-0041、ADR-0042）

规范见 llm.md。命令名至多两段，所以附录 A 草案里的 `llm config add` 写作 `llm config-add`，其余同理。输出类型都在 `clairmap-contracts/src/llm_cmd.rs`（`cli.llm-*`）。

- **`llm config-add <名称> --protocol openai|anthropic --base-url <URL> --model <模型> [--kind local|self-hosted|online] [--api-key-stdin | --api-key-env <变量名>] [--tier 2B] [--default] [--replace]`**：加入一套配置（全局库，本机、跨项目）。**没有接收 API Key 的参数**（红线 8、LLM-001）：`--api-key-stdin` 从标准输入读一行，`--api-key-env` 读该环境变量；两个都给是 `USAGE`。不加 `--kind` 时按 Base URL 现在解析到的地址推断（llm.md 第 2 节），解析到公网地址或解析不了时 `USAGE` 并提示用 `--kind` 声明；声明 `local` 却解析到非回环地址也是 `USAGE`。同名配置已存在时 `CONFLICT`，`--replace` 覆盖（不给 Key 就沿用原来的）。本机第一套配置自动成为缺省。`--tier` 接受 `2B` 这样的能力档与资源级，也兼容整数；可成对给 `--relation-precision-main` 与 `--relation-precision-holdout`（整数基点），记录本配置的关系准入结论。不连接服务。输出 `cli.llm-config-add-result`：配置（没有 Key，只有 `has_api_key`）与提醒（`warnings`：`public_address`、`plain_http_public`、`online_gated`）。
  - GUI 按 D136 从口令通道提交 Key（第 12.8 节）。调用 `run_command_with_password`，规范名为 `llm.config-add`，参数 JSON 里用 `api_key_stdin: true` 声明这次提供 Key，值单独放在 `password` 中。核心从一次性输入取值并加密写入全局库。GUI 不填 `api_key_env`。
- **`llm config-list`**、**`llm config-show <名称>`**（另有现在解析到的地址类别与提醒）、**`llm config-default <名称>`**、**`llm config-remove <名称> [--yes]`**：找不到 `NOT_FOUND`，配置名不分大小写。删除走第 4 节的破坏性确认。核心说明配置名称、加密保存的 Key 是否一同删除及操作不可恢复，确认参数固定到当时的配置 ID。出现同名替换须重新确认。
- **`llm test [名称] [--tier 2B] [--quick]`**：对一套配置（缺省是缺省配置）跑探针（llm.md 第 5 节），只发内置的虚构文本，所以在线服务也可以测；写回结构化方式、关思考参数、速度、上下文、并发和前缀缓存，以及探针建议的档位（`--tier` 给了用手动档位，`--quick` 只做连通、结构化与速度，不自动改档位）。连不上或服务出错时 `CHECK_FAILED`（提示确认服务已启动后再 `llm test --quick`）；每次调用都记 `llm_call`（全局链）。连接与结构化校验通过后，可成对提供主集、留出集关系精确率（`--relation-precision-main`、`--relation-precision-holdout`，整数基点），写入原配置，不替换 Key。输出 `cli.llm-test-report`：各探针的通过与数值、建议与写回的档位、提醒。
  - 核心在每项探针开始前和完成后经 `Engine::with_progress` 发 `ProgressPhase::Analyzing { total, remaining_secs: 0 }`。`completed` 是已完成的探针数（含完成但未通过的项），`files_seen` 同 `total`，`batch_id` 为空，`bytes_done`、`stalled` 为 0。GUI 用调用的 token 区分 `llm test` 和语义分析队列，在测试的 `analyzing` 事件里按探针解读这些计数。全测顺序是 `connect`、`structured`、`accuracy`、`context`、`speed`，快测是 `connect`、`structured`、`speed`。结构化校验未通过时省略准确率与上下文，`structured` 完成事件起总数为 3。连通失败只完成 `connect`。探针开始时计数保持原值，完成时加一。
  - 适配层用 `Engine::with_interrupt` 提供中断标志，CLI 的 Ctrl-C 走这条路径。核心在探针及其请求之间、等待重试时和写回前检查中断，网络读取也使用同一个标志。中断时 `interrupted: true`，`probes` 只列已完成项，`config` 是测试开始时的配置，`applied_tier` 省略。档位、速度和其他测试结果都不写回，全局审计记 `interrupted`（log-events.md 第 3 节）。CLI 的退出码见第 3 节。
- **`llm hw`**：只读。`cli.llm-hardware`：核数、内存、GPU 与显存（含统一内存）、指令集与各档的建议（模型规模、量化、说明）。不装、不下载、不跑引擎。
- **`llm run [--document <文档> | --notes | --all] [--task classify|header_map|note_extract|block_extract|hit_judge] [--config <名称>] [--priority low|normal|high] [--budget 8h] [--enqueue-only] [--note-max-chars N]`**：按文档与任务入队，接着消费本项目的队列（`--enqueue-only` 只入队）。三种选择恰好给一个（`USAGE`）；`--budget` 仅随 `--all` 同步消费，单位 `s`、`m` 或 `h`，未启动的任务留待下次，报告 `budget_exhausted`。`--relation-eval`（关系）和 `--compact-eval`（短键）仅随指定配置、指定文档、单一抽取任务使用，不修改配置，其候选不进入普通候选读取；`--notes` 选不超过 `--note-max-chars`（缺省 2000）字符的笔记。路由不到的逐项跳过并说明原因（`skipped`：`no_config`、`needs_tier`（附需要的档位）、`gate`、`queued`、`not_parsed`、`not_applicable` 等），**一套配置都没有时入队 0 个、以成功结束**（0 档）。已有别的进程在消费本项目的队列时只入队、`busy` 为真。输出 `cli.llm-run-report`：入队数、跳过、每个处理完的任务的结果（状态、块数、调用数、候选的通过与拒绝数、与上次的比对）、是否暂停、剩余任务数与预计耗时。进度事件的阶段是 `Analyzing`（第 5 节，ADR-0041 D111）。归档项目 `DENIED`。 回执单列命中判断的拿不准数，失败任务显示“本轮未发布”。通过、拒绝、拿不准三个数与 `candidates` 只算已经生效的，整份没生效时是 0 和空。有没答好的块时，任务视图带可选的 `gaps`：`answered`、`unanswered`、`unasked`（中途停下没问到的）、按原因分的 `reasons`、命中判断的 `judged` 与 `unjudged`（处数）、`tries`（答得不合规的已试过几轮）、`exhausted`（没判成的都是答得不合规、且都已试过至少两轮，现有模型再跑多半还是这样）和 `message`（各入口显示同一句）。命中判断只判好一部分时状态是 `partial`，判好的已生效，再跑只问没判成的。模型服务用不了时提前停下，报告带可选的 `stopped`（`reason`、停下时正在做的 `task` 与 `document_id`、`message`），没做的任务留在队列里，用 `llm queue-resume` 接着跑；暂停回执保留已做块数。命中判断的通过数是判为真的条数，拒绝数是疑似误报的条数，其他任务的通过数是通过落地核对的候选数。块抽取与表头映射遇到超过 20000 个解析块的资料：没有适用内容的仍以 `not_applicable` 跳过，附 `llm.block_limit`，其余不调模型，任务记 `failed`、错误类别 `document_block_limit`，同一份解析结果已因此失败过的不再入队，同样以 `not_applicable` 和 `llm.block_limit` 跳过。
- **`llm queue [--all]`**、**`llm queue-pause`**、**`llm queue-resume`**（恢复并接着消费）、**`llm queue-cancel <任务ID> | --all`**：队列的查看与控制，`cli.llm-queue-report`。缺省只列未结束的任务，`--all` 另列已结束的（`done`、`partial`、`failed`、`cancelled`，按入队时间从新到旧，至多 50 项）。暂停在块与块之间生效，取消在调用中途也生效。每次变更记 `llm_queue_change`（项目链）。 未完成的任务恢复时从第 0 块重做，估时与预算准入按整项任务计算。
- **`llm candidates <文档>`**：只读。`cli.llm-candidate-list`：一个文档在各任务最近一个完成的任务里的候选，含被落地校验拒绝的（`state = rejected` 与 `reason`）；候选有种类、类型、值、块 ID 与偏移、依据句、关系的两端、配置名、模型与模板版本。生产实体任务完整完成时，通过落地校验的软实体另发布为 `clairmap.llm@1` 提及（ADR-0042 D116）；关系、评测与失败结果不发布。
- **`llm column-revoke <文档> <表头块ID>`**：撤销指定列的模型提及（ID 见 `llm candidates`）；同列规则提及恢复基础置信度但不退役，返回模型提及退役数 `retired`；记项目审计。
- **`llm template-preview <文档> <列候选 ID>`**：只读预览项目模板范围，供 CLI 与桌面在保存前查看。输出 `cli.llm-template-preview-result`，含默认拟保存的列数 `columns`、默认拟保存的 `included_columns` 和默认去掉的 `removed_columns`，尚未计入用户加回的列。每列给从 1 起算的列号 `column` 与类型 `label`。预览同时返回 `if_columns`，供保存时核对范围。
- **`llm template-save <文档> <列候选 ID> [--keep-column <列号>]… [--drop-column <列号>]…`**：从当前表的真实表头调用选取通过复验的映射，默认去掉当前仍已撤销的列。可重复用 `--keep-column` 加回默认去掉的列，用 `--drop-column` 手动排除通过复验的列。两者分别对应 `keep_column` 与 `drop_column` 的列号字符串数组，同一列不得同时指定。桌面可逐列勾选或取消勾选，并随勾选提交预览返回的 `if_columns`。零列选择报 `USAGE`。保存须在 CLI 或桌面由本人确认，确认文字列出最终保存、去掉和加回的列。核心在确认和写入时复核范围，变化报 `CONFLICT`，须重新核对选择。输出 `cli.llm-template-save-result`，含 `columns`、`changed`、`removed_columns` 和 `restored_columns`，手动排除原本会保存的列在回执中标 `user_excluded: true`。审计的列清单只记 `列号:类型`。MCP 不发布这两个模板工具。
- **`llm dictionary-list`**：查看项目模型词条是否启用，以及“来源资料已注销”或“来源未知”等原因，支持文本和 `--json`。归档项目只读打开，尚未升级到 `ext@3` 的启用词条显示“来源未知”。已升级项目中有仍生效的来源未知旧词条时，`unknown_sources` 给出条数 `count`、说明 `message` 和撤销办法 `fix`，与 `doctor`、桌面词表提示和注销回执用语一致。计数为零时省略。
- **`llm dictionary-revoke`、`llm dictionary-resume`**：整层撤销或恢复自动收集项目模型词表，均记 `rule_change`；恢复不复活旧词条。撤销加 `--unknown-only` 时只清除来源未知的旧词条登记，有明确在用来源的词条继续生效，词表收集设置照旧。CLI、MCP 和桌面共用参数，确认框分别列出预计清除的登记数与停用的旧词条数，说明其中可能有仍在用的词，可按下文单独重跑收词任务。恢复收集无法找回已清除的旧登记。交互确认会附带不含原文的 `if_plan`，写事务里出现确认范围之外的停用对象时要求重新确认。回执用 `discarded_unknown` 和 `stopped_unknown` 分别写实际条数，审计也只记计数。撤销按第 4 节确认，非交互 CLI 要带 `--yes`，GUI 经 Rust 确认并使用固定的项目 ID。可重抽过期资料以退役旧词表命中。取消模型队列任务后可重新入队，撤销列后可重新分析，所以这两条直接执行。
- **`llm dictionary-undo-upgrade`**。撤回项目升级的自动停用，恢复后的词条登记为来源未知。只恢复升级留下原样墓碑的词条，按剩余容量添加。需要按第 4 节确认。确认显示“预计最多恢复 N 条”，交互时用 `if_plan` 固定所选范围。执行前若别处改动词条，剩余对象可以减少至零。对象有新增或换位时须重新确认。回执和 `rule_change` 审计的 `restored` 记录实际恢复数。
- **重新收词**。进入原资料所属项目。表头用 `llm run --document <资料> --task header_map`，正文文件用 `llm run --document <资料> --task block_extract`，随手记用 `llm run --document <资料> --task note_extract`。资料、模型和模板都没变时，不指定任务会以 `already_done` 跳过。重跑时取消时间预算。桌面在资料检视器的“语义分析”里，把“任务”设为“表头映射”或“块抽取”，再点“语义分析”。随手记的“笔记抽取”需用命令行。CLI、自检、桌面和 MCP 工具说明使用同一份提示。
- **不出现在输出里的**：API Key、请求体、响应体；错误说明只有类别与状态码（llm.md 第 4 节）。提示词与模型输出只存在加密的项目库里（`llm_call`）。

### 12.10 原文定位与双向跳转（PRV-003，ADR-0048 D161）

第 12.10 节的原文定位与第 12.11 节的 `note history/show` 已登记。第 12.11 节其余命令及第 12.12 节相应写入规则仍为设计，未开放。新增命令的参数契约按 `cli.<组>-<动作>-params` 命名，由核心注册表同时驱动 CLI 与适配层。新入口按 D156 给原值，不提供 `--mask` / `--reveal`；旧命令维持现有行为。资料字符串用 `x-untrusted`，CLI 安全转义，GUI 用 SafeText。

| 命令 | 副作用 | 位置参数与选项 | 输出类型 | 审计动作 |
|---|---|---|---|---|
| `doc locate <文档>` | 只读 | `--project`；其一：`--mention <ID>`；或 `--generation <代次> --block <ID> [--field <字段> --start <字节> --end <字节>]`；或 `--provenance <ID> --field <字段> [--start … --end …]`；或 `--note <ID> --version <ID> [--start … --end …]`；`--expect-epoch`、按变体配对的 `--expect-mention-hlc` / `--expect-mention-by` 或 `--expect-provenance-hlc` / `--expect-provenance-by`；`--limit`、`--cursor` | `cli.doc-locate` | —（可信本机；未来 MCP 记 `mcp_call`） |

```text
clairmap doc locate doc_0123456789abcdef0123456789abcdef --mention men_0123456789abcdef0123456789abcdef
clairmap doc locate doc_0123456789abcdef0123456789abcdef --generation 2 --block blk_0123456789abcdef0123456789abcdef --field text --start 5 --end 17
```

- 位置参数 `document` 用文档 ID/前缀，其余 ID 必为完整 ID。`generation/start/end/limit` 是整数，成对的字节区间必须非空、左闭右开且在原字段字符边界；有区间的块定位要给字段。不会执行链接或打开外部程序；无任意文件路径、文本重搜参数。完整 9b 证据/10a 命中应使用其锚点复核，不把 `--mention` 查询当前提及当作验证旧链接。全部选择器可附 `--expect-epoch <戳>`；`--mention` 可附成对 `--expect-mention-hlc <wall_ms:counter>` / `--expect-mention-by <客户端 ID>`，`--provenance` 可附成对 `--expect-provenance-hlc <wall_ms:counter>` / `--expect-provenance-by <客户端 ID>`。只有配齐对应戳，才能验证缓存中的旧链接（规则见 D161）；不带戳时仅代表查询本次快照。戳/版本不一致且资料仍有权可读时给 `superseded`，不从当前位置补窗。
- `cli.doc-locate`：`state=exact|superseded|unavailable`、`location`（`SourceLocation` 判别联合）、可用时的 `windows[]`（每条 `excerpt{text,start,end,cut_before,cut_after}` 与 `ranges[]`；子区间相对于各自原字段）、`mentions[]`（含受控来源与适用的包/规则 ID）、`entities[]`（规范 ID、状态）、适用时 `relations[]`、`projection`、`next_cursor`。已删资料不可查；旧代原字节不再保存时只有提示/安全标识，不借当前同字串补窗口。历史原文可验证但不能当活跃图支持。CLI 以可视边界标识命中，JSON 用精确范围；分页仍校验同一锚点与覆盖。已验证但单个区间大于窗口上限时返回有限的命中内预览、完整数字区间和 `range_truncated`，不截成假匹配。
- 原文定位使用两秒读取预算。规则提及在同一快照核对实际抽取指纹及全局、项目装配输入的修订，沿用写入时登记的指纹证明，兼容已有的图谱证明。证明缺失或输入已变时按待处理对待规则提及，已单独验证的原文字段仍可返回。
- 按块或区间反查提及时，先筛出主区间或附加区间与所选位置相交的提及，再核验证据并分页。扫完仍无已核实的提及时，已核验的原文窗口照常返回，不发空翻页游标。

### 12.11 笔记版本、资料删除与回收（NTE-003，ADR-0048 D162、D163）

本节命令限可信本机 CLI/GUI，不开放给 MCP、问答工具或远程入口。`doc gc` 当前只支持 `--dry-run`，从登记队列核查对象资格。物理回收及密文孤儿扫描待对象发布与读取接入跨进程门控。

| 命令 | 副作用 | 位置参数与选项 | 输出类型 | 审计动作 |
|---|---|---|---|---|
| `note edit <笔记>` | 写入 | `--project`、`--base-version <版本 ID>`、`--text <正文或 ->` 或 `--from-clipboard`、`--no-parse` | `cli.note-edit-result` | 项目链 `note_edit`（事实同事务），接续 `parse` 等各自记账 |
| `note history <笔记>` | 只读 | `--project`、`--limit`、`--cursor` | `cli.note-history` | — |
| `note show <笔记>` | 只读 | `--project`、`--version <版本 ID>`、`--offset`、`--limit` | `cli.note-version` | — |
| `note delete <笔记>` | 破坏性 | `--project`、`--yes`；确认固定完整 ID 与预期版本/计划（机器参数见下） | `cli.note-delete-result` | 项目链 `note_delete` |
| `doc delete <文档>` | 破坏性 | `--project`、`--yes`；确认固定完整 ID 与计划 | `cli.doc-delete-result` | 项目链 `document_delete` |
| `doc gc` | 写入（有界维护） | `--project`、`--dry-run`、`--limit <候选上限>` | `cli.doc-gc-result` | 项目链 `object_gc` begin/done 或失败 |

```text
clairmap note edit 01900000-0000-7000-8000-000000000001 --base-version 01900000-0000-7000-8000-000000000002 --text - < note.txt
clairmap note history 01900000-0000-7000-8000-000000000001
clairmap note show 01900000-0000-7000-8000-000000000001 --version 01900000-0000-7000-8000-000000000002
clairmap doc delete doc_0123456789abcdef0123456789abcdef
clairmap doc gc --dry-run --limit 100
```

- 笔记／版本接受完整 UUID。编辑按 `note add` 的 UTF-8、16 MiB 与输入失败规则；标准输入和剪贴板沿用 `note add` 的适配机制（无两项输入时的交互/用法规则见第 4 节）；GUI 不新增业务 Tauri 命令。必填 `base_version` 防覆盖他人的编辑；同正文返回 `unchanged=true`，不追加版本，仍审计此次写命令。沿用选定版本的有效资料来源，不用编辑正文覆盖来源。结果含 `note_id`、`previous_version_id`、`current_version_id`、当前 `document_id`、`content_sha256`、`unchanged`、有限处理状态；`--no-parse` 仅不自动消费，元数据及原笔记仍可索引。
- 历史按新到旧分页（50/1–200），给稳定笔记/版本/文档标识、SHA-256、创建 HLC、`current|superseded`，不跨项目；游标依笔记的版本/权限校验，过期从首页重来。`note show` 不指定版本时取当前；返回同一份版本元数据和原文窗口（UTF-8 字节偏移，缺省 4096 字节、最大 16384、返回下一字符边界，坏偏移 `USAGE`），不会把笔记换成另一个相同文档 ID 的笔记。旧版不自动再抽取/索引。`note history/show` 在归档库只读可用，不触发迁移或修复。
- 供后续问答复用的边界（RS4）：每次打开引用或复用上下文时，重新核对本次授权、资料可见性及 `SourceLocation` 的当下 epoch；出处、版本、解析代、提及载荷须分别核对相应权威事实。无权、墓碑、仅历史、旧 epoch 或旧支持不能从此前的引文缓存补回正文。`note show --version` 是面向本机用户的显式历史入口，其结果不是活证据，也不是自动续聊的上下文。不在本段新增问答表或接口。
- `doc delete` 删除这份内容资料的文件出处（含作为子件的所有活文件出处），并注销因此失去最后活来源的下级；其他独立来源及笔记引用保留。同一内容仍归活笔记或有版本保留引用时按引用实际可见性输出 `retained_for_note`，不把它称为全局擦除；只有笔记来源时用 `note delete`。删除笔记注销它的所有版本和笔记出处，不影响其他笔记及独立文件。确认文本列受影响的份数/笔记版本数、共享保留数及不可从产品恢复，删除笔记时另写明这一条的来源、时间（标明是本地时间；命令行的 `doc show` 与回执写 UTC 并标明）、第几版，以及另有几条正文相同的笔记不受影响；无 TTY 须 `--yes`，取消 `DENIED`；Rust GUI 弹确认并丢弃前端的 `yes`。确认后用核心冻结的完整 ID 与安全计划戳（共同契约的 `if_plan`，CLI 显式 `--yes` 无戳时冻结调用开始那份计划）；复核发现范围或版本变了返回 `CONFLICT`，不能悄悄扩大范围。结果含已验证目标 ID、墓碑/保留计数、回收待办，不含被删正文。原始外部文件不变；不承诺擦除加密备份、导出、问答或已另存的独立笔记。
- 模型词表（D200）：资料注销后撤下它所贡献的词条来源。最后一个来源撤下时词条停用，原文件重新交回后须重新做表头分析才能收词。确认与回执分别显示将停用和已停用的词条数，审计记条数。确认后停用集合可以因其它资料收词而缩小，新增将停用的词条须重新确认。其他资料上的已有命中按规则集变化标为待重抽，可用 `extract run --stale` 退役。升级时仅补登能从表头分析发布记录精确证明的来源。有活来源的继续生效，来源全部已注销的停用，来源未知的照旧生效。回执用 `model_dictionary_stopped` 与 `model_dictionary_unknown` 给出计数。仍有来源未知的词条时，`model_dictionary_notice` 带同一份计数说明及绑定所选项目 ID 的撤销命令。CLI 与桌面完成提示省略为零的词表计数。
- `doc gc --dry-run` 在同一快照复核已登记的待办和保留引用，输出 `scanned`、`reclaimable` 与 `more`，删除与释放字节计数为零。实现物理回收后，`doc gc` 只处理经复核已无保留引用的对象，以及无发布者的遗留密文孤儿/暂存；不选资料，不需要再确认，不开放给模型。需活项目，有界、可重跑。初值 `limit` 100、1–1000（总候选上限）；结果给 `op_id`、`scanned/removed/bytes_reclaimed/skipped_busy/failed`、`more`，遇物理删除失败而可安全继续时 `PARTIAL`。缺文件/遗留工作按恢复协议幂等处理，不因打开项目或执行读命令自动扫盘。
- 删除和有变更的笔记编辑在资料事务提交后推进图谱投影，即使跳过自动解析也处理旧证据的退役。图谱在独立的审计事务里发布。遇预算或发布失败时保留待办和已经提交的资料变更。

### 12.12 切片 10b 的错误码与审计

| 情形 | 错误码（退出码） |
|---|---|
| 非法参数组合、非法／超限选择器、坏时间/区间/游标、非法正文编码、非交互破坏操作缺 `--yes` | `USAGE`（2） |
| 在有权读、覆盖足以确定时确认对象/版本/出处/操作不存在或已删 | `NOT_FOUND`（3） |
| 歧义、并发编辑基线/确认范围变化、忙、游标过期、项目已有冲突操作、旧库须升级或单项超安全预算 | `CONFLICT`（4） |
| 无授权、归档资料写入、MCP 或模型请求跨项目、Rust/终端确认取消 | `DENIED`（5） |
| 认证、对象哈希、库/权威引用完整性失败 | `INTEGRITY`（6） |
| 审计可封口且全局覆盖不完整，或转移/回收只完成部分（含已复制但源未退出） | `PARTIAL`（10），带经过核验的结果和恢复指引 |
| 未能持久化审计或其它制约操作完成的 I/O/内部错误 | `INTERNAL`（1）或对应固定错误；不发未审计结果。转移已有持久步骤时不承诺回滚，恢复按记录核对 |

`note_edit` 用验证后笔记 ID 作目标，细节只含旧/新版本 ID、计数与 `unchanged`；删除只含目标 ID 与处置计数；`object_gc` 只计候选/删除/失败与字节，文件删前先记开始并持久登记。`document_move` 采用 D164 的全局和项目链协定；归档/授权拒绝用既有拒绝审计入口。事件、进度、错误不得出现查询词、属性值、原文、文件名、来源/URL、内容哈希、游标内容或密钥。各新写命令登记审计动作与 `sample`；不新增通用错误码。MCP M2 复用参数契约和查询函数，只在通过项目白名单与 `mcp_call` 后返回原值；问答只发现显式允许、限当前项目的只读工具，不凭静态 `Read` 自动放开全局分支或资料写命令。

## 13. 日志命令（LOG-007、LOG-002）

> 决策：ADR-0033 第 3 节（`log query`，D37）与第 4 节（检查点签名与 `log verify`，D38）。实现在 `crates/clairmap-core/src/commands/log.rs`，
> 检查点与校验的规则见 log-events.md 第 4.5–4.7 节。

### 13.1 命令

| 命令 | 副作用 | 作用域 | 输出类型 |
|---|---|---|---|
| `log query` | 只读 | 项目（`--project` 缺省为当前项目） | `cli.log-query-result` |
| `log verify` | 只读 | 全局（校验本机全部审计链） | `cli.log-verify-report` |

- 两者都需要全局状态（全新环境会自动初始化），都**不记审计事件**。
- 两者的缺省范围不同：`log query` 只查当前项目，`log verify` 校验全部链。帮助与输出里都写明了范围。
- 全局库与项目库一律**只读打开**：不迁移、不做启动恢复、不写任何事件，旧版留下的库照样能查。只有数据目录还没有全局库时，照常自动初始化一次。
- 枚举本机全部审计链的函数（`commands::log::local_chains`）两者共用：全局链在前，随后是状态为正常或已归档的项目，按项目 ID 排序；创建中与删除中的项目不在其列。

### 13.2 `log query`

```text
# 当前项目最近的 50 条
clairmap log query
# 全局链上的项目新建与配置变更
clairmap log query --global --action project_create --action config_change
# 过去 7 天全部链上被拒绝的操作
clairmap log query --all --outcome denied --since 7d
# 最早的在前，每页 100 条，看第二页
clairmap log query --oldest-first --limit 100 --offset 100
```

**范围**（三者互斥，同时给出两个以上是 `USAGE`）：

- 缺省或 `--project <项目>`：一个项目的链（PRJ-003 的“默认不跨项目读取”）。项目打不开时命令失败，不静默返回空。
- `--global`：全局链（初始化、项目增删、配置、密钥等全局事件）。
- `--all`：全局链加全部可读项目的链，显式选择才跨项目。打不开的链、计数或取页时读不了的链（数据页损坏、读时遇到忙）都列在结果的 `skipped` 里（作用域与原因类别），不让整个命令失败：取页时读失败的链移出归并、`total` 减去它的计数、其余的链从头重新归并，页里不混进它的事件；只剩一条可读的链时也一样。`skipped` 按作用域排序。

**筛选**（全部取“与”）：

- `--action <动作>`：可重复，取“或”，重复的只算一次。取值是审计动作名（log-events.md 第 3 节）。不认识的值是 `USAGE`，提示里列出全部动作（取自契约 `log.audit-event` 的 Schema，新增动作自动包括在内）。需求附录 A 草案里的 `--type` 改名为 `--action`。
- `--via <入口>`：契约 `Via` 的全部取值，含 `sync`、`api`。命令行的可选值与契约的枚举由一致性测试绑在一起（第 1 节），`--outcome` 同样。
- `--outcome success|failure|denied`。
- `--since <时间>`（含）、`--until <时间>`（不含）：区间是 `since ≤ time < until`。

**时间写法**（三种）：

- RFC 3339：`Z`（或 `z`）或数字时区偏移 `±HH:MM`，秒的小数部分可选（至多 9 位）。比毫秒更细的部分向上取整：事件时间是整毫秒，这样区间仍然精确。
- 日期 `YYYY-MM-DD`：当天 UTC 零点。
- 相对写法 `<n>d`、`<n>h`、`<n>m`：多久之前（天、小时、分钟，`n` 至多 9 位）。
- 内部统一成事件时间的存储形式（UTC、三位毫秒、`Z` 结尾）后按文本比较。早于 1970 年的按 1970 年处理。
- 写错是 `USAGE`，错误信息**不回显输入**，提示里给出三种写法。

**排序与分页**：

- 缺省最新的在前，`--oldest-first` 反过来。跨链时按（时间，作用域，序号）排序。
- `--limit` 缺省 50、上限 1000（0 或超过上限是 `USAGE`）；`--offset` 缺省 0。结果带 `total`（符合条件的总数，不受分页影响）。
- 筛选与分页下推到 SQL：一条链直接 `LIMIT … OFFSET …`，计数与本页在同一个快照里；跨链时每条链按需取页（键集分页，每次至多 500 行）再归并，不把整条链读进内存。排序走 `aud_event_time` 索引（索引条目按 `(time, rowid)` 排列，`seq` 就是 rowid），**没有新增迁移**。
- 跨链时每次计数与取页都临时只读打开那个项目库、读完就关（键集分页本来就支持跨快照续读），项目再多也只同时开着一个项目库：不会在 Unix 上耗尽文件描述符、把多出来的链误报成打不开。

**输出**（`cli.log-query-result`）：

- 范围（`project`、`global`、`all`）、项目 ID（范围为 `project` 时）、`total`、`offset`、`limit`、`oldest_first`、`events`、`skipped`。
- 每条事件：作用域、序号、时间、客户端 ID、项目 ID、入口、动作、结果、`target`、`detail`。
- **不给事件 ID 与哈希**（那是 `log verify` 的事）。`via`、`action`、`outcome` 是文本，较新的程序写入的新取值也能列出。
- 文本输出每条一行，还有下一页时提示 `--offset`；字符串一律经 `safe_display`。

### 13.3 `log verify`

```text
# 校验全部审计链（全局链与每个正常或已归档的项目）
clairmap log verify
# 以 JSON 输出各链的结论
clairmap log verify --json
```

- 没有范围选项：校验只读哈希与签名、只输出各链的结论，不读事件内容，所以不受“默认不跨项目”的限制；只校验当前项目的“通过”会误导人。
- 校验内容见 log-events.md 第 4.6 节：先重算整条哈希链，再逐个核对检查点的形状、覆盖范围、签名密钥（等于本机设备指纹）与签名（严格验证）。
- 一条一条打开、校验、关闭，同时只开着一个项目库。

**输出**（`cli.log-verify-report`）：

- `device_key_id`：本机设备签名公钥的完整指纹（64 个小写十六进制字符），检查点的 `key_id` 应当等于它。
- `chains`：每条链的作用域、结论（`intact`、`broken`、`unreadable`）、事件数、有效检查点数、最后一个检查点之后的事件数、第一处断点（序号与原因）或打不开的原因类别。
- `summary`：链数、完整、有断点、打不开，以及完整但还没有检查点的链数。

**结论与退出码**：

- 全部完整：成功（退出码 0）。还没有检查点的链不算失败，结果里注明。
- 任何一条链有断点或打不开：`INTEGRITY`（退出码 6），信封 `ok` 为 `false`，`data` 仍是完整结果（与 `doctor` 的 `CHECK_FAILED` 同一种做法）。

### 13.4 写命令收尾时的检查点

- 命令层（`commands::run`）对**每个非只读命令**执行完之后检查全局链：自上一个有效检查点以来满 1000 条事件就补一个检查点。
- 由命令定义里的副作用（`Effect`）驱动，不看命令名，其他命令以后加进来自动覆盖。
- 只用已经加载的运行时（`Engine::loaded_runtime`）：没有加载运行时的命令（诊断命令、不自动初始化的命令）不会因此初始化。
- 与补记延后导入的作用域（第 1 节、第 8.1 节）用同一个“非只读”判断、互不干扰：补记在命令执行之前、作用域之内，检查点在命令返回之后。`key import` 不加载运行时，执行之后同样不会因检查点而初始化。
- 项目链在可写的项目会话结束时检查（`ProjectSession` 的 `Drop`）；只读会话不写；会话在 panic 展开途中被释放时也不写（那时再开写事务可能等满 busy_timeout、再 panic 就成了 double panic），下一次正常结束的写命令补。
- 测试先在阈值很大时准备好状态、并断言每条链都有未被检查点覆盖的事件，再把阈值调到 1 执行全部只读命令：只读命令只要跑一次补检查点的钩子，计数就会变（这样才真的守着“只读命令不写”）。
- 写检查点失败不影响命令的结果，下一次写命令会再试。

### 13.5 错误码

| 情形 | 错误码 |
|---|---|
| `--project`、`--global`、`--all` 给了两个以上；`--action` 不是审计动作名；时间写法无法识别；`--limit` 为 0 或超过 1000 | `USAGE`（2） |
| `--project` 找不到项目 | `NOT_FOUND`（3） |
| `--project` 含糊 | `CONFLICT`（4） |
| 指定的项目链打不开：密钥文件缺失为 `NOT_FOUND`，库损坏或密钥不对为 `INTEGRITY`，被占用为 `CONFLICT` | 按原因 |
| `log verify` 发现断点或打不开的链（`data` 完整） | `INTEGRITY`（6） |

## 14. 规则、抽取与词典命令（EXT-001–EXT-005、EXT-011–EXT-013；ARC-007、LOG-004、SEC-012；ADR-0039 D93、D96、D97、D99）

实现在 `crates/clairmap-core/src/commands/{extract,mention,rule}.rs` 与 `modules/extract/`；规则的全文在 rule-pack.md，表在 storage.md 第 6.3.6 节，审计事件在 log-events.md 第 3 节。输出类型的字段级定义以 `schemas/cli.extract-*`、`cli.mention-*`、`cli.rule-*`、`cli.dict-*` 为准。全部命令都需要全局状态（全新环境上首次运行会自动初始化），都是项目作用域（`--project` 缺省为当前项目）；规则包、启停与导入的包存在全局库里，`--project` 只决定在哪个项目的上下文里执行。词典命令在 `crates/clairmap-core/src/commands/dict.rs`。带值的输出（提及的列表与详情、规则试跑的结果、规则的完整定义）不实现 `Debug`；错误信息只带规则 ID、提及 ID、计数与枚举，**不带规则包原文、样例文本、词条与匹配到的值**（LOG-004、SEC-006）。

### 14.1 命令

| 命令 | 副作用 | 位置参数与选项 | 输出类型 | 审计动作 |
|---|---|---|---|---|
| `extract run` | 写入 | `--all`、`--stale`、`--doc <文档>`、`--retry-failed`（至多给一个，都不给就是消费队列） | `cli.extract-run` | `extract`（长操作，begin、done 两条，写在项目链） |
| `extract status` | 只读 | `--outdated-judgements` | `cli.extract-status` | — |
| `mention list` | 缺省只读，`--reveal` 写审计 | `--doc <文档>`、`--entity-type <类型>`、`--rule <包/规则>`、`--flag example\|partial\|unbound`、`--include-retired`、`--limit`、`--cursor`、`--mask` 或 `--reveal` | `cli.mention-list` | 条件 `reveal` |
| `mention show <提及>` | 缺省只读，`--reveal` 写审计 | 位置 `id`（必填），`--mask` 或 `--reveal` | `cli.mention-show-output` | 条件 `reveal` |
| `rule list` | 只读 | `--pack <包 ID>`、`--rules` | `cli.rule-list` | — |
| `rule show <包或规则>` | 只读 | 位置 `target`（必填） | `cli.rule-show-output` | — |
| `rule test <包或规则>` | 缺省只读，`--reveal` 写审计 | 位置 `target`（必填）；`--text <文本>`、`--doc <文档>`（至多给一个）；`--mask` 或 `--reveal` | `cli.rule-test-output` | 条件 `reveal` |
| `rule check <文件>` | 只读 | 位置 `path`（必填） | `cli.rule-check` | — |
| `rule import <文件>` | 写入 | 位置 `path`（必填） | `cli.rule-import` | `rule_change`（单事务事件，写在全局链） |
| `rule enable <包或规则>`、`rule disable <包或规则>` | 写入 | 位置 `target`（必填） | `cli.rule-toggle` | `rule_change`（同上） |
| `dict list` | 只读 | — | `cli.dict-list` | — |
| `dict import <文件>` | 写入 | 位置 `path`（必填）、`--to-project` | `cli.dict-import` | `rule_change`（单事务事件：全局层写在全局链，项目层写在项目链） |
| `dict remove <词典 ID>` | 写入 | 位置 `id`（必填）、`--from-project` | `cli.dict-remove` | `rule_change`（同上） |

- 参数类型是 `cli.extract-run-params`、`cli.extract-status-params`、`cli.mention-list-params`、`cli.mention-show-params`、`cli.rule-list-params`、`cli.rule-show-params`、`cli.rule-test-params`、`cli.rule-check-params`、`cli.rule-import-params`、`cli.rule-toggle-params`。`--limit` 是整数选项，其余都是文本或开关。
- `<包或规则>` 写包 ID 或 `<包 ID>/<规则 ID>`；为空或含多个 `/` 是 `USAGE`。`<文档>` 的写法同 `doc show`（完整 ID，或含 `doc_` 至少 8 个字符的前缀）：`extract run --doc`、`mention list --doc` 与 `rule test --doc` 在这里把前缀解析成完整 ID，不存在 `NOT_FOUND`、含糊 `CONFLICT` 并列出候选。
- 参数类型另有 `cli.dict-list-params`、`cli.dict-import-params`、`cli.dict-remove-params`；`--to-project` / `--from-project` 是开关（`--project` 已是每个命令选项目的参数，没有 `--project` 开关的别名）。词典 ID 不能为空（`USAGE`）。
- 十四条命令由同一份定义驱动 CLI、MCP、GUI 与本地 API（ARC-007），注册表的一致性测试与“每个写命令都增加审计事件”的测试自动覆盖。`extract run` 与自动接续的那一段进 CLI 的长操作名单（进度提示）；这些命令都不进简要帮助。
- **自动接续**（D93 第 4 点）：`import`、`note add`、`parse run`、`doc reparse`、`password add` 在解析阶段成功结束之后接着消费本项目的抽取队列（不只本批的），结果里解析摘要 `parse` 的可选字段 `extract` 是同一份 `ExtractSummary`（`trigger` 是 `auto`）。队列里没有抽取任务时不登记长操作、不写审计、没有 `extract`（取得到沙箱环境时，排着的分类任务也算，跑一次就把它们消费或收掉；取不到时不算，任务留在队列）；`--no-parse` 跳过解析，也就没有抽取。M1 没有跳过抽取的开关（取舍 S7）。自动抽取没有开始或没有完成时**原命令照常成功**：库由更新的程序写入时 `extract` 带原因（`unavailable = meta_newer`）；已有存活的抽取运行、抽取线程异常结束、库读写错误时 `extract` 为空，只在 stderr 给一条提示（任务留在队列里，之后运行 `extract run`）。

### 14.2 `extract run`

```text
# 消费解析之后自动排下的抽取任务（通常在 import、parse run 之后已经自动跑过）
clairmap extract run
# 规则包、启停或词典变了之后：重抽取全部有当前解析结果的文档
clairmap extract run --all
# 只为按旧规则集抽取过的文档重抽取（extract status 的“按旧规则集抽取”、doctor 的 EXTRACT_STALE 指的就是它们）
clairmap extract run --stale
# 重试失败的抽取任务
clairmap extract run --retry-failed
```

- **范围**（四个选项互斥，给了两个以上是 `USAGE`）：都不给时只消费队列里已排着的抽取任务；`--doc <文档>` 为这一份文档排一个新代次（没有当前解析结果时不排）；`--all` 为全部有当前解析结果的文档排新代次；`--stale` 只为“上次抽取所用规则集指纹 ≠ 当前指纹”且仍有当前解析结果的文档排新代次；`--retry-failed` 先把 `failed` 的抽取任务改回 `queued`（尝试次数清零，代次不变）。排队发生在抽取长操作里（不像 `parse run --retry-failed` 那样另记一条重新入队的事件），每个写事务至多处理 1 万份文档。
- **执行**：抽取在核心进程里跑，不起 worker（规则匹配是纯函数库 `clairmap-rules`）；`extract.threads` 个匹配线程各按页读 IR（每页至多 1,000 块或 8 MiB 文本）并匹配，协调线程按文档批量提交（一个写事务至多 64 份文档或 5 万行）。每份文档提交前核对“读到的解析代次仍是当前代次”与“任务仍归本次运行”，变了就放弃结果（新一代的解析提交时已经排了新任务）。同一项目同一时间只有一个抽取长操作（可以与解析的长操作并行）。
- **失败与重试**：内部错误（读 IR 失败、写库失败、匹配线程里的引擎错误）按任务队列的规则重试一次，仍失败进 `failed`；超时（`extract.doc_timeout_secs`）整份不提交、记 `timeout`、不自动重试；候选数到了 `extract.max_mentions_per_doc` 的文档标截断、照常提交。一份坏文档只影响它自己（整批写不进去时逐份重试，坏的那份记 `failed`）。
- **输出**（`cli.extract-run`）：`op_id`、`trigger`（`manual` / `auto`）、`documents`（本次认领的文档数）、`done`、`failed`、`timeout`、`truncated`、`mentions_new` / `mentions_updated` / `mentions_retired`、`suppressed`（被降噪压掉的候选数）、可选的 `judgements_unjudged` 与 `judgements_unpublished`（只有旧版提示的判断、重抽后按未判断处理的命中数，和其中原先判真、因此暂不发布的放宽命中数；为 0 时省略，文本写“有 N 处命中退回未判断”并给出查看命令）、`tags_new` / `tags_retired`、可选的 `classify`（本次做了分类时才有：`documents`、`done`、`failed`、`skipped_size`、`engine_available`，见下）、`ruleset`（规则集指纹，64 位小写十六进制）、`canon_v`、`interrupted`（缺省省略）、`remaining`（队列里还排着的抽取任务数；分类阶段被中断时另加还排着的分类任务数）、可选的 `stale_reasons`（只在 `--stale` 时有：开始之前要重抽的资料按原因分开，字段同第 14.3 节）、可选的 `unavailable`。只有整数、字符串与枚举，不含任何匹配到的值。文本输出先一行“抽取完成（手动）：处理 N 个文档，成功 a，失败 b，超时 c，截断 d”，再是提及与标签的计数、规则集指纹（前 12 个字符）与 `canon_v`，有待办时各给一行；带了分类计数时另有一行“分类：扫描 N 个文档，成功 a，失败 b，超过大小上限跳过 c”（引擎不可用时写“分类：YARA 引擎不可用，没有扫描”）。
- **分类**（切片 8，ADR-0039 D92）：抽取队列消费完之后、同一个抽取长操作结束之前，接着消费本项目的分类任务（`yara` 种类的 worker，每份文档一个进程）。摘要里 `classify` 在有启用的 YARA 规则、且命令层取得到沙箱环境时才有（队列里没有分类任务时各项为 0）：没有启用的 YARA 规则，或取不到沙箱环境时没有 `classify`。各项是：`documents`（本次认领的分类任务数）、`done`、`failed`、`skipped_size`（输入超过 `extract.yara_max_mb` 而不扫描的文档数）、`engine_available`（为假时没有文档被扫描）。分类失败不影响抽取的计数，抽取结果照常提交。排队、代次、跳过与失败的处理见 sandbox.md 第 12.9 节。
- **抽取没有开始**：库由更新的程序写入（`meta_newer`）时命令**照常成功**（退出码 0），结果数据是一份占位（计数全 0、指纹是 64 个 `0`），`unavailable` 说明原因，下一步建议 `doctor`；文本输出写“抽取没有开始：…”，不写“抽取完成”。`doctor` 报 `EXTRACT_META_NEWER`。
- **失败不带结果数据**（与 `parse run` 的“带数据的失败”不同）：本项目已有存活的抽取运行 `CONFLICT`（退出码 4）；抽取线程异常结束 `INTERNAL`（进行中的文档没有提交，任务已放回队列）；审计写入失败 `INTERNAL`；项目库被另一个进程长时间占用 `CONFLICT`（已完成的结果保留）；项目库完整性问题 `INTEGRITY`；生效的模型词表读不出来（损坏，或由更新的程序写入）也是 `INTEGRITY`，不按没有词表抽取，已有的结果保留（`llm run` 与 `llm queue-resume` 同样停下）。被拒的运行在项目链记一条 `failure`（`error_class = op_conflict`），没有登记也没有开始。
- **中断**（切片 8b）：`extract run` 执行前装 Ctrl-C 处理（Windows 的 Ctrl-C 与 Ctrl-Break，Unix 的 `SIGINT` 与 `SIGTERM`；`clairmap_platform::interrupt`），标志经 `Engine::with_interrupt` 交给核心。第一次 Ctrl-C 只置标志：不再认领新任务，进行中的文档不提交，长操作以 `interrupted` 收尾，它名下仍是 `running` 的任务放回队列；结果照常输出（文本写“抽取被中断”，`--json` 的信封仍是 `ok`、`data.interrupted` 为真），**退出码 130**（由 `SIGTERM` 触发时 143，即 shell 的“128 加信号编号”；它不是错误码，第 3 节的表里没有），stderr 提示一次“再按一次 Ctrl-C 立即退出”（`--quiet` 也提示）。第二次立即以 130 结束进程，就是崩溃路径：下次打开项目库时启动恢复补记 `interrupted`，并把这次运行名下仍是 `running` 的抽取任务放回队列（storage.md 第 5.4 节）。关控制台窗口、注销、`SIGHUP` 不处理，同样走崩溃路径。解析之后自动接续的抽取不看标志：`import`、`note add`、`parse run`、`doc reparse` 的导入与解析还没有中断机制，CLI 不为它们装处理，Ctrl-C 直接结束进程。
- **归档项目**：`DENIED`，全局链记 `denied`（同其他写项目数据的命令，第 10.6 节）。规则包的导入与启停写的是全局库，归档项目照常。
- **进度**：阶段“正在抽取：已处理 A / 已知 B 个文档”，只有计数；stderr 是终端且没有 `--quiet` 时刷单行进度，开始时提示一次“抽取已开始。可以随时中断（Ctrl-C）：进行中的文档不提交，其余任务留在队列里，之后运行 clairmap extract run 接着抽取”。
- **审计**：`extract` 长操作的 begin 与 done 事件（log-events.md 第 3 节），detail 只有计数、枚举、规则集指纹与 `canon_v`。

### 14.3 `extract status` 与 `doc show` 的抽取一节

- `extract status` 只读、不记事件。输出（`cli.extract-status`）：`tasks`（抽取与分类任务按状态的计数：`queued`、`running`、`done`、`failed`，没列出的为 0）、`failures`（`failed` 任务按最近一次原因的计数）、`mentions`（生效的提及按实体类型的计数，墓碑不算）、`flags`（`example`、`partial`、`unbound` 三个保留标记的提及数）、`tags`（文档标签按标签的文档数）、`documents_extracted`（至少抽取过一次、且有生效结果的文档数）、`documents_stale`（上次抽取所用指纹与当前指纹不同的文档数）、可选的 `stale_reasons`（`documents_stale` 按原因分开：`rules_changed` 是抽取之后规则、词典或模型词表变过的，`missing_model_terms` 是规则没变、只是抽取时没用上模型词表的；没有要重抽的资料，或项目没有生效的模型词表时省略）、`ruleset`（当前指纹，带模型词表，不看有没有可用的模型）、`canon_v` 与 `ontology_revision`（程序里的）、`db_canon_v` 与 `db_ontology_revision`（项目库 `sys_meta` 里记的；还没抽取过时省略；大于程序的值时抽取拒绝运行）、`yara_rules`（当前启用的 YARA 规则数）、`outdated_judgements`（可选，没有时省略：旧版提示做的 `hit_judge` 判断要重跑。`documents` 只看判断缓存与抽取状态得出，命中已经不在的资料也算在内，所以是上限；现在没法重判的不算进去，也不给重抽命令，在 `blocked` 里按原因计数：`project_archived` 项目已归档，`no_model` 按 `llm run` 的选法选不出能做判断的模型（没配、只有在线服务、档位没测或不够），`not_parsed` 没有解析结果或最近一次解析的结论是不支持，`extract_failed` 最近一次抽取失败（例如超时），`extract_incomplete` 按当前规则抽取仍被截断或有丢弃，`relaxed_incomplete` 放宽扫描做不完，`hits_unchecked` 命中太多或有命中在正文里找不到，`cache_unreadable` 这份的判断记录损坏，`unanswered` 已经重抽重判过、剩下的几处现有模型试过多轮一直答得不合规（增删或重测模型后再提示）；`hold_extract` 是 `documents_stale` 里先别重抽的份数，它们的旧判断现在没法重判，重抽后靠它列出的提及会没有，为 0 时省略（`unanswered` 的不算；`extract_failed` 的只在没有可用模型时算，有模型时出路正是再抽一次）；`command` 是查看逐份清单的命令，见下一条。用时随判断缓存的条目总数增加，新旧判断都算）。`tasks` 与 `failures` 的计数是抽取任务与分类任务合计的（分不开）。装配时的错误不在这里：加载失败的词典或规则包只在 `doctor` 与 `rule list` / `dict list` 里看得到。文本输出：抽取队列一行、提及按类型一行、已抽取与按旧规则集的文档数、规则集指纹（前 30 个字符）与两个版本号；`documents_stale` 大于 0 时附 `extract run --stale` 的提醒，`hold_extract` 大于 0 时改为写明几份先别重抽、其余逐份重抽，不给整批重抽的命令，有 `stale_reasons` 时分两种原因写；有旧版提示做的模型判断时，写“至多 N 份”要重跑，另一句写几份现在没法重判与原因，再给查看逐份清单的命令。模型词表读不出来时以 `INTEGRITY` 失败。
- `extract status --outdated-judgements` 另给 `outdated_judgement_list`，没有要处理的资料时各项都是空的，文本写“没有旧版判断要重跑”。它要读正文块逐处核对，比不带时慢。按资料 ID 的顺序核对，命中已经不在的跳过，凑满 20 份或查完为止：`complete` 表示已查完；`documents` 是要重跑的份数，查完时准确，没查完时是含未核对资料的上限（文本写“至多”）；`hits`（只有旧判断的命中数）、`unjudged`（重抽后已退回未判断的条数）、`unpublished`（其中原先判真、因此暂不发布的放宽命中数）只合计列出的资料（文本写“以下 N 份合计”），`items` 逐份给同样三个数、`document_id`、`needs_extract` 与按顺序运行的 `commands`。旧判断还在起作用、抽取过期或留有用不上的旧记录的，先 `extract run --doc` 再 `llm run --document … --task hit_judge`；已经重抽过的只给后一条。做完一批再看，列下一批；要重跑的不止一份、也没有现在没法重判的资料时，`batch_commands` 另给整个项目一起做的两条：`extract run --all`、`llm run --all --task hit_judge`（没判断过的资料也会送去判断）。有没法重判的资料时不给：整批重抽也会碰到它们，收回靠旧判断发布的提及，再判断补不回来，文本写明要逐份做。`leftover_documents` 与 `leftovers`（前 20 份，各给 `document_id` 与 `command`）是核对过的资料里，旧记录对应的命中都已不在的：不用重判，重抽一次就不再提示。`blocked_documents` 与 `blocked`（前 20 份，各给 `document_id` 与 `reason`）是现在没法重判的，不算进 `documents`，不给命令。放宽扫描做不完、但普通命中还能重判的，先列在 `items` 里，判完才归到 `blocked`。同一处有了新判断，旧记录就删掉。重抽在写入新结果的同一事务里核对旧记录：和当前命中（普通命中与放宽候选）都对不上的留着但不再提示，以后命中回来（例如重新启用规则），那次重抽会恢复提示；抽取或放宽扫描没做完时标成现在没法重判。每份资料的判断缓存至多保留最近 4096 条，被挤掉的旧判断不计入。
- `doc show` 的输出多一节 `extraction`（`cli.doc-detail` 的可选字段；文档从没排过抽取任务、也没有抽取状态时省略）：`state`（最近一次抽取任务的状态，入过队而尚无尝试记录时文本写“已入队，尚无结果”）、`ruleset`（最近一次抽取所用的指纹）、`mentions`、`flags`、`tags`、`truncated`、`suppressed`、`classified`（是否已做过分类；因大小跳过的算做过）。文档的 `yara` 标签在 `tags` 里，与其他来源的标签混在一起。文本输出是“抽取：<状态>”加规则集指纹（前 12 个字符）、按类型的提及数、保留标记、标签各一行。`--content` 的内容仍是解析结果：提及不改动块文本，内容按第 12.5 节的正文遮挡规则展示。

### 14.4 `mention list` 与 `mention show`

```text
# 列出最近的提及（缺省 50 条）
clairmap mention list
# 只看某一份文档里的 IP 提及
clairmap mention list --doc doc_0192f3c1 --entity-type ip
# 只看某一类规则的命中；只看示例值与占位符（JSON）
clairmap mention list --rule clairmap.network/net.ipv4-public
clairmap mention list --flag example --json
# 按提及 ID 查看证据、同一区间上的其他候选与子提及
clairmap mention show men_0192f3c17a2e7b108c3d5e4f60718293
```

- 普通读不记事件；`--mask` 仅本次收紧，显式 `--reveal` 与之互斥，归档项目也能在项目链提交审计后披露。
- **过滤**（取“与”）：`--doc`（这一份文档）、`--entity-type`（实体类型代码，取值同 ontology.md 2.2；不是 `--type`——选项名由参数字段 `entity_type` 派生，注册表没有别名机制）、`--rule`（`<包 ID>/<规则 ID>`）、`--flag`（`example`、`partial`、`unbound`）。缺省不列已退役（墓碑）的提及，`--include-retired` 才列。
- **分页**：`--limit` 缺省 50、上限 1000（超出按上限）；排序键是（文档 ID、块 ID、起始偏移、提及 ID），`--cursor` 是上一页输出的 `next_cursor`（不透明字符串；遮挡结果只含提及 ID，不编码原始偏移），最后一页没有 `next_cursor`。
- **输出**（`cli.mention-list`）：`items` 每行 `id`、`document_id`、`type`、可选的 `block_id` 和 `span`（遮挡时省略原始 `span`）、`raw`、`normalized`（可空）、`rule`（不是规则抽取器时省略）、`confidence`、`flags`、`parent`、`retired`；`next_cursor`；`masked`。文本输出每行“类型  值  规则  置信度  标记”，值经 `safe_display` 转义（第 12.5 节）。`raw` 与 `normalized` 在 Schema 里标 `untrusted`（资料内容，第 2 节）。
  - 遮挡模式下，终端按本页实际列出的值给出遮挡说明。无法核对敏感值覆盖而改用占位时，提示“部分内容无法核对”。
- **`mention show <提及 ID>`**（`cli.mention-show`）：`mention`（契约 `Mention` 的全部字段：ID、文档、块、区间、类型、原文、规范值、抽取器与规则、置信度、属性、附加区间、父提及、`pack_version`、`canon_v`）、`evidence`（复合提及的每个区间各一条：文档 ID、块 ID、字节区间）、`candidates`（同一区间上其他类型的候选，全部保留，仲裁在切片 9）、`children`（以它为父提及的嵌套提及）、`retired`、`masked`。提及不存在 `NOT_FOUND`。
- **遮挡**（SEC-012，D153）：秘密类型、连接串与 webhook 整值遮挡。其它值根据同代 IR 与候选的可信坐标投影，也遮挡与本文档已识别秘密原值逐字匹配的区间。字段内还有未遮挡的短秘密值，或无法证明覆盖时，使用固定占位。候选包括仲裁输家。遮挡的 `mention show` 返回 `projection=mention_display_v1` 的 `cli.mention-display`；不给源区间和未核实属性，`evidence` 仍带文档与块 ID。未遮挡保持原结构，不改存储 `Mention`。

### 14.5 `rule list`、`rule show`、`rule test`

```text
# 列出规则包（内置与导入），连规则一起列
clairmap rule list --rules
# 查看一个包，或其中一条规则的完整定义
clairmap rule show clairmap.network
clairmap rule show clairmap.network/net.ipv4-public --json
# 不给文本与文档时跑该包（或该规则）的样例；也可以对一段文本、一份文档试规则
clairmap rule test clairmap.network
clairmap rule test clairmap.network/net.ipv4-public --text "地址 192.0.2.1"
clairmap rule test clairmap.network --doc doc_0192f3c1
```

- 普通读取不新增审计；只有 `rule test --reveal` 写披露事件。
- **`rule list [--pack <包 ID>] [--rules]`**（`cli.rule-list`）：每个包一行 `id`、`name`、`version`、`origin`（`builtin` / `imported`）、`signed`（内置包恒为真）、`enabled`（整包有没有被停用）、`rules`、`enabled_rules`、`warnings`（加载时的告警数）、`invalid`（在当前引擎下加载失败，已停用；内置包解析失败——程序缺陷——也这样列出）。`--rules` 另逐条列规则：`reference`（`<包 ID>/<规则 ID>`）、`name`、`category`、`severity`、`produces`、`matcher`（`keywords` / `regex` / `key_value` / `yara`）、`enabled`、`samples`（正负样例合计）。按包 ID 排序，内置与导入的混在一起；`--pack` 不存在 `NOT_FOUND`。
- **`rule show <包或规则>`**（`cli.rule-show`）：`pack` 是包的那一行；目标写了规则 ID 时另有 `rule`——这条规则按契约 `Rule` 的完整定义，**含样例文本**。遮挡模式只给 `cli.rule-show-display` 的结构化元数据，省略未核实的规则、样例及作者文本，不另提供解遮开关。规则不存在 `NOT_FOUND`；包在当前引擎下加载失败 `CHECK_FAILED`。
- **`rule test <包或规则> [--text <文本> | --doc <文档>]`**（`cli.rule-test`）：只跑目标里的规则（包 ID 是整个包，`<包 ID>/<规则 ID>` 是一条规则；停用的规则也跑），普通试跑没有时限、不限候选数；显式披露有独立的输入、时限及结果限额，超出时不交付试跑结果。
  - 不给文本与文档：跑目标的样例，输出 `samples`（`passed` 与 `failed`：规则引用、样例下标、正 / 负、失败方式，rule-pack.md 第 6 节），`hits` 为空。
  - `--text <文本>`：至多 64 KiB（超出 `USAGE`），只在内存里（不落盘、不进日志与审计）。文本作为一个块；目标里有键值规则而文本能拆成 `键 = 值` 时按 `key_value` 块跑。
  - `--doc <文档>`：用这份文档当前生效的解析结果，与抽取一样逐块喂给目标规则集；没有生效的解析结果 `CONFLICT`（建议先解析，或改用 `--text`）。
  - `hits` 每条：`rule`、`type`（只打标签的规则为空）、`raw`、`normalized`、`span`、`confidence`、`attributes`、`tags`，按文档试时另有 `block_id`；按区间起点、规则引用排序。遮挡试跑按 `cli.rule-test-display` 输出：目标规则是子集，不能证明覆盖，故整值遮挡、不给源区间、属性或标签原文。无文本的样例汇总保持原结构。

### 14.6 `rule check`、`rule import`、`rule enable` / `rule disable`

```text
# 检查一个规则包文件（不导入）：问题只有代码与位置
clairmap rule check rules.toml
# 导入（同 ID 覆盖）；样例失败的包照常导入但停用
clairmap rule import rules.toml
# 启停整包或单条规则（内置包也可以停用）
clairmap rule disable clairmap.network/net.ipv4-public
clairmap rule enable clairmap.network/net.ipv4-public
```

- **`rule check <文件>`**（只读：不导入、检查本身不读库）：文件至多 4 MiB、必须是 UTF-8（否则 `USAGE`；找不到 `NOT_FOUND`；没有权限 `USAGE`；其余读取失败 `INTERNAL`）。检查依次是：解析与包级检查、签名状态与 `clairmap.` 前缀、与内置包一起编译（规则级检查）、跑样例、列出没有门控的规则。输出（`cli.rule-check`）：`pack_id` 与 `version`（能解析出来时）、`ok`（加载与编译是否通过；样例失败与词表告警不计入）、`signed`、`errors`、`warnings`（每项只有 `code`、`rule`、`field`、`line`）、`ungated_rules`（**只是提示，不是错误**：这些规则抽不出必需字面量，每个块都要跑，规则多了会拖慢抽取）、`samples`。`ok` 为假时以 `CHECK_FAILED`（退出码 11）结束，信封 `ok = false` 而 `data` 仍是完整报告；只有样例失败或告警时 `ok` 仍为真、退出码 0，看 `samples` 与 `warnings`。
- **`rule import <文件>`**（写）：先做与 `rule check` 相同的检查。检查不通过不写入：用了 `clairmap.` 前缀而没有有效的官方签名 `DENIED`（本切片唯一的拒绝）；其余加载错误 `CHECK_FAILED`；导入的包已到 64 个 `USAGE`。通过后写入全局库（同 ID 覆盖旧版本，结果的 `replaced` 是被替换的版本），**样例有失败的包照常导入但停用**。输出（`cli.rule-import`）：`pack`（导入后的那一行）、`replaced`、`report`（与 `rule check` 同形的检查报告）。审计 `rule_change`，与写包在同一个事务里。导入改变了规则集指纹：`extract status` 的“按旧规则集抽取”随之大于 0，`doctor` 报 `EXTRACT_STALE`，要让新规则作用到已有文档就 `extract run --stale`。
- **`rule enable` / `rule disable <包或规则>`**（写）：目标是包 ID（整包）或 `<包 ID>/<规则 ID>`（一条规则），内置与导入的都可以。导入的整包改它自己的启用状态，其余（内置的整包、任何单条规则）写启停覆盖（storage.md 第 6.3.6 节）。输出（`cli.rule-toggle`）：`target`、`enabled`（现在的状态）、`changed`（本来就是这个状态时为假）。**启用一个样例没有全部通过的导入包以 `CHECK_FAILED` 拒绝**（EXT-011 的规则提前到本切片：启用失败样例的包会直接污染提及）；启停一个在当前引擎下加载失败的包（或它的规则）同样是 `CHECK_FAILED`；不存在的包或规则 `NOT_FOUND`；目标写法不对 `USAGE`。审计 `rule_change` 即使状态没有变化也记（事件本身记录“有人执行过这次启停”），与写入同一个事务。停用规则之后已有的提及不变，`extract run --stale` 才按新的规则集重抽取。
- **YARA 规则**（切片 8，ADR-0039 D92）：`rule check`、`rule import` 与 `rule enable` 把包里的 YARA 源码发给一个 `yara` 种类的 worker 编译（`compile_only`，输入长度 0）。编译错误进 `errors`，代码 `yara_compile`，带规则 ID 与行号；worker 起来了而会话失败（超时、超内存、崩溃、协议违规）时同样按编译错误处理，但不带规则 ID（不知道是哪条规则）。**有编译错误的包可以导入、不能启用**：`rule import` 照常写入、包是停用状态，`rule enable` 以 `CHECK_FAILED` 拒绝——与“样例失败的包照常导入但停用”是同一处理；YARA 的编译依赖沙箱里的 worker，才有这个例外（裁决 V19：其他正则编译错误与超预算的包仍是拒绝导入）。worker 起不来（没有沙箱环境、找不到 worker）时只告警 `yara_engine_unavailable`，不阻止导入与启用，`doctor` 另报 `YARA_ENGINE_UNAVAILABLE`；源码清单放不进一个任务帧时 `errors` 里是 `yara_too_large`。YARA 正则串里不带上界的任意字符重复告警 `regex_unbounded_repeat`。YARA 规则的样例在核心里跳过（编译与匹配在 worker）。
- 未签名的包 `rule list` 标“未签名”；签名只说明来源，未签名或签名无效的包照常启用，`doctor` 另提示（第 8 节）。

### 14.7 `dict list / import / remove`

```text
# 列出生效的词典（内置、全局与当前项目的项目层）
clairmap dict list
# 导入到全局层；导入到当前项目的项目层
clairmap dict import systems.dict.toml
clairmap dict import customer-words.dict.toml --to-project
# 从全局层删除；从当前项目的项目层删除
clairmap dict remove example.systems
clairmap dict remove example.customer-words --from-project
```

- **`dict list`**（只读、不记事件）：输出（`cli.dict-list`）的 `items` 每行 `id`、`name`、`kind`、`version`、`scope`（`builtin` / `global` / `project`）、`entries`、`enabled`、`signed`。三层合并后同一 ID 只列生效的那一版：版本高者生效，版本相同时项目层生效。内置词典在内嵌进程序的版本更新时才变；用户词典导入新版本就覆盖旧版本。装配时加载不了而被跳过的导入词典（词典级解析不过：导入后被改过、引擎升级后不再接受）也列出来，名称与 ID 相同、`entries` 为 0；`enabled` 是库里记的状态，不代表它参与了装配。`enabled` 为真表示这一行启用、且合成的关键词规则 `dict/<词典 ID>` 没有被 `rule disable` 停掉。
- **`dict import <文件> [--to-project]`**（写）：文件至多 8 MiB、必须是 UTF-8（否则 `USAGE`；找不到 `NOT_FOUND`；没有权限 `USAGE`；其余读取失败 `INTERNAL`）。先做加载检查（rule-pack.md 第 11 节）；有错误的词典不写入。输出（`cli.dict-import`）：`dict`（导入后的那一行）、`replaced`（被替换的旧版本号，之前没有这个词典时省略）、`warnings`（每项只有 `code`、`rule`、`field`、`line`）。`--to-project` 写当前项目的项目库（归档项目 `DENIED`），缺省写全局库（归档项目照常）。审计 `rule_change`，与写词典在同一个事务里：全局层的记在全局链、没有 `target`；项目层的记在项目链、`target` 是项目 ID。
- **`dict remove <词典 ID> [--from-project]`**（写）：打墓碑。本来就没有或已删除时照常成功，`removed` 为假（事件记录“有人执行过这次删除”）。输出（`cli.dict-remove`）：`id`、`removed`。`--from-project` 的含义与归档项目的处理同上。审计 `rule_change` 同上。
- **错误不含条目**：加载失败是 `CHECK_FAILED`，只在提示里列问题代码、词典或规则、字段与行号（至多 5 条，其余只给个数）；用了 `clairmap.` 前缀而没有有效的官方签名是 `DENIED`；文本只有固定的中文说明。词典原文、词条与属性值不进错误信息、日志与审计 detail（弱口令表的词条就是口令）。
- 导入或删除词典改变规则集指纹：`extract status` 的“按旧规则集抽取”随之大于 0，`doctor` 报 `EXTRACT_STALE`。

### 14.8 错误码

| 情形 | 错误码 |
|---|---|
| `extract run` 给了两个以上范围选项、`--doc` 为空；`dict remove` 的词典 ID 为空、词典文件超过 8 MiB 或不是 UTF-8、没有权限读取；`rule test` 同时给 `--text` 与 `--doc`、`--text` 超过 64 KiB；规则包文件超过 4 MiB 或不是 UTF-8、没有权限读取；目标写法不对；导入的包已到 64 个；`mention list` 的 `--cursor` 解不开（错误信息不回显游标） | `USAGE`（2） |
| `--doc` 的文档不存在（含糊是 `CONFLICT`）；提及、包或规则不存在；规则包文件不存在 | `NOT_FOUND`（3） |
| `--doc` 含糊（列出候选）；本项目已有存活的抽取运行；`rule test --doc` 的文档没有生效的解析结果；项目库被另一个进程长时间占用（已完成的结果保留） | `CONFLICT`（4） |
| 归档项目的 `extract run` 与 `dict import --to-project` / `dict remove --from-project`；导入用 `clairmap.` 前缀而没有有效的官方签名的包或词典 | `DENIED`（5） |
| 项目库的完整性问题 | `INTEGRITY`（6） |
| 抽取线程异常结束；审计写入失败；项目库读写错误；读取规则包文件失败 | `INTERNAL`（1） |
| `dict import` 的词典加载失败；`rule check` 发现加载或编译错误（`data` 完整）；`rule import` 的包加载失败；`rule show` / `rule test` / 启停一个加载失败的包；启用样例没有全部通过的导入包 | `CHECK_FAILED`（11） |

## 15. 实体、关系与图谱命令（GRF-001、GRF-005、GRF-009、EXT-012、ERS-002、ERS-004–ERS-006、ERS-010、SEC-012）

实现在 `crates/clairmap-core/src/commands/{entity,relation,graph}.rs` 与 `modules/{resolve,graph}/`，文字渲染在 `crates/clairmap-cli/src/render_{entity,relation,graph}.rs`。字段级定义以生成的 `schemas/cli.entity-*`、`cli.relation-*`、`cli.graph-*` 为准。实体身份与关系聚合沿用 ADR-0045，显示规则见第 15.5 节。全部是需要状态的项目作用域命令，`--project` 不给时用当前项目。显示数据由核心投影；输出含资料文本的类型不实现 `Debug`，文本经安全转义，GUI 用 SafeText。

### 15.1 命令

| 命令 | 副作用 | 位置参数与选项（不含通用选项） | 输出类型 | 审计动作 |
|---|---|---|---|---|
| `entity list` | 读 | `--type <实体类型>`（可重复）、`--category <大类>`、`--doc <文档 ID>`、`--state candidate\|confirmed\|rejected`、`--band high\|medium\|low`、`--include-retired`、`--limit`、`--cursor` | `cli.entity-list` | — |
| `entity stats` | 读 | `--limit`、`--cursor` | `cli.entity-stats` | — |
| `entity show <实体 ID>` | 读 | `id` 必填；`--limit`、`--cursor` | `cli.entity-show` | — |
| `relation list` | 读 | `--type <关系类型>`（可重复）、`--category <端点大类>`（任一端）、`--entity <实体 ID>`（任一端）、`--doc <文档 ID>`、`--state candidate\|confirmed\|rejected`、`--basis local\|cross_document`（ADR-0054 D194；缺省两者都列）、`--include-retired`、`--limit`、`--cursor` | `cli.relation-list` | — |
| `relation show <关系 ID>` | 读 | `id` 必填；`--limit`、`--cursor` | `cli.relation-show` | — |
| `graph neighbors <实体 ID…>` | 读 | `entity` 为 1 至 50 个起点；`--depth 1\|2`、`--type <关系类型>`（可重复）、`--state candidate\|confirmed\|rejected`、`--max-nodes <节点数>` | `cli.graph-neighbors` | — |
| `graph summary` | 读 | `--doc <文档 ID>`、`--state candidate\|confirmed\|rejected`、`--limit`、`--cursor` | `cli.graph-summary` | — |
| `entity create <提及 ID>` | 写 | `mention` 必填；从候选软类型建立有证实体，无自由值输入。同一处以前的登记已经失效时可以再登记；还有效时拒绝并写明是哪个实体。旧登记重抽还能找回时附 `entity.superseded_registration` 提示，新登记的那个以后为准 | `cli.entity-decision-result` | `entity_decision` / `create_soft` |
| `entity merge <A> <B>` | 写 | `a`、`b` 必填；同类型，存在 `cannot_link` 时提示原有决定，但不阻止人工合并；`--current` | 同上 | `entity_decision` / `merge` |
| `entity split <实体 ID>` | 写 | `id` 必填；`--mention <提及 ID>` 可重复，至少一次，须为当前类的非空真子集；同行同解释的多来源证据按组搬移，校验展开后仍为真子集；`--current` | 同上 | `entity_decision` / `split` |
| `entity cannot-link <A> <B>` | 写 | `a`、`b` 必填；同类型、不同等价类；`--current` | 同上 | `entity_decision` / `cannot_link` |
| `entity confirm <实体 ID>`、`entity reject <实体 ID>` | 写 | `id` 必填；`--current` | 同上 | `entity_decision` / `confirm`、`reject` |
| `entity alias-add <实体 ID> <提及 ID>` | 写 | `id`、`mention` 必填；用提及的名称与出处，不接收文本或凭据；`--current` | 同上 | `entity_decision` / `alias_add` |
| `entity alias-remove <实体 ID> <别名 ID>` | 写 | `id`、`alias` 必填；不删除来源；`--current` | 同上 | `entity_decision` / `alias_remove` |
| `entity select-mention <提及 ID>` | 写 | `mention` 必填；`--clear` 清除该竞争位置的锁，可用已退役旧提及；`--operation <选择操作 ID>` 在同提及多槽时精确定位（仅与 `--clear` 一起）；不带 `--clear` 时须是唯一可选的当前候选槽 | 同上 | `entity_decision` / `select_candidate` 或 `clear_candidate_selection` |
| `entity selection <提及 ID>` | 读（仅标识和状态，不披露值） | `mention` 必填，允许已退役 ID；`--operation <选择操作 ID>` 可消除多槽歧义 | `cli.entity-selection` | — |

参数契约登记在 `cli.entity-*-params`、`cli.relation-*-params` 和 `cli.graph-*-params`。可重复的 `--type` 每次取一个值，同一筛选中给出多个类型时取并集；JSON 键 `type` 接受一个类型字符串或字符串数组，空数组等同缺省。类型次序和重复值对筛选及游标等效。其它筛选项与类型筛选取交集。`--category` 取本体第 2.2 节的大类代码；关系的任一端点符合即可。类型、大类和状态的取值来自对应契约枚举。

实体和关系的 `list/show` 与两条图谱命令均开放给可信 CLI / GUI 入口。`selection` 不改提及或决定。`alias-add`/`alias-remove` 为单层动词（注册表不支持三段规范名），需求附录 A 的 `alias add` 是示意。上述写操作保留历史，不标为破坏性命令，不接受 `--yes`。拆分是在旧类留下旧 ID、把指定支持分到新 ID，**不是撤销整条合并决定**；不能用它假装恢复被并方旧 ID 和以后新证据的归属，整条撤销未纳入本期。确认/驳回仅实体；关系人工变更、自动消解、审核队列与清单文件导出不在本章。例外：跨文件推断的关系需要人工确认与驳回（ADR-0054 D196），`relation confirm <关系 ID>`、`relation reject <关系 ID>` 随实施第 S4 步补入本表，审计动作与 log-events.md 的登记随该步定；在那之前跨文件推断的关系只读。项目实际需投影时由已有抽取/恢复写路径记 `graph_project`，读命令不启动回填。

```text
clairmap entity list --type service
clairmap entity show ent_0123456789abcdef0123456789abcdef
clairmap relation list --entity ent_0123456789abcdef0123456789abcdef
```

**位置选择与改读法（D201）**。`entity select-mention` 现有签名已保存提及的证据代次，竞争键包含文档 ID、块 ID、字节区间与槽。回放会复核解释，但允许同一解释在后续代次出现。D201 在新读法成功发布时推进该读法的起始代次（storage.md 第 6.3.5 节）。仲裁和 `entity selection` 共用这个检查，签名证据早于起始代次的选择退出仲裁。普通同读法重解析仍按原有规则复验。即使以后改回原读法，已经失效的选择也不会重新参与仲裁。

`entity selection` 对该选择沿用 `pending` 并加可选 `inactive_reason: read_as_changed`。不返回可跳转的 `selected_mention_id`。CLI 与桌面显示“读法已变更，原位置选择已失效”，提示用户对当前提及重新选择。旧签名和操作 ID 保留。尚未被更新的决定取代的旧选择，可按原提及 ID 与操作 ID 查看或清除。

### 15.2 实体

- **列表** `cli.entity-list`：`items: EntitySummary[]`、可选 `next_cursor`、`projection`。每个规范实体最多一行，`id`、`type`、`identity_kind`、`canon_v`（如适用）、`label` 与可选 `normalized`、`state`、`sources`、`confidence`、`evidence_count`、`retired`，以及相连聚合边数 `degree`。默认仅有活跃证据的候选/确认；`--state rejected` 可读活跃驳回，`--include-retired` 将退役项纳入（退役驳回仍须状态过滤）。活跃类有多个规范值时省略单一 `normalized`，详情在已投影的成员页显示分别归属的值；规范 ID 不是当前值的保证。文档过滤要求该文档提供有效证据；显式历史模式可按历史证据命中。
- `entity list --doc <文档 ID> --descendants` 合并本件和全部当前子件的证据，按规范实体去重。`document_count` 计本页有本件证据的实体，`descendants_only_count` 计本页只有子件证据的实体。两处都有证据时只计入前者。逐项的 `in_document` 可供调用方按类型统计，两项计数可沿同一游标链相加。其他列表请求省略这三个可选字段。
- **统计** `cli.entity-stats`：`page_count`、`by_type`、`by_category`、可选 `next_cursor`、`projection`。只数有已核实活支持的规范候选与已确认实体，不数基础成员、驳回项或历史证据；每页按本体顺序列非零计数。不执行全库计数；全项目计数沿同一游标链从首页开始相加，遇到过期游标须重来，投影未完成不称总量完整。
- **详情** `cli.entity-show`：`entity`、可选 `requested_id`（若旧 ID/并入 ID 跳转）、已知成员 ID、名称别名及其来源提及/出处定位、旧 ID 别名、证据页、可选 `next_cursor`、`projection`。显式 ID 可查已驳回或退役；标状态而不是返回一条貌似活跃的记录。别名、成员可用同一个分段详情游标分页（固定段序：证据、别名、基础成员），不内联整张关系表；用 `relation list --entity` 导航。
- **已失效的实体**。类里没有任何有效证据时，确认、驳回、合并、拆分、不得合并、加别名都以 `CONFLICT` 拒绝，不留决定记录；建议代号 `entity.retired` 带 `next`（取值同第 12.7 节的 `next.action`）与 `document_id`、`mention_id`。撤销以前的决定（移除别名、清除选择）照旧能做。`entity show` 对人工登记的失效实体给出 `recovery`，能重抽找回的写在最前。
- **选择状态** `cli.entity-selection`：`mention_id`、`state`（`automatic`、`selected`、`pending`）、可选 `selected_type` / `selected_mention_id` / `operation_id`；目标消失时可查旧 ID，按 D149 暂不以另一种类型进图；原解释重现时自动恢复，用户也可清除锁定。只返回状态和 ID，不返回原值或区间，也不打通图与抽取模块的私有表。
- **写入** `cli.entity-decision-result`：`operation_id`、`operation`、受影响的基础与规范 ID、可选 `alias_id`、`mention_id`、`selection_state`、`warnings`（固定枚举，如既有 `cannot_link`）。不回显值或证据文字。入口以本次写快照展开左右两类的基础成员，冻结在同次操作里。已经同类的合并返回冲突并提示无需再合；不能撤开的拆分分隔也是冲突。拆分返回新基础 ID 和结果规范 ID。选择锁定不等于 `confirm`。
- **拆分涉及的编号**以已验签的拆分决定认定。人工登记的出生槽必须仍有效，且全部留在编号当前指向的一方。确定性身份只需当前一方有一条有效支持，其规范值和规范化版本能算回该编号（ERS-010）。拆分生成的编号须划入过支持，并且这些支持全部有效、全部在编号当前指向的一方。这三种情形允许照常写入，不用确认。按编号读写时会提示“拆出过 N 条支持”，没有拆出过支持的编号改为提示“支持都在当前这一方”。合回再拆时，从生效的分配沿支持槽追到现在，已退役的中间 ID 也受此规则保护。
- **拆分生成的编号的界线**：划入的支持以签名的拆分决定为准，并发拆分中落败的那条也算在内。部分支持退役、重新解析后对不上，或部分又被拆走，按去向存疑处理，需要确认。全部退役且没有当前一方，或全部又被拆走（含合回后再拆出），写入拒绝，已核实的更新编号列在错误里。拆分时涉及的任一方有资料被注销（不只是划入的那一方），整条拆分决定待定，编号没有当前一方，写入同样拒绝，加 `--current` 也不行，提示写明是资料已注销以及留下的支持现在归哪个编号。留下的支持回到它拆分前的编号。原来的合并若也引用了注销的资料，两方已自然分开，继续用那个编号即可；合并仍有效时两方会重新合在一起，可用 `entity split` 在提示给出的编号上再拆一次，得到另一个新编号；再拆之后就用它，重新导入资料不会让原来的新编号照原样恢复。这些支持仍有登记，不能用 `entity create` 重新登记。没有再拆过的，重新导入同一份资料后，原来的拆分、新编号和对它的确认可能恢复。人员一类重新导入后可能另成一个编号，这时原来的新编号加 `--current` 也不能用，要到实体清单里按名称找（`entity list --query <名称>`），用找到的编号。把它与别的实体合并、合回原来的实体，或合回后拆出的是另一方的支持，都不影响照常使用，编号随合并指向合并后的一方。
- **指向已迁出的读操作**以 `entity show` 为准。已退役的非规范旧号能核实后继时返回 `ENTITY_ID_SPLIT`（退出码 15），提示“这个编号已经拆分，请用 <新编号>”。旧号仍指向原类或去向暂无法核实时，读取照常返回当前投影，并在提示里写明请求的编号与已核实的去向。批量查询逐个给出提示。问答的 `entity_show`、`relation_list` 把提示同时交给模型和调用者。能确认非规范旧号的原指向已迁出时，问答工具只返回提示。
- **去向迁出或存疑的写操作**返回 `ENTITY_ID_SPLIT`。JSON 的 `error.advice.params.requested_entity_id` 标明请求编号，`successor_entity_ids` 是排序去重的已核实编号数组，可为空。旧号仍为原类的规范 ID 时，数组也可包含旧号。只有核实当前投影一方仍有有效支持时才提供 `current_entity_id`。去向无法确认时按 `entity show` 的提示选。一条支持都查不到的编号没有可选的去向，提示改为“这个编号已经没有有效证据，请到实体清单里按名称找”。人工登记或拆出的编号，提及因撤销列等退役、资料没有换过解析结果的，再加一句“找不到，用 `entity show` 看这个编号怎么找回”；注销后重新导入、内容改过的，`entity show` 给不出办法，不加这句。若还有活跃的当前一方，`can_confirm_current: true` 表示可明确用 `--current` 按当前投影执行，成功确认记录在现有审计的 `confirmed_current_side` 字段。双编号命令对每个编号核对，参数只作用于去向存疑且仍有当前一方的编号。写事务先拒绝已核实迁出或尚未获准的存疑编号，再对可执行操作应用文档预算。
- **导出与问答**也遵循上述规则。凭据归本项目和签发它的桌面窗口或 CLI 进程所有，五分钟到期。核心核实作用域后立即消耗有效凭据，即使随后业务校验失败或缺少 `current: true`。CLI 在交互终端显示拆分提示，输入 `yes` 后在同一次调用中回传。`--json`、`--quiet` 和非交互运行直接交付错误。统一命令参数 `current: true` 和从 `error.advice.params.current_confirmation` 取得的 `current_confirmation` 必须成对提供。CLI 回包中的凭据仅限同一进程使用。
- 核心随凭据提供可选的 v1 字段 `error.advice.params.current_confirmation_deadline_ms`，单位为从该命令在核心开始执行起到凭据到期的单调毫秒数。桌面以本次请求发出时的单调时钟读数为起点换算，此截止时刻最迟与核心同时到达。收到已过期或缺少有效期限的凭据时，请重新发起。到期后清除凭据及确认入口，保留编号说明。桌面在确认点击、窗口重新可见或聚焦时复核期限。
- 缺少凭据或核对失败返回 `CONFLICT`（退出码 4）。错误和审计用 `confirmation_reason` 说明模型配置、题目、实体、导出选项、过期、已用过或项目与客户端不匹配等原因。审计的 `confirmation_result` 记录 `verified`、`missing` 或 `mismatch`，拒绝时仅记录原因类别。用户在当前客户端重新发起请求即可核对新的提示。
- 桌面提交的凭据已过期时，核心仍拒绝本次操作。若复核后当前一方仍可确认，同一份 `CONFLICT` 错误会附上核实的编号、新凭据和截止时刻。桌面提示「确认已过期，请重新确认」，用户再次确认后才提交新凭据。
- `finding export --entity` 在建文件前的取数快照内按实体去向、筛选、选项和目标文件核对凭据。`qa ask --about entity:<实体 ID>` 和继承实体主题的重试按题目、原轮及实体去向和实际模型配置核对凭据，模型配置包含 ID、端点与版本。问答在保存轮次前核对，每次向模型发送前复核实体和模型，重新生成也须取得自己的凭据。桌面在这两个入口提供同样的确认重试按钮。当前表单或实际模型变化后应重新核对。
- 已开轮的问答在发送前发现实体拆分时，退出码 15 与失败终态一并交付。通过 `entity show` 核对编号后重新发起问答。新请求若仍可确认，会一并提供 `can_confirm_current: true` 和凭据。

### 15.3 关系与共用分页

- **列表** `cli.relation-list`：`items: RelationSummary[]`、可选 `next_cursor`、`projection`。每行 `id`、`type`、`from`/`to`（规范 ID、端点类型、原值标签）、`state`、`sources`、`confidence`、`evidence_count`、`retired`，以及可选的 `cross_document`（ADR-0054 D194：跨文件推断的边才有，给两端证据所在的文档 ID、层 `purpose_match`/`purpose_absent`/`purpose_unrecorded`、锚点种类 `service`/`app`/`name_direct`/`name_bound`、候选数、互斥组号与评分版本，评分版本已变化时另给 `old_rules: true`，不含名称、用途或值）。`--basis local` 只列没有跨文件推断支持的边，`cross_document` 只列有的；聚合组里两种基础边都有时按组内任一基础边匹配。默认活跃候选/确认；历史筛选同实体。`--entity` 解析旧 ID/合并跳转后匹配任一端，`--doc` 匹配边的证据而不是端点所有文档。默认按（规范主体、关系类型、规范客体、规范身份属性）聚合；对称边先排序规范端点。以筛选后最小的有效基础 `rel_` ID 作为列表入口，`base_edge_count` 给有效基础边数，置信度取支持值最大，来源取并集；基础边 ID 不变。退役边保留独立历史行。
- **详情** `cli.relation-show`：`relation`、允许展示的 `attributes`、`evidence`、可选 `next_cursor`、`projection`；可用任一当前基础边 ID 查询其聚合；`relation.id` 沿用请求 ID，供详情游标续读。详情展示同组有效基础边，每条证据带 `base_relation_id`，分页先按基础 ID 再按证据键。聚合只给共同身份属性，单边可给普通属性。退役或驳回的基础边单独查看；已删除资料不返回。超出单组预算返回 `CONFLICT`，不交付半组冒充完整统计。推断边不充当开放端口事实（ADR-0045 D152）。跨文件推断的基础边在详情里带 `cross_document` 与主要信号（D173 的枚举与分量，评分版本 `xref-relation-v1`）；证据角色另有 `xref_binding`（提供名称绑定的账号提及），目标、账号类型与用途三处原文按证据提及的区间引用经同一投影读出，详情不另复制。
- **证据定位**：`GraphEvidence` 含提及 ID、文档 ID、可用时的原块与 UTF-8 字节区间及有序附加区间、证据角色、来源、输入代次、载荷修订及 `retired` / `unavailable`。载荷修订和入库 HLC 用分量而非打包整数传输。可信观测毫秒与入库 HLC 是不同字段，范围半开、缺值不匹配；与文档及来源必须在同一支持上满足。首段不复制原文窗口；出处经已有 `doc provenance` 按文档查，名称别名可另带其出处 ID。显式删除资料后旧派生摘要也不返回。
- **分页**：缺省 50、上限 1000，正整数；超过上限按 1000。列表按 ID 字典序；证据先按安全标识（文档 ID、提及 ID、证据角色；实体再以基础身份破同分）排序，不在游标编码源偏移、秘密值或按秘密排序的键。别名/成员按 ID。游标绑定版本、项目、命令、范围及查询/图代次；篡改/错误格式或不同选择器为 `USAGE`，图代次或影响图谱输入的审计版本变更为 `CONFLICT`，从首页开始。索引维护与问答可与快照读取并行，相关审计事件不使游标失效。查询有独立字节、行数和工作预算。页可能少于请求条数，甚至为空而仍有游标。列表达到工作时限且已推进稳定键时，交付已完整校验的条目和续读游标，覆盖以 `pending` / `budget_exceeded` 表示（若尚未回填则保留 `backfill_required`）；不跳过未校验条目。仍未推进稳定键或详情达到时限时，返回可重试 `CONFLICT`。详情一页一个段，不跨段混排。过滤取交集；实体、关系、提及 ID 用全 ID；`--doc` 可沿用第 14 章文档 ID 前缀解析。`projection` 给 `current`、`backfill_required`、`pending` 或 `failed`，以及可选原因、待处理数和失败数；过期贡献只在显式历史模式下可见并带标记。未完成时列表可空但不能声称无匹配。实体或关系详情暂无法确认该 ID 时，JSON 信封返回 `ok=true` 和顶层 `projection`，省略 `data`。终端显示投影状态。投影完成后确认不存在才返回 `NOT_FOUND`。各页不承诺跨命令快照。

### 15.4 审计与错误

- 读命令固定只读，不写业务或披露事件；归档项目可浏览。首次运行仍遵守自动初始化约定；已存在库的浏览不做迁移、恢复或回填。物理迁移尚未应用时返回 `CONFLICT`，由正常写入口升级。
- `entity_decision` 在项目链单事务，目标仅验证后的实体 ID/提及 ID/项目 ID，`detail` 含固定 `op`、成功时的 `operation_id`、所选证据计数（如适用）。校验失败只许固定类别或已验证 ID，不能回显用户输入。`graph_project` 单事务/有界批次项目审计，目标项目 ID，`detail = {documents, entities_changed, relations_changed, pending}`（仅计数）。操作日志 O 与项目审计 A 是两种不同记录，不互代。

| 情形 | 错误码（退出码） |
|---|---|
| 参数缺失、ID 形态/枚举非法、坏游标、不合法组合、空拆分、类型不允许的创建/别名 | `USAGE`（2） |
| 项目、格式正确的 ID 或出处不存在且可确定不存在；不得回显未验证的输入 | `NOT_FOUND`（3） |
| 选择不再生效、拆分展开后非真子集、目标不同类型/同类、split 分隔冲突、写入所需的投影未完整、读取超出工作预算、游标状态过期或写事务繁忙 | `CONFLICT`（4） |
| 归档项目的内容写入；非 CLI/GUI 的原值读取 | `DENIED`（5） |
| 确定性身份/受签名操作冲突，已验证活跃证据不满足完整性约束，数据库或审计链损坏 | `INTEGRITY`（6） |
| 审计无法持久化、其它数据库/程序故障 | `INTERNAL`（1） |

不新增通用错误码。错误消息、提示和审计都不带资料文本与秘密；通过注册表的示例与样例测试核对 CLI、核心和 Schema 一致。

### 15.5 展示约定（D156）

`display.mask_secrets` 默认关闭。下表说明每类命令在开启后的输出。相同清单见 `clairmap config set --help`。

| 输出行为 | CLI 命令 |
|---|---|
| 可遮挡，可用 --reveal 查看原值 | `mention list`、`mention show`、`password list`、`rule test` |
| 只遮挡 | `batch list`、`batch show`、`doc list`、`doc provenance`、`doc show`、`import`、`note add`、`rule show`、`search text` |
| 按原值交付资料内容的入口 | `doc locate`、`doc reparse`、`entity alias-add`、`entity alias-remove`、`entity cannot-link`、`entity confirm`、`entity create`、`entity list`、`entity merge`、`entity reject`、`entity select-mention`、`entity selection`、`entity show`、`entity split`、`entity stats`、`extract run`、`finding decide`、`finding export`、`finding list`、`finding marks`、`finding run`、`finding show`、`finding stats`、`graph neighbors`、`graph summary`、`import`（只有 `registered_loss` 里受影响的人工登记实体名与资料名；其余见“只遮挡”）、`note history`、`note show`、`parse run`、`password add`、`pipeline retry`、`pipeline run`、`qa ask`、`qa cite`、`qa show`、`relation list`、`relation show`、`search filter`、`search project-text`、`search query` |

遮挡时，`rule show` 只给结构化元数据，`search text` 省略命中片段，导入、批次与随手记结果遮挡复制出的来源。其余命令的输出也不受此设置影响。资料文字作为不可信文本处理，CLI 安全转义，GUI 使用 SafeText。

### 15.6 核心读接缝（10b）

`graph::with_snapshot(&project_query, &global_query, |snapshot| …)` 将同一事务中的实体和关系查询放在一起。内部用完整 ID、`Position::default()` 开始，读取下一页以 `Page::next`（详情是同一返回值中的可选位置）接续，不转用终端的游标字符串。

- `resolve::entity_page(snapshot, &EntityFilter, &Position, limit)`、`entities_for_documents`（必填文档集合）返回 `Page<EntitySummary>`；`canonical_id(snapshot, id)` 返回可读的规范 ID；`entity_detail(snapshot, id, &Position, limit)` 返回详情与下一位置；`evidence_page` 返回定位页。
- `graph::relation_page(snapshot, &RelationFilter, &Position, limit)`、`incident_relations`（必填实体）、`relations_for_documents`（必填文档集合）返回 `Page<RelationSummary>`；`relation_detail(snapshot, id, &Position, limit)` 返回详情与下一位置。`IdentityPredicate` 限显式关系类型的本体身份属性。
- `EvidenceFilter` 接受完整文档 ID（最多 1000）、来源及 `TimeRange`（业务观测毫秒或入库 HLC）。调用方以 `snapshot.projection()` 了解这一批是否发现陈旧贡献，不直接读表。后续本地 MCP 照 MCP-004 返回原值、照 MCP-008 由入口审计，本段不接该适配器。

- 10b 删除或移出资料：在源库原事务写入资料墓碑后，调用 `graph::invalidate_removed_document(&mut Tx, document_id)`。从该快照起不交付依赖已删资料的旧摘要，后续维护消费待办。目标库以自己的密钥重新计算，不复制 D 行或源项目决定。

### 15.7 首次回填

没有任何提及的新库或升级库直接是已发布空图（`current`），未知 ID 返回 `NOT_FOUND`。存在尚未投影的提及才报告 `backfill_required`，此时列表和总览交付覆盖状态，未知详情和无法确认起点的邻域按第 15.3 节仅返回投影状态。使用者显式运行 `clairmap extract run --all`；界面应提供“回填实体与关系”入口，复用同一命令与进度，实作由界面线负责。读取不装配规则集，改核对发布写路径保存的指纹证明与当前规则配置版本。旧版图无证明时先显示待更新；运行普通 `extract run` 即可校验并补记证明，不必重抽取相同输入。浏览列表和详情不启动长任务；新文档正常抽取后自动更新。手工 `extract run` 即使无抽取待办也可续消费图待办，按 D155 区分抽取完成和投影完成。CLI 另报发布、失败、待办计数；当规则换版使待办总量未知时，不显示为零。`extract run --stale` 重抽旧指纹文档；规则版本尚混合时不报全库 `current`。

规则换版期间，浏览继续展示仍有可核对资料和解析代次的上次完整发布，覆盖状态为 `pending`，并附 `graph.previous_rules` 提示。新一轮规则抽取提交后，在图谱发布前保留上一版图中仍有活资料支撑的条目，已改动的证据位置标为不可用。跨文件关系按两端资料各自的上次完整发布计算，只重抽了一端也照样保留，编号与人工决定不变；资料真正删除、转为历史或重新解析时照常撤下。问答和原文定位只核对当前发布。

投影状态的 `pending` 计尚待处理的资料，`failed` 另计失败资料。回填扫描完成、没有可消费的待办且有失败资料时，状态为 `failed`，`pending` 为 0。查询继续交付可核对的图谱，覆盖仍不完整。用 `pipeline failures --segment graph` 查看原因，用 `pipeline retry --segment graph` 登记重试。

### 15.8 图谱邻域、总览与度数

度数、邻域和总览在读快照内核对资料可见性，沿用 `entity stats` 与默认 `relation list` 的活跃证据口径。仅历史资料退出活跃统计，真删除后的证据与依赖该证据的旧摘要按第 15.6 节遮断。独立的活支持经核实后仍可计入。

- **邻域**。`graph neighbors` 缺省一跳，接受 1 或 2；起点传入 1 至 50 个完整实体 ID。可用已并入 ID，解析成规范 ID 后去重。起点必须是有已核实活证据的候选或确认实体。无效 ID 返回 `USAGE`；缺失、驳回或退役的起点在完整投影中返回 `NOT_FOUND`，投影未完成且无法确认起点时返回 `ok=true` 和顶层 `projection`，省略 `data`。`--max-nodes` 含起点，缺省 500，允许 1 至 5000；少于规范起点数返回 `USAGE`。
- 展开沿关系的任一方向，返回边仍保留本体方向。`--type` 和 `--state` 筛边，缺省只用活跃候选与确认关系。先按规范 ID 排起点，再广度优先，每步按聚合边代表 ID 选择新节点。返回节点按访问次序，边按代表 ID 排序，含所有已返回节点之间符合筛选的聚合边，字段与关系列表相同（含 `base_edge_count`）。
- `nodes` 给 `id`、`type`、`category`、`label`、`state`、`degree` 和 `remaining_neighbors`。这里的度数计符合本次边筛选的全部相连聚合边，包含边另一端未出现在结果中的情况。`remaining_neighbors` 按未列出的不同规范邻居计数，平行边只贡献一个邻居。到达指定深度的边界节点也返回此计数。`truncated` 在节点上限挡住了指定深度内的节点时为真；边界本来就处于展开深度之外的邻居由余数表示。
- **实体列表与详情的度数**。新响应中的 `degree` 按默认活跃候选与确认的相连聚合边计数，与列表的文档、类别、类型、状态筛选无关；退役或驳回实体的度数为 0。投影未完成时，度数只计本次核实的边，须结合 `projection` 解读。字段在 v1 契约中可选，以兼容旧响应。
- **凭据的关联端点**。`entity list --include-related` 的 `related.hosts` 和 `related.accounts` 中，端点有唯一规范值时带 `normalized`。有系统作用域的账号沿用 `用户名@系统标识`，待定作用域沿用 `?doc:<文档 ID>#用户名`。显示时按不可信文本处理。
- **总览**。`graph summary` 与 `entity stats` 共用活跃证据校验和实体计数规则。默认计有已核实活证据的候选及确认规范实体；边按关系列表的规则聚合，一组计一条，基础边重复只增加证据与 `base_edge_count`。端点须是活跃候选或确认实体。`--state candidate` / `confirmed` 分别筛实体自身和基础边的状态；`rejected` 页的统计为空。显式 `--doc` 可用完整文档 ID 或前缀，实体计数要求该文档提供活支持，边计数要求该文档提供活边证据。
- 总览在同一个快照内按两条键集分别分页核对实体和边，首页即可给出两类统计。`by_category` 与 `by_type` 报同批节点的两种统计，`by_relation` 按 `from_category`、关系 `type`、`to_category` 报本批聚合边数。对称关系仍按规范 ID 排列端点。首页两类核对后各自最多计入 50 个结果。续页两类各自的计数由 `--limit` 控制，缺省 50，正整数，上限 1000。页可能为空但有 `next_cursor`。全项目或筛选范围内的统计从首页沿同一游标链逐页按键求和；任一页的 `projection` 未完成即表示覆盖仍不完整。游标用项目 ID 密钥作 HMAC 认证，绑定命令、项目、文档、状态和快照代次，并沿用 15.3 节的错误约定。
- 无筛选首页在后台统计已覆盖当前图谱时，同时给出可选的 `total_entities`、`total_relations`。两项按上述证据口径预计算，旧项目由流水线图谱段分批补齐，补齐期间该段带 `summary_pending`。有新资料时，图谱段先出它的实体、关系与风险，别的段都没有待办了才数总量；上次数到过 4,096 项以上的项目，还要等资料停 5 秒没有变动。证据或图谱变化后省略旧总量，CLI 另给提示 `graph.totals_pending`；数过但数不出来时给 `graph.totals_unavailable`，分组统计继续走原游标。只读查询不补建摘要。
- **工作预算**。项目打开、首次初始化和版本检查完成后才开始 15 秒读取期限，项目与全局 SQL 都受同一期限约束。读侧核对发布时的规则输入证明。分页查询预留末尾 200 毫秒以便交付，能推进时以 `pending` / `budget_exceeded` 以及续读游标返回已核实条目。邻域与单个度数中的邻接最多核对 50,000 条基础行，一次邻接保留的标签最多 16 MiB，邻域节点和边的编码内容合计最多 16 MiB。邻域超出工作预算、单条度数无法在预算内核实或详情超时时返回可重试的 `CONFLICT`。节点上限截断走正常结果，和工作预算耗尽相互独立。

## 16. 检索命令（SCH-001、SCH-002、PRJ-010；ADR-0044、ADR-0048）

> **D156、D157（用户 2026-12-09）：**`search text` 不提供 `--reveal`（遮挡模式下片段照第 16.2 节省略，要看原文就关掉遮挡模式）；跨项目检索仍记 `search_all` 全局审计，但不再逐项目做披露审计。检索词照常用位置参数输入，`--stdin` 留给脚本，不做无回显的交互读入，帮助里也不劝用户改用 `--stdin`。本章其余写到 `--reveal` 或无回显输入的地方都以本条为准。

本节是 M1 切片 10a 的命令规范。支持单项目查询、索引状态与维护，以及显式跨项目检索（PRJ-010）。术语、可见性、排序与索引更新见 ADR-0044；遮挡与检索词输入按 D156、D157 执行。10b 的结构化查询与过滤全文另见第 16.6 节。

### 16.1 命令

| 命令 | 副作用 | 位置参数与选项 | 输出类型 | 审计动作 |
|---|---|---|---|---|
| `search text [<关键词>]` | 单项目查询只读；`--all-projects` 写审计 | 位置 `query`；`--stdin`、`--project`、`--all-projects`、`--doc`、`--limit`、`--mask` | `cli.search-text` | 全局范围：全局链 `search_all` |
| `search index-status` | 只读 | `--project` | `cli.search-index-status` | — |
| `search index-run` | 写入（长操作） | `--project`、`--retry-failed`、`--rebuild`、`--budget-secs <数>` | `cli.search-index-run` | `search_index`（项目链） |

- 对应参数类型 `cli.search-text-params`、`cli.search-index-status-params`、`cli.search-index-run-params`。接受既有全局输出选项（含 `--json`）。核心注册定义是唯一来源；仅 `all_projects=true` 走条件写入与审计。全局检索只允许本机 CLI 与界面（PRJ-010：M1 CLI、M3 界面的跨项目开关）发起，不向 MCP、问答工具或远程入口开放。
- 缺省搜当前项目；`--project` 覆盖。`--all-projects` 才选全局，与 `--project`、`--doc` 互斥，不更改当前项目。`--doc` 只接受第 14.1 节的文档 ID 或前缀；歧义仅给合法候选 ID。`--limit` 缺省 50、范围 1–200，**是整条命令的总命中数**，全局不是每项目 K。可加 `--mask`；不提供 `--reveal`（D156）。
- 通常以位置参数提供关键词；脚本可改用 `--stdin` 从非终端流读 UTF-8 首行（到 LF 或 EOF，去一个分隔用 LF/CRLF）。两种入口互斥；都没提供时报 `USAGE`，提示位置参数用法，不启动交互读取。保留其它首尾空格；最多 1,024 字节且 256 Unicode 标量（分隔符不计），拒绝空／纯空白、NUL、查询内 CR/LF、超限和非法编码。输入错误不得回显词值。

```text
clairmap search text 密码
clairmap search text "spring.datasource.password" --all-projects
clairmap search text --stdin < keywords.txt
```

### 16.2 `search text`

- 连续字面匹配，ASCII 大小写不敏感，不跨字段；标点和空格有意义，`*`、`AND` 等不作语法。不提供总命中数、相关度或游标。
- CLI 人读输出标出每条命中的类型，包括“随手记原文”和“解析后正文”。`--json` 沿用命中类型代码。
- `search text --doc` 返回 `more=true` 时，CLI 人读输出说明每次最多返回 200 处。可用 `clairmap doc show <文档> --content` 按块读，或换更具体的词。该次检索开启遮挡时，提示在 `doc show` 命令中加 `--mask`。
- `cli.search-text`：`scope`（`project` / `all_projects`）、`hits`、`projects`（逐项目状态）、`not_visited_projects`（有读取权限但本次尚未尝试的项目数）、`truncated`（命中工作预算），可选 `more`（已核实还有可见且不同的命中为真，所需范围已知没有额外命中为假，否则省略）。`projects` 与 `not_visited_projects` 不混计。每项项目状态含 `project_id`、`state`、可用时的索引状态与实际 `masked`、必要时 `reason` 为 `locked`、`cannot_open`、`integrity` 或 `mask_unavailable`，不含底层错误。`state` 区分 `searched`、`unbuilt`、`building`、`lagging`、`incompatible`、`unavailable`（含打开失败、损坏、忙、已消失）、`budget`（已访问但没做完所需工作）。若同时有多项原因，至少保留预算与索引覆盖标志，不以某一状态隐藏其他缺口。在首次授权范围内已删除的项目可标不可用，重新核验已失去读取授权的项目不再输出其标识或结果。全局范围只列有资格读的注册项目，不泄露未授权项目。`searched` 不表示所有原始文件都已经解析；指定文档没有有效 IR 时给固定提示，文件名、来源与笔记仍可命中。
- 每条命中：`project_id`、`document_id`、`kind`（`body` / `file_name` / `source` / `note_text`）、`field`（受控枚举标正文值、配置键、已存文件名、成员路径、来源说明、下载地址、引用页地址或原笔记）、`masked` 与有类型的定位。正文采用解析代和块序，可补安全的页/行/单元格数字；出处采用代表 `provenance_id`；容器的 IR 专有成员路径采用容器文档、代和块序；笔记采用代表 `note_id/version_id`。未遮挡方可给原 `locator`、`excerpt {text,start,end,cut_before,cut_after}` 与 `match {start,end}`（原字段的 UTF-8 字节左闭右开，笔记窗口的偏移仍相对整条原笔记）；最多 320 标量且含完整命中。不重复返回同一可见去重单位。遮挡只出安全 ID、受控类别和数字定位，不给可含秘密的名字/来源/locator、字符长度或匹配偏移；不回显不可信的项目名称。资料字符串的 Schema 标 `x-untrusted: true`，文字输出经 `safe_display`。
- 检索不提供 `--reveal`，也不做逐项目披露审计。遮挡时省略片段；配置读取或权限核验失败不得自动回退到默认明文。单项目读不加审计；全局始终记全局链，见 log-events.md 第 3 节。

### 16.3 全局预算与合并（PRJ-010）

- 从授权的 `active/archived` 数据范围开始，按项目 ID 稳定次序分批枚举；不打开不可读项目。不长持所有项目的连接/快照；普通查询走不触发补建或迁移的只读打开，按独立项目快照读得结果；在释放数据前重新核对项目读取资格，资格不明即不释放。候选按 `(项目内名次, 项目 ID)` 升序归并；只留全局最优 K（加可见性确认所需的一条），后到项目也能以较好的项目内名次入选。已经有 K 条时，处理完本项目仍可能进入全局前 K 的名次以及必要的下一条，即可停扫其余位置，不必统计全库。最后的可见性复核失败不无限补位，以缺口报告。各库快照时点可能不同。
- 初始工程预算：每命令最多尝试打开 256 个库、最多检查 20,000 条候选、最多解码/回查 32 MiB，以上额度都为整次共享；保留的结果不超过 K + 1 与输出总上限 1 MiB，状态列表也受项目上限约束。查询工作软预算约 2 秒（包括逐库调度；从运行时与项目库打开之后起算，首次运行的初始化与迁移不占），收尾审计必须执行，不是该软预算到了就跳过；开库和锁等待还按可用余量及 DB 忙限，I/O、审计与不可中断步骤不承诺墙钟硬限；NFR-002 按实测校正。遇上限停止扩大范围，`not_visited_projects`、逐项目缺口与 `truncated` 显式返回，不再以每项目重新计时。拒绝因上限跳过项目却报完整；需要时可改为单项目查或先运行补建。无自动全局补建命令。
- 全局检索先在全局链提交 `search_all` 的 begin，再逐库查询（不持全局写事务）；同一操作的 done 提交成功才释放结果与状态。全局失败但仍有可用状态或结果时，按下表返回有 `data` 的 `PARTIAL`；无法枚举授权范围或无法提交审计时不给数据，不能用 `PARTIAL` 包含原文。遮挡值与查询值均不进入审计，`project_id` 是允许展示的数据作用域标识。

### 16.4 `search index-status` 与 `search index-run`

- `cli.search-index-status`：`state=unbuilt|building|ready|incompatible`、可选 `index_version`、当前 epoch 登记的目标 `pending`（含运行中）与 `failed`，可按通道计数；`ready` 仅表示初扫结束，不能据此忽略失败、待处理或资料未解析。状态/普通查询不隐式补建或迁移，旧库安全读版本后报 `unbuilt`，不把缺表当正常空搜索。新建或补建含活元数据、笔记和已发布 IR，不启动 worker。
- `search index-run`（单项目，允许归档）：缺省补建或续跑；`--rebuild` 换索引 epoch（同版已有未完成的初扫就续本轮），`--retry-failed` 只重排当前失败目标，两者互斥；新格式不兼容须重建。`--budget-secs` 缺省 30，范围 1–300，项目预约、打开数据库及开始审计后起算消费预算，批间检查并提交续建进度。单批完成后让出，打开库和单批的不可中断步骤可能使总耗时超过预算。`cli.search-index-run`：`op_id`、`mode`、`indexed`、`empty`、`superseded`、`failed`、`remaining`、`index`，必要时 `budget_reached` 或 `interrupted`。`indexed` 计已发布的非空索引目标，不计窗口；大目标可分批处理，尚未发布时仍在 `remaining` 中。遇预算或优雅中断可重跑，按第 3 节的长操作约定收尾。不得并发维护同一项目；与归档状态改变及删除互斥，详见 ADR-0044 D142。自动运行是写命令的有限接续，失败只报固定提示、不撤已提交资料、不更改原命令的成功退出。
- **修订（D174、D176，ADR-0052）**：索引是流水线的一段。初扫（原“补建”）、当前 epoch 的待办与格式不兼容时的重建都由后台推进完成（界面在项目打开期间，CLI 的 `import` 等缺省跑到追平，`pipeline run` 任何时候），用户不需要手动补建；失败的目标等 `pipeline retry --segment index` 或 `search index-run --retry-failed`。`search index-run` 保留为诊断与脚本入口，参数与语义不变。普通搜索与 `search index-status` 仍不隐式补建。索引目标补记失败原因（原因代码与固定说明，第 18.3 节），`cli.search-index-status` 增加可选的按原因计数。

### 16.5 错误码

| 情形 | 错误码 |
|---|---|
| 参数互斥、缺查询值、非法 UTF-8、空词、超限、非法 ID 或数字选项 | `USAGE`（2） |
| 找不到明确选择的项目或文档 | `NOT_FOUND`（3） |
| 单项目选择歧义、索引维护或生命周期冲突、数据库忙；单项目正文查询发现不兼容索引 | `CONFLICT`（4） |
| 调用入口无权选全局、项目生命周期策略拒绝 | `DENIED`（5） |
| 单项目密钥、库或权威来源的完整性问题（非正常待索引） | `INTEGRITY`（6） |
| 全局已完成收尾审计但读取、索引覆盖或预算有缺口（即使暂未取得任何命中）；显式索引维护有文档级失败 | `PARTIAL`（10），带已通过授权与审计的 `data` |
| 全局范围枚举或审计失败、I/O 或其它内部错误 | `INTERNAL`（1）或对应库错误，不给未获准数据 |

单项目尚未补建、索引未追平或工作预算耗尽时，可带有覆盖状态的部分/空结果；不是「资料无此词」。全局故障进入逐项目状态，不把打不开的项目算成无命中。错误使用固定类别，既不返回查询词也不返回数据库原始错误文本。

### 16.6 结构化查询及过滤全文（10b，ADR-0048 D159、D160）

本节描述 10b 第一段已登记的核心命令和 CLI；尚未开放 MCP 或问答工具。参数契约为 `cli.search-query-params` 与 `cli.search-filter-params`。新入口按 D156 返回原值，不提供 `--mask` / `--reveal`；旧 `search text` 仍照第 16.1–16.5 节。资料字符串用 `x-untrusted`。使用第 12.12 节及第 16.5 节的错误码。

| 命令 | 作用域／副作用 | 位置参数与选项 | 输出类型 | 审计动作 |
|---|---|---|---|---|
| `search query` | 项目／只读 | `--project`、`--doc`、`--entity-type`、`--state`、`--evidence-source`、`--attr <名=值>`（可重复）、`--normalized <规范值>`、`--observed-from` / `--observed-until` 或 `--evidence-hlc-from` / `--evidence-hlc-until`、`--limit`、`--cursor` | `cli.search-query` | —（可信本机调用；未来 MCP 记 `mcp_call`） |
| `search filter [<关键词>]` | 项目／只读；显式全局全文时条件写审计 | 位置 `query` 或 `--stdin`；`--project`、`--all-projects`、`--doc`、`--entity-type`（可重复）、`--entity-state`、`--kind file\|note`、`--category <类别 ID>`（ING-017 接通后）、`--file-type`（可重复）、`--source <资料来源>`、`--imported-from` / `--imported-until`、`--parse-state`（可重复）、`--limit`、`--cursor`（仅无词） | `cli.search-filter` | 条件 `search_all`（全局链；同第 16.3 节，不记筛选值） |

```text
clairmap search query --entity-type ip --normalized 192.0.2.17
clairmap search query --entity-type credential --attr credential_kind=password --evidence-source rule
clairmap search filter "示例主机" --entity-type ip --kind file --parse-state parsed
clairmap search filter "接入清单" --all-projects --file-type csv
clairmap search filter --source "测试资料" --imported-from 2026-12-01T00:00:00Z --imported-until 2027-01-01T00:00:00Z
```

#### `search query`

- 返回 `items: EntitySummary[]`、可选 `next_cursor`、`projection` 及可选 `gaps[]`。一条为一个规范实体，按完整规范 ID 稳定序。`--state candidate|confirmed|rejected` 复用 9b 的实体审阅状态，缺省为活跃候选或确认；无活支持的历史项不进查询。`--evidence-source rule|plugin|model|human` 指一条实际证据的来源，确认决定不把证据改成 `human`。`--doc` 接受文档 ID 或第 14 章前缀；进读接缝后用完整 ID。
- `--attr` 只支持显式实体类型上的已登记、实际有生产者的证据属性，等值，至多 8 项，不支持任意键、范围、正则或表达式；缺值不匹配。初版至少校验 `credential_kind` 等结构属性；过滤键的清单随接口 PR 按实际产物冻结，不假装实现全部本体词表。重复同键报 `USAGE`。`--normalized` 为已登记的非秘密确定性实体类型的**完整规范值**（初版至少 `ip`），按现行 `canon_v` 与经验证的成员/支持比较，不在命令层重造规范化逻辑；与 `--attr` 一起用也必须同一条当前证据成立。不会把一条支持的属性、另一条的来源/时间拼成命中。CLI 参数不新增口令/API 密钥入口；未支持的选择器报 `USAGE`，不返回传入的值。
- 观测时间参数成对，RFC3339 UTC（至毫秒）；证据入库参数为成对 `wall_ms:counter`（非负，范围同 `Hlc`），两组互斥。区间 `[from, until)`，下界须小于上界；无此可信时间不匹配。证据入库 HLC 不是导入时间。参数字符串只作共同传输形状，核心一次校验转换。`--limit` 缺省 50、范围 1–200；页可能为空却有下一页。游标走 9b 的失效规则，筛选值只参与域分隔的带密钥绑定，不能从游标读出或离线验证低熵选择器。投影非 `current` 时空页不表示无匹配。`gaps` 独立说明 `trusted_observation_provider_unavailable`（选了观测时间，当前版本没有可信观测生产者；仍可比较权威支持上已有的观测值）和 `work_budget_exhausted`（已核实部分可交付，按键集位置继续）。

#### `search filter`

- 有词使用第 16.2 节的连续字面匹配和篇章/字段定位，同文档满足筛选（**不是**必须命中同一块、同一字串或同一提及）。先由索引遍历候选，按同快照的资料/证据条件筛掉，才去重、算名次、计入 `--limit`。不能先取 200 条再在界面过滤。证据/资料缺口与索引覆盖分别报告。无词时至少给一项筛选，仅单项目，按安全文档 ID 键集返回 `documents` 与可选 `next_cursor`，不访问 FTS；有词不接受 `--cursor`，`more=true` 可按 10a 方式增加 limit 重跑。两者都不要求总数。`--stdin` 和位置词互斥，其输入约束同第 16.1 节；`--all-projects` 必须有词且不能带 `--doc` / `--project`，只开放可信 CLI／GUI，默认关闭。
- `--entity-type` 任何一个类型命中即可；`--entity-state candidate|confirmed|rejected` 也可单给。以同文档的活图支持关联。`--source` 是活出处的有效来源等值（ASCII 大小写折叠；使用既有互联网来源回退），不是证据来源；`--imported-*` 同成对 UTC 毫秒格式，在同一活出处上比较其追加时的 HLC 墙钟毫秒（不是原文件时间；迁入是目标项目的入库时间）。来源与日期共同限定同一活出处；若命中的是该出处字段，该条出处本身须通过筛选，不能借同文档的另一来历。`--file-type` 复用 `doc list --type` 的格式码与回退规则，不等于资料类别；`--kind` 同资料页缺省分类（首个有效出处决定 file/note）；`--parse-state pending|parsed|failed|unsupported|blocked|held|none` 同现有资料页。`--category` 使用 ING-017 权威分类 ID，`uncategorized` 仅当分类提供方确认为未分类；初版当 `--category` 提供方尚未接通时，核心对显式请求返回 `CONFLICT`（分类能力尚未启用），不默默忽略条件。
- `cli.search-filter`：`mode=text|documents`、`scope=project|all_projects`，按模式二选一 `hits`（按现有命中种类、字段、窗口，带统一定位）或 `documents`（项目/文档 ID 与有界资料摘要）；`projects`（逐项目的授权范围内状态，适用时含 `index`、`projection` 与资料提供方缺口）、`not_visited_projects`、`truncated`，全文可选 `more`，无词可选 `next_cursor`。全文 `limit` 同 10a（总 50、1–200），单项目沿用固定次序；全局沿用 10a 归并、预算和受权复核。对全局一次查询只记一组全局事件，收尾失败不交付数据。不把第 16.5 节中针对旧单项目全文索引的 `CONFLICT` 放宽为无命中；分类能力尚未接通时显式筛选同样为 `CONFLICT`。已知完整且无命中才显示“没有匹配”，不把 `more` 未知写成 false。`search text` 的既有显示模式与输出不改。GUI 发现新命令后使用此入口组合筛选；分类接通前 UI 不呈现其控件，不能仅凭预留的 `category` 参数判断提供方已存在（由 ING-017 的权威分类能力另行确认）。打开跨项目开关且有词时返回与单项目同字段的结果，不只给计数或截短证据。

#### 供界面与后续 MCP 使用的只读形状

- `cli.search-filter` 是按 `mode` 判别的联合：全文只有 `hits` 与可选 `more`，资料页只有 `documents` 与可选 `next_cursor`。文档摘要为 `project_id/document_id/kind/file_type/parse_state/provenance_id/imported_ms`，可带 `file_name/source`；种类和扩展名由首个活出处确定，返回的出处是首个符合来源和时间的活出处。`file_type` 为空表示无扩展名；筛选输入用 `-`。
- `projects[]` 以 `project_id/state/budget/category_available` 为基本信息，分别可带 `index/projection/reason/no_effective_ir/parse_tasks_incomplete`。无词不查索引，不给 `index`；未选图筛项不给 `projection`；`category_available=false` 不代表未分类。显式指定类别且无分类提供方时是 `CONFLICT`，不给假空列表。全文不指定单篇且已查项目解析任务时，用 `parse_tasks_incomplete` 单列失败、待处理等解析信号（含旧代，不等同于缺正文的文档数）；`more` 只描述已发布、通过复核的可搜索字段。
- 全文命中包含 `project_id/document_id/kind/field/location/excerpt/match`。`source-location` 按 `type=block|provenance|note` 判别，含项目、文档、资料修订、字段和原字段 UTF-8 `range`；块含 `generation/block_id` 和可选 `block_seq/locator`，出处含 `provenance_id/provenance_revision`，笔记含 `note_id/version_id`。新锚点使用现有记录的修订标识（`hlc {wall_ms,counter}`、`client_id`）；真正的资料生命周期戳与复活围栏随第二段落地，不能用本期事实修订声称可以防复活。旧 `cli.search-text` 与 9b `GraphEvidence` 契约不改。
- `doc locate` 使用 `cli.doc-locate-params` 和 `cli.doc-locate`（第 12.10 节）。用缓存的 9b 证据跳转时传原 `expect_generation/expect_block/expect_mention_hlc/expect_mention_by`；用新搜索锚点跳转时传相应字段、范围、代/版本及 `expect_epoch`（`wall_ms:counter:client_id`），出处同时传 `expect_provenance_hlc/expect_provenance_by`。旧代不可读、修订不符时不重找相近文字。`windows[].location/excerpt/ranges/range_truncated` 分别携锚点、上下文和完整字节区间；说明型字串在 CLI 仅安全转义。反查每页至多核对 8 条提及（`limit` 为 1–8，默认 8；空页也可能有 `next_cursor`）。图的覆盖状态独立于已核实的原文窗口。

### 16.7 `search project-text`

`search project-text <词> [--document <文档>] [--limit N] [--cursor <游标>]` 按 `document-v2` 排序，交付同一项目内已核对的原值窗口。多词、同义词和排序规则见第 17 节。每份资料最多八个窗口，`--limit` 和游标只在本次候选集内分页。

- CLI 人读输出按第 16.2 节标出每条命中的类型。同一资料的随手记原文和解析后正文可以各有一条命中。
- `cli.search-project-text` 保留 `truncated`、覆盖状态和可用的分页游标。可选的 `truncation_reasons` 可同时列出多个原因：`per_document_window_limit`（单份资料超出八个窗口）、`total_limit`（整次检索的候选、窗口或解码量上限）、`other`（例如超时或无法复核来源）。
- 单份资料超出窗口上限时，CLI 提示用 `clairmap search text <词> --doc <文档> --limit 200` 查看最多 200 处命中。更多内容可用 `clairmap doc show <文档> --content` 按块读，或换更具体的词。所查项目的生效设置开启遮挡时，提示在 `doc show` 命令中加 `--mask`。遇到总量上限时可用 `--document` 缩小项目全文检索的范围。
- 游标只接续已纳入排序的结果。如果扫描超时导致候选集不全，本次不签发新游标，可用原条件和原游标重试。

## 17. 项目问答（LLM-007、LLM-010，ADR-0050 D167）

全部是项目作用域命令，采用第 10.4 节的 `--project` 选择规则，执行时固定一次项目 ID。首段提供给可信本机 CLI 和 GUI。问答命令不作为模型工具、MCP 工具或本地 API 入口。核心和 CLI 在问答接通后通过注册表公布 `qa.*`。参数契约为 `cli.qa-<动作>-params`。另登记通用输出和流形状，由契约生成 Schema。

| CLI（规范名为 `qa.<动作>`） | 副作用 | 参数和约束 | 输出契约 |
|---|---|---|---|
| `qa create [--title <标题>]` | 写 | 缺省固定标题“新对话”。标题去首尾空白后须非空，至多 256 UTF-8 字节，拒绝控制字符和多行。允许重名，用 ID 区分 | `cli.qa-conversation` |
| `qa list [--limit N] [--cursor <游标>]` | 只读 | 本项目活会话按最近变动（HLC、ID）降序。默认 20，1–100 | `cli.qa-list`，会话摘要、可选下一页游标 |
| `qa show <会话ID> [--turn <轮ID> \| --limit N [--cursor <游标>]]` | 只读 | 单轮用于复核或对照。历史按创建 HLC、ID 取最近页（默认 20，1–100），适配层可在页内按正序呈现 | `cli.qa-show`，会话、轮列表、可选下一页游标 |
| `qa rename <会话ID> --title <标题>` | 写 | 与创建使用同一标题约束 | `cli.qa-conversation` |
| `qa delete <会话ID> [--yes]` | 破坏性 | 按第 4 节确认，GUI 由 Rust 弹框。存活轮存在时报冲突 | `cli.qa-delete`，会话 ID、`deleted` |
| `qa ask <会话ID> [--stdin \| --retry <轮ID>] [--config <名称>] [--about <类型:ID>]` | 写、长操作 | 新问题从 stdin 或交互输入。`--retry` 和新问题、`--about` 互斥。实体主题去向存疑时可在本次交互调用内确认（第 15.2 节）。缺省模型配置见下文 | `cli.qa-turn`，另有 `cli.qa-stream-event` |
| `qa cancel <轮ID>` | 写 | 请求停止当前项目中的对应轮。请求已登记、已登记过或已结束各有状态，可重复调用 | `cli.qa-cancel`，轮 ID、`state=requested\|already_requested\|finished` |
| `qa cite <轮ID> <引用ID>` | 只读 | 使用存下来的原锚点重新鉴权和定位，无任意路径或重搜项 | `cli.qa-citation`，`state=exact\|unavailable`，可用时给来源类型、对象 ID 和 `SourceLocation`，并返回可选的原文 `window` |

- 所有实体 ID 为核心生成的完整 ID。游标由核心验证并绑定项目、列表及会话。无效或跨作用域游标给 `USAGE`。会话摘要含项目、会话 ID、标题、创建与修改时间及轮数。会话与轮次列表不含已打墓碑或无权读取的记录。两种情况用相同的查找错误。
- `qa.ask` 的核心参数含 `conversation_id`、可选 `config`，并在 `question` 与 `retry_of` 中取其一。CLI 从非终端 stdin（`--stdin`，读至 EOF）或交互提示（无回显，结束本次输入时提交）传 UTF-8 问题。没有把问题交给 argv 的位置参数。GUI 在 `params.question` 提交，随即清空已发送的输入缓冲，不持久化到 WebView。问题至多 8 KiB UTF-8，空白或全不可见文本拒绝，入库和发送前去掉首尾空白。未经模型测试的本机或自托管配置给出 `llm.test_needed`，CLI 与 GUI 提醒先测，本轮仍可运行。可选 `about` 是同项目的资料、提及、实体、关系或可验证的原文锚点。CLI 可以传对象的完整 ID，GUI 的选区传 `SourceLocation`，通过有界活证据入口取正文。文档锚点可用 `doc_show` 读取当前正文。CLI 例：`clairmap qa ask <会话ID> --stdin --config <名称>`。新提问缺省用应用默认配置，重跑缺省沿用旧轮配置并核对修订（更换用 `--config` 显式指定）。没有自动重试旧轮或自动切换到别的提供方。
- 文档选区沿用 `about={"type":"source_location","location":{...}}`。其中 `location.type=block`，`project_id`、`document_id`、`doc_epoch`、`generation`、`block_id` 和 `field` 取自同一生效块的 `SourceLocation`。阅读器填 `range={"start":起点,"end":终点}`，是原字段从零开始的 UTF-8 字节半开区间，有效且至多 1024 字节。正文用 `field=text`。显示用的 `block_seq`、`locator` 可以省略。核心在开轮前按同项目权限、资料修订和解析代次复核块及区间，失效时报固定的重新选择提示。复核通过的原文只在选区范围内，标为不可信资料并签发本轮引用。选区和历史共用两秒准备上限与最多 8 KiB 的编码预算，内容走同一出机准入。
- 桌面根据 `llm.config-list` 显示配置名与实际去向。可选参数 `expected_model` 取自该列表，包含配置 ID、规范化端点 `base_url` 和是否显示应用当前默认配置的 `use_default`。桌面发送（含重试）须带上 ID 和端点，与拆分确认凭据核对同一份配置标识。显示名变化不影响核对。核心在登记轮次的写事务内核对，并在每次连接模型和写出请求之前分别复查。目标无法核实或已变更时按第 3 节返回 `qa.model_target_changed`，记下已核实的配置 ID 和拒绝原因。审计不记录题目原文和端点。其他适配层可以省略 `expected_model`。
- `cli.qa-turn` 含项目／会话／轮 ID、可选 `retry_of`、问题及关于锚点、状态（`running\|completed\|cancelled\|timed_out\|failed\|interrupted`），模型配置 ID 与显示名、模型和有效参数、模板版本、去向与是否已有出机尝试、安全原因类别、耗时和计数。只有成功完成才有 `answer`，其 `kind=answered\|insufficient\|limited`。`segments[]` 是按顺序的陈述，每条含纯文本及一个或多个引用 ID。证据不足的固定文案和缺口用独立的状态字段交给界面。`citations[]` 提供已校验的原锚点与当前可用状态。`queries[]` 是已完成的安全查询摘要（工具名、已允许呈现的查询条件、结果数与截断状态）。条件由项目库按会话授权读取，日志不含这些值。文本字段均按 `x-untrusted` 处理。历史可以保留已失效的陈述，定位经 `qa cite` 再次验证。
- `cli.qa-stream-event` 是按 `type` 区分的联合。公共字段 `project_id/conversation_id/turn_id/seq`。`started` 仅含 ID，`phase` 带固定阶段（等许可、查询、生成）和计数，`segment` 带一条已校验陈述及引用 ID，`finished` 在提交之后带终态、固定原因和计数。单条序列化事件至多 4 KiB。传播给 GUI 的是调用专属 IPC 通道。 核心入口为 `Engine::run_command_with_qa_stream("qa.ask", params, sink)`。它走普通注册表与入口检查，在调用线程按 `seq` 递增同步调用 `FnMut(QaStreamEvent)`，调用回调时不持有数据库事务。适配层应使用有界通道并尽快返回，丢弃事件不改变本轮终态。停止走 `qa.cancel` 或已配置的中断信号。每条 `segment` 发出前在新快照核对已提交的取消标记，读事务在调用回调前关闭。现有通用进度事件仍只有计数。通道只是预览。`run_command` 的终态回包或再查 `qa.show` 才是已保存结果。CLI 人读模式在首个有效事实段到来时显示预览提示，`--json` 保持一份终态信封。审计未成功时不发成功终态或完成内容。模型协议正常结束时，最后一个完整、合法的 JSON 帧可省略末尾换行。流异常中断时，残留行不可作为最后一帧。
- 选中范围：`about` 为资料或原文锚点时，本轮可引用的是所选资料连同它层层的子件（压缩包成员、邮件附件等，与 `entity list --descendants` 同一口径）；选中子件不带上它的容器和同级。提及、实体、关系类 `about` 与不带 `about` 不限范围。历史证据按同一范围过滤，含多个位置的只重发范围内的位置。引用了范围外原文的事实段整段不发布，记 `insufficient_evidence`。工具查找不受限：模型经全文工具查到的别处原文可以看到，不能引用。
- 超限裁剪：规划请求超过模型上下文时，从最早的轮次起略去历史证据，只影响规划的请求。作答另按完整历史重建，作答请求自己超限时才从最早的轮次起裁；裁掉的句柄作废，记 `context_truncated`；问题和证据都没发给过模型的轮次，它的来源不算本轮依赖。不带历史规划仍放不下时记 `budget_exceeded`，作答照常进行。
- 随本次调用返回、不写进会话历史的提示：`qa.citation_out_of_scope`（有段落因引用在范围外被去掉）；`qa.scope_insufficient`（限定了范围而证据不足，写明只看了选中的资料、要查别处请去掉“关于”）；`qa.history_retired`（最近的问答里因用到的资料已注销而整轮没带上的，写明几轮，只数本次复核到的、不是总数；重新解析、换读法等别的失效只记缺口，不说成注销）；`qa.history_trimmed`（作答时去掉了较早几轮、共几条历史证据，没带证据的轮不计，不带原文）；`qa.not_searched`（规划放不下且一次工具都没调过；给了它就不再给 `qa.scope_insufficient`）。前两条在 CLI 里另写明对应 `--about`。
- 答案阶段的 `{"type":"insufficient"}` 表示部分问题缺少证据，该帧只允许 `type`，不发布正文段或引用。旧式正文段里的常见查无证据表述也归为同一状态。展示使用可选的 `answer.label`。有事实段和具体缺口时显示 `limited` 及缺口原因。只有证据不足结论时显示 `insufficient`。没有缺口时省略标签。`kind=answered` 表示已提交事实段，保留给既有调用方。程序不会评定回答的完整性或与题意是否相符。全文索引未就绪、有待办或失败时才标 `index_incomplete`。图谱投影、未解析资料、不可用的原文来源、可信观测条件、工具异常、结果截断、历史截断和预算各有独立缺口。块、出处或笔记的精确定位不依赖图谱完整性。
- `qa cite` 的 `window` 在原锚点复核通过后于同一快照生成。窗口与 `doc locate` 使用相同的字节坐标和上下文。人读模式显示定位、原文和命中范围，JSON 添加该字段，历史仍只带锚点与可用状态。
- 单项目全文工具复用第 16 节的全文读实现，另登记无条件只读的 `search project-text <关键词> [--document <ID>] [--limit N] [--cursor <游标>]`。参数及结果分别为 `cli.search-project-text-params` 和 `cli.search-project-text`。命令接受第 10.4 节的项目选项，工具视图由核心注入固定项目。索引扫描只取活工作集。查询按 Unicode 空白拆词并去重，最多八个不同查询组。同义词组版本 `synonyms-v1` 含一组（口令、密码、password、passwd、pass、pwd）。组内任一词命中即可，各组必须在同一资料内全部命中，可以分布于不同块或字段。匹配按 ASCII 大小写折叠后的连续字面子串。`search text` 和 `search filter --text` 保留第 16 节中包含空格的精确短语语义。
- `document-v2` 对已核对候选按覆盖各组的最短区间排序。每个索引窗口内，每组取首次命中，相邻且可放入同一片段的命中合并。优先块序距离更小的，随后优先同字段的较短字节区间，再按命中块数降序和资料 ID 升序打破并列。每份资料先交付覆盖各组的窗口，辅助窗口在全部覆盖窗口之后按同一资料排序交付。每份资料最多八个窗口，每次排序至多纳入 96 个原文窗口，倒序检查至多 192 条索引候选。每页缺省 20 条，最多 50 条。直接命令的索引扫描受两秒软预算及 32 MiB 解码预算约束。计时从项目库打开、解锁、检查版本和准备查询后开始。超限时交付可用的已核对命中及截断和覆盖状态，交付前仍复核项目权限。若扫描超时导致候选集不全，本次不签发新游标，可用原游标重试。问答工具沿用 ADR-0050 第 2 节的单次调用期限（最长十秒，受整轮剩余预算约束）及取消检查，缺省四项，最多八项。命中配置键时，可同时给带独立锚点的同块原值，本机和自托管配置走第 10 节的原值策略。配置键与原值用相同的 `block_id`、不同的字段区分。模型可按原值窗口引用，或用 `doc_locate` 补读。轮次的 `model.retrieval` 存检索规则、同义词表和工具契约版本。
- `entity_list` 按实体大类或类型检索，返回活实体 ID、已核对的不同资料数、相连边数 `degree` 和有界资料 ID 列表。`document_count_exact=false` 时，资料数为已核对的下界。凭据、地址等值的复用先查此清单，再用 `entity_show` 或原文工具取逐份引用。认证游标只在签发的轮次和相同查询中可用。
- `doc_show` 视图读取同项目当前生效解析代，按块序由 `offset` 开始。每个记录的 `next_offset` 是下一块序号。每字段窗口至多 1024 字节，较长字段标明截断。配置块分别给键和值。它可用于从 `about` 的资料 ID 直接读取正文。
- 预算按不同用途计量。底层扫描按每次 512 行、256 KiB 和期限限制，元数据和数据库字段受这个限额保护。工具 `read_bytes` 每次最多 32 KiB、每轮最多 128 KiB，只按形成证据窗口的原文字段字节计，同一轮同一字段修订重叠的区间只计一次。没有形成窗口的失败调用结算零字节，调用次数和耗时仍正常记账。工具回包的信封与转义计入 `admitted_bytes`，每次最多 8 KiB，每轮最多 32 KiB。模型请求审计仍记录请求的实际总字节。每轮最多八次工具调用。
- 追问在开轮时按 RS4 复核最近至多八个已提交轮次的依赖，在独立的两秒准备上限和最多 8 KiB 的上下文预算内重新发出已引用的活原文窗口与当轮句柄。权限或资料修订变化后重新复核，存在失效依赖的历史轮退出上下文。复核针对该轮的全部依赖（选中范围以外的、读过没引用的和“关于”锚点都算），通过后才按本轮选中的范围收拢历史证据：范围外的不发给模型、不能引用，仍记为本轮的依赖。`context_truncated` 仅表示已有的候选历史未纳入。规划阶段上下文额度用尽归为 `budget_exceeded`。历史准备不占模型工具调用次数，内容仍走出机准入。已停止或失败的轮可以在原上下文边界重新生成，废弃尝试的查询结果不作为重跑的依赖。

错误和退出：

- `USAGE` 用于参数约束，`NOT_FOUND` 用于不可访问的项目、会话、轮或配置不存在（包含没有缺省配置），`DENIED` 用于归档写入、在线闸门与入口策略。同会话已有活轮、来源并发失效或原模板／配置修订不可重用为 `CONFLICT`。重试要重读原轮和它上下文里各轮的依赖；其中有资料已注销、或原轮“关于”的资料已注销时说明“这段对话里有一份资料已注销，这一轮不能重试。请重新问一遍。”（不带资料名，原来的回答保留，同一段对话可接着问），重新解析、换读法等其他来源变化仍报来源已变化。已知引用失效时 `qa cite` 返回 `state=unavailable` 和固定提示，不带原文。未知引用 ID 则为 `NOT_FOUND`。
- 服务调用、超时与预算用第 3 节的三个问答错误码。答出了有依据的有限陈述或证据不足是成功终态，返回范围及缺口。审计、完整性与数据库错误沿用 `INTERNAL`、`INTEGRITY` 或已有库忙映射。
- 已接受且终止状态已提交时，失败信封可带 `cli.qa-terminal`（项目、会话与轮 ID、固定状态与原因、计数），需授权后经 `qa show` 读取历史。取消属正常终态 `status=cancelled`。CLI 收到 Ctrl-C 或另一调用的停止请求并以取消收尾时退出 130，收到 SIGTERM 时退出 143。`qa cancel` 成功登记请求照常退出 0。未能审计收尾时按内部错误返回。说明和提示使用固定类别与文案，禁止回显问题、资料值、完整配置内容、工具参数及模型原始错误。

## 18. 后台流水线（PLT-019，ADR-0052 D174–D176）

导入之后对一个项目的派生处理合称流水线。本章规定统一推进与查询它的命令；各段的队列、状态、互斥与审计仍按各自的章节（解析第 12.7 节与 sandbox.md 第 12 节，抽取第 14.2 节，图谱第 15.7 节与 ADR-0045 D155，索引第 16.4 节与 ADR-0044 D142，模型第 12.9 节与 llm.md）。参数与输出契约为 `cli.pipeline-<动作>-params` 与 `cli.pipeline-<动作>`，字段级定义以 Schema 为准。

### 18.1 段

| 段 | 标识 | 单位 | 内容 |
|---|---|---|---|
| 解析 | `parse` | 资料 | 解析队列：识别、解析、展开容器、OCR |
| 抽取 | `extract` | 资料 | 抽取与 YARA 分类队列；ING-017 的规则分类与资料导航摘要随抽取提交一起维护 |
| 图谱 | `graph` | 资料 | 图谱投影的待办（ADR-0045 D155） |
| 风险 | `risk` | 资料 | 风险分析的待办：图谱发布、资料失效、ERS 决定登记的资料（findings.md 第 8 节；D184 加入） |
| 索引 | `index` | 索引目标 | 当前 epoch 的索引目标，含初扫与格式不兼容时的重建 |
| 模型 | `llm` | 模型任务 | 模型队列；只在第 18.4 节的条件满足时推进 |

段的顺序就是上表的顺序。下游只消费上游已提交的结果。归档项目只推进索引段，其余段为 `disabled`。风险段等待 `backfill_required`（升级后的首次风险分析）或 `rules_changed`（风险规则集指纹变了）时，由 `finding run --all` 或界面的按钮启动（第 19.5 节）。等待 `upstream_publication` 时，等相关资料发布或退役后由流水线继续。风险段的失败代码为 `input_unreadable`、`integrity`、`internal`、`relation_limit`（证据的平行关系超过读取上限）。

### 18.2 命令

| 命令 | 作用域 / 副作用 | 位置参数与选项 | 输出类型 | 审计动作 |
|---|---|---|---|---|
| `pipeline status` | 项目 / 只读 | `--project` | `cli.pipeline-status` | — |
| `pipeline run` | 项目 / 写入（长操作） | `--project`、`--segment`（可重复，缺省全部）、`--budget-secs <秒>`（缺省不限） | `cli.pipeline-run` | 各段自己的动作（`parse`、抽取长操作、`graph_project`、`search_index`、`llm_call` 等）；没有待办的段不记 |
| `pipeline failures` | 项目 / 只读 | `--project`、`--segment`（必填）、`--reason`（可重复）、`--limit`（缺省 50，1–500）、`--cursor` | `cli.pipeline-failures` | — |
| `pipeline retry` | 项目 / 写入 | `--project`、`--segment`（必填）、`--reason`（可重复）或 `--doc`（可重复）或 `--all`，三者选一 | `cli.pipeline-retry-result` | 各段自己的重新入队事件 |

```text
# 看各段进度
clairmap pipeline status
# 把当前项目跑到追平（Ctrl+C 在当前批结束后收尾，重跑接着做）
clairmap pipeline run
# 只推进索引，最多跑 10 分钟
clairmap pipeline run --segment index --budget-secs 600
# 看解析失败的资料与原因，再全部重试
clairmap pipeline failures --segment parse
clairmap pipeline retry --segment parse --all
```

- 命令组 `pipeline` 在核心 `commands/mod.rs` 的 `MODULES` 里登记一行；同一份定义驱动 CLI、MCP、界面（ARC-007）。`pipeline status` 与 `pipeline run` 进简要帮助的“常用命令”，`pipeline failures`、`pipeline retry` 只在完整帮助里（第 7 节）。

### 18.3 `pipeline status` 与 `pipeline failures`

- **旧版留下的项目库**：只读命令要按这一版的表结构查时，先照正常打开升级这一个项目（留备份、记审计、给出 `project.upgraded`），再重新只读打开来查；`doc list` 这类命令一直如此，流水线、发现、实体与关系、按条件检索、原文定位、笔记历史、问答历史也一样，MCP 相同。
  - 升级不了就停下，按第 4 节“打不开库”的几种说法分开报。备份留不下时主库与日志两个文件一个字节不动，旧版程序照常能打开；别的程序正在写时报 `CONFLICT`，说明稍后重试，只是开着、没在写的不耽误升级。只读打开来查的那些（流水线、发现、实体与关系、检索、原文定位、笔记历史、问答历史）碰上另一条命令正在升级，等它做完再答，版本一直没动的最多等 30 秒；`doc list` 这类自己打开项目库的和写命令照旧等几秒，等不到报 `CONFLICT`、稍后重试。升到一半被打断、再接着升的，会留两份备份，提示指最初那份完整的，不指文件名带 `-partial` 的那份。
  - 缺表、缺索引、有坏页、版本记录或身份缺了的旧库，在留备份、动文件之前就查出来（storage.md 第 6.2 节），报 `INTEGRITY`，不当成空库或新库。
  - 项目登记和项目层配置在全局库里。全局库也是旧版的，先照正常打开升级它再读登记，给出 `data.upgraded`；全局库比程序新、坏了、升不成时，同样照“打不开库”的说法报。
  - 全程只读、两个库都不升级的只有 `doctor`、`log query`、`log verify`：旧库上照样答得对。其余只读命令要看项目库的都先升级，登记新的只读命令时要写明属于哪一种，漏了测试不过。
  - 桌面打开项目时有单独的升级一步（gui.md 第 6.2 节），只读命令在桌面上不自己升级项目库：要新表结构的报 `CONFLICT`（`database.behind`），`search text`、`search index-status`、`doc facets` 直接查。

- **`cli.pipeline-status`**：整体的 `caught_up`（各段都没有可做的待办），以及每一段的：`segment`、`unit`、`total`、`done`、`running`、`pending`、`failed` 与按原因代码的 `failed_by_reason`、按条件的 `waiting`、可选的 `rate_per_min` 与 `eta_secs`、`state`。
  - `unfinished`（可选）：在排队或正在解析、抽取、整理图谱、算风险的资料数，与 `finding list` 的 `coverage.unfinished` 是同一个数，推进时只减不增；没有时省略。各段的待办不能相加：抽取段把分类也算在内，同一份资料会数两遍。沙箱用不了、解析不了的也算；删掉的资料还没清完时不算在内，另报 `cleaning`。归档项目都不给，归档时还没处理完的报 `archived_unfinished`。`pipeline run` 的回执只报各段的剩余，不带这个数。
  - `total` 是本段当前范围内的目标数（完成、进行中、待办、失败、等待之和），推进过程中随上游产出只增不减；`done` 只计当前代已完成的。
  - `waiting` 的条件包括 `awaiting_password`（等口令）、`held`（暂缓的长树）、`sandbox_unavailable`、`llm_disabled`（自动模型分析未开启）、`llm_unavailable`（没有可用的缺省配置，或类别为 `online`）、`llm_untested`（配置未通过 `llm test`）、`llm_paused`（模型队列已暂停）、`llm_stopped`（模型服务用不了，这一轮已停下，`count` 是还没做的份数；停在的那一份记失败，原因见 `pipeline failures`；一直写到测通或用户自己跑过为止，歇够了可以再推进时另带 `resumable`。这时 `caught_up` 可以为真，不表示都做完了）、`backfill_required`（升级后需要回填，D155，用户启动）、`rules_changed`（规则已变待重抽，用户启动）、`registered_entities`（还没补做文字识别，做了会让人工登记的实体失效，等用户逐份确认；这些资料不计入 `done`）、`registered_ocr_disabled` 与 `registered_ocr_unavailable`（同样的资料，但识别关着或没有可用的模型，眼下没有要确认的）。等待的项不计入失败。
  - `unpublished`（可选）：图谱最近一次没能更新的资料，不论原因，也不论以前发布过没有；抽取失败的不通知图谱，按抽取任务另查，`reason` 写 `extract_failed`。用户指定按表格读而大到读不完整、抽取被截断的也按放不下报，`reason` 写 `budget_exceeded`。`total` 是份数；`not_analyzed`（可选）是其中从没发布过、所以没有算风险的，`not_analyzed_by_cause` 把它按原因分开计数，加起来相等：`partial_parse`（只读了一部分）、`truncated_extraction`（抽取到了上限，或按设置的提及上限没有存全）、`extract_failed`（抽取失败，例如超时）、`value_too_frequent`（有一个值出现得太多，图谱放不下）、`too_large`（内容块或提及太多，图谱放不下）、`other`（别的原因，没有专门说法的都归到这里）；`documents` 里的这些资料另用 `not_analyzed` 写原因。放不下的细分原因在图谱拒收时就记下，查状态时只汇总；旧版登记的没有记过，算 `other`，升级后重抽一次才会记下。从没发布过、正在重新处理的不列，段里已有待办。`tables` 是其中指定按表格读而放不下的，`reprocessing`（可选）是其中解析或抽取任务还没做完的（不算进 `tables`，说明写“正在重新处理”，不写上一次的原因），`waiting_risk` 是与它们登记过相同风险输入（同一口令、账号等）或已经在等它们发布、风险也跟着停住的别的资料数，`documents` 至多列 20 份（`document_id`、`file_name`、`reason`，能改回来的带完整命令 `command`，每份拆多少行不在这里算，文本里指向 `doc show`，见第 12.2 节的 `over_limit.split`；不是指定读法造成的不给命令，只说明可能是新加的词典或规则让提及变多；原因不是 `budget_exceeded` 的指向 `pipeline failures`）。抽取失败的不使 `caught_up` 变假，也不算连累别的资料。归档的项目照样给这些说明，只是不带命令。`import` 的回执在遮挡时省略 `file_name`。`tables` 或 `reprocessing` 不为 0 时 `caught_up` 为假，图谱段与风险段没有别的活时是 `waiting`，不写已追平。`pipeline run`、`finding run` 与发现的 `coverage` 带同样的字段；此时 `finding run` 的 `caught_up` 为假，`coverage` 的风险状态不报 `current`。
  - `ocr_skipped`（可选）：现行结果里图片没有识别文字的资料（质量标记 `ocr_skipped`，识别关着或没有可用的模型时解析的）。`total` 是份数，`documents` 至多列 20 份，`command` 是补做的完整命令；上次补做没有成功的不会再带上，另用 `failed` 计数并给 `retry_command`。与 `unpublished` 分开计数：这些资料的正文照常算风险，结果不包括图里的内容。带这个字段的输出与 `unpublished` 相同，也不影响 `caught_up`。
  - `partly_read`（可选）：有的部分没读出来、其余照常交出来并算了风险的资料（质量标记 `partial_failure`，不含有截断或省略的，那些在 `unpublished` 里）。`total`、`documents` 同上，不算进没有算风险的份数，也不影响 `caught_up`。
  - `not_read`（可选）：没有读到内容的资料。`total` 是本来该读、没读成的份数，等于 `parse_failed`（解析失败）、`awaiting_password`（等口令，只列出了成员的压缩包也算）、`held`（暂缓）、`unreadable`（分卷压缩包，与本版只识别、不解密的整份加密文件：Office、PDF、KeePass、PGP；要先自己合并或解开再导入）之和；加密的旧版 Word（`.doc`）能交出宏代码，正文没有读，仍算在 `unreadable` 里，另用 `macros_only`（可选）计数，宏里的风险照常算，没有加密、只有宏的算读成；口令填错过的仍是等口令，直到填对或删掉。`unsupported` 是程序还不支持的格式，不算进 `total`；任务做完了却没有内容块（只有元数据或成员名）、又对不上别的说法的，都归到这里，例如认不出的二进制、认不出细类的 OLE。`documents` 至多列 20 份（`document_id`、`file_name`、`kind`），每种都列得到，`unlisted` 是还有几份没列，`command` 是看全部的命令。`nothing_read` 为真是项目里一份都没读成：压缩包与没有正文的邮件只装着别的文件，自己不算读成，看里面的；空文件、识别过没有字的图片、有正文的邮件算读成。以前读成过、这次没读成的不算，结果还是上一次的；正在排队、正在做的不算。带这个字段的输出与 `unpublished` 相同，不影响 `caught_up`。
  - 抽取段的 `rules_changed.count` 统计已抽取、仍使用旧规则且尚待用户启动重抽的资料，包含零命中资料。每份资料只计入一个状态。风险段的 `rules_changed.count` 是要随全部重算再算一遍的资料数，包含没有发现的资料；计数为 0 时要重算的都已有待办，由流水线继续，不必再启动。等上游和失败的不计入，各自另报。
  - 图谱段的 `rules_changed` 是抽取以后规则变了、没有可发布结果的资料数，等用户启动重抽。`upstream_publication` 是在等抽取或其他资料发布的资料数。
  - 项目有模型词表时，抽取时用上词表与没用上的结果都有效，照常发布、照常报风险。没用上的不算等待，只计入下面的 `reextract`。词条变了、撤销了，或规则变过，旧结果才算 `rules_changed`。
  - `reextract`（可选）：规则或模型词表在抽取之后变过、或没用上模型词表时，说明重抽可以改善什么。`rules_changed` 与抽取段的同名等待条件相同；`missing_model_terms` 是只差没用上词表的资料数，与 `extract status` 相同；`changed` 列出那些资料抽取以后变过的词典、规则包与规则（`id`，模型词表另有 `name`），程序自带的规则随升级变化时可省略，说明文字最多写前 3 个名称，再写“等 N 项”；`waiting_risk` 是风险在等这些资料重抽的资料数，图谱还有待办或失败时为 0；`dictionary_unreadable` 只在模型词表读不出来时为 `true`，这时重抽一定失败，说明改写先升级或整层撤销；`reextracting` 是按旧规则抽过、已经排队或正在重抽的资料数（只看抽取任务，排着的分类任务不算），它们不计入 `rules_changed`，做完以前仍算重抽这一步；`judgements_at_risk` 只在会被重抽碰到的资料里有旧版的模型判断、现在又没有能重判的模型时为 `true`，找到一份就算、不逐份核对。没有可改善的时省略。换版以后规则证明还没补齐时，规则变过的照样写出；只差没用上词表的，跑一次 `pipeline run` 补齐证明后再写。没有模型词表的项目只会有 `rules_changed`。`pipeline run` 的结果带同一字段。CLI 另给提示 `extract.reextract`（第 4 节）；重抽做完后不再出现。
  - `rate_per_min` 与 `eta_secs` 按本进程最近 5 分钟的完成数估算；没有样本（新开的进程、刚开始）时省略，不猜。模型段可用 LLM-009 已有的测速估算。
  - `state`：`running`（本进程或别的进程正在推进这一段）、`waiting_lock`（这一段的锁被别的进程占着，本进程没在推进）、`waiting`（只剩等待条件）、`queued`（有可做的待办且当前没有推进者）、`idle`（已追平）、`disabled`（归档只读，或模型段不适用）。界面的会话暂停由界面维护。模型队列的持久暂停用 `llm_paused` 表示。
  - `pipeline status` 与 `pipeline failures` 都只访问已有项目，尚未初始化时报告错误，目录保持原样。查询不触发补建、迁移或抽取。计数取自各模块的索引或维护着的计数，10 万份资料时热库上一次调用不超过 200 毫秒（NFR-002 的基准里定值）。旧项目的导航摘要尚未补齐时，抽取段另报 `summary_pending: true`。后台调度也用它识别可自动推进的工作，抽取任务数可以同时为零。 图谱段以 `xref_pending` 给待重算的锚点桶数，以 `xref_skipped` 分原因计数；旧项目补齐跨文件摘要，或旧版程序重算过关系要再算一次时，同时给 `xref_backfill: true` 和 `summary_pending: true`。全项目总量还没数完时，图谱段同样给 `summary_pending: true`，整体不算追平。只变更跨文件评分时，等待条件是 `rules_changed`，已有关系按旧规则显示；可用 `extract run --stale` 同意重算桶。
- **失败的记法**：每一段的失败项记“原因代码 + 固定措辞的中文说明”。原因代码是各段稳定的枚举（解析、抽取、模型沿用已有的失败原因与 `error_class`，图谱沿用 `grf_doc_projection.reason`，索引新增，至少区分 `source_unavailable`、`ir_unreadable`、`target_too_large`、`integrity`、`internal`）；说明由核心按代码取自固定文案表，不拼接资料内容、文件名、路径或底层错误文本（SEC-006、LOG-004）。数据库忙、锁等待不是失败，项留在待办里。
- **`cli.pipeline-failures`**：`items` 与可选 `next_cursor`。每项：`document_id`、首次出处的 `file_name`（可选，`x-untrusted`）、`segment`、`reason`（代码）、`reason_text`（固定说明）、`last_attempt_at`、`attempts`、`retryable`，重试没有用时另带 `next_step`（真能做的事与能照抄的命令：拆开、改回读法、调高上限、另建项目）；模型段另带 `job_id`，索引段另带通道。旧记录没有尝试时间或次数时省略对应字段。按最近一次尝试从新到旧，游标绑定项目与段。文本输出每行“文件名（经 `safe_display`）· 原因说明”，有 `next_step` 的下一行写“能做的”；有能重试的项时，末尾才建议 `clairmap pipeline retry --segment <段> --all`。

### 18.4 模型段的条件

- 同时满足才推进：配置键 `pipeline.llm_auto` 为真（应用层，缺省 `false`；项目层可以设为 `false` 关掉，应用层为 `false` 时项目层不能单独打开）；有缺省模型配置；配置类别为 `local` 或 `self-hosted`（`online` 按 LLM-002 不处理项目数据）；配置已通过 `llm test`。不满足时报对应的等待条件。
- 开启后，抽取提交时按 LLM-009 的缺省策略为新的或换了解析代的文档排模型任务；模型结果进提及层、出机闸门、落地校验与审计都按 llm.md 与 D116，不变。与项目问答共用模型调度，问答有活动轮时模型段让行（ADR-0050）。
- 模型段的暂停与恢复就是模型队列的暂停与恢复（`llm queue-pause`、`llm queue-resume`，持久）。

### 18.5 `pipeline run`

- **轮与批**：每一轮各段最多做一小批（约 1 秒或各段的条数上限，批内提交），所有段都没有可做的待办时结束。每一批先至少做一步，再看这约 1 秒用完没有；装规则、开库这些准备不算在内。机器再慢，一次运行也往前推，不会因为来不及而停在半路。只有和别的写入一直撞上、连着几批什么都写不下时才提前收尾。风险一批取的份数不随快慢变：不限时的前台运行每批 64 份；带预算或会让行的调用每批 8 份。装一次规则加算一批的时间可以超出 `--budget-secs`。一批里有一份做不了时，要对半拆到写成一批为止，这期间不看总预算；准备一次要十几秒的项目可能多跑几分钟，叫停照旧生效。带预算或让行的多段调用可先做元数据索引，再按其余段的顺序推进。同一引擎续跑时，从上一个已尝试批次的下一段恢复轮转。
- **预算与让行**：`--budget-secs` 缺省不限（跑到追平），从开头算完状态起算；预算再短、机器再忙，每次也让各段（模型段除外）至少做一小批再看预算，多跑几次总能做完，所以总用时大约是查状态的时间加预算，查状态用了 2 秒以上时结果带 `status_secs`；叫停与让行不等这一批。预算到了在批边界收尾，图谱与风险已经开始的一步照样做完。解析逐份检查总预算与让行；已经派发的任务在小批内收尾。索引与图谱在小事务之间检查。协作调用在独立只读快照装配抽取规则，等待期间继续调度其他段。抽取只采用通过当前输入版本核对的装配结果。适配层可经 `Engine` 给一个协作让行信号，每批之间检查，见到就在批边界收尾（结果 `yielded` 为真）；开头算状态时见到，就停在那里，一批也不做；收尾时不再重算状态，动过的段报做完最后一批时的数，没动过的段报开头的数，`caught_up` 为假，要准数另取 `pipeline status`。界面后台每次调用给约 30 秒预算。
- **锁**：每段沿用自己的长操作与项目生命周期保留；某段的锁被别的进程占着就跳过这一段，结果里这一段为 `waiting_lock`，不等待、不报错。全部段都被占时照常成功返回。
- **幂等与续跑**：只消费已登记的待办；重跑不重复处理已完成的工作。失败项不自动重试（各段原有的一次性重试除外），等 `pipeline retry`。
- **回填与重抽**：`backfill_required`、`rules_changed` 是等待条件，`pipeline run` 不自动开始它们；用户用 `extract run --all`、`extract run --stale`（或界面的一键“开始”）启动之后，产生的待办由 `pipeline run` 推进（ADR-0045 D155 不变）。导航摘要补齐属于可自动推进的派生维护，抽取段累计已提交的摘要到 `processed`。
- **审计**：每段沿用自己的长操作 begin / done（或 failure）与计数；`pipeline run` 不另设动作，注册表里声明各段动作的并集。没有待办的段不开长操作、不写审计；全部没有待办时不写库。
- **`cli.pipeline-run`**：`segments`（每段本次的处理数、失败数、剩余待办、状态）、`caught_up`、可选 `budget_reached`、`yielded`、`interrupted`、`status_secs`（开头和结尾算状态用的时间，整秒，舍去零头，不算在预算里；只在给了预算时有，不足 2 秒不写）。风险段的 `remaining` 与 `pipeline status` 的 `pending` 同口径，只计当前可推进的资料。文本输出每段一行摘要；停下时还有排着的，写明哪一段还有几份，并提示再运行一次；再跑也做不了的在该段给 `blocked`（`project_newer`、`classify_rules_too_large`），文本写明原因与该做什么，不提示重跑；有新失败时建议 `clairmap pipeline failures --segment <段>`，有等待条件时给对应建议（`password add`、`parse run --resume-held`、`doctor`、`extract run --all` 等）。
- **进度**：进度事件依次给出各段的阶段（`Parsing`、`Extracting`、图谱投影、风险分析、索引、`Analyzing`），只含计数；CLI 在 stderr 是终端且没有 `--quiet` 时刷新一行分阶段的进度。
- **Ctrl+C（CLI）**：第一次在当前批结束后收尾，记各段的 done（标被中断）并输出到目前的结果，退出码 130；第二次立即结束（崩溃路径，未收尾的长操作下次打开项目库时补记 `interrupted`）。重跑同一条命令接着做。
- 退出码：处理中有失败项不算命令失败（失败已记录、可重试），退出码 0；项目不存在、参数错误等按第 3 节。

### 18.6 `pipeline retry`

- 图谱段的 `partial_parse`、`truncated_extraction`、`budget_exceeded` 重来还是一样，`retryable` 为假，`--all` 不带它们。`budget_exceeded` 用 `--doc` 或 `--reason` 点名时照排，例如换过版本以后。
- 按各段原有的重试接口重新排队：解析同 `parse run --retry-failed`（按 `--doc` 时只重排这些资料最新一代的失败任务），抽取同 `extract run --retry-failed`，图谱重排未发布的投影，索引同 `search index-run --retry-failed`，模型重排失败的任务。只登记、不消费；之后由界面后台或 `pipeline run` 处理。
- 审计沿用各模块的重新入队事件（如解析的单事务 `parse` 事件 `detail = {requeued}`）。没有可重排的项照常成功、计数为 0。归档项目只允许 `--segment index`，其余段 `DENIED`。
- 输出 `cli.pipeline-retry-result`：`requeued`。

### 18.7 界面的后台推进

界面一侧的节奏、让行、暂停与关闭规则见 gui.md 第 6.16 节与 ADR-0052 D174 第 4 点。要点：只用本章的命令与已有命令，不为后台推进另登记进程内命令；空闲检查只调 `pipeline status`；前台的导入、记一条、重新解析、填口令只登记（`until = none` 或 `no_parse`），处理交给后台。

## 19. 风险发现（GRF-002、GRF-003、GRF-007、GRF-008、RPT-001、RPT-002、MCP-002，ADR-0053 D180–D188、D190）

发现的概念、九类判定口径、身份、生命周期、风险规则包与计算写在 [findings.md](findings.md)；本章规定命令。参数与输出契约为 `cli.finding-<动作>-params` 与 `cli.finding-<动作>`（`finding run` 的输出为 `cli.finding-run`，`finding decide` 为 `cli.finding-decide-result`，`finding export` 为 `cli.finding-export-result`），字段级定义以 Schema 为准。全部是需要状态的项目作用域命令，`--project` 不给时用当前项目。实现在 `crates/clairmap-core/src/commands/finding.rs` 与 `modules/rsk/`，文字渲染在 `crates/clairmap-cli/src/render_finding.rs`。命令已登记，界面按能力发现。

### 19.1 命令

| 命令 | 副作用 | 位置参数与选项（不含通用选项） | 输出类型 | 审计动作 |
|---|---|---|---|---|
| `finding list` | 读 | `--type <发现类型>`（可重复）、`--severity critical\|high\|medium\|low\|info`（可重复）、`--band high\|medium\|low`（可重复）、`--state new\|confirmed\|fixed\|recurred\|false-positive\|accepted\|gone`（可重复）、`--doc <文档 ID>`、`--entity <实体 ID>`、`--rule <规则>`、`--model-only`、`--examples include\|exclude\|only`（缺省 `include`）、`--include-gone`、`--sort severity\|score\|recent`、`--limit`、`--cursor` | `cli.finding-list` | — |
| `finding stats` | 读 | `--doc <文档 ID>`、`--entity <实体 ID>`、`--include-gone` | `cli.finding-stats` | — |
| `finding show <发现 ID>` | 读 | `id` 必填；`--limit`、`--cursor`（证据分页） | `cli.finding-show` | — |
| `finding marks` | 读 | `--entity <实体 ID>`（可重复）或 `--doc <文档 ID>`（可重复），二者选一，至多 500 个 | `cli.finding-marks` | — |
| `finding decide <发现 ID…>` | 写 | `id` 1 至 1000 个；`--as confirmed\|fixed\|false-positive\|accepted\|reopen` 必填；`--reason <原因代码>`（`fixed`、`false-positive`、`accepted` 必填）；`--note <备注>`（至多 1 KiB）；`--until <日期>`（只与 `accepted` 一起） | `cli.finding-decide-result` | `finding_decision` |
| `finding export` | 写 | `--out <文件>` 必填；`--format csv\|json`（缺省 `csv`）；`--rows finding\|evidence`（缺省 `finding`）；`--without-values`；实体筛选去向存疑时可在本次交互调用内确认（第 15.2 节）；与 `finding list` 相同的筛选（不含 `--limit`、`--cursor`、`--sort`） | `cli.finding-export-result` | `export` |
| `finding run` | 写（长操作） | 可选其一：`--all`、`--stale`、`--retry-failed`；`--budget-secs <秒>`（缺省不限） | `cli.finding-run` | `risk_analyze` |

```text
# 列出严重与高的发现
clairmap finding list --severity critical --severity high
# 看某份资料牵涉的发现
clairmap finding list --doc doc_0123456789abcdef0123456789abcdef
# 查看一条发现的证据与处置建议
clairmap finding show fnd_0123456789abcdef0123456789abcdef
# 标为已处置（已更换口令）
clairmap finding decide fnd_0123456789abcdef0123456789abcdef --as fixed --reason rotated
# 导出发现清单（含原值）
clairmap finding export --out findings.csv
# 风险规则更新之后，按新规则全部重算
clairmap finding run --all
```

- 命令组 `finding` 在核心 `commands/mod.rs` 的 `MODULES` 里登记一行。`finding list`、`finding show` 进简要帮助的“常用命令”，其余只在完整帮助里。
- 可重复的筛选同一项内取并集、不同项之间取交集，与第 15.1 节相同。`--type` 取 findings.md 第 2 节的九个代码。
- `--examples`（D190）：`include` 照常列出只有示例值支撑的发现（`example_only` 为真，只出现在明文凭据暴露与口令哈希暴露两类，findings.md 第 5.0 节），`exclude` 不列，`only` 只列它们。`finding export` 继承这一筛选，缺省同样是 `include`。

### 19.2 读命令

- **`cli.finding-list`**：`items` 与可选 `next_cursor`、`coverage`。每项：`id`（规范发现 ID）、`type`、`subkind`、`title`（固定模板，只含计数）、`severity`、`score`、`confidence`、`band`、`state`、可选 `disposition`（处置与原因代码）、`subject`（锚点种类，实体时带实体 ID、类型与原值标签，资料时带文档 ID 与首次出处的文件名）、`evidence_count`、`document_count`、`impact_count`、`first_seen`、`last_seen`、`model_only`、`example_only`（布尔，缺省假；为真表示只有示例值支撑，严重度带降级因子 `example_value`，D190）、`stale`、可选 `new_evidence_since_decision`。缺省不含 `gone`；排序缺省按严重度、评分、ID 倒序。
- **`coverage`**：图谱的投影状态（`current`、`pending`、`backfill_required`、`failed`，同第 15.3 节）、风险段的状态（`current`、`pending`、`backfill_required`、`rules_changed`）、当前可推进的资料数 `pending_documents`、按旧规则计算的发现数。等待上游发布时另报 `waiting_upstream`，口径与风险段的 `upstream_publication` 相同。旧结果还没按现在的风险规则重算完时另报 `rules_changed`，其中 `recalculating` 为真表示要重算的都已有待办，不必再启动，`documents` 是还没有待办、要用户启动重算的资料数，与风险段的 `rules_changed.count` 相同；它不受 `pending` 影响。分析失败、等重试的待办数另报 `failed`。抽取规则变过、要先重抽的资料数另报 `reextract_first`，口径与 `pipeline status` 的 `reextract.rules_changed` 相同：不为空时先 `extract run --stale` 再 `pipeline run`，这些资料先算风险一份也不会做，文本与界面都只说这一步；已经排队或正在重抽的份数报 `reextracting`，做完以前说法不变。有资料在等、抽取与图谱都没有待办了、而其中有失败的，另报 `upstream_failed`（`extract`、`graph` 各几份，分类失败不算）：和它们有关联的不会自己好，文本与界面写明是哪一段、去哪里看。`pending_documents` 为 0 而跨资料的发现还可以接着算时，`shared_pending` 为真。这几个字段没有这种情况时都省略，归档项目什么都不能做，也都不给，只在覆盖里报 `archived`，文本写明已归档、不给命令；`finding run` 的结果带同样的 `reextract_first`、`reextracting`、`upstream_failed` 与 `shared_pending`；归档项目不能重算也不能重试，两个字段都不给。没用上模型词表不影响 `coverage`，CLI 另给提示 `extract.reextract`（第 4 节），`finding run`、`finding export` 相同。还没处理完的资料数另报 `unfinished`，与 `pipeline status` 的同名字段是同一个数：在排队或正在解析、抽取、整理图谱、算风险的，一份只数一次，没有时省略；其中因为沙箱用不了、解析不了的另报 `unfinished_sandbox`；删掉的资料还排着待办、没清完时不算在内，另报 `cleaning`；归档项目这几样都不给；等口令、暂缓和失败的不在内，它们不会自己做完，另按 `not_read` 等字段说明。这几样有一样，风险段的状态就不报 `current`。等口令、失败、不支持这些没读成的不影响风险段的状态：能不能下结论看下面的 `caveats`，不看 `risk`。没有追平时列表照常返回已算出的发现，不声称完整；界面据此提示。
- **`caveats`**（在 `coverage`、`cli.finding-export-result` 与 `cli.finding-run` 里）：结果现在还不能当成结论的缘由，有几样列几样，按下表的先后；核心只判断一次，命令行、回执与界面都照它说。空的清单、有内容的清单与导出都一样。**一样都没有，才写“没有发现”。**

  | 次序 | `caveats` 的取值 | 写什么 |
  |---|---|---|
  | 1 | `unfinished` | 还有 N 份资料没处理完，现在还不能下结论。后面几行有什么都不能把它挤掉 |
  | 2 | `cleaning` | 删掉的资料还在清理，结果可能还会变。它们不算进 N |
  | 3 | `sandbox_unavailable` | 沙箱用不了，其中几份暂不能解析；不叫人去跑 `pipeline run`。暂停只有界面知道，由界面加一句 |
  | 4 | `reextract`、`rules_changed`、`backfill_required`、`blocked`、`failed`、`behind` 至多一样 | 现在该做的那一步，按这个先后取一样；`behind` 是风险没算完、而前面都没有说到的 |
  | 5 | `nothing_read` 或 `partly_read` | 一份都没读成，说不上有没有发现；或有资料没读成、没读全或还不支持，结果不全。后一样前四行都没有、又没有发现时，前面加“读到的资料里没有发现；”；清单与导出可能带着筛选，加“读到的资料里没有匹配的风险发现；”（界面写“没有符合条件的发现”），带没带都对 |
  | 6 | 空 | 没有发现（不带“读到的资料里”） |

  归档项目不给 `unfinished`、`cleaning`，也不给步骤；归档时没算完的只列 `archived`（没读成的照列），写“归档时还没处理完，结果不全”，`pipeline status` 另以 `archived_unfinished` 为真表示。
- **游标**按排序键加 ID 的位置续读，用项目 ID 密钥作 HMAC 认证，绑定项目、命令与筛选，**不绑定代次**：后台在推进时翻页不报 `CONFLICT`，页与页之间可能因为新的计算出现少量重复或遗漏；要一致的快照用 `finding export`。分页缺省 50、上限 1000。
- **`cli.finding-stats`**：按类型、严重度、档位、显示状态的计数；按原因的排除计数（findings.md 第 5.0 节）；`coverage`。全部取自风险模块维护的计数，不扫描证据。
- **`cli.finding-show`**：`finding`（列表项的全部字段，加上严重度的基础值与调整因子、置信度的先验与主要信号、评分的因子与来源、处置建议、风险规则集指纹）；`impact`（规范实体 ID、类型、标签、角色、是否客户资产，非客户资产单列）；`evidence` 一页（角色、引用种类、文档 ID、可用时的块 ID 与区间、隐藏原因与块种类、来源、档位、首次出现、`retired` / `unavailable`；不复制原文窗口，跳转原文用 `doc locate`）；`decisions`（处置历史：操作 ID、处置、原因代码、备注、到期日、客户端与时间）；`related`（同一主体的其他发现）；可选 `requested_id`（请求的是被合并的基础发现 ID 时）与 `next_cursor`。
- `finding show` 的 CLI 人读输出在处置历史中显示已有的原因代码和期限。
- **`cli.finding-marks`**：每个请求的 ID 一项：最高严重度、按严重度的计数（不含 `gone`、`false_positive`）。未知 ID 返回空计数，不报错。
- 原值按 D156 显示，不提供 `--mask`、`--reveal`。CLI 列表为排版把超过 48 个字符的值截短并标“…”，`finding show` 给完整值。来自资料的文字（值、文件名、外部引用目标、账号名）在 Schema 里标 `x-untrusted`，文本输出经 `safe_display`。
- 读命令固定只读，不记审计；归档项目可浏览；不推进风险流水线、回填或迁移（物理迁移尚未应用时返回 `CONFLICT`，同第 15.4 节）。
- 命令行与桌面的发现清单和详情在文件名后显示“共 N 处”。位置没有核全时也列出已知的单处资料，处数显示“至少 N 处”。`clairmap doc show <资料编号> --places` 列出导入时的位置，包含容器链。`--place-offset` 跳过已经看过的位置，每页最多 1000 处。MCP 沿用既有文件名字段。

### 19.3 `finding decide`

- 每个 ID 解析到当时的规范发现，决定挂在请求所指的基础发现 ID 上（findings.md 第 4 节）；全部校验通过才写入，同一事务里写操作日志（`rsk_decision`）、更新显示状态并记审计。批量里任一 ID 不存在时整批 `NOT_FOUND`，不部分写入。
- `--as reopen` 清除处置，回到计算出的状态。处置与原因的组合按 findings.md 第 6.2 节校验，不合法为 `USAGE`。
- 接受风险的 `--until YYYY-MM-DD` 以操作系统的本地日期为准。期限当天整天有效，到本地次日零点才到期。过去的日期返回 `USAGE`。
- 不是破坏性命令（保留历史），不接受 `--yes`、不弹确认。归档项目 `DENIED`。
- 输出 `cli.finding-decide-result`：每个 ID 的 `operation_id`、规范发现 ID、处置后的显示状态；不回显备注。
- 标“已从资料里删掉”时，回执提醒同一份内容在导入时还有哪些位置。决定照常记录，导入位置仅用于核对。
- 审计 `finding_decision`：项目链，`target` 为发现 ID（批量时为项目 ID），`detail = {op, disposition, reason, count, operation_ids}`，不记备注。

### 19.4 `finding export`

- 只写 `--out` 指定的文件，不写标准输出；目标已存在即拒绝（`CONFLICT`），与 `key export` 相同；直接写目标文件（以新建方式打开），失败时删掉写了一半的文件；不在系统临时目录写任何东西。目标所在的目录不可写为 `USAGE`。
- 内容按同一个读快照生成，与筛选条件一致。`--rows evidence` 每处证据一行（文档 ID、首次出处的文件名、块的定位、隐藏原因），给清理资料的人用。
- 两种行粒度都导出 `disposition`（最新人工处置代码）、`until`（接受风险的期限）和 `acceptance_expired`（是否已到期）。CSV 在原有列之后按此顺序追加，JSON 添加同名字段。没有处置或期限时，相应的 CSV 单元格为空，JSON 省略相应字段。接受风险到期后仍导出原处置和期限。
- 证据行的 `unavailable` 与原有的 `evidence.unavailable` 一致。证据位置不可用时，CSV 的 `block_id`、`span_start` 和 `span_end` 留空，`hidden` 仍表示原隐藏原因。导出保留原证据引用用于追溯。
- 两种行粒度均追加 `place_count` 和 `places`，原列顺序和行数沿用原规则。发现行汇集涉及的资料，证据行只列该证据资料。CSV 把每处写在同一单元格中的独立一行，JSON 用字符串数组。位置是导入时记录的路径，容器与成员用“ › ”连接。
- `place_count` 是完整处数。CSV 的 `places` 最多 32767 个 UTF-16 代码单元、253 个换行，JSON 最多列出 10000 处。超过时末行或末项给出余下处数和查看命令。CSV 路径清理后同名时用序号区分。
- 截断证据的发现仅在仍有效且已存资料份数与记录吻合时视为核全。出处回溯达到工作量上限时保留直接核到的位置。清单、详情、两种粒度的每条受影响的导出行和处置回执均提示位置没有核全，建议在同一项目用 `clairmap search text --stdin` 按原值搜索；`place_count` 在 CSV 留空、在 JSON 为 `null`。
- `--doc` 按证据或主体所在的文档选择发现。与 `--rows evidence` 一起使用时，CSV 和 JSON 都只写证据引用属于指定文档的行。`evidence_count` 和 `document_count` 分别统计整条发现的证据数和涉及的文档数。
- 缺省含原值（RPT-001、D156）；`--without-values` 不导出值这一列（不是遮挡成星号），结果的 `with_values` 为假（ADR-0053 RK5）。
- CSV 的单元格以 `=`、`+`、`-`、`@`、制表符或回车开头时加前缀 `'`，防止在表格软件里被当成公式执行；JSON 原样输出，资料文字字段在 Schema 里标 `x-untrusted`。
- 输出 `cli.finding-export-result`：条数、格式、行粒度、`with_values`、风险算到哪了 `risk` 、还没处理完的资料数 `unfinished` 与 `unfinished_sandbox`、`cleaning`、`caveats`（都同 `coverage`），导出 0 条时据此写明是哪一种；有资料没算风险或图片没识别时带 `unpublished`、`ocr_skipped`、`partly_read`、`not_read`（第 18.3 节）；不回显路径。
- 审计 `export`（RPT-002）：项目链，`detail = {scope: "findings", format, rows, items, with_values, filters}`，`filters` 只有筛选项的代码与个数，不记路径、文件名与值。归档项目可以导出。
- MCP 不开放这条命令（MCP 的导出由 MCP 那条线按 MCP-003 的允许根目录另定）。

### 19.5 `finding run`

- 无模式选项时推进增量待办；首次回填和风险规则变更仍由用户显式启动。
- `--all`：按全部资料重算（升级后的首次风险分析、诊断）；`--stale`：只重算按旧风险规则集指纹算出的发现（findings.md 第 7.4 节）；`--retry-failed`：重排风险段失败的资料。三者都只登记待办并在本次调用里推进风险段，直到追平或预算用完；没做完的由界面后台或 `pipeline run` 接着做。
- 回填与规则变更后的重算不会自动开始：`pipeline status` 的风险段报等待条件 `backfill_required`、`rules_changed`，用户用这条命令或界面的按钮启动（D155）。两种都用 `--all`：`--stale` 只重算还在的旧发现，够不着已消失的发现和没有发现的资料，做完后 `rules_changed` 仍在。能算的资料都按现在的规则算过，`rules_changed` 就消失，经重抽或普通增量算到的也算；中途停下（中断、预算用完、让行）时仍在；等上游的几份由 `waiting_upstream` 报告，失败的几份由失败数报告，发布或用 `--retry-failed` 重试以后按同一版规则算，不必再跑 `--all`。
- Ctrl+C、预算、让行与第 18.5 节相同；被中断时退出码 130，结果的 `interrupted` 为真。
- 输出 `cli.finding-run`：处理的资料数、新增 / 变化 / 消失的发现数、当前可推进的资料数 `pending`、失败数、是否追平。等待上游发布时另报 `waiting_upstream`，旧结果还没按现在的规则重算完时另报 `rules_changed`（与 `coverage` 同一结构），还有资料没处理完时另报 `unfinished` 与 `unfinished_sandbox`，删掉的资料还没清完时另报 `cleaning`，都与 `coverage` 同一口径；`caveats` 也一样；这三种情况下 `caught_up` 为假。
- 审计 `risk_analyze`：项目链长操作，begin / done 各一条，`detail = {mode, documents, findings_new, findings_changed, findings_gone, pending}`，失败只记固定 `error_class`；没有待办时不开长操作、不记审计。归档项目 `DENIED`。

### 19.6 MCP

- MCP-002 的 `get_findings` 是 `finding.list` 的显式工具名；`finding.show`、`finding.stats`、`finding.marks` 按第 1 节派生（`finding_show` 等）。返回原值（MCP-004），资料文字标不可信（MCP-006），每次调用由入口记 `mcp_call`（MCP-008）。
- `finding decide`、`finding export`、`finding run` 不派生 MCP 工具，等 MCP 那条线按写入口的规则另定。

### 19.7 错误码

| 情形 | 错误码（退出码） |
|---|---|
| 参数缺失、枚举非法、坏游标、处置与原因不配、`--until` 不与 `accepted` 一起、`--entity` 与 `--doc` 同时给 | `USAGE`（2） |
| 发现 ID 格式正确但不存在（含批量里的任一个） | `NOT_FOUND`（3） |
| 导出目标已存在；写事务繁忙；物理迁移尚未应用 | `CONFLICT`（4） |
| 归档项目的处置与重算 | `DENIED`（5） |
| 签名的处置操作或证据校验失败 | `INTEGRITY`（6） |
| 审计无法持久化、其他数据库或程序故障 | `INTERNAL`（1） |

不新增通用错误码。错误消息、提示与审计都不带值、文件名、路径与备注。
