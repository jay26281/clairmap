## fmtkit.ooxml.docx：Word 文档（docx / docm）

> 约定对齐说明（本次合并后补充）：本文档写于对齐 testdata/README.md 之前。测试标记、manifest 字段、特征 / 风险 / 实体代码以 `testdata/tools/README.md` 第 2 节和 `fmtkit/conventions.py` 为准；文中 `ManifestBuilder`、大写旧代码（如 `PASSWORD`、`ARCHIVE`）、`password=` / `title=` / `notes=` 等写法仍可用，由兼容层 `ManifestBuilder` 自动映射成新代码，新脚本请用 `Manifest` 与小写代码。注意：加密文件的口令不再写进 manifest，必须作为 credential 埋设在语料的另一个文件里（validate 用全部 credential 值作候选口令）。

只用标准库，按 ECMA-376 WordprocessingML（第 1 部分第 17 章）与中文版 Word 2016+ 的实际输出写出 `.docx` / `.docm`。
输出是确定的：所有时间取 `dt`（默认 `DEFAULT_DT`），zip 条目顺序、时间、属性固定，没有随机量；同样的输入两次生成，字节完全一致。

对应附录 B：`docx`（Word 文档）、`docm`（Word 宏文档）。`build()` 的字节也可以作为附录 B `wps`（WPS 文字，真实格式 docx）的内容另存为 `.wps`；加密 OOXML（`ooxml_encrypted`）不在本模块，需要时把本模块的输出交给加密模块处理。

### 生成的包结构

| 部件 | 说明 |
|---|---|
| `[Content_Types].xml` | Default：rels、xml、用到的图片扩展名（png/jpeg/gif/bmp）、docm 时 `bin → application/vnd.ms-office.vbaProject`；其余部件全部 Override |
| `_rels/.rels` | officeDocument、core-properties、extended-properties，有自定义属性时加 custom-properties |
| `word/document.xml` | 主部件。docx 内容类型 `application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml`；docm 为 `application/vnd.ms-word.document.macroEnabled.main+xml`。末尾 `w:sectPr`：A4（横向可选）、页边距 上下 1440 / 左右 1800 twip、页眉页脚引用、`w:titlePg`（有首页页眉页脚时）、`w:docGrid` |
| `word/styles.xml` | `docDefaults`（西文 Times New Roman、东亚 宋体、五号、`w:lang eastAsia="zh-CN"`）；段落样式 Normal、Title、Subtitle、Heading1~Heading6（内置名 `heading 1`…，带 `outlineLvl`，东亚字体 Microsoft YaHei）、ListParagraph、Caption、Quote、CommentText、Header、Footer；字符样式 DefaultParagraphFont、Hyperlink、CommentReference、Strong；表格样式 TableNormal、TableGrid；编号样式 NoList |
| `word/settings.xml` | zoom、`w:attachedTemplate r:id`（设置了远程模板时）、`w:trackRevisions`（可选）、defaultTabStop、`w:evenAndOddHeaders`（有偶数页页眉页脚时）、characterSpacingControl、`compat/compatSetting compatibilityMode=15`、themeFontLang |
| `word/_rels/settings.xml.rels` | 远程模板：`Type=".../relationships/attachedTemplate"`、`TargetMode="External"` |
| `word/fontTable.xml` | 实际用到的字体；宋体 / Microsoft YaHei / 黑体 / 楷体 / 仿宋 / Times New Roman / Calibri / Arial / Consolas 等带 altName、panose1、charset |
| `word/webSettings.xml` | optimizeForBrowser、allowPNG |
| `word/comments.xml` | 有批注时；每条 `w:comment` 带 `w:author`、`w:date`、`w:initials`，首段带 `w:annotationRef` |
| `word/numbering.xml` | 有列表时；abstractNum 0 为项目符号（• ◦ ▪），1 为编号（`%1.` / `%2)` / `%3.`）；每次 `bullets()`/`numbered()` 调用生成一个新的 `w:num`，编号列表带 `startOverride` 从 1 重新开始 |
| `word/headerN.xml`、`word/footerN.xml` | 页眉页脚（default / first / even） |
| `word/media/imageN.*` | 图片；相同字节只存一份；各部件各自建立 image 关系 |
| `word/vbaProject.bin` | 仅 docm；由 `_opc.vba_project_bin("word", module_code)` 生成（`fmtkit.vba` 可用时是真实 CFB 工程，否则为占位字节，`meta["vba_is_real"]` 标明）。document.xml.rels 中关系类型 `http://schemas.microsoft.com/office/2006/relationships/vbaProject` |
| `docProps/core.xml`、`docProps/app.xml` | 标题、主题、作者、关键词、备注、最后修改人、修订号、类别、状态、创建/修改时间；app.xml 有 Template、TotalTime、Pages、Words、Characters、Lines、Paragraphs、Company、Manager |
| `docProps/custom.xml` | 有自定义属性时（lpwstr / i4 / r8 / bool / filetime） |

单位：段落与表格用 twip（1/20 磅），图片用 EMU（`EMU_PER_CM = 360000`）。

### API

```python
from fmtkit.ooxml import docx as D
# 或 from fmtkit.ooxml.docx import DocxBuilder, make_docx, DocxRun, DocxIns, DocxDel, DocxLink, DocxComment, DocxImage, DocxField
```

模块内另有短别名 `D.Run`、`D.Ins`、`D.Del`、`D.Link`、`D.Comment`、`D.Image`、`D.Field`（不在 `__all__` 中，避免与 xlsx/pptx 同名对象冲突，请通过模块访问）。

#### `DocxBuilder(*, dt=None, author="示例用户", east_asia_font="宋体", latin_font="Times New Roman", heading_east_asia_font="Microsoft YaHei", font_size=10.5, landscape=False, track_revisions=False)`

- `dt`：默认时间（属性、批注、修订、zip 条目时间）。
- `author`：core.xml `dc:creator` 以及批注 / 修订作者的默认值。
- `east_asia_font` / `latin_font`：正文 docDefaults 的东亚 / 西文字体；`heading_east_asia_font`：Title、Subtitle、Heading1~6 的东亚字体。
- `font_size`：正文字号（磅），10.5 为五号。
- `landscape`：A4 横向。`track_revisions`：settings.xml 写 `w:trackRevisions`（打开即处于修订模式）。

所有追加方法都返回构建器本身，可链式调用；同一构建器可多次 `build()`（例如先出 docx 再出 docm）。

**段落类**

- `b.paragraph(content="", *, style=None, align=None, bold=None, italic=None, underline=None, strike=None, color=None, size=None, font=None, east_asia_font=None, hidden=None, highlight=None, comment=None, keep_next=False, page_break_before=False, indent_first_chars=None)`
  - `content`：`str`，或由 `str` / `DocxRun` / `DocxIns` / `DocxDel` / `DocxLink` / `DocxComment` / `DocxImage` / `DocxField` 组成的列表。文字里的 `\n` 写成 `w:br`，`\t` 写成 `w:tab`。
  - `style`：段落样式 id（见上表）。`align`：`left` / `center` / `right` / `both` / `distribute`。
  - `bold` … `highlight`：段内所有 run 的默认格式，run 自己的设置优先。
  - `hidden=True`：整段文字加 `w:vanish`（段落标记不隐藏，见“已知限制”）。
  - `comment`：批注整段，`"批注正文"` 或 `{"text":..., "author":..., "initials":..., "dt":...}`。
  - `indent_first_chars=2`：首行缩进 2 字符（`w:firstLineChars="200"`）。
- `b.heading(content, level=1, **kw)`：level 0 → Title，1~6 → Heading1~6（默认 keep_next）。`b.title(content)`、`b.subtitle(content)` 为快捷方式。
- `b.insertion(content, *, author=None, dt=None, **kw)` / `b.deletion(...)`：整段修订——段内文字放进 `w:ins` / `w:del`（删除文字写成 `w:delText`），段落标记 `w:pPr/w:rPr` 里也写 `w:ins` / `w:del`。
- `b.bullets(items, *, numbered=False)`、`b.numbered(items)`：列表，每项是段落内容或 `(内容, 级别)`，级别 0~2。
- `b.hyperlink(text, url, *, prefix=None, suffix=None, tooltip=None, **kw)`：追加一个含超链接的段落。
- `b.image(data, *, width_cm=None, height_cm=None, descr=None, name=None, align="center", caption=None)`：只含图片的段落，`caption` 生成下方 Caption 样式题注。
- `b.page_break()`：分页符（`w:br w:type="page"`）。

**表格**

`b.table(rows, *, merges=(), header=True, col_widths_cm=None, style="TableGrid", align=None, borders=True)`

- `rows`：二维列表；单元格可以是 `str`（`\n` 分成多段）、数字、`None`、`DocxRun` 或段内元素列表（可含图片、链接、修订、批注）。短行自动补空单元格。
- `merges`：`[(首行, 首列, 末行, 末列), ...]`，0 起、含两端，逻辑网格坐标（同 Excel 区域）。横向写 `w:gridSpan`，纵向写 `w:vMerge w:val="restart"` + 后续行 `<w:vMerge/>`；跨行跨列的区域两者同时写。区域只取左上角单元格内容，其余被覆盖单元格的值被忽略。区域越界或重叠抛 `ValueError`。
- `header=True`：首行 `w:tblHeader`（跨页重复标题行）、加粗、灰底 D9D9D9。
- `col_widths_cm`：各列宽（厘米），默认平分版心；`tblLayout` 固定。`borders=True` 时在 tblPr 里直接写单线边框（不依赖样式）。
- 相邻两张表之间自动插入空段（否则 Word 会把它们并成一张表）；文档以表格结尾时自动补一个空段。

**页眉页脚、属性、模板**

- `b.header(content, kind="default")`、`b.footer(content, kind="default", *, page_number=False)`：`kind` 为 `default` / `first`（自动写 `w:titlePg`）/ `even`（自动写 `w:evenAndOddHeaders`）。`content` 为 `str`（`\n` 分段）或段内元素列表（可含图片、链接、修订；不能含批注）。`page_number=True` 在末段追加“ 第 {PAGE} 页”（`w:fldSimple w:instr=" PAGE "`）。
- `b.properties(*, title, subject, author, keywords, description, last_modified_by, category, content_status, company, manager, revision, created, modified, template, total_time, custom)`：可多次调用。`created`/`modified` 默认 `dt`；`last_modified_by` 默认同 `author`；`template` 默认取远程模板 URL 的文件名，否则 `Normal.dotm`；`custom` 为 `{名称: 值}`，值可为 str/int/float/bool/datetime。
- `b.attached_template(url)`：远程模板引用，如 `"https://templates.example.com/corp/report.dotm"`。

**生成**

`b.build(macro=False, *, path=None, ensure_marker=True, vba_module_code=None) -> Artifact`

- `macro=True` 输出 docm（主部件内容类型、`word/vbaProject.bin` 及其关系）。`vba_module_code` 传给 `fmtkit.vba` 作为标准模块 Module1 的源码。
- `ensure_marker=True`：正文、表格、页眉里都没有 `TEST SAMPLE - FICTIONAL DATA` 且页脚文字里也没有时，在默认页脚末尾追加一段 `TEST_MARKER_LINE`（没有默认页脚就新建一个）。
- 返回的 `Artifact`：
  - `data`：文件字节；`ext`：`"docx"` / `"docm"`。
  - `texts`：文件里能抽取到的全部文字——正文每段一条（含插入文字与隐藏文字，不含删除文字）、表格每个单元格一条、页眉页脚每段、批注正文、每段被删除文字（单独一条）、超链接 URL 与 tooltip、图片替代文字、远程模板 URL、core/app 属性值、自定义属性名与值、docm 的 VBA 模块源码（`fmtkit.vba` 可用时）。不可见的 XML 控制字符会被过滤，与文件内容一致。
  - `meta`：`labeled_texts`（`[(类别, 文字)]`，类别如 body / table / header / footer / comment / deleted / hyperlink / image_alt / attached_template / property:company / custom_property / vba_source）、`comments`（id、author、initials、date、text、anchor 锚定文字）、`revisions`（type ins/del、id、author、date、text、part）、`deleted_texts`、`inserted_texts`、`hidden_texts`、`hyperlinks`（text、url）、`images`（media、ext、像素、EMU 尺寸、descr）、`headers` / `footers`、`attached_template`、`properties`、`custom_properties`、`parts`（全部部件名）、`macro`、`vba_is_real`（仅 docm）。

**段内元素（dataclass）**

| 类 | 作用 |
|---|---|
| `DocxRun(text, bold=None, italic=None, underline=None, strike=None, hidden=None, color=None, size=None, font=None, east_asia_font=None, highlight=None, vert_align=None, style=None)` | 带格式文字。`underline` 为 True 或 Word 下划线类型（"double"、"wave"…）；`color` 6 位十六进制；`size` 磅；`font` 写 ascii/hAnsi/cs，`east_asia_font` 写 eastAsia；`hidden` → `w:vanish`；`highlight` 如 "yellow"；`vert_align` superscript/subscript |
| `DocxIns(content, author=None, dt=None)` | 插入修订 `w:ins`（内容可为文字 / DocxRun / DocxImage） |
| `DocxDel(content, author=None, dt=None)` | 删除修订 `w:del`，文字写成 `w:delText` |
| `DocxLink(content, url, tooltip=None)` | 外部超链接，关系 `TargetMode="External"`，默认套 Hyperlink 字符样式。UNC 路径按 Word 的存法写 `"file:///\\\\fs01.corp.example\\share\\a.xlsx"`；直接传 `"\\\\server\\share\\x"` 会自动补成 `file:///\\server\\...` |
| `DocxComment(content, text, author=None, initials=None, dt=None)` | 把 `content` 用 `commentRangeStart`/`commentRangeEnd` 包住，并紧跟带 CommentReference 样式的 `w:commentReference` run。`text` 中 `\n` 分段 |
| `DocxImage(data, width_cm=None, height_cm=None, name=None, descr=None)` | inline drawing（`wp:inline` + `pic:pic`）。只给宽或高时按像素比例算另一边；都不给时按 96 dpi，且不超过版心宽度 |
| `DocxField(instr, result="")` | 简单域 `w:fldSimple`，如 `DocxField("PAGE", "1")` |

批注与修订共用一个 id 计数器，所有 `w:id` 在文档内唯一；`w:date` 按 Word 的实际习惯写成“本地时间 + Z”（naive 时间直接格式化），带时区的时间换算为 UTC。core.xml 的时间则按 W3CDTF 换算到 UTC（naive 按 +08:00）。

#### `make_docx(*, blocks=(), header=None, footer=None, footer_page_number=False, title=None, author=None, last_modified_by=None, company=None, subject=None, keywords=None, description=None, manager=None, category=None, custom_properties=None, created=None, modified=None, attached_template=None, macro=False, dt=None, path=None, ensure_marker=True, **builder_kw) -> Artifact`

一次调用生成文档。`blocks` 的每一项：

| 写法 | 含义 |
|---|---|
| `"文字"` / `DocxRun` / 段内元素列表 | 普通段落 |
| `{"heading": 内容, "level": 1}` | 标题（level 0 = Title） |
| `{"p": 内容, **paragraph 关键字}` | 段落，如 `{"p": "…", "hidden": True}`、`{"p": "…", "comment": "批注"}` |
| `{"table": rows, "merges": [...], "header": True, "col_widths_cm": [...]}` | 表格 |
| `{"image": bytes, "width_cm": 8, "descr": "…", "caption": "…"}` | 图片段落 |
| `{"bullets": [...]}` / `{"numbered": [...]}` | 列表 |
| `{"link": 文字, "url": 地址, "prefix": "详见："}` | 超链接段落 |
| `{"ins": 内容, "author": …}` / `{"del": 内容, "author": …}` | 整段修订 |
| `{"page_break": True}` | 分页 |

`builder_kw` 传给 `DocxBuilder`（如 `landscape=True`、`track_revisions=True`、`east_asia_font="仿宋"`）。

### 完整示例：生成一个 docx 并写入一条 manifest 记录

```python
import random
from fmtkit.ooxml import docx as D
from fmtkit.manifest import ManifestBuilder, planted
from fmtkit.common import TEST_MARKER_LINE

rng = random.Random(20240520)
pwd = "Adm1n@Fake%04d" % rng.randrange(10000)        # 埋设值：批注里的口令
psk = "PSK-Fake-" + "".join(rng.choice("ABCDEFGHJKMNPQRSTUVWXYZ23456789") for _ in range(10))
old = "Old#Pass2023"                                  # 埋设值：删除修订里的旧口令
tpl = "https://templates.example.com/corp/report.dotm"
unc = "file:///\\\\fs01.corp.example\\share\\运维\\交接清单.xlsx"

b = D.DocxBuilder(author="张伟")
b.title("核心网络运维交接说明")
b.heading("一、概述", 1)
b.paragraph(["本文档为", D.Run("内部资料", bold=True, color="C00000"), "，请勿外传。"], indent_first_chars=2)
b.paragraph(["原值班口令", D.Del(old, author="李娜"), D.Ins("已作废", author="李娜"), "。"])
b.paragraph(["VPN 预共享密钥：", D.Run(psk, hidden=True)])
b.paragraph(["核心设备：", D.Comment("核心交换机 CORE-SW01", "管理口令 " + pwd, author="李娜")])
b.table([["区域", "设备", "管理地址"],
         ["数据中心 A", "核心交换机", "10.20.0.1"],
         ["", "汇聚交换机", "10.20.0.2"],
         ["合计：2 台", "", ""]],
        merges=[(1, 0, 2, 0), (3, 0, 3, 2)])           # 纵向合并 + 横向合并
b.image(png_bytes, width_cm=6, descr="拓扑示意图")      # png_bytes / jpeg_bytes 为任意 PNG/JPEG 字节
b.hyperlink("共享盘交接清单", unc, prefix="UNC 共享：")
b.header("澜川商业银行股份有限公司 内部资料")
b.footer(TEST_MARKER_LINE, page_number=True)
b.properties(title="核心网络运维交接说明", author="张伟", last_modified_by="李娜",
             company="澜川商业银行股份有限公司", custom={"密级": "内部"})
b.attached_template(tpl)
art = b.build()                     # docx；b.build(macro=True) 得到 docm

for v in (pwd, psk, old, tpl, unc):  # 埋设值一定出现在 texts 里
    assert any(v in t for t in art.texts)

mb = ManifestBuilder("/path/to/corpus/it_ops", industry="it_ops")
mb.add("docs/网络运维交接说明.docx", art, format="docx", title="核心网络运维交接说明",
       features=["TABLE", "MERGED_CELLS", "COMMENT", "REVISION", "HIDDEN_TEXT", "HEADER_FOOTER",
                 "DOC_PROPERTIES", "EMBEDDED_IMAGE", "HYPERLINK", "UNC_PATH", "EXTERNAL_REF"],
       risks=["PASSWORD", "HIDDEN_CONTENT", "VPN_CONFIG", "EXTERNAL_LINK", "INTERNAL_TOPOLOGY"],
       planted=[planted("PASSWORD", pwd, location="批注", entity="PASSWORD"),
                planted("VPN_CONFIG", psk, location="隐藏文字", entity="KEY"),
                planted("PASSWORD", old, location="删除修订", entity="PASSWORD"),
                planted("EXTERNAL_LINK", tpl, location="settings.xml attachedTemplate", entity="URL"),
                planted("INTERNAL_TOPOLOGY", unc, location="超链接", entity="FILE_PATH")])
mb.write()
```

用 `make_docx` 的简短写法：

```python
art = D.make_docx(
    blocks=[{"heading": "会议纪要", "level": 0}, "参会人：张伟、李娜",
            {"table": [["事项", "负责人"], ["上线", "王强"]]},
            {"p": "临时口令 Tmp@Fake01", "hidden": True}],
    title="会议纪要", author="张伟", company="澜川商业银行股份有限公司",
    footer=TEST_MARKER_LINE, attached_template="https://templates.example.com/m.dotm", macro=True)
art.save("/path/to/会议纪要.docm")
```

自测里有纯标准库的最小 PNG / baseline JPEG 生成器，可直接复用：`from fmtkit._selftest.docx import tiny_png, tiny_jpeg`。

### 验证情况（云端 Linux）

`python3 -m fmtkit._selftest.docx_check` 做了：

1. 独立结构检查（zipfile + xml.etree，不复用写入器代码）：每个部件良好格式；`[Content_Types].xml` 覆盖所有部件且没有悬空 Override；所有内部关系目标存在；每个 `r:id` / `r:embed` 能在本部件关系里解析；批注 id 在 comments.xml / commentRangeStart / commentRangeEnd / commentReference 四处一致；修订都带作者与日期、`w:delText` 只在 `w:del` 内；表格每行网格数等于 gridCol 数、`vMerge` continue 上方有起点；docPr id 唯一；图片字节与扩展名一致；docm 主部件内容类型与 vbaProject 关系。
2. 自写文本抽取后核对：全部 planted 值、全部 `Artifact.texts` 都能在文件里找到。
3. LibreOffice 24.2：docx 与 docm 都能转 PDF，pdftotext 抽出中文标题、正文、表格各单元格、页眉页脚、超链接文字；pdfimages 统计到 2 张图（PNG + JPEG）；转 odt 后确认批注 2 条、修订（insertion / deletion）、2 个外部链接（含 UNC）、合并单元格（`number-rows-spanned=2`、`number-columns-spanned=4`）、隐藏文字（`text:display="none"`）、编号列表都被识别；docm 的 VBA 工程被 LibreOffice 导入为 Basic 模块 `VBAProject/Module1`。
4. 确定性：同一种子生成两次，字节完全一致。
5. 边界用例：空文档、`make_docx` 全部块类型（含特殊字符 `& < > "` 与控制字符、横向、修订模式、相邻表格、以表格结尾）、首页 / 偶数页页眉页脚、页眉图片、页眉放批注抛 ValueError。

### 已知限制 / 部分支持

- **未在 Microsoft Word 中实测**（云端与用户机器都没有 Office）。实现按规范的元素顺序（CT_PPr、CT_RPr、CT_TcPr、CT_TblPr、CT_Settings、CT_Style 等 sequence）编写，LibreOffice 能正确打开，但 Word 的校验更严格；建议有条件时在 Word 中打开复核一次（尤其 docm）。
- 不生成 `word/theme/theme1.xml`：Word 打开没有主题部件的文档不会报错，字体全部用显式字体名而非主题字体。
- docm 不生成 `word/vbaData.xml` 与 `vbaProject.bin.rels`（非必需）。`fmtkit.vba` 不可用时 vbaProject.bin 只是占位字节，Word 会提示宏工程损坏；`meta["vba_is_real"]` 标明。
- 整段隐藏（`hidden=True`）只隐藏文字，不隐藏段落标记：隐藏的段落标记会让本段与下一段合并显示，LibreOffice 中会导致下一段（例如标题）样式丢失；代价是显示时留一个空段。
- 只有一个节（section）；不支持分节符、多栏、不同节不同页眉。
- 不支持：脚注 / 尾注、批注回复（commentsExtended / commentsIds）、格式修订（rPrChange）与移动修订、书签与文档内部链接、目录 / 复杂域（只支持 `w:fldSimple`）、浮动图片（anchor）、文本框、形状、SmartArt、图表、OLE 嵌入对象、嵌套表格、内容控件、文档保护与加密。
- 页眉页脚内不能放批注（Word 本身也不支持），会抛 `ValueError`。
- app.xml 的 Words / Characters / Lines 是粗略估算，Pages 固定为 1；Word 打开后会自行重算。
- 批注 / 修订的 `w:date` 遵循 Word 的习惯写“本地时间 + Z”，不是严格的 UTC；如需严格 UTC，传带时区的 datetime。
