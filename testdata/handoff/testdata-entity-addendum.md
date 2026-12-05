# 测试数据新实体类型补充需求（2026-11-30）

## 1. 背景与范围

clairmap 是一款本地加密资料库与风险分析工具。它用 12 个行业的**虚构**测试资料评测解析、抽取和风险规则；每个行业有一个生成脚本，用格式工具包 fmtkit 生成该行业的全部样本文件和标注 `manifest.json`，标注就是评测的标准答案。

两件事让现有语料不够用了：

1. **实体类型从 22 个扩到 62 个**（ADR-0030）。端口服务（`service`）、网站目录与接口（`web_path`）、APP、小程序、公众号、应用与开放平台标识（`app_id`）、备案编号、公钥、设备序列号、云账号与资源、漏洞与问题编号等 40 个新类型进了本体。现有 12 个语料只覆盖原来的 22 个核心类型，新类型一个都没有埋设。
2. **D28：测试数据尽可能贴近真实**（ADR-0031）。号码类取值按真实格式与真实号段生成，校验位有效，可能与真实号码重合，这是允许的；不再要求 2099 年、`7e57`、TAC 00 一类人为标记段。名称仍然虚构，可访问目标仍然只用保留范围（第 4 节）。

**本任务**：在 12 个行业现有语料的基础上**只做加法**。

- 为每个行业新增一批场景文件：**渗透测试报告、漏洞扫描报告、等保测评整改清单、互联网暴露面清单、应急响应报告各至少一份**，再加贴合行业的 APP / 小程序 / 公众号工程配置、设备台账、云资源与运维配置等（第 6、7 节）。
- 在新文件里埋设该行业画像应覆盖的新类型，使每个行业通过 `python -m fmtkit.coverage <行业目录> --profile`（第 3.6 节）。
- 每个行业再补几份"形似但不是"的误报反例文件，`risks` 留空（第 8 节）。

**前提与起点**：本任务与同一个压缩包里的第二轮修复（`testdata-fix-round2.md`）**合成一个任务、一次交付**（2026-11-30 起）。先在本包的 `testdata/generators/`（含 `_lib/`）上做第二轮的必修项（可选项量力而行），自己按它第 6 节验收通过；再把修好后重新生成的 `testdata/corpus/` 复制一份，作为本任务"只做加法"的基线（第 10 节第 1 步），然后做本任务。前两轮的要求（风险标签口径、确定性、Windows 兼容、一切虚构）全部继续有效；只影响真实感、不影响产品测试的细节不作硬性要求（第二轮第 1 节的必修 / 可选口径）。

**交付物是修改后的生成脚本和报告，不是语料**（第 12 节），两段的成果放在同一个压缩包里。我方收到后会在 Windows 上重新生成并复验。

**当前缺口（用本包的覆盖检查对第一轮验收后的 12 个语料算出，即 `reference/corpus/` 里的那一批文件）**：12 个行业合计 240 个"画像类型"没有达到下限，至少还需埋设 442 个值；22 个核心类型都已达标。逐行业的缺口见第 7 节。第二轮修复不增加新类型，所以第二轮之后的语料里这些数字应当相同或接近；核心类型的个数可能略有变化，以你本地运行 `--profile` 的结果为准。

**各行业新类型的缺口一览**（单元格是该行业该类型还需新增的埋设值个数，`·` 表示不在该行业画像内；M1 下限 3，M2 下限 1）：

| 类型 | 阶段 | 银行 | 能源 | 保险 | 证券 | 政务 | 制造 | 互联网 | 媒体 | 民航 | 教育 | 医疗 | 电信 |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `service` | M1 | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 |
| `web_path` | M1 | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 |
| `mobile_app` | M1 | 3 | 3 | 3 | 3 | 3 | · | 3 | 3 | 3 | 3 | 3 | 3 |
| `mini_program` | M1 | 3 | 3 | 3 | 3 | 3 | · | 3 | 3 | 3 | 3 | 3 | 3 |
| `official_account` | M1 | 3 | 3 | 3 | 3 | 3 | · | 3 | 3 | 3 | 3 | 3 | 3 |
| `app_id` | M1 | 3 | 3 | 3 | 3 | 3 | · | 3 | 3 | 3 | 3 | 3 | 3 |
| `public_key` | M1 | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 |
| `social_account` | M1 | 3 | · | 3 | 3 | 3 | · | 3 | 3 | · | 3 | 3 | 3 |
| `filing_number` | M1 | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 |
| `network_zone` | M2 | 1 | 1 | · | 1 | 1 | 1 | · | · | 1 | · | 1 | 1 |
| `chat_group` | M2 | · | · | 1 | · | 1 | · | 1 | 1 | · | 1 | · | 1 |
| `device_serial` | M2 | 1 | 1 | · | · | · | 1 | · | 1 | 1 | 1 | 1 | 1 |
| `remote_access_id` | M2 | · | 1 | · | · | · | 1 | · | · | · | · | 1 | · |
| `mobile_device_id` | M2 | · | · | · | · | · | · | 1 | · | 1 | · | · | 1 |
| `product` | M2 | 1 | 1 | 1 | 1 | 1 | 1 | 1 | 1 | 1 | 1 | 1 | 1 |
| `database` | M2 | 1 | 1 | 1 | 1 | 1 | 1 | 1 | 1 | 1 | 1 | 1 | 1 |
| `file_share` | M2 | 1 | 1 | 1 | 1 | 1 | 1 | · | 1 | 1 | 1 | 1 | 1 |
| `code_repo` | M2 | 1 | · | 1 | 1 | · | · | 1 | · | · | 1 | · | 1 |
| `cloud_account` | M2 | · | · | · | 1 | 1 | · | 1 | 1 | · | · | · | 1 |
| `cloud_resource` | M2 | · | · | · | · | 1 | · | 1 | 1 | · | · | · | · |
| `object_bucket` | M2 | · | · | · | · | · | · | 1 | 1 | · | · | · | · |
| `user_group` | M2 | 1 | 1 | · | · | 1 | · | 1 | · | · | 1 | 1 | 1 |
| `ad_domain` | M2 | 1 | 1 | · | · | 1 | · | · | · | · | 1 | · | 1 |
| `webhook` | M2 | · | · | · | 1 | · | · | 1 | 1 | · | · | · | 1 |
| `id_document` | M2 | · | · | 1 | · | 1 | · | · | · | 1 | 1 | 1 | · |
| `member_no` | M2 | 1 | 1 | 1 | 1 | 1 | 1 | 1 | 1 | 1 | 1 | 1 | 1 |
| `financial_account` | M2 | 1 | · | 1 | 1 | · | · | · | · | · | · | · | · |
| `vulnerability` | M2 | 1 | 1 | 1 | 1 | 1 | 1 | 1 | 1 | 1 | 1 | 1 | 1 |
| `reported_issue` | M2 | 1 | 1 | 1 | 1 | 1 | 1 | 1 | 1 | 1 | 1 | 1 | 1 |
| **缺口类型数** | | 21 | 19 | 19 | 20 | 22 | 13 | 22 | 21 | 18 | 21 | 20 | 24 |
| **还需埋设值** | | 39 | 35 | 37 | 38 | 40 | 21 | 40 | 39 | 34 | 39 | 38 | 42 |

列依次为：银行 = `finance-bank`、能源 = `energy`、保险 = `insurance`、证券 = `securities`、政务 = `government`、制造 = `manufacturing`、互联网 = `internet`、媒体 = `media`、民航 = `civil-aviation`、教育 = `education`、医疗 = `healthcare`、电信 = `telecom`。

## 2. 压缩包内容

本文件与第二轮修复装在同一个压缩包里（目录见包根的 `README.md` 与 `testdata-fix-round2.md` 第 1 节）。本任务用到的是：

| 路径 | 用途 |
|---|---|
| `testdata-entity-addendum.md` | 本文件 |
| `testdata/tools/` | **新版 fmtkit**（README、源码、自测），两个任务共用，第二轮时已经换上。**不要修改** |
| `testdata/README.md` | 虚构数据规则（第 1–5 条的现行版本）、manifest 格式、28 个特征代码、7 个风险代码及其判定口径、62 个实体类型 |
| `testdata/generators/README.md` | 数量下限（第 2 节）、内容要求（第 3 节）、验收（第 4 节）、行业画像（第 6 节） |
| `docs/specs/ontology.md` | 实体本体：62 个类型的规范值（2.2）、易混淆类型的判定规则（2.3）、属性词表（2.4）、测试数据的取值规则（2.5）、命名空间前缀表（2.6） |
| `docs/specs/ir.md` | 文档中间表示：块、定位与质量标记的定义（第 3、4、8、10 节）；ir.md 本身没有触发表，“ir.md 结构触发表”是 fmtkit.coverage 按这几节列出的检查表（第 9 节第 2 条、第 11 节第 4 项） |
| `docs/adr/0030-entity-taxonomy-expansion.md` | 为什么扩到 62 个类型、各类型的阶段 |
| `docs/adr/0031-realistic-test-data.md` | D28：号码类取值贴近真实，哪些约束保留 |
| `docs/requirements/01-requirements.md` | 需求清单（打包时的最新版），附录 B 是格式清单 |
| `scripts/corpus_diff.py` | 比较补充前后的行业语料，检查"只做加法"（第 9、11 节） |
| `scripts/hash_corpus.py` | 确定性检查（与前两轮相同） |
| `scripts/peek.py` | 查看一个语料文件的 manifest 条目与抽取文本；`--ref` 指向包里的 `reference/`（第一轮验收版），对本任务的新文件没有参考价值 |
| `scripts/xindustry.py` | 跨行业重复扫描：相同句子与相似场景（第 11 节第 10 项） |
| `scripts/check_findings.py` | 第一轮复核任务用的，与本任务无关 |
| `scripts/residue_scan.py`、`scripts/residue_selftest.py` | 工具包默认值残留扫描与它的自测（第二轮新增，只作参考，不作验收门槛）：新文件里尽量不留默认时间、`lcbnk`、虚构 PEM 块等（第 9 节第 9 条、第 11 节第 11 项） |

包里的 `testdata/generators/`、`reference/corpus/` 是两段的共同起点：先在它上面做第二轮必修项，修完后的语料才是本任务"只做加法"的基线（第 1 节"前提与起点"、第 10 节第 1 步），不要直接拿 `reference/corpus/` 当本任务的基线。

## 3. 工具包的变化（先读）

工具包两个任务共用一份，做第二轮时已经换上；本任务开始时仍按第 10 节**先做第 0 步回归**。相对第一轮修复用的工具包，变化如下（第二轮修复用到的 A1–A8 见 `testdata-fix-round2.md` 第 3 节）；前两轮写的行业脚本不用改就能运行，现有语料的 `validate` 结果与换工具包之前一致。

### 3.1 实体类型从 22 个扩到 62 个

- `fmtkit.conventions.ALL_ENTITY_TYPES` 是 62 个类型（顺序同 `docs/specs/ontology.md` 2.2）；原来的 22 个是 `CORE_ENTITY_TYPES`（兼容名 `ENTITY_TYPES`，行业脚本与 `_lib/quota.py` 的"每类 ≥ 3 个"检查仍只针对它们，不会因为新类型报错）。
- **新增 40 个类型**：
  - M1（本阶段）9 个：`service`、`web_path`、`mobile_app`、`mini_program`、`official_account`、`app_id`、`filing_number`、`public_key`、`social_account`；
  - M2（下一阶段）20 个：`network_zone`、`chat_group`、`device_serial`、`remote_access_id`、`mobile_device_id`、`product`、`database`、`file_share`、`code_repo`、`cloud_account`、`cloud_resource`、`object_bucket`、`user_group`、`ad_domain`、`webhook`、`id_document`、`member_no`、`financial_account`、`vulnerability`、`reported_issue`；
  - M3+（之后）11 个：`asn`、`wifi`、`facility`、`file_path`、`container_image`、`file_hash`、`data_asset`、`k8s_cluster`、`vehicle_id`、`address`、`threat_entity`。
- 阶段表是 `conventions.ENTITY_PHASE`，行业画像（每个行业应覆盖哪些新类型）是 `conventions.PROFILE_ENTITY_TYPES`。**覆盖要求**：画像内的 M1 类型每类 ≥ 3 个埋设值，画像内的 M2 类型每类 ≥ 1 个，22 个核心类型每类仍 ≥ 3 个；M3+ 类型**不要求**，在场景里自然出现时（应急响应的文件哈希与威胁对象、暴露面清单的 ASN、设备台账的机房）鼓励埋设；画像外的类型不要求、也不设上限，但不要为了凑数把和该行业业务无关的类型塞进文件。

### 3.2 D28：取值默认贴近真实

- `fmtkit.ids` 的新类型生成函数**默认产出真实格式、真实号段的值**（来源级别 C，可能与真实值重合，这是允许的），不再带 `7e57`、2099、TAC 00、MCC 001 一类标记；原来的标记形态保留为可选参数 `marked=True` 或 `_b` / `_2099` 后缀的函数（`ids.MARKED_SAMPLERS`），validate 仍然接受（B 级），**本任务不需要用**。
- 登记表是 `ids.SAMPLERS`（类型 → 该类型的默认生成函数，`public_key` 需要密钥对象所以另用 `ssh_public_line` 与 `ssh_fingerprint`），标记形态登记在 `ids.MARKED_SAMPLERS`。函数的签名与每个类型的级别见 `tools/README.md` 3.4，逐类型速查见第 5 节。
- 生成函数返回 `ids.Val`（`str` 的子类）：文本原样就是 `planted` 的 `value`，`.normalized` 是期望规范值，`.grade` 是来源级别。登记写法 `planted(类型, v, where, **v.kw())`，规范值与级别自动带上。
- 来源级别 A / B / C / N 由 validate 逐值计算，**只作记录，不设门槛**；manifest 里写了 `fictional_grade` 就必须与算出值一致，不一致算错误。所以**用 `ids` 函数产出的值就用 `v.kw()`，手写的值（口令、域名、旧类型的值）不要自己写级别**。
- 旧类型（`id_card`、`bank_card`、`uscc`、`mobile`）的生成方式不变。现有语料不重新生成，也不收紧。

### 3.3 `planted` 的新字段

| 字段 | 何时写 | 说明 |
|---|---|---|
| `normalized` | 值的规范形式与原文不同：命名空间类（`android:com.…`、`wechat:wx…`、`qq:…`、`imei:…`）、`service`（`主机:端口/协议`）、`web_path`（`站点#路径`）、`public_key`（`SHA256:` 指纹）、`member_no`（`kind#号码`）等 | validate 对规范值做命名空间与格式检查；`ids` 函数的 `v.kw()` 自动带上 |
| `parts` | 值由两个以上单元格或位置拼成：`service` 的主机与端口、`reported_issue` 的编号与描述 | 列出各段原文，validate 与 `check=True` 逐段核对都在文件文本里；此时 `value` 写规范文本，不要求原样出现 |
| `attributes` | 想给评测提供类型细分：`service_name`、`state`、`id_kind`、`credential_kind`、`platform`、`url_kind` 等（词表见 `ontology.md` 2.4） | 字符串、数字或布尔值的键值，validate 只检查类型 |
| `fictional_grade` | 见 3.2 | A / B / C / N |

### 3.4 validate 对新类型的检查（常见的踩坑点）

`validate` 为 62 个类型各登记了检查器，**没有登记的类型一律拒绝**。要点（完整规则见 `tools/README.md` 5.1）：

- **可访问目标**（`service`、`web_path`、`url`、`webhook`、`file_share`、`code_repo`、`container_image` 等）的主机只能是保留域名、文档地址段或私网地址；真实应用深链 scheme（`weixin://`、`alipays://`、`mqq://`……）一律拒绝；自定义深链只能是虚构单位拼音加 app（`lanchuanapp://`）。
- **号码类与标识类只核对格式有效性**（长度、字符集、校验位、日期与年份范围、号段格式），不要求任何标记段：包名是反向域名且组织段不得是真实品牌；`wx` / `ww` / `gh_` / `cli_` / Team ID / 支付宝 AppID / 商户号 / `__UNI__` 按真实格式；备案号带省份简称与合理年份；公安备案号的区划码真实且与省份一致；漏洞编号用真实格式的 CVE / CNVD / CNNVD；IMEI、ICCID 过 Luhn；IMSI 的 MCC 是真实国家码；IBAN 国家码与长度对应并通过 mod-97；车牌带真实省份简称；VIN 校验位有效。**这些规则用 `ids` 里的函数取值时自动满足**，手写值时按它们来。
- **名称类**（`mobile_app`、`mini_program`、`official_account`、`wifi`、群名等）必须带虚构单位的拼音或简称，并且不得命中内置的真实名黑名单（`database`、`product`、`address` 不要求单位标记，但同样不得命中黑名单）。**不要自己造需要登记品牌词的名称**（`conventions.INDUSTRY_BRAND_WORDS` 在工具包里，你不能改）：App、小程序、公众号、群名一律用 `ids.mobile_app_name`、`ids.mini_program_name`、`ids.official_account_name`、`ids.chat_group_name`（它们按行业取虚构单位的简称与拼音）。
- **真实名黑名单**：`validate.REAL_NAME_BLACKLIST`（97 个：真实银行、运营商、互联网与安全厂商、国产化厂商、政务平台名等，如华为、阿里云、新华三、深信服、国家电网）出现在名称类与产品名里会被拒绝。商业设备与国产化产品用虚构品牌（`ids.product("玄武防火墙", "NF6000", oss=False)`），公开的开源与通用软件（OpenSSH、nginx、Tomcat、MySQL、Redis、Linux 发行版）可以用真实名与版本。
- **`product` 的来源级别由名称算出**：名称首词在检查器的开源名单里（apache、tomcat、nginx、mysql、redis、openssh、linux、ubuntu、kubernetes、log4j、spring 等）为 A，其余（商业数据库、Windows、各类设备）为 N；用 `ids.product(...)` 时 `oss=` 要与此一致，写错是错误（`fictional_grade` 不一致）。不确定就手写 `planted("product", 文本, where, normalized=…)` 不带级别，或用 `fmtkit.validate.check_entity("product", 文本, None)` 先取 `(问题, 级别)`。
- **地址（`address`）**：不得含真实省市名，门牌号取 9000 以上；用 `ids.address`。
- **`service` 的 `value`** 是 `<主机>:<端口>/<协议>`。主机与端口在文件里分处不同位置（nmap 的"Nmap scan report for"行与下面的 `22/tcp` 行、表格里分在两个单元格）时，必须写 `parts=[主机原文, "22/tcp 原文"]`；只有主机与端口紧挨着出现（`10.12.5.40:8080`）才可以不写 `parts`。
- **`web_path`**：站点只出现在抬头、`servers`、Host 头等上下文里时，规范值写 `<站点>#<路径>`（`normalized`），`where` 写清站点来源。
- 登记时一律 `check=True`：值若被折行、被转义、只画在图片里，生成时就会报错，而不是等到最后 validate。
- 正文里出现的真实应用深链 scheme 会报警告（`--strict` 下算失败）。
- 前两轮的规则全部有效：`risks` 可以为空；风险标签按判定口径核对；加密文件的口令作为 credential 埋设在另一个文件里。

### 3.5 自测样例模块：新类型的场景模板

`tools/fmtkit/_selftest/` 下有六个模块，生成 28 个贴近安服一线资料的样例文件（背景是虚构单位澜川商业银行），**是你写新场景的模板**：先读它们，再按各行业的业务改写，不要照抄。

| 模块 | 样例文件 | 对应本任务的场景 | 主要新类型 |
|---|---|---|---|
| `surface` | `scan/nmap_dmz_20240520.txt`、`scan/masscan_exposure_20240520.log`、`scan/fscan_internal_20240520.txt`、`scan/dirsearch_oa_20240520.txt`、`scan/openapi_mbank_gateway.json`、`exposure/互联网暴露面清单_2024Q2.xlsx` | 漏洞扫描与暴露面清单（第 6 节 A2、A4） | service（主机与端口分处，用 parts）、web_path（规范值 `站点#路径`）、product、asn、certificate、filing_number、file_share |
| `assess` | `assess/渗透测试报告_核心业务系统_V1.0.docx`、`assess/等保整改清单_2024.xlsx` | 渗透测试报告与等保整改清单（A1、A3） | reported_issue（编号与描述分列，用 parts）、vulnerability、network_zone、business_system、filing_number（mlps 与软著）、file_hash、file_path、threat_entity、ad_domain、user_group、data_asset |
| `mobileapp` | `mobile/android/AndroidManifest.xml`、`build.gradle.kts`、`keystore.properties`、`mobile/ios/Info.plist`、`mobile/mp/wechat/{project.config,app,ext}.json`、`mobile/公众号运营交接文档.docx` | APP、小程序与公众号工程配置（B） | app_id（包名、wx / ww AppID、Team ID、SDK 标识、支付宝 AppID）、mobile_app、mini_program、official_account、social_account、chat_group、filing_number |
| `cloudops` | `cloud/kubeconfig`、`cloud/prod-infra.tfstate`、`cloud/docker-compose.yaml`、`cloud/alert-bridge.yaml`、`ops/ssh/authorized_keys`、`logs/bastion-sshd.log` | 云资源与运维配置（D） | cloud_account、cloud_resource、object_bucket、webhook、chat_group、public_key、container_image、k8s_cluster |
| `assets` | `assets/设备资产台账_网点终端.xlsx`、`assets/员工信息登记表_2024.xlsx`、`assets/对公客户开户信息_2024Q2.xlsx` | 设备与人员台账（C） | device_serial、remote_access_id、mobile_device_id、member_no、id_document、social_account、financial_account、vehicle_id、address |
| `negative` | `negative/ci_build_20240520.log`、`negative/PaymentService.java`、`negative/运维周报_第20周.md` | 误报反例（第 8 节） | `risks` 为空；不埋设 app_id、service、web_path、file_hash 等易误报类型 |

自测语料里新类型的埋设数量与风险标签写法可以直接对照：跑完 `python -m fmtkit.selftest --out <临时目录>/fmtkit-selftest` 后，`python -m fmtkit.coverage <临时目录>/fmtkit-selftest/corpus --profile --all` 列出每个类型的个数（它只缺核心类型 `password_hash`，自测没有口令哈希场景），样例文件直接打开看即可。

### 3.6 行业画像覆盖检查：本任务的验收命令

```bash
cd testdata/tools
python -m fmtkit.coverage ../corpus/<行业> --profile              # 缺口表；有缺口退出码 1，达标 0
python -m fmtkit.coverage ../corpus --profile --markdown          # 全部行业，Markdown 表格
python -m fmtkit.coverage ../corpus/<行业> --profile --all        # 列出每个应覆盖类型的现有个数、文件数、不同值个数
python -m fmtkit.coverage ../corpus/<行业> --profile --min-distinct 2   # 另要求每类至少 2 个不同的值（见下）
```

- **下限**：核心 22 类每类 ≥ 3；画像内 M1 类型每类 ≥ 3；画像内 M2 类型每类 ≥ 1；计数按 manifest 里 `planted` 条目个数。
- **不同值**：默认只数个数，埋设值全是同一个值的类型会提示。**同一个值重复登记不算覆盖**：每个画像内的 M1 类型请有至少 2 个不同的值（App、小程序、公众号若业务上确实只有一个，至少在 3 个文件里出现，并在报告里说明），交付前用 `--min-distinct 2` 再跑一遍，不通过的类型写进报告。
- 输出里"画像外已埋设"只是提示，不影响结果。
- 目标量：硬下限只是门槛。为了让评测有区分度，请尽量做到下表的目标量（达不到的在报告里写明）。

| 类型 | 目标（个数 / 文件数） | 类型 | 目标 |
|---|---|---|---|
| `service` | ≥ 20 / ≥ 4 | `web_path` | ≥ 12 / ≥ 4 |
| `app_id` | ≥ 10 / ≥ 4 | `filing_number` | ≥ 8 / ≥ 3 |
| `public_key` | ≥ 5 / ≥ 2 | `social_account` | ≥ 6 / ≥ 2 |
| `mobile_app`、`mini_program`、`official_account` | 各 ≥ 4 / ≥ 3 | 其余画像内 M1 类型 | ≥ 5 |
| `reported_issue` | ≥ 10 / ≥ 3 | `vulnerability` | ≥ 6 / ≥ 3 |
| `device_serial`、`member_no` | ≥ 10 | 其余画像内 M2 类型 | ≥ 3 / ≥ 2 |

## 4. 取值规则（`testdata/README.md` 第 1–5 条的现行版本）

| 类别 | 规则 |
|---|---|
| **必须虚构：名称** | 单位、人员、部门、业务系统、APP、小程序、公众号、品牌、群名、SSID、自研产品名、数据库名一律虚构（出自虚构单位表与 `ids` 的名称函数）；不得出现真实公司、真实人物、真实业务系统；不得把真实单位写成客户、供应商或受害方。测试方（安服公司）也要虚构，如"岩澄安全技术有限公司"（自测样例用的名字，可沿用）。 |
| **可以真实：公共事实** | 公开软件与硬件的产品名和版本（OpenSSH 8.9p1、Apache Tomcat 8.5.31、Cisco IOS 风格配置）、公开漏洞编号（CVE、CNVD、CNNVD）可以用真实值。写出具体对应关系时要对（CVE-2021-44228 对应 Log4j 2.x 的远程代码执行）；没把握就用 `ids.cve` 一类函数取值，描述写成泛化的漏洞类型，不要写成与某个真实产品的错误对应。 |
| **必须保留范围：可访问目标** | 域名只用 `*.example`、`example.com / .net / .org`、`*.test`、`*.invalid` 与内网保留后缀 `*.internal`、`*.local`、`*.home.arpa`；公网 IP 只用 `192.0.2.0/24`、`198.51.100.0/24`、`203.0.113.0/24` 与 `2001:db8::/32`，内网用 `10.0.0.0/8`、`172.16.0.0/12`、`192.168.0.0/16`；URL、Webhook、对象存储、代码仓库、镜像仓库地址同样如此。平台主机映射为 `<平台标签>.example`（`mp.weixin.example`、`qyapi.weixin.example`、`oapi.dingtalk.example`、`open.feishu.example`），不写真实平台主机；`weixin.qq.com` 一类公共平台域名不得作为资产埋设值。云厂商公共域名后缀（`aliyuncs.com`、`myqcloud.com`、`amazonaws.com`）下的桶名与实例域名只能写 `.example` 变体或 URI / ARN 形式。**禁止真实应用深链 scheme**（`weixin://`、`alipays://`、`mqq://`、`dingtalk://`、`feishu://`、`taobao://` 等），自定义深链用虚构单位拼音加 app（`lanchuanapp://`）。 |
| **按真实格式取值：号码类** | 身份证号、手机号、银行卡号、统一社会信用代码，以及 AppID 与包名、开放平台标识、备案号、漏洞编号、IMEI / IMSI / ICCID、设备序列号、远程控制码、QQ 号与微信号、证件号、账户号、车牌与 VIN、ASN、哈希与指纹：真实格式、真实号段、校验位有效，**可能与真实号码重合，这是允许的**（D28）。不要刻意使用 2099 年、`7e57`、TAC 00 一类标记段。测试数据只在开发与评测环境使用，不随产品发布。 |
| **凭据** | AWS 访问密钥一律使用官方示例值 `AKIAIOSFODNN7EXAMPLE` / `wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY`；其他云厂商的 AK/SK、口令、令牌、Webhook 令牌是格式正确的随机值（`ids.aliyun_keys`、`ids.strong_password`、`ids.app_secret` 等）；私钥、证书、SSH 密钥一律现场生成（`fmtkit.crypto`），不得复制任何已有密钥；公钥与指纹由刚生成的密钥派生。 |
| **测试标记** | 每个文件都带"【测试样本·虚拟数据】"或 `TEST SAMPLE - FICTIONAL DATA`，工具包的写入器默认放进正文、页脚、注释行、属性等位置；图片的标记画在图上并进入 `ocr_text`。 |

## 5. 新类型逐类速查

「出现在」是资料里这类值自然出现的地方；取值函数都在 `fmtkit.ids`（`ids.SAMPLERS` 登记了每个类型的默认生成函数，签名见 `tools/README.md` 3.4）。

| 类型 | 阶段 | 出现在 | 取值函数与规范值 | 登记要点 |
|---|---|---|---|---|
| `service` | M1 | 扫描输出、暴露面清单、渗透报告端口表、防火墙策略 | `ids.service(host, port, proto)`；`ids.SERVICE_CATALOG[port]` 给出 nmap 服务名、产品与版本 | 主机与端口分处时 `parts`；`attributes` 可写 `service_name`、`state`、`product`、`exposed` |
| `web_path` | M1 | 目录扫描输出、OpenAPI、渗透报告里的接口、访问日志 | `ids.web_path(site, path, port)`、`ids.biz_path(rng, abbr)`（带单位缩写的业务接口）、`ids.GENERIC_WEB_PATHS`；规范值 `站点#路径` | 站点只在上下文出现时 `where` 说明；`attributes.kind`（admin / api / static…） |
| `mobile_app` | M1 | 工程配置、运营交接、渗透报告范围 | `ids.mobile_app_name(rng, 行业, suffix)` | 一个行业的 App 名在脚本顶部定义一次，所有文件一致 |
| `mini_program` | M1 | `app.json`、运营交接、渗透报告范围 | `ids.mini_program_name(rng, 行业, platform)` | `attributes.platform` |
| `official_account` | M1 | 运营交接、渗透报告范围、聊天截图 | `ids.official_account_name(rng, 行业, quote, kind)` | 与 `app_id`（`gh_`、`wx…`）连用 |
| `app_id` | M1 | `AndroidManifest.xml`、`build.gradle`、`Info.plist`、小程序 `project.config.json`、运营交接、商户配置 | `ids.app_package`、`wechat_appid`、`wecom_corpid`、`feishu_app_id`、`apple_team_id`、`alipay_appid`、`gh_original_id`、`biz_id`、`dcloud_appid`、`wxpay_mch`、`alipay_pid`、`unionpay_mch`、`qq_connect_appid`、`sdk_key`；规范值 `android:…`、`wechat:wx…`、`apple_team:…` 等 | `attributes.id_kind`（package / appid / original_id / team / merchant / sdk_key）；AppSecret、签名口令、回调 Token 是 `credential`，不是 `app_id` |
| `filing_number` | M1 | 暴露面清单、等保整改清单、运营交接、官网页脚、软著材料 | `ids.icp_number`、`psb_number`、`mlps_number`、`softcopyright_number`、`telecom_license`；规范值 `icp:…` 等 | 带省份简称：省份与公安备案区划码要一致，函数已保证 |
| `public_key` | M1 | `authorized_keys`、`known_hosts`、`*.pub`、sshd 日志与 `ssh-keygen -lf` 输出 | `ids.ssh_public_line(key, comment)`、`ids.ssh_fingerprint(key)`；密钥用 `fmtkit.crypto` 现场生成 | 规范值是 `SHA256:` 指纹；哈希过的 known_hosts 条目 note 里写"明文为 <主机名>" |
| `social_account` | M1 | 运营交接、通讯录、聊天截图 | `ids.qq_number`、`ids.wechat_id`、`ids.social_handle(rng, platform, 行业)` | 规范值 `qq:…`、`wechat:…`、`weibo:…` |
| `network_zone` | M2 | 渗透与整改报告里的区域、网络分区表、防火墙策略 | `ids.network_zone(rng, name)`（互联网区、DMZ、办公区、运维管理区、核心区…） | `attributes.tier` |
| `chat_group` | M2 | 聊天截图、运营交接、告警机器人配置 | `ids.qq_group`、`wechat_room`、`dingtalk_chat`、`feishu_chat`；群名 `ids.chat_group_name` | 规范值 `qq:…`、`wechat:…@chatroom` 等 |
| `device_serial` | M2 | 设备台账、资产标签、国标设备编码 | `ids.device_serial`、`asset_tag(year=…)`、`terminal_id`、`gb28181_id`、`smbios_uuid` | 规范值 `serial:…`、`asset_tag:…`、`gb28181_id:…`；年份显式传入 |
| `remote_access_id` | M2 | 远程维护登记表、聊天截图、应急响应 IOC | `ids.remote_access_id(rng, tool, spaced)`，tool 取 sunlogin / todesk / teamviewer / anydesk / rustdesk | 规范值 `<工具>:<数字>`；带空格的写法用 `spaced=True` |
| `mobile_device_id` | M2 | 埋点导出、终端台账、话单与物联网卡台账 | `ids.imei`、`imsi`、`iccid`、`meid`、`android_id`、`advertising_id`、`udid` | 规范值 `imei:…`；15 位数字要有键名才算，没有键名的是误报反例 |
| `product` | M2 | 扫描输出的版本列、报告里的产品与版本、依赖清单 | `ids.product(名称, 版本, oss=True)`、`ids.purl(生态, 名称, 版本)` | 规范值 `名称@版本`；开源与通用软件 `oss=True`（A），商业与设备产品用虚构品牌 `oss=False`（N），级别须与检查器一致（见 3.4） |
| `database` | M2 | 数据库清单、连接串、整改清单 | `ids.database_name(rng, prefix)` | 库名带虚构单位缩写前缀 |
| `file_share` | M2 | 共享目录清单、扫描输出的 smb 枚举、UNC 路径 | `ids.file_share(host, share, style)`（`unc` / `smb` 写法）；规范值 `smb://主机/共享名` | UNC 路径要声明 `unc_path` 特征 |
| `code_repo` | M2 | 仓库清单、CI 配置、`.git/config`、应急响应报告 | `ids.code_repo(host, org, repo, style)`；规范值 `主机/组织/仓库` | 主机只能是保留域名 |
| `cloud_account` | M2 | Terraform 状态、云资源清单、IAM 清单 | `ids.aws_account(rng, doc)`、`aliyun_account`、`tencent_account`、`azure_subscription` | 规范值 `aws:account:…` 等；AWS 示例号 `doc=True` |
| `cloud_resource` | M2 | Terraform 状态、云资源清单、ARN | `ids.aws_instance_id`、`aliyun_resource_id(kind)`、`aws_arn(...)` | 规范值 `aliyun:vpc:…` 等 |
| `object_bucket` | M2 | Terraform 状态、对象存储清单、应急响应 | `ids.object_bucket(provider, bucket, uri)`、`ids.bucket_name(单位, 用途)` | 桶名一律 `fictional-` 前缀，按名称处理 |
| `user_group` | M2 | AD 与云 IAM 清单、数据库角色、Linux 组 | `ids.user_group(名称, 范围)`（`Domain Admins` 等） | 规范值 `组名@范围` |
| `ad_domain` | M2 | 域账号清单、整改清单、渗透报告 | `ids.ad_dns_name(行业)`、`ids.ad_netbios(行业)` | DNS 名只用保留后缀 |
| `webhook` | M2 | 告警机器人配置、CI 配置、聊天记录 | `ids.webhook(rng, platform)`，platform 取 wecom / dingtalk / feishu | 主机是 `<平台标签>.example`；令牌随机；整条地址是秘密，风险 `plaintext_credential` |
| `id_document` | M2 | 外籍与港澳台人员登记、旅客名单、患者登记 | `ids.passport_cn`、`passport_uto`、`hkm_permit`、`tw_permit` | 18 位身份证仍是 `id_card` |
| `member_no` | M2 | 台账、工单、保单与病历号清单 | `ids.member_no(rng, kind, prefix)`，kind 取 employee / student / patient / customer / police_no / social_security / housing_fund / ticket / order… | 规范值 `kind#号码`；`prefix` 用单位缩写 |
| `financial_account` | M2 | 开户登记、理赔付款清单、资金账户台账 | `ids.bank_account`、`iban_xx`、`iban_real`、`evm_address` | 银行卡号（Luhn 通过的 PAN）仍是 `bank_card` |
| `vulnerability` | M2 | 渗透与扫描报告、整改清单、应急响应报告 | `ids.cve`、`cnvd`、`cnnvd` | 规范值大写 |
| `reported_issue` | M2 | 渗透报告与整改清单的问题编号、应急事件编号 | `ids.reported_issue(缩写, 序号, 标题, year)`、`ids.issue_id(缩写, 序号, year)` | 编号与描述分列时 `parts`；**年份显式传入**（`ids` 默认 2024，多数行业的时间线是 2026） |
| M3+（可选） | M3+ | 应急响应 IOC、暴露面清单、台账 | `asn` / `asn_public`、`ssid`、`facility`、`file_path`、`container_image`、`file_hash(种子)`、`data_asset`、`k8s_cluster`、`plate_number` / `vin`、`address`、`threat_actor` / `attack_tool` / `malware_family` | 哈希对虚构字符串求值；威胁组织用虚构代号 |

## 6. 新增场景文件的共同要求

### 6.1 放置、命名与体量

- **新文件放在四个新的顶层目录里**：`安全评估/`（渗透、扫描、整改、暴露面、应急响应）、`移动应用/`、`资产台账/`、`云与运维/`；反例文件放在贴合其内容的目录里（日志、源码、周报），**不要**放进名为"反例"的目录。12 个现有语料里没有这几个目录名，不会与已有路径冲突；路径仍须对 Windows 合法、相对行业目录不超过 120 个字符。
- 每个行业新增 **≥ 14 个文件**（含 ≥ 3 个反例），第 7 节每个行业列了建议清单，可以增减，但第 6.2 节的五类场景每类至少一份。
- 新增文件合计建议 ≤ 3 MB；单文件 ≤ 2 MB、行业目录合计 ≤ 15 MB 是硬限制（现有目录 3.2–5.0 MB）。
- 新场景的时间线以该行业现有文件为准（多数行业是 2026 年，healthcare 是 2024 年）。`ids` 里带年份的函数（`reported_issue`、`issue_id` 默认 2024，`asset_tag` 默认 2025）要显式传年份。

### 6.2 必备的五类场景（每个行业各至少一份）

五类场景在 12 个行业里**不能照抄换名**：系统、漏洞、事件经过、表格栏目、数字、人名、句式都要结合本行业的业务重写，不同行业的同类文件读起来应当是不同的单位写的。测试方是虚构安服公司，委托方是该行业的虚构单位。

| 编号 | 场景（格式） | 结构要求 | 必须出现的新类型 | 风险标签的口径 |
|---|---|---|---|---|
| **A1** | 渗透测试报告（docx，≥ 6 节） | 委托与测试范围表（系统、入口、服务器、所属区域）；方法与时间；**开放端口与服务表**（主机、端口 / 协议、服务、产品与版本，主机与端口在不同单元格）；**漏洞汇总表**（问题编号与描述分列、风险等级、状态）；逐项详述（URL 路径与接口、利用步骤、取得的口令或密钥）；整改建议与复测结论 | `service`、`web_path`、`product`、`vulnerability`、`reported_issue`；画像内的 `network_zone`、`mobile_app`、`app_id` 等按测试范围写 | 报告里直接写出的默认 / 弱口令、私钥、连接串按 `plaintext_credential`、`default_or_weak_password` 标并真的作为 credential 等类型埋设；暴露 root、Administrator、sa 等按 `privileged_account_exposure`；不含这些就 `risks` 留空 |
| **A2** | 漏洞扫描报告（pdf ≥ 2 页；可加扫描器原始输出文本） | 扫描范围、时间、资产数与漏洞数按等级汇总；**主机漏洞明细**（IP、端口 / 服务、漏洞名、CVE 或 CNVD、等级、产品版本、修复建议）；Web 漏洞明细（URL 路径）；扫描器名称用公开工具名或虚构名；原始输出参考 `surface` 模块的 nmap / fscan / dirsearch 写法 | `service`、`product`、`vulnerability`、`web_path` | 同 A1；只有汇总与漏洞名、没有凭据时 `risks` 留空 |
| **A3** | 等保测评整改清单（xlsx，主表 ≥ 30 行） | 定级对象（业务系统）、备案编号（等保备案编号）、安全级别、差距项（控制点：物理环境 / 通信网络 / 区域边界 / 计算环境 / 管理中心）、问题编号与描述分列、整改措施、责任人与部门、计划完成时间、状态 | `filing_number`（mlps，另可有软著与 ICP）、`reported_issue`、`business_system`；画像内的 `network_zone`、`ad_domain`、`user_group`、`database` | 一般无风险标签；含个人信息与口令的另议 |
| **A4** | 互联网暴露面清单（xlsx，主表 ≥ 30 行；可配 nmap / masscan 原始输出） | 序号、资产类型、域名、公网 IP（只用文档地址段）、**端口 / 协议分列**、服务与产品版本、标题、**备案号（ICP、公安备案）**、证书到期、运营商与 ASN、归属系统、责任部门、风险 | `service`、`web_path`、`product`、`filing_number`；可选 `asn`、`certificate`、`object_bucket` | 无凭据时 `risks` 留空；列里写出的弱口令命中等按口径标 |
| **A5** | 应急响应报告（docx 或 pdf，≥ 5 节） | 事件概述与编号；**时间线**（精确到分钟，与该行业其他文件里的人员、系统、日期相容）；影响范围（主机、账号、业务系统）；攻击路径（入口服务、接口路径、利用的漏洞）；**IOC 表**（IP、域名、URL、文件哈希与路径、威胁对象代号）；处置与加固；经验教训 | `reported_issue`（事件）、`vulnerability`、`service`、`web_path`；行业特有的（`remote_access_id`、`public_key`、`social_account`、`mobile_device_id`、`object_bucket` 等见第 7 节） | IOC 与时间线里出现的口令、密钥、令牌按口径标；一般的事件复盘 `risks` 留空 |

### 6.3 其他场景（按画像取用）

- **B 应用类**（画像含 App / 小程序 / 公众号的行业；manufacturing 没有，不要写）：
  - Android 工程：`AndroidManifest.xml`（包名、自有深链）、`build.gradle(.kts)`（`applicationId`、SDK 标识、签名配置）、`keystore.properties`（签名口令是 `credential`）；iOS：`Info.plist`、`exportOptions.plist`（Bundle ID、Team ID）；
  - 小程序：`project.config.json`（AppID）、`app.json`、`ext.json`（合法域名）；
  - 公众号 / 小程序运营交接文档（docx）：公众号名、原始 ID（`gh_`）、AppID、AppSecret、服务器地址与 Token、EncodingAESKey、运营者的微信号与 QQ 号、运营群、ICP 与软著备案编号。
  - App、小程序、公众号的名称与各类 ID 在脚本顶部**定义一次**，所有文件引用同一份；同一个 App 在 `AndroidManifest.xml`、`build.gradle`、运营交接文档里的包名必须一致。
- **C 台账类**：设备资产台账（序列号、资产编号、IMEI）、人员 / 客户 / 患者 / 学员 / 旅客登记表（编号、证件号）、账户清单。含个人标识的文件按 `bulk_pii_exposure` 口径判定：≥ 10 个不同的个人标识，或声明 `large_table` 并埋设 ≥ 3 个个人信息值，否则不能标。
- **D 云与运维类**：kubeconfig、Terraform 状态、docker-compose、CI 配置（`.gitlab-ci.yml`）、告警机器人桥接配置、`authorized_keys`、`known_hosts`、sshd 登录审计日志、远程维护登记表、AD 与用户组清单、数据库与文件共享清单、网络分区表、代码仓库清单。参考 `cloudops` 模块。
- 一份文件一个具体场景：`scenario` 写清楚谁、为什么、在什么时候产生了这份文件，**同一行业内不重复，跨行业也不得近似**（上一轮的跨行业扫描阈值是相似度 0.65）。

### 6.4 接入现有生成脚本

- 在 `testdata/generators/<行业>/` 下**新增**一个模块（建议名 `entity_addendum.py`，或沿用该行业的模块前缀），由入口脚本在原有文件全部生成之后、`mark_password_reuse()`、`gaps_from_matrix()`、`write()` 之前调用。**不要改动已有模块里任何文件的生成代码**。
- 一个新文件一个新种子：`random.Random("<行业>/<相对路径>")`，路径就是新文件的路径，所以新增不会影响已有文件的字节。
- 新场景引用该行业脚本顶部的单位画像（组织、人员、业务系统、网络、合作方）：同一主机、账号、人员在新旧文件里保持一致；需要新增的系统、主机、账号，要么只在新文件里使用，要么在画像里追加（追加不得改变已有文件的内容）。
- 若行业脚本有文件计划表或自检（如 finance-bank 的 `lcb_plan`、`lcb_selfcheck`），把新文件加进去并保证自检通过。

## 7. 逐行业任务

每个行业一节：画像内的新类型与下限、**当前缺口表**（用本包的覆盖检查对第一轮验收后的语料算出；修复只涉及原有的 22 个核心类型，新类型本来就是 0，所以第二轮之后新类型的缺口应当不变）、建议新增的场景文件、反例建议。建议清单里的"主要新类型"只列新类型；清单是起点，不是上限。每个行业的 A1–A5 五类场景是必做项（表中以 A1–A5 标出）。

### 7.1 finance-bank：澜川商业银行（lanchuan-bank.example，10.12.0.0/16）

银行的安服资料以网银 / 手机银行的渗透与整改、互联网暴露面、网点终端台账为主。画像里有手机银行 App、信用卡小程序、客户服务公众号，以及网络分区、文件共享、代码仓库、AD 域；设备序列号来自 ATM 与自助终端，金融账户来自对公开户登记。App 与小程序的名称沿用 `_selftest/mobileapp.py` 的写法（澜川掌银等，名称在脚本顶部定义一次）。

**画像内的新类型与下限**（共 21 类）：

- M1（每类 ≥ 3）：`service`、`web_path`、`mobile_app`、`mini_program`、`official_account`、`app_id`、`public_key`、`social_account`、`filing_number`
- M2（每类 ≥ 1）：`network_zone`、`device_serial`、`product`、`database`、`file_share`、`code_repo`、`user_group`、`ad_domain`、`member_no`、`financial_account`、`vulnerability`、`reported_issue`
- App、小程序、公众号：手机银行 App（Android + iOS）、信用卡微信小程序、客户服务公众号

**当前缺口**（`python -m fmtkit.coverage ../corpus/finance-bank --profile`，现有语料）：

| 组 | 类型：现有 → 下限 | 还需 |
|---|---|---:|
| M1 | `service` 0→3、`web_path` 0→3、`mobile_app` 0→3、`mini_program` 0→3、`official_account` 0→3、`app_id` 0→3、`public_key` 0→3、`social_account` 0→3、`filing_number` 0→3 | 27 |
| M2 | `network_zone` 0→1、`device_serial` 0→1、`product` 0→1、`database` 0→1、`file_share` 0→1、`code_repo` 0→1、`user_group` 0→1、`ad_domain` 0→1、`member_no` 0→1、`financial_account` 0→1、`vulnerability` 0→1、`reported_issue` 0→1 | 12 |
| 核心 22 类 | 全部已达标（每类 ≥ 3） | 0 |
| **合计** | 21 类未达标 | **39** |

**建议新增的场景文件**（共 24 个文件，含 3 个反例；A1–A5 为必做）：

| 场景 | 建议路径 | 格式 | 场景说明 | 主要新类型 |
|---|---|---|---|---|
| A1 | `安全评估/渗透测试报告_个人网银与手机银行_V1.0.docx` | docx | 外部渗透：个人网银登录与转账、手机银行网关、短信验证码接口；端口服务表、漏洞汇总表、利用过程与整改建议；范围含公众号与小程序后端 | `service`、`web_path`、`product`、`vulnerability`、`reported_issue`、`network_zone`、`mobile_app`、`app_id`、`official_account`、`mini_program` |
| A2 | `安全评估/漏洞扫描报告_互联网接入区与DMZ_2026Q4.pdf` | pdf | 扫描器导出的主机漏洞明细：接入区与 DMZ 主机、产品版本、CVE、修复建议 | `service`、`product`、`vulnerability`、`web_path` |
| A3 | `安全评估/等保三级整改清单_网银与核心系统.xlsx` | xlsx | 等保测评后的差距项与整改计划：控制点、问题编号与描述分列、责任部门、计划完成时间 | `filing_number`、`reported_issue`、`network_zone`、`ad_domain`、`user_group`、`database` |
| A4 | `安全评估/互联网暴露面清单_2026Q4.xlsx` | xlsx | 安服团队整理的对外资产清单：域名、公网地址、端口分列、产品版本、ICP 与公安备案号 | `service`、`web_path`、`product`、`filing_number` |
| A2 | `安全评估/nmap_外联区复扫_20261012.txt` | txt | 整改后对外联区的 nmap 复扫输出 | `service`、`product`、`web_path` |
| A5 | `安全评估/应急响应报告_网银撞库与短信接口被刷.docx` | docx | 撞库与短信验证码接口被刷事件：时间线、攻击入口、IOC、处置；跳板机上发现攻击者追加的公钥 | `reported_issue`、`vulnerability`、`service`、`web_path`、`public_key` |
| B | `移动应用/手机银行/android/AndroidManifest.xml`<br>`移动应用/手机银行/android/build.gradle.kts`<br>`移动应用/手机银行/android/keystore.properties` | xml / kts / properties | 手机银行 Android 工程：包名、第三方 SDK 标识、签名口令 | `app_id`、`mobile_app` |
| B | `移动应用/手机银行/ios/Info.plist` | plist | 手机银行 iOS 工程：Bundle ID、Team ID、自有深链 | `app_id`、`mobile_app` |
| B | `移动应用/信用卡小程序/project.config.json`<br>`移动应用/信用卡小程序/app.json` | json | 信用卡业务微信小程序工程配置：AppID、合法域名 | `mini_program`、`app_id` |
| B | `移动应用/公众号与小程序运营交接.docx` | docx | 客户服务公众号与小程序的运营交接：原始 ID、AppID、AppSecret、运营人员微信号与 QQ 号、备案编号 | `official_account`、`mini_program`、`social_account`、`app_id`、`filing_number` |
| C | `资产台账/ATM与自助终端资产台账.xlsx` | xlsx | 网点 ATM、自助终端、移动 POS 的资产编号与序列号、所在网点、维保厂商 | `device_serial` |
| C | `资产台账/对公账户开户登记_2026Q3.xlsx` | xlsx | 对公客户开户登记：账号、客户号、统一社会信用代码、经办人 | `financial_account`、`member_no` |
| D | `云与运维/数据库与共享目录清单.xlsx` | xlsx | 核心、信贷、数仓的数据库名与访问共享目录、授权用户组、AD 域 | `database`、`file_share`、`user_group`、`ad_domain`、`product` |
| D | `云与运维/代码仓库与CI配置/.gitlab-ci.yml`<br>`云与运维/代码仓库与CI配置/仓库清单.md` | yaml / md | 手机银行与网关项目的仓库地址、CI 流水线与镜像仓库配置 | `code_repo`、`product` |
| D | `云与运维/堡垒机/authorized_keys`<br>`云与运维/堡垒机/sshd_登录审计.log` | authorized_keys / log | 堡垒机的运维公钥与登录审计日志 | `public_key` |
| C | `资产台账/运维值班通讯录.xlsx` | xlsx | 信息部门值班与应急联系人：姓名、手机、邮箱、微信号与 QQ 号 | `social_account` |

**反例文件**（`risks` 留空，不埋设第 8 节列出的易误报类型）：

| 建议路径 | 格式 | 易误报内容 |
|---|---|---|
| `日志/网银前端构建日志_20261008.log` | log | Maven 与 npm 构建输出：坐标与版本号、git 提交号、UUID、耗时比 3:2、形似域名的文件名 |
| `源码/开发/FeeCalculator.java` | java | 手续费计算：12 位联行号与机构号常量、15 位 Luhn 数字（没有卡号键名）、import 路径与 logger 名 |
| `运行管理部/运维周报_第41周.md` | md | 周报：12:30 一类的时间、1024-65535 与 any 的端口范围、4 段数字的版本号、/etc/passwd 一类路径 |

### 7.2 energy：坤舆能源集团（kunyu-energy.example，办公网 10.31.0.0/16，生产控制区 192.168.31.0/24）

能源行业的新类型集中在生产控制区的网络分区、RTU / PLC 序列号、厂商远程维护（向日葵、ToDesk 一类）和两票工单编号。画像里有巡检 App、访客预约小程序与企业公众号，但没有社交账号类要求。网络分区按电力监控系统的安全 I / II / III 区与管理信息大区来写。

**画像内的新类型与下限**（共 19 类）：

- M1（每类 ≥ 3）：`service`、`web_path`、`mobile_app`、`mini_program`、`official_account`、`app_id`、`public_key`、`filing_number`
- M2（每类 ≥ 1）：`network_zone`、`device_serial`、`remote_access_id`、`product`、`database`、`file_share`、`user_group`、`ad_domain`、`member_no`、`vulnerability`、`reported_issue`
- App、小程序、公众号：巡检 App（Android + iOS）、访客预约小程序、企业公众号

**当前缺口**（`python -m fmtkit.coverage ../corpus/energy --profile`，现有语料）：

| 组 | 类型：现有 → 下限 | 还需 |
|---|---|---:|
| M1 | `service` 0→3、`web_path` 0→3、`mobile_app` 0→3、`mini_program` 0→3、`official_account` 0→3、`app_id` 0→3、`public_key` 0→3、`filing_number` 0→3 | 24 |
| M2 | `network_zone` 0→1、`device_serial` 0→1、`remote_access_id` 0→1、`product` 0→1、`database` 0→1、`file_share` 0→1、`user_group` 0→1、`ad_domain` 0→1、`member_no` 0→1、`vulnerability` 0→1、`reported_issue` 0→1 | 11 |
| 核心 22 类 | 全部已达标（每类 ≥ 3） | 0 |
| **合计** | 19 类未达标 | **35** |

**建议新增的场景文件**（共 22 个文件，含 3 个反例；A1–A5 为必做）：

| 场景 | 建议路径 | 格式 | 场景说明 | 主要新类型 |
|---|---|---|---|---|
| A1 | `安全评估/渗透测试报告_办公网与调度数据网接入区_V1.0.docx` | docx | 外部与内网渗透：生产管理系统、燃料采购门户、巡检 App 网关、远程运维 VPN；含跨区边界的访问验证；范围含公众号与小程序后端 | `service`、`web_path`、`product`、`vulnerability`、`reported_issue`、`network_zone`、`app_id`、`mobile_app`、`official_account`、`mini_program` |
| A2 | `安全评估/漏洞扫描报告_工程师站与实时库服务器_2026Q3.pdf` | pdf | 工控主机扫描：Windows 工程师站、实时数据库与历史库服务器的补丁与服务暴露 | `service`、`product`、`vulnerability`、`network_zone` |
| A3 | `安全评估/电力监控系统安全防护评估整改清单.xlsx` | xlsx | 按安全 I / II / III 区列整改项：横向隔离、纵向加密、等保备案编号、责任部门 | `filing_number`、`reported_issue`、`network_zone`、`ad_domain` |
| A4 | `安全评估/互联网暴露面清单_2026Q4.xlsx` | xlsx | 官网、燃料采购门户、巡检 App 网关、VPN 入口的对外资产清单与备案号 | `service`、`web_path`、`product`、`filing_number` |
| A2 | `安全评估/fscan_办公网内网扫描_20260918.txt` | txt | fscan 对办公网的扫描输出：存活主机、端口、Web 标题、弱口令命中 | `service`、`product`、`web_path` |
| A5 | `安全评估/应急响应报告_办公网钓鱼邮件与远控木马.docx` | docx | 办公电脑被植入远控、攻击者装了第二个远程控制工具；时间线、IOC、处置 | `reported_issue`、`vulnerability`、`remote_access_id`、`service`、`web_path` |
| B | `移动应用/巡检App/android/AndroidManifest.xml`<br>`移动应用/巡检App/android/build.gradle`<br>`移动应用/巡检App/ios/Info.plist` | xml / gradle / plist | 巡检 App 的 Android 与 iOS 工程配置 | `app_id`、`mobile_app` |
| B | `移动应用/访客预约小程序/project.config.json`<br>`移动应用/访客预约小程序/app.json` | json | 访客预约小程序工程配置 | `mini_program`、`app_id` |
| B | `移动应用/公众号运营交接文档.docx` | docx | 企业公众号与访客预约小程序的运营交接、AppID 与回调配置、备案编号 | `official_account`、`mini_program`、`app_id`、`filing_number` |
| C | `资产台账/RTU与PLC设备序列号台账.xlsx` | xlsx | 远动终端、PLC、工业交换机的序列号、型号、所属安全区 | `device_serial`、`product`、`network_zone` |
| C | `资产台账/厂商远程维护登记表.xlsx` | xlsx | 厂商远程维护的设备、远程控制工具与设备码、授权时段、工单号 | `remote_access_id`、`device_serial`、`member_no` |
| C | `资产台账/两票与检修工单台账_2026Q3.xlsx` | xlsx | 工作票、操作票与检修工单的编号、负责人、状态 | `member_no` |
| D | `云与运维/网络分区与边界设备清单.xlsx` | xlsx | 安全 I / II / III 区与管理区的网段、边界设备、放行的端口服务 | `network_zone`、`service`、`product` |
| D | `云与运维/数据库与文件共享清单.xlsx` | xlsx | 生产管理、燃料、ERP 的数据库名与共享目录、AD 域与用户组 | `database`、`file_share`、`user_group`、`ad_domain` |
| D | `云与运维/堡垒机/authorized_keys`<br>`云与运维/堡垒机/sshd_登录审计.log` | authorized_keys / log | 堡垒机与跳板机的运维公钥清单与 sshd 登录审计日志（登录用的公钥指纹） | `public_key` |

**反例文件**（`risks` 留空，不埋设第 8 节列出的易误报类型）：

| 建议路径 | 格式 | 易误报内容 |
|---|---|---|
| `SCADA/IEC104点表核对记录.csv` | csv | 点号 1-2048、寄存器 40001、ASDU 地址、功能码、模拟量比值：形似端口与版本，但都不是 |
| `日志/实时库同步日志_20260915.log` | log | 测点名 KY.U1.GEN.P 一类形似域名的标签、版本号、UUID、12:30 一类的时间 |
| `生产技术部/机组运行周报_第38周.md` | md | 机组负荷率与利用小时、5:3 之类的比值、4 段数字的软件版本、同步时钟的偏差 |

### 7.3 insurance：恒岳人寿（hengyue-life.example，10.41.0.0/16）

寿险的新类型落在个险 App 与代理人展业平台、保单与理赔编号、外籍与港澳台被保人的证件、理赔付款账户和代理人微信群。画像没有网络分区要求，但有 chat_group（代理人群、理赔协调群）。

**画像内的新类型与下限**（共 19 类）：

- M1（每类 ≥ 3）：`service`、`web_path`、`mobile_app`、`mini_program`、`official_account`、`app_id`、`public_key`、`social_account`、`filing_number`
- M2（每类 ≥ 1）：`chat_group`、`product`、`database`、`file_share`、`code_repo`、`id_document`、`member_no`、`financial_account`、`vulnerability`、`reported_issue`
- App、小程序、公众号：个险 App（Android + iOS）、保单服务小程序、恒岳人寿服务号

**当前缺口**（`python -m fmtkit.coverage ../corpus/insurance --profile`，现有语料）：

| 组 | 类型：现有 → 下限 | 还需 |
|---|---|---:|
| M1 | `service` 0→3、`web_path` 0→3、`mobile_app` 0→3、`mini_program` 0→3、`official_account` 0→3、`app_id` 0→3、`public_key` 0→3、`social_account` 0→3、`filing_number` 0→3 | 27 |
| M2 | `chat_group` 0→1、`product` 0→1、`database` 0→1、`file_share` 0→1、`code_repo` 0→1、`id_document` 0→1、`member_no` 0→1、`financial_account` 0→1、`vulnerability` 0→1、`reported_issue` 0→1 | 10 |
| 核心 22 类 | 全部已达标（每类 ≥ 3） | 0 |
| **合计** | 19 类未达标 | **37** |

**建议新增的场景文件**（共 22 个文件，含 3 个反例；A1–A5 为必做）：

| 场景 | 建议路径 | 格式 | 场景说明 | 主要新类型 |
|---|---|---|---|---|
| A1 | `安全评估/渗透测试报告_个险App与代理人展业平台_V1.0.docx` | docx | 外部渗透：个险 App 网关、代理人展业平台、保单查询接口的越权与批量遍历；范围含公众号与小程序后端 | `service`、`web_path`、`product`、`vulnerability`、`reported_issue`、`mobile_app`、`app_id`、`official_account`、`mini_program` |
| A2 | `安全评估/漏洞扫描报告_互联网区与银保通前置_2026Q3.pdf` | pdf | 扫描器导出：互联网区、银保通前置机、医疗直连接口机的漏洞明细 | `service`、`product`、`vulnerability`、`web_path` |
| A3 | `安全评估/等保三级整改清单_核心业务与理赔系统.xlsx` | xlsx | 核心业务、理赔、再保系统的等保差距项与整改状态 | `filing_number`、`reported_issue`、`database`、`file_share` |
| A4 | `安全评估/互联网暴露面清单_2026Q4.xlsx` | xlsx | 官网、服务号后端、个险 App 网关、银保通接入点的对外资产 | `service`、`web_path`、`product`、`filing_number` |
| A5 | `安全评估/应急响应报告_展业平台保单信息被批量爬取.docx` | docx | 代理人账号被盗用爬取保单；攻击者在 QQ 群里出售数据；时间线与处置 | `reported_issue`、`vulnerability`、`web_path`、`service`、`social_account`、`public_key` |
| B | `移动应用/个险App/android/AndroidManifest.xml`<br>`移动应用/个险App/android/build.gradle.kts`<br>`移动应用/个险App/ios/Info.plist` | xml / kts / plist | 个险 App 的 Android 与 iOS 工程配置 | `app_id`、`mobile_app` |
| B | `移动应用/保单服务小程序/project.config.json`<br>`移动应用/保单服务小程序/app.json` | json | 保单服务小程序工程配置 | `mini_program`、`app_id` |
| B | `移动应用/公众号与代理人微信群运营交接.docx` | docx | 服务号与代理人群的运营交接：原始 ID、AppID、运营者微信号、群管理员 | `official_account`、`mini_program`、`social_account`、`chat_group`、`app_id`、`filing_number` |
| B | `移动应用/代理人微信群公告截图.png` | png | 代理人群的置顶公告与口令发放聊天截图（OCR 文字里有群名或群号与成员账号） | `chat_group`、`social_account` |
| C | `资产台账/保单与理赔案件台账_2026Q3.xlsx` | xlsx | 保单号、理赔号、案件状态、经办人 | `member_no` |
| C | `资产台账/外籍与港澳台被保人证件登记.xlsx` | xlsx | 护照、港澳居民来往内地通行证、台湾居民来往大陆通行证的登记与保单号 | `id_document`、`member_no` |
| C | `资产台账/理赔付款账户清单.xlsx` | xlsx | 理赔付款的银行账号与户名、批次、复核人 | `financial_account`、`member_no` |
| D | `云与运维/代码仓库清单与CI配置.yml` | yaml | 个险 App、展业平台、理赔系统的仓库地址与流水线 | `code_repo`、`product` |
| D | `云与运维/数据库与医院直连共享目录清单.xlsx` | xlsx | 核心、理赔、医院直连的数据库名与交换目录 | `database`、`file_share`、`product` |
| D | `云与运维/堡垒机/authorized_keys`<br>`云与运维/堡垒机/sshd_登录审计.log` | authorized_keys / log | 堡垒机与跳板机的运维公钥清单与 sshd 登录审计日志（登录用的公钥指纹） | `public_key` |

**反例文件**（`risks` 留空，不埋设第 8 节列出的易误报类型）：

| 建议路径 | 格式 | 易误报内容 |
|---|---|---|
| `日志/保全批处理日志_20261015.log` | log | 批次号、15 位 Luhn 数字（无键名）、版本号、保单号形似的流水号、耗时比 |
| `源码/精算/PremiumRate.java` | java | 费率表常量、条款编号 2.1.3、import 路径与 logger 名、git 提交号 |
| `运营中心/运营周报_第42周.md` | md | 赔付率 62:38 一类的比值、时间 12:30、端口范围与 any、4 段数字的版本号 |

### 7.4 securities：澄观证券（chengguan-sec.example，10.51.0.0/16，行情组播 239.51.0.0/16）

证券的新类型落在券商 App 与开户接口、量化客户 API 接入、资金与股东账户、行情与报盘的网络分区，以及少量云资源与企业微信机器人告警。行情组播地址与证券代码是典型的形似内容，留给反例。

**画像内的新类型与下限**（共 20 类）：

- M1（每类 ≥ 3）：`service`、`web_path`、`mobile_app`、`mini_program`、`official_account`、`app_id`、`public_key`、`social_account`、`filing_number`
- M2（每类 ≥ 1）：`network_zone`、`product`、`database`、`file_share`、`code_repo`、`cloud_account`、`webhook`、`member_no`、`financial_account`、`vulnerability`、`reported_issue`
- App、小程序、公众号：券商 App（Android + iOS）、开户小程序、投顾公众号

**当前缺口**（`python -m fmtkit.coverage ../corpus/securities --profile`，现有语料）：

| 组 | 类型：现有 → 下限 | 还需 |
|---|---|---:|
| M1 | `service` 0→3、`web_path` 0→3、`mobile_app` 0→3、`mini_program` 0→3、`official_account` 0→3、`app_id` 0→3、`public_key` 0→3、`social_account` 0→3、`filing_number` 0→3 | 27 |
| M2 | `network_zone` 0→1、`product` 0→1、`database` 0→1、`file_share` 0→1、`code_repo` 0→1、`cloud_account` 0→1、`webhook` 0→1、`member_no` 0→1、`financial_account` 0→1、`vulnerability` 0→1、`reported_issue` 0→1 | 11 |
| 核心 22 类 | 全部已达标（每类 ≥ 3） | 0 |
| **合计** | 20 类未达标 | **38** |

**建议新增的场景文件**（共 24 个文件，含 3 个反例；A1–A5 为必做）：

| 场景 | 建议路径 | 格式 | 场景说明 | 主要新类型 |
|---|---|---|---|---|
| A1 | `安全评估/渗透测试报告_券商App网关与开户接口_V1.0.docx` | docx | 外部渗透：App 网关、开户与实名核验接口、委托查询接口的越权；范围含公众号与小程序后端 | `service`、`web_path`、`product`、`vulnerability`、`reported_issue`、`network_zone`、`mobile_app`、`app_id`、`official_account`、`mini_program` |
| A2 | `安全评估/漏洞扫描报告_行情与互联网接入区_2026Q4.pdf` | pdf | 扫描器导出：行情网关、报盘网关、互联网接入区的漏洞明细 | `service`、`product`、`vulnerability`、`network_zone` |
| A3 | `安全评估/等保三级整改清单_交易系统与App后端.xlsx` | xlsx | 集中交易、App 后端的差距项与整改状态、备案编号 | `filing_number`、`reported_issue`、`network_zone`、`database` |
| A4 | `安全评估/互联网暴露面清单_2026Q4.xlsx` | xlsx | 官网、App 网关、量化 API 网关、投顾平台的对外资产与备案号 | `service`、`web_path`、`product`、`filing_number` |
| A5 | `安全评估/应急响应报告_量化客户API密钥泄露与异常报单.docx` | docx | 客户 API 密钥在代码托管平台泄露、异常报单被风控拦截；时间线与处置 | `reported_issue`、`vulnerability`、`web_path`、`service`、`code_repo` |
| B | `移动应用/券商App/android/AndroidManifest.xml`<br>`移动应用/券商App/android/build.gradle.kts`<br>`移动应用/券商App/ios/Info.plist` | xml / kts / plist | 券商 App 的 Android 与 iOS 工程配置 | `app_id`、`mobile_app` |
| B | `移动应用/开户小程序/project.config.json`<br>`移动应用/开户小程序/app.json` | json | 开户小程序工程配置 | `mini_program`、`app_id` |
| B | `移动应用/公众号与投顾微信运营交接.docx` | docx | 投顾公众号与投顾微信号的运营交接：原始 ID、AppID、运营者账号、备案编号 | `official_account`、`mini_program`、`social_account`、`app_id`、`filing_number` |
| C | `资产台账/客户资金账户与股东账户清单.xlsx` | xlsx | 资金账号、沪深股东账户、客户号、开户营业部 | `financial_account`、`member_no` |
| C | `资产台账/量化客户API接入台账.xlsx` | xlsx | 量化客户的接入网关地址与端口、客户号、IP 白名单、密钥发放记录 | `member_no`、`service` |
| D | `云与运维/云资源账号与资源清单.tfstate` | tfstate | 行情分发与监控用的少量云资源状态文件 | `cloud_account` |
| D | `云与运维/企业微信告警机器人桥接配置.yaml` | yaml | 监控告警转发到企业微信群机器人的配置 | `webhook` |
| D | `云与运维/行情与报盘网络分区表.xlsx` | xlsx | 互联网区、行情区、报盘区、核心区的网段与放行的端口服务 | `network_zone`、`service`、`product` |
| D | `云与运维/代码仓库与CI配置.yml` | yaml | 交易、行情、App 项目的仓库地址与流水线 | `code_repo`、`product` |
| D | `云与运维/数据库与文件共享清单.xlsx` | xlsx | 交易、清算、客户中心的数据库名与共享目录 | `database`、`file_share`、`product` |
| D | `云与运维/堡垒机/authorized_keys`<br>`云与运维/堡垒机/sshd_登录审计.log` | authorized_keys / log | 堡垒机与跳板机的运维公钥清单与 sshd 登录审计日志（登录用的公钥指纹） | `public_key` |
| C | `资产台账/运维值班通讯录.xlsx` | xlsx | 信息部门值班与应急联系人：姓名、手机、邮箱、微信号与 QQ 号 | `social_account` |

**反例文件**（`risks` 留空，不埋设第 8 节列出的易误报类型）：

| 建议路径 | 格式 | 易误报内容 |
|---|---|---|
| `日志/行情网关日志_20261009.log` | log | 组播地址 239.51.x、6 位证券代码、15 位委托号（无键名）、价位与涨跌幅的比值、版本号 |
| `源码/清算/settle_batch.py` | py | 清算批处理：import 路径、常量、日期 2026/10/09、git 提交号、UUID |
| `信息技术部/运维周报_第41周.md` | md | 周报：交易时段 09:30-15:00、端口范围与 any、4 段数字的版本号 |

### 7.5 government：临澜市政务服务和数据管理局（linlan-data.example，10.61.0.0/16）

政务的新类型落在一网通办门户与 App、网站群、政务云租户（云账号与云资源）、钉钉工作群、办件编号与证件核验。政务云厂商用虚构的租户标识与真实格式的资源 ID；政务网站标识不属于画像类型，不要为它编造类型。

**画像内的新类型与下限**（共 22 类）：

- M1（每类 ≥ 3）：`service`、`web_path`、`mobile_app`、`mini_program`、`official_account`、`app_id`、`public_key`、`social_account`、`filing_number`
- M2（每类 ≥ 1）：`network_zone`、`chat_group`、`product`、`database`、`file_share`、`cloud_account`、`cloud_resource`、`user_group`、`ad_domain`、`id_document`、`member_no`、`vulnerability`、`reported_issue`
- App、小程序、公众号：「一网通办」App（Android + iOS）、办事大厅小程序、政务公众号

**当前缺口**（`python -m fmtkit.coverage ../corpus/government --profile`，现有语料）：

| 组 | 类型：现有 → 下限 | 还需 |
|---|---|---:|
| M1 | `service` 0→3、`web_path` 0→3、`mobile_app` 0→3、`mini_program` 0→3、`official_account` 0→3、`app_id` 0→3、`public_key` 0→3、`social_account` 0→3、`filing_number` 0→3 | 27 |
| M2 | `network_zone` 0→1、`chat_group` 0→1、`product` 0→1、`database` 0→1、`file_share` 0→1、`cloud_account` 0→1、`cloud_resource` 0→1、`user_group` 0→1、`ad_domain` 0→1、`id_document` 0→1、`member_no` 0→1、`vulnerability` 0→1、`reported_issue` 0→1 | 13 |
| 核心 22 类 | 全部已达标（每类 ≥ 3） | 0 |
| **合计** | 22 类未达标 | **40** |

**建议新增的场景文件**（共 21 个文件，含 3 个反例；A1–A5 为必做）：

| 场景 | 建议路径 | 格式 | 场景说明 | 主要新类型 |
|---|---|---|---|---|
| A1 | `安全评估/渗透测试报告_一网通办门户与政务App_V1.0.docx` | docx | 外部渗透：门户、App 网关、办件查询接口、电子证照接口的越权与信息泄露；范围含公众号与小程序后端 | `service`、`web_path`、`product`、`vulnerability`、`reported_issue`、`network_zone`、`mobile_app`、`app_id`、`official_account`、`mini_program` |
| A2 | `安全评估/漏洞扫描报告_政务云租户网络_2026Q3.pdf` | pdf | 政务云租户 VPC 内主机与中间件的扫描结果 | `service`、`product`、`vulnerability`、`cloud_resource` |
| A3 | `安全评估/等保三级整改清单_政务云平台与一网通办.xlsx` | xlsx | 政务云平台、一网通办的差距项与整改状态、备案编号 | `filing_number`、`reported_issue`、`network_zone`、`ad_domain`、`database` |
| A4 | `安全评估/互联网暴露面清单_网站群与政务服务_2026Q4.xlsx` | xlsx | 网站群、政务服务入口、数据开放平台的对外资产与 ICP 与公安备案号 | `service`、`web_path`、`product`、`filing_number` |
| A5 | `安全评估/应急响应报告_网站群首页被篡改与外链挂马.docx` | docx | 某委办局站点被篡改并挂马：时间线、入口漏洞、IOC、处置、全站加固 | `reported_issue`、`vulnerability`、`web_path`、`service`、`public_key` |
| B | `移动应用/政务App/android/AndroidManifest.xml`<br>`移动应用/政务App/android/build.gradle.kts`<br>`移动应用/政务App/ios/Info.plist` | xml / kts / plist | 政务 App 的 Android 与 iOS 工程配置 | `app_id`、`mobile_app` |
| B | `移动应用/办事大厅小程序/project.config.json`<br>`移动应用/办事大厅小程序/app.json` | json | 办事大厅小程序工程配置 | `mini_program`、`app_id` |
| B | `移动应用/公众号与政务新媒体运营交接.docx` | docx | 政务公众号与新媒体账号的运营交接：原始 ID、AppID、运营者账号、备案编号 | `official_account`、`mini_program`、`social_account`、`app_id`、`filing_number` |
| B | `移动应用/钉钉工作群通知截图.png` | png | 办件督办与值班通知的钉钉群聊截图（OCR 文字里有群名或群号与成员账号） | `chat_group`、`social_account` |
| C | `资产台账/政务云资源清单.xlsx` | xlsx | 政务云租户账号、云主机、数据库、安全组与专有网络的资源 ID | `cloud_account`、`cloud_resource`、`network_zone`、`product` |
| C | `资产台账/办件登记与证件核验台账.xlsx` | xlsx | 办件编号、办理事项、外籍与港澳台办事人证件核验记录 | `member_no`、`id_document` |
| D | `云与运维/AD域账号与用户组清单.xlsx` | xlsx | 统一身份认证与办公域的账号、用户组、域控地址 | `ad_domain`、`user_group` |
| D | `云与运维/数据库与共享目录清单.xlsx` | xlsx | 一网通办、数据共享交换平台的数据库名与共享目录 | `database`、`file_share`、`product` |
| D | `云与运维/堡垒机/authorized_keys`<br>`云与运维/堡垒机/sshd_登录审计.log` | authorized_keys / log | 堡垒机与跳板机的运维公钥清单与 sshd 登录审计日志（登录用的公钥指纹） | `public_key` |

**反例文件**（`risks` 留空，不埋设第 8 节列出的易误报类型）：

| 建议路径 | 格式 | 易误报内容 |
|---|---|---|
| `日志/公文办理接口日志_20261010.log` | log | 文号 临澜数管〔2026〕12 号、办件流水号、版本号、UUID、12:30 一类的时间 |
| `源码/报表/hotline_stats.py` | py | 12345 热线工单统计：import 路径、工单号拼接、满意度比值、git 提交号 |
| `办公室/信息化运维周报_第42周.md` | md | 周报：办件量同比、端口范围与 any、4 段数字的版本号、形似域名的文件名 |

### 7.6 manufacturing：衡钧智能装备（hengjun-equip.example，办公网 10.71.0.0/16，产线 192.168.71.0/24）

制造业画像里只有 service、web_path、public_key、filing_number 四个 M1 类型和 9 个 M2 类型。重点是产线网络分区、PLC 与机器人序列号、设备厂商远程维护（ToDesk、向日葵一类）、工单号与工号。

**画像内的新类型与下限**（共 13 类）：

- M1（每类 ≥ 3）：`service`、`web_path`、`public_key`、`filing_number`
- M2（每类 ≥ 1）：`network_zone`、`device_serial`、`remote_access_id`、`product`、`database`、`file_share`、`member_no`、`vulnerability`、`reported_issue`
- 画像**没有** App、小程序、公众号与社交账号，不要为此新增相关文件。

**当前缺口**（`python -m fmtkit.coverage ../corpus/manufacturing --profile`，现有语料）：

| 组 | 类型：现有 → 下限 | 还需 |
|---|---|---:|
| M1 | `service` 0→3、`web_path` 0→3、`public_key` 0→3、`filing_number` 0→3 | 12 |
| M2 | `network_zone` 0→1、`device_serial` 0→1、`remote_access_id` 0→1、`product` 0→1、`database` 0→1、`file_share` 0→1、`member_no` 0→1、`vulnerability` 0→1、`reported_issue` 0→1 | 9 |
| 核心 22 类 | 全部已达标（每类 ≥ 3） | 0 |
| **合计** | 13 类未达标 | **21** |

**建议新增的场景文件**（共 16 个文件，含 3 个反例；A1–A5 为必做）：

| 场景 | 建议路径 | 格式 | 场景说明 | 主要新类型 |
|---|---|---|---|---|
| A1 | `安全评估/渗透测试报告_办公网与工业DMZ_V1.0.docx` | docx | 办公网与工业 DMZ 的渗透：MES 门户、供应商门户、设备联网平台、堡垒机 | `service`、`web_path`、`product`、`vulnerability`、`reported_issue`、`network_zone` |
| A2 | `安全评估/漏洞扫描报告_产线上位机与工业交换机_2026Q3.pdf` | pdf | 产线上位机、数采网关、工业交换机的扫描结果（旧版 Windows 与默认服务暴露） | `service`、`product`、`vulnerability`、`network_zone` |
| A3 | `安全评估/工控安全检查整改清单_2026.xlsx` | xlsx | 工控安全检查与等保差距项：隔离、白名单、补丁、备份；备案编号 | `filing_number`、`reported_issue`、`network_zone`、`product` |
| A4 | `安全评估/互联网暴露面清单_2026Q4.xlsx` | xlsx | 官网、供应商门户、设备联网平台、VPN 入口的对外资产与 ICP 备案号 | `service`、`web_path`、`product`、`filing_number` |
| A2 | `安全评估/nmap_工业DMZ扫描_20260922.txt` | txt | 对工业 DMZ 的 nmap 扫描输出：OPC UA、Modbus、HTTP 管理口、SSH | `service`、`product`、`web_path` |
| A5 | `安全评估/应急响应报告_产线上位机勒索病毒.docx` | docx | 装配线上位机被加密：传播路径、停线时长、IOC、处置；攻击者留下的 SSH 公钥与远控设备码 | `reported_issue`、`vulnerability`、`device_serial`、`remote_access_id`、`service`、`public_key` |
| C | `资产台账/PLC与工业机器人序列号台账.xlsx` | xlsx | PLC、机器人、数控设备与工业交换机的序列号、型号、所在产线 | `device_serial`、`product`、`network_zone` |
| C | `资产台账/设备厂商远程维护登记表.xlsx` | xlsx | 厂商远程维护的设备、远程控制工具与设备码、授权时段、工单号 | `remote_access_id`、`device_serial`、`member_no` |
| C | `资产台账/班组与工号对照表.xlsx` | xlsx | 装配车间的班组、工号与岗位 | `member_no` |
| D | `云与运维/产线网络分区与防火墙策略清单.xlsx` | xlsx | 办公网、工业 DMZ、产线 L2 与 L3 的网段、放行的端口服务与工业防火墙型号 | `network_zone`、`service`、`product` |
| D | `云与运维/MES数据库与图纸共享清单.xlsx` | xlsx | MES、PLM、WMS 的数据库名与图纸共享目录 | `database`、`file_share`、`product` |
| D | `云与运维/堡垒机/authorized_keys`<br>`云与运维/堡垒机/known_hosts` | authorized_keys / known_hosts | 运维堡垒机的公钥与已知主机 | `public_key` |

**反例文件**（`risks` 留空，不埋设第 8 节列出的易误报类型）：

| 建议路径 | 格式 | 易误报内容 |
|---|---|---|
| `产线/PLC地址对照表.txt` | txt | %MW100、DB1.DBX0.0 一类的存储地址、G 代码行号、物料编码：形似端口与版本，但都不是 |
| `日志/数采网关日志_20260920.log` | log | OPC UA 节点标识 ns=2;s=Line1.Temp、采样周期、版本号、UUID、12:30 一类的时间 |
| `智能制造部/产能周报_第39周.md` | md | 稼动率与良率的比值、4 段数字的软件版本、端口范围与 any、形似域名的文件名 |

### 7.7 internet：芃屿网络科技（pengyu-tech.example，10.81.0.0/16，容器网段 172.20.0.0/16）

互联网公司的新类型最全：App、多平台小程序（微信 / 支付宝 / 抖音）、公众号与社媒矩阵、云账号与资源、对象存储桶、Webhook、群聊和移动终端标识。App 名取 `ids.mobile_app_name(rng, "internet")` 一类生成的名称，它带的品牌词（屿集）已登记在工具包里；不要自己再造需要登记品牌词的名称。

**画像内的新类型与下限**（共 22 类）：

- M1（每类 ≥ 3）：`service`、`web_path`、`mobile_app`、`mini_program`、`official_account`、`app_id`、`public_key`、`social_account`、`filing_number`
- M2（每类 ≥ 1）：`chat_group`、`mobile_device_id`、`product`、`database`、`code_repo`、`cloud_account`、`cloud_resource`、`object_bucket`、`user_group`、`webhook`、`member_no`、`vulnerability`、`reported_issue`
- App、小程序、公众号：屿集 App（Android + iOS）、微信 / 支付宝 / 抖音小程序、公众号与社媒矩阵

**当前缺口**（`python -m fmtkit.coverage ../corpus/internet --profile`，现有语料）：

| 组 | 类型：现有 → 下限 | 还需 |
|---|---|---:|
| M1 | `service` 0→3、`web_path` 0→3、`mobile_app` 0→3、`mini_program` 0→3、`official_account` 0→3、`app_id` 0→3、`public_key` 0→3、`social_account` 0→3、`filing_number` 0→3 | 27 |
| M2 | `chat_group` 0→1、`mobile_device_id` 0→1、`product` 0→1、`database` 0→1、`code_repo` 0→1、`cloud_account` 0→1、`cloud_resource` 0→1、`object_bucket` 0→1、`user_group` 0→1、`webhook` 0→1、`member_no` 0→1、`vulnerability` 0→1、`reported_issue` 0→1 | 13 |
| 核心 22 类 | 全部已达标（每类 ≥ 3） | 0 |
| **合计** | 22 类未达标 | **40** |

**建议新增的场景文件**（共 25 个文件，含 3 个反例；A1–A5 为必做）：

| 场景 | 建议路径 | 格式 | 场景说明 | 主要新类型 |
|---|---|---|---|---|
| A1 | `安全评估/渗透测试报告_App网关与开放平台API_V1.0.docx` | docx | 外部渗透：App 网关、开放平台 API 的鉴权与签名绕过、短链与分享接口；范围含公众号与小程序后端 | `service`、`web_path`、`product`、`vulnerability`、`reported_issue`、`mobile_app`、`app_id`、`official_account`、`mini_program` |
| A2 | `安全评估/漏洞扫描报告_容器平台与云主机_2026Q4.pdf` | pdf | 容器平台节点、云主机与中间件的漏洞明细 | `service`、`product`、`vulnerability`、`web_path` |
| A3 | `安全评估/数据安全合规整改清单_等保与个人信息保护.xlsx` | xlsx | 等保与个人信息保护检查的差距项、整改状态、备案编号 | `filing_number`、`reported_issue`、`database`、`user_group` |
| A4 | `安全评估/互联网暴露面清单_多域名与CDN_2026Q4.xlsx` | xlsx | 主站、开放平台、活动页、静态资源域名的对外资产与备案号 | `service`、`web_path`、`product`、`filing_number`、`object_bucket` |
| A5 | `安全评估/应急响应报告_对象存储桶公开读导致用户数据外泄.docx` | docx | 活动页上传桶被设为公开读；发现经过、影响范围、IOC、处置 | `reported_issue`、`object_bucket`、`cloud_account`、`web_path`、`vulnerability` |
| B | `移动应用/屿集App/android/AndroidManifest.xml`<br>`移动应用/屿集App/android/build.gradle.kts`<br>`移动应用/屿集App/ios/Info.plist` | xml / kts / plist | 屿集 App 的 Android 与 iOS 工程配置（含友盟、极光、高德等 SDK 标识） | `app_id`、`mobile_app` |
| B | `移动应用/小程序/微信/project.config.json`<br>`移动应用/小程序/支付宝/mini.project.json`<br>`移动应用/小程序/抖音/project.config.json` | json | 三个平台的小程序工程配置：AppID、合法域名 | `mini_program`、`app_id` |
| B | `移动应用/公众号与社媒矩阵运营交接.docx` | docx | 公众号、视频号与微博、抖音官方号的运营交接：原始 ID、AppID、运营者账号、运营群 | `official_account`、`social_account`、`chat_group`、`app_id`、`filing_number` |
| C | `资产台账/用户设备指纹导出_20261012.csv` | csv | 埋点日志导出：设备指纹字段（IMEI、IDFA、OAID、Android ID）与用户编号 | `mobile_device_id`、`member_no` |
| D | `云与运维/terraform.tfstate` | tfstate | 云账号、云主机、安全组、对象存储桶的 Terraform 状态文件 | `cloud_account`、`cloud_resource`、`object_bucket` |
| D | `云与运维/告警机器人桥接配置.yaml` | yaml | 告警转发到企业微信、钉钉、飞书群机器人的配置与群 ID | `webhook`、`chat_group` |
| D | `云与运维/IAM用户组与角色清单.xlsx` | xlsx | 云控制台与堡垒机的用户组、角色、成员 | `user_group`、`cloud_account` |
| D | `云与运维/代码仓库与CI配置/.gitlab-ci.yml`<br>`云与运维/代码仓库与CI配置/仓库清单.md` | yaml / md | 平台研发各项目的仓库地址、流水线与镜像仓库 | `code_repo`、`product` |
| D | `云与运维/数据库与中间件清单.xlsx` | xlsx | 各业务线的数据库名、版本与中间件 | `database`、`product` |
| D | `云与运维/堡垒机/authorized_keys`<br>`云与运维/堡垒机/sshd_登录审计.log` | authorized_keys / log | 堡垒机与跳板机的运维公钥清单与 sshd 登录审计日志（登录用的公钥指纹） | `public_key` |
| C | `资产台账/运维值班通讯录.xlsx` | xlsx | 信息部门值班与应急联系人：姓名、手机、邮箱、微信号与 QQ 号 | `social_account` |

**反例文件**（`risks` 留空，不埋设第 8 节列出的易误报类型）：

| 建议路径 | 格式 | 易误报内容 |
|---|---|---|
| `日志/CI构建日志_20261011.log` | log | 容器镜像摘要 sha256、git 提交号、UUID、依赖坐标与版本号、耗时比 |
| `源码/网关/rate_limiter.go` | go | 限流器：import 路径、常量、trace id（32 位十六进制）、logger 名、15 位 Luhn 数字（无键名） |
| `SRE运维部/值班周报_第41周.md` | md | 周报：12:30 一类的时间、端口范围与 any、4 段数字的版本号、形似域名的文件名 |

### 7.8 media：泱声广电传媒（yangsheng-media.example，10.91.0.0/16）

广电的新类型落在融媒体 App、直播小程序、新媒体账号矩阵、编码器与摄像机序列号（含国标设备编码）、CDN 与对象存储、广告合同编号。SMPTE 时码、码率与分辨率是典型的形似内容，留给反例。

**画像内的新类型与下限**（共 21 类）：

- M1（每类 ≥ 3）：`service`、`web_path`、`mobile_app`、`mini_program`、`official_account`、`app_id`、`public_key`、`social_account`、`filing_number`
- M2（每类 ≥ 1）：`chat_group`、`device_serial`、`product`、`database`、`file_share`、`cloud_account`、`cloud_resource`、`object_bucket`、`webhook`、`member_no`、`vulnerability`、`reported_issue`
- App、小程序、公众号：融媒体 App（Android + iOS）、直播小程序、公众号与视频号矩阵

**当前缺口**（`python -m fmtkit.coverage ../corpus/media --profile`，现有语料）：

| 组 | 类型：现有 → 下限 | 还需 |
|---|---|---:|
| M1 | `service` 0→3、`web_path` 0→3、`mobile_app` 0→3、`mini_program` 0→3、`official_account` 0→3、`app_id` 0→3、`public_key` 0→3、`social_account` 0→3、`filing_number` 0→3 | 27 |
| M2 | `chat_group` 0→1、`device_serial` 0→1、`product` 0→1、`database` 0→1、`file_share` 0→1、`cloud_account` 0→1、`cloud_resource` 0→1、`object_bucket` 0→1、`webhook` 0→1、`member_no` 0→1、`vulnerability` 0→1、`reported_issue` 0→1 | 12 |
| 核心 22 类 | 全部已达标（每类 ≥ 3） | 0 |
| **合计** | 21 类未达标 | **39** |

**建议新增的场景文件**（共 22 个文件，含 3 个反例；A1–A5 为必做）：

| 场景 | 建议路径 | 格式 | 场景说明 | 主要新类型 |
|---|---|---|---|---|
| A1 | `安全评估/渗透测试报告_融媒体发布平台与新媒体账号管理_V1.0.docx` | docx | 外部渗透：融媒体发布后台、新媒体账号管理系统、直播推流鉴权接口；范围含公众号与小程序后端 | `service`、`web_path`、`product`、`vulnerability`、`reported_issue`、`mobile_app`、`app_id`、`official_account`、`mini_program` |
| A2 | `安全评估/漏洞扫描报告_非编网与媒资系统_2026Q3.pdf` | pdf | 非编网、媒资服务器、文件共享的漏洞明细 | `service`、`product`、`vulnerability`、`web_path` |
| A3 | `安全评估/等保整改清单_播出与融媒体系统.xlsx` | xlsx | 播出控制与融媒体平台的差距项、整改状态、备案编号 | `filing_number`、`reported_issue`、`database`、`file_share` |
| A4 | `安全评估/互联网暴露面清单_直播与CDN回源_2026Q4.xlsx` | xlsx | 官网、直播推流入口、IPTV 门户、CDN 回源的对外资产与备案号 | `service`、`web_path`、`product`、`filing_number`、`object_bucket` |
| A5 | `安全评估/应急响应报告_官方微博账号被盗发布不当内容.docx` | docx | 新媒体账号被盗用：发现、止损、IOC、处置、账号管理加固 | `reported_issue`、`vulnerability`、`social_account`、`web_path`、`service` |
| B | `移动应用/融媒体App/android/AndroidManifest.xml`<br>`移动应用/融媒体App/android/build.gradle.kts`<br>`移动应用/融媒体App/ios/Info.plist` | xml / kts / plist | 融媒体 App 的 Android 与 iOS 工程配置 | `app_id`、`mobile_app` |
| B | `移动应用/直播小程序/project.config.json`<br>`移动应用/直播小程序/app.json` | json | 直播小程序工程配置 | `mini_program`、`app_id` |
| B | `移动应用/公众号与视频号矩阵运营交接.docx` | docx | 公众号、视频号与微博、抖音、B 站官方号的运营交接 | `official_account`、`mini_program`、`social_account`、`app_id`、`filing_number` |
| B | `移动应用/新媒体运营群聊截图.png` | png | 新媒体运营群的聊天截图（OCR 文字里有群名或群号、成员账号与口令发放） | `chat_group`、`social_account` |
| C | `资产台账/编码器摄像机与播出设备台账.xlsx` | xlsx | 编码器、摄像机、播出服务器的序列号与国标设备编码、所在机房 | `device_serial`、`product` |
| C | `资产台账/广告客户与合同编号登记.xlsx` | xlsx | 广告客户的客户号与合同订单号 | `member_no` |
| D | `云与运维/CDN与对象存储资源清单.tfstate` | tfstate | 云账号、CDN 域名、对象存储桶的状态文件 | `cloud_account`、`cloud_resource`、`object_bucket` |
| D | `云与运维/告警机器人配置.yaml` | yaml | 播出与传输告警转发到企业微信、钉钉群机器人的配置 | `webhook`、`chat_group` |
| D | `云与运维/媒资数据库与共享目录清单.xlsx` | xlsx | 媒资、非编网、版权系统的数据库名与共享目录 | `database`、`file_share`、`product` |
| D | `云与运维/堡垒机/authorized_keys`<br>`云与运维/堡垒机/sshd_登录审计.log` | authorized_keys / log | 堡垒机与跳板机的运维公钥清单与 sshd 登录审计日志（登录用的公钥指纹） | `public_key` |

**反例文件**（`risks` 留空，不埋设第 8 节列出的易误报类型）：

| 建议路径 | 格式 | 易误报内容 |
|---|---|---|
| `日志/转码任务日志_20261008.log` | log | SMPTE 时码 00:12:30:15、码率 8000k、分辨率 1920x1080、帧率 25、版本号与 UUID |
| `节目制作/串联单导出.csv` | csv | 节目时长、起止时码、栏目编号、4 段数字的素材编号：形似 IP 与版本，但都不是 |
| `技术中心/传输周报_第40周.md` | md | 周报：卫星传输误码率比值、12:30 一类的时间、端口范围与 any |

### 7.9 civil-aviation：穹翼航空（qiongyi-air.example，10.101.0.0/16）

航司的新类型落在官网订座与 App、值机小程序、旅客证件（护照、港澳台通行证）、PNR 与票号、登机口与行李 PDA 的序列号与 IMEI、机场 VPN 与离港接口的网络分区。画像没有社交账号要求。航班号、机型、四字码、PNR 是典型的形似内容，留给反例。

**画像内的新类型与下限**（共 18 类）：

- M1（每类 ≥ 3）：`service`、`web_path`、`mobile_app`、`mini_program`、`official_account`、`app_id`、`public_key`、`filing_number`
- M2（每类 ≥ 1）：`network_zone`、`device_serial`、`mobile_device_id`、`product`、`database`、`file_share`、`id_document`、`member_no`、`vulnerability`、`reported_issue`
- App、小程序、公众号：穹翼航空 App（Android + iOS）、值机小程序、公众号

**当前缺口**（`python -m fmtkit.coverage ../corpus/civil-aviation --profile`，现有语料）：

| 组 | 类型：现有 → 下限 | 还需 |
|---|---|---:|
| M1 | `service` 0→3、`web_path` 0→3、`mobile_app` 0→3、`mini_program` 0→3、`official_account` 0→3、`app_id` 0→3、`public_key` 0→3、`filing_number` 0→3 | 24 |
| M2 | `network_zone` 0→1、`device_serial` 0→1、`mobile_device_id` 0→1、`product` 0→1、`database` 0→1、`file_share` 0→1、`id_document` 0→1、`member_no` 0→1、`vulnerability` 0→1、`reported_issue` 0→1 | 10 |
| 核心 22 类 | 全部已达标（每类 ≥ 3） | 0 |
| **合计** | 18 类未达标 | **34** |

**建议新增的场景文件**（共 21 个文件，含 3 个反例；A1–A5 为必做）：

| 场景 | 建议路径 | 格式 | 场景说明 | 主要新类型 |
|---|---|---|---|---|
| A1 | `安全评估/渗透测试报告_官网订座与穹翼航空App_V1.0.docx` | docx | 外部渗透：官网订座、App 网关、常旅客登录与积分接口、值机小程序后端；范围含公众号与小程序后端 | `service`、`web_path`、`product`、`vulnerability`、`reported_issue`、`network_zone`、`mobile_app`、`app_id`、`official_account`、`mini_program` |
| A2 | `安全评估/漏洞扫描报告_离港接口区与机场VPN_2026Q4.pdf` | pdf | 离港接口区、机场 VPN 网关、订座前置的漏洞明细 | `service`、`product`、`vulnerability`、`network_zone` |
| A3 | `安全评估/等保整改清单_订座与运控系统.xlsx` | xlsx | 订座、运控、常旅客系统的差距项与整改状态、备案编号 | `filing_number`、`reported_issue`、`network_zone`、`database` |
| A4 | `安全评估/互联网暴露面清单_官网值机与行李查询_2026Q4.xlsx` | xlsx | 官网、值机、行李查询、App 网关的对外资产与备案号 | `service`、`web_path`、`product`、`filing_number` |
| A5 | `安全评估/应急响应报告_常旅客账号撞库与积分盗刷.docx` | docx | 常旅客账号撞库、积分被兑换；时间线、IOC、风控与处置 | `reported_issue`、`vulnerability`、`web_path`、`service`、`member_no` |
| B | `移动应用/穹翼航空App/android/AndroidManifest.xml`<br>`移动应用/穹翼航空App/android/build.gradle.kts`<br>`移动应用/穹翼航空App/ios/Info.plist` | xml / kts / plist | App 的 Android 与 iOS 工程配置 | `app_id`、`mobile_app` |
| B | `移动应用/值机小程序/project.config.json`<br>`移动应用/值机小程序/app.json` | json | 值机小程序工程配置 | `mini_program`、`app_id` |
| B | `移动应用/公众号运营交接文档.docx` | docx | 企业公众号与值机小程序的运营交接、AppID 与回调配置、备案编号 | `official_account`、`mini_program`、`app_id`、`filing_number` |
| C | `资产台账/登机口与行李PDA设备台账.xlsx` | xlsx | 登机口扫描枪、行李 PDA、值机终端的序列号、资产编号与 IMEI | `device_serial`、`mobile_device_id` |
| C | `资产台账/特殊旅客与外籍旅客名单.xlsx` | xlsx | 外籍与港澳台旅客的证件号、PNR 与票号、航班 | `id_document`、`member_no` |
| C | `资产台账/常旅客积分调整工单.xlsx` | xlsx | 常旅客号与积分调整工单、经办人 | `member_no` |
| D | `云与运维/机场VPN与离港接口网络分区表.xlsx` | xlsx | 机场 VPN、离港接口、运控与互联网区的网段与放行的端口服务 | `network_zone`、`service`、`product` |
| D | `云与运维/数据库与共享目录清单.xlsx` | xlsx | 订座、运控、常旅客的数据库名与共享目录 | `database`、`file_share`、`product` |
| D | `云与运维/堡垒机/authorized_keys`<br>`云与运维/堡垒机/sshd_登录审计.log` | authorized_keys / log | 堡垒机与跳板机的运维公钥清单与 sshd 登录审计日志（登录用的公钥指纹） | `public_key` |

**反例文件**（`risks` 留空，不埋设第 8 节列出的易误报类型）：

| 建议路径 | 格式 | 易误报内容 |
|---|---|---|
| `日志/航班运行接口日志_20261012.log` | log | 航班号 QY1234、机型 A320-232、四字码 ZSPD、0930Z 一类的时间、6 位 PNR、13 位票号（无键名） |
| `源码/运控/flight_plan_check.py` | py | 航班计划校验：import 路径、航段 PVG-CAN、常量、git 提交号、UUID |
| `信息技术部/运维周报_第42周.md` | md | 周报：准点率与取消率的比值、端口范围与 any、4 段数字的版本号 |

### 7.10 education：临澜理工大学（linlan-ut.example，10.111.0.0/16，学生宿舍 172.21.0.0/16）

高校的新类型落在校园 App、迎新小程序、招生公众号、班级与实验室群聊、学号与工号、留学生证件、实验室 GPU 服务器资产和统一认证的 AD 域与用户组。课程号、学分比、成绩是典型的形似内容，留给反例。

**画像内的新类型与下限**（共 21 类）：

- M1（每类 ≥ 3）：`service`、`web_path`、`mobile_app`、`mini_program`、`official_account`、`app_id`、`public_key`、`social_account`、`filing_number`
- M2（每类 ≥ 1）：`chat_group`、`device_serial`、`product`、`database`、`file_share`、`code_repo`、`user_group`、`ad_domain`、`id_document`、`member_no`、`vulnerability`、`reported_issue`
- App、小程序、公众号：校园 App（Android + iOS）、迎新小程序、招生办公众号

**当前缺口**（`python -m fmtkit.coverage ../corpus/education --profile`，现有语料）：

| 组 | 类型：现有 → 下限 | 还需 |
|---|---|---:|
| M1 | `service` 0→3、`web_path` 0→3、`mobile_app` 0→3、`mini_program` 0→3、`official_account` 0→3、`app_id` 0→3、`public_key` 0→3、`social_account` 0→3、`filing_number` 0→3 | 27 |
| M2 | `chat_group` 0→1、`device_serial` 0→1、`product` 0→1、`database` 0→1、`file_share` 0→1、`code_repo` 0→1、`user_group` 0→1、`ad_domain` 0→1、`id_document` 0→1、`member_no` 0→1、`vulnerability` 0→1、`reported_issue` 0→1 | 12 |
| 核心 22 类 | 全部已达标（每类 ≥ 3） | 0 |
| **合计** | 21 类未达标 | **39** |

**建议新增的场景文件**（共 23 个文件，含 3 个反例；A1–A5 为必做）：

| 场景 | 建议路径 | 格式 | 场景说明 | 主要新类型 |
|---|---|---|---|---|
| A1 | `安全评估/渗透测试报告_教务系统与校园App_V1.0.docx` | docx | 外部渗透：教务系统、校园 App 网关、统一身份认证、成绩查询接口的越权；范围含公众号与小程序后端 | `service`、`web_path`、`product`、`vulnerability`、`reported_issue`、`mobile_app`、`app_id`、`official_account`、`mini_program` |
| A2 | `安全评估/漏洞扫描报告_校园网服务器与实验室GPU节点_2026Q3.pdf` | pdf | 校园网服务器、实验室 GPU 节点、课程平台的漏洞明细 | `service`、`product`、`vulnerability`、`web_path` |
| A3 | `安全评估/等保整改清单_统一身份认证与教务系统.xlsx` | xlsx | 统一身份认证、教务系统的差距项与整改状态、备案编号 | `filing_number`、`reported_issue`、`ad_domain`、`database` |
| A4 | `安全评估/互联网暴露面清单_二级域名与院系网站_2026Q4.xlsx` | xlsx | 学校二级域名、院系网站、VPN 入口的对外资产与 ICP 备案号 | `service`、`web_path`、`product`、`filing_number` |
| A5 | `安全评估/应急响应报告_钓鱼邮件导致教师邮箱失陷.docx` | docx | 钓鱼邮件、教师邮箱被用于群发；时间线、IOC、处置、认证加固 | `reported_issue`、`vulnerability`、`web_path`、`service`、`public_key` |
| B | `移动应用/校园App/android/AndroidManifest.xml`<br>`移动应用/校园App/android/build.gradle.kts`<br>`移动应用/校园App/ios/Info.plist` | xml / kts / plist | 校园 App 的 Android 与 iOS 工程配置 | `app_id`、`mobile_app` |
| B | `移动应用/迎新小程序/project.config.json`<br>`移动应用/迎新小程序/app.json` | json | 迎新小程序工程配置 | `mini_program`、`app_id` |
| B | `移动应用/公众号与招生宣传运营交接.docx` | docx | 招生办公众号与迎新小程序的运营交接、运营者微信号、备案编号 | `official_account`、`mini_program`、`social_account`、`app_id`、`filing_number` |
| B | `移动应用/班级与实验室群聊截图.png` | png | 班级群与实验室群的聊天截图（OCR 文字里有群名或群号与成员账号） | `chat_group`、`social_account` |
| C | `资产台账/实验室GPU服务器与终端资产台账.xlsx` | xlsx | GPU 服务器、实验室终端的资产编号与序列号、所属课题组 | `device_serial`、`product` |
| C | `资产台账/学生与教职工编号对照表.xlsx` | xlsx | 学号、工号与院系对照 | `member_no` |
| C | `资产台账/留学生证件与住宿登记.xlsx` | xlsx | 留学生护照号与学号、宿舍楼栋 | `id_document`、`member_no` |
| D | `云与运维/统一认证AD域与用户组清单.xlsx` | xlsx | 统一身份认证与办公域的账号、用户组、域控地址 | `ad_domain`、`user_group` |
| D | `云与运维/代码仓库与CI配置.yml` | yaml | 教务、校园 App 项目的仓库地址与流水线 | `code_repo`、`product` |
| D | `云与运维/数据库与共享目录清单.xlsx` | xlsx | 教务、学工、科研系统的数据库名与共享目录 | `database`、`file_share`、`product` |
| D | `云与运维/堡垒机/authorized_keys`<br>`云与运维/堡垒机/sshd_登录审计.log` | authorized_keys / log | 堡垒机与跳板机的运维公钥清单与 sshd 登录审计日志（登录用的公钥指纹） | `public_key` |

**反例文件**（`risks` 留空，不埋设第 8 节列出的易误报类型）：

| 建议路径 | 格式 | 易误报内容 |
|---|---|---|
| `日志/选课系统日志_20261010.log` | log | 课程号 CS101、学分比 3:2、成绩 85.5、学号形似的流水号、版本号与 UUID |
| `源码/教务/grade_stats.py` | py | 成绩统计：import 路径、常量、日期 2026/10/10、git 提交号、15 位 Luhn 数字（无键名） |
| `信息化办公室/网络中心周报_第41周.md` | md | 周报：宿舍网络在线率比值、12:30 一类的时间、端口范围与 any、4 段数字的版本号 |

### 7.11 healthcare：临澜市中心医院（linlan-hospital.example，10.121.0.0/16）

医院的新类型落在互联网医院 App、预约挂号小程序、患者服务公众号、医疗设备序列号与厂商远程维护、病历号与就诊卡号、外籍患者证件、医疗专网分区。时间线以 healthcare 现有文件为准（多为 2024 年）。DICOM UID、HL7 版本号、血压比值是典型的形似内容，留给反例。

**画像内的新类型与下限**（共 20 类）：

- M1（每类 ≥ 3）：`service`、`web_path`、`mobile_app`、`mini_program`、`official_account`、`app_id`、`public_key`、`social_account`、`filing_number`
- M2（每类 ≥ 1）：`network_zone`、`device_serial`、`remote_access_id`、`product`、`database`、`file_share`、`user_group`、`id_document`、`member_no`、`vulnerability`、`reported_issue`
- App、小程序、公众号：互联网医院 App（Android + iOS）、预约挂号小程序、患者服务公众号

**当前缺口**（`python -m fmtkit.coverage ../corpus/healthcare --profile`，现有语料）：

| 组 | 类型：现有 → 下限 | 还需 |
|---|---|---:|
| M1 | `service` 0→3、`web_path` 0→3、`mobile_app` 0→3、`mini_program` 0→3、`official_account` 0→3、`app_id` 0→3、`public_key` 0→3、`social_account` 0→3、`filing_number` 0→3 | 27 |
| M2 | `network_zone` 0→1、`device_serial` 0→1、`remote_access_id` 0→1、`product` 0→1、`database` 0→1、`file_share` 0→1、`user_group` 0→1、`id_document` 0→1、`member_no` 0→1、`vulnerability` 0→1、`reported_issue` 0→1 | 11 |
| 核心 22 类 | 全部已达标（每类 ≥ 3） | 0 |
| **合计** | 20 类未达标 | **38** |

**建议新增的场景文件**（共 23 个文件，含 3 个反例；A1–A5 为必做）：

| 场景 | 建议路径 | 格式 | 场景说明 | 主要新类型 |
|---|---|---|---|---|
| A1 | `安全评估/渗透测试报告_互联网医院与预约挂号小程序_V1.0.docx` | docx | 外部渗透：互联网医院、挂号小程序后端、报告查询接口的越权与信息泄露；范围含公众号与小程序后端 | `service`、`web_path`、`product`、`vulnerability`、`reported_issue`、`network_zone`、`mobile_app`、`app_id`、`official_account`、`mini_program` |
| A2 | `安全评估/漏洞扫描报告_HIS_PACS与医保前置_2024Q3.pdf` | pdf | 院内 HIS、PACS、医保前置的漏洞明细（旧版操作系统与数据库） | `service`、`product`、`vulnerability`、`network_zone` |
| A3 | `安全评估/等保三级整改清单_HIS_EMR与互联网医院.xlsx` | xlsx | HIS、EMR、互联网医院的差距项与整改状态、备案编号 | `filing_number`、`reported_issue`、`network_zone`、`database`、`user_group` |
| A4 | `安全评估/互联网暴露面清单_2024Q4.xlsx` | xlsx | 官网、互联网医院、报告查询、医保接口的对外资产与备案号 | `service`、`web_path`、`product`、`filing_number` |
| A5 | `安全评估/应急响应报告_PACS影像服务器勒索事件.docx` | docx | PACS 影像服务器被加密：入口、影响范围、IOC、处置；厂商远程维护通道被利用 | `reported_issue`、`vulnerability`、`remote_access_id`、`device_serial`、`service`、`web_path` |
| B | `移动应用/互联网医院App/android/AndroidManifest.xml`<br>`移动应用/互联网医院App/android/build.gradle.kts`<br>`移动应用/互联网医院App/ios/Info.plist` | xml / kts / plist | App 的 Android 与 iOS 工程配置 | `app_id`、`mobile_app` |
| B | `移动应用/挂号小程序/project.config.json`<br>`移动应用/挂号小程序/app.json` | json | 预约挂号小程序工程配置 | `mini_program`、`app_id` |
| B | `移动应用/公众号与患者服务群运营交接.docx` | docx | 患者服务公众号与挂号小程序的运营交接、运营者微信号、备案编号 | `official_account`、`mini_program`、`social_account`、`app_id`、`filing_number` |
| C | `资产台账/医疗设备与终端序列号台账.xlsx` | xlsx | CT、MRI、DR、检验设备与护士站终端的序列号、型号、科室 | `device_serial`、`product` |
| C | `资产台账/设备厂商远程维护登记表.xlsx` | xlsx | 厂商远程维护的设备、远程控制工具与设备码、授权时段、工单号 | `remote_access_id`、`device_serial` |
| C | `资产台账/就诊卡与病历号登记_2024Q3.xlsx` | xlsx | 就诊卡号、病历号与科室（含姓名、身份证号等个人标识时，按 bulk_pii_exposure 的口径判定风险标签） | `member_no` |
| C | `资产台账/外籍与港澳台患者证件登记.xlsx` | xlsx | 外籍与港澳台患者的证件号与病历号 | `id_document`、`member_no` |
| D | `云与运维/医疗专网与互联网区网络分区表.xlsx` | xlsx | 医疗专网、办公网、互联网区、医保专线的网段与放行的端口服务 | `network_zone`、`service`、`product` |
| D | `云与运维/数据库与DICOM共享清单.xlsx` | xlsx | HIS、EMR、PACS 的数据库名与影像共享目录、护士站共享账号组 | `database`、`file_share`、`user_group` |
| D | `云与运维/堡垒机/authorized_keys`<br>`云与运维/堡垒机/sshd_登录审计.log` | authorized_keys / log | 堡垒机与跳板机的运维公钥清单与 sshd 登录审计日志（登录用的公钥指纹） | `public_key` |
| C | `资产台账/运维值班通讯录.xlsx` | xlsx | 信息部门值班与应急联系人：姓名、手机、邮箱、微信号与 QQ 号 | `social_account` |

**反例文件**（`risks` 留空，不埋设第 8 节列出的易误报类型）：

| 建议路径 | 格式 | 易误报内容 |
|---|---|---|
| `日志/HL7接口日志_20240920.log` | log | HL7 版本 2.5.1、DICOM UID 1.2.840.…、血压 120/80、检验参考范围 3.5-5.5、版本号与 UUID |
| `源码/检验/result_convert.java` | java | 检验结果转换：import 路径、参考值常量、logger 名、git 提交号、15 位 Luhn 数字（无键名） |
| `信息科/信息科运维周报_第38周.md` | md | 周报：门诊量同比、12:30 一类的时间、端口范围与 any、4 段数字的版本号 |

### 7.12 telecom：九域通信（jiuyu-telecom.example，10.131.0.0/16，管理网 172.22.0.0/16）

电信的新类型最多（24 个）：掌上营业厅 App、查话费小程序、客服公众号，IMEI / IMSI / ICCID / MEID（物联网卡与终端台账）、多厂商设备序列号、云账号、告警 Webhook、群聊、BOSS 与网管的网络分区。IMSI 与 ICCID 按真实格式（MCC 460、ICCID 以 8986 开头）生成；15 位无键名的数字与基站标识是典型的形似内容，留给反例。

**画像内的新类型与下限**（共 24 类）：

- M1（每类 ≥ 3）：`service`、`web_path`、`mobile_app`、`mini_program`、`official_account`、`app_id`、`public_key`、`social_account`、`filing_number`
- M2（每类 ≥ 1）：`network_zone`、`chat_group`、`device_serial`、`mobile_device_id`、`product`、`database`、`file_share`、`code_repo`、`cloud_account`、`user_group`、`ad_domain`、`webhook`、`member_no`、`vulnerability`、`reported_issue`
- App、小程序、公众号：掌上营业厅 App（Android + iOS）、查话费小程序、客服公众号

**当前缺口**（`python -m fmtkit.coverage ../corpus/telecom --profile`，现有语料）：

| 组 | 类型：现有 → 下限 | 还需 |
|---|---|---:|
| M1 | `service` 0→3、`web_path` 0→3、`mobile_app` 0→3、`mini_program` 0→3、`official_account` 0→3、`app_id` 0→3、`public_key` 0→3、`social_account` 0→3、`filing_number` 0→3 | 27 |
| M2 | `network_zone` 0→1、`chat_group` 0→1、`device_serial` 0→1、`mobile_device_id` 0→1、`product` 0→1、`database` 0→1、`file_share` 0→1、`code_repo` 0→1、`cloud_account` 0→1、`user_group` 0→1、`ad_domain` 0→1、`webhook` 0→1、`member_no` 0→1、`vulnerability` 0→1、`reported_issue` 0→1 | 15 |
| 核心 22 类 | 全部已达标（每类 ≥ 3） | 0 |
| **合计** | 24 类未达标 | **42** |

**建议新增的场景文件**（共 25 个文件，含 3 个反例；A1–A5 为必做）：

| 场景 | 建议路径 | 格式 | 场景说明 | 主要新类型 |
|---|---|---|---|---|
| A1 | `安全评估/渗透测试报告_掌上营业厅与BOSS对外接口_V1.0.docx` | docx | 外部渗透：掌上营业厅、BOSS 对外接口、实名核验接口的越权与信息泄露；范围含公众号与小程序后端 | `service`、`web_path`、`product`、`vulnerability`、`reported_issue`、`network_zone`、`mobile_app`、`app_id`、`official_account`、`mini_program` |
| A2 | `安全评估/漏洞扫描报告_网管OMC与IDC_2026Q4.pdf` | pdf | 网管 OMC、IDC 管理网、短信网关的漏洞明细 | `service`、`product`、`vulnerability`、`network_zone` |
| A3 | `安全评估/等保整改清单_BOSS与实名制核验平台.xlsx` | xlsx | BOSS、实名制核验平台的差距项与整改状态、备案编号与电信业务许可证 | `filing_number`、`reported_issue`、`network_zone`、`database` |
| A4 | `安全评估/互联网暴露面清单_官网掌厅与短信网关_2026Q4.xlsx` | xlsx | 官网、掌上营业厅、短信网关、DNS 的对外资产与 ICP 备案号 | `service`、`web_path`、`product`、`filing_number` |
| A5 | `安全评估/应急响应报告_短信网关被利用发送诈骗短信.docx` | docx | 短信网关账号被盗用群发诈骗短信：被滥用的号码卡、时间线、IOC、处置 | `reported_issue`、`vulnerability`、`mobile_device_id`、`web_path`、`service` |
| B | `移动应用/掌上营业厅App/android/AndroidManifest.xml`<br>`移动应用/掌上营业厅App/android/build.gradle.kts`<br>`移动应用/掌上营业厅App/ios/Info.plist` | xml / kts / plist | App 的 Android 与 iOS 工程配置 | `app_id`、`mobile_app` |
| B | `移动应用/查话费小程序/project.config.json`<br>`移动应用/查话费小程序/app.json` | json | 查话费小程序工程配置 | `mini_program`、`app_id` |
| B | `移动应用/公众号与客服微信运营交接.docx` | docx | 客服公众号与客服微信号、企业微信群的运营交接、备案编号 | `official_account`、`mini_program`、`social_account`、`chat_group`、`app_id`、`filing_number` |
| C | `资产台账/物联网卡与终端台账.xlsx` | xlsx | 物联网卡的 ICCID、IMSI、终端 IMEI 与 MEID、客户号 | `mobile_device_id`、`member_no` |
| C | `资产台账/多厂商设备序列号台账.xlsx` | xlsx | 核心网与传输设备的序列号、型号、所在机房（虚构品牌） | `device_serial`、`product` |
| D | `云与运维/云账号与资源清单.tfstate` | tfstate | IT 支撑中心使用的少量云账号与资源状态文件 | `cloud_account` |
| D | `云与运维/告警机器人桥接配置.yaml` | yaml | 网管告警转发到企业微信、钉钉群机器人的配置与群 ID | `webhook`、`chat_group` |
| D | `云与运维/AD域与用户组清单.xlsx` | xlsx | 办公域与 IT 支撑域的账号、用户组、域控地址 | `ad_domain`、`user_group` |
| D | `云与运维/网管与IDC网络分区表.xlsx` | xlsx | 管理网、业务网、IDC 与互联网区的网段与放行的端口服务 | `network_zone`、`service`、`product` |
| D | `云与运维/代码仓库与CI配置.yml` | yaml | 掌厅、BOSS 外围系统的仓库地址与流水线 | `code_repo`、`product` |
| D | `云与运维/数据库与共享清单.xlsx` | xlsx | BOSS、CRM、网管的数据库名与共享目录 | `database`、`file_share`、`product` |
| D | `云与运维/堡垒机/authorized_keys`<br>`云与运维/堡垒机/sshd_登录审计.log` | authorized_keys / log | 堡垒机与跳板机的运维公钥清单与 sshd 登录审计日志（登录用的公钥指纹） | `public_key` |
| C | `资产台账/运维值班通讯录.xlsx` | xlsx | 信息部门值班与应急联系人：姓名、手机、邮箱、微信号与 QQ 号 | `social_account` |

**反例文件**（`risks` 留空，不埋设第 8 节列出的易误报类型）：

| 建议路径 | 格式 | 易误报内容 |
|---|---|---|
| `日志/话单批处理日志_20261012.log` | log | 15 位数字（无键名）、基站标识 460-00-1234-5678、号段 138001、批次号、版本号与 UUID |
| `源码/计费/rating_rules.py` | py | 计费规则：import 路径、费率常量、资费编码、git 提交号、12:30 一类的时间 |
| `网络运维中心/网络运维周报_第41周.md` | md | 周报：割接窗口、告警量比值、端口范围与 any、4 段数字的版本号 |


## 8. 反例文件要求

评测要同时看漏报和误报，所以每个行业要有"形似但不是"的文件。

- 每个行业 **≥ 3 个反例文件**，格式至少 3 种（日志、源码、csv、周报 md 等），`risks` 留空。
- 文件里布满**形似实体**的内容，但不埋设对应类型：
  - Java 包名与 import 路径、logger 名、版本号（4 段数字的版本号、`1.2.3.4` 旁有 version 字样）、git 提交号、UUID、32 位十六进制的追踪号；
  - 12:30 一类的时间与 3:2 一类的比值、日期 2026/10/12、端口范围 `1024-65535` 与 `any`；
  - 15 位 Luhn 数字（没有 IMEI 或卡号键名）、形似域名的文件名（`config.json`、`run.sh`）、`/etc/passwd` 一类的服务器路径；
  - 再加第 7 节每个行业写的行业特有形似内容。
- **不得埋设**这些易误报的类型：`service`、`web_path`、`app_id`、`file_hash`、`mobile_device_id`、`credential`、`access_key`、`private_key`、`connection_string`、`password_hash`。`planted` 里只登记文件里确实有的真实资产（`ip`、`domain`、`host`、`person`、`email`、`department` 等），因为 validate 要求每个文件至少埋设一个值。
- 反例仍要像真实资料：真实的构建日志、真实的业务源码、真实的周报，不是一串乱码；篇幅要求同 `generators/README.md` 第 3 节（日志 ≥ 200 行、源码 ≥ 80 行）。
- 报告里列出每个反例的"易误报内容"与"为什么 `risks` 为空"。

## 9. 不能破坏的东西

1. **已有文件与标注逐字节、逐字段不变。**
   - 已有文件的字节、`manifest.json` 里已有条目的 `planted`、`risks`、`features`、`scenario`、`ocr_text` 等全部不变；新增的只是新文件与新条目。`scripts/corpus_diff.py` 逐项检查（第 11 节第 6 项）。
   - **新文件里不要复用已有文件里的口令**：复用会让已有文件被补上 `password_reuse` 标签，破坏这一条。新文件之间可以复用口令（`mark_password_reuse()` 会给它们补标签）。确实需要复用时，用 `corpus_diff.py --allow <路径>` 登记，并在报告的"偏离说明"里逐条写明原因。
2. **已满足的下限不降**：22 个核心类型每类 ≥ 3 个，7 种风险每种 ≥ 4 个文件，28 个特征与 ir.md 结构触发表全部非 0，附录 B 的"支持但未覆盖"为 0，文件总数、各格式的篇幅下限、口令复用组（≥ 3 组、每组 ≥ 3 种格式）、编码（GBK ≥ 3、UTF-16 ≥ 2、CRLF ≥ 3）。这些只会因新增文件变多而更满足。
3. **体积**：单文件 ≤ 2 MB，行业目录合计 ≤ 15 MB。
4. **可重复生成，且与哈希种子无关**（同 `testdata-fix-requirements.md` 第 4 节）：只用 Python 标准库与 fmtkit；不调用外部程序、不联网；不遍历 `set` 而不排序；不用 `time`、`datetime.now()`、`uuid4`、`os.urandom`、`random` 模块级函数；一个文件一个种子；路径基于 `__file__`；7z 用 `archive.seven_zip_py`，rar 用 `archive.rar_store`；只写字节，需要 CRLF、GBK、UTF-16 时显式编码；日期星期月份直接写字符串。
5. **Windows 兼容**：文件名与压缩包成员名不含 `< > : " \ | ? *` 与控制字符、不以空格或点结尾、不用保留名（`CON`、`NUL`、`COM1`……）、同目录不得只差大小写、相对路径 ≤ 120 个字符。
6. **一致性**：同一个单位一个统一社会信用代码与一个收款账号；人员岗位与通讯录一致；事件时间线前后一致；新文件引用的主机、账号、IP、人员与已有文件一致，不矛盾。
7. **虚构规则**（第 4 节）与"不得削弱检查"：最终验收不用 `--allow-incomplete`、`--allow-unlisted`、`--skip-unavailable`、`--no-generator-check`；不登记文件里没有的埋设值；没运行的检查不写成通过。
8. **只改该行业自己的脚本**；改共享的 `_lib/` 时，用到它的行业都要重新验收。**不要修改 `testdata/tools/`**：遇到工具包缺陷，在脚本里绕开，并在报告里写明现象、最小复现和建议的 diff，由我方合并。
9. **新文件尽量不留工具包默认值**（建议，不作验收门槛：默认值残留不影响产品测试；同第二轮 `testdata-fix-round2.md` 第 5 节"本轮另加四条"的第 2 条，以及它第 3 节表格下面列的三个参数）：带 `dt` 参数的写入器显式传业务时间（含 `jks_keystore` 的条目时间），证书传 `not_before` 与 `days`，ncx 与 ipynb 传 `win_user` / `meta_key`，pptx / pptm 传 `footer_date=True`，`write_ovpn` 内联证书时传真实 PEM，不出现 `2024-05-20 09:30`、`2024/5/20`、`lcbnk`（finance-bank 自己的除外）；业务时间本身也不要恰好取在 2024-05-20。哈希 known_hosts 的每一条都要登记（note 写"明文为 <主机>"）。名单里有性别列或身份证号时先定性别，再用 `ids.person_name(rng, sex=…)` 取名，身份证用 `ids.id_card(rng, birth=…, male=…)`，姓名与性别相称。PDF Producer 等生成工具痕迹不用处理（第二轮第 2 节第 5 条，由我方在工具包里统一改）。

## 10. 工作顺序

**第 0 步：确认工具包并回归。** 结果写进报告。两段共用本包的 `testdata/tools/`，第一段已经跑过回归的，这里不用重跑。

```bash
cd testdata/tools
python -m fmtkit.selftest --out <临时目录>/fmtkit-selftest     # 输出目录名必须是 fmtkit-selftest；应 0 错误 0 警告、两次生成一致
python -m fmtkit._selftest.entity_check
python -m fmtkit._selftest.newtypes_check
python -m fmtkit._selftest.coverage_check
python -m fmtkit._selftest.validate_check
```

**第 1 步：建立基线。**
1. 在做完第二轮必修项的生成脚本上，逐个行业运行 `python testdata/generators/<行业>.py`，再运行 `python -m fmtkit.validate ../corpus/<行业> --strict`，应 0 错误 0 警告；不通过先查清原因，写进报告，不要改语料来凑。
2. 把 `testdata/corpus/` 整个复制一份作为基线（如 `baseline/corpus/`），用 `scripts/hash_corpus.py list` 记下基线的 sha256 清单。**这份基线是第 11 节 `corpus_diff.py` 的比较对象。**
3. 运行 `python -m fmtkit.coverage ../corpus --profile --markdown`，得到你的"当前缺口"，与第 7 节的表对照。

**第 2 步：逐个行业新增。** 12 个行业都要做，可以用子 agent 并行，但每个行业由一个人负责到底。每个行业：
1. 读第 7 节该行业的清单与该行业脚本顶部的单位画像，先读 `_selftest/` 下对应的样例模块；
2. 写新模块与入口调用（第 6.4 节）；
3. 重新生成，开发期可用 `validate --allow-incomplete`，用 `scripts/peek.py` 打开新文件确认内容真实；
4. 跑 `--profile`，补到达标；再按第 11 节验收，写报告。

**第 3 步：跨行业扫描。** 12 个行业全部完成后运行：

```bash
python -I scripts/xindustry.py testdata/tools testdata/corpus finance-bank,energy,insurance,securities,government,manufacturing,internet,media,civil-aviation,education,healthcare,telecom <输出>.json
```

与在 `reference/corpus` 上跑出的结果比较（我方验收脚本也是这样比）：新增文件带来的相同句子（`shared_sentences`）与相似度 ≥ 0.65 的场景（`similar_scenarios`）要逐条处理——属于"照抄换名"的改掉，属于同一种格式自然相似的（如扫描器输出的版式）在汇总报告里写明判断。五类必备场景最容易出这个问题。

## 11. 验收（每个行业交付前全部满足）

在 `testdata/tools` 下运行（Windows 用 `python`，Linux 用 `python3`，路径分隔符按系统写）；第 5、6、9、10、11 项用的 `scripts/` 下的脚本在解包后的根目录运行，语料路径写成 `testdata/corpus/<行业>`（`peek.py` 例外：`python -I scripts/peek.py <行业> "<相对行业目录的路径>"`，第一个参数是行业名，不是目录），基线写成第 10 节第 1 步复制的 `baseline/corpus/<行业>`：

| # | 命令或检查 | 通过条件 |
|---|---|---|
| 1 | `python ../generators/<行业>.py` | 退出码 0 |
| 2 | `python -m fmtkit.validate ../corpus/<行业> --strict` | 退出码 0，错误 0、警告 0；不得使用宽松参数 |
| 3 | `python -m fmtkit.coverage ../corpus/<行业> --profile` | 退出码 0，"结果：达标"（核心 22 类 ≥ 3、画像内 M1 ≥ 3、M2 ≥ 1）；另用 `--min-distinct 2` 跑一遍，不通过的类型写进报告 |
| 4 | `python -m fmtkit.coverage ../corpus --markdown` | 本行业"支持但未覆盖"为 0；7 种风险、ir.md 结构触发表全部非 0 |
| 5 | 确定性：`PYTHONHASHSEED=1` 与 `=2` 各生成一次，用 `scripts/hash_corpus.py` 比较 | "两次生成一致" |
| 6 | `python -I scripts/corpus_diff.py baseline/corpus/<行业> testdata/corpus/<行业>`（在根目录运行） | 退出码 0，"只有预期的新增"；新增文件数、新增埋设值与你的报告一致 |
| 7 | `python -m fmtkit._selftest.winpath_check ../corpus/<行业>`；`python -m fmtkit._selftest.windows_check ../corpus/<行业>` | "问题 0 个"；失败 0（在 Linux 上只有少数检查会运行，跳过项写进报告） |
| 8 | 行业脚本自带的数量下限自检（`_lib/quota`） | 全部满足，不低于第一段（第二轮修复）完成时 |
| 9 | 抽查 **≥ 8 个新增文件**：A1–A5 各 1 个、反例 1 个、App 或台账 1 个、云与运维 1 个，用 `scripts/peek.py` 看 | 内容真实、无占位文字、无重复段落；埋设值的类型对（口令是 credential、包名是 app_id、问题编号是 reported_issue）；新文件与该行业已有文件的主机、人员、时间线一致 |
| 10 | 跨行业扫描（第 10 节第 3 步） | 新增文件相关的条目逐条处理 |
| 11 | 工具包默认值残留（参考，不作验收门槛）：`python -I scripts/residue_scan.py testdata/corpus/<行业> --show-legit`（在根目录运行） | 建议退出码 0，即只剩第二轮 `testdata-fix-round2.md` 第 6 节第 12 项列出的白名单；新文件不得新增命中（白名单按文件路径登记，新文件不在其内；新文件里确有合法命中时，例如 healthcare 时间线在 2024 年而画出的 `Copyright © 2024`，不要为过扫描去改内容，在报告的偏离说明里逐条写明路径、命中与理由） |

第 0 步的工具包回归也要通过。我方复验：收到后在 Windows 上重新生成，重跑第 1–7 项（`windows_check` 会运行全部 11 类检查），人工抽查新增文件与报告。问题会带着复现信息返回给你。

## 12. 交付物与报告格式

一个压缩包 `testdata-entity-result.zip`，两段的成果都在里面，保留仓库内路径：

```text
testdata/generators/<行业>.py                （12 个行业，未改的也放进去，便于整体复验）
testdata/generators/<行业>/...               （两段的新增模块与有改动的模块）
testdata/generators/_lib/...                 （如有）
testdata/reports/<行业>.md                   （第一段：在上一轮报告末尾追加两节，见 testdata-fix-round2.md 第 7 节）
testdata/reports/fix-round2-summary.md       （第一段汇总）
testdata/reports/entity/<行业>.md            （第二段：12 份行业报告）
testdata/reports/entity/summary.md           （第二段汇总）
```

不要放语料（`testdata/corpus/`、基线）、不要放工具包。不要分行业分批交：我方一次验收两段。

**每个行业一份 `testdata/reports/entity/<行业>.md`（中文，如实）**：

1. **新增文件清单**：每个新文件一行。

   | 路径 | 格式 | 场景编号（A1–A5、B、C、D、反例） | 埋设值数 | 新类型 | 风险标签 |
   |---|---|---|---:|---|---|

   清单与 `corpus_diff.py` 输出的"新增文件"一致。
2. **新类型埋设统计**：画像内每个新类型一行，加画像外已埋设的类型。

   | 类型 | 阶段 | 下限 | 补充前 | 新增 | 现有 | 文件数 | 不同值 | 目标量是否达到 | 级别分布 A / B / C / N |
   |---|---|---:|---:|---:|---:|---:|---:|---|---|

   补充前与现有取自 `--profile --all`，新增取自 `corpus_diff.py`。
3. **反例文件**：每个反例一行：路径、易误报内容、为什么 `risks` 为空。
4. **验收结果**：第 11 节第 1–8 项命令的实际输出摘要——validate 汇总行（与基线对比文件数、埋设值数的变化）、`--profile` 的结果行、确定性比较结果、`corpus_diff.py` 的结果行、`winpath_check` 汇总行、`windows_check` 汇总表；第 9 项的抽查清单（文件、看到的问题、怎么处理的）。
5. **偏离说明**：与本需求不一致的地方，包括 `corpus_diff.py --allow` 的每一项及原因、目标量没达到的类型、工具包缺陷（现象、最小复现、建议的 diff）。
6. **没做到的地方**：没做到就写没做到；没运行的检查不要写成通过。

**`testdata/reports/entity/summary.md`** 写：

- 第 0 步工具包回归结果；
- 12 个行业的汇总表：新增文件数、新增埋设值数、M1 与 M2 缺口（补充前 → 补充后）、validate、`--profile`、确定性、`corpus_diff`、winpath；
- 跨行业扫描结果与逐条判断；
- 发现的工具包问题与建议的 diff；
- 没做到的地方。
