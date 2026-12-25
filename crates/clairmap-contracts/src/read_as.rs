//! 用户指定的读取方式（D201）在各输出里的回执：导入与批次的汇总和逐条、`doc reparse`、`doc show`。
//!
//! 参数的枚举是 [`ReadAs`]。规范见 docs/specs/command-api.md 第 12.2、12.6、12.7 节。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::common::is_false;
use crate::ingest::ReadAs;

fn is_zero(value: &u64) -> bool {
    *value == 0
}

/// 按表格读完之后，有内容的单元格落在哪里。只在用户指定且实际读成 TSV 的代次上有。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TableContent {
    /// 只有第一列有内容：多半不是表格，口令、私钥可能认不出。
    FirstColumnOnly,
    /// 其他列也有内容。
    OtherColumns,
    /// 没有非空单元格（空文件、全空表）。
    Empty,
}

/// 图谱放不下按表格读的这份资料：它的风险不会更新。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OverLimit {
    /// 已经算出来确实超过；为假时还没读完或没抽取完，只是可能超过。
    pub certain: bool,
    /// 它以前发布过：写着同一口令等内容的别的资料，风险也会停住，直到它改回来。
    pub holds_others: bool,
    /// 拆成几份就放得下；拆了没用的、说不准的省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split: Option<SplitTable>,
}

/// 太大的表怎么拆。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SplitTable {
    /// 一份资料最多放得下的单元格数。
    pub cells: u64,
    /// 这份表多数行有几列，只用来显示；还没读完时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub columns: Option<u32>,
    /// 按内容最密的一段算，每份大约多少行以内（不含表头）；还没读完时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u64>,
    /// 只是估算：还没抽取完（只按单元格算），或没读完整、抽取被截断（没读到的部分可能更密），到时可能要再少一些；算准了的省略。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub estimated: bool,
}

impl SplitTable {
    /// 与入口无关的中文说明，各处的“太大的表”都用这一句。
    #[must_use]
    pub fn message(&self) -> String {
        let mut out = match (self.columns, self.rows) {
            (Some(columns), Some(rows)) => {
                format!("这份表有 {columns} 列，可以拆成每份大约 {rows} 行以内的几个文件再导入")
            }
            _ => format!(
                "可以拆成几个文件再导入，每份不超过 {} 格（行数乘列数）",
                self.cells
            ),
        };
        if self.estimated {
            out.push_str("；内容还没读完或抽取完，没读到的部分可能更密，到时可能要再少一些");
        }
        out
    }
}

/// 条目的处置（[`ItemReadAs::outcome`]）。只追加，读取方容忍未知值。
pub mod outcome {
    /// 选择已登记，由关联的解析任务按它读。
    pub const REGISTERED: &str = "registered";
    /// 读法没有变化，没有为它排任务。
    pub const UNCHANGED: &str = "unchanged";
    /// 资料正在解析，选择没有记下。
    pub const CONFLICT: &str = "conflict";
    /// 改读法的资料上有人工处理过的实体：选择没有记下，等用户逐份确认。
    pub const REGISTERED_ENTITIES: &str = "registered_entities";
    /// 选项对这个文件不起作用。
    pub const INAPPLICABLE: &str = "inapplicable";
    /// 没有给选项；内容已在库里，按另一种读法读。
    pub const EXISTING: &str = "existing";
}

/// 固定原因（[`ItemReadAs::reason`]）。只追加，读取方容忍未知值。
pub mod reason {
    /// 资料正在解析。
    pub const PARSING: &str = "parsing";
    /// 上面有人工处理过的实体，改读法会让它们失效；还没有确认。
    pub const REGISTERED_ENTITIES: &str = "registered_entities";
    /// 文件名不是 `.txt`，也不是没有扩展名。
    pub const FILE_NAME: &str = "file_name";
    /// 登记过或读法没有变化，后来又改了读法，现在不是按这次的要求读。
    pub const REPLACED: &str = "replaced";
    /// 按表格交给了解析，实际识别成别的格式。
    pub const NOT_TABLE: &str = "not_table";
    /// 最早的出处是 `.csv` 或 `.tsv`，照旧按它读。
    pub const TABLE_BY_FILE_NAME: &str = "table_by_file_name";
    /// 内容早已在库里，仍按文本读。
    pub const READ_AS_TEXT: &str = "read_as_text";
}

/// 没有给出命令的固定原因（[`ReadAsSummary::undo_unavailable`]、[`ItemReadAs::command_unavailable`]）。只追加，读取方容忍未知值。
pub mod no_command {
    /// 路径或过滤条件不能原样写进命令：含控制字符、引号等，或文件名不是合法的文字。上传的没有路径，也归在这里。
    pub const PATH: &str = "path";
    /// 路径已遮挡，或资料退出后不再回显。
    pub const HIDDEN: &str = "hidden";
    /// 库里那份资料没有 `.txt` 或无扩展名的出处，不能逐份指定读法。
    pub const NOT_ELIGIBLE: &str = "not_eligible";
}

/// 一批导入的读法汇总（`cli.import-report` 的 `read_as`）。除注明的以外都是资料数，按资料去重，不受分页影响。
///
/// 没有给选项、也没有“内容已在库而读法不同”的资料时，整个对象不出现。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReadAsSummary {
    /// 所在项目的 ID，给要照抄的命令用。
    pub project: String,
    /// 本批明写的读法；没有给时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested: Option<ReadAs>,
    /// 选择已登记的。
    pub registered: u64,
    /// 读法没有变化的。
    pub unchanged: u64,
    /// 已登记而解析还没结束的（排队、运行、等口令、暂缓）。
    pub pending: u64,
    /// 本批登记之后实际按表格读完的。
    pub parsed_as_table: u64,
    /// 已登记而关联的解析失败或不支持的。
    pub failed: u64,
    /// 正在解析、选择没有记下的。
    pub conflicts: u64,
    /// 改读法的资料上有人工处理过的实体、留着等确认的；后来已经改成这次要求的读法的不算。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub registered_entities: u64,
    /// 选项对它不起作用的。
    pub inapplicable: u64,
    /// 内容已在库里、按另一种读法读的。
    pub existing_other_reading: u64,
    /// 登记过或读法没有变化，后来又改了读法的：现在不是按本批的要求读。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub replaced: u64,
    /// 读法没有变化、而上一代解析是失败的；不算本批的解析失败。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub previous_failed: u64,
    /// 本批关联的解析结果里只有第一列有内容的。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub first_column_only: u64,
    /// 本批按表格读的里面，已经算出太大、图谱放不下的：它们的风险不会更新。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub over_limit: u64,
    /// 还没读完或没抽取完、可能太大的。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub over_limit_possible: u64,
    /// 上面两项里以前发布过的：写着同一口令等内容的别的资料，风险也会跟着停住。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub over_limit_holding: u64,
    /// 本批压缩包（含嵌套）里已登记的 `.txt` 成员出处条数：它们没有继承本批的指定。只在 `table` 时统计。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub archive_txt_not_inherited: u64,
    /// 本批里还没展开完的压缩包数；大于 0 时上一项只覆盖已登记的成员。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub archives_pending: u64,
    /// 整批改回原来读法的完整命令：同样的目录、过滤条件与文件数上限，加 `--read-as auto`（可能含资料路径，untrusted）。
    /// 只在本批指定了 `table` 时有；不能原样照抄时没有，原因在 `undo_unavailable`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub undo_command: Option<String>,
    /// 指定了 `table` 而没有给出 `undo_command` 的固定原因，见 [`no_command`]。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("examples" = ["path", "hidden"]))]
    pub undo_unavailable: Option<String>,
}

/// 一个条目的读法回执（`items[].read_as`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ItemReadAs {
    /// 处置，见 [`outcome`]。
    #[schemars(extend("examples" = ["registered", "unchanged", "conflict", "registered_entities", "inapplicable", "existing"]))]
    pub outcome: String,
    /// 没有生效的固定原因，见 [`reason`]。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("examples" = ["parsing", "registered_entities", "file_name", "replaced", "not_table", "table_by_file_name", "read_as_text"]))]
    pub reason: Option<String>,
    /// 关联的解析代次；沿用原任务时是原代次。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation: Option<u32>,
    /// 关联任务的状态；处置是 `unchanged` 时是最近一代的状态。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("examples" = ["queued", "running", "done", "failed", "unsupported", "blocked", "held"]))]
    pub state: Option<String>,
    /// 单元格情况。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table_content: Option<TableContent>,
    /// 关联的结果被截断，单元格情况只针对已解析的部分。
    #[serde(default, skip_serializing_if = "is_false")]
    pub partial: bool,
    /// 太大、图谱放不下（或可能放不下）时出现。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub over_limit: Option<OverLimit>,
    /// 要改的话可以照抄的完整命令（可能含资料路径，untrusted）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub command: Option<String>,
    /// 该给命令而给不出的固定原因，见 [`no_command`]。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("examples" = ["path", "hidden", "not_eligible"]))]
    pub command_unavailable: Option<String>,
}

/// `doc reparse` 的读法回执（`cli.parse-run` 的 `read_as`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ParseRunReadAs {
    /// 所在项目的 ID，给要照抄的命令用。
    pub project: String,
    /// 目标文档。
    pub document_id: String,
    /// 这次明写的读法。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested: Option<ReadAs>,
    /// 任务（与明写的选择）已登记。
    pub registered: bool,
    /// 目标代次。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation: Option<u32>,
    /// 沿用了还没认领的原任务，没有新建一代。
    #[serde(default, skip_serializing_if = "is_false")]
    pub reused: bool,
    /// 目标代次的任务状态。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// 目标代次已经按这次明写的读法解析完成。
    #[serde(default, skip_serializing_if = "is_false")]
    pub applied: bool,
    /// 没有按要求读的固定原因：`replaced`、`not_table` 或 `table_by_file_name`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// 实际解析成的格式（untrusted）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub detected: Option<String>,
    /// 单元格情况。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table_content: Option<TableContent>,
    /// 结果被截断，单元格情况只针对已解析的部分。
    #[serde(default, skip_serializing_if = "is_false")]
    pub partial: bool,
    /// 太大、图谱放不下（或可能放不下）时出现。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub over_limit: Option<OverLimit>,
}

/// `doc show` 的读法一节。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DocReadAs {
    /// 所在项目的 ID，给要照抄的命令用。
    pub project: String,
    /// 能不能指定读法：至少有一条 `.txt` 或无扩展名的有效文件出处。
    pub eligible: bool,
    /// 已存的选择；从没指定过或已撤回时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choice: Option<ReadAs>,
    /// 已存的选择不起作用的固定原因：最早的出处是 `.csv`、`.tsv` 的为 `table_by_file_name`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// 当前生效的结果确实是按用户指定读成的表格。
    #[serde(default, skip_serializing_if = "is_false")]
    pub applied: bool,
    /// 当前生效结果的代次；还没有结果时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation: Option<u32>,
    /// 生效结果的单元格情况。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table_content: Option<TableContent>,
    /// 生效结果被截断，单元格情况只针对已解析的部分。
    #[serde(default, skip_serializing_if = "is_false")]
    pub partial: bool,
    /// 太大、图谱放不下（或可能放不下）时出现。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub over_limit: Option<OverLimit>,
    /// 已存的选择还没有生效时，最近一代任务的状态。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("examples" = ["queued", "running", "failed", "unsupported", "blocked", "held"]))]
    pub waiting: Option<String>,
}
