# fmtkit 完成情况报告（云端 Linux，2026-11-29，第二版）

交付物：`fmtkit-tools.zip`，解压后的 `tools/` 就是 `testdata/tools/`（`fmtkit/` 包、`README.md`、`docs/*.md`）。
本版已经按 `testdata/README.md`、附录 B（01-requirements.md v0.6）和 ir.md 对齐，并对照了桌面端写到一半的代码。

## 1. 结论

- **本版能用**：在云端 Linux 上，selftest、`validate --strict`、coverage 和 12 个模块深度检查全部通过（数字见第 5 节）。
- **对齐**：manifest 字段、28 个特征代码、7 个风险代码、22 个实体类型、测试标记、虚构单位表、体积上限、gaps 规则、
  generator 路径、加密口令放在另一个文件里，这些都取自 testdata/README.md；附录 B 的 106 个条目逐项对照。
- **没有在 Windows 上跑过**。桌面端代码按要求只读盘点，没有执行（执行请求被拒绝，没有重试）。
  桌面端独有的 Windows 交叉验证（.NET OPC、Jet OLEDB、Windows.Data.Pdf、ssh-keygen、bsdtar）在这里无法复现。
- **建议**：在桌面端合并时，以本包为主干，并把桌面端的 RAR 写入器、`readers/` 独立读取器和 Windows 交叉检查移植进来（见第 3 节）。

## 2. 支持矩阵（对照附录 B，共 106 项）

| 状态 | 数量 | 条目 |
|---|---|---|
| 支持 | 90 | 文本与日志 6 项、源代码 16 项、结构化配置 8 项、csv / tsv、docx / docm / xlsx / xlsm / pptx / pptm、xls、et、pdf、png / jpg / bmp / gif / tif、html、mht、eml、msg、zip、tar、gz / tgz、bz2、xz、私钥 PEM / OpenSSH、crt / cer / pem / der、p12 / pfx、known_hosts、authorized_keys、rdp、ovpn、WireGuard、ssh_config、tnsnames、odbc.ini、网络设备配置、二进制、rtf、ipynb、har、Postman、OpenAPI、Terraform、Xshell、SecureCRT、MobaXterm、ncx、drawio、odt / ods / odp、reg、加密文档、sqlite |
| 部分支持 | 9 | doc（最小 Word 97，只有纯文本段落）、webp（只有 VP8L 无损）、7z（纯 Python 写入，不加密，只经本包读取器验证）、ppk（本机无 PuTTY 验证）、jks（本机无 keytool）、finalshell（口令是虚构密文）、vsdx（只经 LibreOffice）、ofd（无 OFD 阅读器验证）、kdbx（只有 KDBX 3.1，无 KeePass 验证） |
| 不支持 | 7 | xlsb、ppt、wps、dps、rar、evtx、mdb |

不支持的理由（也是 `gaps_from_matrix()` 写进 gaps 的文字的要点）：

- **xlsb**：BIFF12 二进制工作簿没有可用的写入器，自行实现后也无法用 Excel 验证。
- **ppt**：PowerPoint 97 二进制记录树没有生成工具，自行实现也无法用 PowerPoint 验证。
- **wps**：WPS 文字二进制格式没有公开规范，也没有 WPS 可供验证。
- **dps**：WPS 演示二进制格式与 ppt 同构，同样无法生成。
- **rar**：RAR 压缩算法不公开，本包没有 RAR 写入器。桌面端有一个只用存储方式的 RAR5 写入器，合并时可以接过来（见第 3 节）。
- **evtx**：分块加 BinXML 模板的二进制格式，带 CRC，没有写入工具，且不允许导出本机真实日志。
- **mdb**：Jet / ACE 格式未公开，没有写入工具。

完整矩阵（含每项的 API 和说明）见 `README.md` 第 6 节，由 `fmtkit.appendix_b.matrix_markdown()` 生成。

## 3. 与桌面端代码的对比与合并取舍

桌面端代码位于 testdata.zip 的 `testdata/tools/`，约 1.8 万行，矩阵为支持 95、部分 2、不支持 9；本包约 3.25 万行，矩阵为 90 / 9 / 7。
两边对"支持"的口径不同：本包把只经自家读取器验证、没有实机验证的格式标为"部分支持"，桌面端把它们标为"支持"。

**本次在本包里采用的做法**（桌面端没有，或本包更符合约定）：

| 方面 | 取舍 |
|---|---|
| manifest 接口 | 采用桌面端的思路：`Manifest(industry)` 自动填 organization 与 generator；`gaps_from_matrix()`；登记前核对（本包 `add(check=True)`，相当于桌面端 `m.save` 的预校验）。保留 `ManifestBuilder` 作为兼容层 |
| 约定 | 两边都按 testdata/README.md；本包集中在 `conventions.py`，validate 额外检查单位表一致、信用代码校验位、generator 文件存在、AWS 示例密钥 |
| 加密口令 | 按 README：口令不进 manifest，作为 credential 埋在另一个文件里；validate 用全部 credential 值作候选口令。`mark_password_reuse()` 自动补 `password_reuse` |
| doc、webp、kdbx | 桌面端标为不支持；本包有最小实现（部分支持） |
| Office 加密 | 桌面端写明"ECMA-376 加密未实现"；本包有 Agile 加密与独立解密器 |
| ppk | 桌面端只支持不加密；本包支持 Argon2id 加密的 PPK v3 |
| 7z | 桌面端依赖 bsdtar；本包另有纯 Python 写入器 `seven_zip_py`（不加密），本机没有 bsdtar 也能生成 |
| 源代码与无扩展名文本 | 本包有 `write_source` / `write_noext` 等专门写入函数 |
| 特征检测 | 本包 `features.py` 检测声明的结构特征是否真的存在，并对未声明的特征报警告 |
| 覆盖统计 | 本包 coverage 加了 ir.md 结构触发表（28 行，映射 §2、§3、§4、§7、§8、§10） |

**建议在桌面端合并时从桌面端接过来的**（本包没有，或桌面端更强；本次没有搬，因为桌面端代码不能在这里运行，搬过来无法验证）：

| 方面 | 理由 |
|---|---|
| RAR5 存储写入器与校验 | 能把 rar 从"不支持"变成"部分支持"，不支持项降到 6 个 |
| `readers/` 独立读取器包 | 与写入器完全分开，适合作为 validate 的第二套核对 |
| Windows 交叉检查 | .NET OPC 校验、Jet OLEDB 读 xls / et、System.Drawing 画中文图片、Windows.Data.Pdf、ssh-keygen、bsdtar |
| `pwhash` / `ciphers` 的已知答案测试 | 口令哈希与加密算法有 KAT，可以补进本包 `crypto_check` |

桌面端的工作没有被丢弃：上面两张表列出了每一项的去向，桌面端原件仍在 testdata.zip 里。

## 4. ir.md 对照

- §3（结构块）：批注、修订、备注、元数据、合并单元格、多行表头、隐藏工作表 / 行列 / 幻灯片 / 文字、OCR 图片、键路径、代码块，
  每一项至少有一个自测样本触发。
- §4（定位）：日志行、压缩包成员与附件名都有样本。
- §8（解析状态）：无文本层 PDF、口令保护、只识别不解析、截断（大表格）都有样本。
- §2、§7、§10：扩展名伪装、嵌套压缩、远程模板、外链图片、UNC 路径、PDF URI / Launch、GBK / GB18030 / UTF-16 编码、GBK 文件名、宏工程都有样本。
- coverage 报告"没有任何文件触发的结构：无"。

## 5. 实际运行结果（云端 Linux：Python 3.13、LibreOffice 24.2、poppler 24.02、openssl 3.0.13）

```
python3 -m fmtkit.selftest --out <scratchpad>/fmtkit-selftest
模块：archive, cfb, crypto, devfiles, docx, images, kdbx, mail, other, pdf, pptx, textfmt, xlsx
[archive selftest] 本机没有 bsdtar，不生成 bsdtar 版 7z 交叉样本（纯 Python 7z 见 devfiles）：找不到支持 --format 7zip 的 bsdtar（libarchive）

模块                文件数    耗时(s)     错误     警告  状态
archive              10     0.02      0      0  通过
cfb                   6     0.28      0      0  通过
crypto               39     2.49      0      0  通过
devfiles             29     0.01      0      0  通过
docx                  2     0.02      0      0  通过
images                9     2.88      0      0  通过
kdbx                  1     0.28      0      0  通过
mail                  4     0.01      0      0  通过
other                 8     0.02      0      0  通过
pdf                   4     0.02      0      0  通过
pptx                  2     0.02      0      0  通过
textfmt              48     0.03      0      0  通过
xlsx                  2     0.06      0      0  通过

validate 结果：
汇总：文件 165 个，埋设值 373：已核验 373（ocr_text 30）；错误 0，警告 0。

确定性检查：166 个文件，两次生成不一致 0 个（其中允许的外部工具/7z 产物 0 个）

自测通过：模块失败 0 个，validate 通过，确定性通过。
EXIT=0
```

```
python3 -m fmtkit.validate <scratchpad>/fmtkit-selftest/corpus/finance-bank --strict
汇总：文件 165 个（2074.1 KB），埋设值 373 个：已核验 373（其中依据 ocr_text 30）；错误 0，警告 0。通过
EXIT=0
```

coverage：覆盖 99 个附录 B 条目（全部 90 个支持项与 9 个部分支持项），7 种风险全部出现；ir.md 结构触发表 28 行全部非 0；"支持但未覆盖"为 0；"不支持"7 项（xlsb、ppt、wps、dps、rar、evtx、mdb）都在 gaps 里。

各模块深度检查（`python -m fmtkit._selftest.<名称>_check`），全部退出码 0：

| 检查 | 结果 |
|---|---|
| textfmt | 447 项，0 失败 |
| pdf | PASS 222，FAIL 0，SKIP 2（pdfminer 读不出 CID 中文；本机无 qpdf） |
| other | 288 项，0 失败 |
| xlsx | 254 项，0 失败 |
| cfb | 90 项，0 失败（含 LibreOffice 打开 doc / xls / et） |
| archive、mail、images、docx、pptx | 全部通过 |
| crypto | 全部通过；openssl 交叉验证通过，ssh-keygen 部分 SKIP（容器里没有） |
| validate_check | 负面用例 56 个全部报出预期类别，--allow-unlisted 降级检查通过；正面用例（23 个文件、41 个埋设值）通过 |
| 变异测试 | 把 363 个埋设值逐个改成文件里没有的值，validate 报出 363 个（另 10 个在口令通知文件里，改了会让解密失败，不参与） |

## 6. 风险与需要在 Windows 上复测的项目

1. **Windows 从未运行**：先跑 `python -m fmtkit.selftest` 和各 `_check`。
2. **images**：PowerShell + System.Drawing 主路径从未运行。Linux 上用的是纯 Python 回退，中文画成占位方块；`ocr_text` 仍是真实文字，但图片本身没有可识别的中文。
3. **7z**：纯 Python 写入的 7z 只经过本包自己的读取器验证，需要用 7-Zip 实测；bsdtar 路径未实测。
4. **实机打开**：没有用 Office、WPS、Outlook、Visio、OFD 阅读器、PuTTY、keytool、KeePass 打开过任何样本；Office 类只经 LibreOffice 打开。
5. **跨平台字节确定性**：同一台机器两次生成逐字节一致；deflate 依赖 zlib 版本，sqlite 文件依赖 sqlite 版本，Windows 上的字节可能不同（内容相同）。
6. **PDF 中文抽取**：poppler、pypdf 能读出；pdfminer.six 读不出默认输出的中文，可用 `PdfBuilder(tounicode=False)`。
7. **docs/*.md** 写于对齐之前，每份开头加了对齐说明，其中的旧写法靠兼容层 `ManifestBuilder` 仍可用；以 README 为准。
8. **合并工作量**：两边的 API 名称不同（例如桌面端 `Generated` 对本包 `Artifact`），合并时行业 agent 只应面对其中一套，建议在合并前定下来。
