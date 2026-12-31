# 存储规范 v1（初稿）：加密库、表约定、写入口与迁移

> 对应需求：SEC-005、SEC-006、ARC-005、ARC-009、LOG-001–LOG-003、NFR-005、NFR-006。
> 决策：ADR-0027（可同步数据的存储约定）、ADR-0028（审计的唯一写入口）、ADR-0029（SQLCipher 构建）。
> 同步规则见 sync.md，审计链格式见 log-events.md，密钥层级与算法见 crypto.md。本文把 ADR-0027 的约定落成可检查的规则；M1 切片 1b 起实现在 `crates/clairmap-core/src/infra/db/` 与 `crates/clairmap-core/src/modules/audit/`。

## 1. 库文件

| 文件 | 内容 | 密钥 | 链 |
|---|---|---|---|
| `global.db` | 项目注册表、全局配置、全局审计链 | `HKDF(MK, "clairmap/v1/global-db")` | 全局链 |
| `<项目目录>/project.db` | 一个项目的全部事实、结论、任务与审计链 | `HKDF(DEK, "clairmap/v1/project-db")` | 该项目的链 |

- 全部是 SQLCipher 4 加密库，raw key（32 字节，十六进制写成 `x'…'`，不经过口令派生），WAL 模式，页大小等参数用 SQLCipher 4 的默认值（ADR-0029）。主库、`-wal` 都是密文；`-shm` 只含索引信息，不含页内容。
- 每个库文件各有一条审计链、各有一套迁移版本线；跨库不使用外键，也不 `ATTACH`。
- 库文件的类别与项目写在 `sys_meta`：打开时与调用方声明的类别、项目 ID 不符就拒绝（`WrongDatabase`），且不对它执行任何迁移，防止用错路径把另一个库“迁移”坏。
- 库文件旁的辅助文件：

| 文件 | 说明 |
|---|---|
| `<库文件>-wal`、`<库文件>-shm` | SQLite 的 WAL 与共享内存索引。**库还开着时，已提交的数据可能只在 `-wal` 里**，主库文件不完整（见下面的“复制与关闭”） |
| `<库目录>/backups/<库文件名>.<时间戳>[-序号].v<版本>[-partial].pre-migrate.bak` | 迁移备份的密文快照（第 6.4 节） |
| `<库文件>.op-<操作 ID>.lock` | 长操作持有的独占锁文件，无内容；操作收尾或崩溃恢复后删除，崩溃遗留的孤儿锁文件在下次打开时清理（第 5.4 节） |

**复制与关闭（DB-01）：**

- 库**正常关闭**时（`Db` 被丢弃）先关读连接、后关写连接，写连接是最后一个连接，关闭前做一次 `PRAGMA wal_checkpoint(TRUNCATE)`（尽力而为，失败不 panic、不报告、不含内容），所以 `-wal` 不存在或为空，**只复制主库文件也得到完整的库**。库还开着、或进程被杀死时 `-wal` 里仍有已提交的数据：复制数据库（备份工具、U 盘拷贝、换机，SEC-014）必须连同 `-wal`，或先关闭它。只复制主库文件却丢了 `-wal` 会静默丢失数据。
- 删除敏感数据（销毁项目，SEC-011）之后，旧页还留在 WAL 的旧帧里，`secure_delete` 只清零当前页、不处理 WAL 历史。调用 `Db::checkpoint_truncate()`：把 WAL 并入主库并截断 `-wal` 文件，旧帧才真正从磁盘上消失。返回 `Ok(())` 表示已截断；`DbError::Busy` 表示别的连接（另一个进程里的读事务）占着、等到 `busy_timeout` 仍没做完，旧帧可能还在，调用方提示用户稍后重试或再调用一次。global.db 持有项目名称，`modules/project` 在销毁事务提交之后调用它。
- 写连接设 `PRAGMA journal_size_limit = 64 MiB`：检查点把 WAL 清空之后文件缩回，批量导入不会让 `-wal` 一直占着磁盘。

## 2. 打开序列

`Db::open` 的固定序列（细节与理由见 ADR-0029 第 3 条与 `infra/db/open.rs` 的文档）。进程首次打开文件库之前，先用一个内存连接完成 SQLCipher 的进程级初始化；同时到达的线程等待同一结果。探针检查 `cipher_version` 非空，并确认初始化末尾注册的 SQLCipher 函数可编译，不执行该函数，不接触库文件或密钥。之后写连接与读连接各自走第 1–6 步，再分别配置：

1. 关闭 SQLCipher 自己写到 stderr 的日志。进程先按本机配置选定数据库内存保护策略（D202）。选择开启才在进程级探针里执行 `PRAGMA cipher_memory_security = ON`。每条连接设置密钥前读回此项：选择开启必须读回 1，否则报 `Integrity`。选择关闭时接受 0 或 1，报告实际读回值；
2. `PRAGMA key = "x'<64 位十六进制>'"`：十六进制文本与拼好的 SQL 放在 `Zeroizing` 里，用后清零，不进日志与错误信息，不进语句缓存。SQLite 编译该语句时可能在一般缓冲区留下临时密钥副本，关闭保护后这一类缓冲不再由该机制覆写；
3. `PRAGMA temp_store = MEMORY` 并读回为 2（临时表与排序不落盘）；
4. `PRAGMA recursive_triggers = ON` 并读回为 1：`REPLACE` 冲突解决删除旧行时也要触发 `DELETE` 触发器，审计表的“只追加”才挡得住 `INSERT OR REPLACE`（log-events.md 第 4.4 节）；
5. 读 `sqlite_master` 验证密钥；
6. 版本检查：SQLite ≥ 3.37（STRICT 表）；连接开启 `SQLITE_DBCONFIG_DEFENSIVE`（`writable_schema` 与影子表写入失效，授权回调之外的又一层）；
7. 写连接：`PRAGMA journal_mode = WAL` 并读回为 `wal`（并发首启时对“数据库忙”重试），`journal_size_limit`（见第 1 节）、`synchronous = FULL`、`foreign_keys = ON`；global.db 再开 `secure_delete`（由打开参数控制，ADR-0027 第 10 条）。读连接：以只读方式打开，确认已是 WAL，再设 `query_only = ON`；
8. 装上**授权回调**（第 5.2 节）：此后连接上的每条语句都在编译时按角色授权。打开序列自己的语句在装上之前执行，不受影响；
9. 校验库的身份（`sys_meta`），执行迁移（第 6 节），打开读连接，做长操作的启动恢复（第 5.4 节）。

### 2.1 进程怎样选定保护策略（D202）

一个进程只认一个数据目录。要使用另一目录，另起进程。首条文件连接或自检探针前，用已知的数据目录读一次 `config.toml`。确认目录项不存在，或文件有效但没设这项，才按缺省关。悬空链接、查不清是否存在、读失败或校验失败都选开启，并记下回退原因（command-api.md 第 11.3 节）。全局库入口能从路径确定数据目录。项目库先开且未定值，或探针启动时仍拿不到可靠策略，按开启兜底。已知目录的产品入口在开库和探针之前完成定值。

用同一个进程级一次初始化包住**读取和定值**，先拿到初始化资格的线程读取，其他线程等待并使用同一结果；读取失败也算已经定下开启，后来的成功读取只能用来显示当前文件设置，不能覆盖进程策略。若先完成的是有效读取，后来的读取失败同样不能改动已定策略。定值完成后才开始 SQLCipher 的一次初始化。不在等待点里打开文件库或等 WAL 锁。保存配置、重新借引擎、再开一个库和启动后台线程都不能改掉已定策略。

| 入口 | 首个文件库与定值位置 |
|---|---|
| 普通命令 | 需要状态的命令经 `Engine::runtime` 或 `init` 打开 `global.db` 的写连接，先在 `runtime::open_global_db` 定值。`version`、`key path`、`config list` 等只读信息命令本身不开库，不定值。 |
| 主密钥导入 | `runtime/key_transfer.rs` 的 `usable_global`、`recorded_on_chain` 与 `verify_against_data` 都可能直接只读开 `global.db`，三处均在开库前用已知的数据目录定值。只解 `project.key` 时不开项目库。 |
| 只读搜索注册表 | `runtime::open_search_registry` 先从 `Locations` 取数据目录定值，再用 `ReadOnlyDb` 打开 `global.db`。要查的项目库随后打开。CLI 文本的 `config get display.mask_secrets` 补查也走这条路。 |
| 自检 | `Engine::doctor` 已有数据目录，在检查数据库和迁移备份前定值。通常先只读开 `global.db`。全局库缺失而有项目迁移备份时，可能先只读开活的 `project.db` 核对备份起点。这条路径现在会落进项目先开的兜底，改为沿用自检入口已定的策略。没有可开的文件库时，用同一个 SQLCipher 内存探针读回，探针不创建库文件。 |
| 迁移 | 常规启动先开 `global.db`，现有项目打开时再迁移 `project.db`；读入口升级项目时也先查只读注册表。迁移的备份、独占重开和内存里的架构检查沿用已定策略。自检单查项目迁移备份走上面的项目先开路径。 |
| MCP | 握手、工具枚举只查授权配置，不开库。工具调用核对项目授权或写审计时先经运行时打开 `global.db`，包括失败调用写审计，沿用普通入口的定值位置。MCP 本机授权配置读不出照原样拒绝，不能用数据库的保护回退代替授权。 |
| 桌面 | 正常启动先跑 `project.list`，经运行时打开 `global.db` 的写连接。若自检或独立只读查询抢先，则走各自的入口。借出多个引擎仍共用本进程的结果。 |
| 后台 | 桌面 `pipeline.status` 先查只读注册表，`pipeline.run` 走运行时或注册表后才开项目库。抽取匹配线程在项目会话已开后另开只读连接。它们都使用所在进程的结果；独立的解析 worker 不开 SQLCipher 库。 |

同一进程可以打开多条写、读或独立只读连接。自检的内存探针与文件连接用同一个初始化结果，执行 `ON` 后先触发一次一般分配再读回。没读回有效值时，报告状态未知，不能把请求值当实际状态。

SQLCipher 4.20.0 的独立进程测试核实了两种模式。开关是进程共享的，执行 `ON` 并经过内存分配后，其他连接也读回 1，写 `OFF` 后仍读回 1。未执行 `ON` 时，加密库可以正常读写并读回 0。读回 1 表示开关已启用且经过该分配器，锁页由操作系统尽力执行。源码的通用释放路径用随机数据覆写，随后解锁。

同一版本的源码把加密密钥、HMAC 密钥、口令、盐与编解码页缓冲交给 `sqlcipher_malloc`，释放交给 `sqlcipher_free`。该私有堆尝试锁页，分配时清零，释放时覆写，独立于通用内存保护开关。Linux 子进程测试在加密读写成功且通用保护读回 0 时仍观测到锁页。这项实测核对的是进程锁页状态，密钥与缓冲的分配位置及覆写行为由钉住版本的源码核对。

### 2.2 打开失败的归类（DB-06）

打开序列中任何必需步骤失败都拒绝打开。诊断只含库文件路径、固定文字与可用的结果码，不含密钥与 SQL。

| 错误 | 原因 | 用户该做什么 |
|---|---|---|
| `Integrity` | SQLCipher 对“密钥错”与“文件坏”返回同一个结果码（`NOTADB`、`CORRUPT`，或页被截断的短读），以及安全设置读回不符；**不说明是哪一种** | 核对密钥目录；确认是文件损坏时从备份恢复。这是唯一建议“从备份恢复”的类别 |
| `Busy` | 数据库被另一个进程或连接占用，等待 `busy_timeout` 仍超时 | 稍后重试，或关闭占用它的程序（备份、杀毒软件）；不需要恢复备份 |
| `CannotOpen` | 无法打开或创建数据库文件（路径、权限） | 检查路径与权限 |
| `Storage` | 磁盘读写出错、磁盘已满、介质只读、无法启用 WAL（文件系统不支持共享内存文件） | 检查磁盘与权限；不需要恢复备份 |
| `BackupFailed` | 升级前的备份没有留成：备份目录建不出、写不进，或盘上放不下。带备份目录与大约要的字节数 | 腾出空间或改好权限再试；库没有升级也没有改动 |
| `Migration(Incomplete)` | 库里有表，却缺版本记录、缺库的身份，或缺了已应用的步骤该有的表与索引 | 库不完整，不升级也不当成新库；看 `doctor`，从备份恢复 |
| `Migration(Empty)` | 早就建好的库里什么都没有：文件没了、被清空、截短成空，或只剩没有表的空壳。登记过的项目库、已有项目的数据目录里的全局库按这一条，不当成新库从头建 | 从备份恢复；全局库空了而项目还在的，另说明是登记表丢了 |
| `CipherUnavailable`、`SqliteTooOld` | 链接的不是 SQLCipher、SQLite 版本过低 | 程序构建问题 |
| `OpenEngine` | SQLCipher 进程级初始化失败、安装密钥时返回 `SQLITE_ERROR`，或打开序列遇到 `SQLITE_AUTH` | 重新启动程序后重试；这不是文件损坏或密钥不匹配的证据 |

打开时没见过的失败保守地归为 `Integrity`；查询途中的见下面“命令怎么说”。`doctor` 区分完整性失败与无法读取全局库：`Integrity` 建议核对密钥目录与备份，`Busy` 建议稍后重试，`Storage` 与 `CannotOpen` 建议检查磁盘与权限。不启用 rusqlite 的 `trace`、`log` 特性，不注册会回调 SQL 内容的钩子（授权回调只看到动作与对象名）。

**命令怎么说：** 打开时与查询途中按同一份结果码分。没有权限、介质只读、盘满、打不开文件、磁盘读写出错、内存不足，都报 `INTERNAL`，写明是哪一种和怎么办，并写明没有判定为损坏，不出现“完整性”；文件读不了（客户端记录、对象）也一样，不换成“记录不合格式”。坏页与验密失败报 `INTEGRITY`；检索、流水线、问答、实体与图谱、风险发现与审计还把用到时才发现的算进去：该有的表、索引或那一行不在，读回的记录不合格式。查询途中认不出来的报 `INTERNAL`，不猜；打开时认不出来的照上面保守地算坏。几十次都没抢到开事务的锁（`SQLITE_PROTOCOL`）按被占用报，稍后重试。升级 SQLite 或 SQLCipher 时把结果码重看一遍：新出的损坏码没认出来，查询途中会说成内部错误。

解不开一页之后，SQLCipher 把那个连接记成出错，它从此写不了，再写报的却是“只读”（8）或“内存不足”（7）。语句报这两个码时，库层先问这个连接（`PRAGMA cipher_status`），出过错的照坏页报，不说成权限或内存的事。

## 3. 表约定

### 3.1 类别（ADR-0027 第 1 条）

| 类别 | 含义 | 同步 | 五列元数据 |
|---|---|---|---|
| S | 可同步事实（文档、出处、解析结果、块、提及、笔记、标签等） | 是 | 必须 |
| D | 派生结论（实体、关系、发现、别名、属性） | 否，各端重算 | 必须 |
| R | 本机注册（项目注册表、别名、标签、销毁记录） | 否 | 必须 |
| O | 操作日志（决定） | 是 | 自带等价字段：`id`、`client_id`、`seq`、`hlc`、签名等 |
| A | 审计链 | 否 | 自带等价字段 |
| L | 本机状态（任务队列、处理记录即 `job_attempt`、当前上下文） | 否，不随项目导出 | 不带 |
| I | 基础设施（`sys_` 表） | 否 | 不带 |
| X | 派生索引（全文索引与映射） | 否 | 不带 |

### 3.2 五列元数据

S、D、R 类表固定带下列五列，列名与含义不得变：

| 列 | 类型 | 含义 |
|---|---|---|
| `created_by` | TEXT NOT NULL | 创建该行的客户端 ID（client.json，ADR-0010） |
| `created_hlc` | INTEGER NOT NULL | 创建时的 HLC，打包值（第 3.3 节） |
| `updated_by` | TEXT | 最后修改者的客户端 ID；同一 HLC 时按它裁决 |
| `updated_hlc` | INTEGER | 最后修改时的 HLC |
| `deleted` | INTEGER NOT NULL DEFAULT 0 | 墓碑；删除只置 1，不物理删除 |

比较键是 `(HLC, 客户端 ID)`；从未更新过的行用 `COALESCE(updated_hlc, created_hlc)` 与 `COALESCE(updated_by, created_by)`。LWW 谓词用 SQLite 行值比较：`(:h, :by) > (COALESCE(updated_hlc, created_hlc), COALESCE(updated_by, created_by))`。

### 3.3 HLC 的存储（ADR-0027 第 2、3 条）

- 打包成非负 `i64`：`(wall_ms << 16) | counter`，`wall_ms ≤ 2^47−1`，`counter ≤ 65535`；计数用尽时向前借一毫秒。打包值的数值顺序与 `(wall_ms, counter)` 的顺序一致，库里直接按整数比较。契约里的 `Hlc` 结构不变，打包与解包在 `clairmap_contracts::common::Hlc`。
- **每个写事务取一个 HLC，事务内所有行共用**（`Tx::hlc_packed()`）。
- 每个库的 `sys_hlc_state` 持久化“已发出的最大值”：写事务开始时（已持有写锁）读出并入内存时钟，再 `tick`；提交前写回（只升不降）。所以系统时钟回拨、进程重启、多个进程同时写同一个库时 HLC 仍严格递增。回滚的事务不推进持久化的值。
- 收到对端时间戳时校验范围并拒收超前本机时钟 1 天以上者（M4 同步使用，`HlcClock::receive`）。

### 3.4 记录 ID（ADR-0027 第 5 条）

项目、批次、笔记、笔记版本、操作、审计事件、任务用 UUIDv7（`infra::ids`）；文档（`doc_`）与出处（`prv_`）用项目 ID 密钥的 HMAC 确定性 ID（`HmacIds`，公式见 ingest.md 第 2 节；任何一个部分含 0x00 就拒绝，不静默拼接）；块（`blk_`）、提及（`men_`）、文档标签（`dtg_`）是不带密钥的 SHA-256 确定性 ID（公式见 ir.md 第 5 节与 ontology.md 第 3 节：按内容与位置派生，共享项目的各端不必共享密钥就算得出同一个 ID；解析结果行按所属的（文档、代次）定位）；别名、属性等派生表同样确定性。**无自增整数作为任何引用**；整数主键只有两处白名单：`aud_event.seq`（链序号）与 `sch_block_map.rid`（检索模块内部映射）。

### 3.5 其他规则

- 表一律 `STRICT`；不用 `AUTOINCREMENT`。
- S/D/R/O 类表不建外键（同步到达顺序不可控）；唯一允许的外键是同一模块内的 L 类表（如 `job_attempt → job_task`）。引用完整性靠应用层与 `doctor`。
- 合并：确定性 ID 的事实行冲突时保留较小的 `(created_hlc, created_by)`，内容字段必须一致，不一致按完整性错误告警；可变行按 `(HLC, 客户端 ID)` 的 LWW，墓碑与复活是普通更新；操作日志的 `(client_id, seq)` 唯一，`seq` 在同一项目内按客户端连续编号。
- 项目属性、别名、标签、状态、默认标记以 global.db 的 `prj_` 表为准，project.db 不存项目属性（ADR-0027 第 10 条）。

### 3.6 命名与模块前缀（ADR-0027 第 8 条）

表名前缀 = 模块键：`sys_`（infra）、`job_`（infra）、`aud_`、`prj_`、`ing_`、`prs_`、`ext_`、`ers_`、`grf_`、`nte_`、`sch_`。表、索引、触发器都带所属模块的前缀；一个模块的 SQL 不引用其他模块的对象。跨模块写入 = 调用对方的公开函数并传入同一个 `&mut Tx`。

## 4. 模块的目录与登记

```text
modules/<模块>/
  mod.rs            公开接口、ModuleMigrations 静态量
  store.rs 或 store/  私有，只放 SQL（禁止 pub mod store）
  migrations/       NNNN_<名称>.sql，include_str! 嵌入
```

每个模块在每个库文件里导出一个 `ModuleMigrations`：

```rust
pub(crate) static PROJECT_MIGRATIONS: ModuleMigrations = ModuleMigrations {
    module: "aud",                         // 模块键，2–8 个小写字母
    tables: &[TableSpec::table("aud_event", TableClass::A), /* … */],
    steps: &[Migration { version: 1, name: "chain", sql: include_str!("migrations/0001_chain.sql") }],
};
```

`Db::open` 自动加入 `sys` 模块；调用方传入其余模块，**审计模块（`modules::audit::migrations(kind)`）必须在列表里**，否则迁移完成后审计链不可用，整个迁移事务回滚、拒绝打开。

结构检查 `lint_schema(view, modules)` 对照真实的库检查，每个模块的测试都应调用：表已登记且存在；表名前缀与模块键相符；普通表是 STRICT；S/D/R 类表带齐五列；索引与触发器名称带模块前缀；没有 `AUTOINCREMENT`；单列整数主键只在白名单内；只有 L 类表有外键且指向本模块。`cargo xtask arch` 负责源码层面的检查（rusqlite 只在 `infra/db`、事务控制只在 `infra/db`、`impl Auditor` 只在 `modules/audit`、DDL 前缀、跨模块 SQL 引用等，规则 R1–R8）；导入与随手记另有 R11（`modules/ingest`、`modules/note` 不得直接访问文件系统）与 R12（`encoding_rs` 与网络类型的位置），见 ingest.md 第 16 节。

## 5. 写入与读取

### 5.1 接口

```rust
Db::open(path, key: &[u8; 32], opts: OpenOptions, auditor: Arc<dyn Auditor>, migrations: &[&ModuleMigrations]) -> Result<Db, DbError>

db.write(OpSpec { action, via, target, detail }, |tx: &mut Tx| -> Result<T, E>) -> Result<T, WriteError<E>>   // E: OpError
db.begin_op(OpSpec) -> Result<OpHandle, DbError>      // handle.write(..)、handle.finish(detail)、handle.abort(error_class)
db.read(|q: &Query| -> Result<T, SqlError>) -> Result<T, DbError>
```

`OpenOptions`：`kind`（`DbKind::Global` 或 `DbKind::Project { project_id }`）、`client_id`、`via`（系统事件的入口）、`secure_delete`、`busy_timeout`、`backup_dir`；另有只在测试构建里存在的 `wall_clock`（注入物理时钟以模拟回拨，生产代码不能扭曲 HLC 的物理时间，DB-14）。

### 5.2 写事务

流程与失败语义见 log-events.md 第 6 节。要点：业务写入与审计事件同一事务；`Tx` 没有公开构造、没有提交与回滚；写事务里的 SQL 不允许事务控制（`BEGIN`、`COMMIT`、`SAVEPOINT` 等）、`ATTACH` / `DETACH`、`VACUUM`、`PRAGMA` 与 DDL——事务只能由写入口开始与结束，表结构只能经迁移改变。业务闭包的错误类型实现 `OpError`，说明自己在审计里算 `failure` 还是 `denied`，以及一个写死的 `error_class`。

**语句把关两道（DB-02）：**

1. **授权回调**（`infra/db/authorizer.rs`，真正的保证）：连接上装有 SQLite 的授权回调，SQLite 在**编译**每条语句时按解析后的动作授权，与文本怎么写无关（前导分号、注释、多语句都绕不过）；被拒绝的语句编译失败，其中的 `PRAGMA` 不会生效，错误分类为 `Misuse`。
   - 写连接（业务语句）：只放行查询与 `INSERT` / `UPDATE` / `DELETE`；事务控制、保存点、`ATTACH` / `DETACH`、`PRAGMA`、全部 DDL、虚拟表一律拒绝；`sqlite_` 开头的系统表不得写入；`load_extension`、`sqlcipher_export` 不得调用。例外只有 FTS5 内部会编译的 `PRAGMA data_version`（只读一个计数器）。`REPLACE` 与 `UPSERT` 属于 `INSERT`，放行，审计表由触发器挡住（log-events.md 第 4.4 节）。
   - 数据库层自己需要的语句在**特权范围**里编译：打开序列、检查点与事务控制放行全部（`internal`）；迁移脚本只额外放行 DDL（含 FTS5 虚拟表，不含其他虚拟表与临时对象）、建表时对 `sqlite_master` 的写入与只读的检查类 `PRAGMA`（`migration`）。范围是线程局部的，覆盖内部语句或迁移脚本的编译与执行（包括 SQLite 在 `sqlite3_step` 中的自动重编译），不包住业务闭包；构造函数只对 `infra::db` 可见，业务模块无法进入。
   - `VACUUM` 没有对应的授权动作：由文本守卫拒绝，写事务里本来也不能 `VACUUM`。
2. **文本守卫**（`sql.rs`）：在交给 SQLite 之前，跳过空白、SQL 注释与前导的 `;`（空语句），取第一个关键字，并**拒绝多于一条语句的文本**（引号、方括号与注释里的 `;` 不算），所以被拒绝的文本根本不会被编译。它提供更好懂的错误信息，也是授权回调之外的第二层。

`Db::write_recording_failure(spec, f)`：同 `write`，但业务写入照常提交、审计事件记为 `failure`。用于收拾一个失败操作留下的残局——例如启动恢复回滚中断的项目创建，删除半成品的注册表行（业务写入）并同时记一条该创建动作的 `failure` 事件，两者在同一个事务里，不会出现“行删了但没记”或“记了但行还在”。闭包自己返回错误时与 `write` 一样回滚并按错误自称的结果记账。

### 5.3 读

读连接以只读方式打开且 `query_only = ON`（双保险），整个闭包在同一个读事务里，看到同一个快照。读连接上的授权回调只放行查询与**白名单内的只读 `PRAGMA`**：检查类（`table_info`、`table_xinfo`、`table_list`、`index_list`、`index_info`、`index_xinfo`、`foreign_key_list`、`foreign_key_check`、`integrity_check`、`quick_check`、`cipher_integrity_check`，参数是表名，带不带都只是读取），以及不带值的状态读取（`journal_mode`、`query_only`、`temp_store`、`secure_delete`、`foreign_keys`、`recursive_triggers`、`cipher_version`、`cipher_memory_security`、`page_count`、`freelist_count`、`data_version`、`schema_version`、`user_version`、`application_id`）。赋值形式（`PRAGMA temp_store = FILE`、`PRAGMA query_only = OFF`、`PRAGMA cipher_memory_security = OFF`、`key`、`rekey` 等）一律拒绝，所以 `temp_store`、`query_only` 与进程级的 SQLCipher 设置只靠打开序列设定、不会被业务代码改掉（DB-05）；事务控制、`ATTACH`、`VACUUM` 同样拒绝。

**只读检查**（`ReadOnlyDb`，给 `doctor` 用，PLT-011）：以只读方式打开一个已有的库，核对它的身份（类别与项目，不符报 `WrongDatabase`），并给出迁移状况（`migration_status`：待迁移的模块、库比程序新、不认识的模块、已应用迁移的校验和被改动、有表却缺版本记录或身份）。它**不**新建库文件、不迁移、不备份、不做长操作的启动恢复、不写任何审计事件；密钥错与文件损坏同样不区分（`Integrity`）。WAL 模式的库即使只读打开，SQLite 也可能在库旁创建 `-wal`、`-shm` 辅助文件，它们不改变库的内容。

### 5.4 长操作与启动恢复

`begin_op` 在一个事务里写 `phase=begin` 事件与 `sys_open_op` 登记，并在库文件旁创建并锁住 `<库文件>.op-<操作 ID>.lock`。`finish` / `abort` 在**同一个事务里先 `DELETE` 登记行、确认恰好删到一行，才追加收尾事件**，随后删除锁文件；登记行已不在（说明本操作已被别的进程当作崩溃恢复并记了 `failure`）时不再记 `done`，返回 `DbError::OpNotOpen`。

进程崩溃时操作系统释放锁，下次打开库时启动恢复：登记仍在、且拿得到该锁的操作被判定为崩溃，补记 `failure`（`error_class = "interrupted"`）；锁仍被另一个进程持有的操作不动，所以另一个终端里仍在运行的导入不会被误判。**一个操作只记一次账（DB-04）：** 恢复先读行、再检查锁、最后开写事务，读到的行可能已被收尾或已被别的进程恢复，所以写事务里同样先删登记行并确认删到一行才记 `failure`，否则什么也不记；恢复期间持有锁文件上的独占锁。两个进程同时恢复同一个崩溃操作只会记一条，收尾与恢复交错也不会给已完成的操作补记 `interrupted`。

判为崩溃的消费运行（`parse`，切片 8 起还有 `extract`）恢复时只把 `op_id` 属于它的任务——**任何种类**——改回 `queued`（尝试次数不变），并把它的未结束尝试记为 `interrupted`，都在补记失败事件的同一写事务里（`jobs::recover_op`，sandbox.md 第 12.7 节）。消费运行收尾（done、failure、句柄被丢弃）的事务里也调用它，所以一次运行结束后不会留下它名下的 `running` 任务：抽取被中断时进行中的文档不提交，任务由这里放回队列。

**锁文件的清理与错误（DB-09）：** `begin_op` 先建锁文件后登记、`finish` 先提交后删锁，两个窗口里崩溃会留下没有登记的**孤儿锁文件**；启动恢复顺带扫描库目录里的 `<库文件名>.op-*.lock`，登记表里没有、没人持有、且已放了至少 60 秒的删除（新建的锁文件可能正处在 `begin_op` 的两步之间，不动）。锁文件读不了（权限、被占用）只说明无法判断那个操作是否还在运行：跳过它、留作下次打开再试，**不让 `Db::open` 失败**，记为 `DbWarning`（`Db::warnings()`，只含路径与类别），调用方可以向用户报告；孤儿锁删不掉同样只是警告。审计写入失败仍然是错误。

## 6. 迁移（ADR-0027 第 9 条）

### 6.1 规则

- 每个模块、每个库文件各自一条版本线，版本从 1 连续。迁移 SQL 用 `include_str!` 嵌入程序，文件名 `NNNN_<名称>.sql`。
- 已发布的迁移不得修改：`sys_migration` 记录每一步 SQL 的 SHA-256 校验和（先把 CRLF 统一为 LF 再计算），打开时发现已应用迁移的校验和变了，拒绝打开。
- 库里某模块的版本高于程序内嵌的，或库里有程序不认识的模块，拒绝打开并提示升级程序（`TooNew`、`UnknownModule`）；这不是损坏，命令报 `CONFLICT`。
- 新增表、索引、触发器用新的迁移步骤；破坏性变更（删列、改类型）按“建新表、拷贝、换名”的多步迁移写，且先评估 S 类表的同步影响。

### 6.2 执行

1. 校验迁移定义本身（模块键、版本连续、名称）；校验库的身份；读出已应用的版本并校验；
2. 计算待迁移步骤（`sys` 先、其余按调用方给的顺序，同模块按版本）；没有就结束；
3. 库里已经有表的，动文件之前依次核对，任何一项不过就停，**主库文件与 `-wal` 原样不动**，不留备份、不写迁移记录：
   1. 身份与版本记录都在（第 1 步已查）。有表却没有的是记录丢了，不是新库；
   2. 库文件写得进：只读打开的写事务照样开得成，头一条写语句才失败，所以先问一句；
   3. 备份留得成：目录建得出、写得进，剩余空间不少于主库加 `-wal` 的大小（查不出剩余空间的盘不拦，已有同样一份备份的不用再占地方）；
   4. 已应用的步骤建出来的表、索引与触发器都在，还没应用的步骤要建的都不在。该有哪些，由同样的迁移语句在内存空库上重放得出（还没做的步骤自己执行不了的，留给真正执行它的那一步去报）；
   5. `PRAGMA cipher_integrity_check` 逐页核对校验值。查出坏页再核两遍，都坏才算，因为别的进程把日志并进主库时会读到写了一半的页。

   都过了再备份（第 6.4 节）。预先看过留得下、真复制时仍写不下的（别的程序恰好占满了盘），日志这时已经并进主库文件：内容逐条不变，没有升级，半份备份删掉，旧版程序照常能打开。没有待迁移步骤的库不做这几项，每条命令都要打开库，逐页核对一遍要几秒；坏页在读到它的时候由 SQLCipher 报出来。这之前打开的连接设 `SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE`，中途停下关库时也不把日志并进主库；
4. 每一步一个写事务（`BEGIN IMMEDIATE`），事务开始后**在写锁内复查**该步是否已被另一个进程应用（校验和相同则跳过，不同则报错）——两个进程同时启动时只有一个真正执行；
5. 事务内：执行 SQL；若该步登记了表初始化，使用受限 `Tx` 执行（跨模块只经公开接口）；插入 `sys_migration`（`module`、`version`、`name`、`checksum`、`applied_hlc`、`app_version`、`applied_by`），记一条 `db_migrate` 审计事件，提交。任一失败整个事务回滚，不留半个迁移。
6. **审计表建好之前的步骤**（新库的 `sys` 第一版）与建审计表的那一步放在同一个事务里，事件在建表之后按顺序补记；迁移全部完成后审计链仍不可用则整个事务回滚。

### 6.3 `sys` 模块的表（I 类）

| 表 | 内容 |
|---|---|
| `sys_migration` | 已应用的迁移：`(module, version)` 主键、名称、校验和、`applied_hlc`、程序版本、应用者 |
| `sys_meta` | 库元信息：`storage_format`、`kind`（`global` / `project`）、`db_id`（UUIDv7）、`project_id`（仅项目库）、`created_by`、`created_at`。项目库另有业务模块登记的两个键（切片 8，ADR-0039 D94 第 6 点）：`canon_v` 与 `ontology_revision`，由抽取模块在第一次提交抽取结果的写事务里写入程序的 `CANON_VERSION` 与 `ONTOLOGY_REVISION`（幂等，已写入就不再改）；库里的值比程序的大（新版本写过的库被旧程序打开）时抽取拒绝运行、`doctor` 报 `EXTRACT_META_NEWER`，其余功能照常。业务模块只经 `infra::db` 的 `meta_get` / `meta_set` 读写自己登记的键（R1：`sys_` 表只经 infra），值只应是版本号这类短文本 |
| `sys_hlc_state` | 单行，已发出的最大 HLC（打包值） |
| `sys_open_op` | 尚未收尾的长操作的登记 |

`aud` 模块（审计链，A 类表 `aud_event`、`aud_head`）的迁移：v1 `chain`（表与触发器），v2 `chain_hardening`（`aud_event_unique_id`、`aud_head_no_insert`、更严的 `aud_head_step_only`，堵住 `REPLACE` 与 `UPSERT` 对事件与链头的改写，见 log-events.md 第 4.4 节）。v1 已发布，校验和固定，加固只能另起新的迁移步骤。

### 6.3.1 `prj` 模块的表（global.db）

| 表 | 类别 | 内容 |
|---|---|---|
| `prj_registry` | R | 项目身份、属性与状态：`state` 为 `creating`、`active`、`archived`、`deleting`；`is_default` 标记默认项目；公司全称、简称、英文名称、信用代码、项目名称、类型、起止日期、授权依据、备注（默认项目可全空）。`company_full_norm`、`project_name_norm` 存名称的比较键（算法版本在 `norm_version`，见 command-api.md 第 10.2 节），部分唯一索引保证“公司全称 + 项目名称”（比较键）唯一、至多一个未在删除的默认项目 |
| `prj_alias`、`prj_tag` | R | 别名（主键 `(project_id, alias_norm)`，`alias_norm` 是比较键）与标签（主键 `(project_id, tag)`）；删除只置墓碑（`deleted = 1`），再添加同一个值时复活，项目被销毁时才物理删除 |
| `prj_context` | L | 当前项目上下文（PRJ-004）：单行 `name = 'current'`；带指向 `prj_registry` 的外键，随项目删除级联清除 |
| `prj_destroyed` | R | 销毁记录：项目 ID、销毁时间、`object_count`（`objects/` 下的加密对象文件数）、`file_count`（项目目录内全部文件数，迁移 v2 加入）、`byte_count`、`manifest_digest`（文件清单摘要）、`name_digest`（名称摘要，默认项目为空）、`proof`（销毁证明，PRJ-009，M2）；**不含任何名称**（LOG-008，算法见 command-api.md 第 10.7 节） |
| `prj_config` | R | 项目层配置（ARC-013，迁移 v4）：主键 `(project_id, key)`，`value` 是与 `config set` 相同写法的文本（枚举写可选值本身，其余写 TOML 字面量）。允许的键由程序检查（command-api.md 第 11.8 节），表里不写死：唯一的写入口 `modules::project::set_config` 设置时自己检查键与值，删除不检查（读不回来的行只能靠删除清掉）；删除只置墓碑，再设置同一个键时复活；项目被销毁时随注册表物理删除 |

`prj` 模块的迁移：

- v1 `registry`：`prj_registry`、`prj_alias`、`prj_tag`、`prj_context`、`prj_destroyed`；
- v2 `destroyed_file_count`：`prj_destroyed` 增加 `file_count` 列；
- v3 `delete_measure`：`prj_registry` 增加 `delete_object_count`、`delete_file_count`、`delete_byte_count`、`delete_manifest_digest` 四列，删除的第一阶段把测得的规模与清单摘要存进来，只在 `deleting` 时有值（command-api.md 第 10.7 节）；
- v4 `project_config`：新表 `prj_config`（项目层配置，ADR-0033 第 6 节）。

创建与删除是两阶段（`creating → active`、`deleting → 物理删除`），启动恢复收尾；全部生命周期操作持有数据目录里的生命周期锁，见 command-api.md 第 9 节与 `modules/project/lifecycle.rs` 的文档。

### 6.3.2 `job` 模块的表（project.db，基础设施）

| 表 | 类别 | 内容 |
|---|---|---|
| `job_task` | L | 最小任务队列：`task_id`（UUIDv7 主键）、`kind`（`parse`；切片 8 起还有 `extract`——抽取一份文档的 IR，`subject_id` 是文档 ID、`generation` 是抽取代次，解析提交时在同一个写事务里排入；`classify`——YARA 分类（切片 8）。老程序只认 `parse`，不会误领别的种类的任务）、`subject_id`（文档 ID 等，文本引用）、`generation`（缺省 0）、`state`（缺省 `queued`；取值 `queued` / `running` / `done` / `failed` / `unsupported` / `blocked` / `held`，状态机与迁移见 sandbox.md 第 12 节）、`priority`、`attempts`、`error_class`、`op_id`、`root_task_id`、`depth`、`tree_children`、`tree_child_bytes`、`created_hlc`、`updated_hlc`；唯一 `(kind, subject_id, generation)`，索引 `(state, priority, created_hlc)` |
| `job_attempt` | L | 处理记录：每次尝试一行，字段与状态见 sandbox.md 第 13 节。抽取的尝试也记在这里：成功时 `parser_id` 记 `clairmap.rules`、`parser_version` 记引擎版本、`duration_ms` 记耗时，没有 worker 种类与沙箱等级；所属阶段由任务的种类给出（`doc show` 的处理链按它标阶段） |

L 类：本机状态，不带五列元数据，不同步、不随项目导出。同一对象的同一种任务只有一个，所以重复内容不会重复入队；以后重解析与重抽取用新的 `generation` 追加新任务，旧任务的结果保留。新文档入库的同一事务里入队（`jobs::enqueue_once`，ingest.md 第 8.4 节）。

切片 5 起的两个状态取值（`state` 不加 `CHECK`，所以没有新的迁移）：

- `blocked`（终态）：需要外部条件的任务——加密文件没有可用的口令（`done.status = password_required`）。`password add` 之后把本项目 `blocked` 的任务里最新一代仍是 `blocked` 的文档各以代次加一重新入队（sandbox.md 第 12.8 节）；旧代次的行保留。`blocked` 的结果照 `done` 落库（IR 与子文件发布），不取代上一代。
- `held`（非终态）：按耗时提醒暂缓的任务（ADR-0036 D62 第 3 点）。`parse.on_long_tree = hold` 时，一棵树超时后它还排着的任务从 `queued` 改成 `held`（只改 `state` 与 `updated_hlc`，`attempts` 不变），消费时跳过；`parse run --resume-held` 把它们放回 `queued`，代次与尝试次数不变。提示流程（按耗时的提醒本身）归第四轮接线，状态与两个函数（`hold_tree`、`resume_held`）已在 `infra/jobs.rs`。

`job` 迁移：v1 `task`，第 2 步 `attempt`。

### 6.3.3 `ing` 模块的表（project.db）

| 表 | 类别 | 同步 | 内容 |
|---|---|---|---|
| `ing_document` | S | 是 | 内容事实：`document_id`（`doc_` + `object_id` 前 32 位十六进制）、`object_id`（唯一）、`sha256`、`size`；合并时这四项必须一致，不一致按完整性错误告警 |
| `ing_object` | L | 否 | 本机对象文件事实：`object_id`（主键）、`document_id`、`key_id`（取自对象头部，DEK 轮换据此找对象）、`stored_size` |
| `ing_batch` | S | 是 | 批次身份：`batch_id`（UUIDv7）、`kind`（`import` / `note` / `expand`：解析时展开容器懒建的批次，切片 5 起，一次消费运行里第一次发布子文件时建、运行结束时记 `done`，ADR-0036 D61 第 4 点）、`source`（`NULL` = 没填）、`on_duplicate`；导入时间由 `created_hlc` 的墙钟毫秒显示 |
| `ing_batch_run` | L | 否 | 本机运行结果：`batch_id`（主键）、`state`（**只存** `running` / `done`，“中断”是派生状态）、`request`（规范化请求 JSON，含绝对路径）、`request_key`、`runs`、`started_ms`、`finished_ms`、计数（`files_seen`、`imported`、`duplicate`、`skipped`、`failed`、`dirs_skipped`、`dirs_not_recursive`、`bytes_new`、`bytes_dup`、`repaired`、`omitted_skipped`、`streams`、`restored`）；索引 `(request_key, state)`；`dirs_not_recursive` 是切片 2 发布前直接加进迁移 `ing` v1 的列，没有另起版本；`streams`（切片 5 收口，`ing` 第 3 步）是本批次读到内容并登记的 NTFS 备用数据流个数（新增与重复都算；ADR-0036 D67），条目表不区分文件与流，所以由导入过程累计、收尾时不从条目重算（与 `repaired` 同），升级前的批次为 0 |
| `ing_provenance` | S | 是 | 出处：`provenance_id`（`prv_` + 32 位十六进制）、`batch_id`、`document_id`、`method`（`file` / `folder` / `note` / `member` / `stream`）、`ordinal`（批内遍历序号，决定同一组事务内的“首次出现”）、`rel_path`、`abs_path`（展示形式）、`path_raw`（有损时的无损字节）、`file_name`、`size`、`file_modified_ms`、`file_created_ms`、`source`、`origin_url`、`referrer_url`、`zone_id`、`zone_raw`（Zone.Identifier 原始字节，至多 4096 字节，原样保存作为证据；导入时填写）、`parent_document_id`、`relation`（后两列是切片 5 `ing` 第 2 步加的可空列：成员出处 `method = member` 的 `parent_document_id` 是所在容器的文档、`relation` 是 `archive_member` / `attachment` / `embedded_object` / `embedded_image`；备用数据流出处 `method = stream` 的 `parent_document_id` 是宿主文件的文档、`relation` 恒为 `stream`；其余出处两列都为空。文本引用 `ing_document.document_id`，不建外键，引用是否存在由应用层与 `check` 保证，同步时按文档 ID 合并）；`origin_url`（`HostUrl`）、`referrer_url`（`ReferrerUrl`）、`zone_id`（`ZoneId`）也在导入时由核心按 ingest.md 第 9 节的边界解析填写（D31），没有该数据流（含非 Windows 平台）或格式异常时为空；`source` 不存自动取得的下载地址，保持 `NULL` |
| `ing_item` | L | 否 | 批内条目结果：`(batch_id, item_key)` 主键、`seq`、`entry`（`file` / `dir` / `link`）、`status`、`reason`、`provenance_id`、`document_id`、`path`、`path_raw`、`size`、`finished_ms`、`restored`；索引 `(batch_id, status, seq)` 与 `(batch_id, finished_ms)`；续导据此跳过已完成的条目 |

要点：

- 索引：`ing_document(created_hlc, document_id)`、`ing_provenance(document_id, created_hlc, ordinal)`、`ing_provenance(batch_id, ordinal)`、`ing_provenance_parent(parent_document_id, document_id)`（按容器找子文档、按文档找最早一条成员出处，“所在位置”与 `doc list --parent` 用）、`ing_batch(kind, created_hlc, batch_id)`、`ing_object(document_id)`。
- 没有单列整数主键与 `AUTOINCREMENT`，`seq`、`ordinal` 只是普通列；跨表引用全是文本 ID，一致性靠应用层与 `check`（ingest.md 第 3.6 节）。
- 枚举型文本列（`kind`、`state`、`method`、`entry`、`status`、`reason`）**不加 `CHECK`**：新增取值（原因码只追加）不需要改表。
- S 类的同步：按各自 ID 取并集；`ing_item`、`ing_batch_run`、`ing_object`、`job_task` 不同步、不随项目导出（sync.md 第 5 节）。批次对同步只带身份与来源，运行结果是本机的。
- 估算：每个文件约 1 KB（10 万文件约 100 MB，百万文件约 1 GB）；路径列受 `MAX_PATH_STORED` 限制。
- 路径、文件名、来源、URL 是资料里的文本（不可信），只存在这个加密库里，不进审计、日志与错误信息。

`ing` 迁移：v1 `ingest`，第 2 步 `children`（切片 5：出处的 `parent_document_id`、`relation` 与索引 `ing_provenance_parent`，ADR-0036 D61 第 2 点、D67），第 3 步 `streams`（切片 5 收口：`ing_batch_run.streams`），第 4 步 `lifecycle`，第 5 步 `read_as`（D201），第 6 步 `restored`。

**第 6 步 `restored`**：`ing_item.restored`（重复项是不是重新登记了资料：1 / 0；不是重复项、或旧版记下分不出来的为 `NULL`）与 `ing_batch_run.restored`（份数，`duplicate` 的一部分；`NULL` = 分不出来）。升级时补上旧批次能判断的：没有重复项的为 0；`remind` 的按重复项有没有出处；`append` 有重复项的留 `NULL`；没有收尾的批次一律留 `NULL`（旧版程序可能还在写它），续导收尾时按条目重算。续完旧版留下的批次时，只要有一条重复项没有标记，整批仍是 `NULL`。

**D201 的升级步骤**（`ing` 第 5 步 `read_as`）：

- `ing_document.read_as` 为可空文本，只存 `table` 或 `NULL`。省略参数跳过修改，显式 `auto` 写回 `NULL`。用文档现有的更新客户端与 HLC 元数据记录变更，文档的内容身份无变化。注销时与墓碑在同一事务清空。旧行直接读作 `NULL`，不从名字、历史解析或条目回填。
- `ing_item.read_as_outcome` 与 `ing_item.read_as_task_id` 为可空文本，分别记本批条目对读法的处置和关联解析任务的 ID。读法没有变化时记 `unchanged`。复用已排队或暂缓的任务时引用原任务。任务 ID 是文本引用，无跨模块外键。每批同一文档的适用请求以首个适用条目的处置为准，按批次和文档 ID 查找。处置、选择、任务、条目状态同事务提交。既有批次的两列为空，恢复仍用原条目状态与请求键。报表通过解析模块接口核对指定任务的状态与摘要，不使用项目当前代次替代该任务。
- 与第 6.3.5 节的解析摘要改动一同交付，走同一次项目库升级。两个模块各自追加迁移，不改已发布 SQL。沿用升级起点备份及每步事务；任一步失败后可从这次升级的起点备份恢复。按升级前的项目库状态加冻结点，覆盖旧资料、旧中断批次、途中失败与再次打开。

### 6.3.4 `nte` 模块的表（project.db）

| 表 | 类别 | 同步 | 内容 |
|---|---|---|---|
| `nte_note` | S | 是 | 稳定的笔记 ID（UUIDv7，主键）；**不存**可变的“当前版本号” |
| `nte_note_version` | S | 是 | `(note_id, version_id)` 主键（`version_id` 是 UUIDv7）、`document_id`、`provenance_id`；索引 `(document_id)`；当前版本是 `(created_hlc, created_by, version_id)` 最大的一行，编辑（切片 10）只追加新行 |

笔记的内容是一个文档（`ing_document`，UTF-8 文本，出处 `method = note`）；`nte_` 的 SQL 不引用 `ing_` 的表（ARC-005），`document_id`、`provenance_id` 是文本 ID，经 `modules::ingest` 的公开函数对接（ingest.md 第 12 节）。`nte` 迁移 v1 `notes`。

### 6.3.5 `prs` 模块的表（project.db，切片 4）

解析结果（ADR-0035 D54；sandbox.md 第 12.3、13 节）。字段级定义以 `modules/parse/migrations/0001_prs.sql` 的注释为准。

| 表 | 类别 | 同步 | 内容 |
|---|---|---|---|
| `prs_result` | L | 本切片否（见下） | 每个（文档、代次）一行摘要：状态（`current` / `superseded` / `unsupported`）、解析器 ID 与版本、识别出的格式与编码、声明扩展名与是否不符（PRS-002）、质量标记、块数与略去量、对应的任务。失败的尝试不写这里（原因在 `job_attempt`） |
| `prs_block` | L | 本切片否（见下） | 落库的 IR 块：主键（文档、代次、到达序号），（文档、代次、块 ID）唯一；类型与属性（JSON）、文本、定位（行、页、工作表、幻灯片等为列，`bbox` 与 `source_span` 为 JSON 文本）、隐藏原因、来源、置信度；父块以到达序号引用（`parent_seq`，一定小于自己的序号，不是自增整数，ARC-009）。外键到 `prs_result`，级联删除 |
| `prs_external_ref` | L | 本切片否（见下） | 外部引用（PRS-005）：类型、目标（原样记录，绝不访问）、出现它的块的到达序号。外键到 `prs_result`，级联删除 |
| `prs_password` | L | 否 | 口令本（切片 5，ADR-0036 D63 第 4 点、D66 第 7 点）：`password_id`（UUIDv7，主键；`password remove` 可按它删）、`secret`（口令的 UTF-8 字节，1–256 字节）、`created_hlc`、`last_success_hlc`（最近一次解开文件的时间，没用过为空）、`success_count`（累计成功的尝试数）；索引 `prs_password_order(last_success_hlc DESC, created_hlc DESC, password_id)`（列表顺序：最近成功的在前，没用过的按加入时间在后）；至多 32 条，由应用层限制。本机状态，不同步、不随项目导出；没有、也不得有指向任务或文档的引用（不用它记录哪个文件用了哪个口令）；口令只存在这个加密库里，只经 `task` 控制帧在内存里交给 worker，不进审计、日志、错误信息、尝试记录与临时文件（红线 1、LOG-004） |

- **类别**：四张都是 L 类（本机状态，不带五列元数据，不用墓碑；`prs_password` 另见下）。解析结果是本机 worker 的运行产物，与同为本机状态的任务表一一对应，由本机的解析器登记与沙箱等级决定，换代时整代删除（新一代成功后上一代的块与外部引用随即删掉，只留摘要行，D54 第 5 点）——按 (HLC, 客户端 ID) 合并与墓碑对它没有意义。`prs_result` 仍记 `created_hlc` / `created_by`，只为排查。同模块内到 `prs_result` 的外键是 L 类表唯一允许的外键。
- **同步**：本切片里 `prs_` 不随同步走、不随项目导出；另一台设备拿到对象后按自己的解析器登记重新解析。**IR 是否跨设备同步待用户决定（ADR-0035 D54 第 8 点）**，这不是已定的长期结论。决定要同步时另起迁移，按“建新表、拷贝、换名”改成同步表（sync.md 第 5 节）。
- `prs` 的 SQL 不引用 `ing_` / `job_` 的表（ARC-005）：`document_id`、`task_id` 是文本 ID，经 `modules::ingest` 的 `parse_input` / `document_origin` 与 `infra::jobs` 的公开函数取数。第 2 步（切片 5）另给 `prs_block` 加了可空列 `record`：定位的记录号（Windows 事件日志的事件记录号，从 1 起；其余块为空）。第 3 步（切片 7，ADR-0038 D86）加 `prs_ocr_cache`（L 类：OCR 缓存，键是文档、图片像素的哈希与 OCR 配置标识，只在同一份文档内复用，`parse clear-cache` 清空；规则见 sandbox.md）。`prs` 迁移：v1 `results`，第 2 步 `password`，第 3 步 `ocr_cache`。

**D201 的代次摘要**：`prs` 第 4 步 `read_as` 在同一次升级里给 `prs_result` 加 `read_as`、`read_as_from_generation` 和 `read_as_table_content`。升级时这三列为空，无需扫描旧块或触发重解析。

- `read_as` 记成功代次从认领后的派发快照取得的用户选项，`table` 为显式 TSV 提示，空值为按默认规则派发。实际格式仍由 `detected` 表示。`read_as_from_generation` 是这轮相同读法首次生效的代次。提交成功结果时与被取代的生效结果比较，注销过而没有生效结果的与注销前最后一个成功代次比较，切换读法时写本代代次，同读法时沿用该值。失败和等口令的尝试不推进这个边界。旧结果的空值允许原有位置选择按原规则复验。位置选择只接受签名证据代次不早于该边界的操作（command-api.md 第 15 节）。该代次在文档内判断，不是跨表引用。
- `read_as_table_content` 只在用户指定且本代实际按 TSV 成功解析时有值。默认读法、旧代次和未能按 TSV 解析的代次为空。

- 提交解析结果时，在现有的逐块写入过程中累积两个标志：是否见到文本非空的 `TableCell`，以及其中是否有 `column > 0`。列号从 0 起，缓冲和流式发块用同一规则。保留 worker 已产出的块，空字符串不计，不读 `attrs.columns`，不重读原件。
- `first_column_only` 表示至少有一个非空单元格且全在第一列，`other_columns` 表示之后的列也有内容，`empty` 仅供内部标记已完成的空结果，含零字节文件与全空表。回执、资料详情和桌面都跳过这类结果的内容提示。摘要在本代 IR 的同一事务写下。每块只多一次常量工作，整代额外内存固定，无额外的按块查询或大文件二次扫描。截断或部分失败时按已发布的范围解释摘要。
- 详情读生效代次的摘要，批次回执读其任务对应的摘要。旧代次的空值表示没有记录，不据此发单列或空表提示。上一代换下块后仍保留摘要，已登记批次仍可核对该代实际读法与任务结果。

### 6.3.6 `ext` 模块的表（切片 8，ADR-0039 D93–D97）

提及、文档标签、抽取状态与规则集在项目库里；导入的规则包、启停覆盖与全局词典在全局库里。项目库 `ext` v1 `mentions` 后追加 v2 `relaxed`（ADR-0042 D122）与 v3 `model_dictionary_sources`（D200）；全局库仍为 `ext` v1 `rules`。字段以 `modules/extract/migrations/` 为准。约定同 `prs` 模块：主键与跨表引用用文本 ID，没有自增整数；提及的原文、规范值、规则包与词典的原文都是不可信的资料内容，只存在加密库里，不进审计、日志与错误信息（LOG-004）。

项目库：

| 表 | 类别 | 同步 | 内容 |
|---|---|---|---|
| `ext_mention` | S | 是 | 提及：`mention_id`（`men_` 加 32 位十六进制，主键）、文档 ID 与块 ID（文本引用）、主区间 `span_start` / `span_end`、附加区间 `parts`（JSON）、`entity_type`、原文 `raw`（至多 16 KiB）、规范值 `normalized` 与它所用的 `canon_v`（可空）、抽取器 ID 与版本、规则（`<包 ID>/<规则 ID>`）与包版本、置信度、属性 `attributes`（JSON 数组）、保留标记列 `example` / `partial` / `unbound`、父提及 `parent_id`，加五列元数据。索引：按文档、按块、按 `(entity_type, normalized)`（只索引未退役的行）、按父提及 |
| `ext_doc_tag` | S | 是 | 文档级分类标签：`tag_id`（`dtg_` 加 32 位十六进制，主键）、文档 ID、标签、来源 `source`、规则、包版本，加五列元数据。同一标签的不同来源各自更新。切片 8a 写入的来源都是 `rule`：只打标签的规则，以及解析器记录的外部引用没在正文里找到目标时的 `external_ref:<种类>`（这时规则列是空串；标签 ID 按来源 `external_ref` 算）。YARA 的标签来源是 `yara`（切片 8b）：命中的规则在规则包里声明的每个标签各一行，规则列是 `<包 ID>/<规则 ID>`，标签 ID 按（文档、`yara`、规则、标签）算。每次分类提交时只动 `source = 'yara'` 的行：本次命中的插入、更新或复活，本次没命中的旧 `yara` 标签打墓碑；`source = 'rule'` 的行不动。规则停用后不再有分类任务，已有的 `yara` 标签保留（墓碑的也留着，之后再命中则复活）；要让它们消失只能等规则重新启用后的下一次分类 |
| `ext_doc_state` | L | 否 | 每份文档最近一次抽取与分类的状态：所读的解析代次、抽取代次、规则集指纹、`canon_v`、引擎版本、落库的提及数、被降噪压掉的数 `suppressed`、丢弃的数 `dropped`（超长、校验或规范化不过、写库时超长）、是否截断、对应的任务 ID、提交时的 HLC；分类用的 YARA 规则集摘要 `yara_digest`、分类所读的解析代次 `classify_generation`、分类提交时的 HLC `classified_hlc`、跳过原因 `classify_skipped`（目前只有 `size`：输入超过 `extract.yara_max_mb`）。每次分类提交时更新这一行（L 类，覆盖）；规则停用后这一行留着，下次启用时摘要不同就重排 |
| `ext_ruleset` | L | 否 | 用过的规则集：指纹（主键）、引擎版本、`canon_v`、本体修订号、启用的规则包清单与词典 / 注册表 / 词表清单（JSON：ID、版本、摘要、是否签名）、第一次用到的 HLC。每次抽取运行登记一次，已有则不重复写 |
| `ext_project_dict` | S | 是 | 项目级词典：词典 ID（主键）、版本、用途、文本摘要、TOML 原文、是否带有效签名、是否启用，加五列元数据；`dict import --to-project` 写入（同 ID 覆盖，墓碑行复活），`dict remove --from-project` 打墓碑 |
| `ext_relaxed_candidate` | D | 否 | 放宽层的候选，主键为（文档、抽取任务 ID、提及 ID）。记录解析代次、规则集指纹、最低级别、块、UTF-8 字节区间、类型、规则载荷、判断状态、判断任务 ID 与五列元数据。重抽取打墓碑，判假历史保留；候选不同步，不进入提及计数、仲裁或图谱。判真才按独立规则来源发布正式提及。 |
| `ext_model_dict_source` | S | 是 | 模型词条来源，主键为（词典 ID、词条匹配键、资料 ID）。记录词条原文、`source_deleted` 与五列元数据。资料 ID 为空字符串时表示旧词条的来源未知，该关联保持有效。项目证据不全时，所有旧词条都写此登记。迁移在 `sys_meta` 的 `ext.model_dictionary_missing_evidence` 键中按正文、表头和未走模型分析三条路径保存缺少各类证据的资料数，并在该步迁移的审计明细中记录同一组计数。资料退出当前状态或切换文件与笔记来源时，相关关联打墓碑并标记 `source_deleted = 1`。另有按资料 ID 查询活关联的索引。 |

`ext@3` 自动停用旧词时，在同一事务把原始停用数、迁移客户端和迁移 HLC 写进 `sys_meta` 的 `ext.model_dictionary_upgrade_stop`，并在迁移审计里记录条数。撤回只检查该事务写下且之后未改动的来源墓碑，恢复为来源未知。恢复数量受现有词表空位限制。

全局库（三张都是 R 类，本机注册，带五列元数据）：

| 表 | 内容 |
|---|---|
| `ext_rule_pack` | 导入的规则包：包 ID（主键）、版本、文本摘要、TOML 原文、是否带有效签名、签名密钥的标识、是否启用（样例失败或编译失败的包可以导入、不能启用）、规则数。内置包不在这里（随程序内嵌）。同 ID 的包再次导入即覆盖 |
| `ext_rule_override` | 内置或导入的整包 / 单条规则的启停：`rule_ref`（`<包 ID>` 或 `<包 ID>/<规则 ID>`，主键）、是否启用。`rule enable` / `rule disable` 写这里；导入的整包改的是 `ext_rule_pack.enabled`。装配规则集时 `enabled = 0` 的整包不进规则集，停用的规则不参与抽取 |
| `ext_dictionary` | 全局词典：列同 `ext_project_dict`；`dict import`（不带 `--to-project`）写入，`dict remove` 打墓碑。装配规则集时与内置词典、当前项目的 `ext_project_dict` 合并：同一 ID 版本高者生效，版本相同时项目层生效（rule-pack.md 第 11 节） |

要点：

- **提及的不可变与更新**（D94 第 3 点）：提及 ID 所含的字段（块 ID、区间、附加区间、抽取器与版本、类型）与 `raw` 写入后永不改，`UPDATE` 语句的列清单里没有它们；规则、包版本、置信度、属性、保留标记、`normalized`（及 `canon_v`）、父提及随重抽取更新（`updated_by` / `updated_hlc`，LWW 同步）。同一文档重抽取后不再出现的提及打墓碑（`deleted = 1`），不物理删除，之后又出现则复活。
- **写入路径**：只经抽取长操作的写事务按文档批量写（一个事务至多 64 份文档或 5 万行），每份文档提交前核对它读到的解析代次仍是当前代次、任务仍归本次运行；代次已变或任务已不归本次运行时什么也不写。
- **值在库里是明文**（SQLCipher 加密的库内）：`raw` 与 `normalized` 以明文存列，秘密类型也一样——提及要能显示与导出（默认不遮挡，D17）。值只进库，不进日志、审计、错误信息与临时文件；写库边界上再拦一次超过 16 KiB 的 `raw`（引擎已按 `max_len` 丢弃并计数，这里只防一条坏值让整个事务回滚）。
- **资料退役（D162、D163）**：编排层先在同一审计事务撤销权威可见性或旧解析代，再调用 `extract::retire_document`。删除和仅留历史均按文档 ID 退役全部规则、D116 模型分区、放宽记录及标签；若相同内容仍有活来源，不调用整份退役。只退役旧解析代时按生产者自己的发布代及候选代次筛选，不用可能跨代重用的块 ID；没有可验证分区版本的旧模型行不猜测归属。墓碑不物理回收原文，不修改人工决定。`FactChange::Published` 封装既有 `FactCommit`，`FactChange::Retired` 携带退役范围；注入的同事务回调出错即回滚，不伪造空发布。
- **退役后的读取边界**：墓碑只撤销派生事实，不等于授权读历史。接入删除和编辑命令时，提及详情、含退役的提及列表及放宽判假历史须在同一读快照复核资料的权威可见性，不能按旧 ID 交付已退出资料的原值。活资料因普通重抽而打的墓碑仍按原历史入口处理；仅留历史的原文经显式笔记版本入口读。
- `ext_` 的 SQL 不引用 `ing_`、`prs_`、`job_` 的表（ARC-005）：`document_id`、`block_id`、`task_id` 都是文本 ID，读 IR 与任务经 `modules::parse` 与 `infra::jobs` 的公开函数。

### 6.3.7 `sch` 模块的表（project.db，切片 10a，ADR-0044 D140–D143）

| 表 | 类别 | 同步 | 内容 |
|---|---|---|---|
| `sch_fts` | X | 否 | 内建 FTS5，单字符位置列 `literal`，`unicode61`、`detail=full`、`content=''`、`contentless_delete=1`。行键只供本模块映射；影子表由 SQLite 创建和维护，不直接写。 |
| `sch_block_map` | X | 否 | `rid INTEGER PRIMARY KEY`（现有白名单，不用 `AUTOINCREMENT`）；文档 ID、通道、epoch、build_id、命中类别、源身份和版本、字段、窗起止。源身份是文本 ID／有类型的本地代次与块序，不引用其它模块整数行键。必要时保存对应的有界笔记原文窗口（不保存全局正文副本）；按构建内身份和窗口唯一，按目标或构建索引供对账、清扫与查询。 |
| `sch_doc_state` | X | 否 | 按 `(epoch, document_id, channel)` 记录当前目标 revision、待办/发布/失败、构建进度与可见 build_id；按当前状态提供有界汇总所需索引或随事务维护计数。历史尝试不是当前覆盖。 |
| `sch_state` | X | 否 | 文本单键；格式/编码版本、当前 epoch、初扫阶段、扫描键、覆盖统计所需状态。新项目创建初始化空 `ready`，迁移旧库标 `unbuilt`；版本不兼容不查旧编码。 |
| `sch_retired` | X | 否 | 待清扫的构建 ID，按批移除对应的 FTS 行与映射。 |

- 普通表 `STRICT`，不带 S/D/R 的五列元数据、不建跨模块外键。`sch` 只经资料拥有者的公开接口在同一个 `Query` 复核活文档、出处、笔记版本与解析代；不对 `ing_`、`nte_`、`prs_` 或 `job_` 表做跨模块 SQL。加密库内的词元可反推出原文，按明文同等保护；本机内存临时数据、安全 PRAGMA 与现有 SQLCipher 打开规则不变。
- 权威资料写入同事务标相应通道脏并排 `Index` 唤醒（任务种类 `index`，`subject_id` 为文档 ID，运行时按目标通道核验）；写索引经 `search_index` 长操作。队列代次、解析代次、目标 revision、索引 epoch/格式版本、尝试身份和 build_id 不互用。源变化尽早失效旧构建，只在同事务条件结清作业并切目标的发布标记后可见。分批写 FTS/映射（和笔记缓存）；清扫只删失效或已失主构建，不能删后来发布的构建。普通查询经发布标记和权威复核，不能把缺失关系误报成零命中。
- `sch` 迁移仅追加在项目库 `project_db_modules`；不改已发布迁移或全局库模块集合。带迁移的实现 PR 加冻结点（NFR-006），保留密文备份/逐步 `db_migrate` 审计；首次向已有项目库安装 `sch` 前，单独打开 SQLCipher 独占连接，实际取得主文件锁后再备份及迁移；已有旧连接未退出时返回忙，迁移提交后旧程序重新打开会拒绝未知模块。显式补建按活文档分页，游标和当前批登记同事务。归档允许派生索引写入但不改资料，受第 16 章生命周期互斥与预算约束。
- X 项不进逻辑导出或同步；文件级迁移备份可能含派生页，仍是密文。跨项目只逐库读取，不增加全局索引、词典、密钥或共享临时库。

### 6.3.8 `ers`、`grf` 模块的表（project.db，切片 9，ADR-0045 D151/D154/D155）

| 所属 | 表（项目库） | 主键及核心内容 |
|---|---|---|
| resolve | `ers_decision`（O） | 操作 ID；客户端序号唯一、HLC、类型/版本、原始签名信封；必要的目标引用索引（多目标索引可重建） |
| resolve | `ers_entity`（D） | 基础实体 ID，类型、ID 种类、`canon_v`/规范值或锚点、规范实体 ID（无有效归属仍保留身份）、状态、分数、来源集合 |
| resolve | `ers_entity_mention`（D） | `(basis_entity_id, mention_id, support_role)`；文档 ID、证据代次与载荷修订、当前分区基础 ID/有效归属（可空）；按提及、文档、身份双向索引；各 span 从提及接口读 |
| resolve | `ers_alias`（D） | 确定性别名 ID（实体基础 ID＋别名种类＋来源提及 ID，或实体基础 ID＋legacy_id；不把低熵值做无密钥散列）；名称/legacy_id、出处、来源及有效态 |
| resolve | `ers_arbitration`（D） | 竞争键＋解释槽＋提及 ID；是否胜出、原因、规则集/策略版本、人工决定引用；无事实的 pending 决定仍从 O 查 |
| graph | `grf_relation`（D） | 关系 ID、端点基础/规范 ID、关系类型、身份/普通属性、状态、置信度、来源；类型/两端点索引 |
| graph | `grf_relation_evidence`（D） | `(relation_id, mention_id, role)`；文档 ID、证据用途/代次与载荷修订；各 span 取自提及事实 |
| graph | `grf_doc_projection`（L） | 文档 ID、已发布与待处理的输入版本、状态/原因；按待办状态与文档键索引，不能让重试晚到的版本盖过新输入 |
| graph | `grf_projection_state`（L） | 固定文本键；回填目标/水位、策略版本、图代次与计数；可由当前文档/输入状态重新核对 |

- D 行带五列元数据及墓碑；O 原始操作只追加，主键 UUIDv7，`(client_id, seq)` 唯一，HLC 用库内打包整数比较，签名信封按契约用安全数字表示。O 保存可独立读取的头和原始签名的 JCS 字节，未知修订保留且不解/不进投影。L 表是本机状态；D、L 不进同步，O 由后续同步实现传输。证据的解析代次从 0 起，首代与后续代次均须核验权威定位与载荷修订。日志、错误及临时文件不存资料明文。
- 全表 `STRICT`；不使用跨表自增键、跨模块 SQL / 外键。实体和关系的证据用稳定文本引用与角色、载荷修订；跨模块经同一 `Query` / `Tx` 的公开接口访问。显式删资料时由拥有者的事务调用失效接点，不得从派生表绕过原文可见性。
- 规则、D116 的笔记／文本模型分区、整列表头（包括只改规则置信度与撤销）、D122 的放宽判真统一发事实提交回调。回调带文档、解析代、生产者、HLC 修订、可选规则任务、完整性枚举与独立计数；即使截断、写库丢弃或缺完整规则输入也登记。每文档的各分区证明只存短元数据（不存正文或载荷），同事实、待办原子提交；回调不能对外通知。正常校验、长度或规范化拒绝不等于已接受提及写库丢弃，旧 `ext_doc_state.dropped` 仍为两者合计。
- 图谱凭当前 IR、各生产分区、规则装配与仲裁版本及两层截断判断是否能发布。存储丢弃与截断保留待更新，旧证据只能作历史；回调成功不是图谱发布成功。模型每块候选写回只推进任务，不发布事实；终态完整替换才登记。块 ID 可在同内容重新解析时重用，复活必须由资料生命周期事务推进发布代；旧分区不能仅凭块 ID 重新获得当前证明。旧库不在迁移事务重算或扫描明文，用户显式启动分批回填。
- 接口 PR 在 `sch` 之后追加 `ers`@1 与 `grf`@1，保留旧迁移及冻结种子；迁移不重算图谱。`grf`@1 在迁移事务里只探测是否有提及：无提及就登记代次 0、已发布的空图（`current`），有提及才登记 `backfill_required`。代次 0 的空图之后若存在未经过回调的提及，读侧仍按未回填报告，不写库。`published_generation`、`published_ruleset` 与 `published_extract_task` 是与已发布输入一起更新的读侧校验列；证据的 SQL 载荷修订包含打包 HLC 和（如有）客户端。本机决定、派生更新及审计同事务；事实写入和图投影是两次事务。无当期证明的旧模型分区须重新运行相应模型任务；已有的同代原始规则状态若只记了合计丢弃数，不能据此判断丢弃类别，须重抽。

- **只保留历史与真删除（D162/D163）**：资料拥有方确认没有其他活出处后，在资料事务中调用 `graph::invalidate_historical_document` 或 `graph::invalidate_removed_document`。保留历史时图谱登记本机短标记，立即停止给该文档活动支持与可点击定位，并异步退役派生行；`entity show` 仍可读已确认且已退役的详情，证据标为历史／不可核对，旧版原文须经笔记自己的历史入口。在活列表、统计、检索和邻接中不计入这类证据。真删除须先在同事务写资料墓碑；旧证据、定位与仅由已删资料支撑的实体摘要不返回，完整覆盖时其 ID 详情为 `NOT_FOUND`。若尚有独立活支持，重算后只用仍授权的值。两者都不改写或删除签名 O 操作；真删除后没有权威见证的决定只留历史，不据此恢复实体。相同身份后来取得新活支持时才可重新进入活动图；对历史资料重新获得活出处，拥有方先推进解析／任务围栏，再同事务调用 `graph::restore_historical_document`，不让旧代写回复活旧证据。

### 6.3.9 切片 10b 的资料生命周期与项目间转移（ADR-0048 D165，跨项目转移待实现）

| 库／属主 | 表与用途 |
|---|---|
| 项目库 `ing`（第一批） | `ing_doc_lifecycle` 和 `ing_gc_pending`（L）：按全文档 ID 记录当前、仅历史或删除的本机栅栏，按全对象 ID 记录回收阶段与操作 ID。权威事实仍为活 `ing` 出处和 `nte` 版本。必要时用 `ing_child_suppression`（S，五列）记录显式移除的稳定子件边；若已有出处墓碑足以无歧义重建，则不另建表。旧成员名、同名序号不能猜填。 |
| 项目库 `nte`（第一批如需） | 沿用 `nte_note`／`nte_note_version`（S），按活版本的 `(created_hlc, created_by, version_id)` 选当前；不加可变当前指针。哈希通过 `ing` 的公开接口读取不可变内容事实；只在分页压测需要时追加复合索引。 |
| 全局库 `prj`（第二批） | `prj_transfer`／`prj_transfer_item`（L）：按操作、项目与项记录阶段、冻结的选择／版本、重试用分配 ID、计数和固定类别；不存正文、路径、未加密绑定的内容哈希、口令及原值。 |
| 项目库 `ing`（第二批） | `ing_transfer_receipt`（L）：按 `(op_id,item_id,role)` 证明目标提交或源退出，与事实和项目审计同事务。需要时 `ing_transfer_pin`（L）从源退出事务记录恢复所需对象，GC 按对象 ID 校验。 |

事务内各模块通过公开接缝登记派生失效和写回栅栏，复用既有任务代次、索引目标与图谱投影标识；不预占其他模块的迁移版本。两批均按实际合并顺序接续迁移数组和升级冻结点，独占顺序为 9b → M2 第二包 b → 10b。升级只改结构与必要状态，不扫描旧明文、不自动触发解析或建索引；接入前须挡住已打开旧库且不认栅栏的写进程。跨库不用外键或 `ATTACH`，L 类转移状态不进同步与逻辑项目导出。

未来实现复制时，在新建目标文档和排解析的同一事务中携带源文档的 `read_as`（D201）。目标已有同内容时保留目标的选择，回执说明。目标根据自己的文档事实重新解析。

### 6.3.10 `llm` 的表头模板（project.db，ADR-0042 D117）

| 表 | 类别 | 同步 | 内容 |
|---|---|---|---|
| `llm_header_template` | S | 是 | 项目内确认的表头映射：32 字节表头指纹、按物理列序持久化的列型映射、五列元数据。表头原文、样例、源块 ID 不进模板；不跨模块建外键。 |

项目库 `llm` v3 `header_template` 也为任务加可空的 `header_generation`：没有网络调用的全模板任务仍可按解析代次去重。全局库不变。冻结点 `m2b_relaxed` 接在 `slice_9b` 后；升级只建结构，不填历史候选，不替用户确认模板。

图谱拒收一份放不下的资料时，在同一事务登记 `sys_meta` 键 `grf_limit_cause_v1:<资料 ID>`，只存细分原因的代码（`too_large`、`mentions_dropped`、`value_in_document`、`value_in_project`、`other`），下一次再放不下时覆盖。只在登记的原因是 `budget_exceeded` 时有意义。

入队随 `llm_job` 在同一事务登记 `sys_meta` 键 `llm_job_input_v1:<任务 ID>`，只存资料生命周期戳与解析代次，不另建表或列。生命周期戳由 `ingest::location_document` 提供，并以 `None` 表示非活资料；模型模块不直接访问 `ing_` 表。资料失去最后一个活来源时，同一受审计事务取消该资料的队列任务并给 `llm_candidate` 打墓碑。调用历史留在加密库；已失效的响应不落正文。

### 6.3.11 `qa` 的本机项目问答

ADR-0050 D167 增加项目库独立模块 `qa` v1，迁移位于 `modules/qa/migrations/project_0001_qa.sql`，由私有 `modules/qa/store.rs` 持有读写。按模块聚合顺序追加 `qa`，升级只建结构，不从模型队列回填。首发按 QA3 以 R 类本机记录登记，五列元数据遵循第 3.2 节。逻辑导出和同步排除问答表，加密库备份仍按第 6.4 节。

| 表 | 类别 | 内容 |
|---|---|---|
| `qa_conversation` | R | UUIDv7、标题、会话累积预算、最近活动 HLC。按本项目的活动顺序分页 |
| `qa_turn` | R | 按会话 ID 关联 `qa_conversation`。保存 UUIDv7、长操作 ID、`retry_of` 和历史上下文轮 ID、题目与关于锚点、模型配置快照和修订、状态、取消请求、计数、提交后的答案类别与缺口、查询摘要及实际披露的来源版本集合（含复用的历史来源）。按会话及创建顺序分页，每个会话最多一条未删除的运行中轮次 |
| `qa_segment` | R | 按轮 ID 关联 `qa_turn`。保存答段 UUIDv7、轮内顺序、陈述文本及轮内引用句柄列表。答段、引用及轮的答案类别在同一收尾事务中发布 |
| `qa_citation` | R | 按轮 ID 关联 `qa_turn`。保存记录 UUIDv7、轮内唯一的短引用句柄、来源类型、对象公共 ID 与原始 `SourceLocation`。按轮 ID 与句柄回查 |
| `qa_exchange` | R | 按轮 ID 关联 `qa_turn`。保存 UUIDv7、调用顺序、实际模型配置 ID 和修订、协议及模型标识、模板和工具契约版本、结构化方式、有效采样及上下文／输出预算、输入摘要、已准入负载、来源版本集合、已校验的模型输出、去向及调用终态 |
| `qa_budget` | R | 按轮 ID 关联 `qa_turn`。每次工具尝试有一条 UUIDv7 记账，记录轮内尝试顺序、预留和实际读取字节与耗时、准入字节及结算 HLC。未结算的预留继续计入会话预算 |

- 对话删除在短事务里给会话和关联的轮次、答段、引用、调用与预算行打墓碑并记审计。普通读取、分页、回查引用及重跑均检查会话和相关记录的墓碑。行 ID 不复用。删除资料不会给会话打墓碑，也不回写历史。引用和上下文的有效性由资料模块在每次使用时重新核对。表内引用用 UUIDv7 或权威模块的公共 ID。跨模块通过公开接口取得事实。
- 创建活轮经互斥 `Db::begin_op` 登记（目标为会话 ID），首次 `OpHandle::write` 写入关联 `op_id` 的问题和模型快照，之后才交付 `started`。如果在两步之间崩溃，只有开始事件需要补记收尾。调用预留、资料准入与结果记录走受审计写入口。轮终态与长操作收尾同事务。取消标记通过单独短事务请求，最终收尾检查该标记。将 `QaTurn` 接入现有长操作恢复分派：按 `op_id` 在补记 `interrupted` 的同一事务里封口仍为活跃的轮和未终结的调用，留下已发送记录，禁止自动发送。重试和重复恢复不覆盖已提交答案。持锁的网络请求、模型排队与窗口 IPC 不占用 SQL 写事务。
- LLM-010、LOG-006：模型配置按 ID 和修订引用，不复制连接地址、API Key 或认证头。每个请求记模板、有效参数（包括支持时的种子）以及规范化后实际发送输入的摘要，键序固定。加密调用记录保留有界模型输出与许可送出的项目数据（未来为假名化后的出机信封）。拒绝、取消、失效和无效输出只保留已经合规发送的记录及固定终态，不存未通过校验的输出。历史与重生成使用 `qa_turn` 的已提交数据及仍活的证据。调用负载不作为可重放的历史数据接口。
- 问题、工具结果和回答中的秘密值按 D158 以原值保存在 `project.db` 的加密页内。沿用 crypto.md 第 7、8 节的 SQLCipher、项目密钥、加密 WAL 和内存临时表，数据库内存保护按第 2 节的进程策略。明文缓冲不进入操作锁、日志、错误、转储或明文临时文件。
- 调度按 ADR-0050 的初值方案在全局库为 `llm` 追加 v3 `migrations/global_0003_dispatch.sql`，L 类 `llm_dispatch` 仅保存配置级请求启动与退避的计时状态。它由模型模块私有存储管理，写入经全局受审计写入口。对话、输入以及证据都在项目库。迁移的升级冻结点以接口 PR 合并时最新登记为底。

### 6.3.12 `rsk` 模块的表（project.db，ADR-0053 D184）

风险发现（GRF-002、GRF-007、GRF-008）的业务模块 `rsk`（代码在 `modules/rsk/`）。迁移与索引定义见该模块的 `migrations/`，升级测试登记了各版冻结点。表的用途见 findings.md 第 8.3 节。

| 表 | 类别 | 内容 |
|---|---|---|
| `rsk_finding` | D | 基础发现的类型、锚点、规范发现 ID、严重度、档位、评分、计算与显示状态、首次与最近出现、风险规则集指纹、`model_only` |
| `rsk_finding_body` | D | 按发现 ID 保存子类、严重度与评分因子、置信度与信号、影响、计数和处置建议。旧库的明细沿用基础发现记录，下次重算前分页转入此表（每页一个短事务，搬到哪记在 `sys_meta`），没搬完时先读此表、没有再读基础记录 |
| `rsk_finding_evidence` | D | （发现 ID、引用种类、引用）→ 角色、文档 ID、隐藏原因与块种类、档位、首次与最近出现；按发现 ID、文档 ID 建索引 |
| `rsk_finding_subject` | D | （发现 ID、实体 ID）→ 角色、是否客户资产；按实体 ID 建索引（实体页反查） |
| `rsk_input_scope` | X | 资料与风险锚点的双向索引；只存实体 ID、项目 HMAC 或固定种类 |
| `rsk_exclusion_scope` | X | 按资料、实体、外链和项目作用域登记派生的排除计数 |
| `rsk_finding_totals` | X | 按基础发现类型、级别、档位、显示状态和接受到期日维护的计数。统计时按 UTC 日期计算到期 |
| `rsk_project_exclusion_totals` | X | 项目级排除计数的汇总。旧库在首次风险重算时从现有风险派生记录装入这两张汇总表 |
| `rsk_doc_profile` | X | 每份资料的个人信息、秘密、隐藏位置敏感值、外部引用的去重计数；这份资料现在的结果所用的风险规则集指纹（空值按旧规则处理） |
| `rsk_value_ref` | X | （个人信息实体 ID、文档 ID）的成员关系与每个实体的资料数，增量维护项目级的去重计数 |
| `rsk_decision` | O | 人工处置的签名操作（`rsk.decision-envelope`），只追加，（客户端 ID、序号）唯一 |
| `rsk_pending` | L | 风险段的待办（文档 ID 或实体 ID、原因、登记 HLC）；相关资料阻塞时可记录阻塞资料 ID、入队戳、图谱代次和规则指纹 |
| `rsk_state` | L | 风险规则集指纹、重算模式、风险及来源图谱代次、续跑使用的目标指纹及图谱代次、项目个人信息去重计数、升级后待复核标志（`exclusions`、`entity_exclusions` 两列是最早一版的整份排除统计，现在记在 `rsk_exclusion_scope`，不再读，第一次写风险时清空）；项目级的大量个人信息所用的风险规则集指纹 |

- 表里没有原值：只有 ID、枚举、计数与带密钥的摘要（外部主机键的 HMAC）；处置的备注是唯一的自由文本，只在 `rsk_decision` 里。
- 风险迁移只改表结构、索引和可重建统计的状态。0007 在风险表里判断旧摘要是否待回填，登记项目级个人信息复核；迁移不读取图谱，也不改发现、证据或处置。已有图谱的项目由风险段报 `backfill_required`，用户启动后分批回填（与 `grf` 的 D155 同一做法）。
- 0008 新增可空的上游等待记录和索引，现有待办原样保留，风险段在再次准备时记录阻塞资料。
- 待办接入流水线后由图谱发布、资料失效与 ERS 决定在**同一事务**里经 `rsk` 的公开接口登记；`rsk` 不读写其他模块的表，读事实经抽取、解析、ERS、图谱的公开只读接口（ARC-005）。

### 6.4 备份

- 时机：有待迁移项、且库里已有数据（不是新建的库），第 6.2 节第 3 步的核对都过了。
- 做法（DB-07）：持有写连接，依次：
  1. `PRAGMA wal_checkpoint(TRUNCATE)` 把 WAL 并入主文件，并**检查结果**：别的连接占着读快照、没能做完（`busy`，或帧数没有全部并入）时主库文件缺少 WAL 里已提交的事务，复制它得不到一份完整的库。SQLite 的忙处理器管不到检查点（遇到停在旧快照上的读者或正在提交的写者就立即返回“忙”），所以按 `busy_timeout` 自己每隔几毫秒重试：多个进程同时启动时，彼此的读事务与提交都很短，隔一会儿就能做完；**期限到了仍没做完才**返回 `DbError::Busy`、中止迁移，不留下任何备份；
  2. `BEGIN IMMEDIATE` 持有写锁后，按本次打开最初读到的待办复查 `sys_migration`。已有全部待办的提交记录时直接结束，已有部分记录时跳过备份并续做剩余步骤。待办都还未提交时，确认 WAL 仍是空的，再**持有写锁复制**密文库文件。WAL 非空时放开写锁、重新检查点。等锁与重试仍受 `busy_timeout` 限制，超时返回 `DbError::Busy`。复制全程保留写锁，主库文件不会在途中被改动或检查点，备份全程使用密文。Unix 上复制用的句柄不关（同一个文件只留一个，进程退出时才放）：POSIX 文件锁按进程算，关掉任何一个指向库文件的句柄，SQLite 占着的主库锁就掉了，独占升级挡不住别的进程；
  3. 先写到临时文件（`….pre-migrate.tmp`），`sync_all` 后改名为正式备份名。复制失败（如磁盘写满）时删除临时文件，报 `BackupFailed`。写到一半被杀、断电留下的只有临时名字，从来不算备份；下一次升级持有写锁准备复制时清掉，算剩余空间时也把它们占的算回来。每个正式备份都是一致的密文快照，可能已经包含本次升级的部分步骤；
  4. 库的内容与某份已有的备份逐字节相同时（迁移步骤持续失败、每次重新打开都会走到这里）不再生成新的，直接沿用，备份不会无限增长。
- 位置：`OpenOptions::backup_dir`；默认是库文件所在目录下的 `backups/`。
- 命名为 `<库文件名>.<UTC 时间戳 YYYYMMDDTHHMMSSZ>[-序号].v<版本>[-partial].pre-migrate.bak`。版本取复制时 `sys_migration` 中每个模块已提交的最高版本，按模块键排序。例如 `project.db.20261129T120000Z-2.vaud-2_sys-1_tst-2-partial.pre-migrate.bak` 是同一秒内的第二份同版本快照，测试模块 `tst` 已迁到 v2。有升级记录且快照还没达到记录的目标时，续跑前的快照带 `-partial`。没有升级记录且锁内确认本次读取后没有步骤提交时，备份按实际版本命名，省略 `-partial`。旧式只有时间戳和可选序号的名称仍可清理和去重，`doctor` 标为“版本未知”。
- `sys_meta.migration_upgrade` 记录当次升级的目标和起点，格式为 `目标版本/起点版本`。升级起点取首个迁移事务执行步骤前的已提交版本。两者随迁移步骤在同一个写事务中提交，供其他打开者和中断后的续跑读取。新建库或历史起点无法确认时，起点留空。升级后保留该键，供 `doctor` 提示回滚。达到记录的目标后再次升级，旧目标成为下一次升级的起点。
- 回滚到旧版程序时，取版本等于旧版程序所带的迁移版本、且没有 `-partial` 的备份。同版本有多份时，按 UTC 时间戳和同秒数字序号取最新一份。机器时钟往回跳时，后做的备份时间戳可能更早。`doctor` 按文件名列出备份，在能确认本次升级起点时按此规则标出建议项。起点未记录时，用户按旧版程序所带的迁移版本核对，包括全部模块的版本。
- 备份用的是备份时刻的库密钥：DEK 轮换（SEC-010）不会重新加密旧备份，轮换前的备份在旧密钥销毁后无法再打开，这是预期行为。
- global.db 的备份含项目名称：销毁项目（SEC-011）时要清理 global.db 的迁移备份（ADR-0027 第 10 条）。`remove_migration_backups(库文件路径)` 删除默认备份目录中该库新旧命名的全部正式备份及崩溃遗留的 `.pre-migrate.tmp` 普通文件。任一文件删除失败都会返回错误，销毁因此保持“未完成”，下次启动恢复时重试。`modules/project` 的 `finish_delete` 调用它。迁移事件的 `backup` 只计入当前备份目录里、与这次升级起点版本完全一致的完整备份。起点未知时记为 `false`。

### 6.5 项目库的模块集合与聚合顺序

`modules::project_db_modules(kind)` 聚合一个项目库（`project.db`）里要迁移的全部模块，**按执行顺序**：`aud`（审计链，迁移记账需要它，必须最前）、`job`（任务队列，基础设施）、`ing`（文件导入）、`nte`（随手记）、`prs`（解析结果，切片 4 起）、`ext`（提及、文档标签与抽取状态，切片 8 起，第 6.3.6 节）、`llm`（M2 第一包）、`sch`（切片 10a）、`ers`、`grf`（切片 9b 接口）、`qa`（本机项目问答，第 6.3.11 节）。每个模块各一条版本线，每一步各记一条 `db_migrate` 事件。以后每个带迁移的切片只在这里追加模块，旧库打开时自动升级（升级前备份密文库文件，NFR-006）。

global.db 的模块集合是 `sys`、`aud`、`prj`（第 6.3.1 节）、`ext`（导入的规则包、启停与全局词典，切片 8 起，第 6.3.6 节；同一个模块键在两个库里各是一条版本线）。

**升级测试框架（NFR-006，ADR-0033 第 2 节，D36）**：代码在 `crates/clairmap-core/src/infra/db/tests/upgrade.rs`。

- **冻结点**用代码表达，不入库二进制库文件。一个冻结点包括：
  - 两个库（`global.db`、`project.db`）各模块停在第几步迁移（含 `sys`）；
  - 一段种子数据：业务行用冻结点自带的 SQL 写入（当前代码不一定跑得动旧表结构），写入走 `Db::write`，同时产生审计事件；
  - 升级之后要成立的断言，只经当前的公开查询接口读取（项目注册表、批次与文档列表等；没有列表接口的表按行数核对）。
- **重放**：已发布的迁移不可修改、校验和被钉住，所以截取各模块的前 N 步就得到当时的库。测试构建里 `Db::open` 接受调用方给出排在最前的 `sys`（截取后的），生产构建里 `sys` 总是完整的。
- **建库**：真实的主密钥、`client.json` 与 `project.key`，两个库按冻结点建好并写入种子；然后用当前程序打开（运行时升级全局库，打开项目会话升级项目库）。
- **统一断言**（每个冻结点都做）：
  1. 有待迁移项的库在升级前生成且只生成一份备份，没有待迁移项的库不备份；
  2. 每一步迁移恰好一条 `db_migrate` 事件，升级补上的步骤按执行顺序排列，并标明做过备份；
  3. 两条审计链完整；
  4. 当前模块集合的 `lint_schema` 通过；
  5. 种子写入时的审计事件还在，冻结点自己的断言通过；
  6. 再次打开不再迁移、不再备份。
- **现有冻结点**：
  - `slice_1b`：项目库只有 `sys`@1、`aud`@2（原“只有审计模块的项目库”用例并入框架）；全局库沿用首次提交的状态。
  - `first_commit`：首次提交（4ba450e）的状态，项目库 `aud`@2、`job`@1、`ing`@1、`nte`@1，全局库 `sys`@1、`aud`@2、`prj`@3；种子覆盖项目注册表（属性、别名、标签、当前项目、销毁记录）、导入批次、文档、出处、条目、随手记与任务。升级到当前时全局库补上 `prj` 的第 4 步（`prj_config`）：断言新表对每个项目都是空的，经项目模块的公开接口可写、写了读得回来。
  - `slice_2b`：切片 2b 的状态，全局库 `prj`@4（项目层配置，ARC-013），其余与 `first_commit` 相同；种子在 `first_commit` 的基础上加项目层配置（含一条墓碑），断言经项目模块读得到、墓碑不算，并且当前的配置解析器读得懂存下的值。
  - `slice_3`：切片 3 的状态，项目库 `job`@2（任务状态机的新列与尝试记录表 `job_attempt`），其余与 `slice_2b` 相同；种子覆盖切片 3 的任务与尝试记录。
  - `slice_4`：切片 4 的状态，项目库加 `prs`@1（解析结果三张表，第 6.3.5 节），其余与 `slice_3` 相同；种子带一代解析结果与块，断言升级后经解析模块的公开接口读得回来。
  - `slice_5`：切片 5 第 0 步的状态，项目库 `ing`@2（出处的 `parent_document_id`、`relation`，第 6.3.3 节）、`prs`@2（`prs_block.record` 与口令本 `prs_password`），其余与 `slice_4` 相同；种子沿用切片 4 的，断言升级前写下的出处不指向容器、块没有记录号、口令本是空表。
  - `slice_5b`：切片 5 收口的状态，项目库 `ing`@3（`ing_batch_run.streams`），其余与 `slice_5` 相同；种子沿用切片 4 的，断言升级前的批次读回的流个数为 0、计数的恒等式仍成立，升级前的成功尝试没有槽位时间。
  - `slice_5c`：切片 5 修复的状态，项目库 `job`@3（`job_attempt.slot_ms`，任务占用并发槽位的时间，耗时估算的样本），其余与 `slice_5b` 相同；种子沿用切片 4 的。
  - `slice_7`：切片 7 的状态，项目库 `prs`@3（OCR 缓存表 `prs_ocr_cache`），其余与 `slice_5c` 相同；种子沿用切片 4 的，断言升级前的数据目录以当前程序打开后缓存是空的。
  - `slice_8`：切片 8 的状态，项目库与全局库各加 `ext`@1（第 6.3.6 节），其余与 `slice_7` 相同；种子在切片 4 的基础上加 `ext_` 各表的少量行（项目库：生效与退役的提及、标签、状态行、规则集、项目词典，外加一条 `extract` 任务；全局库：导入的规则包、启停覆盖与全局词典），断言种子行经抽取模块的只读接口读得回来、队列里多出的抽取任务不影响解析任务的计数。M2 第一包的 `m2_llm` 在此之后，项目与全局各加 `llm`@1。
  - `slice_10a`：项目库在 `m2_llm` 后加 `sch`@1。升到 9b 时核对图谱图谱事实表未填充、旧提及可读且项目状态为需要回填。
  - `slice_9b`：在 `sch` 之后加 `ers`@1、`grf`@1，种子沿用 `slice_10a`；冻结已登记的迁移次序，不注入生产图谱。
- **防遗忘的元测试**：清单里最后一个冻结点必须与当前的模块集合逐模块同步数。哪个切片给某个模块加了迁移，它就失败，直到：
  1. 给“加之前的状态”（清单里原来的最后一个点）补上覆盖到受影响表的种子数据与断言；
  2. 在清单末尾追加一个版本等于当前状态的冻结点，并写一个 `nfr_006_upgrade_from_<冻结点>_…` 测试（调用 `run_point`）。
- 多进程同时升级、迁移失败回滚已由 ARC-005 的用例覆盖，不进框架。

## 7. 错误

`DbError` 的分类：`Integrity`（打不开：密钥错、文件坏、安全设置读回不符，不区分）、`CannotOpen`、`Busy`（库被占用，暂时的：写事务等不到写锁、取 HLC 或提交超时、读连接打不开、迁移前备份等不到检查点或写锁，一律是它，不会以 `Sql(Busy)` 的形式出现；调用方可以稍后重试，导入的做法见 ingest.md 第 8.2 节）、`Storage`（磁盘、权限、WAL 不可用）、`OpenEngine`（打开序列中的引擎错误）、`OpNotOpen`（长操作的登记已不存在）、`CipherUnavailable`、`SqliteTooOld`、`WrongDatabase`、`BackupFailed`（升级前的备份没有留成）、`Migration(…)`、`Sql(…)`、`Audit(…)`、`Hlc(…)`、`Io`、`InvalidOptions`（打开失败的归类见第 2 节）。`SqlError` 只有约束冲突带说明文本（表名、列名或触发器里写死的文字），被授权回调拒绝的语句分类为 `Misuse`，其余只给分类与结果码。不影响使用的问题（读不了的操作锁文件等）是 `DbWarning`，不是错误；严格的存活判断（`Db::live_op_targets`，续导、归档、删除用）读不了锁文件是 `DbError::Io`，展示用的宽松判断（`Db::live_op_targets_lenient`，批次列表与报告用）把读不了锁文件的批次标为 `unknown`，其余照常。所有错误的文字都不含密钥、SQL 参数或行内容（SEC-006、LOG-004）。

## 8. 测试

- `runtime/tests.rs` 的冷启动测试在新进程里并行初始化八套独立数据目录，并核对各自的全局审计链（SEC-005）。

- 数据库层的集成测试在 `crates/clairmap-core/src/infra/db/tests/`：用真实的 `SqlAuditor`（`modules::audit`）和测试用的 `FlakyAuditor`（`modules/audit/test_support.rs`，可在测试中途让审计追加失败），并用一个只在测试里存在的业务模块 `tst`（一张 S 类表）。数据库层的测试代码可以把任意 SQL 交给 SQL 守卫，不受 `cargo xtask arch` 的 R1、R2、R5 约束；事务控制只在 `infra/db` 里出现（R6）。
  - SEC-005：`.db` 与 `-wal` 中检索不到已知明文（含中文）、文件头不是标准 SQLite 魔数、错误密钥与损坏文件得到同样的错误、打开失败的各类错误分别归类、`temp_store`、`recursive_triggers`、`journal_size_limit` 读回、WAL 与 `query_only`、`integrity_check` 与 `cipher_integrity_check`、库的身份校验；关闭后 `-wal` 不存在或为空且只复制主库文件仍得到完整的库，`checkpoint_truncate` 清空 WAL、读者占着时返回 `Busy`（DB-01，SEC-011）。
  - ARC-005：迁移版本线、校验和变化被拒、库版本更高被拒、备份生成（检查点被读者挡住时中止且不留备份、持锁复制、反复失败只留一份备份）、每步有审计事件、两个连接同时启动（线程）与三个进程同时启动（子进程）、失败步骤整体回滚、结构检查（含故意写坏的模块）、迁移里可以建 FTS5 表；SQL 守卫挡住前导分号、注释与多语句的绕过，授权回调单独挡住文本守卫可能漏掉的写法，读连接的 `PRAGMA` 只放行白名单（DB-02、DB-05）。
  - NFR-005：写通道等不到写锁一律报告为 `Busy`（`infra/db/tests/busy.rs`：另一个连接占着写锁时，写、开长操作、迁移前备份都得到 `Busy`，长操作的收尾可以按引用重试；宽松的存活判断把读不了锁文件的批次标为 `unknown`）。
  - ARC-009：HLC 在系统时钟回拨与重新打开后仍递增、多连接共享一条线、并发写者的 HLC 两两不同、被回滚的事务不留下行。
  - LOG-001、LOG-003：业务失败回滚且有 failure / denied 事件、审计失败整个回滚、读连接写入被拒（授权回调与引擎各一层）、写事务拒绝事务控制与 DDL、长操作 begin / done、崩溃后补记 failure、仍在运行的操作不被误判、同一操作恢复两次只记一条、收尾遇到已被恢复的登记不记 done、并发打开只补记一次（线程与子进程）、孤儿锁文件清理、读不了的锁文件只是警告。
  - 线程里的并发测试覆盖同一进程内的多个连接；`tests/cross_process.rs` 用真正的子进程（当前测试可执行文件自己，`--exact` 只跑子进程入口）覆盖进程之间的文件锁、WAL 锁与进程崩溃。
- 审计链的测试在 `crates/clairmap-core/src/modules/audit/tests/`（LOG-001、LOG-002）：触发器拒绝改、删、跳号与错误的 `prev_hash`、篡改被定位、检查点、全局链与项目链互相独立；`hardening.rs`：`REPLACE`、`UPSERT` 不能改写事件与链头（连接设置与迁移触发器各自单独就挡得住）、链头只能追随刚追加的事件前进、只有 0001 的旧库升级后链仍可校验、已发布迁移的校验和被钉住；JCS、哈希、检查点格式的单元测试在各自文件里。
- 导入与随手记的存储测试在 `crates/clairmap-core/src/modules/ingest/tests/`：`schema.rs`（三套表通过结构 lint、同步类别与设计一致、五列元数据与无自增、共享项目 ID 密钥的两端得到同一批 ID，ARC-005、ARC-009；从旧版本升级的用例已并入第 6.5 节的升级测试框架）、`fault.rs`（崩溃点的故障注入，NFR-005，见 ingest.md 第 10.4 节）；`busy.rs`（数据库忙：重试助手；组提交、开批次、收尾等到写锁释放后成功并在等待期间发进度；期限到了以 `db_busy` 中止并可续导；NFR-005）、`multiprocess.rs`（4 个进程各导入 2000 个互不相同的文件，NFR-005）、`views.rs`（批次与文档的视图：未知状态、含糊匹配的真实总数、`dirs_not_recursive`、自动来源，ING-002、ING-004、ING-008）、`redaction.rs`（出处类型的 `Debug` 不含内容）；对象存储的测试在 `infra/vault/tests.rs`。
- 抽取模块的存储与管线测试在 `modules/extract/`（`run.rs`：入队与认领、分页、批量提交、代次核对、截断、超时、重试、墓碑与复活、审计 detail、`sys_meta`；`status.rs`：状态、提及列表的游标；`store/mention.rs`：`UPDATE` 语句不碰身份列），多数用假后端（`MatchBackend` 的测试实现）跑；起真实 worker 的端到端在 `crates/clairmap-cli/tests/extract_e2e.rs`。升级用例 `nfr_006_upgrade_from_slice_7_creates_empty_ext_tables` 与 `nfr_006_upgrade_from_slice_8_keeps_mentions_tags_states_and_rule_packs`。
- 测试用的审计实现命名为 `FlakyAuditor`，不得含 Noop、Null、Disabled、Skip（`cargo xtask arch` 的 R7 检查）。
