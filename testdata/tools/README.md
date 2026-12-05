# fmtkit：clairmap 测试文件格式工具包

`testdata/tools/fmtkit` 是给各行业 agent 用的"造文件"工具包：用参数描述业务内容，得到格式真实、内容确定、带测试标记的样本文件，
同时写出符合 `testdata/README.md` 约定的 `manifest.json`，再由独立实现的校验器逐条核对。

- **只用 Python 标准库**（3.9+，在 Linux 的 3.13 与 Windows 10 的 3.15 上验证），不需要 pip，不联网。外部工具（7-Zip、openssl、ssh-keygen、bsdtar、certutil、Edge、LibreOffice、poppler 等）只用于可选的交叉验证，没有就跳过。
- **确定性**：所有随机性来自调用方传入的 `random.Random`，时间默认固定为 2024-05-20 09:30:00；同一台机器上两次生成逐字节一致。
- **只放虚构数据**：单位、人员、地址、证件号、密钥一律虚构；域名只用保留域名，公网地址只用文档地址段（详见第 2 节）。

## 1. 运行

在 `testdata/tools/` 目录下执行（或把它加进 `PYTHONPATH`）：

```bat
python -m fmtkit.selftest                                   :: 全模块自测：生成 → validate --strict → 二次生成比对
python -m fmtkit.validate ..\corpus\finance-bank             :: 校验一个行业目录，失败时退出码非 0
python -m fmtkit.validate ..\corpus\finance-bank --allow-incomplete   :: 生成过程中用：覆盖不足只报警告
python -m fmtkit.validate ..\corpus\finance-bank --strict    :: 交付前用：警告也算失败
python -m fmtkit.coverage ..\corpus [--markdown|--json|--csv] [--out 文件]
python -m fmtkit.coverage ..\corpus\finance-bank --profile   :: 行业画像的实体类型覆盖检查：输出缺口表，有缺口时退出码 1（见 5.2）
python -m fmtkit._selftest.docx_check                        :: 单个模块的深度检查（见 5.4）
python -m fmtkit._selftest.newtypes_check [-v]            :: 新实体类型生成器与新样例的检查（见 5.4）
python -m fmtkit._selftest.windows_check ..\corpus\finance-bank   :: 用本机工具交叉验证一个语料目录（见 5.5）
```

## 2. 与 testdata/README.md、附录 B 的对齐

全部约定集中在 `fmtkit/conventions.py`（`CONV`），validate、coverage、manifest 都只从这里取值；格式清单在 `fmtkit/appendix_b.py`。

| 约定 | 取值 |
|---|---|
| 测试标记 | `TEST_MARKER_LINE = "【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA"`；写入器默认把它放进正文、页脚、注释行、属性、证书 OU 等可抽取的位置。validate 要求每个非图片文件都能抽到标记（中文或英文任一段） |
| manifest 顶层 | `industry`、`organization{full_name, short_name, english_name, uscc}`、`generator`（固定为 `testdata/generators/<行业>.py`，且文件必须存在）、`files[]`、`gaps[{format, reason}]` |
| 每个文件 | `path`、`appendix_b`（附录 B 类别名，按 format 自动填）、`format`、`scenario`、`features`、`planted[{type, value, where, note?, attributes?, fictional_grade?, normalized?, parts?}]`、`risks`、`ocr_text?`（图片必填） |
| 代码表 | 28 个特征代码、7 个风险代码、62 个实体类型，原样取自 README 与 docs/specs/ontology.md 2.2；`CONV["feature_codes"]` 等。实体类型的出处是 `conventions.ALL_ENTITY_TYPES`（顺序同 ontology.md 2.2 各表的行序，`cargo xtask ontology` 检查它与 `clairmap-contracts` 的 `EntityType` 一致）；`CORE_ENTITY_TYPES`（原有 22 个，兼容名 `ENTITY_TYPES`）供行业脚本做"每类 ≥ 3 个"的覆盖检查；`ENTITY_PHASE`（M1 / M2 / M3+）、`M1_NEW_TYPES`、`PROFILE_ENTITY_TYPES`（行业画像应覆盖的新类型，只用于覆盖报告与补充需求，validate 不据此报错）、`NAMESPACE_PREFIXES`（ontology.md 2.6 的命名空间前缀表）也在同一文件 |
| 行业与单位 | 行业目录名必须是 README 列出的代码（如 `finance-bank`），`organization` 必须与 README 虚构单位表一致（`conventions.organization(行业)` 直接给出）；统一社会信用代码校验位必须有效 |
| 体积 | 单文件 ≤ 2 MB，单行业目录 ≤ 15 MB |
| 虚构数据 | 域名后缀 `example.com/.net/.org`、`*.example`、`*.test`、`*.invalid`，内网保留后缀 `*.internal`、`*.local`、`*.home.arpa`；平台主机映射为 `<平台标签>.example`；真实应用深链 scheme（weixin、alipays、mqq、dingtalk、snssdk…）一律拒绝，自定义深链只能是虚构单位拼音加 app（`lanchuanapp://`）；公网 IPv4 只用 192.0.2.0/24、198.51.100.0/24、203.0.113.0/24，IPv6 用 2001:db8::/32；配置类允许 RFC 1918 内网段；身份证、统一社会信用代码等由 `fmtkit.ids` 生成且校验位正确；AWS 访问密钥只能用官方示例值 `AKIAIOSFODNN7EXAMPLE` |
| 加密文件口令 | **不写进 manifest**。口令必须作为 `credential` 埋设在语料的另一个文件里（例如 `notice/加密文件口令通知.txt`）；validate 把全部 credential 埋设值当作候选口令去解密 |
| 口令复用 | 同一个 credential 值出现在多个文件时，这些文件都要声明 `password_reuse`；`Manifest.mark_password_reuse()` 自动补 |
| gaps | 支持矩阵里"不支持"的附录 B 条目必须出现在 gaps；`Manifest.gaps_from_matrix()` 自动写入，理由取自矩阵 |

与 ir.md 的对应：coverage 输出里有一张"ir.md 结构触发"表，把 §2、§3、§4、§7、§8、§10 列出的结构（批注、修订、备注、元数据、合并单元格、
多行表头、各类隐藏、OCR 图片、键路径、代码块、日志行、压缩包成员、无文本层、口令保护、只识别不解析、截断、扩展名伪装、嵌套、
外部引用、编码、GBK 文件名、宏工程）映射到特征代码或格式，统计每个行业有多少文件触发它们。

## 3. API 总览

### 3.1 返回值：`Artifact`

每个写入函数都返回 `fmtkit.common.Artifact`：`data`（文件字节）、`texts`（文件里实际出现的文本片段）、`ext`（推荐扩展名）、
`meta`（附加信息，如 `ocr_lines` 图片里画出的文字、`credentials` 口令明文与密文对照、`hidden_texts`、`deleted_texts`）。
`art.save(path)` 写盘。

### 3.2 manifest

```python
from fmtkit.manifest import Manifest, planted
m = Manifest("finance-bank", root="testdata/corpus/finance-bank")   # organization、generator 自动按约定填
m.add(rel_path, artifact_or_bytes, format=..., scenario=..., features=[...], risks=[...],
      planted=[planted(type, value, where, note=None, attributes=None, fictional_grade=None,
               normalized=None, parts=None)], ocr_text=None, check=False, password=None)
m.mark_password_reuse()     # 给共享 credential 的文件补 password_reuse，返回改动的路径
m.gaps_from_matrix()        # 把"不支持"条目写进 gaps
m.write()                   # 写 manifest.json，返回路径
```

- `planted()` 的四个可选字段只在给出时写入 manifest：`attributes`（字符串 / 数字 / 布尔值的键值）、`fictional_grade`（A / B / C / N 来源级别，由检查器计算、只作记录；写了就必须与计算值一致，不一致算错误）、`normalized`（期望规范值，如 `wechat:wx…`；validate 对规范值做命名空间与格式检查）、`parts`（复合值的各段原文；`check=True` 与 validate 都逐段核对，不再要求 `value` 原样出现）。
- `check=True`：登记前先用 validate 同一套独立抽取器核对每个埋设值确实在文件里（图片对照 `ocr_text`，加密文件用 `password` 解开），
  不满足就抛 `ValueError` 且不写文件。`password` 只用于这次核对，不进 manifest。
- `add` 会按 format 自动补 `appendix_b`，并按格式补一些推得出的风险/特征（例如 json/yaml/toml/ini/properties/env 里的口令补 `key_path_config`）。
- `ManifestBuilder(root, industry)` 是对齐前的旧接口，仍可用：`title=` 当作 scenario，大写旧代码（`PASSWORD`、`ARCHIVE`……）自动映射成新代码，
  `extension_mismatch=True, real_format=...` 自动加特征，`password=` 只记在 `mb.passwords` 里。

### 3.3 模块一览

| 模块 | 内容 | 主要入口 |
|---|---|---|
| `textfmt` | 按编码 / BOM / 换行写文本；txt、log、md、rst、adoc、无扩展名、csv、tsv、json、jsonl、yaml、toml、xml、ini、properties、env、sql；各语言源代码与脚本 | `write_text`、`write_source`、`write_csv`、`write_json`、`write_yaml`、`write_toml`、`write_ini`、`write_env`、`write_sql`、`write_noext`、`binary_blob` |
| `opsfmt`（textfmt 已重新导出） | rdp、ovpn、WireGuard、ssh_config、tnsnames.ora、odbc.ini、Cisco IOS / 华为 VRP / H3C Comware / FortiGate、.reg、plist、ipynb、har、Postman、OpenAPI、Terraform、Xshell、SecureCRT、MobaXterm、FinalShell、Navicat ncx | `write_rdp`、`write_cisco_ios`、`write_navicat_ncx` … |
| `ooxml.docx` / `ooxml.xlsx` / `ooxml.pptx` | docx/docm、xlsx/xlsm、pptx/pptm：批注、修订、隐藏文字、合并单元格、隐藏 / 深度隐藏工作表、隐藏行列与幻灯片、备注、图片、外部模板、宏工程 | `DocxBuilder`、`XlsxBuilder`、`PptxBuilder` |
| `ooxml_encrypt` | ECMA-376 Agile 口令加密的 docx / xlsx / pptx 与独立解密器 | `encrypt_ooxml`、`decrypt_ooxml` |
| `worddoc` / `xls` / `vba` / `cfb` / `msg` | Word 97 .doc（纯文本段落）、BIFF8 .xls 与 WPS .et、vbaProject.bin、CFB 复合文档写入与读取、Outlook .msg | `word_doc`、`xls_workbook`、`et_workbook`、`vba_project_bin`、`build_cfb`、`msg_file` |
| `pdf` | 多页中文 PDF、表格、链接与 Launch 动作、扫描件页（可带不可见 OCR 层）、RC4-128 / AES-128 加密 | `PdfBuilder` |
| `images`（光栅在 `raster`） | 文字图片、终端 / 登录 / 表格 / 聊天截图、模拟扫描件；PNG / JPEG / BMP / GIF / TIFF / WebP | `render_text`、`terminal_screenshot`、`scanned_document` … |
| `mail` | eml、mht / mhtml、带蜜标外链的 html | `eml`、`mht`、`mhtml`、`html_page` |
| `archive` | zip、嵌套 zip、GBK 文件名 zip、ZipCrypto、tar、tar.gz / tgz、gz、bz2、xz；7z（纯 Python 写入 `seven_zip_py`，或调用 bsdtar 的 `seven_zip`）；RAR 5.0（存储方式 `rar_store`） | `zip_archive`、`nested_zip`、`gbk_zip`、`encrypted_zip`、`tar_gz`、`seven_zip_py`、`rar_store` |
| `crypto`（底层 `pki`、`sshkeys`、`pubkey`、`asn1`、`ed25519`、`blowfish`、`argon2`、`aes`） | RSA / EC / Ed25519 私钥（可口令加密）、X.509 CA 与服务器证书、p12 / pfx、JKS、OpenSSH 私钥与 .pub、known_hosts、authorized_keys、PuTTY ppk（含 Argon2id 加密） | `rsa_private_key`、`ca_certificate`、`pkcs12`、`jks_keystore`、`openssh_private_key`、`putty_ppk` |
| `kdbx` | KeePass KDBX 3.1 写入与独立读取 | `kdbx`、`read_kdbx` |
| `other`（`sqlitefmt`、`odf`、`ofd`、`vsdx`、`drawio`、`rtf`） | sqlite、odt / ods / odp、OFD、vsdx、drawio、rtf | `make_sqlite`、`make_odt`、`make_ofd`、`make_vsdx`、`make_drawio`、`make_rtf` |
| `ids` | 校验位正确的虚构身份证号、统一社会信用代码、银行卡号、手机号、MAC 等，以及虚构数据规则检查；后半部分是 40 个新实体类型的生成函数（见 3.4） | `id_card`、`uscc`、`bank_card`、`mobile`、`ip_allowed`、`domain_allowed`、`aws_example_keys`、`Val`、`SAMPLERS` |
| `conventions` / `appendix_b` | 约定与支持矩阵 | `CONV`、`organization`、`AB.matrix_markdown()` |
| `extract` / `features` / `validate` / `coverage` / `selftest` | 独立抽取器、结构特征检测、校验、覆盖统计、自测 | 见第 5 节 |

各模块完整参数、示例与限制见 `docs/*.md`（写于约定对齐之前，每份开头有对齐说明）。

**写入器的可选参数（交回报告 A2–A6）。** 下面几项新增参数的默认值都保持旧输出，旧脚本生成的字节不变（已用同一组输入对比修改前后输出的 sha256 确认）；
行业脚本里基于默认输出做的字节替换、字节核对因此仍然有效。只有最后一项 `login_screen` 是行为修正，不是可选参数。

- `opsfmt.write_navicat_ncx(..., win_user=WIN_USER_DEFAULT)`：`SettingsSavePath` 里 `C:\Users\<win_user>\Documents\Navicat\…` 的 Windows 用户名。
  默认仍是 `lcbnk`（澜川银行缩写）；不是澜川银行的行业应传入本单位画像里的人员账号，不必再对输出做字节替换。
- `opsfmt.write_ipynb(..., meta_key="lcbnk")`：notebook 级 metadata 里放测试标记的键名；其他行业传中性名（如 `"test_sample"`）。抽取与校验只看标记文字，不看键名。
- `opsfmt.write_har(..., timings=None, page_timings=None)`：`timings` 是对每个 entry 的 `timings` 的覆盖值（键 `blocked / dns / connect / ssl / send / wait / receive`，毫秒），
  entry 里自带的 `"timings"` 再覆盖它；没给 `wait` 时用 `time` 减去 blocked / dns / connect / send / receive 里非负各段之和，使 `time` 与各段之和一致（`ssl` 已含在 `connect` 内，不重复计）。
  `page_timings` 覆盖 `pages[0].pageTimings`（`onContentLoad`、`onLoad`）。默认值是旧行为：dns / connect / ssl 与两个页面计时都是 -1，`send` 1.0、`receive` 2.0、`wait` = `time` - 3.0。
- `mail.eml`：附件的 `content_type` 已带 `charset=`（如 `"text/plain; charset=gbk"`）时，不再追加第二个 `charset` 参数；附件正文转文本抽取时也按这个字符集解码（没带时仍取附件的 `charset`，再默认 utf-8）。
- `ooxml.pptx.PptxBuilder(footer_date=None)`（`make_pptx` 经 `**builder_kwargs` 同样接受）：页脚日期占位符（`datetimeFigureOut` 字段）与备注母版里缓存的日期文字。
  PowerPoint 打开时会按字段重算，但抽取文本与截图里看到的是缓存值。`None`（默认）写 `2024/5/20`，与旧版逐字节相同，**所以现有语料里的 pptx / pptm 字节不变**；
  `True` 取构建器的 `dt`（没给 `dt` 时为 `DEFAULT_DT`），写成 `年/月/日`（月、日不补零，与 PowerPoint 一致）；`datetime` / `date` 取其年月日；`str` 原样写入（如 `"2026/3/18"`）。全部确定，不读系统时间。
  默认不跟随 `dt` 是有意的：旧脚本传了 `dt` 的 pptx 若静默改成跟随，重新生成的字节就与已验收的语料不同；要让页脚日期与文档时间一致，由脚本显式传 `footer_date=True`。
- `images.login_screen`：**只有以 `https://` 开头的 `url` 才在地址栏前画安全锁**，`http://` 与其他写法不画（旧版对任何 `url` 都画锁，与"HTTP 明文登录"的场景矛盾）。
  文字位置与 OCR 文字都不变，只是少了锁图标；因此传 `url="http://…"` 的登录截图重新生成后图片字节会变（交回脚本里是 civil-aviation、education、energy、insurance、media 五个行业的管理后台登录截图），`https://` 的不变。

**取值函数的可选参数（第二轮新增）。** 默认值保持旧输出，现有语料的字节不变。

- `ids.person_name(rng, sex=None)`：`None`（默认）与旧版逐字相同（名从 `GIVEN` 里取，男女用字混放，随机序列也不变）；
  `"男"` / `"M"` / `"male"` 或 `"女"` / `"F"` / `"female"` 时，名的最后一个字取 `GIVEN_MALE` / `GIVEN_FEMALE`，两字名的第一个字取同一性别的字或 `GIVEN_NEUTRAL`。
  名单里有性别列或身份证号时先定性别再取名：`sex = rng.choice(("男", "女"))`、`ids.person_name(rng, sex=sex)`、`ids.id_card(rng, birth=…, male=(sex == "男"))`。
  `sex` 不区分大小写，两端空白会去掉；不认识的值抛 `ValueError`，不会回退成不分性别的写法。自测在 `_selftest/entity_check.py` 第 5b 部分。

### 3.4 新实体类型的取值生成（`fmtkit.ids`）

`ids` 的后半部分为 ontology.md 2.2 的 40 个新类型各写了生成函数，登记表是 `ids.SAMPLERS`（类型 → 若干个 `rng -> Val` 函数；`public_key` 需要密钥对象，用 `ssh_public_line(key, comment)` 与 `ssh_fingerprint(key)`）。**D28（ADR-0031）之后，生成函数默认产出真实格式、真实号段的值**（级别 C，可能与真实值重合，这是允许的），不再带 7e57、2099、TAC 00、MCC 001 一类测试标记；原来的标记形态保留为可选参数 `marked=True`（`app_package`、`wechat_appid`、`imei`、`qq_number`、`icp_number` 等）或 `_2099` / `_b` 后缀的函数（`cve_2099`、`id_card_b` 等），登记在 `ids.MARKED_SAMPLERS`，validate 照旧接受（B 级；十六进制类的 7e57 标记记 C 级）。

- **返回 `ids.Val`**：`str` 的子类，文本原样就是 planted 的 `value`；`.normalized` 是期望规范值（与文本相同时为 `None`），`.grade` 是函数声称的 `fictional_grade`。登记写法 `planted(类型, v, where, **v.kw())`（`kw()` 只含有值的 `normalized` 与 `fictional_grade`）；自测样例用 `_selftest/_nt.PV()` 缩写，手写的值（口令、域名、旧类型）用 `_nt.P()`。
- **可复现**：随机性只来自传入的 `random.Random`，同一种子结果相同。
- **取值规则**：名称一律虚构（虚构单位拼音加业务词）；可访问目标只用保留范围——主机只用保留域名（单位域名、`<平台标签>.example`）、文档地址段与私网段，自定义 scheme 只用虚构单位拼音加 app；号码类与标识类（含 `gh_` 原始 ID、`__UNI__` 应用标识、支付商户号、QQ 互联 AppID）按真实格式取值。每个函数的级别、以及默认值是真实格式而不是标记形态，都由 `newtypes_check` 用 validate 的检查器对 100 个种子独立核对。
- **复合值**：主机与端口分在两个单元格的 `service`、问题编号与描述分在两个单元格的 `reported_issue`，登记时用 `parts=[…]` 列出各段原文，`value` 写规范文本（`planted()` 与 validate 都逐段核对）。
- **规范值**：命名空间类（`wechat:wx…`、`android:com.lanchuan.mbank`、`aliyun:vpc:…`）、`service`（`<host>:<port>/<proto>`）、`web_path`（`<站点>#<路径>`，站点只在上下文里出现时写 `where` 说明）、`public_key`（SHA256 指纹）等规范值与原文不同的类型，规范值放在 `.normalized`，登记进 manifest 的 `normalized`。

| 类型（阶段） | 生成函数 | 级别 |
|---|---|---|
| `service`（M1） | `service(host, port, proto)`；`SERVICE_CATALOG` 给出端口对应的 nmap 服务名、产品与版本 | A |
| `web_path`（M1） | `web_path(site, path, port)`、`biz_path(rng, abbr)`（带虚构单位缩写前缀的业务接口）、`GENERIC_WEB_PATHS`（公开框架路径） | A |
| `mobile_app`、`mini_program`、`official_account`（M1） | `mobile_app_name`、`mini_program_name`、`official_account_name`：虚构单位简称加业务词 | N |
| `app_id`（M1） | `app_package`（C，`com.<单位拼音>.<应用>`，组织段是虚构单位；`marked=True` 为 B 的 `example.<拼音>.<应用>`）、`wechat_appid` / `wecom_corpid` / `feishu_app_id` / `apple_team_id` / `sdk_key`（C，真实格式；`marked=True` 嵌入 7e57）、`alipay_appid`（C，2014–2021 年份开头；`marked=True` 为 B 的 2099 开头）、`biz_id`（C，解码为纯数字；`marked=True` 为 B）、`gh_original_id` / `dcloud_appid` / `wxpay_mch` / `alipay_pid` / `unionpay_mch` / `qq_connect_appid`（C）；`app_secret`、`encoding_aes_key` 给 credential 用 | B / C |
| `filing_number`（M1） | `icp_number`（含 `kind="证"`）、`psb_number`（真实区划码，与省份一致）、`telecom_license`、`softcopyright_number`、`mlps_number`：真实格式（C）；`marked=True` 取 2099 年份 / 000000 区划 / 000 前导 / 0000 前导（B） | C / B |
| `public_key`（M1） | `ssh_public_line`、`ssh_fingerprint` | A |
| `social_account`（M1） | `qq_number`（C，不超过 4294967295；`marked=True` 为 B 的 11 位）、`wechat_id`（C，`wxid_` 加 13 位；`marked=True` 嵌入 7e57）、`social_handle`（N） | C / N / B |
| `network_zone`、`chat_group`（M2） | `network_zone`；`qq_group`、`wechat_room`、`dingtalk_chat`（C；`marked=True` 为 B 或嵌入 7e57）、`feishu_chat`（A）、`chat_group_name`（N） | A / C / N |
| `device_serial`、`remote_access_id`、`mobile_device_id`（M2） | `device_serial`、`gb28181_id`（真实区划码）、`remote_access_id`、`imei`（真实汇报机构标识）、`imsi`（MCC 460）、`iccid`（8986 开头）、`meid`（首字节 A0–FF）、`android_id`：真实格式（C），`marked=True` 取 TEST 段 / 000 前导 / TAC 00 / MCC 001 / 89999 / 首字节 00（B）；`asset_tag`、`terminal_id`（N）；`smbios_uuid`、`advertising_id`、`udid`（A） | A / B / C / N |
| `product`、`database`、`file_share`、`code_repo`（M2） | `product`（含 `purl`）、`database_name`、`file_share`、`code_repo` | A / N |
| `cloud_account`、`cloud_resource`、`object_bucket`（M2） | `aws_account`（C；`doc=True` 为 A 的官方示例号）、`aliyun_account`、`tencent_account`（C；`marked=True` 为 B）、`azure_subscription`（A，随机 GUID）；`aws_instance_id`（A）、`aliyun_resource_id`（C）、`aws_arn`；`bucket_name`（一律 `fictional-` 前缀，按名称处理）、`object_bucket` | A / B / C |
| `user_group`、`ad_domain`、`webhook`（M2） | `user_group`、`ad_dns_name`、`ad_netbios`、`webhook`（企业微信 / 钉钉 / 飞书，平台主机 `<平台标签>.example`，令牌是随机值；`marked=True` 嵌入 7e57） | A / N |
| `id_document`、`member_no`、`financial_account`（M2） | `passport_uto`（A）、`passport_cn` / `hkm_permit` / `tw_permit`（C）；`member_no`（社保号取 18 位号码、公积金账号 12 位、警号 6 位，C；`marked=True` 为 B 的 000 前导）；`bank_account`（C）、`iban_xx`（A）、`iban_real`（C）、`evm_address`（A）；旧类型的标记写法 `id_card_b`、`bank_card_b`、`uscc_b`（B） | A / B / C |
| `vulnerability`、`reported_issue`（M2） | `cve`、`cnvd`、`cnnvd`（C，真实格式；公开漏洞编号可以用真实值）、`cve_2099` / `cnvd_2099` / `cnnvd_2099`（B，标记形态）；`issue_id`、`reported_issue`（`<缩写>-VUL-<年份>-<序号>`，年份默认 2024，N；`year=2099` 为 B） | C / B / N |
| M3+：`asn`、`wifi`、`facility`、`file_path`、`container_image`、`file_hash`、`data_asset`、`k8s_cluster`、`vehicle_id`、`address`、`threat_entity` | `asn`（RFC 5398 文档号段，A）、`asn_public`（任意合法 ASN，C）、`ssid`、`facility`、`file_path`、`container_image`、`file_hash`（对虚构字符串求哈希）、`data_asset`、`k8s_cluster`、`plate_number` / `vin`（C；`marked=True` 取序号全零 / WMI 首字符 0，B）、`address`、`threat_actor` / `attack_tool` / `malware_family` | A / B / C / N |

## 4. 完整示例：生成一个 docx 并写入 manifest

```python
import random, pathlib
from fmtkit.ooxml import docx as D
from fmtkit import images
from fmtkit.manifest import Manifest, planted
from fmtkit.conventions import TEST_MARKER_LINE

rng = random.Random("finance-bank/运维/核心网络交接说明.docx")   # 一个文件一个种子
pwd = "Lc#Core%04d" % rng.randrange(10000)        # 批注里的交换机口令
psk = "PSK-Lc-" + "".join(rng.choice("ABCDEFGHJKMNPQRSTUVWXYZ23456789") for _ in range(8))
old = "Lc#Old2023"                                 # 删除修订里的旧口令
tpl = "https://templates.lanchuan-bank.example/corp/report.dotm"
unc = r"\\fs01.lanchuan-bank.example\share\运维\交接清单.xlsx"
topo = ["核心交换机 LCB-CORE-SW01 10.12.0.1", "汇聚交换机 LCB-AGG-SW02 10.12.0.2"]
png = images.render_text(topo, "png", size=16, marker=False)   # 图片里画的文字 = art.meta["ocr_lines"]

b = D.DocxBuilder(author="陈立")
b.title("核心网络运维交接说明")
b.heading("一、概述", 1)
b.paragraph(["本文档为", D.Run("内部资料", bold=True), "，请勿外传。", TEST_MARKER_LINE])
b.paragraph(["原值班口令", D.Del(old, author="林晓"), D.Ins("已作废", author="林晓"), "。"])
b.paragraph(["VPN 预共享密钥：", D.Run(psk, hidden=True)])
b.paragraph(["核心设备：", D.Comment("核心交换机", "管理口令 " + pwd, author="林晓")])
b.table([["区域", "设备", "管理地址"], ["数据中心 A", "核心交换机", "10.12.0.1"],
         ["", "汇聚交换机", "10.12.0.2"]], merges=[(1, 0, 2, 0)])
b.image(png.data, width_cm=8, descr="网络拓扑截图")
b.hyperlink("共享盘交接清单", "file:///" + unc)
b.properties(title="核心网络运维交接说明", author="陈立", last_modified_by="林晓",
             company="澜川商业银行股份有限公司")
b.attached_template(tpl)
art = b.build()

root = pathlib.Path("testdata/corpus/finance-bank")
m = Manifest("finance-bank", root=root)          # organization / generator 按 README 约定自动填好
m.add("运维/核心网络交接说明.docx", art, format="docx",
      scenario="网络组交接文档：批注留下交换机口令，隐藏文字里有 VPN 预共享密钥，删除修订里有旧口令",
      features=["comment", "revision", "hidden_text", "merged_cells", "doc_properties",
                "embedded_image_ocr", "external_template", "unc_path"],
      planted=[planted("credential", pwd, "批注（核心交换机）"),
               planted("credential", psk, "隐藏文字（第 4 段）"),
               planted("credential", old, "删除修订（第 3 段）"),
               planted("ip", "10.12.0.1", "表格第 2 行；拓扑图片（OCR）"),
               planted("url", tpl, "word/_rels/settings.xml.rels attachedTemplate"),
               planted("person", "林晓", "批注作者 / 修订作者 / lastModifiedBy")],
      risks=["plaintext_credential", "sensitive_hidden_content", "external_reference_honeytoken"],
      ocr_text=png.meta["ocr_lines"], check=True)   # 先用独立抽取器核对埋设值，不满足就抛错不写文件
m.gaps_from_matrix()        # 支持矩阵里"不支持"的格式自动写进 gaps
m.write()                   # testdata/corpus/finance-bank/manifest.json
```

生成的 `manifest.json`（节选）：

```json
{
  "industry": "finance-bank",
  "organization": {
    "full_name": "澜川商业银行股份有限公司",
    "short_name": "澜川银行",
    "english_name": "Lanchuan Commercial Bank Co., Ltd.",
    "uscc": "91440305L72FXTH62L"
  },
  "generator": "testdata/generators/finance-bank.py",
  "files": [
    {
      "path": "运维/核心网络交接说明.docx",
      "appendix_b": "Office 新格式",
      "format": "docx",
      "scenario": "网络组交接文档：批注留下交换机口令，隐藏文字里有 VPN 预共享密钥，删除修订里有旧口令",
      "features": [
        "comment",
        "revision",
        "hidden_text",
        "merged_cells",
        "doc_properties",
        "embedded_image_ocr",
        "external_template",
        "unc_path"
      ],
      "planted": [
        {
          "type": "credential",
          "value": "Lc#Core3366",
          "where": "批注（核心交换机）"
        },
        {
          "type": "credential",
          "value": "PSK-Lc-6QPE7HMD",
          "where": "隐藏文字（第 4 段）"
        },
        "…（共 6 条）"
      ],
      "risks": [
        "plaintext_credential",
        "sensitive_hidden_content",
        "external_reference_honeytoken"
      ],
      "ocr_text": [
        "核心交换机 LCB-CORE-SW01 10.12.0.1",
        "汇聚交换机 LCB-AGG-SW02 10.12.0.2"
      ]
    }
  ],
  "gaps": [
    {
      "format": "xlsb",
      "reason": "BIFF12 二进制工作簿：没有可用的写入器，自行实现后也无法用 Excel 验证"
    },
    "…（共 7 条）"
  ]
}
```

`python -m fmtkit.validate testdata/corpus/finance-bank --allow-incomplete` 结果：6 个埋设值全部核验，0 错误；其余是覆盖类警告（一个文件当然覆盖不了全部格式和风险）。

## 5. 校验、覆盖统计与自测

### 5.1 `python -m fmtkit.validate <行业目录> [--strict] [--allow-incomplete] [--allow-unlisted] [--skip-unavailable] [--no-generator-check] [--json] [--quiet]`

逐条列出问题，有错误（`--strict` 时含警告）就以非零退出码结束：

- **manifest**：顶层与每个文件的必填字段、未知字段；行业名与目录名一致；organization 与虚构单位表一致、信用代码校验位；generator 路径与文件存在；
  特征 / 风险 / 实体代码合法；路径存在、不越出目录、无重复；目录里未登记的文件；单文件与目录体积；scenario 不能是占位文字；gaps 结构与覆盖。
- **格式**：`format` 必须是矩阵代码、与扩展名一致、与嗅探出的真实格式一致（扩展名伪装须声明 `extension_mismatch`）；
  zip CRC、XML 良好格式、OOXML 内容类型与关系、ODF mimetype、PDF xref、CFB / msg / xls / doc 由独立读取器读回、图片文件头、JSON / plist / sqlite / MIME / tar 等完整解析；压缩包与邮件附件递归检查。
- **埋设值**：独立抽取器（`fmtkit/extract.py`，不复用写入器代码）抽出文本，NFC + 空白折叠后严格子串匹配；加密文件用候选口令解开后核验
  （ZipCrypto、PDF RC4 / AES、ECMA-376、KDBX、PKCS#12、JKS、PKCS#8 加密私钥、带口令的 OpenSSH 私钥）；图片对照 `ocr_text`。无法核验默认是错误。
  传统加密的 PEM（`Proc-Type: 4,ENCRYPTED` 加 `DEK-Info`）与 PuTTY ppk 目前只识别为"加密"，不会用口令解开，所以也不会因口令不对而报错（见第 8 节第 10 条）。
  抽取文本里还带几种还原形式，埋设时直接写原值即可：p12 / pfx 用口令解开私钥包后以 PEM 私钥块出现（`private_key` 写
  `-----BEGIN PRIVATE KEY-----`，与 `openssl pkcs12 -nodes` 输出的私钥相同）；
  **加密私钥**同理：`BEGIN ENCRYPTED PRIVATE KEY`（PKCS#8，PBES2 + PBKDF2 + AES-CBC，与 p12 的 pkcs8ShroudedKeyBag 同一条解密路径）用候选口令解开后，明文的
  `-----BEGIN PRIVATE KEY-----` 块进入抽取文本；cipher 不是 none 的 `BEGIN OPENSSH PRIVATE KEY`（bcrypt_pbkdf + aes256-ctr，另认 aes128 / aes192 的 ctr 与 cbc 变体）解开后，
  重新封成未加密的 OpenSSH 私钥块进入抽取文本（与 `ssh-keygen -p -N ""` 的结果等价，ssh-keygen 能直接读）；口令是否正确按与 ssh 相同的方式判断（两个 checkint 相等）。
  **口令解不开时**（没有候选口令、口令都不对、算法不支持——如 PBES2 + scrypt、`chacha20-poly1305@openssh.com`）文件记入 `encrypted_parts`，validate 报"加密内容无法解开"（类别 `password`），
  不再静默通过；同一文件里有多把加密私钥时每一把都要能解开。加密私钥的口令照例作为 `credential` 埋设在另一个文件里。
  **试口令的顺序与耗时**：登记候选口令的埋设项的 `where` / `note` 里提到该文件（路径或文件名，惯用写法"用于打开 keys/id_rsa_vendor_enc"）的口令先试，其余按 manifest 顺序；
  PKCS#8 每试一个口令只要几毫秒，但**每试一个 OpenSSH 口令要做一次纯 Python 的 bcrypt_pbkdf（16 轮约半分钟，结果缓存在 `.fmtkit-cache/`，之后重复校验是瞬时的）**。
  所以加密 OpenSSH 私钥的口令一定要在 `note` 里写明"用于打开 <路径>"；口令根本不在 manifest 里时，validate 要把全部候选口令试完才会报错（语料有一两百个 credential 时需要几十分钟到一小时以上）。`.reg` 字符串值去掉 `\\`、`\"` 转义
  （UNC 写 `\\fs01.example\share`，不写双份）；`.properties` 按 `Properties.load` 反转义；JSON 字符串里 `\n` 转义的 PEM 还原成多行。
- **特征与风险**：`features.py` 检测声明的结构特征是否真的存在（批注、修订、隐藏、合并单元格、宏、外部模板、UNC 路径、嵌套压缩……），
  文件里明显存在却未声明的特征报警告；风险与埋设值类型要相互印证（如共享口令必须声明 `password_reuse`，`weak_password` 的值要真的弱）。
- **测试标记与虚构数据**：每个非图片文件都要有标记；正文里的域名与地址只能是保留值；证件号校验位；AWS 密钥只能是官方示例值；正文里出现真实应用的深链 scheme 报警告。号码类取值按真实格式与真实号段生成，可能与真实号码重合，这是允许的（D28）。
- **实体类型检查（登记表、默认拒绝）**：`validate.ENTITY_CHECKS` 为 `ALL_ENTITY_TYPES` 的 62 个类型各登记一个检查函数，模块加载与每次 validate 开始时核对登记表与类型清单完全一致，不一致直接报内部错误（`RuntimeError`）；`planted[].type` 不在清单里、或清单里的类型没有检查器，都按错误处理，不会落到"放行"。旧的 22 个核心类型保留原有检查（ip、cidr、domain、url、email、id_card、bank_card、uscc、phone、mac、access_key、host），原来没有检查的类型登记为显式的"无额外检查"（`validate.NO_EXTRA_CHECK_TYPES`：credential、connection_string、password_hash、business_system、person、department），旧语料的结果不变。40 个新类型各有取值检查（依据 ontology.md 2.5，D28）：**可访问目标**的主机部分只能是保留域名、文档地址段或私网地址（service、web_path、url、webhook、file_share、code_repo、container_image 等），真实应用深链 scheme 一律拒绝；**号码类与标识类只核对格式有效性**（长度、字符集、校验位、日期与年份的合理范围、号段格式），不要求标记段：应用包名按反向域名（组织段不得是 `conventions.REAL_PACKAGE_ORGS` 里的已知真实品牌）、`wx` / `ww` / `gh_` / `cli_` / Team ID / 支付宝 AppID / 商户号 / `__UNI__` 按真实格式、备案号带省份简称与 2005 年以来的年份、公安备案号的区划码真实且与省份一致、漏洞编号取真实 CVE / CNVD / CNNVD（年份 1999–2026，也接受 MS、RHSA、USN、GHSA 一类公开公告号）、IMEI / ICCID 过 Luhn（MEID 可带十六进制 Luhn 校验位）且 IMSI 的 MCC 是真实国家码（2xx–7xx）、QQ 号 5–11 位、IBAN 的国家码与长度对应并通过 mod-97、车牌带真实省份简称、VIN 的校验位与年份码有效、ASN 取任意合法号（文档段与私有段记 A）；**已带标记的值格式同样有效，照旧通过**（2099 年份、00 前导、`7e57`、TAC 00、MCC 001、000 前导、99 区划段、`example.<拼音>.<应用>` 包名等）；**名称类**（mobile_app、mini_program、official_account、wifi、群名、organization 等）不得含内置真实名黑名单中的名称，且（除 organization、host 等旧类型外）须带虚构单位的拼音或简称（品牌词登记在 `conventions.INDUSTRY_BRAND_WORDS`）；object_bucket 的桶名按名称处理（带虚构单位拼音或 `fictional-` 前缀）。
- **fictional_grade 来源分级**：每个检查同时算出级别 A / B / C / N（含义见 testdata/README.md 第 4 条与 ontology.md 2.5：A 标准或规范保留的值、官方示例值、现场生成的值；B 结构上无法核发的值；C 按真实格式与真实号段生成、可能与真实值重合；N 虚构名称），**只作记录，不设门槛，C 级值不产生警告**；manifest 里声明的 `fictional_grade` 必须与之一致，不一致是错误（类别 `fictional_grade`）。旧语料的 id_card、phone、bank_card、uscc 与全局管理的 MAC 记 C（D28 决定不收紧，也不重新生成）。`--json` 输出的 `fictional_grades` 给出按级别的计数。
- **planted 新字段**：`attributes`（字符串 / 数字 / 布尔值的对象）、`fictional_grade`（A / B / C / N）、`normalized`（非空字符串，给出时检查规范值）、`parts`（非空字符串数组，逐段核对都在文件文本里）；类型不对报 `manifest_field`，级别不在 A / B / C / N 报 `code`，分段找不到报 `planted_missing`。
- **URL 深链**：`url` 类埋设值的 scheme 先过名单——真实应用 scheme（weixin、wechat、alipays、alipay、mqq、mqqapi、mqqwpa、sinaweibo、weibo、dingtalk、feishu、lark、snssdk…、taobao、tbopen、openapp.jdmobile、imeituan、baiduboxapp、kwai、xhsdiscover、bilibili、douyin 等，见 `conventions.REAL_APP_SCHEMES`）一律拒绝；标准协议（http、https、ftp、ssh、git、rtsp、rtmp、ldap、smb、nfs、jdbc、mysql、redis、ws、opc.tcp、s3、mailto、tel 等，见 `STANDARD_URL_SCHEMES`）不受限制，主机部分仍须是保留域名或允许的地址（jdbc 的嵌套主机同样核对）；其余自定义 scheme 只能是虚构单位拼音加 app（`lanchuanapp://`、`pengyuapp://`，拼音由 `conventions.unit_pinyins()` 从虚构单位表派生，N 级）。

### 5.2 `python -m fmtkit.coverage <corpus 目录>`

输出：行业汇总（文件数、埋设值、gaps、体积）；行业 × 附录 B 格式矩阵；风险代码矩阵；ir.md 结构触发表；
"支持但未覆盖"与"不支持"的条目清单。

**行业画像覆盖检查** `python -m fmtkit.coverage <corpus 目录或行业目录> --profile [--markdown | --json | --csv] [--all] [--min-core N] [--min-m1 N] [--min-m2 N] [--min-distinct N] [--out 文件]`：
按 `conventions.PROFILE_ENTITY_TYPES`（行业画像应覆盖的新类型）与 `conventions.ENTITY_PHASE`（类型落地阶段）核对每个行业 manifest 里 `planted` 的实体类型个数，输出缺口表。
这是"新实体类型补齐"的验收命令，与 validate 互补：validate 只检查已埋设的值是否合规，不据画像报错。

- **下限**：22 个核心类型每类 ≥ 3（与 `generators/README.md` 第 2 节一致）；画像内 M1 新类型每类 ≥ 3；画像内 M2 新类型每类 ≥ 1；M3+ 类型不要求；画像外的新类型不要求、不设上限。计数按 manifest 的 `planted` 条目个数（与 `_lib/quota.py` 的核心类型检查同一口径）。
- **行业**取 manifest 的 `industry`（缺省取目录名）；行业名不在 `PROFILE_ENTITY_TYPES` 里（如临时拼出的 manifest）时只检查核心类型，并在报告里注明。传入含多个行业子目录的 corpus 目录时逐行业检查，也可以只传一个行业目录。
- **输出**：行业汇总（文件数、埋设值、画像新类型数、核心 / M1 / M2 缺口的类型个数、还需埋设的值个数、结果）；每个行业的缺口明细（类型、组、下限、现有个数、涉及文件数、不同值个数、还需个数）；`--all` 列出全部应覆盖类型与状态，`--markdown` / `--json` / `--csv` 换格式；画像外已埋设的新类型与"埋设值全是同一个值"的类型另有提示。
- **退出码**：0 全部达标；1 有缺口；2 目录不存在、没有行业目录，或只有 manifest 读不出来而没有缺口。
- **不同值**：默认只数个数；`--min-distinct 2` 起，下限不小于该值的类型还要求至少这么多个**不同的值**（同一个值重复登记不算覆盖）。
- `--min-core` / `--min-m1` / `--min-m2` 调整下限（调试用，交付验收用默认值）。
- 单元测试是 `python -m fmtkit._selftest.coverage_check`（见 5.4）。对 `python -m fmtkit.selftest` 的自测语料（行业名 finance-bank）运行 `--profile`：画像里的 21 个新类型全部达标（自测样例是行业语料的模板），只缺核心类型 `password_hash`（自测没有口令哈希场景，见 5.6），并提示 `mobile_app` 的埋设值全是同一个值（自测只有一个 App）。

### 5.3 `python -m fmtkit.selftest [--out DIR] [--only 模块,...] [--no-determinism]`

每个模块为每种已支持格式至少生成一个样本（行业目录固定为 `corpus/finance-bank`），写 manifest，跑 `validate --strict`，
再用同一种子生成一次逐文件比较 sha256。默认输出目录：Windows 上为任务指定的 `...\scratchpad\fmtkit-selftest\`（父目录存在时），否则临时目录下的 `fmtkit-selftest`。

自测模块分两类。一类是格式模块（archive、cfb、crypto、docx、images、kdbx、mail、other、pdf、pptx、textfmt、xlsx、devfiles），每种已支持格式至少一个样本；
另一类是**新实体类型的场景样例**（贴近安服一线资料，背景同为虚构单位澜川商业银行，主机只用保留域名、文档地址段与私网段），每个新类型按阶段在自测语料里埋设：M1 新类型至少 3 个，M2 至少 1 个，M3+ 尽量覆盖（`newtypes_check` 逐类型核对，`python -m fmtkit.coverage --json` 的 `planted_types` 给出每类型的埋设数，见 5.6）：

| 模块 | 样例文件（语料内路径） | 主要新类型 |
|---|---|---|
| `surface` | `scan/nmap_dmz_20240520.txt`、`scan/masscan_exposure_20240520.log`、`scan/fscan_internal_20240520.txt`、`scan/dirsearch_oa_20240520.txt`、`scan/openapi_mbank_gateway.json`、`exposure/互联网暴露面清单_2024Q2.xlsx` | service（主机与端口分在不同位置，用 parts）、web_path（站点只在抬头 / servers 里，规范值 `<站点>#<路径>`）、product、asn、certificate、filing_number、file_share |
| `mobileapp` | `mobile/android/AndroidManifest.xml`、`mobile/android/build.gradle.kts`、`mobile/android/keystore.properties`、`mobile/ios/Info.plist`、`mobile/mp/wechat/{project.config,app,ext}.json`、`mobile/公众号运营交接文档.docx` | app_id（包名、wx / ww AppID、Team ID、SDK 标识、支付宝 AppID，真实格式）、mobile_app、mini_program、official_account、social_account、chat_group、filing_number、自有深链 url |
| `cloudops` | `cloud/kubeconfig`、`cloud/prod-infra.tfstate`、`cloud/docker-compose.yaml`、`cloud/alert-bridge.yaml`、`ops/ssh/authorized_keys`、`logs/bastion-sshd.log` | k8s_cluster、certificate、cloud_account、cloud_resource、object_bucket、access_key、webhook、chat_group、container_image、public_key |
| `assess` | `assess/渗透测试报告_核心业务系统_V1.0.docx`、`assess/等保整改清单_2024.xlsx` | reported_issue（编号与描述分列，用 parts）、vulnerability、network_zone、business_system、filing_number（mlps 与软著）、file_hash、file_path、threat_entity、wifi、ad_domain、user_group、data_asset、facility |
| `assets` | `assets/设备资产台账_网点终端.xlsx`、`assets/员工信息登记表_2024.xlsx`、`assets/对公客户开户信息_2024Q2.xlsx` | device_serial、remote_access_id、mobile_device_id、member_no、id_document、social_account、address、vehicle_id、financial_account、bank_card、id_card / uscc / bank_card（真实格式的 C 级为主，每隔几行保留 B 级的标记写法） |
| `negative` | `negative/ci_build_20240520.log`、`negative/PaymentService.java`、`negative/运维周报_第20周.md` | 误报反例（`risks` 为空）：Java 包名与 import、logger 名、版本号、12:30 一类时间与比值、git 提交号、UUID、15 位 Luhn 数字、形似域名的文件名、`/etc/passwd`，不埋设 app_id、service、web_path、file_hash 等类型 |

这些样例的 manifest 条目在适用处写了 `normalized`、`attributes`（`credential_kind`、`id_kind`、`platform`、`url_kind` 等）与 `fictional_grade`；`parts` 用于复合值。号码类与标识类按生成器的默认写法（真实格式，C 级），`assets` 里每隔几行保留一个 B 级的标记写法（身份证区划段 99、统一社会信用代码区划段 000000、银行卡 MII 0），验证带标记的值仍被接受。

### 5.4 模块深度检查 `python -m fmtkit._selftest.<名称>_check`

`docx`、`xlsx`、`pptx`、`pdf`、`images`、`mail`、`archive`、`other`、`crypto`、`cfb`、`textfmt`、`validate`、`entity`、`newtypes`、`coverage`。
各自核对结构细节（批注锚点、隐藏标志、加密参数、证书链、口令哈希等），有 LibreOffice、poppler、openssl、ssh-keygen 时自动交叉验证，没有就跳过那部分。
`validate_check` 构造几十个故意出错的目录，确认 validate 每一类问题都能报出（含 planted 新字段、新类型的取值检查、默认拒绝、登记表与类型清单不一致报内部错误、正文真实深链警告），并把每个埋设值逐个改掉做变异测试；其中加密私钥（A1）有正面样本两个（PKCS#8 `ENCRYPTED PRIVATE KEY`、bcrypt 1 轮的 OpenSSH 私钥，口令写在口令通知里）与负面用例四个（两种格式各"无口令""口令错误"，必须报 `password` 类错误）。
`crypto_check` 除 openssl / ssh-keygen 交叉验证外，有一节"extract：加密私钥的口令处理"，对 PKCS#8 与 OpenSSH 私钥各做正确口令 / 错误口令 / 无口令三种情况：正确口令要求 `decrypted=True`、`encrypted_parts` 为空，
还原出的明文块与未加密的同一私钥一致（PKCS#8 逐字相同；OpenSSH 由文件内独立的 openssh-key-v1 解析器读出，类型、公私钥、注释都相同，checkint 与填充合规）；错误口令与无口令要求 `decrypted=False`、文件记入 `encrypted_parts`；
还有"同一文件两把加密私钥只有一把口令对"要求整体不算解开。这一节不依赖 openssl。
`entity_check` 对 62 个实体类型逐一给出至少 2 个应通过的值（含真实格式的 C 级值、官方示例值与仍带标记的 B 级值，并核对算出的级别）与至少 1 个应拒绝的值（格式无效、校验位错、年份与区划越界、非保留主机、真实应用深链、真实品牌名；登记为"无额外检查"的 6 个类型说明为何没有反例），另核对 URL 深链与保留后缀、`ENTITY_PHASE` / `PROFILE_ENTITY_TYPES` 自洽，以及仓库 `schemas/ontology.entity.v1.schema.json` 里 `EntityType` 的取值集合与 `ALL_ENTITY_TYPES` 一致（文件不存在时跳过，供压缩包中单独使用）。
`newtypes_check [-v] [--out DIR] [--no-samples]` 检查新实体类型的生成器与六个新样例模块（见 5.3）：
- **生成器**：`ids.SAMPLERS` 覆盖全部 40 个新类型；`ids.MARKED_SAMPLERS` 登记标记形态。每个默认与标记的生成函数用 100 个种子各生成两次，值通过 `validate.check_entity`、算出的级别与函数声称的 `grade` 一致（默认写法不产生 B 级）、两次结果相同、没有真实应用深链；`DEFAULT_FORMS` 逐项断言默认值是真实格式而不是标记形态（IMEI 的 TAC 不是 00、IMSI 的 MCC 是 460、备案与漏洞编号的年份不是 2099、远程控制码不以 000 开头、包名是 `com.<拼音>.<应用>` 等）；公钥行与指纹用 20 个种子的 Ed25519 与 ECDSA 密钥核对；`id_card_b`、`bank_card_b`、`uscc_b` 一律为 B 级，旧类型的默认写法（`id_card`、`bank_card`、`uscc`、`mobile`）一律为 C 级。
- **样例**：六个模块生成到临时目录后 validate 无错误、无 coverage 之外的警告；每个 M1 新类型至少埋设 3 个、每个 M2 与 M3+ 新类型至少 1 个；每条新类型埋设都声明了 `fictional_grade`，其中真实格式（C 级）的埋设不少于 30 条、标记写法（B 级）至少 1 条；`service` 的埋设都带 `parts`；反例文件 `risks` 为空且不埋设 `service`、`web_path`、`app_id`、`file_hash` 等易误报类型；正文里的每个 `http(s)://`、`ws(s)://`、`ftp://` 主机都是保留域名、文档与私网地址（OOXML 与 Android 的命名空间 URI 除外），没有真实应用深链（`validate._URL_RE` 只扫描 jdbc，所以这一项在这里独立核对）；两次独立生成的全部文件与 manifest 逐字节相同。
- `-v` 逐类型打印第一个种子生成的样值与埋设数量。

`coverage_check [-v] [--no-samples]` 检查行业画像覆盖检查（`fmtkit.coverage --profile`，见 5.2）：12 个行业画像的应覆盖类型与下限（先 22 个核心类型，再是画像内新类型，M1 在前）与 `PROFILE_ENTITY_TYPES` / `ENTITY_PHASE` 一致；用合成的 manifest 逐条验证核心与 M1 类型 2 个报缺口、3 个通过，M2 类型 0 个报缺口、1 个通过，M3+ 与画像外的类型不要求，同一个值重复埋设默认只提示、`--min-distinct 2` 时不算覆盖，没有画像的行业只查核心类型，manifest 读不出来时退出码 2；命令行的退出码（达标 0、有缺口 1、目录问题 2）与 `--markdown` / `--json` / `--csv` / `--all` / `--out` / `--min-*` 的输出；最后用六个新样例模块生成的语料验证 finance-bank 画像里的新类型全部达标（`--no-samples` 跳过这一项）。
本机没有的命令行工具（GNU tar、Info-ZIP unzip、LibreOffice 等）记为 SKIP，不算失败。

### 5.5 本机工具交叉验证 `python -m fmtkit._selftest.windows_check <行业目录> [--only 名称,...] [--skip 名称,...] [-v]`

用系统自带组件和常见工具读取语料，找不到工具的检查记为跳过：

| 检查 | 工具 | 内容 |
|---|---|---|
| `7z` | 7-Zip | `7z t` 测试 zip / 7z / rar / tar / tgz / gz / bz2 / xz，加密包按候选口令逐个尝试 |
| `tar` | Windows 自带 tar.exe（bsdtar） | 解包 zip / 7z / rar / tar 系列；本机 bsdtar 不带 liblzma、ANSI 代码页转不了中文成员名时记为跳过 |
| `openssl` | openssl | 私钥（含加密）、证书、p12 / pfx、证书链 |
| `sshkeygen` | ssh-keygen | OpenSSH 私钥（含加密）、公钥、authorized_keys、known_hosts（哈希条目用 note 里"明文为 <主机>"或 manifest 中的主机名查找） |
| `certutil` | certutil | Windows CryptoAPI 读证书与 p12 / pfx |
| `opc` | .NET System.IO.Packaging | 打开 OOXML / vsdx，核对包内关系指向的部件都存在 |
| `gdi` | System.Drawing（GDI+） | 解码 png / jpg / bmp / gif / tif，核对真实格式与登记一致 |
| `edge` | Edge 无头模式 | 用 Chromium 内置的 libwebp 解码 webp，采样像素确认不是空白图 |
| `pdf` | Windows.Data.Pdf | 打开 PDF（加密 PDF 按候选口令）、取页数并渲染第 1 页 |
| `jet` | 32 位 Jet OLEDB 4.0 | 从 BOUNDSHEET 读出全部工作表（含隐藏、深度隐藏）逐个查询，统计埋设值出现在单元格里的个数 |
| `richedit` | .NET RichTextBox | 读 rtf 正文，统计埋设值出现在正文里的个数 |

候选口令是 manifest 中全部 `credential` 埋设值，`note` / `where` 提到该文件的排在前面（`fmtkit.validate` 现在用同样的顺序试口令，见 5.1）；某个工具试出的口令，其他工具直接复用。有失败时退出码为 1。

`sshkeygen` 一类在 Windows 上先把复制出来的私钥 ACL 收紧为只授当前用户（`os.chmod` 之后运行 `icacls <文件> /inheritance:r /grant:r <当前用户名>:F`，用户名取自 `getpass.getuser()`）：
Python 3.12 起 `tempfile.TemporaryDirectory()` 以 0o700 建目录，Windows 上得到的 ACL 带 OWNER RIGHTS 等条目，Win32-OpenSSH 的 `ssh-keygen` 会以 "bad permissions" 拒绝，
旧版这一类在 Python ≥ 3.12 的 Windows 上必然失败（交回报告 A7）。其他平台不受影响。

`python -m fmtkit._selftest.winpath_check <行业目录>` 检查文件名与压缩包成员名（zip、tar、tgz、7z、rar，含嵌套 zip）在 Windows 上是否合法：
不含 `< > : " \ | ? *`、不以空格或点结尾、不用 CON / NUL / COM1 等保留名、同目录不只差大小写、相对路径不超过 120 个字符。在 Linux 上生成语料时必做。

### 5.6 自测语料的新类型埋设统计

`python -m fmtkit.coverage <corpus 目录> --json` 的 `industries[].planted_types` 给出每个实体类型的埋设数。`python -m fmtkit.selftest` 的自测语料（196 个文件、889 个埋设值）里，40 个新类型的埋设数（个数 / 文件数）如下，全部满足各阶段的下限；`newtypes_check` 每次运行都核对这些下限：

| 阶段 | 下限 | 埋设数（个 / 文件数） |
|---|---|---|
| M1（9 个） | 每类 ≥ 3 | `service` 32 / 7、`web_path` 23 / 6、`mobile_app` 4 / 4、`mini_program` 4 / 3、`official_account` 5 / 2、`app_id` 25 / 8、`public_key` 6 / 2、`social_account` 14 / 2、`filing_number` 12 / 3 |
| M2（20 个） | 每类 ≥ 1 | `network_zone` 5 / 2、`chat_group` 7 / 2、`device_serial` 27 / 1、`remote_access_id` 5 / 1、`mobile_device_id` 4 / 1、`product` 23 / 5、`database` 3 / 3、`file_share` 2 / 2、`code_repo` 1 / 1、`cloud_account` 2 / 1、`cloud_resource` 6 / 1、`object_bucket` 2 / 1、`user_group` 2 / 2、`ad_domain` 1 / 1、`webhook` 4 / 2、`id_document` 4 / 1、`member_no` 12 / 2、`financial_account` 8 / 1、`vulnerability` 2 / 1、`reported_issue` 13 / 2 |
| M3+（11 个） | 尽量覆盖（当前要求 ≥ 1） | `asn` 9 / 1、`wifi` 2 / 1、`facility` 10 / 2、`file_path` 1 / 1、`container_image` 2 / 1、`file_hash` 1 / 1、`data_asset` 5 / 1、`k8s_cluster` 1 / 1、`vehicle_id` 5 / 1、`address` 4 / 1、`threat_entity` 2 / 1 |

原有 22 个核心类型在自测语料里也都有埋设（`password_hash` 除外：自测样例没有口令哈希场景，行业语料各自覆盖）。

## 6. 格式支持矩阵（对照附录 B）

共 106 项：支持 90，部分支持 10，不支持 6。"部分支持"的限制写在说明列；"不支持"的条目由 `gaps_from_matrix()` 写进 gaps。

| 附录 B 类别 | 格式 | format 代码 | 状态 | API | 说明 |
|---|---|---|---|---|---|
| 纯文本与日志 | txt | `txt` | 支持 | textfmt.write_text | 编码 utf-8 / utf-8-sig / gbk / gb18030 / utf-16（带 BOM）/ big5 等，可选 CRLF |
| 纯文本与日志 | log | `log` | 支持 | textfmt.write_log | 按模板拼装日志行，时间戳由调用方给出 |
| 纯文本与日志 | md | `md` | 支持 | textfmt.write_md | 标题、段落、列表、表格、代码块 |
| 纯文本与日志 | rst | `rst` | 支持 | textfmt.write_text / textfmt.write_source | 标记写在 `..` 注释行 |
| 纯文本与日志 | adoc | `adoc` | 支持 | textfmt.write_text / textfmt.write_source | 标记写在 `//` 注释行 |
| 纯文本与日志 | 无扩展名文本 | `noext` | 支持 | textfmt.write_text / textfmt.write_source | 保存时不带扩展名，如 README、hosts、Dockerfile |
| 源代码与脚本 | java | `java` | 支持 | textfmt.write_source |  |
| 源代码与脚本 | py | `py` | 支持 | textfmt.write_source |  |
| 源代码与脚本 | js / ts | `js` / `ts` | 支持 | textfmt.write_source |  |
| 源代码与脚本 | go | `go` | 支持 | textfmt.write_source |  |
| 源代码与脚本 | c / cpp / h | `c` / `cpp` / `h` | 支持 | textfmt.write_source |  |
| 源代码与脚本 | cs | `cs` | 支持 | textfmt.write_source |  |
| 源代码与脚本 | php | `php` | 支持 | textfmt.write_source |  |
| 源代码与脚本 | rb | `rb` | 支持 | textfmt.write_source |  |
| 源代码与脚本 | rs | `rs` | 支持 | textfmt.write_source |  |
| 源代码与脚本 | kt | `kt` | 支持 | textfmt.write_source |  |
| 源代码与脚本 | vue / jsx / tsx | `vue` / `jsx` / `tsx` | 支持 | textfmt.write_source |  |
| 源代码与脚本 | sql | `sql` | 支持 | textfmt.write_sql | 建表 + INSERT，可选方言 |
| 源代码与脚本 | sh | `sh` | 支持 | textfmt.write_source | LF 换行 |
| 源代码与脚本 | ps1 | `ps1` | 支持 | textfmt.write_source | 建议 utf-8-sig + CRLF |
| 源代码与脚本 | bat / cmd | `bat` / `cmd` | 支持 | textfmt.write_source | 建议 gbk + CRLF |
| 源代码与脚本 | vbs | `vbs` | 支持 | textfmt.write_source | 建议 gbk + CRLF |
| 结构化配置 | json | `json` | 支持 | textfmt.write_json / write_jsonl |  |
| 结构化配置 | yaml / yml | `yaml` | 支持 | textfmt.write_yaml | 自带块风格发射器；kubeconfig 也用它 |
| 结构化配置 | toml | `toml` | 支持 | textfmt.write_toml | validate 用 tomllib 解析 |
| 结构化配置 | xml | `xml` | 支持 | textfmt.write_xml |  |
| 结构化配置 | ini / cfg / conf | `ini` / `cfg` / `conf` | 支持 | textfmt.write_ini / write_conf |  |
| 结构化配置 | properties | `properties` | 支持 | textfmt.write_properties | 可选 \uXXXX 转义 |
| 结构化配置 | .env | `env` | 支持 | textfmt.write_env |  |
| 结构化配置 | plist | `plist` | 支持 | opsfmt.write_plist | XML 与 bplist00 两种 |
| 表格文本 | csv | `csv` | 支持 | textfmt.write_csv | 可选 GBK（模拟 Excel 导出） |
| 表格文本 | tsv | `tsv` | 支持 | textfmt.write_tsv |  |
| Office 新格式 | docx | `docx` | 支持 | ooxml.docx.DocxBuilder | 段落 / 表格（gridSpan、vMerge）/ 批注 / 修订 / 隐藏文字 / 页眉页脚 / 内嵌图片 / UNC 超链接 / 远程模板 / 外链图片 / core、app、custom 属性；可选 ECMA-376 Agile 加密（ooxml_encrypt） |
| Office 新格式 | docm | `docm` | 支持 | DocxBuilder.build(macro=True) | vbaProject.bin 为真实 CFB（MS-OVBA 压缩的模块源码） |
| Office 新格式 | xlsx | `xlsx` | 支持 | ooxml.xlsx.XlsxBuilder | 多表（hidden / veryHidden）、共享字符串、公式缓存值、合并单元格、隐藏行列、批注 + VML、定义名称、大表 |
| Office 新格式 | xlsm | `xlsm` | 支持 | XlsxBuilder.build(macro=True) |  |
| Office 新格式 | xlsb | `xlsb` | 不支持 | — | BIFF12 二进制工作簿：没有可用的写入器，自行实现后也无法用 Excel 验证 |
| Office 新格式 | pptx | `pptx` | 支持 | ooxml.pptx.PptxBuilder | 文本框、项目符号、表格、图片、演讲者备注、隐藏幻灯片 |
| Office 新格式 | pptm | `pptm` | 支持 | PptxBuilder.build(macro=True) |  |
| Office 老格式与 WPS | doc | `doc` | 部分支持 | worddoc.word_doc | 最小 Word 97 文件（FIB、片段表、STSH、段落 / 字符属性、文档摘要属性）；只有纯文本段落，无表格 / 批注 / 修订；已用 LibreOffice 打开，未用 Word / WPS 实测 |
| Office 老格式与 WPS | xls | `xls` | 支持 | xls.xls_workbook | BIFF8 Workbook 流（CFB）：SST、数字、日期、合并单元格、隐藏表 / 行 / 列；不支持批注与公式 |
| Office 老格式与 WPS | ppt | `ppt` | 不支持 | — | PowerPoint 97 二进制记录树无生成工具，自行实现无法用 PowerPoint 验证 |
| Office 老格式与 WPS | wps | `wps` | 不支持 | — | WPS 文字二进制格式没有公开规范，也没有 WPS 可供验证 |
| Office 老格式与 WPS | et | `et` | 支持 | xls.et_workbook | 结构与 xls 相同（BIFF8 + CFB），扩展名 .et |
| Office 老格式与 WPS | dps | `dps` | 不支持 | — | WPS 演示二进制格式与 ppt 同构，同样无法生成 |
| PDF | pdf | `pdf` | 支持 | pdf.PdfBuilder | 多页；中文 Type0 / STSong-Light / UniGB-UCS2-H + ToUnicode；表格；文档信息；URI / Launch 动作；纯图片页；可选 RC4-128 / AES-128 加密 |
| 图片 | png | `png` | 支持 | images.* | Windows 上 PowerShell + System.Drawing 渲染；其他平台纯 Python 回退（中文画成占位方块，只适合结构自测） |
| 图片 | jpg / jpeg | `jpg` | 支持 | images.*(fmt='jpg') |  |
| 图片 | bmp | `bmp` | 支持 | images.*(fmt='bmp') | 24 位 BMP 体积大，注意 2 MB 上限 |
| 图片 | gif | `gif` | 支持 | images.*(fmt='gif') |  |
| 图片 | tif / tiff | `tif` | 支持 | images.*(fmt='tif') |  |
| 图片 | webp | `webp` | 部分支持 | images.*(fmt='webp') | 纯 Python VP8L 无损编码（不做有损 VP8）；Windows 上经 Edge 158（Chromium 内置 libwebp）解码实测；没装 WebP 扩展的 Windows（如 Windows 10 N）用 GDI+ / WIC 打不开 |
| 网页 | html / htm | `html` | 支持 | mail.html_page | 外链图片 / 脚本（蜜标）、隐藏元素、HTML 注释 |
| 网页 | mht / mhtml | `mht` | 支持 | mail.mht / mail.mhtml | multipart/related，HTML + 图片 |
| 邮件 | eml | `eml` | 支持 | mail.eml | RFC 2047 / 2231 编码头与文件名、HTML 正文、附件、内嵌图片、转发嵌套 |
| 邮件 | msg | `msg` | 支持 | msg.msg_file | MS-OXMSG：属性流、收件人、附件、RTF 压缩正文；未用 Outlook 实测 |
| 压缩包 | zip | `zip` | 支持 | archive.zip_archive / gbk_zip / encrypted_zip / nested_zip | 固定时间；嵌套；GBK 文件名；ZipCrypto 加密 |
| 压缩包 | 7z | `7z` | 部分支持 | archive.seven_zip_py / archive.seven_zip | seven_zip_py：纯 Python 写入（单个 solid 文件夹，LZMA2 或 Copy，CRC、时间、属性齐全，确定性）；seven_zip：调用 bsdtar（Windows 为 C:\Windows\System32\tar.exe）。不支持加密 7z。Windows 上经 7-Zip 26.06 测试通过（LZMA2 / Copy / Deflate、中文成员名）；Windows 自带 tar.exe 只带 zlib，解不了 LZMA / LZMA2 的 7z |
| 压缩包 | rar | `rar` | 部分支持 | archive.rar_store | 纯 Python RAR 5.0，只用存储方式（不压缩、不加密、非固实、单卷；RAR 压缩算法不公开）；extract.rar5_store_members 独立读取并核对 CRC；Windows 上经 7-Zip 26.06 测试通过 |
| 压缩包 | tar | `tar` | 支持 | archive.tar_archive |  |
| 压缩包 | gz / tgz | `gz` / `tgz` | 支持 | archive.gzip_file / tar_gz |  |
| 压缩包 | bz2 | `bz2` | 支持 | archive.bz2_file |  |
| 压缩包 | xz | `xz` | 支持 | archive.xz_file |  |
| 密钥与证书 | 私钥 PEM | `key_pem` | 支持 | pki.private_key | RSA / EC；PKCS#1、SEC1、PKCS#8；可选口令加密（传统 DEK-Info 或 PKCS#8 PBES2）；已用 openssl 交叉验证 |
| 密钥与证书 | 私钥 OpenSSH | `key_openssh` | 支持 | sshkeys.openssh_private_key | ed25519 / rsa / ecdsa；可选口令（bcrypt_pbkdf + aes256-ctr）；云端没有 ssh-keygen，未交叉验证 |
| 密钥与证书 | 私钥 PuTTY ppk | `ppk` | 部分支持 | sshkeys.putty_ppk | PPK v3，可选 Argon2id 口令加密；未用 PuTTYgen 实测 |
| 密钥与证书 | 证书 crt | `crt` | 支持 | pki.certificate / cert_chain_pem |  |
| 密钥与证书 | 证书 cer | `cer` | 支持 | pki.convert_certificate | PEM 或 DER |
| 密钥与证书 | 证书 pem | `pem` | 支持 | pki.cert_chain_pem |  |
| 密钥与证书 | 证书 der | `der` | 支持 | pki.convert_certificate |  |
| 密钥与证书 | 密钥库 p12 | `p12` | 支持 | pki.pkcs12 | PBES2 / PBKDF2 + AES-256-CBC，HMAC-SHA256；已用 openssl 验证 |
| 密钥与证书 | 密钥库 pfx | `pfx` | 支持 | pki.pkcs12 |  |
| 密钥与证书 | 密钥库 jks | `jks` | 部分支持 | pki.jks_keystore | JKS v2；未用 keytool 实测 |
| 密钥与证书 | known_hosts | `known_hosts` | 支持 | sshkeys.known_hosts | 明文、\|1\| 哈希，或逐条指定的混合写法 |
| 密钥与证书 | authorized_keys | `authorized_keys` / `ssh_pub` | 支持 | sshkeys.authorized_keys / openssh_public_key |  |
| 运维连接配置 | rdp | `rdp` | 支持 | opsfmt.write_rdp | UTF-16LE + BOM；password 51:b 为格式正确的虚构 DPAPI blob |
| 运维连接配置 | ovpn | `ovpn` | 支持 | opsfmt.write_ovpn |  |
| 运维连接配置 | WireGuard 配置 | `wireguard` | 支持 | opsfmt.write_wireguard | X25519 纯 Python |
| 运维连接配置 | ssh_config | `ssh_config` | 支持 | opsfmt.write_ssh_config |  |
| 运维连接配置 | tnsnames.ora | `tnsnames` | 支持 | opsfmt.write_tnsnames |  |
| 运维连接配置 | odbc.ini | `odbc_ini` | 支持 | opsfmt.write_odbc_ini |  |
| 网络设备配置 | 交换机 / 路由器 / 防火墙配置导出 | `netdev` | 支持 | opsfmt.write_cisco_ios / write_huawei_vrp / write_h3c_comware / write_fortigate | Cisco type 5 / 7 / 8 / 9 为真实算法，其余厂商密文为格式正确的虚构值 |
| 其他二进制 | 未识别格式 | `binary` | 支持 | textfmt.binary_blob | 自定义二进制容器，内嵌 ASCII / UTF-16LE / GBK 字符串 |
| 富文本 | rtf | `rtf` | 支持 | rtf.make_rtf | \uN? 转义、表格、info 属性、隐藏文字 |
| 开发工具导出 | ipynb | `ipynb` | 支持 | opsfmt.write_ipynb |  |
| 开发工具导出 | har | `har` | 支持 | opsfmt.write_har |  |
| 开发工具导出 | Postman 集合 | `postman` | 支持 | opsfmt.write_postman_collection |  |
| 开发工具导出 | OpenAPI / Swagger | `openapi` | 支持 | opsfmt.write_openapi |  |
| 开发工具导出 | Terraform 状态与变量文件 | `tf` / `tfvars` / `tfstate` | 支持 | opsfmt.write_terraform / write_tfvars / write_tfstate |  |
| 远程工具会话 | Xshell | `xsh` | 支持 | opsfmt.write_xshell_session |  |
| 远程工具会话 | SecureCRT | `securecrt` | 支持 | opsfmt.write_securecrt_session |  |
| 远程工具会话 | MobaXterm | `mobaxterm` | 支持 | opsfmt.write_mobaxterm_ini |  |
| 远程工具会话 | FinalShell | `finalshell` | 部分支持 | opsfmt.write_finalshell_conn | 口令为格式正确的随机密文，不可解密 |
| 远程工具会话 | Navicat 连接导出 | `ncx` | 支持 | opsfmt.write_navicat_ncx |  |
| 图示 | vsdx | `vsdx` | 部分支持 | vsdx.make_vsdx | 形状文字、连接线；只经 LibreOffice 打开，未用 Visio 实测 |
| 图示 | drawio | `drawio` | 支持 | drawio.make_drawio | 未压缩或 deflate+base64 压缩的 mxGraphModel |
| 国产版式 | ofd | `ofd` | 部分支持 | ofd.make_ofd | GB/T 33190 最小包；没有 OFD 阅读器可供实测 |
| OpenDocument | odt | `odt` | 支持 | odf.make_odt |  |
| OpenDocument | ods | `ods` | 支持 | odf.make_ods |  |
| OpenDocument | odp | `odp` | 支持 | odf.make_odp |  |
| Windows 日志与注册表 | evtx | `evtx` | 不支持 | — | EVTX 为分块 + BinXML 模板的二进制格式，带 CRC；没有写入工具，且不允许导出本机真实日志 |
| Windows 日志与注册表 | reg | `reg` | 支持 | opsfmt.write_reg | UTF-16LE + BOM |
| 只识别不解析 | KeePass 数据库（kdbx） | `kdbx` | 部分支持 | kdbx.kdbx | KDBX 3.1（AES-256 + Salsa20 内层流）；未用 KeePass 实测 |
| 只识别不解析 | 加密文档 | `encrypted` | 支持 | PdfBuilder(encrypt=…)、archive.encrypted_zip、ooxml_encrypt.encrypt_ooxml、pki.pkcs12 | 任何带 password_required 特征的文件都计入本项：加密 PDF、ZipCrypto、ECMA-376 加密 docx / xlsx / pptx、加密私钥、p12 / pfx、kdbx |
| 只识别不解析 | sqlite | `sqlite` | 支持 | sqlitefmt.make_sqlite |  |
| 只识别不解析 | mdb | `mdb` | 不支持 | — | Jet / ACE 格式未公开，没有写入工具 |

## 7. 行业 agent 推荐用法

生成脚本放在 `testdata/generators/<行业>.py`（manifest 的 `generator` 字段会指向它，validate 检查它存在），输出到 `testdata/corpus/<行业>/`。

1. **单位画像集中定义**：单位取 `conventions.organization(行业)`，人员、系统、主机、网段、口令、证书在脚本顶部定义一次，所有文件引用同一份对象，
   这样同一主机才会同时出现在拓扑图、设备配置、资产表和邮件里，口令复用也是真的复用。
2. **一个文件一个种子**：`random.Random("<行业>/<相对路径>")`。增删一个文件不会改变其他文件的内容。不要用 `random` 模块级函数、`time`、`uuid4`、`os.urandom`。
3. **加密文件的口令写进另一个文件**：例如一份"口令通知"txt 或一封邮件，并把口令作为 credential 埋设；登记加密文件时 `features` 含 `password_required`。
4. **登记时用 `check=True`**：值若被折行、被转义、只画在图片里，会当场报错，而不是等到最后 validate。
5. **图片**：`images.*` 返回的 `meta["ocr_lines"]` 就是图片里画的文字，`add` 会自动作为 `ocr_text`；planted 值必须出现在其中。
6. **扩展名伪装**：用真实格式的写入器生成，`format` 写真实格式，路径用伪装扩展名，`features` 加 `extension_mismatch`。
7. **收尾**：`m.mark_password_reuse()`、`m.gaps_from_matrix()`、`m.write()`；生成过程中 `validate --allow-incomplete`，交付前 `validate --strict` 必须退出码 0，再看 coverage 补齐格式、风险与 ir.md 结构，最后跑 `windows_check`。
   行业任务的数量下限与验收标准见 `testdata/generators/README.md`。
8. **体积**：xlsx 10 列约 78 字节/行，单表建议 ≤ 2 万行；图片尽量用 PNG 小尺寸。
9. **新实体类型**：用 `ids` 里的生成函数（见 3.4）取值，登记时 `planted(type, v, where, **v.kw())`，规范值与级别自动带上；复合值（主机与端口、问题编号与描述）写 `parts`；
   业务系统、群名、APP 名等名称类值带虚构单位的拼音或简称（品牌词须先登记到 `conventions.INDUSTRY_BRAND_WORDS`）；贴近一线资料的写法可参考 `_selftest/` 下 `surface`、`mobileapp`、`cloudops`、`assess`、`assets` 五个模块；
   同时留几个"形似但不是"的误报反例文件（`risks` 为空，参考 `negative`）；新类型是否按行业画像补齐，用 `python -m fmtkit.coverage ../corpus/<行业> --profile` 核对（见 5.2）。

## 8. 已知风险与限制

两处验证过：云端 Linux（Python 3.13、LibreOffice 24.2、poppler 24.02、openssl 3.0.13），以及 Windows 10 22H2（Python 3.15.2、7-Zip 26.06、
Edge 158、PortableGit 的 openssl 与 ssh-keygen、.NET Framework、32 位 Jet 4.0，系统区域为英文、ANSI 代码页 cp1252）。Windows 上的结果：

- `python -m fmtkit.selftest`：19 个模块全部通过（其中 `surface`、`mobileapp`、`cloudops`、`assess`、`assets`、`negative` 六个是新实体类型的场景样例，共 28 个文件），196 个文件、889 个埋设值全部核验，0 个错误、0 个警告，两次生成逐字节一致；
- `windows_check`（自测语料）：106 项，失败 0，跳过 2（Windows 自带 tar.exe 的两项本机限制，均由 7-Zip 检查覆盖）；
- 各 `_check`：见 5.4，本机缺少的 Linux 工具记为跳过。

仍然存在的风险与限制：

1. **实机打开**：本机没有 Office / WPS / Outlook / Visio / OFD 阅读器 / PuTTY / keytool / KeePass。Office 类在 Linux 上用 LibreOffice 打开过，
   在 Windows 上只经过 .NET OPC、Jet、RichEdit、Windows.Data.Pdf 这些系统组件；doc、ppk、jks、kdbx、ofd、vsdx、msg 没有用对应的软件打开过。
2. **Windows 自带 tar.exe**（libarchive 3.5.2，只带 zlib）：解不了 LZMA / LZMA2 的 7z；系统 ANSI 代码页不是 cp936 时转不了 RAR / 7z 里的 UTF-8 中文成员名。7-Zip 都没有这些问题。
3. **webp**：没装 WebP 扩展的 Windows（如 Windows 10 N）用 GDI+ / WIC 打不开 webp；Edge 能正常解码。
4. **字节级确定性跨平台**：同一台机器两次生成一致；deflate 依赖 zlib 版本、sqlite 文件依赖 sqlite 版本，Windows 与 Linux 的字节可能不同（内容相同）。
5. **PDF 中文抽取**：poppler、pypdf、Windows.Data.Pdf 已验证；pdfminer.six 读不出默认输出的中文，若 clairmap 基于 pdfminer，可用 `PdfBuilder(tounicode=False)`。
6. **不支持的 6 项**：xlsb、ppt、wps、dps、evtx、mdb（理由见矩阵与 gaps）。rar 只写存储方式（部分支持）。
7. **正文里的 URL 主机扫描只覆盖 jdbc**：`validate._URL_RE` 只匹配 `jdbc:…//`，不匹配 `http://`、`https://`、`ftp://`、`ldap://`，所以正文里这类 URL 的主机不在保留范围时 validate 不会警告（登记为 `url` / `webhook` 等的埋设值仍逐个检查）。修好这条正则会让现有语料出现新警告，需与语料修复一起处理。
8. **新类型样例没有用对应的软件打开过**：AndroidManifest.xml、Info.plist、kubeconfig、Terraform 状态、docker-compose 只经过独立抽取器核对埋设值、XML / JSON / plist 的良好格式检查（标准库没有 YAML 解析器，kubeconfig、docker-compose、告警桥接配置没有语法检查），没有用 aapt、Xcode、kubectl、terraform、docker 读过；nmap、masscan、fscan、dirsearch 的输出按公开文档的版式手写，不是真实工具的逐字节输出；kubeconfig 里的证书与私钥是现场生成的虚构 CA 签发，不对应任何真实集群。
9. **标记形态里标"待核对"的假设尚未对照官方资料**：D28 之后生成器默认不再产出标记形态，但 `marked=True` 与 `_b` / `_2099` 函数仍可生成，其中 IMEI 的 TAC 取 00、IMSI 的 MCC 取 001、ICCID 取 89999 前缀、MEID 首字节 00、QQ 号大于 2^32、车牌全零序号与 VIN 的 WMI 首字符 0、备案号的 2099 年份与 000000 区划、远程控制 ID 与微信群房间号的 000 前导、阿里云 UID 的 9999 开头、腾讯云 UIN 的 13 位、港澳台通行证的 0000 前导、GB 28181 编码的 00000000 区划、银行账号的 99 开头加 Luhn 不通过，都是按"结构上不会被核发"推断的；核对完成前不要把它们写成"绝对不会碰撞"的保证（ontology.md 2.5 的 B 级定义同样依赖这一核对）。真实格式的值（C 级）的几条格式规则同样是按公开资料推断的（备案号 8 位与 10 位、等保备案编号 11 位加 5 位、MEID 首字节 A0–FF、IMSI 的 MCC 2xx–7xx 等），validate 只核对格式有效性，不核对是否真实核发。
10. **传统加密的 PEM 与 ppk 只识别、不解开**：`Proc-Type: 4,ENCRYPTED` 加 `DEK-Info`（EVP_BytesToKey(MD5) + AES-CBC，`pki.private_key(password=…)` 写的传统格式）与 PuTTY ppk，抽取器只把文件标为"加密"，
    不用口令解开，也不会因口令不对而报错；这两类文件的口令因此没有被核验，validate 的口令复用检查也认不出它们（要补的话包内已有 `pki.evp_bytes_to_key` 与 `aes`）。
    PKCS#8 `ENCRYPTED PRIVATE KEY` 与 cipher 不是 none 的 OpenSSH 私钥已经按 5.1 解开并核验。抽取器支持的 OpenSSH 加密只有 bcrypt kdf 加 aes{128,192,256}-{ctr,cbc}，
    不含 `chacha20-poly1305@openssh.com`、`aes*-gcm@openssh.com`；PKCS#8 只含 PBES2 + PBKDF2，不含 scrypt 与旧式 PKCS#12 PBE（3DES / RC2）；遇到这些算法时按"无法解开"报错。
11. **加密 OpenSSH 私钥的口令核验慢**：纯 Python 的 `bcrypt_pbkdf` 每个候选口令约半分钟（ssh-keygen 默认 16 轮；本机 Python 3.15 实测约 30 秒），错误口令的结果同样缓存。口令登记的 `note` 写"用于打开 <路径>"，
    `fmtkit.validate` 与 `windows_check` 就会先试它；口令没有登记在 manifest 里时，validate 要把全部 credential 逐个试完才报"加密内容无法解开"。轮数超过 1024 的 bcrypt 参数视为无法核验，不尝试。
12. **`textfmt.write_log(marker="record")` 仍把标记记录的 `source` 写死为 `lcbnk`**（默认的 `marker="comment"` 不受影响）：与 A2 同类的单位缩写泄漏，本轮没有改，需要时给该函数加一个 `marker_source` 参数，默认保持 `lcbnk`。
