# ADR-0030 实体类型与关系的扩充：62 个类型、52 个关系，规范值纯函数加 canon_v，作用域前缀与锚定软实体

- 状态：已接受（「虚构值分级」一节被 ADR-0031 修订：测试数据的号码类取值按真实格式生成，不再要求人为标记段）
- 日期：2026-11-30
- 决策编号：D27
- 相关需求：ERS-001、ERS-003、ERS-004、ERS-006、ERS-010、EXT-005、EXT-006、EXT-007、EXT-008、EXT-012、EXT-013、LLM-004、GRF-002、PRS-014、SEC-012、RPT-001、ARC-006
- 修订：ADR-0019 的 ID 公式与作用域规则（加入 canon_v，增加作用域前缀与锚定软实体）；其余部分仍然有效
- 规范：[ontology.md](../specs/ontology.md) 是类型、关系、规范值与 ID 规则的唯一事实来源，本文只记录决定与理由

## 背景

M0 的本体规范只有 22 个实体类型（ip、cidr、domain、url、mac、host、business_system、account、credential、private_key、access_key、connection_string、password_hash、certificate、person、organization、department、uscc、phone、email、id_card、bank_card）和 10 个关系类型。2026-11-30 用户提出：实体类型覆盖不足，端口、网站目录、APP、公众号、小程序等都要有类型，实体类型要尽可能覆盖全面。

按安全服务资料（资产台账、扫描输出、渗透测试与漏扫报告、等保测评材料、运维文档、应用与小程序工程）逐类核对，缺口有：

- **端口服务**：「192.0.2.10 开放 3306」没有地方放；url 只能表达地址，不能表达「这台主机上的这个端口」。
- **网站目录与接口**：目录爆破结果、接口文档、后台路径没有类型，只能塞进 url 并丢掉站点语境。
- **APP、小程序、公众号、应用标识**：资料里常见的包名、AppID、`gh_` 号、`__biz` 无处安放，客户的移动端资产清点做不了。
- **备案与合规编号**：ICP、公安、电信许可证、等保、软著、算法备案。
- **云与基础设施**：云账号、云资源 ARN、对象存储桶、容器镜像、Kubernetes 集群、代码仓库。
- **设备与终端标识**：序列号、远程控制设备码、IMEI 与 SIM 标识。
- **身份与金融**：护照与通行证、工号与病历号等机构内编号、社交账号、证券与钱包账户。
- **漏洞与整改项**：公开编号漏洞、报告里的一条问题或事件记录、威胁对象。
- **凭据细分**：令牌、JWT、AppSecret、SNMP 团体字、webhook 等只能笼统归 credential，GRF-002 的弱口令与口令复用口径无法区分。
- **公钥与签名证书**：只有私钥与证书，缺公钥，APP 签名证书与主机密钥无法对齐。

同时，已有的 ID 规则（ADR-0019）不够用：没有规范化版本，规则一改 ID 就悄悄变；账号、端口服务这类依赖作用域的值没有统一的回退规则；软实体只有 UUIDv7，两端对同一份结构化资料各自创建的 APP 会得到不同 ID；关系没有端点约束，也没有区分「同一对端点上的两条不同关系」；同步层遇到旧客户端不认识的新类型会静默丢失信息。

本次设计先由四个视角分别提案，综合后经两路评审，吸收意见后定稿。取舍原则：能用属性表达的不建实体；一个东西只有一个类型；ID 只取决于规范值，不依赖词典、项目状态与其他文档；M0 尚无存量数据，趁此一次定好。

## 决策

### 1. 规模与大类

实体类型由 22 个增至 62 个（新增 40 个），关系类型由 10 个增至 52 个（新增 42 个），实体分 11 个大类：

| 大类 | 类型数 | 类型 |
|---|---|---|
| 网络与 Web 资产 | 10 | ip、cidr、domain、url、mac、service、web_path、asn、wifi、network_zone |
| 移动与互联网应用 | 5 | mobile_app、mini_program、official_account、app_id、chat_group |
| 主机、设备与场所 | 5 | host、device_serial、remote_access_id、mobile_device_id、facility |
| 系统与软件 | 9 | business_system、product、database、file_share、file_path、code_repo、container_image、file_hash、data_asset |
| 云与基础设施 | 4 | cloud_account、cloud_resource、object_bucket、k8s_cluster |
| 身份与权限 | 3 | account、user_group、ad_domain |
| 凭据与密钥 | 8 | credential、private_key、public_key、access_key、connection_string、password_hash、certificate、webhook |
| 组织与人员 | 4 | person、organization、department、uscc |
| 个人身份信息 | 8 | phone、email、id_card、id_document、social_account、member_no、vehicle_id、address |
| 金融 | 2 | bank_card、financial_account |
| 漏洞、事件与合规 | 4 | vulnerability、reported_issue、threat_entity、filing_number |

- 按阶段：M1 的 31 个、M2 的 20 个、M3+ 的 11 个。M1 新增的 9 个类型是 service、web_path、mobile_app、mini_program、official_account、app_id、filing_number、public_key、social_account；M3+ 的类型只预备规则与单元样例，不进内置规则包 v1。
- ID 方式：确定性 45 个，随机（软实体）17 个，其中 5 个可锚定创建；秘密类型 6 个（新增 webhook）。
- 关系按阶段：M1 的 28 个、M2 的 16 个、M3+ 的 8 个。原有 10 个关系保留并扩大端点范围。

### 2. 建模原则

完整表述见 ontology.md 2.1，这里只记决定性的几条：

1. **实体与属性**：满足四项中的至少三项才建实体：可独立定位的离散值；能当跨文档连接键或回答「这是什么资产」；有独立的风险或合规意义；有明确的规范化与校验方式。性别、年龄、版本号、状态码、裸端口号、CWE 编号等是属性。
2. **同一个东西只有一个类型**：地址（url、domain、UNC、`s3://`、`jdbc:`）是载体，被寻址的对象（业务系统、端口服务、文件共享、对象存储桶、代码仓库）是另一回事，用 `has_endpoint`、`connects_to` 连接。同一区间可同时有两个类型的候选提及，但每个类型只代表一件事。
3. **软实体加强标识**：名称有歧义的对象是软实体，其强标识是独立的确定性实体，用 `identified_by` 连接：organization ↔ uscc、mobile_app ↔ app_id、host ↔ device_serial / public_key / cloud_resource。
4. **不设兜底类型**：没有 `unknown` 或 `other`；抽不准的值只保留为提及与候选。
5. **阶段**：类型代码现在全部占位；M3+ 类型在落地前不产出、不接受录入。

### 3. 关键判定边界

完整的判定表见 ontology.md 2.3。

- **url、web_path、service**：带主机的完整地址是 `url`；只有路径、没有主机的目录、页面、接口是 `web_path`；主机加端口加协议是 `service`。`http://192.0.2.10:8080/admin` 产出 url，其中的主机端口嵌套产出 derived 的 service 提及（状态 unverified，不计入开放端口统计），路径不重复抽 web_path。
- **端口**：裸端口号不成实体，保留为 unbound 提及；同块、同行、同表行有 IP 或域名时绑定为 service；显式列表拆成多个 service，范围与 any 不展开（记为 `ports` 属性）。用户说的「端口」就是 `service`。
- **web_path 与 file_path**：URL 里的路径是 `web_path`（ID 含站点）；服务器文件系统上的路径是 `file_path`。「网站目录」两种含义都覆盖；不设「网站」类型，网站是 `channel=website` 的 `business_system`，访问地址是 `url`。
- **mobile_app、app_id、business_system**：`mobile_app` 是产品（软实体），`app_id` 是包名与 AppID（强标识），`business_system` 是后端；手机银行系统与手机银行 APP 分别建实体，用 `has_client` 连接；桌面与 C/S 客户端属于 business_system。
- **mini_program、official_account、app_id**：各是软实体；`wx` 开头的 AppID 单独出现、判不出是小程序还是公众号时，只产出 `app_id`。企业微信、钉钉、飞书自建应用归 `mini_program`（`mp_kind=workplace_app`）。
- **official_account 与 social_account**：有 `gh_`、AppID、`__biz` 绑定或「公众号、服务号、订阅号、视频号」等上下文词的是 `official_account`；个人联系标识是 `social_account`；微信号恰好是手机号时产出两个实体并 `bound_to`，不合并。
- **access_key、app_id、credential**：按平台注册表逐标识族归属：云 IAM 的 AccessKey ID 与可单独使用的 Key 是 `access_key`（整体遮挡）；开放平台上的应用、租户、商户标识是 `app_id`；秘密半边（SecretAccessKey、AppSecret、Token）是 `credential`；三者用 `pairs_with` 配对。
- **credential、webhook、connection_string、url**：整条地址即凭据且命中已知机器人格式的是 `webhook`；带口令的连接串是 `connection_string`；其余带令牌的 URL 仍是 `url`，令牌另抽 `credential` 并 `part_of`。
- **private_key、public_key、certificate**：私钥是秘密，公钥与证书不是；私钥与公钥用同一指纹公式、不同类型、不同 ID，用 `pairs_with` 连接；证书用 DER 的 SHA-256，与密钥靠属性 `spki_sha256` 配对。
- **十六进制摘要与 15 位数字**：同一个 32 / 40 / 64 位十六进制值，按键名与上下文在 credential、password_hash、certificate、file_hash、public_key 之间仲裁，无关键词不产出；15 位数字按键名在 mobile_device_id 与 bank_card 之间仲裁，无键名不抽取。
- **平台自有域名与攻击源**：`weixin.qq.com` 等标 `scope=platform_owned`，不当作客户资产；攻击源与测试方地址标 `party`；暴露面统计只计 party 为 client 或 unknown 的值。

### 4. 规范化版本 canon_v 与冻结规则

- 确定性 ID = `ent_` + hex(HMAC-SHA256(项目 ID 密钥, "entity" ‖ 类型 ‖ canon_v ‖ 规范值))[0..32]。规范值是**纯函数**：只取决于类型与原始值，不依赖词典、项目状态与其他文档。词典（产品、地址、同义词、平台注册表）只产出匹配键与合并建议，不进 ID（EXT-013）。
- `canon_v` 现为 1，契约常量 `CANON_VERSION`。已冻结的规范值规则与 ontology.md 2.6 的冻结小表、共享函数（`host_key()`、`site_key`、`normalize_path()`、秘密查询键表、跟踪参数表、UDP 默认端口表、协议到系统标识粒度表、`account` 系统标识优先级、命名空间前缀表、地址小表、哈希长度到算法）一旦修改，必须升 canon_v，旧 ID 经 `alias_add` 与 `merge` 迁移。追加类型、关系与命名空间前缀不改变任何既有 ID，不升 canon_v（ERS-010）。
- **冻结时机**：类型代码、中文名、大类与 ID 方式在 M1 冻结；各类型的规范值规则随其所在阶段冻结（M1 类型在 M1，M2 类型在 M2，依此类推）。确定性类型在其阶段落地前不产出、不接受录入，所以冻结前调整规范值不影响任何已有 ID。冻结后禁止改名、删除（废弃只在元数据标注）、修改规范化规则。
- 规范值里仍待核对的格式（filing_number 各体系的数字段、id_document、各开放平台标识）必须在所属阶段冻结前核对，或把规范值收窄为整串原值、可解析的子结构放属性，这样以后改进解析不会改 ID；`connection_string` 以原值作规范值也是同一原因。

### 5. 作用域前缀

需要作用域的类型（account、service、web_path、file_path、file_share、user_group、cloud_resource）在作用域无法确定时，规范值整体加前缀 `?doc:<document_id>#`。`document_id` 是文档 ID，按文件内容派生，各端一致；内容相同的文件是同一文档（ING-005），作用域也相同。

- 「不跨文档自动合并」由构造保证；之后靠 `has_account`、`hosted_on`、`has_path` 等关系与 `merge` 决定收敛。
- 短主机名、localhost、loopback、0.0.0.0、link-local、通配地址不能作全局主机键；它们绑定到文档所属主机，否则整体加前缀。
- 取消原规范中 `account` 等类型的 `?` 与 `sys:` 回退写法：确定性 ID 下相同规范值就是同一个实体，「不自动合并」用回退写法无法实现。

### 6. 锚定软实体

规则凭强标识（app_id、DNS 域名、威胁对象名称原文）从结构化来源创建软实体时，ID = `ent_` + hex(HMAC-SHA256(项目 ID 密钥, "soft" ‖ 类型 ‖ canon_v ‖ 锚点规范值))[0..32]。适用 mobile_app、mini_program、official_account、ad_domain、threat_entity。

- 两端对同一份资料自动创建的软实体 ID 一致，一端的人工 `confirm`、`alias_add` 在另一端不会悬空；多个锚点出现时用 `merge` 收敛（规范 ID 取最小值）。
- 人工与模型创建仍用 UUIDv7。`IdScheme` 仍只有 Deterministic 与 Random 两个变体，锚定是 Random 类型的 ID 派生选项。

### 7. 提及与关系的可选字段

- **Mention** 增加可选字段：`attributes`（轻量键值，如 `partial`、`unbound`、`derived`、`port_hint`、`credential_kind`）、`parts`（复合提及的附加区间，如表格里分在两个单元格的主机与端口）、`parent`（嵌套提及的父提及 ID）。提及 ID 公式不含提及的值，附加区间进入公式，没有附加区间时与原公式相同。
- **Evidence** 对复合提及可引用多个区间。
- **Relation** 增加可选 `attributes`（轻量键值，不带来源与证据，关系本身已有证据）。
- 新增可选字段不升主版本。

### 8. 关系的身份属性

关系 ID = `rel_` + hex(SHA-256(关系类型 ‖ 起点提及 ID ‖ 终点提及 ID ‖ 身份属性))[0..32]，身份属性按属性名排序，写作 `名=值`；对称关系的两个端点先按字典序排列。各关系声明自己的身份属性：`connects_to`（action、protocol、ports）、`maps_to`（kind、ports）、`has_permission`（permission）、`supplied_by`（role）、`located_at`（role）、`shares_data_with`（channel）。同一对端点上身份属性不同的两条边是两条关系，互不覆盖；其余属性按 Attribute 的单值与多值规则合并（sync.md 第 7 节）。

### 9. 端点表与 xtask 检查

- `RelationType` 在契约里提供 const 的 `endpoints()`（起点类型集、终点类型集）、`identity_attributes()` 与 `phase()`；ontology.md 第 4 节的端点矩阵与它一致。图构建器按端点表校验关系，违反者告警并降低置信度。
- 新增 `cargo xtask ontology`，纳入 `cargo xtask ci`：检查 ontology.md 与 `clairmap-contracts` 的 `EntityType`、`RelationType` 一致（类型清单及其属性，关系的端点表、身份属性与阶段），并检查测试数据工具包 `testdata/tools/fmtkit/conventions.py` 中 `ALL_ENTITY_TYPES` 与 `EntityType` 的代码集合与顺序一致。
- 契约侧加测试：`EntityType::ALL` 对全部变体穷举；`has_permission` 与 `supplied_by` 在同端点、不同身份属性时两条边互不覆盖；遮挡模式下 url 的原文、证据窗口与导出都不含令牌；代码不依赖 `EntityType` 的排序。

### 10. 兼容策略

- **ONTOLOGY_VERSION（主版本）保持 1**：M0 库里与 `schemas/` 都没有存量数据，本次扩充作为 v1 初稿的一部分一次性合入，不升主版本；之后只在破坏性变更时升，并保留旧 Schema。新增 `ONTOLOGY_REVISION`（修订号，现为 1，每次追加类型或关系时递增）与 `CANON_VERSION`，二者与主版本一起写入项目元数据与同步握手。
- **只追加**：M1 冻结后，类型与关系只追加，不改名、不删除；新变体一律追加在枚举末尾。
- **旧客户端不静默降级**：不加 `unknown` 或 `other` 变体。同步与存储层用不透明信封保留原始 JCS 字节与 `ontology_revision`，只解析已知修订号的记录，未知记录存而不解、照常转发、不参与实体计算。原因：`DecisionOp` 的签名输入是 JCS 规范化字节，旧端若解析再序列化，会丢掉未知字段而使签名失效，并破坏 `seq` 连续性。约定写入 sync.md 第 7 节。

### 11. 规则包数据与契约的分界

- **契约**（改动要走本 ADR 的流程）：`EntityType`、`RelationType`、端点表、身份属性、冻结小表、命名空间前缀表、`canon_v`、ID 公式、遮挡合同。
- **规则包数据**（新增不改契约、不改变任何 ID）：属性名与取值词表（`credential_kind`、`product_kind`、`url_kind`、`line_kind`、`hash_algo` 等，其中 `credential_kind` 等标为单值）、平台注册表的格式细节、词典、校验器清单、规则与样例。规则包加载时对属性词表之外的取值告警，避免 `credential_kind` 拼写错误让 GRF-002 静默失效。
- 规则包的字段随之扩展（EXT-005）：`context.required`、`attributes`、`nested`、`bind_siblings`、`fictional_ranges`，类别增加 web、mobile、system、cloud、device、compliance、privacy；`produces` 仍为单值，多类型靠 `nested`。

### 12. 虚构值分级

测试数据里的每个值必须永远不会对应真实的人、单位、应用或资产。按保证强度分 A（标准保留或空间足够大）、B（结构上无法核发）、C（无保留段，只靠固定标记加随机，碰撞概率不得大于 1e-9）、N（名称类，出自登记的虚构词库并人工查重）四级，由检查器计算，登记在 manifest 的 `fictional_grade`。

- 统一测试标记 `7e57`：十六进制类标识嵌入该段，数字类用 `2099` 或 `0000` 段，名称类带虚构单位拼音前缀；标记只用于识别，不构成不碰撞的证明。
- 小空间或稠密分配的标识（QQ 号、商户号、腾讯云 UIN、`gh_`、`__UNI__` 等）不得走 C 级，只能靠结构性不可能或进规则单元样例。
- C 级值只出现在带测试标记的文件里；对外分享的文件、规范文档与规则包样例只用 A 或 B 级。
- 保留段登记为规则包的 `fictional_ranges`，生产校验器放行并打 example 标签，生产与测试走同一条路径。
- 现有 12 个行业语料中的 id_card、phone、bank_card、uscc 按旧规则生成，达不到分级要求；是否收紧并重新生成见 D28，决定前测试数据校验器继续接受旧写法。

### 13. 对 ADR-0019 的修订

ADR-0019 的三层数据、合并如何收敛、集群资产、HLC 与墓碑都不变，修订三处：

1. 确定性实体 ID 的公式加入 `canon_v`：`HMAC(项目 ID 密钥, "entity" ‖ 类型 ‖ canon_v ‖ 规范值)`（ADR-0019「与 v0.1 分析的差异」第 1 条已让所有确定性实体带密钥，此处在其上加版本）。
2. 增加作用域前缀 `?doc:<document_id>#`（第 5 条）。
3. 软实体除 UUIDv7 外，增加锚定创建方式（第 6 条）。

## 备选方案与否决理由

| 方案 | 否决理由 |
|---|---|
| 设 `port` 类型（裸端口号） | 无主机上下文时没有信息量，会形成 22、80、443 这类枢纽节点；并入 `service`，裸端口只留 `port_hint` 属性 |
| 设 `hostname` 或 `subdomain` 类型 | 主机名是 `host` 的别名，子域名是 `domain` 的名称层级与 `registrable_domain` 属性；拆开会让同一个东西有两个类型 |
| 设 `ip_range` 类型 | `cidr` 扩展为同时承载 CIDR 与任意起止范围，无法对齐的写作「起始IP-结束IP」，台账与防火墙放行单大量使用范围，不另立类型 |
| 设 `website`、`api_endpoint`、`h5_page`、`store_listing` | 与 `url` 或 `web_path` 是同一个东西；网站是 `channel=website` 的业务系统，接口是 `web_path` 的 `kind=api`，H5、商店页、下载页等是 `url_kind` |
| 设 `db_instance` | 与 `service` 是同一个东西（DBMS 在 host:port 上监听）；库名、SID 另有 `database`，用 `contains` 绑定到 service |
| 把 `mobile_app` 改名 `client_app` 以容纳桌面客户端 | 用户点名的是 APP；桌面与 C/S 客户端是业务系统的组成部分，不是独立盘点对象。若评测发现需要，类型只追加，M2 再增 `desktop_client`，不影响现有 ID |
| 设 `platform_app`（企业微信、钉钉、飞书自建应用） | 与 `mini_program`、`business_system` 三足鼎立，边界说不清；并入 `mini_program`（`mp_kind=workplace_app`），OAuth 登录应用是 `business_system` 加 `app_id` |
| 按种类拆分 credential（`license_key`、`jwt`、`api_token`、`shared_secret`、`otp_secret` 等） | 同一个值会被两类规则重复命中，`is_secret` 与确定性 ID 的逻辑重复；保持单一类型，用单值属性 `credential_kind` 的封闭词表细分 |
| 把低熵码（cvv、pin、短数字验证码）也升格为 credential 实体，规范值加 class 前缀 | 前缀仍会让 123456 这类值成为枢纽，class 判断仍是规则判断；改为只保留提及、不升格实体，同时避免口令复用误判 |
| 设 `unknown` 或 `other` 兜底类型 | 兜底类型会吞掉本该报告为「未识别」的值，也让旧客户端的静默降级合法化；抽不准的值只保留为提及与候选 |
| `service` 的主机键在能解析出 IP 时改用 IP | 让 ID 依赖其他资料与项目状态，违背规范值是纯函数；保持按文本原样取主机键，同 IP 同端口的域名键 service 由 ERS-007 给出合并建议 |
| `member_no` 的发号机构进规范值 | 机构推断依赖项目元数据与别名，SYN-014 合并项目会改写，已派生的 ID 随之变化；规范值取 `<kind>#<号码>`，机构放属性或 `issued_by` |
| `product` 的 ID 用词典产出的 vendor 与 product | 词典更新会改变 ID；ID 只用名称原文与版本的纯函数，词典归一产出匹配键与合并建议 |
| 以同一签名证书作为 `mobile_app` 的自动合并证据 | 一个主体的多个 APP 常共用证书；只建 `signed_by` 连边，与 ERS-006 的推广一致 |
| `webhook` 只遮令牌段、保留主机与路径前缀 | 要给每个类型定义遮挡函数，收益太小；整条遮挡，与 `is_secret` 的整值遮挡合同一致 |
| `app_id` 命名空间保留 `x-<域名主标签>` 兜底前缀 | 让规则包数据决定 ID；未登记的命名空间不产出，新增平台只追加冻结表 |
| 为 `data_asset` 用确定性 ID | 数据资产按业务含义清点，名称有歧义且常跨库，作软实体；表级对象仍是 `database` 的属性 |

另有一批不建实体的对象，用属性或标签表达：子域名、DNS 记录类型、HTTP 状态码与 title、应用版本与渠道、CWE 与 ATT&CK 编号、等保级别、岗位职务、性别与出生日期等个人属性、生物识别信息、VLAN 与防火墙规则、权限、Windows 服务与注册表键；属性名与取值见 ontology.md 2.4，判定边界见 2.3。

## 后果

- **正面**：端口服务、网站目录、APP、小程序、公众号、备案号、云资源、漏洞与整改项等都有明确类型，用户点名的缺口全部补上；规范值是纯函数加 canon_v，ID 不会因词典更新或解析改进而悄悄变化；作用域前缀与锚定软实体使「不跨文档自动合并」和「两端一致」都由构造保证；关系有端点约束与身份属性，ERS-006 的共享资产不被误合并有了落点；旧客户端遇到新类型不丢信息、不破坏签名。
- **负面**：类型多了，规则包、校验器与评测集的工作量显著增加（M1 新增 9 个类型各需规则样例与测试数据）；冻结后只能追加，规范值写错的代价是升 canon_v 并迁移；`?doc` 前缀会使短主机名、相对路径、未带系统的账号在每个文档里各成一个实体，要靠关系与 `merge` 收敛；旧客户端对新类型只能存而不解；测试数据工具包要改（类型清单、配额、校验器默认拒绝、manifest 字段），12 个行业语料可能要重新生成（D28）。
- **后续工作**：
  1. **契约**：`EntityType` 增至 62 个变体，`id_scheme()` 的随机集合为 17 个，`is_secret()` 增加 webhook，新增 `category()`；`RelationType` 增至 52 个变体与 `endpoints()`、`identity_attributes()`、`phase()`；`Mention`、`Relation` 增加可选字段；新增 `ONTOLOGY_REVISION` 与 `CANON_VERSION`；规则包契约加字段与类别；重新生成 `schemas/`。
  2. **项目元数据**：记录 `ontology_revision` 与 `canon_v`（ERS-010）。
  3. **同步层**：不透明信封与未知记录的处理写入 sync.md 第 7 节，M4 实现。
  4. **词典与平台注册表**：M1 前定好文件格式与更新机制（EXT-013）；filing_number 与各开放平台标识的格式须官方文档逐项核对，并在所属阶段冻结前用评测集验证。
  5. **测试数据**：类型清单与契约一致，按行业画像声明配额；validate 对每个类型默认拒绝；manifest 的 planted 增加 attributes、fictional_grade、normalized、parts；新增安全工具输出、渗透测试报告、漏扫报告、等保整改清单、暴露面清单、应急响应报告等场景；README 的虚构值规则增补分级与允许清单。
  6. **需求与追溯**：需求清单升 v0.7（新增 ERS-010、EXT-012、EXT-013、PRS-014），AGENTS.md 增加 `cargo xtask ontology`，CHANGELOG 记一条；类型覆盖用 xtask 一致性检查，追溯矩阵仍按需求编号计。
  7. **D28**：行业语料的虚构值规则，待用户决定。

## 评测后复核的默认值

下列问题先按默认值实现，评测集建立后（ARC-012）复核；复核结论改变默认值时，只改规则包数据、策略或追加类型，不改任何既有 ID。

| 问题 | 默认值 | 复核时看什么 |
|---|---|---|
| 词典与注册表的合并建议是否自动成为 merge 决定 | 不自动合并，只进审核队列（EXT-013、ERS-008） | 两端各自生成相同建议时决定是否幂等；自动合并只限于确定性高的条目（同一 `product_key`、同一行政区划补全结果）是否可接受 |
| `?doc` 前缀的碎片化 | 不自动合并；短主机名（db01:3306）、SQL Server 命名实例、相对路径、未带系统的账号在每个文档里各成一个实体 | 用评测集量化碎片程度，决定是否提供「同项目同短名自动合并」的可选策略（项目级开关，不进 ID） |
| `member_no` 跨机构 | 发号机构不进 ID，同 kind 同号码在多机构共存的项目里会合成一个实体，不作自动合并依据 | 是否接受该代价；是否把发号机构原文（不经词典、不经项目元数据）作为可选 ID 成分，须在 `member_no` 的规范值冻结（M2 落地时）前决定 |
| `web_path` 的 80 与 443 同站 | `site_key` 把 80 与 443 视为同一站点，同一主机上 http 与 https 内容不同的情形会被合并 | 是否接受；是否允许人工拆分 |
| 无 scheme 的 host/path（`oa.example/login`） | 按 `url` 处理，规范值写作 `//host/path`，并记 `scheme_inferred`，避免 http 与 https 被错误等同 | 是否在 M1 落地；规范写法是否需要调整 |
| `desktop_client` | 不设，桌面与 C/S 客户端归 business_system | 评测发现柜面、HIS、Electron 一类客户端需要独立盘点时，M2 追加类型（只追加，不影响现有 ID） |
| `reported_issue` 与 GRF 发现的印证 | 只区分二者，不建关系 | 是否需要 `confirmed_by` 一类关系，由 GRF 条目决定 |
| `pii_class`（None、Personal、Sensitive、Conditional） | 本版未纳入，SEC-012 只管秘密值，GRF-002 的「大量个人信息暴露」口径暂不扩大 | 个人信息的遮挡是否另设显示选项、是否按 pii_class 计分、未满 14 周岁与位置轨迹的升级规则，需用户决定 |
