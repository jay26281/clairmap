//! Android App Bundle（aab）的要点提取（ADR-0036 D70 第 3 点末尾）：`base/manifest/AndroidManifest.xml` 与资源是
//! aapt2 的 protobuf 形态。自写最小解码，只取与 apk 相同的字段（包名、版本、SDK、权限、导出组件、深链接、meta-data）；
//! `base/dex/*.dex` 的字符串表与 apk 共用同一套读取。`base/resources.pb` 本版未解析（资源字符串的 protobuf 解码留待
//! 后续，见报告），只在 `metadata` 里标出它存在。
//!
//! protobuf 结构（aapt2 `Resources.proto`）：`XmlNode { source=1; oneof node { element=2; text=3 } }`、
//! `XmlElement { namespace_uri=1; name=2; attribute=3; child=4 }`、
//! `XmlAttribute { namespace_uri=1; name=2; value=3; source=4; resource_id=5; compiled_item=6 }`。
//! 所有长度按输入核对，畸形输入不 panic。

use clairmap_contracts::worker::DoneStatus;

use crate::frame::{ConnError, IrSink};
use crate::kinds::text::blocks::BlockEmitter;

use crate::kinds::container::app::{
    Acc, axml, emit_member, emit_meta, entry_index, read_entry, under,
};
use crate::kinds::container::emit::ChildSink;
use crate::kinds::container::input::{BlockSource, SeekableInput};

use super::{android, apk_sig};

/// 清单 protobuf 的读取上限。
const MAX_MANIFEST: u64 = 16 << 20;

/// 原生库优先的 ABI 顺序。
const ABI_PRIORITY: [&str; 5] = ["arm64-v8a", "armeabi-v7a", "armeabi", "x86_64", "x86"];

/// 一个 AAB。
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
    let manifest_name = "base/manifest/AndroidManifest.xml";
    let manifest_index = entry_index(&archive, manifest_name.as_bytes());
    match manifest_index {
        Some(index) => match read_entry(&mut archive, index, MAX_MANIFEST) {
            Ok((bytes, truncated)) => {
                if truncated {
                    acc.truncated();
                }
                match decode_manifest(&bytes) {
                    Some(document) => {
                        android::emit_manifest_tree(emitter, sink, &document, manifest_name)?;
                        let summary = android::summarize(&document.root, &Default::default());
                        emit_summary(emitter, sink, acc, &summary)?;
                    }
                    None => {
                        acc.partial();
                        emit_meta(
                            emitter,
                            sink,
                            acc,
                            "aab.manifest",
                            "protobuf 清单无法解码",
                            manifest_name,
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
                    "aab.manifest",
                    "读取失败",
                    manifest_name,
                )?;
            }
        },
        None => {
            acc.partial();
            emit_meta(
                emitter,
                sink,
                acc,
                "aab.manifest",
                "base/manifest/AndroidManifest.xml 不存在",
                manifest_name,
            )?;
        }
    }

    // DEX 字符串
    let dex_entries = android::dex_entries(&archive, "base/dex/");
    if !dex_entries.is_empty() {
        android::emit_dex_strings(&mut archive, &dex_entries, emitter, sink, acc)?;
    }

    // 资源表与签名
    if entry_index(&archive, b"base/resources.pb").is_some() {
        emit_meta(
            emitter,
            sink,
            acc,
            "aab.resources",
            "存在 base/resources.pb（protobuf，本版未解析资源字符串）",
            "base/resources.pb",
        )?;
    }
    emit_signature(&mut archive, emitter, sink, acc)?;

    // 子文件与 member 清单
    emit_children(&mut archive, emitter, sink, children, acc)?;
    Ok(DoneStatus::Ok)
}

/// 把清单汇总按 apk 的 `metadata` 名字发出来（D70 要求同样的字段）。
fn emit_summary<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
    summary: &android::ManifestSummary,
) -> Result<(), ConnError> {
    // 复用 apk 的写法；成员名用 aab 的清单路径（`emit_summary` 里固定写 AndroidManifest.xml，文件名不影响字段）
    android::emit_summary(emitter, sink, acc, summary)
}

/// 一个 aapt2 `XmlNode` 的 protobuf 解码。
fn decode_manifest(bytes: &[u8]) -> Option<axml::Document> {
    let root = parse_xml_node(bytes)?;
    Some(axml::Document {
        root,
        namespaces: vec![axml::Namespace {
            prefix: "android".to_owned(),
            uri: axml::ANDROID_NAMESPACE.to_owned(),
        }],
        partial: false,
    })
}

/// `XmlNode`：一个元素（field 2）或一段文本（field 3）。
fn parse_xml_node(data: &[u8]) -> Option<axml::Element> {
    let mut proto = Proto::new(data)?;
    let mut element = None;
    let mut text = String::new();
    while let Some((field, value)) = proto.next() {
        match (field, value) {
            (2, WireValue::Bytes(bytes)) => element = Some(parse_xml_element(bytes)?),
            (3, WireValue::Bytes(bytes)) => {
                text.push_str(&String::from_utf8_lossy(bytes));
            }
            _ => {}
        }
    }
    let mut element = element?;
    element.text.push_str(&text);
    Some(element)
}

/// `XmlElement`。
fn parse_xml_element(data: &[u8]) -> Option<axml::Element> {
    let mut proto = Proto::new(data)?;
    let mut namespace = None;
    let mut name = String::new();
    let mut attrs = Vec::new();
    let mut children = Vec::new();
    let mut text = String::new();
    while let Some((field, value)) = proto.next() {
        match (field, value) {
            (1, WireValue::Bytes(bytes)) => {
                let uri = String::from_utf8_lossy(bytes);
                if !uri.is_empty() {
                    namespace = Some(uri.into_owned());
                }
            }
            (2, WireValue::Bytes(bytes)) => name = String::from_utf8_lossy(bytes).into_owned(),
            (3, WireValue::Bytes(bytes)) => {
                if let Some(attribute) = parse_xml_attribute(bytes) {
                    attrs.push(attribute);
                }
            }
            (4, WireValue::Bytes(bytes)) => {
                // 子节点：元素或文本
                if let Some(element) = parse_xml_node(bytes) {
                    children.push(element);
                } else if let Some(text_node) = parse_text_node(bytes) {
                    text.push_str(&text_node);
                }
            }
            _ => {}
        }
    }
    if name.is_empty() {
        return None;
    }
    Some(axml::Element {
        name,
        namespace,
        attrs,
        children,
        text,
    })
}

/// `XmlNode` 里只有文本时返回文本。
fn parse_text_node(data: &[u8]) -> Option<String> {
    let mut proto = Proto::new(data)?;
    while let Some((field, value)) = proto.next() {
        if field == 3
            && let WireValue::Bytes(bytes) = value
        {
            return Some(String::from_utf8_lossy(bytes).into_owned());
        }
    }
    None
}

/// `XmlAttribute`。
fn parse_xml_attribute(data: &[u8]) -> Option<axml::Attribute> {
    let mut proto = Proto::new(data)?;
    let mut namespace = None;
    let mut name = String::new();
    let mut value = String::new();
    while let Some((field, item)) = proto.next() {
        match (field, item) {
            (1, WireValue::Bytes(bytes)) => {
                let uri = String::from_utf8_lossy(bytes);
                if !uri.is_empty() {
                    namespace = Some(uri.into_owned());
                }
            }
            (2, WireValue::Bytes(bytes)) => name = String::from_utf8_lossy(bytes).into_owned(),
            (3, WireValue::Bytes(bytes)) => value = String::from_utf8_lossy(bytes).into_owned(),
            _ => {}
        }
    }
    if name.is_empty() {
        return None;
    }
    Some(axml::Attribute {
        namespace,
        name,
        value,
    })
}

/// 一个 protobuf 字段值。
enum WireValue<'a> {
    Varint,
    Bytes(&'a [u8]),
    Fixed32,
    Fixed64,
}

/// 最小的 protobuf 读取器。
struct Proto<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Proto<'a> {
    fn new(data: &'a [u8]) -> Option<Self> {
        Some(Self { data, pos: 0 })
    }

    fn varint(&mut self) -> Option<u64> {
        let mut value = 0_u64;
        for shift in (0..70).step_by(7) {
            let byte = *self.data.get(self.pos)?;
            self.pos += 1;
            value |= u64::from(byte & 0x7F) << shift;
            if byte & 0x80 == 0 {
                return Some(value);
            }
        }
        None
    }

    fn next(&mut self) -> Option<(u32, WireValue<'a>)> {
        let tag = self.varint()?;
        let field = u32::try_from(tag >> 3).ok()?;
        if field == 0 {
            return None;
        }
        let value = match tag & 0x7 {
            0 => {
                self.varint()?;
                WireValue::Varint
            }
            1 => {
                // 8 字节的定长整数：值不用，只核对还在范围内。
                self.data.get(self.pos..self.pos + 8)?;
                self.pos += 8;
                WireValue::Fixed64
            }
            2 => {
                let len = usize::try_from(self.varint()?).ok()?;
                let end = self.pos.checked_add(len)?;
                let bytes = self.data.get(self.pos..end)?;
                self.pos = end;
                WireValue::Bytes(bytes)
            }
            5 => {
                self.data.get(self.pos..self.pos + 4)?;
                self.pos += 4;
                WireValue::Fixed32
            }
            _ => return None,
        };
        Some((field, value))
    }
}

/// 签名：aab 用 JAR 签名（根目录 `META-INF/*.RSA`），证书走与 apk v1 相同的解析。
fn emit_signature<R, Sink>(
    archive: &mut zip::ZipArchive<R>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<(), ConnError>
where
    R: std::io::Read + std::io::Seek,
    Sink: IrSink,
{
    let mut entries = Vec::new();
    for (index, raw) in archive.file_names_raw().enumerate() {
        let Ok(name) = std::str::from_utf8(raw) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if lower.starts_with("meta-inf/")
            && (lower.ends_with(".rsa") || lower.ends_with(".dsa") || lower.ends_with(".ec"))
        {
            entries.push((index, name.to_owned()));
        }
        if entries.len() >= 4 {
            break;
        }
    }
    if entries.is_empty() {
        emit_meta(emitter, sink, acc, "aab.signature", "none", "META-INF")?;
        return Ok(());
    }
    for (index, name) in entries {
        let (bytes, truncated) = match read_entry(archive, index, apk_sig::MAX_V1_FILE) {
            Ok(read) => read,
            Err(()) => {
                acc.partial();
                continue;
            }
        };
        if truncated {
            acc.truncated();
        }
        let certificates = apk_sig::v1_certificates(&bytes);
        if certificates.is_empty() {
            acc.partial();
            continue;
        }
        emit_meta(emitter, sink, acc, "aab.signature.scheme", "v1", &name)?;
        emit_meta(
            emitter,
            sink,
            acc,
            "aab.signature.certificate_count",
            certificates.len().to_string(),
            &name,
        )?;
        for certificate in &certificates {
            let Some(fields) = crate::kinds::container::app::cert::fields(certificate) else {
                acc.partial();
                continue;
            };
            for (field, value) in [
                ("subject", fields.subject),
                ("issuer", fields.issuer),
                ("validity", fields.validity),
                ("sha256_fingerprint", fields.sha256),
            ] {
                emit_meta(
                    emitter,
                    sink,
                    acc,
                    format!("aab.signature.certificate.{field}"),
                    value,
                    &name,
                )?;
            }
        }
    }
    Ok(())
}

/// 子文件：`base/assets/`、`base/res/raw/`、`base/lib/<abi>/*.so`、`base/` 下的顶层文件；其余列名。
fn emit_children<R, Sink, Children>(
    archive: &mut zip::ZipArchive<R>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    children: &mut Children,
    acc: &mut Acc,
) -> Result<(), ConnError>
where
    R: std::io::Read + std::io::Seek,
    Sink: IrSink,
    Children: ChildSink,
{
    let mut abis: Vec<String> = Vec::new();
    for raw in archive.file_names_raw() {
        let Ok(name) = std::str::from_utf8(raw) else {
            continue;
        };
        let Some(rest) = name.strip_prefix("base/lib/") else {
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

    let names: Vec<(usize, String)> = archive
        .file_names_raw()
        .enumerate()
        .filter_map(|(index, raw)| Some((index, std::str::from_utf8(raw).ok()?.to_owned())))
        .collect();
    for (index, name) in names {
        if name.ends_with('/') || name == "base/manifest/AndroidManifest.xml" {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        let is_child = under(&name, "base/assets/")
            || under(&name, "base/res/raw/")
            || (chosen_abi.as_deref().is_some_and(|abi| {
                under(&name, &format!("base/lib/{abi}/")) && name.ends_with(".so")
            }))
            || name
                .strip_prefix("base/")
                .is_some_and(|rest| !rest.contains('/') && !lower.ends_with(".dex"));
        if is_child {
            super::emit_zip_child(archive, index, children, acc)?;
        } else {
            emit_member(
                emitter,
                sink,
                acc,
                &name,
                super::android::entry_size(archive, index),
                super::android::entry_packed_size(archive, index),
                super::android::entry_modified(archive, index),
                super::android::entry_encrypted(archive, index),
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::kinds::container::app::AppFormat;
    use crate::kinds::container::app::dex;
    use crate::kinds::container::app::tests::{child_bytes, run, task_for, value_of};
    use clairmap_contracts::ir::BlockKind;

    // protobuf 编码（测试构造用）
    fn varint(mut value: u64) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let mut byte = (value & 0x7F) as u8;
            value >>= 7;
            if value != 0 {
                byte |= 0x80;
            }
            out.push(byte);
            if value == 0 {
                return out;
            }
        }
    }

    fn field_bytes(field: u32, content: &[u8]) -> Vec<u8> {
        let mut out = varint(u64::from(field) << 3 | 2);
        out.extend(varint(content.len() as u64));
        out.extend_from_slice(content);
        out
    }

    fn concat(parts: &[Vec<u8>]) -> Vec<u8> {
        parts.concat()
    }

    fn element(name: &str, attrs: &[(&str, &str, &str)], children: &[Vec<u8>]) -> Vec<u8> {
        let mut parts = vec![
            field_bytes(1, axml::ANDROID_NAMESPACE.as_bytes()),
            field_bytes(2, name.as_bytes()),
        ];
        for (namespace, attr_name, value) in attrs {
            let mut attr = vec![
                field_bytes(2, attr_name.as_bytes()),
                field_bytes(3, value.as_bytes()),
            ];
            if !namespace.is_empty() {
                attr.insert(0, field_bytes(1, namespace.as_bytes()));
            }
            parts.push(field_bytes(3, &concat(&attr)));
        }
        for child in children {
            parts.push(field_bytes(4, child));
        }
        // XmlNode { element = 2 }
        field_bytes(2, &concat(&parts))
    }

    /// 构造测试 aab：protobuf 清单、一个 dex、资源与子文件。
    pub(crate) fn build_aab() -> Vec<u8> {
        let activity = element(
            "activity",
            &[
                (axml::ANDROID_NAMESPACE, "name", ".MainActivity"),
                (axml::ANDROID_NAMESPACE, "exported", "true"),
            ],
            &[element(
                "intent-filter",
                &[],
                &[element(
                    "data",
                    &[
                        (axml::ANDROID_NAMESPACE, "scheme", "https"),
                        (axml::ANDROID_NAMESPACE, "host", "api.example.com"),
                    ],
                    &[],
                )],
            )],
        );
        let application = element(
            "application",
            &[
                (axml::ANDROID_NAMESPACE, "debuggable", "true"),
                (axml::ANDROID_NAMESPACE, "label", "Example"),
            ],
            &[activity],
        );
        let manifest = element(
            "manifest",
            &[
                ("", "package", "com.example.aab"),
                ("", "versionName", "3.2.1"),
                ("", "versionCode", "321"),
            ],
            &[
                element(
                    "uses-sdk",
                    &[
                        (axml::ANDROID_NAMESPACE, "minSdkVersion", "24"),
                        (axml::ANDROID_NAMESPACE, "targetSdkVersion", "33"),
                    ],
                    &[],
                ),
                element(
                    "uses-permission",
                    &[(
                        axml::ANDROID_NAMESPACE,
                        "name",
                        "android.permission.INTERNET",
                    )],
                    &[],
                ),
                application,
            ],
        );
        let dex = dex::tests::build(&["Lcom/example/aab/Main;", "https://api.example.com/v1"]);
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, data) in [
            ("base/manifest/AndroidManifest.xml", manifest.as_slice()),
            ("base/resources.pb", b"resources".as_slice()),
            ("base/dex/classes.dex", dex.as_slice()),
            ("base/assets/config.json", b"{\"k\":1}".as_slice()),
            ("base/res/raw/seed.bin", b"seed".as_slice()),
            ("base/lib/arm64-v8a/libapp.so", b"\x7FELF".as_slice()),
            ("base/lib/x86/libapp.so", b"\x7FELF".as_slice()),
        ] {
            use std::io::Write;
            zip.start_file(name, options).expect("start");
            zip.write_all(data).expect("write");
        }
        zip.finish().expect("zip").into_inner()
    }

    // REQ: PRS-014（aab：protobuf 清单的同样字段、dex 字符串、子文件）
    #[test]
    fn prs_014_aab_extracts_manifest_dex_and_children() {
        let aab = build_aab();
        let task = task_for(&aab);
        let run = run(aab, AppFormat::Aab, &task, &[]);
        assert_eq!(run.outcome.status, DoneStatus::Ok);
        assert_eq!(value_of(&run, "manifest.@package"), Some("com.example.aab"));
        assert_eq!(
            value_of(&run, "manifest.application.activity.@android:name"),
            Some(".MainActivity")
        );
        assert_eq!(
            value_of(
                &run,
                "manifest.application.activity.intent-filter.data.@android:host"
            ),
            Some("api.example.com")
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
        assert_eq!(meta("android.package"), vec!["com.example.aab"]);
        assert_eq!(meta("android.version_name"), vec!["3.2.1"]);
        assert_eq!(meta("android.target_sdk"), vec!["33"]);
        assert_eq!(
            meta("android.permission"),
            vec!["android.permission.INTERNET"]
        );
        assert_eq!(
            meta("android.exported_component"),
            vec!["activity com.example.aab.MainActivity"]
        );
        assert!(run.blocks.iter().any(|block| {
            block.origin == clairmap_contracts::ir::TextOrigin::Strings
                && block.text.contains("https://api.example.com/v1")
        }));
        assert!(child_bytes(&run, "base/assets/config.json").is_some());
        assert!(child_bytes(&run, "base/res/raw/seed.bin").is_some());
        assert!(child_bytes(&run, "base/lib/arm64-v8a/libapp.so").is_some());
        assert!(child_bytes(&run, "base/lib/x86/libapp.so").is_none());
    }

    // REQ: PRS-014（畸形 aab 不 panic）
    #[test]
    fn prs_014_malformed_aab_does_not_panic() {
        let aab = build_aab();
        for cut in [0, 1, 4, 8, aab.len() / 2, aab.len() - 1] {
            let task = task_for(&aab[..cut]);
            let _ = run(aab[..cut].to_vec(), AppFormat::Aab, &task, &[]);
        }
        // 清单是乱字节
        let input = {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            use std::io::Write;
            zip.start_file("base/manifest/AndroidManifest.xml", options)
                .expect("start");
            zip.write_all(b"garbage").expect("write");
            zip.finish().expect("zip").into_inner()
        };
        let task = task_for(&input);
        let run = run(input, AppFormat::Aab, &task, &[]);
        assert_eq!(run.outcome.status, DoneStatus::Ok);
    }
}
