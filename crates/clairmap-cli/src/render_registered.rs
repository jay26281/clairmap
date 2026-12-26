//! 人工处理过的实体因重新解析、重抽失效的说明：留着没做的，和已经失效的。

use std::fmt::Write;

use clairmap_contracts::registered::{
    HoldReason, ImpactKind, LostDecision, RecoveryAction, RegisteredHold, RegisteredImpact,
    RegisteredLoss, RegisteredNext,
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

/// `doc reparse --list-registered` 什么都没列出来。没做成的（正在解析）写有任务状态，不算。
pub(super) fn nothing_affected(data: &Value) -> bool {
    of(data).is_none()
        && data.get("op_id").and_then(Value::as_str) == Some("")
        && data.pointer("/read_as/registered") == Some(&Value::Bool(false))
        && data.pointer("/read_as/state").is_none_or(Value::is_null)
}

/// 文本里每份至多列几个、至多列几份。
const SHOWN: usize = 50;

/// 只有留着没做的那一部分。
pub(super) fn only_held(data: &Value) -> bool {
    of(data).is_some_and(|loss| loss.held.is_some() && loss.total == 0)
        && data.get("op_id").and_then(Value::as_str) == Some("")
}

pub(super) fn text(loss: &RegisteredLoss) -> String {
    let mut out = String::new();
    done(&mut out, loss);
    if let Some(held) = &loss.held {
        hold(&mut out, held, loss.project.as_deref());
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

/// 重新解析过的资料上，人工处理过、做完都还在的。
fn kept(out: &mut String, loss: &RegisteredLoss) {
    if loss.kept > 0 {
        let rest = if loss.total > 0 { "其余的" } else { "的" };
        let _ = writeln!(out, "名单上{rest} {} 个都还在", loss.kept);
    }
}

fn lost_label(what: LostDecision) -> &'static str {
    match what {
        LostDecision::State => "确认或驳回",
        LostDecision::Merge => "合并",
        LostDecision::AliasAdded => "加上的别名",
        LostDecision::AliasRemoved => "撤掉的别名（可能又出现了）",
        LostDecision::Selection => "选定的候选",
        _ => "其他决定",
    }
}

fn done(out: &mut String, loss: &RegisteredLoss) {
    kept(out, loss);
    for selection in &loss.selections {
        let project = project_option(loss.project.as_deref());
        let _ = writeln!(
            out,
            "“{}”选定的候选不管用了（资料 {document}）。要的话重新选：clairmap mention list --doc {document}{project}，再 clairmap entity select-mention <提及 ID>{project}",
            safe_display(selection.text.as_deref().unwrap_or(&selection.mention_id)),
            document = safe_display(&selection.document_id),
        );
    }
    if loss.total == 0 {
        return;
    }
    let project = project_option(loss.project.as_deref());
    let groups = [
        (
            ImpactKind::Retired,
            "人工处理过的实体，这次整个失效了的（以前的确认、合并、别名不会跟到重新登记的实体上）：",
        ),
        (
            ImpactKind::Partial,
            "人工处理过的实体，还在、但少了登记或决定的：",
        ),
    ];
    for (kind, title) in groups {
        let mut rows = loss.entities.iter().filter(|e| e.impact == kind).peekable();
        if rows.peek().is_none() {
            continue;
        }
        let _ = writeln!(out, "{title}");
        for impact in rows {
            let lost: Vec<_> = impact.lost.iter().map(|what| lost_label(*what)).collect();
            let lost = if lost.is_empty() {
                String::new()
            } else {
                format!("；没了的决定：{}，要的话重做", lost.join("、"))
            };
            let _ = writeln!(out, "  {}{lost}", person(impact));
            for next in &impact.next {
                step(out, next, "    ", loss.project.as_deref());
            }
            if kind == ImpactKind::Partial
                && impact
                    .next
                    .iter()
                    .any(|n| matches!(n.action, RecoveryAction::Register | RecoveryAction::Find))
            {
                let _ = writeln!(
                    out,
                    "    登记之后并回来：clairmap entity merge {} <新登记的实体 ID>{project}",
                    safe_display(&impact.entity_id)
                );
            }
        }
    }
    if loss.omitted > 0 {
        let _ = writeln!(
            out,
            "  一共 {} 个，上面列了 {} 个，另有 {} 个没有列出：clairmap entity list --include-retired{project}",
            loss.total,
            loss.entities.len(),
            loss.omitted
        );
    }
}

/// 接回一处登记的说明与能照抄的命令；`entity show` 也用。
pub(super) fn step(out: &mut String, next: &RegisteredNext, indent: &str, project: Option<&str>) {
    let project = project_option(project);
    let document = next
        .document_id
        .as_deref()
        .map(safe_display)
        .unwrap_or_default();
    let _ = match (next.action, &next.mention_id) {
        (RecoveryAction::Reextract, _) => writeln!(
            out,
            "{indent}内容没改过，重抽就能连同以前的决定找回：clairmap extract run --doc {document}{project}"
        ),
        (RecoveryAction::Register, Some(mention)) => writeln!(
            out,
            "{indent}{}重新登记：clairmap entity create {}{project}",
            if next.moved {
                "这一处换了编号，按同样的文字找到了现在的（登记前请核对），"
            } else {
                ""
            },
            safe_display(mention)
        ),
        (RecoveryAction::Unrecognized, _) => writeln!(
            out,
            "{indent}那处的字还在，只是现在没有认出来（规则、词典或模型的结果变了）。恢复原来的规则、词典或模型再重抽，它会自己回来，以前的决定也还在：clairmap extract run --doc {document}{project}"
        ),
        (RecoveryAction::EnableOcr, _) => writeln!(
            out,
            "{indent}字是文字识别读出来的，资料 {document} 这次没有做识别。先打开并补做，再到清单里找到它登记：\n\
             {indent}  clairmap config set ocr.enabled true\n\
             {indent}  clairmap parse run --ocr-pending{project}\n\
             {indent}  clairmap mention list --doc {document}{project}"
        ),
        (RecoveryAction::Automatic, _) => {
            writeln!(out, "{indent}资料里再次认出时会自己回来，以前的决定也还在")
        }
        (RecoveryAction::SourceRemoved, _) => {
            writeln!(out, "{indent}原来的资料已经不在项目里")
        }
        _ => writeln!(
            out,
            "{indent}对不上现在是哪一处。到清单里找到它，再用 clairmap entity create <提及 ID>{project} 登记：clairmap mention list --doc {document}{project}\n\
             {indent}  由模型认出的名字，要等模型重新分析完才会出现在清单里"
        ),
    };
}

/// 要照抄的命令里的 ` --project <ID>`。
fn project_option(project: Option<&str>) -> String {
    project.map_or_else(String::new, |id| format!(" --project {}", safe_display(id)))
}

fn hold(out: &mut String, held: &RegisteredHold, project: Option<&str>) {
    let project = project_option(project);
    let many = held.documents > 1;
    if many {
        let _ = writeln!(
            out,
            "留着没有重新解析的资料 {} 份，上面一共有 {} 个人工处理过的实体。",
            held.documents, held.entities
        );
    }
    let mut unread = false;
    for item in held.items.iter().take(SHOWN) {
        let name = item
            .name
            .as_deref()
            .map_or_else(String::new, |name| format!("{} ", safe_display(name)));
        let (returns, asked): (Vec<_>, Vec<_>) = item.entities.iter().partition(|e| e.returns);
        let read_as = item
            .read_as
            .map(|value| format!(" --read-as {}", value.as_str()))
            .unwrap_or_default();
        let all = format!(
            "clairmap doc reparse {}{read_as} --list-registered --json{project}",
            safe_display(&item.document_id)
        );
        let _ = writeln!(
            out,
            "资料 {name}{} 上有 {} 处人工决定牵到的实体或文字：",
            safe_display(&item.document_id),
            item.entities.len() as u64 + item.omitted + item.selections.len() as u64
        );
        if !asked.is_empty() {
            out.push_str(
                "  重新解析后，有的会自动认回来，有的要重新登记；做完会写明谁没了、怎么找回：\n",
            );
        }
        for impact in asked.iter().take(SHOWN) {
            unread |= impact.needs_ocr;
            let mut notes = String::new();
            if impact.dormant {
                notes.push_str("；现在因为停用了规则等没显示，重新解析后就找不回来了。想留着，先恢复规则、重抽，再重新解析");
            }
            if impact.needs_model {
                notes.push_str("；要等模型重跑完才认得出来");
            }
            if impact.needs_ocr {
                notes.push_str(
                    "；有字是文字识别读出来的，识别现在关着或没有模型，重新解析后就没有这处字了",
                );
            }
            let _ = writeln!(out, "    {}{notes}", person(impact));
        }
        let more = (asked.len() - asked.len().min(SHOWN)) as u64 + item.omitted;
        if more > 0 {
            let _ = writeln!(out, "    另有 {more} 个没有列出，看全部：{all}");
        }
        for selection in item.selections.iter().take(SHOWN) {
            let _ = writeln!(
                out,
                "    “{}”选定过候选，没有对应的实体；换了读法、位置变了就不管用了，做完会写明",
                safe_display(selection.text.as_deref().unwrap_or(&selection.mention_id))
            );
        }
        if item.selections.len() > SHOWN {
            let more = item.selections.len() - SHOWN;
            let _ = writeln!(out, "    另有 {more} 处选定过候选的文字，看全部：{all}");
        }
        if !returns.is_empty() {
            let also = if asked.is_empty() { "" } else { "另有 " };
            let _ = writeln!(
                out,
                "  {also}{} 个多半不受影响（确认或驳回过的 IP、账号等会自动接上）；看是哪几个：{all}",
                returns.len()
            );
        }
        if let Some(code) = &item.confirmation {
            let _ = writeln!(
                out,
                "  仍要重新解析这一份：clairmap doc reparse {}{read_as} --registered-confirmation {}{project}",
                safe_display(&item.document_id),
                safe_display(code),
            );
        }
    }
    let more = held.documents - held.items.len().min(SHOWN) as u64;
    if more > 0 {
        let given = held.items.len();
        let _ = if held.omitted > 0 {
            writeln!(
                out,
                "另有 {more} 份资料没有列出：同一条命令加 --json 能看到前 {given} 份"
            )
        } else {
            writeln!(
                out,
                "另有 {more} 份资料没有列出：同一条命令加 --json 能看到全部"
            )
        };
    }
    if held.reason == HoldReason::OcrUnavailable {
        let _ = writeln!(
            out,
            "没有可用的文字识别模型：做了也认不出字，登记会白白失效，所以不给确认。先装好模型（clairmap doctor 写明怎么装），再运行 clairmap parse run --ocr-pending{project}"
        );
        return;
    }
    if unread {
        out.push_str("先让文字识别能用再做，字才会在：关着就运行 clairmap config set ocr.enabled true，没有模型就按 clairmap doctor 写的装好。\n");
    }
}

/// 批量补做时，整批一起确认的命令。只有一份时用那一份自己的命令。
pub(super) fn whole_batch(loss: &RegisteredLoss) -> Option<String> {
    let held = loss.held.as_ref().filter(|held| held.documents > 1)?;
    let code = held.confirmation.as_deref()?;
    let (count, rest) = match held.confirmation_documents {
        Some(count) => (count, "；其余的逐份确认"),
        None => (held.documents, ""),
    };
    Some(format!(
        "等着补做文字识别的 {count} 份全部照做{rest}：clairmap parse run --ocr-pending --invalidate-registered --registered-confirmation {}{}\n",
        safe_display(code),
        project_option(loss.project.as_deref())
    ))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    const ENTITY: &str = "ent_00000000000000000000000000000001";
    const DOC: &str = "doc_00000000000000000000000000000002";
    const PROJECT: &str = "01a00000-0000-7000-8000-000000000001";
    const MENTION: &str = "men_00000000000000000000000000000003";

    // REQ: EXT-010
    #[test]
    fn ext_010_loss_text_separates_retired_partial_and_held() {
        let row = |impact: &str, next: serde_json::Value| json!({"entity_id":ENTITY,"name":"林知\u{202e}遥","state":"confirmed","impact":impact,"documents":[DOC],"next":next});
        let mut kept = row(
            "partial",
            json!([{"action":"register","document_id":DOC,"mention_id":MENTION,"moved":true}]),
        );
        kept["lost"] = json!(["merge", "alias_removed"]);
        let loss = serde_json::from_value(json!({
            "total":53,
            "omitted":51,
            "entities":[
                row("retired", json!([{"action":"register","document_id":DOC,"mention_id":MENTION}])),
                kept,
            ],
            "project":PROJECT,
            "held":{"reason":"registered_entities","documents":2,"entities":1,"retired":1,"confirmation":"0123456789abcdef",
                "items":[{"document_id":DOC,"name":"值班表.csv","confirmation":"fedcba9876543210","entities":[row("possible", json!([])),{"entity_id":ENTITY,"state":"confirmed","impact":"possible","documents":[DOC],"returns":true}]}]}
        }))
        .unwrap();
        let text = super::text(&loss);
        assert!(!text.contains('\u{202e}'), "{text}");
        for part in [
            "整个失效了的",
            "还在、但少了登记或决定的",
            &format!("clairmap entity create {MENTION} --project {PROJECT}"),
            "换了编号",
            "有的会自动认回来，有的要重新登记；做完会写明谁没了、怎么找回：\n    林知",
            "没了的决定：合并、撤掉的别名",
            "另有 1 个多半不受影响（确认或驳回过的 IP、账号等会自动接上）",
            &format!(
                "一共 53 个，上面列了 2 个，另有 51 个没有列出：clairmap entity list --include-retired --project {PROJECT}"
            ),
            &format!("clairmap entity merge {ENTITY} <新登记的实体 ID> --project {PROJECT}"),
            &format!(
                "clairmap doc reparse {DOC} --registered-confirmation fedcba9876543210 --project {PROJECT}"
            ),
        ] {
            assert!(text.contains(part), "缺 {part}：{text}");
        }
        assert!(super::whole_batch(&loss).unwrap().contains(&format!(
            "--registered-confirmation 0123456789abcdef --project {PROJECT}"
        )));
    }
    // REQ: EXT-010
    #[test]
    fn ext_010_long_lists_give_the_count_and_a_command_for_the_rest() {
        let entities: Vec<_> = (0..51)
            .map(|n| json!({"entity_id":format!("ent_{n:032x}"),"state":"confirmed","impact":"possible","documents":[DOC],"dormant":n == 0}))
            .collect();
        let items: Vec<_> = (0..51)
            .map(|n| json!({"document_id":format!("doc_{n:032x}"),"read_as":"auto","confirmation":"fedcba9876543210","entities":if n == 0 { entities.clone() } else { Vec::new() }}))
            .collect();
        let loss = serde_json::from_value(json!({"total":0,"kept":3,"project":PROJECT,
            "held":{"reason":"registered_entities","documents":51,"entities":51,"items":items}}))
        .unwrap();
        let text = super::text(&loss);
        for part in [
            "名单上的 3 个都还在",
            "资料 51 份，上面一共有 51 个人工处理过的实体",
            "重新解析后就找不回来了",
            &format!(
                "另有 1 个没有列出，看全部：clairmap doc reparse doc_{:032x} --read-as auto --list-registered --json --project {PROJECT}",
                0
            ),
            "另有 1 份资料没有列出：同一条命令加 --json 能看到全部",
        ] {
            assert!(text.contains(part), "缺 {part}：{text}");
        }
        assert_eq!(text.matches("ent_").count(), 50, "{text}");
    }

    // REQ: EXT-010, PRS-009
    #[test]
    fn ext_010_commands_are_only_given_when_they_would_work() {
        let held = |hold: serde_json::Value, item: serde_json::Value| {
            let mut item = item;
            item["document_id"] = json!(DOC);
            item["entities"] = json!([]);
            let mut hold = hold;
            hold["documents"] = json!(2);
            hold["entities"] = json!(2);
            hold["items"] = json!([item]);
            serde_json::from_value(json!({"total":0,"project":PROJECT,"held":hold})).unwrap()
        };
        // 重试失败的：只能逐份做，不给补做识别的整批命令。
        let retry = held(
            json!({"reason":"registered_entities"}),
            json!({"confirmation":"fedcba9876543210"}),
        );
        assert!(super::text(&retry).contains("--registered-confirmation fedcba9876543210"));
        assert!(super::whole_batch(&retry).is_none());
        // 混有别的：整批命令写明只管几份。
        let mixed = held(
            json!({"reason":"registered_entities","confirmation":"0123456789abcdef","confirmation_documents":1}),
            json!({}),
        );
        let whole = super::whole_batch(&mixed).unwrap();
        assert!(whole.contains("1 份全部照做；其余的逐份确认"), "{whole}");
        // 没有模型：一条确认命令都不给，写明先做什么。
        let blocked = held(json!({"reason":"ocr_unavailable"}), json!({}));
        let text = super::text(&blocked);
        assert!(!text.contains("--registered-confirmation"), "{text}");
        assert!(text.contains("clairmap doctor"), "{text}");
        assert!(super::whole_batch(&blocked).is_none());
    }
}
