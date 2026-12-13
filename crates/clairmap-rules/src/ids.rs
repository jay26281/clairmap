//! 提及 ID 与文档标签 ID：纯函数，不带密钥（ADR-0039 D95 第 1 点）。
//!
//! 提及 ID = `men_` + hex(SHA-256(块 ID ‖ start ‖ end ‖ 附加区间 ‖ 抽取器 ID@版本 ‖ 实体类型))[0..32]，
//! 字段间 `0x00`，整数为十进制文本，**不含提及的值**（ontology.md 第 3 节）。
//! 附加区间是 `parts` 里每一项的「块 ID ‖ start ‖ end」，按 `parts` 的顺序接在主区间之后；没有附加区间时这一段为空。
//! `[0..32]` 是摘要十六进制文本的前 32 个字符（即摘要的前 16 字节），所以 ID 一共 36 个字符。
//!
//! 文档标签 ID = `dtg_` + hex(SHA-256(文档 ID ‖ 来源 ‖ 规则 ‖ 标签))[0..32]，分隔规则相同。
//!
//! 黄金样例在 `golden/mention-id-v1.jsonl`（由独立于本实现的脚本按上面的公式算出，测试逐行比对）。

use clairmap_contracts::common::Span;
use clairmap_contracts::ontology::{EntityType, MentionPart};
use sha2::{Digest, Sha256};

use crate::{ENGINE_ID, ENGINE_VERSION};

/// 字段之间的分隔字节。
const SEPARATOR: &[u8] = b"\0";

/// 内置规则引擎的提及 ID（抽取器固定为 `clairmap.rules@<ENGINE_VERSION>`）：
/// 规则包升级不改变提及 ID。
pub fn mention_id(
    block_id: &str,
    span: Span,
    parts: &[MentionPart],
    entity_type: EntityType,
) -> String {
    mention_id_with(
        ENGINE_ID,
        &ENGINE_VERSION.to_string(),
        block_id,
        span,
        parts,
        entity_type,
    )
}

/// 指定抽取器与版本的提及 ID（插件抽取器与将来的引擎版本用）。
pub fn mention_id_with(
    extractor: &str,
    version: &str,
    block_id: &str,
    span: Span,
    parts: &[MentionPart],
    entity_type: EntityType,
) -> String {
    let mut writer = FieldWriter {
        hash: &mut Sha256::new(),
        first: true,
    };
    writer.push(block_id.as_bytes());
    writer.push_number(span.start);
    writer.push_number(span.end);
    for part in parts {
        writer.push(part.block_id.as_bytes());
        writer.push_number(part.span.start);
        writer.push_number(part.span.end);
    }
    // `抽取器@版本`：与 `format!("{extractor}@{version}")` 写入的字节一样。
    writer.push(extractor.as_bytes());
    writer.hash.update(b"@");
    writer.hash.update(version.as_bytes());
    writer.push(entity_type_code(entity_type).as_bytes());
    let digest: [u8; 32] = writer.hash.clone().finalize().into();
    format!("men_{}", hex_prefix(&digest))
}

/// ID 公式的字段写入：字段之间加分隔符；整数按十进制文本写入，写进栈上的缓冲，不分配字符串。
struct FieldWriter<'a> {
    hash: &'a mut Sha256,
    first: bool,
}

impl FieldWriter<'_> {
    fn push(&mut self, text: &[u8]) {
        if !self.first {
            self.hash.update(SEPARATOR);
        }
        self.first = false;
        self.hash.update(text);
    }

    fn push_number(&mut self, value: u32) {
        let mut buffer = [0u8; 10];
        let mut at = buffer.len();
        let mut value = u64::from(value);
        loop {
            at -= 1;
            buffer[at] = b'0' + (value % 10) as u8;
            value /= 10;
            if value == 0 {
                break;
            }
        }
        self.push(&buffer[at..]);
    }
}

/// 文档标签 ID：`dtg_` + hex(SHA-256(…))[0..32]；`source` 是 `rule`、`yara` 或 `external_ref`（外部引用的标签没有规则，`rule` 传空串）。
pub fn doc_tag_id(document_id: &str, source: &str, rule: &str, tag: &str) -> String {
    let mut hash = Sha256::new();
    let mut first = true;
    for text in [document_id, source, rule, tag] {
        if !first {
            hash.update(SEPARATOR);
        }
        first = false;
        hash.update(text.as_bytes());
    }
    let digest: [u8; 32] = hash.finalize().into();
    format!("dtg_{}", hex_prefix(&digest))
}

/// 抽取器标识 `ID@版本`（提及 ID 的组成部分）。
pub fn engine_extractor() -> String {
    format!("{ENGINE_ID}@{ENGINE_VERSION}")
}

/// 实体类型的代码（序列化名称，即 ontology.md 2.2 的类型代码）。
pub(crate) fn entity_type_code(entity_type: EntityType) -> &'static str {
    match entity_type {
        EntityType::Ip => "ip",
        EntityType::Cidr => "cidr",
        EntityType::Domain => "domain",
        EntityType::Url => "url",
        EntityType::Mac => "mac",
        EntityType::Email => "email",
        EntityType::Phone => "phone",
        EntityType::IdCard => "id_card",
        EntityType::BankCard => "bank_card",
        EntityType::Uscc => "uscc",
        EntityType::Account => "account",
        EntityType::Credential => "credential",
        EntityType::PrivateKey => "private_key",
        EntityType::AccessKey => "access_key",
        EntityType::ConnectionString => "connection_string",
        EntityType::PasswordHash => "password_hash",
        EntityType::Certificate => "certificate",
        EntityType::Host => "host",
        EntityType::BusinessSystem => "business_system",
        EntityType::Person => "person",
        EntityType::Organization => "organization",
        EntityType::Department => "department",
        EntityType::Service => "service",
        EntityType::WebPath => "web_path",
        EntityType::Asn => "asn",
        EntityType::Wifi => "wifi",
        EntityType::NetworkZone => "network_zone",
        EntityType::MobileApp => "mobile_app",
        EntityType::MiniProgram => "mini_program",
        EntityType::OfficialAccount => "official_account",
        EntityType::AppId => "app_id",
        EntityType::ChatGroup => "chat_group",
        EntityType::DeviceSerial => "device_serial",
        EntityType::RemoteAccessId => "remote_access_id",
        EntityType::MobileDeviceId => "mobile_device_id",
        EntityType::Facility => "facility",
        EntityType::Product => "product",
        EntityType::Database => "database",
        EntityType::FileShare => "file_share",
        EntityType::FilePath => "file_path",
        EntityType::CodeRepo => "code_repo",
        EntityType::ContainerImage => "container_image",
        EntityType::FileHash => "file_hash",
        EntityType::DataAsset => "data_asset",
        EntityType::CloudAccount => "cloud_account",
        EntityType::CloudResource => "cloud_resource",
        EntityType::ObjectBucket => "object_bucket",
        EntityType::K8sCluster => "k8s_cluster",
        EntityType::UserGroup => "user_group",
        EntityType::AdDomain => "ad_domain",
        EntityType::PublicKey => "public_key",
        EntityType::Webhook => "webhook",
        EntityType::IdDocument => "id_document",
        EntityType::SocialAccount => "social_account",
        EntityType::MemberNo => "member_no",
        EntityType::VehicleId => "vehicle_id",
        EntityType::Address => "address",
        EntityType::FinancialAccount => "financial_account",
        EntityType::Vulnerability => "vulnerability",
        EntityType::ReportedIssue => "reported_issue",
        EntityType::ThreatEntity => "threat_entity",
        EntityType::FilingNumber => "filing_number",
    }
}

/// 摘要的前 16 字节写成 32 个小写十六进制字符。
pub(crate) fn hex_prefix(digest: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(32);
    for byte in &digest[..16] {
        out.push(HEX[usize::from(byte >> 4)] as char);
        out.push(HEX[usize::from(byte & 0x0f)] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(start: u32, end: u32) -> Span {
        Span { start, end }
    }

    fn part(block_id: &str, start: u32, end: u32) -> MentionPart {
        MentionPart {
            block_id: block_id.into(),
            span: span(start, end),
        }
    }

    /// 公式的最小复述（照 ontology.md 第 3 节逐字段拼接），用来核对接线没有接错：
    /// 已知答案以黄金文件为准，这里只核对分隔符、十进制文本与取前 16 字节。
    #[test]
    fn ers_003_mention_id_follows_the_documented_formula() {
        let block_id = "blk_0123456789abcdef0123456789abcdef";
        let id = mention_id(block_id, span(5, 16), &[], EntityType::Ip);
        let mut manual = Sha256::new();
        manual.update(format!("{block_id}\0\x35\0\x31\x36\0{}\0ip", engine_extractor()).as_bytes());
        let digest: [u8; 32] = manual.finalize().into();
        let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(id, format!("men_{}", &hex[..32]));
        assert_eq!(id.len(), 36, "men_ 加 32 个十六进制字符");
        assert_eq!(engine_extractor(), "clairmap.rules@1");

        // 附加区间按顺序接在主区间之后；没有附加区间时这一段为空。
        let with_parts = mention_id(
            block_id,
            span(5, 16),
            &[part("blk_a", 0, 3), part("blk_b", 7, 9)],
            EntityType::Url,
        );
        let mut manual = Sha256::new();
        manual.update(
            format!(
                "{block_id}\0\x35\0\x31\x36\0blk_a\0\x30\0\x33\0blk_b\0\x37\0\x39\0{}\0url",
                engine_extractor()
            )
            .as_bytes(),
        );
        let digest: [u8; 32] = manual.finalize().into();
        let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(with_parts, format!("men_{}", &hex[..32]));
        assert_ne!(with_parts, id);

        // 指定抽取器与版本。
        let plugin = mention_id_with(
            "clairmap.plugin.demo",
            "3",
            block_id,
            span(5, 16),
            &[],
            EntityType::Ip,
        );
        let mut manual = Sha256::new();
        manual.update(format!("{block_id}\0\x35\0\x31\x36\0clairmap.plugin.demo@3\0ip").as_bytes());
        let digest: [u8; 32] = manual.finalize().into();
        let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(plugin, format!("men_{}", &hex[..32]));

        let tag = doc_tag_id(
            "doc_0123456789abcdef0123456789abcdef",
            "rule",
            "example.custom/tag",
            "pii",
        );
        let mut manual = Sha256::new();
        manual.update(b"doc_0123456789abcdef0123456789abcdef\0rule\0example.custom/tag\0pii");
        let digest: [u8; 32] = manual.finalize().into();
        let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(tag, format!("dtg_{}", &hex[..32]));
        assert_ne!(
            tag,
            doc_tag_id(
                "doc_0123456789abcdef0123456789abcdef",
                "yara",
                "example.custom/tag",
                "pii"
            )
        );
    }

    /// 类型代码与契约的序列化名称一致（新类型追加在枚举末尾时，这里漏写会被发现）。
    #[test]
    fn ers_003_entity_type_codes_match_the_contract_names() {
        for entity_type in EntityType::ALL {
            let serde = serde_json::to_value(entity_type).expect("序列化");
            assert_eq!(
                serde.as_str().expect("类型代码是文本"),
                entity_type_code(entity_type),
                "{}",
                entity_type.name_zh()
            );
        }
    }

    #[test]
    fn ers_003_mention_id_boundaries() {
        // 同区间不同类型、不同附加区间、空的块 ID 都得到不同的 ID。
        let a = mention_id("blk", span(0, 0), &[], EntityType::Ip);
        let b = mention_id("blk", span(0, 0), &[], EntityType::Cidr);
        let c = mention_id("blk", span(0, 0), &[], EntityType::Ip);
        assert_eq!(a, c);
        assert_ne!(a, b);
        assert_ne!(mention_id("", span(0, u32::MAX), &[], EntityType::Ip), a);
        assert_ne!(
            mention_id("blk", span(0, 0), &[], EntityType::Ip),
            mention_id("blk", span(0, 0), &[part("blk", 0, 0)], EntityType::Ip)
        );
        assert!(mention_id("块", span(1, 4), &[], EntityType::Email).starts_with("men_"));
    }
}
