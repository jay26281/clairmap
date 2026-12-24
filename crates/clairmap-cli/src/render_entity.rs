//! `entity` 命令组的文本呈现。资料字段按明文给出（D156），进终端前安全转义。

use std::fmt::Write;

use clairmap_contracts::entity::{
    EntityAliasValue, EntityDecisionOperation, EntityDecisionResult, EntityDecisionWarning,
    EntityIdentityKind, EntityList, EntitySelection, EntitySelectionState, EntityShow, EntityStats,
    EntitySummary, GraphEvidence, ProjectionReason, ProjectionState, ProjectionStatus,
    SelectionInactiveReason,
};
use clairmap_contracts::ontology::{Source, Status};
use clairmap_core::text::safe_display;
use serde_json::Value;

pub(super) const RENDERERS: &[(&str, super::Renderer)] = &[
    ("entity.list", render_list),
    ("entity.stats", render_stats),
    ("entity.show", render_show),
    ("entity.create", render_decision),
    ("entity.merge", render_decision),
    ("entity.split", render_decision),
    ("entity.cannot-link", render_decision),
    ("entity.confirm", render_decision),
    ("entity.reject", render_decision),
    ("entity.alias-add", render_decision),
    ("entity.alias-remove", render_decision),
    ("entity.select-mention", render_decision),
    ("entity.selection", render_selection),
];

fn render_decision(data: &Value) -> Option<String> {
    let result: EntityDecisionResult = serde_json::from_value(data.clone()).ok()?;
    let operation = match result.operation {
        EntityDecisionOperation::CreateSoft => "登记软实体",
        EntityDecisionOperation::Merge => "合并实体",
        EntityDecisionOperation::Split => "拆分实体",
        EntityDecisionOperation::CannotLink => "记录不得自动合并",
        EntityDecisionOperation::Confirm => "确认实体",
        EntityDecisionOperation::Reject => "驳回实体",
        EntityDecisionOperation::AliasAdd => "添加别名",
        EntityDecisionOperation::AliasRemove => "停用别名",
        EntityDecisionOperation::SelectCandidate => "锁定提及解释",
        EntityDecisionOperation::ClearCandidateSelection => "清除提及选择",
    };
    let mut out = format!(
        "已{operation}；操作 ID：{}\n",
        safe_display(&result.operation_id)
    );
    write_ids(&mut out, "基础实体 ID", &result.basis_entity_ids);
    write_ids(&mut out, "规范实体 ID", &result.canonical_entity_ids);
    if let Some(alias_id) = result.alias_id {
        let _ = writeln!(out, "别名 ID：{}", safe_display(&alias_id));
    }
    if let Some(mention_id) = result.mention_id {
        let _ = writeln!(out, "提及 ID：{}", safe_display(&mention_id));
    }
    if let Some(state) = result.selection_state {
        let _ = writeln!(out, "选择状态：{}", selection_state_label(state));
    }
    for warning in result.warnings {
        let message = match warning {
            EntityDecisionWarning::CannotLink => "已有不得自动合并的决定；本次人工合并仍已生效。",
        };
        let _ = writeln!(out, "注意：{message}");
    }
    Some(out)
}

fn write_ids(out: &mut String, label: &str, ids: &[String]) {
    if !ids.is_empty() {
        let _ = writeln!(
            out,
            "{label}：{}",
            ids.iter()
                .map(|id| safe_display(id))
                .collect::<Vec<_>>()
                .join("、")
        );
    }
}

fn render_selection(data: &Value) -> Option<String> {
    let result: EntitySelection = serde_json::from_value(data.clone()).ok()?;
    let mut out = format!(
        "提及 {}；选择状态：{}\n",
        safe_display(&result.mention_id),
        selection_state_label(result.state)
    );
    if result.inactive_reason == Some(SelectionInactiveReason::ReadAsChanged) {
        out.push_str("读法已变更，原位置选择已失效；请对当前的提及重新选择\n");
    }
    if let Some(entity_type) = result.selected_type {
        let _ = writeln!(out, "选择的类型：{}", entity_type.name_zh());
    }
    if let Some(mention_id) = result.selected_mention_id {
        let _ = writeln!(out, "选择的提及 ID：{}", safe_display(&mention_id));
    }
    if let Some(operation_id) = result.operation_id {
        let _ = writeln!(out, "选择操作 ID：{}", safe_display(&operation_id));
    }
    Some(out)
}

fn selection_state_label(state: EntitySelectionState) -> &'static str {
    match state {
        EntitySelectionState::Automatic => "自动仲裁",
        EntitySelectionState::Selected => "已锁定",
        EntitySelectionState::Pending => "保留锁定，等待解释重现",
    }
}

fn render_stats(data: &Value) -> Option<String> {
    let result: EntityStats = serde_json::from_value(data.clone()).ok()?;
    let mut out = projection_header(result.projection);
    let _ = writeln!(out, "本页核实 {} 个活跃规范实体。", result.page_count);
    if !result.by_category.is_empty() {
        out.push_str("按大类：\n");
        for group in &result.by_category {
            let _ = writeln!(out, "  {}：{}", group.category.name_zh(), group.count);
        }
    }
    if !result.by_type.is_empty() {
        out.push_str("按类型：\n");
        for group in &result.by_type {
            let _ = writeln!(out, "  {}：{}", group.entity_type.name_zh(), group.count);
        }
    }
    if result.next_cursor.is_some() {
        out.push_str("全项目计数须从首页沿游标逐页求和。\n");
    }
    if result.projection.state != ProjectionState::Current {
        out.push_str("投影未完成或读取已让出，本页不代表全项目计数。\n");
    }
    write_cursor(&mut out, result.next_cursor.as_deref());
    Some(out)
}

/// 出处太多、没核完而先没给出的实体。
pub(super) fn write_skipped(out: &mut String, ids: &[String]) {
    for id in ids {
        let _ = writeln!(
            out,
            "实体 {0} 的出处太多，这次没核完，先没给出；可用 clairmap entity show {0} 单独看。",
            safe_display(id)
        );
    }
}

fn render_list(data: &Value) -> Option<String> {
    let result: EntityList = serde_json::from_value(data.clone()).ok()?;
    let mut out = projection_header(result.projection);
    let _ = writeln!(out, "本页列出 {} 个实体：", result.items.len());
    if let Some((document, descendants_only)) =
        result.document_count.zip(result.descendants_only_count)
    {
        let _ = writeln!(
            out,
            "本件有证据 {document} 个，仅在子件有证据 {descendants_only} 个。"
        );
    }
    for entity in &result.items {
        entity_summary(
            &mut out,
            entity,
            retirement(entity, result.projection.state),
        );
    }
    write_skipped(&mut out, &result.skipped_entity_ids);
    write_cursor(&mut out, result.next_cursor.as_deref());
    Some(out)
}

fn render_show(data: &Value) -> Option<String> {
    let result: EntityShow = serde_json::from_value(data.clone()).ok()?;
    let mut out = projection_header(result.projection);
    let mut retirement = retirement(&result.entity, result.projection.state);
    if retirement == Retirement::Settled && result.evidence.iter().any(|item| !item.retired) {
        retirement = Retirement::Unchecked;
    }
    entity_summary(&mut out, &result.entity, retirement);
    if retirement == Retirement::Settled {
        recovery_hint(&mut out, &result);
    }
    if let Some(requested_id) = &result.requested_id {
        let _ = writeln!(out, "  请求的实体 ID：{}", safe_display(requested_id));
    }
    write_evidence(&mut out, &result.evidence);
    if !result.aliases.is_empty() {
        out.push_str("别名：\n");
        for alias in &result.aliases {
            let _ = write!(
                out,
                "  {} 基础实体 {}（{}）{}：",
                safe_display(&alias.id),
                safe_display(&alias.basis_entity_id),
                source_label(alias.source),
                retired_label(alias.retired),
            );
            match &alias.value {
                EntityAliasValue::Name {
                    label,
                    mention_id,
                    provenance_id,
                } => {
                    let _ = write!(
                        out,
                        "{}；提及 {}",
                        safe_display(label),
                        safe_display(mention_id),
                    );
                    if let Some(provenance_id) = provenance_id {
                        let _ = write!(out, "；出处 {}", safe_display(provenance_id));
                    }
                }
                EntityAliasValue::LegacyId { legacy_id } => {
                    let _ = write!(out, "旧实体 ID {}", safe_display(legacy_id));
                }
            }
            out.push('\n');
        }
    }
    if !result.members.is_empty() {
        out.push_str("基础成员：\n");
        for member in &result.members {
            let _ = writeln!(
                out,
                "  {} {}（{}）{}",
                safe_display(&member.id),
                member.entity_type.name_zh(),
                identity_text(member.identity_kind, member.canon_v),
                retired_label(member.retired),
            );
            if let Some(label) = &member.label {
                let _ = writeln!(out, "    标签：{}", safe_display(label));
            }
            if let Some(normalized) = &member.normalized {
                let _ = writeln!(out, "    规范值：{}", safe_display(normalized));
            }
        }
    }
    write_cursor(&mut out, result.next_cursor.as_deref());
    Some(out)
}

/// 核心把“有一条证据变动、图谱还没追平”也标成退役。只有图谱最新、确实没有活证据才说退役。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Retirement {
    Active,
    Unchecked,
    Settled,
}

fn retirement(entity: &EntitySummary, state: ProjectionState) -> Retirement {
    match (entity.retired, state) {
        (false, _) => Retirement::Active,
        (true, ProjectionState::Current) => Retirement::Settled,
        (true, _) => Retirement::Unchecked,
    }
}

/// 人工登记与人工拆出的实体没有别的来源可重建；提及还在时，重抽那一份资料会重新核对证据。
/// 模型的提及不随重抽复活，撤销过的列要重新分析表头。
/// 证据不可用表示资料已换过解析结果，提及是另一批，重抽认不回来。
fn recovery_hint(out: &mut String, shown: &EntityShow) {
    let registered = shown.entity.identity_kind == EntityIdentityKind::ManualSoft;
    if !registered && shown.entity.identity_kind != EntityIdentityKind::ManualPartition {
        return;
    }
    let mut documents = std::collections::BTreeMap::<_, bool>::new();
    for item in &shown.evidence {
        *documents.entry(item.document_id.as_str()).or_default() |= !item.unavailable;
    }
    let of = |same_parse: bool| {
        documents
            .iter()
            .filter(move |(_, same)| **same == same_parse)
            .map(|(document, _)| safe_display(document))
    };
    if of(true).next().is_some() {
        out.push_str(
            "  内容没改过、提及还在的，重抽下面的资料可以找回；抽取被截断的，重抽可能没用：\n",
        );
        for document in of(true) {
            let _ = writeln!(out, "    clairmap extract run --doc {document}");
        }
        let from_model: std::collections::BTreeSet<_> = shown
            .evidence
            .iter()
            .filter(|item| item.source == Source::Model && !item.unavailable)
            .map(|item| item.document_id.as_str())
            .collect();
        if !from_model.is_empty() {
            out.push_str("  因撤销列造成的（重抽后仍是退役），要重新分析表头：\n");
        }
        for document in from_model {
            let _ = writeln!(
                out,
                "    clairmap llm run --document {} --task header_map",
                safe_display(document)
            );
        }
    }
    for document in of(false) {
        let _ = writeln!(
            out,
            "  资料 {document} 已重新解析，由此造成的退役用 extract run 恢复不了{}。",
            if registered {
                "，目前也不能重新登记"
            } else {
                ""
            },
        );
    }
}

fn entity_summary(out: &mut String, entity: &EntitySummary, retirement: Retirement) {
    let _ = writeln!(
        out,
        "实体 {} {}（{}）{}：{}",
        safe_display(&entity.id),
        entity.entity_type.name_zh(),
        identity_text(entity.identity_kind, entity.canon_v),
        retired_label(retirement == Retirement::Settled),
        safe_display(&entity.label),
    );
    let label = state_label(entity.state);
    let state = match retirement {
        Retirement::Active => label.to_string(),
        Retirement::Unchecked => format!("图谱待更新，证据待核对（人工状态：{label}）"),
        Retirement::Settled => format!("已退役，没有有效证据（人工状态：{label}）"),
    };
    write_meta(
        out,
        &state,
        &entity.sources,
        entity.confidence,
        entity.evidence_count,
        entity.evidence_count_incomplete,
    );
    if let Some(degree) = entity.degree {
        let _ = writeln!(out, "  相连关系：{degree} 条");
    } else if entity.degree_incomplete {
        out.push_str("  相连关系：太多，没数完\n");
    }
    if let Some(normalized) = &entity.normalized {
        let _ = writeln!(out, "  规范值：{}", safe_display(normalized));
    }
    if let Some(related) = &entity.related {
        for (label, count, examples) in [
            ("关联主机", related.host_count, &related.hosts),
            ("关联账号", related.account_count, &related.accounts),
        ] {
            if related.counts_incomplete {
                let _ = writeln!(out, "  {label}：太多，没数完（至少 {count} 个）");
            } else {
                let _ = writeln!(out, "  {label} {count} 个");
            }
            for example in examples {
                let _ = writeln!(
                    out,
                    "    {} {}",
                    safe_display(&example.id),
                    safe_display(&example.label)
                );
            }
        }
    }
}

fn identity_text(kind: EntityIdentityKind, canon_v: Option<u32>) -> String {
    let label = match kind {
        EntityIdentityKind::Deterministic => "确定性身份",
        EntityIdentityKind::AnchoredSoft => "锚定软实体",
        EntityIdentityKind::ManualSoft => "人工软实体",
        EntityIdentityKind::ManualPartition => "人工拆分身份",
        EntityIdentityKind::RecordScoped => "记录范围身份",
    };
    match canon_v {
        Some(version) => format!("{label}，规范化版本 {version}"),
        None => label.to_string(),
    }
}

// `entity` 和 `relation` 共用的图谱字段，保持相同的终端呈现。
pub(crate) fn projection_header(projection: ProjectionStatus) -> String {
    let state = match projection.state {
        ProjectionState::Current => "最新",
        ProjectionState::BackfillRequired => "待回填；运行 clairmap extract run --all 更新图谱",
        ProjectionState::Pending => "待更新",
        ProjectionState::Failed => "处理未完成，有失败项",
    };
    let mut out = format!("图谱投影：{state}");
    if let Some(reason) = projection.reason {
        let reason = match reason {
            ProjectionReason::Queued => "已排队",
            ProjectionReason::StaleInput => "输入已变更",
            ProjectionReason::PartialParse => "解析不完整",
            ProjectionReason::TruncatedExtraction => "抽取结果已截断",
            ProjectionReason::BudgetExceeded => "已达预算",
            ProjectionReason::Busy => "正忙",
            ProjectionReason::Interrupted => "已中断",
            ProjectionReason::Failed => "处理失败",
        };
        let _ = write!(out, "；原因：{reason}");
    }
    if let Some(pending) = projection.pending {
        let _ = write!(out, "；待处理 {pending}");
    }
    if let Some(failed) = projection.failed {
        let _ = write!(out, "；失败 {failed}");
        out.push_str("\n查看失败：clairmap pipeline failures --segment graph");
        out.push_str("\n登记可重试项：clairmap pipeline retry --segment graph --all");
    }
    out.push('\n');
    out
}

pub(super) fn retired_label(retired: bool) -> &'static str {
    if retired { "（已退役）" } else { "" }
}

fn source_label(source: Source) -> &'static str {
    match source {
        Source::Rule => "规则",
        Source::Plugin => "插件",
        Source::Model => "模型",
        Source::Human => "人工",
    }
}

fn state_label(state: Status) -> &'static str {
    match state {
        Status::Candidate => "候选",
        Status::Confirmed => "已确认",
        Status::Rejected => "已驳回",
    }
}

pub(super) fn write_summary_meta(
    out: &mut String,
    state: Status,
    sources: &[Source],
    confidence: f32,
    evidence_count: u64,
    incomplete: bool,
) {
    write_meta(
        out,
        state_label(state),
        sources,
        confidence,
        evidence_count,
        incomplete,
    );
}

fn write_meta(
    out: &mut String,
    state: &str,
    sources: &[Source],
    confidence: f32,
    evidence_count: u64,
    incomplete: bool,
) {
    let sources = if sources.is_empty() {
        "—".to_string()
    } else {
        sources
            .iter()
            .copied()
            .map(source_label)
            .collect::<Vec<_>>()
            .join("、")
    };
    let _ = writeln!(
        out,
        "  状态：{state}；来源：{sources}；置信度 {}；证据 {evidence_count} 条{}",
        super::extract::score_text(confidence),
        if incomplete {
            "（登记的数，太多，没逐条核完）"
        } else {
            ""
        },
    );
}

pub(super) fn write_evidence(out: &mut String, evidence: &[GraphEvidence]) {
    if evidence.is_empty() {
        return;
    }
    out.push_str("证据：\n");
    for item in evidence {
        if let Some(base) = &item.base_relation_id {
            let _ = write!(out, "  基础边 {}；", safe_display(base));
        }
        let _ = write!(
            out,
            "  提及 {}；文档 {}；用途 {}（{}）{}{}",
            safe_display(&item.mention_id),
            safe_display(&item.document_id),
            safe_display(&item.role),
            source_label(item.source),
            retired_label(item.retired),
            if item.unavailable {
                "（不可核对）"
            } else {
                ""
            },
        );
        let _ = write!(
            out,
            "；证据代次 {}，载荷修订 {}/{}",
            item.evidence_generation, item.payload_revision.wall_ms, item.payload_revision.counter,
        );
        if let Some(client) = &item.payload_revision_by {
            let _ = write!(out, "（客户端 {}）", safe_display(client));
        }
        out.push('\n');
        if let Some(block_id) = &item.block_id {
            let _ = write!(out, "    块 {}", safe_display(block_id));
            if let Some(span) = item.span {
                let _ = write!(out, " 字节 {}..{}", span.start, span.end);
            }
            out.push('\n');
        }
        for part in &item.parts {
            let _ = writeln!(
                out,
                "    附加块 {} 字节 {}..{}",
                safe_display(&part.block_id),
                part.span.start,
                part.span.end,
            );
        }
        if let Some(observed_ms) = item.observed_ms {
            let _ = writeln!(out, "    观测时间：{observed_ms}（Unix 毫秒）");
        }
        if let Some(hlc) = item.ingest_hlc {
            let _ = writeln!(out, "    入库 HLC：{}/{}", hlc.wall_ms, hlc.counter);
        }
    }
}

pub(super) fn write_cursor(out: &mut String, cursor: Option<&str>) {
    if let Some(cursor) = cursor {
        let _ = writeln!(
            out,
            "下一页：保持其它查询参数不变，使用 --cursor {}",
            safe_display(cursor),
        );
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::render::text;

    #[test]
    fn ers_005_entity_decision_and_selection_render_only_safe_fields() {
        let merge = text(
            "entity.merge",
            &json!({
                "operation_id": "operation\x1b",
                "operation": "merge",
                "basis_entity_ids": ["ent_a", "ent_b"],
                "canonical_entity_ids": ["ent_a"],
                "warnings": ["cannot_link"]
            }),
        );
        assert!(merge.contains(r"操作 ID：operation\x1B"));
        assert!(merge.contains("基础实体 ID：ent_a、ent_b"));
        assert!(merge.contains("规范实体 ID：ent_a\n"));
        assert!(merge.contains("本次人工合并仍已生效"));
        assert!(!merge.contains('\x1b'));

        let selection = text(
            "entity.selection",
            &json!({
                "mention_id": "men_old",
                "state": "pending",
                "selected_type": "ip",
                "selected_mention_id": "men_selected",
                "operation_id": "operation"
            }),
        );
        assert!(selection.contains("提及 men_old；选择状态：保留锁定，等待解释重现"));
        assert!(selection.contains("选择的类型："));
        assert!(selection.contains("选择的提及 ID：men_selected"));
        assert!(selection.contains("选择操作 ID：operation"));
    }

    #[test]
    fn ers_005_retired_entity_says_so_and_names_the_recovery_command() {
        // 每条证据：资料、是否退役、是否已换过解析结果。
        let show_from = |source: &str,
                         kind: &str,
                         retired: bool,
                         state: &str,
                         evidence: &[(&str, bool, bool)]| {
            let evidence: Vec<_> = evidence
                .iter()
                .map(|(document, retired, unavailable)| {
                    json!({
                        "mention_id": "men_1",
                        "document_id": document,
                        "parts": [],
                        "role": "direct",
                        "source": source,
                        "evidence_generation": 1,
                        "payload_revision": {"wall_ms": 100, "counter": 3},
                        "retired": retired,
                        "unavailable": unavailable,
                    })
                })
                .collect();
            text(
                "entity.show",
                &json!({
                    "entity": {
                        "id": "ent_1",
                        "type": "person",
                        "identity_kind": kind,
                        "label": "林知遥",
                        "state": "confirmed",
                        "sources": ["model", "human"],
                        "confidence": 1.0,
                        "evidence_count": evidence.len(),
                        "retired": retired,
                    },
                    "evidence": evidence,
                    "aliases": [],
                    "members": [],
                    "projection": {"state": state},
                }),
            )
        };
        let show = |kind: &str, retired: bool, state: &str, evidence: &[(&str, bool, bool)]| {
            show_from("model", kind, retired, state, evidence)
        };
        let command = "clairmap extract run --doc doc_1";
        let header = "clairmap llm run --document doc_1 --task header_map";
        let settled = "状态：已退役，没有有效证据（人工状态：已确认）";
        let gone = [("doc_1", true, false)];
        for kind in ["manual_soft", "manual_partition"] {
            let out = show(kind, true, "current", &gone);
            assert!(out.contains(settled) && out.contains(command));
            assert!(out.contains("抽取被截断的，重抽可能没用"));
            assert!(!out.contains("重新解析"));
            // 表头带出的提及，重抽找不回撤销过的列。
            assert!(out.contains("因撤销列造成的（重抽后仍是退役），要重新分析表头"));
            assert!(out.contains(header));
        }
        let by_rule = show_from("rule", "manual_soft", true, "current", &gone);
        assert!(by_rule.contains(command) && !by_rule.contains("表头"));
        let live = show("manual_soft", false, "current", &[("doc_1", false, false)]);
        assert!(live.contains("状态：已确认；"));
        assert!(!live.contains("退役") && !live.contains(command) && !live.contains(header));
        // 自动身份随抽取重建，不给找回命令。
        assert!(!show("deterministic", true, "current", &gone).contains(command));

        // 重新解析造成的退役，命令恢复不了，不给命令。
        let reparsed = show("manual_soft", true, "current", &[("doc_1", true, true)]);
        assert!(
            reparsed.contains(settled) && !reparsed.contains(command) && !reparsed.contains(header)
        );
        assert!(reparsed.contains(
            "资料 doc_1 已重新解析，由此造成的退役用 extract run 恢复不了，目前也不能重新登记。"
        ));
        let mixed = show(
            "manual_soft",
            true,
            "current",
            &[("doc_1", true, false), ("doc_2", true, true)],
        );
        assert!(mixed.contains(command) && mixed.contains("资料 doc_2 已重新解析"));
        assert!(mixed.contains(header));
        assert!(!mixed.contains("--doc doc_2") && !mixed.contains("--document doc_2"));

        // 图谱没追平，或另有活证据：不说没有证据，也不给命令。
        let unchecked = "状态：图谱待更新，证据待核对（人工状态：已确认）";
        for state in ["pending", "backfill_required", "failed"] {
            let out = show("manual_soft", true, state, &gone);
            assert!(out.contains(unchecked) && !out.contains(command), "{state}");
        }
        let other = [("doc_1", true, false), ("doc_2", false, false)];
        let out = show("manual_soft", true, "current", &other);
        assert!(out.contains(unchecked) && !out.contains(command));
    }

    #[test]
    fn sec_012_log_004_entity_rendering_preserves_plain_values_with_safe_escaping() {
        let entity = json!({
            "id": "ent_1",
            "type": "credential",
            "identity_kind": "deterministic",
            "canon_v": 1,
            "label": "示例口令\x1b[2J",
            "normalized": "规范口令\u{202e}",
            "state": "confirmed",
            "sources": ["rule", "human"],
            "confidence": 0.9,
            "evidence_count": 1,
            "retired": false,
        });
        let list = text(
            "entity.list",
            &json!({"items": [entity.clone()], "projection": {"state": "current"}}),
        );
        let show = text(
            "entity.show",
            &json!({
                "entity": entity,
                "requested_id": "ent_2",
                "evidence": [{
                    "mention_id": "men_1",
                    "document_id": "doc_1",
                    "block_id": "blk_1",
                    "span": {"start": 4, "end": 9},
                    "parts": [{"block_id": "blk_2", "span": {"start": 0, "end": 3}}],
                    "role": "label",
                    "source": "rule",
                    "evidence_generation": 2,
                    "payload_revision": {"wall_ms": 100, "counter": 3},
                    "retired": false,
                    "unavailable": false,
                }],
                "aliases": [
                    {
                        "id": "alias_1",
                        "basis_entity_id": "ent_1",
                        "source": "human",
                        "value": {
                            "kind": "name",
                            "label": "原名\r\n\u{200b}",
                            "mention_id": "men_1",
                            "provenance_id": "prv_1",
                        },
                        "retired": false,
                    },
                    {
                        "id": "alias_2",
                        "basis_entity_id": "ent_1",
                        "source": "human",
                        "value": {"kind": "legacy_id", "legacy_id": "ent_2"},
                        "retired": true,
                    },
                ],
                "members": [{
                    "id": "ent_3",
                    "type": "credential",
                    "identity_kind": "deterministic",
                    "canon_v": 1,
                    "label": "成员值\t",
                    "normalized": "成员规范口令",
                    "retired": false,
                }],
                "next_cursor": "entity-page-2\x1b",
                "projection": {"state": "current"},
            }),
        );
        for out in [&list, &show] {
            assert!(out.contains(r"示例口令\x1B[2J"));
            assert!(out.contains(r"规范口令\u{202E}"));
            assert!(!out.contains(['\x1b', '\u{202e}', '\r', '\u{200b}', '\t']));
        }
        for expected in [
            "请求的实体 ID：ent_2",
            "提及 men_1；文档 doc_1",
            "块 blk_1 字节 4..9",
            "附加块 blk_2 字节 0..3",
            r"原名\x0D\x0A\u{200B}；提及 men_1；出处 prv_1",
            "（已退役）：旧实体 ID ent_2",
            "基础成员：\n  ent_3",
            r"成员值\x09",
            "成员规范口令",
            r"--cursor entity-page-2\x1B",
        ] {
            assert!(show.contains(expected), "缺少 {expected}");
        }
    }
}
