# 规则包规范 v1（初稿）

> 对应需求：EXT-001–EXT-006、EXT-008、EXT-011、EXT-012；决策：D27（ADR-0030）、D28（ADR-0031）。Schema：`rules.pack`。

## 1. 文件格式

规则包用 TOML 编写（文件扩展名 `.rules.toml`），解析后按 `rules.pack` Schema 校验，拒绝未知字段。正则放在 TOML 字面量字符串（`'...'` 或 `'''...'''`）中，免去转义。

```toml
format_version = 1
id = "clairmap.builtin.credentials"
name = "内置凭据规则"
version = "1.0.0"

[[rules]]
id = "cred.password-assignment"
name = "口令赋值"
category = "credential"
severity = "high"
produces = "credential"
exclude = ['^\$\{[^}]+\}$', '^\*+$']

[rules.matcher]
type = "regex"
pattern = '''(?i)(?:password|passwd|pwd|口令|密码)\s*[:=：]\s*(?P<value>[^\s'"]{4,64})'''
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
| `format_version` | 规则包格式版本，当前为 1 |
| `id` | 反向域名形式的唯一 ID |
| `name`、`version`、`description` | 名称、语义化版本、说明 |
| `rules` | 规则列表；规则 ID 在包内唯一，全局引用写作 `<包 ID>/<规则 ID>` |
| `example_ranges` | 可选。示例值与文档保留段：官方示例值与标准文档保留段，命中时打 `example` 标签并降置信度，见第 8 节 |
| `signature` | 官方规则包的签名（Ed25519，对规则包 JSON 形式的 JCS 规范化结果签名） |

## 3. 规则字段

| 字段 | 说明 |
|---|---|
| `id`、`name` | 规则 ID 与名称 |
| `category` | `network`、`identity`、`finance`、`credential`、`organization`、`web`、`mobile`、`system`、`cloud`、`device`、`compliance`、`privacy`、`classification`、`custom`；新增类别的含义见本节末 |
| `severity` | `info`、`low`、`medium`、`high`、`critical` |
| `produces` | 产出的实体类型（见 ontology.md）；YARA 分类规则可不填 |
| `tags` | 命中时给文件或块打的标签 |
| `matcher` | 匹配器（第 4 节） |
| `validators` | 校验器（第 5 节），全部通过才算命中 |
| `context` | 上下文：命中位置前后 `window` 字节内的词。`required` 是必需词，至少出现一个才算命中；`keywords` 是加权词，出现任一个时置信度加 `weight`；两者并存，至少填一项（第 7 节） |
| `attributes` | 可选。命中的提及上附加的属性，值是静态值或取自命名捕获组（第 7 节） |
| `nested` | 可选。一次命中同时产出的嵌套提及，`produces` 仍是单值（第 7 节） |
| `bind_siblings` | 可选。结构化配置里的同级键路径绑定（第 7 节） |
| `exclude` | 排除模式（正则），匹配到抽取值时丢弃该命中，用于去掉占位符、示例值等（EXT-008） |
| `examples` | 正样例与负样例（第 6 节） |
| `enabled` | 是否默认启用，默认为是 |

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

| `type` | 说明 |
|---|---|
| `keywords` | 多模式关键词匹配（Aho-Corasick）。`terms` 为词表；`case_insensitive` 忽略大小写；`whole_word` 要求 ASCII 词边界 |
| `regex` | Rust `regex` 语法：线性时间，不支持回溯引用与环视（EXT-004）。`value_group` 指定作为抽取值的命名捕获组，缺省取整个匹配 |
| `yara` | YARA-X 规则源码，用于文件与内容分类，产出标签（EXT-003） |

## 5. 校验器

| 名称 | 校验内容 |
|---|---|
| `luhn` | 银行卡号 Luhn 校验 |
| `id_card` | 居民身份证号校验位（GB 11643）与出生日期合法性 |
| `uscc` | 统一社会信用代码校验位（GB 32100） |
| `ipv4` / `ipv6` | 地址合法性；排除形似 IP 的版本号由降噪规则处理（EXT-008） |
| `domain` | 标签长度与字符合法、顶级域存在 |
| `email`、`url`、`mac`、`phone` | 格式合法；`phone` 校验中国大陆手机号段 |

## 6. 样例

- 内置规则每条至少一个正样例、一个负样例；`expect` 给出期望抽取到的值。
- CI 运行全部样例（EXT-005）：正样例必须命中且抽取值等于 `expect`，负样例必须不命中。
- 自定义规则（EXT-011）保存前自动运行样例，样例失败的规则不能启用；没有样例时给出警告。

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

`required` 与 `keywords` 共用 `window`（字节），至少填一项；填了 `keywords` 就要写 `weight`（大于 0），只填 `required` 时 `weight` 可省略。包名、QQ 号、IMEI、十六进制摘要、远程控制码、`web_path` 这类形态宽松、容易误报的规则，用 `required` 收窄。

### 7.2 `attributes`

```toml
[[rules.attributes]]
name = "credential_kind"
value = "app_secret"          # 静态值

[[rules.attributes]]
name = "platform"
group = "platform"            # 取自命名捕获组
```

每项的 `value` 与 `group` 恰好填一个。属性写入提及的 `attributes`（ontology.md 第 5 节）。属性名与取值词表（ontology.md 2.4）是规则包数据，不进 Schema 枚举。

### 7.3 `nested`：嵌套提及

一次命中除主提及（类型由 `produces` 给出）外，再产出若干类型不同的嵌套提及。嵌套提及的区间取自命名捕获组，`parent` 记主提及，遮挡与导出按 span 级处理（SEC-012、RPT-001）。

| 字段 | 说明 |
|---|---|
| `type` | 嵌套提及的实体类型 |
| `group` | 取自哪个命名捕获组 |
| `relation` | 与主提及的关系：`part_of`（嵌套提及 → 主提及，如 URL 里的令牌、连接串里的口令）、`points_to`（主提及 → 嵌套提及，如连接串指向的服务与库）、`served_by`（主提及 → 嵌套提及，如 URL 由其主机端口对应的服务提供） |
| `attributes` | 可选，嵌套提及上附加的属性，写法同 7.2，如 `derived` |

```toml
[[rules]]
id = "conn.jdbc-url"
name = "JDBC 连接串"
category = "credential"
severity = "high"
produces = "connection_string"

[rules.matcher]
type = "regex"
pattern = '''jdbc:(?P<driver>[a-z0-9]+)://(?P<hostport>[^/\s?]+)/(?P<db>\w+)'''

[rules.context]
required = ["jdbc", "datasource"]
window = 120

[[rules.nested]]
type = "service"
group = "hostport"
relation = "points_to"

[[rules.nested.attributes]]
name = "derived"
value = "true"

[[rules.nested]]
type = "database"
group = "db"
relation = "points_to"
```

同一区间的多类型候选与嵌套提及的仲裁规则见 ontology.md 2.1 第 9 条与 EXT-012。

### 7.4 `bind_siblings`：同级键路径绑定

在结构化配置（properties、YAML、JSON、TOML、XML）里，命中的键与共享同一上级路径的同级键组成一个整体：命中 `spring.datasource.url` 时，同级的 `username`、`password` 指 `spring.datasource.username`、`spring.datasource.password`。

| 字段 | 说明 |
|---|---|
| `key` | 同级键名，不含上级路径 |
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

## 8. 示例值与文档保留段

`example_ranges` 是规则包级的可选列表，登记两类取值（ontology.md 2.5，ADR-0031）：

- 官方示例值：官方文档公布的单个示例，如 AWS 官方示例 AccessKey `AKIAIOSFODNN7EXAMPLE`、银行卡组织公开的测试卡号；
- 标准文档保留段：标准保留、不会指向真实对象的一段取值，如 RFC 5737 文档地址段、保留域名后缀 `.example`。

规范值命中某一项时，提及打 `example` 标签并降低置信度，不丢弃（EXT-008）：示例值与占位符常出现在文档、教程与配置模板里，仍须能被命中并让使用者看到。校验器不因 `example_ranges` 放宽：测试数据按真实格式与真实号段生成（D28），与真实资料走同一条校验路径，生产校验器不为测试数据开口子；带旧版标记段的值（2099 年份、`7e57`、TAC 00 等）格式有效，照常通过校验。

| 字段 | 说明 |
|---|---|
| `type` | 适用的实体类型 |
| `method` | 匹配方式：`prefix`（规范值以 `value` 开头）、`suffix`（以 `value` 结尾）、`cidr`（落在 CIDR `value` 内，只用于 `ip` 与 `cidr`）、`regex`（Rust `regex` 语法，对规范值整串匹配）、`exact`（与 `value` 完全相同，用于单个示例值） |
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

## 9. 待 M1 定稿

- 关键词词表引用全局与项目两级词典的方式（EXT-001、EXT-013）；词典与平台注册表的文件格式与更新机制。
- 置信度的基准值与加权上限。
- 规则包签名的密钥管理方式。
- 校验器随类型所在阶段追加到 `Validator` 枚举（ontology.md 2.1 第 10 条）：`port`、`web_path`、`imei`、`imsi`、`iccid`、`mrz`、`plate`、`vin`、`iban`、`base58check`、`bech32`、`eip55`、`bip39`、`bitlocker`、`cve`、`icp_province`、`purl`、`ssh_pubkey`、`spki`、`jwt`、`uuid`、`base32`、`base64`、`admin_division`、`platform_id`；`example_ranges` 不改变任何校验器的判定，命中示例值或文档保留段只影响 `example` 标签与置信度（EXT-008）。
- 规则包加载时的校验：`context` 的 `keywords` 与 `required` 至少填一项、`weight` 与 `keywords` 的配合；`attributes` 的 `value` 与 `group` 恰好填一个；`group` 与 `value_group`、`nested` 引用的捕获组存在；属性词表登记文件（每类型允许的属性名与取值），对未知取值告警，`credential_kind` 拼写错误不得静默失效。
- 同一区间多类型候选的仲裁在实体推导阶段按规则版本进行（EXT-012）：键名与上下文关键词的权重来源、`bind_siblings` 在各结构化格式里如何取键路径，均在 M1 随规则引擎定稿。
