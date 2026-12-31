//! 同一只读快照中逐页对照排序短键与旧逐边核验。

use std::path::PathBuf;
use std::time::Duration;

use clairmap_contracts::entity::EntitySort;
use clairmap_contracts::extract_cmd::ConfidenceBand;
use clairmap_contracts::ontology::Status;

use super::*;
use crate::infra::db::Db;
use crate::infra::ids::HmacIds;
use crate::modules::project::{self, ProjectSession};
use crate::modules::resolve::{EntityRanking, ranked_entity_page, ranked_entity_page_reference};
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

    fn change(&mut self, action: u8, step: usize) {
        // 人工决定会先拒绝旧规则命中的具体证据。先让前面的配置变动追平，确保这几步能实际改到图谱。
        // 配置、解析和其他写入本身仍在追平前逐页对照。
        if matches!(action, 0 | 2 | 3) && self.inputs_changed {
            self.extract(false);
            self.extract(true);
            self.inputs_changed = false;
        }
        match action {
            0 => {
                let list = command_ok(
                    &self.writer,
                    "entity.list",
                    json!({"type":"ip","limit":100}),
                );
                let count = list["items"].as_array().unwrap().len();
                if count >= 2 {
                    let a = &list["items"][0]["id"];
                    let b = &list["items"][1]["id"];
                    command_ok(
                        &self.writer,
                        "entity.merge",
                        json!({"a":a,"b":b,"current":true}),
                    );
                }
            }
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

fn compare(project_db: &Db, global_db: &Db, step: usize, context: &str) -> (usize, usize) {
    global_db
        .read(|global| {
            Ok(project_db.read(|project| {
                let check = |snap: &resolve::Snapshot<'_, '_>| {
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
                    for sort in [EntitySort::DegreeAsc, EntitySort::DegreeDesc, other] {
                        let ranking = || EntityRanking {
                            query: keyword,
                            sort: Some(sort),
                        };
                        let mut position = Position::default();
                        for _ in 0..30 {
                            let (new, approximate) =
                                ranked_entity_page(snap, &filter, ranking(), &position, 2, false)?;
                            let old = ranked_entity_page_reference(
                                snap,
                                &filter,
                                ranking(),
                                &position,
                                2,
                                |item| enrich_entity_list(snap, item, false),
                            )?;
                            if approximate {
                                assert_ne!(
                                    snap.projection().state,
                                    ProjectionState::Current,
                                    "{context}"
                                );
                                for item in &new.items {
                                    assert_eq!(item.degree, Some(degree(snap, item)?), "{context}");
                                }
                                provisional += 1;
                            } else {
                                assert!(new.items == old.items, "{context} {sort:?}: 输出字段不同");
                                assert!(new.next == old.next, "{context} {sort:?}: 翻页位置不同");
                                exact += 1;
                            }
                            let Some(next) = new.next else {
                                break;
                            };
                            assert!(next != position, "{context} {sort:?}: 游标未前进");
                            position = next;
                        }
                    }
                    Ok((exact, provisional))
                };
                Ok(with_snapshot(project, global, check))
            }))
        })
        .unwrap()
        .unwrap()
        .expect(context)
}

#[test]
fn ers_002_rank_pages_match_edge_verification_after_200_shuffled_changes() {
    let seed = std::env::var("CLAIRMAP_TEST_RANK_SEED")
        .ok()
        .map(|value| u64::from_str_radix(&value, 16).expect("十六进制种子"))
        .unwrap_or(0xa603_d154);
    let mut random = seed;
    let mut fixture = Fixture::new();
    let mut exact = 0;
    let mut provisional = 0;
    let mut deck = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13];
    for step in 0..200 {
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
        exact > 600 && provisional > 0,
        "种子 {seed:x}，逐字段页 {exact}，提示页 {provisional}"
    );
    println!("实体页对照通过，种子 {seed:x}，200 步，逐字段页 {exact}，提示页 {provisional}");
}
