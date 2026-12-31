//! `doc show` 与 `doc list` 的解析部分渲染（PRV-001、PRV-002、LOG-005；ADR-0035 D55 第 5、6 点）。
//!
//! - 解析摘要：状态、解析器与版本、识别出的格式与编码、是否与扩展名不符、质量标记、块数；`unsupported` 写成
//!   “识别为 X，当前版本还不能解析”；
//! - 处理链（LOG-005）：导入条目的完成时间，各代次各次尝试的种类、解析器、结果、原因、耗时、沙箱等级；
//! - 内容页（PRV-001）：有页、工作表、幻灯片、成员时按它们分组；每块前面是定位（`L12-18`、`B3:C4`）；表格画成网格
//!   （按单元格的 `row` / `column` 排，表格块自己的行列数为 0 时以单元格为准；过宽的单元格截断并标省略号，宽度按显示宽度算，
//!   中文占两列）；`key_value` 写成 `键 = 值`；标题、代码、列表项、隐藏内容、`origin = strings` 的块各有标注；
//! - 安全渲染（PRV-002）：块文本、键、工作表名、成员名、识别出的格式名等来自资料的字符串一律经
//!   `clairmap_core::text::safe_display_content` / `safe_display` 转义，终端控制序列、零宽字符、双向控制字符显示成可见的代号；
//!   不解释任何标记。`--json` 不经过这里，输出原文。
//!
//! 只做排版，不增删信息。遮挡模式（SEC-012）：内容块目前没有“敏感值”的标注来源（抽取在切片 8），这里不做遮挡。

use std::collections::BTreeMap;
use std::fmt::Write;

use clairmap_contracts::classify::{CategoryReceipt, KeptGroup, category_name};
use clairmap_contracts::entity::ProjectionState;
use clairmap_contracts::extract_cmd::DocExtraction;
use clairmap_contracts::ingest::{DeleteResult, DocGcResult};
use clairmap_contracts::ir::{BlockKind, HiddenReason, OcrState, TextOrigin};
use clairmap_contracts::location::{DocLocate, LocateState, LocateWindow, SourceLocation};
use clairmap_contracts::parse_cmd::codes;
use clairmap_contracts::parse_cmd::{
    ChainAttempt, ChainStage, ContentBlock, ContentPage, DocDetailChain, DocDetailParse,
    FormatStats, LocatorText,
};
use clairmap_contracts::worker::{AttemptResult, WorkerKind};
use clairmap_core::text::{safe_display, safe_display_content};

/// `doc` 组的渲染表：切片 1–8 的命令登记在 `render.rs` 的旧表里（部分渲染函数在本文件），
/// 此后新增的命令登记在这里。
pub(super) const RENDERERS: &[(&str, super::Renderer)] = &[
    ("doc.locate", render_locate),
    ("doc.reparse-changed", super::reparse_changed::render),
    ("doc.facets", facets),
    ("doc.classify", |data| {
        let result: clairmap_contracts::classify::DocClassifyResult =
            serde_json::from_value(data.clone()).ok()?;
        if let Some(groups) = &result.preview {
            return Some(render_kept_preview(result.documents, groups));
        }
        Some(format!(
            "分类涉及 {} 份资料，类别变化 {}，敏感级别变化 {}，增加标签 {}，去除标签 {}。\n",
            result.documents,
            result.category_changed,
            result.sensitivity_changed,
            result.tags_added,
            result.tags_removed
        ))
    }),
    ("doc.delete", |data| {
        let result: DeleteResult = serde_json::from_value(data.clone()).ok()?;
        Some(render_deletion(result))
    }),
    ("doc.gc", |data| {
        let result: DocGcResult = serde_json::from_value(data.clone()).ok()?;
        let more = if result.more { "，还有候选" } else { "" };
        Some(format!(
            "核查 {} 项，可回收 {} 项{more}。
",
            result.scanned, result.reclaimable
        ))
    }),
];

fn kept_groups(groups: &[KeptGroup]) -> String {
    let parts: Vec<String> = groups
        .iter()
        .map(|group| {
            format!(
                "{} {} 份（{}）",
                safe_display(category_name(&group.category)),
                group.count,
                group.source.label()
            )
        })
        .collect();
    parts.join("，")
}

fn render_kept_preview(total: u64, groups: &[KeptGroup]) -> String {
    if total == 0 {
        return "这一批里没有这样的资料，什么都不用改。\n".to_string();
    }
    format!(
        "会改 {total} 份，它们现在是：{}。\n还没有改。确认就在同一条命令后面加 --apply。\n",
        kept_groups(groups)
    )
}

/// 导入与批次报告里的说明：没改的有几份、现在是什么、怎样改过去。
pub(super) fn category_receipt(receipt: &CategoryReceipt) -> String {
    let mut out = String::new();
    let requested = safe_display(category_name(&receipt.requested));
    if receipt.kept > 0 {
        out.push_str(&format!(
            "类别：{} 份已有人工类别，没有改成这次指定的“{requested}”。现在是：{}\n",
            receipt.kept,
            kept_groups(&receipt.groups)
        ));
        for document in &receipt.documents {
            let name = document.file_name.as_deref().unwrap_or("（没有文件名）");
            let member = if document.member {
                "，压缩包等容器里的"
            } else {
                ""
            };
            out.push_str(&format!(
                "    {}  {}  {}{member}\n",
                safe_display(&document.document_id),
                safe_display(name),
                safe_display(category_name(&document.category)),
            ));
        }
        let more = receipt.kept.saturating_sub(receipt.documents.len() as u64);
        if more > 0 {
            out.push_str(&format!("    另有 {more} 份没有列出\n"));
        }
        for command in &receipt.commands {
            out.push_str(&format!(
                "  要把{} {} 份也改过去（以执行时为准，之后才展开的子文件也算）：{}\n",
                command.source.label(),
                command.count,
                safe_display(&command.command)
            ));
        }
    }
    if receipt.not_registered > 0 {
        out.push_str(&format!(
            "类别：{} 份重复的资料只提醒、什么都没登记，这次指定的“{requested}”没有用在它们上面\n",
            receipt.not_registered
        ));
    }
    if receipt.members_unclassified > 0 {
        out.push_str(&format!(
            "类别：压缩包等容器里有 {} 份子文件没归过类；重复导入时不重新展开，没有按这次指定的“{requested}”归，要归请用 clairmap doc classify 逐份设置\n",
            receipt.members_unclassified
        ));
    }
    out
}

pub(super) fn render_deletion(result: DeleteResult) -> String {
    let id = result.note_id.or(result.document_id).unwrap_or_default();
    let mut text = format!("已处理 {}：注销 {} 个出处、{} 个笔记版本，删除 {} 份资料，保留 {} 份（含 {} 份有笔记引用），登记 {} 个回收待办。
",
        safe_display(&id), result.provenances, result.versions, result.deleted, result.retained,
        result.retained_for_note, result.gc_pending);
    if let Some(count) = result.model_dictionary_stopped.filter(|&count| count > 0) {
        text.push_str(&format!(
            "从这份资料收进模型词表的 {count} 条词条已停用。\n"
        ));
    }
    if !result.stranded.is_empty() {
        let names: Vec<_> = result
            .stranded
            .iter()
            .map(|entity| {
                let name = entity.name.as_deref().unwrap_or_default();
                format!(
                    "{}（{}）",
                    safe_display(name),
                    safe_display(&entity.entity_id)
                )
            })
            .collect();
        let more = if result.stranded_omitted > 0 {
            " 等"
        } else {
            ""
        };
        text.push_str(&format!(
            "有 {} 个人工处理过的实体，其余的证据都在等着重新解析的资料上，做完就整个失效：{}{more}。\n",
            result.stranded.len() as u64 + result.stranded_omitted,
            names.join("、")
        ));
    }
    if let Some(notice) = result
        .model_dictionary_notice
        .filter(|notice| notice.count > 0)
    {
        text.push_str(&format!("{}{}\n", notice.message, notice.fix));
    }
    text
}

#[cfg(test)]
#[path = "tests/dictionary_delete_render.rs"]
mod dictionary_delete_render;

/// 表格一个单元格最多的显示列数；超过的截断，末尾标 `…`。
const CELL_MAX_WIDTH: usize = 40;
/// 网格最多画的列数（单元格更多时只画前几列并说明）。
const GRID_MAX_COLUMNS: usize = 50;
/// 网格最多画的行数（从本页单元格最小的行号起；百万行 CSV 的一页单元格可能跨到很后面的行号，中间的空行不画）。
const GRID_MAX_ROWS: usize = 1000;
/// 内容块行的缩进；块的文本再缩进一级。资料里的文本永远带缩进，不会出现在行首。
const INDENT: &str = "  ";
const TEXT_INDENT: &str = "      ";

// ---------------------------------------------------------------------------------------------
// 枚举的序列化文本
// ---------------------------------------------------------------------------------------------

/// 枚举的序列化文本（`done`、`parse_error`、`text`），经转义；不是字符串形态（库被改过）时给 `?`。
/// 做成宏：`serde` 不是本 crate 的直接依赖，泛型函数写不出 `Serialize` 约束，只能在调用点让 `serde_json::to_value` 去证。
macro_rules! code {
    ($value:expr) => {
        code_text(serde_json::to_value(&$value).ok())
    };
}

fn code_text(value: Option<serde_json::Value>) -> String {
    value
        .and_then(|value| value.as_str().map(safe_display))
        .unwrap_or_else(|| "?".to_string())
}

/// 结果行状态（`current` / `superseded` / `unsupported`）的中文。
fn result_state_label(state: &str) -> String {
    match state {
        codes::result::CURRENT => "生效".to_string(),
        codes::result::SUPERSEDED => "已被新一代取代".to_string(),
        codes::result::UNSUPPORTED => "暂不支持".to_string(),
        other => safe_display(other),
    }
}

/// 任务状态（`queued` … `blocked`）的中文；`doc list` 的解析状态列（D55 第 6 点）也用它。
pub(crate) fn task_state_label(state: &str) -> String {
    match state {
        codes::task::QUEUED => "排队中".to_string(),
        codes::task::RUNNING => "进行中".to_string(),
        codes::task::DONE => "已完成".to_string(),
        codes::task::FAILED => "失败".to_string(),
        codes::task::UNSUPPORTED => "暂不支持".to_string(),
        codes::task::BLOCKED => "等待条件".to_string(),
        codes::task::HELD => "已暂缓".to_string(),
        other => safe_display(other),
    }
}

/// `doc list` 每行的解析状态（`pending` / `parsed` / …）的中文；没有任务（字段为空）时说明没入过队。
pub(crate) fn parse_status_label(status: Option<&str>) -> String {
    match status {
        Some(codes::doc_parse::PENDING) => "待解析".to_string(),
        Some(codes::doc_parse::PARSED) => "已解析".to_string(),
        Some(codes::doc_parse::FAILED) => "解析失败".to_string(),
        Some(codes::doc_parse::UNSUPPORTED) => "暂不支持".to_string(),
        Some(codes::doc_parse::BLOCKED) => "等待条件".to_string(),
        Some(codes::doc_parse::HELD) => "已暂缓".to_string(),
        Some(other) => safe_display(other),
        None => "未入队".to_string(),
    }
}

/// 隐藏原因的中文。
pub(super) fn hidden_label(reason: HiddenReason) -> &'static str {
    match reason {
        HiddenReason::Sheet => "隐藏的工作表",
        HiddenReason::VeryHiddenSheet => "深度隐藏的工作表",
        HiddenReason::Row => "隐藏行",
        HiddenReason::Column => "隐藏列",
        HiddenReason::Slide => "隐藏的幻灯片",
        HiddenReason::Text => "隐藏文字",
        HiddenReason::Other => "其他",
        HiddenReason::Revision => "修订中删除的文字",
    }
}

// ---------------------------------------------------------------------------------------------
// 解析摘要
// ---------------------------------------------------------------------------------------------

/// `doc show` 的解析摘要部分。
pub(crate) fn parse_summary(parse: &DocDetailParse) -> String {
    let mut out = String::new();
    let detected = safe_display(parse.detected.as_deref().unwrap_or("unknown"));
    let declared = parse
        .declared_extension
        .as_deref()
        .map(|ext| format!("声明扩展名 {}", safe_display(ext)));
    if parse.state == codes::result::UNSUPPORTED {
        out.push_str(&format!(
            "解析：识别为 {detected}，当前版本还不能解析（第 {} 代",
            parse.generation
        ));
        if let Some(declared) = declared {
            out.push_str(&format!("；{declared}"));
        }
        if parse.extension_mismatch {
            out.push_str("，与识别结果不符");
        }
        out.push_str("）\n");
    } else {
        out.push_str(&format!(
            "解析：第 {} 代，{}\n",
            parse.generation,
            result_state_label(&parse.state)
        ));
        let parser = match (&parse.parser_id, &parse.parser_version) {
            (Some(id), Some(version)) => {
                format!("解析器 {}@{}", safe_display(id), safe_display(version))
            }
            _ => "解析器 无".to_string(),
        };
        let mut facts = vec![parser, format!("识别为 {detected}")];
        if let Some(encoding) = &parse.encoding {
            facts.push(format!("编码 {}", code!(encoding)));
        }
        if let Some(declared) = declared {
            facts.push(declared.replace("声明扩展名", "扩展名"));
        }
        facts.push(format!("块 {}", parse.blocks));
        out.push_str(&format!("  {}\n", facts.join(" · ")));
        // 容器的成员（切片 5）：列出了多少、展开成子文件多少。
        if let Some(members) = &parse.members {
            out.push_str(&format!(
                "  成员：已列出 {}，已展开 {}\n",
                members.listed, members.published
            ));
        }
        // 按格式的统计（切片 7，ADR-0038 D89 第 1 点）。
        if let Some(line) = parse.stats.as_ref().and_then(stats_line) {
            out.push_str(&format!("  {line}\n"));
        }
        if let Some(notice) = &parse.markdown_tables {
            use clairmap_contracts::parse_cmd::MarkdownTableFallback;
            match notice.fallback {
                Some(MarkdownTableFallback::BlockLimit) => out.push_str(
                    "  表格读法：拆格会超过单份资料的块数上限，这份照文字读。可以另存成 CSV，分成几份导入。\n",
                ),
                Some(MarkdownTableFallback::ColumnLimit) => out.push_str(
                    "  表格读法：有超宽的表，这份照文字读。可以另存成 CSV，分成几份导入。\n",
                ),
                Some(MarkdownTableFallback::PlanningBudget) => out.push_str(
                    "  表格读法：超过结构化读取的预算，这份照文字读。可以另存成 CSV，分成几份导入。\n",
                ),
                Some(MarkdownTableFallback::TableHasLinks) => out.push_str(
                    "  表格读法：这份资料的表格里有链接，所以整份按文字读，表里的账号口令可能认不出来；要认得全，把链接去掉，或者另存成 csv、Excel 再导入。\n",
                ),
                Some(MarkdownTableFallback::TableNeedsTextContext) => out.push_str(
                    "  表格读法：这份资料的表格里有密钥或摘要，暂时整份按文字读，表里的账号口令可能认不出来；另存成 csv、Excel 再导入认得更全。\n",
                ),
                None => {}
            }
            if notice.skipped_line_count != 0 {
                let lines = notice
                    .skipped_lines
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join("、");
                out.push_str(&format!(
                    "  表格读法：{} 处照文字读，分隔行或数据行不合列数或分隔符要求（行号 {lines}）。\n",
                    notice.skipped_line_count
                ));
            }
        }
        if parse.extension_mismatch {
            out.push_str(&format!(
                "  扩展名与识别结果不符（{}；识别为 {detected}）\n",
                parse
                    .declared_extension
                    .as_deref()
                    .map(|ext| format!("声明 {}", safe_display(ext)))
                    .unwrap_or_else(|| "没有声明扩展名".to_string())
            ));
        }
        if !parse.quality.is_empty() {
            out.push_str(&format!(
                "  质量标记：{}\n",
                parse
                    .quality
                    .iter()
                    .map(|flag| code!(flag))
                    .collect::<Vec<_>>()
                    .join("、")
            ));
        }
        // 分卷压缩包（ADR-0036 D65 第 5 点）：清单只覆盖本卷，说清楚其余卷的去向。
        if parse
            .quality
            .contains(&clairmap_contracts::ir::QualityFlag::MultiVolume)
        {
            out.push_str("  分卷压缩包，只列出了本卷（其余卷不在库里，没有展开子文件）\n");
        }
        // OCR 被关闭时有图片没识别（ADR-0037 D77 第 2 点）：指出补做的命令。
        if parse
            .quality
            .contains(&clairmap_contracts::ir::QualityFlag::OcrSkipped)
        {
            out.push_str("  有图片因 OCR 被关闭没有识别文字；打开 OCR 后用 clairmap parse run --ocr-pending 补做\n");
        }
        if parse.omitted_blocks > 0 || parse.omitted_bytes > 0 {
            out.push_str(&format!(
                "  因限额略去 {} 块、{} 字节\n",
                parse.omitted_blocks, parse.omitted_bytes
            ));
        }
    }
    let task = match &parse.failure_reason {
        Some(reason) => format!(
            "任务 {}（{}）",
            task_state_label(&parse.task_state),
            code!(reason)
        ),
        None => format!("任务 {}", task_state_label(&parse.task_state)),
    };
    match &parse.task_id {
        Some(task_id) => out.push_str(&format!("  {task} {}\n", safe_display(task_id))),
        None => out.push_str(&format!("  {task}\n")),
    }
    out
}

/// 按格式的统计一行：只列出现的项；一项都没有时为 `None`。
fn stats_line(stats: &FormatStats) -> Option<String> {
    let mut facts = Vec::new();
    if let Some(pages) = stats.pages {
        facts.push(match stats.scanned_pages {
            Some(scanned) => format!("页 {pages}（扫描页 {scanned}）"),
            None => format!("页 {pages}"),
        });
    } else if let Some(scanned) = stats.scanned_pages {
        facts.push(format!("扫描页 {scanned}"));
    }
    let mut push = |label: &str, value: Option<u64>| {
        if let Some(value) = value {
            facts.push(format!("{label} {value}"));
        }
    };
    push("OCR 行", stats.ocr_lines);
    push("动作", stats.actions);
    push("附件", stats.attachments);
    push("段落", stats.paragraphs);
    push("表格", stats.tables);
    push("批注", stats.comments);
    push("修订插入", stats.revisions_inserted);
    push("修订删除", stats.revisions_deleted);
    push("隐藏文字", stats.hidden_text);
    push("幻灯片", stats.slides);
    push("隐藏幻灯片", stats.hidden_slides);
    push("备注", stats.notes);
    (!facts.is_empty()).then(|| format!("统计：{}", facts.join(" · ")))
}

// ---------------------------------------------------------------------------------------------
// 处理链（LOG-005）
// ---------------------------------------------------------------------------------------------

/// `doc show` 的处理链部分。
pub(crate) fn chain(chain: &DocDetailChain) -> String {
    let mut out = format!(
        "处理链：\n  导入完成 {}\n",
        safe_display(&chain.imported_at)
    );
    if chain.attempts.is_empty() {
        out.push_str("  已入队，尚无尝试记录（任务在队列里；clairmap parse run 消费）\n");
        return out;
    }
    let mut current: Option<(&str, u32)> = None;
    for attempt in &chain.attempts {
        if current != Some((attempt.task_id.as_str(), attempt.generation)) {
            out.push_str(&format!(
                "  第 {} 代（任务 {}）\n",
                attempt.generation,
                safe_display(&attempt.task_id)
            ));
            current = Some((attempt.task_id.as_str(), attempt.generation));
        }
        out.push_str(&format!(
            "    {}. {}\n",
            attempt.ordinal,
            attempt_line(attempt)
        ));
    }
    out
}

/// `doc show` 的抽取一节（ADR-0039 D99 第 1 点）：状态、规则集指纹、按类型的提及数、标签与统计。
pub(crate) fn extraction(section: &DocExtraction) -> String {
    let mut out = format!(
        "抽取：{}\n",
        section
            .state
            .as_deref()
            .map_or_else(|| "已入队，尚无结果".to_string(), task_state_label)
    );
    if let Some(fingerprint) = &section.ruleset {
        out.push_str(&format!(
            "  规则集：{}\n",
            safe_display(fingerprint.get(..12).unwrap_or(fingerprint))
        ));
    }
    if section.mentions.is_empty() {
        out.push_str("  提及：还没有\n");
    } else {
        out.push_str(&format!(
            "  提及：{}\n",
            section
                .mentions
                .iter()
                .map(|item| format!("{} {}", item.entity_type.name_zh(), item.count))
                .collect::<Vec<_>>()
                .join("，")
        ));
    }
    let mut flags = Vec::new();
    if section.flags.example > 0 {
        flags.push(format!("示例值 {}", section.flags.example));
    }
    if section.flags.partial > 0 {
        flags.push(format!("掩码值 {}", section.flags.partial));
    }
    if section.flags.unbound > 0 {
        flags.push(format!("未绑定端口 {}", section.flags.unbound));
    }
    if !flags.is_empty() {
        out.push_str(&format!("  保留标记：{}\n", flags.join("，")));
    }
    if !section.tags.is_empty() {
        out.push_str(&format!(
            "  文档标签：{}\n",
            section
                .tags
                .iter()
                .map(|tag| safe_display(tag))
                .collect::<Vec<_>>()
                .join("、")
        ));
    }
    if section.truncated {
        out.push_str("  候选数达到每份文档的上限，结果已截断\n");
    }
    if section.suppressed > 0 {
        out.push_str(&format!(
            "  降噪压掉 {} 个候选（不落库）\n",
            section.suppressed
        ));
    }
    if section.classified {
        out.push_str("  已做过分类（YARA）\n");
    }
    out
}

/// 一次尝试：阶段、起止时间、耗时、种类、解析器、沙箱等级（含缺失项）、结果与原因。
fn attempt_line(attempt: &ChainAttempt) -> String {
    let ended = match &attempt.ended_at {
        Some(ended) => format!("→ {}", safe_display(ended)),
        None => "→ 未结束".to_string(),
    };
    let mut facts = vec![format!("{} {ended}", safe_display(&attempt.started_at))];
    // 阶段（切片 8）：抽取与分类的尝试与解析的尝试列在同一份处理链里。
    match attempt.stage {
        Some(ChainStage::Extract) => facts.push("抽取".to_string()),
        Some(ChainStage::Classify) => facts.push("分类".to_string()),
        Some(ChainStage::Parse) | None => {}
    }
    if let Some(ms) = attempt.duration_ms {
        facts.push(format!("耗时 {ms} ms"));
    }
    if let Some(kind) = &attempt.worker_kind {
        facts.push(format!("种类 {}", worker_kind_text(kind)));
    }
    if let (Some(id), Some(version)) = (&attempt.parser_id, &attempt.parser_version) {
        facts.push(format!(
            "解析器 {}@{}",
            safe_display(id),
            safe_display(version)
        ));
    }
    if let Some(level) = &attempt.sandbox_level {
        let missing = attempt
            .missing
            .iter()
            .map(|missing| code!(missing))
            .collect::<Vec<_>>()
            .join("、");
        facts.push(if missing.is_empty() {
            format!("沙箱 {}", safe_display(level))
        } else {
            format!("沙箱 {}（缺 {missing}）", safe_display(level))
        });
    }
    facts.push(attempt_result_label(attempt));
    facts.join(" · ")
}

fn attempt_result_label(attempt: &ChainAttempt) -> String {
    let result = match attempt.result {
        AttemptResult::Done => "完成",
        AttemptResult::Failed => "失败",
        AttemptResult::Unsupported => "暂不支持",
        AttemptResult::Blocked => "等待条件",
        AttemptResult::Interrupted => "被中断",
        AttemptResult::Redirected => "改派",
    };
    match (&attempt.reason, attempt.ended_at.is_none()) {
        // 还没有结束的尝试在库里没有结果（契约里以 interrupted 占位）：说“进行中”。
        (_, true) if attempt.result == AttemptResult::Interrupted => "进行中".to_string(),
        (Some(reason), _) => format!("{result}（原因 {}）", code!(reason)),
        (None, _) => result.to_string(),
    }
}

/// 种类的标识（`text`、`selfcheck`、`test_…`）。
fn worker_kind_text(kind: &WorkerKind) -> String {
    safe_display(kind.as_str())
}

// ---------------------------------------------------------------------------------------------
// 内容页（PRV-001）
// ---------------------------------------------------------------------------------------------

/// `doc show --content` 的一页内容。`document_id` 只用来给翻页提示。
pub(crate) fn content(page: &ContentPage, document_id: &str) -> String {
    let first = u64::from(page.page.offset) + 1;
    let last = u64::from(page.page.offset) + page.blocks.len() as u64;
    let mut out = if page.blocks.is_empty() {
        format!(
            "内容：这一页没有块（共 {} 块，偏移 {}）；--offset 要小于总数。\n",
            page.page.total, page.page.offset
        )
    } else {
        format!(
            "内容（第 {first}–{last} 块，共 {} 块，第 {} 代）：\n",
            page.page.total, page.generation
        )
    };
    out.push_str(&render_blocks(&page.blocks));
    if last < page.page.total {
        out.push_str(&format!(
            "{INDENT}还有 {} 块没有列出：clairmap doc show {} --content --offset {last} --limit {} 取下一页\n",
            page.page.total - last,
            safe_display(document_id),
            page.page.limit
        ));
    } else if !page.blocks.is_empty() {
        out.push_str(&format!("{INDENT}已全部列出。\n"));
    }
    out
}

/// `--content` 而输出里没有内容页时，说明原因。
pub(crate) fn content_missing(
    parse: Option<&DocDetailParse>,
    chain: Option<&DocDetailChain>,
    document_id: &str,
) -> String {
    let id = safe_display(document_id);
    match parse {
        Some(parse) if parse.state == codes::result::UNSUPPORTED => format!(
            "内容：识别为 {}，当前版本还不能解析，没有可显示的内容。\n",
            safe_display(parse.detected.as_deref().unwrap_or("unknown"))
        ),
        Some(parse) => match parse.task_state.as_str() {
            codes::task::FAILED => format!(
                "内容：最新一代解析失败{}，没有生效的解析结果；排除原因后 clairmap doc reparse {id}。\n",
                parse
                    .failure_reason
                    .as_ref()
                    .map(|reason| format!("（原因 {}）", code!(reason)))
                    .unwrap_or_default()
            ),
            codes::task::BLOCKED => "内容：解析需要外部条件（如口令），没有可显示的内容。\n".to_string(),
            codes::task::QUEUED | codes::task::RUNNING => {
                "内容：最新一代还在排队或解析中，目前没有生效的解析结果；稍后再看。\n".to_string()
            }
            _ => "内容：没有生效的解析结果。\n".to_string(),
        },
        None => match chain {
            Some(_) => {
                "内容：文档已入队，还没有解析结果；clairmap parse run 消费队列后再看。\n".to_string()
            }
            // 不写“自动”：`doc show` 的文本里“（自动）”专指自动取得的来源（ING-008）。
            None => "内容：这个文档还没有解析过（导入或随手记之后会接着解析；也可运行 clairmap parse run）。\n".to_string(),
        },
    }
}

/// 分组键：成员（压缩包内路径、附件名）、工作表、幻灯片、页。连续的块键相同时归为一组。
#[derive(Default, PartialEq, Eq, Clone)]
struct Group {
    member: Option<String>,
    sheet: Option<String>,
    slide: Option<u32>,
    page: Option<u32>,
}

impl Group {
    fn of(locator: &LocatorText) -> Self {
        Self {
            member: locator.member.clone(),
            sheet: locator.sheet.clone(),
            page: locator.page,
            slide: locator.slide,
        }
    }

    fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// 一页块 → 文本。表格容器之后连续的单元格归它、画成网格；页面从单元格开始（容器在上一页）时单独画一个网格。
fn render_blocks(blocks: &[ContentBlock]) -> String {
    let mut out = String::new();
    let mut group = Group::default();
    let mut index = 0;
    while index < blocks.len() {
        let block = &blocks[index];
        let is_cell = matches!(block.kind, BlockKind::TableCell { .. });
        if matches!(block.kind, BlockKind::Table { .. }) || is_cell {
            let mut end = index + usize::from(!is_cell);
            while end < blocks.len() && matches!(blocks[end].kind, BlockKind::TableCell { .. }) {
                end += 1;
            }
            emit_group(&mut out, &mut group, &block.locator);
            out.push_str(&table_block(
                (!is_cell).then_some(block),
                &blocks[index + usize::from(!is_cell)..end],
            ));
            index = end;
            continue;
        }
        emit_group(&mut out, &mut group, &block.locator);
        out.push_str(&text_block(block));
        index += 1;
    }
    out
}

/// 键变了（且不是空键）就写一行分组标题。
fn emit_group(out: &mut String, current: &mut Group, locator: &LocatorText) {
    let next = Group::of(locator);
    if next.is_empty() {
        *current = next;
        return;
    }
    if next != *current {
        let mut parts = Vec::new();
        if let Some(member) = &next.member {
            parts.push(format!("成员 {}", safe_display(member)));
        }
        if let Some(sheet) = &next.sheet {
            parts.push(format!("工作表 {}", safe_display(sheet)));
        }
        if let Some(slide) = next.slide {
            parts.push(format!("幻灯片 {slide}"));
        }
        if let Some(page) = next.page {
            parts.push(format!("第 {page} 页"));
        }
        out.push_str(&format!("{INDENT}── {} ──\n", parts.join(" · ")));
        *current = next;
    }
}

/// 定位的文本：`L12-18`、`B3:C4 L5`；没有行号与单元格时用页或幻灯片，再没有给 `—`。
fn locator_text(locator: &LocatorText) -> String {
    let mut parts = Vec::new();
    if let Some(cell) = &locator.cell {
        parts.push(safe_display(cell));
    }
    match (locator.line_start, locator.line_end) {
        (Some(start), Some(end)) if start != end => parts.push(format!("L{start}-{end}")),
        (Some(start), _) => parts.push(format!("L{start}")),
        (None, _) => {}
    }
    if parts.is_empty() {
        if let Some(record) = locator.record {
            // Windows 事件日志的事件记录号（切片 5）。
            parts.push(format!("记录 {record}"));
        } else if let Some(page) = locator.page {
            parts.push(format!("第 {page} 页"));
        } else if let Some(slide) = locator.slide {
            parts.push(format!("幻灯片 {slide}"));
        }
    }
    if parts.is_empty() {
        "—".to_string()
    } else {
        parts.join(" ")
    }
}

/// 块的标注：隐藏原因、字符串兜底、OCR。
fn markers(block: &ContentBlock) -> Vec<String> {
    let mut markers = Vec::new();
    if let Some(reason) = block.hidden {
        markers.push(format!("隐藏（{}）", hidden_label(reason)));
    }
    match block.origin {
        TextOrigin::Strings => markers.push("字符串兜底".to_string()),
        TextOrigin::Ocr => markers.push("OCR".to_string()),
        TextOrigin::Native => {}
    }
    markers
}

/// 一个非表格块：`[定位] 类型（属性） · 标注`，然后是缩进的文本行。
fn text_block(block: &ContentBlock) -> String {
    let mut line = format!("{INDENT}[{}] ", locator_text(&block.locator));
    let label = match &block.kind {
        BlockKind::Paragraph => "段落".to_string(),
        BlockKind::Heading { level } => format!("标题 {level}"),
        BlockKind::ListItem { level } => format!("列表项（层级 {level}）"),
        BlockKind::Code { language } => match language {
            Some(language) => format!("代码（{}）", safe_display(language)),
            None => "代码".to_string(),
        },
        BlockKind::KeyValue { key } => format!(
            "{} = {}",
            safe_display(key),
            safe_display_content(&block.text)
        ),
        // 切片 6（ADR-0037）：尺寸、OCR 做了没有、配置标识。识别出的文字是它后面的 `一行 · OCR` 块。
        BlockKind::Image {
            width,
            height,
            ocr,
            ocr_profile,
            ocr_cached,
            ..
        } => {
            let mut label = match (width, height) {
                (Some(width), Some(height)) => format!("图片 {width}×{height}"),
                _ => "图片".to_string(),
            };
            if let Some(state) = ocr {
                let state = match state {
                    OcrState::Done => {
                        let cached = if *ocr_cached { "，取自缓存" } else { "" };
                        match ocr_profile {
                            Some(profile) => {
                                format!("已识别文字，{}{cached}", safe_display(profile))
                            }
                            None => format!("已识别文字{cached}"),
                        }
                    }
                    OcrState::SkippedSmall => "小图标，不识别文字".to_string(),
                    OcrState::SkippedDisabled => {
                        "OCR 已关闭，没有识别文字（可用 parse run --ocr-pending 补做）".to_string()
                    }
                    OcrState::SkippedBudget => "时间用完，没有识别文字".to_string(),
                    OcrState::SkippedUnavailable => {
                        "OCR 不可用，没有识别文字（见 clairmap doctor）".to_string()
                    }
                };
                label.push_str(&format!("（{state}）"));
            }
            label
        }
        // 二维码（PRS-014）：内容是下面的文本行；位置写在标注里。
        BlockKind::QrCode => match block.locator.bbox {
            Some([x, y, width, height]) => format!("二维码（位置 {x},{y}，{width}×{height}）"),
            None => "二维码".to_string(),
        },
        BlockKind::TextLine => "一行".to_string(),
        BlockKind::Comment { author } => match author {
            Some(author) => format!("批注（作者 {}）", safe_display(author)),
            None => "批注".to_string(),
        },
        BlockKind::Revision {
            change,
            author,
            date,
        } => {
            let change = match change {
                clairmap_contracts::ir::RevisionChange::Inserted => "插入",
                clairmap_contracts::ir::RevisionChange::Deleted => "删除",
            };
            let mut parts = vec![change.to_string()];
            if let Some(author) = author {
                parts.push(format!("作者 {}", safe_display(author)));
            }
            if let Some(date) = date {
                parts.push(format!("时间 {}", safe_display(date)));
            }
            format!("修订（{}）", parts.join("；"))
        }
        BlockKind::Notes => "备注".to_string(),
        BlockKind::Metadata { name } => format!("属性 {}", safe_display(name)),
        BlockKind::Table { .. } | BlockKind::TableCell { .. } => "表格".to_string(),
        // 容器的条目（切片 5，ADR-0036 D61 第 5 点）：种类与属性写在标注里，成员路径是下面的文本行。
        BlockKind::Member {
            entry,
            size,
            packed_size,
            encrypted,
            ..
        } => {
            let entry = match entry {
                clairmap_contracts::ir::MemberEntry::File => "文件",
                clairmap_contracts::ir::MemberEntry::Dir => "目录",
                clairmap_contracts::ir::MemberEntry::Link => "链接",
                clairmap_contracts::ir::MemberEntry::Other => "其他",
            };
            let mut parts = vec![format!("成员（{entry}")];
            if let Some(size) = size {
                parts.push(format!(" · {size} 字节"));
            }
            if let Some(packed) = packed_size {
                parts.push(format!(" · 压缩后 {packed} 字节"));
            }
            if encrypted == &Some(true) {
                parts.push(" · 已加密，等待口令".to_string());
            }
            parts.push('）'.to_string());
            parts.join("")
        }
    };
    line.push_str(&label);
    let markers = markers(block);
    if !markers.is_empty() {
        line.push_str(&format!(" · {}", markers.join(" · ")));
    }
    line.push('\n');
    // `key_value` 的值已经写在同一行；表格容器没有文本。
    let text_inline = matches!(block.kind, BlockKind::KeyValue { .. });
    if text_inline {
        return line;
    }
    let text = safe_display_content(&block.text);
    if text.is_empty() {
        if !matches!(block.kind, BlockKind::Image { .. }) {
            line.push_str(&format!("{TEXT_INDENT}（无文本）\n"));
        }
        return line;
    }
    for text_line in text.split('\n') {
        line.push_str(&format!("{TEXT_INDENT}{text_line}\n"));
    }
    line
}

/// 表格：标题行（声明的行列数，或“以单元格为准”）加网格。`table` 为 `None` 时是页面开头的一串单元格（容器在上一页）。
fn table_block(table: Option<&ContentBlock>, cells: &[ContentBlock]) -> String {
    let (declared_rows, declared_columns) = match table.map(|table| &table.kind) {
        Some(BlockKind::Table { rows, columns }) => (*rows as usize, *columns as usize),
        _ => (0, 0),
    };
    let mut out = match table {
        Some(table) => format!(
            "{INDENT}[{}] 表格{}\n",
            locator_text(&table.locator),
            table_dimensions(declared_rows, declared_columns)
        ),
        None => format!("{INDENT}[—] 表格（续：表格容器在上一页）\n"),
    };
    if cells.is_empty() {
        out.push_str(&format!("{TEXT_INDENT}（本页没有单元格）\n"));
        return out;
    }
    let mut grid: BTreeMap<(usize, usize), String> = BTreeMap::new();
    let (mut min_row, mut max_row, mut max_column) = (usize::MAX, 0usize, 0usize);
    let mut beyond_columns = 0usize;
    let mut truncated = false;
    for cell in cells {
        let BlockKind::TableCell { row, column, .. } = cell.kind else {
            continue;
        };
        let (row, column) = (row as usize, column as usize);
        min_row = min_row.min(row);
        max_row = max_row.max(row);
        max_column = max_column.max(column);
        if column >= GRID_MAX_COLUMNS {
            beyond_columns += 1;
            continue;
        }
        let mut prefix = String::new();
        if let Some(reason) = cell.hidden {
            prefix.push_str(&format!("[隐藏 {}] ", hidden_label(reason)));
        }
        match cell.origin {
            TextOrigin::Strings => prefix.push_str("[字符串兜底] "),
            TextOrigin::Ocr => prefix.push_str("[OCR] "),
            TextOrigin::Native => {}
        }
        // 单元格里不换行：换行写成可见的转义，网格的行数才与表格一致。
        let text = format!(
            "{prefix}{}",
            safe_display_content(&cell.text).replace('\n', "\\x0A")
        );
        let (text, was_truncated) = truncate_width(&text, CELL_MAX_WIDTH);
        truncated |= was_truncated;
        match grid.entry((row, column)) {
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                entry.get_mut().push_str(" | ");
                entry.get_mut().push_str(&text);
            }
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(text);
            }
        }
    }
    // 行列数：表格块声明的为 0 表示未知，以单元格为准；两者都有时取大的。只画本页单元格所在的行（从最小的行号起，至多
    // GRID_MAX_ROWS 行）：声明的行数可能极大（百万行），或这一页的单元格在很后面的行，中间的空行不画，在网格后面说明。
    let span = max_row - min_row + 1;
    let drawn_rows = span.min(GRID_MAX_ROWS);
    let columns = declared_columns.max(max_column + 1).min(GRID_MAX_COLUMNS);
    let mut widths = vec![1usize; columns];
    for (&(_, column), text) in &grid {
        widths[column] = widths[column].max(display_width(text));
    }
    out.push_str(&format!(
        "{TEXT_INDENT}{}\n",
        grid_line('┌', '┬', '┐', &widths)
    ));
    for row in min_row..min_row + drawn_rows {
        if row > min_row {
            out.push_str(&format!(
                "{TEXT_INDENT}{}\n",
                grid_line('├', '┼', '┤', &widths)
            ));
        }
        let mut line = String::from(TEXT_INDENT);
        for (column, width) in widths.iter().enumerate() {
            let text = grid.get(&(row, column)).map(String::as_str).unwrap_or("");
            line.push('│');
            line.push(' ');
            line.push_str(text);
            line.push_str(&" ".repeat(width - display_width(text)));
            line.push(' ');
        }
        line.push_str("│\n");
        out.push_str(&line);
    }
    if declared_rows > max_row + 1 {
        out.push_str(&format!(
            "{TEXT_INDENT}…（表格共 {declared_rows} 行，本页只有到第 {} 行的单元格）\n",
            max_row + 1
        ));
    }
    out.push_str(&format!(
        "{TEXT_INDENT}{}\n",
        grid_line('└', '┴', '┘', &widths)
    ));
    let mut notes = Vec::new();
    if declared_rows == 0 {
        notes.push(format!("行数按单元格算：{} 行", max_row + 1));
    }
    if min_row > 0 {
        notes.push(format!("行号从 {min_row} 起（表格的行号从 0 计）"));
    }
    if span > GRID_MAX_ROWS {
        notes.push(format!(
            "这一页的单元格跨 {span} 行，只画了前 {GRID_MAX_ROWS} 行"
        ));
    }
    if declared_columns == 0 {
        notes.push(format!("列数按单元格算：{columns} 列"));
    }
    if max_column + 1 > GRID_MAX_COLUMNS {
        notes.push(format!(
            "只画了前 {GRID_MAX_COLUMNS} 列，{beyond_columns} 个单元格没有画出"
        ));
    }
    if truncated {
        notes.push(format!("超过 {CELL_MAX_WIDTH} 列的单元格已截断（末尾 …）"));
    }
    if !notes.is_empty() {
        out.push_str(&format!("{TEXT_INDENT}（{}）\n", notes.join("；")));
    }
    out
}

fn table_dimensions(rows: usize, columns: usize) -> String {
    match (rows, columns) {
        (0, 0) => "（行列数未知，以单元格为准）".to_string(),
        (rows, 0) => format!(" {rows} 行 × 列数未知（以单元格为准）"),
        (0, columns) => format!(" 行数未知（以单元格为准）× {columns} 列"),
        (rows, columns) => format!(" {rows}×{columns}"),
    }
}

fn grid_line(left: char, join: char, right: char, widths: &[usize]) -> String {
    let mut line = String::from(left);
    for (index, width) in widths.iter().enumerate() {
        if index > 0 {
            line.push(join);
        }
        line.push_str(&"─".repeat(width + 2));
    }
    line.push(right);
    line
}

// ---------------------------------------------------------------------------------------------
// 显示宽度与截断
// ---------------------------------------------------------------------------------------------

/// 零显示宽度的码点（组合用标记、变体选择符等，按 Unicode 16 的 Mn / Me 清单，近似）：组合在前一个字符上，不占列。
const ZERO_WIDTH: &[(u32, u32)] = &[
    (0x0300, 0x036F),
    (0x0483, 0x0489),
    (0x0591, 0x05BD),
    (0x05BF, 0x05BF),
    (0x05C1, 0x05C2),
    (0x05C4, 0x05C5),
    (0x05C7, 0x05C7),
    (0x0610, 0x061A),
    (0x064B, 0x065F),
    (0x0670, 0x0670),
    (0x06D6, 0x06DC),
    (0x06DF, 0x06E4),
    (0x06E7, 0x06E8),
    (0x06EA, 0x06ED),
    (0x0711, 0x0711),
    (0x0730, 0x074A),
    (0x07A6, 0x07B0),
    (0x07EB, 0x07F3),
    (0x07FD, 0x07FD),
    (0x0816, 0x0819),
    (0x081B, 0x0823),
    (0x0825, 0x0827),
    (0x0829, 0x082D),
    (0x0859, 0x085B),
    (0x0898, 0x089F),
    (0x08CA, 0x08E1),
    (0x08E3, 0x0902),
    (0x093A, 0x093A),
    (0x093C, 0x093C),
    (0x0941, 0x0948),
    (0x094D, 0x094D),
    (0x0951, 0x0957),
    (0x0962, 0x0963),
    (0x0981, 0x0981),
    (0x09BC, 0x09BC),
    (0x09C1, 0x09C4),
    (0x09CD, 0x09CD),
    (0x09E2, 0x09E3),
    (0x09FE, 0x09FE),
    (0x0A01, 0x0A02),
    (0x0A3C, 0x0A3C),
    (0x0A41, 0x0A51),
    (0x0A70, 0x0A71),
    (0x0A75, 0x0A75),
    (0x0A81, 0x0A82),
    (0x0ABC, 0x0ABC),
    (0x0AC1, 0x0AC8),
    (0x0ACD, 0x0ACD),
    (0x0AE2, 0x0AE3),
    (0x0AFA, 0x0AFF),
    (0x0B01, 0x0B01),
    (0x0B3C, 0x0B3C),
    (0x0B3F, 0x0B3F),
    (0x0B41, 0x0B44),
    (0x0B4D, 0x0B4D),
    (0x0B55, 0x0B56),
    (0x0B62, 0x0B63),
    (0x0B82, 0x0B82),
    (0x0BC0, 0x0BC0),
    (0x0BCD, 0x0BCD),
    (0x0C00, 0x0C00),
    (0x0C04, 0x0C04),
    (0x0C3C, 0x0C3C),
    (0x0C3E, 0x0C40),
    (0x0C46, 0x0C48),
    (0x0C4A, 0x0C4D),
    (0x0C55, 0x0C56),
    (0x0C62, 0x0C63),
    (0x0C81, 0x0C81),
    (0x0CBC, 0x0CBC),
    (0x0CBF, 0x0CBF),
    (0x0CC6, 0x0CC6),
    (0x0CCC, 0x0CCD),
    (0x0CE2, 0x0CE3),
    (0x0D00, 0x0D01),
    (0x0D3B, 0x0D3C),
    (0x0D41, 0x0D44),
    (0x0D4D, 0x0D4D),
    (0x0D62, 0x0D63),
    (0x0D81, 0x0D81),
    (0x0DCA, 0x0DCA),
    (0x0DD2, 0x0DD4),
    (0x0DD6, 0x0DD6),
    (0x0E31, 0x0E31),
    (0x0E34, 0x0E3A),
    (0x0E47, 0x0E4E),
    (0x0EB1, 0x0EB1),
    (0x0EB4, 0x0EBC),
    (0x0EC8, 0x0ECE),
    (0x0F18, 0x0F19),
    (0x0F35, 0x0F35),
    (0x0F37, 0x0F37),
    (0x0F39, 0x0F39),
    (0x0F71, 0x0F7E),
    (0x0F80, 0x0F84),
    (0x0F86, 0x0F87),
    (0x0F8D, 0x0F97),
    (0x0F99, 0x0FBC),
    (0x0FC6, 0x0FC6),
    (0x102D, 0x1030),
    (0x1032, 0x1037),
    (0x1039, 0x103A),
    (0x103D, 0x103E),
    (0x1058, 0x1059),
    (0x105E, 0x1060),
    (0x1071, 0x1074),
    (0x1082, 0x1082),
    (0x1085, 0x1086),
    (0x108D, 0x108D),
    (0x109D, 0x109D),
    (0x135D, 0x135F),
    (0x1712, 0x1714),
    (0x1732, 0x1733),
    (0x1752, 0x1753),
    (0x1772, 0x1773),
    (0x17B4, 0x17B5),
    (0x17B7, 0x17BD),
    (0x17C6, 0x17C6),
    (0x17C9, 0x17D3),
    (0x17DD, 0x17DD),
    (0x180B, 0x180E),
    (0x1885, 0x1886),
    (0x18A9, 0x18A9),
    (0x1920, 0x1922),
    (0x1927, 0x1928),
    (0x1932, 0x1932),
    (0x1939, 0x193B),
    (0x1A17, 0x1A18),
    (0x1A1B, 0x1A1B),
    (0x1A56, 0x1A56),
    (0x1A58, 0x1A5E),
    (0x1A60, 0x1A60),
    (0x1A62, 0x1A62),
    (0x1A65, 0x1A6C),
    (0x1A73, 0x1A7C),
    (0x1A7F, 0x1A7F),
    (0x1AB0, 0x1ACE),
    (0x1B00, 0x1B03),
    (0x1B34, 0x1B34),
    (0x1B36, 0x1B3A),
    (0x1B3C, 0x1B3C),
    (0x1B42, 0x1B42),
    (0x1B6B, 0x1B73),
    (0x1B80, 0x1B81),
    (0x1BA2, 0x1BA5),
    (0x1BA8, 0x1BA9),
    (0x1BAB, 0x1BAD),
    (0x1BE6, 0x1BE6),
    (0x1BE8, 0x1BE9),
    (0x1BED, 0x1BED),
    (0x1BEF, 0x1BF1),
    (0x1C2C, 0x1C33),
    (0x1C36, 0x1C37),
    (0x1CD0, 0x1CD2),
    (0x1CD4, 0x1CE0),
    (0x1CE2, 0x1CE8),
    (0x1CED, 0x1CED),
    (0x1CF4, 0x1CF4),
    (0x1CF8, 0x1CF9),
    (0x1DC0, 0x1DFF),
    (0x200C, 0x200C),
    (0x20D0, 0x20F0),
    (0x2CEF, 0x2CF1),
    (0x2D7F, 0x2D7F),
    (0x2DE0, 0x2DFF),
    (0x302A, 0x302D),
    (0x3099, 0x309A),
    (0xA66F, 0xA672),
    (0xA674, 0xA67D),
    (0xA69E, 0xA69F),
    (0xA6F0, 0xA6F1),
    (0xA802, 0xA802),
    (0xA806, 0xA806),
    (0xA80B, 0xA80B),
    (0xA825, 0xA826),
    (0xA82C, 0xA82C),
    (0xA8C4, 0xA8C5),
    (0xA8E0, 0xA8F1),
    (0xA8FF, 0xA8FF),
    (0xA926, 0xA92D),
    (0xA947, 0xA951),
    (0xA980, 0xA982),
    (0xA9B3, 0xA9B3),
    (0xA9B6, 0xA9B9),
    (0xA9BC, 0xA9BD),
    (0xA9E5, 0xA9E5),
    (0xAA29, 0xAA2E),
    (0xAA31, 0xAA32),
    (0xAA35, 0xAA36),
    (0xAA43, 0xAA43),
    (0xAA4C, 0xAA4C),
    (0xAA7C, 0xAA7C),
    (0xAAB0, 0xAAB0),
    (0xAAB2, 0xAAB4),
    (0xAAB7, 0xAAB8),
    (0xAABE, 0xAABF),
    (0xAAC1, 0xAAC1),
    (0xAAEC, 0xAAED),
    (0xAAF6, 0xAAF6),
    (0xABE5, 0xABE5),
    (0xABE8, 0xABE8),
    (0xABED, 0xABED),
    (0xFB1E, 0xFB1E),
    (0xFE00, 0xFE0F),
    (0xFE20, 0xFE2F),
    (0xFF9E, 0xFF9F),
    (0x101FD, 0x101FD),
    (0x102E0, 0x102E0),
    (0x10376, 0x1037A),
    (0x10EAB, 0x10EAB),
    (0x10EFD, 0x10EFF),
    (0x1133B, 0x1133C),
    (0x114B0, 0x114B0),
    (0x114BD, 0x114BD),
    (0x115AF, 0x115AF),
    (0x11930, 0x11930),
    (0x1D165, 0x1D169),
    (0x1D16D, 0x1D172),
    (0x1D17B, 0x1D182),
    (0x1D185, 0x1D18B),
    (0x1D1AA, 0x1D1AD),
    (0x1D242, 0x1D244),
    (0xE0100, 0xE01EF),
];

/// 宽度占两列的码点（东亚宽字符：汉字、假名、谚文、全角标点、emoji 等；按 EastAsianWidth W / F，近似）。
const WIDE: &[(u32, u32)] = &[
    (0x1100, 0x115F),
    (0x231A, 0x231B),
    (0x2329, 0x232A),
    (0x23E9, 0x23EC),
    (0x23F0, 0x23F0),
    (0x23F3, 0x23F3),
    (0x25FD, 0x25FE),
    (0x2614, 0x2615),
    (0x2648, 0x2653),
    (0x267F, 0x267F),
    (0x2693, 0x2693),
    (0x26A1, 0x26A1),
    (0x26AA, 0x26AB),
    (0x26BD, 0x26BE),
    (0x26C4, 0x26C5),
    (0x26CE, 0x26CE),
    (0x26D4, 0x26D4),
    (0x26EA, 0x26EA),
    (0x26F2, 0x26F3),
    (0x26F5, 0x26F5),
    (0x26FA, 0x26FA),
    (0x26FD, 0x26FD),
    (0x2705, 0x2705),
    (0x270A, 0x270B),
    (0x2728, 0x2728),
    (0x274C, 0x274C),
    (0x274E, 0x274E),
    (0x2753, 0x2755),
    (0x2757, 0x2757),
    (0x2795, 0x2797),
    (0x27B0, 0x27B0),
    (0x27BF, 0x27BF),
    (0x2B1B, 0x2B1C),
    (0x2B50, 0x2B50),
    (0x2B55, 0x2B55),
    (0x2E80, 0x303E),
    (0x3041, 0x33FF),
    (0x3400, 0x4DBF),
    (0x4E00, 0xA4CF),
    (0xA960, 0xA97F),
    (0xAC00, 0xD7A3),
    (0xF900, 0xFAFF),
    (0xFE10, 0xFE19),
    (0xFE30, 0xFE6F),
    (0xFF00, 0xFF60),
    (0xFFE0, 0xFFE6),
    (0x16FE0, 0x16FE4),
    (0x17000, 0x18AFF),
    (0x1B000, 0x1B152),
    (0x1B164, 0x1B167),
    (0x1F004, 0x1F004),
    (0x1F0CF, 0x1F0CF),
    (0x1F18E, 0x1F18E),
    (0x1F191, 0x1F19A),
    (0x1F200, 0x1F320),
    (0x1F32D, 0x1F335),
    (0x1F337, 0x1F37C),
    (0x1F37E, 0x1F393),
    (0x1F3A0, 0x1F3CA),
    (0x1F3CF, 0x1F3D3),
    (0x1F3E0, 0x1F3F0),
    (0x1F3F4, 0x1F3F4),
    (0x1F3F8, 0x1F43E),
    (0x1F440, 0x1F440),
    (0x1F442, 0x1F4FC),
    (0x1F4FF, 0x1F53D),
    (0x1F54B, 0x1F54E),
    (0x1F550, 0x1F567),
    (0x1F57A, 0x1F57A),
    (0x1F595, 0x1F596),
    (0x1F5A4, 0x1F5A4),
    (0x1F5FB, 0x1F64F),
    (0x1F680, 0x1F6C5),
    (0x1F6CC, 0x1F6CC),
    (0x1F6D0, 0x1F6D2),
    (0x1F6D5, 0x1F6D7),
    (0x1F6DC, 0x1F6DF),
    (0x1F6EB, 0x1F6EC),
    (0x1F6F4, 0x1F6FC),
    (0x1F7E0, 0x1F7EB),
    (0x1F7F0, 0x1F7F0),
    (0x1F90C, 0x1F93A),
    (0x1F93C, 0x1F945),
    (0x1F947, 0x1F9FF),
    (0x1FA70, 0x1FA7C),
    (0x1FA80, 0x1FA89),
    (0x1FA8F, 0x1FAC6),
    (0x1FACE, 0x1FADC),
    (0x1FADF, 0x1FAE9),
    (0x1FAF0, 0x1FAF8),
    (0x20000, 0x2FFFD),
    (0x30000, 0x3FFFD),
];

fn in_ranges(code: u32, ranges: &[(u32, u32)]) -> bool {
    ranges
        .binary_search_by(|&(start, end)| {
            if code < start {
                std::cmp::Ordering::Greater
            } else if code > end {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}

/// 字符的显示宽度（终端列数）：东亚宽字符 2，组合用标记 0，其余 1。
fn char_width(c: char) -> usize {
    let code = u32::from(c);
    if code < 0x300 {
        return 1;
    }
    if in_ranges(code, ZERO_WIDTH) {
        0
    } else if in_ranges(code, WIDE) {
        2
    } else {
        1
    }
}

/// 文本的显示宽度（终端列数）。
fn display_width(text: &str) -> usize {
    text.chars().map(char_width).sum()
}

/// 按显示宽度截断到 `max` 列以内：超出时截断并以 `…` 结尾（`…` 占 1 列），返回是否截断。
fn truncate_width(text: &str, max: usize) -> (String, bool) {
    if display_width(text) <= max {
        return (text.to_string(), false);
    }
    let mut out = String::with_capacity(text.len());
    let mut width = 0;
    for c in text.chars() {
        let w = char_width(c);
        if width + w + 1 > max {
            break;
        }
        width += w;
        out.push(c);
    }
    out.push('…');
    (out, true)
}

fn render_locate(value: &serde_json::Value) -> Option<String> {
    let data: DocLocate = serde_json::from_value(value.clone()).ok()?;
    let label = match data.state {
        LocateState::Exact => "已核实",
        LocateState::Superseded => "已被取代",
        LocateState::Unavailable => "原证据不可用",
    };
    let mut out = format!("定位：{label}\n");
    if let Some(location) = &data.location {
        let (document, where_) = location_label(location);
        let _ = writeln!(out, "文档 {}：{where_}", safe_display(document));
    }
    for window in &data.windows {
        let (_, where_) = location_label(&window.location);
        let _ = writeln!(out, "  {where_}");
        render_locate_window(&mut out, window)?;
    }
    for mention in &data.mentions {
        let _ = write!(out, "提及 {}", safe_display(&mention.mention_id));
        if let Some(source) = mention.source {
            let _ = write!(out, " [{}]", code!(source));
        }
        if let Some(rule) = &mention.rule {
            let _ = write!(out, " 规则 {}", safe_display(rule));
        }
        out.push('\n');
    }
    for (label, entries) in [("实体", data.entities), ("关系", data.relations)] {
        for item in entries {
            let _ = writeln!(
                out,
                "{label} {} [{}]",
                safe_display(&item.id),
                code!(item.state)
            );
            for support in item.supports {
                let _ = writeln!(
                    out,
                    "  {} [{} / {}]",
                    safe_display(&support.mention_id),
                    code!(support.source),
                    safe_display(&support.role)
                );
            }
        }
    }
    if data.projection.state != ProjectionState::Current {
        let _ = writeln!(
            out,
            "图谱覆盖不完整（{}）；本页没有列出的证据尚不能判为不存在。",
            code!(data.projection.state)
        );
    }
    if let Some(cursor) = data.next_cursor {
        let _ = writeln!(out, "下一页游标：{}", safe_display(&cursor));
    }
    Some(out)
}

pub(super) fn location_label(location: &SourceLocation) -> (&str, String) {
    match location {
        SourceLocation::Block {
            document_id,
            generation,
            block_id,
            field,
            locator,
            ..
        } => {
            let mut label = format!(
                "代次 {generation}，块 {}，字段 {}",
                safe_display(block_id),
                code!(field)
            );
            if let Some(locator) = locator {
                if let Some(page) = locator.page {
                    let _ = write!(label, "，第 {page} 页");
                }
                if let Some(line) = locator.line_start {
                    let _ = write!(label, "，第 {line} 行");
                }
                if let Some(cell) = &locator.cell {
                    let _ = write!(label, "，单元格 {}", safe_display(cell));
                }
                if let Some(bbox) = &locator.bbox {
                    let _ = write!(
                        label,
                        "，文字框 [{}, {}, {}, {}]",
                        bbox.x, bbox.y, bbox.width, bbox.height
                    );
                }
            }
            (document_id, label)
        }
        SourceLocation::Provenance {
            document_id,
            provenance_id,
            field,
            ..
        } => (
            document_id,
            format!(
                "出处 {}，字段 {}",
                safe_display(provenance_id),
                code!(field)
            ),
        ),
        SourceLocation::Note {
            document_id,
            note_id,
            version_id,
            ..
        } => (
            document_id,
            format!(
                "笔记 {}，版本 {}",
                safe_display(note_id),
                safe_display(version_id)
            ),
        ),
    }
}

fn locate_display(text: &str) -> String {
    // 先按原字节切分，之后逐段转义。换行也写成可见转义，让资料永远留在缩进的一行。
    safe_display_content(text).replace('\n', "\\n")
}

pub(super) fn render_locate_window(out: &mut String, window: &LocateWindow) -> Option<()> {
    let excerpt = &window.excerpt;
    if excerpt.end.checked_sub(excerpt.start)? != excerpt.text.len() {
        return None;
    }
    out.push_str("    ");
    if excerpt.cut_before {
        out.push('…');
    }
    let mut offset = 0;
    for range in &window.ranges {
        let start = range.start.max(excerpt.start).min(excerpt.end) - excerpt.start;
        let end = range.end.max(excerpt.start).min(excerpt.end) - excerpt.start;
        if start >= end {
            continue;
        }
        out.push_str(&locate_display(excerpt.text.get(offset..start)?));
        out.push('【');
        out.push_str(&locate_display(excerpt.text.get(start..end)?));
        out.push('】');
        offset = end;
    }
    out.push_str(&locate_display(excerpt.text.get(offset..)?));
    if excerpt.cut_after {
        out.push('…');
    }
    out.push('\n');
    for range in &window.ranges {
        let suffix = if window.range_truncated {
            "（只预览命中的一部分）"
        } else {
            ""
        };
        let _ = writeln!(out, "    命中字节 {}..{}{suffix}", range.start, range.end);
    }
    Some(())
}

fn facets(data: &serde_json::Value) -> Option<String> {
    use clairmap_contracts::navigation::{DocFacetKind as Kind, DocFacets};
    let facets: DocFacets = serde_json::from_value(data.clone()).ok()?;
    let mut text = format!("共 {} 份资料\n", facets.total);
    if facets.summary_incomplete {
        text.push_str("统计中，计数可能不全。\n");
    }
    for facet in facets.facets {
        let title = match facet.facet {
            Kind::Format => "格式大类",
            Kind::Dir => "原始目录",
            Kind::Source => "来源",
            Kind::Batch => "批次",
            Kind::Entity => "所含实体",
            Kind::Tag => "标签",
            Kind::Status => "解析状态",
            Kind::Category => "类别",
            Kind::Sensitivity => "敏感级别",
            _ => "其他",
        };
        let _ = writeln!(text, "{title}");
        for value in facet.values {
            let label = safe_display(value.label.as_deref().unwrap_or(&value.value));
            if value.label.is_some() && value.label.as_deref() != Some(value.value.as_str()) {
                let _ = writeln!(
                    text,
                    "  {label}  {}  {}",
                    value.count,
                    safe_display(&value.value)
                );
            } else {
                let _ = writeln!(text, "  {label}  {}", value.count);
            }
            for kind in value.types {
                let _ = writeln!(text, "    {}  {}", safe_display(&kind.value), kind.count);
            }
        }
        if facet.more {
            text.push_str("  还有更多取值。\n");
        }
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clairmap_contracts::common::Span;
    use clairmap_contracts::ir::RevisionChange;
    use clairmap_contracts::worker::{AttemptResult, Missing, Reason, WorkerKind};
    use serde_json::json;

    fn locator(line_start: u32, line_end: u32) -> LocatorText {
        LocatorText {
            line_start: Some(line_start),
            line_end: Some(line_end),
            source_span: Some(Span { start: 0, end: 10 }),
            ..LocatorText::default()
        }
    }

    fn block(id: &str, kind: BlockKind, text: &str, locator: LocatorText) -> ContentBlock {
        ContentBlock {
            id: id.into(),
            kind,
            text: text.into(),
            locator,
            parent: None,
            hidden: None,
            origin: TextOrigin::Native,
        }
    }

    fn page(blocks: Vec<ContentBlock>, offset: u32, limit: u32, total: u64) -> ContentPage {
        ContentPage {
            generation: 0,
            blocks,
            page: clairmap_contracts::ingest::PageInfo {
                offset,
                limit,
                total,
            },
        }
    }

    fn cell(id: &str, row: u32, column: u32, text: &str) -> ContentBlock {
        block(
            id,
            BlockKind::TableCell {
                row,
                column,
                row_span: 1,
                col_span: 1,
            },
            text,
            locator(1, 1),
        )
    }

    // REQ: PRV-001（输出含定位；表格是网格）
    #[test]
    fn prv_001_content_renders_locators_labels_and_table_grid() {
        let blocks = vec![
            block(
                "blk_1",
                BlockKind::Heading { level: 2 },
                "季度报价",
                locator(1, 1),
            ),
            block(
                "blk_2",
                BlockKind::Paragraph,
                "第一段第一行\n第一段第二行",
                locator(2, 4),
            ),
            block(
                "blk_3",
                BlockKind::KeyValue {
                    key: "spring.datasource.password".into(),
                },
                "Admin@123",
                locator(5, 5),
            ),
            block(
                "blk_4",
                BlockKind::Code {
                    language: Some("python".into()),
                },
                "print(1)",
                locator(6, 7),
            ),
            block(
                "blk_5",
                BlockKind::ListItem { level: 1 },
                "子项",
                locator(8, 8),
            ),
            // 表格的行列数为 0：以单元格为准，列序 1 的单元格排在 0 的后面也不乱
            block(
                "blk_6",
                BlockKind::Table {
                    rows: 0,
                    columns: 0,
                },
                "",
                locator(9, 9),
            ),
            cell("blk_7", 0, 1, "金额"),
            cell("blk_8", 0, 0, "姓名"),
            cell("blk_9", 1, 0, "张三"),
            cell("blk_10", 1, 1, "1,200"),
        ];
        let out = content(
            &page(blocks, 0, 200, 11),
            "doc_0192f3c17a2e7b108c3d5e4f60718293",
        );
        assert!(
            out.starts_with("内容（第 1–10 块，共 11 块，第 0 代）：\n"),
            "{out}"
        );
        for expected in [
            "  [L1] 标题 2\n      季度报价\n",
            "  [L2-4] 段落\n      第一段第一行\n      第一段第二行\n",
            "  [L5] spring.datasource.password = Admin@123\n",
            "  [L6-7] 代码（python）\n      print(1)\n",
            "  [L8] 列表项（层级 1）\n      子项\n",
            "  [L9] 表格（行列数未知，以单元格为准）\n",
            "      ┌──────┬───────┐\n      │ 姓名 │ 金额  │\n      ├──────┼───────┤\n      │ 张三 │ 1,200 │\n      └──────┴───────┘\n",
            "      （行数按单元格算：2 行；列数按单元格算：2 列）\n",
            "  还有 1 块没有列出：clairmap doc show doc_0192f3c17a2e7b108c3d5e4f60718293 --content --offset 10 --limit 200 取下一页\n",
        ] {
            assert!(out.contains(expected), "缺少 {expected:?}：{out}");
        }
        // 行块 ID 与定位来自数据；块 ID 不进文本输出（太长，--json 里有）。
        assert!(!out.contains("blk_"), "{out}");
    }

    // REQ: PRV-001（按页 / 工作表 / 幻灯片 / 成员分组）
    #[test]
    fn prv_001_content_groups_by_page_sheet_slide_and_member() {
        let mut blocks = vec![
            block(
                "blk_1",
                BlockKind::Paragraph,
                "页 1 的正文",
                LocatorText {
                    page: Some(1),
                    line_start: Some(3),
                    line_end: Some(3),
                    ..LocatorText::default()
                },
            ),
            block(
                "blk_2",
                BlockKind::Paragraph,
                "页 2 的正文",
                LocatorText {
                    page: Some(2),
                    ..LocatorText::default()
                },
            ),
            cell("blk_3", 0, 0, "Sheet1 的值"),
            block(
                "blk_4",
                BlockKind::Paragraph,
                "工作表里的一段",
                LocatorText {
                    sheet: Some("Sheet1".into()),
                    ..LocatorText::default()
                },
            ),
            block(
                "blk_5",
                BlockKind::Notes,
                "备注",
                LocatorText {
                    slide: Some(5),
                    ..LocatorText::default()
                },
            ),
            block(
                "blk_6",
                BlockKind::Paragraph,
                "包里的一段",
                LocatorText {
                    member: Some("a/b.txt".into()),
                    line_start: Some(7),
                    line_end: Some(7),
                    ..LocatorText::default()
                },
            ),
        ];
        // 第 3 块（单元格）改用工作表定位。
        blocks[2].locator = LocatorText {
            sheet: Some("Sheet1".into()),
            cell: Some("B3:C4".into()),
            ..LocatorText::default()
        };
        let out = content(&page(blocks, 0, 200, 6), "doc_x");
        for expected in [
            "  ── 第 1 页 ──\n  [L3] 段落\n      页 1 的正文\n",
            "  ── 第 2 页 ──\n  [第 2 页] 段落\n      页 2 的正文\n",
            "  ── 工作表 Sheet1 ──\n  [—] 表格（续：表格容器在上一页）\n      ┌─────────────┐\n      │ Sheet1 的值 │\n      └─────────────┘\n",
            "  [—] 段落\n      工作表里的一段\n",
            "  ── 幻灯片 5 ──\n  [幻灯片 5] 备注\n      备注\n",
            "  ── 成员 a/b.txt ──\n  [L7] 段落\n      包里的一段\n",
            "  已全部列出。\n",
        ] {
            assert!(out.contains(expected), "缺少 {expected:?}：{out}");
        }
        let headers = out
            .lines()
            .filter(|line| line.trim_start().starts_with("──"))
            .count();
        assert_eq!(headers, 5, "同组连续块只写一次标题：{out}");
    }

    // REQ: PRV-001（翻页边界）
    #[test]
    fn prv_001_content_paging_edges() {
        let doc = "doc_0192f3c17a2e7b108c3d5e4f60718293";
        let one = || {
            vec![block(
                "blk_1",
                BlockKind::Paragraph,
                "只有一块",
                locator(1, 1),
            )]
        };
        // 最后一块：没有“还有”提示。
        let out = content(&page(one(), 0, 200, 1), doc);
        assert!(!out.contains("还有"), "{out}");
        assert!(out.contains("已全部列出"), "{out}");
        // 偏移越界：说明总数与偏移。
        let out = content(&page(Vec::new(), 500, 200, 100), doc);
        assert!(
            out.contains("内容：这一页没有块（共 100 块，偏移 500）"),
            "{out}"
        );
        // 中间页：下一页的偏移是本页末尾。
        let out = content(&page(one(), 200, 200, 1000), doc);
        assert!(
            out.contains("内容（第 201–201 块，共 1000 块")
                && out.contains("--offset 201 --limit 200"),
            "{out}"
        );
        // 空结果（0 块）。
        let out = content(&page(Vec::new(), 0, 200, 0), doc);
        assert!(
            out.contains("共 0 块") && !out.contains("已全部列出"),
            "{out}"
        );
    }

    // REQ: PRV-001（隐藏内容、字符串兜底、OCR、各种块类型的标注）
    #[test]
    fn prv_001_content_marks_hidden_strings_ocr_and_block_types() {
        let mut hidden = block("blk_1", BlockKind::Paragraph, "白色文字", locator(1, 1));
        hidden.hidden = Some(HiddenReason::Text);
        let mut strings = block("blk_2", BlockKind::Paragraph, "Mozilla/4.0", locator(2, 2));
        strings.origin = TextOrigin::Strings;
        let mut ocr = block("blk_3", BlockKind::TextLine, "扫描的一行", locator(3, 3));
        ocr.origin = TextOrigin::Ocr;
        let mut hidden_cell = cell("blk_7", 0, 0, "隐藏列的值");
        hidden_cell.hidden = Some(HiddenReason::Column);
        let blocks = vec![
            hidden,
            strings,
            ocr,
            block(
                "blk_4",
                BlockKind::Image {
                    width: Some(800),
                    height: Some(600),
                    ocr: None,
                    ocr_profile: None,
                    child_sha256: None,
                    ocr_key: None,
                    ocr_cached: false,
                },
                "",
                locator(4, 4),
            ),
            block(
                "blk_5",
                BlockKind::Comment {
                    author: Some("张三".into()),
                },
                "这里要改",
                locator(5, 5),
            ),
            block(
                "blk_6",
                BlockKind::Revision {
                    change: RevisionChange::Deleted,
                    author: None,
                    date: None,
                },
                "旧的一句",
                locator(6, 6),
            ),
            block(
                "blk_8",
                BlockKind::Metadata {
                    name: "author".into(),
                },
                "李四",
                LocatorText::default(),
            ),
            block(
                "blk_9",
                BlockKind::Table {
                    rows: 1,
                    columns: 1,
                },
                "",
                locator(9, 9),
            ),
            hidden_cell,
        ];
        let out = content(&page(blocks, 0, 200, 9), "doc_x");
        for expected in [
            "  [L1] 段落 · 隐藏（隐藏文字）\n      白色文字\n",
            "  [L2] 段落 · 字符串兜底\n      Mozilla/4.0\n",
            "  [L3] 一行 · OCR\n      扫描的一行\n",
            "  [L4] 图片 800×600\n",
            "  [L5] 批注（作者 张三）\n      这里要改\n",
            "  [L6] 修订（删除）\n      旧的一句\n",
            "  [—] 属性 author\n      李四\n",
        ] {
            assert!(out.contains(expected), "缺少 {expected:?}：{out}");
        }
        let hidden_cell = "[隐藏 隐藏列] 隐藏列的值";
        let rule = "─".repeat(display_width(hidden_cell) + 2);
        let expected = format!(
            "  [L9] 表格 1×1\n{TEXT_INDENT}┌{rule}┐\n{TEXT_INDENT}│ {hidden_cell} │\n{TEXT_INDENT}└{rule}┘\n"
        );
        assert!(out.contains(&expected), "缺少 {expected:?}：{out}");
    }

    // REQ: PRS-009, PRS-014
    #[test]
    fn prs_009_content_shows_image_ocr_state_and_qr_position() {
        let mut image = block(
            "b1",
            BlockKind::Image {
                width: Some(1280),
                height: Some(720),
                ocr: Some(OcrState::Done),
                ocr_profile: Some("ppocrv6s-1".into()),
                child_sha256: None,
                ocr_key: None,
                ocr_cached: false,
            },
            "",
            LocatorText::default(),
        );
        image.locator.page = Some(1);
        let mut line = block(
            "b2",
            BlockKind::TextLine,
            "password=Tz7w",
            LocatorText::default(),
        );
        line.origin = TextOrigin::Ocr;
        line.locator.bbox = Some([10, 20, 300, 24]);
        let mut qr = block(
            "b3",
            BlockKind::QrCode,
            "https://example.com/s/1",
            LocatorText::default(),
        );
        qr.locator.bbox = Some([40, 50, 120, 120]);
        let skipped = block(
            "b4",
            BlockKind::Image {
                width: Some(16),
                height: Some(16),
                ocr: Some(OcrState::SkippedDisabled),
                ocr_profile: None,
                child_sha256: None,
                ocr_key: None,
                ocr_cached: false,
            },
            "",
            LocatorText::default(),
        );
        let out = content(&page(vec![image, line, qr, skipped], 0, 50, 4), "d1");
        assert!(
            out.contains("图片 1280×720（已识别文字，ppocrv6s-1）"),
            "{out}"
        );
        assert!(out.contains("一行 · OCR"), "{out}");
        assert!(out.contains("password=Tz7w"), "{out}");
        // OCR 行的坐标不写进文本
        assert!(!out.contains("10,20"), "{out}");
        assert!(out.contains("二维码（位置 40,50，120×120）"), "{out}");
        assert!(out.contains("https://example.com/s/1"), "{out}");
        assert!(
            out.contains("OCR 已关闭，没有识别文字（可用 parse run --ocr-pending 补做）"),
            "{out}"
        );
        // 图片块没有文本也不写“无文本”
        assert!(!out.contains("（无文本）"), "{out}");
    }

    // REQ: PRV-002（含脚本、外链、ANSI 序列、零宽与双向控制字符的样本：无执行、字符可见）
    #[test]
    fn prv_002_content_escapes_scripts_links_and_control_characters() {
        let script = "<script>alert(1)</script> [点我](javascript:alert(1)) ![图](http://evil.invalid/x.png)";
        let hostile = format!(
            "{script}\n\u{1B}[31m红\u{202E}gp.exe\u{200B}\u{E0020}hide\u{E007F}\u{2066}x\u{2069}\r回车\t制表\u{FEFF}"
        );
        let key_block = block(
            "blk_1",
            BlockKind::KeyValue {
                key: "a\u{202E}b".into(),
            },
            "v\u{1B}[2J",
            locator(1, 1),
        );
        let mut sheet_block = block("blk_2", BlockKind::Paragraph, "x", LocatorText::default());
        sheet_block.locator = LocatorText {
            sheet: Some("Sh\u{200B}eet".into()),
            ..LocatorText::default()
        };
        let mut member_block = block("blk_3", BlockKind::Paragraph, "y", locator(2, 2));
        member_block.locator.member = Some("zip\u{202E}zip".into());
        let blocks = vec![
            block("blk_0", BlockKind::Paragraph, &hostile, locator(1, 9)),
            key_block,
            sheet_block,
            member_block,
            cell("blk_4", 0, 0, "单\u{1B}元\n格"),
        ];
        let out = content(&page(blocks, 0, 200, 5), "doc_x");
        // 不解释任何标记：HTML、Markdown、链接原样可见（经转义）。
        for expected in [
            "<script>alert(1)</script>",
            "[点我](javascript:alert(1))",
            "http://evil.invalid/x.png",
            "\\x1B[31m红\\u{202E}gp.exe\\u{200B}\\u{E0020}hide\\u{E007F}\\u{2066}x\\u{2069}\\x0D回车\\x09制表\\u{FEFF}",
            "  [L1] a\\u{202E}b = v\\x1B[2J\n",
            "  ── 工作表 Sh\\u{200B}eet ──\n",
            "  ── 成员 zip\\u{202E}zip ──\n",
            "│ 单\\x1B元\\x0A格 │",
        ] {
            assert!(out.contains(expected), "缺少 {expected:?}：{out}");
        }
        // 输出里没有任何控制字节、双向控制或格式字符（换行除外）：没有可以执行的序列。
        for line in out.lines() {
            assert!(
                line.chars().all(|c| !clairmap_core::text::is_unsafe_char(c)
                    && !clairmap_core::text::is_format_char(c)),
                "仍有不安全字符：{line:?}"
            );
        }
        // 资料里的文本都带缩进，不会伪装成定位行或分组标题。
        let hostile_line = out
            .lines()
            .find(|line| line.contains("gp.exe"))
            .expect("有敌意文本的行");
        assert!(hostile_line.starts_with("      "), "{hostile_line:?}");
    }

    // REQ: PRV-001（宽度按显示宽度算：中文占两列；过宽的单元格截断并标省略号）
    #[test]
    fn prv_001_table_width_uses_display_width_and_truncates_wide_cells() {
        let long_cn = "很".repeat(30);
        let long_ascii = "a".repeat(60);
        let blocks = vec![
            block(
                "blk_1",
                BlockKind::Table {
                    rows: 2,
                    columns: 3,
                },
                "",
                locator(1, 1),
            ),
            cell("blk_2", 0, 0, "中"),
            cell("blk_3", 0, 1, &long_cn),
            cell("blk_4", 0, 2, &long_ascii),
            cell("blk_5", 1, 0, "ab"),
            cell("blk_6", 1, 1, "中文值"),
            cell("blk_7", 1, 2, "x"),
        ];
        let out = content(&page(blocks, 0, 200, 7), "doc_x");
        // 列宽按显示宽度：第一列 2（“中文值”“ab” 都是 2 列）；第二列 39（19 个汉字 38 列加 …）；第三列 40（39 个 a 加 …）。
        let widths = [2usize, 39usize, 40usize];
        let cn = format!("{}…", "很".repeat(19));
        let ascii = format!("{}…", "a".repeat(39));
        assert_eq!((display_width(&cn), display_width(&ascii)), (39, 40));
        let rule = |l: char, j: char, r: char| {
            let mut line = String::from(l);
            for (index, width) in widths.iter().enumerate() {
                if index > 0 {
                    line.push(j);
                }
                line.push_str(&"─".repeat(width + 2));
            }
            line.push(r);
            line
        };
        let row = |cells: [&str; 3]| {
            let mut line = String::new();
            for (text, width) in cells.iter().zip(widths) {
                line.push_str(&format!(
                    "│ {text}{} ",
                    " ".repeat(width - display_width(text))
                ));
            }
            line.push('│');
            line
        };
        let expected: String = [
            rule('┌', '┬', '┐'),
            row(["中", &cn, &ascii]),
            rule('├', '┼', '┤'),
            row(["ab", "中文值", "x"]),
            rule('└', '┴', '┘'),
        ]
        .iter()
        .map(|line| format!("{TEXT_INDENT}{line}\n"))
        .collect();
        assert!(
            out.contains(&expected),
            "网格不对：\n{expected}\n---\n{out}"
        );
        assert!(
            out.contains("（超过 40 列的单元格已截断（末尾 …））"),
            "{out}"
        );
        // 网格的每一行显示宽度一致（中文按两列对齐）。
        let widths: Vec<usize> = out
            .lines()
            .filter(|line| line.trim_start().starts_with(['│', '┌', '├', '└']))
            .map(|line| display_width(line.trim_start()))
            .collect();
        assert!(
            widths.len() == 5 && widths.windows(2).all(|w| w[0] == w[1]),
            "{widths:?}"
        );
        assert_eq!(display_width("中文ab"), 6);
        assert_eq!(display_width("e\u{301}"), 1);
        assert_eq!(display_width("😀"), 2);
    }

    // REQ: PRV-001（表格声明的行列数极大而单元格很少：不画空行；超过 50 列只画前 50 列）
    #[test]
    fn prv_001_table_with_huge_declared_rows_or_many_columns() {
        let mut blocks = vec![block(
            "blk_1",
            BlockKind::Table {
                rows: 1_000_000,
                columns: 0,
            },
            "",
            locator(1, 1),
        )];
        for column in 0..60u32 {
            blocks.push(cell(&format!("blk_{column}"), 0, column, "v"));
        }
        let out = content(&page(blocks, 0, 200, 61), "doc_x");
        assert!(
            out.contains("[L1] 表格 1000000 行 × 列数未知（以单元格为准）\n"),
            "{out}"
        );
        assert!(
            out.contains("…（表格共 1000000 行，本页只有到第 1 行的单元格）\n"),
            "{out}"
        );
        assert!(
            out.contains("（列数按单元格算：50 列；只画了前 50 列，10 个单元格没有画出）\n"),
            "{out}"
        );
        // 只画一行：网格 3 条线加 1 行。
        assert_eq!(
            out.lines()
                .filter(|line| line.trim_start().starts_with(['│', '┌', '└']))
                .count(),
            3,
            "{out}"
        );
        // 宽度表有序（二分查找的前提）。
        for table in [ZERO_WIDTH, WIDE] {
            assert!(
                table
                    .windows(2)
                    .all(|w| w[0].0 <= w[1].0 && w[0].1 < w[1].0),
                "宽度表无序"
            );
        }
    }

    // REQ: PRV-001（一页单元格的行号很靠后或跨很多行：中间的空行不画，至多画 1000 行并说明）
    #[test]
    fn prv_001_table_with_cells_far_down_or_spanning_many_rows() {
        let mut blocks = vec![block(
            "blk_1",
            BlockKind::Table {
                rows: 0,
                columns: 0,
            },
            "",
            locator(1, 1),
        )];
        for row in [999_800, 999_801, 1_002_000] {
            blocks.push(cell(&format!("blk_{row}"), row, 0, "v"));
        }
        let out = content(&page(blocks, 0, 200, 4), "doc_x");
        assert!(
            out.contains("（行数按单元格算：1002001 行；行号从 999800 起（表格的行号从 0 计）；这一页的单元格跨 2201 行，只画了前 1000 行；列数按单元格算：1 列）\n"),
            "{out}"
        );
        // 至多 1001 条横线（1000 行）加 1000 行。
        assert!(
            out.lines()
                .filter(|line| line.trim_start().starts_with(['│', '┌', '├']))
                .count()
                <= 2001,
            "{}",
            out.lines().count()
        );
    }

    // REQ: LOG-005（处理链完整：导入时间、各代次各次尝试的种类、解析器、结果、原因、耗时、沙箱等级）
    #[test]
    fn log_005_chain_lists_every_attempt_with_kind_parser_result_and_level() {
        let history = DocDetailChain {
            imported_at: "2026-12-03T08:00:00.000Z".into(),
            attempts: vec![
                ChainAttempt {
                    stage: None,
                    task_id: "0190aaaa-0000-7000-8000-0000000000f1".into(),
                    generation: 0,
                    ordinal: 1,
                    result: AttemptResult::Done,
                    reason: None,
                    worker_kind: Some(WorkerKind::Text),
                    parser_id: Some("clairmap.text".into()),
                    parser_version: Some("1".into()),
                    duration_ms: Some(12),
                    sandbox_level: Some("L2".into()),
                    missing: vec![Missing::Cgroup],
                    started_at: "2026-12-03T08:00:01.000Z".into(),
                    ended_at: Some("2026-12-03T08:00:01.012Z".into()),
                },
                ChainAttempt {
                    stage: None,
                    task_id: "0190aaaa-0000-7000-8000-0000000000f2".into(),
                    generation: 1,
                    ordinal: 1,
                    result: AttemptResult::Failed,
                    reason: Some(Reason::ParseError),
                    worker_kind: Some(WorkerKind::Text),
                    parser_id: None,
                    parser_version: None,
                    duration_ms: Some(3),
                    sandbox_level: Some("L2".into()),
                    missing: Vec::new(),
                    started_at: "2026-12-03T09:00:01.000Z".into(),
                    ended_at: Some("2026-12-03T09:00:01.003Z".into()),
                },
                ChainAttempt {
                    stage: None,
                    task_id: "0190aaaa-0000-7000-8000-0000000000f3".into(),
                    generation: 2,
                    ordinal: 1,
                    result: AttemptResult::Interrupted,
                    reason: None,
                    worker_kind: None,
                    parser_id: None,
                    parser_version: None,
                    duration_ms: None,
                    sandbox_level: None,
                    missing: Vec::new(),
                    started_at: "2026-12-03T10:00:01.000Z".into(),
                    ended_at: None,
                },
            ],
        };
        let out = chain(&history);
        for expected in [
            "处理链：\n  导入完成 2026-12-03T08:00:00.000Z\n",
            "  第 0 代（任务 0190aaaa-0000-7000-8000-0000000000f1）\n    1. 2026-12-03T08:00:01.000Z → 2026-12-03T08:00:01.012Z · 耗时 12 ms · 种类 text · 解析器 clairmap.text@1 · 沙箱 L2（缺 cgroup） · 完成\n",
            "  第 1 代（任务 0190aaaa-0000-7000-8000-0000000000f2）\n    1. 2026-12-03T09:00:01.000Z → 2026-12-03T09:00:01.003Z · 耗时 3 ms · 种类 text · 沙箱 L2 · 失败（原因 parse_error）\n",
            "  第 2 代（任务 0190aaaa-0000-7000-8000-0000000000f3）\n    1. 2026-12-03T10:00:01.000Z → 未结束 · 进行中\n",
        ] {
            assert!(out.contains(expected), "缺少 {expected:?}：{out}");
        }
        // 入过队、还没有尝试记录。
        let out = chain(&DocDetailChain {
            imported_at: "2026-12-03T08:00:00.000Z".into(),
            attempts: Vec::new(),
        });
        assert!(out.contains("已入队，尚无尝试记录"), "{out}");
    }

    /// `doc show` 按格式的统计一行（ADR-0038 D89 第 1 点）：只列出现的项，PDF 的扫描页数跟在页数后面；没有统计时不出这一行。
    #[test]
    fn prs_003_doc_show_stats_line_lists_present_counts() {
        let mut parse = DocDetailParse {
            markdown_tables: None,
            generation: 0,
            state: codes::result::CURRENT.into(),
            parser_id: Some("clairmap.pdf".into()),
            parser_version: Some("1".into()),
            detected: Some("pdf".into()),
            encoding: None,
            declared_extension: Some("pdf".into()),
            extension_mismatch: false,
            quality: Vec::new(),
            blocks: 40,
            omitted_blocks: 0,
            omitted_bytes: 0,
            members: None,
            stats: Some(FormatStats {
                pages: Some(3),
                scanned_pages: Some(2),
                ocr_lines: Some(31),
                actions: Some(1),
                attachments: Some(0),
                ..FormatStats::default()
            }),
            task_id: None,
            task_state: "done".into(),
            failure_reason: None,
        };
        let out = parse_summary(&parse);
        assert!(
            out.contains("  统计：页 3（扫描页 2） · OCR 行 31 · 动作 1 · 附件 0\n"),
            "{out}"
        );
        parse.stats = Some(FormatStats {
            paragraphs: Some(12),
            tables: Some(2),
            comments: Some(1),
            revisions_inserted: Some(3),
            revisions_deleted: Some(1),
            hidden_text: Some(1),
            ..FormatStats::default()
        });
        assert!(parse_summary(&parse).contains(
            "  统计：段落 12 · 表格 2 · 批注 1 · 修订插入 3 · 修订删除 1 · 隐藏文字 1\n"
        ));
        parse.stats = Some(FormatStats {
            slides: Some(8),
            hidden_slides: Some(1),
            notes: Some(5),
            ..FormatStats::default()
        });
        assert!(parse_summary(&parse).contains("  统计：幻灯片 8 · 隐藏幻灯片 1 · 备注 5\n"));
        parse.stats = Some(FormatStats::default());
        assert!(!parse_summary(&parse).contains("统计："));
        parse.stats = None;
        assert!(!parse_summary(&parse).contains("统计："));
    }

    // REQ: LOG-005（解析摘要：状态、解析器与版本、格式与编码、扩展名不符、质量标记、块数；unsupported 的说法）
    #[test]
    fn log_005_parse_summary_and_unsupported_wording() {
        let parse = DocDetailParse {
            markdown_tables: None,
            generation: 2,
            state: codes::result::CURRENT.into(),
            parser_id: Some("clairmap.config".into()),
            parser_version: Some("1".into()),
            detected: Some("yaml".into()),
            encoding: Some(clairmap_contracts::ir::TextEncoding::Utf8),
            declared_extension: Some("pdf".into()),
            extension_mismatch: true,
            quality: vec![
                clairmap_contracts::ir::QualityFlag::PartialFailure,
                clairmap_contracts::ir::QualityFlag::Truncated,
            ],
            blocks: 120,
            omitted_blocks: 3,
            omitted_bytes: 4096,
            members: None,
            stats: None,
            task_id: Some("0190aaaa-0000-7000-8000-0000000000f3".into()),
            task_state: "done".into(),
            failure_reason: None,
        };
        let out = parse_summary(&parse);
        for expected in [
            "解析：第 2 代，生效\n",
            "  解析器 clairmap.config@1 · 识别为 yaml · 编码 utf-8 · 扩展名 pdf · 块 120\n",
            "  扩展名与识别结果不符（声明 pdf；识别为 yaml）\n",
            "  质量标记：partial_failure、truncated\n",
            "  因限额略去 3 块、4096 字节\n",
            "  任务 已完成 0190aaaa-0000-7000-8000-0000000000f3\n",
        ] {
            assert!(out.contains(expected), "缺少 {expected:?}：{out}");
        }
        assert!(!out.contains("分卷压缩包"), "{out}");
        // 分卷压缩包（ADR-0036 D65 第 5 点）：质量标记 multi_volume 另有一句说明。
        let mut volume = parse.clone();
        volume.quality = vec![clairmap_contracts::ir::QualityFlag::MultiVolume];
        volume.detected = Some("zip".into());
        let out = parse_summary(&volume);
        assert!(out.contains("  质量标记：multi_volume\n"), "{out}");
        assert!(
            out.contains("  分卷压缩包，只列出了本卷（其余卷不在库里，没有展开子文件）\n"),
            "{out}"
        );
        let unsupported = DocDetailParse {
            state: codes::result::UNSUPPORTED.into(),
            parser_id: None,
            parser_version: None,
            detected: Some("pdf".into()),
            encoding: None,
            declared_extension: Some("txt".into()),
            extension_mismatch: true,
            quality: Vec::new(),
            blocks: 0,
            omitted_blocks: 0,
            omitted_bytes: 0,
            task_state: "unsupported".into(),
            failure_reason: None,
            ..parse
        };
        let out = parse_summary(&unsupported);
        assert!(
            out.contains(
                "解析：识别为 pdf，当前版本还不能解析（第 2 代；声明扩展名 txt，与识别结果不符）\n"
            ),
            "{out}"
        );
        // 没有内容页时的说明。
        let missing = content_missing(Some(&unsupported), None, "doc_x");
        assert!(
            missing.contains("识别为 pdf，当前版本还不能解析"),
            "{missing}"
        );
        let missing = content_missing(None, None, "doc_x");
        assert!(missing.contains("还没有解析过"), "{missing}");
        let missing = content_missing(
            None,
            Some(&DocDetailChain {
                imported_at: String::new(),
                attempts: Vec::new(),
            }),
            "doc_x",
        );
        assert!(missing.contains("已入队"), "{missing}");
    }

    // REQ: PRV-002（解析摘要里的格式名、扩展名来自资料，经转义）
    #[test]
    fn prv_002_parse_summary_and_doc_list_escape_untrusted_fields() {
        let parse = DocDetailParse {
            markdown_tables: None,
            generation: 0,
            state: codes::result::CURRENT.into(),
            parser_id: Some("clairmap.text".into()),
            parser_version: Some("1".into()),
            detected: Some("tx\u{202E}t".into()),
            encoding: Some(clairmap_contracts::ir::TextEncoding::Utf8),
            declared_extension: Some("t\u{1B}[31mxt".into()),
            extension_mismatch: false,
            quality: Vec::new(),
            blocks: 1,
            omitted_blocks: 0,
            omitted_bytes: 0,
            members: None,
            stats: None,
            task_id: None,
            task_state: "done".into(),
            failure_reason: None,
        };
        let out = parse_summary(&parse);
        assert!(out.contains("识别为 tx\\u{202E}t"), "{out}");
        assert!(out.contains("扩展名 t\\x1B[31mxt"), "{out}");
        assert_eq!(parse_status_label(Some("parsed")), "已解析");
        assert_eq!(parse_status_label(None), "未入队");
        assert_eq!(parse_status_label(Some("ne\u{202E}w")), "ne\\u{202E}w");
        assert_eq!(task_state_label("queued"), "排队中");
        // 序列化文本的取法。
        assert_eq!(code!(Reason::ParseError), "parse_error");
        assert_eq!(code!(AttemptResult::Done), "done");
        assert_eq!(code!(WorkerKind::Text), "text");
        assert_eq!(code!(json!({ "a": 1 })), "?");
    }

    // REQ: EXT-002（doc show 的抽取一节：状态、规则集指纹、按类型的提及数、保留标记与文档标签）
    #[test]
    fn ext_002_doc_show_extraction_section_lists_state_fingerprint_and_counts() {
        let section = DocExtraction {
            state: Some("done".into()),
            ruleset: Some(
                "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".into(),
            ),
            mentions: vec![
                clairmap_contracts::extract_cmd::TypeCount {
                    entity_type: clairmap_contracts::ontology::EntityType::Ip,
                    count: 2,
                },
                clairmap_contracts::extract_cmd::TypeCount {
                    entity_type: clairmap_contracts::ontology::EntityType::Email,
                    count: 1,
                },
            ],
            flags: clairmap_contracts::extract_cmd::FlagCounts {
                example: 1,
                partial: 0,
                unbound: 0,
            },
            tags: vec!["confidential".into()],
            truncated: false,
            suppressed: 0,
            classified: false,
        };
        let out = extraction(&section);
        assert_eq!(
            out,
            "抽取：已完成\n  规则集：0123456789ab\n  提及：IP 地址 2，邮箱 1\n  保留标记：示例值 1\n  文档标签：confidential\n"
        );
        // 还没有任务状态：写“已入队”；没有提及与标记时不写那些行。
        let empty = DocExtraction {
            state: None,
            ..DocExtraction::default()
        };
        assert_eq!(
            extraction(&empty),
            "抽取：已入队，尚无结果\n  提及：还没有\n"
        );
    }

    // REQ: LOG-005（处理链的阶段列：抽取与分类的尝试与解析的尝试列在一起；解析不重复写阶段）
    #[test]
    fn log_005_chain_stage_column_names_extract_and_classify_attempts() {
        let attempt = |stage: Option<ChainStage>, task: &str, started: &str| ChainAttempt {
            stage,
            task_id: task.into(),
            generation: 0,
            ordinal: 1,
            result: AttemptResult::Done,
            reason: None,
            worker_kind: None,
            parser_id: None,
            parser_version: None,
            duration_ms: None,
            sandbox_level: None,
            missing: Vec::new(),
            started_at: started.into(),
            ended_at: Some(started.into()),
        };
        let history = DocDetailChain {
            imported_at: "2026-12-06T08:00:00.000Z".into(),
            attempts: vec![
                attempt(
                    Some(ChainStage::Parse),
                    "0190aaaa-0000-7000-8000-0000000000f1",
                    "2026-12-06T08:00:01.000Z",
                ),
                attempt(
                    Some(ChainStage::Extract),
                    "0190aaaa-0000-7000-8000-0000000000f2",
                    "2026-12-06T08:00:02.000Z",
                ),
                attempt(
                    Some(ChainStage::Classify),
                    "0190aaaa-0000-7000-8000-0000000000f3",
                    "2026-12-06T08:00:03.000Z",
                ),
            ],
        };
        let out = chain(&history);
        assert!(
            out.contains("1. 2026-12-06T08:00:01.000Z → 2026-12-06T08:00:01.000Z · 完成\n"),
            "解析的尝试不写阶段：{out}"
        );
        assert!(
            out.contains("1. 2026-12-06T08:00:02.000Z → 2026-12-06T08:00:02.000Z · 抽取 · 完成\n"),
            "{out}"
        );
        assert!(
            out.contains("1. 2026-12-06T08:00:03.000Z → 2026-12-06T08:00:03.000Z · 分类 · 完成\n"),
            "{out}"
        );
    }
}
