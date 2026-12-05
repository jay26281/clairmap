## fmtkit.ooxml.xlsx：Excel 工作簿（xlsx / xlsm / xltx / xltm）

> 约定对齐说明（本次合并后补充）：本文档写于对齐 testdata/README.md 之前。测试标记、manifest 字段、特征 / 风险 / 实体代码以 `testdata/tools/README.md` 第 2 节和 `fmtkit/conventions.py` 为准；文中 `ManifestBuilder`、大写旧代码（如 `PASSWORD`、`ARCHIVE`）、`password=` / `title=` / `notes=` 等写法仍可用，由兼容层 `ManifestBuilder` 自动映射成新代码，新脚本请用 `Manifest` 与小写代码。注意：加密文件的口令不再写进 manifest，必须作为 credential 埋设在语料的另一个文件里（validate 用全部 credential 值作候选口令）。

只用标准库，按 ECMA-376 SpreadsheetML（第 1 部分 §18）和 Excel 2016+ 实际输出的包结构写出工作簿。
输出是确定的：时间取 `dt`（默认 `DEFAULT_DT`），zip 条目顺序、样式索引、共享字符串索引都按首次出现顺序分配，没有随机量；同样的输入两次生成，字节完全一致。

### 生成的包结构

| 部件 | 说明 |
|---|---|
| `[Content_Types].xml` | Default：rels、xml，有批注时加 `vml`，xlsm 加 `bin`（`application/vnd.ms-office.vbaProject`）；其余部件都有 Override |
| `xl/workbook.xml` | `fileVersion`、`workbookPr`（xlsm 带 `codeName="ThisWorkbook"`）、`bookViews/workbookView`（`activeTab` 与 `firstSheet` 只会指向 visible 表）、`sheets`（`state="hidden"` / `"veryHidden"`）、`definedNames`、`calcPr` |
| `xl/worksheets/sheetN.xml` | 元素顺序严格按 CT_Worksheet：`sheetPr`（标签颜色；xlsm 带 `codeName="SheetN"`）→ `dimension` → `sheetViews`（激活表 `tabSelected="1"`，冻结窗格 `pane` + `selection`）→ `sheetFormatPr` → `cols` → `sheetData` → `mergeCells` → `hyperlinks` → `pageMargins` → `legacyDrawing` |
| `xl/sharedStrings.xml` | `count` = `t="s"` 单元格总数，`uniqueCount` = 不重复字符串数；需要时 `<t xml:space="preserve">` |
| `xl/styles.xml` | `numFmts`（自定义格式 id 从 164 起）、`fonts`（常规 / 加粗 / 超链接 / 斜体 / 红色加粗）、`fills`（none、gray125、表头浅蓝、黄色高亮）、`borders`、`cellStyleXfs`（Normal、Hyperlink）、`cellXfs`、`cellStyles`、`dxfs`、`tableStyles` |
| `xl/theme/theme1.xml` | 完整 Office 主题（clrScheme 12 色、fontScheme 含 Hans=等线、fmtScheme 各 3 项），`theme=False` 可省略 |
| `xl/commentsN.xml` | `authors` + `commentList`；正文与 Excel 一致为两段 run：加粗的“作者:”与换行后的内容 |
| `xl/drawings/vmlDrawingN.vml` | 旧式 VML：`o:shapelayout/o:idmap data=N`、`v:shapetype id="_x0000_t202"`、每条批注一个 `v:shape id="_x0000_s{1024N+k}"`，`x:ClientData ObjectType="Note"` 含 `x:Anchor`、`x:Row`、`x:Column`（0 起），常显批注加 `x:Visible`；纯 ASCII、CRLF，与 Excel 一样无 XML 声明 |
| `xl/worksheets/_rels/sheetN.xml.rels` | vmlDrawing、comments、外部超链接（`TargetMode="External"`） |
| `xl/vbaProject.bin` | 仅 xlsm / xltm；默认用 `fmtkit.vba.vba_project_bin(host="excel", excel_sheets=["Sheet1".."SheetN"])` 生成真正的 CFB 工程，文档模块 ThisWorkbook / SheetN 与 workbook / sheet 的 codeName 对应；`fmtkit.vba` 不可用时回退 `_opc.vba_project_bin("excel")` 占位 |
| `docProps/core.xml`、`docProps/app.xml`、`docProps/custom.xml` | app.xml 含 `HeadingPairs`（工作表 / 命名范围计数）与 `TitlesOfParts`（全部工作表名，含隐藏表；再加非隐藏、非内置的定义名称，工作表级写成 `'表名'!名称`）；custom.xml 仅在给了 `custom=` 时生成 |

主部件内容类型：xlsx `application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml`，
xlsm `application/vnd.ms-excel.sheet.macroEnabled.main+xml`，xltx `...spreadsheetml.template.main+xml`，xltm `application/vnd.ms-excel.template.macroEnabled.main+xml`。

### API

```python
from fmtkit.ooxml.xlsx import XlsxBuilder, XlsxCell, make_xlsx, sheet_ref
from fmtkit.ooxml.xlsx import Cell          # XlsxCell 的别名（不在 __all__ 里，避免与 docx/pptx 冲突）
```

#### `XlsxBuilder(dt=None, shared_strings=True, font_name="Calibri", heading_lang="zh", theme=True, marker=True)`

- `dt`：core 属性 created / modified 与 zip 条目时间（naive 按 +08:00）。
- `shared_strings=False`：所有字符串写成内联字符串 `t="inlineStr"`（仍写一个空的 sharedStrings.xml），可用来测试解析器对两种字符串存储的支持。
- `font_name`：默认字体（styles.xml 与主题 minor latin）。
- `heading_lang`：app.xml HeadingPairs 标签，`"zh"` 写“工作表 / 命名范围”（中文版 Excel），`"en"` 写 “Worksheets / Named Ranges”。
- `marker=True`：所有文本（单元格、批注、属性……）里都没有 `TEST SAMPLE - FICTIONAL DATA` 时，自动把它追加到 core 属性 keywords。建议仍在某个单元格里放 `TEST_MARKER_LINE`。

#### `b.add_sheet(name, rows=(), state="visible", *, col_widths=None, hidden_rows=(), hidden_cols=(), row_heights=None, merges=(), comments=None, hyperlinks=None, freeze=None, header=True, header_style="header", tab_color=None, comment_author=None, auto_width=True) -> XlsxSheet`

- `name`：≤ 31 字符，不含 `[ ] : * ? / \`，不以单引号开头 / 结尾，不叫 History，不区分大小写唯一；违反时抛 ValueError。
- `rows`：二维序列（可以是生成器），`rows[0]` 写在第 1 行；`None` 表示空单元格（不写）。值类型自动识别：

  | Python 值 | 写法 | texts 里的文字 |
  |---|---|---|
  | `str` | 共享字符串 `t="s"`（或内联） | 原文（控制字符已滤掉，CRLF→LF） |
  | `int` / `float` / `Decimal` | `<v>` 数字 | “常规”格式显示文本，与 `<v>` 不同时另加 `<v>` 原文 |
  | `int`，绝对值 ≥ 10^15 | 当作文本写（Excel 只有 15 位精度，否则显示为 1.23E+17 且丢位） | 原数字串 |
  | `bool` | `t="b"` | `TRUE` / `FALSE` |
  | `datetime.date` | 序列号 + 样式 `yyyy-mm-dd` | `2024-05-20` |
  | `datetime.datetime` | 带小数的序列号 + `yyyy-mm-dd hh:mm:ss`（tzinfo 被忽略，按墙上时间） | `2024-05-20 09:30:00` |
  | `datetime.time` | 0～1 的小数 + `hh:mm:ss` | `13:45:30` |
  | `XlsxCell(...)` | 见下 | |

  证件号、银行卡号、手机号、以 0 开头的编号请传 `str`。早于 1900-01-01 的日期写成 ISO 文本。NaN / Infinity 抛 ValueError。单元格文本超过 32767 字符抛 ValueError。
- `state`：`"visible"` / `"hidden"` / `"veryHidden"`。至少要有一个 visible 表；激活表必须 visible（否则 build 抛 ValueError）。
- `col_widths`：`{"A": 20, 3: 12}`（列字母或 1 起列号）或列表 `[20, 12, ...]`（从 A 列起，`None` 跳过）。单位是 Excel 字符宽度。
- `hidden_rows`：1 起的 Excel 行号；没有数据的行也会写出空的 `<row r=".." hidden="1"/>`。
- `hidden_cols`：列字母或 1 起列号，写成 `<col ... hidden="1"/>`，与列宽合并成不重叠的区间。
- `row_heights`：`{行号: 磅值}`。
- `merges`：`["A1:C1", "D2:D5"]`，重叠或单格抛 ValueError。被合并区覆盖的单元格建议留 `None`。
- `comments`：`{"B2": ("作者", "内容")}`，值也可以是 `"内容"`（作者取 `comment_author`，再缺省取文档 creator）、`(作者, 内容, True)`（常显）或 `{"author":..., "text":..., "visible":...}`。批注可以加在空单元格上。
- `hyperlinks`：`{"C5": "https://www.example.com/x"}` 或 `{"C5": (目标, 提示)}`。UNC 路径 `\\host\share` 按 Excel 的写法存为 `file:///\\host\share`。
- `freeze`：冻结窗格左上角单元格，`"A2"` 冻结首行，`"B2"` 冻结首行首列。
- `header=True`：第 1 行里没有显式样式的单元格用 `header_style`（默认 `"header"`：加粗 + 浅蓝底 + 细边框 + 居中；只要加粗可用 `"bold"`）。第 1 行不是表头时传 `header=False`。
- `tab_color`：`"FF0000"` 或 `"FFFF0000"`。
- `auto_width=True`：没有显式列宽的列按前 2000 行内容估算宽度（中日韩字符按 2 个字符宽），只在超过默认宽度时写 `<col>`，避免日期和长文本在 Excel / PDF 里显示成 `####`。

返回的 `XlsxSheet` 还可以继续修改：`append(row)`、`set("D7", 值)`、`merge("A1:C1")`、`comment("B2", "内容", author=None, visible=False)`、`hyperlink("C5", url, tooltip=None)`、`hide_rows(3, 5)`、`hide_cols("C", 5)`、`set_col_width("B", 20)`。也可用 `b.sheet("名称")` 取回。

#### `XlsxCell(value=None, style=None, num_fmt=None, formula=None, inline=False)`（别名 `Cell`）

- `style`：预设名，可用 `+` 组合或传列表：`normal`、`bold`、`italic`、`red`（红色加粗）、`link`（超链接字体 + Hyperlink 单元格样式）、`header`、`border`、`highlight`（黄底）、`wrap`、`center`、`date`（yyyy-mm-dd）、`datetime`（yyyy-mm-dd hh:mm:ss）、`time`（hh:mm:ss）、`integer`（0）、`decimal`（0.00）、`thousands`（#,##0.00）、`int_thousands`（#,##0）、`percent`（0.00%）、`text`（@）。例：`XlsxCell(日期, style="bold+date")`。完整表见 `XLSX_STYLE_PRESETS`。
- `num_fmt`：自定义数字格式代码，如 `'0.000'`、`'yyyy"年"m"月"d"日"'`，覆盖 style 里的数字格式。给日期值套非日期样式（如 `"bold"`）时会自动换成日期格式，字体等保留。
- `formula`：公式文本（前导 `=` 可有可无），写 `<f>`；`value` 是缓存结果（数字 / 字符串 `t="str"` / 布尔），为 None 时只写 `<f>`，并在 workbook 的 `calcPr` 加 `fullCalcOnLoad="1"` 让 Excel 打开时重算。texts 里会有 `=公式` 与缓存值。
- `inline=True`：这一格写内联字符串。

#### `b.define_name(name, ref, local_sheet=None, hidden=False, comment=None)`

- `ref`：引用或公式文本（不带 `=`），如 `"'台账'!$A$1:$C$10"`、`"0.13"`、`'"字符串常量"'`。可用 `sheet_ref("台账", "A1:C10")` 生成（自动给中文 / 带空格的表名加引号）。
- `local_sheet`：None 为全局名；给 0 起索引或表名时写 `localSheetId`（工作表级名称）。同一作用域内重名抛 ValueError；名称不能像单元格引用（如 `A1`）。
- `hidden=True` 写 `hidden="1"`；`comment` 写名称备注。
- 内置名 `_xlnm.Print_Area`、`_xlnm.Print_Titles` 等必须给 `local_sheet`。definedNames 按名称排序写出（与 Excel 一致）。

#### `b.properties(title="", subject="", creator="", keywords="", description="", last_modified_by="", category="", content_status="", company="", manager="", revision=1, created=None, modified=None, custom=None)`

core.xml / app.xml 属性；`last_modified_by` 缺省同 creator；`custom={"密级": "内部", "版本": 3, "已审核": True, "归档时间": datetime}` 写 docProps/custom.xml（lpwstr / i4 / r8 / bool / filetime）。

#### `b.set_active(sheet)`：打开时激活的表（0 起索引或名称），默认第一个 visible 表。

#### `b.build(macro=False, template=False, path=None, vba_bin=None, vba_module_code=None) -> Artifact`

- `macro=True` 生成 xlsm（`template=True` 时 xltm）；`vba_bin` 可传自备的 vbaProject.bin；`vba_module_code` 是 Module1 的 VBA 源码（缺省为 fmtkit.vba 的无害示例）。
- 返回 `Artifact`：`ext` 为 `xlsx` / `xlsm` / `xltx` / `xltm`；`texts`（去重、保序）含工作表名、全部字符串单元格、数字与日期的显示文本、公式、批注作者与内容、超链接目标与提示、定义名称及其引用、属性值、HeadingPairs 标签；`meta` 含 `sheets`（每表 name / state / rows / cols / cells / dimension / merges / comments / hidden_rows / hidden_cols / part）、`shared_strings`（count）、`unique_strings`、`cells`、`macro`、`vba_real`（vbaProject.bin 是否真实 CFB）、`content_type`、`defined_names`、`active_sheet`。

#### `make_xlsx(sheets, *, defined_names=(), properties=None, macro=False, template=False, active=None, dt=None, shared_strings=True, heading_lang="zh", font_name="Calibri", path=None, vba_bin=None, vba_module_code=None) -> Artifact`

一次调用版。`sheets` 每项是 `add_sheet` 的关键字参数字典（必须含 `"name"`）；`defined_names` 每项是 `(name, ref)`、`(name, ref, local_sheet)`、`(name, ref, local_sheet, hidden)` 或 `define_name` 的关键字字典；`properties` 是 `properties()` 的关键字字典（其中的 creator 会作为批注默认作者）。

#### 工具函数

`col_letter(28) -> "AB"`、`col_index("AB") -> 28`、`cell_ref(3, 2) -> "B3"`（`absolute=True` → `$B$3`）、`parse_cell_ref("$B$3") -> (3, 2)`、`quote_sheet_name("台账") -> "'台账'"`、`sheet_ref("台账", "A1:C3") -> "'台账'!$A$1:$C$3"`、`excel_serial(date|datetime|time) -> float`、`serial_to_datetime(45432.5)`。

### 示例

```python
import datetime as dt
from fmtkit.conventions import TEST_MARKER_LINE
from fmtkit.ooxml.xlsx import XlsxBuilder, XlsxCell, sheet_ref

b = XlsxBuilder()
rows = [["工号", "姓名", "入职日期", "在职", "月薪", "备注"]]
for i in range(1, 801):
    rows.append(["E%04d" % i, "员工%d" % i, dt.date(2020, 1, 1) + dt.timedelta(days=i), i % 5 != 0,
                 XlsxCell(8000 + i * 3.5, style="thousands"), ""])
rows[41][5] = "临时口令 Tmp#2024!x"          # 第 42 行，下面把它隐藏
rows.append([TEST_MARKER_LINE])
sh = b.add_sheet("花名册", rows, col_widths={"F": 30}, hidden_rows=[42], hidden_cols=["E"],
                 freeze="A2", comments={"B3": ("人事 王五", "试用期延长，见邮件")})
b.add_sheet("汇总", [[XlsxCell("人员汇总", style="header"), None, None],
                     ["在职人数", XlsxCell(640, formula="COUNTIF('花名册'!D2:D801,TRUE)"), None]],
            header=False, merges=["A1:C1"])
b.add_sheet("账号", [["系统", "账号", "口令"], ["OA", "admin", "Fake@Pass123"]], state="veryHidden")
b.define_name("花名册区域", sheet_ref("花名册", "A1:F801"))
b.define_name("口令单元格", sheet_ref("账号", "C2"), local_sheet="账号", hidden=True)
b.properties(title="员工花名册", creator="陈晓明", company="澜川商业银行股份有限公司", custom={"密级": "内部"})
b.build(path="out/roster.xlsx")
b.build(macro=True, path="out/roster.xlsm")
```

### 性能与体积

流式拼接字符串，单元格 XML 不经过 DOM。云端实测（Python 3.13）：5000 行 × 10 列（混合整数、中文字符串、日期、浮点、布尔、IP 等）约 0.3 秒、约 380 KB；50000 行 × 10 列约 2 秒、约 3.6 MB。每行约 75～80 字节（压缩后，与内容随机程度强相关），**单文件 2 MB 上限下这种 10 列表大约能放 2.5 万行**；列多或文本长时按比例减少，建议单表 ≤ 2 万行。重复字符串越多（共享字符串）文件越小。

### 与附录 B 的对应

| 附录 B 格式 | 生成方式 |
|---|---|
| xlsx（Excel 工作簿） | `build()` / `make_xlsx(...)` |
| xlsm（Excel 宏工作簿） | `build(macro=True)` / `make_xlsx(..., macro=True)` |
| ooxml_encrypted（加密 xlsx） | 不在本模块；用本模块生成明文包后交给 OOXML 加密模块（ECMA-376 加密包）封装 |
| et（WPS 表格，真实格式 xlsx 的情况） | 用本模块生成后存为 `.et`，manifest 里 `extension_mismatch=True, real_format="xlsx"` |
| xls / xlsb / ods | 不在本模块（xls 见 fmtkit.xls，ods 见 fmtkit.odf） |

可覆盖的特征代码：TABLE、LARGE_TABLE、HIDDEN_SHEET、HIDDEN_ROWCOL、MERGED_CELLS、COMMENT、DEFINED_NAME、DOC_PROPERTIES、HYPERLINK、UNC_PATH、MACRO。

### 部分支持 / 不支持

- **批注**只写旧式批注（Excel 365 里叫“备注 / Notes”）+ VML；不写 Office 365 的线程批注（threadedComments + persons），因为它必须同时带旧式批注作回退，单独写没有意义，且无法在 Linux 上验证。
- **单元格富文本**（同一格内多种字体）不支持，一格一个样式；样式只有预设组合 + 自定义数字格式，没有任意颜色 / 字号。
- 不支持：条件格式、数据验证、自动筛选、表格对象（ListObject / tableParts）、图表、图片 / 绘图、透视表、工作表 / 工作簿保护、打印设置（除通过 `_xlnm.Print_Area` / `_xlnm.Print_Titles` 定义名称）、共享公式与数组公式、外部链接（externalLink 部件）、1904 日期系统、xlsb、加密。需要时可以后续扩展。
- texts 里的数字 / 日期“显示文本”是按常见格式（常规、0.00、#,##0.00、百分比、y/m/d/h/s 组合）模拟的近似值，“常规”格式取最多 10 位有效数字，可能与 Excel 的实际显示在极端值上有出入；`<v>` 原文另行收录。
- 公式不求值：缓存值由调用方给，fmtkit 不校验它与公式是否一致。
- 控制字符（U+0000–U+001F 中除 Tab / LF / CR 外、U+FFFE/FFFF、孤立代理项）直接丢弃，不转成 `_x0001_`；字面出现的 `_xHHHH_` 会写成 `_x005F_xHHHH_`，Excel 读回仍是原文。
- LibreOffice 没有 veryHidden 概念，打开后按 hidden 处理（Excel 中 veryHidden 只能通过 VBA / 属性窗口取消隐藏）。

### 验证

`python3 -m fmtkit._selftest.xlsx_check [输出目录]`：独立读取器（zipfile + ElementTree，不复用写入器代码）读回全部单元格并与输入比较（共享字符串、内联字符串、日期序列号转回、布尔、公式、1900 年边界日期、毫秒、时间、大整数、控制字符、`_x0041_` 字面量、前后空格），检查内容类型覆盖、关系目标存在、工作表状态、activeTab / firstSheet、tabSelected、sharedStrings count / uniqueCount、styles 计数、mergeCells count、批注与 VML 一一对应、CT_Worksheet 元素顺序、HeadingPairs / TitlesOfParts、xlsm 内容类型 / vbaProject 关系 / VBA 文档模块与 codeName 一致；LibreOffice 导出全部工作表 CSV、转 PDF 后 pdftotext 抽中文、转回 xlsx / ods 再读回（工作表状态、隐藏行列、合并、批注、定义名称、VBA 模块保留）；5000 / 50000 行计时；两次构建字节一致。

需要在 Windows + Excel 上复测（Linux 无法验证）：打开时无“修复”提示；批注悬停显示、常显批注可见；veryHidden 表在“取消隐藏”列表里不出现；xlsm 打开有宏安全提示且 VBE 中能看到 ThisWorkbook / SheetN / Module1；冻结窗格、列宽、标签颜色显示正常；名称管理器中工作表级名称作用域正确、隐藏名称不可见；中文表名与公式引用正常。
