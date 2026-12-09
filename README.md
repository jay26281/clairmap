# clairmap

本地加密资料库与风险分析工具。按客户项目收集资料（文件、文件夹、监控目录、随手记），在沙箱中解析为统一的文档中间表示，用关键词、正则、YARA、插件和本地模型抽取实体与关系，形成风险发现清单与关系图谱。所有资料加密存放在本机。

- 目标用户：安全服务团队（渗透测试、攻防演练、数据安全评估），兼顾企业自查。
- 平台：Windows 10（22H2、LTSC 2019 / 2021）、Windows 11、Windows Server 2019 及以上（x64）；Linux x86_64（glibc 2.28+）；macOS 14 及以上随后支持。CLI 先行，之后提供桌面 GUI。
- 当前阶段：**M1 CLI 闭环进行中**：已有初始化、项目管理、配置与自检；切片 2 起可以导入文件与文件夹、记随手记（见下面的“快速上手”）。解析、预览、检索与抽取随后续切片加入。

## 文档

| 文档 | 位置 |
|---|---|
| 需求清单（v0.10） | [docs/requirements/01-requirements.md](docs/requirements/01-requirements.md) |
| 测试资料（评测集） | [testdata/](testdata/README.md) |
| 决策记录与 ADR | [docs/requirements/02-open-decisions.md](docs/requirements/02-open-decisions.md)、[docs/adr/](docs/adr/README.md) |
| 规范（导入与对象存储见 [ingest.md](docs/specs/ingest.md)） | [docs/specs/](docs/specs/README.md) |
| 给编码 agent 的说明 | [AGENTS.md](AGENTS.md) |
| 变更日志 | [CHANGELOG.md](CHANGELOG.md) |

## 快速上手（M1 切片 2）

下面的 `clairmap` 是 `cargo build` 得到的二进制（`target/debug/clairmap`），或 `cargo run -p clairmap-cli --`。示例内容都是虚构的；需要状态的命令首次运行时会自动初始化（生成主密钥与客户端身份，并提示密钥文件位置，请备份）。

```bash
# 新建项目（公司全称与简称必填）
clairmap project create --company-name "临澜示例科技有限公司" --short-name 临澜科技

# 导入客户提供的资料：递归，并记下来源。导入只读源文件，不修改、不移动、不删除
clairmap import ./客户资料 --recursive --source "客户提供"

# 导入报告：新增、重复、跳过、失败各多少，原因是什么；@last 是本项目最近一次导入
clairmap batch show @last
clairmap batch show @last --status failed

# 中途被中断（Ctrl-C、断电）？重跑同一条命令即可接着导，已完成的不会重复处理
clairmap import ./客户资料 --recursive --source "客户提供"

# 看文档与它的出处（同一内容只存一份，每次导入追加一条出处）
clairmap doc list --batch @last
clairmap doc provenance <文档ID>

# 随手记：正文从标准输入读，不放在命令行参数里（参数会进 shell 历史与进程列表）
clairmap note add --text - --source "现场访谈" < 访谈记录.txt
clairmap note add --from-clipboard --source "现场访谈"
```

```powershell
# PowerShell 5.1 的管道默认用 ASCII，会把中文变成 ?：先设 UTF-8，再把文件内容交给 stdin
$OutputEncoding = [System.Text.UTF8Encoding]::new()
Get-Content -Raw -Encoding UTF8 .\访谈记录.txt | clairmap note add --text - --source "现场访谈"
```

要点（细节见 [docs/specs/ingest.md](docs/specs/ingest.md)）：

- 导入阶段只读文件字节，**不识别、不解析、不展开**任何内容；内容流式加密后存进对象存储，对象名由内容派生，目录里没有明文哈希与原文件名。
- Windows 上浏览器下载的文件，会自动带出下载来源：核心读取并解析文件的 `Zone.Identifier` 备用数据流（至多 4096 字节，只取下载地址、引用页与安全区域；这是红线 2 的唯一例外，D31）。没填 `--source` 时，`doc provenance` 的来源取下载地址并标注“自动”。下载地址常带令牌，按敏感值对待，不渲染成可点击链接。
- 默认导入隐藏文件（口令常放在 `.env` 一类的文件里），`--skip-hidden` 可以关闭；符号链接、联接点与 Windows 云占位文件不会被跟随或读取；本机的数据目录与密钥目录不会被当作资料导入。
- `--include`、`--exclude`、扩展名名单与 `--max-size` 只是便利筛选，**不是安全控制**；不要把其他本地用户可写的共享目录直接当导入根，先拷到只有自己能写的目录。
- 来自资料的路径、文件名与来源是不可信文本：终端输出会转义控制字符，`--json` 保持原值，由使用方自行转义。

## 开发环境

- Rust stable（由 `rust-toolchain.toml` 指定，含 rustfmt 与 clippy）。
- Windows 只支持 MSVC 工具链（ADR-0026）：安装 Visual Studio Build Tools，勾选"使用 C++ 的桌面开发"。GNU 工具链（`x86_64-pc-windows-gnu`）不受支持，`cargo xtask ci` 检测到会直接报错。
- Windows 上的可执行文件静态链接 C 运行库（`.cargo/config.toml`，ADR-0026 补充），拷到没装 VC 运行库的机器上也能运行。不要设置环境变量 `RUSTFLAGS`，它会整体取代这一配置。
- 项目库是 SQLCipher，OpenSSL 由 openssl-src 从源码构建（ADR-0029）：Windows 需要 Strawberry Perl，并设置环境变量 `OPENSSL_SRC_PERL` 指向其 `perl.exe`；首次构建约 10–20 分钟。
- 桌面界面（`clairmap-gui`，Windows 与 macOS，ADR-0040）的前端要 Node.js（24 或更新的 LTS）：`cargo xtask gui-ui` 安装依赖、检查、测试并构建前端，它也是 Windows 与 macOS 上 `cargo xtask ci` 的一步；npm 不在 PATH 上时用环境变量 `CLAIRMAP_NPM` 指向它（Windows 上是 `npm.cmd`）。只做命令行与核心时可以不装：前端没构建时 `cargo build` 照常通过，界面里只有一张占位页。Linux 上没有桌面界面，不需要 Node.js。
- Git。

```bash
cargo build
cargo xtask ci
```

`cargo xtask help` 列出全部开发任务。常用的几个：

- `cargo xtask ci`：提交前的全量检查（fmt，秒级的 Schema、本体、需求、架构、追溯检查，然后是 clippy、抽取评测的回归检查（几分钟）与 test；Windows 上还有 C 运行库导入检查与崩溃矩阵两步，后者约 2–3 分钟；最后是缩小规模的导入冒烟）。
- `cargo xtask schema`（生成 `schemas/`）、`reqs`（需求文档与验收记录的写法）、`trace`（需求—测试追溯矩阵）、`arch`（架构与安全规则，含 R11、R12 与 `deny.toml` 的 `bans`）。
- `cargo xtask bench-import --files <N> --size-mb <M>`：导入基准，`--files` 上限 5,000,000（与 `import.max_files` 缺省一致）；10 万文件的手工验收结果见 [docs/acceptance/M1.md](docs/acceptance/M1.md)。
- `cargo xtask eval-extract --worker <生产形态的 worker> --check --no-ocr`：抽取评测，按语料标注报各类型的召回与精确率，并与 `testdata/eval/extract-baseline.json` 比较；`cargo xtask bench-extract`：抽取吞吐基准（调试构建的数字不作结论，量的时候用 `cargo run --release -p xtask -- bench-extract`）。
