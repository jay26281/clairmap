//! 摘要与分面倒排索引。动态 SQL 只拼接本模块声明的列名，筛选值一律绑定。

use clairmap_contracts::classify::UNCATEGORIZED;
use clairmap_contracts::ingest::{DocSort, PageInfo};
use clairmap_contracts::navigation::{
    DocFacetKind as Kind, DocFacets, DocFacetsParams, Facet, FacetValue,
};
use clairmap_contracts::ontology::{EntityCategory, EntityType};
use clairmap_contracts::parse_cmd::codes::doc_parse;
use std::collections::{BTreeMap, HashMap, HashSet};

use super::{Directory, Terms, code};
use crate::infra::db::{Param, Query, SqlError, Tx};

pub(super) fn delete(tx: &mut Tx<'_>, doc: &str) -> Result<(), SqlError> {
    tx.execute("DELETE FROM nav_term WHERE document_id=?1", &[doc.into()])?;
    tx.execute("DELETE FROM nav_doc WHERE document_id=?1", &[doc.into()])?;
    Ok(())
}

pub(super) fn status(tx: &mut Tx<'_>, doc: &str, status: &str) -> Result<(), SqlError> {
    tx.execute(
        "UPDATE nav_doc SET status=?2 WHERE document_id=?1 AND status<>?2",
        &[doc.into(), status.into()],
    )?;
    Ok(())
}

pub(super) fn write_doc(
    tx: &mut Tx<'_>,
    doc: &str,
    created_hlc: i64,
    size: i64,
    values: [&str; 8],
) -> Result<(), SqlError> {
    let mut params = vec![doc.into(), created_hlc.into(), size.into()];
    params.extend(values.into_iter().map(Param::from));
    tx.execute("INSERT INTO nav_doc(document_id,created_hlc,size,kind,format,ext,name,first_source,status,category,sensitivity)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11) ON CONFLICT(document_id) DO UPDATE SET
        created_hlc=excluded.created_hlc, size=excluded.size,
        kind=excluded.kind, format=excluded.format, ext=excluded.ext, name=excluded.name, first_source=excluded.first_source,
        status=excluded.status, category=excluded.category, sensitivity=excluded.sensitivity
        WHERE (created_hlc,size,kind,format,ext,name,first_source,status,category,sensitivity) IS NOT
          (excluded.created_hlc,excluded.size,excluded.kind,excluded.format,excluded.ext,excluded.name,excluded.first_source,excluded.status,excluded.category,excluded.sensitivity)", &params)?;
    Ok(())
}

pub(super) fn directory(tx: &mut Tx<'_>, dir: &Directory) -> Result<(), SqlError> {
    tx.execute(
        "INSERT INTO nav_dir(id,parent,label,root) VALUES(?1,?2,?3,?4) ON CONFLICT(id) DO NOTHING",
        &[
            (&dir.id).into(),
            (&dir.parent).into(),
            (&dir.label).into(),
            dir.root.as_deref().into(),
        ],
    )?;
    Ok(())
}

pub(super) fn write_terms(
    tx: &mut Tx<'_>,
    doc: &str,
    mut wanted: BTreeMap<(String, String), bool>,
) -> Result<(), SqlError> {
    let current = tx.query_all(
        "SELECT facet,value,direct FROM nav_term WHERE document_id=?1",
        &[doc.into()],
        |r| Ok((r.get_text(0)?, r.get_text(1)?, r.get_i64(2)? != 0)),
    )?;
    for (facet, value, previous) in current {
        let key = (facet, value);
        let direct = wanted.remove(&key);
        let (facet, value) = key;
        match direct {
            None => {
                tx.execute(
                    "DELETE FROM nav_term WHERE document_id=?1 AND facet=?2 AND value=?3",
                    &[doc.into(), (&facet).into(), (&value).into()],
                )?;
            }
            Some(direct) if direct != previous => {
                tx.execute(
                    "UPDATE nav_term SET direct=?4 WHERE document_id=?1 AND facet=?2 AND value=?3",
                    &[doc.into(), (&facet).into(), (&value).into(), direct.into()],
                )?;
            }
            Some(_) => {}
        }
    }
    for ((facet, value), direct) in wanted {
        tx.execute(
            "INSERT INTO nav_term(document_id,facet,value,direct) VALUES(?1,?2,?3,?4)",
            &[doc.into(), (&facet).into(), (&value).into(), direct.into()],
        )?;
    }
    Ok(())
}

pub(super) fn import_json(value: &impl serde::Serialize) -> Result<String, SqlError> {
    serde_json::to_string(value).map_err(|_| SqlError::row_shape(0))
}

pub(super) struct OriginHead {
    kind: String,
    name: String,
    source: String,
    status: String,
}

impl OriginHead {
    pub(super) fn matches(&self, kind: &str, name: &str, source: &str) -> bool {
        self.status == doc_parse::PENDING
            && self.kind == kind
            && self.name == name
            && self.source == source
    }
}

pub(super) fn import_summaries(
    view: &Query<'_>,
    selection: &str,
) -> Result<BTreeMap<String, OriginHead>, SqlError> {
    let rows = view.query_all(
        "SELECT d.document_id,d.kind,d.name,d.first_source,d.status
         FROM json_each(?1) ids CROSS JOIN nav_doc d ON d.document_id=ids.value",
        &[selection.into()],
        |row| {
            Ok((
                row.get_text(0)?,
                OriginHead {
                    kind: row.get_text(1)?,
                    name: row.get_text(2)?,
                    source: row.get_text(3)?,
                    status: row.get_text(4)?,
                },
            ))
        },
    )?;
    Ok(rows.into_iter().collect())
}

#[derive(serde::Serialize)]
pub(super) struct ImportSummary {
    pub(super) document: String,
    pub(super) created_hlc: i64,
    pub(super) size: i64,
    pub(super) kind: &'static str,
    pub(super) format: String,
    pub(super) extension: String,
    pub(super) name: String,
    pub(super) source: String,
}

pub(super) fn write_import_docs(tx: &mut Tx<'_>, docs: &[ImportSummary]) -> Result<(), SqlError> {
    if !docs.is_empty() {
        tx.execute(
            "INSERT INTO nav_doc(document_id,created_hlc,size,kind,format,ext,name,first_source,status,category,sensitivity)
             SELECT value->>'document',value->>'created_hlc',value->>'size',value->>'kind',value->>'format',
                    value->>'extension',value->>'name',value->>'source',?2,?3,'unjudged'
             FROM json_each(?1)",
            &[import_json(&docs)?.as_str().into(), doc_parse::PENDING.into(), UNCATEGORIZED.into()],
        )?;
    }
    Ok(())
}

pub(super) fn write_import_directories<'a>(
    tx: &mut Tx<'_>,
    directories: impl Iterator<Item = &'a Directory>,
) -> Result<(), SqlError> {
    let rows: Vec<_> = directories
        .map(|dir| (&dir.id, &dir.parent, &dir.label, &dir.root))
        .collect();
    if !rows.is_empty() {
        tx.execute(
            "INSERT INTO nav_dir(id,parent,label,root)
             SELECT value->>0,value->>1,value->>2,value->>3 FROM json_each(?1) WHERE true
             ON CONFLICT(id) DO NOTHING",
            &[import_json(&rows)?.as_str().into()],
        )?;
    }
    Ok(())
}

/// 只比较并改动出处贡献的分面，保留实体与标签分面。
pub(super) fn write_import_terms(
    tx: &mut Tx<'_>,
    mut wanted: BTreeMap<String, Terms>,
    existing: &[String],
) -> Result<(), SqlError> {
    if wanted.is_empty() {
        return Ok(());
    }
    let previous = if existing.is_empty() {
        Vec::new()
    } else {
        let selection = import_json(&existing)?;
        tx.query_all(
            "SELECT t.document_id,t.facet,t.value,t.direct
         FROM json_each(?1) ids CROSS JOIN nav_term t ON t.document_id=ids.value
         WHERE t.facet IN ('batch','dir','source')",
            &[selection.as_str().into()],
            |row| {
                Ok((
                    row.get_text(0)?,
                    row.get_text(1)?,
                    row.get_text(2)?,
                    row.get_i64(3)? != 0,
                ))
            },
        )?
    };
    let mut updates = Vec::new();
    let mut removals = Vec::new();
    for (document, facet, value, direct) in previous {
        let key = (facet, value);
        match wanted
            .get_mut(&document)
            .and_then(|terms| terms.remove(&key))
        {
            Some(next) if next != direct => updates.push((document, key.0, key.1, next)),
            Some(_) => {}
            None => removals.push((document, key.0, key.1)),
        }
    }
    for (document, terms) in wanted {
        for ((facet, value), direct) in terms {
            updates.push((document.clone(), facet, value, direct));
        }
    }
    if !removals.is_empty() {
        tx.execute(
            "DELETE FROM nav_term WHERE (document_id,facet,value) IN (
               SELECT value->>0,value->>1,value->>2 FROM json_each(?1))",
            &[import_json(&removals)?.as_str().into()],
        )?;
    }
    if !updates.is_empty() {
        tx.execute(
            "INSERT INTO nav_term(document_id,facet,value,direct)
             SELECT value->>0,value->>1,value->>2,value->>3 FROM json_each(?1) WHERE true
             ON CONFLICT(document_id,facet,value) DO UPDATE SET direct=excluded.direct",
            &[import_json(&updates)?.as_str().into()],
        )?;
    }
    Ok(())
}

pub(super) fn scan(view: &Query<'_>) -> Result<(String, bool), SqlError> {
    view.query_row(
        "SELECT cursor,complete FROM nav_scan WHERE scan_key='project'",
        &[],
        |r| Ok((r.get_text(0)?, r.get_i64(1)? != 0)),
    )
}

pub(super) fn pristine(view: &Query<'_>) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM nav_scan WHERE complete=0 AND cursor='')
         AND NOT EXISTS(SELECT 1 FROM nav_doc)",
        &[],
    )? != 0)
}

pub(super) fn advance(tx: &mut Tx<'_>, cursor: &str, complete: bool) -> Result<(), SqlError> {
    tx.execute(
        "UPDATE nav_scan SET cursor=?1,complete=?2 WHERE scan_key='project'",
        &[cursor.into(), complete.into()],
    )?;
    Ok(())
}

#[cfg(test)]
pub(super) fn snapshot(view: &Query<'_>) -> Result<Vec<(&'static str, Vec<String>)>, SqlError> {
    [
        (
            "nav_doc",
            "SELECT json_array(document_id,created_hlc,size,kind,format,ext,name,first_source,status,category,sensitivity)
             FROM nav_doc ORDER BY document_id",
        ),
        (
            "nav_term",
            "SELECT json_array(document_id,facet,value,direct) FROM nav_term ORDER BY document_id,facet,value",
        ),
        ("nav_dir", "SELECT json_array(id,parent,label,root) FROM nav_dir ORDER BY id"),
        (
            "nav_facet_count",
            "SELECT json_array(facet,value,n) FROM nav_facet_count ORDER BY facet,value",
        ),
    ]
    .into_iter()
    .map(|(table, sql)| Ok((table, view.query_all(sql, &[], |row| row.get_text(0))?)))
    .collect()
}

#[cfg(test)]
pub(super) fn clear_summary(tx: &mut Tx<'_>) -> Result<(), SqlError> {
    tx.execute("DELETE FROM nav_term", &[])?;
    tx.execute("DELETE FROM nav_doc", &[])?;
    tx.execute("DELETE FROM nav_dir", &[])?;
    tx.execute("DELETE FROM nav_facet_count", &[])?;
    Ok(())
}

#[derive(Default)]
struct Filter {
    terms: Vec<(Option<Kind>, String)>,
    params: Vec<String>,
}

impl Filter {
    fn placeholders(&mut self, values: impl IntoIterator<Item = String>) -> String {
        values
            .into_iter()
            .map(|v| {
                self.params.push(v);
                format!("?{}", self.params.len())
            })
            .collect::<Vec<_>>()
            .join(",")
    }

    fn column(&mut self, facet: Option<Kind>, column: &str, values: Vec<String>) {
        if !values.is_empty() {
            let marks = self.placeholders(values);
            self.terms.push((facet, format!("d.{column} IN ({marks})")));
        }
    }

    fn category(&mut self, values: Vec<String>) {
        self.column(Some(Kind::Category), "category", values);
    }

    fn member(&mut self, facet: &str, values: Vec<String>, direct: bool) -> Option<String> {
        if values.is_empty() {
            return None;
        }
        let marks = self.placeholders(values);
        let direct = if direct { " AND direct=1" } else { "" };
        Some(format!(
            "d.document_id IN (SELECT document_id FROM nav_term WHERE facet='{facet}' AND value IN ({marks}){direct})"
        ))
    }

    fn member_filter(&mut self, facet: Kind, term: &str, values: Vec<String>, direct: bool) {
        if let Some(term) = self.member(term, values, direct) {
            self.terms.push((Some(facet), term));
        }
    }

    fn substring(&mut self, facet: Option<Kind>, column: &str, value: &Option<String>) {
        if let Some(term) = value.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            let mark = self.placeholders([term.to_owned()]);
            self.terms
                .push((facet, format!("instr(lower(d.{column}),lower({mark}))>0")));
        }
    }

    /// 任一条还在用的出处的来源包含这段文字：看来源分面的各个值，与它的计数同一口径。
    fn source(&mut self, value: &Option<String>) {
        if let Some(term) = value.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            let mark = self.placeholders([term.to_owned()]);
            self.terms.push((
                Some(Kind::Source),
                format!(
                    "d.document_id IN (SELECT document_id FROM nav_term WHERE facet='source' \
                     AND instr(lower(value),lower({mark}))>0)"
                ),
            ));
        }
    }

    fn parameters(&self) -> Vec<Param<'_>> {
        self.params.iter().map(Param::from).collect()
    }

    fn clause<'a>(&self, terms: impl Iterator<Item = &'a str>) -> String {
        let terms: Vec<_> = terms.collect();
        if terms.is_empty() {
            "1".into()
        } else {
            terms.join(" AND ")
        }
    }
}

fn filter(params: &DocFacetsParams) -> Filter {
    let mut f = Filter::default();
    f.column(None, "kind", params.kind.into_iter().map(code).collect());
    f.column(
        None,
        "ext",
        params
            .r#type
            .iter()
            .map(|kind| {
                let kind = kind.trim().trim_start_matches('.');
                if kind == "-" {
                    String::new()
                } else {
                    kind.to_lowercase()
                }
            })
            .collect(),
    );
    f.substring(None, "name", &params.name);
    f.source(&params.source);
    f.member_filter(
        Kind::Batch,
        "batch",
        params.batch.iter().cloned().collect(),
        false,
    );
    f.column(
        Some(Kind::Format),
        "format",
        params.format_group.iter().copied().map(code).collect(),
    );
    f.member_filter(
        Kind::Dir,
        "dir",
        params.dir.iter().cloned().collect(),
        params.dir_direct,
    );
    let group = f.member(
        "entity_category",
        params.entity_category.iter().copied().map(code).collect(),
        false,
    );
    let kind = f.member(
        "entity_type",
        params.entity_type.iter().copied().map(code).collect(),
        false,
    );
    let members = group.into_iter().chain(kind).collect::<Vec<_>>();
    if !members.is_empty() {
        f.terms
            .push((Some(Kind::Entity), format!("({})", members.join(" OR "))));
    }
    f.member_filter(Kind::Tag, "tag", params.tag.clone(), false);
    f.column(
        Some(Kind::Status),
        "status",
        params.status.iter().copied().map(code).collect(),
    );
    f.category(params.category.clone());
    f.column(
        Some(Kind::Sensitivity),
        "sensitivity",
        params.sensitivity.iter().copied().map(code).collect(),
    );
    f
}

type DocumentStates = Vec<(String, Option<String>)>;

pub(super) fn documents_with_category(
    view: &Query<'_>,
    ids: &[String],
    category: &str,
) -> Result<HashSet<String>, SqlError> {
    if ids.is_empty() {
        return Ok(HashSet::new());
    }
    let mut f = Filter::default();
    f.category(vec![category.to_owned()]);
    f.column(None, "document_id", ids.to_vec());
    let clause = f.clause(f.terms.iter().map(|(_, term)| term.as_str()));
    view.query_all(
        &format!("SELECT d.document_id FROM nav_doc d WHERE {clause}"),
        &f.parameters(),
        |row| row.get_text(0),
    )
    .map(|rows| rows.into_iter().collect())
}

pub(super) fn document_states(
    view: &Query<'_>,
    params: &DocFacetsParams,
    sort: DocSort,
    desc: bool,
    page: &PageInfo,
) -> Result<(DocumentStates, u64), SqlError> {
    let f = filter(params);
    let clause = f.clause(f.terms.iter().map(|(_, term)| term.as_str()));
    let direction = if desc { "DESC" } else { "ASC" };
    let prefix = match sort {
        DocSort::Imported => format!(
            "(d.created_hlc >> {}) {direction}, lower(NULLIF(d.name,'')) {direction}, ",
            clairmap_contracts::common::Hlc::COUNTER_BITS
        ),
        DocSort::Name => format!("lower(NULLIF(d.name,'')) {direction}, "),
        DocSort::Size => format!("d.size {direction}, "),
        DocSort::Type => format!("d.ext {direction}, lower(NULLIF(d.name,'')) {direction}, "),
    };
    let mut values = f.parameters();
    let filter_args = values.len();
    values.extend([Param::from(page.limit), Param::from(page.offset)]);
    let rows = view.query_all(
        &format!(
            "SELECT d.document_id,NULLIF(d.status,'none'),count(*) OVER () FROM nav_doc d WHERE {clause}
            ORDER BY {prefix}d.created_hlc {direction},d.document_id {direction}
            LIMIT ?{} OFFSET ?{}",
            filter_args + 1,
            filter_args + 2
        ),
        &values,
        |row| Ok(((row.get_text(0)?, row.get_opt_text(1)?), row.get_i64(2)? as u64)),
    )?;
    let total = match rows.first() {
        Some((_, total)) => *total,
        None if page.offset == 0 => 0,
        None => view.query_i64(
            &format!("SELECT count(*) FROM nav_doc d WHERE {clause}"),
            &values[..filter_args],
        )? as u64,
    };
    Ok((rows.into_iter().map(|(state, _)| state).collect(), total))
}

const ALL: [Kind; 9] = [
    Kind::Format,
    Kind::Dir,
    Kind::Source,
    Kind::Batch,
    Kind::Entity,
    Kind::Tag,
    Kind::Status,
    Kind::Category,
    Kind::Sensitivity,
];

fn value(value: String, count: i64) -> FacetValue {
    FacetValue {
        value,
        label: None,
        count: count as u64,
        path: None,
        has_children: None,
        types: Vec::new(),
    }
}

fn column_name(facet: Kind) -> Option<&'static str> {
    match facet {
        Kind::Format => Some("format"),
        Kind::Status => Some("status"),
        Kind::Category => Some("category"),
        Kind::Sensitivity => Some("sensitivity"),
        _ => None,
    }
}

fn term_name(facet: Kind) -> Option<&'static str> {
    match facet {
        Kind::Dir => Some("dir"),
        Kind::Source => Some("source"),
        Kind::Batch => Some("batch"),
        Kind::Entity => Some("entity_category"),
        Kind::Tag => Some("tag"),
        _ => None,
    }
}

fn bit(facet: Kind) -> u64 {
    ALL.iter()
        .position(|&key| key == facet)
        .map_or(0, |i| 1 << i)
}

type Counts = HashMap<String, u64>;

#[derive(Default)]
struct Tally {
    total: u64,
    values: HashMap<&'static str, Counts>,
}

impl Tally {
    fn add(&mut self, key: &'static str, value: &str) {
        let counts = self.values.entry(key).or_default();
        if let Some(count) = counts.get_mut(value) {
            *count += 1;
        } else {
            counts.insert(value.to_owned(), 1);
        }
    }

    fn values(&mut self, key: &str) -> Vec<FacetValue> {
        let mut values: Vec<_> = self
            .values
            .remove(key)
            .unwrap_or_default()
            .into_iter()
            .map(|(key, count)| value(key, count as i64))
            .collect();
        values.sort_unstable_by(|a, b| b.count.cmp(&a.count).then_with(|| a.value.cmp(&b.value)));
        values.truncate(201);
        values
    }
}

/// 每份资料只判断一次各条件。记录未满足的分面位，统计时只忽略本分面的位。
fn tally_filtered(
    view: &Query<'_>,
    wanted: &[Kind],
    filter: &Filter,
    root: &str,
) -> Result<Tally, SqlError> {
    let mut tally = Tally::default();
    let shared = filter.clause(
        filter
            .terms
            .iter()
            .filter(|(kind, _)| kind.is_none())
            .map(|(_, term)| term.as_str()),
    );
    let failed = filter
        .terms
        .iter()
        .filter_map(|(kind, term)| {
            Some(format!(
                "CASE WHEN {term} THEN 0 ELSE {} END",
                bit((*kind)?)
            ))
        })
        .fold(String::from("0"), |sql, term| format!("{sql} | {term}"));
    let columns: Vec<_> = wanted
        .iter()
        .filter_map(|&kind| Some((bit(kind), column_name(kind)?)))
        .collect();
    let terms: Vec<_> = wanted
        .iter()
        .filter_map(|&kind| Some((bit(kind), term_name(kind)?)))
        .chain(
            wanted
                .contains(&Kind::Entity)
                .then_some((bit(Kind::Entity), "entity_type")),
        )
        .collect();
    let term_mask = terms.iter().fold(0, |bits, (bit, _)| bits | bit);
    let scalar_sql: String = columns
        .iter()
        .map(|(_, name)| format!(",d.{name}"))
        .collect();
    let mut eligible = HashMap::new();
    view.for_each(
        &format!("SELECT d.document_id,({failed}){scalar_sql} FROM nav_doc d WHERE {shared}"),
        &filter.parameters(),
        |row| {
            let rejected = row.get_i64(1)? as u64;
            if rejected == 0 {
                tally.total += 1;
            }
            for (i, &(bit, name)) in columns.iter().enumerate() {
                if rejected & !bit == 0 {
                    tally.add(name, row.get_str(i + 2)?);
                }
            }
            if term_mask != 0
                && (rejected == 0 || rejected.is_power_of_two() && rejected & term_mask != 0)
            {
                eligible.insert(row.get_text(0)?, rejected);
            }
            Ok(true)
        },
    )?;
    if eligible.is_empty() {
        return Ok(tally);
    }
    let term_names = terms
        .iter()
        .map(|(_, name)| format!("'{name}'"))
        .collect::<Vec<_>>()
        .join(",");
    view.for_each(
        &format!(
            "SELECT document_id,facet,value FROM nav_term
            WHERE facet IN ({term_names}) AND (facet<>'dir' OR value IN (
                SELECT id FROM nav_dir WHERE parent=?1))"
        ),
        &[root.into()],
        |row| {
            let doc = row.get_str(0)?;
            if let Some(&rejected) = eligible.get(doc) {
                let facet = row.get_str(1)?;
                if let Some(&(bit, name)) = terms.iter().find(|(_, name)| *name == facet)
                    && rejected & !bit == 0
                {
                    tally.add(name, row.get_str(2)?);
                }
            }
            Ok(true)
        },
    )?;
    Ok(tally)
}

fn terms(view: &Query<'_>, facet: &str) -> Result<Vec<FacetValue>, SqlError> {
    view.query_all(
        "SELECT value,n FROM nav_facet_count WHERE facet=?1 ORDER BY n DESC,value LIMIT 201",
        &[facet.into()],
        |r| Ok(value(r.get_text(0)?, r.get_i64(1)?)),
    )
}

const HAS_CHILDREN: &str = "EXISTS(SELECT 1 FROM nav_dir child JOIN nav_term edge
    ON edge.facet='dir' AND edge.value=child.id WHERE child.parent=p.id)";

fn directories(
    view: &Query<'_>,
    root: &str,
    counts: Option<Counts>,
) -> Result<Vec<FacetValue>, SqlError> {
    let mut values = Vec::new();
    let (select_count, term_join) = if counts.is_some() {
        ("0", "")
    } else {
        (
            "t.n",
            "JOIN nav_facet_count t ON t.facet='dir' AND t.value=p.id",
        )
    };
    view.for_each(
        &format!(
            "SELECT p.id,p.label,p.root,{select_count},{HAS_CHILDREN}
            FROM nav_dir p {term_join} WHERE p.parent=?1 ORDER BY p.label,p.id"
        ),
        &[root.into()],
        |r| {
            let id = r.get_text(0)?;
            let count = if let Some(counts) = &counts {
                let Some(&count) = counts.get(&id) else {
                    return Ok(true);
                };
                count as i64
            } else {
                r.get_i64(3)?
            };
            let mut item = value(id, count);
            item.label = Some(r.get_text(1)?);
            item.path = r.get_opt_text(2)?;
            item.has_children = Some(r.get_i64(4)? != 0);
            values.push(item);
            Ok(values.len() < 201)
        },
    )?;
    Ok(values)
}

fn entity_labels(groups: &mut [FacetValue], types: &[FacetValue]) {
    for group in groups {
        group.label = crate::infra::db::parse_enum::<EntityCategory>(&group.value)
            .map(|c| c.name_zh().to_owned());
        group.types = types
            .iter()
            .filter(|term| {
                crate::infra::db::parse_enum::<EntityType>(&term.value)
                    .is_some_and(|kind| code(kind.category()) == group.value)
            })
            .cloned()
            .collect();
    }
}

pub(super) fn facets(
    view: &Query<'_>,
    params: &DocFacetsParams,
    incomplete: bool,
) -> Result<DocFacets, SqlError> {
    let wanted = if params.facet.is_empty() {
        &ALL[..]
    } else {
        &params.facet
    };
    let wanted = wanted.iter().fold(Vec::new(), |mut unique, &facet| {
        if !unique.contains(&facet) {
            unique.push(facet);
        }
        unique
    });
    let root = params.dir.as_deref().unwrap_or_default();
    let filter = filter(params);
    let mut tally = if filter.terms.is_empty() {
        None
    } else {
        Some(tally_filtered(view, &wanted, &filter, root)?)
    };
    let total = if let Some(tally) = &tally {
        tally.total
    } else {
        count(view)?
    };
    let mut facets = Vec::new();
    for facet in wanted {
        let mut values = if facet == Kind::Dir {
            directories(
                view,
                root,
                tally
                    .as_mut()
                    .map(|t| t.values.remove("dir").unwrap_or_default()),
            )?
        } else if let Some(column) = column_name(facet) {
            if let Some(tally) = &mut tally {
                tally.values(column)
            } else {
                terms(view, column)?
            }
        } else if let Some(name) = term_name(facet) {
            if let Some(tally) = &mut tally {
                tally.values(name)
            } else {
                terms(view, name)?
            }
        } else {
            Vec::new()
        };
        if facet == Kind::Entity {
            let types = match &mut tally {
                Some(tally) => tally.values("entity_type"),
                None => terms(view, "entity_type")?,
            };
            entity_labels(&mut values, &types);
        }
        let more = values.len() > 200;
        values.truncate(200);
        facets.push(Facet {
            facet,
            values,
            more,
            unavailable: false,
        });
    }
    Ok(DocFacets {
        total,
        facets,
        summary_incomplete: incomplete,
    })
}

pub(super) fn count(view: &Query<'_>) -> Result<u64, SqlError> {
    Ok(view.query_i64(
        "SELECT coalesce(sum(n),0) FROM nav_facet_count WHERE facet='format'",
        &[],
    )? as u64)
}
