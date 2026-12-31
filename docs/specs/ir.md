# 文档中间表示（IR）规范 v1（初稿）

> 对应需求：PRS-001、PRS-002、PRS-004、PRS-005、PRS-007、PRS-009、PRS-010、PRS-011、PRV-001。Schema：`ir.document`。

## 1. 作用

解析器（Rust 或内置 Python 实现的沙箱 worker，或解析器插件；每种格式用哪种实现见 PRS-012 与需求清单附录 B，现阶段全部为 Rust，D179）把任意格式的文件转换成统一的 IR。之后的抽取、预览、检索与证据定位都只依赖 IR，不再接触原文件格式。

IR 由 worker 产出，属于不可信数据：核心按 Schema 严格校验（拒绝未知字段、检查大小限额（sandbox.md 第 11 节）），并按第 5 节重新计算块 ID，不采信 worker 给出的 ID。身份字段以核心为准，子文件的哈希与长度由核心重算。

## 2. 文档

| 字段 | 说明 |
|---|---|
| `ir_version` | IR 主版本，当前为 1 |
| `sha256` | 源文件内容的 SHA-256，小写十六进制 |
| `size` | 源文件字节数 |
| `format` | 识别出的格式、声明的扩展名、二者是否不符（PRS-002）；文本类另有 `encoding`（`utf-8`、`utf-16le`、`utf-16be`、`gb18030`，ING-010；二进制没有这一项。ADR-0035 D52 第 5 点，新增可选字段，不升主版本） |
| `parser` | 解析器 ID 与版本（PRS-008） |
| `quality` | 质量标记（第 8 节） |
| `blocks` | 块列表，按阅读顺序排列 |
| `children` | 子文件：压缩包成员、邮件附件、嵌入对象、嵌入图片（ING-009 的血缘）。每个引用有 `name`、`sha256`、`size`、`relation`；切片 5 起另有可选的 `name_raw`（Base64，解码后至多 4 KiB：名称不是严格合法 UTF-8 时的无损字节）、`name_encoding`（`utf-8`、`gb18030`、`utf-16`、`cp437`，编码识别在 worker 里做，ADR-0036 D64）与 `modified`（容器里记录的修改时间，Unix 毫秒，不可信，只作展示）。`sha256` 总是有值：以核心重算的为准（ADR-0036 D61 第 6 点） |
| `external_refs` | 外部引用：远程模板、外链图片、UNC 路径、超链接、PDF URI / Launch 动作。只记录，绝不访问（PRS-005） |

## 3. 块

| 字段 | 说明 |
|---|---|
| `id` | 块 ID（第 5 节） |
| `kind` | 块类型及其属性（下表） |
| `text` | 块的纯文本。表格容器本身没有文本，文本在单元格块中 |
| `locator` | 定位（第 4 节） |
| `parent` | 父块 ID：表格 → 单元格，列表层级，图片 → OCR 文字行 |
| `hidden` | 隐藏原因：隐藏 / 深度隐藏的工作表、隐藏行、隐藏列、隐藏幻灯片、隐藏文字等（PRS-004） |
| `origin` | 文本来源：`native`（文件自带）、`ocr`、`strings`（字符串提取，PRS-011） |
| `confidence` | OCR 置信度，0–1 |

| `kind.type` | 含义 | 属性 |
|---|---|---|
| `paragraph` | 段落 | — |
| `heading` | 标题 | `level` |
| `list_item` | 列表项 | `level` |
| `table` | 表格容器 | `rows`、`columns`；流式解析的 csv / tsv（单元格不缓存）两者都为 0，表示“未知”，消费方以单元格的 `row` / `column` 为准（ADR-0035 D53 第 3 点） |
| `table_cell` | 单元格 | `row`、`column`、`row_span`、`col_span` |
| `code` | 代码 | `language`（源代码按行组分块，不是一行一块；语言取自扩展名，ADR-0035 D53） |
| `key_value` | 配置项，`text` 为值 | `key`：完整键路径，如 `spring.datasource.password`；数组下标写 `[i]`，XML 的属性写 `@名字` |
| `image` | 图片（独立图片的每帧 / 每页一块）或容器里的图片占位，OCR 行与二维码作为其子块 | `width`、`height`；切片 6 新增：`ocr`（`done` / `skipped_small` / `skipped_disabled` / `skipped_budget` / `skipped_unavailable`，没有经过 OCR 流程的块省略）、`ocr_profile`（OCR 配置标识，如 `ppocrv6s-1`，只在 `done` 时有）、`child_sha256`（容器占位块指向的子文件内容哈希，64 位小写十六进制）（ADR-0037 D76、D78） |
| `text_line` | 一行文字（OCR 行；随图片与 PDF 的切片）。切片 4 的日志与源代码按行组进 `paragraph` / `code`，不用这一种 | — |
| `comment` | 批注 | `author` |
| `revision` | 修订 | `change`（`inserted` / `deleted`）、`author` |
| `notes` | 演讲者备注 | — |
| `metadata` | 文档属性（作者、单位、最后修改人等），`text` 为值 | `name` |
| `qr_code` | 图片里解出的二维码，`text` 是解码内容（不可信，原样），`locator.bbox` 是码的位置（`px`），父块是所在的 `image` 块（ADR-0037 D76 第 3 点，切片 6 新增） | — |
| `member` | 容器的一个条目（压缩包成员、邮件附件、嵌入对象），`text` 是成员路径或附件名，`locator.member` 同值；目录、符号链接、被跳过与被截断的条目也各有一块，所以 `member` 块数通常多于回传了内容的 `children` 个数（ADR-0036 D61 第 5 点，切片 5 新增） | `entry`（`file`、`dir`、`link`、`other`）必填；`size`、`packed_size`、`modified`（Unix 毫秒）、`encrypted` 可选，容器没有记录时省略 |

## 4. 定位

| 字段 | 适用 | 说明 |
|---|---|---|
| `page` | PDF、Word | 页码，从 1 开始 |
| `bbox` | PDF、图片、OCR | 左上角原点；`unit` 为 `pt`（PDF）或 `px`（图片） |
| `sheet` | 表格文件 | 工作表名 |
| `cell` | 表格文件 | A1 表示法，合并单元格写区域，如 `B3:C4` |
| `slide` | 演示文稿 | 幻灯片序号，从 1 开始 |
| `line_start` / `line_end` | 文本类 | 行号，从 1 开始，闭区间 |
| `member` | 容器内 | 压缩包内路径或附件名 |
| `source_span` | 文本类 | 块在源文件解码后文本中的字节区间 |
| `record` | Windows 事件日志（evtx） | 事件记录号，从 1 开始（ADR-0036 D66 第 7 点，切片 5 新增） |

表格单元格的 `row` / `column` 从 0 开始；同一位置出现多个块时（如同一行的多段 OCR 结果），以出现顺序区分（第 5 节的序号）。

## 5. 块 ID

```text
blk_ + hex( SHA-256( 源文件 SHA-256 ‖ 0x00 ‖ 解析器 ID@版本 ‖ 0x00 ‖ JCS(locator) ‖ 0x00 ‖ 同定位序号 ) )[0..32]
```

同一文件、同一版本的解析器在任何客户端上得到相同的块 ID（Q3）。解析器升级后 ID 可能变化；新一代成功后旧结果的块**删掉**，只留结果摘要行标 `superseded`（ADR-0035 D54 第 5 点，新旧结果的对比是 M2 的 PRS-008）。

块 ID 公式的输入取自核心：源文件 SHA-256 取自库里的记录，解析器 ID@版本取自登记的解析器，同定位序号由核心按到达顺序计数；worker 传输时块不带 ID。

## 6. 偏移单位

IR 与提及中的所有偏移统一为 **UTF-8 字节偏移、左闭右开**。

- 核心与内置抽取器都是 Rust 实现，正则与多模式匹配直接给出字节偏移，无需换算。
- 插件 SDK 提供与 Unicode 码点、UTF-16 之间的换算函数；GUI 在显示高亮时换算为 UTF-16。
- 核心校验每个偏移都落在字符边界上，并且 `text[start..end]` 与提及的原始值一致，否则拒收。

## 7. 文本规则

- 保留原文，不做 Unicode 规范化；NUL 由 worker 去掉；核心遇到含 NUL 的字符串拒收。
- 零宽字符与双向控制字符原样保留，由预览负责可视化（PRV-002）。
- 规范化只在抽取阶段进行（EXT-007）。

## 8. 质量标记（PRS-007）

`no_text_layer`、`possibly_out_of_order`、`partial_failure`、`unparsed_format`、`ocr_applied`、`password_required`、`truncated`；切片 5 新增 `encrypted`（文档或其中一部分已加密、本版只识别不解密：KeePass、整体加密的 Office、PGP 加密数据、密钥库里加密的条目；与 `password_required` 的区别是不等口令，任务照常成功，ADR-0036 D66）；另有 `multi_volume`（分卷压缩包：只列出了本卷能列出的成员，其余卷不在库里，没有回传子文件；任务照常成功，`doc show` 写明“分卷压缩包，只列出了本卷”，ADR-0036 D65 第 5 点）。切片 6 新增 `ocr_skipped`：文档里有图片因 OCR 被关闭（`skipped_disabled`）或不可用（`skipped_unavailable`：缺模型、哈希不符）而没有识别，`parse run --ocr-pending` 按它把文档重新入队；因时间预算没识别的帧记 `partial_failure`，不记 `ocr_skipped`（ADR-0037 D77 第 2 点与实现回写第 2 条）。`ocr_applied` 在文档至少有一行 OCR 文字时出现。切片 7 新增 `garbled_text_layer`：PDF 某页的文本层不可信（映射不出 Unicode 的字形，即 U+FFFD 与私用区字符合计超过 30% 且至少 8 个），这一页的行不输出、改用整页 OCR（ADR-0038 D84 第 1 点）；整页 OCR 不完整（中途到时、出错、到了预算没识别、渲染失败）时另记 `partial_failure`，OCR 关掉或不可用时另记 `ocr_skipped`。

## 9. 限额

worker 输出受限（SBX-005、SBX-006）：块数 5,000,000（暂定，切片 4 定）、单块文本 1 MiB、嵌套深度 64、非正文字符串 4 KiB，子文件引用数与外部引用数也有上限。输出写到上限的九成即停并标 `truncated`，不得静默丢弃；核心复核，超限拒收。子文件预算见 sandbox.md 第 10 节。

## 10. 各格式的映射要点

| 格式 | 映射 |
|---|---|
| 纯文本、Markdown 的表外正文 | 按空行分段，每段一个 `paragraph`；超过 64 行或 16 KiB 时在行边界上切开（ADR-0035 D53 第 1 点） |
| Markdown 管线表（含随手记） | 表头和 ASCII 分隔行声明的列数一致时，发 `table` 和按表内行列编号的 `table_cell`。少列补空位，空格不发块。多列行保留原文字及位置，在该表的格块之后发出，后续格沿用原表并接续表内行号。格文本取可见文字并带解码后的原文 `source_span`。表头或数据格出现链接、图片或引用链接标记时，整份沿用文字读法。仅有方括号标签的格，在资料里出现引用定义时才触发回退。裸网址、尖括号里的网址和邮箱照常按格读，含 `://` 的无空白片段保留原文拼写。已知依赖同行文字的密钥、摘要等表暂按整份正文读。合法表的列数超过 2 万，或结构化发块会超过文档预算时，也整份沿用文字读法。列数不符或分隔符不合格仍记作格式异常。异常行和回退原因分别在 `doc show` 的 `parse.markdown_tables` 中报告，独立于截断标记 |
| 日志、源代码、网络设备配置 | 按行组分块，不是一行一块：连续的行凑到 32 行或 8 KiB 为一块（日志是 `paragraph`，源代码是 `code`），带行号；单行超过 1 MiB 时切成多块 |
| 结构化配置（json、yaml、toml、xml、ini、properties、.env、XML 形态的 plist） | 每个叶子值一个 `key_value` 块，带完整键路径与行号；注释也保留（各成 `paragraph`），ini 里没有分隔符的行同样留成 `paragraph`；语法错误或超过嵌套深度时退回行组分块并标 `partial_failure`；XML 不展开实体、不读外部 DTD（ADR-0035 D53 第 2 点） |
| csv / tsv | 一份文件一个 `table`，单元格为 `table_cell` 子块（`row` / `column` 从 0 起，空单元格不产出），按行号定位；csv 的分隔符在 `,`、`;`、制表符、`|` 里按前 64 行的列数一致性选（ADR-0035 D53 第 3 点） |
| 工作簿（xlsx、xlsm、xlsb、xls、et、ods） | 每个工作表一个 `table`（`locator.sheet`），单元格为 `table_cell` 子块（`locator.sheet` / `cell` 的 A1 表示法，`row` / `column` 从 0 起，空单元格不产出，公式取缓存值）；隐藏工作表 / 行 / 列、批注、文档属性、定义名称带 `hidden` 或 `metadata`；宏是否存在为 `metadata`，VBA 源码为 `code`（`language = vba`）；嵌入对象与图片为子文件（`embedded_object` / `embedded_image`），超链接与公式里的外部工作簿、URL、UNC 只记录（ADR-0036 D66 第 1 点）；切片 6 起 xlsx 系列的图片按 drawing 的锚点在所在工作表里加 `image` 占位块（`locator.sheet` / `cell` 为锚点左上角，`child_sha256` 指向子文件；xls 与 xlsb 未做，ADR-0037 D78） |
| 邮件（eml、msg、mht / mhtml） | 头信息为 `metadata`（发件人、收件人、抄送、密送、主题、日期、Message-ID、回复地址、Received 链、X-Originating-IP 等）；纯文本正文为 `paragraph`，HTML 正文按 `clairmap.html` 的块类型；附件、内嵌图片、嵌套邮件为子文件（`attachment` / `embedded_image`），每个附件另有一个 `member` 块；mht 的非 HTML 部分按 `Content-Location` 命名回传（ADR-0036 D66 第 2 点）；切片 6 起图片附件与内嵌图片在其 `member` 块之后加 `image` 占位块（`child_sha256`，ADR-0037 D78） |
| html / htm / xhtml | `<title>` 为 `heading`，正文、列表、表格映射到对应块；注释、`hidden` 属性、行内 `display:none` / `visibility:hidden`、`<input type=hidden>` 带 `hidden`；内联 `<script>` / `<style>` 为 `code`；`href`、`src`、`srcset`、`action`、`<link>`、meta refresh、CSS `url()` 等外部地址只记录（ADR-0036 D66 第 3 点、PRS-005） |
| 密钥与证书（PEM、DER、PKCS#8、PKCS#12、JKS / JCEKS、OpenSSH、ppk、known_hosts、authorized_keys） | 原文逐段保留为 `paragraph`（与 `clairmap.text` 相同）；每个对象后跟 `metadata`：证书的主题、颁发者、序列号、有效期、主题备用名、公钥算法与长度、SHA-256 指纹；私钥的类型、长度、是否加密；PKCS#12 / JKS 的别名、条目类型与明文证书。加密条目只标记 `encrypted`，不尝试破解（ADR-0036 D66 第 4 点） |
| 运维连接配置（rdp、ovpn、WireGuard、ssh_config、tnsnames.ora、odbc.ini） | 每个键一个 `key_value`，键路径是格式自己的（如 `wireguard.Peer[0].Endpoint`、`ssh.Host[1].HostName`、`tnsnames.DB.ADDRESS`）；ovpn 的内嵌 `<ca>` / `<cert>` / `<key>` 原文为 `code`（`language = pem`）；rdp 的 `password 51:b:` 只写一条“含加密存储的凭据”`metadata`，不解密（ADR-0036 D66 第 5 点） |
| 注册表导出（reg） | 每个值一个 `key_value`，键路径是 `HKEY_…\子键\值名`（默认值 `@`）；`hex(2)` / `hex(7)` 按 UTF-16LE 解成字符串，其余十六进制原样保留；`[-HKEY…]` 与 `=-` 记删除（ADR-0036 D66 第 8 点） |
| Windows 事件日志（evtx） | 每条事件一个 `paragraph`，文本是 `System` 与 `EventData` 的“名=值”逐行展开；`locator.record` 是事件记录号（从 1 起）；坏块跳过并标 `partial_failure`（ADR-0036 D66 第 7 点） |
| drawio / dio | 每页一个 `heading`（`locator.page`）；图形标签与提示文字去 HTML 标记后为 `paragraph`；自定义属性为 `key_value`；压缩页先还原；`link` 的远程地址只记录（ADR-0036 D66 第 6 点） |
| vsdx | 每页一个 `heading`（`locator.page`），形状文字为 `paragraph`；隐藏图层 / 形状带 `hidden`；`visio/media/` 与 `visio/embeddings/` 为子文件；`Hyperlink` 只记录（ADR-0036 D66 第 6 点）；切片 6 起页面上引用 `visio/media/` 图片的 `ForeignData` 形状在所在页加 `image` 占位块（隐藏形状的带 `hidden`，ADR-0037 D78） |
| ofd | 每页一个 `heading`，每页的文字对象（`TextCode`）为 `paragraph`（`locator.page`）；`DocInfo` 为 `metadata`，`DocRoot` 的键为 `key_value`；附件为子文件（`attachment`），资源清单与 `Res/` 下的图片为子文件（`embedded_image`）；`Signs/` 只列清单、不验证签名（ADR-0036 D66 第 6 点）；切片 6 起页面里的 `ImageObject` 按所引用的资源在所在页加 `image` 占位块（`child_sha256`，ADR-0037 D78） |
| 压缩包（zip、7z、rar、tar、gz / tgz、bz2、xz）与其他容器 | 每个条目一个 `member` 块：`text` 与 `locator.member` 是成员路径，属性有 `entry`（`file`、`dir`、`link`、`other`）、`size`、`packed_size`、`modified`、`encrypted`；目录、符号链接、被跳过与被截断的条目也列出；压缩包注释、邮件头、工作簿属性等是 `metadata`；回传了内容的成员在 `children` 里，各自独立解析（ADR-0036 D61 第 5 点） |
| 移动应用包（apk、aab、xapk / apks、ipa、hap、wxapkg） | 二进制清单（AXML、aapt2 protobuf、plist、module.json）中的要点为 `metadata`（包名与 Bundle ID、版本、最低与目标 SDK、权限、导出组件、深链接、ATS、权限说明等），全量按键路径为 `key_value`；签名证书按 `clairmap.keys` 的规则给主题、颁发者、有效期与 SHA-256 指纹（不验签）；DEX、Mach-O、方舟字节码的字符串按 `origin = strings` 分段；选中回传的文件为子文件（assets、res/raw、一种 ABI 的原生库、包内 plist / json / js / html 等），图片与编译过的资源只列在 `member` 块里（ADR-0036 D70） |
| docx / docm / dotx / dotm（`clairmap.docx`）；doc / dot / wps（`clairmap.doc`） | 正文按顺序为 `heading`、`paragraph`、`list_item`；表格为 `table` 加 `table_cell`（`row` / `column`、跨行跨列，单元格里的段落以换行连接）；页眉页脚、脚注尾注、文本框各成块并带定位；批注为 `comment`（带作者，跟在引用它的段落后面）；docx 的修订：插入的文字照常进正文并带修订属性，删除的文字单独成块、带 `hidden = revision`、作者与时间（doc / wps 的修订本版不单列，删掉的文字作为正文，ADR-0038 D83）；隐藏文字带 `hidden = text`；文档属性、宏是否存在为 `metadata`，VBA 源码为 `code`；远程模板、外部超链接与图片、UNC、`INCLUDEPICTURE` / `INCLUDETEXT` / `HYPERLINK` 域只记为外部引用；嵌入图片为 `embedded_image` 子文件并在引用处留 `image` 占位块，嵌入对象为 `embedded_object` 子文件加 `member` 块（ADR-0038 D82）。doc 读不出结构时退回字符串提取，标 `unparsed_format` 与 `partial_failure`；老式 RC4 加密只识别、标 `encrypted` |
| 整体加密的 docx / pptx / xlsx | 给了口令（D63）时在同一进程里解密，按解出的 ZIP 交给对应解析器，IR 与未加密的相同，另有 `metadata` `office.encryption.integrity`（`verified`、`mismatch`、`absent`）；口令都不对是 `password_required`（ADR-0038 D82 第 4 点） |
| pptx / pptm / ppsx / potx（`clairmap.pptx`）；ppt / pps / dps（`clairmap.ppt`） | 按 `locator.slide` 定位、按演示顺序；每张幻灯片标题在前为 `heading`，其余文字为 `paragraph`，表格为 `table` 加 `table_cell`（ppt 的表格只出文字）；备注为一个 `notes` 块；批注（新旧两种）为 `comment`；隐藏幻灯片上的全部块带 `hidden = slide`，隐藏形状带 `hidden = other`；`metadata` `slide_count` 是幻灯片数（含空白页）；属性、宏、外部引用、嵌入图片与对象同 docx（ADR-0038 D82） |
| pdf（解析器 `clairmap.pdf`） | 每页的文字按基线归行：同一基线上间距超过字号 1.5 倍的几段用制表符连成一个 `text_line`（表格的同一行落在一行里），行是 `paragraph` 的子块（段落的 `text` 为空）；都带 `locator.page` 与 `locator.bbox`（`pt`，左上角原点），按内容流顺序，行序大幅回跳时标 `possibly_out_of_order`。Info 与 XMP（`xmp.*`）的字段、页数、PDF 版本、加密算法为 `metadata`；表单域为 `key_value`（完全限定域名，隐藏的带 `hidden`）；JavaScript 的前 4 KiB 为 `code`（`language = javascript`）；URI、Launch 等动作只记外部引用；附件与嵌入文件为 `member` 块并回传子文件（`attachment`）。映射不出 Unicode 的字形过多的页不出文本层、标 `garbled_text_layer`（ADR-0038 D84）。扫描页（可见文字少于 32 个且图片覆盖过半）与乱码页整页渲染（200 dpi，页面图片的有效分辨率更高时至多 300 dpi）后识别：一个 `image` 块（`locator.bbox` 是整页，`width`、`height` 是渲染尺寸，`ocr`、`ocr_profile`、`ocr_key` / `ocr_cached` 同图片）下挂 OCR 的 `text_line`（`origin = ocr`，坐标换算回页面 `pt`），替换这一页的文本层；没识别时文本层照常、`image` 块记原因。文本页上显示不小于 64 × 64 pt 的图片各一个 `image` 块（`locator.bbox` 是它在页面上的位置，`width`、`height` 是像素），其下是 OCR 行（页面 `pt`），同一个图片对象只识别一次。有 OCR 行时标 `ocr_applied`，全部页是扫描页时标 `no_text_layer`（D85）。`metadata` `scanned_page_count` 是扫描页数（乱码页不算） |
| 图片（png、jpg / jpeg、bmp、gif、tif / tiff、webp，解析器 `clairmap.image`） | 元数据各为一个 `metadata`（`exif.datetime_original`、`exif.make`、`exif.gps_latitude` 等，PNG 文本块为 `png.text.<关键字>`）；每帧 / 每页一个 `image` 块（`width`、`height`、`ocr`、`ocr_profile`；gif 的帧与 tiff 的页带 `locator.page`），其下 OCR 的每一行一个 `text_line` 子块（`origin = ocr`、`confidence` 为行内字符概率的均值、`locator.bbox` 用 `px` 原图坐标，按阅读顺序），再是二维码的 `qr_code` 子块；GIF 中与之前某帧像素完全相同的帧记 `done`、没有子块（ADR-0037 D76） |
| 只识别不解析（kdbx、没有口令时整体加密的 Office、老式 RC4 加密的 doc / ppt / xls、PGP） | 只有 `ir-head` 与 `metadata`（类型、版本、算法），标 `encrypted`；SQLite、mdb 仍走 `clairmap.strings`，`format.detected` 写识别结果（ADR-0036 D66 第 9 点） |
| 未识别格式 | 提取的字符串为 `paragraph`（`origin = strings`，凑成至多 4 KiB 的块），标记 `unparsed_format`（`clairmap.strings`）。认得出、但这一版还没有对应解析器的二进制族（切片 7 起是 RTF、odt / odp 与分卷以外的其余容器细分；此前还有 PDF、各图片格式与 docx / pptx / doc / ppt）**不做字符串兜底**：任务记 `unsupported`，结果行只有族名与“扩展名不符”标志，没有块（ADR-0035 D51 第 5 点） |

## 配置字段扩展

配置值块可以携带可选的 `locator.structure`，分段键路径及记录锚点的含义见[第 2 段的配置字段与记录](structured-extraction.md#第-2-段的配置字段与记录)。结构证据独立于原定位，不进入第 5 节的块 ID 摘要。没有字段证据的旧代次继续使用旧键。解析库在现有加密块属性中保存结构证据。
