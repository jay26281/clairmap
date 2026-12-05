//! 检查点签名（LOG-002；ADR-0028 第 7 条、ADR-0033 第 4 节，docs/specs/log-events.md 第 4.5 节）。
//!
//! 检查点是一条 `action = checkpoint` 的普通事件，经唯一写入口追加，`detail = {upto_seq, key_id, signature}`：
//!
//! - `upto_seq`：所覆盖的最后一条事件的序号，**恒等于检查点自己的序号减一**；
//! - `key_id`：设备 Ed25519 签名公钥的完整指纹，即 SHA-256(公钥) 的 **64 个小写十六进制字符**（`client.json` 的
//!   `fingerprint`）。不是对称密钥 ID 的 16 位写法；它写进审计链后不能再改；
//! - `signature`：对 [`checkpoint_message`] 的 Ed25519 签名，标准 base64（带填充，88 个字符）。
//!
//! 签名消息带域前缀与链的作用域，使同一个签名不能被挪到另一条链或另一个用途上。
//!
//! # 何时写
//!
//! 一条链自上一个有效检查点（结果为 `success` 的检查点事件）以来累计满 [`CHECKPOINT_INTERVAL`] 条事件，就在下一次写命令
//! 收尾时补一个（[`checkpoint_if_due`]）：项目链在可写的项目会话结束时检查，全局链在命令层对每个非只读命令执行完之后检查。
//! 写入失败不影响已经完成的操作，下一次写命令会再试。两个进程恰好同时补同一条链时可能各写一个，多出的那个照样有效。
//!
//! # 签名能力
//!
//! 私钥不出 `keystore` 模块：本模块与带着签名能力的项目会话只拿到 [`CheckpointSigner`]，它只能取公钥指纹、
//! **对检查点消息**签名——消息由实现方按 [`checkpoint_message`] 拼出（带 [`CHECKPOINT_DOMAIN`] 前缀），调用方只给作用域、
//! 序号与哈希，拿不到“对任意字节签名”的能力。设备签名密钥以后还要用于操作日志与同步投递（M4），能区分用途不必全靠
//! 那些格式自觉带上不同的域前缀。

use base64::prelude::{BASE64_STANDARD, Engine as _};
use clairmap_contracts::audit::{AuditAction, Via};

use super::store;
use crate::infra::crypto::keystore::ClientIdentity;
use crate::infra::db::{AuditDetail, Db, DbError, OpSpec, SqlError};

/// 签名域前缀。
pub(crate) const CHECKPOINT_DOMAIN: &str = "clairmap/v1/audit-checkpoint";

/// 一条链自上一个有效检查点以来累计满这么多条事件，就在下一次写命令收尾时补一个检查点。
pub(crate) const CHECKPOINT_INTERVAL: u64 = 1000;

/// `key_id` 的长度：SHA-256 的 64 个小写十六进制字符。
pub(crate) const KEY_ID_LEN: usize = 64;

/// 检查点的签名能力：取签名公钥的指纹、对一个检查点签名。实现者持有私钥，调用方拿不到私钥本身，
/// 也不能让它对任意字节签名（只给作用域、序号与哈希，消息由实现方拼出）。
pub(crate) trait CheckpointSigner: Send + Sync {
    /// 签名公钥的完整指纹：SHA-256(公钥) 的 64 个小写十六进制字符，即检查点的 `key_id`。
    fn key_id(&self) -> &str;

    /// 对 `scope` 链上覆盖到 `upto_seq`（该处事件的哈希是 `hash_at_upto`）的检查点签名：
    /// 签的是 [`checkpoint_message`]（Ed25519，确定性签名）。
    fn sign_checkpoint(&self, scope: &str, upto_seq: u64, hash_at_upto: &str) -> [u8; 64];
}

/// 设备身份就是检查点的签名者：私钥留在 `keystore` 里，这里只转交“取指纹”与“对检查点消息签名”两个动作。
impl CheckpointSigner for ClientIdentity {
    fn key_id(&self) -> &str {
        self.fingerprint()
    }

    fn sign_checkpoint(&self, scope: &str, upto_seq: u64, hash_at_upto: &str) -> [u8; 64] {
        ClientIdentity::sign(self, &checkpoint_message(scope, upto_seq, hash_at_upto))
    }
}

/// 文本是否是完整的公钥指纹：恰好 64 个小写十六进制字符。
pub(crate) fn is_key_id(text: &str) -> bool {
    text.len() == KEY_ID_LEN && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// 检查点签名的消息（字节串，log-events.md 第 4.5 节）：
/// `CHECKPOINT_DOMAIN ‖ 0x00 ‖ scope ‖ 0x00 ‖ upto_seq（十进制文本）‖ 0x00 ‖ upto_seq 处事件的 hash（64 个 ASCII 字符）`。
///
/// `scope` 是 [`Db::scope`]：`global` 或 `project:<项目 ID>`。`upto_seq` 为 0 时 hash 是创世值（64 个 `0`）。
pub(crate) fn checkpoint_message(scope: &str, upto_seq: u64, hash_at_upto: &str) -> Vec<u8> {
    let mut message = Vec::new();
    message.extend_from_slice(CHECKPOINT_DOMAIN.as_bytes());
    message.push(0);
    message.extend_from_slice(scope.as_bytes());
    message.push(0);
    message.extend_from_slice(upto_seq.to_string().as_bytes());
    message.push(0);
    message.extend_from_slice(hash_at_upto.as_bytes());
    message
}

/// 检查点事件的 `detail`。`key_id` 以哈希的规则校验（小写十六进制）。
pub(crate) fn checkpoint_detail(
    upto_seq: u64,
    key_id: &str,
    signature_base64: &str,
) -> AuditDetail {
    AuditDetail::new()
        .count("upto_seq", upto_seq)
        .hash("key_id", key_id)
        .base64("signature", signature_base64)
}

#[cfg(test)]
std::thread_local! {
    /// 测试里调小的阈值（只对当前线程生效）。
    static INTERVAL_FOR_TESTS: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
    /// 测试：让当前线程下一次补检查点失败。
    static FAIL_NEXT_FOR_TESTS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// 当前生效的阈值：缺省 [`CHECKPOINT_INTERVAL`]，测试里可以调小（[`set_interval_for_tests`]）。
pub(crate) fn checkpoint_interval() -> u64 {
    #[cfg(test)]
    if let Some(interval) = INTERVAL_FOR_TESTS.with(std::cell::Cell::get) {
        return interval;
    }
    CHECKPOINT_INTERVAL
}

/// 测试：把当前线程的阈值调成 `interval`，返回的守卫离开作用域时恢复。
#[cfg(test)]
pub(crate) fn set_interval_for_tests(interval: u64) -> IntervalGuard {
    let previous = INTERVAL_FOR_TESTS.with(|cell| cell.replace(Some(interval)));
    IntervalGuard(previous)
}

/// [`set_interval_for_tests`] 的守卫。
#[cfg(test)]
pub(crate) struct IntervalGuard(Option<u64>);

#[cfg(test)]
impl Drop for IntervalGuard {
    fn drop(&mut self) {
        let previous = self.0;
        INTERVAL_FOR_TESTS.with(|cell| cell.set(previous));
    }
}

/// 测试：让当前线程下一次 [`checkpoint_if_due`] 在写入之前失败（模拟数据库忙、磁盘故障），只生效一次。
#[cfg(test)]
pub(crate) fn fail_next_checkpoint_for_tests() {
    FAIL_NEXT_FOR_TESTS.with(|flag| flag.set(true));
}

/// 链满了阈值就补一个检查点：自上一个有效检查点以来的事件数不少于 [`checkpoint_interval`] 时写一个，否则什么也不做。
///
/// 返回 `Some(upto_seq)` 表示写了一个检查点。调用方（写命令的收尾）忽略错误：写检查点失败不影响已经完成的操作，
/// 下一次写命令会再试。
pub(crate) fn checkpoint_if_due(
    db: &Db,
    signer: &dyn CheckpointSigner,
    via: Via,
) -> Result<Option<u64>, DbError> {
    #[cfg(test)]
    if FAIL_NEXT_FOR_TESTS.with(std::cell::Cell::take) {
        return Err(DbError::InvalidOptions("测试注入的检查点故障"));
    }
    let interval = checkpoint_interval().max(1);
    let pending = db.read(store::events_since_checkpoint)?;
    if pending < interval {
        return Ok(None);
    }
    write_checkpoint(db, signer, via).map(Some)
}

/// 无条件写一个检查点，返回它覆盖到的序号（`upto_seq`）。
///
/// 在同一个写事务里读链头、拼消息、签名：`Db::write` 以 `BEGIN IMMEDIATE` 开始，读到的链头就是审计实现随后追加检查点时
/// 接上的那个，所以 `upto_seq` 恒等于检查点自己的序号减一。`key_id` 不是完整指纹时什么也不写。
pub(crate) fn write_checkpoint(
    db: &Db,
    signer: &dyn CheckpointSigner,
    via: Via,
) -> Result<u64, DbError> {
    let key_id = signer.key_id();
    if !is_key_id(key_id) {
        return Err(DbError::InvalidOptions(
            "检查点的 key_id 必须是签名公钥的完整指纹（64 个小写十六进制字符）",
        ));
    }
    let scope = db.scope();
    let upto = db.write(OpSpec::new(AuditAction::Checkpoint, via), |tx| {
        let head = store::read_head_in_tx(tx)?;
        let signature =
            BASE64_STANDARD.encode(signer.sign_checkpoint(&scope, head.last_seq, &head.last_hash));
        tx.set_detail(checkpoint_detail(head.last_seq, key_id, &signature));
        Ok::<u64, SqlError>(head.last_seq)
    })?;
    Ok(upto)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infra::crypto::keystore::verify_signature;

    /// RFC 8032 第 7.1 节测试 1 的私钥种子与公钥。
    const RFC8032_SEED: &str = "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60";
    const RFC8032_PUBLIC: &str = "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a";

    fn bytes32(hex: &str) -> [u8; 32] {
        let mut out = [0u8; 32];
        for (i, chunk) in hex.as_bytes().chunks(2).enumerate() {
            out[i] = u8::from_str_radix(std::str::from_utf8(chunk).unwrap(), 16).unwrap();
        }
        out
    }

    fn rfc8032_identity() -> ClientIdentity {
        ClientIdentity::from_seeds_for_tests(
            "0190aaaa-0000-7000-8000-0000000000c1",
            &bytes32(RFC8032_SEED),
            &[0x22; 32],
        )
    }

    #[test]
    fn log_002_checkpoint_message_layout_is_fixed() {
        let hash = "ab".repeat(32);
        let message = checkpoint_message("project:p1", 1000, &hash);
        let expected = format!("clairmap/v1/audit-checkpoint\u{0}project:p1\u{0}1000\u{0}{hash}");
        assert_eq!(message, expected.as_bytes());
    }

    #[test]
    fn log_002_checkpoint_message_binds_scope_and_sequence() {
        let hash = "cd".repeat(32);
        let base = checkpoint_message("global", 5, &hash);
        assert_ne!(
            base,
            checkpoint_message("project:p1", 5, &hash),
            "作用域不同"
        );
        assert_ne!(base, checkpoint_message("global", 6, &hash), "序号不同");
        assert_ne!(
            base,
            checkpoint_message("global", 5, &"ef".repeat(32)),
            "哈希不同"
        );
        // 分隔符不会被序号数字“吃掉”：global + 15 与 global1 + 5 不同
        assert_ne!(
            checkpoint_message("global", 15, &hash),
            checkpoint_message("global1", 5, &hash)
        );
    }

    #[test]
    fn log_002_checkpoint_detail_has_exactly_the_three_fields() {
        let key_id = "21fe31dfa154a261626bf854046fd2271b7bed4b6abe45aa58877ef47f9721b9";
        let detail = checkpoint_detail(1000, key_id, "q83vEjRWeJA+/w==")
            .into_value()
            .unwrap()
            .unwrap();
        let object = detail.as_object().unwrap();
        assert_eq!(object.len(), 3);
        assert_eq!(object["upto_seq"], 1000);
        assert_eq!(object["key_id"], key_id);
        assert_eq!(object["signature"], "q83vEjRWeJA+/w==");
        // key_id 按哈希的字符集校验：大写、名称一类的文本进不来
        assert!(
            checkpoint_detail(1, &key_id.to_uppercase(), "AA==")
                .into_value()
                .is_err()
        );
    }

    #[test]
    fn log_002_key_id_is_the_full_64_hex_fingerprint_not_the_16_hex_key_id() {
        assert!(is_key_id(&"a".repeat(64)));
        assert!(!is_key_id(&"a".repeat(16)), "16 位是对称密钥 ID 的写法");
        assert!(!is_key_id(&"A".repeat(64)), "只认小写");
        assert!(!is_key_id(&"g".repeat(64)));
        assert!(!is_key_id(&"a".repeat(65)));
    }

    /// 固定向量：RFC 8032 测试 1 的密钥。公钥与它的 SHA-256 指纹、对一段固定检查点消息的签名都由独立实现算出——
    /// 指纹用 Python 的 hashlib，签名用按 RFC 8032 第 5.1 节写的独立 Python 实现（产品改名时重算，同一实现先复现了旧向量）。格式一旦发布就不能变。
    #[test]
    fn log_002_checkpoint_signature_matches_the_fixed_vector() {
        let identity = rfc8032_identity();
        assert_eq!(identity.signing_public_key(), bytes32(RFC8032_PUBLIC));
        assert_eq!(
            CheckpointSigner::key_id(&identity),
            "21fe31dfa154a261626bf854046fd2271b7bed4b6abe45aa58877ef47f9721b9"
        );

        let message = checkpoint_message(
            "project:0190aaaa-0000-7000-8000-0000000000b1",
            1000,
            &"ab".repeat(32),
        );
        let signature = identity.sign_checkpoint(
            "project:0190aaaa-0000-7000-8000-0000000000b1",
            1000,
            &"ab".repeat(32),
        );
        assert_eq!(signature, identity.sign(&message), "签的正是检查点消息");
        assert_eq!(
            BASE64_STANDARD.encode(signature),
            "Umm1YjTyyUPERucBlx3EAECb65bgpfiz2zL0RjLRKmkssRn53AtycGTKxQmPs5v18qVWP1/VX2q5MZV3xGziCQ=="
        );
        assert!(verify_signature(
            &bytes32(RFC8032_PUBLIC),
            &message,
            &signature
        ));

        // 改消息的任何一部分、换公钥，严格验证都不通过
        let other = checkpoint_message(
            "project:0190aaaa-0000-7000-8000-0000000000b1",
            1001,
            &"ab".repeat(32),
        );
        assert!(!verify_signature(
            &bytes32(RFC8032_PUBLIC),
            &other,
            &signature
        ));
        let mut flipped = signature;
        flipped[10] ^= 1;
        assert!(!verify_signature(
            &bytes32(RFC8032_PUBLIC),
            &message,
            &flipped
        ));
        let stranger = ClientIdentity::from_seeds_for_tests(
            "0190aaaa-0000-7000-8000-0000000000c2",
            &[0x33; 32],
            &[0x44; 32],
        );
        assert!(!verify_signature(
            &stranger.signing_public_key(),
            &message,
            &signature
        ));
    }

    /// RFC 8032 测试 1 本身（空消息）：签名原语与标准一致。
    #[test]
    fn log_002_device_signatures_match_rfc_8032_test_1() {
        let identity = rfc8032_identity();
        let signature = identity.sign(b"");
        let expected = "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b";
        let hex: String = signature.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, expected);
    }

    #[test]
    fn log_002_interval_defaults_to_1000_and_tests_can_lower_it_per_thread() {
        assert_eq!(checkpoint_interval(), CHECKPOINT_INTERVAL);
        assert_eq!(CHECKPOINT_INTERVAL, 1000);
        {
            let _guard = set_interval_for_tests(3);
            assert_eq!(checkpoint_interval(), 3);
            let other = std::thread::spawn(checkpoint_interval).join().unwrap();
            assert_eq!(other, 1000, "只对当前线程生效");
        }
        assert_eq!(checkpoint_interval(), 1000, "守卫离开作用域后恢复");
    }
}
