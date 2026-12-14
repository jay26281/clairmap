# ADR-0039 切片 8：规则与抽取——规则引擎、规范化、提及的存储与抽取管线

- 状态：已接受（用户 2026-12-06 同意 ★ 取舍 S1–S7 全按建议；YARA 引擎的落点待调研结论，见 D92 第 3 点）
- 日期：2026-12-06
- 决策编号：D91–D102
- 相关需求：EXT-001–EXT-008、EXT-012、EXT-013、ERS-002、ERS-003、ERS-010、ARC-012、LOG-005、NFR-006、LOG-004、SEC-006、SEC-012（只涉及遮挡模式下的整值遮挡）、SBX-001、PRS-005 与 PRS-014（“提及随切片 8”的部分）
- 修订：rule-pack.md 第 9 节的待定项（词典引用、置信度基准与上限、签名密钥管理、校验器清单、加载时检查、词表登记文件）在本篇定下；ontology.md 第 5 节提及的可选字段补“保留属性”（D94 第 4 点）；sandbox.md 新增 `yara` 种类与 `classified` 帧（D92）

## 背景

切片 4–7 把各类文档解析成了 IR（块、偏移、定位），库里有了可读的正文，但还没有任何“值”：IP、域名、账号、口令、私钥这些都还只是块里的文字。按路线，切片 8 做“规则与抽取”：规则包加载与线性时间正则、关键词多模式匹配、YARA、规范化函数与 canon_v 黄金样例、内置规则包 v1、降噪、同一区间多候选与嵌套提及、词典与平台注册表、提及落库（`ext_` 表）、确定性 ID、抽取评测集与 CI 回归。实体、关系、决定日志与仲裁属于切片 9；全文检索与预览联动属于切片 10。

已有约定里与本切片直接相关的：

- 三层数据（ADR-0019、ADR-0030）：事实（文件、块、提及；不可变、确定性 ID）、决定（操作日志）、结论（实体、关系、发现；各端重算）。提及 ID 不含值；确定性实体 ID 用 `HmacIds::labelled("entity", …)`，任何部分含 `0x00` 即拒绝。
- 规范值（ERS-010、ontology.md 第 2.6、3 节）：纯函数，只取决于类型与原始值；冻结小表与共享函数（host_key、site_key、normalize_path）属于契约，带 `CANON_VERSION`（现为 1）；作用域不明时加 `?doc:<document_id>#` 前缀；各类型的规范值规则随该类型所在阶段冻结。
- 规则包规范（rule-pack.md，契约 `rules.pack`）：TOML，关键词 / 正则 / YARA 三种匹配器、校验器、上下文加权、属性、嵌套、同级绑定、示例值段、样例；签名为 Ed25519 覆盖 JSON 形态的 JCS。
- 表的约定（storage.md 第 3 节，ADR-0027）：提及是 S 类（可同步事实，带五列元数据，删除用墓碑）；IR 的块是 L 类，新一代解析成功后删除旧代（D54）。
- 任务队列（sandbox.md 第 12 节）：`job_task` 的 `(kind, subject_id, generation)` 唯一，认领要 `op_id`，尝试记在 `job_attempt`（就是 LOG-005 的处理记录）；本程序不认识的种类留给更新的程序。
- 沙箱（ADR-0034）：不可信文件只在 worker 里识别、解析、展开；一份文档一个进程；锁死前预加载；种类之间唯一有安全意义的差别是能否回传子文件；与某项缓解策略不兼容的种类关闭该项并以 L2 运行（只提醒）。
- 显示（ADR-0020，D17）：敏感值默认不遮挡；`display.mask_secrets` 开启后遮挡（D40：项目层只能收紧）。运行日志、审计、错误信息永不含值（LOG-004、SEC-006）。
- 语料：12 个行业、1,767 个文件、13,774 个埋入值，全部是 22 个核心类型；M1 新增的 9 个类型在语料里还没有覆盖（testdata/README.md：补齐前不计入验收），`testdata/tools` 的 fmtkit 能生成各新类型不少于 3 个的结构化与自由文本样本，以及 3 个误报反例文件。

### 技术验证（待做，列为轨道的开工项；本篇写作时没有运行任何构建）

| 编号 | 验证内容 | 由谁做 | 通过标准 |
|---|---|---|---|
| V1 | `regex` + `aho-corasick` 跑内置包 v1（约 150–300 条规则）与 1 万词的词典，单核吞吐 | s8-a2、s8-a6 | 达到 D101 的 ★ 目标；达不到时先看字面量预筛的命中率 |
| V2 | `idna` 1.x + `idna_adapter =1.1.0`（unicode-rs 后端）在 MSVC 与 musl 之外的两个平台都能编译，结果与 UTS-46 的测试向量一致 | s8-a3 | 测试向量全过 |
| V3 | 提及批量写入：单写事务 5 万行的耗时与库的增长（每条提及的平均字节） | s8-a1 | 写入不是瓶颈（低于匹配耗时的一半） |
| V4 | YARA 引擎（并行调研的结论）：体积、单进程编译规则的耗时、Linux seccomp 白名单之外的系统调用、Windows 下 ACG 与 LPAC 的兼容、是否导入 `bcrypt.dll` | 调研 + s8-b4 + s8-win | 见 D92 两个落点 |
| V5 | 每份文档的内存：块分页读取 + 20 万条候选的上限下的峰值 | s8-a1 | Linux 测试机上两个抽取线程不超过 1 GB |
| V6 | 用户规则包的最坏情况：4 MiB 的 TOML、2,000 条规则、每条 4 KiB 的正则，加载与编译的耗时与内存 | s8-a2 | 加载 < 5 秒、编译内存 < 256 MB，超出由限额拦下 |

## 决策

### D91 规则匹配在哪里跑：新的纯函数 crate `clairmap-rules`，在核心进程里对 IR 文本匹配（EXT-001、EXT-002、EXT-004）

1. **关键词与正则在核心进程里对 IR 文本匹配**，实现放在新的 crate `crates/clairmap-rules`：不做 I/O、不起进程、不碰数据库与密钥（`#![forbid(unsafe_code)]`，`cargo xtask arch` 登记为新角色 `Rules`，依赖白名单只有 `clairmap-contracts`、`regex`、`regex-syntax`、`aho-corasick`、`sha2`、`base64`、`serde`、`serde_json`、`toml`、`idna`、`idna_adapter`）。核心的 `modules/extract` 负责读块、写库、任务与审计；`xtask` 的评测与基准直接链接这个 crate，不需要 SQLCipher。理由：
   - 匹配不是格式解析：输入已经是 worker 在沙箱里解析好、核心已经持有并会展示与索引的 UTF-8 文本（预览、切片 10 的全文检索都在核心里读它），匹配不引入新的不可信输入；
   - `regex` 与 `aho-corasick` 是内存安全、线性时间、长期模糊测试过的实现（核心经 `globset` 早已链接 `regex-automata`）；
   - 放进 worker 要把整份 IR 再送回沙箱、新增帧与提及的 Schema 校验，每份文档多一个进程，换来的隔离收益很小。
   被否决的方案：**worker 新种类 `extract`（块进、提及出）**——留作接缝：`clairmap-rules` 只依赖契约，将来要搬进 worker（或第三方抽取器插件走 plugin.md 的同一路径）时，只改核心的调用点，规则与样例不动。
2. 规范化与校验器同在 `clairmap-rules`（D95）。核心里对候选值做的有界变换——大小写、全半角、Unicode 规范化与 IDNA、base64 / 十六进制解码后取哈希、≤ 1 KiB 的 JWT 头的 JSON——属于规范化，不属于解析；**不做 ASN.1、压缩、容器类结构的解码**，需要这些的规范值由 worker 在解析时算好写进 IR（D95 第 6 点）。
3. **用户规则包是“半可信的配置”**：在核心里按严格限额解析与编译（D96 第 4 点），从不执行；YARA 源码在核心里只查大小，编译与匹配都在 worker 里（D92）。签名只说明来源（D96 第 3 点），不改变限额。

### D92 YARA：在 worker 里对原始字节匹配，独立的种类与任务种类，引擎接口留缝（EXT-003）

1. YARA 用于文件与内容分类打标签（EXT-003），输入是**文档的原始字节**（YARA 的魔数、字节串、偏移条件都按原始字节写），只在 worker 里编译与匹配，核心里永不链接 YARA 引擎。IR 文本层面的“内容分类”用关键词 / 正则规则加 `tags`、不设 `produces` 来表达（D98 第 5 点），在核心里跑。
2. 与引擎无关、本切片冻结的部分（步骤 0）：
   - 任务种类 `classify`（`JobKind::Classify`、`TaskKind::Classify`），worker 种类 `yara`（`WorkerKind::Yara`）：非容器类、一份文档一个进程，与解析任务分开，所以换规则只重跑分类，不重解析；
   - `task.yara`：本次启用的 YARA 规则源码清单（下标、源码），上限每条 64 KiB、合计 4 MiB、至多 4,096 条，`compile_only` 用于 `rule check` 的编译检查；
   - 新帧 `classified`（worker → 核心）：只回命中规则的**下标**与编译错误的下标、错误代码、行号，**不回任何自由文本**；标签由核心按规则包里该规则声明的 `tags` 生成，不读 YARA 源码里的 tag；
   - M1 只开 YARA 语言本身，`import` 任何模块都按编译错误处理（★ 取舍 S5）；`include` 会读文件，同样是编译错误；不定义外部变量；每条源码编译进自己的命名空间，命中按命名空间映射回下标；`rule check` / `rule import` 经 `compile_only` 任务做编译检查，编译失败的包可以导入、不能启用（同 D96 第 7 点对样例失败的处理）；
   - worker 内部经 `kinds/yara/engine.rs` 的接口（编译、扫描两个方法）调用引擎，种类的其余代码与引擎无关。
3. 两个落点（选哪个由并行调研的结论定，主会话在 s8-b4 开工前写进本篇的实现回写）：
   - **落点 A：YARA-X**（规则条件经 wasmtime / cranelift 编译成本机代码）。变化：`yara` 种类在 Windows 上关闭 `dynamic_code`（ACG），按 sandbox.md 的规则以 L2 运行、只提醒，只这一个种类受影响；Linux 的 seccomp 已放行 `mmap` / `mprotect`，若引擎需要白名单之外的调用（信号栈、`membarrier` 之类）只给这个种类加；规则在锁死后随任务到达再编译（每个进程编译一次），编译耗时计入时限；worker 体积与依赖树显著增大，要过 `cargo deny` 与 `bcrypt.dll` 导入检查；sandbox-matrix 加这个种类。
   - **落点 B：纯 Rust 解释执行的引擎**（不生成代码）。变化：`yara` 与其他种类一样可锁死、不关闭任何缓解策略、不加系统调用；其余同 A。
   两个落点下核心、契约、表、命令都不变。若调研结论是两者都不可接受，EXT-003 以“接口与任务管线完成、引擎缺位、`doctor` 报 `YARA_ENGINE_UNAVAILABLE`”的状态进入 8b 的验收讨论，不阻塞其他抽取。
4. 何时排分类任务：抽取任务提交时，若当前启用了 YARA 规则，且该文档上次分类所用的 YARA 规则集摘要与现在不同，就排一个 `classify` 任务。消费者在 `extract run` 里，经 `infra::sandbox` 与解析同一套启动、等级判定与时限（`sandbox.memory_mb`、`sandbox.timeout_secs`）；输入超过 `extract.yara_max_mb` 的文档不扫描，记 `skipped_size`。

### D93 任务管线（EXT-001、LOG-005）

1. 新任务种类 `extract`（`JobKind::Extract`，库里的文本 `extract`）：`subject_id` 为文档 ID，`generation` 是该文档的抽取代次。认领函数加种类参数（`claim_next_excluding(tx, op_id, kinds, skip, roots)`），解析的消费循环只认 `parse`，抽取只认 `extract` 与 `classify`；老程序的 `KNOWN_KINDS_SQL` 不含新种类，不会误领。
2. **入队**：`parse::commit_staged` 在同一个写事务里调 `jobs::enqueue_next(tx, JobKind::Extract, document_id)`（解析模块只多这一行，不依赖抽取模块）。`enqueue_next` 取该文档已有的最大代次加 1；已有 `queued` 的同种任务则不再入队（`running` 的照样入队，因为它可能读的是旧 IR）。`unsupported`、`blocked` 的解析结果没有块，不入队。
3. **执行**：抽取是核心里的 CPU 计算，不起 worker。`extract run` 与自动接续（下一点）都在长操作 `extract`（审计动作 `AuditAction::Extract`，begin / done 两个事件）里执行；同一项目同一时间只有一个抽取长操作，可以与解析长操作并行。每份文档：只读事务里取当前解析代次与块（按 `seq` 分页），匹配，写事务里先核对“该文档的当前解析代次仍是读到的那一代”与任务仍归本次运行，再写提及并结束尝试；代次已变就放弃结果（新代次的解析提交时已经排了新任务）。写入按文档批量，一个写事务至多 64 份文档或 5 万行。
4. **自动接续**：`import`、`parse run`、`doc reparse`、`note add`、`password add` 这些会驱动解析的命令，解析阶段结束后接着在同一次调用里跑抽取阶段（另一个长操作），把队列里全部 `extract` 任务取完（不只是本批的）。★ M1 不提供跳过抽取的开关（取舍 S7）；中断后的剩余由下一次 `extract run` 或下一次驱动解析的命令接着做。
5. **重抽取**：`extract run --all` 为全部有当前 IR 的文档排新代次；`extract run --stale` 只排“上次抽取所用规则集指纹 ≠ 当前指纹”的文档；`extract run --doc <ID>` 排一份。规则包升级后的自动重跑属于 EXT-010（M2），本切片只在 `extract status` 与 `doctor` 里提醒“有 N 份文档按旧规则集抽取”。
6. **规则集指纹**：SHA-256 覆盖按固定顺序逐行排列的组成清单（引擎版本、`CANON_VERSION`、`ONTOLOGY_REVISION`、启用的规则包的 ID / 版本 / 文本摘要、停用的规则清单、词典与注册表与词表的 ID / 版本 / 摘要），由 `clairmap-rules` 计算（它不依赖核心的 JCS）。每次运行登记进 `ext_ruleset`，每份文档在 `ext_doc_state` 里记它最后一次抽取所用的指纹。
7. **失败与重试**：沿用 `jobs::finish` 与 `AttemptOutcome::bare`（`parser_id` 记 `clairmap.rules`、`parser_version` 记引擎版本、`duration_ms` 记耗时）：内部错误、库忙按已有规则重试一次；超时（D101）记 `timeout`，不重试，进 `failed`；`extract run --retry-failed` 重新入队。
8. **暂停与恢复**：Ctrl-C 中止时，进行中的文档的结果丢弃、不提交；长操作以 interrupted 收尾。`infra::db::ops` 的恢复由“只认 parse”改为“认全部消费任务的长操作”：`jobs::recover_parse_op` 推广为 `jobs::recover_op(tx, op_id)`，把该操作名下仍是 `running` 的任何种类的任务放回 `queued`。
9. **处理记录（LOG-005）**：`job_attempt` 已有的列足够记录抽取与分类的尝试；`doc show` 的处理链在导入、解析之后列出抽取与分类的每次尝试（结果、原因、耗时、规则集指纹前 12 位、提及数）。
10. **审计**：`extract` 长操作的 done 事件 detail 只有计数与枚举：文档数、新增 / 更新 / 退役的提及数、按类型的提及数、超时与失败数、被降噪压掉的候选数、规则集指纹、canon_v。规则包与词典的导入、启停记 `rule_change`，detail 为包 ID、版本、规则数、是否签名。**不含任何匹配到的值、规则的样例文本或文档内容**（LOG-004）。

### D94 提及的存储（ERS-002、NFR-006）

1. 新模块前缀 `ext`，项目库一条版本线、全局库一条版本线，各从迁移 1 起（步骤 0 一次建好全部表，表结构见实施计划）。项目库：
   - `ext_mention`（S 类）：提及 ID、文档 ID、块 ID、区间、附加区间（JSON）、实体类型、原文 `raw`、规范值 `normalized`（可空）、`canon_v`、抽取器 ID 与版本、规则（`<包 ID>/<规则 ID>`）与包版本、置信度、属性（JSON）、保留标记列 `example` / `partial` / `unbound`、父提及 ID，加五列元数据；
   - `ext_doc_tag`（S 类）：文档级分类标签（YARA 与只打标签的规则）；
   - `ext_doc_state`（L 类）：每份文档最近一次抽取与分类的代次、解析代次、规则集指纹、计数、是否截断；
   - `ext_ruleset`（L 类）：用过的规则集指纹及其组成；
   - `ext_project_dict`（S 类）：项目级词典（D97）。
   全局库：`ext_rule_pack`（R 类，导入的规则包）、`ext_rule_override`（R 类，内置规则或整包的启停）、`ext_dictionary`（R 类，全局词典）。
2. **值怎样存**：`raw` 与 `normalized` 以明文存在加密的项目库里（SQLCipher），秘密类型也一样——提及要能显示与导出（默认不遮挡，D17）；值只进库，不进日志、审计、错误信息与临时文件。单条 `raw` 至多 16 KiB（私钥与证书），其他类型按规则的 `max_len`（缺省 2 KiB），超长的候选丢弃并计数。复合提及的 `raw` 是主区间原文，附加区间的原文按顺序以制表符接在后面（只用于显示，ID 不用它）。
3. **不可变的含义**：提及 ID 所含的字段（块 ID、区间、附加区间、抽取器 ID@版本、类型）与 `raw` 写入后永不改；规则、包版本、置信度、属性、保留标记、`normalized` 随重抽取更新（`updated_by` / `updated_hlc`，按 LWW 同步）。同一文档重抽取后不再出现的提及打墓碑（`deleted = 1`），不物理删除；之后又出现则复活（`deleted = 0`）。重解析换了块 ID 的，旧提及在下一次抽取时退役、新块上的提及是新 ID。
4. **保留属性**：`example`（示例值与占位符，EXT-005、EXT-008）、`partial`（掩码值，EXT-012）、`unbound`（裸端口）三项既在 `attributes` 里（名为保留属性、值为 `true`），也在同名的整数列里便于筛选；`scope = platform_owned` 等其余标注是普通属性。块的隐藏原因（修订删除、隐藏文字）记属性 `hidden`，OCR 来源的块记 `origin = ocr`，置信度乘以该行的 OCR 置信度。契约 `Mention` 只追加可选字段 `pack_version`、`canon_v`。
5. **多候选与嵌套**：同一区间不同类型是不同的提及 ID，全部保留（仲裁在切片 9）。同一区间同一类型被两条规则命中，ID 相同，只留一行：取置信度高的，相同时取 `<包 ID>/<规则 ID>` 字典序小的（确定性，两端一致）。嵌套提及的 `parent_id` 指向父提及。
6. **升级（NFR-006）**：升级测试框架追加冻结点 `slice_8`（含提及、标签、规则包的种子数据），并补 `nfr_006_upgrade_from_slice_7_…`：老库升级后新表为空、已有数据不变。项目库的 `sys_meta` 在第一次抽取提交时写入 `canon_v` 与 `ontology_revision`（ERS-010 的〔I〕验收）；库里的值比程序的大（新版本写过的库被旧程序打开）时，抽取拒绝运行并由 `doctor` 提醒，其余功能照常。

### D95 确定性 ID 与规范化（ERS-003、ERS-010、EXT-007）

1. **提及 ID**：按 ontology.md 第 3 节，`men_` + hex(SHA-256(块 ID ‖ start ‖ end ‖ 附加区间 ‖ 抽取器 ID@版本 ‖ 实体类型))[0..32]，字段间 `0x00`，整数为十进制文本。内置规则引擎的抽取器 ID 为 `clairmap.rules`，版本为引擎版本 `1`：**规则包升级不改变提及 ID**（只要同一区间仍抽到同一类型），这样切片 9 的 `split` 决定引用的提及在规则升级后仍然存在。引擎版本只在区间语义整体变化时升。函数 `clairmap_rules::mention_id` 是纯函数（不带密钥），黄金样例固定。
2. **实体 ID 现在就实现并钉死**：`HmacIds::entity_id(类型, canon_v, 规范值)` 与 `HmacIds::anchored_soft_id(…)` 在核心的 `infra/ids.rs` 实现，用固定的测试密钥写黄金样例；实体表随切片 9，但 ERS-003 的“两端得到相同 ID 集合”与 ERS-010 的“改规则不升 canon_v 则测试失败”在本切片验收。规范值含 `0x00` 时 `labelled` 返回错误——规范化函数保证输出不含 `0x00`（输入含 `0x00` 的候选在规范化时被拒绝并计数）。
3. **规范化函数的位置**：`clairmap_rules::canon`，全部是纯函数；冻结小表（秘密查询键、跟踪参数、UDP 默认端口、协议到系统标识粒度、命名空间前缀、地址小表、哈希长度到算法）与共享函数（`host_key`、`site_key`、`normalize_path`）在 `canon/frozen.rs`。`CANON_VERSION` 仍在 `clairmap-contracts`（已登记的契约常量），由黄金样例把两者绑在一起；`cargo xtask ontology` 增加一项：ontology.md 第 2.6 节的冻结小表与代码一致。
4. **作用域前缀**：需要作用域的类型（account、service、web_path、file_path、file_share、user_group、cloud_resource）由引擎从结构上下文定作用域（同块、同行、同表行、同级键里的主机或系统标识）；定不了时整体加 `?doc:<document_id>#`。
5. **冻结范围**：M1 的确定性类型（ip、cidr、domain、url、mac、service、web_path、app_id、account、credential、private_key、public_key、access_key、connection_string、password_hash、certificate、uscc、phone、email、id_card、social_account、bank_card、filing_number）的规范值规则随本切片冻结，进黄金样例 `canon-v1.jsonl`（每行一个 `{type, raw, canonical | error}`，文件头一行 `{"canon_v": 1}`）。EXT-007 列出的 M2+ 函数（CVE 与同类编号、云资源 ID 与 ARN、镜像引用、仓库地址、地址清理、IMEI 校验位、产品名与版本、机构内编号）本切片实现，黄金样例另放 `canon-preview.jsonl` 并标“未冻结”，随各自阶段冻结。测试规则：程序的 `CANON_VERSION` 等于某个黄金文件的版本时输出必须逐行一致；升了 canon_v 必须新增对应版本的黄金文件。
6. **密钥材料的规范值**：certificate 的 `sha256:<DER 的 SHA-256>` 与 SSH 单行公钥的 `SHA256:<base64>` 只要 base64 解码加哈希，在核心里算；private_key 与 PEM 形态的 public_key 要从 ASN.1 或 OpenSSH 私钥结构推出公钥，**只在 worker 里算**：`clairmap.keys` 解析器已经在 PEM 原文块之后发出 `metadata` 子块（`private_key.public_key_fingerprint`、`public_key.sha256_fingerprint`、`certificate.sha256_fingerprint`），引擎直接取用。不是密钥文件、因而没有这些子块的地方（Word、PDF 正文里贴的私钥），提及照常产出，`normalized` 为空、带属性 `canon_pending = worker`（★ 取舍 S6：8b 的可选项是让 worker 对各种类产出的文本块统一补算密钥指纹）。同一原始值不会在不同文档里得到两个不同的规范值，只是有的地方暂时没有。
7. IDN：`idna` crate，`idna_adapter` 钉在 `=1.1.0`（unicode-rs 后端），不引入 ICU4X 的二十来个 crate；URL 按 ontology.md 的规则手写，不用 `url` crate（它的 WHATWG 规范化与本体规则不同，而且会把规范值的定义交给第三方的版本）。

### D96 规则包：契约补缺、加载、签名、限额、词表告警、内置包 v1（EXT-002、EXT-004、EXT-005、EXT-006）

1. **契约补缺**（全部是追加，`RULE_PACK_VERSION` 仍为 1）：`RulePack.min_engine`；`Rule.confidence`（基础置信度）、`Rule.max_len`；`Matcher::Keywords.dictionary`（引用词典而不内联词条）；新匹配器 `Matcher::KeyValue { keys, key_pattern, value_pattern }`（匹配 `key_value` 与 `metadata` 块：键名或键路径的末段、可选的值正则；配置文件、密钥元数据、移动应用包元数据都走它）；`Validator` 一次追加 rule-pack.md 第 9 节的全部候选（port、web_path、imei、imsi、iccid、mrz、plate、vin、iban、base58check、bech32、eip55、bip39、bitlocker、cve、icp_province、purl、ssh_pubkey、spki、jwt、uuid、base32、base64、admin_division、platform_id）；`Example` 追加 `expect_type`、`expect_normalized`、`expect_attributes`、`expect_example`、`expect_nested`。
2. **置信度**：基础值缺省 0.5（规则可设）；校验器通过取规则的基础值，没有校验器的减 0.1；上下文关键词命中加 `context.weight`（窗口内）；`context.required` 不满足则不产出；`example` 命中封顶 0.3（★ 取舍 S4 的一部分）；OCR 块乘 OCR 置信度；结果夹在 [0, 1]。规则包第 9 节的“仲裁权重”留给切片 9。
3. **签名**：Ed25519 覆盖去掉 `signature` 后的 JSON 形态的 JCS（核心复用审计模块的 `jcs_canonicalize` 与已有的 `ed25519-dalek`，规则 crate 不碰密码学）。官方公钥列表内嵌在程序里，M1 为空（还没有单独发布的官方包）；`clairmap.` 前缀的包 ID 留给官方：内置包随程序内嵌、不需要签名；导入的包用这个前缀而没有有效官方签名时**拒绝导入**（防冒充，是本篇唯一的拒绝）。其余导入的包不签名也能启用，`rule list` 标“未签名”、`doctor` 提示（能提醒就不拒绝）。
4. **线性时间与限额（EXT-004）**：只用 `regex`（没有回溯、没有反向引用与环视，写了就是编译错误）；编译参数 `size_limit` 内置 32 MiB / 用户 4 MiB，`dfa_size_limit` 内置 64 MiB / 用户 8 MiB，`nest_limit` 64。用户包另有：文件 ≤ 4 MiB、规则 ≤ 2,000 条、单个正则 ≤ 4 KiB、关键词 ≤ 10 万个且单个 ≤ 256 字节、YARA 源码单条 ≤ 64 KiB 合计 ≤ 4 MiB、导入的包 ≤ 64 个。运行期由每份文档的时限兜底（D101）。ReDoS 样例（`(a+)+$`、`(a|aa)*b` 等对 1 MiB 的对抗输入）在测试里限时完成。
5. **加载时检查**：Schema 之外再查——规则 ID 唯一、`produces` 与校验器 / 嵌套类型相容、`value_group` 存在、样例齐全（每条规则至少一正一负，缺了警告）、属性名与取值在词表里（词表外**告警不拒绝**，EXT-005、EXT-013）。词表登记在 `crates/clairmap-rules/data/vocab.toml`（契约 `rules.vocabulary`），初值取 ontology.md 第 2.4 节；内置包必须零告警（测试强制）。
6. **内置规则包 v1 的形态与分发**：按领域分文件放在 `crates/clairmap-rules/packs/`（`clairmap.network`、`clairmap.identity`、`clairmap.finance`、`clairmap.credential`、`clairmap.org`、`clairmap.web`、`clairmap.mobile`、`clairmap.system`、`clairmap.cloud`、`clairmap.device`、`clairmap.config`、`clairmap.examples`、`clairmap.preview`），`include_str!` 内嵌进程序，随程序版本发布，版本 `1.0.0` 起；`clairmap.preview` 装 M2 / M3+ 类型的预备规则，`enabled = false`，样例照跑。内置的规则可以用 `rule disable` 全局停用（记 `ext_rule_override`）。
7. **CI 怎样跑样例**：`cargo test -p clairmap-rules` 里的 `ext_002_builtin_rule_samples_pass` 加载全部内置包，逐条跑正 / 负样例与 `expect_*`；`ext_005_…` 覆盖“样例失败的包被报告”“词表外取值告警”。用户包的样例在 `rule check`、`rule import` 与 `rule test <包>` 时跑；样例失败的包可以导入但不能启用（EXT-011 的规则提前到本切片，因为启用失败样例的包会直接污染提及）。

### D97 词典与平台注册表（EXT-001、EXT-013）

1. **格式**：TOML，`*.dict.toml`，契约 `rules.dictionary`：`format_version`、`id`、`version`、`kind`、`description`、`entries`（每条 `key`、可选 `value` 与属性）。`kind` 取 `keywords`（可带 `produces`、`category`，引擎为每个启用的关键词词典合成一条关键词规则，规则写作 `dict/<词典 ID>`）、`product_alias`、`weak_password`、`sensitive_path`、`region`、`public_suffix`、`internal_suffix`、`platform_owned`、`threat`、`exclusion`。平台注册表另一个契约 `rules.platform-registry`：平台代码、中文名、主机标签词、各标识的格式（正则）与 `id_kind`、大小写规则、归属类型（access_key 或 app_id）、是否可作秘密、命名空间代码、自有域名、虚构主机映射。
2. **位置与层级**：内置词典与注册表在 `crates/clairmap-rules/data/`，内嵌进程序；全局的用户词典存全局库 `ext_dictionary`，项目级的存项目库 `ext_project_dict`（都在加密库里，不落明文文件；项目词典常含客户的系统名与人名）。同一 ID 版本高者生效。
3. **更新机制**：内置的随程序版本更新；用户经 `dict import`（全局或 `--project`）导入新版本覆盖旧版本，`dict remove` 打墓碑。导入与删除记 `rule_change` 审计，并改变规则集指纹（`extract status` 提示有文档按旧指纹抽取）。签名规则与规则包相同。
4. **只产出匹配键与合并建议，不进 ID**：`clairmap_rules::dict::match_keys(类型, 规范值, 词典)` 是纯函数，给出产品别名的规范名、可注册域名、平台代码等匹配键；本切片只提供函数与数据，不落库。合并建议由切片 9 计算并只作为候选进审核队列（ERS-008），不产生 `merge` 决定。规范值与提及 ID 的计算不读任何词典（测试：换词典后 ID 不变）。
5. 冻结小表（命名空间前缀、秘密查询键等）属于契约（D95 第 3 点），不在词典里。

### D98 降噪、多候选、嵌套与绑定：本切片做到哪（EXT-008、EXT-012，切片 9 的接口）

1. **示例值与占位符**（EXT-005 的 example_ranges、EXT-008 的前半）：命中即带 `example = true`、置信度封顶 0.3，**不丢弃**（AWS 官方示例密钥能被命中）。全部启用的包里的 `example_ranges` 合并后按实体类型作用于所有候选；官方示例值集中放在 `clairmap.examples` 包。
2. **结构性噪声**（★ 取舍 S4）：Java / Kotlin 的 package 与 import 行和类全名、形似 IP 的版本号与 OID、形似端口的时间（12:30）、形似哈希的 git 提交号与 UUID、形似域名的文件名（扩展名表）、形似 web_path 的文件系统路径与日期——在抽取时**直接压掉、不落库**，按规则计数（`ext_doc_state.suppressed` 与审计的计数，EXT-009 以后可用）。实现为 `clairmap_rules::noise` 里的一组过滤器，规则包与词典的 `exclusion` 表提供数据。公共 DNS 地址保留，带属性 `scope = special`；平台自有域名保留，带 `scope = platform_owned`。8b 之后的借鉴（第 6 节）对凭据、访问密钥与口令哈希又加了六个过滤器：依赖锁文件里的完整性哈希（`lockfile_hash`）与代码里的间接引用（`code_reference`，函数调用、属性链、变量）直接压掉；模板与变量引用（`template_reference`）、接口文档的示例字段（`openapi_example`）、顺序串与键盘串形态的长密钥（`sequential_value`）、由常见英文词拼成的标识符（`word_identifier`）按示例值裁决（`Example`）——只打 `example` 标记、置信度封顶 0.3，不丢弃。
3. **同一区间多类型候选**：全部保留（D94 第 5 点），各自带置信度与上下文加权后的分数；EXT-012 的冲突样例（IMEI 对银行卡、32 位十六进制 AppSecret 对 MD5 口令哈希、包名对 Java 包名、版本号对 IP、12:30 对端口、文件系统路径对 web_path）在本切片验证“两个候选都在、分数的高低符合本体规范”；按分数选一个的仲裁函数与“人工决定不丢失”随切片 9。
4. **嵌套、掩码、裸端口、同级绑定**：
   - `nested` 声明的子提及（URL 里的令牌与主机端口、连接串里的口令与目标）带 `parent_id`，嵌套关系的类型（`part_of`、`points_to`、`served_by`）记在子提及的属性 `nested_rel`；关系本身在切片 9 由父子提及推出；
   - 掩码值（`138****1234`）产出带 `partial = true` 的提及，`normalized` 为空；
   - 裸端口号产出 `service` 的 `unbound` 提及；同块、同行或同表行有 IP 或域名时另产出绑定后的 `service` 提及（主区间是端口，主机进附加区间，规范值 `<host_key>:<port>/<proto>`）；
   - `bind_siblings`：同一父块下的并列键（如 `spring.datasource.url` 与 `username`、`password`）在各自的提及上记同一个 `bind_group`（父块 ID 与键路径前缀的哈希）与 `bind_role`，`has_account`、`uses_credential` 等关系由切片 9 据此推出。
5. **只打标签的规则**：不设 `produces`、只设 `tags` 的关键词 / 正则规则命中后写 `ext_doc_tag`（来源 `rule`），与 YARA 的标签（来源 `yara`）同表、各自更新。
6. **结构化来源**：`metadata` 与 `key_value` 块（密钥指纹、移动应用包的包名与 AppID、`qr_code` 块的解码内容）用 `Matcher::KeyValue` 抽取，这就是 PRS-014 的“mobile_app、app_id、certificate 提及随切片 8”。解析器记录的外部引用（`prs_external_ref`）：目标原文出现在所在块里时产出 url 或 file_share 提及（属性 `ref_kind`），否则只打文档标签 `external_ref:<kind>`——PRS-005 的“识别并报告”；生成“发现”属于切片 9 之后的发现清单。

### D99 命令、显示与自检（ARC-007、SEC-012、LOG-004）

1. 新命令（参数与输出类型在步骤 0 登记进契约）：
   - `extract run`（写；`--all`、`--stale`、`--doc <ID>`、`--retry-failed`）、`extract status`（读：按状态与原因的任务数、按类型的提及数、规则集指纹、canon_v 与 ontology_revision、按旧指纹抽取的文档数）；
   - `mention list`（读；`--doc`、`--type`、`--rule`、`--flag example|partial|unbound`、`--limit`、`--cursor`）、`mention show <提及 ID>`（证据、同区间的其他候选、子提及）；
   - `rule list`、`rule show <包或规则>`、`rule test <包或规则> (--text <文本> | --doc <文档 ID>)`（读；不给文本与文档时跑该包的样例）、`rule check <文件>`（读；加载、编译、样例、词表告警）、`rule import <文件>`、`rule enable <包或规则>`、`rule disable <包或规则>`（写，审计 `rule_change`）；
   - 8b：`dict list`、`dict import <文件> [--project]`、`dict remove <词典 ID> [--project]`（写，审计 `rule_change`）。
   - `doc show` 增加抽取一节（状态、按类型的提及数、文档标签、处理链里的抽取与分类尝试）；`doctor` 增加 `RULE_PACK_INVALID`（导入的包在当前引擎下加载失败，已停用）、`RULE_PACK_UNSIGNED`（提示）、`EXTRACT_STALE`、`EXTRACT_META_NEWER`（D94 第 6 点）、8b 的 `YARA_ENGINE_UNAVAILABLE`。
2. **显示**：值默认明文（D17）。`display.mask_secrets` 开启时，`mention list / show` 与 `rule test` 输出里秘密类型（`EntityType::is_secret`）的 `raw` 与 `normalized` 整值替换为固定占位，不透露长度；★ `--mask`、`--reveal`、查看明文的审计与按区间遮挡（URL 里的令牌）随切片 9（取舍 S3）。
3. 带值的类型（提及、规则测试结果）不实现 `Debug`；错误信息只带规则 ID、样例序号、提及 ID 与计数，不带样例文本与匹配值；`rule test --text` 的文本只在内存里。

### D100 评测与回归（EXT-006、EXT-008、ARC-012）

1. `cargo xtask eval-extract`：复用 `eval-parse` 的语料遍历与 worker 驱动拿到每个文件的 IR，再用 `clairmap-rules` 抽取，按 `manifest.json` 的 `planted[]` 核对。指标：每个类型的召回（埋入值被同类型提及命中；按 raw 相等或规范值相等）、精确率（该类型的提及中能对上任一埋入值的比例，语料里未标注的真实值会拉低它，所以只作参考门槛）、示例值是否带 `example`。另有噪声集（fmtkit 的 3 个反例文件加本切片新增的噪声样本，`testdata/noise/`），指标是每 10 KB 文本的误报数，按类型分列。
2. 门槛（★ 取舍 S2，首次基线后可校正）：22 个已覆盖类型合计召回 ≥ 90%，埋入数 ≥ 50 的类型各自召回 ≥ 80%；合计精确率 ≥ 80%；噪声集里秘密类型（credential、private_key、access_key、connection_string、password_hash、webhook）的误报为 0，其余类型每 10 KB ≤ 1 个。M1 新增的 9 个类型在语料补齐前只要求规则样例全过（testdata/README.md 的约定）。
3. **CI 回归（ARC-012）**：`eval-extract --check` 用 CI 已构建的生产形态 worker 跑语料里非 OCR 的部分（目标 3 分钟内），与提交在 `testdata/eval/extract-baseline.json` 的基线比较：合计召回或精确率下降超过 1 个百分点，或任一埋入数 ≥ 30 的类型下降超过 3 个百分点，`cargo xtask ci` 失败（★ 取舍 S2 的后半：失败而不是只打印）。基线只在集成时由主会话更新并提交，轨道不改。
4. **吞吐（EXT-001）**：`cargo xtask bench-extract --mb <N> --dict-terms <K>` 生成合成文本（日志、配置、表格行，按比例埋值），单线程跑全部内置包加 K 个词条的关键词词典，报 MB/s；★ 目标见 D101。

### D101 性能与资源（EXT-001、EXT-004）

1. **流式**：块按 `seq` 分页读（每页至多 1,000 块或 8 MiB 文本），引擎逐块匹配，只保留有界的近邻窗口（同父块的兄弟、同表行、同一行组，至多 256 块）用于绑定与上下文；跨窗口的结构关系不建立。
2. **跨块的值**：同一父块下相邻的文本块（解析器按约 8 KiB 在行边界切开的段落）视为连续：处理块 i 时把块 i+1 的开头接上至多 `max_len` 字节，起点在块 i、跨进块 i+1 的匹配产出带附加区间的提及；起点在块 i+1 的匹配留到处理块 i+1 时产出，所以不会重复。
3. **字面量预筛**：每条正则用 `regex-syntax` 抽出必需的字面量，全部字面量建一个 Aho-Corasick 自动机先扫一遍，只在命中处附近跑对应的正则；抽不出字面量的规则（IP、号码类）整块扫描。
4. **上限**：每份文档的候选至多 `extract.max_mentions_per_doc`（缺省 20 万），到了就停、标截断、照常提交（按数量截断是确定性的，两端结果一致）；每份文档的时限 `extract.doc_timeout_secs`（缺省 300 秒，块与块之间检查），超时整份不提交、记 `timeout`（按时间截断不确定，提交会破坏 ERS-003）。用户规则没有单独的超时：线性时间加每份文档的时限已经够。
5. **并发**：`extract.threads`（缺省 0 表示取可用核数与 4 的较小者）个匹配线程，各自一条只读连接；一个写线程按文档批量提交。
6. ★ 吞吐目标（取舍 S2 一并定，暂定，首测后校正）：Linux 测试机单核 ≥ 10 MB/s（IR 文本，全部内置包加 1 万词的关键词词典）；在 10 万文件的验收里，抽取的总耗时不超过解析的 20%。

### D102 范围与切分（★ 取舍 S1）

1. 分两个 PR，8b 叠在 8a 上：
   - **8a**：`clairmap-rules`（引擎、规范化与校验器、提及 ID、加载与限额、样例）、核心的抽取模块（表、任务、自动接续、恢复、审计、`sys_meta`）、实体 ID 与黄金样例、命令（extract、mention、rule）、内置包的核心部分（网络、身份、金融、基础凭据、组织）、`eval-extract` 与 `bench-extract` 与 CI 回归。验收：EXT-001（不含用户词典）、002、004、005、007、012 的大部分、ERS-002、003、010、LOG-005。
   - **8b**：内置包补全（M1 新类型、配置与网络设备里的凭据、`credential_kind`、预备规则）、词典与平台注册表与 `dict` 命令（EXT-001 的两级词典、EXT-013）、降噪（EXT-008）、YARA（EXT-003）、阶段性的验收记录与规范回写。
2. P0 不滑出 M1。可以滑到切片 11（硬化）的 P1：EXT-013 里产品别名与威胁对象词典的内容（格式与加载必须在本切片）、EXT-008 里扩展名表之外的噪声类别、D95 第 6 点的 worker 侧补算、ARC-012 的门槛校正（工具与基线必须在本切片）。

## 实施计划

见 `target/s8/plan.md`（不进仓库）：步骤 0 冻结接口（契约、`clairmap-rules` 骨架、迁移、任务种类、arch 登记、升级冻结点）后，8a 分 6 条轨道、8b 分 6 条轨道（含 Windows 检查一条），每波至多两条编译轨道并行。

## 后果

- 库里第一次有了“值”：之后的实体、关系、发现、检索、报告都建立在 `ext_mention` 上；提及是 S 类，同步时随事实同步。
- 规范值规则与提及 ID 公式在 M1 冻结后，改动必须升 canon_v 或引擎版本并写迁移；规范化的错误代价高，所以黄金样例与 xtask 检查前置。
- 抽取在核心里跑：核心的 CPU 占用与内存随之增加；规则 crate 不碰 I/O 与密码学，可以独立测试与基准。
- 用户规则包可以导入，`clairmap.` 前缀受保护；未签名的包只提醒。
- YARA 的落点未定之前，EXT-003 只冻结接口；选落点 A 时 Windows 上 `yara` 种类为 L2。
- 规则集变化不自动重跑（EXT-010 在 M2），`extract status` 与 `doctor` 提醒。

## 带 ★ 的取舍（用户 2026-12-06：七项都按建议）

| 取舍 | 问题 | 建议 |
|---|---|---|
| S1 | 切片 8 一个 PR 还是 8a / 8b 两个 | 两个（D102） |
| S2 | 评测门槛、CI 回归失败与否、吞吐目标 | 召回 ≥ 90% / 各类型 ≥ 80%、精确率 ≥ 80%、秘密类型噪声误报 0；下降超阈值 CI 失败；单核 ≥ 10 MB/s（D100、D101） |
| S3 | 遮挡模式在本切片只做整值遮挡、`--reveal` 等随切片 9 | 是（D99 第 2 点） |
| S4 | 结构性噪声直接压掉不落库；示例值保留并封顶 0.3 | 是（D98 第 1、2 点） |
| S5 | YARA 只开语言不开模块；落点 A 时 Windows 上 `yara` 种类 L2 | 是（D92） |
| S6 | 非密钥文件里的 PEM 私钥暂无规范值（无实体），worker 侧补算列为 8b 可选 | 是（D95 第 6 点） |
| S7 | 驱动解析的命令自动接着抽取，M1 不设跳过开关 | 是（D93 第 4 点） |

## 实现回写

### 调研结论与开工前的裁决（2026-12-06；用户同日同意 YARA 用 boreal）

规则引擎依赖的调研在 Windows 上做了实测（release 构建、单线程、16 MiB 中英混合文本）；Linux 真机上的核对留给 YARA 轨道。据此在开工前定下：

1. **YARA 引擎用 boreal（D92 的落点 B）**：`boreal` 1.4.0（MIT OR Apache-2.0，纯 Rust，不生成代码、不起线程、没有 C 依赖），关掉缺省特性，M1 不开任何模块。实测新增 7–9 个 crate、worker 体积增加约 2.8 MiB、冷编译 28 秒；开着“禁止动态代码”能正常运行，导入表不变；1,000 条规则编译 28 毫秒、扫描 300–490 MB/s。YARA-X 要新增 86 个 crate、体积增加约 17.7 MiB，本机代码生成与“禁止动态代码”冲突（只能改用解释执行的特性），要求的工具链版本高于工作区的声明，musl 上还要编 C。后果：`yara` 种类与其他种类一样锁死、不关任何缓解策略，取舍 S5 的后半（Windows 上以 L2 运行）不再需要；**规则语义以 YARA 4.5 为准**（需求写的是“建议 YARA-X”，rule-pack.md 第 4 节随之改为“YARA 语法，引擎可换”）。boreal 自带的超时打断不了正则验证的内层循环，时间保证仍靠 worker 的时限；加载时对 YARA 正则串里不带上界的重复告警。
2. **正则规则按 ASCII 写法，加载时检查写法**（补充 D96 第 5 点）：同一组 103 条典型规则，自然写法 0.6 MB/s，改成 ASCII 写法（`(?-u:\b)`、`[0-9]`、`[0-9A-Za-z_]`）后 10.5 MB/s；Unicode 的 `\b` 在中文里既慢又漏（“IP是10.0.0.1，端口”匹配不到）。加载时按语法树检查：Unicode 的 `\b` / `\B` 是错误；Unicode 的 `\d`、`\w`、`\s` 与不带上界的 `.*` / `.+`，用户包告警、内置包错误；显式的 `\p{…}` 类不告警。
3. **正则限额**（取代 D96 第 4 点里的数字）：`size_limit` 内置与用户都是 1 MiB；`dfa_size_limit` 内置 2 MiB、用户 1 MiB；`nest_limit` 64；模式源码至多 4 KiB。没有必需字面量的规则在 `rule check` 里单独列出。
4. **匹配的组织**（细化 D101 第 3、4 点）：不用 `RegexSet` 与多模式一遍扫描（实测比逐条慢一个数量级），用必需字面量与 `context.required` 的词做 Aho-Corasick 门控；时限按“块 × 规则”检查；超时仍是整份不提交。
5. **关键词**：`MatchKind::LeftmostLongest`、自动选型（不用 DFA）、ASCII 大小写不敏感；全半角靠归一加偏移对照表，原文不改。EXT-001 的词典目标值：1 万词条、中文为主的文本、单线程扫描不低于 30 MB/s，10 万词条构建不超过 3 秒、自动机内存不超过 32 MiB（Windows 实测 59–74 MB/s、1.6–1.7 秒、15 MiB）。
6. **不新增的依赖**：URL 规范化手写（D95 第 7 点不变）；IP 用标准库；CIDR、各校验位、公共后缀的匹配自写；规则包签名复用已有的 Ed25519 实现。公共后缀表的数据（MPL-2.0）随词典分发，原样保留许可证头（用户 2026-12-06：许可问题这一阶段先不管，先做出来；发布前统一核对第三方许可）。

### 实现后的回写

（2026-12-07，按代码的实际行为与各轨道的结果回写。）8a 已合入集成分支：`crates/clairmap-rules`（引擎、规范化与校验器、加载与限额、样例、内置的五个核心包）、核心的抽取模块（`ext` 的表、任务、自动接续、恢复、审计、`sys_meta`）、`extract` / `mention` / `rule` 三组命令、`eval-extract` 与 `bench-extract` 及 CI 回归。8b（内置包补全、词典与平台注册表、降噪、YARA）合入后在此续写。规范已按实现回写：rule-pack.md 第 9–13 节、ontology.md 第 3、5 节与 2.2 的两格、storage.md 第 6.3.6、6.5 节、command-api.md 第 14 节、log-events.md。

#### 1. 裁决 V1–V15 的落实

| 裁决 | 正文怎么说 | 实际怎么做 | 备注 |
|---|---|---|---|
| V1 YARA | D92 留两个落点，由调研定 | 选 boreal（落点 B），规则语义以 YARA 4.5 为准。8a 只落地与引擎无关的部分：契约的 `yara` 匹配器、`classify` 任务种类、`classified` 帧、上限（单条 64 KiB、合计 4 MiB、至多 4,096 条）、配置键 `extract.yara_max_mb`、`ext_doc_tag` / `ext_doc_state` 的分类列、问题代码 `YaraCompile` / `YaraEngineUnavailable`。加载只查 YARA 源码的大小，不编译 | 引擎、worker 的 `yara` 种类、`classify` 的消费与 Linux 真机上的系统调用核对随 8b |
| V2、V11 正则写法 | D96 第 4 点：回溯类特性是编译错误 | 回溯引用与环视是加载错误（`RegexInvalid`）。写法按 `regex-syntax` 的语法树检查：Unicode 的 `\b` / `\B` 是错误（`RegexUnicodeBoundary`）；Unicode 的 `\d`、`\w`、`\s` 与“任意字符”上不带上界的重复（`RegexUnboundedRepeat`）在内置包是错误、在用户包是告警（`RegexUnicodeClass`）；具体字符类上的 `+`、`*` 不判（V11），显式的 `\p{…}` 不告警；超过编译限额是 `RegexTooBig` | 写进 rule-pack.md 第 4 节与第 13 节。写法对吞吐的影响没有单独对照（见第 3 节 V1） |
| V3 限额 | D96 第 4 点：`size_limit` 内置 32 MiB / 用户 4 MiB，`dfa_size_limit` 64 / 8 MiB | 内置 1 MiB / 2 MiB，用户 1 MiB / 1 MiB，`nest_limit` 64，模式源码至多 4 KiB；用户包另有文件 4 MiB、规则 2,000 条、关键词 10 万个 × 256 字节、导入的包至多 64 个。没有必需字面量的规则在 `LoadReport::ungated_rules` 里列出，`rule check` / `rule import` 的输出带这一项 | rule-pack.md 第 9.5 节 |
| V4 门控与时限 | D101 第 3 点：必需字面量进一个 Aho-Corasick，抽不出字面量的规则整块扫描；V4：不用 `RegexSet` | 门控：每条正则至多 128 个长度 ≥ 3 字节的必需字面量，类开头的模式另枚举两字节前缀（至多 256 个），加上 `context.required` 的词；门控自动机至多 8,192 个模式，超出的规则不设门控。没有门控的正则规则（190 条里 40 条）另过一个“必需部分”预筛：从正则的语法树推出每次命中必须出现的字节集合，一块文本里缺了哪一个集合的字节就不跑这条规则（只做保守推断，推不出来就不约束）。中间试过把它们合成一个 `RegexSet` 当预筛，在十六进制密集的长日志块上惰性 DFA 的状态数爆炸，一个真实日志集的抽取耗时变成约 2.3 倍，已换掉。时限按“块 × 规则”检查，超时整份不提交、记 `timeout`、不重试 | rule-pack.md 第 9.4 节 |
| V5 关键词 | `LeftmostLongest`，自动选型，不用 DFA | `aho-corasick` 1.1.5 在共享前缀的 10 万个模式上建 `LeftmostLongest` / `Standard` 要 228 秒（交换链是二次方），所以改为模式按长度降序排好后用 `LeftmostFirst`，并按 8,192 个模式分片，语义仍是最左最长。ASCII 大小写不敏感；全半角靠归一加稀疏偏移表，原文不改；`whole_word` 在命中后查前后字节。包内 `kind = "keywords"` 的词典合成一条关键词规则（`dict/<词典 ID>`） | 全局与项目各一个自动机随 8b。建表慢的问题不打补丁，记为已知事项 |
| V6 其他依赖 | D95 第 7 点：URL 手写，不用 `url` crate | URL 规范化手写，IP 用标准库，CIDR 与各校验位自写；公共后缀表的匹配自写，数据文件在 8a 是空表，随 8b 的词典；签名复用核心的 `ed25519-dalek`（`verify_strict`），JCS 复用审计模块的实现，数字按 RFC 8785 另开一个入口（`ryu-js`，V10）。依赖白名单之外多了 `sha3`（EIP-55 校验的 Keccak-256，V9） | `cargo xtask arch` 的角色 `Rules` 已登记 |
| V7 `clairmap.` 前缀 | D96 第 3 点：拒绝导入 | `rule check` 与 `rule import` 都拒绝带这个前缀而没有官方签名的包（`reserved_namespace`）；官方公钥列表在 8a 为空，所以带前缀的包一律导不进来；ID 与内置包相同的按 Schema 错误拒绝 | 其余未签名的包照常启用，只提醒 |
| V8 步骤 0 的补充 | — | 问题代码沿用 `RegexInvalid` / `RegexTooBig`，新加三个；`extract.threads` 不进项目层（项目层 12 个键），其余三个 `extract.*` 键留在项目层；`RulePack`、`Rule`、`Examples`、`Example`、`ExpectedNested`、`Dictionary`、`DictEntry` 不实现 `Debug` | command-api.md 第 11.2、11.8 节 |
| V9 规范值 | D95 第 4、5 点；ontology.md 2.6 | 命名空间不猜：规则用静态属性 `namespace` 给出，引擎在规范化之前把原始值拼成 `<namespace>:<值>`；形态本身指明平台的才补前缀，反向域名形态与裸数字返回 `NotDeterministic`。Keccak-256 用 `sha3`。非全局主机键的主机改用文档内作用域，不丢提及。座机：带区号的转 `+86` 加去前导 0 的区号加本地号码，分机不进规范值，没有区号的没有规范值 | ontology.md 2.2 的两格与“规范值的细则”已回写 |
| V10 签名里的小数 | D96 第 3 点：JCS | 载荷里的小数按 RFC 8785 第 3.2.2.3 节输出（`ryu-js`），NaN 与无穷大拒绝；审计事件仍不允许浮点；契约的 `Rule.confidence`、`Context.weight` 是 `f64` | |
| V11 续做的确认 | — | 不带上界的重复只判任意字符；PEM 正文用明确的字符类；五处偏离接受；公开增项 `LoadReport::ungated_rules` 与 `ENGINE_REVISION` | 写法约束在 rule-pack.md 第 13 节 |
| V12 | — | `service` 必须有端口；`vulnerability` 只认 CVE / CNVD / CNNVD；账号原文自带 `@系统` 时，`@` 之后是全局主机键就是系统标识，原文写明的优先于近邻锚点——原定留给 8b，引擎续做时已经实现（`ext_012_account_system_written_in_the_value_wins_over_neighbours`）。`ENGINE_REVISION` 现为 3（进规则集指纹，不进提及 ID） | |
| V13 | — | 只有加权词的上下文已修；域名校验器仍放过首尾是连字符的标签，8a 靠 `net.domain` 的 `exclude` 挡，收紧随 8b | |
| V14、V15 | — | 样例核对找不到期望的主提及算 `Missed`；身份证去掉数字之间的半角空格与 `-`（`canon_v` 仍为 1，黄金样例补了正负例）；匹配器拒绝不认识的字段（`deny_unknown_fields`）；内置包的样例值一律现场编写；真实日志上的收紧写法（前后缀并进抽取值再用 `exclude` 丢掉、银行卡首位限 2–6、账号词自成一词，每条收紧带负样例）写进 rule-pack.md 第 13 节 | 未处理两项：无格式密钥规则在日志上的误中随 8b 的降噪；Nosey Parker holdout 的长尾不再对着样例补 |

#### 2. 与正文不一致、裁决里没有的地方

1. D93 第 9 点：处理链里每次抽取尝试要列“规则集指纹前 12 位、提及数”。`ChainAttempt` 没有这两个字段，`doc show` 的处理链只列时间、阶段、代次、结果、原因、耗时；规则集指纹与按类型的提及数在 `doc show` 的“抽取”一节，是整份文档的。
2. D93 第 8 点：Ctrl-C。核心有中断标志（`ExtractRequest::interrupt`），中断的运行以 `interrupted` 收尾、运行中的任务放回队列（有测试）；CLI 没有装信号处理，所以现在 Ctrl-C 走的是进程被杀的路径（进行中的文档不提交，下次启动时恢复），接信号随 8b。8b 已接：`extract run` 执行前经平台层的 `interrupt::install` 装处理（Windows 的 Ctrl-C 与 Ctrl-Break，Unix 的 `SIGINT` 与 `SIGTERM`），标志经 `Engine::with_interrupt` 交给 `ExtractRequest::interrupt`；第一次只置标志、以 `interrupted` 收尾并以 130 退出，第二次立即以 130 结束进程；导入与解析（含解析之后的自动抽取）还没有中断机制，不装。分类阶段收到中断时（抽取阶段已经结束），进行中的分类照常提交，不再认领新任务，运行以 interrupted 收尾（合并前审查的修正：之前被当成正常完成，退出码 0）。
3. D94 第 1 点、D98 第 5、6 点：外部引用打出的文档标签 `source` 列写 `rule`（8a 的标签都是 `rule`），标签 ID 按 `external_ref` 计算、`rule` 列为空。D98 第 6 点说 `qr_code` 块也走 `Matcher::KeyValue`：没有实现，键值匹配器只跑 `key_value` 与 `metadata` 块。
4. D96 第 6 点：内置包 13 个文件里，8a 只有 5 个有内容（网络 16 条、身份 11、金融 1、凭据 161、组织 1，共 190 条规则、862 个样例，产出 15 个类型）；web、mobile、system、cloud、device、config、examples、preview 八个是空包，随 8b。`example_ranges` 的机制已实现（跨包按类型合并、命中封顶 0.3），但没有数据。
5. D97：8a 只有格式、空的数据文件（九个 `*.dict.toml`，`registry.toml` 的平台表为空）与两张表 `ext_dictionary` / `ext_project_dict`；`dict` 命令、两级词典、`match_keys` 随 8b。包里的词典只有 `kind = "keywords"` 一种被引擎使用。
6. D98 第 2 点：`clairmap_rules::noise` 的 `filters()` 在 8a 返回空切片，审计与 `ext_doc_state.suppressed` 恒为 0。
7. D98 第 3 点：“同一区间两个候选都在”有引擎与存储的用例（`ext_012_same_span_two_types_kept` 等）；六组具体的冲突样例里，IMEI、包名、web_path、文件系统路径的规则随 8b，8a 没有针对它们的用例。
8. D99 第 1 点：`mention list` 的类型筛选参数是 `--entity-type`，不是 `--type`；`rule check` / `rule import` 的输出多了 `ungated_rules`。`extract run` 失败时不带结果数据（解析命令的失败会带部分结果），只有“库由更新的程序写过”这一种情形照常成功并带 `unavailable`（D94 第 6 点）。
9. D100 第 1 点：噪声集在 `testdata/eval/noise/`（不是 `testdata/noise/`），8a 放的是 fmtkit 三个反例文件的副本，纯噪声集随 8b。公开语料评测给 manifest 加了三个扩展（`unscored_types`、`unscored_values`、`loose`）与阴性集的统计；`--dump-misses`、`--dump-mentions` 含语料里的值，只允许写 `target/`。
10. D100 第 3 点：`eval-extract --check --no-ocr` 在 CI 形态（调试版的 worker 与 xtask）用 190 条规则跑全语料约 1.9 分钟（Linux 测试机；Windows 开发机上更慢），在“3 分钟内”；预筛换掉之前一度是 4.4 分钟。
11. D101 第 2 点：相邻拼接只在同一父块下相邻的 `paragraph` / `text_line` / `code` 块之间，表格单元格、标题之间不拼。
12. D102 第 1 点的 8a 验收范围：EXT-001（吞吐）、EXT-002（质量门槛）、EXT-012（仲裁）三行仍是待验收，理由在 docs/acceptance/M1.md。

#### 3. 技术验证 V1–V6 的结果（Linux 测试机，2 核；数字来自各轨道的报告与集成分支上的一次 `cargo xtask ci`）

| 编号 | 通过标准 | 结果 | 结论 |
|---|---|---|---|
| V1 单核吞吐 | D101 第 6 点：全部内置包加 1 万词的关键词词典 ≥ 10 MB/s（**修订（D189，协调方 2026-12-13）**：不再沿用，EXT-001 的目标定为单线程 ≥ 0.5 MiB/s，见 rule-pack.md 第 9.7 节） | `cargo xtask bench-extract`（release，64 MiB 合成文本、1 万词条、全部内置包，单线程）106 条规则时约 1.9 MiB/s，190 条规则时 1.39 MiB/s（机器同时有别的轨道在跑，数字的噪声约 ±30%）。五个公开的真实日志集（数据不入库）1.7–3.8 MiB/s。各包单独跑时 network 占时间最多（约 29%），关键词词典约 15% | 未达标。190 条规则下的时间分布：正则匹配约 27%（十六进制密集的日志上约 75%，单条复杂正则的惰性 DFA 也在反复重建状态），提及 ID 的 SHA-256 约 9%（不开 `sha2` 的 `asm` 特性：它在 MSVC 上不可用；公式没有文档级的公共前缀，复用中间状态省不了压缩次数），门控与关键词自动机约 8%，分配约 6%。再往下要动规则写法：IPv6 与 CIDR 的多分支计数写法、只有字符类的哈希与云密钥规则（没有门控，也筛不掉）、每块必跑的域名规则，随 8b 的降噪一起改。D101 第 6 点的后半（抽取总耗时不超过解析的 20%）也没有达到：全语料的非 OCR 部分，release 下 106 条规则时解析 18.0 秒、抽取 36.5 秒；CI 形态（调试构建）下 190 条规则时解析 36.9 秒、抽取 69.5 秒（预筛换掉之前是 221.9 秒） |
| V2 IDNA | 两个平台都能编译，UTS-46 测试向量全过 | `idna` 1.x 与 `idna_adapter` 在 Linux（glibc 的开发与发布构建）可用（`ext_007_idna_and_matching_dependencies_are_usable`）；`clairmap-rules` 不进 worker，musl 不涉及；Windows 上的构建由 Windows 轨道做。UTS-46 的官方测试向量没有跑，只有自己的用例（`ext_007_domain_idn_and_wildcard` 等） | 部分完成：测试向量待补（8b 已补，见第 6 节） |
| V3 提及批量写入 | 写入低于匹配耗时的一半 | 5 万行单事务 4.97 秒（调试构建，未优化），主库文件增长 22,470,656 字节，每条提及 449 字节；同样的 5 万行无变化重写 0.51 秒 | 无法判定：没有发布构建下的数字。按调试构建折算约 1 万行/秒，而匹配在 release 下每秒产出约 4.7 万个候选；建议在 release 下重量（`cargo test -p clairmap-core v3_bulk_write -- --ignored --nocapture`）。8b 已在 release 下补量，见第 6 节 |
| V4 YARA 引擎 | 见 D92 两个落点 | 调研结论已记（boreal）；Linux 真机上锁死后的系统调用、Windows 下的构建与沙箱矩阵随 8b 的 YARA 轨道与 Windows 轨道 | 未做（8b） |
| V5 每份文档的内存 | 两个抽取线程不超过 1 GB | 两份各 16 MiB 的文档、每页至多 8 MiB、每 2 毫秒采样常驻内存：1 线程 37 → 57 MiB（+20），2 线程 39 → 75 MiB（+36）；单会话处理 64 MiB 时峰值常驻 521 MB（超过 32 MiB 的单份文档在缓冲压缩时下标越界的缺陷已修，回归用例 `ext_001_compaction_between_units_keeps_buffer_indices_valid`） | 通过（余量很大） |
| V6 用户包最坏情况 | 加载 < 5 秒、编译内存 < 256 MB | 没有量过；限额逐项有测试（`ext_004_user_pack_limits`、`ext_005_limits_follow_adr_0039_d96`） | 未做：建议按 V3 的办法加一条忽略的手工用例。8b 已做（b5 量出超限，b7 加预算后重量），见第 6 节 |

#### 4. 门槛的首次基线（D100 第 2 点；★ 待用户定）

基线文件 `testdata/eval/extract-baseline.json`（190 条规则，`cargo xtask eval-extract --no-ocr`，语料 `testdata/corpus` 的非 OCR 部分；只有类型、计数与比率）：

- 合计：埋入 13,774、命中 6,144，召回 44.6%；提及 89,501、对得上 10,205，精确率 11.4%。有规则的 15 个类型：埋入 8,394、命中 6,144，召回 73.2%。
- 按类型：达到 80% 的是 private_key 98.2%、mac 97.5%、email 95.0%、cidr 93.3%、connection_string 91.1%、ip 90.9%、uscc 84.6%、domain 83.6%；没有达到的是 phone 78.4%、bank_card 65.1%、url 60.9%、credential 54.8%、password_hash 49.4%、id_card 73.2%、access_key 27.0%。
- 带 OCR 的同一语料（`cargo xtask eval-extract --ocr-models <目录>`，发布构建，Windows；只出报告，不进基线）：有规则的 15 个类型命中 6,629，召回 79.0%（全部类型 48.1%，精确率 11.9%）。受益的是值常出现在截图与扫描件里的类型：id_card 73.2% → 88.4%、bank_card 65.1% → 81.0%、phone 78.4% → 87.4%、ip 90.9% → 97.5%、uscc 84.6% → 87.0%、credential 54.8% → 57.2%；解析（含 OCR）1,179 秒、抽取 8.1 秒。产品里抽取读的是解析结果，OCR 出来的文字同样参与抽取，所以这一组更接近产品的实际表现；CI 回归与基线不做 OCR，是因为模型不在仓库里、带 OCR 的一遍要二十分钟。
- 噪声集：秘密类型（credential、private_key、access_key、connection_string、password_hash、webhook）误报 0；domain 36 个、ip 4 个、url 1 个，来自 fmtkit 反例文件里本就存在的少量资产，纯噪声集随 8b。
- 公开语料（数据不入库；转换脚本在 `testdata/tools/pubeval/`）：中文 PII 基准上，有规则的类型召回 dev / holdout 100% / 100%（正式文体）、99.9% / 99.5%（聊天）；两套开源秘密扫描器的规则样例上 dev 97.1% / holdout 62.9%（Nosey Parker，按 dev 的样例调过规则，有过拟合，holdout 才是参考值）；五个真实日志集上凭据、手机号、银行卡、身份证四类误报 0。
- 结论：建议门槛（有规则的类型合计召回 ≥ 90%、埋入数 ≥ 50 的类型各自 ≥ 80%、合计精确率 ≥ 80%）**都没有达到**。不做 OCR 的口径下，召回的缺口按归因主要是：只存在于图片与 PDF 里的值（`--no-ocr` 跳过；带 OCR 时合计召回从 73.2% 升到 79.0%，仍不到 90%）、没有表头或键名提示的表格单元、person / account / host / organization / business_system / department / certificate 七个类型在本阶段没有规则（5,380 个埋入值，随 8b）。精确率的口径偏严：语料里没有标注的真实值也算误报，domain 与 ip 的提及数远多于埋入数。
- CI 回归按下降幅度把关（合计召回或精确率下降超过 1 个百分点、埋入数 ≥ 30 的类型召回下降超过 3 个百分点即失败），首次运行通过；门槛本身只在报告里标注。

#### 5. 遗留事项

- 用户定 EXT-001 的吞吐目标与 D100 的门槛之后，重写基线、改 EXT-001 / EXT-002 / EXT-006 的验收行。
- V3、V6 在 release 下补量；V2 的 UTS-46 官方测试向量待补。（三项都已在 8b 补上，见第 6 节。）
- 吞吐：按上面 V1 一行列的规则写法逐条改（改规则会动评测基线，与 8b 的降噪一起做）；门控与关键词自动机换更快的实现是再下一步。
- 公开语料评测报出、尚未处理的引擎与规范问题：表格单元拿不到表头或行上下文（无标签单元里的口令规则层无法判定）；URL 的 userinfo 里明文 `#` 被当成片段起点；域名只产出主机 FQDN、不推导可注册域名；一条在单块里能命中的 Oracle thin 连接串在整份 docx 里漏检。
- 留给 8b 收尾的文档：sandbox.md 第 12 节的任务种类（`extract`、`classify`）与 `yara` 种类。

#### 6. 8b 的实现回写（2026-12-08；起草，主会话定稿）

8b 的各轨道已合入 `s8/integration`：内置包补全与新类型样本（b1）、词典与平台注册表（b2）、降噪与示例值包与噪声集（b3）、YARA 分类（b4）、规范化的修正（b5）、用户包的编译预算（b7）、集成后的规则补齐与标注（b8）、公开语料第二批（b9）、Ctrl-C。规范已按实现回写：rule-pack.md 第 1、4、5、9.5、11、12 节，sandbox.md 第 7.1、8.3、8.4、12 节，command-api.md 第 8、14 节，log-events.md 第 3 节，storage.md 第 6.3.6 节，ontology.md 2.4。

**裁决 V16–V19 的落实**

| 裁决 | 实际怎么做 | 备注 |
|---|---|---|
| V16 外部引用的标签、处理链不带指纹与提及数 | 接受现状：外部引用的文档标签 `source = rule`、规则列为空、标签 ID 按 `external_ref` 算；处理链的每次抽取尝试只有时间、阶段、代次、结果、原因、耗时 | 规范按现状写，不加取值、不加字段 |
| V16 `qr_code` 走 `KeyValue` | 已实现（b5）：按内容拆成键值（WIFI、MECARD、vCard、otpauth），值去转义后进规范化，`raw` 保留原文写法；六条内置规则（`wifi.psk`、`otpauth.seed`、`vcard.tel`、`vcard.email`、`mecard.url`、`vcard.url`）随 b8 进包 | rule-pack.md 第 4 节 |
| V16 七个没有规则的类型 | 只写有确定性线索的规则；M1 新增的 9 个类型（service、web_path、app_id、mini_program、official_account、social_account、mobile_app、public_key、filing_number）都有了规则，新样本目录 `testdata/extract-samples/`（44 个文件、621 个埋设值）。这七个类型都有了带确定性线索的规则（共 48 条，在 `system`、`config`、`device` 包里），自造语料上召回仍很低——account 32.0%、organization 19.2%、host 12.6%、person 12.5%，certificate、department、business_system 约 1%——主因是引擎拿不到表格的表头或行上下文、键值取不到键路径里的值 | 留给引擎的后续切片 |
| V16 吞吐的规则写法改造 | b3 改写了 8a 五个包里的 IPv6 / CIDR 多分支、纯字符类的哈希与云密钥、每块必跑的域名规则，规则改造本身 +1–2%，十个降噪过滤器占 −6% | 吞吐见下面“数字” |
| V16 规范化的遗留 | b5：URL 规范值删跟踪参数；域名标签首尾是连字符的判无效，另拒嵌套 A 标签；UTS-46 官方向量已跑（6,389 行里照期望核对 6,190 行、按关着的选项跳过 174 行、多拦 23 行）；`userinfo` 里的 `#` 不改（符合 WHATWG），漏掉的口令由 b8 的 `cred.url-userinfo-password` 补 | `canon_v` 仍为 1。各类型的规范值规则随该类型所在阶段冻结：canon v1 在 M1 验收前仍可改，改动随黄金样例一起提交（b5 改了 URL 的跟踪参数与域名的首尾连字符）；M1 发布后再改冻结规则必须升 canon_v |
| V17 Ctrl-C | 已接 `extract run`：第一次只置标志、以 `interrupted` 收尾、退出码 130（`SIGTERM` 143），第二次立即退出；导入、解析与解析后的自动抽取不接 | 用户已过目；传到子 worker 的手工核对见“遗留” |
| V18 门槛 | 暂不定：**评测门槛与吞吐目标待用户定**。CI 只按下降幅度把关（合计召回或精确率下降超过 1 个百分点、埋入数 ≥ 30 的类型召回下降超过 3 个百分点即失败），门槛只在报告里标注；需求清单的 EXT-001、EXT-006、EXT-008、ARC-012 的目标值本轮不动 | 主会话带全量评测的数字再请用户定 |
| V18 公开语料 | 数据不入库，只入转换脚本（`testdata/tools/pubeval/`，第二批是 openpii 中文子集与 Samsung CredData 的脚本）；PRISM（GPL）不用；Nemotron-PII 暂不下 | 公开语料的数字见下面 |
| V18 标注与本体不一致 | 以本体为准，改标注（b8，200 条）：可逆密文 `password_hash` → `credential` + `storage = obfuscated` 188 条（远程工具 84、网络设备配置 104），Apple Team ID 的规范值小写 1 条，小程序名称去括注 11 条；规则跟着出同样的值（小程序的三条规则），并补了 `cfg.securecrt-password` 的改写与 `cfg.mobaxterm-password` | 用户已过目、接受：b4 的 `Reason::YaraCompile`、规则停用后 `yara` 标签保留、每串至多 100 万个匹配；b2 的公共后缀全表（MPL-2.0，记进许可待办） |
| V19 用户包的编译预算（V6） | b7：用户包的编译结果预算 32 MiB、单条 `size_limit` 512 KiB、一条正则只解析一次；预算用完报 `pack_over_budget`（契约加枚举值），与其他正则编译错误一样拒绝导入（不扩成“可导入、不能启用”）；限额映射修正后 `size_limit` 是 NFA 的限额、`dfa_size_limit` 是匹配时惰性 DFA 的缓存容量 | 装配层跨包的总预算不在 M1 做，见“遗留” |

**与正文不一致之处**（8b 新增的，正文的决定不改；8a 的见第 2 节）

- D97 第 2 点（同一 ID 版本高者生效）：版本相同时**项目层生效**，项目层可以压过全局层与内置的同版本词典。
- D97 第 3 点（`dict import` 全局或 `--project`）：开关是 `--to-project` / `--from-project`（`--project` 已是每个命令选项目的参数）；项目层的导入与删除记在**项目链**，全局层的记在全局链。
- 裁决 V5（关键词自动机“全局与项目各一个自动机”）：没做。三层先按 ID 合并，每个关键词词典合成一条规则（`dict/<词典 ID>`），进同一组分片的门控自动机。

**数字**（Linux 测试机，2 核，release；来自各轨道的报告，噪声约 ±30%）

- **V4 YARA（落点 B，boreal 1.4.0）**：`yara` 种类与其他种类一样锁死，不关任何缓解策略，Linux 的 seccomp 白名单没有为它增加调用（只跑引擎时 mmap、munmap、brk、getrandom；真实锁死后的静态 musl worker 在 hello 之后只有 read、write、getrandom、mmap、munmap、exit_group）。worker 体积 22,950,296 → 25,168,352 字节（+2,218,056 字节，+9.7%）。编译与扫描（每档单独一个进程；“典型规则”是每条两个文本串、一个正则、一个十六进制串）：10 条编译 3.6 毫秒、扫 1 MiB 0.67 毫秒；100 条 16 毫秒、0.75 毫秒、100 MiB 78 毫秒；1,000 条 154 毫秒、峰值常驻 12.4 MiB、扫 1 MiB 2.1 毫秒、100 MiB 204 毫秒。这台机器上核心进程加固后的实测等级是 **L2、没有缺失项**；Windows 上的构建与等级**待补**（由 PR 上的 GitHub CI 与 Windows 开发机承担）。与调研时的差别：Linux 上 1,000 条编译 154 毫秒（调研 28 毫秒）、扫描约 490 MB/s（调研 300–490 MB/s）、体积 +2.1 MiB（调研约 +2.8 MiB）。
- **V6 用户包最坏情况（b7 修正后）**：预算装满的包（471 条、约 31 MiB）加载 1.8–2.0 秒、峰值常驻 53 MiB，**在“加载 < 5 秒、编译内存 < 256 MiB”之内**；超预算的包都在 0.6 秒内被拒：2,000 条 × 1.2 KiB 正则 6.76 秒 / 272 MiB → 0.57 秒整包不加载，1,087 条 × 4 KiB 10.03 秒 / 375 MiB → 0.46 秒，嵌套有界重复 2,000 条 0.10 秒；关键词 10 万词条 0.49 秒，词典 10 万词条 0.48 秒 / 189 MiB。预算的来历：内置包 960 条正则的编译结果合计 61,724 KiB，其中不超过 256 KiB 的 887 条合计 22,096 KiB，预算取它的约 1.5 倍。
- **V2**：UTS-46 官方测试向量已跑，通过标准达到。**V3**（提及批量写入在 release 下的数字，Linux 测试机，2026-12-08）：5 万行提及在一个事务里写入 3.28 秒，库增长约 21.4 MiB（每条 449 字节）；同样 5 万行无变化重写 0.23 秒（`cargo test -p clairmap-core v3_bulk_write --release -- --ignored --nocapture`）。结论：满足“写入不是瓶颈（低于匹配耗时的一半）”。这是按自造语料折算的，不是单独计时：一次全量抽取落库 93,676 条提及，按上面的速度折合写入约 6 秒，约占抽取总耗时（96 秒）的 6%，低于匹配耗时的一半。
- **词典规模下的吞吐（b2）**：`bench-extract`，64 MiB 合成文本、单线程：1 万词条 1.29 MiB/s（49.5 秒），10 万词条 1.16 MiB/s，不带词条 1.47 MiB/s；1 万词条约占扫描时间的 14%。V5 的“10 万词条构建 ≤ 3 秒、自动机 ≤ 32 MiB”里，构建时间达到了（10 万词条的词典 TOML 加载并编译 0.48 秒；这个数取自 b7 的 V6 手工用例，b2 只在调试构建下量过 1 万词条的 0.68 秒），自动机的内存没有单独量（进程峰值含文本、IR 与候选）。
- **吞吐（b3 之后）**：内置包全部加 1 万词条的关键词词典，**1.23–1.27 MiB/s**，离 ★ S2 提议的单核 10 MiB/s 很远。各包占比（4 MiB）：network 28.0%、credential 24.3%、identity 17.6%、关键词词典 12.0%、finance 9.2%、org 8.8%；规则各自扫全文（b3 量时是 190 条启用规则，现在是 423 条），全部停用时的固定开销折合 13.2 MiB/s；时间分布约正则 30%、门控 11%、提及 ID 的 SHA-256 9%、分配 6%。靠改写单条规则到不了目标，要合并同形态规则（IPv4 / IPv6 / CIDR 各一条、在代码里分类）或做跨规则的联合预筛。“抽取总耗时不超过解析的 20%”同样没有达到。
- **降噪的效果（b3；各过滤器的计数取集成分支的全量评测，已含合并后的两处修正：紧跟在 `Cookie:` / `Set-Cookie:` 之后的值不压，`xml_namespace_uri` 也管网址里的路径）**：自造语料与噪声集上各过滤器压掉的候选——`java_package` 5,028 / 496、`filename_like_domain` 3,084 / 483、`version_like_ip` 16 / 534、`hash_like_identifier` 2 / 48、`xml_namespace_uri` 3 / 48、`hash_like_commit` 0 / 3、`fs_path_like_web_path` 1 / 0；`time_like_port`、`exclusion_table`、`placeholder` 在两处都是 0（前一类没有规则产出候选，后两类只标注）。语料上合计压掉 8,134 个候选。b3 合入时的对照（190 条启用规则）：**召回逐类型没有变化**；提及 89,501 → 80,696，精确率 11.4% → 12.7%，domain 的提及 17,368 → 8,580。噪声集上剩下的误报主要是表格里的四段版本号（10 个）、产品名后面的版本号（3 个）、不在平台自有词典里的厂商文档域名（4 个）与配置键名（5 个）。
- **自造语料（`testdata/corpus`，`--no-ocr`，规则与 eb240d2 相同，b8 报告）**：合计召回 **52.5%**、精确率 **12.8%**；credential 埋入 2,026、召回 58.8%、精确率 58.1%；password_hash 埋入 154、召回 87.7%、精确率 27.5%（改标后同一区间的多类型候选没有仲裁，精确率降了 6.8 个百分点）。
- **噪声集（`testdata/eval/noise/`，65 个文件，IR 204 KB）**：秘密类型误报 **0**；account 2、domain 5、host 8、ip 13、service 15、url 4，每 10 KB 分别 0.10、0.25、0.40、0.65、0.75、0.20；**web_path 142 个，每 10 KB 7.12**（b1 的路径规则进包后出现，没有达到“其余每 10 KB ≤ 1”）；真值 203 条全中，示例值 117 条与平台自有域名 216 条不算误报。（b3 合入时的数字是 domain 5、ip 13、url 4、真值 199 条。）
- **公开语料（数据不入库）**：中文 PII 基准上有规则的类型召回 dev / holdout 是正式 100% / 100%、聊天 99.9% / 99.5%（a8，见第 5 节）；Samsung CredData 上 credential 的召回 dev 41.1% / holdout 24.1%、access_key 50.0% / 56.5%、private_key 28.6% / 75.9%（b9）；openpii 中文子集上大陆写法的比例很低（手机 1.9%、身份证 0、银行卡过 Luhn 的 10.2%），email 召回约 70%、phone 77–85%。
- **结论**：建议的门槛（有规则的类型合计召回 ≥ 90%、埋入数 ≥ 50 的类型各自 ≥ 80%、合计精确率 ≥ 80%）与噪声集的目标（秘密类型 0，其余每 10 KB ≤ 1）里，噪声集只有“秘密类型 0”这一半达到了（web_path 每 10 KB 7.12 个，没到 ≤ 1），召回与精确率都没有达到。**门槛与吞吐目标待用户定。**

**8b 之后的借鉴（s8-b10，2026-12-08）**

借鉴开源扫描器补规则与降噪，经两路审查后修正合入：

- **规则级熵值下限 `min_entropy`**（契约 `Rule` 的可选字段，0–8 bit/字符，`rule show` 显示）：不到下限的候选丢弃、计进 `dropped_invalid`；声明 `partial` 的候选与号码类的掩码值不检查。只用于没有格式前缀的长密钥与令牌（云厂商的 SecretKey、配置里的 AccessKey、口令哈希的语境规则等）；n 个字符的值熵最多 log2(n)，口令类规则不设下限（审查发现它会挡掉 `admin888`、`secret123` 这类正要报的弱口令，改用 `exclude` 挡占位值）。
- **六个降噪过滤器**（见 D98 第 2 点）：两个压掉、四个按示例值裁决。审查后收紧了两处，避免压掉真实弱口令：`code_reference` 只把“像代码的标识符”（带 `.` 或 `_`、或不含数字的小驼峰）后接括号当调用，括号后紧跟非 ASCII 的（`admin(默认)`）不算，访问密钥不看调用；`sequential_value` 对凭据只认至少 20 个字符的字母表或十六进制顺序串，键盘串与短周期重复（`1qaz2wsx3edc`、`123123123123`）只对访问密钥与口令哈希生效。
- **规则**：内置包 471 → 532 条（启用 423 → 484 条，其余是 preview 包里按阶段停用的）。服务商令牌与 API Key 按 gitleaks 的格式改写（可单独调用接口的 API Key 按本体归 `access_key`、`key_kind = api_key`，公开的浏览器端密钥与 Flutterwave 公钥不当秘密）；国内 SaaS 凭据：企业微信参照 HaE 的关键词写成完整规则，钉钉、飞书、微信按公开格式自写；文件里固定位置的凭据（组策略首选项 `cpassword`、FileZilla、VNC、McAfee SiteList、mRemoteNG、WinSCP、kubeconfig）只借 Nemesis 的思路、规则自写，可逆混淆的值 `storage = obfuscated`，与按键名后缀匹配的 `cred.config-password` 命中同一区间时按置信度胜出；SQL Server 口令哈希；web 包补脚本里发请求的接口路径（参照 HaE 的 Linkfinder 思路重写，调用写进正则前缀）。长令牌的上界交给 `max_len`（引擎对超长的候选整条放弃、计 `dropped_oversize`，不截断），正则里不写大的有界重复。
- **来源与许可**：gitleaks（MIT）、detect-secrets（Apache-2.0）、CredSweeper（MIT）、HaE（Apache-2.0）——按本仓库写法改写，规则与过滤器里注明出处；Nemesis（BSD-3-Clause）只借思路，没有取得源码，规则自写。
- **`ENGINE_REVISION` 4 → 5**：新过滤器与熵值下限改变了同一输入的产出，规则集指纹随之变化，已有项目的抽取结果按指纹算作过期、需要重抽。
- **语料标注按本体修正**：云密钥的秘密半边、令牌与对称密钥从 `access_key` 改为 `credential`，WireGuard 私钥改为 `private_key`；只改了 manifest，语料生成脚本未同步（与 V18 的做法一致）。
- **评测**（自造语料，`--no-ocr`，修正后重写了 `testdata/eval/extract-baseline.json`）：按修正后的标注，修正前后各类型召回不变——合计 53.1%（7309 / 13774），access_key 61.0%、credential 58.4%、private_key 98.4%、password_hash 87.7%；credential 的提及 1781 → 1824、精确率 75.6% → 73.8%（口令类规则去掉熵值下限、新增按键名存取的口令规则）；合计精确率 13.0%。噪声集上秘密类型误报仍为 0，web_path 仍是 142 个、每 10 KB 7.12（来自 b1 的路径规则，见遗留）。

**遗留事项**

- 吞吐 1.25 MiB/s，未达 10 MiB/s 的提议目标：要合并同形态规则或做跨规则的联合预筛。
- 同一区间上 `credential`（`storage = obfuscated`）与 `password_hash` 的仲裁，归切片 9。
- RDP 连接文件里的 DPAPI 密文不进 IR（连接解析器只给一条“含加密存储的凭据”的元数据），规则无从命中；要抽到得改解析器。
- `__biz` 的规范值形态未定（`canonical_app_id` 对它返回 `Invalid`，草稿被丢弃），`wx_biz` 只登记进词表、没有规则用它。
- 语料生成脚本（`testdata/generators/`）仍把可逆密文生成为 `password_hash`（约 30 处），重跑会回到旧标注；这次只改了 manifest。
- 装配层跨包的总预算：预算按包算，64 个导入包各顶到 32 MiB 时装配合计仍可到约 2 GiB；不在 M1 做。
- 第三方规则来源的声明（许可与出处）待统一核对；公共后缀全表是 MPL-2.0，记进许可待办。
- 第三方许可的署名文件待补：8b 之后借鉴的 gitleaks（MIT）、detect-secrets（Apache-2.0）、CredSweeper（MIT）、HaE（Apache-2.0）在规则与代码注释里注明了出处，随发布的署名文件（NOTICE / 第三方许可清单）还没有。
- Ctrl-C 传到子 worker 的手工核对没做：终端的 Ctrl-C 也会送到同一控制台或前台进程组里的子进程，`classify` 的 worker 可能被一并结束而把任务记成失败而不是中断。
- 噪声集上 web_path 每 10 KB 7.12 个误报（142 个，占噪声集全部误报 189 个的四分之三；成因没有分析）：定了噪声集的门槛之后处理。
- 已知漏检与误报（引擎与规范化的后续、公开语料报出的形态；是后续切片与调规则的输入，不阻塞 8b）：表格单元拿不到表头或行上下文、键值取不到键路径里的值、XML / plist 的键与值配不成对、没有锚点时丢不掉未绑定的 service；“名字 版本号”不改写成 `name@version`；IMSI 不带标签会被推断成 IMEI；软著号、电信许可、等备编号判 `Invalid`；`cve` 校验器不认 CNVD / CNNVD；H3C `$c$3$` 可逆密文没有规则；公开语料上：全大写或单字符本地部分的邮箱、4 位区号的手机号、UUID 形态的会话标识被当成 credential、大写环境变量名后面没加引号的短口令；CredData 上 F 行误报最多的三条规则（`cred.sql-password-key`、`cred.password-en`、`cred.config-password`）没深挖。
- 词表与契约的建议：重复词条的专门问题代码（现在复用 `DuplicateRule`）、词典的 doctor 代号（现在沿用 `RULE_PACK_INVALID`）、`ExtractStatus` 带被跳过的词典、`doc show` 的 `extraction` 一节带 `yara_digest`。
- 待补：Windows 上 `yara` 种类的构建、实测等级与沙箱矩阵（由 PR 上的 GitHub CI 与之后的手工验收补）。
