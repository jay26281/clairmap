# ADR-0032 导入与加密对象存储：核心只读字节，文件先行、数据库后行，内容级文档与批内确定的出处

- 状态：已接受（第 2 条里 Zone.Identifier 的例外已于 2026-11-30 获用户批准；第 11 条是同日对抗式审查之后的修订）
- 日期：2026-11-30
- 决策编号：D29、D30、D31、D32、D33、D34（D31 见第 2 条）
- 相关需求：ING-001–008、ING-010–012、NTE-001、NTE-002、SEC-004、SEC-006、SEC-011、LOG-001、LOG-004、NFR-001、NFR-002、NFR-005、NFR-006、ARC-005、ARC-007、ARC-009、PLT-018、PRJ-006、SBX-001、PRS-005

## 背景

M1 切片 2 要让“安全地收、存”闭环：用户把文件、文件夹或一段文字交给 clairmap，clairmap 流式算出内容哈希、判重、加密写入对象存储、记录批次与出处、给出导入报告；中途被杀掉或断电，重跑同一条命令就能接着导。此前 `modules/ingest`、`modules/note`、`infra/vault` 只有占位，对象流式加密（ADR-0025）、确定性 ID（ADR-0019、ADR-0030）、可同步存储约定（ADR-0027）、审计唯一入口（ADR-0028）、SQLCipher（ADR-0029）已经就位。

约束来自 AGENTS.md 的安全红线：不可信文件只能在沙箱 worker 里识别、解析、展开（红线 2）；明文、凭据、密钥与资料里的路径名不进日志、错误、临时文件（红线 1）；审计不可绕过（红线 5）；不用自增整数做跨表引用（红线 6）；不引入强 copyleft 依赖（红线 7）。沙箱 worker 到切片 3 才有，所以本切片的核心进程必须做到“收得进、存得稳、不碰内容”（Zone.Identifier 元数据流是红线 2 的唯一例外，见第 2 条）。

## 决策

### 1. 核心只读字节：红线 2 的白名单

导入阶段核心进程**只读文件字节**，不识别、不解析、不展开任何内容（Zone.Identifier 元数据流是唯一例外，见第 2 条）。

**允许**：`lstat`；以只读方式打开普通文件；读取字节；SHA-256；AEAD 加密（`infra/crypto/object`）；对文件名与扩展名做字符串比较（扩展名筛选、glob 匹配）；Windows 上读 `Zone.Identifier` 单流并按第 2 条解析（至多 4096 字节，红线 2 的唯一例外）；笔记文本的转码（BOM、UTF-8、GB18030 回退，只作用于用户自己交来的文本）。

**禁止**（机器检查只覆盖其中一部分，其余靠评审，分工见下）：
- 魔数嗅探与按内容识别文件类型：`deny.toml` 禁用 `infer`、`tree_magic_mini`、`file-format`、`magic`；
- 列压缩包目录、解码图片或 XML / JSON、解析 `.lnk` 与 `.url`；
- Windows Shell API（`SHGetFileInfo`、缩略图、`IShellItem`、`ShellExecute`）、`xdg-open` 与 `open`：它们会按内容或扩展名触发处理程序；
- 访问任何外部资源（PRS-005）：跳过云占位文件（读取会触发联网下载），`Zone.Identifier` 里的 URL 只当字符串。

**机器把守的范围**：`deny.toml` 的 `bans` 只禁魔数嗅探四个 crate（`infer`、`tree_magic_mini`、`file-format`、`magic`），`cargo xtask arch` 检查这四项一直在清单里、没有被 `wrappers` 放行；xtask R11 禁止导入与随手记直接访问文件系统（含 `Path::is_symlink`）与启动子进程（`std::process`、`Command`，只有 `std::process::id()` 例外），`xdg-open`、`open` 只能经子进程启动，所以被它拦在这两个模块之外；列压缩包目录、解码图片与 XML / JSON、解析 `.lnk` 与 `.url`、Windows Shell API 没有逐项的机器检查，靠代码评审与依赖评审。

`modules/ingest`、`modules/note` 里（测试代码除外）不得直接使用 `std::fs`、`File`、`OpenOptions`、对 `Path` 的 `exists` / `is_symlink` / `metadata` / `canonicalize` / `read_dir` 等调用与 `BufReader`、`read_to_end`，也不得启动子进程（`std::process`、`Command`，只有 `std::process::id()` 例外）；源文件只经 `clairmap_platform::source` 访问；其中 `parse_zone_identifier` 在 `crates/` 下除 `clairmap-platform/src/source.rs` 与测试代码之外的全部 `.rs` 里，只准出现在 `crates/clairmap-core/src/modules/ingest/file.rs` 的非测试代码里，且恰好一处调用（唯一调用点，`use … as` 起别名也禁止），`zone_identifier` 与 `sanitize_zone_value` 在平台层之外一律禁止（xtask 规则 R11，设计稿里的 R9 顺延）。`encoding_rs` 只准出现在 `clairmap-core/src/text.rs`，`clairmap-platform/src/source.rs` 不得引用 `std::net` 与 HTTP、URL 类 crate（xtask 规则 R12，设计稿里的 R10 顺延）。

**扩展名白 / 黑名单（`import.allow_extensions`、`import.deny_extensions`）与 `--include` / `--exclude` 只是便利筛选，不是安全控制**：改个扩展名就能绕过，文件内容从不被检查。名单的作用是少导入不想要的东西，不能用来“防止”某类文件进库。

### 2. D31：Zone.Identifier（红线 2 的唯一例外，用户已批准）

`Zone.Identifier` 是 NTFS 备用数据流，记录文件的下载来源（`ZoneId`、`ReferrerUrl`、`HostUrl`），ING-008 要求把它作为“自动来源”。读取它是读文件元数据，不是读文件内容，但它的内容由任何程序都能写，解析它就是在核心进程里解析不可信输入，所以要用户决定是否构成红线 2 的例外。用户 2026-11-30 答复“Allow the exception”（D31）：允许，作为红线 2 的唯一例外；AGENTS.md 红线 2 旁加了一句说明。

**边界**（超出边界的任何解析仍然只能在沙箱 worker 里做）：
- 只在 Windows 上、只对 `open_regular` 已成功的普通文件读：用 `\\?\` 路径加 `OPEN_REPARSE_POINT` 只读打开 `<路径>:Zone.Identifier`，至多读 4096 字节；
- 按 UTF-8 BOM、UTF-16LE BOM、无 BOM 解码，逐行只取 `ZoneId`、`ReferrerUrl`、`HostUrl`（`HostUrl` 存为 `origin_url`），任何格式异常整体忽略；每个值限长 2048 个字符，剔除 C0 与 C1 控制字符、双向控制字符、零宽字符；
- 解析函数 `parse_zone_identifier` 是 `clairmap-platform::source` 里的纯字符串函数：不打开、不解析、不拼接、不访问任何 URL；核心里只有 `ingest/file.rs` 一个调用点；
- URL 常带签名参数，按可能含令牌的敏感值处理：只存在加密库与命令结果里（契约字段 `origin_url`、`referrer_url`、`zone_raw_b64`，标 untrusted），不进审计、日志、错误信息与 panic 文案，不渲染成可点击的链接；遮挡模式下的遮挡随 SEC-012 的实现（切片 9）进入；带 URL 或原始字节的出处类型（`FileOrigin`、`ProvenanceKind`、`ContentContext`、`ProvenanceRow`）的 `Debug` 手写，只输出 ID、序号、长度与有无，有测试守住，解析的中间副本（解码文本、UTF-16 缓冲、清洗缓冲）放在 `Zeroizing` 里；
- 展示的“来源”取用户填写的 `source`，没有时取 `HostUrl` 并标注“自动”（`--json` 里 `source_auto = true`），库里 `source` 仍保持 `NULL`；
- **原始字节继续保存**：至多 4096 字节的 `zone_raw` 原样入库（出处记录里的可空 BLOB 字段），作为证据；解析失败或格式异常时解析字段为空，原始字节仍保存；
- 范围：Linux 与 macOS 的下载来源不在 ING-008 内。

**为什么是唯一例外**：它是文件元数据而不是文件内容，体积（至多 4096 字节）与语法（三个键的文本行）极小，解析函数不做任何 I/O；沙箱 worker 到切片 3 才有，推迟会让 ING-008 在本阶段无法验收。除它之外，内容识别、列压缩包目录、解码图片与 XML、解析 `.lnk` 与 `.url` 等一律仍在第 1 条的禁止清单里，不得援引本例外。

**机器检查**（`cargo xtask arch`，没有逃生口）：R11 对 `crates/` 下除 `clairmap-platform/src/source.rs` 与测试代码之外的全部 `.rs` 生效：只允许 `crates/clairmap-core/src/modules/ingest/file.rs` 的非测试代码调用 `parse_zone_identifier`，且恰好一处，`zone_identifier` 与 `sanitize_zone_value` 在平台层之外一律禁止，`use … as` 别名禁止；R12 检查 `clairmap-platform/src/source.rs` 不引用 `std::net` 与 HTTP、URL 类 crate，解析函数不可能去访问 URL。ING-008 由〔T〕测试覆盖，验收记录为“通过”。

**历史**：构建时在用户答复之前，先按保守做法实现（核心只读取并原样保存原始字节、不解析，契约与库表已预留 `zone_id`、`origin_url`、`referrer_url`、`source_auto`），用户批准后切换为上面的做法，库表与契约字段没有变。

### 3. 标识与派生

| 对象 | 公式 |
|---|---|
| `sha256` | SHA-256(明文)，只存加密库，用于展示与导出，不进对象路径 |
| `object_id` | HMAC-SHA256(项目 ID 密钥, sha256 的 32 字节)（ADR-0025）；对象文件名是它的 64 位小写十六进制，也是对象块的关联数据 |
| `document_id` | `doc_` + hex(object_id) 的前 32 位；内容级 ID，共享项目密钥的两端一致 |
| `batch_id`、`note_id`、`version_id`、`task_id` | UUIDv7 |
| `provenance_id` | `prv_` + hex(HMAC(id_key, "prov" ‖ 0x00 ‖ batch_id ‖ 0x00 ‖ 源文件绝对路径的编码字节))的前 32 位；笔记用 `"note" ‖ 0x00 ‖ note_id` 代替路径 |
| `request_key` | hex(HMAC(id_key, "req" ‖ 0x00 ‖ 规范化请求 JSON))的前 32 位，判断“同一个导入请求” |

字段之间用 0x00 分隔（与 ontology.md 一致，不改既有 ID 公式）；`labelled` 遇到任何部分含 0x00 就返回错误，不静默拼接。同一内容只有一个文档与一个对象，每次“出现”是一条出处；出处 ID 在批内由源路径确定，所以续导幂等。

### 4. 对象存储

- 布局：`objects/ab/cd/<对象 ID>`（ADR-0025 v1：39 字节头部加 64 KiB 块）与 `staging/<UUIDv7>.tmp`（暂存，只含密文，写入期间持有独占锁）；暂存在 `objects/` 之外，`project_size` 与销毁记录只数 `objects/`。
- **文件先行、数据库后行**：暂存文件写完 `sync_all`，新建分片目录自下而上对其父目录 fsync，之后发布，数据库提交一定在这之后。崩溃或断电最多留下暂存文件与孤儿对象，库里有行则对象在盘上。
- **硬链接发布**：用 `hard_link(暂存, 最终)` 发布，与 `keystore/files.rs` 的 `publish_with` 同一机制。成功则删暂存名；`AlreadyExists` 时丢弃暂存文件，**永不覆盖**；只有在 `Replace` 模式（对象缺失或损坏时的自愈）才先删坏对象再链接。
- **分片目录自愈**：缓存里的一级分片目录被外部删除时，写入同一一级目录下的新二级目录会得到 `NotFound`（`ProjectGone`）：清缓存、从一级目录起重建一次；`objects/` 本身不在仍是 `ProjectGone`，不重建（项目被删后不会被重建）。
- **不原子降级**：文件系统不支持硬链接（FAT、exFAT、部分 FUSE）时，降级为“检查后 `rename`”。此时发布不是原子的：两个进程恰好同时发布同一个对象，后者可能覆盖前者；因为同一对象 ID 的内容等价（内容寻址），只影响并发读者可能读到重写中的文件，不影响正确性。ADR 与 crypto.md 写明这一点。
- **Windows 的元数据日志假设**：Windows 没有目录 fsync。硬链接与新建目录的持久性依赖 NTFS 与 ReFS 的元数据日志（日志保证目录结构一致，但断电后最近一组目录项可能丢失）；FAT 类卷不保证。对策是续导时复核最近 2048 个已完成条目的对象、`check` 全量复核，以及掉电模拟测试。Windows 共享冲突与拒绝访问（杀毒软件扫描新文件是常见原因）按 20 / 50 / 100 / 250 / 500 ms 重试五次；用尽后仍是共享冲突或锁冲突的返回 `VaultError::Locked`（被别的程序占用，不是损坏，不重写，第 11 条）。
- **复用已有对象前必须校验**：库里有行的重复项做廉价检查（文件存在、头部合法、长度与记录一致），不通过就按新内容重写并计入 `repaired`；库里没有行而文件在（孤儿）做完整校验，通过才沿用，失败则重写。
- 只提供 `read_to_vec(id, max_len)` 与 `verify(id)`；按范围读取已由 ADR-0034 落地：打开时校验头部、长度与末块，只交出已认证的块，明文只在内存（docs/specs/sandbox.md 第 9 节）。暂存清扫只在导入开始时做一次，只处理 `<UUID>.tmp` 普通文件，先拿到锁才删；清扫门槛是修改时间早于 60 秒（`STAGING_STALE`，第 11 条）。孤儿不回收（尚无文档删除命令，切片 10）。
- **销毁清单摘要（D32）**：不扩展到对象内容哈希。摘要覆盖对象路径与密文大小；路径里的对象 ID 由内容派生，摘要不再读取对象内容。

### 5. 项目库表与同步类别

迁移：`ing` v1、`nte` v1、`job` v1，聚合顺序 `aud`、`job`、`ing`、`nte`。全部 `STRICT`，枚举型文本列不加 `CHECK`，没有自增整数，跨表引用全是文本 ID。表还没有发布，同步类别现在定死：

| 表 | 类 | 同步 | 内容 |
|---|---|---|---|
| `ing_document` | S | 是 | 内容事实：document_id、object_id（唯一）、sha256、size；合并时这四项必须一致 |
| `ing_object` | L | 否 | 本机对象文件事实：object_id、document_id、key_id、stored_size |
| `ing_batch` | S | 是 | 批次身份：batch_id、kind（import / note）、source、on_duplicate |
| `ing_batch_run` | L | 否 | 本机运行结果：state（只存 running / done）、规范化请求（含绝对路径）、request_key、runs、计数 |
| `ing_provenance` | S | 是 | 出处：provenance_id、batch_id、document_id、method、ordinal、路径、文件名、大小、文件时间、来源、Zone.Identifier 相关字段（原始字节 `zone_raw` 与解析出的 `zone_id`、`origin_url`、`referrer_url`） |
| `ing_item` | L | 否 | 批内条目结果：状态、原因码、路径、大小 |
| `nte_note` | S | 是 | 稳定的笔记 ID（不存可变的当前版本号） |
| `nte_note_version` | S | 是 | 版本；顺序按 (created_hlc, created_by, version_id)，编辑切片追加行 |
| `job_task` | L | 否 | 最小任务队列：唯一 (kind, subject_id, generation)；新文档入库的同一事务里入队 `Parse`，重复内容不入队 |

S 类带五列元数据（`created_by`、`created_hlc`、`updated_by`、`updated_hlc`、`deleted`），删除用墓碑；`ing_item`、`ing_batch_run`、`ing_object`、`job_task` 不同步、不随项目导出。批次对同步只带身份与来源。列名避开 xtask R1 保留的前缀。

### 6. 导入流水线

- **请求**：根路径先校验原始文本再取绝对路径（`std::path::absolute` 会改写 `CON`、`file.` 一类名称）；Windows 上拒绝备用数据流写法、设备路径、保留设备名与以点或空格结尾的名称（改用 `\\?\` 形式）。根可以是链接，解析一次后遍历规范路径，后代一律不跟随。根去重、嵌套根取内层、本机数据与密钥目录按**路径前缀与文件标识**双重排除（硬链接形式的副本也会命中）。
- **遍历与跳过**：迭代式深度优先，目录内按文件名的原始编码字节排序（确定性）；按固定顺序判定并记稳定原因码（`own_data`、`system_folder`、`symlink`、`cloud_placeholder`、`reparse_point`、`special_file`、`other_filesystem`、`pseudo_filesystem`、`loop`、`hidden`、`not_recursive`、`too_deep`、`excluded`、`not_included`、`extension_denied`、`extension_not_allowed`、`too_large`、`dir_too_large`、`path_too_long`；失败另有 `not_found`、`permission_denied`、`locked`、`source_changed`、`path_changed`、`insufficient_space`、`io_error`、`invalid_name`）。原因码只追加，读取方容忍未知值（契约里这些字段是字符串）。
- **隐藏文件（D30）**：默认导入，`--skip-hidden` 或 `import.skip_hidden` 关闭（取“或”）；无条件跳过 `System Volume Information` 与 `$RECYCLE.BIN`。
- **大小上限（D34）**：默认不设，写入新对象前预检可用空间（`size + 64 MiB` 保留量 + 在途字节），不足记 `failed(insufficient_space)`，续导会重试。
- **源文件的安全访问**：只请求读权限，不修改、不移动、不删除源文件；Unix 用 `O_NOFOLLOW`、`O_NONBLOCK`、`O_NOCTTY`，尽力 `O_NOATIME`；打开后复核句柄无重解析标志、是磁盘文件、最终路径等于期望路径（挡住“检查之后被换成链接”与中间目录被换）；所有 unsafe 封装在 `clairmap-platform`。残余风险：没有 `openat` 式逐级保护，对其他本地用户可写的投递目录不安全，写进用户文档；`cap-std` 与 `openat2` 的评估作为切片 3 的独立小项，不并入沙箱。
- **读取**：一律有界（读取上限 = lstat 长度 + 1，多读一个字节记 `source_changed`）；不超过 4 MiB 的文件读一遍，更大的文件第一遍算哈希，第二遍加密并重算哈希与长度，不符则 `source_changed`；缓冲预分配、用后清零。
- **并发与提交**：N 个工作线程只做 I/O 与加密，提交线程严格按遍历序号升序提交（重排窗口同时按条目数 16384 与估算字节数 32 MiB 限界，路径再长内存也有界），每 256 项或 300 ms 一个事务，整个导入是一个长操作（`begin_op`，审计只记开始与结束两条）；“首次出现”与线程调度无关。
- **重复（ING-005）**：`append`（默认）不重复存储、不重复入队，追加一条出处；`remind` 不追加出处，只在报告里提醒。
- **续导**：重跑同一请求即续导；“中断”是派生状态（库里 `running` 而没有存活的长操作），不单独落库；`begin_op` 以批次 ID 为目标做互斥（`OpSpec::exclusive`），同一批次同时只有一个进程在续，同一项目可有多个导入并行（多进程并发写同一个项目时的忙重试见第 11 条，有 4 个进程各导入 2000 个文件的集成测试）。续导对最近 2048 个已完成条目复核对象；重做的条目沿用上次的状态与出处引用，重做时源文件内容已变则记 `failed(source_changed)`，不改写指向。
- **错误分类**：条目级失败（含对象文件被别的程序占用的 `locked`）记原因码并继续（最终 `PARTIAL`）；存储写满、数据库忙在 5 分钟总期限内重试仍等不到写锁、完整性、对象存储自己的读写错误连续 64 个条目失败、项目目录消失为致命，已提交的保留；参数与策略错误在开始前拒绝，不建批次。错误类型（`IngestError`、`VaultError`、`NoteError`）不含路径，由测试扫描源码守住。

### 7. 随手记

输入三选一：`--text`、`--text -`（stdin）、`--from-clipboard`；都没给且 stdin 与 stderr 都是终端时逐行交互输入（不经 argv）。命令行参数会进 shell 历史、进程列表与 Windows 4688 审计，所以帮助与示例用 stdin（红线 8 的同类考虑）。读取有界（16 MiB 上限，超限立即报错，不读完整个输入）；解码先认 BOM，再严格 UTF-8，失败且能无损按 GB18030 解码时回退并提示所用编码（Big5 等被当 GB18030 解出乱码的风险写进风险）。

剪贴板（D33）：Windows 原生读取，unsafe 只在 `clairmap-platform`；Linux 与 macOS 经 `wl-paste`、`xclip`、`xsel`、`pbpaste`，只在 `/usr/bin` 与 `/bin` 找且要求属主为 root、组与其他人不可写，不经 shell，清空环境后只传四个显示相关的变量（macOS 另固定 `LANG=en_US.UTF-8`），3 秒超时；外部工具失败与“没有文本”一样是 `USAGE`（提示改用 stdin），只有超时是 `INTERNAL`。

两段式写入：先 `prepare_bytes`（算哈希、写对象），再在一个事务里记批次（`kind = note`）、条目、文档（若新）、出处（`method = note`）、任务与笔记行；崩溃只会留下孤儿对象，重新添加同文本得同一 ID。笔记与导入共用文档与出处，所以同文本再作为文件导入会被识别为重复（NTE-002）。

### 8. 审计、日志与名称不可信

- 审计 detail 只含计数、ID、枚举与布尔：`import` 的开始与结束事件在项目链，被拒的（归档项目、根在自身数据内）在全局链；`note_add` 是单事务事件。文件名、路径、来源、URL、笔记内容**不进**审计、运行日志、错误信息与 panic 文案。命令的结果数据里有路径与来源，这是用户自己的数据。
- **来自资料的名称一律是不可信文本**：终端输出统一经 `clairmap_core::text::safe_display` 转义（C0、DEL、C1、U+2028/2029、U+061C、双向控制字符、零宽字符与孤立代理项显示成 `\u{..}` 或 `\xNN`）；`--json` 保持原值，消费方自负转义，契约里这些字段在 Schema 说明里标 `untrusted`（带 `x-untrusted`）；下一步建议只插值批次 ID 与文档 ID，不插值名称。
- **存储的名称永不用于拼接文件系统路径**。需要落盘（导出、外部打开）时一律经 `clairmap_core::text::sanitize_file_name(name) -> Option<String>`：拒绝保留设备名、尾随点与空格、路径分隔符、`:`、控制字符，并限长，返回 `None` 表示不能用；外部打开以对象 ID 加类型扩展名命名（PRV-006），不用原文件名。

### 9. 归档、并发与项目生命周期

`import`、`note add` 取会话必须经 `open_session_for_write`，归档项目被拒（`DENIED`）并在全局链记一条 denied（PRJ-006）；读命令用 `open_session_for_read`，归档项目可读。导入期间 `project delete` 与 `archive` 以长操作的锁文件探测为准，有存活的导入就 `CONFLICT`（不需要打开加密库）；导入登记长操作之后经状态探针复核项目在注册表里的状态，已归档则 `Denied(project_archived)` 并中止登记（全局链记 denied），收窄归档与导入开始之间的检查—执行竞态（归档一侧仍有毫秒级窗口，第 11 条）；兜底：每组提交前 `stat` `project.key` 与 `objects/`，缺失即 `ProjectGone` 致命，且 `Vault` 不递归建目录，所以项目被删后不会被重建。

### 10. 依赖

新增 `globset`（导入过滤，关默认特性）与 `encoding_rs`（笔记转码），都只给 `clairmap-core`；许可证（MIT 或 Unlicense；MIT 或 Apache-2.0 加 BSD-3-Clause）已过 `cargo deny check licenses bans sources`，传递依赖共 7 个包（`bstr`、`core_detect`、`multiversion_no_op`、`scopeguard`、`simdutf8` 与两者本身）。`deny.toml` 的 `bans` 禁用四个内容嗅探 crate（第 1 条）。

### 11. 修订（2026-11-30，切片 2 对抗式审查之后）

切片 2 做完 D31 的切换后经过一轮对抗式审查，下面是由此改变或补充的决定，仍属 D29–D34 的范围。上面各条里与之相关的句子已同步改过。

- **数据库忙不放弃**：写通道（`BEGIN IMMEDIATE`、取 HLC、`COMMIT`）等不到写锁统一映射为 `DbError::Busy`，不再以 `Sql(Busy)` 的形式漏出，所以“数据库忙则重试”的逻辑真的会被触发。组提交、开批次的第一个事务、收尾的两个事务共用一个重试助手：总期限 5 分钟，退避 50 ms 起翻倍、1 s 封顶、带抖动，等待期间照常发进度事件；期满才以 `error_class = db_busy` 中止，批次留在可续状态，命令层映射为可重试的 `CONFLICT`。这取代了原先“按 100 / 500 / 2000 ms 重试 3 次”。多进程并发有集成测试：4 个进程各导入 2000 个互不相同的文件（`nfr_005_four_processes_importing_into_one_project_all_succeed`），确定性的忙等待覆盖在 `tests/busy.rs`。
- **对象存储连续失败升级为致命**（常量 `STORAGE_IO_ABORT_STREAK = 64`）：对象存储自己的读写错误（`VaultError::Io`，暂存与发布）连续 64 个条目失败（按遍历序数，在凑组时计；任何别的结果都把计数清零，包括成功、复用、跳过、续导时沿用、读源文件失败、`locked`、`insufficient_space`）升级为致命，`error_class = storage_io`，已提交的保留，批次留在可续状态：第 64 个失败的条目也先放进当前组，所以这连续 64 个都以 `failed(io_error)` 提交，其后的条目留给续导；偶发的单个失败仍是条目级 `failed(io_error)`。Windows 的共享冲突 32、锁冲突 33 不计入，它们在 `VaultError::from_io` 里已归为 `Locked`。理由：暂存目录的权限坏了或数据卷出了问题时，每个文件各自慢速失败，批次最终只是 `PARTIAL`，用户得不到“环境坏了”的提示。命令层映射为 `INTERNAL`，提示检查数据目录的权限与磁盘。已落地，验收见 docs/acceptance/M1.md 的 NFR-005 行。
- **对象文件被别的程序占用是 `VaultError::Locked`，不当作损坏**：Windows 的共享冲突（32）与锁冲突（33）按 20 / 50 / 100 / 250 / 500 ms 退避重试用尽后仍冲突，读、校验、发布、`Replace` 删除对象都返回 `Locked`（`Display` 是固定文案、不含路径；只在 Windows 上出现）；拒绝访问（5）也先按瞬时占用重试，但用尽后仍是普通的 `Io`，因为它可能是真正的权限问题。`check_cheap` 对应 `Health::Locked`。导入遇到它记条目级 `failed(locked)`：既不复用也不重写（否则好对象会被当作损坏而重写），对象原封不动，批次 `PARTIAL`，放开后重跑即续导；一致性检查把它保守地记入 `damaged`；随手记遇到时是 `CONFLICT`，提示稍后重跑，不建议 `doctor`。此前占用重试用尽后会被当作损坏重写。
- **重复项的自动来源**：`DuplicateInfo` 也有可选的 `first_source_auto`：首次出处没有用户填的来源而有下载地址时，`first_source` 取下载地址并置 `true`（`false` 时不输出），与出处条目、文档摘要同一规则（共用 `effective_source`）；重复项的文本输出与随手记的重复提醒同样标注“（自动）”。
- **暂存清扫门槛 60 秒**（原为 1 小时）：暂存文件的锁在发布前释放到 `hard_link` 之间只有毫秒级，`try_lock` 才是主要防线，门槛只是第二道；被杀之后下一次导入就能清掉半截暂存文件。
- **重排窗口同时按估算字节限界**：每个已派发而未提交的条目带着几份路径文本，只按条目数限界时，路径很长的资料会把峰值内存抬到几百 MiB（审查实测 17000 个文件、12 层各 250 个字符的目录：37 MiB 涨到 328 MiB）。窗口现在同时受条目数（16384）与估算字节数（32 MiB）限制，内存上界与路径长度无关。
- **重做的条目沿用上次的状态与出处引用**：掉电之后复核发现最近一组的对象丢了，重做这些条目时，`remind` 策略对已有内容不写出处，条目仍指向上次的出处，不再被覆盖成空；重做时源文件的内容已经变了，不改写条目的指向、不登记新内容，记 `failed(source_changed)`，让用户用新批次重新导入。
- **批次状态 `unknown`**：读不了某个批次的操作锁文件时，`batch list`、`batch show`、导入报告只把那个批次显示为 `unknown`，不再让整条命令失败；续导、归档、删除仍用严格判断，读不了就报错，不猜。
- **导入登记之后复核项目状态**：命令层把项目在注册表里的状态读取包成探针放进导入请求，核心在登记长操作之后复核一次：已归档则 `Denied(project_archived)`、全局链记 `denied`，其他状态 `Conflict`。这收窄了归档与导入之间的检查—执行竞态；归档一侧“查有没有存活的导入”与“提交归档”之间仍有毫秒级窗口，留待后续。
- **没有任何可见字符的笔记正文按空处理**（产品决定）：只有空白、控制字符与零宽、双向控制、BOM 等格式字符的正文，在屏幕上什么也看不到，存下来只会成为一条看不见的笔记，所以与空文本一样是 `USAGE`，不写对象、不记事件；有可见字符时原样保存。需求 NTE-001 的措辞没有涉及空文本，不需要变更需求。
- **来源说明的字符集**与终端显示要转义的字符集一致：批次来源、`--source-for` 与项目名称共用同一份（`clairmap_core::text::is_unsafe_char` 加控制字符），所以行与段分隔符、阿拉伯字母标记、蒙古文元音分隔符等也被拒。
- **交互输入的条件**是 stdin 与 stderr 都是终端（提示写在 stderr，看不到提示就不盲等）；交互输入读取失败（不是 UTF-8 的输入等）中止并以 `USAGE` 失败，已输入的内容不保存。
- **剪贴板外部工具的失败**（启动失败、被信号终止、非零退出且有输出）与“没有文本”一样是 `USAGE`，提示改用 stdin；Linux 上 `xclip`、`wl-paste` 在空剪贴板时以非零退出码结束且没有输出，归为“没有文本”；只有超时是 `INTERNAL`。

## 后果

- 正面：导入阶段的攻击面最小（只读字节，不碰内容）；崩溃、断电、杀毒软件占用都能靠“重跑同一条命令”恢复，结果与一次完成等价；同一内容只存一份，出处完整；表的同步类别在发布前定死，M4 的同步不必迁移表结构；名称不可信的规则从第一天起写进契约与 Schema。
- 负面：读大文件两遍；对象 ID 与哈希只能在持有项目 ID 密钥时对账；Windows 上依赖文件系统元数据日志，FAT 类卷不保证；没有逐级 `openat` 保护，投递目录必须是用户独占的；D31 的例外让核心进程要解析一段任何程序都能写的不可信文本（`Zone.Identifier`）：残余风险靠纯字符串函数（不做 I/O、不碰 URL）、至多 4096 字节与 2048 字符的限长、控制字符与双向、零宽字符的剔除、格式异常整体忽略，以及 xtask R11（唯一调用点）与 R12（源文件访问层无网络类型）控制；URL 可能含令牌，遮挡模式下的遮挡要等 SEC-012（切片 9），在此之前命令输出里按默认不遮挡（D17）显示明文，但不渲染成可点击链接，也不进审计与日志。
- 残余风险与后续：孤儿对象无回收命令（切片 10）；Ctrl-C 按崩溃路径处理，审计里一条 `interrupted` 要到下次打开项目库才补记（切片 11 评估信号处理）；归档一侧与导入开始之间仍有毫秒级窗口（第 11 条）；云占位与透明重解析点（OneDrive、Compact OS、重复数据删除）的行为需要 Windows 实机〔D〕验收；`cap-std`、`openat2` 的逐级无链接访问的评估作为切片 3 的独立小项，不并入沙箱；macOS 的 `F_GETPATH` 复核随 M2。
- 需要同步的文档：`docs/specs/` 的 storage、crypto、command-api、log-events、ontology、sync 与新增的 ingest.md；`docs/requirements/01-requirements.md` 升版本并在附录 C 记录；`docs/acceptance/M1.md`。
