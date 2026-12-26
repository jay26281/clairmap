//! 随手记命令的参数与输出（NTE-001–NTE-003，见 docs/specs/command-api.md、ADR-0032 与 ADR-0048）。
//!
//! 笔记正文可能含口令与内部地址：它只出现在加密库里，不进审计、日志与错误信息；命令行上不建议经 `--text <正文>`
//! 传入（会留在 shell 历史与进程列表里），改用 `--text -` 从标准输入读取，或 `--from-clipboard`，或在终端里逐行输入。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::common::Hlc;
use crate::ingest::{DocumentNote, DuplicateInfo, DuplicatePolicy};
use crate::parse_cmd::ParseSummary;

/// `note add` 的参数。`text` 与 `from_clipboard` 互斥；都没有给时由命令行适配层在终端里交互输入，
/// 非终端而又没有给任何来源则以 `USAGE` 失败。没有任何可见字符的正文按空处理（拒绝），最大 16 MiB。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoteAddParams {
    /// 笔记正文。命令行上写 `-` 表示从标准输入读取（由 CLI 读取并转码后交给核心）；正文直接写在命令行上
    /// 会进入 shell 历史与进程列表，不建议。输入按 BOM 或 UTF-8 解码，失败时回退 GB18030，并提示所用编码。
    #[serde(default)]
    pub text: Option<String>,
    /// 读取系统剪贴板里的文本作为正文。
    #[serde(default)]
    pub from_clipboard: bool,
    /// 来源说明，如“客户 IT 口述”“微信群记录”；不填则不记。去掉首尾空白后最长 200 个字符；
    /// 拒绝控制字符，以及零宽、双向控制、BOM 等不可见的格式字符；去空白后为空等于没有填。
    #[serde(default)]
    pub source: Option<String>,
    /// 同样内容已存在时的处理；缺省取配置 `import.on_duplicate`，再缺省 `append`。
    /// `append` 仍新建一条笔记并追加出处；`remind` 不新建笔记，只返回已有内容的信息。
    #[serde(default)]
    pub on_duplicate: Option<DuplicatePolicy>,
    /// 命令级项目覆盖（PRJ-004）：项目 ID、8 位以上的 ID 前缀，或能唯一确定项目的名称；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 记下之后不接着解析（ADR-0035 D55 第 1 点）。缺省接着消费本项目的解析队列，结果数据带 `parse`。
    #[serde(default)]
    pub no_parse: bool,
    /// 记下时给的人工类别（ING-017，ADR-0052 D177）：分类表里的 ID（`class list`）。
    #[serde(default)]
    #[schemars(pattern(r"^[a-z][a-z0-9_]{0,63}$"))]
    pub category: Option<String>,
    /// 记下时给的人工标签（可重复）：去首尾空白后 1–64 个字符，不含控制字符与换行。
    #[serde(default)]
    #[schemars(length(max = 32), inner(length(min = 1, max = 64)))]
    pub tag: Vec<String>,
}

/// `note add` 的输出。
///
/// 笔记按 UTF-8 文本文档保存，与导入的文件共用文档与出处（`method` 为 `note`）：同样的文本再作为文件导入，会被识别为重复。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NoteAddResult {
    /// 笔记 ID（UUIDv7）。`created_note` 为 `false`（`remind` 且内容已存在）时没有新建，这里是已有的几条里最早的一条，
    /// 不一定是调用方要的那条：编辑、删除之前先看 `existing_notes`。内容只作为文件导入过（没有对应笔记）时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note_id: Option<String>,
    /// 内容对应的文档 ID。
    pub document_id: String,
    /// 本次新建的批次（种类为 `note`）；`remind` 且内容已存在时没有新建，为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_id: Option<String>,
    /// 本次追加的出处 ID；`remind` 且内容已存在时没有追加，为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance_id: Option<String>,
    /// 本次新建了笔记；为 `false` 时没有新记一条。
    pub created_note: bool,
    /// 记这一条之前已有的、正文一字不差的随手记（当前版本），先记下的在前，各带自己的来源与时间；不含本次新建的这条。
    /// 至多列 20 条，总数看 `existing_notes_total`，全部几条用 `doc show` 看。没有时省略。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(length(max = 20))]
    pub existing_notes: Vec<DocumentNote>,
    /// 之前已有的、正文相同的随手记一共几条（含没有列出的）；没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub existing_notes_total: Option<u64>,
    /// 内容是第一次进库（本次新建了文档与加密对象）。
    pub created_document: bool,
    /// 内容对应的资料以前注销过，或只剩历史版本，这次重新登记了；此时 `created_document` 为 `false`。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub restored: bool,
    /// 本次指定了类别，资料已有别的人工类别，保留原来的没有改。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_category: Option<crate::classify::KeptCategory>,
    /// 指定了类别，但重复策略是只提醒、什么都没登记，类别没有用上；现在就是这个类别的不算。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub category_not_used: bool,
    /// 与 `kept_category` 同有：改成这次指定的类别的完整命令。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub classify_command: Option<String>,
    /// 正文大小（UTF-8 字节数）。
    pub size: u64,
    /// 内容已存在时：它第一次是什么时候、以什么名字或笔记、从哪里进来的（NTE-002）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duplicate: Option<DuplicateInfo>,
    /// 记下之后接着解析的结果（ADR-0035 D55 第 1 点；sandbox.md 第 14.6 节）。`--no-parse`、队列里没有任务或解析因其他
    /// 错误没有完成时没有；自动消费遇到冲突或被沙箱拒绝时仍有，对应的标志为真、计数为 0。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parse: Option<ParseSummary>,
}

/// `note history` 的参数。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoteHistoryParams {
    /// 完整笔记 UUID。
    pub note: String,
    /// 命令级项目覆盖（PRJ-004）。
    #[serde(default)]
    pub project: Option<String>,
    /// 每页版本数，缺省 50。
    #[serde(default)]
    #[schemars(range(min = 1, max = 200))]
    pub limit: Option<u32>,
    /// 从上一页接续；游标过期须从首页开始。
    #[serde(default)]
    #[schemars(length(max = 1024))]
    pub cursor: Option<String>,
}

/// `note show` 的参数。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoteShowParams {
    /// 完整笔记 UUID。
    pub note: String,
    /// 命令级项目覆盖（PRJ-004）。
    #[serde(default)]
    pub project: Option<String>,
    /// 完整版本 UUID；缺省选当前版本。
    #[serde(default)]
    pub version: Option<String>,
    /// 原始 UTF-8 字节偏移（须在字符边界），缺省 0。
    #[serde(default)]
    #[schemars(range(max = 16_777_216))]
    pub offset: Option<u32>,
    /// 窗口字节数上限，缺省 4096；须容纳至少一个完整字符（末尾除外）。
    #[serde(default)]
    #[schemars(range(min = 1, max = 16_384))]
    pub limit: Option<u32>,
}

/// 版本相对于该笔记当前版本的状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NoteVersionState {
    Current,
    Superseded,
}

/// 历史与单版展示共用的版本元数据，不含正文或解析结果。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoteVersionInfo {
    pub note_id: String,
    pub version_id: String,
    pub document_id: String,
    /// 不可变原始正文的 SHA-256（小写十六进制）。
    pub content_sha256: String,
    pub created_hlc: Hlc,
    pub state: NoteVersionState,
}

/// 一条笔记的某个版本是从哪里、什么时候记下的。只取自这个版本自己的那条出处，不拿同一份资料的别的出处代替；
/// 那条出处已经撤下（版本被替代、笔记已删）时，引用它的字段整个省略。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NoteOrigin {
    /// 记下这个版本的批次。
    pub batch_id: String,
    /// 来源（untrusted），规则同 `ProvenanceEntry.source`；没有填时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub source: Option<String>,
    /// `source` 是自动取得的，不是用户填写的；为 `false` 时不输出。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub source_auto: bool,
    /// 记下这个版本的时间（RFC 3339，UTC），与同一条出处的 `imported_at` 相同。
    pub recorded_at: String,
    /// 是这条笔记的第几版，从 1 起。
    #[schemars(range(min = 1))]
    pub version: u64,
    /// 这条笔记共有几版。
    #[schemars(range(min = 1))]
    pub versions: u64,
}

// 来源是用户写的自由文本，不进调试输出（LOG-004）。
impl std::fmt::Debug for NoteOrigin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NoteOrigin")
            .field("batch_id", &self.batch_id)
            .field("version", &self.version)
            .field("versions", &self.versions)
            .finish_non_exhaustive()
    }
}

/// `note history` 的一页结果，按新到旧排列。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoteHistory {
    pub project_id: String,
    pub note_id: String,
    pub versions: Vec<NoteVersionInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// 原始 UTF-8 正文的一段；各偏移以原字节计，不以终端显示长度计。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoteWindow {
    /// 原文（untrusted）；终端须安全转义，界面只作文本渲染。
    #[schemars(extend("x-untrusted" = true))]
    pub text: String,
    /// 起始字节（含）。
    pub offset: u32,
    /// 终止字节（不含）。
    pub end: u32,
    pub total_bytes: u32,
    /// 还有正文时给下一字符的字节偏移；须与本版 `version_id` 一起使用。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<u32>,
}

/// `note show` 的结果（当前版本或显式选定的历史版本）。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoteVersion {
    pub project_id: String,
    pub version: NoteVersionInfo,
    pub window: NoteWindow,
}

/// 以指定的当前版本为基线编辑笔记。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoteEditParams {
    pub note: String,
    pub base_version: String,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub from_clipboard: bool,
    #[serde(default)]
    pub no_parse: bool,
}

/// 已提交的版本及可选的后续解析结果。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NoteEditResult {
    pub note_id: String,
    pub previous_version_id: String,
    pub current_version_id: String,
    pub document_id: String,
    pub content_sha256: String,
    pub unchanged: bool,
    /// 当前版本的来源、时间与第几版，取自它自己的出处；那条出处不在时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<NoteOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parse: Option<ParseSummary>,
}

/// 注销一条笔记的全部版本。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoteDeleteParams {
    pub note: String,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub yes: bool,
    /// 核心确认时冻结的计划戳。
    #[serde(default)]
    pub if_plan: Option<String>,
}

/// 已注销笔记的处置统计。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NoteDeleteResult {
    #[serde(flatten)]
    pub result: crate::ingest::DeleteResult,
    /// 被注销的这条笔记在注销前的当前版本的来源、时间与第几版，取自它自己的出处；那条出处不在时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<NoteOrigin>,
}

/// 本文件登记的契约（ARC-006）。新增对外类型时在这里加一行，再运行 `cargo xtask schema`。
pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::cli::ENVELOPE_VERSION;
    use crate::contract;
    vec![
        contract::<NoteAddParams>("cli.note-add-params", ENVELOPE_VERSION),
        contract::<NoteAddResult>("cli.note-add-result", ENVELOPE_VERSION),
        contract::<NoteEditParams>("cli.note-edit-params", ENVELOPE_VERSION),
        contract::<NoteEditResult>("cli.note-edit-result", ENVELOPE_VERSION),
        contract::<NoteDeleteParams>("cli.note-delete-params", ENVELOPE_VERSION),
        contract::<NoteDeleteResult>("cli.note-delete-result", ENVELOPE_VERSION),
        contract::<NoteHistoryParams>("cli.note-history-params", ENVELOPE_VERSION),
        contract::<NoteHistory>("cli.note-history", ENVELOPE_VERSION),
        contract::<NoteShowParams>("cli.note-show-params", ENVELOPE_VERSION),
        contract::<NoteVersion>("cli.note-version", ENVELOPE_VERSION),
    ]
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    // REQ: NTE-001
    #[test]
    fn nte_001_note_params_are_all_optional_and_reject_unknown_fields() {
        let params: NoteAddParams = serde_json::from_value(json!({})).expect("全部可省略");
        assert_eq!(params, NoteAddParams::default());
        assert!(!params.from_clipboard && params.text.is_none() && params.on_duplicate.is_none());
        assert!(!params.no_parse, "缺省接着解析（ADR-0035 D55 第 1 点）");
        let params: NoteAddParams =
            serde_json::from_value(json!({ "no_parse": true })).expect("解析");
        assert!(params.no_parse);
        let params: NoteAddParams = serde_json::from_value(
            json!({ "text": "-", "source": "口述", "on_duplicate": "remind" }),
        )
        .expect("解析");
        assert_eq!(params.text.as_deref(), Some("-"));
        assert_eq!(params.on_duplicate, Some(DuplicatePolicy::Remind));
        assert!(serde_json::from_value::<NoteAddParams>(json!({ "body": "x" })).is_err());
        assert!(
            serde_json::from_value::<NoteAddParams>(json!({ "on_duplicate": "skip" })).is_err(),
            "输入里的选择项用枚举"
        );
    }

    // REQ: NTE-002
    #[test]
    fn nte_002_result_reports_the_first_appearance_of_a_duplicate() {
        let fresh = NoteAddResult {
            restored: false,
            kept_category: None,
            category_not_used: false,
            classify_command: None,
            note_id: Some("01900000-0000-7000-8000-000000000002".into()),
            document_id: format!("doc_{}", "ab".repeat(16)),
            batch_id: Some("01900000-0000-7000-8000-000000000001".into()),
            provenance_id: Some(format!("prv_{}", "cd".repeat(16))),
            created_note: true,
            existing_notes: Vec::new(),
            existing_notes_total: None,
            created_document: true,
            size: 21,
            duplicate: None,
            parse: None,
        };
        let value = serde_json::to_value(&fresh).expect("序列化");
        assert!(value.get("duplicate").is_none(), "不是重复时不输出");
        assert_eq!(
            serde_json::from_value::<NoteAddResult>(value).expect("反序列化"),
            fresh
        );

        // remind：内容已存在，没有新建笔记、批次与出处。
        let remind = NoteAddResult {
            restored: false,
            kept_category: None,
            category_not_used: false,
            classify_command: None,
            note_id: None,
            document_id: fresh.document_id.clone(),
            batch_id: None,
            provenance_id: None,
            created_note: false,
            existing_notes: Vec::new(),
            existing_notes_total: None,
            created_document: false,
            size: 21,
            duplicate: Some(DuplicateInfo {
                document_id: fresh.document_id.clone(),
                first_batch_id: "01900000-0000-7000-8000-000000000000".into(),
                first_imported_at: "2026-11-29T08:00:00.000Z".into(),
                first_file_name: Some("口令.txt".into()),
                first_source: Some("客户 IT".into()),
                first_source_auto: false,
                first_method: "file".into(),
            }),
            parse: None,
        };
        let value = serde_json::to_value(&remind).expect("序列化");
        for absent in ["note_id", "batch_id", "provenance_id"] {
            assert!(value.get(absent).is_none(), "{absent}");
        }
        assert_eq!(value["duplicate"]["first_file_name"], "口令.txt");
        assert_eq!(
            serde_json::from_value::<NoteAddResult>(value).expect("反序列化"),
            remind
        );
    }
}
