# 测试数据修复与复核需求（2026-11-29）

## 1. 背景与任务

clairmap 是一款本地加密资料库与风险分析工具。它用 12 个行业的**虚构**测试资料评测解析、抽取和风险规则。
每个行业有一个生成脚本，用格式工具包 fmtkit 生成该行业的全部样本文件和标注 `manifest.json`。标注就是评测的标准答案。

目前的状态：

| 行业 | 生成方 | 机器检查 | 人工复核 |
|---|---|---|---|
| energy、insurance、securities、manufacturing、internet、media、civil-aviation、education、telecom（9 个） | Claude duet | Windows 上全部通过 | 已复核：blocker 11、major 69、minor 126（`review/findings/`） |
| finance-bank、government、healthcare（3 个） | 本地 | Windows 上全部通过 | **未复核** |

另外，工具包已经修改了风险标签的判定规则，并修复了一批缺陷（第 3 节）。按现行规则，部分旧标注会被 validate 报错。

本轮请完成两项任务：

- **任务 A：修复 9 个 duet 行业。**
  - 逐条处理 `review/findings/<行业>.json`：blocker 与 major 全部修掉；minor 修掉或写明不改的理由。
  - 让每个行业通过现行 validate 与第 7 节的全部验收。
- **任务 B：复核并修复 3 个本地行业。**
  - 先按 `review-rubric.md` 复核，把结果写成 `review/findings/<行业>.json`。
  - 再按任务 A 的同一标准修复。

**交付物是修改后的生成脚本和报告，不是语料**（第 8 节）。我方收到后会在 Windows 上重新生成并复验。

## 2. 压缩包内容

| 路径 | 用途 |
|---|---|
| `testdata-fix-requirements.md` | 本文件 |
| `review-rubric.md` | 复核细则：任务 B 照此复核；9 个行业的 findings 也是照此产生的 |
| `review/findings/<行业>.json`、`.md`、`README.md` | 9 个行业的复核结果，每条带 `id`（如 `energy-03`）；`.md` 是易读版，`README.md` 是汇总 |
| `review/cross-industry-evidence.json` | 自动扫描到的跨行业相同句子与相似场景，12 个行业都有，复核和修复时都要逐条看 |
| `baseline/` | 用现行工具包对现有 12 个语料跑 `validate --strict` 的结果，即本轮的起点（`baseline/summary.md`） |
| `testdata/README.md` | 虚构数据规则、manifest 格式、28 个特征代码、7 个风险代码及其**判定口径**、22 个实体类型、虚构单位表 |
| `testdata/generators/README.md` | 数量下限（第 2 节）、内容要求（第 3 节）、验收（第 4 节）、行业画像（第 6 节） |
| `testdata/generators/` | 12 个行业的生成脚本（`<行业>.py`、`<行业>/`）与共享的 `_lib/`。**这是你要修改的东西** |
| `testdata/reports/<行业>.md` | 3 个本地行业的作者报告 |
| `testdata/duet/reports/<行业>.md`、`summary.md` | 9 个 duet 行业的作者报告与汇总 |
| `testdata/tools/` | fmtkit 工具包（README、源码、自测），已在 Windows 上验证。**不要修改** |
| `docs/requirements/01-requirements.md` | 需求清单 v0.6，附录 B 是格式清单 |
| `docs/specs/ir.md`、`docs/specs/ontology.md` | 文档中间表示与实体本体（结构特征、实体类型的出处） |
| `scripts/peek.py` | 查看一个语料文件的 manifest 条目与抽取文本（`--ref` 看参考语料） |
| `scripts/hash_corpus.py` | 确定性检查：列出并比较两次生成的 sha256，Linux / Windows 通用 |
| `scripts/check_findings.py` | 检查 findings 文件的结构与路径 |
| `scripts/xindustry.py` | 跨行业重复扫描：相同句子与相似场景 |
| `reference/corpus/<行业>/` | 现有 12 个语料，是在 Windows 上生成的"修改前"版本。图片里的中文是真实字形。**只读参考，不要交回** |

## 3. 工具包相对 duet 那一轮的变化（先读）

### 3.1 风险标签规则（validate 现在会报错）

判定口径以 `testdata/README.md` 风险代码表为准，要点如下：

- **`risks` 可以为空。** 不含 7 种风险的文件 `risks` 留空，作为评测误报的反例，不得为凑数贴不相符的标签。以前 validate 要求非空，这是很多错标的根源。
- **`external_reference_honeytoken`** 要求文件声明并真的具备外链类特征：`external_template`、`external_image`、`unc_path`、`pdf_uri_action`、`pdf_launch_action`。
  - 只出现主机名、域名或 URL 文本的，不算外链。
  - 加密文件、证书、p12 不算外链。
- **`bulk_pii_exposure`** 要求文件里至少 10 个不同的个人标识（手机号、有效身份证号、通过 Luhn 校验的银行卡号、邮箱）。图片按 `ocr_text` 统计。
  - 例外：人员名单类大表格声明 `large_table`，并埋设 ≥ 3 个个人信息值，也可以。
- **`plaintext_credential`** 要求文件里能直接读到口令、私钥、访问密钥或带口令的连接串，并按 credential / private_key / access_key / connection_string 埋设。
  - 口令保护的 p12、加密文档本身不算。它们的口令如果在别处出现，标 `password_reuse`；否则 `risks` 可以为空。

`baseline/summary.md` 列出了按新规则报错的文件：

- 12 个行业的 12,613 个埋设值全部核验通过；
- 共 350 条错误，全部是风险标签（`risk`）类，每个行业 23–37 条；
- 主要是证书、hosts、known_hosts、代码里的 URL 被标成外链蜜标，以及不足 10 人份的文件被标成批量个人信息。

注意：报错的只是机器能判定的部分，没报错不等于标签合理（第 6 节第 6 条）。

### 3.2 抽取与检测的修正（以前要绕开的，现在可以直接写）

| 修正 | 现在的行为 | 以前的绕法（可以保留，也可以改回直接写法） |
|---|---|---|
| p12 / pfx 私钥 | 用口令解开 pkcs8ShroudedKeyBag，私钥以 PEM 块出现在抽取文本中（与 `openssl pkcs12 -nodes` 相同）。可以埋设 `private_key`，值写 `-----BEGIN PRIVATE KEY-----` | 不埋私钥，或把风险改成别的 |
| `.reg` 字符串值 | 去掉 `\\`、`\"` 转义后可检索。UNC 按原值 `\\fs01.<域名>\share` 埋设，类型 url，并声明 `unc_path` | 改埋主机名 |
| UNC 检测 | `\\.\`、`\\?\` 设备路径不算 UNC；前面紧跟字母、数字、冒号的双反斜杠也不算（如 `C:\\x`、`HKLM\\SOFTWARE`、JSON 里的 `"D:\\a\\b"`）；JSON 转义的 `\\\\host\\share` 仍识别为 UNC | 把路径改成正斜杠 |
| 宏文档 | doc / xls / docm / xlsm 的 VBA 源码解压后出现在抽取文本中，不再扫描压缩流里的乱码（以前偶尔会拼出假邮箱） | 改写注释 |
| 表格单元格 | xlsx、docx、ODF 的相邻单元格与段落之间加分隔，`coredb-dr1` 和 `10.12.64.11` 不再粘成 `110.12.64.11` | 主机名不以数字结尾 |
| JSON 里的 PEM | `\n` 转义的 PEM 还原成多行，不再报 base64 错误 | 换成别的凭据 |
| `.properties` | 按 `Properties.load` 反转义（`\uXXXX`、`\=`、续行） | — |
| 子网掩码 | 点分掩码（`255.255.252.0`）不再被当成公网地址 | — |
| PKCS#12 口令 | 核对 MacData，错误口令不会被误当成解开 | — |
| PDF 表格 keep | `keep` 指定的子串在一行里放不下时报错，不再静默折断 | — |

### 3.3 写入器的新能力

- `images.login_screen(..., org=..., footer=...)`：两者同时给出时，`footer` 写在页脚，`org` 画在品牌区系统名称上方，两者都进入 `ocr_lines`。以前 `org` 会被丢掉。
  因此，凡是同时传了两者的登录截图，重新生成后都会与 `reference/corpus/` 不同，manifest 里的 `ocr_text` 也随之变化，这是预期的。
  例如 government 的 `截图/视频会议MCU管理登录页.jpg`。
- `sshkeys.known_hosts` / `crypto.known_hosts`：条目可写 `{"hosts": ..., "key": ..., "hashed": True/False}`，逐条决定是否哈希。适合"早先哈希过、后来手工追加了明文 IP"这种混合文件。

## 4. 运行环境与跨平台要求

脚本最终会在 Windows 10（Python 3.15）上重新运行。你在哪个系统上做都可以，但脚本必须在 Linux 和 Windows 上结果一致：

1. **只用 Python 标准库与 fmtkit。**
   - 不调用任何外部程序（不用 `subprocess`、`os.system`），不联网，不 `pip install`。
   - 语法兼容 Python 3.9–3.15。
2. **压缩包写法：** 7z 用 `archive.seven_zip_py`，不要用 `archive.seven_zip`（它依赖 bsdtar）；rar 用 `archive.rar_store`。
3. **图片：**
   - 用默认 `backend="auto"`。在 Linux 上会回退到纯 Python 实现，中文画成方块，这是预期的。
   - `ocr_text` 一律取 `art.meta["ocr_lines"]`。
   - 要看图上的中文，用 `reference/corpus/`（Windows 上生成），或在 Windows 上生成。
4. **只写字节：** 所有文件经 fmtkit 的 `Artifact` / `save` 或 `Path.write_bytes` 写出，不用文本模式 `open(..., "w")`。需要 CRLF、GBK、UTF-16 时显式编码。
5. **确定性，且与哈希种子无关：**
   - 不遍历 `set` 或由 `set` 推出的序列而不排序；目录遍历结果先排序。
   - 不用 `time`、`datetime.now()`、`uuid4`、`os.urandom`、`random` 模块级函数。
   - 一个文件一个种子：`random.Random("<行业>/<相对路径>")`。
6. **路径对 Windows 合法**（文件名与压缩包成员名都算）：
   - 不含 `< > : " \ | ? *` 与控制字符，不以空格或点结尾；
   - 不用 Windows 保留名（`CON`、`PRN`、`AUX`、`NUL`、`COM1`–`COM9`、`LPT1`–`LPT9`，带不带扩展名都算）；
   - 同一目录下不能有只差大小写的两个名字；
   - 相对行业目录的路径不超过 120 个字符。
7. **路径基于 `__file__`：** 从任何当前目录运行结果都一样；重建目录前核对路径确实以 `testdata/corpus/<行业>` 结尾。
8. **不依赖区域设置：** 日期、星期、月份名直接写出字符串。

跨平台的字节差异只允许出现在 deflate（zlib 版本）和 sqlite 文件上，内容必须相同。

## 5. 工作顺序

**第 0 步：解包并回归工具包。** 结果写进 `fix-summary.md`。

```bash
cd testdata/tools
python -m fmtkit.selftest --out <临时目录>/fmtkit-selftest     # 输出目录名必须是 fmtkit-selftest
python -m fmtkit._selftest.validate_check
```

**第 1 步：建立基线。** 逐个行业运行 `python testdata/generators/<行业>.py`，再运行 `validate --strict`，与 `baseline/` 对照。
若与基线不一致（不是只多了第 3 节规则带来的报错），先查清原因，写进报告。

还可以用 `scripts/hash_corpus.py` 把刚生成的语料与 `reference/corpus/<行业>` 逐字节比较：
- 在 Windows 上，除第 3.3 节提到的登录截图及其 manifest 外，应当完全一致（我方已用 government 验证：146 个文件中只有这两处不同）。
- 在 Linux 上，图片、deflate 压缩的文件和 sqlite 文件字节会不同，这是第 4 节允许的差异。

**第 2 步：复核 3 个本地行业（任务 B 前半）。**
- 按 `review-rubric.md` 复核，写出 `review/findings/{finance-bank,government,healthcare}.json`，并通过 `scripts/check_findings.py`。
- 复核在动手修改这 3 个行业之前完成；findings 写完后不再修改。

**第 3 步：逐个行业修复。** 12 个行业都要做，建议先 9 个后 3 个。可以用子 agent 并行，但每个行业由一个人负责到底。每个行业：

1. 读 findings（`.md` 易读版）和原报告，再把该行业在 `review/cross-industry-evidence.json` 里的条目过一遍；
2. 按第 6 节逐条修改生成脚本；
3. 重新生成，用 `scripts/peek.py` 打开改过的文件，确认修好了，再登记到报告的"修复记录"；
4. 按第 3.1 节复查**全部文件**的风险标签，不只是 findings 点到的文件；
5. 按第 7 节验收，写报告。

**第 4 步：跨行业扫描。** 12 个行业全部重新生成之后运行：

```bash
python -I scripts/xindustry.py testdata/tools testdata/corpus finance-bank,energy,insurance,securities,government,manufacturing,internet,media,civil-aviation,education,healthcare,telecom <输出>.json
```

`shared_sentences`（多个行业出现的同一句）与相似度 ≥ 0.65 的 `similar_scenarios` 要逐条处理：
- 属于"照抄换名"的，改掉；
- 属于"同一种格式自然相似"的（如证书链、工具会话文件），在 `fix-summary.md` 里写明判断。

**全程不要修改 `testdata/tools/`。** 遇到工具包缺陷时在脚本里绕开，并在 `fix-summary.md` 里写明现象、最小复现和建议的修改（贴 diff，由我方合并）。

## 6. 修复要求

1. **以 findings 的 `id` 为单位逐条处理。**
   - blocker 与 major 必须修。
   - minor 修掉，或写明不改的理由。
   - findings 给了两种修法的，任选其一，并写明选了哪种。
2. **修复不是删除。**
   - 不能靠删文件、删埋设值、删特征来"修"内容问题。
   - 只有标注本身错了（文件里确实没有该结构或该值）时，才删除或改正这条标注。更好的做法是让文件真的具备它。
   - 删了文件或标注之后，第 8 条的下限仍须满足，并在修复记录里写明。
3. **照抄换名的文件要重写**成本行业自己的业务内容：场景、正文、数字、人名、句式都要变，不是替换几个词。改完用第 4 步的扫描确认。
4. **循环模板的日志与表格**要按本行业业务重写事件序列（真实的操作、告警、交易、工单），时间线与其他文件一致。
   周期性统计行可以有，但不能占日志的大半。
5. **实体一致性。**
   - 一个单位只有一个统一社会信用代码和一个收款账号；人员岗位与通讯录一致；事件时间线前后一致。
   - 改一处，就要查所有引用该实体的文件。
6. **风险标签按第 3.1 节与 `testdata/README.md` 的判定口径逐个文件复查**，不合口径的改掉。
   - 没有风险的文件，`risks` 留空。
   - 7 种风险每种 ≥ 4 个文件的下限仍要满足。不够时，补"真的具备该风险"的文件或内容，不能贴标签凑数。
7. **埋设值的类型要对。**
   - 口令用 credential，哈希用 password_hash；host、ip、domain、url 区分清楚；人名用 person，单位用 organization。
   - known_hosts 的哈希主机条目在 note 里写"明文为 <主机名>"。
   - 加密文件的口令作为 credential 埋设在另一个文件里，note 写"用于打开 <路径>"。
8. **数量下限与覆盖**（`testdata/generators/README.md` 第 2 节）修复后仍须全部满足。
9. **文件路径保持稳定。** 除非 finding 要求或改写内容需要，不改路径。改了的，在修复记录里写"旧路径 → 新路径"。
10. **只改该行业自己的脚本。** 改共享的 `testdata/generators/_lib/` 时，用到它的行业都要重新验收。
11. **一切虚构。** 不写真实厂商的公司名、真实系统名或真实人物（telecom 的 findings 里就有一处真实厂商名）。域名与地址只用保留范围（`testdata/README.md` 第 3 条）。
12. **不得削弱检查。**
    - 最终验收不用宽松参数。
    - 不登记文件里没有的埋设值。
    - 没运行的检查不写成通过。

## 7. 验收（每个行业交付前全部满足）

在 `testdata/tools` 下运行（Windows 用 `python`，Linux 用 `python3`，路径分隔符按系统写）：

| # | 命令或检查 | 通过条件 |
|---|---|---|
| 1 | `python ../generators/<行业>.py` | 退出码 0 |
| 2 | `python -m fmtkit.validate ../corpus/<行业> --strict` | 退出码 0，错误 0、警告 0。不得用 `--allow-incomplete`、`--allow-unlisted`、`--skip-unavailable`、`--no-generator-check` |
| 3 | 确定性：`PYTHONHASHSEED=1` 与 `=2` 各生成一次，用 `scripts/hash_corpus.py` 比较（用法见脚本开头） | "两次生成一致" |
| 4 | `python -m fmtkit._selftest.winpath_check ../corpus/<行业>` | "问题 0 个" |
| 5 | `python -m fmtkit.coverage ../corpus --markdown` | 本行业"支持但未覆盖"为 0；7 种风险、ir.md 结构触发表全部非 0 |
| 6 | `python -m fmtkit._selftest.windows_check ../corpus/<行业>` | 失败 0（在 Linux 上只有少数检查会运行）；跳过项写进报告并说明原因 |
| 7 | 修复记录 | 该行业每个 finding 都有一行；blocker 与 major 全部"已修"，并写了验证方式 |
| 8 | 仅任务 B 的 3 个行业：`python -I scripts/check_findings.py review/findings/<行业>.json` | "通过" |
| 9 | 抽查 10 个文件（docx、xlsx、pdf、图片、邮件、配置各至少 1 个），重点抽改过的文件 | 内容真实、无占位文字、无重复段落 |

12 个行业都完成后，第 5 节第 4 步的跨行业扫描结果写进 `fix-summary.md`。

我方复验：收到后在 Windows 上重新生成，并重跑第 1–6 项（windows_check 会运行全部 11 类检查）；人工查看图片；抽查修复记录。问题会带着复现信息返回给你。

## 8. 交付物

一个压缩包 `testdata-fix-result.zip`，保留仓库内路径：

```text
testdata/generators/<行业>.py              （12 个行业，未改的也放进去，便于整体复验）
testdata/generators/<行业>/...             （如有）
testdata/generators/_lib/...               （如有）
testdata/reports/<行业>.md                 （12 份报告，格式见第 9 节）
testdata/reports/fix-summary.md            （本轮汇总）
review/findings/finance-bank.json          （任务 B 的复核结果，写完后未改）
review/findings/government.json
review/findings/healthcare.json
```

- 不要放语料（`testdata/corpus/`、`reference/`），也不要放工具包。
- 如果想先交一部分，可以每完成一个行业交一个 `fix-<行业>.zip`，路径规则相同，最后再交 `fix-summary.md`。

## 9. 报告格式（中文，如实）

**每个行业一份 `testdata/reports/<行业>.md`。**
9 个 duet 行业以 `testdata/duet/reports/<行业>.md` 为底稿，3 个本地行业以 `testdata/reports/<行业>.md` 为底稿。
底稿里的数字和命令输出全部更新为本轮最终结果，再加两节：

1. **修复记录**：每个 finding 一行。

   | id | severity | 处理 | 改了什么（脚本文件与函数） | 怎么验证的 |
   |---|---|---|---|---|
   | energy-01 | blocker | 已修 | `energy/e_office.py` 的 `security_plan()`：表 1 改为两行表头 | peek 看到两行 tblHeader；validate 0 错误 |
   | energy-17 | minor | 不改 | — | 理由：…… |

   另外列出 findings 之外顺带修的问题，例如风险标签复查的结果。
2. **验收结果**：第 7 节第 1–6 项命令的实际输出摘要，包括：
   - validate 汇总行（与基线对比）、确定性比较结果、winpath_check 汇总行；
   - coverage 中本行业那一行、windows_check 汇总表；
   - 3 个本地行业另附复核摘要：抽查文件数，以及 blocker、major、minor 各多少条。

**`testdata/reports/fix-summary.md`** 写以下内容：

- 第 0 步回归结果；
- 12 个行业的汇总表：文件数、埋设值数、各级 finding 的已修与不改数、validate、确定性、winpath；
- 跨行业扫描结果与逐条判断；
- 发现的工具包问题与建议的 diff；
- 没做到的地方。

没做到就写没做到；没运行的检查不要写成通过。
