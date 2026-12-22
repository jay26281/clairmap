//! 记录 ID（ADR-0027 第 5 条、ADR-0010）。
//!
//! - **随机 ID**：项目、批次、笔记、操作、审计事件、任务、客户端用 UUIDv7（RFC 9562）：48 位 Unix 毫秒时间戳 + 74 位随机数，
//!   文本形式为小写、带连字符的 36 个字符。随机数取自操作系统（`getrandom`），不用 uuid crate 自带的随机源。
//! - **确定性 ID**：[`HmacIds`]，用项目 ID 密钥做 HMAC-SHA256（docs/specs/ontology.md 第 3 节、crypto.md 第 6 节）。
//!   对象 ID = HMAC(密钥, SHA-256(明文))；出处、请求等带标签的 ID = HMAC(密钥, 标签 ‖ 0x00 ‖ 部分一 ‖ 0x00 ‖ 部分二 ……)。
//!   项目 ID 密钥不同则全部 ID 不同，共享项目密钥的两端对同一内容得到同一个 ID（ING-003、ARC-009）。
//!   实体 ID（[`HmacIds::entity_id`]，标签 `entity`）与锚定软实体 ID（[`HmacIds::anchored_soft_id`]，标签 `soft`）也在这里：
//!   `ent_` + hex(HMAC(密钥, 标签 ‖ 类型 ‖ canon_v ‖ 规范值))[0..32]（ERS-003、ERS-004、ERS-010；切片 8 起实现，实体表随切片 9）。

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use clairmap_contracts::ontology::EntityType;
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

use crate::infra::crypto::keystore::Secret32;
use crate::infra::crypto::keystore::derive::hex_encode;
use crate::infra::crypto::object::ObjectId;
use crate::infra::db::enum_text;

/// 生成 ID 失败。不含任何数据（尤其不含被拒绝的输入）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IdError {
    /// 取系统随机数失败（极少见：操作系统随机源不可用）。
    RandomUnavailable,
    /// 确定性 ID 的标签或某个部分含 0x00：拒绝，不静默拼接（否则不同的切分可能得到同一个 ID）。
    NulInPart,
}

impl fmt::Display for IdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RandomUnavailable => f.write_str("系统随机数不可用，无法生成 ID"),
            Self::NulInPart => f.write_str("确定性 ID 的输入含 0x00，已拒绝"),
        }
    }
}

impl std::error::Error for IdError {}

/// 当前时刻的 UUIDv7。系统时钟早于 1970 年时按 0 毫秒处理（ID 仍唯一，只是不再按时间有序）。
pub(crate) fn uuid_v7() -> Result<String, IdError> {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0);
    uuid_v7_at(ms)
}

/// 指定毫秒时间戳的 UUIDv7（测试与需要与 HLC 对齐的调用方使用）。时间戳只取低 48 位。
pub(crate) fn uuid_v7_at(unix_ms: u64) -> Result<String, IdError> {
    let mut random = [0u8; 10];
    getrandom::fill(&mut random).map_err(|_| IdError::RandomUnavailable)?;
    let id =
        uuid::Builder::from_unix_timestamp_millis(unix_ms & 0xFFFF_FFFF_FFFF, &random).into_uuid();
    Ok(id.hyphenated().to_string())
}

/// 文本是否为合法的 UUIDv7（小写、带连字符、版本 7、RFC 9562 变体）。读取 client.json 等外部输入时使用。
pub(crate) fn is_uuid_v7(text: &str) -> bool {
    match uuid::Uuid::try_parse(text) {
        Ok(id) => {
            id.get_version_num() == 7
                && id.get_variant() == uuid::Variant::RFC4122
                && id.hyphenated().to_string() == text
        }
        Err(_) => false,
    }
}

/// 确定性 ID 的计算器：持有项目 ID 密钥（crypto.md 第 3 节），释放时清零，`Debug` 不输出内容，不实现 `Clone`。
///
/// 输出不是秘密（文件名、数据库键里都会出现），但密钥是：没有密钥的人无法从内容反推 ID，也无法验证“某个文件在不在项目里”。
pub(crate) struct HmacIds {
    key: Secret32,
}

impl HmacIds {
    /// 接管项目 ID 密钥（`ProjectKeys::id_key()` 的结果）。
    pub(crate) fn new(id_key: Secret32) -> Self {
        Self { key: id_key }
    }

    /// 对象 ID = HMAC-SHA256(项目 ID 密钥, SHA-256(明文) 的 32 字节原始值)（ADR-0025；文件名是它的十六进制）。
    pub(crate) fn object_id(&self, sha256: &[u8; 32]) -> ObjectId {
        let mut mac = self.mac();
        mac.update(sha256);
        ObjectId(mac.finalize().into_bytes().into())
    }

    /// 带标签的确定性 ID：HMAC-SHA256(密钥, 标签 ‖ 0x00 ‖ 部分一 ‖ 0x00 ‖ 部分二 ……)，没有部分时就是标签本身。
    ///
    /// 标签或任何部分含 0x00 时返回 [`IdError::NulInPart`]，不静默拼接：字段以 0x00 分隔，
    /// 含 0x00 的输入会让不同的切分得到同一个输入串（例如 `["a\0b"]` 与 `["a", "b"]`）。
    /// 路径等可能含任意字节的输入取 `OsStr::as_encoded_bytes()`；Unix 路径不会含 0x00，Windows 路径也不会。
    pub(crate) fn labelled(&self, label: &str, parts: &[&[u8]]) -> Result<[u8; 32], IdError> {
        Ok(self
            .labelled_mac(label, parts)?
            .finalize()
            .into_bytes()
            .into())
    }

    pub(crate) fn labelled_verifies(
        &self,
        label: &str,
        parts: &[&[u8]],
        tag: &[u8],
    ) -> Result<bool, IdError> {
        Ok(self.labelled_mac(label, parts)?.verify_slice(tag).is_ok())
    }

    fn labelled_mac(&self, label: &str, parts: &[&[u8]]) -> Result<Hmac<Sha256>, IdError> {
        if label.as_bytes().contains(&0) || parts.iter().any(|part| part.contains(&0)) {
            return Err(IdError::NulInPart);
        }
        let mut mac = self.mac();
        mac.update(label.as_bytes());
        for part in parts {
            mac.update(&[0]);
            mac.update(part);
        }
        Ok(mac)
    }

    /// 同 [`HmacIds::labelled`]，但**只有 `parts[nul_allowed]` 这一段允许含 0x00**，其余各段与标签仍不得含 0x00。
    ///
    /// 容器成员名的无损字节可能含 0x00（UTF-16 存的名称，如 7z、msg 的成员名），而成员出处的 ID 公式
    /// （ADR-0036 D61 第 3 点）把它原样放在“关系 ‖ 0x00 ‖ 名称字节 ‖ 0x00 ‖ 同名序号”里。这一段允许 0x00 不会让不同的切分
    /// 得到同一个输入串：它后面只有一段，且那一段是不带前导零的十进制序号（不含 0x00），所以从输入串的末尾能唯一地切出序号，
    /// 再往前唯一的 0x00 就是名称之后的分隔符。调用方保证 `nul_allowed` 是最后一段之前的一段、且其后只有一段。
    pub(crate) fn labelled_with_nul_part(
        &self,
        label: &str,
        parts: &[&[u8]],
        nul_allowed: usize,
    ) -> Result<[u8; 32], IdError> {
        if label.as_bytes().contains(&0)
            || parts
                .iter()
                .enumerate()
                .any(|(index, part)| index != nul_allowed && part.contains(&0))
        {
            return Err(IdError::NulInPart);
        }
        let mut mac = self.mac();
        mac.update(label.as_bytes());
        for part in parts {
            mac.update(&[0]);
            mac.update(part);
        }
        Ok(mac.finalize().into_bytes().into())
    }

    /// 确定性实体 ID（ontology.md 第 3 节）：`ent_` + hex(HMAC-SHA256(项目 ID 密钥, "entity" ‖ 类型 ‖ canon_v ‖ 规范值))[0..32]，
    /// 字段间 `0x00`，`canon_v` 为十进制文本（ERS-003、ERS-010）。
    ///
    /// 规范值含 `0x00` 时返回 [`IdError::NulInPart`]：规范化函数保证输出不含 `0x00`（ADR-0039 D95 第 2 点）。
    /// 同一规范值在不同类型、不同 `canon_v`、不同项目 ID 密钥下得到不同的 ID；共享项目密钥的两端得到相同的 ID。
    #[allow(
        dead_code,
        reason = "切片 8 起实现并钉死；实体表随切片 9，黄金样例由 s8-a1 加"
    )]
    pub(crate) fn entity_id(
        &self,
        entity_type: EntityType,
        canon_v: u32,
        canonical: &str,
    ) -> Result<String, IdError> {
        self.ent_id("entity", entity_type, canon_v, canonical)
    }

    /// 锚定软实体 ID（ontology.md 2.1 第 7 条、第 3 节）：`ent_` + hex(HMAC-SHA256(项目 ID 密钥, "soft" ‖ 类型 ‖ canon_v ‖
    /// 锚点规范值))[0..32]。规则凭强标识（app_id、DNS 域名、威胁对象名称原文）从结构化来源创建软实体时用，两端一致（ERS-004）；
    /// 人工与模型创建的软实体仍用 UUIDv7。
    #[allow(dead_code, reason = "切片 8 起实现并钉死；软实体表随切片 9")]
    pub(crate) fn anchored_soft_id(
        &self,
        entity_type: EntityType,
        canon_v: u32,
        anchor: &str,
    ) -> Result<String, IdError> {
        self.ent_id("soft", entity_type, canon_v, anchor)
    }

    /// `ent_` + 前 32 位十六进制：标签 ‖ 类型代码 ‖ canon_v 十进制 ‖ 规范值，字段间 `0x00`。
    fn ent_id(
        &self,
        label: &str,
        entity_type: EntityType,
        canon_v: u32,
        value: &str,
    ) -> Result<String, IdError> {
        // 类型代码是 `EntityType` 的序列化文本（ontology.md 2.2 的类型代码）；它只由程序内的枚举产生，不会失败。
        let type_code = enum_text(&entity_type).unwrap_or_default();
        let canon_v = canon_v.to_string();
        let id = self.labelled(
            label,
            &[type_code.as_bytes(), canon_v.as_bytes(), value.as_bytes()],
        )?;
        Ok(format!("ent_{}", &hex_encode(&id)[..32]))
    }

    fn mac(&self) -> Hmac<Sha256> {
        // HMAC 接受任意长度的密钥，不会失败。
        Hmac::<Sha256>::new_from_slice(&*self.key).expect("HMAC 接受任意长度的密钥")
    }
}

impl fmt::Debug for HmacIds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HmacIds(<redacted>)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infra::crypto::keystore::derive::hex_encode;

    #[test]
    fn arc_009_uuid_v7_has_version_variant_and_lowercase_form() {
        let id = uuid_v7().expect("生成 ID");
        assert_eq!(id.len(), 36);
        assert!(is_uuid_v7(&id), "{id}");
        assert_eq!(id, id.to_lowercase());
        assert_eq!(&id[14..15], "7");
    }

    #[test]
    fn arc_009_uuid_v7_sorts_by_timestamp_and_is_unique() {
        let a = uuid_v7_at(1_764_000_000_000).expect("a");
        let b = uuid_v7_at(1_764_000_000_001).expect("b");
        assert!(a < b, "{a} < {b}");
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..1000 {
            assert!(seen.insert(uuid_v7_at(1_764_000_000_000).expect("id")));
        }
        let ms = 1_764_000_000_000u64;
        let id = uuid_v7_at(ms).expect("id");
        assert_eq!(
            format!("{}{}", &id[0..8], &id[9..13]),
            format!("{ms:012x}"),
            "前 48 位是毫秒时间戳"
        );
    }

    #[test]
    fn arc_009_is_uuid_v7_rejects_other_forms() {
        let id = uuid_v7().expect("生成 ID");
        assert!(!is_uuid_v7(&id.to_uppercase()));
        assert!(!is_uuid_v7(&id.replace('-', "")));
        assert!(!is_uuid_v7("00000000-0000-4000-8000-000000000000"));
        assert!(!is_uuid_v7("not-a-uuid"));
    }

    // ---- 确定性 ID（HmacIds）：期望值由独立的 Python 实现（hmac + hashlib）算出，密钥为字节 0..31 ----

    fn ids_with(key: [u8; 32]) -> HmacIds {
        HmacIds::new(Secret32::new(key))
    }

    fn test_key() -> [u8; 32] {
        let mut key = [0u8; 32];
        for (index, byte) in key.iter_mut().enumerate() {
            *byte = u8::try_from(index).expect("0..32 放得进一个字节");
        }
        key
    }

    fn sha256_of(data: &[u8]) -> [u8; 32] {
        use sha2::Digest;
        Sha256::digest(data).into()
    }

    #[test]
    fn ing_003_arc_009_object_id_matches_the_independent_known_answer() {
        let ids = ids_with(test_key());
        // sha256("hello") = 2cf24dba…9824；对象 ID = HMAC-SHA256(密钥, 这 32 个字节)
        let hello = sha256_of(b"hello");
        assert_eq!(
            hex_encode(&hello),
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
        assert_eq!(
            hex_encode(&ids.object_id(&hello).0),
            "0db811f3955aa6e9f819c62af14afaa68f4efe3321f50f84ffc40c992f1ae836"
        );
        // 空内容也有确定的对象 ID
        let empty = sha256_of(b"");
        assert_eq!(
            hex_encode(&ids.object_id(&empty).0),
            "d43ab268ace84897c7c38db898ceba8460c30c061f52a2ea4c514367ed85f6fa"
        );
        // 不同的项目 ID 密钥得到不同的对象 ID
        let other = ids_with([0x42; 32]);
        assert_eq!(
            hex_encode(&other.object_id(&hello).0),
            "d11e1d0518c00bb2364abd5fb3101d15dc195e3f1acfde0c9dcb19c86051230b"
        );
    }

    #[test]
    fn ing_003_arc_009_labelled_ids_match_the_independent_known_answers() {
        let ids = ids_with(test_key());
        let batch: &[u8] = b"0190aaaa-0000-7000-8000-0000000000b1";
        let path: &[u8] = br"C:\data\report 2026.xlsx";
        let hex = |id: [u8; 32]| hex_encode(&id);
        assert_eq!(
            hex(ids.labelled("prov", &[batch, path]).expect("prov")),
            "2d792ee73d10e5335601d71f74ca3c8b3f53e5ceb417aafa4ff9c3271235b95d"
        );
        assert_eq!(
            hex(ids
                .labelled("note", &[b"0190aaaa-0000-7000-8000-0000000000e1"])
                .expect("note")),
            "ca36a167e16d60b466f56df8afe2aaa480e99b97eff366658bf765a1cfef2409"
        );
        assert_eq!(
            hex(ids
                .labelled("req", &[br#"{"roots":["D:/data"],"recursive":true}"#])
                .expect("req")),
            "3eebf5ce9f1c9c4d06ca53c441dce6716aa1e0a88a0195647a76afc4e5ed4d3b"
        );
        // 路径是任意字节：不是 UTF-8 也照常计算
        assert_eq!(
            hex(ids
                .labelled("prov", &[batch, b"\xff\xfe/x"])
                .expect("non-utf8")),
            "94c76da5fc92a29ba73c0f334a93b8ace1b4d58b11e2d177b2dc56a58aa8a678"
        );
        // 密钥不同，同一输入的出处 ID 也不同
        assert_eq!(
            hex(ids_with([0x42; 32])
                .labelled("prov", &[batch, path])
                .expect("prov")),
            "f9033a112051330226867f25ad9f6b484b3ca61f46a1025d649ddeeb4df94fcd"
        );
    }

    #[test]
    fn ing_003_arc_009_different_splits_give_different_ids() {
        let ids = ids_with(test_key());
        let ab_c = ids.labelled("prov", &[b"ab", b"c"]).expect("ab|c");
        let a_bc = ids.labelled("prov", &[b"a", b"bc"]).expect("a|bc");
        let abc = ids.labelled("prov", &[b"abc"]).expect("abc");
        assert_eq!(
            hex_encode(&ab_c),
            "bb06600b56834c49c2049c0b3b2b32b42628a13963d1b78a90a08896bffbb9eb"
        );
        assert_eq!(
            hex_encode(&a_bc),
            "1bc9c7e0b1a743b4824a67e865a3b7bbe9140337ca77b0b85ed553841b6f5a66"
        );
        assert_eq!(
            hex_encode(&abc),
            "fc3030736cc3dc31da6e2aa96976a2b6f218d25a1097c80f47e01d4b9b91ed94"
        );
        assert!(
            ab_c != a_bc && ab_c != abc && a_bc != abc,
            "切分不同，ID 不同"
        );
        // 没有部分、与一个空部分也不同
        let none = ids.labelled("prov", &[]).expect("无部分");
        let one_empty = ids.labelled("prov", &[b""]).expect("一个空部分");
        assert_eq!(
            hex_encode(&none),
            "7d1ad6d3fa88b1b5b2a837b05ff54fc7e02aa60173b2b56ea1e5b4b04524ada6"
        );
        assert_eq!(
            hex_encode(&one_empty),
            "8c38adba593f0bab9f2ece5d6b4d8a2008433b4675f22b2ab2cbc0927d1eba5e"
        );
        // 标签不同，ID 不同
        assert_ne!(
            ids.labelled("prov", &[b"x"]).expect("prov"),
            ids.labelled("note", &[b"x"]).expect("note")
        );
    }

    #[test]
    fn ing_003_arc_009_labelled_rejects_nul_in_the_label_or_any_part() {
        let ids = ids_with(test_key());
        // 若不拒绝，["aNULb"] 与 ["a", "b"] 会得到同一个输入串
        assert_eq!(
            ids.labelled("prov", &[b"a\0b"]),
            Err(IdError::NulInPart),
            "部分含 0x00"
        );
        assert_eq!(
            ids.labelled("prov", &[b"a", b"\0"]),
            Err(IdError::NulInPart)
        );
        assert_eq!(ids.labelled("pr\0ov", &[b"a"]), Err(IdError::NulInPart));
        assert_eq!(ids.labelled("prov\0", &[]), Err(IdError::NulInPart));
        // 错误信息不含被拒绝的输入，只有固定文字
        assert_eq!(
            IdError::NulInPart.to_string(),
            "确定性 ID 的输入含 0x00，已拒绝"
        );
    }

    // REQ: ERS-003（实体 ID 由类型、canon_v、规范值与项目 ID 密钥决定，ADR-0039 D95 第 2 点）
    #[test]
    fn ers_003_entity_id_distinguishes_type_canon_v_and_key() {
        use clairmap_contracts::ontology::EntityType;

        let ids = ids_with(test_key());
        let id = ids
            .entity_id(EntityType::Ip, 1, "192.0.2.1")
            .expect("实体 ID");
        assert!(id.starts_with("ent_"), "{id}");
        assert_eq!(id.len(), 36, "ent_ 加 32 位十六进制：{id}");
        assert!(
            id[4..]
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "{id}"
        );
        // 同样的输入得到同样的 ID（两端一致）。
        assert_eq!(
            ids.entity_id(EntityType::Ip, 1, "192.0.2.1"),
            Ok(id.clone())
        );
        // 不同类型、同一规范值：不同的 ID。
        let other_type = ids
            .entity_id(EntityType::Domain, 1, "192.0.2.1")
            .expect("实体 ID");
        assert_ne!(other_type, id);
        // 不同 canon_v、同一规范值：不同的 ID（升 canon_v 必须换 ID，ERS-010）。
        let other_canon = ids
            .entity_id(EntityType::Ip, 2, "192.0.2.1")
            .expect("实体 ID");
        assert_ne!(other_canon, id);
        // 不同规范值：不同的 ID。
        let other_value = ids
            .entity_id(EntityType::Ip, 1, "192.0.2.2")
            .expect("实体 ID");
        assert_ne!(other_value, id);
        // 不同项目 ID 密钥：不同的 ID。
        let other_key = ids_with([0x42; 32])
            .entity_id(EntityType::Ip, 1, "192.0.2.1")
            .expect("实体 ID");
        assert_ne!(other_key, id);
        // 标签不同（entity 与 soft）、同一类型与锚点：不同的 ID。
        let soft = ids
            .anchored_soft_id(EntityType::MobileApp, 1, "wx0000000000000000")
            .expect("锚定软实体 ID");
        assert!(soft.starts_with("ent_") && soft.len() == 36, "{soft}");
        assert_ne!(
            soft,
            ids.entity_id(EntityType::MobileApp, 1, "wx0000000000000000")
                .expect("实体 ID")
        );
        // 切分不同（类型与规范值的边界挪动）也得到不同的 ID：字段以 0x00 分隔，含 0x00 的输入被拒绝。
        assert_eq!(
            ids.entity_id(EntityType::Ip, 1, "192.0.2.1\0x"),
            Err(IdError::NulInPart)
        );
        assert_eq!(
            ids.entity_id(EntityType::Ip, 1, "\0"),
            Err(IdError::NulInPart)
        );
        assert_eq!(
            ids.anchored_soft_id(EntityType::MobileApp, 1, "a\0b"),
            Err(IdError::NulInPart)
        );
        // 公式：`ent_` + hex(HMAC(密钥, "entity" ‖ 类型 ‖ canon_v ‖ 规范值))[0..32]，字段间 0x00。
        assert_eq!(
            hex_encode(
                &ids.labelled("entity", &[b"ip", b"1", b"192.0.2.1"])
                    .expect("带标签的 ID")
            )[..32],
            id[4..]
        );
        // 标签不同（出处用的 prov），ID 不同。
        assert_ne!(
            hex_encode(
                &ids.labelled("prov", &[b"ip", b"1", b"192.0.2.1"])
                    .expect("带标签的 ID")
            )[..32],
            id[4..]
        );
    }

    /// 黄金样例的一行：`{"type","canon_v","canonical","entity_id"}`。
    #[derive(serde::Deserialize)]
    struct GoldenLine {
        #[serde(rename = "type")]
        entity_type: EntityType,
        canon_v: u32,
        canonical: String,
        entity_id: String,
    }

    fn golden(text: &str) -> Vec<GoldenLine> {
        text.lines()
            .enumerate()
            .filter(|(_, line)| !line.trim().is_empty())
            .map(|(index, line)| {
                serde_json::from_str::<GoldenLine>(line)
                    .unwrap_or_else(|error| panic!("黄金样例第 {} 行格式不对：{error}", index + 1))
            })
            .collect()
    }

    /// 实体 ID 的黄金样例（`infra/golden/entity-id-v1.jsonl`，固定测试密钥 32 个 `0x42`）：逐行与公式比对。
    ///
    /// 期望值由独立的 Python 实现（`hmac` + `hashlib`）算出：HMAC-SHA256(密钥, "entity" ‖ 类型 ‖ canon_v ‖ 规范值)，
    /// 字段间 `0x00`。覆盖面：M1 的全部确定性类型、作用域前缀（`?doc:<文档 ID>#`）的值、非 ASCII 的值。
    /// 升了 `CANON_VERSION` 必须新增对应版本的黄金文件（文件不存在时本测试失败）。
    // REQ: ERS-003
    #[test]
    fn ers_003_entity_id_golden_v1() {
        use clairmap_contracts::ontology::{CANON_VERSION, IdScheme, OntologyPhase};

        assert_eq!(
            CANON_VERSION, 1,
            "升了 canon_v：新增 infra/golden/entity-id-v<新版本>.jsonl 并把本测试指向它"
        );
        let ids = ids_with([0x42; 32]);
        let lines = golden(include_str!("golden/entity-id-v1.jsonl"));
        assert!(lines.len() >= 40, "样例行数：{}", lines.len());
        let mut types = std::collections::BTreeSet::new();
        let (mut scoped, mut non_ascii) = (0_usize, 0_usize);
        for (index, line) in lines.iter().enumerate() {
            assert_eq!(line.canon_v, CANON_VERSION, "第 {} 行的 canon_v", index + 1);
            assert_eq!(
                ids.entity_id(line.entity_type, line.canon_v, &line.canonical)
                    .ok(),
                Some(line.entity_id.clone()),
                "第 {} 行与公式不符",
                index + 1
            );
            assert!(
                line.entity_id.starts_with("ent_") && line.entity_id.len() == 36,
                "第 {} 行的 ID 形状",
                index + 1
            );
            types.insert(line.entity_type);
            scoped += usize::from(line.canonical.starts_with("?doc:"));
            non_ascii += usize::from(!line.canonical.is_ascii());
        }
        for entity_type in EntityType::ALL {
            if entity_type.phase() == OntologyPhase::M1
                && entity_type.id_scheme() == IdScheme::Deterministic
            {
                assert!(
                    types.contains(&entity_type),
                    "M1 的确定性类型没有黄金样例：{}",
                    entity_type.name_zh()
                );
            }
        }
        assert!(scoped >= 3, "带作用域前缀的样例：{scoped}");
        assert!(non_ascii >= 3, "非 ASCII 的样例：{non_ascii}");
        // 文件之外的一条独立已知答案（同一公式手算）。
        assert_eq!(
            ids.entity_id(EntityType::Ip, 1, "192.0.2.1")
                .expect("实体 ID"),
            "ent_047733ccbcaaede5b6c61025ded183f8"
        );
    }

    /// 锚定软实体 ID 的黄金样例（`infra/golden/anchored-soft-id-v1.jsonl`，同一把测试密钥）：逐行与公式比对；
    /// 类型都是可锚定的；同一三元组下 `soft` 标签与 `entity` 标签得到不同的 ID。
    // REQ: ERS-003
    #[test]
    fn ers_003_anchored_soft_id_golden_v1() {
        use clairmap_contracts::ontology::CANON_VERSION;

        let ids = ids_with([0x42; 32]);
        let lines = golden(include_str!("golden/anchored-soft-id-v1.jsonl"));
        assert!(lines.len() >= 5, "至少 5 行：{}", lines.len());
        for (index, line) in lines.iter().enumerate() {
            assert_eq!(line.canon_v, CANON_VERSION, "第 {} 行的 canon_v", index + 1);
            assert!(
                line.entity_type.anchorable(),
                "第 {} 行的类型不可锚定",
                index + 1
            );
            assert_eq!(
                ids.anchored_soft_id(line.entity_type, line.canon_v, &line.canonical)
                    .ok(),
                Some(line.entity_id.clone()),
                "第 {} 行与公式不符",
                index + 1
            );
            assert_ne!(
                ids.entity_id(line.entity_type, line.canon_v, &line.canonical)
                    .ok(),
                Some(line.entity_id.clone()),
                "第 {} 行：标签不同，ID 不同",
                index + 1
            );
        }
    }

    #[test]
    fn ing_003_arc_009_hmac_ids_never_print_the_key() {
        let ids = ids_with([0xA5u8; 32]);
        let shown = format!("{ids:?}");
        assert_eq!(shown, "HmacIds(<redacted>)");
    }
}
