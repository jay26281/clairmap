//! 规范值：纯函数，只取决于类型与原始值（ADR-0039 D95；ERS-010）。
//!
//! 规范值是确定性实体 ID 的组成部分：一旦 M1 冻结，改动任何细节都必须升 [`CANON_VERSION`]
//! 并迁移旧 ID。M1 的确定性类型进 `golden/canon-v1.jsonl`；EXT-007 的 M2+ 函数本切片实现、
//! 不冻结，进 `golden/canon-preview.jsonl`。
//!
//! 冻结小表与共享函数（`host_key`、`site_key`、`normalize_path`）在 [`frozen`]。
//!
//! # 全局主机键
//!
//! [`host_key`] 只接受 IP 或 FQDN：短主机名、`localhost`、回环地址、`0.0.0.0`、link-local 与
//! 通配地址返回 [`CanonError::Invalid`]。引擎在给 service、web_path、account 定作用域时先调它，
//! 不是全局主机键就改用 [`Scope::UnknownInDocument`]（`?doc:<document_id>#` 前缀），不要因此
//! 丢掉提及（ontology.md 2.6、rulings.md V9）。
//!
//! [`CANON_VERSION`]: clairmap_contracts::ontology::CANON_VERSION

pub mod frozen;
mod identity;
mod network;
mod pii;
mod preview;
mod secret;
mod util;

use clairmap_contracts::ontology::{EntityType, IdScheme, OntologyPhase};

pub use frozen::{host_key, normalize_path, site_key};
pub use network::idna_to_ascii;
pub use preview::company_key;
pub use util::fold_width as fold_fullwidth_ascii;

/// 规范化的作用域（D95 第 4 点）：需要作用域的类型（account、service、web_path、file_path、
/// file_share、user_group、cloud_resource）由引擎从结构上下文定作用域；定不了时整体加
/// `?doc:<document_id>#` 前缀。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope<'a> {
    /// 不需要作用域的类型。
    NotScoped,
    /// 作用域已知（如主机或系统标识的规范值）。
    Known(&'a str),
    /// 作用域不明：加 `?doc:<document_id>#` 前缀。
    UnknownInDocument(&'a str),
}

/// 规范化的输入。
#[derive(Debug, Clone, Copy)]
pub struct CanonInput<'a> {
    /// 原始值。
    pub raw: &'a str,
    /// 作用域。
    pub scope: Scope<'a>,
    /// worker 在解析时算好的密钥指纹（`private_key.public_key_fingerprint` 等 metadata 子块，
    /// D95 第 6 点）；没有时为空，此时密钥类型的规范值为空、带属性 `canon_pending = worker`。
    pub worker_fingerprint: Option<&'a str>,
}

/// 规范化失败。不含被拒绝的值。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanonError {
    /// 该类型的规范值规则尚未实现或尚未冻结。
    NotDeterministic,
    /// 原始值不是该类型的合法取值。
    Invalid,
    /// 原始值含 `0x00`（规范化函数保证输出不含 `0x00`）。
    ContainsNul,
    /// 超过长度上限。
    TooLong,
    /// 需要 worker 在解析时算出的指纹（ASN.1、OpenSSH 私钥结构不在核心里解码，D91 第 2 点）。
    NeedsWorker,
}

/// 规范化：`entity_type` 的规范值。输出是纯函数，只取决于类型与输入。
///
/// 原始值、作用域与 worker 指纹超过 16 KiB 返回 [`CanonError::TooLong`]，含 `0x00` 返回
/// [`CanonError::ContainsNul`]。作用域类型在 `Scope::NotScoped` 时返回 [`CanonError::Invalid`]。
pub fn canonical(entity_type: EntityType, input: &CanonInput<'_>) -> Result<String, CanonError> {
    util::check_input(input.raw)?;
    match input.scope {
        Scope::Known(value) | Scope::UnknownInDocument(value) => util::check_auxiliary(value)?,
        Scope::NotScoped => {}
    }
    if let Some(fingerprint) = input.worker_fingerprint {
        util::check_auxiliary(fingerprint)?;
    }
    let result = match entity_type {
        // M1 冻结类型。
        EntityType::Ip => network::canonical_ip(input.raw),
        EntityType::Cidr => network::canonical_cidr(input.raw),
        EntityType::Domain => network::canonical_domain(input.raw),
        EntityType::Url => network::canonical_url(input.raw),
        EntityType::Mac => network::canonical_mac(input.raw),
        EntityType::Service => network::canonical_service(input.raw, input.scope),
        EntityType::WebPath => network::canonical_web_path(input.raw, input.scope),
        EntityType::AppId => identity::canonical_app_id(input.raw),
        EntityType::Account => identity::canonical_account(input.raw, input.scope),
        EntityType::Credential => secret::canonical_credential(input.raw),
        EntityType::PrivateKey => secret::canonical_private_key(input.worker_fingerprint),
        EntityType::PublicKey => secret::canonical_public_key(input.raw, input.worker_fingerprint),
        EntityType::AccessKey => secret::canonical_access_key(input.raw),
        EntityType::ConnectionString => secret::canonical_connection_string(input.raw),
        EntityType::PasswordHash => secret::canonical_password_hash(input.raw),
        EntityType::Certificate => {
            secret::canonical_certificate(input.raw, input.worker_fingerprint)
        }
        EntityType::Uscc => identity::canonical_uscc(input.raw),
        EntityType::Phone => pii::canonical_phone(input.raw),
        EntityType::Email => pii::canonical_email(input.raw),
        EntityType::IdCard => pii::canonical_id_card(input.raw),
        EntityType::SocialAccount => pii::canonical_social_account(input.raw),
        EntityType::BankCard => pii::canonical_bank_card(input.raw),
        EntityType::FilingNumber => identity::canonical_filing_number(input.raw),

        // EXT-007 的 M2+ 函数：本切片实现、尚未冻结。
        EntityType::Vulnerability => preview::canonical_vulnerability(input.raw),
        EntityType::CloudResource => preview::canonical_cloud_resource(input.raw, input.scope),
        EntityType::ContainerImage => preview::canonical_container_image(input.raw),
        EntityType::CodeRepo => preview::canonical_code_repo(input.raw),
        EntityType::Address => preview::canonical_address(input.raw),
        EntityType::MobileDeviceId => preview::canonical_mobile_device_id(input.raw),
        EntityType::Product => preview::canonical_product(input.raw),
        EntityType::MemberNo => preview::canonical_member_no(input.raw),

        // 其余需要作用域的类型：M1 还没有规范值规则，但作用域契约先成立。
        EntityType::FilePath | EntityType::FileShare | EntityType::UserGroup => {
            check_scope_only(input.scope)?;
            Err(CanonError::NotDeterministic)
        }
        // 软类型、没有规范值规则的类型、以及尚未实现的确定性类型。
        _ => Err(CanonError::NotDeterministic),
    }?;
    if result.contains('\0') {
        return Err(CanonError::ContainsNul);
    }
    Ok(result)
}

/// 需要作用域的类型在作用域缺失时返回 [`CanonError::Invalid`]（任务书 3.1）。
fn check_scope_only(scope: Scope<'_>) -> Result<(), CanonError> {
    match scope {
        Scope::Known(value) | Scope::UnknownInDocument(value) => {
            if util::trim_ascii_ws(value).is_empty() {
                Err(CanonError::Invalid)
            } else {
                Ok(())
            }
        }
        Scope::NotScoped => Err(CanonError::Invalid),
    }
}

/// 该类型的规范值规则是否已随 M1 冻结：M1 的确定性类型为真（ontology.md 第 3 节的冻结时机）。
pub fn is_frozen(entity_type: EntityType) -> bool {
    entity_type.phase() == OntologyPhase::M1 && entity_type.id_scheme() == IdScheme::Deterministic
}
