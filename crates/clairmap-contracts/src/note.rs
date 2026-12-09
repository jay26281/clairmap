//! 随手记命令的参数与输出（NTE-001、NTE-002，见 docs/specs/command-api.md 与 ADR-0032）。
//!
//! 笔记正文可能含口令与内部地址：它只出现在加密库里，不进审计、日志与错误信息；命令行上不建议经 `--text <正文>`
//! 传入（会留在 shell 历史与进程列表里），改用 `--text -` 从标准输入读取，或 `--from-clipboard`，或在终端里逐行输入。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ingest::{DuplicateInfo, DuplicatePolicy};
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
}

/// `note add` 的输出。
///
/// 笔记按 UTF-8 文本文档保存，与导入的文件共用文档与出处（`method` 为 `note`）：同样的文本再作为文件导入，会被识别为重复。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NoteAddResult {
    /// 笔记 ID（UUIDv7）。`remind` 且内容已存在时，是已有的那条笔记；内容只作为文件导入过（没有对应笔记）时为空。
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
    /// 本次新建了笔记。
    pub created_note: bool,
    /// 内容是第一次进库（本次新建了文档与加密对象）。
    pub created_document: bool,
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

/// 本文件登记的契约（ARC-006）。新增对外类型时在这里加一行，再运行 `cargo xtask schema`。
pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::cli::ENVELOPE_VERSION;
    use crate::contract;
    vec![
        contract::<NoteAddParams>("cli.note-add-params", ENVELOPE_VERSION),
        contract::<NoteAddResult>("cli.note-add-result", ENVELOPE_VERSION),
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
            note_id: Some("01900000-0000-7000-8000-000000000002".into()),
            document_id: format!("doc_{}", "ab".repeat(16)),
            batch_id: Some("01900000-0000-7000-8000-000000000001".into()),
            provenance_id: Some(format!("prv_{}", "cd".repeat(16))),
            created_note: true,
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
            note_id: None,
            document_id: fresh.document_id.clone(),
            batch_id: None,
            provenance_id: None,
            created_note: false,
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
