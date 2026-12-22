//! 注册表的问答只读入口。会话在可信核心内固定项目，模型只交广告过的名称和 JSON 参数。

pub(super) mod input;
mod project;
mod table;
#[cfg(test)]
mod tests;
mod views;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, atomic::AtomicBool};
use std::time::{Duration, Instant};

use clairmap_contracts::cli::{CommandAdvice, ErrorCode};
use clairmap_contracts::location::{LocateWindow, SourceLocation};
use clairmap_contracts::qa_cmd::{QaAbout, QaGap, QaSourceKind};
use clairmap_contracts::search::SearchExcerpt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{CommandError, CommandSpec, Handler, registry};
use crate::Engine;
use crate::infra::ids::uuid_v7;

pub(super) use project::Snapshot;
pub(super) use views::{
    DOC_LOCATE, DOC_SHOW, ENTITY_LIST, ENTITY_SHOW, PROJECT_TEXT, RELATION_LIST, RELATION_SHOW,
    SEARCH_QUERY,
};

const READ_BYTES: usize = 32 * 1024;
const SCAN_BYTES: usize = 256 * 1024;
const SENT_BYTES: usize = 8 * 1024;
const READ_ROWS: usize = 512;
const ROW_LIMIT: u64 = 8;
const DEFAULT_ROWS: u64 = 4;
const TIME_LIMIT: Duration = Duration::from_secs(10);

type ReadFn = fn(&Snapshot<'_>, Value) -> Result<Page, CommandError>;

#[derive(Clone, Copy)]
pub(super) struct ReadView {
    pub(super) fields: &'static [&'static str],
    pub(super) read: ReadFn,
}

#[derive(Clone, Serialize)]
pub(crate) struct Evidence {
    pub(crate) source_type: QaSourceKind,
    pub(crate) object_id: String,
    pub(crate) location: SourceLocation,
    pub(crate) excerpt: SearchExcerpt,
    pub(crate) citable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) object: Option<Value>,
    #[serde(skip)]
    pub(crate) mention: Option<MentionProof>,
    #[serde(skip)]
    row_locations: Vec<SourceLocation>,
    #[serde(skip)]
    window_spans: Vec<(SourceLocation, std::ops::Range<usize>)>,
    #[serde(skip)]
    data_revision: Option<u64>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct MentionProof {
    pub(crate) id: String,
    pub(crate) revision: clairmap_contracts::location::EvidenceRevision,
}

/// 只保留授权与原值定位所需的版本，不保留展示窗口。
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Proof {
    pub(crate) source_type: QaSourceKind,
    pub(crate) object_id: String,
    pub(crate) location: Option<SourceLocation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) row_locations: Vec<SourceLocation>,
    pub(crate) mention: Option<MentionProof>,
    pub(crate) document_epoch: Option<clairmap_contracts::location::EvidenceRevision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) data_revision: Option<u64>,
}

pub(crate) struct PreparedAbout {
    pub(crate) notices: Vec<CommandAdvice>,
    pub(crate) proof: Proof,
    pub(crate) selected_text: Option<String>,
}

impl Evidence {
    pub(crate) fn proof(&self) -> Proof {
        Proof {
            source_type: self.source_type,
            object_id: self.object_id.clone(),
            location: Some(self.location.clone()),
            row_locations: self.row_locations.clone(),
            mention: self.mention.clone(),
            document_epoch: None,
            data_revision: self.data_revision,
        }
    }
    fn new(
        source_type: QaSourceKind,
        object_id: String,
        location: SourceLocation,
        excerpt: SearchExcerpt,
    ) -> Self {
        let citable = match &location {
            SourceLocation::Block { range, .. }
            | SourceLocation::Provenance { range, .. }
            | SourceLocation::Note { range, .. } => {
                range.is_some_and(|range| excerpt.start <= range.start && range.end <= excerpt.end)
            }
        };
        Self {
            source_type,
            object_id,
            location,
            excerpt,
            citable,
            object: None,
            mention: None,
            row_locations: Vec::new(),
            window_spans: Vec::new(),
            data_revision: None,
        }
    }
}

#[derive(Default)]
pub(super) struct Page {
    pub(super) notices: Vec<CommandAdvice>,
    pub(super) rows: Vec<Evidence>,
    pub(super) gaps: Vec<QaGap>,
    pub(super) truncated: bool,
    pub(super) more: Option<bool>,
    pub(super) cursor: Option<String>,
}

impl Page {
    fn mark_gap(&mut self, gap: QaGap) {
        if !self.gaps.contains(&gap) {
            self.gaps.push(gap);
        }
    }
}

#[derive(Serialize)]
pub(crate) struct Tool {
    pub(crate) name: String,
    pub(crate) description: &'static str,
    pub(crate) parameters: Value,
}

pub(crate) struct Tools {
    scope: project::Target,
    cursors: BTreeMap<String, Cursor>,
    tools: BTreeMap<String, (Tool, &'static CommandSpec)>,
    windows: BTreeMap<String, Vec<std::ops::Range<usize>>>,
    checked: RefCell<CheckedProofs>,
}

#[derive(Default)]
struct CheckedProofs {
    revision: (u64, u64),
    keys: BTreeSet<String>,
}

pub(crate) fn proof_key(proof: &Proof) -> Result<String, CommandError> {
    let mut value = serde_json::to_value(proof).map_err(|_| invalid_registry())?;
    value.sort_all_objects();
    Ok(value.to_string())
}

fn evidence_revision(snap: &Snapshot<'_>) -> Result<(u64, u64), CommandError> {
    let read = |view| {
        crate::modules::audit::qa_data_revision(view)
            .map_err(|error| super::search::fixed_error(error.into()))
    };
    Ok((read(snap.view)?, read(snap.global)?))
}

struct Cursor {
    tool: String,
    selector: Value,
    inner: String,
}

pub(crate) struct Delivery {
    pub(crate) notices: Vec<CommandAdvice>,
    /// 只用于配对的工具结果。调用者先审计准入，再进入模型请求。
    pub(crate) json: Vec<u8>,
    pub(crate) evidence: Vec<Evidence>,
    pub(crate) bytes_read: usize,
    pub(crate) truncated: bool,
    pub(crate) gaps: Vec<QaGap>,
    cursor_delivered: bool,
}

impl Tools {
    /// 调用方在开轮时按其授权提供完整项目 ID。
    pub(crate) fn new(engine: &Engine, project: &str) -> Result<Self, CommandError> {
        if !matches!(
            engine.via,
            clairmap_contracts::audit::Via::Cli | clairmap_contracts::audit::Via::Gui
        ) {
            return Err(CommandError::new(ErrorCode::Denied, "此入口未开放问答工具"));
        }
        let scope = project::Target::open(engine, project)?;
        let mut tools = BTreeMap::new();
        for spec in registry()
            .iter()
            .filter(|spec| spec.qa_read_view().is_some())
        {
            let tool = definition(spec)?;
            if tools.insert(tool.name.clone(), (tool, spec)).is_some() {
                return Err(invalid_registry());
            }
        }
        Ok(Self {
            scope,
            cursors: BTreeMap::new(),
            tools,
            windows: BTreeMap::new(),
            checked: RefCell::default(),
        })
    }

    pub(crate) fn advertised(&self) -> impl Iterator<Item = &Tool> {
        self.tools.values().map(|(tool, _)| tool)
    }

    pub(crate) fn registered_name(&self, name: &str) -> Option<&'static str> {
        self.tools.get(name).map(|(_, spec)| spec.name)
    }

    pub(crate) fn about(
        &self,
        about: &QaAbout,
        deadline: Instant,
        cancelled: Arc<AtomicBool>,
    ) -> Result<Option<PreparedAbout>, CommandError> {
        self.scope.inspect(
            deadline.min(Instant::now() + TIME_LIMIT),
            cancelled,
            READ_ROWS,
            SCAN_BYTES,
            |snap| views::about(snap, about),
        )
    }

    pub(crate) fn citation_windows(
        &self,
        proof: &Proof,
        deadline: Instant,
    ) -> Result<Option<Vec<LocateWindow>>, CommandError> {
        self.scope.inspect(
            deadline.min(Instant::now() + TIME_LIMIT),
            Arc::new(AtomicBool::new(false)),
            READ_ROWS,
            SCAN_BYTES,
            |snap| views::verified_windows(snap, proof),
        )
    }

    /// 开轮一次读取一轮历史的依赖。只物化已引用的正文，其余依赖仍要通过同一快照的授权复核。
    pub(crate) fn history_windows(
        &self,
        evidence: &[(&Proof, bool)],
        deadline: Instant,
        cancelled: Arc<AtomicBool>,
    ) -> Result<Option<Vec<Option<Vec<LocateWindow>>>>, CommandError> {
        self.scope
            .inspect(deadline, cancelled, READ_ROWS * 4, SCAN_BYTES, |snap| {
                let revision = evidence_revision(snap)?;
                let mut checked = self.checked.borrow_mut();
                checked.advance(revision);
                let mut windows = Vec::with_capacity(evidence.len());
                for &(row, cited) in evidence {
                    let key = proof_key(row)?;
                    let window = if cited {
                        let Some(window) = views::verified_windows(snap, row)? else {
                            return Ok(None);
                        };
                        Some(window)
                    } else {
                        if !checked.keys.contains(&key) && !views::still_available(snap, row)? {
                            return Ok(None);
                        }
                        None
                    };
                    checked.keys.insert(key);
                    windows.push(window);
                }
                Ok(Some(windows))
            })
    }

    pub(crate) fn execute(
        &mut self,
        name: &str,
        raw: &[u8],
        deadline: Instant,
        cancelled: Arc<AtomicBool>,
        remaining_read: usize,
        remaining_send: usize,
    ) -> Result<Delivery, CommandError> {
        let Some((tool, spec)) = self.tools.get(name) else {
            return Err(CommandError::new(ErrorCode::Denied, "未登记此问答工具"));
        };
        let view = spec.qa_read_view().ok_or_else(invalid_registry)?;
        let mut params = input::strict_object(raw)?;
        if !input::matches(&tool.parameters, &Value::Object(params.clone())) {
            return Err(invalid_input());
        }
        let cursor = params.remove("cursor");
        // 数值与缺省值固定后再绑定选择器，不因键序而变。
        if tool.parameters["properties"].get("limit").is_some() {
            params.entry("limit").or_insert(json!(DEFAULT_ROWS));
        }
        let mut selector = Value::Object(params.clone());
        selector.sort_all_objects();
        if let Some(token) = cursor.as_ref().and_then(Value::as_str) {
            let issued = self
                .cursors
                .get(token)
                .filter(|issued| issued.tool == name && issued.selector == selector)
                .ok_or_else(invalid_input)?;
            params.insert("cursor".into(), json!(issued.inner));
        }
        let deadline = deadline.min(Instant::now() + TIME_LIMIT);
        let mut page = self
            .scope
            .read(deadline, cancelled, READ_ROWS, SCAN_BYTES, |snap| {
                (view.read)(snap, Value::Object(params))
            })?;
        let bytes_read = self.charge_windows(&mut page, remaining_read.min(READ_BYTES))?;
        let limit = remaining_send.min(SENT_BYTES);
        let issued = page.cursor.take().map(|inner| Cursor {
            tool: name.to_owned(),
            selector,
            inner,
        });
        let token = issued
            .as_ref()
            .map(|_| uuid_v7().map_err(|_| invalid_registry()))
            .transpose()?;
        let delivery = project::encode(page, token.as_deref(), limit, bytes_read)?;
        if let (Some(token), Some(issued)) = (token, issued)
            && delivery.cursor_delivered
        {
            self.cursors.insert(token, issued);
        }
        Ok(delivery)
    }

    fn charge_windows(&mut self, page: &mut Page, limit: usize) -> Result<usize, CommandError> {
        let mut charged = 0;
        for (index, row) in page.rows.iter().enumerate() {
            let mut updated = std::collections::HashMap::new();
            let mut row_bytes = 0;
            let primary = (row.location.clone(), row.excerpt.start..row.excerpt.end);
            let spans = if row.window_spans.is_empty() {
                std::slice::from_ref(&primary)
            } else {
                &row.window_spans
            };
            for (anchor, span) in spans {
                let mut location = serde_json::to_value(anchor).map_err(|_| invalid_registry())?;
                let fields = location.as_object_mut().ok_or_else(invalid_registry)?;
                fields.remove("range");
                fields.remove("locator");
                fields.remove("block_seq");
                location.sort_all_objects();
                let key = location.to_string();
                let ranges = updated
                    .entry(key.clone())
                    .or_insert_with(|| self.windows.get(&key).cloned().unwrap_or_default());
                let overlap: usize = ranges
                    .iter()
                    .map(|old| {
                        span.end
                            .min(old.end)
                            .saturating_sub(span.start.max(old.start))
                    })
                    .sum();
                let bytes = span.len() - overlap;
                row_bytes += bytes;
                if bytes != 0 {
                    let mut span = span.clone();
                    ranges.retain(|old| {
                        if old.end < span.start || old.start > span.end {
                            true
                        } else {
                            span.start = span.start.min(old.start);
                            span.end = span.end.max(old.end);
                            false
                        }
                    });
                    ranges.push(span);
                    ranges.sort_by_key(|range| range.start);
                }
            }
            if row_bytes > limit - charged {
                page.rows.truncate(index);
                page.truncated = true;
                page.more = Some(true);
                page.cursor = None;
                page.mark_gap(QaGap::BudgetExceeded);
                break;
            }
            charged += row_bytes;
            self.windows.extend(updated);
        }
        Ok(charged)
    }

    #[cfg(test)]
    pub(crate) fn recheck(
        &self,
        evidence: &[Evidence],
        deadline: Instant,
        cancelled: Arc<AtomicBool>,
    ) -> Result<bool, CommandError> {
        self.check_proofs(
            &evidence.iter().map(Evidence::proof).collect::<Vec<_>>(),
            deadline,
            cancelled,
        )
    }

    pub(crate) fn check_proofs(
        &self,
        evidence: &[Proof],
        deadline: Instant,
        cancelled: Arc<AtomicBool>,
    ) -> Result<bool, CommandError> {
        self.proof_revision(evidence, deadline, cancelled)
            .map(|revision| revision.is_some())
    }

    pub(crate) fn proof_revision(
        &self,
        evidence: &[Proof],
        deadline: Instant,
        cancelled: Arc<AtomicBool>,
    ) -> Result<Option<u64>, CommandError> {
        self.scope.inspect(
            deadline.min(Instant::now() + TIME_LIMIT),
            cancelled,
            READ_ROWS * 4,
            SCAN_BYTES,
            |snap| {
                let revision = evidence_revision(snap)?;
                let mut checked = self.checked.borrow_mut();
                checked.advance(revision);
                for row in evidence {
                    let key = proof_key(row)?;
                    if checked.keys.contains(&key) {
                        continue;
                    }
                    if !views::still_available(snap, row)? {
                        return Ok(None);
                    }
                    checked.keys.insert(key);
                }
                Ok(Some(revision.0))
            },
        )
    }
}

impl CheckedProofs {
    fn advance(&mut self, revision: (u64, u64)) {
        if self.revision != revision {
            self.keys.clear();
            self.revision = revision;
        }
    }
}

fn invalid_registry() -> CommandError {
    CommandError::new(ErrorCode::Internal, "问答工具登记不一致")
}

pub(super) fn invalid_input() -> CommandError {
    CommandError::usage("问答工具参数无效")
}

fn definition(spec: &CommandSpec) -> Result<Tool, CommandError> {
    let view = spec.qa_read_view().ok_or_else(invalid_registry)?;
    // 问答工具名从规范命令名派生，外部 MCP 别名由各自的入口决定。
    let name = spec.name.replace('.', "_");
    let contract = spec
        .params
        .and_then(clairmap_contracts::find_contract)
        .ok_or_else(invalid_registry)?;
    let mut schema = contract.schema();
    let props = schema["properties"]
        .as_object_mut()
        .ok_or_else(invalid_registry)?;
    const FORBIDDEN: &[&str] = &[
        "project",
        "yes",
        "reveal",
        "all_projects",
        "stdin",
        "path",
        "paths",
        "mask",
        "include_retired",
        "json",
        "quiet",
        "from_clipboard",
        "password",
        "key_dir",
        "data_dir",
    ];
    if view
        .fields
        .iter()
        .any(|field| FORBIDDEN.contains(field) || !props.contains_key(*field))
    {
        return Err(invalid_registry());
    }
    props.retain(|field, _| view.fields.contains(&field.as_str()));
    if let Some(limit) = props.get_mut("limit") {
        *limit = json!({"type":"integer", "minimum":1, "maximum":ROW_LIMIT});
    }
    if let Some(cursor) = props.get_mut("cursor") {
        *cursor = json!({"type":"string", "maxLength":36});
    }
    schema["additionalProperties"] = json!(false);
    strip_annotations(&mut schema);
    Ok(Tool {
        name,
        description: spec.summary,
        parameters: schema,
    })
}

// 省掉模型无需处理的注释，保留登记契约的校验条件。
fn strip_annotations(schema: &mut Value) {
    let Some(object) = schema.as_object_mut() else {
        return;
    };
    for key in [
        "title",
        "description",
        "$schema",
        "$id",
        "default",
        "format",
        "x-untrusted",
    ] {
        object.remove(key);
    }
    for key in ["properties", "$defs"] {
        if let Some(fields) = object.get_mut(key).and_then(Value::as_object_mut) {
            fields.values_mut().for_each(strip_annotations);
        }
    }
    for key in ["oneOf", "anyOf", "allOf"] {
        if let Some(items) = object.get_mut(key).and_then(Value::as_array_mut) {
            items.iter_mut().for_each(strip_annotations);
        }
    }
    for key in ["items", "not", "additionalProperties"] {
        if let Some(item) = object.get_mut(key) {
            strip_annotations(item);
        }
    }
    // 本体类型原来为逐项附文案的 oneOf。文案裁掉后转成等价的字符串枚举，
    // 省下较小模型的工具上下文，保留同一组允许值。
    if object.len() == 1
        && let Some(items) = object.get("oneOf").and_then(Value::as_array)
        && !items.is_empty()
        && let Some(values) = items
            .iter()
            .map(|item| {
                let fields = item.as_object()?;
                if fields.len() == 2 && fields.get("type")?.as_str()? == "string" {
                    fields.get("const")?.as_str()
                } else {
                    None
                }
            })
            .collect::<Option<BTreeSet<_>>>()
        && values.len() == items.len()
    {
        let values = values
            .into_iter()
            .map(|value| Value::String(value.to_owned()))
            .collect();
        object.remove("oneOf");
        object.insert("enum".to_owned(), Value::Array(values));
    }
}

pub(super) fn validate_registry(specs: &[CommandSpec], problems: &mut Vec<String>) {
    let mut names = BTreeSet::new();
    for spec in specs {
        let Handler::Engine(handler) = &spec.handler else {
            continue;
        };
        if handler.qa_view.is_none() {
            continue;
        }
        match definition(spec) {
            Ok(tool) if names.insert(tool.name.clone()) => {}
            _ => problems.push(format!("命令 {} 的问答读视图或工具名无效", spec.name)),
        }
    }
}
