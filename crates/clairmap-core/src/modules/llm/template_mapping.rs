//! D117：单行表头的物理位置、样例复核与用户确认后的项目模板。

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write;

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::ir::BlockKind;
use clairmap_contracts::llm_cmd::{
    LlmTask, LlmTemplateColumn, LlmTemplatePreviewResult, LlmTemplateSaveParams,
    LlmTemplateSaveResult,
};
use sha2::{Digest, Sha256};

use super::config::LlmError;
use super::ground::{self, Grounded};
use super::store::project as store;
use super::template;
use crate::infra::db::{
    AuditDetail, OpSpec, Query, SqlError, Tx, hex_lower, meta_get, meta_scan, meta_set,
};
use crate::infra::ids::is_uuid_v7;
use crate::modules::extract;
use crate::modules::parse::{self, TextBlock};
use crate::modules::project::ProjectSession;

pub(crate) const BLOCK_LIMIT: u32 = 20_000;
const TABLE_LIMIT: usize = 20;
const SAMPLE_ROWS: u32 = 3;
const MAX_COLUMNS: u32 = 1000;

/// 只保存物理列号和通过校验的类型；按列号编码，顺序不受 JSON 对象配置影响。
type Mapping = BTreeMap<u32, String>;

pub(super) struct Header {
    pub(super) column: u32,
    pub(super) block_id: String,
    text: String,
}

pub(super) struct Table {
    pub(super) header: Vec<Header>,
    width: u32,
    /// 规则按表头已经定了类型的列；这些列的已知表头不再由模型产出。
    rule_typed: std::collections::BTreeSet<u32>,
    samples: BTreeMap<(u32, u32), String>,
    pub(super) reused: Option<Vec<Grounded>>,
    pub(super) reused_model: bool,
}

/// 表头仅取物理第 0 行。任何重叠坐标或非 1×1 块都使整张表不适用。
/// 有的工作簿只发非空单元格，表宽可能为 0，或仅表示使用区域宽度；不能用发出的列数替代物理位置。
pub(super) fn tables(blocks: &[TextBlock]) -> Vec<Table> {
    let mut children: BTreeMap<u32, Vec<&TextBlock>> = BTreeMap::new();
    for block in blocks {
        if let (Some(parent), BlockKind::TableCell { .. }) = (block.parent_seq, &block.kind) {
            children.entry(parent).or_default().push(block);
        }
    }
    blocks
        .iter()
        .filter_map(|block| {
            let BlockKind::Table { columns, .. } = block.kind else {
                return None;
            };
            Table::from_cells(columns, children.get(&block.seq)?)
        })
        .take(TABLE_LIMIT)
        .collect()
}

impl Table {
    fn from_cells(columns: u32, cells: &[&TextBlock]) -> Option<Self> {
        let mut header = Vec::new();
        let mut samples = BTreeMap::new();
        let mut seen = HashSet::new();
        let mut width = columns;
        let mut layout_cells = Vec::new();
        for cell in cells {
            let BlockKind::TableCell {
                row,
                column,
                row_span,
                col_span,
            } = cell.kind
            else {
                return None;
            };
            if row_span != 1 || col_span != 1 || !seen.insert((row, column)) {
                return None;
            }
            layout_cells.push((row, column, cell.text.as_str()));
            let text = cell.text.trim();
            if row == 0 {
                width = width.max(column.checked_add(1)?);
                header.push(Header {
                    column,
                    block_id: cell.block_id.clone(),
                    text: cell.text.clone(),
                });
            } else if row <= SAMPLE_ROWS && !text.is_empty() {
                samples.insert((column, row), text.to_owned());
            }
        }
        if width > MAX_COLUMNS || !header.iter().any(|h| !h.text.trim().is_empty()) {
            return None;
        }
        header.sort_by_key(|h| h.column);
        layout_cells.sort_unstable_by_key(|(row, column, _)| (*row, *column));
        let rule_typed = clairmap_rules::engine::rule_typed_columns(&layout_cells);
        Some(Self {
            header,
            width,
            rule_typed,
            samples,
            reused: None,
            reused_model: false,
        })
    }

    fn samples_of(&self, column: u32) -> impl Iterator<Item = &str> {
        self.samples
            .range((column, 1)..=(column, SAMPLE_ROWS))
            .map(|(_, text)| text.as_str())
    }

    /// 数据边界、字符限制与传输语义保持不变；模板命中时不组装这条消息。
    pub(super) fn user_message(&self) -> String {
        let lines: Vec<_> = self
            .header
            .iter()
            .enumerate()
            .map(|(index, h)| {
                let samples: Vec<String> = self
                    .samples_of(h.column)
                    .map(|text| text.chars().take(60).collect())
                    .collect();
                let header: String = h.text.trim().chars().take(80).collect();
                format!("{index}. {header} | {}", samples.join("；"))
            })
            .collect();
        template::wrap_data(&lines.join("\n"))
    }

    /// 全量表头（不采用提示词的截断版本），包含表宽、物理列号与字节长度。
    /// 缺列没有记录；显式空列有零长度记录。不同文档的块 ID、数据行坐标和样例都不进指纹。
    fn fingerprint(&self) -> [u8; 32] {
        let mut digest = Sha256::new();
        digest.update(b"clairmap/header-template/v1\0");
        digest.update(self.width.to_be_bytes());
        for h in &self.header {
            digest.update(h.column.to_be_bytes());
            digest.update((h.text.len() as u64).to_be_bytes());
            digest.update(h.text.as_bytes());
        }
        digest.finalize().into()
    }

    pub(super) fn check(&self, header: &Header, label: &str) -> Result<(), &'static str> {
        if header.text.trim().is_empty() {
            return Err("empty_header");
        }
        if !template::COLUMN_TYPES.contains(&label) || label == "other" {
            return Err("uncertain_type");
        }
        let novel = extract::column_access_type(label).is_some();
        if novel
            && clairmap_rules::engine::known_header(&header.text)
            && self.rule_typed.contains(&header.column)
        {
            return Err("known_header");
        }
        let mut samples = self.samples_of(header.column).peekable();
        let valid = if novel {
            // 列内可能混有异形值。发布时另行核对每个单元格。
            samples.any(|value| extract::column_value_fits(label, value))
        } else {
            samples.peek().is_some()
                && samples.all(|value| extract::column_value_fits(label, value))
        };
        if !valid {
            return Err("sample_mismatch");
        }
        Ok(())
    }

    pub(super) fn cache_key(&self, revision: &str, template: &str) -> [u8; 32] {
        let mut digest = Sha256::new();
        digest.update(b"clairmap/header-map-cache/v1\0");
        digest.update(self.fingerprint());
        digest.update(revision.as_bytes());
        digest.update([0]);
        digest.update(template.as_bytes());
        digest.finalize().into()
    }

    pub(super) fn cache(
        &self,
        tx: &mut crate::infra::db::Tx<'_>,
        revision: &str,
        template: &str,
        labels: &HashMap<&str, &str>,
    ) -> Result<(), SqlError> {
        if self.reused.is_some() {
            return Ok(());
        }
        let mapping: Mapping = self
            .header
            .iter()
            .filter_map(|h| Some((h.column, labels.get(h.block_id.as_str())?.to_string())))
            .collect();
        let value = serde_json::to_string(&mapping).map_err(|_| SqlError::row_shape(0))?;
        meta_set(
            tx,
            &auto_cache_key(&self.cache_key(revision, template)),
            &value,
        )?;
        Ok(())
    }

    /// 候选的提示词列序号必须指到该表真实拥有的同一个块，再重验样例。
    pub(super) fn check_candidate(
        &self,
        index: &str,
        block_id: Option<&str>,
        label: &str,
    ) -> Result<&Header, &'static str> {
        let h = index
            .parse::<usize>()
            .ok()
            .and_then(|i| self.header.get(i))
            .filter(|h| Some(h.block_id.as_str()) == block_id)
            .ok_or("column_owner")?;
        self.check(h, label)?;
        Ok(h)
    }

    pub(super) fn ground(&self, value: &serde_json::Value) -> Vec<Grounded> {
        let columns: Vec<_> = self
            .header
            .iter()
            .map(|h| (h.block_id.clone(), h.text.trim().to_owned()))
            .collect();
        ground::header_map(&columns, value)
    }

    /// 命中同一物理表头；本地路径重新生成当前表头的候选，样例和列归属仍走同一校验。
    pub(super) fn load_reuse(
        &mut self,
        view: &Query<'_>,
        automatic: Option<&[u8]>,
    ) -> Result<(), SqlError> {
        let explicit = store::header_template(view, &self.fingerprint())?;
        let mapping = if explicit.is_some() {
            explicit
        } else if let Some(key) = automatic {
            self.reused_model = true;
            meta_get(view, &auto_cache_key(key))?
        } else {
            None
        };
        let Some(mapping) = mapping else {
            self.reused_model = false;
            return Ok(());
        };
        let mapping: Mapping =
            serde_json::from_str(&mapping).map_err(|_| SqlError::row_shape(0))?;
        let mut mapped = Vec::with_capacity(mapping.len());
        for (column, label) in mapping {
            let index = self
                .header
                .binary_search_by_key(&column, |h| h.column)
                .map_err(|_| SqlError::row_shape(0))?;
            let h = &self.header[index];
            let mut item = Grounded::column(&h.block_id, h.text.trim(), index as u64, &label);
            item.reason = self
                .check_candidate(&item.value, item.block_id.as_deref(), &item.label)
                .err();
            mapped.push(item);
        }
        self.reused = Some(mapped);
        Ok(())
    }
}

fn auto_cache_key(key: &[u8]) -> String {
    format!("llm:auto_header_cache_v1:{}", hex_lower(key))
}

struct ConfirmationMapping {
    fingerprint: [u8; 32],
    mapping: Mapping,
    revoked: BTreeSet<u32>,
}

const REVOKED: &str = "revoked";
const APPLIED: &str = "applied";

fn column_revocation_key(document: &str, generation: u32, header: &str) -> String {
    format!("llm:header_revocation_v1:{document}:{generation}:{header}")
}

fn column_marker(value: &str) -> Option<(&str, i64)> {
    let (state, revision) = value.split_once(':')?;
    Some((state, revision.parse().ok()?))
}

/// 在撤销写事务内为当前表头登记记号，包含没有独立模型提及的列。
pub(crate) fn record_column_revocation(
    tx: &mut Tx<'_>,
    document: &str,
    header: &str,
) -> Result<(), SqlError> {
    let view = tx.query_view();
    let Some(ir) = parse::extraction_ir(&view, document)? else {
        return Ok(());
    };
    if parse::location_block(&view, document, ir.generation, header)?.is_some_and(|block| {
        block.parent_seq.is_some()
            && matches!(
                block.kind,
                BlockKind::TableCell {
                    row: 0,
                    row_span: 1,
                    col_span: 1,
                    ..
                }
            )
    }) {
        meta_set(
            tx,
            &column_revocation_key(document, ir.generation, header),
            &format!("{REVOKED}:{}", tx.hlc_packed()),
        )?;
    }
    Ok(())
}

/// 一份资料里用户撤销过、之后没有重新应用的列：表头块到最近一次撤销的时刻，各解析代合在一起。
pub(crate) fn column_revocations(
    view: &Query<'_>,
    document: &str,
) -> Result<BTreeMap<String, i64>, SqlError> {
    let mut output = BTreeMap::new();
    let prefix = format!("llm:header_revocation_v1:{document}:");
    let revoked = meta_scan(view, &prefix, |value| {
        Ok(column_marker(value)
            .filter(|(state, _)| *state == REVOKED)
            .map(|(_, revision)| revision))
    })?;
    for (key, revision) in revoked {
        if let Some((_, header)) = key.rsplit_once(':') {
            let last = output.entry(header.to_owned()).or_insert(revision);
            *last = revision.max(*last);
        }
    }
    Ok(output)
}

/// 与表头映射重新应用同事务，只清掉这次成功应用的列的记号。
pub(super) fn clear_reapplied_columns(
    tx: &mut Tx<'_>,
    document: &str,
    generation: u32,
    columns: &[extract::ColumnHint],
) -> Result<(), SqlError> {
    let value = format!("{APPLIED}:{}", tx.hlc_packed());
    for column in columns {
        let key = column_revocation_key(document, generation, &column.header_id);
        if meta_get(&tx.query_view(), &key)?.is_some() {
            meta_set(tx, &key, &value)?;
        }
    }
    Ok(())
}

fn unavailable() -> LlmError {
    LlmError::Conflict("该候选不是当前解析代次最近完成且通过核对的模型表头候选；请重新运行表头映射并选择通过的列候选".into())
}

/// 一次确认仅取同一真实调用、同一张物理表中通过复核的列。无法复核的锚点不会授权保存其他列。
fn load_confirmation(
    view: &Query<'_>,
    document: &str,
    candidate: &str,
) -> Result<Result<ConfirmationMapping, LlmError>, SqlError> {
    if !parse::latest_result_is_current(view, document)? {
        return Ok(Err(unavailable()));
    }
    let Some(input) = super::lifecycle::Input::current(view, document)? else {
        return Ok(Err(unavailable()));
    };
    let Some(head) = parse::extraction_ir(view, document)? else {
        return Ok(Err(unavailable()));
    };
    let Some(job) = store::latest_job_for(view, document, LlmTask::HeaderMap, None, true)? else {
        return Ok(Err(unavailable()));
    };
    if !super::lifecycle::readable(view, &job, &input)? {
        return Ok(Err(unavailable()));
    }
    let rows = store::confirmable_header_call(view, &job.job_id, candidate, input.generation)?;
    let Some(header_id) = rows
        .iter()
        .find(|r| r.candidate_id == candidate)
        .and_then(|r| r.block_id.as_deref())
    else {
        return Ok(Err(unavailable()));
    };
    let blocks = parse::text_blocks_at(view, document, input.generation, BLOCK_LIMIT)?;
    if head.blocks != blocks.len() as u64 {
        return Ok(Err(unavailable()));
    }
    let Some(table) = tables(&blocks)
        .into_iter()
        .find(|table| table.header.iter().any(|h| h.block_id == header_id))
    else {
        return Ok(Err(unavailable()));
    };
    let mut mapping = Mapping::new();
    let mut revoked = BTreeSet::new();
    let mut check_tombstones = Vec::new();
    let mut anchored = false;
    for row in &rows {
        if row.state != "accepted" || row.reason.is_some() {
            continue;
        }
        if let Ok(h) = table.check_candidate(&row.value, row.block_id.as_deref(), &row.label) {
            anchored |= row.candidate_id == candidate;
            if mapping.insert(h.column, row.label.clone()).is_some() {
                return Ok(Err(unavailable()));
            }
            let key = column_revocation_key(document, input.generation, &h.block_id);
            let marker = meta_get(view, &key)?;
            match marker.as_deref().and_then(column_marker) {
                Some((REVOKED, revision)) if revision > job.updated_hlc => {
                    revoked.insert(h.column);
                }
                Some((APPLIED, revision)) => check_tombstones.push((h, revision)),
                _ => check_tombstones.push((h, job.updated_hlc)),
            }
        }
    }
    if !anchored {
        return Ok(Err(unavailable()));
    }
    if !check_tombstones.is_empty() {
        // 块 ID 可以跨解析代次重用。墓碑须晚于本次映射，也须晚于已有的重新应用记号。
        let retired = extract::retired_model_headers_since(view, document, job.updated_hlc)?;
        revoked.extend(
            check_tombstones
                .into_iter()
                .filter(|(h, after)| {
                    retired
                        .get(&h.block_id)
                        .is_some_and(|revision| revision > after)
                })
                .map(|(h, _)| h.column),
        );
    }
    Ok(Ok(ConfirmationMapping {
        fingerprint: table.fingerprint(),
        mapping,
        revoked,
    }))
}

pub(crate) fn validate_candidate_id(candidate: &str) -> Result<(), LlmError> {
    if !is_uuid_v7(candidate) {
        return Err(LlmError::Usage("需要完整的列候选 ID（UUIDv7）".into()));
    }
    Ok(())
}

struct Selection {
    fingerprint: [u8; 32],
    mapping: Mapping,
    removed_columns: Vec<LlmTemplateColumn>,
    restored_columns: Vec<LlmTemplateColumn>,
}

fn requested_columns(
    values: &[String],
    is_allowed: impl Fn(&u32) -> bool,
    invalid: &str,
) -> Result<BTreeSet<u32>, LlmError> {
    values
        .iter()
        .map(|number| {
            number
                .parse::<u32>()
                .ok()
                .and_then(|column| column.checked_sub(1))
                .filter(&is_allowed)
                .ok_or_else(|| LlmError::Usage(invalid.into()))
        })
        .collect()
}

impl ConfirmationMapping {
    fn scope(&self) -> Result<String, SqlError> {
        serde_json::to_string(&(&self.mapping, &self.revoked)).map_err(|_| SqlError::row_shape(0))
    }

    fn select(self, keep: &[String], drop: &[String]) -> Result<Selection, LlmError> {
        let keep = requested_columns(
            keep,
            |column| self.revoked.contains(column),
            "只能加回本表已撤销的列，请用确认页中从 1 起算的列号",
        )?;
        let drop = requested_columns(
            drop,
            |column| self.mapping.contains_key(column),
            "只能排除本表通过核对的列，请用确认页中从 1 起算的列号",
        )?;
        if !keep.is_disjoint(&drop) {
            return Err(LlmError::Usage("同一列不能同时加回和排除".into()));
        }
        let mut selection = Selection {
            fingerprint: self.fingerprint,
            mapping: Mapping::new(),
            removed_columns: Vec::new(),
            restored_columns: Vec::new(),
        };
        for (column, label) in self.mapping {
            let revoked = self.revoked.contains(&column);
            if drop.contains(&column) || (revoked && !keep.contains(&column)) {
                selection.removed_columns.push(LlmTemplateColumn {
                    column: column + 1,
                    label,
                    user_excluded: !revoked,
                });
                continue;
            }
            if revoked {
                selection.restored_columns.push(LlmTemplateColumn {
                    column: column + 1,
                    label: label.clone(),
                    user_excluded: false,
                });
            }
            selection.mapping.insert(column, label);
        }
        Ok(selection)
    }

    fn select_for_save(self, params: &LlmTemplateSaveParams) -> Result<Selection, LlmError> {
        let selection = self.select(&params.keep_column, &params.drop_column)?;
        if selection.mapping.is_empty() {
            return Err(LlmError::Usage("保存模板至少要选择一列".into()));
        }
        Ok(selection)
    }
}

pub(crate) fn preview(
    session: &ProjectSession,
    document: &str,
    candidate: &str,
) -> Result<LlmTemplatePreviewResult, LlmError> {
    let confirmed = session
        .db
        .read(|view| load_confirmation(view, document, candidate))??;
    let if_columns = confirmed.scope()?;
    let selection = confirmed.select(&[], &[])?;
    Ok(LlmTemplatePreviewResult {
        columns: selection.mapping.len() as u32,
        included_columns: selection
            .mapping
            .into_iter()
            .map(|(column, label)| LlmTemplateColumn {
                column: column + 1,
                label,
                user_excluded: false,
            })
            .collect(),
        removed_columns: selection.removed_columns,
        if_columns,
    })
}

fn checked_scope(
    confirmed: &ConfirmationMapping,
    expected: Option<&str>,
) -> Result<String, LlmError> {
    let scope = confirmed.scope()?;
    if expected.is_some_and(|expected| expected != scope) {
        return Err(LlmError::Conflict(
            "拟保存的列已变化，请重新核对并选择要保存的列".into(),
        ));
    }
    Ok(scope)
}

/// 确认只展示列号和类型，同时固定确认时的范围。
pub(crate) fn confirmation_text(
    session: &ProjectSession,
    document: &str,
    params: &LlmTemplateSaveParams,
) -> Result<(String, String), LlmError> {
    let confirmed = session
        .db
        .read(|view| load_confirmation(view, document, &params.candidate))??;
    let scope = checked_scope(&confirmed, params.if_columns.as_deref())?;
    let selection = confirmed.select_for_save(params)?;
    let columns: Vec<_> = selection
        .mapping
        .iter()
        .map(|(col, label)| format!("第 {} 列：{label}", col + 1))
        .collect();
    let mut text = format!(
        "保存该表为项目映射模板（同指纹的既有模板将被替换）。其他表仅在表头匹配且当前样例通过校验时复用。\n{}",
        columns.join("；")
    );
    for entry in &selection.removed_columns {
        let _ = write!(
            text,
            "\n去掉了：第 {} 列（{}{}）",
            entry.column,
            entry.name_zh(),
            entry.exclusion_suffix_zh()
        );
    }
    for entry in &selection.restored_columns {
        let _ = write!(
            text,
            "\n加回了：第 {} 列（{}）",
            entry.column,
            entry.name_zh()
        );
    }
    if session.via == Via::Cli {
        text.push_str("\n升级前的部分撤销可能无法识别。如需排除其他列，请取消后用 --drop-column <列号> 重新运行。");
    }
    Ok((text, scope))
}

fn audit_columns(columns: &[LlmTemplateColumn]) -> Vec<String> {
    columns
        .iter()
        .map(|entry| format!("{}:{}", entry.column, entry.label))
        .collect()
}

/// 唯一写入入口。确认对话框固定项目、文档与候选 ID；事务内重新加载候选和当前解析，而不是信任参数里的映射。
pub(crate) fn save_confirmed(
    session: &ProjectSession,
    document: &str,
    params: &LlmTemplateSaveParams,
) -> Result<LlmTemplateSaveResult, LlmError> {
    let detail = || {
        AuditDetail::new()
            .label("op", "header_template_save")
            .id("document_id", document)
            .id("candidate_id", &params.candidate)
    };
    Ok(session.db.write(
        OpSpec::new(AuditAction::LlmQueueChange, session.via)
            .target(session.id.clone())
            .detail(detail()),
        |tx| -> Result<LlmTemplateSaveResult, LlmError> {
            let confirmed = load_confirmation(&tx.query_view(), document, &params.candidate)??;
            checked_scope(&confirmed, params.if_columns.as_deref())?;
            let selection = confirmed.select_for_save(params)?;
            let mapping =
                serde_json::to_string(&selection.mapping).map_err(|_| SqlError::row_shape(0))?;
            let changed = store::save_header_template(tx, &selection.fingerprint, &mapping)?;
            let columns = selection.mapping.len() as u32;
            tx.set_detail(
                detail()
                    .count("columns", u64::from(columns))
                    .ids("removed_columns", audit_columns(&selection.removed_columns))
                    .ids(
                        "restored_columns",
                        audit_columns(&selection.restored_columns),
                    )
                    .flag("changed", changed),
            );
            Ok(LlmTemplateSaveResult {
                columns,
                changed,
                removed_columns: selection.removed_columns,
                restored_columns: selection.restored_columns,
            })
        },
    )?)
}

/// 注册表审计和 CLI Schema 测试：用项目库中的合成模型候选，不访问服务、不自动确认。
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn seed_confirmable_header(
    session: &ProjectSession,
    document: &str,
) -> Result<String, LlmError> {
    use crate::infra::ids::uuid_v7;
    let new_id = || uuid_v7().map_err(|_| LlmError::Db("无法生成示例 ID".into()));
    let job_id = new_id()?;
    let call_id = new_id()?;
    let candidate_id = new_id()?;
    let spec = OpSpec::new(AuditAction::LlmQueueChange, session.via)
        .target(session.id.clone())
        .detail(AuditDetail::new().label("op", "test_seed"));
    session.db.write(spec, |tx| -> Result<(), LlmError> {
        parse::seed_current_text(
            tx,
            document,
            &[
                ("table", Some(r#"{"rows":2,"columns":1}"#), "", None),
                (
                    "table_cell",
                    Some(r#"{"row":0,"column":0,"row_span":1,"col_span":1}"#),
                    "姓名",
                    Some(0),
                ),
                (
                    "table_cell",
                    Some(r#"{"row":1,"column":0,"row_span":1,"col_span":1}"#),
                    "王小明",
                    Some(0),
                ),
            ],
        )?;
        let view = tx.query_view();
        let generation = parse::extraction_ir(&view, document)?
            .ok_or_else(|| SqlError::row_shape(0))?
            .generation;
        let block_id = parse::text_blocks_at(&view, document, generation, BLOCK_LIMIT)?
            .into_iter()
            .nth(1)
            .ok_or_else(|| SqlError::row_shape(0))?
            .block_id;
        store::insert_job(tx, &job_id, LlmTask::HeaderMap, document, 1, None)?;
        store::insert_call(
            tx,
            &store::NewCall {
                call_id: &call_id,
                job_id: &job_id,
                chunk: 0,
                attempt: 1,
                config_name: "fixture",
                protocol: "openai",
                model: "fixture",
                kind: "local",
                template: "header_map@3",
                params: &serde_json::json!({"parse_generation": generation}).to_string(),
                input_sha256: "fixture",
                request: "",
            },
        )?;
        store::finish_call(
            tx,
            &call_id,
            &store::CallEnd {
                status: "ok",
                address_class: None,
                output: None,
                error_class: None,
                prompt_tokens: None,
                output_tokens: None,
                duration_ms: 0,
            },
        )?;
        store::insert_candidate(
            tx,
            &store::CandidateRow {
                candidate_id: candidate_id.clone(),
                job_id: job_id.clone(),
                call_id: call_id.clone(),
                document_id: document.to_owned(),
                task: LlmTask::HeaderMap,
                kind: "column".into(),
                label: "person".into(),
                value: "0".into(),
                block_id: Some(block_id),
                offset: Some(0),
                length: Some(2),
                evidence: Some("姓名".into()),
                from_text: None,
                to_text: None,
                state: "accepted".into(),
                reason: None,
                config_name: "fixture".into(),
                model: "fixture".into(),
                template: "header_map@3".into(),
            },
        )?;
        store::end_job(tx, &job_id, store::DONE, None)?;
        Ok(())
    })?;
    Ok(candidate_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(column: u32, row: u32, text: &str, block_id: &str) -> TextBlock {
        TextBlock {
            seq: 1,
            block_id: block_id.to_owned(),
            parent_seq: Some(0),
            kind: BlockKind::TableCell {
                row,
                column,
                row_span: 1,
                col_span: 1,
            },
            text: text.to_owned(),
        }
    }

    #[test]
    fn plg_004_llm_006_fingerprint_preserves_order_width_and_empty_positions() {
        let a = cell(0, 0, "a", "a");
        let b = cell(2, 0, "b", "b");
        let c = cell(1, 0, "", "c");
        let x = cell(0, 1, "王小明", "x");
        let hash = |width, blocks: &[&TextBlock]| {
            Table::from_cells(width, blocks)
                .expect("有效表头")
                .fingerprint()
        };
        let original = hash(3, &[&a, &b, &x]);
        assert_eq!(original, hash(3, &[&b, &x, &a]));
        assert_eq!(
            original,
            hash(
                3,
                &[
                    &cell(0, 0, "a", "other"),
                    &b,
                    &cell(0, 2, "无关样例", "x"),
                    &cell(4, 3, "只有数据行扩列", "y")
                ]
            )
        );
        assert_ne!(original, hash(4, &[&a, &b, &x]));
        assert_ne!(original, hash(3, &[&a, &b, &c, &x]));
        assert_ne!(original, hash(3, &[&a, &cell(1, 0, "b", "b"), &x]));
        assert_ne!(
            original,
            hash(3, &[&cell(0, 0, "b", "a"), &cell(2, 0, "a", "b"), &x])
        );
        assert_ne!(original, hash(3, &[&cell(0, 0, "a ", "a"), &b, &x]));
    }

    #[test]
    fn plg_004_llm_006_refuses_spans_duplicates_unowned_and_uncertain_columns() {
        let a = cell(0, 0, "姓名", "a");
        let blank = cell(1, 0, "  ", "blank");
        let x = cell(0, 1, "王小明", "x");
        let blank_sample = cell(1, 1, "王小明", "blank-sample");
        let mut merged = cell(0, 4, "不在样例行内", "merged");
        if let BlockKind::TableCell { col_span, .. } = &mut merged.kind {
            *col_span = 2;
        }
        assert!(Table::from_cells(2, &[&a, &x, &merged]).is_none());
        assert!(Table::from_cells(2, &[&a, &x, &x]).is_none());
        let table = Table::from_cells(2, &[&a, &blank, &x, &blank_sample]).expect("有效表头");
        assert!(table.check_candidate("0", Some("a"), "person").is_ok());
        assert_eq!(
            table.check_candidate("0", Some("blank"), "person").err(),
            Some("column_owner")
        );
        assert_eq!(
            table.check_candidate("0", Some("a"), "other").err(),
            Some("uncertain_type")
        );
        assert_eq!(
            table.check_candidate("1", Some("blank"), "person").err(),
            Some("empty_header")
        );
        let no_sample =
            Table::from_cells(2, &[&a, &blank, &cell(0, 1, "", "x")]).expect("有效表头");
        assert_eq!(
            no_sample.check_candidate("0", Some("a"), "person").err(),
            Some("sample_mismatch")
        );
    }
}
