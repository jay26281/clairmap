//! 先在回滚的事务里真算，再真的点一次，两边的发现逐条相同。

use super::super::run::rehearsal::{Rehearsal, Rows, rehearse, rows};
use super::*;
use crate::modules::resolve::EntityIntent;

struct Bench {
    env: Env,
    engine: crate::Engine,
}

impl Bench {
    fn new(texts: &[&str]) -> Self {
        let env = Env::new();
        let engine = env.engine();
        let bench = Self { env, engine };
        let session = bench.session();
        for text in texts {
            let note = command(
                &bench.engine,
                "note.add",
                json!({"text":text,"no_parse":true}),
            );
            let doc = note["document_id"].as_str().unwrap();
            let lines: Vec<_> = text.lines().collect();
            graph::stage_paragraphs(&session, doc, 1, false, &lines);
        }
        graph::with_test_run_budget(std::time::Duration::from_secs(60), || {
            command(
                &bench.engine,
                "pipeline.run",
                json!({"segment":["extract","graph"]}),
            );
        });
        command(&bench.engine, "finding.run", json!({"all":true}));
        bench
    }

    fn session(&self) -> project::ProjectSession {
        let runtime = self.engine.runtime().unwrap();
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id).unwrap()
    }

    fn rows(&self) -> Rows {
        self.session().db.read(rows).unwrap()
    }

    fn accounts(&self) -> Vec<String> {
        let mut ids: Vec<_> =
            command(&self.engine, "entity.list", json!({"type":"account"}))["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["id"].as_str().unwrap().to_owned())
                .collect();
        ids.sort();
        ids
    }

    fn rehearse(&self, intents: Vec<EntityIntent>) -> Rehearsal {
        self.rehearse_until(intents, || {}, || {})
    }

    fn rehearse_until(
        &self,
        intents: Vec<EntityIntent>,
        halfway: impl FnOnce(),
        leaving: impl FnOnce(),
    ) -> Rehearsal {
        let runtime = self.engine.runtime().unwrap();
        let session = self.session();
        let count = intents.len() as u64;
        rehearse(
            &session,
            &runtime.global,
            &runtime.client,
            count,
            |tx, global| {
                for intent in intents {
                    graph::rehearse_decision(tx, global, &session, &runtime.client, intent)
                        .map_err(|e| e.to_string())?;
                }
                halfway();
                Ok(())
            },
            leaving,
        )
        .unwrap_or_else(|error| panic!("试算没有算完：{error}"))
    }

    /// 决定、风险审计各有几条，还登记着没收尾的长操作几个。
    fn traces(&self) -> [i64; 3] {
        self.session()
            .db
            .read(|view| {
                Ok([
                    // xtask-allow(R1): 仅测试核对试算没有留下决定。
                    view.query_i64("SELECT count(*) FROM ers_decision", &[])?,
                    view.query_i64(
                        // xtask-allow(R1): 仅测试核对试算在审计里留了几条。
                        "SELECT count(*) FROM aud_event WHERE action='risk_analyze'",
                        &[],
                    )?,
                    // xtask-allow(R1): 仅测试核对试算没有登记长操作。
                    view.query_i64("SELECT count(*) FROM sys_open_op", &[])?,
                ])
            })
            .unwrap()
    }
}

const TEXTS: [&str; 4] = [
    "测试样本·虚拟数据\nusername=admin\npassword=Synthetic-Review-a1!",
    "测试样本·虚拟数据\nusername=review\npassword=Synthetic-Review-b2!",
    "测试样本·虚拟数据\nusername=fictops\npassword=Synthetic-Review-b2!",
    "测试样本·虚拟数据\nusername=admin\npassword=Synthetic-Review-c3!",
];

#[test]
fn grf_008_rehearsed_decisions_match_the_findings_after_really_applying_them() {
    let count = Bench::new(&TEXTS).accounts().len();
    assert!(count >= 3);
    let mut vanished = 0;
    // 每个账号各驳回一次，再试一次一组里有合并、有驳回的。
    for case in 0..=count {
        let bench = Bench::new(&TEXTS);
        let accounts = bench.accounts();
        let (intents, commands) = if let Some(id) = accounts.get(case) {
            (
                vec![EntityIntent::Reject { id: id.clone() }],
                vec![("entity.reject", json!({"id":id}))],
            )
        } else {
            let (a, b, c) = (&accounts[0], &accounts[1], &accounts[2]);
            (
                vec![
                    EntityIntent::Merge {
                        a: a.clone(),
                        b: b.clone(),
                    },
                    EntityIntent::Reject { id: c.clone() },
                ],
                vec![
                    ("entity.merge", json!({"a":a,"b":b})),
                    ("entity.reject", json!({"id":c})),
                ],
            )
        };
        let before = bench.rows();
        assert!(before.values().any(|row| row.0));
        let [decisions, events, _] = bench.traces();
        let expected = bench.rehearse(intents).rows;
        assert_eq!(bench.rows(), before, "试算不改发现");
        assert_eq!(bench.traces(), [decisions, events + 1, 0]);
        let detail = bench
            .session()
            .db
            .read(|view| {
                view.query_opt(
                    // xtask-allow(R1): 仅测试核对试算那条审计的内容。
                    "SELECT detail FROM aud_event ORDER BY seq DESC LIMIT 1",
                    &[],
                    |r| r.get_text(0),
                )
            })
            .unwrap()
            .unwrap();
        let detail: serde_json::Value = serde_json::from_str(&detail).unwrap();
        assert_eq!(detail["mode"], "rehearsal", "审计里看得出是预演");
        assert_eq!(bench.accounts(), accounts, "试算不改实体");
        for (name, args) in commands {
            command(&bench.engine, name, args);
        }
        assert_eq!(
            command(&bench.engine, "finding.run", json!({}))["caught_up"],
            true
        );
        let after = bench.rows();
        assert_eq!(after, expected, "第 {case} 组");
        command(&bench.engine, "finding.run", json!({"all":true}));
        assert_eq!(bench.rows(), expected, "第 {case} 组，全部重算");
        vanished += before
            .iter()
            .filter(|(id, row)| row.0 && !after.get(*id).is_some_and(|now| now.0))
            .count();
        drop(bench.env);
    }
    assert!(vanished > 0, "没有一组会让发现消失，等于没测到");
}

/// 子进程在写事务里直接终止，父进程重新打开同一个项目来核对。
#[test]
fn grf_008_killed_rehearsal_leaves_nothing_behind() {
    const CHILD: &str = "CLAIRMAP_TEST_REHEARSAL_KILL";
    const KILLED: i32 = 42;
    const NAME: &str =
        "modules::rsk::tests::rehearsal::grf_008_killed_rehearsal_leaves_nothing_behind";
    if let Some(spec) = std::env::var_os(CHILD) {
        let spec = spec.into_string().unwrap();
        let (moment, root) = spec.split_once('|').unwrap();
        let env = Env::new();
        let root = std::path::Path::new(root);
        let engine = crate::Engine::with_overrides(crate::paths::PathOverrides {
            key_dir: Some(root.join("keys")),
            data_dir: Some(root.join("data")),
        });
        let bench = Bench { env, engine };
        let id = bench.accounts().remove(0);
        let stop = |now: bool| {
            if now {
                std::process::exit(KILLED);
            }
        };
        bench.rehearse_until(
            vec![EntityIntent::Reject { id }],
            || stop(moment == "decided"),
            || stop(moment == "computed"),
        );
        unreachable!("应当已经停了");
    }
    let bench = Bench::new(&TEXTS);
    let (rows, accounts, traces) = (bench.rows(), bench.accounts(), bench.traces());
    let Bench { env, engine } = bench;
    drop(engine);
    for moment in ["decided", "computed"] {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", NAME, "--nocapture"])
            .env(CHILD, format!("{moment}|{}", env.root().display()))
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(KILLED),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let engine = env.engine();
    let bench = Bench { env, engine };
    assert_eq!(bench.rows(), rows);
    assert_eq!(bench.accounts(), accounts);
    assert_eq!(bench.traces(), traces);
    let id = accounts[0].clone();
    bench.rehearse(vec![EntityIntent::Reject { id }]);
}

/// 占写锁多久。`CLAIRMAP_REHEARSAL_FILES` 改资料份数，缺省 2,000。
#[test]
#[ignore = "量开销，手动跑"]
fn grf_008_measure_rehearsal_lock_time() {
    let files = std::env::var("CLAIRMAP_REHEARSAL_FILES")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(2_000);
    let env = Env::new();
    let engine = env.engine();
    let bench = Bench { env, engine };
    let runtime = bench.engine.runtime().unwrap();
    let session = bench.session();
    super::bench::stage(&session, 0, files, 5);
    graph::with_test_run_budget(std::time::Duration::MAX, || {
        command(&bench.engine, "extract.run", json!({}));
        graph::maintain_session(&session, &runtime, false, None, None).unwrap();
    });
    command(&bench.engine, "finding.run", json!({"all":true}));
    let accounts: Vec<_> = session
        .db
        .read(|view| {
            view.query_all(
                // xtask-allow(R1): 仅手动量用时的测试，一次取全部账号。
                "SELECT id FROM ers_entity WHERE entity_type='account' AND deleted=0 ORDER BY id",
                &[],
                |r| r.get_text(0),
            )
        })
        .unwrap();
    println!("资料 {files} 份，账号 {} 个", accounts.len());
    for count in [1, 10, 200] {
        let rejects = accounts
            .iter()
            .take(count)
            .map(|id| EntityIntent::Reject { id: id.clone() })
            .collect();
        let merges = accounts
            .chunks(2)
            .take(count)
            .map(|pair| EntityIntent::Merge {
                a: pair[0].clone(),
                b: pair[1].clone(),
            })
            .collect();
        for (name, intents) in [("驳回", rejects), ("合并", merges)] {
            let run = bench.rehearse(intents);
            println!(
                "{name} {count} 条：占写锁 {:?}，其中做决定 {:?}，重算风险 {:?}",
                run.locked,
                run.decided,
                run.locked - run.decided
            );
        }
    }
}
