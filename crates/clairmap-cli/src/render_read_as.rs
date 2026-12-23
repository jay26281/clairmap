//! 读法（D201）的文本输出：导入与批次的汇总和逐条、`doc reparse`、`doc show`。
//!
//! 命令由核心给出，这里只做转义；资料路径不可信，一律经 `safe_display`。

use clairmap_contracts::ingest::ReadAs;
use clairmap_contracts::read_as::{
    DocReadAs, ItemReadAs, OverLimit, ParseRunReadAs, ReadAsSummary, TableContent, no_command,
    outcome, reason,
};
use clairmap_core::text::safe_display;

const TABLE_BY_FILE_NAME: &str = "最早是以 .csv 或 .tsv 导入的，照旧按那个格式读";
const FIRST_COLUMN_ONLY: &str = "只有第一列有内容，口令、私钥可能认不出";

/// 图谱放不下的后果与拆表的办法。只有以前发布过的才会连累别的资料，第一次就放不下的不会。
fn over_limit(limit: OverLimit) -> String {
    let mut out = if limit.certain {
        "图谱放不下这份表：它的风险不会更新".to_string()
    } else {
        "图谱可能放不下这份表：那样它的风险不会更新".to_string()
    };
    if limit.holds_others {
        out.push_str("，写着同一口令的别的资料也会停住，直到改回来");
    }
    if let Some(split) = limit.split {
        out.push_str(&format!("；{}", split.message()));
    }
    out
}

fn read_as_label(value: ReadAs) -> &'static str {
    match value {
        ReadAs::Table => "按表格读",
        ReadAs::Auto => "撤回指定",
    }
}

fn state_label(state: &str) -> String {
    match state {
        "queued" => "排队中".to_string(),
        "running" => "正在解析".to_string(),
        "done" => "已完成".to_string(),
        "failed" => "解析失败".to_string(),
        "unsupported" => "暂不支持".to_string(),
        "blocked" => "等待口令".to_string(),
        "held" => "已暂缓".to_string(),
        other => safe_display(other),
    }
}

/// 为什么没有给命令。
fn no_command_label(why: &str) -> &'static str {
    match why {
        no_command::HIDDEN => "路径没有显示，给不出可以照抄的命令",
        no_command::NOT_ELIGIBLE => {
            "库里那份没有 .txt 或无扩展名的来源，不能逐份指定；把文件改成 .txt 再带 --read-as table 导入"
        }
        _ => "路径或过滤条件里有不能照抄的字符，给不出准确的命令",
    }
}

/// 导入与批次报告里的汇总。
pub(crate) fn summary(summary: &ReadAsSummary, batch: &str) -> String {
    let project = safe_display(&summary.project);
    let mut out = String::new();
    let mut line = |text: String| {
        out.push_str("  ");
        out.push_str(&text);
        out.push('\n');
    };
    if let Some(requested) = summary.requested {
        let accepted = summary.registered
            + summary.unchanged
            + summary.conflicts
            + summary.registered_entities;
        if accepted == 0 {
            line("一份都不适用，选项没有起作用（只对 .txt 与无扩展名的文件有效）".to_string());
        } else {
            if requested == ReadAs::Table && summary.parsed_as_table > 0 {
                line(format!("按表格读了 {} 份", summary.parsed_as_table));
            }
            if summary.registered > 0 {
                line(format!("已登记 {} 份", summary.registered));
            }
            if summary.unchanged > 0 {
                line(format!("没有变化 {} 份", summary.unchanged));
            }
            if summary.inapplicable > 0 {
                line(format!("不适用 {} 份", summary.inapplicable));
            }
        }
        if summary.pending > 0 {
            line(format!(
                "还没读完 {} 份，之后用 clairmap batch show {batch} --project {project} 查看结果",
                summary.pending
            ));
        }
        if summary.failed > 0 {
            line(format!("解析失败或不支持 {} 份", summary.failed));
        }
        if summary.previous_failed > 0 {
            line(format!(
                "没有变化的里面有 {} 份上一代解析失败，需要重试的见逐条命令",
                summary.previous_failed
            ));
        }
        if summary.replaced > 0 {
            line(format!("后来又改了读法 {} 份", summary.replaced));
        }
        if summary.conflicts > 0 {
            line(format!(
                "{} 份正在解析，选择没有记下；等当前解析结束后再执行逐条给出的命令",
                summary.conflicts
            ));
        }
        if summary.registered_entities > 0 {
            line(format!(
                "{} 份上面有人工登记的实体，改读法会让它们失效，读法没有改；名单与确认见逐条给出的命令",
                summary.registered_entities
            ));
        }
        if summary.first_column_only > 0 {
            line(format!(
                "{} 份{FIRST_COLUMN_ONLY}；要改回文本见逐条命令",
                summary.first_column_only
            ));
        }
        let holding = if summary.over_limit_holding > 0 {
            format!(
                "；其中 {} 份会让写着同一口令的别的资料也停住",
                summary.over_limit_holding
            )
        } else {
            String::new()
        };
        match (summary.over_limit, summary.over_limit_possible) {
            (0, 0) => {}
            (0, possible) => line(format!(
                "{possible} 份图谱可能放不下，那样它们的风险不会更新{holding}；算出来以后见 clairmap pipeline status，改回文本或拆开见逐条说明"
            )),
            (certain, 0) => line(format!(
                "{certain} 份图谱放不下，它们的风险不会更新{holding}；改回文本或拆开见逐条说明"
            )),
            (certain, possible) => line(format!(
                "{certain} 份图谱放不下，它们的风险不会更新；另有 {possible} 份可能放不下{holding}；改回文本或拆开见逐条说明"
            )),
        }
        if summary.archive_txt_not_inherited > 0 {
            line(format!(
                "压缩包里的 .txt 有 {} 条没有继承这次的指定，可逐份运行 clairmap doc reparse <文档ID> --read-as table --project {project}",
                summary.archive_txt_not_inherited
            ));
        }
        if summary.archives_pending > 0 {
            line(format!(
                "还有 {} 个压缩包没有展开完，上面只算了已登记的成员",
                summary.archives_pending
            ));
        }
    }
    if summary.registered > 0 {
        if let Some(command) = &summary.undo_command {
            line(format!("要整批改回：{}", safe_display(command)));
        } else if let Some(why) = &summary.undo_unavailable {
            line(format!(
                "要整批改回：{}；可逐份运行 clairmap doc reparse <文档ID> --read-as auto --project {project}",
                no_command_label(why)
            ));
        }
    }
    if summary.existing_other_reading > 0 {
        line(format!(
            "{} 份内容早已在库里，仍按原来的读法读",
            summary.existing_other_reading
        ));
    }
    if out.is_empty() {
        return out;
    }
    let title = summary
        .requested
        .map(|requested| format!("读法（{}）：\n", read_as_label(requested)))
        .unwrap_or_else(|| "读法：\n".to_string());
    title + &out
}

/// 一个条目下面的一行说明与命令；没有要说的（正常登记并读完、没有变化）为空。
pub(crate) fn item(receipt: &ItemReadAs) -> String {
    let state = receipt.state.as_deref();
    let note = match (receipt.outcome.as_str(), receipt.reason.as_deref()) {
        (outcome::CONFLICT, _) => {
            "正在解析，读法的选择没有记下；等当前解析结束后再执行".to_string()
        }
        (_, Some(reason::REGISTERED_ENTITIES)) => match receipt.over_limit {
            Some(limit) => format!(
                "上面有人工登记的实体，读法没有改；改了以后{}。先看名单再确认",
                over_limit(limit)
            ),
            None => "上面有人工登记的实体，读法没有改；先看名单再确认".to_string(),
        },
        (_, Some(reason::REPLACED)) => "后来又改了读法，现在不是这次指定的".to_string(),
        (_, Some(reason::NOT_TABLE)) => "按表格交给了解析，实际识别成别的格式".to_string(),
        (_, Some(reason::TABLE_BY_FILE_NAME)) => TABLE_BY_FILE_NAME.to_string(),
        (_, Some(reason::READ_AS_TEXT)) => match receipt.over_limit {
            Some(limit) => format!(
                "内容早已在库里，仍按文本读；{}。仍要改按表格读",
                over_limit(limit)
            ),
            None => "内容早已在库里，仍按文本读".to_string(),
        },
        (outcome::INAPPLICABLE, _) => "读法选项对这个文件不起作用".to_string(),
        _ if receipt.over_limit.is_some() => {
            let first = if receipt.table_content == Some(TableContent::FirstColumnOnly) {
                format!("{FIRST_COLUMN_ONLY}；")
            } else {
                String::new()
            };
            let limit = receipt.over_limit.map(over_limit).unwrap_or_default();
            format!("{first}{limit}；要改回文本")
        }
        (outcome::UNCHANGED, _) if state == Some("failed") => {
            "读法没有变化，上一代解析失败；要重试".to_string()
        }
        (outcome::REGISTERED, _) => match (receipt.table_content, state) {
            (Some(TableContent::FirstColumnOnly), _) if receipt.partial => {
                format!("已解析的部分里{FIRST_COLUMN_ONLY}；要改回文本")
            }
            (Some(TableContent::FirstColumnOnly), _) => {
                format!("{FIRST_COLUMN_ONLY}；要改回文本")
            }
            (_, Some("done") | None) => return String::new(),
            (_, Some(state)) => format!(
                "读法已登记，{}{}",
                state_label(state),
                receipt
                    .generation
                    .map(|generation| format!("（第 {generation} 代）"))
                    .unwrap_or_default()
            ),
        },
        _ => return String::new(),
    };
    match (&receipt.command, &receipt.command_unavailable) {
        (Some(command), _) => format!("    {note}：{}\n", safe_display(command)),
        (None, Some(why)) => format!("    {note}（{}）\n", no_command_label(why)),
        (None, None) => format!("    {note}\n"),
    }
}

/// `doc reparse` 的回执。没有明写读法、也没有要提醒的就不多说。
pub(crate) fn run(receipt: &ParseRunReadAs) -> String {
    let document = safe_display(&receipt.document_id);
    let project = safe_display(&receipt.project);
    let mut out = String::new();
    if !receipt.registered {
        return out;
    }
    if let Some(requested) = receipt.requested {
        let label = read_as_label(requested);
        let state = receipt.state.as_deref().unwrap_or_default();
        out.push_str(&match receipt.reason.as_deref() {
            Some(reason::REPLACED) => format!("读法（{label}）已登记，后来又改了\n"),
            Some(reason::NOT_TABLE) => format!(
                "已按表格交给解析，实际识别为 {}\n",
                safe_display(receipt.detected.as_deref().unwrap_or("unknown"))
            ),
            Some(reason::TABLE_BY_FILE_NAME) => {
                format!("读法（{label}）已记下，没有起作用：{TABLE_BY_FILE_NAME}\n")
            }
            _ if receipt.applied && requested == ReadAs::Table => "已按表格读\n".to_string(),
            _ if receipt.applied => "已改回原来的读法\n".to_string(),
            _ => format!(
                "读法（{label}）已记下，{}；用 clairmap doc show {document} --project {project} 查看当前状态\n",
                state_label(state)
            ),
        });
    }
    out.push_str(&content_hint(
        receipt.table_content,
        receipt.partial,
        &document,
        &project,
    ));
    out.push_str(&limit_hint(receipt.over_limit, &document, &project));
    out
}

/// `doc show` 的读法一节；不能指定也从没指定过的资料没有。
pub(crate) fn detail(detail: &DocReadAs, document: &str) -> String {
    let document = safe_display(document);
    let mut out = String::new();
    if detail.applied {
        out.push_str("读法：按用户指定读成表格\n");
    } else if detail.reason.as_deref() == Some(reason::TABLE_BY_FILE_NAME) {
        out.push_str(&format!(
            "读法：已指定按表格读，没有起作用：{TABLE_BY_FILE_NAME}\n"
        ));
    } else if detail.choice == Some(ReadAs::Table) && detail.waiting.is_none() {
        out.push_str("读法：已指定按表格读，当前结果不是表格\n");
    }
    if let Some(waiting) = &detail.waiting {
        let wanted = if detail.choice == Some(ReadAs::Table) {
            "已指定按表格读"
        } else {
            "已撤回指定"
        };
        let now = match (detail.generation, detail.applied) {
            (None, _) => "还没有解析结果",
            (Some(_), true) => "现在的结果仍是表格",
            (Some(_), false) => "现在的结果仍按原来的读法",
        };
        out.push_str(&format!(
            "读法：{wanted}，还没有生效（{}）；{now}\n",
            state_label(waiting)
        ));
    }
    out.push_str(&content_hint(
        detail.table_content,
        detail.partial,
        &document,
        &safe_display(&detail.project),
    ));
    out.push_str(&limit_hint(
        detail.over_limit,
        &document,
        &safe_display(&detail.project),
    ));
    out
}

fn limit_hint(limit: Option<OverLimit>, document: &str, project: &str) -> String {
    limit.map_or_else(String::new, |limit| {
        format!(
            "提示：{}；要改回文本：clairmap doc reparse {document} --read-as auto --project {project}\n",
            over_limit(limit)
        )
    })
}

fn content_hint(
    content: Option<TableContent>,
    partial: bool,
    document: &str,
    project: &str,
) -> String {
    if content != Some(TableContent::FirstColumnOnly) {
        return String::new();
    }
    let scope = if partial { "已解析的部分里" } else { "" };
    format!(
        "提示：{scope}{FIRST_COLUMN_ONLY}；要改回文本：clairmap doc reparse {document} --read-as auto --project {project}\n"
    )
}
