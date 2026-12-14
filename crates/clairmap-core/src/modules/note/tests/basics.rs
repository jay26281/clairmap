//! 添加笔记（NTE-001）：笔记是 UTF-8 文本文档加 note 出处；空与超限被拒；来源说明；崩溃点 F9。

use std::fs;

use clairmap_contracts::ingest::{DuplicatePolicy, codes};
use clairmap_contracts::note::NoteAddResult;

use super::support::{
    add, add_with, batch, document, ing_count, items, job_count, note_events, object_file,
    object_file_count, object_id_of, provenance, sha256_hex_of, stored_bytes, stored_size,
};
use crate::infra::crypto::object::HEADER_LEN;
use crate::infra::db::hex_lower;
use crate::infra::ids::is_uuid_v7;
use crate::modules::ingest::test_support::{TestProject, vault_of};
use crate::modules::ingest::{document_id_of, prepare_bytes};
use crate::modules::note::store::{count_notes, note_of_document, versions_of};
use crate::modules::note::{
    NOTE_MAX_BYTES, NoteAdded, NoteError, NoteOptions, SOURCE_MAX_CHARS, add_note,
};

fn notes_in_total(project: &TestProject) -> u64 {
    project.session.db.read(count_notes).expect("笔记总数")
}

#[test]
fn nte_001_a_note_is_a_utf8_text_document_with_a_note_provenance() {
    let project = TestProject::new();
    let session = &project.session;
    let text = "OA 管理员 admin / Oa@2026\r\n第二行：内网地址 10.1.2.3\n末行没有换行";
    let added = add_with(session, text, DuplicatePolicy::Append, Some("客户 IT 口述"));

    // 结果：笔记、批次、出处都是新建的，ID 的形状正确，文档 ID 与独立算出的一致。
    let note_id = added.note_id.clone().expect("笔记 ID");
    let batch_id = added.batch_id.clone().expect("批次 ID");
    let provenance_id = added.provenance_id.clone().expect("出处 ID");
    assert!(is_uuid_v7(&note_id) && is_uuid_v7(&batch_id));
    assert!(provenance_id.starts_with("prv_") && provenance_id.len() == 4 + 32);
    assert_eq!(
        added.document_id,
        document_id_of(&object_id_of(session, text)),
        "文档 ID 来自内容的对象 ID"
    );
    assert!(added.created_note && added.created_document);
    assert_eq!(added.size, text.len() as u64);
    assert!(added.duplicate.is_none());

    // 笔记与第一个版本（版本 ID 是 UUIDv7，指向文档与出处）。
    assert_eq!(notes_in_total(&project), 1);
    let versions = session
        .db
        .read(|view| versions_of(view, &note_id))
        .expect("版本");
    assert_eq!(versions.len(), 1);
    assert!(is_uuid_v7(&versions[0].0));
    assert_eq!(versions[0].1, added.document_id);
    assert_eq!(versions[0].2, provenance_id);

    // 内容：解密读回的字节与输入逐字节相同（换行不改写）。
    assert_eq!(
        stored_bytes(session, text).as_deref(),
        Some(text.as_bytes())
    );

    // 文档：UTF-8 文本的大小与哈希、对象 ID。
    let doc = document(session, &added.document_id).expect("文档行");
    assert_eq!(doc.size, text.len() as i64);
    assert_eq!(doc.sha256, sha256_hex_of(text));
    assert_eq!(doc.object_id, hex_lower(&object_id_of(session, text).0));
    assert_eq!(
        stored_size(session, &added.document_id),
        Some(
            fs::metadata(object_file(session, text))
                .expect("对象文件")
                .len() as i64
        ),
        "对象事实里的密文大小就是盘上的文件长度"
    );

    // 出处：method = note，没有路径与文件名，来源与大小照记。
    let prov = provenance(session, &provenance_id);
    assert_eq!(prov.method, codes::method::NOTE);
    assert_eq!(prov.batch_id, batch_id);
    assert_eq!(prov.document_id, added.document_id);
    assert_eq!(prov.ordinal, 0);
    assert_eq!(
        (prov.rel_path, prov.abs_path, prov.file_name),
        (None, None, None)
    );
    assert_eq!(prov.size, Some(text.len() as i64));
    assert_eq!(prov.source.as_deref(), Some("客户 IT 口述"));

    // 批次：kind = note，已完成，没有请求；计数与一条条目。
    let run = batch(session, &batch_id);
    assert_eq!(run.kind, codes::kind::NOTE);
    assert_eq!(run.source.as_deref(), Some("客户 IT 口述"));
    assert_eq!(run.on_duplicate, "append");
    assert_eq!(run.state, codes::state::DONE);
    assert_eq!(run.request, None);
    assert_eq!(
        (run.files_seen, run.imported, run.duplicate, run.repaired),
        (1, 1, 0, 0)
    );
    assert_eq!((run.bytes_new, run.bytes_dup), (text.len() as i64, 0));
    assert_eq!(
        items(session, &batch_id),
        vec![(
            codes::status::IMPORTED.to_string(),
            String::new(),
            Some(added.document_id.clone())
        )]
    );

    // 新文档入队一个解析任务；对象目录里恰好一个对象。
    assert_eq!(job_count(session), 1);
    assert_eq!(object_file_count(session), 1);
    assert_eq!(ing_count(session, "document"), 1);
}

#[test]
fn nte_001_text_is_stored_byte_for_byte_without_any_rewriting() {
    let project = TestProject::new();
    let session = &project.session;
    let texts = [
        "\u{FEFF}带字节序标记的开头",
        "首尾有空白与换行的文本  \r\n\r\n",
        "  \t前导空白",
        "含控制字符\u{1b}[31m与零宽\u{200b}与双向\u{202e}字符",
        "含 NUL\0的文本",
        "Unicode 非规范化形式：e\u{301} 与 \u{e9}",
        "x",
    ];
    for text in texts {
        let added = add(session, text);
        assert_eq!(added.size, text.len() as u64);
        assert_eq!(
            stored_bytes(session, text).as_deref(),
            Some(text.as_bytes()),
            "{text:?} 必须原样保存"
        );
        let doc = document(session, &added.document_id).expect("文档行");
        assert_eq!(doc.size, text.len() as i64);
        assert_eq!(doc.sha256, sha256_hex_of(text));
    }
    // 规范化形式不同的文本是不同的内容，不会被当成重复。
    assert_eq!(ing_count(session, "document"), texts.len() as i64);
}

#[test]
fn nte_001_empty_and_whitespace_only_text_is_rejected_without_side_effects() {
    let project = TestProject::new();
    let session = &project.session;
    for text in ["", " ", "\n", "\t \r\n  ", "\u{3000}\u{a0}\u{2003}"] {
        let error = add_note(session, text, &NoteOptions::default()).expect_err("应被拒");
        assert!(matches!(error, NoteError::Empty), "{text:?}：{error}");
        assert!(error.is_usage());
    }
    // 什么也没有写：没有对象、没有文档、没有笔记、没有批次、没有事件。
    assert_eq!(object_file_count(session), 0);
    assert_eq!(ing_count(session, "document"), 0);
    assert_eq!(ing_count(session, "batch"), 0);
    assert_eq!(notes_in_total(&project), 0);
    assert!(note_events(session).is_empty());
    assert_eq!(job_count(session), 0);
}

// REQ: NTE-001
#[test]
fn nte_001_text_without_any_visible_character_is_rejected_like_empty_text_without_side_effects() {
    let project = TestProject::new();
    let session = &project.session;
    // 只有空白、控制字符与格式字符（零宽空格与连接符、BOM、双向控制、软连字符、语言标签等）：屏幕上什么也看不到。
    for text in [
        "\u{200B}",
        "\u{200C}\u{200D}",
        "\u{FEFF}",
        "\u{2060}\u{2063}",
        "\u{202E}\u{202A}\u{2066}\u{2069}",
        "\u{200E}\u{200F}\u{061C}",
        "\u{00AD}\u{180E}",
        " \u{200B}\n\t\u{FEFF}\u{3000}",
        "\u{E0001}\u{E0020}\u{E007F}",
        "\u{1b}\u{7f}\u{85}",
    ] {
        let error = add_note(session, text, &NoteOptions::default()).expect_err("应被拒");
        assert!(matches!(error, NoteError::Empty), "{text:?}：{error}");
        assert!(error.is_usage());
        assert!(!error.to_string().contains(text), "不回显正文");
    }
    // 不写对象、不记事件。
    assert_eq!(object_file_count(session), 0);
    assert_eq!(ing_count(session, "document"), 0);
    assert_eq!(ing_count(session, "batch"), 0);
    assert_eq!(notes_in_total(&project), 0);
    assert!(note_events(session).is_empty());
    assert_eq!(job_count(session), 0);

    // 只要有一个可见字符就照常保存，原样保存（两端的零宽字符不去掉）。
    for text in [
        "\u{200B}x\u{200B}",
        "\u{FEFF}\u{200E}口令\u{202C}",
        "\u{2800}",
    ] {
        let added = add(session, text);
        assert_eq!(added.size, text.len() as u64);
        assert_eq!(
            stored_bytes(session, text).as_deref(),
            Some(text.as_bytes()),
            "{text:?}"
        );
    }
}

#[test]
fn nte_001_text_over_the_limit_is_rejected_without_side_effects() {
    let project = TestProject::new();
    let session = &project.session;
    let too_large = "a".repeat(NOTE_MAX_BYTES + 1);
    let error = add_note(session, &too_large, &NoteOptions::default()).expect_err("应被拒");
    assert!(matches!(error, NoteError::TooLarge), "{error}");
    assert!(error.is_usage());
    assert!(
        error.to_string().contains("import"),
        "提示改用 import：{error}"
    );
    assert_eq!(object_file_count(session), 0);
    assert_eq!(ing_count(session, "document"), 0);
    assert_eq!(notes_in_total(&project), 0);
    assert!(note_events(session).is_empty());
}

#[test]
fn nte_001_text_of_exactly_the_limit_is_accepted_and_verifies() {
    let project = TestProject::new();
    let session = &project.session;
    let text = "x".repeat(NOTE_MAX_BYTES);
    let added = add(session, &text);
    assert_eq!(added.size, NOTE_MAX_BYTES as u64);
    assert!(added.created_document);
    // 完整校验：逐块解密认证，长度吻合。
    let id = object_id_of(session, &text);
    assert_eq!(
        vault_of(session).verify(&id).expect("校验"),
        NOTE_MAX_BYTES as u64
    );
    assert_eq!(
        document(session, &added.document_id).expect("文档").size,
        NOTE_MAX_BYTES as i64
    );
}

#[test]
fn nte_001_source_text_follows_the_rules_and_a_blank_source_means_none() {
    let project = TestProject::new();
    let session = &project.session;

    // 恰好 200 个字符（按字符而不是字节计）可以。
    let longest = "源".repeat(SOURCE_MAX_CHARS);
    assert!(longest.len() > SOURCE_MAX_CHARS, "按字符计，不是按字节");
    let added = add_with(session, "来源最长", DuplicatePolicy::Append, Some(&longest));
    let prov = provenance(session, &added.provenance_id.clone().expect("出处"));
    assert_eq!(prov.source.as_deref(), Some(longest.as_str()));
    assert_eq!(
        batch(session, &added.batch_id.clone().expect("批次"))
            .source
            .as_deref(),
        Some(longest.as_str())
    );

    // 空串与只有空白当作没填：存 NULL。
    for (index, blank) in ["", "   ", "\u{3000}"].into_iter().enumerate() {
        let text = format!("来源为空白 {index}");
        let added = add_with(session, &text, DuplicatePolicy::Append, Some(blank));
        let prov = provenance(session, &added.provenance_id.clone().expect("出处"));
        assert_eq!(prov.source, None, "{blank:?}");
        assert_eq!(
            batch(session, &added.batch_id.clone().expect("批次")).source,
            None
        );
    }

    // 首尾空白去掉再存（与导入的 `--source` 一致），中间的空白保留。
    let added = add_with(
        session,
        "来源带首尾空白",
        DuplicatePolicy::Append,
        Some("  客户 IT\u{3000}口述 \t"),
    );
    let prov = provenance(session, &added.provenance_id.clone().expect("出处"));
    assert_eq!(prov.source.as_deref(), Some("客户 IT\u{3000}口述"));

    // 超长与含控制字符、不可见的格式字符被拒，且不写任何东西；错误信息不回显来源。
    let documents_before = ing_count(session, "document");
    let objects_before = object_file_count(session);
    let events_before = note_events(session).len();
    let too_long = "源".repeat(SOURCE_MAX_CHARS + 1);
    for bad in [
        too_long.as_str(),
        "含换行\n的来源",
        "含制表\t的来源",
        "含 ESC\u{1b}[31m 的来源",
        "含 DEL\u{7f}后",
        "含 C1\u{85}后",
        // 与导入的 `--source` 同一条规则（ING-006）：不可见的格式字符（双向控制、零宽、BOM）也被拒。
        "含 RLO\u{202e}gpj.exe",
        "含零宽\u{200b}空格",
        "含 BOM\u{feff}",
    ] {
        let error = add_note(
            session,
            "来源不合规的笔记",
            &NoteOptions {
                on_duplicate: DuplicatePolicy::Append,
                source: Some(bad),
                ..NoteOptions::default()
            },
        )
        .expect_err("应被拒");
        assert!(
            matches!(error, NoteError::InvalidSource { .. }) && error.is_usage(),
            "{bad:?}：{error}"
        );
        assert!(
            !error.to_string().contains(bad),
            "错误信息不回显来源：{error}"
        );
    }
    assert_eq!(ing_count(session, "document"), documents_before);
    assert_eq!(object_file_count(session), objects_before);
    assert_eq!(note_events(session).len(), events_before);
}

#[test]
fn nte_001_a_published_object_without_a_committed_row_is_reused_after_verification() {
    // F9：对象已发布、事务还没提交，进程被杀。重新添加同一段文本得到同一个 ID，校验通过后沿用，不重写。
    let project = TestProject::new();
    let session = &project.session;
    let text = "崩溃点 F9：对象已发布，事务未提交";
    let orphan = prepare_bytes(session, text.as_bytes()).expect("准备");
    assert!(orphan.object.written, "第一次准备写了对象");
    assert_eq!(
        ing_count(session, "document"),
        0,
        "事务没提交：库里什么也没有"
    );
    assert_eq!(notes_in_total(&project), 0);

    let path = object_file(session, text);
    let bytes_before = fs::read(&path).expect("读对象");
    let modified_before = fs::metadata(&path)
        .expect("元数据")
        .modified()
        .expect("修改时间");

    let added = add(session, text);
    assert_eq!(
        added.document_id, orphan.document_id,
        "同一段文本得到同一个文档 ID"
    );
    assert!(
        added.created_note && added.created_document,
        "库里第一次出现：新文档"
    );
    assert_eq!(
        fs::read(&path).expect("读对象"),
        bytes_before,
        "孤儿对象校验通过后沿用，没有重写"
    );
    assert_eq!(
        fs::metadata(&path)
            .expect("元数据")
            .modified()
            .expect("修改时间"),
        modified_before
    );
    assert_eq!(
        vault_of(session)
            .verify(&orphan.object_id)
            .expect("完整校验"),
        text.len() as u64
    );
    assert_eq!(
        stored_bytes(session, text).as_deref(),
        Some(text.as_bytes())
    );

    // 之后一切正常：一个文档、一份对象事实、一个任务、一条批次计数里 repaired 为 0。
    assert_eq!(ing_count(session, "document"), 1);
    assert_eq!(ing_count(session, "object"), 1);
    assert_eq!(job_count(session), 1);
    assert_eq!(
        stored_size(session, &added.document_id),
        Some(bytes_before.len() as i64)
    );
    assert_eq!(batch(session, &added.batch_id.expect("批次")).repaired, 0);
    assert_eq!(object_file_count(session), 1);
}

#[test]
fn nte_001_a_damaged_orphan_object_is_rewritten_instead_of_reused() {
    // 崩溃遗留的孤儿对象被改坏（长度不变，只有完整校验发现得了）：不沿用，重写，记为已修复。
    let project = TestProject::new();
    let session = &project.session;
    let text = "孤儿对象被改坏之后".repeat(300);
    let orphan = prepare_bytes(session, text.as_bytes()).expect("准备");
    let path = object_file(session, &text);
    let mut damaged = fs::read(&path).expect("读对象");
    damaged[HEADER_LEN + 11] ^= 0x5a;
    fs::write(&path, &damaged).expect("改坏");
    assert!(vault_of(session).verify(&orphan.object_id).is_err());

    let added = add(session, &text);
    assert_eq!(added.document_id, orphan.document_id);
    assert!(added.created_document);
    assert_eq!(
        vault_of(session)
            .verify(&orphan.object_id)
            .expect("重写后校验"),
        text.len() as u64
    );
    assert_ne!(
        fs::read(&path).expect("读对象"),
        damaged,
        "损坏的孤儿被换掉"
    );
    assert_eq!(
        stored_bytes(session, &text).as_deref(),
        Some(text.as_bytes())
    );
    assert_eq!(batch(session, &added.batch_id.expect("批次")).repaired, 1);
    assert_eq!(object_file_count(session), 1);
}

#[test]
fn sec_004_adding_a_note_whose_object_went_missing_rewrites_the_object() {
    // 库里有文档行而对象文件不在了：再添加同一段文本时重写对象（便宜检查发现缺失），文档仍是同一个。
    let project = TestProject::new();
    let session = &project.session;
    let text = "对象文件丢失后再次添加";
    let first = add(session, text);
    let path = object_file(session, text);
    fs::remove_file(&path).expect("删除对象");

    let second = add(session, text);
    assert_eq!(second.document_id, first.document_id);
    assert!(!second.created_document, "文档行早已存在");
    assert!(second.duplicate.is_some());
    assert!(path.is_file(), "对象被重写");
    assert_eq!(
        stored_bytes(session, text).as_deref(),
        Some(text.as_bytes())
    );
    assert_eq!(batch(session, &second.batch_id.expect("批次")).repaired, 1);
    assert_eq!(ing_count(session, "document"), 1);
    assert_eq!(job_count(session), 1, "不因修复重新入队");
}

#[test]
fn nte_001_a_note_belongs_to_the_session_project_only() {
    let project = TestProject::new();
    let other_id = project.create_project("乙公司", "乙");
    let other = project.session_of(&other_id);
    let text = "只记在项目乙里的笔记";
    let added = add(&other, text);

    // 项目乙里有；默认项目里什么都没有（笔记、文档、对象）。
    assert_eq!(
        other.db.read(count_notes).expect("计数"),
        1,
        "项目乙有一条笔记"
    );
    assert_eq!(notes_in_total(&project), 0);
    assert_eq!(ing_count(&project.session, "document"), 0);
    assert!(
        project
            .session
            .db
            .read(|view| note_of_document(view, &added.document_id))
            .expect("读")
            .is_none()
    );
    assert_eq!(object_file_count(&project.session), 0);
    assert_eq!(object_file_count(&other), 1);
}

#[test]
fn nte_001_the_result_converts_to_the_contract_type_and_options_default_to_append() {
    let project = TestProject::new();
    let session = &project.session;
    let defaults = NoteOptions::default();
    assert_eq!(defaults.on_duplicate, DuplicatePolicy::Append);
    assert!(defaults.source.is_none());

    let added: NoteAdded = add(session, "转换成契约类型");
    let result = NoteAddResult::from(added.clone());
    assert_eq!(result.note_id, added.note_id);
    assert_eq!(result.document_id, added.document_id);
    assert_eq!(result.batch_id, added.batch_id);
    assert_eq!(result.provenance_id, added.provenance_id);
    assert!(result.created_note && result.created_document);
    assert_eq!(result.size, added.size);
    assert!(result.duplicate.is_none());
    // 序列化往返（输出为空的可选字段不输出）。
    let value = serde_json::to_value(&result).expect("序列化");
    assert!(value.get("duplicate").is_none());
    assert_eq!(
        serde_json::from_value::<NoteAddResult>(value).expect("反序列化"),
        result
    );
}
