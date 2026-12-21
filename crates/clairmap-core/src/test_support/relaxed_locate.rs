//! 为原文定位测试准备真实的 L1 抽取、判真与图谱发布结果。

use std::time::Duration;

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::extract_cmd::ExtractTrigger;
use clairmap_contracts::rulepack::RelaxLevel;

use crate::Engine;
use crate::infra::db::OpSpec;
use crate::modules::{
    extract::{self, ExtractRequest, ExtractScope, RelaxVerdict, RulesetOptions},
    graph, parse, project,
};

/// 给测试的原文块前置一个空格，保留解析代、块 ID 和提及区间。
pub fn prepend_test_block_space(engine: &Engine, document: &str, block: &str) {
    let runtime = engine.runtime().expect("打开测试运行时");
    let session =
        project::open_session_for_write(&runtime.project_env(), &runtime.default_project_id)
            .expect("打开测试项目");
    let updated = session
        .db
        .write(OpSpec::new(AuditAction::Parse, Via::Cli), |tx| {
            let head = parse::current_ir(&tx.query_view(), document)?.expect("已有解析结果");
            parse::pad_block_text_for_test(tx, document, head.generation, block, " ", "")
        })
        .expect("写入错位夹具");
    assert_eq!(updated, 1);
}

/// 在已解析的测试资料中发布选定的 L1 候选，返回判真候选数。
pub fn publish_relaxed_mentions(
    engine: &Engine,
    document: &str,
    select: impl Fn(&str) -> bool,
) -> usize {
    let runtime = engine.runtime().expect("打开测试运行时");
    let session =
        project::open_session_for_write(&runtime.project_env(), &runtime.default_project_id)
            .expect("打开测试项目");
    let options = RulesetOptions {
        relax_level: RelaxLevel::L1,
        ..Default::default()
    };
    let request = ExtractRequest {
        trigger: ExtractTrigger::Manual,
        scope: ExtractScope::Document(document.to_owned()),
        threads: 1,
        doc_timeout: Duration::from_secs(30),
        max_mentions: 1000,
        interrupt: None,
        yara_max_mb: 32,
        sandbox: None,
    };
    let summary = extract::run_extract_configured(
        &session,
        &runtime.global,
        &request,
        None,
        Some(&graph::invalidate_document),
        options,
    )
    .expect("运行 L1 抽取");
    assert_eq!(summary.done, 1);
    let (snapshot, verdicts) = session
        .db
        .read(|view| {
            let head = parse::current_ir(view, document)?.expect("已有解析结果");
            let (snapshot, samples) =
                extract::relaxed_samples(view, document, head.generation, RelaxLevel::L1)?
                    .expect("已有放宽候选快照");
            let verdicts = samples
                .into_iter()
                .filter(|sample| select(&sample.raw))
                .map(|sample| (sample.id, RelaxVerdict::True))
                .collect::<Vec<_>>();
            Ok((snapshot, verdicts))
        })
        .expect("读取待判断候选");
    assert!(!verdicts.is_empty(), "虚构资料应命中放宽规则");
    let applied = session
        .db
        .write(OpSpec::new(AuditAction::LlmQueueChange, Via::Cli), |tx| {
            extract::apply_relaxed_judgements(
                tx,
                document,
                &snapshot,
                "fixture-judge",
                &verdicts,
                Some(&graph::invalidate_document),
            )
        })
        .expect("提交测试判真");
    assert!(applied);
    let maintained =
        graph::maintain_session(&session, &runtime, false, options, None).expect("发布测试图谱");
    assert_eq!((maintained.published, maintained.failed), (1, 0));
    verdicts.len()
}
