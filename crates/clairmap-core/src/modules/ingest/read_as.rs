//! 用户指定的读取方式（D201；docs/specs/ingest.md 第 8.5 节）：谁适用、读法变没变、选择与解析任务怎样一起登记。
//!
//! 选择随文档存（`ing_document.read_as`），省略参数不动它。改读法与解析的认领都在项目库的写事务里，由写锁排先后：
//!
//! - 任务还没认领（排队，或导入遇到暂缓的）：存下选择，沿用原任务，认领之后取到的就是新读法；
//! - 任务已经在运行：输入规格可能已经取走，不改选择，报冲突；
//! - 其余：存下选择并在同一事务里排新的一代。

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::ingest::ReadAs;

use super::parse_input::hint_of;
use super::store::{self, read_as as columns};
use crate::infra::db::{AuditDetail, Query, SqlError, Tx};
use crate::infra::jobs::{self, ParseEnqueue, TaskState};
use crate::modules::resolve;

/// 按表格读时交给解析的格式提示：与同内容的 `.tsv` 走同一条路。
pub(crate) const TABLE_HINT: &str = "tsv";

/// 条目的处置（`ing_item.read_as_outcome`）。
pub(crate) mod outcome {
    /// 选择已登记，由关联的任务按它读。
    pub(crate) const REGISTERED: &str = "registered";
    /// 读法没有变化，没有排任务。
    pub(crate) const UNCHANGED: &str = "unchanged";
    /// 资料正在解析，选择没有记下。
    pub(crate) const CONFLICT: &str = "conflict";
    /// 改读法的资料上有人工处理过的实体，选择没有记下，等用户逐份确认。
    pub(crate) const REGISTERED_ENTITIES: &str = "registered_entities";
}

/// 文件名适不适用：扩展名是 `.txt`（不分大小写），或名字里根本没有点。`.env`、`a.` 与扩展名规范化失败的都不算“没有扩展名”。
pub(crate) fn supports_name(file_name: &str) -> bool {
    let base = file_name.rsplit(['/', '\\']).next().unwrap_or(file_name);
    if base.contains('.') {
        hint_of(base).as_deref() == Some("txt")
    } else {
        !base.is_empty()
    }
}

/// 资料能不能指定读法：至少一条有效的文件出处适用。随手记与备用数据流自己的出处不算。
pub(crate) fn eligible(view: &Query<'_>, document: &str) -> Result<bool, SqlError> {
    Ok(columns::file_names(view, document)?
        .iter()
        .any(|name| supports_name(name)))
}

/// 这份资料现在是不是按用户指定读成表格。
pub(crate) fn reads_as_table(view: &Query<'_>, document: &str) -> Result<bool, SqlError> {
    Ok(columns::chosen_table(view, document)? && choice_applies(view, document)?)
}

/// 这份资料下一次解析会不会按用户指定读成表格；`requested` 是这次要改成的读法，没有给就按存着的选择。
pub(crate) fn next_reads_as_table(
    view: &Query<'_>,
    document: &str,
    requested: Option<ReadAs>,
) -> Result<bool, SqlError> {
    match requested {
        Some(ReadAs::Table) => choice_applies(view, document),
        Some(ReadAs::Auto) => Ok(false),
        None => reads_as_table(view, document),
    }
}

/// 里面哪些现在按用户指定读成表格、又能用 `doc reparse --read-as auto` 改回来。
pub(crate) fn revertible(
    view: &Query<'_>,
    documents: &[String],
) -> Result<BTreeSet<String>, SqlError> {
    if documents.is_empty() || !crate::infra::db::has_migration(view, "ing", 5)? {
        return Ok(BTreeSet::new());
    }
    let mut out = BTreeSet::new();
    for document in columns::chosen_among(view, documents)? {
        if choice_applies(view, &document)? && eligible(view, &document)? {
            out.insert(document);
        }
    }
    Ok(out)
}

/// 最早出处已经是 CSV 或 TSV 的，沿用原读法，指定不起作用。
fn choice_applies(view: &Query<'_>, document: &str) -> Result<bool, SqlError> {
    Ok(natural_table(view, document)?.is_none())
}

/// 最早的有效出处按扩展名就是表格的，给出它的格式。
pub(super) fn natural_table(
    view: &Query<'_>,
    document: &str,
) -> Result<Option<&'static str>, SqlError> {
    Ok(store::first_provenance(view, document, None)?
        .and_then(|first| first.file_name)
        .and_then(|name| table_by_name(&name)))
}

/// 多份资料的 [`natural_table`]，按资料 ID；不是表格的不在结果里。
pub(super) fn natural_tables(
    view: &Query<'_>,
    documents: &[String],
) -> Result<BTreeMap<String, &'static str>, SqlError> {
    Ok(store::first_file_names(view, documents)?
        .into_iter()
        .filter_map(|(document, name)| Some((document, table_by_name(&name)?)))
        .collect())
}

fn table_by_name(name: &str) -> Option<&'static str> {
    match hint_of(name).as_deref() {
        Some("csv") => Some("csv"),
        Some("tsv") => Some("tsv"),
        _ => None,
    }
}

/// 导入登记一份资料的显式读法（出处已写入）。`pending` 是本组还没写进库的初代任务。
fn register(
    tx: &mut Tx<'_>,
    document: &str,
    requested: ReadAs,
    pending: Option<&ParseEnqueue>,
) -> Result<store::Disposition, SqlError> {
    let table = requested == ReadAs::Table;
    let stored = columns::chosen_table(&tx.query_view(), document)?;
    if stored == table {
        return Ok((outcome::UNCHANGED.to_string(), None));
    }
    if !choice_applies(&tx.query_view(), document)? {
        // 读法不变，选择照样记下：最早的出处以后退出时，用户说过的话仍然算数。
        columns::set_choice(tx, document, requested)?;
        return Ok((outcome::UNCHANGED.to_string(), None));
    }
    if let Some(task) = pending.and_then(|pending| pending.task_of(document)) {
        let task = task.to_string();
        columns::set_choice(tx, document, requested)?;
        return Ok((outcome::REGISTERED.to_string(), Some(task)));
    }
    if jobs::parse_running(&tx.query_view(), document)? {
        return Ok((outcome::CONFLICT.to_string(), None));
    }
    // 与 `doc reparse` 同一条规矩：先给人看名单。留下这一份，不拖住别的；判断和登记在同一个事务里。
    if resolve::reparse_affects(&tx.query_view(), document)? {
        return Ok((outcome::REGISTERED_ENTITIES.to_string(), None));
    }
    columns::set_choice(tx, document, requested)?;
    let latest = jobs::latest_task(&tx.query_view(), document)?;
    let waiting = latest.filter(|task| matches!(task.state, TaskState::Queued | TaskState::Held));
    let task = match waiting {
        Some(task) => task,
        None => {
            crate::modules::parse::requeue_document(tx, document)?;
            jobs::latest_task(&tx.query_view(), document)?.ok_or_else(|| SqlError::row_shape(0))?
        }
    };
    Ok((outcome::REGISTERED.to_string(), Some(task.task_id)))
}

/// 中断期间注销、续导时又恢复的资料：选择已随注销清空，关联的任务也撤下了，本批先前的处置作废，当场照这次的指定
/// 重新登记并写回那些条目。恢复它的条目自己适不适用都一样；本批先前没有登记过的不动。
pub(super) fn renew_item_outcomes(
    tx: &mut Tx<'_>,
    batch: &str,
    document: &str,
    requested: ReadAs,
    pending: Option<&ParseEnqueue>,
) -> Result<(), SqlError> {
    let items = columns::disposed_items(&tx.query_view(), batch, document)?;
    if items.is_empty() {
        return Ok(());
    }
    let disposition = register(tx, document, requested, pending)?;
    for item in items {
        columns::set_disposition(tx, batch, &item, &disposition)?;
    }
    Ok(())
}

/// 登记一个适用条目（条目行已写入）。同一批里同一份资料只登记一次，后来的条目沿用首个的处置。
pub(super) fn register_item(
    tx: &mut Tx<'_>,
    batch: &str,
    item_key: &str,
    document: &str,
    requested: ReadAs,
    pending: Option<&ParseEnqueue>,
) -> Result<(), SqlError> {
    let disposition = match columns::batch_disposition(&tx.query_view(), batch, document)? {
        Some(first) => first,
        None => register(tx, document, requested, pending)?,
    };
    columns::set_disposition(tx, batch, item_key, &disposition)
}

/// 本批里因为人工处理过的实体留着、到现在还没改成这次读法的资料。
pub(crate) fn waiting_consent(
    view: &Query<'_>,
    batch: &str,
    requested: ReadAs,
) -> Result<Vec<String>, SqlError> {
    Ok(columns::batch_documents(view, batch)?
        .into_iter()
        .filter(|found| {
            found.outcome == outcome::REGISTERED_ENTITIES
                && found.table != (requested == ReadAs::Table)
        })
        .map(|found| found.document)
        .collect())
}

/// `doc reparse` 的登记结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reparse {
    /// 有任务可以消费：新排的一代，或沿用还没认领的原任务。
    Queued { generation: u32, reused: bool },
    /// 任务已在运行，什么也没改。
    Running,
    /// 资料没有适用的出处，不能指定读法。
    NotEligible,
}

/// 现在能不能重新解析：不能时给出原因。只列名单时先问它，和真做同一个口径。
pub(crate) fn reparse_refused(
    view: &Query<'_>,
    document: &str,
    requested: Option<ReadAs>,
) -> Result<Option<Reparse>, SqlError> {
    if requested.is_some() && !eligible(view, document)? {
        return Ok(Some(Reparse::NotEligible));
    }
    let running = match requested {
        Some(_) => jobs::parse_running(view, document)?,
        None => {
            jobs::latest_task(view, document)?.is_some_and(|task| task.state == TaskState::Running)
        }
    };
    Ok(running.then_some(Reparse::Running))
}

/// `doc reparse`：登记显式选择（没有给就不动），并保证有一个还没认领的任务。读法没有变化也照样重解析。
pub(crate) fn reparse(
    tx: &mut Tx<'_>,
    document: &str,
    requested: Option<ReadAs>,
) -> Result<Reparse, SqlError> {
    if let Some(refused) = reparse_refused(&tx.query_view(), document, requested)? {
        return Ok(refused);
    }
    let latest = jobs::latest_task(&tx.query_view(), document)?;
    if let Some(requested) = requested
        && columns::chosen_table(&tx.query_view(), document)? != (requested == ReadAs::Table)
    {
        columns::set_choice(tx, document, requested)?;
    }
    match latest.filter(|task| task.state == TaskState::Queued) {
        Some(task) => Ok(Reparse::Queued {
            generation: task.generation,
            reused: true,
        }),
        None => crate::modules::parse::requeue_document(tx, document)?
            .map(|generation| Reparse::Queued {
                generation,
                reused: false,
            })
            .ok_or_else(|| SqlError::row_shape(0)),
    }
}

/// 导入审计里的选择与份数；没有显式指定时不加任何键。
pub(super) fn audit(
    view: &Query<'_>,
    batch: &str,
    requested: Option<ReadAs>,
    detail: AuditDetail,
) -> Result<AuditDetail, SqlError> {
    let Some(requested) = requested else {
        return Ok(detail);
    };
    let totals = columns::disposition_totals(view, batch)?;
    let count = |name: &str| {
        totals
            .iter()
            .find(|(outcome, _)| outcome == name)
            .map_or(0, |(_, count)| *count)
    };
    Ok(detail
        .label("read_as", requested.as_str())
        .count("read_as_registered", count(outcome::REGISTERED))
        .count("read_as_unchanged", count(outcome::UNCHANGED))
        .count("read_as_conflicts", count(outcome::CONFLICT))
        .count(
            "read_as_registered_entities",
            count(outcome::REGISTERED_ENTITIES),
        )
        .count(
            "read_as_inapplicable",
            columns::inapplicable_documents(view, batch)?,
        ))
}
