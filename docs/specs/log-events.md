# 日志与审计事件规范 v1（初稿）

> 对应需求：LOG-001–LOG-008、MCP-008、RPT-002、SEC-006。Schema：`log.audit-event`；日志命令的 `cli.log-query-*`、`cli.log-verify-*`。
> 决策：ADR-0027（存储约定）、ADR-0028（审计的唯一写入口与链式存储）、ADR-0033 第 3、4 节（`log query`、检查点签名与 `log verify`）。M1 切片 1b 起，第 2–7 节的格式是最终格式：哈希链从第一条事件起就按它写，事后补不回来。

## 1. 四类记录

| 类别 | 内容 | 位置 | 要求 |
|---|---|---|---|
| 审计日志 | 谁、何时、经哪个入口、做了什么、结果如何 | 项目库（项目内操作）、全局库（项目增删、密钥、配置） | 只追加、哈希链、不可关闭（LOG-001–LOG-003） |
| 运行日志 | 程序运行状态、错误、性能 | 数据目录下的日志文件 | 统一脱敏层，禁止明文内容与凭据；级别可调（LOG-004） |
| 处理记录 | 每个文件各阶段的状态、版本、耗时、错误、沙箱等级 | 项目库的 `job_attempt`（sandbox.md 第 13 节）：导入、解析、抽取与分类（切片 8）的每次尝试，阶段由所属任务的种类给出 | 任一文件可查完整处理链（LOG-005、SBX-004） |
| 模型与出机记录 | 模型、参数、模板版本、输入哈希、输出、出机内容 | 项目库（加密） | 每次模型调用都有记录（LOG-006） |

## 2. 审计事件字段

| 字段 | 说明 |
|---|---|
| `schema_version` | 事件格式版本，目前为 1 |
| `id` | UUIDv7 |
| `seq` | 本条链内的序号，从 1 开始，连续不跳号 |
| `time` | RFC 3339 UTC 时间，固定毫秒三位，以 `Z` 结尾，如 `2026-11-29T08:00:00.000Z` |
| `client_id` | 产生事件的客户端 |
| `project_id` | 所属项目；全局事件为空（省略） |
| `via` | 入口：`cli`、`gui`、`mcp`、`watch`、`plugin`、`sync`、`api` |
| `action` | 动作（第 3 节） |
| `outcome` | `success`、`failure`、`denied` |
| `target` | 操作对象的 ID（文档、实体、规则、对端设备等），不写名称或内容；只允许字母、数字与 `. _ - :`，最长 128 |
| `detail` | 动作相关的补充信息，只能是计数、ID、枚举、哈希等不含明文的值；没有时省略（第 5 节） |
| `prev_hash` | 上一条事件的 `hash`；链上第一条为 64 个 `0` |
| `hash` | 本条事件的哈希（第 4 节） |

字段级定义以 `schemas/log.audit-event.v1.schema.json` 为准。

## 3. 动作目录

| 动作 | 说明 |
|---|---|
| `import`、`note_add`、`note_edit` | 导入批次、随手记的新增与编辑。**`import`** 是长操作（第 6 节），一个批次的一次运行在项目链记两条事件，`target` = 批次 ID：`phase = begin` 的 `detail` 是 `{op_id, phase, resumed, roots, recursive, on_duplicate}`（`resumed` 表示续导，`roots` 是给定的导入根的**个数**，`on_duplicate` 是 `append` 或 `remind`）；`phase = done` 的 `detail` 是 `{op_id, phase, files_seen, imported, duplicate, skipped, failed, dirs_skipped, bytes_new, bytes_dup, repaired}`（全是计数），有重新登记的资料时另有 `restored`（份数，是 `duplicate` 的一部分，ingest.md 第 8.3 节）；中途失败是 `phase = failed`、结果 `failure`，`detail.error_class` 是写死的短标识：`storage_full`（磁盘写满）、`db_busy`（数据库忙：5 分钟总期限内重试仍等不到写锁，ingest.md 第 8.2 节）、`storage_io`（对象存储自己的读写错误，连续 64 个条目失败升级为致命时也是它）、`integrity`（对象存储或库的完整性问题）、`project_gone`（项目目录或 `project.key` 不见了）、`state_changed`（续导时批次状态已被另一个进程改变）、`project_archived`（登记长操作之后的状态复核发现项目已被并发归档，此时全局链另有一条 `denied`）、`interrupted`（进程被杀或断电，下次打开项目库时由启动恢复补记）、`dropped`（没有收尾就离开作用域）等。**互斥拒绝**：同一批次正在另一个进程里运行时，被拒的这次尝试记一条 `failure`，`error_class = op_conflict`，没有登记也没有开始（第 6 节）。**被拒的导入**记在**全局链**：`outcome = denied`，`target` = 项目 ID，`error_class` ∈ `project_archived`（项目已归档，PRJ-006）、`own_data`（导入根在本机自己的数据目录或密钥目录之内）；项目里有存活的导入时，`project_archive` 与 `project_delete` 被拒，在全局链记 `outcome = failure`、`error_class = import_running`。**`note_add`** 是单事务事件（不是长操作），`target` = 笔记 ID，`detail = {created_document, duplicate, bytes}`：`created_document` 表示内容是新的（创建了文档），`duplicate` 表示内容在本次之前已存在（两者互为相反），`bytes` 是正文的字节数；内容对应的资料以前注销过或只剩历史版本、这次重新登记的另有 `restored = true`；`on_duplicate = remind` 命中已有笔记时 `target` 是那条已有笔记，命中的内容只作为文件导入过（没有笔记可指）时 `target` 是一个预先生成而没有入库的 UUIDv7。文件名、路径、来源、URL、笔记正文**不进** `detail` 与 `target`（第 5 节）；`note_edit` 见本节的 10b 审计约定 |
| `parse` | 解析：长操作（第 6 节），`target` 为项目 ID，`detail` 见 sandbox.md 第 14.5 节（含最低等级与来源层、预计与实际等级、缺失项、网络是否依赖过滤平台）；逐文件细节在处理记录中。消费运行之前的重新入队（`parse run --retry-failed`、`unsupported` 的自动重排、`parse run --resume-held`、`doc reparse` 的代次加一，sandbox.md 第 12.8 节）是单事务的 `parse` 事件：成功记 `success`，`detail = {requeued}`（重新入队的个数）；`doc reparse` 在最新一代仍在排队或运行时被拒，记一条 `failure`（`error_class = op_conflict`），没有新建一代。消费运行的 done 事件（sandbox.md 第 14.5 节）另有 `held`（本次暂缓的任务数）与 `children_published`（本次展开并发布为文档的子文件数，`expand` 批次在同一事务里收尾）；begin 事件的 `trigger` 另有 `password`、`resume` |
| `ocr_cache_clear` | 清空项目的 OCR 缓存（`parse clear-cache`，ADR-0038 D86 第 4 点，切片 7）：单事务事件，写在项目链，`target` 是项目 ID，`detail = {removed}`（删掉的缓存项数；缓存本来是空的为 0）。没有文档 ID、图片键与识别出的文字 |
| `extract` | 抽取：长操作（第 6 节），`target` 为项目 ID，写在项目链，同一项目同时只有一个（互斥）；逐文件细节在处理记录中（抽取的尝试 `parser_id` 记 `clairmap.rules`、`parser_version` 记引擎版本）。begin 的 `detail = {op_id, phase, trigger, scope}`（`trigger` 是 `manual` 或 `auto`，`scope` 是 `queued`、`document`、`all`、`stale` 或 `retry_failed`）。done 的 `detail = {op_id, phase, trigger, documents, done, failed, timeout, truncated, settled, mentions_new, mentions_updated, mentions_retired, suppressed, tags_new, tags_retired, remaining, interrupted, ruleset, canon_v, type_<类型代码>…}`，全是计数、布尔、枚举与规则集指纹（`ruleset` 是 64 位小写十六进制）：`documents` 是本次认领的文档数，`settled` 是已结束的文档数，`remaining` 是收尾时队列里还排着的抽取任务数（分类阶段被中断时另加还排着的分类任务数），`interrupted` 是本次有没有被中断，`type_<类型代码>` 是运行结束后项目里生效的提及按类型的计数（只写非零项，如 `type_ip`、`type_credential`；切片 8b 起另有 `classify_documents`、`classify_done`、`classify_failed`、`classify_skipped_size`、`classify_engine_available`）。另记非零 `storage_dropped`（已接受而未落库）和 `candidates_rejected`（规则长度门槛、校验或规范化拒绝），计数不混用。中途失败是 `phase = failed`、结果 `failure`，`detail.error_class` 见第 6.1 节；被中断时同样以 `failure` 收尾（`error_class = interrupted`），detail 另带截至中止时的计数。同一项目已有存活的抽取运行时，被拒的尝试记一条 `failure`（`error_class = op_conflict`），没有登记也没有开始；库由更新的程序写入而拒绝运行时不登记长操作、不记事件（`doctor` 报 `EXTRACT_META_NEWER`）。驱动解析的命令之后自动接续的抽取是另一个长操作（`trigger = auto`），队列里没有抽取任务时没有。**不含任何匹配到的值、规则的样例文本或文档内容**（LOG-004） |
| `llm_call` | 模型调用（LOG-006、LLM-002，ADR-0041 D111、D112）：每次调用都记。`detail` 的公共部分：`config`（配置名，只允许 ASCII 字母、数字与 `._-`）、`kind`（去向：`local`、`self_hosted`、`online`；审计的枚举值只用小写字母、数字与下划线，命令与 JSON 里写作 `self-hosted`）、`status`（`ok`、`invalid_output`、`error`、`cancelled`）、`address_class`（这次连接复核出的地址类别：`loopback`、`private`、`public`；被闸门拦下、没有连接时没有）。`llm test` 每次请求的开始与收尾各记一条，写在**全局链**，`target` 是配置 ID，另有 `probe` 标明调用的用途。进行中的请求因中断取消时以 `failure` 收尾，`status = cancelled`，`error_class = interrupted`；任务队列的调用写在**项目链**，`target` 是项目 ID，另有 `job_id`（任务 ID）、`chunk`（块号，从 0 起）、`prompt_tokens`、`output_tokens`（服务报了才有）。队列的调用**先提交这条事件，同一事务里写调用的终态与候选**：事件写不进去，候选也不落库。闸门拒绝记 `denied`（没有连接）；连上之后的失败事件结果仍是 `success`、`status = error`，错误类别只记在项目库的调用记录里（`llm_call.error_class`，llm.md 第 4 节）。写回发现任务不再拥有该块或解析代已失效时，记 `status = cancelled`，不保存响应正文或候选，也不推进分块进度。没有 Base URL、地址、提示词、模型输出与 API Key |
| `llm_config_change` | 模型配置的变更（LLM-001，ADR-0041 D107–D109）：写在全局链，`target` 是配置 ID；`detail = {op, config, kind}`，`op` ∈ `add`（另有 `replaced`、`has_api_key` 两个标志）、`default`、`remove`、`tier`（`llm test` 写回档位，另有 `tier`）、`test`（测试收尾，未指定或建议新档位）。测试中断单独记 `op = test`、`outcome = failure`、`error_class = interrupted`，另有已完成探针数 `completed` 和当时的总数 `total`。没有 API Key 与 Base URL |
| `llm_queue_change` | 模型任务队列（LLM-009，ADR-0041 D111）：写在项目链，`target` 是项目 ID；`detail.op` ∈ `enqueue`（另有 `jobs`、`skipped` 计数）、`run`（消费运行：互斥的长操作，结束时另有 `jobs`、`calls`、`failed` 计数）、`pause`、`resume`、`cancel`（另有 `jobs`）、`service`（后台处理因模型服务用不了停下，或又测通了；另有 `state`：`stopped`、`answering`）。没有文档名与内容 |
| `doc_classify` | `doc classify` 在项目链记录涉及的资料数、改动维度、改动前后的类别 ID 和敏感级别，以及已改动标签的项目内 ID 列表 `tag_ids`。入口见 `via`。一批资料有多种旧值或新值时，对应字段记 `mixed`。导入和随手记的类别与标签 ID 随 `import` 与 `note_add` 记录。标签文字留在加密的业务数据里。 |
| `mcp_call` | 全局链上的 MCP 工具调用（MCP-008）。`detail` 含 `call_id`、本机配置名 `caller`、注册工具 `tool`、参数字段数 `argument_fields`、参数 JSON 字节数 `argument_bytes`、`stage`、`return_level` 和结构化返回的 UTF-8 字节数 `return_bytes`。拒绝与失败按固定错误类别记账，未注册的工具名记为 `unregistered`。本机审计提交后才交付结果，执行同步写入前另记 `accepted`。 |
| `reveal` | 显式披露（SEC-012、ADR-0045 D153），仅覆盖 D156 保留显式披露的那几条命令：单事务，写在被读取的项目链，`target` 项目 ID，成功 `detail={items}`。单项目显式请求即进入审计写分支，无解遮项也记 `items=0`；按实际解遮的顶层条目计。归档允许这条审计，不给业务写权限；重验/审计失败不释放相应数据。没有查询词、过滤值、文本、游标或偏移。 |
| `mask_mode_change` | 开启或关闭遮挡模式（SEC-012）：`detail = {key, enabled}`，`enabled` 是切换后的状态（`config unset` 回到缺省的关闭时为 `false`）；没有切换（值没变）不记。项目层的遮挡设置（只能收紧）也记这个动作，`target` 是项目 ID，`enabled` 是项目层操作后的值（command-api.md 第 11.5 节） |
| `export` | 导出：范围、格式、是否含明文（RPT-002）。发现清单的导出（`finding export`，ADR-0053 D185）写在项目链：`detail = {scope: "findings", format, rows, items, with_values}` 加 `filters`（只有筛选项的代码与个数）；不记路径、文件名与值 |
| `project_create`、`project_rename`、`project_archive`、`project_delete` | 项目生命周期。创建与删除分两阶段，各一条事件（ADR-0027 第 10 条、ADR-0028 第 4 条）：`detail.phase` 为 `begin`、`done` 或 `failed`，`failed` 的事件结果是 `failure` 并带 `detail.error_class`（如进程内失败的 `create_failed`、启动恢复回滚中断创建的 `interrupted`）；`detail.is_default` 区分默认项目与正式项目，全局链记 `begin` 与 `done`，项目链另记一条 `done`；项目删除完成时 `detail` 含 `objects`、`files`、`bytes` 三个计数，删除的第一阶段拒绝默认项目时事件结果是 `denied`（`error_class = "default_project_protected"`）；`project_archive` 的 `detail.state` 是 `archived` 或 `active`（归档与恢复归档共用这一个动作）；`project_rename` 的 `detail` 同 `project_edit` |
| `project_edit`、`project_promote` | 修改项目属性、默认项目转为正式项目（PRJ-001、PRJ-005）。`detail.fields` 是变化的属性个数，另有以变化的属性名为键、值为 `true` 的标志（`company_name`、`short_name`、`project_name`、`english_name`、`uscc`、`project_type`、`period_start`、`period_end`、`authorization`、`remark`、`aliases`、`tags`），转正时再加 `promoted = true`；**只有属性名，没有值**。归档的项目拒绝修改时事件结果是 `denied`（`error_class = "project_archived"`） |
| `project_use` | 切换本机的当前项目（PRJ-004）：`target` 是新的当前项目的 ID，没有 `detail`。写在全局链 |
| `project_export`、`project_import` | 项目导出包的导出与导入，`detail` 含保护方式（SEC-013） |
| `document_move` | 项目间移动、复制与续做（PRJ-007，ADR-0048 D164）；见本节的 10b 审计约定 |
| `config_change`、`rule_change`、`plugin_change` | 配置、规则、插件变更。`config_change` 的 `detail = {key}`：**只记键名，不记值**（值可能是路径或文件模式），没有变化的设置不记；`sandbox.min_level` 与数据库内存保护（D202）是例外，记 `old`、`new`（`detail = {key, old, new}`，没有显式设置时记 `unset`）。数据库内存保护不论用哪个命令名修改，都统一记 `performance.database_memory_protection` 和正向布尔值，历史事件保留原键和原值；直接编辑配置文件不产生此事件；修改遮挡模式（`display.mask_secrets`）记 `mask_mode_change` 而不是 `config_change`。全局文件的修改没有 `target`；项目层的修改（`project config-set` / `config-unset`，ARC-013）同样写在全局链，`target` 是项目 ID（command-api.md 第 11.5 节）。**`rule_change`**（切片 8）：规则包的导入与启停写在全局链、没有 `target`；**词典的项目层导入与删除写在项目链**（与写项目库同一个事务，`target` 是项目 ID），全局层的词典导入与删除写在全局链。导入规则包（`rule import`）的 `detail = {pack, rules, signed, enabled, replaced}`（`pack` 是包 ID，`rules` 是规则数，后三项是布尔：是否带有效签名、导入后是否启用、是否替换了旧版本；版本号只含标识字符时另带 `version`），启停（`rule enable` / `rule disable`）的 `detail = {pack, enabled, changed}`，目标是单条规则时另带 `rule`（规则 ID）；状态没有变化的启停也记。包 ID 与规则 ID 是规则包里的标识（只含小写字母、数字与 `. _ -`），不是名称；事件不带规则原文与样例文本。`dict import` / `dict remove`（切片 8）记同一个动作：导入的 `detail = {dict, kind, entries, scope, signed, replaced}`（`dict` 是词典 ID，`entries` 是词条数，`scope` 是 `global` 或 `project`，`signed` 与 `replaced` 是布尔：是否带有效签名、是否替换了旧版本；版本号只含标识字符时另带 `version`），删除的 `detail = {dict, scope, removed}`（`removed` 为假表示本来就没有或已删除；库里原来有这个词典时另带 `kind`，版本号只含标识字符时另带 `version`）。事件不带词典原文与词条（弱口令表的词条就是口令） |
| `key_export`、`key_import` | 主密钥导出与导入（SEC-014），写在全局链，`target` 是主密钥的 `key_id`；`detail` 见第 3.1 节 |
| `sync_pair`、`sync_member_change`、`sync_transfer`、`relay_forward` | 配对、成员变更、数据收发、中继转发（M4） |
| `member_mode_change` | 只写成员与完整成员之间的切换（SYN-010） |
| `destroy_request`、`destroy_confirm`、`destroy_decline` | 全员销毁的发起、成员确认、成员拒绝（SYN-013） |
| `db_migrate` | 数据库迁移的每一步（ADR-0027 第 9 条）：`detail = {module, from_version, to_version, backup}`，`module` 是注册的模块键；项目库与全局库的迁移聚合顺序见 storage.md 第 6.5 节（切片 9 新增 `ers`、`grf`），`backup` 表示这一步之前是否备份了库文件 |
| `init` | 初始化（PLT-005）：生成主密钥、客户端身份、全局库。`target` 是客户端 ID，`detail = {master_key_created, client_created, global_db_created}`（布尔，记本次新建了哪几项）；只在本次新建了其中任一项时记一条，重复运行与补齐默认项目不记。入口 `via` 是触发初始化的适配层 |
| `checkpoint` | 检查点签名（第 4.5 节）：结果 `success`，没有 `target`，`detail = {upto_seq, key_id, signature}`。写检查点的尝试失败时，写入口照常记一条结果为 `failure` 的 `checkpoint`（`detail = {error_class}`），它不是检查点 |
| `search_index` | 全文索引维护（ADR-0044 D142/D143）：项目链长操作，`target` 项目 ID，同项目互斥。begin 的 `detail` 含 `op_id`、`phase=begin`、`mode`（`auto`、`continue`、`retry_failed`、`rebuild`）、`archived`；done 记 `op_id`、`phase=done` 与业务计数（已发布、零文本、已替代、失败、剩余）及是否到预算。已归档仍只写派生索引和必要的队列/审计；生命周期冲突依项目动作在对应链记账。中止或恢复用第 6 节的固定失败类别；没有项目库/写锁时不能保证在该项目链写失败事件。 |
| `search_all` | 显式跨项目全文检索（PRJ-010、ADR-0044 D145、ADR-0046 D156、ADR-0048 D160）：全局链长操作，不带 `target`。逐库查询前提交 begin，`detail` 仅含 `op_id`、`phase=begin`；done 含同一 `op_id`、`phase=done`、`attempted`（已尝试）、`completed`（完成）、`not_visited`（未访问）、`incomplete`（已尝试但有缺口）、`hits`（最终放行数）、`truncated`（是否截断）。有缺口也按部分结果记计数。运行级中止按第 6 节记固定失败类别。逐库读取不持全局写事务；首尾审计提交成功才释放结果与状态，不做逐项目 `reveal`。 |
| `entity_decision` | 切片 9 单条人工维护（ADR-0045 D149–D151）：写在项目链，业务变更、签名 O 操作、投影更新与审计同一事务。`target` 是已验证的实体/提及 ID 或项目 ID，成功 `detail` 只含固定 `op`、`operation_id`，适用时另有 `evidence_count`；失败/拒绝依第 6 节记固定 `error_class`。不含别名、值或操作的签名原字节。 |
| `graph_project` | 切片 9 派生图谱发布（ADR-0045 D155）：项目链有界批次，`target` 项目 ID，`detail={documents, entities_changed, relations_changed, pending}`；审计与发布同一事务。重复消费无变更不记成功投影，不因投影失败反转已提交的抽取事实。失败事件只记固定 `error_class`，例如 `integrity`、`budget_exceeded`、`stale_input` 或 SQL 错误类别，不写原错误文本。事实提交同事务登记待办，不另发外部通知；截断、落库丢弃或缺基线只登记待更新，不记成功发布。 |
| `document_delete`、`note_delete` | 10b 资料逻辑删除（D163）。项目链单事务，目标为已验证的文档或笔记 ID，只记注销与保留计数；事实、派生失效同事务，不表示字节已回收。 |
| `object_gc` | 10b 对象回收（D163）。项目链有界长操作，`target` 为项目 ID；先提交 begin 再回收，候选处置可恢复。收尾只含操作 ID、固定阶段、计数、回收字节与固定错误类别；被占用项待重试。 |
| `qa_conversation_change`、`qa_turn`、`qa_cancel`、`qa_tool`、`qa_send`、`llm_dispatch` | 项目问答及共享调度（ADR-0050 D167），见第 3.2 节。模型调用仍记 `llm_call`。 |
| `finding_decision` | 风险发现的人工处置（GRF-007，ADR-0053 D181）：写在项目链，与处置的签名操作（`rsk_decision`）、显示状态的更新同一事务。`target` 为发现 ID（批量时为项目 ID），`detail = {op, disposition, reason, count, operation_ids}`，`op` 为 `set` 或 `clear`，`disposition` 与 `reason` 是固定枚举；**不记备注**、值与文件名。校验失败只记固定 `error_class` |
| `risk_analyze` | 风险段与 `finding run` 的有界批次（GRF-008，ADR-0053 D184）。长操作写到项目链，同一项目内互斥，`target` 为项目 ID。开始事件含 `op_id`、`phase=begin`、`mode`（`incremental`、`all`、`stale`、`retry_failed`）。收尾事件含同一 `op_id`、`phase=done` 与计数 `{documents, findings_new, findings_changed, findings_gone, pending}`。`pending` 只计可做的资料待办，处理失败时另记本次失败数 `failed`。收尾的 `rules_load_ms` 是规则及用户词典的装配毫秒数。`first_batch_fetch_ms` 是从风险分析起表到取得第一组非空待办的毫秒数，无首批时省略。因预算结束本次推进时记 `budget_reached=true`。旧事件可省略这三个诊断字段。整次失败只记固定 `error_class`。没有可推进的待办时不开长操作、不记事件。 |

**10b 审计约定：** `note_edit` 使用项目链，`target` 为已验证的笔记 ID，细节仅含旧／新版本 ID、计数、`unchanged`；与版本、出处、派生失效登记同事务。`note_delete` 与 `document_delete` 在同一项目事务登记出处、资料墓碑与回收待办，事件细节只计处置结果。`object_gc` 的预览在项目链登记开始与结束，细节只计候选。`document_move` 暂未实现，设计为先在全局链记录 `begin` 与协调状态；目标项目事实、回执和目标事件同事务；移动源退出、源回执和源事件另一个事务，复制不写源链。全局 `done` 或 `failed` 与状态收尾，只记操作／项／项目 ID、`mode=move|copy`、阶段、计数和固定失败类别；正常收尾但有缺口以 `done` 加 `partial=true`，不增加 `Outcome` 取值。续做用原操作 ID，仅补未完成的阶段。全局封口失败不释放未获准结果，也不假装撤销已记账的提交。

搜索事件、固定错误、进度与运行日志不带查询词或其哈希、属性值、索引词元、文件名、出处、笔记、摘要、游标或原始错误文本。`search_index` 须纳入消费作业的关停及 `op_id` 恢复；`search_all` 按 `op_id` 恢复中断登记，但不认领项目作业。检索不写逐项目 `reveal`，单项目普通读不新增搜索事件；MCP 按其入口记 `mcp_call`。

新增动作时只追加，不改已有动作的含义。校验链（第 4.6 节）把 `via`、`action`、`outcome` 当作不透明文本，所以较旧的程序也能校验较新的程序写入的链。

### 3.1 `key_export` 与 `key_import`（SEC-014，ADR-0033 第 5 节）

两个动作都写在全局链，`target` 是主密钥的 `key_id`（SHA-256(MK) 的前 16 位十六进制，公开）。`detail` 里没有任何密钥材料。

`key_export`：

- `detail = {protection}`，v1 恒为 `none`。
- 先审计后出效果：事件在导出文件发布之前提交。
- 发布失败或读回校验不通过时，另记一条 `failure`，`detail = {protection, error_class}`，`error_class` 为 `publish_failed` 或 `verify_failed`。

`key_import`：

- 立即记的 `detail = {protection, deferred: false, imported_at}`；延后补记的 `detail = {protection, deferred: true, imported_at, recorded_via}`。`deferred` 表示是否延后补记，`imported_at` 是导入时间（RFC 3339 UTC 毫秒，来自待补记标记），`recorded_via` 是补记它的那个命令的入口（`Via` 的取值）。
- 有可用的全局库（只读判断：打得开、没有待执行的迁移）时安装后立即记（`deferred: false`）；否则由此后第一个非只读命令补记（`deferred: true`，crypto.md 第 4.5 节）。
- 同一 `key_id`、同一 `imported_at` 的 `key_import` 只记一次：补记前在同一个写事务里查重。
- 密钥目录里已是这把主密钥（什么也没改）时不记。
- 事件的 `via` 恒是**执行导入的入口**（LOG-001）：立即记的就是这次导入的入口；延后补记的取待补记标记里记下的入口（ADR-0033 第 5 节第 5 条），所以经 MCP 或 GUI 做的导入、由之后 CLI 的写命令补记时，事件仍是 `via = mcp` / `gui`，`log query --via mcp` 查得到它，补记它的 CLI 命令记在 `detail.recorded_via = cli`。较早写下、没有入口的标记补记时，`via` 取补记它的命令的入口（与 `recorded_via` 相同）。`client_id` 恒是写下这条事件的设备，延后补记的就是补记它的那台。

### 3.2 项目问答

问答保留原调用入口（`cli` 或 `gui`）。下表写在项目链，只有共享调度动作写在全局链。目标与细节只取经过校验的 ID、编译期动作／状态／类别和计数。可读的历史信息和供人展开的查询条件通过授权后从项目库读出。

| 动作 | 目标与细节 |
|---|---|
| `qa_conversation_change` | 会话 ID，固定 `op=create\|rename\|delete`，按需加墓碑数。事实和事件同事务 |
| `qa_turn` | 会话 ID，长操作 `begin/done/failed` 关联 `op_id`，可带轮 ID、重跑源轮 ID、配置 ID、去向类别、状态、尝试数、读出/准入字节数、截断与引用数。失败/恢复记固定类别。崩溃在写题前时没有轮 ID |
| `qa_cancel` | 轮 ID，取消请求和审计同事务。固定状态 `requested\|already_requested\|finished` |
| `qa_tool` | 轮 ID、轮内调用序号、已匹配的注册表工具 ID（未知名省略）、拒绝/失败类别、读取及交付计数、截断标记。非法请求只记固定类别。结果通过受审计交付后才可进入后续发送 |
| `qa_send` | 轮 ID、调用 ID、模型配置 ID、去向类别、适用时的地址类别、准入的请求字节数和项目项计数。每次发送尝试（含重试）在写出请求前记一条准入或拒绝。准入代表允许尝试，不推断服务端已收到 |
| `llm_call`（问答扩展） | 轮 ID、问答调用 ID、配置 ID、固定状态和去向、耗时及报告的 token 计数。对每个已登记的模型尝试记录最终结果，成功、拒绝、错误、取消和崩溃中断都有终态，和调用记录收尾同事务 |
| `llm_dispatch`（全局） | 已验证的模型配置 ID、固定调度类型（启动名额、退避更新）与计数。持久调度状态和事件同事务 |

工具拒绝、引用失效、预算、超时与协议失败分别用固定类别，如 `tool_denied`、`invalid_tool_input`、`source_changed`、`budget_exceeded`、`timeout`、`invalid_output`。在线拒绝用既有 `gate_online`，取消用 `cancelled`。`qa.show`、`qa.list`、`qa.cite` 是普通有权本机读。运行中的流式段落只在相应资料和发送审计准入后交付，最终成功回包还要求终态审计提交。出机前审计失败不发请求。调用记账、引用复核或收尾失败不发布已完成回答。已发出的调用在恢复时只补记状态，不再发送。

问题、答案、标题、查询条件、原始模型与工具正文、文件名、原始错误、地址、密钥及文本摘要一律不进运行日志、错误、审计或临时文件。LOG-006 的输入摘要、输出与出机负载只在加密项目库中的受限调用记录内。

## 4. 哈希链与检查点（LOG-002）

### 4.1 哈希输入

```text
hash = hex_lower(SHA-256( prev_hash 的 64 个 ASCII 字符 ‖ 0x00 ‖ JCS(去掉 hash 字段的事件) ))
```

- `prev_hash` 以它的文本形式（64 个小写十六进制字符，首条为 64 个 `0`）参与，不是解码后的 32 字节。
- “事件”是一个 JSON 对象，字段名与省略规则同契约 `AuditEvent` 序列化的结果：`schema_version`、`id`、`seq`、`time`、`client_id`、`via`、`action`、`outcome`、`prev_hash` 必有；`project_id`、`target`、`detail` 为空时整个键省略，不写 `null`；不含 `hash`。
- 事件对象由数据库列重建（第 4.4 节），所以存储里没有另存的规范化文本；`detail` 列存的是它的 JCS 文本，校验时解析后再规范化。
- 已知答案（用 Python 的 `hashlib` 独立算出，Rust 实现的测试里有同一条）：事件
  `{schema_version:1, id:"0190aaaa-0000-7000-8000-000000000001", seq:1, time:"2026-11-29T00:00:00.000Z", client_id:"0190aaaa-0000-7000-8000-0000000000c1", via:"cli", action:"import", outcome:"success", target:"batch-1", detail:{"files":3,"phase":"done"}, prev_hash:"000…0"}`
  的规范化文本为
  `{"action":"import","client_id":"0190aaaa-0000-7000-8000-0000000000c1","detail":{"files":3,"phase":"done"},"id":"0190aaaa-0000-7000-8000-000000000001","outcome":"success","prev_hash":"0000000000000000000000000000000000000000000000000000000000000000","schema_version":1,"seq":1,"target":"batch-1","time":"2026-11-29T00:00:00.000Z","via":"cli"}`，
  哈希为 `c59baec588d207e77d133884398637031281a16a8ac104ea3bd60826cc6c624c`。

### 4.2 JCS 子集

采用 RFC 8785（JSON 规范化方案）的子集，自己实现，不引入外部库：

- 允许的值：字符串、**安全整数**（绝对值不超过 2^53−1）、布尔、`null`、数组、对象。出现浮点数（含 `1.0`、`1e2`）或超出范围的整数一律报错，因此不需要实现 ECMAScript 的数字格式化。
- 对象键按 **UTF-16 码元**升序排序（RFC 8785 第 3.2.3 节）：不是码点序，也不是 UTF-8 字节序。例：键 `"\r"`、`"1"`、`"\u0080"`、`"ö"`、`"€"`、`"😀"`（U+1F600，代理对 D83D DE00）、`"דּ"`（U+FB33）按此顺序排列，表情符号排在 U+FB33 之前。
- 字符串转义按 RFC 8785 第 3.2.2 节：只转义 `"` → `\"`、`\` → `\\`，以及 U+0000–U+001F：`\b`（U+0008）、`\t`、`\n`、`\f`（U+000C）、`\r` 用短形式，其余控制字符写 `\u00xx`（小写十六进制）。其他字符原样输出为 UTF-8（包括 U+007F、U+2028、`/` 与中文）。例：字符串 `€$␏\nA'B"\\"/`（含 U+000F）规范化为 `"€$\u000f\nA'B\"\\\\\"/"`。
- 不输出任何空白。嵌套深度不超过 32。
- 实现的测试覆盖 RFC 8785 的键排序与转义示例、浮点与越界整数的拒绝。

### 4.3 链与作用域

- **每个库文件各一条链**：`global.db` 一条（全局作用域的事件：项目增删、密钥、配置），每个 `project.db` 一条（项目作用域的事件）。事件写在它所改变的库的链里；同时改两个库的操作各写一条。
- 链的作用域文本：`global` 或 `project:<项目 ID>`。
- 导出项目时审计表不进导出包；导入项目时新开一条链（`seq` 从 1 起）。
- 序号 `seq` 是整数主键（ADR-0027 第 5 条的两处白名单之一）；事件 `id` 是 UUIDv7。

### 4.4 存储

表 `aud_event` 的列就是事件字段（`seq INTEGER PRIMARY KEY`，`id`、`schema_version`、`time`、`client_id`、`project_id`、`via`、`action`、`outcome`、`target`、`detail`、`prev_hash`、`hash`），`detail` 为 JCS 文本或 `NULL`。表 `aud_head`（单行）记录链头：`last_seq`、`last_hash`、`last_checkpoint_seq`。迁移文件见 `crates/clairmap-core/src/modules/audit/migrations/`：`0001_chain.sql`（已发布，校验和固定，不得修改）与 `0002_chain_hardening.sql`（加固）。数据库触发器在数据层强制：

| 触发器 | 迁移 | 作用 |
|---|---|---|
| `aud_event_no_update`、`aud_event_no_delete` | 0001 | 只追加：不允许改、不允许删 |
| `aud_event_chain`（插入前） | 0001 | `seq` 必须等于链头 `last_seq + 1`，`prev_hash` 必须等于链头 `last_hash`；链头行缺失时同样拒绝 |
| `aud_event_unique_id`（插入前） | 0002 | 事件 `id` 不得重复（`id` 列有唯一约束，但 `REPLACE` 会绕过冲突：旧行被删而不是报错） |
| `aud_event_head`（插入后） | 0001 | 把链头推进到新事件；动作为 `checkpoint` 时同时记录 `last_checkpoint_seq` |
| `aud_head_no_insert`（插入前） | 0002 | 链头行只在 0001 里建立一次，不能再插入（`INSERT OR REPLACE`、`UPSERT` 都先触发它） |
| `aud_head_no_delete` | 0001 | 链头不能删除 |
| `aud_head_step_only`（更新前） | 0001，0002 重建 | 链头只能前进一格，并且新值必须与刚追加的那条事件一致：`last_hash` 等于该事件的 `hash`，`last_checkpoint_seq` 在该事件是检查点时等于它的序号、否则不变（0001 的版本只检查了 `last_seq`） |

**`REPLACE` 与 `UPSERT`（DB-03）：** SQLite 的 `REPLACE` 冲突解决先删旧行再插新行，只有连接打开了 `recursive_triggers` 时旧行的删除才触发 `DELETE` 触发器，更不会触发链头上的 `BEFORE UPDATE`。不设防时，`INSERT OR REPLACE` 既能按 `id` 冲突静默抹掉旧事件，也能把链头重置回创世，进而逐条重写整条链。所以有两层，各自单独就挡得住：

1. 连接层：打开序列里 `PRAGMA recursive_triggers = ON` 并读回（storage.md 第 2 节），`REPLACE` 删旧行时触发 0001 的 `DELETE` 触发器；
2. 数据层：0002 的 `BEFORE INSERT` 触发器先于冲突解决执行，`INSERT OR REPLACE` 与 `UPSERT` 在旧行被碰到之前就被拒绝。

链头不会被重置回创世，事件不会被抹掉；测试在两层各自关掉另一层的情形下都验证了这一点（`modules/audit/tests/hardening.rs`）。持有密钥的人仍可 `DROP TRIGGER` 后整体重写（第 4.7 节）。

追加事件只发生在 `Db::write` 或长操作的写事务里，与业务写入同一事务（第 6 节）。

### 4.5 检查点

检查点是一条动作为 `checkpoint`、结果为 `success` 的普通事件，经唯一写入口追加（ADR-0033 第 4 节，决策 D38）。

**何时写**

- 一条链自上一个有效检查点以来累计满 1000 条事件，就在下一次写命令收尾时补一个。
- 项目链在**可写的项目会话结束时**检查；全局链在命令层对**每个非只读命令执行完之后**检查。
- 只读命令不写。命令层的钩子由命令定义里的副作用（`Effect`）驱动，不看命令名，新加的写命令自动覆盖。
- 钩子只用已经加载的运行时，不会让任何“不自动初始化”的命令因此初始化。
- 写入失败不影响已经完成的操作，错误被忽略，下一次写命令会再试。
- 两个进程同时补同一条链时可能各写一个，多出的那个照样有效。
- “每次服务退出”随常驻服务（M2）接入，“每次导出审计日志”随导出命令接入。

**有效检查点**

- 只有结果为 `success` 的 `checkpoint` 事件是检查点。
- 写检查点的尝试失败时（读链头出错等），写入口照常记一条结果为 `failure` 的 `checkpoint`（`detail = {error_class}`）。它不算检查点、不核对签名，也不重置“满 1000 条”的计数。
- 链头的 `last_checkpoint_seq` 由触发器维护，对任何 `checkpoint` 动作都前进（第 4.4 节）；校验时照此比对。

**怎么写**

- 在同一个写事务里读链头、拼消息、用设备私钥签名。`Db::write` 以 `BEGIN IMMEDIATE` 开始，读到的链头就是检查点随后接上的那个。
- 私钥不出 `keystore` 模块。审计模块与带着签名能力的项目会话只拿到 `CheckpointSigner`：取公钥指纹、**对一个检查点签名**（只给作用域、序号与哈希，下面的消息由实现方拼出），拿不到“对任意字节签名”的能力。设备签名密钥以后还要用于操作日志与同步投递（M4），能区分用途不必全靠那些格式自觉带上不同的域前缀。
- 可写的项目会话经 `ProjectEnv` 带上这份能力；全局链用运行时里的设备身份。

**格式**：`detail = {upto_seq, key_id, signature}`，恰好这三个键。

- `upto_seq`：所覆盖的最后一条事件的序号，**恒等于检查点自己的序号减一**。
- `key_id`：设备 Ed25519 签名公钥的 SHA-256，**64 个小写十六进制字符**。
  - 就是 `client.json` 的 `fingerprint`、`client info` 显示的设备指纹（crypto.md 第 5.1 节）。
  - 不是 crypto.md 第 3.1 节对称密钥 ID 的 16 位写法。
  - 它写进审计链后不能再改。
- `signature`：Ed25519 对下面的消息的签名（64 字节），标准 base64、带填充，88 个字符。

**签名消息**（字节串）：

```text
"clairmap/v1/audit-checkpoint" ‖ 0x00 ‖ scope ‖ 0x00 ‖ upto_seq 的十进制文本 ‖ 0x00 ‖ upto_seq 处事件的 hash（64 个 ASCII 字符）
```

- `clairmap/v1/audit-checkpoint` 是域前缀，`scope` 是第 4.3 节的作用域文本；两者使同一个签名不能被挪到另一条链或另一个用途上。
- `upto_seq` 为 0 时 hash 是创世值（64 个 `0`）。
- `upto_seq` 处事件的 hash 就是检查点自己的 `prev_hash`。

**固定向量**（测试 `log_002_checkpoint_signature_matches_the_fixed_vector`，格式一旦发布就不能变）：

- 密钥：RFC 8032 第 7.1 节测试 1，私钥种子 `9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60`，公钥 `d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a`。
- `key_id`：`21fe31dfa154a261626bf854046fd2271b7bed4b6abe45aa58877ef47f9721b9`（Python `hashlib` 独立算出）。
- 消息：作用域 `project:0190aaaa-0000-7000-8000-0000000000b1`，`upto_seq` 为 1000，hash 为 `ab` 重复 32 次。
- 签名（按 RFC 8032 第 5.1 节写的独立 Python 实现算出；产品改名时重算，同一实现先复现了旧向量）：`Umm1YjTyyUPERucBlx3EAECb65bgpfiz2zL0RjLRKmkssRn53AtycGTKxQmPs5v18qVWP1/VX2q5MZV3xGziCQ==`。

### 4.6 校验

`verify_chain` 在读连接的同一个快照里从头重算：序号必须从 1 起连续；每条的 `prev_hash` 必须等于上一条的 `hash`；按内容重算的哈希必须等于存储的 `hash`；最后链头必须与最后一条事件一致，`last_checkpoint_seq` 必须等于最后一条检查点事件的序号。返回第一处断点：

| 原因 | 报告的序号 |
|---|---|
| 序号不连续（删除或插入） | 应该出现而没出现的序号 |
| `prev_hash` 对不上 | 该事件 |
| 哈希不符（内容被改动） | 该事件 |
| 行无法还原为事件（列类型不对、`detail` 不是合法 JSON、含浮点数） | 该行 |
| 链头与最后一条不一致（只删尾部，或链头被改） | 第一个缺失的序号 |
| 链头记录的检查点序号不符 | 链头与实际中较大的序号 |

**`clairmap log verify`**（`verify_signed`，ADR-0033 第 4 节）在此之上核对检查点签名：

- 范围：本机全部审计链，即全局链加状态为正常或已归档的项目，没有范围选项。
- 项目库只读打开：不迁移、不做启动恢复、不记事件。命令本身也不记事件。
- 次序：先按上面的规则校验整条链，链断了就报链的断点。
- 链完整时，再按序号逐个核对有效检查点（第 4.5 节），报第一个有问题的：
  1. 形状：`detail` 恰好三个键；`upto_seq` 是非负整数；`key_id` 是 64 位小写十六进制；`signature` 是标准 base64 且解出 64 字节；
  2. 覆盖范围：`upto_seq` 等于检查点自己的序号减一；
  3. 签名密钥：`key_id` 等于本机设备指纹；
  4. 签名：用本机设备公钥对第 4.5 节的消息**严格验证**（拒绝弱公钥与不规范的签名编码）。

新增的四种断点原因（报告的序号都是该检查点事件）：

| 原因 | 契约里的取值 |
|---|---|
| 检查点内容不合规 | `checkpoint_malformed` |
| 覆盖范围不对 | `checkpoint_range` |
| 签名密钥不是本机设备 | `checkpoint_foreign_key` |
| 签名无效 | `checkpoint_bad_signature` |

本节第一张表的六种原因在契约（`cli.log-verify-report`）里依次是 `seq_gap`、`prev_hash_mismatch`、`hash_mismatch`、`malformed_row`、`head_mismatch`、`head_checkpoint_mismatch`。

结果与退出码：

- 每条链给出作用域、结论（完整、有断点、打不开）、事件数、有效检查点数、最后一个检查点之后的事件数，以及第一处断点（序号与原因）或打不开的原因类别。
- 还没有检查点的链不算失败，结果里注明（检查点数为 0）。
- 任何一条链不完整或打不开，命令以 `INTEGRITY`（退出码 6）失败，结果数据照常给全（与 `doctor` 的 `CHECK_FAILED` 同一种做法）。
- 测试：`modules/audit/tests/checkpoint.rs` 覆盖各种篡改的定位，`commands/log_tests.rs` 覆盖命令层。

### 4.7 防护边界

- 哈希链能发现篡改、删除、插入，不能阻止拥有主密钥的人整体重写日志并重算全部哈希、同时改链头（测试 `log_002_a_key_holder_can_rewrite_the_whole_chain…` 把这条边界钉在了测试里）。
- 检查点签名缩小这一窗口：被检查点覆盖的部分被整体重写，签名对不上。
- 签名同样有边界（测试 `log_002_rewriting_after_the_last_checkpoint_is_the_documented_boundary`）：
  - 最后一个检查点之后的事件只受哈希链保护，`log verify` 的“最后一个检查点之后的事件数”就是在提示这个窗口；
  - 持有主密钥的人同时拿得到设备私钥（它由主密钥包裹），可以连同检查点一起删除或重写、重新签名。
- **整库回滚不需要主密钥，`log verify` 发现不了**：只有数据目录写权限、拿不到主密钥的人（例如密钥目录在没插上的 U 盘上），可以把 `project.db` 或 `global.db` 换成更早的完整副本——库旁 `backups/` 里保留的迁移前备份（`*.pre-migrate.bak`）、任何一份旧拷贝，或在进程被杀后删掉尚未合并的 `-wal`。链尾若干事件连同其中的检查点一起消失，而旧副本的链内部是自洽的（链头与最后一条一致，检查点签名覆盖的也是旧副本自己的前缀），所以校验报告完整。全局链也没有记下各项目链的链头，交叉核对不了。这种回滚同样要等审计副本导出到本机之外才能发现。
- 检查点真正起作用要等审计副本导出到本机之外。
- 设备身份更换（`client reidentify`，M4）之后，旧检查点会被判为“签名密钥不是本机设备”；届时要保留历任设备公钥的登记。
- M1 不会自动更换设备身份：数据目录里已有全局库或项目目录而 `client.json` 丢失时，自动初始化与 `init` 拒绝新建设备身份（`NOT_FOUND`，提示从备份恢复 `client.json`）。否则新身份的签名公钥与旧的不同，已有的检查点会被永久判为“签名密钥不是本机设备”，`log verify` 从此每次都失败，而旧公钥随 `client.json` 一起丢了，旧签名再也无法核对。

## 5. detail 与 target 的约束

- `detail` 由按动作分类的构造器生成（`modules::audit::details`），只含计数、布尔、枚举、ID、哈希。类型层面强制：键与枚举值必须是编译期常量；数值是 `u64`（不超过 2^53−1）；ID 与哈希按字符集校验（ID：字母、数字与 `. _ - :`，最长 128；哈希：小写十六进制，16–128 个字符）。公司名、文件名、口令等文本进不来。
- 校验失败不是 panic：它在追加审计事件时暴露，使该操作整体失败并回滚（LOG-003）。
- 分类的 `tag_ids` 是经同一规则校验的 ID 数组。每个 ID 用项目 ID 密钥和 `class_tag` 域标签计算，按标签去重。一条批量操作的 ID 数量随标签数增长。
- `target` 同样只能是 ID。
- 能通过字符集校验的字符串仍可能是敏感词（例如把口令当 ID 传入），所以调用方只应传 ID 与哈希；测试会在全流程之后扫描事件表，确认没有业务内容。

## 6. 写入与长操作（ADR-0028）

- **唯一写入口**：数据库写入只能经 `Db::write`（单事务操作）与 `Db::begin_op`（长操作）。`Tx` 字段私有、没有公开构造、没有提交与回滚；`Db::open` 必须传入 `Auditor` 实现（`modules::audit` 提供，没有空实现）；读用单独的、`query_only` 且以只读方式打开的连接。
- **命令前置拒绝**：缺少 `--yes`、删除计划或笔记基线在写入口之前复核失败等拒绝（含 `CONFLICT`）不产生审计事件。此时没有开始业务操作，也没有业务变更可与审计一起提交。已经进入写入口的失败或拒绝按下述规则记账，显式记录的策略拒绝仍留痕。
- **同事务记账**：`Db::write` 在同一个事务里先执行业务闭包，再追加审计事件，再提交。
  - 业务闭包失败：回滚，另开事务记 `failure`（错误自称被策略拒绝的记 `denied`），`detail = {error_class}`，`error_class` 是写死的短标识；原错误返回给调用方。
  - **审计写入失败视为操作失败**，业务写入一并回滚（LOG-003）。失败事件本身写不进去时，两个错误都返回。
  - 读出明文的操作（reveal、export、mcp_call、llm_call）也走写入口，提交成功后才返回数据。
- **长操作**（导入批次、消费运行 `parse` / `extract`）：`begin_op` 提交一条 `phase=begin` 的事件，`detail = {phase:"begin", op_id, …}`；之后每个文档级事务经操作句柄提交，不再逐个记事件；`finish` 记 `phase=done`（`detail = {phase:"done", op_id, 计数…}`，符合“批次级汇总”）；`abort` 记 `failure`（`detail = {phase:"failed", op_id, error_class}`）。同一个操作的几条事件用 `detail.op_id`（UUIDv7）关联。
- **互斥长操作**（`OpSpec::exclusive`，必须指定 `target`）：同一动作、同一 `target` 同时只能有一个**存活**的长操作——导入以批次 ID 为 `target`，所以同一批次同时只有一个进程在运行或续导，不同批次互不影响。检查与登记在**同一个写事务**里：先对已有登记对应的锁文件试锁，**存活以锁文件被持有为准，不以登记存在为准**（崩溃遗留的登记无人持有它的锁，不阻止续导，由启动恢复补记 `interrupted`）；对方存活则返回 `DbError::OpConflict`（命令层映射为 `CONFLICT`），没有登记、没有开始，并记一条 `failure` 事件（`error_class = op_conflict`），被拒的尝试不能不留痕迹。`Db::live_op_targets(action)` 列出某个动作下存活的 `target`，批次的 `interrupted` 状态据此派生（ingest.md 第 10.1 节）；项目库旁的锁文件可以不打开加密库就探测（`project_has_live_ops`），`project archive` 与 `project delete` 用它拒绝“正在导入”。
- **导入的记账**：一次导入运行只有 begin 与 done（或 failure）两条事件，批次内的组事务经 `OpHandle::write` 提交、**不记事件**（ADR-0028 第 3 条）；没有任何不记审计的写事务（LOG-003）：批次行、条目、文档、出处与任务全部在 `begin_op` 之后的写事务里。`detail` 的取值见第 3 节 `import` 一行。
- **崩溃恢复**：`begin` 与登记（`sys_open_op`）在同一事务里，`done` / `failure` 与删除登记在同一事务里——先 `DELETE` 登记行并确认恰好删到一行，才追加事件；打开库时仍留在登记表里、且该操作的锁文件已不被任何进程持有的，在写事务里重新确认登记行仍在之后补记 `failure`（`error_class = "interrupted"`）。所以一个操作只记一次账：两个进程同时恢复只记一条，收尾与恢复交错不会给已完成的操作补记 `interrupted`；登记行已不在时收尾不再记 `done`（`DbError::OpNotOpen`）。没有 `finish` 就离开作用域的句柄按 `error_class = "dropped"` 尽力记账。消费运行（`parse`、`extract`）崩溃时，启动恢复在同一事务里恢复它名下的任务并汇总计数。
- **非数据库副作用先审计后出效果**：导出密钥、明文导出、外部程序打开先提交事件再产生效果；创建与删除项目分 begin / done 两阶段，各一条事件，启动恢复按状态收尾。
- **迁移事件**：每个模块的每个迁移步骤记一条 `db_migrate`。审计表由审计模块自己的迁移建立，建好之前的步骤（`sys` 的第一版）与建表那一步放在同一个事务里，事件在建表之后按步骤顺序补记。
- **多层保证**：配置契约中不得出现审计开关（测试扫描）；类型层（唯一写入口、`Tx`）；连接层（读连接 `query_only` 且只读打开；连接上的授权回调在编译时拒绝写事务里的事务控制、`ATTACH`、`PRAGMA`、DDL，读连接上的写入与赋值式 `PRAGMA`，见 storage.md 第 5.2、5.3 节；`recursive_triggers = ON`）；数据层（触发器）；静态层（`cargo xtask arch`）；命令层（ARC-007 的命令定义必须声明审计动作，一致性测试断言每个写命令都增加事件）。

### 6.1 `detail.error_class` 取值

失败与拒绝事件的 `detail.error_class` 是写死的短标识（只含小写字母、数字与下划线，不含名称、路径或内容）。下表是代码里 `OpError::error_class`、`IngestError::class`、`NoteError::class`、`ProjectError` 与 `OpHandle::abort` 能产生的全部取值，按出处分组；同一个值在不同动作里含义相同。

| 出处 | 取值 | 含义 |
|---|---|---|
| 数据库层（`SqlError`） | `sql_constraint`、`sql_busy`、`sql_read_only`、`sql_no_rows`、`sql_misuse`、`sql_error` | 约束冲突（含触发器拒绝）、数据库忙等待超时、只读连接上写入、期望一行而没有结果、本层拒绝的用法（事务控制、DDL 等）、其余 SQL 失败 |
| 数据库层（其他） | `db_error`、`audit_error`、`migration_error` | 数据库层的其他失败（不细分；等不到写锁的 `DbError::Busy` 在导入与随手记里单列为 `db_busy`）、审计写入失败（整个操作回滚，LOG-003）、迁移失败 |
| 长操作 | `op_conflict`、`op_lock_unreadable`、`interrupted`、`dropped` | 互斥拒绝（同一动作、同一对象上已有存活的长操作，被拒的尝试记一条 `failure`，没有登记）；操作锁文件读不了，无法判断有没有存活的长操作，按拒绝处理（同样没有登记）；进程被杀或断电，下次打开库时补记；句柄没有收尾就离开作用域 |
| 导入与随手记（`IngestError`） | `db_busy`、`storage_full`、`storage_io`、`project_gone`、`integrity`、`source_changed`、`io_error`、`id_error`、`invalid_input`、`not_found`、`state_changed`、`ambiguous`、`own_data`、`project_archived`，以及登记之后复核项目状态读不到时中止登记用的 `state_unknown` | 数据库忙：组提交、开批次、收尾共用一个重试助手，总期限 5 分钟，期限到了仍等不到写锁才中止（ingest.md 第 8.2 节；命令层映射为可重试的 `CONFLICT`，批次留在可续状态）；磁盘写满；对象存储自己的读写错误（暂存、发布，`VaultError::Io`；导入里只有连续 64 个条目失败升级为致命时才以它中止，偶发的是条目级 `failed(io_error)`，ingest.md 第 11 节）；项目目录或 `project.key` 不见了（项目可能在导入期间被删）；对象存储或库的完整性问题；源文件在两遍读取之间变了；对象存储的其他失败（`Missing`、`TooLarge`，以及对象文件被别的程序占用的 `Locked`：导入里它是条目级的 `failed(locked)`，只有随手记遇到时才作为错误出现）；取不到随机数；参数无效；找不到批次、文档或可用的导入根；续导时批次状态已被另一个进程改变（以及同一批次正在另一个进程里运行；登记之后复核发现项目状态既不是 `active` 也不是已归档时也用它）；ID 匹配到多个；导入根在本机自己的数据目录或密钥目录之内（`denied`，记在全局链）；项目已归档（`denied`，记在全局链；导入开始之后、登记之前被并发归档的，由登记后的状态复核发现，项目链里中止登记的 `failure` 事件同样是 `project_archived`）；`state_unknown`：复核时读不到项目在注册表里的状态，中止登记，调用方得到冲突（建议重试） |
| 随手记（`NoteError`） | `empty_note`、`note_too_large`、`invalid_source`，以及导入一行与 `db_busy`、`db_error`、`audit_error`、`id_error`、`integrity` | 正文没有任何可见字符（空文本，或只有空白、控制字符与零宽、双向控制、BOM 等格式字符）、超过 16 MiB、来源说明不合规：这三种在写事务之前被拒绝，**不记事件**，只用于命令层分类；其余取值只出现在写事务里失败的 `note_add` 事件（`db_busy` 的含义同上：另一个进程长时间占着写锁，这条笔记没有保存） |
| 项目（`ProjectError`） | `key_error`、`io_error`、`lock_timeout`、`state_changed`、`invalid_id`、`invalid_input`、`nothing_to_change`、`duplicate_project`、`project_not_found`、`ambiguous_project`、`project_archived`、`default_project_protected`、`import_running`、`no_current_project`、`default_not_created`、`project_pending`、`delete_incomplete`，以及 `create_failed`、`interrupted` | 项目命令的失败与拒绝（`project_archived`、`default_project_protected` 记为 `denied`）；`import_running`：项目里有存活的导入，`project_archive` 与 `project_delete` 被拒，记在全局链（`failure`）；`create_failed`：进程内创建失败；`interrupted`：启动恢复回滚中断的创建或做完中断的删除 |
| 抽取（`extract`） | `op_conflict`、`db_busy`、`db_error`、`audit_error`、`worker_failed`、`interrupted` | 已有存活的抽取运行（被拒的尝试记一条 `failure`，没有登记）；数据库忙到期限；数据库的其他失败；审计写入失败；匹配线程异常结束（引擎缺陷：进行中的文档没有提交，任务已放回队列）；中断标志置起后的收尾，或进程被杀后由启动恢复补记 |
| 消费运行（`parse`） | `sandbox_unavailable`、`location_unprotected`、`worker_unavailable`、`op_conflict`、`db_busy`、`db_error`、`audit_error`、`project_archived`、`state_changed`、`project_gone`、`state_unknown`、`interrupted`、`dropped`；运行中途因运行级原因停止时取该原因的类别 | 沙箱不可用或低于最低等级；产品自己的位置在沙箱挡不住的卷上；worker 不可用；已有存活的消费运行（被拒的尝试记一条 `failure`，没有登记）；数据库忙到期限；数据库、审计的其他失败；登记之后复核发现项目已归档、状态变了、读不到或已删除；进程被杀（启动恢复补记）；句柄没有收尾。`parse` 的 `detail` 另有 `net_basis`、`exposed_volumes` 与四个 `loc_*` 标志（sandbox.md 第 14.5 节） |
| 配置 | `replace_failed` | 配置文件替换失败后补记的失败事件（`config_change`） |
| 主密钥导出 | `publish_failed`、`verify_failed` | 导出文件发布失败、写完读回校验不通过后补记的失败事件（`key_export`，第 3.1 节） |
| 语义分析的出机闸门 | `gate_online`、`gate_mismatch`、`gate_unusable` | 在线服务在假名化之前不能发送项目数据；解析到的地址与配置的去向不符；只解析到不可连接的地址（`llm_call` 的 `denied` 事件，ADR-0041 D108）。主机解析失败（`gate_resolve`）不算拒绝：事件是 `status = error`，类别与连上之后的错误类别（`connect`、`tls`、`timeout`、`redirect_cross_host` 等）一样只记在项目库的调用记录里，见 llm.md 第 4 节 |

被策略拒绝的导入（`denied`）记在全局链，`target` 是项目 ID，`error_class` 只有 `project_archived`（项目已归档，PRJ-006）与 `own_data`；导入核心拿不到全局库，`own_data` 与登记之后复核发现的 `project_archived`（核心先中止登记，再返回 `Denied`）都由命令层调用 `project::record_denied` 记账。

## 7. 脱敏（LOG-004）

- 秘密值与原文内容用专门的包装类型承载，其 `Debug` / `Display` 只输出遮挡后的形式（如 `Adm***（9 字符）`）。
- 运行日志是数据目录下的 `logs/runtime.log`，每行一条 JSON。当前文件写满 5 MiB 前轮转，只保留上一份 `runtime.log.1`。多个进程在同一把文件锁（`logs/.lock`）内轮转和追加，拿锁至多等 100 毫秒，等不到按写入失败处理。写入失败时提示检查日志目录与可用空间，命令与审计照常执行。
- `log.level` 按 `error`、`warn`、`info`、`debug`、`trace` 逐级包含前面的事件，未设置时按 `info`。需要数据状态的命令记录固定命令名、耗时与错误类别。成功的写命令为 `info`、只读命令为 `debug`，调到 `trace` 后还记录已初始化环境中的命令开始。`log.*` 只在本机层面（全局配置文件与环境变量）设置，不进项目层。改日志配置后，下一条命令按新配置执行。
- 导入提交批次后记录批次 ID 和计数。`log.hash_file_names` 缺省关闭，导入记录里省略名称；开启时，按项目 ID 密钥以 HMAC-SHA-256 记录导入报告中至多 128 个文件的基本名称，仅写十六进制哈希。完整路径、目录名、资料内容与凭据均不进入运行日志。
- 错误信息、panic 信息同样经过脱敏层；测试会在全流程运行后扫描日志中的已知敏感值。
- 数据库层的错误只含路径、类别、模块键、版本号与约束涉及的表名与列名，不含密钥、SQL 参数值或行内容。SQLCipher 自己写到 stderr 的内部日志在打开库时关闭。

## 8. 不可关闭（LOG-003）

不存在关闭审计的配置项与命令行参数；审计写入失败时，相应操作失败并返回错误，不得"静默跳过审计继续执行"。审计存储故障会让所有写命令失败，这是有意的选择，用户文档里要写明。
