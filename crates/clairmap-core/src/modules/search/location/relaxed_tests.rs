use super::*;
use crate::modules::ingest::test_support::{TestProject, write_tx};
use crate::test_support::publish_relaxed_mentions;
use serde_json::json;

const RELAXED_VALUE: &str = "FictionOne4";
const RULE_VALUE: &str = "192.0.2.42";
const BODY: &str = "交接保留 FictionOne4 ，旧口令稍后轮换；节点 192.0.2.42 已确认。";

struct Fixture {
    project: TestProject,
    document: String,
    rule: String,
    relaxed: String,
}

impl Fixture {
    fn new() -> Self {
        let project = TestProject::new();
        let engine = project.env.engine();
        let added = engine
            .run_command("note.add", json!({"text": "虚构夹具", "no_parse": true}))
            .expect("登记测试资料");
        let document = added.data["document_id"]
            .as_str()
            .expect("文档 ID")
            .to_owned();
        graph::stage_paragraphs(&project.session, &document, 0, false, &[BODY]);
        assert_eq!(
            publish_relaxed_mentions(&engine, &document, |raw| raw == RELAXED_VALUE),
            1
        );
        let mentions = engine
            .run_command("mention.list", json!({"doc": document}))
            .expect("列出已发布提及");
        let find = |expected: &str| {
            mentions.data["items"]
                .as_array()
                .expect("提及清单")
                .iter()
                .find(|item| item["raw"] == expected)
                .expect("已有提及")["id"]
                .as_str()
                .expect("提及 ID")
                .to_owned()
        };
        Self {
            project,
            document,
            rule: find(RULE_VALUE),
            relaxed: find(RELAXED_VALUE),
        }
    }

    fn check(
        &self,
        id: &str,
        rule_current: bool,
        offset: u32,
        budget: &mut EvidenceBudget,
    ) -> ReadResult<Option<CheckedMention>> {
        self.project
            .runtime
            .global
            .read(|global| {
                Ok(self.project.session.db.read(|view| {
                    Ok(graph::with_snapshot(view, global, |snap| {
                        let generation = parse::search_generation(view, &self.document)?
                            .expect("测试资料有生效解析代");
                        let loc = extract::evidence_location(view, id)?.expect("提及仍存在");
                        assert!(!loc.retired);
                        let scope = Scope {
                            project: &self.project.project_id,
                            document: &self.document,
                            epoch: ingest::location_document(view, &self.document)?
                                .expect("资料可见"),
                        };
                        let span = Span {
                            start: loc.span.start + offset,
                            end: loc.span.end + offset,
                        };
                        checked_mention(
                            snap,
                            &scope,
                            generation,
                            id,
                            (&loc.block_id, span, &loc.parts),
                            mention_revision(loc.revision, &loc.revision_by)?,
                            rule_current,
                            budget,
                        )
                    }))
                }))
            })
            .expect("读取全局库")
            .expect("读取项目库")
    }
}

#[test]
fn prv_003_relaxed_mention_rejects_old_partition_with_same_block_after_reparse() {
    let fixture = Fixture::new();
    let mut budget = EvidenceBudget::default();
    assert!(
        fixture
            .check(&fixture.relaxed, true, 0, &mut budget)
            .unwrap()
            .is_some()
    );
    graph::stage_paragraphs(
        &fixture.project.session,
        &fixture.document,
        1,
        false,
        &[BODY],
    );
    assert!(
        fixture
            .check(&fixture.rule, true, 0, &mut budget)
            .unwrap()
            .is_some()
    );
    assert!(
        fixture
            .check(&fixture.relaxed, true, 0, &mut budget)
            .unwrap()
            .is_none()
    );
}

#[test]
fn prv_003_relaxed_mention_requires_current_rules() {
    let fixture = Fixture::new();
    let mut budget = EvidenceBudget::default();
    assert!(
        fixture
            .check(&fixture.relaxed, true, 0, &mut budget)
            .unwrap()
            .is_some()
    );
    assert!(
        fixture
            .check(&fixture.relaxed, false, 0, &mut budget)
            .unwrap()
            .is_none()
    );
}

#[test]
fn prv_003_relaxed_and_strict_mentions_reject_mismatched_text() {
    let fixture = Fixture::new();
    for id in [&fixture.rule, &fixture.relaxed] {
        assert!(
            fixture
                .check(id, true, 0, &mut EvidenceBudget::default())
                .unwrap()
                .is_some()
        );
        assert!(matches!(
            fixture.check(id, true, 1, &mut EvidenceBudget::default()),
            Err(ReadError::Sql(error)) if error == SqlError::row_shape(0)
        ));
    }
}

#[test]
fn prv_003_relaxed_and_strict_mentions_charge_the_shared_evidence_budget() {
    let fixture = Fixture::new();
    let ids = [&fixture.rule, &fixture.relaxed];
    let before = ids.map(|id| {
        let mut budget = EvidenceBudget::default();
        assert!(fixture.check(id, true, 0, &mut budget).unwrap().is_some());
        budget.0
    });
    // 只延长同一块原文，固定解析代、提及、图谱支持和命中区间。
    let suffix = " 补充正文。".repeat(120);
    write_tx(&fixture.project.session, |tx| {
        let loc =
            extract::evidence_location(&tx.query_view(), &fixture.relaxed)?.expect("已有测试提及");
        let updated =
            parse::pad_block_text_for_test(tx, &fixture.document, 0, &loc.block_id, "", &suffix)?;
        assert_eq!(updated, 1);
        Ok::<_, SqlError>(())
    });
    for (id, original_cost) in ids.into_iter().zip(before) {
        let mut budget = EvidenceBudget::default();
        assert!(fixture.check(id, true, 0, &mut budget).unwrap().is_some());
        assert_eq!(budget.0, original_cost + suffix.len());
        let mut boundary = EvidenceBudget(MAX_EVIDENCE_BYTES - budget.0);
        assert!(fixture.check(id, true, 0, &mut boundary).unwrap().is_some());
        assert_eq!(boundary.0, MAX_EVIDENCE_BYTES);
        let mut over = EvidenceBudget(MAX_EVIDENCE_BYTES - budget.0 + 1);
        assert!(matches!(
            fixture.check(id, true, 0, &mut over),
            Err(ReadError::Budget)
        ));
    }
}
