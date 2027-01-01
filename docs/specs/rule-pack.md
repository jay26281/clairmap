# 规则包规范 v1（初稿）

> 对应需求：EXT-001–EXT-008、EXT-011–EXT-013；决策：D27（ADR-0030）、D28（ADR-0031）、D91–D102（ADR-0039，切片 8）、D122（ADR-0042）、D191（ADR-0054）。Schema：`rules.pack`、`rules.dictionary`、`rules.vocabulary`、`rules.platform-registry`；命令的参数与输出是 `cli.rule-*`（command-api.md 第 14 节）。
> 2026-12-07 按切片 8a 的实现回写：原第 9 节的待定项已定，分到第 9–12 节；写规则时容易踩的地方单列在第 13 节。2026-12-08 按切片 8b 的实现回写：YARA 的编译检查（EXT-003）、两级词典、平台注册表与内置词典的内容（EXT-001、EXT-013）、排除表与示例值（EXT-008）、内置包的其余八个包与用户包的编译预算（第 9.5 节）。

## 1. 文件格式

规则包用 TOML 编写（文件扩展名 `.rules.toml`），解析后按 `rules.pack` Schema 校验，**拒绝未知字段**：包、规则、匹配器、上下文、属性、嵌套、样例各层都拒绝，字段写错了位置得到的是加载错误 `schema`，不会被静默忽略。正则放在 TOML 字面量字符串（`'...'` 或 `'''...'''`）中，免去转义；写在基本字符串（`"..."`）里时反斜杠要双写。

```toml
format_version = 1
id = "example.team-credentials"
name = "团队凭据规则"
version = "1.0.0"
description = "口令赋值、JDBC 连接串"

[[rules]]
id = "cred.password-assignment"
name = "口令赋值"
category = "credential"
severity = "high"
produces = "credential"
confidence = 0.6
exclude = ['^\$\{[^}]+\}$', '^\*+$']

# 规则级字段都写在 [rules.matcher] 之前：表头之后的键属于这张表
[rules.matcher]
type = "regex"
pattern = '''(?i)(?:password|passwd|pwd|口令|密码)[ \t]*[:=：][ \t]*(?P<value>[^ \t'"]{4,64})'''
value_group = "value"

[rules.context]
keywords = ["jdbc", "datasource", "mysql", "redis", "数据库"]
window = 80
weight = 0.2

[[rules.examples.positive]]
text = "spring.datasource.password=Admin@123"
expect = "Admin@123"

[[rules.examples.negative]]
text = "password: ${DB_PASSWORD}"
```

## 2. 规则包字段

| 字段 | 说明 |
|---|---|
| `format_version` | 规则包格式版本，当前为 1；不是 1 时加载失败 |
| `id` | 反向域名形式的唯一 ID：至少两段，每段 1–63 个字符，只含小写字母、数字与连字符，不以连字符开头或结尾，至多 253 个字符。只认小写，所以 `clairmap.` 前缀不会被大小写变体绕过；这个前缀留给官方（第 10 节） |
| `name`、`version`、`description` | 名称、语义化版本、说明（`description` 可选）。包 ID 与规则 ID 进规则集指纹，版本随每条提及保存（`pack_version`） |
| `min_engine` | 可选。要求的最低引擎版本（`clairmap_rules::ENGINE_VERSION`，现为 1），缺省 1；引擎版本低于它的包不加载（`engine_too_old`）。引擎版本只在区间语义整体变化时才升，规则包升级不改变提及 ID（ontology.md 第 3 节） |
| `rules` | 规则列表；规则 ID 在包内唯一，全局引用写作 `<包 ID>/<规则 ID>` |
| `example_ranges` | 可选。示例值与文档保留段：官方示例值与标准文档保留段，命中时打 `example` 标签并降置信度，见第 8 节 |
| `signature` | 官方规则包的签名（第 10 节） |

## 3. 规则字段

| 字段 | 说明 |
|---|---|
| `id`、`name` | 规则 ID（1–64 个字符，只含小写字母、数字与 `. _ -`，加载时检查）与名称 |
| `category` | `network`、`identity`、`finance`、`credential`、`organization`、`web`、`mobile`、`system`、`cloud`、`device`、`compliance`、`privacy`、`classification`、`custom`；新增类别的含义见本节末 |
| `severity` | `info`、`low`、`medium`、`high`、`critical` |
| `confidence` | 可选。基础置信度，0–1，缺省 0.5（第 9.3 节） |
| `relax_level` | 可选。整数 `0`、`1`、`2`，缺省 `0`；最低放宽级别。L0 是严格规则；L1/L2 只产出待判断候选（第 9.6 节） |
| `max_len` | 可选。单个匹配（抽取值）的字节数上限，缺省 2048，上限 65536；超长的候选丢弃并计数。它也是跨块匹配时接入下一块开头的长度上限（第 9.4 节） |
| `min_entropy` | 可选。抽取值的香农熵下限，单位 bit/字符（按 Unicode 字符统计频率，`-Σ p·log2 p`），取值 0–8，缺省不检查。不到下限的候选丢弃，计进无效丢弃（与校验器不通过同一个计数）。只看主提及的值；声明 `partial` 的候选与号码类（手机号、身份证、银行卡）的掩码值不检查（同第 9.4 节的掩码判定，别的类型的值里有 `*` 照样检查）。用于没有格式前缀的长密钥与令牌规则，挡住 `aaaaaaaa…`、`11112222…` 这类低熵串。参考值：40 位 base64 形态的密钥约 4.5，32 位十六进制约 3.0。n 个字符的值熵最多 log2(n)（8 个字符最多 3.0），短值天然熵低：口令类规则不要设熵值下限，占位值用 `exclude` 挡（来源：gitleaks 规则的 `entropy` 与 detect-secrets 高熵串插件的字符集阈值，自行实现）。它不是校验器：不影响“没有校验器减 0.1”的置信度规则 |
| `produces` | 产出的实体类型（见 ontology.md）。不填的是**只打标签的规则**：命中只写文档标签（`tags`），不产出提及，可以带任何校验器。YARA 分类规则也可不填 |
| `tags` | 命中时给文档打的标签。标签词表现在是空表（第 9.2 节），不检查标签 |
| `matcher` | 匹配器（第 4 节） |
| `validators` | 校验器（第 5 节），全部通过才算命中；与 `produces` 不相容的校验器是加载错误（`incompatible_validator`） |
| `context` | 上下文：命中位置前后 `window` 字节内的词。`required` 是必需词，至少出现一个才算命中；`keywords` 是加权词，出现任一个时置信度加 `weight`；两者并存，至少填一项（第 7.1 节） |
| `attributes` | 可选。命中的提及上附加的属性，值是静态值或取自命名捕获组（第 7.2 节） |
| `nested` | 可选。一次命中同时产出的嵌套提及，`produces` 仍是单值（第 7.3 节） |
| `bind_siblings` | 可选。结构化配置里的同级键路径绑定（第 7.4 节） |
| `describes` | 可选。口令所指的账号描述：目标、账号类型与用途的命名捕获组（第 7.5 节，ADR-0054 D191） |
| `exclude` | 排除模式（正则），匹配到抽取值时丢弃该命中，用于去掉占位符、示例值等（EXT-008）。排除模式的正则只对抽出来的值跑，不做写法检查 |
| `examples` | 正样例与负样例（第 6 节） |
| `enabled` | 是否默认启用，默认为是。停用的规则照常编译（样例与 `rule test` 要用），只是不参与抽取 |

规则类别只用于规则的分组、启停与展示，一条规则产出什么类型由 `produces` 决定。新增类别覆盖的实体类型（类型代码见 ontology.md 2.2）：

| 类别 | 覆盖 |
|---|---|
| `web` | `service`、`web_path`、`url` |
| `mobile` | `mobile_app`、`mini_program`、`official_account`、`app_id`、`chat_group` |
| `system` | `product`、`database`、`file_share`、`file_path`、`code_repo`、`container_image`、`file_hash`、`data_asset`、`network_zone` |
| `cloud` | `cloud_account`、`cloud_resource`、`object_bucket`、`k8s_cluster` |
| `device` | `device_serial`、`remote_access_id`、`mobile_device_id`、`facility` |
| `compliance` | `vulnerability`、`reported_issue`、`threat_entity`、`filing_number` |
| `privacy` | `member_no`、`id_document`、`social_account`、`vehicle_id`、`address` 的规则，以及个人信息（PII）标签规则 |

## 4. 匹配器

| `type` | 字段 | 说明 |
|---|---|---|
| `keywords` | `terms`、`dictionary`、`case_insensitive`、`whole_word` | 多模式关键词匹配（Aho-Corasick）。`terms` 是词表；`dictionary` 引用一个 `kind = keywords` 的词典（第 11 节），与 `terms` 可并用；`case_insensitive` 忽略 ASCII 大小写；`whole_word` 要求 ASCII 词边界（字母、数字与下划线算词字符），在命中后检查前后字节。匹配前对文本做一遍全半角归一（全角 ASCII U+FF01–U+FF5E 与全角空格转半角），词条在加载时做同样的归一，命中位置映射回原文的 UTF-8 字节偏移，原文不改；同一位置上多条词条命中时取最左最长 |
| `regex` | `pattern`、`value_group` | Rust `regex` 语法：线性时间，不支持回溯引用与环视（写了就是加载错误 `regex_invalid`，EXT-004）。写法一律按 ASCII（第 13 节），加载时按语法树检查。`value_group` 指定作为抽取值的命名捕获组，缺省取整个匹配；引用不存在的组是加载错误 `value_group_missing` |
| `key_value` | `keys`、`key_pattern`、`value_pattern`、`value_group` | 键值匹配：只作用于 IR 的 `key_value` 与 `metadata` 块（配置文件、密钥元数据、移动应用包元数据由解析器记成“键路径 + 值”的块，见 ir.md）。`keys` 与键路径的**末段**比较，不分大小写（末段按 `.`、`/`、`[`、`:`、`\` 切分，去掉数组下标的收尾括号与 XML 属性的 `@`：`spring.datasource.password` 的末段是 `password`）；`key_pattern` 对整个键路径做正则；两者至少填一项，可以并用。`value_pattern` 对块文本（值）做正则，`value_group` 取其中的命名捕获组，缺省取整个块文本（去首尾空白）。上下文窗口把键路径算在值的前面。样例文本写成 `键 = 值`（第 6 节） |
| `yara` | `source` | YARA 规则源码，用于文件与内容分类，产出标签（EXT-003）。规则按 YARA 语法写、以 YARA 4.5 的语义为准，引擎可换（M1 用纯 Rust 的 boreal，切片 8b 接入，ADR-0039 实现回写）。编译与匹配都在 worker 里做（沙箱里的 `yara` 种类，sandbox.md 第 7.1、12 节），核心只查大小并组织编译检查；`import` 任何模块与 `include` 都按编译错误处理，外部变量不定义。**标签来自规则包的 `tags` 字段，不读 YARA 源码里的 `meta` 或规则名**：命中的规则在规则包里声明的每个标签各写一条文档标签（`source = yara`）。编译检查：`rule check` / `rule import` / `rule enable` 把包里的 YARA 源码发给一个 `yara` 种类的 worker 编译（`compile_only`，输入长度 0），错误转成问题代码 `yara_compile`（规则 ID、行号；worker 起来了而会话失败时不带规则 ID），**有编译错误的包可以导入、不能启用**（引擎不可用时只告警 `yara_engine_unavailable`，不阻止导入与启用）；源码清单放不进一个任务帧时 `yara_too_large`。YARA 正则串里不带上界的任意字符重复告警 `regex_unbounded_repeat`（引擎的超时打断不了它，时间保证靠 worker 的墙钟时限） |

匹配器不认识的字段一律拒绝（第 13 节）。

`qr_code` 块（图片里解出的二维码内容，ir.md）照常进正则与关键词匹配；另外，认得出形态的内容在匹配前拆成键值，交给 `key_value` 匹配器（切片 8b，裁决 V16）：键路径写作 `<形态>.<键>`——`WIFI:T:WPA;S:…;P:…;;` 是 `wifi.T`、`wifi.S`、`wifi.P`，`MECARD:N:…;TEL:…;;` 是 `mecard.N`、`mecard.TEL`，vCard 的每个属性行是 `vcard.<属性名>`（属性名转大写，`item1.` 这类分组前缀与 `;TYPE=CELL` 这类参数不进键路径，`BEGIN`、`END`、`VERSION` 不拆），`otpauth://…?secret=…` 是 `otpauth.type`、`otpauth.label` 与各查询参数 `otpauth.<键>`。值去转义后进校验、排除与规范化（WIFI 与 MECARD 里反斜杠后面跟着反斜杠、分号、逗号、冒号、双引号之一时就是那个字符本身，vCard 另有 `\n` 表示换行，otpauth 的标签与查询值做百分号解码），提及的 `raw` 保留原文写法。URL 与纯文本不拆。块文本至多 8 KiB、至多拆 256 对，键路径至多 64 字节、值至多 4 KiB，超出的那对不拆。内置的六条规则：`wifi.psk`（`keys = ["p"]` 加 `key_pattern`）、`otpauth.seed`、`vcard.tel`、`vcard.email`、`mecard.url`、`vcard.url`。

## 5. 校验器

校验器只看值本身，不看上下文；全部通过才算命中。格式类校验器复用规范化的实现（域名、邮箱、URL、MAC、身份证、统一社会信用代码），所以“能产出规范值”与“校验通过”是同一套规则；号码类按公开算法校验，不查网络、不读文件。每个校验器只对它校验的那种取值的类型相容（下表的“相容类型”），没有 `produces` 的规则可以带任何校验器，通用形态的校验器（`uuid`、`base32`、`base64`）对任何类型都相容。

| 名称 | 校验内容 | 相容类型 |
|---|---|---|
| `luhn` | 银行卡号：去掉空白与连字符后 12–19 位数字，Luhn 校验通过 | `bank_card` |
| `id_card` | 居民身份证号校验位（GB 11643）与出生日期合法性（含分组写法，ontology.md 2.2） | `id_card` |
| `uscc` | 统一社会信用代码校验位（GB 32100） | `uscc` |
| `ipv4` / `ipv6` | 四段十进制各不超过 255（不去前导零）；IPv6 能按标准库解析（可带 zone） | `ip`、`cidr` |
| `domain` | 每个标签 1–63 字节、总长至多 253、字符合法（UTS-46 的处理选项见 ontology.md 2.2 的域名说明）、IDNA 转 A-label、保留前导 `*.`。标签首尾是连字符的判无效（切片 8b 的收紧，`-bad-.example` 这类不再需要靠规则的 `exclude` 挡）；顶级域是否存在不检查（公共后缀表随切片 8b 的词典） | `domain`、`email`、`url`、`webhook`、`service`、`connection_string`、`file_share`、`code_repo`、`certificate` |
| `email`、`url`、`mac` | 本地部分的长度与字符限制、域名按 `domain`；URL 的 scheme 与主机（去默认端口、userinfo、片段，秘密查询值替换）；MAC 接受 `:`、`-`、`.` 分隔与 12 位连写 | `email`；`url`、`webhook`；`mac` |
| `phone` | 中国大陆手机号段：`+86` / `86` / 分隔符之后是 11 位、`1[3-9]` 开头 | `phone` |
| `port` | 端口号 0–65535 | `service` |
| `web_path` | 以 `/` 开头、至多 4096 字节、不含控制字符、空白与反斜杠 | `web_path`、`url` |
| `imei` / `imsi` / `iccid` | 15 位且 Luhn 通过；14–15 位数字且首位 2–9；`iccid` 含 Luhn 校验位 | `mobile_device_id` |
| `mrz` | 机读旅行证件的校验位 | `id_document` |
| `plate` / `vin` | 车牌号；17 位车辆识别代号的校验位 | `vehicle_id` |
| `iban` / `base58check` / `bech32` / `eip55` | IBAN 校验位；Base58Check 的校验和；Bech32 / Bech32m；以太坊地址的 EIP-55 校验和大小写（Keccak-256 用 `sha3` crate） | `financial_account` |
| `bip39` / `bitlocker` | 助记词的词数与小写形态；BitLocker 恢复密钥的格式 | `credential` |
| `cve` | CVE 编号 | `vulnerability` |
| `icp_province` | ICP 备案号的省份简称 | `filing_number` |
| `purl` | 包 URL | `product` |
| `ssh_pubkey` / `spki` | SSH 单行公钥；SPKI 的 base64 形态 | `public_key`；`public_key`、`private_key`、`certificate` |
| `jwt` | JSON Web Token 的三段形态 | `credential` |
| `uuid` / `base32` / `base64` | 通用形态 | 任何类型 |
| `admin_division` | 行政区划名称（省级代码表） | `address`、`facility` |
| `platform_id` | 平台标识，M1 先按通用形态（8–64 位字母数字、`_`、`-`），平台注册表的内容随切片 8b 收紧 | `app_id`、`access_key` |

形似 IP 的版本号等噪声不由校验器处理，由降噪规则处理（EXT-008）。`example_ranges` 不改变任何校验器的判定（第 8 节）。

## 6. 样例

- 每条规则可以带正样例与负样例。内置规则每条至少一个正样例、一个负样例，测试强制全部通过（`cargo test -p clairmap-rules` 的 `ext_002_builtin_rule_samples_pass`，`cargo xtask ci` 会跑）；用户包缺正样例或负样例只告警（`missing_samples`），样例失败的包可以导入、不能启用（EXT-011 的规则提前到本切片）。
- 正样例必须被**这条规则**命中（样例逐条规则单独跑，别的规则不参与），负样例必须不产出这条规则的主提及（只打标签的规则看标签）。
- `expect` 给出期望抽取到的值（原文相等）；没有 `expect` 时取第一条主提及。`check_positive` 找不到期望的提及时按漏检（`missed`）报失败，不算通过（裁决 V14 修掉的缺陷）。
- 其余期望逐项核对，不符各有一种失败方式：`expect_type`（缺省取规则的 `produces`）、`expect_normalized`（规范值）、`expect_attributes`（子集：名称与取值都要对上）、`expect_example`（是否带 `example` 标记）、`expect_nested`（类型与值都要对上，且以本提及为父提及）。
- 键值规则的样例文本写成 `键 = 值`：按第一个 `=` 或 `:` 拆成键与值，构造一个 `key_value` 块；样例有多行且每行都像 `键 = 值` 时每行一块。普通规则的样例是一个 `paragraph` 块。
- 失败只报规则引用、样例在正 / 负样例列表里的下标（从 0 起）与失败方式，不带样例文本（LOG-004）。
- 用户包的样例在 `rule check`、`rule import` 与 `rule test <包或规则>`（不给文本与文档时）里跑；导入时的检查报告随结果返回，样例有失败的包导入后是停用状态，`rule enable` 以 `CHECK_FAILED` 拒绝。YARA 规则的样例在核心里跳过（编译与匹配在 worker，切片 8b）。
- 自定义规则（EXT-011）的导入、导出与两级（全局与项目）随切片 8b 与 M2；本切片可导入的是全局的规则包（第 12 节）。

## 7. 上下文、属性、嵌套提及与同级绑定

以下字段都是可选的，不写时规则的行为与原来相同；字段名都是英文 `snake_case`，未知字段一律拒绝。

### 7.1 `context`

```toml
[rules.context]
required = ["package", "包名", "bundle"]   # 必需词：至少出现一个才算命中
keywords = ["apk", "安装包"]                # 加权词：出现任一个，置信度加 weight
window = 60
weight = 0.2
```

`required` 与 `keywords` 共用 `window`（字节），至少填一项；填了 `keywords` 就要写 `weight`（大于 0），只填 `required` 时 `weight` 可省略。只填 `keywords` 的上下文不拦命中，只加权（裁决 V13）。包名、QQ 号、IMEI、十六进制摘要、远程控制码、`web_path` 这类形态宽松、容易误报的规则，用 `required` 收窄。

窗口按字节计、只在本块内取（键值块把键路径算在前面），命中自身不算窗口；上下文词不分 ASCII 大小写。`required` 的词同时进门控自动机：块里没有任何必需词时这条规则整块跳过，所以给宽形态的规则写 `required` 既降噪也省时间（第 9.4 节）。

### 7.2 `attributes`

```toml
[[rules.attributes]]
name = "credential_kind"
value = "app_secret"          # 静态值

[[rules.attributes]]
name = "platform"
group = "platform"            # 取自命名捕获组
```

每项的 `value` 与 `group` 恰好填一个。属性写入提及的 `attributes`（ontology.md 第 5 节）。属性名与取值词表（ontology.md 2.4）是规则包数据，不进 Schema 枚举；词表登记在第 9.2 节的文件里，词表之外告警不拒绝。

`app_id` 与 `social_account` 的规范值是 `<命名空间>:<标识>`（ontology.md 2.2）：原始值自己不带已知的命名空间前缀时，规则知道平台就用静态属性 `namespace` 说明（如 `android`、`ios`、`qq`），引擎在调规范化之前把原始值拼成 `<namespace>:<值>`；规则不说、形态本身也判不出平台的值没有规范值（裁决 V9）。

### 7.3 `nested`：嵌套提及

一次命中除主提及（类型由 `produces` 给出）外，再产出若干类型不同的嵌套提及。嵌套提及的区间取自命名捕获组，`parent` 记主提及，遮挡与导出按 span 级处理（SEC-012、RPT-001）。嵌套提及上另有属性 `nested_rel`，值是这里的关系名；关系本身在切片 9 由父子提及推出。

| 字段 | 说明 |
|---|---|
| `type` | 嵌套提及的实体类型；与主提及的类型要落在该关系的端点表里（ontology.md 第 4 节），否则是加载错误 `incompatible_nested` |
| `group` | 取自哪个命名捕获组（主正则里的组） |
| `relation` | 与主提及的关系：`part_of`（嵌套提及 → 主提及，如 URL 里的令牌、连接串里的口令）、`points_to`（主提及 → 嵌套提及，如连接串指向的服务与库）、`served_by`（主提及 → 嵌套提及，如 URL 由其主机端口对应的服务提供） |
| `attributes` | 可选，嵌套提及上附加的属性，写法同 7.2，如 `credential_kind` |

```toml
[[rules]]
id = "conn.jdbc-url"
name = "JDBC 连接串"
category = "credential"
severity = "high"
produces = "connection_string"

[rules.matcher]
type = "regex"
pattern = '''jdbc:(?P<driver>[a-z0-9]+)://(?P<hostport>[^/ \t?]+)/(?P<db>[0-9A-Za-z_]+)'''

[rules.context]
required = ["jdbc", "datasource"]
window = 120

[[rules.nested]]
type = "service"
group = "hostport"
relation = "points_to"

[[rules.nested]]
type = "database"
group = "db"
relation = "points_to"
```

同一区间的多类型候选与嵌套提及的仲裁规则见 ontology.md 2.1 第 9 条与 EXT-012；父提及没有留下来时（规范化失败、被去重），它的嵌套提及也不留。

### 7.4 `bind_siblings`：同级键路径绑定

在结构化配置（properties、YAML、JSON、TOML、XML）里，命中的键与共享同一上级路径的同级键组成一个整体：命中 `spring.datasource.url` 时，同级的 `username`、`password` 指 `spring.datasource.username`、`spring.datasource.password`。

| 字段 | 说明 |
|---|---|
| `key` | 同级键名（末段，不分大小写），不含上级路径 |
| `type` | 该键的值产出的实体类型 |
| `relation` | 与主提及的关系，取值同 `nested.relation` |

```toml
[[rules.bind_siblings]]
key = "username"
type = "account"
relation = "part_of"

[[rules.bind_siblings]]
key = "password"
type = "credential"
relation = "part_of"
```

同级键的值另产出一条提及（`parent` 是主提及，带属性 `nested_rel`），主提及与同级键的提及上记同一个 `bind_group`（父块 ID 或文档 ID 与键路径前缀的哈希，前缀不分大小写）与各自的 `bind_role`（自己的键名）；`has_account`、`uses_credential` 等关系由切片 9 据此推出。同级键的值过 `max_len` 与 `exclude`，不过主规则的校验器；绑定只在同一父块、键路径前缀相同的并列键之间建立（第 9.4 节的近邻单元）。配置 `Section` 记录按完整键路径去掉末段后的父路径分组。账号口令外包一层时只剥父路径的最后一层，且只认 `credentials`、`credential`、`auth`、`hikari`、`druid`、`dbcp2`、`tomcat` 这七个包装词，其他路径段仍须逐字相同。

同级关系的方向和发布类型固定如下。仲裁与图谱发布使用同一张表，不能再按关系名另行猜方向。

| 声明 | 主 | 同级 | 发布关系 | 方向（从 → 到） |
|---|---|---|---|---|
| `part_of` | 口令 | 账号 | `uses_credential` | 同级 → 主 |
| `part_of` | 密钥编号 | 口令 | `pairs_with` | 主 → 同级 |
| `part_of` | 其余、端点表允许 | | `part_of` | 同级 → 主 |
| `points_to` | 连接串 | 服务、数据库 | `points_to` | 主 → 同级 |
| `served_by` | 网址 | 服务 | `served_by` | 主 → 同级 |

不在表中的同级组合不发布，继续按父链端点检查处理。

### 7.5 `describes`：账号描述（ADR-0054 D191）

口令所在的句子不写用户名、只写“哪个目标上的哪类账号、做什么用”时（如“crmdb 上给‘只读查询与报表’用的数据库应用账号口令改成了 …”），规则用 `describes` 声明主正则里哪几个命名捕获组是这三项，供图谱的跨文件推断按项目内的账号台账对应到账号（ontology.md 第 5 节“账号描述”）。

| 字段 | 说明 |
|---|---|
| `target_group` | 必填。目标所在的命名捕获组：库或主机的别名、业务系统名，或地址:端口 |
| `class_group` | 必填。账号类型所在的命名捕获组；捕获的短语按内置账号类型词表映射到枚举（`app_connection`、`db_application`、`db_admin`、`app_admin`、`os`），映射不上的这一次命中不产生描述（主提及照常产出） |
| `purpose_group` | 可选。用途所在的命名捕获组；没有用途的写法不填 |

```toml
[rules.describes]
target_group = "target"
class_group = "class"
purpose_group = "purpose"
```

- 只能用于 `produces` 为秘密类型的 L0 规则；引用的组不存在是加载错误 `value_group_missing`，用在别的规则上是 `schema`。
- 引擎只把三个组的区间与账号类型枚举写进主提及的引擎字段，不写进 `attributes`，也不产出提及；名称与用途的匹配键由核心的抽取提交层在内存里算（项目密钥下的 `xref` 键），原文不另存。引擎字段不进提及 ID，引擎修订号随该能力加一。
- 捕获组可为空（如没有用途的写法走可选分支）；空的组按“未写”处理。
- 正样例可用 `expect_describes`（`target`、`class`、可选 `purpose`，取值为捕获到的原文与映射后的枚举）核对描述；只核对写了的项。
- 名称的通用词排除表（数据库、生产库、测试库等）与账号类型词表是 `crates/clairmap-rules/data/` 下的规则包数据，不进 Schema 枚举。

## 8. 示例值与文档保留段

`example_ranges` 是规则包级的可选列表，登记两类取值（ontology.md 2.5，ADR-0031）：

- 官方示例值：官方文档公布的单个示例，如 AWS 官方示例 AccessKey `AKIAIOSFODNN7EXAMPLE`、银行卡组织公开的测试卡号；
- 标准文档保留段：标准保留、不会指向真实对象的一段取值，如 RFC 5737 文档地址段、保留域名后缀 `.example`。

规范值命中某一项时，提及打 `example` 标签并降低置信度，不丢弃（EXT-008）：示例值与占位符常出现在文档、教程与配置模板里，仍须能被命中并让使用者看到。校验器不因 `example_ranges` 放宽：测试数据按真实格式与真实号段生成（D28），与真实资料走同一条校验路径，生产校验器不为测试数据开口子；带旧版标记段的值（2099 年份、`7e57`、TAC 00 等）格式有效，照常通过校验。

全部启用的包里的 `example_ranges` 合并后**按实体类型作用于所有候选**，不限于登记它的那个包的规则：比较的是规范值，没有规范值时比原文。命中只打标记、把置信度封顶在 0.3，不丢弃。新增的正文裸值口令规则保留词形占位示例，排除纯掩码和模板引用。官方示例值集中放在 `clairmap.examples` 包（切片 8a 里它还是零条规则、没有登记项的骨架，内容随切片 8b）。

| 字段 | 说明 |
|---|---|
| `type` | 适用的实体类型 |
| `method` | 匹配方式：`prefix`（规范值以 `value` 开头）、`suffix`（以 `value` 结尾）、`cidr`（落在 CIDR `value` 内，或被它包含的网段；只用于 `ip` 与 `cidr`）、`regex`（Rust `regex` 语法，对规范值整串匹配）、`exact`（与 `value` 完全相同，用于单个示例值） |
| `value` | 匹配值，含义随 `method` 而定 |
| `description` | 说明：这一项为什么是示例值或保留段，如出处标准或官方文档 |

```toml
[[example_ranges]]
type = "access_key"
method = "exact"
value = "AKIAIOSFODNN7EXAMPLE"
description = "AWS 官方文档示例 AccessKey"

[[example_ranges]]
type = "ip"
method = "cidr"
value = "192.0.2.0/24"
description = "RFC 5737 文档地址段 TEST-NET-1"

[[example_ranges]]
type = "domain"
method = "suffix"
value = ".example"
description = "RFC 2606 保留顶级域"

[[example_ranges]]
type = "bank_card"
method = "exact"
value = "4111111111111111"
description = "卡组织公开测试卡号"
```

## 9. 加载：检查、词表、置信度与限额

规则包在 `clairmap-rules` 里加载，分两层，问题一律用契约的 `PackIssue` 表示：只有问题代码与位置（规则 ID、字段路径、能定位时的行号），不带自由文本，更不带样例文本与匹配到的值（LOG-004）。

### 9.1 两层检查

- **包级**（`parse_pack`，任何一项不过整个包不加载）：文件大小（`too_large`）、TOML 语法（`syntax`，带行号）、契约 Schema 即未知字段、类型不符、缺字段、取值越界（`schema`，带行号）、`format_version`、包 ID 的形态、`min_engine`、规则数（`too_many_rules`）、规则 ID 的形态与包内唯一（`duplicate_rule`）。`rule check` 与 `rule import` 另查两条：包 ID 与内置包重名（`schema`）、`clairmap.` 前缀而没有有效的官方签名（`reserved_namespace`，第 10 节）。
- **规则级**（编译时，有问题的**那一条规则**不加载，同包的其余规则照常）：正则的写法与编译（第 13 节）、限额、命名捕获组存在（`value_group_missing`）、校验器与 `produces` 相容（`incompatible_validator`）、嵌套类型与主提及相容（`incompatible_nested`）、字段之间的配合与取值范围（都记 `schema`）：`attributes` 每项的 `value` 与 `group` 恰好填一个、`context` 至少填一项且填了 `keywords` 时 `weight` 大于 0、键值匹配器的 `keys` 与 `key_pattern` 至少填一项、`confidence` 在 [0, 1]、`max_len` 在 [1, 65536]、`min_entropy` 在 [0, 8]、引用的词典存在且是关键词词典（`unknown_dictionary`）。

一个坏包不会拖垮别的包，一条坏规则也不会拖垮整个包：装配规则集时出错的导入包整包跳过，`rule list` 把它标为无效，`doctor` 报 `RULE_PACK_INVALID`，抽取照常进行（能提醒就不拒绝）。

### 9.2 只告警的检查与属性词表

只告警、不影响加载与启用：缺正样例或负样例（`missing_samples`）、词表之外的属性名（`unknown_attribute`）、取值（`unknown_attribute_value`）与标签（`unknown_tag`）；用户包的正则写法（第 13 节）；用户包的 `bind_siblings` 同级端点写错；带签名但验签不过（`bad_signature`，按未签名处理）。用户包同级端点写错时，主提及照常编译和抽取，该无效同级候选在仲裁中被拒，不进入图谱。

属性名与取值词表登记在 `crates/clairmap-rules/data/vocab.toml`（契约 `rules.vocabulary`，随程序内嵌）：每条登记一个属性名、可选的实体类型与取值清单；带类型的条目只对该类型生效并优先于通用条目；列了取值就是封闭清单，没列是自由取值。初值取 ontology.md 2.4，另有引擎写入的保留属性（`example`、`partial`、`unbound`、`hidden`、`origin` 等，ontology.md 第 5 节）；测试逐项核对文档与这个文件一致，改了文档就要改它。`credential_kind` 拼写错误不会静默失效：加载时报 `unknown_attribute`。内置包必须零告警（测试 `ext_005_builtin_packs_have_no_load_warnings` 强制）。标签词表现在是空表，空表不检查标签。

### 9.3 置信度

基础值缺省 0.5（规则可用 `confidence` 设）；带校验器的规则校验器通过取基础值，没有校验器的减 0.1；上下文加权词在窗口内出现时加 `context.weight`；必需词不满足则不产出；命中 `example_ranges` 时封顶 0.3；OCR 来源的块（`origin = ocr`）再乘该块的 OCR 置信度；结果夹在 [0, 1]。

同一级别里，同一区间同一类型被两条规则命中时提及 ID 相同、只留一行：取置信度高的，相同时取 `<包 ID>/<规则 ID>` 字典序小的（确定性，两端一致）。按段拆开的 IP 规则靠这一点让 `scope = private` 之类的按段规则（基础值更高）压过通用规则。

规则包原来说的“仲裁权重”（同一区间不同类型的候选怎么选）留给切片 9。

### 9.4 匹配的组织（与规则写法相关的部分）

- **门控**：每条正则的必需字面量（`regex-syntax` 从语法树抽取：每次命中必然以其中之一开头或结尾的、每个至少 3 字节的有限集合）、关键词规则的词条与 `context.required` 的词进同一个 Aho-Corasick 自动机，每个块先扫一遍；有字面量的规则只在字面量出现的块上跑（有必需词的还要必需词出现）。精确字面量抽不出可用集合的（以字符类开头的号码类），改用命中开头两个字节的全部可能。门控只会多跑、不会漏跑。
- **没有门控的规则**：抽不出可用字面量、或门控自动机的模式总数到了上限（8,192 个）的正则与关键词规则，每个块都要跑。没有门控的正则规则另过一个“必需部分”预筛：从正则的语法树推出每次命中必须出现的字节集合（字符类的 ASCII 字节、连接的各部分、至少一次的重复、各分支都相同的部分；推不出来就不约束），块里缺了哪一个集合的字节就不跑这条规则；关键词规则照旧每块跑。只有一两个常见字节的集合（如 `:`、`-`）几乎筛不掉东西，所以这类规则尽量写出字面量前后缀或 `context.required`。它们决定吞吐，`rule check` 在 `ungated_rules` 里列出（只是提示，不是错误）。
- **相邻拼接**：同一父块下相邻的 `paragraph` / `text_line` / `code` 块视为连续，正则跑在“本块 + 下一块开头至多 `max_len` 字节”上；起点落在下一块的匹配留给下一块，所以不会重复；跨块的匹配产出带附加区间（`parts`）的提及。其余块之间不拼接。
- **裸值口令赋值**：新规则只在当前块的有限窗口内取连续的可见 ASCII 字符，排除括号、引号、反引号、美元号、逗号、分号、& 和反斜杠。值到达块尾且下一块在同一行直接相接时舍弃整项。句点、冒号和问号位于值尾时也舍弃整项。赋值未用引号包住时，值中有竖线就舍弃整项。普通正文边界可接空白、行尾、中文逗号、句号、分号、顿号或右圆括号。英文逗号或分号须有可分开的后文。代码块中的源码只收由同一种引号或反引号紧邻包住的整条赋值。单、双引号闭合后只许接空白、行尾、`; ) ] } | & < >`、中文标点或汉字，英文逗号仅在非 shell 类脚本中允许。反引号闭合后沿用原有边界。同一取值起点已有口令规则捕获时跳过新规则，即使旧候选之后被排除。该处已有生效的放宽判真时，重抽保留判真结果。
- **近邻单元**：同一父块的同一表格行，或同一父块下键路径前缀相同的并列键组成一个单元（至多 256 块或 8 MiB），需要看别的候选的收尾（作用域、裸端口绑定、同级键）只在单元内进行；跨单元的结构关系不建立。
- **一次命中**依次过 `max_len`（超长丢弃并计数）、`exclude`、掩码判定、校验器、`min_entropy`，再产出草稿。号码类（手机号、身份证、银行卡）的值里含 `*`、`•`、`×` 的是掩码值：不过校验器，产出带 `partial = true` 的提及，规范值为空（EXT-012）。
- **时限**：每份文档有时限（`extract.doc_timeout_secs`），引擎在块与块之间、单元里每条规则之前检查，超时整份不提交（按时间截断不确定）。单块文本上限 1 MiB。
- **停用的规则**照常编译，只是不参与抽取（样例与 `rule test` 要用）。
- **SQL 脚本里的注释**：引擎不判断注释。`clairmap.credential` 的四条 SQL 账号语句规则（`cred.sql-user-identified-by`、`cred.sql-mysql-identified-by`、`cred.sql-set-password`、`cred.sql-create-login`）只认从行首开始的语句（前面可以有同一行里到某个 `*/` 为止的内容，或 `/*!`、`/*M!`），所以 `--`、`#`、`/*` 起头的行里的语句认不出（同一行 `*/` 之后的除外），多行块注释里自成一行的语句照认。其他规则认出的口令，写在注释里的和别处一样照报。
- **SQL 哈希**：`sql` 代码块里，`PASSWORD = 0x… HASHED` 与 `IDENTIFIED BY PASSWORD '*…'` 的值是哈希，不当口令；别的种类的块照常。

### 9.5 限额（EXT-004，裁决 V3；正则的单条限额与预算按 V6 的实测改定）

线性时间加每份文档的时限约束匹配阶段；加载与编译也有单独的资源限额。下表的 `dfa_size_limit` 是匹配阶段的限额。

| 项 | 内置包 | 用户包 |
|---|---|---|
| 文件大小 | 不设上限（随程序内嵌） | ≤ 4 MiB |
| 规则数 | 不设上限 | ≤ 2,000 条 |
| 单个正则的源码 | 不设上限 | ≤ 4 KiB |
| 关键词（一条规则的 `terms` 加引用的词典词条） | 不设上限 | ≤ 10 万个，单个 ≤ 256 字节 |
| 正则编译的 `size_limit`（单个 NFA 的构建记账） | 1 MiB | 512 KiB |
| 正则的 `dfa_size_limit`（匹配时惰性 DFA 的缓存上限） | 2 MiB（`regex` 的缺省） | 1 MiB |
| 正则的 `nest_limit` | 64 | 64 |
| 正则编译内存的记账合计（每包，含 `exclude`、键值规则的正则与示例值的正则） | 不设上限 | ≤ 32 MiB |
| YARA 源码 | 单条 ≤ 64 KiB、合计 ≤ 4 MiB、至多 4,096 条 | 同左 |
| 导入的包数 | — | ≤ 64 个（`rule import` 拒绝第 65 个） |

`regex` 的 `size_limit` 对应 meta 引擎的 `nfa_size_limit`；`dfa_size_limit` 对应 `hybrid_cache_capacity`。后者不是编译期完全 DFA 的同名限额：完全 DFA 的内存与状态数门槛保留 meta 的缺省，不因用户包的惰性缓存上限而改动。内置包的 `example_ranges` 正则仍用 `regex::Regex::new` 的缺省设置（NFA 10 MiB、惰性 DFA 缓存 2 MiB、嵌套深度 250）。

单个 NFA 构建时超过 `size_limit` 报 `regex_too_big`，跳过这一条规则，并按 `size_limit` 记账（构建的时间已经花掉了）。编译成功的正则按 `memory_usage()` 的堆内存估计记账，计入前后向 NFA、预筛自动机等，不只算一个 NFA。用户包 `example_ranges` 的正则（第 8 节）用同一套限额与预算；超长、语法错误或超过单条限额只告警并跳过该项，但超过单条限额的构建仍记账。

合计超过预算时，停止编译这个包在该级别的剩余正则、**撤回该包在该级别的全部规则**：报一条不带规则 ID 的 `pack_over_budget`，`field` 指向触发超额的字段。`rule check` 不通过，`rule import` 拒绝，已导入的包也不能启用（裁决 V19）。YARA 的编译依赖 worker，才有“可导入、不能启用”的例外。已经在库里的超预算包在 `rule list` 标为无效。32 MiB 是单包单级的预算，不是进程峰值内存上限，也不是跨包的总预算；L0 仍是原有的预算，放宽的任一级不能挤占它。

取值依据（Linux 测试机，release）：

- 内置包 960 条正则的编译结果合计 61,724 KiB；最大的结果是 1,383,136 字节，与构建时的单个 NFA 记账不是一回事。内置规则正则所需的 NFA 限额最高约 867 KiB（`cred.token-aws-session`），因此保留 1 MiB。按用户的 512 KiB 编译内置包的正则有 34 条被拒，所需限额在 538–866 KiB 之间：24 条是 config 包键值规则共用的值正则 `^(?P<value>[^ \t\r\n][^\r\n]{1,511})$`（Unicode 语义的取反类上的有界重复，要 538 KiB；同样的范围写成 ASCII 的 `[ -~]{1,511}` 是 56 KiB），其余 10 条是 cookie 头与几条分支多、区间长的正则。
- 编译结果不超过 256 KiB 的 887 条内置正则合计 22,096 KiB（约 21.6 MiB）；32 MiB 约是它的 1.5 倍。V6 中 471 条、每条 390 个短字面量分支的用户包记账合计约 31 MiB，可加载，解析加编译 1.8–2.0 秒，`VmHWM` 约 53 MiB；五个超预算的正则包都在 0.6 秒内被拒。同一组用例里最高的是十万词条的词典：单独起进程量时解析加编译约 0.76 秒、`VmHWM` 约 168 MiB，与正则无关。这组数据支持保留 32 MiB，并对 5 秒、256 MiB 的目标留有余量。

内置包随程序发布，由测试强制正则写法合规（第 13 节）且样例全过。对抗文本的匹配另有运行期限时测试（`ext_004_redos_patterns_finish_within_budget`）。

### 9.6 放宽规则（D122）

- **级别与范围**：L0 是只用规则时的严格命中；L1 允许带邻近键名或关键词的较弱形态；L2 再允许不带关键词的保守形态。先用于凭据类；内置 L1 识别由箭头紧邻键名的值，L2 只看独立行内 32–80 位的候选字符序列，再按熵与排除模式收窄。放宽规则必须填 `produces`，不能用 YARA、文档标签、`nested`、`bind_siblings` 或 `describes`（ADR-0054 D191）。词典合成规则与 YARA 仅在 L0；L1/L2 可以显式引用关键词词典，不改变 L0 的词典合成决策。
- **独立抽取**：默认 `compile` 相当于 `compile_with_level(..., L0)`；显式上限包含较低级。`begin` 永远只跑 L0；要跑放宽规则，另开 `begin_relaxed`，逐块喂同一份 IR，结束时传入原样的 L0 提及。一个提及 ID（区间含附加区间、实体类型相同）先保留 L0，否则保留最低放宽级别；不会用放宽候选补写严格命中的属性、置信度、绑定或统计。不同类型、不同区间的候选不在这一步合并。规则和门控按级别各自编译，运行预算分离；放宽不跨 IR 块拼接，按块、规则与命中检查时限，单元内的临时草稿与单个关键词匹配器的暂存命中分别最多 4096 条。放宽结果另设文档级候选上限；某级候选被截断时带标记，不再采用更高一级的结果；严格结果已截断时，调用方跳过放宽。放宽超时只丢弃放宽结果。
- **指纹**：只给现有包添加 L1/L2 的规则（包版本与其他包级字段不变）或新增只有放宽规则、不登记 `example_ranges` 的包，不改变原有 L0 指纹。结构摘要只覆盖该级别的规则；显式 L0 与省略等价，`example_ranges` 仍由严格层加载并跨级共享。只有放宽规则且没有示例值的包不参与 L0 指纹（旧的空包仍按原样计入），停用仅放宽的规则也不参与 L0 指纹。非 L0 的规则集指纹覆盖严格摘要、上限与各放宽层摘要。签名仍覆盖完整包，不能省略放宽规则。
- **待判断不是命中**：不混入普通提及、文档标签或图谱；判断流程见 ADR-0042 D122。模型判断是否属实，不生成值。实际启用级别和判断准入应以评测为准，不能把放宽候选的数量当作召回增量。管理命令要核对各级规则时，用 L2 编译再运行样例；普通抽取不应因此启用放宽。
- **命令与隔离存储**：命令层独立根据可用配置算上限，内部准入默认关闭，不提供生产启用开关。0 档保持旧 L0 指纹；显式启用的内部口径才把上限计入指纹。放宽扫描在严格扫描后以独立的文档预算（30 秒、最多 1,000 个候选）重读同代 IR；未完整时不用候选前缀。候选进入 `ext_relaxed_candidate`，和严格规则提及不同；模型完成判断后只有判真才进入提及层。详见 llm.md。

### 9.7 吞吐目标与回归门槛（EXT-001，D189）

- **目标**：带 1 万词条的关键词词典、全部内置包，`cargo xtask bench-extract` 单线程 ≥ 0.5 MiB/s（发布构建：`cargo run --release -p xtask -- bench-extract --dict-terms 10000`；`--mb` 取 16 或 64，2026-12-13 两档实测相近，0.64 与 0.63 MiB/s）。抽取不碰数据库，与 SQLCipher 的内存保护无关。ADR-0039 D101 第 6 点提议的单核 10 MiB/s 不再沿用。
- **改规则时**：新增或改写规则（尤其没有门控、每块都跑的规则，见第 9.4 节）之后用发布构建量一次；低于目标的改动不合并，接近目标时先找热点（`--by-pack`、`--by-rule`）。
- **CI 回归门槛（待实现）**：现在的 `bench-extract` 没有门槛参数，CI 也不跑它。以后的 PR 接上时按这一口径：给 `bench-extract` 加一个下限参数（低于下限退出码非零），在 `cargo xtask ci` 的末尾用发布构建跑一次小规模（如 `--mb 16`；它只要 xtask 与规则 crate，不要 worker）；CI 运行器比参考机慢且有噪声，门槛先取目标值的一半（0.25 MiB/s），只挡成倍的退化，0.5 MiB/s 的达标仍以参考机的复测为准。调试构建的数字不能与门槛比较。

## 10. 签名与 `clairmap.` 前缀

- 签名是 Ed25519，覆盖**去掉 `signature` 后的规则包 JSON 形态按 RFC 8785（JCS）规范化的结果**。数字按 RFC 8785 第 3.2.2.3 节（ECMAScript 的数字序列化）输出，所以带 `confidence`、`weight` 这类小数的包也能验签（`ryu-js`）；NaN 与无穷大拒绝。审计事件用的 JCS 仍不允许浮点，那是另一个入口，只有规则包验签走允许有限小数的这一个（裁决 V10）。契约里这两个字段是 `f64`，否则 TOML 里的 `0.8` 会以 `f32` 的近似值参与签名，第三方按标准 JCS 签的名对不上。
- 签名只说明来源，不改变限额，也不改变加载时的检查。验签在核心里做（复用审计模块的 JCS 实现与已有的 Ed25519 封装，`verify_strict`；规则 crate 不碰密码学）。密钥管理：官方公钥列表内嵌在程序里，M1 为空（还没有单独发布的官方包）。
- 包 ID 的 `clairmap.` 前缀留给官方：内置包随程序内嵌、不需要签名；导入的包用这个前缀而没有有效的官方签名时**拒绝导入**（`reserved_namespace`，防冒充，是本切片唯一的拒绝）。签名无效（算法不是 Ed25519、密钥不在官方公钥表里、签名值不合规或验签不通过）的包按未签名处理：照常启用，`rule list` 标“未签名”、加载时告警 `bad_signature`，`doctor` 提示（`RULE_PACK_UNSIGNED`）。
- 导入的包不能用内置包的包 ID：`rule check` 与 `rule import` 报 `schema`（字段 `id`）。编译按包 ID 去重，同名的两个包会静默丢掉其中一个。

## 11. 词典与平台注册表（EXT-001、EXT-013）

- **格式**：TOML，`*.dict.toml`，契约 `rules.dictionary`：`format_version`、`id`、`name`、`version`、`kind`、`description`、`produces` 与 `category`（`kind = keywords` 时）、`case_insensitive`、`whole_word`、`entries`（每条 `key`、可选 `value` 与属性）、`signature`。`kind` 有十种：`keywords`（关键词词典，参与匹配）、`product_alias`（产品别名）、`weak_password`（弱口令）、`sensitive_path`（敏感路径）、`region`（地区）、`public_suffix`（公共后缀）、`internal_suffix`（内网后缀）、`platform_owned`（平台自有域名）、`threat`（威胁对象）、`exclusion`（排除表）。除 `keywords` 外的词典不被规则引用，引擎只在收尾给草稿补属性与匹配键时读它们。
- **敏感路径的写法**：`key` 是路径，斜杠或反斜杠分隔、**大小写敏感**（内置词典 `case_insensitive = false`；比较时去首尾空白、反斜杠当正斜杠）；以斜杠结尾的是目录模式，按前缀比，其余是文件模式，按整串比；`*` 通配**一段目录名**（不跨段）。
- **排除表的条目**（`kind = exclusion`，`clairmap_rules::dict::exclusion`）：每条词条的属性说明怎么用。`type`（必填）是候选的实体类型代码（如 `ip`、`app_id`、`domain`、`phone`），写的是别的名字时按任意类型算；`mode` 是 `exact`（缺省，整串相等）、`prefix`、`suffix`、`glob`（`*` 匹配任意字符）；`verdict` 是 `suppress`（缺省，压掉不落库）或 `example`（保留、打示例标记）。其余属性是保留候选时附带的标注（如 `scope = special`），按 `type` 对应的类型查词表；**目前只有第一条是 `scope` 的固定取值（`public` / `private` / `special` / `doc_example` / `platform_owned` / `darknet`）时生效**，带标注的条目既不压掉也不打示例标记，别的属性名与取值不生效。内置排除表 `clairmap.exclusion`（85 条）登记三类：公共 DNS 服务的地址（`type = ip`，保留并标 `scope = special`，是仓库里唯一登记 IP 地址的地方）、系统包名（压掉）、示例手机号与占位词（`verdict = example`）。由降噪过滤器 `exclusion_table` 在抽取收尾时执行；比较的是原文（主机类不分大小写，手机号去掉分隔符与国家码后按数字比），地址与网段按规范值比。
- **平台注册表与词表**：注册表是另一个契约 `rules.platform-registry`（`registry.toml`，版本 1.0.0）：69 个平台，每个平台有代码、中文名、主机标签词、自有域名、虚构主机与标识的格式（17 种）。对上的 `access_key` 补 `provider` 与 `id_kind`，对上的 `app_id` 补 `platform` 与 `id_kind`；主机类提及（域名、URL、服务、邮箱）的主机落在词典 `clairmap.platform-owned` 或注册表的自有域名里（取最长后缀）、或主机的某一段等于注册表的主机标签词时带 `scope = platform_owned` 与 `platform`。词表是契约 `rules.vocabulary`（`vocab.toml`，版本 1.2.0）：属性名、取值与标签，词表之外只告警（第 9.2 节）。
- **内置词典的内容**（`crates/clairmap-rules/data/dict/`，九个文件）：公共后缀 10,119 条（Public Suffix List 全表，ICANN 与 PRIVATE 两部分；MPL-2.0，许可证头原样保留，许可的核对记在待办里）、弱口令 1,995（档位 `top100` / `common` / `cn_common` / `vendor_default`）、敏感路径 630、产品别名 346、平台自有域名 99、威胁对象 86、地区 34（省级代码）、内网后缀 11、排除表 85。除公共后缀外都是事实性数据。
- **引用与匹配**：关键词规则用 `Matcher::Keywords.dictionary` 引用词典而不内联词条；没被任何规则引用的 `keywords` 词典由引擎合成一条关键词规则，引用写作 `dict/<词典 ID>`（停用它也用这个引用）。两级先按 ID 合并，每个关键词词典合成一条规则，进同一组分片的门控自动机（不是“全局与项目各一个自动机”）。
- **位置与层级**：内置词典与注册表在 `crates/clairmap-rules/data/`，内嵌进程序；全局的用户词典存全局库 `ext_dictionary`，项目级的存项目库 `ext_project_dict`（都在加密库里，不落明文文件；项目词典常含客户的系统名与人名）。装配时内置、全局、项目三层合并：**同一 ID 只留版本最高的一份；版本相同时项目层生效**（层级更具体的那一份赢；项目层可以压过全局层与内置的同版本词典）。被停用或加载失败的词典不参与。
- **命令**（command-api.md 第 14 节）：`dict list` 列三层里生效的那一版；`dict import <文件> [--to-project]` 导入到全局层，或当前项目的项目层（同 ID 覆盖，已删除的复活）；`dict remove <词典 ID> [--from-project]` 打墓碑，本来就没有时也照常成功（`removed = false`）。`--to-project` / `--from-project` 是开关（`--project` 已是每个命令选项目的参数，ARC-007 按参数类型派生命令行）。
- **加载上限与检查**（用户词典）：文件 ≤ 8 MiB、词条 ≤ 50 万个、单个词条 ≤ 256 字节；`keywords` 词典的词条另受关键词规则的关键词数上限约束（第 9.5 节）。与规则包一样分两层：词典级（大小、语法、Schema、格式版本、ID 形态）不过则整个词典不导入；词条级有问题的那一条不进索引并在报告里给出。只告警的：重复的词条（复用 `duplicate_rule`）、词表之外的属性名与取值（EXT-013 的拼写错误）、`keywords` 以外的词典写了 `produces` / `category`、`keywords` 词典没写 `produces`（合成规则没有产出类型也没有标签）、`keywords` 词条带 `value`（合成规则不用它）。装配时加载失败的导入词典被跳过，`doctor` 沿用 `RULE_PACK_INVALID`（说明里写明是词典），`dict list` 里它的词条数是 0。
- **签名、前缀与更新**：签名规则与规则包相同（第 10 节）；`clairmap.` 前缀而没有有效的官方签名时 `dict import` 拒绝（`DENIED`）。内置的随程序版本更新；用户导入新版本覆盖旧版本，删除打墓碑。导入与删除改变规则集指纹：`extract status` 提示有文档按旧规则集抽取。导入与删除都记 `rule_change` 审计——全局层的记在全局链，项目层的记在**项目链**（与写入同一个事务；log-events.md 第 3 节）。
- **只产出匹配键与合并建议，不进 ID**：`clairmap_rules::dict::match_keys` 是纯函数，给出产品键（产品别名的规范名）、平台代码、可注册域名、内网后缀等匹配键；引擎只在收尾草稿时读注册表加属性（`Dictionaries::annotate`）。合并建议由切片 9 计算并只作为候选进审核队列（ERS-008）。规范值与提及 ID 的计算不读任何词典。
- 冻结小表（命名空间前缀、秘密查询键等）属于契约（ontology.md 2.6），不在词典里。公共后缀表的数据（MPL-2.0）随词典分发，原样保留许可证头；规范值不依赖它（裁决 V6）。

## 12. 内置规则包的布局、分发与用户包

- **布局**：按领域一个文件，放在 `crates/clairmap-rules/packs/<包 ID>.rules.toml`，共 13 个包：`clairmap.network`、`clairmap.identity`、`clairmap.finance`、`clairmap.credential`、`clairmap.org`、`clairmap.web`、`clairmap.mobile`、`clairmap.system`、`clairmap.cloud`、`clairmap.device`、`clairmap.config`、`clairmap.examples`、`clairmap.preview`。包 ID 就是文件名去掉 `.rules.toml`，`format_version = 1`、版本 `1.0.0` 起、不带签名（测试强制）。
- **分发**：`include_str!` 内嵌进程序，随程序版本发布；规则集组成有变化才改指纹（第 9.6 节），旧结果不自动重跑（EXT-010 在 M2），`extract status` 与 `doctor` 提醒有文档按旧规则集抽取。内置规则可以用 `rule disable` 停用（整包或单条，记在全局库的 `ext_rule_override`）。
- **内容（切片 8 结束时）**：13 个包里 12 个有规则，共 471 条规则（`network` 16、`identity` 13、`finance` 1、`credential` 164、`org` 1、`web` 27、`mobile` 41、`system` 73、`cloud` 9、`device` 35、`config` 43、`preview` 48），启用 423 条，每条至少一正一负样例（8b 的七个包每条至少两正两负）；产出 M1 新增的 9 个类型（service、web_path、app_id、mini_program、official_account、social_account、mobile_app、public_key、filing_number）与 8a 的 15 个类型。person、account、host、organization、business_system、department、certificate 七个类型只有带确定性线索的规则（键名、表头、同行标签、解析器给出的元数据；共 48 条，在 `system`、`config`、`device` 包里），自造语料上召回 1%–32%；表格的表头或行上下文、键路径取值进了引擎之后再补。`clairmap.preview` 装 M2 / M3+ 类型的预备规则，规则逐条写 `enabled = false`（契约没有包级的 `enabled`），样例照跑。`clairmap.examples` 零条规则，只登记 `example_ranges`（第 8 节）。
- **数据文件**同在 `crates/clairmap-rules/`：`data/vocab.toml`（词表）、`data/registry.toml`（平台注册表）、`data/dict/<词典 ID>.dict.toml`（词典）；黄金样例在 `golden/`（`canon-v1.jsonl`、`canon-preview.jsonl`、`mention-id-v1.jsonl`）。样例与测试里的值一律用虚构值或文档保留段（testdata/README.md），不照抄别的规则仓库与语料。
- **用户包**：`rule check <文件>` 只读地检查（解析、加载时检查、与内置包一起编译、跑样例、签名状态；报告只有问题代码与位置、样例失败的位置、`ungated_rules`）；`rule import <文件>` 检查通过后写入全局库（同 ID 覆盖，至多 64 个），样例有失败的包照常导入但停用；`rule enable` / `rule disable` 改整包或单条规则的启停；`rule list`、`rule show`、`rule test` 查看。写命令都在同一个事务里写库并记 `rule_change` 审计。没有删除导入包的命令：不用的包停用即可。
- **改了内置包之后**：`cargo test -p clairmap-rules` 与 `cargo xtask eval-extract --check --no-ocr`（`cargo xtask ci` 的一步）会挡住样例失败与指标下降；指标合理地变了就重写评测基线（`cargo xtask eval-extract --write-baseline --no-ocr`，用生产形态的 worker）并提交 `testdata/eval/extract-baseline.json`。

## 13. 写规则时容易踩的地方

内置包与用户包一样要守的（除非另注）：

1. **正则按 ASCII 写法**（裁决 V2；实测 103 条典型规则对 16 MiB 中英混合文本，自然写法 0.6 MB/s，ASCII 写法 10.5 MB/s；Unicode 的 `\b` 在中文里既慢又漏，“IP是10.0.0.1，端口”匹配不到）：词边界写 `(?-u:\b)`，数字写 `[0-9]`，单词字符写 `[0-9A-Za-z_]`，空白写 `[ \t]` 或 `(?-u:\s)`；需要中文时显式写 `\p{Han}` 这类具体的类。中文语境里的边界不要靠 `\b`，用前后字符类的显式排除，如 `(?:^|[^0-9.])` 与 `(?:[^0-9.]|$)`，再用捕获组取值。
2. **加载时按语法树检查写法**（`regex-syntax` 的 HIR 与 AST，不做字符串匹配）：Unicode 语义的 `\b` / `\B`（含 `\<`、`\>` 一族）是**错误**，内置包与用户包一样，该规则不加载（`regex_unicode_boundary`）；Unicode 语义的 `\d`、`\w`、`\s`（没有关掉 Unicode 的 Perl 类，含取反）与不带上界的 `.*` / `.+`，用户包告警、内置包错误（`regex_unicode_class`、`regex_unbounded_repeat`）；显式的 `\p{…}` 类不告警。
3. **不带上界的重复只判任意字符**（裁决 V11）：`.*`、`.+`、`{n,}`，以及与点号等价的字符类（`[^\n]*`、`[\s\S]*`）才算；`[^ <>"]+`、`[0-9A-Za-z]+` 这类具体字符类上的 `+`、`*` 不判。PEM 私钥正文不能用任意字符类（内置包里是加载错误），写成明确的字符集，如 `[0-9A-Za-z+/=:,\- \t\r\n]*?`；长度由规则的 `max_len` 管。
4. **规则级字段写在 `[rules.matcher]` 之前**：TOML 的表头之后键属于那张表，写在后面的规则级字段要么归进匹配器、要么归进别的表。匹配器拒绝不认识的字段（裁决 V15）：把 `exclude`、`validators`、`context` 这类规则级字段误写进 `[rules.matcher]` 现在是加载错误 `schema`，不再静默忽略。同理，包级字段（含 `[[example_ranges]]`）要写在第一个 `[[rules]]` 之前，否则会归到最后一条规则里、按未知字段拒绝。
5. **样例写 `[[rules.examples.positive]]` / `[[rules.examples.negative]]`**；`example_ranges` 的每一项写 `type =`。样例值现场编（虚构值或文档保留段），不照抄别的规则仓库与语料里的值；正样例要能被**这条规则单独**命中，`expect` 是抽取值而不是整行。
6. **没有环视**：要挡“紧贴标识符的数字串”这类误报，把前后缀并进抽取值再用 `exclude` 丢掉（裁决 V15 的写法约定）；银行卡首位限 2–6；账号词要自成一词。每条收紧都要带负样例。
7. **给宽形态的规则加 `context.required` 或前后缀字面量**：没有任何必需字面量的规则（纯字符类的 IPv6、十六进制摘要、云密钥）每个块都要跑，规则多了会拖慢抽取；`rule check` 的 `ungated_rules` 列出它们。
8. `max_len` 缺省 2048、上限 65536，跨块拼接的长度上限也是它；基本字符串里的反斜杠要双写，优先用字面量字符串。
9. **ID 只认小写**：包 ID 是反向域名（只含小写字母、数字与连字符），规则 ID 只含小写字母、数字与 `. _ -`；`clairmap.` 前缀是保留的命名空间。
10. **类型约定**（裁决 V12）：`service` 必须有端口——只有主机的值（如 `https://example.com`）规范化返回不合法，这类值由规则产出 `url`（或 `domain`、`ip`），不要产出 `service`；账号原文自带 `@系统` 时，`@` 后面是全局主机键（IP 或 FQDN）的，引擎把它当系统标识（原文写明的优先于近邻锚点）。`vulnerability` 只认 CVE / CNVD / CNNVD，GHSA、CWE 形态不产出（该类型在 M2，M1 的内置包不写这类规则）。
11. 校验器与 `produces`、嵌套类型与主提及的相容性按第 5 节与 ontology.md 第 4 节的表检查，不相容是加载错误；只打标签的规则不设 `produces`。
12. `rule test --text` 对键值规则按 `键 = 值` 运行（文本能拆出键与值时）；多行的键值样例每行一块。

## 后续草案

[D171 字段匹配与 D172 关系证据](structured-extraction.md#规则与仲裁)拟扩充键值匹配的结构输入与同记录关系证据，涉及第 4、5、7、9 节。

风险规则包（契约 `risk.pack`，`*.risk.toml`）是另一种格式：输入是实体、关系与资料结构而不是文本，每条规则选一个内置检测器并给参数、名单、严重度与处置文本，见 [findings.md](findings.md) 第 7 节（ADR-0053 D183）。两层加载检查、签名与 `clairmap.` 前缀、用户包的检查、导入与启停沿用本规范第 9、10、12 节的做法。
