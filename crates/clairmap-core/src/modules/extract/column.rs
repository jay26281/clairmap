//! 单行表头的程序核对（D117）。列类型来自模型，值只从 IR 或已有规则提及取得。

use std::collections::{BTreeMap, HashMap};

use clairmap_contracts::ir::BlockKind;
use clairmap_contracts::ontology::{AttributePair, EntityType};
use clairmap_contracts::rulepack::Validator;
use clairmap_rules::validate::check;
use serde::{Deserialize, Serialize};

use super::store;
use crate::infra::db::{Query, SqlError, Tx, parse_enum};
use crate::modules::parse;

/// 确定性或秘密类不由表头带出；这些列可以给已有规则命中提供类型线索。
pub(crate) fn soft_type(label: &str) -> Option<EntityType> {
    match label {
        "person" => Some(EntityType::Person),
        "department" => Some(EntityType::Department),
        "organization" => Some(EntityType::Organization),
        "business_system" => Some(EntityType::BusinessSystem),
        "host" => Some(EntityType::Host),
        _ => None,
    }
}

/// D173 扩展只用于表头，正文抽取的类型白名单保持独立。
pub(crate) fn access_type(label: &str) -> Option<EntityType> {
    match label {
        "account" => Some(EntityType::Account),
        "credential" => Some(EntityType::Credential),
        _ => None,
    }
}

pub(crate) fn candidate_type(label: &str) -> Option<EntityType> {
    access_type(label).or_else(|| soft_type(label))
}

fn loose_name(value: &str) -> bool {
    (2..=80).contains(&value.chars().count())
        && value.chars().any(char::is_alphabetic)
        && value
            .chars()
            .all(|ch| ch.is_alphanumeric() || " ·()（）&.-_".contains(ch))
        && !matches!(
            value.to_ascii_lowercase().as_str(),
            "null"
                | "none"
                | "unknown"
                | "test"
                | "todo"
                | "true"
                | "false"
                | "无"
                | "未知"
                | "默认"
                | "其他"
                | "未填写"
        )
}

fn person(value: &str) -> bool {
    let han = |ch| matches!(ch, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}');
    if (2..=4).contains(&value.chars().count()) && value.chars().all(han) {
        return ![
            "系统",
            "公司",
            "集团",
            "部门",
            "中心",
            "学院",
            "管理",
            "运维",
            "测试",
            "管理员",
            "联系人",
            "负责人",
            "用户",
            "姓名",
        ]
        .iter()
        .any(|word| value.contains(word));
    }
    let parts: Vec<_> = value.split_whitespace().collect();
    (2..=4).contains(&parts.len())
        && parts.iter().all(|part| {
            part.chars().any(char::is_alphabetic)
                && part
                    .chars()
                    .all(|ch| ch.is_alphabetic() || ch == '-' || ch == '\'')
                && part.chars().next().is_some_and(char::is_uppercase)
        })
}

/// 样例全过才自动采用；采用后的每个单元格还独立核对。宁留空，不把列型强加给混合内容。
pub(crate) fn column_value_fits(label: &str, raw: &str) -> bool {
    let value = raw.trim();
    if value.is_empty() || value.len() > 512 {
        return false;
    }
    match label {
        "account" => {
            clairmap_rules::engine::confidence::model_shape_fits(EntityType::Account, value)
        }
        "credential" => {
            (2..=128).contains(&value.chars().count())
                && !value.chars().any(char::is_control)
                && !value.contains(['\r', '\n'])
        }
        "person" => loose_name(value) && person(value),
        "department" => {
            loose_name(value)
                && (["部", "处", "室", "科", "中心", "组", "局", "办", "队"]
                    .iter()
                    .any(|s| value.ends_with(s))
                    || ["department", "division", "office"]
                        .iter()
                        .any(|s| value.to_ascii_lowercase().contains(s)))
        }
        "organization" => {
            loose_name(value)
                && ([
                    "公司", "集团", "银行", "局", "院", "大学", "医院", "协会", "所", "厂",
                ]
                .iter()
                .any(|s| value.ends_with(s))
                    || ["ltd", "inc", "bank", "corp", "university"]
                        .iter()
                        .any(|s| value.to_ascii_lowercase().contains(s)))
        }
        "business_system" => loose_name(value),
        "host" => {
            loose_name(value)
                && value.is_ascii()
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                && (value.contains('-') || value.bytes().any(|b| b.is_ascii_digit()))
        }
        "phone" => check(&Validator::Phone, value),
        "email" => check(&Validator::Email, value),
        "id_card" => check(&Validator::IdCard, value),
        "bank_card" => check(&Validator::Luhn, value),
        "domain" => check(&Validator::Domain, value),
        "ip" => check(&Validator::Ipv4, value) || check(&Validator::Ipv6, value),
        "url" => check(&Validator::Url, value),
        "mac" => check(&Validator::Mac, value),
        "record_number" => {
            (4..=64).contains(&value.len())
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                && value.bytes().any(|b| b.is_ascii_digit())
        }
        _ => false,
    }
}

// 基础值单独保留，避免重新提交或撤销时用已经截到 0/1 的结果倒推。
pub(super) const SCORE_ATTRIBUTE: &str = "_clairmap_column_score_v1";

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct ColumnScore {
    base: f64,
    header: String,
    label: String,
}

/// 经过样例校验的某列。本模块仍复核其确实是当前 IR 里的表头。
pub(crate) struct ColumnHint {
    pub(crate) header_id: String,
    pub(crate) label: String,
}

fn score_label(label: &str, kind: EntityType) -> Option<f64> {
    let expected = match label {
        "phone" => EntityType::Phone,
        "id_card" => EntityType::IdCard,
        "bank_card" => EntityType::BankCard,
        "email" => EntityType::Email,
        "domain" => EntityType::Domain,
        "ip" => EntityType::Ip,
        "url" => EntityType::Url,
        "mac" => EntityType::Mac,
        "record_number" => {
            return matches!(
                kind,
                EntityType::Phone | EntityType::IdCard | EntityType::BankCard
            )
            .then_some(-0.2);
        }
        label => soft_type(label)?,
    };
    (kind == expected).then_some(0.1)
}

fn adjusted(base: f64, label: &str, kind: EntityType) -> Option<f64> {
    score_label(label, kind).map(|offset| (base + offset).clamp(0.0, 1.0))
}

/// 规则包不能冒用受控分数。规则重跑保留同 ID 仍适用的列调整，用引擎此次给的基础值重算。
pub(super) fn on_rule_replace(
    kind: EntityType,
    eligible: bool,
    base: f64,
    attrs: &[AttributePair],
    prior: Option<&str>,
) -> Result<(f64, String), SqlError> {
    let mut attrs: Vec<_> = attrs
        .iter()
        .filter(|a| a.name != SCORE_ATTRIBUTE)
        .cloned()
        .collect();
    let old = if eligible && (kind == EntityType::Host || !has_fused_confidence(&attrs)) {
        prior.map(read_score).transpose()?.flatten()
    } else {
        None
    };
    let score = if let Some(mut old) = old
        && let Some(confidence) = adjusted(base, &old.label, kind)
    {
        let confidence = if kind == EntityType::Host && old.label == "host" {
            f64::from(clairmap_rules::engine::confidence::column_corroboration(
                base as f32,
                true,
                &mut attrs,
            ))
        } else {
            confidence
        };
        old.base = base;
        put_score(&mut attrs, old)?;
        confidence
    } else {
        base
    };
    Ok((score, encode_attributes(&attrs)?))
}

pub(super) fn attach_host_support(
    tx: &mut Tx<'_>,
    rule: &str,
    header: &str,
) -> Result<(), SqlError> {
    let Some(row) = store::mention_by_id(&tx.query_view(), rule)? else {
        return Ok(());
    };
    let mut attrs: Vec<AttributePair> =
        serde_json::from_str(&row.attributes).map_err(|_| SqlError::row_shape(0))?;
    let base = score_in(&attrs).map_or(row.confidence, |current| current.base);
    let confidence =
        clairmap_rules::engine::confidence::column_corroboration(base as f32, true, &mut attrs);
    put_score(
        &mut attrs,
        ColumnScore {
            base,
            header: header.into(),
            label: "host".into(),
        },
    )?;
    store::set_column_score(tx, rule, f64::from(confidence), &encode_attributes(&attrs)?)?;
    Ok(())
}

pub(super) fn review_rule_score(
    score: f64,
    kind: EntityType,
    verdict: Option<bool>,
    attrs: &mut Vec<AttributePair>,
) -> Result<f64, SqlError> {
    use clairmap_rules::engine::confidence::{column_corroboration, strict_judgement};
    let Some(mut column) = score_in(attrs) else {
        return Ok(f64::from(strict_judgement(score as f32, verdict, attrs)));
    };
    column.base = f64::from(strict_judgement(column.base as f32, verdict, attrs));
    let score = if kind == EntityType::Host && column.label == "host" {
        f64::from(column_corroboration(column.base as f32, true, attrs))
    } else {
        adjusted(column.base, &column.label, kind).unwrap_or(column.base)
    };
    put_score(attrs, column)?;
    Ok(score)
}

fn read_score(attrs: &str) -> Result<Option<ColumnScore>, SqlError> {
    let attrs: Vec<AttributePair> =
        serde_json::from_str(attrs).map_err(|_| SqlError::row_shape(0))?;
    Ok(score_in(&attrs))
}

fn score_in(attrs: &[AttributePair]) -> Option<ColumnScore> {
    attrs
        .iter()
        .find(|a| a.name == SCORE_ATTRIBUTE)
        .and_then(|a| serde_json::from_str::<ColumnScore>(&a.value).ok())
        .filter(|score| (0.0..=1.0).contains(&score.base))
}

fn has_fused_confidence(attrs: &[AttributePair]) -> bool {
    clairmap_rules::engine::confidence::is_fused(attrs)
}

fn encode_attributes(attrs: &[AttributePair]) -> Result<String, SqlError> {
    let mut value = serde_json::to_value(attrs).map_err(|_| SqlError::row_shape(0))?;
    value.sort_all_objects();
    serde_json::to_string(&value).map_err(|_| SqlError::row_shape(0))
}

fn put_score(attrs: &mut Vec<AttributePair>, score: ColumnScore) -> Result<(), SqlError> {
    let mut value = serde_json::to_value(score).map_err(|_| SqlError::row_shape(0))?;
    value.sort_all_objects();
    attrs.retain(|attr| attr.name != SCORE_ATTRIBUTE);
    attrs.push(AttributePair {
        name: SCORE_ATTRIBUTE.into(),
        value: value.to_string(),
    });
    Ok(())
}

/// 只载入有支持的当前列；合并单元格或缺少足够样例的整列不应用。
fn cells_of_columns(
    view: &Query<'_>,
    doc: &str,
    generation: u32,
    hints: &[ColumnHint],
) -> Result<HashMap<String, (String, String)>, SqlError> {
    if hints.is_empty() {
        return Ok(HashMap::new());
    }
    let wanted: HashMap<_, _> = hints
        .iter()
        .map(|hint| (hint.header_id.as_str(), hint.label.as_str()))
        .collect();
    let mut table_columns = BTreeMap::new();
    let mut data = Vec::new();
    let mut invalid = std::collections::HashSet::new();
    let mut tables = std::collections::HashSet::new();
    let mut after = None;
    loop {
        let page = parse::ir_blocks_after(view, doc, generation, after, 32)?;
        if page.is_empty() {
            break;
        }
        for block in page {
            after = Some(block.seq);
            if matches!(block.kind, BlockKind::Table { .. }) {
                tables.insert(block.seq);
            }
            let (
                Some(table),
                BlockKind::TableCell {
                    row,
                    column,
                    row_span,
                    col_span,
                },
            ) = (block.parent_seq, block.kind)
            else {
                continue;
            };
            if row_span != 1 || col_span != 1 {
                invalid.insert(table);
            } else if row == 0 {
                if let Some(label) = wanted.get(block.block_id.as_str()) {
                    table_columns.insert((table, column), (block.block_id, *label));
                }
            } else if let Some((header, label)) = table_columns.get(&(table, column)) {
                data.push((
                    table,
                    column,
                    row,
                    block.block_id,
                    header.clone(),
                    *label,
                    block.text.trim().is_empty(),
                    column_value_fits(label, &block.text),
                ));
            }
        }
    }
    let mut samples: HashMap<_, (bool, bool)> = HashMap::new();
    for (table, column, row, _, _, _, empty, fits) in &data {
        if *row <= 3 && !empty {
            let (found, valid) = samples.entry((*table, *column)).or_insert((false, true));
            *found = true;
            *valid &= fits;
        }
    }
    Ok(data
        .into_iter()
        .filter_map(|(table, column, _, id, header, label, _, fits)| {
            (fits
                && tables.contains(&table)
                && !invalid.contains(&table)
                && samples.get(&(table, column)) == Some(&(true, true)))
            .then_some((id, (header, label.to_owned())))
        })
        .collect())
}

/// 新映射替换上次的分数提示；撤回时只还原指定列表头的分数。
pub(super) fn update_scores(
    tx: &mut Tx<'_>,
    doc: &str,
    generation: u32,
    hints: &[ColumnHint],
    revoke: Option<&str>,
) -> Result<u64, SqlError> {
    let view = tx.query_view();
    let rows = store::column_score_rows(&view, doc, !hints.is_empty())?;
    if rows.is_empty() {
        return Ok(0);
    }
    let cells =
        if store::state_of(&view, doc)?.is_some_and(|state| state.parse_generation == generation) {
            cells_of_columns(&view, doc, generation, hints)?
        } else {
            HashMap::new()
        };
    let mut changed = 0;
    for row in rows {
        let mut attrs: Vec<AttributePair> =
            serde_json::from_str(&row.attributes).map_err(|_| SqlError::row_shape(0))?;
        let old = score_in(&attrs);
        if revoke.is_some_and(|header| old.as_ref().is_none_or(|old| old.header != header)) {
            continue;
        }
        let base = old.as_ref().map_or(row.confidence, |old| old.base);
        let kind: EntityType =
            parse_enum(&row.entity_type).ok_or_else(|| SqlError::row_shape(0))?;
        if kind != EntityType::Host && has_fused_confidence(&attrs) {
            continue;
        }
        let update = cells.get(&row.block_id).and_then(|(header, label)| {
            (!row.deleted
                && !row.example
                && !row.partial
                && !row.unbound
                && row.parts.is_none()
                && !kind.is_secret())
            .then(|| adjusted(base, label, kind))
            .flatten()
            .map(|new| {
                (
                    new,
                    ColumnScore {
                        base,
                        header: header.clone(),
                        label: label.clone(),
                    },
                )
            })
        });
        let (mut score, next) = update.map_or((base, None), |(score, next)| (score, Some(next)));
        if kind == EntityType::Host && (next.is_some() || old.is_some()) {
            score = f64::from(clairmap_rules::engine::confidence::column_corroboration(
                base as f32,
                next.is_some(),
                &mut attrs,
            ));
        }
        if old == next && (score - row.confidence).abs() < f64::EPSILON {
            continue;
        }
        if let Some(next) = next {
            put_score(&mut attrs, next)?;
        } else {
            attrs.retain(|a| a.name != SCORE_ATTRIBUTE);
        }
        changed += store::set_column_score(tx, &row.id, score, &encode_attributes(&attrs)?)?;
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clairmap_contracts::common::Span;
    use clairmap_rules::{engine::CandidateMention, ids::mention_id};

    use crate::modules::extract::{
        ModelPartition, SourceReplacement, replace_source_mentions, revoke_model_column,
    };
    use crate::modules::ingest::test_support::{TestProject, write_tx};

    #[test]
    fn ext_006_rule_replacement_discards_an_old_column_adjustment_for_fused_scores() {
        let mut previous = Vec::new();
        put_score(
            &mut previous,
            ColumnScore {
                base: 0.5,
                header: "blk_fixture".into(),
                label: "person_name".into(),
            },
        )
        .expect("旧列评分");
        let prior = encode_attributes(&previous).expect("旧提及属性");
        let evidence = AttributePair {
            name: "_clairmap_confidence_v1".into(),
            value: serde_json::json!({
                "version": 1,
                "prior": 0.5,
                "band": "high",
                "contributions": [{"signal": "value_shape", "delta": 1.5}],
                "example_capped": false
            })
            .to_string(),
        };
        let (score, attrs) =
            on_rule_replace(EntityType::Person, true, 0.82, &[evidence], Some(&prior))
                .expect("重抽保留融合分数");
        assert!((score - 0.82).abs() < f64::EPSILON);
        assert!(read_score(&attrs).expect("读取属性").is_none());
    }

    #[test]
    fn plg_004_llm_006_scores_follow_physical_columns_and_are_reversible() {
        let project = TestProject::new();
        let session = &project.session;
        let reply = project
            .env
            .engine()
            .run_command(
                "note.add",
                serde_json::json!({"text":"合成表格来源","no_parse":true}),
            )
            .unwrap();
        assert!(reply.error.is_none());
        let doc = reply.data["document_id"].as_str().unwrap();
        let attrs = [
            r#"{"row":0,"column":0,"row_span":1,"col_span":1}"#,
            r#"{"row":0,"column":1,"row_span":1,"col_span":1}"#,
            r#"{"row":1,"column":0,"row_span":1,"col_span":1}"#,
            r#"{"row":1,"column":1,"row_span":1,"col_span":1}"#,
        ];
        let raw = "13800138000";
        write_tx(session, |tx| {
            parse::seed_current_text(
                tx,
                doc,
                &[
                    ("table", Some(r#"{"rows":2,"columns":2}"#), "", None),
                    ("table_cell", Some(attrs[0]), "联系电话", Some(0)),
                    ("table_cell", Some(attrs[1]), "订单号", Some(0)),
                    ("table_cell", Some(attrs[2]), raw, Some(0)),
                    ("table_cell", Some(attrs[3]), raw, Some(0)),
                ],
            )
        });
        let (head, blocks) = session
            .db
            .read(|view| {
                let head = parse::current_ir(view, doc)?.expect("已解析");
                let blocks = parse::ir_blocks_after(view, doc, head.generation, None, 16)?;
                Ok((head.generation, blocks))
            })
            .expect("读 IR");
        write_tx(session, |tx| {
            // 建立规则抽取与这代 IR 一致的测试状态。
            store::upsert_doc_state(
                tx,
                &store::DocState {
                    document_id: doc,
                    parse_generation: head,
                    extract_generation: 0,
                    ruleset_fp: &"0".repeat(64),
                    canon_v: 1,
                    engine_version: "1",
                    mentions: 0,
                    suppressed: 0,
                    dropped: 0,
                    truncated: false,
                    task_id: "test-score",
                },
            )
        });
        let candidates = |score| {
            [3, 4].map(|i| {
                let block_id = blocks[i].block_id.clone();
                let span = Span {
                    start: 0,
                    end: raw.len() as u32,
                };
                let kind = EntityType::Phone;
                CandidateMention {
                    description: None,
                    id: mention_id(&block_id, span, &[], kind),
                    block_id,
                    span,
                    parts: Vec::new(),
                    entity_type: kind,
                    raw: raw.into(),
                    normalized: None,
                    canon_v: None,
                    rule: "test.rule/phone".into(),
                    pack_version: "1.0.0".into(),
                    confidence: score,
                    attributes: Vec::new(),
                    example: false,
                    partial: false,
                    unbound: false,
                    parent: None,
                }
            })
        };
        let hints = [
            ColumnHint {
                header_id: blocks[1].block_id.clone(),
                label: "phone".into(),
            },
            ColumnHint {
                header_id: blocks[2].block_id.clone(),
                label: "record_number".into(),
            },
        ];
        let changes = std::sync::atomic::AtomicUsize::new(0);
        let on_commit = |_: &mut Tx<'_>, event: super::super::FactCommit<'_>| {
            assert_eq!(event.producer, super::super::FactProducer::ModelHeader);
            assert_eq!(event.coverage, super::super::FactCoverage::MissingRuleInput);
            assert_eq!((event.document, event.generation), (doc, head));
            changes.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        };
        let refresh = || {
            write_tx(session, |tx| {
                replace_source_mentions(
                    tx,
                    SourceReplacement {
                        document_id: doc,
                        parse_generation: head,
                        partition: ModelPartition::Header,
                        mentions: &[],
                        collect_terms: false,
                        column_hints: &hints,
                    },
                    Some(&on_commit),
                )
            })
        };
        let check = |expected: [f64; 2]| {
            let actual = session
                .db
                .read(|view| {
                    let [first, second] = candidates(0.0);
                    Ok([
                        store::mention_by_id(view, &first.id)?
                            .expect("左列")
                            .confidence,
                        store::mention_by_id(view, &second.id)?
                            .expect("右列")
                            .confidence,
                    ])
                })
                .expect("读回置信度");
            assert!(
                actual
                    .into_iter()
                    .zip(expected)
                    .all(|(a, b)| (a - b).abs() < 1e-6)
            );
        };
        write_tx(session, |tx| {
            store::write_mentions(tx, doc, &candidates(0.95))
        });
        assert!(refresh());
        check([1.0, 0.75]);
        assert!(refresh());
        check([1.0, 0.75]);
        assert_eq!(changes.load(std::sync::atomic::Ordering::SeqCst), 1);
        write_tx(session, |tx| {
            store::write_mentions(tx, doc, &candidates(0.6))
        });
        check([0.7, 0.4]);
        write_tx(session, |tx| {
            revoke_model_column(tx, doc, &hints[0].header_id, Some(&on_commit))
        });
        check([0.6, 0.4]);
        assert_eq!(changes.load(std::sync::atomic::Ordering::SeqCst), 2);
        // 已被规则撤下的行也要清除列调整，否则之后复活时会复活旧列评分。
        write_tx(session, |tx| store::write_mentions(tx, doc, &[]));
        write_tx(session, |tx| {
            revoke_model_column(tx, doc, &hints[1].header_id, None)
        });
        write_tx(session, |tx| {
            store::write_mentions(tx, doc, &candidates(0.5))
        });
        check([0.5, 0.5]);
    }
}
