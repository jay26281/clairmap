# ADR-0029 项目库用 SQLCipher 4，经 rusqlite 静态链接，加密后端为 vendored OpenSSL

- 状态：已接受（有条件）：Windows 上的验证项全部通过（见“验证结果”）；P1 的 Linux 构建、P6 的 `ldd`、P7 的锁页失败行为与 P10 的 CI 运行，
  须在 CI 首次运行时补验。任一项不通过时，按第 9 条备选路线另写 ADR
- 日期：2026-11-29（D35 的补充：2026-11-30；D178 的修订：2026-12-13；D202 的修订：2026-12-31）
- 决策编号：D26、D35（D35 见“补充（2026-11-30，D35：导入吞吐不以关闭内存保护为代价）”）、D178（见“修订（2026-12-13，D178：可选的高吞吐模式）”）、D202（见文末修订）
- 相关需求：SEC-005、SEC-006、SEC-007、SEC-009、SEC-010、SCH-001、PLT-002、PLT-003、ARC-010、NFR-002

## 背景

crypto.md 第 7 节规定项目库使用 SQLCipher 4 的 raw key，每个项目一个库，WAL 与日志同样加密，`temp_store = MEMORY`，并带 FTS5。第 11 节留下了三个没定的问题：SQLCipher 怎么构建（能否静态链接）、用哪个加密后端、许可证审计是否通过。

约束：
- Windows MSVC 与 Linux x86_64 都要能构建，macOS 在 M2 之后；
- 最好静态链接，构建不依赖用户机器上预装的 OpenSSL；
- 密码学只用成熟实现（SEC-004）；
- 不引入强 copyleft 依赖，新依赖须过许可证审计（ARC-010）。

考虑过的方案：

1. **rusqlite 的 `bundled-sqlcipher-vendored-openssl`**：SQLCipher 源码由 `sqlcipher-src` 提供，OpenSSL 由 `openssl-src` 从源码构建并静态链接。
2. rusqlite 的 `bundled-sqlcipher`（不带 vendored）：Windows 要预置 OpenSSL（`OPENSSL_DIR`），且是动态链接；Linux 链接系统 libcrypto。违背"静态、不依赖预装"，否决。
3. SQLCipher + LibTomCrypt：不要 perl 与 NASM，但 libsqlite3-sys 没有这条路径，要长期维护 fork；libtomcrypt 成熟度与审计面不及 OpenSSL。作为备选。
4. SQLite3 Multiple Ciphers（经 `sqlite3mc-src`）：纯 C、无 OpenSSL，但没有可用的 rusqlite 绑定，要自建 -sys；加密为项目自带实现；`sqlite3mc-src` 才发布两个月。作为备选。
5. 已停更的绑定（rusqlcipher 等）、商业版（SEE、Zetetic 商业版）、libsql 系分支：否决。

调研时的版本（2026-11-29，来自 crates.io 与上游页面）：rusqlite 0.43.0、libsqlite3-sys 0.40.0、sqlcipher-src 420.0.0（SQLCipher 4.20.0 + SQLite 3.54.1）、openssl-sys 0.9.118、openssl-src 300.6.1+3.6.3。

## 决策

> 第 3 条的内存保护条件以文末 D202 修订为准，以下保留原决策和补充。

1. 项目库与全局库使用 **SQLCipher 4 社区版**，经 rusqlite 的 `bundled-sqlcipher-vendored-openssl` 特性静态链接；加密后端为 openssl-src 从源码构建的 OpenSSL。只有 `clairmap-core/src/infra/` 依赖 rusqlite，适配层不得依赖（PLT-001）。
2. 工作区 `rust-version` 上调到不低于 rusqlite 要求的版本（当前为 1.89），避免 resolver 3 回退到旧的 rusqlite 与旧的 SQLCipher 源码。
3. 打开库的固定序列：开启 `cipher_memory_security`（**修订（D178）**：缺省开启；用户在本机设置里打开高吞吐模式的进程不执行这一步，见文末修订）→ `PRAGMA key = "x'<64 位十六进制>'"`（密钥来自 `HKDF(DEK, "clairmap/v1/project-db")`，十六进制文本与 SQL 文本用 zeroize 清零，不进入日志与错误信息）→ `PRAGMA temp_store = MEMORY` 并读回必须为 2 → 读取 `sqlite_master` 验证密钥 → `journal_mode = WAL`。任何一步失败都拒绝继续，错误统一映射为 `INTEGRITY`。不得启用会回调 SQL 文本的 rusqlite 特性（`trace`、`log`）。
4. `project.key` 记录库的引擎、主版本与套件 ID（SEC-009）；DEK 轮换用 `PRAGMA rekey` 或导出到新库（SEC-010）。
5. 构建前提：Windows 需要 MSVC 生成工具与**原生 Windows Perl**（Strawberry Perl，显式设 `OPENSSL_SRC_PERL`），NASM 可选，发布构建安装 NASM 并以 `OPENSSL_RUST_USE_NASM=1` 强制启用，缺失时让构建失败；Linux 需要 gcc、make 与完整 perl，发布构建在 glibc 2.28 的容器中进行。CI 缓存 `target/`；增加 Windows perl 检查（xtask）。
6. `deny.toml` 增加例外：`[[licenses.exceptions]] crate = "sqlcipher-src"，allow = ["blessing", "WTFPL"]`。理由：该 crate 的 SPDX 为 "MIT AND BSD-3-Clause AND blessing AND WTFPL"，其中 blessing 是 SQLite 的公有领域声明，WTFPL 来自随包附带的 libtomcrypt 源码（公有领域或 WTFPL），使用 OpenSSL 后端时 libtomcrypt 不被编译进产物。其余依赖不得新增例外。
7. 产品附带第三方声明：SQLCipher（BSD 风格，须署名并复制许可条文，出现在 `clairmap licenses` 输出与安装包文档中）、SQLite（公有领域）、OpenSSL（Apache-2.0）；SBOM 列出 `openssl-src`、`sqlcipher-src` 及其上游版本。
8. 漏洞跟踪不依赖 `cargo deny advisories`（RustSec 对 openssl-src 的最后公告是 2023-02）：订阅 OpenSSL 与 SQLCipher 公告，CI 每周检查 `openssl-src` 是否有新版本，并在文档里写明响应时限。
9. 备选路线：若验证清单 P1 或 P8 表明 Windows 上的 vendored OpenSSL 在 CI 中不可行，则改用"SQLCipher + LibTomCrypt"（fork libsqlite3-sys），再不行才考虑 SQLite3 Multiple Ciphers；切换须新写 ADR。

验证清单（全部通过才改为"已接受"）：
- P1 Windows MSVC 与 Linux 上 `cargo build --release` 成功，记录冷构建耗时与可执行文件大小；Windows 上分别测无 NASM 与有 NASM。
- P2 T01：`cipher_version`、provider 为 openssl 及其版本、ENABLE_FTS5、HAS_CODEC、`cipher_memory_security` 实际值；确认是否需要 `cipher_compatibility = 4`。
- P3 T02、T03、T04、T05：raw key 建库、重开、错误密钥失败；.db、-wal、-shm 无明文；明文对照库能被扫到。
- P4 T07：WAL 库上 rekey 可用。
- P5 T06：`temp_store=MEMORY` 生效，大排序期间无临时文件，FILE 模式对照出现文件。
- P6 `dumpbin /dependents`（Windows）与 `ldd`（Linux）显示没有 libcrypto、libssl 动态依赖；标准 SQLite（Python）打不开加密库。
- P7 `cipher_memory_security = ON` 的性能影响与锁页失败时的行为（无权限、ulimit）可接受。
- P8 T08：无 NASM 时的读写性能满足 M1 的规模目标（单项目 10 万文件），否则发布构建强制 NASM。
- P9 `cargo deny check licenses`：原始 deny.toml 仅因 sqlcipher-src 失败，加例外后通过；全部传递依赖无其他许可证问题；同时跑 `check bans sources advisories`。
- P10 在 M0 的 CI（Windows runner 与 glibc 2.28 容器）上完整跑通构建与原型测试。

## 验证结果（2026-11-29）

验证环境：Windows 10 22H2、Rust 1.100.1 MSVC、VS Build Tools 2022、Strawberry Perl 5.42.3.1（`OPENSSL_SRC_PERL`）、NASM 3.02。
依赖经代理下载：rusqlite 0.43.0、libsqlite3-sys 0.40.0、sqlcipher-src 420.0.0（SQLCipher 4.20.0 + SQLite 3.54.1）、openssl-sys 0.9.118、openssl-src 300.6.1+3.6.3。
构建期间机器上同时有其他任务在跑，冷构建耗时偏高。

| 项 | 结果 | 证据 |
|---|---|---|
| P1 | Windows 通过；Linux 待 CI | `cargo build --release` 无 NASM 用时 1163 秒，可执行文件 4.72 MiB；有 NASM（`OPENSSL_RUST_USE_NASM=1`）用时 1250 秒，5.95 MiB |
| P2 | 通过 | `cipher_version` 4.20.0 community；provider openssl，版本 OpenSSL 3.6.3；FTS5 可用；`cipher_memory_security` = 1。默认参数即 SQLCipher 4（PBKDF2-HMAC-SHA512、HMAC-SHA512、页大小 4096），raw key 不经过 KDF，不需要 `cipher_compatibility` |
| P3 | 通过 | T02–T05：.db、-wal、-shm 中检索不到明文，熵约 7.95；明文对照库能被扫到；同一密钥重开后 `integrity_check` 与 `cipher_integrity_check` 正常；错误密钥、无密钥、把 raw key 当口令都返回 NotADatabase |
| P4 | 通过 | T07：WAL 库上 `PRAGMA rekey` 成功，旧密钥失效，新密钥可读，文件中无明文 |
| P5 | 通过 | T06：`temp_store` 读回 2；MEMORY 模式下临时目录没有出现文件，FILE 模式对照出现 4 个 |
| P6 | Windows 通过；`ldd` 待 CI | `dumpbin /dependents` 只有系统 DLL 与 VC 运行库，没有 libcrypto / libssl；Python 标准库的 sqlite3 打开加密库报 "file is not a database"，文件头不是 SQLite 魔数 |
| P7 | 部分通过 | 测试全程 `cipher_memory_security = ON`，性能见 P8；2026-11-30 切片 2 的导入基准量化了它的代价，用户决定保持开启（D35，见下方补充）；锁页失败时的行为未测（待 CI 与受限账户） |
| P8 | 通过（发布构建强制 NASM） | T08，20 万行 × 约 200 B：无 NASM 写入 1832 ms、全表扫描 903 ms；有 NASM 写入 1405 ms、扫描 391 ms；明文库写入约 900 ms、扫描约 125 ms。无 NASM 满足开发与测试，发布构建按第 5 条强制 NASM |
| P9 | 通过 | cargo-deny 0.22.2：`check licenses` 在加入 sqlcipher-src 例外后通过；`check bans sources advisories` 通过（bans 只有 syn 两个版本的重复警告） |
| P10 | 待 CI | 仓库尚未推送，CI 未运行 |

验证中发现：Windows PowerShell 5.1 向原生程序传带双引号的参数时会去掉内层引号，原型脚本里的 perl 路径检查因此输出为空。xtask 的 perl 检查要在 Rust 里直接传参，不要经过 shell。

### 补充（2026-11-30，M1 切片 1b 的审查之后）

第 3 条的打开序列在实现里按下列方式细化，决策本身不变；字段级与行为细节以 `docs/specs/storage.md` 第 2 节为准：

- 序列在 `temp_store` 之后增加 `PRAGMA recursive_triggers = ON` 并读回为 1：`REPLACE` 冲突解决删除旧行时也要触发 `DELETE` 触发器，审计表的只追加才挡得住 `INSERT OR REPLACE`（DB-03）；写连接另设 `journal_size_limit`（64 MiB），关闭时检查点并截断 WAL，删除敏感数据后可用 `Db::checkpoint_truncate` 清掉 WAL 旧帧（DB-01）。连接还开启 `SQLITE_DBCONFIG_DEFENSIVE`，并在序列走完后装上授权回调（rusqlite 的 `hooks` 特性，只在编译语句时看到动作与对象名，不看数据也不记录；该特性不引入新的包，不改变 libsqlite3-sys 的编译选项）。
- “任何一步失败都拒绝继续，错误统一映射为 `INTEGRITY`”只对“密钥错与文件坏”成立——那是 SQLCipher 对两者返回同一个结果码、本条要掩盖的区别；安全设置读回不符同样归为 `INTEGRITY`。数据库被占用（`BUSY`）、磁盘与权限问题（`IOERR`、`CANTOPEN`、`FULL`、`READONLY`）、无法启用 WAL 分别是 `Busy`、`Storage`、`CannotOpen`，不再被误报成“密钥不匹配或文件已损坏”，`doctor` 也不会为它们建议从备份恢复（DB-06）。
- `temp_store` 靠运行时序列保证（见“后果”）：除了读回检查，读连接上的授权回调只放行只读 `PRAGMA`，赋值形式一律拒绝，业务代码改不掉它（DB-05）。

### 补充（2026-11-30，D35：导入吞吐不以关闭内存保护为代价）

> **修订（D178，2026-12-13）**：下面的“保持开启”改为“缺省开启”。用户可在本机设置里明确打开高吞吐模式，经提醒与人确认后关闭内存保护，见文末“修订（2026-12-13，D178：可选的高吞吐模式）”。

M1 切片 2 的导入基准让验证项 P7（`cipher_memory_security = ON` 的性能影响）有了实测数字。用户 2026-11-30 对“导入吞吐要不要关掉 SQLCipher 内存保护”答复：这个不关闭（D35）。

- **实测参考**（Windows 10 虚拟机、Microsoft Defender 实时保护开启、release 版）：全部重复的重新导入约 330 个文件/秒，关掉内存保护约 1950 个文件/秒，相差约 6 倍；新内容随导入线程数约 150–300 个文件/秒。关掉保护的对照只在重复导入上测过。
- **结论**：`cipher_memory_security` 保持开启，第 3 条的打开序列不变（读回必须为 1，读回不符照旧拒绝打开）；锁页并在释放前清零的保护（SEC-006、SEC-007）不为吞吐让步。
- **NFR-002**：需求清单里仍是“目标值待定”，不改条目、不升版本；目标值在切片 11 的性能收尾里按开启保护时的实测重估，ingest.md 第 17 节的提议目标（如重新导入 2000 个/秒）是在没有这条约束时定的，只供参考。
- **不动安全选项的优化**随切片 11：工作线程侧每个文件的 3 条读语句、全部重复的重新导入里 `check_cheap` 只看元数据、发布时“硬链接再删除暂存名”改为一次不覆盖的改名、Windows 上 `import.io_threads` 的缺省值。落地时仍要保持 ingest.md 第 3.2 节的“永不覆盖”与崩溃一致性，并补测试。
- **P7 的剩余部分**（锁页失败时的行为）仍待 CI 与受限账户。

## 后果

正面：
- 走 rusqlite 上游直接支持的路径，不维护 fork；SQLCipher 是 SQLCipher 4 文件格式的参考实现，OpenSSL 是最成熟的后端。
- 静态链接，不依赖用户机器上的 OpenSSL，发布物是单个可执行文件。
- 明文扫描、错误密钥、temp_store 与 rekey 都有可重复的原型测试，可直接转为 M1 的正式测试（测试函数名带需求编号，如 `sec_005_…`）。

负面与代价：
- Windows 上构建需要原生 Windows Perl；本机 PortableGit 自带的 Cygwin 构建的 perl 不可用，要多装一个工具并在 xtask 中检查。
- OpenSSL 冷构建慢（nmake 不能并行），CI 需要缓存；无 NASM 时性能下降，发布构建需装 NASM。
- openssl-sys 只允许 OpenSSL 3.x 线，而 3.6 已不在官方支持表中；漏洞跟踪要靠自建流程，之后可能要迁移到 OpenSSL 4 或固定到 3.5 LTS，并确认 SQLCipher 对其兼容。
- `sqlcipher-src` 是单人维护的 crate，且被 rusqlite 精确钉死；每次升级要核对上游版本，必要时引入 cargo-vet。
- deny.toml 多一条例外；产品须随附第三方声明（SQLCipher 的署名义务）。
- `cipher_memory_security` 保持开启有吞吐代价（实测重复导入约 330 个文件/秒，关掉约 1950；D35）：已接受，NFR-002 的目标值在切片 11 按开启保护时的实测重估。**修订（D178）**：缺省仍开启；需要吞吐的用户可以打开高吞吐模式，自行承担提醒里写明的代价。
- SQLCipher 的页加密固定为 AES，`gm-v1` 的数据库层尚无方案，须在 M4 前另行决定。
- -shm 文件不加密（不含页内容，属于 SQLCipher 文档所说的瞬态文件）；`temp_store` 靠运行时序列保证而非编译时禁用，需要测试守住。

后续工作：把 sqlcipher-src 例外与第三方声明写入 `deny.toml` 与文档；上调 `rust-version`；在 xtask 增加 Windows perl 检查；更新 crypto.md 第 3、7、11 节；在 `docs/acceptance/M1.md` 记录验证结果。

## 修订（2026-12-13，D178：可选的高吞吐模式）

用户 2026-12-13 看过内存保护开、关的对比实测（同一台 2 核 Linux 机器，release：解析加抽取 1000 份 113 → 38 秒，检索约 200 → 50 毫秒，各段快一倍到数倍；明细见决策记录 D178）后定：“目前就直接加上去这个‘高吞吐模式’就行，让用户可以多个选择。”

- **缺省不变**：`cipher_memory_security` 缺省开启，第 3 条的打开序列与读回检查不变。
- **高吞吐模式**：本机层配置键 `performance.high_throughput`（布尔，缺省 `false`）。为 `true` 时，进程级初始化定下本进程不开启内存保护：打开序列跳过 `PRAGMA cipher_memory_security = ON`，读回应为 0。期望开启而读回为 0 照旧拒绝打开；期望关闭而读回为 1 是安全的方向，不拒绝。只认全局配置文件，不进项目层、没有命令参数、环境变量不认；下一个进程才生效。
- **提醒与确认**：设为 `true` 要人确认（交互终端或界面的 Rust 一侧确认框，`--yes` 不能代答，非人工入口拒绝），确认文本固定，说明解密后的内容与密钥可能进交换文件、休眠文件或崩溃转储，建议开启系统盘加密并关闭休眠；打开期间 `doctor`（`HIGH_THROUGHPUT_ON`）、状态类输出与界面持续显示；打开、关闭记 `config_change` 的新旧值。
- **不受影响**：产品自身对密钥、秘密值的处理（包装类型、清零），数据库的加密存放，核心进程的转储防护。
- **SQLCipher 的行为**（读 4.20.0 源码所得，实现时用测试核实）：这个开关是进程级的全局开关，PRAGMA 只能打开、不能关上，所以“关闭”就是本进程从不打开它；关闭后 SQLite 的一般分配（页缓存、语句缓冲、内存临时表）不锁页、释放前不覆写；SQLCipher 自己的密钥材料与编解码缓冲在私有堆里，看起来不受这个开关影响，以文档与实测为准。
- **验证项 P7** 的锁页失败行为仍按原计划补验，只针对缺省（开启）的情形。
- 详细做法、实现分工与依据见决策记录“高吞吐模式（D178）”。

## 修订（2026-12-31，D202：数据库内存保护默认关闭）

用户 2026-12-29 定默认关闭，用户需要时可以在设置里打开。用户 2026-12-30 定本次安装包先出，下一个包首先交付此改动。沿用 D178 在本篇追加修订的做法，保留原决定和实测，因为这次只修订第 3 条中内存保护的启用条件，SQLCipher、加密后端和其余开库序列仍沿用本篇。

- **开库**。没有显式设置时跳过 `ON`。明确开启或配置读不出时执行 `ON`；选定开启却读回 0，拒绝开库。选定关闭却读回 1，照常使用并报告实际开启。首开入口、并发和兜底见 [storage.md 第 2 节](../specs/storage.md#2-打开序列)。P7 的锁页失败补验针对显式开启。
- **设置与回退**。`performance.database_memory_protection` 是正向设置。新版读新旧两键，正常写入只写旧键反值。升级备份只含库文件，退回旧程序时配置还在，旧程序遇到新键会拒绝整份文件。备份回退和两键规则见 [command-api.md 第 11 节](../specs/command-api.md#11-配置命令arc-013sec-012)。
- **确认和显示**。开启不用确认。关回去经交互终端或桌面 Rust 确认，开关都审计，下一个进程生效。默认关只在设置页和自检显示。坏配置按开启运行时明确提醒。NFR-002 按默认关闭验证，显式开启时不保证达标。
