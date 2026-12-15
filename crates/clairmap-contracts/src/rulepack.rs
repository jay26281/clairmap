//! 规则包（EXT-005，见 docs/specs/rule-pack.md）。规则包用 TOML 编写，解析后按本结构校验。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::common::{Severity, Signature};
use crate::ontology::{AttributePair, EntityType};

/// 规则包格式版本。
pub const RULE_PACK_VERSION: u32 = 1;

/// 规则包。
///
/// 刻意不实现 `Debug`：规则里的样例文本、属性值与嵌套值是带值的内容（LOG-004）。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RulePack {
    /// 规则包格式版本，当前为 1。
    pub format_version: u32,
    /// 反向域名形式的唯一 ID。
    pub id: String,
    /// 名称。
    pub name: String,
    /// 规则包版本（语义化版本）。
    pub version: String,
    /// 要求的最低引擎版本（`clairmap_rules::ENGINE_VERSION`，ADR-0039 D96 第 1 点）；缺省 1。
    /// 引擎版本低于它的包加载失败（`engine_too_old`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub min_engine: Option<u32>,
    /// 说明。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// 规则；规则 ID 在包内唯一。
    pub rules: Vec<Rule>,
    /// 示例值与文档保留段：登记官方示例值（AWS 官方示例密钥、卡组织公开测试卡号等单个值）
    /// 与标准文档保留段（RFC 5737 文档地址段、`*.example` 保留域名等）。规范值命中时给提及打
    /// `example` 标签并降低置信度，不丢弃（EXT-008）；校验器不因此放宽，测试数据与真实资料
    /// 走同一条校验路径（ontology.md 2.5，ADR-0031）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub example_ranges: Vec<ExampleRange>,
    /// 官方规则包的签名。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<Signature>,
}

/// 规则。
///
/// 刻意不实现 `Debug`：样例文本与属性值是带值的内容（LOG-004）。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    /// 规则 ID，全局引用写作 `<包 ID>/<规则 ID>`。
    pub id: String,
    /// 名称。
    pub name: String,
    /// 类别。
    pub category: RuleCategory,
    /// 严重度。
    pub severity: Severity,
    /// 基础置信度，0–1；缺省 0.5（ADR-0039 D96 第 2 点）。校验器通过取它，没有校验器的减 0.1，
    /// 上下文关键词命中加 `context.weight`，结果夹在 [0, 1]。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 0.0, max = 1.0))]
    pub confidence: Option<f64>,
    /// 最低放宽级别（ADR-0042 D122）；缺省 L0，L1/L2 只产出待判断候选。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relax_level: Option<RelaxLevel>,
    /// 单个匹配的最大字节数；缺省 2048，上限 65536（ADR-0039 D94 第 2 点）。超长的候选丢弃并计数。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 65_536))]
    pub max_len: Option<u32>,
    /// 抽取值的香农熵下限（bit/字符，按 Unicode 字符计，0–8）；不到下限的候选丢弃，计进无效丢弃。
    /// 缺省不检查。只看主提及的值；声明 `partial` 的候选与号码类（手机号、身份证、银行卡）的掩码值不检查。
    /// n 个字符的值熵最多 log2(n)：口令类规则不要设下限，占位值用 `exclude` 挡。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 0.0, max = 8.0))]
    pub min_entropy: Option<f64>,
    /// 产出的实体类型；分类规则可不填。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub produces: Option<EntityType>,
    /// 命中时给文件或块打的标签。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// 匹配器。
    pub matcher: Matcher,
    /// 校验器，全部通过才算命中。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub validators: Vec<Validator>,
    /// 上下文：必需词与加权词。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<ContextBoost>,
    /// 命中的提及上附加的属性：静态值，或取自命名捕获组（如 `credential_kind`、`platform`）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attributes: Vec<RuleAttribute>,
    /// 一次命中同时产出的嵌套提及（如连接串里的主机端口、口令）。`produces` 仍是单值，
    /// 主提及的类型由它决定；嵌套提及的类型各自声明。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nested: Vec<NestedMention>,
    /// 同级键路径绑定：在结构化配置里，命中的键与共享同一上级路径的同级键组成一个整体
    /// （如 `spring.datasource.url` 与同级的 `username`、`password`）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bind_siblings: Vec<SiblingBinding>,
    /// 从严格层秘密规则的主正则捕获账号描述（ADR-0054）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub describes: Option<Describes>,
    /// 排除模式（正则）：匹配到抽取值时丢弃该命中。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<String>,
    /// 正样例与负样例。
    #[serde(default)]
    pub examples: Examples,
    /// 是否默认启用。
    #[serde(default = "crate::common::default_true")]
    pub enabled: bool,
}

/// 放宽级别（ADR-0042 D122）。规则声明的是最低级别，抽取指定的是最高级别。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub enum RelaxLevel {
    /// 严格规则。
    #[default]
    L0,
    /// 有邻近键名或关键词的候选。
    L1,
    /// 不要求关键词的保守形态候选。
    L2,
}

impl TryFrom<u8> for RelaxLevel {
    type Error = &'static str;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::L0),
            1 => Ok(Self::L1),
            2 => Ok(Self::L2),
            _ => Err("放宽级别必须是 0、1 或 2"),
        }
    }
}

impl From<RelaxLevel> for u8 {
    fn from(level: RelaxLevel) -> Self {
        level as u8
    }
}

impl JsonSchema for RelaxLevel {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "RelaxLevel".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "integer",
            "minimum": 0,
            "maximum": 2
        })
    }
}

/// 规则类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RuleCategory {
    /// 网络：IP、网段、域名、MAC 等网络标识。
    Network,
    /// 身份：身份证、手机号、邮箱。
    Identity,
    /// 金融：银行卡、金融账户号。
    Finance,
    /// 凭据：口令、私钥、公钥、令牌、访问密钥、连接串、口令哈希、证书、Webhook。
    Credential,
    /// 组织：统一社会信用代码等。
    Organization,
    /// Web：端口服务、网站目录与接口（web_path）、URL。
    Web,
    /// 移动与互联网应用：APP、小程序、公众号、应用与开放平台标识、群聊。
    Mobile,
    /// 系统与软件：产品与版本、数据库、文件共享、文件路径、代码仓库、容器镜像、文件哈希、数据资产、网络区域。
    System,
    /// 云：云账号、云资源标识、对象存储桶、Kubernetes 集群。
    Cloud,
    /// 设备：设备序列号、远程控制设备标识、移动终端与 SIM 标识、机房与场所。
    Device,
    /// 合规与安全事件：漏洞编号、已报告问题、威胁对象、备案与许可编号。
    Compliance,
    /// 隐私：机构内编号、其他证件号、社交账号、车辆标识、地址的规则，以及个人信息（PII）标签规则。
    Privacy,
    /// 分类：文件与内容分类打标签。
    Classification,
    /// 自定义。
    Custom,
}

/// 匹配器。
///
/// 不认识的字段一律拒绝：把 `exclude`、`validators` 这类规则级字段误写进匹配器时要报错，不能静默忽略。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Matcher {
    /// 多模式关键词匹配（Aho-Corasick）。
    Keywords {
        /// 词表；只引用词典时可以为空（序列化时仍写出空数组，旧包的 JSON 形态不变）。
        #[serde(default)]
        terms: Vec<String>,
        /// 引用的词典 ID（ADR-0039 D96 第 1 点、D97 第 1 点）：与 `terms` 二选一或并用；
        /// 引用的是 `kind = keywords` 的词典，引擎为它合成规则 `dict/<词典 ID>`。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dictionary: Option<String>,
        /// 忽略大小写。
        #[serde(default)]
        case_insensitive: bool,
        /// 要求 ASCII 词边界。
        #[serde(default)]
        whole_word: bool,
    },
    /// 正则：Rust `regex` 语法，线性时间，不支持回溯引用与环视（EXT-004）。
    Regex {
        /// 正则表达式。
        pattern: String,
        /// 作为抽取值的命名捕获组；缺省取整个匹配。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value_group: Option<String>,
    },
    /// 键值匹配（ADR-0039 D96 第 1 点、D98 第 6 点）：匹配 IR 的 `key_value` 与 `metadata` 块
    /// （键名为 `key` 或 `name`）。配置文件、密钥元数据、移动应用包元数据都走它。
    KeyValue {
        /// 键名：与键路径的末段比较（大小写不敏感），如 `password`、`url`。
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        keys: Vec<String>,
        /// 对整个键路径的正则（如 `^spring\.datasource\.`）；与 `keys` 至少填一项，可以并用。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key_pattern: Option<String>,
        /// 对块文本的正则；缺省取整个块文本。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value_pattern: Option<String>,
        /// 作为抽取值的命名捕获组（`value_pattern` 里的组）；缺省取整个匹配。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value_group: Option<String>,
    },
    /// YARA 规则，用于分类，产出标签（EXT-003）；规则语义以 YARA 4.5 为准（ADR-0039 D92）。
    Yara {
        /// 规则源码。
        source: String,
    },
}

/// 校验器。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Validator {
    /// 银行卡号 Luhn 校验。
    Luhn,
    /// 居民身份证号校验位（GB 11643）与出生日期。
    IdCard,
    /// 统一社会信用代码校验位（GB 32100）。
    Uscc,
    /// IPv4 地址。
    Ipv4,
    /// IPv6 地址。
    Ipv6,
    /// 域名。
    Domain,
    /// 邮箱。
    Email,
    /// URL。
    Url,
    /// MAC 地址。
    Mac,
    /// 中国大陆手机号段。
    Phone,
    /// 端口号（0–65535）。
    Port,
    /// 网站目录 / Web 路径。
    WebPath,
    /// 移动终端标识 IMEI（含校验位）。
    Imei,
    /// SIM 卡标识 IMSI。
    Imsi,
    /// SIM 卡标识 ICCID（含校验位）。
    Iccid,
    /// 机读旅行证件（MRZ）的校验位。
    Mrz,
    /// 车牌号。
    Plate,
    /// 车辆识别代号 VIN（含校验位）。
    Vin,
    /// 国际银行账号 IBAN（含校验位）。
    Iban,
    /// Base58Check 编码（比特币地址等，含校验和）。
    Base58check,
    /// Bech32 / Bech32m 编码。
    Bech32,
    /// 以太坊地址的 EIP-55 校验和大小写。
    Eip55,
    /// BIP-39 助记词（词表与校验和）。
    Bip39,
    /// BitLocker 恢复密钥的格式。
    Bitlocker,
    /// 漏洞编号 CVE。
    Cve,
    /// ICP 备案号的省份简称。
    IcpProvince,
    /// 包 URL（purl）。
    Purl,
    /// SSH 单行公钥。
    SshPubkey,
    /// SubjectPublicKeyInfo（SPKI）的 base64 形态。
    Spki,
    /// JSON Web Token（JWT）。
    Jwt,
    /// UUID。
    Uuid,
    /// Base32 编码。
    Base32,
    /// Base64 编码。
    Base64,
    /// 行政区划名称。
    AdminDivision,
    /// 平台标识（按平台注册表的格式）。
    PlatformId,
}

/// 上下文：命中位置前后 `window` 字节内的关键词，既可以是必需词，也可以是加权词，两者并存。
///
/// `keywords` 与 `required` 至少填一项；填了 `keywords` 时 `weight` 须大于 0。
/// 这两条由规则包加载时校验，不在 Schema 里表达。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ContextBoost {
    /// 加权词：窗口内出现任一词时，置信度加 `weight`。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    /// 必需词：窗口内至少出现其中一个词才算命中，否则丢弃该命中。
    /// 包名、QQ 号、IMEI、十六进制摘要、远程控制码、web_path 等易误报的规则靠它收窄。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required: Vec<String>,
    /// 窗口大小（字节），对 `keywords` 与 `required` 都适用。
    pub window: u32,
    /// 加权值；只在填了 `keywords` 时使用，缺省为 0。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub weight: f64,
}

/// 供 `skip_serializing_if` 使用。
fn is_zero(value: &f64) -> bool {
    *value == 0.0
}

/// 命中的提及上附加的一条属性。`value` 与 `group` 恰好填一项，由规则包加载时校验。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RuleAttribute {
    /// 属性名，如 `credential_kind`、`platform`、`line_kind`；名称与取值词表见 ontology.md 2.4。
    pub name: String,
    /// 静态值。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// 取值的命名捕获组：属性值是该组在本次命中里匹配到的文本。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

/// 嵌套提及：一次命中除主提及外，再产出一个类型不同的提及，并与主提及建立关系。
/// 嵌套提及记下主提及为父提及（遮挡与导出按 span 级处理）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NestedMention {
    /// 嵌套提及的实体类型。
    #[serde(rename = "type")]
    pub entity_type: EntityType,
    /// 嵌套提及取自哪个命名捕获组。
    pub group: String,
    /// 与主提及的关系。
    pub relation: NestedRelation,
    /// 嵌套提及上附加的属性，如 `derived`；写法同规则的 `attributes`。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attributes: Vec<RuleAttribute>,
}

/// 嵌套提及与主提及的关系；起点与终点的方向见各变体。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NestedRelation {
    /// `part_of`：嵌套提及是主提及的子项（嵌套提及 → 主提及），如 URL 里的令牌、连接串里的口令。
    PartOf,
    /// `points_to`：主提及指向嵌套提及（主提及 → 嵌套提及），如连接串指向的服务与库。
    PointsTo,
    /// `served_by`：主提及由嵌套提及提供（主提及 → 嵌套提及），如 URL 由其主机端口对应的服务提供。
    ServedBy,
}

/// 同级键路径绑定的一项：命中的键所在的上级路径下，名为 `key` 的同级键的值也产出一个提及，
/// 并与主提及建立关系（方向同 [`NestedRelation`]）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SiblingBinding {
    /// 同级键名，不含上级路径：命中 `spring.datasource.url` 时，`username` 指 `spring.datasource.username`。
    pub key: String,
    /// 该键的值产出的实体类型。
    #[serde(rename = "type")]
    pub entity_type: EntityType,
    /// 与主提及的关系。
    pub relation: NestedRelation,
}

/// 示例值与文档保留段的一项：某个实体类型里官方公布的示例值，或标准保留的一段取值。
/// 命中时打 `example` 标签并降低置信度（EXT-008）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExampleRange {
    /// 适用的实体类型。
    #[serde(rename = "type")]
    pub entity_type: EntityType,
    /// 匹配方式。
    pub method: ExampleMethod,
    /// 匹配值，含义随 `method` 而定。
    pub value: String,
    /// 说明：这一项为什么是示例值或保留段，如 `RFC 5737 文档地址段`、`AWS 官方文档示例 AccessKey`。
    pub description: String,
}

/// 示例值与文档保留段的匹配方式；匹配对象是实体的规范值（ontology.md 2.2）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExampleMethod {
    /// 前缀：规范值以 `value` 开头。
    Prefix,
    /// 后缀：规范值以 `value` 结尾，如域名的 `.example`。
    Suffix,
    /// 网段：规范值是落在 CIDR `value` 内的 IP，或被它包含的网段；只用于 `ip` 与 `cidr`。
    Cidr,
    /// 正则：Rust `regex` 语法，对规范值整串匹配。
    Regex,
    /// 精确：规范值与 `value` 完全相同，用于单个示例值，如 `AKIAIOSFODNN7EXAMPLE`。
    Exact,
}

/// 样例。
///
/// 刻意不实现 `Debug`：样例文本是带值的内容（LOG-004）。
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Examples {
    /// 正样例：必须命中。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub positive: Vec<Example>,
    /// 负样例：必须不命中。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub negative: Vec<Example>,
}

/// 一个样例。
///
/// 刻意不实现 `Debug`：样例文本是带值的内容（LOG-004）。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Example {
    /// 样例文本。
    pub text: String,
    /// 期望抽取到的值。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect: Option<String>,
    /// 期望的实体类型（ADR-0039 D96 第 1 点）；缺省取规则的 `produces`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect_type: Option<EntityType>,
    /// 期望的规范值。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect_normalized: Option<String>,
    /// 期望附带的属性（名称与取值都要对上）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expect_attributes: Vec<AttributePair>,
    /// 期望是否带 `example` 标记。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect_example: Option<bool>,
    /// 期望同时产出的嵌套提及（类型与值都要对上）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expect_nested: Vec<ExpectedNested>,
    /// 核对账号描述中指定的捕获内容与映射后的账号类型。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect_describes: Option<ExpectedDescription>,
}

/// 样例里期望的一条嵌套提及（ADR-0039 D96 第 1 点）。
///
/// 刻意不实现 `Debug`：值是带值的内容（LOG-004）。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExpectedNested {
    /// 嵌套提及的实体类型。
    #[serde(rename = "type")]
    pub entity_type: EntityType,
    /// 嵌套提及的值。
    pub value: String,
}

/// 账号描述所用的命名捕获组。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Describes {
    pub target_group: String,
    pub class_group: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose_group: Option<String>,
}

/// 正样例要核对的账号描述字段。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExpectedDescription {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose: Option<String>,
}

/// 本文件登记的契约（ARC-006）。新增对外类型时在这里加一行，再运行 `cargo xtask schema`。
pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::contract;
    vec![contract::<RulePack>("rules.pack", RULE_PACK_VERSION)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ext_005_rule_pack_parses_and_rejects_unknown_fields() {
        let mut pack = serde_json::json!({
            "format_version": 1,
            "id": "clairmap.builtin.credentials",
            "name": "内置凭据规则",
            "version": "1.0.0",
            "rules": [{
                "id": "cred.password-assignment",
                "name": "口令赋值",
                "category": "credential",
                "severity": "high",
                "produces": "credential",
                "matcher": {
                    "type": "regex",
                    "pattern": "(?i)password\\s*=\\s*(?P<value>\\S+)",
                    "value_group": "value"
                },
                "examples": {
                    "positive": [{ "text": "password=Admin@123", "expect": "Admin@123" }],
                    "negative": [{ "text": "password: ${DB_PASSWORD}" }]
                }
            }]
        });
        let parsed: RulePack = serde_json::from_value(pack.clone()).expect("规则包可以解析");
        let rule = &parsed.rules[0];
        assert!(rule.enabled, "规则默认启用");
        assert!(matches!(rule.matcher, Matcher::Regex { .. }));
        assert_eq!(rule.examples.positive.len(), 1);
        pack["rules"][0]["unknown"] = serde_json::json!(1);
        assert!(serde_json::from_value::<RulePack>(pack).is_err());
    }

    #[test]
    fn ext_005_relax_level_is_an_optional_bounded_integer() {
        let mut pack = extended_pack();
        let omitted: RulePack = serde_json::from_value(pack.clone()).expect("允许省略");
        assert_eq!(
            omitted.rules[0].relax_level.unwrap_or_default(),
            RelaxLevel::L0
        );
        let omitted = serde_json::to_value(&omitted).expect("序列化");
        assert!(omitted["rules"][0].get("relax_level").is_none());

        for level in [RelaxLevel::L0, RelaxLevel::L1, RelaxLevel::L2] {
            let number = u8::from(level);
            pack["rules"][0]["relax_level"] = serde_json::json!(number);
            let parsed: RulePack = serde_json::from_value(pack.clone()).expect("合法级别");
            assert_eq!(parsed.rules[0].relax_level, Some(level));
            let serialized = serde_json::to_value(&parsed).expect("序列化");
            assert_eq!(serialized["rules"][0]["relax_level"], number);
        }
        for invalid in [
            serde_json::json!(-1),
            serde_json::json!(3),
            serde_json::json!(1.5),
            serde_json::json!("L1"),
        ] {
            pack["rules"][0]["relax_level"] = invalid;
            assert!(serde_json::from_value::<RulePack>(pack.clone()).is_err());
        }
        let schema = crate::find_contract("rules.pack").expect("已登记").schema();
        assert_eq!(schema["$defs"]["RelaxLevel"]["type"], "integer");
        assert_eq!(schema["$defs"]["RelaxLevel"]["minimum"], 0);
        assert_eq!(schema["$defs"]["RelaxLevel"]["maximum"], 2);
    }

    /// 带全部新增字段的规则包。
    fn extended_pack() -> serde_json::Value {
        serde_json::json!({
            "format_version": 1,
            "id": "clairmap.builtin.web",
            "name": "内置 Web 与应用规则",
            "version": "1.0.0",
            "rules": [{
                "id": "conn.jdbc-url",
                "name": "JDBC 连接串",
                "category": "credential",
                "severity": "high",
                "produces": "connection_string",
                "matcher": {
                    "type": "regex",
                    "pattern": "jdbc:(?P<driver>[a-z0-9]+)://(?P<hostport>[^/\\s]+)/(?P<db>\\w+)"
                },
                "context": { "required": ["jdbc", "datasource"], "window": 80 },
                "attributes": [
                    { "name": "credential_kind", "value": "password" },
                    { "name": "driver", "group": "driver" }
                ],
                "nested": [
                    {
                        "type": "service",
                        "group": "hostport",
                        "relation": "points_to",
                        "attributes": [{ "name": "derived", "value": "true" }]
                    },
                    { "type": "database", "group": "db", "relation": "points_to" }
                ],
                "bind_siblings": [
                    { "key": "username", "type": "account", "relation": "part_of" },
                    { "key": "password", "type": "credential", "relation": "part_of" }
                ]
            }],
            "example_ranges": [
                {
                    "type": "ip",
                    "method": "cidr",
                    "value": "192.0.2.0/24",
                    "description": "RFC 5737 文档地址段 TEST-NET-1"
                },
                {
                    "type": "domain",
                    "method": "suffix",
                    "value": ".example",
                    "description": "RFC 2606 保留顶级域"
                },
                {
                    "type": "access_key",
                    "method": "exact",
                    "value": "AKIAIOSFODNN7EXAMPLE",
                    "description": "AWS 官方文档示例 AccessKey"
                },
                {
                    "type": "bank_card",
                    "method": "exact",
                    "value": "4111111111111111",
                    "description": "卡组织公开测试卡号"
                }
            ]
        })
    }

    #[test]
    fn ext_005_rule_pack_new_fields_round_trip_and_stay_optional() {
        let pack = extended_pack();
        let parsed: RulePack = serde_json::from_value(pack).expect("新增字段可以解析");
        let again: RulePack =
            serde_json::from_value(serde_json::to_value(&parsed).expect("序列化"))
                .expect("重新解析");
        assert!(again == parsed, "序列化后再解析应与原值相同");

        let rule = &parsed.rules[0];
        let context = rule.context.as_ref().expect("有 context");
        assert!(context.keywords.is_empty() && context.weight == 0.0);
        assert_eq!(context.required, ["jdbc", "datasource"]);
        assert_eq!(rule.attributes[0].value.as_deref(), Some("password"));
        assert_eq!(rule.attributes[1].group.as_deref(), Some("driver"));
        assert_eq!(rule.nested[0].entity_type, EntityType::Service);
        assert_eq!(rule.nested[0].relation, NestedRelation::PointsTo);
        assert_eq!(rule.nested[0].attributes[0].name, "derived");
        assert_eq!(rule.bind_siblings[1].entity_type, EntityType::Credential);
        assert_eq!(parsed.example_ranges[0].method, ExampleMethod::Cidr);
        assert_eq!(parsed.example_ranges[1].entity_type, EntityType::Domain);
        assert_eq!(parsed.example_ranges[2].method, ExampleMethod::Exact);
        assert_eq!(parsed.example_ranges[2].entity_type, EntityType::AccessKey);
        assert_eq!(parsed.example_ranges[2].value, "AKIAIOSFODNN7EXAMPLE");

        // 旧写法不受影响：没有新字段时解析成功，序列化也不写出它们
        let old = serde_json::json!({
            "format_version": 1,
            "id": "clairmap.builtin.network",
            "name": "内置网络规则",
            "version": "1.0.0",
            "rules": [{
                "id": "net.ipv4",
                "name": "IPv4",
                "category": "network",
                "severity": "info",
                "produces": "ip",
                "matcher": { "type": "regex", "pattern": "\\d+(?:\\.\\d+){3}" },
                "context": { "keywords": ["ip", "地址"], "window": 40, "weight": 0.5 }
            }]
        });
        let parsed: RulePack = serde_json::from_value(old).expect("旧规则包可以解析");
        let value = serde_json::to_value(&parsed).expect("序列化");
        assert!(value.get("example_ranges").is_none());
        let rule = value["rules"][0].as_object().expect("对象");
        for key in ["attributes", "nested", "bind_siblings"] {
            assert!(!rule.contains_key(key), "空的 {key} 不应序列化");
        }
        assert_eq!(value["rules"][0]["context"]["weight"], 0.5);
        assert!(value["rules"][0]["context"].get("required").is_none());
    }

    #[test]
    fn ext_005_rule_pack_new_structures_reject_unknown_fields_and_values() {
        for pointer in [
            "/rules/0/nested/0",
            "/rules/0/attributes/0",
            "/rules/0/bind_siblings/0",
            "/rules/0/context",
            "/rules/0/matcher",
            "/example_ranges/0",
        ] {
            let mut pack = extended_pack();
            pack.pointer_mut(pointer)
                .expect("指针有效")
                .as_object_mut()
                .expect("对象")
                .insert("unknown".to_string(), serde_json::json!(1));
            assert!(
                serde_json::from_value::<RulePack>(pack).is_err(),
                "{pointer} 应拒绝未知字段"
            );
        }
        let mut pack = extended_pack();
        pack["rules"][0]["nested"][0]["relation"] = serde_json::json!("contains");
        assert!(
            serde_json::from_value::<RulePack>(pack).is_err(),
            "嵌套关系只允许 part_of、points_to、served_by"
        );
        let mut pack = extended_pack();
        pack["example_ranges"][0]["method"] = serde_json::json!("range");
        assert!(
            serde_json::from_value::<RulePack>(pack).is_err(),
            "匹配方式只允许 prefix、suffix、cidr、regex、exact"
        );
        // 旧字段名已改为 example_ranges，规则包不再接受 fictional_ranges（D28）
        let mut pack = extended_pack();
        let ranges = pack["example_ranges"].take();
        pack["fictional_ranges"] = ranges;
        pack.as_object_mut().expect("对象").remove("example_ranges");
        assert!(
            serde_json::from_value::<RulePack>(pack).is_err(),
            "fictional_ranges 已改名为 example_ranges"
        );
        let mut pack = extended_pack();
        pack["rules"][0]["nested"][0]["type"] = serde_json::json!("no_such_type");
        assert!(serde_json::from_value::<RulePack>(pack).is_err());
    }

    #[test]
    fn ext_005_rule_categories_cover_the_new_entity_groups() {
        let expected = [
            "network",
            "identity",
            "finance",
            "credential",
            "organization",
            "web",
            "mobile",
            "system",
            "cloud",
            "device",
            "compliance",
            "privacy",
            "classification",
            "custom",
        ];
        for name in expected {
            let category: RuleCategory =
                serde_json::from_value(serde_json::json!(name)).expect("类别可以解析");
            assert_eq!(serde_json::to_value(category).expect("序列化"), name);
        }
        assert!(serde_json::from_value::<RuleCategory>(serde_json::json!("other")).is_err());
    }

    /// 切片 8 的契约追加（ADR-0039 D96 第 1 点）全部是可选的：切片 7 及以前的规则包照常解析，序列化也不写出新字段。
    #[test]
    fn ext_005_pack_contract_additions_are_backward_compatible() {
        // 切片 7 的写法：没有 min_engine、confidence、max_len、dictionary、expect_*。
        let old = serde_json::json!({
            "format_version": 1,
            "id": "clairmap.builtin.network",
            "name": "内置网络规则",
            "version": "1.0.0",
            "rules": [{
                "id": "net.ipv4",
                "name": "IPv4",
                "category": "network",
                "severity": "info",
                "produces": "ip",
                "matcher": { "type": "keywords", "terms": ["localhost"], "case_insensitive": true },
                "validators": ["ipv4", "ipv6"],
                "examples": { "positive": [{ "text": "192.0.2.1", "expect": "192.0.2.1" }] }
            }]
        });
        let parsed: RulePack = serde_json::from_value(old).expect("旧规则包可以解析");
        assert_eq!(parsed.min_engine, None);
        let rule = &parsed.rules[0];
        assert_eq!(
            (rule.confidence, rule.max_len, rule.min_entropy),
            (None, None, None)
        );
        assert!(
            matches!(&rule.matcher, Matcher::Keywords { dictionary: None, terms, .. } if terms.len() == 1 && terms[0] == "localhost")
        );
        let example = &rule.examples.positive[0];
        assert_eq!(example.expect_type, None);
        assert_eq!(example.expect_normalized, None);
        assert!(example.expect_attributes.is_empty());
        assert_eq!(example.expect_example, None);
        assert!(example.expect_nested.is_empty());
        // 序列化不写出新字段。
        let value = serde_json::to_value(&parsed).expect("序列化");
        assert!(value.get("min_engine").is_none());
        let rule_value = &value["rules"][0];
        for absent in ["confidence", "max_len", "min_entropy"] {
            assert!(rule_value.get(absent).is_none(), "{absent}");
        }
        assert!(rule_value["matcher"].get("dictionary").is_none());
        let example_value = &rule_value["examples"]["positive"][0];
        for absent in [
            "expect_type",
            "expect_normalized",
            "expect_attributes",
            "expect_example",
            "expect_nested",
        ] {
            assert!(example_value.get(absent).is_none(), "{absent}");
        }

        // 新字段都能解析，往返一致。
        let new = serde_json::json!({
            "format_version": 1,
            "id": "clairmap.config",
            "name": "配置里的键值",
            "version": "1.0.0",
            "min_engine": 1,
            "rules": [{
                "id": "cfg.password",
                "name": "口令键",
                "category": "credential",
                "severity": "high",
                "produces": "credential",
                "confidence": 0.8,
                "max_len": 4096,
                "min_entropy": 2.5,
                "matcher": {
                    "type": "key_value",
                    "keys": ["password", "passwd"],
                    "key_pattern": "^spring\\.datasource\\.",
                    "value_pattern": "(?P<value>[^\\s]+)",
                    "value_group": "value"
                },
                "examples": {
                    "positive": [{
                        "text": "spring.datasource.password=Admin@123",
                        "expect": "Admin@123",
                        "expect_type": "credential",
                        "expect_normalized": "Admin@123",
                        "expect_attributes": [{ "name": "credential_kind", "value": "password" }],
                        "expect_example": false,
                        "expect_nested": [{ "type": "account", "value": "root" }]
                    }]
                }
            }]
        });
        let parsed: RulePack = serde_json::from_value(new).expect("新规则包可以解析");
        let rule = &parsed.rules[0];
        assert_eq!(parsed.min_engine, Some(1));
        assert_eq!(rule.confidence, Some(0.8));
        assert_eq!(rule.max_len, Some(4096));
        assert_eq!(rule.min_entropy, Some(2.5));
        assert!(matches!(
            &rule.matcher,
            Matcher::KeyValue { keys, key_pattern: Some(_), value_pattern: Some(_), value_group: Some(group) }
                if keys.len() == 2 && keys[0] == "password" && keys[1] == "passwd" && group == "value"
        ));
        let example = &rule.examples.positive[0];
        assert_eq!(example.expect_type, Some(EntityType::Credential));
        assert_eq!(example.expect_normalized.as_deref(), Some("Admin@123"));
        assert_eq!(example.expect_attributes[0].name, "credential_kind");
        assert_eq!(example.expect_example, Some(false));
        assert!(
            example.expect_nested
                == [ExpectedNested {
                    entity_type: EntityType::Account,
                    value: "root".to_string()
                }],
            "嵌套提及的期望：类型与值"
        );
        let again: RulePack =
            serde_json::from_value(serde_json::to_value(&parsed).expect("序列化"))
                .expect("重新解析");
        assert!(again == parsed, "往返一致");

        // 新结构拒绝未知字段；取值范围由 Schema 约束。
        let mut bad = serde_json::to_value(&parsed).expect("序列化");
        bad["rules"][0]["examples"]["positive"][0]["expect_nested"][0]["unknown"] =
            serde_json::json!(1);
        assert!(serde_json::from_value::<RulePack>(bad).is_err());
        // 取值范围写在 Schema 里（加载时的范围检查由引擎按它做，契约的反序列化只管类型）。
        let schema = crate::find_contract("rules.pack").expect("已登记").schema();
        let rule_schema = &schema["$defs"]["Rule"]["properties"];
        assert_eq!(rule_schema["max_len"]["maximum"], 65_536);
        assert_eq!(rule_schema["confidence"]["maximum"], 1.0);
        assert_eq!(rule_schema["min_entropy"]["maximum"], 8.0);
        assert_eq!(schema["properties"]["min_engine"]["minimum"], 1);
    }

    #[test]
    fn ext_005_new_validators_use_snake_case_names() {
        let expected = [
            (Validator::Port, "port"),
            (Validator::WebPath, "web_path"),
            (Validator::Imei, "imei"),
            (Validator::Imsi, "imsi"),
            (Validator::Iccid, "iccid"),
            (Validator::Mrz, "mrz"),
            (Validator::Plate, "plate"),
            (Validator::Vin, "vin"),
            (Validator::Iban, "iban"),
            (Validator::Base58check, "base58check"),
            (Validator::Bech32, "bech32"),
            (Validator::Eip55, "eip55"),
            (Validator::Bip39, "bip39"),
            (Validator::Bitlocker, "bitlocker"),
            (Validator::Cve, "cve"),
            (Validator::IcpProvince, "icp_province"),
            (Validator::Purl, "purl"),
            (Validator::SshPubkey, "ssh_pubkey"),
            (Validator::Spki, "spki"),
            (Validator::Jwt, "jwt"),
            (Validator::Uuid, "uuid"),
            (Validator::Base32, "base32"),
            (Validator::Base64, "base64"),
            (Validator::AdminDivision, "admin_division"),
            (Validator::PlatformId, "platform_id"),
        ];
        assert_eq!(expected.len(), 25, "ADR-0039 D96 第 1 点追加 25 个校验器");
        for (validator, name) in expected {
            assert_eq!(
                serde_json::to_value(validator).expect("序列化"),
                serde_json::json!(name)
            );
            let back: Validator =
                serde_json::from_value(serde_json::json!(name)).expect("可以解析");
            assert_eq!(back, validator);
        }
        // 切片 7 的 12 个校验器的名字不变。
        for (validator, name) in [
            (Validator::Luhn, "luhn"),
            (Validator::IdCard, "id_card"),
            (Validator::Uscc, "uscc"),
            (Validator::Ipv4, "ipv4"),
            (Validator::Ipv6, "ipv6"),
            (Validator::Domain, "domain"),
            (Validator::Email, "email"),
            (Validator::Url, "url"),
            (Validator::Mac, "mac"),
            (Validator::Phone, "phone"),
        ] {
            assert_eq!(
                serde_json::to_value(validator).expect("序列化"),
                serde_json::json!(name)
            );
        }
    }

    #[test]
    fn ext_012_nested_relations_use_snake_case_names() {
        for (relation, name) in [
            (NestedRelation::PartOf, "part_of"),
            (NestedRelation::PointsTo, "points_to"),
            (NestedRelation::ServedBy, "served_by"),
        ] {
            assert_eq!(serde_json::to_value(relation).expect("序列化"), name);
        }
    }
}
