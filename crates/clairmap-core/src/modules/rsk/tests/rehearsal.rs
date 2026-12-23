//! 先在回滚的事务里真算，再真的点一次，两边的发现逐条相同。

use super::super::run::rehearsal::{Rows, rehearse, rows};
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

    fn rehearse(&self, intents: Vec<EntityIntent>) -> Rows {
        let runtime = self.engine.runtime().unwrap();
        let session = self.session();
        rehearse(&session, &runtime.global, &runtime.client, |tx, global| {
            for intent in intents {
                graph::rehearse_decision(tx, global, &session, &runtime.client, intent)
                    .map_err(|e| e.to_string())?;
            }
            Ok(())
        })
        .unwrap_or_else(|error| panic!("试算没有算完：{error}"))
    }
}

#[test]
fn grf_008_rehearsed_decisions_match_the_findings_after_really_applying_them() {
    const TEXTS: [&str; 4] = [
        "测试样本·虚拟数据\nusername=admin\npassword=Synthetic-Review-a1!",
        "测试样本·虚拟数据\nusername=review\npassword=Synthetic-Review-b2!",
        "测试样本·虚拟数据\nusername=fictops\npassword=Synthetic-Review-b2!",
        "测试样本·虚拟数据\nusername=admin\npassword=Synthetic-Review-c3!",
    ];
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
        let clock = std::time::Instant::now();
        let expected = bench.rehearse(intents);
        println!("第 {case} 组试算用时 {:?}", clock.elapsed());
        assert!(bench.rows() == before, "试算不留痕迹");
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
