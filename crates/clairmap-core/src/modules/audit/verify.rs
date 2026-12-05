//! 审计链校验（LOG-002）：从头重算哈希链并逐条比对，再逐个核对检查点签名，报告第一处断点。
//!
//! 校验只读，在读连接的同一个快照里完成，不记任何事件。
//!
//! - [`verify_chain`]：只校验哈希链（序号、`prev_hash`、哈希、链头），测试与运行时的一致性检查用它；
//! - [`verify_signed`]：`clairmap log verify` 用它。先按哈希链的规则校验整条链；链完整时再逐个核对结果为 `success` 的
//!   检查点：`detail` 的形状、`upto_seq` 等于自己的序号减一、`key_id` 等于本机设备指纹、签名对消息严格有效。
//!   链断了就报链的断点（检查点的问题不再报）；链完整时报第一个有问题的检查点。
//!
//! 能发现的篡改：改任一字段（哈希不符）、删中间一条（序号不连续）、插入（序号或 prev_hash 对不上）、
//! 只删尾部（链头与最后一条不一致）；持有密钥者整体重写并重算全部哈希、同时改链头时，被已有检查点覆盖的部分由签名发现。
//! 发现不了的：最后一个检查点之后的部分被整体重写，以及连同检查点一起删除或重写（持有主密钥就拿得到设备私钥，
//! log-events.md 第 4.7 节）。结果为 `failure` 的检查点事件是一次失败的写检查点尝试，不是检查点，不核对签名。

use base64::prelude::{BASE64_STANDARD, Engine as _};
use serde_json::Value;

use super::checkpoint::{checkpoint_message, is_key_id};
use super::event::{EventFields, GENESIS_HASH};
use super::store;
use crate::infra::crypto::keystore::verify_signature;
use crate::infra::db::{Db, DbError, Query, SqlError};

/// 断点的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BreakReason {
    /// 序号不连续：有事件被删除或插入。`seq` 是应该出现而没出现的序号。
    SeqGap,
    /// `prev_hash` 与上一条事件的 `hash` 不一致。
    PrevHashMismatch,
    /// `hash` 与按内容重算的结果不一致：内容被改动。
    HashMismatch,
    /// 这一行无法还原为事件（列类型不对、`detail` 不是合法 JSON、含浮点数等）。
    MalformedRow,
    /// 链头与最后一条事件不一致：尾部被截断，或链头被改动。`seq` 是第一个缺失的序号。
    HeadMismatch,
    /// 链头里记录的最后检查点序号与事件不一致。
    CheckpointMismatch,
    /// 检查点的 `detail` 不合规（字段缺失或多余、类型不对、`key_id` 不是完整指纹、签名不是 64 字节的 base64）。
    CheckpointMalformed,
    /// 检查点的覆盖范围不对：`upto_seq` 不等于检查点自己的序号减一。
    CheckpointRange,
    /// 签名密钥不是本机设备：`key_id` 不等于本机设备签名公钥的指纹。
    CheckpointForeignKey,
    /// 签名无效（严格验证不通过）。
    CheckpointBadSignature,
}

/// 第一处断点。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ChainBreak {
    pub(crate) seq: u64,
    pub(crate) reason: BreakReason,
}

/// 校验结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ChainVerdict {
    /// 链完整：事件条数与最后一条的哈希。
    Intact { events: u64, head_hash: String },
    /// 有断点。
    Broken(ChainBreak),
}

/// 核对检查点签名用的本机设备公钥。
#[derive(Debug, Clone, Copy)]
pub(crate) struct DeviceKey<'a> {
    /// 签名公钥的完整指纹（64 个小写十六进制字符）：检查点的 `key_id` 必须等于它。
    pub(crate) key_id: &'a str,
    /// Ed25519 签名公钥。
    pub(crate) public_key: &'a [u8; 32],
}

/// [`verify_signed`] 的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SignedVerdict {
    /// 链上的事件数（读到的行数，含断点之后的）。
    pub(crate) events: u64,
    /// 结果为 `success` 的检查点事件个数。
    pub(crate) checkpoints: u64,
    /// 最后一个检查点之后的事件数；没有检查点时等于事件数。
    pub(crate) events_after_checkpoint: u64,
    /// 第一处断点；`None` 表示完整。
    pub(crate) first_break: Option<ChainBreak>,
}

/// 校验 `db` 自己的审计链（全局库校验全局链，项目库校验该项目的链），只看哈希链。
// 只有测试使用（运行时的一致性检查、篡改定位测试）；`log verify` 用 `verify_signed`
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn verify_chain(db: &Db) -> Result<ChainVerdict, DbError> {
    db.read(verify_in)
}

fn verify_in(view: &Query<'_>) -> Result<ChainVerdict, SqlError> {
    let walk = walk(view, None)?;
    Ok(match walk.chain_break {
        Some(found) => ChainVerdict::Broken(found),
        None => ChainVerdict::Intact {
            events: walk.verified,
            head_hash: walk.head_hash,
        },
    })
}

/// 校验一条链的哈希与检查点签名（`log verify`）。`scope` 是这条链的作用域文本（`global` 或 `project:<项目 ID>`），
/// 签名消息里的作用域就是它。在调用方给的只读快照里执行。
pub(crate) fn verify_signed(
    view: &Query<'_>,
    scope: &str,
    device: &DeviceKey<'_>,
) -> Result<SignedVerdict, SqlError> {
    let walk = walk(view, Some((scope, device)))?;
    Ok(SignedVerdict {
        events: walk.rows,
        checkpoints: walk.checkpoints,
        events_after_checkpoint: walk.after_checkpoint,
        first_break: walk.chain_break.or(walk.checkpoint_break),
    })
}

/// 一次遍历的结果。
struct Walk {
    /// 读到的行数。
    rows: u64,
    /// 哈希链校验通过的事件数（链完整时等于行数）。
    verified: u64,
    /// 最后一条校验通过的事件的哈希。
    head_hash: String,
    /// 哈希链的第一处断点（含链头检查）。
    chain_break: Option<ChainBreak>,
    /// 第一个有问题的检查点（只在给了设备公钥时检查）。
    checkpoint_break: Option<ChainBreak>,
    /// 结果为 `success` 的检查点事件个数。
    checkpoints: u64,
    /// 最后一个检查点之后的行数。
    after_checkpoint: u64,
}

fn walk(view: &Query<'_>, signed: Option<(&str, &DeviceKey<'_>)>) -> Result<Walk, SqlError> {
    let mut expected_seq: u64 = 1;
    let mut previous_hash = GENESIS_HASH.to_string();
    let mut last_checkpoint: u64 = 0;
    let mut chain_break: Option<ChainBreak> = None;
    let mut checkpoint_break: Option<ChainBreak> = None;
    let mut rows: u64 = 0;
    let mut checkpoints: u64 = 0;
    let mut after_checkpoint: u64 = 0;

    store::for_each_event(view, |stored| {
        rows += 1;
        let is_checkpoint = stored
            .fields
            .as_ref()
            .is_some_and(|fields| fields.action == "checkpoint" && fields.outcome == "success");
        if is_checkpoint {
            checkpoints += 1;
            after_checkpoint = 0;
        } else {
            after_checkpoint += 1;
        }
        if chain_break.is_some() {
            // 断点之后只计数；只给哈希链结论时不必读完
            return signed.is_some();
        }
        let at = |seq: u64, reason: BreakReason| Some(ChainBreak { seq, reason });
        let (Some(fields), Some(seq)) = (stored.fields, stored.seq) else {
            chain_break = at(
                stored.seq.unwrap_or(expected_seq),
                BreakReason::MalformedRow,
            );
            return signed.is_some();
        };
        if seq != expected_seq {
            chain_break = at(expected_seq, BreakReason::SeqGap);
            return signed.is_some();
        }
        if fields.prev_hash != previous_hash {
            chain_break = at(seq, BreakReason::PrevHashMismatch);
            return signed.is_some();
        }
        match fields.hash() {
            Ok(hash) if hash == stored.stored_hash => {}
            Ok(_) => {
                chain_break = at(seq, BreakReason::HashMismatch);
                return signed.is_some();
            }
            Err(_) => {
                chain_break = at(seq, BreakReason::MalformedRow);
                return signed.is_some();
            }
        }
        if fields.action == "checkpoint" {
            last_checkpoint = seq;
        }
        if is_checkpoint
            && checkpoint_break.is_none()
            && let Some((scope, device)) = signed
            && let Some(reason) = check_checkpoint(&fields, scope, device)
        {
            checkpoint_break = at(seq, reason);
        }
        previous_hash = stored.stored_hash;
        expected_seq += 1;
        true
    })?;

    let verified = expected_seq - 1;
    if chain_break.is_none() {
        chain_break = match store::read_head_view(view)? {
            Some(head) if head.last_seq == verified && head.last_hash == previous_hash => {
                (head.last_checkpoint_seq != last_checkpoint).then(|| ChainBreak {
                    seq: head.last_checkpoint_seq.max(last_checkpoint),
                    reason: BreakReason::CheckpointMismatch,
                })
            }
            _ => Some(ChainBreak {
                seq: expected_seq,
                reason: BreakReason::HeadMismatch,
            }),
        };
    }
    Ok(Walk {
        rows,
        verified,
        head_hash: previous_hash,
        chain_break,
        checkpoint_break,
        checkpoints,
        after_checkpoint,
    })
}

/// 核对一个检查点事件（哈希链已校验过这一条）：形状 → 覆盖范围 → 签名密钥 → 签名。`None` 表示有效。
///
/// 覆盖范围对的检查点，`upto_seq` 处事件的哈希就是检查点自己的 `prev_hash`（哈希链已保证二者一致）。
fn check_checkpoint(
    fields: &EventFields,
    scope: &str,
    device: &DeviceKey<'_>,
) -> Option<BreakReason> {
    let Some((upto, key_id, signature)) = checkpoint_shape(fields.detail.as_ref()) else {
        return Some(BreakReason::CheckpointMalformed);
    };
    if fields.seq.checked_sub(1) != Some(upto) {
        return Some(BreakReason::CheckpointRange);
    }
    if key_id != device.key_id {
        return Some(BreakReason::CheckpointForeignKey);
    }
    let message = checkpoint_message(scope, upto, &fields.prev_hash);
    if !verify_signature(device.public_key, &message, &signature) {
        return Some(BreakReason::CheckpointBadSignature);
    }
    None
}

/// 检查点 `detail` 的形状：恰好 `{upto_seq, key_id, signature}` 三个键，`upto_seq` 是非负整数，`key_id` 是 64 位小写
/// 十六进制，`signature` 是标准 base64（带填充）且解出 64 字节。不合规返回 `None`。
fn checkpoint_shape(detail: Option<&Value>) -> Option<(u64, &str, [u8; 64])> {
    let detail = detail?.as_object()?;
    if detail.len() != 3 {
        return None;
    }
    let upto = detail.get("upto_seq")?.as_u64()?;
    let key_id = detail
        .get("key_id")?
        .as_str()
        .filter(|text| is_key_id(text))?;
    let decoded = BASE64_STANDARD
        .decode(detail.get("signature")?.as_str()?)
        .ok()?;
    let signature: [u8; 64] = decoded.as_slice().try_into().ok()?;
    Some((upto, key_id, signature))
}
