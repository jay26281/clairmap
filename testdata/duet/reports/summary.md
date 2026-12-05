# 9 个行业测试语料生成：汇总报告

范围：energy、insurance、securities、manufacturing、internet、media、civil-aviation、education、telecom。本地在做的 finance-bank、government、healthcare 没有动。所有命令在云端 Linux（Python 3.13）上实际运行；Windows 上的第 6.2 节复验没有做，下文凡是只能在 Windows 上验证的项目都写明“未验证”。

各行业的详细统计、验收输出和场景清单见 `reports/<行业>.md`；交付包为 `duet-<行业>.zip`（只含生成脚本、`_lib/` 与该行业报告）。

## 1. 第 0 步：合并后工具包的回归结果

| 命令 | 结果 |
|---|---|
| `python3 -m fmtkit.selftest --out /tmp/duet/fmtkit-selftest` | 13 个模块失败 0；`汇总：文件 166 个，埋设值 375：已核验 375（ocr_text 30）；错误 0，警告 0。`；`确定性检查：167 个文件，两次生成不一致 0 个`；末行 `自测通过：模块失败 0 个，validate 通过，确定性通过。`（本机没有 bsdtar，archive 自测不生成 bsdtar 版 7z 交叉样本，属预期） |
| `python3 -m fmtkit._selftest.archive_check /tmp/duet/archive-check` | 158 项 ok，`结果：全部通过（0 项失败）` |
| `python3 -m fmtkit._selftest.windows_check /tmp/duet/fmtkit-selftest/corpus/finance-bank` | `合计 34 项：失败 0，跳过 10`。只有 openssl 24 项实际运行；7z、tar、ssh-keygen、certutil、.NET Package.Open、System.Drawing、Edge、Windows.Data.Pdf、Jet、RichEdit 因本机没有对应工具跳过，**未验证** |

## 2. 9 个行业汇总

下表数字来自全部返工完成后的统一复跑（9 个行业按顺序各用 PYTHONHASHSEED=1、2 生成两次，再逐个跑 validate、windows_check、winpath_check，最后对 `../corpus` 跑一次 coverage）。

| 行业 | 单位（虚构） | 文件 | 埋设值 | 口令复用组 | 体积 MB | 部门 / 人员 / 系统 | validate --strict | 覆盖条目 / 风险 | 确定性 | winpath 问题 |
|---|---|---:|---:|---:|---:|---|---|---|---|---:|
| energy | 坤舆能源集团 | 147 | 942 | 15 | 2.89 | 9 / 42 / 14 | 错误 0 警告 0 | 100 / 7 | 一致 | 0 |
| insurance | 恒岳人寿 | 148 | 1070 | 14 | 2.93 | 10 / 43 / 17 | 错误 0 警告 0 | 100 / 7 | 一致 | 0 |
| securities | 澄观证券 | 149 | 972 | 19 | 2.64 | 10 / 44 / 16 | 错误 0 警告 0 | 100 / 7 | 一致 | 0 |
| manufacturing | 衡钧智能装备 | 147 | 992 | 20 | 3.02 | 11 / 45 / 16 | 错误 0 警告 0 | 100 / 7 | 一致 | 0 |
| internet | 芃屿网络科技 | 149 | 1048 | 21 | 2.84 | 9 / 46 / 17 | 错误 0 警告 0 | 100 / 7 | 一致 | 0 |
| media | 泱声广电传媒 | 149 | 987 | 20 | 2.83 | 10 / 45 / 16 | 错误 0 警告 0 | 100 / 7 | 一致 | 0 |
| civil-aviation | 穹翼航空 | 147 | 984 | 17 | 3.05 | 11 / 48 / 15 | 错误 0 警告 0 | 100 / 7 | 一致 | 0 |
| education | 临澜理工大学 | 149 | 1055 | 19 | 2.99 | 9 / 44 / 16 | 错误 0 警告 0 | 100 / 7 | 一致 | 0 |
| telecom | 九域通信 | 148 | 1098 | 20 | 2.87 | 9 / 46 / 15 | 错误 0 警告 0 | 100 / 7 | 一致 | 0 |
| **合计** | | **1333** | **9148** | | **26.07** | | | | | |

共同情况：

- 每个行业生成脚本退出码 0，末行“数量与篇幅下限：全部满足”（`_lib/quota.py` 按 README 第 2 节逐项检查）。外部单位每个行业 5 家以上；22 种实体每种至少 3 个（education 最少的一类是 3 个，其余行业都 ≥4）；代码文件 15 种语言。
- coverage：9 个行业每行“覆盖条目数”都是 100、“覆盖风险类型数”都是 7；`没有任何文件触发的结构（0）：无`；xlsb、ppt、wps、dps、evtx、mdb 6 项工具包不支持，每个行业登记为 gaps，没有生成。
- windows_check：每个行业 `合计 18 项：失败 0，跳过 10`。Linux 上只有 openssl 8 项实际运行，另外 10 项**未验证**，需要第 6.2 节在 Windows 上复验。图片里的中文在 Linux 回退后端上画成方块，`ocr_text` 取自 `meta["ocr_lines"]`，没有人工看图。
- 工具包：每次验收后 `sha256sum -c /home/user/tools.sha256` 全部一致，`testdata/tools/` 源码没有改动。工具包运行时会在 `testdata/tools/.fmtkit-cache/` 写密钥缓存（工具包自身行为），未打包。
- 抽查与全量扫描：每个行业抽查 11–17 个文件（docx、xlsx、pdf、图片、邮件、配置都有），需求列出的 6 个占位词全量扫描命中 0，同一行业内跨文件重复的中文长句 0。

## 3. 过程中的问题与返工（如实说明）

1. **跨行业换名式改写。** energy 由主会话完成后，其余 8 个行业由并行的子任务各自编写。全部交付后我把 9 个行业的 manifest 与抽取文本互相比对，发现 8 个行业都有一批 `scenario`（以及少量正文、注释、表头）是照着 energy 或先完成的行业换单位名、系统名写的：问题条目共 336 条（insurance 10、securities 41、manufacturing 35、internet 14、media 64、civil-aviation 83、education 49、telecom 40），其中大部分是场景相似度（difflib ratio）超过 0.7，其余是去掉数字和英文后与先完成行业相同的正文句（insurance 的 10 条里多数是二进制乱码），civil-aviation 有 3 句与 energy 一字不差。这违反需求第 5 节第 1 条，已经全部按本行业业务重写并重新验收、重新交付，各行业报告第 3 节写明了初稿的条数。
   - 返工后复查：场景相似度 > 0.7 为 0；跨行业相同的中文长句只剩 4 条，都是工具包写出的 OLE/VBA 二进制结构被解码成的乱码汉字（见 4.6）；另有各行业 Excel 风格截图里工具包自己画的菜单栏文字。
   - 未改变的部分：9 个行业要满足同一套数量下限和 100 个附录 B 条目的覆盖，所以文件清单在“格式 × 凭据类型”的分布上仍然大体相似（每个行业都有 bastion 私钥、tfvars、known_hosts、kdbx 这一类文件），但每个文件的场景、正文和埋设值都是本行业的。
   - 检查脚本：`notes/xcheck.py`（只读，9 个 manifest 都在时运行），不在交付包里。
2. **并行子任务共用临时目录出过两次事故。** 一个子任务误运行了另一个子任务改过的临时脚本，把 `testdata/corpus/manufacturing/` 清空过一次；另一次是 wip 备份脚本被别的子任务改写，备份短暂不完整。两次都只影响生成产物或备份，不影响生成脚本本身；manufacturing 已重新生成并在最终统一复跑中通过全部验收。
3. **为绕开工具包缺陷而偏离画像的地方。** 因为 4.3 的掩码误报，manufacturing、education、internet、insurance 的网络设备接口改用 /24（画像里的 /22、/20、/16 只在文档和拓扑里出现）；civil-aviation 的 pfx 口令是为避开 4.5 专门挑过的。

## 4. 工具包问题与建议修改（diff 由你方合并）

以下问题都在生成脚本里绕开了，工具包没有改动。“已验证”只指在 scratchpad 里的工具包副本上试过，写明了试到哪一步。

### 4.1 `write_properties` 转义后，抽取端不反转义（energy 发现，9 个行业都遇到）

- 现象：值里的 `! = : #` 被写成 `\!` 等，中文写成 `\uXXXX`，`extract._extract_text` 对 `.properties` 不做反转义，`Manifest.add(check=True)` / validate 找不到埋设值。
- 最小复现：

  ```python
  from fmtkit import textfmt as T, extract as X
  a = T.write_properties([("db.password", "Rtdb!Kunyu88")])
  print("Rtdb!Kunyu88" in "\n".join(X.extract(a.data, "a.properties").texts))   # False
  ```

- 绕开：各行业改用 `write_text(..., ext="properties")` 手写，值不转义。
- 建议（副本上验证：复现变为 True，`\uXXXX` 与 `a\=b\:c\#d` 能还原；未跑完整自测）：

```diff
--- a/fmtkit/extract.py
+++ b/fmtkit/extract.py
@@ -4188,6 +4188,19 @@
             ex.add(b.decode("utf-8", "replace").rstrip("\x00"))
     if "&" in text and kind not in ("xml", "drawio", "html"):
         ex.add(html.unescape(text))
+    if low.endswith(".properties") and "\\" in text:
+        ex.add(_properties_unescape(text))
+
+
+def _properties_unescape(text: str) -> str:
+    """按 java.util.Properties.load 规则反转义（\\uXXXX、\\t \\n \\r \\f、其余 \\x → x，行尾 \\ 续行）。"""
+    text = re.sub(r"\\\r?\n[ \t\f]*", "", text)
+    def rep(m):
+        c = m.group(1)
+        if c.startswith("u"):
+            return chr(int(c[1:], 16))
+        return {"t": "\t", "n": "\n", "r": "\r", "f": "\f"}.get(c, c)
+    return re.sub(r"\\(u[0-9a-fA-F]{4}|.)", rep, text)
 
 
 def _xml_bytes(data: bytes) -> bytes:
```

### 4.2 `PdfBuilder.wrap`：keep 子串比整行还宽时被静默按字符折断（media 发现）

- 现象：表格单元格里的长 URL、长主机名（11pt 正文里约 100 字符的推流地址也会）被硬折，抽取后不连续，只在核验时报“找不到”。
- 最小复现：

  ```python
  from fmtkit.pdf import PdfBuilder; from fmtkit import extract as X
  u = "rtmp://push.live.yangsheng-media.example/live/marathon-cam01?auth_key=1790000000-0-0-0a1b2c3d4e5f"
  b = PdfBuilder(); b.table([["机位", "推流地址"], ["1", u]], col_widths=[60, 200], size=10, keep=[u])
  print(u in "\n".join(X.extract(b.build().data, "a.pdf").texts))   # False
  ```

- 绕开：长值放正文段落，字号 9–10pt。
- 建议（副本上验证：复现改为抛 ValueError，放得下的 keep 不受影响，`python3 -m fmtkit.selftest` 自测通过）：

```diff
--- a/fmtkit/pdf.py
+++ b/fmtkit/pdf.py
@@ -791,6 +791,8 @@
                 cur_w += tw
                 continue
             # 单个单元比整行还宽：按字符硬折
+            if t in keep:
+                raise ValueError("keep 子串 %r 宽 %.1fpt，超过可用行宽 %.1fpt，无法保持连续" % (t, tw, avail))
             for ch in t:
                 cw = text_width(ch, size, font)
                 if cur and cur_w + cw > avail + 0.01:
```

### 4.3 短于 /24 的点分子网掩码被 validate 当成非保留公网地址（manufacturing、insurance、internet、education 都遇到）

- 现象：`write_huawei_vrp` / `write_h3c_comware` / `write_fortigate` 把 `/22`、`/16` 接口写成 `255.255.252.0`、`255.255.0.0`；`conventions.allowed_special_ipv4` 只放行 `255.255.255.0/24`，`--strict` 报 `fictional | 正文中出现非保留的地址：IPv4 255.255.252.0`。工具包自己生成的设备配置因此过不了严格验收。
- 最小复现：

  ```python
  from fmtkit import ids
  print([ids.ip_allowed(a) for a in ("255.255.255.0", "255.255.252.0", "255.255.0.0")])   # [True, False, False]
  ```

- 绕开：设备接口一律用 /24 或更长前缀。
- 建议（只验证了判断表达式：255.255.252.0、255.255.0.0 判为掩码，10.81.100.1、203.0.113.17、255.0.255.0 不是；未在副本上跑 validate 或自测）：

```diff
--- a/fmtkit/validate.py
+++ b/fmtkit/validate.py
     for m in _IPV4_RE.finditer(corpus):
         a = m.group(1)
+        n = int.from_bytes(bytes(int(x) for x in a.split(".")), "big")
+        if a.startswith("255.") and (n | (n - 1)) == 0xFFFFFFFF:   # 连续的点分子网掩码，如 255.255.252.0
+            continue
```

### 4.4 `features._UNC` 把 Win32 设备命名空间 `\\.\...` 当成 UNC 路径（securities 发现）

- 现象：VBS 里常见的 `GetObject("winmgmts:\\.\root\cimv2")` 触发“具备特征 unc_path 但未声明”警告；按提示声明又等于把不指向网络共享的文件登记成 UNC 外链。
- 最小复现：

  ```python
  import re
  _UNC = re.compile(r"\\\\[A-Za-z0-9_.\-]+\\[^\s\"'<>|]+")      # features.py 第 36 行
  print(bool(_UNC.search(r'GetObject("winmgmts:\\.\root\cimv2")')))   # True，应为 False
  ```

- 绕开：改用等价的 `GetObject("winmgmts:")`。
- 建议（未在副本上验证）：

```diff
--- a/fmtkit/features.py
+++ b/fmtkit/features.py
@@ -36 +36 @@
-_UNC = re.compile(r"\\\\[A-Za-z0-9_.\-]+\\[^\s\"'<>|]+")
+_UNC = re.compile(r"\\\\(?![.?]\\)[A-Za-z0-9_.\-]+\\[^\s\"'<>|]+")
```

### 4.5 `extract._extract_p12` 不校验 PKCS#12 MAC，错误口令约 1/256 被当作已解开（civil-aviation 发现）

- 现象：validate 用 manifest 里所有 credential 作候选口令逐个试；AES-CBC 去填充碰巧合法时 `ex.decrypted = True`，随后报“解密后的 SafeContents DER 错误”，真正的口令排在后面没被试到。civil-aviation 实际撞上两次；对同一 pfx 试 3000 个错误口令有 7 个被误接受。候选越多越容易撞。
- 最小复现（用 civil-aviation 语料里的 pfx，正确口令 `Pss#Pfx2025iis`）：

  ```python
  from fmtkit import extract as X
  data = open("../corpus/civil-aviation/证书/pss-agent/agent-portal-iis.pfx", "rb").read()
  e = X.extract(data, "x.pfx", "wrong-348")
  print(e.decrypted, e.issues[:1])   # True [('der', 'x.pfx：解密后的 SafeContents DER 错误：非法长度编码')]
  ```

- 绕开：离线挑选一个让其他候选都解不开的 pfx 口令（靠运气，候选列表一变可能复发，脚本里有注释）。
- 建议（最小改法；更彻底是先校验 MacData。副本上验证：3000 个错误口令误接受 7→0，正确口令仍能解开，civil-aviation 与 energy 的 validate --strict 仍通过；未跑完整自测。副作用：真有 DER 损坏时会报成“无法解开”）：

```diff
--- a/fmtkit/extract.py
+++ b/fmtkit/extract.py
@@ -4508,7 +4508,8 @@
                 plain = _pbes2_decrypt(alg, encc, ex.password)
                 strs, err = der_strings(plain)
                 if err:
-                    ex.issue("der", "%s：解密后的 SafeContents DER 错误：%s" % (name, err))
+                    # CBC 去填充碰巧合法（约 1/256）时，错误口令也会走到这里
+                    raise ValueError("解密结果不是合法 DER，口令很可能不对：%s" % err)
                 ex.add(*strs)
                 okc += 1
         ex.decrypted = True
```

### 4.6 xls / et（以及 doc、xlsm 的 OLE/VBA 流）在结构化解析之后仍做二进制字符串扫描，抽出乱码汉字（insurance 发现）

- 现象：`extract.py` CFB 通用扫描段对 `Workbook` / `Book` 流仍调用 `scan_strings(sdata, 3)`，按奇数字节对齐解 UTF-16LE，DBCELL 行偏移被解成“瀀瀀瀀……”这类连续汉字。两个无关的 xls/et 只要行长相同就抽出同一句乱码；doc 与 xlsm 的 OLE/VBA 结构同样会产生乱码行，跨行业比对里剩下的 4 条“相同句子”都是这种乱码。validate 不受影响，但抽取文本混入噪声。
- 最小复现：

  ```python
  from fmtkit import xls, extract as X
  import re
  a = xls.xls_workbook(sheets=[{"name": "S", "rows": [["a%d" % i, "b", "c", "d", "e", "f", i, "g"] for i in range(40)]}])
  print(bool(re.search(r"[一-鿿]{8,}", "\n".join(X.extract(a.data, "t.xls").texts))))   # True
  ```

- 绕开：insurance 让两份表的行长不同；乱码本身仍在抽取文本里。
- 建议（没有写 diff）：BIFF 记录解析成功时 Workbook/Book 流不再做 `scan_strings`，或只做 0 对齐的 UTF-16LE 扫描；VBA/OLE 目录流同理。

### 4.7 xlsx 平铺文本变体里相邻单元格无分隔，邮箱后接字母开头的单元格被误报（internet 发现）

- 现象：`extract.xml_texts` 的“全部文本节点直接拼接”变体同样作用于 SpreadsheetML 的 `<c>` / `<si>`，validate 的邮箱正则把下一个单元格的字母吃进域名，报 `正文中出现非保留的地址：邮箱域名 pengyu-tech.examplepengyu`。
- 最小复现：

  ```python
  from fmtkit.ooxml.xlsx import XlsxBuilder
  from fmtkit import extract as X
  import re
  b = XlsxBuilder(); b.add_sheet("s", [["邮箱", "账号"], ["a@corp.example", "PENGYU\\a"]])
  print(re.findall(r"corp\.example\w*", "\n".join(X.extract(b.build().data, "t.xlsx").texts)))   # ['corp.examplePENGYU', 'corp.example']
  ```

- 绕开：调整列顺序，让邮箱后面跟数字开头的列。
- 建议（副本上验证：复现变为两个 `corp.example`，internet 语料 1048 个埋设值全部核验、0 警告；未跑工具包自测，也未查其他行业）：

```diff
--- a/fmtkit/extract.py
+++ b/fmtkit/extract.py
         tag = _local(el.tag)
         if tag in _BLOCK_TAGS:
             blocky.append("\n")
+        if tag in ("c", "si") and flat:   # SpreadsheetML 单元格 / 共享字符串：平铺变体也要分隔
+            flat.append("\t")
```

### 4.8 使用中遇到、但不算缺陷的情况

- TIFF 默认不压缩，800 像素宽的扫描件就超过单文件 2 MB；各行业临时 `set_tiff_compression("lzw")`。
- `opsfmt.write_ovpn(key=True)` 会在内部 `.strip()` 处抛 AttributeError；文档写明只接受 PEM、None、False，属调用方用错，但报错不直观。
- 带 `charset="gbk"`、base64 正文的 eml 不能声明 `non_utf8_encoding`：validate 按整封邮件原始字节判为 UTF-8。
- 华为 VRP、H3C Comware、FinalShell 的口令密文是工具包生成的格式正确的虚构密文（meta 中 real=False），不能被真实算法解开；因此这类配置没有声明弱口令风险。
- 7z 只能用不加密的 `seven_zip_py`，rar 只有存储方式，加密压缩包只有 ZipCrypto zip 一种；各行业 KeePass 库和 SQLite 缓存体量偏小。
- spot2 抽查脚本用 manifest 的 `password` 字段解密，但 manifest 不保存该字段，抽查加密 PDF、kdbx 时显示 0 段文本；这些文件的埋设值由 validate 用其他文件里登记的口令核验过。

## 5. 没有做到的

- 第 6.2 节 Windows 复验（windows_check 的 10 项、GDI+ 中文渲染、Python 3.15 运行）没有做，需要你方在 Windows 上重新运行脚本后确认。
- 附录 B 的 xlsb、ppt、wps、dps、evtx、mdb 工具包不支持，未生成。
- 各行业代码样本只检查了行数（≥80 行），没有编译或运行。
- 4.3、4.4、4.6 的建议没有在补丁版工具包上完整验证；4.1、4.5、4.7 只做了部分验证，4.2 跑过完整自测。
