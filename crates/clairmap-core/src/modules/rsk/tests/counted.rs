//! 汇总类发现按实际计入的值判断新增，列出的样例只用来看。

use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use super::{command, reparse::*};
use crate::infra::db::OpSpec;
use clairmap_contracts::audit::AuditAction;

/// 一段一个口令，编号从 `from` 起。
fn lines(from: u32, count: u32) -> Vec<String> {
    (from..from + count).map(secret).collect()
}

fn parse(w: &World, doc: &str, generation: u32, head: &str, lines: &[String]) {
    let mut paragraphs = vec![head];
    paragraphs.extend(lines.iter().map(String::as_str));
    w.parse(doc, generation, &paragraphs);
}

impl World {
    fn counted(&self, id: &str) -> u64 {
        self.show(id)["evidence_counts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["count"].as_u64().unwrap())
            .sum()
    }

    /// 这份资料里的口令实体，按实体编号排。
    fn secrets(&self, doc: &str) -> Vec<String> {
        let page = command(
            &self.engine,
            "entity.list",
            json!({"doc":doc,"type":["credential"],"limit":200}),
        );
        let mut ids: Vec<_> = page["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap().to_owned())
            .collect();
        ids.sort();
        ids
    }

    /// 批量处理某一类前 24 个实体，一个确认、一个驳回交替。不跑流水线。
    fn confirm_and_reject(&self, doc: &str, kind: &str) {
        let page = command(
            &self.engine,
            "entity.list",
            json!({"doc":doc,"type":[kind],"limit":24}),
        );
        let items = page["items"].as_array().unwrap();
        assert_eq!(items.len(), 24);
        for (index, item) in items.iter().enumerate() {
            let action = ["entity.confirm", "entity.reject"][index % 2];
            command(&self.engine, action, json!({"id":item["id"]}));
        }
    }

    /// 旧版留下的样子：没有计入名单。
    fn without_counted_values(&self) {
        self.session
            .db
            .tamper_for_tests(
                "DELETE FROM rsk_counted_value; UPDATE rsk_finding SET fingerprint='old';
                 UPDATE rsk_finding_evidence SET last_seen=created_hlc WHERE last_seen<0;
                 UPDATE rsk_finding_evidence SET absent=NULL",
            )
            .unwrap();
    }
}

#[test]
fn grf_007_bulk_finding_recurs_by_counted_values_wherever_the_new_one_ranks() {
    // 排在样例里面和外面的都要试；23 个值，样例只列 20 个。
    for (never_counted, expected) in [(true, recurred(1)), (false, unchanged())] {
        for rank in [1usize, 12, 20, 21, 23] {
            let w = World::new();
            let doc = w.add("二十三个口令");
            parse(&w, &doc, 1, "正文", &lines(100, 23));
            w.publish();
            let entity = w.secrets(&doc)[rank - 1].clone();
            if !never_counted {
                w.settle();
            }
            command(&w.engine, "entity.reject", json!({"id":entity}));
            w.settle();
            let id = w.id(&doc, "bulk_credential_exposure");
            assert_eq!(w.counted(&id), 22);
            w.fix(&id);
            command(&w.engine, "entity.confirm", json!({"id":entity}));
            w.settle();
            assert_eq!(w.counted(&id), 23);
            assert_eq!(
                w.state(&id),
                expected,
                "第 {rank} 个，从没计入过：{never_counted}"
            );
        }
    }
}

#[test]
fn grf_007_bulk_finding_that_only_shrinks_never_recurs() {
    for rank in [10usize, 22] {
        let w = World::new();
        let doc = w.add("只减不增");
        parse(&w, &doc, 1, "正文", &lines(200, 23));
        w.settle();
        let id = w.id(&doc, "bulk_credential_exposure");
        w.fix(&id);
        let entity = w.secrets(&doc)[rank - 1].clone();
        command(&w.engine, "entity.reject", json!({"id":entity}));
        w.settle();
        assert_eq!(w.counted(&id), 22);
        assert_eq!(w.state(&id), unchanged(), "驳回第 {rank} 个");
        // 反向操作：回到处置时计入的那些。
        command(&w.engine, "entity.confirm", json!({"id":entity}));
        w.settle();
        assert_eq!(w.counted(&id), 23);
        assert_eq!(w.state(&id), unchanged(), "再确认第 {rank} 个");
    }
}

#[test]
fn grf_008_bulk_findings_keep_disposition_when_reparsed_and_count_real_additions() {
    let w = World::new();
    let doc = w.add("重新解析");
    let mut values = lines(300, 25);
    parse(&w, &doc, 1, "正文", &values);
    w.settle();
    let id = w.id(&doc, "bulk_credential_exposure");
    w.fix(&id);
    parse(&w, &doc, 2, "换编号", &values);
    w.settle();
    assert_eq!(w.state(&id), unchanged());
    values.push(secret(390));
    values.push(secret(391));
    parse(&w, &doc, 3, "再换编号", &values);
    w.settle();
    assert_eq!(w.state(&id), recurred(2), "多出两个，同时全部换编号");
}

#[test]
fn grf_008_first_calculation_after_upgrade_has_no_record_yet() {
    // 6 个：旧样例就是全部，逐个核。25 个：超过样例上限，只核处数，回执要写明。
    for (count, extra, receipt) in [
        (6u32, 0u32, false),
        (6, 1, false),
        (25, 0, true),
        (25, 2, true),
    ] {
        let w = World::new();
        let doc = w.add("旧项目");
        let mut values = lines(400, count);
        parse(&w, &doc, 1, "正文", &values);
        w.settle();
        let id = w.id(&doc, "bulk_credential_exposure");
        w.fix(&id);
        w.without_counted_values();
        assert_eq!(w.state(&id), unchanged(), "还没重算时照旧");
        // 升级后先重新解析，再第一次算风险。
        values.extend(lines(490, extra));
        parse(&w, &doc, 2, "换编号", &values);
        w.publish();
        let run = command(&w.engine, "finding.run", json!({"all":true}));
        let expected = if extra == 0 {
            unchanged()
        } else {
            recurred(extra.into())
        };
        assert_eq!(w.state(&id), expected, "{count} 个，多出 {extra} 个");
        assert_eq!(
            run["count_only"]
                .as_array()
                .is_some_and(|ids| ids.contains(&json!(id))),
            receipt
        );
        let again = command(&w.engine, "finding.run", json!({"all":true}));
        assert!(again["count_only"].is_null(), "只有这一次");
        assert_eq!(w.state(&id), expected);
    }
}

#[test]
fn grf_008_small_old_result_is_checked_value_by_value() {
    let w = World::new();
    let doc = w.add("少一个旧的多一个新的");
    let mut values = lines(500, 6);
    parse(&w, &doc, 1, "正文", &values);
    w.settle();
    let id = w.id(&doc, "bulk_credential_exposure");
    w.fix(&id);
    w.without_counted_values();
    values.remove(0);
    values.push(secret(590));
    parse(&w, &doc, 2, "换编号", &values);
    w.publish();
    command(&w.engine, "finding.run", json!({"all":true}));
    assert_eq!(w.state(&id), recurred(1));
}

#[test]
fn grf_007_personal_information_recurs_by_counted_values_in_document_and_project() {
    let w = World::new();
    let phones = |from: u32, count: u32| -> Vec<String> {
        (from..from + count)
            .map(|n| format!("手机：139{:04}{:04}", 2100 + n * 7, 3101 + n * 13))
            .collect()
    };
    let docs = [w.add("名单甲"), w.add("名单乙")];
    parse(&w, &docs[0], 1, "甲", &phones(0, 70));
    parse(&w, &docs[1], 1, "乙", &phones(70, 70));
    w.settle();
    let own = w.id(&docs[0], "bulk_pii_exposure");
    let list = command(
        &w.engine,
        "finding.list",
        json!({"type":["bulk_pii_exposure"]}),
    );
    let project = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["subject"]["kind"] == "project")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    w.fix(&own);
    w.fix(&project);
    // 旧版没有名单，个人信息有成员表，逐个都认得出。
    w.without_counted_values();
    parse(&w, &docs[0], 2, "甲换编号", &phones(0, 70));
    w.publish();
    let run = command(&w.engine, "finding.run", json!({"all":true}));
    assert!(run["count_only"].is_null());
    assert_eq!(w.state(&own), unchanged());
    assert_eq!(w.state(&project), unchanged());
    let mut more = phones(0, 70);
    more.extend(phones(200, 3));
    parse(&w, &docs[0], 3, "甲又换编号", &more);
    w.settle();
    assert_eq!(w.state(&own), recurred(3));
    assert_eq!(w.state(&project), recurred(3));
}

#[test]
fn grf_007_document_deleted_and_imported_again_is_newly_counted() {
    let w = World::new();
    let doc = w.add("要注销");
    let six = lines(600, 6);
    parse(&w, &doc, 1, "正文", &six);
    w.settle();
    let id = w.id(&doc, "bulk_credential_exposure");
    w.fix(&id);
    let count = || {
        w.session
            .db
            .read(|view| {
                view.query_i64(
                    "SELECT count(*) FROM rsk_counted_value WHERE deleted=0",
                    &[],
                )
            })
            .unwrap()
    };
    assert_eq!(count(), 6);
    w.delete(&doc);
    assert_eq!(count(), 0, "注销后不再计入");
    w.settle();
    assert_eq!(w.add("要注销"), doc);
    let mut seven = six;
    parse(&w, &doc, 2, "换编号", &seven);
    w.settle();
    assert_eq!(count(), 6);
    assert_eq!(w.state(&id), recurred(6), "用户让它离开过，回来就算复现");
    w.fix(&id);
    seven.extend(lines(640, 1));
    parse(&w, &doc, 3, "又多一个", &seven);
    w.settle();
    assert_eq!(w.state(&id), recurred(1));
}

#[test]
fn grf_008_document_unread_during_the_first_calculation_after_upgrade() {
    let w = World::new();
    let doc = w.add("升级后头一次恰好没读出来");
    let six = lines(660, 6);
    parse(&w, &doc, 1, "正文", &six);
    w.settle();
    let id = w.id(&doc, "bulk_credential_exposure");
    w.fix(&id);
    w.without_counted_values();
    parse(&w, &doc, 2, "这一代什么都没有", &[]);
    w.settle();
    parse(&w, &doc, 3, "读回来", &six);
    w.settle();
    assert_eq!(w.state(&id), unchanged());
}

#[test]
fn grf_008_partly_unread_first_calculation_after_upgrade() {
    let w = World::new();
    let doc = w.add("升级后头一次只读到一部分");
    let eight = lines(680, 8);
    parse(&w, &doc, 1, "正文", &eight);
    w.settle();
    let id = w.id(&doc, "bulk_credential_exposure");
    w.fix(&id);
    w.without_counted_values();
    parse(&w, &doc, 2, "少读", &eight[..6]);
    w.settle();
    assert_eq!(w.state(&id), unchanged());
    let mut nine = eight;
    parse(&w, &doc, 3, "读全", &nine);
    w.settle();
    assert_eq!(w.counted(&id), 8);
    assert_eq!(w.state(&id), unchanged());
    nine.extend(lines(690, 1));
    parse(&w, &doc, 4, "真新增", &nine);
    w.settle();
    assert_eq!(w.state(&id), recurred(1));
}

#[test]
fn grf_008_personal_information_unread_during_the_first_calculation_after_upgrade() {
    let w = World::new();
    let doc = w.add("名单头一次整份没读到");
    let phones: Vec<_> = (0..70u32)
        .map(|n| format!("手机：137{:04}{:04}", 2100 + n * 7, 3101 + n * 13))
        .collect();
    parse(&w, &doc, 1, "名单", &phones);
    w.settle();
    let id = w.id(&doc, "bulk_pii_exposure");
    w.fix(&id);
    w.without_counted_values();
    parse(&w, &doc, 2, "这一代什么都没有", &[]);
    w.settle();
    parse(&w, &doc, 3, "读回来", &phones);
    w.settle();
    assert_eq!(w.state(&id), unchanged());
}

#[test]
fn grf_007_value_merged_and_separated_again_is_still_new() {
    let w = World::new();
    let doc = w.add("合并又拆开");
    let mut values = lines(700, 6);
    parse(&w, &doc, 1, "正文", &values);
    w.settle();
    let id = w.id(&doc, "bulk_credential_exposure");
    w.fix(&id);
    values.extend(lines(710, 1));
    parse(&w, &doc, 2, "多一个", &values);
    w.settle();
    assert_eq!(w.state(&id), recurred(1));
    let list = command(
        &w.engine,
        "entity.list",
        json!({"type":"credential","doc":doc}),
    );
    let ids: Vec<_> = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap().to_owned())
        .collect();
    let new = w
        .session
        .db
        .read(|view| {
            view.query_all(
                "SELECT entity_id FROM rsk_counted_value ORDER BY created_hlc DESC LIMIT 1",
                &[],
                |row| row.get_text(0),
            )
        })
        .unwrap()
        .remove(0);
    let old = ids.iter().find(|id| **id != new).unwrap();
    let pair = json!({"a":old,"b":new});
    let mention = w
        .session
        .db
        .read(|view| {
            view.query_all(
                "SELECT sample_id FROM rsk_counted_value ORDER BY created_hlc DESC LIMIT 1",
                &[],
                |row| row.get_text(0),
            )
        })
        .unwrap()
        .remove(0);
    let merged = command(&w.engine, "entity.merge", pair);
    let root = merged["canonical_entity_ids"][0].clone();
    w.settle();
    assert_eq!(w.counted(&id), 6);
    assert_eq!(w.state(&id), unchanged(), "并进旧的一处，不算新增");
    command(
        &w.engine,
        "entity.split",
        json!({"id":root,"mention":[mention]}),
    );
    w.settle();
    assert_eq!(w.counted(&id), 7);
    assert_eq!(w.state(&id), recurred(1), "拆开后仍是处置后才有的");
}

#[test]
fn grf_008_newly_listed_sample_keeps_its_first_seen() {
    let w = World::new();
    let doc = w.add("样例换人");
    parse(&w, &doc, 1, "正文", &lines(720, 21));
    w.settle();
    let id = w.id(&doc, "bulk_credential_exposure");
    let listed = |w: &World| -> std::collections::BTreeMap<String, String> {
        w.show(&id)["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| {
                (
                    item["reference"]["mention_id"].as_str().unwrap().to_owned(),
                    item["first_seen"].to_string(),
                )
            })
            .collect()
    };
    let before = listed(&w);
    let mut times: Vec<_> = before.values().collect();
    times.dedup();
    assert_eq!((before.len(), times.len()), (20, 1));
    // 驳回列出的一个，样例外的一个补上来。
    let gone = w
        .secrets(&doc)
        .into_iter()
        .find(|entity| {
            command(&w.engine, "entity.show", json!({"id":entity}))["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| before.contains_key(item["mention_id"].as_str().unwrap()))
        })
        .unwrap();
    command(&w.engine, "entity.reject", json!({"id":gone}));
    w.settle();
    let after = listed(&w);
    let added: Vec<_> = after
        .iter()
        .filter(|(mention, _)| !before.contains_key(*mention))
        .collect();
    assert_eq!((after.len(), added.len()), (20, 1));
    assert_eq!(added[0].1, times[0], "早就计入过，不写成这次才出现");
}

#[test]
fn grf_008_document_deleted_right_after_upgrade_and_imported_again() {
    for renumbered in [false, true] {
        let w = World::new();
        let doc = w.add("升级后先注销再导入");
        let values = lines(750, 6);
        parse(&w, &doc, 1, "正文", &values);
        w.settle();
        let id = w.id(&doc, "bulk_credential_exposure");
        w.fix(&id);
        w.without_counted_values();
        w.delete(&doc);
        w.settle();
        w.add("升级后先注销再导入");
        let head = if renumbered { "换编号" } else { "正文" };
        parse(&w, &doc, 2, head, &values);
        w.settle();
        assert_eq!(w.state(&id), recurred(6), "换了编号：{renumbered}");
        w.fix(&id);
        let mut more = values;
        more.extend(lines(760, 1));
        parse(&w, &doc, 3, "真新增", &more);
        w.settle();
        assert_eq!(w.state(&id), recurred(1), "换了编号：{renumbered}");
    }
}

#[test]
fn grf_008_large_old_result_unread_during_the_first_calculation_after_upgrade() {
    // 超过样例上限的旧值只剩处数：读回来那次核一次处数，回执写明；真多出来的照样提示。
    for extra in [0u32, 1] {
        let w = World::new();
        let doc = w.add("五十个口令，升级后头一次没读到");
        let mut values = lines(800, 50);
        parse(&w, &doc, 1, "正文", &values);
        w.settle();
        let id = w.id(&doc, "bulk_credential_exposure");
        w.fix(&id);
        w.without_counted_values();
        parse(&w, &doc, 2, "这一代什么都没有", &[]);
        w.settle();
        values.extend(lines(860, extra));
        parse(&w, &doc, 3, "读回来", &values);
        w.publish();
        let receipt = command(&w.engine, "finding.run", json!({}));
        assert_eq!(receipt["count_only"], json!([id]));
        let expected = if extra == 0 { unchanged() } else { recurred(1) };
        assert_eq!(w.state(&id), expected);
        // 占位只用一次，之后逐个核。
        values.extend(lines(870, 2));
        parse(&w, &doc, 4, "真新增", &values);
        w.settle();
        assert_eq!(w.state(&id), recurred(u64::from(extra) + 2));
    }
}

#[test]
fn grf_007_missing_old_samples_do_not_hide_new_values_after_upgrade() {
    let w = World::new();
    let doc = w.add("二十五个里少读两个样例，另有两个新的");
    let mut values = lines(900, 25);
    parse(&w, &doc, 1, "正文", &values);
    w.settle();
    let id = w.id(&doc, "bulk_credential_exposure");
    w.fix(&id);
    let shown = w.show(&id)["evidence"].clone();
    let sample = |index: usize| {
        let id = shown[index]["reference"]["mention_id"].as_str().unwrap();
        w.session
            .db
            .read(|view| crate::modules::extract::evidence_mentions(view, &[id].into()))
            .unwrap()[id]
            .raw
            .clone()
    };
    let dropped = [sample(0), sample(1)];
    assert!(dropped.iter().all(|value| !value.is_empty()), "{shown}");
    w.without_counted_values();
    values.retain(|line| !dropped.iter().any(|value| line.ends_with(value.as_str())));
    assert_eq!(values.len(), 23);
    values.extend(lines(930, 2));
    parse(&w, &doc, 2, "少读两个", &values);
    w.settle();
    assert_eq!(w.counted(&id), 25);
    assert_eq!(w.state(&id), recurred(2));
}

#[test]
fn grf_008_personal_information_deleted_by_an_old_version_and_imported_after_upgrade() {
    let w = World::new();
    let doc = w.add("旧版里就注销了的名单");
    let phones: Vec<_> = (0..70u32)
        .map(|n| format!("手机：138{:04}{:04}", 2100 + n * 7, 3101 + n * 13))
        .collect();
    parse(&w, &doc, 1, "名单", &phones);
    w.settle();
    let id = w.id(&doc, "bulk_pii_exposure");
    w.fix(&id);
    w.delete(&doc);
    w.settle();
    w.without_counted_values();
    w.add("旧版里就注销了的名单");
    parse(&w, &doc, 2, "再导入", &phones);
    w.settle();
    assert_eq!(w.state(&id), recurred(70));
}

#[test]
fn grf_008_background_calculation_leaves_a_notice_until_the_user_sees_it() {
    let w = World::new();
    let doc = w.add("后台先算完");
    parse(&w, &doc, 1, "正文", &lines(950, 25));
    w.settle();
    let id = w.id(&doc, "bulk_credential_exposure");
    w.fix(&id);
    let notice =
        || command(&w.engine, "finding.stats", json!({}))["coverage"]["count_only"].clone();
    let background = |generation: u32, head: &str| {
        w.without_counted_values();
        parse(&w, &doc, generation, head, &lines(950, 25));
        w.publish();
        crate::modules::graph::with_test_run_budget(std::time::Duration::from_secs(120), || {
            super::super::run::with_test_pipeline_attempts(32, || {
                command(&w.engine, "pipeline.run", json!({"segment":["risk"]}));
            });
        });
        assert_eq!(notice(), json!([id]));
    };
    assert!(notice().is_null());
    background(2, "换编号");
    let receipt = command(&w.engine, "finding.run", json!({}));
    assert_eq!(receipt["count_only"], json!([id]), "没有待办也要写进回执");
    assert!(notice().is_null(), "手动重算过就不再提");
    assert!(command(&w.engine, "finding.run", json!({}))["count_only"].is_null());
    background(3, "再换编号");
    w.fix(&id);
    assert!(notice().is_null(), "重新处置过就不再提");
}

#[test]
fn grf_007_value_moved_to_another_category_is_not_new() {
    let w = World::new();
    let doc = w.add("规则更新改了分类");
    let phones: Vec<_> = (0..70u32)
        .map(|n| format!("手机：139{:04}{:04}", 2100 + n * 7, 3101 + n * 13))
        .collect();
    parse(&w, &doc, 1, "名单", &phones);
    w.settle();
    let id = w.id(&doc, "bulk_pii_exposure");
    w.fix(&id);
    w.tamper("UPDATE rsk_counted_value SET category='sensitive_pii'");
    command(&w.engine, "finding.run", json!({"all":true}));
    assert_eq!(w.state(&id), unchanged());
}

#[test]
fn grf_007_value_that_becomes_another_entity_is_new() {
    let w = World::new();
    let doc = w.add("改了类型就是另一个实体");
    let phones: Vec<_> = (0..70u32)
        .map(|n| format!("手机：139{:04}{:04}", 2100 + n * 7, 3101 + n * 13))
        .collect();
    parse(&w, &doc, 1, "名单", &phones);
    w.settle();
    let id = w.id(&doc, "bulk_pii_exposure");
    w.fix(&id);
    // 类型是实体身份的一部分：以前计入的是另一个实体，现在这个没有计入过。
    w.tamper(
        "UPDATE rsk_counted_value SET entity_id='ent_00000000000000000000000000000001'
         WHERE entity_id=(SELECT min(entity_id) FROM rsk_counted_value)",
    );
    command(&w.engine, "finding.run", json!({"all":true}));
    assert_eq!(w.state(&id), recurred(1));
}

#[test]
fn grf_008_first_calculation_after_upgrade_keeps_categories_apart() {
    let w = World::new();
    let doc = w.add("口令与访问密钥各算各的");
    // 运行时拼出，仓库里不留像真密钥的字面量。
    let keys: Vec<_> = ["7KQ2ZVN5XR3MT9BW", "H4DPW8C6YJ2QXN5F", "R9GTB3VZ7LM4KSX2"]
        .iter()
        .map(|tail| format!("access_key_id={}{tail}", "AKIA"))
        .collect();
    let mut values = lines(1000, 25);
    values.extend(keys.iter().cloned());
    parse(&w, &doc, 1, "正文", &values);
    w.settle();
    let id = w.id(&doc, "bulk_credential_exposure");
    let counts = w.show(&id)["evidence_counts"].clone();
    assert_eq!(counts.as_array().unwrap().len(), 2, "要有两类：{counts}");
    assert_eq!(w.counted(&id), 28);
    w.fix(&id);
    w.without_counted_values();
    // 升级后头一次少读两个访问密钥，口令一个不少。
    values.truncate(26);
    parse(&w, &doc, 2, "换编号", &values);
    w.settle();
    assert_eq!(w.counted(&id), 26);
    assert_eq!(w.state(&id), unchanged(), "少读的密钥不能从口令里扣");
}

#[test]
fn grf_008_count_only_notice_survives_a_failed_manual_calculation() {
    let w = World::new();
    let docs = [w.add("先提交的一批"), w.add("后一批出错")];
    for (doc, from) in docs.iter().zip([1100, 1200]) {
        parse(&w, doc, 1, "正文", &lines(from, 25));
    }
    w.settle();
    let ids = docs
        .each_ref()
        .map(|doc| w.id(doc, "bulk_credential_exposure"));
    for id in &ids {
        w.fix(id);
    }
    w.without_counted_values();
    // 正常增量与规则过期的重算不在同一批。
    parse(&w, &docs[0], 2, "换编号", &lines(1100, 25));
    w.publish();
    let fail = |other: &str| {
        w.tamper(&format!(
            "CREATE TRIGGER rsk_fixture_fail BEFORE INSERT ON rsk_counted_value
             WHEN NEW.document_id='{other}' BEGIN SELECT RAISE(ABORT,'fixture'); END"
        ));
        assert!(
            w.engine
                .run_command("finding.run", json!({"stale":true}))
                .is_err()
        );
        w.tamper("DROP TRIGGER rsk_fixture_fail");
    };
    fail(&docs[1]);
    let notice =
        || command(&w.engine, "finding.stats", json!({}))["coverage"]["count_only"].clone();
    assert_eq!(notice(), json!([ids[0]]), "前一批已提交的不能丢");
    let receipt = command(&w.engine, "finding.run", json!({"retry_failed":true}));
    let mut listed: Vec<_> = receipt["count_only"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_str().unwrap().to_owned())
        .collect();
    listed.sort();
    let mut expected = ids.to_vec();
    expected.sort();
    assert_eq!(listed, expected, "接着算完，两条都列出");
    assert!(notice().is_null());
}

#[test]
fn grf_007_confirming_and_rejecting_values_never_makes_a_fixed_summary_recur() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Order {
        /// 确认、驳回以后图谱还没追平就处置。
        BeforeCatchingUp,
        AfterCatchingUp,
        First,
        /// 升级前处置，升级后才确认、驳回。
        BeforeUpgrade,
    }
    use Order::*;
    let phones = |from: u32, count: u32| -> Vec<String> {
        (from..from + count)
            .map(|n| format!("手机：136{:04}{:04}", 2100 + n * 7, 3101 + n * 13))
            .collect()
    };
    for order in [BeforeCatchingUp, AfterCatchingUp, First, BeforeUpgrade] {
        for extra in [0u32, 1] {
            let w = World::new();
            let doc = w.add("批量确认、驳回");
            let mut values = lines(1300, 30);
            values.extend(phones(0, 40));
            parse(&w, &doc, 1, "正文", &values);
            w.settle();
            let ids =
                ["bulk_credential_exposure", "bulk_pii_exposure"].map(|kind| w.id(&doc, kind));
            assert_eq!(ids.each_ref().map(|id| w.counted(id)), [30, 40]);
            let fix = || ids.iter().for_each(|id| w.fix(id));
            let review = || {
                w.confirm_and_reject(&doc, "credential");
                w.confirm_and_reject(&doc, "phone");
            };
            match order {
                BeforeCatchingUp => {
                    review();
                    fix();
                }
                AfterCatchingUp => {
                    review();
                    w.settle();
                    fix();
                }
                First => {
                    fix();
                    review();
                }
                BeforeUpgrade => {
                    fix();
                    w.without_counted_values();
                    review();
                }
            }
            if extra > 0 {
                values.extend(lines(1390, 1));
                values.extend(phones(90, 1));
                parse(&w, &doc, 2, "真多出一个", &values);
            }
            w.publish();
            let run = command(&w.engine, "finding.run", json!({}));
            let left = u64::from(extra);
            assert_eq!(
                ids.each_ref().map(|id| w.counted(id)),
                [18 + left, 28 + left]
            );
            let expected = if extra == 0 { unchanged() } else { recurred(1) };
            let context = format!("{order:?}，多出 {extra} 个");
            assert_eq!(w.state(&ids[1]), expected, "个人信息，{context}");
            if order == BeforeUpgrade {
                // 旧结果超过样例上限，头一次只核处数，回执要列出。驳回的正好抵掉新增时会漏这一次。
                assert_eq!(run["count_only"], json!([ids[0]]));
            }
            if order != BeforeUpgrade || extra == 0 {
                assert_eq!(w.state(&ids[0]), expected, "凭据，{context}");
            }
            if order == BeforeUpgrade {
                // 只许漏头一次，之后逐个核。
                let (_, before) = w.state(&ids[0]);
                values.extend(lines(1395, 1));
                parse(&w, &doc, 3, "第二次真多出一个", &values);
                w.publish();
                let run = command(&w.engine, "finding.run", json!({}));
                assert!(run["count_only"].is_null(), "只有头一次核处数");
                assert_eq!(w.state(&ids[0]), recurred(before + 1), "{context}");
            }
        }
    }
}

#[test]
fn grf_008_document_deleted_by_an_old_version_before_calculation_makes_the_project_summary_recur() {
    // 旧版注销以后没算风险就升级，资料自己又没有资料级汇总：只能从项目级的样例认出它离开过。
    // 每份资料每类最多列 20 处，项目级收着每一份的样例，所以每份都认得出。
    let w = World::new();
    let phones = |from: u32, count: u32| -> Vec<String> {
        (from..from + count)
            .map(|n| format!("手机：137{:04}{:04}", 2100 + n * 7, 3101 + n * 13))
            .collect()
    };
    let names: Vec<_> = (0..26).map(|n| format!("项目名单 {n}")).collect();
    let docs: Vec<_> = names.iter().map(|name| w.add(name)).collect();
    let content = |n: usize| phones(n as u32 * 10, 6);
    for (n, doc) in docs.iter().enumerate() {
        parse(&w, doc, 1, "正文", &content(n));
    }
    w.settle();
    let list = command(
        &w.engine,
        "finding.list",
        json!({"type":["bulk_pii_exposure"]}),
    );
    let mut items = list["items"].as_array().unwrap().iter();
    let project = items
        .find(|item| item["subject"]["kind"] == "project")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let own = command(
        &w.engine,
        "finding.list",
        json!({"doc":docs[4],"type":["bulk_pii_exposure"]}),
    );
    let own = own["items"].as_array().unwrap();
    assert!(own.iter().all(|item| item["id"] == project.as_str()));
    let n = 4;
    w.fix(&project);

    w.delete(&docs[n]);
    w.without_counted_values();
    w.settle();
    assert_eq!(w.state(&project), unchanged(), "只少不多");
    assert_eq!(w.add(&names[n]), docs[n]);
    parse(&w, &docs[n], 2, "再导入", &content(n));
    w.settle();
    assert_eq!(w.state(&project), recurred(6));
}

/// 换新版前后注销又导回来，编号全换。两种次序：旧版里注销、没算就升级，头一次计算之前又导回来；
/// 升级后先算完一次，再注销、再导回来（`calculated`）。
/// `id` 是处置过的发现，`doc` 是注销又导回来的那份。
struct ReturnedEarly<'a> {
    w: &'a World,
    id: &'a str,
    name: &'a str,
    doc: &'a str,
    content: &'a [String],
}

impl ReturnedEarly<'_> {
    fn check(&self, calculated: bool, news: u64, total: u64, documents: u64) {
        let count = || {
            let shown = self.w.show(self.id)["finding"].clone();
            let number = |field: &str| shown[field].as_u64().unwrap();
            // 前一个只数列出的样例，后一个是实际处数。没有分类处数的发现后一个是 0。
            let listed = number("evidence_count");
            (listed, self.w.counted(self.id), number("document_count"))
        };
        self.w.fix(self.id);
        let before = count();
        assert_eq!((before.0.max(before.1), before.2), (total, documents));
        if calculated {
            self.w.without_counted_values();
            command(&self.w.engine, "finding.run", json!({"all":true}));
            assert_eq!(self.w.state(self.id), unchanged(), "只是升级");
            self.w.delete(self.doc);
            self.w.settle();
        } else {
            self.w.delete(self.doc);
            self.w.without_counted_values();
        }
        assert_eq!(self.w.add(self.name), self.doc);
        parse(self.w, self.doc, 2, "再导入", self.content);
        self.w.settle();
        assert_eq!(
            self.w.state(self.id),
            recurred(news),
            "先算过一次：{calculated}"
        );
        assert_eq!(count(), before, "回来以后照实算");
    }
}

#[test]
fn grf_008_personal_information_returned_before_the_first_calculation_recurs() {
    for calculated in [false, true] {
        let w = World::new();
        let names: Vec<_> = (0..26).map(|n| format!("算之前导回的名单 {n}")).collect();
        let docs: Vec<_> = names.iter().map(|name| w.add(name)).collect();
        let content = |n: u32| -> Vec<String> {
            (n * 10..n * 10 + 6)
                .map(|n| format!("手机：136{:04}{:04}", 2100 + n * 7, 3101 + n * 13))
                .collect()
        };
        for (n, doc) in (0..).zip(&docs) {
            parse(&w, doc, 1, "正文", &content(n));
        }
        w.settle();
        let list = command(
            &w.engine,
            "finding.list",
            json!({"type":["bulk_pii_exposure"]}),
        );
        let items = list["items"].as_array().unwrap();
        assert_eq!(items.len(), 1, "只有项目级一条：{list}");
        assert_eq!(items[0]["subject"]["kind"], "project");
        ReturnedEarly {
            w: &w,
            id: items[0]["id"].as_str().unwrap(),
            name: &names[4],
            doc: &docs[4],
            content: &content(4),
        }
        .check(calculated, 6, 156, 26);
    }
}

#[test]
fn grf_008_credential_store_returned_before_the_first_calculation_recurs() {
    for calculated in [false, true] {
        let w = World::new();
        let name = "算之前导回的凭据清单";
        let doc = w.add(name);
        let content = lines(800, 25);
        parse(&w, &doc, 1, "正文", &content);
        w.settle();
        ReturnedEarly {
            w: &w,
            id: &w.id(&doc, "bulk_credential_exposure"),
            name,
            doc: &doc,
            content: &content,
        }
        .check(calculated, 25, 25, 1);
    }
}

#[test]
fn grf_008_plaintext_credential_returned_before_the_first_calculation_recurs() {
    for calculated in [false, true] {
        let w = World::new();
        let name = "算之前导回的单条口令";
        let doc = w.add(name);
        let content = lines(830, 1);
        parse(&w, &doc, 1, "正文", &content);
        w.settle();
        ReturnedEarly {
            w: &w,
            id: &w.id(&doc, "plaintext_credential"),
            name,
            doc: &doc,
            content: &content,
        }
        .check(calculated, 1, 1, 1);
    }
}

#[test]
fn grf_008_password_reuse_returned_before_the_first_calculation_recurs() {
    for calculated in [false, true] {
        let w = World::new();
        let names = ["复用里没动过的", "复用里算之前导回的"];
        let docs = names.map(|name| w.add(name));
        let texts = [0, 1].map(|n| vec![format!("username=early-{n}\n{}", secret(840))]);
        for (doc, text) in docs.iter().zip(&texts) {
            parse(&w, doc, 1, "正文", text);
        }
        w.settle();
        let id = w.id(&docs[0], "password_reuse");
        let shown = w.show(&id)["finding"].clone();
        let total = shown["evidence_count"].as_u64().unwrap();
        let own = w.show(&id)["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["reference"]["document_id"] == docs[1].as_str())
            .count() as u64;
        assert!(own > 0 && own < total, "两份各有证据：{own}/{total}");
        ReturnedEarly {
            w: &w,
            id: &id,
            name: names[1],
            doc: &docs[1],
            content: &texts[1],
        }
        .check(calculated, own, total, 2);
    }
}

#[test]
fn grf_007_only_the_document_that_left_makes_a_project_summary_recur() {
    let w = World::new();
    let phones = |from: u32| -> Vec<String> {
        (from..from + 70)
            .map(|n| format!("手机：135{:04}{:04}", 2100 + n * 7, 3101 + n * 13))
            .collect()
    };
    let names = ["留着的名单", "注销再导入的名单"];
    let docs = names.map(|name| w.add(name));
    let parse_all = |generation: u32, head: &str| {
        for (doc, from) in docs.iter().zip([0, 70]) {
            parse(&w, doc, generation, head, &phones(from));
        }
        w.settle();
    };
    parse_all(1, "正文");
    let list = command(
        &w.engine,
        "finding.list",
        json!({"type":["bulk_pii_exposure"]}),
    );
    let project = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["subject"]["kind"] == "project")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let own = docs.each_ref().map(|doc| w.id(doc, "bulk_pii_exposure"));
    let all = [&project, &own[0], &own[1]];
    all.iter().for_each(|id| w.fix(id));
    parse_all(2, "只重新解析");
    for id in all {
        assert_eq!(w.state(id), unchanged(), "一份都没注销");
    }
    w.delete(&docs[1]);
    w.settle();
    assert_eq!(w.state(&project), unchanged(), "只少不多");
    assert_eq!(w.add(names[1]), docs[1]);
    parse(&w, &docs[1], 3, "再导入", &phones(70));
    w.settle();
    assert_eq!(w.state(&project), recurred(70));
    assert_eq!(w.state(&own[0]), unchanged(), "没离开过的那份不变");
    assert_eq!(w.state(&own[1]), recurred(70));
}

#[test]
fn grf_008_old_result_with_its_details_still_on_the_finding_row_is_checked_by_count() {
    // 更早的版本把明细放在发现那一行，升级时没有搬。
    let w = World::new();
    let doc = w.add("明细还在旧位置");
    parse(&w, &doc, 1, "正文", &lines(900, 30));
    w.settle();
    let id = w.id(&doc, "bulk_credential_exposure");
    w.fix(&id);
    w.without_counted_values();
    w.session
        .db
        .tamper_for_tests(
            "UPDATE rsk_finding SET payload=(SELECT b.payload FROM rsk_finding_body b WHERE b.finding_id=id);
             DELETE FROM rsk_finding_body",
        )
        .unwrap();
    let run = command(&w.engine, "finding.run", json!({"all":true}));
    assert_eq!(w.state(&id), unchanged());
    assert_eq!(run["count_only"], json!([id]), "超过样例上限的只核处数");
}

#[test]
fn grf_008_document_without_counted_values_is_checked_against_old_results_once() {
    let w = World::new();
    let doc = w.add("起先没有要计入的");
    w.parse(&doc, 1, &["只有说明"]);
    w.settle();
    let rows = || {
        w.session
            .db
            .read(|view| {
                view.query_all(
                    "SELECT category,deleted,created_hlc FROM rsk_counted_value ORDER BY category,entity_id",
                    &[],
                    |row| Ok((row.get_text(0)?, row.get_i64(1)?, row.get_i64(2)?)),
                )
            })
            .unwrap()
    };
    let before = rows();
    assert_eq!(before.len(), 1);
    assert_eq!((before[0].0.as_str(), before[0].1), ("checked", 1));
    command(&w.engine, "finding.run", json!({"all":true}));
    assert_eq!(rows(), before, "核过一次就不再改");

    parse(&w, &doc, 2, "后来写进了口令", &lines(950, 6));
    w.settle();
    let id = w.id(&doc, "bulk_credential_exposure");
    assert_eq!(w.counted(&id), 6);
    w.fix(&id);
    parse(&w, &doc, 3, "又多一个", &lines(950, 7));
    w.settle();
    assert_eq!(w.state(&id), recurred(1));
}

fn receipt_change(run: &serde_json::Value, id: &str, title: &str, from: &str, to: &str) {
    let changes = run["risk_changes"].as_array().expect("风险变化名单");
    let item = changes
        .iter()
        .find(|item| item["id"] == id)
        .unwrap_or_else(|| panic!("回执缺少 {id}：{run}"));
    assert!(
        item["title"]
            .as_str()
            .is_some_and(|value| value.starts_with(title)),
        "发现标题：期望以 {title} 开头，实际 {}",
        item["title"]
    );
    assert_eq!(item["from"], from, "变化前");
    assert_eq!(item["to"], to, "变化后");
    assert_eq!(run["risk_changes_total"], changes.len(), "回执总数");
}

fn receipt_change_by_title(run: &serde_json::Value, title: &str, from: &str, to: &str) {
    let changes = run["risk_changes"].as_array().expect("风险变化名单");
    let item = changes
        .iter()
        .find(|item| {
            item["title"]
                .as_str()
                .is_some_and(|value| value.starts_with(title))
        })
        .unwrap_or_else(|| panic!("回执缺少标题 {title}：{run}"));
    let id = item["id"].as_str().expect("变化发现 ID");
    assert!(id.starts_with("fnd_"), "变化发现编号：{id}");
    receipt_change(run, id, title, from, to);
}

fn project_finding_id(world: &World) -> String {
    command(
        &world.engine,
        "finding.list",
        json!({"type":["bulk_pii_exposure"]}),
    )["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["subject"]["kind"] == "project")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn receipt_phone_values(from: u32, count: u32) -> Vec<String> {
    (from..from + count)
        .map(|n| format!("手机：139{:04}{:04}", 2100 + n * 7, 3101 + n * 13))
        .collect()
}

fn tamper_finding_to_low(world: &World, id: &str) {
    world
        .session
        .db
        .tamper_for_tests(&format!(
            "UPDATE rsk_finding SET payload=json_set(payload,'$.severity.level','info','$.score.score',0.1) WHERE id='{id}';\
             UPDATE rsk_finding_body SET payload=json_set(payload,'$.severity.level','info','$.score.score',0.1) WHERE finding_id='{id}' AND deleted=0"
        ))
        .unwrap();
}

fn tamper_finding_to_critical(world: &World, id: &str) {
    world
        .session
        .db
        .tamper_for_tests(&format!(
            "UPDATE rsk_finding SET payload=json_set(payload,'$.severity.level','critical','$.score.score',9.9) WHERE id='{id}';\
             UPDATE rsk_finding_body SET payload=json_set(payload,'$.severity.level','critical','$.score.score',9.9) WHERE finding_id='{id}' AND deleted=0"
        ))
        .unwrap();
}

fn enqueue_all(world: &World, docs: &[String]) {
    world
        .session
        .db
        .write(
            OpSpec::new(AuditAction::RiskAnalyze, world.session.via).target(&world.session.id),
            |tx| {
                for doc in docs {
                    super::super::store::enqueue_plan(tx, doc, "all")?;
                }
                Ok::<_, crate::infra::db::SqlError>(())
            },
        )
        .unwrap();
}

#[test]
fn grf_008_finding_run_receipts_cover_document_changes() {
    let severe = vec![
        "username=admin".to_owned(),
        "password=Synthetic-Receipt-1-u73!".to_owned(),
    ];

    let changed = World::new();
    let doc = changed.add("普通发现等级变化");
    parse(&changed, &doc, 1, "正文", &severe);
    changed.publish();
    command(&changed.engine, "finding.run", json!({}));
    let id = changed.id(&doc, "privileged_account_exposure");
    tamper_finding_to_low(&changed, &id);
    parse(&changed, &doc, 2, "同一处重算", &severe);
    changed.publish();
    let changed_run = command(&changed.engine, "finding.run", json!({}));
    receipt_change_by_title(&changed_run, "高权限账号暴露", "提示 0.10", "低 1.40");

    let gone = World::new();
    let doc = gone.add("普通发现消失");
    parse(&gone, &doc, 1, "正文", &severe);
    gone.settle();
    parse(&gone, &doc, 2, "资料已清空", &[]);
    gone.publish();
    let gone_run = command(&gone.engine, "finding.run", json!({}));
    receipt_change_by_title(&gone_run, "高权限账号暴露", "低 1.40", "已消失");
}

#[test]
fn grf_008_finding_run_receipts_cover_project_pii_changes() {
    let first = receipt_phone_values(0, 70);
    let second = receipt_phone_values(70, 70);

    let changed = World::new();
    let docs = [
        changed.add("项目个人信息等级变化甲"),
        changed.add("项目个人信息等级变化乙"),
    ];
    parse(&changed, &docs[0], 1, "甲", &first);
    parse(&changed, &docs[1], 1, "乙", &second);
    changed.settle();
    let _ = project_finding_id(&changed);
    let mut more = first.clone();
    more.extend(receipt_phone_values(200, 70));
    parse(&changed, &docs[0], 2, "甲增加三人", &more);
    changed.publish();
    let changed_run = command(&changed.engine, "finding.run", json!({}));
    receipt_change_by_title(&changed_run, "大量个人信息暴露", "低 1.80", "中 3.50");

    let gone = World::new();
    let docs = [
        gone.add("项目个人信息消失甲"),
        gone.add("项目个人信息消失乙"),
    ];
    parse(&gone, &docs[0], 1, "甲", &first);
    parse(&gone, &docs[1], 1, "乙", &second);
    gone.settle();
    let _ = project_finding_id(&gone);
    parse(&gone, &docs[0], 2, "甲清空", &[]);
    parse(&gone, &docs[1], 2, "乙清空", &[]);
    gone.publish();
    let gone_run = command(&gone.engine, "finding.run", json!({}));
    receipt_change_by_title(&gone_run, "大量个人信息暴露", "低 1.80", "已消失");
}

#[test]
fn grf_008_finding_run_receipts_report_document_reappearance_as_new() {
    let severe = vec![
        "username=admin".to_owned(),
        "password=Synthetic-Receipt-1-u73!".to_owned(),
    ];
    let world = World::new();
    let doc = world.add("普通发现重新出现");
    parse(&world, &doc, 1, "正文", &severe);
    world.settle();
    parse(&world, &doc, 2, "资料已清空", &[]);
    world.publish();
    command(&world.engine, "finding.run", json!({}));
    parse(&world, &doc, 3, "资料恢复", &severe);
    world.publish();
    let run = command(&world.engine, "finding.run", json!({"all":true}));
    receipt_change_by_title(&run, "高权限账号暴露", "新增", "低 1.40");
}

#[test]
fn grf_008_finding_run_receipts_report_project_pii_reappearance_as_new() {
    let first = receipt_phone_values(0, 70);
    let second = receipt_phone_values(70, 70);
    let world = World::new();
    let docs = [
        world.add("项目个人信息重新出现甲"),
        world.add("项目个人信息重新出现乙"),
    ];
    parse(&world, &docs[0], 1, "甲", &first);
    parse(&world, &docs[1], 1, "乙", &second);
    world.settle();
    let _ = project_finding_id(&world);
    parse(&world, &docs[0], 2, "甲清空", &[]);
    parse(&world, &docs[1], 2, "乙清空", &[]);
    world.publish();
    command(&world.engine, "finding.run", json!({}));
    parse(&world, &docs[0], 3, "甲恢复", &first);
    parse(&world, &docs[1], 3, "乙恢复", &second);
    world.publish();
    let run = command(&world.engine, "finding.run", json!({"all":true}));
    receipt_change_by_title(&run, "大量个人信息暴露", "新增", "低 1.80");
}

#[test]
fn grf_008_finding_run_receipts_sort_gone_and_limit_the_full_change_set() {
    let world = World::new();
    let docs = (0..20)
        .map(|index| world.add(&format!("回执排序资料 {index}")))
        .collect::<Vec<_>>();
    let phones = (0..1050)
        .map(|index| format!("手机：139{:08}", 20_000_000 + index))
        .collect::<Vec<_>>();
    for (index, doc) in docs.iter().enumerate() {
        parse(&world, doc, 1, &format!("正文 {index}"), &phones[..70]);
    }
    world.settle();
    let ids = docs
        .iter()
        .map(|doc| world.id(doc, "bulk_pii_exposure"))
        .collect::<Vec<_>>();
    let high = (5..docs.len()).min_by_key(|&index| &ids[index]).unwrap();
    parse(&world, &docs[high], 2, "本轮高等级资料", &phones);
    world.settle();

    for (index, id) in ids.iter().enumerate() {
        if index < 5 {
            tamper_finding_to_critical(&world, id);
        } else {
            tamper_finding_to_low(&world, id);
        }
    }
    for (index, doc) in docs.iter().enumerate().filter(|(index, _)| *index < 5) {
        parse(&world, doc, 2, &format!("清空 {index}"), &[]);
    }
    world.publish();
    enqueue_all(&world, &docs);
    // 新增与消失的资料数相等，项目级汇总标题也保持一致。
    let new_docs = (0..5)
        .map(|index| {
            let doc = world.add(&format!("回执排序新增 {index}"));
            parse(
                &world,
                &doc,
                1,
                &format!("新增中等级 {index}"),
                &phones[..140],
            );
            doc
        })
        .collect::<Vec<_>>();
    world.publish();
    let run = command(&world.engine, "finding.run", json!({"all":true}));
    let mut new_ids = new_docs
        .iter()
        .map(|doc| world.id(doc, "bulk_pii_exposure"))
        .collect::<Vec<_>>();
    new_ids.sort_unstable();
    assert_eq!(run["risk_changes_total"], 25, "完整变化名单：{run}");
    let changes = run["risk_changes"].as_array().expect("回执名单");
    let actual = changes
        .iter()
        .map(|row| {
            [
                row["id"].as_str().unwrap(),
                row["from"].as_str().unwrap(),
                row["to"].as_str().unwrap(),
            ]
        })
        .collect::<Vec<_>>();

    let mut gone = ids[..5]
        .iter()
        .map(|id| [id.as_str(), "严重 9.90", "已消失"])
        .collect::<Vec<_>>();
    gone.sort_unstable();
    let mut upgrades = ids[5..]
        .iter()
        .map(|id| {
            [
                id.as_str(),
                "提示 0.10",
                if id == &ids[high] {
                    "高 5.30"
                } else {
                    "低 1.80"
                },
            ]
        })
        .collect::<Vec<_>>();
    upgrades.sort_unstable();
    gone.extend(new_ids.iter().map(|id| [id.as_str(), "新增", "中 3.50"]));
    gone.extend(upgrades.into_iter().take(10));
    assert_eq!(actual, gone);
}

#[test]
fn grf_008_finding_run_receipts_accumulate_changes_across_segments() {
    let values = lines(500, 6);
    let world = World::new();
    let docs: Vec<_> = (0..4)
        .map(|index| world.add(&format!("回执分段资料 {index}")))
        .collect();
    for (index, doc) in docs.iter().enumerate() {
        parse(&world, doc, 1, &format!("正文 {index}"), &values);
    }
    world.settle();
    for doc in &docs {
        let id = world.id(doc, "bulk_credential_exposure");
        tamper_finding_to_low(&world, &id);
        parse(&world, doc, 2, "重算", &values);
    }
    world.publish();
    let snapshot = |world: &World| {
        let list = command(
            &world.engine,
            "finding.list",
            json!({"include_gone":true,"limit":1000}),
        );
        list["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| {
                let id = item["id"].as_str().unwrap().to_owned();
                if item["state"] == "gone" {
                    (id, None)
                } else {
                    let severity = match item["severity"].as_str().unwrap() {
                        "critical" => "严重",
                        "high" => "高",
                        "medium" => "中",
                        "low" => "低",
                        "info" => "提示",
                        other => panic!("未知严重度 {other}"),
                    };
                    (
                        id,
                        Some((
                            item["title"].as_str().unwrap().to_owned(),
                            format!("{severity} {:.2}", item["score"].as_f64().unwrap()),
                        )),
                    )
                }
            })
            .collect::<std::collections::BTreeMap<String, Option<(String, String)>>>()
    };
    let changes =
        |before: &std::collections::BTreeMap<String, Option<(String, String)>>,
         after: &std::collections::BTreeMap<String, Option<(String, String)>>| {
            let ids = before
                .keys()
                .chain(after.keys())
                .cloned()
                .collect::<std::collections::BTreeSet<_>>();
            ids.into_iter()
                .filter_map(|id| match (before.get(&id), after.get(&id)) {
                    (None, Some(Some((title, label)))) => {
                        Some((id, (title.clone(), "新增".to_owned(), label.clone())))
                    }
                    (Some(Some((title, label))), Some(None)) => {
                        Some((id, (title.clone(), label.clone(), "已消失".to_owned())))
                    }
                    (Some(Some((old_title, old_label))), Some(Some((new_title, new_label))))
                        if old_title != new_title || old_label != new_label =>
                    {
                        Some((
                            id,
                            (new_title.clone(), old_label.clone(), new_label.clone()),
                        ))
                    }
                    _ => None,
                })
                .collect::<std::collections::BTreeMap<String, (String, String, String)>>()
        };
    let receipt = |run: &Value| {
        let rows = run["risk_changes"].as_array().cloned().unwrap_or_default();
        rows.iter()
            .map(|item| {
                (
                    item["id"].as_str().unwrap().to_owned(),
                    (
                        item["title"].as_str().unwrap().to_owned(),
                        item["from"].as_str().unwrap().to_owned(),
                        item["to"].as_str().unwrap().to_owned(),
                    ),
                )
            })
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let before_first = snapshot(&world);
    let first_segments = Arc::new(AtomicUsize::new(0));
    let first_segments_for_hook = Arc::clone(&first_segments);
    let first = super::super::run::with_test_segment_written(
        move |_| {
            first_segments_for_hook.fetch_add(1, Ordering::Relaxed);
        },
        || {
            super::super::run::with_test_evidence_segment_limit(0, || {
                super::super::run::with_test_segment_stop_after(1, || {
                    command(&world.engine, "finding.run", json!({"all":true}))
                })
            })
        },
    );
    let after_first = snapshot(&world);
    let expected_first = changes(&before_first, &after_first);
    let actual_first = receipt(&first);
    assert!(
        first["interrupted"].as_bool().unwrap_or(false)
            || first["yielded"].as_bool().unwrap_or(false)
            || first["budget_reached"].as_bool().unwrap_or(false),
        "中断轮次必须标记未完成：{first}"
    );
    assert!(
        !expected_first.is_empty(),
        "中断轮次必须提交并产生变化：{first}"
    );
    assert_eq!(
        first["risk_changes_total"].as_u64(),
        Some(expected_first.len() as u64),
        "中断轮次总数不符：前={before_first:?} 后={after_first:?} 回执={first}"
    );
    assert_eq!(actual_first, expected_first, "中断轮次回执不符：{first}");
    let before_second = after_first.clone();
    let second_segments = Arc::new(AtomicUsize::new(0));
    let second_segments_for_hook = Arc::clone(&second_segments);
    let second = super::super::run::with_test_segment_written(
        move |_| {
            second_segments_for_hook.fetch_add(1, Ordering::Relaxed);
        },
        || {
            super::super::run::with_test_evidence_segment_limit(0, || {
                command(&world.engine, "finding.run", json!({"all":true}))
            })
        },
    );
    let after_second = snapshot(&world);
    let expected_second = changes(&before_second, &after_second);
    let actual_second = receipt(&second);
    assert!(
        !expected_second.is_empty(),
        "续算轮次必须产生变化：{second}"
    );
    assert_eq!(
        second["risk_changes_total"].as_u64(),
        Some(expected_second.len() as u64),
        "续算轮次总数不符：前={before_second:?} 后={after_second:?} 回执={second}"
    );
    assert_eq!(actual_second, expected_second, "续算轮次回执不符：{second}");
    assert!(
        first_segments.load(Ordering::Relaxed) >= 1,
        "中断轮次必须至少提交一段：{first}"
    );
    assert!(
        second_segments.load(Ordering::Relaxed) >= 1,
        "续算轮次必须至少提交一段：{second}"
    );

    let baseline = World::new();
    let baseline_docs: Vec<_> = (0..4)
        .map(|index| baseline.add(&format!("回执分段资料 {index}")))
        .collect();
    for (index, doc) in baseline_docs.iter().enumerate() {
        parse(&baseline, doc, 1, &format!("正文 {index}"), &values);
    }
    baseline.settle();
    for doc in &baseline_docs {
        let id = baseline.id(doc, "bulk_credential_exposure");
        tamper_finding_to_low(&baseline, &id);
        parse(&baseline, doc, 2, "重算", &values);
    }
    baseline.publish();
    command(&baseline.engine, "finding.run", json!({"all":true}));
    let mut final_interrupted = snapshot(&world)
        .values()
        .filter_map(|item| item.as_ref())
        .cloned()
        .collect::<Vec<_>>();
    let mut final_baseline = snapshot(&baseline)
        .values()
        .filter_map(|item| item.as_ref())
        .cloned()
        .collect::<Vec<_>>();
    final_interrupted.sort();
    final_baseline.sort();
    assert_eq!(
        final_interrupted, final_baseline,
        "中断再续最终清单必须等于一次跑完"
    );
}

#[test]
fn grf_008_risk_receipt_orders_upgrades_by_the_previous_level() {
    let world = World::new();
    let docs = [world.add("回执升档甲"), world.add("回执升档乙")];
    let phones = [receipt_phone_values(0, 70), receipt_phone_values(70, 70)];
    for (index, doc) in docs.iter().enumerate() {
        parse(&world, doc, 1, &format!("升档资料 {index}"), &phones[index]);
    }
    world.settle();
    let ids = docs
        .each_ref()
        .map(|doc| world.id(doc, "bulk_pii_exposure"));
    let (small, large) = if ids[0] < ids[1] { (0, 1) } else { (1, 0) };
    parse(&world, &docs[small], 2, "乙清空", &[]);
    world.settle();

    let mut more = phones[large].clone();
    more.extend(receipt_phone_values(140, 70));
    parse(&world, &docs[small], 3, "乙恢复", &phones[small]);
    parse(&world, &docs[large], 2, "甲增加", &more);
    world.publish();
    let run = command(&world.engine, "finding.run", json!({"all":true}));
    let changes = run["risk_changes"].as_array().unwrap();
    let document_changes = changes
        .iter()
        .filter(|row| ids.iter().any(|id| row["id"] == *id))
        .collect::<Vec<_>>();
    assert_eq!(document_changes.len(), 2);
    let added = document_changes
        .iter()
        .find(|row| row["id"] == ids[small])
        .unwrap();
    let upgraded = document_changes
        .iter()
        .find(|row| row["id"] == ids[large])
        .unwrap();
    assert_eq!(added["from"], "新增");
    assert!(added["to"].as_str().unwrap().starts_with("低 "));
    assert!(upgraded["from"].as_str().unwrap().starts_with("低 "));
    assert!(upgraded["to"].as_str().unwrap().starts_with("中 "));
    assert_eq!(
        document_changes
            .iter()
            .map(|row| row["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [&ids[small], &ids[large]]
    );
}
