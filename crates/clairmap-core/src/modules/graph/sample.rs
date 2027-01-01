//! 通用命令/审计/契约测试使用的真实投影输入；不依赖外部 worker。

use clairmap_contracts::{
    audit::AuditAction,
    ir::{BlockKind, Locator, ParserInfo, TextOrigin},
    ontology::EntityType,
    worker::{AttemptResult, DoneStats},
};
use serde_json::{Value, json};

use crate::Engine;
use crate::infra::db::{OpSpec, SqlError};
use crate::infra::ids::HmacIds;
use crate::infra::jobs::{self, JobKind, TreeBudget};
use crate::infra::sandbox::{
    AttemptOutcome, StagedBlocks, StagedIr,
    validate::{AcceptedBlock, AcceptedHead, block_id, locator_jcs},
};
use crate::modules::{extract, note, parse, project};

pub(crate) fn sample_graph_command(engine: &Engine, operation: &str) -> Value {
    super::maintenance::with_test_run_budget(std::time::Duration::from_secs(600), || {
        sample(engine, operation)
    })
}

fn sample(engine: &Engine, operation: &str) -> Value {
    let runtime = engine.runtime().expect("初始化图谱示例");
    let project = project::current(&runtime.global, None)
        .expect("当前项目")
        .record
        .id;
    let session =
        project::open_session_for_write(&runtime.project_env(), &project).expect("项目会话");
    let body = if operation == "neighbors" {
        "节点 198.51.100.23 端口 8443/tcp\n198.51.100.23\n198.51.100.24\n星原测试系统"
    } else {
        "198.51.100.23\n198.51.100.23\n198.51.100.24\n星原测试系统"
    };
    let doc = note::add_note(&session, body, &Default::default())
        .expect("图谱示例文档")
        .document_id;
    let model_block = stage_sample_text(&session, &doc, body, "4".repeat(64));
    let extracted = engine
        .run_command("extract.run", json!({}))
        .expect("抽取图谱示例");
    assert!(extracted.error.is_none());
    if operation == "create" {
        session
            .db
            .write(OpSpec::new(AuditAction::LlmCall, session.via), |tx| {
                let mentions = [extract::SourceMention {
                    block_seq: 3,
                    block_id: model_block,
                    span: clairmap_contracts::common::Span {
                        start: 0,
                        end: "星原测试系统".len() as u32,
                    },
                    kind: EntityType::BusinessSystem,
                    column: None,
                    template: "note_extract.entities".into(),
                    template_version: 1,
                    model: "fixture".into(),
                    tier: "1A".into(),
                }];
                assert!(extract::replace_source_mentions(
                    tx,
                    extract::SourceReplacement {
                        document_id: &doc,
                        parse_generation: 1,
                        partition: extract::ModelPartition::Note,
                        mentions: &mentions,
                        collect_terms: false,
                        column_hints: &[],
                    },
                    Some(&super::invalidate_document)
                )?);
                Ok::<_, SqlError>(())
            })
            .expect("提交示例模型提及");
        let published = super::maintain_session(&session, &runtime, false, None, None)
            .expect("发布示例模型提及");
        assert_eq!(
            published.projection.state,
            clairmap_contracts::entity::ProjectionState::Current
        );
        let mentions = session
            .db
            .read(|view| extract::graph_mentions(view, &doc, 100))
            .expect("示例提及");
        let mention = mentions
            .iter()
            .find(|m| {
                m.entity_type == EntityType::BusinessSystem
                    && m.source == clairmap_contracts::ontology::Source::Model
            })
            .expect("模型提及");
        return json!({"mention":mention.id});
    }
    let ids = HmacIds::new(session.keys.id_key());
    let a = ids
        .entity_id(EntityType::Ip, 1, "198.51.100.23")
        .expect("示例实体 ID");
    let b = ids
        .entity_id(EntityType::Ip, 1, "198.51.100.24")
        .expect("示例实体 ID");
    if operation == "neighbors" {
        return json!({"entity":[a,b]});
    }
    let mentions = session
        .db
        .read(|view| extract::graph_mentions(view, &doc, 100))
        .expect("示例提及");
    let mention = &mentions
        .iter()
        .find(|m| m.entity_type == EntityType::Ip && m.raw == "198.51.100.23")
        .expect("来源提及")
        .id;
    let other = &mentions
        .iter()
        .find(|m| m.entity_type == EntityType::Ip && m.raw == "198.51.100.24")
        .expect("别名提及")
        .id;
    match operation {
        "merge" | "cannot-link" => json!({"a":a,"b":b}),
        "split" => json!({"id":a,"mention":[mention]}),
        "confirm" | "reject" => json!({"id":a}),
        "alias-add" => json!({"id":a,"mention":other}),
        "alias-remove" => {
            let reply = engine
                .run_command("entity.alias-add", json!({"id":a,"mention":other}))
                .expect("添加示例别名");
            json!({"id":a,"alias":reply.data["alias_id"]})
        }
        "select-mention" | "selection" => json!({"mention":mention}),
        _ => unreachable!("未知示例动作"),
    }
}

pub(crate) fn stage_fixture_note(engine: &Engine, doc: &str, body: &str) {
    use sha2::{Digest, Sha256};

    let runtime = engine.runtime().expect("初始化图谱夹具");
    let session =
        project::open_session_for_write(&runtime.project_env(), &runtime.default_project_id)
            .expect("打开测试项目");
    let sha = crate::infra::db::hex_lower(&Sha256::digest(body.as_bytes()));
    stage_sample_text(&session, doc, body, sha);
}

fn stage_sample_text(
    session: &project::ProjectSession,
    doc: &str,
    body: &str,
    sha: String,
) -> String {
    let blocks = body
        .lines()
        .enumerate()
        .map(|(i, text)| {
            let locator = Locator {
                line_start: Some(i as u32 + 1),
                line_end: Some(i as u32 + 1),
                ..Locator::default()
            };
            AcceptedBlock {
                index: i as u32,
                id: block_id(&sha, "clairmap.text@1", &locator_jcs(&locator), 0),
                parent: None,
                kind: BlockKind::Paragraph,
                text: text.into(),
                locator,
                hidden: None,
                origin: TextOrigin::Native,
                confidence: None,
            }
        })
        .collect::<Vec<_>>();
    let last_block = blocks.last().expect("夹具需有正文").id.clone();
    let block_count = blocks.len() as u32;
    let mut staged = StagedIr {
        head: AcceptedHead {
            markdown_tables: None,
            sha256: sha,
            size: body.len() as u64,
            detected: "text".into(),
            declared_extension: Some("txt".into()),
            extension_mismatch: false,
            encoding: None,
            parser: ParserInfo {
                id: "clairmap.text".into(),
                version: "1".into(),
            },
        },
        quality: Vec::new(),
        stats: DoneStats {
            blocks: block_count,
            ..Default::default()
        },
        blocks: StagedBlocks::Memory(blocks),
        children: Vec::new(),
        external_refs: Vec::new(),
    };
    session
        .db
        .write(OpSpec::new(AuditAction::Parse, session.via), |tx| {
            jobs::enqueue_once(tx, JobKind::Parse, doc, 1)?;
            let task = jobs::latest_task_of(&tx.query_view(), JobKind::Parse, doc)?
                .ok_or_else(|| SqlError::row_shape(0))?;
            let claimed = jobs::claim(tx, &task.task_id, "fixture-parse")?
                .ok_or_else(|| SqlError::row_shape(0))?;
            let outcome = AttemptOutcome::bare(AttemptResult::Done, None);
            jobs::finish_with_budget(tx, &claimed, &outcome, TreeBudget::ABSOLUTE)?;
            parse::commit_staged(tx, &claimed, &outcome, &mut staged)
        })
        .expect("提交示例 IR");
    last_block
}
