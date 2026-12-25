//! 已有人工类别的资料重复导入不改（ING-017）：时间先后、中断续导、同批两次、子文件。

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use clairmap_contracts::classify::{DocClassifyParams, KeptSource};
use clairmap_contracts::config::ImportConfig;
use clairmap_contracts::ingest::ImportParams;

use super::fixture::{Tree, params};
use super::pipeline::{import, try_import};
use super::read_as::only_document;
use super::support::{TestProject, write_tx};
use crate::infra::db::{Db, DbKind, OpenOptions};
use crate::modules::audit::SqlAuditor;
use crate::modules::ingest::kept_category::kept;
use crate::modules::ingest::{Effect, Fault, FaultPlan, ImportRequest};
use crate::modules::project::{PROJECT_DB_FILE, ProjectSession};
use crate::modules::{classify, project_db_modules};

const FIRST: &str = "credentials";
const MANUAL: &str = "network_assets";
const LATER: &str = "business_data";

fn request(tree: &Tree, category: &str) -> ImportRequest {
    ImportRequest::new(
        ImportParams {
            recursive: true,
            category: Some(category.into()),
            ..params(&[tree.plain()])
        },
        ImportConfig::default(),
    )
}

fn classify_as(session: &ProjectSession, document: &str, category: &str) {
    write_tx(session, |tx| {
        classify::apply(
            tx,
            document,
            &DocClassifyParams {
                category: Some(category.into()),
                ..DocClassifyParams::default()
            },
            "cli",
        )
        .map(|_| ())
    });
}

/// 没改的（类别，来源），按文档 ID。
fn left(session: &ProjectSession, batch: &str) -> Vec<(String, KeptSource)> {
    [KeptSource::Manual, KeptSource::Import]
        .into_iter()
        .flat_map(|source| {
            session
                .db
                .read(|view| kept(view, batch, source))
                .expect("读")
        })
        .map(|row| (row.kept.category, row.kept.source))
        .collect()
}

fn current(session: &ProjectSession, document: &str) -> Option<String> {
    session
        .db
        .read(|view| classify::human_category(view, document))
        .expect("读")
        .map(|kept| kept.category)
}

/// 换成物理时钟由测试改写的连接。
fn with_clock(project: &mut TestProject) -> Arc<AtomicU64> {
    let time = Arc::new(AtomicU64::new(4_000_000_000_000));
    let clock = Arc::clone(&time);
    let kind = DbKind::Project {
        project_id: project.project_id.clone(),
    };
    let session = &mut project.session;
    session.db = Db::open(
        &session.dir.join(PROJECT_DB_FILE),
        &session.keys.db_key(),
        OpenOptions::new(kind.clone(), session.client_id.clone())
            .wall_clock(move || clock.load(Ordering::SeqCst)),
        Arc::new(SqlAuditor::new()),
        &project_db_modules(&kind),
    )
    .expect("打开");
    time
}

/// 先归类，再导入，再由用户改一次；`tick` 决定每一步之间物理时钟怎么走。
fn order_holds(tick: impl Fn(&AtomicU64)) {
    let mut project = TestProject::new();
    let time = with_clock(&mut project);
    let session = &project.session;
    let tree = Tree::new();
    tree.write("a.txt", b"body");
    import(session, &request(&tree, FIRST));
    let document = only_document(session);
    tick(&time);
    classify_as(session, &document, MANUAL);
    tick(&time);
    let batch = import(session, &request(&tree, LATER))
        .report
        .batch
        .batch_id;
    assert_eq!(current(session, &document).as_deref(), Some(MANUAL));
    assert_eq!(left(session, &batch), [(MANUAL.into(), KeptSource::Manual)]);
    tick(&time);
    classify_as(session, &document, FIRST);
    assert!(left(session, &batch).is_empty(), "导入之后用户自己改的不算");
}

// REQ: ING-017、ARC-009
#[test]
fn ing_017_the_order_holds_when_the_clock_goes_backwards() {
    order_holds(|time| {
        time.fetch_sub(3_600_000, Ordering::SeqCst);
    });
}

// REQ: ING-017、ARC-009
#[test]
fn ing_017_the_order_holds_within_one_millisecond() {
    order_holds(|_| {});
}

// REQ: ING-017、ING-012（中途被杀后续完，与一次跑完相同；同一内容在一批里出现两次只算一份）
#[test]
fn ing_017_a_resumed_import_keeps_the_same_documents_as_a_clean_run() {
    let run = |crash: bool| {
        let project = TestProject::new();
        let session = &project.session;
        let earlier = Tree::new();
        for name in ["a", "b", "c"] {
            earlier.write(&format!("{name}.txt"), name.as_bytes());
        }
        import(session, &request(&earlier, FIRST));
        let tree = Tree::new();
        for (name, body) in [("1", "a"), ("2", "b"), ("3", "a"), ("4", "c"), ("5", "new")] {
            tree.write(&format!("{name}.txt"), body.as_bytes());
        }
        if crash {
            let mut crashing = request(&tree, LATER);
            crashing.fault = Some(
                FaultPlan::new(|at| match at {
                    Fault::AfterGroup { group: 1 } => Effect::Crash,
                    _ => Effect::Continue,
                })
                .with_groups(1, 60_000)
                .shared(),
            );
            assert!(try_import(session, &crashing).is_err());
        }
        let report = import(session, &request(&tree, LATER)).report;
        assert_eq!(report.resumed, crash);
        left(session, &report.batch.batch_id)
    };
    let clean = run(false);
    assert_eq!(clean, vec![(FIRST.to_owned(), KeptSource::Import); 3]);
    assert_eq!(run(true), clean);
}
