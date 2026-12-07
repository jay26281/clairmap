//! 提及 ID 与文档标签 ID：黄金样例逐行比对，值不进 ID。

mod common;

use clairmap_contracts::common::Span;
use clairmap_contracts::ontology::{EntityType, MentionPart};
use clairmap_rules::ids::{doc_tag_id, mention_id, mention_id_with};

/// 黄金样例：第一行是文件头，其余每行一个样例。
#[test]
fn ers_003_mention_id_golden_v1() {
    let text = include_str!("../golden/mention-id-v1.jsonl");
    let mut lines = text.lines();
    let header: serde_json::Value =
        serde_json::from_str(lines.next().expect("文件头")).expect("文件头是 JSON");
    assert_eq!(header["format"], "clairmap-mention-id");
    assert_eq!(header["version"], 1);
    assert_eq!(header["engine"], "clairmap.rules");
    let mut count = 0;
    for (line_number, line) in lines.enumerate() {
        let entry: serde_json::Value = serde_json::from_str(line)
            .unwrap_or_else(|error| panic!("第 {} 行不是 JSON：{error}", line_number + 2));
        let id = entry["id"].as_str().expect("id");
        if let Some(document_id) = entry["document_id"].as_str() {
            let computed = doc_tag_id(
                document_id,
                entry["source"].as_str().expect("source"),
                entry["rule"].as_str().expect("rule"),
                entry["tag"].as_str().expect("tag"),
            );
            assert_eq!(computed, id, "第 {} 行（文档标签）", line_number + 2);
        } else {
            let span = Span {
                start: entry["span"]["start"].as_u64().expect("start") as u32,
                end: entry["span"]["end"].as_u64().expect("end") as u32,
            };
            let parts: Vec<MentionPart> = entry["parts"]
                .as_array()
                .expect("parts")
                .iter()
                .map(|part| MentionPart {
                    block_id: part["block_id"].as_str().expect("block_id").to_string(),
                    span: Span {
                        start: part["span"]["start"].as_u64().expect("start") as u32,
                        end: part["span"]["end"].as_u64().expect("end") as u32,
                    },
                })
                .collect();
            let entity_type: EntityType =
                serde_json::from_value(entry["type"].clone()).expect("类型代码");
            let computed = match entry["extractor"].as_str() {
                Some(extractor) => {
                    let (id, version) = extractor.split_once('@').expect("抽取器@版本");
                    mention_id_with(
                        id,
                        version,
                        entry["block_id"].as_str().expect("block_id"),
                        span,
                        &parts,
                        entity_type,
                    )
                }
                None => mention_id(
                    entry["block_id"].as_str().expect("block_id"),
                    span,
                    &parts,
                    entity_type,
                ),
            };
            assert_eq!(
                computed,
                id,
                "第 {} 行（{}）",
                line_number + 2,
                entry["note"].as_str().unwrap_or("")
            );
        }
        count += 1;
    }
    assert!(count >= 20, "黄金样例至少 20 行，现在 {count}");
}

#[test]
fn ers_003_mention_id_excludes_value() {
    // 同一块、同一区间、同一类型：原文不同，ID 相同。
    let a = mention_id("blk_1", Span { start: 4, end: 13 }, &[], EntityType::Ip);
    let b = mention_id("blk_1", Span { start: 4, end: 13 }, &[], EntityType::Ip);
    assert_eq!(a, b);
    // 区间、块、类型、附加区间、抽取器版本任一不同，ID 不同。
    assert_ne!(
        a,
        mention_id("blk_2", Span { start: 4, end: 13 }, &[], EntityType::Ip)
    );
    assert_ne!(
        a,
        mention_id("blk_1", Span { start: 4, end: 14 }, &[], EntityType::Ip)
    );
    assert_ne!(
        a,
        mention_id("blk_1", Span { start: 4, end: 13 }, &[], EntityType::Cidr)
    );
    assert_ne!(
        a,
        mention_id(
            "blk_1",
            Span { start: 4, end: 13 },
            &[MentionPart {
                block_id: "blk_2".into(),
                span: Span { start: 0, end: 3 }
            }],
            EntityType::Ip
        )
    );
    assert_ne!(
        a,
        mention_id_with(
            "clairmap.rules",
            "2",
            "blk_1",
            Span { start: 4, end: 13 },
            &[],
            EntityType::Ip
        )
    );
    assert_ne!(
        a,
        mention_id_with(
            "clairmap.plugin.other",
            "1",
            "blk_1",
            Span { start: 4, end: 13 },
            &[],
            EntityType::Ip
        )
    );
    // 十进制的整数文本：`10` 与 `010` 不同，但区间相同就相同。
    assert_eq!(
        mention_id("blk_1", Span { start: 9, end: 10 }, &[], EntityType::Ip),
        mention_id("blk_1", Span { start: 9, end: 10 }, &[], EntityType::Ip)
    );
    assert_ne!(
        mention_id("blk_1", Span { start: 9, end: 10 }, &[], EntityType::Ip),
        mention_id("blk_1", Span { start: 0, end: 10 }, &[], EntityType::Ip)
    );
    // 文档标签 ID：同一规则同一标签一份文档一条，与命中次数无关。
    assert_eq!(
        doc_tag_id("doc", "rule", "p/t", "pii"),
        doc_tag_id("doc", "rule", "p/t", "pii")
    );
    assert_ne!(
        doc_tag_id("doc", "rule", "p/t", "pii"),
        doc_tag_id("doc", "yara", "p/t", "pii")
    );
    assert_ne!(
        doc_tag_id("doc", "rule", "p/t", "pii"),
        doc_tag_id("doc2", "rule", "p/t", "pii")
    );
    assert!(a.starts_with("men_") && a.len() == 36);
    assert!(doc_tag_id("doc", "rule", "p/t", "pii").starts_with("dtg_"));
}
