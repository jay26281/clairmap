//! 实体本体（ERS-001、ERS-010，见 docs/specs/ontology.md）。
//!
//! 实体类型（第 2 节）与关系类型（第 4 节）的代码、中文名、大类、ID 方式、端点、身份属性与阶段，
//! 以规范文档里的表格为准；`cargo xtask ontology` 检查本文件与文档逐项一致。
//! 改动这里的类型表，必须同步改文档；类型与关系只追加，新变体一律追加在枚举末尾，
//! 代码不得依赖 [`EntityType`] 的排序。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::common::{Evidence, Hlc, RecordMeta, Span};

/// 本体主版本：只在破坏性变更时递增，并保留旧 Schema（ontology.md 第 7 节）。
pub const ONTOLOGY_VERSION: u32 = 1;

/// 本体修订号：每次追加实体类型或关系类型时递增，不改主版本。
/// 与 [`ONTOLOGY_VERSION`]、[`CANON_VERSION`] 一起写入项目元数据与同步握手；
/// 同步与存储层据此只解析已知修订号的记录（ontology.md 第 7 节）。
pub const ONTOLOGY_REVISION: u32 = 1;

/// 规范化版本号 canon_v（ERS-010）：确定性实体 ID = HMAC(项目 ID 密钥, "entity" ‖ 类型 ‖ canon_v ‖ 规范值)。
/// 已冻结的规范值规则、ontology.md 2.6 的冻结小表与共享函数一旦修改就必须递增本值，
/// 旧 ID 经 `alias_add` 与 `merge` 迁移；追加类型、关系与命名空间前缀不改变任何既有 ID，不递增（第 3 节）。
pub const CANON_VERSION: u32 = 1;

/// 实体类型（ontology.md 第 2 节）。序列化名称就是 2.2 类型总表里的类型代码。
///
/// 前 22 个变体是 M0 之初的类型，其后 40 个按 2.2 的先后追加；
/// [`EntityType::ALL`] 的顺序是 2.2 的行序，不是声明顺序。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum EntityType {
    /// IP 地址。
    Ip,
    /// 网段 / IP 范围。
    Cidr,
    /// 域名。
    Domain,
    /// URL。
    Url,
    /// MAC 地址。
    Mac,
    /// 邮箱。
    Email,
    /// 电话号码。
    Phone,
    /// 公民身份号码。
    IdCard,
    /// 银行卡号。
    BankCard,
    /// 统一社会信用代码。
    Uscc,
    /// 账号。
    Account,
    /// 口令、令牌与其他静态秘密。
    Credential,
    /// 私钥。
    PrivateKey,
    /// 访问密钥（云 AK 与第三方 API Key）。
    AccessKey,
    /// 连接串。
    ConnectionString,
    /// 口令哈希。
    PasswordHash,
    /// 证书。
    Certificate,
    /// 主机。
    Host,
    /// 业务系统。
    BusinessSystem,
    /// 人员。
    Person,
    /// 组织。
    Organization,
    /// 部门。
    Department,
    // ---- 以下 40 个类型在 M0 扩充时追加，按 ontology.md 2.2 的先后；新变体一律追加在末尾 ----
    /// 端口服务。
    Service,
    /// 网站目录 / Web 路径（含 API）。
    WebPath,
    /// 自治系统号。
    Asn,
    /// 无线网络（SSID）。
    Wifi,
    /// 网络区域 / 安全域。
    NetworkZone,
    /// APP。
    MobileApp,
    /// 小程序（含快应用、元服务、平台内应用）。
    MiniProgram,
    /// 公众号（含各平台官方号）。
    OfficialAccount,
    /// 应用与开放平台标识。
    AppId,
    /// 群聊。
    ChatGroup,
    /// 设备序列号与资产编号。
    DeviceSerial,
    /// 远程控制设备标识。
    RemoteAccessId,
    /// 移动终端与 SIM 标识。
    MobileDeviceId,
    /// 机房与场所。
    Facility,
    /// 产品与版本。
    Product,
    /// 数据库与库名。
    Database,
    /// 文件共享。
    FileShare,
    /// 服务器文件路径。
    FilePath,
    /// 代码仓库。
    CodeRepo,
    /// 容器镜像。
    ContainerImage,
    /// 文件哈希。
    FileHash,
    /// 数据资产 / 数据集。
    DataAsset,
    /// 云账号与租户。
    CloudAccount,
    /// 云资源标识 / ARN。
    CloudResource,
    /// 对象存储桶。
    ObjectBucket,
    /// Kubernetes 集群。
    K8sCluster,
    /// 用户组与角色。
    UserGroup,
    /// 目录域与工作组。
    AdDomain,
    /// 公钥 / 主机密钥。
    PublicKey,
    /// 机器人 Webhook 地址。
    Webhook,
    /// 其他证件号（护照、通行证、军警证件）。
    IdDocument,
    /// 社交与即时通讯账号。
    SocialAccount,
    /// 机构内编号（工号、学号、病历号、客户号、社保与公积金号、单据号）。
    MemberNo,
    /// 车辆标识（车牌、车架号）。
    VehicleId,
    /// 地址。
    Address,
    /// 金融账户号（银行账号、证券账户、钱包地址）。
    FinancialAccount,
    /// 漏洞编号。
    Vulnerability,
    /// 已报告的安全问题与事件。
    ReportedIssue,
    /// 威胁对象（恶意软件、攻击工具、威胁组织）。
    ThreatEntity,
    /// 备案与许可编号。
    FilingNumber,
}

/// 实体类型的大类，对应 ontology.md 2.2 的 `####` 小节，供界面分组使用。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum EntityCategory {
    /// 网络与 Web 资产：IP、网段、域名、URL、端口服务、网站目录等。
    Network,
    /// 移动与互联网应用：APP、小程序、公众号及其平台标识。
    Application,
    /// 主机、设备与场所：主机、设备标识、机房与场所。
    Device,
    /// 系统与软件：业务系统、产品、数据库、文件共享、代码仓库等。
    Software,
    /// 云与基础设施：云账号、云资源、对象存储桶、Kubernetes 集群。
    Cloud,
    /// 身份与权限：账号、用户组、目录域。
    Identity,
    /// 凭据与密钥：口令、私钥、公钥、访问密钥、连接串、证书、Webhook。
    Credential,
    /// 组织与人员：人员、组织、部门、统一社会信用代码。
    Organization,
    /// 个人身份信息：电话、邮箱、证件号、社交账号、机构内编号等。
    Pii,
    /// 金融：银行卡号与金融账户号。
    Finance,
    /// 漏洞、事件与合规：漏洞编号、已报告问题、威胁对象、备案与许可编号。
    Compliance,
}

impl EntityCategory {
    /// 全部大类，顺序与 ontology.md 2.2 的小节顺序一致。
    pub const ALL: [Self; 11] = [
        Self::Network,
        Self::Application,
        Self::Device,
        Self::Software,
        Self::Cloud,
        Self::Identity,
        Self::Credential,
        Self::Organization,
        Self::Pii,
        Self::Finance,
        Self::Compliance,
    ];

    /// 大类的中文名，即 2.2 里 `####` 标题的原文。
    pub const fn name_zh(self) -> &'static str {
        match self {
            Self::Network => "网络与 Web 资产",
            Self::Application => "移动与互联网应用",
            Self::Device => "主机、设备与场所",
            Self::Software => "系统与软件",
            Self::Cloud => "云与基础设施",
            Self::Identity => "身份与权限",
            Self::Credential => "凭据与密钥",
            Self::Organization => "组织与人员",
            Self::Pii => "个人身份信息",
            Self::Finance => "金融",
            Self::Compliance => "漏洞、事件与合规",
        }
    }
}

/// 实体类型或关系类型的落地阶段（ontology.md 2.1 第 10 条）：从该阶段起规则与抽取才产出它，
/// 此前不产出、不接受录入。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OntologyPhase {
    /// M1：本阶段。
    M1,
    /// M2：下一阶段。
    M2,
    /// M3 及以后：此前只在规则包里预备规则与单元样例，不进内置规则包 v1（EXT-006）。
    M3Plus,
}

impl OntologyPhase {
    /// 文档里的写法：`M1`、`M2`、`M3+`。
    pub const fn label(self) -> &'static str {
        match self {
            Self::M1 => "M1",
            Self::M2 => "M2",
            Self::M3Plus => "M3+",
        }
    }
}

/// 实体 ID 的生成方式（见 docs/specs/ontology.md 第 3 节）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdScheme {
    /// 确定性：`ent_` + HMAC(项目 ID 密钥, "entity" ‖ 类型 ‖ canon_v ‖ 规范值) 的前 32 位十六进制，
    /// 各端独立计算结果一致。
    Deterministic,
    /// 随机：UUIDv7，靠别名与合并日志收敛。可锚定的类型（[`EntityType::anchorable`]）在规则凭强标识
    /// 从结构化来源创建时，改用 HMAC(项目 ID 密钥, "soft" ‖ 类型 ‖ canon_v ‖ 锚点规范值)。
    Random,
}

/// 2.2 类型总表里「ID」列的三种写法。
#[derive(Debug, Clone, Copy)]
enum IdColumn {
    /// 确定性。
    Deterministic,
    /// 随机。
    Random,
    /// 随机（可锚定）。
    RandomAnchorable,
}

/// 2.2 类型总表的一行（大类、中文、ID、秘、阶段）。
#[derive(Debug, Clone, Copy)]
struct TypeRow {
    name_zh: &'static str,
    category: EntityCategory,
    id: IdColumn,
    secret: bool,
    phase: OntologyPhase,
}

impl TypeRow {
    const fn new(
        name_zh: &'static str,
        category: EntityCategory,
        id: IdColumn,
        secret: bool,
        phase: OntologyPhase,
    ) -> Self {
        Self {
            name_zh,
            category,
            id,
            secret,
            phase,
        }
    }
}

impl EntityType {
    /// 全部实体类型，顺序是 ontology.md 2.2 的行序（不是枚举的声明顺序）。
    pub const ALL: [Self; 62] = [
        Self::Ip,
        Self::Cidr,
        Self::Domain,
        Self::Url,
        Self::Mac,
        Self::Service,
        Self::WebPath,
        Self::Asn,
        Self::Wifi,
        Self::NetworkZone,
        Self::MobileApp,
        Self::MiniProgram,
        Self::OfficialAccount,
        Self::AppId,
        Self::ChatGroup,
        Self::Host,
        Self::DeviceSerial,
        Self::RemoteAccessId,
        Self::MobileDeviceId,
        Self::Facility,
        Self::BusinessSystem,
        Self::Product,
        Self::Database,
        Self::FileShare,
        Self::FilePath,
        Self::CodeRepo,
        Self::ContainerImage,
        Self::FileHash,
        Self::DataAsset,
        Self::CloudAccount,
        Self::CloudResource,
        Self::ObjectBucket,
        Self::K8sCluster,
        Self::Account,
        Self::UserGroup,
        Self::AdDomain,
        Self::Credential,
        Self::PrivateKey,
        Self::PublicKey,
        Self::AccessKey,
        Self::ConnectionString,
        Self::PasswordHash,
        Self::Certificate,
        Self::Webhook,
        Self::Person,
        Self::Organization,
        Self::Department,
        Self::Uscc,
        Self::Phone,
        Self::Email,
        Self::IdCard,
        Self::IdDocument,
        Self::SocialAccount,
        Self::MemberNo,
        Self::VehicleId,
        Self::Address,
        Self::BankCard,
        Self::FinancialAccount,
        Self::Vulnerability,
        Self::ReportedIssue,
        Self::ThreatEntity,
        Self::FilingNumber,
    ];

    /// 2.2 类型总表中该类型的一行。match 穷举且不带通配分支：新增变体必须在此登记，否则编译失败。
    const fn row(self) -> TypeRow {
        use EntityCategory as C;
        use IdColumn as I;
        use OntologyPhase as P;
        match self {
            Self::Ip => TypeRow::new("IP 地址", C::Network, I::Deterministic, false, P::M1),
            Self::Cidr => {
                TypeRow::new("网段 / IP 范围", C::Network, I::Deterministic, false, P::M1)
            }
            Self::Domain => TypeRow::new("域名", C::Network, I::Deterministic, false, P::M1),
            Self::Url => TypeRow::new("URL", C::Network, I::Deterministic, false, P::M1),
            Self::Mac => TypeRow::new("MAC 地址", C::Network, I::Deterministic, false, P::M1),
            Self::Service => TypeRow::new("端口服务", C::Network, I::Deterministic, false, P::M1),
            Self::WebPath => TypeRow::new(
                "网站目录 / Web 路径（含 API）",
                C::Network,
                I::Deterministic,
                false,
                P::M1,
            ),
            Self::Asn => TypeRow::new("自治系统号", C::Network, I::Deterministic, false, P::M3Plus),
            Self::Wifi => TypeRow::new("无线网络（SSID）", C::Network, I::Random, false, P::M3Plus),
            Self::NetworkZone => {
                TypeRow::new("网络区域 / 安全域", C::Network, I::Random, false, P::M2)
            }
            Self::MobileApp => {
                TypeRow::new("APP", C::Application, I::RandomAnchorable, false, P::M1)
            }
            Self::MiniProgram => TypeRow::new(
                "小程序（含快应用、元服务、平台内应用）",
                C::Application,
                I::RandomAnchorable,
                false,
                P::M1,
            ),
            Self::OfficialAccount => TypeRow::new(
                "公众号（含各平台官方号）",
                C::Application,
                I::RandomAnchorable,
                false,
                P::M1,
            ),
            Self::AppId => TypeRow::new(
                "应用与开放平台标识",
                C::Application,
                I::Deterministic,
                false,
                P::M1,
            ),
            Self::ChatGroup => TypeRow::new("群聊", C::Application, I::Deterministic, false, P::M2),
            Self::Host => TypeRow::new("主机", C::Device, I::Random, false, P::M1),
            Self::DeviceSerial => TypeRow::new(
                "设备序列号与资产编号",
                C::Device,
                I::Deterministic,
                false,
                P::M2,
            ),
            Self::RemoteAccessId => TypeRow::new(
                "远程控制设备标识",
                C::Device,
                I::Deterministic,
                false,
                P::M2,
            ),
            Self::MobileDeviceId => TypeRow::new(
                "移动终端与 SIM 标识",
                C::Device,
                I::Deterministic,
                false,
                P::M2,
            ),
            Self::Facility => TypeRow::new("机房与场所", C::Device, I::Random, false, P::M3Plus),
            Self::BusinessSystem => TypeRow::new("业务系统", C::Software, I::Random, false, P::M1),
            Self::Product => {
                TypeRow::new("产品与版本", C::Software, I::Deterministic, false, P::M2)
            }
            Self::Database => TypeRow::new("数据库与库名", C::Software, I::Random, false, P::M2),
            Self::FileShare => {
                TypeRow::new("文件共享", C::Software, I::Deterministic, false, P::M2)
            }
            Self::FilePath => TypeRow::new(
                "服务器文件路径",
                C::Software,
                I::Deterministic,
                false,
                P::M3Plus,
            ),
            Self::CodeRepo => TypeRow::new("代码仓库", C::Software, I::Deterministic, false, P::M2),
            Self::ContainerImage => {
                TypeRow::new("容器镜像", C::Software, I::Deterministic, false, P::M3Plus)
            }
            Self::FileHash => {
                TypeRow::new("文件哈希", C::Software, I::Deterministic, false, P::M3Plus)
            }
            Self::DataAsset => TypeRow::new(
                "数据资产 / 数据集",
                C::Software,
                I::Random,
                false,
                P::M3Plus,
            ),
            Self::CloudAccount => {
                TypeRow::new("云账号与租户", C::Cloud, I::Deterministic, false, P::M2)
            }
            Self::CloudResource => {
                TypeRow::new("云资源标识 / ARN", C::Cloud, I::Deterministic, false, P::M2)
            }
            Self::ObjectBucket => {
                TypeRow::new("对象存储桶", C::Cloud, I::Deterministic, false, P::M2)
            }
            Self::K8sCluster => {
                TypeRow::new("Kubernetes 集群", C::Cloud, I::Random, false, P::M3Plus)
            }
            Self::Account => TypeRow::new("账号", C::Identity, I::Deterministic, false, P::M1),
            Self::UserGroup => {
                TypeRow::new("用户组与角色", C::Identity, I::Deterministic, false, P::M2)
            }
            Self::AdDomain => TypeRow::new(
                "目录域与工作组",
                C::Identity,
                I::RandomAnchorable,
                false,
                P::M2,
            ),
            Self::Credential => TypeRow::new(
                "口令、令牌与其他静态秘密",
                C::Credential,
                I::Deterministic,
                true,
                P::M1,
            ),
            Self::PrivateKey => TypeRow::new("私钥", C::Credential, I::Deterministic, true, P::M1),
            Self::PublicKey => TypeRow::new(
                "公钥 / 主机密钥",
                C::Credential,
                I::Deterministic,
                false,
                P::M1,
            ),
            Self::AccessKey => TypeRow::new(
                "访问密钥（云 AK 与第三方 API Key）",
                C::Credential,
                I::Deterministic,
                true,
                P::M1,
            ),
            Self::ConnectionString => {
                TypeRow::new("连接串", C::Credential, I::Deterministic, true, P::M1)
            }
            Self::PasswordHash => {
                TypeRow::new("口令哈希", C::Credential, I::Deterministic, true, P::M1)
            }
            Self::Certificate => {
                TypeRow::new("证书", C::Credential, I::Deterministic, false, P::M1)
            }
            Self::Webhook => TypeRow::new(
                "机器人 Webhook 地址",
                C::Credential,
                I::Deterministic,
                true,
                P::M2,
            ),
            Self::Person => TypeRow::new("人员", C::Organization, I::Random, false, P::M1),
            Self::Organization => TypeRow::new("组织", C::Organization, I::Random, false, P::M1),
            Self::Department => TypeRow::new("部门", C::Organization, I::Random, false, P::M1),
            Self::Uscc => TypeRow::new(
                "统一社会信用代码",
                C::Organization,
                I::Deterministic,
                false,
                P::M1,
            ),
            Self::Phone => TypeRow::new("电话号码", C::Pii, I::Deterministic, false, P::M1),
            Self::Email => TypeRow::new("邮箱", C::Pii, I::Deterministic, false, P::M1),
            Self::IdCard => TypeRow::new("公民身份号码", C::Pii, I::Deterministic, false, P::M1),
            Self::IdDocument => TypeRow::new(
                "其他证件号（护照、通行证、军警证件）",
                C::Pii,
                I::Deterministic,
                false,
                P::M2,
            ),
            Self::SocialAccount => {
                TypeRow::new("社交与即时通讯账号", C::Pii, I::Deterministic, false, P::M1)
            }
            Self::MemberNo => TypeRow::new(
                "机构内编号（工号、学号、病历号、客户号、社保与公积金号、单据号）",
                C::Pii,
                I::Deterministic,
                false,
                P::M2,
            ),
            Self::VehicleId => TypeRow::new(
                "车辆标识（车牌、车架号）",
                C::Pii,
                I::Deterministic,
                false,
                P::M3Plus,
            ),
            Self::Address => TypeRow::new("地址", C::Pii, I::Deterministic, false, P::M3Plus),
            Self::BankCard => TypeRow::new("银行卡号", C::Finance, I::Deterministic, false, P::M1),
            Self::FinancialAccount => TypeRow::new(
                "金融账户号（银行账号、证券账户、钱包地址）",
                C::Finance,
                I::Deterministic,
                false,
                P::M2,
            ),
            Self::Vulnerability => {
                TypeRow::new("漏洞编号", C::Compliance, I::Deterministic, false, P::M2)
            }
            Self::ReportedIssue => TypeRow::new(
                "已报告的安全问题与事件",
                C::Compliance,
                I::Random,
                false,
                P::M2,
            ),
            Self::ThreatEntity => TypeRow::new(
                "威胁对象（恶意软件、攻击工具、威胁组织）",
                C::Compliance,
                I::RandomAnchorable,
                false,
                P::M3Plus,
            ),
            Self::FilingNumber => TypeRow::new(
                "备案与许可编号",
                C::Compliance,
                I::Deterministic,
                false,
                P::M1,
            ),
        }
    }

    /// 类型的中文名，即 2.2 表格「中文」列的原文。
    pub const fn name_zh(self) -> &'static str {
        self.row().name_zh
    }

    /// 类型所属的大类。
    pub const fn category(self) -> EntityCategory {
        self.row().category
    }

    /// 类型落地的阶段。
    pub const fn phase(self) -> OntologyPhase {
        self.row().phase
    }

    /// 该类型实体的 ID 生成方式。
    pub const fn id_scheme(self) -> IdScheme {
        match self.row().id {
            IdColumn::Deterministic => IdScheme::Deterministic,
            IdColumn::Random | IdColumn::RandomAnchorable => IdScheme::Random,
        }
    }

    /// 是否可锚定：规则凭强标识从结构化来源创建软实体时，用锚点规范值派生 ID，
    /// 两端对同一份资料得到同一个 ID（ontology.md 2.1 第 7 条）。可锚定的类型都是随机 ID 类型。
    pub const fn anchorable(self) -> bool {
        matches!(self.row().id, IdColumn::RandomAnchorable)
    }

    /// 是否为秘密值：遮挡模式下，界面、命令输出与导出中都会遮挡（SEC-012、RPT-001）。
    pub const fn is_secret(self) -> bool {
        self.row().secret
    }
}

/// 提及：抽取器在某个块的某个区间抽到的原始值，不可变（ERS-002）。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Mention {
    /// 提及 ID：由块 ID、区间（含 `parts` 里的附加区间）、抽取器与类型派生，不含提及的值。
    pub id: String,
    /// 文档 ID。
    pub document_id: String,
    /// 块 ID。
    pub block_id: String,
    /// 块文本内的区间。
    pub span: Span,
    /// 实体类型。同一区间可以有多个类型的候选提及，全部保留，到实体推导阶段仲裁（EXT-012）。
    #[serde(rename = "type")]
    pub entity_type: EntityType,
    /// 原始值。
    pub raw: String,
    /// 规范值（EXT-007）。
    pub normalized: String,
    /// 产生该提及的抽取器。
    pub extractor: Extractor,
    /// 置信度，0–1。
    pub confidence: f32,
    /// 轻量键值属性，如 `partial`（掩码值）、`unbound`（未绑定的裸端口）、`derived`（由父值推导）、
    /// `port_hint`、`credential_kind`；属性名与取值词表见 ontology.md 2.4。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attributes: Vec<AttributePair>,
    /// 复合提及的附加区间：值由 `span` 与这些区间按顺序共同组成，如表格里分在两个单元格的主机与端口。
    /// 提及 ID 的计算把它们按顺序纳入，每项写作「块 ID ‖ start ‖ end」；没有附加区间时这一段为空，
    /// 公式与单区间提及相同（ontology.md 第 3 节）。复合提及的每个区间各记一条证据。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<MentionPart>,
    /// 嵌套提及的父提及 ID，如 URL 里的令牌、连接串里的口令；
    /// 遮挡模式下被嵌套的秘密提及覆盖的区间按 span 级遮挡（SEC-012、RPT-001）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// 命中的规则所在的规则包版本（ADR-0039 D94 第 3 点，切片 8 新增）；随重抽取更新。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack_version: Option<String>,
    /// 规范值所用的规范化版本（`CANON_VERSION`，ADR-0039 D94 第 3 点，切片 8 新增）；`normalized` 为空时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub canon_v: Option<u32>,
}

/// 提及或关系上的轻量键值属性，不带来源与证据（提及与关系本身已有证据）。
/// 值只放取值（词表见 ontology.md 2.4），不得放入秘密值原文（LOG-004）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AttributePair {
    /// 属性名，如 `partial`、`derived`、`credential_kind`。
    pub name: String,
    /// 属性值。
    pub value: String,
}

/// 复合提及的附加区间：与 `Mention::span` 同属一个文档，可以在不同的块里。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MentionPart {
    /// 块 ID。
    pub block_id: String,
    /// 块文本内的区间。
    pub span: Span,
}

/// 抽取器标识。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Extractor {
    /// 抽取器 ID：内置规则引擎、插件 ID 或模型任务 ID。
    pub id: String,
    /// 抽取器版本。
    pub version: String,
    /// 命中的规则，写作 `<包 ID>/<规则 ID>`；规则类抽取器填写。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
}

/// 实体或关系的状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// 候选。
    Candidate,
    /// 已确认。
    Confirmed,
    /// 已驳回。
    Rejected,
}

/// 来源。人工来源的置信度最高，人工决定优先于自动决定。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// 规则。
    Rule,
    /// 插件。
    Plugin,
    /// 模型。
    Model,
    /// 人工。
    Human,
}

/// 实体：由提及消解而来，是推导出的结论。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Entity {
    /// 实体 ID。
    pub id: String,
    /// 实体类型。
    #[serde(rename = "type")]
    pub entity_type: EntityType,
    /// 显示名称；秘密值按 SEC-012 的显示模式与 RPT-001 的导出规则处理。
    pub label: String,
    /// 别名及其出处（ERS-004）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<Alias>,
    /// 属性。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attributes: Vec<Attribute>,
    /// 构成该实体的提及 ID。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mentions: Vec<String>,
    /// 状态。
    pub status: Status,
    /// 来源。
    pub source: Source,
    /// 置信度，0–1。
    pub confidence: f32,
    /// 记录元数据。
    pub meta: RecordMeta,
}

/// 别名。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Alias {
    /// 别名。
    pub name: String,
    /// 出处。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<Evidence>,
}

/// 属性。情报类属性多值并存；单值属性按 HLC 最后写入者胜（SYN-004）。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Attribute {
    /// 属性名，如 `importance`、`privileged`、`environment`。
    pub name: String,
    /// 属性值。
    pub value: String,
    /// 是否为单值属性。
    #[serde(default, skip_serializing_if = "crate::common::is_false")]
    pub single_valued: bool,
    /// 来源。
    pub source: Source,
    /// 证据。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<Evidence>,
}

/// 关系类型（见 docs/specs/ontology.md 第 4 节）。序列化名称就是 4.1、4.2 表格里的关系代码。
///
/// 前 10 个变体是 M0 之初的关系（4.1），其后 42 个按 4.2 的先后追加；[`RelationType::ALL`] 与声明顺序一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RelationType {
    /// 对外访问点。
    HasEndpoint,
    /// 解析到（A 与 AAAA 记录）。
    ResolvesTo,
    /// 结构从属。
    Contains,
    /// 系统或明确登录目标上的账号。记录支持可直接引用 IP、域名和 URL。
    HasAccount,
    /// 主体持有或使用的秘密。
    UsesCredential,
    /// 隶属。
    MemberOf,
    /// 负责人、管理员、运营者。
    ResponsibleFor,
    /// 拥有。
    Owns,
    /// 软实体与强标识的绑定。
    IdentifiedBy,
    /// 同一位置共同出现，弱关系，只作消解与分析线索。
    CoOccurs,
    // ---- 以下 42 个关系在 M0 扩充时追加，按 ontology.md 4.2 的先后；新变体一律追加在末尾 ----
    /// CNAME 指向，用于子域名接管分析。
    CnameTo,
    /// 地址或主机上开放的端口服务。
    HasService,
    /// 站点下的目录、页面或接口。
    HasPath,
    /// URL 由哪个端口服务提供，状态 candidate。
    ServedBy,
    /// NAT、端口映射、反向代理、负载均衡。
    MapsTo,
    /// 运行的软件、固件或镜像及版本。
    Runs,
    /// 设备实例的硬件型号。
    HasModel,
    /// 带版本的产品指向无版本的同名产品。
    VersionOf,
    /// 受影响。
    AffectedBy,
    /// 已报告问题是某个公开编号漏洞的实例。
    InstanceOf,
    /// 不同编号库里的同一漏洞，只连边不合并。
    EquivalentTo,
    /// 服务端出示的证书或主机密钥。
    Presents,
    /// 证书主体与 SAN 绑定的名称。
    Certifies,
    /// 应用或安装包的签名证书。
    SignedBy,
    /// 签发机关、发卡行、开户行，只在文本明示时建立。
    IssuedBy,
    /// 成对：私钥、公钥与证书。
    PairsWith,
    /// 秘密能认证到的资源。
    AuthenticatesTo,
    /// 秘密值存放或暴露的位置。
    StoredAt,
    /// 哈希对应的已知明文。
    HashOf,
    /// 授权关系。
    HasPermission,
    /// 承载于。
    HostedOn,
    /// 管理平面：堡垒机、运维平台、云管、域控。
    Manages,
    /// 域信任。
    Trusts,
    /// 观察到、配置或策略放行的访问关系。
    ConnectsTo,
    /// 连接串指向的目标。
    PointsTo,
    /// 开放平台侧的域名白名单。
    AllowsDomain,
    /// 业务系统的客户端或入口应用。
    HasClient,
    /// 对接的第三方服务及其标识。
    IntegratesWith,
    /// 强绑定，强于 co_occurs。
    BoundTo,
    /// 站点或应用级备案。
    FiledAs,
    /// 资产归属或使用单位。
    OwnedBy,
    /// 供应商、开发商、集成商、运维外包。
    SuppliedBy,
    /// 仓库是其源码。
    SourceOf,
    /// 机器人地址向哪个群发消息。
    PostsTo,
    /// 复合值的子项（嵌套提及）。
    PartOf,
    /// 位置与层级。
    LocatedAt,
    /// 接入点广播的无线网络。
    Broadcasts,
    /// 地址段由该自治系统通告。
    AnnouncedBy,
    /// 业务系统处理的数据资产。
    Processes,
    /// 数据共享、对外提供或出境。
    SharesDataWith,
    /// IOC 或受感染对象指向的威胁对象。
    Indicates,
    /// 威胁对象的攻击目标。
    Targets,
}

/// 关系一端的类型范围。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndpointSet {
    /// 不限类型（文档里写作「任意」）。
    Any,
    /// 限定为这些类型，顺序与文档表格一致。
    Types(&'static [EntityType]),
}

impl EndpointSet {
    /// 该类型是否在范围内。
    pub fn contains(self, entity_type: EntityType) -> bool {
        match self {
            Self::Any => true,
            Self::Types(types) => types.contains(&entity_type),
        }
    }
}

/// 一组端点：起点集合到终点集合的全部组合都允许。对称关系的两个方向等价。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EndpointGroup {
    /// 起点类型。
    pub from: EndpointSet,
    /// 终点类型。
    pub to: EndpointSet,
}

/// 端点组的写法 `group!(起点类型, … => 终点类型, …)`，与文档表格里「起点 → 终点」的一组一一对应。
macro_rules! group {
    ($($from:ident),+ => $($to:ident),+) => {
        EndpointGroup {
            from: EndpointSet::Types(&[$(EntityType::$from),+]),
            to: EndpointSet::Types(&[$(EntityType::$to),+]),
        }
    };
}

impl RelationType {
    /// 全部关系类型，顺序与枚举声明一致，也是 ontology.md 4.1、4.2 的行序。
    pub const ALL: [Self; 52] = [
        Self::HasEndpoint,
        Self::ResolvesTo,
        Self::Contains,
        Self::HasAccount,
        Self::UsesCredential,
        Self::MemberOf,
        Self::ResponsibleFor,
        Self::Owns,
        Self::IdentifiedBy,
        Self::CoOccurs,
        Self::CnameTo,
        Self::HasService,
        Self::HasPath,
        Self::ServedBy,
        Self::MapsTo,
        Self::Runs,
        Self::HasModel,
        Self::VersionOf,
        Self::AffectedBy,
        Self::InstanceOf,
        Self::EquivalentTo,
        Self::Presents,
        Self::Certifies,
        Self::SignedBy,
        Self::IssuedBy,
        Self::PairsWith,
        Self::AuthenticatesTo,
        Self::StoredAt,
        Self::HashOf,
        Self::HasPermission,
        Self::HostedOn,
        Self::Manages,
        Self::Trusts,
        Self::ConnectsTo,
        Self::PointsTo,
        Self::AllowsDomain,
        Self::HasClient,
        Self::IntegratesWith,
        Self::BoundTo,
        Self::FiledAs,
        Self::OwnedBy,
        Self::SuppliedBy,
        Self::SourceOf,
        Self::PostsTo,
        Self::PartOf,
        Self::LocatedAt,
        Self::Broadcasts,
        Self::AnnouncedBy,
        Self::Processes,
        Self::SharesDataWith,
        Self::Indicates,
        Self::Targets,
    ];

    /// 允许的端点组，数据照抄 ontology.md 第 4 节表格的「起点 → 终点」列（`；` 分隔的各组）。
    /// 图构建器按它校验关系，违反者告警并降低置信度。match 穷举：新增关系必须在此登记。
    pub const fn endpoints(self) -> &'static [EndpointGroup] {
        match self {
            Self::HasEndpoint => &[
                group!(BusinessSystem, Host, MobileApp, MiniProgram, OfficialAccount, ObjectBucket,
                    CodeRepo, K8sCluster, Wifi => Ip, Domain, Url, Service, Cidr),
            ],
            Self::ResolvesTo => &[group!(Domain => Ip)],
            Self::Contains => &[
                group!(Cidr => Ip, Cidr),
                group!(NetworkZone => Cidr, Host, BusinessSystem, NetworkZone),
                group!(Service => Database),
                group!(CloudAccount => CloudResource, ObjectBucket, K8sCluster),
                group!(AdDomain => UserGroup),
            ],
            Self::HasAccount => &[
                group!(BusinessSystem, Host, Service, Database, AdDomain, MobileApp, MiniProgram,
                    OfficialAccount, CodeRepo, CloudAccount, K8sCluster, FileShare, Ip, Domain, Url => Account),
            ],
            Self::UsesCredential => &[
                group!(Account, MobileApp, MiniProgram, OfficialAccount, BusinessSystem, Host,
                    CloudResource => Credential, PrivateKey, AccessKey, ConnectionString,
                    PasswordHash, Webhook),
            ],
            Self::MemberOf => &[
                group!(Person, SocialAccount => Department, Organization, ChatGroup),
                group!(Department => Organization),
                group!(Organization => Organization),
                group!(Account => UserGroup, AdDomain),
                group!(UserGroup => UserGroup),
                group!(Host => AdDomain),
            ],
            Self::ResponsibleFor => &[
                group!(Person, SocialAccount => BusinessSystem, Host, MobileApp, MiniProgram,
                    OfficialAccount, CloudAccount, K8sCluster, FileShare, CodeRepo, ChatGroup),
            ],
            Self::Owns => &[
                group!(Person, Organization => Account, Email, Phone, BankCard, FinancialAccount,
                    VehicleId, MobileDeviceId, SocialAccount, Certificate),
            ],
            Self::IdentifiedBy => &[
                group!(Organization => Uscc, FilingNumber, AppId),
                group!(Person => IdCard, IdDocument, MemberNo),
                group!(Host => DeviceSerial, PublicKey, RemoteAccessId, CloudResource),
                group!(MobileApp, MiniProgram, OfficialAccount, BusinessSystem => AppId),
                group!(MobileApp, Product => FileHash),
                group!(AdDomain => Domain),
                group!(K8sCluster => CloudResource),
            ],
            Self::CoOccurs => &[EndpointGroup {
                from: EndpointSet::Any,
                to: EndpointSet::Any,
            }],
            Self::CnameTo => &[group!(Domain => Domain)],
            Self::HasService => &[group!(Ip, Domain, Host, CloudResource => Service)],
            Self::HasPath => &[
                group!(Service, Url, Domain, Ip => WebPath),
                group!(BusinessSystem => WebPath),
            ],
            Self::ServedBy => &[group!(Url => Service)],
            Self::MapsTo => &[group!(Ip, Service, Host, CloudResource => Ip, Service)],
            Self::Runs => &[
                group!(Host, Service, BusinessSystem, ContainerImage, K8sCluster => Product,
                    ContainerImage),
            ],
            Self::HasModel => &[group!(Host => Product)],
            Self::VersionOf => &[group!(Product => Product)],
            Self::AffectedBy => &[
                group!(Product, Service, Host, Url, WebPath, BusinessSystem, MobileApp, MiniProgram,
                    OfficialAccount, ContainerImage, CloudResource, ObjectBucket => Vulnerability,
                    ReportedIssue),
            ],
            Self::InstanceOf => &[group!(ReportedIssue => Vulnerability)],
            Self::EquivalentTo => &[group!(Vulnerability => Vulnerability)],
            Self::Presents => &[group!(Service, Url => Certificate, PublicKey)],
            Self::Certifies => &[group!(Certificate => Domain, Ip, Email, Organization)],
            Self::SignedBy => &[group!(MobileApp, AppId, FileHash, Product => Certificate)],
            Self::IssuedBy => &[
                group!(Certificate, IdDocument, BankCard, FinancialAccount, MemberNo => Certificate,
                    Organization),
            ],
            Self::PairsWith => &[
                group!(PrivateKey => PublicKey, Certificate),
                group!(PublicKey => Certificate),
                group!(AccessKey, AppId => Credential),
            ],
            Self::AuthenticatesTo => &[
                group!(Credential, AccessKey, PrivateKey, PublicKey, Certificate, ConnectionString,
                    PasswordHash => Host, Service, BusinessSystem, Database, FileShare, Wifi,
                    AdDomain, CloudAccount, ObjectBucket, CodeRepo, K8sCluster, Account),
            ],
            Self::StoredAt => &[
                group!(Credential, AccessKey, PrivateKey, ConnectionString, Webhook, PasswordHash,
                    Certificate => FilePath, CodeRepo, ObjectBucket, FileShare, Url, WebPath,
                    MobileApp, MiniProgram, ChatGroup),
            ],
            Self::HashOf => &[group!(PasswordHash => Credential)],
            Self::HasPermission => &[
                group!(Account, UserGroup, Person => Host, Service, BusinessSystem, Database,
                    FileShare, CloudResource, ObjectBucket, K8sCluster, CodeRepo, DataAsset),
            ],
            Self::HostedOn => &[
                group!(BusinessSystem, Service, Database, FileShare, FilePath, Host => Host,
                    CloudResource, CloudAccount, K8sCluster),
                group!(DataAsset => Database, Service, ObjectBucket, FileShare, BusinessSystem),
            ],
            Self::Manages => &[
                group!(Host, BusinessSystem => Host, BusinessSystem, CloudAccount, K8sCluster,
                    AdDomain),
            ],
            Self::Trusts => &[group!(AdDomain => AdDomain)],
            Self::ConnectsTo => &[
                group!(MobileApp, MiniProgram, OfficialAccount, BusinessSystem, Host, Service, Ip,
                    Cidr, NetworkZone, UserGroup => Service, Domain, Url, Ip, Cidr, NetworkZone,
                    BusinessSystem, Database, FileShare),
            ],
            Self::PointsTo => &[group!(ConnectionString => Service, Database)],
            Self::AllowsDomain => &[group!(MiniProgram, OfficialAccount => Domain)],
            Self::HasClient => &[group!(BusinessSystem => MobileApp, MiniProgram, OfficialAccount)],
            Self::IntegratesWith => &[
                group!(MobileApp, MiniProgram, OfficialAccount, BusinessSystem => AppId, AccessKey,
                    Product),
            ],
            Self::BoundTo => &[
                group!(Account, BankCard, SocialAccount, MobileDeviceId, VehicleId,
                    FinancialAccount, MiniProgram, CloudResource => Phone, Email, MemberNo, IdCard,
                    FinancialAccount, MobileDeviceId, VehicleId, OfficialAccount, Ip, Host),
            ],
            Self::FiledAs => &[
                group!(Domain, MobileApp, MiniProgram, OfficialAccount, BusinessSystem, Organization
                    => FilingNumber),
            ],
            Self::OwnedBy => &[
                group!(BusinessSystem, Host, Domain, Cidr, Asn, MobileApp, MiniProgram,
                    OfficialAccount, CloudAccount, CodeRepo, FileShare, Facility, Database,
                    ObjectBucket, DataAsset => Organization, Department, BusinessSystem),
            ],
            Self::SuppliedBy => {
                &[group!(BusinessSystem, Product, Host, MobileApp, MiniProgram => Organization)]
            }
            Self::SourceOf => {
                &[group!(CodeRepo => BusinessSystem, MobileApp, MiniProgram, ContainerImage)]
            }
            Self::PostsTo => &[group!(Webhook => ChatGroup)],
            Self::PartOf => &[
                group!(Credential, Domain, Ip, Account, Phone, Email, IdCard => ConnectionString,
                    Webhook, Url, MemberNo, Certificate),
            ],
            Self::LocatedAt => &[
                group!(Host, Organization, Department, BusinessSystem, Facility, Address, Person,
                    Wifi => Facility, Address),
            ],
            Self::Broadcasts => &[group!(Mac, Host => Wifi)],
            Self::AnnouncedBy => &[group!(Ip, Cidr => Asn)],
            Self::Processes => &[group!(BusinessSystem => DataAsset)],
            Self::SharesDataWith => {
                &[group!(BusinessSystem, DataAsset => Organization, BusinessSystem)]
            }
            Self::Indicates => &[group!(Ip, Domain, Url, FileHash, FilePath, Host => ThreatEntity)],
            Self::Targets => &[group!(ThreatEntity => Host, BusinessSystem, Organization)],
        }
    }

    /// 是否为对称关系（文档里写作 `↔`）：两个方向等价。
    pub const fn is_symmetric(self) -> bool {
        matches!(
            self,
            Self::CoOccurs | Self::EquivalentTo | Self::PairsWith | Self::Trusts
        )
    }

    /// 身份属性名，按字母序排列：它们进入抽取所得关系的 ID，同一对端点上身份属性不同的两条边是两条关系
    /// （ontology.md 第 3、4 节）。没有身份属性的关系返回空切片。
    pub const fn identity_attributes(self) -> &'static [&'static str] {
        match self {
            Self::MapsTo => &["kind", "ports"],
            Self::HasPermission => &["permission"],
            Self::ConnectsTo => &["action", "ports", "protocol"],
            Self::SuppliedBy => &["role"],
            Self::LocatedAt => &["role"],
            Self::SharesDataWith => &["channel"],
            _ => &[],
        }
    }

    /// 该关系最早可用的阶段。某组端点随其中较晚落地的类型一起可用。
    pub const fn phase(self) -> OntologyPhase {
        use OntologyPhase as P;
        match self {
            Self::HasEndpoint
            | Self::ResolvesTo
            | Self::Contains
            | Self::HasAccount
            | Self::UsesCredential
            | Self::MemberOf
            | Self::ResponsibleFor
            | Self::Owns
            | Self::IdentifiedBy
            | Self::CoOccurs
            | Self::HasService
            | Self::HasPath
            | Self::ServedBy
            | Self::MapsTo
            | Self::Presents
            | Self::Certifies
            | Self::SignedBy
            | Self::PairsWith
            | Self::StoredAt
            | Self::ConnectsTo
            | Self::PointsTo
            | Self::AllowsDomain
            | Self::HasClient
            | Self::IntegratesWith
            | Self::BoundTo
            | Self::FiledAs
            | Self::OwnedBy
            | Self::PartOf => P::M1,
            Self::CnameTo
            | Self::Runs
            | Self::HasModel
            | Self::VersionOf
            | Self::AffectedBy
            | Self::InstanceOf
            | Self::EquivalentTo
            | Self::IssuedBy
            | Self::AuthenticatesTo
            | Self::HasPermission
            | Self::HostedOn
            | Self::Manages
            | Self::Trusts
            | Self::SuppliedBy
            | Self::SourceOf
            | Self::PostsTo => P::M2,
            Self::HashOf
            | Self::LocatedAt
            | Self::Broadcasts
            | Self::AnnouncedBy
            | Self::Processes
            | Self::SharesDataWith
            | Self::Indicates
            | Self::Targets => P::M3Plus,
        }
    }

    /// 端点表是否允许 `from → to`；对称关系两个方向都算。
    pub fn allows(self, from: EntityType, to: EntityType) -> bool {
        let symmetric = self.is_symmetric();
        self.endpoints().iter().any(|group| {
            (group.from.contains(from) && group.to.contains(to))
                || (symmetric && group.from.contains(to) && group.to.contains(from))
        })
    }
}

/// 关系：带证据（GRF-001）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Relation {
    /// 关系 ID：抽取得到的关系由关系类型、两端提及 ID 与身份属性派生，人工添加的用 UUIDv7（第 3 节）。
    pub id: String,
    /// 关系类型。
    #[serde(rename = "type")]
    pub relation_type: RelationType,
    /// 起点实体 ID。
    pub from: String,
    /// 终点实体 ID。
    pub to: String,
    /// 证据。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<Evidence>,
    /// 轻量键值属性，不带来源与证据（关系本身已有证据）。其中该关系类型声明的身份属性
    /// （[`RelationType::identity_attributes`]，如 `connects_to` 的 `action`、`ports`、`protocol`）
    /// 进入关系 ID：同一对端点上身份属性不同的两条边是两条关系，互不覆盖；其余属性不参与 ID。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attributes: Vec<AttributePair>,
    /// 状态。
    pub status: Status,
    /// 来源。
    pub source: Source,
    /// 置信度，0–1。
    pub confidence: f32,
    /// 记录元数据。
    pub meta: RecordMeta,
}

/// 决定：写入操作日志的一条记录（见 docs/specs/sync.md 第 4 节）。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DecisionOp {
    /// 操作 ID（UUIDv7）。
    pub id: String,
    /// 做出决定的客户端 ID。
    pub client_id: String,
    /// 该客户端的操作序号，从 1 开始连续递增。
    pub seq: u64,
    /// HLC 时间戳。
    pub hlc: Hlc,
    /// 决定内容。
    pub decision: Decision,
    /// 来源：人工或自动（规则、插件、模型）。
    pub source: Source,
    /// 备注。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// 设备 Ed25519 签名（base64）；签名输入为去掉本字段后的 JCS 规范化结果。
    pub signature: String,
}

/// 决定内容。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Decision {
    /// 把若干实体并入同一等价类，规范 ID 取最小 ID。
    Merge {
        /// 实体 ID。
        entities: Vec<String>,
    },
    /// 从实体中拆出指定的提及。
    Split {
        /// 被拆分的实体 ID。
        entity: String,
        /// 拆出去的提及 ID。
        mentions: Vec<String>,
    },
    /// 两个实体不是同一对象，之后不再自动合并或推荐。
    CannotLink {
        /// 第一个实体 ID。
        first: String,
        /// 第二个实体 ID。
        second: String,
    },
    /// 确认实体或关系。
    Confirm {
        /// 实体或关系 ID。
        target: String,
    },
    /// 驳回实体或关系。
    Reject {
        /// 实体或关系 ID。
        target: String,
    },
    /// 添加别名。
    AliasAdd {
        /// 实体 ID。
        entity: String,
        /// 别名。
        name: String,
    },
    /// 删除别名。
    AliasRemove {
        /// 实体 ID。
        entity: String,
        /// 别名。
        name: String,
    },
    /// 设置单值属性。
    AttributeSet {
        /// 实体 ID。
        entity: String,
        /// 属性名。
        name: String,
        /// 属性值。
        value: String,
    },
}

/// 本文件登记的契约（ARC-006）。新增对外类型时在这里加一行，再运行 `cargo xtask schema`。
pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::contract;
    vec![
        contract::<DecisionOp>("ontology.decision-op", ONTOLOGY_VERSION),
        contract::<Entity>("ontology.entity", ONTOLOGY_VERSION),
        contract::<Mention>("ontology.mention", ONTOLOGY_VERSION),
        contract::<Relation>("ontology.relation", ONTOLOGY_VERSION),
    ]
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    /// 序列化后的名称，即文档里的类型代码或关系代码。
    fn code<T: Serialize>(value: T) -> String {
        match serde_json::to_value(value).expect("序列化") {
            Value::String(name) => name,
            other => panic!("应序列化为字符串：{other}"),
        }
    }

    /// schemars 生成的枚举 Schema 里列出的全部取值（`enum` 或带说明的 `oneOf` / `const`）。
    fn schema_names<T: JsonSchema>() -> Vec<String> {
        let schema = serde_json::to_value(schemars::schema_for!(T)).expect("Schema 可以序列化");
        let mut names = Vec::new();
        if let Some(list) = schema.get("enum").and_then(Value::as_array) {
            names.extend(list.iter().filter_map(Value::as_str).map(str::to_string));
        }
        if let Some(list) = schema.get("oneOf").and_then(Value::as_array) {
            for item in list {
                if let Some(name) = item.get("const").and_then(Value::as_str) {
                    names.push(name.to_string());
                } else if let Some(values) = item.get("enum").and_then(Value::as_array) {
                    names.extend(values.iter().filter_map(Value::as_str).map(str::to_string));
                }
            }
        }
        names
    }

    /// 两个名称列表的集合与数量都一致，且各自没有重复。
    fn assert_same_set(label: &str, from_all: &[String], from_schema: &[String]) {
        let all: std::collections::BTreeSet<&String> = from_all.iter().collect();
        let schema: std::collections::BTreeSet<&String> = from_schema.iter().collect();
        assert_eq!(all.len(), from_all.len(), "{label} 的 ALL 里有重复项");
        assert_eq!(
            schema.len(),
            from_schema.len(),
            "{label} 的 Schema 里有重复项"
        );
        let missing_in_all: Vec<_> = schema.difference(&all).collect();
        let missing_in_schema: Vec<_> = all.difference(&schema).collect();
        assert!(
            missing_in_all.is_empty() && missing_in_schema.is_empty(),
            "{label}：Schema 有而 ALL 没有 {missing_in_all:?}（新增变体忘记登记 ALL？）；ALL 有而 Schema 没有 {missing_in_schema:?}"
        );
        assert_eq!(from_all.len(), from_schema.len(), "{label} 的数量不一致");
    }

    const ORIGINAL_ENTITY_TYPES: [EntityType; 22] = [
        EntityType::Ip,
        EntityType::Cidr,
        EntityType::Domain,
        EntityType::Url,
        EntityType::Mac,
        EntityType::Email,
        EntityType::Phone,
        EntityType::IdCard,
        EntityType::BankCard,
        EntityType::Uscc,
        EntityType::Account,
        EntityType::Credential,
        EntityType::PrivateKey,
        EntityType::AccessKey,
        EntityType::ConnectionString,
        EntityType::PasswordHash,
        EntityType::Certificate,
        EntityType::Host,
        EntityType::BusinessSystem,
        EntityType::Person,
        EntityType::Organization,
        EntityType::Department,
    ];

    #[test]
    fn ers_001_entity_type_all_covers_every_schema_variant() {
        let all: Vec<String> = EntityType::ALL.into_iter().map(code).collect();
        assert_eq!(all.len(), 62);
        assert_same_set("EntityType", &all, &schema_names::<EntityType>());
    }

    #[test]
    fn ers_001_type_names_are_snake_case() {
        let value = serde_json::to_value(EntityType::BusinessSystem).expect("序列化");
        assert_eq!(value, "business_system");
        // 含数字与缩写的代码必须与文档表格里的写法完全一致
        assert_eq!(code(EntityType::K8sCluster), "k8s_cluster");
        assert_eq!(code(EntityType::AdDomain), "ad_domain");
        assert_eq!(code(EntityType::AppId), "app_id");
        assert_eq!(code(EntityType::IdCard), "id_card");
        assert_eq!(code(EntityType::Uscc), "uscc");
        assert_eq!(code(EntityType::Asn), "asn");
    }

    #[test]
    fn ers_001_entity_enum_appends_new_types_after_the_original_ones() {
        // 新变体一律追加在枚举末尾，代码不得依赖排序（ontology.md 第 7 节）；这里锁定声明顺序：
        // 原有的 22 个在前，其后的 40 个按 2.2 的先后
        let mut declared = EntityType::ALL.to_vec();
        declared.sort();
        assert_eq!(&declared[..22], &ORIGINAL_ENTITY_TYPES);
        let appended: Vec<EntityType> = EntityType::ALL
            .into_iter()
            .filter(|kind| !ORIGINAL_ENTITY_TYPES.contains(kind))
            .collect();
        assert_eq!(appended.len(), 40);
        assert_eq!(&declared[22..], appended.as_slice());
    }

    #[test]
    fn ers_001_soft_entities_use_random_ids() {
        let random: Vec<EntityType> = EntityType::ALL
            .into_iter()
            .filter(|kind| kind.id_scheme() == IdScheme::Random)
            .collect();
        assert_eq!(
            random,
            [
                EntityType::Wifi,
                EntityType::NetworkZone,
                EntityType::MobileApp,
                EntityType::MiniProgram,
                EntityType::OfficialAccount,
                EntityType::Host,
                EntityType::Facility,
                EntityType::BusinessSystem,
                EntityType::Database,
                EntityType::DataAsset,
                EntityType::K8sCluster,
                EntityType::AdDomain,
                EntityType::Person,
                EntityType::Organization,
                EntityType::Department,
                EntityType::ReportedIssue,
                EntityType::ThreatEntity,
            ]
        );
        assert_eq!(random.len(), 17);
        let anchorable: Vec<EntityType> = EntityType::ALL
            .into_iter()
            .filter(|kind| kind.anchorable())
            .collect();
        assert_eq!(
            anchorable,
            [
                EntityType::MobileApp,
                EntityType::MiniProgram,
                EntityType::OfficialAccount,
                EntityType::AdDomain,
                EntityType::ThreatEntity,
            ]
        );
        for kind in anchorable {
            assert_eq!(
                kind.id_scheme(),
                IdScheme::Random,
                "可锚定的类型必须是随机类型"
            );
        }
        // 强标识都是确定性类型
        for kind in [
            EntityType::Ip,
            EntityType::Service,
            EntityType::WebPath,
            EntityType::AppId,
            EntityType::Webhook,
            EntityType::FilingNumber,
        ] {
            assert_eq!(kind.id_scheme(), IdScheme::Deterministic);
            assert!(!kind.anchorable());
        }
    }

    #[test]
    fn ers_001_secret_types() {
        let secrets: Vec<EntityType> = EntityType::ALL
            .into_iter()
            .filter(|kind| kind.is_secret())
            .collect();
        assert_eq!(
            secrets,
            [
                EntityType::Credential,
                EntityType::PrivateKey,
                EntityType::AccessKey,
                EntityType::ConnectionString,
                EntityType::PasswordHash,
                EntityType::Webhook,
            ]
        );
        assert!(EntityType::Credential.is_secret());
        assert!(
            EntityType::Webhook.is_secret(),
            "机器人 Webhook 地址整条遮挡"
        );
        assert!(!EntityType::Ip.is_secret());
        assert!(!EntityType::PublicKey.is_secret(), "公钥不是秘密");
        assert!(!EntityType::Certificate.is_secret(), "证书不是秘密");
    }

    #[test]
    fn ers_001_every_type_has_a_name_category_and_phase() {
        let mut names = std::collections::BTreeSet::new();
        for kind in EntityType::ALL {
            let name = kind.name_zh();
            assert!(!name.trim().is_empty(), "{} 缺少中文名", code(kind));
            assert!(names.insert(name), "中文名重复：{name}");
        }
        assert_eq!(EntityType::Service.name_zh(), "端口服务");
        assert_eq!(
            EntityType::WebPath.name_zh(),
            "网站目录 / Web 路径（含 API）"
        );
        assert_eq!(EntityType::MobileApp.name_zh(), "APP");
        assert_eq!(
            EntityType::MiniProgram.category(),
            EntityCategory::Application
        );
        assert_eq!(EntityType::Webhook.category(), EntityCategory::Credential);
        assert_eq!(EntityType::Webhook.phase(), OntologyPhase::M2);
        assert_eq!(EntityType::Ip.phase(), OntologyPhase::M1);
        assert_eq!(EntityType::Asn.phase(), OntologyPhase::M3Plus);

        // ALL 按 2.2 的小节排列：同一大类连续出现，且大类顺序与 EntityCategory::ALL 一致
        let mut seen: Vec<EntityCategory> = Vec::new();
        for kind in EntityType::ALL {
            let category = kind.category();
            if seen.last() != Some(&category) {
                assert!(
                    !seen.contains(&category),
                    "{} 所属的大类 {} 不连续",
                    code(kind),
                    category.name_zh()
                );
                seen.push(category);
            }
        }
        assert_eq!(seen, EntityCategory::ALL);
        assert_eq!(EntityCategory::ALL.len(), 11);
        assert_eq!(EntityCategory::Network.name_zh(), "网络与 Web 资产");
        assert_eq!(EntityCategory::Compliance.name_zh(), "漏洞、事件与合规");
    }

    #[test]
    fn ers_001_phase_labels_and_order() {
        assert_eq!(OntologyPhase::M1.label(), "M1");
        assert_eq!(OntologyPhase::M2.label(), "M2");
        assert_eq!(OntologyPhase::M3Plus.label(), "M3+");
        assert!(OntologyPhase::M1 < OntologyPhase::M2 && OntologyPhase::M2 < OntologyPhase::M3Plus);
    }

    #[test]
    fn ers_010_canon_and_revision_start_at_one() {
        // canon_v 与修订号都随契约一起冻结与递增：改动它们意味着 ID 或类型表变了
        assert_eq!(CANON_VERSION, 1);
        assert_eq!(ONTOLOGY_REVISION, 1);
        assert_eq!(ONTOLOGY_VERSION, 1);
    }

    #[test]
    fn ers_001_relation_type_all_covers_every_schema_variant() {
        let all: Vec<String> = RelationType::ALL.into_iter().map(code).collect();
        assert_eq!(all.len(), 52);
        assert_same_set("RelationType", &all, &schema_names::<RelationType>());
        // ALL 与声明顺序一致：原有的 10 个在前
        assert_eq!(
            &all[..10],
            [
                "has_endpoint",
                "resolves_to",
                "contains",
                "has_account",
                "uses_credential",
                "member_of",
                "responsible_for",
                "owns",
                "identified_by",
                "co_occurs",
            ]
        );
        assert_eq!(&all[10], "cname_to");
        assert_eq!(&all[51], "targets");
    }

    #[test]
    fn ers_001_every_relation_has_unique_endpoint_groups() {
        for relation in RelationType::ALL {
            let groups = relation.endpoints();
            assert!(!groups.is_empty(), "{} 没有端点组", code(relation));
            for (index, group) in groups.iter().enumerate() {
                for set in [group.from, group.to] {
                    if let EndpointSet::Types(types) = set {
                        assert!(
                            !types.is_empty(),
                            "{} 第 {} 组有空的端点",
                            code(relation),
                            index + 1
                        );
                        let unique: std::collections::BTreeSet<_> = types.iter().collect();
                        assert_eq!(
                            unique.len(),
                            types.len(),
                            "{} 第 {} 组的端点类型有重复",
                            code(relation),
                            index + 1
                        );
                    }
                }
                assert!(
                    !groups[..index].contains(group),
                    "{} 的端点组重复：第 {} 组",
                    code(relation),
                    index + 1
                );
            }
        }
        // 只有 co_occurs 不限类型
        for relation in RelationType::ALL {
            let any = relation
                .endpoints()
                .iter()
                .any(|group| group.from == EndpointSet::Any || group.to == EndpointSet::Any);
            assert_eq!(
                any,
                relation == RelationType::CoOccurs,
                "{}",
                code(relation)
            );
        }
    }

    #[test]
    fn ers_001_relation_symmetry_and_allows() {
        let symmetric: Vec<RelationType> = RelationType::ALL
            .into_iter()
            .filter(|relation| relation.is_symmetric())
            .collect();
        assert_eq!(
            symmetric,
            [
                RelationType::CoOccurs,
                RelationType::EquivalentTo,
                RelationType::PairsWith,
                RelationType::Trusts,
            ]
        );
        // 对称关系：每一组的两个方向都允许
        for relation in symmetric {
            for group in relation.endpoints() {
                if let (EndpointSet::Types(from), EndpointSet::Types(to)) = (group.from, group.to) {
                    for &a in from {
                        for &b in to {
                            assert!(
                                relation.allows(a, b) && relation.allows(b, a),
                                "{} 应允许 {} ↔ {}",
                                code(relation),
                                code(a),
                                code(b)
                            );
                        }
                    }
                }
            }
        }
        // pairs_with：私钥、公钥与证书；AK 与 SK；AppID 与 AppSecret
        assert!(RelationType::PairsWith.allows(EntityType::PrivateKey, EntityType::PublicKey));
        assert!(RelationType::PairsWith.allows(EntityType::PublicKey, EntityType::PrivateKey));
        assert!(RelationType::PairsWith.allows(EntityType::Certificate, EntityType::PrivateKey));
        assert!(RelationType::PairsWith.allows(EntityType::Credential, EntityType::AppId));
        assert!(!RelationType::PairsWith.allows(EntityType::PrivateKey, EntityType::Credential));
        assert!(!RelationType::PairsWith.allows(EntityType::Ip, EntityType::Ip));
        // 非对称关系只允许表里写的方向
        assert!(RelationType::ResolvesTo.allows(EntityType::Domain, EntityType::Ip));
        assert!(!RelationType::ResolvesTo.allows(EntityType::Ip, EntityType::Domain));
        assert!(RelationType::HasEndpoint.allows(EntityType::BusinessSystem, EntityType::Url));
        assert!(!RelationType::HasEndpoint.allows(EntityType::Url, EntityType::BusinessSystem));
        assert!(RelationType::Trusts.allows(EntityType::AdDomain, EntityType::AdDomain));
        assert!(!RelationType::Trusts.allows(EntityType::Host, EntityType::AdDomain));
        // co_occurs 不限类型
        for from in EntityType::ALL {
            for to in EntityType::ALL {
                assert!(RelationType::CoOccurs.allows(from, to));
            }
        }
    }

    #[test]
    fn ers_001_relation_identity_attributes() {
        let with_identity: Vec<(RelationType, &[&str])> = RelationType::ALL
            .into_iter()
            .map(|relation| (relation, relation.identity_attributes()))
            .filter(|(_, attributes)| !attributes.is_empty())
            .collect();
        assert_eq!(
            with_identity,
            [
                (RelationType::MapsTo, &["kind", "ports"][..]),
                (RelationType::HasPermission, &["permission"][..]),
                (
                    RelationType::ConnectsTo,
                    &["action", "ports", "protocol"][..]
                ),
                (RelationType::SuppliedBy, &["role"][..]),
                (RelationType::LocatedAt, &["role"][..]),
                (RelationType::SharesDataWith, &["channel"][..]),
            ]
        );
        for (relation, attributes) in with_identity {
            let mut sorted = attributes.to_vec();
            sorted.sort_unstable();
            assert_eq!(
                sorted,
                attributes,
                "{} 的身份属性应按字母序排列",
                code(relation)
            );
        }
    }

    #[test]
    fn ers_001_relation_is_not_available_before_its_endpoint_types() {
        // 某组端点随其中较晚落地的类型一起可用：关系的阶段不得早于它最早可用的一对端点
        for relation in RelationType::ALL {
            let earliest = relation
                .endpoints()
                .iter()
                .map(|group| {
                    let first = |set: EndpointSet| match set {
                        EndpointSet::Any => OntologyPhase::M1,
                        EndpointSet::Types(types) => types
                            .iter()
                            .map(|kind| kind.phase())
                            .min()
                            .expect("端点类型不为空"),
                    };
                    first(group.from).max(first(group.to))
                })
                .min()
                .expect("每个关系至少有一组端点");
            assert!(
                relation.phase() >= earliest,
                "{} 的阶段 {} 早于它最早可用的端点（{}）",
                code(relation),
                relation.phase().label(),
                earliest.label()
            );
        }
        assert_eq!(RelationType::HasService.phase(), OntologyPhase::M1);
        assert_eq!(RelationType::Runs.phase(), OntologyPhase::M2);
        assert_eq!(RelationType::Indicates.phase(), OntologyPhase::M3Plus);
    }

    fn sample_mention() -> Value {
        json!({
            "id": "men_0123",
            "document_id": "doc_1",
            "block_id": "blk_1",
            "span": { "start": 3, "end": 9 },
            "type": "service",
            "raw": "192.0.2.10 8080",
            "normalized": "192.0.2.10:8080/tcp",
            "extractor": { "id": "clairmap.rules", "version": "1.0.0" },
            "confidence": 0.75
        })
    }

    #[test]
    fn ers_002_mention_optional_fields_are_omitted_when_empty() {
        let mention: Mention =
            serde_json::from_value(sample_mention()).expect("旧格式提及可以解析");
        assert!(mention.attributes.is_empty() && mention.parts.is_empty());
        assert!(mention.parent.is_none());
        let value = serde_json::to_value(&mention).expect("序列化");
        let object = value.as_object().expect("对象");
        for key in ["attributes", "parts", "parent"] {
            assert!(!object.contains_key(key), "空的 {key} 不应序列化");
        }
        assert_eq!(value, sample_mention());
    }

    #[test]
    fn ers_002_composite_and_nested_mentions_round_trip() {
        let mut value = sample_mention();
        value["attributes"] = json!([{ "name": "derived", "value": "true" }]);
        value["parts"] = json!([{ "block_id": "blk_2", "span": { "start": 0, "end": 4 } }]);
        value["parent"] = json!("men_parent");
        let mention: Mention = serde_json::from_value(value.clone()).expect("可以解析");
        assert_eq!(mention.attributes[0].name, "derived");
        assert_eq!(mention.parts[0].block_id, "blk_2");
        assert_eq!(mention.parts[0].span, Span { start: 0, end: 4 });
        assert_eq!(mention.parent.as_deref(), Some("men_parent"));
        assert_eq!(serde_json::to_value(&mention).expect("序列化"), value);
    }

    fn sample_relation() -> Value {
        json!({
            "id": "rel_0123",
            "type": "connects_to",
            "from": "ent_a",
            "to": "ent_b",
            "status": "candidate",
            "source": "rule",
            "confidence": 0.5,
            "meta": { "created_by": "client_1", "created_at": { "wall_ms": 1, "counter": 0 } }
        })
    }

    #[test]
    fn ers_001_relation_attributes_are_optional() {
        let relation: Relation = match serde_json::from_value(sample_relation()) {
            Ok(relation) => relation,
            Err(error) => panic!("旧格式关系可以解析：{error}"),
        };
        assert!(relation.attributes.is_empty());
        let value = serde_json::to_value(&relation).expect("序列化");
        assert!(!value.as_object().expect("对象").contains_key("attributes"));

        let mut with_attributes = sample_relation();
        with_attributes["attributes"] = json!([
            { "name": "action", "value": "permit" },
            { "name": "ports", "value": "443" }
        ]);
        let relation: Relation = serde_json::from_value(with_attributes.clone()).expect("可以解析");
        assert_eq!(relation.attributes.len(), 2);
        assert_eq!(
            serde_json::to_value(&relation).expect("序列化"),
            with_attributes
        );
    }

    #[test]
    fn ers_001_new_optional_fields_keep_the_major_version() {
        // 只新增可选字段，不升主版本（ontology.md 第 7 节）
        let schema = serde_json::to_value(schemars::schema_for!(Mention)).expect("Schema");
        let required: Vec<&str> = schema["required"]
            .as_array()
            .expect("required")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        for key in ["attributes", "parts", "parent"] {
            assert!(!required.contains(&key), "{key} 必须是可选字段");
        }
    }
}
