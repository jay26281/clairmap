# Changelog

本文件记录所有值得注意的变更。格式遵循 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/)，版本号遵循[语义化版本](https://semver.org/lang/zh-CN/)。

## [Unreleased]

### Added
- 识别相邻两行写出的凭据名和值。提及数达到上限、留不下更多凭据时，回执会提醒还有内容没抽完。
- 正文里像 `DB_PASSWORD=...` 这样带前缀、没加引号的口令，只要值的边界清楚就能识别。明确写成口令的短数字也会检查。换新版后按提示重抽，同一个口令多识别出一处时，已处置的发现可能显示为复现。
- `doc reparse-changed` 和桌面列出旧读法的加密 PDF、RDP 资料，可逐份重新解析。等待新口令时，重抽仍可使用最后一次读成功的内容。
- `finding run` 的回执列出这一趟哪些风险没了、变了、新出来，先列没了的和降级的，最多 20 条，另给总数；中途停下的只列到停下为止，接着跑的另列。其余用 `clairmap finding list --include-gone` 看。
- 风险重算：证据较多的批次按发现分段提交，中段释放写锁并保留待办，最后一段再收尾，准备工作在拿锁前完成，锁内只应用已核对的结果，支持中断续算与中段处置。
- 私钥现在会进入发现清单。含原值导出会带上私钥原文，要交给别人的资料请选择 `--without-values`；旧项目升级后依次运行 `clairmap extract run --stale`、`clairmap pipeline run`、`clairmap finding run --all` 核一遍风险。
- 已知限制：Word 里每行单独一个段落的私钥、INI 里只贴私钥而没有键名、同一份 INI 里混着正文和私钥，以及 PDF 文本层把私钥拆成逐行文本块的写法，目前可能认不出。
- 文档里举例用的私钥，旁边写了“示例”也照样按高危列出。确实是示例的，请按误报处置。
- 导入与 `doc reparse` 可指定把制表符分隔的 `.txt`（以及没有扩展名的文件）按表格读：`--read-as table`，撤回写 `--read-as auto`，省略则沿用已有的选择；命令行、MCP 与桌面都可用（桌面导入面板有勾选项，资料页有“按表格重新解析”与“改回文本”）。读法真的变了才重新解析；回执、`batch show` 与 `doc show` 写明按表格读了几份、几份还没读完、哪些没有起作用、怎样改回，只有第一列有内容的会提醒口令、私钥可能认不出。改过读法后，依据旧读法做的位置选择不再生效，并说明原因（D201）。改读法会重新解析，而重新解析会让这份资料上人工登记的人员失效：先列出名单，确认才做，做完可以重新登记。表格超过 2 万格（或 2 万条提及）时图谱放不下，它的风险不会更新；以前发布过的，写着同一口令的别的资料也会停住。指定时当场提醒，给出改回的命令和每份大约拆成多少行（按内容最密的一段算，照着拆每份都放得下），没改回来以前 `pipeline status`、风险清单与桌面一直写明是哪一份、连累几份。正在重新处理的写“正在重新处理”，别的失败指向失败项；有这样的资料时桌面不写“已全部处理完”。
- 界面：只剩摘要补齐或索引扫描时，顶栏与后台任务面板写“正在整理图谱总览”这类说明，不再写“处理中 N / N”；资料检视器的“子件里的实体”分出本件与仅在子件里的实体数，按类型只数仅在子件里的。
- 界面：图谱的项目总览渐进加载——首页到了先按大类画出，续页、实体与边逐步补上，加载期间可随时操作，切走页面就不再发后续请求；526 份资料的项目首屏出图从约 47 秒降到约 4.5 秒。
- 界面（银行试用复测）：资料列表的筛选结果不再被先发出的旧结果覆盖；Windows 换行的文本不再满屏 `\x0D`；检视器里作用域未定的账号只写用户名；压缩包成员名不再被挤成一列；窄窗口打开资料时先收起导航栏给阅读器腾地方。
- 界面：资料与实体行上的发现标识（最高严重度的圆点，悬停看各级条数）、资料检视器与实体详情里的“发现”一节、项目首页的风险发现卡，以及发现清单的导出（CSV / JSON，按发现或按证据，缺省含原值、可选不含）。
- 界面：风险发现页——按严重度与类型分组计数、按状态 / 档位 / 模型来源 / 示例值（D190）筛选与排序，详情给出严重度与评分因子、置信度信号、影响范围、可跳原文的证据、处置建议与处置历史，可单条或批量处置（确认、已处置、误报、接受风险、恢复），首次风险分析与按新规则重算由用户点了才开始。
- 设计：跨文件关联账号与口令（ADR-0054，D191–D198，协调方 2026-12-14 定）。账号在一份资料、口令在另一份资料且只写了目标、账号类型与用途时，按三者在项目内精确且唯一地对应，出标明跨文件推断、带置信度（不进高档）的 `uses_credential` 候选；名称与用途只以项目密钥下的匹配键比较、不复制原文；多候选各出低档候选，驳回后其余按剩余个数重判，不设确认后发布。需求清单升 v0.30（新增 GRF-009，修订 GRF-001、EXT-005）；ontology.md、rule-pack.md（新增 `describes`）、structured-extraction.md、command-api.md 同步。只改文档，实现待排期。
- 界面：图谱只剩失败项时（投影状态 `failed`），实体页、图谱页写“N 项处理失败”并可直接打开后台任务面板里图谱段的失败项看原因、重试，不再写“后台自动整理”。
- 界面：老项目升级后导航摘要由后台推进自己补齐（`summary_pending` 算作可推进），补齐后导航自动刷新；分面的显示名改用核心给的，批次时间按本地时间显示。
- 界面：规则换版后提示“规则已变、N 份待重抽”并可在实体页、图谱页与后台任务面板里点“开始重抽”同意；顶栏不再把等你同意的事写成“已全部处理完”。
- 界面：实体页口令关联的账号不再按显示值去重，带上所属系统显示（如 `mro_app @ mro-db01`），作用域未定时照实列出（gui.md 第 13.32 节）。
- 界面：接上核心的实体查找、排序与凭据关联（去掉界面只扫前 2000 个的限制），容器的子件实体汇总含全部子孙，选一整行问模型，检索命中显示上下文与“修订”标记（试用评测第 4 节第 4、5、8、9 条；gui.md 第 13.31 节）。
- 界面：资料导航、设置分类接上核心的 `doc.facets`、`class.list`、`doc.classify`（不再只在模拟构建里出现），检视器“出处”页加上“分类”一栏（类别、敏感级别、标签，各带来源与依据）。
- 界面：资料页的导航栏（原始目录树与分面计数）、多选与“设置分类…”、导入面板的批次类别与标签，以及设置页“性能”分区的高吞吐模式开关与顶栏标识；核心的 `doc.facets` 等开放前用走查构建的模拟来源（gui.md 第 13.24 节）。
- 界面：问答从别处带着“关于”来问时缺省开新会话（可改为接在上一个会话后），等待阶段改称“等待模型回应”并说明原因，进行中的用时正常计时（试用评测第 4 节第 8 条；gui.md 第 13.30 节）。
- 界面：资料页离开后再回来，保留筛选、打开的资料、页码与滚动位置（试用评测第 4 节第 6 条；gui.md 第 13.29 节）。
- 界面：实体页按值找（命令框也能找实体）、排序，口令与密钥的行下直接给出所属的主机与账号（试用评测第 4 节第 5 条；gui.md 第 13.28 节）。
- 界面：按试用评测修阅读器与概览，包括容器的“子件里的实体”、表格不在主机名与 IP 中间折行并可拖动调列宽、摘录不再显示 `\x0D`、图谱总览标题的关系数、概览按价值排实体类型（gui.md 第 13.27 节）。
- 界面：阅读器对大文档按块窗口读取与渲染（至多 3000 块、约 150 万字），滚动时向两头接着读，跳到检索命中、证据与引用时直接读目标附近（PRV-004）；拖入的文件在不能导入时给出提示（ING-015；gui.md 第 13.26 节）。
- 界面：后台任务面板（流水线各段的进度、等待条件与失败项）、顶栏的总进度、检索页的索引进度与实体页的图谱进度提示，以及后台推进与前台写命令的让行；核心的 `pipeline.*` 开放前用走查构建的模拟来源（gui.md 第 13.24 节）。
- ADR-0052 的契约（契约先行，命令待核心线实现）：新契约文件 `pipeline.rs`（`cli.pipeline-status / run / failures / retry` 的参数与输出，段、状态、计数单位、等待条件、索引失败原因的枚举，`until` 参数的取值）、`navigation.rs`（`cli.doc-facets*`、格式大类与扩展名的映射表）、`classify.rs`（`cli.class-list*`、`cli.doc-classify*`、内置 12 类分类表与敏感级别）；`import` 加 `until`、`category`、`tag`，`parse run`、`doc reparse`、`password add` 加 `until`，`note add` 加 `category`、`tag`，`doc list` 加格式大类、目录、所含实体、标签、类别、敏感级别的筛选，Schema 随之更新。核心里这些字段登记为“尚未开放”：命令行没有对应参数，调用时给了以 `USAGE` 拒绝；`ProgressPhase` 增加图谱投影与检索索引两个阶段（CLI 与界面补了显示分支）。
- 阅读器：跨过清单等行首标记的引用与证据区间也能高亮（按行对上显示文字），同一条引用或实体证据再点一次也重新钉住（gui.md 第 13.23 节）。
- M1 平台验收记录：Windows 10 22H2、Windows Server 2022、Ubuntu 22.04 / 24.04 的冒烟结果，以及 Linux 全量离线测试（`cargo xtask ci --full` 在只开回环的网络命名空间里离线跑）；PLT-003 与 PLT-012 的 Linux 行改为通过，Windows 离线另起待验收行。
- 阅读器的三处走查修正（gui.md 第 13.22 节）：跳进来时钉住的原文改用与选区不同的高亮，几秒后淡出、开始选文字时清掉；资料在别处更新或删除后，窗口重新获得焦点时提示并可重新载入；不同数据目录的界面实例分用各自的 WebView 数据目录。
- 阅读器里选中文字问模型（gui.md 第 13.21 节）：选区换成原字段的 UTF-8 字节区间，经 `doc locate` 取锚点后作为“关于”交给问答面板，只交锚点不交原文；超过 1024 字节、跨段或对不上原文时提示。
- 界面显示置信度档位与主要信号（gui.md 第 13.20 节，ADR-0051 D173）：资料检视器“本文的实体”可按高、中、低与无明细筛选；点中一处提及时显示核心给的档位、撑起分数的主要信号（中文名）、隐藏原因，以及同一行或同一表单的其他字段，点了在阅读器里跳过去；实体页每行显示档位（按 0.80 / 0.50 阈值从分数算），可按档位筛选（核心 `entity list --band`），详情里显示最强那条证据的主要信号；关系显示档位、主要信号与来自哪条记录，可跳到两端在原文里的位置。置信度统一显示三位小数（只在会换档时多保留几位）；信号按评分版本兼容，认不出的显示原名。
- 需求文档：需求解读与头脑风暴、需求清单 v0.5（定稿，184 条有效需求）、决策记录 D1–D16。
- M0 工程基线：
  - Cargo 工作区：`clairmap-contracts`（对外数据契约）、`clairmap-core`（核心引擎骨架）、`clairmap-cli`（CLI 适配层）、`xtask`（开发任务）。
  - AGENTS.md 与 CLAUDE.md；ADR 0001–0019（对应 D1–D16 与 Q1–Q3）。
  - 规范初稿：加密、文档中间表示、实体本体、插件、规则包、日志与审计事件、命令与 API、同步数据设计。
  - 契约类型与 JSON Schema（2020-12）生成：`cargo xtask schema`，CI 校验代码与 Schema 一致。
  - 需求校验、需求—测试追溯矩阵、架构检查：`cargo xtask reqs`、`cargo xtask trace`、`cargo xtask arch`。
  - Windows + Linux CI；cargo-deny 许可证与漏洞审计；CycloneDX SBOM。
  - CLI 输出不着色：clap 关闭 `color` 特性，输出面向脚本与 agent，也不再间接引入 `windows-sys`。
  - Cargo.lock 入库，CI 以 `--locked` 构建。
- 需求清单 v0.6：落实 D17–D21，新增 PLT-016/017/018、PRS-012/013、SBX-008、ARC-014、SYN-014，ADR 0020–0024。
- CLI 分层帮助与中文提示（PLT-018）：`-h` 为简要帮助、`--help` 为完整帮助，命令级 `-h` 与 `--help` 都显示该命令的完整帮助；示例一律放在最后；拼错命令时提示最接近的命令；缺少或写错参数时给出该命令的用法与示例；`--json` 下用法错误以信封输出；测试强制每个命令都有示例。
- 配置新增 `display.mask_secrets`（遮挡模式，默认关闭，D17）；审计动作新增遮挡模式切换、项目属性修改、默认项目转正、导出包的导出与导入、成员模式切换、全员销毁的发起 / 确认 / 拒绝。
- 测试数据规范 testdata/README.md；GitHub 密钥扫描排除 testdata/；样本目录禁止换行符转换。
- 测试数据格式工具包 testdata/tools/fmtkit（只用 Python 标准库）：覆盖附录 B 106 项中的 100 项（支持 90、部分支持 10），
  带独立抽取器、`validate --strict`、覆盖统计与自测；以云端版本为主干，移植了桌面端的 RAR 5.0 存储写入器（配独立读取器）与 Windows 交叉检查。
- `python -m fmtkit._selftest.windows_check`：用 7-Zip、Windows 自带 tar.exe、openssl、ssh-keygen、certutil、.NET OPC、GDI+、Edge、
  Windows.Data.Pdf、32 位 Jet、RichEdit 交叉验证语料；自测语料 98 项，失败 0。
- 行业测试数据任务说明 testdata/generators/README.md：数量下限、内容要求、验收命令与 12 个行业画像。
- `python -m fmtkit._selftest.winpath_check`：检查语料文件名与压缩包成员名在 Windows 上是否合法（在 Linux 上生成语料时用）。
- M1 基础切片的技术决策 D22–D26：ADR-0025（对象流式加密 aead-stream + XChaCha20-Poly1305，对象文件布局 v1）、
  ADR-0026（clairmap-platform：密钥目录权限与进程加固，Windows 只支持 MSVC 工具链）、ADR-0027（可同步数据的存储约定）、
  ADR-0028（审计的唯一写入口）、ADR-0029（SQLCipher 4 + vendored OpenSSL 静态链接）。各方案均经原型比较，结论与证据见对应 ADR。
  ADR-0029 在 Windows 上完成验证清单（构建、明文扫描、错误密钥、temp_store、rekey、动态依赖、性能、cargo-deny），
  Linux 构建与 CI 运行待补验。
- 9 个行业的测试数据生成脚本（energy、insurance、securities、manufacturing、internet、media、civil-aviation、education、telecom，
  由 Claude duet 在云端 Linux 编写）：每个行业 147–149 个文件、942–1098 个埋设值；在 Windows 上复验通过 `validate --strict`、
  两次生成逐字节一致、`windows_check` 失败 0、`winpath_check` 问题 0，覆盖支持矩阵 100 项与 7 种风险。
- M1 基础切片 1a：
  - 叶子 crate `clairmap-platform`（ADR-0026）：Windows 原子创建只授当前用户的受保护 DACL 目录与文件并读回验证，Unix 0700 / 0600；
    进程加固（SetErrorMode、WER 标志、未处理异常过滤器；Linux `PR_SET_DUMPABLE=0`、`RLIMIT_CORE=0`）与读回；
    密钥目录与数据目录重合、云同步目录的三层识别。`unsafe` 只允许出现在 `win.rs` 与 `unix.rs`。
  - 对象流式加密（ADR-0025）：`infra/crypto/object`，39 字节头部、STREAM BE32 + XChaCha20-Poly1305，已知答案向量与独立实现一致；
    解密到内存与只校验两种封装保证"出错即丢弃输出"。
  - HLC 时钟（ADR-0027）：打包为 `(wall_ms << 16) | counter` 的非负 i64，拒收超前 1 天以上的对端时间戳；契约 `RecordMeta` 增加可选的 `updated_by`。
  - 命令注册表（ARC-007）：命令只在 `clairmap-core` 定义一次，CLI 的子命令树、帮助与输出都由注册表生成，并按规则派生 MCP 工具名与 API 路径。
  - `clairmap doctor`（PLT-011）与 `clairmap key path`（PLT-007）；`--key-dir` / `CLAIRMAP_KEY_DIR` 与 `--data-dir` / `CLAIRMAP_DATA_DIR`；
    CLI 入口第一行做进程加固；错误码新增 `CHECK_FAILED`（退出码 11，doctor 有错误级发现时使用）。
  - `cargo xtask arch` 增加分层规则、适配层禁止依赖表与 `unsafe` 白名单扫描；`cargo xtask ci` 拒绝 `*-windows-gnu` 工具链。
- 3 个本地行业的测试数据生成脚本（finance-bank 149 个文件 / 1266 个埋设值、government 146 / 932、healthcare 139 / 1267），
  在 Windows 上通过同一套验收。
- testdata/handoff/：测试数据修复与复核的移交需求（9 个 duet 行业按复核结果修复，3 个本地行业先复核后修复）、复核细则，
  以及辅助脚本 peek、hash_corpus（跨平台确定性比较）、check_findings、xindustry（跨行业重复扫描）。

- M1 切片 1b：
  - 密钥层级与密钥文件（SEC-001、SEC-002、PLT-005/006）：`master.key`、`client.json`、`project.key` 均为私有文件，用临时文件加硬链接发布、
    绝不覆盖；HKDF 派生子密钥，XChaCha20-Poly1305 包裹（关联数据含用途、项目 ID、密钥 ID），解包失败一律同一错误；
    新增契约 `keystore.project-key`，`ClientRecord` 增加 `format` 与 `version`。
  - 数据库唯一写入口与审计链（ADR-0028、ADR-0029）：SQLCipher 固定打开序列与读回校验；`Db::write` / `begin_op` 与审计同事务，
    审计失败即操作失败；哈希链与 `verify_chain`；SQLite 授权回调加文本守卫，拒绝事务控制、ATTACH、PRAGMA、DDL 与多语句；
    `recursive_triggers` 与审计迁移 0002 防止 REPLACE / UPSERT 改写审计链；关闭时检查点并截断 WAL，另有 `checkpoint_truncate`；
    迁移前备份持写锁、先写临时文件；长操作的启动恢复与收尾只记一次账；打开失败区分完整性、占用与存储问题。
  - `cargo xtask arch` 的存储与审计规则 R1–R10（跨模块表引用、DDL 前缀、rusqlite 与事务控制只在 `infra/db`、`impl Auditor`
    只在 `modules/audit` 等），逃生口 `xtask-allow(R1): <理由>`；工作区 crate 必须登记分类；许可证策略检查；`cargo xtask ci`
    在 Windows 上先检查 Strawberry Perl。
  - `clairmap init` 与 `clairmap client info`：需要状态的命令首次运行自动初始化；对已有密钥目录只收紧不放宽地修复权限；
    数据目录与密钥目录重合时只警告；残缺的 `master.key` 给出专门提示；一次性的密钥位置提示与 init 审计事件恰好一次。
  - 项目命令 `project create / list / show / use / set / archive / unarchive / delete` 与配置命令 `config get / set / unset / list`
    （PRJ-001–006、ARC-013 的全局层）：两阶段创建与删除，启动恢复逐项目隔离；删除前测量并保存销毁记录（LOG-008），
    删除后截断全局库的 WAL；破坏性命令在所有适配层都要求确认；`config set / unset` 先审计后替换文件；
    全局库丢失而项目目录仍在时拒绝新建注册表。
- 实体本体扩充（D27，ADR-0030）：实体类型 62 个、关系类型 52 个，分 11 个大类；新增端口服务、网站目录、APP、小程序、公众号、
  应用标识、备案号、公钥、社交账号等 40 个类型。契约新增 `EntityCategory`、`OntologyPhase`、关系端点表 `RelationType::endpoints()`、
  `ONTOLOGY_REVISION` 与 `CANON_VERSION`；提及增加 `attributes`、`parts`、`parent`，关系增加 `attributes`；规则包增加
  `context.required`、`attributes`、`nested`、`bind_siblings`、`example_ranges` 与 7 个类别。新增 `cargo xtask ontology`，
  检查本体规范、契约与测试数据工具包的类型清单一致，并纳入 `cargo xtask ci`。
- 需求清单 v0.7（196 条有效需求）：新增 ERS-010、EXT-012、EXT-013、PRS-014；决策 D27、D28 与 ADR-0030、ADR-0031；
  sync.md 第 7 节（本体修订与未知记录）。
- 测试数据工具包：62 个类型的检查登记表（未登记的类型一律拒绝）；新类型的生成函数；扫描输出、移动与小程序工程、云与运维配置、
  渗透测试与整改报告、资产台账、反例等 6 组新自测样例；`entity_check` 与 `newtypes_check`；manifest 埋设项增加 `normalized`、
  `attributes`、`parts`、`fictional_grade`；真实应用深链 scheme 一律拒绝；按行业画像检查覆盖（`python -m fmtkit.coverage <行业目录> --profile`）。
- testdata/handoff/：给另一个模型的新类型补充需求 `testdata-entity-addendum.md`（逐行业的画像类型、下限、当前缺口与建议新增文件）
  与更新包 `testdata-entity-bundle.zip`，以及验收「只做加法」的脚本 `corpus_diff.py`。
- testdata/handoff/：第二轮修复需求 `testdata-fix-round2.md` 与清单 `round2/findings/`（12 个行业 121 条，按是否影响产品测试分级：
  必修 24 条——标注漏登记或与文件不符、风险标签缺依据、图片文字与 ocr_text 不一致、HAR 格式不合规、真实单位名；可选 97 条——
  时间、数字关系、叙事一致、工具包默认值残留等只影响真实感的问题，可以不修）；交接包 `testdata-round2-bundle.zip` 装着
  第二轮修复与新实体类型补充，两段合成一个任务、一次交付 `testdata-entity-result.zip`（先修必修项，再在修好后的语料上只做加法），
  取代 `testdata-entity-bundle.zip`。
- testdata/handoff/scripts/：工具包默认值残留扫描 `residue_scan.py` 与自测 `residue_selftest.py`：递归进入压缩包与附件、
  用 manifest 登记的口令解开加密文件，检查文本与 ocr_text 里的默认时间、`lcbnk` 与 `%%` 转义残留，
  证书与 JKS、压缩包成员、文档属性等处的默认时间，以及虚构 PEM 块；`--fingerprints` 另列工具包指纹（只报告）。
- testdata/handoff/scripts/：合并交付物的验收脚本 `accept_round2.py`（第二轮修复 + 新实体类型补充一次验）：
  新增文件须与 manifest 一一对应，`coverage --profile` 须达标，行业脚本的下限自检须通过；安全解包（只接受 generators 与 reports，_lib 不得改），
  两次生成比对确定性，validate、winpath、windows_check、coverage，与 reference 逐文件比较改动范围（清单之外的变化与删除都算问题，
  必修条目没改也算问题），known_hosts 哈希条目逐条登记并核对明文，报告格式；残留扫描与证书登记表只作参考；判不了的按行业写成复核材料。
- fmtkit：`ids.person_name(rng, sex=None)` 可按性别取名（默认输出与随机序列不变），用于修名单里姓名与性别不相称；
  `_selftest/entity_check` 覆盖这个参数。
- M1 切片 2：文件与文件夹导入、加密对象存储、批次与导入报告、断点续导、随手记（ING-001–008、ING-010–012、NTE-001、NTE-002；
  决策 D29–D35，ADR-0032，新规范 docs/specs/ingest.md）：
  - 命令 `clairmap import`、`batch list` / `batch show`、`doc list` / `doc show` / `doc provenance`、`note add`；有失败条目或命中限额时
    以 PARTIAL（退出码 10）返回完整报告；命令完成后在 stderr 给下一步建议（只插值 ID，`--quiet` 关闭）。
  - 核心只读文件字节（红线 2）：流式 SHA-256，对象 ID = HMAC(项目 ID 密钥, SHA-256)，分块流式加密写入 `objects/ab/cd/<ID>`；
    暂存文件 fsync、硬链接发布不覆盖、新建目录自下而上 fsync 之后才提交数据库；超过 4 MiB 的文件两遍读取，并复核长度、修改时间与文件标识。
  - 同一内容只存一份文档与对象，每次出现记一条出处；重复默认追加出处（`--on-duplicate remind` 只提醒）；来源选填，未填存空值。
  - Windows 下载来源（D31，红线 2 的唯一例外）：读取并按边界解析 `Zone.Identifier`（至多 4096 字节，只取 ZoneId、ReferrerUrl、HostUrl），
    用户没填来源时以下载地址作“自动”来源；原始字节原样保存；地址不进审计、日志与错误信息。
  - 遍历按文件名原始字节排序，不跟随符号链接与联接点，跳过云占位、未知重解析点、特殊文件与本机数据 / 密钥目录；
    支持深度、include / exclude、扩展名、大小与数量上限；默认导入隐藏文件（D30）；不设单文件大小上限，写前预检可用空间（D34）。
  - 续导：重跑同一条命令即续接中断的批次，已完成的条目不重读，并复核最近 2048 条的对象；崩溃点 F1–F12 有故障注入测试；
    多个进程可同时导入同一项目。
  - 随手记：`--text -`（标准输入，按 BOM、UTF-8 解码，失败回退 GB18030）、终端逐行输入、`--from-clipboard`
    （Windows 原生读取；Linux / macOS 只用 /usr/bin 与 /bin 下属主为 root 的 wl-paste、xclip、xsel、pbpaste，D33）。
  - clairmap-platform 的源文件访问模块 `source` 与剪贴板读取；clairmap-core 的 `text` 模块（有界读取、输入解码、终端安全显示）；
    契约 ingest 与 note（Schema 登记数 47 → 60）；导入配置键 6 个（配置键共 16 个）；最小任务队列 `job_task`；互斥长操作。
  - xtask：R11（导入与随手记的非测试代码不得直接访问文件系统或启动子进程；`parse_zone_identifier` 只准在 `ingest/file.rs` 调用一处）、
    R12（`encoding_rs` 只在 `text.rs`，`source.rs` 不得引用网络与 HTTP / URL 类 crate）；`arch` 检查 deny.toml 的 bans 保留四个内容嗅探 crate；
    `cargo xtask bench-import` 导入基准，`cargo xtask ci` 最后跑缩小规模的冒烟；Windows 上 `cargo xtask ci` 运行崩溃转储矩阵测试。
  - 测试：clairmap-cli 的 import_e2e、import_kill（强杀 10 轮后续导，与一次完成的基线逐项一致）、schema_e2e（注册表里每条命令的
    `--json` 输出按 Schema 校验）、usage_e2e；clairmap-core 的多进程并发导入、数据库忙重试与故障注入测试。
  - docs/acceptance/M1.md：切片 2 的验收记录（通过与待验收分行记）与 10 万文件导入的基准记录。
- 切片 2b 的升级测试框架（NFR-006，ADR-0033 第 2 节，D36）：
  - 冻结点用代码表达（各模块停在第几步迁移 + 种子 SQL + 升级后的断言），清单在 `infra/db/tests/upgrade.rs`；
    现有冻结点 `slice_1b`、`first_commit`（4ba450e）与 `slice_2b`（全局库 `prj`@4，带项目层配置）；从 `first_commit` 升级时补上
    `prj` 第 4 步，断言新表为空、经项目模块可写可读。
  - 每个冻结点统一断言：备份、逐步 `db_migrate`、链完整、结构检查、种子经公开接口可读、再次打开不再迁移。
  - 防遗忘的元测试：最后一个冻结点必须与当前模块集合逐模块同步数。
  - 测试构建里 `Db::open` 接受调用方给出截取过的 `sys`，用于重放旧版本的库。
- 切片 2b 的主密钥导出与导入 `key export`、`key import`（SEC-014，ADR-0033 第 5 节，D39）：
  - 导出只写新文件（不覆盖、不进数据目录与密钥目录、只授当前用户、读回校验），先审计后发布，发布失败补记失败事件；
    U 盘与云同步目录照常导出并给出警告。
  - 导入不自动初始化、绝不覆盖已有主密钥；数据目录里已有数据时安装前确认密钥解得开它。
  - 导入的审计延后补记：先写待补记标记 `key-import.pending`（含执行导入的入口）、后发布 `master.key`；有可用的全局库
    （只读判断：打得开、没有待执行的迁移）时立即记，否则由此后第一个非只读命令补记（命令层按副作用开作用域，
    `Db::append_once` 在写锁内查重），结果给出 `audit = recorded | deferred`；`key import` 不新建、不迁移全局库。
  - doctor 新增 `KEY_IMPORT_PENDING`、`KEY_IMPORT_PENDING_MISMATCH`、`KEY_IMPORT_INTERRUPTED`；clairmap-platform 新增
    `access_restricted`、`system_cloud_sync`。
  - 契约 `cli.key-export-params`、`cli.key-export-result`、`cli.key-import-params`、`cli.key-import-result`、
    `keystore.key-import-pending`。
- 切片 2b 的审计查询（LOG-007，ADR-0033 第 3 节，D37）：
  - 新命令 `log query`：缺省查当前项目的链，`--global` 查全局链，`--all` 查全部可读的链（三者互斥）；
    按 `--action`（可重复）、`--via`、`--outcome`、`--since`、`--until` 筛选，时间支持 RFC 3339、日期与 `7d`/`12h`/`30m`。
  - 排序与分页（缺省 50、上限 1000，带 `total`）；跨链按（时间，作用域，序号）归并，筛选与分页下推到 SQL，没有新增迁移。
  - 只读、不记事件，项目库只读打开；`--all` 时打不开的链列在 `skipped`；输出不含事件 ID 与哈希。
- 切片 2b 的检查点签名与 `log verify`（LOG-002，ADR-0033 第 4 节，D38）：
  - 检查点 `key_id` 定为设备签名公钥的完整指纹（64 个小写十六进制字符）；签名消息、固定向量写进 log-events.md 第 4.5 节。
  - 一条链满 1000 条事件就补一个检查点：项目链在可写的项目会话结束时检查，全局链在每个非只读命令之后检查；
    钩子由命令的副作用驱动、不触发初始化，写失败不影响命令结果。私钥不出 `keystore`，审计模块只拿到 `CheckpointSigner`。
  - 新命令 `log verify`：校验本机全部审计链，新增四种断点原因（检查点内容不合规、覆盖范围不对、签名密钥不是本机设备、签名无效）；
    有断点或打不开时以 `INTEGRITY`（退出码 6）失败，结果照常给全。
  - 契约 `cli.log-query-params`、`cli.log-query-result`、`cli.log-verify-params`、`cli.log-verify-report`。
  - 规范：log-events.md 第 3、4.5–4.7 节，command-api.md 第 13 节，crypto.md 第 3.1、5.1 节写明公钥用完整指纹。
- 切片 2b 的配置项目层与环境变量层（ARC-013，ADR-0033 第 6 节，D40）：
  - 统一的解析器：缺省 → 全局文件 → 项目 → 环境变量，逐键整体覆盖并给出来源层；`config get`、`config list`、导入与随手记都经它。
  - 环境变量 `CLAIRMAP_<键名大写，点换下划线>`，写法同 `config set`；空值与不合规的值是 `USAGE`，只报变量名与键、不回显值；
    `doctor` 对不认识的 `CLAIRMAP_` 变量报 `CONFIG_ENV_UNKNOWN` 警告。
  - 项目层存在全局库的 `prj_config`（`prj` 迁移 v4，R 类，墓碑删除，随项目销毁）；只允许 `display.mask_secrets` 与 6 个导入键。
  - `display.mask_secrets` 在项目层只能收紧：生效值是本机层面与项目层取“或”，项目层的 `false` 等于没有设置。
  - 新命令 `project config-set`、`project config-unset`（审计写全局链，`target` 是项目 ID，只记键名）；`project show` 列出项目层的键。
  - 契约：`cli.config-entry` 新增 `source`、`env_var`，`cli.project-detail` 新增 `config`，新登记 3 个项目层配置的类型。
- 切片 2b 合计新增 12 个契约（密钥 5、日志 4、项目层配置 3），Schema 登记数 60 → 72。四条实现在命令层汇合：`commands::run` 对非只读命令
  先进补记延后导入的作用域、再执行命令，命令返回之后检查全局链的检查点，两者都由命令定义的副作用驱动。
- 切片 3 的设计进仓库：ADR-0034（D41–D50）与新增规范 sandbox.md（沙箱能力与等级、worker 生命周期、核心与 worker 的协议、按范围读取、输出校验、任务状态机与尝试记录、init 与 doctor 的沙箱步骤）；需求清单 v0.11、决策记录 v0.11；ir、plugin、ingest、storage、command-api、log-events、crypto 各规范与 ADR-0021、0022、0025、0026、0032、0033 连带修订；安全红线第 2 条改为白名单口径并写入取舍原则。实现随后续提交。
- 切片 3 第 0 步（接口冻结，ADR-0034）：新契约 `worker.*` 十个（分帧协议的帧头编解码、控制帧、保留退出码），配置键 `sandbox.memory_mb`、`sandbox.timeout_secs`、`sandbox.max_output_mb`，`sandbox.min_level` 缺省改为 L1 且只认全局配置文件；`cli.init-report` 增加 `wer_exclusion` 步骤与 `skipped`、`failed` 结果，`cli.doctor-report` 增加可选的 `sandbox` 探测字段；`clairmap-platform` 增加沙箱启动与 worker 自施加的门面（实现为占位，等级按 L0 处理）与全进程共用的子进程创建锁；新 crate `clairmap-worker` 的骨架；`job` 模块迁移第 2 步（`job_task` 新列与 `job_attempt` 表）；核心的 broker、按范围读取、任务状态机接口只定签名。IR 的块类型与定位结构、三种插件消息改为拒绝未知字段（`ir.document`、`ontology.entity`、`ontology.mention`、`ontology.relation`、`plugin.*` 的 Schema 随之变严；尚无已存数据，不升主版本）。`cargo xtask arch` 新增 worker 的禁止依赖、核心禁用的解析类 crate、核心不直接创建子进程（R13）、沙箱函数调用点（R14）与六个沙箱相关 crate 的禁用检查；Windows 的 C 运行库导入检查纳入 `clairmap-worker.exe`。
- 沙箱 worker 的启动与自检（切片 3）：Windows 用受限令牌派生的 LPAC lowbox 令牌、作业对象、缓解策略与句柄白名单启动，Linux 用自写的 `fork`/`exec` 加 `exec` 前的限制序列启动；`hello` 之前做句柄或 fd、路径与网络自检，核心做外部读回。
- Linux 的 seccomp 三层过滤器（经典 BPF，平台层自己生成，不依赖 seccompiler）与 Landlock 规则：只放行最小的系统调用清单，违规一律以 SIGSYS 终止并记为沙箱违规。
- `clairmap-worker` 程序与核心的协议会话：分帧、状态机、取数、子文件与 IR 的传输，以及帧层与内容层的输出校验。
- 对象的按范围读取（打开时校验长度与末块，逐块认证）与子文件暂存：消费运行开始时清掉上一次遗留的暂存。
- 解析任务的状态机、尝试记录与启动恢复：崩溃的消费运行留下的 `running` 任务回到 `queued`，尝试记 `interrupted`。
- 沙箱等级判定（L0–L3）：按探测与读回的能力算出预计等级与实际等级，低于最低等级时拒绝解析。
- `sandbox.min_level` 只认全局配置文件；环境变量 `CLAIRMAP_SANDBOX_MIN_LEVEL` 不生效并给出提醒；设为 L0 需要人工确认（CLI 在交互终端里确认，不认 `--yes`；非交互返回 `USAGE`，MCP 与本地 API 一律 `DENIED`）。

- 沙箱安装布局（切片 3）：运行时目录是程序目录下的 `runtime` 子目录，`clairmap-worker` 可执行文件放在里面；白名单与授权（Windows 上运行时 capability 与 Users 的读权限）只给运行时目录，不给程序目录。
- `doctor` 在试启动里 worker 启动后失败、外部读回与 worker 自报不一致、第一次试启动（产品位置所在的卷）自检失败或结果项数不符、取不到产品位置所在的卷、当前平台没有沙箱实现时，各报一条 `SANDBOX_REQUIRED_MISSING`（固定文字，不含 worker 发来的内容）；第二次试启动（其余卷）失败只提醒。
- Windows 逃逸测试集、敌意 worker 的崩溃探针、真实沙箱里的 worker 进程级测试（`clairmap-platform` 的 `test-support`、`crash-probe` 特性，`clairmap-worker` 的 `test-kinds` 特性）；沙箱规范补入端点映射器、快速失败的 1000 事件与 WER 临时目录空文件的实测结论及对应的待验证项。
- broker（切片 3）：预启动池、会话线程与看门狗、外部读回到等级判定、`doctor` 用的试启动；待处理输出预算与墙钟到点时已收到完整结果的处理写入规范。
- `cargo xtask ci` 的沙箱测试步骤与 `cargo xtask sandbox-matrix`；GitHub 工作流安装 musl 目标并新增 `sandbox-matrix`、`windows-2022-checks` 两个任务（首次跑通前不拦合并）。
- broker 的评审修复：子文件暂存移到作用域线程（消费循环不再等 worker）、会话线程的收尾守卫、子文件空间的检查与登记合成一步、挂住的 WerFault 先行结束、试启动先查 worker 在不在。
- 核心层的降级环境矩阵用例、真实沙箱下的 SEC-006 扫描、待处理输出预算的真进程用例。
- Linux 的逃逸测试集（246 个用例 × 四种组合）、崩溃矩阵、真实沙箱里的 worker 进程级测试。
- 运行时目录在没有访问控制的卷上时，解析被拒绝的原因是 `location_unprotected`（带挪法），不再是“授权不对”。
- `clairmap init` 新增 `runtime_acl` 一步（Windows，排在 `wer_exclusion` 之后）：读回程序目录下 `runtime` 子目录的授权，不对时给它授运行时 capability 与 Users 的读权限再读回，只动这个子目录；没有 `runtime` 子目录或 worker 时跳过，失败不中断 `init`、不进审计。`cli.init-report` 的步骤枚举追加 `runtime_acl`（不升主版本）；`doctor` 的 `SANDBOX_RUNTIME_ACL` 修复建议改为运行 `clairmap init`（必要时以管理员身份），不再指向尚不存在的安装程序。
- 切片 4：IR 落库、首批文本类解析器与 CLI 预览（ADR-0035，D51–D58）：
  - Windows 上的收尾：两处测试改成在 Windows 上也成立（文件名不带 ESC 控制字符；写入中途不从别的句柄读被独占锁住的暂存文件）；`quick-xml` 升到 0.41.0（RUSTSEC-2026-0194 等两条公告，本程序关着重复属性检查、不用 `NsReader`，实际不受影响）；PRS-003 的解析成功率目标值暂定为完全成功率 ≥ 90% 且不失败率 ≥ 99%（D59）。
  - 设计与第 0 步：ADR-0035；新契约 `WorkerKind::Text`、`format.encoding`、`cli.parse-run` / `cli.parse-status`、`doc show` 的解析摘要 / 处理链 / 内容页、`import` 与 `note add` 结果里可选的 `parse`、通用进度事件，Schema 82 → 87。
  - 解析模块 `prs`（迁移 0001，L 类三张表 `prs_result` / `prs_block` / `prs_external_ref`）：同一事务写结果行、块与外部引用，上一代改 `superseded` 并删块；新一代失败时旧结果原样保留；“认得出但这一版不能解析”的文档写一行没有块的 `unsupported`。升级测试框架加冻结点 `slice_4`。
  - IR 的加密暂存（`infra/vault/ir_staging.rs`）：小文档留内存，超过 8 MiB 溢出到对象存储暂存区里的一串首尾相接的加密对象文件（每文件一把只在内存里的随机密钥，STREAM-BE32 + XChaCha20-Poly1305），消费运行开始时清扫残留；会话线程经代理写入。
  - `clairmap-worker` 的 `text` 种类：魔数识别（覆盖全部族，不引入嗅探 crate）、编码识别与流式解码（UTF-8、UTF-16LE / BE、GB18030，确定性规则，BOM → 无 BOM 的 UTF-16 按 NUL 偏斜 → UTF-8 → GB18030 → 二进制，“少量不合法”的坏字节换成 U+FFFD 并标 `partial_failure`）；四个解析器 `clairmap.text`（段落 / 行组）、`clairmap.config`（json、yaml、toml、xml、ini、properties、.env、plist，注释保留，失败退回行组）、`clairmap.table`（csv / tsv 自写状态机）、`clairmap.strings`（字符串兜底）。新依赖 `encoding_rs`、`quick-xml`、`saphyr-parser`、`toml_edit` 只进 worker（`cargo xtask arch` 的 `WORKER_ONLY_PARSERS`），R12 放行 worker 里的转码类型。
  - 命令：`parse run`（`--limit`、`--retry-failed`）、`parse status`（`--failed`）、`doc reparse`；`import` / `note add` 之后自动消费解析队列（`--no-parse` 跳过），自动解析被沙箱拒绝或冲突时只提示；手动消费在这种情形下返回带结果数据的失败（`SANDBOX_UNAVAILABLE` / `CONFLICT`，退出码 7 / 4）。
  - `doc show` 带解析摘要、处理链（LOG-005）与 `--content` 内容页（`--limit` / `--offset` 按块翻页，表格画成网格，全部经 `safe_display_content` 转义）；`doc list` 加解析状态列。入过队而尚无尝试记录的文档，`doc show` 的处理链只有导入时间。
  - `import` / `note add` 的文本输出末尾带接着解析的摘要（没有开始的运行写“解析没有开始”，不写“解析完成”）；`note add` 与解析命令进长操作名单（进度提示“解析已开始…”，随时可中断，其余任务留在队列里）。
  - 评测与测试：`cargo xtask eval-parse --worker <发布版 musl worker>` 遍历 `testdata/corpus`（1767 个文件，按 `manifest.json` 核对编码与扩展名不符，ADR-0035 D58；`xtask` 加工作区已有的 `sha2`）；解析器的确定性变异测试（`clairmap-worker/tests/mutation_linux.rs`，ARC-011：固定种子做截断、位翻转、改字节、拼接、深嵌套等，每个用例起两次真实沙箱 worker，断言不 panic、不超限、输出合契约且两次相同；缺省 800 例，长跑 12,000 例通过）。实测与长跑发现并修复四处缺陷：行组对 `\r` 的平方级扫描（1 GiB 日志 188.5 s → 8.05 s）、配置解析读完整个输入才判 64 MiB 上限、提前停下时把截断处的半个字符当非法（假 `partial_failure`）、重开输入源时取数计费归零。
  - 编码判定收紧（主会话 2026-12-03 裁决）：没有 BOM 的 UTF-16 要求 NUL 多的一侧至少是另一侧的 32 倍（原 4 倍；语料里 123 个真实 UTF-16 样本都 ≥391，5 个被误判的二进制文件只有 4.1–4.8）。重跑评测：`clairmap.text` 757 → 752（全部成功）、`clairmap.strings` 91 → 96，观察 26 → 21 条。
  - 集成：合并轨道 C、D、E1；去掉第 0 步留给各轨道接线后删除的 dead_code 放行与确无调用方的代码（`AutoOutcome` 等）；契约里 `parse_unavailable` / `conflict` 与 `parse` 字段的说明按实现改正（带数据的失败）；规范登记重新入队的单事务 `parse` 事件、消费运行的完整 `error_class` 取值、`doc reparse` 消费整个队列、文本呈现与进度提示；`import` 的强杀续导用例加 `--no-parse`；数据库打开序列在测试构建里打印失败在哪一步（排查偶发的 global.db 打不开，`tests/open_stress.rs` 缺省忽略）。
  - 规范回写：ADR-0035 的 D52–D54 补实现的规则与常量；storage.md 登记 `prs` 三张表与冻结点；sync.md 的 IR 行改为“本切片不同步、是否同步待用户决定”；command-api.md 第 1、12 节登记新命令与参数；sandbox.md 7.5、14.6 补 `text` 种类的分派与带数据的失败；ir.md、ingest.md 修正与实现不一致的表述。
- 切片 5 的设计（ADR-0036，D60–D70，用户 2026-12-03 同意按第二稿开工）：容器类种类 `container`、子文件成为文档与血缘、展开的安全上限与按预计耗时提醒、加密文件的口令本与提示、文件名编码、RAR 的技术验证（7-Zip 与 UnRAR 二选一）、更多 Rust 解析器、NTFS 备用数据流、移动应用包的解析；需求清单 v0.12（PRS-014 由 M2 提前到 M1）。
- 切片 5：压缩包展开、子文件血缘、加密文件的口令与更多 Rust 解析器（ADR-0036，D60–D70）：
  - 种类与分派：新增容器类种类 `container`（zip、7z、rar、tar、gzip、bzip2、xz、工作簿、邮件、visio、ofd、移动应用包与 wxapkg；只有它能回传子文件），`text` 种类扩为 12 个解析器；核心按扩展名把容器类格式直接派给它，`text` 嗅到容器魔数族时按族表再起一次 `container`，每个任务至多改派 1 次（D60）。
  - 子文件与血缘：解析成功时在记 `done` 的同一事务里发布子文件、建文档并入队；`ing_provenance` 加 `parent_document_id` 与 `relation`（`archive_member`、`attachment`、`embedded_object`、`embedded_image`、`stream`），成员出处的 ID 由项目 ID 密钥确定性派生；`expand` 批次；`doc show` 的“所在位置”回溯至多 8 层、容器文档显示成员数与已展开数，`doc list --parent`（ing 迁移 0002，D61）。
  - 安全上限与按预计耗时提醒：层数 8、单任务 200,000 个子文件、整棵树 1,000,000 个、累计字节 max(根长度 × 1,000, 1 GiB)、每写一个子文件前检查可用空间；worker 另按“单成员 > 64 MiB 且 > 压缩后 1,000 倍”“ZIP 条目区间重叠”“解压总量远大于压缩数据”判炸弹（`archive_limit`）。正常资料按本机实测的耗时模型估算（`text` 40 ms + 1,100 ms/MiB、`container` 60 ms + 2,400 ms/MiB，样本不足 20 个时用初值），超过 `parse.confirm_minutes`（缺省 30 分钟）时交互提问或按 `parse.on_long_tree` 继续 / 暂缓；暂缓的任务进 `held`，`parse run --resume-held [<文档>]` 放回（D62、D68）。
  - 口令：容器任务带至多 32 个候选口令（`task.passwords`），worker 在 `done.password_index` 报可用下标、不回传口令；ZIP 传统加密按候选先 UTF-8 再 GB18030；部分加密的容器先展开未加密成员，任务进 `blocked` 且 `password_required` 带已发出的 IR；项目口令本 `prs_password` 与 `password add / list / remove`（从终端无回显或 `--stdin` 读入，审计只有序号与个数）；`import`、`parse run`、`doc reparse` 在交互终端里结束前提示输入口令（D63，prs 迁移 0002）。
  - 压缩格式：ZIP 与 7z 的读取与解密用 `zip` 9.9 与 `sevenz-rust2` 0.27（AES、ZipCrypto、加密头、固实），tar / gzip / bzip2 / xz 用纯 Rust；`.tgz`、`.tar.gz` 等一次展开到底；分卷只列本卷成员并标 `multi_volume`；文件名按 UTF-8 → GB18030 → CP437 判定，Info-ZIP Unicode Path 校验 CRC，tar 认 PAX，7z 用 UTF-16LE（D64、D65）。
  - RAR：接入打过补丁的 UnRAR 7.3.2（C++，经 `kinds/container/rar/ffi.rs` 的 FFI；`unsafe` 白名单登记这一处）。补丁只换文件读取层（经回调向核心取数，不打开、不写任何文件）、嵌入时单线程、不取系统随机数、不加载 Crypt32，并关掉 Windows 上 kernel32 之外的 API；解压算法一行不改。Linux 的 musl 构建用 Zig 0.17.1（`CLAIRMAP_ZIG`），Windows 用 MSVC（D65 第 4 点，技术验证 V5）。
  - 更多 Rust 解析器（D66、D70）：`clairmap.workbook`（xlsx / xlsm / xlsb / xls / et / ods，calamine；隐藏工作表 / 行 / 列、批注、文档属性、宏与 VBA、嵌入对象与图片、外部链接与连接串）、`clairmap.mail`（eml / msg / mht；mailparse 加自写 MAPI，`cfb` 读 OLE）、`clairmap.html`（html5ever；隐藏元素、脚本与样式、外部引用只记录，mht 复用）、`clairmap.keys`（PEM / DER / PKCS#8 / PKCS#12 / JKS / OpenSSH / ppk / known_hosts / authorized_keys；加密条目只标 `encrypted`）、`clairmap.connection`（rdp / ovpn / WireGuard / ssh_config / tnsnames.ora）、`clairmap.reg`、`clairmap.evtx`、`clairmap.identify`（kdbx、整体加密的 Office、PGP）、`clairmap.drawio`、`clairmap.visio`、`clairmap.ofd`、`clairmap.app`（apk / aab / xapk / ipa / hap / wxapkg，自写 AXML、ARSC、DEX 字符串表、APK 签名块、aapt2 protobuf、方舟字节码字符串区、wxapkg 解密）、`clairmap.provision`；P1 顺带项 ipynb 按单元格分块、har / Terraform / 远程工具会话走已有解析器。
  - NTFS 备用数据流：Windows 上导入时为每个普通文件枚举命名数据流（`Zone.Identifier` 除外），每个流按普通文件读入、以 `method = stream` 成为文档；`import --no-streams` 跳过；`BatchCounts.streams` 与 ing 迁移 0003 记录个数（D67）。
  - 协议与契约：`child` 帧可以不带哈希（核心边收边算）；`child_data` 里允许 `read`，新增子状态 `child_reading`（成员大于 worker 输入缓存时边取数边解压边发）；`done.status` 新增 `archive_limit`；质量标记新增 `encrypted`、`multi_volume`；`MagicFamily` 追加细分族；`ir-refs.children` 加 `name_raw`、`name_encoding`、`modified`；新增 `password` 命令组与 `parse run --resume-held`、`doc list --parent`、`import --no-streams`，配置加 `parse.confirm_minutes`、`parse.on_long_tree`，`parse` 结果加 `blocked`、`children_published` 等可选字段（都不升主版本）。
  - 测试与评测：生产形态的 musl release worker（Zig）跑真实端到端（zip 的 GBK 名与嵌套 tar.gz、7z AES、eml、xlsx、apk、Rar、重叠式炸弹、`blocked` → `password add` → 重排、`outer.zip › inner.tgz › note.txt` 回溯、大成员流式 `child_reading`）；`cargo xtask ci` 另构建生产 worker 并设 `CLAIRMAP_TEST_PROD_WORKER_EXE`。`cargo xtask eval-parse` 扩到容器种类、子文件、候选口令与 GBK 成员名核对：1767 个文件、15–16 秒，已登记解析器处理 1425 个，成功 1339、partial 86、需要口令 0、failed 0，完全成功率 94.0%、不失败率 100.0%（D59 暂定目标 ≥ 90% / ≥ 99%），12 个 `gbk_filename` 的 ZIP 全部按 GB18030 解码；变异测试扩到容器种类与新解析器（325 个种子，缺省 800 例约 27 秒，长跑 5,000 例 162.4 秒）。
  - 评测与长跑发现并修复的缺陷（各带回归用例）：keys 的多字节字符切片 panic、mail 的 RFC 2047 对孤立 `=` 死循环、子文件数据读不满声明长度时会话中断（改为先读出不超过 16 MiB 的成员，读不满按损坏处理、不发帧并标 `partial_failure`）。
  - 集成后的修复（2026-12-05）：命令层估算剩余时间时在读快照里又开读、不可重入的锁把自己锁死，`import` / `parse run` 有任务时卡住——改为在调用方的快照里取，并加命令层用真实 worker 的回归测试（`crates/clairmap-cli/tests/parse_e2e.rs`）；耗时模型的样本改用槽位时间（`job_attempt.slot_ms`，`job` 迁移第 3 步、冻结点 `slice_5c`），Windows 随包初值按实测；`deny.toml` 允许 `0BSD` 与 `bzip2-1.0.6`，`pin-project-lite` 升到 0.2.19。
  - 规范与文档：sandbox.md 7.1 / 7.5 的种类与解析器表、第 17.5 / 17.6 节的评测与变异结果；ir.md 第 10 节的格式映射；command-api、storage、ingest、log-events 随实现修订；ADR-0036 末尾加“实现回写”；需求清单 v0.13（附录 B 的 msg 改为 Rust、压缩包注明 RAR 用 UnRAR）；M1 验收记录补切片 5 的各需求行。
- 切片 6 的设计（ADR-0037，D71–D80，用户 2026-12-05 同意 S1–S6 全按建议开工）：图片解析、本地 OCR 与二维码；推理引擎用纯 Rust 的 rten，模型 PP-OCRv6 small；需求清单 v0.14。
- 切片 6：图片解析、本地 OCR 与二维码（ADR-0037，D71–D80）：
  - 种类与分派：新增 `image` 种类与解析器 `clairmap.image`（png、jpg / jpeg、bmp、gif、tif / tiff、webp）；内容与扩展名不符时改派；切片 5 容器回传的嵌入图片自动由它解析（D71、D78）。
  - OCR（D72–D76）：rten 0.28 加载 PP-OCRv6 small 检测与识别、方向分类 v2.0（三份模型约 32 MB，放运行时目录 `ocr/`，文件名与 SHA-256 登记在 `clairmap-contracts` 的 `ocr` 模块，配置标识 `ppocrv6s-1`）。锁死前预加载、不起线程（加载时关掉图优化），锁死后按 `task.ocr.threads` 建显式线程池；白名单不加系统调用。长截图切块检测，EXIF 方向转正，透明图合成白底，GIF 相同帧不重复识别；每行一个 `text_line`（`origin = ocr`、置信度、像素坐标）。模型缺失或不符时不让种类失败，记 `skipped_unavailable`。
  - 二维码：rqrr 解码，`qr_code` 块（内容原样、位置），非 UTF-8 内容按 GB18030 解；圆形小程序太阳码不解码（取舍 S4）。
  - 元数据：EXIF（拍摄时间、设备、软件、GPS）与 PNG 文本块为 `metadata`（kamadak-exif，BSD-2-Clause；取舍 S6）。
  - 上限与时限：单帧 1 亿像素、超过 5,000 万先缩小再识别、GIF 前 100 帧、TIFF 前 1,000 页、单图 2,000 行、小图标不识别；沿用现有墙钟时限，核心下发 `task.ocr.budget_ms`，来不及的帧记 `skipped_budget` 与 `partial_failure`（D75，取舍 S3）。
  - 契约：IR 新增块类型 `qr_code`、`image` 的 `ocr` / `ocr_profile` / `child_sha256` 属性、`OcrState`、质量标记 `ocr_skipped`；`task.ocr`（`enabled`、`threads`、`budget_ms`）；`cli.doc-detail` 的定位文本加 `bbox`；`cli.doctor-report` 加可选的 `ocr` 一节。Schema 已重新生成。
  - 命令与配置（D77、D79）：`import` 与 `parse run` 加 `--no-ocr`，`parse run` 加 `--ocr-pending`（按 `ocr_skipped` 重新入队补做）；新配置 `ocr.threads`（0 为自动，0–16）；`doctor` 的 OCR 组件（`OCR_STATUS`、`OCR_MODEL_MISSING`、`OCR_MODEL_MISMATCH`、`OCR_KIND_UNAVAILABLE`，含 `image` 种类在沙箱里的试启动）；`doc show --content` 显示图片尺寸、OCR 状态（含跳过原因）与识别出的各行、二维码内容与位置。本切片不另建 OCR 缓存表，靠内容去重（取舍 S5）。
  - 嵌入图片挂位置（D78 第 2 点）：xlsx 按 drawing 锚点、邮件在附件块之后、OFD 按页面 `ImageObject`、Visio 按页面 `ForeignData` 形状，各加一个 `image` 占位块，`child_sha256` 指向子文档（xls、xlsb 未做）。
  - 模型获取：`.github/scripts/install-ocr-models.sh` 从 RapidOCR 3.10.0 的 wheel 里取出三份模型并逐个核对哈希，CI（Linux）执行并设 `CLAIRMAP_OCR_MODELS`；`cargo xtask ci` 在设了它时先核对模型哈希。构建本身不联网下载（偏离 D73 第 3 点，见实现回写）。
  - 测试与评测：真实沙箱里跑完一张图的测试；畸形图片的确定性变异测试（解码炸弹、超大尺寸声明、500 帧 GIF、IFD 成环的 TIFF 等）；`cargo xtask eval-parse --ocr-models` 加字符准确率指标（真值取 manifest 的 `ocr_text`）；成功率的“完全成功”口径里 `ocr_applied` 不扣分（用户 2026-12-05 定）；调试构建给 rten 系列与图片解码器开 `opt-level = 3`。
  - 规范与文档：sandbox.md（`image` 种类、OCR 时限与图片上限、`task.ocr`、第 17.7 节）、ir.md（`qr_code`、`image` 新属性、`ocr_skipped`、图片与占位块的映射）、command-api.md（`--no-ocr`、`--ocr-pending`、`ocr.threads`、OCR 的 doctor 编码）；ADR-0037 改为已接受并加实现回写；决策记录登记 D71–D80、D4 技术选型的 OCR 两行改为 rten；需求清单 v0.14（PRS-009、PLT-003、PRS-014 的文字与附录 B 的图片一行）；M1 验收记录补切片 6 的各需求行。
  - Windows 补验与中文 OCR 基线（2026-12-05，ADR-0037 实现回写第 16 条）：`cargo xtask eval-parse` 在 Windows 上改为先把 worker 拷进运行时目录并授读权限、再经 `clairmap_platform::sandbox::launch` 启动（原来用标准库直接起，过不了 worker 的句柄自检，全部以 87 退出）；OCR 报告加按字符类别（中文 / 其余）的准确率。基线（仓库里 Windows 生成的语料，133 张图片）：合计 91.5%，中文 93.0%、其余 92.3%；准确率目标由用户定为合计与中文都 ≥ 90%（D80），基线达标，报告给出判定；解析成功率与 Linux 相同。Windows 上 `cargo xtask ci` 通过，真模型的 worker 测试与命令层补做 OCR 的端到端测试通过。
- 切片 7 的设计（ADR-0038，D81–D90；用户 2026-12-06 同意 S1–S7 全按建议，其中五项附条件）：PDF、Office 与 WPS 文档、Word 修订、OCR 缓存与文档内嵌截图全部用 Rust，不引入内置 Python；需求清单 v0.15（PRS-013 由 M1 移到 M2，PLT-003 的验收、附录 B 的 Office 与 PDF 三行随之修改）；修订 ADR-0021、ADR-0004 的 PDF 选型与 ADR-0037 D77。
- 切片 7：PDF、Office 与 WPS 文档、Word 修订、OCR 缓存与内嵌截图（ADR-0038）：
  - docx 与 pptx（`clairmap.docx`、`clairmap.pptx`，D82、D83）：正文、标题、列表、带跨行跨列的表格、页眉页脚、脚注尾注、文本框；docx 的修订（插入与删除，带作者与时间，删除的文字带“隐藏 / 修订”）、批注作者、隐藏文字；幻灯片按演示顺序、标题在前，备注、隐藏幻灯片与隐藏形状、新旧两种批注；属性、宏与 VBA、外部引用只记录（远程模板、外部链接与图片、UNC、`INCLUDEPICTURE` / `INCLUDETEXT` / `HYPERLINK` 域）；嵌入图片与对象回传为子文件并留占位块。部件至多 10,000 个，沿用 D62 的炸弹判定，XML 不展开实体。
  - doc 与 ppt（含 wps、dps；`clairmap.doc`、`clairmap.ppt`，D81 第 5 点）：自写读取——doc 按 FIB 与分段表还原正文、按单元格标记还原表格行、域只留结果并记录目标；ppt 按记录树取每张幻灯片的文本原子、备注与隐藏标记；图片与 OLE 对象回传为子文件；老式 RC4 加密只识别；读不出时退回字符串提取（`unparsed_format` 与 `partial_failure`）。
  - 新种类 `pdf`（`clairmap.pdf`，D84、D85）：hayro 0.9.0（锁定版本，只在 `kinds/pdf/engine.rs` 后面）；文字按基线成行，同一基线上相隔较远的几段用制表符连成一行并带坐标；映射不出的页按扫描页识别并标新的质量标记 `garbled_text_layer`；属性与 XMP；`URI` / `Launch` / JavaScript 等动作只识别、绝不执行；附件回传为子文件；表单域的值；用户口令按候选试、只设属主口令的直接打开；扫描页按 200 dpi（至多 300 dpi）渲染后整页 OCR，文本页上的图片在本进程里识别；页数、单页渲染像素、每页图片与识别行数、Form XObject 嵌套、每页操作符都有上限。`doctor` 加 `PDF_KIND_UNAVAILABLE`。
  - OCR 缓存与扫描件的时限（D86）：协议加 `0x0C ocr-plan` 与 `0x0D ocr-cache` 两个帧与 `planning` 子状态；parse 模块的迁移 0003 建 `prs_ocr_cache`（只在同一份文档内复用，键含图片像素的哈希与 OCR 配置标识，PDF 页面图另含渲染器与分辨率）；识别结果边收边存（消费循环至多每 2 秒一批）；按完成的图续期，每完成一项后推 30 秒（暂定），总上限 4 小时；新命令 `parse clear-cache`（审计 `ocr_cache_clear`），`doctor` 报 `OCR_CACHE`。`image` 与 `pdf` 种类共用 OCR 任务代码。
  - 整体加密的 docx / pptx / xlsx 用口令本解密（取舍 S7，PRS-006 的提前部分）：Agile（SHA-1 / 256 / 384 / 512、AES-CBC，校验 HMAC）与 Standard（SHA-1、AES-ECB），解出的包在同一进程里交给对应解析器，明文不落盘、不作为子文件，只回报口令下标。
  - `doc show` 的按格式统计（D89 第 1 点）：PDF 的页数、扫描页、OCR 行、动作与附件；docx / doc 的段落、表格、批注、插入 / 删除修订、隐藏文字；pptx / ppt 的幻灯片、隐藏幻灯片、备注（`cli.doc-detail` 加可选的 `parse.stats`）。
  - 评测：`cargo xtask eval-parse` 覆盖新格式，候选口令文件支持 `[行业]` 分节，PDF 的 OCR 准确率单列；D59 的口径补充（用户 2026-12-06 定）：`no_text_layer` 与 `garbled_text_layer` 在文档同时带 `ocr_applied` 时不扣分，单独出现仍算 partial；全语料完全成功率 95.8%、不失败率 100.0%（补充之前的口径下是 95.1%），各格式的召回数字记进 ADR-0038 D90；Windows 上的补验见 ADR-0038 实现回写第 9 条。
  - 测试：各解析器的 `prs_003` / `prs_004` / `prs_005` / `prs_006` / `prs_009` / `prs_010` 用例；真实沙箱里的 `pdf` 种类与敌意 PDF 的变异测试；端到端的 PDF、扫描件识别与缓存命中、内嵌截图识别、加密 docx 等口令；升级测试的冻结点 `slice_7`。
  - 规范与文档：sandbox.md（`pdf` 种类、两个新帧与 `planning`、PDF 的 OCR 流程）、ir.md（Office 与 PDF 的映射、`garbled_text_layer`、`revision`）、command-api.md（`parse clear-cache`、`doc show` 的统计、新的 doctor 编码）；ADR-0038 改为已接受并加实现回写；决策记录登记 D81–D90；M1 验收记录补切片 7 的各需求行。
- 切片 8a：规则与抽取的前半（ADR-0039，D91–D102；用户 2026-12-06 同意取舍 S1–S7 全按建议，开工前与实现中的裁决记在 ADR 的实现回写）：
  - 新 crate `clairmap-rules`（纯函数：不做 I/O、不起进程、不碰数据库与密码学，只依赖契约；被核心与 xtask 依赖）：规则包的加载（包级的语法、Schema、格式版本、ID、引擎版本、限额与保留前缀，规则级的正则写法检查、校验器与嵌套类型的相容、静态字段的配对）、限额（内置与用户的 `size_limit` 都是 1 MiB；用户包另有文件 4 MiB、规则 2,000 条、正则 4 KiB、关键词 10 万个）、匹配（必需字面量的 Aho-Corasick 门控、线性时间正则、最左最长的关键词、键值匹配器、相邻块拼接、上下文加权、嵌套、同级绑定、裸端口绑定、掩码值、外部引用）、规范化函数与校验器（35 个；黄金样例 `canon-v1.jsonl` 249 条、`canon-preview.jsonl` 71 条）、提及 ID（`men_`，不含值）、规则集指纹、样例核对与词表告警（`data/vocab.toml`）。
  - 契约追加（`RULE_PACK_VERSION` 仍为 1）：`RulePack.min_engine`、`Rule.confidence` / `max_len`（`confidence` 与 `Context.weight` 是 `f64`）、`Matcher::KeyValue` 与 `Matcher::Yara`、`Example.expect_*`、25 个新校验器、`rules.dictionary` / `rules.platform-registry` / `rules.vocabulary`、`cli.extract-*` / `cli.mention-*` / `cli.rule-*` 二十个命令契约、`Mention` 的可选字段 `pack_version` / `canon_v`、`ParseSummary.extract`、`ChainAttempt.stage`、问题代码 `PackIssueCode`。
  - 新模块 `ext`：项目库的 `ext_mention`、`ext_doc_tag`、`ext_doc_state`、`ext_ruleset`、`ext_project_dict`，全局库的 `ext_rule_pack`、`ext_rule_override`、`ext_dictionary`（迁移 0001，两条版本线）；升级冻结点 `slice_8`；项目库 `sys_meta` 记 `canon_v` 与 `ontology_revision`，库由更新的程序写过时抽取不可用。
  - 任务管线：新任务种类 `extract`（YARA 的 `classify` 一并冻结），解析提交时在同一事务里排队，`extract run` 消费；`import`、`parse run`、`doc reparse` 等驱动解析的命令在解析之后自动接着抽取（取舍 S7：没有跳过开关）；每份文档的时限与候选上限、按文档批量提交、代次核对、重试一次；中断或崩溃后的恢复由“只认 parse”推广为 `jobs::recover_op`（任何消费任务的长操作）。
  - 命令：`extract run / status`、`mention list / show`、`rule list / show / test / check / import / enable / disable`；解析之后自动接续抽取（`import`、`parse run`、`doc reparse` 的摘要多一行抽取结果），`doc show` 的抽取一节与处理链的阶段列；`doctor` 新增 `RULE_PACK_INVALID` / `RULE_PACK_UNSIGNED` / `EXTRACT_STALE` / `EXTRACT_META_NEWER`；遮挡模式覆盖提及与规则试跑；配置新增 `extract.threads`、`extract.doc_timeout_secs`、`extract.max_mentions_per_doc`、`extract.yara_max_mb`（后三个可在项目层）；审计新增长操作 `extract` 与 `rule_change`。规则包签名载荷里的数字按 RFC 8785 第 3.2.2.3 节输出（`ryu-js`，裁决 V10），审计事件用的 JCS 仍拒绝浮点数。
  - 内置规则包：按领域分 13 个文件（`clairmap.network`、`identity`、`finance`、`credential`、`org`、`web`、`mobile`、`system`、`cloud`、`device`、`config`、`examples`、`preview`），8a 有五个带内容，共 190 条规则、862 个样例，产出 15 个类型；用户包可以导入、检查、启停，样例失败的包不能启用，`clairmap.` 前缀没有官方签名时拒绝导入。词典与平台注册表只有格式与空表，随 8b。
  - 实体 ID 的派生（`entity_id`、`anchored_soft_id`）与黄金样例已钉死，实体表随切片 9。
  - 评测与回归：`cargo xtask eval-extract`（召回、精确率与噪声集；`--check` 与 `testdata/eval/extract-baseline.json` 比较，下降超过阈值即失败。首次基线：有规则的类型召回 73.2%、全部类型 44.6%、精确率 11.4%，建议门槛未达标、待用户定）与 `cargo xtask bench-extract`（合成文本的抽取吞吐）；`cargo xtask ci` 在构建生产形态的 worker 之后多一步 `eval-extract --check --no-ocr`。公开语料的转换脚本 `testdata/tools/pubeval/`（数据不入库）；manifest 扩展 `unscored_types`、`unscored_values`、`loose` 与阴性集统计。`eval-parse` 与 `eval-extract` 在 Linux 上也经平台层的沙箱启动起 worker（原先用标准库直接起：评测进程继承来的文件描述符会带进 worker，worker 的 fd 自检不过、不发 `hello`，GitHub 的运行器上因此每个文件都记成失败）；握手缺失时失败信息带 worker 的退出码。
  - 规范与文档：rule-pack.md（第 9 节的待定项逐项定论，新增第 10–13 节：签名与 `clairmap.` 前缀、词典与平台注册表、内置包布局与用户包、写规则时容易踩的地方）、ontology.md（抽取器与文档标签的 ID、保留属性、身份证与电话的规范值细则）、storage.md（`ext` 模块的表、`sys_meta` 的两个键、冻结点 `slice_8`）、command-api.md（第 14 节：规则与抽取命令）、log-events.md（`extract` 与 `rule_change` 的 detail、处理记录的阶段）；ADR-0039 加实现回写；M1 验收记录补切片 8a 的各需求行；AGENTS.md、README.md、testdata/README.md 加新 crate、新命令与评测目录。
- 切片 8b（b1）：内置规则包 v1 的其余部分与新类型样本：
  - 七个包有了内容：`clairmap.web`（25 条）、`mobile`（41）、`system`（73）、`cloud`（9）、`device`（35）、`config`（42）与 `clairmap.preview`（48 条，全部 `enabled = false`），共 273 条规则、1,163 个样例，每条至少两个正样例、两个负样例，加载零告警。连同 8a 的五个核心包，b1 合入时内置包共 463 条规则，b8 补齐后是 471 条（启用 423 条；8a 的五个包每条至少一正一负样例，8b 的七个包每条至少两正两负），产出 M1 新增的 service、web_path、app_id、mini_program、official_account、social_account、mobile_app、public_key、filing_number 九个类型。人员、账号、主机、组织、业务系统、部门、证书七个类型只写有确定性线索的规则（键名、表头、同行标签、解析器给出的元数据），不靠“像人名”的猜测；M1 之后的类型只进 `preview` 包。
  - 新类型样本目录 `testdata/extract-samples/finance-bank/`（44 个文件、621 个埋设值，带 `manifest.json`；生成方式写在 manifest 的 `generator` 字段里），给 `cargo xtask eval-extract --corpus testdata/extract-samples --types` 用。模拟 IR 上九个类型的召回 37.5%–100%（service 80.9%、web_path 77.1%、mini_program 100%、app_id 70.5%、public_key 100%、social_account 68.4%、filing_number 41.7%、official_account 41.2%、mobile_app 37.5%），不是评测结论。
  - 已知漏检的主因在引擎：表格单元拿不到表头或行上下文、键值取不到键路径里的值、XML / plist 的键与值配不成对、没有锚点时丢不掉未绑定的 service。
- 切片 8b（b2）：词典与平台注册表、`dict` 命令（EXT-001、EXT-013；ADR-0039 D97）：
  - 规则 crate 新增 `dict`（加载、两级合并、索引、公共后缀、排除表）：同一 ID 的词典只留版本最高的一份，版本相同时项目层生效；`kind = keywords` 的词典由引擎合成一条关键词规则（`dict/<词典 ID>`），进同一组门控自动机；`match_keys` 给出产品键、平台代码、可注册域名等匹配键，不改规范值、不进提及 ID；敏感路径的 `*` 匹配一段目录名。
  - 内置数据（`crates/clairmap-rules/data/`）：公共后缀 10,119 条（Public Suffix List 全表，MPL-2.0，许可证头原样保留）、弱口令 1,995（top100 / common / cn_common / vendor_default 四档）、敏感路径 630、产品别名 346、平台自有域名 99、威胁对象 86、地区 34（省级）、内网后缀 11；平台注册表 1.0.0（69 个平台、17 种标识格式）：对上的 `access_key` 补 `provider` 与 `id_kind`，对上的 `app_id` 补 `platform` 与 `id_kind`，主机落在平台自有域名下的提及带 `scope = platform_owned`。词表 1.1.0 起 `access_key.id_kind` 加取值（现为 1.2.0，见 b8）。
  - 命令 `dict list / import / remove`：`dict list` 列内置、全局与项目两层里生效的那一版；`dict import <文件> [--to-project]` 导入到全局层或当前项目的项目层（同 ID 覆盖、墓碑行复活）；`dict remove <词典 ID> [--from-project]` 打墓碑，本来就没有时照常成功（`removed = false`）。用户词典的限额：文件 8 MiB、词条 50 万个、单个词条 256 字节；`clairmap.` 前缀而没有有效的官方签名时拒绝导入（`DENIED`）。审计 `rule_change`：全局层的导入与删除记在全局链，项目层的记在项目链；错误信息只带词典 ID、问题代码与位置，不带词条。
  - `doctor`：装配时被跳过的导入词典（全局层与当前项目的项目层）沿用 `RULE_PACK_INVALID`，说明里写明是词典。
- 切片 8b（b3）：降噪、噪声样本集、官方示例值包与排除表（EXT-008、EXT-012；ADR-0039 D98）：
  - 结构性噪声过滤器（`crates/clairmap-rules/src/noise/`，在抽取收尾时执行，压掉的候选不落库、计入 `suppressed`）：`java_package`、`filename_like_domain`、`version_like_ip`、`hash_like_identifier`、`xml_namespace_uri`、`hash_like_commit`、`time_like_port`、`fs_path_like_web_path`、`exclusion_table`、`placeholder`；表格单元、行、列表项里的值看所在行。自造语料上压掉候选约 8,100 个，召回逐类型不变，精确率 11.4% → 12.7%（domain 的提及 17,368 → 8,580）。
  - 官方示例值包 `clairmap.examples`（零条规则，只登记 `example_ranges`：标准保留段、官方文档公布的示例、卡组织测试卡号等，只收能核实出处的值）：跨包按类型合并，命中只打 `example` 标记并把置信度封顶在 0.3，不丢弃。排除表 `clairmap.exclusion`（85 条；公共 DNS 服务的地址保留并标 `scope = special`，系统包名压掉，示例手机号与占位词保留并打示例标记）。
  - 规则包按吞吐改写（IPv6 / CIDR 的多分支计数、纯字符类的哈希与云密钥、每块必跑的域名）；无格式密钥规则收紧为“标签紧邻值”，配置的键值块仍由 `cred.config-*` 规则负责。release、64 MiB 合成文本：1.31–1.32 MiB/s → 1.23–1.27 MiB/s（规则改造 +1–2%，过滤器 −6%），单核 10 MiB/s 的目标未达到，要合并同形态规则或做跨规则的联合预筛。`ENGINE_REVISION` 3 → 4。
  - 噪声样本集 `testdata/eval/noise/`（internet 40 个、telecom 22 个，连同 fmtkit 的 3 个反例文件共 65 个；`manifest.json` 的 `kind = noise`，每条真值可带 `noise_note`）。评测：秘密类型误报 0；domain、ip、url 每 10 KB 分别 0.25、0.65、0.20（b3 交回时的数字；b1 的规则进包之后，集成分支上另有 web_path 每 10 KB 7.12 个等，见 ADR-0039 实现回写第 6 节）。
  - `cargo xtask eval-extract`：噪声集单列（真值全中，另有规则却没标注的类型单列）；`--dump-misses` 多一列“降噪裁决”，`--dump-mentions` 带所在行；新增 `--by-rule`（逐条规则计时，写 `target/`）。
  - 合并后的修正：`hash_like_identifier` 对紧跟在 `Cookie:` / `Set-Cookie:` 之后的值不压（Cookie 头整段是会话凭据）；`xml_namespace_uri` 的适用类型加 `web_path`。
- 切片 8b（b4）：YARA 分类（EXT-003；ADR-0039 D92，裁决 V1 的引擎 boreal 1.4.0，落点 B）：
  - worker 新增 `yara` 种类（`kinds/yara/`：引擎接口 `engine.rs`、实现 `engine/boreal.rs`）：`classify` 任务里编译 `task.yara.sources`（每条源码一个命名空间，命中按命名空间映射回源码下标），经取数计划读完输入后扫描，只回 `classified` 帧（命中的下标，编译错误的下标、代码、行号，没有任何文本）；`import` 任何模块 → `ModuleNotAllowed`，`include` → `Unsupported`，不定义外部变量，引擎的错误文本一律丢弃；`compile_only` 不取输入；`parse` 任务按不支持的任务拒绝。引擎的缺省特性全关（不开模块、不起线程、不生成代码），所以 `yara` 与其他种类一样锁死运行、不关缓解策略、不加系统调用。
  - 核心：`classify::after_extract` 在抽取提交的同一事务里排分类任务（规则集有启用的 YARA 规则且摘要或解析代次变了才排）；`classify::drain` 在 `extract run` 结束前消费（同一套沙箱启动、等级判定、并发与时限；输入超过 `extract.yara_max_mb` 的不启动 worker，记 `classify_skipped = 'size'`）；命中的规则在规则包里声明的 `tags` 写 `ext_doc_tag`（`source = 'yara'`），本次没命中的旧 `yara` 标签打墓碑，更新 `ext_doc_state` 的分类列；编译失败 → 任务 `failed`、原因 `yara_compile`，本次运行不再认领；`ClassifySummary` 与 `extract` 的审计 detail 多出分类计数；规则停用后已有的 `yara` 标签保留。
  - 协议校验：`classified` 帧只允许在 `yara` 种类的 `classify` 任务里出现，恰好一帧、在 `done` 之前；`hits` 升序、唯一、下标有界，`errors` 的下标与行号以源码为界；编译有错却带命中、`compile_only` 时发 `read` 或带命中，都是协议违规。
  - 规则命令：`rule check / import / enable` 对包里的 YARA 规则发 `compile_only` 任务，编译错误转成 `PackIssue { code: YaraCompile, rule, line }`，有错的包可以导入、不能启用；YARA 正则串里不带上界的任意字符重复告警 `RegexUnboundedRepeat`（裁决 V1）；沙箱不可用时告警 `YaraEngineUnavailable`，不阻止导入与启用；`doctor` 在有启用的 YARA 规则且 `yara` 种类试启动失败时报 `YARA_ENGINE_UNAVAILABLE`。
  - 契约：任务结果新增原因 `yara_compile`（`Reason::YaraCompile`，Schema 重新生成）；处理链里分类尝试带 `stage = classify`、解析器 `clairmap.yara`。
  - 依赖：`boreal` 1.4.0（`default-features = false`，MIT OR Apache-2.0）只进 `clairmap-worker`，连带 `boreal-parser`、`codespan-reporting`、`nom`、`termcolor`、`unicode-width`、`winapi-util`；`xtask` 的 `WORKER_ONLY_PARSERS` 登记 `boreal` 与 `boreal-parser`。
  - 安全审查的修正：编译检查时 worker 起来了而会话失败（超时、超内存、崩溃）按编译错误处理（不带规则 ID 的 `YaraCompile`，可导入、不能启用），只有 worker 没起来才是引擎不可用；分类连续 3 份文档以会话失败结束时本轮停止认领；`classified.errors` 要求下标严格升序、唯一、行号从 1 起；源码清单按序列化后的长度检查（契约新增 `yara_task_fits_frame`），放不进一个 `task` 帧时规则检查报 `YaraTooLarge`、分类不发任务；没有启用的 YARA 规则时已排的分类任务记完成收掉（旧标签不动），没有沙箱环境时分类任务不再触发自动抽取；boreal 每个字符串的匹配上限调到与 YARA 一致的 1,000,000。
- `extract run` 接上 Ctrl-C（切片 8b，ADR-0039 D93 第 8 点）：平台层新增 `clairmap_platform::interrupt`（Windows 的 `SetConsoleCtrlHandler` 处理 Ctrl-C 与 Ctrl-Break，Unix 的 `sigaction` 处理 `SIGINT` 与 `SIGTERM`，关窗口、注销、`SIGHUP` 仍按缺省结束进程），核心新增 `Engine::with_interrupt`。第一次 Ctrl-C 只置中断标志：抽取不再认领新任务、进行中的文档不提交，以 `interrupted` 收尾，结果照常输出（`--json` 的信封仍是 ok、`data.interrupted` 为真），退出码 130（`SIGTERM` 为 143），stderr 提示一次“再按一次 Ctrl-C 立即退出”；第二次立即以 130 结束进程（崩溃路径，启动恢复）。`import`、`note add`、`parse run`、`doc reparse` 的导入与解析还没有中断机制，不装处理，Ctrl-C 仍直接结束进程。
- 切片 8b（b5）：规范化与匹配的修正（ADR-0039 D95、D98，裁决 V13、V16）：
  - URL 的规范值删掉跟踪参数（utm_* 等）；域名的标签以连字符开头或结尾的判无效（`CheckHyphens` 仍关着，`xn--` 之外第 3、4 位是连字符的现实域名照常），另拒“解码后仍以 `xn--` 开头”的嵌套 A 标签；`net.domain` 的两条 `exclude` 随之删除。
  - UTS-46 官方测试向量（`IdnaTestV2.txt`，Unicode 16.0，6,389 行）：照向量期望核对 6,190 行，按关着的选项跳过 174 行，结果逐字核对；新增 `canon::idna_to_ascii`。`canon_v` 仍为 1，黄金样例补 URL 4 条、domain 4 条。
  - `qr_code` 块按内容拆成键值（WIFI、MECARD、vCard、otpauth），走 `Matcher::KeyValue`，键路径如 `wifi.P`、`vcard.TEL`、`otpauth.secret`；值去转义后进规范化，`raw` 保留原文写法。对应的六条内置规则（`wifi.psk`、`otpauth.seed`、`vcard.tel`、`vcard.email`、`mecard.url`、`vcard.url`）在测试包里验证过，随 b8 进内置包。
  - V6 用户包最坏情况的手工用例（`tests/v6_worst_case.rs`，默认忽略）：量出 2,000 条 × 1.2 KiB 正则的包编译 6.3 秒、峰值 272 MiB，超出了限额，由 b7 修正。
- 切片 8b（b7）：用户包正则的编译结果预算与 `pack_over_budget`（EXT-004、EXT-005；裁决 V19）：
  - 规则正则改用 `regex-automata` 的 meta 引擎从语法树（HIR）编译，选项与 `regex` 的缺省对齐，匹配语义不变；一条正则只解析一次，写法检查、门控字面量、预筛分析与编译共用同一份语法树（62 个字面量分支的正则每条编译 3.3 → 1.3 毫秒）。
  - 用户包新增编译结果的预算 32 MiB（`LoadLimits::max_compiled_bytes`，按 `memory_usage` 累计包里全部正则，含 `exclude`、键值规则与示例值的正则；被单条 `size_limit` 拒掉的正则也按 `size_limit` 记账），用户包的单条 `size_limit` 从 1 MiB 降到 512 KiB，内置包保持 1 MiB。限额的映射与 `regex` 对齐后加了对照测试：`size_limit` 是 NFA 的限额，`dfa_size_limit` 是匹配时惰性 DFA 的缓存容量（编译期不起作用）。
  - 预算用完：停止编译这个包的剩余正则、整包不加载，报一条不带规则 ID 的 `pack_over_budget`（契约 `PackIssueCode::PackOverBudget`，Schema 重新生成）；规则级超过单条 `size_limit` 仍是 `regex_too_big`。超预算的包 `rule check` 不通过、导入被拒绝，与其他正则编译错误一样（不扩成“可导入、不能启用”）。
  - 实测（release，Linux 测试机）：2,000 条 × 1.2 KiB 正则 6.8 秒 / 272 MiB → 0.57 秒整包不加载；1,087 条 × 4 KiB 10.0 秒 / 375 MiB → 0.46 秒；嵌套有界重复 2,000 条 0.10 秒；预算装满的包（471 条、约 31 MiB）加载 1.8–2.0 秒、峰值常驻 53 MiB。
  - 依赖：`regex-automata` 0.4（MIT OR Apache-2.0，`regex` 内部就在用）成为 `clairmap-rules` 的直接依赖，`cargo xtask arch` 的规则引擎依赖白名单登记它。
- 切片 8b（b8）：集成后的规则补齐、词表三项与语料标注按本体改（裁决 V18）：
  - 词表 1.2.0：`credential` 加 `provider`，`credential_kind` 加 `device_local`，`app_id.id_kind` 加 `wx_biz`（只登记，`__biz` 的规范值未定，暂无规则用它）；ontology.md 2.4 同步。
  - 规则 7 条新增、3 条修正：`cred.url-userinfo-password`（URL 的 userinfo 里的口令，不依赖整条 URL 合法）、`wifi.psk`、`otpauth.seed`、`vcard.tel`、`vcard.email`、`mecard.url`、`vcard.url`；`cfg.securecrt-password` 按真实的键路径改写，新增 `cfg.mobaxterm-password`；SecretManager 的 SecretKey 键带 `provider`；设备包的 11 条登录口令改 `credential_kind = device_local`；小程序名称的三条规则不再带“（微信小程序）”这类括注（平台与 `mp_kind` 在属性里）。启用规则 415 → 423 条。
  - 语料标注按本体改（`testdata/corpus` 的 12 个 manifest 与 `testdata/extract-samples` 的 manifest，共 200 条）：可逆密文从 `password_hash` 改为 `credential` + `storage = obfuscated` 188 条（远程工具 84、网络设备配置 104），Apple Team ID 的规范值小写 1 条，小程序去括注 11 条。`eval-extract`（自造语料，不做 OCR）：合计召回 51.5% → 52.5%、精确率 12.7% → 12.8%；credential 55.2% → 58.8%；password_hash 49.4% → 87.7%，精确率 34.3% → 27.5%（Navicat 的 32 位十六进制密文在同一区间被两条规则命中，是切片 9 的仲裁问题）。集成分支按这份规则与标注重写了 `testdata/eval/extract-baseline.json`：合计召回 52.5%（7235 / 13774）、精确率 12.8%（12025 / 93676）。
  - 合并前审查的修正（用户可见的三处）：`extract run` 在分类阶段收到 Ctrl-C 时以 `interrupted` 收尾、退出码 130（之前被当成正常完成，退出码 0），进行中的分类照常提交，`remaining` 计入还排着的分类任务；`dict remove` 的 ID 先按反向域名的形态校验，不合规时报用法错误（之前要到写审计时才失败，显示“审计写入失败”）；`doctor` 在带项目装配规则集失败时退回只按全局库检查，规则包的检查不再整段消失。
- 切片 8b（b9）：公开语料第二批的转换脚本与评测的按行标注：
  - 转换脚本 `testdata/tools/pubeval/openpii_zh.py`（openpii 中文子集：大陆写法的手机号、ASCII 本地部分的邮箱、Luhn 的银行卡号计分，其余进 `unscored_values`）与 `creddata.py`（Samsung CredData：按仓库分半，T 行按区间埋入、F / X 行进按行标注）；`eval-extract` 的 manifest 扩展 `labeled_lines`（没对上的提及按所在的行归类，未标注的行不算误报）与 `planted[].label`（按标注类别的召回）。数据不入库。
- 规范与文档（切片 8b）：rule-pack.md（第 4 节的 `yara` 与 `qr_code`、第 5 节的域名校验器、第 9.5 节的编译预算、第 11 节的词典与排除表、第 12 节的内置包内容）；sandbox.md（第 7.1 节的 `yara` 种类、第 8.3–8.5 节的 `classified` 帧与 `task.yara`、第 12.5 与 12.9 节的抽取与分类任务、第 13 节的分类尝试）；command-api.md（第 8 节的 `RULE_PACK_INVALID` 与 `YARA_ENGINE_UNAVAILABLE`、第 14 节的 `dict list / import / remove`、`ClassifySummary` 与 YARA 编译检查）；log-events.md（`rule_change` 在词典导入与删除时的 detail 与所在链）；storage.md（`ext_dictionary` / `ext_project_dict` 的用法、`yara` 标签的更新规则、`ext_doc_state` 的分类列）；ontology.md 2.4（`access_key.id_kind`、`scope = platform_owned` 的来源、词典与匹配键不进确定性 ID）；ADR-0039 的实现回写第 6 节；M1 验收记录补 8b 的各需求行；testdata/README.md 的新类型样本目录。
- 切片 8b 之后：借鉴开源扫描器补规则与降噪（EXT-002、EXT-008；ADR-0039 第 6 节“8b 之后的借鉴”）：
  - 规则包契约加可选字段 `min_entropy`（抽取值的香农熵下限，0–8 bit/字符），不到下限的候选丢弃、计进无效丢弃；`rule show` 显示熵值下限。只用于没有格式前缀的长密钥与令牌，口令类规则不设。
  - 降噪加六个过滤器：依赖锁文件里的完整性哈希、代码里的间接引用（函数调用、属性链、变量）压掉；模板与变量引用、接口文档的示例字段、顺序串与键盘串形态的长密钥、由常见英文词拼成的标识符打示例标记、置信度封顶 0.3。`admin(默认)`、`Root.Pwd`、`1qaz2wsx3edc` 这类真实弱口令不受影响。
  - 内置包 471 → 532 条规则（启用 423 → 484 条，其余是按阶段停用的预览规则）：服务商令牌与 API Key（按 gitleaks 的格式改写；可单独调用接口的 API Key 产出 `access_key`）、钉钉 / 飞书 / 微信 / 企业微信的应用密钥、文件里固定位置的凭据（组策略首选项、FileZilla、VNC、McAfee SiteList、mRemoteNG、WinSCP、kubeconfig，可逆混淆的标 `storage = obfuscated`）、读环境变量时的缺省口令、代码里按键名存取的口令、SQL Server 口令哈希、脚本与页面里的接口路径；华为 / 华三的 SNMP 团体字认 `simple`、不再把 `cipher` 当团体字；云厂商 SecretKey 的标签与值之间可隔若干符号，但不越过句读与空单元格。
  - 来源与许可：gitleaks（MIT）、detect-secrets（Apache-2.0）、CredSweeper（MIT）、HaE（Apache-2.0）按本仓库写法改写并注明出处，Nemesis 只借思路；随发布的署名文件待补。
  - `ENGINE_REVISION` 4 → 5：规则集指纹变化，已有项目的抽取结果算作过期，需要 `extract run` 重抽。
  - 语料标注按本体修正（云密钥的秘密半边、令牌与对称密钥改 `credential`，WireGuard 私钥改 `private_key`），重写抽取评测基线：合计召回 53.1%（7309 / 13774）、精确率 13.0%；access_key 召回 61.0%、credential 58.4%、private_key 98.4%、password_hash 87.7%；噪声集上秘密类型误报 0。
- M2 第一包：语义分析（LLM）模块（ADR-0041，D107–D113；需求清单 v0.16）：
  - 模型配置（LLM-001）：OpenAI 兼容（Chat Completions）与 Anthropic（Messages）两种协议，多套配置与缺省；配置在全局库 `llm_config`；API Key 只经 `--api-key-stdin` 或 `--api-key-env`，存在加密的全局库，输出只有 `has_api_key`。
  - 出机闸门（LLM-002）：去向 `local`、`self-hosted`、`online`；每次连接前重新解析、分类并连接复核过的地址；在线服务在假名化之前不处理项目数据；自托管不需授权，解析到公网地址时在 `llm config-add`、`llm test`、`llm config-show` 与 `doctor`（新编码 `LLM_CONFIG_NOTICE`）里提醒并建议 HTTPS。
  - 网络：核心里自写的阻塞式 HTTP/1.1 客户端（不跟随重定向、不读代理环境变量、大小与时间上限、流式可取消），TLS 用 rustls（`ring`）与系统证书库；`cargo xtask arch` 新规则 R15：网络类型只能出现在 `modules/llm/` 下。
  - 能力档 0–4 与 `llm test` 的五项探针（连通、结构化输出、速度、上下文、准确率）建议档位；按任务的最低档路由；没有模型时（0 档）非模型功能照常；`llm hw` 的硬件建议（LLM-006、LLM-008）。
  - 任务集 v1：文档分类与敏感级别、表头映射、随手记的实体与关系、文档块抽取；版本化的模板、数据边界标记、关掉思考段、本地 Schema 校验与落地校验（LLM-003 至 LLM-006）。
  - 任务队列（LLM-009、LLM-010、NTE-004）：单并发、暂停 / 恢复 / 取消、按测得的速度估剩余时间、不合规的块重试一次、重跑比对；进度阶段 `Analyzing`；项目库新表 `llm_queue`、`llm_job`、`llm_call`（调用记录，LOG-006）、`llm_candidate`；审计动作 `llm_call` 补字段，新增 `llm_config_change`、`llm_queue_change`。
  - 命令：`llm config-add`、`config-list`、`config-show`、`config-default`、`config-remove`、`llm test`、`llm hw`、`llm run`、`llm queue`、`queue-pause`、`queue-resume`、`queue-cancel`、`llm candidates`（输出类型 `cli.llm-*`）。候选停在本模块，不接入提及层。
  - 评测：`cargo xtask eval-llm --config <名称>`（按任务的准确率、耗时、失败数，按档汇总，可记服务进程的内存峰值与探针结果）；虚构评测集 `testdata/llm-eval/`（31 条）。
  - 1 档选型实验（本机 4 核、15 GiB、无 GPU，llama.cpp）：Qwen3.5-4B、Gemma 4 E4B、Qwen3.5-9B（都是 Q4_K_M）与 Anthropic 接口的子集，基线定为 Qwen3.5-4B；1 档门槛定为 3 token/秒、4K、0.70，输出上限 1024 token；数字在 ADR-0041“选型实验”与 M2 验收记录（新文件 docs/acceptance/M2.md），评测目标值待用户定。
  - 提示词与落地校验的迭代（2026-12-07，ADR-0041）：模板升为 `classify@4`（先列要素 `signals`，代码按要素抬敏感度底线）、`header_map@2`、`note_extract@4` / `block_extract@4`（实体说明、由本体生成的关系签名、整句依据、示例）；落地校验收下方向反了的关系、把半句依据扩到整句、按值拒绝 IP 与长号码等、新增拒绝原因 `bad_format`；上下文探针改用专门的找人名提示；`eval-llm` 总是先构建；新增 20 条留出集 `testdata/llm-eval/holdout.json`，主集标注修订为第 2 版。Qwen3.5-4B 主集三项平均 75.9% → 96.6%，留出集 79.6% → 98.4%。
  - 1 档只抽实体（用户 2026-12-07 定，需求清单 v0.17）：1 档的随手记与文档块抽取改用只抽实体的模板 `note_extract.entities@1` / `block_extract.entities@1`，Schema 里没有关系；关系抽取 2 档起；`eval-llm` 在 1 档不评关系。Qwen3.5-4B 主集实体 F1 89.9% → 91.6%（精确率 92.5% → 96.1%），每条随手记 27.1 秒 → 10.1 秒；留出集 95.2% → 92.1%（7 条，差 1 个实体）。
  - 1 档评测目标值（用户 2026-12-07 定）：三项平均 ≥ 95%，`eval-llm` 的档位汇总给出“达到 / 未达到”（本档的任务都评了才判）；Qwen3.5-4B 主集 97.2%、留出集 97.4%，都达到。
  - 测试：回环地址上的假模型服务（两种协议），覆盖坏 JSON、幻觉值、注入、超时、超大响应、跨主机重定向、取消与暂停恢复、审计先于数据；测试名带需求编号。
  - 规范与文档：新规范 llm.md；log-events.md、command-api.md（第 12.9 节、`LLM_CONFIG_NOTICE`）；决策记录登记 D107–D113 并改“D9 的出机规则”；ADR-0009 加修订说明；ADR 索引补上 ADR-0038 与 ADR-0041。
- 需求清单 v0.16：LLM-002 去掉“须在项目策略中授权”，公网地址改为“提醒并建议 HTTPS”，验收改为“自托管配置不需授权即可使用”；LLM-006、LLM-008 按能力档调整；术语表新增“能力档”；附录 A 的模型命令与实现对齐。
- 需求清单 v0.17：LLM-006 加上“随手记与文档块的抽取在 1 档只抽实体，关系抽取 2 档起”（1 档的关系抽取不够准，宁可不给也不误导）。
- M2 第二包的设计（ADR-0042，D114–D122；需求清单 v0.18；用户 2026-12-08 定）：按 2026-12-07 至 12-08 对同网段 27B 模型的实测，档位细分为能力档加资源级（上下文大小、读入速度、生成速度、并发路数由探针测出并记进配置），校正 2 档的门槛与探针，修三处协议适配（关思考段的写法、上下文探针对 `timings` 的依赖、瞬时错误重试），模型结果接入提及层，表头映射带出整列，新增按组的真假判断与词表回灌，关系抽取按准入线开放，有模型时规则可按档位放宽、由模型降误报。只有文档（ADR、决策记录、需求清单），没有代码改动；实现随第二包。
- 桌面界面外壳与首批页面（M3，ADR-0040，D123、D124、D103–D106）：
  - 新 crate `clairmap-gui`（可执行文件 `clairmap-gui`，Tauri 2 + WebView2）：界面进程内调用核心，前端只有一个通用入口 `run_command(规范名, 参数)`，转给命令注册表，审计入口记为 `gui`；界面不另加命令与参数（ARC-007、PLT-001）。只在 Windows 与 macOS 上有界面，Linux 上是空壳，不需要 WebKitGTK 与 Node.js。
  - 六个页面，都只用已有命令：项目列表与切换、导入（选择或拖入文件与文件夹）、解析进度、文档列表与结构化纯文本预览（按页 / 工作表 / 幻灯片分组，表格画成网格，带定位信息，PRV-001）、随手记、审计日志查询（LOG-007）；顶栏有遮挡模式开关（切换记审计，SEC-012）。
  - 文档的阅读视图（缺省，用户 2026-12-06 选定）：按文档的样子排版，页与幻灯片成卡片，工作表用表格上沿的页签切换、表格随窗口高度、首行与行列号固定；旁边有目录；文档属性与文件信息收在标题下、默认收起；Markdown 的标题、列表、代码、表格按结构显示（仍是纯文字）；Ctrl+F 文内查找；内容分批读取。原来的逐块列表保留为“结构视图”。
  - 安全渲染（PRV-002）：资料里的文字只按文本节点渲染，零宽与双向控制字符换成看得见的写法；内容安全策略只允许程序自带的资源；主窗口不能导航到别处、不能开新窗口、不能下载；窗口用无痕模式，WebView 的数据目录在私有目录里。
  - 确认只在 Rust 一侧：破坏性命令与需要人确认的调用弹系统对话框，前端传来的 `yes` 一律丢掉（SEC-011、SBX-004）；长树确认也用系统对话框。应用清单以调用者的权限运行，不请求管理员（PLT-015）。
  - 前端工程 `crates/clairmap-gui/ui`（Svelte 5 + TypeScript + Vite）：依赖版本写死、安装不运行依赖的脚本；`cargo xtask gui-ui` 安装、检查、测试并构建，Windows 与 macOS 上是 `cargo xtask ci` 的一步（需要 Node.js，`CLAIRMAP_NPM` 可指定 npm 的位置）；界面文案外置（NFR-007）。
  - 许可证与架构检查：`deny.toml` 按 crate 放行 5 个 MPL-2.0 的包，`infer` 只对 `tauri-utils` 放行；`cargo xtask arch` 按 `package-lock.json` 检查 npm 依赖的许可证、来源与完整性哈希；`clairmap-gui` 登记为适配层与产品可执行文件（C 运行库导入检查）。
  - 这一版没有的：拖入文本转随手记、口令输入、凭据的遮挡与揭示、图谱与待审页面、单实例、安装包、macOS 上的验证；〔D〕类验收见 `docs/acceptance/M3.md`。
  - 并入主线（2026-12-09）：变基到切片 7、8 与 M2 第一包之后的主线；进度事件补上主线新增的两个阶段（抽取 `extracting`、语义分析 `analyzing`），界面按阶段显示文档数、块数与预计剩余时间；重号的决策 D101、D102 改为 D123、D124。
- 桌面界面设计规范 v1 初稿 `docs/specs/gui.md`：按需求清单 v0.14 全部与界面有关的条目，定信息架构（项目为工作空间、按对象导航）、各页面、交互与确认分级、安全相关的呈现（内容区、敏感值组件、出机标记）、视觉令牌、扩展机制（能力发现与页面、动作、对象类型、待处理类别的注册表）与分期 G1–G7；13 项取舍在决策记录立项为 U1–U13，待用户决定。配套可点击原型 `docs/specs/gui-prototype.html`（自包含、不加载外部资源、示例数据虚构）：全部页面与浮层、窗口宽度断点、深浅色、分期标记，以及逐页的设计说明。
- 界面设计补充（用户 2026-12-07）：资料分类（`gui.md` 第 6.17 节）分类别、敏感级别、标签三个维度，来源人工 > 规则 > 模型，人工的值不被重新分类覆盖，低把握或规则与模型不一致的判断进待处理；导入面板、记一条、检视器、批量都能设类别，列表按类别筛选与分组，概览有资料构成；需求清单补人工分类等取舍立项为 U14。顶栏的遮挡开关换成“导入”，遮挡模式只在设置里切换。原型同步更新。
- 界面设计补充（用户 2026-12-07）：问答（`gui.md` 第 6.18 节，LLM-007）——配了模型时用自然语言问项目里的事，有左栏的问答页与 Ctrl+J 的侧边面板（带上当前资料、实体或发现）；模型只能调用只读、限于本项目的查询（与 MCP 工具集同源），回答带核心校验过的引用与“查了什么”，按不可信文字渲染；秘密值以占位符交给模型、界面回填，立项为 U15。原型加问答页与面板。
- M1 加固：稳定版 LLVM 覆盖率引导的解析器与入站协议测试；共用 CLI 冒烟、样本及密钥明文扫描、Linux 断网与网络调用观察。
- 为界面补的核心命令能力（ADR-0043 D136）：`doc list` 加 `--kind`、`--status`（可重复，另有 `none`）、`--type`（扩展名，可重复）、`--source`、`--name`（按名查找）与 `--sort imported|name|size|type`、`--desc`，筛选按首次出处判断，带 `--status` 时先过滤再分页；新命令 `project stats`（只读，文档、随手记、批次与各解析状态的数量，等待口令、解析失败、已暂缓的件数）；命令定义加 `password_input` 标记，`Engine::run_command_with_password` 让长期持有引擎的界面逐次把口令交给核心，口令不进参数、用完即清。不加迁移。
- 桌面界面设计规范 v1 定稿（ADR-0043，D125–D139，用户 2026-12-09 定：U1–U15 全部按建议采纳）：按对象导航取代 ADR-0040 的按命令分页（D105），能力发现、待处理集中一处、可逆决定用撤销、单实例、为界面补的核心命令能力（`doc.list` 的筛选与排序、口令的界面输入、项目统计）、资料分类、项目问答等；需求清单 v0.19 新增 ING-017“资料分类”，有效条目 197 条。
- 桌面界面 G1 外壳重构（gui.md 第 11 节，ADR-0043）：按项目为工作空间的新导航（概览、资料、待处理、审计；应用设置与项目管理在顶栏），页面、动作、对象类型与待处理类别四个注册表，能力发现（界面的 Rust 一侧给出命令清单，依赖的命令不在清单里的页面与动作不出现）；顶栏的项目切换器、命令框（Ctrl+K）、活动中心与“导入”；资料页是列表、阅读器、检视器三栏，筛选与排序写进路由，有前进后退；导入面板（拖入先出面板）、记一条（Ctrl+N，页面上粘贴文字也会打开）；待处理页处理等口令（安全输入框，口令经 Rust 一侧交给核心）、解析失败与暂缓的压缩包；审计改为列表—详情并可校验审计链；应用设置的显示（遮挡模式从顶栏移来）、导入策略、沙箱、密钥、关于与自检；最小窗口 960×600。界面登记的进程内命令从三个变成五个：新增带口令的通用入口与命令清单。

- 检索切片 10a 设计定稿（ADR-0044，D140–D147；需求清单 v0.20）：字符位置全文检索，不引入 jieba；文件名、来源与未解析的随手记可搜，归档项目可补建索引，显式跨项目检索逐库查询并报告覆盖范围。仅设计，尚未实现。
- 切片 9 设计定稿（ADR-0045，D148–D155；需求清单 v0.21）：带证据的实体与关系、可重放的单条人工维护、旧库显式回填；9a 先提供 10a 可复用的按参副作用与项目披露审计。仅设计，尚未实现。
- 桌面界面 G2 抽取结果（gui.md 第 11 节与 13.2 节）：阅读器的实体提及叠加层（CSS 自定义高亮，不改动页面 DOM；工具栏可开关，点高亮的文字在检视器里看这一处提及的类型、值、置信度、规则与属性）；检视器“本文的实体”按本体的大类、类型、值分组，点一个值高亮它在本文的全部位置、再点跳到下一处，“命中的规则”按命中数列出并可跳到规则；“重新抽取这份文档”；应用设置新增“规则与词典”：抽取状态（规则集指纹、按旧规则抽取的文档与“按新规则重抽”、失败重试、队列）、规则包与规则的启用停用（对当前项目生效）、规则定义、试规则与跑样例、词典列表；概览加“抽取”卡片（按类型的提及数）；抽取作为长操作进活动中心。实体类型的中文名、大类与是否秘密值由界面的 Rust 一侧随显示规则给出（取自契约的本体表），前端不另抄本体。

- 桌面界面 G3 检索（gui.md 第 11 节与 13.3 节）：左栏新增“检索”页（Ctrl+3、Ctrl+Shift+F），命令框里可直接“在资料里检索”；结果按文档分组，带上下文片段（命中处高亮）与定位，点开在阅读器里定位到那一块并查找检索词；索引未建、落后或失败时给出状态与“补建索引”；遮挡模式下照核心省略片段；跨项目开关在核心支持 `all_projects` 后自动出现（命令清单多带参数名）。设置里遮挡模式的说明按 ADR-0046 照实列出覆盖的命令行命令。
- 桌面界面 G4 第一部分：实体与关系（gui.md 第 6.7 节与 13.4 节）：左栏“分析”组新增“实体”页（Ctrl+4），实体与关系两种列表（类型、状态筛选，按游标翻页），详情里列出证据、别名、基础成员与相连的关系，证据点开在阅读器里定位并高亮原区间（原证据已不可核对时不给入口）；旧项目的图谱要补建时给出说明与“补建图谱”（`extract run --all`）；概览的抽取卡片按类型链到实体页。检索页在每次检索与窗口重新获得焦点时重取索引状态，命令行里补完索引后横幅随之更新。
- 图谱走查修正（gui.md 第 13.7 节）：画布状态移到页面外，换页回来还在，“在图谱中查看”加进同一张画布；连线更长、线色更深、边的文字沿边排在线上方；没有相连关系的起点给出提示。
- 界面 G6 模型服务（gui.md 第 13.8 节）：应用设置新增“模型”分区（配置列表带档位、去向与实测速度，配置详情照原文显示核心的去向提醒，设为缺省、删除、连通测试与完整测试，添加配置，本机硬件能跑哪一档与推荐规格）；概览加模型状态卡（有没有配置、缺省的档位、本项目语义分析队列的进度），没有配置时引导去设置。API Key 只在密码框里，经带口令的入口交给 Rust 一侧，核心给 `llm config-add` 标上要口令后才显示这一栏。
- 界面 G6 语义分析（gui.md 第 13.9 节）：资料检视器的“语义分析”标签（对这份资料调 `llm run`，进度在活动中心；列出模型候选，点一条在阅读器里定位原文；表头映射的列可撤销、可保存为本项目模板，保存的确认框在 Rust 一侧）；左栏新增“语义分析”队列页（进度与剩余时间，处理、暂停、恢复、取消一个或全部，模型词表的撤销与恢复收集）；活动中心的模型任务可暂停与取消。
- 界面 G6 后续（gui.md 第 13.10 节）：添加模型配置时可以在界面里填 API Key（经口令通道交给核心）；模型测试有进度条，可以取消（新的进程内入口 `cancel_command` 置起那次调用的中断标志）；图谱投影的提示同类只留一条、自动消失，命令行写法换成“重新整理图谱”按钮；“还没有档位”换成中文说明与“去测试”，跟着那套配置显示；分类与列的代码显示中文；队列页空闲时也刷新，活动中心显示整个队列的进度，换配置时测试方式回到“只测连通”。
- 界面 G5 后续（gui.md 第 13.11 节）：图谱的数据来源换成 `graph neighbors`（一跳或两跳，节点带大类与相连边数），没展开的节点写“展开 N 个邻居”；新增项目总览（`graph summary` 求和，实体不超过 2000 个时全部放出，多了先按大类聚合，双击大类放出实体）；左上角按大类与实体类型筛选；界面的显示规则给实体类型加上大类标识。
- 界面的核心提示按代码显示（gui.md 第 13.12 节）：Rust 一侧把核心的结构化提示（`cli.command-advice`）与下一步建议交给前端，界面按代码配中文按钮（“重新整理图谱”“补建图谱”“去测试”“测试连通”“去模型设置”“重试”），认不出的显示核心的说明；删除模型配置与撤销模型词表的确认改由 Rust 一侧弹出，界面的两步确认去掉，取消队列不再确认。
- 界面接上 10b 的写命令（gui.md 第 13.13 节）：资料检视器可以删除资料（确认框在 Rust 一侧，删完说清处置计数与因共享而保留的部分）；笔记有版本历史、查看旧版、编辑（带 `base_version`，冲突时给“重新载入”）与删除；项目设置的“存储与维护”可以预览可回收的对象（只预览）；实体与关系详情、图谱邻域在投影进行中时按核心的 `projection` 与 `graph.*` 提示显示，不再当作错误。
- 界面的问答前端（gui.md 第 13.14 节）：左栏问答页（对话列表与对话）与随处可开的问答面板（Ctrl+J），流式逐段预览、提交后才能复制、停止经 `qa.cancel`、引用经 `qa.cite` 复查后到阅读器定位、来源失效照实显示；入口按能力发现出现（核心的 `qa.*` 开放之前不出现），走查用模拟数据源只在 `--mode qa-mock` 的构建里；随手记在阅读器里显示正文开头作标题，笔记编辑框补上无障碍名称。
- 界面接上问答的调用专属通道（gui.md 第 13.15 节）：`run_command` 可带本次调用的 Tauri 通道，只有注册表声明了问答流、允许 GUI 的命令（`qa.ask`）接受，事件只回送给发起调用的主窗口，经有界队列转发、单条不超过 4 KiB；窗口关闭时请求取消进行中的调用；前端的问答改用核心来源的流式事件，权限清单与 CSP 不变。
- 问答界面在 2 档服务上的走查修正（gui.md 第 13.16 节）：被拒的说明在刷新历史后照样显示、移到输入框上方，重新生成被拒时把原题放回输入框；对话跟着最新的内容滚动；“查了什么”的工具名显示中文；证据不足时范围说明不再重复。
- 问答面板的“关于”写上资料名、实体的类型与值或关系类型（截断到 24 个字，经 SafeText 显示），不再只写“当前资料”。
- 问答的就地入口（gui.md 第 13.17 节）：阅读器标题栏的“问这份资料”、实体与关系详情的“问模型”、命令框的“问模型：……”，带上“关于”或把题目放进问答的输入框。
- 问答界面接上核心 #77（gui.md 第 13.18 节）：新缺口代码（图谱未整理完、资料未解析、查询条件无法核对、查询没能执行、原文不可用）有了中文说明；点开引用时用 `qa.cite` 给的原文窗口，先在对话里显示原文，再选择去阅读器。
- 问答界面接上核心 #79（gui.md 第 13.19 节）：答案的结论标签改用可选的 `answer.label`（“有限”“证据不足”加具体原因，没有标签就不显示）；查询步骤里 `entity_list`、`doc_show` 显示“列出实体”“读资料正文”；点开引用的原文框写出所在资料名。
- 图谱走查修正（gui.md 第 13.11、13.12 节）：没有起点时直接显示项目总览；没有关系的实体按大类排成方阵，不再缩成小点；选了类型时大类只算这些类型；带“+N”的节点照样截断长名字；“在图谱中查看”把镜头移到起点；只知道关系数时不再写成邻居数。
- 桌面界面的图谱（G5 第一部分，gui.md 第 13.7 节）：以实体为起点的邻域图，用 Cytoscape.js 渲染、d3-force 在随包的 Worker 里布局，双击展开邻居、拖动固定、框选，超过 2000 个节点按大类收成汇总节点；标签按 SafeText 的规则转成纯文本再画，内容安全策略不改，测试断言策略里没有 blob:、unsafe-eval、unsafe-inline。
- 图谱渲染库评测（gui.md 第 13.6 节，D135 待定）：在无显卡的机器上、按现行内容安全策略比较 Cytoscape.js、sigma.js、vis-network、G6、ECharts、force-graph、cosmos.gl 的许可证、体积、500 到 5000 节点的渲染帧率与布局耗时、CSP 违规、标签是否只按文本画、主题与维护情况；定为 Cytoscape.js 渲染、布局放进随包的 Worker 里算（ADR-0043 第 11 节补记，画布超过 2000 个节点先按大类聚合）。
- 桌面界面的项目设置（gui.md 第 6.13、13.1 节）：左栏底部新增“项目设置”，基本属性用 `project set` 编辑（只发变化的字段，别名与标签按增删，默认项目补全名称即转正并先说明），危险操作里归档、恢复与删除当前项目（删除的确认框在 Rust 一侧）。
- 桌面界面的证据卡片显示原文片段（gui.md 第 13.5 节）：用 `doc locate` 按证据当时的解析代、主块与载荷修订取原文窗口并标出命中，资料更新过时只说明不冒充。另修第三轮走查：审计选中行的高亮、没有别名与成员时不出现“加载更多别名与成员”、概览“实体”卡先占位且与其余统计同时取。
- 桌面界面接上 9b 后续（gui.md 第 13.5 节）：关系列表按聚合项显示“合并 N 条”，聚合关系的证据按所属的基础关系分段；概览的“实体”指标卡与实体子导航的计数用 `entity stats` 沿游标链求和，图谱没投影完时写成“N+”。另修第二轮走查的几处：证据取全后“加载更多”挪到详情末尾并跳过空页、端点前的类型名不折行、空筛选提示的内边距、审计检视器只留仍在结果里的事件、键值视图同一段共用键宽。
- 桌面界面走查修正（gui.md 第 13.5 节）：阅读器的键值视图在检视器打开时不再把值挤成一字一行；证据卡片的用途与解析代次写中文，文件名加载时显示占位；实体详情的“加载更多”紧跟证据；关系端点可折行，关系类型筛选改为可展开的胶囊；审计补充信息不限高，起止时间改为中文占位的文本框；设置的导入策略与沙箱分区补上标题。
- 桌面界面按原型对齐（gui.md 第 13.5 节）：令牌改用第 9.1 节的名字并跟随系统的深色主题，图标换成原型的线条图标；外壳、概览、资料与阅读器、检索、实体、待处理、审计、设置各页的布局与样式向 `gui-prototype.html` 靠拢（左栏分组、指标卡、胶囊筛选、阅读器的图标头与叠加层、实体三栏、审计整宽表格、设置分组与拨动开关）。原型里的遮挡揭示入口照 ADR-0046 不做，核心还没有能力的部分不出现。实体页在图谱没发布全时按原因给出下一步（“重试”、“补建图谱”或重新解析的提示）。

- M1 切片 9a 接口（ADR-0045 D153）：命令注册表按已校验参数确定条件写入，项目披露审计提交后才返回结果，归档可披露但仍不可写内容；首个接入点是 `password list --mask / --reveal`。不带迁移。

- 项目内全文检索（SCH-001）：`search text` 查解析正文、文件名、来源及随手记原文；支持遮挡定位，旧库和归档项目可用 `search index-run` 补建。通常直接输入关键词，脚本可用 `--stdin`。
- M1 切片 9a：加入确定性候选仲裁与受控提示，保留原提及；提及、规则、文档与来源副本按核心投影遮挡，提及列表增加可选的导航坐标。不带迁移；文档的披露读入口待同快照查询接线。
- 显式跨项目全文检索（PRJ-010）：`search text --all-projects` 逐库检索所有可读项目（含归档），统一排序和限制命中数，报告未覆盖范围并记全局审计。

- M1 切片 9b 接口（ADR-0045、ADR-0046）：冻结实体与关系的项目表、证据查询及签名决定信封契约；新增 `entity list/show`、`relation list/show` 只读命令，按原值输出。没有提及的新库及升级库直接是已发布空图，有尚未投影的提及时才显示待回填。发布、回填与人工维护留到实现 PR。
- M2 模型抽取（D116）：落地校验通过的软实体写入提及层，规则与模型重跑分别退役；保留模板和实际调用的来源，不新增迁移。
- M1 切片 10b（只读）：`search query` 按同条活证据筛实体，`search filter` 在排名前组合资料、证据与全文条件，`doc locate` 校验版本和原 UTF-8 坐标并反查证据；分别报告图、索引与上游筛项覆盖，不升级库。
- M1 切片 9b 实现（ADR-0045、ADR-0046）：实体单条人工维护、签名决定与重放、证据别名、按文档增量发布及 `extract run --all` 显式回填。接入规则与模型提及的提交回调，为 10b 提供移出与删除失效接口；无新迁移。

- M2 单行表头：核对后的列型可调节已有规则提及的置信度，撤销该列时恢复基础分；另加不调用模型的 L1/L2 候选覆盖评测。
- M2 模型抽取评测（D121）：记录 2 档 27B 模型在证券虚构语料固定子集上的成对结果，以及生产纯形状判断的单独试跑结果；不改变放宽规则的启用状态。
- M2 模型抽取：新增隔离保存的放宽候选、判真事务发布、低置信及判假历史查询（D122 仍默认关闭）；经人工确认的表头映射可在同一项目内复用（D117）。
- M2 判断评测：补记 2 档 27B 模型的纯形状复跑及离线评分；为现行纯形状路径补合成机密防泄露回归。
- 资料生命周期接缝（D163）：按文档事务退役抽取事实和模型候选，并用生命周期戳、解析代与任务状态挡住迟到的模型写回。
- M1 切片 10b 第二段接口：`note history/show` 读取笔记版本与原文；增加资料生命周期、待回收和子件抑制表。编辑、删除和回收仍等失效与对象门控接缝，不注册写命令。
- M2 判断评测：记录 2 档 27B 模型在同一份虚构配置子集上的原值与纯形状判断对照（D166）。
- 资料生命周期：笔记可追加版本或注销全部版本，文档可注销文件出处，失去活来源时同步撤销派生，并可预览对象回收待办。索引补建从消费阶段起算预算，批间让出并保存续建进度。

- 项目问答 1a（ADR-0050）：登记八条命令的契约、调用流和审计动作，增加独立的加密问答表与模型调度状态迁移。能力清单在命令接通后才公开。
- 图谱只读查询（GRF-005）：新增 `graph neighbors` 与 `graph summary`，实体与关系列表支持大类和重复类型筛选，实体列表与详情显示聚合度数。
- `doc show` 列出引用该资料的可见笔记及其版本，区分当前版本和历史版本。

- 项目问答 1b 工具与证据：登记单项目活资料全文查询和六个有界问答读视图，模型与队列请求共用配置级调度。
- 本机项目问答：接通会话、问答与引用，支持 OpenAI 和 Anthropic 协议的工具调用、带引用预览、终态提交和可取消的 CLI。
- 项目问答支持正常流中无末尾换行的结束帧。单项目全文按空白拆词并查，未测试配置给出检测提示，首尾空白不入库，已取消的 CLI 轮次使用中断退出码。

- 抽取评测增加结构排查输出，并记录字段标签、记录范围和图谱绑定的设计（ADR-0051，D170–D173）。
- 接通可分级、轮转的运行日志，导入文件名可按项目哈希记录（LOG-004）。补充 M1 的明文扫描、实体历史与合并，以及带虚构签名的 APK 端到端验收。

- 核心与 CLI 接通后台流水线（ADR-0052）：分段查看、推进与重排失败项，导入等命令可用 `--until` 控制接续。新增需要用户确认的本机高吞吐模式（D178），并在自检与状态输出中持续报告。
- 后台流水线加入可选的自动模型分析，复用模型队列与暂停状态。`doc list` 支持组合导航筛选，`doc facets` 提供分面计数。`class list`、`doc classify`、导入和随手记接通人工分类，规则分类随抽取提交重算，资料摘要注明生效值的来源。
- 支持 MCP stdio（MCP-001–009）。按本机客户端配置授权项目和导入路径，接收小文件和笔记，异步导入并查询进度，对明文工具结果作不可信标注并记审计。
- 风险规则 v1（ADR-0053）：新增发现、处置、风险段和审计契约，内置风险规则包及其独立指纹，九类纯检测器与核心只读事实接口。
- 实体列表支持值搜索、排序、凭据关联摘要及子件汇总。问答可引用表格的多个单元格选区，全文命中带相邻上下文与隐藏原因，常见 HTML 群聊导出保留同条消息的发言人、时间和正文。

- 接通风险发现的项目存储、签名处置、按范围重算和七条 `finding` 命令。新增虚构风险样本集、`cargo xtask eval-findings` 与 MCP 的发现查询。

- 后台流水线在图谱发布、资料退役与实体决定后增量推进风险分析，首次回填与风险规则变更等待用户授权。
- 图谱按精确账号描述发布跨文件凭据关系（ADR-0054 S3）。关系可按依据筛选，详情显示两侧区间、评分与候选；旧项目随后台补齐。
- 风险分析将已识别但没有规范值的私钥提及列入明文凭据发现，并保留提及锚点。
- `doc reparse-changed` 列出旧项目中有新读法的资料、原因和人工决定提示。按名单可逐份重新解析。

### Changed
- 同一台主机写在几份资料里（备份、旧版本、换过口令的配置），不再算成口令复用；影响范围里同一台主机只列一次。旧项目不会自己变，要点一次“按新规则重抽”（命令行依次运行 `clairmap extract run --stale`、`clairmap pipeline run`）。
- CI：Windows 全档测试改为九片，逐例用时表按最新主线日志重分，并将共用检查集中到第一片。
- CI：手动逐名核对覆盖 Windows 九片与 Ubuntu 两个版本，PR 快档完成后报告全档分片估算与未定份量测试提醒。

- 需求清单 v0.27 与 ADR-0053（D180–D188，协调方 2026-12-13 定；RK1–RK6 为协调方建议，待用户确认）：风险规则 v1 的设计。发现按处置的单位归并（一个秘密一条、带全部出现位置），自带严重度、置信度（D173 的对数几率融合与三档）、证据引用、影响范围与固定的处置建议，发现 ID 由项目密钥下的 HMAC 按类型与锚点派生，规则修订与重算后不变；不设确认后发布，人工处置（确认、已处置、误报、接受风险）写签名操作日志、不被重算覆盖，已处置后又出现的标“复现”。九类：GRF-002 的七类加口令哈希暴露、凭据集中存放；口令复用按实体 ID 比较、不产生新的明文副本。规则由 Rust 检测器加新的声明式风险规则包（`risk.pack`）表达；风险分析是流水线的第六段（图谱之后），增量计算，风险规则变更与升级后的首次分析由用户一键启动（D155）。新命令组 `finding`（list、stats、show、marks、decide、export、run），按 D156 原值显示与导出；新审计动作 `finding_decision`、`risk_analyze`；评测用行业语料的文件级风险标签与新建的风险样本集（`cargo xtask eval-findings`）。新增 GRF-007、GRF-008，修订 GRF-002、PLT-019；新规范 findings.md，command-api.md 新增第 19 节并修订第 3、5、18 节，修订 gui.md、ontology.md、log-events.md、storage.md、rule-pack.md、plugin.md，ADR-0013、ADR-0052 加修订标记。
- 需求清单 v0.26 与决策 D179（用户 2026-12-13 定）：内置 Python 运行时暂缓，PRS-013 改为 P2、M4（现有与已规划的格式都用 Rust，PRS-012 的扩展点保留）；macOS 推迟，SBX-008、PLT-016、PLT-017 改为 M4；PLT-002、NFR-004 的 M1 验收以 Windows 10 22H2 与 Windows Server 2022 两格为准，Windows 11、Windows 10 LTSC 2019 / 2021、Windows Server 2019 / 2025 推迟到发布前实测。不增减条目，统计表与相关规范的阶段标注随之更新。只改文档
- 需求清单 v0.25 与决策 D178（用户 2026-12-13 定，修订 D35 与 ADR-0029）：新增可选的“高吞吐模式”设计，本机配置键 `performance.high_throughput` 缺省关闭；打开后下一个进程起加密库不开启 SQLCipher 的内存保护，只认全局配置文件、环境变量与项目层不生效，打开要经固定措辞的提醒与人确认，打开期间 `doctor`、状态类输出与界面持续显示，开关记审计的新旧值；修订 SEC-007 与 AGENTS.md 安全红线第 4 条。同版记录用户 2026-12-13 确认维持 D155：升级后的回填与规则变更后的重抽必须提醒并经用户同意，不默认重跑（ADR-0052 的待确认已结）
- 需求清单 v0.24 与 ADR-0052（D174–D177，协调方 2026-12-13 定，依据用户试用反馈）：导入之后的解析、抽取、图谱、索引（以及开启自动模型分析时的模型分析）组成后台流水线，新增 `pipeline status / run / failures / retry` 的设计，界面在项目打开期间由后台持续推进、CLI 的导入与解析命令缺省跑到追平；各段的进度、失败原因与等待条件统一可见，活动中心改为后台任务面板；检索索引由后台自动建完，“补建”降为诊断入口（修订 ADR-0044 D142 的相应部分）；资料页按格式大类、原始目录、所含实体、标签等分面定位（`doc facets`），ING-017 资料分类提前实施。新增 PLT-019、SCH-004，有效条目 199 条。只改文档，实现待排期
- 需求清单 v0.23：附录 B 的 rtf、odt、odp 三种格式顺延到 M2（D168，用户定）；登记 M1 的性能与抽取质量验收口径（D169）
- 产品定名为 `clairmap`（2026-12-05）：crate（`clairmap-contracts` / `-core` / `-platform` / `-cli` / `-worker`）、可执行文件 `clairmap` 与 `clairmap-worker`、环境变量前缀 `CLAIRMAP_`、数据目录与密钥目录名、解析器标识 `clairmap.*`、Schema 与文档里的名称一并改为正式名称。HKDF 子密钥标签、审计检查点、销毁清单与项目名称摘要的域分隔字符串改为 `clairmap/v1/…`，此前构建写下的数据不能再打开（尚未发布，没有存量数据）；固定测试向量用独立实现重算（同一实现先复现了旧值），升级测试 `slice_3` 起的种子摘要重新登记一次。仓库自此重新开始，不带此前的提交历史。
- `clairmap doctor`：去掉 `SANDBOX_RUNTIME_WRITABLE`（“`runtime` 子目录可被当前用户之外的主体写入”），不检查也不提醒；平台层的读回随之去掉这一项。
  用户 2026-12-02 定的边界：沙箱是为了不让本程序成为被攻破的突破口，加密是为了数据不以明文落盘；别的本机主体能改写程序文件
  属于机器已经从别处被攻破的情形，不归本程序防。写进沙箱规范第 2.3 节、ADR-0034“取舍原则”与决策记录，以后同类问题照此判断。
- 沙箱规范与验收记录：CentOS 7.9（内核 3.10）暂不支持，不再列为验证对象；3.10 特有的退路代码保留，标明产品实现上没有实机证据。

- 测试数据贴近真实（D28，ADR-0031）：号码类取值按真实格式与真实号段生成，允许与真实号码重合，不再要求人为标记段；
  名称虚构、可访问目标只用保留范围、凭据用示例值或现场生成三条约束保留。规则包的 `fictional_ranges` 改名为 `example_ranges`，
  只用于标记官方示例值与文档保留段（新增 `exact` 匹配方式），校验器不为测试数据放宽。测试数据工具包随之改为：号码类只核对格式
  有效性，生成器默认按真实格式取值（带标记的写法保留为可选），现有 12 个行业语料的校验结果不变。
- 需求 PLT-005：doctor、key path、version、config get / list 等只读诊断命令不自动初始化；PRJ-001 / PRJ-005 与附录 A 的命令名
  与实现一致（转正经 `project set`）。
- CI 工作流直接运行 `cargo xtask ci`；`cargo xtask ci` 改为秒级检查在前、clippy 与测试在后。
- rusqlite 开启 `hooks` 特性（授权回调），clairmap-core 的 sha2 与 hmac 开启 `zeroize` 特性，xtask 用 toml 解析配置；均未引入新包。

- `clairmap help --json` 改为输出信封（数据为 `{text}`），使所有命令都支持 `--json`（PLT-009）；不带 `--json` 时不变。
- 最低 Rust 版本提高到 1.89（rusqlite 0.43、uuid 1.29 的要求，ADR-0029）。新增依赖 rusqlite（bundled-sqlcipher-vendored-openssl）、
  hkdf、hmac、ed25519-dalek、x25519-dalek、uuid、toml；Windows 上构建需要 Strawberry Perl，并用 `OPENSSL_SRC_PERL` 指向它。
- `deny.toml`：为 sqlcipher-src 增加 blessing / WTFPL 许可证例外（ADR-0029 第 6 条）；允许不发布的工作区 crate 之间使用无版本号的 path 依赖。
- 测试数据的风险标签口径：不含 7 种风险的文件 `risks` 可以为空（作为误报反例）；`external_reference_honeytoken` 必须具备
  外链类特征（远程模板、外链图片、UNC、PDF URI / 启动动作）；`bulk_pii_exposure` 至少 10 个不同的个人标识，或人员名单大表格
  声明 `large_table` 并埋设 ≥ 3 个个人信息值。validate 按此报错，旧代码到新风险代码的自动换算同样按此判断。
- 12 个行业的测试语料按修复结果重新生成（另一个模型交付、Windows 上复验通过，记录见 `testdata/reports/verification-2026-11-30.md`）：
  `validate --strict` 全部 0 错误 0 警告（原 350 个错误）、两种哈希种子逐字节一致、windows_check 11 类无失败；并入生成脚本、
  12 份行业报告与 `fix-summary.md`，全部 12 个行业的复核结果移到 `testdata/reports/review/findings/`。遗留问题见第二轮修复清单。

- 敏感值显示改为默认不遮挡，可切换为遮挡模式；导出与显示模式一致，同样默认明文（SEC-012、RPT-001，ADR-0020）。
- 云服务器上的客户端与普通客户端一致，默认为完整成员；只写成员改为可选功能（SYN-010，ADR-0024）。
- 平台范围扩展到 Windows Server、Windows 10 LTSC 与 macOS（ADR-0022 取代 ADR-0005）。
- 文档解析改为按格式择优，Rust 与内置 Python 并存（ADR-0021 修订 ADR-0004 的解析部分）。

- 需求清单 v0.8：附录 A 的 import、batch、doc、note 命令与实现对齐，条目不增不减；决策记录 v0.8，D1–D35 全部已决定。
- D31 获用户批准：核心在 Windows 上按边界解析 `Zone.Identifier`，作为红线 2 的唯一例外（AGENTS.md 红线 2、ADR-0032 第 2 条）。
- D35（用户决定）：SQLCipher 的 `cipher_memory_security` 保持开启，不为导入吞吐关闭；NFR-002 的目标值在切片 11 按开启保护时的实测重估
  （ADR-0029 补充）。
- `cargo xtask trace`：验收记录里“待验收”或“不通过”的行单列一栏，`--strict` 从 M1 起视为未覆盖；结果列写错或编号不在需求清单里时
  trace 与 reqs 都失败。
- 依赖：新增 globset、encoding_rs（仅 clairmap-core 使用）；deny.toml 禁用 infer、tree_magic_mini、file-format、magic；
  sha2 0.11.2（已被 crates.io 撤回）升级到 0.11.3。
- 简要帮助的常用命令改为 init、project create、import、note add、project list、doctor、help。
- 来源说明与项目名称的字符规则与终端安全显示共用一份集合（去首尾空白，拒绝控制字符与不可见格式字符）；没有可见字符的笔记正文按空处理。
- 暂存文件的清扫门槛由 1 小时改为 60 秒（仍先拿到锁才删）。
- dead_code 放行收窄为逐项放行并写明原因；删除没有调用方的内部接口。
- `cargo xtask ci` 的测试一步改为 `cargo test --workspace --no-fail-fast`（CI 里照旧另带 `--locked`）：一个测试程序失败也跑完其余的，
  一次报出全部失败。首次 CI 运行在第一个失败的测试程序处就中止，clairmap-platform 与 xtask 自己的测试在两个平台上都没有跑到。
- 切片 2b 的设计决定入库（文档）：
  - 新增 ADR-0033（D36–D40）：升级测试框架、`log query`、检查点签名与 `log verify`、`key export / import`、配置的项目层与环境变量层。
  - 决策记录 v0.9 补 D36–D40；D39 的导入审计延后补记与 D40 的 `display.mask_secrets` 项目层只能收紧由用户 2026-12-01 决定。
  - 需求清单 v0.9：附录 A 的密钥、配置、项目配置与日志命令与 ADR-0033 对齐（`log query` 的 `--type` 改为 `--action` 等），条目不增不减。
  - AGENTS.md 的仓库结构补上 `crates/clairmap-platform/`，规范清单补上存储与导入。
- 切片 2b 的主密钥导入与升级测试带来的改动：
  - 错误提示与 doctor 的修复建议改为引用 `clairmap key import`（“把备份的 master.key 放进密钥目录再运行 init”的手工办法留在 crypto.md）。
  - PLT-005 的命令分类测试增加“不自动初始化、但会写入”一类（`key import`）。
  - 原“项目库从切片 1b 的模块集合升级”的用例并入升级测试框架，从 `modules/ingest/tests/schema.rs` 移走。
  - 有待补记标记而没有 `master.key`（导入中断）时，自动初始化不新建主密钥，以 `CONFLICT` 提示重新导入。
- 切片 2b 的配置分层带来的改动：`config get` / `config list` 的文本输出按来源层标注（缺省、已设置、环境变量、项目层），
  `config get` 另列该键的环境变量名；核心的测试引擎改用空的一组环境变量，不再受本机 `CLAIRMAP_…` 变量影响。
- 切片 2b 的集成：轨道 C 自带的 `prj` v3 → v4 升级用例并入升级测试框架（`first_commit` 的断言与新冻结点 `slice_2b`）后删去；
  需求清单附录 A 的日志与项目层配置命令按合并后的命令定义补写 `--project`（条目不变）；command-api.md 第 1、8、13 节与 log-events.md
  第 3 节按合并后的命令与编码同步。
- 不能限制访问的位置上允许存放密钥，存放时提醒（用户 2026-12-02 决定：能提醒就不拒绝；SEC-002、SEC-014、PLT-007；ADR-0033 的补充，需求 v0.10）：
  - 密钥目录在 FAT32、exFAT、NFS、SMB、FUSE 等不能限制访问（确知没有访问控制，或无法确认）的位置上时，`init`、首次运行的自动初始化与
    `key import` 照常完成，不再以 `DENIED` / `NO_ACL_SUPPORT` 拒绝；已有的这类密钥目录照常读取。Windows 与 Unix 一致。
  - 提醒的时机：新建主密钥时与 `key import` 安装主密钥时各一次，同时写到 stderr 的一次性提示与结果数据。契约 `cli.init-report`、
    `cli.key-import-result` 各新增可选字段 `warnings`（条目 `LocationWarning`：`code` 与 `message`，与 `key export` 的警告同形；不升主版本）。
  - `doctor` 报警告级 `NO_ACL_SUPPORT`（此前是错误级；只有警告时退出码 0），密钥目录还不存在时按最近的已存在上级预先判断；
    数据目录在这类位置上时另报一条（文字针对数据目录）。其他命令不重复提醒。
  - 提醒说清三点：是哪个目录；风险（这台电脑上的其他账户、拿到介质或能访问这个共享、挂载点的人可能读到 master.key，主密钥能解开全部数据）；
    消除办法（在本机能限制访问的磁盘上新建目录、把文件移过去，用 `--key-dir` 指向并运行一次 `clairmap init`）。“无法确认”的不说成“没有”。
  - 平台层：`create_private_dir`、`ensure_private_dir` 返回所在文件系统的判定（`AccessControl`），`create_private_file` 返回 `PrivateFile`
    （文件与判定），`check_private_dir` 的报告新增 `access`（目录不存在时按最近的已存在上级预先判断）。“严格”只在能限制访问的文件系统上成立，
    其余位置尽力收紧一次、交出判定。删除 `PlatformError::NoAclSupport` 与 `no_access_control_fix`，新增 `access_control_at`、`local_volume_hint`。
  - 判定表补上 hpfs、adfs、affs、befs、orangefs、lustre、gpfs、beegfs、prl_fs、vmhgfs（无法确认）与 omfs（确知没有）；魔数来自 `linux/magic.h`、
    statfs(2) 手册、内核模块的反汇编与 GNU coreutils 的 `stat`，2026-12-02 在内核 7.0 上核对。
  - 测试：平台层与 clairmap-core 经 `test-support` 特性的线程局部挂钩注入判定（clairmap-core 新增 `test_support::force_no_access_control_under`
    给适配层的测试用）；clairmap-platform 的 `test-support` 只能在开发依赖里启用或由 clairmap-core 的 `test-support` 转开，`cargo xtask arch` 检查。
  - 记给切片 3（不实现）：Windows 上沙箱挡不住解析进程读写这类卷；运行时目录、数据目录或密钥目录在这类卷上时，解析命令要拒绝。
- Windows 上的可执行文件静态链接 C 运行库（`.cargo/config.toml` 给 MSVC 目标加 `+crt-static`，ADR-0026 补充）：干净的 Windows Server 2016
  上缺 VC 运行库时 `clairmap.exe` 起不来（0xC0000135）。`cargo xtask ci` 在 Windows 上新增一步（也可单独运行 `cargo xtask crt-static`）：
  读产品可执行文件的 PE 导入表与延迟导入表，导入 vcruntime、msvcp、ucrtbase、api-ms-win-crt 类 DLL 即失败；工作区里没登记的可执行文件也报错。
- CI 精简（2026-12-07，不减少代码变更得到的检查）：同一个 PR 有新推送时取消还在跑的旧运行；只改了文档的变更（`docs/` 下的文件与根目录的 `*.md`）不跑 test 与两个矩阵任务，改跑 docs-checks（新命令 `cargo xtask checks`：fmt 与 Schema、本体、需求、架构、追溯，与 `cargo xtask ci` 开头的几步是同一份定义；再跑 `xtask` 与 `clairmap-rules` 的测试）；推送到 main 时 test 不再跑 ubuntu-22.04（PR 上三个平台照旧）。
- 并行开发的结构准备（2026-12-09，不改变产品行为；约定见 `docs/process/parallel-development.md`）：
  - 登记表改成一个模块一行，两条开发线各加一个模块时不再改到同一处：核心的命令模块表 `MODULES`（命令组的先后从命令的先后推出来，重复声明的命令组会被校验报出）；契约的 `registry()` 改由各契约文件的 `contracts()` 汇总，生成的 Schema 一字不变；CLI 的渲染表按命令组分文件、由 `TABLES` 接起来，新的 CLI 测试放进 `src/tests/<组>.rs`。为 M1 切片 9、10 预留空的 `entity`、`relation`、`search`（命令模块、渲染文件、CLI 测试文件，`command-api.md` 第 15、16 章）。
  - `cargo xtask reqs` 新增编号检查（ARC-003）：决策编号重复定义、两篇 ADR 认领同一个决策、ADR 认领没有定义的决策、ADR 文件编号重复、索引与文件对不上、需求清单标题的版本与附录 C 不一致或附录 C 里版本重复；结尾报出下一个可用的决策编号、ADR 编号与需求清单版本号。
  - `CHANGELOG.md` 设 `merge=union`（本地合并时两边新加的条目都保留）；新增 PR 模板。
  - CI 新增汇总任务 `gate`，作为唯一的必需检查：核对该跑的任务都跑了并且成功（被跳过的任务在 GitHub 眼里算通过，所以不能只查失败），规则与自测在 `.github/scripts/ci-gate.sh`。`sandbox-matrix` 与 `windows-2022-checks` 去掉 `continue-on-error`，失败从此拦合并；各任务加时限。
  - CI 的构建缓存改由 main 上的运行来存，PR 只取不存（ubuntu-22.04 的 test 例外，main 上不跑它）：此前一个 PR 的一轮运行存 5.6 GB，两个 PR 同时开着就超过仓库 10 GB 的额度。两个矩阵任务改取同一平台 test 任务的缓存，不再每个新 PR 从零编译 OpenSSL。
- CI 提速（墙钟时间）：`cargo xtask ci` 去掉 Windows 与 Linux 的崩溃矩阵一步；`windows-2022-checks` 去掉 FAT32 基线与“四种转储配置”步骤（FAT32 的进程隔离保护不了，CI 运行器上这项每次基本都报错，接受风险，产品完成后在本地 Windows 测试环境补测）。只改了桌面界面的 PR（变更全部落在 `crates/clairmap-gui/` 下，可夹带文档）不跑全量 test 与两个矩阵任务，改跑 gui 任务（秒级检查、clairmap-gui 的 clippy 与测试、Windows 上的 gui-ui 与 crt-static）；推送到 main 的全量运行不变，作为兜底。gate 相应增加 gui 的规则与自测。`cargo xtask ci --test-shard 1/2`、`2/2` 把 `cargo test --workspace` 分成两片并行（两片各自完整构建，只有测试按名字分开，合起来与不分片相同），CI 的 Windows 测试分两个任务跑。
- 语义分析支持能力档与资源级、协议与吞吐探针、瞬时重试、带时间预算的价值队列，以及双集关系和语料召回评测（ADR-0042 第二包 a）。

- 遮挡功能冻结在已做好的范围（ADR-0046，D156、D157，用户 2026-12-09 定；需求清单 v0.22）：遮挡模式只覆盖已接入的 CLI 命令，之后的命令、界面与导出不再做遮挡与 `--reveal`，导出一律按原值；检索词照常用位置参数输入，不做无回显输入。`AGENTS.md` 安全红线第 1 条随之改写；日志与错误信息不含明文的要求不变。
- 项目问答把秘密值按原值交给模型，不用占位符（ADR-0047，D158，用户 2026-12-09 定，修订 ADR-0043 D139）；在线服务仍按 LLM-002 等假名化落地。
- 并行开发约定按第一天的运行更新：补了合并、跟踪 main 的 CI、从仓库外取分支、CI 偶发故障与用户中途改取舍时的做法，新增“合在一起才出错的几类”，附录 A 换成当前各线的状态与独占项归属，“依据”补了首日的数据。

- 切片 10b 设计定稿（ADR-0048，D159–D165）：结构化检索与精确定位、笔记版本、资料删除与对象回收，以及可续做的项目间迁移；实现与验收待后续。
- `hit_judge` 与放宽候选的判断改送样例原值、键名或列名与前后一小段原文（ADR-0049，D166），模板修订为 2；`online` 仍由出机闸门拒绝，原值不进日志、审计与回执。
- 规则命中的判断（`hit_judge`、放宽候选）对本机与自托管模型按组送样例原值（ADR-0049，D166，用户 2026-12-10 定）；在线服务仍不处理项目数据，放宽在生产环境仍默认关闭。
- PR 的 CI 默认使用快档，跳过标记的慢测试，并对 worker 测试去重。推送主线使用全档，两档都跑完整抽取评测。
- 项目问答核心设计提议（ADR-0050，D167）：单项目命令、有界的只读工具、可取消的引用流、加密历史以及与语义分析共用的模型调度；附能力 2 档的验收方案。
- 盘点 M0/M1 待验收记录，关闭已有自动化证据的验收行，并补记测试位置。
- 补 M1 验收证据，覆盖 PDF 扩展名不符、Office 截图与扫描 PDF 的全文检索、解析进程强杀恢复、Linux 沙箱等级和 AGPL 依赖拦截，另记录不同 worker 并发的发布版吞吐。

- 结构抽取第 1 段（ADR-0051）：按现有 IR 的表格与表单定出字段标签，复用键值规则，给提及附记录证据。无赋值语法的宽窗口口令规则转入放宽层。
- 结构字段提及按标签、值形态、列一致性、同记录角色和工作表上下文融合置信度，提及详情给出档位和贡献。严格口令规则补充同一分句内的明确披露写法（D171、D173）。
- 配置解析补字段路径与记录锚点，键值规则复用 JSON 对象、XML 及 XML plist 的可确定配对。新版 text worker 通过显式启动选项发送结构证据，抽取规则补充代码内明确的口令字面量（ADR-0051）。
- 按仲裁后的唯一记录角色发布账号、凭据与服务关系，图谱给出记录出处和置信度解释。提及补充规则评分解释，实体支持按档位筛选。中文口令邻接规则排除日期与版本号，Cookie 按会话项提取（ADR-0051）。

- 未识别表头的账号与秘密列经能力准入及本地校验发布模型候选。宽窗口口令支持判断后升降档，按唯一记录推导的关系使用第 2 版置信度（D173）。

- 重新抽取复用有效的模型判断，表头映射支持按指纹自动复用。核对后的模型列参与记录关系，严格规则命中的判断进入置信度，图谱补齐过期的规则输入。修复口令尾部截断、正文续段漏检、摘要判真计数与档位显示（D173）。

- 修复抽取修订不一致造成的判断和图谱阻塞，抽取完成后恢复过期的模型任务。模型列可由同行互补角色升至高档，CLI 置信度统一以三位小数起显（D173）。
- 补记 M1 发布版解析评测与 Ubuntu 24.04 产物验证，加入反代入口、APK 共用签署证书和商户共用的图谱端到端反例。
- 补齐 M1 七种解析评测样本和 Ubuntu 24.04 普通用户双冒烟记录，按结构证据发布反代、APK 签署和商户关系，并让解析评测跟进 PDF 到 ZIP 的改派。

- 模型判断在调用前核对并刷新抽取快照，复用原排队任务；含判列回灌的队列按新规则选择判断样例。补充两项目同内容的检索、定位及图谱隔离回归（D145、D173）。

- 需求清单 v0.28 与决策 D189（协调方 2026-12-13 定，按 D169 先测后定）：给 M1 的性能需求定目标值，参考环境为发布构建、缺省配置（内存保护开启）。NFR-002：导入（只登记）Windows 新内容 ≥ 100 个文件/秒、全部重复 ≥ 150，Linux 新内容 ≥ 200、全部重复 ≥ 150，10 万文件峰值内存 ≤ 200 MiB；处理到追平的单件耗时 2 万份不超过千份的 1.5 倍，2 万份合成小文本 8 核 ≤ 90 分钟，真实格式混合约 2000 份 ≤ 30 分钟；全文检索 2 万份 p95 ≤ 1 秒，分面与组合筛选 5 万份 p95 ≤ 1 秒。EXT-001：1 万词条、全部内置包单线程 ≥ 0.5 MiB/s，不再沿用 10 MiB/s 的提议值；CI 回归门槛的口径写进 rule-pack.md 第 9.7 节，待实现。M1 验收记录：EXT-001 通过；NFR-002 已达标的部分通过，Windows 的重复导入、处理到追平与检索以及 5 万份分面（待 #116 并入）仍待验收。
- 需求清单 v0.29 与决策 D190（用户 2026-12-14 定，协调方细化）：ADR-0053 的 RK1–RK6 由用户确认，RK1、RK2、RK3、RK5、RK6 与 RK4 后半按建议；RK4 前半改为文档里的示例值也上报——明文凭据暴露与口令哈希暴露两类中只有示例值支撑的秘密照常出发现，标 `example_only`，加降级因子 `example_value`（−1 级）且不取升级因子，总比同子类的正常发现至少低一级，置信度取示例支持的最大值（封顶 0.30，落低档），不设阈值隐藏；其余七类照旧排除示例。`finding list` / `finding export` 加 `--examples include|exclude|only`（缺省 `include`），列表项加 `example_only`；风险样本集里这两类的示例用例改为正例，资料级评测与噪声集的门槛不计 `example_only` 的发现。修订 GRF-002 的条目、验收与来源列；ADR-0053 加修订，findings.md、command-api.md 第 19 节同步。

- 风险发现按 D190 纳入示例凭据与示例口令哈希，标记示例值、降低严重度，列表与导出支持筛选；CI 用生产 worker 检查风险样本基线。
- 风险段按资料和受影响的锚点重算，项目级个人信息按成员增量去重；批量处置复用同一事务中刚签名的决定。
- 台账账号和正文口令的账号描述保存项目内匹配键与区间，台账账号类型补充账号类别与高权限属性。
- 移除外包交接目录 `testdata/handoff/`，在复验记录中注明历史提交，并将格式自测的默认输出改到系统临时目录。
- 保存表格映射模板时默认排除本表仍处于撤销状态的列。命令行可用 `--keep-column` 加回、用 `--drop-column` 手动排除，桌面可逐列勾选。确认框、CLI 文本及 JSON 回执、桌面保存提示均列出去掉与加回的列（#381，D199）。升级前撤销的列，部分认不出，保存模板时请在确认页核对。
- CI：重分 Windows 测试的四个分片。原第三片跑满 120 分钟被取消；把图谱与模型模块移到第一片，风险模块与 `llm_` 用例移到第二片，命令与 `grf_` 用例交给末片。只改分配表，不删、不跳过测试，超时不变。

- 有三条命令遇到人工处理过的实体时退出码变了，脚本里用到的要改（EXT-010、NTE-003）；哪些实体算，见下面“重新解析前先列出”一条；资料上没有的照旧：
  - `doc reparse` 不带确认参数时什么都不做，退出码 2；确认照抄名单上那一份的命令（带 `--registered-confirmation <代号>`），不想先看名单的脚本用 `--invalidate-registered`。
  - `parse run --ocr-pending` 留下受影响的资料，其余照做，退出码 10；`--retry-failed` 与 `pipeline retry --segment parse` 相同。不带这些选项的 `parse run` 会自动重排以前“不支持”、现在有了解析器的资料，其中旧结果还在用、上面有人工处理过的也留下：每次 `parse run` 都会再列一遍并以退出码 10 结束，直到照名单确认为止。
  - `import --read-as` 留下受影响的资料，读法不改，其余照做，退出码 10；留下的不计入失败条目。`import` 不接受整批确认：要改的照名单上每一份给出的 `doc reparse` 命令逐份确认，命令行与桌面相同。只要有一份没改读法，退出码就是 10。
  - 升级之前没做完的重新解析（还排着、暂缓、等口令的）当时没有先问；升级后做完，可能有人工处理过的实体失效，看那次命令的回执，里面点名并写明怎么找回。

- 数据库内存保护现在默认关闭，导入和点开页面会快很多。数据库文件照旧加密存放。代价是：解密后的内容和打开数据库的密钥，可能被系统写到硬盘上，拿到硬盘的人有可能恢复出来，建议打开系统盘加密，并关闭休眠。要用这项保护，到‘设置 → 性能 → 数据库内存保护’打开，重启界面后生效，会变慢；以后再关回去，会请你确认一次。原来的‘高吞吐模式’就是它，名字和方向反过来了：以前打开过‘高吞吐模式’的，不用做什么，顶上也不再挂那几个字。以前没设过的，换新版后跟着变成关；配置文件里写过 `performance.high_throughput = false` 的，照旧开着。在桌面上点过‘关闭高吞吐模式’的，那次点击把这项设置删掉了，和没设过一样，也会变成关，要保护的请重新打开一次。

### Fixed
- 口令列里的“见密码本”之类说明会标成示例，明文凭据按中级列出。账号数量不再当账号，因说明误报的弱口令或口令复用重抽后会显示为已消失。
- 用模型复核以后，和账号、主机、网址写在同一处的文字，一般不再猜成口令，也就不会把账号挤掉；确认过的账号和靠它报出来的严重风险都还在。这几种照旧可以是口令：原文明写着是口令的，你自己选定、确认、合并、拆出来的，那个账号已经被你驳回的。认错了，选定的先撤掉选定，别的驳回它，账号马上回来，不用重新抽取。旧项目要先运行 `clairmap extract run --stale`，再运行 `clairmap pipeline run` 才会变。
- 你确认过的口令、手机号这类值，模型后来判“不是”，数“凭据集中存放”“大量个人信息”时照样算。

- TOML 配置里写成 `app.db.password = …` 这种带点的键，或者同一份里有空数组、空表的，账号和主机现在配得上，明文口令也按“严重”报。已经导入、当时没配上的，要逐份运行 `clairmap doc reparse <文档 ID>` 才会变。
- 配置文件里的账号、口令和主机，只连写在同一组里的：同一份配置里不相干的主机（例如邮件服务器）不再被当成数据库口令的登录目标；原来连不上的数据源账号、连接串口令和云密钥的两半，现在连得上，也会进风险清单。旧项目不会自动变，请点一次“按新规则重抽”，或依次运行 `clairmap extract run --stale`、`clairmap pipeline run`。
- 换新版重抽以后，标过“已处置”的口令，只是多认出账号、主机或服务的，不再变成“复现”；多认出一处新的口令，照旧算复现。
- 后台算风险时，顶上和后台任务面板写“正在算风险 1,515 / 2,032”。原来只写“正在整理图谱总览”，几千份的项目一个多小时看不出做到哪了。
- 实体上万的项目，后台在忙时概览几分钟出不全、做完以后从实体页回概览也要等一分钟以上的问题：界面数实体总数要翻几十页，每页都抢在别的读取前面。现在翻页给别的读取让路，概览与实体页共用一次；没数完时先写数到的（“1,000+”），后台还在做时等做完再数全，离开页面就不再数。概览先发抽取状态，其他主要块的首次读取走高优先通道，后台做完也立即重读。
- 换新版以前图谱就没做完的旧项目，在等人点“按新规则重抽”时，顶上不再一直转圈写“处理中”，写几份等你同意；同时还有别的要处理的也写明。
- 资料很多的旧项目换新版、重抽以后，算进度、看发现清单和后台整理图谱都快了好几倍：原来有一处按等着发布的资料一份一份查，几千份时大半时间花在这上面。
- 修复资料很多的旧项目重抽以后，桌面后台推不动图谱的问题：每轮的 30 秒被开头算进度占光，一份没做就结束。现在算完进度才开始计时，每轮至少做一批。`clairmap pipeline run --budget-secs` 同样。
- 资料很多的旧项目上，桌面后台正在算进度时，点确认、撤回、记随手记或导入，要等它算完才轮到。现在后台算到一半就先让出来，前台做完再接着推。
- `clairmap pipeline run` 查进度用了 2 秒以上时，回执写明用了几秒、不算在预算里。
- 换新版后头一条命令不管跑哪条都正常。以前旧项目的图谱没发布完时，先跑 `pipeline status` 或 `pipeline run` 会报“完整性检查失败”，库其实没坏；`finding list`、`entity list` 等则要用户先另跑一条命令。现在它们自己先升级项目库再查，并写明旧版程序以后打不开这个项目、退回去要用哪份备份。全局库升级时也这样写明。备份留不下时停下，说清备份放在哪、要多大地方，库文件与日志原样不动，旧版照常能用；库比程序新，请用户升级程序；两样都不再说成库坏了。真的坏了照旧报，而且在升级之前就查出来，不会升到一半。项目的库文件丢了或被清空，也会照实报坏，不再悄悄建一个空项目。`clairmap doctor` 现在会逐页核对全局库和每个项目库，坏了报出是哪个项目，库大时要多等几秒。`log query`、`log verify` 和 `doctor` 一样全程只读。`pipeline status`、`finding list`、`entity list` 这类命令碰上别的命令正在升级同一个项目，会等它做完再答；在 Linux 上，这样同时打开很早版本的旧库曾会把库写坏，也修好了。桌面打开旧项目时，后台状态等升级做完再取，后台任务面板写明卡在哪。
- 没有读写权限、目录或文件只读、盘满、内存不足时，命令写明是哪一种和怎么办。以前实体、图谱、检索这些命令会说成“完整性检查失败”，库其实没坏；反过来，实体决定、口令、配置、模型这几处碰上真的坏页只说内部错误，现在照实报坏。库文件只读的旧项目升级前就停下，不白留一份备份。
- 没读全、没算风险的资料现在照实写。以前一份资料头一次导入就只读了一部分、抽取到了上限，或因为太大、有一个值出现得太多而图谱放不下，风险段照样写“已追平”，看不出它没有算风险；图片没识别的也不提。现在 `pipeline status`、`pipeline run`、`finding list`、`finding stats`、`finding run`、`finding export` 与桌面分开写：几份没有算风险、是哪几份、为什么；几份的图片没有识别、怎么补做。只读出一部分、照常算了风险的也另写一行；解析失败、等口令、暂缓的写成“没读成”，还不支持的格式另写份数，两样都列出是哪几份，`parse status --failed` 列得出全部。有这几种时不再写“没有发现”，只装着程序的压缩包也不写。加密的旧版 Word 只读得到宏代码时仍算读不了，另写明只读到了宏代码，宏里的风险照常算。按一份资料筛、它或压缩包里的资料还在处理时，写“这份资料还在处理”。契约加可选字段 `not_analyzed`、`not_analyzed_by_cause`、`ocr_skipped`、`partly_read` 与 `not_read`，`finding export` 的回执加 `unpublished`。图谱放不下、没读全的资料，`pipeline failures` 不再叫人全部重排（重来还是一样），改写真能做的事，“全部重试”也不再带上它们。**已知限制**：识别开着但超时或只认出一部分、调低上限后重读、换了读取程序后读得少，新结果照样会换掉旧结果，这里不提示。

- 资料还没处理完时，不再说“没有发现”。以前新项目刚导入、资料还在排队，或算过以后又来了一批，命令行写“没有匹配的风险发现”“风险最新”，桌面概览与发现页写“没有发现”，暂停后台或用 `--no-parse` 登记时会一直这样。现在写“还有 N 份资料没处理完，现在还不能下结论”，已经算出来的照列；要重抽、要重算、有失败的，那一步照样另写。删掉的资料还没清完时，写“删掉的资料还在清理，结果可能还会变”，不算进份数。份数按资料数，清单、统计、`finding run`、导出回执、`pipeline status` 与桌面是同一个数，处理完自己换成最后的说法；后台暂停、沙箱用不了的写明原因。有资料没读成、没读全或还不支持时，写“读到的资料里没有发现；有资料没读成、没读全或还不支持，结果不全”，同时还有没处理完、要重算的，只写后半句；一份都没读成的写说不上有没有。归档项目只写归档时还没处理完。导出文件的格式不变。契约加可选字段 `unfinished`、`unfinished_sandbox`、`cleaning`、`caveats` 与 `pipeline status` 的 `archived_unfinished`。

- 重复导入时指定类别，不再盖掉已有的人工类别：手动归的、以前导入时指定的、随手记指定的都保留。回执、批次与桌面写明有几份没改、现在是什么类别，并给出只改这几份的命令（`doc classify --batch <批次> --only-kept manual|import --category <类别> --apply`，不带 `--apply` 只预告）。以前靠重复导入来改类别的，改用 `doc classify`。标签照旧往上加。升级不改动现有类别；以前已经被盖掉的找不回。
- 正文一字不差的几条随手记不再认错（试用反馈 #356、#365、#369）：资料页“笔记”分页列出全部几条的来源、时间与版本，编辑、删除、版本历史跟着选中的那一条；从某个批次或来源进来、恰好对上一条时默认选它，否则请用户先选，不再固定落到最早那条上；编辑框与删除确认框写明是哪一条、另有几条正文相同的不受影响。`doc show` 列出每条笔记的来源、时间与版本，`note edit`、`note delete` 的回执也写明。资料行与阅读器顶部的时间与来源取同一条还在用的出处（`first_imported_at`），更早的那条删掉以后不再配错时间。从检索、问答打开时不再替用户认定是最早那条。`note add` 碰到同样的内容时写明有没有新记一条，并列出已有的每一条（`existing_notes`），桌面的重复提醒相同。按来源筛选资料改看全部还在用的出处，与侧栏的来源计数一致（#357）。
- 注销过的资料再交一次，回执不再写成“重复、只提醒”：命令行、批次、桌面与随手记都写明“重新登记 N 份”，逐份标出，并提示风险会重新列出。`--json` 的 `duplicate` 含义不变、仍含这些份数，另加可选的 `restored`（批次计数、条目与随手记）。旧版记下的批次，分不出来的写“旧版没有记录”，`--json` 给 `restored_unknown`。项目库升级一步（`ing` 第 6 步），升级前自动备份，升级后旧版程序打不开这个项目，会提示升级程序；旧批次里策略是“只提醒”的能补出份数。
- 发现页打开涉及很多资料的一条之后，点筛选、翻页、点另一条不再排在逐份补文件名、补片段后面；换一条或离开页面时，还没轮到的旧读取不再做，回来会补全。反复切回窗口不再一轮叠一轮地重读。
- 界面：修复换新版后头一次切到旧项目时，概览的“实体”和“风险发现”整块不见、发现页一直报“项目库版本不匹配”的问题。现在在桌面打开项目会自动升级项目库：升级时写“正在升级项目库”，做完各页自己出来；升级期间换到别的项目不受影响，切回来接着等；别的程序正占着时自动再试，项目库比程序新时请你升级程序，其余失败写清原因，可以重试或换到别的项目。概览哪一块没读到，就在那一块写“没读到”并给“重试”。
- 很多份资料用了同一个口令或其他同一个秘密的项目，换新版后第一次重算风险时，点确认、标处置、记随手记都存得上，最久等 6 秒左右，发现、证据、处置和首次出现时间不变（GRF-008）。
- 很多份资料共用同一个口令、地址或邮箱时，算风险不再对每份资料反复编译同几句 SQL。资料越多省得越多，发现、证据、等级和份数不变（GRF-008）。
- 图谱总览的全项目总数：有新资料时先出它的实体、关系和风险，最后才重算总数；大项目等资料停几秒再开始，不来一份就从头数一遍。没算完时 `pipeline status` 新写明“正在整理图谱总览”（后台任务面板本来就写），`graph summary` 说明总数还在算，都不写已追平。重算时资料状态只核一遍、各片沿用，发布前再全部核一次；进度不再每秒存一次、记一条审计，命令行约两分钟、桌面约半分钟一次，换了进程也从存下的地方接着数（GRF-005、PLT-019）。
- 问答请求超过模型的上下文上限时，现在写明“放不下”和可以怎么办；以前显示成“请检查模型能力”，说错了原因。
- 桌面里问答进行中的已等秒数从发问时刻算起，切走页面再回来不再从 0 数。
- 问答等模型时能看出它是不是还在读资料：模型服务发心跳或报读提示进度时，命令行与桌面显示“模型在读资料”（有百分比就带上）。整轮时间用完时，回执也写明读到多少。
- 问答用本机模型时，一问整轮最多等 6 分钟（自托管与在线仍是 180 秒），冷启动后的首问不再因整轮时限中途放弃。到点时写明“整轮时间用完”和做到哪一步。
- 问答用本机小模型时，查资料前的那一步改用流式响应：模型还在读提示时不再因 60 秒没有数据被断开（OpenAI 兼容协议；Anthropic 协议暂未改）。服务不认进度字段或不支持流式时自动退回原来的发法。单次请求确实 60 秒没有任何数据时，提示“模型服务 60 秒没有回应”，不再说成整轮超时。
- 项目有模型词表时，图谱和风险不再一直卡着（PLT-019、LLM-006、GRF-008）。自动抽取不用词表，手动重抽用词表，两种结果只要各自的规则仍有效就照常发布、照常报风险；词表撤销或换了内容、规则改过以后，旧结果照旧要重抽才发布。大项目重抽后只发布了一部分的，后台或 `pipeline run` 会接着做完；旧版本留下的卡住项目，更新后跑一次 `pipeline run` 就能接上，不必重抽。`pipeline status` 的图谱段写明有多少份在等重抽，不再把它们漏在外面。收进新词以后，`pipeline`、`finding` 的结果与桌面的后台任务面板、发现页写明是哪份词表变了、多少份资料的风险在等、多少份没用上词表，并给出 `clairmap extract run --stale`，重抽做完就消失；词表读不出来时改为说明先升级或整层撤销。没有模型词表的项目，规则随升级或人工改动变过以后，`finding run` 等命令同样写明多少份资料要重抽、怎么重抽。规则或词表变过、还没重抽或只重抽了一部分时，资料之间的跨文件关系照旧看得见，重抽后编号与人工决定不变。
- 没有可用的本地或自托管模型时，手动重抽不再丢掉模型词表认出的人名、部门名和系统名（LLM-006）。删掉模型配置、只留在线配置、没测档位或改过配置没重测，都不影响词表。`extract status`、`doctor` 与重抽回执把“规则变了”和“没用上词表”分开写。词表读不出来时抽取停下，不再当成没有词表。旧版已经丢掉的，运行一次 `clairmap extract run --stale` 就能重新认出，不用配模型；人工登记在这些人名上的实体，以及对它们的确认、驳回和合并，也一起回来。期间重新解析过的资料除外。
- 抽取质量（仿真银行数据试用，EXT-006、EXT-008、EXT-012、GRF-001）：账号台账首行口令留空时整表不抽（列义改为按全列取样）；只有“主机名”一列的清单、只有口令列的隐藏表、“主机名 | 地址”“对应账号或主机 | 口令”“客户姓名 | 证件号码 | 手机号 | 卡号”这类表头补进字段词表；“口令改成了 X”等口语写法、正文里的“主机 X”“服务器 X”、Oracle EZConnect 连接串（`user/"口令"@//主机:端口/服务名`）补规则；身份证号不再同时给成银行卡号与统一社会信用代码；打码的口令（`Op********7`）标部分值，`ENC(…)`、带省略号的摘录按占位处理，“见堡垒机”一类说明不当口令；内部主机上的“root@主机”与邮件 Message-ID 不当邮箱，Office 模板名（`Normal.dotm`）不当域名，子网掩码不当 IP，`oceanbase://` 等数据库连接不当深链；URL 里按 URL 编码写的口令以解码后的值作规范值，`password=…&useSSL=false` 不再把后面的参数并进口令。
- 图谱派生（GRF-001、ERS-004）：表格记录里主机与地址同在时主机是账号的落点、地址记为主机的 `has_endpoint`，姓名与手机号、邮箱、银行卡、证件号同在时记 `owns`、`identified_by`；记录内唯一的主机名字段（含只有主机名一列的清单）都建记录范围身份，人名字段在有可关联的号码时也建记录范围身份（ontology.md 第 3 节）；正文、配置与连接串里按邻近程度推导账号—口令、主机—账号、主机—地址关系，角色唯一才建，越远置信度越低（structured-extraction.md“邻近关系”）。
- 模型表头映射（LLM-006、D173）：已知表头只有在规则确实按它给列定了类型时才拒收模型的列映射，规则没认出的列可以由模型补上。

- 文本种类识别整体加密的 Office 时，3.2 版误判为 Agile，Standard 加密的算法与密钥长度偏移不对（切片 7 一并修正）。
- `cargo clippy` 在当前稳定版上的两处报错：测试里的 `needless_range_loop`，以及 `allow` 新 lint 名时稳定版报未知 lint（同一属性里加 `unknown_lints`）。
- 崩溃矩阵（Windows）：对照组 `sec_008_hostile_control_without_exclusion_is_detected` 在 windows-2022 运行器上偶发失败，
  让 `windows-2022-checks` 的基线一步变红。原因是检测漏看，不是 WER 没介入：对照组的探针带着 `proc_dacl`，父进程是它的
  WerFault 打不开它，8–25 毫秒就退出，而主循环两次检查之间隔 25–48 毫秒（运行器上 20 次对照每次都拉起了它，主循环只看到 3 次）。
  现在由独立线程不停顿地轮询 WerFault（平台层新增 `win::probe::wer_fault_processes`，带父进程号），对照组与敌意组
  “访问冲突与栈溢出不许拉起 WerFault”的断言都以它为准；对照组失败时打印 WerSvc、WER 注册表键、相关事件与 WER 目录的现状。
  判定的含义与敌意组的断言、4 秒观察窗口都没有放宽。记入规范第 16.3 节。

- 测试与 CI（切片 3 第一次在 GitHub 托管运行器上跑出来的四项失败，产品行为没有改）：
  - Linux：fd 自检的用例（`sbx_003_leaked_fds_200_and_1023_are_caught_by_the_self_check`）不再把从上级继承来的描述符算进去。
    托管运行器会把自己的描述符漏给它起的进程（实测 fd 142），自检按升序报的第一个成了它。产品的启动路径只留 0、1、2，不受影响。
  - Windows：windows-2022 运行器的镜像带着机器级的本地转储，产品照规范判 L0（d），“正常机器”的矩阵用例与敌意 worker 用例
    前提不成立。工作流在跑测试之前先打印并清掉镜像自带的配置（`.github/scripts/clear-machine-dump-config.ps1`，只在一次性
    运行器上用）；矩阵用例开头先核对这个前提，对不上时直接说明原因；敌意 worker 用例失败时附上机器级配置。
    机器级转储配置的判断收到平台层的 `MachineDumpConfig::permits_dumps` 一处，判级与测试共用。
  - Windows：windows-2022 运行器上 diskpart 建的 FAT32 虚拟磁盘在沙箱里打不开（Windows 11、Server 2016 的 FAT32 固定盘打得开）。
    规范本来就以“沙箱里实际打得开”为准：FAT 卷的逃逸用例两种结果都认并打印；核心“另插着 FAT 卷”一行改为核对提醒与实际
    探测一致，“产品位置在 FAT 卷上”一行在打不开时打印并跳过。记入规范第 3.8、17.3 节。
  - `windows-2022-checks`：基线之后的各步在前面的步骤失败时也照跑，一次运行把各项结论拿全。
  - `windows-2022-checks` 的两步工作流脚本（基线、exFAT 逃逸组、四种转储配置下核心判 L0（d）已在运行器上通过之后剩下的两处）：
    “排除登记补不上”一步改为只带读权限、改权限两项权利打开注册表键来加、撤那条拒绝写值的权限——`Set-Acl` 按可写方式开键，
    加上之后就撤不掉自己加的那一条，用例通过了步骤却失败；“普通用户下重跑逃逸测试”一步把新建的用户加进
    Performance Log Users 组（计划任务要“作为批处理作业登录”的权利，普通用户缺省没有，任务一直没起来），
    两分钟内没起来就不再等，并打出任务状态与任务计划程序的日志。
- `clairmap doctor`（Windows）：程序放在没有访问控制的卷（FAT32、exFAT）上时，不再报 `SANDBOX_RUNTIME_ACL` 这条 error
  ——它的修法在这种卷上做不到；只留 `SANDBOX_LOCATION_NOACL` 的提醒，退出码不再是 11。
  Windows 11 实机验证时发现。
- 沙箱（Windows Server 2016）：文件解析在 14393 上整个不可用——“禁止创建子进程”这项策略的读回接口从 Windows 10 1709 才有，
  14393 上查询失败，被当成读回与施加的措施不一致，试启动与每次启动都被拒绝（`doctor` 报 `SANDBOX_REQUIRED_MISSING`，退出码 11）。
  现在旧系统上这项读回记为“系统不支持”，P 由作业的活动进程数上限把关；新系统上读不到仍然拒绝。Server 2016 实机验证时发现。
- 沙箱（Windows Server 2016）：实机确认产品实现在 14393 上的等级是 L2——系统不接受“lowbox 令牌加缓解策略属性”，核心按原有的
  退路不带缓解策略启动，十项缓解策略记为未施加，照常解析并提示。机制没有改；降级矩阵与 worker 进程级用例按系统实际行为断言
  （旧系统上期望 L2 与恰好这十项缺失）。规范新增第 17.4 节记录 Windows 11 与 Server 2016 上的实机验证结果。
- `cargo xtask crt-static`：沙箱 worker 的导入表里不得出现 `bcrypt.dll`（Server 2016 上它在 LPAC 沙箱里初始化失败，
  导入它的程序起不来）。现在的 worker 没有导入它，这条检查防的是以后。
- 测试：沙箱降级矩阵里要求“WER 排除登记已在”的几条用例自己补登记，不再依赖别的测试先跑过 `clairmap init`
  （干净的机器上单独跑这一组会有 5 条失败；产品路径本来就会自动补，不受影响）。
- CI：两个 Ubuntu 运行器的构建缓存按系统版本分开。此前共用一份，24.04 上编出的 SQLCipher 目标文件引用 glibc 2.38 才有的符号，
  拿到 22.04 上链接失败（`undefined symbol: __isoc23_strtol`）。
- xtask：`crt_static` 的一条测试用 `Path::ends_with` 比较 Windows 写法的样例路径，在 Linux 上失败；改为整条路径比较。
- clairmap-platform：两处 `collapsible_if`（clippy -D warnings 失败）；Win32 调用不加 `\\?\` 前缀，路径超过 260 个字符时失败。
- fmtkit：`.properties` 的转义值（`\uXXXX`、`\=`、续行）抽取时不还原，导致埋设值核验不到。
- fmtkit：PDF 表格里放不下一行的 keep 子串被静默折断，现改为报错。
- fmtkit：点分子网掩码（如 255.255.252.0）被 validate 当成非保留公网地址；Windows 设备路径 `\\.\…` 被当成 UNC 路径。
- fmtkit：PKCS#12 不核对 MacData，错误口令约 1/256 的概率被当成解开；现按 RFC 7292 核对 MAC（与 OpenSSL 的 SHA-1 / SHA-256 MAC 互验）。
- fmtkit：xlsx、docx、ODF 抽取的平铺文本里相邻单元格连在一起，邮箱后接字母开头的单元格时被误报为非保留域名，
  主机名接 IP 时读出非保留地址。
- fmtkit：转义写法的 Windows 路径（`C:\\x`、`HKLM\\SOFTWARE`）被当成 UNC 路径；宏文档的 VBA 压缩流被当成文本扫描，
  偶尔拼出假邮箱；JSON 字符串里 `\n` 转义的 PEM 被报 base64 非法。
- fmtkit：p12 / pfx 的私钥包（pkcs8ShroudedKeyBag）不解开，私钥无法按 `private_key` 埋设；现用口令解开后以 PEM 私钥块
  加入抽取文本（与 `openssl pkcs12 -nodes` 输出一致）。
- fmtkit：`.reg` 字符串值的 `\\` 转义不还原，UNC 路径按原值埋设核验不到。
- fmtkit：`images.login_screen` 同时给 `footer` 与 `org` 时 `org` 不画；现画在品牌区抬头。`known_hosts` 支持逐条指定是否哈希。
- fmtkit：抽取器对 `BEGIN ENCRYPTED PRIVATE KEY`（PKCS#8）与 cipher 不是 none 的 OpenSSH 私钥从不用口令解开，这两类文件的口令没被核验；
  现按 PBES2 / PBKDF2 与 bcrypt_pbkdf + AES 用候选口令解开并把明文私钥块加入抽取文本，解不开时记入 `encrypted_parts`，validate 报“加密内容无法解开”。
  validate 试口令时，`where` / `note` 提到该文件的候选口令先试（OpenSSH 每试一个口令要一次纯 Python 的 bcrypt_pbkdf）。
- fmtkit：行业语料里漏进澜川银行缩写与旧输出的几处写死值：`write_navicat_ncx` 新增 `win_user`、`write_ipynb` 新增 `meta_key`、`write_har` 新增 `timings` / `page_timings`、
  `PptxBuilder` 新增 `footer_date`（默认值都保持旧输出）；`mail.eml` 附件的 `content_type` 已带 charset 时不再重复写；`images.login_screen` 只在 https 地址栏前画安全锁；
  `windows_check` 的 sshkeygen 一类在 Python 3.12 以上的 Windows 上先收紧私钥副本的 ACL，否则 Win32-OpenSSH 报 bad permissions。
- 多个进程同时启动时，迁移前备份的 WAL 检查点撞上别的连接持有的检查点锁会立即报“数据库忙”，启动偶发失败；检查点改为按 busy_timeout 重试。
- 多个导入同时写一个项目时，写事务上的 SQLITE_BUSY 被归为一般数据库错误、重试分支不生效，导入约 20 秒后以内部错误中止；
  现在统一映射为“忙”，组提交、开批次与收尾在 5 分钟期限内带抖动重试，期满以可重试的 CONFLICT 返回。
- 续导重做条目时（remind 策略）丢失出处引用，源文件内容已变时条目被改指向新文档；现在保留原有引用，内容已变记 failed(source_changed)。
- 导入的重排窗口只按条目数限界，路径很长时内存可达数百 MiB；现在同时按约 32 MiB 的估算字节限界。
- 导入登记长操作后不再复核项目状态，与归档并发时可能在已归档的项目里写完整个批次；现在登记后复核，已归档即拒绝。
- 对象文件被别的程序占用（Windows 共享冲突、锁冲突）时被当作损坏重写；现在该条目记 failed(locked)，重跑即可。
- 对象存储连续写入失败（例如暂存目录权限坏掉）时每个文件各自慢速失败；现在连续 64 个即以 storage_io 中止，修好后重跑即续导。
- 一级分片目录被外部删除后，写入同一目录下的新对象被误判为项目已被删除而中止导入；现在自愈重建。
- 读不了操作锁文件时 batch list / show 与导入报告整条命令失败；现在该批次显示为“状态未知”。
- CLI：用法错误原样回显参数值（含笔记正文与控制字符）；stdout 管道提前关闭时 panic；全局选项带值写在命令前时帮助找不到命令；
  终端逐行输入读取出错时笔记被截断后保存；Linux 上剪贴板为空时报内部错误；含糊的 ID 超过 10 个匹配时总数写错。
- 出处相关类型的 Debug 会带出路径与下载地址，改为手写（只输出 ID、计数与有无）；Zone.Identifier 解析的中间副本清零。
- 首次 CI 运行（2026-12-01）暴露的问题：
  - **产品行为修正**（唯一的一项）：`ensure_private_dir` 遇到已存在的目录不再无条件收紧，改为先检查、后决定：只有检查出收紧能解决的发现
    （Windows 的 ACL 内容类、Unix 的权限位类；与 `clairmap init` 的权限修复共用 `code::REPAIRABLE` 一份清单）才收紧，已经正确的目录不做任何权限写入，
    所有者不对、重解析点、嵌套过深不触发收紧。此前并发创建同一个 `master.key` 时，晚到的一方会改写先到者正在发布的临时文件与 `master.key` 的 DACL，
    Windows 上可能留下没有当前用户允许项的 DACL，随后读取被拒（`ACL_NO_USER_ACE`）。Unix 的收紧结果不变；只有两种本来就失败的情形错误类型变了：
    目录里有符号链接、或属主不是当前用户，而又没有别的可收紧发现时，由 I/O 错误改为“验证不通过”（仍然失败，不写任何权限）。见 ADR-0026 的补充与 crypto.md 4.1。
  - **测试修正**（不改产品行为）：Linux 上 doctor 的 `sec_002_an_interrupted_master_key_is_told_apart_from_a_lost_one` 用 `fs::write` 新建的
    `master.key` 是 0644，被判为 `MODE_TOO_OPEN` 而跳过深度检查，改为先用 `create_private_file` 建出私有文件再重写；Windows 提升令牌（托管运行器）下
    `std::fs` 建出的对象所有者是 Administrators，平台层按设计报 `ACL_OWNER_MISMATCH` 警告，`plt_007_overlapping_dirs_after_init_report_only_the_overlap_warning`
    与 `sec_002_init_adopts_a_backup_master_key_placed_in_an_ordinary_directory` 只在“std::fs 新建对象的默认所有者不是当前用户”的环境里容忍这一条警告，
    普通环境下断言照旧严格；`plt_005_concurrent_creators_of_the_same_master_key_get_exactly_one_winner` 读取失败时在 panic 信息里附上密钥目录与各子项的
    安全描述符，断言不变；导入等写锁的四条计时测试占锁时长由 1200 毫秒加到 3000 毫秒，“至少 3 次进度”的门槛不变。
  - 新增测试：已经正确的私有目录再调用 `ensure_private_dir`，目录与各子项的安全描述符前后不变；目录正确而只有子项带多余授权时照样收紧；
    “收紧能解决”的清单只有一份且覆盖 ACL 内容类与权限位类；测试对所有者警告的容忍恰好只在平台层真会对 `std::fs` 建的目录报这条警告的环境里生效。
  - **第二轮测试修正**（PR #1 的 Windows 运行器上三条失败，均不改产品行为）：
    - `sec_002_create_private_dir_has_single_protected_user_ace`：运行器以内置 Administrator 账户运行，SDDL 把所有者与受托人写成别名 `LA`，
      测试却拿 SDDL 文本与 `S-1-…` 直接比较。改为拆开 SDDL 后按 SID 比较（别名经新增的 `win::canonical_sid_string` 还原成完整 SID），
      逐项断言所有者、`P` 标志、唯一 ACE 的类型、继承标志、权限与受托人，没有放宽。产品代码不解析 SDDL 文本。
    - `ing_002_handle_queries_report_identity_tag_and_final_path_of_an_ordinary_file`：运行器的临时目录是 8.3 短名，最终路径是长名；
      测试改为先把目录规范化再比较。产品里导入根先经 `resolve_root`（`fs::canonicalize`）规范化，后代路径由枚举得到的长名拼出，
      `open_regular` 收到的期望路径已是长名，不受影响。
    - `ing_012_a_file_replaced_by_another_of_the_same_size_after_the_first_pass_is_source_changed`：测试的伪随机内容生成器用 `seed | 1`
      作初始状态，种子 8 与 9 给出完全相同的内容，用例实际没有换内容；本机靠修改时间变化在第二遍复核时报 `source_changed` 而通过，
      运行器上重写落在同一个修改时间，复核放行、对象存储重算的哈希也一致（内容本来就相同），于是正确地成功了。生成器改为先把种子做双射混合；
      用例拆成“修改时间随写入改变”和“把修改时间改回原值”两种，后者确定性地走到对象存储的哈希比对。新增回归测试：同长度不同种子的内容互不相同。
- docs/specs/ontology.md 第 273 行的示例 `["a\0b"]` 里混入了一个真实的 NUL 字节，ripgrep 会把整份文件当二进制跳过；改回转义写法 `\0`。
- `crates/clairmap-core/src/infra/db/tests/write_path.rs` 的两处字面量（`'\0'`、`"SELECT 1\0; …"`）写的是真实的 NUL 字节，同样让 ripgrep 跳过整个文件；
  改为转义写法，测试行为不变。受版本控制的 .rs、.md、.toml、.json、.yml 文件（不含 testdata）里不再有 NUL 字节。
- 密钥目录里有无关条目时的错误提示（`KeyError::UnrelatedFiles`）中间夹着一大段空白（字符串续行少了反斜杠），已去掉。
- 切片 2b 对抗式审查的修复（2026-12-01，30 条发现）：
  - 项目层配置：`project config-unset` 对库里确实存着的行一律放行（不认识的键、移出白名单的键、不合规的值都删得掉），
    删除不因为别的坏行而被拒绝，删除后还有坏行时提示；此前这些行会卡住该项目的导入、随手记与其余项目层命令，而错误提示给的
    补救办法走不通。白名单与值的校验下沉到唯一的写入口 `modules::project::set_config`（新的 `ProjectError::Config`）。
    契约 `cli.project-config-change-result` 新增 `key`，`entry` 改为可选（删除本程序不认识的键时没有生效值；该契约是本切片新增、尚未发布的）。
  - 环境变量名的大小写与操作系统一致：Windows 上不区分（`doctor` 不再把确实生效的大小写混写变量报成“不会生效”），
    `doctor` 筛选 `CLAIRMAP_` 前缀不区分大小写（Unix 上小写写错的变量也报）。`config list` 的文本抬头在文件不存在、
    有键来自环境变量时不再说“全部取缺省值”。
  - 主密钥导入：两个进程同时导入同一把时，撞上“已存在”的一方读出现有的那把，是同一把就保留标记、照常成功（此前删掉标记，
    这次导入永远记不进审计）；标记已被并发的另一方补记删掉时按链上已有的记录报 `recorded`，标记不见了而链上也没有这次导入时
    以 `INTEGRITY` 失败，两种情形都不再报“待补记”；只有项目目录而列不出来时
    当作无法核对、不安装；全局库是空文件时不把它建成新库；`Engine::init` 被直接调用时自己开写作用域、照样先补记
    （`Engine::init`、`Engine::client_info` 改为 crate 内部可见，适配层经 `run_command`）。
  - 主密钥导出：目标按物理位置（文件身份逐级比对）核对是否在数据目录或密钥目录里，符号链接后接 `..`、UNC 回环指回去的同样拒绝；
    临时文件或读回不通过的文件删不掉时给出路径（警告 `EXPORT_TEMP_LEFT`、错误信息不再说“已删除”）；Linux 上目标是 FAT32、exFAT
    时照常导出并警告（`clairmap-platform::create_private_file_best_effort`），`create_private_file` 收紧失败时删除刚建的文件；
    Unix 上 `access_restricted` 先按文件系统类型（vfat/msdos、exfat）判断。（当时写的“这类卷拒绝收紧权限位”与实测不符，见本节末条。）
  - 审计：`client.json` 丢失而数据目录里已有全局库或项目目录时，自动初始化与 `init` 拒绝新建设备身份（`NOT_FOUND`，提示从备份恢复），
    不再悄悄换身份让已有的检查点全部失效；`CheckpointSigner` 收窄为只能对检查点签名（`sign_checkpoint`）；可写项目会话在 panic 展开途中
    不写检查点；`log query --all` 取页时读失败的链列进 `skipped`（只剩一条可读链时也一样），归并时每次取页临时打开项目库、
    同时只开一个。
  - 命令注册表：Schema 里是枚举的字段，命令行可选值必须恰好是枚举的取值（`commands::validate` 检查，`log query --via`、`--outcome`）；
    `key import` 的示例参数在非测试构建里绝不移动真实的主密钥；`key import` 帮助示例改为 NTFS 格式的 U 盘。
  - 测试：“只读命令不写检查点”的两条测试此前恒真（准备阶段的写命令已把检查点补齐），改为先在大阈值下准备、断言每条链都有
    未覆盖的事件，再把阈值调到 1；升级测试框架的冻结点清单钉成只追加的登记表（名称、版本、种子摘要），并检查每个冻结点都有
    自己的升级测试；clairmap-cli 的端到端测试去掉子进程环境里全部 `CLAIRMAP_` 变量（不区分大小写），进程内测试与直接构造引擎的测试
    用新增的 `Engine::without_clairmap_env`（不读 `CLAIRMAP_` 开头的进程环境变量，其余照常；只在测试构建里有，见下一条）；
    补上补记失败、并发导入（含已有全局库时另一方先补记）、标记被外部删除、标记冲突、只读打开不恢复等用例。
  - 文档：log-events.md 第 3.1、4.5、4.7 节（延后补记事件的入口与客户端、整库回滚不需要主密钥、M1 不自动换设备身份），
    crypto.md 第 4.5 节，command-api.md 第 1、8.1、11、13 节，ADR-0033 新增第 7 节“审查之后的补充”；M1.md 的 SEC-012 行注明只覆盖配置层，
    遮挡输出另记待验收；`config set` 与 `project config-set` 里打开遮挡模式的示例注明遮挡输出随切片 9 生效、目前只记下设置。
- 切片 2b 审查修复之后的裁决与复核修正（2026-12-01）：
  - `key import` 不迁移全局库（改判上一轮“迁移并立即记”）：先以只读方式判断全局库可用（存在、用当前主密钥打得开、没有待执行的
    迁移、不比程序新）才打开写连接立即记；旧版本、比程序新、空文件、打不开时一律不打开写连接，留待补记标记（`audit = deferred`），
    由之后第一个写命令按正常路径迁移并补记。`key import` 因此除了立即记的那一条事件不改数据目录（PLT-005 第三类“只写密钥目录”）。
  - 待补记标记新增可选字段 `via`（执行导入的入口，契约 `keystore.key-import-pending` 新增可选字段，不升主版本；没有它的旧标记照旧可读）：
    延后补记的 `key_import` 以它作事件的入口（LOG-001，`log query --via mcp` 查得到经 MCP 做的导入），补记它的命令的入口记在
    `detail.recorded_via`；立即记的事件不变。ADR-0033 第 5 节第 5 条改为四项并写明原因。
  - `key import` 在“导入时还没有全局库、读标记前另一方恰好完成初始化并补记”的窗口里不再误报 `INTEGRITY`：标记不见了时先只读查一次链，
    查到同一次导入报 `recorded`，查不到才是 `INTEGRITY`（新的测试挂钩 `on_next_deferral` 让这个窗口可以确定性地复现）。
  - `project config-unset`：键合规而库里没有规范键、却存着用户给的原文键（如带首尾空白，只可能由别的版本或直接改库写入）时，按原文删除；
    此前删的是规范键、报“没有变化”，坏行永远删不掉。
  - 数据目录里只有项目目录、`client.json` 与 `global.db` 都不在时，错误信息把“全局库也不在”一并说清，并建议从同一份备份一并恢复两者。
  - `Engine::without_clairmap_env` 与命令定义里的示例参数 `CommandSpec::sample` 移到 clairmap-core 新增的 `test-support` 特性后面（本 crate 的测试
    另有 `cfg(test)`），clairmap-cli 只在开发依赖里启用它，发布构建（`cargo build -p clairmap-cli`）里没有这两个接口；`EnvSource` 的固定变量集
    同样只在测试构建里有。`cargo xtask arch` 新增检查：`test-support` 只能在开发依赖里启用，不得进 `default`、不得由别的特性转开；
    `cargo xtask ci` 增加一步按发布构建特性集（不含测试目标）对 clairmap-core 与 clairmap-cli 跑 clippy，因为 `--all-targets` 那一步检查的是带测试接口的一份。
  - 测试：`log_007_all_keeps_at_most_one_project_database_open_at_a_time` 改为在数据库层计数（读写与只读的项目库句柄从打开到关闭都算），
    此前只在 `read_chain` 内部计数、按构造恒为 1；主密钥导出的 UNC 回环一项在管理共享不可用时直接向 stderr 写一行跳过说明，不再静默。
  - 文档：crypto.md 第 4.5 节写明“取不到文件身份时只剩字面比较”是物理位置核对的已知边界；command-api.md 第 1、8.1 节，log-events.md 第 3.1 节，
    ADR-0033 第 5、7 节，M1.md 的 SEC-014、LOG-007、ARC-013、PLT-005、LOG-002 行同步。
- 不能限制访问的卷上的密钥保护（Linux 实机发现，2026-12-01；SEC-002、SEC-014，ADR-0033 第 7 节第 6 条；其中“拒绝”的部分已由用户
  2026-12-02 的决定改为允许存放并提醒，见 Changed 的末条；判定表、读回核对与只清理自己建的东西保留）：
  - Unix 上密钥目录可以放在 FAT32 / exFAT 上（以 `uid=当前用户,umask=077` 挂载时检查通过）。现在先判文件系统、后看权限位：
    `check_private_dir` 报 `NO_ACL_SUPPORT`（附平台的修复建议），`ensure_private_dir` 在建任何目录之前返回 `NoAclSupport`，
    与 Windows 一致；Windows 上也不再留下空的密钥目录。
  - 判定移到新模块 `clairmap-platform::volume`：除 vfat / msdos、exfat 之外，旧 ntfs 驱动、hfs、vboxsf 算“没有访问控制”，
    FUSE（含 fuseblk、virtiofs）、ntfs3、hfsplus、udf、iso9660、9p、nfs、smb / cifs、ceph、coda、afs 算“无法确认”，两类同样拒绝；
    macOS 另认“忽略所有权”的卷。魔数取自 `linux/magic.h`，不在其中的从内核模块的反汇编核对。
  - 严格版 `create_private_file` 与 `create_private_dir` 建好后经句柄读回文件系统、权限位与属主，不符就删掉刚建的东西再报错
    （只删自己建的、目录只删空的）；此前 vfat、exfat 对属主的 chmod 返回成功而不生效，严格版照样“成功”。
  - 尽力版不再看 chmod 的返回值，导出警告只来自读回（`access_restricted` 另核对属主）；警告文字补上“无法确认”的情形。
  - `key export` 的读回本身出错时同样给出 `NO_ACL_SUPPORT` 警告（此前不警告）：只有确认能限制才不警告。
  - 数据目录里的 `client.json`、`project.key` 改用尽力版（`keystore::files::Home::DataDir`），数据目录放在这类卷上的行为不变。
  - 注释与文档里“vfat / exfat 对收紧权限位返回 EPERM”按实测改写；测试在临时目录落在这类卷上时按实际文件系统断言或如实跳过。
- 规则集结构摘要递归排序 JSON 对象的键；单独构建 CLI 或与 worker 一起构建得到同一指纹。旧指纹只会被标为过期一次，提及 ID 不变。
- 跨项目检索先记开始、完成后再记收尾，审计成功才交付结果；索引维护合批写入短字段并保存续写位置。遮挡配置说明明确仅覆盖已接入的 CLI 命令。
- 检索的约 2 秒工作预算从运行时与项目库打开之后起算，首次运行的初始化与迁移不再挤占检索时间（此前在新数据目录上第一次跨项目检索可能报部分结果）；界面入口可以发起跨项目检索（PRJ-010 的 M3 部分），MCP 等入口仍拒绝。
- 修正沙箱进程池的停滞子文件测试：改用不产出结果的 worker；测试体 panic 时保留原始错误，不再因结果通道断开而误报总时限。
- 图谱读取不再重复装配规则：核对持久化的规则指纹与输入版本，减少证据校验的重复读取；预算用尽的列表可从已校验位置续读。
- 修正同一进程首次并行打开数据库时，SQLCipher 尚未初始化完就设置密钥，导致 `global.db` 偶发打不开并误报完整性失败的问题。
- 修正首次导入的第 0 代解析证据被图谱误判为完整性失败；发布失败仅记录固定类别，区分完整性、限额、过期与存储错误。
- 抽取与图谱统一使用同事务事实提交回调：截断、存储丢弃和缺规则基线也登记待更新；模型整分区、放宽判真和整列表头对齐同一套版本核对，旧证据不冒充当前。
- 图谱列表按规范端点、关系类型与身份属性聚合同组边，详情可逐页查看各基础边证据；新增有界 `entity stats` 以及区分资料历史退役与真删除的图谱接缝。
- `llm config-add` 支持桌面界面的口令通道。`llm test` 报探针进度，支持中断并返回已完成的探针，配置仅在完整收尾时写回。
- 原文定位核对抽取时登记的规则指纹，复用已有图谱证明，保留手工放宽模式的实际装配选项，省去读侧编译。
- 并发升级加密库时，备份写锁内复查迁移版本，其他连接已完成全部步骤时跳过重复备份。
- 编辑冲突与删除计划变更分别提示如何重试。编辑及删除提交后推进图谱，详情与邻域待确认时交付覆盖状态。按块或区间定位先筛相关提及再分页。
- 删除模型配置和撤销项目模型词表改用破坏性确认。模型、图谱投影和抽取提示支持机读代码，块抽取会说明为何跳过，并保留零块重跑前的提及。
- 解析统计和批量重试按可见资料的最新有效任务计算，删除资料或编辑笔记后退役的任务不再抬高失败计数。
- 项目问答全文按资料合并多词命中，自动扩展口令同义词并记录检索版本。证据不足单独标记，有限回答附实际缺口，引用可查看高亮原文。
- 项目问答分别记账原文读量与模型回包，重叠窗口只扣一次。配置键命中时返回同块原值，新增实体列表和文档正文视图。追问直接带已复核的活证据，停止后可重新生成。答案只展示已知缺口。
- 项目问答区分规划预算与实际历史缺口。发布每段预览前复查取消标记，验证阅读器选区并交付可引用的选中原文。
- Unix 上模型共享调度的锁文件在创建时即限制为属主读写，避免并发读回私有目录时误判调度状态。
- 直接运行 `search project-text` 时，两秒预算仅用于索引扫描，超限返回截断和覆盖状态。问答工具保留单次调用期限与取消检查。
- 网站路径按独立站点或文档作用域归并，文件名和签名指纹降噪；缺少结束记录的普通 ZIP 标为截断，带长 BMPString 属性的 PKCS#8 仍按密钥解析。
- 阅读器选区问答明确告知模型如何原样使用定位参数，并回归验证首个工具调用及引用。图谱与筛选测试注入读取预算，worker 启动测试改用与核心一致的标准输入管道并核对完整握手帧。
- 大项目按任务种类直接读取队首，待办计数随入队和状态流转更新，解析时间估算按容器树取数。全文索引分批认领并发布小目标，同一文档的小目标共用一次任务认领，复用连接上的语句和同一出处或块的字段。键值规则共用同一键路径的小写末段。
- 后台流水线区分排队、运行和追平，预算调用先推进索引并缩小解析与图谱批次；图谱失败记录真实尝试时间和次数，CLI 随手记接续到抽取。图谱总览首屏同时统计节点和关系，图谱分页可与索引和问答并行，高吞吐提示按输出方式呈现。

- 大日志按块 ID 直接定位，文档首页复用解析摘要的块数。项目全文从低频词组缩小候选，预算不足时保留已核对的结果；资料筛选按实际写入修订续页。问答正文跳过文档属性，按行读取并引用表格。
- 图谱总览用较小的首页同时交付节点和关系统计，续页沿原游标补足计数。资料列表按导入时间排序时，同一毫秒内按首次文件名排列。
- 规则换版时，流水线按资料数提示等待同意重抽，浏览保留仍有证据的上次发布。凭据关联的主机和账号交付可确认的规范值，保留账号原有作用域。
- 资料导航摘要回填纳入流水线的本次处理数。资料分面补齐未分类、未判断、敏感级别与批次开始时间的显示名。
- 配置键名不再作为账号的系统标识，扁平配置取同前缀的唯一主机。图谱投影分报待处理资料与失败资料。凭据对照日志中已核实的未签发值标为示例。
- 流水线解析按批次实测耗时调整下一批的条数，普通资料结束时省去无关的长树估算。SEC1 密钥文件有完整公钥时，沙箱 worker 补出公钥指纹，展开件也可据此归并私钥。`rule list` 文字输出分列状态、启用规则数与告警数。
- 口令复用按用户名和已确定的作用域判断账号是否不同，避免把作用域未定的同名账号误判为确定复用。
- 图谱流水线预计算项目的实体与聚合关系总量，总览首页交付两项总量。续页扩大核对窗口，邻域和按大类浏览批量读取边证据。资料实体子件汇总分计本件有证据和仅子件有证据的实体。
- 抽取按字段与值形态识别 API Key，保留已标明的示例。便签支持域账号括注、同一短句的主机与账号，以及紧接明确口令后的复用候选。名册保留有同行证据的示例邮箱边，证件台账按姓名形态与证件校验消解含糊列义。账号采用写明且合法的服务端点，连接串与 URL 保留已核对的账号、口令子项。
- WireGuard 私钥用项目内 HMAC 规范值归并。显式标作示例的访问密钥带示例标签，配置键、便签短句和表格同一记录内补充账号与口令的局部绑定。
- 风险重算按资料和证据依赖保留待重新发布的发现，独立资料继续分析。流水线续跑会越过仍等上游发布的资料。项目词典恢复原样时，即使另有资料等重抽，流水线也会核对并恢复原投影的发布证明。升级旧项目后等摘要齐备再复核个人信息发现，流水线显示并可重试失败的实体决定（GRF-008）。
- 风险段把相关资料尚未发布的待办列为上游等待，图谱半程发布时按已有证据依赖核对。风险分析的收尾审计记录规则装配、首次取得非空待办批的耗时和是否触及预算。流水线状态查询复用同一进程内、规则输入未变时的装配指纹。
- 风险分析标记超过关系读取上限的待办并推进独立资料。实体待办也可报告上游等待，项目级个人信息保留到新版摘要追平再判消失。
- 风险段的 `pending`、发现覆盖的 `pending_documents` 和流水线风险段的 `remaining` 收窄为当前可推进的资料数。等待上游发布的资料另报等待计数。
- `clairmap doctor` 在 OCR 模型缺失或校验不符时，提示补齐模型后用 `clairmap parse run --ocr-pending` 补做 OCR，无需重新导入。
- 测试（试用反馈）：前端“千节点布局”测试的时限与它自己写的上限统一为 30 秒，机器忙时不再被 Vitest 默认的 5 秒判超时；规模与断言不变，不改产品行为。
- 桌面版风险分析（试用反馈，PLT-019）：后台推进为前台写命令让行时，桌面后端改用核心的协作让行信号，结果报“让行”而不是“中断”；前端收到让行不再约每 1.5 秒重发，等写命令结束再唤醒，写命令在跑时不发后台调用（BUG11-D1，gui.md 第 6.16 节与第 13 章同步修改）。“开始风险分析”改为前台长任务：后台任务面板里占一行，显示已用时间，可以停止，完成后收进“刚完成”；在跑、跑完、失败的状态放在应用状态里，离开发现页再回来仍在。停止、让开或没做完之后，发现页给“继续风险分析”，说明里照实写保存了几份、还剩几份；后台流水线不做风险分析时不再写“后台会接着做”。
- `clairmap search filter --category` 按与 `doc list --category` 相同的生效类别筛选资料，支持 `uncategorized` 查询未分类资料。
- 文件导入按提交组批量登记解析待办并更新资料导航摘要，减少只登记导入的开销。导入进行中，导航可能暂时跟不上，导入结束后与已登记的资料对齐。
- 桌面版阅读器（试用反馈 23、26、27、39，PRV-004）：工作表放在限了高的内层表格框里时，块窗口不再没人滚动也前后来回读，“还在加载”会消失；续读改为只在用户滚动时检查两头、一次只朝一个方向读，内层表格框里滚到头也会续读。离开资料页后，提及的逐条定位与“子件里的实体”的汇总翻页停下；离开发现页、实体页后，证据片段、文件名与实体的主要信号不再取下一条，不再和实体列表、检索抢核心。阅读器里查找找不到时，给出“用检索查整份资料”，一键带着查找词去检索页；查找栏分两行，控件一行，说明与这个按钮一行，中栏窄时说明折成一行省略。
- M1 断网冒烟能拼接 strace 的无空格续行，避免把拆成两行的成功 `execve` 误报为预期之外的网络调用。
- 配置格式识别接受分隔符前带空白的键，FreeRADIUS 的 `clients.conf` 可以按键值配置解析并抽取共享口令。
- 桌面版打开资料与回资料页慢（试用反馈 36、37、39，BUG-14）：打开或恢复一份资料时名单先读、首屏正文次之，提及、子件、出处、是不是笔记、发现标识排在它们后面；回资料页先出名单，上次打开的文档等名单回来再读，期间离开就不再读。桌面后端的只读调用不再每次新建引擎，改从引擎池借（从最后一次用户操作起闲置满 30 分钟整池释放，界面定时的查询不算在用；会写的调用或带口令的命令前后、关窗口时整池释放；带 `reveal`、`all_projects` 的读取照写命令办），并在后端排队、一条接一条，用户正等着看的读取排到队首；并发读不再比串行慢（gui.md 第 13.42 节）。
- BUG-17：遮挡模式按文档内已识别的秘密原值遮挡正文中的重复出现和同值提及，短值未扩展遮挡时提示。提及列表在覆盖无法核对时给出相应提示。
- 识别 MySQL 建账号、改口令和授权语句里的单引号明文口令，以及 SQL Server 建登录名、改登录名、建用户语句里引号内的口令（含 `N'…'` 写法）；写在 `/*! … */`、`/*M! … */` 里的账号语句（数据库会执行）也认；同一行里跟在注释收尾 `*/` 后面的账号语句（包括 `-- */` 开头的行）也认。注释：新认的三类语句和 Oracle 写法只认从行首开始的语句，所以 `--`、`#`、`/*` 起头的行里认不出（同一行 `*/` 之后的除外）；多行块注释里单独一行的语句照认，其中的示例语句因此会报出来（跨多少行、从哪里起头、有没有收尾都一样）。SQL Server 不带 `N` 的 `PASSWORD = '…'` 和 PostgreSQL 的写法由原有规则认，写在任何注释里都照报，与改动前相同。整个值是脚本变量或格式占位（`$(…)`、`%s`、`%d`，以及名字全大写且含 `PASS`、`PWD`、`PW` 或 `SECRET` 的 `$名字`、`@名字@`）时，新增的三条规则（MySQL 单引号账号语句、`SET PASSWORD`、SQL Server 语句）不认；原有规则没有加这条排除，所以 Oracle 的 `IDENTIFIED BY "…"` 和 SQL Server 不带 `N` 的 `PASSWORD = '…'` 里，这些占位仍会报。SQL 代码里明确标作哈希的口令值（`PASSWORD = 0x… HASHED`、`IDENTIFIED BY PASSWORD '*…'`）不当口令；注释文字里直接写出的口令仍会提取。仍认不出的写法：一条语句里第二个起账号的口令、同一行里第二条语句（语句前面同一行还有别的内容就认不出，开头看着像注释、实际会执行的行也一样，例如 `#临时表名 …; CREATE USER …`）、MySQL 与 Oracle 账号语句换行后的口令、`REPLACE` 后面的旧口令、MySQL 的 `IDENTIFIED BY … REPLACE …`（新旧口令都认不出）、口令后面接 `DEFAULT ROLE`、`RETAIN CURRENT PASSWORD`、`FAILED_LOGIN_ATTEMPTS`、`CREATE OR REPLACE USER`、带引号的插件名、双引号的账号名、`BY` 后面不留空格、`ALTER USER USER()`、`SET PASSWORD = PASSWORD('…')`、MySQL 双引号口令、MariaDB `IDENTIFIED VIA`、Oracle 不带引号的口令与数据库链接口令、Oracle 账号语句里口令前的空白超过约 2000 个字节（改动前认得出）、`sp_addlogin`。PostgreSQL 的 md5 与 SCRAM 哈希、不带 `FOR` 的 `SET PASSWORD` 里的 MySQL 哈希仍会报成明文口令。旧项目换到新版后，这些改动不会自己生效：先执行 `clairmap extract run --stale` 重抽（`clairmap pipeline status` 会给出提示），再执行 `clairmap pipeline run` 更新风险清单；只重抽时风险清单仍是旧的，旧风险的证据显示为失效。
- BUG-23：`finding export --doc <文档> --rows evidence` 的 CSV 和 JSON 只导出指定文档的证据行，证据数与文档数仍按整条发现统计。
- BUG-19：CLI 帮助列出遮挡设置的覆盖范围，配置查询说明本机与项目层，项目全文检索报告截断原因和后续查法，提及详情去掉多余的空列表提示。
- BUG-27：检索截断提示说明 `search text` 最多返回 200 处，并按遮挡状态给出分块读法；`config list` 标明本机层面和项目层查看入口。
- BUG-21：界面里遮挡模式的说明改成和实际一致（试用反馈 52、53 号）：设置里列出的遮挡命令补上 `batch list`、`batch show`，与 command-api.md 第 15.5 节一致，前端测试逐条比对；“阅读器正文按原文显示”改成照 `doc show` 按值遮挡的实际写法（gui.md 第 13.3 节同步）；检索页的遮挡提示写明遮挡也可能来自项目层，项目层要用命令行 `project config-set display.mask_secrets false` 关。不新增遮挡开关、按钮或提示条。
- BUG-9：概览的“风险发现”按覆盖状态写（试用反馈 22、38 号）：从没分析过、正在分析、规则已更新、图谱没整理完时不再写“没有发现”，只有都已追平且为 0 才写；没追平时照常列出已算出的条数并注明还没分析完（command-api.md 第 19.2 节）。资料右栏“本文的实体”、阅读器图层栏的“提及 N 处”与规则页“规则包”的计数在读取期间写“统计中”，不先写 0。
- BUG-12：检索页一次回车只发一次检索，几次请求在途时只认最后发出的那次，不再出现完整结果被后回来的旧结果盖掉；索引追平那一刻，没追平时查出的结果自动重查一次（输入框里有没提交的改动时不重查）（试用反馈 27 号）。阅读器的“用检索查整份资料”带上这份文档的范围，检索页顶上显示“只查：〈文档名〉”并可一键改查全项目（试用反馈 46 号）。计数写“N 段”，不和文内查找的“处”混用，同一份文档里的结果按原文先后排（试用反馈 61 号）。
- `finding show` 的处置历史显示原因代码和期限。`finding export` 追加处置、期限和是否到期。接受风险的期限当天整天有效，到本地次日零点才到期。旧版按 UTC 零点计算，且不含期限当天。已保存的期限按新口径读取，填写过去的期限会报用法错误。`search text` 和 `search project-text` 的终端输出明示命中类型，使用“随手记原文”和“解析后正文”等中文名称。
- BUG-28（前端半）：桌面版后台推进不再空转：`pipeline.run` 返回已追平后不立即重发，等一个空闲间隔再看状态（写命令完成、窗口回到前台、切换项目时提前醒）；一次推进各段处理数都是 0、又没中断或让行、也没用完预算时一律照“没进展”退避（5 秒起，至多 60 秒），不管状态怎么说。循环抽到 `lib/pipeline.ts` 的 `runLoop`，用假时钟测试（gui.md 第 6.16 节同步）。
- 修复风险发现列表在同分跨页时跳过发现或反复返回同一页。升级后旧的翻页游标失效，需要从第一页重翻。
- BUG-29：桌面版后台推进进行时，普通读取不再排成一条长队：推进期间普通读取从 1 个位子放到 2 个，界面定时的查询（`pipeline status` 等）单走一条道、不排在用户读取后面，离开页面（换页、换打开的资料、切换项目）时摘掉这一页排着还没开始的读取；连续 3 次用满预算却没推进时后台推进改为退避。BUG-14 的密钥与会话前提不变（ADR-0040 修订节、gui.md 第 6.16 节同步）。
- BUG-41：按提及编号定位原文时，当前解析代中已发布的放宽规则提及通过规则与原文核对后可返回窗口。发现详情和证据导出按同一条件核对位置，识别到单条定位超限时仅该证据标为不可用。CSV 证据行为失效证据留空导航坐标。旧版导出 Schema 会拒绝新 JSON 证据行的顶层 `unavailable` 字段，读取前须更新 Schema。
- 数据库迁移备份的文件名标明迁移版本和半成品。回滚时按旧版程序的迁移版本选择最新的完整备份，`doctor` 在能确认升级起点时标出建议项。旧命名备份显示“版本未知”。
- UI-BATCH-2：桌面版检索在索引每一次从没追平变成追平时都提示“索引已更新”并给“重新检索”按钮（用上次提交的条件；不再只在第一次追平时自动重查）；核心发来的提示条同一句只留一条，其中不 sticky 的切页时收掉、切项目前发出之后才回来的也不再推，sticky 的（如启动时的主密钥提醒）留到用户关掉；遮挡状态（本机层或项目层）一变，检索页当前结果重取、组头文件名不再停在遮挡占位（gui.md 第 6.6、7.4、13.3 节）。
- 语义分析：回执计入拿不准，超出块数上限时提前失败（本来就不适用的任务仍跳过，同一输入不重复失败），暂停重做只保留最后一轮候选并按整项估时，命中判断按实际输出上限估时；桌面版的完成提示只计做完的任务，命中判断单列判为真、疑似误报与拿不准，分析页对退回排队的任务写“上次做了 N/M 块”、从第 0 块重做。升级前暂停过又恢复的任务若已混入两轮候选，升级不会自动清理，要用 `llm run --document <文档> --task <任务>` 重跑，`llm run --all` 会把它当作已完成跳过。
- 界面（试用反馈 #271、#274、#272、#112、#129、#113、#130）：切换项目时先回概览、清空资料页记下的位置与筛选，再点左栏“资料”是新项目的全部资料；名称框里还没生效的输入不再落到新项目；只按格式、目录、标签、批次等导航条件筛空时写“没有符合筛选条件的资料”并给清除，导航收起时列表上方用胶囊列出生效的导航条件、可逐个去掉，种类胶囊“全部”改叫“全部种类”；项目统一称作“简称 · 项目名”，同名时加公司全称，任何地方都不显示项目 ID，检索结果标出当前项目；导入、解析、抽取、语义分析的回执记在开始时的项目名下，途中切了项目时“查看这一批”不带按钮；打开项目切换器、进入管理项目时重读项目清单，命令行新建的项目看得见，命令行 `project use` 换了项目时窗口不跟着换，只有窗口的项目已被删时才换项目、回概览；跨项目检索结果上方说明打开别的项目的结果会切换项目、命令行的当前项目也跟着变；整理图谱、去看失败这类属于项目的提示切项目后去掉按钮、标明是上一个项目的，主密钥提醒等全局提示不受影响。
- 界面的发现页处置（试用反馈 #281、#282、#283、#284、#285、#301、#303、#305、#308、#270、#317）：详情里“其他发现”的行不再能勾进批量；批量栏列出名单（勾选时的等级、标题、编号、状态），可逐条移除，写出其中几条不在本页，跨页批量照旧能发；单条与批量各用一份处置草稿，换详情不再把批量栏的动作改回“确认”、把禁用的按钮变成可用，名单清空或换筛选后批量草稿回初始，等处置回执期间后写的单条草稿、后勾的条目不被清掉，单条与批量的报错各写各的，按钮写“处置这一条”“处置已选的 N 条”；换详情的读取期间不画旧详情的处置表单与证据入口，跳原文前核对选中的发现没变、也没离开发现页；成功提示按动作写（已确认、已标为已处置、已标为误报、已接受风险），回执同时回填“其他发现”；窗口拿回焦点、页面重新可见时重读当前页列表、统计与详情，勾选与草稿不动，勾选后读到状态有变化的条目标出来、翻页后仍记得，已展开的证据不收回第一页，重读失败时留旧列表并报错，换了筛选、新结果还没读到时旧行淡显、不能勾选，没读到时不留旧行；审计里处置单条发现的对象可点，跳到那条发现；有处置后新增证据的发现，处置按钮旁提醒新增证据会从这次处置算起；空的处置历史写“本发现编号暂无处置记录”；风险分析回执有消失的发现时写明已处置的仍按“已处置”列出，按“已消失”筛出 0 条而项目里有已处置的发现时提示可以去“已处置”里找。
- 资料注销、笔记编辑或文件与笔记来源切换时，停用失去最后一个来源的模型词条，旧命中可按规则变化重抽退役（#397）。升级用表头分析记录补登可证明的旧来源。升级与逐词核实共用资料历史中最严的分析路径，未知任务或候选类型按正文核对。未走过模型分析的当前资料只核对解析证据。有任一资料缺证时，全部旧词登记为来源未知并继续生效。确认、回执及审计记录条数，模型词表可查看停用与来源未知的状态。自检、词表列表、桌面词表页与注销回执提示仍生效的来源未知旧词条数。可用绑定项目的 `llm dictionary-revoke --unknown-only` 或桌面词表操作清除未知来源登记。只停用没有明确在用来源的旧词条，仍在用的可重新分析原资料收回。确认后新增停用对象须重新确认。获授权的 MCP 工具支持同一项目范围的局部撤销。桌面词表随队列刷新更新计数，资料注销完成后显示停用和来源未知的条数。 升级回执、自检与桌面显示升级停用数并提示重抽旧命中。可确认撤回升级停用，恢复为来源未知。
- 实体拆分后，按旧编号查看、写入、导出发现或提问（含重试）时，会核实编号指向。可核实的后继列在 `ENTITY_ID_SPLIT`（退出码 15）的错误详情中，合回再拆后的中间编号也受保护。规范号仍有原人工登记或同规范值的有效支持时可照常写入。去向存疑时读取带提示，写入默认拒绝；仍有可核实的当前一方时可明确用 `--current` 重试，问答与导出还须回传本次拆分错误签发的凭据。凭据只在签发的项目与客户端内有效，五分钟到期，首次提交有效凭据即作废，随后校验失败也须重新确认。桌面按核心签发的期限清除凭据，保留编号和重新发起提示。 核心拒绝过期确认时，若复核后当前一方仍可确认，会随错误签发新凭据，供用户再确认一次。问答与导出的 CLI 在同一次交互调用内确认。核对失败的原因类别会显示并记入审计。桌面在改题、选换模型、模型配置变化、改实体、导出筛选或选项后须重新复核，并在问答选择器旁常显当前非本机发送目标的出机标记。桌面问答只有在显示模型去向与配置名后才可发送，实际目标改变时核心拒绝发送并保留题目待重新确认。已迁出及未获准的存疑旧号优先返回拆分错误。只判断非零退出码的客户端仍能识别失败。穷举退出码、使用封闭错误枚举或按旧版严格 v1 Schema 校验的客户端需要补兜底或升级。
- BUG-42：修复无扩展名或配置扩展名的混合日志误判为 INI、导致正文无法检索的问题。结构化配置在出块前逐行核对，少量漏行时保留键路径并补存未交代的原文，超过比例线时按纯文本保留全文。明确的 INI 赋值允许补存更多原文，时间和日志级别标签不派生键。两种情况都报告首个未交代行号和总行数。整块省略与块内截断分别计数。SecureCRT 的描述续文保留到下一条会话字段前。JSON 和 YAML 的命名空集合保留键名，容器语法不出凭据提及。XML 退回纯文本时保留已识别的外部引用告警。
- 人工合拆账号后，增量和全量风险分析都按受影响账号的完整当前证据识别账号，恢复仍有证据的跨账号口令复用。高权限和与账号同名的口令核对所有当前用户名，有非示例支持时优先采用非示例，只有示例支持时保留示例用户名。支持资料换版时保留旧发现并等待发布，发布或退役后重算关联发现。
- 修复 Redis `.conf` 的空白分隔口令指令无法抽取凭据的问题（试用反馈 #310）。整份配置通过指令与参数核对后保留值的原文区间，注释仍作为段落保留。Redis 官方模板的示例口令照常上报，发现标为示例并降一级。
- 桌面问答按配置 ID 和端点核对发送目标，改显示名可继续发送。目标变动时返回 `qa.model_target_changed`（`CONFLICT`，退出码 4），审计记录配置 ID。模型列表读取失败时显示原因并暂缓发送。桌面各入口通过同一个发送函数，从显示状态取目标。已开轮的目标发生变化时，在连接旧服务之前就给出目标变更提示。
- 修复 Excel 和 OpenDocument 工作簿的自定义属性顺序不稳定的问题。同一工作簿重复解析时，属性块的顺序和证据定位保持一致。
- 同一张表先撤销一列再重跑表头（或反过来），已登记、已确认的人员不再全部退役：同一解析代次内，提及只改了分数、属性，或同内容退役后复活，人工登记、人工别名与拆分仍认它是原来的证据；换了内容、重新解析或已退役的提及照旧不算。拆开合并过的人以后，被拆出那一方的提及不论哪条退役、复活或改分，都不再算到合并方名下；同一位置签过的去向互相冲突时，或重新解析后签过的那条已不在时，没签过的提及不归任何一方。同一位置先后登记过两个人的，以后登记的为准，先登记的不会随重跑表头顶掉它。`entity show` 与 `entity list` 对没有有效证据的实体写明“已退役”，并给出找回的命令；因撤销列退役的，重抽找不回，要运行 `clairmap llm run --document <文档> --task header_map` 重新分析表头；图谱还没追平时只写“图谱待更新，证据待核对”。登记之后才在同一位置出现的提及目前不能随实体拆分，报错不再说完整性检查失败；拆分之后才归过来的提及要再拆一次仍会被拒绝。这两种数据都不变，报错写明先让那条提及退役再拆的办法；拆分补进见证后超过单次上限的，在签名之前报错。主机失去记录角色而退役后，它的提及可以重新登记。此前因撤销列、重跑表头退役的人员升级后不会自己回来，也不会有提示：只运行 `pipeline run`、不带参数的 `extract run` 或 `finding run` 都找不回，要对那份资料运行 `clairmap extract run --doc <文档>`，编号、确认与驳回、合并、拆分、别名、风险处置都还在；抽取被截断的，重抽可能没用。重新解析资料造成的退役，这条命令恢复不了，要在原处重新登记，以前的确认、合并、别名要重新做。不清楚是哪份资料时先运行 `clairmap extract run --all`，再运行 `clairmap pipeline run` 直到图谱追平，资料多时很慢。升级前同一位置的账号提及已经算到留下那一方的，升级后运行 `clairmap pipeline run` 会回到被拆出的一方；原资料的关系与风险不会随之更新，要对它运行 `clairmap extract run --doc <文档>`。账号合并后又拆开，再导入写着被拆出账号的新资料，新证据仍会算到留下的那一方，这次没有改；已经算错的，升级与重抽都不会改正，要用 `entity split` 把那几条拆出来，再与正确的账号合并（ERS-005、LLM-006）。
- 修复按 INI 读的配置里有一行没有分隔符（单独的括号、一个词等），整份资料就进不了图谱、出不了风险的问题。这类行现在留成正文段落，可以搜索。以前被拦下的资料要手动重解析：用 `clairmap pipeline failures --segment graph --reason partial_parse --limit 500 --json` 列出（超过 500 份时，把返回的 `next_cursor` 传给 `--cursor` 翻页），用 `clairmap doc show <文档 ID> --json` 查看，`parse.detected` 是 `ini` 的运行一次 `clairmap doc reparse <文档 ID>`。重解析后，问答里对这份资料的旧引用显示“来源已不可用”。没被拦下的资料不要重解析：以它里面的提及为依据的人工登记实体会退役，要重新登记（重新解析前会先列出来等你确认）；实体拆分、人工别名和人工选定也可能失效。
- 重新解析一份资料之后，人工登记的实体失效了可以在原处重新登记（EXT-010、NTE-003）；以前会被“当前图谱状态或证据不允许此操作”拒绝，补不回来。
  - 重新解析前先列出这份资料上人工处理过的实体，确认才做：命令行照抄名单上那一份的命令，桌面弹出名单；只想看名单用 `doc reparse <文档> --list-registered`。登记、合并、拆分、不得合并、确认、驳回、加减别名、选定候选过的都列，不论类型：决定写在这份资料上的算（别名取自这里、候选选在这里，人不在这里也算），做过决定的人在这份资料上有证据的也算。选定过候选、但没有对应实体的，列出那处文字。撤回了、被后来的盖掉了、早就失效了的不列。只确认或驳回过的 IP、手机号、账号等多半会自动接上，和看不出还有哪样管用的一起写一句“另有 N 个”，能展开看。因为停用规则等暂时没显示的也列，写明重新解析后就找不回来了。名单不判断别的资料撑不撑得住，有的会自动认回来，有的要重新登记；做完点名谁没了、怎么找回，人还在而确认、合并、别名或选定的候选没了的写明是哪几样，其余的写“都还在”。只说这一次少了的，说过的不再说，什么都没重新解析时不提。按一种读法看过的名单，不能拿去确认另一种读法。没有确认时什么都不改，退出码 2。
  - 用 `--read-as` 改读法、改回文本也一样先列名单。导入时只留下上面有人工处理过的实体的资料，读法不改并逐份列出，其余照做，退出码 10；桌面的导入勾选项与资料页的两个按钮相同。改完可以重新登记。
  - `parse run --ocr-pending` 补做文字识别时，上面有人工处理过的实体的资料留着不做并逐份列出，其余照做，退出码 10；`pipeline status` 与 `doc list` 一直写明还有几份没补做。识别关着或没有识别模型时写明打开或装好以后才需要确认；没有模型时不接受确认，登记不会白白失效。
  - 重新解析、补做、重抽之后，回执写明哪几个失效、哪几个只少了一份证据，以及重新登记的命令；`entity show` 对失效的登记给出同样的办法。
  - 重新解析以后又自动认回来的那一处，仍算在合并着的那个实体名下，不能再另行登记（以前会把它仅有的证据接走）；报错写明归谁。
  - 资料排着重新解析、还没做完的时候，不能把只靠它的一方从实体里拆出来，不能合并在它上面有证据的实体，不能在它上面选定候选、加减取自它的别名，也不能对名单上没有、在它上面有证据的实体做第一个决定（确认、驳回、不得合并、拆分等）：你看过的名单里没有这些，做完可能就没了。常见的 IP 只要有一处证据在排着的资料上，第一次确认也要等；大批补做识别期间会明显一些，做完就好。报错写明在等哪一份、先做哪一步（等口令的写先填口令）；别的资料排着不影响。口令永远找不回来的，只能注销那份资料。用 `llm column-revoke` 撤过的列，重新解析后模型可能又认出来，要再撤一次，目前不会提示。这时注销资料或笔记，如果有人工处理过的实体因此会整个失效，确认框里点名，带 `--yes` 的写在结果里。
  - 对已经失效的实体做确认、驳回、合并、拆分、不得合并、加别名，不再显示成功却没有效果，改为拒绝并写明原因和下一步。
- 实体拆分后，用新生成的编号查看、写入、导出发现或提问时直接执行，不再每次都报“去向无法确认”、要求加 `--current`。条件是拆分时划入的支持全部有效，并且都在编号当前指向的一方；有一条退役、对不上或落到别处时，仍要确认或改用更新的编号。拆分时涉及的任一方（包括留在原编号的那一方）有资料被注销后，新编号不能用，加 `--current` 也不行。提示写明原因、留下的支持归哪个编号；重新导入同一份资料后，新编号可能恢复，也可能另成一个编号（划入的是人员时多是这样），请到实体清单里按名称找；两方又合在一起时也可以再拆一次，之后用再拆出的编号。编号已经没有任何有效证据时，提示也改为请到实体清单里按名称找；因撤销列等退役、还能找回的，另提示用 `entity show` 看怎么找回。旧项目升级后，以前拆出的编号直接可用，不用重跑任何命令；之前加 `--current` 做过的确认、驳回、合并、别名和风险处置保持原样，图谱和风险结果不变。以前被拒绝的操作没有写入，需要的话重做一次。
- 修复模型复核规则命中时上下文越过行界、每份资料第一处容易被判成误报的问题。现在只送命中所在行里前后各至多 60 字节；规则要求的词（例如“口令”“密码”）不在这一段里的，例如值单独成行、标签在上一行，上下文照旧，可以越行，这一类的误判没有改善：日期、单号仍可能判成真，哈希也仍可能因为带进首行标题而判成误报；类型是口令哈希或文件哈希时，提示不再把哈希、密文列为误报理由。升级不改已有结果，旧版判断重抽后不再沿用，`extract status` 会提示至多几份资料要重跑、几份现在没法重判，`extract status --outdated-judgements` 逐份列出先重抽、再判断的命令，也给出整个项目一起做的两条（有资料现在没法重判时不给，免得整批重抽收回它们的提及）；没有可用的模型时不会叫你重抽，重抽后有几处退回未判断写在 `extract run` 的结果里。做完再运行 `finding run`，风险才跟着更新。
- 模型分析有一处没答好时，不再连累答好的（LLM-006、LLM-009）。
  - **命中判断**：一组答得不合规，判好的几组照样改分数、记缓存，任务写“部分完成”，回执写明判了几处、几处没判成；没判成的分数不动，再跑只问这几处，剩下的都试过两轮还不行时，不再劝人重跑，`extract status` 也不再叫重判，换了模型再提示。低档答不合规、换更高档答对的，以前回执写“通过”而分数不变、再跑又重问，现在和直接判的一样生效；要靠判断才发布的放宽候选，也会换更高档再问一次。换档只换本机或自托管的模型，不换在线的。
  - **重试**：超时、连不上、服务报 5xx、请求太多（408、429，照 `Retry-After` 等，至多 60 秒）都再试两次，仍不行只算这一块没答好，接着问后面的。块抽取与表头映射有没答好的块时，整份仍不发布，旧结果保留。
  - **服务用不了就停**：连着 3 块（全是超时的 2 块）用不了，或服务拒绝请求（密钥、权限、模型名、地址不对），停下整个队列，写明原因、要改什么、还有几份在排队、怎么接着跑。以前会一份一份往下失败。后台自动处理也一样：只有停在的那一份记失败，`pipeline status` 写明还有几份没做，下次推进先测一次连通，通了才接着做。已知限制：服务一直慢慢吐字、又总答不完的，停下前最久要等约 84 分钟（1 档）；连通样例能答、真资料却总是超时的，后台每次放一份、超时后记失败再歇，队列会慢慢一份份失败。
  - **含义变了**：`llm run` 回执的 `accepted`、`rejected`、`uncertain` 与 `candidates` 只算已经生效的，整份没生效时是 0 和空；以前失败的任务也照写通过几条。坏了几块、为什么，看新的 `job.gaps`；提前停下看 `stopped`。
  - **升级**：不用重跑已有结果；以前整份作废的，再跑一次命中判断就补上。旧版程序不认得“部分完成”，原样显示成 `partial`，流水线的计数不含这几份。
  - **用过模型复核、现在没有可用模型的**：升级后先运行 `extract status`。写着“先别重抽”的几份，不要跑 `extract run --all`、`extract run --stale`，重抽后靠旧判断列出的提及会没有，现在补不回来；配好本机或自托管模型并测过档位以后再重抽、重判。其余资料可以逐份重抽。
- 有旧版模型判断、现在又没法重判（例如没有可用模型）的资料要重抽时，`extract status` 与 `doctor` 写明几份先别重抽，不再同时给整批重抽的命令。
- 问答换了选中的资料后，不再把上一份资料的原文当作历史证据发给模型。选中资料或原文选区时，引用只能落在所选资料里（压缩包、带附件的邮件连同层层子件都算）：引用了别处原文的事实段整段去掉；证据不足或有段落被去掉时，提示只看了选中的资料、要查别处可去掉“关于”。对话较长、规划请求超过模型上下文时，规划先略过最早轮次的历史证据，照常查资料；作答放得下时历史带全，放不下才从最早的轮次去掉并提示几轮几条。问题长到规划仍放不下时提示这一轮没有查资料。较早的问答依赖的资料已注销时，那几轮整轮不带给模型（在不在所选范围里都一样），并写明有几轮没带上。重试某一轮时，要读的历史依赖或“关于”的资料里有已注销的，说明资料已注销、请重新问一遍。问答模板版本升为 qa-8。
- 实体拆分后，用新生成的编号查看、写入、导出发现或提问时直接执行，不再每次都报“去向无法确认”、要求加 `--current`。条件是拆分时划入的支持全部有效，并且都在编号当前指向的一方；有一条退役、对不上或落到别处时，仍要确认或改用更新的编号。拆分时涉及的任一方（包括留在原编号的那一方）有资料被注销后，新编号不能用，加 `--current` 也不行。提示写明原因、留下的支持归哪个编号；重新导入同一份资料后，新编号可能恢复，也可能另成一个编号（划入的是人员时多是这样），请到实体清单里按名称找；两方又合在一起时也可以再拆一次，之后用再拆出的编号。编号已经没有任何有效证据时，提示也改为请到实体清单里按名称找；因撤销列等退役、还能找回的，另提示用 `entity show` 看怎么找回。旧项目升级后，以前拆出的编号直接可用，不用重跑任何命令；之前加 `--current` 做过的确认、驳回、合并、别名和风险处置保持原样，图谱和风险结果不变。以前被拒绝的操作没有写入，需要的话重做一次。
- 同一张表先撤销一列再重跑表头（或反过来），已登记、已确认的人员不再全部退役：同一解析代次内，提及只改了分数、属性，或同内容退役后复活，人工登记、人工别名与拆分仍认它是原来的证据；换了内容、重新解析或已退役的提及照旧不算。拆开合并过的人以后，被拆出那一方的提及不论哪条退役、复活或改分，都不再算到合并方名下；同一位置签过的去向互相冲突时，或重新解析后签过的那条已不在时，没签过的提及不归任何一方。同一位置先后登记过两个人的，以后登记的为准，先登记的不会随重跑表头顶掉它。`entity show` 与 `entity list` 对没有有效证据的实体写明“已退役”，并给出找回的命令；因撤销列退役的，重抽找不回，要运行 `clairmap llm run --document <文档> --task header_map` 重新分析表头；图谱还没追平时只写“图谱待更新，证据待核对”。登记之后才在同一位置出现的提及目前不能随实体拆分，报错不再说完整性检查失败；拆分之后才归过来的提及要再拆一次仍会被拒绝。这两种数据都不变，报错写明先让那条提及退役再拆的办法；拆分补进见证后超过单次上限的，在签名之前报错。主机失去记录角色而退役后，它的提及可以重新登记。此前因撤销列、重跑表头退役的人员升级后不会自己回来，也不会有提示：只运行 `pipeline run`、不带参数的 `extract run` 或 `finding run` 都找不回，要对那份资料运行 `clairmap extract run --doc <文档>`，编号、确认与驳回、合并、拆分、别名、风险处置都还在；抽取被截断的，重抽可能没用。重新解析资料造成的退役，这条命令恢复不了，目前也不能重新登记。不清楚是哪份资料时先运行 `clairmap extract run --all`，再运行 `clairmap pipeline run` 直到图谱追平，资料多时很慢。升级前同一位置的账号提及已经算到留下那一方的，升级后运行 `clairmap pipeline run` 会回到被拆出的一方；原资料的关系与风险不会随之更新，要对它运行 `clairmap extract run --doc <文档>`。账号合并后又拆开，再导入写着被拆出账号的新资料，新证据仍会算到留下的那一方，这次没有改；已经算错的，升级与重抽都不会改正，要用 `entity split` 把那几条拆出来，再与正确的账号合并（ERS-005、LLM-006）。
- 修复按 INI 读的配置里有一行没有分隔符（单独的括号、一个词等），整份资料就进不了图谱、出不了风险的问题。这类行现在留成正文段落，可以搜索。以前被拦下的资料要手动重解析：用 `clairmap pipeline failures --segment graph --reason partial_parse --limit 500 --json` 列出（超过 500 份时，把返回的 `next_cursor` 传给 `--cursor` 翻页），用 `clairmap doc show <文档 ID> --json` 查看，`parse.detected` 是 `ini` 的运行一次 `clairmap doc reparse <文档 ID>`。重解析后，问答里对这份资料的旧引用显示“来源已不可用”。没被拦下的资料不要重解析：以它里面的提及为依据的人工登记实体会退役，目前可能无法重新登记；实体拆分、人工别名和人工选定也可能失效。
- 修复资料没变、重新解析后“已处置”变成“复现”，误报和接受风险多出“处置后新增证据”的问题。重新解析后同一处证据换了编号，现在按原值与位置认出来，沿用原来的首次出现时间，多出来的才算新增。分不清哪一处是新增时，详情写明这份资料新增几处，并标出同值的几处。旧版已经错成“复现”的，升级后重算风险时，处数对得上的改回“已处置”（程序提示要先重抽的，依次运行 `clairmap extract run --stale`、`clairmap pipeline run`；没提示重抽、只说结果是按旧规则算的，运行 `clairmap finding run --all`）；对不上的仍显示“复现”，需要人工再看一次。旧版关着识别重新解析、升级后补做识别的也照旧。注销资料或改掉随手记之后内容又回来的，换了编号的和两类汇总风险算“复现”，编号没变的单条风险目前仍显示“已处置”，两种还不一致。用户撤销表头列撤下的一处，不会拿来抵别处新冒出的。
- “大量个人信息暴露”和“凭据集中存放”是否复现，改按实际计入的值判断，不再看列出的 20 处样例。样例换人（例如批量确认、驳回实体之后）不再误报“复现”，排在样例之外的新增也会提示，处数按实际新增写。升级后头一次重算时，旧结果超过 20 处的凭据集中存放只能核处数，正好少一个旧的（包括刚驳回的）、多一个新的会漏提示一次，`finding run` 与流水线的回执会列出这几条，后台算完的在发现页、`finding list` 与 `finding stats` 提示，手动重算一次或重新处置后不再提；头一次重算时一份资料只读到一部分、之后又读全的，列出的 20 处之外可能多提示。这次升级会改项目库结构，升级后的项目旧版打不开。升级前自动备份在项目库同一目录的 `backups/` 里，文件名以 `.pre-migrate.bak` 结尾；要换回旧版，先退出程序，删掉同目录的 `project.db-wal`、`project.db-shm`，再用备份覆盖 `project.db`，升级后做的改动会丢。
- 修复升级后风险清单仍是旧结果却写“已追平”的问题。上一次更新让合并再拆开的账号恢复口令复用，但旧项目不知道自己的结果已经过期。**旧项目升级后依次运行 `clairmap extract run --stale`、`clairmap pipeline run`**，已消失而仍有证据的发现按原编号回来，人工处置保留。`pipeline status`、`finding list`、`finding run` 和桌面发现页都会提示，发现全已消失或一条发现都没有的项目也提示，所有能算的资料都按新规则算过才消失，经重抽算到的也算。`finding run --stale` 只重算还在的旧发现，补不全，做完后提示仍在。还在等图谱发布的和分析失败的资料不挡，另行列出，失败的用 `clairmap finding run --retry-failed` 重试。项目库为此加两列和一个索引，升级前自动备份；升级后旧版程序打不开这个项目。两条命令做完提示仍在的，是有资料的抽取规则没变、这次没有重抽，再运行一次 `clairmap finding run --all`。抽取规则也变了的旧项目不要先运行它：资料都在等重抽，一份也不会算。换新版后想先看清单，就先运行一次 `clairmap project stats` 升级项目库，不然 `finding list` 会报“项目库版本不匹配”。
- 修复升级后要点两次才算完的问题。旧版里注销过资料或删过随手记、之后没重算过风险的项目，升级后点“按新规则重抽”，或依次运行 `clairmap extract run --stale`、`clairmap pipeline run`，这些资料留下的旧发现现在也一起算完，不再要求“全部重算”或 `clairmap finding run --all`。重抽刚结束时，发现页与概览也不再闪出已经点过的那句。
- 修复升级后程序叫人先算风险、照做却一份也不算的问题。旧项目升级后，命令行依次运行 `clairmap extract run --stale`、`clairmap pipeline run`；桌面在发现页点“按新规则重抽”，后台接着整理图谱、更新风险，做完页面自己换成新结果。
  - 抽取规则变过、资料要先重抽时，`finding run`、`finding list`、`pipeline status` 和桌面的发现页、概览都只说重抽这一步，正在重抽时写还差几份，不再同时叫人算风险。后台还在抽取、整理图谱或更新风险时，桌面写还剩几份，停下来了才给“全部重算”“继续”；暂停、别的程序占着、没有进展或出错时写明原因。只剩跨资料的风险没算、索引正在重建时，后台现在也会接着做，以前会停在那里。
  - 有旧版的模型判断、现在又没有可用的模型时，先叫人配好模型：不配就重抽，靠旧判断列出的提及会没有。
  - `finding list`、`finding stats` 在图谱还没整理完时叫人先跑 `clairmap pipeline run`；算到一半停下时写还有几份、用什么命令接着做。图谱与风险的状态改用中文。
  - 旧版算过的发现不再写成“还没做过风险分析”；不再出现“还有 0 份”“还剩 0 份”。在等图谱的写明份数；抽取失败或图谱没处理成功的，写明是哪一种、去哪里看，不再一直说在等。
  - `finding list`、`finding stats` 的覆盖和 `finding run` 的结果多几个可选字段：`reextract_first`、`reextracting`、`upstream_failed`、`shared_pending`，覆盖另有 `archived`。归档项目只写风险没做完，不再给做不了的命令和按钮。
- 修复查看单份资料（`doc show`，桌面打开资料与发现页读文件名也走它）随整个项目的提及数变慢的问题：抽取一节的三条计数现在只按该资料的索引查，结果不变。
- CI：稳定版 Rust 1.101 的 clippy 新规则在 `xtask` 与核心库报错，按提示改写或调整测试模块位置，行为不变。
- 修复导入了自定义词典后流水线停在半路：风险段每一片都要重新装规则，词典很大（实测弱口令 4 万条、约 1.2 MB 起，自有域名 6 万条、约 4 MB 起）或机器很慢时，装完就过了这一片的约 1 秒，便一份也不处理，`pipeline run` 当成没有进展而结束，再跑也推不动。现在图谱与风险每一片至少做一步再看时间，装规则的时间不算在内，一次运行就能追平。弱口令、产品别名、地区、威胁对象几类词典的装配不再随条数按平方变慢。一次运行里装好的规则接着用，词典或规则一有改动就重新装。停下时还没做完的，命令行写明哪一段还有几份、再运行一次；桌面还有活排着时先每 5 秒再试。
- 修复 `pipeline run` 算风险越慢越零碎：以前按上一批的速度定下一批取几份，一批超过 1 秒就缩到 1 份，每份都重读一遍相关资料，几千份的项目要算几小时。现在前台每批 64 份；桌面后台与带 `--budget-secs` 的运行每批 8 份，大项目会慢一些，要快就不带预算。
- 大项目打开概览更快：两千份上下的项目，“抽取”那一块从约 10 秒减到约 2 秒，其余几块不用等它。概览的抽取统计合并提及计数，复用当前规则输入匹配的装配摘要。按相连关系数排序超过读取预算时提示改用其他排法。
- 实体名单先按排序键取页，再逐边核对当页的关系数和凭据关联。图谱尚未跟上，或核出的数与排序键有出入时，提示次序可能有出入。
- Markdown 和随手记里带分隔行的表按格解析，账号、口令和主机可按同一行关联并定位到原格。表里带链接、图片或依赖同行文字的密钥、摘要等资料整份照原来的办法读，资料详情会说明回退原因及格式异常的行。直接写在格里的网址和邮箱照常按格读。旧资料可逐份重新解析。
- 修复加密 PDF 的口令状态和 RDP 的加密口令说明被误抽为凭据。升级后仍看到此类误报时，只需重新解析对应资料：在桌面“资料”中选中该文档，点“重新解析”，或运行 `clairmap doc reparse <文档 ID>`。PDF 的口令若已从口令本删除，重新解析前须重新提供。如果列出受影响的人工登记，核对名单后按提示确认。
- 打开桌面窗口时，网页组件（WebView2）不再自己连微软查组件更新。
- 修好：资料里汉字紧跟半角冒号再紧跟 IP（如“管理地址:192.0.2.1”）时，导入会一直不结束，之后同一个项目再导入别的也卡住。抽取规则匹配时程序内部出错的资料，现在重试一次，还不成就只把那一份标为失败，别的照常做完。以前因此卡住的项目，用新版打开会自己接着做完。
- 发现清单、详情和导出列出同一份资料在导入时的各处位置，包含重复导入的容器和嵌套成员；标记“已从资料里删掉”时也会提醒核对其他出处。备用数据流按登记路径列出，跨批次的容器链可读全；证据或位置没有核全时仅报已核到的下界，桌面展开的位置随发现刷新，CSV 在字符或换行达到上限时提示剩余处数。
- 加密资料等口令时，重抽和图谱仍使用最后读成功的正文。旧程序误抽过半份的资料会提示重抽，补对口令后抽取新一代。
- 实体分页的随机对照按人工合并的分隔规则选择动作，记录因同侧分隔跳过的合并。快档覆盖两轮各类变动，全量检查保留 200 步。
- 概览的抽取统计改用生效提及的覆盖索引，减少大项目的数据库页面读取。旧项目首次打开时自动建索引。已升级的项目库缺少该索引时，抽取统计会提示从备份恢复或重新导入。
- 项目写入超时和随手记未保存时说明可稍后重试，隐去库路径；精简重新解析入队回执，保留实体拆分后的找回命令。
