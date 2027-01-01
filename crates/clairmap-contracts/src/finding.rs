//! 风险发现、处置与命令契约（ADR-0053）。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::common::{Hlc, Severity, Span};
use crate::entity::ProjectionState;
use crate::extract_cmd::ConfidenceBand;
use crate::ir::{ExternalRefKind, HiddenReason, TextOrigin};
use crate::location::EvidenceRevision;
use crate::ontology::{EntityType, Source};

macro_rules! codes {
    ($name:ident { $($variant:ident => $code:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
        pub enum $name { $(#[serde(rename = $code)] $variant),+ }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $code),+ }
            }
        }
    };
}

codes!(FindingType {
    PlaintextCredential => "plaintext_credential",
    PasswordReuse => "password_reuse",
    PrivilegedAccountExposure => "privileged_account_exposure",
    DefaultOrWeakPassword => "default_or_weak_password",
    BulkPiiExposure => "bulk_pii_exposure",
    SensitiveHiddenContent => "sensitive_hidden_content",
    ExternalReferenceHoneytoken => "external_reference_honeytoken",
    PasswordHashExposure => "password_hash_exposure",
    BulkCredentialExposure => "bulk_credential_exposure",
});

codes!(AnchorKind {
    Entity => "entity", Mention => "mention", Document => "document", Project => "project",
    Target => "target",
});

codes!(FindingState {
    New => "new", Confirmed => "confirmed", Fixed => "fixed", Recurred => "recurred",
    FalsePositive => "false_positive", Accepted => "accepted", Gone => "gone",
});

codes!(Disposition {
    Confirmed => "confirmed", Fixed => "fixed", FalsePositive => "false_positive", Accepted => "accepted",
});

codes!(DispositionReason {
    Rotated => "rotated", Removed => "removed", AccessRestricted => "access_restricted",
    NotSecret => "not_secret", ExampleOrPlaceholder => "example_or_placeholder", TestData => "test_data",
    WrongAttribution => "wrong_attribution", Duplicate => "duplicate", BusinessNeed => "business_need",
    CompensatingControl => "compensating_control", OutOfScope => "out_of_scope", Other => "other",
});

impl Disposition {
    /// 原因与处置配套，确认可省略原因。
    pub fn allows_reason(self, reason: Option<DispositionReason>) -> bool {
        use DispositionReason::*;
        match self {
            Self::Confirmed => matches!(reason, None | Some(Other)),
            Self::Fixed => matches!(reason, Some(Rotated | Removed | AccessRestricted | Other)),
            Self::FalsePositive => matches!(
                reason,
                Some(
                    NotSecret
                        | ExampleOrPlaceholder
                        | TestData
                        | WrongAttribution
                        | Duplicate
                        | Other
                )
            ),
            Self::Accepted => matches!(
                reason,
                Some(BusinessNeed | CompensatingControl | OutOfScope | Other)
            ),
        }
    }
}

codes!(ExclusionReason {
    ExampleOnly => "example_only", Rejected => "rejected", NonClientTarget => "non_client_target",
    PlatformOwned => "platform_owned", BelowThreshold => "below_threshold", KindOutOfScope => "kind_out_of_scope",
    Obfuscated => "obfuscated", TooLong => "too_long", NestedOnly => "nested_only",
});

codes!(SeverityFactor {
    PrivilegedAccount => "privileged_account", ExploitableRecord => "exploitable_record",
    WeakSecret => "weak_secret", IdentityTriple => "identity_triple", AttackerParty => "attacker_party",
    TestEnvironment => "test_environment", EncryptedKey => "encrypted_key", TesterParty => "tester_party",
    HiddenSensitiveCount => "hidden_sensitive_count", ExampleValue => "example_value",
});

codes!(FindingSignal {
    BoundAccount => "bound_account", RecordTarget => "record_target", MultiDocument => "multi_document",
    NameStrong => "name_strong", NameProduct => "name_product", NamePattern => "name_pattern",
    PrivilegedAttr => "privileged_attr", AdminGroup => "admin_group", BoundSecret => "bound_secret",
    ReuseCrossAccount => "reuse_cross_account", ReuseSuspected => "reuse_suspected",
    VendorDefault => "vendor_default", DocumentedDefault => "documented_default", EqualsAccount => "equals_account",
    Dictionary => "dictionary", OrgName => "org_name", FixedOtp => "fixed_otp",
    WeakPattern => "weak_pattern", IndicatorHeuristic => "indicator_heuristic",
});

codes!(EvidenceRole {
    Subject => "subject", Component => "component", Support => "support", Location => "location",
});

codes!(EvidenceBlock {
    Body => "body", Comment => "comment", Notes => "notes", Metadata => "metadata", Revision => "revision",
});

codes!(ImpactRole {
    Account => "account", Target => "target", Secret => "secret", Document => "document",
});

codes!(RiskRunMode {
    Incremental => "incremental", All => "all", Stale => "stale", RetryFailed => "retry_failed",
});

macro_rules! structure {
    ($(#[$meta:meta])* $name:ident { $($fields:tt)* }) => {
        #[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
        $(#[$meta])*
        #[serde(deny_unknown_fields)]
        pub struct $name { $($fields)* }
    };
}

structure!(FindingAnchor {
    pub kind: AnchorKind,
    pub key: String,
});

structure!(SeverityDetails {
    pub base: Severity,
    pub level: Severity,
    pub factors: Vec<SeverityAdjustment>,
});

structure!(SeverityAdjustment {
    pub factor: SeverityFactor,
    /// 应用该因子时提议调整的级数，最终级别还受合并上限约束。
    pub delta: i8,
});

structure!(SignalContribution {
    pub signal: FindingSignal,
    pub delta: f32,
});

structure!(FindingConfidence {
    pub version: String,
    #[schemars(range(min = 0.0, max = 1.0))]
    pub prior: f32,
    #[schemars(range(min = 0.0, max = 1.0))]
    pub score: f32,
    pub band: ConfidenceBand,
    pub signals: Vec<SignalContribution>,
});

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImportanceSource {
    BusinessSystem,
    DocumentSensitivity,
    Default,
}

structure!(RiskScore {
    pub version: String,
    #[schemars(range(min = 0.0, max = 10.0))]
    pub score: f32,
    pub severity_weight: f32,
    pub confidence: f32,
    #[schemars(range(min = 1, max = 5))]
    pub importance: u8,
    pub importance_factor: f32,
    pub importance_source: ImportanceSource,
});

structure!(ImpactRef {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entity_type: Option<EntityType>,
    pub role: ImpactRole,
    pub client_asset: bool,
});

structure!(ImpactItem {
    pub reference: ImpactRef,
    #[schemars(extend("x-untrusted" = true))]
    pub label: String,
});

#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum EvidenceRef {
    Mention {
        mention_id: String,
        document_id: String,
        block_id: String,
        span: Span,
        revision: EvidenceRevision,
    },
    Relation {
        relation_id: String,
    },
    ExternalReference {
        document_id: String,
        ref_kind: ExternalRefKind,
        target_key: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        block_id: Option<String>,
    },
    Document {
        document_id: String,
    },
}

structure!(FindingTime {
    pub hlc: Hlc,
    pub time: String,
});

structure!(FindingEvidence {
    pub role: EvidenceRole,
    pub reference: EvidenceRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<HiddenReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_kind: Option<EvidenceBlock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subkind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<TextOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub band: Option<ConfidenceBand>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_seen: Option<FindingTime>,
    #[serde(default)]
    pub retired: bool,
    #[serde(default)]
    pub unavailable: bool,
    /// 这份资料里几处同值，其中有处置后新增的，但分不清是哪一处。此时不给首次出现时间。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unplaced: bool,
});

structure!(UnplacedEvidence {
    pub document_id: String,
    /// 处置后新增的处数。
    pub new_count: u64,
    /// 可能是新增的处数，都标了 `unplaced`。
    pub candidate_count: u64,
});

codes!(EvidenceCategory {
    SensitivePii => "sensitive_pii", GeneralPii => "general_pii", Credential => "credential",
    PrivateKey => "private_key", AccessKey => "access_key", ConnectionString => "connection_string",
    Webhook => "webhook", PasswordHash => "password_hash",
});

structure!(EvidenceCount {
    pub document_id: String,
    pub category: EvidenceCategory,
    pub count: u64,
    #[serde(default)]
    pub low_confidence_count: u64,
});

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CalculationState {
    Active,
    Gone,
}

#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum FindingSubject {
    Entity {
        entity_id: String,
        entity_type: EntityType,
        #[schemars(extend("x-untrusted" = true))]
        label: String,
    },
    Document {
        document_id: String,
        #[schemars(extend("x-untrusted" = true))]
        filename: String,
    },
    Mention {
        mention_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(extend("x-untrusted" = true))]
        label: Option<String>,
    },
    Project,
    Target {
        target_key: String,
        #[schemars(extend("x-untrusted" = true))]
        label: String,
    },
}

structure!(DispositionSummary {
    pub disposition: Disposition,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<DispositionReason>,
});

structure!(
    /// 一份资料在导入时记录的文件位置数。
    FindingDocumentPlaces {
        pub document_id: String,
        pub project_id: String,
        #[schemars(extend("x-untrusted" = true))]
        pub filename: String,
        pub place_count: u64,
    }
);

structure!(FindingItem {
    pub id: String,
    #[serde(rename = "type")]
    pub finding_type: FindingType,
    pub subkind: String,
    pub rule: String,
    pub title: String,
    pub severity: Severity,
    pub score: f32,
    pub confidence: f32,
    pub band: ConfidenceBand,
    pub state: FindingState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disposition: Option<DispositionSummary>,
    pub subject: FindingSubject,
    pub evidence_count: u64,
    pub document_count: u64,
    /// 本地清单与详情中的导入位置。没有核全时，所列处数为下界。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub document_places: Vec<FindingDocumentPlaces>,
    /// 有关资料未存全，或回溯导入位置达到上限。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub places_incomplete: bool,
    pub impact_count: u64,
    pub first_seen: FindingTime,
    pub last_seen: FindingTime,
    pub model_only: bool,
    #[serde(default)]
    pub example_only: bool,
    pub stale: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_evidence_since_decision: Option<u64>,
    #[serde(default)]
    pub acceptance_expired: bool,
});

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RiskCoverage {
    Current,
    Pending,
    BackfillRequired,
    RulesChanged,
}

structure!(RiskRulesChanged {
    /// 要重算的都已在待办里，不必再启动。
    pub recalculating: bool,
    /// 还没按现在的规则算过、也没有待办的资料数，要用户启动全部重算；`recalculating` 时为 0。
    pub documents: u64,
});

structure!(UpstreamFailed {
    /// 抽取失败的资料数。
    pub extract: u64,
    /// 图谱没处理成功的资料数。
    pub graph: u64,
});

/// 结果现在还不能当成结论的缘由，一条一行，有几样就列几样，按这里的先后。一样都没有，才可以说“没有发现”。
/// 只在 [`FindingCaveat::of`] 判断一次。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FindingCaveat {
    /// 项目已归档，归档时还没处理完。有这一条时不再列别的步骤。
    Archived,
    /// 还有资料没处理完。
    Unfinished,
    /// 删掉的资料还在清理，剩下的结果可能还会变。
    Cleaning,
    /// 沙箱用不了，排着的解析不了。
    SandboxUnavailable,
    /// 抽取规则变过，要先重抽，或正在重抽。以下到 `behind` 为止至多列一条，是现在该做的那一步。
    Reextract,
    /// 风险规则变过，旧结果还没重算完。
    RulesChanged,
    /// 有资料没算过风险，等用户同意。
    BackfillRequired,
    /// 在等的资料里上游有失败的，不会自己好。
    Blocked,
    /// 有分析失败的，等重试。
    Failed,
    /// 风险还没算完，别的缘由都不是。
    Behind,
    /// 一份资料都没读成。
    NothingRead,
    /// 有资料没读成、没读全、没算风险或还不支持。
    PartlyRead,
}

/// [`FindingCaveat::of`] 要看的几样。
#[derive(Debug, Clone, Copy)]
pub struct CaveatBasis<'a> {
    pub archived: bool,
    pub risk: RiskCoverage,
    pub unfinished: bool,
    pub cleaning: bool,
    pub sandbox: bool,
    pub reextract: bool,
    pub rules_changed: bool,
    pub blocked: bool,
    pub failed: bool,
    pub not_read: Option<&'a crate::pipeline::NotReadHint>,
    /// 有没算风险、没识别文字或只读出一部分的资料。
    pub partly: bool,
}

impl FindingCaveat {
    #[must_use]
    pub fn of(basis: CaveatBasis<'_>) -> Vec<Self> {
        let current = basis.risk == RiskCoverage::Current;
        let mut rows = Vec::new();
        if basis.archived {
            if !current {
                rows.push(Self::Archived);
            }
        } else {
            let running = [
                (basis.unfinished, Self::Unfinished),
                (basis.cleaning, Self::Cleaning),
                (basis.sandbox, Self::SandboxUnavailable),
            ];
            rows.extend(running.iter().filter(|(on, _)| *on).map(|(_, row)| *row));
            let step = if basis.reextract {
                Some(Self::Reextract)
            } else if basis.rules_changed || basis.risk == RiskCoverage::RulesChanged {
                Some(Self::RulesChanged)
            } else if basis.risk == RiskCoverage::BackfillRequired {
                Some(Self::BackfillRequired)
            } else if basis.blocked {
                Some(Self::Blocked)
            } else if basis.failed {
                Some(Self::Failed)
            } else {
                (!current && rows.is_empty()).then_some(Self::Behind)
            };
            rows.extend(step);
        }
        if basis.not_read.is_some_and(|hint| hint.nothing_read) {
            rows.push(Self::NothingRead);
        } else if basis.partly
            || basis
                .not_read
                .is_some_and(|hint| hint.incomplete() || hint.unsupported != 0)
        {
            rows.push(Self::PartlyRead);
        }
        rows
    }
}

impl FindingCoverage {
    #[must_use]
    pub fn caveats(&self) -> Vec<FindingCaveat> {
        FindingCaveat::of(CaveatBasis {
            archived: self.archived,
            risk: self.risk,
            unfinished: self.unfinished.is_some(),
            cleaning: self.cleaning,
            sandbox: self.unfinished_sandbox.is_some(),
            reextract: self.reextract_first.is_some() || self.reextracting.is_some(),
            rules_changed: self.rules_changed.is_some(),
            blocked: self.upstream_failed.is_some(),
            failed: self.failed.is_some(),
            not_read: self.not_read.as_ref(),
            partly: self.unpublished.is_some()
                || self.ocr_skipped.is_some()
                || self.partly_read.is_some(),
        })
    }
}

structure!(FindingCoverage {
    pub projection: ProjectionState,
    pub risk: RiskCoverage,
    /// 当前可推进的资料待办。
    pub pending_documents: u64,
    /// 还没处理完的资料数，与 `pipeline status` 的 `unfinished` 是同一个数：在排队或正在解析、抽取、整理图谱、算风险的，
    /// 一份资料只数一次。不为空时没有匹配的不等于没有发现；没有时省略，归档项目也不给。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unfinished: Option<u64>,
    /// 上面那些里，因为沙箱用不了、解析不了的份数：等多久都不会自己做完。没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unfinished_sandbox: Option<u64>,
    /// 删掉的资料还在清理，剩下的结果可能还会变；它们不算在 `unfinished` 里。没有时省略，归档项目也不给。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cleaning: bool,
    /// 结果现在还不能当成结论的缘由，按先后列。命令行、导出回执与界面都照它说；空的才可以说“没有发现”。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caveats: Option<Vec<FindingCaveat>>,
    /// 发布等待所涉及的资料数，按资料去重。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_upstream: Option<u64>,
    pub stale_findings: u64,
    /// 换版后头一次计算在后台完成、或手动重算中途出错时，只核了处数、没逐个核的已处置发现。手动重算一次或重新处置后不再列出。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub count_only: Vec<String>,
    /// 分析失败、等用户重试的待办数；没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<u64>,
    /// 旧结果还没按现在的风险规则重算完；没有这种情况时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules_changed: Option<RiskRulesChanged>,
    /// 图谱没能更新、所以没有算风险或风险停在上一次的资料；没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unpublished: Option<crate::pipeline::UnpublishedHint>,
    /// 图片没有识别文字的资料：结果不包括图里的内容；没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr_skipped: Option<crate::pipeline::OcrSkippedHint>,
    /// 有的部分没读出来、照常算了风险的资料：结果不包括没读到的内容；没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partly_read: Option<crate::pipeline::PartlyReadHint>,
    /// 没读成的资料与还不支持的格式；都没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_read: Option<crate::pipeline::NotReadHint>,
    /// 抽取规则变过、要先重抽的资料数。不为空时先重抽（`extract run --stale`）再推进流水线，风险不必先算；没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reextract_first: Option<u64>,
    /// 按旧规则抽过、已经排队或正在重抽的资料数。做完以前仍算重抽这一步，不必算风险；没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reextracting: Option<u64>,
    /// 有资料在等，而上游有失败的：和失败的那几份有关联的会一直等。没有这种情况时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_failed: Option<UpstreamFailed>,
    /// 没有资料待办，但还有跨资料的发现可以接着算；没有时省略。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shared_pending: bool,
    /// 项目已归档：不全也不能接着算，只在归档时给出。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub archived: bool,
});

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FindingSort {
    #[default]
    Severity,
    Score,
    Recent,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FindingExamples {
    #[default]
    Include,
    Exclude,
    Only,
}

macro_rules! filter_params {
    ($(#[$meta:meta])* $name:ident { $($extra:tt)* }) => {
        structure!($(#[$meta])* $name {
            pub project: Option<String>,
            #[serde(default, rename = "type")]
            pub finding_type: Vec<FindingType>,
            #[serde(default)]
            pub severity: Vec<Severity>,
            #[serde(default)]
            pub band: Vec<ConfidenceBand>,
            #[serde(default)]
            pub state: Vec<FindingState>,
            pub doc: Option<String>,
            pub entity: Option<String>,
            pub rule: Option<String>,
            #[serde(default)]
            pub model_only: bool,
            #[serde(default)]
            pub examples: FindingExamples,
            #[serde(default)]
            pub include_gone: bool,
            $($extra)*
        });
    };
}

filter_params!(FindingListParams {
    #[serde(default)]
    pub sort: FindingSort,
    #[schemars(range(min = 1, max = 1000))]
    pub limit: Option<u32>,
    pub cursor: Option<String>,
});

structure!(FindingList {
    pub items: Vec<FindingItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coverage: Option<FindingCoverage>,
    /// 按某份资料筛、而这份资料没有读到内容：没有匹配的不等于没有发现。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub document_not_read: bool,
    /// 按某份资料筛、而它或它里面的资料还在排队或正在处理：没有匹配的不等于没有发现。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub document_processing: bool,
});

structure!(FindingStatsParams {
    pub project: Option<String>,
    pub doc: Option<String>,
    pub entity: Option<String>,
    #[serde(default)]
    pub include_gone: bool,
});

#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FindingCount<K> {
    pub code: K,
    pub count: u64,
}

structure!(FindingStats {
    pub by_type: Vec<FindingCount<FindingType>>,
    pub by_severity: Vec<FindingCount<Severity>>,
    pub by_band: Vec<FindingCount<ConfidenceBand>>,
    pub by_state: Vec<FindingCount<FindingState>>,
    pub excluded: Vec<FindingCount<ExclusionReason>>,
    /// 排除统计仍待复核时为 false，此时 excluded 为空；统计完整时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclusions_complete: Option<bool>,
    pub coverage: FindingCoverage,
});

structure!(FindingShowParams {
    pub project: Option<String>,
    pub id: String,
    #[schemars(range(min = 1, max = 1000))]
    pub limit: Option<u32>,
    pub cursor: Option<String>,
});

#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FindingDetails {
    #[serde(flatten)]
    pub summary: FindingItem,
    pub anchor: FindingAnchor,
    pub calculation_state: CalculationState,
    pub severity_details: SeverityDetails,
    pub confidence_details: FindingConfidence,
    pub score_details: RiskScore,
    pub remediation: String,
    pub ruleset_fingerprint: String,
    pub truncated: bool,
}

structure!(FindingShow {
    pub finding: FindingDetails,
    pub impact: Vec<ImpactItem>,
    pub non_client_impact: Vec<ImpactItem>,
    pub evidence: Vec<FindingEvidence>,
    pub evidence_counts: Vec<EvidenceCount>,
    /// 处置后有新增、但指不准是哪一处的资料。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unplaced_evidence: Vec<UnplacedEvidence>,
    pub decisions: Vec<FindingDecisionHistory>,
    pub related: Vec<FindingItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
});

structure!(FindingMarksParams {
    pub project: Option<String>,
    #[serde(default)]
    #[schemars(length(max = 500))]
    pub entity: Vec<String>,
    #[serde(default)]
    #[schemars(length(max = 500))]
    pub doc: Vec<String>,
});

structure!(FindingMark {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub highest: Option<Severity>,
    pub by_severity: Vec<FindingCount<Severity>>,
});

structure!(FindingMarks {
    pub items: Vec<FindingMark>,
});

codes!(FindingDecisionAction {
    Confirmed => "confirmed", Fixed => "fixed", FalsePositive => "false_positive",
    Accepted => "accepted", Reopen => "reopen",
});

pub const MAX_DECISION_NOTE_BYTES: usize = 1024;
pub const DECISION_ENVELOPE_VERSION: u32 = 1;

structure!(FindingDecideParams {
    pub project: Option<String>,
    #[schemars(length(min = 1, max = 1000))]
    pub id: Vec<String>,
    #[serde(rename = "as")]
    pub action: FindingDecisionAction,
    pub reason: Option<DispositionReason>,
    #[schemars(length(max = 1024), extend("x-untrusted" = true))]
    pub note: Option<String>,
    #[schemars(extend("format" = "date"))]
    pub until: Option<String>,
});

#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum FindingDecisionPayload {
    SetDisposition {
        finding_id: String,
        disposition: Disposition,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<DispositionReason>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(length(max = 1024), extend("x-untrusted" = true))]
        note: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(extend("format" = "date"))]
        until: Option<String>,
    },
    ClearDisposition {
        finding_id: String,
    },
}

structure!(
    /// 签名载荷为去掉 signature 字段的 JCS，由核心验证签名、序号与项目作用域。
    FindingDecisionEnvelope {
        #[schemars(extend("const" = DECISION_ENVELOPE_VERSION))]
        pub schema_version: u32,
        pub id: String,
        pub project_id: String,
        pub client_id: String,
        #[schemars(range(min = 1, max = 9_007_199_254_740_991u64))]
        pub seq: u64,
        pub hlc: Hlc,
        pub payload: FindingDecisionPayload,
        pub signature: String,
    }
);

structure!(FindingDecisionHistory {
    pub operation_id: String,
    pub client_id: String,
    pub time: FindingTime,
    pub payload: FindingDecisionPayload,
});

structure!(FindingDecisionResult {
    pub operation_id: String,
    pub id: String,
    pub state: FindingState,
});

structure!(FindingPlaceWarning {
    pub document: FindingDocumentPlaces,
    #[serde(default)]
    pub places_incomplete: bool,
    #[schemars(extend("x-untrusted" = true))]
    pub places: Vec<String>,
});

structure!(FindingDecideResult {
    pub items: Vec<FindingDecisionResult>,
    /// 标记“已从资料里删掉”时，提示同一内容在导入时有多处位置。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remaining_places: Vec<FindingPlaceWarning>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub place_check_incomplete: bool,
});

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FindingExportFormat {
    #[default]
    Csv,
    Json,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FindingExportRows {
    #[default]
    Finding,
    Evidence,
}

filter_params!(
    #[schemars(transform = crate::cli::confirmation_params_schema)]
    FindingExportParams {
    #[serde(default)]
    pub current: bool,
    /// 本次拆分拒绝签发的凭据，只确认匹配的导出。
    #[schemars(extend("pattern" = crate::cli::CONFIRMATION_PATTERN))]
    pub current_confirmation: Option<String>,
    pub out: String,
    #[serde(default)]
    pub format: FindingExportFormat,
    #[serde(default)]
    pub rows: FindingExportRows,
    #[serde(default)]
    pub without_values: bool,
});

structure!(
    /// 导出文件中的一行；JSON 文件为这些行组成的数组。
    FindingExportRow {
        pub id: String,
        #[serde(rename = "type")]
        pub finding_type: FindingType,
        pub subkind: String,
        pub severity: Severity,
        pub score: f32,
        pub confidence: f32,
        pub state: FindingState,
        pub anchor: FindingAnchor,
        pub evidence_count: u64,
        pub document_count: u64,
        #[serde(default)]
        pub example_only: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(extend("x-untrusted" = true))]
        pub value: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(extend("x-untrusted" = true))]
        pub filename: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub evidence: Option<FindingEvidence>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub disposition: Option<Disposition>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(extend("format" = "date"))]
        pub until: Option<String>,
        #[serde(default)]
        pub acceptance_expired: bool,
        /// 证据位置是否不可用，仅证据行提供。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub unavailable: Option<bool>,
        /// 资料在导入时记录的文件位置总数，包含超过本格式列出上限的部分。位置没有核全时为空。
        #[serde(default)]
        pub place_count: Option<u64>,
        /// 导入时的完整文件路径与容器链。超过列出上限时，末项说明余下处数和查看方法。
        #[serde(default)]
        #[schemars(extend("x-untrusted" = true))]
        pub places: Vec<String>,
    }
);

structure!(FindingExportResult {
    pub items: u64,
    pub format: FindingExportFormat,
    pub rows: FindingExportRows,
    pub with_values: bool,
    /// 风险算到哪了，同 `finding list` 的 `coverage.risk`：不是 `current` 时导出的可能不全。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk: Option<RiskCoverage>,
    /// 还没处理完的资料数，与 `pipeline status` 的 `unfinished` 是同一个数：在排队或正在解析、抽取、整理图谱、算风险的，
    /// 一份资料只数一次。不为空时没有匹配的不等于没有发现；没有时省略，归档项目也不给。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unfinished: Option<u64>,
    /// 上面那些里，因为沙箱用不了、解析不了的份数：等多久都不会自己做完。没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unfinished_sandbox: Option<u64>,
    /// 删掉的资料还在清理，剩下的结果可能还会变；它们不算在 `unfinished` 里。没有时省略，归档项目也不给。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cleaning: bool,
    /// 结果现在还不能当成结论的缘由，按先后列。命令行、导出回执与界面都照它说；空的才可以说“没有发现”。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caveats: Option<Vec<FindingCaveat>>,
    /// 同 `pipeline status` 的 `unpublished`：导出的内容不包括它们的最新结果。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unpublished: Option<crate::pipeline::UnpublishedHint>,
    /// 图片没有识别文字的资料：结果不包括图里的内容；没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr_skipped: Option<crate::pipeline::OcrSkippedHint>,
    /// 有的部分没读出来、照常算了风险的资料：结果不包括没读到的内容；没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partly_read: Option<crate::pipeline::PartlyReadHint>,
    /// 没读成的资料与还不支持的格式；都没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_read: Option<crate::pipeline::NotReadHint>,
});

structure!(FindingRunParams {
    pub project: Option<String>,
    #[serde(default)]
    pub all: bool,
    #[serde(default)]
    pub stale: bool,
    #[serde(default)]
    pub retry_failed: bool,
    #[schemars(range(min = 1))]
    pub budget_secs: Option<u64>,
});

structure!(FindingRun {
    pub documents: u64,
    pub findings_new: u64,
    pub findings_changed: u64,
    pub findings_gone: u64,
    /// 当前可推进的资料待办。
    pub pending: u64,
    /// 还没处理完的资料数，与 `pipeline status` 的 `unfinished` 是同一个数：在排队或正在解析、抽取、整理图谱、算风险的，
    /// 一份资料只数一次。不为空时没有匹配的不等于没有发现；没有时省略，归档项目也不给。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unfinished: Option<u64>,
    /// 上面那些里，因为沙箱用不了、解析不了的份数：等多久都不会自己做完。没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unfinished_sandbox: Option<u64>,
    /// 删掉的资料还在清理，剩下的结果可能还会变；它们不算在 `unfinished` 里。没有时省略，归档项目也不给。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cleaning: bool,
    /// 结果现在还不能当成结论的缘由，按先后列。命令行、导出回执与界面都照它说；空的才可以说“没有发现”。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caveats: Option<Vec<FindingCaveat>>,
    /// 发布等待所涉及的资料数，按资料去重。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_upstream: Option<u64>,
    pub failed: u64,
    pub caught_up: bool,
    /// 同 `pipeline status` 的 `unpublished`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unpublished: Option<crate::pipeline::UnpublishedHint>,
    /// 图片没有识别文字的资料：结果不包括图里的内容；没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr_skipped: Option<crate::pipeline::OcrSkippedHint>,
    /// 有的部分没读出来、照常算了风险的资料：结果不包括没读到的内容；没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partly_read: Option<crate::pipeline::PartlyReadHint>,
    /// 没读成的资料与还不支持的格式；都没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_read: Option<crate::pipeline::NotReadHint>,
    pub interrupted: bool,
    pub budget_reached: bool,
    pub yielded: bool,
    /// 本轮重算中发生的发现变化，最多列 20 条，详情可用其中的 ID 查看。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub risk_changes: Vec<RiskChange>,
    /// 本轮发现变化总数，超过列出上限时仍保留总数。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub risk_changes_total: u64,
    /// 换版后头一次计算，旧结果没留计入名单又超过样例上限，只核了处数、没逐个核的已处置发现。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub count_only: Vec<String>,
    /// 旧结果还没按现在的风险规则重算完；没有这种情况时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules_changed: Option<RiskRulesChanged>,
    /// 抽取规则变过、要先重抽的资料数。不为空时先重抽（`extract run --stale`）再推进流水线，风险不必先算；没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reextract_first: Option<u64>,
    /// 按旧规则抽过、已经排队或正在重抽的资料数。做完以前仍算重抽这一步，不必算风险；没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reextracting: Option<u64>,
    /// 有资料在等，而上游有失败的：和失败的那几份有关联的会一直等。没有这种情况时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_failed: Option<UpstreamFailed>,
    /// 没有资料待办，但还有跨资料的发现可以接着算；没有时省略。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shared_pending: bool,
});

#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RiskChange {
    pub id: String,
    pub title: String,
    pub from: String,
    pub to: String,
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::contract;
    vec![
        contract::<FindingListParams>("cli.finding-list-params", 1),
        contract::<FindingList>("cli.finding-list", 1),
        contract::<FindingStatsParams>("cli.finding-stats-params", 1),
        contract::<FindingStats>("cli.finding-stats", 1),
        contract::<FindingShowParams>("cli.finding-show-params", 1),
        contract::<FindingShow>("cli.finding-show", 1),
        contract::<FindingMarksParams>("cli.finding-marks-params", 1),
        contract::<FindingMarks>("cli.finding-marks", 1),
        contract::<FindingDecideParams>("cli.finding-decide-params", 1),
        contract::<FindingDecideResult>("cli.finding-decide-result", 1),
        contract::<FindingExportParams>("cli.finding-export-params", 1),
        contract::<Vec<FindingExportRow>>("rsk.export-rows", 1),
        contract::<FindingExportResult>("cli.finding-export-result", 1),
        contract::<FindingRunParams>("cli.finding-run-params", 1),
        contract::<FindingRun>("cli.finding-run", 1),
        contract::<FindingDecisionEnvelope>("rsk.decision-envelope", DECISION_ENVELOPE_VERSION),
    ]
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn grf_007_decision_contract_keeps_reason_and_note_out_of_the_result() {
        let params: FindingDecideParams = serde_json::from_value(json!({
            "id": ["fnd_fixture"],
            "as": "fixed",
            "reason": "rotated",
            "note": "夹具"
        }))
        .unwrap();
        assert_eq!(params.action, FindingDecisionAction::Fixed);
        assert_eq!(params.reason, Some(DispositionReason::Rotated));
        assert!(Disposition::Fixed.allows_reason(params.reason));
        assert!(!Disposition::Accepted.allows_reason(params.reason));
        assert!(!Disposition::FalsePositive.allows_reason(None));
        assert!(Disposition::Confirmed.allows_reason(None));
        let schema = crate::find_contract("cli.finding-decide-result")
            .unwrap()
            .schema();
        assert!(
            schema["$defs"]["FindingDecisionResult"]["properties"]
                .get("note")
                .is_none()
        );
        assert_eq!(schema["$defs"]["FindingState"]["enum"][3], "recurred");
    }

    #[test]
    fn arc_007_finding_parameters_are_registered_and_reject_unknown_fields() {
        for action in ["list", "stats", "show", "marks", "decide", "export", "run"] {
            let name = format!("cli.finding-{action}-params");
            let schema = crate::find_contract(&name).unwrap().schema();
            assert_eq!(schema["additionalProperties"], false, "{action}");
        }
        let invalid = json!({ "type": ["password_reuse"], "mask": true });
        assert!(serde_json::from_value::<FindingListParams>(invalid).is_err());
        let params: FindingListParams = serde_json::from_value(json!({
            "type": ["password_reuse"], "severity": ["critical", "high"]
        }))
        .unwrap();
        assert_eq!(params.finding_type, [FindingType::PasswordReuse]);
        assert_eq!(params.sort, FindingSort::Severity);
    }
}
