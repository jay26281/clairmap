//! 导入指定了类别、而资料已有人工类别时不改（ING-017）：哪几份没改、现在是什么、怎样改过去。
//!
//! 不另外登记，按现有事实算：这一批带来的资料里，人工类别早于这一批带来它的出处、值又与本次指定的不同，就是没改的。
//! 两个时间都是同一个项目库写事务的 HLC，时钟往回跳、同一毫秒也分得出先后。用户在那之后自己改过的不算。

use std::collections::BTreeMap;

use clairmap_contracts::classify::{
    CategoryReceipt, KeptCategory, KeptCommand, KeptDocument, KeptGroup, KeptSource,
};
use clairmap_contracts::ingest::ImportReport;

use super::store;
use crate::infra::db::{Query, SqlError};
use crate::modules::classify;

/// 这一批里没改的一份。
pub(crate) struct Kept {
    pub(crate) document: String,
    pub(crate) kept: KeptCategory,
    /// 只作为容器里的子文件来的。
    member: bool,
}

/// 这一批里没改的、原来的类别是 `source` 的，按文档 ID；没有指定类别的批次为空。
pub(crate) fn kept(
    view: &Query<'_>,
    batch: &str,
    source: KeptSource,
) -> Result<Vec<Kept>, SqlError> {
    let Some(requested) = classify::batch_category(view, batch)? else {
        return Ok(Vec::new());
    };
    let mut kept = kept_among(view, store::batch_arrivals(view, batch)?, &requested)?;
    kept.retain(|row| row.kept.source == source);
    Ok(kept)
}

fn kept_among(
    view: &Query<'_>,
    arrivals: Vec<store::Arrival>,
    requested: &str,
) -> Result<Vec<Kept>, SqlError> {
    let ids: Vec<&str> = arrivals.iter().map(|row| row.document.as_str()).collect();
    let mut human = classify::human_categories(view, &ids)?;
    Ok(arrivals
        .into_iter()
        .filter_map(|arrival| {
            let (kept, decided) = human.remove(&arrival.document)?;
            // 导入归的值与带来它的出处同一个事务写入，时间相等：容器两次导入之后才展开，子文件归成了第一次指定的。
            // 用户自己归的要早于第一次带来它的出处才算：两个容器里有同一份、另一个很晚才展开时，中途改的不算没改。
            let arrived = match kept.source {
                KeptSource::Import => arrival.last,
                KeptSource::Manual => arrival.first,
            };
            (kept.category != requested && decided <= arrived).then_some(Kept {
                document: arrival.document,
                kept,
                member: arrival.member,
            })
        })
        .collect())
}

/// 没有未改的、没有只提醒的重复项、也没有没归过类的子文件时为空。
fn receipt(
    view: &Query<'_>,
    project: &str,
    batch: &str,
) -> Result<Option<(CategoryReceipt, Vec<Kept>)>, SqlError> {
    let Some(requested) = classify::batch_category(view, batch)? else {
        return Ok(None);
    };
    let arrivals = store::batch_arrivals(view, batch)?;
    let members: Vec<&str> = arrivals
        .iter()
        .filter(|row| row.member)
        .map(|row| row.document.as_str())
        .collect();
    let members_unclassified = classify::never_classified(view, &members)?;
    let kept = kept_among(view, arrivals, &requested)?;
    let reminded = store::reminded_documents(view, batch)?;
    let ids: Vec<&str> = reminded.iter().map(String::as_str).collect();
    let human = classify::human_categories(view, &ids)?;
    // 现在就是这个类别的，登记与否没有差别。
    let not_registered = reminded
        .iter()
        .filter(|document| {
            human
                .get(*document)
                .is_none_or(|(now, _)| now.category != requested)
        })
        .count() as u64;
    if kept.is_empty() && not_registered == 0 && members_unclassified == 0 {
        return Ok(None);
    }
    let mut groups: BTreeMap<(KeptSource, &str), u64> = BTreeMap::new();
    let mut sources: BTreeMap<KeptSource, u64> = BTreeMap::new();
    for row in &kept {
        *groups
            .entry((row.kept.source, row.kept.category.as_str()))
            .or_default() += 1;
        *sources.entry(row.kept.source).or_default() += 1;
    }
    let groups = groups
        .into_iter()
        .map(|((source, category), count)| KeptGroup {
            category: category.to_owned(),
            source,
            count,
        })
        .collect();
    let commands = sources
        .into_iter()
        .map(|(source, count)| KeptCommand {
            source,
            count,
            command: format!(
                "clairmap doc classify --batch {batch} --only-kept {} --category {requested} --apply --project {project}",
                source.as_str()
            ),
        })
        .collect();
    let mut documents = Vec::new();
    for row in kept.iter().take(CategoryReceipt::LISTED) {
        documents.push(KeptDocument {
            document_id: row.document.clone(),
            file_name: super::pipeline_file_name(view, &row.document)?,
            category: row.kept.category.clone(),
            source: row.kept.source,
            member: row.member,
        });
    }
    Ok(Some((
        CategoryReceipt {
            requested,
            kept: kept.len() as u64,
            groups,
            documents,
            commands,
            not_registered,
            members_unclassified,
        },
        kept,
    )))
}

/// 填进导入与批次的报告：汇总，加逐条标出没改的。接续解析之后再算，子文件才在里面。
pub(crate) fn fill(
    view: &Query<'_>,
    report: &mut ImportReport,
    project: &str,
) -> Result<(), SqlError> {
    let Some((receipt, kept)) = receipt(view, project, &report.batch.batch_id)? else {
        return Ok(());
    };
    let kept: BTreeMap<_, _> = kept
        .into_iter()
        .map(|row| (row.document, row.kept))
        .collect();
    for item in &mut report.items {
        // 只提醒的没有登记，不算“没改”。
        if item.provenance_id.is_some()
            && let Some(document) = &item.document_id
        {
            item.kept_category = kept.get(document).cloned();
        }
    }
    report.category = Some(receipt);
    Ok(())
}
