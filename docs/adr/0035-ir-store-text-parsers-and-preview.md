# ADR-0035 切片 4：IR 落库、首批文本类解析器与 CLI 预览

- 状态：已接受（用户 2026-12-02 过目带 ★ 的取舍后同意按草案开工）
- 日期：2026-12-02
- 决策编号：D51–D58
- 相关需求：PRS-001、PRS-002、PRS-003、PRS-007、PRS-011、PRS-012、ING-010、PRV-001、PRV-002、LOG-005、SBX-002、SBX-005、ARC-011、ING-005

## 背景

切片 3 交付了沙箱 worker、数据通道与解析任务的消费循环（ADR-0034），但没有任何真解析器，也没有面向用户的解析命令：

- 生产构建里处理任务的 worker 种类为零，只有 `selfcheck`；消费循环由测试种类驱动；
- 核心把一个任务的整份 IR 拼在内存里（`DocumentSink`），没有落库；
- `import`、`note add` 入队的解析任务没有人消费；`doc show` 只有元数据与出处；
- ADR-0034 留给本切片定的事：触发方式（第 9 节）、缺省种类、限额定稿、魔数与编码识别在 worker 里怎么放开、ARC-011 的解析器模糊测试、SBX-002 / SBX-005 的真实样本。

本切片的范围按路线是：IR 校验后落库、类型识别、纯 Rust 的文本类格式（纯文本、日志、源代码、结构化配置、csv / tsv、网络设备配置、安全工具输出）、未识别格式的字符串兜底、解析质量标记、`doc show` 按 IR 渲染、`doc reparse`，以及 ING-010 的文件内容编码识别。压缩包与其余 Rust 格式在切片 5，OCR 在切片 6，Python 运行时与 Office / PDF 在切片 7。

约束：

- 红线 2：类型识别、编码识别、解析都只在 worker 里做；核心只按扩展名（字符串比较）选种类。
- worker 不依赖 `clairmap-core`；Linux 上是静态 musl，Windows 上不得导入 `bcrypt.dll`（`cargo xtask crt-static`）。
- parse 模块不读 `ing_` 表（ARC-005）。
- 明文不落盘（红线 1）：IR 暂存也要加密。

## 决策

### D51 worker 种类、解析器与分派

1. 新增一个生产种类 `text`（`WorkerKind::Text`）：Rust 实现，可执行文件仍是 `clairmap-worker`，非容器类，可锁死，不关闭任何缓解策略。本切片的全部格式都由它处理。
2. 它登记四个解析器。解析器版本是各自独立的整数串，只在输出会变时加一；**不用包版本**（块 ID 的输入含“解析器 ID@版本”，跟着包版本走的话每次发版全部块 ID 都变）。

   | 解析器 | 版本 | 处理 |
   |---|---|---|
   | `clairmap.text` | `1` | 纯文本、Markdown 等标记文本、日志、源代码与脚本、网络设备配置 |
   | `clairmap.config` | `1` | json、yaml、toml、xml、ini / cfg / conf、properties、.env、XML 形态的 plist |
   | `clairmap.table` | `1` | csv、tsv |
   | `clairmap.strings` | `1` | 未识别格式的字符串兜底（PRS-011） |

3. 分派表在核心的 `modules/parse`（按扩展名查种类，纯字符串比较）。本切片所有扩展名与“查不到”都落到 `text`，即 **缺省种类是 `text`**。
4. `text` 种类拿到输入后先验魔数（第 D52 条），分三种情形：
   - 文本（没有魔数、能按某种编码解出）：按扩展名与内容特征选 `clairmap.text`、`clairmap.config`、`clairmap.table` 之一；
   - 以后会有专门解析器的二进制族（zip、ole、pdf、rtf、各压缩格式、各图片格式）：以 `redirect` 结束。本切片这些族没有登记种类，核心按 ADR-0034 记 `unsupported`；
   - 其余二进制（PE、ELF、SQLite、pcap 与一切认不出的）：`clairmap.strings` 兜底，标 `unparsed_format`。
5. ★ **“认得出、但这一版还不能解析”的文件记为“暂不支持”，不做字符串兜底。** docx、xlsx、pdf、压缩包里的内容是压缩过的，提字符串只会得到乱码，还会给后面的抽取制造误报。核心为这类任务写一行没有块的解析结果（状态 `unsupported`，带识别出的族与“扩展名不符”标志），`doc show` 显示“识别为 pdf，当前版本还不能解析”。
6. 以后的版本登记了对应种类时，`parse run` 开始前把识别出的族已有种类的 `unsupported` 文档自动重新入队（代次加一）。这样切片 5、7 合并后，库里已有的文档不用人工重导。

### D52 类型识别与编码识别（PRS-002、ING-010）

1. 魔数表写在 `clairmap-worker` 里（`magic.rs`），覆盖 `MagicFamily` 的全部成员，约二十条前缀比较；不引入魔数嗅探 crate，`deny.toml` 里四个 crate 的禁用保持不变。
2. `encoding_rs` 进入 `clairmap-worker` 的依赖（它已在工作区里）；`cargo xtask arch` 的 R12 把“转码类型可以出现的位置”加上 `clairmap-worker`。核心一侧的位置不变。
3. 编码识别的顺序（确定性的规则，不用统计模型；**以下为实现回写，2026-12-03**，以 `crates/clairmap-worker/src/kinds/text/encoding.rs` 的文件头为准）：
   1. BOM：`EF BB BF` → UTF-8、`FF FE` → UTF-16LE、`FE FF` → UTF-16BE（BOM 核对后去掉，不进解码后的文本）；空文件按无 BOM 的 UTF-8；
   2. **没有 BOM 的 UTF-16**：看前 64 KiB（`UTF16_PROBE_BYTES`）里偶数位与奇数位上 NUL 的分布——奇数位 NUL 多为 LE、偶数位多为 BE；“多”指至少 4 个（`UTF16_MIN_NULS`）且至少是另一侧的 32 倍（`UTF16_NUL_RATIO`；主会话 2026-12-03 按评测数据把 4 提到 32：语料里 123 个真实的无 BOM UTF-16 样本倍数都 ≥391，而 5 个被误判成文本的二进制文件只有 4.1–4.8，提到 32 之后它们落到字符串兜底）。全 ASCII 的无 BOM UTF-16（`48 00 65 00 …`）也在这里认出。加密、压缩过的数据两侧相近或只差几倍，不会被当成 UTF-16；
   3. **UTF-8**：前 1 MiB 严格合法，或不合法之处“少量”（规则见下）；
   4. **GB18030**（GBK、GB2312 是它的子集）：同一条规则；
   5. 都不成立：按二进制处理（走字符串兜底），IR 里没有编码。

   UTF-16 提到 UTF-8 之前：无 BOM 的纯 ASCII UTF-16 按 UTF-8 也“严格合法”（只是夹着 NUL），先看 NUL 分布才不会认错。
   “少量不合法”（第 3、4 步同一条规则，主会话 2026-12-03 裁决）：前 1 MiB 里不合法之处至多 8 处（`LENIENT_MAX_INVALID`），且不合法处数 × 1000（`LENIENT_INVALID_PER_MILLE`）小于前缀的字节数（平均每一千字节不到一处）。一“处”指连续的坏字节，至多 8 个（`LENIENT_SPOT_MAX_BYTES`：一个多字节字符被打破后留下的几个孤立字节算一处），中间解出过合法内容或超过这个长度就另算一处。判定的前缀可能正好切在多字节序列中间：输入比 1 MiB 长时，末尾那一个不完整的序列不算。这样现场常见的“混进一两个坏字节的日志或 GBK 文件”仍按文本解析，而加密、压缩、随机的数据（不合法之处极多）仍是二进制。
   已知限制：纯汉字、没有 ASCII 的无 BOM UTF-16 两侧都没有 NUL，第 2 步认不出，落到后面按 GB18030 解成乱码或按二进制处理。
4. 判定用输入的前 1 MiB（`SNIFF_BYTES`）；之后流式解码（`Decoder`，解码交给 `encoding_rs`，不带 BOM 处理）。不合法的字节序列一律换成 U+FFFD，文档标 `partial_failure`（`clairmap.config` 整份读入后解码，走同一套规则）。
5. 识别结果写进 IR：`format.encoding`（`utf-8`、`utf-16le`、`utf-16be`、`gb18030`；二进制没有这一项）。这是 `ir.document` 与 `ir-head` 的新增可选字段，不升主版本。
6. `format.detected` 的取值：文本类用格式名（`text`、`log`、`json`、`yaml`、`csv` …，源代码用语言名），二进制用魔数族名，认不出的是 `unknown`。
7. `extension_mismatch`：声明的扩展名属于某个已知族、而识别结果是另一个族时为真（如 `.txt` 实为 PDF、`.pdf` 实为文本）。文本类内部不算不符（`.conf` 里是 JSON，按 JSON 解析，不标记）。
8. ★ **M1 只认上面四种编码。** Big5、Shift-JIS、EUC-KR 等其他传统编码的文件多半能“合法地”按 GB18030 解出来，结果是乱码而且没有标记。安全服务团队在国内客户现场的资料以 UTF-8 与 GBK 为主，这一点先接受；记入已知限制。
9. 笔记（`note add` 的内容）由核心写入时就是 UTF-8。核心经 ingest 的新公开函数得知文档来自笔记，在任务的 `format_hint` 里给 `md`；worker 照常识别，不为笔记开旁路。

### D53 文本类格式怎样分块

所有块都带 `line_start`、`line_end` 与 `source_span`（块在解码后文本里的 UTF-8 字节区间）。

1. `clairmap.text`：
   - 纯文本、Markdown 等：按空行分段，每段一个 `paragraph`；一段超过 64 行或 16 KiB 时在行边界上切开；
   - ★ 日志与源代码：**按行组分块，不是一行一块**——连续的行凑到 32 行或 8 KiB 为一块（日志是 `paragraph`，源代码是 `code`，`language` 取自扩展名）。一行一块的话，一份 500 MB 的日志就是几百万行数据库记录，落库与以后的检索都慢；命中仍然能定位到行（块的起始行号加块内偏移）；
   - 单行超过 1 MiB（单块文本上限）时切成多块，行号相同、`source_span` 不同；
   - 网络设备配置按纯文本处理（规则在切片 8 识别账号与口令）。

   **块的大小怎样计**（实现回写，`plain.rs`）：64 行 / 16 KiB 与 32 行 / 8 KiB 按块文本的 UTF-8 字节数在行尾收块，所以一块至多比上限多出一行。单行超长时的硬切**按 JSON 转义后的字节数**计：控制字符 6 字节（`\u00XX`）、引号与反斜杠 2 字节、其余 1 字节；一块文本的 JSON 开销加 256 字节的包裹预算不超过一帧的目标大小（`emit::BATCH_TARGET` 1 MiB 与任务 `max_frame` 的较小者），同时字节数不超过任务 `max_block_text` 与 1 MiB 的较小者。这样一块总能整块放进一帧，发射器不必为了放进帧而对半截短文本（全是控制字符的长行不会被标 `truncated`）。
2. `clairmap.config`：
   - 每个叶子值一个 `key_value` 块，`key` 是完整键路径（对象用 `.` 连接，数组下标写 `[i]`，XML 的属性写 `@名字`），`text` 是值的文本形式；
   - ★ **注释也保留**（yaml、toml、ini、properties、.env、xml 的注释各成 `paragraph` 块）：被注释掉的口令与连接串是现场常见的发现，丢掉就再也找不回来；
   - 解析失败（语法错误、超过嵌套深度）时退回 `clairmap.text` 的行组分块，标 `partial_failure`；
   - XML 不展开实体、不读外部 DTD（红线 3）；二进制 plist 本切片不做，走字符串兜底。
3. `clairmap.table`：
   - 一份文件一个 `table` 块，单元格是它的 `table_cell` 子块（`row`、`column` 从 0 起），空单元格不产出；
   - tsv 用制表符；csv 在 `,`、`;`、制表符、`|` 里按前 64 行的列数一致性选分隔符；
   - 定位用行号；`cell`（A1 表示法）留给工作簿；
   - `table` 块的 `rows` / `columns`（实现回写，`table.rs`）：单元格先缓存（估算不超过 8 MiB）时精确给出；超过则流式产出，`table` 块 `rows = columns = 0` 且不带 `line_end` / `source_span`，含义是“未知”，消费方以单元格的 `row` / `column` 为准（`doc show` 照此渲染）。选分隔符时数列数**不数引号里的分隔符**，并列按 `,`、`;`、制表符、`|` 的顺序取前一个。
4. `clairmap.strings`：提取 ASCII（至少 6 个字符）、UTF-16LE（至少 6 个字符）、GBK（至少 4 个汉字）的可见字符串，凑成至多 4 KiB 的 `paragraph` 块，`origin = strings`，文档标 `unparsed_format`。
5. 各项限额内截断并标 `truncated`、报告略去量，规则同 sandbox.md 第 11.2 节。

### D54 IR 落库

1. parse 模块建自己的表（前缀 `prs_`，迁移 0001；升级测试框架里加一条用例，NFR-006）：
   - `prs_result`：每个（文档、代次）一行——状态、解析器 ID 与版本、识别出的格式与编码、声明扩展名、是否不符、质量标记、块数与略去量、对应的任务；
   - `prs_block`：主键（文档、代次、到达序号），（文档、代次、块 ID）唯一——块 ID、父块序号、类型与属性、文本、定位、隐藏原因、来源、置信度；
   - `prs_external_ref`：外部引用（本切片的解析器几乎不产出，表先建好）。
   子文件引用的表随切片 5。
2. 状态：`current`（生效）、`superseded`（被新一代取代）、`unsupported`（第 D51 条第 5 点，没有块）。失败的尝试不写 `prs_result`，原因在尝试记录里。
3. **暂存**：落库接口（`IrSink` 的新实现）在 broker 的会话线程上接收校验过的块。小文档（估算 8 MiB 以内）留在内存（落库时直接移出，不拷贝）；超过就写进对象存储暂存区里的一个加密暂存文件（每次运行一把只在内存里的随机密钥，算法用 crypto.md 已列的分块 AEAD）。进程被杀时密钥随之消失，残留的密文由下一次运行开始时的清扫删掉。
   实现回写（`infra/vault/ir_staging.rs`，轨道 S）：暂存文件是**一串首尾相接的完整对象文件**——每攒够一批明文（与对象的块大小相同，64 KiB）就用 `crypto::object::encrypt_stream` 封成一个对象（39 字节头部 + 64 KiB 块，与 `objects/` 下的对象同一格式、同一构造），`seal` 时不足一批的余量封成最后一个对象；读回用 `decrypt_stream` 逐批解密，一批认证全部通过才交出这一批的明文。每个文件一把随机 32 字节密钥、随机密钥 ID 与对象 ID 基值，第 n 批的对象 ID = SHA-256(基值 ‖ n)，只作关联数据、不进文件名，所以批次被重排、拼接、截断、挪到别的运行都认证失败。各批的长度索引只在内存里。文件名 `ir-<UUIDv7>.tmp`，只由消费运行开始时的 `sweep_ir_staging` 清理；没有新增任何密码学代码（红线 4）。代价：每 64 KiB 明文多 55 字节；若以后在 `crypto::object` 加增量加密器可换成单流。
4. **提交**：任务记 `done` 的那个写事务里，把暂存的内容插进 `prs_block`，写 `prs_result`，把上一代改成 `superseded`。失败、改派、恢复时丢弃暂存。切片 3 里“整份 IR 在内存里”的已知限制随之关闭。
5. ★ **新一代成功之后，上一代的块删掉，只留 `prs_result` 那一行摘要。** 新旧结果的对比（PRS-008）是 M2 的需求，到时再决定旧块留多久；现在留着只会让库翻倍。新一代失败时旧结果原样保留、继续生效。
6. 块 ID 的计算不变（ir.md 第 5 节，由核心算）。
7. ingest 新增两个公开函数，parse 经它们取数：`parse_input`（对象 ID、长度、SHA-256、最早一条出处的扩展名）与 `document_origin`（是否笔记）。
8. `prs_` 的数据是派生数据：可以由原文件重算，同步时不传（sync.md 的表类别里登记）。

### D55 触发方式与命令

1. `import`、`note add` 在自己的批次提交之后接着消费本项目的队列（ADR-0034 第 9 节已定）；新增 `--no-parse` 跳过。它们的结果数据多一个 `parse` 对象（计数加 sandbox.md 第 14.6 节的那几项）。自动消费遇到冲突或被沙箱拒绝时只提示，原命令照常成功。
2. `parse run [--project] [--limit N] [--retry-failed]`：手动消费。`--retry-failed` 先把 `failed` 的任务重新入队（代次加一）。输出契约 `cli.parse-run`。
3. `parse status [--project]`：各状态的任务数，失败原因的分类计数；`--failed` 列出失败的文档与原因。只读。
4. `doc reparse <文档>`：代次加一入队后消费（sandbox.md 第 12.8 节）。
5. `doc show <文档>` 扩展（契约 `cli.doc-detail` 加可选字段）：
   - 解析摘要：状态、解析器与版本、识别出的格式与编码、是否与扩展名不符、质量标记、块数；
   - 处理链（LOG-005）：导入条目的完成时间，各代次各次尝试的种类、解析器、结果、原因、耗时、沙箱等级；
   - `--content`：按 IR 渲染（PRV-001），`--limit`、`--offset` 按块翻页（缺省 200 块）。有页、工作表、幻灯片时按它们分组；每块前面是定位（如 `L12-18`）；表格画成网格，过宽的单元格截断并标省略号；`key_value` 写成 `键 = 值`；隐藏内容与字符串兜底的块有标注；
   - 渲染一律经 `text::safe_display` 转义，零宽字符与双向控制字符显示成可见的代号（PRV-002）；不解释任何标记。
6. `doc list` 每行加解析状态。
7. 长操作的进度事件从“只适用于导入”扩成通用的（ADR-0034 第 9 节第 7 条）：解析阶段报已处理与总数。
8. 简要帮助的常用命令仍不超过 8 个：`parse run` 不进简要帮助（自动解析是常态）。

### D56 限额

1. sandbox.md 第 6.2 节里标着“暂定，切片 4”的值（块数 5,000,000、外部引用 100,000、待处理输出总预算 512 MiB、墙钟时限公式、改派 1 次）先原样使用。
2. 轨道 E 用评测集与合成的大文件（1 GB 日志、百万行 CSV、深嵌套 JSON）实测之后定稿，改值与否都在规范里写明依据。

### D57 依赖

1. `clairmap-worker` 新增依赖（都要过 `cargo deny check` 与 `cargo xtask crt-static`，许可证须是宽松类）：`encoding_rs`、`csv`、`quick-xml`、一个带位置信息的 YAML 解析器、`toml`（带 span）。JSON 要逐值的行号，`serde_json` 给不出，由轨道在“自写事件式词法器”与现成的事件式解析器之间选，选现成的须过同样的审计。
2. 这些依赖只进 `clairmap-worker`，不进 `clairmap-core`（核心仍然不解析不可信内容）；`cargo xtask arch` 加一条规则把住。
3. 候选库在实现时发现有 unsafe 用量大、不再维护、许可证不合的，换掉并在本 ADR 的“验证结果”里记一笔。

### D58 测试、评测与验收

1. 解析器是纯函数（字节流进、块事件出），各格式的黄金用例放在 `clairmap-worker`；核心一侧测落库、代次与取代、命令。
2. 需求对应：
   - ING-010：编码样本集（UTF-8 带与不带 BOM、UTF-16LE / BE 带与不带 BOM、GBK、GB18030 四字节区）全部正确解码；
   - PRS-002：改了扩展名的样本被识别并标记；
   - PRS-011：未知二进制里的字符串进了 IR（“可被检索”那半句随切片 10）；
   - PRS-007：`partial_failure`、`unparsed_format`、`truncated`（“无文本层”随 PDF 的切片）；
   - PRV-001 / PRV-002：CLI 输出含定位；含脚本、外链、控制字符的样本原样转义显示；
   - LOG-005：任一文件能查到完整处理链；
   - SBX-002 / SBX-005 的“真实样本”：深嵌套的 JSON 与 XML、实体炸弹、单行 1 GB、超宽 CSV，在限额内被截断或终止。
3. ARC-011 的解析器模糊测试：仓库用稳定版工具链，不上要 nightly 的 cargo-fuzz。本切片建一个确定性的变异测试（固定种子，对语料逐字节变异、截断、拼接），断言 worker 不崩溃、不超限、输出过得了核心的校验；每次 CI 跑固定轮数。覆盖率引导的模糊测试留在切片 11，ARC-011 在 M1.md 里仍记“待验收”并写明缺这一段。
4. 评测脚手架：`cargo xtask eval-parse` 对 `testdata/corpus` 里本切片覆盖的格式跑一遍，按格式报成功率与质量标记分布，作为 PRS-003、PRS-012 的登记依据；目标值拿到首个实测数字后再请用户定。
5. 吞吐：实测 Rust 文本 worker 在“一文一进程”下每秒处理的文档数（Windows 与 Linux），写进规范。ADR-0034 说的“Python 格式的吞吐代价请用户确认”要等有了 Python worker（切片 7）才测得出，不在本切片。
6. Windows 实机上“产品位置在 FAT 卷上就禁用解析”的命令层一支（切片 3 留下的待验证项）在本切片有了解析命令之后补测。

## 实施计划

第 0 步（接口冻结，主会话审签名）：

- 契约：`WorkerKind::Text`、`format.encoding`、`cli.parse-run`、`cli.parse-status`、`cli.doc-detail` 的新字段、`import` / `note add` 结果里的 `parse`、通用进度事件；重新生成 Schema；
- 核心：`prs` 迁移与存储接口的签名、ingest 的两个公开函数、新的落库接口与 `StagedResult` 的 IR 形状、种类登记与分派表、各命令的定义（先返回未实现）；
- worker：`kinds/text` 的骨架与解析器接口（输入源、块发射器、限额计数）、魔数与编码识别的函数签名；
- `cargo xtask arch` 的两处规则、`deny.toml` 不变。

轨道（第 0 步合并后并行，每条在自己的工作树里）：

| 轨道 | 内容 | 位置 |
|---|---|---|
| T1 | 魔数与编码识别、`clairmap.text`、`clairmap.strings` | `clairmap-worker` |
| T2 | `clairmap.config`（八种格式） | `clairmap-worker` |
| T3 | `clairmap.table` | `clairmap-worker` |
| S | `prs` 存储、加密暂存、提交事务、取代与清理、升级用例 | `clairmap-core` |
| C | 自动消费、`parse run`、`parse status`、`doc reparse`、`unsupported` 的自动重排、结果数据与提示 | `clairmap-core`、`clairmap-cli` |
| V | `doc show` 的解析摘要、处理链与内容渲染，`doc list` 的状态列 | `clairmap-core`、`clairmap-cli` |
| E | 端到端用例、变异测试、评测脚手架、限额与吞吐实测、Linux 全量、FAT 卷补测、文档与验收记录 | 各处 |

集成顺序：S、T1 → C → T2、T3、V → E → 文档。

## 后果

- 导入默认会接着解析，`import` 的耗时变长（每份文档一个 worker 进程）；`--no-parse` 可以只导入。
- 用户第一次能看到解析出来的内容，后面的抽取（切片 8）可以直接基于 IR 开工。
- 本切片结束时，Office、PDF、压缩包、图片仍然是“暂不支持”，库里会有一批 `unsupported` 的文档，等切片 5–7 自动重排。
- worker 的依赖变多，供应链面变大；它们只在沙箱里运行，不进核心。
- 已知限制：四种之外的传统编码会被当成 GB18030 解出乱码；二进制 plist、Markdown 的结构（标题、代码围栏）本切片不识别；新一代成功后旧结果的块不保留。
