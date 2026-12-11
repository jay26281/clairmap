//! 注册表的问答只读入口。会话在可信核心内固定项目，模型只交广告过的名称和 JSON 参数。

pub(super) mod input;
mod project;
#[cfg(test)]
mod tests;
mod views;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, atomic::AtomicBool};
use std::time::{Duration, Instant};

use clairmap_contracts::cli::ErrorCode;
use clairmap_contracts::location::{LocateWindow, SourceLocation};
use clairmap_contracts::qa_cmd::{QaAbout, QaGap, QaSourceKind};
use clairmap_contracts::search::SearchExcerpt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{CommandError, CommandSpec, Handler, registry};
use crate::Engine;
use crate::infra::ids::uuid_v7;

pub(super) use project::{Snapshot, project_text_command};
pub(super) use views::{
    DOC_LOCATE, ENTITY_SHOW, PROJECT_TEXT, RELATION_LIST, RELATION_SHOW, SEARCH_QUERY,
};

const READ_BYTES: usize = 32 * 1024;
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
    pub(crate) mention: Option<MentionProof>,
    pub(crate) document_epoch: Option<clairmap_contracts::location::EvidenceRevision>,
}

impl Evidence {
    pub(crate) fn proof(&self) -> Proof {
        Proof {
            source_type: self.source_type,
            object_id: self.object_id.clone(),
            location: Some(self.location.clone()),
            mention: self.mention.clone(),
            document_epoch: None,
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
        }
    }
}

#[derive(Default)]
pub(super) struct Page {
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
}

struct Cursor {
    tool: String,
    selector: Value,
    inner: String,
}

pub(crate) struct Delivery {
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
    ) -> Result<Option<Proof>, CommandError> {
        self.scope.inspect(
            deadline.min(Instant::now() + TIME_LIMIT),
            cancelled,
            READ_ROWS,
            READ_BYTES,
            |snap| views::about(snap, about),
        )
    }

    pub(crate) fn citation_window(
        &self,
        proof: &Proof,
        deadline: Instant,
    ) -> Result<Option<LocateWindow>, CommandError> {
        self.scope.inspect(
            deadline.min(Instant::now() + TIME_LIMIT),
            Arc::new(AtomicBool::new(false)),
            READ_ROWS,
            READ_BYTES,
            |snap| {
                Ok(views::verified_location(snap, proof)?
                    .and_then(|location| location.windows.into_iter().next()))
            },
        )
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
        let (mut page, bytes_read) = self.scope.read(
            deadline,
            cancelled,
            READ_ROWS,
            remaining_read.min(READ_BYTES),
            |snap| (view.read)(snap, Value::Object(params)),
        )?;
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
            READ_BYTES * 4,
            |snap| {
                for row in evidence {
                    if !views::still_available(snap, row)? {
                        return Ok(None);
                    }
                }
                crate::modules::audit::qa_data_revision(snap.view)
                    .map(Some)
                    .map_err(|error| super::search::fixed_error(error.into()))
            },
        )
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
    let name = spec.derived_mcp_name();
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
    for key in ["title", "description", "$schema", "$id", "x-untrusted"] {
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
