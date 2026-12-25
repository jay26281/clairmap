//! 解析模块的存储：`prs_` 表的 SQL。本模块私有（ARC-005），只放 SQL：不开事务、不提交、不做业务判断。
//!
//! 写入只在调用方已开启的写事务里进行（`Tx`，带审计的写入口或长操作 `parse` 的写事务）；读取用 `Query`，事务里的读取用
//! `Tx::query_view()`。三张表都是 L 类，没有五列元数据，也没有墓碑：换代是整代删除（D54 第 5 点），不置 `deleted`。
//!
//! 本模块不引用 `ing_` 与 `job_` 的表（ARC-005；xtask R2）：文档的输入与出处在 `modules::ingest`，任务与尝试记录在
//! `infra::jobs`，需要它们的函数都由 `mod.rs` 里的公开函数组合。表与列的含义见 `migrations/0001_prs.sql`。
//!
//! 数值在库里是 `INTEGER`（有符号 64 位），在接口上是 `u64`：[`to_i64`] 与 [`to_u64`] 做饱和转换。
//! 口令本 `prs_password` 的 SQL 在 `passwords`（切片 5；口令只在那里进出，别的文件不读 `secret` 列）；
//! OCR 缓存 `prs_ocr_cache` 的 SQL 在 `ocr_cache`（切片 7，ADR-0038 D86）。

mod ocr_cache;
mod passwords;
#[cfg(test)]
mod tests;

pub(super) use self::ocr_cache::{cache_stats, clear_cache, document_cache, upsert_cache};

#[allow(unused_imports)]
pub(super) use self::passwords::{
    CAPACITY, PasswordRow, SECRET_MAX_BYTES, count_passwords, delete_all_passwords,
    delete_password, find_password, find_password_by_secret, find_passwords_by_prefix,
    insert_password, list_passwords, mark_password_success, touch_password,
};

use std::collections::BTreeMap;
use std::sync::LazyLock;

use clairmap_contracts::ir::{
    BlockKind, ExternalRefKind, FieldStructure, HiddenReason, Locator, QualityFlag, RevisionChange,
    TextOrigin,
};

use crate::infra::db::{Param, Query, Row, SqlError, Tx};

/// 列里的文本不合契约（库被改过或程序有缺陷）：按“列类型不符”报错，只带列号，不带行内容。
fn corrupt(index: usize) -> SqlError {
    SqlError::row_shape(index)
}

/// 枚举的序列化文本（不带引号，如 `native`、`row`、`paragraph`）：`serde_json::to_value` 得到的字符串。
pub(crate) fn enum_text<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// 枚举的序列化文本转回枚举。既认不带引号的文本（`native`），也认 JSON 字符串（`"native"`，第一版写入的形态）。
pub(crate) fn enum_from_text<T: serde::de::DeserializeOwned>(text: &str) -> Option<T> {
    if let Ok(value) = serde_json::from_str::<T>(text) {
        return Some(value);
    }
    serde_json::from_value::<T>(serde_json::Value::String(text.to_string())).ok()
}

/// `u64` 存进 `INTEGER` 列（超出有符号 64 位时饱和）。
pub(crate) fn to_i64(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// 从 `INTEGER` 列读出 `u64`（负数视为 0：库里的计数不会是负的，由 CHECK 保证）。
pub(crate) fn to_u64(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

/// 从 `INTEGER` 列读出 `u32`（代次、序号；越界按边界值）。
pub(crate) fn to_u32(value: i64) -> u32 {
    u32::try_from(value.max(0)).unwrap_or(u32::MAX)
}

// ---------------------------------------------------------------------------------------------
// 行类型
// ---------------------------------------------------------------------------------------------

/// 一代结果的新头（[`insert_result`] 的输入）。身份字段（文档 ID、代次、任务 ID、解析器、声明扩展名）来自核心的记录与登记，
/// 识别结果来自 worker（已经过校验：`detected` 至多 64 个字符、不含 NUL）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NewResult<'a> {
    pub(crate) document_id: &'a str,
    pub(crate) generation: u32,
    /// `current` 或 `unsupported`（新写入的一代不会是 `superseded`；常量见 [`crate::modules::parse::RESULT_CURRENT`] 等）。
    pub(crate) state: &'a str,
    pub(crate) task_id: &'a str,
    pub(crate) parser_id: Option<&'a str>,
    pub(crate) parser_version: Option<&'a str>,
    pub(crate) detected: Option<&'a str>,
    /// `TextEncoding` 的序列化文本（`utf-8` 等）。
    pub(crate) encoding: Option<&'a str>,
    pub(crate) declared_extension: Option<&'a str>,
    pub(crate) extension_mismatch: bool,
    /// 质量标记的 JSON 数组文本（`serde_json::to_string(&[QualityFlag])`）。
    pub(crate) quality: Option<&'a str>,
    pub(crate) blocks: u64,
    pub(crate) omitted_blocks: u64,
    pub(crate) omitted_bytes: u64,
    pub(crate) external_refs: u64,
}

/// 一个待落库的块（[`insert_block`] 的输入）。`seq` 是到达序号，`parent_seq` 是父块的到达序号（一定更小或为空）。
#[derive(Clone, PartialEq)]
pub(crate) struct NewBlock<'a> {
    pub(crate) document_id: &'a str,
    pub(crate) generation: u32,
    pub(crate) seq: u32,
    pub(crate) block_id: &'a str,
    pub(crate) parent_seq: Option<u32>,
    pub(crate) kind: &'a BlockKind,
    pub(crate) text: &'a str,
    pub(crate) locator: &'a Locator,
    pub(crate) hidden: Option<HiddenReason>,
    pub(crate) origin: TextOrigin,
    pub(crate) confidence: Option<f32>,
}

/// 一代里某一种块类型的块数（`doc show` 的“条目数”：容器文档的 `member` 块数，D61 第 7 点）。
pub(crate) fn count_kind(
    view: &Query<'_>,
    document_id: &str,
    generation: u32,
    kind: &str,
) -> Result<u64, SqlError> {
    view.query_i64(
        "SELECT count(*) FROM prs_block WHERE document_id = ?1 AND generation = ?2 AND kind = ?3",
        &[
            Param::from(document_id),
            Param::from(i64::from(generation)),
            Param::from(kind),
        ],
    )
    .map(to_u64)
}

/// 一组块的计数（[`block_tallies`] 的一行）：块类型、隐藏原因、文本来源相同的块数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BlockTally {
    /// 块类型（`BlockKind` 的 `type` 标签）。
    pub(crate) kind: String,
    /// 隐藏原因；可见为空。
    pub(crate) hidden: Option<HiddenReason>,
    /// 文本来源；读不出时为空。
    pub(crate) origin: Option<TextOrigin>,
    /// 块数。
    pub(crate) count: u64,
}

/// 一代里各块按（类型，隐藏原因，来源）分组的计数（`doc show` 的按格式统计，ADR-0038 D89 第 1 点）。分组数受块类型与
/// 枚举的取值所限，与块数无关。
pub(crate) fn block_tallies(
    view: &Query<'_>,
    document_id: &str,
    generation: u32,
) -> Result<Vec<BlockTally>, SqlError> {
    view.query_all(
        "SELECT kind, hidden, origin, count(*) FROM prs_block \
         WHERE document_id = ?1 AND generation = ?2 GROUP BY kind, hidden, origin",
        &[Param::from(document_id), Param::from(i64::from(generation))],
        |row| {
            Ok(BlockTally {
                kind: row.get_text(0)?,
                hidden: row.get_opt_text(1)?.as_deref().and_then(enum_from_text),
                origin: enum_from_text(&row.get_text(2)?),
                count: to_u64(row.get_i64(3)?),
            })
        },
    )
}

/// 一代里某种修订（`inserted` / `deleted`）的块数。`attrs` 是键有序、紧凑的 JSON 对象（[`kind_columns`]），作者等
/// 字符串值里的引号都转义过，所以按带引号的 `"change":"…"` 子串匹配不会误中资料内容。
pub(crate) fn count_revisions(
    view: &Query<'_>,
    document_id: &str,
    generation: u32,
    change: RevisionChange,
) -> Result<u64, SqlError> {
    let needle = format!("\"change\":\"{}\"", enum_text(&change));
    view.query_i64(
        "SELECT count(*) FROM prs_block WHERE document_id = ?1 AND generation = ?2 \
         AND kind = 'revision' AND instr(attrs, ?3) > 0",
        &[
            Param::from(document_id),
            Param::from(i64::from(generation)),
            Param::from(needle.as_str()),
        ],
    )
    .map(to_u64)
}

/// 一代里带块的幻灯片数（`locator.slide` 的不同取值）；`hidden` 给出时只数有该隐藏原因的块的幻灯片。
pub(crate) fn count_slides(
    view: &Query<'_>,
    document_id: &str,
    generation: u32,
    hidden: Option<HiddenReason>,
) -> Result<u64, SqlError> {
    let reason = hidden.map(|reason| enum_text(&reason));
    view.query_i64(
        "SELECT count(DISTINCT slide) FROM prs_block WHERE document_id = ?1 AND generation = ?2 \
         AND slide IS NOT NULL AND (?3 IS NULL OR hidden = ?3)",
        &[
            Param::from(document_id),
            Param::from(i64::from(generation)),
            Param::from(reason.as_deref()),
        ],
    )
    .map(to_u64)
}

/// 一代里名为 `name` 的第一个 `metadata` 块的文本按非负整数读（解析器自己算出的计数，如 `page_count`、`slide_count`）；
/// 没有该块或文本不是整数时为 `None`。
pub(crate) fn metadata_count(
    view: &Query<'_>,
    document_id: &str,
    generation: u32,
    name: &str,
) -> Result<Option<u64>, SqlError> {
    let (_, attrs) = kind_columns(&BlockKind::Metadata {
        name: name.to_string(),
    });
    let text = view.query_opt(
        "SELECT text FROM prs_block WHERE document_id = ?1 AND generation = ?2 \
         AND kind = 'metadata' AND attrs = ?3 ORDER BY seq LIMIT 1",
        &[
            Param::from(document_id),
            Param::from(i64::from(generation)),
            Param::from(attrs.as_deref()),
        ],
        |row| row.get_text(0),
    )?;
    Ok(text.and_then(|text| text.trim().parse().ok()))
}

/// 一个待落库的外部引用。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NewExternalRef<'a> {
    pub(crate) document_id: &'a str,
    pub(crate) generation: u32,
    pub(crate) seq: u32,
    pub(crate) kind: ExternalRefKind,
    pub(crate) target: &'a str,
    pub(crate) block_seq: Option<u32>,
}

/// 读回的一代结果摘要（`prs_result` 一行）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResultRow {
    pub(crate) document_id: String,
    pub(crate) generation: u32,
    pub(crate) state: String,
    pub(crate) task_id: String,
    pub(crate) parser_id: Option<String>,
    pub(crate) parser_version: Option<String>,
    pub(crate) detected: Option<String>,
    pub(crate) encoding: Option<String>,
    pub(crate) declared_extension: Option<String>,
    pub(crate) extension_mismatch: bool,
    /// 质量标记的 JSON 数组文本。
    pub(crate) quality: Option<String>,
    pub(crate) blocks: u64,
    pub(crate) omitted_blocks: u64,
    pub(crate) omitted_bytes: u64,
    pub(crate) external_refs: u64,
    pub(crate) created_hlc: i64,
}

/// 读回的一块（`prs_block` 一行）。`kind` 已由 `kind` 与 `attrs` 两列重组为 [`BlockKind`]。
#[derive(Clone, PartialEq)]
pub(crate) struct BlockRow {
    pub(crate) seq: u32,
    pub(crate) block_id: String,
    pub(crate) parent_seq: Option<u32>,
    pub(crate) kind: BlockKind,
    pub(crate) text: String,
    pub(crate) locator: Locator,
    pub(crate) hidden: Option<HiddenReason>,
    pub(crate) origin: TextOrigin,
    pub(crate) confidence: Option<f32>,
}

/// 读回的一个外部引用。
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code, reason = "测试读回核对外部引用的列"))]
pub(crate) struct ExternalRefRow {
    pub(crate) seq: u32,
    pub(crate) kind: ExternalRefKind,
    pub(crate) target: String,
    pub(crate) block_seq: Option<u32>,
}

// ---------------------------------------------------------------------------------------------
// 写入
// ---------------------------------------------------------------------------------------------

/// 写一代的结果摘要行（[`NewResult`]）。主键 `(document_id, generation)` 已存在时违反约束（调用方保证同一代只写一次）。
pub(crate) fn insert_result(tx: &mut Tx<'_>, result: &NewResult<'_>) -> Result<(), SqlError> {
    let mut params: Vec<Param<'_>> = Vec::with_capacity(16);
    params.push(Param::from(result.document_id));
    params.push(Param::from(i64::from(result.generation)));
    params.push(Param::from(result.state));
    params.push(Param::from(result.task_id));
    params.push(Param::from(result.parser_id));
    params.push(Param::from(result.parser_version));
    params.push(Param::from(result.detected));
    params.push(Param::from(result.encoding));
    params.push(Param::from(result.declared_extension));
    params.push(Param::from(result.extension_mismatch));
    params.push(Param::from(result.quality));
    params.push(Param::from(to_i64(result.blocks)));
    params.push(Param::from(to_i64(result.omitted_blocks)));
    params.push(Param::from(to_i64(result.omitted_bytes)));
    params.push(Param::from(to_i64(result.external_refs)));
    params.push(Param::from(tx.hlc_packed()));
    let client_id = tx.client_id().to_string();
    params.push(Param::from(client_id.as_str()));
    tx.execute(
        "INSERT INTO prs_result (document_id, generation, state, task_id, parser_id, parser_version, \
             detected, encoding, declared_extension, extension_mismatch, quality, blocks, omitted_blocks, \
             omitted_bytes, external_refs, created_hlc, created_by) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
        &params,
    )?;
    Ok(())
}

/// 写成功代次的读法摘要（D201；与结果行同一事务）。
pub(super) fn set_read_as(
    tx: &mut Tx<'_>,
    document: &str,
    generation: u32,
    table: bool,
    from: Option<u32>,
    content: Option<&str>,
) -> Result<(), SqlError> {
    tx.execute(
        "UPDATE prs_result SET read_as = ?3, read_as_from_generation = ?4, \
         read_as_table_content = ?5 WHERE document_id = ?1 AND generation = ?2",
        &[
            Param::from(document),
            Param::from(i64::from(generation)),
            Param::from(table.then_some("table")),
            Param::from(from.map(i64::from)),
            Param::from(content),
        ],
    )?;
    Ok(())
}

/// 本代读法的起始代次：与将被取代的成功代次同读法时沿用它的值，不同时是本代。等口令的结果行也是 `current`，但它没有
/// 切换读法，跳过。注销过的没有生效代次，与注销前最后成功的一代比。没有上一个成功代次时，指定过读法的从本代算起，默认读法不设边界。
pub(super) fn read_as_boundary(
    view: &Query<'_>,
    document: &str,
    generation: u32,
    table: bool,
) -> Result<Option<u32>, SqlError> {
    let previous = view.query_opt(
        "SELECT read_as IS NOT NULL, read_as_from_generation FROM prs_result \
         WHERE document_id = ?1 AND generation < ?2 AND state IN ('current', 'superseded') \
           AND parser_id IS NOT NULL \
           AND (quality IS NULL OR instr(quality, '\"password_required\"') = 0) \
         ORDER BY state = 'current' DESC, generation DESC LIMIT 1",
        &[Param::from(document), Param::from(i64::from(generation))],
        |row| Ok((row.get_i64(0)? != 0, row.get_opt_i64(1)?.map(to_u32))),
    )?;
    Ok(match previous {
        Some((same, from)) if same == table => from,
        Some(_) => Some(generation),
        None => table.then_some(generation),
    })
}

const READING_COLUMNS: &str = "document_id, generation, read_as IS NOT NULL, detected, \
     read_as_table_content, quality, omitted_blocks";

fn reading_row(row: &Row<'_>) -> Result<(String, super::read_as::Published), SqlError> {
    let quality = row.get_opt_text(5)?;
    Ok((
        row.get_text(0)?,
        super::read_as::Published {
            generation: to_u32(row.get_i64(1)?),
            table: row.get_i64(2)? != 0,
            detected: row.get_opt_text(3)?,
            content: super::read_as::content_of(row.get_opt_text(4)?),
            partial: super::read_as::is_partial(quality.as_deref(), row.get_i64(6)?),
        },
    ))
}

/// 各（文档，代次）的读法摘要；旧代让位之后摘要行还在，照样读得到。
pub(super) fn published_readings(
    view: &Query<'_>,
    generations: &[(&str, u32)],
) -> Result<BTreeMap<(String, u32), super::read_as::Published>, SqlError> {
    let mut out = BTreeMap::new();
    for chunk in generations.chunks(500) {
        let keys = serde_json::to_string(chunk).map_err(|_| SqlError::row_shape(0))?;
        let rows = view.query_all(
            &format!(
                "SELECT {READING_COLUMNS} FROM json_each(?1) j CROSS JOIN prs_result \
                 ON document_id = json_extract(j.value, '$[0]') \
                 AND generation = json_extract(j.value, '$[1]')"
            ),
            &[keys.as_str().into()],
            reading_row,
        )?;
        out.extend(
            rows.into_iter()
                .map(|(document, row)| ((document, row.generation), row)),
        );
    }
    Ok(out)
}

/// 当前生效的结果记着的读法起始代次。
pub(super) fn current_read_as_from(
    view: &Query<'_>,
    document: &str,
) -> Result<Option<u32>, SqlError> {
    Ok(view
        .query_opt(
            "SELECT read_as_from_generation FROM prs_result \
             WHERE document_id = ?1 AND state = 'current' \
               AND (quality IS NULL OR instr(quality, '\"password_required\"') = 0) \
             ORDER BY generation DESC LIMIT 1",
            &[document.into()],
            |row| row.get_opt_i64(0),
        )?
        .flatten()
        .map(to_u32))
}

/// 当前生效的结果的读法摘要；等口令的行也是 `current`，但不是成功的结果，跳过。
pub(super) fn current_reading(
    view: &Query<'_>,
    document: &str,
) -> Result<Option<super::read_as::Published>, SqlError> {
    Ok(view
        .query_opt(
            &format!(
                "SELECT {READING_COLUMNS} FROM prs_result \
                 WHERE document_id = ?1 AND state = 'current' \
                   AND (quality IS NULL OR instr(quality, '\"password_required\"') = 0) \
                 ORDER BY generation DESC LIMIT 1"
            ),
            &[document.into()],
            reading_row,
        )?
        .map(|(_, reading)| reading))
}

pub(super) fn retire_document(tx: &mut Tx<'_>, document: &str) -> Result<(), SqlError> {
    let params = [Param::from(document)];
    tx.execute("DELETE FROM prs_external_ref WHERE document_id=?1", &params)?;
    tx.execute("DELETE FROM prs_block WHERE document_id=?1", &params)?;
    tx.execute("DELETE FROM prs_ocr_cache WHERE document_id=?1", &params)?;
    tx.execute(
        "UPDATE prs_result SET state='superseded' WHERE document_id=?1",
        &params,
    )?;
    Ok(())
}

/// 把一代的结果改成 `superseded`（新一代已成功提交，同一事务里随后 [`delete_generation`] 删它的块）。
/// 返回改到的行数：不是 1 说明没有这一代（新一代是第一代，或旧一代本来就不存在）。
pub(crate) fn mark_superseded(
    tx: &mut Tx<'_>,
    document_id: &str,
    generation: u32,
) -> Result<usize, SqlError> {
    tx.execute(
        "UPDATE prs_result SET state = 'superseded' \
         WHERE document_id = ?1 AND generation = ?2 AND state = 'current'",
        &[Param::from(document_id), Param::from(i64::from(generation))],
    )
}

/// 删掉一代的块与外部引用（块、引用随 `prs_result` 的外键级联，所以删结果行即删全部；这里显式删三代的东西，
/// 不依赖级联，也便于 `unsupported` 行没有块时照常调用）。返回删掉的结果行数（0 或 1）。
///
/// D54 第 5 点：新一代成功之后上一代的块删掉、只留摘要行——所以**不**对上一代调用这个函数，只对“失败的尝试留下的残片”
/// 与“被新一代取代的 `unsupported` 行”调用（`unsupported` 行在新一代写入时按 D51 第 6 点的语义删除：它没有块）。
pub(crate) fn delete_generation(
    tx: &mut Tx<'_>,
    document_id: &str,
    generation: u32,
) -> Result<usize, SqlError> {
    tx.execute(
        "DELETE FROM prs_external_ref WHERE document_id = ?1 AND generation = ?2",
        &[Param::from(document_id), Param::from(i64::from(generation))],
    )?;
    tx.execute(
        "DELETE FROM prs_block WHERE document_id = ?1 AND generation = ?2",
        &[Param::from(document_id), Param::from(i64::from(generation))],
    )?;
    tx.execute(
        "DELETE FROM prs_result WHERE document_id = ?1 AND generation = ?2",
        &[Param::from(document_id), Param::from(i64::from(generation))],
    )
}

/// 只删一代的块与外部引用，保留结果行（把一代从“有块”变成“没有块”，不改状态）。D54 第 5 点：新一代成功后对上一代调用它，
/// 摘要行留着（`superseded`），块与外部引用删掉。
pub(crate) fn delete_blocks(
    tx: &mut Tx<'_>,
    document_id: &str,
    generation: u32,
) -> Result<(), SqlError> {
    tx.execute(
        "DELETE FROM prs_external_ref WHERE document_id = ?1 AND generation = ?2",
        &[Param::from(document_id), Param::from(i64::from(generation))],
    )?;
    tx.execute(
        "DELETE FROM prs_block WHERE document_id = ?1 AND generation = ?2",
        &[Param::from(document_id), Param::from(i64::from(generation))],
    )?;
    Ok(())
}

/// `prs_block` 一行的列数（[`BLOCK_INSERT`] 的占位符个数）。
const BLOCK_COLUMN_COUNT: usize = 21;

/// INSERT 的前半段（列清单到 `VALUES`）：单行与多行两种完整语句都由它接上。
const BLOCK_INSERT: &str = "INSERT INTO prs_block (document_id, generation, seq, block_id, parent_seq, kind, attrs, text, \
     page, sheet, cell, slide, line_start, line_end, member, bbox, source_span, hidden, origin, confidence, record) VALUES ";

/// 单行 INSERT 的完整语句（语句缓存里的一种文本）。
static SINGLE_ROW_SQL: LazyLock<String> = LazyLock::new(|| {
    format!(
        "{BLOCK_INSERT}(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)"
    )
});

/// 多行 INSERT 的完整语句：固定 [`BLOCK_BATCH_ROWS`] 行。SQL 文本固定，连接的语句缓存里只占一项
/// （单行的与多行的各一种文本；批次大小随行数变化的话会挤出缓存里别的语句，每批都要重新编译）。
static MULTI_ROW_SQL: LazyLock<String> = LazyLock::new(|| {
    let values = (0..BLOCK_BATCH_ROWS)
        .map(|row| {
            let first = row * BLOCK_COLUMN_COUNT + 1;
            let last = (row + 1) * BLOCK_COLUMN_COUNT;
            let placeholders: Vec<String> =
                (first..=last).map(|index| format!("?{index}")).collect();
            format!("({})", placeholders.join(", "))
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("{BLOCK_INSERT}{values}")
});

/// 一批至多这么多块：64 × 21 = 1344 个参数，远在 SQLite 的参数上限之下；也是语句缓存里唯一的多行文本。
pub(crate) const BLOCK_BATCH_ROWS: usize = 64;
/// 一批的块文本合计至多这么多字节：块文本至多 1 MiB，按字节数而不是只按块数设上限，内存才有界。
pub(crate) const BLOCK_BATCH_TEXT: usize = 1024 * 1024;

/// 一列的值（自有所有权）：多行 INSERT 的参数在语句执行期间都要活着，所以先把一行的值算成自有的，再借给 `Param`。
enum OwnedParam {
    Absent,
    Int(i64),
    Text(String),
}

impl OwnedParam {
    fn as_param(&self) -> Param<'_> {
        match self {
            Self::Absent => Param::Absent,
            Self::Int(value) => Param::Int(*value),
            Self::Text(text) => Param::Text(text),
        }
    }

    fn opt_int(value: Option<i64>) -> Self {
        value.map_or(Self::Absent, Self::Int)
    }

    fn opt_text(value: Option<String>) -> Self {
        value.map_or(Self::Absent, Self::Text)
    }
}

/// 一块的 21 列（[`BLOCK_INSERT`] 的顺序）：`kind` 与 `attrs` 由 [`kind_columns`] 拆成两列；`locator` 的各字段拆成列
/// （`bbox`、`source_span` 存 JSON 文本；`record` 是切片 5 加的列）；置信度以百万为单位的整数存（`Param` 没有浮点变体；
/// 0–1 的 f32 乘 1e6 后取整，读回时再除）。
fn block_params(block: &NewBlock<'_>) -> [OwnedParam; BLOCK_COLUMN_COUNT] {
    let (kind, attrs) = block_columns(block.kind, block.locator.structure.as_ref());
    let hidden = block.hidden.map(|hidden| enum_text(&hidden));
    let origin = enum_text(&block.origin);
    let confidence = block
        .confidence
        .map(|value| (value.clamp(0.0, 1.0) * 1_000_000.0).round() as i64);
    let locator = block.locator;
    let bbox = locator
        .bbox
        .map(|bbox| serde_json::to_string(&bbox).unwrap_or_default());
    let span = locator
        .source_span
        .map(|span| serde_json::to_string(&span).unwrap_or_default());
    [
        OwnedParam::Text(block.document_id.to_string()),
        OwnedParam::Int(i64::from(block.generation)),
        OwnedParam::Int(i64::from(block.seq)),
        OwnedParam::Text(block.block_id.to_string()),
        OwnedParam::opt_int(block.parent_seq.map(i64::from)),
        OwnedParam::Text(kind),
        OwnedParam::opt_text(attrs),
        OwnedParam::Text(block.text.to_string()),
        OwnedParam::opt_int(locator.page.map(i64::from)),
        OwnedParam::opt_text(locator.sheet.clone()),
        OwnedParam::opt_text(locator.cell.clone()),
        OwnedParam::opt_int(locator.slide.map(i64::from)),
        OwnedParam::opt_int(locator.line_start.map(i64::from)),
        OwnedParam::opt_int(locator.line_end.map(i64::from)),
        OwnedParam::opt_text(locator.member.clone()),
        OwnedParam::opt_text(bbox),
        OwnedParam::opt_text(span),
        OwnedParam::opt_text(hidden),
        OwnedParam::Text(origin),
        OwnedParam::opt_int(confidence),
        OwnedParam::opt_int(locator.record.map(to_i64)),
    ]
}

/// 一代块的分批写入（D54 第 4 点：几百万块的文档不整份进内存）：逐块 [`BlockBatch::add`]，攒满一批（至多
/// [`BLOCK_BATCH_ROWS`] 块且文本合计至多 [`BLOCK_BATCH_TEXT`] 字节）就一条多行 INSERT 写出去；最后不足一批的（或因为文本
/// 太大提前满的）逐行用单行语句写。内存只有一批。
#[derive(Default)]
pub(crate) struct BlockBatch {
    rows: Vec<[OwnedParam; BLOCK_COLUMN_COUNT]>,
    text_bytes: usize,
}

impl BlockBatch {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// 当前的块数（测试用）。
    #[cfg_attr(not(test), allow(dead_code, reason = "测试核对分批的大小"))]
    pub(crate) fn len(&self) -> usize {
        self.rows.len()
    }

    /// 加一块；这一批已满（块数或字节数到上限）就先把它写出去。
    pub(crate) fn add(&mut self, tx: &mut Tx<'_>, block: &NewBlock<'_>) -> Result<(), SqlError> {
        let text = block.text.len();
        if !self.rows.is_empty()
            && (self.rows.len() >= BLOCK_BATCH_ROWS || self.text_bytes + text > BLOCK_BATCH_TEXT)
        {
            self.flush(tx)?;
        }
        self.text_bytes += text;
        self.rows.push(block_params(block));
        Ok(())
    }

    /// 把攒着的块写出去：整批是一条多行 INSERT，不足一批（或因字节数提前满）的逐行写。
    pub(crate) fn flush(&mut self, tx: &mut Tx<'_>) -> Result<(), SqlError> {
        if self.rows.len() == BLOCK_BATCH_ROWS {
            let params: Vec<Param<'_>> = self
                .rows
                .iter()
                .flatten()
                .map(OwnedParam::as_param)
                .collect();
            tx.execute(&MULTI_ROW_SQL, &params)?;
        } else {
            for row in &self.rows {
                let params: Vec<Param<'_>> = row.iter().map(OwnedParam::as_param).collect();
                tx.execute(&SINGLE_ROW_SQL, &params)?;
            }
        }
        self.rows.clear();
        self.text_bytes = 0;
        Ok(())
    }
}

/// 写一个外部引用。
pub(crate) fn insert_external_ref(
    tx: &mut Tx<'_>,
    reference: &NewExternalRef<'_>,
) -> Result<(), SqlError> {
    let kind = enum_text(&reference.kind);
    tx.execute(
        "INSERT INTO prs_external_ref (document_id, generation, seq, kind, target, block_seq) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        &[
            Param::from(reference.document_id),
            Param::from(i64::from(reference.generation)),
            Param::from(i64::from(reference.seq)),
            Param::from(kind.as_str()),
            Param::from(reference.target),
            Param::from(reference.block_seq.map(i64::from)),
        ],
    )?;
    Ok(())
}

/// 把 `BlockKind` 拆成 `kind`（`type` 标签的序列化文本）与 `attrs`（去掉 `type` 后的 JSON 对象；没有属性为 `None`）。
///
/// `BlockKind` 是内部标签枚举（`tag = "type"`），序列化后形如 `{"type":"key_value","key":"…"}`；这里按它的字段拆开，
/// 读回时由 [`kind_from_columns`] 重组。两个函数互逆（单元测试断言全部变体）。
pub(crate) fn kind_columns(kind: &BlockKind) -> (String, Option<String>) {
    block_columns(kind, None)
}

fn block_columns(kind: &BlockKind, structure: Option<&FieldStructure>) -> (String, Option<String>) {
    let mut value = serde_json::to_value(kind).expect("BlockKind 可序列化");
    let Some(object) = value.as_object_mut() else {
        return (String::new(), None);
    };
    let tag = object
        .remove("type")
        .and_then(|tag| tag.as_str().map(str::to_string))
        .unwrap_or_default();
    if let Some(structure) = structure {
        object.insert(
            "_structure".into(),
            serde_json::to_value(structure).expect("结构证据可序列化"),
        );
        object.sort_keys();
    }
    let attrs = if object.is_empty() {
        None
    } else {
        Some(serde_json::to_string(object).expect("JSON 对象可序列化"))
    };
    (tag, attrs)
}

/// [`kind_columns`] 的逆：`kind` 是 `type` 标签，`attrs` 是其余属性的 JSON 对象文本（或空）。
/// 不合契约（未知变体、缺字段、未知字段）返回 `None`，调用方按完整性问题处理。
#[cfg(test)]
pub(crate) fn kind_from_columns(kind: &str, attrs: Option<&str>) -> Option<BlockKind> {
    let (kind, structure) = block_kind_from_columns(kind, attrs)?;
    structure.is_none().then_some(kind)
}

fn block_kind_from_columns(
    kind: &str,
    attrs: Option<&str>,
) -> Option<(BlockKind, Option<FieldStructure>)> {
    let mut object = serde_json::Map::new();
    object.insert("type".into(), serde_json::Value::String(kind.to_string()));
    if let Some(attrs) = attrs
        && !attrs.is_empty()
    {
        let parsed: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(attrs).ok()?;
        for (key, value) in parsed {
            object.insert(key, value);
        }
    }
    let structure: Option<FieldStructure> = object
        .remove("_structure")
        .map(serde_json::from_value)
        .transpose()
        .ok()?;
    let kind = serde_json::from_value(serde_json::Value::Object(object)).ok()?;
    if structure.as_ref().is_some_and(|field| {
        !matches!(kind, BlockKind::KeyValue { .. })
            || !field.bounded(clairmap_contracts::ir::FIELD_PATH_MAX_BYTES)
    }) {
        return None;
    }
    Some((kind, structure))
}

// ---------------------------------------------------------------------------------------------
// 读取
// ---------------------------------------------------------------------------------------------

const RESULT_COLUMNS: &str = "document_id, generation, state, task_id, parser_id, parser_version, \
     detected, encoding, declared_extension, extension_mismatch, quality, blocks, omitted_blocks, \
     omitted_bytes, external_refs, created_hlc";

fn result_row(row: &Row<'_>) -> Result<ResultRow, SqlError> {
    let generation = to_u32(row.get_i64(1)?);
    Ok(ResultRow {
        document_id: row.get_text(0)?,
        generation,
        state: row.get_text(2)?,
        task_id: row.get_text(3)?,
        parser_id: row.get_opt_text(4)?,
        parser_version: row.get_opt_text(5)?,
        detected: row.get_opt_text(6)?,
        encoding: row.get_opt_text(7)?,
        declared_extension: row.get_opt_text(8)?,
        extension_mismatch: row.get_i64(9)? != 0,
        quality: row.get_opt_text(10)?,
        blocks: to_u64(row.get_i64(11)?),
        omitted_blocks: to_u64(row.get_i64(12)?),
        omitted_bytes: to_u64(row.get_i64(13)?),
        external_refs: to_u64(row.get_i64(14)?),
        created_hlc: row.get_i64(15)?,
    })
}

/// 文档的某一代结果；没有为 `None`。
pub(crate) fn find_result(
    view: &Query<'_>,
    document_id: &str,
    generation: u32,
) -> Result<Option<ResultRow>, SqlError> {
    view.query_opt(
        &format!(
            "SELECT {RESULT_COLUMNS} FROM prs_result WHERE document_id = ?1 AND generation = ?2"
        ),
        &[Param::from(document_id), Param::from(i64::from(generation))],
        result_row,
    )
}

/// 不是 `superseded` 的结果行的（文档 ID，代次）（项目统计与 `doc list --status` 用，ADR-0043 D136）。
pub(crate) fn live_result_keys(
    view: &Query<'_>,
) -> Result<std::collections::HashSet<(String, u32)>, SqlError> {
    let rows = view.query_all(
        "SELECT document_id, generation FROM prs_result WHERE state <> 'superseded'",
        &[],
        |row| {
            Ok((
                row.get_text(0)?,
                u32::try_from(row.get_i64(1)?).unwrap_or(u32::MAX),
            ))
        },
    )?;
    Ok(rows.into_iter().collect())
}

/// 文档最新的一代结果：`state` 为 `current` 或 `unsupported` 的最大代次；都没有时取最大代次（只剩 `superseded` 的情形）。
/// 一个结果也没有为 `None`。
pub(crate) fn latest_result(
    view: &Query<'_>,
    document_id: &str,
) -> Result<Option<ResultRow>, SqlError> {
    let live = view.query_opt(
        &format!(
            "SELECT {RESULT_COLUMNS} FROM prs_result \
             WHERE document_id = ?1 AND state IN ('current', 'unsupported') \
             ORDER BY generation DESC LIMIT 1"
        ),
        &[Param::from(document_id)],
        result_row,
    )?;
    if live.is_some() {
        return Ok(live);
    }
    view.query_opt(
        &format!(
            "SELECT {RESULT_COLUMNS} FROM prs_result WHERE document_id = ?1 ORDER BY generation DESC LIMIT 1"
        ),
        &[Param::from(document_id)],
        result_row,
    )
}

/// 最近一次解析的结论是不支持的文档，口径同 [`latest_result`]：更早的 `current` 还留着也算。
pub(crate) fn unsupported_documents(
    view: &Query<'_>,
) -> Result<std::collections::HashSet<String>, SqlError> {
    let rows = view.query_all(
        "SELECT r.document_id FROM prs_result r WHERE r.state = 'unsupported' \
         AND NOT EXISTS (SELECT 1 FROM prs_result n WHERE n.document_id = r.document_id \
             AND n.state = 'current' AND n.generation > r.generation)",
        &[],
        |row| row.get_text(0),
    )?;
    Ok(rows.into_iter().collect())
}

/// 有 `current` 结果的文档 ID（每个文档一次），至多 `limit` 个，按文档 ID。
pub(crate) fn current_documents(view: &Query<'_>, limit: u32) -> Result<Vec<String>, SqlError> {
    view.query_all(
        "SELECT DISTINCT document_id FROM prs_result WHERE state = 'current' ORDER BY document_id LIMIT ?1",
        &[Param::from(limit)],
        |row| row.get_text(0),
    )
}

/// 成功提交下一代与取代已有输入在同一事务。只有紧接的一代由同一客户端写入，
/// 且先于该客户端重置词表，才排除被其替代的输入。
pub(super) fn legacy_model_inputs_after(
    view: &Query<'_>,
    after: &str,
    (reset_hlc, reset_client): (i64, Option<&str>),
    limit: u32,
) -> Result<Vec<(String, u32, bool)>, SqlError> {
    view.query_all(
        r#"SELECT old.document_id, MAX(old.generation),
           MIN(old.generation) <> 0 OR MAX(old.generation) <> COUNT(*) - 1
           OR MAX(CASE WHEN old.state = 'current' THEN
                 old.blocks = 0 OR old.parser_id IS NULL
                 OR instr(coalesce(old.quality, ''), '"password_required"') > 0
               ELSE old.state <> 'superseded' OR NOT EXISTS (
                 SELECT 1 FROM prs_result next
                 WHERE next.document_id = old.document_id AND next.generation = old.generation + 1
                   AND next.state IN ('current', 'superseded') AND next.parser_id IS NOT NULL
                   AND next.blocks > 0 AND instr(coalesce(next.quality, ''), '"password_required"') = 0
                   AND next.created_by = old.created_by AND next.created_by = ?3
                   AND next.created_hlc > old.created_hlc AND next.created_hlc < ?2
               ) END)
         FROM prs_result old
         WHERE old.document_id > ?1
         GROUP BY old.document_id ORDER BY old.document_id LIMIT ?4"#,
        &[after.into(), reset_hlc.into(), reset_client.into(), limit.into()],
        |row| Ok((row.get_text(0)?, to_u32(row.get_i64(1)?), row.get_i64(2)? != 0)),
    )
}

pub(super) fn legacy_dictionary_summary_generation(
    view: &Query<'_>,
    document: &str,
) -> Result<Option<u32>, SqlError> {
    view.query_opt(
        "SELECT generation FROM prs_result WHERE document_id=?1 ORDER BY generation DESC LIMIT 1",
        &[document.into()],
        |row| Ok(to_u32(row.get_i64(0)?)),
    )
}

pub(super) fn legacy_model_current_generations(
    view: &Query<'_>,
    document: &str,
) -> Result<Vec<(u32, u64)>, SqlError> {
    view.query_all(
        "SELECT generation, blocks FROM prs_result
         WHERE document_id=?1 AND state='current' ORDER BY generation",
        &[document.into()],
        |row| Ok((to_u32(row.get_i64(0)?), to_u64(row.get_i64(1)?))),
    )
}

/// 文档的全部代次，按代次升序（测试读回核对代次与取代）。
#[cfg_attr(not(test), allow(dead_code, reason = "测试读回核对代次与取代"))]
pub(crate) fn list_results(
    view: &Query<'_>,
    document_id: &str,
) -> Result<Vec<ResultRow>, SqlError> {
    view.query_all(
        &format!(
            "SELECT {RESULT_COLUMNS} FROM prs_result WHERE document_id = ?1 ORDER BY generation"
        ),
        &[Param::from(document_id)],
        result_row,
    )
}

/// 一代里 `state` 为 `current` 的结果对应的文档 ID 列表（`unsupported` 的自动重排要找“识别出的族已有种类”的文档，
/// 这里按族名筛）：`detected` 等于 `family` 且 `state = 'unsupported'` 的行，按文档 ID 排序，至多 `limit` 个。
pub(crate) fn unsupported_with_family(
    view: &Query<'_>,
    family: &str,
    limit: u64,
) -> Result<Vec<(String, u32, String)>, SqlError> {
    view.query_all(
        "SELECT document_id, generation, task_id FROM prs_result \
         WHERE state = 'unsupported' AND detected = ?1 ORDER BY document_id LIMIT ?2",
        &[Param::from(family), Param::from(to_i64(limit))],
        |row| Ok((row.get_text(0)?, to_u32(row.get_i64(1)?), row.get_text(2)?)),
    )
}

/// 生效结果（`state = current`）里质量标记含 `ocr_skipped` 的文档（`parse run --ocr-pending`，ADR-0037 D77 第 2 点）：
/// 按文档 ID 排序，每行是（文档 ID，代次）。质量标记列是有序的 JSON 字符串数组，按带引号的标记名匹配。
pub(crate) fn ocr_skipped_current(
    view: &Query<'_>,
    limit: u64,
) -> Result<Vec<(String, u32)>, SqlError> {
    view.query_all(
        "SELECT document_id, generation FROM prs_result \
         WHERE state = 'current' AND quality LIKE '%\"ocr_skipped\"%' ORDER BY document_id LIMIT ?1",
        &[Param::from(to_i64(limit))],
        |row| Ok((row.get_text(0)?, to_u32(row.get_i64(1)?))),
    )
}

/// 这些资料里，哪些有比给定代次更早、仍生效的结果。等口令的那几代没有读到内容，不算。
pub(crate) fn with_earlier_result(
    view: &Query<'_>,
    documents: &[(String, u32)],
) -> Result<std::collections::HashSet<String>, SqlError> {
    let pairs = serde_json::to_string(documents).map_err(|_| SqlError::row_shape(0))?;
    Ok(view
        .query_all(
            "SELECT DISTINCT r.document_id FROM json_each(?1) j CROSS JOIN prs_result r \
             ON r.document_id = j.value ->> 0 AND r.generation < j.value ->> 1 \
             WHERE r.state = 'current' \
               AND coalesce(r.quality, '') NOT LIKE '%\"password_required\"%'",
            &[pairs.as_str().into()],
            |row| row.get_text(0),
        )?
        .into_iter()
        .collect())
}

/// 没有读全的几种，各按文档 ID 排序。
#[derive(Default)]
pub(crate) struct Flagged {
    /// 图片没有识别文字。
    pub(crate) ocr_skipped: Vec<String>,
    /// 有的部分没读出来；有截断或省略的不算，那些进不了图谱，另有说明。
    pub(crate) partly_read: Vec<String>,
    /// 本版只识别、不解密的整份加密文件，与分卷压缩包：任务照常做完，但没有读到内容。
    pub(crate) unreadable: Vec<String>,
    /// 没有读到内容、又对不上别的说法的：认不出的格式、只列了内部流名的。任务照常做完，等于没有读。
    pub(crate) unparsed: Vec<String>,
}

/// 整份加密时只交出元数据的种类。加密的私钥、密钥库也带 `encrypted`，但读出过内容，不在里面。
const ENCRYPTED_WHOLE: &[&str] = &["encrypted_office", "doc", "ppt", "pdf", "kdbx", "pgp"];

const ARCHIVE: &str = "clairmap.archive";
const MAIL: &str = "clairmap.mail";

/// 读得懂格式的解析器：做完了就算读成，没有内容的是空文件，或像证书那样本来就只交出元数据。
/// 只识别不解析的、只试着找文字的不在里面；以后新加的没有列进来，没读到内容时就当还不支持，不会漏掉不说。
const FORMAT_PARSERS: &[&str] = &[
    "clairmap.text",
    "clairmap.config",
    "clairmap.table",
    "clairmap.html",
    "clairmap.drawio",
    "clairmap.keys",
    "clairmap.connection",
    "clairmap.reg",
    "clairmap.evtx",
    "clairmap.provision",
    ARCHIVE,
    "clairmap.workbook",
    MAIL,
    "clairmap.visio",
    "clairmap.ofd",
    "clairmap.app",
    "clairmap.docx",
    "clairmap.pptx",
    "clairmap.doc",
    "clairmap.ppt",
    "clairmap.image",
    "clairmap.pdf",
];

/// 一份生效的结果算不算读到了内容。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reading {
    /// 读成了，包括空文件与识别过、没有字的图片。
    Read,
    /// 只装着别的文件，自己没有内容：看里面的。
    Container,
    /// 等口令：由任务状态说明。
    Waiting,
    /// 加密或分卷。
    Unreadable,
    /// 还不支持的格式。
    Unparsed,
}

/// `content` 是有没有内容块，见 [`HAS_CONTENT`]。
fn reading(parser: &str, detected: &str, has: impl Fn(&str) -> bool, content: bool) -> Reading {
    if has("password_required") {
        Reading::Waiting
    } else if has("multi_volume")
        || has("encrypted") && !content && ENCRYPTED_WHOLE.contains(&detected)
    {
        Reading::Unreadable
    } else if content {
        Reading::Read
    } else if has("unparsed_format") || !FORMAT_PARSERS.contains(&parser) {
        Reading::Unparsed
    } else if parser == ARCHIVE || parser == MAIL {
        Reading::Container
    } else {
        Reading::Read
    }
}

/// `r` 这一代有没有内容块：元数据与成员名不算，邮件里内嵌图片的占位也不算（图片是另一份资料）。
const HAS_CONTENT: &str = "EXISTS(SELECT 1 FROM prs_block b \
     WHERE b.document_id = r.document_id AND b.generation = r.generation \
       AND b.kind NOT IN ('metadata', 'member') \
       AND (b.kind <> 'image' OR r.parser_id <> 'clairmap.mail'))";

/// 挑出最新一代生效结果里没有读全的，一次扫完。等口令的资料会有两代都生效，只看新的那一代。
/// 读得懂的格式又没有标记的不必看，只有这样的才跳过。
pub(crate) fn flagged_documents(view: &Query<'_>) -> Result<Flagged, SqlError> {
    let known = FORMAT_PARSERS.join("','");
    let rows = view.query_all(
        &format!(
            "SELECT r.document_id, coalesce(r.quality, ''), \
                    r.omitted_blocks = 0 AND r.omitted_bytes = 0, coalesce(r.detected, ''), \
                    coalesce(r.parser_id, ''), {HAS_CONTENT} \
             FROM prs_result r WHERE r.state = 'current' \
             AND (r.quality LIKE '%\"ocr_skipped\"%' OR r.quality LIKE '%\"partial_failure\"%' \
                  OR r.quality LIKE '%\"encrypted\"%' OR r.quality LIKE '%\"multi_volume\"%' \
                  OR r.quality LIKE '%\"unparsed_format\"%' \
                  OR coalesce(r.parser_id, '') NOT IN ('{known}')) \
             AND NOT EXISTS (SELECT 1 FROM prs_result n WHERE n.document_id = r.document_id \
                 AND n.generation > r.generation AND n.state = 'current') \
             ORDER BY r.document_id"
        ),
        &[],
        |row| {
            Ok((
                row.get_text(0)?,
                row.get_text(1)?,
                row.get_i64(2)? != 0,
                row.get_text(3)?,
                row.get_text(4)?,
                row.get_i64(5)? != 0,
            ))
        },
    )?;
    let mut out = Flagged::default();
    for (document, quality, complete, detected, parser, content) in rows {
        let has = |flag: &str| quality.contains(&format!("\"{flag}\""));
        match reading(&parser, &detected, has, content) {
            Reading::Waiting => continue,
            Reading::Unreadable => {
                out.unreadable.push(document);
                continue;
            }
            Reading::Unparsed => {
                out.unparsed.push(document);
                continue;
            }
            Reading::Read | Reading::Container => {}
        }
        if has("ocr_skipped") {
            out.ocr_skipped.push(document.clone());
        }
        if has("partial_failure") && complete && !has("truncated") {
            out.partly_read.push(document);
        }
    }
    Ok(out)
}

/// 有没有读成的资料，找到一份就停。`unread` 是已知没读到内容的；给了 `among` 时只在这些里找。
/// 压缩包、没有正文的邮件只装着别的文件，自己不算。
pub(crate) fn any_read(
    view: &Query<'_>,
    unread: &[&String],
    among: Option<&[String]>,
) -> Result<bool, SqlError> {
    let json = |ids: Result<String, _>| ids.map_err(|_: serde_json::Error| SqlError::row_shape(0));
    let unread = json(serde_json::to_string(unread))?;
    let among = among
        .map(|ids| json(serde_json::to_string(ids)))
        .transpose()?;
    Ok(view.query_i64(
        &format!(
            "SELECT EXISTS(SELECT 1 FROM prs_result r WHERE r.state = 'current' \
             AND coalesce(r.quality, '') NOT LIKE '%\"password_required\"%' \
             AND coalesce(r.parser_id, '') <> '{ARCHIVE}' \
             AND (coalesce(r.parser_id, '') <> '{MAIL}' OR {HAS_CONTENT}) \
             AND r.document_id NOT IN (SELECT value FROM json_each(?1)) \
             AND (?2 IS NULL OR r.document_id IN (SELECT value FROM json_each(?2))))"
        ),
        &[unread.as_str().into(), among.as_deref().into()],
    )? != 0)
}

/// 这份资料是不是只装着别的文件：压缩包，或没有正文的邮件。
pub(crate) fn is_container(view: &Query<'_>, document: &str) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        &format!(
            "SELECT EXISTS(SELECT 1 FROM prs_result r WHERE r.document_id = ?1 \
             AND r.state = 'current' AND (r.parser_id = '{ARCHIVE}' \
                 OR r.parser_id = '{MAIL}' AND NOT {HAS_CONTENT}))"
        ),
        &[document.into()],
    )? != 0)
}

/// 多个文档各自的最新一代结果：按文档 ID 排序；每行是（文档 ID，state，task_id）。测试读回核对代次用；`doc list` 的状态列
/// 由 `document_parse_states` 按最新一代的任务算（任务才是权威，失败的代次没有结果行）。
#[cfg_attr(not(test), allow(dead_code, reason = "测试读回核对最新一代"))]
pub(crate) fn latest_states(
    view: &Query<'_>,
    document_ids: &[String],
) -> Result<Vec<(String, String, String)>, SqlError> {
    if document_ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    // 每批至多 500 个参数，免得一条语句的参数个数越过 SQLite 的上限
    for chunk in document_ids.chunks(500) {
        let placeholders: Vec<String> = (0..chunk.len()).map(|i| format!("?{}", i + 1)).collect();
        let params: Vec<Param<'_>> = chunk.iter().map(Param::from).collect();
        view.for_each(
            &format!(
                "SELECT r.document_id, r.state, r.task_id FROM prs_result r \
                 JOIN (SELECT document_id, MAX(generation) AS g FROM prs_result \
                       WHERE document_id IN ({}) GROUP BY document_id) m \
                   ON m.document_id = r.document_id AND m.g = r.generation \
                 ORDER BY r.document_id",
                placeholders.join(", ")
            ),
            &params,
            |row| {
                out.push((row.get_text(0)?, row.get_text(1)?, row.get_text(2)?));
                Ok(true)
            },
        )?;
    }
    Ok(out)
}

const BLOCK_COLUMNS: &str = "seq, block_id, parent_seq, kind, attrs, text, \
     page, sheet, cell, slide, line_start, line_end, member, bbox, source_span, hidden, origin, confidence, record";

fn block_row(row: &Row<'_>) -> Result<BlockRow, SqlError> {
    let kind_text = row.get_text(3)?;
    let attrs = row.get_opt_text(4)?;
    // 列里的文本不合契约（库被改过或程序有缺陷）：按“列类型不符”报错，只带列号，不带行内容。
    let (kind, structure) =
        block_kind_from_columns(&kind_text, attrs.as_deref()).ok_or_else(|| corrupt(3))?;
    let bbox = row
        .get_opt_text(13)?
        .map(|text| serde_json::from_str(&text))
        .transpose()
        .map_err(|_| corrupt(13))?;
    let source_span = row
        .get_opt_text(14)?
        .map(|text| serde_json::from_str(&text))
        .transpose()
        .map_err(|_| corrupt(14))?;
    let hidden = row
        .get_opt_text(15)?
        .map(|text| enum_from_text(&text).ok_or_else(|| corrupt(15)))
        .transpose()?;
    let origin: TextOrigin = enum_from_text(&row.get_text(16)?).ok_or_else(|| corrupt(16))?;
    let opt_i64 = |value: Option<i64>| value.and_then(|v| u32::try_from(v).ok());
    Ok(BlockRow {
        seq: to_u32(row.get_i64(0)?),
        block_id: row.get_text(1)?,
        parent_seq: opt_i64(row.get_opt_i64(2)?),
        kind,
        text: row.get_text(5)?,
        locator: Locator {
            page: opt_i64(row.get_opt_i64(6)?),
            sheet: row.get_opt_text(7)?,
            cell: row.get_opt_text(8)?,
            slide: opt_i64(row.get_opt_i64(9)?),
            line_start: opt_i64(row.get_opt_i64(10)?),
            line_end: opt_i64(row.get_opt_i64(11)?),
            member: row.get_opt_text(12)?,
            bbox,
            source_span,
            record: row
                .get_opt_i64(18)?
                .and_then(|record| u64::try_from(record).ok()),
            structure,
        },
        hidden,
        origin,
        confidence: row.get_opt_i64(17)?.map(|value| value as f32 / 1_000_000.0),
    })
}

/// 按页读一代的块：按到达序号，`offset` 起 `limit` 块。`generation` 为 `None` 时取最新有块的一代（调用方先读摘要）。
pub(crate) fn list_blocks(
    view: &Query<'_>,
    document_id: &str,
    generation: u32,
    offset: u32,
    limit: u32,
) -> Result<Vec<BlockRow>, SqlError> {
    view.query_all(
        &format!(
            "SELECT {BLOCK_COLUMNS} FROM prs_block WHERE document_id = ?1 AND generation = ?2 \
             ORDER BY seq LIMIT ?3 OFFSET ?4"
        ),
        &[
            Param::from(document_id),
            Param::from(i64::from(generation)),
            Param::from(i64::from(limit)),
            Param::from(i64::from(offset)),
        ],
        block_row,
    )
}

/// 按到达序号向后读一代的块（切片 8 的抽取读接口用，ADR-0039 D93 第 3 点）：键集分页，只取 `seq > after_seq` 的块，
/// 按 `seq` 升序至多 `limit` 块；`after_seq` 为 `None` 时从头读。与 [`list_blocks`] 的 `OFFSET` 分页读到的内容一致，
/// 但翻页不受前面各页增删的影响。
pub(crate) fn blocks_after(
    view: &Query<'_>,
    document_id: &str,
    generation: u32,
    after_seq: Option<u32>,
    limit: u32,
) -> Result<Vec<BlockRow>, SqlError> {
    view.query_all(
        &format!(
            "SELECT {BLOCK_COLUMNS} FROM prs_block WHERE document_id = ?1 AND generation = ?2 \
             AND seq > ?3 ORDER BY seq LIMIT ?4"
        ),
        &[
            Param::from(document_id),
            Param::from(i64::from(generation)),
            Param::from(after_seq.map_or(-1, i64::from)),
            Param::from(i64::from(limit)),
        ],
        block_row,
    )
}

/// 风险段只需要定位 ID、块种类和可见性，不读取块正文。
pub(super) fn risk_blocks_after(
    view: &Query<'_>,
    document: &str,
    generation: u32,
    after: Option<u32>,
) -> Result<Vec<super::RiskBlock>, SqlError> {
    view.query_all(
        "SELECT seq,block_id,kind,attrs,hidden,origin FROM prs_block
         WHERE document_id=?1 AND generation=?2 AND seq>?3 ORDER BY seq LIMIT 128",
        &[
            document.into(),
            generation.into(),
            after.map_or(-1, i64::from).into(),
        ],
        |r| {
            let (kind, _) = block_kind_from_columns(&r.get_text(2)?, r.get_opt_text(3)?.as_deref())
                .ok_or_else(|| corrupt(2))?;
            let hidden = r
                .get_opt_text(4)?
                .map(|value| enum_from_text(&value).ok_or_else(|| corrupt(4)))
                .transpose()?;
            Ok(super::RiskBlock {
                seq: to_u32(r.get_i64(0)?),
                id: r.get_text(1)?,
                kind,
                hidden,
                origin: enum_from_text(&r.get_text(5)?).ok_or_else(|| corrupt(5))?,
            })
        },
    )
}

/// 问答正文按块序读取，属性和空表容器不占记录名额。
pub(super) fn qa_body_after(
    view: &Query<'_>,
    document: &str,
    generation: u32,
    after: i64,
    limit: u32,
) -> Result<Vec<BlockRow>, SqlError> {
    view.query_all(
        &format!(
            "SELECT {BLOCK_COLUMNS} FROM prs_block WHERE document_id=?1 AND generation=?2
                  AND seq>?3 AND kind NOT IN ('metadata', 'table') ORDER BY seq LIMIT ?4"
        ),
        &[
            document.into(),
            generation.into(),
            after.into(),
            limit.into(),
        ],
        block_row,
    )
}

pub(super) fn qa_table_cell_key(
    view: &Query<'_>,
    document: &str,
    generation: u32,
    block: &str,
) -> Result<Option<(u32, u32)>, SqlError> {
    view.query_opt(
        "SELECT parent_seq, json_extract(attrs, '$.row') FROM prs_block
         WHERE document_id=?1 AND generation=?2 AND block_id=?3 AND kind='table_cell'
           AND parent_seq IS NOT NULL",
        &[document.into(), generation.into(), block.into()],
        |row| Ok((to_u32(row.get_i64(0)?), to_u32(row.get_i64(1)?))),
    )
}

pub(super) fn qa_table_cells(
    view: &Query<'_>,
    document: &str,
    generation: u32,
    table: u32,
    row: u32,
    limit: u32,
) -> Result<Vec<BlockRow>, SqlError> {
    view.query_all(
        &format!(
            "SELECT {BLOCK_COLUMNS} FROM prs_block WHERE document_id=?1 AND generation=?2
                  AND seq>?3 AND parent_seq=?3 AND kind='table_cell'
                  AND json_extract(attrs, '$.row')=?4 ORDER BY seq LIMIT ?5"
        ),
        &[
            document.into(),
            generation.into(),
            table.into(),
            row.into(),
            limit.into(),
        ],
        block_row,
    )
}

/// 从已核对块的两侧读取最近的文本。限制块序范围，避免稀疏同行造成长扫描。
pub(super) fn search_neighbors(
    view: &Query<'_>,
    document: &str,
    generation: u32,
    block: &super::IrBlock,
    before: bool,
) -> Result<Vec<String>, SqlError> {
    let (from, to, order, slice) = if before {
        (
            block.seq.saturating_sub(24),
            block.seq,
            "DESC",
            "substr(text,-256)",
        )
    } else {
        (
            block.seq.saturating_add(1),
            block.seq.saturating_add(25),
            "ASC",
            "substr(text,1,256)",
        )
    };
    let table = match block.kind {
        BlockKind::TableCell { row, .. } => block.parent_seq.map(|parent| (parent, row)),
        _ => None,
    };
    let hidden = block.hidden.map(|reason| enum_text(&reason));
    view.query_all(
        &format!(
            "SELECT {slice} FROM prs_block WHERE document_id=?1 AND generation=?2
             AND seq>=?3 AND seq<?4 AND (hidden IS NULL OR hidden IS ?5) AND text<>''
             AND kind NOT IN ('table','metadata','member')
             AND (?6 IS NULL OR (parent_seq=?6 AND kind='table_cell' AND json_extract(attrs,'$.row')=?7))
             ORDER BY seq {order} LIMIT 3"
        ),
        &[
            document.into(),
            generation.into(),
            from.into(),
            to.into(),
            hidden.as_deref().into(),
            table.map(|(parent, _)| i64::from(parent)).into(),
            table.map(|(_, row)| i64::from(row)).into(),
        ],
        |row| row.get_text(0),
    )
}

/// 测试核对事务写入的块数与摘要一致。
#[cfg(test)]
pub(crate) fn count_blocks(
    view: &Query<'_>,
    document_id: &str,
    generation: u32,
) -> Result<u64, SqlError> {
    view.query_i64(
        "SELECT count(*) FROM prs_block WHERE document_id = ?1 AND generation = ?2",
        &[Param::from(document_id), Param::from(i64::from(generation))],
    )
    .map(to_u64)
}

/// 一代的外部引用，按到达序号（测试读回核对；切片 8 起抽取读接口 `ir_external_refs` 也用它）。
pub(crate) fn list_external_refs(
    view: &Query<'_>,
    document_id: &str,
    generation: u32,
) -> Result<Vec<ExternalRefRow>, SqlError> {
    view.query_all(
        "SELECT seq, kind, target, block_seq FROM prs_external_ref \
         WHERE document_id = ?1 AND generation = ?2 ORDER BY seq",
        &[Param::from(document_id), Param::from(i64::from(generation))],
        |row| {
            let kind: ExternalRefKind =
                enum_from_text(&row.get_text(1)?).ok_or_else(|| corrupt(1))?;
            Ok(ExternalRefRow {
                seq: to_u32(row.get_i64(0)?),
                kind,
                target: row.get_text(2)?,
                block_seq: row.get_opt_i64(3)?.and_then(|v| u32::try_from(v).ok()),
            })
        },
    )
}

/// 质量标记的 JSON 数组文本转回枚举列表（空文本或 `null` 为空列表）。
pub(crate) fn quality_from_json(text: Option<&str>) -> Vec<QualityFlag> {
    text.and_then(|text| serde_json::from_str(text).ok())
        .unwrap_or_default()
}

/// 测试：再写一代“不支持”的结论，更早的解析结果留着（真实的提交也不动它们）。
#[cfg(test)]
pub(crate) fn seed_unsupported(tx: &mut Tx<'_>, document_id: &str) -> Result<(), SqlError> {
    let (hlc, client) = (tx.hlc_packed(), tx.client_id().to_string());
    tx.execute(
        "INSERT INTO prs_result (document_id, generation, state, task_id, blocks, created_hlc, created_by) \
         SELECT ?1, MAX(generation) + 1, 'unsupported', 'test-task', 0, ?2, ?3 FROM prs_result WHERE document_id = ?1",
        &[Param::from(document_id), Param::from(hlc), Param::from(client.as_str())],
    )?;
    Ok(())
}

/// 测试：给一个文档直接写一代 `current` 的解析结果（不经 worker），供下游模块的测试准备“已解析的文档”。`blocks` 是
/// （块类型，属性 JSON，文本，父块序号）；块 ID 随机生成。已有的 `current` 代改成 `superseded`。
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn seed_current_text(
    tx: &mut Tx<'_>,
    document_id: &str,
    blocks: &[(&str, Option<&str>, &str, Option<u32>)],
    stable_ids: bool,
) -> Result<(), SqlError> {
    let generation = tx
        .query_opt(
            "SELECT COALESCE(MAX(generation) + 1, 0) FROM prs_result WHERE document_id = ?1",
            &[Param::from(document_id)],
            |row| row.get_i64(0),
        )?
        .unwrap_or(0);
    tx.execute(
        "UPDATE prs_result SET state = 'superseded' WHERE document_id = ?1 AND state = 'current'",
        &[Param::from(document_id)],
    )?;
    let count = i64::try_from(blocks.len()).unwrap_or(i64::MAX);
    let hlc = tx.hlc_packed();
    let client_id = tx.client_id().to_string();
    tx.execute(
        "INSERT INTO prs_result (document_id, generation, state, task_id, parser_id, parser_version, blocks, \
             created_hlc, created_by) VALUES (?1, ?2, 'current', 'test-task', 'test', '0', ?3, ?4, ?5)",
        &[
            Param::from(document_id),
            Param::from(generation),
            Param::from(count),
            Param::from(hlc),
            Param::from(client_id.as_str()),
        ],
    )?;
    for (seq, (kind, attrs, text, parent)) in blocks.iter().enumerate() {
        let block_id = if stable_ids {
            let ordinal = u32::try_from(seq).map_err(|_| SqlError::row_shape(0))?;
            crate::infra::sandbox::validate::block_id(document_id, "test@0", "{}", ordinal)
        } else {
            crate::infra::ids::uuid_v7().map_err(|_| SqlError::row_shape(0))?
        };
        tx.execute(
            "INSERT INTO prs_block (document_id, generation, seq, block_id, parent_seq, kind, attrs, text, origin) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'native')",
            &[
                Param::from(document_id),
                Param::from(generation),
                Param::from(i64::try_from(seq).unwrap_or(i64::MAX)),
                Param::from(block_id.as_str()),
                Param::from(parent.map(i64::from)),
                Param::from(*kind),
                Param::from(*attrs),
                Param::from(*text),
            ],
        )?;
    }
    Ok(())
}

pub(super) fn block_by_id(
    view: &Query<'_>,
    document: &str,
    generation: u32,
    block_id: &str,
) -> Result<Option<BlockRow>, SqlError> {
    view.query_opt(
        &format!(
            "SELECT {BLOCK_COLUMNS} FROM prs_block \
                 WHERE document_id = ?1 AND generation = ?2 AND block_id = ?3"
        ),
        &[document.into(), generation.into(), block_id.into()],
        block_row,
    )
}
