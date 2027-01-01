//! 同一只读快照中逐页对照排序短键与旧逐边核验。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use clairmap_contracts::entity::{EntitySort, EntitySummary};
use clairmap_contracts::extract_cmd::ConfidenceBand;
use clairmap_contracts::ontology::{OntologyPhase, Status};
use clairmap_contracts::worker::Reason;

use super::*;
use crate::infra::db::{Db, Query, parse_enum};
use crate::infra::ids::HmacIds;
use crate::modules::project::{self, ProjectSession};
use crate::modules::resolve::{
    EntityRanking, ranked_entity_page, ranked_entity_page_reference, with_reference_entity_rank,
};
use crate::runtime::test_support::Env;

const FIRST: &str = "节点 198.51.100.23 端口 8443/tcp\n198.51.100.23\n198.51.100.24\n综合事务组";
const SECOND: &str = "节点 198.51.100.24 端口 9443/tcp\n198.51.100.25\n综合事务组";
const DICTIONARY: &str = r#"
format_version = 1
id = "example.ranking"
name = "虚构排序词典"
version = "1.0.0"
kind = "keywords"
produces = "department"
[[entries]]
key = "综合事务组"
"#;

struct Fixture {
    env: Env,
    writer: Engine,
    reader: Engine,
    docs: [String; 2],
    notes: [String; 2],
    backup_dir: PathBuf,
    saved_secondary: (String, String),
    secondary_removed: bool,
    inputs_changed: bool,
    applied_merges: usize,
    skipped_merges: usize,
    dict: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let env = Env::new();
        drop(env.init());
        std::fs::write(
            env.data_dir().join("config.toml"),
            "[performance]\nhigh_throughput = true\n",
        )
        .unwrap();
        let writer = env.engine();
        let reader = env.engine().with_via(Via::Gui);
        let backup_dir = env.root().join("saved");
        std::fs::create_dir(&backup_dir).unwrap();
        let dict = env.root().join("dict.toml");
        std::fs::write(&dict, DICTIONARY).unwrap();
        let mut fixture = Self {
            env,
            writer,
            reader,
            backup_dir,
            dict,
            docs: Default::default(),
            notes: Default::default(),
            saved_secondary: Default::default(),
            secondary_removed: false,
            inputs_changed: false,
            applied_merges: 0,
            skipped_merges: 0,
        };
        fixture.put(0, FIRST);
        fixture.put(1, SECOND);
        fixture.extract(false);
        fixture.saved_secondary = (fixture.docs[1].clone(), fixture.notes[1].clone());
        fixture.save();
        fixture
    }

    fn session(engine: &Engine) -> ProjectSession {
        let runtime = engine.runtime().expect("打开项目");
        project::open_session_for_write(&runtime.project_env(), &runtime.default_project_id)
            .expect("打开项目会话")
    }

    fn put(&mut self, index: usize, text: &str) {
        let result = command_ok(
            &self.writer,
            "note.add",
            json!({"text":text,"no_parse":true}),
        );
        self.docs[index] = result["document_id"].as_str().unwrap().to_owned();
        self.notes[index] = result["note_id"].as_str().unwrap().to_owned();
        let session = Self::session(&self.writer);
        let doc = &self.docs[index];
        let generation = session
            .db
            .read(|view| Ok(jobs::latest_task(view, doc)?.map_or(1, |task| task.generation + 1)))
            .unwrap();
        stage_paragraphs(
            &session,
            doc,
            generation,
            false,
            &text.lines().collect::<Vec<_>>(),
        );
    }

    fn extract(&self, stale: bool) {
        with_test_run_budget(Duration::from_secs(120), || {
            command_ok(&self.writer, "extract.run", json!({"stale":stale}));
        });
    }

    fn paths(&self) -> [PathBuf; 2] {
        [
            self.env.data_dir().join(crate::runtime::GLOBAL_DB_FILE),
            Self::session(&self.writer)
                .dir
                .join(project::PROJECT_DB_FILE),
        ]
    }

    fn save(&self) {
        let runtime = self.writer.runtime().unwrap();
        let session = Self::session(&self.writer);
        runtime.global.checkpoint_truncate().unwrap();
        session.db.checkpoint_truncate().unwrap();
        for path in self.paths() {
            std::fs::copy(&path, self.backup_dir.join(path.file_name().unwrap())).unwrap();
        }
    }

    fn restore(&mut self, global: bool) {
        let [outer, inner] = self.paths();
        let runtime = self.writer.runtime().unwrap();
        runtime.global.checkpoint_truncate().unwrap();
        Fixture::session(&self.writer)
            .db
            .checkpoint_truncate()
            .unwrap();
        drop(runtime);
        drop(std::mem::replace(&mut self.writer, self.env.engine()));
        drop(std::mem::replace(
            &mut self.reader,
            self.env.engine().with_via(Via::Gui),
        ));
        let path = if global { outer } else { inner };
        std::fs::copy(self.backup_dir.join(path.file_name().unwrap()), path).unwrap();
        if !global {
            (self.docs[1], self.notes[1]) = self.saved_secondary.clone();
            self.secondary_removed = false;
        }
    }

    fn split_fresh_mentions(&self, step: usize) {
        let ip = format!("198.51.100.{}", 100 + step % 140);
        command_ok(
            &self.writer,
            "rule.enable",
            json!({"target":"clairmap.network/net.ipv4-public"}),
        );
        let body = format!("{ip}\n{ip}");
        let result = command_ok(
            &self.writer,
            "note.add",
            json!({"text":body,"no_parse":true}),
        );
        let doc = result["document_id"].as_str().unwrap();
        let session = Self::session(&self.writer);
        stage_paragraphs(&session, doc, 1, false, &[&ip, &ip]);
        self.extract(false);
        self.extract(true);
        let id = HmacIds::new(session.keys.id_key())
            .entity_id(EntityType::Ip, 1, &ip)
            .unwrap();
        let mentions = session
            .db
            .read(|view| extract::graph_mentions(view, doc, 10))
            .unwrap();
        let mention = mentions
            .iter()
            .find(|mention| mention.entity_type == EntityType::Ip)
            .expect("拆分夹具必须有已发布的 IP 提及");
        command_ok(
            &self.writer,
            "entity.split",
            json!({"id":id,"mention":[mention.id],"current":true}),
        );
    }

    fn merge_listed_ips(&mut self) {
        let list = command_ok(
            &self.writer,
            "entity.list",
            json!({"type":"ip","limit":100}),
        );
        let [a, b, ..] = list["items"].as_array().unwrap().as_slice() else {
            return;
        };
        let [a, b] = [a, b].map(|item| item["id"].as_str().unwrap());
        let runtime = self.writer.runtime().unwrap();
        let project_id = &runtime.default_project_id;
        let project = project::open_project_for_read(&runtime.project_env(), project_id).unwrap();
        let blocked = project
            .read(|view| {
                let replay = resolve::load_replay(view, project_id, &runtime.client, &[]).unwrap();
                // ADR-0045：最新的人工合并先重放，只能解除横跨本次两侧的分隔。
                // 较早的合并解除过的分隔，这时也需要检查。
                Ok(replay.split_pairs_before_merges.iter().any(|(one, other)| {
                    let root = replay.canonical[one].as_str();
                    (root == a || root == b) && replay.canonical[other] == root
                }))
            })
            .unwrap();
        if blocked {
            self.skipped_merges += 1;
            return;
        }
        command_ok(
            &self.writer,
            "entity.merge",
            json!({"a":a,"b":b,"current":true}),
        );
        self.applied_merges += 1;
    }

    fn change(&mut self, action: u8, step: usize) {
        // 人工决定会先拒绝旧规则命中的具体证据。先让前面的配置变动追平，确保这几步能实际改到图谱。
        // 配置、解析和其他写入本身仍在追平前逐页对照。
        if matches!(action, 0 | 2 | 3) && self.inputs_changed {
            self.extract(false);
            self.extract(true);
            self.inputs_changed = false;
        }
        match action {
            0 => self.merge_listed_ips(),
            1 => {
                self.split_fresh_mentions(step);
                self.inputs_changed = false;
            }
            2 | 3 => {
                let visible = command_ok(
                    &self.writer,
                    "entity.list",
                    json!({"type":"ip","limit":100}),
                );
                if let Some(item) = visible["items"].as_array().unwrap().last() {
                    command_ok(
                        &self.writer,
                        if action == 2 {
                            "entity.confirm"
                        } else {
                            "entity.reject"
                        },
                        json!({"id":item["id"],"current":true}),
                    );
                }
            }
            4 => {
                let session = Self::session(&self.writer);
                write_tx(&session, |tx| {
                    tx.execute(
                        "UPDATE grf_relation SET state=CASE state WHEN 'rejected' THEN 'candidate' ELSE 'rejected' END
                         WHERE id=(SELECT min(id) FROM grf_relation WHERE deleted=0)",
                        &[],
                    )?;
                    super::super::maintenance::advance_graph_generation(tx)
                });
            }
            5 if !self.secondary_removed => {
                command_ok(
                    &self.writer,
                    "note.delete",
                    json!({"note":self.notes[1],"yes":true}),
                );
                self.secondary_removed = true;
            }
            6 if self.secondary_removed => {
                self.put(1, SECOND);
                self.extract(false);
                self.secondary_removed = false;
            }
            5 | 6 => self.extract(false),
            7 => {
                self.extract(true);
            }
            8 => {
                let session = Self::session(&self.writer);
                let doc = &self.docs[0];
                let generation = write_tx(&session, |tx| parse::requeue_document(tx, doc)).unwrap();
                let text = if step.is_multiple_of(2) {
                    FIRST
                } else {
                    "节点 198.51.100.23 端口 8080/tcp\n198.51.100.24"
                };
                stage_paragraphs(
                    &session,
                    doc,
                    generation,
                    false,
                    &text.lines().collect::<Vec<_>>(),
                );
            }
            9 => {
                let name = if step.is_multiple_of(2) {
                    "rule.disable"
                } else {
                    "rule.enable"
                };
                command_ok(&self.writer, name, json!({"target":"clairmap.finance"}));
            }
            10 => {
                let edited = DICTIONARY.replace("1.0.0", &format!("1.0.{}", step + 1));
                let edited = if step.is_multiple_of(2) {
                    edited.replace("综合事务组", "顺序测试组")
                } else {
                    edited
                };
                std::fs::write(&self.dict, edited).unwrap();
                command_ok(
                    &self.writer,
                    "dict.import",
                    json!({"path":self.dict,"to_project":true}),
                );
            }
            11 | 12 => self.restore(action == 11),
            13 => {
                let output = std::process::Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "modules::graph::tests::rank_pages::ers_002_rank_writer_child",
                        "--show-output",
                    ])
                    .env("CLAIRMAP_TEST_RANK_WRITER_ROOT", self.env.root())
                    .env(
                        "CLAIRMAP_TEST_RANK_WRITER_RULE",
                        if step.is_multiple_of(2) {
                            "rule.disable"
                        } else {
                            "rule.enable"
                        },
                    )
                    .status()
                    .unwrap();
                assert!(output.success());
            }
            _ => unreachable!(),
        }
        self.inputs_changed |= matches!(action, 5 | 6 | 8..=13);
    }
}

#[test]
fn ers_002_rank_writer_child() {
    let Some(root) = std::env::var_os("CLAIRMAP_TEST_RANK_WRITER_ROOT").map(PathBuf::from) else {
        return;
    };
    let writer = Engine::with_overrides(crate::PathOverrides {
        data_dir: Some(root.join("data")),
        key_dir: Some(root.join("keys")),
    })
    .without_clairmap_env();
    let command = std::env::var("CLAIRMAP_TEST_RANK_WRITER_RULE").unwrap();
    command_ok(
        &writer,
        &command,
        json!({"target":"clairmap.network/net.ipv4-public"}),
    );
    command_ok(
        &writer,
        "dict.import",
        json!({"path":root.join("dict.toml")}),
    );
}

/// 直接按库中发布的基础边算未校正的排序键，不走分页 SQL 或提示判断。
fn published_rank_degrees(view: &Query<'_>) -> Result<HashMap<String, u64>, SqlError> {
    let rows = view.query_all(
        // xtask-allow(R1): 测试直接读夹具的端点，独立核对排序提示。
        "SELECT a.id,b.id,a.entity_type,b.entity_type,r.relation_type,r.identity_attributes_json
         FROM grf_relation r JOIN ers_entity a ON a.id=r.from_entity_id
         JOIN ers_entity b ON b.id=r.to_entity_id
         WHERE r.deleted=0 AND r.state<>'rejected' AND a.id<>b.id
           AND a.deleted=0 AND a.state<>'rejected' AND a.id=a.canonical_id
           AND b.deleted=0 AND b.state<>'rejected' AND b.id=b.canonical_id",
        &[],
        |row| {
            let a: EntityType =
                parse_enum(row.get_str(2)?).ok_or_else(|| SqlError::row_shape(2))?;
            let b: EntityType =
                parse_enum(row.get_str(3)?).ok_or_else(|| SqlError::row_shape(3))?;
            let ty: RelationType =
                parse_enum(row.get_str(4)?).ok_or_else(|| SqlError::row_shape(4))?;
            if a.phase() != OntologyPhase::M1
                || b.phase() != OntologyPhase::M1
                || ty.phase() != OntologyPhase::M1
            {
                return Ok(None);
            }
            let mut from = row.get_text(0)?;
            let mut to = row.get_text(1)?;
            if ty.is_symmetric() && from > to {
                std::mem::swap(&mut from, &mut to);
            }
            Ok(Some((from, to, ty, row.get_text(5)?)))
        },
    )?;
    let groups: HashSet<_> = rows.into_iter().flatten().collect();
    let mut counts = HashMap::new();
    for (from, to, _, _) in groups {
        *counts.entry(from).or_default() += 1;
        *counts.entry(to).or_default() += 1;
    }
    Ok(counts)
}

fn expected_page_warning(
    snap: &resolve::Snapshot<'_, '_>,
    items: &[EntitySummary],
    sort: EntitySort,
    pending: bool,
    published_degrees: &HashMap<String, u64>,
) -> resolve::ReadResult<bool> {
    // 只有当前发布可用时才需要比较未校正的排序键。校正失败也会留下未追平的投影状态。
    if pending || snap.projection().state != ProjectionState::Current {
        return Ok(true);
    }
    for item in items {
        let differs = match sort {
            EntitySort::DegreeAsc | EntitySort::DegreeDesc => {
                item.degree != Some(published_degrees.get(&item.id).copied().unwrap_or(0))
            }
            EntitySort::EvidenceAsc | EntitySort::EvidenceDesc => {
                let count = snap.view.query_i64(
                    // xtask-allow(R1): 测试按原始支持行计数，独立核对排序提示。
                    "SELECT count(*) FROM ers_entity_mention WHERE effective_entity_id=?1 AND deleted=0",
                    &[item.id.as_str().into()],
                )?;
                item.evidence_count != count as u64
            }
            _ => false,
        };
        if differs {
            return Ok(true);
        }
    }
    Ok(false)
}

fn compare(project_db: &Db, global_db: &Db, step: usize, context: &str) -> (usize, usize) {
    global_db
        .read(|global| {
            Ok(project_db.read(|project| {
                let mut exact = 0;
                let mut provisional = 0;
                let other = [
                    EntitySort::EvidenceAsc,
                    EntitySort::EvidenceDesc,
                    EntitySort::ConfidenceAsc,
                    EntitySort::ConfidenceDesc,
                    EntitySort::ValueAsc,
                    EntitySort::ValueDesc,
                ][step % 6];
                let filter = EntityFilter {
                    types: if step % 3 == 1 {
                        &[EntityType::Ip, EntityType::Service]
                    } else {
                        &[]
                    },
                    band: (step % 4 == 1).then_some(ConfidenceBand::High),
                    state: (step % 7 == 2).then_some(Status::Candidate),
                    ..Default::default()
                };
                let keyword = (step % 5 == 3).then_some("198.51");
                let pending = super::super::maintenance::pipeline_due(project)?
                    || super::super::xref::unfinished_after_scoring_change(project)?
                    || extract::rule_extractions_waiting(project)?;
                let published_degrees = published_rank_degrees(project)?;
                for sort in [EntitySort::DegreeAsc, EntitySort::DegreeDesc, other] {
                    let walk = |reference: bool| -> resolve::ReadResult<_> {
                        let mut position = Position::default();
                        let mut pages = Vec::new();
                        loop {
                            let ranking = EntityRanking {
                                query: keyword,
                                sort: Some(sort),
                            };
                            let (page, warning) =
                                with_page_budget(project, global, None, |snap| {
                                    if reference {
                                        let page = ranked_entity_page_reference(
                                            snap,
                                            &filter,
                                            ranking,
                                            &position,
                                            2,
                                            |item| enrich_entity_list(snap, item, true),
                                        )?;
                                        Ok((page, false))
                                    } else {
                                        let (page, warning) = ranked_entity_page(
                                            snap, &filter, ranking, &position, 2, true,
                                        )?;
                                        let expected = expected_page_warning(
                                            snap, &page.items, sort, pending, &published_degrees,
                                        )?;
                                        assert_eq!(
                                            warning,
                                            expected,
                                            "{context} {sort:?} 第 {} 页：次序提示与读到的事实不同",
                                            pages.len() + 1,
                                        );
                                        Ok((page, warning))
                                    }
                                })?;
                            let next = page.next.clone();
                            pages.push((page.items, page.next, warning));
                            let Some(next) = next else { break };
                            assert!(
                                next != position && pages.len() < 50,
                                "{context} {sort:?}: 翻页不能到达末页"
                            );
                            position = next;
                        }
                        Ok(pages)
                    };
                    let new = walk(false).expect(context);
                    let old = walk(true).expect(context);
                    for (index, (items, next, warning)) in new.iter().enumerate() {
                        assert!(
                            *warning || old.get(index).is_some_and(|(reference, old_next, _)| items == reference && next == old_next),
                            "{context} {sort:?} 第 {} 页：条目、次序或续页位置不同却未提示（交付 {} 条，主线 {} 条）",
                            index + 1,
                            items.len(),
                            old.get(index).map_or(0, |(reference, _, _)| reference.len())
                        );
                        if *warning {
                            provisional += 1;
                        } else {
                            exact += 1;
                        }
                    }
                    let by_id = |pages: Vec<(Vec<EntitySummary>, Option<Position>, bool)>| {
                        let mut items: Vec<_> = pages.into_iter().flat_map(|(items, _, _)| items).collect();
                        items.sort_unstable_by(|a, b| a.id.cmp(&b.id));
                        items
                    };
                    assert!(
                        by_id(new) == by_id(old),
                        "{context} {sort:?}: 条目少、多或详情字段不同"
                    );
                }
                Ok((exact, provisional))
            }))
        })
        .unwrap()
        .unwrap()
}

const SORTS: [&str; 8] = [
    "degree_asc",
    "degree_desc",
    "evidence_asc",
    "evidence_desc",
    "confidence_asc",
    "confidence_desc",
    "value_asc",
    "value_desc",
];
const ORDER_NOTICE: &str = "graph.degree_order_pending";

fn list_from_window(engine: &Engine, params: Value) -> (Value, bool) {
    let _ = engine.take_advice();
    let page = ok(engine, "entity.list", params);
    let warning = engine.take_advice().iter().any(|a| a.code == ORDER_NOTICE);
    (page, warning)
}

fn assert_command_pages_match(engine: &Engine, mut params: Value, expect_warning: bool) -> usize {
    let mut rows = 0;
    loop {
        let (new, warning) = list_from_window(engine, params.clone());
        let (old, _) = with_reference_entity_rank(|| list_from_window(engine, params.clone()));
        assert!(new["items"] == old["items"], "名单条目或核对字段有差异");
        assert!(new["next_cursor"] == old["next_cursor"], "续页位置有差异");
        assert_eq!(warning, expect_warning);
        rows += new["items"].as_array().unwrap().len();
        if new["next_cursor"].is_null() {
            return rows;
        }
        assert!(rows < 100 && new["next_cursor"] != params["cursor"]);
        params["cursor"] = new["next_cursor"].clone();
    }
}

#[test]
fn ers_002_command_rankings_match_all_filter_and_direction_combinations() {
    let fixture = Fixture::new();
    let reader = &fixture.reader;
    let initial = ok(reader, "entity.list", json!({}));
    let score = initial["items"][0]["confidence"].as_f64().unwrap() as f32;
    let band = ConfidenceBand::of(score);
    for sort in SORTS {
        for filter in [
            json!({"type":"ip"}),
            json!({"band":band}),
            json!({"query":"１９８．５１"}),
        ] {
            let mut params = filter;
            params["sort"] = json!(sort);
            params["limit"] = json!(1);
            assert!(assert_command_pages_match(reader, params, false) > 0);
        }
    }
}

#[test]
fn ers_002_ranked_partial_page_resumes_after_the_verified_item() {
    let fixture = Fixture::new();
    let reader = &fixture.reader;
    let params = json!({"sort":"value_asc","type":"ip"});
    let expected = ok(reader, "entity.list", params.clone());
    let first = crate::commands::with_test_read_budget(Some(2), || {
        command_ok(reader, "entity.list", params.clone())
    });
    assert_eq!(first["projection"]["reason"], "budget_exceeded");
    assert!(first["items"] == json!([expected["items"][0]]));
    assert!(first["next_cursor"].is_string());
    let mut next = params;
    next["cursor"] = first["next_cursor"].clone();
    let rest = ok(reader, "entity.list", next);
    assert!(
        rest["items"].as_array().unwrap().as_slice() == &expected["items"].as_array().unwrap()[1..]
    );
}

#[test]
fn ers_002_command_warns_and_preserves_old_rule_pages_and_pending_xref() {
    let fixture = Fixture::new();
    let params = json!({"sort":"degree_desc","limit":1,"include_related":true});
    let old_count = assert_command_pages_match(&fixture.reader, params.clone(), false);
    let session = Fixture::session(&fixture.writer);
    write_tx(&session, |tx| {
        tx.execute(
            "INSERT INTO grf_xref_bucket (bucket_key,pending_revision,published_revision,pending)
             VALUES ('fixture',1,0,1)",
            &[],
        )?;
        Ok::<_, SqlError>(())
    });
    let (page, warning) = list_from_window(&fixture.reader, params.clone());
    assert_eq!(page["projection"]["state"], "current");
    assert!(warning, "本地图谱为 current 也须报告跨文件待办");
    assert_eq!(
        assert_command_pages_match(&fixture.reader, params.clone(), true),
        old_count
    );
    write_tx(&session, |tx| {
        crate::infra::db::meta_set(tx, "grf_xref_scoring", "fixture-previous-scoring")?;
        Ok::<_, SqlError>(())
    });
    let (page, warning) = list_from_window(&fixture.reader, params.clone());
    assert_eq!(page["projection"]["state"], "current");
    assert!(warning, "评分换版且桶仍待算时首页须提示");
    write_tx(&session, |tx| {
        tx.execute(
            "DELETE FROM grf_xref_bucket WHERE bucket_key='fixture'",
            &[],
        )?;
        Ok::<_, SqlError>(())
    });
    let (page, warning) = list_from_window(&fixture.reader, params.clone());
    assert_eq!(page["projection"]["state"], "current");
    assert!(!warning, "评分换版但没有待办时无需提示");
    command_ok(
        &fixture.writer,
        "rule.disable",
        json!({"target":"clairmap.network/net.ipv4-public"}),
    );
    assert_eq!(
        assert_command_pages_match(&fixture.reader, params, true),
        old_count,
        "窗口在图谱换版前仍可浏览上一次已核对的发布"
    );
}

#[test]
fn ers_002_command_checks_unsettled_extractions_when_local_coverage_is_current() {
    let fixture = Fixture::new();
    let session = Fixture::session(&fixture.writer);
    let doc = &fixture.docs[0];
    let unaffected = json!({"sort":"value_asc","type":"ip","query":"198.51.100.25"});
    let (settled, warning) = list_from_window(&fixture.reader, unaffected.clone());
    assert!(!warning);
    assert_eq!(settled["items"].as_array().unwrap().len(), 1);
    let check = |state| {
        let (page, warning) = list_from_window(&fixture.reader, unaffected.clone());
        assert_eq!(page["projection"]["state"], "current", "{state}");
        assert!(
            page == settled && warning,
            "{state}: 未受影响的一页也须提示"
        );

        let params = json!({"sort":"degree_desc","type":"service","query":"9443","limit":1});
        let (result, warning) = list_from_window(&fixture.reader, params.clone());
        assert!(warning, "{state}");
        assert_eq!(result["items"].as_array().unwrap().len(), 1, "{state}");
        assert_eq!(result["items"][0]["degree"], 0, "{state}");
        let (reference, _) =
            with_reference_entity_rank(|| list_from_window(&fixture.reader, params));
        assert!(
            result["items"] == reference["items"]
                && result["next_cursor"] == reference["next_cursor"],
            "{state}"
        );
    };

    write_tx(&session, |tx| jobs::enqueue_next(tx, JobKind::Extract, doc));
    check("queued");
    let claimed = write_tx(&session, |tx| {
        let latest = jobs::latest_task_of(&tx.query_view(), JobKind::Extract, doc)?.unwrap();
        Ok::<_, SqlError>(jobs::claim(tx, &latest.task_id, "rank-fixture")?.unwrap())
    });
    check("running");
    write_tx(&session, |tx| {
        let outcome = AttemptOutcome::bare(AttemptResult::Failed, Some(Reason::Timeout));
        assert!(matches!(
            jobs::finish(tx, &claimed, &outcome)?,
            jobs::Finished::Committed {
                state: jobs::TaskState::Failed,
                ..
            }
        ));
        Ok::<_, SqlError>(())
    });
    check("failed");
}

#[test]
fn ers_002_command_rejects_restored_cursor_with_reused_revision() {
    let mut fixture = Fixture::new();
    let initial = ok(
        &fixture.reader,
        "entity.list",
        json!({"type":"ip","sort":"value_asc"}),
    );
    let last = initial["items"][2]["id"].clone();
    let revision = |fixture: &Fixture| {
        Fixture::session(&fixture.writer)
            .db
            .read(|view| {
                Ok((
                    crate::modules::audit::graph_data_revision(view)?,
                    super::super::store::coverage(view)?.0,
                ))
            })
            .unwrap()
    };
    for sort in SORTS {
        fixture.restore(false);
        let params = json!({"type":"ip","sort":sort,"limit":1});
        command_ok(
            &fixture.writer,
            "entity.reject",
            json!({"id":last,"current":true}),
        );
        let cursor_page = ok(&fixture.reader, "entity.list", params.clone());
        let anchor = cursor_page["items"][0]["id"].clone();
        let after_first = revision(&fixture);
        assert!(cursor_page["next_cursor"].is_string());
        fixture.restore(false);
        command_ok(
            &fixture.writer,
            "entity.reject",
            json!({"id":anchor,"current":true}),
        );
        assert_eq!(
            revision(&fixture),
            after_first,
            "两条历史须重用游标绑定的项目修订和图谱代次"
        );
        let mut next = params;
        next["cursor"] = cursor_page["next_cursor"].clone();
        let read = || {
            crate::commands::with_test_read_budget(None, || {
                fixture.reader.run_command("entity.list", next.clone())
            })
        };
        let fast = read().unwrap_err();
        let old = with_reference_entity_rank(read).unwrap_err();
        assert_eq!(fast.code, old.code);
        assert_eq!(fast.message, old.message);
    }
}

#[test]
fn ers_002_rank_pages_match_edge_verification_after_28_shuffled_changes() {
    // 每 14 步把全部动作做一遍，快档覆盖两轮。
    compare_after_shuffled_changes(28);
}

#[test]
fn slow_ci_ers_002_rank_pages_match_edge_verification_after_200_shuffled_changes() {
    compare_after_shuffled_changes(200);
}

fn compare_after_shuffled_changes(steps: usize) {
    let started = Instant::now();
    let seed = std::env::var("CLAIRMAP_TEST_RANK_SEED")
        .ok()
        .map(|value| u64::from_str_radix(&value, 16).expect("十六进制种子"))
        .unwrap_or(0xa603_d154);
    let mut random = seed;
    let mut fixture = Fixture::new();
    let mut exact = 0;
    let mut provisional = 0;
    let mut deck = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13];
    for step in 0..steps {
        if step % deck.len() == 0 {
            for i in (1..deck.len()).rev() {
                random = random.wrapping_mul(6364136223846793005).wrapping_add(1);
                deck.swap(i, (random >> 32) as usize % (i + 1));
            }
        }
        let index = step % deck.len();
        let action = deck[index];
        let context = format!("种子 {seed:x}，第 {} 步，动作 {action}", step + 1);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            fixture.change(action, step);
            let runtime = fixture.reader.runtime().unwrap();
            let project =
                project::open_project_for_read(&runtime.project_env(), &runtime.default_project_id)
                    .unwrap();
            compare(&project, &runtime.global, step, &context)
        }));
        let (a, b) = result.unwrap_or_else(|error| {
            eprintln!("{context}");
            std::panic::resume_unwind(error)
        });
        exact += a;
        provisional += b;
    }
    assert!(
        exact > 0 && provisional > 0 && exact + provisional >= steps * 3,
        "种子 {seed:x}，逐字段页 {exact}，提示页 {provisional}"
    );
    println!(
        "实体页对照通过，种子 {seed:x}，{steps} 步，逐字段页 {exact}，提示页 {provisional}，合并 {} 次，因同侧分隔跳过 {} 次，用时 {:.1} 秒",
        fixture.applied_merges,
        fixture.skipped_merges,
        started.elapsed().as_secs_f64(),
    );
}
