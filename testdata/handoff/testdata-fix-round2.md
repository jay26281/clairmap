# 测试数据第二轮修复需求（2026-11-30）

本文件自成一体，但**沿用上一轮的 `testdata-fix-requirements.md`**（下称"上一轮需求"）：第 4 节跨平台要求、第 6 节修复要求、第 7 节验收、第 9 节报告格式继续有效，本文只写差异。命令在压缩包解开后的根目录运行（与 `testdata/` 同级），跑 fmtkit 的命令先 `cd testdata/tools`。

## 1. 背景：为什么还有第二轮

你上一轮交回的 12 个行业生成脚本，我方已在 Windows 上重新生成并复验：

- **机器检查全部通过**：生成成功；两种 `PYTHONHASHSEED` 下逐字节一致；`validate --strict` 0 错 0 警；`winpath_check` 0 问题；`windows_check` 失败 0；coverage 100 项、7 种风险全覆盖；3 个本地行业的 `check_findings` 通过；跨行业扫描没有新增照抄。
- **三名复核者在重新生成的语料上逐条核对了上一轮 256 条 findings 中的 116 条**（全部 blocker 18、全部 major 93，加抽验的 minor 5）：**107 条已修，8 条部分修好，1 条未修**（media-16）。部分修好的 8 条里 7 条是 major。另外在抽查中新发现 **major 6 条、minor 55 条**。这些条目由第二轮复核按行业重新整理成本轮清单：同一缺陷合为一条（securities 的新 major 并入 securities-r2-01）、与续修条目重合的并进续修条目、核实后撤销 6 条（第 2 节第 3、4 条），所以清单里的条数与这里的数字不能逐条相加；major 由 7 + 6 变成续修与新发现合计 11 条，是因为 finance-bank-10 剩下的问题降为 minor、securities 的新 major 并入了续修条目。
- **工具包问题 A1–A7**（你在 `fix-summary.md` 第 8 节报告的缺陷）已由我方合入 `testdata/tools`。其中一部分能直接消除内容里的残留（pptx 页脚日期、lcbnk 缩写、加密私钥的 `password_reuse`、charset 重复、HAR 计时），本轮顺带处理。

**按是否影响产品测试分级（2026-11-30 更新）。** 测试数据是给产品测试用的：在不影响产品正常测试的前提下，不要求测试数据处处准确。所以每条 finding 都标了 `test_impact`：

- **必修 24 条**：会让解析或评测出错的问题——标注（planted、risks、ocr_text）与文件不符或漏标（10 个行业的 known_hosts 哈希条目漏登记；4 把加密私钥缺 `password_reuse`；government-r2-08、internet-r2-05 的风险标签缺依据；internet-r2-03、manufacturing-r2-03、telecom-r2-02 的图片文字与 `ocr_text` 对不上）、格式不合规范（telecom-r2-01 的 HAR；energy-r2-02、insurance-r2-03 的 charset 重复，新工具包已修，重新生成即可）、违反虚构规则（internet-r2-07、manufacturing-r2-04、media-r2-05 的真实单位、平台与节目名）。
- **可选 97 条**：时间、数字关系、叙事一致、姓名与性别、模板化文字、工具包默认值残留（证书与密钥库时间、页脚日期、缓存库时间、lcbnk 等）只影响真实感，不影响解析、抽取与评测。可以不修；顺手修了照常记录，但不能因此引入新问题。

所以第二轮要做的是：把必修的 24 条修掉；可选的量力而行。

**本轮清单：`round2/findings/<行业>.json`（易读版 `.md`），共 121 条：必修 24、可选 97（blocker 0、major 19、minor 102）。** 来源：续修上一轮 10 条（8 条部分修好、1 条未修、1 条残留）、复核者新发现 50 条、补充改进 61 条（工具包新参数、加密私钥 `password_reuse`，以及主会话两次全语料扫描补充的同类残留：文本里的默认值，二进制字段与元数据里的默认时间，known_hosts 漏登记，ovpn 里的虚构 PEM 块）。编号有 6 处空缺（manufacturing-r2-05、civil-aviation-r2-08、education-r2-05、insurance-r2-08、securities-r2-07、internet-r2-11），是我方核实后撤销的条目（第 2 节第 3、4 条），不要找；新补的条目不复用撤销的编号，所以 internet 从 internet-r2-12 接着编。

| 行业 | 条数 | 必修 | major | minor | 主要内容 |
|---|---:|---:|---:|---:|---|
| finance-bank | 12 | 2（r2-08、r2-10） | 1 | 11 | 大额现金登记金额出区间（finance-bank-10 续）；BEPS 时间、msgId、归档命令数等日志矛盾；2 把加密私钥补 `password_reuse`；证书签发时间；哈希 known_hosts 漏登记 3 条；JKS 条目时间；ATM 登录页页脚年份 |
| energy | 6 | 2（r2-02、r2-05） | 1 | 5 | 3 份 pptx 页脚日期（energy-14 续）；eml charset；缓存库时间戳；根 CA 与两张叶证书签发时间；known_hosts 漏登记第 4 条；JKS 条目时间 |
| insurance | 10 | 2（r2-03、r2-10） | 1 | 9 | 日终日志收尾数字、现金流导出日期、工号等差；lcbnk、页脚日期、缓存库、证书签发时间（含口令登记表的到期日）；known_hosts 漏登记第 4 条；JKS 条目时间 |
| securities | 9 | 1（r2-09） | 2 | 7 | 异常交易预警 520 条里 499 条挤在 9/30（securities-10 续）；`%%` 残留；清算核对表与日志不符；证书签发时间；known_hosts 漏登记第 4 条；JKS 条目时间 |
| government | 14 | 2（r2-08、r2-11） | 1 | 13 | CTI 日志与来电 CSV 通话时间对不上（government-06 续）；大屏、证书、请示、手册、MCU 地址；加密印章私钥；设备配置时间；JKS 条目时间；交接文档里登录页的页脚年份 |
| healthcare | 9 | 2（r2-06、r2-07） | 2 | 7 | 医保自查报告 `72%%` 与"最大 18 份占 29%"（healthcare-09 续）；住院费用量级；HL7 PV1；加密 OpenSSH 私钥；known_hosts 漏登记 4 条；JKS 条目时间；ovpn 虚构 PEM 块 |
| internet | 13 | 4（r2-02、r2-03、r2-05、r2-07） | 3 | 10 | K8s 审计 objectRef（internet-07 续）；known_hosts 漏登记第 4 条；白板照片标记被遮；真实云厂商名；JKS 条目时间；根 CA 起点与 legacy-admin 证书链；ovpn 虚构 PEM 块 |
| media | 8 | 1（r2-05） | 0 | 8 | 融媒体 pptx 内嵌大屏日期未修（media-16 续）；客户端证书过期；lcbnk；真实节目名；JKS 条目时间 |
| manufacturing | 7 | 3（r2-01、r2-03、r2-04） | 1 | 6 | known_hosts 漏登记第 4 条；MES 日志、便签照片、真实银行名；JKS 条目时间 |
| civil-aviation | 11 | 1（r2-11） | 3 | 8 | 批注挂错行（civil-aviation-06 续）；旅客姓名与性别随机错配；2025 年报告引用割接后新机；证书签发时间；known_hosts 漏登记第 4 条；JKS 条目时间 |
| education | 11 | 1（r2-10） | 3 | 8 | 值班日志模板句仍占 73%（education-04 续）；新生姓名与性别错配；缓报到名单对不上；证书签发时间；known_hosts 漏登记第 4 条；JKS 条目时间；ovpn 虚构 PEM 块 |
| telecom | 11 | 3（r2-01、r2-02、r2-10） | 1 | 10 | HAR 计时；便签照片；地址池利用率；实名抽样姓名与性别；openapi 占位值；证书签发时间；known_hosts 漏登记第 4 条；JKS 条目时间 |

**压缩包内容**（本包同时装着第 8 节的新实体类型补充任务；两段合成一个任务、一次交付，先做本文件这一段）：

| 路径 | 用途 |
|---|---|
| `README.md` | 本包说明：一个任务的两段、先后顺序与一次交付 |
| `testdata-fix-round2.md` | 本文件（第一段） |
| `testdata-fix-requirements.md` | 上一轮需求（沿用部分见开头） |
| `review-rubric.md` | 上一轮的复核细则，major / minor 的分级口径以它为准 |
| `round2/findings/<行业>.json`、`.md` | 本轮清单 |
| `review/findings/<行业>.json`（9 个行业另有 `.md`）、`README.md` | 上一轮的 findings；`【续 xxx】`的原条目在这里 |
| `testdata/generators/` | 上一轮交回并通过复验的 12 个行业脚本与 `_lib/`，**这是你要修改的东西** |
| `testdata/reports/` | 上一轮的 12 份行业报告、`fix-summary.md`，以及我方的复验记录 `verification-2026-11-30.md` |
| `testdata/tools/` | 合入 A1–A7 与 A8（第 3 节）的 fmtkit，**不要修改** |
| `testdata/README.md` | 虚构数据规则、manifest 格式、风险口径 |
| `scripts/` | `peek.py`、`hash_corpus.py`、`corpus_diff.py`、`xindustry.py`、`check_findings.py`，以及本轮新增的同类残留扫描 `residue_scan.py` 与它的自测 `residue_selftest.py`（第 6 节第 12 项，只作参考）、我方的验收脚本 `accept_round2.py`（交付前可以自己跑一遍，用法见文件开头） |
| `reference/corpus/<行业>/` | 我方用**本包的工具包与生成脚本**在 Windows 上生成、已复验的语料，图片里的中文是真实字形；只读参考，不要交回 |
| `testdata-entity-addendum.md`、`docs/` | 第二段（新实体类型补充）的需求与它引用的本体、ADR、需求清单，这一段用不到 |

## 2. 任务范围

1. **逐条处理 `round2/findings/<行业>.json`**，id 形如 `energy-r2-01`。**必修**（`test_impact` 为“必修”）全部修；**可选**的可以不修，修了照常记录，没修的不用写理由。major / minor 只表示问题本身的轻重，不再决定修不修。每条 finding 的 `issue` 开头有来源标记：`【续 xxx-NN】`（上一轮条目没修干净，引用原 id，原条目见 `review/findings/<行业>.json`）、`【新发现】`、`【补充·footer_date】` / `【补充·password_reuse】` / `【补充·扫描】`（我方补充的同类残留）。`fix` 是建议，可以换做法，但要在修复记录里写明。
2. **不得引入新问题。** 只改 finding 涉及的脚本与函数；除 finding 要求外，不新增、不删除、不改名文件；改一处就查所有引用同一实体的文件；改动会移动随机序列的修复（姓名取字、日期分布），要确认被其他文件引用的实体是固定值而不是靠同一随机序列碰巧一致。改动范围用第 6 节的 `corpus_diff` 核对。
3. **外链标签不改**：复核者曾对 manufacturing 的 `PLM/scripts/plm_backup.sh`、`设备动力部/工程师站/map_eng.bat` 的 `external_reference_honeytoken` 提出质疑。我方核实：`testdata/README.md` 的风险口径把 UNC 路径明列为外链类引用，上一轮 `fix-summary.md` 第 5 节的取舍也是"声明 `unc_path` 的文件保留该标签"，两个文件都声明了 `unc_path`，标签正确，该条（原 manufacturing-r2-05）已从清单删除。不要改这两个文件的标签，也不要为此复查其他行业。
4. **区号可以是真实区号**：复核者把总机、热线用 0573（嘉兴）这类真实区号记成"与虚构城市不配套"。按 D28（`testdata/README.md` 第 4 条），号码按真实格式与真实号段取值、可以与真实号码重合，区号是号码的一部分，所以真实区号不是缺陷；5 个行业的 0573 条目（原 civil-aviation-r2-08、education-r2-05、insurance-r2-08、internet-r2-11、securities-r2-07）已撤销。只要求同一单位在本行业里的总机、热线区号与邮编前后一致。上一轮 healthcare-15 与 government 改用的未分配区号也不用改回。
5. **本轮不处理**（不要顺手改）：docx 正文字数口径（生成器 `quota.py` 按去空白字符数计 1500，已满足；复核者按汉字数计会有不足，另行裁定）；区号（第 4 条）；新实体类型（见第 8 节）；`testdata/tools/`（不得修改）与 `testdata/generators/_lib/`（共享库，本轮没有 finding 要求改）；**工具包留在内容里的生成工具痕迹**：PDF 的 Producer / Creator 写着 fmtkit、ODF 的 `meta:generator`、OFD 的 Creator、drawio 的 `host` / `agent`、邮件 Message-ID 的 `fmtkit.` 前缀。这一类上一轮在 finance-bank-13 里提过，finance-bank 已在脚本里改掉其中的 PDF Producer / Creator 与 drawio host / agent（保留即可），它的 ODF `meta:generator` 与邮件 Message-ID 和其余行业一样仍带 fmtkit。这些都由我方之后在工具包里统一改默认值，本轮不要在脚本里逐个改；`scripts/residue_scan.py --fingerprints` 会列出它们，只作参考，不计入验收。

## 3. 工具包变化（A1–A8 合入之后）

细节见 `testdata/tools/README.md`：第 3.3 节末尾"写入器的可选参数"与"取值函数的可选参数"、第 5.1 节（validate）、第 5.5 节（windows_check）、第 8 节第 10–12 条。**所有新参数的默认值保持旧输出，旧脚本生成的字节不变**，只有两处行为修正例外：A3（energy、insurance 各 1 封 eml 的附件头不再有重复的 charset，重新生成就变）与 A6。

| 编号 | 变化 | 与本轮的关系 |
|---|---|---|
| A1 | `validate` 能用候选口令解开 PKCS#8 `ENCRYPTED PRIVATE KEY` 与带口令的 OpenSSH 私钥并核验；口令不对或解不开报"加密内容无法解开"（类别 password）。口令埋设项的 `note` 写"用于打开 <路径>"，validate 会先试它。**每试一个 OpenSSH 口令约 30 秒**（结果缓存在 `testdata/tools/.fmtkit-cache`），所以 note 必须写对 | finance-bank 2 个、healthcare 1 个、government 1 个加密私钥现在可以补 `password_reuse`。冷缓存下 finance-bank、healthcare 的 validate 约 40 秒，其余 5–9 秒 |
| A2 | `write_navicat_ncx(…, win_user=)`、`write_ipynb(…, meta_key=)` | 默认值仍是 `lcbnk`（澜川银行缩写）。其他行业传本单位的用户名与中性键名 `test_sample`，不再靠字节替换 |
| A3 | `mail.eml` 附件的 `content_type` 已含 `charset=` 时不再追加第二个 | energy、insurance 重新生成即可消除；附件转文本也按声明的字符集解码 |
| A4 | `PptxBuilder(footer_date=None)`（`make_pptx` 同样接受）：`True` 取构建器的 `dt`，`str` 原样写入，`datetime/date` 取年月日；同时写页脚日期与备注母版 | **12 个行业的 36 个 pptx/pptm 的母版里仍是 `2024/5/20`，每个行业传 `footer_date=True`**。默认不跟随 `dt`，不传则字节不变 |
| A5 | `write_har(…, timings=, page_timings=)`；没给 `wait` 时 `wait = time − 其余非负各段之和` | telecom 的 HAR 不再事后 patch JSON |
| A6 | `images.login_screen` 只有 `https://` 开头的 `url` 才画安全锁 | **行为修正，不是可选参数**：civil-aviation、education、energy、insurance、media 各 1 张 `http://` 登录截图与你上一轮生成的相比字节会变（锁图标消失，文字与 `ocr_text` 不变，manifest 不变）。`reference/corpus` 已是新工具包生成的，含这一变化；这不是你的改动，也不在你的 `corpus_diff` 范围里（第 4 节第 1 步的基线-2 用新工具包生成） |
| A7 | `windows_check` 对 ssh-keygen 的私钥文件 ACL 处理 | 只影响 Windows 上的验收，你不用做什么 |
| A8 | `ids.person_name(rng, sex=None)`：传 `"男"` / `"女"`（或 `M` / `F`）时按性别取名；不传与旧版逐字相同 | civil-aviation-r2-02、education-r2-02、telecom-r2-04 的姓名与性别错配用它修：先定性别，再 `ids.person_name(rng, sex=性别)`，身份证用 `ids.id_card(rng, birth=…, male=(性别 == "男"))`。不要在行业脚本里另造字池（healthcare 上一轮自己的字池可以保留） |

另外三个早就有、但上一轮多数行业没用上的参数：

- `sqlitefmt.make_sqlite(…, dt=)`：标记表 `test_sample_marker.generated_at` 取 `dt`，不传就是 `2024-05-20 09:30:00`。9 个行业的缓存库漏传，本轮补上。
- `pki.jks_keystore(…, dt=)`（`crypto.jks_keystore` 是同一个函数）：JKS 里每个条目的 8 字节创建时间戳取 `dt`，不传就是工具包默认时间。12 个行业的 JKS 都漏传，各行业清单里各有一条。这个时间戳与证书的 notBefore 是两回事，改证书签发时间不会顺带改掉它。
- `opsfmt.write_ovpn(…, ca=, cert=, key=)`：为 `None` 时写的是 `fake_pem` 虚构块（函数说明里写明“非合法 DER”）。要内联就传真实 PEM 文本（str）：`crypto` 生成的证书用 `证书.data.decode("utf-8")`，私钥用 `证书.meta["key_artifact"].data.decode("utf-8")`（`.data` 是 bytes、`key_artifact` 是 Artifact，直接传会报 TypeError / AttributeError；government 的 `g_netops.py` 第 177 行就是这样写的），不要这一块就传空串（`key` 也可以传 `False`）。education、healthcare、internet 各有一份 ovpn 还是虚构块。

## 4. 工作顺序

**第 0 步：解包并回归工具包。** `python -m fmtkit.selftest --out <临时目录>/fmtkit-selftest`、`python -m fmtkit._selftest.validate_check`（含 A1 新增的加密私钥用例）。结果写进 `fix-round2-summary.md`。

**第 1 步：建立基线-2。** 用**新工具包**和压缩包里**未改动**的 `testdata/generators/` 生成 12 个行业，`validate --strict` 应 0 错 0 警；把每个 `testdata/corpus/<行业>` 复制到 `baseline2/<行业>`。再与 `reference/corpus/<行业>` 逐字节比较（`scripts/hash_corpus.py`）：`reference` 就是用本包的工具包与脚本生成的，Windows 上应逐字节一致；Linux 上图片、deflate、sqlite 字节本就会不同（上一轮需求第 4 节）。有别的差异先查清并写进报告。

**第 2 步：逐行业修复，先必修，再量力处理可选。** 每条：读 `.md` → 改脚本 → 重新生成 → 用 `scripts/peek.py` 打开改过的文件确认 → 记入修复记录。必修类的问题要**全行业自查，不只改点到的文件**：known_hosts 的哈希条目数要与登记的 host 数一致；风险标签要有对应的埋设值；图片上实际能读出的文字要与 `ocr_text` 一致；不出现真实单位、平台、节目名。可选类（默认值残留、姓名与性别等）不要求自查，想顺手清理时可用 `scripts/residue_scan.py` 参考（第 6 节第 12 项）。

**第 3 步：每个行业验收**（第 6 节）。

**第 4 步：跨行业扫描**（可以留到第二段做完后一起跑一次，见 `testdata-entity-addendum.md` 第 10 节第 3 步）。12 个行业全部重新生成后运行上一轮需求第 5 节第 4 步的 `scripts/xindustry.py`，与上一轮 `fix-summary.md` 第 6 节的结论对比，有新增的 `shared_sentences` 与 ≥ 0.65 的 `similar_scenarios` 逐条处理。

**第 5 步：写这一段的报告**（第 7 节），然后把修好后的 `testdata/corpus/` 复制一份作为第二段的基线，接着做第二段（第 8 节）。不单独打包。

## 5. 修复要求

**上一轮需求第 6 节的 12 条全部沿用。** 本轮直接适用的条款：

| 条款 | 本轮对应 |
|---|---|
| 6.1 以 id 为单位逐条处理；两种修法任选其一并写明 | 必修 24 条全部处理；可选 97 条可不修 |
| 6.2 修复不是删除；不靠删文件、删埋设值、删特征 | known_hosts 是**补登记**（漏几条补几条 host 埋设值），不是删掉哈希行 |
| 6.4 循环模板的日志按业务重写；周期性统计行不能占大半 | education-r2-01 |
| 6.5 实体一致性：改一处查所有引用 | government-r2-01（CTI 与 CSV）、government MCU 地址、finance-bank-r2-01、media 证书与登录日志、civil-aviation 的割接前后主机名 |
| 6.6 风险标签逐个文件复查；7 种风险每种 ≥ 4 个文件 | 4 个加密私钥补 `password_reuse`；government 的 `seal-server_enc.key` 现标 `plaintext_credential`，一并复核；修后核对各风险文件数 |
| 6.7 埋设值类型要对；known_hosts 哈希条目 note 写"明文为 <主机名>" | 10 个行业的 known_hosts：internet、manufacturing、energy、insurance、securities、civil-aviation、education、telecom 各漏第 4 条，healthcare 漏第 4–7 条，finance-bank 的 `keys/known_hosts_hashed` 漏第 2、3、5 条 |
| 6.8 数量下限与覆盖 | 每个行业修后仍须满足 |
| 6.9 文件路径保持稳定 | 本轮没有改名需求 |
| 6.10 只改本行业自己的脚本 | 不动 `_lib/` |
| 6.11 一切虚构，不写真实单位名 | internet 的腾讯云、阿里云、抖音，manufacturing 的农业银行，media 的《新闻联播》（区号不在此列，见第 2 节第 4 条） |
| 6.12 不得削弱检查；没运行的检查不写成通过 | 同上 |

本轮另加四条：

1. **修根因，不叠补丁。** 例如：civil-aviation 的批注行号公式、known_hosts 登记时的 `a.meta["hosts"][:3]` 切片（8 个行业）与 finance-bank 的 `for i in (0, 3, 5)`、K8s 审计 objectRef 的解析、energy 的 `pptx_master_date` 字节替换（改用 `footer_date` 后删掉）。
2. **不要再新增工具包默认值**（语料里已有的默认值残留都是可选项，可以不修；以下是你改动或新写代码时的要求）：`DEFAULT_DT`（2024-05-20 09:30）、`lcbnk`、`2024/5/20`、`fake_pem` 虚构块。凡带 `dt` 参数的写入器（`dashboard_screenshot`、`login_screen`、`make_sqlite`、`PptxBuilder`、`write_huawei_vrp`、`write_cisco_ios`、`jks_keystore` 等）都显式传业务时间；证书（`ca_certificate`、`server_certificate`、`client_certificate`、`certificate`）显式传 `not_before` 与 `days`；`write_ovpn` 要内联证书就传真实 PEM。业务时间本身也不要恰好落在 2024-05-20：finance-bank 与 internet 的根 CA 就是显式传了这一天，扫描与验收无法与默认值区分（finance-bank-r2-09、internet-r2-13）。healthcare 的时间线本来就在 2024 年，第 6 节第 12 项白名单里登记的 2024-05-20 业务日期是有意设定，不要去改。
3. **修复记录写具体的验证方式。** 写"脚本里断言 X"或"peek 读到 Y"，不写"已检查"。上一轮 media-16 的记录写了"大屏截图传 `dt(7,30,9,30)`"，脚本里其实没有这个参数，所以没修成。
4. **有数字关系的修复要在脚本里断言**：金额区间、合计与占比、msgId 单调、时间先后、命令条数、利用率等。

## 6. 验收

沿用上一轮需求第 7 节的第 1–7 项和第 9 项（第 8 项 `check_findings` 只针对上一轮的新复核，本轮不用）。命令不变：生成、`validate --strict`（不得用 `--allow-incomplete`、`--allow-unlisted`、`--skip-unavailable`、`--no-generator-check`）、两种 `PYTHONHASHSEED` 比较、`winpath_check`、coverage、`windows_check`。第 7 项的修复记录改为：**该行业每条必修 finding 都有一行，全部"已修"并写验证方式；可选条目修了的也列一行，没修的不用写。** 另加：

| # | 检查 | 通过条件 |
|---|---|---|
| 10 | **改动范围**：`python -I scripts/corpus_diff.py baseline2/<行业> testdata/corpus/<行业> --allow <相对路径> …` | 退出码 0，"错误"为 0，"新增文件"为 0。`--allow` 只能列 round2 findings 的 `file` 字段里的文件，以及因同一实体而必须同步修改的其他文件 |
| 11 | **偏离说明**：corpus_diff 输出的"已说明的已有文件变化"逐条写进该行业报告 | 每条对应一个 `r2` finding id，或写明同步修改的原因。`password_reuse` 加入、known_hosts 补登记的 host、ovpn 内联私钥后登记的 `private_key` 会出现在 manifest 条目变化里，属预期 |
| 12 | **同类残留自查**：`python -I scripts/residue_scan.py testdata/corpus/<行业> --show-legit`（先跑一次自测 `python -I scripts/residue_selftest.py`）。它逐文件、递归进入压缩包与邮件附件，用 manifest 登记的口令解开加密文件，检查：文本与 `ocr_text` 里的 `\d%%`、`lcbnk`、`2024/5/20` 等默认值写法；证书与 JKS 条目、压缩包成员、PDF / OOXML / ODF / OFD / CFB / msg / KDBX / HAR / 邮件头等元数据与二进制字段里的默认时间（含 UTC 写法，如 `240519160000Z`）；ovpn 等文件里的虚构 PEM 块 | **不作验收门槛**（默认值残留都是可选项，见第 1 节）；想顺手清理时可参考：退出码 0 表示非白名单命中为 0、只剩白名单里的合法命中。白名单按“行业 + 文件路径 + 取值”登记在脚本里，`--show-legit` 逐条列出并写明理由；白名单命中数照实写进报告。输出末尾“未覆盖 / 需注意”：全语料共 4 个不解密的加密私钥（finance-bank 2 个、government 1 个、healthcare 1 个，这类文件没有时间字段），按行业单独跑时只列该行业自己的，属预期；其余行业这一节应为 0 条，出现别的条目要逐条看。白名单：MobaXterm 会话文件的 `%` 分隔；批处理里 `%date:~0,4%%date:~5,2%` 的日期拼接（civil-aviation、energy、securities 的 .bat，以及 civil-aviation 补丁包 zip 内的 .bat）；healthcare 的 `pacs_storage_report.rb` 里 Ruby format 串中的 `90%%`（`%.1f%%`、`for %%f` 这类 `%%` 前不是数字的写法本来就不会命中，没有白名单条目）；healthcare 的 `体检中心VIP客户回访名单.et`、`院感监测终端与账号台账.ods` 里 2024-05-20 这一天的业务日期，以及 PACS 培训课件内嵌登录页截图页脚的版权年份 `Copyright © 2024`（该行业时间线就在 2024 年）；finance-bank 自己的 `lcbnk`。自己用 `fmtkit.extract` 核对加密文件时要把口令作为第 3 个参数传入，否则看不到加密 certBag 里的叶证书 |
| 13 | 跨行业扫描（第 4 步） | 写进 `fix-round2-summary.md` |

`corpus_diff.py` 原本为"只做加法"设计，用在这里是因为它能列出所有变化的文件和 manifest 条目，`--allow` 的清单就是你的改动范围声明。只要有未声明的差异，就说明改了不该改的东西。也可以用 `scripts/hash_corpus.py list/diff` 做逐文件 sha256 比较。

我方复验：在 Windows 上重新生成，重跑第 1–6 项与 `corpus_diff`，必修条目逐条核对，可选条目只看有没有引入新问题；人工看改过的图片，抽查修复记录。

## 7. 交付物与报告格式

**不单独交付**：下面这些文件与第二段的成果放进同一个 `testdata-entity-result.zip`（`testdata-entity-addendum.md` 第 12 节），保留仓库内路径：

```text
testdata/generators/<行业>.py              （12 个行业全部放入，未改的也放，便于整体复验）
testdata/generators/<行业>/...             （如有）
testdata/generators/_lib/...               （应与压缩包里一致）
testdata/reports/<行业>.md                 （12 份：在上一轮报告末尾追加两节，其余不动）
testdata/reports/fix-round2-summary.md     （本轮汇总）
```

不要放语料、`baseline2/`、`reference/`、工具包与 findings。

**每个行业报告追加两节**（中文，如实）：

1. `## 第二轮修复记录`：每条必修 finding 一行（修了的可选条目也列出），格式同上一轮需求第 9 节：`id | severity | 处理 | 改了什么（脚本文件与函数）| 怎么验证的`。findings 之外顺带修的，另列。
2. `## 第二轮验收结果`：第 6 节沿用的上一轮第 1–6 项（生成、validate、确定性、winpath、coverage、windows_check）命令的实际输出摘要（validate 汇总行与基线-2 对比、确定性、winpath、coverage 本行业行、windows_check 汇总）、`corpus_diff` 结果与偏离说明、同类残留自查的命中数、抽查的 10 个文件。

**`fix-round2-summary.md`** 写：第 0 步回归结果；基线-2 与 `reference/corpus` 的比较；12 个行业汇总表（文件数、埋设值数、r2 finding 的 major / minor 已修与不改数、validate、确定性、winpath、corpus_diff）；跨行业扫描结果；发现的工具包问题；没做到的地方。没做到就写没做到，没运行的检查不要写成通过。

## 8. 与新实体类型补充任务的关系

两段合成一个任务、一次交付（2026-11-30 起）：

1. 先做本文件这一段：必修 24 条全部修，可选的量力而行；按第 6 节自己验收（第 10 项 `corpus_diff` 以 `baseline2/` 为基线、`--allow` 只列 finding 里的文件）。
2. 这一段通过后，把修好后的 `testdata/corpus/` 整个复制成第二段的基线（`testdata-entity-addendum.md` 第 10 节第 1 步），再做新实体类型补充：从这里起**只做加法**，已有文件与标注不再改。
3. 两段都改同一份 `testdata/generators/`；不要并行做，免得第二段的新文件混进第一段的 `corpus_diff`（会被报成新增）。
4. 一次交付 `testdata-entity-result.zip`。我方用 `scripts/accept_round2.py` 一次验两段：与 `reference/corpus` 比较时，已有文件只允许落在 round2 清单 `file` 字段里的变化，新增文件必须登记进 manifest，`coverage --profile` 必须达标。工具包两段共用本包这一份。
