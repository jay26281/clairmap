//! 拆分新生成的编号：划入的支持都在当前一方时照常使用，有一条核不实就照旧要确认。

use std::collections::BTreeSet;

use clairmap_contracts::{
    audit::AuditAction,
    entity::{DecisionPayload, EntityIdentityKind},
    ontology::Source,
};

use super::*;
use crate::infra::{db::OpSpec, ids::HmacIds};
use crate::modules::resolve;

const GONE: &str = "去向无法确认";
const BY_NAME: &str = "请到实体清单里按名称找";

/// 甲一份资料，乙两份资料，合并后把乙整体拆出，`new` 是乙的新编号。
struct Case {
    project: TestProject,
    engine: Engine,
    ip: bool,
    kept: Person,
    moved: Person,
    notes: Vec<Value>,
    kept_notes: Vec<Value>,
    root: String,
    new: String,
}

fn person_note(project: &TestProject, engine: &Engine, name: &str) -> (Person, Value) {
    let note = ok(engine, "note.add", json!({"text":name,"no_parse":true}));
    let doc = note["document_id"].as_str().unwrap();
    stage(project, doc, 1, false, name);
    recompute(engine);
    (register_document(engine, doc), note)
}

/// 人员写在作者属性里，IP 写在正文里。
fn stage(project: &TestProject, doc: &str, generation: u32, ip: bool, text: &str) {
    let kind = if ip {
        BlockKind::Paragraph
    } else {
        BlockKind::Metadata {
            name: "author".into(),
        }
    };
    graph::stage_model_blocks(
        &project.session,
        doc,
        generation,
        false,
        &[(None, kind, text)],
    );
}

fn case(ip: bool, smaller: bool) -> Case {
    let project = TestProject::new();
    let engine = project.env.engine();
    let mut sides = if ip {
        ["198.51.100.42", "198.51.100.77"].map(|value| {
            let (mut person, first) = ip_note(&project, &engine, "甲资料", value);
            let (other, second) = ip_note(&project, &engine, "乙资料", value);
            assert_eq!(person.id, other.id);
            person.mentions.extend(other.mentions);
            ok(&engine, "entity.confirm", json!({"id":person.id}));
            (person, vec![first, second])
        })
    } else {
        [["林知遥", "赵明川"], ["周望舒", "沈砚秋"]].map(|names| {
            let [(mut person, first), (other, second)] =
                names.map(|name| person_note(&project, &engine, name));
            ok(&engine, "entity.merge", json!({"a":person.id,"b":other.id}));
            if other.id < person.id {
                person.id = other.id;
            }
            person.mentions.extend(other.mentions);
            (person, vec![first, second])
        })
    };
    sides.sort_by(|a, b| a.0.id.cmp(&b.0.id));
    if smaller {
        sides.reverse();
    }
    let [(kept, kept_notes), (moved, notes)] = sides;
    assert_eq!(moved.id < kept.id, smaller);
    assert_eq!(moved.mentions.len(), 2);
    let root = merge(&engine, &kept, &moved, false);
    let new = split(&engine, &root, &moved.mentions);
    engine.take_advice();
    engine.take_notices();
    Case {
        project,
        engine,
        ip,
        kept,
        moved,
        notes,
        kept_notes,
        root,
        new,
    }
}

/// 两类实体、两种编号大小各覆盖一次。
fn both_kinds(check: impl Fn(Case)) {
    check(case(false, true));
    check(case(true, false));
}

fn each_case(check: impl Fn(Case)) {
    for ip in [false, true] {
        for smaller in [false, true] {
            check(case(ip, smaller));
        }
    }
}

impl Case {
    fn run(&self, command: &str, args: Value) -> Value {
        ok(&self.engine, command, args)
    }

    fn mentions(&self, id: &str) -> BTreeSet<String> {
        detail(&self.engine, id)["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["retired"] == false)
            .map(|row| row["mention_id"].as_str().unwrap().to_owned())
            .collect()
    }

    fn state(&self, id: &str) -> Value {
        detail(&self.engine, id)["entity"]["state"].clone()
    }

    /// 合回甲，不带 `--current`。返回合并后是不是由新编号作规范编号。
    fn merge_back(&self) -> bool {
        self.run("entity.merge", json!({"a":self.new,"b":self.kept.id}));
        self.run("pipeline.run", json!({}));
        assert_eq!(
            self.mentions(&self.new),
            set(&[&self.kept.mentions, &self.moved.mentions])
        );
        self.new_is_canonical()
    }

    fn new_is_canonical(&self) -> bool {
        detail(&self.engine, &self.new)["entity"]["id"] == self.new.as_str()
    }

    fn export(&self, id: &str) -> (tempfile::TempDir, Value) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("findings.json");
        let args = json!({"entity":id,"format":"json","without_values":true,"out":path});
        (dir, args)
    }

    fn ask(&self, id: &str) -> Value {
        let conversation = self.run("qa.create", json!({}));
        json!({"about":{"type":"entity","id":id},"question":"虚构验收问题",
            "conversation_id":conversation["conversation_id"]})
    }

    /// 查询、写入、导出都直接成功，提示里不说去向存疑，也不说“拆出过 0 条”。
    fn usable(&self, id: &str) {
        self.usable_with(id, "涉及拆分，支持都在当前这一方。");
    }

    fn usable_with(&self, id: &str, notice: &str) {
        let confirmed = self.confirmed_events();
        self.engine.take_advice();
        self.engine.take_notices();
        for (command, args) in [
            ("entity.show", json!({"id":id})),
            ("graph.neighbors", json!({"entity":[id]})),
            ("relation.list", json!({"entity":id})),
            ("finding.list", json!({"entity":id})),
            ("entity.confirm", json!({"id":id})),
            ("entity.reject", json!({"id":id})),
            ("entity.confirm", json!({"id":id})),
        ] {
            self.run(command, args);
            let messages: Vec<_> = self
                .engine
                .take_advice()
                .into_iter()
                .filter(|advice| advice.params.get("requested_entity_id") == Some(&json!(id)))
                .map(|advice| advice.message)
                .collect();
            assert!(!messages.is_empty(), "{command}");
            for message in messages {
                assert_eq!(message, format!("编号 {id} {notice}"), "{command}");
            }
        }
        assert_eq!(self.state(id), "confirmed");
        let (dir, args) = self.export(id);
        self.run("finding.export", args);
        assert!(dir.path().join("findings.json").is_file());
        self.qa_admits(id, true);
        assert_eq!(self.confirmed_events(), confirmed);
    }

    /// 审计里记下“已确认当前一方”的次数。
    fn confirmed_events(&self) -> usize {
        crate::modules::audit::list_events(&self.project.session.db)
            .unwrap()
            .iter()
            .filter(|event| {
                event
                    .detail
                    .as_ref()
                    .is_some_and(|detail| detail["confirmed_current_side"] == true)
            })
            .count()
    }

    /// 问答在保存轮次前用的就是这个核对。
    fn qa_admits(&self, id: &str, admitted: bool) {
        let ids = HmacIds::new(self.project.session.keys.id_key());
        let result = self
            .project
            .session
            .db
            .read(|view| {
                Ok(resolve::check_split_id(
                    view,
                    &ids,
                    &self.project.project_id,
                    &self.project.runtime.client,
                    id,
                    false,
                )
                .is_ok())
            })
            .unwrap();
        assert_eq!(result, admitted);
    }

    /// 每个入口都要确认，加 `--current` 才能写。
    fn uncertain(&self, id: &str, former: &[&str]) {
        let shown = detail(&self.engine, id);
        let current = shown["entity"]["id"].as_str().unwrap().to_owned();
        let mut successors: Vec<_> = former.iter().map(|id| (*id).to_owned()).collect();
        successors.push(current.clone());
        successors.sort();
        self.blocked(id, &successors);
        let error = self
            .engine
            .run_command("entity.confirm", json!({"id":id}))
            .unwrap_err();
        assert!(error.message.contains(GONE), "{}", error.message);
        let params = error.advice.unwrap().params;
        assert_eq!(params["can_confirm_current"], true);
        assert_eq!(params["current_entity_id"], current);
        self.run("entity.confirm", json!({"id":id,"current":true}));
    }

    /// 查询与每个写入、外送入口都说明是资料注销，并指出留下的支持归谁。
    fn withdrawn(&self, id: &str, reason: &str) -> String {
        let check = |message: &str| -> String {
            assert!(message.contains(reason), "{message}");
            assert!(message.contains(BY_NAME), "{message}");
            assert!(message.contains("可能另成一个编号"), "{message}");
            assert!(!message.contains("--current"), "{message}");
            assert!(!message.contains("去向无法确认，请"), "{message}");
            let (_, rest) = message.split_once("留下的支持现在归 ").expect("说明归属");
            rest.split_once('，').unwrap().0.to_owned()
        };
        self.engine.take_advice();
        let shown = self.engine.run_command("entity.show", json!({"id":id}));
        assert!(shown.is_err());
        let advice = self.engine.take_advice();
        let notice = advice
            .iter()
            .find(|advice| advice.params.get("requested_entity_id") == Some(&json!(id)))
            .expect("查询也说明原因");
        let remaining = check(&notice.message);
        let (_dir, export) = self.export(id);
        for (command, args) in [
            ("entity.confirm", json!({"id":id})),
            ("finding.export", export),
            ("qa.ask", self.ask(id)),
        ] {
            let error = self.engine.run_command(command, args).unwrap_err();
            assert_eq!(check(&error.message), remaining, "{command}");
        }
        remaining
    }

    /// 每个入口都拒绝，加 `--current` 也一样。
    fn refused(&self, id: &str, successors: &[&str]) {
        let mut successors: Vec<_> = successors.iter().map(|id| (*id).to_owned()).collect();
        successors.sort();
        self.blocked(id, &successors);
        for command in ["entity.confirm", "entity.reject"] {
            expect_split(
                &self.engine,
                command,
                json!({"id":id,"current":true}),
                &successors,
            );
        }
    }

    fn blocked(&self, id: &str, successors: &[String]) {
        let (dir, export) = self.export(id);
        for (command, args) in [
            ("entity.confirm", json!({"id":id})),
            ("entity.reject", json!({"id":id})),
            ("finding.export", export),
            ("qa.ask", self.ask(id)),
        ] {
            expect_split(&self.engine, command, args, successors);
        }
        assert!(!dir.path().join("findings.json").exists());
        self.qa_admits(id, false);
    }
}

fn set(parts: &[&Vec<String>]) -> BTreeSet<String> {
    parts.iter().copied().flatten().cloned().collect()
}

#[test]
fn ers_005_split_new_id_is_usable_without_confirmation() {
    each_case(|case| {
        let (root_state, root_mentions) = (case.state(&case.root), set(&[&case.kept.mentions]));
        case.usable(&case.new);
        assert_eq!(case.mentions(&case.new), set(&[&case.moved.mentions]));
        assert_eq!(case.mentions(&case.root), root_mentions);
        assert_eq!(case.state(&case.root), root_state);
        case.run("entity.reject", json!({"id":case.new}));
        assert_eq!(case.state(&case.new), "rejected");
        assert_eq!(case.state(&case.root), root_state);
    });
}

/// 乙的旧编号换了指向，不随新编号放宽，加 `--current` 也不能写。
#[test]
fn ers_005_split_redirected_old_id_stays_refused_even_with_current() {
    each_case(|case| {
        let old = &case.moved.id;
        let mut successors = vec![case.new.clone()];
        if *old == case.root {
            successors.push(old.clone());
            successors.sort();
        }
        for current in [false, true] {
            for (command, args) in [
                ("entity.confirm", json!({"id":old,"current":current})),
                ("entity.reject", json!({"id":old,"current":current})),
                (
                    "entity.merge",
                    json!({"a":old,"b":case.new,"current":current}),
                ),
                (
                    "entity.merge",
                    json!({"a":case.new,"b":old,"current":current}),
                ),
            ] {
                expect_split(&case.engine, command, args, &successors);
            }
        }
        assert_eq!(case.mentions(&case.new), set(&[&case.moved.mentions]));
        assert_eq!(case.mentions(&case.root), set(&[&case.kept.mentions]));
    });
}

#[test]
fn ers_005_split_new_id_can_be_renamed_and_kept_apart() {
    let case = case(false, false);
    let (other, _) = person_note(&case.project, &case.engine, "顾景行");
    let alias = case.run(
        "entity.alias-add",
        json!({"id":case.new,"mention":other.mentions[0]}),
    );
    assert_eq!(alias["canonical_entity_ids"], json!([case.new]));
    case.run(
        "entity.alias-remove",
        json!({"id":case.new,"alias":alias["alias_id"]}),
    );
    case.run("entity.cannot-link", json!({"a":case.new,"b":other.id}));
    assert_eq!(case.mentions(&case.new), set(&[&case.moved.mentions]));
}

#[test]
fn ers_005_split_new_id_needs_confirmation_after_part_of_its_support_retires() {
    both_kinds(|case| {
        // 当前一方另有别的支持，全部退役之前总有一条还在。
        revise_without_ip(&case.engine, &case.notes[0], None);
        case.uncertain(&case.new, &[]);
        revise_without_ip(&case.engine, &case.notes[1], None);
        let error = case
            .engine
            .run_command("entity.confirm", json!({"id":case.new,"current":true}))
            .unwrap_err();
        // 笔记换了内容，entity show 也给不出找回的办法，不让人去看。
        assert!(
            error
                .message
                .contains(&format!("这个编号已经没有有效证据，{BY_NAME}。")),
            "{}",
            error.message
        );
        assert!(!error.message.contains(GONE), "{}", error.message);
        assert!(
            !error
                .advice
                .unwrap()
                .params
                .contains_key("current_entity_id")
        );
        case.refused(&case.new, &[]);
    });
}

#[test]
fn ers_005_split_new_id_needs_confirmation_after_part_of_it_is_split_again() {
    both_kinds(|case| {
        let first = split(&case.engine, &case.new, &case.moved.mentions[..1]);
        case.uncertain(&case.new, &[&first]);
        case.usable(&first);
        // 剩下的一条合回甲后也拆走，新编号就换了指向。
        case.run(
            "entity.merge",
            json!({"a":case.new,"b":case.kept.id,"current":true}),
        );
        case.run("pipeline.run", json!({}));
        let canonical = case.new_is_canonical();
        let second = split(&case.engine, &case.kept.id, &case.moved.mentions[1..]);
        if canonical {
            case.refused(&case.new, &[&case.new, &first, &second]);
        } else {
            case.refused(&case.new, &[&first, &second]);
        }
        case.usable(&second);
    });
}

#[test]
fn ers_005_split_new_id_is_replaced_when_its_support_is_split_out_again() {
    both_kinds(|case| {
        let canonical = case.merge_back();
        let newer = split(&case.engine, &case.kept.id, &case.moved.mentions);
        // 规范编号是新编号时，它留给了甲，两个后继都要列出。
        if canonical {
            case.refused(&case.new, &[&case.new, &newer]);
        } else {
            case.refused(&case.new, &[&newer]);
        }
        case.usable(&newer);
    });
    both_kinds(|case| {
        case.merge_back();
        let part = split(&case.engine, &case.kept.id, &case.moved.mentions[..1]);
        case.uncertain(&case.new, &[&part]);
    });
}

#[test]
fn ers_005_split_new_id_needs_confirmation_when_reparse_loses_its_support() {
    both_kinds(|case| {
        let doc = case.notes[0]["document_id"].as_str().unwrap();
        let text = if case.ip {
            "节点 203.0.113.9"
        } else {
            "陆清和"
        };
        stage(&case.project, doc, 2, case.ip, text);
        // 图谱还没重算，旧的支持行仍在，但已对不上当前解析，不放行。
        case.qa_admits(&case.new, false);
        recompute(&case.engine);
        case.uncertain(&case.new, &[]);
    });
}

#[test]
fn ers_005_split_new_id_is_refused_after_one_document_is_deleted() {
    both_kinds(|case| {
        case.run(
            "note.delete",
            json!({"note":case.notes[0]["note_id"],"yes":true}),
        );
        recompute(&case.engine);
        // 签名决定引用的资料已注销，整条拆分待定，编号没有当前一方可确认。
        let shown = case
            .engine
            .run_command("entity.show", json!({"id":case.new}))
            .unwrap_err();
        assert_eq!(shown.code, clairmap_contracts::cli::ErrorCode::NotFound);
        let remaining = case.withdrawn(&case.new, "有一份划入的资料已注销");
        case.refused(&case.new, &[]);
        // 留下的那份回到原来的编号，和甲仍是分开的。
        assert_eq!(
            case.mentions(&remaining),
            set(&[&case.moved.mentions[1..].to_vec()])
        );
        assert_eq!(case.mentions(&case.kept.id), set(&[&case.kept.mentions]));
    });
}

/// 注销的是甲那边的资料时，不说成划入的资料。
#[test]
fn ers_005_split_new_id_explains_when_the_other_side_loses_a_document() {
    both_kinds(|case| {
        case.run(
            "note.delete",
            json!({"note":case.kept_notes[0]["note_id"],"yes":true}),
        );
        recompute(&case.engine);
        let remaining = case.withdrawn(&case.new, "拆分时用到的一份资料已注销");
        case.refused(&case.new, &[]);
        assert_eq!(case.mentions(&remaining), set(&[&case.moved.mentions]));
    });
}

#[test]
fn ers_005_split_new_id_follows_a_merge_into_another_entity() {
    both_kinds(|case| {
        let other = if case.ip {
            ip_note(&case.project, &case.engine, "丙资料", "198.51.100.99").0
        } else {
            person_note(&case.project, &case.engine, "顾景行").0
        };
        case.run("entity.merge", json!({"a":case.new,"b":other.id}));
        case.run("pipeline.run", json!({}));
        case.usable(&case.new);
        let both = set(&[&case.moved.mentions, &other.mentions]);
        assert_eq!(case.mentions(&case.new), both);
        assert_eq!(case.mentions(&other.id), both);
        assert_eq!(case.mentions(&case.root), set(&[&case.kept.mentions]));
    });
}

#[test]
fn ers_005_split_new_id_follows_a_merge_back() {
    both_kinds(|case| {
        case.merge_back();
        case.usable(&case.new);
        assert_eq!(
            case.mentions(&case.new),
            set(&[&case.kept.mentions, &case.moved.mentions])
        );
    });
}

#[test]
fn ers_005_split_new_id_stays_when_the_other_side_is_split_out() {
    each_case(|case| {
        case.merge_back();
        let other = split(&case.engine, &case.kept.id, &case.kept.mentions);
        assert_eq!(case.state(&other), "candidate");
        // 甲从新编号所在的一方拆出，如实计数。
        case.usable_with(&case.new, "拆出过 2 条支持。");
        // 这一类的规范编号可以是甲的旧编号，证据须属于乙。
        assert_eq!(case.mentions(&case.new), set(&[&case.moved.mentions]));
        assert_eq!(case.mentions(&other), set(&[&case.kept.mentions]));
        assert_eq!(case.state(&other), "candidate");
        case.usable(&other);
    });
}

/// 两端并发拆分同一处支持时只有一支胜出，落败的那条不在分区名单里，仍要算作划入过。
#[test]
fn ers_005_split_new_id_needs_confirmation_when_a_concurrent_split_takes_support() {
    for smaller in [false, true] {
        let case = case(true, smaller);
        let session = &case.project.session;
        let signer = &case.project.runtime.client;
        let rival = format!(
            "ent_{}",
            crate::infra::ids::uuid_v7().unwrap().replace('-', "")
        );
        session
            .db
            .write(
                OpSpec::new(AuditAction::EntityDecision, session.via),
                |tx| {
                    let signed =
                        resolve::decision::load(&tx.query_view(), &case.project.project_id, |_| {
                            Some(signer.signing_public_key())
                        })
                        .unwrap();
                    let mut payload = signed
                        .iter()
                        .rev()
                        .map(|item| item.envelope().payload.clone())
                        .find(|payload| matches!(payload, DecisionPayload::Split { .. }))
                        .unwrap();
                    let DecisionPayload::Split {
                        new_entity, moves, ..
                    } = &mut payload
                    else {
                        unreachable!()
                    };
                    assert_eq!(new_entity.id, case.new);
                    assert_eq!(
                        new_entity.identity_kind,
                        EntityIdentityKind::ManualPartition
                    );
                    new_entity.id.clone_from(&rival);
                    let taken = |mention: &str| mention == case.moved.mentions[0];
                    moves.retain(|item| taken(&item.evidence.mention_id));
                    new_entity
                        .supports
                        .retain(|item| taken(&item.evidence.mention_id));
                    assert!(!moves.is_empty());
                    resolve::append_local(tx, signer, Source::Human, payload).unwrap();
                    Ok::<_, crate::infra::db::SqlError>(())
                },
            )
            .unwrap();
        // 投影还是旧的，那条支持行仍挂在新编号上，以签名决定为准，不放行。
        case.qa_admits(&case.new, false);
        // 照原文重新解析这份资料，让投影按胜支重新发布。
        let doc = case.notes[0]["document_id"].as_str().unwrap();
        let text = case.text(0);
        stage(&case.project, doc, 2, case.ip, &text);
        recompute(&case.engine);
        assert_eq!(
            case.mentions(&rival),
            set(&[&case.moved.mentions[..1].to_vec()])
        );
        assert_eq!(
            case.mentions(&case.new),
            set(&[&case.moved.mentions[1..].to_vec()])
        );
        case.uncertain(&case.new, &[&rival]);
        case.usable(&rival);
    }
}

/// 照原文重新解析后，IP 的支持重新发布，都还对得上，不多问一次。
#[test]
fn ers_005_split_new_id_survives_an_identical_reparse() {
    for smaller in [false, true] {
        let case = case(true, smaller);
        for index in 0..2 {
            let doc = case.notes[index]["document_id"].as_str().unwrap();
            stage(&case.project, doc, 2, case.ip, &case.text(index));
        }
        recompute(&case.engine);
        case.usable(&case.new);
        assert_eq!(case.mentions(&case.new), set(&[&case.moved.mentions]));
    }
}

impl Case {
    fn text(&self, index: usize) -> String {
        let shown = self.run("note.show", json!({"note":self.notes[index]["note_id"]}));
        shown["window"]["text"].as_str().unwrap().to_owned()
    }
}

/// 没有登记过、也没有划入过支持的编号不放行，哪怕现有支持都还在当前一方。
#[test]
fn ers_005_split_id_without_received_support_still_needs_confirmation() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let hosts = [
        "store-01 的 operator 口令是 Qf8#Fiction29",
        "relay-02 的 shift_admin 口令是 Kd3#Fiction41",
    ]
    .map(|text| {
        let note = ok(&engine, "note.add", json!({"text":text,"no_parse":true}));
        let doc = note["document_id"].as_str().unwrap();
        graph::stage_paragraphs(&project.session, doc, 1, false, &[text]);
        recompute(&engine);
        let listed = ok(&engine, "entity.list", json!({"doc":doc,"type":["host"]}));
        let shown = detail(&engine, listed["items"][0]["id"].as_str().unwrap());
        assert_eq!(shown["entity"]["identity_kind"], "record_scoped");
        Person {
            id: shown["entity"]["id"].as_str().unwrap().to_owned(),
            mentions: shown["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["mention_id"].as_str().unwrap().to_owned())
                .collect(),
        }
    });
    let [a, b] = &hosts;
    let root = merge(&engine, a, b, false);
    split(&engine, &root, &a.mentions);
    let error = engine
        .run_command("entity.confirm", json!({"id":b.id}))
        .unwrap_err();
    assert!(error.message.contains(GONE), "{}", error.message);
    assert_eq!(error.advice.unwrap().params["can_confirm_current"], true);
}
