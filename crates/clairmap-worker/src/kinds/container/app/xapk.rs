//! xapk / apks 的解析（ADR-0036 D70 第 3 点末尾）：一个 ZIP 里装着多个 apk、一个 `manifest.json`（或 `toc.pb`）与 OBB
//! 等数据。根目录的 `manifest.json` 按键路径输出并汇总分包信息；每个 `.apk` 作为子文件回传（之后各自由 `clairmap.app` 解析）；
//! OBB 与图片只在 `member` 块里列名。`toc.pb` 是 protobuf，本版只识别、不解析（写进报告）。

use std::collections::HashSet;

use clairmap_contracts::worker::DoneStatus;

use crate::frame::{ConnError, IrSink};
use crate::kinds::text::blocks::BlockEmitter;

use crate::kinds::container::app::{
    Acc, emit_json_leaves, emit_member, emit_meta, entry_index, read_entry,
};
use crate::kinds::container::emit::ChildSink;
use crate::kinds::container::input::{BlockSource, SeekableInput};

use super::json;

/// `manifest.json` 的读取上限。
const MAX_MANIFEST: u64 = 16 << 20;

/// 解析一个 xapk / apks。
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
    let mut found = false;
    if let Some(index) = entry_index(&archive, b"manifest.json") {
        found = true;
        match read_entry(&mut archive, index, MAX_MANIFEST) {
            Ok((bytes, truncated)) => {
                if truncated {
                    acc.truncated();
                }
                match json::parse(&bytes) {
                    Some(value) => {
                        let mut path = String::new();
                        emit_json_leaves(
                            emitter,
                            sink,
                            acc,
                            &value,
                            &mut path,
                            "manifest.json",
                            0,
                        )?;
                        emit_manifest_summary(emitter, sink, acc, &value)?;
                    }
                    None => {
                        acc.partial();
                        emit_meta(
                            emitter,
                            sink,
                            acc,
                            "xapk.manifest",
                            "manifest.json 无法解析",
                            "manifest.json",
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
                    "xapk.manifest",
                    "manifest.json 读取失败",
                    "manifest.json",
                )?;
            }
        }
    }
    if entry_index(&archive, b"toc.pb").is_some() {
        found = true;
        emit_meta(
            emitter,
            sink,
            acc,
            "xapk.toc",
            "存在 toc.pb（protobuf，本版只识别，不解析）",
            "toc.pb",
        )?;
    }

    // 每个 .apk 作为子文件；其余条目列名
    let names: Vec<(usize, String)> = archive
        .file_names_raw()
        .enumerate()
        .filter_map(|(index, raw)| Some((index, std::str::from_utf8(raw).ok()?.to_owned())))
        .collect();
    let mut split_files = Vec::new();
    for (index, name) in names {
        if name.ends_with('/') || name == "manifest.json" || name == "toc.pb" {
            continue;
        }
        if name.to_ascii_lowercase().ends_with(".apk") {
            found = true;
            split_files.push(name.clone());
            super::emit_zip_child(&mut archive, index, children, acc)?;
        } else {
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
    for file in split_files {
        emit_meta(emitter, sink, acc, "xapk.split_apk", file, "manifest.json")?;
    }
    if !found {
        acc.partial();
        emit_meta(
            emitter,
            sink,
            acc,
            "xapk.manifest",
            "既没有 manifest.json / toc.pb，也没有 .apk",
            "manifest.json",
        )?;
        return Ok(DoneStatus::Failed);
    }
    Ok(DoneStatus::Ok)
}

/// `manifest.json` 的要点（APK 集合格式的常见键；没有的就不写）。
fn emit_manifest_summary<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
    value: &serde_json::Value,
) -> Result<(), ConnError> {
    let member = "manifest.json";
    for (path, name) in [
        (&["package_name"][..], "xapk.package_name"),
        (&["name"][..], "xapk.name"),
        (&["version_name"][..], "xapk.version_name"),
        (&["version_code"][..], "xapk.version_code"),
        (&["min_sdk_version"][..], "xapk.min_sdk"),
        (&["target_sdk_version"][..], "xapk.target_sdk"),
        (&["xapk_version"][..], "xapk.xapk_version"),
    ] {
        if let Some(text) = json::scalar_text_at(value, path) {
            emit_meta(emitter, sink, acc, name, text, member)?;
        }
    }
    if let Some(permissions) = value.get("permissions").and_then(|v| v.as_array()) {
        for permission in permissions.iter().filter_map(|v| v.as_str()) {
            emit_meta(emitter, sink, acc, "xapk.permission", permission, member)?;
        }
    }
    if let Some(splits) = value.get("split_apks").and_then(|v| v.as_array()) {
        let mut seen = HashSet::new();
        for split in splits {
            if let Some(file) = split.get("file").and_then(|v| v.as_str())
                && seen.insert(file.to_owned())
            {
                emit_meta(emitter, sink, acc, "xapk.split_apk", file, member)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kinds::container::app::AppFormat;
    use crate::kinds::container::app::tests::{child_bytes, run, task_for, value_of};
    use clairmap_contracts::ir::BlockKind;

    fn build_xapk() -> Vec<u8> {
        let manifest = br#"{
            "xapk_version": 2,
            "package_name": "com.example.app",
            "name": "Example",
            "version_code": "42",
            "version_name": "1.2.3",
            "min_sdk_version": "24",
            "target_sdk_version": "33",
            "permissions": ["android.permission.INTERNET"],
            "split_apks": [
                {"file": "com.example.app.apk", "id": "base"},
                {"file": "config.arm64_v8a.apk", "id": "config.arm64_v8a"}
            ]
        }"#;
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, data) in [
            ("manifest.json", manifest.as_slice()),
            ("com.example.app.apk", b"PK\x03\x04apk".as_slice()),
            ("config.arm64_v8a.apk", b"PK\x03\x04split".as_slice()),
            (
                "Android/obb/com.example.app/main.1.com.example.app.obb",
                b"obb".as_slice(),
            ),
        ] {
            use std::io::Write;
            zip.start_file(name, options).expect("start");
            zip.write_all(data).expect("write");
        }
        zip.finish().expect("zip").into_inner()
    }

    // REQ: PRS-014（xapk：manifest.json 键路径与汇总、每个 apk 回传、OBB 只列名）
    #[test]
    fn prs_014_xapk_extracts_manifest_and_apk_children() {
        let xapk = build_xapk();
        let task = task_for(&xapk);
        let run = run(xapk, AppFormat::Xapk, &task, &[]);
        assert_eq!(run.outcome.status, DoneStatus::Ok);
        assert_eq!(value_of(&run, "package_name"), Some("com.example.app"));
        assert_eq!(
            value_of(&run, "split_apks[0].file"),
            Some("com.example.app.apk")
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
        assert_eq!(meta("xapk.package_name"), vec!["com.example.app"]);
        assert_eq!(meta("xapk.version_name"), vec!["1.2.3"]);
        assert_eq!(meta("xapk.version_code"), vec!["42"]);
        assert_eq!(meta("xapk.permission"), vec!["android.permission.INTERNET"]);
        let splits: Vec<&str> = meta("xapk.split_apk");
        assert!(splits.contains(&"com.example.app.apk"));
        assert!(splits.contains(&"config.arm64_v8a.apk"));
        assert!(child_bytes(&run, "com.example.app.apk").is_some());
        assert!(child_bytes(&run, "config.arm64_v8a.apk").is_some());
        let members: Vec<&str> = run
            .blocks
            .iter()
            .filter_map(|block| match &block.kind {
                BlockKind::Member { .. } => Some(block.text.as_str()),
                _ => None,
            })
            .collect();
        assert!(members.contains(&"Android/obb/com.example.app/main.1.com.example.app.obb"));
    }

    // REQ: PRS-014（畸形 xapk 不 panic）
    #[test]
    fn prs_014_malformed_xapk_does_not_panic() {
        let xapk = build_xapk();
        for cut in [0, 1, 4, 8, xapk.len() / 2, xapk.len() - 1] {
            let task = task_for(&xapk[..cut]);
            let _ = run(xapk[..cut].to_vec(), AppFormat::Xapk, &task, &[]);
        }
    }
}
