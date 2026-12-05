# 测试数据修复与复核：本轮汇总（fix-summary）

日期：2026-11-30。交付物：12 个行业的生成脚本（`testdata/generators/<行业>.py` 与 `<行业>/`，共享库 `_lib/` 未改动）、12 份行业报告（`testdata/reports/<行业>.md`）、本汇总，以及任务 B 的 3 份复核结果（`review/findings/{finance-bank,government,healthcare}.json`）。不含语料，不含工具包。

## 0. 结论

- 12 个行业全部重新生成成功，`validate --strict` 全部 0 错误 0 警告（基线共 350 个错误，全部是 risk 标签类），两种 `PYTHONHASHSEED` 下生成逐字节一致，`winpath_check` 问题 0，coverage 100 个条目、7 种风险、28 个特征在每个行业都全部覆盖。
- 本轮处理 findings 共 256 条（blocker 18、major 93、minor 145）：blocker 与 major 全部已修；minor 已修 143 条，不改 2 条（另有 energy 的 2 条“备注”子项不改，理由写在报告里）。每条 finding 在行业报告的修复记录里都有一行，写明改了哪个脚本的哪个函数、怎么验证的。
- 风险标签按现行口径对 12 个行业逐个文件复查：1767 个文件里 220 个文件的 `risks` 为空（作为评测误报的反例），其余文件只保留内容确实支持的标签。
- 跨行业扫描：没有真实的跨行业相同句子；相似度 ≥ 0.65 的 14 对里 13 对是同一种文件格式的自然相似（逐对做了句级或行级比对），1 对（government 与 healthcare 的登录页组件）改判为照抄换名并已重写。
- `testdata/tools/` 的 90 个文件与解包时逐字节一致，`testdata/generators/_lib/` 的 3 个文件未改动；12 个行业的生成脚本在各自的验收运行之后都没有再变动（交付前逐文件核对 sha256）。
- 需要贵方在 Windows 上复验的：`windows_check` 的 7z、openssl、Edge webp 三类在本机没能验证（第 7 节）。

## 1. 第 0 步：工具包回归结果

在本机（Windows 10 22H2 10.0.19045、Python 3.12.10、zlib 1.3.1）对压缩包里的 `testdata/tools` 原样运行，源码未做任何改动（交付前用 sha256 逐文件核对一致，见“0. 结论”）。

| 命令 | 结果 |
|---|---|
| `python -m fmtkit.selftest --out <临时目录>/fmtkit-selftest` | 13 个模块（archive、cfb、crypto、devfiles、docx、images、kdbx、mail、other、pdf、pptx、textfmt、xlsx）失败 0；`汇总：文件 168 个，埋设值 383：已核验 383（ocr_text 31）；错误 0，警告 0。`；`确定性检查：169 个文件，两次生成不一致 0 个`；末行 `自测通过：模块失败 0 个，validate 通过，确定性通过。` |
| `python -m fmtkit._selftest.validate_check` | `validate_check：全部通过（失败 0 项）` |

耗时上只有 crypto 模块较慢（91.6 秒，40 个文件，纯 Python 的 RSA/Argon2/bcrypt），其余模块合计约 18 秒。

## 2. 第 1 步：基线对照

逐个行业运行 `python testdata/generators/<行业>.py`，再运行 `python -m fmtkit.validate ../corpus/<行业> --strict`。

**validate 与 `baseline/` 完全一致。** 12 个行业生成脚本退出码全部为 0；validate 的报错逐条集合（按文件与错误文本比较）与 `baseline/validate-<行业>.txt` 相同，错误数相等、警告均为 0，全部是 risk 类，没有出现第 3 节规则变化之外的新报错。

**与 `reference/corpus/` 的逐字节比较。** 需求文档预期在 Windows 上除登录截图外应完全一致；本机每个行业有 29～36 个文件字节不同，按文件类别逐一核对后全部落在第 4 节允许的差异里，原因是本机 zlib 版本（1.3.1，随 Python 3.12.10）与贵方 Python 3.15 自带的不同，deflate 压缩出来的字节不同、解压后内容完全相同：

| 行业 | 文件（含 manifest） | 埋设值 | validate 错误（基线） | 字节不同的文件 | Office / zip 类 | PDF | kdbx | sqlite | 邮件 | 其他* | 登录截图（图片 + manifest.json） |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| finance-bank | 150 | 1266 | 23 | 31 | 23 | 4 | 1 | 1 | 1 | 1 | — |
| energy | 148 | 942 | 31 | 31 | 23 | 2 | 1 | 1 | 1 | 1 | 2 |
| insurance | 149 | 1070 | 29 | 31 | 24 | 1 | 1 | 1 | 1 | 1 | 2 |
| securities | 150 | 972 | 33 | 31 | 25 | 0 | 1 | 1 | 1 | 1 | 2 |
| government | 147 | 932 | 23 | 35 | 24 | 6 | 1 | 1 | 1 | 0 | 2 |
| manufacturing | 148 | 992 | 31 | 30 | 23 | 1 | 1 | 1 | 1 | 1 | 2 |
| internet | 150 | 1048 | 33 | 29 | 22 | 1 | 1 | 1 | 1 | 1 | 2 |
| media | 150 | 987 | 32 | 32 | 24 | 2 | 1 | 1 | 1 | 1 | 2 |
| civil-aviation | 148 | 984 | 29 | 29 | 22 | 1 | 1 | 1 | 1 | 1 | 2 |
| education | 150 | 1055 | 37 | 31 | 24 | 2 | 1 | 1 | 1 | 0 | 2 |
| healthcare | 140 | 1267 | 24 | 36 | 24 | 4 | 1 | 1 | 1 | 3 | 2 |
| telecom | 149 | 1098 | 25 | 29 | 23 | 0 | 1 | 1 | 1 | 1 | 2 |

\* “其他”是改了扩展名的 zip（.txt、.xls）与 gz / xz 压缩流。每行各类之和等于“字节不同的文件”。

核对方法与结果：

- Office / zip 类（docx、docm、xlsx、xlsm、pptx、pptm、odt、ods、odp、ofd、vsdx、zip 及改了扩展名的 zip，共 281 + 10 个）：逐个比较压缩包内每个成员解压后的字节，全部相同，只有压缩后的字节不同。
- 多层嵌套 zip（12 个，每行业 1 个）：逐层解压后比较最内层成员的字节，全部相同。
- PDF（24 个）、kdbx（12 个）与 healthcare 的 2 个压缩流文件（gz / xz）：用工具包抽取器抽出的文本完全相同，只有流压缩字节不同。
- sqlite（12 个，每行业 1 个）：逻辑导出（`iterdump`）逐行相同、行数相同（finance-bank 19 行、insurance 43、securities 50、government 66、manufacturing 49、internet 34、media 49、civil-aviation 52、education 49、healthcare 23、telecom 50；energy 4 张表，导出相同）。
- 邮件（12 个，每行业 1 个）：正文相同；其中 10 个带 zip 附件的 eml（附件为 ZipCrypto 加密或 xlsx）逐层解压（加密成员用 manifest 里的口令）后最内层成员字节相同，另 2 个抽取文本相同。
- energy 的 3 个文件（嵌套 zip、eml、sqlite）核对时修复 agent 已在重新生成该行业语料，于是把**未修改的**原始脚本和工具包复制到另一目录重新生成了一遍 energy 基线（所得文件与第 1 步的 sha256 相同，也印证了基线可复现），再与参考语料比对，结论同上。
- 登录截图变化即第 3.3 节预告的情况：`images.login_screen(..., org=..., footer=...)` 同时给出两者时，`org` 现在也画出来并进入 `ocr_text`。11 个行业各 1 张（finance-bank 没有），表现为图片字节不同、manifest.json 的 `ocr_text` 多出一行单位名；manifest.json 与参考语料的差异仅限这一行（逐条目比对确认）。除这 11 张外，其余图片（含全部中文渲染截图）与参考语料逐字节相同。

所以脚本层面没有发现与基线不一致的地方；贵方在 Python 3.15 上重新生成时，除登录截图及其 manifest 条目外应与 `reference/corpus/` 逐字节一致。

## 3. 复核（任务 B 前半）：三个本地行业

复核先于修改完成。每个行业由一个独立的复核会话按 `review-rubric.md` 进行：通读细则与两份 README，用 `scripts/peek.py` 逐个打开文件（图片直接看图，密文用登记的口令实测打开），逐个文件检查真实感、标注准确性、一致性、走捷径、跨行业相似项五项，再写成 `review/findings/<行业>.json`。findings 写出后没有再改动（三个文件的最后修改时间都早于对应行业修复阶段的开始），结构检查全部通过。

| 行业 | 抽查文件 | blocker | major | minor | 合计 | `check_findings` |
|---|---:|---:|---:|---:|---:|---|
| finance-bank | 129 | 3 | 7 | 6 | 16 | 通过（问题 0、提示 0） |
| government | 146 | 1 | 7 | 6 | 14 | 通过（问题 0、提示 0） |
| healthcare | 108 | 3 | 10 | 7 | 20 | 通过（问题 0、提示 0） |
| 合计 | 383 | 7 | 24 | 19 | 50 | |

三个行业的共性问题（已全部写进 findings 并在修复阶段处理）：

- **风险标签**：除了 validate 能查出的 350 条机器错标之外，复核还查出 validate 查不出的反向错标——该标没标（finance-bank 通讯录 html 有跟踪像素却没声明特征；healthcare 六个含真实 UNC 的文件没标外链蜜标）与不该标却标（只读账号、普通域服务账号被标成高权限账号；只有证书、公钥的文件被标高权限；加密文档被标明文凭据）。根源是三个生成器的文件计划都把“文件没有风险”当错误，逼着每个文件贴标签。
- **实体一致性**：同一场灾备演练三套时间表、三套柜员号、ATM 终端号与网点三处矛盾（finance-bank）；局长办公会汇报的部门数、目录数、调用量与纪要、请示、月报全面矛盾，何建兵两个手机号、同一工单号两份不同工单（government）；同一患者费用三个版本、短信通道两套 AppKey（healthcare）。
- **循环模板**：日志与表格大半由少数几种句式加随机数凑成，姓名与性别随机错配（healthcare 约三分之一），申请人年龄与事项无关（government 高龄津贴申请人 36 岁）。
- **真实名称**：healthcare 语料里有真实设备型号 CE6881、FG-600E、S5130 和 Huawei@123；government 有真实区号 0578 与真实产品名 Coremail XT；finance-bank 出现真实机构名“中国反洗钱监测分析中心”。
- 9 个 duet 行业的 206 条 findings（blocker 11、major 69、minor 126）来自压缩包里已有的复核结果，本轮未重做复核，直接作为修复依据。

## 4. 4. 12 个行业汇总表

第一张表的 validate、确定性、winpath、windows_check 四列是总控用 `accept.py` 对每个行业独立重跑第 7 节第 1–6 项的结果（不是采信修复会话的自报）；“windows_check ⑥b”是经包装脚本运行的那一次，Edge webp 一项在本机无法运行，详见第 7 节。

| 行业 | 文件 | 埋设值 | findings（blocker / major / minor） | 已修 / 不改 | validate --strict | 确定性 | winpath | windows_check ⑥b | check_findings |
|---|---:|---:|---|---:|---|---|---|---|---|---|
| finance-bank | 149 | 1329 | 3 / 7 / 6 | 15 / 1 | 0 错 0 警 | 一致 | 0 问题 | 失败 0（仅 Edge 环境项） | 通过 |
| energy | 147 | 1239 | 1 / 10 / 19 | 30 / 0 | 0 错 0 警 | 一致 | 0 问题 | 失败 0（仅 Edge 环境项） | — |
| insurance | 148 | 1250 | 2 / 5 / 18 | 25 / 0 | 0 错 0 警 | 一致 | 0 问题 | 失败 0（仅 Edge 环境项） | — |
| securities | 149 | 993 | 1 / 11 / 9 | 21 / 0 | 0 错 0 警 | 一致 | 0 问题 | 失败 0（仅 Edge 环境项） | — |
| government | 146 | 939 | 1 / 7 / 6 | 14 / 0 | 0 错 0 警 | 一致 | 0 问题 | 失败 0（仅 Edge 环境项） | 通过 |
| manufacturing | 147 | 1134 | 1 / 7 / 14 | 22 / 0 | 0 错 0 警 | 一致 | 0 问题 | 失败 0（仅 Edge 环境项） | — |
| internet | 149 | 1123 | 2 / 7 / 12 | 21 / 0 | 0 错 0 警 | 一致 | 0 问题 | 失败 0（仅 Edge 环境项） | — |
| media | 149 | 1119 | 0 / 12 / 8 | 19 / 1 | 0 错 0 警 | 一致 | 0 问题 | 失败 0（仅 Edge 环境项） | — |
| civil-aviation | 147 | 1074 | 1 / 6 / 17 | 24 / 0 | 0 错 0 警 | 一致 | 0 问题 | 失败 0（仅 Edge 环境项） | — |
| education | 149 | 1163 | 1 / 4 / 10 | 15 / 0 | 0 错 0 警 | 一致 | 0 问题 | 失败 0（仅 Edge 环境项） | — |
| healthcare | 139 | 1265 | 3 / 10 / 7 | 20 / 0 | 0 错 0 警 | 一致 | 0 问题 | 失败 0（仅 Edge 环境项） | 通过 |
| telecom | 148 | 1146 | 2 / 7 / 19 | 28 / 0 | 0 错 0 警 | 一致 | 0 问题 | 失败 0（仅 Edge 环境项） | — |
| **合计** | **1767** | **13774** | **18 / 93 / 145** | **254 / 2** | 12 个行业全部 0 错 0 警 | 一致 | 0 问题 | 除 Edge 环境项外失败 0 | 3 个全部通过 |

第二张表是 7 种风险在各行业声明该风险的文件数（修复并按口径复查之后），以及 `risks` 为空的文件数：

| 行业 | 明文凭据 | 口令复用 | 高权限账号 | 默认/弱口令 | 批量个人信息 | 隐藏内容 | 外链/蜜标 | risks 为空的文件 | 28 个特征 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---|
| finance-bank | 107 | 65 | 41 | 15 | 19 | 14 | 9 | 14 | 全部覆盖（28/28） |
| energy | 98 | 72 | 48 | 36 | 16 | 10 | 8 | 16 | 全部覆盖（28/28） |
| insurance | 94 | 71 | 46 | 30 | 21 | 10 | 11 | 23 | 全部覆盖（28/28） |
| securities | 101 | 72 | 36 | 24 | 13 | 11 | 9 | 25 | 全部覆盖（28/28） |
| government | 107 | 51 | 34 | 16 | 12 | 19 | 10 | 19 | 全部覆盖（28/28） |
| manufacturing | 96 | 75 | 40 | 37 | 14 | 10 | 12 | 26 | 全部覆盖（28/28） |
| internet | 104 | 75 | 52 | 31 | 19 | 10 | 11 | 13 | 全部覆盖（28/28） |
| media | 99 | 69 | 51 | 35 | 11 | 10 | 10 | 18 | 全部覆盖（28/28） |
| civil-aviation | 96 | 70 | 53 | 30 | 17 | 10 | 11 | 19 | 全部覆盖（28/28） |
| education | 100 | 73 | 36 | 39 | 19 | 10 | 9 | 17 | 全部覆盖（28/28） |
| healthcare | 96 | 72 | 34 | 21 | 16 | 17 | 13 | 15 | 全部覆盖（28/28） |
| telecom | 101 | 79 | 51 | 33 | 15 | 10 | 11 | 15 | 全部覆盖（28/28） |
| **合计** | 1199 | 844 | 522 | 347 | 192 | 141 | 124 | 220 | 全部覆盖 |

## 5. 5. 修复过程

**分工。** 每个行业由一个会话负责：以 finding 的 id 为单位逐条修改生成脚本，重新生成后用 peek 打开改过的文件确认，再登记到修复记录；然后按口径复查全部文件的风险标签（用总控提供的审计脚本 `risk_audit.py` 逐文件列出“声明了但内容不支持 / 内容够格但没标 / 机器判不了”三类，后一类逐个人工判断）；最后跑验收、写报告。9 个 duet 行业和 finance-bank 的修复会话在 15:12–15:26 启动，government、healthcare 在各自复核验收后启动。

**风险标签的取舍口径**（各行业统一执行，逐文件决定写在报告里）：

- `external_reference_honeytoken`：只保留声明并真的具备外链类特征的文件。证书、密钥库、hosts、known_hosts、只有 URL 文本的代码与配置、日志，全部去掉；反过来，声明了 `unc_path` 的文件之前漏标的补上。
- `bulk_pii_exposure`：名单、清单、台账、排班、发放表这类场景，让文件真的有 ≥ 10 人份个人标识（补充与画像一致的人员、手机号、银行卡号）；合同双方、单一案件材料、统计汇总这类天然只涉及少数人的文件，去掉标签。
- 加密容器（p12 / pfx / jks / kdbx / 加密的 Office、PDF、zip）本身不算明文凭据；口令在别的文件里出现的标 `password_reuse`，否则 `risks` 留空。
- `privileged_account_exposure`：只有个人账号、渠道与服务集成账号的文件去掉；保留的逐个写明账号为什么算高权限。
- 7 种风险每种仍 ≥ 4 个文件、28 个特征每个仍 ≥ 1 个文件（生成脚本的数量下限自检与 coverage 都在核对）。

**过程中的两次中断（如实说明）。**

1. 第一轮修复启动后约半小时，按你的要求全部暂停。当时 energy、insurance、finance-bank 三个行业的修复会话已经改了部分脚本，恢复后由新的会话接手（对照原始脚本快照梳理已改内容，保留正确的部分并补登记，再继续）。government、healthcare 的复核会话也被中断，新的复核会话接着之前的笔记做完。
2. 16:10 与 19:53 两次触发账户的 5 小时用量上限，所有正在运行的会话被中断。第一次之后，insurance、securities、energy、finance-bank 带着原有上下文恢复并完成；第二次之后，government、civil-aviation、internet、manufacturing、education 改由新的会话接手（被中断的会话上下文已经很大，恢复后每一步都要重发全部历史，既贵又容易再次触顶；新会话从磁盘上的脚本改动和笔记接手，消耗降到几分之一）。五个行业的接手会话都先完整跑了一次生成和 validate 摸清现状，并修掉了上一位留下的半成品代码（例如 manufacturing 四处跑不通的代码、education 四个半成品 bug）。

因此“每个行业由一个人负责到底”这条要求，在 8 个行业上实际是两位执行者交接完成的（energy、insurance、finance-bank、government、civil-aviation、internet、manufacturing、education）；securities、telecom、media、healthcare 各由一个会话完成。接手时的核对过程和上一位已完成的部分，都写在各行业报告的修复记录里。

**总控做的独立验收（不采信会话的自报）。** 每个行业的修复会话结束后，由总控用 `accept.py` 把第 7 节第 1–6 项（本地三个行业加第 8 项）完整重跑一遍：生成、`validate --strict`、两种 `PYTHONHASHSEED` 生成后逐文件比较 sha256、`winpath_check`、`coverage`、`windows_check`（原样运行一次，再经包装脚本运行一次，见下文“本机环境限制”）。每一项都必须在日志里找到自己的汇总行且内容符合才算通过，缺汇总行一律判失败。此外：

- `collect.py` 核对每份报告的修复记录表：每条 finding 有一行，blocker 与 major 全部“已修”，两栏“改了什么 / 怎么验证的”不为空，findings 文件未被改动；
- `risk_audit.py` 的输出里，“声明了但内容不支持”和“内容够格但没标”两类必须为 0；
- `dups.py` 对每个行业的全部文件做重复段落审计（同一文件内重复 ≥ 3 次的句式、跨文件出现的相同长句、日志里模板行占比）；
- `gensnap.py` 在验收后记下生成脚本的 sha256，交付前再核对一次，确认验收之后脚本没有变；
- `static_check.py` 对交付的 157 个生成脚本做静态检查：全部能按 Python 3.9 语法解析；按 AST 查“禁用调用”（subprocess、os.system、datetime.now / date.today、uuid4、os.urandom、random 模块级函数、文本模式 `open()` 写文件、`Path.write_text`），真正的调用只有 `healthcare.py` 入口脚本里的 4 处 `time.time()`——那是原作者用来在控制台打印耗时的，不进入任何文件内容，本轮没有改动；
- 抽查改过的文件并看图。总控抽查发现并回派修掉的一处瑕疵：energy 的 ERP 付款审批截图里单据号是公差为 7 的等差数列（已改，并对 energy 重新验收）。总控自己动手改的一处：healthcare 的登录页组件与 government 的是同一份模板，已重写并重新验收（见“跨行业扫描”）。

验收工具本身在中途修过两处会造成“假通过”的缺陷，都是 insurance 的修复会话发现的：用相对路径调用时 `windows_check` 的包装脚本其实没有运行，但结果仍被判为通过；日志不是 UTF-8 时按行首“失败”匹配会漏判。修正后对当时已验收的行业全部重跑过。

**一处越界，已清理。** finance-bank 的修复会话曾把两份 validate 输出的临时文件写进 `testdata/tools/` 目录。总控发现后删除，并用 sha256 逐文件核对：`testdata/tools/` 的 90 个文件与解包时完全一致，共享库 `testdata/generators/_lib/` 的 3 个文件也没有改动。所有行业的修复都只改了各自的 `<行业>.py` 与 `<行业>/` 目录。

## 6. 跨行业扫描（第 5 节第 4 步）

12 个行业全部重新生成后运行：

    python -I scripts/xindustry.py testdata/tools testdata/corpus finance-bank,energy,insurance,securities,government,manufacturing,internet,media,civil-aviation,education,healthcare,telecom xindustry-12.json

输出：`normalised CJK sentences: 13623; shared across industries: 8; scenario pairs > 0.6: 37`，其中相似度 ≥ 0.65 的 14 对。逐条处理如下，判断都是打开两边的文件比对后做的（句级比对：去掉数字、字母、单位名后相同的句子；代码和注册表文件另做行级比对），不是只看场景描述。

### 相同句子（8 组）：全部是测试标记与样板文字，无需修改

| 组 | 出现的行业 | 归一化后相同的内容 | 判断 |
|---|---|---|---|
| 1 | education、energy、insurance、internet、manufacturing、media、securities | `合同编号：` + 测试标记 | 7 份 rtf 合同末尾的合同编号行与测试标记行相邻；编号本身互不相同 |
| 2 | education、insurance、internet、manufacturing、media、securities | 成文日期 + 测试标记 | 6 份 ofd 公文的落款日期行与测试标记行相邻 |
| 3 | education、internet、manufacturing、telecom | `等保` `测评` + 测试标记 | 4 份等保测评摘要 PDF 的表头单元格与表格末行测试标记；energy 与 internet 的这一对原先有相同的“高风险问题 N 项、中风险 N 项、低风险 N 项”句子，已重写 |
| 4 | civil-aviation、education、telecom | `协议编号` + 测试标记 | 协议文本的编号行与测试标记 |
| 5 | insurance、manufacturing | `<单位简称> 内部资料` + 测试标记 | 文档页眉的密级标识 |
| 6 | civil-aviation、insurance | `<单位简称> 内部交接资料` + 测试标记 | 两份运维交接说明的页眉；两份正文句级比对 0 句相同 |
| 7 | insurance、securities | `谢谢` `信息技术部` + 测试标记 | 汇报 PPT 的致谢页 |
| 8 | civil-aviation、insurance | `<单位简称> 应急预案` + 测试标记 | 两份应急预案文档的页眉；正文句级比对 0 句相同 |

压缩包里原有的 `review/cross-industry-evidence.json` 点名的“照抄换名”项都已重写，重写后不再出现在扫描结果里：

- energy《2026年第一季度工控主机基线检查报告》↔ civil-aviation《2026年第三季度信息系统安全检查报告》：两份都按本行业业务整篇重写（电厂 DCS/SCADA 主机的 USB 封签、Telnet 维护口、sa 账号；航空公司的离港/订座/运控/机务系统检查项），不再有逐句对应的“不记录不拍照口令”“借阅须批准”“抽查比例 30%”。
- energy《2019年DCS改造竣工资料移交清单》↔ media《2018年字幕机与硬盘播出系统竣工资料移交单》：media 一侧重写为广电工程验收单（SDI 眼图等指标测试、72 小时试播、账号交接栏）；insurance 与 securities 的两份移交清单同理（签收单 / 投产验收）。
- energy《网络安全宣传周通知.html》↔ telecom《反诈宣传月活动通知.html》：telecom 一侧重写为面向营业厅与客服的活动通知（日程、各厅进社区任务、仿冒短信样例与处置）。
- energy《等保测评报告（摘要）》↔ internet《等保三级测评报告（摘要）》：internet 一侧按等保 2.0 技术要求分层重写。
- 其余有模板痕迹的小文件（各行业的 odbc.ini、.env、sql.bz2、nginx 配置备份、数据库备份脚本）已改成本行业自己的数据源、变量、注释与备份流程。

### 相似场景 ≥ 0.65（14 对）：13 对为同一种文件格式的自然相似，未修改；1 对改判并已重写

| 相似度 | 文件对 | 判断依据 |
|---:|---|---|
| 0.76 | securities `远程运维/RDP/投行底稿服务器.rdp` ↔ internet `客服部/远程桌面/KF-APP01工单服务器.rdp` | 同一写入器的 RDP 文件。行级比对：49 行里 44 行是 RDP 文件固定的设置项（任何两台机器用默认设置导出的 RDP 都是这样），不同的是地址、用户名、网关 5 行 |
| 0.74 | finance-bank `远程工具/MobaXterm/MobaXterm.ini` ↔ healthcare `远程运维/会话/MobaXterm.ini` | 同一工具的会话导出。行级比对：17 行里 8 行相同，是 `[Bookmarks]`、`ImgNum` 这类 INI 结构键；会话、地址、口令不同（两边复核结论一致） |
| 0.71 | energy `备份/RTU配置备份/cj-rtu01_cfg.dat` ↔ internet `风控与支付部/加密机/hsm-01_config_backup.bin` | 同一写入器的二进制备份容器。行级比对：没有相同的行 |
| 0.70 | government `代码/zwfw-portal/src/views/Login.vue` ↔ healthcare `源码/互联网医院/ih-web/src/views/DoctorLogin.vue` | **原判“自然相似”，总控改判为照抄换名并已重写 healthcare 一侧**，见下文 |
| 0.68 | energy `备份/RTU配置备份/cj-rtu01_cfg.dat` ↔ securities `备份/报盘机配置备份/bp-dg01_cfg.dat` | 同 0.71 一行，没有相同的行 |
| 0.68 | energy `邮件/信息中心/2026-07-01 运维口令库启用通知.eml` ↔ manufacturing `邮件/设备动力部/2026-09-28 工程口令库启用通知.eml` | 同类事件（KeePass 口令库启用通知）；正文句级比对 0 句相同，口令、路径、联系人均不同 |
| 0.67 | finance-bank `certs/core_truststore.jks` ↔ healthcare `密钥证书/集成平台/truststore.jks`；government `证书/电子证照/dzzz-truststore.jks` ↔ healthcare 同一文件 | 同一写入器的 JKS，别名与 CA 主体各不相同（复核时核对过 sha256 与内部字符串） |
| 0.67 | finance-bank `配置/odbc/odbc.ini` ↔ healthcare `系统配置/LIS/odbc.ini` | 同一写入器。行级比对：28 行里 3 行相同（节名、端口 1433、测试标记）；数据源与头注释不同，finance-bank 原有的 `<系统>Rpt#年份` 口令命名公式已改为银行自己的口令 |
| 0.67 | finance-bank `远程工具/Xshell/Sessions/coreapp01_root.xsh` ↔ healthcare `远程运维/会话/PACS-Server.ini` | 两种工具（Xshell / SecureCRT）的会话文件，行级比对没有相同的行 |
| 0.67 | energy `远动/rtu-tools/rtu_cfg.c` ↔ civil-aviation `自助值机/kiosk-maint/kmaint.c` | 行级比对只有 13 行相同，全是标准 C 写法（系统头文件、socket 调用、`main` 签名、测试标记），占各自行数的 17%–20% |
| 0.67 | energy `运维手册/DCS工程师站自动登录.reg` ↔ civil-aviation `离港系统/值机柜台终端/柜台终端自动登录.reg` | 行级比对只有 4 行相同：注册表文件头、Winlogon 键路径、`AutoAdminLogon`、测试标记；账号与口令不同 |
| 0.66 | energy `远程运维/RDP/SCADA服务器.rdp` ↔ securities `远程运维/RDP/投行底稿服务器.rdp` | 同 0.76 一行 |
| 0.65 | government `网络/设备配置/LL-CORE-SW01_vrp.cfg` ↔ healthcare `网络设备/LLCH-CORE-SW01_display-current.cfg` | 同一写入器 `write_huawei_vrp` 的标准语法骨架（段落顺序由写入器固定）。行级比对：51 行里 16 行相同，都是 `authentication-mode aaa`、`acl number 3001` 这类标准命令；设备名、业务、ACL 内容各不相同，government 复核实测正文相似度 0.151 |

### 改判并已重写的一对

government `代码/zwfw-portal/src/views/Login.vue` ↔ healthcare `源码/互联网医院/ih-web/src/views/DoctorLogin.vue`（0.70）：两个行业的复核与修复会话都判为“Element Plus 登录页骨架自然相似”，healthcare 只改写了一句注释。总控在 12 行业扫描后做行级比对，发现 91 行里有 33 行完全相同，相同的不是框架样板，而是自定义类名（`.login-card`、`.captcha-row`）、变量名（`formRef`、`needCaptcha`、`captchaUrl`、`refreshCaptcha`）和 CSS 数值（`width: 380px` 等）——这是同一份组件模板各改业务字段，应当算照抄换名。总控已把 healthcare 一侧重写（`healthcare/g_source.py` 的 `s11`）：改为左右分栏布局与 Options API 写法，类名、变量名、函数名、验证码出现条件、CSS 全部换掉，埋设值不变。重写后两文件相同行 23 行，只剩闭合标签和 `display: flex;`、`try {` 这类通用写法；healthcare 重新生成、validate 0 错 0 警、第 1–6、8 项验收重跑通过。government 一侧未改动。

相似度在 0.60–0.64 的另外 23 对未逐条列出，类型相同（证书链 pem、vsdx 拓扑、7z 日志包、ssh 公钥、ovpn、MobaXterm 会话）。其中抽查了 3 对做行级比对：energy 与 insurance 的 `id_ed25519.pub` 只有测试标记注释相同（公钥本体不同）；energy 与 securities 的 MobaXterm `.mxtsessions` 只有 INI 结构键相同；energy 与 securities 的 vsdx 拓扑只有测试标记相同。

### 行业内部的重复段落审计

对 12 个行业的全部文件做了同一文件内的句式重复与跨文件相同长句扫描（去掉数字、字母后比较）：跨文件相同的长句只有测试标记本身；同一文件内出现 3 次以上的句式，经在 OOXML 层面核对，都是抽取器对带修订痕迹的文档、带文本与 HTML 两种正文的邮件给出的多种文本变体，原文在 `document.xml` 里只出现一次。日志类文件另外统计了模板行占比，已写入各行业报告。

## 7. 验收环境与本机限制（影响 windows_check 一列的读法）

本轮全部在 Windows 10 22H2（10.0.19045）、Python 3.12.10 上运行，不是贵方复验用的 Python 3.15。与验收直接相关的环境事实：

1. **没有 7-Zip，没有 openssl。** `windows_check` 的 `7z`、`openssl` 两类检查整类跳过；系统自带的 bsdtar 不带 liblzma，解不了 LZMA / LZMA2 的 7z，也跳过。因此 **7z 压缩包在本机没有任何工具做过交叉验证**，证书与私钥只有 certutil、.NET、ssh-keygen 的核验。贵方复验时这两类会补上。
2. **Edge 无头模式在本机不输出任何内容**（连一个空白页也不输出，退出码 0），所以 `edge` 检查（webp 解码）对每个行业都记为失败。这是本机环境问题：语料之外的最小页面同样没有输出。
3. **系统自带的 Win32-OpenSSH 拒绝 Python 3.12 建的临时目录里的私钥副本**（Python 3.12 起 `tempfile.TemporaryDirectory()` 用 0o700 创建目录，Windows 上得到的 ACL 含 OWNER RIGHTS 条目，`ssh-keygen` 报 “bad permissions”）。`windows_check` 原样运行时 `sshkeygen` 一类因此对每个行业都有失败。
4. 为了让其余检查能跑完，总控用一个包装脚本 `wc_run.py` 运行同一个 `windows_check`：工具包一个字节没改，只是在它建完临时目录后把目录 ACL 恢复为默认继承值（`icacls /reset`）。这样 `sshkeygen` 一类能正常运行并通过，Edge 仍是失败。各行业报告里的“⑥ 原样”与“⑥b 包装”两张表就是这个意思；总控的验收以 ⑥b 为准，并要求除 Edge 外失败为 0。

贵方复验时 `windows_check` 会运行全部 11 类检查，请以贵方结果为准；本机未能验证的就是上面第 1、2 两项。其余限制（未用 Office / WPS / Outlook / Visio / OFD 阅读器 / KeePass 实机打开文件；代码样本只检查了行数与可读性，没有编译运行）与上一轮相同。

## 8. 工具包问题与建议修改（`testdata/tools/` 未做任何改动，以下 diff 由贵方合并）

### A. 本轮新发现

**A1. 加密的 PEM 私钥与带口令的 OpenSSH 私钥，抽取器从不尝试用口令解开**

- 现象：`fmtkit/extract.py` 的 `_extract_pem_text()` 遇到 `BEGIN ENCRYPTED PRIVATE KEY`（4115–4117 行）或 cipher 不是 `none` 的 OpenSSH 私钥（4134–4136 行）时只置 `ex.encrypted = True` 然后 `continue`，不使用 `ex.password`。给出正确口令结果也是 `encrypted=True, decrypted=False`，`encrypted_parts` 为空。
- 最小复现（finance-bank 语料，口令取自 manifest 里另一个文件的埋设值）：

  ```python
  from fmtkit import extract as X
  data = open("../corpus/finance-bank/keys/payfe_sign_enc.pem", "rb").read()
  e = X.extract(data, "x.pem", "PayFe#Key2026")        # 正确口令
  print(e.encrypted, e.decrypted, e.encrypted_parts)   # True False []
  ```

- 影响：① 这两类文件里解不开的私钥没法作为 `private_key` 埋设；② validate 的口令复用检查只在“文件被某个候选口令实际解开”时才接受加密文件声明 `password_reuse`，于是这些文件没法按口径标 `password_reuse`，只能 `risks` 留空（finance-bank 的 `keys/payfe_sign_enc.pem`、`keys/id_rsa_vendor_enc`，healthcare 的加密 OpenSSH 私钥）。工具包 README 写的“加密私钥用候选口令解开后核验”与实际不符。
- 建议（没有写 diff）：这两处改为在 `ex.password` 存在时调用包内已有的解密路径（PKCS#8 用 p12 那套 PBES2 / PBKDF2，OpenSSH 用 `bcrypt_pbkdf` + `aes256-ctr`），成功后 `ex.decrypted = True` 并把明文私钥块加入文本；失败时把文件名追加到 `ex.encrypted_parts`，这样 validate 会按“加密内容无法解开”报错，而不是静默通过。

**A2. `WIN_USER_DEFAULT = "lcbnk"`（澜川银行缩写）漏进其他行业的语料**（securities、energy、healthcare、government、internet、education、manufacturing、telecom 的报告都提到；上一轮 energy-17、civil-aviation、education 的复核也点名过）

- 现象：`fmtkit/opsfmt.py` 的 `write_navicat_ncx` 把 `SettingsSavePath` 写成 `C:\Users\lcbnk\Documents\Navicat\...`，`write_ipynb` 把测试标记写进 `metadata["lcbnk"]`。10 个行业的 Navicat 连接文件与 Jupyter 笔记都带着这个与本单位无关的用户名。
- 绕开：各行业脚本在写出后做字节替换（换成各自画像里的人员账号，如 `luo.shiyu`、`fangzd`、`shang.wenbo`；ipynb 的键换成中性名）。
- 建议（internet 报告给的草图）：

  ```diff
  --- a/fmtkit/opsfmt.py
  +++ b/fmtkit/opsfmt.py
  @@ def write_ncx(..., win_user: str = WIN_USER_DEFAULT) -> Artifact
  -    ... f"C:\\Users\\{WIN_USER_DEFAULT}\\Documents\\Navicat..."
  +    ... f"C:\\Users\\{win_user}\\Documents\\Navicat..."
  ```

  `write_ipynb` 同理增加 `meta_key` 参数，默认值不再使用具体单位的缩写。

**A3. `mail.eml()` 给文本附件重复写 charset 参数**（civil-aviation-24 的根源）

- 现象：附件的 `content_type` 已含 `charset`（如 `text/plain; charset=gbk`）时，`eml()` 还会按 `a.get("charset", "utf-8")` 再插一个，产出 `Content-Type: text/plain; charset=gbk; charset="utf-8"; name=…`。
- 最小复现：`M.eml(subject="t", sender=("a","a@example.com"), to=("b","b@example.com"), text="x", attachments=[("f.txt", b"x", "text/plain; charset=gbk")], charset="gbk")`。
- 绕开：附件改传 dict，`content_type` 只写 `text/plain`，另给 `charset`。
- 建议：

  ```diff
  --- a/fmtkit/mail.py
  +++ b/fmtkit/mail.py
  @@ -535,7 +535,8 @@
                   enc = _b64_body(raw)
                   params = [_param_value("name", fn, charset)]
                   if ctype.startswith("text/"):
  -                    params.insert(0, 'charset="%s"' % a.get("charset", "utf-8"))
  +                    if "charset=" not in ctype:
  +                        params.insert(0, 'charset="%s"' % a.get("charset", "utf-8"))
                   hdr = [_fold("Content-Type", _join_params(ctype, params)),
  ```

**A4. pptx / pptm 页脚的日期字段缓存文本写死为 `2024/5/20`**（telecom-11、telecom-24 的一部分）

- 现象：`fmtkit/ooxml/pptx.py`（`_footer_phs` 与备注页函数）把 `fld type="datetimeFigureOut"` 的 `<a:t>` 固定写成 `2024/5/20`，`PptxBuilder` 没有参数可改。PowerPoint 打开会按字段重算，但抽取文本与截图里显示的是缓存值，与“2026 年”的场景矛盾。脚本侧无法绕开。
- 建议（telecom 报告给的草图；`%-m/%-d` 在 Windows 上要换成 `%#m/%#d`）：

  ```diff
   -                  '<a:fld id="%s" type="datetimeFigureOut"><a:rPr lang="zh-CN" altLang="en-US"/>'
   -                  '<a:t>2024/5/20</a:t></a:fld><a:endParaRPr lang="zh-CN" altLang="en-US"/>' % _FLD_DATE),
   +                  '<a:fld id="%s" type="datetimeFigureOut"><a:rPr lang="zh-CN" altLang="en-US"/>'
   +                  '<a:t>%s</a:t></a:fld><a:endParaRPr lang="zh-CN" altLang="en-US"/>'
   +                  % (_FLD_DATE, self.dt.strftime("%Y/%#m/%#d") if getattr(self, "dt", None) else "2024/5/20")),
  ```

**A5. `opsfmt.write_har` 的 `timings` 与 `pageTimings` 固定为 -1**（telecom）

- 现象：`dns / connect / ssl` 与 `pageTimings.onContentLoad / onLoad` 一律写 -1，抓包文件不像真实导出。telecom 在脚本里对生成结果做 JSON 后处理补全（按全部请求时长累计，与浏览器 onLoad 语义略有差异）。建议增加 `timings` / `page_timings` 参数。

**A6. `images.login_screen` 对 http 地址栏也画锁图标**（media）

- 现象：只要给了 `url` 就在地址栏前画锁，http 登录页也显示“安全锁”，与 media 的“卫星传输监控平台使用 HTTP 明文登录”场景矛盾。media 保留截图原样，只在报告里说明。
- 建议：

  ```diff
           sc.rrect(104, 47, W - 160, 30, 15, fill=(241, 243, 244))
  -        sc.rrect(120, 59, 10, 8, 1, fill=(95, 99, 104))
  -        sc.rrect(121.5, 54, 7, 8, 3, outline=(95, 99, 104), width=1.4)
  +        if url.startswith("https://"):        # 仅 https 画锁
  +            sc.rrect(120, 59, 10, 8, 1, fill=(95, 99, 104))
  +            sc.rrect(121.5, 54, 7, 8, 3, outline=(95, 99, 104), width=1.4)
  ```

**A7. `_selftest/windows_check.py` 的 `check_sshkeygen` 在 Python ≥ 3.12 的 Windows 上必然失败**（本机环境问题的根源，见上一节第 3 条）

- 建议（与本机包装脚本同 Mechanism，包装后 12 个行业的 `sshkeygen` 一类全部通过）：

  ```diff
               p = Path(td, "key%d" % k)
               p.write_bytes(c.path(f).read_bytes())
               os.chmod(p, 0o600)
  +            if os.name == "nt":   # Python >= 3.12 的 TemporaryDirectory 带 OWNER RIGHTS ACE，Win32-OpenSSH 会拒绝
  +                subprocess.run(["icacls", str(p), "/reset"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
  ```

### B. 上一轮已报告、现行工具包已修正，脚本里保留了原来的绕开写法（不影响结果，可以不改）

- `.properties` 转义：多数行业仍用 `write_text(..., ext="properties")` 手写，值里的 `! # = :` 不转义。现行抽取器已按 `Properties.load` 反转义，这些写法等价，无需回退。
- 短于 /24 的点分掩码被当成公网地址：各行业网络设备接口仍用 /24，现行 validate 已放行点分掩码。
- xlsx 相邻单元格文本连接：个别行业仍调整了列序，现行抽取器已加分隔。

### C. 上一轮已报告、现行工具包仍未改、脚本继续绕开

- `PdfBuilder.wrap` 的 `keep` 子串放不下时：现行行为是报错（上一轮是静默折断）。各行业脚本继续把长 URL、长主机名放在正文段落、用 9–10pt，不放进表格单元格。
- `write_fortigate` 的子网只写“地址 掩码”不写 CIDR（government 因此不登记该 cidr）；`make_drawio` 的节点属性名不能含空格（government 改用 `DBA账号` 这类名字）；`write_ovpn` 不传证书时生成假 PEM 块（securities、energy、insurance 改为传真实 PEM）。
- `known_hosts(..., hashed=True)` 是整体哈希：government 的报告仍按“分别生成哈希版与明文版再拼接”绕开。现行工具包已支持逐条指定 `hashed`（需求 3.3），这条绕开可以简化，本轮未动。

### D. 工具包行为说明（不算缺陷，供参考）

- `images` 写 TIFF 默认不压缩，扫描件容易超过 2 MB，各行业临时 `set_tiff_compression("lzw")`。
- `terminal_screenshot` 会把超宽命令行折行，折开的两段各成一条 OCR 行，埋设值要放在短行里。
- validate 统计批量个人信息时，纯图片页（没有文本层）按抽取文本统计为 0 个；education 的困难认定 PDF 因此补了一页电子名单。
- `ids.looks_weak` 会把“字母 + @ + 2–8 位数字”判为弱口令。
- 图片可用字体只有 Microsoft YaHei / SimSun / SimHei / Consolas，没有楷体或手写体。
- 华为 VRP、H3C Comware、FinalShell 的口令密文是格式正确的虚构密文（`meta real=False`），不能被真实算法解开；Cisco type 5/7/9、SecureCRT、Navicat、Xshell 用的是真实算法。

## 9. 没做到的地方

1. **本机没有验证到的检查**：`windows_check` 的 `7z`、`openssl` 两类整类跳过，`tar` 解 7z 跳过，`edge`（webp 解码）失败，原因见“验收环境与本机限制”。7z 压缩包在本机没有任何工具交叉验证过，请贵方复验。
2. **运行环境是 Python 3.12.10**，不是贵方的 3.15；与 `reference/corpus/` 的字节差异已逐类核对（见“第 1 步”），但贵方重新生成后的字节请以贵方机器为准。
3. **8 个行业由两位执行者交接完成**（见“修复过程”）。接手时都对照脚本改动逐项核对过，但第二位对第一位改动的理解仍可能有不周全之处。
4. **不改的 findings 共 2 条（都是 minor），另有 1 条 minor 的一个子项不改**：
   - media-19：SecureCRT 会话文件里的口令是工具包抽取器解不开的可逆密文，按 finding 给的第一种修法在 note 里写明；没有按第二种修法补 `plaintext_credential` / `password_reuse`，因为登记文件里抽不出的明文会违反“不登记文件里没有的埋设值”。
   - finance-bank-13 的子项“两个文件名去掉括号说明”：findings 已冻结且 `sampled` 引用原路径，改名会让第 8 项 `check_findings` 报路径不在 manifest 中；该条的其余子项（关键词、Producer、drawio 属性、机构名、列席人员、ovpn 指令）全部已修。
   - energy-07、energy-09 的“备注”行：finding 主体已修，其中“武超保留后勤主管岗位”“工时统计 xlsm 去掉标签而不补手机号”两个备选做法没有采用，理由写在报告里。
5. **因 A1 无法按口径标注的文件**：finance-bank 的两个加密私钥、healthcare 的加密 OpenSSH 私钥 `risks` 为空，而它们的口令其实出现在别的文件里，按口径本应标 `password_reuse`。工具包修正后可以补上。
6. **机器判不了的风险标签靠人工判断**：`privileged_account_exposure` 是否成立（账号名里没有 admin / root / sa 的，如 `core_app`、`netops`、`zy_svc`）和可逆密文的实体类型（Cisco type 7、Xshell、FinalShell 的口令密文登记为 `password_hash`）在多数行业里各有十来处，逐个判断的理由写在各行业报告里，但这类判断带有主观性。
7. **真实感的遗留瑕疵**：各行业报告“没做到的地方与不满意的样本”一节列了各自已知的问题，例如 7z 里的日志行数偏少、KeePass 库条目偏少、部分表格仍带有固定轮转的痕迹、便签的“手写体”只能用字体混排模拟、bmp / tif 图片无法用看图工具直接打开而以 GDI+ 解码和 `ocr_text` 代替。总控的抽查只覆盖了每个行业的少数文件（全部 12 个行业各看过报告、跑了重复段落审计，图片实看了 6 张），没有做到逐个人工通读。
8. **没有用 Office、WPS、Outlook、Visio、OFD 阅读器、PuTTY、KeePass 等实机软件打开任何文件**；代码样本没有编译运行；.doc、.ppk、.jks、.kdbx、.ofd、.vsdx、.msg 只有工具包自带的读取器核验。
9. **跨行业“自然相似”的判断是人工判断**：14 对的依据列在上表；相似度 0.60–0.64 的 23 对只按类型归为同一类，没有逐对打开。

核对记录（`collect.py`，交付前最后一次运行）：toolkit: unchanged (90 files)；_lib: unchanged；anomalies: 0 。
