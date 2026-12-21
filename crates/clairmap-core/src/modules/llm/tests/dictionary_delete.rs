//! #397 的命令回归。用固定表头响应与截图识别后的 IR 替代模型和 OCR。

use clairmap_contracts::extract_cmd::{ExtractStatus, ExtractSummary, MentionList, MentionRow};

use super::{Engine, Env, FakeServer, LlmRunReport, Value, add_config, env_and_engine, json, ok};
use super::{openai_stream, project_events, seed_parse};
use crate::modules::parse::seed_stable_current_text;

const NAME: &str = "秦海澜";
const DICTIONARY: &str = "dict/clairmap.model-dictionary.person";
const TABLE: &str = r#"{"rows":2,"columns":1}"#;
const HEADER: &str = r#"{"row":0,"column":0,"row_span":1,"col_span":1}"#;
const CELL: &str = r#"{"row":1,"column":0,"row_span":1,"col_span":1}"#;

struct Fixture {
    env: Env,
    engine: Engine,
    _server: FakeServer,
}

impl Fixture {
    fn new() -> Self {
        let (env, engine) = env_and_engine();
        let server = FakeServer::start(|request, _| {
            assert_eq!(request.task(), "header_map");
            openai_stream(r#"{"columns":[{"index":0,"type":"person"}]}"#)
        });
        add_config(&engine, "map", &server.base_url(), json!({}));
        Self {
            env,
            engine,
            _server: server,
        }
    }

    fn import(&self, file: &str) -> String {
        let path = self.env.root().join(file);
        std::fs::write(&path, file).expect("准备合成文件");
        ok::<Value>(
            &self.engine,
            "import",
            json!({"paths":[path],"no_parse":true,"on_duplicate":"append"}),
        )["items"][0]["document_id"]
            .as_str()
            .expect("资料 ID")
            .to_owned()
    }

    fn table(&self, file: &str) -> String {
        let document = self.import(file);
        seed_parse(&self.engine, |tx| {
            seed_stable_current_text(
                tx,
                &document,
                &[
                    ("table", Some(TABLE), "", None),
                    ("table_cell", Some(HEADER), "姓名", Some(0)),
                    ("table_cell", Some(CELL), NAME, Some(0)),
                ],
            )
        });
        document
    }

    fn collect(&self, document: &str) {
        let report: LlmRunReport = ok(
            &self.engine,
            "llm.run",
            json!({"document":document,"task":"header_map","config":"map"}),
        );
        assert_eq!(report.results.len(), 1, "显式运行一次表头分析");
        assert_eq!(report.results[0].job.state, "done");
    }

    fn screenshot(&self, file: &str) -> String {
        let document = self.import(file);
        seed_parse(&self.engine, |tx| {
            seed_stable_current_text(
                tx,
                &document,
                &[("paragraph", None, "成绩登记：秦海澜", None)],
            )
        });
        document
    }

    fn delete(&self, document: &str) -> Value {
        ok(
            &self.engine,
            "doc.delete",
            json!({"document":document,"yes":true}),
        )
    }

    fn scan(&self, document: &str) -> Vec<MentionRow> {
        let _: ExtractSummary = ok(&self.engine, "extract.run", json!({"doc":document}));
        self.hits(document, false)
    }

    fn hits(&self, document: &str, include_retired: bool) -> Vec<MentionRow> {
        let mentions: MentionList = ok(
            &self.engine,
            "mention.list",
            json!({"doc":document,"entity_type":"person","include_retired":include_retired}),
        );
        mentions
            .items
            .into_iter()
            .filter(|row| row.rule.as_deref() == Some(DICTIONARY))
            .collect()
    }
}

#[test]
fn llm_006_397_deleted_table_does_not_match_a_later_screenshot() {
    let kept = Fixture::new();
    kept.collect(&kept.table("成绩表.xlsx"));
    assert_eq!(kept.scan(&kept.screenshot("截图.bmp")).len(), 1);

    let removed = Fixture::new();
    let table = removed.table("成绩表.xlsx");
    removed.collect(&table);
    let mut confirm = removed
        .engine
        .confirmation("doc.delete", json!({"document":table}))
        .expect("确认调用成功")
        .expect("有注销确认");
    assert!(
        confirm
            .text
            .contains("从这份资料收进模型词表的 1 条词条将停用")
    );
    assert!(!confirm.text.contains(NAME));
    confirm.params["yes"] = json!(true);
    let receipt: Value = ok(&removed.engine, "doc.delete", confirm.params);
    assert_eq!(receipt["deleted"], 1);
    assert_eq!(receipt["model_dictionary_stopped"], 1);
    assert!(!receipt.to_string().contains(NAME));
    let events = project_events(&removed.engine);
    let audit = events
        .iter()
        .find(|event| event.action == "document_delete")
        .and_then(|event| event.detail.as_ref())
        .expect("注销审计细节");
    assert_eq!(audit["model_dictionary_stopped"], 1);
    assert!(!audit.to_string().contains(NAME));
    let list: Value = ok(&removed.engine, "llm.dictionary-list", json!({}));
    assert_eq!(list["items"][0]["text"], NAME);
    assert_eq!(list["items"][0]["enabled"], false);
    assert_eq!(list["items"][0]["reason"], "来源资料已注销");
    assert_eq!(
        removed.scan(&removed.screenshot("截图.bmp")).len(),
        0,
        "注销后导入的截图仍被旧词条命中"
    );
}

#[test]
fn llm_006_397_term_stays_active_until_its_last_source_is_deleted() {
    let f = Fixture::new();
    let a = f.table("成绩表 A.xlsx");
    let c = f.table("成绩表 C.xlsx");
    f.collect(&a);
    f.collect(&c);
    let screenshot = f.screenshot("截图.bmp");
    assert_eq!(f.scan(&screenshot).len(), 1);

    let first = f.delete(&a);
    assert_eq!(first["deleted"], 1);
    assert_eq!(first["model_dictionary_stopped"], 0);
    assert_eq!(f.scan(&screenshot).len(), 1);
    let last = f.delete(&c);
    assert_eq!(last["deleted"], 1);
    assert_eq!(last["model_dictionary_stopped"], 1);
    assert_eq!(f.scan(&screenshot).len(), 0, "最后一个来源注销后仍命中");
}

#[test]
fn llm_006_ext_012_397_existing_dictionary_hit_retires_during_stale_scan() {
    let f = Fixture::new();
    let table = f.table("成绩表.xlsx");
    f.collect(&table);
    let screenshot = f.screenshot("截图.bmp");
    let before = f.scan(&screenshot);
    assert_eq!(before.len(), 1);
    assert_eq!(f.delete(&table)["deleted"], 1);

    let current = f.hits(&screenshot, false);
    assert_eq!(current.len(), 1, "注销事务应保留其他资料的提及");
    assert_eq!(current[0].id, before[0].id);
    let status: ExtractStatus = ok(&f.engine, "extract.status", json!({}));
    assert_eq!(status.documents_stale, 1, "截图应等候按新规则重抽");
    let run: ExtractSummary = ok(&f.engine, "extract.run", json!({"stale":true}));
    assert_eq!((run.documents, run.mentions_retired), (1, 1));
    assert!(f.hits(&screenshot, false).is_empty());
    let history = f.hits(&screenshot, true);
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].id, before[0].id);
    assert!(history[0].retired);
}

#[test]
fn llm_006_397_reimport_does_not_restore_terms_until_reanalysis() {
    let f = Fixture::new();
    let a = f.table("成绩表.xlsx");
    f.collect(&a);
    let screenshot = f.screenshot("截图.bmp");
    assert_eq!(f.scan(&screenshot).len(), 1);
    assert_eq!(f.delete(&a)["deleted"], 1);
    let returned = f.table("成绩表.xlsx");
    assert_eq!(returned, a);
    assert_eq!(f.scan(&screenshot).len(), 0, "重新导入就恢复了词条");

    f.collect(&returned);
    assert_eq!(f.scan(&screenshot).len(), 1);
}

#[test]
fn llm_006_nte_003_rework_last_note_source_retires_dictionary_terms() {
    let f = Fixture::new();
    let file = "同内容成绩表.xlsx";
    let doc = f.table(file);
    let note: Value = ok(&f.engine, "note.add", json!({"text":file,"no_parse":true}));
    assert_eq!(note["document_id"], doc);
    f.collect(&doc);
    assert_eq!(f.delete(&doc)["retained_for_note"], 1);
    assert_eq!(f.scan(&f.screenshot("还有笔记.bmp")).len(), 1);
    let result: Value = ok(
        &f.engine,
        "note.delete",
        json!({"note":note["note_id"],"yes":true}),
    );
    assert_eq!(result["deleted"], 1);
    assert_eq!(f.scan(&f.screenshot("没有出处.bmp")).len(), 0);
}

#[test]
fn llm_006_nte_003_rework_edit_retires_the_previous_notes_dictionary_source() {
    let f = Fixture::new();
    let file = "编辑前成绩表.xlsx";
    let doc = f.table(file);
    let note: Value = ok(&f.engine, "note.add", json!({"text":file,"no_parse":true}));
    f.collect(&doc);
    assert_eq!(f.delete(&doc)["retained_for_note"], 1);
    let version: Value = ok(&f.engine, "note.show", json!({"note":note["note_id"]}));
    let result: Value = ok(
        &f.engine,
        "note.edit",
        json!({
            "note":note["note_id"],"base_version":version["version"]["version_id"],
            "text":"修改后的笔记内容","no_parse":true
        }),
    );
    assert_ne!(result["document_id"], doc);
    assert_eq!(f.scan(&f.screenshot("替换后的资料.bmp")).len(), 0);
}

#[test]
fn llm_006_nte_003_rework_switching_file_and_note_retires_previous_sources() {
    let f = Fixture::new();
    let file = "互换成绩表.xlsx";
    let doc = f.table(file);
    f.collect(&doc);
    let note: Value = ok(&f.engine, "note.add", json!({"text":file,"no_parse":true}));
    assert_eq!(note["document_id"], doc);
    let screenshot = f.screenshot("互换后的资料.bmp");
    assert_eq!(f.scan(&screenshot).len(), 0, "文件切换到笔记");
    f.collect(&doc);
    assert_eq!(f.scan(&screenshot).len(), 1);
    let result: Value = ok(
        &f.engine,
        "note.delete",
        json!({"note":note["note_id"],"yes":true}),
    );
    assert_eq!(result["retained"], 1);
    assert_eq!(f.scan(&screenshot).len(), 0, "笔记切换回文件");
}

#[test]
fn llm_006_sec_011_rework_confirmation_allows_the_stop_set_to_shrink() {
    let f = Fixture::new();
    let a = f.table("先分析.xlsx");
    let b = f.table("确认后分析.xlsx");
    f.collect(&a);
    let mut confirmation = f
        .engine
        .confirmation("doc.delete", json!({"document":a}))
        .expect("有权限")
        .expect("需要确认");
    assert!(confirmation.text.contains("1 条词条将停用"));
    f.collect(&b);
    confirmation.params["yes"] = json!(true);
    let result: Value = ok(&f.engine, "doc.delete", confirmation.params);
    assert_eq!(result["model_dictionary_stopped"], 0);
    assert_eq!(f.scan(&f.screenshot("共同来源.bmp")).len(), 1);
}

#[test]
fn llm_006_sec_011_rework_confirmation_rejects_a_new_term_to_stop() {
    let f = Fixture::new();
    let doc = f.table("等候分析.xlsx");
    let mut confirmation = f
        .engine
        .confirmation("doc.delete", json!({"document":doc}))
        .unwrap()
        .unwrap();
    f.collect(&doc);
    confirmation.params["yes"] = json!(true);
    let error = f
        .engine
        .run_command("doc.delete", confirmation.params)
        .expect_err("新增停用词条应要求重新确认");
    assert_eq!(error.code, clairmap_contracts::cli::ErrorCode::Conflict);
    assert_eq!(f.scan(&f.screenshot("等待重新确认.bmp")).len(), 1);
    assert_eq!(f.delete(&doc)["model_dictionary_stopped"], 1);
}

#[test]
fn llm_006_rework_deletion_wins_over_late_header_response() {
    use std::sync::{Mutex, mpsc};
    use std::time::Duration;

    let f = Fixture::new();
    let doc = f.table("分析中的资料.xlsx");
    let (connected, wait_connected) = mpsc::channel();
    let (release, wait_release) = mpsc::channel();
    let wait_release = Mutex::new(wait_release);
    let timeout = Duration::from_secs(20);
    let server = FakeServer::start(move |request, _| {
        assert_eq!(request.task(), "header_map");
        connected.send(()).unwrap();
        wait_release.lock().unwrap().recv_timeout(timeout).unwrap();
        openai_stream(r#"{"columns":[{"index":0,"type":"person"}]}"#)
    });
    add_config(&f.engine, "blocked", &server.base_url(), json!({}));
    let engine = f.env.engine();
    std::thread::scope(|scope| {
        let job = scope.spawn(|| {
            ok::<LlmRunReport>(
                &engine,
                "llm.run",
                json!({"document":doc, "task":"header_map", "config":"blocked"}),
            )
        });
        wait_connected.recv_timeout(timeout).unwrap();
        let result = f.delete(&doc);
        release.send(()).unwrap();
        assert_eq!(result["deleted"], 1);
        assert_eq!(job.join().unwrap().results[0].job.state, "cancelled");
    });
    assert_eq!(f.scan(&f.screenshot("分析结束后.bmp")).len(), 0);
}
