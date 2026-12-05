## fmtkit.pdf —— PDF（多页中文、表格、链接 / Launch、扫描件、加密）

> 约定对齐说明（本次合并后补充）：本文档写于对齐 testdata/README.md 之前。测试标记、manifest 字段、特征 / 风险 / 实体代码以 `testdata/tools/README.md` 第 2 节和 `fmtkit/conventions.py` 为准；文中 `ManifestBuilder`、大写旧代码（如 `PASSWORD`、`ARCHIVE`）、`password=` / `title=` / `notes=` 等写法仍可用，由兼容层 `ManifestBuilder` 自动映射成新代码，新脚本请用 `Manifest` 与小写代码。注意：加密文件的口令不再写进 manifest，必须作为 credential 埋设在语料的另一个文件里（validate 用全部 credential 值作候选口令）。

```python
from fmtkit.pdf import PdfBuilder, make_pdf, jpeg_info, text_width, permissions_value
```

纯标准库手写 PDF 1.7：对象、内容流、经典 xref 表（每条正好 20 字节 `nnnnnnnnnn 00000 n\r\n`）、
trailer（`/Size /Root /Info /ID`，`/ID` 为未加密对象内容的 MD5，确定性）。同样输入两次生成字节完全一致
（加密时 AES 的 IV 也由哈希确定性派生）。

| 能力 | 实现 |
|---|---|
| 中文 | Type0 + CIDFontType0 `STSong-Light`，编码 `UniGB-UCS2-H`，**不嵌入字体**；CIDSystemInfo Adobe/GB1/2；FontDescriptor 含 Flags/FontBBox/ItalicAngle/Ascent/Descent/CapHeight/StemV；`DW 1000`，`W [1 [ASCII 95 个宽度]]`；`/ToUnicode` CMap（bfchar/bfrange，bfrange 不跨高字节，每块 ≤100 条，只覆盖实际用到的码位） |
| 英文 | 标准 14 字体 Helvetica，WinAnsiEncoding，附 AFM 标准 Widths（码位 32–126、160–255） |
| 混排 | `font="auto"`（默认）：ASCII 与 Latin-1（U+00A0–00FF）用 Helvetica，其余字符用 STSong-Light，同一行内按字符切换字体；`font="cjk"` 全部用中文字体（ASCII 走 CID 1–95，宽度用 W 数组给出 Helvetica 宽度，排版/抽取都正确） |
| 排版 | 自动换行（CJK 全角 1000/1000 em，Helvetica 用标准宽度表，拉丁单词不拆，`keep` 指定的子串不拆）、简单避头尾、自动分页、标题（描边模拟粗体）+ 书签 |
| 表格 | 按列宽画网格线，单元格内自动换行，表头灰底，跨页自动续表并重复表头 |
| 文档信息 | Title/Author/Subject/Keywords/Creator/Producer/CreationDate/ModDate + 自定义键；非 ASCII 用 `<FEFF…>` UTF-16BE 十六进制串 |
| 链接 | Link 注释：`/S /URI`；`/S /Launch`（UNC / Windows 路径 / `file:` 规范，带 `/Win` 字典） |
| 扫描件 | `image_page(jpeg)`：整页一张 JPEG，`/DCTDecode` 原字节嵌入；自动读 SOF 得宽高、位深与分量数（1/3/4 → DeviceGray/RGB/CMYK，Adobe CMYK 自动加 `/Decode` 反相） |
| 压缩 | 内容流与 ToUnicode 可选 Flate（`build(compress=True)`，默认开） |
| 加密 | 标准安全处理器：RC4-128（V2 R3）、AES-128（V4 R4，`/CFM /AESV2`），用户口令 / 所有者口令 / 权限 `/P`；字符串与流都加密，xref/trailer/`/Encrypt` 不加密；按 ISO 32000-1 算法 1（对象密钥）/2（文件密钥）/3（O 值）/5（R≥3 的 U 值）实现；R2 专用的算法 4 不涉及 |
| 测试标记 | 每个文字页底部页脚 `【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA  第 i / N 页`（可关）；文件头第 3 行固定有注释 `%TEST SAMPLE - FICTIONAL DATA`（加密后原始字节里也在）；Info `/Keywords` 未指定时默认 `TEST SAMPLE - FICTIONAL DATA` |

### PdfBuilder(...)

```python
PdfBuilder(page_size="A4", landscape=False, margins=None, footer=True, footer_text=None,
           non_bmp="replace", replacement="□", lang="zh-CN", tounicode=True, unmapped="placeholder")
```

| 参数 | 说明 |
|---|---|
| `page_size` | `"A4"`/`"A3"`/`"A5"`/`"B5"`/`"Letter"`/`"Legal"` 或 `(宽, 高)`，单位 pt |
| `landscape` | 横向 |
| `margins` | `(上, 右, 下, 左)` pt，默认 `(56, 50, 56, 50)`；也可给一个数 |
| `footer` / `footer_text` | 是否加页脚；模板可用 `{marker} {page} {pages}` |
| `non_bmp` | 超出 BMP 的字符（UniGB-UCS2-H 是 UCS-2，表示不了）：`"replace"`（默认，换成 `replacement` 并记入 `meta["replaced"]`）/ `"pua"`（用私用区占位码位输出 + ToUnicode 指回原字符：可抽取出原字符，显示为缺字形） |
| `unmapped` | BMP 内但所在高字节在 UniGB-UCS2-H 中完全无映射的字符（韩文、泰文、阿拉伯文、✓ 等 Dingbats、私用区）：`"placeholder"`（默认，同上，记入 `meta["placeholders"]`）/ `"replace"`。占位码位池 207 个（U+E800 起），用完后按 replace 处理并报告 |
| `tounicode` | 默认 True；False 时不写 `/ToUnicode`（见"已知限制"中的 pdfminer.six 说明），此时 `unmapped` 强制 replace，`non_bmp="pua"` 不可用 |
| `lang` | Catalog `/Lang` |

坐标：PDF 原生坐标，单位 pt，原点左下。`text/line/rect/link(rect=…)` 用绝对坐标；
`heading/paragraph/table/link(text=…)/launch(text=…)` 是流式排版（内部光标 `cursor_y` 自上而下，放不下自动换页）。

| 方法 | 说明 |
|---|---|
| `page(page_size=None, landscape=False, footer=None)` | 开始新文字页（流式方法在没有页时会自动建页） |
| `heading(s, level=1, size=None, bookmark=True, align="left", color=None)` | 标题（18/15/13 pt，描边粗体），默认进书签；返回绘制的行 |
| `paragraph(s, size=11, leading=None, indent=0, align="left", color=None, font="auto", bold=False, space_after=None, keep=(), x=None, width=None)` | 段落，自动换行分页；`\n` 为段内硬换行；`keep` 中的子串不被折断（埋设值放这里可保证抽取连续）；返回绘制的行 |
| `table(rows, col_widths=None, x=None, y=None, size=10, padding=4, line_width=0.5, header=True, repeat_header=True, header_fill=0.88, align=None, keep=())` | 表格；`col_widths` 为 pt，或全部 ≤1 时为可用宽度的比例，None 等分；`align` 每列 `"l"/"c"/"r"`；返回 `{"pages", "rows", "bottom"}` |
| `text(x, y, s, size=11, font="auto", color=None, bold=False)` | 绝对定位单行文字，返回宽度 |
| `line(x1, y1, x2, y2, width=0.5, color=None)` / `rect(x, y, w, h, stroke=True, fill=None, width=0.5, color=None)` | 线、矩形 |
| `link(rect=None, uri=…, text=None, size=11, color=(0,0,0.8), border=False)` | URI 链接注释；给 `text` 时在光标处画带下划线文字并以其外框为热区；非 ASCII 按 RFC 3986 百分号编码 |
| `launch(rect=None, path=…, text=None, params=None, operation=None, new_window=True, …)` | Launch 动作：普通路径/UNC → `/F << /Type /Filespec /F (//fs01.corp.example/share/x.exe) /UF <原样> >> /Win << /F (\\fs01.corp.example\share\x.exe) /P (参数) >>`；`file:` 开头 → `/F << /FS /URL /F (file://…) >>` |
| `image_page(jpeg, page_size=None, dpi=None, fit=True, margin=0, ocr_text=None, ocr_layer=False, footer=False)` | 纯图片页；`page_size="image"` 按像素与 dpi（默认 JFIF 密度，无则 200）定页面；`ocr_text` 只登记到 `meta["ocr_lines"]`（ManifestBuilder 自动当作 `ocr_text`）；`ocr_layer=True` 时把这些文字以不可见文字（`3 Tr`）叠加，做"可搜索扫描件" |
| `info(title=, author=, subject=, keywords=, creator=, producer=, created=, modified=, **custom)` | 文档信息；日期为 datetime（naive 按 +08:00），默认 `DEFAULT_DT`，ModDate 默认同 CreationDate |
| `wrap(s, width, size=11, font="auto", first_indent=0, keep=())` | 只做折行，返回行列表 |
| `build(compress=True, user_password=None, owner_password=None, encryption="aes128", permissions=None, path=None)` | 生成 `Artifact`；构建器不被修改，可多次 build（例如同一内容出加密/不加密两版） |

加密参数：`user_password`/`owner_password` 任一不为 None 即加密；`user_password=""` 表示无需口令即可打开、
只受权限限制；`owner_password` 为空时等于用户口令（规范算法 3）。`encryption="aes128"`（默认）或 `"rc4"`。
`permissions`：None 全允许；或权限名列表 `print/modify/copy/annotate/fill_forms/extract_accessibility/assemble/print_high`；
或 `/P` 整数。口令只能是 Latin-1 字符（R3/R4 规定 PDFDocEncoding），中文口令会抛 `ValueError`。

返回的 `Artifact`：
- `texts`：所有绘制的文字（逐行，按页、按绘制顺序；含表格单元格行、链接文字、页脚、不可见 OCR 层）、Info 各值、书签标题、URI、Launch 路径（原样与 `/F` 规范形式）与参数，去重保序。
- `meta`：`pages`、`page_texts`（每页的行列表，与独立解析逐行一致）、`page_kinds`（text/image）、`encrypted`、`encryption`、`user_password`、`owner_password`、`P`、`id`（文件 ID 十六进制）、`replaced`（被替换字符：char/codepoint/page/reason）、`placeholders`、`warnings`（表格超宽、行高超页等）、`links`、`fonts`、`info`、`ocr_lines`（有扫描页时）。

```python
from fmtkit.pdf import PdfBuilder
b = PdfBuilder()
b.info(title="核心网络设备巡检报告", author="王五", subject="运维部", created=dt)
b.heading("一、概述")
b.paragraph("核心交换机 core-sw01 本地口令仍为 Fake@2024!，管理网段 10.20.0.0/16。",
            indent=22, keep=["Fake@2024!", "10.20.0.0/16"])
b.table([["设备", "管理地址", "责任人"], ["core-sw01", "10.20.0.11", "张三"]],
        col_widths=[0.4, 0.35, 0.25])
b.link(text="运维门户", uri="https://ops.example.com/portal")
b.launch(text="补丁程序", path=r"\\fs01.corp.example\share\tools\patch.exe", params="/quiet")
b.image_page(jpeg_bytes, ocr_text=["临时口令：Scan#2024tmp"])        # 扫描件页
art = b.build(user_password="Pay#2024", owner_password="Owner#2024!", permissions=["print"])
mb.add("docs/report.pdf", art, format="pdf", title="…", password="Pay#2024", ...)
```

### make_pdf(pages, title=None, author=None, …, page_size="A4", footer=True, path=None, info_extra=None, **build_kwargs)

声明式便捷函数。`pages` 每个元素是一页：`str`（`\n\n` 分段）、`bytes`（JPEG → 纯图片页）、
`{"image": jpeg, "ocr_text": [...], "ocr_layer": False}`，或块列表，块可以是：
`str` 段落、`{"heading": …, "level": 1}`、`{"paragraph": …, **paragraph 参数}`、`{"table": rows, **table 参数}`、
`{"link": uri, "text": …}`、`{"launch": path, "text": …, "params": …}`、`{"text": …, "x": …, "y": …}`、`{"spacer": pt}`。

```python
art = make_pdf(pages=[[{"heading": "VPN 账号"}, "网关 vpn.corp.example", {"table": rows}], jpeg_bytes],
               title="VPN 账号分发表", author="网络安全组", user_password="vpn2024", encryption="rc4")
```

### 其他公共函数

- `jpeg_info(data) -> {"width", "height", "components", "bits", "progressive", "adobe", "dpi", "sof"}`：读 JPEG SOF（不是 JPEG/无 SOF/DNL 高度为 0 时抛 `ValueError`）。
- `text_width(s, size=11, font="auto") -> float`：与阅读器排版一致的行宽（pt）。
- `permissions_value(perms) -> int`：计算 `/P`（全部允许 `-4`；只允许打印 `-3900`；print+copy `-3884`）。
- 常量 `PAGE_SIZES`、`PERMISSIONS`、`HELVETICA_WIDTHS`。

### 与附录 B 的对应

附录 B `pdf`（`fmtkit/appendix_b.py` 中 code=`pdf`，扩展名 `pdf`，manifest `format="pdf"`）。
可覆盖的特征代码：`MULTI_PAGE`、`TABLE`、`LINK_ACTION`、`HYPERLINK`、`DOC_PROPERTIES`、`HEADER_FOOTER`、
`EXTERNAL_REF`、`UNC_PATH`、`SCANNED_PAGE`、`OCR`、`ENCRYPTED`。

### 验证

`python3 -m fmtkit._selftest.pdf_check [--out 目录]`：
1. 独立读取器（不复用写入器代码）：从 `startxref` 读 xref 表，逐条确认 20 字节格式且偏移处是 `N 0 obj`、对象数 = `/Size`-1；
   独立实现算法 2/5/6/7 推导密钥并认证用户/所有者口令、解密字符串与流；Flate 解压内容流，解析 `Tj/TJ`，
   用 ToUnicode（解析 bfchar/bfrange 并检查约束）还原文字，与 `meta["page_texts"]` **逐行完全一致**；
   检查字体字典、Info、链接注释、图片 XObject（与 PIL 读出的 JPEG 宽高/色彩空间一致）。
2. poppler：`pdftotext -enc UTF-8` 抽出全部行（含中文、表格、页脚），`pdftotext -bbox-layout` 测得的行宽与
   `text_width` 误差 < 0.6pt，`pdfinfo` 的 Title/Author（中文）、页数、Encrypted/权限正确；加密文件 `-upw`/`-opw`
   能解、不给口令或错口令失败；`pdfimages -list` 识别 gray/rgb/cmyk jpeg。
3. pypdf 解密并抽取全部文字；pdfminer.six 见下。
4. 确定性：全部样本两次生成字节一致。
另用 LibreOffice 24.2 Draw 的 PDF 导入（`--infilter=draw_pdf_import`）打开过巡检报告，中文正文完整。

### 已知限制 / 部分支持

- **字体不嵌入**（按要求）：显示依赖阅读器的 STSong-Light 替代字体。PDFium（Chrome/Edge）、Acrobat（亚洲字体包）、
  poppler + poppler-data 都能处理；**poppler 若没装 poppler-data**（本云端容器就是这样），会报
  `Unknown CMap 'UniGB-UCS2-H'`，整个中文字体失效、抽不出中文——这是阅读器环境问题，校验脚本此时会在私有
  mount namespace 里临时补上 CMap 后再验证，或记为 SKIP。
- **pdfminer.six（20260107 版实测）**：它把 `/ToUnicode` 按 CID 而不是按字符码查（与规范不符），对本模块默认输出
  会抽出 `(cid:N)`。若测试目标解析器基于 pdfminer.six，可用 `PdfBuilder(tounicode=False)`：不写 ToUnicode，
  pdfminer/pypdf/poppler 都会改用内置 Adobe-GB1-UCS2 表正确抽取（代价：占位码位功能不可用）。
- 超出 BMP 的字符默认替换并报告（`meta["replaced"]`）；`non_bmp="pua"` 可保留可抽取性但显示为缺字形。
  韩文/泰文/✓ 等 GB1 没有字形的字符同样显示为缺字形（但默认可正确抽取）。阿拉伯文等 RTL 文字按逻辑顺序写入，
  抽取工具可能重排。
- 只有 Helvetica 一种西文字体（无粗体/斜体字体，粗体用描边模拟）；不支持两端对齐、单元格合并、图文混排
  （图片只能整页）、表单、JavaScript、附件、对象流/xref 流、增量更新、AES-256（V5 R6）。
- 表格单行高度超过整页时不拆行（超出部分被裁切，记入 `meta["warnings"]`）。
- 字节级确定性依赖 zlib 实现：同一台机器同一 Python 两次生成一致；不同 zlib 版本的压缩字节可能不同
  （`compress=False` 时与 zlib 无关）。
- Launch 的 `/F` 文件规范对 UNC 采用 `//server/share/...` 形式（规范未明确规定 UNC 的平台无关写法），
  同时在 `/Win /F` 与 `/UF` 中保存原始 Windows 路径。
