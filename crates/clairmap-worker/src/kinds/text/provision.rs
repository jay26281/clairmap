//! `clairmap.provision`：mobileprovision 描述文件（ADR-0036 D70 第 1 点；PRS-014 的解析部分）。
//!
//! 外层是 CMS SignedData，里面包着一份 XML plist。读取要点：团队 ID 与名称、App ID、`Entitlements` 的全量键路径与
//! 要点（`aps-environment`、`get-task-allow`、关联域名）、`DeveloperCertificates` 里每个 DER 证书的主题、颁发者、
//! 有效期与 SHA-256 指纹（写法同 `clairmap.keys`）、`ProvisionedDevices` 的 UDID、创建与过期时间。
//!
//! 外层的签名只列出签名者个数与摘要算法，**不验证**（D70 第 1 点；红线 4 管的是产品自己的加密，不在这里）。
//! 内层 plist 用纯 Rust 的 `plist` crate（二进制与 XML 形态都能读）。整份输入读入内存的上限复用 `clairmap.keys` 的
//! [`keys::MAX_INPUT_BYTES`]；畸形输入不 panic，能读多少读多少并标 `partial_failure`。

use std::io::Cursor;

use clairmap_contracts::ir::{BlockKind, Locator, QualityFlag, TextEncoding};
use clairmap_contracts::worker::Task;
use plist::Value;

use crate::frame::{ConnError, IrSink};
use crate::kinds::container::app::{cert, der};
use crate::kinds::text::blocks::{BlockEmitter, BlockSpec};
use crate::kinds::text::keys::{self, Acc};
use crate::kinds::text::plain::TextOutcome;
use crate::kinds::text::source::Source;

/// plist 的嵌套深度上限。
const MAX_DEPTH: u32 = 64;

/// 一个 `Data` 值转成 Base64 文本的上限：更大的只写字节数与类型，标 `truncated`。
const MAX_DATA_BYTES: usize = 4096;

/// 入口：从 `source` 读输入，产出块。mobileprovision 是二进制（CMS），`encoding` 不使用。
pub(crate) fn parse<S: Source, Sink: IrSink>(
    source: &mut S,
    _encoding: Option<TextEncoding>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    _task: &Task,
) -> Result<TextOutcome, ConnError> {
    let raw = keys::read_all(source)?;
    let mut acc = Acc::default();
    let member = "mobileprovision";

    // 外层 CMS：内容、证书与签名者信息
    let content: Vec<u8>;
    match der::signed_data(&raw) {
        Some(signed) => {
            emit_meta(
                emitter,
                sink,
                &mut acc,
                "provision.signature.signer_count",
                signed.signer_count.to_string(),
                member,
            )?;
            let mut algorithms = signed.digest_algorithms.clone();
            algorithms.sort();
            algorithms.dedup();
            for algorithm in algorithms {
                emit_meta(
                    emitter,
                    sink,
                    &mut acc,
                    "provision.signature.digest_algorithm",
                    algorithm,
                    member,
                )?;
            }
            emit_meta(
                emitter,
                sink,
                &mut acc,
                "provision.signature.verified",
                "false（只列签名，不验证）",
                member,
            )?;
            for (index, certificate) in signed.certificates.iter().enumerate() {
                emit_certificate(
                    emitter,
                    sink,
                    &mut acc,
                    "provision.signature.certificate",
                    certificate,
                    index,
                    member,
                )?;
            }
            match signed.content {
                Some(bytes) => content = bytes.to_vec(),
                None => {
                    emit_meta(
                        emitter,
                        sink,
                        &mut acc,
                        "provision.parse_error",
                        "签名数据里没有内容",
                        member,
                    )?;
                    acc.flag(QualityFlag::PartialFailure);
                    return Ok(acc.outcome());
                }
            }
        }
        None => {
            // 容忍裸 plist（没有 CMS 外壳）：能读多少读多少，标 partial_failure
            let trimmed = raw
                .iter()
                .position(|byte| !byte.is_ascii_whitespace())
                .map(|start| &raw[start..])
                .unwrap_or_default();
            if trimmed.starts_with(b"<?xml")
                || trimmed.starts_with(b"<plist")
                || trimmed.starts_with(b"bplist")
            {
                emit_meta(
                    emitter,
                    sink,
                    &mut acc,
                    "provision.signature",
                    "none（裸 plist，没有 CMS 外壳）",
                    member,
                )?;
                acc.flag(QualityFlag::PartialFailure);
                content = raw.clone();
            } else {
                emit_meta(
                    emitter,
                    sink,
                    &mut acc,
                    "provision.parse_error",
                    "不是 CMS SignedData",
                    member,
                )?;
                acc.flag(QualityFlag::PartialFailure);
                return Ok(acc.outcome());
            }
        }
    }

    let value = match Value::from_reader(Cursor::new(&content)) {
        Ok(value) => value,
        Err(_) => {
            emit_meta(
                emitter,
                sink,
                &mut acc,
                "provision.parse_error",
                "内层 plist 无法解析",
                member,
            )?;
            acc.flag(QualityFlag::PartialFailure);
            return Ok(acc.outcome());
        }
    };
    let Some(dictionary) = value.as_dictionary() else {
        emit_meta(
            emitter,
            sink,
            &mut acc,
            "provision.parse_error",
            "内层 plist 不是字典",
            member,
        )?;
        acc.flag(QualityFlag::PartialFailure);
        return Ok(acc.outcome());
    };

    // 团队、名称与 App ID
    for team in string_items(dictionary.get("TeamIdentifier")) {
        emit_meta(emitter, sink, &mut acc, "provision.team_id", team, member)?;
    }
    for (key, name) in [
        ("TeamName", "provision.team_name"),
        ("AppIDName", "provision.app_id_name"),
        ("Name", "provision.name"),
        ("UUID", "provision.uuid"),
    ] {
        if let Some(text) = dictionary.get(key).and_then(Value::as_string) {
            emit_meta(emitter, sink, &mut acc, name, text, member)?;
        }
    }
    if let Some(entitlements) = dictionary
        .get("Entitlements")
        .and_then(Value::as_dictionary)
    {
        if let Some(app_id) = entitlements
            .get("application-identifier")
            .and_then(Value::as_string)
        {
            emit_meta(emitter, sink, &mut acc, "provision.app_id", app_id, member)?;
        }
        if let Some(team) = entitlements
            .get("com.apple.developer.team-identifier")
            .and_then(Value::as_string)
        {
            emit_meta(
                emitter,
                sink,
                &mut acc,
                "provision.entitlement.team_identifier",
                team,
                member,
            )?;
        }
        if let Some(environment) = entitlements
            .get("aps-environment")
            .and_then(Value::as_string)
        {
            emit_meta(
                emitter,
                sink,
                &mut acc,
                "provision.entitlement.aps_environment",
                environment,
                member,
            )?;
        }
        if let Some(allow) = entitlements
            .get("get-task-allow")
            .and_then(Value::as_boolean)
        {
            emit_meta(
                emitter,
                sink,
                &mut acc,
                "provision.entitlement.get_task_allow",
                allow.to_string(),
                member,
            )?;
        }
        for key in [
            "com.apple.developer.associated-domains",
            "associated-domains",
        ] {
            for domain in string_items(entitlements.get(key)) {
                emit_meta(
                    emitter,
                    sink,
                    &mut acc,
                    "provision.entitlement.associated_domain",
                    domain,
                    member,
                )?;
            }
        }
        // Entitlements 全量键路径
        emit_plist_leaves(
            emitter,
            sink,
            Value::Dictionary(entitlements.clone()),
            "Entitlements",
            member,
            0,
            &mut |flag| acc.flag(flag),
        )?;
    }

    // 开发者证书
    if let Some(certificates) = dictionary
        .get("DeveloperCertificates")
        .and_then(Value::as_array)
    {
        emit_meta(
            emitter,
            sink,
            &mut acc,
            "provision.certificate_count",
            certificates.len().to_string(),
            member,
        )?;
        for (index, certificate) in certificates.iter().enumerate() {
            if let Some(data) = certificate.as_data() {
                emit_certificate(
                    emitter,
                    sink,
                    &mut acc,
                    "provision.certificate",
                    data,
                    index,
                    member,
                )?;
            } else {
                acc.flag(QualityFlag::PartialFailure);
            }
        }
    }

    // 设备与有效期
    let devices = string_items(dictionary.get("ProvisionedDevices"));
    emit_meta(
        emitter,
        sink,
        &mut acc,
        "provision.device_count",
        devices.len().to_string(),
        member,
    )?;
    for device in devices {
        emit_meta(emitter, sink, &mut acc, "provision.device", device, member)?;
    }
    for (key, name) in [
        ("CreationDate", "provision.creation_date"),
        ("ExpirationDate", "provision.expiration_date"),
    ] {
        if let Some(date) = dictionary.get(key).and_then(Value::as_date) {
            emit_meta(emitter, sink, &mut acc, name, date.to_xml_format(), member)?;
        }
    }
    if let Some(value) = dictionary
        .get("ProvisionsAllDevices")
        .and_then(Value::as_boolean)
    {
        emit_meta(
            emitter,
            sink,
            &mut acc,
            "provision.provisions_all_devices",
            value.to_string(),
            member,
        )?;
    }
    Ok(acc.outcome())
}

#[allow(
    clippy::too_many_arguments,
    reason = "证书块的名字、序号与 DER 是一组；调用点只有两处"
)]
fn emit_certificate<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
    kind: &str,
    der_bytes: &[u8],
    index: usize,
    member: &str,
) -> Result<(), ConnError> {
    let Some(fields) = cert::fields(der_bytes) else {
        acc.flag(QualityFlag::PartialFailure);
        return Ok(());
    };
    let prefix = format!("{kind}[{index}]");
    for (name, value) in [
        ("subject", fields.subject),
        ("issuer", fields.issuer),
        ("serial", fields.serial),
        ("validity", fields.validity),
        ("sha256_fingerprint", fields.sha256),
    ] {
        emit_meta(
            emitter,
            sink,
            acc,
            format!("{prefix}.{name}"),
            value,
            member,
        )?;
    }
    Ok(())
}

/// 把 plist 值按点分键路径发成 `key_value`（Entitlements 全量，ipa 的 Info.plist 复用同一套规则）。
#[allow(
    clippy::too_many_arguments,
    reason = "递归的键路径遍历；回调把质量标记交回调用方的计数"
)]
pub(crate) fn emit_plist_leaves<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    value: Value,
    path: &str,
    member: &str,
    depth: u32,
    on_flag: &mut dyn FnMut(QualityFlag),
) -> Result<(), ConnError> {
    if depth > MAX_DEPTH {
        on_flag(QualityFlag::PartialFailure);
        return Ok(());
    }
    match value {
        Value::Dictionary(dictionary) => {
            for (key, child) in &dictionary {
                let child_path = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                emit_plist_leaves(
                    emitter,
                    sink,
                    child.clone(),
                    &child_path,
                    member,
                    depth + 1,
                    on_flag,
                )?;
            }
        }
        Value::Array(items) => {
            for (index, child) in items.into_iter().enumerate() {
                emit_plist_leaves(
                    emitter,
                    sink,
                    child,
                    &format!("{path}[{index}]"),
                    member,
                    depth + 1,
                    on_flag,
                )?;
            }
        }
        Value::String(text) => emit_kv(emitter, sink, path, text, member)?,
        Value::Integer(integer) => {
            let text = integer
                .as_signed()
                .map(|value| value.to_string())
                .or_else(|| integer.as_unsigned().map(|value| value.to_string()))
                .unwrap_or_default();
            emit_kv(emitter, sink, path, text, member)?;
        }
        Value::Real(real) => emit_kv(emitter, sink, path, real.to_string(), member)?,
        Value::Boolean(boolean) => emit_kv(emitter, sink, path, boolean.to_string(), member)?,
        Value::Date(date) => emit_kv(emitter, sink, path, date.to_xml_format(), member)?,
        Value::Data(data) => {
            if data.len() <= MAX_DATA_BYTES {
                use base64::Engine as _;
                emit_kv(
                    emitter,
                    sink,
                    path,
                    base64::engine::general_purpose::STANDARD.encode(&data),
                    member,
                )?;
            } else {
                on_flag(QualityFlag::Truncated);
                emit_kv(
                    emitter,
                    sink,
                    path,
                    format!("<{} 字节的 data>", data.len()),
                    member,
                )?;
            }
        }
        Value::Uid(uid) => emit_kv(emitter, sink, path, format!("{uid:?}"), member)?,
        _ => {}
    }
    Ok(())
}

fn emit_kv<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    key: &str,
    value: impl Into<String>,
    member: &str,
) -> Result<(), ConnError> {
    let mut key = key.to_owned();
    crate::kinds::container::app::trim_to_char_boundary(
        &mut key,
        crate::kinds::container::app::MAX_KEY_BYTES,
    );
    emitter.emit(
        sink,
        BlockSpec::new(
            BlockKind::KeyValue { key },
            value,
            Locator {
                member: Some(member.to_owned()),
                ..Locator::default()
            },
        ),
    )?;
    Ok(())
}

fn emit_meta<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
    name: impl Into<String>,
    value: impl Into<String>,
    member: &str,
) -> Result<(), ConnError> {
    keys::emit_metadata(
        emitter,
        sink,
        name,
        value,
        Locator {
            member: Some(member.to_owned()),
            ..Locator::default()
        },
        None,
        acc,
    )?;
    Ok(())
}

/// 一个 plist 值里的字符串元素（数组或单个字符串）。
fn string_items(value: Option<&Value>) -> Vec<&str> {
    match value {
        Some(Value::Array(items)) => items.iter().filter_map(Value::as_string).collect(),
        Some(Value::String(text)) => vec![text.as_str()],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emit::IrEmitter;
    use crate::emit::tests::{MemorySink, decode_blocks, limits};
    use crate::kinds::text::blocks::BlockEmitter;
    use crate::kinds::text::source::tests::VecSource;
    use clairmap_contracts::ir::BlockKind;

    fn plist_xml(team: &str, device: &str) -> Vec<u8> {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>TeamIdentifier</key><array><string>{team}</string></array>
<key>TeamName</key><string>示例团队</string>
<key>AppIDName</key><string>Example App</string>
<key>Name</key><string>Example Profile</string>
<key>UUID</key><string>00000000-0000-0000-0000-000000000001</string>
<key>Entitlements</key><dict>
  <key>application-identifier</key><string>{team}.com.example.app</string>
  <key>com.apple.developer.team-identifier</key><string>{team}</string>
  <key>aps-environment</key><string>production</string>
  <key>get-task-allow</key><false/>
  <key>com.apple.developer.associated-domains</key><array><string>applinks:api.example.com</string></array>
</dict>
<key>DeveloperCertificates</key><array><data>{cert}</data></array>
<key>ProvisionedDevices</key><array><string>{device}</string></array>
<key>CreationDate</key><date>2026-01-01T00:00:00Z</date>
<key>ExpirationDate</key><date>2027-01-01T00:00:00Z</date>
<key>ProvisionsAllDevices</key><false/>
</dict></plist>"#,
            cert = {
                use base64::Engine as _;
                base64::engine::general_purpose::STANDARD
                    .encode(crate::kinds::container::app::tests::test_certificate_der())
            }
        )
        .into_bytes()
    }

    fn cms_with(plist: &[u8]) -> Vec<u8> {
        use crate::kinds::container::app::der::tests::{der, oid, seq};
        let cert = crate::kinds::container::app::tests::test_certificate_der();
        let signed_data_oid = oid(&[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x02]);
        let data_oid = oid(&[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x01]);
        let encap = seq(&[data_oid, der(0xA0, &der(0x04, plist))]);
        let digest = seq(&[oid(&[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01])]);
        let signed = seq(&[
            der(0x02, &[1]),
            der(0x31, &digest.clone()),
            encap,
            der(0xA0, &cert),
            der(
                0x31,
                &seq(&[der(0x02, &[1]), seq(&[der(0x02, &[1])]), digest]),
            ),
        ]);
        seq(&[signed_data_oid, der(0xA0, &signed)])
    }

    fn run(input: Vec<u8>) -> (Vec<clairmap_contracts::worker::WireBlock>, TextOutcome) {
        let task = Task {
            ocr: None,
            task_id: "01900000-0000-7000-8000-000000000000".into(),
            task_kind: clairmap_contracts::worker::TaskKind::Parse,
            input_len: input.len() as u64,
            input_sha256: crate::input::sha256_hex(&input),
            format_hint: Some("mobileprovision".into()),
            read_block: 65_536,
            limits: limits(),
            passwords: None,
            yara: None,
        };
        let data = input.clone();
        let mut source = VecSource::new(data);
        let mut sink = MemorySink {
            max_frame: task.limits.max_frame as usize,
            ..MemorySink::default()
        };
        let mut emitter = IrEmitter::new(&task.limits);
        let outcome = {
            let mut blocks = BlockEmitter::new(&mut emitter);
            parse(&mut source, None, &mut blocks, &mut sink, &task).expect("parse")
        };
        let _ = emitter.finish(&mut sink).expect("finish");
        (decode_blocks(&sink.frames), outcome)
    }

    fn value_of<'a>(
        blocks: &'a [clairmap_contracts::worker::WireBlock],
        key: &str,
    ) -> Option<&'a str> {
        blocks.iter().find_map(|block| match &block.kind {
            BlockKind::KeyValue { key: k } if k == key => Some(block.text.as_str()),
            _ => None,
        })
    }

    // REQ: PRS-014（mobileprovision：团队、App ID、Entitlements、证书、UDID、时间）
    #[test]
    fn prs_014_mobileprovision_extracts_team_entitlements_certificates_and_devices() {
        let input = cms_with(&plist_xml("TEAM123456", "00008030-000000000000000A"));
        let (blocks, outcome) = run(input);
        assert!(
            !outcome.quality.contains(&QualityFlag::PartialFailure),
            "{:?}",
            outcome.quality
        );
        assert_eq!(
            value_of(&blocks, "Entitlements.application-identifier"),
            Some("TEAM123456.com.example.app")
        );
        assert_eq!(
            value_of(&blocks, "Entitlements.get-task-allow"),
            Some("false")
        );
        assert_eq!(
            value_of(
                &blocks,
                "Entitlements.com.apple.developer.associated-domains[0]"
            ),
            Some("applinks:api.example.com")
        );
        let meta = |name: &str| -> Vec<&str> {
            blocks
                .iter()
                .filter_map(|block| match &block.kind {
                    BlockKind::Metadata { name: n } if n == name => Some(block.text.as_str()),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(meta("provision.team_id"), vec!["TEAM123456"]);
        assert_eq!(meta("provision.team_name"), vec!["示例团队"]);
        assert_eq!(meta("provision.app_id"), vec!["TEAM123456.com.example.app"]);
        assert_eq!(
            meta("provision.entitlement.aps_environment"),
            vec!["production"]
        );
        assert_eq!(
            meta("provision.entitlement.associated_domain"),
            vec!["applinks:api.example.com"]
        );
        assert_eq!(meta("provision.device"), vec!["00008030-000000000000000A"]);
        assert_eq!(
            meta("provision.creation_date"),
            vec!["2026-01-01T00:00:00Z"]
        );
        assert_eq!(
            meta("provision.expiration_date"),
            vec!["2027-01-01T00:00:00Z"]
        );
        assert_eq!(meta("provision.signature.signer_count"), vec!["1"]);
        assert!(blocks.iter().any(|block| matches!(
            &block.kind,
            BlockKind::Metadata { name } if name == "provision.certificate[0].sha256_fingerprint" && block.text.len() == 64
        )));
        assert_eq!(meta("provision.certificate[0].subject").len(), 1);
    }

    // REQ: PRS-014（畸形与截断的描述文件不 panic）
    #[test]
    fn prs_014_malformed_mobileprovision_does_not_panic() {
        let good = cms_with(&plist_xml("TEAM123456", "UDID"));
        for cut in 0..good.len().min(2000) {
            let (_, outcome) = run(good[..cut].to_vec());
            assert!(
                outcome.quality.iter().all(|flag| matches!(
                    flag,
                    QualityFlag::PartialFailure | QualityFlag::Truncated
                ))
            );
        }
        let (_, outcome) = run(b"not a profile".to_vec());
        assert!(outcome.quality.contains(&QualityFlag::PartialFailure));
    }
}
