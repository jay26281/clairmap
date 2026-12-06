//! 规范值：纯函数，只取决于类型与原始值（ADR-0039 D95 第 3–7 点；由 s8-a3 实现）。
//!
//! 冻结小表与共享函数（`host_key`、`site_key`、`normalize_path`）在 `canon/frozen.rs`（s8-a3 建）。
//! `CANON_VERSION` 在 `clairmap-contracts`；黄金样例把两者绑在一起。
//!
//! 步骤 0 的骨架：[`canonical`] 与三个共享函数一律返回 [`CanonError::NotDeterministic`]，
//! [`is_frozen`] 一律返回 `false`。

use clairmap_contracts::ontology::EntityType;

/// 规范化的作用域（D95 第 4 点）：需要作用域的类型（account、service、web_path、file_path、file_share、user_group、
/// cloud_resource）由引擎从结构上下文定作用域；定不了时整体加 `?doc:<document_id>#` 前缀。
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
    /// worker 在解析时算好的密钥指纹（`private_key.public_key_fingerprint` 等 metadata 子块，D95 第 6 点）；
    /// 没有时为空，此时密钥类型的规范值为空、带属性 `canon_pending = worker`。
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
/// 步骤 0 的骨架一律返回 [`CanonError::NotDeterministic`]。TODO(s8-a3)。
pub fn canonical(_entity_type: EntityType, _input: &CanonInput<'_>) -> Result<String, CanonError> {
    Err(CanonError::NotDeterministic)
}

/// 主机键（IP、域名、主机名的规范值；服务、路径等的作用域）。
///
/// 步骤 0 的骨架返回 [`CanonError::NotDeterministic`]。TODO(s8-a3)。
pub fn host_key(_host: &str) -> Result<String, CanonError> {
    Err(CanonError::NotDeterministic)
}

/// 站点键（URL 的规范值：协议、主机、端口与路径前缀）。
///
/// 步骤 0 的骨架返回 [`CanonError::NotDeterministic`]。TODO(s8-a3)。
pub fn site_key(_url: &str) -> Result<String, CanonError> {
    Err(CanonError::NotDeterministic)
}

/// 路径规范化（文件路径、网站目录共用）。
///
/// 步骤 0 的骨架返回 [`CanonError::NotDeterministic`]。TODO(s8-a3)。
pub fn normalize_path(_path: &str) -> Result<String, CanonError> {
    Err(CanonError::NotDeterministic)
}

/// 该类型的规范值规则是否已随 M1 冻结（M1 的确定性类型为真）。
///
/// 步骤 0 的骨架一律返回 `false`。TODO(s8-a3)。
pub fn is_frozen(_entity_type: EntityType) -> bool {
    false
}
