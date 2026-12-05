//! 出处类型的 `Debug` 不输出路径、名称、来源与 URL（VLT-03，红线 1，ADR-0032 第 2 条；ING-008）。
//!
//! 导入把资料里的路径、文件名、来源说明、`Zone.Identifier` 的下载地址与原始字节借进 `FileOrigin`，再经 `ProvenanceKind`、
//! `ContentContext` 传给事务；读出出处时是 `ProvenanceRow`。`{:?}`、`dbg!`、`assert_eq!` 失败信息与 `expect` 的错误都会带出
//! `Debug`，所以这些类型的 `Debug` 手写，只输出 ID、序号、方法码、数值与长度、有无。
//!
//! 下面的“令牌”都是测试里造的字符串，网址是保留名（`example.test`），没有任何访问网络的代码。

use std::panic::{AssertUnwindSafe, catch_unwind};

use clairmap_contracts::ingest::{DuplicatePolicy, codes};

use crate::modules::ingest::test_support::{TestProject, ids_of, write_tx};
use crate::modules::ingest::{
    ContentContext, FileOrigin, ProvenanceKind, file_item_ids, prepare_bytes, record_content, store,
};

/// 令牌：只准出现在加密库里，不准出现在任何 `Debug` 输出里。
const SECRET: &str = "SECRET-TOKEN-5d1e";
const PATH: &str = r"D:\客户资料\SECRET-DIR-3f9a\合同-SECRET-NAME.docx";
const NAME: &str = "合同-SECRET-NAME.docx";
const REL: &str = "SECRET-DIR-3f9a/合同-SECRET-NAME.docx";
const SOURCE: &str = "邮件附件 SECRET-SOURCE-77b0";
const ORIGIN_URL: &str = "https://example.test/dl?sig=SECRET-TOKEN-5d1e";
const REFERRER_URL: &str = "https://example.test/page?ticket=SECRET-TOKEN-5d1e";
const ZONE_RAW: &[u8] =
    b"[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https://example.test/dl?sig=SECRET-TOKEN-5d1e\r\n";
const PATH_RAW: &[u8] = &[0x53, 0x45, 0x43, 0x52, 0x45, 0x54, 0xFF, 0xFE];

/// 断言一段 `Debug` 输出里没有任何敏感内容：令牌、路径、名称、来源、URL，以及原始字节的十进制与十六进制写法。
fn assert_redacted(shown: &str) {
    for needle in [
        SECRET,
        "SECRET",
        "example.test",
        "https",
        "客户资料",
        "合同",
        "docx",
        "邮件",
        "ZoneTransfer",
        "HostUrl",
        r"D:\",
        // 原始字节的 `[91, 90, ...]` 写法：`[ZoneTransfer]` 的前几个字节与 PATH_RAW 的前几个字节
        "91, 90, 111",
        "83, 69, 67, 82, 69, 84",
    ] {
        assert!(!shown.contains(needle), "输出里不应有 {needle:?}：{shown}");
    }
}

/// 一个失败的结果。经函数返回，免得 clippy 把字面量 `Err(..).expect(..)` 当作可简化的写法。
fn failing(row: store::ProvenanceRow) -> Result<(), Box<store::ProvenanceRow>> {
    Err(Box::new(row))
}

fn sample_origin(provenance_id: &str) -> FileOrigin<'_> {
    FileOrigin {
        provenance_id,
        method: codes::method::FOLDER,
        parent_document_id: None,
        relation: None,
        abs_path: PATH,
        path_raw: Some(PATH_RAW),
        rel_path: Some(REL),
        file_name: NAME,
        size: Some(4096),
        modified_ms: Some(1_764_000_000_000),
        created_ms: Some(1_763_000_000_000),
        zone_raw: Some(ZONE_RAW),
        origin_url: Some(ORIGIN_URL),
        referrer_url: Some(REFERRER_URL),
        zone_id: Some(3),
    }
}

// REQ: ING-008
#[test]
fn ing_008_debug_of_file_origin_provenance_kind_and_context_has_ids_and_lengths_but_no_content() {
    let provenance_id = format!("prv_{}", "ab".repeat(16));
    let origin = sample_origin(&provenance_id);
    let kind = ProvenanceKind::File {
        batch_id: "0190bbbb-0000-7000-8000-0000000000b2",
        ordinal: 7,
        origin,
    };
    let context = ContentContext {
        on_duplicate: DuplicatePolicy::Append,
        source: Some(SOURCE),
        kind,
    };

    for shown in [
        format!("{origin:?}"),
        format!("{origin:#?}"),
        format!("{kind:?}"),
        format!("{kind:#?}"),
        format!("{context:?}"),
        format!("{context:#?}"),
    ] {
        assert_redacted(&shown);
    }

    // 仍有用：ID、方法码、序号、数值、长度与有无都在
    let shown = format!("{context:?}");
    for wanted in [
        provenance_id.as_str(),
        "folder",
        "ordinal: 7",
        "0190bbbb-0000-7000-8000-0000000000b2",
        "size: Some(4096)",
        "zone_id: Some(3)",
        "path_raw_bytes: Some(8)",
        &format!("zone_raw_bytes: Some({})", ZONE_RAW.len()),
        &format!("origin_url_chars: Some({})", ORIGIN_URL.chars().count()),
        &format!("abs_path_chars: {}", PATH.chars().count()),
        &format!("source_chars: Some({})", SOURCE.chars().count()),
    ] {
        assert!(shown.contains(wanted), "缺少 {wanted:?}：{shown}");
    }

    // 没有的字段显示 None，不会因为脱敏而丢掉“有无”
    let bare = FileOrigin {
        path_raw: None,
        rel_path: None,
        zone_raw: None,
        origin_url: None,
        referrer_url: None,
        zone_id: None,
        ..origin
    };
    let shown = format!("{bare:?}");
    assert!(shown.contains("path_raw_bytes: None"), "{shown}");
    assert!(shown.contains("origin_url_chars: None"), "{shown}");
    assert!(shown.contains("zone_raw_bytes: None"), "{shown}");
    assert_redacted(&shown);
}

// REQ: ING-008
#[test]
fn ing_008_debug_of_a_note_kind_shows_the_id_and_never_the_project_id_key() {
    let project = TestProject::new();
    let ids = ids_of(&project.session);
    let note_id = "0190cccc-0000-7000-8000-0000000000c3";
    let kind = ProvenanceKind::Note { note_id, ids: &ids };
    let context = ContentContext {
        on_duplicate: DuplicatePolicy::Remind,
        source: Some(SOURCE),
        kind,
    };
    let shown = format!("{context:?} {kind:?}");
    assert!(shown.contains(note_id), "{shown}");
    assert!(shown.contains("source_chars: Some("), "{shown}");
    assert_redacted(&shown);
}

// REQ: ING-008
#[test]
fn ing_008_debug_of_a_stored_provenance_row_and_an_assert_eq_failure_never_carry_content() {
    // 经真实的写入与读出得到的出处行：路径、名称、来源、URL 与原始字节都带着令牌
    let project = TestProject::new();
    let session = &project.session;
    const BATCH: &str = "0190bbbb-0000-7000-8000-0000000000b2";
    let prepared = prepare_bytes(session, b"content for the redaction test").expect("准备");
    let item = file_item_ids(&ids_of(session), BATCH, PATH.as_bytes()).expect("ID");
    write_tx(session, |tx| {
        record_content(
            tx,
            &prepared,
            &ContentContext {
                on_duplicate: DuplicatePolicy::Append,
                source: Some(SOURCE),
                kind: ProvenanceKind::File {
                    batch_id: BATCH,
                    ordinal: 3,
                    origin: sample_origin(&item.provenance_id),
                },
            },
        )
    });
    let row = session
        .db
        .read(|view| store::find_provenance(view, &item.provenance_id))
        .expect("查询")
        .expect("有出处");
    // 令牌确实存进了库（测试自身有效：脱敏的是 Debug，不是数据）
    assert_eq!(row.origin_url.as_deref(), Some(ORIGIN_URL));
    assert_eq!(row.zone_raw.as_deref(), Some(ZONE_RAW));
    assert_eq!(row.abs_path.as_deref(), Some(PATH));

    let shown = format!("{row:?}");
    assert_redacted(&shown);
    assert_redacted(&format!("{row:#?}"));
    for wanted in [
        item.provenance_id.as_str(),
        BATCH,
        "ordinal: 3",
        "zone_id: Some(3)",
        &format!("zone_raw_bytes: Some({})", ZONE_RAW.len()),
        &format!("origin_url_chars: Some({})", ORIGIN_URL.chars().count()),
        &format!("abs_path_chars: Some({})", PATH.chars().count()),
    ] {
        assert!(shown.contains(wanted), "缺少 {wanted:?}：{shown}");
    }

    // `assert_eq!` 失败信息带出两边的 `Debug`：不得带出令牌与路径
    let mut other = row.clone();
    other.ordinal += 1;
    let panic = catch_unwind(AssertUnwindSafe(|| assert_eq!(row, other)))
        .expect_err("两行不相等，断言应当失败");
    let message = panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| panic.downcast_ref::<&str>().copied())
        .expect("断言失败的消息是字符串");
    assert!(message.contains("ProvenanceRow"), "{message}");
    assert_redacted(message);

    // `Result::expect` 的错误信息同样如此（包一层 Err 来取它的 Debug 输出）
    let failed = failing(row);
    let panic = catch_unwind(AssertUnwindSafe(|| failed.expect("应当成功")))
        .expect_err("Err 上的 expect 应当 panic");
    let message = panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .expect("expect 的消息是字符串");
    assert_redacted(message);
}

// REQ: ING-008
#[test]
fn ing_008_new_types_carrying_paths_or_urls_must_not_derive_debug_in_the_ingest_content_module() {
    // 守住“带路径或 URL 的类型不得 derive(Debug)”：content.rs 与 store/provenance.rs 里这几个类型的 `Debug` 必须是手写的
    let content = include_str!("../content.rs").replace("\r\n", "\n");
    let provenance = include_str!("../store/provenance.rs").replace("\r\n", "\n");
    for (source, name) in [
        (&content, "pub(crate) struct FileOrigin<"),
        (&content, "pub(crate) enum ProvenanceKind<"),
        (&content, "pub(crate) struct ContentContext<"),
        (&provenance, "pub(crate) struct ProvenanceRow"),
    ] {
        let at = source.find(name).unwrap_or_else(|| panic!("找不到 {name}"));
        // 取它前面紧挨着的属性与文档行（直到上一个空行），只看 `#[derive(...)]` 行（文档里会提到 `Debug`）
        let head = &source[..at];
        let block_start = head.rfind("\n\n").map_or(0, |index| index + 2);
        let derives: Vec<&str> = head[block_start..]
            .lines()
            .filter(|line| line.trim_start().starts_with("#[derive("))
            .collect();
        assert!(
            !derives.is_empty(),
            "{name} 应当还派生了别的特性（Clone 等）"
        );
        assert!(
            derives.iter().all(|line| !line.contains("Debug")),
            "{name} 不得 derive(Debug)，请手写不输出内容的 Debug：{derives:?}"
        );
    }
    for needle in [
        "impl fmt::Debug for FileOrigin<'_>",
        "impl fmt::Debug for ProvenanceKind<'_>",
        "impl fmt::Debug for ContentContext<'_>",
    ] {
        assert!(content.contains(needle), "缺少 {needle}");
    }
    assert!(provenance.contains("impl fmt::Debug for ProvenanceRow"));
}
