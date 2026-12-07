# ADR-0040 桌面界面外壳：Tauri 2 窗口加一个薄前端，业务全部走核心的命令注册表

- 状态：已接受（用户 2026-12-06 同意 G1–G6 全按建议开工）
- 日期：2026-12-06
- 决策编号：D101–D106
- 相关需求：PLT-001、PLT-004、PLT-015、PLT-017、PRV-001、PRV-002、ING-015、LOG-007、SEC-006、SEC-011、SEC-012、ARC-005、ARC-007、ARC-010、ARC-014、NFR-007

## 背景

M1 的 CLI 已经能走通“建项目、导入、解析、预览、随手记、查审计”。M3 要做桌面界面（PLT-004：Tauri 2 + WebView2，Windows 先行；PLT-017：macOS 同期）。这一步只做外壳与第一批页面，而且只用已有的命令；图谱（GRF-005）、消歧待审（ERS-008）、命中高亮（PRV-003）依赖抽取、消歧、图谱与检索几个模块，那几个模块在 M2 的线上还在改，本切片不碰、也不做依赖它们的页面。

已有约定里与界面直接相关的：

- 适配层只调用 `clairmap-core` 的公开接口，不直接依赖数据库、对象存储与加密库（PLT-001，`cargo xtask arch` 检查）；命令由同一份定义驱动各个入口，适配层不得单独加命令或参数（ARC-007，command-api.md）。
- 破坏性命令要显式确认，“适配层不得代为确认”的命令要人亲自确认（SEC-011、SBX-004，command-api.md 第 4 节）。
- 预览一律按纯文本转义渲染，不执行脚本、不加载外部资源，零宽与双向控制字符要看得见（PRV-002）；明文不进日志、错误信息与临时文件（SEC-006、红线 1）。
- 界面以普通权限运行（PLT-015）：提升权限的窗口收不到资源管理器的拖拽。
- 依赖的许可证要过审计（ARC-010、ARC-014）；`deny.toml` 的 `bans` 里四个魔数嗅探 crate 一项都不能少（核心不嗅探不可信内容，SBX-001）。

立项时的调研（2026-12-06，本机）：

- 开发机没有 Node.js，WebView2 运行时已装；Tauri 的稳定线是 2.13。
- Tauri 的依赖树里有 5 个 MPL-2.0 的包（`cssparser`、`cssparser-macros`、`selectors`、`dtoa-short` 经 `tauri-utils` 的 HTML 处理而来，`option-ext` 经 `dirs` 而来），没有 GPL、AGPL、LGPL；`tauri-utils` 依赖禁用表里的 `infer`。
- `tauri::generate_context!()` 在编译期读前端产物目录：没有产物时 `cargo build --workspace` 会失败。
- Linux 上的 Tauri 需要 WebKitGTK 一套系统库；需求里 Linux 只有 CLI。

考虑过而没有采用的方案：

- 前端不用框架、不用构建工具（手写 ES 模块）：没有 Node.js 的要求，但六个页面的状态与列表要自己管，类型检查与测试也没有着落。
- 界面起一个 `clairmap` 子进程、读它的 JSON 输出：进度、确认与秘密值的传递都要另做一套通道，而且多一个可执行文件的定位问题；核心本来就是库。
- 每个命令各登记一个 Tauri 命令：与“同一份定义驱动各入口”相悖，命令一多就会和注册表走样。

## 决策

### 1. 前端：Svelte 5 + TypeScript + Vite，npm 管依赖（D101）

1. 前端工程在 `crates/clairmap-gui/ui/`：Svelte 5、TypeScript、Vite，测试用 vitest，类型检查用 svelte-check。
2. 依赖的版本写死：`package.json` 里不写范围，`package-lock.json` 入库，安装只用 `npm ci`。`.npmrc` 写 `ignore-scripts=true`：安装时不运行依赖自带的脚本。
3. 界面文案外置在 `ui/src/lib/messages/zh-CN.ts`，页面里不写硬编码文案（NFR-007）；首发只有简体中文。
4. 前端由 `cargo xtask gui-ui` 构建（`npm ci`、类型检查、测试、构建），它是 Windows 与 macOS 上 `cargo xtask ci` 的一步。npm 的位置取环境变量 `CLAIRMAP_NPM`，没设时用 PATH 上的。

### 2. 界面 crate 与各平台的形态（D102）

1. 新 crate `crates/clairmap-gui`，可执行文件 `clairmap-gui`；在 `xtask/src/arch.rs` 登记为适配层，在 `xtask/src/crt_static.rs` 登记为产品可执行文件。
2. Tauri、tauri-build 与 rfd 只对 Windows 与 macOS 目标生效。Linux 上 `clairmap-gui` 是一个只说“本平台没有桌面界面”就退出的空壳：Linux 的构建与 `cargo xtask ci` 不需要 WebKitGTK，也不需要 Node.js。
3. 不依赖 Tauri 的部分（命令桥、显示规则、安全检查）所有平台都编译、都测试。
4. 分层规则：核心、契约、平台层、worker 与 CLI 都不得依赖界面 crate 与 `tauri`、`wry`、`rfd`；界面 crate 不得依赖 CLI 与 `clap`。
5. 前端没有构建时，`build.rs` 往产物目录放一张占位页，`cargo build`、`cargo test`、`cargo clippy` 不因为没装 Node.js 而失败；占位页只在产物目录里没有 `index.html` 时写。

### 3. 界面怎样调用核心（D103）

1. 进程内调用。前端只有一个通用入口 `run_command(规范名, 参数, 进度标记)`，转给核心的命令注册表执行，入口记为 `gui`（审计的 `via`）。界面不为业务登记别的命令，也不给命令加参数。
2. 另有两个与业务无关的进程内命令：`display_rules`（显示安全的字符范围，取自核心的 `text` 模块，前端启动时取一次）与 `pick_paths`（系统的文件 / 文件夹选择框，只返回用户选中的路径）。
3. 只供适配层自己用的命令（注册表里标了不对外的）前端调不到；未知命令、参数不合的调用按用法错误返回，不回显参数值。
4. **确认在 Rust 一侧**：破坏性命令与“需要人确认”的调用由 Rust 弹系统对话框，展示核心给出的确认文本；前端传来的 `yes` 一律丢掉，页面里的脚本代答不了。只有明确点了“确认执行”才算同意，关掉对话框与按 Esc 都是取消。
5. **进度**经 Tauri 事件推给前端：只有阶段与计数，没有路径与名称；同一阶段内限制频率，阶段变化一定送达。进度标记只能是普通标识符。
6. **长树确认**（ADR-0036 D62）弹系统对话框，三个选择：继续、暂缓这个压缩包、本次都继续；没人回答就继续。
7. 核心的一次性提示（如新生成了主密钥）与注册表声明的下一步建议随结果交给前端呈现。
8. 每次调用建一个 `Engine`：目录位置按环境变量与默认位置解析，与 CLI 相同；界面进程启动时与 CLI 一样先做进程加固。

### 4. 新依赖的许可证与禁用表（D104）

1. 5 个 MPL-2.0 的包（`cssparser`、`cssparser-macros`、`selectors`、`dtoa-short`、`option-ext`）在 `deny.toml` 里按 crate 单独放行，同时登记在 `xtask/src/licenses.rs` 的 `DOCUMENTED_EXCEPTIONS`；MPL-2.0 不进全局允许表。MPL-2.0 是按文件的弱 copyleft：不改这些 crate 的源码就没有额外义务，分发时带上许可证文本与源码获取方式，随发布包的第三方声明一起处理。
2. `infer` 留在禁用表里，只加 `wrappers = ["tauri-utils"]`，并登记在 `licenses.rs` 的 `DOCUMENTED_WRAPPERS`：`tauri-utils` 用它判断程序内嵌的前端资源的类型，碰不到资料文件。界面不开 `asset:` 协议（`protocol-asset` 特性），测试把关。别的 crate 再依赖 `infer` 仍然失败。
3. npm 依赖按 `package-lock.json` 检查，放在 `cargo xtask arch` 的许可证检查里（不需要 Node.js，所有平台都跑）：
   - 随界面分发的包（锁文件里没有 `dev` 标记的）的许可证必须在 `deny.toml` 的 `[licenses] allow` 里，与 Rust 依赖用同一张表；
   - 只在构建时用的包不得是 GPL、AGPL、LGPL 一类强 copyleft，其余许可证（如 MPL-2.0 的 lightningcss）可以：它们不进发布产物；
   - 每个包都要有许可证字段，来源必须是 npm 官方仓库，带 `sha512` 完整性哈希；
   - `.npmrc` 必须有 `ignore-scripts=true`。

### 5. 首批页面与范围（D105）

1. 六页，都只用已有命令：
   - 项目：`project.list`、`project.create`、`project.use`；
   - 导入：选择或拖入文件与文件夹，`import`，显示批次报告；
   - 解析进度：`parse.status`、`parse.run`，失败与暂不支持的清单；
   - 文档：`doc.list` 分页；`doc.show` 的结构化纯文本预览，按页 / 工作表 / 幻灯片分组，表格画成网格，每块带定位信息（PRV-001）；
   - 随手记：`note.add`（输入或取剪贴板）；
   - 审计日志：`log.query`，按范围、动作、入口、结果、时间筛选（LOG-007）。
2. 顶栏有遮挡模式开关：读写配置键 `display.mask_secrets`，切换记入审计（SEC-012）。
3. 预览的文字只经一个组件 `SafeText` 渲染：一律是文本节点，零宽、双向控制与其他不可见字符换成看得见的转义写法（PRV-002）。前端不用任何“把字符串当 HTML”的接口，测试扫描源码把关。
4. 本切片不做：图谱、消歧待审、命中高亮、凭据的遮挡与揭示（等实体页面）、口令输入、虚拟滚动、托盘、安装包与自动更新、macOS 上的验证。

### 6. WebView 里的明文暴露面（D106）

1. 主窗口用无痕模式：不落缓存、表单记录与站点数据。
2. WebView 的用户数据目录放在只有当前用户能访问的私有目录下；建不成私有目录时提醒一句、照常使用。
3. 内容安全策略：`default-src 'none'`，脚本、样式、图片、字体只允许程序自带的，连接只允许 Tauri 的进程内通道；没有 `unsafe-inline`、`unsafe-eval`，没有任何远程来源。
4. 主框架只能停在程序自带的页面上，别的地址一律拦下；不许开新窗口，不许下载；不装浏览器扩展；不注入全局的 Tauri 对象；权限清单只给主窗口“监听事件”一项，不授予任何插件权限与远程来源。
5. 应用清单写 `asInvoker`，不请求管理员（PLT-015）。
6. 已知缺口：预览的明文会进入系统的 WebView2 渲染进程，那个进程的崩溃转储不归本程序的进程加固管。按“防护的边界”（ADR-0034），这不是本程序成为突破口的途径，记录在案，不另做处理。

## 后果

- 命令、参数、确认规则与审计入口都在核心，界面加页面不需要动核心；以后的 MCP 与本地 API 可以沿用同一个桥的做法。
- Windows 与 macOS 的开发机和 CI 多了 Node.js 的要求（`cargo xtask ci` 要构建前端）；Linux 不受影响。GitHub 工作流在 Windows 任务里装 Node.js。
- 依赖多了约两百个 Rust 包（只在 Windows / macOS 目标上）与九十多个 npm 包（进发布产物的只有 Svelte 运行时与 `@tauri-apps/api` 等少数几个）。漏洞审计的范围相应变大；npm 依赖的漏洞审计（`npm audit` 需要联网）不在 `cargo xtask ci` 里，随发布流程处理。
- 发布时要带 MPL-2.0 与其他第三方许可证的声明：随安装包切片做。
- 前端的类型（`ui/src/lib/commands.ts`）是照命令输出手写的，不是从 `schemas/` 生成的：契约变了要手工跟上。命令名有测试把关（前端用到的命令都得在注册表里），字段没有。从 Schema 生成前端类型是后续工作。
- 后续工作：口令输入页、凭据的遮挡与揭示、图谱与待审页面、命中高亮、大文档的虚拟滚动、单实例、安装包、macOS 上的构建与验证、〔D〕类验收。

## 实现回写（2026-12-06）

外壳与首批页面实现完成后的核对。只列与原稿不同、原稿没写到或实现时定下的地方。

1. **版本**：Tauri 2.13（特性只开 `wry`、`custom-protocol`、`common-controls-v6`，关掉缺省特性）、tauri-build 2.8、rfd 0.17；Svelte 5.59、TypeScript 6.0、Vite 8.3、vitest 5.1、`@tauri-apps/api` 2.12。锁文件里 97 个 npm 包。
2. **WebView 数据目录的位置**：`%LOCALAPPDATA%\clairmap.gui\webview`（Tauri 按应用标识给的本机应用数据目录），不在核心的数据目录里：界面要在第一条命令之前、还不知道核心的数据目录能不能用的时候就建窗口。窗口是无痕模式，这个目录里不落预览内容。
3. **系统对话框用 rfd**，不用 Tauri 的对话框插件：插件要给前端授权，而确认框必须只在 Rust 一侧。Windows 上自定义按钮文字要 v6 的公共控件（清单里已声明）；系统退回成“确定 / 取消”“是 / 否 / 取消”时也按同样的含义处理。
4. **拖入的文本转随手记没有做**（ING-015 的第三项）：Windows 上 Tauri / wry 只把文件拖放交给程序，文本拖放到不了前端（要放开 WebView 自己的拖放处理，那样文件的路径又拿不到）。随手记页面有“取剪贴板”作为替代。留待后续，ING-015 的这一项待验收。
5. **口令**：界面不问口令（`ask_password` 返回空）。加密文档记为“等待口令”，解析页面提示用 `clairmap password add` 提供；口令输入页是后续工作。
6. **遮挡模式**：开关只切换配置并记审计。目前没有页面显示凭据类的值（实体页面还没有），所以没有可遮挡的东西；审计日志的详情与文档预览不按凭据处理。SEC-012 的界面部分随实体页面完成。
7. **没有做单实例**：同时开两个窗口各自调用核心，靠核心已有的库锁与任务认领保证不冲突，但两个窗口的进度互相看不到。单实例是后续工作。
8. **开发树里要解析还需两步**：worker 必须在 `<程序目录>/runtime/` 下，而且 `clairmap init` 要给这个目录授过运行时的读取权限。直接跑 `target/<profile>/clairmap-gui.exe` 时没有这个目录，导入照常成功，解析报 worker 不可用并给出提示。试用时要把程序复制到 `target` 之外再摆 `runtime/`（做法见 AGENTS.md）：在 `target/<profile>/` 下建 `runtime/` 会让同目录的 `clairmap`（CLI 端到端测试用的那个）导入后自动解析、展开压缩包，`import_e2e` 的计数随之失败，本切片自查时踩到过。安装包切片会把它摆好。
9. **图标是占位的**（三个相连的节点），正式图标随产品视觉定。
10. **前端的调用收口**：`invoke`、`listen` 与 `@tauri-apps/` 只出现在 `ui/src/lib/ipc.ts`，`runCommand` 只出现在 `ipc.ts` 与 `commands.ts`（测试把关），页面经 `commands.ts` 里按命令写好的函数调用。
11. **npm 依赖的检查位置**：与决策第 4 节第 3 点一致，在 `cargo xtask arch` 里；`cargo xtask gui-ui` 在安装前再查一遍锁文件的写法。
12. **C 运行库静态链接（ADR-0026 补充）**：tauri-build 2.8 缺省会自己改链接参数，只静态链接 vcruntime、把 UCRT 改成动态的 `ucrt.lib`，`clairmap-gui.exe` 于是导入 `api-ms-win-crt-*.dll`，`cargo xtask crt-static` 不通过。`build.rs` 用 `WindowsAttributes::static_vc_runtime(false)` 关掉它，由 `.cargo/config.toml` 的 `+crt-static` 统一决定；改完后导入表里没有 C 运行库，窗口照常启动（WebView2 的静态加载器 `WebView2LoaderStatic.lib` 也随之链接静态的 UCRT）。
13. **GitHub 工作流**：Windows 任务在 `cargo xtask ci` 之前装 Node.js 24；Linux 任务不变。macOS 还没有 CI 任务。
14. **验证过的**（Windows 10 22H2，调试构建，临时的数据目录与密钥目录，测试资料取自 `testdata/`）：启动窗口；建项目并设为当前；经文件选择框导入 3 个文件（含一个 zip）；解析进度到完成（8 个任务，含 zip 的子文档，沙箱 L3）；文档列表；CSV 预览（表格网格、定位信息）与 zip 预览（成员清单、查看子文档）；记一条随手记；审计日志里项目事件的入口都是 `gui`，条数与按动作筛选的结果同 `clairmap log query` 一致；遮挡模式开、关各一次，各有一条审计。另用含内联脚本、外部脚本与样式、图片、内嵌框架、跳转与控制字符的 html、md 样本看过预览（PRV-002）：没有执行、没有跳转，样本里的地址指向本机临时起的监听，监听一条请求都没收到，控制字符按转义写法显示。细节见 `docs/acceptance/M3.md`。
15. **没有验证的**：从资源管理器拖入文件与文件夹（拖放事件的处理写了，没有在真窗口里拖过）；文件夹选择框返回的路径；破坏性命令的确认框与长树确认框（页面没有用到破坏性命令，桥的逻辑有单元测试，系统对话框本身没点过）；标准用户与管理员账户下的拖拽（PLT-015 的〔D〕）；Windows Server；macOS 上的构建与运行。这些记在 `docs/acceptance/M3.md`，结果为待验收。
