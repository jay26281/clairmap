//! Android 应用包（apk）的要点提取（ADR-0036 D70 第 3 点；aab 复用清单汇总与 DEX 字符串读取）。
//!
//! 处理顺序：先扫 ZIP 之外的 v2 / v3 签名块（[`super::apk_sig`]），再打开 ZIP；`resources.arsc` 的字符串资源、
//! `AndroidManifest.xml`（AXML）的键路径与汇总、`classes*.dex` 的字符串与类名前缀、v1 / v2 / v3 签名证书，最后按 D70
//! 选择子文件、其余条目只在 `member` 块里列名。所有重活都在限额内做；畸形包以 `failed` 或有 `partial_failure` 的 `ok` 结束。

use std::collections::HashMap;
use std::io::Read;

use clairmap_contracts::ir::QualityFlag;
use clairmap_contracts::worker::DoneStatus;
use zip::ZipArchive;

use crate::frame::{ConnError, IrSink};
use crate::kinds::text::blocks::BlockEmitter;

use super::{
    Acc, MAX_CLASS_PREFIXES, MAX_META_BYTES, emit_kv, emit_member, emit_meta, emit_strings,
    entry_index, open_zip, read_entry, under,
};
use super::{apk_sig, arsc, axml, dex};
use crate::kinds::container::emit::ChildSink;
use crate::kinds::container::input::{BlockSource, SeekableInput};

/// 清单文件的读取上限：AXML 再大就不像清单了。
const MAX_MANIFEST_BYTES: u64 = 16 << 20;

/// 原生库优先的 ABI 顺序（D70 第 3 点：`lib/` 下只取一种 ABI，优先 arm64-v8a）。
const ABI_PRIORITY: [&str; 5] = ["arm64-v8a", "armeabi-v7a", "armeabi", "x86_64", "x86"];

/// 最多读几个 `classes*.dex`。
const MAX_DEX_FILES: usize = 32;

/// 最多读几个 v1 签名文件。
const MAX_V1_FILES: usize = 8;

/// apk 的解析入口（`clairmap.app` 的 `AppFormat::Apk`）。
pub(crate) fn parse_zip<S, Sink, Children>(
    source: &mut SeekableInput<S>,
    _flavor: Flavor,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    children: &mut Children,
    _context: &super::ParserContext<'_>,
    acc: &mut Acc,
) -> Result<DoneStatus, ConnError>
where
    S: BlockSource,
    Sink: IrSink,
    Children: ChildSink,
{
    // v2 / v3 签名块在中央目录之前，按原始输入读；ZIP 打开后输入被归档借用，不能再访问。
    let block_certificates = apk_sig::signing_block_certificates(source);
    let Some(mut archive) = open_zip(source) else {
        acc.partial();
        return Ok(DoneStatus::Failed);
    };

    // 资源表
    let resources = match entry_index(&archive, b"resources.arsc") {
        Some(index) => match read_entry(&mut archive, index, MAX_META_BYTES) {
            Ok((bytes, truncated)) => {
                if truncated {
                    acc.truncated();
                }
                let parsed = arsc::parse(&bytes);
                if parsed.partial {
                    acc.partial();
                }
                parsed
            }
            Err(()) => {
                acc.partial();
                arsc::Resources::default()
            }
        },
        None => arsc::Resources::default(),
    };
    for (name, value) in &resources.strings {
        emit_kv(
            emitter,
            sink,
            format!("res/string/{name}"),
            value.clone(),
            "resources.arsc",
        )?;
    }
    for (name, language, value) in &resources.zh_variants {
        emit_kv(
            emitter,
            sink,
            format!("res/string/{name}@{language}"),
            value.clone(),
            "resources.arsc",
        )?;
    }

    // 清单
    let manifest_name = "AndroidManifest.xml";
    let mut summary = ManifestSummary::default();
    match entry_index(&archive, manifest_name.as_bytes()) {
        Some(index) => match read_entry(&mut archive, index, MAX_MANIFEST_BYTES) {
            Ok((bytes, truncated)) => {
                if truncated {
                    acc.truncated();
                }
                match axml::decode(&bytes) {
                    Some(document) => {
                        if document.partial {
                            acc.partial();
                        }
                        emit_manifest_tree(emitter, sink, &document, manifest_name)?;
                        summary = summarize(&document.root, &resources);
                    }
                    None => {
                        acc.partial();
                        emit_meta(
                            emitter,
                            sink,
                            acc,
                            "android.manifest",
                            "二进制清单无法解码",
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
                    "android.manifest",
                    "二进制清单读取失败",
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
                "android.manifest",
                "缺少 AndroidManifest.xml",
                manifest_name,
            )?;
        }
    }

    // DEX 字符串与类名前缀
    let dex_entries = dex_entries(&archive, "");
    if !dex_entries.is_empty() {
        emit_dex_strings(&mut archive, &dex_entries, emitter, sink, acc)?;
    }

    // 签名
    emit_signatures(&mut archive, block_certificates, emitter, sink, acc)?;

    // 子文件与 member 清单
    emit_apk_children(&mut archive, emitter, sink, children, acc)?;

    emit_summary(emitter, sink, acc, &summary)?;
    Ok(DoneStatus::Ok)
}

/// 格式细分：apk 与 aab 的清单来源不同，汇总与 DEX 读取共用。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Flavor {
    /// 根目录的 `AndroidManifest.xml`。
    Apk,
}

/// 清单里对安全分析有用的要点（D70 第 3 点）。
#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub(crate) struct ManifestSummary {
    pub(crate) package: Option<String>,
    pub(crate) version_name: Option<String>,
    pub(crate) version_code: Option<String>,
    pub(crate) label: Option<String>,
    pub(crate) min_sdk: Option<String>,
    pub(crate) target_sdk: Option<String>,
    pub(crate) debuggable: Option<bool>,
    pub(crate) allow_backup: Option<bool>,
    pub(crate) cleartext: Option<bool>,
    pub(crate) network_security_config: Option<String>,
    pub(crate) permissions: Vec<String>,
    pub(crate) exported_components: Vec<String>,
    pub(crate) deep_links: Vec<String>,
    pub(crate) meta_data: Vec<(String, String)>,
}

/// 把 AXML 元素树按 D70 的键路径发成 `key_value` 块：根不带下标，同名兄弟从 0 起带下标，属性写 `@前缀:名字`。
pub(crate) fn emit_manifest_tree<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    document: &axml::Document,
    member: &str,
) -> Result<(), ConnError> {
    fn walk<Sink: IrSink>(
        emitter: &mut BlockEmitter<'_, Sink>,
        sink: &mut Sink,
        document: &axml::Document,
        element: &axml::Element,
        path: &str,
        member: &str,
    ) -> Result<(), ConnError> {
        for attr in &element.attrs {
            let key = match &attr.namespace {
                Some(namespace) => match document.prefix_for(namespace) {
                    Some(prefix) => format!("{path}.@{prefix}:{}", attr.name),
                    None => format!("{path}.@{}", attr.name),
                },
                None => format!("{path}.@{}", attr.name),
            };
            emit_kv(emitter, sink, key, attr.value.clone(), member)?;
        }
        let text = element.text.trim();
        if !text.is_empty() {
            emit_kv(emitter, sink, path.to_owned(), text.to_owned(), member)?;
        }
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for child in &element.children {
            *counts.entry(child.name.as_str()).or_insert(0) += 1;
        }
        let mut seen: HashMap<&str, usize> = HashMap::new();
        for child in &element.children {
            let total = counts.get(child.name.as_str()).copied().unwrap_or(1);
            let count = seen.entry(child.name.as_str()).or_insert(0);
            // D70 的例子 `manifest.application.activity[3]`：同名兄弟重复时带下标，唯一的子元素不带
            let child_path = if total > 1 {
                let path = format!("{path}.{}[{}]", child.name, *count);
                *count += 1;
                path
            } else {
                format!("{path}.{}", child.name)
            };
            walk(emitter, sink, document, child, &child_path, member)?;
        }
        Ok(())
    }
    walk(
        emitter,
        sink,
        document,
        &document.root,
        &document.root.name,
        member,
    )
}

/// 从元素树汇总要点。`resources` 用来还原 `@string/…` 引用。
pub(crate) fn summarize(root: &axml::Element, resources: &arsc::Resources) -> ManifestSummary {
    let mut summary = ManifestSummary {
        package: root.attr("package").map(str::to_owned),
        version_name: root
            .attr("versionName")
            .map(|value| resolve(resources, value)),
        version_code: root
            .attr("versionCode")
            .map(|value| resolve(resources, value)),
        ..ManifestSummary::default()
    };
    if let Some(uses_sdk) = root.child("uses-sdk") {
        summary.min_sdk = android_attr(uses_sdk, "minSdkVersion").map(str::to_owned);
        summary.target_sdk = android_attr(uses_sdk, "targetSdkVersion").map(str::to_owned);
    }
    let target_sdk = summary
        .target_sdk
        .as_deref()
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(0);
    for manifest_child in &root.children {
        if (manifest_child.name == "uses-permission"
            || manifest_child.name == "uses-permission-sdk-23")
            && let Some(name) = android_attr(manifest_child, "name")
            && !summary.permissions.iter().any(|known| known == name)
        {
            summary.permissions.push(name.to_owned());
        }
    }
    let Some(application) = root.child("application") else {
        return summary;
    };
    summary.label = android_attr(application, "label").map(|value| resolve(resources, value));
    summary.debuggable = android_attr(application, "debuggable").and_then(parse_bool);
    summary.allow_backup = android_attr(application, "allowBackup").and_then(parse_bool);
    summary.cleartext = android_attr(application, "usesCleartextTraffic").and_then(parse_bool);
    summary.network_security_config =
        android_attr(application, "networkSecurityConfig").map(|value| resolve(resources, value));

    let package = summary.package.clone().unwrap_or_default();
    for kind in [
        "activity",
        "activity-alias",
        "service",
        "receiver",
        "provider",
    ] {
        for component in application.children_named(kind) {
            let Some(name) = android_attr(component, "name") else {
                continue;
            };
            let exported = match android_attr(component, "exported").and_then(parse_bool) {
                Some(explicit) => explicit,
                None => {
                    let has_filter = component.children_named("intent-filter").next().is_some();
                    has_filter && target_sdk < 31
                }
            };
            if exported {
                let full = if name.starts_with('.') {
                    format!("{package}{name}")
                } else if !name.contains('.') {
                    format!("{package}.{name}")
                } else {
                    name.to_owned()
                };
                summary.exported_components.push(format!("{kind} {full}"));
            }
        }
    }

    // 深链接：任意 intent-filter 下的 data 的 scheme / host
    let mut all = Vec::new();
    application.visit(&mut all);
    for element in &all {
        if element.name != "intent-filter" {
            continue;
        }
        for data in element.children_named("data") {
            let scheme = android_attr(data, "scheme");
            let host = android_attr(data, "host");
            let link = match (scheme, host) {
                (Some(scheme), Some(host)) => format!("{scheme}://{host}"),
                (Some(scheme), None) => format!("{scheme}://"),
                (None, Some(host)) => format!("//{host}"),
                (None, None) => continue,
            };
            if !summary.deep_links.iter().any(|known| known == &link) {
                summary.deep_links.push(link);
            }
        }
    }

    // <meta-data>：第三方 SDK 的 AppKey 常在这里
    for element in &all {
        if element.name != "meta-data" {
            continue;
        }
        let Some(name) = android_attr(element, "name") else {
            continue;
        };
        let value = android_attr(element, "value")
            .or_else(|| android_attr(element, "resource"))
            .map(|value| resolve(resources, value))
            .unwrap_or_default();
        let entry = (name.to_owned(), value);
        if !summary.meta_data.contains(&entry) {
            summary.meta_data.push(entry);
        }
    }
    summary
}

/// 按 D70 发清单汇总的 `metadata`。
pub(crate) fn emit_summary<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
    summary: &ManifestSummary,
) -> Result<(), ConnError> {
    let member = "AndroidManifest.xml";
    let mut emit = |name: &str, value: &str| -> Result<(), ConnError> {
        emit_meta(emitter, sink, acc, name, value, member)
    };
    if let Some(package) = &summary.package {
        emit("android.package", package)?;
    }
    if let Some(label) = &summary.label {
        emit("android.application_label", label)?;
    }
    if let Some(version) = &summary.version_name {
        emit("android.version_name", version)?;
    }
    if let Some(code) = &summary.version_code {
        emit("android.version_code", code)?;
    }
    if let Some(sdk) = &summary.min_sdk {
        emit("android.min_sdk", sdk)?;
    }
    if let Some(sdk) = &summary.target_sdk {
        emit("android.target_sdk", sdk)?;
    }
    if let Some(value) = summary.debuggable {
        emit(
            "android.debuggable",
            crate::kinds::container::app::bool_text(value),
        )?;
    }
    if let Some(value) = summary.allow_backup {
        emit(
            "android.allow_backup",
            crate::kinds::container::app::bool_text(value),
        )?;
    }
    if let Some(value) = summary.cleartext {
        emit(
            "android.uses_cleartext_traffic",
            crate::kinds::container::app::bool_text(value),
        )?;
    }
    if let Some(value) = &summary.network_security_config {
        emit("android.network_security_config", value)?;
    }
    for permission in &summary.permissions {
        emit("android.permission", permission)?;
    }
    for component in &summary.exported_components {
        emit("android.exported_component", component)?;
    }
    for link in &summary.deep_links {
        emit("android.deep_link", link)?;
    }
    for (name, value) in &summary.meta_data {
        emit("android.meta_data", &format!("{name}={value}"))?;
    }
    Ok(())
}

fn resolve(resources: &arsc::Resources, value: &str) -> String {
    resources.resolve(value).unwrap_or_else(|| value.to_owned())
}

/// 按本地名取属性，优先 Android 命名空间（D70 的清单字段都在这个命名空间下）。
pub(crate) fn android_attr<'a>(element: &'a axml::Element, name: &str) -> Option<&'a str> {
    element
        .attr_ns(Some(axml::ANDROID_NAMESPACE), name)
        .or_else(|| element.attr(name))
}

fn parse_bool(value: &str) -> Option<bool> {
    match value {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

/// 根目录（或给定前缀目录）下的 `classes*.dex` 条目。
pub(crate) fn dex_entries<R>(archive: &ZipArchive<R>, directory: &str) -> Vec<(usize, String)>
where
    R: Read + std::io::Seek,
{
    let mut entries = Vec::new();
    for (index, raw) in archive.file_names_raw().enumerate() {
        let Ok(name) = std::str::from_utf8(raw) else {
            continue;
        };
        let Some(file_name) = name.strip_prefix(directory) else {
            continue;
        };
        if file_name.contains('/') {
            continue;
        }
        let Some(rest) = file_name.strip_prefix("classes") else {
            continue;
        };
        let Some(number) = rest.strip_suffix(".dex") else {
            continue;
        };
        if !number.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        entries.push((index, name.to_owned()));
        if entries.len() >= MAX_DEX_FILES {
            break;
        }
    }
    entries
}

/// 读 `classes*.dex` 的字符串表：字符串段（`origin = strings`）与类名前缀 `metadata`。
pub(crate) fn emit_dex_strings<R, Sink>(
    archive: &mut ZipArchive<R>,
    entries: &[(usize, String)],
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<(), ConnError>
where
    R: Read + std::io::Seek,
    Sink: IrSink,
{
    let mut all_strings: Vec<String> = Vec::new();
    let mut partial = false;
    for (index, name) in entries {
        let (bytes, truncated) = match read_entry(archive, *index, MAX_META_BYTES) {
            Ok(read) => read,
            Err(()) => {
                acc.partial();
                continue;
            }
        };
        if truncated {
            acc.truncated();
        }
        match dex::parse(&bytes) {
            Some(parsed) => {
                partial |= parsed.partial;
                all_strings.extend(parsed.strings);
            }
            None => {
                partial = true;
                emit_meta(
                    emitter,
                    sink,
                    acc,
                    "android.dex",
                    format!("{name} 无法解析"),
                    name,
                )?;
            }
        }
    }
    if partial {
        acc.partial();
    }
    if all_strings.is_empty() {
        return Ok(());
    }
    let (segment, omitted) = dex::strings_segment(&all_strings);
    if omitted > 0 {
        acc.note_omitted(omitted);
    }
    emit_strings(emitter, sink, acc, segment, "classes*.dex")?;
    let mut prefixes = dex::class_prefixes(&all_strings);
    prefixes.truncate(usize::try_from(MAX_CLASS_PREFIXES).unwrap_or(usize::MAX));
    for prefix in prefixes {
        emit_meta(
            emitter,
            sink,
            acc,
            "android.class_prefix",
            prefix,
            "classes*.dex",
        )?;
    }
    Ok(())
}

/// 发 v1（ZIP 内的 PKCS#7）与 v2 / v3（签名块）的证书与方案。
pub(crate) fn emit_signatures<R, Sink>(
    archive: &mut ZipArchive<R>,
    block: Option<apk_sig::BlockCertificates>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<(), ConnError>
where
    R: Read + std::io::Seek,
    Sink: IrSink,
{
    let mut found = false;
    let v1_entries: Vec<(usize, String)> = archive
        .file_names_raw()
        .enumerate()
        .filter_map(|(index, raw)| {
            let name = std::str::from_utf8(raw).ok()?;
            let lower = name.to_ascii_lowercase();
            if !lower.starts_with("meta-inf/") {
                return None;
            }
            if !(lower.ends_with(".rsa") || lower.ends_with(".dsa") || lower.ends_with(".ec")) {
                return None;
            }
            Some((index, name.to_owned()))
        })
        .take(MAX_V1_FILES)
        .collect();
    for (index, name) in v1_entries {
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
        let certificates = apk_sig::v1_signers(&bytes);
        if certificates.is_empty() {
            acc.partial();
            continue;
        }
        found = true;
        apk_sig::emit_scheme_summary(emitter, sink, acc, "v1", certificates.len(), &[], &name)?;
        let signed_entry = name.rsplit_once('.').map(|(stem, _)| format!("{stem}.SF"));
        let has_signature_file = signed_entry.as_ref().is_some_and(|signed_entry| {
            archive
                .file_names_raw()
                .any(|member| member.eq_ignore_ascii_case(signed_entry.as_bytes()))
        });
        for (der, signer) in certificates {
            apk_sig::emit_certificate(
                emitter,
                sink,
                acc,
                "v1",
                (der, signer && has_signature_file),
                &name,
            )?;
        }
    }
    if let Some(block) = block {
        for scheme in ["v2", "v3"] {
            let certificates: Vec<&apk_sig::BlockCertificate> = block
                .certificates
                .iter()
                .filter(|certificate| certificate.scheme == scheme)
                .collect();
            if certificates.is_empty() {
                continue;
            }
            found = true;
            apk_sig::emit_scheme_summary(
                emitter,
                sink,
                acc,
                scheme,
                certificates.len(),
                &block.algorithms,
                "APK Signing Block",
            )?;
            for certificate in certificates {
                apk_sig::emit_certificate(
                    emitter,
                    sink,
                    acc,
                    scheme,
                    (&certificate.der, certificate.signer),
                    "APK Signing Block",
                )?;
            }
        }
        if block.has_v31 {
            emit_meta(
                emitter,
                sink,
                acc,
                "android.signature.v3_1",
                "存在（本版只识别，不解析）",
                "APK Signing Block",
            )?;
        }
    }
    if !found {
        emit_meta(
            emitter,
            sink,
            acc,
            "android.signature",
            "none",
            "AndroidManifest.xml",
        )?;
    }
    Ok(())
}

/// 按 D70 选择 apk 的子文件；其余条目只在 `member` 块里列名。
fn emit_apk_children<R, Sink, Children>(
    archive: &mut ZipArchive<R>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    children: &mut Children,
    acc: &mut Acc,
) -> Result<(), ConnError>
where
    R: Read + std::io::Seek,
    Sink: IrSink,
    Children: ChildSink,
{
    // 先找现存的 ABI，选优先级最高的那个
    let mut abis: Vec<String> = Vec::new();
    for raw in archive.file_names_raw() {
        let Ok(name) = std::str::from_utf8(raw) else {
            continue;
        };
        let Some(rest) = name.strip_prefix("lib/") else {
            continue;
        };
        let Some((abi, _)) = rest.split_once('/') else {
            continue;
        };
        if !abi.is_empty() && !abis.iter().any(|known| known == abi) {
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
        if name.ends_with('/') {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        if name == "AndroidManifest.xml" {
            continue;
        }
        if name == "resources.arsc" {
            // D70：resources.arsc 只在 member 块里列名（内容已经就地解析过）
            emit_member(
                emitter,
                sink,
                acc,
                &name,
                entry_size(archive, index),
                entry_packed_size(archive, index),
                entry_modified(archive, index),
                entry_encrypted(archive, index),
            )?;
            continue;
        }
        if lower.starts_with("meta-inf/") {
            // 签名文件与清单只在 member 块里列名
            emit_member(
                emitter,
                sink,
                acc,
                &name,
                entry_size(archive, index),
                entry_packed_size(archive, index),
                entry_modified(archive, index),
                entry_encrypted(archive, index),
            )?;
            continue;
        }
        let is_child = under(&name, "assets/")
            || under(&name, "res/raw/")
            || (chosen_abi
                .as_deref()
                .is_some_and(|abi| under(&name, &format!("lib/{abi}/")) && name.ends_with(".so")))
            || (!name.contains('/') && !lower.ends_with(".dex"));
        if is_child {
            super::emit_zip_child(archive, index, children, acc)?;
        } else {
            emit_member(
                emitter,
                sink,
                acc,
                &name,
                entry_size(archive, index),
                entry_packed_size(archive, index),
                entry_modified(archive, index),
                entry_encrypted(archive, index),
            )?;
        }
    }
    Ok(())
}

/// 一个条目的解压后大小。
pub(crate) fn entry_size<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    index: usize,
) -> Option<u64> {
    archive.by_index(index).ok().map(|file| file.size())
}

/// 一个条目的压缩后大小。
pub(crate) fn entry_packed_size<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    index: usize,
) -> Option<u64> {
    archive
        .by_index(index)
        .ok()
        .map(|file| file.compressed_size())
}

/// 一个条目的修改时间（Unix 毫秒）。
pub(crate) fn entry_modified<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    index: usize,
) -> Option<i64> {
    archive
        .by_index(index)
        .ok()
        .and_then(|file| file.last_modified())
        .and_then(|time| super::zip_mtime_ms(&time))
}

/// 一个条目是否加密。
pub(crate) fn entry_encrypted<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    index: usize,
) -> bool {
    archive
        .by_index(index)
        .map(|file| file.encrypted())
        .unwrap_or(false)
}

/// 未使用的质量标记辅助：保留给 aab 的签名路径。
#[allow(dead_code, reason = "aab 的签名路径复用同一套元数据")]
pub(crate) fn encrypted_flag(acc: &mut Acc) {
    acc.flag(QualityFlag::Encrypted);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::kinds::container::app::AppFormat;
    use crate::kinds::container::app::tests::{run, task_for, value_of};

    /// 构造一个最小的 apk：AXML 清单、resources.arsc、一个 dex、assets 与 res 下的若干文件。
    pub(crate) fn build_apk_without_signature() -> Vec<u8> {
        let manifest = axml::tests::build(
            &[
                axml::tests::TestNode::Start {
                    name: "manifest",
                    namespace: None,
                    attrs: vec![
                        axml::tests::TestAttr {
                            namespace: None,
                            name: "package",
                            value: "com.example.app",
                        },
                        axml::tests::TestAttr {
                            namespace: None,
                            name: "versionName",
                            value: "1.2.3",
                        },
                        axml::tests::TestAttr {
                            namespace: None,
                            name: "versionCode",
                            value: "42",
                        },
                    ],
                },
                axml::tests::TestNode::Start {
                    name: "uses-sdk",
                    namespace: None,
                    attrs: vec![
                        axml::tests::TestAttr {
                            namespace: Some(axml::ANDROID_NAMESPACE),
                            name: "minSdkVersion",
                            value: "24",
                        },
                        axml::tests::TestAttr {
                            namespace: Some(axml::ANDROID_NAMESPACE),
                            name: "targetSdkVersion",
                            value: "30",
                        },
                    ],
                },
                axml::tests::TestNode::End { name: "uses-sdk" },
                axml::tests::TestNode::Start {
                    name: "uses-permission",
                    namespace: None,
                    attrs: vec![axml::tests::TestAttr {
                        namespace: Some(axml::ANDROID_NAMESPACE),
                        name: "name",
                        value: "android.permission.INTERNET",
                    }],
                },
                axml::tests::TestNode::End {
                    name: "uses-permission",
                },
                axml::tests::TestNode::Start {
                    name: "application",
                    namespace: None,
                    attrs: vec![
                        axml::tests::TestAttr {
                            namespace: Some(axml::ANDROID_NAMESPACE),
                            name: "label",
                            value: "@string/app_name",
                        },
                        axml::tests::TestAttr {
                            namespace: Some(axml::ANDROID_NAMESPACE),
                            name: "debuggable",
                            value: "true",
                        },
                        axml::tests::TestAttr {
                            namespace: Some(axml::ANDROID_NAMESPACE),
                            name: "allowBackup",
                            value: "false",
                        },
                        axml::tests::TestAttr {
                            namespace: Some(axml::ANDROID_NAMESPACE),
                            name: "usesCleartextTraffic",
                            value: "true",
                        },
                    ],
                },
                axml::tests::TestNode::Start {
                    name: "activity",
                    namespace: None,
                    attrs: vec![axml::tests::TestAttr {
                        namespace: Some(axml::ANDROID_NAMESPACE),
                        name: "name",
                        value: ".MainActivity",
                    }],
                },
                axml::tests::TestNode::Start {
                    name: "intent-filter",
                    namespace: None,
                    attrs: vec![],
                },
                axml::tests::TestNode::Start {
                    name: "data",
                    namespace: None,
                    attrs: vec![
                        axml::tests::TestAttr {
                            namespace: Some(axml::ANDROID_NAMESPACE),
                            name: "scheme",
                            value: "https",
                        },
                        axml::tests::TestAttr {
                            namespace: Some(axml::ANDROID_NAMESPACE),
                            name: "host",
                            value: "api.example.com",
                        },
                    ],
                },
                axml::tests::TestNode::End { name: "data" },
                axml::tests::TestNode::End {
                    name: "intent-filter",
                },
                axml::tests::TestNode::End { name: "activity" },
                axml::tests::TestNode::Start {
                    name: "meta-data",
                    namespace: None,
                    attrs: vec![
                        axml::tests::TestAttr {
                            namespace: Some(axml::ANDROID_NAMESPACE),
                            name: "name",
                            value: "com.example.SDK_KEY",
                        },
                        axml::tests::TestAttr {
                            namespace: Some(axml::ANDROID_NAMESPACE),
                            name: "value",
                            value: "secret-key",
                        },
                    ],
                },
                axml::tests::TestNode::End { name: "meta-data" },
                axml::tests::TestNode::End {
                    name: "application",
                },
                axml::tests::TestNode::End { name: "manifest" },
            ],
            &[("android", axml::ANDROID_NAMESPACE)],
        );
        let arsc = arsc::tests::build();
        let dex = dex::tests::build(&[
            "Lcom/example/app/Main;",
            "Lcom/example/sdk/Foo;",
            "https://api.example.com/v1",
            "hello",
        ]);
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        write_entry(&mut zip, "AndroidManifest.xml", &manifest, options);
        write_entry(&mut zip, "resources.arsc", &arsc, options);
        write_entry(&mut zip, "classes.dex", &dex, options);
        write_entry(&mut zip, "assets/config.json", b"{\"k\":1}", options);
        write_entry(&mut zip, "res/raw/seed.bin", b"seed", options);
        write_entry(&mut zip, "res/layout/main.xml", b"<x/>", options);
        write_entry(&mut zip, "lib/arm64-v8a/libapp.so", b"\x7FELF", options);
        write_entry(&mut zip, "lib/x86/libapp.so", b"\x7FELF", options);
        write_entry(
            &mut zip,
            "META-INF/MANIFEST.MF",
            b"Manifest-Version: 1.0\n",
            options,
        );
        zip.finish().expect("zip").into_inner()
    }

    fn write_entry(
        zip: &mut zip::ZipWriter<std::io::Cursor<Vec<u8>>>,
        name: &str,
        data: &[u8],
        options: zip::write::SimpleFileOptions,
    ) {
        use std::io::Write;
        zip.start_file(name, options).expect("start");
        zip.write_all(data).expect("write");
    }

    // REQ: PRS-014（apk 清单键路径、汇总、资源字符串、dex 字符串与子文件选择）
    #[test]
    fn prs_014_apk_extracts_manifest_summary_strings_and_children() {
        let apk = build_apk_without_signature();
        let task = task_for(&apk);
        let run = run(apk, AppFormat::Apk, &task, &[]);
        assert_eq!(run.outcome.status, DoneStatus::Ok);
        // 键路径（D70 的写法：根不带下标、同名兄弟带下标、属性带 android 前缀）
        assert_eq!(value_of(&run, "manifest.@package"), Some("com.example.app"));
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
        assert_eq!(value_of(&run, "res/string/app_name"), Some("示例应用"));
        // 汇总
        let meta = |name: &str| -> Vec<&str> {
            run.blocks
                .iter()
                .filter_map(|block| match &block.kind {
                    clairmap_contracts::ir::BlockKind::Metadata { name: n } if n == name => {
                        Some(block.text.as_str())
                    }
                    _ => None,
                })
                .collect()
        };
        assert_eq!(meta("android.package"), vec!["com.example.app"]);
        assert_eq!(meta("android.application_label"), vec!["示例应用"]);
        assert_eq!(meta("android.version_name"), vec!["1.2.3"]);
        assert_eq!(meta("android.version_code"), vec!["42"]);
        assert_eq!(meta("android.min_sdk"), vec!["24"]);
        assert_eq!(meta("android.target_sdk"), vec!["30"]);
        assert_eq!(meta("android.debuggable"), vec!["true"]);
        assert_eq!(meta("android.allow_backup"), vec!["false"]);
        assert_eq!(meta("android.uses_cleartext_traffic"), vec!["true"]);
        assert_eq!(
            meta("android.permission"),
            vec!["android.permission.INTERNET"]
        );
        assert_eq!(
            meta("android.exported_component"),
            vec!["activity com.example.app.MainActivity"]
        );
        assert_eq!(meta("android.deep_link"), vec!["https://api.example.com"]);
        assert_eq!(
            meta("android.meta_data"),
            vec!["com.example.SDK_KEY=secret-key"]
        );
        assert!(meta("android.class_prefix").contains(&"com.example.app"));
        assert!(meta("android.class_prefix").contains(&"com.example.sdk"));
        // 字符串段：origin = strings，含 dex 里的 URL
        let strings_block = run
            .blocks
            .iter()
            .find(|block| block.origin == clairmap_contracts::ir::TextOrigin::Strings)
            .expect("字符串段");
        assert!(strings_block.text.contains("https://api.example.com/v1"));
        assert!(strings_block.text.len() <= super::super::STRING_SEGMENT_MAX);
        // 子文件：assets、res/raw、选中的 arm64 .so
        assert!(
            crate::kinds::container::app::tests::child_bytes(&run, "assets/config.json").is_some()
        );
        assert!(
            crate::kinds::container::app::tests::child_bytes(&run, "res/raw/seed.bin").is_some()
        );
        assert!(
            crate::kinds::container::app::tests::child_bytes(&run, "lib/arm64-v8a/libapp.so")
                .is_some()
        );
        assert!(
            crate::kinds::container::app::tests::child_bytes(&run, "lib/x86/libapp.so").is_none()
        );
        // 只列名：res/layout、另一个 ABI、META-INF
        let members: Vec<&str> = run
            .blocks
            .iter()
            .filter_map(|block| match &block.kind {
                clairmap_contracts::ir::BlockKind::Member { .. } => Some(block.text.as_str()),
                _ => None,
            })
            .collect();
        assert!(members.contains(&"res/layout/main.xml"));
        assert!(members.contains(&"lib/x86/libapp.so"));
        assert!(members.contains(&"META-INF/MANIFEST.MF"));
        // 没有签名
        assert_eq!(meta("android.signature"), vec!["none"]);
    }

    // REQ: PRS-014（畸形 apk 不 panic）
    #[test]
    fn prs_014_malformed_apk_is_rejected_without_panicking() {
        let apk = build_apk_without_signature();
        for cut in [0, 1, 4, 8, 30, 100, apk.len() / 2, apk.len() - 1] {
            let task = task_for(&apk[..cut]);
            let _ = run(apk[..cut].to_vec(), AppFormat::Apk, &task, &[]);
        }
    }
}
