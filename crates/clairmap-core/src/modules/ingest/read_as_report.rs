//! 读法的回执（D201；docs/specs/command-api.md 第 12.2 节）：一批导入的汇总与逐条、`doc show` 的读法一节。
//!
//! 只在读的时候按已提交的处置、关联的任务与代次摘要算，不另存计数：任务可能在导入之后才跑完，也可能又被改过。

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::ingest::{ImportItem, ImportReport, ReadAs};
use clairmap_contracts::read_as::{
    DocReadAs, ItemReadAs, OverLimit, ParseRunReadAs, ReadAsSummary, TableContent, no_command,
    outcome as shown, reason,
};

use serde_json::Value;

use super::parse_input::hint_of;
use super::read_as::{self, outcome};
use super::store::{self, read_as as columns};
use crate::infra::db::{Query, SqlError};
use crate::infra::jobs::TaskState;
use crate::modules::graph;
use crate::modules::parse::read_as::{self as readings, TaskReading};

/// 按文件名认的压缩包，只用来回答“还有没有没展开完的”；真正的识别在 worker 里。
const ARCHIVE_EXTENSIONS: &str =
    r#"["zip","7z","rar","tar","gz","tgz","bz2","tbz2","xz","txz","zst","jar","war","cab","iso"]"#;

/// 生成命令要用的上下文：都是本项目自己的 ID 与固定的选项文字。
pub(crate) struct CommandContext<'a> {
    pub(crate) project: &'a str,
    /// 接续解析的选项，如 ` --no-parse`；没有时为空串。
    pub(crate) follow: &'a str,
}

/// 旧库（没有升级、只读打开）没有这些列，不给读法回执。
fn recorded(view: &Query<'_>) -> Result<bool, SqlError> {
    Ok(crate::infra::db::has_migration(view, "ing", 5)? && readings::recorded(view)?)
}

/// 本批的规范化请求。
fn request_of(view: &Query<'_>, batch: &str) -> Result<Option<Value>, SqlError> {
    Ok(store::find_batch(view, batch)?
        .and_then(|row| row.run)
        .and_then(|run| run.request)
        .and_then(|text| serde_json::from_str(&text).ok()))
}

/// 本批明写的读法（规范化请求里记着）。
fn requested_of(request: Option<&Value>) -> Option<ReadAs> {
    serde_json::from_value(request?.get("read_as")?.clone()).ok()
}

/// 整批撤回：原来的目录、遍历、过滤与文件数上限照旧，读法改成 `auto`。来源、类别与标签不重复。目录或过滤条件有一处
/// 不能原样写进命令就整条不给，少一处撤回的就不是同一批；上传的没有可以重跑的路径。
fn undo_command(request: &Value, context: &CommandContext<'_>) -> Option<String> {
    let texts = |key: &str| -> Option<Vec<String>> {
        request
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|value| quoted(value.as_str()?))
            .collect()
    };
    let roots = texts("roots").filter(|roots| !roots.is_empty())?;
    let mut out = format!("clairmap import {}", roots.join(" "));
    let on = |key: &str| request.get(key).and_then(Value::as_bool) == Some(true);
    if on("recursive") {
        out.push_str(" --recursive");
    }
    for (key, option) in [
        ("depth", "--depth"),
        ("max_size", "--max-size"),
        ("max_files", "--max-files"),
    ] {
        if let Some(value) = request.get(key).and_then(Value::as_u64) {
            out.push_str(&format!(" {option} {value}"));
        }
    }
    for (key, option) in [("include", "--include"), ("exclude", "--exclude")] {
        for pattern in texts(key)? {
            // 以 `-` 开头的单独写会被当成另一个选项。
            let joint = if pattern[1..].starts_with('-') {
                '='
            } else {
                ' '
            };
            out.push_str(&format!(" {option}{joint}{pattern}"));
        }
    }
    for (key, option) in [
        ("skip_hidden", "--skip-hidden"),
        ("cross_mounts", "--cross-mounts"),
        ("no_streams", "--no-streams"),
    ] {
        if on(key) {
            out.push(' ');
            out.push_str(option);
        }
    }
    if let Some(policy) = request.get("on_duplicate").and_then(Value::as_str) {
        out.push_str(&format!(" --on-duplicate {policy}"));
    }
    out.push_str(&format!(
        " --read-as auto --project {}{}",
        context.project, context.follow
    ));
    Some(out)
}

/// 给导入（或 `batch show`）的报告填上汇总与逐条回执。
pub(crate) fn fill(
    view: &Query<'_>,
    report: &mut ImportReport,
    context: &CommandContext<'_>,
) -> Result<(), SqlError> {
    if !recorded(view)? {
        return Ok(());
    }
    let batch = report.batch.batch_id.clone();
    let request = request_of(view, &batch)?;
    let requested = requested_of(request.as_ref());
    let documents = columns::batch_documents(view, &batch)?;
    let mut facts = Facts::load(view, &documents)?;
    let other = other_readings(view, &batch, requested)?;
    facts.measure(view, requested, &other)?;
    if requested.is_none() && other.is_empty() {
        return Ok(());
    }
    let mut totals = summary(view, &batch, requested, &facts, &other)?;
    totals.project = context.project.to_string();
    if requested == Some(ReadAs::Table) {
        // 退出的资料不回显路径：批次信息里已经不给导入根的，也不给带路径的命令。
        totals.undo_command = request
            .as_ref()
            .filter(|_| !report.batch.roots.is_empty())
            .and_then(|request| undo_command(request, context));
        if totals.undo_command.is_none() {
            let why = if report.batch.roots.is_empty() {
                no_command::HIDDEN
            } else {
                no_command::PATH
            };
            totals.undo_unavailable = Some(why.to_string());
        }
    }
    report.read_as = Some(totals);
    for item in &mut report.items {
        // 退出的资料不回显路径，也不给命令。
        if item.path.is_empty() {
            continue;
        }
        item.read_as = item_receipt(
            view,
            item,
            requested,
            &facts,
            &other,
            &report.batch.on_duplicate,
            context,
        )?;
    }
    Ok(())
}

/// 登记过处置的资料与它们关联（没有变化的取最近一代）的任务。
struct Facts {
    outcomes: BTreeMap<String, Fact>,
    /// 按表格读太大（或可能太大）的，按资料 ID。
    limits: BTreeMap<String, OverLimit>,
}

struct Fact {
    outcome: String,
    reading: Option<TaskReading>,
    /// 现在存着的选择是 `table`。
    table: bool,
}

impl Fact {
    /// 登记时读法没有变化，之后别处又改了选择：现在不是按这次的要求读。
    fn changed_since(&self, requested: ReadAs) -> bool {
        self.outcome == outcome::UNCHANGED && self.table != (requested == ReadAs::Table)
    }

    /// 因为人工处理过的实体留着，到现在还没改成这次要求的读法。
    fn waits_consent(&self, requested: ReadAs) -> bool {
        self.outcome == outcome::REGISTERED_ENTITIES && self.table != (requested == ReadAs::Table)
    }
}

impl Facts {
    fn load(view: &Query<'_>, documents: &[columns::BatchDocument]) -> Result<Self, SqlError> {
        let tasks: Vec<String> = documents
            .iter()
            .filter_map(|document| document.task.clone())
            .collect();
        let untasked: Vec<String> = documents
            .iter()
            .filter(|document| document.task.is_none())
            .map(|document| document.document.clone())
            .collect();
        let mut by_task = readings::of_tasks(view, &tasks)?;
        let mut latest = readings::latest_of(view, &untasked)?;
        let mut outcomes = BTreeMap::new();
        for found in documents {
            let reading = match &found.task {
                Some(task) => by_task.remove(task),
                None => latest.remove(&found.document),
            };
            outcomes.insert(
                found.document.clone(),
                Fact {
                    outcome: found.outcome.clone(),
                    reading,
                    table: found.table,
                },
            );
        }
        Ok(Self {
            outcomes,
            limits: BTreeMap::new(),
        })
    }

    /// 算出按表格读的里面哪些图谱放不下。建议“改按表格读”的那些还没有按表格读过，也按大小估，免得劝人改出问题来。
    fn measure(
        &mut self,
        view: &Query<'_>,
        requested: Option<ReadAs>,
        other: &BTreeMap<String, &'static str>,
    ) -> Result<(), SqlError> {
        let mut asked: BTreeMap<String, bool> = other
            .iter()
            .filter(|(_, why)| **why == reason::READ_AS_TEXT)
            .map(|(document, _)| (document.clone(), false))
            .collect();
        if requested == Some(ReadAs::Table) {
            for (document, fact) in &self.outcomes {
                if fact.waits_consent(ReadAs::Table) {
                    // 还没改，但确认之后就会按表格读：放不下要在确认之前说。
                    asked.insert(document.clone(), false);
                } else if let Some(parsed) = reads_table(fact.reading.as_ref(), fact.table) {
                    asked.insert(document.clone(), parsed);
                }
            }
        }
        let ids: Vec<String> = asked.keys().cloned().collect();
        let large = columns::large_sizes(view, &ids)?;
        let parsed: Vec<String> = large
            .keys()
            .filter(|document| asked[*document])
            .cloned()
            .collect();
        let settled = graph::settled_among(view, &parsed)?;
        for (document, bytes) in large {
            if settled.contains(&document) {
                continue;
            }
            if let Some(found) = graph::over_limit(view, &document, asked[&document], bytes)? {
                self.limits.insert(document, found);
            }
        }
        Ok(())
    }
}

/// 要不要按表格估大小：已经读成表格的为真，等着按表格读的为假，别的不用。
fn reads_table(reading: Option<&TaskReading>, chosen: bool) -> Option<bool> {
    match progress(ReadAs::Table, reading, chosen) {
        Progress::Applied => Some(true),
        Progress::Waiting => Some(false),
        Progress::NotTable | Progress::Replaced | Progress::Failed => None,
    }
}

/// 一份资料按表格读放不放得下；`parsed` 的意思同 [`reads_table`]。
fn document_limit(
    view: &Query<'_>,
    document: &str,
    parsed: Option<bool>,
) -> Result<Option<OverLimit>, SqlError> {
    let Some(parsed) = parsed else {
        return Ok(None);
    };
    match columns::large_sizes(view, &[document.to_string()])?.remove(document) {
        Some(bytes) => graph::over_limit(view, document, parsed, bytes),
        None => Ok(None),
    }
}

/// 关联任务按不按这次的要求读。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Progress {
    Waiting,
    Applied,
    NotTable,
    Replaced,
    Failed,
}

/// `chosen` 是现在存着的选择是不是 `table`。
fn progress(requested: ReadAs, reading: Option<&TaskReading>, chosen: bool) -> Progress {
    let table = requested == ReadAs::Table;
    let Some(reading) = reading else {
        return Progress::Replaced;
    };
    match reading.state {
        TaskState::Queued | TaskState::Running | TaskState::Blocked | TaskState::Held => {
            // 还没认领时又改了选择：同一个任务会按后一次的读。
            if chosen == table {
                Progress::Waiting
            } else {
                Progress::Replaced
            }
        }
        TaskState::Done => match &reading.published {
            Some(published) if published.table != table => Progress::Replaced,
            Some(published) if table && !published.is_table() => Progress::NotTable,
            Some(_) => Progress::Applied,
            None => Progress::Failed,
        },
        TaskState::Failed | TaskState::Unsupported => Progress::Failed,
        TaskState::Retired => Progress::Replaced,
    }
}

fn summary(
    view: &Query<'_>,
    batch: &str,
    requested: Option<ReadAs>,
    facts: &Facts,
    other: &BTreeMap<String, &'static str>,
) -> Result<ReadAsSummary, SqlError> {
    let mut out = ReadAsSummary {
        requested,
        existing_other_reading: other.len() as u64,
        ..ReadAsSummary::default()
    };
    let Some(requested) = requested else {
        return Ok(out);
    };
    for fact in facts.outcomes.values() {
        let reading = fact.reading.as_ref();
        match fact.outcome.as_str() {
            outcome::REGISTERED => {
                out.registered += 1;
                match progress(requested, reading, fact.table) {
                    Progress::Waiting => out.pending += 1,
                    Progress::Failed => out.failed += 1,
                    Progress::Replaced => out.replaced += 1,
                    Progress::NotTable => {}
                    Progress::Applied => {
                        if requested == ReadAs::Table {
                            out.parsed_as_table += 1;
                            if content_of(reading) == Some(TableContent::FirstColumnOnly) {
                                out.first_column_only += 1;
                            }
                        }
                    }
                }
            }
            outcome::UNCHANGED => {
                out.unchanged += 1;
                if fact.changed_since(requested) {
                    out.replaced += 1;
                } else if reading.is_some_and(|reading| reading.state == TaskState::Failed) {
                    out.previous_failed += 1;
                }
            }
            outcome::CONFLICT => out.conflicts += 1,
            _ if fact.waits_consent(requested) => out.registered_entities += 1,
            _ => {}
        }
    }
    for (document, limit) in &facts.limits {
        let done = facts
            .outcomes
            .get(document)
            .is_some_and(|fact| !fact.waits_consent(requested));
        if !done || other.contains_key(document) {
            continue;
        }
        if limit.certain {
            out.over_limit += 1;
        } else {
            out.over_limit_possible += 1;
        }
        out.over_limit_holding += u64::from(limit.holds_others);
    }
    out.inapplicable = columns::inapplicable_documents(view, batch)?;
    if requested == ReadAs::Table {
        out.archive_txt_not_inherited = columns::member_txt_provenances(view, batch)?;
        let archives = columns::archives(view, batch, ARCHIVE_EXTENSIONS)?;
        out.archives_pending = readings::latest_of(view, &archives)?
            .values()
            .filter(|reading| {
                matches!(
                    reading.state,
                    TaskState::Queued | TaskState::Running | TaskState::Blocked | TaskState::Held
                )
            })
            .count() as u64;
    }
    Ok(out)
}

fn content_of(reading: Option<&TaskReading>) -> Option<TableContent> {
    reading?.published.as_ref()?.content
}

/// 内容早已在库里、而读法与这次交来的不同的资料，连同固定原因。
fn other_readings(
    view: &Query<'_>,
    batch: &str,
    requested: Option<ReadAs>,
) -> Result<BTreeMap<String, &'static str>, SqlError> {
    let mut out = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let duplicates = columns::duplicate_readings(view, batch)?;
    let documents: Vec<String> = duplicates
        .iter()
        .map(|(document, ..)| document.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let naturals = read_as::natural_tables(view, &documents)?;
    for (document, path, outcome, chosen) in duplicates {
        let as_table = matches!(hint_of(&path).as_deref(), Some("csv" | "tsv"));
        if !seen.insert((document.clone(), as_table)) {
            continue;
        }
        let natural = naturals.get(&document).copied();
        let found = if as_table {
            // 以 .csv、.tsv 交来，库里那份既不是按扩展名、也不是按指定读成表格。
            (natural.is_none() && !chosen).then_some(reason::READ_AS_TEXT)
        } else if outcome.as_deref() == Some(outcome::UNCHANGED) {
            // 最早的出处是 .csv、.tsv，照旧；.tsv 与要求的“按表格读”本来就一样，不必提。
            match (natural, requested) {
                (Some("tsv"), Some(ReadAs::Table)) | (None, _) | (_, None) => None,
                (Some(_), Some(_)) => Some(reason::TABLE_BY_FILE_NAME),
            }
        } else {
            None
        };
        if let Some(found) = found {
            out.entry(document).or_insert(found);
        }
    }
    Ok(out)
}

fn item_receipt(
    view: &Query<'_>,
    item: &ImportItem,
    requested: Option<ReadAs>,
    facts: &Facts,
    other: &BTreeMap<String, &'static str>,
    on_duplicate: &str,
    context: &CommandContext<'_>,
) -> Result<Option<ItemReadAs>, SqlError> {
    let Some(document) = item.document_id.as_deref() else {
        return Ok(None);
    };
    let applicable = read_as::supports_name(&item.path);
    let known = facts.outcomes.get(document).filter(|_| applicable);
    let other = other.get(document).copied();
    let commands = Commands {
        view,
        item,
        document,
        on_duplicate,
        context,
    };
    let mut receipt = ItemReadAs {
        outcome: shown::INAPPLICABLE.to_string(),
        reason: None,
        generation: None,
        state: None,
        table_content: None,
        partial: false,
        over_limit: facts.limits.get(document).copied(),
        command: None,
        command_unavailable: None,
    };
    let (Some(fact), Some(requested)) = (known, requested) else {
        // 没有给选项，或选项对这个文件不起作用。
        match (other, requested) {
            (None, None) => return Ok(None),
            (Some(found), _) => {
                if requested.is_none() {
                    receipt.outcome = shown::EXISTING.to_string();
                }
                receipt.reason = Some(found.to_string());
                if found == reason::READ_AS_TEXT {
                    if read_as::eligible(view, document)? {
                        receipt.command = Some(commands.reparse(Some(ReadAs::Table)));
                    } else {
                        receipt.command_unavailable = Some(no_command::NOT_ELIGIBLE.to_string());
                    }
                }
            }
            (None, Some(_)) => receipt.reason = Some(reason::FILE_NAME.to_string()),
        }
        return Ok(Some(receipt));
    };
    let reading = &fact.reading;
    receipt.outcome.clone_from(&fact.outcome);
    if let Some(reading) = reading {
        receipt.generation = Some(reading.generation);
        receipt.state = Some(reading.state.as_str().to_string());
    }
    let mut revise = None;
    match fact.outcome.as_str() {
        outcome::CONFLICT => {
            receipt.reason = Some(reason::PARSING.to_string());
            revise = Some(requested);
        }
        outcome::REGISTERED_ENTITIES => {
            // 后来已经确认改过的不再提。
            if fact.waits_consent(requested) {
                receipt.reason = Some(reason::REGISTERED_ENTITIES.to_string());
                revise = Some(requested);
            }
        }
        outcome::UNCHANGED => {
            receipt.reason = other.map(str::to_string);
            if other.is_none() && fact.changed_since(requested) {
                receipt.reason = Some(reason::REPLACED.to_string());
                revise = Some(requested);
            } else if reading
                .as_ref()
                .is_some_and(|reading| reading.state == TaskState::Failed)
            {
                receipt.command = Some(commands.reparse(None));
            }
        }
        _ => match progress(requested, reading.as_ref(), fact.table) {
            Progress::Waiting => {
                if reading
                    .as_ref()
                    .is_some_and(|reading| reading.state == TaskState::Held)
                {
                    receipt.command = Some(format!(
                        "clairmap parse run --resume-held {document} --project {}",
                        context.project
                    ));
                }
            }
            Progress::Failed => receipt.command = Some(commands.reparse(None)),
            Progress::Replaced => {
                receipt.reason = Some(reason::REPLACED.to_string());
                revise = Some(requested);
            }
            Progress::NotTable => receipt.reason = Some(reason::NOT_TABLE.to_string()),
            Progress::Applied => {
                if let Some(published) = reading
                    .as_ref()
                    .and_then(|reading| reading.published.as_ref())
                {
                    receipt.table_content = published.content;
                    receipt.partial = published.partial && published.content.is_some();
                    if published.content == Some(TableContent::FirstColumnOnly) {
                        revise = Some(ReadAs::Auto);
                    }
                }
            }
        },
    }
    if receipt.over_limit.is_some() && receipt.command.is_none() && revise.is_none() {
        revise = Some(ReadAs::Auto);
    }
    if let Some(read_as) = revise {
        receipt.command = commands.revise(read_as)?;
        if receipt.command.is_none() {
            receipt.command_unavailable = Some(no_command::PATH.to_string());
        }
    }
    Ok(Some(receipt))
}

/// 照抄就能用的命令。
struct Commands<'a> {
    view: &'a Query<'a>,
    item: &'a ImportItem,
    document: &'a str,
    on_duplicate: &'a str,
    context: &'a CommandContext<'a>,
}

impl Commands<'_> {
    /// 对这份资料改读法：有适用出处的逐份重解析；没有的（文件名符合，但按“只提醒”没有留下出处）用这次的文件重新导入。
    fn revise(&self, read_as: ReadAs) -> Result<Option<String>, SqlError> {
        if read_as::eligible(self.view, self.document)? {
            return Ok(Some(self.reparse(Some(read_as))));
        }
        if self.item.path_lossy {
            return Ok(None);
        }
        Ok(quoted(&self.item.path).map(|path| {
            format!(
                "clairmap import {path} --read-as {} --project {} --on-duplicate {}{}",
                read_as.as_str(),
                self.context.project,
                self.on_duplicate,
                self.context.follow
            )
        }))
    }

    fn reparse(&self, read_as: Option<ReadAs>) -> String {
        let option = read_as
            .map(|value| format!(" --read-as {}", value.as_str()))
            .unwrap_or_default();
        format!(
            "clairmap doc reparse {}{option} --project {}",
            self.document, self.context.project
        )
    }
}

/// 路径写成一个命令行参数；含控制字符等不能照抄的、原名不是合法文字而存的是替换过的、不是磁盘路径的，不给命令。
fn quoted(path: &str) -> Option<String> {
    if path.starts_with("mcp-upload://")
        || path.contains(char::REPLACEMENT_CHARACTER)
        || crate::text::safe_display(path) != path
    {
        return None;
    }
    if cfg!(windows) {
        quoted_windows(path)
    } else {
        Some(format!("'{}'", path.replace('\'', r"'\''")))
    }
}

/// 不知道用户会贴进 cmd 还是 PowerShell，只给两边都原样传到的写法。路径可能是别人起的名字，引号一断后面的就成了命令，
/// 所以有这些字符就不给：双引号与弯的双引号（PowerShell 都当双引号），以及双引号里照样展开的 `$`、反引号与 `%`。
#[cfg_attr(not(windows), allow(dead_code))]
fn quoted_windows(path: &str) -> Option<String> {
    if path.contains(['"', '\u{201c}', '\u{201d}', '\u{201e}', '$', '`', '%']) {
        return None;
    }
    // 结尾的反斜杠会把右引号变成普通字符。目录去掉它意思不变；盘符根去掉就成了“该盘的当前目录”，补一个点。
    let trimmed = path.trim_end_matches('\\');
    if trimmed.len() == path.len() {
        return Some(format!("\"{path}\""));
    }
    if trimmed.is_empty() || trimmed.starts_with(r"\\?\") {
        return None;
    }
    let dot = if trimmed.ends_with(':') { r"\." } else { "" };
    Some(format!("\"{trimmed}{dot}\""))
}

/// `doc show` 的读法一节。随手记等不能指定、也没有已存选择的资料照样给出 `eligible = false`。
pub(crate) fn document(
    view: &Query<'_>,
    project: &str,
    document: &str,
) -> Result<Option<DocReadAs>, SqlError> {
    if !recorded(view)? {
        return Ok(None);
    }
    let table = columns::chosen_table(view, document)?;
    let current = readings::current(view, document)?;
    let wanted = read_as::reads_as_table(view, document)?;
    // 还没生效：最近一代没有成功，而它要用的读法与生效结果不同（或还没有结果）。
    let changed = match &current {
        Some(current) => current.table != wanted,
        None => wanted,
    };
    let waiting = if changed {
        readings::latest(view, document)?
            .filter(|reading| !matches!(reading.state, TaskState::Done | TaskState::Retired))
            .map(|reading| reading.state.as_str().to_string())
    } else {
        None
    };
    let applied = current.as_ref().is_some_and(readings::Published::is_table);
    let by_file_name = table && read_as::natural_table(view, document)?.is_some();
    let reads = if applied && wanted {
        Some(true)
    } else {
        (wanted && waiting.is_some()).then_some(false)
    };
    Ok(Some(DocReadAs {
        project: project.to_string(),
        eligible: read_as::eligible(view, document)?,
        choice: table.then_some(ReadAs::Table),
        reason: by_file_name.then(|| reason::TABLE_BY_FILE_NAME.to_string()),
        applied,
        generation: current.as_ref().map(|current| current.generation),
        table_content: current.as_ref().and_then(|current| current.content),
        partial: applied && current.as_ref().is_some_and(|current| current.partial),
        over_limit: document_limit(view, document, reads)?,
        waiting,
    }))
}

/// `doc reparse` 的回执：登记的目标代次现在到了哪一步、是不是按这次明写的读法读的。
pub(crate) fn reparse_receipt(
    view: &Query<'_>,
    project: &str,
    document: &str,
    requested: Option<ReadAs>,
    generation: u32,
    reused: bool,
) -> Result<ParseRunReadAs, SqlError> {
    let mut receipt = ParseRunReadAs {
        project: project.to_string(),
        document_id: document.to_string(),
        requested,
        registered: true,
        generation: Some(generation),
        reused,
        state: None,
        applied: false,
        reason: None,
        detected: None,
        table_content: None,
        partial: false,
        over_limit: None,
    };
    let reading = readings::of_generation(view, document, generation)?;
    if requested == Some(ReadAs::Table) && read_as::natural_table(view, document)?.is_some() {
        // 最早的出处是 .csv、.tsv：选择记下了，读法照旧，不是被谁替换。
        receipt.reason = Some(reason::TABLE_BY_FILE_NAME.to_string());
    } else if let Some(requested) = requested {
        let chosen = columns::chosen_table(view, document)?;
        match progress(requested, reading.as_ref(), chosen) {
            Progress::Applied => receipt.applied = true,
            Progress::NotTable => receipt.reason = Some(reason::NOT_TABLE.to_string()),
            Progress::Replaced => receipt.reason = Some(reason::REPLACED.to_string()),
            Progress::Waiting | Progress::Failed => {}
        }
        if requested == ReadAs::Table {
            receipt.over_limit =
                document_limit(view, document, reads_table(reading.as_ref(), chosen))?;
        }
    }
    if let Some(reading) = reading {
        receipt.state = Some(reading.state.as_str().to_string());
        if let Some(published) = reading.published {
            receipt.partial = published.partial && published.content.is_some();
            receipt.table_content = published.content;
            receipt.detected = published.detected;
        }
    }
    Ok(receipt)
}

#[cfg(test)]
mod tests {
    use super::quoted_windows;

    // REQ: ING-001（D201：回执里的命令照抄就能用；资料文件名不能断开引号变成别的命令）
    #[test]
    fn ing_001_windows_paths_are_quoted_only_when_both_shells_keep_them() {
        let same = |path: &str| assert_eq!(quoted_windows(path), Some(format!("\"{path}\"")));
        same(r"D:\资料 甲\账号 & 清单; it's ‘旧’ (1).txt");
        same("*.txt");
        for (path, expected) in [
            (r"D:\资料 甲\", r#""D:\资料 甲""#),
            (r"D:\", r#""D:\.""#),
            (r"\\srv\share\", r#""\\srv\share""#),
        ] {
            assert_eq!(quoted_windows(path).as_deref(), Some(expected));
        }
        for path in [
            "D:\\资料\\“账号”导出",
            "D:\\a”; calc; “.txt",
            "D:\\a„b.txt",
            "D:\\a\"b.txt",
            "D:\\$(calc).txt",
            "D:\\a`b.txt",
            "D:\\%PATH%.txt",
            r"\\?\D:\",
            r"\",
        ] {
            assert_eq!(quoted_windows(path), None, "{path}");
        }
    }
}
