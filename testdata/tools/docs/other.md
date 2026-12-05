# other 模块：SQLite / ODF / OFD / Visio / draw.io / RTF

> 约定对齐说明（本次合并后补充）：本文档写于对齐 testdata/README.md 之前。测试标记、manifest 字段、特征 / 风险 / 实体代码以 `testdata/tools/README.md` 第 2 节和 `fmtkit/conventions.py` 为准；文中 `ManifestBuilder`、大写旧代码（如 `PASSWORD`、`ARCHIVE`）、`password=` / `title=` / `notes=` 等写法仍可用，由兼容层 `ManifestBuilder` 自动映射成新代码，新脚本请用 `Manifest` 与小写代码。注意：加密文件的口令不再写进 manifest，必须作为 credential 埋设在语料的另一个文件里（validate 用全部 credential 值作候选口令）。

入口：`from fmtkit import other`（重新导出下列子模块的公共函数）。

| 格式 | 扩展名 | 函数 | 子模块 | 规范依据 |
|---|---|---|---|---|
| SQLite 3 数据库 | `.sqlite`（也可存为 `.db`） | `make_sqlite` | `fmtkit/sqlitefmt.py` | SQLite 文件格式（标准库 `sqlite3` 生成） |
| ODF 文字 | `.odt` | `make_odt` | `fmtkit/odf.py` | OASIS ODF 1.2 / 1.3 |
| ODF 表格 | `.ods` | `make_ods` | `fmtkit/odf.py` | 同上 |
| ODF 演示 | `.odp` | `make_odp` | `fmtkit/odf.py` | 同上 |
| OFD 版式文档 | `.ofd` | `make_ofd` | `fmtkit/ofd.py` | GB/T 33190-2016 |
| Visio 绘图 | `.vsdx` | `make_vsdx` | `fmtkit/vsdx.py` | MS-VSDX（Visio 2013+，OPC 包） |
| draw.io 图 | `.drawio` | `make_drawio` | `fmtkit/drawio.py` | draw.io mxfile / mxGraphModel |
| RTF | `.rtf` | `make_rtf` | `fmtkit/rtf.py` | RTF 1.9.1 |

与附录 B 的对应：附录 B 中“数据库文件（sqlite/db）”“开源办公格式（odt/ods/odp）”“国产版式（ofd）”
“图示（vsdx/drawio）”“rtf”各条目由本模块覆盖；`.vsd`（Visio 2003-2010 二进制）、`.wps/.et/.dps`（WPS 私有格式）
不在本模块范围内（见文末“不支持”）。

所有函数：

- 返回 `fmtkit.common.Artifact`：`data` 为文件字节，`texts` 为文件里能被抽取到的全部文字片段
  （正文、表格、批注、隐藏内容、备注、属性值、形状数据……，多行文字按行拆分），`ext` 为推荐扩展名，`meta` 为附加信息。
- 时间参数默认 `fmtkit.common.DEFAULT_DT`（2024-05-20 09:30:00，+08:00）；同样输入两次运行字节完全一致。
- `marker=True`（默认）时自动写入测试标记 `TEST_MARKER_LINE`（位置见各节）。
- `path=...` 时同时写盘。

---

## 1. SQLite：`make_sqlite`

```python
make_sqlite(tables, *, page_size=4096, indexes=(), extra_sql=(), marker=True, marker_note="",
            user_version=0, application_id=0, normalize_header=False, normalized_version_number=3045001,
            include_dump=True, dt=None, path=None) -> Artifact   # ext="sqlite"
```

- `tables`：`{表名: {"columns": [(列名, 类型声明), ...] 或 ["列名", ...], "rows": [tuple|list|dict, ...], "sql": 可选自定义 CREATE TABLE}}`，
  按 dict 顺序建表、按行顺序插入。值支持 `None/int/float/str/bytes/bool`，`datetime` 存为 `"YYYY-MM-DD HH:MM:SS"`，`date` 存为 `"YYYY-MM-DD"`。
- `indexes`：`[(索引名, 表名, [列...], unique=False), ...]`；`extra_sql`：建视图 / 触发器等语句，最后按顺序执行。
- `marker=True` 时额外建表 `test_sample_marker(id, marker, note, generated_at)` 写入测试标记。
- 生成流程：临时文件 → `PRAGMA page_size / journal_mode=DELETE / auto_vacuum=NONE` → `BEGIN` 建表插入 `COMMIT` → `VACUUM` → 关闭 → 读回 bytes → 删除临时文件。
- `meta`：`sqlite_version`、`page_size`、`page_count`、`header`（文件头解析结果）、`tables`、`sql_dump`（`iterdump()` 导出的 SQL，`include_dump=False` 时不给）。
- 辅助：`sqlite_header_info(data)` 解析文件头的 page_size、file change counter、version-valid-for、SQLITE_VERSION_NUMBER、user_version、application_id 等。

```python
from fmtkit import other
art = other.make_sqlite(tables={
    "users": {"columns": [("id", "INTEGER PRIMARY KEY"), ("name", "TEXT"), ("phone", "TEXT")],
              "rows": [(1, "张三", "13800138000"), (2, "李四", None)]},
    "sys_config": {"columns": ["key", "value"], "rows": [("db.password", "Fake#2024")]},
}, indexes=[("idx_phone", "users", ["phone"])], path="out/会员库.sqlite")
```

**确定性与跨版本差异（重要）**：同一台机器、同一 SQLite 库版本，同样输入两次生成字节完全一致（已验证，Linux / SQLite 3.45.1）。
但 SQLite 文件里有与库版本相关的字段，**不同 SQLite 版本生成的字节可能不同**：

- 偏移 96 的 `SQLITE_VERSION_NUMBER`：写入该文件的库版本号（如 3045001）；
- 偏移 24 的 file change counter 与偏移 92 的 version-valid-for：取决于该版本 VACUUM 等操作的写事务次数；
- B 树页内单元布局、空闲空间位置理论上也可能随实现细节变化。

用户 Windows 上 Python 3.15 自带的 SQLite 版本与本云端环境（3.45.1）不同，因此**两边生成的 .sqlite 字节通常不一致，
但各自机器上可重复**，读回的内容完全相同。若需要尽量减少差异，可用 `normalize_header=True`：把 change counter 与
version-valid-for 都改成 1、`SQLITE_VERSION_NUMBER` 改成 `normalized_version_number`（两者相等，头部记录的页数仍有效；
已验证改写后 `PRAGMA integrity_check` 为 ok 且可继续写入）。它只能消除头部差异，不能保证页内容逐字节相同。

---

## 2. ODF：`make_odt` / `make_ods` / `make_odp`

公共的包结构：`mimetype`（第一个条目、STORED、无 extra field、无数据描述符、内容无换行）、`content.xml`、`styles.xml`、
`meta.xml`、`settings.xml`、`META-INF/manifest.xml`（`manifest:version`，根条目 `/` 的 media-type，以及每个部件的 `text/xml`）。

公共属性参数（三个函数相同）：

| 参数 | 写入位置 |
|---|---|
| `title` / `subject` / `description` / `keywords` | `dc:title` / `dc:subject` / `dc:description` / `meta:keyword` |
| `author` | `dc:creator`（最后修改人） |
| `initial_creator` | `meta:initial-creator`（默认同 author） |
| `generator` | `meta:generator`（默认 `fmtkit/0.1.0`，可传真实软件串如 `LibreOffice/7.6...`） |
| `created` / `modified` | `meta:creation-date` / `dc:date`（本地时间，无时区） |
| `editing_cycles` | `meta:editing-cycles` |
| `user_defined` | `meta:user-defined`（总会附加 `TestMarker`） |
| `language` | `dc:language` |
| `odf_version` | `"1.2"`（默认）或 `"1.3"`：`office:version` 与 `manifest:version` |

测试标记：正文 / 第一个可见表 / 第一张幻灯片各加一处，并追加到 `dc:description`，另有 `meta:user-defined TestMarker`。

### make_odt

```python
make_odt(blocks, *, header=None, footer=None, ...公共属性..., marker=True, path=None) -> Artifact  # ext="odt"
```

`blocks` 每项：

- `"文字"`：普通段落（`\n` → `text:line-break`，`\t` → `text:tab`，连续空格 → `text:s`）；
- `{"type": "heading", "text": ..., "level": 1~10}`：`text:h`，样式 `Heading_20_N`；
- `{"type": "paragraph", "text": ... 或 "runs": [...], "bold": bool, "hidden": bool, "comment": ...}`：
  runs 每项为 `str`、`(文字, {"bold","italic","underline","hidden"})` 或 `{"text": ..., "bold": ...}`；
  `hidden=True` → 段落样式 `text:display="none"`（隐藏段落）；隐藏片段同理用文字样式；
  `comment` 为 `str` 或 `{"author","text","date"}`（可为列表），写成段首 `office:annotation`；
- `{"type": "hidden", "text": ...}`：隐藏段落；
- `{"type": "table", "rows": [[...], ...], "header": True, "name": "表格1"}`：首行为 `table:table-header-rows`；
- `{"type": "page_break"}`：下一段 `fo:break-before="page"`。

`header` / `footer` 写在 styles.xml 母版页 `Standard` 上。

```python
other.make_odt([
    {"type": "heading", "text": "项目周报", "level": 1},
    {"type": "paragraph", "runs": ["服务账号 ", ("svc_backup", {"bold": True})],
     "comment": {"author": "李工", "text": "割接后回收权限"}},
    {"type": "table", "rows": [["任务", "负责人"], ["网络割接", "王工"]]},
    {"type": "hidden", "text": "VPN 临时口令：Fake@2024"},
], title="项目周报", author="王工", header="内部资料", path="out/周报.odt")
```

### make_ods

```python
make_ods(sheets, *, ...公共属性..., marker=True, path=None) -> Artifact  # ext="ods"
```

`sheets` 每项：`{"name", "rows", "hidden", "merges", "col_widths", "hidden_rows", "hidden_cols"}`。

- 隐藏表：表样式 `style:table-properties table:display="false"`；settings.xml 的 `ActiveTable` 指向第一个可见表（至少要一个可见表）。
- 合并：`merges=[(r1, c1, r2, c2)]`（0 起、含端点）或 `["A1:D1"]`；左上格写 `table:number-columns-spanned / number-rows-spanned`，其余为 `table:covered-table-cell`。
- 单元格：`str` → string；`int/float` → `office:value-type="float"`；`bool` → boolean；`date` / `datetime` → `office:date-value`（带日期数据样式）；
  `dict {"value", "formula", "comment", "text"}`：公式写成 `table:formula="of:=..."`（**只写不算**，`value` 为缓存值），`comment` 为单元格批注。
- 隐藏行列：`table:visibility="collapse"`。

```python
other.make_ods([
    {"name": "资产台账", "rows": [["服务器资产台账"], ["主机", "IP", "上线"], ["app-01", "10.20.3.11", datetime.date(2023, 5, 1)],
                                ["合计", {"value": 1, "formula": "COUNTA([.A3:.A3])"}]], "merges": ["A1:C1"]},
    {"name": "账号口令", "hidden": True, "rows": [["admin", "Fake!2024"]]},
], title="资产台账", path="out/台账.ods")
```

### make_odp

```python
make_odp(slides, *, page_width_cm=28.0, page_height_cm=15.75, ...公共属性..., marker=True, path=None) -> Artifact  # ext="odp"
```

`slides` 每项：`{"title", "body"(str 或行列表), "boxes": [{"text","x","y","w","h"}](厘米), "notes", "hidden", "name"}`。

- 每页一个 `draw:page`（母版 `Default`）；标题为 `presentation:class="title"` 的文本框，正文为普通文本框；
- 演讲者备注：`presentation:notes` 内 `presentation:class="notes"` 文本框（含 `draw:page-thumbnail`）；
- 隐藏页：drawing-page 样式 `style:drawing-page-properties presentation:visibility="hidden"`。
- `meta["slides"]`：每页 name / hidden / has_notes。

```python
other.make_odp([
    {"title": "季度汇报", "body": ["要点一", "要点二"], "notes": "演示令牌 tok_test_xxx"},
    {"title": "附录（隐藏）", "body": "Server=10.0.0.5;Password=Fake@1;", "hidden": True},
], title="季度汇报", path="out/汇报.odp")
```

---

## 3. OFD：`make_ofd`

```python
make_ofd(pages=None, *, paragraphs=None, title="", author="", subject="", abstract="", keywords=(),
         creator="fmtkit", creator_version="0.1.0", doc_usage="", custom_data=None, doc_id=None,
         created=None, modified=None, page_size_mm=(210, 297), margins_mm=(25, 25, 25, 25),
         font_size_mm=12pt, line_spacing=1.6, default_font="宋体", page_numbers=True, marker=True,
         path=None) -> Artifact   # ext="ofd"
```

- `pages`（显式分页，`[[行, ...], ...]`）与 `paragraphs`（自动排版、满页换页）二选一；行 / 段落为 `str` 或
  `{"text", "size"(毫米), "font", "bold", "italic", "color": "R G B", "align": "left|center", "space_before"(毫米)}`。
- 包结构：`OFD.xml`（`ofd:OFD DocType="OFD" Version="1.0"`；`DocBody/DocInfo` 依 CT_DocInfo 顺序写 DocID、Title、Author、Subject、
  Abstract、CreationDate、ModDate、DocUsage、Keywords、Creator、CreatorVersion、CustomDatas；`DocRoot=Doc_0/Document.xml`）、
  `Doc_0/Document.xml`（`CommonData`：MaxUnitID、PageArea/PhysicalBox、PublicRes；`Pages/Page ID BaseLoc`）、
  `Doc_0/PublicRes.xml`（`Fonts/Font FontName FamilyName`）、`Doc_0/Pages/Page_N/Content.xml`（N 从 0 起；`Content/Layer/TextObject`）。
- 每行一个 `TextObject`：`Boundary` 为行外框（毫米），`Font` 引用字体 ID，`Size` 字号（毫米），`Weight="700"` 表示加粗；
  `TextCode X="0" Y=基线` 与 `DeltaX`（n 个字符 n-1 个值，连续相同值写成 `g 个数 值`）。字宽估算：全角字符 = 字号，半角 = 0.5 字号。
- ID：字体、页、图层、文字对象全文档唯一，从 1 连续递增，`MaxUnitID` = 最大 ID。命名空间 `http://www.ofdspec.org/2016`，前缀 `ofd:`。
- 测试标记：首页页脚上方一行灰字 + `CustomData Name="TestMarker"`。`page_numbers=True` 时每页底部“第 N 页 共 M 页”。
- `texts` 为折行后的实际行文字与 DocInfo 值；`meta["paragraphs"]` 为折行前原文，`meta["pages"]` 为每页行列表。
- 折行不会拆开连续的 ASCII 词（IP、手机号、口令、URL 等）；**中文埋设值可能被折到两行**（OFD 每行是独立对象，抽取时会断开），
  需要整体出现的中文值请放在短行里。

```python
other.make_ofd(paragraphs=[{"text": "示例市政务数据局", "size": 8, "align": "center", "color": "200 0 0"},
                           {"text": "示政数〔2024〕15号", "align": "center"},
                           "正文……", "联系电话：13900139000。"],
               title="检查通知", author="示例市政务数据局", custom_data={"密级": "内部"}, path="out/通知.ofd")
```

---

## 4. 图：`make_vsdx` / `make_drawio`（共用图描述）

```python
nodes = [{"id": "core", "label": "core-sw-01\n10.20.0.1", "x": 320, "y": 80, "w": 140, "h": 60,
          "shape": "rect|rounded|ellipse|zone|text", "fill": "#DAE8FC", "stroke": "#000000",
          "props": {"IP": "10.20.0.1", "SNMP": "Fake-RO"}, "tooltip": "..."}]
edges = [{"source": "fw", "target": "core", "label": "10G", "arrow": False, "dashed": False, "props": {}}]
```

坐标为像素、左上原点；`x/y` 省略时自动网格排布（`normalize_diagram`）。`zone` 是虚线区域框（无填充、文字左上），宜放在列表最前。
节点 id 不能是 `"0"`/`"1"`。多页用 `pages=[{"name", "nodes", "edges"}, ...]`（与 `nodes` 二选一）。两者都会在第一页加一个测试标记文本节点。

### make_vsdx

```python
make_vsdx(nodes=None, edges=(), *, pages=None, name="页-1", title="", subject="", author="", last_modified_by="",
          company="", manager="", keywords="", description="", created=None, modified=None, marker=True,
          path=None) -> Artifact   # ext="vsdx"
```

- OPC 包：`[Content_Types].xml`、`_rels/.rels`、`docProps/core.xml`、`docProps/app.xml`（Company/Manager）、`visio/document.xml`
  （DocumentSettings、Colors、FaceNames、StyleSheet 0、DocumentSheet）、`visio/_rels/document.xml.rels`、`visio/windows.xml`、
  `visio/pages/pages.xml`（PageSheet 页面尺寸）、`visio/pages/_rels/pages.xml.rels`、`visio/pages/pageN.xml`。
- 不使用 master：节点是 `Shape Type="Shape"`，带 `PinX/PinY/Width/Height/LocPinX/LocPinY` 与自带的 Geometry Section
  （矩形用 MoveTo/LineTo，椭圆用 Ellipse 行），文字在 `<Text>`；`props` 写成形状数据 `Section N="Property"`（Label=属性名，Value=值）。
- 连线是一维形状（`BeginX/BeginY/EndX/EndY`、`Width=长度`、`Angle`，两端裁剪到节点边界），并在 `Connects` 中
  `Connect FromCell="BeginX"/"EndX" → ToCell="PinX" ToPart=3` 粘附到节点。
- 坐标换算：96 像素 = 1 英寸，y 轴翻转；页面至少 A4 横向，按内容自动放大。

### make_drawio

```python
make_drawio(nodes=None, edges=(), *, pages=None, name="第 1 页", host="fmtkit", agent="fmtkit/0.1.0",
            version="24.7.17", dt=None, compressed=False, grid=True, marker=True, path=None) -> Artifact  # ext="drawio"
```

- 默认不压缩：`<mxfile><diagram id name><mxGraphModel><root><mxCell id="0"/><mxCell id="1" parent="0"/>…`；
  节点 `vertex="1"`、连线 `edge="1" source target`，`value` 为 HTML（多行用 `<br>`，在 XML 中即 `&lt;br&gt;`）；
  有 `props`/`tooltip` 的节点 / 连线写成 `<object label=... 属性=... id=...><mxCell .../></object>`（drawio“编辑数据”）。
  属性名须为合法 XML 名称（可用汉字），不能是 id/label/placeholders。
- id 确定：节点 / 连线用调用方 id（连线默认 e1、e2…），diagram id 与 etag 由页名哈希得出。
- `compressed=True`：diagram 内容为 drawio 压缩写法 base64(raw-deflate(encodeURIComponent(xml)))，另加一条明文 XML 注释作测试标记；
  `decode_drawio_diagram(s)` 可还原。

```python
other.make_drawio(pages=[{"name": "办公网", "nodes": [{"id": "fw", "label": "fw-edge-01.corp.example\n10.30.0.254",
                                                     "props": {"ip": "10.30.0.254"}}, {"id": "sw", "label": "acc-sw-02"}],
                          "edges": [{"source": "fw", "target": "sw", "label": "Trunk"}]}], path="out/拓扑.drawio")
```

---

## 5. RTF：`make_rtf`

```python
make_rtf(blocks, *, title="", subject="", author="", operator="", company="", manager="", category="", keywords="",
         comment="", created=None, modified=None, info=True, header=None, footer=None, font="宋体", heading_font="黑体",
         font_size_pt=10.5, page="A4", marker=True, path=None) -> Artifact   # ext="rtf"
```

- 文件头 `{\rtf1\ansi\ansicpg936\deff0\deflang1033\deflangfe2052\uc1`，字体表 `{\f0\fnil\fcharset134\fprq2 \'cb\'ce\'cc\'e5;}`（宋体，GBK 转义）。
- 中文等非 ASCII 字符全部写成 `\uN?`（N 为 UTF-16 码元的有符号 16 位值，>32767 时减 65536；BMP 以外字符写两个代理码元），文件纯 ASCII。
- `blocks`：`str` 段落、`heading`（`\s1..\s3`）、`paragraph`（runs：bold/italic/underline/hidden；`hidden=True` 整段 `\v`；
  `align`；`comment={"author","initials","text"}` → `\atnid/\atnauthor/\chatn/\annotation`）、`hidden`、
  `table`（`\trowd … \clbrdr… \cellx … \pard\intbl 文字\cell … \row`，首行 `\trhdr` 加粗，`widths` 单位缇）、`page_break`（`\page`）。
- `\info` 组：`\title \subject \author \manager \company \operator \category \keywords \doccomm \creatim \revtim`（`info=False` 不写）。
- 页眉页脚：`{\header …}` / `{\footer …}`。测试标记：文末段落 + `\doccomm`。
- 辅助：`rtf_escape(s)` 把任意文本转成 RTF 正文。

```python
other.make_rtf([{"type": "heading", "text": "运维手册"},
                {"type": "table", "rows": [["系统", "口令"], ["监控", "Fake#2024"]]},
                {"type": "paragraph", "runs": ["root 口令：", ("Fake@Root1", {"hidden": True})]}],
               title="运维手册", author="钱工", company="澜川商业银行股份有限公司", path="out/手册.rtf")
```

---

## 6. 验证

`python3 -m fmtkit._selftest.other_check [输出目录]`（自测样本由 `fmtkit/_selftest/other.py` 的 `run(mb, rng)` 生成，路径 `other/...`）：

- 确定性：两次生成全部样本逐字节一致；SQLite 同机两次生成一致。
- 独立解析：zip + ElementTree 抽取 ODF / VSDX / OFD / drawio 文字，自写 RTF 解析器（还原 `\uN?`、`\'hh`、`\v` 隐藏、批注、`\info`），
  sqlite3 读回；核对每个样本的 `Artifact.texts`、planted 值、测试标记都能抽取到。
- 结构：ODF mimetype 首条目 / STORED / 无 extra / 无数据描述符、manifest 与部件一一对应；OFD 的 DocInfo 顺序、DocRoot/PublicRes/BaseLoc
  路径存在、ID 唯一连续、MaxUnitID、Font 引用、DeltaX 个数；VSDX 内容类型与关系完整、形状单元格、Connects 引用；
  drawio 根单元、id 唯一、端点存在、压缩往返；RTF 纯 ASCII、花括号配平、`\u` 范围。
- LibreOffice 24.2（仅云端验证环境，fmtkit 运行时不依赖）：odt/ods/odp/rtf/vsdx 转 PDF 后 pdftotext 抽出中文；隐藏段落 / 隐藏表 /
  隐藏页 / 隐藏文字不出现在 PDF；ods→xlsx 隐藏表 `state="hidden"`、合并、公式、批注保留；odp→pptx 备注保留、隐藏页 `show="0"`；
  odt/rtf→docx 批注、`w:vanish`、文档属性保留；vsdx 渲染出节点、IP 与连线文字，两页 vsdx 两页都导入；ODF 1.3 可打开。

## 7. 已知限制 / 部分支持 / 不支持

- **SQLite**：跨 SQLite 版本字节不保证一致（见第 1 节）；不生成 WAL / 加密（SQLCipher）库；BLOB 不计入 `texts`。
- **ODF**：不支持图片、嵌入对象、列表编号、脚注、修订（tracked changes）、加密包（manifest:encryption-data）；
  ODS 公式只写不算；ODP 不含图片、动画、母版占位符，正文是普通文本框（不是 outline 占位符）。
  未用 ODF 官方 RelaxNG 模式校验（容器里没有 jing 等校验器），以 LibreOffice 打开与往返转换作为交叉验证。
- **OFD**：只有文字对象（无图片、路径、印章 / 签名、注释、模板页、嵌入字体文件 `FontFile`）；字宽按全角 / 半角估算，
  非等宽字体下字距可能偏宽 / 偏窄（不影响文字抽取）。**Linux 上没有 OFD 阅读器，只做了结构自检与文字抽取**，
  建议在 Windows 上用数科 / 福昕 OFD 阅读器或其他 OFD 阅读器复测能否正常打开与显示。
- **VSDX**：不用 master / 模具与主题；连线是直线一维形状（不是动态连接线路由），连线文字随线旋转；不支持组合、容器、图层、超链接。
  **只用 LibreOffice 导入验证过，未用 Microsoft Visio 打开**（Visio 对包内容更严格），需要在装有 Visio 的机器上复测。
  `.vsd`（二进制）不支持。
- **drawio**：不支持分组 / 容器（parent 嵌套）、图层、自定义图库形状；连线使用 drawio 自动正交路由（文件里不存路径点）。
  无法用 LibreOffice 验证，只做了严格结构自检与压缩往返。
- **RTF**：不支持图片、嵌套表格、合并单元格、列表编号、字段（超链接等）；批注不写 `\atndate`。
