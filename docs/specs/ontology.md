# 实体本体规范 v1（初稿）

> 对应需求：ERS-001–ERS-006、ERS-010、EXT-005–EXT-008、EXT-012、EXT-013、GRF-001、GRF-002、GRF-009、LLM-004；决策：Q3（ADR-0019）、D27（ADR-0030）、D28（ADR-0031）、D191–D196（ADR-0054，跨文件关联账号与口令）。Schema：`ontology.mention`、`ontology.entity`、`ontology.relation`、`ontology.decision-op`。

## 1. 三层数据

- **事实**：文件、块、提及。不可变，使用确定性 ID。
- **决定**：合并、拆分、确认、驳回、别名、属性修改，写入操作日志（切片 9 采用 `ers.decision-envelope`；既有 `ontology.decision-op` v1 保留，ADR-0045 D151/D154）。
- **结论**：实体、关系、发现。由"事实 + 决定 + 规则版本"推导，可重算。

## 2. 实体类型

> 本节在原 22 个类型的基础上扩充到 62 个（新增 40 个）。设计目标：覆盖安全服务资料里会出现的资产、应用、凭据、人员、事件与合规对象，端口、网站目录、APP、公众号、小程序都有明确类型；每个类型都能由规则、模型或人工录入识别；同一个东西只有一个类型。

### 2.1 建模原则

1. **实体与属性**：满足以下四项中的至少三项才建实体，否则是属性。(1) 在文本里是可独立定位的离散值；(2) 跨文档能当连接键，或回答「这是什么资产」；(3) 有独立的风险或合规意义；(4) 有明确的规范化与校验方式。性别、年龄、版本号、状态码、裸端口号、CWE 编号等是属性。
2. **同一个东西只有一个类型**：地址（url、domain、UNC、s3://、jdbc:）是载体，被寻址的对象（业务系统、端口服务、文件共享、对象存储桶、代码仓库）是另一回事，二者用 `has_endpoint`、`connects_to` 连接。同一区间可同时有两个类型的候选提及（提及 ID 含类型），但每个类型只代表一件事。
3. **软实体加强标识**：名称有歧义的对象是软实体，其强标识是独立的确定性实体，用 `identified_by` 连接：organization ↔ uscc、mobile_app ↔ app_id、host ↔ device_serial / public_key / cloud_resource。共享 IP、共享路径、共享商户号、共享签名证书、同一开放平台主体都不是合并的充分条件（ERS-006）。
4. **命名空间值**：写作 `<命名空间>:<标识>`。命名空间前缀表见 2.6，冻结、只追加，不设兜底前缀；平台注册表的格式细节是规则包数据。
5. **规范值是纯函数**：确定性 ID = HMAC(项目 ID 密钥, "entity" ‖ 类型 ‖ canon_v ‖ 规范值)。规范值不依赖词典、不依赖项目状态、不依赖其他文档；影响规范值的小表写入 2.6 并冻结。词典（产品、地址、同义词）只产出**匹配键**与**合并建议**，不进 ID。冻结后禁止改名、删除与改规范化规则，需要变化时升 canon_v 或新增类型。
6. **作用域**：需要作用域的类型（account、service、web_path、file_path、file_share、user_group、cloud_resource）在作用域无法确定时，规范值整体加前缀 `?doc:<document_id>#`，因此不跨文档自动合并由构造保证，之后靠关系与 merge 收敛。短主机名、localhost、loopback、0.0.0.0、通配地址不能作全局主机键（`host_key()` 见 2.6）。
7. **锚定软实体**：规则凭强标识（app_id、DNS 域名、威胁对象名称原文）从结构化来源创建软实体时，ID = HMAC(项目 ID 密钥, "soft" ‖ 类型 ‖ canon_v ‖ 锚点规范值)，两端对同一份资料得到同一个 ID；人工与模型创建用 UUIDv7；多个锚点用 merge 收敛。适用：mobile_app、mini_program、official_account、ad_domain、threat_entity。
8. **秘密与遮挡**：`秘` 列为「是」的类型整体遮挡（SEC-012、RPT-001）。复合值里被嵌套的 secret 提及（url 的 userinfo 与秘密查询值）在 raw、证据窗口、导出里按 span 级遮挡；webhook 与 connection_string 整条遮挡。低熵码（cvv、pin、静态验证码的短数字）只保留提及，不升格为实体。
9. **候选与仲裁**：抽取阶段保留同一区间的全部候选提及，仲裁在实体推导阶段由规则版本决定，可重算。掩码值（138****1234）不建实体，记为提及属性 partial。
10. **阶段**：表示该类型的规则与抽取在哪个阶段落地。M1 为本阶段；M2 为下一阶段；M3+ 为 M3 及以后，此前只在规则包里预备规则与单元样例，不进内置规则包 v1（EXT-006）。类型代码现在全部占位，不设 `unknown` 或 `other` 类型。

### 2.2 类型总表

「ID」列：确定性＝按规范值派生；随机＝UUIDv7 加别名收敛（锚定创建见 2.1 第 7 条）。「秘」列：是否秘密值。

#### 网络与 Web 资产

| 类型 | 中文 | ID | 规范值 | 秘 | 阶段 |
|---|---|---|---|---|---|
| `ip` | IP 地址 | 确定性 | IPv4 去前导零；IPv6 按 RFC 5952 压缩小写；映射地址转 IPv4；去 zone | — | M1 |
| `cidr` | 网段 / IP 范围 | 确定性 | 主机位清零写成「网络地址/前缀长度」；无法对齐的范围写成「起始IP-结束IP」；单地址转 ip | — | M1 |
| `domain` | 域名 | 确定性 | 小写；去末尾的点；IDN 转 A-label；保留前导 `*.`；标签首尾是连字符的、A 标签解码后仍是 `xn--` 开头的不是合法域名 | — | M1 |
| `url` | URL | 确定性 | scheme 与主机小写；去默认端口与片段；空路径补 `/`；去 userinfo；秘密查询值替换为 `*`；删掉跟踪参数（2.6），删光后不带 `?` | — | M1 |
| `mac` | MAC 地址 | 确定性 | 小写，冒号分隔 | — | M1 |
| `service` | 端口服务 | 确定性 | `<host_key>:<port>/<proto>`，IPv6 加方括号，proto 缺省 tcp | — | M1 |
| `web_path` | 网站目录 / Web 路径（含 API） | 确定性 | `<site_key>#<path>`，路径经 normalize_path，模板参数统一为 `{}` | — | M1 |
| `asn` | 自治系统号 | 确定性 | `AS<十进制>` | — | M3+ |
| `wifi` | 无线网络（SSID） | 随机 | 匹配键为 SSID（NFC，保留大小写） | — | M3+ |
| `network_zone` | 网络区域 / 安全域 | 随机 | 无；匹配键为区域名归一键 | — | M2 |

#### 移动与互联网应用

| 类型 | 中文 | ID | 规范值 | 秘 | 阶段 |
|---|---|---|---|---|---|
| `mobile_app` | APP | 随机（可锚定） | 匹配键：app_id 与名称归一键 | — | M1 |
| `mini_program` | 小程序（含快应用、元服务、平台内应用） | 随机（可锚定） | 匹配键：app_id | — | M1 |
| `official_account` | 公众号（含各平台官方号） | 随机（可锚定） | 匹配键：app_id（gh_、AppID、__biz） | — | M1 |
| `app_id` | 应用与开放平台标识 | 确定性 | `<命名空间>:<标识>`，如 `android:<包名>`、`wechat:wx…` | — | M1 |
| `chat_group` | 群聊 | 确定性 | `<平台>:<群 ID>` | — | M2 |

#### 主机、设备与场所

| 类型 | 中文 | ID | 规范值 | 秘 | 阶段 |
|---|---|---|---|---|---|
| `host` | 主机 | 随机 | 别名承载主机名、FQDN、云实例 ID、资产编号 | — | M1 |
| `device_serial` | 设备序列号与资产编号 | 确定性 | `<kind>:<值>`，kind 为 serial、service_tag、smbios_uuid、asset_tag、terminal_id、gb28181_id、device_id | — | M2 |
| `remote_access_id` | 远程控制设备标识 | 确定性 | `<工具>:<数字>` | — | M2 |
| `mobile_device_id` | 移动终端与 SIM 标识 | 确定性 | `<kind>:<值>`，kind 为 imei、imsi、iccid、meid、idfa、idfv、gaid、oaid、android_id、udid | — | M2 |
| `facility` | 机房与场所 | 随机 | 无；层级用 `located_at` | — | M3+ |

#### 系统与软件

| 类型 | 中文 | ID | 规范值 | 秘 | 阶段 |
|---|---|---|---|---|---|
| `business_system` | 业务系统 | 随机 | 无 | — | M1 |
| `product` | 产品与版本 | 确定性 | `<名称原文规范化>[@<版本>]`；依赖库用 `pkg:` purl | — | M2 |
| `database` | 数据库与库名 | 随机 | 无；经 `contains` 绑定到 service | — | M2 |
| `file_share` | 文件共享 | 确定性 | `<协议>://<host_key>/<共享名>` | — | M2 |
| `file_path` | 服务器文件路径 | 确定性 | `<host_key>:<路径>` | — | M3+ |
| `code_repo` | 代码仓库 | 确定性 | `<host_key>/<组织路径>/<仓库名>` 小写，去 `.git` | — | M2 |
| `container_image` | 容器镜像 | 确定性 | `<registry>/<repo>:<tag>` 或 `@sha256:<hex>` | — | M3+ |
| `file_hash` | 文件哈希 | 确定性 | `<算法>:<小写十六进制>` | — | M3+ |
| `data_asset` | 数据资产 / 数据集 | 随机 | 无；匹配键为归一名称加所属系统 | — | M3+ |

#### 云与基础设施

| 类型 | 中文 | ID | 规范值 | 秘 | 阶段 |
|---|---|---|---|---|---|
| `cloud_account` | 云账号与租户 | 确定性 | `<provider>:<scope_kind>:<id>` | — | M2 |
| `cloud_resource` | 云资源标识 / ARN | 确定性 | `<provider>:<kind>:<id>` | — | M2 |
| `object_bucket` | 对象存储桶 | 确定性 | `<provider>:<桶名>` 小写 | — | M2 |
| `k8s_cluster` | Kubernetes 集群 | 随机 | 无 | — | M3+ |

#### 身份与权限

| 类型 | 中文 | ID | 规范值 | 秘 | 阶段 |
|---|---|---|---|---|---|
| `account` | 账号 | 确定性 | `用户名@系统标识`；系统标识为 host_key、`host:port/tcp`、`ad:`、`app:`、`repo:`、`cloud:` | — | M1 |
| `user_group` | 用户组与角色 | 确定性 | `组名@范围` | — | M2 |
| `ad_domain` | 目录域与工作组 | 随机（可锚定） | 无；NetBIOS 名、DNS 名、Realm 作别名 | — | M2 |

#### 凭据与密钥

| 类型 | 中文 | ID | 规范值 | 秘 | 阶段 |
|---|---|---|---|---|---|
| `credential` | 口令、令牌与其他静态秘密 | 确定性 | 原值，只去首尾空白、外层引号、Bearer 前缀；细分靠 `credential_kind` | 是 | M1 |
| `private_key` | 私钥 | 确定性 | 公钥指纹：`SHA256:<base64>`（SSH 线路格式），不可表示者 `spki:<hex>`，不可推出公钥者 `blob:<hex>`。WireGuard 用下文的项目内 HMAC 规范值 | 是 | M1 |
| `public_key` | 公钥 / 主机密钥 | 确定性 | 同 `private_key` 的指纹公式；仅见 MD5 指纹时 `md5:<hex>` | — | M1 |
| `access_key` | 访问密钥（云 AK 与第三方 API Key） | 确定性 | AccessKey ID 或 API Key 原值 | 是 | M1 |
| `connection_string` | 连接串 | 确定性 | 原值，只去首尾空白 | 是 | M1 |
| `password_hash` | 口令哈希 | 确定性 | 十六进制转小写；`$` 前缀类原值 | 是 | M1 |
| `certificate` | 证书 | 确定性 | `sha256:<DER 的 SHA-256>`；仅见旧摘要时 `sha1:` 或 `md5:` | — | M1 |
| `webhook` | 机器人 Webhook 地址 | 确定性 | 规范化 URL，令牌原样保留，整条遮挡 | 是 | M2 |

#### 组织与人员

| 类型 | 中文 | ID | 规范值 | 秘 | 阶段 |
|---|---|---|---|---|---|
| `person` | 人员 | 随机 | 无；姓名与别名 | — | M1 |
| `organization` | 组织 | 随机 | 无；全半角、后缀归一只用于消解 | — | M1 |
| `department` | 部门 | 随机 | 无；须绑定所属组织 | — | M1 |
| `uscc` | 统一社会信用代码 | 确定性 | 大写，校验位按 GB 32100 | — | M1 |

#### 个人身份信息

| 类型 | 中文 | ID | 规范值 | 秘 | 阶段 |
|---|---|---|---|---|---|
| `phone` | 电话号码 | 确定性 | 先折叠全角、去分隔符、截去分机；大陆手机转 `+86` 加 11 位，大陆座机带区号转 `+86` 加去前导 0 的区号与本地号码，带 `+` 或 `00` 前缀的按 E.164；短号码 `sc:<数字>`；没有区号的座机没有规范值 | — | M1 |
| `email` | 邮箱 | 确定性 | 域名部分按 domain 规范化，本地部分原样 | — | M1 |
| `id_card` | 公民身份号码 | 确定性 | 先去掉数字之间的半角空格与 `-`（分组写法），再按 18 位核对、末位 X 大写；15 位转 18 位 | — | M1 |
| `id_document` | 其他证件号（护照、通行证、军警证件） | 确定性 | `<kind>:<号码>`；护照 `passport:<国家码>:<号码>` | — | M2 |
| `social_account` | 社交与即时通讯账号 | 确定性 | `<平台>:<标识>` | — | M1 |
| `member_no` | 机构内编号（工号、学号、病历号、客户号、社保与公积金号、单据号） | 确定性 | `<kind>#<号码>` | — | M2 |
| `vehicle_id` | 车辆标识（车牌、车架号） | 确定性 | `plate:<号牌>` 或 `vin:<17 位>` | — | M3+ |
| `address` | 地址 | 确定性 | NFKC、去空白标点、汉字数字转阿拉伯数字的整串，不做词典补全 | — | M3+ |

#### 金融

| 类型 | 中文 | ID | 规范值 | 秘 | 阶段 |
|---|---|---|---|---|---|
| `bank_card` | 银行卡号 | 确定性 | 去空格与连字符；仅 PAN | — | M1 |
| `financial_account` | 金融账户号（银行账号、证券账户、钱包地址） | 确定性 | `<kind>:<号码>`，kind 为 bank、iban、sec_holder、sec_fund、crypto:<链> | — | M2 |

#### 漏洞、事件与合规

| 类型 | 中文 | ID | 规范值 | 秘 | 阶段 |
|---|---|---|---|---|---|
| `vulnerability` | 漏洞编号 | 确定性 | 大写，如 `CVE-2021-44228`、`CNVD-…`、`CNNVD-…` | — | M2 |
| `reported_issue` | 已报告的安全问题与事件 | 随机 | 无；匹配键为报告内编号或归一名称加对象 | — | M2 |
| `threat_entity` | 威胁对象（恶意软件、攻击工具、威胁组织） | 随机（可锚定） | 锚点 `<kind>:<名称原文 NFKC 小写>` | — | M3+ |
| `filing_number` | 备案与许可编号 | 确定性 | `<体系>:<编号>`，体系为 icp、psb、telecom_license、mlps、softcopyright、algorithm 等 | — | M1 |

- **确定性**：强标识，按规范值派生 ID，各端独立计算结果一致。
- **随机**：软实体，名称有歧义（「OA 系统 / 协同办公系统」），用 UUIDv7，靠别名与合并日志收敛。
- 组织名称的规范化（全半角统一、去空白、「有限公司 / 有限责任公司」等后缀归一）只用于消解比较，不改变显示名。
- **规范值的细则**（切片 8a 的实现，`crates/clairmap-rules/src/canon/`；M1 类型逐行钉在黄金样例 `golden/canon-v1.jsonl`，EXT-007 的 M2+ 函数在 `canon-preview.jsonl`、未冻结）。原始值、作用域与指纹超过 16 KiB 或含 `0x00` 的一律拒绝（没有规范值）；折叠全角指全角 ASCII（U+FF01–U+FF5E）与全角空格转半角。
  - `phone`：折叠全角、去首尾空白，在 `ext`、`ext.`、` x`、`转`、`#` 处截去分机（分机是属性 `extension`，不进规范值），去掉空白与 `- ( ) . · /` 这些分隔符，出现别的字符即不合法。之后：带 `+` 或 `00` 前缀的按 E.164（`+` 加 7–15 位、不以 0 开头的数字）；`86` 加 11 位大陆手机号写作 `+86` 加 11 位；11 位、`1[3-9]` 开头的大陆手机号加 `+86`；`0` 开头、共 10–12 位的大陆座机写作 `+86` 加去掉前导 0 的区号与本地号码（`0` 开头的其他长度不合法）；3–6 位的短号码写作 `sc:<数字>`；没有区号也没有国家码的 7–15 位号码定不了，没有规范值（提及照常保留）。
  - `id_card`：先去掉数字之间的半角空格与 `-`（首尾的、连续的同样去掉；全角横线、全角空格、`_`、`.`、制表符不是分隔符，照旧不合法），再折叠全角、末位 X 转大写，然后判长度：18 位核对校验位（GB 11643）与出生日期；15 位补 `19` 与校验位转成 18 位。
  - `domain`：UTS-46 的处理选项是 `CheckHyphens = false`（兼容 `xn--` 之外第 3、4 位是连字符的现实域名）、`CheckBidi` 与 `CheckJoiners` 开、`UseSTD3ASCIIRules = false` 并另做 WHATWG 的禁止域名码点检查、不做过渡处理；前导 `*.` 先摘下、规范化后放回。标签首尾的连字符判无效（库的 `Hyphens::CheckFirstLast`，第 3、4 位的连字符照常；A 标签解码后仍以 `xn--` 开头的同样判无效），UTS-46 的官方测试向量按这些选项核对（`tests/uts46.rs`）；顶级域是否存在不检查（公共后缀表随切片 8b 的词典）。
  - `url`：只认 `scheme://` 的层级形式；去掉的默认端口是 http / ws 的 80、https / wss 的 443、ftp 的 21，其余 scheme 不补端口；秘密查询键（2.6）的值替换为 `*`，查询顺序保留；跟踪参数（2.6 的表：`utm_` 开头、spm、fbclid、gclid，键不分 ASCII 大小写，口径同秘密查询键）从规范值里删掉，删光之后不带 `?`（切片 8b）。
  - `account`：原始值按最后一个 `@` 拆分，用户名不能为空。作用域已知时是 `用户名@系统标识`；原文 `@` 后面是全局主机键（IP 或 FQDN）时引擎把它当系统标识（原文写明的优先于近邻的主机与服务，裁决 V12）；定不了时整体加 `?doc:<文档 ID>#`，原始值里的 `@系统` 不改变这一点。
  - `app_id`、`social_account`：规范值 `<命名空间>:<标识>`。原始值不带已知的命名空间前缀时，只有形态本身指明平台的才补前缀（`wx` 加 16 位十六进制、`gh_…`、`wxid_…` → `wechat:`）；反向域名的包名（安卓包名与 iOS bundle id 同形）与裸数字（QQ 号、微博 UID）定不了，没有规范值，由规则用静态属性 `namespace` 说明平台、引擎在规范化之前拼成 `<namespace>:<值>`（裁决 V9，rule-pack.md 7.2）。
  - 不是全局主机键的主机（短主机名、localhost、回环、`0.0.0.0`、link-local、通配地址）在需要作用域的类型上是文档内未知（`?doc:<文档 ID>#`），提及不因此丢弃（裁决 V9）。
  - 密钥类型：`certificate` 的 `sha256:<DER 的 SHA-256>` 与 SSH 单行公钥的 `SHA256:<base64>` 只要 base64 解码加哈希，在核心里算；`private_key` 与 PEM 形态的 `public_key` 要从 ASN.1 或 OpenSSH 私钥结构推出公钥，指纹由 worker 在解析时算好写进 IR 的 `metadata` 子块（`private_key.public_key_fingerprint`、`public_key.sha256_fingerprint`、`certificate.sha256_fingerprint`）。不是密钥文件、没有这些子块的地方（Word、PDF 正文里贴的私钥）提及照常产出，规范值为空、带属性 `canon_pending = worker`（ADR-0039 D95 第 6 点）。WireGuard 的 `PrivateKey=` 用项目 ID 密钥计算 `HmacIds::labelled("secret", ["wireguard", 私钥的 Base64 值])`，规范值为 `wireguard:hmac-sha256:<小写十六进制>`。

### 2.3 判定规则（易混淆类型）

| 对象 | 规则 |
|---|---|
| url 与 web_path 与 service | 带主机的完整地址是 `url`；只有路径、没有主机的目录、页面、接口是 `web_path`；主机加端口加协议是 `service`。`http://192.0.2.10:8080/admin` 产出 url，其中的主机端口嵌套产出 derived 的 service 提及（状态 unverified，不计入开放端口统计），路径不重复抽 web_path |
| 端口 | 裸端口号不成实体，保留为 unbound 提及；同块、同行、同表行有 IP 或域名时绑定为 `service`；显式列表拆成多个 service，范围与 any 不展开（记为 `ports` 属性） |
| web_path 与 file_path | URL 里的路径是 `web_path`（ID 含站点）；服务器文件系统上的路径（站点根、上传目录、`/etc/shadow`）是 `file_path`。「网站目录」两种含义都覆盖 |
| 网站 | 访问地址是 `url`；作为系统是 `channel=website` 的 `business_system`；不设「网站」类型 |
| mobile_app 与 app_id 与 business_system | `mobile_app` 是产品（软实体），`app_id` 是包名与 AppID（强标识），`business_system` 是后端；手机银行系统与手机银行 APP 分别建实体，用 `has_client` 连接；桌面与 C/S 客户端属于 business_system |
| mini_program 与 official_account 与 app_id | 各是软实体。`wx` 开头 AppID 单独出现、判不出是小程序还是公众号时，只产出 `app_id` |
| 企业微信、钉钉、飞书自建应用 | 归 `mini_program`（`mp_kind=workplace_app`）；开放平台上的 OAuth 登录应用是 `business_system` 加 `app_id` |
| official_account 与 social_account | 有 gh_、AppID、__biz 绑定，或上下文词（公众号、服务号、订阅号、视频号、生活号、头条号、官方、企业号、蓝V）的是 `official_account`；否则个人联系标识是 `social_account`；微信号恰好是手机号时产出两个实体并 `bound_to`，不合并 |
| account 与 social_account | `account` 是已建模系统内的登录主体（含 APP 后台、演示账号、OpenID，系统标识带 `app:`）；`social_account` 是外部公共平台的公开句柄，不带凭据；终端用户的海量账号不抽取 |
| access_key 与 app_id 与 credential | 按平台注册表逐标识族归属：云 IAM 的 AccessKey ID 与可单独使用的 Key 是 `access_key`（整体遮挡）；开放平台上的应用、租户、商户标识（AppID、AppKey、CorpID、商户号）是 `app_id`；秘密半边（SecretAccessKey、AppSecret、Token）是 `credential`；三者用 `pairs_with` 配对；腾讯云账号级 APPID 是 `cloud_account` |
| credential 与 password_hash | 可直接使用的明文是 `credential`；口令的摘要是 `password_hash`；可逆混淆（Cisco Type 7）按 credential |
| 十六进制摘要仲裁 | 同一个 32 / 40 / 64 位十六进制值：键名 appsecret、secret → `credential`；hashdump、NTLM、$NT$、shadow、表头「口令哈希」→ `password_hash`；「应用签名、证书指纹、thumbprint」→ `certificate`（md5:、sha1:、sha256:）；「样本、IOC、sha256sum、certutil -hashfile」→ `file_hash`；ssh 指纹文本 → `public_key` / `private_key`；git 提交号与 UUID 不产出；无关键词不产出 |
| credential 与 webhook 与 connection_string 与 url | 整条地址即凭据且命中已知机器人格式的是 `webhook`；带口令的连接串是 `connection_string`；其余带令牌的 URL 仍是 `url`，令牌另抽 `credential` 并 `part_of` |
| private_key 与 public_key 与 certificate | 私钥是秘密，公钥与证书不是；私钥与公钥同指纹不同类型，用 `pairs_with` 连接；证书用 DER 的 SHA-256，与密钥靠属性 `spki_sha256` 配对 |
| bank_card 与 financial_account 与 member_no | PAN（Luhn、BIN 可识别）是 `bank_card`；账户编号、IBAN、股东账户、钱包地址是 `financial_account`；社保卡号、公积金账号是 `member_no` |
| id_card 与 id_document 与 member_no | 18 位 GB 11643 号码（含居住证、永居证、驾驶证证号）是 `id_card`；护照、通行证、军警证件是 `id_document`；工号、学号、病历号、警号、客户号、单据号是 `member_no`，机构内唯一，不作自动合并依据 |
| 15 位数字 | IMEI、IMSI 键名旁是 `mobile_device_id`，「卡号」键名旁是 `bank_card`，无键名不抽取；全部候选保留，到实体推导阶段仲裁 |
| host 与 product 与 device_serial 与 cloud_resource | 实例是 `host`；型号、系统、固件是 `product`；序列号是 `device_serial`；云实例 ID 是 `cloud_resource`；分别用 `has_model`、`runs`、`identified_by` 连接，不合并 |
| service 与 database 与 data_asset | DBMS 监听是 `service`；库名、SID、服务名是 `database`；带业务含义与分级的数据集是 `data_asset` |
| file_share 与 file_path 与 web_path | SMB 与 NFS 共享的根是 `file_share`；本机路径是 `file_path`；URL 路径是 `web_path` |
| organization 与品牌 APP、公众号 | 公司是 `organization`；同名的 APP、公众号分别建实体，名称相同也不合并；开发商、外包、平台方、云厂商是 organization，用 `org_role` 与 `supplied_by` 区分；营业网点作为单位是 organization（`org_kind=branch`），作为物理场所是 `facility`（`site`） |
| address 与 facility | 街道地址是 `address`（个人信息语境）；机房、机柜、园区是 `facility`（资产语境） |
| network_zone 与 cidr | 区域是命名的安全域，含多个网段与设备；网段是地址范围；等保基础网络对象是 `network_zone`，应用类对象是 `business_system` |
| vulnerability 与 reported_issue 与 GRF 发现 | 公开编号标识的漏洞是 `vulnerability`；某份资料里某个对象上的一条问题或事件记录是 `reported_issue`；工具规则推导的结论是 GRF 的发现；三者不混用 |
| 平台自有域名与攻击源 | `weixin.qq.com` 等标 `scope=platform_owned`，不当作客户资产（切片 8b 起由引擎写入：域名、URL、服务、邮箱的主机，后缀落在内置词典 `clairmap.platform-owned` 或平台注册表的自有域名里（取最长后缀），或主机的某一段等于注册表的主机标签词时；rule-pack.md 第 11 节）；攻击源与测试方地址标 `party`；暴露面统计只计 party 为 client 与 unknown 的值，没有 `party` 属性的按 unknown（findings.md 第 3.3 节） |

### 2.4 属性词表

属性名与取值词表不进 Schema 枚举，新增取值不改契约；规则包加载时对未知取值告警。

| 类型 | 属性 |
|---|---|
| `ip` | `scope`（public / private / special / doc_example）、`zone`、`asn`、`geo`、`isp`、`party`（client / third_party / attacker / tester / unknown） |
| `domain` | `registrable_domain`、`is_internal`、`scope`（platform_owned / darknet）、`party` |
| `url` | `url_kind`（web / h5 / api_base / callback / store_listing / download / deeplink / short_link / mp_article / invite / netdisk_share / stream）、`title`、`status_code`、`server`、`framework`、`waf`、`party` |
| `service` | `service_name`、`product`、`version`、`banner`、`state`（open / filtered / closed / unverified）、`role`（vpn / bastion / rdp / ssh / db / web / mgmt）、`exposed`、`ports`（范围与 any） |
| `web_path` | `kind`（page / dir / api / static / admin / debug）、`methods`、`query_keys`、`status_code`、`auth_required`、`is_dir`、`traversal`、`hits` |
| `network_zone` | `tier`（internet / dmz / office / production / ops_mgmt / security_mgmt / ot_control / partner / cloud）、`trust_level`、`mlps_boundary`、`vlan` |
| `mobile_app` | `platform`（android / ios / harmony / tv / car）、`version`、`store`、`variant`、`debuggable`、`allow_backup` |
| `mini_program` | `platform`、`mp_kind`（mini_program / mini_game / quick_app / atomic_service / workplace_app）、`release_state`、`legal_domains` |
| `official_account` | `platform`、`account_type`（subscription / service / enterprise / video_channel）、`verified` |
| `app_id` | `id_kind`（package / bundle / appid / original_id / biz / wx_biz / corp / client_id / merchant / team / sdk_key） |
| `host` | `asset_kind`（server / vm / cloud_instance / pc / network_device / security_device / storage / container / iot / ot）、`role`（含 lb / reverse_proxy / bastion / vpn）、`environment`、`internet_facing`、`os`、`cpu_arch`、`domestic`、`party` |
| `facility` | `facility_kind`（campus / building / floor / datacenter / machine_room / rack / rack_unit / plant / site）、`level`、`tenancy`、`access_control` |
| `product` | `product_kind`（os / database / middleware / web_server / runtime / framework / library / application / virtualization / cpu / crypto_device / firmware / network_device / security_device / server / storage / terminal / iot / scada）、`vendor`、`product_key`、`xinchuang`、`eol` |
| `business_system` | `environment`、`importance`（单值）、`system_level`、`mlps_object_kind`、`mlps_level`、`mlps_sag`、`cii`、`crypto_assessed`、`lifecycle`、`domestic`、`deploy_mode`、`channel` |
| `data_asset` | `kind`（dataset / table / field_group / api_data）、`data_category`、`data_level`、`pii_class`、`record_count`、`retention`、`cross_border` |
| `account` | `account_kind`（os / domain / database / application / network_device / cloud_console / ssh / vpn / mail / ftp / git / service）、`privileged`、`default`、`shared`、`status`、`spn`、`sid` |
| `credential` | `credential_kind`（单值，见下）、`storage`（plain / obfuscated）、`strength`、`default_for`、`provider`（口令或密钥属于哪个平台、厂商或服务，如云厂商的 SK） |
| `access_key` | `provider`、`id_kind`（access_key_id / api_key / token）、`key_kind`（ak_id / api_key / sts_temp）、`pair_state` |
| `certificate` | `purpose`、`subject_cn`、`san`、`issuer`、`serial`、`not_before`、`not_after`、`expired`、`self_signed`、`key_bits`、`sig_algorithm`、`spki_sha256` |
| `password_hash` | `hash_algo`、`hash_origin`、`salted`、`pth_usable` |
| `organization` | `org_role`（client / vendor / integrator / maintainer / auditor / regulator / partner / platform / registrant / carrier / cloud_provider / ca / registrar）、`org_kind`（含 branch） |
| `person` | `employment`、`contact_role`、`title`、`minor`，以及性别、出生日期、民族、国籍等个人属性 |
| `phone` | `line_kind`（mobile / landline / service / sms_gateway / iot / virtual）、`extension` |
| `email` | `domain_class`、`role_mailbox`、`subaddress` |
| `member_no` | `kind`（employee / student / patient / customer / police_no / social_security / housing_fund / policy / claim / ticket / pnr / order / waybill）、`issuer` |
| `reported_issue` | `kind`（finding / incident）、`severity`、`status`（open / fixed / retest_pass / accepted / false_positive）、`reported_at`、`source_report`、`category`、`cwe`、`compliance_ref` |
| `vulnerability` | `cvss`、`severity`、`status`、`cwe`、`exploitable` |
| `filing_number` | `filing_kind`、`base`（不含后缀的主体号） |

`credential_kind` 封闭词表（单值）：`password`、`default_password`、`device_local`（网络设备配置里的本地账号口令）、`passphrase`、`pin`、`otp`、`token`、`jwt`、`session_cookie`、`api_secret`、`app_secret`、`callback_token`、`encoding_aes_key`、`signing_key`、`encryption_key`、`snmp_community`、`psk`（Wi-Fi、IPsec）、`shared_secret`（TACACS+、RADIUS、BGP、OSPF、NTP）、`stream_key`、`otp_seed`、`recovery_code`、`license_key`、`keystore_password`、`deploy_key`、`invite_token`、`webhook_secret`、`mnemonic`、`security_answer`、`file_password`、`cvv`。GRF-002 的「默认 / 弱口令」只对 `password` 与 `otp` 适用，口令复用只统计 `password`、`passphrase`、`default_password`，其余随机型密钥适用「明文凭据暴露」。ADR-0053 D182 把两者各自的口令细分也算进来：弱口令另加 `default_password`、`device_local`，复用另加 `device_local`（RK2，用户 2026-12-14 确认）；九类发现的完整口径见 findings.md 第 5 节。

### 2.5 测试数据的取值规则

测试数据（`testdata/`）要尽可能贴近真实资料（D28，ADR-0031）：号码类取值按真实格式与真实号段生成，校验位有效，可能与真实号码重合，这是允许的；测试数据只在开发与评测环境使用，不随产品发布。以下三条约束与号码是否重合无关，仍然保留（`testdata/README` 第 1、3、5 条）：

- 单位、人员、业务系统、APP、小程序、公众号、品牌等名称一律虚构，不得把真实单位写成客户、供应商或受害方；
- 域名、IP、URL、Webhook、对象存储与代码仓库地址等可访问目标只用保留域名、文档地址段与私网段，不用真实应用的深链 scheme，避免测试或演示时连到真实服务器、唤起真实应用；
- AWS 密钥用官方示例值，其他口令与令牌随机生成，私钥与证书现场生成。

检查器按下表记录每个埋设值的来源（manifest 的 `fictional_grade`），只作记录，不设门槛：

| 级别 | 含义 | 举例 |
|---|---|---|
| A | 标准或规范保留的值、官方示例值、现场生成的值 | 文档地址段、`*.example`、RFC 7042 MAC 段、AWS 官方示例密钥、RFC 5398 文档 ASN、现场生成的密钥与证书 |
| B | 结构上无法核发的值（允许，不要求） | 年份 2099 的备案号与漏洞编号、TAC 00 的 IMEI |
| C | 按真实格式与真实号段随机生成，可能与真实值重合 | 身份证号、手机号、银行卡号、统一社会信用代码、AppID 与包名、QQ 号、备案号、IMEI |
| N | 虚构名称，出自 manifest 登记的虚构词库或带虚构单位标记 | 虚构单位、人名、APP 名、小程序名、公众号名、品牌 |

- 公开软件与硬件的产品名和版本、公开漏洞编号（CVE、CNVD、CNNVD）是公共事实，可以用真实值。
- 规则包的 `example_ranges` 登记官方示例值与文档保留段（AWS 示例密钥、文档地址段、保留域名、卡组织测试卡号），命中时打 `example` 标签并降低置信度（EXT-008）；生产校验器不为测试数据放宽。

### 2.6 冻结的小表与共享函数

下列表与函数属于契约，修改既有条目须升 canon_v，向命名空间前缀表追加条目不改任何既有 ID。

- **host_key()**：ip 或 FQDN（小写、去末尾点）；短主机名、localhost、loopback、0.0.0.0、link-local、通配地址不是全局主机键，绑定到文档所属主机，否则整体加前缀 `?doc:<document_id>#`。
- **site_key**：host_key，端口不是 80 或 443 时加 `:端口`。
- **normalize_path()**：去矩阵参数（`;jsessionid=` 等）；百分号解码非保留字符并统一大写十六进制；合并重复 `/`；解析 `.` 与 `..`；空路径补 `/`；url 与 web_path 共用，路径模板统一为 `{}` 仅用于 web_path。
- **秘密查询键表**：token、access_token、refresh_token、id_token、sign、signature、key、apikey、api_key、secret、client_secret、password、passwd、pwd、ticket、auth、sessionid、sid、x-amz-signature。
- **跟踪参数表**：utm_ 开头、spm、fbclid、gclid。
- **UDP 默认端口表**（无协议说明时取 udp）：53、67、68、69、123、161、162、500、514、520、1812、1813、4500。
- **协议到系统标识粒度表**：带端口（取 service 的完整规范值，缺端口补默认端口）：mysql 3306、postgresql 5432、oracle 1521、sqlserver 1433、mongodb 27017、redis 6379、memcached 11211、elasticsearch 9200、kafka 9092、amqp 5672、zookeeper 2181、ldap 389、ldaps 636、达梦 5236、人大金仓 54321、oceanbase 2881；主机级（忽略端口）：操作系统、ssh、rdp、winrm、telnet、控制台、vpn、堡垒机。
- **account 系统标识优先级**：`app:` > `cloud:` > `repo:` > `ad:` > 服务级 > 主机级 > 平台控制台域名；其余候选写别名；账号按最后一个 `@` 拆分。
- **命名空间前缀表**：app_id：android、ios、harmony、quickapp、wechat、wecom、alipay、douyin、baidu、kuaishou、qq、dingtalk、feishu、jd、meituan、apple_team、dcloud、wxpay_mch、alipay_pid、unionpay_mch，及 umeng、jpush、getui、amap、baidumap 等 SDK 前缀；social_account：qq、wechat、weibo、douyin、xiaohongshu、bilibili、telegram、dingtalk、feishu；chat_group：qq、wechat、dingtalk、feishu、wecom、telegram；remote_access_id：sunlogin、todesk、teamviewer、anydesk、rustdesk；cloud provider：aws、aliyun、tencent、huawei、azure、gcp、volcengine、baidu、ctyun、ecloud、wocloud、ucloud；对象存储：aws-s3、aliyun-oss、tencent-cos、huawei-obs、volc-tos、qiniu、azure-blob、minio；filing 体系：icp、psb、telecom_license、mlps、softcopyright、algorithm、crypto_product、sales_license、finance_license、medical_license、org_code、biz_reg_no。
- **地址小表**：汉字数字 零一二三四五六七八九十 转阿拉伯数字；弄、幢、座统一为栋。
- **哈希长度到算法**：32 md5、40 sha1、64 sha256、128 sha512；SM3 必须有关键词。

## 3. ID 规则

| 对象 | 规则 |
|---|---|
| 文件 | 展示与导出用 SHA-256；库内索引与对象命名用对象 ID = HMAC-SHA256(项目 ID 密钥, SHA-256 的 32 字节原始值)（ING-003、ADR-0025，**不带标签**，对象文件名是它的 64 位十六进制）；文档 ID（内容级，同一内容一个）= `doc_` + hex(对象 ID)[0..32] |
| 出处 | `prv_` + hex(HMAC-SHA256(项目 ID 密钥, "prov" ‖ 批次 ID ‖ 源文件绝对路径的编码字节))[0..32]：批内确定，续导幂等；笔记的出处用 "note" ‖ 笔记 ID 代替路径，即 "prov" ‖ 批次 ID ‖ "note" ‖ 笔记 ID。“绝对路径”是用户给的导入根加相对路径（去掉 Windows 的 `\?\` 前缀），取 `OsStr::as_encoded_bytes()`（ING-007） |
| 导入请求键 | hex(HMAC-SHA256(项目 ID 密钥, "req" ‖ 规范化请求 JSON))[0..32]：本机用来判断“同一个导入请求”（续导，ING-012），不是同步的 ID |
| 批次、笔记、笔记版本、任务 | UUIDv7（批次与笔记不由内容派生，同一批文件两次导入是两个批次） |
| 块 | 见 ir.md 第 5 节 |
| 提及 | `men_` + hex(SHA-256(块 ID ‖ start ‖ end ‖ 附加区间 ‖ 抽取器 ID@版本 ‖ 实体类型))[0..32]，**不含提及的值**。附加区间是 `parts` 中每一项的「块 ID ‖ start ‖ end」，按 `parts` 的顺序排列；没有附加区间时这一段为空，公式与只有一个区间的提及相同。内置规则引擎的抽取器 ID 是 `clairmap.rules`、版本是引擎版本（现为 1）：**规则包升级不改变提及 ID**，引擎版本只在区间语义整体变化时才升（ADR-0039 D95 第 1 点）；引擎的修订号（现为 17）只进规则集指纹、不进提及 ID |
| 文档标签 | `dtg_` + hex(SHA-256(文档 ID ‖ 来源 ‖ 规则 ‖ 标签))[0..32]，分隔规则同上。来源是 `rule`（只打标签的关键词 / 正则规则）、`external_ref`（解析器记录的外部引用，规则为空串，标签形如 `external_ref:<种类>`）或 `yara`（切片 8b）；规则是 `<包 ID>/<规则 ID>`，标签是规则声明的 `tags`（切片 8） |
| 确定性实体 | `ent_` + hex(HMAC-SHA256(项目 ID 密钥, "entity" ‖ 类型 ‖ canon_v ‖ 规范值))[0..32] |
| 锚定软实体 | `ent_` + hex(HMAC-SHA256(项目 ID 密钥, "soft" ‖ 类型 ‖ canon_v ‖ 锚点规范值))[0..32]：规则凭强标识从结构化来源创建软实体时使用（2.1 第 7 条） |
| 记录范围主机 | `ent_` + hex(HMAC-SHA256(项目 ID 密钥, "record-host" ‖ 主机提及 ID))[0..32]：D172 中明确的主机名字段（表格、表单、配置里记录内唯一的主机名，含只有主机名一列的清单），作记录边端点。同名的其他位置保持各自的身份，IP、Domain、URL 仍用各自类型 |
| 记录范围人员 | `ent_` + hex(HMAC-SHA256(项目 ID 密钥, "record-person" ‖ 人员提及 ID))[0..32]：记录内唯一的姓名字段，且同一记录有唯一的手机号、邮箱、证件号或银行卡，作 `owns`、`identified_by` 的起点。同名的其他位置保持各自的身份，不按姓名合并 |
| 其他软实体 | `ent_` + UUIDv7 的 32 位十六进制：人工与模型创建 |
| 手工拆分身份 | `ent_` + UUIDv7 的 32 位十六进制，随 `split` 一次分配；不改变原实体的确定性身份算法，也不改变未被分配的新证据的默认归属。例外是同一格（同一块、同一区间、同一类型与值）里后来出现的提及：跟着这一格签过名的搬移走；去向互相冲突，或换了解析结果而签过的提及已不在时，不归任何一方 |
| 抽取得到的关系 | `rel_` + hex(SHA-256(关系类型 ‖ 起点提及 ID ‖ 终点提及 ID ‖ 身份属性))[0..32]。身份属性按属性名排序，每项写作 `名=值`；没有身份属性时这一段为空。对称关系（第 4 节标 `↔`）的两个提及 ID 先按字典序排列 |
| 人工添加的关系 | `rel_` + UUIDv7 的 32 位十六进制 |
| 发现 | `fnd_` + hex(HMAC-SHA256(项目 ID 密钥, "finding" ‖ 发现类型 ‖ 锚点种类 ‖ 锚点))[0..32]（ADR-0053 D180，findings.md 第 4 节）：锚点是基础实体 ID、提及 ID、文档 ID、项目或外部主机键的 HMAC；不含规则版本、严重度与置信度，规则修订与重算后不变 |
| 别名 | `als_` + 项目密钥派生的 32 位十六进制，输入为基础实体 ID、别名种类与来源提及 ID（旧 ID 别名用 `legacy_id`），不哈希别名值；具体计算随写入实现 |
| 决定（操作） | UUIDv7 |

- 字段之间用 `0x00` 分隔；整数按十进制文本参与计算。**带标签的 ID 一律经 `HmacIds::labelled` 计算，标签或任何一个部分含 `0x00` 就返回错误**（拒绝，不静默拼接）：否则 `["a\0b"]` 与 `["a", "b"]` 会得到同一个输入串，已冻结的公式就不再能区分不同的输入。路径取 `OsStr::as_encoded_bytes()`（Unix 是原始字节，Windows 是 WTF-8），都不含 `0x00`。已知答案测试含“不同切分得到不同 ID”的反例。
- **标签表**（冻结，只追加）：`entity`、`soft`（实体，第 2.1 节）、`prov`（出处）、`req`（导入请求键）、`finding`（发现，ADR-0053）、`xref`（跨文件匹配键，ADR-0054 D191：输入为键种类与 `xref_norm` 归一后的名称或用途；只用于相等比较，不是任何对象的 ID）、`secret`（项目内的秘密规范值，第 2.2 节）；对象 ID 没有标签（ADR-0025）。新增标签不改变任何既有 ID。
- 所有确定性实体 ID 都带项目 ID 密钥：手机号、身份证号等取值空间小，不带密钥的哈希可被穷举。项目 ID 密钥随项目共享，相同规范化输入生成相同规范值；共享项目的各端用相同密钥、类型、版本与规范值算出相同的 ID（SEC-001、ERS-003、ERS-010）。不同项目 ID 密钥不共用实体 ID。无明示作用域时文档前缀属于规范化输入，不与其它文档的未知作用域混为同一身份。
- **canon_v**：规范化版本号，现为 `1`（`clairmap-contracts` 的 `CANON_VERSION`）。已冻结的规范值规则、2.6 的冻结小表与共享函数一旦修改，就必须升 canon_v，旧 ID 经 `alias_add` 与 `merge` 迁移。追加类型、关系与命名空间前缀不改变任何既有 ID，不升 canon_v（ERS-010）。
- **黄金样例**（切片 8）：提及 ID 在 `crates/clairmap-rules/golden/mention-id-v1.jsonl`（由独立于实现的脚本按公式算出），实体 ID 与锚定软实体 ID 在 `crates/clairmap-core/src/infra/golden/`，规范值在 `crates/clairmap-rules/golden/canon-v1.jsonl`（文件头一行 `{"canon_v": 1}`，每行一个 `{type, raw, canonical | error}`）。程序的 `CANON_VERSION` 等于黄金文件的版本时输出必须逐行一致：改了已冻结的规则而没升 canon_v，测试失败；升了 canon_v 必须新增对应版本的黄金文件。项目库在第一次提交抽取结果时把 `canon_v` 与 `ontology_revision` 记进 `sys_meta`（storage.md 第 6.3 节）；库里的值比程序的大时抽取拒绝运行、其余功能照常（ERS-010 的〔I〕验收）。
- **冻结时机**：类型代码、中文名、大类与 ID 方式在 M1 冻结；各类型的规范值规则随该类型所在的阶段冻结（M1 类型在 M1，M2 类型在 M2，依此类推）。确定性类型在其阶段落地之前不产出、不接受录入，因此冻结前调整规范值不影响任何已有 ID。
- **作用域前缀**：需要作用域的类型（2.1 第 6 条）在作用域无法确定时，规范值整体加前缀 `?doc:<document_id>#`。`document_id` 即提及与证据中的文档 ID，按文件内容派生（见上表「文件」行），各端一致。

## 4. 关系类型

「起点 → 终点」列只写类型代码：多组端点用「；」分隔，组内多个类型用「、」分隔；`↔` 表示对称关系，两个方向等价；`任意` 表示不限类型。该列与「身份属性」「阶段」两列由 `clairmap-contracts` 的 `RelationType` 定义（`endpoints()`、`identity_attributes()`、`phase()`），`cargo xtask ontology` 检查文档与代码一致。图构建器按端点表校验关系，违反者告警并降低置信度。「身份属性」进入关系 ID（第 3 节），同一对端点上身份属性不同的两条边是两条关系，互不覆盖。「阶段」是该关系最早可用的阶段，某组端点随其中较晚落地的类型一起可用。

### 4.1 原有关系（端点范围扩大）

| 类型 | 起点 → 终点 | 身份属性 | 含义 | 阶段 |
|---|---|---|---|---|
| `has_endpoint` | business_system、host、mobile_app、mini_program、official_account、object_bucket、code_repo、k8s_cluster、wifi → ip、domain、url、service、cidr | — | 对外访问点 | M1 |
| `resolves_to` | domain → ip | — | 解析到（A 与 AAAA 记录） | M1 |
| `contains` | cidr → ip、cidr；network_zone → cidr、host、business_system、network_zone；service → database；cloud_account → cloud_resource、object_bucket、k8s_cluster；ad_domain → user_group | — | 结构从属 | M1 |
| `has_account` | business_system、host、service、database、ad_domain、mobile_app、mini_program、official_account、code_repo、cloud_account、k8s_cluster、file_share、ip、domain、url → account | — | 系统或明确登录目标上的账号 | M1 |
| `uses_credential` | account、mobile_app、mini_program、official_account、business_system、host、cloud_resource → credential、private_key、access_key、connection_string、password_hash、webhook | — | 主体持有或使用的秘密 | M1 |
| `member_of` | person、social_account → department、organization、chat_group；department → organization；organization → organization；account → user_group、ad_domain；user_group → user_group；host → ad_domain | — | 隶属 | M1 |
| `responsible_for` | person、social_account → business_system、host、mobile_app、mini_program、official_account、cloud_account、k8s_cluster、file_share、code_repo、chat_group | — | 负责人、管理员、运营者 | M1 |
| `owns` | person、organization → account、email、phone、bank_card、financial_account、vehicle_id、mobile_device_id、social_account、certificate | — | 拥有 | M1 |
| `identified_by` | organization → uscc、filing_number、app_id；person → id_card、id_document、member_no；host → device_serial、public_key、remote_access_id、cloud_resource；mobile_app、mini_program、official_account、business_system → app_id；mobile_app、product → file_hash；ad_domain → domain；k8s_cluster → cloud_resource | — | 软实体与强标识的绑定 | M1 |
| `co_occurs` | 任意 ↔ 任意 | — | 同一位置共同出现，弱关系，只作消解与分析线索 | M1 |

### 4.2 新增关系

| 类型 | 起点 → 终点 | 身份属性 | 含义 | 阶段 |
|---|---|---|---|---|
| `cname_to` | domain → domain | — | CNAME 指向，用于子域名接管分析 | M2 |
| `has_service` | ip、domain、host、cloud_resource → service | — | 地址或主机上开放的端口服务；由 service 规范值推导时状态为 candidate | M1 |
| `has_path` | service、url、domain、ip → web_path；business_system → web_path | — | 站点下的目录、页面或接口；起点与 web_path 的 site_key 对应；business_system 起点只用于没有主机的接口文档 | M1 |
| `served_by` | url → service | — | URL 由哪个端口服务提供，状态 candidate | M1 |
| `maps_to` | ip、service、host、cloud_resource → ip、service | kind、ports | NAT、端口映射、反向代理、负载均衡；kind 取 dnat / snat / vip / lb / reverse_proxy / port_forward | M1 |
| `runs` | host、service、business_system、container_image、k8s_cluster → product、container_image | — | 运行的软件、固件或镜像及版本 | M2 |
| `has_model` | host → product | — | 设备实例的硬件型号 | M2 |
| `version_of` | product → product | — | 带版本的产品指向无版本的同名产品 | M2 |
| `affected_by` | product、service、host、url、web_path、business_system、mobile_app、mini_program、official_account、container_image、cloud_resource、object_bucket → vulnerability、reported_issue | — | 受影响；web_path 起点只允许带站点的值（没有 `?doc` 前缀） | M2 |
| `instance_of` | reported_issue → vulnerability | — | 已报告问题是某个公开编号漏洞的实例 | M2 |
| `equivalent_to` | vulnerability ↔ vulnerability | — | 不同编号库里的同一漏洞，只连边不合并 | M2 |
| `presents` | service、url → certificate、public_key | — | 服务端出示的证书或主机密钥 | M1 |
| `certifies` | certificate → domain、ip、email、organization | — | 证书主体与 SAN 绑定的名称 | M1 |
| `signed_by` | mobile_app、app_id、file_hash、product → certificate | — | 应用或安装包的签名证书 | M1 |
| `issued_by` | certificate、id_document、bank_card、financial_account、member_no → certificate、organization | — | 签发机关、发卡行、开户行，只在文本明示时建立 | M2 |
| `pairs_with` | private_key ↔ public_key、certificate；public_key ↔ certificate；access_key、app_id ↔ credential | — | 成对：私钥、公钥与证书；AK 与 SK；AppID 与 AppSecret | M1 |
| `authenticates_to` | credential、access_key、private_key、public_key、certificate、connection_string、password_hash → host、service、business_system、database、file_share、wifi、ad_domain、cloud_account、object_bucket、code_repo、k8s_cluster、account | — | 秘密能认证到的资源；路径分析（GRF-006）的骨架 | M2 |
| `stored_at` | credential、access_key、private_key、connection_string、webhook、password_hash、certificate → file_path、code_repo、object_bucket、file_share、url、web_path、mobile_app、mini_program、chat_group | — | 秘密值存放或暴露的位置 | M1 |
| `hash_of` | password_hash → credential | — | 哈希对应的已知明文 | M3+ |
| `has_permission` | account、user_group、person → host、service、business_system、database、file_share、cloud_resource、object_bucket、k8s_cluster、code_repo、data_asset | permission | 授权关系；permission 取 read / write / admin / execute / owner | M2 |
| `hosted_on` | business_system、service、database、file_share、file_path、host → host、cloud_resource、cloud_account、k8s_cluster；data_asset → database、service、object_bucket、file_share、business_system | — | 承载于；host 作起点时指虚拟机或容器 | M2 |
| `manages` | host、business_system → host、business_system、cloud_account、k8s_cluster、ad_domain | — | 管理平面：堡垒机、运维平台、云管、域控 | M2 |
| `trusts` | ad_domain ↔ ad_domain | — | 域信任 | M2 |
| `connects_to` | mobile_app、mini_program、official_account、business_system、host、service、ip、cidr、network_zone、user_group → service、domain、url、ip、cidr、network_zone、business_system、database、file_share | action、protocol、ports | 观察到、配置或策略放行的访问关系；action 取 permit / deny；策略名 policy_name 是普通属性 | M1 |
| `points_to` | connection_string → service、database | — | 连接串指向的目标 | M1 |
| `allows_domain` | mini_program、official_account → domain | — | 开放平台侧的域名白名单 | M1 |
| `has_client` | business_system → mobile_app、mini_program、official_account | — | 业务系统的客户端或入口应用 | M1 |
| `integrates_with` | mobile_app、mini_program、official_account、business_system → app_id、access_key、product | — | 对接的第三方服务及其标识 | M1 |
| `bound_to` | account、bank_card、social_account、mobile_device_id、vehicle_id、financial_account、mini_program、cloud_resource → phone、email、member_no、id_card、financial_account、mobile_device_id、vehicle_id、official_account、ip、host | — | 强绑定，强于 co_occurs | M1 |
| `filed_as` | domain、mobile_app、mini_program、official_account、business_system、organization → filing_number | — | 站点或应用级备案；主体号用 identified_by | M1 |
| `owned_by` | business_system、host、domain、cidr、asn、mobile_app、mini_program、official_account、cloud_account、code_repo、file_share、facility、database、object_bucket、data_asset → organization、department、business_system | — | 资产归属或使用单位 | M1 |
| `supplied_by` | business_system、product、host、mobile_app、mini_program → organization | role | 供应商、开发商、集成商、运维外包 | M2 |
| `source_of` | code_repo → business_system、mobile_app、mini_program、container_image | — | 仓库是其源码 | M2 |
| `posts_to` | webhook → chat_group | — | 机器人地址向哪个群发消息 | M2 |
| `part_of` | credential、domain、ip、account、phone、email、id_card → connection_string、webhook、url、member_no、certificate | — | 复合值的子项（嵌套提及）；遮挡与导出按 span 级处理 | M1 |
| `located_at` | host、organization、department、business_system、facility、address、person、wifi → facility、address | role | 位置与层级；role 取 home / work / delivery 等 | M3+ |
| `broadcasts` | mac、host → wifi | — | 接入点广播的无线网络 | M3+ |
| `announced_by` | ip、cidr → asn | — | 地址段由该自治系统通告 | M3+ |
| `processes` | business_system → data_asset | — | 业务系统处理的数据资产 | M3+ |
| `shares_data_with` | business_system、data_asset → organization、business_system | channel | 数据共享、对外提供或出境 | M3+ |
| `indicates` | ip、domain、url、file_hash、file_path、host → threat_entity | — | IOC 或受感染对象指向的威胁对象 | M3+ |
| `targets` | threat_entity → host、business_system、organization | — | 威胁对象的攻击目标 | M3+ |

### 4.3 说明

- 集群类业务：一个业务系统通过多条 `has_endpoint` 挂多个 IP / 域名 / URL / 端口服务。共享 IP、共享路径、共享商户号、共享签名证书、同一开放平台主体都不是合并的充分条件（ERS-006），只建立 `has_service`、`has_path`、`integrates_with`、`signed_by`、`bound_to` 等关系。
- `has_endpoint`（被访问的入口）、`connects_to`（谁访问谁，含防火墙放行）、`maps_to`（公网到内网的转发）、`has_client`（系统的客户端）、`integrates_with`（对接的第三方）、`allows_domain`（平台配置允许）是六种方向与来源都不同的边，不要互相替代。
- `uses_credential`（主体持有秘密）与 `authenticates_to`（秘密能认证到哪里）方向相反，路径分析两者都需要。
- `has_service`、`served_by`、`maps_to`、`version_of` 可由规范值或结构推导，推导出的关系状态为 `candidate`，由人工确认或后续证据提升。
- **跨文件推断的 `uses_credential`**（ADR-0054 D192–D194）：账号在一份资料、口令在另一份资料，口令一侧只写了目标、账号类型与用途时，按二者的账号描述（第 5 节）在项目内精确且唯一地对应，产出候选 `uses_credential`。不新增关系类型；关系属性 `_clairmap_relation_xref_v1` 标明是跨文件推断（层、锚点种类、候选数、互斥组号与评分版本，不含名称、用途或值），证据角色为 `account`、`credential` 与可选的 `xref_binding`，关系 ID 仍按第 3 节的公式（两端提及在不同文档）。跨文件推断不是合并依据，也不改变任何实体的作用域。
- `part_of` 用于复合值里的秘密与个人信息；URL 里的主机端口用 `served_by`，不用 `part_of`；连接串里的目标用 `points_to`。
- 本版不设 `administered_by`、`links_to`、`mounts`、`runs_as`、`in_tenant`、`subdomain_of`、`mx_of`、`delegated_to`：前几项分别并入 `responsible_for`、`connects_to`、`contains`、`bound_to`；子域名与 DNS 记录类型靠名称层级与关系属性表达。

## 5. 提及、证据、实体、关系

- **提及**：抽取器在某个块的某个区间抽到的原始值，不可变，带抽取器 ID、版本与规则 ID（ERS-002）。规则 ID 写作 `<包 ID>/<规则 ID>`；由解析器记录的外部引用（PRS-005）产出的提及不是规则命中，规则引用是 `ir/external_ref`。可选字段：`attributes`（轻量键值，如 `partial`、`unbound`、`derived`、`port_hint`、`credential_kind`）、`parts`（复合提及的附加区间，如表格里分在两个单元格的主机与端口；跨块的匹配也用它）、`parent`（嵌套提及的父提及 ID，如 URL 里的令牌、连接串里的口令），以及切片 8 追加的 `pack_version`（命中的规则所在包的版本）与 `canon_v`（规范值所用的规范化版本；`normalized` 为空时为空）。没有规范值时 `normalized` 是空串（类型不变，不升主版本）。
- **保留属性与引擎写入的属性**（切片 8）：`example`（示例值与占位符，置信度封顶 0.3）、`partial`（掩码值，号码类的值里含 `*`、`•`、`×`；规范值为空）、`unbound`（没有绑定到主机的裸端口）三项是保留属性：既在 `attributes` 里（值为 `true`），也在 `ext_mention` 的同名列里便于筛选（storage.md 第 6.3.6 节）。引擎另写入：`nested_rel`（嵌套提及与父提及的关系，取值 `part_of`、`points_to`、`served_by`，规则 `nested` 与 `bind_siblings` 的子提及都带）、`bind_group` 与 `bind_role`（同级键绑定：组号是父块 ID 或文档 ID 与键路径前缀的哈希，角色是自己的键名）、`hidden`（块的隐藏原因，PRS-004）、`origin`（`ocr`：OCR 来源的块，置信度已乘该块的 OCR 置信度）、`ref_kind`（由解析器记录的外部引用找到目标原文后产出的 url / file_share 提及，值是外部引用的种类）、`canon_pending`（`worker`：规范值要等 worker 算出的指纹，见 2.2 的细则）。`scope = platform_owned`、`scope = special`、`derived` 等是普通属性；属性名与取值词表登记在 `crates/clairmap-rules/data/vocab.toml`（rule-pack.md 第 9.2 节）。
- **词典与匹配键不进确定性 ID**（切片 8b，ADR-0039 D97 第 4 点）：产品别名、公共后缀、平台自有域名、平台注册表这些词典只用来给提及补属性（`provider`、`platform`、`id_kind`、`scope = platform_owned`）与算**匹配键**（`clairmap_rules::dict::match_keys`：产品键、平台代码、可注册域名等，给切片 9 的合并建议用）。规范值与提及、实体的确定性 ID 只取决于类型与原始值，不读任何词典；换了或删了词典，已有的 ID 不变。排除表里的公共 DNS 地址标 `scope = special`，也是属性而不是 ID 的一部分。
- **候选与仲裁**（ADR-0045 D148/D149）：先排除不可晋级的候选（如 `partial`、未绑定裸端口、低熵短码），生效候选按主区间竞争、按完整有序区间存证。先用匹配同一解释的人工决定；自动按可信结构与键名、上下文、置信度及稳定平手键排序，不把已计入置信度的上下文重复加权。只认可显式嵌套及明确双写等本体例外；有独立支持的事实不因父候选失效而退役。父子、并列键与同形不同角色的证据须先验证，不因共现或候选标签就建边。人工锁不改提及；暂缺原解释则标“人工选择待恢复”，不自动换类型，重现后恢复，用户可清除。
- **账号描述**（ADR-0054 D191）：一个账号或一条口令说的是哪个目标上的哪类账号、做什么用。口令一侧由规则的 `describes`（rule-pack.md 第 7.5 节，只限严格层）给出，台账一侧由记录里的目标名、账号类型、用途三种字段标签给出（structured-extraction.md“跨文件的账号描述”）。抽取提交层读这些区间后只在提及上存引擎字段：`_xref_target`（目标：能按 `service` 规范化的记服务实体 ID，否则记 `xref` 名称键）、`_xref_class`（账号类型枚举：`app_connection`、`db_application`、`db_admin`、`app_admin`、`os`）、`_xref_purpose`（用途键），以及三处的区间引用（块 ID 与字节区间）；不存原文。通用名称与纯数字不产生名称键。引擎字段不进提及 ID。账号类型同时按 D191 第 7 点写已有属性 `privileged`、`account_kind`。
- **证据**：指向文档、块、字节区间与提及时的载荷修订；复合提及的每段保留定位。同一解析代次内，同一提及只改了置信度、属性或列分数，或同内容退役后复活，算同一份载荷；写入戳照常更换，人工决定依据的证据仍有效。实体/关系必须至少可追溯到一条证据；过期、被驳回或退役的结论不能当成活跃记录。驳回结论不删除提及、证据或出处；旧解析块不在时标不可用，不拿当前块或新版载荷冒充旧证据。显式删资料的可见性另按文档生命周期处理（ADR-0045 D150/D152/D155）。
- **实体 / 关系**：带状态（`candidate` / `confirmed` / `rejected`）、来源（`rule` / `plugin` / `model` / `human`）与置信度（0–1）。人工确认置信度为 1。派生关系受端点最低置信度及推导上限约束，记录关系另计证据与角色贡献（[D172 关系评分](structured-extraction.md#关系端口与账号作用域)）。实体聚合取有效证据最大值。实体/关系查询并记各来源，旧本体契约的单来源字段不变。关系另有可选的 `attributes`（轻量键值，不带来源与证据，关系本身已有证据），其中身份属性进入关系 ID（第 3、4 节）。
- **属性**：情报类属性多值并存，各自带证据；单值属性（如资产重要性 1–5、`credential_kind`）按 HLC 最后写入者胜（SYN-004）。属性名与取值词表（2.4）是规则包数据，不进 Schema 枚举。
- **秘密值**：秘密类型（2.2 的「秘」列）的规范值只保存在加密库中；运行日志中一律不出现（LOG-004）；按 D156，实体与关系的命令、界面和导出均按原值，不再扩展遮挡或披露。已有遮挡命令仍按其约定处理复合值区间与整值秘密（见 command-api.md）。
- **模型产出的范围**：模型只产出软实体与自然语言里的提及；确定性格式类（app_id、filing_number、service、vulnerability、certificate 等）与全部秘密类型只由规则与校验器产出（LLM-004）。

## 6. 决定（操作日志）

| 决定 | 说明 |
|---|---|
| `merge` | 把若干实体并入同一等价类 |
| `split` | 从实体中拆出指定的提及集合 |
| `cannot_link` | 两个实体不是同一对象，之后不再自动合并或推荐 |
| `confirm` / `reject` | 确认或驳回某个实体 / 关系 |
| `alias_add` / `alias_remove` | 增删别名 |
| `attribute_set` | 设置单值属性 |

切片 9 另有 `create_soft`、`select_candidate`、`clear_candidate_selection`（有证软实体登记、人工锁定及清除）。M1 提供单条人工维护，不做自动消解、批量建议、审核队列或人工画边；关系/属性写功能不因类型在上表有登记而在 M1 开放。关系的 `confirm` / `reject` 命令随 ADR-0054 D196 补入（实施第 S4 步）：跨文件推断的边被驳回后，重算时排除该描述与该账号实体的组合，其余候选按剩余个数重判；被确认后同一描述的其他候选不再生成。名称别名按实体基础身份、种类和来源提及 ID 标识，增删保留出处；旧 ID 迁移别名只记 `legacy_id`，不复制秘密值。

收敛规则（ADR-0045 D151）：同一组可验证事实、版本、项目密钥与操作，在任意到达顺序下重放相同。人工优先，再按 `(HLC, client_id, op_id)`；同一个初始支持槽的拆分只沿有效的前序胜支，不把失败祖先的后续操作当有效转移。按固定顺序用并查集归并，规范 ID 为等价类的最小基础 ID；与标签、规范值选择区分。拆分分隔按组件检查，只有明确覆盖两侧且较新的人工合并成功时才原子解除；`cannot_link` 阻止自动合并和推荐，人工合并遇已有决定提示。词典与平台注册表的建议在 ERS-008 审核，不自动产生 `merge`。

决定原样保入 O 日志，带项目/版本、操作 ID、客户端序号与 HLC，并按 sync.md 第 4、7 节签名和保留不透明字节；切片 9 的丰富载荷使用 `ers.decision-envelope`，旧 `ontology.decision-op` v1 保留，不把旧 `split` 随意解释成新形状。不把本机派生缓存当作可同步事实。

## 7. 版本与兼容

- `ONTOLOGY_VERSION`（主版本，现为 1）只在破坏性变更时升，并保留旧 Schema；`ONTOLOGY_REVISION`（修订号，现为 1）在每次追加类型或关系时递增；二者与 `CANON_VERSION`（canon_v）一起写入项目元数据与同步握手。
- 本稿（62 个类型、52 个关系）是 v1 初稿的一部分，在 M0 一次性合入，不升主版本（ADR-0030）。M1 冻结后，类型与关系只追加，不改名、不删除，废弃只在元数据中标注；新变体一律追加在枚举末尾，代码不得依赖 `EntityType` 的排序。
- 旧客户端遇到新类型时不静默降级：同步与存储层用不透明信封保留原始 JCS 字节与 `ontology_revision`，只解析已知修订号的记录，未知记录存而不解、照常转发、不参与实体计算（sync.md 第 7 节）。
- 属性名与取值词表、平台注册表的格式细节、词典与校验器清单是规则包数据，新增不改契约、不改变任何 ID；2.6 的冻结小表与命名空间前缀表属于契约，只追加。
