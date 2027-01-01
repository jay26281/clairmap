# 导入与加密对象存储规范 v1（初稿）

> 对应需求：ING-001–008、ING-010–012、NTE-001、NTE-002、SEC-004、SEC-006、SEC-011、LOG-001、LOG-004、NFR-001、NFR-002、NFR-005、NFR-006、ARC-005、ARC-007、ARC-009、PLT-018、PRJ-006、SBX-001、PRS-005。
> 决策：D29–D34（ADR-0032；D31 于 2026-11-30 获用户批准，Zone.Identifier 是红线 2 的唯一例外，见第 9 节）；第 17 节的性能目标沿用 D189 的数字，按 D202 改用默认关闭数据库内存保护的配置验证；NTFS 备用数据流的收入见 ADR-0036 D67（第 9.1 节）。Schema：`cli.import-params`、`cli.import-report`、`cli.batch-list-params`、`cli.batch-list`、`cli.batch-show-params`、`cli.doc-list-params`、`cli.doc-list`、`cli.doc-show-params`、`cli.doc-detail`、`cli.doc-provenance-params`、`cli.doc-provenance`、`cli.note-add-params`、`cli.note-add-result`。
> 本文描述概念与规则，字段级定义以 `schemas/` 为准，二者冲突时修正文档。命令与输出的形态见 command-api.md 第 12 节，表见 storage.md 第 6.3.2–6.3.4 节，对象文件格式见 crypto.md 第 6 节与 ADR-0025，审计事件见 log-events.md。
> 实现：`crates/clairmap-core/src/modules/ingest/`、`modules/note/`、`infra/vault/`、`infra/jobs.rs`；源文件的访问在 `crates/clairmap-platform/src/source.rs`（unsafe 封装在 `win.rs`、`unix.rs`）。

## 1. 目标与边界

用户把文件、文件夹或一段文字交给 clairmap；clairmap **在不识别、不解析、不展开任何内容的前提下**（Windows 的 Zone.Identifier 元数据流是唯一例外，第 9 节）流式算出内容哈希、判重、加密写入对象存储、记录批次与出处，并给出导入报告。中途被杀掉（或断电），重跑同一条命令就能接着导（ING-012）。

本规范不包括：压缩包展开（ING-009）、文档解析与预览（PRS-*、PRV-*）、检索（SCH-*）、监控目录（ING-013，M2）；笔记编辑与版本追加见第 12.6 节（NTE-003，切片 10b 设计）。新文档入库时在同一事务里入队一个 `parse` 任务（第 8.4 节），消费者见 sandbox.md 第 14 节。

### 1.1 红线 2 的白名单

不可信文件的识别、解析、展开只能在沙箱 worker 里进行（SBX-001）；沙箱 worker 与解析任务的消费见 sandbox.md，导入阶段核心进程只做下面这些事。

| 允许 | 禁止 |
|---|---|
| `lstat`；以只读方式打开普通文件；读取字节；SHA-256；AEAD 加密（`infra/crypto/object`）；对文件名与扩展名做字符串比较（扩展名筛选、glob 匹配）；Windows 上读 `Zone.Identifier` 单流并按第 9 节解析（至多 4096 字节，红线 2 的唯一例外，D31）；Windows 上枚举普通文件的备用数据流、只读打开并读取它们的字节（第 9.1 节；只读字节、不解析，不在例外里）；笔记文本的转码（BOM、UTF-8、GB18030 回退，只作用于用户自己交来的文本） | 魔数嗅探与按内容识别类型（`deny.toml` 的 `bans` 禁用 `infer`、`tree_magic_mini`、`file-format`、`magic` 四个 crate）；列压缩包目录；解码图片、XML、JSON；解析 `.lnk` 与 `.url`；Windows Shell API（`SHGetFileInfo`、缩略图、`IShellItem`、`ShellExecute`）、`xdg-open` 与 `open`（它们按内容或扩展名触发处理程序）；访问任何外部资源（PRS-005） |

**哪些由机器把守**只有三类：① `deny.toml` 的 `bans` 禁用上面四个魔数嗅探 crate，`cargo xtask arch` 检查这四项一直在清单里、没有被 `wrappers` 放行（有人删掉或放宽就失败）；② xtask R11：导入与随手记的非测试代码不直接访问文件系统（含 `Path::is_symlink`）、不启动子进程，Zone.Identifier 的解析函数只有一处调用点（第 16 节）；③ R12：`encoding_rs` 与网络类型的位置。禁止清单里其余各项（列压缩包目录、解码图片与 XML / JSON、解析 `.lnk` 与 `.url`、Windows Shell API）没有逐项的机器检查，靠代码评审与依赖评审；`xdg-open`、`open` 只能经子进程启动，被 R11 挡在这两个模块之外。

### 1.2 扩展名筛选不是安全控制

`import.allow_extensions`、`import.deny_extensions`、`--include`、`--exclude` 与 `--max-size` 只是便利筛选：改个扩展名就能绕过，文件内容从不被检查。它们的作用是少导入不想要的东西，**不能用来“防止”某类文件进库**；某类文件进了库之后的安全由沙箱解析负责（SBX-*）。帮助与用户文档都要这样写。

### 1.3 对其他本地用户可写的投递目录不安全

打开文件时没有 `openat` 式的逐级保护（std 不提供）；打开之后复核句柄与最终路径（第 7 节）把窗口缩小到“同一路径在复核前后被换掉”，威胁模型是**已落盘的静态资料**。因此**不要把共享的、其他本地用户可写的目录**（跳板机上的公共投递目录、`/tmp`、`C:\Users\Public`）直接当导入根：先拷到只有自己能写的目录再导入。`cap-std`、`openat2` 的评估保留在切片 3，作为独立小项，不并入沙箱。

## 2. 标识与派生

标识用项目 ID 密钥（crypto.md 第 3.4 节）做 HMAC，所以共享项目密钥的两端对同一份内容得到同一个 `document_id`（ING-003、ARC-009）。

| 对象 | 公式 | 说明 |
|---|---|---|
| `sha256` | SHA-256(明文) | 展示与导出用，只存加密库，不进对象路径与文件名 |
| `object_id` | HMAC-SHA256(项目 ID 密钥, `sha256` 的 32 字节原始值) | ADR-0025；对象文件名是它的 64 位小写十六进制，也是对象块的关联数据 |
| `document_id` | `doc_` + hex(`object_id`)[0..32] | 内容级 ID（一份内容一个文档），两端一致 |
| `batch_id`、`note_id`、`version_id`、`task_id` | UUIDv7 | 批次 ID 的前缀只有约 65 秒的时间精度，所以批次的指定方式同时接受随机后缀与 `@last`（第 10.6 节） |
| `provenance_id` | `prv_` + hex(HMAC(id_key, `"prov"` ‖ 0x00 ‖ `batch_id` ‖ 0x00 ‖ 源文件绝对路径的编码字节))[0..32] | 批内确定，所以续导幂等；笔记用 `"note"` ‖ 0x00 ‖ `note_id` 代替路径 |
| 成员出处的 `provenance_id` | `prv_` + hex(HMAC(id_key, `"member"` ‖ 0x00 ‖ 容器文档 ID ‖ 0x00 ‖ 关系 ‖ 0x00 ‖ 名称的无损字节 ‖ 0x00 ‖ 同名序号))[0..32] | 展开是按内容做的，成员出处不依赖批次（ADR-0036 D61 第 3 点）：重新解析同一个容器、解析器升级、补了口令之后都不会生出重复的出处；两台设备各自展开同一个容器得到相同的 ID |
| 备用数据流出处的 `provenance_id` | 同文件出处的公式，路径换成“宿主文件绝对路径的编码字节 ‖ `:` ‖ 流名的编码字节” | 批内确定，续导幂等（第 9.1 节）；宿主路径与流名合成一个键，与宿主自己的出处不同 |
| `item_key` | 同上的 32 位十六进制（不带 `prv_`） | 批内条目键 |
| `request_key` | hex(HMAC(id_key, `"req"` ‖ 0x00 ‖ 规范化请求 JSON))[0..32] | 判断“同一个导入请求”（第 5.6 节） |

- 字段之间用 0x00 分隔，与 ontology.md 第 3 节一致，不改既有 ID 公式；`HmacIds::labelled` 遇到标签或任何部分含 0x00 就返回错误，**不静默拼接**（否则 `["a\0b"]` 与 `["a", "b"]` 同一个输入串）。路径取 `OsStr::as_encoded_bytes()`：Unix 是原始字节，Windows 是 WTF-8，都不含 0x00。
- 成员出处 ID 里的“名称的无损字节”是**容器里存的字节**：有 `name_raw` 时用它（GBK、CP437、UTF-16 存的名称都带原始字节，不只是解码有损时），否则是解码后名称的 UTF-8 字节——同一个成员不管用哪个版本的解码规则，ID 都一样。这一段允许含 0x00（UTF-16 存的名称）：它后面只有不带前导零的十进制同名序号，切分是唯一的。
- “源文件绝对路径”是**用户给的根形式加相对路径**（去掉 Windows 的 `\\?\` 前缀），不是规范路径。同一个文件经两种写法的根（比如符号链接根与它的目标）导入得到不同的出处 ID，但 `document_id` 相同。
- 项目 ID 密钥不同则全部 ID 不同；没有这把密钥就无法由文件内容算出对象 ID，所以对象目录与文件名里既没有明文哈希，也没有原文件名（ING-003）。已知答案测试含“不同切分得到不同 ID”的反例。

## 3. 对象存储（`infra/vault`）

### 3.1 布局

```text
<项目目录>/
  objects/ab/cd/<64 位十六进制 object_id>   最终对象（ADR-0025 v1：39 字节头部 + 64 KiB 块）
  staging/<UUIDv7>.tmp                       暂存（只含密文），写入期间持有独占锁
```

- 暂存在 `objects/` 之外：`project_size` 与销毁记录的对象计数只统计 `objects/`。
- `Vault::open` 要求项目目录与 `project.key` 存在，用**非递归**的 `create_dir` 补建 `objects`、`staging`；之后只用非递归的 `create_dir` 建 `ab`、`cd` 两级。`objects` 不见了就返回 `ProjectGone`，所以项目被删后不会被重建；只有缓存里的一级分片目录被外部删除（`objects/` 还在）时才会从该一级目录起重建一次（第 3.2 节第 5 步）。
- 对象密钥取 `ProjectKeys::object_key()`，`key_id` 取 `dek_id`；`ing_object.key_id` 记录每个对象头部的密钥 ID，DEK 轮换（SEC-010，M2）据此找需要重加密的对象，`object_id` 不变。

### 3.2 写入协议

`store_stream(id, reader, expect, mode)` 与 `store_bytes(id, bytes, mode)`；`mode` 为 `Normal` 或 `Replace`：

1. 在 `staging/` `create_new` 临时文件（Unix 权限 0600）并 `try_lock` 独占，写入期间持有；
2. 边读边加密（`encrypt_stream`），同时用 `HashingReader` 重算 SHA-256 与字节数，缓冲是 `Zeroizing`；
3. SHA-256 与长度必须等于调用方给的 `Expect`，否则删临时文件，返回 `SourceChanged`；
4. `sync_all`；
5. 建分片目录（非递归，已建目录有缓存）：新建一级目录就对其父目录 fsync，自下而上，之后才发布；缓存里的一级目录被外部删除（建二级目录时得到 `NotFound`）时，清缓存、从一级目录起重建一次再继续；`objects/` 本身不在仍是 `ProjectGone`，不重建；
6. **用硬链接发布**（与 `keystore/files.rs` 的 `publish_with` 同一机制）：`hard_link(暂存, 最终)` 成功则删暂存名；目标已存在（`AlreadyExists`）时 `Normal` 返回 `existed = true` 并丢弃暂存文件，**永不覆盖**；`Replace` 先删除坏对象再链接。Windows 的共享冲突与拒绝访问（杀毒软件与搜索索引扫描新文件是常见原因）按 20 / 50 / 100 / 250 / 500 ms 退避重试五次，用尽后仍是共享冲突（32）或锁冲突（33）的返回 `Locked`（被别的程序占用，不是 `Io`，也不是损坏），仍是拒绝访问（5）的按普通 `Io` 返回；
7. **降级**：只有确认文件系统不支持硬链接（FAT、exFAT、部分 FUSE）才降级为“检查目标不存在后 `rename`”。这时发布**不原子**：两个进程恰好同时发布同一个对象，后者可能覆盖前者；因为同一对象 ID 的内容等价（内容寻址），只影响恰好在读它的并发读者，不影响正确性。其他失败（权限、磁盘满）原样返回，不悄悄降级；
8. Unix 对最终父目录 fsync。Windows 没有目录 fsync，见第 3.3 节的假设；
9. 任何失败都尽力删除暂存文件；错误分类为 `StorageFull`、`Io`（带 `ErrorKind` 与系统错误码，不含路径）、`SourceRead`（读源文件失败，条目级）、`Locked`（对象文件被别的程序占用，只在 Windows 上由系统错误码 32、33 产生，`Display` 是固定文案、不含路径，条目级）、`SourceChanged`、`Integrity`、`ProjectGone`。

暂存文件的锁在发布前释放（Windows 的锁是强制的，持锁期间读者读不了发布后的同一个文件）；释放到链接之间只有毫秒级（Windows 的共享冲突重试最多约 0.9 秒），而清扫只处理修改时间早于阈值（60 秒）且拿得到锁的文件，所以不会误删。

### 3.3 崩溃一致性：保证与假设

**数据库提交一定在对象发布之后。** 因此进程被杀（`kill -9`、崩溃）最多留下两类垃圾，都无害：

- **暂存文件**：下次导入开始时清扫；
- **孤儿对象**：完整对象在盘上而库里没有行；再次遇到同内容时完整校验，通过才沿用（第 3.5 节）；`check` 报告它们。孤儿目前只报告；10b 的回收设计见第 3.6 节。

于是“库里有行则对象在盘上”在进程崩溃下成立，**但断电不在这一保证之内**，它依赖下面的假设：

| 假设 | 内容 | 失效时的对策 |
|---|---|---|
| fsync 语义 | `sync_all` 返回后文件内容已持久化；Unix 上目录 fsync 使目录项持久化 | 无（硬件与驱动撒谎不在威胁模型内） |
| Windows 的元数据日志 | Windows 没有目录 fsync；硬链接与新建目录的持久性依赖 NTFS、ReFS 的元数据日志（保证目录结构一致，但断电后**最近一组目录项可能丢失**） | 续导时复核最近 2048 个已完成条目的对象（`RESUME_RECHECK`）；`check` 全量复核任何位置的缺失；测试删除最近一组对象与目录来模拟 |
| FAT 类卷 | FAT、exFAT 没有元数据日志，且不一定支持硬链接 | **不保证**；数据目录应放在 NTFS、ReFS 或 Linux 的日志文件系统上（用户文档写明） |

调用方（导入流水线）的数据库提交在第 8.2 节；崩溃点表见第 10.4 节。

### 3.4 读取与校验

- `read_to_vec(id, max_len)`：解密整个对象到内存，**认证全部通过才交出明文**，出错时已解出的部分在丢弃时清零；只用于小对象。流式读取只在测试里存在：ADR-0025 要求出错时丢弃已输出的内容，不能只靠文档约束，按范围读取见 sandbox.md 第 9 节。
- `verify(id)`：解密并认证每个块，不保留明文，返回明文字节数；损坏、截断、被改名（对象 ID 不符）、被篡改都是 `Integrity`，文件不存在是 `Missing`；被别的程序占用（Windows，按第 3.2 节的间隔重试后仍是共享冲突或锁冲突）是 `Locked`，**不是损坏**。
- `verify_digest(id)`：同 `verify`，并流式算出明文 SHA-256，用于 `check` 的深度模式核对库里记录的哈希与大小。
- `check_cheap(id, size) -> Health { Ok(key_id) | Missing | Damaged | Locked }`：文件存在、是普通文件、头部魔数 / 版本 / 套件合法、由密文长度推出的明文长度等于 `size`。一次元数据加 39 字节头部，**不解密**，所以发现不了“长度不变的内容篡改”（那要 `verify`）。读不了（权限等）按 `Damaged` 处理：调用方会重写，重写失败会得到明确的错误。被别的程序占用（Windows 共享冲突 32、锁冲突 33，重试后仍冲突，含读头部时遇到别的进程加的字节范围锁）是 `Locked`：既不能说它健康，也不能说它损坏，调用方**不得为它重写对象**，导入按条目级 `failed(locked)` 处理，重跑即可（第 3.5 节）。

### 3.5 复用与自愈

复用已有对象前必须校验：

- 库里**有**文档行的重复项做 `check_cheap`：通过则复用；`Missing` 或 `Damaged` 按新内容重写（`Replace`），计入 `repaired`（自愈）；
- 库里**没有**行而对象文件在（孤儿）做完整 `verify`：通过才沿用，失败则 `Replace`；
- 对象文件被别的程序占用（`check_cheap` 得 `Locked`，或完整校验得 `VaultError::Locked`）：**既不复用也不重写**，对象原封不动，该条目记 `failed(locked)`（条目级失败，不是致命错误），放开后重跑即可；随手记遇到时是 `CONFLICT`，提示稍后重跑（command-api.md 第 12.6 节）；
- 完整校验全部重复项放在 `check` 的深度模式与 `doctor`，不在导入里做（读 100 GB 密文代价不可接受）。

### 3.6 暂存清扫、孤儿与一致性检查

- `sweep_staging(60 秒)` 只在导入开始时做一次：只处理名称为 `<UUID>.tmp` 的普通文件（`lstat` 判断，不递归、不跟随链接），**先 `try_lock` 成功才删**（别的进程仍在写的暂存文件拿不到锁）；失败不影响导入。60 秒的门槛只是 `try_lock` 之外的第二道防线（锁在发布前释放到 `hard_link` 之间只有毫秒级），被杀之后下一次导入（通常一分钟以后）就能清掉半截暂存文件，不必等一小时。
- `scan_ids()` 惰性遍历 `objects/`，只产出名称是 64 位小写十六进制、且前两字节与所在分片目录一致的普通文件。
- `ingest::consistency(session, Depth::{Quick, Deep})` 与 `ing_document` 对账，得 `orphans`（盘上有而库里无）、`missing`（库里有而盘上无）、`damaged`：`Quick` 对每个文档做 `check_cheap`，`Deep` 逐个 `verify_digest` 并核对 SHA-256 与大小。被别的程序占用而暂时读不了的对象（`Locked`）报告里没有“暂时未能检查”一栏，保守地记入 `damaged`（`Deep` 里读不了的同理）：它只表示这次没能确认健康，不是判定损坏，放开后再查即可。文档按键集分页扫描，内存与文档总数无关；报告里只有文档 ID 与计数。本切片只在测试与续导里使用，接入 `doctor` 在切片 11，所以目前**没有独立的 `check` 命令**；本规范与其他文档里说的 `check`（快速 / 深度）都指这个一致性检查。

10b 设计（ADR-0048 D163）：`doc delete` 注销文件出处，`note delete` 注销笔记身份及其版本，确认后相应资料的普通读取立即失效，不设回收站。子件按有效父子出处边重算可达；独立文件出处、其他活父链或当前笔记仍有支持时不能连带删除。仅剩保留的历史版本时，对象仍留存但不进常规检索。显式删除子件不能被仍在库的父容器后续自动解析复活；也不改写父容器或外部原文件。派生失效与事实及审计同事务，已提交的删除不等物理回收。

`doc gc` 是独立、有界、可重试且先记账的项目写操作。普通文件的发布、读者持有对象及回收使用同一跨进程门控，unlink 前重验活引用、历史版本、恢复保留与发布者。只扫符合对象布局或受控密文暂存命名的普通文件，不跟随链接；失败的待办留待重试。回收不是密钥销毁，也不承诺清除备份。完整审计与阶段见 ADR-0048 和 log-events.md。

### 3.7 与项目生命周期、销毁的关系

- 销毁（SEC-011）：`project delete` 先删 `project.key`，对象立即不可解，无需单独处理对象；销毁记录的计数与清单摘要见 command-api.md 第 10.7 节（摘要只含路径与大小，**不扩展到对象内容哈希**，D32）。
- 导入期间项目被删除：每组提交前 `stat` `project.key` 与 `objects/`，缺失即 `ProjectGone` 致命；`Vault` 不递归建目录，所以不会把删掉的项目重建出来（第 15 节）。

## 4. 项目库的表

迁移 `ing` v1、`nte` v1、`job` v1，聚合顺序 `aud`、`job`、`ing`、`nte`；表的列、索引与同步类别见 storage.md 第 6.3.2–6.3.4 节，模块聚合顺序见第 6.5 节，同步规则见 sync.md 第 5 节。切片 5 起 `ing` 加迁移 v2（`0002_children.sql`）：`ing_provenance` 加可空列 `parent_document_id`（所在容器的文档）与 `relation`，以及索引 `ing_provenance_parent`。要点：

- 同一内容只有一个 `ing_document` 与一个对象；每次“出现”是一条 `ing_provenance`（带批内遍历序号 `ordinal`）。
- `ing_batch`（身份）、`ing_provenance`、`ing_document` 是 S 类（同步）；`ing_batch_run`（本机运行结果）、`ing_item`（批内条目）、`ing_object`（本机对象文件事实）、`job_task` 是 L 类（本机状态，不同步、不随项目导出）。
- 没有自增整数与单列整数主键；跨表引用全是文本 ID，一致性靠应用层与 `check`；枚举型文本列（`kind`、`state`、`method`、`entry`、`status`、`reason`）**不加 `CHECK`**，所以新增取值不需要改表。
- `ing_provenance.parent_document_id`：成员出处（`method = member`，容器内展开出来的子文件）是所在容器的文档，备用数据流出处（`method = stream`）是宿主文件的文档；这两种出处必填，其余为空。`relation` 是 `archive_member`、`attachment`、`embedded_object`、`embedded_image`（`stream` 出处恒为 `stream`）。不建外键（同步时按文档 ID 合并）。
- `ing_batch.kind` 新增 `expand`：一次消费运行第一次发布子文件时懒建，本次运行的成员出处都挂在它下面，运行结束时记 `done`；没有展开任何东西的运行不建。
- 路径、文件名、来源、URL 只存在这个加密库里。

## 5. 导入请求

### 5.1 参数与配置

选项见 command-api.md 第 12.1 节与 `cli.import-params` 的 Schema。命令行选项与配置（`import.*`，command-api.md 第 11.2 节）合并：

| 项 | 规则 |
|---|---|
| `--exclude` 与 `import.exclude` | 取并集 |
| `--skip-hidden` 与 `import.skip_hidden` | 取“或”；配置里为 `true` 时单次运行关不掉（帮助写明） |
| `--max-size` 与 `import.max_file_size_mb` | 命令行优先；**缺省不设上限**（D34：磁盘镜像、抓包文件、数据库转储是合法资料，默认上限会让它们被静默跳过）；空间不足由写前预检处理（第 8.1 节）；配置里的 MiB 数乘 1 MiB 溢出时，导入以 `USAGE` 拒绝，报错写明键与来源 |
| `--max-files` 与 `import.max_files` | 命令行优先；缺省 5,000,000；0 是 `USAGE`：配置里的 `import.max_files = 0` 可以写进配置（`config set` 不校验取值范围，保持“导入时才拒绝”），导入时才拒绝，报错写明来源——命令行写“max_files（命令参数）至少为 1”，配置写“import.max_files（配置）至少为 1”，并建议 `clairmap config get`、`config unset` 这个键，而不是让用户去改命令行 |
| `--on-duplicate` 与 `import.on_duplicate` | 命令行优先，再缺省 `append` |
| `--read-as table` / `--read-as auto`（D201） | 仅本次请求。分别登记按 TSV 读、撤回指定。省略时保留文档已有的选择 |
| `import.allow_extensions`、`import.deny_extensions` | 只有配置；扩展名不含点、不区分大小写；同时设置时先看 deny |
| `import.io_threads` | 只有配置；未设时取 `min(4, CPU 核数)`，设了则钳制在 1 到 32；机械盘与网络盘上线程过多反而更慢 |
| `--depth` | 隐含 `--recursive`；导入根为 0 层；缺省不限，实现上限 256 层（`too_deep`） |
| `--max-items` | 报告里每种状态最多列几条，缺省 100，上限 10000；不影响“导入了什么”，只影响“列多少”；**0 合法**：只给计数、不列条目（`omitted` 等于条目总数，`counts` 不变） |
| `--no-parse` | 导入之后不接着消费解析队列（缺省接着消费，报告里带 `parse`；自动解析被沙箱拒绝或遇到冲突时只提示，导入照常成功）。只影响导入之后的事，不进规范化请求（第 5.6 节）；ADR-0035 D55 第 1 点，sandbox.md 第 14.3 节 |

### 5.2 根路径

- **先校验原始文本，再取绝对路径**：`std::path::absolute` 会改写根（`CON` 变 `\\.\CON`，`file.` 变 `file`）。Windows 上以下一律 `USAGE`（原因 `invalid_root`，提示改用 `\\?\` 形式）：含 NUL；属于设备命名空间（以 `\\.\`、`\??\` 开头，斜杠写成的 `//?/`，或 `\\?\GLOBALROOT`）；除盘符的冒号与 `\\?\` 前缀外还含 `:`（会把备用数据流当文件，`::$DATA`、`:Zone.Identifier`）；非 `\\?\` 形式下末级以点或空格结尾，或末级是保留设备名（`CON`、`PRN`、`AUX`、`NUL`、`COM1`–`COM9`、`LPT1`–`LPT9`，含扩展名形式）。`\\?\` 形式的保留名、点与空格是普通文件名，允许。Unix 不限制。
- **根参数必须是合法 Unicode**（命令行与 JSON 的限制）。文件系统里**条目**的名称不受此限：非 UTF-8 的 Unix 文件名、Windows 的孤立代理项名称无损保存，展示形式是有损转换，无损字节（Unix 原始字节，Windows WTF-8）存在 `path_raw`，报告与出处里以 `path_lossy` 标记、以 `path_raw_b64`（Base64）取回。需要导入含非 Unicode 名称的根时，导入它的父目录。
- **根可以是符号链接或联接点**：`source::resolve_root` 解析一次，之后遍历在规范路径上进行，后代一律不跟随；出处的绝对路径保留用户给的原路径加相对路径。
- **根不存在或不可读**：记为 `failed`（`not_found`、`permission_denied`）的条目，其余根照常导入；**所有根都不可用**时不建批次，返回 `NOT_FOUND`。
- **根去重与嵌套**：文件标识相同的根只保留第一个；某个根落在另一个目录根之内时，外层遍历跳过它（由内层根自己导入，`rel_path` 相对内层根，来源取内层根的），所以同一路径在一个批次里只有一个条目。

### 5.3 自身数据保护

数据目录与密钥目录（`.clairmap` 本身是隐藏目录，默认导入隐藏文件，所以这是必须的）永远不被当资料：

- 判断同时用**路径前缀**（`location::overlap`）与**文件标识**（Unix `(st_dev, st_ino)`，Windows 卷序列号与文件索引）：进入每个目录比较目录标识；每个文件在打开之后、读内容之前比较 `master.key`、`project.key`、`project.db` 及其 `-wal`、`-shm`、`client.json` 的标识，所以硬链接形式的副本也会命中。
- **根本身**在其内，或其标识等于这些目录或文件：`DENIED`（错误类别 `own_data`），**在全局审计链记一条 `denied` 事件**（`target` = 项目 ID，log-events.md 第 3 节），不建批次。
- 根是它们的**祖先**时继续导入，遍历到时跳过，原因码 `own_data`。
- 命令层把密钥目录放进请求（`ImportRequest::with_key_dir`）；`run_import` 本身拿不到全局审计环境，所以由命令层调用 `project::record_denied` 记账。

### 5.4 来源（ING-006）

- `--source <文本>` 是批次来源；`--source-for <路径>=<来源>`（可重复）覆盖某个根及其下全部文件（文件根即单文件覆盖）。
- **解析**：对值里每个 `=` 的位置，左半经绝对化与规范化（Windows 与 macOS 折叠大小写，去掉 `.` 段）后与某个给定根相同才算匹配，取**最长**的匹配（路径本身含 `=` 时也能分对）；**只做词法比较**（绝对化、去掉 `.` 与 `..` 段、按平台折叠大小写），不解析符号链接、不访问文件系统，所以写符号链接形式的路径要与导入根的写法一致；没有匹配是 `USAGE`；同一个根给了多个 `--source-for` 也是 `USAGE`；右半为空文本表示“该根明确没有来源”（不继承批次来源）。不用 JSON 写法，因为 PowerShell 的引号处理麻烦。
- **来源文本规则**：去掉首尾空白后最长 200 个字符；拒绝控制字符与终端显示要转义的全部不可见字符：行与段分隔符 U+2028、U+2029，阿拉伯字母标记 U+061C，蒙古文元音分隔符 U+180E，零宽、双向控制、软连字符 U+00AD、BOM 等；与项目名称共用同一份字符集（`clairmap_core::text::is_unsafe_char` 加控制字符；名称里的 U+2028、U+2029 先按空白合并成空格，见 command-api.md 第 10.2 节）；空文本存 `NULL`。批次来源与 `--source-for` 同一规则。
- 未填写的来源存 **`NULL`**，不是字符串“无”；展示时才显示“无”。嵌套根取内层根的来源。

### 5.5 过滤与资源上界

- glob 用 `globset`：不含 `/` 的模式匹配任意深度的文件名（目录也按名称匹配），含 `/` 的匹配相对导入根的路径，`**` 跨目录；Windows 与 macOS 不区分大小写，Linux 区分；非法模式是 `USAGE`。`--include` 只作用于文件（目录始终进入）；`--exclude` 与配置的 `import.exclude` 对文件与目录都生效，命中的目录整棵跳过。
- 大小文本：整数加可选单位 `K`/`KB`/`KiB`、`M`、`G`、`T`（不区分大小写），**一律按 1024 进制**；小数、负数、空文本、未知单位与溢出是 `USAGE`。
- **资源上界**（常量在 `modules/ingest/mod.rs`）：

| 上界 | 值 | 超出时 |
|---|---|---|
| 单个目录的条目数 `MAX_DIR_ENTRIES` | 2,000,000（排序占内存的上界） | 该目录 `skipped(dir_too_large)`，其余继续 |
| 一个批次的文件数 `import.max_files` | 5,000,000 | 停止枚举，报告 `limits_hit = ["too_many_files"]`，结果 `PARTIAL` |
| 存进库里的路径长度 `MAX_PATH_STORED` | Windows 32,768 个 UTF-16 单元，Unix 4096 字节 | `skipped(path_too_long)` |
| 目录深度 | 256 层 | `skipped(too_deep)` |
| 被跳过的**条目**的持久化条数 `SKIPPED_ITEMS_CAP` | 文件与链接、目录各 50,000 | 之后只计数（`omitted_skipped`），不逐条记录；续导重走目录时重新判定 |
| 并行读取线程 | 1–32 | 钳制 |

### 5.6 规范化请求与 `request_key`

规范化请求是字段顺序固定的 JSON（带版本号 `v`）：给定顺序的绝对根路径（用户给的形式）、来源与按根覆盖、`recursive`（含 `--depth` 隐含的）、`depth`、`include`、`exclude`（已并入配置）、`allow_extensions`、`deny_extensions`、`max_size`（字节）、`max_files`、`skip_hidden`、`cross_mounts`、`on_duplicate`。**不含** `io_threads`、`max_items`、`fresh`。它存进 `ing_batch_run.request`（含绝对路径，只在加密库里），`request_key` 是它的 HMAC。改变规则而希望旧请求不再被识别为“同一个请求”时升规范化版本。

D201 在现有键序末尾追加可选的 `read_as`。仅明写 `table` 或 `auto` 才序列化该字段。缺省时保持原 JSON 字节和版本，中断的旧批次可用原命令续导。显式 `auto` 与省略是两种不同请求。

## 6. 遍历与判定

### 6.1 顺序与确定性

迭代式深度优先（显式栈，不递归），按根的给定顺序；目录内按文件名的 `as_encoded_bytes()` 排序（两个有损转换后相同的非 UTF-8 名称顺序也确定）。每个条目有一个遍历序号 `ordinal`（从 0 起连续，被省略记录的跳过项不占序号）；提交严格按序号升序（第 8.2 节），所以“首次出现”（谁是 `imported`、谁是 `duplicate`）只由遍历序决定，与线程调度无关。

### 6.2 判定表

每个条目按下表**自上而下**第一条命中的处理，命中即产生带原因码的条目：

| 顺序 | 条件 | 状态 / 原因码 |
|---|---|---|
| 0 | 路径超过 `MAX_PATH_STORED`；读不到元数据 | skipped / `path_too_long`；failed |
| 1 | 位于数据目录或密钥目录之内（路径或标识；目录整棵） | skipped / `own_data` |
| 2 | Windows 的 `System Volume Information`、`$RECYCLE.BIN`（无条件，不受 `skip_hidden` 影响） | skipped / `system_folder` |
| 3 | 符号链接、联接点、WSL 链接等名称代理类重解析点（Unix 符号链接） | skipped / `symlink`（`entry = link`） |
| 4 | Windows 云占位（OFFLINE、RECALL_ON_OPEN、RECALL_ON_DATA_ACCESS）：读取会触发联网下载（PRS-005、PLT-013） | skipped / `cloud_placeholder` |
| 5 | 其他重解析点：**透明**类（已完整在本地的云文件、WOF / Compact OS、重复数据删除）当普通文件；未知标签 | 透明类按文件处理；未知 skipped / `reparse_point` |
| 6 | 既不是普通文件也不是目录（Unix FIFO、套接字、设备；Windows 句柄不是磁盘文件） | skipped / `special_file` |
| 7 | Unix 目录：与根不在同一文件系统且未加 `--cross-mounts`；文件系统是 procfs、sysfs、devpts、devtmpfs、cgroup、cgroup2、debugfs、tracefs、securityfs、configfs、bpf（即使加了 `--cross-mounts`） | skipped / `other_filesystem`、`pseudo_filesystem` |
| 8 | 目录标识与某个祖先目录相同（bind mount 环；用祖先栈比较，内存 O(深度)） | skipped / `loop` |
| 9 | 隐藏（Windows HIDDEN，或 Unix 点文件）且 `skip_hidden`（目录整棵） | skipped / `hidden` |
| 10 | 目录：没有 `--recursive`；超过深度 | skipped / `not_recursive`、`too_deep` |
| 11 | 匹配 exclude（目录整棵） | skipped / `excluded` |
| 12 | 给了 include 而文件不匹配 | skipped / `not_included` |
| 13 | 扩展名在 deny 名单，或有 allow 名单而不在其中 | skipped / `extension_denied`、`extension_not_allowed` |
| 14 | 大小超过上限 | skipped / `too_large` |

- **保留设备名**：目录里枚举到的 `CON`、`NUL` 等是真实文件，经 `\\?\` 路径当普通文件导入；用户把它们作为根传入则按第 5.2 节拒绝。
- **隐藏文件（D30）**：默认导入，因为口令与配置常放在 `.env`、`.git-credentials`、`.ssh` 一类的隐藏文件里，漏导入的代价大于多导入；`--skip-hidden` 或 `import.skip_hidden` 关闭。
- 计数：`files_seen` 是文件与链接条目（含被跳过与失败的）加上失败的目录与不可用的根，最终等于 `imported + duplicate + skipped（文件与链接）+ failed`；`dirs_skipped` 是被整棵跳过的目录数；`dirs_not_recursive`（可选，0 时不输出）是因为没有 `--recursive` 而没有进入的子目录数（原因码 `not_recursive`），**包括没有逐条记录的**（被跳过条目的持久化条数到了 `SKIPPED_ITEMS_CAP` 之后只计数、不落库的那部分也数）。命令层的下一步建议“加 `--recursive`”据它判断，不扫描报告里已列出的条目，所以 `--max-items 0` 或列表被截断时同样准确。

### 6.3 原因码表

**稳定，只追加**；契约里这些字段是字符串，Schema 列 `examples`，读取方容忍未知值；核心与适配层用 `clairmap_contracts::ingest::codes::reason` 的常量产生与比较，不手写字面量。

`skipped`（不读内容，不重试；续导时重新判定）：

| 原因码 | 含义 |
|---|---|
| `own_data` | 位于本机数据目录或密钥目录之内 |
| `system_folder` | Windows 的 `System Volume Information`、`$RECYCLE.BIN` |
| `symlink` | 符号链接、联接点、WSL 链接等名称代理，不跟随 |
| `cloud_placeholder` | Windows 云占位文件，读取会触发联网下载，所以不读 |
| `reparse_point` | 不认识的重解析点 |
| `special_file` | FIFO、套接字、设备等 |
| `other_filesystem` | 与导入根不在同一文件系统（Unix，未加 `--cross-mounts`） |
| `pseudo_filesystem` | procfs、sysfs 等伪文件系统 |
| `loop` | 目录与某个祖先目录是同一个目录 |
| `hidden` | 隐藏文件或目录，且开启了 `skip_hidden` |
| `not_recursive` | 没有加 `--recursive`，子目录没有进入 |
| `too_deep` | 超过 `--depth` 或实现上限 256 层 |
| `excluded` | 匹配 exclude 模式 |
| `not_included` | 给了 include 而文件不匹配 |
| `extension_denied` | 扩展名在 `deny_extensions` 里 |
| `extension_not_allowed` | 有 `allow_extensions` 而扩展名不在其中 |
| `too_large` | 超过单文件大小上限 |
| `dir_too_large` | 目录的条目数超过上限 |
| `path_too_long` | 路径超过可存储的最大长度 |

`failed`（续导时重试）：

| 原因码 | 含义 |
|---|---|
| `not_found` | 不存在（含导入根不存在） |
| `permission_denied` | 没有读权限 |
| `locked` | 被其他程序占用（Windows 共享冲突 32、锁冲突 33，重试后仍冲突）：源文件被独占，或对象文件被杀毒软件、索引服务、备份程序占用。对象文件被占用同样是 `locked`，**不当作损坏、不重写**，对象原封不动，放开后重跑即可 |
| `source_changed` | 读取期间源文件变了（长度或内容与第一遍不一致） |
| `path_changed` | 打开后的最终路径与期望不符（检查之后被换成链接，或中间目录被换） |
| `insufficient_space` | 数据卷可用空间不足；腾出空间后重跑即续导 |
| `io_error` | 其他读写错误 |
| `invalid_name` | 名称无法处理 |

条目状态：`imported`（新内容，已加密入库）、`duplicate`（内容已在库里）、`skipped`、`failed`；条目种类 `entry`：`file`、`dir`、`link`；出处方式 `method`：`file`（导入根本身是文件）、`folder`（在作为导入根的目录之下）、`note`、`member`（容器里展开出来的子文件，第 9 节）、`stream`（NTFS 备用数据流，第 9.1 节）；限额 `limits_hit`：`too_many_files`；批次种类 `kind`：`import`、`note`；批次状态 `state`：`running`、`interrupted`、`done`。

## 7. 源文件的安全访问（`clairmap-platform::source`）

- **只读**：只请求读权限；不修改、不移动、不删除源文件。Unix 用 `O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC | O_NOCTTY`，尽力 `O_NOATIME`（非属主得到 `EPERM` 时降级重试），避免改动证据的访问时间；Windows 用 `FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_SEQUENTIAL_SCAN`。
- **Windows 路径**一律转 `\\?\`（UNC 为 `\\?\UNC\…`），保留名、末尾的点与空格、260 字符限制因此都不存在。`list_dir` 取自 `FindNextFile`（不额外 `lstat`）；重解析标签只对带 `REPARSE_POINT` 属性的条目额外打开读取（OneDrive 目录里每个文件都有，单次打开不触发下载）；透明类重解析文件打开时**不**带 `OPEN_REPARSE_POINT`（否则读到存根）。
- **打开后复核**（`open_regular`）：句柄无重解析标志（或标签在透明白名单内）；`GetFileType` 为磁盘文件 / `fstat` 为普通文件；Unix 核对 `(dev, ino)` 与 `lstat` 一致；**最终路径等于期望路径**（Windows `GetFinalPathNameByHandle` 去 `\\?\` 前缀并不区分大小写；Linux `readlink /proc/self/fd/N`），不等记 `failed(path_changed)`。这堵住“检查之后被换成链接”与中间目录被换成链接的竞态；macOS 的 `F_GETPATH` 复核随 macOS 支持（推迟到 M4，D179）。
- **展示形式**：UTF-8 有损转换并去掉 `\\?\`；有损时同时返回无损字节存进 `path_raw`。
- **残余风险**：第 1.3 节。云占位在“枚举之后、打开之前被置为离线”的窗口里理论上可能触发系统下载，窗口已缩小未消除；透明重解析点与云占位的实际行为需要 Windows 实机〔D〕验收（docs/acceptance/M1.md）。
- 本文件与 `win.rs`、`unix.rs` 之外不出现 `unsafe`（`cargo xtask arch` 的白名单扫描）；错误类型与 `Debug` 不输出路径、文件名、URL。

## 8. 读取、判重与提交

### 8.1 单个文件的读取

两条路径，**产物完全相同**（测试跨 4 MiB − 1、4 MiB、4 MiB + 1 逐字节对比 `document_id` 与解密结果）：

- **一律有界**：读取上限 = 打开时的长度 + 1，多读到一个字节、或少读，都是 `source_changed`。快路径缓冲 `Vec::with_capacity(长度 + 1)` 一次分配、永不扩容（扩容会把明文旧缓冲留在堆上），用后清零；`HashingReader` 的 256 KiB 缓冲是 `Zeroizing`。
- **快路径（≤ 4 MiB，`INLINE_MAX`）**：读入内存，算 SHA-256 与 `object_id`；判重与复用（第 3.5 节）；需要写则 `store_bytes`。只读一遍。
- **两遍路径（更大的文件）**：第一遍流式算 SHA-256 与长度；判重同上；需要写则重新 `open_regular`，先比较长度、修改时间与文件标识，不符直接 `source_changed`，再 `store_stream`，边加密边重算哈希并与第一遍比对。
- **写前预检**：新对象写入前 `大小 + 64 MiB 保留量（SPACE_RESERVE）+ 在途字节 > 数据卷可用空间` 记 `failed(insufficient_space)`（续导会重试）。预检只看数据卷，不限制单文件大小（D34）。
- **批内 `InFlight`**：同内容的后到线程等待先到者发布，不重复写；先到者失败则后到者自己重试。
- 读取中的 `io::Error` 只经 `ErrorKind` 与系统错误码映射为原因码，`Interrupted` 自动重试。

### 8.2 并发、顺序与分组提交

- N 个工作线程只做 I/O、哈希与加密（只借用 `&Vault` 与 `&HmacIds`，不写库）；遍历线程给每个条目算出 `provenance_id` 与 `item_key`；**提交线程严格按遍历序号升序提交**（重排缓冲窗口：已派发而未提交的条目数上限 `WINDOW = 16384`，**并且**估算字节数上限 `WINDOW_BYTES = 32 MiB`，先到者为准；排在前面的超大文件堵住提交时，其余线程仍能在窗口内继续干活）。
- 连续的结果凑成一组（≤ 256 项或 ≤ 300 ms），先 `stat` `project.key` 与 `objects/`（缺失即 `ProjectGone`），再在**一个** `OpHandle::write` 里写完这一组：
  - `imported`：`INSERT INTO ing_document … ON CONFLICT DO NOTHING`，返回 1 是新文档：同事务 `INSERT OR IGNORE ing_object` 并 `jobs::enqueue_once(Parse, document_id, 0)`；返回 0 说明库里已存在（另一个进程同时导入了同内容），转为 `duplicate`（并更新被 `Replace` 过的 `ing_object`）；
  - 出处：`append` 对 `imported` 与 `duplicate` 都写（带 `ordinal`）；`remind` 只对 `imported` 与重新登记的（第 8.3 节）写；
  - 条目：`ing_item` UPSERT（续导时重试的失败项覆盖旧行，带 `finished_ms`）；
  - `ing_batch_run` 增量更新计数（运行中给 `batch list` 看实时进度，收尾以重算为准）。
  - **以数据库的 `ON CONFLICT` 为最终裁决**，所以同一项目里多个导入进程同时运行也安全。
- **数据库忙不放弃**：多个导入进程并行写同一个项目时，SQLite 的忙处理器不公平，某个进程可能连续等不到写锁；`BEGIN IMMEDIATE`、取 HLC、`COMMIT` 任何一步等不到，写通道都统一映射为 `DbError::Busy`（错误类别 `db_busy`，不会以 `Sql(Busy)` 的形式出现）。组提交、开批次的第一个事务（登记长操作、写批次行）与收尾的两个事务（重算计数置 `done`、长操作 `done` 事件）共用一个重试助手：总期限 5 分钟（`BUSY_RETRY_DEADLINE`），退避 50 ms 起翻倍、1 s 封顶，实际等待取退避的一半到全部（抖动，同时撞上同一把锁的几个进程不会步调一致）；每次尝试自己还会在 SQLite 里等满 `busy_timeout`（5 秒），所以总耗时可以略超 5 分钟，等待期间的进度事件间隔最长约 5 秒。每个尝试都可以安全重做（组事务整体回滚，登记没成功，收尾没收尾）。期限到了仍忙才以 `error_class = db_busy` 中止，已提交的各组保留，批次留在可续状态，命令层映射为可重试的 `CONFLICT`（“另一个进程长时间占用项目库，稍后重跑同一条命令即续导”）。
- **内存上界**：`io_threads × 4 MiB`（小文件读进内存）+ 重排缓冲 + `io_threads × 256 KiB` + SQLite 缓存，与文件总数、总字节无关。重排缓冲同时按条目数（16384）与估算字节数（32 MiB）限界，每项估算为几份路径文本（文件系统路径、绝对路径、展示形式、相对路径、名称）的长度之和加约 1 KB 的固定开销：路径短时条目数先到上限（约 16 MiB 以内）；路径很长时（深目录里有上万个文件）每项可到几十 KB，字节数先到上限，窗口里的条目数自动变少，所以缓冲的上界约为 32 MiB 加一项，**与路径长度也无关**（审查实测：17000 个文件放在 12 层各 250 个字符的目录里，只按条目数限界时峰值从 37 MiB 涨到 328 MiB）。窗口至少放得下一项，单个超长路径的条目不会卡死遍历。续导时另有已完成条目键的集合（每项 16 字节，500 万文件约 80 MiB）。

### 8.3 重复处理（ING-005）

- 判重 = `document_id` 已在 `ing_document`（含本批先前提交的）。
- `append`（默认）：不重复存储，追加一条出处，条目 `duplicate`。读法未显式指定时不重复入队。
- `remind`：不追加出处，在报告里列出。两种重复策略都受理适用的显式读法，按第 8.5 节登记。
- **重新登记**：内容在库里、但资料以前注销过或只剩历史版本时，两种策略都写出处，资料重新可见，风险也会重新列出。报告要与真的只是重复分开：
  - 条目状态仍是 `duplicate`，另带 `restored = true`；`counts.restored` 是这样的份数，它**是 `counts.duplicate` 的一部分**，加总时不要再加一次。为 0 时两处都不输出。
  - 命令行与桌面显示的“重复” = `duplicate − restored`，“重新登记”单独写，显示的几项加起来仍等于扫描到的文件数。
  - 同一批里同一份注销过的内容出现两次：第一条是重新登记，其余是重复。续导沿用中断前的标记。容器里的成员计入 `expand` 批次的 `restored`。
  - 判断“这次是不是重新登记”只有写出处时的一处，不由报告推断。
  - 旧版没有记这一项。升级时 `remind` 的批次能补：当时带出处的重复项就是重新登记的。`append` 对两种都写出处，分不出来：有重复项的批次带 `counts.restored_unknown = true`，显示“旧版没有记录”，不写 0。
- 重复项带 `duplicate_of`：这份内容**首次出现**的出处（`(created_hlc, created_by, ordinal, provenance_id)` 最小者，排除这个条目自己的出处）——首次导入时间、原文件名、批次、来源、方式。来源（`first_source`）取用户填写的值；用户没填而首次出处有下载地址（Zone.Identifier 的 `HostUrl`，第 9 节）时取下载地址，并把可选字段 `first_source_auto` 置为 `true`（`false` 时不输出），与出处条目、文档摘要同一规则（共用 `effective_source`）。`ordinal` 保证同一组事务内 HLC 并列时“首次”仍然确定。
- 重复不打断导入，提示在批次结束后随报告给出（ING-004）。

### 8.4 解析任务队列

`job_task` 是最小任务队列：新文档入库的同一事务里 `enqueue_once(Parse, document_id, generation = 0)`，唯一约束 `(kind, subject_id, generation)` 保证每个内容的每一代只有一个解析任务。重复内容缺省不入队，显式读法按第 8.5 节排重解析。重新入队与消费运行分开，`doc reparse` 的入队写操作单独记账，导入中的入队计入该批长操作（log-events.md 第 3 节）。消费者是核心的消费运行（sandbox.md 第 14 节）：`import`、`note add` 在自己的批次提交之后自动接着消费（`--no-parse` 跳过），`parse run` 手动消费；worker 只处理单个任务；随手记的新文档同样入队。

### 8.5 用户指定按表格读（D201）

- **适用范围**。导入检查这次的文件名，扩展名为 `.txt`（大小写不敏感）或确实无扩展名才受理。目录内符合条件的普通文件都适用。重解析检索该文档的全部有效文件出处，至少一条符合才受理，允许使用压缩包成员出处。扩展名规范化失败不等同于无扩展名。最早出处已经是 `.csv` 或 `.tsv` 的，沿用原读法。最早出处为 `.log`、`.conf` 等的，后来以 `.txt` 受理的选择优先。撤回后重新按最早出处读。随手记和备用数据流本身不支持指定，直接对其指定时返回 `USAGE`。导入时顺带登记的备用数据流与展开的子文件不会收到这个参数。
- **判重**。仍按内容登记一份资料，仍按原规则选最早出处。先交未指定的 `.txt` 再交同内容 `.tsv`，沿用已有读法。仍按文本读时，回执指出内容已在库，给出 `clairmap doc reparse <文档> --read-as table`。同批的同内容文件只为适用的显式参数登记一次处置和任务，计数按文档去重，逐条仍保留各自的导入状态。
- **有效读法与任务**。在第 8.2 节的写事务内，基于同一份已确认出处，比较应用参数前后的有效读法，即现有的扩展名派发规则和用户指定得出的格式提示。用已存选择做比较。若上一代失败且生效结果仍是更早代次，仍以已存选择为准。读法相同归入 `unchanged`（“没有变化”），不为已有资料新增解析任务。上次失败的状态照报，需要重试时运行 `clairmap doc reparse <文档ID> --project <项目ID>`。新建或从注销恢复的文档使用同事务登记的初次或恢复任务。同一批里登记过、中断期间又注销的，续导时由后面任一同内容条目恢复即作废先前的处置，并当场按本批的指定重新登记、写回先前登记过的条目；恢复它的条目适不适用都一样，选择不丢。
- **改读法与任务认领**。读法变化时，把选择、任务引用和条目回执在同一写事务提交。项目库写锁同时序列化认领和改读法。消费端先在写事务里把 `queued` 改成 `running`，提交后取输入规格。改读法先提交的，任务认领后用新选择，沿用该代。认领先提交的，即使尚未派给 worker，也按运行中报冲突，保留原选择并继续其他条目。检查本资料已认领的解析任务，避免较早的运行代次被漏掉。事务失败时选择、任务和回执一起回滚。
- **暂缓与等口令**。导入改读法时，`held` 沿用该代并保留暂缓状态，`clairmap parse run --resume-held <文档ID> --project <项目ID>` 恢复后才取新选择。`blocked` 已完成一次尝试，改读法排新一代，旧代按现有规则留作历史，新一代仍可能等口令。补口令只重排最新仍为 `blocked` 的任务。最新任务已经成功、失败或不支持时，改读法排新一代。冲突回执必须给出等当前任务结束后可执行的命令（command-api.md 第 12.2、12.7 节）。
- **派发与换代**。解析模块经导入模块读取选择。有 `table` 才把现有 `format_hint` 设为 `tsv`，继续由原 worker 路径识别与解析。核心另外保留真实的声明扩展名，原有魔数和编码分流照常。省略且无已存选择，或明写撤回后，按最早出处派发。新代次实际跑 worker，文本和 TSV 不复用 OCR 缓存，也不按内容 ID 复用前一代 IR。成功的新代取代旧代并排重抽。失败时保留旧结果，回执与详情分别给出已存选择和生效结果。
- **后续使用**。重开、归档再恢复、升级后重解析及规则变化引起的重抽沿用该选择。注销时在同一退出事务清空选择，后续导入按新请求处理。将来实现跨项目复制时，新建目标文档携带源选择，目标已有同内容时保留目标自己的选择并在回执说明。

## 9. 出处元数据与 Zone.Identifier（D31）

每个文件的出处：`abs_path`（展示形式）、`path_raw`（仅有损时）、`rel_path`（相对导入根，`/` 分隔；根本身是文件时为空）、`file_name`、`size`（读取到的长度与 `lstat` 一致才算数）、`file_modified_ms`、`file_created_ms`（Windows 创建时间；Linux 取不到出生时间则空）、`method`、`source`、`ordinal`，以及导入时间（`created_hlc` 的墙钟）与客户端 ID（`created_by`，ING-007）。

**成员出处（切片 5，ADR-0036 D61 第 2 点）**：容器里展开出来的子文件各有一条 `method = member` 的出处。`rel_path` 是成员路径的展示形式（不可信，含 `../`、绝对路径、盘符、控制字符，只用于展示与按最后一段的扩展名分派，从不当作文件系统路径）；`path_raw` 是名称的无损字节（名称不是严格合法的 UTF-8 时都有，至多 4 KiB）；`file_name` 是路径最后一段（`/` 与 `\` 都算分隔符）；`size` 是子文件字节数；`file_modified_ms` 取容器里记录的修改时间（不可信，只作展示）；`abs_path` 为空。出处 ID 由第 2 节的成员公式派生，`ON CONFLICT DO NOTHING`：重新展开同一个容器不产生重复的出处。`doc show` 的“所在位置”从登记的出处往上回溯，可跨批次读取完整的无环容器链；备用数据流用登记的路径。`doc list --parent <文档>` 列出某个容器的直接子文件。

**Zone.Identifier（ING-008，仅 Windows）**是 NTFS 备用数据流，记录文件的下载来源（`ZoneId`、`ReferrerUrl`、`HostUrl`）。读取它是读文件元数据而不是文件内容，但它的内容**由任何程序都能写**，解析它就是在核心进程里解析不可信输入，所以它是红线 2 的**唯一例外**：用户 2026-11-30 答复“Allow the exception”批准（D31，ADR-0032 第 2 条，AGENTS.md 红线 2 旁有一句说明）。边界：

- **读取**：只在 Windows 上、对 `open_regular` 已成功的普通文件，用 `\\?\` 路径加 `OPEN_REPARSE_POINT` 只读打开 `<路径>:Zone.Identifier`，读取至多 4096 字节；没有这个流或读不到，当作没有来源信息。
- **原始字节继续保存**：不论解析成不成功，原样存入 `ing_provenance.zone_raw`（契约字段 `zone_raw_b64`，标 untrusted），作为证据。
- **解析**：核心调用 `clairmap-platform::source::parse_zone_identifier`（纯字符串函数，不做任何 I/O；`modules/ingest/file.rs` 是唯一调用点）。按 UTF-8 BOM、UTF-16LE BOM、无 BOM 三种情况解码，逐行只取 `ZoneId`、`ReferrerUrl`、`HostUrl`；任何格式异常整体忽略，此时解析字段为空而原始字节仍保存；每个值限长 2048 个字符，并剔除 C0 与 C1 控制字符、双向控制字符、零宽字符（这个流任何程序都能写）。
- **字段**：`ZoneId` → `zone_id`，`HostUrl` → `origin_url`，`ReferrerUrl` → `referrer_url`，都在 `doc provenance` 与 `doc show` 的出处里（契约 `ProvenanceEntry`）。
- **URL 只当字符串**：不打开、不解析、不拼接、不访问任何 URL；xtask R12 检查 `clairmap-platform/src/source.rs` 不引用 `std::net` 与 HTTP、URL 类 crate。
- **展示**：“来源”取用户填写的 `source`，没有时取 `HostUrl` 并标注“自动”（`--json` 里 `source_auto = true`）；库里 `source` 仍保持 `NULL`；出处条目用 `source_auto`，`doc list`、`doc show` 的首次来源与重复项（`duplicate_of`、随手记的重复提醒）用 `first_source_auto`，规则相同，文本输出里重复项的“来源 X”同样标注“（自动）”。文本输出显示下载地址、引用页与安全区域（数字加含义：0 本机、1 本地 Intranet、2 受信任的站点、3 Internet、4 受限制的站点），原始数据只显示字节数，内容在 `--json` 的 `zone_raw_b64`。文本输出经 `safe_display` 转义，URL 不渲染成可点击的链接。
- **敏感性**：URL 常带签名参数，按可能含令牌的敏感值处理：只存在加密库与命令结果里，不进审计、运行日志、错误信息与 panic 文案；默认按原值显示。开启遮挡时，command-api.md 第 15.5 节列出的 CLI 命令按 SEC-012 处理来源和 URL。
- **范围**：Linux 与 macOS 的下载来源不在 ING-008 范围。
- **验收**：ING-008（“浏览器下载的样本能自动带出下载地址”）由〔T〕测试覆盖，验收记录为“通过”（docs/acceptance/M1.md）。

沿革：构建时在用户答复之前，曾先按保守做法实现（核心只存原始字节、不解析），批准后切换；库表与契约字段没有变。

### 9.1 NTFS 备用数据流（ADR-0036 D67，PRS-004 的隐藏内容）

NTFS 的文件除了主数据流（文件内容本身），还可以带任意个有名的数据流（`文件名:流名`）；文件管理器与 `dir` 都看不到它们，常被用来藏东西。导入时**缺省收入**，`import --no-streams` 关掉（契约 `cli.import-params` 的 `no_streams`）。只在 Windows 上有，其它平台恒为没有流，开关不起作用。

- **范围**：导入读到的每个普通文件（宿主）。目录上的流、Linux 的扩展属性不收（已知限制，第 18 节）。宿主被跳过（大小上限、自身数据、云占位等）或读取失败时不枚举它的流——流的出处必须挂在宿主的文档下面。
- **枚举**（`clairmap-platform::source::alternate_streams_of`）：基于 `open_regular` 已经打开并复核过的**宿主句柄**（`GetFileInformationByHandleEx` 的 `FileStreamInfo`），在读宿主内容之前进行，所以列出的就是打开的那个文件的流，打开与枚举之间没有按路径再查一次的窗口。文件系统或过滤驱动不支持按句柄查询（FAT、部分网络文件系统）时退回按路径的 `FindFirstStreamW`；那一步与打开之间有窗口，但下一条的核对保证内容不会张冠李戴。缓冲按不可信输入设界，至多 10,000 条（`MAX_STREAMS`）。枚举失败当作没有流（已知限制）。
- **跳过规则**：无名的主数据流 `::$DATA`（就是宿主内容）；`Zone.Identifier`（不区分大小写，仍按第 9 节作为宿主的下载来源，不成为文档）；不是 `$DATA` 类型的流（`$LOGGED_UTILITY_STREAM` 等系统流）。这三类不产生条目。
- **流名是不可信文本**（规则同成员名，D61 第 6 点）：非空、至多 255 个 UTF-16 单元、不含冒号、`/`、`\`、NUL 与 C0 控制字符才收（`source::is_valid_stream_name`）；不合格的记一条 `skipped`、原因码 `invalid_name`，不打开（这里借用 `failed` 一类里的原因码表示“名称无法处理”，状态是 `skipped`：重跑不会变好，不重试）。名称只用于展示与作为**同一个文件**的 `:流名` 打开，从不当作路径、不进日志与错误信息。
- **打开与读取**（`source::open_alternate_stream_checked`）：只读、带 `OPEN_REPARSE_POINT`（不跟随链接）打开 `<宿主路径>:<流名>`，打开后核对句柄是磁盘文件、**卷序列号与文件 ID 等于宿主句柄的标识**；宿主在枚举之后被换成链接、别的文件或中间目录被换，打开的就不是同一个文件，记 `failed(path_changed)`。之后与普通文件完全相同（第 8.1 节）：大小上限（`skipped(too_large)`，先按枚举到的大小、打开后再按句柄上的大小判断）、有界读取（`source_changed`）、快路径与两遍路径（第二遍重新打开并重复同样的核对）、判重与复用、写前空间预检、批内 `InFlight`、错误分类。这仍是“读字节”，不是解析，核心不看流的内容（D67 第 4 点，不在红线 2 的例外里）。名称筛选（`--include`、`--exclude`、扩展名名单）不作用于流：宿主已经通过了筛选，流是它的一部分。
- **成为文档**：每条流的内容一个文档（内容级，同普通文件）；新内容入队解析，已有内容按 `on_duplicate` 只追加出处或只提醒（ING-005）。出处：`method = stream`、`relation = stream`、`parent_document_id` 是宿主的文档；`abs_path` 是“宿主绝对路径:流名”，`rel_path` 是“宿主相对路径:流名”（宿主是导入根本身时取“宿主文件名:流名”），`file_name` 是“宿主文件名:流名”（解析的声明扩展名因此取流名的扩展名，流名没有扩展名时没有声明），宿主路径或流名有损时 `path_raw` 是宿主路径的无损字节加 `:` 加流名的编码字节；`size` 是流的字节数；修改与创建时间是宿主文件的；不带 `Zone.Identifier` 的四列（那是宿主的）。`doc list --parent <宿主文档>` 列出它的流；`doc show` 的“所在位置”写成 `宿主 › 宿主相对路径:流名`；文本输出把方式与关系标成“备用数据流（隐藏内容）”，出处里的上级一行写“宿主文件”。
- **条目与计数**：每条流一个批内条目，`entry = file`，遍历序号与宿主相同，条目键由第 2 节的流公式派生；状态、原因码、计数与普通文件一致（`files_seen` 等于各状态之和，流也计入）。另外 `counts.streams` 单独报出本批次读到内容并登记的流的个数（新增与重复都算；跳过与失败的不算；只在 Windows 上可能非 0，为 0 时 JSON 里不输出，文本输出没有这一行）。条目表不区分文件与流，这个数由导入过程累计（与 `repaired` 一样收尾时不从条目重算），存在 `ing_batch_run.streams`（storage.md 第 6.3.3 节）。宿主的条目与它的流在**同一个组事务**里提交，所以崩溃不会留下“宿主已完成而它的流一半没写”的状态。
- **续导与崩溃恢复**（第 10 节）：出处 ID 与条目键批内确定，重跑同一批次 `ON CONFLICT DO NOTHING`、条目 UPSERT，不生重复。宿主已完成时只按键跳过、不读文件；但宿主的某条流上次 `failed`，或它的对象没有通过续导复核（第 10.3 节的最近 2048 条）时，按遍历序号（流与宿主同号）重新打开宿主、只枚举并重试它的流（宿主不重读，流的父文档取宿主上次的条目），已完成的流照样按键跳过。遍历序号随目录内容变化而错位时，最坏是多枚举一个无关宿主的流（无害），或漏掉一次重试（新批次重导即可）。
- **首次出现**：流与宿主共用遍历序号，同一组事务里 HLC 也相同；内容与宿主相同的流，“首次出现”由出处 ID 的大小决定，不一定是宿主（只影响 `duplicate_of` 指向谁，计数与集合不变）。

## 10. 批次、续导与崩溃恢复

### 10.1 状态

库里只存 `running` 与 `done`。**“中断”是派生状态**：`running` 且批次 ID 不在存活的长操作里（`Db::live_op_targets`：登记存在**且**操作锁仍被持有才算存活），`batch list` 与 `batch show` 据此显示 `interrupted`。读不了某个操作锁文件（权限、被占用）而无法判断它是否存活时，`batch list`、`batch show`、`import` 的报告只把**那个批次**显示为 `unknown`（`Db::live_op_targets_lenient`），其余批次照常；续导、归档、删除用严格的判断（`Db::live_op_targets`），读不了锁文件就报错，不猜。修好锁文件的权限后重跑同一条命令即可续导。

```text
（新请求）──begin_op──► running ──收尾事务──► done
                         │   ▲
 进程被杀 / 致命错误 / 断电 │   │ 重跑同一请求（续导，runs += 1）
                         ▼   │
                       interrupted（派生，库里仍是 running）
                       unknown（派生，只用于显示：库里是 running，但读不了它的操作锁文件，无法判断是否存活）
```

### 10.2 `import` 的固定序列

1. 取会话必须经 `open_session_for_write`：归档项目 `DENIED`，全局链记 denied（PRJ-006）；打开项目库时已做长操作的启动恢复（崩溃的导入补记 `failure(interrupted)`）。
2. 解析并校验请求（第 5 节）；根在自身数据内 → `DENIED`（由命令层在全局链记 denied）；没有可用根 → `NOT_FOUND`。以上都在建批次之前，不写任何东西。
3. `Vault::sweep_staging`。
4. 选批次（至多 3 轮）：(a) 非 `--fresh` 时，在 `ing_batch_run` 找同 `request_key`、`running` 且不存活的批次，取最近一个为候选；同 key 的批次都存活则交给 `begin_op` 的互斥拒绝；(b) `target` = 候选批次 ID 或新 UUIDv7；(c) `begin_op(OpSpec::new(Import).target(target).exclusive())`——**同一批次同时只有一个进程在续**：互斥检查与登记在同一个写事务里，并用锁文件确认对方存活，输了的得到 `CONFLICT`，被拒的尝试由 `begin_op` 记一条 `failure`（`error_class = op_conflict`）；登记成功后若请求带状态探针，复核项目在注册表里的状态（第 15 节）；(d) 第一个写事务（与收尾事务、组提交共用忙重试，第 8.2 节）：续导则确认行仍是 `running`（否则 `abort("state_changed")` 回到 (a)）并 `runs += 1`，新建则写 `ing_batch` 与 `ing_batch_run`。
5. 遍历与处理（第 6、8 节）。
6. 收尾：先用一个事务从 `ing_item` **聚合重算**全部计数并置 `done`，再 `OpHandle::finish(detail)`。运行中的增量计数只用于 `batch list` 的实时显示，续导时重判的 `skipped` 与重试的 `failed` 会让它暂时偏大，以收尾重算为准。

**没有不记审计的写事务**（LOG-003）：批次的每个写事务都在 `begin_op` 之后，属于一个已记账的长操作，审计只有 begin 与 done（或 failure）两条，组事务不记事件（ADR-0028 第 3 条）。

### 10.3 续导语义

- **续导 = 重跑同一请求**：规范化请求相同（`request_key` 相同）、批次 `running` 且没有存活的长操作，取最近开始的一个续导。同 key 的批次都存活则 `CONFLICT`。
- `--fresh` 总是新建批次；旧的中断批次留着，以后不带 `--fresh` 重跑仍会续它。
- **已完成**（`done`）的批次不续导：重跑同一请求是新批次。仍在库的内容按重复处理，显式读法仍按第 8.5 节登记。
- 续导沿用已提交条目的读法处置与任务引用，修复对象时也不重放选择或入队。按新批次重导才能重试已报告的读法冲突。原批仍有未完成条目时，先续完，或显式使用 `--fresh`。
- 续导时已完成（`imported`、`duplicate`）的条目**只按键跳过，不读文件、不哈希**；对 `finished_ms` 最近的 2048 个（`RESUME_RECHECK`）已完成条目复核对象（`check_cheap`），不通过的重做（只有 `Health::Ok` 算通过：对象被别的程序占用时也重做，重做时再遇到占用就记 `failed(locked)`、不重写）：对象缺失会重写（计入 `repaired`），重做的条目沿用上次的 `imported` 或 `duplicate` 状态、计数不重复；源文件已消失则 `failed(not_found)`，库里的文档行留给 `check` 报告 `missing`。`skipped` 重新判定，`failed` 重新处理。
- 重做的条目**沿用上次的状态与出处引用**：`remind` 策略对已有内容不写出处，重做时条目仍指向上次的出处，不会被覆盖成空。重做时源文件的内容已经变了（读到的文档与上次的不同）：不改写条目的指向（它仍指向上次的文档与出处，两者一致），也不登记新内容，记 `failed(source_changed)`，让用户用新批次重新导入这个文件；上次那份内容的对象仍然缺失，库里的文档行留给一致性检查报告 `missing`（与“源文件已消失”同一语义，没有自动恢复手段）。
- 进度事件：开始是 `Scanning`；续导时紧接着 `Resuming{done}`（已确认完成的条目数）；之后每 250 ms 与每组提交后一个；最后是 `Finishing`。进度不含路径与名称。

### 10.4 崩溃点表（NFR-005）

故障注入逐点覆盖，之后跑 `consistency(Deep)` 与五条不变量，并与一次跑完的基线逐项比较（文档集合、条目、出处集合、各状态总数、解析任务数、对象事实）。“进程被杀”用 `OpHandle::simulate_crash` 加重新打开库，“掉电”另列。

| # | 崩溃发生在 | 磁盘 / 库的状态 | 恢复结果 |
|---|---|---|---|
| F1 | 暂存文件写入中 | `staging/` 残留半截密文 | `sweep_staging` 清除；条目未提交，续导重做 |
| F2 | 已 fsync、未发布 | 同上 | 同上 |
| F3 | 已发布、事务未提交 | 孤儿对象（库无行） | 续导时完整 `verify` 通过则沿用，失败则 `Replace`；`check` 报告为孤儿 |
| F4 | 组事务提交中（SQLite 回滚） | 同 F3 | 同 F3 |
| F5 | 某组提交后、下一组前 | 已提交的是遍历序前缀 | 续导按 `item_key` 跳过 |
| F6 | 全部提交后、置 `done` 前 | `running`，登记仍在 | 启动恢复记 `failure(interrupted)`；下次 import 自动续导，无新项，收尾为 `done` |
| F7 | 置 `done` 后、`finish` 前 | 数据完整，`done` | 审计里 begin 之后是 `failure(interrupted)` 而批次是 `done`；接受，`batch show` 以批次行为准 |
| F8 | `begin_op` 之后、批次行写入前 | 无批次行 | 启动恢复记 `failure(interrupted)`；无数据 |
| F9 | 笔记：对象已发布、事务未提交 | 孤儿对象 | 重新添加同文本得同一 ID，校验后沿用 |
| F10 | 磁盘写满、权限、杀毒软件占用 | 视位置而定 | 致命错误中止，`abort(error_class)`；腾出空间后重跑即续导 |
| F11 | **掉电**：数据库已提交，最近一组的对象文件或其目录项丢失 | 库有行而对象缺失 | 续导复核最近 2048 条发现并重写；`check` 发现任何位置的缺失；测试删除最近一组对象与目录来模拟 |
| F12 | 两个进程同时续同一批次 | — | 互斥长操作使其中一个得到 `CONFLICT` |

### 10.5 续导与“一次完成一致”的边界

失败项重试成功后，它在遍历序里早于已提交的同内容文件，“首次出现”可能对调（谁是 `imported`、谁是 `duplicate`），但文档集合、出处集合、对象集合与各状态的计数总和一致。不在本次遍历里出现的旧条目（上次失败而这次路径已不存在）留在 `ing_item` 里，会计入最终计数。验收比较规范化后的 `(rel_path, document_id)` 集合与各状态总数。

### 10.6 批次与文档的指定方式

- **批次**（`batch show`、`doc list --batch`）：完整 ID、ID 前缀、随机后缀（至少 8 个字符），或 `@last`（本项目最近一次 `kind = import` 的批次）；不区分大小写、去首尾空白；能匹配多个时 `CONFLICT` 并列出候选（至多 10 个）；错误信息写“共 N 个匹配，列出前 10 个”，N 是真实总数，命令层的建议在候选被截断时写“共 N 个匹配，只列出了前 M 个：用更长的 ID 缩小范围”；找不到 `NOT_FOUND`。
- **文档**：完整 ID，或含 `doc_` 至少 8 个字符的前缀；含糊时同上。
- 分页：`limit` 缺省 100（`batch list` 缺省 50），上限 10000，0 是 `USAGE`；批内条目按 `(seq, item_key)` 排序，文档按首次导入时间，出处按导入时间。

## 11. 错误分类

| 类别 | 例子 | 处理 |
|---|---|---|
| 条目级失败（`failed`） | `not_found`、`permission_denied`、`locked`、`source_changed`、`path_changed`、`insufficient_space`、`io_error`、`invalid_name` | 记条目与原因码，继续；结果 `PARTIAL` |
| 致命 | 磁盘写满（`storage_full`）、数据库忙且在 5 分钟总期限内重试仍等不到写锁（`db_busy`，第 8.2 节）、对象存储完整性（`integrity`）、对象存储自己的读写错误连续 64 个条目都失败（`storage_io`，见下）、项目目录或 `project.key` 不见（`project_gone`） | 设中止标志，线程尽快收手，已提交的保留；`abort(error_class)`；返回错误，批次留在可续状态 |
| 参数 / 策略 | 非法根、非法 glob 或大小文本、`--source-for` 没有对应的根、根在自身数据内 | 开始前拒绝，不建批次 |
| 限额 | `too_many_files`；`dir_too_large`、`path_too_long` | 前者进 `limits_hit` 并 `PARTIAL`，后两者记 skipped |

- **`storage_io` 的升级规则**（ADR-0032 第 11 条，常量 `STORAGE_IO_ABORT_STREAK = 64`）：对象存储自己的读写错误（暂存、发布，`VaultError::Io`）与读源文件失败（`SourceRead`）、被占用（`Locked`）、空间不足（`StorageFull`）不同，按遍历序数连续出现的次数：偶发的单个失败记 `failed(io_error)` 并继续；**连续 64 个条目**都因为它失败就升级为致命，以 `storage_io` 中止，已提交的保留，批次留在可续状态。计数在凑组时按遍历序做：第 64 个失败的条目也先放进当前组，所以这连续 64 个都以 `failed(io_error)` 提交，其后的条目没有记录、留给续导；任何别的结果（成功写入、复用已有对象、跳过、续导时沿用、读源文件失败、`locked`、`insufficient_space`，以及不属于 `Io` 的 `Missing`、`TooLarge`）都把计数清零。Windows 的共享冲突与锁冲突不会落在这里：`VaultError::from_io` 已把它们归为 `Locked`。原因：暂存目录的权限坏了或数据卷出了问题时，每个文件各自慢速失败，批次最终只是 `PARTIAL`，用户得不到“环境坏了”的提示。命令层映射为 `INTERNAL`，提示检查数据目录的权限与所在磁盘的剩余空间与健康状况，修好后重跑同一条命令即续导；随手记遇到 `VaultError::Io` 是单次失败，同样映射为 `INTERNAL`，沿用这条建议。
- **`locked`（对象文件被占用）**：读写对象文件时遇到别的程序占用（Windows 共享冲突 32、锁冲突 33，第 3.2 节的退避重试用尽后仍冲突）是 `VaultError::Locked`，导入里是条目级的 `failed(locked)`：不计入 `storage_io` 的连续计数（还会把计数清零），不当作损坏、不重写对象，批次结果 `PARTIAL`，放开后重跑即续导；一致性检查把它保守地记入 `damaged`（第 3.6 节）。随手记没有“条目”可以失败，遇到时映射为 `CONFLICT`，提示“对象文件正被别的程序占用（杀毒软件、索引服务或备份程序）：稍后重跑同一条命令；该文件没有被判定为损坏，也没有被改动”，不建议运行 `doctor`（command-api.md 第 12.6 节）。
- **`PARTIAL` 条件**：存在 `failed` 条目，或命中 `too_many_files`；被跳过的条目不算失败。
- 错误信息只含类别与写死的说明，不含路径、名称、来源与内容；`io::Error` 只经 `ErrorKind` 与 `raw_os_error` 映射为原因码。`IngestError`、`VaultError`、`NoteError` 的变体不含 `PathBuf`、`OsString` 与路径文本，测试 `log_004_error_types_hold_no_paths` 扫描源码守住。
- 命令层的错误码映射见 command-api.md 第 12.6 节。

## 12. 随手记（NTE-001、NTE-002）

### 12.1 输入

`note add [--text <文本>|-] [--from-clipboard] [--source <来源>] [--on-duplicate <策略>] [--no-parse]`（`--no-parse` 同 `import`，第 5.1 节）。`--text <文本>`、`--text -`（读 stdin）、`--from-clipboard` **互斥**；都没给且 **stdin 与 stderr 都是终端**时逐行交互输入（Ctrl-D 或 Ctrl-Z 结束，不经过 argv；提示写在 stderr，看不到提示就不让盲等，与破坏性命令的确认同一个“交互终端”定义）；都没给且不满足这个条件（stdin 不是终端，或 stderr 被重定向，如 `2>err.log`）是 `USAGE`，提示 `--text -`（建议文字 `STDIN_HINT` 写明用法，并说明标准输入或标准错误被重定向时不会进入交互输入；剪贴板读取失败的 `USAGE` 也用这条建议）；没有任何可见字符（空文本、只有空白、控制字符与零宽、双向控制、BOM 等格式字符）是 `USAGE`。交互输入遇到**读取失败**（Unix 终端里不是 UTF-8 的输入、Windows 控制台里不成对的代理项）与输入结束不同：中止并以 `USAGE` 失败，提示改用 `--text -`，已输入的内容不保存。

**为什么示例与规范用 stdin**：`--text <文本>` 把正文放进 argv，会进 shell 历史、进程列表、Windows 事件 4688 与脚本块日志（与红线 8 同类的考虑，但笔记正文不是“秘密值”，所以不禁止）。帮助文字写明这一点；`--text -`、剪贴板与交互输入不经 argv。

### 12.2 有界读取与解码

- `text::read_limited(reader, max)` 预分配 `max + 1`，读到 `max + 1` 立即报“过大”，所以 `yes | clairmap note add --text -` 不会读爆内存；上限 `NOTE_MAX_BYTES = 16 MiB`，stdin、剪贴板子进程输出与 `--text` 同一上限，超限提示“较大的文本请先存成文件再用 import”；结果放 `Zeroizing`。
- `text::decode_input(bytes)`：先认 BOM（UTF-8、UTF-16LE、UTF-16BE）；无 BOM 时严格 UTF-8；严格失败且能**无损**按 GB18030 解码时回退，CLI 在 stderr 提示“按 GB18030 解码”；都失败是 `USAGE`，错误不回显内容。合法 UTF-8 永不被误判；Big5 等 8 位编码被当 GB18030 解出乱码的风险写进已知限制，提示里写明所用编码，用户可改用 UTF-8 输入重做。
- 笔记按解码后的 UTF-8 **原样**保存：不改写换行，不去首尾空白（没有任何可见字符的文本被拒，其余原样，含两端的零宽字符）。
- **PowerShell 5.1 的管道默认用 ASCII，会把中文变成 `?`**。文档示例要求先设 `$OutputEncoding = [System.Text.UTF8Encoding]::new()`，或改用剪贴板与交互输入（command-api.md 第 12.4 节）。

### 12.3 剪贴板（D33）

Windows 在 `clairmap-platform` 读 `CF_UNICODETEXT`（按 `GlobalSize` 限界扫描，文本可能没有结尾 NUL；上限 16 MiB；被占用时总共重试不超过 200 ms）。Linux 依次试 `wl-paste --no-newline`、`xclip -selection clipboard -o`、`xsel -ob`，macOS 用 `pbpaste`：**只在 `/usr/bin`、`/bin` 找**，要求文件属主为 root、组与其他人不可写，不经 shell，`env_clear` 后只传 `DISPLAY`、`WAYLAND_DISPLAY`、`XDG_RUNTIME_DIR`、`XAUTHORITY`（macOS 另固定 `LANG=en_US.UTF-8`，否则 `pbpaste` 会把非 ASCII 文本转坏），stdin 与 stderr 用 null，3 秒超时后 kill 并 wait，输出经 `read_limited`；找不到工具、剪贴板为空或不是文本、外部工具失败（启动失败、被信号终止、非零退出且有输出）、输出过大或编码不合法都是 `USAGE`，提示改用 stdin；被占用是 `CONFLICT`；只有超时是 `INTERNAL`。Linux 上 `xclip -o` 与 `wl-paste` 在剪贴板为空或没有文本类型时以非零退出码结束且没有输出，平台层把“超时内结束、没有任何输出的非零退出”归为“没有文本”，非零退出但有输出、被信号终止、读取输出失败归为“工具失败”；真实退出码因版本而异，Linux 与 macOS 的实机行为待验证（docs/acceptance/M1.md）。

### 12.4 两段式写入

1. `ingest::prepare_bytes(session, bytes)`（事务之外）：算哈希与 `object_id`，`store_bytes` 写对象（含第 3.5 节的复用校验）；
2. 一个写事务（审计动作 `note_add`，`target` = 笔记 ID）里：`ingest::record_content` 建 `kind = note` 的批次（`ing_batch` 与 `done` 状态的 `ing_batch_run`）、一条条目、文档（若新）、出处（`method = note`，`rel_path` 与 `abs_path` 为空）、`enqueue_once`；`nte_note` 与第一个 `nte_note_version` 行。

笔记的内容就是一个文档（UTF-8 文本），所以同文本再作为文件导入，或同一段文字再记一次，都被识别为重复。`nte_` 模块不引用 `ing_` 的表，经 `ingest` 的公开函数对接（ARC-005）；`note_id` 与 `version_id` 是在事务之外预先生成的 UUIDv7；对象写入与数据库提交之间崩溃只留孤儿对象，重新添加同文本得同一 ID，校验后沿用（F9）。

### 12.5 重复提醒与来源

- 同内容已存在时结果带 `duplicate`（首次笔记或文件出处的导入时间、来源、批次与方式）；首次出处没有用户填的来源而有下载地址时，来源取下载地址并置 `first_source_auto`（第 8.3 节），文本输出的提醒里同样标注“（自动）”。
- 内容对应的资料以前注销过或只剩历史版本时，两种策略都新建笔记、批次与出处，结果带 `restored = true`（第 8.3 节），文本写明已重新登记。
- `append`：总是新建笔记、批次与出处。内容已存在时 `created_document = false`。
- `remind` 且内容已存在（不是上一条的情形）：**不建**笔记、批次、出处，`created_note = false`，`batch_id` 与 `provenance_id` 为空，`note_id` 是已有笔记中最早的一条（内容只作为文件导入过则为空）。`remind` 且内容是新的与 `append` 相同。
- 来源说明规则同第 5.4 节：最长 200 个字符、不含控制字符与不可见的格式字符、纯空白当作没填（存 `NULL`）。校验顺序是超限、没有可见字符、来源说明；输入不合规时不写对象也不记审计事件。
- 没有任何可见字符的文本（只有空白、控制字符与零宽、双向控制、BOM 等格式字符）按空处理：`USAGE`，不写对象、不记事件；有可见字符时原样保存，两端的零宽字符不去掉。判据按 Unicode 16 的格式字符（Cf）清单手写（`clairmap_core::text::is_format_char`），标准库没有一般类别的查询，新版本追加的字符到时再补。

### 12.6 编辑、历史和迁移（NTE-003、PRJ-007，ADR-0048 D162–D164，尚未实现）

编辑按基线版本复核，同文不追加；有变化则在原笔记 ID 下追加版本与独立出处。每版哈希取对应 `ing_document.sha256`，旧版可显式回读，但旧版独有的证据不参加活检索，已签人工确认不改写。保留另一活文件或笔记给予同内容的支持。不保证重解析后还能把旧证据定位到已清除的旧块。

移动或复制只带笔记当前版，为目标分配独立笔记与版本 ID；文件包含可用的已物化子件和适用血缘，不能依赖目标有相同口令或能找回源文件的备用数据流。目标以自己的密钥和 ID 重加密，派生按目标配置重算，无源路径回读、无明文暂存。目标先提交并记账之后，移动才条件退出源；恢复按操作 ID 与双侧回执续做。Windows 断电耐久及源对象恢复保留的释放条件见 ADR-0048 的待验证项。

## 13. 名称不可信与显示

**一切来自资料的字符串（路径、文件名、来源、URL、Zone.Identifier 的原始字节与解析出的下载地址、引用页、压缩包成员名……）都是不可信文本**——攻击者能控制它们的内容。

- **终端输出**统一经 `clairmap_core::text::safe_display` 转义：C0 控制字符（含 `\t \n \r`）、DEL、C1、U+2028/2029、U+061C、U+200E/200F、U+202A–U+202E、U+2066–U+2069、零宽字符与孤立代理项显示成 `\u{..}` 或 `\xNN`；包括 stderr 的提示（例如批次来源出现在“重复项”提示里）。
- **`--json` 保持原值**，消费方（脚本、MCP 客户端、模型）自负转义；契约里这类字段在 Schema 的 `description` 里写 `untrusted` 并带 `x-untrusted: true`，供 MCP-006 与 LLM-004 给内容打标（测试 `llm_004` 守住二者一致）。
- **存储的名称永不用于拼接文件系统路径**：需要落盘（导出、外部打开）时一律经 `clairmap_core::text::sanitize_file_name(name) -> Option<String>`——拒绝保留设备名、尾随点与空格、路径分隔符、`:`、控制字符，并限长，`None` 表示不能用；外部打开以对象 ID 加类型扩展名命名（PRV-006），不用原文件名。
- **下一步建议只插值批次 ID 与文档 ID**，不插值任何名称。
- 文件名、路径、来源、URL、笔记内容**不进**审计、运行日志、错误信息与 panic 文案；命令的结果数据里有路径与来源，这是用户自己的数据（LOG-004）。
- 带路径、名称、来源、URL 或原始字节的出处类型（`FileOrigin`、`ProvenanceKind`、`ContentContext`、`ProvenanceRow`）的 `Debug` 是手写的，只输出 ID、序号、长度（字符数、字节数）与有无，不输出内容；源码扫描测试守着它们不会 `derive(Debug)`，所以 `assert_eq!` 的失败信息与 `expect` 的 panic 信息也不含内容。Zone.Identifier 解析的中间副本（解码文本、UTF-16 缓冲、清洗缓冲）放在 `Zeroizing` 里，用后清零。

## 14. 审计与日志

事件定义见 log-events.md 第 3、6 节。`detail` 只有计数、ID、枚举与布尔：

| 动作 | 链 | 事件 |
|---|---|---|
| `import` | 项目链 | `begin_op` 的 `phase = begin`（`target` = 批次 ID，`detail`：`resumed`、`roots`（个数）、`recursive`、`on_duplicate`）；`finish` 的 `phase = done`（`files_seen`、`imported`、`duplicate`、`skipped`、`failed`、`dirs_skipped`、`bytes_new`、`bytes_dup`、`repaired`，有重新登记的另有 `restored`）；失败 / 崩溃 `phase = failed` 带 `error_class` |
| `import` | 全局链 | 被拒：`outcome = denied`，`error_class` ∈ `project_archived`、`own_data`，`target` = 项目 ID |
| `note_add` | 项目链 | 单事务事件，`target` = 笔记 ID，`detail`：`created_document`、`duplicate`、`bytes`，重新登记的另有 `restored` |

SEC-006：明文只在内存；暂存文件是密文；缓冲 `Zeroizing`；导入后扫描数据目录（含 `-wal`、`staging/`）与专设临时目录找不到已知明文标记。

## 15. 归档、并发与项目生命周期

- `import` 与 `note add` 取会话必须经 `open_session_for_write`；`archived` 项目 `DENIED` 且全局链记 denied（PRJ-006）；读命令（`batch`、`doc`）用 `open_session_for_read`，归档项目可读。
- **并发**：同一项目可以有多个导入进程同时运行（WAL 串行写，硬链接发布与 `ON CONFLICT` 保证安全）；同一批次由 `exclusive` 长操作保证只有一个进程在续。多进程并发写同一个项目时的忙重试见第 8.2 节，有 4 个进程各导入 2000 个互不相同的文件的集成测试（`nfr_005_four_processes_importing_into_one_project_all_succeed`，调试构建约 1 分钟）；它在本机没能复现旧代码的失败，只是回归测试，确定性的忙等待覆盖在 `tests/busy.rs`（另一个连接占着写锁并在注入点握手）。
- **导入期间项目被归档或删除**：`project archive` 与 `project delete` 取得生命周期锁后，用 `project_has_live_ops`（探测项目库旁的长操作锁文件 `<库>.op-*.lock`，**不需要打开加密库**）检查，有任何一个被持有就 `CONFLICT`（“正在导入”，全局链记一条 `failure`，`error_class = import_running`）。因此不依赖“删 `project.key` 后组提交会失败”（导入进程已把密钥留在内存，Unix 上 unlink 后库仍可写）；兜底见第 3.7 节。
- **登记之后复核项目状态**（PRJ-006，`StateProbe`）：导入读到项目是 `active` 之后、登记长操作之前，项目可能被并发归档（归档先看“有没有存活的导入”再提交，那时导入还没登记）。命令层把 `project::registry_state` 包成状态探针放进导入请求（`commands/ingest.rs` 的 `import_request`；核心拿不到全局库），核心在 `begin_op` 登记成功之后复核一次（登记已提交、操作锁文件可见，之后的归档会看到它）：读到 `archived` 就中止登记的这个长操作（项目链 `failure`，`error_class = project_archived`）并返回 `Denied(project_archived)`，命令层在全局链记 `denied`（与开始时发现归档同一条路径），退出码 5，错误信息是归档项目的（先 `clairmap project unarchive`）；其他状态（删除中等）是 `Conflict(state_changed)`；注册表里已经没有这个项目按 `ProjectGone`；读不到状态是 `Conflict(state_unknown)`（建议重试）；都先中止登记。没有带探针的请求（测试与内部调用）不复核。**归档一侧仍有毫秒级窗口**：它“查有没有存活的导入”与“提交归档”之间，导入恰好登记并复核通过时，归档仍会提交；彻底关上要把归档改成先提交后查并可回滚，留待后续。
- `ProjectSession { id, dir, db, keys, client_id, via }` 手写 `Debug` 不输出密钥，不 `Clone`，不跨线程复制，释放时清零。

## 16. 静态规则与依赖

- **R11**（`cargo xtask arch`，没有逃生口）：① `modules/ingest`、`modules/note` 的**非测试代码**不得出现 `std::fs`、`File`、`OpenOptions`、`BufReader`、`read_to_end`、`read_to_string`、`fs::read`，也不得对 `Path` 调用 `exists`、`is_file`、`is_dir`、`is_symlink`、`metadata`、`symlink_metadata`、`canonicalize`、`read_link`、`read_dir`、`try_exists`（含 `use … as` 别名与方法调用形式）；源文件访问只经 `clairmap_platform::source`。② 同样不得启动子进程：`std::process`（含 `use std::{… process …}`、`process::` 路径与别名）与 `Command`，只有只读本进程编号的 `std::process::id()` 例外（退避抖动用它混合时钟纳秒）。`xdg-open`、`open` 之类按内容或扩展名触发处理程序的外部程序只能经子进程启动，所以也被挡在这两个模块之外。③ Zone.Identifier（D31）：这一条对 `crates/` 下**全部非测试 `.rs`** 生效，只有 `clairmap-platform/src/source.rs` 与 `source/` 目录自己豁免：`parse_zone_identifier` 只准出现在 `crates/clairmap-core/src/modules/ingest/file.rs` 的非测试代码里，并且**恰好一处调用**（0 处或 2 处以上都报，所以调用点挪走要同步 xtask 的 `ZONE_PARSE_FILE`；`use` 导入不算调用，`use … as` 起别名禁止）；`zone_identifier`（读取加解析一步到位的函数）与 `sanitize_zone_value` 在平台层之外一律禁止，`file.rs` 也不例外。规则的正反例测试名为 `arc_005_r11_*`、`arc_005_r12_*`（静态规则测试不占用 SBX-001、PRS-005 的编号：它们不是沙箱与解析器行为的证据）。
- **R12**：`encoding_rs` 只准出现在 `clairmap-core/src/text.rs`；`clairmap-platform/src/source.rs` 不得出现 `std::net` 与 HTTP、URL 类 crate（Zone.Identifier 的解析函数只是字符串函数，不可能去访问 URL）。没有逃生口。
- 表的静态规则（R1–R8）见 storage.md 第 4 节；`ing_`、`nte_`、`job_` 的列名避开 R1 保留的前缀（`job_`、`ext_`、`prs_`、`prj_`、`aud_`、`sch_`、`ers_`、`grf_` 开头）。
- 新增依赖 `globset`（导入过滤，关默认特性）与 `encoding_rs`（笔记转码）只给 `clairmap-core`，许可证已过 `cargo deny check licenses bans sources`；`deny.toml` 的 `bans` 禁用四个内容嗅探 crate，`cargo xtask arch` 检查它们一直在清单里（第 1.1 节）。

## 17. 性能与规模（NFR-001、NFR-002）

- **现行口径（D202）**。NFR-002 的目标值仍用 D189 的数字，参考配置改为数据库内存保护默认关闭。自行开启保护时不保证达标。导入沿用进程确定的设置。

- 内存恒定（第 8.2 节；重排缓冲按估算字节限界，与路径长度无关）；数据库约 100 MB / 10 万文件（每个文件约 1 KB 的元数据）；`objects/` 两级目录 65536 个桶；组提交使 10 万文件约 400 次 WAL fsync。
- I/O：小文件读 1 次写 1 次；大文件读 2 次写 1 次；全部重复的重新导入只读第 1 遍（加每个重复项一次 `check_cheap`：一次元数据加 39 字节头部）。主要成本是新对象的 `fsync`，由多线程隐藏；杀毒软件扫描新文件是 Windows 上的主要不确定因素。
- **历史提议目标**（后由 D189 定下正式目标，见本段）：固态盘、4 核上，平均 100 KiB 的小文件不低于 300 个/秒；大文件连续导入不低于 150 MiB/秒；全部重复的重新导入不低于 2000 个/秒；10 万文件导入过程中 RSS 不超过 200 MiB。**修订（D189，协调方 2026-12-13）**：这组提议值不再沿用。NFR-002 的导入目标按开启内存保护时的实测定为：Windows 10（Defender 开启）新内容 ≥ 100 个文件/秒、全部重复 ≥ 150 个/秒，Linux 8 核新内容 ≥ 200 个/秒、全部重复 ≥ 150 个/秒，10 万文件导入的峰值内存 ≤ 200 MiB（需求清单 v0.28）。
- **历史记录（D35、D178 当时的口径）**。

  > **D35：不为导入吞吐关闭 SQLCipher 的内存保护**（用户 2026-11-30 决定，ADR-0029 的补充）：`cipher_memory_security` 保持开启（锁页并在释放前清零，SEC-006、SEC-007 的一部分），任何吞吐优化都不得以关闭它为代价。**修订（D178，用户 2026-12-13）**：这是缺省；只有用户在本机设置里明确打开高吞吐模式时关闭，代码里的优化仍不得另行关闭它。NFR-002 的目标值按开启时的实测定，高吞吐模式的数字只作参考。切片 2 的实测参考（Windows 10 虚拟机、Defender 开启、release 版）：全部重复的重新导入约 330 个文件/秒，关掉内存保护约 1950；新内容随导入线程数约 150–300 个文件/秒。上面的提议目标（尤其“重新导入不低于 2000 个/秒”）是在没有这条约束时定的，只供参考；NFR-002 的目标值在**切片 11 的性能收尾里按开启保护时的实测重估**，再经需求变更写入，需求清单里 NFR-002 的“目标值待定”保持原文。
- **切片 11 的候选优化**（不动任何安全选项）：工作线程侧每个文件的 3 条读语句；全部重复的重新导入里 `check_cheap` 只看元数据；发布时“硬链接再删除暂存名”两步改为一次不覆盖的改名（落地前要核对各平台“目标存在则失败”的改名语义，仍须保持第 3.2 节的“永不覆盖”与崩溃一致性）；Windows 上 `import.io_threads` 的缺省值（现为 `min(4, CPU 核数)`）。每一项落地时在 docs/acceptance/M1.md 补测试与实测。
- 基准：`cargo xtask bench-import --files <n> --size-mb <m> [--workers <w>] [--mixed]`（`--files` 上限 5,000,000，与 `import.max_files` 缺省一致，超过会在开始前被拒绝）合成文件树，驱动 release 版 `clairmap import`，输出吞吐与峰值内存；CI 只跑缩小规模冒烟，10 万文件 / 100 GB 为手工验收（开启 Defender 的机器上），结果记入 docs/acceptance/M1.md。

## 18. 已知限制与后续

- `doc gc` 在切片 10b 落地前，孤儿对象仍只报告不回收（第 3.6 节）；`check` 接入 `doctor` 在切片 11。
- Ctrl-C 按崩溃路径处理：审计里一条 `interrupted`，要到下次打开项目库才补记（信号处理需要 unsafe，切片 11 评估）；F7 的小窗口（批次已 `done` 而审计是 `failure(interrupted)`）接受。
- 卡住的读取（网络盘、FUSE）会堵住提交队列，`stalled` 只给计数，重跑可续；工作线程 panic 使导入以 `integrity` 中止。
- 续导把已完成条目的键全部读进内存（每项 16 字节），不是恒定内存。
- 数据库忙重试期间的进度事件间隔最长约 5 秒，不是 250 ms：每次尝试自己要在 SQLite 里等满 `busy_timeout`；要更密需要给写连接降低 `busy_timeout`。
- 重做时源文件内容已变的条目，上次那份内容的对象缺失，没有自动恢复手段（第 10.3 节）；归档一侧与导入之间仍有毫秒级窗口（第 15 节）。
- 批次状态 `unknown` 只用于展示；续导仍用严格的判断，读不了操作锁文件时 `import` 因 `DbError::Io` 失败（不猜），修好锁文件的权限后即可续导。
- 对象文件被别的程序占用（`Locked`）时，一致性检查（`Quick`）把它与损坏的记在一起（`damaged`），续导的复核也只认 `Health::Ok`，所以被占用的已完成条目会重做、再被记成 `failed(locked)`；要区分“暂时读不了”需要报告多一栏，随 `doctor` 接入（切片 11）一起评估。
- Windows 上拒绝访问（5）与共享冲突、锁冲突一样先按瞬时占用重试（第 3.2 节），所以真正的权限问题要多等约 0.9 秒才返回 `Io`：权限类的 `storage_io` 升级在 Windows 上每个文件多约 0.9 秒，连续 64 个约一分钟才中止。
- `storage_io` 的提示文字写“对象存储连续读写失败”；随手记遇到 `VaultError::Io` 只是单次失败，建议的处理（检查数据目录的权限与磁盘）仍然适用，文字只对导入准确。
- 契约里带不可信文本的类型（`ProvenanceEntry`、`DuplicateInfo`、`ImportItem` 等）仍 `derive(Debug)`：现在没有非测试代码会格式化它们，但与第 13 节手写 `Debug` 的出处类型同类，后续可在契约里给带 `untrusted` 字段的类型手写 `Debug`。
- 不保留 ACL 与属主。NTFS 备用数据流从切片 5 起作为文档收入（第 9.1 节），已知限制：目录上的流与 Linux 的扩展属性不收；枚举失败（权限、流的个数超过 10,000）时当作没有流，不记条目；哪一条条目是流只能从条目路径（`宿主:流名`）看出（`counts.streams` 只给个数）；对象存储连续读写失败的升级计数（第 8.2 节）只数宿主条目，不数流。
- Linux 与 macOS 分支（`O_NOFOLLOW`、父目录 fsync、`(dev, ino)`、`statfs` 类型）按平台规则编写，CI 的 Linux 任务首次运行才能验证；macOS 的 `F_GETPATH` 复核随 macOS 支持（推迟到 M4，D179）。
- Windows 透明重解析点（云、WOF、重复数据删除）与云占位的行为需要实机〔D〕验收；单文件大小上限默认不设（D34）。
- 同步：`ing_document` 的四个内容字段合并时必须一致，不一致告警（M4）；批次 S 类只带身份与来源。
