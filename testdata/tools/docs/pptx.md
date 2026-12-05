## fmtkit.ooxml.pptx：PowerPoint 演示文稿（pptx / pptm）

> 约定对齐说明（本次合并后补充）：本文档写于对齐 testdata/README.md 之前。测试标记、manifest 字段、特征 / 风险 / 实体代码以 `testdata/tools/README.md` 第 2 节和 `fmtkit/conventions.py` 为准；文中 `ManifestBuilder`、大写旧代码（如 `PASSWORD`、`ARCHIVE`）、`password=` / `title=` / `notes=` 等写法仍可用，由兼容层 `ManifestBuilder` 自动映射成新代码，新脚本请用 `Manifest` 与小写代码。注意：加密文件的口令不再写进 manifest，必须作为 credential 埋设在语料的另一个文件里（validate 用全部 credential 值作候选口令）。

只用标准库，按 ECMA-376 PresentationML 与 PowerPoint 2016+ 实际输出的包结构写出 `.pptx` / `.pptm`。
输出是确定的：时间取 `dt`（默认 `DEFAULT_DT`），没有随机量；同样的输入两次生成，字节完全一致。

### 生成的包结构

| 部件 | 说明 |
|---|---|
| `ppt/presentation.xml` | `sldMasterIdLst`（id = 2147483648）、`notesMasterIdLst`（有备注时）、`sldIdLst`（id 从 256 起）、`sldSz`、`notesSz`、`defaultTextStyle` |
| `ppt/slideMasters/slideMaster1.xml` | 占位符 title / body / dt / ftr / sldNum，`clrMap`，`sldLayoutIdLst`（id 2147483649 起），`txStyles`（title/body/other，body 1–9 级带 `a:buChar`） |
| `ppt/slideLayouts/slideLayout1..4.xml` | 1 Title Slide（`type="title"`，ctrTitle + subTitle）、2 Title and Content（`obj`，title + idx=1）、3 Title Only（`titleOnly`）、4 Blank（`blank`），每个版式都带 dt/ftr/sldNum |
| `ppt/theme/theme1.xml` | 完整的 `a:theme`：clrScheme 12 色（Office 配色）、fontScheme（major/minor 的 latin/ea/cs，ea 默认 "Microsoft YaHei"，另有 Hans/Jpan/Hang 等 script 字体）、fmtScheme 中 fill/ln/effect/bgFill 各 3 项 |
| `ppt/notesMasters/notesMaster1.xml` + `ppt/theme/theme2.xml` | 只要有一张幻灯片带备注就生成；备注母版用独立的主题部件（与 PowerPoint 一致） |
| `ppt/slides/slideN.xml` | 隐藏幻灯片写 `<p:sld show="0">` |
| `ppt/notesSlides/notesSlideN.xml` | 与幻灯片双向关联（slide→notesSlide，notesSlide→slide 与 notesMaster） |
| `ppt/presProps.xml`、`ppt/viewProps.xml`、`ppt/tableStyles.xml` | PowerPoint 必需的三个属性部件；tableStyles 的 `def` 是内置“中度样式 2 - 强调 1” |
| `ppt/media/imageN.*` | 图片；相同字节只存一份 |
| `ppt/vbaProject.bin` | 仅 pptm；由 `_opc.vba_project_bin("powerpoint")` 生成（`fmtkit.vba` 可用时是真实 CFB 工程） |
| `docProps/core.xml`、`docProps/app.xml` | app.xml 含 `Slides`、`Notes`、`HiddenSlides`、`Words`、`Paragraphs`、`PresentationFormat`、`HeadingPairs` 与 `TitlesOfParts`（用到的字体、主题名、各页标题） |

pptm 的主部件内容类型是 `application/vnd.ms-powerpoint.presentation.macroEnabled.main+xml`，`bin` 的 Default 内容类型是 `application/vnd.ms-office.vbaProject`，presentation.xml.rels 里有 `vbaProject` 关系。

坐标与尺寸单位都是 EMU。模块导出 `EMU_PER_INCH = 914400`、`EMU_PER_CM = 360000`、`EMU_PER_PT = 12700` 三个换算常量。默认幻灯片尺寸是 16:9 宽屏 12192000 × 6858000；母版和版式的占位符位置会按实际尺寸等比缩放。

### API

```python
from fmtkit.ooxml.pptx import PptxBuilder, make_pptx, make_pptm, EMU_PER_CM
```

#### `PptxBuilder(*, dt=None, slide_size=(12192000, 6858000), ea_font="Microsoft YaHei", latin_minor="Calibri", latin_major="Calibri Light", theme_name="Office Theme", marker=True, lang="en-US", footer_date=None)`

- `dt`：core.xml 的 created/modified 与 zip 条目时间。
- `slide_size`：幻灯片尺寸 (cx, cy)。4:3 用 `(9144000, 6858000)`。
- `ea_font`：东亚字体，写进主题 fontScheme 的 `a:ea`，也写进每个含中文的 run 的 `<a:ea typeface=...>`。
- `marker`：为 True 时，如果幻灯片文字里没有 `TEST SAMPLE - FICTIONAL DATA`，就在第 1 张幻灯片底部加一个 10 磅的文本框（形状名 `fmtkit-marker`），内容为 `TEST_MARKER_LINE`。core.xml 的 description 为空时也会写入 `TEST_MARKER_LINE`。
- `lang`：不含中文的 run 的 `lang`。含中文的 run 自动写 `lang="zh-CN" altLang="en-US"`。
- `footer_date`：页脚日期占位符（`datetimeFigureOut` 字段，母版 / 版式 / 备注母版）里缓存的日期文字。`None`（默认）写 `2024/5/20`，与旧版逐字节相同；`True` 取 `dt`（没给时为 DEFAULT_DT）；`datetime` / `date` 取其年月日，写成 `年/月/日`（月日不补零）；`str` 原样写入。

#### `b.slide(title="", body=None, *, bullets=None, table=None, table_merges=None, table_pos=None, col_widths=None, image=None, image_pos=None, image_descr="", notes=None, hidden=False, layout="content") -> PptxSlide`

- `layout`：`"title"`（Title Slide：标题写进 ctrTitle，body 写进 subTitle）、`"content"`（Title and Content：title + idx=1 正文）、`"title_only"`、`"blank"`。blank 版式不能带 title，title_only 和 blank 不能带 body，否则抛 ValueError；这类内容请改用 `text_box()`。
- `body`：段落列表，每项可以是以下三种之一：
  - `"文字"`：0 级段落；
  - `(级别, "文字")`：级别 0..8，写成 `a:pPr lvl`；
  - `{"text":..., "level":..., "bold":True}`。

  文字里的 `\n` 写成 `a:br` 软换行。
- `bullets`：True 时为每段显式写 `a:buFont` + `a:buChar`（各级字符依次为 • – • – » …），False 时写 `a:buNone`。默认 content 版式为 True，title 版式为 False。
- `table`：二维列表，写成 `p:graphicFrame` + `a:tbl`。`tblGrid/gridCol` 的数量等于最大列数，短行会补空单元格；`None` 视为空。
- `table_merges=[(行, 列, 跨行, 跨列), ...]`（0 起）：起始格写 `gridSpan` / `rowSpan`，被覆盖的格写 `hMerge="1"` / `vMerge="1"`。被覆盖的格必须为空；合并区域越界或互相重叠会抛 ValueError。
- `image`：png/jpeg/gif/bmp/tiff 字节，写成 `p:pic` + `a:blip r:embed`。`image_pos=(x, y, w, h)`；不给时按图片原比例居中放进正文区域。`image_descr` 是替代文字，写入 `cNvPr descr`，也计入 texts。
- `notes`：字符串（按 `\n` 分段）或段落列表，会生成 notesSlide。
- `hidden=True`：写 `show="0"`。

#### 其他方法

- `b.text_box(slide, text, x, y, w, h, *, size=None, bold=False, name=None)`：加普通文本框（`cNvSpPr txBox="1"`）。`slide` 可以是 PptxSlide 或 0 起序号，`size` 单位是磅（1..4000）。
- `b.table(slide, rows, *, merges=None, pos=None, col_widths=None, first_row=True, band_row=True, row_height=370840)`：同一页可以加多个表格。
- `b.picture(slide, data, *, pos=None, descr="", name=None)`：同一页可以加多张图片。
- `b.properties(title=, subject=, creator=, keywords=, description=, last_modified_by=, category=, content_status=, company=, manager=, revision=, created=, modified=)`：只改传入的字段。company 和 manager 写进 app.xml，其余写进 core.xml。

#### `b.build(macro=False, *, path=None, vba_code=None) -> Artifact`

- `ext`：`"pptx"` 或 `"pptm"`。
- `texts`：文件里每个非空的 `a:t`，包括标题、正文、文本框、表格单元格（被合并覆盖的格不计）、自动加的标记，以及图片替代文字和全部备注段落，最后是非空的属性值。
- `meta`：
  - `slides`：每页的 number / title / hidden / layout / texts / notes / has_table / has_image；
  - `hidden_slides`：隐藏页页码；
  - `hidden_texts`：隐藏页上的文字；
  - `notes_texts`：全部备注文字；
  - `property_texts`：属性字段 → 值；
  - `text_locations`：`[(文字, 位置)]`，位置形如 `slide3`、`slide5(hidden)`、`slide2/notes`、`docProps/core.xml:creator`；
  - `macro`；
  - `vba_real`：vbaProject.bin 是否为真实 CFB；
  - `marker_added`；
  - `parts`：部件名列表。

#### `make_pptx(slides, *, macro=False, properties=None, path=None, dt=None, vba_code=None, **builder_kwargs)` / `make_pptm(slides, **kw)`

`slides` 是字典列表，键与 `slide()` 的参数相同。另外可以带：

- `"text_boxes": [(text, x, y, w, h), ...]`
- `"pictures": [(bytes, (x, y, w, h), descr), ...]`

### 示例

```python
from fmtkit.ooxml.pptx import PptxBuilder, make_pptx, EMU_PER_CM
from fmtkit.manifest import planted

b = PptxBuilder()
b.slide(title="澜川商业银行股份有限公司 运维汇报", body=["信息中心"], layout="title", notes="开场白")
b.slide(title="巡检要点", body=["每日巡检", (1, "证书有效期"), (2, "portal.example.com")])
b.slide(title="资产清单", table=[["主机", "地址"], ["web-01", "192.0.2.10"], ["合计 1 台", None]],
        table_merges=[(2, 0, 1, 2)])
b.slide(title="拓扑", layout="title_only", image=png_bytes, image_descr="拓扑示意图")
s = b.slide(title="附录（内部）", body=["初始口令：Hid@1234#Ops"], hidden=True, notes="勿投影")
b.text_box(s, "仅限内部", 20 * EMU_PER_CM, 17 * EMU_PER_CM, 10 * EMU_PER_CM, EMU_PER_CM, size=12)
b.properties(title="运维汇报", creator="王小明", company="澜川商业银行股份有限公司")
art = b.build()                         # .pptx
art_m = b.build(macro=True)             # .pptm
mb.add("ops/report.pptx", art, format="pptx", title="运维汇报",
       features=["HIDDEN_SLIDE", "SPEAKER_NOTES", "TABLE", "MERGED_CELLS", "EMBEDDED_IMAGE", "DOC_PROPERTIES"],
       risks=["HIDDEN_CONTENT", "PASSWORD"],
       planted=[planted("PASSWORD", "Hid@1234#Ops", location="隐藏幻灯片", entity="PASSWORD")])

art2 = make_pptx([{"title": "封面", "layout": "title", "body": ["副标题"]},
                  {"title": "要点", "body": ["a", (1, "b")], "notes": "备注", "hidden": True}],
                 properties={"creator": "李四"})
```

### 与附录 B 的对应

| 附录 B 条目 | 本模块 |
|---|---|
| `pptx` PowerPoint 演示 | `PptxBuilder.build()` / `make_pptx()` |
| `pptm` PowerPoint 宏演示 | `build(macro=True)` / `make_pptm()` |
| `ooxml_encrypted`（pptx_encrypted） | 本模块不做加密。把 `build()` 的字节交给 OOXML 加密封装（ECMA-376 Agile 加密，由其他模块负责）即可 |
| `ppt`（97-2003 二进制）、`dps`（WPS 演示） | 不支持。PowerPoint 二进制格式需要另写 CFB 记录流写入器 |

### 已知限制、部分支持与不支持

- **不支持**的元素：动画（timing）、切换（transition）、SmartArt、图表、音视频、OLE 嵌入、批注（comments / commentAuthors）、超链接、讲义母版（handoutMaster）、自定义放映、分节（p14:sectionLst）、缩略图（docProps/thumbnail.jpeg）。这些都不是 PowerPoint 打开文件的必需部件。需要的话可以按同样的方式扩展。
- **只有一个母版**，版式固定为 4 种。其中 Two Content、Section Header 等版式没有实现。
- **文字格式只支持段落级别、项目符号、加粗与字号**，不支持颜色、字体单独设置、对齐、行距和编号列表（buAutoNum）。
- **表格只用内置样式 GUID**：单元格边框和底色由 PowerPoint 内置样式渲染，没有逐格写 tcPr。LibreOffice 按它自己的近似样式显示。
- **app.xml 的 Words、Paragraphs 是近似计数**：英文按单词、中文按字计算，与 PowerPoint 自己的算法不同。PowerPoint 打开不会校验，保存时会重算。
- **HeadingPairs 用英文标签**（Fonts Used / Theme / Slide Titles）。中文版 PowerPoint 自己保存时会写“已用的字体 / 主题 / 幻灯片标题”，读取时两者都接受。
- **vbaProject.bin 取决于 fmtkit.vba**：fmtkit.vba 可用时是真实的 VBA 工程（LibreOffice 能读出模块源码）；不可用时回退为占位字节，PowerPoint 会提示宏工程损坏。PowerPoint 只认带数字签名的宏或受信任位置，所以默认会显示“已禁用宏”的安全栏，这是正常现象。

### 验证方法（`python3 -m fmtkit._selftest.pptx_check`）

验证脚本自写了一个读取器（zipfile + ElementTree，不复用写入器代码），检查以下内容：

- **内容类型与关系**：内容类型覆盖所有部件；全部关系目标都存在；所有 `r:id` / `r:embed` 都能解析；没有孤立部件。
- **ID 范围**：母版 id ≥ 2147483648；版式 id 唯一，且与母版 id 不重复；幻灯片 id 在 256..2147483647。
- **部件间关系**：每张幻灯片都有到版式的关系；版式→母版→主题；备注页与幻灯片双向关联；备注页→备注母版→主题。
- **主题与版式**：主题有 12 色、ea 字体、fmtScheme 各 3 项；版式名称和占位符类型齐全。
- **表格**：gridCol 数量与每行 tc 数量一致；合并标记一致。
- **字号**：`sz` 在 ST_TextFontSize 范围内。
- **app.xml**：Slides、Notes、HiddenSlides 计数正确；HeadingPairs 与 TitlesOfParts 一致。
- **元素顺序**：按 ECMA-376 xsd:sequence 检查约 60 种元素的子元素顺序。
- **文字**：`Artifact.texts` 都能在文件里找到；planted 值都能找到。

之后脚本还会做三件事：

- 用 LibreOffice 把 pptx 和 pptm 转成 PDF，再用 pdftotext 核对可见页的全部中文标题、正文和表格文字；隐藏页默认不导出，属于正常。
- 转成 ODP，从 content.xml 核对 `presentation:notes` 里的备注、`presentation:visibility="hidden"`、表格和图片；对 pptm，还核对 LibreOffice 从 vbaProject.bin 读出的 VBA 模块源码。
- 用同一个种子生成两次，比较字节是否一致。
