# ADR-0038 切片 7：PDF、Office 与 WPS 文档、Word 修订、OCR 缓存与文档内嵌截图

- 状态：已接受（用户 2026-12-06 定：S1–S7 都按建议，其中 S1、S2、S4、S6、S7 附条件；结论与条件见末节，并已写进正文各点）
- 日期：2026-12-06
- 决策编号：D81–D90
- 相关需求：PRS-003、PRS-004、PRS-005、PRS-006（提前部分，S7）、PRS-007、PRS-009、PRS-010、PRS-012、PRS-013、PLT-003、SBX-001、SBX-002、SBX-005、SBX-006、ARC-010、ARC-014
- 修订：ADR-0021（D18）中 docx、pptx、PDF 与老版 Office 的“初始实现”（改为 Rust，D81）；ADR-0004 组件表里 PDF 的选型（PDFium 改为 hayro，D81 第 4 点）；ADR-0037 D77 第 1 点中 OCR 缓存键的范围（见 D86 第 3 点）

## 背景

切片 6 之后，库里还有一批记为“暂不支持”的文档：`container` 种类认得出 docx、pptx、doc、ppt（ZIP 与 OLE 的细分，ADR-0036 D60 第 5 点），以 `unsupported` 结束；PDF 由 `text` 种类验魔数后改派，但 `FAMILY_TABLE` 里没有登记，同样记“暂不支持”。按路线，切片 7 做：

- PDF：文本层抽取（带坐标）、URI / Launch 等动作只识别不访问（PRS-005）、无文本层或以图片为主的页面渲染后整页 OCR（PRS-009）；
- docx / pptx、老版 Office（doc、ppt）与 WPS（wps、dps；et 已随工作簿在切片 5 完成）；
- Word 修订（PRS-004 的最后一块）；
- OCR 缓存表（ADR-0037 D77 第 1 点：随本切片建）；
- 文档内嵌截图的展开与识别（PRS-010 的验收样本 docx、pptx、pdf）。

已有约定里与本切片直接相关的：

- ADR-0021（D18）：按格式择优，docx / pptx 与 PDF 的版面表格“初始实现”是 Python，老版 Office 与 WPS 待评测（候选为 LibreOffice 转换），PDF 文本层是 Rust（PDFium）；PRS-013 要求随产品分发 CPython，Python worker 的构建方式与“预加载后锁死”随首个 Python 解析器所在的切片定——就是本切片。
- 沙箱（ADR-0034、sandbox.md）：Linux 上 worker 是静态 musl、锁死前不起线程、seccomp 白名单很窄；Windows 上是 LPAC。ADR-0037 已经因为同样的理由没有用 ONNX Runtime（C++），改用纯 Rust 的 rten。
- 容器类与种类（ADR-0036 D60 第 2 点）：同一个可执行文件里，种类之间唯一有安全意义的差别是能不能回传子文件，不为每类格式各开一个种类；只有预加载代价不同（OCR 模型）才单开（ADR-0037 D71 第 2 点）。
- 嵌入图片（ADR-0037 D78）：容器回传 `embedded_image` 子文件，按内容去重，由 `image` 种类识别；父文档的对应位置留 `image` 占位块（`child_sha256`）。
- 口令（ADR-0036 D63）：worker 试 `task.passwords` 里的候选口令，只回报下标；没有可用口令时 `done.status = password_required`，任务进 `blocked`。
- 测试语料：docx 64 份（含批注、修订、隐藏文字、外部模板、UNC、内嵌截图、12 份 Agile 加密）、docm 12、pptx 24、pptm 12（备注、隐藏幻灯片、截图、宏）、pdf 63（12 份扫描件、12 份加密、URI / Launch 动作、截图）、doc 12；没有 ppt、wps、dps 样本。

### 本环境做过的技术验证（2026-12-06，临时程序，不进仓库）

| 编号 | 验证内容 | 结果 |
|---|---|---|
| V1 | 纯 Rust 的 PDF 库 hayro 0.9（`hayro-syntax` 解析与解密、`hayro-interpret` 解释内容流、`hayro` 渲染；Apache-2.0 OR MIT）读语料里的 63 份 PDF | 50 份正常打开；标注为加密的 12 份都报“需要口令”（`Decryption(PasswordProtected)`）；1 份其实是改了扩展名的 xlsx（按 D51 改派，不是 PDF 的问题） |
| V2 | 按字形取 Unicode（ToUnicode、预定义 CMap，库内嵌 Adobe 的 CMap）拼出文本，对照 manifest 里埋在正文里的值 | 440 个值找到 438 个；漏的 2 个都在扫描件里（只能靠 OCR）。12 份加密件不在这 440 个值里：没有口令时只能打开到“需要口令”，用口令本解开后的召回见 D90 的评测表 |
| V3 | 速度（4 核机，glibc，opt-level 3） | 文本抽取每页约 0.5 ms；扫描件 2 页按 200 dpi 渲染共 90 ms |
| V4 | 线程与系统调用 | hayro 全家不起线程：`vello_cpu` 的多线程特性不开、`pic-scale` 缺省单线程；源码里没有 `available_parallelism` / `num_cpus` 的调用路径（`pic-scale` 只在 `threading` 特性下用，hayro 不开）；SIMD 检测用 `cpuid` 指令，不读 `/proc` |
| V5 | Python 方案的代价（按 ADR-0021 的估计与切片 6 的经验，未实测） | CPython 与依赖 60–100 MB；一文一进程的启动 0.3–1 秒 CPU；静态 musl 的 CPython 要自己编（扩展模块全部静态链接），否则要为它新开一类 glibc worker（rseq、`set_robust_list` 等要重新处理，sandbox.md 第 4.7.5 节）；“锁死前预加载”要把所有模块先 import 完；Windows 的 LPAC 下要验证 CPython 的 DLL 加载。可用的库里 PyMuPDF 是 AGPL（禁用），pdfplumber / pdfminer.six（MIT）版面好但纯 Python、慢；python-docx 不读修订 |
| V6 | 语料的 docx、pptx | 都是 OOXML 标准结构：修订是 `w:ins` / `w:del`，隐藏文字是 `w:vanish`，外部模板在 `settings.xml.rels` 的 `attachedTemplate`，加密的 12 份是 OLE 里的 `EncryptionInfo` + `EncryptedPackage`（Agile） |

## 决策

### D81 实现语言、种类与解析器（PRS-003、PRS-012、PRS-013）

1. ★ **全部用 Rust，不引入内置 Python**（取舍 S1；用户 2026-12-06 同意，附 4 个条件，见下面的 a–d）。理由：
   - 效果：PDF 文本层的召回在语料上已经是 438 / 440（V2），漏的只能靠 OCR；docx / pptx 是 XML，修订、批注、隐藏文字、外部引用这些安全相关的内容 Python 现成的库（python-docx、python-pptx）反而不读，要自己写，用哪种语言写都一样；Python 唯一明显占优的是 PDF 的表格结构（pdfplumber），这一项列为已知限制，以后按评测（PRS-012）再议；
   - 代价：不需要为 CPython 解决静态构建、锁死前预加载、glibc 的系统调用、LPAC 下的 DLL 加载（V5）；安装包不增加 60–100 MB；每份文档不多 0.3–1 秒的解释器启动；worker 仍是一个静态可执行文件；
   - 与切片 6 选 rten 不选 ONNX Runtime 的理由一致。
   用户的条件：
   - a. **用数字推翻 ADR-0021 的理由**。ADR-0021 选 Python 的理由是“docx / pptx 的复杂结构 Python 明显更好”，所以 docx、pptx 要补与 PDF 同口径的评测数字（语料里埋在文档里的值抽到多少），PRS-012 的验收也要求每种格式登记评测结果。PDF 的 438 / 440（V2）与 12 份加密件的结果一并写进本 ADR（D90 的评测表）。
   - b. **PRS-013 落成阶段变更**：由 M1 移到 M2（不废弃），否则 `cargo xtask trace --phase M1 --strict` 过不了。同步改：需求清单第 4 节按阶段的统计、PLT-003 验收里关于 Python worker 的例外、附录 B 的 PDF 与 Office 老格式两行、M1 验收清单里 PRS-013 那一行；需求清单升 v0.15 并记入附录 C。PRS-012 的条目文字不动（机制保留，只是当前没有用 Python 实现的格式）。本 ADR 修订 ADR-0021 与 ADR-0004 的 PDF 选型。
   - c. **PDF 的乱码兜底**：见 D84 第 1 点。
   - d. **表格同行**：见 D84 第 2 点。
   D18 的结论加注“切片 7 起 Office 与 PDF 用 Rust（D81）”。
2. 种类：
   - docx、pptx、doc、ppt、wps、dps 进已有的 `container` 种类（容器类：嵌入图片与对象要回传子文件；ZIP 与 OLE 的细分本来就在这里做，D60 第 5 点）；
   - PDF 新开种类 `pdf`：容器类（附件与嵌入文件回传子文件）、可锁死、不关闭任何缓解策略；**预加载 OCR 模型**（扫描页与页面里的截图在本进程里识别，D85），所以不放进 `container`——否则每个 docx、zip 都要多读 31 MB 模型（ADR-0037 D71 第 2 点的同一理由）。
3. 解析器（版本各自独立，从 `1` 起）：

   | 种类 | 解析器 | 处理 |
   |---|---|---|
   | `container` | `clairmap.docx` | docx、docm、dotx、dotm（含 WPS 存成 OOXML 的 wps） |
   | `container` | `clairmap.pptx` | pptx、pptm、ppsx、potx（含 WPS 存成 OOXML 的 dps） |
   | `container` | `clairmap.doc` | doc、dot、wps（OLE 里的 `WordDocument` 流） |
   | `container` | `clairmap.ppt` | ppt、pps、dps（OLE 里的 `PowerPoint Document` 流） |
   | `pdf` | `clairmap.pdf` | pdf |

4. 依赖（都是 MIT / Apache-2.0，登记到 xtask 的 `WORKER_ONLY_PARSERS`，只进 worker）：`hayro`、`hayro-interpret`、`hayro-syntax`（★ PDF 引擎，取舍 S2；用户 2026-12-06 同意，附 3 个条件）；OOXML 用已有的 `zip` 与 `quick-xml`；OLE 用已有的 `cfb`。不用 PDFium（C++，要 Zig 从源码编或新开 glibc worker，问题与 ONNX Runtime 相同）。S2 的条件：
   - a. 扫描件常用的 JBIG2、CCITT（G3 / G4）、JPEG 2000 要能解；解不了的写成已知缺口（实测结果记在本 ADR 的实现回写里）。
   - b. 用户口令为空、只设了属主口令的 PDF 能直接打开，不标“需要口令”。
   - c. 在 `Cargo.toml` 里锁定版本（`=`），过许可证审计（`cargo xtask` 的许可证检查与 ARC-010）；PDF 引擎放在 worker 自己的接口后面（`kinds/pdf/engine.rs`），解析器只经它取页面、字形、图片与动作，以后能换引擎。
5. ★ 老版 Office 与 WPS（取舍 S3）：**自己写读取**，不用 LibreOffice 转换。doc / wps 按 FIB 与表流里的分段表（piece table）还原正文，按段落标记分段、按单元格标记还原表格行；ppt / dps 按 `PowerPoint Document` 流的记录树取每张幻灯片的文本原子（`SlideListWithText` 给顺序）、备注与母版文字。读不出的（结构损坏、加密）退回字符串提取，照常打质量标记（`unparsed_format` 与 `partial_failure`；加密的标 `encrypted`），并给出语料上的召回数字（D90）。用户 2026-12-06 同意，无附加条件。理由：LibreOffice 体积数百 MB、是另一套需要沙箱化的大程序，与 S1 的理由相同；这两种格式的正文用分段表与文本原子就能取全，复杂排版不影响安全分析要的文字。

### D82 docx 与 pptx 的 IR（PRS-003、PRS-004、PRS-005）

1. docx：
   - 正文按 `word/document.xml` 的顺序：段落为 `paragraph`，标题样式（内置“Heading N / 标题 N”或样式里的 `outlineLvl`）为 `heading`，编号段落为 `list_item`；表格为 `table` 与 `table_cell`（`row` / `column` 从 0 起，`gridSpan` 与 `vMerge` 折算成 `col_span` / `row_span`，合并延续的格不另产出）；
   - 页眉、页脚、脚注、尾注、文本框按所在部件各自分段；
   - 定位：`locator.member` 是部件名（如 `word/document.xml`、`word/header1.xml`）；文档里有 `w:lastRenderedPageBreak` 或分页符时另给 `locator.page`（Word 上次排版的页码，近似值）；
   - 批注（`word/comments.xml`）为 `comment`（`author`），文本是批注内容；
   - 隐藏文字（`w:vanish`、`w:specVanish`）单独成块，带 `hidden = text`；
   - 文档属性（core、app、custom）为 `metadata`；有 `vbaProject.bin` 时记“含宏”的 `metadata`，VBA 源码沿用工作簿的读取（`code`，`language = vba`）；
   - 外部引用只记录（PRS-005）：`settings.xml.rels` 的 `attachedTemplate`（`remote_template`）、`TargetMode="External"` 的超链接与图片（`hyperlink` / `external_image`）、域代码里的 `INCLUDEPICTURE`、`INCLUDETEXT`、`HYPERLINK`，目标是 `\\` 或 `file://` 的记 `unc_path`。
2. pptx：
   - 按 `ppt/presentation.xml` 的 `sldIdLst` 顺序，每张幻灯片一个 `heading`（标题占位符的文字，没有时为“第 N 张”不出块，只用 `locator.slide`），文本框与形状的段落为 `paragraph`，表格为 `table` / `table_cell`；定位 `locator.slide` 从 1 起；
   - 演讲者备注为 `notes`；隐藏幻灯片（`show="0"`）上的全部块带 `hidden = slide`；批注（老式 `commentAuthors` + `comments` 与新式 `modernComment`）为 `comment`；
   - 属性、宏、外部引用同 docx。
3. 嵌入图片与对象（PRS-010，沿用 ADR-0037 D78）：`word/media/`、`ppt/media/` 里被引用的图片回传为 `embedded_image` 子文件，引用它的位置（段落之后、所在幻灯片里）加 `image` 占位块（`child_sha256`）；`word/embeddings/`、`ppt/embeddings/` 回传为 `embedded_object`（嵌入的 xlsx、docx 等各自解析），每个子文件另有一个 `member` 块。小图标由 `image` 种类按 D75 第 2 点跳过 OCR。外链图片（`TargetMode="External"`）只记录，不取。
4. 老版格式：doc / wps 的正文、表格、页眉页脚与脚注按分段表的区间切出（主文档、脚注、页眉、批注、尾注、文本框各一段）；属性取 OLE 的 `SummaryInformation` 与 `DocumentSummaryInformation`；有 `Macros` 存储时记“含宏”。ppt / dps 同 pptx 的映射（幻灯片、备注、隐藏幻灯片尽力而为）；图片取 `Pictures` 流 / `Data` 流里的 BLIP 记录（PNG、JPEG、EMF / WMF 只列不识别），回传为 `embedded_image`，占位块放在文档末尾（老格式里图片与位置的对应关系本版不还原）。

### D83 Word 修订（PRS-004）

1. docx：`w:ins`、`w:moveTo` 里的文字是现行正文的一部分，照常进所在段落；另为每处修订出一个 `revision` 块（`change = inserted`，`author`，日期进属性 `date`）。`w:del`、`w:moveFrom` 里的 `w:delText` 不在现行正文里：出一个 `revision` 块（`change = deleted`），并带 `hidden = revision`（`HiddenReason` 只追加新值 `revision`）——删掉的旧口令正是 PRS-004 要找的内容。格式修订（`w:rPrChange`、`w:pPrChange`）不出块。批注与修订里的文字都参与之后的抽取。
2. ★ doc / wps 的修订（取舍 S5；用户 2026-12-06 同意，并要求在 M1 验收清单 PRS-004 一行写明：doc 里删掉的文字作为正文抽出、不标“修订”，docx 的修订完整支持）：**本版不单列**。分段表还原出的正文里，删除修订的文字仍在（Word 二进制格式只是给它加了删除标记），所以会作为普通正文被抽出，只是不标“修订 / 隐藏”。要单列需要解析字符属性表（CHPX 里的 `sprmCFRMarkDel` / `sprmCFRMarkIns`），工作量与风险都不小，语料里也没有样本；留作后续。

### D84 PDF 的文本层、属性、动作与附件（PRS-003、PRS-005、PRS-007）

1. 用 `hayro-interpret` 解释每页内容流，取每个字形的 Unicode 与位置，按基线把字形归成行（同一基线、字距不超过字号的 1.5 倍为同一段文字），行为 `text_line`（`locator.page`、`locator.bbox`，`unit = pt`，左上角原点），每页的行再按纵向间距聚成段落 `paragraph`（行是段落的子块）。顺序按内容流里出现的顺序；检测到明显的多栏或乱序（行的纵坐标大幅回跳）时文档带 `possibly_out_of_order`。没有 Unicode 映射的字形记为 U+FFFD。**乱码兜底**（S1 的条件 c）：一页抽出的字形里映射不出的比例高（U+FFFD 与私用区字符合计超过 30%，且至少 8 个）时，这一页按扫描页处理（渲染后整页 OCR，D85），文本层的行不再输出，文档带新的质量标记 `garbled_text_layer`（文本层不可信，已改用 OCR）。语料是工具生成的，未必覆盖没有 ToUnicode、靠预定义 CMap 的中文字体（WPS、打印驱动导出的常见）；能补就在测试里补这类样本（测试代码写最小 PDF：Identity-H 编码、无 ToUnicode 的 CID 字体）。
2. 表格结构本版不还原（S1 里说的已知限制），但**同一行的单元格落在同一行文字里并带坐标**（S1 的条件 d）：按基线归行时不因字距断行，同一基线上相隔较远的几段文字（字距超过字号的 1.5 倍）用制表符连成一个 `text_line`，行带整行的 `bbox`。这样“账号”与“口令”同行的关系留在一行文字里；以后要在 Rust 里按坐标还原表格时，解析器升级会自动重排（D51 第 6 点），重排时从字形坐标重算即可，IR 里不另存每格的横坐标。
3. 属性：Info 字典（标题、作者、主题、关键词、创建者、生成器、创建与修改时间）与 XMP 里的同类字段为 `metadata`；页数、PDF 版本、是否加密、加密算法为 `metadata`。
4. 动作与外部引用只识别、绝不执行或访问（PRS-005，红线 3）：文档级 `OpenAction`、`AA`，页面与注释的 `A` / `AA`，链接注释，书签里的动作。`URI` 记 `pdf_uri`，`Launch` 记 `pdf_launch`；`GoToR`、`GoToE`、`SubmitForm`、`ImportData`、`JavaScript`、`Rendition` 记 `other`，目标写动作类型与目标（JavaScript 记脚本的前 4 KiB 为 `code` 块，`language = javascript`，不执行）；目标是 UNC 或 `file://` 的记 `unc_path`。
5. 附件：`EmbeddedFiles` 名称树与文件附件注释里的文件回传为 `attachment` 子文件（各自入队解析），每个附件一个 `member` 块。
6. 加密：用户口令为空、只设了属主口令的直接打开（S2 的条件 b；只记“已加密”的元数据，不标 `password_required`）；需要口令时，引擎支持带口令打开就按 D63 试 `task.passwords`，可用就在 `done.password_index` 报下标，都不对就 `password_required`（只发 `ir-head`）；引擎不支持时只标 `password_required`，在实现回写里写明（S7 的条件 4）。
7. 表单域的值（AcroForm 的 `V`）为 `key_value`（键是完全限定的域名），隐藏的域（`F` 标志的 hidden）带 `hidden = other`。

### D85 扫描页、页面截图与文档内嵌截图的 OCR（PRS-009、PRS-010）

1. 页面分类：一页满足“可见文字少于 32 个字（含 U+FFFD 过半的情形）且图片覆盖页面面积的一半以上”是**扫描页**：按 200 dpi 渲染整页（页面图片的有效分辨率更高时按它取、至多 300 dpi；渲染图不超过 5,000 万像素），整页做 OCR；页面上的 `image` 块（`width`、`height` 是渲染尺寸，`ocr`、`ocr_profile` 同 D76）下挂 `text_line`，坐标换算回页面的 `pt`。文档有扫描页时带 `ocr_applied`；全部页都是扫描页时另带 `no_text_layer`。
2. 有文本层的页面上的图片：在页面上的显示面积不小于 64 × 64 pt、像素不小于 D75 第 2 点的小图标阈值的，解码成像素后在本进程里识别（不回传子文件：PDF 里的图片常是解码后才成形的流，没有一个可以去重的独立文件），每张一个 `image` 块（`locator.bbox` 是它在页面上的位置）下挂 `text_line`（坐标换算到页面 `pt`）。同一个图片对象在多页重复出现只识别一次（按对象号）。
3. docx / pptx / doc / ppt 的嵌入图片按 D82 第 3 点回传子文件，由 `image` 种类识别（同一字节内容只识别一次）。
4. `task.ocr` 对 `pdf` 种类同样下发；`--no-ocr`、`ocr.enabled = false`、缺模型时页面照常出文本层，图片块记 `skipped_disabled` / `skipped_unavailable`，文档带 `ocr_skipped`，之后 `parse run --ocr-pending` 补做（ADR-0037 D77 第 2 点，不改）。
5. 上限：一份 PDF 至多 10,000 页（其余记 `truncated`）；每页渲染不超过 5,000 万像素；每页至多识别 64 张图片；单页 OCR 至多 2,000 行。PDF 流的解压沿用 2 GiB 内存上限兜底，另对单个流的解压结果设 256 MiB 的上限（超出记该页 `partial_failure`）。

### D86 OCR 缓存表与扫描件的时限（PRS-009，sandbox.md 第 6.2、8.3、8.4 节）

1. 新帧（协议只追加，规范第 8.3 节）：
   - `0x0C ocr-plan`（worker → 核心）：本任务要识别的图片清单，每项是缓存键（见第 3 点）与像素数；一个任务至多发一次，在 `working` 或 `emitting` 里、首个 `ir-refs` 之前；
   - `0x0D ocr-cache`（核心 → worker）：对 `ocr-plan` 的答复：命中的缓存项（每项的 OCR 行：文本、置信度、像素坐标）与续期规则（`per_item_ms`：每完整识别一项后推多少；`max_budget_ms`：总预算的上限）。答复之前 worker 不得再发任何帧（新子状态 `planning`，规则同 `reading`）。答复总长不超过单帧上限 8 MiB，放不下的命中项按未命中处理。
2. ★ 时限（取舍 S4；用户 2026-12-06 同意，改一点）：**延长按已完成的页兑现，不按声明一次给足**。worker 报的项数只决定上限（以及进度显示）：总上限是基础时限加“未命中项数 × 30 秒”，仍不超过 4 小时；核心每收到一项完整识别的结果（`image` 块 `ocr = done`、带 `ocr_key`、不是取自缓存），才把本任务的截止时间后推 30 秒，至多后推“未命中项数”次。worker 一侧同样按完成数续期：预算 = min(任务的 `budget_ms` + 已完成数 × `per_item_ms`, `max_budget_ms`)，每识别完一项就把攒着的块马上发出（不等攒满一批），核心才能及时续期。理由（用户）：项数是处理不可信文件的 worker 自己报的，一次给足的话，报 480 页后卡住的文档会占一个并发槽 4 小时；按进度续期则卡住后约 30 秒就被杀。**30 秒是暂定值**，验收时用实测的每页耗时校正。这样一份 300 页的扫描件仍能在一次运行里识别完（4 线程下一页约 5–10 秒）。`image` 种类（多帧 GIF、多页 TIFF）同样发 `ocr-plan`。
3. ★ 缓存表 `prs_ocr_cache`（parse 模块的迁移 0003，本机类 L、不同步、在加密的项目库里；取舍 S6；用户 2026-12-06 同意，补一条：边收边存，见第 4 点）：键是 `(文档, 图片键, OCR 配置标识)`。图片键是解码后、缩放前的像素的 SHA-256（宽、高与 RGB 字节）；PDF 的页面图是渲染出来的，所以页面图的键在像素之前还计入渲染器标识（渲染器名称与版本、渲染分辨率），换渲染器或分辨率就自然不命中。OCR 配置标识是模型与参数的版本（`ppocrv6s-1`）。这样缓存键覆盖了用户要求的“文档、页或图片的哈希、OCR 配置标识（模型、参数、渲染分辨率与渲染器版本）”。值是 OCR 行的 JSON。**范围限定在同一份文档内**，而不是 ADR-0037 D77 写的“按图片内容跨文档共享”：缓存的写入来自 worker 的输出，而 worker 处理的是不可信文件，如果跨文档共享，一份恶意文档可以声称“某个哈希的图片识别出的是这些字”，污染别的文档的 OCR 结果（比如让一张含口令的截图识别成空白）。限定在同一份文档内，一份文档最多只能影响它自己的结果。这样仍覆盖了缓存要解决的情形：解析器升级后的重解析、`--ocr-pending` 补做、扫描件被时限打断后续做、同一文档里重复出现的页面；损失的只是“两份不同的 PDF 里有同一张扫描页”这类少见情形，而独立图片与嵌入图片本来就按内容去重（D61）。
4. 写入（用户补的条件）：**识别结果边收边存，不等任务结束**。会话在收 IR 块时就凑出完整识别的图（`ocr = done`、带 `ocr_key`、不是取自缓存的 `image` 块与它的 `text_line` 子块；下一块不是它的子块，或到了 `ir-refs` / `done`，这张图就收齐了），交给消费循环；消费循环至多每 2 秒在一个写事务里写一批，不等任务提交。这样扫描件在中途超时或崩溃后，重试只做剩下的页（与第 2 点配合）。任务失败时已经收齐的图照样留在缓存里；没收齐的最后一张不写。命中的项 worker 照常输出块（`text_line` 来自缓存），并在 `image` 块上带 `ocr_cached = true`。M1 没有删除文档的命令；以后加删除时缓存行随文档一并删除。`doctor` 报缓存的项数、行数与大小；`parse clear-cache`（新命令；命令注册只允许一到两段名字，所以不叫 `parse cache clear`；审计记 `ocr_cache_clear`，细节只有删除的项数）清空本项目的缓存。PRS-009、PRS-010 的文字不改：相同字节的图片跨文档只识别一次，仍由 D61 的内容去重承担。
5. 缓存只是加速：缓存行损坏或解不出时按未命中处理，不让任务失败。

### D87 分派、改派与自动重排（ADR-0035 D51，ADR-0036 D60）

1. `EXTENSION_TABLE`：docx、docm、dotx、dotm、pptx、pptm、ppsx、potx、doc、dot、wps、ppt、pps、dps 派给 `container`（原来就是）；pdf 派给新种类 `pdf`。
2. `FAMILY_TABLE` 登记 `docx`、`pptx`、`doc`、`ppt` → `container`，`pdf` → `pdf`。按 D51 第 6 点，库里此前记“暂不支持”的这几族文档在下次 `parse run` 时自动重排。`odt`、`odp`、`rtf` 仍不登记（附录 B 的 P1“待评测”，不在本切片）。
3. `container` 的细分：ZIP 里有 `word/document.xml` 交 `clairmap.docx`，有 `ppt/presentation.xml` 交 `clairmap.pptx`；OLE 里有 `WordDocument` 交 `clairmap.doc`，有 `PowerPoint Document` 交 `clairmap.ppt`；扩展名与内容不符照常标 `extension_mismatch`。
4. ★ 整体加密的 OOXML（OLE 里的 `EncryptionInfo` + `EncryptedPackage`，取舍 S7；用户 2026-12-06 同意，附 4 个条件）：**本切片支持用口令本解密**。按 ECMA-376 的 Agile 加密（SHA-512 / SHA-1 派生、AES-CBC）与 Standard 加密（AES-ECB）用 `task.passwords` 试口令，解出的 ZIP 按细分交给 docx / pptx / 工作簿的解析器；都不对是 `password_required`。用到的密码学 crate 只在 `kinds/container/` 里（D63 第 7 点的既有规则）。老式 RC4 加密（Office 97–2003 的 doc / ppt）只识别、标 `encrypted`。条件：
   - a. 排在最后一波，工期紧时先砍它；砍掉就继续只标“已加密”。
   - b. 属于 PRS-006（M2）的提前部分：按 PRS-014 的做法在 M1 验收清单里分段记录，不改 PRS-006 的阶段。
   - c. 解密后在同一进程里交给对应的解析器，明文不落盘，也不作为子文件入队。
   - d. 口令照 D63 的规矩，只回报下标；PDF 的口令解密如果 hayro 支持就一并做（D84 第 6 点），不支持就在实现回写里写明。

### D88 沙箱与安全上限（SBX-001、SBX-002、SBX-005、SBX-006）

1. `pdf` 种类与 `image` 种类相同：锁死前读入 OCR 模型、不起线程；锁死后按 `task.ocr.threads` 建显式线程池；hayro 渲染单线程（V4）。白名单不加系统调用；逃逸测试矩阵与 `doctor` 的试启动覆盖 `pdf`。
2. OOXML 的 ZIP 读取沿用 D62 的炸弹判定（单个部件解出超过 64 MiB 且超过压缩后的 1,000 倍即拒绝）；XML 不展开实体、不读外部 DTD（同 ADR-0035 D53 第 2 点）；部件数至多 10,000。
3. OLE：分段表的段数至多 100,000、文本至多 256 MiB；ppt 的记录嵌套至多 64 层、记录长度越界即停。
4. PDF：对象引用成环、交叉引用表损坏由 hayro 处理（坏页记 `partial_failure`，不让整份失败）；内容流的操作数至多 1,000 万个 / 页（超出停该页）；Form XObject 嵌套至多 32 层。
5. 变异测试（D69 的框架）加 docx、pptx、doc、ppt、pdf 的种子；确认只会被拒绝或失败、不崩核心。

### D89 命令、显示与自检

1. `doc show`：PDF 显示页数、扫描页数、OCR 行数、动作与附件数；docx / doc 显示段落、表格、批注、修订（插入 / 删除）、隐藏文字的块数；pptx / ppt 显示幻灯片数、隐藏幻灯片、备注。
2. `parse run --ocr-pending` 覆盖 `pdf` 种类（文档带 `ocr_skipped`）。
3. `doctor`：`pdf` 种类的试启动（与 `image` 同样核对 OCR 模型），新代码 `PDF_KIND_UNAVAILABLE`（错误）；OCR 缓存的项数、行数与大小（信息 `OCR_CACHE`，有缓存时才报）。
4. `parse clear-cache`（D86 第 4 点）。

### D90 测试、评测与验收

1. 单元测试用测试时生成的小样本（docx、pptx 由测试代码拼 XML 打包；PDF 由测试代码写最小的 PDF 对象；doc、ppt 由测试代码按格式写最小的复合文档）。另用 LibreOffice 在开发机上从虚构内容转出几份 ppt / doc 样本放进 worker 的测试资源（各不超过 64 KiB，带“TEST SAMPLE - FICTIONAL DATA”标记），作为真实写出器的回归样本；CI 不需要 LibreOffice。
2. `cargo xtask eval-parse` 覆盖新格式；PRS-003 的成功率、PRS-009 的字符准确率（含 PDF 扫描页与 docx / pptx / pdf 的内嵌截图）按 D59、D80 的口径出数。另按 V2 的口径（manifest 里埋在文档正文里的值，在 IR 的块文本里能找到多少）给每种格式出召回数字，登记进下表与 PRS-012 的验收记录（S1 的条件 a、S3）：

   | 格式 | 份数 | 埋入的值 | 找到 | 备注 |
   |---|---|---|---|---|
   | PDF（V2，技术验证） | 63 | 440 | 438 | 漏的 2 个在扫描件里，只能靠 OCR；12 份加密件不在其中 |
   | docx | 52 | 676 | 664 | 余下 12 个是远程模板地址，正确地记为外部引用，不算漏；12 份加密件另计 |
   | docm | 12 | 118 | 118 | |
   | pptx | 24 | 176 | 176 | |
   | pptm | 12 | 182 | 182 | |
   | doc（语料） | 12 | 100 | 100 | 语料里的 doc 都是单段 UTF-16 的小样本 |
   | doc（LibreOffice 从语料的 docx / docm 转出） | 64 | 794 | 771 | 漏的都是转换时丢掉的远程模板与 VBA，转出的字节里本来就没有 |
   | ppt（LibreOffice 从语料的 pptx / pptm 转出） | 36 | 358 | 355 | 同上；语料里没有 ppt、wps、dps |
   | PDF（实现，文本层） | 61 | 570 | 495 | 口径比 V2 宽：外部引用里的值也计入分母；12 份加密件用口令解开后计入 |
   | PDF（实现，文本层加 OCR） | 61 | 570 | 569 | 漏的 1 个是扫描件里弧形印章上的字 |
   | 加密的 docx / xlsx（给口令） | 13 | 209 | 209 | 13 份都是 Agile；口令下标全部正确，完整性校验全部通过 |
   | 文档里截图中的值（只在截图里） | 38 | 96 | 94 | docx 4 / 5、pptx 16 / 16、pdf 74 / 75；经核心展开子文件、`image` 种类识别（PRS-010） |
3. PRS-010 在本切片验收：语料里含截图的 docx、pptx、pdf，截图里的文字能在 OCR 行里找到。PRS-004 的 Word 修订、PRS-005 的 PDF 动作在本切片补齐。
4. Windows 上的构建、LPAC 沙箱里的 `pdf` 种类、中文样本的 OCR 基线在主会话补验（列入待办）。

## 实施计划

1. 契约与协议：`WorkerKind::Pdf`、`HiddenReason::Revision`、`QualityFlag::GarbledTextLayer`、新属性（`ocr_key`、`ocr_cached`、`date`）、`ocr-plan` / `ocr-cache` 帧与两侧状态机；`cargo xtask schema`。
2. 核心：种类登记、分派表、缓存表迁移与边收边存、按完成的项续期、`doc show`、`doctor`、`parse clear-cache`。
3. worker：`container` 的 docx、pptx、doc、ppt 解析器；新种类 `pdf`（文本层、属性、动作、附件、口令、页面分类、渲染与 OCR）；`image` 种类接入 `ocr-plan`；最后一波是 OOXML 解密（S7 的条件 a）。
4. 测试、评测、文档：sandbox.md、ir.md、command-api.md、需求清单 v0.15、M1 验收清单、CHANGELOG。

## 后果

- 正面：不引入 CPython、PDFium、LibreOffice，worker 仍是一个静态可执行文件、仍可锁死；PRS-004 与 PRS-010 可以在本切片关闭；扫描件可以一次识别完。
- 负面：PDF 的表格结构不还原；doc 的修订不单列；ppt / doc 的图片不挂到原位置；可执行文件增大（hayro 及其依赖约 3–5 MB，内嵌 CMap 与标准字体约 1 MB）。
- 协议加两个帧、状态机加一个子状态，核心与 worker 的状态机测试同步扩充。
- 需求文字要改（附录 B、PRS-013 的阶段、PLT-003 的验收例外、D18），需求清单升 v0.15；PRS-012 的条目文字不动。
- 后续：PDF 表格结构、doc 修订、odt / odp / rtf、按需引入 Python（PRS-012 的评测结论不好时）。

## 带 ★ 的取舍与用户的结论（2026-12-06）

用户的结论：七项都按建议定，其中五项附条件。条件已写进正文各点，这里汇总。

| 编号 | 问题 | 结论 | 条件 |
|---|---|---|---|
| S1 | 实现语言 | 全部 Rust，不引入内置 Python（D81 第 1 点） | a. 补 docx / pptx 的评测数字，口径同 PDF；PDF 的 438 / 440 与 12 份加密件写进 ADR（D90）；b. PRS-013 移出 M1（到 M2，不废弃），同步改统计、PLT-003 的例外、附录 B 两行、M1 验收清单，需求清单升 v0.15；PRS-012 的条目文字不动；c. PDF 乱码兜底：映射不出的比例高的页按扫描页 OCR 并打质量标记（D84 第 1 点）；d. 表格不还原结构，但同一行的单元格落在同一行文字里并带坐标（D84 第 2 点） |
| S2 | PDF 引擎 | hayro（D81 第 4 点） | a. 确认能解 JBIG2、CCITT、JPEG 2000，解不了的写成已知缺口；b. 只设属主口令的 PDF 直接打开（D84 第 6 点）；c. 锁定版本、过许可证审计，引擎放在自己的接口后面 |
| S3 | 老版 Office 与 WPS | 自写读取，读不出退回字符串提取，不用 LibreOffice（D81 第 5 点） | 无附加条件；退回字符串提取时照常打质量标记，并给出语料上的召回数字 |
| S4 | 扫描件的时限 | 新帧延长时限（D86 第 2 点） | 改一点：按已完成的页续期，每收到一页后推 30 秒（暂定，验收时按实测校正），总上限 4 小时；声明的页数只决定上限 |
| S5 | doc 的修订 | 本版不单列（D83 第 2 点） | 在 M1 验收清单 PRS-004 一行写明：doc 里删掉的文字作为正文抽出、不标“修订”，docx 的修订完整支持 |
| S6 | OCR 缓存的范围 | 只在同一份文档内复用（D86 第 3 点） | 识别结果边收边存，不等任务结束；缓存键含文档、页或图片的哈希、OCR 配置标识（模型、参数、渲染分辨率与渲染器版本）；PRS-009、PRS-010 的文字不改 |
| S7 | 整体加密的 docx / pptx / xlsx | 本切片支持用口令本解密（D87 第 4 点） | a. 排在最后一波，工期紧先砍；b. 属 PRS-006 的提前部分，分段记在验收记录里，不改阶段；c. 同一进程里交给解析器，明文不落盘、不作为子文件入队，口令只回报下标；d. hayro 支持就一并做 PDF 的口令解密，不支持写明 |

## 实现回写

2026-12-06，Linux（发布版与调试版静态 musl worker，真实沙箱，PP-OCRv6 small）。评测数字见 D90 的表；全语料 `cargo xtask eval-parse`：已登记解析器处理 1729 个，完全成功率 95.1%、不失败率 100.0%（D59 的暂定目标都达到）；PDF 扫描页的字符准确率 97.1%。

**hayro 的实测（S2 的条件）**

- 版本锁定为 `=0.9.0`（hayro、hayro-interpret、hayro-syntax），新增的 41 个锁文件条目逐个核对许可证，都在 `deny.toml` 的允许清单里（MIT、Apache-2.0、BSD-3-Clause、Zlib、Unicode-3.0）；hayro 只进 worker，`cargo xtask arch` 的 `WORKER_ONLY_PARSERS` 与核心禁用表都登记了。只有 `kinds/pdf/engine.rs` 引用 hayro，渲染器标识 `hayro-0.9.0` 从这里出、进缓存键，测试核对它与锁文件里的版本一致。
- JBIG2、CCITT、JPEG 2000 的解码随缺省特性带进来。实测：CCITT G4（图片与 ImageMask 两种）与 JBIG2 通用区域（MMR）编码的扫描页能渲染并识别出预期文字；**已知缺口**：算术编码、带符号字典的 JBIG2 与 JPEG 2000 没有样本，未验证；语料里的扫描件都是 JPEG。
- 口令：hayro 支持带口令打开，所以 PDF 的用户口令按 D63 试候选、报下标（S7 的条件 d 做到）；只设属主口令的直接打开、只记“已加密”。口令只以 UTF-8 传给 hayro，R ≤ 4 的老文件若用 Latin-1 口令会对不上（已知缺口）。
- 上限：Form XObject 嵌套至多 32 层（hayro 自己的上限是 50，解析前先走一遍核对）；每页操作符至多 1,000 万个（截断内容流，Form XObject 里的不计）；hayro 解压单个流时不设上限，256 MiB 的上限在解压之后核对，字体与图片只靠 2 GiB 内存上限兜底（已知缺口）。hayro 里的 panic 在 worker 里接不住，1,800 多例变异里没有出现。XFA 表单不读。

**与草案的偏离与补充**

1. D82：嵌入图片按 `media/` 里的全部图片回传（不只被引用的），藏在包里没被引用的图片也会被识别；占位块只出现在真正引用的位置。图表、SmartArt、版式与母版里的模板文字不读。docx 的编号定义不读，列表项只知道层级、不知道是项目符号还是编号。
2. D82 第 4 点（S7）：Agile 支持 SHA-1 / 256 / 384 / 512 派生与 AES-128 / 192 / 256，`spinCount` 至多 1,000 万；校验 HMAC，不符时照常解析、加 `partial_failure` 并记元数据 `office.encryption.integrity`；解出的包至多 512 MiB；Extensible 加密、非 AES 与只有证书的只识别。明文在一块会清零的缓冲里原地解密，内存输入源换出与释放时清零；zip crate 与各解析器内部的缓冲不在清零范围内。修了文本种类识别加密 Office 的一处老问题（3.2 版误判为 Agile，Standard 的算法与密钥长度偏移不对）。
3. D81 第 5 点（S3）：doc 不给页码、不单列隐藏格式的文字、嵌套表格摊平；标题与编号只认段落直接格式与内置标题样式；Word 95 的快速保存文件直接走字符串兜底；ppt 的表格只出文字、母版占位提示文字跳过；doc 与 ppt 的图片位置不还原，占位块放在文档末尾；EMF / WMF 也作为 `embedded_image` 回传。
4. D84：页数、扫描页数（元数据 `scanned_page_count`）与幻灯片数（`slide_count`）由 worker 出，供 `doc show` 的按格式统计（D89 第 1 点）。全扫描件同时带 `ocr_applied` 与 `no_text_layer`，按 D59 现在的口径 `no_text_layer` 扣分，所以 PDF 的完全成功率是 82.0%（11 份 partial 都是识别正确的全扫描件）。用户 2026-12-06 定（D59 的口径补充）：`no_text_layer` 与 `garbled_text_layer` 说的是输入本身，文档同时带 `ocr_applied`（确实识别出了文字）时不扣分；单独出现（做了识别却一行字都没有）仍算 partial；识别被跳过或没做完照旧由 `ocr_skipped`、`partial_failure` 扣分。按新口径这 11 份算成功，PDF 61 份全部成功，全语料成功 1656、partial 73，完全成功率 95.8%（数字见第 9 条）。
5. D85：预扫描为算缓存键先渲染一遍扫描页、识别时再渲染一遍；预扫描至多用基础预算的一半，之后的页用临时键，被打断后重试时这些页不能从缓存续做。有隐藏文字层的“可检索扫描件”按有文本层的页处理，整页图另按 D85 第 2 点再识别一次。重复出现在后面页上的同一图片对象不再出块。图片的位置换算假设没有旋转或倾斜。识别行超过 2,000 行时标 `truncated`（与 `image` 种类一致）。
6. D90 第 1 点：LibreOffice 转出的 doc / ppt 样本只用于本机评测（上表），没有放进 worker 的测试资源；doc / ppt 的单元测试用测试代码按格式拼的复合文档。
7. `cargo xtask eval-parse` 的候选口令文件支持 `[行业]` 分节（语料里有 37 个虚构口令，超过每个任务 32 个的上限）；PDF 的 OCR 准确率单列一行，不计入 D80 的图片判定。
8. 已知的老问题（未改）：加密文件给了口令重排之后，原来的 blocked 行还在，`parse status` 仍把它数进 `blocked` 与 `awaiting_credentials`（文档本身已解析）。
9. **Windows 上的补验（D90 第 4 点；2026-12-06，Windows 10 22H2、MSVC、Rust 1.100.1）**：
   - `cargo xtask ci` 通过（3094 个测试通过、0 失败、10 忽略，含 C 运行库导入检查与崩溃矩阵）；设了 `CLAIRMAP_OCR_MODELS`，真模型与 LPAC 沙箱里的用例都真的运行（`parse_e2e` 的切片 7 用例、PDF 扫描页的真模型识别、加密 OOXML 解密、OCR 缓存与 `parse clear-cache`、升级测试的冻结点 `slice_7`）。
   - 1.100.1 的 clippy 比交付时用的 1.97.0 多一条 `chunks_exact_to_as_chunks`，新代码里有三处（`legacy.rs`、`ppt.rs`、`pdf/engine.rs`），改用 `as_chunks`，行为不变。
   - `cargo xtask eval-parse`（发布版 worker 拷进运行时目录、经沙箱启动，真做 OCR，按行业分节的候选口令，963 秒）：已登记解析器处理 1729 个，成功 1656、partial 73、需要口令 0、failed 0，完全成功率 95.8%、不失败率 100.0%；与 Linux 的结果按新口径折算（成功 1645 + 11、partial 84 − 11）一致。docx 64、pdf 61 全部成功（含 12 份加密 docx 与 12 份加密 PDF）。OCR：独立图片合计 91.5%、中文 93.0%（与切片 6 的基线相同），PDF 扫描页 97.1%（与 Linux 相同）。
   - 每页识别耗时：最慢的几份扫描 PDF 整份 12–14 秒、2–3 页，折合每页至多约 7 秒（整份的墙钟时间 ÷ 页数，含起进程与读模型，2 线程）；D86 第 2 点的 30 秒续期值有 4 倍以上余量，暂不调整。
   - 没有做的：没有用真的 `clairmap doctor` 手工冒烟（`pdf` 种类的试启动与 `OCR_CACHE` 只有自动测试；`pdf` 种类在 LPAC 里能起来由评测的 63 次真实启动证明）；算术编码的 JBIG2 与 JPEG 2000 仍没有样本。
