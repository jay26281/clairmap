//! 资料分类的规则与人工决定。两种来源分别保留，读时选择生效值。

mod store;

use clairmap_contracts::classify::{
    BUILTIN_CATEGORIES, ClassCategory, ClassLayer, ClassList, ClassSource, Classified,
    DocClassifyParams, KeptCategory, KeptSource, Sensitivity, SensitivityLevel,
};
use clairmap_contracts::ingest::DocumentSummary;
use clairmap_contracts::navigation::FormatGroup;
use clairmap_contracts::ontology::EntityType;

use crate::infra::db::{Migration, ModuleMigrations, Query, SqlError, TableClass, TableSpec, Tx};
use crate::infra::ids::HmacIds;

pub(crate) static PROJECT_MIGRATIONS: ModuleMigrations = ModuleMigrations {
    module: "cls",
    tables: &[
        TableSpec::table("cls_human", TableClass::S),
        TableSpec::table("cls_batch", TableClass::S),
        TableSpec::table("cls_rule", TableClass::X),
    ],
    steps: &[Migration {
        version: 1,
        name: "classify",
        sql: include_str!("classify/migrations/0001_classify.sql"),
    }],
};

pub(crate) fn available(view: &Query<'_>) -> Result<bool, SqlError> {
    crate::infra::db::has_migration(view, "cls", 1)
}

/// 导入时指定的，来源记成这个。
const IMPORT_BASIS: &str = "import";

pub(crate) const SENSITIVITY_NAMES: &[(Sensitivity, &str)] = &[
    (Sensitivity::Normal, "一般"),
    (Sensitivity::Important, "重要"),
    (Sensitivity::Core, "核心"),
];

pub(crate) fn list() -> ClassList {
    ClassList {
        categories: BUILTIN_CATEGORIES
            .iter()
            .map(|(id, name)| ClassCategory {
                id: (*id).into(),
                name: (*name).into(),
                description: None,
                layer: ClassLayer::Builtin,
            })
            .collect(),
        sensitivities: SENSITIVITY_NAMES
            .iter()
            .map(|&(id, name)| SensitivityLevel {
                id,
                name: name.into(),
            })
            .collect(),
    }
}

pub(crate) fn validate(
    category: Option<&str>,
    tags: &[String],
) -> Result<Vec<String>, &'static str> {
    if category.is_some_and(|id| !BUILTIN_CATEGORIES.iter().any(|(key, _)| *key == id)) {
        return Err("类别须为 class list 列出的 ID");
    }
    if tags.len() > 32 {
        return Err("一次至多指定 32 个标签");
    }
    let mut out = std::collections::BTreeSet::new();
    for tag in tags {
        let tag = tag.trim();
        if tag.is_empty() || tag.chars().count() > 64 || tag.chars().any(char::is_control) {
            return Err("标签须为 1–64 个字符，且不能含控制字符");
        }
        out.insert(tag.to_owned());
    }
    Ok(out.into_iter().collect())
}

pub(crate) fn save_batch(
    tx: &mut Tx<'_>,
    batch: &str,
    category: Option<&str>,
    tags: &[String],
) -> Result<(), SqlError> {
    if category.is_some() || !tags.is_empty() {
        store::save_batch(tx, batch, category, tags)?;
    }
    Ok(())
}

/// 批次输入在首次登记出处的同一事务中应用。成员使用由导入模块追溯到的批次。
pub(crate) fn apply_batch(
    tx: &mut Tx<'_>,
    doc: &str,
    batch: &str,
    parent: Option<&str>,
) -> Result<(), SqlError> {
    if !available(&tx.query_view())? {
        return Ok(());
    }
    let source = if let Some(parent) = parent {
        crate::modules::ingest::classification_batch(&tx.query_view(), parent)?
            .unwrap_or_else(|| batch.to_owned())
    } else {
        batch.to_owned()
    };
    if let Some((mut category, mut tags)) = store::batch(&tx.query_view(), &source)? {
        // 已有人工类别的，重复导入一律不改；子文件连手动清掉的也不再归。
        if category.is_some() && human_category(&tx.query_view(), doc)?.is_some() {
            category = None;
        }
        if parent.is_some() {
            let view = tx.query_view();
            if category.is_some() && store::has_human_decision(&view, doc, "category")? {
                category = None;
            }
            let mut inherited = Vec::new();
            for tag in tags {
                if !store::has_human_decision(&view, doc, &format!("tag:{tag}"))? {
                    inherited.push(tag);
                }
            }
            tags = inherited;
        }
        apply(
            tx,
            doc,
            &DocClassifyParams {
                category,
                tag: tags,
                ..Default::default()
            },
            IMPORT_BASIS,
        )?;
    }
    Ok(())
}

/// 一批导入指定的类别；没有指定、或分类还没有启用时为空。
pub(crate) fn batch_category(view: &Query<'_>, batch: &str) -> Result<Option<String>, SqlError> {
    if !available(view)? {
        return Ok(None);
    }
    Ok(store::batch(view, batch)?.and_then(|(category, _)| category))
}

/// 这些资料里有人工类别的：现在的类别与来源，以及设下它的 HLC。
pub(crate) fn human_categories(
    view: &Query<'_>,
    documents: &[&str],
) -> Result<std::collections::BTreeMap<String, (KeptCategory, i64)>, SqlError> {
    if documents.is_empty() || !available(view)? {
        return Ok(std::collections::BTreeMap::new());
    }
    Ok(store::human_categories(view, documents)?
        .into_iter()
        .map(|(document, category, basis, at)| {
            let source = if basis == IMPORT_BASIS {
                KeptSource::Import
            } else {
                KeptSource::Manual
            };
            (document, (KeptCategory { category, source }, at))
        })
        .collect())
}

/// 其中没有类别、用户也没有清除过的份数：从来没归过。规则归的不算归过。
pub(crate) fn never_classified(view: &Query<'_>, documents: &[&str]) -> Result<u64, SqlError> {
    if documents.is_empty() || !available(view)? {
        return Ok(0);
    }
    store::never_classified(view, documents)
}

/// 一份资料现在的人工类别。
pub(crate) fn human_category(
    view: &Query<'_>,
    document: &str,
) -> Result<Option<KeptCategory>, SqlError> {
    Ok(human_categories(view, &[document])?
        .remove(document)
        .map(|(kept, _)| kept))
}

#[derive(Default)]
pub(crate) struct Changes {
    pub(crate) category: bool,
    pub(crate) sensitivity: bool,
    pub(crate) added: bool,
    pub(crate) removed: bool,
    pub(crate) tags: std::collections::BTreeSet<String>,
}

pub(crate) fn apply(
    tx: &mut Tx<'_>,
    doc: &str,
    params: &DocClassifyParams,
    basis: &str,
) -> Result<Changes, SqlError> {
    let sensitivity = params
        .sensitivity
        .map(|value| crate::infra::db::enum_text(&value).unwrap_or_default());
    let mut result = Changes::default();
    if params.category.is_some() || params.clear_category {
        result.category =
            store::set(tx, doc, "category", params.category.as_deref(), basis)?.is_some();
    }
    if sensitivity.is_some() || params.clear_sensitivity {
        result.sensitivity =
            store::set(tx, doc, "sensitivity", sensitivity.as_deref(), basis)?.is_some();
    }
    for tag in &params.tag {
        if store::set(tx, doc, &format!("tag:{tag}"), Some(tag), basis)?.is_some() {
            result.added = true;
            result.tags.insert(tag.clone());
        }
    }
    for tag in &params.untag {
        if store::set(tx, doc, &format!("tag:{tag}"), None, basis)?.is_some() {
            result.removed = true;
            result.tags.insert(tag.clone());
        }
    }
    Ok(result)
}

/// 取分类规则引用的事实。计数只用类型与标签，不读取原值。
pub(crate) fn refresh_rules(
    tx: &mut Tx<'_>,
    doc: &str,
    format: FormatGroup,
    entities: &[(EntityType, u64)],
    tags: &[(String, String)],
) -> Result<(), SqlError> {
    let secrets: u64 = entities
        .iter()
        .filter(|(kind, _)| kind.is_secret())
        .map(|(_, n)| n)
        .sum();
    let assets: u64 = entities
        .iter()
        .filter(|(kind, _)| matches!(kind, EntityType::Ip | EntityType::Host))
        .map(|(_, n)| n)
        .sum();
    let total: u64 = entities.iter().map(|(_, n)| n).sum();
    let category = if tags
        .iter()
        .any(|(tag, _)| matches!(tag.as_str(), "含口令" | "含私钥" | "credentials"))
    {
        Some(("credentials", "class-rules-v1/credential_tag"))
    } else if tags
        .iter()
        .any(|(tag, _)| matches!(tag.as_str(), "webshell" | "malicious_script"))
    {
        Some(("config_code", "class-rules-v1/code_tag"))
    } else {
        match format {
            FormatGroup::Config | FormatGroup::Code => {
                Some(("config_code", "class-rules-v1/code_format"))
            }
            FormatGroup::Log => Some(("logs_records", "class-rules-v1/log_format")),
            FormatGroup::KeyCert => Some(("credentials", "class-rules-v1/key_format")),
            FormatGroup::Note => Some(("interviews_notes", "class-rules-v1/note")),
            FormatGroup::Spreadsheet if secrets >= 2 => {
                Some(("credentials", "class-rules-v1/secret_table"))
            }
            FormatGroup::Spreadsheet if assets > total / 2 => {
                Some(("network_assets", "class-rules-v1/asset_table"))
            }
            _ => None,
        }
    };
    store::rule(
        tx,
        doc,
        category,
        (secrets > 0).then_some(("important", "class-rules-v1/contains_secret")),
    )
}

pub(crate) struct Values {
    pub(crate) category: Option<Classified<String>>,
    pub(crate) sensitivity: Option<Classified<String>>,
    pub(crate) tags: Vec<Classified<String>>,
}

pub(crate) fn values(
    view: &Query<'_>,
    doc: &str,
    tags: Vec<(String, String)>,
) -> Result<Values, SqlError> {
    let mut result = Values {
        category: None,
        sensitivity: None,
        tags: Vec::new(),
    };
    let classified = |value, source, basis| Classified {
        value,
        source,
        basis,
    };
    if available(view)? {
        for (slot, value, basis) in store::human(view, doc)? {
            let item = classified(value, ClassSource::Human, basis);
            match slot.as_str() {
                "category" => result.category = Some(item),
                "sensitivity" => result.sensitivity = Some(item),
                _ => result.tags.push(item),
            }
        }
        if let Some((category, category_basis, sensitivity, sensitivity_basis)) =
            store::read_rule(view, doc)?
        {
            if result.category.is_none() {
                result.category = category
                    .zip(category_basis)
                    .map(|(value, basis)| classified(value, ClassSource::Rule, basis));
            }
            if result.sensitivity.is_none() {
                result.sensitivity = sensitivity
                    .zip(sensitivity_basis)
                    .map(|(value, basis)| classified(value, ClassSource::Rule, basis));
            }
        }
    }
    let mut seen: std::collections::BTreeSet<_> =
        result.tags.iter().map(|tag| tag.value.clone()).collect();
    result
        .tags
        .extend(tags.into_iter().filter_map(|(value, basis)| {
            seen.insert(value.clone())
                .then(|| classified(value, ClassSource::Rule, basis))
        }));
    result.tags.sort_by(|a, b| a.value.cmp(&b.value));
    Ok(result)
}

pub(crate) fn fill(view: &Query<'_>, summary: &mut DocumentSummary) -> Result<(), SqlError> {
    let doc = &summary.document_id;
    let values = values(
        view,
        doc,
        crate::modules::extract::navigation_tags(view, doc)?,
    )?;
    summary.category = values.category;
    summary.sensitivity = values.sensitivity.and_then(|item| {
        Some(Classified {
            value: crate::infra::db::parse_enum(&item.value)?,
            source: item.source,
            basis: item.basis,
        })
    });
    summary.tags = values.tags;
    Ok(())
}

pub(crate) fn audit(
    category: Option<&str>,
    sensitivity: Option<&str>,
    changes: &Changes,
    ids: &HmacIds,
) -> Result<crate::infra::db::AuditDetail, SqlError> {
    let mut detail = crate::infra::db::AuditDetail::new()
        .flag("category_changed", changes.category)
        .flag("sensitivity_changed", changes.sensitivity)
        .flag("tags_added", changes.added)
        .flag("tags_removed", changes.removed);
    if let Some(category) = category {
        detail = detail.id("new_category", category);
    }
    if let Some(sensitivity) = sensitivity {
        detail = detail.id("new_sensitivity", sensitivity);
    }
    audit_tags(detail, ids, &changes.tags)
}

/// 标签 ID 在项目内按标签文字确定，不暴露原文，也不随资料份数增长。
pub(crate) fn audit_tags<'a>(
    detail: crate::infra::db::AuditDetail,
    ids: &HmacIds,
    tags: impl IntoIterator<Item = &'a String>,
) -> Result<crate::infra::db::AuditDetail, SqlError> {
    let ids = tags
        .into_iter()
        .map(|tag| {
            ids.labelled("class_tag", &[tag.as_bytes()])
                .map(|id| crate::infra::db::hex_lower(&id))
                .map_err(|_| SqlError::id_unavailable())
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(if ids.is_empty() {
        detail
    } else {
        detail.ids("tag_ids", ids)
    })
}
