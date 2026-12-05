# ADR-0036 切片 5：压缩包展开、子文件血缘、加密文件的口令与更多 Rust 解析器

- 状态：已接受（第二稿吸收用户 2026-12-03 的三条意见；用户同日答复“开工，含第三波”：带 ★ 的取舍按稿执行，PRS-014 提前到 M1；RAR 的最终选择在技术验证 V5 之后请用户确认）
- 日期：2026-12-03
- 决策编号：D60–D70
- 相关需求：ING-009、ING-010、PRS-003、PRS-004、PRS-005、PRS-007、PRS-012、PRS-014、SBX-002、SBX-005、SBX-006、LOG-005、PLT-018、ARC-010、ARC-011

## 背景

切片 4 交付了 IR 落库、文本类解析器与 CLI 预览（ADR-0035）。库里现在有一批记为“暂不支持”的文档：压缩包、Office、PDF、图片、邮件等。切片 3 已经搭好了容器类所需的大半管道：

- 协议里有 `child` 帧与数据帧、子文件的哈希重算与加密暂存、整棵树的预算（sandbox.md 第 8.7、10 节）；
- `job_task` 有 `root_task_id`、`depth`、`tree_children`、`tree_child_bytes`；
- `done.status = password_required` 会让任务进 `blocked`；`blocked` 的解除规则是代次加一（第 12.8 节）。

还缺的是：没有任何容器类的生产种类；子文件暂存之后不会成为文档（切片 3 的已知限制：“子文件派生的任务不入队”）；`ing_provenance` 记不了“来自哪个压缩包”；口令没有收集的途径；附录 B 的 Rust 格式只做了文本类。

本切片的范围按路线是：沙箱内展开 zip、7z、rar、tar、gz、bz2、xz，限层数、总量与压缩比，加密压缩包与血缘，子文件作为新文档各自入队；xlsx·xls·ods、html·mht、eml·msg、密钥与证书、运维连接配置、drawio·vsdx、ofd、evtx·reg 等 Rust 格式与隐藏内容（含 NTFS 备用数据流）；ZIP 内 GBK 文件名在这里验收。docx、pptx、PDF、老版 Office 与 WPS 在切片 7（Python），图片 OCR 在切片 6。apk、ipa 等移动应用包按路线在 M2（PRS-014）；用户 2026-12-03 要求考虑怎样解析，方案见 D70，建议把解析部分提前到本切片的第三波。

约束：

- 红线 2：识别、解析、展开都只在 worker 里做；核心只按扩展名（字符串比较）选种类。成员名、附件名是不可信文本，绝不当作文件系统路径使用。
- worker 不依赖 `clairmap-core`、数据库与网络类 crate；Linux 上是静态 musl，Windows 上不得导入 `bcrypt.dll`；worker 读不了任何文件（只经 `read` 帧取输入）、哪里都写不了。
- 红线 8：口令不经命令行参数。红线 1：口令不进日志、错误信息、审计细节、尝试记录与临时文件。
- parse 模块不读 `ing_` 表，ingest 不读 `prs_` 表（ARC-005），跨模块只走公开函数。

## 决策

### D60 容器类种类与分派

1. 新增生产种类 `container`（`WorkerKind::Container`）：Rust 实现，可执行文件仍是 `clairmap-worker`，**容器类**（`max_children` 大于 0），可锁死，不关闭任何缓解策略。凡是可能回传子文件的格式都由它处理：
   - 压缩包：zip、7z、rar、tar、gzip、bzip2、xz；
   - 工作簿：xlsx、xlsm、xlsb、xls、et、ods（嵌入对象与图片是子文件）；
   - 邮件与网页存档：eml、msg、mht / mhtml（附件与内嵌资源是子文件）；
   - 基于 ZIP 的版式与图示：vsdx、ofd（图片是子文件，留给 OCR 的切片）。
2. 非容器类的新格式都进已有的 `text` 种类：html、drawio、密钥与证书（含 DER、PKCS#12、JKS 这些二进制形态）、运维连接配置、reg、evtx、“只识别不解析”的几类。种类标识只追加、不改名，所以 `text` 这个标识沿用，含义扩为“Rust 的非容器类种类”（规范里写明）。
   不再为每类格式各开一个种类：同一个可执行文件里，种类之间唯一有安全意义的差别是能不能回传子文件。
3. 解析器（版本各自独立，规则同 D51 第 2 点）：

   | 种类 | 解析器 | 处理 |
   |---|---|---|
   | `container` | `clairmap.archive` | zip、7z、rar、tar、gzip、bzip2、xz |
   | `container` | `clairmap.workbook` | xlsx、xlsm、xlsb、xls、et、ods |
   | `container` | `clairmap.mail` | eml、msg、mht / mhtml |
   | `container` | `clairmap.visio` | vsdx |
   | `container` | `clairmap.ofd` | ofd |
   | `container` | `clairmap.app` | apk、aab、xapk / apks、ipa、hap、wxapkg（D70） |
   | `text` | `clairmap.html` | html、htm、xhtml |
   | `text` | `clairmap.drawio` | drawio、dio |
   | `text` | `clairmap.keys` | PEM、DER、PKCS#8、PKCS#12、JKS / JCEKS、OpenSSH 私钥、PuTTY ppk、known_hosts、authorized_keys |
   | `text` | `clairmap.connection` | rdp、ovpn、WireGuard 配置、ssh_config、tnsnames.ora（odbc.ini 走 `clairmap.config` 的 ini） |
   | `text` | `clairmap.reg` | reg（REGEDIT4 与 Windows Registry Editor 5.00，ANSI 或 UTF-16LE） |
   | `text` | `clairmap.evtx` | evtx |
   | `text` | `clairmap.provision` | mobileprovision（D70） |
   | `text` | `clairmap.identify` | 只识别不解析：KeePass（kdbx）、整体加密的 Office 文档、PGP 加密数据等；SQLite、mdb 仍走字符串兜底并带识别结果 |

4. 分派：核心的扩展名表（`EXTENSION_TABLE`）把上表的扩展名登记到对应种类；魔数族表（`FAMILY_TABLE`）把 zip、ole、7z、rar、tar、gzip、bzip2、xz 登记到 `container`。改了扩展名的文件仍经 `text` 种类验魔数后改派一次到 `container`（D51 第 4 点不变）。
5. **容器内的细分在 worker 里做**（核心看不到内容）：
   - ZIP：看中央目录的条目名——有 `xl/workbook.xml`（或 `xl/workbook.bin`）是工作簿；`mimetype` 条目的内容是 ODF 的哪一种（ods 进工作簿；odt、odp 暂不支持）；`visio/document.xml` 是 vsdx；`OFD.xml` 是 ofd；`word/document.xml` 是 docx、`ppt/presentation.xml` 是 pptx（暂不支持，随切片 7）；有 `AndroidManifest.xml` 是 apk（aab、xapk、hap 各有标志文件）、`Payload/` 下有 `.app/` 是 ipa，交给 `clairmap.app`（D70）；其余（含 jar、war、ear）按普通压缩包展开；
   - OLE：看根目录的流名——`Workbook` / `Book` 是 xls（et 同）；`__properties_version1.0` 与 `__substg1.0_` 前缀是 msg；`WordDocument` 是 doc / wps，`PowerPoint Document` 是 ppt / dps（暂不支持，随切片 7）；`EncryptedPackage` 是整体加密的 Office 文档（只识别）；
   - “暂不支持”的细分结果以 `done.status = unsupported` 结束，`ir-head` 不发；核心照 D51 第 5 点写一行没有块的结果，识别出的族用细分后的名字。
6. `MagicFamily` 只追加：细分后的族（docx、pptx、odt、odp、doc、ppt、apk、ipa、加密 Office、kdbx、evtx、JKS 等，清单在第 0 步冻结）。D51 第 6 点的自动重排按族名匹配，所以切片 7 登记了 docx 的种类之后，这些文档会自动重排。本切片合并后，切片 4 记为“暂不支持”的压缩包、工作簿、邮件同样自动重排。
7. **jar、war、ear 按普通压缩包展开**：Spring Boot 之类的包里常有 `application.yml`、`*.properties`，口令与连接串是常见发现。代价是 class 文件多的包展开的文件很多，按 D62 第 3 点的预计耗时提醒。apk、ipa 等移动应用包不当普通压缩包展开，由 `clairmap.app` 有选择地展开（D70）。

### D61 子文件成为文档：出处与血缘（ING-009）

1. 任务以 `ok`（或第 D63 条第 3 点的 `password_required`）结束时，在记 `done` 的同一个写事务里，parse 调用 ingest 的新公开函数 `record_children`，对每个子文件：
   - 发布对象（从子文件暂存移入对象存储，同导入的写入协议）；
   - 内容是新的：建 `ing_document`，并按 `enqueue_once` 入队解析任务，`root_task_id` 继承父任务的根，`depth` 为父任务加一；
   - 内容已在库里：不重复存储、不入队，只追加一条出处（同导入的 `append` 策略）；
   - 写一条“成员”出处（下面第 2、3 点）。
   切片 3 的已知限制“子文件派生的任务不入队”随之关闭。
2. `ing` 模块迁移 0002：
   - `ing_provenance` 加可空列 `parent_document_id`（所在容器的文档）与 `relation`（`archive_member`、`attachment`、`embedded_object`、`embedded_image`、`stream`）；
   - `method` 增加 `member`（容器内的子文件）与 `stream`（NTFS 备用数据流，第 D67 条）；这两种出处 `parent_document_id` 必填；
   - 成员路径放 `rel_path`（展示形式），名称有损时无损字节放 `path_raw`（同导入的规则，至多 4 KiB）；`file_name` 是路径最后一段；`size` 是子文件字节数；`file_modified_ms` 取容器里记录的修改时间（不可信，只作展示）；`abs_path` 为空；
   - 升级测试框架加一条用例（NFR-006），冻结点 `ing`@1。
   路线原写的是 `parent_provenance_id`。改指向**文档**的理由：展开是按内容做的（同一个压缩包导入两次只有一个文档、只展开一次），成员挂在某一条出处下面反而说不清；从容器文档再往上，用它自己的出处就能一直回溯到磁盘上的原文件。
3. 成员出处的 ID 是确定的：`prv_` + hex(HMAC(id_key, `"member"` ‖ 0x00 ‖ `parent_document_id` ‖ 0x00 ‖ `relation` ‖ 0x00 ‖ 名称的无损字节 ‖ 0x00 ‖ 同名序号))[0..32]。所以重新解析同一个压缩包（代次加一、解析器升级、补了口令）不会生出重复的出处；两台设备各自展开同一个压缩包，得到相同的出处 ID，以后同步时自然合并。已存在的 ID 不重写。
4. 批次：`ing_provenance.batch_id` 不能为空，而展开与导入在时间上是两件事。消费运行第一次发布子文件时建一个种类为 `expand` 的批次（`ing_batch.kind` 新增取值），本次运行里的成员出处都挂在它下面，运行结束时记 `done`。`batch show` 能看到“这次解析展开了哪些成员”。一次运行没有展开任何东西就不建。
5. 容器自身的 IR：
   - 每个条目一个新类型的块 `member`（`kind.type` 只追加），`text` 是成员路径，`locator.member` 同值，属性有 `entry`（`file`、`dir`、`link`、`other`）、`size`、`packed_size`、`modified`、`encrypted`。目录、符号链接、被跳过与被截断的条目也列出：成员名本身就是线索（“VPN 账号.xlsx”），即使内容没有展开；
   - 压缩包注释、邮件头、工作簿属性等是 `metadata` 块；
   - `ir.md` 第 10 节“压缩包只有 children”一行随之改写。
6. 成员名的处理：
   - 名称原样保存（含 `../`、绝对路径、盘符、控制字符），只用于展示与按最后一段的扩展名分派；子文件只以对象形式存在，从不写成磁盘上的文件，不存在路径穿越的问题；
   - 显示一律经 `text::safe_display`；下一步建议里不插值名称（同导入的规则）；
   - worker 回传解码后的名称与（有损时）原始字节，编码识别在 worker 里做（第 D64 条）。`ir-refs.children` 增加可选字段 `name_raw`（Base64，至多 4 KiB）、`name_encoding`、`modified`；`member` 块与子文件引用按 `child` 帧的顺序对应，规则同 sandbox.md 第 11.2 节。
7. 展示：
   - `doc show` 增加“所在位置”：从最早一条成员出处往上回溯到磁盘上的文件，写成 `外层.zip › a/内层.rar › b/c.txt`（至多 8 层，与层数上限一致；同一内容出现在多处时显示最早一处并注明另有几处）；容器文档显示成员数与已展开数；
   - `doc list --parent <文档>` 列出某个容器的直接子文件；
   - `doc provenance` 的成员条目带所在容器的文档 ID 与关系。

### D62 展开的安全上限、炸弹判定与按预计耗时提醒（sandbox.md 第 10、11.4 节定稿）

用户 2026-12-03 提出：整棵树展开多少，不要用固定的数量卡死，而是按本机的实际性能估算后续要处理多久，超过一定时间就提醒用户是否继续。据此把限额分成两类：防攻击的**安全上限**，超出即拒绝、不问；正常资料的**处理量**，不设固定上限，按预计耗时提醒。

1. 安全上限（核心执行，超出即 `archive_limit`，不问用户；暂定值，轨道 E 实测后定稿）：

   | 项 | 上限 | 防的是什么 |
   |---|---|---|
   | 容器层数 | 8（层数为 8 的任务不得回传子文件） | 无限嵌套、自包含的 ZIP |
   | 整棵树的放大倍数 | 子文件累计字节超过根文件长度的 1,000 倍，且超过 1 GiB | 多层嵌套的炸弹（每层都不显眼，乘起来很大） |
   | 单个任务回传的子文件数（`max_children`） | 200,000 | 一次提交的事务与暂存过大 |
   | 整棵树的子文件数 | 1,000,000 | 库与队列被灌爆；正常资料碰不到 |
   | 可用空间 | 每个子文件写入前，声明的长度不超过可用空间减保留量（原规则，原因 `insufficient_space`） | 磁盘写满 |

   切片 3 的暂定值（每棵树 1 万个、200 倍、20 GiB）作废：数量与总字节不再是安全问题，而是“要花多久”的问题，改由第 3、4 点处理。
2. worker 的炸弹判定（低于核心的上限，ADR-0034 第 7 节的要求）：
   - 单个成员：已解出的字节超过 64 MiB **且**超过它的压缩后字节的 1,000 倍，是炸弹特征（边解边算，越线立即停）；
   - ZIP：条目在文件里的区间互相重叠（重叠式 ZIP 炸弹），是炸弹特征；
   - 实际解出的字节多于条目自报的长度：该成员按损坏处理（不回传），容器标 `partial_failure`；
   - 成员数超过 `max_children`：之后的成员不回传，标 `truncated`，`member` 块照常列出（内容层）；
   - 炸弹特征一经发现，整份容器以 `archive_limit` 失败（ING-009 的“拒绝”），已暂存的子文件丢弃。整棵树超出安全上限时只让当前任务失败，已完成的任务不回滚（第 10 节原规则）。
3. ★ **处理量按预计耗时提醒**：
   - 估算的依据是本机实测：核心本来就为每次尝试记耗时与输入长度（尝试记录，本机类）。按 worker 种类，取本项目最近 500 次成功尝试，拟合“每份文档的固定开销 + 每 MiB 的耗时”；本项目还不到 20 次时，用随包的保守初值（取切片 4 实测的每秒文档数）。除以并发数（`sandbox.workers`）得到预计墙钟时间；
   - 判断时机：容器任务提交、子文件入队之后，算这棵树里还排着的任务的预计耗时（子文件的长度已知，种类按扩展名查，嵌套的容器按已知部分算）；
   - 超过阈值 `parse.confirm_minutes`（新配置键，缺省 30 分钟，本机层与项目层都可设，0 表示从不提醒）时：
     - 交互终端里提示：“压缩包 X 展开出 N 个文件（共 Y），按本机速度预计还要 Z 分钟。继续 / 暂缓这个压缩包 / 本次都继续”。提示期间别的树照常处理，只有这棵树的任务等回答；
     - 选“继续”后，同一棵树的预计耗时再翻一倍才再问；选“暂缓”，这棵树还排着的任务进新状态 `held`（不是终态，消费时跳过），以后用 `parse run --resume-held [<文档>]` 接着处理；
     - 非交互时按新配置键 `parse.on_long_tree`：`continue`（缺省，照常处理，结果里给出预计耗时与提示）或 `hold`（直接暂缓，结果里列出，下一步建议 `parse run --resume-held`）。缺省继续，是“能提醒就不拒绝”；
   - 展开本身（解压、加密写入）发生在提问之前，受可用空间与安全上限约束，随时可以 Ctrl-C 中止、下次接着来。以后可以让 worker 在回传子文件之前先报成员数与声明的总长度（ZIP、7z、RAR 能事先知道），在展开前就问；本切片不做。
4. 估算的偏差：同一棵树里的嵌套容器要等它展开后才知道有多少，预计只会越算越大，所以“翻一倍再问”。轨道 E 用实测核对估算与实际的偏差，写进规范。
5. 一个压缩包的成员各自是一个任务、各进一个新 worker（ADR-0034 第 7.3 节）。一万个小文件的压缩包就是一万次 worker 启动，Windows 上约多出几分钟；这正是上面的估算要算进去的固定开销。

### D63 加密文件与口令（ING-009 的“提示输入密码”）

1. worker 认出加密（ZIP 的传统加密与 AES、7z 的 AES 与加密头部、RAR 的加密）之后，先试 `task.passwords` 里的候选口令（`worker.task` 的新增可选字段：至多 32 个，每个至多 256 字节 UTF-8）。ZIP 的传统加密按口令的原始字节计算，中文 Windows 上的压缩工具用的是 GBK：worker 对每个候选口令先试 UTF-8、再试 GB18030 编码。
   哪个候选可用，worker 在 `done.password_index`（新增可选字段）里报下标，**不回传口令本身**。
2. 判定口令对不对：AES 类格式有校验值；ZIP 传统加密的校验字节有 1/256 的误报，要再核对第一个成员解出后的 CRC。都不对是 `password_required`；口令对但数据坏是 `failed`。
3. ★ **部分加密的压缩包：能展开的先展开，其余等口令**。没有可用口令时 `done.status = password_required`，但已经发出的 IR（成员清单）与未加密成员照常落库，任务进 `blocked`，`quality` 带 `password_required`。协议随之改：`password_required` 与 `ok` 一样要求已收到 `ir-head`、可以带子文件（sandbox.md 第 8.4、8.5 节）。补上口令后以新代次重新展开，成员出处的 ID 是确定的（第 D61 条第 3 点），已经展开过的成员不会重复。头部也加密的 7z 在补上口令之前连成员名都没有。
4. ★ **项目的口令本**：
   - 每个项目一张口令表（parse 模块的 `prs_password`，在加密的项目库里），至多 32 个，按最近一次成功的时间排序；每个加密文件的任务都带上这些候选口令；
   - `password add`：从终端无回显读入（或 `--stdin` 读一行），**不接受命令行参数**（红线 8）；加进口令本，并把本项目全部 `blocked` 的任务以新代次入队、接着消费；
   - `password list`：按显示模式输出（默认不遮挡，遮挡模式下遮挡，SEC-012）；`password remove <序号>`、`password remove --all`；
   - 审计记 `password_add`、`password_remove`，细节里只有序号与个数，没有口令；
   - 口令本是本机类（L 类）：不随同步、不随项目导出。客户给的口令常常一批压缩包共用一个，存下来以后自动试，免得每次重输；不想留可以删。
5. ★ **交互提示**：`import`、`parse run`、`doc reparse` 在交互终端里运行（标准输入与标准错误都是终端，没有 `--json`、`--quiet`）且本次运行有任务进了 `blocked` 时，在结束前提示一次：“N 个加密文件需要口令，输入口令（直接回车跳过）”。输入了就等同 `password add`，接着消费，直到回车跳过或不再有新的 `blocked`。非交互时不提示，只在结果里计数，下一步建议给 `clairmap password add`。
6. 口令在核心里放在 `Zeroizing` 里，只经 `task` 控制帧在内存里交给 worker；不进日志、错误信息、审计细节、尝试记录、`notices` 与临时文件。
7. ★ **worker 新增格式解密用的密码学依赖**：解开 ZIP 的 AES（PBKDF2-HMAC-SHA1 加 AES-CTR）、7z 的 AES-256（SHA-256 迭代派生加 AES-CBC）、RAR 的 AES，要用 `aes`、`cbc` / `ctr`、`pbkdf2`、`hmac`、`sha1`（RustCrypto 的成熟实现）。
   - 这是读懂用户自己的文件格式，不是产品自己的保护机制：红线 4 与 SEC-004 约束的是产品对数据的加密，crypto.md 补一句写明这个边界；
   - `cargo xtask arch` 的 worker 禁止依赖表给这几个 crate 开例外，并加一条规则：它们只能出现在 `kinds/container/` 下；
   - 原稿写的“不引入任何取系统随机数的依赖”于 2026-12-04 取消（核实后站不住）：用正式依赖 `zip` 9.9 与 `sevenz-rust2` 0.27（开 AES）编出的 Windows 程序，导入表与现有 worker 完全相同，Rust 标准库本来就经 `bcryptprimitives.dll` 取随机数；Linux 的 seccomp 放行清单本来就有 `getrandom`。真正要守的只有“worker 不导入 `bcrypt.dll`”（Server 2016 的 LPAC 里它初始化失败），由 `cargo xtask crt-static` 检查。ZIP 与 7z 的读取与解密因此用成熟的 `zip`、`sevenz-rust2`，不自写（关掉 `zip` 的缺省特性，只开纯 Rust 的方法，不带 C 写的 zstd）。

### D64 文件名的编码（ING-010 的“ZIP 内 GBK 文件名”）

1. ZIP 条目名：通用标志位 11（UTF-8）置位 → UTF-8；有 Info-ZIP 的 Unicode Path 扩展字段（0x7075）且 CRC 对得上 → 用它；名称是严格合法的 UTF-8 且含非 ASCII → UTF-8（不少工具不置标志位）；否则按 GB18030 严格解码成功 → GB18030；否则按 CP437。ZIP 注释同一规则。
2. tar：PAX 头的 `path` → UTF-8；否则同 ZIP 的后三步。7z：UTF-16LE。RAR5：UTF-8；RAR4：有 Unicode 名字段用它，否则同 ZIP 的后三步。
3. 邮件附件名：RFC 2047 / 2231 声明了字符集就按声明（gb2312、gbk 按 GB18030 解）；没有声明同 ZIP 的后三步。msg 的名称是 UTF-16。
4. 解码有损时原始字节进 `name_raw`（第 D61 条第 6 点）。只认 UTF-8、GB18030、UTF-16、CP437，与 D52 第 8 点一致；Big5、Shift-JIS 的名称会被解成乱码，记入已知限制。

### D65 压缩格式的实现

1. 一律优先纯 Rust 实现：静态 musl 与 Windows 静态 C 运行库都省事，供应链也小。不用 C 的 liblzma（2024 年出过后门事件）与 libbz2。候选（许可证、维护状况、unsafe 用量由轨道审计，不合则换并在“验证结果”里记一笔）：
   - ZIP：`zip`（经 worker 的可寻址输入读取，下面第 2 点）；deflate、deflate64、bzip2、lzma、xz、zstd 各方法用纯 Rust 后端，不支持的方法该成员标 `partial_failure`；
   - 7z：`sevenz-rust2`；tar：`tar`；gzip：`flate2` 加 `miniz_oxide`；bzip2：纯 Rust 后端；xz：纯 Rust 的 LZMA / XZ 解码器。
2. worker 的输入只能经 `read` 帧取。ZIP 与 7z 要随机访问：worker 提供一个“可寻址的输入”，按块缓存（至多 8 块），读的范围与配额仍按 sandbox.md 第 8.6 节计；配额不够时停止并标 `truncated`。
3. `.tgz`、`.tar.gz`、`.tbz2`、`.tar.bz2`、`.txz`、`.tar.xz`（以及解压后前 512 字节有 `ustar` 标记的 gzip、bzip2、xz）**一次展开到底**：成员直接是这个压缩包的子文件，不另存一份中间的 `.tar`。否则一个 10 GB 的 tar.gz 要多存一份更大的 tar。不含 tar 的单文件压缩（`access.log.gz`）回传一个子文件，名称取 gzip 头里的原文件名，没有时取外层名去掉扩展名。
4. ★ **RAR：技术验证 V5 在三个候选里选一个**（用户 2026-12-03 指出 7-Zip 也能解 RAR，含加密的 RAR，据此改写）。纯 Rust 里没有成熟的 RAR 解压实现，候选都是 C / C++，都在沙箱里运行：

   | 候选 | 加密的 RAR | 从内存读 | 许可 |
   |---|---|---|---|
   | 7-Zip 的 RAR 部分（`Rar*` 解码器、RAR 处理器、AES） | 能解（RAR3 的 AES-128、RAR5 的 AES-256，含头部加密） | 能：7-Zip 的读取接口本来就是抽象的流（`IInStream`），实现一个经 `read` 帧取数的流即可，不改 7-Zip 的代码 | RAR 这部分是 GNU LGPL 2.1 **加** unRAR 限制（不得用来做 RAR 压缩器）；其余部分 LGPL |
   | UnRAR（RARLAB 官方解压源码） | 能解 | 不能：只能按文件名打开，要替换它的文件读取层（许可允许修改后随软件分发，须保留许可原文） | 只有 unRAR 限制，没有 LGPL |
   | libarchive | 不能解 | 能：原生支持回调读取 | BSD-2，最宽松 |

   - 7-Zip 并不绕开 unRAR 限制：它的 RAR 代码带同一条限制，另外还是 LGPL。LGPL 是弱 copyleft，红线 7 不禁止，但我们是静态链接（Linux 的 worker 是静态 musl、加载不了动态库），LGPL 要求向用户提供能重新链接的材料（worker 的目标文件，或这部分的源码与构建方法）；这一点要在发布物里落实，ARC-010 的许可证审计里记一笔，`deny.toml` 单独放行；
   - 加密的 RAR 在现场很常见，libarchive 解不了，只作“什么都不成”时的退路（只解未加密的 RAR）；
   - V5 在第 0 步的同时做，7-Zip 与 UnRAR 各做一个最小接入，比四件事：内存输入能否不改解压代码、静态 musl 与 Windows 静态 C 运行库下能否编译并过 `cargo xtask crt-static`、对样本集（RAR4、RAR5、固实、加密、头部加密、损坏）的结果、许可义务。两者都可行时**我倾向 7-Zip**：不改它的代码，升级跟随上游简单；LGPL 的义务是交付材料，不影响产品功能。结果与选择请用户确认后再开轨道 A2；
   - 都不可行的退路：RAR 只识别，用纯 Rust 读出未加密头部里的成员清单（`member` 块），内容标“暂不支持”，留到以后；
   - 若 7-Zip 接入顺利，以后可以把 Rust 一侧没覆盖的格式（cab、iso、arj、lzh、wim、cpio、rpm、deb）也交给它。本切片不做。
   - **V5 的结论与决定（2026-12-04）**：两个候选都能经回调从内存读、都能编进静态 musl 的 worker（Linux 上用 Zig 编 C++，libc++ 取自 Zig；`.cargo/config.toml` 不改），libarchive 3.8.11 的 99 个 RAR 样本（RAR4、RAR5、压缩、固实、加密、文件名加密、分卷、自解压、39 个畸形与回归样本）上都是 0 崩溃、0 挂住、0 超内存，口令选择一致。UnRAR 对不标准的文件更宽容（7-Zip 遇到不认识的头部就停读、主头部多几个字节就整个不认，会丢成员），RAR4 的符号链接目标拿得到；代价是编译慢（约 2 分 47 秒对 42 秒）、每个成员约 3 毫秒的固定开销。**用户 2026-12-04 定：用 UnRAR；许可问题这一阶段先不处理**（用户的话：目前做的东西如果最终不好用会直接放弃重做）。工程与报告在 Linux 测试机上，不在仓库里。
   - **UnRAR 的补丁为什么要做**：UnRAR 只能按文件名打开压缩包（它的 `File` 类直接调操作系统的打开与读取），而 worker 在沙箱里打不开任何文件，输入也根本不是文件——明文只在核心的内存里，由核心从加密对象按需解出、经 `read` 帧交给 worker；红线 1 又不许为了它把明文写成临时文件。所以只能把 UnRAR 的文件读取层换成“按偏移与长度向核心要字节”的回调。补丁只动这一层（约 10 个文件、净增约 160 行），解压算法一行不改；升级 UnRAR 时重新套用（V5 留有套用脚本）。
   - **FFI 的 `unsafe`**：调 C++ 必须写 `unsafe`。例外只开给 worker 里专门的 FFI 文件（`kinds/container/rar/ffi.rs`），`cargo xtask arch` 的 `unsafe` 白名单登记它，AGENTS.md 的“全部 unsafe 只在 clairmap-platform”一句随之加注；C++ 代码本身在沙箱里运行。
   - **时间原样显示（用户 2026-12-04 定）**：RAR4 与 ZIP 里的 DOS 时间是打包那台机器的本地时间，压缩包里没有时区。worker 取头部记录的原始时间、当作 UTC 换算，即按压缩包里记录的时间原样显示、不做时区换算；Linux 上核心启动 worker 时另设 `TZ=UTC0`，libc 不去读 `/etc/localtime`（沙箱里那是一次按路径的读取）。
5. ★ **分卷压缩包不支持**（`.part1.rar`、`.7z.001`、`.z01` 等）：每一卷是单独的文件、单独的文档，worker 一次只拿到一份输入。M1 认出分卷，能列出的成员照常列出，标 `partial_failure` 并提示“分卷压缩包，请先合并成一个文件再导入”。以后可以做核心按文件名把同一批次里的各卷拼成一个虚拟输入。

### D66 更多 Rust 解析器（PRS-003、PRS-004、PRS-005）

1. `clairmap.workbook`：
   - 读取用 `calamine`（xlsx、xlsm、xlsb、xls、ods）；每个工作表一个 `table`，单元格是 `table_cell` 子块，`locator` 带 `sheet` 与 `cell`（A1）；取单元格的值（公式取缓存值，公式文本里的外部工作簿引用进 `external_refs`）；
   - 隐藏内容（PRS-004）：隐藏与深度隐藏的工作表、隐藏的行与列（xlsx 系列另读工作表 XML 的 `hidden` 属性；xls、xlsb、ods 尽力而为，做不到的记入已知限制）带 `hidden`；批注为 `comment`；文档属性（作者、单位、最后修改人、创建与修改时间）为 `metadata`；
   - 宏：是否含宏写成 `metadata`；VBA 源码（calamine 能读出）为 `code`（`language = vba`）；
   - 嵌入对象（`xl/embeddings/`）与图片（`xl/media/`）回传为子文件（`embedded_object`、`embedded_image`）；超链接进 `external_refs`。
2. `clairmap.mail`：
   - eml 与 mht 是 MIME，msg 是 OLE（读 OLE 用纯 Rust 的 `cfb`，MAPI 属性自写）。msg 的初始实现由附录 B 的“待评测”改为 Rust（PRS-012，评测不过再议）；
   - 头信息为 `metadata`（发件人、收件人、抄送、密送、主题、日期、Message-ID、回复地址、Received 链、X-Originating-IP 等）；纯文本正文为 `paragraph`，HTML 正文用与 `clairmap.html` 同一套抽取；
   - 附件、内嵌图片、嵌套的邮件（`message/rfc822`、msg 里嵌的 msg）回传为子文件；
   - 声明的字符集经 `encoding_rs` 解码（gb2312、gbk 按 GB18030），没有声明或声明不对时退回 D52 的识别规则。
3. `clairmap.html`（mht 的 HTML 部分共用）：
   - 正文、标题、列表、表格映射到对应块；只解析，不执行脚本，不加载任何外部资源（红线 3）；
   - 隐藏内容（PRS-004）：HTML 注释、`hidden` 属性、行内样式的 `display:none` / `visibility:hidden`、`<input type="hidden">` 的名与值，带 `hidden`；
   - 内联 `<script>` 与 `<style>` 的内容为 `code`（脚本里常有接口密钥）；
   - `href`、`src`、`action`、`srcset`、`<link>`、`<meta http-equiv="refresh">` 等指向外部的地址进 `external_refs`（PRS-005：只记录，绝不访问）；
   - 字符集：BOM、`<meta charset>`、再按 D52 的规则识别。
4. `clairmap.keys`：识别类型并提取元数据，**原文保留**（规则在切片 8 才能找出私钥）：
   - 证书：主题、颁发者、序列号、有效期、主题备用名、公钥算法与长度、SHA-256 指纹，各为 `metadata`；
   - 私钥：类型、长度、是否加密（PEM 的 `Proc-Type: 4,ENCRYPTED`、`ENCRYPTED PRIVATE KEY`、OpenSSH 的 `ciphername`、ppk 的 `Encryption`），OpenSSH 与 ppk 的公钥指纹与注释；
   - PKCS#12、JKS / JCEKS：不带口令能读到的部分（别名、条目类型、明文的证书）照常提取，加密的部分只标记，**不尝试破解**，文档带新增的质量标记 `encrypted`；
   - known_hosts（主机名或“已哈希”标记、密钥类型、指纹）、authorized_keys（选项、类型、指纹、注释）。
   - 指纹只算 SHA-256（`sha2` 已在 worker 里），不引入 MD5、SHA-1 的指纹。
5. `clairmap.connection`：rdp（UTF-16LE 的 `名称:类型:值`）、ovpn（指令与内嵌的 `<ca>`、`<cert>`、`<key>` 段）、WireGuard（`[Interface]` / `[Peer]`，按内容认，不只按 `.conf`）、ssh_config（`Host` 块）、tnsnames.ora（括号嵌套）各自解析为带键路径的 `key_value`；rdp 的 `password 51:b:` 之类加密存储的口令只标记为 `metadata`（“含加密存储的凭据”），不解密。主机、端口、用户名的语义归类是切片 8 的规则，解析器只给出格式自己的键路径。
6. `clairmap.drawio`、`clairmap.visio`、`clairmap.ofd`：
   - drawio：每页的图形标签（`mxCell` 的 `value`，HTML 标签去掉标记后取文字）与提示文字；压缩过的页（Base64 → raw deflate → URL 解码）先还原；
   - vsdx：每页的形状文字，`locator.page` 是页序号；
   - ofd：每页的文字对象（`TextCode`），文档信息为 `metadata`；图片回传为子文件，留给 OCR 的切片。
7. `clairmap.evtx`：用 `evtx` crate（关掉多线程特性）；每条事件一个 `paragraph`，文本是 `System` 与 `EventData` 的“名=值”逐行展开；`locator` 新增可选字段 `record`（事件记录号）。
8. `clairmap.reg`：每个值一个 `key_value`，键路径是 `HKEY_…\子键\值名`；`hex(2)`、`hex(7)` 等按 UTF-16 解成字符串，其余十六进制原样保留。
9. `clairmap.identify`：kdbx（版本、加密算法）、整体加密的 Office、PGP 加密数据等，只写 `ir-head` 与 `metadata`，标 `encrypted`；SQLite、mdb 仍走 `clairmap.strings`，`format.detected` 写识别结果。
10. 附录 B 的 P1 项，这一版能顺带做的就做，做不完可以顺延：
    - 开发工具导出：ipynb 按单元格分块（`clairmap.config` 加一种形态）；har、Postman、OpenAPI、Terraform 本来就走 JSON / YAML；
    - 远程工具会话（Xshell、SecureCRT、MobaXterm、FinalShell、Navicat）：都是 ini、json、xml，登记扩展名到 `clairmap.config` 即可，“含加密存储的凭据”由切片 8 的规则识别；
    - RTF：不在本切片（附录 B 写的是“待评测”），仍记“暂不支持”。
11. IR 契约的只追加变更：块类型 `member`；`locator.record`；质量标记 `encrypted`；`ir-refs.children` 的 `name_raw`、`name_encoding`、`modified`；`worker.task.passwords`；`worker.done.password_index`；`MagicFamily` 的细分族。都是新增的可选字段或枚举值，不升主版本。

### D67 NTFS 备用数据流（PRS-004 的隐藏内容）

1. ★ **导入时默认收入备用数据流**：Windows 上，导入读到的每个普通文件，枚举它的命名数据流（`clairmap-platform::source` 新增函数，unsafe 只在 `win.rs`）；除 `Zone.Identifier`（已按 D31 处理）外，每个流按普通文件的读取规则（大小上限、无链接跟随的打开方式）读入，成为一个文档：出处 `method = stream`，`parent_document_id` 是宿主文件的文档，`rel_path` 是“宿主相对路径:流名”，接着入队解析。`doc show` 标注“备用数据流”（隐藏内容）。
2. `import --no-streams` 跳过（契约 `cli.import-params` 加可选字段）。流名是不可信文本，规则同成员名。
3. 只收文件上的流；目录上的流、Linux 的扩展属性不在本切片，记入已知限制。
4. 这仍是“读字节”，不是解析，不在红线 2 的例外里；核心不看流的内容。

### D68 命令与输出

1. 新增命令组 `password`：`add`、`list`、`remove`（第 D63 条第 4 点）。按 ARC-007 由同一份命令定义驱动；`password add` 不进简要帮助。
2. `doc list --parent <文档>`；`doc show` 的“所在位置”、成员数、等待口令的提示（第 D61 条第 7 点）。
3. `import`、`note add`、`parse run`、`doc reparse` 的结果里，`parse` 对象加 `blocked`、`children_published`（新增可选字段）；有 `blocked` 时下一步建议 `clairmap password add`（PLT-018）。
4. `parse status` 按“等待口令”“超出安全上限”“已暂缓”分开计数。
5. `parse run --resume-held [<文档>]`：把暂缓的任务（全部，或某个压缩包那棵树的）放回队列接着处理（D62 第 3 点）；新配置键 `parse.confirm_minutes`、`parse.on_long_tree`（config.md 与 command-api.md 第 11 节登记）。
6. 进度事件（D55 第 7 点）的总数会随展开增长，CLI 照实显示“已处理 / 已知总数”，并给出按本机速度估算的剩余时间。

### D69 测试、评测与验收

1. 炸弹与恶意样本**在测试时生成**，不把成品提交进仓库（42.zip 一类成品会被杀毒软件拦截，也会让仓库被扫描器标红）：多层嵌套、重叠式 ZIP、单成员高压缩比（zip、gz、bz2、xz、7z 各一）、成员数炸弹、自包含的 ZIP（quine）、九层嵌套、含 `../` 与绝对路径的成员名、tar 里的符号链接与硬链接（只列出，不跟随）、自报长度小于实际的成员。
2. 加密样本：ZIP 传统加密（ASCII 与 GBK 口令）、ZIP AES-256、7z（含头部加密）、RAR5 加密、部分加密的 ZIP；口令本、交互提示、`password add` 后的重排各有用例。
3. ING-010：ZIP 的 GBK 名（不置标志位）、Unicode Path 扩展字段、CP437 退路、tar 的 GBK 名、邮件附件名的 RFC 2047 / 2231 GBK。
4. 需求对应：
   - ING-009：炸弹样本被拒绝（`archive_limit`）；任一成员能回溯到所在压缩包直到磁盘上的原文件；加密压缩包提示输入口令；
   - PRS-004：隐藏工作表、行、列，批注，文档属性，宏，嵌入对象，HTML 的隐藏元素与注释，备用数据流，各有样本被抽出并标“隐藏”（Word 修订随切片 7）；
   - PRS-005：HTML、工作簿、邮件里的外链只记录、不访问；
   - PRS-007：`password_required`、`encrypted`、`partial_failure`、`truncated`；
   - PRS-003：本切片的格式进 `cargo xtask eval-parse`，按 D59 的目标值判定；
   - SBX-002 / SBX-005：炸弹样本在限额内被终止。
5. 确定性变异测试（D58 第 3 点）扩到容器格式与新解析器；覆盖率引导的模糊测试仍在切片 11。
6. 吞吐：一万个小文件的压缩包端到端的耗时（Windows 与 Linux）；写进规范。同一批数据核对 D62 第 3 点的估算与实际的偏差；提醒、暂缓、`--resume-held`、非交互的两种取值各有用例（估算的输入用注入的假耗时，不依赖机器快慢）。
7. 移动应用包：自建的最小 apk、ipa、hap、wxapkg 样本（不放真实应用），核对包名、签名证书指纹、权限、导出组件、内置的域名与 URL 被取出；畸形的 AXML、ARSC、DEX、Mach-O 在沙箱里被拒绝、核心不受影响（PRS-014 的验收）。
8. Windows 实机：备用数据流的导入、RAR（若 V5 可行）、Server 2016 上的容器种类，留作待验收，验证包与步骤交用户。

### D70 移动应用包的解析（PRS-014 的解析部分）

用户 2026-12-03 要求考虑 apk、ipa 等怎样解析。PRS-014 要的是：只提取元数据与字符串（包名与 Bundle ID、版本、签名证书指纹、申请的权限、导出组件、内置的域名与 URL、AppID 与密钥类字符串），不执行、不联网；产出 mobile_app、app_id、certificate 等提及（那是切片 8 的规则），二维码在沙箱内解码。这些包都是容器（apk、ipa、hap、xapk、aab 是 ZIP，wxapkg 是自有格式），本切片的展开、证书解析、plist、字符串提取正好是它的地基。

1. 种类与解析器：`container` 种类新增解析器 `clairmap.app`；ZIP 的细分（D60 第 5 点）把 apk、aab、xapk / apks、ipa、hap 交给它；wxapkg 按它自己的魔数（首字节 `0xBE`、头部第 14 字节 `0xED`）认。独立的 `.mobileprovision` 与包里嵌的那一份由 `text` 种类的新解析器 `clairmap.provision` 处理（CMS 签名数据里包着一个 plist）。
2. 原则：**包里的二进制清单与代码在包内就地读出要点，其余有用的文件作为子文件交给已有的解析器**；图片、编译过的布局等对安全分析没用的大量文件只在 `member` 块里列名、不展开，免得一个包展开出几千个图标。
3. Android（apk；aab、xapk / apks 同理）：
   - `AndroidManifest.xml` 是二进制 AXML：自写解码（字符串池 + 资源映射 + 节点，格式公开且简单），还原成 XML 后按 `clairmap.config` 的键路径规则输出 `key_value`（`manifest.application.activity[3].@android:exported` 这样的路径）；另把要点汇总成 `metadata`：包名、应用名、版本名与版本号、最低与目标 SDK、申请的权限、导出的组件、深链接的 scheme 与 host、`debuggable`、`allowBackup`、`usesCleartextTraffic`、网络安全配置、`<meta-data>`（第三方 SDK 的 AppKey 常在这里）；
   - `resources.arsc`：自写解析资源表的字符串部分，字符串资源输出为 `key_value`（`res/string/google_api_key` 这样的键，含 `firebase_database_url` 之类）；清单里的 `@string/…` 引用据此还原；
   - `classes*.dex`：只读字符串表（MUTF-8），去重后凑成至多 4 KiB 的段，`origin = strings`；类名只留包名前缀（三层以内、去重），写成 `metadata`，供以后识别集成了哪些 SDK。不反编译、不解析指令；
   - 签名：v1（`META-INF/*.RSA`、`*.DSA`、`*.EC` 的 PKCS#7）与 v2 / v3（中央目录前的 APK 签名块）里的证书，按 `clairmap.keys` 的规则提取主题、颁发者、有效期、SHA-256 指纹，标出签名方案；只取元数据，不验签；
   - 子文件：`assets/` 与 `res/raw/` 下的文件（配置、证书、React Native 与 Cordova 的脚本、嵌套的包）、`lib/` 下的原生库只取一种 ABI（优先 arm64-v8a，Flutter 的 `libapp.so` 里有大量字符串），根目录下的其他非代码文件；
   - aab 的清单与资源是 protobuf（aapt2 的格式）：自写最小解码，只取上面同样的字段；xapk / apks 是装着多个 apk 的 ZIP，每个 apk 作为子文件再由 `clairmap.app` 解析。
4. iOS（ipa）：
   - `Payload/*.app/Info.plist`（通常是二进制 plist，用纯 Rust 的 `plist` crate）：Bundle ID、名称、版本、最低系统版本、URL scheme、`LSApplicationQueriesSchemes`、ATS 例外（`NSAppTransportSecurity`）、各项权限说明，全量另按键路径输出 `key_value`；
   - 主程序（Mach-O，胖二进制只取 arm64；用 `goblin` 读）：链接的动态库与框架（识别 SDK）、`__cstring` 与 `__cfstring` 里的字符串、是否有 App Store 加密（`LC_ENCRYPTION_INFO` 的 `cryptid` 为 1 时字符串段是密文，标 `encrypted`，只给元数据）。测试人员手里常是已解密的包，这时字符串都能取到；
   - `embedded.mobileprovision`：作为子文件，由 `clairmap.provision` 取团队 ID、App ID、权限（entitlements）、证书、有效期、登记的设备 UDID；
   - 子文件：包里的 plist（如 `GoogleService-Info.plist`）、json、js（React Native 的 `main.jsbundle`）、html（Cordova）、证书文件、`Frameworks/` 下的框架主程序（走字符串兜底）；`Assets.car` 等编译过的资源只列名。
5. 鸿蒙（hap）：`module.json`（旧版 `config.json`）是普通 JSON，按键路径输出并汇总包名、版本、权限、能力（ability）与导出标志；`resources.index` 自写解析字符串资源；`ets/modules.abc`（方舟字节码）只读字符串区；签名块里的证书同 apk；`libs/` 同 apk 的原生库规则。
6. 微信小程序包（wxapkg）：按文件索引（名称、偏移、长度）把每个文件作为子文件（js、json、wxml、wxss）。PC 端缓存里的包是加密的（`V1MMWX` 开头），密钥由小程序 AppID 派生，算法是公开的；AppID 通常就是包所在的目录名。处理办法：核心从出处路径里挑出形如 `wx` 加 16 位十六进制的目录名，作为候选放进 `task.passwords`（与压缩包口令同一条通道，D63），用户也可以用 `password add` 补；都不对就是 `blocked`。
7. 二维码（PRS-014 的后半）要先能解码图片，随切片 6（图片与 OCR）做；提及的产出（mobile_app、app_id、certificate）随切片 8 的规则。
8. 依赖：`plist`、`goblin`（都是宽松许可，由轨道审计）；AXML、ARSC、DEX 字符串表、APK 签名块、aab 的 protobuf、HAP 的资源表与方舟字节码字符串区、wxapkg 都自写（格式公开、只读要点，代码量不大）。PC 端 wxapkg 的解密用 D63 第 7 点已经放开的 `pbkdf2`、`aes`。
9. ★ **阶段**：PRS-014 提前到 M1（仍是 P1），解析部分作为本切片的第三波（5c），二维码随切片 6，提及随切片 8。用户 2026-12-03 同意（“开工，含第三波”），需求清单升 v0.12。

## 实施计划

技术验证（与第 0 步并行）：V5，7-Zip 与 UnRAR 两种 RAR 接入的对比（D65 第 4 点），结果与选择请用户确认。

第 0 步（接口冻结，主会话审签名）：

- 契约：`WorkerKind::Container`、`MagicFamily` 的细分族、块类型 `member`、`locator.record`、质量标记 `encrypted`、子文件引用的三个新字段、`task.passwords`、`done.password_index`、`password` 命令组的参数与结果、`import --no-streams`、`doc list --parent`、`parse run --resume-held`、`doc show` 与出处的新字段、`parse` 对象的新字段（含预计耗时）、两个新配置键；重新生成 Schema；
- 核心：`ing` 迁移 0002 与 `record_children` 的签名、`expand` 批次、成员出处 ID 的派生函数、`prs_password` 的迁移与存储接口、种类登记与分派表、`password_required` 带结果的提交路径、任务新状态 `held`（`job` 模块迁移与冻结点）、耗时估算函数的签名、各命令的定义（先返回未实现）；
- worker：`kinds/container` 的骨架、可寻址输入、子文件发射器的接口（含名称、原始字节、编码）、细分识别函数的签名；
- 平台层：备用数据流枚举与读取的函数签名；
- `cargo xtask arch` 的两处规则（解密依赖的例外与位置限制、`WORKER_ONLY_PARSERS` 补登记）；`deny.toml` 视 V5 的结果再改。

轨道（第 0 步合并后并行，每条在自己的工作树里，每批至多 4 条）：

| 轨道 | 内容 | 位置 |
|---|---|---|
| A1 | zip、7z、tar、gzip、bzip2、xz 的展开，文件名编码，炸弹判定，ZIP 与 7z 的解密 | `clairmap-worker` |
| A2 | RAR（按 V5 的结论：7-Zip 或 UnRAR 接入，或只列清单的退路） | `clairmap-worker`、`deny.toml` |
| P | 子文件发布与出处、`expand` 批次、安全上限定稿、口令本与 `password` 命令、口令的交互提示、`blocked` 的重排、`doc show` 与 `doc list --parent` | `clairmap-core`、`clairmap-cli` |
| T | 按预计耗时提醒：耗时拟合、树的剩余估算、交互提示与 `held`、`parse run --resume-held`、两个配置键 | `clairmap-core`、`clairmap-cli` |
| N | 备用数据流的枚举、读取与导入（只能在 Windows 上做与测） | `clairmap-platform`、`clairmap-core` |
| W | `clairmap.workbook`（含隐藏内容、宏、嵌入对象） | `clairmap-worker` |
| M | `clairmap.mail`、`clairmap.html` | `clairmap-worker` |
| K | `clairmap.keys`、`clairmap.connection`、`clairmap.reg`、`clairmap.identify` | `clairmap-worker` |
| G | `clairmap.drawio`、`clairmap.visio`、`clairmap.ofd`、`clairmap.evtx`、P1 顺带项 | `clairmap-worker` |
| APP | `clairmap.app`、`clairmap.provision`（D70） | `clairmap-worker` |
| E | 端到端用例、生成式炸弹与加密样本、变异测试、评测、限额与吞吐实测、估算偏差的核对、Linux 全量、文档与验收记录 | 各处 |

分三波集成，每波一个 PR：

- 第一波（5a，容器与血缘）：P、T、A1、N、A2 → E 的第一部分 → PR；
- 第二波（5b，更多格式）：W、M、K、G → E 的第二部分与文档 → PR；
- 第三波（5c，移动应用包）：APP → E 的第三部分 → PR。

W、M、APP 依赖第一波的子文件发布，但解析器本身是纯函数，可以在第一波集成时并行开发。Linux 能做的轨道派给 Linux 测试机；N 只能在 Windows 上做。

## 后果

- 导入一个压缩包会接着展开并逐个解析成员，耗时与库的体积随成员增长；炸弹按安全上限拒绝，正常的大压缩包按本机速度估算耗时，超过阈值时提醒，由用户决定继续还是暂缓。
- 库里会多出两类出处（成员、备用数据流）与 `expand` 批次；`doc show` 能从任一成员回溯到磁盘上的原文件。
- 口令存进项目库（加密），按显示模式可以看到；不想留可以删。
- worker 多了一批解析依赖与几个解密用的密码学 crate，供应链面变大；它们只在沙箱里运行，不进核心。若 V5 可行，worker 里会有一段 C++（7-Zip 或 UnRAR 的 RAR 部分）；选 7-Zip 的话，发布物要满足 LGPL 的重新链接义务。
- 已知限制：分卷压缩包不支持；Big5、Shift-JIS 的成员名解成乱码；xls、xlsb、ods 的隐藏行列尽力而为；目录上的备用数据流、Linux 扩展属性不收；RTF 仍不支持；docx、pptx、PDF、老版 Office 与 WPS 要等切片 7；二维码随切片 6；耗时估算只在展开之后才提醒，展开本身不问。

## 带 ★ 的取舍（用户 2026-12-03 同意按稿执行）

用户 2026-12-03 第一轮的意见已经吸收：RAR 加了 7-Zip 的方案（第 6 项）；移动应用包补了解析方案（第 1、9 项）；整棵树不再按固定数量卡，改为按预计耗时提醒（第 2 项）。

1. D60 第 7 点：jar、war、ear 当普通压缩包展开；移动应用包由 `clairmap.app` 有选择地展开。
2. D62 第 1、3 点：安全上限只防攻击（层数 8、整棵树放大 1,000 倍以上且超过 1 GiB、单任务 20 万与整棵树 100 万个文件、可用空间），超出即拒绝；正常资料不设数量上限，按本机实测速度估算后续耗时，超过 30 分钟（可配）时在交互终端里问“继续 / 暂缓 / 本次都继续”，非交互缺省继续。
3. D63 第 3 点：部分加密的压缩包先展开能展开的，其余等口令。
4. D63 第 4、5 点：项目口令本（存进加密的项目库，自动试，可列出、可删）；交互终端里结束前提示输入口令。
5. D63 第 7 点：worker 放开 ZIP、7z、RAR 解密所需的几个密码学 crate，并在 crypto.md 写明红线 4 管的是产品自己的加密。
6. D65 第 4 点：RAR 在 7-Zip 与 UnRAR 之间由技术验证选，两者都可行时倾向 7-Zip（不改它的代码；代价是 LGPL 的重新链接义务，且它的 RAR 代码同样带 unRAR 限制）；结果请用户确认。都不可行就只列清单。
7. D65 第 5 点：分卷压缩包 M1 不支持，只提示先合并。
8. D67 第 1 点：导入时默认收入 NTFS 备用数据流，`--no-streams` 可关。
9. D70 第 9 点：PRS-014 的解析部分（apk、aab、xapk、ipa、hap、wxapkg、mobileprovision）提前到 M1，作为本切片第三波；二维码随切片 6，提及随切片 8。需要改需求清单。

## 实现回写（2026-12-04）

切片 5 实现完成后的核对。只列与原稿不同、原稿没写到或实现时定下的地方；决策正文不改。

1. **D62 的最终数值与耗时初值**：安全上限按原稿落地（层数 8、单任务 200,000 个子文件、整棵树 1,000,000 个、累计字节 max(根长度 × 1,000, 1 GiB)、可用空间检查，见 `crates/clairmap-core/src/infra/jobs.rs` 与 `modules/parse/lane.rs`）。耗时模型的随包初值定为 `text` 40 ms + 1,100 ms/MiB、`container` 60 ms + 2,400 ms/MiB（Linux 测试机上 musl 生产 worker、并发 2、1,224 个任务的实测，P90 附近的割线再加每任务约 15–37 ms 的启动、握手与提交；`modules/parse/estimate.rs`）；`cfg(windows)` 暂照抄 Linux 值，待主会话在 Windows 上实测后替换。D62 第 3 点的提醒在另一个线程上等回答，等回答期间别的树照常处理（`infra/sandbox/mod.rs` 的 `Dispatcher::next_until`、`infra/jobs.rs` 的 `claim_next_excluding`）。
2. **D63 第 7 点：取消“不引入取随机数的依赖”**：核实后原稿的担心站不住——用 `zip` 9.9 与 `sevenz-rust2` 0.27（开 AES）编出的 Windows worker 导入表与原来相同，Rust 标准库本来就经 `bcryptprimitives.dll` 取随机数；Linux 的 seccomp 本来就放行 `getrandom`。ZIP 与 7z 的读取与解密因此改用这两个成熟库，删掉了自写的中央目录 / 头部 / coder 链 / AES-CBC / AES-CTR / PBKDF2 / ZipCrypto 代码（净减约 1,662 行）；`cargo xtask crt-static` 只守住 worker 不导入 `bcrypt.dll`（`crates/clairmap-worker/src/kinds/container/archive/`、`.github/scripts/install-zig.sh`、`xtask/src/crt_static.rs`）。
3. **D65 第 4 点：UnRAR 的补丁范围与内存上限**：选定 UnRAR 7.3.2（`crates/clairmap-worker/native/unrar/`，`PATCHES.md` 逐文件登记）。补丁只动文件读取层（改成按偏移与长度向核心要字节的回调，不打开、不写任何文件，约 10 个文件、净增约 160 行），解压算法一行不改；嵌入模式下另关掉线程、系统随机数与 Crypt32 的动态加载，并处理 Windows 上 kernel32 之外的 API——`GetAppDataPath` / `RecycleFile` 返回失败，注册表、shell32、advapi32、user32（字符转换改用 `LCMapStringW` / `WideCharToMultiByte`）、powrprof 的引用全部移出或改写，`os.hpp` 的非嵌入 `#pragma comment(lib)`（Shlwapi、PowrProf、Psapi、bcrypt、wbemuuid）只在非嵌入时保留；链接闭包里 kernel32 之外的导入从 20 个降到 0 个。成员不是流式解压：先解进内存（上限 512 MiB，`SPOOL_MAX_BYTES`），超过的上限只列不传并标 `truncated`；RAR4 的符号链接目标存在文件数据里，没有带出来（RAR5 有）。
4. **协议新增 `child_reading`**：成员大于 worker 的输入缓存（8 段 × 1 MiB）时，`FrameChildSink` 边取数边解压边发，`child_data` 里必须允许 worker 发 `read`。`sandbox.md` 第 8.4 节新增子状态 `child_reading`（有一个未答复的 `read` 时 worker 不得再发任何帧，核心回一个数据帧后回到 `child_data`，已传字节数不变）；核心的 `ReadReplies::answer` 与会话主循环、子文件数据流共用一套取数检查（`infra/sandbox/session.rs`、`crates/clairmap-worker/src/protocol.rs`）。没有这条，大成员任务会以 `crashed` 结束。
5. **`BatchCounts.streams` 与 `ing` 迁移 0003**：备用数据流的个数无法从条目表重算（条目表不区分文件与流），所以批次运行表加累计列 `streams`（新增与重复都算，跳过与失败不算），走正式迁移 `0003_streams.sql`，冻结点追加 `slice_5b`（`ing`@3）；`resume` 收尾时与 `repaired` 一样保留累计值（`modules/ingest/store/`、`infra/db/tests/upgrade.rs`）。
6. **wxapkg 的 AppID 从出处路径取**：核心从该文档的出处路径里挑出形如 `wx` + 16 位十六进制的目录名作为候选口令，排在口令本候选之前、总数仍 ≤ 32；AppID 候选不记口令本的成功（`ingest::provenance_paths` → `parse::wxapkg_appids` → `lane::task_candidates`，`modules/parse/`、`modules/ingest/children.rs`）。
7. **`password_required` 带结果的实现**：`commit_blocked` 照 `ok` 落库（同一事务发布子文件与引用），但不取代上一代、任务记 `blocked`；头部加密的 7z 只发 `ir-head` 也走这条路径；质量标记由 `commit_blocked` 兜底补 `password_required`。口令本条目按条目 ID 记成功（`note_password_success(tx, 条目 ID)`），下标按派发时的快照换算（`modules/parse/mod.rs`、`modules/parse/passwords.rs`）。
8. **各解析器的已知限制**（原稿没写到或实现时缩小的范围）：xls 与 xlsb 的隐藏行 / 列与批注没有做（需要解析二进制记录），xls 的嵌入对象与图片、ODS Basic 宏源码、xlsx 的 threaded comments 也没提取（`kinds/container/workbook/`）；evtx 没有真实事件样本，只测了文件头、坏块、垃圾输入与文本渲染纯函数（`kinds/text/evtx.rs`）；hap 的 `resources.index` 与 `ets/modules.abc` 字符串区、aab 的 `base/resources.pb` 只标存在，未解析（`kinds/container/app/hap.rs`、`aab.rs`）；msg 的 `PR_RTF_COMPRESSED` 只认出发一条 metadata，没有做 LZFu 解压、不解 RTF 正文，嵌入邮件用 MAPI 属性重建最小 eml（`kinds/container/mail/msg.rs`）；RAR4 的链接目标没有带出（上文第 3 条）；ipa 的 CodeResources、apk v3.1 与 hap 新版签名块只识别不解析；xlsb 在语料里没有样本。另：`clairmap.identify` 同时登记在 `text` 与 `container`（加密的 Office 是 OLE，由容器种类认出）；`container` 的 ZIP 细分在 `kinds/container/subtype.rs`，`docx`、`pptx`、`odt`、`odp`、老版 Word / PowerPoint / Visio 以 `unsupported` 结束（细分族写进 `redirect_to`），留给切片 7。
9. **耗时模型的样本改用槽位时间（2026-12-05）**：Windows 实测发现，尝试耗时（`job_attempt.duration_ms`，发出 `task` 到 `done`）不含 worker 启动、握手、外部读回与核心提交，小文件只占实际每任务槽位时间（约 330 毫秒）的一成，拟合接管后 1 万个文件预计约 60 秒、实测 820 秒。主会话裁决：尝试记录加可空列 `slot_ms`（认领到这个任务的结果提交完成，`job` 迁移第 3 步，冻结点 `slice_5c`），模型优先用它，旧行退回尝试耗时加随包固定开销；`doc show` 处理链的耗时含义不变。Windows 初值按槽位实测（`text` 300 毫秒 + 350 毫秒/MiB，`container` 350 + 350）；Linux 的固定开销在按槽位补测之前先取与 Windows 相同的保守值（`modules/parse/estimate.rs` 的注释）。1 万个小文件的 zip 在 Windows 开发机上 820.6 秒、每秒 12.2 份，瓶颈在核心的逐任务开销（`sandbox.md` 第 7.4 节）。
10. **命令层卡住的缺陷（已修，2026-12-05）**：按耗时提醒加入后，命令层开始估算剩余时间，估算在一个读快照的闭包里逐个取文档大小，而取大小又开了一次读；读连接的互斥锁不可重入，同一线程把自己锁死，`import` / `parse run` 有任务时不返回。改为在调用方的读快照里取（`Lane::doc_meta(view, …)`），并加了命令层用真实 worker 跑导入的回归测试（`crates/clairmap-cli/tests/parse_e2e.rs`）——此前命令层没有这类用例，核心的端到端测试不给进度回调，所以没抓到。
11. **子文件中途截断的已知限制**：协议没有“放弃正在传的子文件”的帧，`child_data` 里只能发够声明的字节。16 MiB 以内的成员先完整预读，读不满记该成员损坏、容器标 `partial_failure`；更大的成员边解边发，若在中途发现截断或损坏，只能结束 worker，整份容器失败。要彻底解决需要协议加一个中止子文件的帧，留待以后。
12. **依赖审计**：`cargo deny check` 没有安全公告；`deny.toml` 的许可证允许表加 `0BSD`（`mailparse`、`quoted_printable`）与 `bzip2-1.0.6`（`libbz2-rs-sys`），都是宽松许可证、只在 worker 的依赖里；被撤回的 `pin-project-lite` 0.2.18（只在 wasm 目标的依赖图里）升到 0.2.19。UnRAR 的许可登记（第三方声明）按用户 2026-12-04 的话这一阶段不处理。

