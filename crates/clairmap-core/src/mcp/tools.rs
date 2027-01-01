//! 注册表工具、项目授权、导入任务与交付审计。

use std::collections::VecDeque;
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use base64::prelude::{BASE64_STANDARD, Engine as _};
use clairmap_contracts::audit::{AuditAction, Outcome, Via};
use clairmap_contracts::cli::{CommandAdvice, ErrorCode};
use clairmap_contracts::ingest::{ImportParams, ImportReport};
use clairmap_contracts::llm_cmd::{
    MODEL_DICTIONARY_CLEAR_UNKNOWN_EFFECT, MODEL_DICTIONARY_REANALYSIS,
};
use clairmap_contracts::mcp::{
    McpClientConfig, McpJobAccepted, McpJobState, McpJobStatus, McpPipelineStatus, McpToolOutput,
    McpUpload,
};
use clairmap_contracts::pipeline::PipelineUntil;
use serde::Serialize;
use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use crate::commands::{self, CommandSpec, Effect, Scope};
use crate::infra::db::{AuditDetail, OpSpec};
use crate::infra::ids::{is_uuid_v7, uuid_v7};
use crate::modules::{ingest, project, rsk};
use crate::{CommandError, Engine, ProgressEvent, runtime};

const IMPORT: &str = "ingest_path";
const STATUS: &str = "job_status";
const MAX_UPLOAD: usize = 1024 * 1024;
const MAX_REPORT_ITEMS: u32 = 100;
const KEEP_JOBS: usize = 16;

fn specs() -> impl Iterator<Item = (String, &'static CommandSpec)> {
    commands::registry()
        .iter()
        .filter_map(|spec| spec.published_mcp_tool().map(|name| (name, spec)))
}

fn registered(name: &str) -> Option<(String, &'static CommandSpec)> {
    specs().find(|(registered, _)| *registered == name)
}

pub(super) fn valid_call(params: &Value) -> bool {
    params["name"].as_str().and_then(registered).is_some()
        && params.get("arguments").is_none_or(Value::is_object)
}

fn schema(name: &str) -> Value {
    clairmap_contracts::find_contract(name)
        .expect("MCP 契约已登记")
        .schema()
}

/// 将 Schema 移到子位置时，保留内部引用的目标。
fn embed(schema: &mut Value, prefix: &str) {
    match schema {
        Value::Object(fields) => {
            fields.remove("$schema");
            if let Some(Value::String(reference)) = fields.get_mut("$ref")
                && let Some(suffix) = reference.strip_prefix("#/")
            {
                *reference = format!("#{prefix}/{suffix}");
            }
            for value in fields.values_mut() {
                embed(value, prefix);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|value| embed(value, prefix)),
        _ => {}
    }
}

fn require_project(schema: &mut Value) {
    schema["properties"]["project"] = json!({
        "type": "string",
        "description": "list_projects 返回的完整项目 ID"
    });
    let required = schema
        .as_object_mut()
        .expect("对象 Schema")
        .entry("required")
        .or_insert_with(|| json!([]));
    required
        .as_array_mut()
        .expect("required 是数组")
        .push(json!("project"));
}

pub(super) fn list() -> Value {
    let mut tools = Vec::new();
    for (name, spec) in specs() {
        let mut input = schema(spec.params.expect("已登记命令的参数"));
        if spec.scope == Scope::Project {
            require_project(&mut input);
        }
        let (output, description) = match name.as_str() {
            IMPORT => {
                let mut upload = schema("mcp.upload");
                require_project(&mut upload);
                embed(&mut input, "/$defs/pathImport");
                embed(&mut upload, "/$defs/upload");
                let properties: Map<_, _> = [&input, &upload]
                    .into_iter()
                    .flat_map(|branch| branch["properties"].as_object().into_iter().flatten())
                    .map(|(name, schema)| (name.to_owned(), schema.to_owned()))
                    .collect();
                input = json!({
                    "type": "object",
                    "properties": properties,
                    "required": ["project"],
                    "oneOf": [{"$ref": "#/$defs/pathImport"}, {"$ref": "#/$defs/upload"}],
                    "$defs": {"pathImport": input, "upload": upload}
                });
                (
                    "mcp.job-accepted",
                    "提交允许目录内的路径或一份小文件，返回供 job_status 查询的任务 ID",
                )
            }
            STATUS => {
                input["properties"]["job_id"] =
                    schema("mcp.job-selector")["properties"]["job_id"].clone();
                (
                    "mcp.pipeline-status",
                    "查看流水线进度，可按任务 ID 查看本次导入的报告",
                )
            }
            "llm_dictionary_revoke_unknown" | "llm_dictionary_undo_upgrade" => {
                input["properties"]
                    .as_object_mut()
                    .expect("命令参数对象")
                    .remove("if_plan");
                input["properties"]["yes"] = json!({"type": "boolean", "const": true});
                let required = input["required"]
                    .as_array_mut()
                    .expect("项目工具已要求项目 ID");
                required.push(json!("yes"));
                let description = if name == "llm_dictionary_revoke_unknown" {
                    required.push(json!("unknown_only"));
                    input["properties"]["unknown_only"] = json!({"type": "boolean", "const": true});
                    "在获授权的项目中清除未知来源登记，需显式确认"
                } else {
                    "在获授权的项目中把升级自动停用的词条恢复为来源未知，需显式确认"
                };
                (spec.output.expect("已登记命令的输出"), description)
            }
            "list_projects" => (
                spec.output.expect("已登记命令的输出"),
                "列出该客户端可访问的项目",
            ),
            _ => (spec.output.expect("已登记命令的输出"), spec.summary),
        };
        let description = match name.as_str() {
            "llm_dictionary_revoke_unknown" => {
                format!(
                    "{description}。{MODEL_DICTIONARY_CLEAR_UNKNOWN_EFFECT}{MODEL_DICTIONARY_REANALYSIS}"
                )
            }
            "llm_dictionary_undo_upgrade" => {
                format!("{description}。{MODEL_DICTIONARY_REANALYSIS}")
            }
            _ => description.to_owned(),
        };
        let mut data = schema(output);
        if matches!(name.as_str(), "get_findings" | "finding_show") {
            // 导入位置为本地字段，工具 Schema 与实际回执都只保留原有文件名。
            for pointer in [
                "/$defs/FindingItem/properties",
                "/$defs/FindingDetails/properties",
            ] {
                if let Some(fields) = data.pointer_mut(pointer).and_then(Value::as_object_mut) {
                    fields.remove("document_places");
                    fields.remove("places_incomplete");
                }
            }
            if let Some(definitions) = data["$defs"].as_object_mut() {
                definitions.remove("FindingDocumentPlaces");
            }
        }
        embed(&mut data, "/properties/data");
        let mut output = schema("mcp.tool-output");
        output["properties"]["data"] = data;
        tools.push(json!({
            "name": name, "description": description, "inputSchema": input, "outputSchema": output
        }));
    }
    tools.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    json!({"tools": tools})
}

#[derive(Default)]
struct ByteCount(u64);

impl Write for ByteCount {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 = self.0.saturating_add(bytes.len() as u64);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn bytes(value: &Value) -> u64 {
    let mut count = ByteCount::default();
    let _ = serde_json::to_writer(&mut count, value);
    count.0
}

fn audit(
    engine: &Engine,
    detail: AuditDetail,
    stage: &'static str,
    level: &'static str,
    bytes: u64,
    error: Option<ErrorCode>,
) -> Result<(), CommandError> {
    let audit_error = || CommandError::new(ErrorCode::Internal, "MCP 审计无法写入");
    let _scope = crate::runtime::WriteCommandScope::enter(true);
    let runtime = engine.runtime().map_err(|_| audit_error())?;
    let detail = detail
        .label("stage", stage)
        .label("return_level", level)
        .count("return_bytes", bytes);
    let (outcome, error_class) = match error {
        None => (Outcome::Success, None),
        Some(ErrorCode::Denied) => (Outcome::Denied, Some("denied")),
        Some(ErrorCode::Usage) => (Outcome::Failure, Some("usage")),
        Some(ErrorCode::NotFound) => (Outcome::Failure, Some("not_found")),
        Some(ErrorCode::Conflict) => (Outcome::Failure, Some("conflict")),
        Some(_) => (Outcome::Failure, Some("tool_failed")),
    };
    let detail = match error_class {
        Some(class) => detail.label("error_class", class),
        None => detail,
    };
    runtime
        .global
        .record_event(
            OpSpec::new(AuditAction::McpCall, Via::Mcp).detail(detail),
            outcome,
        )
        .map_err(|_| audit_error())?;
    commands::checkpoint_global_chain(engine);
    Ok(())
}

fn encode(value: impl Serialize) -> Result<Value, CommandError> {
    serde_json::to_value(value).map_err(|_| fixed_error(ErrorCode::Internal))
}

fn advice_project(advice: &CommandAdvice) -> Option<&str> {
    advice.params.get("project").and_then(Value::as_str)
}

fn usage() -> CommandError {
    CommandError::usage("MCP 工具参数无效")
}

fn denied() -> CommandError {
    CommandError::new(ErrorCode::Denied, "项目、任务或操作超出客户端授权")
}

fn root_denied() -> CommandError {
    CommandError::new(ErrorCode::Denied, "路径不在此 MCP 客户端允许的根目录内")
}

fn fixed_error(code: ErrorCode) -> CommandError {
    CommandError::new(
        code,
        match code {
            ErrorCode::Denied => "MCP 工具操作被策略拒绝",
            ErrorCode::NotFound => "没有找到请求的资料",
            ErrorCode::Usage => "MCP 工具参数无效",
            ErrorCode::Conflict => "当前状态有冲突，请稍后重试",
            _ => "MCP 工具执行失败",
        },
    )
}

/// 打不开库的几种情形分开说，客户端才不会一直重试；不带本机路径。
fn database_error(error: &CommandError) -> Option<CommandError> {
    let code = error.advice.as_ref()?.code.as_str();
    let text = match code {
        runtime::DB_NEWER => "资料库由更新版本的程序打开过，请升级程序再用；资料没有损坏",
        runtime::DB_BACKUP_FAILED => {
            "资料库要先升级，升级前的备份没有留成，资料库没有改动；请在本机腾出空间、确认数据目录可以写，再重试"
        }
        runtime::DB_DAMAGED => "资料库的完整性检查失败，请在本机运行 clairmap doctor 查看",
        _ => return None,
    };
    Some(CommandError::new(error.code, text).with_advice(CommandAdvice::new(code, text)))
}

pub(super) fn command_error(name: &str, error: CommandError) -> CommandError {
    if let Some(error) = database_error(&error) {
        return error;
    }
    match (name, error.code, error.message.as_str()) {
        // 固定提示不含游标或资料内容，可以原样送给客户端。
        ("finding.list", ErrorCode::Usage, rsk::INVALID_LIST_CURSOR_MESSAGE)
        | ("finding.list", ErrorCode::Internal, rsk::LIST_CURSOR_STALLED_MESSAGE) => error,
        // 拆分错误只附核心已核对的实体编号。
        (_, ErrorCode::EntityIdSplit, _) => error,
        _ => fixed_error(error.code),
    }
}

fn authorized_project(
    engine: &Engine,
    profile: &McpClientConfig,
    args: &Map<String, Value>,
    effect: Effect,
) -> Result<String, CommandError> {
    let id = args
        .get("project")
        .and_then(Value::as_str)
        .ok_or_else(usage)?;
    if !is_uuid_v7(id) || !profile.projects.iter().any(|project| project == id) {
        return Err(denied());
    }
    let runtime = engine
        .runtime()
        .map_err(|err| database_error(&err).unwrap_or_else(|| fixed_error(err.code)))?;
    let current = project::get_record(&runtime.global, id).map_err(|_| denied())?;
    if current.state != project::ProjectState::Active
        && (current.state != project::ProjectState::Archived || effect != Effect::ReadOnly)
    {
        return Err(denied());
    }
    Ok(id.to_owned())
}

pub(super) struct Service<'a> {
    engine: Engine,
    profile: Option<&'a str>,
    jobs: VecDeque<Arc<Job>>,
}

impl<'a> Service<'a> {
    pub(super) fn new(engine: Engine, profile: Option<&'a str>) -> Self {
        Self {
            engine,
            profile,
            jobs: VecDeque::new(),
        }
    }

    pub(super) fn check_access(&self) -> Result<Arc<McpClientConfig>, CommandError> {
        super::access(&self.engine, self.profile)
    }

    pub(super) fn call(
        &mut self,
        mut params: Value,
        force_error: Option<ErrorCode>,
        cancelled: &AtomicBool,
        upgrade_advice: &mut Vec<CommandAdvice>,
    ) -> Result<Value, CommandError> {
        let spec = params
            .get("name")
            .and_then(Value::as_str)
            .and_then(registered);
        let arguments = params
            .as_object_mut()
            .and_then(|fields| fields.remove("arguments"));
        let call_id = uuid_v7().map_err(|_| fixed_error(ErrorCode::Internal))?;
        let summary = AuditDetail::new()
            .id("call_id", &call_id)
            .id(
                "caller",
                self.profile
                    .filter(|name| super::profile_name(name))
                    .unwrap_or("unconfigured"),
            )
            .id(
                "tool",
                spec.as_ref()
                    .map_or("unregistered", |(name, _)| name.as_str()),
            )
            .count(
                "argument_fields",
                arguments
                    .as_ref()
                    .and_then(Value::as_object)
                    .map_or(0, |args| args.len() as u64),
            )
            .count("argument_bytes", arguments.as_ref().map_or(0, bytes));
        let mut pending_upgrade_advice = Vec::new();
        let execution = if let Some(code) = force_error {
            Err(fixed_error(code))
        } else {
            self.execute(
                spec,
                arguments,
                &summary,
                cancelled,
                &mut pending_upgrade_advice,
            )
        };
        if cancelled.load(Ordering::Relaxed) {
            audit(
                &self.engine,
                summary,
                "cancelled",
                "none",
                0,
                Some(ErrorCode::Conflict),
            )?;
            return Err(fixed_error(ErrorCode::Conflict));
        }
        match execution {
            Ok(delivery) => {
                let output = encode(McpToolOutput {
                    untrusted: true,
                    data: delivery.data,
                    advice: delivery.advice,
                })?;
                let payload = output.to_string();
                let bytes = payload.len() + delivery.notices.iter().map(String::len).sum::<usize>();
                audit(
                    &self.engine,
                    summary,
                    "finished",
                    delivery.level,
                    bytes as u64,
                    None,
                )?;
                if let Some(job) = delivery.job_receipt {
                    job.lock().advice.clear();
                }
                if let Some(launch) = delivery.launch
                    && !cancelled.load(Ordering::Relaxed)
                {
                    self.launch(launch);
                }
                let mut content = vec![json!({"type":"text", "text":payload})];
                content.extend(
                    delivery
                        .notices
                        .into_iter()
                        .map(|text| json!({"type":"text", "text":text})),
                );
                Ok(json!({"content": content, "structuredContent": output}))
            }
            Err(error) => {
                audit(
                    &self.engine,
                    summary,
                    "finished",
                    "none",
                    0,
                    Some(error.code),
                )?;
                upgrade_advice.extend(pending_upgrade_advice);
                Err(error)
            }
        }
    }

    fn execute(
        &self,
        spec: Option<(String, &'static CommandSpec)>,
        arguments: Option<Value>,
        summary: &AuditDetail,
        cancelled: &AtomicBool,
        upgrade_advice: &mut Vec<CommandAdvice>,
    ) -> Result<Delivery, CommandError> {
        let mut access = self.check_access()?;
        let (name, spec) = spec.ok_or_else(|| CommandError::usage("未知 MCP 工具"))?;
        let mut args = match arguments {
            None => Map::new(),
            Some(Value::Object(args)) => args,
            _ => return Err(usage()),
        };
        if cancelled.load(Ordering::Relaxed) {
            return Err(fixed_error(ErrorCode::Conflict));
        }
        let project = if spec.scope == Scope::Project {
            Some(authorized_project(
                &self.engine,
                &access,
                &args,
                spec.effect,
            )?)
        } else {
            None
        };
        if name == IMPORT {
            return self.prepare_import(
                &mut access,
                Value::Object(args),
                project.ok_or_else(usage)?,
            );
        }
        let job = if name == STATUS {
            self.job(args.remove("job_id"), project.as_deref())?
        } else {
            None
        };
        if spec.effect != Effect::ReadOnly {
            audit(&self.engine, summary.clone(), "accepted", "none", 0, None)?;
        }
        let mut engine = super::engine_for(&self.engine);
        engine.mcp_access = Some(access);
        let (reply, mut advice) =
            project::capture_upgrade_advice(|| engine.run_command(spec.name, Value::Object(args)));
        advice.retain(|receipt| {
            project
                .as_deref()
                .is_some_and(|id| advice_project(receipt) == Some(id))
        });
        let reply =
            reply
                .map_err(|err| command_error(spec.name, err))
                .and_then(|reply| match &reply.error {
                    Some(error) => Err(fixed_error(error.code)),
                    None => Ok(reply),
                });
        let reply = reply.inspect_err(|_| {
            if !advice.is_empty()
                && project.as_ref().is_some_and(|id| {
                    self.check_access()
                        .is_ok_and(|latest| latest.projects.contains(id))
                })
            {
                upgrade_advice.append(&mut advice);
            }
        })?;
        let latest = self.check_access()?;
        if project
            .as_ref()
            .is_some_and(|id| !latest.projects.contains(id))
        {
            return Err(denied());
        }
        if name == "list_projects"
            && engine
                .mcp_access
                .as_ref()
                .is_some_and(|snapshot| snapshot.projects != latest.projects)
        {
            return Err(fixed_error(ErrorCode::Conflict));
        }
        let mut job_receipt = None;
        let data = if name == STATUS {
            let pipeline =
                serde_json::from_value(reply.data).map_err(|_| fixed_error(ErrorCode::Internal))?;
            let status = job.as_ref().map(|job| {
                let (status, receipts) = job.snapshot();
                if !receipts.is_empty() {
                    advice.extend(receipts);
                    job_receipt = Some(Arc::clone(job));
                }
                status
            });
            encode(McpPipelineStatus {
                pipeline,
                job: status,
            })?
        } else {
            reply.data
        };
        Ok(Delivery {
            data,
            advice,
            job_receipt,
            level: "plaintext",
            launch: None,
            notices: engine
                .take_advice()
                .into_iter()
                .filter(|advice| advice.code == crate::modules::resolve::REASSIGNED_ID_ADVICE)
                .map(|advice| advice.message)
                .collect(),
        })
    }

    fn job(
        &self,
        id: Option<Value>,
        project: Option<&str>,
    ) -> Result<Option<Arc<Job>>, CommandError> {
        match id {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(id)) => self
                .jobs
                .iter()
                .find(|job| job.id == id && Some(job.project.as_str()) == project)
                .map(|job| Some(Arc::clone(job)))
                .ok_or_else(denied),
            _ => Err(usage()),
        }
    }

    fn prepare_import(
        &self,
        access: &mut Arc<McpClientConfig>,
        mut args: Value,
        project: String,
    ) -> Result<Delivery, CommandError> {
        let input = if args.get("content_base64").is_some() || args.get("file_name").is_some() {
            let params: McpUpload = serde_json::from_value(args).map_err(|_| usage())?;
            Import::upload(params)?
        } else {
            let params: ImportParams = serde_json::from_value(args.clone()).map_err(|_| usage())?;
            if params.paths.is_empty() || params.no_parse && params.until.is_some() {
                return Err(usage());
            }
            if params.cross_mounts || params.until == Some(PipelineUntil::All) {
                return Err(denied());
            }
            let roots = ingest::allowed_roots(&access.roots).map_err(|_| root_denied())?;
            let locations = self.engine.locations().map_err(|_| root_denied())?;
            ingest::check_allowed_roots(&params.paths, &roots, &locations)
                .map_err(|_| root_denied())?;
            Arc::make_mut(access).roots = roots
                .iter()
                .map(|path| path.to_str().map(str::to_owned))
                .collect::<Option<_>>()
                .ok_or_else(root_denied)?;
            args["max_items"] = json!(
                params
                    .max_items
                    .unwrap_or(MAX_REPORT_ITEMS)
                    .min(MAX_REPORT_ITEMS)
            );
            Import::Paths(args)
        };
        if self.jobs.iter().any(|job| {
            let state = job.lock();
            state.report.is_none() && state.error.is_none()
        }) {
            return Err(CommandError::new(
                ErrorCode::Conflict,
                "已有一个 MCP 导入任务在运行",
            ));
        }
        let id = uuid_v7().map_err(|_| fixed_error(ErrorCode::Internal))?;
        Ok(Delivery {
            data: encode(McpJobAccepted { job_id: id.clone() })?,
            advice: Vec::new(),
            job_receipt: None,
            level: "metadata",
            notices: Vec::new(),
            launch: Some(Launch {
                job: Arc::new(Job {
                    id,
                    project,
                    state: Mutex::new(JobData::default()),
                }),
                access: Arc::clone(access),
                input,
            }),
        })
    }

    fn launch(&mut self, launch: Launch) {
        let Launch { job, access, input } = launch;
        let worker = Arc::clone(&job);
        self.jobs.push_back(Arc::clone(&job));
        if self.jobs.len() > KEEP_JOBS {
            self.jobs.pop_front();
        }
        let mut engine = super::engine_for(&self.engine).with_progress(move |event| {
            worker.lock().progress = Some(event);
        });
        engine.mcp_access = Some(access);
        let worker = Arc::clone(&job);
        let spawn = std::thread::Builder::new().spawn(move || {
            let (completed, mut advice) = project::capture_upgrade_advice(|| match input {
                Import::Paths(args) => engine.run_command("import", args).and_then(|reply| {
                    let error = reply.error.map(|error| error.code);
                    let report = serde_json::from_value(reply.data)
                        .map_err(|_| fixed_error(ErrorCode::Internal))?;
                    Ok((report, error))
                }),
                Import::Upload(params, bytes) => {
                    commands::mcp_upload(&engine, params, &bytes).map(|report| {
                        // 与路径导入同样算“部分完成”：读法没有改，等用户确认。
                        let held = report
                            .registered_loss
                            .as_ref()
                            .is_some_and(|loss| loss.held.is_some());
                        (report, held.then_some(ErrorCode::Partial))
                    })
                }
            });
            advice.retain(|receipt| advice_project(receipt) == Some(worker.project.as_str()));
            let mut state = worker.lock();
            state.advice = advice;
            match completed {
                Ok((report, error)) => {
                    state.report = Some(report);
                    state.error = error;
                }
                Err(error) => state.error = Some(error.code),
            }
        });
        if spawn.is_err() {
            job.lock().error = Some(ErrorCode::Internal);
        }
    }
}

struct Delivery {
    data: Value,
    advice: Vec<CommandAdvice>,
    job_receipt: Option<Arc<Job>>,
    level: &'static str,
    launch: Option<Launch>,
    notices: Vec<String>,
}

enum Import {
    Paths(Value),
    Upload(McpUpload, Zeroizing<Vec<u8>>),
}

impl Import {
    fn upload(mut params: McpUpload) -> Result<Self, CommandError> {
        let name = &params.file_name;
        if crate::text::sanitize_file_name(name).is_none()
            || params.content_base64.len() > MAX_UPLOAD.div_ceil(3) * 4
        {
            return Err(usage());
        }
        if params.until == Some(PipelineUntil::All) {
            return Err(denied());
        }
        ingest::normalize_source(params.source.as_deref().unwrap_or_default())
            .map_err(|_| usage())?;
        let encoded = Zeroizing::new(std::mem::take(&mut params.content_base64));
        let mut bytes = Zeroizing::new(vec![0; MAX_UPLOAD + 2]);
        let len = BASE64_STANDARD
            .decode_slice(encoded.as_bytes(), &mut bytes)
            .map_err(|_| CommandError::usage("base64 文件格式或大小无效"))?;
        if len > MAX_UPLOAD {
            return Err(usage());
        }
        bytes.truncate(len);
        Ok(Self::Upload(params, bytes))
    }
}

struct Launch {
    job: Arc<Job>,
    access: Arc<McpClientConfig>,
    input: Import,
}

struct Job {
    id: String,
    project: String,
    state: Mutex<JobData>,
}

#[derive(Default)]
struct JobData {
    progress: Option<ProgressEvent>,
    report: Option<ImportReport>,
    error: Option<ErrorCode>,
    advice: Vec<CommandAdvice>,
}

impl Job {
    fn lock(&self) -> std::sync::MutexGuard<'_, JobData> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn snapshot(&self) -> (McpJobStatus, Vec<CommandAdvice>) {
        let data = self.lock();
        let state = match (data.report.is_some(), data.error) {
            (true, None) => McpJobState::Completed,
            (true, Some(_)) => McpJobState::Partial,
            (false, Some(_)) => McpJobState::Failed,
            (false, None) => McpJobState::Running,
        };
        let (files_seen, completed, bytes_done) = if let Some(report) = &data.report {
            let counts = &report.counts;
            (
                counts.files_seen,
                counts.files_seen,
                counts.bytes_new.saturating_add(counts.bytes_dup),
            )
        } else {
            data.progress
                .as_ref()
                .map_or((0, 0, 0), |p| (p.files_seen, p.completed, p.bytes_done))
        };
        (
            McpJobStatus {
                job_id: self.id.clone(),
                state,
                files_seen,
                completed,
                bytes_done,
                report: data.report.clone(),
                error: data.error,
            },
            data.advice.clone(),
        )
    }
}
