# ADR-0026 密钥目录权限与进程加固：独立平台 crate，Windows 用 windows-sys、Unix 用 std + libc，崩溃转储以 SetErrorMode 为核心

- 状态：已接受（生效条件见决策第 7 条：CI 与手工验证通过）
- 日期：2026-11-29（补充三则：2026-12-01 两则、2026-12-02 一则，见文末）
- 决策编号：D23
- 相关需求：SEC-002、SEC-006、SEC-007、SEC-008、PLT-007、PLT-011、ARC-010

## 背景

crypto.md 第 4 节要求密钥目录在 Windows 上断开继承、只给当前用户完全控制，在 Linux 与 macOS 上目录 0700、文件 0600，并由 `doctor` 检查位置与权限（PLT-011），密钥目录与数据目录重合或位于 OneDrive 等云同步目录时警告（PLT-007）。第 8 节要求崩溃转储不得包含进程内存中的明文：Linux 设置 `PR_SET_DUMPABLE = 0`，Windows“关闭本进程的错误报告转储（具体方式 M1 定稿）”。第 11 节把 Windows ACL 的设置方式与测试方法列为待定稿项。

约束与已知情况：

- M0 为了让 CLI 不再间接引入 windows-sys，关闭了 clap 的 color 特性（CHANGELOG）。理由是 Windows GNU 工具链下 windows-sys 需要完整的 MinGW binutils 才能链接；本次实测印证：`cargo +stable-x86_64-pc-windows-gnu build` 编译 windows-sys 0.61.2 报 `error calling dlltool 'dlltool.exe': program not found`，把 rustup 自带的 self-contained 目录加入 PATH 后仍因缺 `as.exe` 失败。D19 把 Windows 目标定为 MSVC 可用的一级平台，CI 用 windows-2022。
- 工作区 `unsafe_code = "deny"`；调用 Win32 的 ACL、WER 接口无法避免 unsafe。
- 不用 icacls 等外部命令作主方案；不自造密码学（与本决定无关）；不引入强 copyleft，依赖须过许可证审计（ARC-010）。
- 开发环境的网络出口受限，没有运行 `cargo deny`；许可证用 deny.toml 白名单对 `cargo metadata` 做了近似核对，以 CI 的 cargo-deny 为准。

考察过的方案与结论见下，细节与数据见调研记录。

- Windows 绑定：windows-sys 0.61.2（MIT OR Apache-2.0，2025-10-06，唯一传递依赖 windows-link 0.2.1）采用；windows 0.62.2 拖入 windows-core 等四个依赖且对本任务无更安全的包装，否决；windows-acl 0.3.0（2021）、windows-permissions 0.2.4（2021）、winapi 0.3.9（2020）均已停更，否决；winsafe 0.0.29 处于 0.0.x、未评估到覆盖所需调用，不采用；手写 `#[link]` FFI 在 GNU 与 MSVC 下都能不借助 dlltool 构建，作兜底。
- Unix：权限位用标准库扩展接口；一两次系统调用用 libc 0.2.191（getrandom 在 Linux 与 macOS 上本就依赖它）；rustix 1.1.6 有安全封装但会新增三个 crate，不采用。
- 崩溃转储（Windows）：实测矩阵显示 SEM_NOGPFAULTERRORBOX 是唯一对结构化异常（访问冲突、栈溢出）与快速失败（abort、`__fastfail`、`RaiseFailFastException`）都有效的措施；只装未处理异常过滤器对 abort / 快速失败无效；快速失败路径下 WerFault 仍被拉起，但未观察到报告、转储与事件日志条目。HKLM 的 LocalDumps 配置下是否仍会落转储没有验证。

## 决策

1. **独立平台 crate。** 新建叶子 crate `clairmap-platform`（不依赖 clairmap-core、clairmap-contracts、clairmap-cli），承载密钥目录权限、进程加固、位置分析。`unsafe` 只出现在该 crate 的 `win.rs` 与 `unix.rs`，其余模块沿用 `unsafe_code = "deny"`；xtask arch 增加白名单扫描，其他位置出现 `allow(unsafe_code)` 即失败。clairmap-core 使用它，并对适配层 re-export `harden_process`；沙箱 worker 直接依赖它。适配层的禁止依赖表加入 `windows-sys`、`windows`、`libc`。
2. **依赖。** Windows：`windows-sys = "0.61"`（`default-features = false`，只开用到的 Win32 特性），仅作为 `cfg(windows)` 的条件依赖；Unix：`libc = "0.2"`，仅作为 `cfg(unix)` 的条件依赖；不使用 windows 高层 crate 与第三方 ACL 封装；不调用 icacls 等外部命令。这撤销 M0“CLI 间接引入 windows-sys”的回避：该约束只在 GNU 工具链下造成实际问题，因此同时规定 **Windows 开发与发布只支持 MSVC 工具链**，在 `cargo xtask ci` 开头检测 host triple 为 windows-gnu 时直接报错并说明原因；README 与 AGENTS.md 同步写明。若日后要求支持 GNU 工具链，改用手写 `#[link]` FFI 实现同一接口。可选的 Windows API（cldapi.dll）用动态加载，避免旧系统（Server 2016 等）上进程无法启动。
3. **Windows 密钥目录。** 目录用 `CreateDirectoryW` 加 SECURITY_ATTRIBUTES 原子创建，描述符为 `O:<当前用户 SID>D:P(A;OICI;FA;;;<当前用户 SID>)`（所有者显式设为当前用户，因为提升令牌的默认所有者是 Administrators）；已有目录用 `SetNamedSecurityInfoW` 以 `DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION` 收紧（会传播到已有子项）。设置之后必须用 `GetNamedSecurityInfoW` 读回验证：DACL 存在、根目录受保护、恰好一条允许 ACE、SID 等于当前令牌用户、掩码含 FILE_ALL_ACCESS、目录 ACE 同时可继承到文件与子目录；其下每个文件与子目录也只能有当前用户这一条 ACE。所有者不是当前用户只给警告。卷不支持 ACL（缺 FILE_PERSISTENT_ACLS，如 FAT32 / exFAT）时设置失败、`doctor` 报 `NO_ACL_SUPPORT`；对可移动介质是否降为警告由产品决定（D3 与 PLT-008 允许密钥目录放 U 盘）。`key export` 等写到任意位置的密钥文件用 `create_private_file`（CreateFileW + CREATE_NEW + 带 DACL）。
4. **Unix 密钥目录。** 目录 0700、文件 0600，创建时用 `DirBuilder::mode` / `OpenOptions::mode`；已有目录递归收紧，遇符号链接拒绝；读回验证模式位、属主等于 geteuid、非符号链接。macOS 的扩展 ACL 暂不检查。
5. **`doctor` 与位置分析。** 密钥目录与数据目录相同或互相包含给出警告（按规范化后的路径组件比较，Windows 与 macOS 不区分大小写）。云同步识别三层叠加、命中任一层即警告、同一提供方合并为一条：环境变量 `OneDrive`、`OneDriveConsumer`、`OneDriveCommercial`；目录名启发式（OneDrive、Dropbox、Google Drive、iCloud Drive、Box、Nextcloud / ownCloud、pCloud / MEGA / Seafile、坚果云、百度网盘、阿里云盘、腾讯微云、macOS 的 Mobile Documents 与 CloudStorage）；Windows 云文件 API `CfGetSyncRootInfoByPath`。环境变量在 OneDrive 从未登录时也存在，所以只命中环境变量是“疑似”，命中云文件 API 才是“已确认”。每个发现项带稳定编码与修复建议，进入 `doctor` 的 JSON。`doctor` 同时只读检测 HKLM 的 WER LocalDumps 配置并给出 `WER_LOCAL_DUMPS` 警告。
6. **进程加固。** 每个可执行文件（CLI、沙箱 worker、GUI 后端）在 `main` 第一行、读取任何密钥之前调用 `harden_process()`；加载 PDFium、ONNX Runtime、SQLCipher 等可能自带崩溃处理的原生库之后再调用一次；函数幂等、不 panic、不写日志，失败只记入报告，由 `verify_process_hardening()` 在 `doctor` 中读回。Windows：`SetErrorMode(原值 | SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX)`（核心措施）+ `WerSetFlags(原值 | NOHEAP | NO_UI | DISABLE_SNAPSHOT_CRASH | DISABLE_SNAPSHOT_HANG)` + 终止型未处理异常过滤器（直接以异常码 `TerminateProcess`，过滤器内不分配内存）。Linux：`prctl(PR_SET_DUMPABLE, 0)` + `setrlimit(RLIMIT_CORE, 0)`；macOS：`setrlimit(RLIMIT_CORE, 0)`。错误模式会被子进程继承，所以启动用户外部程序（PRV-006）必须带 `CREATE_DEFAULT_ERROR_MODE`；Linux 的 dumpable 在 execve 后重置，每个可执行文件各自调用。不使用 WerAddExcludedApplication（写注册表、按 exe 名生效、持久修改系统配置）。
7. **验证要求。** 本决定生效的条件是 CI 与手工验证都通过：(a) 全平台单元测试覆盖判定逻辑；(b) Windows 与 Linux 的集成测试读回权限与进程状态（Windows 部分包括 SDDL 与按受托人计算的有效权限）；(c) Windows 崩溃矩阵测试作为单独的 CI 步骤（**已落实**：3 个 `#[ignore]` 用例由 `cargo xtask ci` 在 Windows 上单独一步运行，命令是 `cargo test -p clairmap-platform --features crash-probe --test crash_matrix -- --ignored --test-threads=1`，约两分钟，CI 里带 `--locked`，GitHub 的 windows-2022 任务因此运行它；基线对照没有观察到 WER 介入时（托管运行器可能关闭了 WER）用例跳过断言并打印提示，首次 CI 运行要看日志里有没有这一行；Unix 的用例没有被忽略，但需要 `crash-probe` 特性，`cargo test --workspace` 不构建它们，也还没有纳入 CI，待 Linux 首次实机验证后再加），要求基线对照下观察到 WER 介入，full 级别下访问冲突与栈溢出不拉起 WerFault、所有方式都没有报告与转储类文件；(d) 发布前在一次性实验机上运行 LocalDumps 金丝雀脚本，确认 full 级别在 DumpType=2 的系统配置下不产生含明文的转储，若快速失败路径仍落转储，则改为评估 `WerRegisterRuntimeExceptionModule` 或在文档中把“管理员开启 LocalDumps”列为不受保护的边界。

## 后果

- 正面：Windows 与 Unix 的权限规则与读回判定集中在一个小 crate，unsafe 集中在两个文件，可审计；创建即带 DACL，无“先创建后收紧”窗口；崩溃的 WER 报告与转储在默认配置下被关掉，崩溃进程不再被拖住约 8 秒；`doctor` 能给出带编码和修复建议的发现；依赖只增加 windows-sys + windows-link（Windows）与 libc（Unix，多数情况下已在依赖树里），许可证均为 MIT OR Apache-2.0（近似核对通过，待 CI 的 cargo-deny 确认）。成本：本机冷构建 windows-sys 约 9 秒（一次性），可执行文件多静态导入 advapi32.dll。
- 负面与限制：windows-sys 成为 Windows 构建的固定依赖，M0 的回避被撤销；Windows GNU 工具链不再受支持（需要在文档与 xtask 中明确）；快速失败路径（Rust abort、C 库的 abort、`__fastfail`）下 WerFault 仍会被拉起，只是默认配置下没有留下报告与转储，HKLM LocalDumps 配置下的行为尚未验证；进程内加固无法抵御整机失陷、管理员、休眠文件与页面文件（与 D3 的安全边界一致）；Linux 上 dumpable=0 会让非 root 进程失去对 `/proc/self` 部分条目的访问，并阻止同用户进程附加调试，开发时需知情；Windows 上用管理员权限运行时目录所有者可能是 Administrators，只给警告；WebView2（GUI，M3）等不由本进程控制的子进程不在加固范围内，GUI 阶段需单独评估。
- 后续工作：新建 crate 并接入 clairmap-core 的 vault 与 doctor、CLI 与 worker 的 main；xtask 增加 arch 规则（禁止依赖、unsafe 白名单、MSVC 检测）；CI 的崩溃矩阵步骤已完成（见决策第 7 条 (c)）；契约里登记 doctor 的发现编码；在 Linux 与 macOS 上首次编译并运行 Unix 部分（本次调研环境无法编译）；实验机上运行 LocalDumps 金丝雀验证；更新 crypto.md 第 4、8、11 节、AGENTS.md、README、CHANGELOG，并在 02-open-decisions.md 立项后补 ADR 编号与 docs/adr/README.md；评估 `WerRegisterExcludedMemoryBlock` 与 `VirtualLock` 对密钥缓冲区的补充保护（SEC-007）、沙箱作业对象上的 `JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION`。

## 补充（2026-12-01，首次 CI 之后：已经正确的密钥目录不再改写权限）

第 3、4 条的“已有目录收紧”在实现里细化为“先检查、后决定”，本决定的结论不变。

- **原因。** 首次 CI 运行在 windows-2022 上，`plt_005_concurrent_creators_of_the_same_master_key_get_exactly_one_winner`（6 个线程同时创建同一个密钥目录里的 `master.key`）之后读取被拒绝，权限检查只报 `ACL_NO_USER_ACE`：目录里有对象的 DACL 中没有当前用户的允许项。原实现的 `ensure_private_dir` 遇到已存在的目录一律收紧：先对目录 `SetNamedSecurityInfoW` 写受保护的 DACL，再把每个子项的 DACL 置空并改为只继承。并发创建时，抢输的线程发现目录已存在，就去改写目录里的子项，而这些子项正是抢赢的线程刚建的私有临时文件和刚用硬链接发布的 `master.key`（两个名字是同一个文件对象）。输家在“赢家建链接之后、删除临时名之前”改写它们的 DACL，临时名中途被删就得到 `NotFound`，被当作“条目消失”跳过，留下的可能是一个半完成的 DACL。不论 Windows 内部怎样分步，根本问题是：目录本来就是对的，输家却去改写别人正在发布的文件的权限。
- **新规则。** 已存在的目录先用 `check_private_dir` 检查。只有检查出“收紧能解决”的发现时才收紧，然后照旧读回验证；没有就不做任何权限写入，直接读回验证。“收紧能解决”的清单只有一份（`clairmap-platform` 的 `code::REPAIRABLE`），与 `clairmap init` 的权限修复共用：Windows 上是 ACL 内容类（`ACL_NO_DACL`、`ACL_NOT_PROTECTED`、`ACL_EXTRA_ACE`、`ACL_NO_USER_ACE`、`ACL_NOT_FULL_CONTROL`、`ACL_DUPLICATE_USER_ACE`、`ACL_DIR_NOT_INHERITABLE`），Unix 上是权限位类（`MODE_TOO_OPEN`、`MODE_NOT_EXACT`），不论级别；`clairmap init` 仍只在全部 `Error` 级发现都在清单里时才修复。所有者不是当前用户、重解析点、嵌套过深、卷不支持 ACL 收紧解决不了，不触发收紧。Unix 的收紧本身与结果不变：不是恰好 0700 / 0600 的权限位照样被收紧，属主自己的目录读不了或进不去、检查走不完时也照旧收紧；Windows 上检查走不完则原样报错，由调用方按瞬时错误重试，不在看不清的时候去改写。
- **并发创建的场景。** 先到者用 `CreateDirectoryW` 带 DACL 原子地建出目录，临时文件也是创建时就带 DACL（`create_private_file`），所以晚到的一方检查时看到的目录与子项都已正确，不做任何写入，先到者的发布不再被打断；读回验证碰到对方临时文件的出现与消失仍按瞬时情况处理（`ensure_key_dir` 的重试与“对方已建好就是已存在”）。权限确有问题的目录（例如带着原来授权的备份 `master.key`）照旧被收紧。
- **验证。** `clairmap-platform` 的集成测试：对已经正确的私有目录再调用 `ensure_private_dir`，目录与其中每个子项的 SDDL（Unix 上是权限位、属主与 ctime）前后完全一致；目录正确而只有子项带多余授权时照样收紧。并发用例在读取失败时把密钥目录与各子项的 SDDL 写进失败信息。提升令牌下（GitHub 托管的 Windows 运行器）的表现以 CI 为准。

## 补充（2026-12-01：Windows 上静态链接 C 运行库）

第 2 条规定 Windows 只支持 MSVC 工具链。这里补充链接方式：C 运行库静态链接。本决定的其他结论不变。

- **原因。** 在干净的 Windows Server 2016 上实测，动态链接 C 运行库的程序起不来，退出码 0xC0000135（找不到 DLL）。MSVC 目标默认动态链接，`clairmap.exe` 导入 `VCRUNTIME140.dll` 与 11 个 `api-ms-win-crt-*.dll`，它们来自 VC 运行库安装包。产品面向安全服务团队，要求拷过去就能跑，不能要求用户先装运行库。
- **做法。** 仓库的 `.cargo/config.toml` 对 `cfg(all(windows, target_env = "msvc"))` 加 `rustflags = ["-C", "target-feature=+crt-static"]`。按 cfg 写，x86_64 与以后的 aarch64 都生效；Linux 与 macOS 不受影响。
- **C 依赖。** `cc` 编译的 C 代码看到 `crt-static` 会改用 `/MT`：`sqlcipher.lib` 的默认库由 `MSVCRT` 变为 `LIBCMT`（`dumpbin /directives` 实测）。openssl-src 构建的 `libcrypto.lib`、`libssl.lib` 不指定默认运行库（`/Zl`），与 `/MT` 兼容。链接时没有 LNK4098（运行库冲突）警告；只有改动前就有的 LNK4099（OpenSSL 的 PDB 找不到）。
- **构建脚本与过程宏。** 不带 `--target` 构建时，这条 rustflags 同样作用于宿主上运行的构建脚本和过程宏。实测它们照常构建、运行。
- **环境变量的坑。** 设置 `RUSTFLAGS` 或 `CARGO_ENCODED_RUSTFLAGS` 会整体取代配置文件里的 rustflags，`+crt-static` 随之丢失。xtask 与 CI 工作流都不设置它们；xtask 的测试检查 `ci.yml` 里没有 `RUSTFLAGS`。
- **防回退。** `cargo xtask ci` 在 Windows 上新增一步（也可单独运行 `cargo xtask crt-static`）：构建登记的产品可执行文件，读 PE 导入表与延迟导入表，出现 `vcruntime*.dll`、`msvcp*.dll`、`ucrtbase*.dll`、`api-ms-win-crt-*.dll` 即失败。登记表在 `xtask/src/crt_static.rs`；工作区里没登记的可执行文件也报错，切片 3 的 `clairmap-worker` 加进来时不会漏检。PE 解析器手写、只读导入目录，不引入新依赖。
- **验证。** 改动前后的导入表对比：改动前 23 个 DLL，其中 12 个是 C 运行库；改动后 C 运行库全部消失，其余系统 DLL 不变。去掉 `+crt-static` 时新检查失败并列出这 12 个 DLL。实机验证（2026-12-02）：用同一链接方式构建的 `clairmap.exe` 在没有 VC 运行库的 Windows Server 2016（14393）上运行了 `init`、`key export`、`key import`、`doctor`、`log query`、`log verify`，全部正常；那一份是切片 2b 的构建，`+crt-static` 经环境变量给出，与本配置等价。
- **代价。** 每个可执行文件各带一份 C 运行库，体积略增；C 运行库的安全更新随产品发版，而不是随 Windows 更新。

## 补充（2026-12-02，用户决定：不能限制访问的卷上允许存放密钥并提醒）

第 3 条里“卷不支持 ACL（缺 FILE_PERSISTENT_ACLS，如 FAT32 / exFAT）时设置失败、`doctor` 报 `NO_ACL_SUPPORT`；对可移动介质是否降为警告由产品决定”一句，
由用户 2026-12-02 的决定改为：

- 这类卷上（Windows 是不支持持久 ACL 的卷；Linux 与 macOS 的判定见 ADR-0033 第 7 节第 6 条）密钥目录与其中的文件照常建出，平台层尽力设一次权限、
  不看结果，把“未能限制访问”的判定交给调用方；不再报错，也不留下“只为拒绝”的错误类型（`PlatformError::NoAclSupport` 已删除）。
- 新建主密钥与 `key import` 时各提醒一次，`doctor` 报警告级 `NO_ACL_SUPPORT`；能限制访问的卷上本 ADR 的规则不变。
- 理由、提醒的时机与文字见 ADR-0033 的“补充（2026-12-02）”。

## 补充（2026-12-02，ADR-0034：沙箱 worker 的转储与 unsafe 位置）

- **unsafe 白名单**：在 `win.rs`、`unix.rs` 之外，增加专放沙箱启动与 worker 自施加的 `sandbox_win.rs`、`sandbox_unix.rs`；其余模块仍是 `unsafe_code = "deny"`，`cargo xtask arch` 检查。
- **撤销“不使用 WerAddExcludedApplication”的取舍**（决策第 6 条）：原理由是写注册表、按可执行文件名生效、持久修改系统配置。技术验证表明它是被攻破的 worker 撤销不了的唯一转储抑制手段（Windows 10、Windows 11、Server 2016 实测：登记后敌意崩溃不留转储、报告与附加文件）；它只写当前用户、只登记 `clairmap-worker.exe`，不动机器级配置。`clairmap init` 登记，`doctor` 与每次消费运行读回，卸载时撤销。主程序 `clairmap.exe` 不登记，仍按本 ADR 做进程内加固。
- **它挡不住机器级本地转储与自动启动的事后调试器**（Server 2016 实测）：配置了其中任一项时，worker 的“不留转储”拿不到，禁用文件解析（ADR-0034 第 7.2 节）。
- **对 worker，“以 SetErrorMode 为核心”降为加固项**：worker 被攻破后能撤销进程内的错误模式；对可信的主进程，本 ADR 的结论不变。
