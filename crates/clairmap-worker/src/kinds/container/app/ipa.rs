//! iOS 应用包（ipa）的要点提取（ADR-0036 D70 第 4 点）：`Payload/*.app/Info.plist`、主程序 Mach-O、`embedded.mobileprovision`
//! 与有用的子文件。
//!
//! - `Info.plist`（通常是二进制 plist）：Bundle ID、名称、版本、最低系统版本、URL scheme、`LSApplicationQueriesSchemes`、
//!   ATS 例外、各项权限说明写成 `metadata`；全量另按键路径输出 `key_value`（根不带名字，如 `NSAppTransportSecurity.NSAllowsArbitraryLoads`）；
//! - 主程序：`__cstring` / `__cfstring` 的字符串凑成至多 4 KiB 的段（`origin = strings`），链接的动态库写成 `metadata`；
//!   `LC_ENCRYPTION_INFO(_64)` 的 `cryptid` 为 1 时字符串段是密文，标 `encrypted`、只给元数据；
//! - 子文件：包里的 plist / json / js / html / 证书 / `embedded.mobileprovision` / `Frameworks/` 下各框架的主程序；
//!   `Assets.car`、`*.nib`、图片只在 `member` 块里列名。

use std::io::Cursor;

use clairmap_contracts::ir::QualityFlag;
use clairmap_contracts::worker::DoneStatus;
use plist::Value;
use zip::ZipArchive;

use crate::frame::{ConnError, IrSink};
use crate::kinds::text::blocks::BlockEmitter;
use crate::kinds::text::provision;

use crate::kinds::container::app::{
    Acc, emit_member, emit_meta, emit_strings, entry_index, read_entry,
};
use crate::kinds::container::emit::ChildSink;
use crate::kinds::container::input::{BlockSource, SeekableInput};

use super::macho;

/// `Info.plist` 的读取上限。
const MAX_INFO_PLIST: u64 = 16 << 20;

/// 主程序 Mach-O 的读取上限（ipa 的主程序常见几十 MB）。
const MAX_EXECUTABLE: u64 = 64 << 20;

/// 作为子文件回传的扩展名（小写）。
const CHILD_EXTENSIONS: &[&str] = &[
    "plist",
    "json",
    "js",
    "jsbundle",
    "html",
    "htm",
    "cer",
    "crt",
    "pem",
    "der",
    "p12",
    "pfx",
    "mobileprovision",
];

/// 解析一个 ipa。
pub(crate) fn parse<S, Sink, Children>(
    source: &mut SeekableInput<S>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    children: &mut Children,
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
    let Some((plist_index, app_prefix)) = main_info_plist(&archive) else {
        emit_meta(
            emitter,
            sink,
            acc,
            "ios.info_plist",
            "Payload/*.app/Info.plist 不存在",
            "Info.plist",
        )?;
        acc.partial();
        return Ok(DoneStatus::Failed);
    };
    let (plist_bytes, truncated) = match read_entry(&mut archive, plist_index, MAX_INFO_PLIST) {
        Ok(read) => read,
        Err(()) => {
            acc.partial();
            emit_meta(
                emitter,
                sink,
                acc,
                "ios.info_plist",
                "读取失败",
                "Info.plist",
            )?;
            return Ok(DoneStatus::Failed);
        }
    };
    if truncated {
        acc.truncated();
    }
    let value = match Value::from_reader(Cursor::new(&plist_bytes)) {
        Ok(value) => value,
        Err(_) => {
            acc.partial();
            emit_meta(
                emitter,
                sink,
                acc,
                "ios.info_plist",
                "无法解析",
                "Info.plist",
            )?;
            return Ok(DoneStatus::Ok);
        }
    };
    let Some(dictionary) = value.as_dictionary() else {
        acc.partial();
        emit_meta(
            emitter,
            sink,
            acc,
            "ios.info_plist",
            "根不是字典",
            "Info.plist",
        )?;
        return Ok(DoneStatus::Ok);
    };
    // 全量键路径
    provision::emit_plist_leaves(
        emitter,
        sink,
        value.clone(),
        "",
        "Info.plist",
        0,
        &mut |flag| acc.flag(flag),
    )?;
    emit_info_metadata(emitter, sink, acc, dictionary)?;

    // 主程序
    let executable = dictionary
        .get("CFBundleExecutable")
        .and_then(Value::as_string)
        .unwrap_or_default();
    if executable.is_empty() || executable.contains('/') || executable == "." || executable == ".."
    {
        emit_meta(
            emitter,
            sink,
            acc,
            "ios.executable",
            "CFBundleExecutable 缺失或不是文件名",
            "Info.plist",
        )?;
        acc.partial();
    } else {
        let path = format!("{app_prefix}{executable}");
        match entry_index(&archive, path.as_bytes()) {
            Some(index) => match read_entry(&mut archive, index, MAX_EXECUTABLE) {
                Ok((bytes, truncated)) => {
                    if truncated {
                        acc.truncated();
                    }
                    emit_macho(emitter, sink, acc, &bytes, &path)?;
                }
                Err(()) => {
                    acc.partial();
                    emit_meta(emitter, sink, acc, "ios.executable", "读取失败", &path)?;
                }
            },
            None => {
                acc.partial();
                emit_meta(
                    emitter,
                    sink,
                    acc,
                    "ios.executable",
                    "CFBundleExecutable 指向的文件不存在",
                    &path,
                )?;
            }
        }
    }

    emit_ipa_children(
        &mut archive,
        &app_prefix,
        executable,
        emitter,
        sink,
        children,
        acc,
    )?;
    Ok(DoneStatus::Ok)
}

/// `Info.plist` 里的要点。
fn emit_info_metadata<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
    dictionary: &plist::Dictionary,
) -> Result<(), ConnError> {
    let member = "Info.plist";
    let mut emit = |name: &str, value: &str| -> Result<(), ConnError> {
        emit_meta(emitter, sink, acc, name, value, member)
    };
    if let Some(bundle_id) = dictionary
        .get("CFBundleIdentifier")
        .and_then(Value::as_string)
    {
        emit("ios.bundle_id", bundle_id)?;
    }
    let name = dictionary
        .get("CFBundleDisplayName")
        .and_then(Value::as_string)
        .or_else(|| dictionary.get("CFBundleName").and_then(Value::as_string));
    if let Some(name) = name {
        emit("ios.application_name", name)?;
    }
    for (key, name) in [
        ("CFBundleShortVersionString", "ios.version_name"),
        ("CFBundleVersion", "ios.version_code"),
        ("MinimumOSVersion", "ios.minimum_os"),
        ("CFBundleExecutable", "ios.executable"),
    ] {
        if let Some(text) = dictionary.get(key).and_then(Value::as_string) {
            emit(name, text)?;
        }
    }
    // URL scheme
    if let Some(types) = dictionary.get("CFBundleURLTypes").and_then(Value::as_array) {
        for url_type in types {
            let Some(url_type) = url_type.as_dictionary() else {
                continue;
            };
            for scheme in string_items(url_type.get("CFBundleURLSchemes")) {
                emit("ios.url_scheme", scheme)?;
            }
        }
    }
    for scheme in string_items(dictionary.get("LSApplicationQueriesSchemes")) {
        emit("ios.queries_scheme", scheme)?;
    }
    // ATS 例外
    if let Some(ats) = dictionary
        .get("NSAppTransportSecurity")
        .and_then(Value::as_dictionary)
    {
        for (key, name) in [
            ("NSAllowsArbitraryLoads", "ios.ats.allows_arbitrary_loads"),
            (
                "NSAllowsArbitraryLoadsInWebContent",
                "ios.ats.allows_arbitrary_loads_in_web_content",
            ),
            (
                "NSAllowsArbitraryLoadsForMedia",
                "ios.ats.allows_arbitrary_loads_for_media",
            ),
            ("NSAllowsLocalNetworking", "ios.ats.allows_local_networking"),
        ] {
            if let Some(value) = ats.get(key).and_then(Value::as_boolean) {
                emit(name, &value.to_string())?;
            }
        }
        if let Some(domains) = ats.get("NSExceptionDomains").and_then(Value::as_dictionary) {
            for domain in domains.keys() {
                emit("ios.ats.exception_domain", domain)?;
            }
        }
    }
    // 各项权限说明
    for (key, value) in dictionary {
        if key.ends_with("UsageDescription")
            && let Some(text) = value.as_string()
        {
            emit("ios.permission_usage", &format!("{key}={text}"))?;
        }
    }
    Ok(())
}

/// 主程序的 Mach-O 要点与字符串。
fn emit_macho<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
    bytes: &[u8],
    member: &str,
) -> Result<(), ConnError> {
    let Some(summary) = macho::parse(bytes) else {
        acc.partial();
        emit_meta(
            emitter,
            sink,
            acc,
            "ios.executable",
            "不是可解析的 Mach-O",
            member,
        )?;
        return Ok(());
    };
    if summary.partial {
        acc.partial();
    }
    if let Some(cputype) = &summary.cputype {
        emit_meta(emitter, sink, acc, "ios.macho.cputype", cputype, member)?;
    }
    for library in &summary.libs {
        emit_meta(emitter, sink, acc, "ios.linked_library", library, member)?;
    }
    emit_meta(
        emitter,
        sink,
        acc,
        "ios.encrypted",
        if summary.encrypted { "true" } else { "false" },
        member,
    )?;
    if summary.encrypted {
        // App Store 加密的包：字符串段是密文，只给元数据
        acc.flag(QualityFlag::Encrypted);
        return Ok(());
    }
    let mut strings = summary.cstrings;
    strings.extend(summary.cfstrings);
    let (segment, omitted) = super::dex::strings_segment(&strings);
    if omitted > 0 {
        acc.note_omitted(omitted);
    }
    emit_strings(emitter, sink, acc, segment, member)?;
    Ok(())
}

/// 选子文件，其余条目在 `member` 块里列名。
fn emit_ipa_children<R, Sink, Children>(
    archive: &mut ZipArchive<R>,
    app_prefix: &str,
    executable: &str,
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
    let names: Vec<(usize, String)> = archive
        .file_names_raw()
        .enumerate()
        .filter_map(|(index, raw)| Some((index, std::str::from_utf8(raw).ok()?.to_owned())))
        .collect();
    for (index, name) in names {
        if name.ends_with('/') {
            continue;
        }
        let Some(relative) = name.strip_prefix(app_prefix) else {
            continue;
        };
        // 主清单与主程序已经解析过
        if relative == "Info.plist" || relative == executable {
            continue;
        }
        let lower = relative.to_ascii_lowercase();
        let extension = lower.rsplit_once('.').map(|(_, extension)| extension);
        let framework_binary = relative.starts_with("Frameworks/") && is_framework_binary(relative);
        let is_child = framework_binary
            || extension.is_some_and(|extension| CHILD_EXTENSIONS.contains(&extension));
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

/// `Frameworks/Foo.framework/Foo` 形式的框架主程序。
fn is_framework_binary(relative: &str) -> bool {
    let Some(rest) = relative.strip_prefix("Frameworks/") else {
        return false;
    };
    let mut parts = rest.split('/');
    let (Some(directory), Some(binary), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let Some(stem) = directory.strip_suffix(".framework") else {
        return false;
    };
    binary == stem
}

/// 找主 app 的 `Info.plist`，返回（条目下标，`Payload/Foo.app/` 前缀）。
fn main_info_plist<R: std::io::Read + std::io::Seek>(
    archive: &ZipArchive<R>,
) -> Option<(usize, String)> {
    for (index, raw) in archive.file_names_raw().enumerate() {
        let Ok(name) = std::str::from_utf8(raw) else {
            continue;
        };
        let Some(rest) = name.strip_prefix("Payload/") else {
            continue;
        };
        let mut parts = rest.split('/');
        let (Some(directory), Some(file), None) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        if directory.ends_with(".app") && file == "Info.plist" {
            return Some((index, format!("Payload/{directory}/")));
        }
    }
    None
}

fn string_items(value: Option<&Value>) -> Vec<&str> {
    match value {
        Some(Value::Array(items)) => items.iter().filter_map(Value::as_string).collect(),
        Some(Value::String(text)) => vec![text.as_str()],
        _ => Vec::new(),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::kinds::container::app::AppFormat;
    use crate::kinds::container::app::tests::{child_bytes, run, task_for, value_of};
    use clairmap_contracts::ir::{BlockKind, TextOrigin};

    /// 构造一个测试 ipa：二进制 Info.plist、Mach-O 主程序、若干子文件与只列名的资源。
    pub(crate) fn build_ipa() -> Vec<u8> {
        let mut root = plist::Dictionary::new();
        root.insert(
            "CFBundleIdentifier".into(),
            Value::String("com.example.app".into()),
        );
        root.insert(
            "CFBundleDisplayName".into(),
            Value::String("示例应用".into()),
        );
        root.insert(
            "CFBundleShortVersionString".into(),
            Value::String("2.3.4".into()),
        );
        root.insert("CFBundleVersion".into(), Value::String("234".into()));
        root.insert("MinimumOSVersion".into(), Value::String("15.0".into()));
        root.insert("CFBundleExecutable".into(), Value::String("Example".into()));
        let mut url_type = plist::Dictionary::new();
        url_type.insert(
            "CFBundleURLSchemes".into(),
            Value::Array(vec![Value::String("exampleapp".into())]),
        );
        root.insert(
            "CFBundleURLTypes".into(),
            Value::Array(vec![Value::Dictionary(url_type)]),
        );
        root.insert(
            "LSApplicationQueriesSchemes".into(),
            Value::Array(vec![Value::String("weixin".into())]),
        );
        let mut domains = plist::Dictionary::new();
        domains.insert(
            "api.example.com".into(),
            Value::Dictionary(plist::Dictionary::new()),
        );
        let mut ats = plist::Dictionary::new();
        ats.insert("NSAllowsArbitraryLoads".into(), Value::Boolean(true));
        ats.insert("NSExceptionDomains".into(), Value::Dictionary(domains));
        root.insert("NSAppTransportSecurity".into(), Value::Dictionary(ats));
        root.insert(
            "NSCameraUsageDescription".into(),
            Value::String("拍照上传".into()),
        );
        let mut info = Vec::new();
        Value::Dictionary(root)
            .to_writer_binary(&mut info)
            .expect("二进制 plist");

        let macho = macho::tests::build(false);
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, data) in [
            ("Payload/Example.app/Info.plist", info.as_slice()),
            ("Payload/Example.app/Example", macho.as_slice()),
            (
                "Payload/Example.app/embedded.mobileprovision",
                b"profile".as_slice(),
            ),
            (
                "Payload/Example.app/GoogleService-Info.plist",
                b"<plist/>".as_slice(),
            ),
            (
                "Payload/Example.app/main.jsbundle",
                b"console.log(1)".as_slice(),
            ),
            (
                "Payload/Example.app/www/index.html",
                b"<html></html>".as_slice(),
            ),
            ("Payload/Example.app/Assets.car", b"car".as_slice()),
            (
                "Payload/Example.app/Frameworks/Some.framework/Some",
                macho.as_slice(),
            ),
            (
                "Payload/Example.app/Frameworks/Some.framework/Info.plist",
                b"<plist/>".as_slice(),
            ),
        ] {
            use std::io::Write;
            zip.start_file(name, options).expect("start");
            zip.write_all(data).expect("write");
        }
        zip.finish().expect("zip").into_inner()
    }

    // REQ: PRS-014（ipa：Info.plist、Mach-O 字符串与框架、子文件选择）
    #[test]
    fn prs_014_ipa_extracts_info_plist_macho_and_children() {
        let ipa = build_ipa();
        let task = task_for(&ipa);
        let run = run(ipa, AppFormat::Ipa, &task, &[]);
        assert_eq!(run.outcome.status, DoneStatus::Ok);
        assert_eq!(
            value_of(&run, "CFBundleIdentifier"),
            Some("com.example.app")
        );
        assert_eq!(
            value_of(&run, "NSAppTransportSecurity.NSAllowsArbitraryLoads"),
            Some("true")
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
        assert_eq!(meta("ios.bundle_id"), vec!["com.example.app"]);
        assert_eq!(meta("ios.application_name"), vec!["示例应用"]);
        assert_eq!(meta("ios.version_name"), vec!["2.3.4"]);
        assert_eq!(meta("ios.minimum_os"), vec!["15.0"]);
        assert_eq!(meta("ios.url_scheme"), vec!["exampleapp"]);
        assert_eq!(meta("ios.queries_scheme"), vec!["weixin"]);
        assert_eq!(meta("ios.ats.allows_arbitrary_loads"), vec!["true"]);
        assert_eq!(meta("ios.ats.exception_domain"), vec!["api.example.com"]);
        assert_eq!(
            meta("ios.permission_usage"),
            vec!["NSCameraUsageDescription=拍照上传"]
        );
        assert_eq!(meta("ios.encrypted"), vec!["false"]);
        assert_eq!(
            meta("ios.linked_library"),
            vec!["/usr/lib/libSystem.B.dylib"]
        );
        // 字符串段：origin = strings，含 Mach-O 的 URL
        let strings: Vec<&str> = run
            .blocks
            .iter()
            .filter(|block| block.origin == TextOrigin::Strings)
            .map(|block| block.text.as_str())
            .collect();
        assert!(
            strings
                .iter()
                .any(|text| text.contains("https://api.example.com/v1"))
        );
        // 子文件
        for name in [
            "Payload/Example.app/embedded.mobileprovision",
            "Payload/Example.app/GoogleService-Info.plist",
            "Payload/Example.app/main.jsbundle",
            "Payload/Example.app/www/index.html",
            "Payload/Example.app/Frameworks/Some.framework/Some",
        ] {
            assert!(child_bytes(&run, name).is_some(), "{name}");
        }
        assert!(child_bytes(&run, "Payload/Example.app/Example").is_none());
        assert!(child_bytes(&run, "Payload/Example.app/Assets.car").is_none());
        let members: Vec<&str> = run
            .blocks
            .iter()
            .filter_map(|block| match &block.kind {
                BlockKind::Member { .. } => Some(block.text.as_str()),
                _ => None,
            })
            .collect();
        assert!(members.contains(&"Payload/Example.app/Assets.car"));
        assert!(!members.contains(&"Payload/Example.app/Example"));
    }

    // REQ: PRS-014（畸形 ipa 不 panic）
    #[test]
    fn prs_014_malformed_ipa_does_not_panic() {
        let ipa = build_ipa();
        for cut in [0, 1, 4, 10, ipa.len() / 3, ipa.len() / 2, ipa.len() - 1] {
            let task = task_for(&ipa[..cut]);
            let _ = run(ipa[..cut].to_vec(), AppFormat::Ipa, &task, &[]);
        }
    }
}
