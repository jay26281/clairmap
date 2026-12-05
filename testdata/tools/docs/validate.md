# validate / coverage / selftest（校验关卡）

> 约定对齐说明（本次合并后补充）：本文档写于对齐 testdata/README.md 之前。测试标记、manifest 字段、特征 / 风险 / 实体代码以 `testdata/tools/README.md` 第 2 节和 `fmtkit/conventions.py` 为准；文中 `ManifestBuilder`、大写旧代码（如 `PASSWORD`、`ARCHIVE`）、`password=` / `title=` / `notes=` 等写法仍可用，由兼容层 `ManifestBuilder` 自动映射成新代码，新脚本请用 `Manifest` 与小写代码。注意：加密文件的口令不再写进 manifest，必须作为 credential 埋设在语料的另一个文件里（validate 用全部 credential 值作候选口令）。

本部分包含 6 个文件：

| 文件 | 作用 |
|---|---|
| `fmtkit/validate.py` | `python -m fmtkit.validate <行业目录>`：manifest 合规 + 格式完整性 + 埋设值核验 + 测试标记 |
| `fmtkit/extract.py` | 独立的格式嗅探与文本抽取器（validate / coverage 使用；**不复用任何写入器代码**） |
| `fmtkit/coverage.py` | `python -m fmtkit.coverage <corpus 目录>`：行业 × 附录 B 格式覆盖矩阵 |
| `fmtkit/appendix_b.py` | 附录 B 格式清单（**待按 docs/requirements/01-requirements.md 附录 B 对齐**） |
| `fmtkit/selftest.py` | `python -m fmtkit.selftest`：跑全部格式模块自测 → validate → 确定性检查 |
| `fmtkit/_selftest/validate_check.py` | validate 自身的负面 / 正面 / 变异测试 |

所有命令都在 `testdata/tools` 目录下运行。字段名、代码表、阈值（2 MB / 15 MB）、测试标记全部来自
`fmtkit.conventions.CONV`（可用 `fmtkit/conventions.json` 或环境变量 `FMTKIT_CONVENTIONS` 覆盖），validate 里没有硬编码。

---

## 1. `python -m fmtkit.validate`

```
python -m fmtkit.validate <行业目录> [<行业目录> ...] [--json] [--allow-unlisted] [--skip-unavailable] [--quiet]
```

| 参数 | 说明 |
|---|---|
| `--json` | 输出机器可读 JSON（`summary` / `problems` / `planted_skipped` / `unverifiable` / `notes` / `files`） |
| `--allow-unlisted` | 目录中存在但 manifest 未登记的文件从**错误**降级为**警告** |
| `--skip-unavailable` | "无法核验"（缺外部工具、缺口令、不支持的加密）从错误降级为警告。正式交付不要用 |
| `--quiet` | 只打印错误与一行汇总 |

退出码：全部通过（没有 error，warning 不影响）为 `0`；否则 `1`。

每条问题一行：`[错误|警告] 文件路径 | 问题类别 | 详情`。最后输出汇总：文件数、体积、埋设值总数、已核验数
（其中依据 ocr_text 的数）、跳过数（verify=false，逐条列出）、错误数、警告数。

函数接口（selftest 就是这样调用的，不走子进程）：

```python
from fmtkit.validate import validate_dir
rep = validate_dir("corpus/finance", allow_unlisted=False, skip_unavailable=False)
rep.ok, rep.errors, rep.warnings, rep.summary(), rep.to_json(), print(rep.render())
```

### 1.1 manifest 检查

| 类别 | 规则 |
|---|---|
| `manifest` | `manifest.json` 必须存在、是 UTF-8 JSON 对象（带 BOM 给警告） |
| `manifest_field` | 顶层必填 `CONV["manifest_required"]`；`files` 是非空数组；每个条目必填 `CONV["file_required"]`；`planted[]` 必填 `CONV["planted_required"]`；类型检查（title/format 非空字符串、features/risks/ocr_text 为字符串数组、verify / extension_mismatch 为布尔、password/notes/real_format 为字符串）；`industry` 与目录名不一致给警告 |
| `code` | features ∈ `feature_codes`、risks 与 planted.type ∈ `risk_codes`、planted.entity ∈ `entity_types`；planted.type 不在条目 risks 中给警告 |
| `path` | 拒绝绝对路径（`/x`、`C:\x`、`//x`）、`..` / `.` / 空段、反斜杠、Windows 非法字符 `<>:"\|?*`、以空格或点结尾的段、Windows 保留名（CON/NUL/COM1…）；解析后越出行业目录；目录中的符号链接 |
| `duplicate` | manifest 中路径重复（NFC + 大小写不敏感比较，因为用户在 Windows 上） |
| `missing` | 路径不存在或不是普通文件 |
| `unlisted` | 目录中存在但未登记的文件（默认**错误**；`--allow-unlisted` 降为警告；忽略 manifest 本身以及 `CONV.get("validate_ignore", ["README.md", ".gitkeep"])`） |
| `size` | 单文件 > `max_file_bytes`；目录合计（全部文件，含 manifest）> `max_dir_bytes` |
| `format` | `format` 必须是附录 B 清单中的取值；扩展名必须与该 format 的扩展名一致；**按魔数/结构嗅探出的真实格式**必须被该 format 接受 |
| `format`（伪装） | `extension_mismatch=true` 必须有 `real_format`；真实格式必须符合 `real_format`；真实格式**必须确实不符合扩展名**（否则伪装不成立）；`extension_mismatch` 与特征 `EXTENSION_MISMATCH` 必须同时出现 |
| `feature` | 声明 `ENCRYPTED` 但文件里检测不到任何加密 → 错误；检测到加密却未声明 → 警告；声明 `MACRO` 但文件是 docx/xlsx/pptx → 错误 |

ECMA-376 加密包（CFB 容器）的 `format` 可以写 docx/xlsx/pptx 等，但必须声明 `ENCRYPTED`。

### 1.2 逐文件格式完整性（嵌套成员同样检查）

嗅探结果（kind）见 `fmtkit.extract.sniff()`。压缩包 / 邮件 / PDF 附件里递归遇到的 OOXML、ODF、OFD、PDF、图片、
CFB 文档、drawio 也会做同样的结构检查，问题类别加前缀 `nested_`。

| 格式 | 检查 |
|---|---|
| zip 及所有 zip 容器 | 本地文件头与中央目录一致（名称、方法、CRC、大小、偏移）；**逐成员完整解压并校验 CRC**；成员名重复；ZipCrypto / WinZip AES 用 manifest `password` 解密后校验 |
| OOXML（docx/docm/xlsx/xlsm/pptx/pptm/vsdx） | `[Content_Types].xml` 存在且良好；**每个部件都有内容类型**（Default 扩展名或 Override）；Override 不能指向不存在的部件；部件名大小写不敏感不重复；全部 XML 部件良好；`_rels/.rels` 存在且 officeDocument（vsdx 为 visio document）目标存在；**每个 .rels 的源部件存在、Id 唯一、内部关系目标存在**；主部件路径与内容类型与扩展名一致（宏版本必须是 macroEnabled 类型） |
| docx | 必须有 `word/document.xml` |
| xlsx | `xl/workbook.xml` 存在、至少一个 sheet、每个 sheet 的 r:id 在 workbook 关系中存在且部件存在 |
| pptx | `ppt/presentation.xml`；presentation 有 slideMaster 与 theme 关系；至少一个 slideLayout 部件；每个 master 引用 layout 与 theme；presentation.xml 中所有 sldId / sldMasterId / notesMasterId 的 r:id 存在；每张幻灯片有 slideLayout 关系；**有备注页时必须有 notesMaster 关系、部件与 notesMasterIdLst** |
| 宏版本（docm/xlsm/pptm） | 主部件有 vbaProject 关系；`vbaProject.bin` 内容类型为 `application/vnd.ms-office.vbaProject`；bin 能被独立 CFB 读取器读回、有 PROJECT 流、VBA/dir 能解压、每个模块源码能解压；非宏版本里出现 vbaProject.bin → 错误 |
| ODF（odt/ods/odp） | `mimetype` 是**第一个**成员、**STORED**、无扩展字段、未加密、内容与扩展名匹配；`META-INF/manifest.xml` 存在且良好，根条目 media-type 与 mimetype 一致，列出的文件都存在、zip 中的文件都已登记；有 `content.xml`；全部 XML 良好 |
| OFD | `OFD.xml` 存在；全部 XML 良好；DocBody/DocRoot 指向的 Document.xml 存在；每个 Page 的 BaseLoc 存在 |
| drawio | XML 良好；根为 `mxfile`/`mxGraphModel`；每个压缩的 `<diagram>`（base64 → raw deflate → URL 解码）能解开且 XML 良好 |
| PDF | 文件头 `%PDF-x.y`；末尾有 `%%EOF`；`startxref` 指向 `xref` 表或 `/Type /XRef` 流对象；**xref 每个 `n` 条目偏移处恰好是 `N G obj`**（对象号、代号都要对）；条目严格 20 字节；第 0 项 `65535 f`；跟随 `/Prev` 链（检测环）；trailer 有 /Root、/Size；文件中出现但不在任何 xref 节中的对象 → 错误；流 `/Length` 与 `endstream` 位置一致 |
| CFB（doc/xls/ppt/msg/vbaProject.bin/加密 OOXML） | 独立读取器：签名、字节序、版本与扇区大小、DIFAT 链与计数、FAT 扇区标记 FATSECT/DIFSECT、目录链、迷你流 / MiniFAT、**每个流的扇区链长度必须恰好等于 ceil(size/扇区)**、链中无环无越界、目录红黑树无环、无不可达项；xls：Workbook 以 BOF 开头、BIFF 记录不越界；doc：FIB 0xA5EC、表流存在；ppt：Current User；msg：`__properties_version1.0` 与 `__nameid_version1.0` |
| PNG | 签名；每块 CRC；首块 IHDR（13 字节、位深/颜色类型合法）；IDAT 连续；IEND 结尾且之后无多余字节；IDAT 解压后长度与宽高一致、滤波类型合法 |
| JPEG | SOI；段结构；有 SOF、SOS；熵编码数据后有 EOI；EOI 后无多余字节 |
| GIF / BMP / TIFF / WebP | GIF 块结构与 0x3B 结束符；BMP 文件大小字段 = 实际大小、DIB 头、像素数据长度；TIFF IFD 链、必需标签、条带偏移不越界；WebP RIFF 大小字段、首块 VP8/VP8L/VP8X 与其签名 |
| JSON 类（json/ipynb/har/tfstate/postman…） | `json.loads` 严格解析（jsonl 逐行）；ipynb：nbformat=4、有 nbformat_minor、cells 列表、metadata、每个单元格类型与字段合法；har：有 log.entries |
| XML / plist | XML 良好格式；plist 能被 `plistlib` 读（XML 与二进制） |
| SQLite | 以只读、immutable 方式打开，`PRAGMA integrity_check` = ok，能读出全部表 |
| eml / mht | `email` 解析；任何 MIME 缺陷（边界缺失、base64 非法字符/填充等）→ 错误；base64 正文严格校验；声明字符集解码失败 → 错误 |
| tar / gz / bz2 / xz / tgz | 完整读出（gzip CRC、截断都会报错），tar 每个成员长度正确 |
| 7z | 起始头 CRC、下一个头 CRC；独立读取器解开后逐文件 CRC；读取器不支持的编码（PPMd、BCJ2 等）退回外部 `tar.exe`/`bsdtar`/`7z`，都没有则"无法核验" |
| RTF | 以 `{\rtf` 开头、花括号平衡 |
| PEM | BEGIN/END 标签配对、base64 合法、内含 DER 结构正确；OpenSSH 私钥魔数与 checkint |
| DER / PKCS#12 / JKS | DER 长度编码一致；JKS 完整性摘要用 manifest password 校验（"Mighty Aphrodite"） |
| KDBX | 头部 SHA-256 / HMAC、块 HMAC（KDBX4）或 StreamStartBytes / 块哈希（KDBX3）在解密过程中校验 |
| evtx | 文件头 CRC32、首个 chunk 签名 |
| 文本 | 能按 BOM / UTF-8 / UTF-16 / GB18030 之一严格解码 |

### 1.3 埋设值核验（planted.value 必须真实出现在文件里）

`fmtkit.extract.extract(data, name, password)` 从文件中抽出全部文本，再做**严格子串匹配**：
两侧都做 Unicode NFC + 把任意连续空白（含换行、全角空格、NBSP）折叠为一个空格，**不做其它任何模糊处理**
（大小写、标点、全半角都不放宽）。抽取器可以产生多个"变体"（例如 Word 的多个 run 直接拼接、按段落换行拼接），
变体只包含文件中真实存在的文字。

| 格式 | 抽取内容 |
|---|---|
| 文本类 | BOM 检测，UTF-8 → UTF-16（无 BOM 也识别）→ GB18030 严格解码；另做原始字节匹配（UTF-8/GB18030/UTF-16LE/BE）；JSON 额外抽取解析后的全部键和字符串值（处理 `\uXXXX` 转义）；XML/HTML 抽取实体解码后的文本；.reg 解码 `hex(2):`/`hex(7):` 字节串；PEM 块解码后抽取证书 DER 中的字符串（Subject、SAN 等）与未加密 OpenSSH 私钥里的注释 |
| OOXML / ODF / OFD / vsdx | 全部 XML 部件的文本节点（拼接与分段两种变体）与**全部属性值**（含 HTML 的属性额外去标签反转义）；非 XML 成员递归（vbaProject.bin、嵌入的 OLE / 包对象 / 附件文档）；成员文件名 |
| drawio | 同 XML，另解压压缩的 `<diagram>`，属性中的 HTML 去标签 + `html.unescape` |
| PDF | 页面内容流（含 Form XObject、注释外观流）中 Tj / TJ / ' / " 的字符串：按字体的 ToUnicode CMap 解码，无 CMap 时 Type0 字体按 UCS-2/UTF-16BE（GBK 系 CMap 按 GB18030），简单字体按 WinAnsi；FlateDecode（含 PNG 预测器）、ASCIIHex、ASCII85、LZW、RunLength；对象流；**所有对象里的字符串**（Info、书签、注释、URI、表单、JS，UTF-16BE BOM 文本串）；XMP 等文本流；嵌入文件递归 |
| 加密 PDF | 标准安全处理器 V1–V5（R2/R3/R4 RC4 与 AESV2，R5/R6 AES-256），依次尝试 manifest password（作为用户口令与所有者口令）与空口令；解不开 → "无法核验" |
| eml / mht | `email`（policy.default）解析：全部头（RFC 2047 解码）、正文 base64 / QP 解码后按声明字符集解码、HTML 正文去标签、附件与内嵌 message/rfc822 递归抽取、附件文件名（RFC 2231） |
| 压缩包 | zip（ZipCrypto / WinZip AES 用 password；GBK 文件名按 cp936 还原，也认 Info-ZIP Unicode Path 扩展）、tar、gz（含原始文件名）、bz2、xz、7z（独立读取器：Copy/LZMA/LZMA2/Deflate/BZip2/BCJ/Delta/7zAES，编码头）递归；成员文件名也算文本 |
| CFB | 每个流做 UTF-16LE（两种对齐）/ UTF-8 / GB18030 / Latin-1 可读串扫描；VBA 模块源码按 MS-OVBA 解压；xls 解析 BIFF8（SST 跨 CONTINUE、LABEL、NUMBER/RK/MULRK/FORMULA 数值、工作表名、页眉页脚、批注 TXO、定义名称）；msg 按属性类型解码（001F/001E/0102），压缩 RTF 正文（LZFu）解压后按 RTF 抽取，HTML 正文，附件数据递归 |
| ECMA-376 加密包 | 独立实现 Agile（SHA-512 等 + AES-CBC 分段）与 Standard（SHA-1 + AES-ECB）解密；失败再尝试 `fmtkit.ooxml_encrypt.decrypt_ooxml`；解出的包按 OOXML 抽取 |
| SQLite | sqlite_master（含建表 SQL）、列名、全部表全部行（文本 / 数值 / BLOB 解码或递归） |
| RTF | `\uN`（按 `\ucN` 跳过替代字符）、`\'xx`（按字体 `\fcharset` 或 `\ansicpg` 解码，多字节连续拼接）、`\binN` 跳过 |
| KDBX | 独立实现 KDBX 3.1 / 4.x：AES-KDF、AES-256-CBC / ChaCha20 外层、Salsa20 / ChaCha20 内部流（受保护的口令字段还原为明文）、gzip；Argon2 KDF 不在标准库中，退回 `fmtkit.kdbx` 提供的读取函数，仍不行则"无法核验" |
| PKCS#12 | 未加密部分直接遍历 DER；PBES2（PBKDF2 + AES-CBC）加密的 SafeContents 用 password 解开 |
| JKS | 别名、证书 DER 字符串；私钥条目（Sun KeyProtector）用 password 解开 |
| 加密私钥（PEM） | `BEGIN ENCRYPTED PRIVATE KEY`（PKCS#8，PBES2 + PBKDF2 + AES-CBC）与 cipher 不是 none 的 `BEGIN OPENSSH PRIVATE KEY`（bcrypt_pbkdf + AES-CTR / CBC）用候选口令解开：成功则明文私钥块（PKCS#8 为 `BEGIN PRIVATE KEY`，OpenSSH 重新封成未加密块）进入抽取文本；没有口令、口令不对或算法不支持 → 文件记入 `encrypted_parts`，报 `password` 类错误（加密内容无法解开）。传统加密的 `Proc-Type: 4,ENCRYPTED` PEM 与 ppk 只识别为加密，不解开。候选口令里 `where` / `note` 提到该文件的先试（OpenSSH 每试一个口令要一次纯 Python 的 bcrypt_pbkdf，16 轮约半分钟） |
| 图片 | **不抽取**。要求 manifest 有非空 `ocr_text`；图片的每个 planted 必须 `verify=false`，或其值出现在 `ocr_text` 中（计为"依据 ocr_text 核验"） |

规则：

* `verify=false` 的条目跳过核验，但计数并在输出中逐条列出（并注明是否已在 ocr_text / 可抽取文本中出现）。
  非图片文件的 verify=false 值既不在可抽取文本、也不在 ocr_text 中 → 警告（请在 location/notes 说明）。
* 值没找到、且抽取过程中**没有**无法处理的部分 → `planted_missing` 错误。
* 值没找到、且有无法处理的部分（缺口令、口令错误、不支持的算法、缺外部工具）→ `unverifiable` **错误**
  （`--skip-unavailable` 才降级为警告）；绝不静默通过。
* 值都找到了但仍有部分内容无法抽取 → 警告列出。

### 1.4 测试标记（`CONV["test_markers"]`，默认 `TEST SAMPLE - FICTIONAL DATA`）

* 图片（嗅探为图片或 format 属于 `CONV["image_formats"]`）不要求标记。
* 其它文件：在**抽取出的文本（含解密后的内容）**或原始字节（UTF-8 / UTF-16LE / UTF-16BE）中找到任一标记即通过。
* 找不到时：
  * 若文件含**无法解密**的加密部分（没给 password、口令错误、算法不支持）：如果条目 `notes` 中写明了标记
    （notes 必须包含标记字符串本身，例如 `"notes": "标记 TEST SAMPLE - FICTIONAL DATA 位于加密正文内"`），降级为警告放行；
    否则报错，提示提供 password 或写 notes。
  * 否则（明文文件、或解密成功的文件）→ `marker` 错误。

  推荐做法：加密文件一律在 manifest 给出 password，让 validate 解密后检查；只有确实无法解密的格式才用 notes 说明。

### 1.5 输出示例

```
$ python -m fmtkit.validate corpus/finance
[错误] docs/a.docx | planted_missing | planted[1] 的值 'NotThere#99' 没有出现在文件可抽取文本中
[错误] r.pdf | pdf | xref 中对象 4 的偏移 250 处不是 "4 0 obj"（实际：b' obj\n<< /Length '）
[警告] crypto/server.p12 | code | planted[0].type=INTERNAL_TOPOLOGY 未出现在条目 risks 中

跳过核验的埋设值（verify=false）：
  - d/scan.png | PASSWORD | 'Img#Fake014'

汇总：文件 22 个（41.4 KB），埋设值 40 个：已核验 39（其中依据 ocr_text 1），跳过 1；错误 2，警告 1。未通过
```

---

## 2. `python -m fmtkit.coverage`

```
python -m fmtkit.coverage <corpus 目录> [--markdown | --json | --csv] [--only-covered] [--out 文件]
```

`<corpus 目录>` 下每个含 `manifest.json` 的子目录是一个行业（也可以直接给单个行业目录）。输出：

1. 每个行业的文件数、埋设值数（含 verify=false 数）、体积、覆盖格式数、覆盖风险类型数；
2. **行业 × 附录 B 格式**矩阵（按类别分组，单元格为文件数，`·` 表示 0）；
3. **风险类型覆盖**矩阵（行业 × 风险代码，单元格为埋设值条数）；
4. 尚未被任何行业覆盖的附录 B 格式；无法映射到附录 B 的条目。

`--only-covered` 只列出至少被一个行业覆盖的格式；`--csv` 输出带 BOM 的 UTF-8（Excel 直接打开）。

映射规则（`appendix_b.classify(format, path)`）：先看文件名是否命中更具体条目的 `name_re`
（例如 `cisco_core.cfg` → netdev、`wg0.conf` → wireguard、`*.postman_collection.json` → postman、
`*_connect_config.json` → finalshell），再看 format 与扩展名都匹配的条目，然后 format 唯一匹配，最后按扩展名。

文本输出示例（节选）：

```
行业汇总：
  行业      文件数  埋设值  verify=false  KB     格式数  风险类型数
  good          21      38             1   32.3      16           7
  selftest     125     244             4  412.3      70          15

行业 × 附录 B 格式（文件数，· 表示 0）：
  类别          格式                   good  selftest    合计
  文本与编码    txt                       3         6       9
                csv                       ·         2       2
  运维开发配置  rdp                       ·         1       1
                netdev                    ·         5       5
  Office OOXML  docx                      1         2       3
  ...
风险类型覆盖（埋设值条数）：
  风险代码            good  selftest    合计
  PASSWORD              24       120     144
  ...
尚未覆盖的附录 B 格式（9）：script, kubeconfig, doc, ppt, xlsb, wps, dps, rar, mdb, evtx
```

Markdown 输出是同样三张表（`| 类别 | 格式 | 行业1 | 行业2 | 合计 |`），适合贴进报告；JSON 输出含
`industries`、`matrix`、`risk_matrix`、`formats`、`uncovered_formats`、`unmapped`。

---

## 3. `fmtkit/appendix_b.py`：附录 B 格式清单

**待按 docs/requirements/01-requirements.md 附录 B 对齐。** 每项 `FormatItem`：

| 字段 | 含义 |
|---|---|
| `code` | 附录 B 项代码（coverage 矩阵的列） |
| `name` / `category` | 显示名 / 类别（文本与编码、运维开发配置、Office OOXML、Office 二进制、WPS、ODF、版式、图示、网页与邮件、图片、压缩包、密钥证书、数据库、日志） |
| `exts` | 扩展名（`""` 表示允许无扩展名） |
| `formats` | manifest `format` 字段允许的取值 |
| `kinds` | 允许的真实格式（`extract.sniff` 的结果；`@text` = 任意文本类） |
| `bare_names` | 无扩展名时允许的文件名前缀（id_rsa、known_hosts、authorized_keys、config…） |
| `name_re` | 用于从通用格式中识别具体条目的文件名正则（只影响 coverage 分类） |

validate 要求 manifest 的 `format` 必须出现在某项的 `formats` 中——行业 agent 需要新格式时，先在这里登记
（写清扩展名与允许的真实格式），validate 和 coverage 自动生效。

---

## 4. `python -m fmtkit.selftest`

```
python -m fmtkit.selftest [--out DIR] [--only 模块,...] [--no-determinism] [--skip-unavailable] [--verbose]
```

1. 默认输出目录：Windows 上若 `C:\Users\llm\AppData\Local\Temp\claude\...\scratchpad\` 存在则用其下的
   `fmtkit-selftest\`，否则 `tempfile.gettempdir()/fmtkit-selftest`。**先清空输出目录**，安全检查：目录名必须是
   `fmtkit-selftest`，否则拒绝运行。
2. `ManifestBuilder(out/"selftest", industry="selftest")`，依次导入 `fmtkit._selftest` 下除 `*_check`、`_*` 外的
   每个模块，调用 `run(mb, rng)`；`rng = random.Random("20240520:<模块名>")`（固定种子、每个模块独立，
   一个模块失败不影响其它模块的随机序列）。导入失败或抛异常记为失败但继续。
3. 写 manifest，**函数调用** `validate_dir`，打印每个模块的文件数、耗时、错误数、警告数与状态，以及全部错误。
4. 确定性检查：同一种子再生成到 `out/selftest-rerun`，逐文件比较 sha256。`.7z` / `.rar` 以及 manifest 条目中
   提到 PowerShell / tar.exe / bsdtar / openssl / ssh-keygen / `nondeterministic` 的文件允许不一致（列为 `[允许]`），
   其它不一致列为 `[不一致]` 并判失败。
5. 没有模块失败、validate 通过、确定性无意外差异 → 退出 0。

实际输出（Linux 云端，2026-11-29）见本节末尾的最终报告；格式如下：

```
模块                文件数    耗时(s)     错误     警告  状态
archive              10     0.03      0      0  通过
cfb                   6     0.39      0      1  通过
...
validate 结果：
汇总：文件 135 个，埋设值 266：已核验 241（ocr_text 0），跳过 25；错误 0，警告 8。
确定性检查：136 个文件，两次生成不一致 0 个（其中允许的外部工具/7z 产物 0 个）
自测通过：模块失败 0 个，validate 通过，确定性通过。
```

---

## 5. validate 自身的测试：`python -m fmtkit._selftest.validate_check`

* **负面用例（50 项）**：缺顶层/条目/planted 字段、非法特征/风险/实体代码、verify 非布尔、路径不存在 / `..` /
  绝对路径 / Windows 非法名、重复路径（大小写）、未知 format、扩展名与 format 不符、实际格式与 format 不符、
  埋设值不在文件中（含只差一个字符）、单文件超 2 MB、目录合计超限、缺测试标记、PDF xref 偏移错误、PDF 缺
  startxref、docx 缺内容类型、docm 缺 vbaProject、xlsx 工作表部件缺失、pptx 有备注无 notesMaster、zip CRC 错
  （deflate 与 STORED 两种）、未登记文件、图片缺 ocr_text、图片埋设值不在 ocr_text、PNG CRC 错、ODF mimetype
  被压缩、extension_mismatch 缺 real_format / 不成立 / 与真实格式不符、JSON 非法、ipynb nbformat≠4、加密 zip
  无口令 / 口令错、加密 PDF 口令错、加密文件缺标记且 notes 未说明、声明 ENCRYPTED 但未加密、CFB 扇区链成环、
  SQLite 损坏、tgz 截断、drawio 压缩内容损坏、7z CRC 错、eml base64 非法、RTF 花括号不平衡。每项都确认报出
  期望类别、`validate_dir().ok` 为 False 且 CLI 退出码非零；另确认 `--allow-unlisted` 只降级为警告。
* **正面用例**：手写的最小 txt（UTF-8/GBK/UTF-16）、json（`\u` 转义中文）、docx（一句话拆成两个 run）、xlsx、
  pptx（含备注与 notesMaster）、odt、PDF（Flate 内容流 + UTF-16BE Info）、**AES-256（V5 R6）加密 PDF**、PNG
  （+ocr_text）、嵌套 zip、**ZipCrypto 加密 zip**、tgz、**7z（LZMA、Copy、LZMA 编码头 + 中文文件名）**、eml
  （RFC 2047 头 + base64 正文 + 附件）、RTF（`\uN` 与 GBK `\'xx`）、压缩 drawio、SQLite、CFB v3——全部由本文件
  独立写出，validate 必须全部通过且核验数与期望一致。
* **变异测试**：`python -m fmtkit._selftest.validate_check --mutate <行业目录>`：把每个 verify=true 的埋设值改成
  文件中不存在的值，validate 必须逐个报出（防止抽取器过度生成导致假阳性）。

输出目录默认 `tempfile.gettempdir()/fmtkit-validate-check`（环境变量 `FMTKIT_VALIDATE_CHECK_OUT` 可改），
全部通过时自动删除（`--keep` 保留）。

---

## 6. `fmtkit/extract.py` 公共 API

```python
from fmtkit import extract as X
X.sniff(data, name="") -> str                     # 真实格式 kind（docx/xlsm/odt/ofd/pdf/png/cfb/msg/xls/7z/tgz/mime/json/text…）
ex = X.extract(data, name="", password=None, member_hook=None)
ex.texts, ex.issues, ex.unverifiable, ex.encrypted, ex.decrypted, ex.encrypted_parts, ex.members, ex.corpus()
X.normalize(s); X.contains(corpus_norm, value)    # 匹配规则
X.CFB(data).streams / .storages / .problems        # 独立 CFB 读取器
X.vba_sources(cfb) -> ([(模块, 源码)], 问题)        # MS-OVBA 解压
X.PDFDoc(data, password); X.pdf_xref_problems(data)
X.SevenZip(data, password).files
X.ooxml_decrypt(info, package, password); X.kdbx_decrypt(data, password)
X.rtf_text(data); X.lzfu_decompress(data); X.der_strings(der); X.xml_texts(xml_bytes, out)
X.read_zip_members(data, password, problems)        # 含 GBK 文件名还原与 WinZip AES
```

---

## 7. 已知限制 / 无法核验的情况（会如实报"无法核验"，不会静默通过）

| 情况 | 原因 / 处理 |
|---|---|
| KDBX 使用 Argon2 KDF | 标准库没有 Argon2；退回 `fmtkit.kdbx` 的读取函数（若提供），否则无法核验。AES-KDF 轮数 > 2,000,000 也视为无法核验（纯 Python 太慢） |
| PKCS#12 使用旧式 RC2 / 3DES PBE | 标准库与 fmtkit.aes 没有 RC2/3DES；只核验未加密部分 |
| xls 带 FILEPASS（RC4 CryptoAPI 加密） | 未实现 |
| 加密的 PEM / OpenSSH 私钥 | 只检查结构与标记，不解密（埋设值应放在注释/明文头或设 verify=false） |
| RAR | 存储方式的 RAR 5.0 由独立读取器 `extract.rar5_store_members` 核对头与数据 CRC；RAR 4、压缩或加密成员退回外部 7-Zip / bsdtar |
| 7z 的 PPMd、BCJ2、ARM 等过滤器 | 独立读取器不支持，退回外部 tar.exe / bsdtar / 7z |
| PDF 公钥安全处理器、非标准加密 | 无法核验 |
| 图片中的文字 | 不做 OCR，只认 manifest 的 `ocr_text` |
| doc / ppt 正文 | 采用流字符串扫描（未解析 piece table），对正常写入的文本有效；被拆散到多个 CHP/段落之外的文字可能需要分开写 planted |

Windows 注意：SQLite 临时文件使用 `Path.as_uri()` 打开（支持盘符路径）；7z 外部工具优先使用
`%SystemRoot%\System32\tar.exe`；selftest 默认输出目录见第 4 节。
