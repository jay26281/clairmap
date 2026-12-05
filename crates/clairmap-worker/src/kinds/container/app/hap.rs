//! 鸿蒙应用包（hap）的要点提取（ADR-0036 D70 第 5 点）。
//!
//! `module.json`（旧版 `config.json`）是普通 JSON：全量按键路径输出，并汇总包名、版本、权限、能力（ability）与导出标志；
//! `libs/<abi>/*.so` 按 apk 的原生库规则只取一种 ABI（优先 arm64-v8a）；签名块里的证书同 apk 的 v1 做法（`META-INF/*.RSA`
//! 的 PKCS#7），主题、颁发者、有效期与 SHA-256 指纹照 `clairmap.keys` 的写法输出。新版 hap 的签名块格式不同，本版只识别、
//! 不解析（写进报告）。`resources.index` 与 `ets/modules.abc` 的字符串区本版未实现，只在 `metadata` 里标出它们存在。

use clairmap_contracts::worker::DoneStatus;

use crate::frame::{ConnError, IrSink};
use crate::kinds::text::blocks::BlockEmitter;

use crate::kinds::container::app::{
    Acc, emit_json_leaves, emit_member, emit_meta, entry_index, read_entry,
};
use crate::kinds::container::emit::ChildSink;
use crate::kinds::container::input::{BlockSource, SeekableInput};

use super::{apk_sig, json};

/// `module.json` 的读取上限。
const MAX_MODULE_JSON: u64 = 16 << 20;

/// 原生库优先的 ABI 顺序。
const ABI_PRIORITY: [&str; 4] = ["arm64-v8a", "armeabi-v7a", "x86_64", "x86"];

/// 解析一个 hap。
pub(crate) fn parse<S, Sink, Children>(
    source: &mut SeekableInput<S>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    children: &mut Children,
    _context: &crate::kinds::container::ParserContext<'_>,
    acc: &mut Acc,
) -> Result<DoneStatus, ConnError>
where
    S: BlockSource,
    Sink: IrSink,
    Children: ChildSink,
{
    let Some(mut archive) = super::open_zip(source) else {
        acc.partial();
        return Ok(DoneStatus::Failed);
    };
    let module_entry = entry_index(&archive, b"module.json")
        .map(|index| (index, "module.json"))
        .or_else(|| entry_index(&archive, b"config.json").map(|index| (index, "config.json")));
    let Some((index, module_name)) = module_entry else {
        emit_meta(
            emitter,
            sink,
            acc,
            "hap.module",
            "module.json / config.json 不存在",
            "module.json",
        )?;
        acc.partial();
        return Ok(DoneStatus::Failed);
    };
    match read_entry(&mut archive, index, MAX_MODULE_JSON) {
        Ok((bytes, truncated)) => {
            if truncated {
                acc.truncated();
            }
            match json::parse(&bytes) {
                Some(value) => {
                    let mut path = String::new();
                    emit_json_leaves(emitter, sink, acc, &value, &mut path, module_name, 0)?;
                    emit_module_summary(emitter, sink, acc, &value, module_name)?;
                }
                None => {
                    acc.partial();
                    emit_meta(
                        emitter,
                        sink,
                        acc,
                        "hap.module",
                        "module.json 无法解析",
                        module_name,
                    )?;
                }
            }
        }
        Err(()) => {
            acc.partial();
            emit_meta(
                emitter,
                sink,
                acc,
                "hap.module",
                "module.json 读取失败",
                module_name,
            )?;
        }
    }

    // 原生库：只取一种 ABI
    let mut abis: Vec<String> = Vec::new();
    for raw in archive.file_names_raw() {
        let Ok(name) = std::str::from_utf8(raw) else {
            continue;
        };
        let Some(rest) = name.strip_prefix("libs/") else {
            continue;
        };
        if let Some((abi, _)) = rest.split_once('/')
            && !abi.is_empty()
            && !abis.iter().any(|known| known == abi)
        {
            abis.push(abi.to_owned());
            if abis.len() >= 16 {
                break;
            }
        }
    }
    let chosen_abi = ABI_PRIORITY
        .iter()
        .find(|abi| abis.iter().any(|present| present == *abi))
        .map(|abi| (*abi).to_owned())
        .or_else(|| abis.first().cloned());

    // 签名与其余条目
    let mut v1_entries = Vec::new();
    for (entry_index, raw) in archive.file_names_raw().enumerate() {
        let Ok(name) = std::str::from_utf8(raw) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if lower.starts_with("meta-inf/")
            && (lower.ends_with(".rsa") || lower.ends_with(".dsa") || lower.ends_with(".ec"))
        {
            v1_entries.push((entry_index, name.to_owned()));
        }
    }
    for (signature_index, name) in v1_entries.iter().take(4) {
        match read_entry(&mut archive, *signature_index, apk_sig::MAX_V1_FILE) {
            Ok((bytes, truncated)) => {
                if truncated {
                    acc.truncated();
                }
                let certificates = apk_sig::v1_certificates(&bytes);
                if certificates.is_empty() {
                    acc.partial();
                    continue;
                }
                emit_meta(emitter, sink, acc, "hap.signature.scheme", "v1", name)?;
                emit_meta(
                    emitter,
                    sink,
                    acc,
                    "hap.signature.certificate_count",
                    certificates.len().to_string(),
                    name,
                )?;
                for certificate in &certificates {
                    let Some(fields) = crate::kinds::container::app::cert::fields(certificate)
                    else {
                        acc.partial();
                        continue;
                    };
                    for (field, value) in [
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
                            format!("hap.signature.certificate.{field}"),
                            value,
                            name,
                        )?;
                    }
                }
            }
            Err(()) => acc.partial(),
        }
    }
    if v1_entries.is_empty() {
        emit_meta(
            emitter,
            sink,
            acc,
            "hap.signature",
            "没有 META-INF 的 PKCS#7 签名（新版签名块本版只识别）",
            module_name,
        )?;
    }

    // 其余条目：选中的 ABI 的 .so 回传，其余列名
    let names: Vec<(usize, String)> = archive
        .file_names_raw()
        .enumerate()
        .filter_map(|(index, raw)| Some((index, std::str::from_utf8(raw).ok()?.to_owned())))
        .collect();
    for (index, name) in names {
        if name.ends_with('/') || name == module_name {
            continue;
        }
        let is_child = chosen_abi.as_deref().is_some_and(|abi| {
            name.strip_prefix(&format!("libs/{abi}/"))
                .is_some_and(|rest| !rest.is_empty() && rest.ends_with(".so"))
        });
        if is_child {
            super::emit_zip_child(&mut archive, index, children, acc)?;
        } else {
            if name == "resources.index" {
                emit_meta(
                    emitter,
                    sink,
                    acc,
                    "hap.resources_index",
                    "存在（本版未解析）",
                    &name,
                )?;
            }
            if name == "ets/modules.abc" {
                emit_meta(
                    emitter,
                    sink,
                    acc,
                    "hap.ark_bytecode",
                    "存在（本版未解析字符串区）",
                    &name,
                )?;
            }
            emit_member(
                emitter,
                sink,
                acc,
                &name,
                super::android::entry_size(&mut archive, index),
                super::android::entry_packed_size(&mut archive, index),
                super::android::entry_modified(&mut archive, index),
                super::android::entry_encrypted(&mut archive, index),
            )?;
        }
    }
    Ok(DoneStatus::Ok)
}

/// `module.json` / `config.json` 的要点。
fn emit_module_summary<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
    value: &serde_json::Value,
    member: &str,
) -> Result<(), ConnError> {
    let mut emit = |name: &str, text: String| -> Result<(), ConnError> {
        emit_meta(emitter, sink, acc, name, text, member)
    };
    // 新旧两版的键路径：app.bundleName；app.versionCode/versionName 或 app.version.code/name
    for (path, name) in [
        (&["app", "bundleName"][..], "hap.bundle_name"),
        (&["app", "versionName"][..], "hap.version_name"),
        (&["app", "versionCode"][..], "hap.version_code"),
        (&["app", "version", "name"][..], "hap.version_name"),
        (&["app", "version", "code"][..], "hap.version_code"),
        (&["module", "name"][..], "hap.module_name"),
        (&["module", "mainElement"][..], "hap.main_element"),
    ] {
        if let Some(text) = json::scalar_text_at(value, path) {
            emit(name, text)?;
        }
    }
    // 权限
    for key in ["requestPermissions", "reqPermissions"] {
        if let Some(permissions) = json::get(value, &["module", key]).and_then(|v| v.as_array()) {
            for permission in permissions {
                if let Some(name) = permission.get("name").and_then(|v| v.as_str()) {
                    emit("hap.permission", name.to_owned())?;
                }
            }
        }
    }
    // 能力与导出标志
    if let Some(abilities) = json::get(value, &["module", "abilities"]).and_then(|v| v.as_array()) {
        for ability in abilities {
            let Some(name) = ability.get("name").and_then(|v| v.as_str()) else {
                continue;
            };
            emit("hap.ability", name.to_owned())?;
            let exported = ability
                .get("exported")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if exported {
                emit("hap.exported_ability", name.to_owned())?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kinds::container::app::AppFormat;
    use crate::kinds::container::app::tests::{child_bytes, run, task_for};
    use clairmap_contracts::ir::BlockKind;

    /// 构造一个测试 hap：module.json、两个 ABI 的原生库、资源与方舟字节码、v1 签名。
    pub(crate) fn build_hap() -> Vec<u8> {
        let module = br#"{
            "app": {"bundleName": "com.example.hap", "versionCode": 7, "versionName": "1.0.7"},
            "module": {
                "name": "entry",
                "mainElement": "EntryAbility",
                "requestPermissions": [{"name": "ohos.permission.INTERNET"}],
                "abilities": [
                    {"name": "EntryAbility", "exported": true},
                    {"name": "InnerAbility", "exported": false}
                ]
            }
        }"#;
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        let signature = cms();
        for (name, data) in [
            ("module.json", module.as_slice()),
            ("libs/arm64-v8a/libentry.so", b"\x7FELF-arm64".as_slice()),
            ("libs/x86_64/libentry.so", b"\x7FELF-x86".as_slice()),
            ("resources.index", b"index".as_slice()),
            ("ets/modules.abc", b"abc".as_slice()),
            ("META-INF/CERT.RSA", signature.as_slice()),
        ] {
            use std::io::Write;
            zip.start_file(name, options).expect("start");
            zip.write_all(data).expect("write");
        }
        zip.finish().expect("zip").into_inner()
    }

    /// 一个只含一张证书的 PKCS#7 SignedData（测试用）。
    fn cms() -> Vec<u8> {
        use crate::kinds::container::app::der::tests::{der, oid, seq};
        let cert = crate::kinds::container::app::tests::test_certificate_der();
        let signed_data_oid = oid(&[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x02]);
        let data_oid = oid(&[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x01]);
        let encap = seq(&[data_oid, der(0xA0, &der(0x04, b"manifest"))]);
        let digest = seq(&[oid(&[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01])]);
        let signed = seq(&[
            der(0x02, &[1]),
            der(0x31, &digest),
            encap,
            der(0xA0, &cert),
            der(
                0x31,
                &seq(&[der(0x02, &[1]), seq(&[der(0x02, &[1])]), digest]),
            ),
        ]);
        seq(&[signed_data_oid, der(0xA0, &signed)])
    }

    // REQ: PRS-014（hap：module.json 键路径与汇总、原生库选择、签名证书）
    #[test]
    fn prs_014_hap_extracts_module_summary_libs_and_signature() {
        let hap = build_hap();
        let task = task_for(&hap);
        let run = run(hap, AppFormat::Hap, &task, &[]);
        assert_eq!(run.outcome.status, DoneStatus::Ok);
        assert_eq!(
            crate::kinds::container::app::tests::value_of(&run, "app.bundleName"),
            Some("com.example.hap")
        );
        let meta = |name: &str| -> Vec<&str> {
            run.blocks
                .iter()
                .filter_map(|block| match &block.kind {
                    BlockKind::Metadata { name: n } if n == name => Some(block.text.as_str()),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(meta("hap.bundle_name"), vec!["com.example.hap"]);
        assert_eq!(meta("hap.version_name"), vec!["1.0.7"]);
        assert_eq!(meta("hap.permission"), vec!["ohos.permission.INTERNET"]);
        assert_eq!(meta("hap.ability"), vec!["EntryAbility", "InnerAbility"]);
        assert_eq!(meta("hap.exported_ability"), vec!["EntryAbility"]);
        assert_eq!(meta("hap.main_element"), vec!["EntryAbility"]);
        // 原生库：只回传 arm64-v8a
        assert!(child_bytes(&run, "libs/arm64-v8a/libentry.so").is_some());
        assert!(child_bytes(&run, "libs/x86_64/libentry.so").is_none());
        // 签名证书
        assert_eq!(meta("hap.signature.scheme"), vec!["v1"]);
        assert!(run.blocks.iter().any(|block| matches!(
            &block.kind,
            BlockKind::Metadata { name } if name == "hap.signature.certificate.sha256_fingerprint" && block.text.len() == 64
        )));
        // resources.index 与 modules.abc 只标存在
        assert!(!meta("hap.resources_index").is_empty());
        assert!(!meta("hap.ark_bytecode").is_empty());
        let members: Vec<&str> = run
            .blocks
            .iter()
            .filter_map(|block| match &block.kind {
                BlockKind::Member { .. } => Some(block.text.as_str()),
                _ => None,
            })
            .collect();
        assert!(members.contains(&"libs/x86_64/libentry.so"));
    }

    // REQ: PRS-014（畸形 hap 不 panic）
    #[test]
    fn prs_014_malformed_hap_does_not_panic() {
        let hap = build_hap();
        for cut in [0, 1, 4, 8, hap.len() / 2, hap.len() - 1] {
            let task = task_for(&hap[..cut]);
            let _ = run(hap[..cut].to_vec(), AppFormat::Hap, &task, &[]);
        }
    }
}
