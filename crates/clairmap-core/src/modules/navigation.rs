//! 从资料事实维护导航摘要。派生数据可重建，旧项目按游标分批补齐。

mod import;
mod store;

pub(crate) use import::ImportOrigins;

use std::collections::{BTreeMap, HashSet};

use clairmap_contracts::classify::{BUILTIN_CATEGORIES, UNCATEGORIZED};
use clairmap_contracts::ingest::{DocListParams, DocumentList};
use clairmap_contracts::navigation::{DocFacetKind, DocFacets, DocFacetsParams, FormatGroup};

use crate::infra::db::{
    Migration, ModuleMigrations, Query, SqlError, TableClass, TableSpec, Tx, parse_enum,
};
use crate::modules::{classify, extract, ingest, parse};

pub(crate) static PROJECT_MIGRATIONS: ModuleMigrations = ModuleMigrations {
    module: "nav",
    tables: &[
        TableSpec::table("nav_doc", TableClass::X),
        TableSpec::table("nav_term", TableClass::X),
        TableSpec::table("nav_dir", TableClass::X),
        TableSpec::table("nav_facet_count", TableClass::X),
        TableSpec::table("nav_scan", TableClass::L),
    ],
    steps: &[Migration {
        version: 1,
        name: "navigation",
        sql: include_str!("navigation/migrations/0001_navigation.sql"),
    }],
};

pub(crate) fn available(view: &Query<'_>) -> Result<bool, SqlError> {
    crate::infra::db::has_migration(view, "nav", 1)
}

pub(crate) fn category_available(view: &Query<'_>) -> Result<bool, SqlError> {
    Ok(available(view)? && classify::available(view)?)
}

/// 在调用方的读快照内，按资料列表的生效类别筛选一批候选。
pub(crate) fn documents_with_category(
    view: &Query<'_>,
    ids: &[String],
    category: &str,
) -> Result<HashSet<String>, SqlError> {
    store::documents_with_category(view, ids, category)
}

/// 暂缓和恢复只改变状态，摘要的其余字段仍有效。
pub(crate) fn refresh_status(tx: &mut Tx<'_>, documents: &[String]) -> Result<(), SqlError> {
    if !documents.is_empty() && available(&tx.query_view())? {
        for doc in documents {
            let (status, _) = parse::navigation_state(&tx.query_view(), doc)?;
            store::status(tx, doc, &status)?;
        }
    }
    Ok(())
}

struct Directory {
    id: String,
    parent: String,
    label: String,
    root: Option<String>,
}

/// 用项目和目录的身份生成稳定的选择器；路径本身只保留在项目库的派生数据里。
fn dir_id(project: &str, root: &[u8], relative: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    for part in [project.as_bytes(), root, relative] {
        digest.update((part.len() as u64).to_be_bytes());
        digest.update(part);
    }
    format!(
        "dir_{}",
        crate::infra::db::hex_lower(&digest.finalize()[..16])
    )
}

/// 以入库的无损路径分量计算目录身份。相对路径统一以斜杠分隔，只用于确定导入根的深度。
fn directories(project: &str, absolute: &[u8], relative: Option<&str>) -> Vec<Directory> {
    let drive = absolute.get(1) == Some(&b':') && absolute[0].is_ascii_alphabetic();
    let windows = drive || absolute.starts_with(br"\\");
    let separator = |b: u8| b == b'/' || (windows && b == b'\\');
    let boundaries: Vec<_> = absolute
        .windows(2)
        .enumerate()
        .filter(|(_, pair)| separator(pair[0]) && !separator(pair[1]))
        .map(|(index, _)| index)
        .collect();
    let depth = relative
        .map(|name| name.split('/').filter(|part| !part.is_empty()).count())
        .unwrap_or(1)
        .max(1);
    let Some(root_index) = boundaries
        .len()
        .checked_sub(depth)
        .or_else(|| boundaries.len().checked_sub(1))
    else {
        return Vec::new();
    };
    let boundary = boundaries[root_index];
    let root_end = boundary + usize::from(boundary == 0 || (drive && boundary == 2));
    let root = &absolute[..root_end];
    let label = root.rsplit(|b| separator(*b)).next().unwrap_or_default();
    let root_text = String::from_utf8_lossy(root).into_owned();
    let mut result = vec![Directory {
        id: dir_id(project, root, b""),
        parent: String::new(),
        label: if label.is_empty() {
            root_text.clone()
        } else {
            String::from_utf8_lossy(label).into_owned()
        },
        root: Some(root_text),
    }];
    for pair in boundaries[root_index..].windows(2) {
        let [left, right] = [pair[0] + 1, pair[1]];
        let parent = result.last().map(|dir| dir.id.clone()).unwrap_or_default();
        result.push(Directory {
            id: dir_id(project, root, &absolute[boundary + 1..right]),
            parent,
            label: String::from_utf8_lossy(&absolute[left..right]).into_owned(),
            root: None,
        });
    }
    result
}

fn code<T: serde::Serialize>(value: T) -> String {
    crate::infra::db::enum_text(&value).unwrap_or_default()
}

fn detected_group(detected: &str) -> FormatGroup {
    match detected {
        "text" | "vsd" | "encrypted_office" => FormatGroup::Document,
        "rust" | "python" | "javascript" | "typescript" | "csharp" | "shell" | "powershell"
        | "batch" | "ruby" | "lua" | "perl" | "r" | "swift" | "kotlin" => FormatGroup::Code,
        "wireguard" => FormatGroup::Config,
        "keys" | "pgp" => FormatGroup::KeyCert,
        format => FormatGroup::of_extension(format),
    }
}

fn file_extension(name: &str) -> String {
    name.rsplit_once('.')
        .map_or("", |(_, ext)| ext)
        .to_ascii_lowercase()
}

type Terms = BTreeMap<(String, String), bool>;

/// 整份摘要与导入的增量更新共用出处分面算法。
fn origin_facets(project: &str, origins: Vec<ingest::NavigationOrigin>) -> (Vec<Directory>, Terms) {
    let mut dirs = BTreeMap::new();
    let mut terms = BTreeMap::new();
    for item in origins {
        if let Some(source) = item.source {
            terms.insert(("source".to_owned(), source), true);
        }
        terms.insert(("batch".to_owned(), item.batch), true);
        if matches!(item.method.as_str(), "file" | "folder") {
            let children = directories(project, &item.path, item.relative.as_deref());
            let last = children.len().saturating_sub(1);
            for (i, dir) in children.into_iter().enumerate() {
                let entry = dirs.entry(dir.id.clone()).or_insert((dir, false));
                entry.1 |= i == last;
            }
        }
    }
    if dirs.is_empty() {
        dirs.insert(
            "no_path".into(),
            (
                Directory {
                    id: "no_path".into(),
                    parent: String::new(),
                    label: "没有路径".into(),
                    root: None,
                },
                true,
            ),
        );
    }
    let directories = dirs
        .into_values()
        .map(|(dir, direct)| {
            terms.insert(("dir".to_owned(), dir.id.clone()), direct);
            dir
        })
        .collect();
    (directories, terms)
}

/// 出处、解析与抽取的事务钩子。规则分类在同一快照读取信号。
pub(crate) fn refresh(tx: &mut Tx<'_>, doc: &str, classify_rules: bool) -> Result<(), SqlError> {
    #[cfg(test)]
    FULL_REFRESHES.with(|count| count.set(count.get() + 1));
    let view = tx.query_view();
    if !available(&view)? {
        return Ok(());
    }
    let Some((created_hlc, size)) = ingest::navigation_order(&view, doc)? else {
        return store::delete(tx, doc);
    };
    if store::pristine(&view)? && ingest::search_document_ids(&view, "", 2)?.len() == 1 {
        store::advance(tx, "", true)?;
    }
    let view = tx.query_view();
    let origins = ingest::navigation_origins(&view, doc)?;
    let first = origins.first();
    let name = first.and_then(|p| p.name.as_deref()).unwrap_or_default();
    let note = first.is_some_and(|p| p.method == "note");
    let ext = file_extension(name);
    let (status, detected) = parse::navigation_state(&view, doc)?;
    let format = if note {
        FormatGroup::Note
    } else if let Some(detected) = &detected {
        detected_group(detected)
    } else {
        FormatGroup::of_extension(if ext.is_empty() { name } else { &ext })
    };
    let entities = extract::navigation_entities(&view, doc)?;
    let tags = extract::navigation_tags(&view, doc)?;
    let classification = classify::available(&view)?;
    if classification && classify_rules {
        classify::refresh_rules(tx, doc, format, &entities, &tags)?;
    }
    let values = classify::values(&tx.query_view(), doc, tags)?;
    let kind = if note { "note" } else { "file" };
    store::write_doc(
        tx,
        doc,
        created_hlc,
        size,
        [
            kind,
            &code(format),
            &ext,
            name,
            first.and_then(|p| p.source.as_deref()).unwrap_or_default(),
            &status,
            values
                .category
                .as_ref()
                .map_or("uncategorized", |v| &v.value),
            values.sensitivity.as_ref().map_or("unjudged", |v| &v.value),
        ],
    )?;
    let id = tx.project_id().unwrap_or_default().to_owned();
    let (directories, mut terms) = origin_facets(&id, origins);
    for directory in directories {
        store::directory(tx, &directory)?;
    }
    for (entity, _) in entities {
        terms.insert(("entity_type".to_owned(), code(entity)), true);
        terms.insert(
            ("entity_category".to_owned(), code(entity.category())),
            true,
        );
    }
    for tag in values.tags {
        terms.insert(("tag".to_owned(), tag.value), true);
    }
    store::write_terms(tx, doc, terms)
}

#[cfg(test)]
thread_local! {
    static FULL_REFRESHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static IMPORT_REFRESHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn take_refresh_counts() -> (usize, usize) {
    (
        IMPORT_REFRESHES.with(|count| count.replace(0)),
        FULL_REFRESHES.with(|count| count.replace(0)),
    )
}

/// 清空派生摘要，从已提交的资料事实重建，再逐表比较。
#[cfg(test)]
pub(crate) fn assert_rebuild_matches(session: &crate::modules::project::ProjectSession) {
    use crate::modules::ingest::test_support::write_tx;

    write_tx(session, |tx| {
        assert!(!incomplete(&tx.query_view())?);
        let before = store::snapshot(&tx.query_view())?;
        store::clear_summary(tx)?;
        store::advance(tx, "", false)?;
        let mut cursor = String::new();
        loop {
            let documents = ingest::search_document_ids(&tx.query_view(), &cursor, 64)?;
            for document in &documents {
                // 重建摘要时读取已提交的分类事实。
                refresh(tx, document, false)?;
            }
            let Some(last) = documents.into_iter().last() else {
                break;
            };
            cursor = last;
        }
        store::advance(tx, &cursor, true)?;
        let after = store::snapshot(&tx.query_view())?;
        for ((table, before), (_, after)) in before.into_iter().zip(after) {
            assert!(before == after, "重建前后 {table} 的行不同");
        }
        Ok::<_, SqlError>(())
    });
}

pub(crate) fn incomplete(view: &Query<'_>) -> Result<bool, SqlError> {
    if !available(view)? {
        return Ok(true);
    }
    let (_, complete) = store::scan(view)?;
    Ok(!complete && store::count(view)? < ingest::search_document_count_after(view, "")?)
}

/// 旧库一批最多 64 份。游标与当批摘要一起提交。
pub(crate) fn backfill(tx: &mut Tx<'_>) -> Result<u64, SqlError> {
    let (cursor, complete) = store::scan(&tx.query_view())?;
    if complete {
        return Ok(0);
    }
    let docs = ingest::search_document_ids(&tx.query_view(), &cursor, 64)?;
    for doc in &docs {
        refresh(tx, doc, true)?;
    }
    store::advance(tx, docs.last().unwrap_or(&cursor), docs.len() < 64)?;
    Ok(docs.len() as u64)
}

pub(crate) fn filtered(params: &DocListParams) -> bool {
    !params.format_group.is_empty()
        || params.dir.is_some()
        || params.dir_direct
        || !params.entity_category.is_empty()
        || !params.entity_type.is_empty()
        || !params.tag.is_empty()
        || !params.category.is_empty()
        || !params.sensitivity.is_empty()
}

pub(crate) fn document_list(
    view: &Query<'_>,
    params: &DocListParams,
) -> Result<DocumentList, ingest::IngestError> {
    let mut page = ingest::document_page_info(params)?;
    let batch = params
        .batch
        .as_deref()
        .map(|batch| ingest::resolve_navigation_batch(view, batch))
        .transpose()?;
    let (states, total) = store::document_states(
        view,
        &DocFacetsParams {
            batch,
            kind: params.kind,
            status: params.status.clone(),
            r#type: params.r#type.clone(),
            source: params.source.clone(),
            name: params.name.clone(),
            format_group: params.format_group.clone(),
            dir: params.dir.clone(),
            dir_direct: params.dir_direct,
            entity_category: params.entity_category.clone(),
            entity_type: params.entity_type.clone(),
            tag: params.tag.clone(),
            category: params.category.clone(),
            sensitivity: params.sensitivity.clone(),
            ..Default::default()
        },
        params.sort.unwrap_or_default(),
        params.desc,
        &page,
    )?;
    page.total = total;
    ingest::document_list_page(view, states, page)
}

pub(crate) fn facets(view: &Query<'_>, params: &DocFacetsParams) -> Result<DocFacets, SqlError> {
    if !available(view)? {
        return Ok(DocFacets {
            total: 0,
            facets: Vec::new(),
            summary_incomplete: true,
        });
    }
    let mut result = store::facets(view, params, incomplete(view)?)?;
    for facet in &mut result.facets {
        match facet.facet {
            DocFacetKind::Category => {
                for item in &mut facet.values {
                    item.label = if item.value == UNCATEGORIZED {
                        Some("未分类".into())
                    } else {
                        BUILTIN_CATEGORIES
                            .iter()
                            .find(|(id, _)| *id == item.value)
                            .map(|(_, name)| (*name).to_owned())
                    };
                }
            }
            DocFacetKind::Sensitivity => {
                for item in &mut facet.values {
                    item.label = if item.value == "unjudged" {
                        Some("未判断".into())
                    } else {
                        parse_enum(&item.value).and_then(|level| {
                            classify::SENSITIVITY_NAMES
                                .iter()
                                .find(|(id, _)| *id == level)
                                .map(|(_, name)| (*name).to_owned())
                        })
                    };
                }
            }
            DocFacetKind::Batch if !facet.values.is_empty() => {
                let ids = facet
                    .values
                    .iter()
                    .map(|item| item.value.as_str())
                    .collect::<Vec<_>>();
                let times = ingest::navigation_batch_starts(view, &ids)?;
                for item in &mut facet.values {
                    item.label = times.get(&item.value).map(|time| format!("导入于 {time}"));
                }
            }
            _ => {}
        }
    }
    Ok(result)
}

pub(crate) fn valid_directory(selector: &str) -> bool {
    selector == "no_path"
        || selector.strip_prefix("dir_").is_some_and(|id| {
            id.len() == 32
                && id
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sch_004_directory_keys_preserve_raw_names_and_import_roots() {
        let a = directories("project", b"/root/\x80/sub/file", Some("�/sub/file"));
        let b = directories("project", b"/root/\x81/sub/file", Some("�/sub/file"));
        assert_eq!(a[0].id, b[0].id);
        assert_eq!(a[1].label, b[1].label);
        assert_ne!(a[1].id, b[1].id);
        assert_ne!(a[2].id, b[2].id);
        let windows = directories(
            "project",
            br"\\host\share\docs\inner\file",
            Some("inner/file"),
        );
        assert_eq!(windows[0].root.as_deref(), Some(r"\\host\share\docs"));
        assert_eq!(windows[1].label, "inner");
    }

    #[test]
    fn sch_004_detected_format_names_follow_the_worker_protocol() {
        assert_eq!(detected_group("rust"), FormatGroup::Code);
        assert_eq!(detected_group("text"), FormatGroup::Document);
        assert_eq!(detected_group("wireguard"), FormatGroup::Config);
        assert_eq!(detected_group("keys"), FormatGroup::KeyCert);
    }
}
