//! `Zone.Identifier` 下载来源（ING-008，D31，红线 2 的唯一例外）：导入时读原始字节、解析 `ZoneId`、`ReferrerUrl`、
//! `HostUrl`，写进出处；用户没填来源时取 `HostUrl` 作为“自动来源”（库里 `source` 仍是 NULL）。
//!
//! - 与平台无关的部分（解析结果写库、报告里的自动来源、没有数据流时字段为空、`Debug` 不输出 URL）在所有平台运行；
//! - 需要 NTFS 备用数据流的用例只在 Windows 上运行：用 `std::fs` 写 `<路径>:Zone.Identifier`，内容与浏览器写入的格式一致；
//!   临时目录所在卷不支持备用数据流（非 NTFS）时说明原因并跳过；
//! - 解析函数自身的口径（三种编码、整体忽略的各种情形、清洗与限长）在 `clairmap-platform` 的测试里逐项覆盖，
//!   这里只验证它们接进了导入路径。
//!
//! 所有网址都是 RFC 2606 / 6761 保留名（`example.test`），测试里没有任何访问网络的代码。

use std::collections::BTreeMap;

use base64::prelude::{BASE64_STANDARD, Engine as _};
use clairmap_contracts::ingest::{
    DocProvenanceParams, DuplicatePolicy, ImportReport, ProvenanceEntry, codes,
};
use zeroize::Zeroizing;

use super::fixture::Tree;
use super::pipeline::{import, request_for};
use crate::modules::ingest::file::ZoneMeta;
use crate::modules::ingest::test_support::{TestProject, ids_of, write_tx};
use crate::modules::ingest::{
    ContentContext, FileOrigin, ImportRequest, ProvenanceKind, document_provenance, file_item_ids,
    prepare_bytes, record_content, store,
};
use crate::modules::project::ProjectSession;

/// 浏览器写入的典型内容（CRLF 换行）。
const BROWSER_ZONE: &str = "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=https://example.test/page\r\nHostUrl=https://example.test/file.zip\r\n";
/// 可能含令牌的下载地址里的令牌：只准出现在加密库与命令结果里。
const TOKEN: &str = "SECRET-ZONE-TOKEN-91c7";

/// 一个文档的全部出处，首次出现在前。
fn provenance_of(session: &ProjectSession, document_id: &str) -> Vec<ProvenanceEntry> {
    document_provenance(
        session,
        &DocProvenanceParams {
            document: document_id.to_string(),
            project: None,
            limit: None,
            offset: None,
        },
    )
    .expect("出处")
    .provenance
}

/// 导入后，报告里每个文件（以文件名为键）对应的出处。
fn import_entries(
    project: &TestProject,
    request: &ImportRequest,
) -> (ImportReport, BTreeMap<String, ProvenanceEntry>) {
    let report = import(&project.session, request).report;
    let mut entries = BTreeMap::new();
    for item in &report.items {
        let (Some(document), Some(provenance)) = (&item.document_id, &item.provenance_id) else {
            continue;
        };
        let entry = provenance_of(&project.session, document)
            .into_iter()
            .find(|entry| &entry.provenance_id == provenance)
            .expect("条目对应的出处");
        entries.insert(entry.file_name.clone().expect("文件名"), entry);
    }
    (report, entries)
}

/// 库里这条出处的原始行（看 `source` 是不是 NULL）。
fn stored_row(project: &TestProject, provenance_id: &str) -> store::ProvenanceRow {
    project
        .session
        .db
        .read(|view| store::find_provenance(view, provenance_id))
        .expect("查询")
        .expect("有出处")
}

fn decoded(text: Option<&String>) -> Vec<u8> {
    BASE64_STANDARD
        .decode(text.expect("有原始数据"))
        .expect("Base64")
}

// ---------------------------------------------------------------------------------------------
// 所有平台：解析结果写库、报告里的自动来源
// ---------------------------------------------------------------------------------------------

/// 一条出处里与 Zone.Identifier 有关的输入。
struct Zone<'a> {
    raw: &'a [u8],
    id: Option<u32>,
    origin_url: Option<&'a str>,
    referrer_url: Option<&'a str>,
}

/// 把一份内容连同给定的 Zone 信息记成一条文件出处，返回（文档 ID，出处 ID）。
fn record_with_zone(
    session: &ProjectSession,
    name: &str,
    source: Option<&str>,
    zone: Option<&Zone<'_>>,
) -> (String, String) {
    const BATCH: &str = "0190bbbb-0000-7000-8000-0000000000b2";
    let prepared = prepare_bytes(session, format!("content of {name}").as_bytes()).expect("准备");
    let abs = format!(r"D:\下载\{name}");
    let item = file_item_ids(&ids_of(session), BATCH, abs.as_bytes()).expect("ID");
    write_tx(session, |tx| {
        record_content(
            tx,
            &prepared,
            &ContentContext {
                on_duplicate: DuplicatePolicy::Append,
                source,
                kind: ProvenanceKind::File {
                    batch_id: BATCH,
                    ordinal: 0,
                    origin: FileOrigin {
                        provenance_id: &item.provenance_id,
                        method: codes::method::FOLDER,
                        parent_document_id: None,
                        relation: None,
                        abs_path: &abs,
                        path_raw: None,
                        rel_path: Some(name),
                        file_name: name,
                        size: Some(prepared.size),
                        modified_ms: Some(1_764_000_000_000),
                        created_ms: None,
                        zone_raw: zone.map(|zone| zone.raw),
                        origin_url: zone.and_then(|zone| zone.origin_url),
                        referrer_url: zone.and_then(|zone| zone.referrer_url),
                        zone_id: zone.and_then(|zone| zone.id),
                    },
                },
            },
        )
    });
    (prepared.document_id, item.provenance_id)
}

// REQ: ING-008
#[test]
fn ing_008_parsed_zone_fields_are_stored_and_the_report_derives_the_automatic_source() {
    let project = TestProject::new();
    let session = &project.session;
    let zone = Zone {
        raw: BROWSER_ZONE.as_bytes(),
        id: Some(3),
        origin_url: Some("https://example.test/file.zip"),
        referrer_url: Some("https://example.test/page"),
    };

    // 没填来源：库里 source 是 NULL，展示取下载地址并标注自动。
    let (document, provenance) = record_with_zone(session, "auto.zip", None, Some(&zone));
    let row = stored_row(&project, &provenance);
    assert!(row.source.is_none(), "库里的来源保持 NULL");
    assert_eq!(row.zone_id, Some(3));
    assert_eq!(
        row.origin_url.as_deref(),
        Some("https://example.test/file.zip")
    );
    assert_eq!(
        row.referrer_url.as_deref(),
        Some("https://example.test/page")
    );
    assert_eq!(row.zone_raw.as_deref(), Some(BROWSER_ZONE.as_bytes()));
    let entry = &provenance_of(session, &document)[0];
    assert_eq!(
        entry.source.as_deref(),
        Some("https://example.test/file.zip")
    );
    assert!(entry.source_auto, "取自下载地址的来源是自动的");
    assert_eq!(
        entry.origin_url.as_deref(),
        Some("https://example.test/file.zip")
    );
    assert_eq!(
        entry.referrer_url.as_deref(),
        Some("https://example.test/page")
    );
    assert_eq!(entry.zone_id, Some(3));
    assert_eq!(
        decoded(entry.zone_raw_b64.as_ref()),
        BROWSER_ZONE.as_bytes()
    );

    // 用户填了来源：以用户的为准，不是自动；下载地址照样记录。
    let (document, provenance) =
        record_with_zone(session, "given.zip", Some("客户邮件"), Some(&zone));
    assert_eq!(
        stored_row(&project, &provenance).source.as_deref(),
        Some("客户邮件")
    );
    let entry = &provenance_of(session, &document)[0];
    assert_eq!(entry.source.as_deref(), Some("客户邮件"));
    assert!(!entry.source_auto);
    assert_eq!(
        entry.origin_url.as_deref(),
        Some("https://example.test/file.zip")
    );

    // 只有原始字节（格式异常，解析整体忽略）：解析字段全空，没有自动来源，原始字节照存。
    let junk = Zone {
        raw: b"[ZoneTransfer]\r\nZoneId=abc\r\nHostUrl=https://example.test/x\r\n",
        id: None,
        origin_url: None,
        referrer_url: None,
    };
    let (document, _) = record_with_zone(session, "junk.zip", None, Some(&junk));
    let entry = &provenance_of(session, &document)[0];
    assert!(entry.source.is_none() && !entry.source_auto);
    assert!(entry.origin_url.is_none() && entry.referrer_url.is_none() && entry.zone_id.is_none());
    assert_eq!(decoded(entry.zone_raw_b64.as_ref()), junk.raw);

    // 只有 HostUrl（没有 ZoneId 与引用页）也可以。
    let host_only = Zone {
        raw: b"[ZoneTransfer]\r\nHostUrl=about:internet\r\n",
        id: None,
        origin_url: Some("about:internet"),
        referrer_url: None,
    };
    let (document, _) = record_with_zone(session, "host-only.zip", None, Some(&host_only));
    let entry = &provenance_of(session, &document)[0];
    assert_eq!(entry.source.as_deref(), Some("about:internet"));
    assert!(entry.source_auto && entry.zone_id.is_none() && entry.referrer_url.is_none());
}

// REQ: ING-008
#[test]
fn ing_008_a_file_without_the_stream_has_empty_zone_fields_and_no_automatic_source() {
    let project = TestProject::new();
    let tree = Tree::new();
    tree.write("local.txt", b"made on this machine");
    let (report, entries) = import_entries(&project, &request_for(&[tree.plain()]));
    assert_eq!(report.counts.imported, 1);
    let entry = &entries["local.txt"];
    assert!(entry.zone_id.is_none() && entry.origin_url.is_none() && entry.referrer_url.is_none());
    assert!(entry.zone_raw_b64.is_none());
    assert!(entry.source.is_none() && !entry.source_auto);
    let row = stored_row(&project, &entry.provenance_id);
    assert!(row.source.is_none() && row.zone_raw.is_none());
}

// REQ: ING-008
#[test]
fn ing_008_debug_output_of_parsed_zone_data_never_contains_urls() {
    let meta = ZoneMeta {
        zone_id: Some(3),
        origin_url: Some(Zeroizing::new(format!(
            "https://example.test/file.zip?token={TOKEN}"
        ))),
        referrer_url: Some(Zeroizing::new(format!(
            "https://example.test/page?sig={TOKEN}"
        ))),
    };
    let text = format!("{meta:?}");
    for fragment in [TOKEN, "example.test", "https", "token=", "sig="] {
        assert!(!text.contains(fragment), "{fragment}：{text}");
    }
    assert!(text.contains("zone_id") && text.contains("has_origin_url"));
    let info = clairmap_platform::source::parse_zone_identifier(
        format!("[ZoneTransfer]\r\nHostUrl=https://example.test/?t={TOKEN}\r\n").as_bytes(),
    )
    .expect("解析");
    assert!(!format!("{info:?}").contains(TOKEN));
}

// ---------------------------------------------------------------------------------------------
// 只在 Windows：真实的 NTFS 备用数据流
// ---------------------------------------------------------------------------------------------

#[cfg(windows)]
mod windows {
    use std::fs;
    use std::path::Path;
    use std::sync::Mutex;

    use clairmap_platform::source::{ZONE_STREAM_MAX, ZONE_VALUE_MAX, is_hostile_char};

    use super::super::fixture::skip;
    use super::super::pipeline::try_import;
    use super::*;
    use crate::modules::audit::list_events;
    use crate::modules::ingest::run_import;

    /// 写 `<路径>:Zone.Identifier` 数据流；卷不支持备用数据流（非 NTFS）时返回 `false`。
    fn write_zone(path: &Path, content: &[u8]) -> bool {
        let mut stream = path.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        fs::write(&stream, content).is_ok()
    }

    fn utf16le_bom(text: &str) -> Vec<u8> {
        let mut bytes = vec![0xFF, 0xFE];
        for unit in text.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes
    }

    fn utf8_bom(text: &str) -> Vec<u8> {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(text.as_bytes());
        bytes
    }

    // REQ: ING-008
    #[test]
    fn ing_008_a_browser_written_stream_fills_zone_id_origin_and_referrer_and_the_source_is_automatic()
     {
        let project = TestProject::new();
        let tree = Tree::new();
        let path = tree.write("download.zip", b"payload");
        if !write_zone(&path, BROWSER_ZONE.as_bytes()) {
            return skip("非 NTFS 卷，没有备用数据流");
        }
        let (report, entries) = import_entries(&project, &request_for(&[tree.plain()]));
        assert_eq!(report.counts.imported, 1);
        let entry = &entries["download.zip"];
        assert_eq!(entry.zone_id, Some(3));
        assert_eq!(
            entry.origin_url.as_deref(),
            Some("https://example.test/file.zip")
        );
        assert_eq!(
            entry.referrer_url.as_deref(),
            Some("https://example.test/page")
        );
        assert_eq!(
            entry.source.as_deref(),
            Some("https://example.test/file.zip"),
            "没填来源时取 HostUrl"
        );
        assert!(entry.source_auto);
        assert_eq!(
            decoded(entry.zone_raw_b64.as_ref()),
            BROWSER_ZONE.as_bytes(),
            "原始字节原样保存"
        );
        let row = stored_row(&project, &entry.provenance_id);
        assert!(row.source.is_none(), "库里的来源保持 NULL");
        assert_eq!(row.zone_raw.as_deref(), Some(BROWSER_ZONE.as_bytes()));
    }

    // REQ: ING-008
    #[test]
    fn ing_008_utf8_bom_and_utf16le_bom_streams_parse_like_plain_utf8() {
        let project = TestProject::new();
        let tree = Tree::new();
        let streams = [
            ("plain.bin", BROWSER_ZONE.as_bytes().to_vec()),
            ("utf8-bom.bin", utf8_bom(BROWSER_ZONE)),
            ("utf16le-bom.bin", utf16le_bom(BROWSER_ZONE)),
        ];
        for (name, stream) in &streams {
            let path = tree.write(name, format!("content of {name}").as_bytes());
            if !write_zone(&path, stream) {
                return skip("非 NTFS 卷，没有备用数据流");
            }
        }
        let (report, entries) = import_entries(&project, &request_for(&[tree.plain()]));
        assert_eq!(report.counts.imported, 3);
        for (name, stream) in &streams {
            let entry = &entries[*name];
            assert_eq!(entry.zone_id, Some(3), "{name}");
            assert_eq!(
                entry.origin_url.as_deref(),
                Some("https://example.test/file.zip"),
                "{name}"
            );
            assert_eq!(
                entry.referrer_url.as_deref(),
                Some("https://example.test/page"),
                "{name}"
            );
            assert!(entry.source_auto, "{name}");
            assert_eq!(&decoded(entry.zone_raw_b64.as_ref()), stream, "{name}");
        }
    }

    // REQ: ING-008
    #[test]
    fn ing_008_control_bidi_and_zero_width_characters_are_stripped_from_the_stored_urls_but_kept_in_the_raw_bytes()
     {
        let project = TestProject::new();
        let tree = Tree::new();
        let path = tree.write("hostile.zip", b"payload");
        // ESC、BEL、C1（U+0085、U+009F）、右到左覆盖、双向隔离、零宽空格与连接符、BOM 字符。
        let host =
            "https://ex\u{202E}am\u{200B}ple.test/\u{7}fi\u{85}le\u{9f}.zip\u{2066}?a=1\u{FEFF}";
        let referrer = "https://example.test/\u{1b}[31mpage\u{200D}";
        let stream =
            format!("[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl={referrer}\r\nHostUrl={host}\r\n");
        if !write_zone(&path, stream.as_bytes()) {
            return skip("非 NTFS 卷，没有备用数据流");
        }
        let (_, entries) = import_entries(&project, &request_for(&[tree.plain()]));
        let entry = &entries["hostile.zip"];
        assert_eq!(
            entry.origin_url.as_deref(),
            Some("https://example.test/file.zip?a=1")
        );
        assert_eq!(
            entry.referrer_url.as_deref(),
            Some("https://example.test/[31mpage")
        );
        for text in [&entry.origin_url, &entry.referrer_url, &entry.source] {
            let text = text.as_deref().expect("有值");
            assert!(
                !text.chars().any(is_hostile_char),
                "剔除了控制、双向与零宽字符：{text:?}"
            );
        }
        // 证据：原始字节一字不改，敌意字符还在里面。
        let raw = decoded(entry.zone_raw_b64.as_ref());
        assert_eq!(raw, stream.as_bytes());
        assert!(raw.windows(3).any(|window| window == "\u{202E}".as_bytes()));
    }

    // REQ: ING-008
    #[test]
    fn ing_008_values_longer_than_2048_characters_are_cut() {
        let project = TestProject::new();
        let tree = Tree::new();
        let path = tree.write("long.zip", b"payload");
        let long_host = format!("https://example.test/{}", "a".repeat(3000));
        let stream = format!(
            "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=https://example.test/page\r\nHostUrl={long_host}\r\n"
        );
        assert!(stream.len() < ZONE_STREAM_MAX, "整个数据流在 4096 字节之内");
        if !write_zone(&path, stream.as_bytes()) {
            return skip("非 NTFS 卷，没有备用数据流");
        }
        let (_, entries) = import_entries(&project, &request_for(&[tree.plain()]));
        let entry = &entries["long.zip"];
        let origin = entry.origin_url.as_deref().expect("HostUrl");
        assert_eq!(origin.chars().count(), ZONE_VALUE_MAX);
        assert!(origin.starts_with("https://example.test/aaa"));
        assert_eq!(entry.source.as_deref(), Some(origin), "自动来源同样被截断");
        assert_eq!(
            decoded(entry.zone_raw_b64.as_ref()),
            stream.as_bytes(),
            "原始字节不截断（上限是 4096 字节）"
        );
    }

    // REQ: ING-008
    #[test]
    fn ing_008_a_malformed_stream_leaves_the_parsed_fields_empty_but_keeps_the_raw_bytes() {
        let project = TestProject::new();
        let tree = Tree::new();
        let host = "HostUrl=https://example.test/file.zip";
        let mut utf16be = vec![0xFE, 0xFF];
        for unit in format!("[ZoneTransfer]\r\nZoneId=3\r\n{host}\r\n").encode_utf16() {
            utf16be.extend_from_slice(&unit.to_be_bytes());
        }
        let cases: Vec<(&str, Vec<u8>)> = vec![
            (
                "zone-id-not-a-number.bin",
                format!("[ZoneTransfer]\r\nZoneId=abc\r\n{host}\r\n").into_bytes(),
            ),
            (
                "no-section-header.bin",
                format!("ZoneId=3\r\n{host}\r\n").into_bytes(),
            ),
            (
                "contains-nul.bin",
                format!("[ZoneTransfer]\r\nZoneId=3\0\r\n{host}\r\n").into_bytes(),
            ),
            (
                "duplicate-key.bin",
                format!("[ZoneTransfer]\r\nZoneId=3\r\n{host}\r\n{host}2\r\n").into_bytes(),
            ),
            (
                "stray-line.bin",
                format!("[ZoneTransfer]\r\nZoneId=3\r\nnot a pair\r\n{host}\r\n").into_bytes(),
            ),
            (
                "invalid-utf8.bin",
                b"[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https://example.test/\xC3\x28\r\n".to_vec(),
            ),
            ("utf16be.bin", utf16be),
            // 无 BOM 的 UTF-16LE：字节里全是 NUL。
            ("utf16-without-bom.bin", {
                let mut bytes = Vec::new();
                for unit in format!("[ZoneTransfer]\r\nZoneId=3\r\n{host}\r\n").encode_utf16() {
                    bytes.extend_from_slice(&unit.to_le_bytes());
                }
                bytes
            }),
        ];
        for (name, stream) in &cases {
            let path = tree.write(name, format!("content of {name}").as_bytes());
            if !write_zone(&path, stream) {
                return skip("非 NTFS 卷，没有备用数据流");
            }
        }
        let (report, entries) = import_entries(&project, &request_for(&[tree.plain()]));
        assert_eq!(report.counts.imported, cases.len() as u64);
        for (name, stream) in &cases {
            let entry = &entries[*name];
            assert!(
                entry.zone_id.is_none()
                    && entry.origin_url.is_none()
                    && entry.referrer_url.is_none(),
                "{name}：格式异常整体忽略"
            );
            assert!(entry.source.is_none() && !entry.source_auto, "{name}");
            assert_eq!(
                &decoded(entry.zone_raw_b64.as_ref()),
                stream,
                "{name}：原始字节仍在"
            );
        }
    }

    // REQ: ING-008
    #[test]
    fn ing_008_a_source_given_by_the_user_is_not_replaced_by_the_download_address() {
        let project = TestProject::new();
        let tree = Tree::new();
        let path = tree.write("download.zip", b"payload");
        if !write_zone(&path, BROWSER_ZONE.as_bytes()) {
            return skip("非 NTFS 卷，没有备用数据流");
        }
        let mut request = request_for(&[tree.plain()]);
        request.params.source = Some("客户 IT 邮件".to_string());
        let (_, entries) = import_entries(&project, &request);
        let entry = &entries["download.zip"];
        assert_eq!(entry.source.as_deref(), Some("客户 IT 邮件"));
        assert!(!entry.source_auto, "用户填的来源不是自动的");
        assert_eq!(
            entry.origin_url.as_deref(),
            Some("https://example.test/file.zip"),
            "下载地址照样记录"
        );
        assert_eq!(
            stored_row(&project, &entry.provenance_id).source.as_deref(),
            Some("客户 IT 邮件")
        );
    }

    // REQ: ING-008
    #[test]
    fn ing_008_the_same_content_downloaded_from_two_places_keeps_each_files_own_origin() {
        let project = TestProject::new();
        let tree = Tree::new();
        for (name, host) in [("a.bin", "first"), ("b.bin", "second")] {
            let path = tree.write(name, b"identical bytes");
            let stream = format!(
                "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https://{host}.example.test/file.bin\r\n"
            );
            if !write_zone(&path, stream.as_bytes()) {
                return skip("非 NTFS 卷，没有备用数据流");
            }
        }
        let (report, entries) = import_entries(&project, &request_for(&[tree.plain()]));
        assert_eq!(report.counts.imported, 1);
        assert_eq!(report.counts.duplicate, 1);
        assert_eq!(
            entries["a.bin"].origin_url.as_deref(),
            Some("https://first.example.test/file.bin")
        );
        assert_eq!(
            entries["b.bin"].origin_url.as_deref(),
            Some("https://second.example.test/file.bin")
        );
        assert_eq!(entries["a.bin"].source, entries["a.bin"].origin_url);
        assert_eq!(entries["b.bin"].source, entries["b.bin"].origin_url);
    }

    // REQ: ING-008
    #[test]
    fn ing_008_download_urls_never_reach_audit_progress_the_report_errors_or_plaintext_files() {
        let project = TestProject::new();
        let tree = Tree::new();
        let path = tree.write("download.zip", b"payload");
        let stream = format!(
            "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=https://example.test/page?sig={TOKEN}\r\nHostUrl=https://example.test/file.zip?token={TOKEN}\r\n"
        );
        if !write_zone(&path, stream.as_bytes()) {
            return skip("非 NTFS 卷，没有备用数据流");
        }
        let missing = tree.plain().join("not-there");
        let seen = Mutex::new(String::new());
        let outcome = run_import(
            &project.session,
            &request_for(&[tree.plain(), missing.as_path()]),
            &|event| seen.lock().expect("锁").push_str(&format!("{event:?}")),
        )
        .expect("导入");
        assert!(outcome.is_partial(), "缺失的根算失败条目");
        let error = try_import(&project.session, &request_for(&[missing.as_path()]))
            .expect_err("全部根都不存在");

        let events = list_events(&project.session.db).expect("事件");
        let outputs = [
            ("审计事件", format!("{events:?}")),
            ("进度事件", seen.lock().expect("锁").clone()),
            (
                "导入报告",
                serde_json::to_string(&outcome.report).expect("序列化"),
            ),
            ("导入报告（Debug）", format!("{:?}", outcome.report)),
            ("错误", format!("{error} {error:?}")),
        ];
        for (label, text) in &outputs {
            for fragment in [TOKEN, "example.test", "file.zip", "token=", "sig="] {
                assert!(!text.contains(fragment), "{label} 里有 {fragment}：{text}");
            }
        }

        // 数据目录与密钥目录的所有文件里都没有下载地址（库与对象都是密文）。
        let mut scanned = 0;
        for root in [project.env.data_dir(), project.env.key_dir()] {
            scan(&root, &mut |file, bytes| {
                scanned += 1;
                for needle in [TOKEN, "example.test/file.zip"] {
                    assert!(
                        !bytes
                            .windows(needle.len())
                            .any(|window| window == needle.as_bytes()),
                        "{} 里有明文下载地址",
                        file.display()
                    );
                }
            });
        }
        assert!(scanned > 3, "至少扫到库、密钥与对象文件：{scanned}");

        // 导入确实把它存进了加密库：命令结果里查得到。
        let report = &outcome.report;
        let item = report
            .items
            .iter()
            .find(|item| item.provenance_id.is_some())
            .expect("导入的条目");
        let entries = provenance_of(&project.session, item.document_id.as_deref().expect("文档"));
        assert!(
            entries[0]
                .origin_url
                .as_deref()
                .is_some_and(|url| url.contains(TOKEN))
        );
    }

    fn scan(dir: &Path, visit: &mut dyn FnMut(&Path, &[u8])) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                scan(&path, visit);
            } else if let Ok(bytes) = fs::read(&path) {
                visit(&path, &bytes);
            }
        }
    }
}
