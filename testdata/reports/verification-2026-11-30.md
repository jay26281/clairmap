# 测试数据修复结果的复验记录（2026-11-30）

对象：另一个模型按修复需求（`testdata/handoff/testdata-fix-requirements.md` 已删除，见历史提交 `a5ca96cd91bd88448b194fdc459c734319754f31`）交回的 `testdata-fix-result.zip`（12 个行业的生成脚本、12 份行业报告与 `fix-summary.md`、finance-bank / government / healthcare 三个行业的复核结果）。

结论：**验收通过，已并入仓库**。机器检查全部通过；人工复核确认绝大多数 blocker 与 major 已修好，遗留问题整理为第二轮修复清单（`testdata/handoff/testdata-fix-round2.md` 已删除，见历史提交 `a5ca96cd91bd88448b194fdc459c734319754f31`）。

## 1. 交付物检查

- 结构符合要求：`testdata/generators/`（157 个文件，`_lib/` 未改）、`testdata/reports/`（12 份报告与汇总）、`review/findings/`（3 个行业）；没有语料、没有工具包；没有绝对路径、`..` 或符号链接。
- 与交出时的脚本相比：122 个文件有改动（约 +11,900 / -4,800 行），没有新增或删除文件。新增代码里没有网络访问、子进程、删除文件一类调用；输出目录只在 `testdata/corpus/<行业>`，清空前核对路径。
- 修复记录：12 份报告的修复记录覆盖全部 256 条 finding（blocker 18、major 93、minor 145），每条一行；blocker 与 major 全部标为已修；不改的 minor 两条（finance-bank-13 的一个子项、media-19），理由已写。

## 2. 机器检查（Windows 10 22H2，Python 3.15.2）

先在暂存区用交回脚本与当时的工具包复验一遍，再把脚本并入仓库、合入工具包修正 A1–A7 后，在仓库里重新生成 12 个行业并复跑。下表是仓库里的最终结果。

| 行业 | 文件 | 埋设值 | 已核验 | 两种哈希种子 | winpath 问题 | windows_check 项 / 失败 / 跳过 |
|---|---:|---:|---:|---|---:|---|
| finance-bank | 149 | 1329 | 1329 | 一致 | 0 | 82 / 0 / 2 |
| energy | 147 | 1239 | 1239 | 一致 | 0 | 72 / 0 / 2 |
| insurance | 148 | 1250 | 1250 | 一致 | 0 | 73 / 0 / 2 |
| securities | 149 | 993 | 993 | 一致 | 0 | 74 / 0 / 2 |
| government | 146 | 939 | 939 | 一致 | 0 | 73 / 0 / 2 |
| manufacturing | 147 | 1134 | 1134 | 一致 | 0 | 72 / 0 / 2 |
| internet | 149 | 1123 | 1123 | 一致 | 0 | 72 / 0 / 2 |
| media | 149 | 1119 | 1119 | 一致 | 0 | 75 / 0 / 2 |
| civil-aviation | 147 | 1074 | 1074 | 一致 | 0 | 72 / 0 / 2 |
| education | 149 | 1163 | 1163 | 一致 | 0 | 73 / 0 / 2 |
| healthcare | 139 | 1265 | 1265 | 一致 | 0 | 69 / 0 / 2 |
| telecom | 148 | 1146 | 1146 | 一致 | 0 | 72 / 0 / 2 |
| **合计** | **1767** | **13774** | **13774** | | **0** | 失败 0 |

- `validate --strict`：12 个行业全部 0 错误 0 警告（基线是 350 个错误）。
- `windows_check` 的 11 类检查全部运行（含对方机器上跑不了的 7-Zip、openssl、Edge）；每个行业跳过的 2 项是本机 bsdtar 不带 liblzma、ANSI 代码页转不了 rar 中文成员名，均由 7-Zip 检查覆盖。`sshkeygen` 一类依赖工具包修正 A7（Python 3.12 起临时目录的 ACL 会被 Win32-OpenSSH 拒绝）。
- `coverage --markdown`：每个行业覆盖全部 100 个支持与部分支持的格式条目、7 种风险。
- `check_findings`：三个本地行业的复核结果全部通过（findings 现存于 `testdata/reports/review/findings/`，运行时用 `--corpus testdata/corpus/<行业>` 指定语料）。
- 跨行业扫描：没有真实的跨行业相同句子（8 组都是测试标记与样板文字）；相似度 ≥ 0.65 的 14 对与对方报告逐对判断的清单相同。其中被改判重写的一对登录页，两个文件现在只剩通用写法相同（逐行相似度 0.23）。

## 3. 人工复核

三名复核者在重新生成的语料里逐条核对 blocker 与 major 的修复，看了 83 张图片，并抽查改动过的文件与风险标签。

| 行业 | 核对条数 | 已修 | 部分修好 | 未修 | 新发现 major | 新发现 minor |
|---|---:|---:|---:|---:|---:|---:|
| finance-bank | 11 | 10 | 1 | 0 | 0 | 7 |
| energy | 12 | 11 | 1 | 0 | 0 | 2 |
| insurance | 8 | 8 | 0 | 0 | 0 | 5 |
| securities | 13 | 12 | 1 | 0 | 1 | 2 |
| government | 8 | 7 | 1 | 0 | 0 | 8 |
| manufacturing | 8 | 8 | 0 | 0 | 1 | 4 |
| internet | 9 | 8 | 1 | 0 | 2 | 6 |
| media | 13 | 12 | 0 | 1 | 0 | 5 |
| healthcare | 13 | 12 | 1 | 0 | 0 | 4 |
| civil-aviation | 7 | 6 | 1 | 0 | 1 | 4 |
| education | 5 | 4 | 1 | 0 | 1 | 3 |
| telecom | 9 | 9 | 0 | 0 | 0 | 5 |
| **合计** | **116** | **107** | **8** | **1** | **6** | **55** |

新发现的 6 条 major：securities 月度预警明细 520 条里 499 条集中在月末一天；manufacturing、internet 各有一个 `known_hosts` 的第 4 条哈希条目没有登记；internet 一张白板照片的测试标记被画成灰色矩形、压住最后一行文字；civil-aviation 的包机旅客名单与 education 的新生名单里姓名与性别不一致（与 healthcare-04 同类）。部分修好、未修与全部新发现都进入第二轮修复清单。

## 4. 工具包修正（对方报告的 A1–A7，已合入 `testdata/tools`）

- A1：加密的 PKCS#8 PEM 与带口令的 OpenSSH 私钥用候选口令解开（口令说明里提到该文件的先试）；解不开时按「加密内容无法解开」报错。
- A2：`write_navicat_ncx` 的 `win_user`、`write_ipynb` 的 `meta_key` 参数（默认值不变）。
- A3：邮件附件的 `content_type` 已带 charset 时不再重复写。
- A4：`PptxBuilder` / `make_pptx` 的 `footer_date` 参数（默认不变，传 `True` 取构建器日期）。
- A5：`write_har` 的 `timings` 与 `page_timings` 参数（默认不变）。
- A6：登录截图只在 https 地址前画锁（http 登录页的截图字节因此变化）。
- A7：`windows_check` 的 `check_sshkeygen` 在 Windows 上把私钥副本的 ACL 收紧为只授当前用户。

合入后，用新工具包对 12 个行业复验结果不变（第 2 节）；四个加密私钥（finance-bank 两个、healthcare 一个、government 一个）都被各自埋设的口令解开。
