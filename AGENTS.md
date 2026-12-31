# AGENTS.md

本地加密资料库与风险分析工具 `clairmap`。面向安全服务团队：按客户项目收集资料，在沙箱中解析，抽取实体与关系，形成风险图谱。CLI 先行（Windows / Linux，macOS 随后），之后做桌面 GUI。
需求以 `docs/requirements/01-requirements.md` 为准，当前阶段为 M1（CLI 闭环）。

## 仓库结构

```text
crates/clairmap-contracts/  对外数据契约：IR、本体、插件、规则包、审计事件、CLI 输出、配置、密钥文件
crates/clairmap-core/       核心引擎：modules/（业务模块）、infra/（加密、存储、沙箱等基础设施）
crates/clairmap-platform/   平台层（叶子 crate）：私有目录与 ACL、进程加固、密钥与数据目录的位置分析、源文件的无链接跟随访问与 Zone.Identifier、剪贴板；全部 unsafe 只在 win.rs / unix.rs（唯一例外：`clairmap-worker` 的 `kinds/container/rar/ffi.rs` 调 UnRAR 的 FFI，`cargo xtask arch` 登记）
crates/clairmap-rules/      规则引擎（加载、限额、门控、关键词 / 正则 / 键值匹配）、规范化与校验器、内置规则包（`packs/`）、词表与黄金样例；纯函数 crate：不做 I/O、不起进程、不碰数据库与密码学，只依赖契约；被核心与 xtask 依赖，不依赖核心
crates/clairmap-cli/        CLI 适配层，二进制名 clairmap
crates/clairmap-gui/        桌面界面适配层（Tauri 2，二进制名 clairmap-gui；只在 Windows 与 macOS 上有界面，Linux 上是空壳）：前端只有一个通用入口转给核心的命令注册表；前端工程在 `ui/`（Svelte + TypeScript + Vite，ADR-0040）
crates/clairmap-worker/     沙箱 worker（独立进程，二进制名 clairmap-worker；Linux 上是静态 musl 构建）：只依赖 clairmap-contracts 与 clairmap-platform，在沙箱里处理不可信文件；`kinds/text/` 是 `text` 种类（魔数、编码识别与文本类解析器，切片 4）；含打过补丁的 UnRAR（C++，`native/unrar/`）
xtask/                   开发任务：Schema 生成、本体检查、需求校验、追溯矩阵、架构检查、导入基准、抽取评测与基准
schemas/                 由契约类型生成的 JSON Schema（2020-12），禁止手改
docs/requirements/       需求解读、需求清单、决策记录
docs/adr/                架构决策记录（每个已决定的决策一篇）
docs/specs/              规范：加密、存储、导入、IR、本体、插件、规则包、日志事件、命令与 API、同步
docs/acceptance/         各阶段验收记录（〔R〕〔D〕〔I〕类验收的结果）
docs/process/            开发过程的约定：并行开发（几条开发线同时进行时怎么分工、取号、同步与合并）
testdata/                虚构的行业测试资料、格式工具包与标注，作为评测集（见 testdata/README.md）；`tools/pubeval/` 是公开语料的转换脚本（数据不入库），`eval/` 放抽取评测的基线与噪声集
```

## 常用命令

- 构建与测试：`cargo build`、`cargo test --workspace`；Windows 上只支持 MSVC 工具链（`stable-x86_64-pc-windows-msvc`，ADR-0026）
- Windows 上静态链接 C 运行库：`.cargo/config.toml` 给 MSVC 目标加了 `+crt-static`，可执行文件不依赖 VC 运行库（ADR-0026 补充）。不要设置环境变量 `RUSTFLAGS`，它会整体取代这一项；`cargo xtask crt-static` 检查导入表，新增可执行文件要在 `xtask/src/crt_static.rs` 登记
- 项目库是 SQLCipher，OpenSSL 由 openssl-src 从源码构建（ADR-0029）：Windows 需要 Strawberry Perl，并用 `OPENSSL_SRC_PERL` 指向其 `perl.exe`；首次构建约 10–20 分钟
- 提交前全量检查：`cargo xtask ci`（先 fmt 与 Schema、本体、需求、架构、追溯等秒级检查，最后才是耗时的 clippy 与 test，其后还有按特性组合的 clippy、构建带 `test-kinds` 的 worker 与生产形态的 worker、同时带 `CLAIRMAP_TEST_WORKER_EXE` 与 `CLAIRMAP_TEST_PROD_WORKER_EXE` 的工作区测试（核心里起真进程、用真解析器跑端到端的用例因此真的运行；快档跳过 `slow_ci_` 开头的慢测试）、worker 的 `test-kinds` 测试（快档每个平台只跑一遍）；Linux 上需要先 `rustup target add x86_64-unknown-linux-musl`（沙箱 worker 是静态 musl 程序）；Windows 上还有 C 运行库导入检查（ADR-0026）；GitHub 工作流直接运行它。`cargo xtask ci --test-shard 1/2` 与 `2/2` 把测试那一步分成两片，两片合起来与不分片相同，CI 的 Windows 测试分九片，PR 上的 Ubuntu 24.04 测试分三片；快档的 clippy、评测、worker 测试等共用步骤由第一片负责）
- `cargo xtask ci` 跑 PR 快档，`cargo xtask ci --full` 增跑慢测与额外构建组合（推送 main 时 CI 跑全档）。两档都跑完整抽取语料和全量基线。慢测试的函数名用 `slow_ci_` 前缀，保留需求编号，并确认对应需求仍有快档用例；快档把这些用例记为 `filtered out`，普通 `cargo test` 仍会执行它们。机器级矩阵（`sandbox-matrix`、`windows-2022-checks`）只在推送 main 时跑
- 只跑秒级检查：`cargo xtask checks`（fmt 与 Schema、本体、需求、架构、追溯，和 `cargo xtask ci` 开头的几步是同一份定义）。GitHub 工作流对只改了文档的变更（`docs/` 下的文件与根目录的 `*.md`，由 `.github/scripts/detect-docs-only.sh` 判断）只跑它，再跑测试里嵌入文档的 crate（`xtask`、`clairmap-rules`）的测试；再有 crate 在测试里嵌入或读取 `docs/` 下的文件，要加进工作流的 docs-checks 任务。同一个 PR 的新推送会取消还在跑的旧运行；ubuntu-22.04 的 test 只在推送 main 时跑。合并的门槛是工作流最后的 `gate` 任务：它核对该跑的任务都跑了并且成功（规则与自测在 `.github/scripts/ci-gate.sh`），main 的分支保护只把它设为必需检查；给工作流加任务时要同时加进 `gate` 的 `needs` 与这个脚本。构建缓存由 main 上的运行来存，PR 只取不存
- Linux 上构建 musl 的 worker 需要 Zig 0.17.1（worker 里的 UnRAR 是 C++，由 `clairmap-worker` 的 `build.rs` 用 Zig 的 clang 编成静态库）：`CLAIRMAP_ZIG` 指向 `zig`（没设时用 PATH 上的），CI 用 `.github/scripts/install-zig.sh` 安装并设置；`cargo build -p clairmap-worker --target x86_64-unknown-linux-musl`（任何 profile、带不带 `test-kinds`）、`cargo xtask ci` 与 `sandbox-matrix` 的 musl 构建都要它
- 桌面界面的前端：`cargo xtask gui-ui`（`npm ci`、类型检查、测试、构建，产物在 `crates/clairmap-gui/ui/dist`，不入库）；Windows 与 macOS 上它是 `cargo xtask ci` 的一步，需要 Node.js（`CLAIRMAP_NPM` 指向 `npm`，Windows 上是 `npm.cmd`；没设时用 PATH 上的），Linux 上不需要。前端没构建时 `cargo build` 照常通过，界面里只有一张占位页。npm 依赖的版本写死在 `package-lock.json`，许可证与来源由 `cargo xtask arch` 按锁文件检查（ADR-0040 第 4 节）
- 在开发树里运行界面：先 `cargo xtask gui-ui`，再 `cargo build -p clairmap-gui -p clairmap-cli -p clairmap-worker`；要能解析，把 `clairmap-gui`、`clairmap` 复制到 `target` 之外的一个目录，`clairmap-worker` 复制到它下面的 `runtime/`，再运行一次那里的 `clairmap init`（给 `runtime` 目录授运行时的读取权限）。不要在 `target/<profile>/` 下建 `runtime/`：那里的 `clairmap` 是 CLI 端到端测试用的，有了 worker 它导入之后就会解析、展开压缩包，`import_e2e` 的文档计数因此对不上。试用时用 `CLAIRMAP_DATA_DIR`、`CLAIRMAP_KEY_DIR` 指到临时目录，不然会初始化本机的默认位置
- 沙箱降级环境矩阵：`cargo xtask sandbox-matrix`，只在一次性运行器（CI）上跑，会改机器级设置；开发机上不要跑带 `CLAIRMAP_DISPOSABLE_RUNNER=1` 的用例。它与 GitHub 工作流的 `sandbox-matrix`、`windows-2022-checks` 两个任务是“CI 即 `cargo xtask ci`”的例外；`test` 任务在 `cargo xtask ci` 之后另跑的三步（Linux 断网冒烟与明文扫描 `tests/m1_smoke.py`、Windows 第一片的冒烟、Ubuntu 24.04 的覆盖率引导测试 `fuzz/coverage.py`）也是例外：前者要 `sudo unshare` 断网，后两者复用本片已构建的工件，本机可按 `tests/README.md`、`fuzz/README.md` 手工跑
- 核心里起真实 worker 进程的测试读 `CLAIRMAP_TEST_WORKER_EXE`（指向带 `test-kinds` 构建的 worker 的副本）；没设时打印一行并跳过，那不算跑过。单独跑这类测试的办法：先 `cargo build -p clairmap-worker --features test-kinds`，把可执行文件复制到别处，再设变量
- 改了 `clairmap-contracts` 后：`cargo xtask schema`，并提交 `schemas/` 的变化
- 改了需求文档或验收记录后：`cargo xtask reqs`（也检查 `docs/acceptance/` 里验收记录的写法：结果只能是 通过、不通过、待验收，编号要在需求清单里，否则 reqs 与 trace 都失败；还查决策编号、ADR 编号与需求清单版本号有没有重号、索引与文件对不对得上，并在结尾报出下一个可用的编号）
- 改了本体（`docs/specs/ontology.md` 或 `clairmap-contracts` 的 `ontology.rs`）后：`cargo xtask ontology`
- 追溯矩阵：`cargo xtask trace --out target/traceability.md`（阶段验收加 `--phase M1 --strict`）
- 架构与安全规则：`cargo xtask arch`（含导入与随手记不碰文件系统、不启动子进程的 R11，转码与网络类型位置的 R12，以及 `deny.toml` 的 `bans` 里四个魔数嗅探 crate 一项都不能少）
- 解析类依赖（`csv`、`quick-xml`、`saphyr-parser`、`toml_edit` 等，登记在 `xtask/src/arch.rs` 的 `WORKER_ONLY_PARSERS`；转码的 `encoding_rs` 由 R12 把关）只能进 `clairmap-worker`，不进 `clairmap-core`：核心不解析不可信内容，只按扩展名选种类；给 worker 加这类依赖时同时登记
- 导入基准：`cargo xtask bench-import --files <N> --size-mb <M>`（`--files` 上限 5,000,000，即 `import.max_files` 缺省；10 万文件的手工验收见 `docs/acceptance/M1.md`）
- 抽取评测：`cargo xtask eval-extract --worker <生产形态的 worker> [--no-ocr | --ocr-models <目录>] [--types] [--out <文件>]`，按 `manifest.json` 的标注报各类型的召回与精确率（`--ocr-models` 给了图片与扫描页才真的做 OCR，约二十分钟，只出报告、不进基线）；`--check` 与 `testdata/eval/extract-baseline.json` 比较，合计召回或精确率下降超过 1 个百分点、埋入数 ≥ 30 的类型召回下降超过 3 个百分点即失败（`cargo xtask ci` 在构建生产形态的 worker 之后跑 `--check --no-ocr`）。改了内置规则包（`crates/clairmap-rules/packs/`）、词表或引擎的匹配语义之后要重写基线：用生产形态的 worker 跑 `cargo xtask eval-extract --no-ocr --write-baseline --worker <…>`，把 `testdata/eval/extract-baseline.json` 的变化与规则改动一起提交
- 抽取吞吐：`cargo xtask bench-extract`（合成文本，不需要 worker）；它是调试构建，数字不能作吞吐结论，量的时候用 `cargo run --release -p xtask -- bench-extract`
- 依赖审计：`cargo deny check`

## 模块边界

- 适配层（cli，以后的 mcp、gui、api）只调用 `clairmap-core` 的公开接口，不直接依赖数据库、对象存储或加密库（PLT-001，`cargo xtask arch` 检查）。
- 业务模块在 `clairmap-core/src/modules/`，每个模块拥有自己的表与迁移版本。存储实现放在模块内的私有子模块 `store`，禁止写 `pub mod store`；跨模块只能调用对方的公开接口或订阅事件（ARC-005）。
- 所有对外数据结构定义在 `clairmap-contracts`，并在 `registry()` 中登记（ARC-006）。新增可选字段不升主版本，破坏性变更升主版本并保留旧 Schema。
- 命令由同一份定义驱动 CLI、MCP、GUI、本地 API（ARC-007），不要在某个适配层单独加参数。
- 界面（`clairmap-gui`）的前端只经 `run_command(规范名, 参数)` 调用核心，不为业务另登记进程内命令；确认框只在 Rust 一侧弹，前端传来的 `yes` 一律丢掉；资料里的文字只经 `SafeText` 组件按文本节点渲染，前端不用任何把字符串当 HTML 的接口；内容安全策略、导航规则与权限清单不得放宽（PRV-002、SEC-011，ADR-0040，`crates/clairmap-gui/src/security.rs` 的测试把关）。
- 沙箱 worker（`clairmap-worker`）只依赖 `clairmap-contracts` 与 `clairmap-platform`，不依赖 `clairmap-core`、数据库、加密与网络类 crate；`unsafe` 只在 `kinds/container/rar/ffi.rs`（调 UnRAR 的 FFI，`cargo xtask arch` 登记）；`clairmap-core` 不直接创建子进程，全部经 `clairmap-platform` 的启动模块与同一把进程创建锁（ADR-0034 第 7 节，`cargo xtask arch` 检查）。

## 安全红线（违反即缺陷）

1. 明文内容、凭据、密钥不得进入日志、错误信息、panic 信息或临时文件（SEC-006、LOG-004）；敏感值默认按明文显示；遮挡模式只覆盖已经做好的那几条 CLI 命令，之后新增的命令、界面与导出不再做遮挡与 `--reveal`（SEC-012、RPT-001，D156）。
2. 不可信文件只能在沙箱 worker 中识别、解析、展开；worker 与插件只能读取白名单（随包运行时目录与操作系统库），其余一律不可读；任何位置不可写；无网络、无子进程；不继承父进程的环境、句柄与工作目录；输出一律按 Schema 严格校验（SBX-001、SBX-006、ADR-0034）。Windows 上没有访问控制的卷（FAT32、exFAT）是沙箱的已知缺口：产品自己的位置在这类卷上时禁用文件解析，其余情形只提醒（D41）。唯一例外：Windows 上对已成功打开的普通文件，核心读取并解析其 `Zone.Identifier` 备用数据流（至多 4096 字节，只取 `ZoneId`、`ReferrerUrl`、`HostUrl`；解析函数在 `clairmap-platform`，只有 `ingest/file.rs` 一个调用点，R11 对 `crates/` 下全部非测试代码把关；D31、ADR-0032 第 2 条）。
3. 解析器绝不访问外部资源（远程模板、外链图片、UNC 路径、PDF 动作），只识别并报告（PRS-005）。
4. 密码学只用 `docs/specs/crypto.md` 列出的算法与成熟实现，不自造构造（SEC-004）；SQLCipher 的 `cipher_memory_security` 缺省关闭（D202，修订 D35、D178、ADR-0029）；用户在本机设置里打开数据库内存保护（`performance.database_memory_protection`），或本机配置读不出时，必须开启并读回 1，否则拒绝开库；从开改回关要经人确认，代码里不得绕过这道确认，也不得在用户打开以后另行关闭；关闭时一般缓冲里解密后的页、编译 `PRAGMA key` 留下的临时密钥副本在释放前不覆写，文档与确认文字照实写。
5. 审计日志不可关闭，不得留任何跳过审计的代码路径（LOG-003）。
6. 不用自增整数做跨表引用；记录带创建客户端与 HLC 时间戳，删除用墓碑（ARC-009）。
7. 不引入 AGPL / GPL 等强 copyleft 依赖，Rust 与 Python 依赖都一样；新依赖须通过许可证审计（ARC-010、ARC-014）。
8. 秘密值（API Key、口令）不得经命令行参数传入（LLM-001）。

沙箱与同类保护的取舍原则（用户 2026-12-02，ADR-0034）：先满足业务需求，不追求绝对安全；能提醒就不拒绝；只有保护机制本身失效时，才禁用依赖它的那个功能，而且只禁那个功能、只在失效的情形下禁。

防护的边界（用户 2026-12-02，ADR-0034“取舍原则”）：做沙箱是不希望本程序成为被攻破的突破口，做加密只是不希望数据以明文保存；机器从别处被攻破不是本程序的责任。只在“机器已被别人控制”才成立的风险（如别的本机主体能改写程序文件）不检查、不提醒。

## 测试与追溯（ARC-004）

- 测试函数名包含需求编号的小写形式，如 `fn ing_004_batch_report_counts()`；或在测试里写注释 `// REQ: <编号>`。只在测试中使用这两种标注。
- 〔R〕〔D〕〔I〕类验收的结果记在 `docs/acceptance/<阶段>.md`，结果只能写 通过、不通过、待验收，"通过"才计入追溯矩阵。
- 静态规则（xtask）的测试归 ARC-005、ARC-010 等，不要借用 SBX-001、PRS-005 这类行为需求的编号当证据。

## 并行开发

同时有几条开发线时按 `docs/process/parallel-development.md` 做，要点：

- 一条线只改自己名下的路径（任务书里写明）；别的线名下的路径与没轮到的独占项不改。
- 公共的登记表一个模块一行：核心的 `MODULES`（`commands/mod.rs`）、契约的 `registry()` 与各契约文件的 `contracts()`、CLI 的 `TABLES`（`render.rs`）。新命令的渲染函数与 CLI 测试放进按命令组分的文件（`render_<组>.rs`、`src/tests/<组>.rs`），不往 `render.rs` 的旧表与 `main.rs` 的 `mod tests` 末尾追加。
- 决策编号、ADR 编号、需求清单版本号只在只改文档的设计 PR 里取，取号前先取回最新的 main；设计稿在等决定的期间用带线前缀的临时编号。
- 已经推送的分支不变基、不强推；main 有新的代码合并后用 `git merge origin/main` 并入。合并之前分支必须已并入最新的 main，并且 `gate` 通过。
- 各线可以自行推送自己的分支、开草稿 PR；不合并、不推 main。
- 改了可中断命令、审计动作、后台任务或登记表的线，交付前把 `clairmap-core`、`clairmap-cli` 的整 crate 测试跑一遍，不只跑定向测试；拿序列化结果做摘要、ID 或逐字节比较时先排好键，不依赖 `serde_json` 的缺省键序（`preserve_order` 会随构建组合打开）。见约定第 12 节。
- 独占项同一时间只有一条线改：抽取口径（含内置规则包与评测基线）、风险口径（风险规则包、检测器、`eval-findings` 与它的基线；改抽取口径使发现指标变化时，在同一 PR 里重写发现基线，ADR-0053）、本体与规范化、迁移、CI 与全量检查的步骤、worker 协议与沙箱。
- `AGENTS.md`、`README.md`、`.github/` 只有协调方改。

## 文档维护

- 需求变更按 `01-requirements.md` 第 1 节"定稿后的变更"处理：记入附录 C，并升级版本号。
- 新的架构取舍先在 `docs/requirements/02-open-decisions.md` 立项，决定后用 `docs/adr/template.md` 写 ADR，并更新 `docs/adr/README.md`。
- 每个合并的变更都在 `CHANGELOG.md` 的 `[Unreleased]` 下记一条（ARC-002）。
- 规范（`docs/specs/`）描述概念与规则，字段级定义以 `schemas/` 为准；二者冲突时修正文档。
- 文档与代码注释用中文，代码标识符用英文。

## 产品名

产品名为 `clairmap`：crate 名、二进制名、环境变量前缀 `CLAIRMAP_`、数据目录名都由它而来。再改名时修改各 crate 名称、`crates/clairmap-core/src/product.rs` 中的常量，以及本文件和 README；`xtask` 里登记的 crate 名与路径（`arch.rs` 的 `WORKSPACE_CRATES`、`storage_rules.rs` 的 `CORE_SRC`）也要同步，`cargo xtask arch` 对不上时会报错。
