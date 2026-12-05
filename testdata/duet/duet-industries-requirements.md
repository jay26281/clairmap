# 行业测试数据生成需求（交给 Claude duet，2026-11-29）

## 1. 背景与范围

clairmap 是一款本地加密资料库与风险分析工具，要用 12 个行业的**虚构**测试资料评测解析、抽取和风险规则。每个行业由一个生成脚本用格式工具包 fmtkit 生成全部样本文件和标注 `manifest.json`。

- 本地已在进行、**请不要做**的 3 个行业：`finance-bank`、`government`、`healthcare`。
- **请你完成的 9 个行业**：`energy`、`insurance`、`securities`、`manufacturing`、`internet`、`media`、`civil-aviation`、`education`、`telecom`。
  各行业的虚构单位、主域名、网段、业务系统、部门与典型场景见 `testdata/generators/README.md` 第 6 节。
- **交付物是生成脚本，不是样本文件**。最终语料会在 Windows 上重新运行你的脚本生成，原因有两个：
  1. 图片里的中文只有 Windows 的 GDI+ 能画出来，Linux 上 fmtkit 用纯 Python 回退，中文画成占位方块；
  2. 最终的交叉验证（7-Zip、certutil、.NET、GDI+、Edge、Windows.Data.Pdf、Jet、RichEdit）只能在 Windows 上做。
  所以脚本必须在 Linux 和 Windows 上都能运行，结果一致（第 3 节）。

## 2. 你会拿到的资料（压缩包内容）

| 路径 | 用途 |
|---|---|
| `duet-industries-requirements.md` | 本文件 |
| `testdata/generators/README.md` | **验收标准**：数量下限（第 2 节）、内容要求（第 3 节）、验收命令（第 4 节）、报告格式（第 5 节）、行业画像（第 6 节） |
| `testdata/README.md` | 虚构数据规则、manifest 格式、28 个特征代码、7 个风险代码、22 个实体类型、虚构单位表 |
| `testdata/tools/` | fmtkit 工具包（README、`docs/*.md`、`fmtkit/` 源码与自测）。这是在你上一版基础上合并后的版本，已在 Windows 上验证 |
| `docs/requirements/01-requirements.md` | 需求清单 v0.6，附录 B 是格式清单 |
| `docs/specs/ir.md`、`docs/specs/ontology.md` | 文档中间表示与实体本体（结构特征、实体类型的出处） |

与你上一版相比，工具包的变化：

- 新增 `archive.rar_store`（RAR 5.0，只用存储方式）与独立读取器 `extract.rar5_store_members`；rar 从"不支持"改为"部分支持"，矩阵变为支持 90、部分支持 10、不支持 6。
- 新增 `fmtkit._selftest.windows_check`：用本机工具交叉验证一个语料目录，找不到的工具记为跳过。
- 新增 `fmtkit._selftest.winpath_check`：检查文件名与压缩包成员名在 Windows 上是否合法（第 3 节第 6 条）。
- `extract` 找外部 7z / rar 工具时 7-Zip 优先；各 `_check` 在缺少 GNU tar、`file`、LibreOffice、ImageMagick 时记为跳过，不再报错。
- Windows 上的验证结果见 `testdata/tools/README.md` 第 8 节。

## 3. 跨平台要求（重要）

你在云端 Linux（Python 3.13）上写脚本并自验，最终在 Windows 10（Python 3.15）上运行。脚本必须满足：

1. **只用 Python 标准库与 fmtkit**，不调用任何外部程序（不用 `subprocess`、`os.system`），不联网，不 `pip install`。语法兼容 Python 3.9–3.15。
2. **7z 用 `archive.seven_zip_py`**，不要用 `archive.seven_zip`（它依赖 bsdtar）。rar 用 `archive.rar_store`。
3. **图片用默认 `backend="auto"`**：Linux 上会回退纯 Python 并告警一次，中文成方块，这是预期的；`ocr_text` 一律取 `art.meta["ocr_lines"]`，不要依赖 `meta["cjk_rendered"]`。
4. **只写字节**：所有文件经 fmtkit 的 `Artifact` / `save` 或 `Path.write_bytes` 写出；不要用文本模式 `open(..., "w")`（Windows 会把换行改成 CRLF）。需要 CRLF、GBK、UTF-16 时显式编码。
5. **确定性与哈希种子无关**：不要遍历 `set` 或由 `set` 推出的序列而不排序（Python 的字符串哈希每个进程不同）；目录遍历结果先排序；不用 `time`、`datetime.now()`、`uuid4`、`os.urandom`、`random` 模块级函数；一个文件一个种子 `random.Random("<行业>/<相对路径>")`。
6. **路径对 Windows 合法**（包括压缩包里的成员名）：
   - 不含 `< > : " \ | ? *` 与控制字符，不以空格或点结尾；
   - 不用 Windows 保留名（`CON`、`PRN`、`AUX`、`NUL`、`COM1`–`COM9`、`LPT1`–`LPT9`，带不带扩展名都算）；
   - 同一目录下不能有只差大小写的两个名字；
   - 相对 `testdata/corpus/<行业>/` 的路径不超过 120 个字符（Windows 路径总长有 260 的限制）。
7. **路径基于 `__file__`**：脚本自己把 `testdata/tools` 加进 `sys.path`，输出到 `testdata/corpus/<行业>/`，从任何当前目录运行结果都一样；重建目录前核对路径确实以 `testdata/corpus/<行业>` 结尾。
8. 不依赖区域设置：日期、星期、月份名直接写出字符串，不用 `strftime("%a")` 一类依赖 locale 的格式。

跨平台的字节差异只允许出现在 deflate（zlib 版本）和 sqlite 文件上，内容必须相同。

## 4. 工作顺序

**第 0 步：在你的环境回归验证合并后的工具包**（结果写进报告）：

```bash
cd testdata/tools
python3 -m fmtkit.selftest --out /tmp/duet/fmtkit-selftest          # 输出目录名必须是 fmtkit-selftest
python3 -m fmtkit._selftest.archive_check /tmp/duet/archive-check   # 本次改过，Linux 路径要确认没坏
python3 -m fmtkit._selftest.windows_check /tmp/duet/fmtkit-selftest/corpus/finance-bank
```

**第 1–9 步：逐个行业完成**，建议顺序 energy、insurance、securities、manufacturing、internet、media、civil-aviation、education、telecom。
可以用子 agent 并行，但每个行业必须单独规划、单独写内容。每个行业：

1. 读 `testdata/generators/README.md` 第 6 节该行业的画像；
2. 写单位画像（部门、≥ 40 名虚构员工、≥ 12 个业务系统、网络、≥ 4 家虚构外部单位）；
3. 写文件计划：全部 ≥ 120 个文件的路径、格式、业务场景、埋设值、特征与风险，对照数量下限与支持矩阵逐项核对；
4. 写生成脚本，`add(..., check=True)`，边写边跑 `validate --allow-incomplete`；
5. 按第 6.1 节验收，写该行业的报告，**完成一个行业就交付一次**（第 7 节），不要等 9 个全部做完。

**不要修改 `testdata/tools/`**（本地还有 3 个行业在用同一份工具包，两边改会冲突）。遇到工具包缺陷时在你的脚本里绕开，在报告里写明现象、最小复现，以及你建议的修改（贴 diff，由我方合并）。

## 5. 数量与内容要求

`testdata/generators/README.md` 第 2、3 节全文照做，与本地 3 个行业的要求完全相同，12 个行业要能互相比较。重点：

- 每个行业 ≥ 120 个文件；"支持"与"部分支持"的 100 个附录 B 条目每项 ≥ 1 个文件；主要格式有各自的下限；
- 埋设值 ≥ 500 个，22 种实体类型每种 ≥ 3 个；7 种风险每种 ≥ 4 个文件；28 个结构特征每个 ≥ 1 个文件；
  至少 3 组口令各在 ≥ 3 种格式的文件里复用；GBK / GB18030 ≥ 3 个、UTF-16 ≥ 2 个、CRLF ≥ 3 个文件；
- 单文件 ≤ 2 MB，行业目录合计 ≤ 15 MB。

防止走捷径（这几条是硬性要求）：

1. **每个行业的业务内容单独写**：场景、正文、表格、邮件、日志、代码都要体现该行业的业务（能源的 SCADA 与两票、民航的旅客名单与运控、电信的 BOSS 与 RADIUS……）。
   可以共享与内容无关的工具函数（放 `testdata/generators/_lib/`），**不允许**用同一套模板只替换单位名、系统名去生成多个行业。
2. 一个文件一个具体场景，`scenario` 写清楚谁、为什么、什么时候产生；同一行业内场景不重复，不同文件不复制同一段文字。
3. 禁止 lorem ipsum、"测试测试"、"xxx"、"此处省略"、"示例文本"等占位文字；篇幅达到第 3 节第 4 条的下限。
4. 敏感值嵌在业务语境里，隐藏内容、批注、修订、属性、图片、嵌套压缩包、非 UTF-8 编码里都要有埋设值。
5. 加密文件的口令写在另一个文件里（口令通知、邮件、IM 截图……）作为 `credential` 埋设，`note` 里写"用于打开 <路径>"；known_hosts 的哈希主机在 `note` 里写"明文为 <主机名>"。
6. 一切单位、产品、人名虚构；可以写技术名称（Oracle、MySQL、Cisco IOS 风格配置等），不写真实厂商公司名、真实系统名或真实人物。
7. 不许为了通过检查而削弱检查：最终验收不用宽松参数，不登记文件里没有的埋设值，没运行的检查不写成通过。

## 6. 验收

### 6.1 你在 Linux 上自验（每个行业交付前必须全部满足）

在仓库根目录与 `testdata/tools` 下：

```bash
python3 testdata/generators/<行业>.py                                  # 退出码 0
cd testdata/tools
python3 -m fmtkit.validate ../corpus/<行业> --strict                   # 退出码 0；不得用 --allow-incomplete 等宽松参数
python3 -m fmtkit.coverage ../corpus --markdown                        # 本行业"支持但未覆盖"为 0，7 种风险与 ir.md 结构触发全部非 0
python3 -m fmtkit._selftest.windows_check ../corpus/<行业>             # Linux 上只有 openssl 等少数检查会运行，失败必须为 0
```

确定性（换哈希种子再生成一次，逐字节一致）：

```bash
cd <仓库根目录>
PYTHONHASHSEED=1 python3 testdata/generators/<行业>.py
(cd testdata/corpus/<行业> && find . -type f -print0 | sort -z | xargs -0 sha256sum) > /tmp/<行业>.1
PYTHONHASHSEED=2 python3 testdata/generators/<行业>.py
(cd testdata/corpus/<行业> && find . -type f -print0 | sort -z | xargs -0 sha256sum) > /tmp/<行业>.2
diff /tmp/<行业>.1 /tmp/<行业>.2 && echo 两次生成一致
```

Windows 路径合法性（第 3 节第 6 条，文件名与 zip / tar / 7z / rar 成员名都查）：

```bash
cd testdata/tools
python3 -m fmtkit._selftest.winpath_check ../corpus/<行业>              # 退出码 0，"问题 0 个"
```

最后抽查 10 个文件（docx、xlsx、pdf、图片、邮件、配置各至少 1 个），用 `fmtkit.extract` 或直接读取，确认内容真实、无占位文字、无重复段落。

### 6.2 我方在 Windows 上复验（交付后进行，你不用做，但脚本要为此做好准备）

在 Windows 上重新运行你的脚本，然后：`validate --strict` 退出码 0；两次生成逐字节一致；`windows_check` 全部 11 项检查失败 0；人工查看图片里的中文。
Windows 上出现的问题由我方修，或带着复现信息返回给你。

## 7. 交付物

每完成一个行业交付一个压缩包 `duet-<行业>.zip`，保留仓库内路径：

```text
testdata/generators/<行业>.py
testdata/generators/<行业>/...        （如有）
testdata/generators/_lib/...          （如有共享的、与内容无关的工具函数）
reports/<行业>.md                     （该行业的报告，见第 8 节）
```

不要放语料文件（`testdata/corpus/`），也不要放工具包。全部完成后再交一个 `reports/summary.md`：第 0 步回归结果、9 个行业的汇总表、发现的工具包问题与建议修改（diff）。

## 8. 报告格式（中文，如实）

每个行业一份：

- 文件总数与按格式分布；埋设值总数与按实体类型分布；7 种风险与 28 个特征各覆盖的文件数；
- 第 6.1 节各命令的实际输出摘要：validate 汇总行、coverage 中本行业那一行、windows_check 汇总表、确定性比较结果、winpath_check 汇总行；
- 单位画像摘要（部门、系统、人员数量）与文件计划的场景清单；
- 没做到的地方、绕开的工具包缺陷（现象、最小复现、建议的修改），以及你自己不满意的样本。

没做到就写没做到；没运行的检查不要写成通过。
