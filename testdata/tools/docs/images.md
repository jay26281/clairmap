# images：文字图片、仿真截图与模拟扫描件

> 约定对齐说明（本次合并后补充）：本文档写于对齐 testdata/README.md 之前。测试标记、manifest 字段、特征 / 风险 / 实体代码以 `testdata/tools/README.md` 第 2 节和 `fmtkit/conventions.py` 为准；文中 `ManifestBuilder`、大写旧代码（如 `PASSWORD`、`ARCHIVE`）、`password=` / `title=` / `notes=` 等写法仍可用，由兼容层 `ManifestBuilder` 自动映射成新代码，新脚本请用 `Manifest` 与小写代码。注意：加密文件的口令不再写进 manifest，必须作为 credential 埋设在语料的另一个文件里（validate 用全部 credential 值作候选口令）。

模块：`fmtkit.images`（排版与后端调度）、`fmtkit.raster`（纯 Python 光栅、位图字体与全部编码器）。

把文字渲染成 PNG / JPEG / BMP / GIF / TIFF / WebP 图片，并生成逼真的“截图”：终端窗口、登录界面、
表格（后台页面 / Excel 窗口）、聊天窗口、监控大屏，以及略带倾斜和噪点的模拟扫描件。
每个函数都返回 `Artifact`，其中 **`meta["ocr_lines"]`（同 `texts`）是图片里实际画出的全部文字行，按阅读顺序排列**，
`ManifestBuilder.add()` 会自动把它填进 `ocr_text`。

```python
import random
from fmtkit import images
from fmtkit.manifest import ManifestBuilder, planted

art = images.terminal_screenshot(
    [("PS C:\\Users\\ops> ", "Get-Content .\\db.ini", ["[db]", "password = Sa#Fake2024!"])],
    fmt="png")
mb.add("images/terminal.png", art, format="png", title="终端截图", features=["OCR"], risks=["PASSWORD"],
       planted=[planted("PASSWORD", "Sa#Fake2024!", location="终端输出", entity="PASSWORD", verify=False)])
# ocr_text 自动取 art.meta["ocr_lines"]
```

图片中的埋设值无法从文件文本里核验，`planted(..., verify=False)` 即可；请确保值出现在 `art.meta["ocr_lines"]` 里
（自测会断言这一点）。

---

## 1. 两条渲染路径（重要）

所有函数先在 Python 里排版，得到一份与后端无关的**绘制指令**（`Scene`：画布尺寸、背景色、`ops` 列表——
填充矩形、圆角矩形、椭圆、线、折线、多边形、文字、噪点、旋转），再交给后端：

| | Windows 主路径：PowerShell + GDI+ | 纯 Python 回退 |
|---|---|---|
| 何时使用 | `backend="auto"` 且找到 `powershell.exe`（Windows） | 没有 PowerShell（Linux 等），或 `backend="python"`，或 GDI+ 渲染失败（auto 模式自动回退） |
| 文字 | 真实字体：Microsoft YaHei（msyh.ttc）、SimSun、SimHei、Consolas；`TextRenderingHint=AntiAlias` | 内置 5×7 点阵字体放大：完整 ASCII + 少量符号（● • · — … ° × ¥ ✓ ✗ → ← ↑ ↓ ▲ ▼ ■ □ ★ ☆ © ± µ） |
| 中文 | 正常显示 | **画成占位方块**（内部花纹随码位变化），`meta["cjk_rendered"]=False`，`meta["note"]` 说明；`ocr_lines` 仍是原文 |
| 图形 | GDI+ 抗锯齿 | 无抗锯齿（可 `set_python_antialias(True)` 让细线用 Wu 抗锯齿）；半透明填充按 alpha 混合 |
| 旋转 | `RotateTransform` + 双线性插值 | 三次剪切（最近邻） |
| PNG / BMP / GIF / TIFF | GDI+ 自带编码器（GIF 用 GDI+ 半色调调色板；TIFF 为 LZW） | 自写：PNG（zlib，过滤器 0）、BMP（24 位）、GIF（≤256 色精确调色板，超出时中位切分；变长码 LZW）、TIFF（基线无压缩 RGB；可选 PackBits/LZW） |
| JPEG | GDI+，`EncoderParameters` 设质量 | 自写 baseline 顺序 DCT，Annex K 标准量化/哈夫曼表，`subsampling="420"`（默认）或 `"444"` |
| WebP | GDI+ 不能输出 WebP：脚本输出 BMP，再由 `fmtkit.raster` 转为 WebP 无损（VP8L） | 自写 VP8L 无损编码 |
| 速度 | 每张图启动一次 PowerShell（约 0.5–2 秒） | 截图类 <0.2 秒；1000×1414 扫描件 JPEG 约 2–3 秒 |

`meta["backend"]` 记录实际使用的后端；`meta["encoder"]` 记录编码器（`gdi+` / `fmtkit.raster`）。

### PowerShell 调用细节

* 指令写成 UTF-8 JSON 临时文件（`ensure_ascii=True`：中文写成 `\uXXXX`，彻底避开代码页问题）；
  脚本 `render.ps1` 写成 **UTF-8 with BOM + CRLF**（只含 ASCII）。调用：
  `powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File render.ps1 -Spec spec.json -Out out.png`
* 脚本兼容 **Windows PowerShell 5.1**（不使用 `??`、`?.`、`&&`、三元运算符等 7.x 语法）；`Set-StrictMode -Version 2.0`、
  `$ErrorActionPreference='Stop'`，任何异常以退出码 2 结束并把异常写到 stderr。Python 端检查退出码、输出文件存在、
  文件头与格式一致。
* `backend="powershell"` 时失败直接抛 `RuntimeError`；`backend="auto"` 时 `warnings.warn` 一次、本进程后续都用纯 Python，
  并在 `meta["powershell_error"]` 中记录原因（例如受限语言模式、组策略禁止脚本）。
* 字体：脚本把请求字体与 GDI+ 实际族名回报给 Python；若被替换（字体未安装），写入 `meta["font_substitutions"]`
  （中文系统上的本地化族名“微软雅黑/宋体/黑体”不算替换）。
* Consolas 没有汉字：等宽文字里的汉字/特殊符号由 Python 拆成单独的“雅黑”文字指令，按终端网格（汉字占 2 格）定位。
* 环境变量：`FMTKIT_IMAGES_BACKEND=python|powershell|auto`（覆盖 `backend="auto"`）、`FMTKIT_POWERSHELL=<exe 路径>`、
  `FMTKIT_PS_TIMEOUT=<秒>`（默认 180）。
* 只支持 Windows PowerShell 5.1（`powershell.exe`）。PowerShell 7 的 `ConvertFrom-Json` 会把形如日期的字符串转成
  DateTime，可能改变文字，**不要**把 `FMTKIT_POWERSHELL` 指向 `pwsh.exe`。
* 可用 `images.powershell_script()` 查看脚本，`images.write_powershell_script(path)` 导出。

### 确定性

同一参数（含 `rng` 种子）在同一台机器、同一后端下两次输出字节完全一致：噪点用种子化 LCG
（Park–Miller，乘数 48271，模 2³¹−1），PowerShell 与 Python 两端逐位一致；扫描件的旋转角与噪点种子都来自传入的 `rng`；
GDI+ 位图分辨率固定 96 dpi，JPEG 质量固定。不同机器之间：GDI+ 输出取决于字体文件版本，纯 Python PNG 取决于 zlib 版本。

---

## 2. 公共函数

通用关键字参数（所有截图函数都有）：

| 参数 | 说明 |
|---|---|
| `fmt` | `png` / `jpg`(`jpeg`) / `bmp` / `gif` / `tif`(`tiff`) / `webp`；`Artifact.ext` 随之为 png/jpg/bmp/gif/tif/webp |
| `backend` | `"auto"`（默认）/ `"powershell"` / `"python"` |
| `path` | 给出时同时写盘 |
| `marker` | 默认 True：在不显眼处画一行小号 `TEST SAMPLE - FICTIONAL DATA` 并计入 `ocr_lines`（图片本不要求测试标记） |
| `quality` | JPEG 质量（默认 90，扫描件 80） |
| `subsampling` | 纯 Python JPEG 色度采样 `"420"`/`"444"` |
| `text_hint` | GDI+ 文字渲染：`"antialias"`（默认）/ `"cleartype"` / `"antialias_gridfit"` |
| `encoder` | `"native"`（GDI+ 自带编码器）/ `"python"`（GDI+ 只绘制，fmtkit 编码，如需 4:4:4 JPEG 或精确 GIF 调色板） |

### render_text — 多行文字图片

```python
render_text(lines, fmt="png", width=None, font="Microsoft YaHei", size=20, fg=(0,0,0), bg=(255,255,255),
            backend="auto", path=None, *, padding=None, line_spacing=1.5, wrap=True, align="left",
            bold=False, marker=True, height=None, quality=90, ...) -> Artifact
```
`lines` 为 str（按 `\n` 分行）或列表；`width=None` 时按最长行自适应，给定宽度时超宽行自动折行（西文单词不拆）。

```python
images.render_text(["数据库连接（虚构）", "jdbc:mysql://10.20.3.15:3306/crm?password=Fake#2024"], width=900)
```

### terminal_screenshot — 终端窗口

```python
terminal_screenshot(content, title=None, fmt="png", *, theme="windows", width=1000, size=15,
                    min_rows=12, show_cursor=True, ...) -> Artifact
```
* `content`：字符串列表（原样输出行），或 `[(prompt, command, output_lines), ...]`（`command=None` 只画提示符），可混用；
  最后一项是三元组时再画一行空提示符与光标。
* `theme`：`"windows"`（Windows Terminal + PowerShell 配色：命令名黄色、`-参数` 灰色、字符串蓝色）、`"cmd"`（经典控制台，白色标题栏）、
  `"linux"`（GNOME Terminal 紫底，`user@host:path$` 提示符分色）。字体 Consolas。
* 超宽行按终端规则硬折行，每段在 `ocr_lines` 中单独一行（埋设值请避免跨折行，或加大 `width`）。

```python
images.terminal_screenshot([("root@db01:~# ", "mysql -uroot -p'Fake#Root2024' -h 10.0.3.4", ["Welcome ..."]),
                            ("root@db01:~# ", None, None)], theme="linux", title="root@db01: ~")
```

### login_screen — 登录界面

```python
login_screen(system_name, username, password="", password_masked=True, url=None, fmt="png", *,
             subtitle=None, org=None, footer=None, captcha=None, remember=True, error=None, button="登 录",
             tab_title=None, width=1100, height=660, dt=None, ...) -> Artifact
```
浏览器标签页与地址栏（给出 `url` 时）+ 左侧品牌区 + 右侧登录卡片（账号登录/扫码登录、用户名框、密码框、
验证码、记住密码/忘记密码、错误提示、按钮）。`password_masked=False` 显示明文（便于埋设口令），
否则显示同长度的 `●`（`ocr_lines` 中也是 `●●●…`）。只有 `https://` 开头的 `url` 才在地址栏前画安全锁，`http://` 等不画。页脚默认 `Copyright © {dt.year} {org} 版权所有`。

### table_screenshot — 表格

```python
table_screenshot(rows, title=None, fmt="png", *, header=True, style="web", font="Microsoft YaHei", size=14,
                 zebra=True, footer=None, filename="工作簿1.xlsx", sheet_name="Sheet1", min_width=0, ...)
```
* `style="web"`：后台管理页面表格（标题、浅色表头、斑马纹、网格线、可选页脚 “共 N 条”）。
* `style="excel"`：Excel 窗口（绿色标题栏 `{filename} - Excel`、功能区页签、名称框/编辑栏、列标 A B C…、行号、
  选中 A1、工作表标签、状态栏“就绪”）。`ocr_lines` 含这些界面文字，数据行以行号开头。
* 数值样式单元格（`1,234.50`、`98%`、`¥12`）右对齐；列宽按内容自动。

### chat_screenshot — 聊天窗口

```python
chat_screenshot(messages, title="项目群", fmt="png", *, width=760, size=15, font="Microsoft YaHei",
                show_self_nick=False, ...)
```
`messages = [(nick, time, text, is_self), ...]`（或同名键的 dict）。PC 即时通讯风格：标题栏、头像（剪影，无文字）、
对方昵称、白色/绿色气泡、时间（与上一条不同时居中显示）、底部工具栏与“发送(S)”按钮。气泡内超宽自动折行。

### dashboard_screenshot — 监控大屏

```python
dashboard_screenshot(title, panels, fmt="png", *, width=1280, height=None, cols=None, dt=None,
                     subtitle=None, panel_height=230, ...)
```
`panels = [{"title", "value", "unit", "series", "kind": "line"|"bar", "status": None|"ok"|"warn"|"crit",
"note": str|[str], "labels": [...]}]`（除 title/value 外均可省）。深色背景、装饰标题栏、右上角时间（`dt`，默认 DEFAULT_DT）、
面板网格；数值用 Consolas 粗体按状态着色；折线图带半透明面积，柱状图可带横轴标签（计入 ocr_lines）。

### scanned_document — 模拟扫描件

```python
scanned_document(lines, rng, fmt="jpeg", rotate_deg=None, noise=0.012, *, width=1000, height=None,
                 title=None, font="SimSun", size=20, seal=None, footer=None, quality=80, ...)
```
浅灰纸面、宋体正文（黑体标题）、可选红色圆章（`seal` 文字 + 五角星）、页脚；整体绕中心旋转
`rotate_deg`（正值顺时针；`None` 时取 `rng.uniform(-1.2, 1.2)`，0 不旋转），再叠加三层种子化噪点（深灰/中灰/白点，
密度 `noise`）。高度默认 A4 比例（内容更长时自动加高）。`meta` 额外含 `rotate_deg`、`noise_seed`、`noise`。

```python
images.scanned_document(["各部门：", "    应急账号 dba_emergency，口令 Emg#Fake2024。"], random.Random(7),
                        title="关于应急账号的通知", seal="澜川商业银行股份有限公司", fmt="jpg")
```

### small_png / small_jpeg / small_image — 给其他模块的小图

```python
small_png(text, *, size=14, fg=(0,0,0), bg=(255,255,255), font="Microsoft YaHei", padding=6,
          marker=False, backend="auto") -> bytes
small_jpeg(text, ..., quality=85) -> bytes
small_image(text, fmt="png", ...) -> bytes
```
直接返回图片字节，供 pdf 扫描页、docx 内嵌图片、邮件 cid 图片使用。需要 OCR 文字时用 `render_text` 取 Artifact。

### 其他

* `backend_available() -> bool`：PowerShell/GDI+ 后端是否可用（Windows 上找到 powershell.exe）。只检测存在性。
* `Scene` / `render_scene(scene, fmt, ...)`：自定义画面（`rect/frame/rrect/ellipse/line/polyline/polygon/text/noise/rotate`，
  用 `scene.ocr(line)` 登记文字行），两个后端通用。
* `wrap_text(text, font, size, max_width)`：与渲染一致的折行。
* `set_python_antialias(flag)`、`set_tiff_compression("none"|"packbits"|"lzw")`：纯 Python 后端选项。
* `fmtkit.raster`：`Canvas`、`render_spec`、`encode(canvas, fmt, quality, subsampling, tiff_compression)`、
  `encode_png/bmp/gif/tiff/jpeg/webp`、`decode_bmp`、`text_width`。

---

## 3. 与附录 B 格式的对应

| 格式 | 扩展名 | 支持 | 生成函数 | 说明 |
|---|---|---|---|---|
| PNG | .png | 完整 | 所有函数 `fmt="png"`、`small_png` | 截图首选 |
| JPEG | .jpg | 完整 | `fmt="jpg"`、`small_jpeg`；扫描件默认 | baseline 顺序 DCT（JFIF 1.01） |
| BMP | .bmp | 完整 | `fmt="bmp"` | 24 位无压缩，体积大 |
| GIF | .gif | 完整 | `fmt="gif"` | 单帧 GIF89a，≤256 色 |
| TIFF | .tif | 完整 | `fmt="tif"` | 纯 Python 默认基线无压缩（大图体积大，可 `set_tiff_compression("lzw")`）；GDI+ 为 LZW |
| WebP | .webp | 部分 | `fmt="webp"` | 只有无损 VP8L（无有损 VP8、无动画、无 alpha）；Windows 上也是 GDI+ 绘制后由 fmtkit 编码 |

manifest 中 `features` 建议用 `OCR`（扫描件再加 `SCANNED_PAGE`，表格加 `TABLE`），`format` 用扩展名。

---

## 4. 已知限制 / 部分支持

* **纯 Python 回退画不出中文**（标准库没有字体光栅化），中文为占位方块；在 Linux 上生成的图片只适合测结构与 OCR 流程，
  真正需要中文字形的语料请在 Windows（GDI+）上生成。`meta["cjk_rendered"]` 可据此筛查。
* 排版用**估算字宽**（两个后端共用）：等宽字体（Consolas 0.55em、SimSun/SimHei 西文 0.5em、汉字 1em）是准确的；
  微软雅黑西文为按字符类别的估计，GDI+ 实际宽度可能略有出入（表格列宽、气泡宽度已留余量）。
* GDI+ 的 GIF 编码器使用固定半色调调色板，抗锯齿文字边缘会有色阶；需要精确调色板时用 `encoder="python"`。
  GDI+ JPEG 的色度采样不可调。
* 旋转限制 |角度| ≤ 45°，画布尺寸不变（角落用扫描仪底色填充）。
* BMP / 无压缩 TIFF 体积 = 宽×高×3，单文件 2MB 上限下注意尺寸（1000×1414 的扫描件无压缩 TIFF 约 4.2MB）。
* WebP 只实现 VP8L 无损的最简子集（无变换、无颜色缓存，LZ77 只用“左侧/上方像素”两种回溯）。
* 每张 GDI+ 图片都要启动一次 PowerShell 进程；批量生成上百张时耗时以分钟计。

## 5. 验证方式（云端 Linux）

`python3 -m fmtkit._selftest.images_check`：
1. 自写独立解码器：PNG（CRC + inflate + 5 种过滤器）、BMP、GIF（LZW 解码）、TIFF（IFD 解析，含 PackBits/LZW 解码）、
   JPEG（baseline 哈夫曼 + IDCT，与原图 PSNR > 30dB）、WebP（VP8L 前缀码 + LZ77）。无损格式与原图逐像素一致。
2. ImageMagick（libpng/libjpeg-turbo/giflib/libtiff/libwebp）解码后逐像素比对；`file` 识别；LibreOffice 导入
   6 种格式并导出 PDF，`pdfimages -list` 核对像素尺寸。
3. 确定性：同种子字节一致；不同 `PYTHONHASHSEED` 的新进程一致。
4. PowerShell 脚本静态检查：括号配对、无 PS7 语法、switch 分支与 `OP_SCHEMA` 一致、每个读取的 JSON 字段都由 Python
   生成、变量先赋值后使用、.NET 类型/成员白名单、BOM/CRLF；并用一个“假 powershell 可执行文件”模拟调用管线
   （参数、临时文件、退出码与文件头检查、WebP 转码、字体替换解析、失败回退）。

**需要在 Windows 上复测**：GDI+ 实际渲染（脚本在 Linux 上无法运行），见报告。
