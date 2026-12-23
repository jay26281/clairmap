//! 汇总类发现按实际计入的值判断新增，列出的样例只用来看。

use serde_json::json;

use super::{command, reparse::*};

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

    /// 旧版留下的样子：没有计入名单。
    fn without_counted_values(&self) {
        self.session
            .db
            .tamper_for_tests(
                "DELETE FROM rsk_counted_value; UPDATE rsk_finding SET fingerprint='old';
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
fn grf_007_document_deleted_and_imported_again_is_not_newly_counted() {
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
    assert_eq!(w.state(&id), unchanged());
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
        assert_eq!(w.state(&id), unchanged(), "换了编号：{renumbered}");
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
    assert_eq!(w.state(&id), unchanged());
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
            command(&w.engine, "pipeline.run", json!({"segment":["risk"]}));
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
