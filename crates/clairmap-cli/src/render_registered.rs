//! 人工登记的实体因重新解析、重抽失效的说明：留着没做的，和已经失效的。

use std::fmt::Write;

use clairmap_contracts::registered::{
    ImpactKind, RecoveryAction, RegisteredHold, RegisteredImpact, RegisteredLoss, RegisteredNext,
};
use clairmap_core::text::safe_display;
use serde_json::Value;

/// 结果数据里的 `registered_loss`：命令自己的，或接续流水线的那一份。
pub(super) fn of(data: &Value) -> Option<RegisteredLoss> {
    [
        data.get("registered_loss"),
        data.pointer("/pipeline/registered_loss"),
        data.pointer("/parse/registered_loss"),
    ]
    .into_iter()
    .flatten()
    .find_map(|value| serde_json::from_value(value.clone()).ok())
}

/// 结果里写明的项目 ID；没有写的命令沿用当前项目。
pub(super) fn project(data: &Value) -> Option<&str> {
    data.pointer("/read_as/project").and_then(Value::as_str)
}

/// 只有留着没做的那一部分。
pub(super) fn only_held(data: &Value) -> bool {
    of(data).is_some_and(|loss| loss.held.is_some() && loss.total == 0)
        && data.get("op_id").and_then(Value::as_str) == Some("")
}

/// `project` 是结果里写明的项目；有就带进要照抄的命令。
pub(super) fn text(loss: &RegisteredLoss, project: Option<&str>) -> String {
    let mut out = String::new();
    done(&mut out, loss);
    if let Some(held) = &loss.held {
        hold(&mut out, held, project);
    }
    out
}

fn person(impact: &RegisteredImpact) -> String {
    let name = impact
        .name
        .as_deref()
        .map_or_else(String::new, |name| format!("{} ", safe_display(name)));
    format!(
        "{name}{}（{}）",
        safe_display(&impact.entity_id),
        super::entity::state_label(impact.state)
    )
}

fn done(out: &mut String, loss: &RegisteredLoss) {
    if loss.total == 0 {
        return;
    }
    let groups = [
        (
            ImpactKind::Retired,
            "人工登记的实体，这次整个失效了的（以前的确认、合并、别名不会跟到重新登记的实体上）：",
        ),
        (
            ImpactKind::Partial,
            "人工登记的实体，还在、但少了下面资料的证据的：",
        ),
    ];
    for (kind, title) in groups {
        let mut rows = loss.entities.iter().filter(|e| e.impact == kind).peekable();
        if rows.peek().is_none() {
            continue;
        }
        let _ = writeln!(out, "{title}");
        for impact in rows {
            let _ = writeln!(out, "  {}", person(impact));
            for next in &impact.next {
                step(out, next, "    ");
            }
            if kind == ImpactKind::Partial
                && impact
                    .next
                    .iter()
                    .any(|n| matches!(n.action, RecoveryAction::Register | RecoveryAction::Find))
            {
                let _ = writeln!(
                    out,
                    "    登记之后并回来：clairmap entity merge {} <新登记的实体 ID>",
                    safe_display(&impact.entity_id)
                );
            }
        }
    }
    if loss.omitted > 0 {
        let _ = writeln!(
            out,
            "  另有 {} 个没有列出：clairmap entity list --include-retired",
            loss.omitted
        );
    }
}

/// 接回一处登记的说明与能照抄的命令；`entity show` 也用。
pub(super) fn step(out: &mut String, next: &RegisteredNext, indent: &str) {
    let document = next
        .document_id
        .as_deref()
        .map(safe_display)
        .unwrap_or_default();
    let _ = match (next.action, &next.mention_id) {
        (RecoveryAction::Reextract, _) => writeln!(
            out,
            "{indent}内容没改过，重抽就能连同以前的决定找回：clairmap extract run --doc {document}"
        ),
        (RecoveryAction::Register, Some(mention)) => writeln!(
            out,
            "{indent}{}重新登记：clairmap entity create {}",
            if next.moved {
                "这一处换了编号，按同样的文字找到了现在的（登记前请核对），"
            } else {
                ""
            },
            safe_display(mention)
        ),
        (RecoveryAction::Unrecognized, _) => writeln!(
            out,
            "{indent}那处的字还在，只是现在没有认出来（规则、词典或模型的结果变了）。恢复原来的规则、词典或模型再重抽，它会自己回来，以前的决定也还在：clairmap extract run --doc {document}"
        ),
        (RecoveryAction::EnableOcr, _) => writeln!(
            out,
            "{indent}字是文字识别读出来的，资料 {document} 这次没有做识别。先打开并补做，再到清单里找到它登记：\n\
             {indent}  clairmap config set ocr.enabled true\n\
             {indent}  clairmap parse run --ocr-pending\n\
             {indent}  clairmap mention list --doc {document}"
        ),
        (RecoveryAction::Automatic, _) => {
            writeln!(out, "{indent}资料里再次认出时会自己回来，以前的决定也还在")
        }
        (RecoveryAction::SourceRemoved, _) => {
            writeln!(out, "{indent}原来的资料已经不在项目里")
        }
        _ => writeln!(
            out,
            "{indent}对不上现在是哪一处。到清单里找到它，再用 clairmap entity create <提及 ID> 登记：clairmap mention list --doc {document}\n\
             {indent}  由模型认出的名字，要等模型重新分析完才会出现在清单里"
        ),
    };
}

fn hold(out: &mut String, held: &RegisteredHold, project: Option<&str>) {
    if held.documents > 1 {
        let _ = writeln!(
            out,
            "留着没有重新解析的资料 {} 份，一共会影响 {} 个人工登记的实体：",
            held.documents, held.entities
        );
    }
    let mut unread = false;
    for item in &held.items {
        let name = item
            .name
            .as_deref()
            .map_or_else(String::new, |name| format!("{} ", safe_display(name)));
        let _ = writeln!(
            out,
            "资料 {name}{} 上有 {} 个人工登记的实体，重新解析后：",
            safe_display(&item.document_id),
            item.entities.len() as u64 + item.omitted
        );
        for impact in &item.entities {
            unread |= impact.needs_ocr;
            let _ = writeln!(
                out,
                "  {}：{}{}",
                person(impact),
                match impact.impact {
                    ImpactKind::Retired => "整个失效",
                    ImpactKind::Partial => "还在，但少掉这份资料的证据",
                },
                if impact.needs_ocr {
                    "；这处字是文字识别读出来的，识别现在关着，重新解析后就没有这处字了"
                } else {
                    ""
                }
            );
        }
        if item.omitted > 0 {
            let _ = writeln!(out, "  另有 {} 个没有列出", item.omitted);
        }
        let _ = writeln!(
            out,
            "  仍要重新解析这一份：clairmap doc reparse {}{} --invalidate-registered{}",
            safe_display(&item.document_id),
            item.read_as
                .map(|value| format!(" --read-as {}", value.as_str()))
                .unwrap_or_default(),
            project
                .map(|id| format!(" --project {}", safe_display(id)))
                .unwrap_or_default()
        );
    }
    if held.omitted > 0 {
        let _ = writeln!(out, "  另有 {} 份资料没有列出", held.omitted);
    }
    out.push_str(
        "失效的确认、合并、别名不会跟到重新登记的实体上；做完会逐个给出重新登记的命令，还在的那些登记后再合并回来。\n",
    );
    if unread {
        out.push_str("先打开文字识别再做，字才会在：clairmap config set ocr.enabled true\n");
    }
}

/// 批量补做时，整批一起确认的命令。
pub(super) fn whole_batch(held: &RegisteredHold) -> Option<String> {
    let code = held.confirmation.as_deref()?;
    Some(format!(
        "这 {} 份全部照做（{} 个实体受影响）：clairmap parse run --ocr-pending --invalidate-registered --registered-confirmation {}\n",
        held.documents,
        held.entities,
        safe_display(code)
    ))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    const ENTITY: &str = "ent_00000000000000000000000000000001";
    const DOC: &str = "doc_00000000000000000000000000000002";
    const MENTION: &str = "men_00000000000000000000000000000003";

    // REQ: EXT-010
    #[test]
    fn ext_010_loss_text_separates_retired_partial_and_held() {
        let row = |impact: &str, next: serde_json::Value| json!({"entity_id":ENTITY,"name":"林知\u{202e}遥","state":"confirmed","impact":impact,"documents":[DOC],"next":next});
        let loss = serde_json::from_value(json!({
            "total":2,
            "entities":[
                row("retired", json!([{"action":"register","document_id":DOC,"mention_id":MENTION}])),
                row("partial", json!([{"action":"register","document_id":DOC,"mention_id":MENTION,"moved":true}])),
            ],
            "held":{"reason":"registered_entities","documents":1,"entities":1,"confirmation":"0123456789abcdef",
                "items":[{"document_id":DOC,"name":"值班表.csv","entities":[row("retired", json!([]))]}]}
        }))
        .unwrap();
        let text = super::text(&loss, None);
        assert!(!text.contains('\u{202e}'), "{text}");
        for part in [
            "整个失效了的",
            "还在、但少了下面资料的证据的",
            &format!("clairmap entity create {MENTION}"),
            "换了编号",
            &format!("clairmap entity merge {ENTITY}"),
            &format!("clairmap doc reparse {DOC} --invalidate-registered"),
        ] {
            assert!(text.contains(part), "缺 {part}：{text}");
        }
        assert!(
            super::whole_batch(loss.held.as_ref().unwrap())
                .unwrap()
                .contains("--registered-confirmation 0123456789abcdef")
        );
    }
}
