//! 声明式风险规则包（D183）。检测器的参数、名单引用和子类配套由加载器校验。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::common::{Severity, Signature, default_true};
use crate::finding::FindingType;
use crate::ontology::EntityType;

pub const RISK_PACK_VERSION: u32 = 1;

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RiskPack {
    #[schemars(extend("const" = RISK_PACK_VERSION))]
    pub format_version: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub lists: Vec<RiskList>,
    pub rules: Vec<RiskRule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<Signature>,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum RiskListKind {
    AccountName,
    AccountPart,
    AdminGroup,
    DomainSuffix,
    DomainLabel,
    TrackingPath,
    PasswordSuffix,
    KeyboardSequence,
    FixedOtp,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RiskList {
    pub id: String,
    pub kind: RiskListKind,
    pub entries: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Detector {
    SecretExposure,
    PasswordReuse,
    PrivilegedAccount,
    WeakPassword,
    BulkPii,
    HiddenSensitive,
    ExternalReference,
    HashExposure,
    BulkCredential,
}

impl Detector {
    pub const fn finding_type(self) -> FindingType {
        use FindingType as F;
        match self {
            Self::SecretExposure => F::PlaintextCredential,
            Self::PasswordReuse => F::PasswordReuse,
            Self::PrivilegedAccount => F::PrivilegedAccountExposure,
            Self::WeakPassword => F::DefaultOrWeakPassword,
            Self::BulkPii => F::BulkPiiExposure,
            Self::HiddenSensitive => F::SensitiveHiddenContent,
            Self::ExternalReference => F::ExternalReferenceHoneytoken,
            Self::HashExposure => F::PasswordHashExposure,
            Self::BulkCredential => F::BulkCredentialExposure,
        }
    }
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RiskRule {
    pub id: String,
    pub finding_type: FindingType,
    pub detector: Detector,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub params: RiskParams,
    #[serde(default)]
    pub lists: RiskListRefs,
    pub subkinds: Vec<RiskSubkind>,
}

#[derive(Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct RiskParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub types: Option<Vec<EntityType>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential_kinds: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub document_threshold: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub project_multiplier: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub identity_triples: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub critical_threshold: Option<u32>,
}

#[derive(Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct RiskListRefs {
    pub strong_names: Option<String>,
    pub product_names: Option<String>,
    pub name_parts: Option<String>,
    pub admin_groups: Option<String>,
    pub honeytokens: Option<String>,
    pub callbacks: Option<String>,
    pub callback_labels: Option<String>,
    pub tracking_paths: Option<String>,
    pub password_suffixes: Option<String>,
    pub keyboard_sequences: Option<String>,
    pub fixed_otps: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RiskSubkind {
    pub subkind: String,
    pub severity: Severity,
    pub remediation: String,
}

pub(crate) fn contracts() -> Vec<crate::Contract> {
    vec![crate::contract::<RiskPack>("risk.pack", RISK_PACK_VERSION)]
}
