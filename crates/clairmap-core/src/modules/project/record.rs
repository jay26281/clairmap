//! 项目属性的数据类型、新建输入的校验与修改的规划（PRJ-002、PRJ-005）。
//!
//! 全部是纯函数，不碰数据库：校验与规划的结果交给 [`manage`](super::manage) 去写。
//! `Debug` 手写，只输出 ID 与状态：公司名称、项目名称是客户信息，不应经 `{:?}` 进入日志与 panic 信息（LOG-004）。

use std::fmt;

use super::ProjectState;
use super::error::ProjectError;
use super::names::{self, LIST_MAX_ITEMS};

/// 项目属性（展示形式）。默认项目的各项都可以为空；正式项目的公司全称、公司简称、项目名称必有值。
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct Attrs {
    pub(crate) company_name: Option<String>,
    pub(crate) short_name: Option<String>,
    pub(crate) english_name: Option<String>,
    pub(crate) project_name: Option<String>,
    pub(crate) uscc: Option<String>,
    pub(crate) project_type: Option<String>,
    pub(crate) period_start: Option<String>,
    pub(crate) period_end: Option<String>,
    pub(crate) authorization: Option<String>,
    pub(crate) remark: Option<String>,
}

impl fmt::Debug for Attrs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Attrs(<redacted>)")
    }
}

impl Attrs {
    /// 公司全称的比较键。
    pub(crate) fn company_norm(&self) -> Option<String> {
        self.company_name.as_deref().map(names::normalize)
    }

    /// 项目名称的比较键。
    pub(crate) fn project_norm(&self) -> Option<String> {
        self.project_name.as_deref().map(names::normalize)
    }
}

/// 注册表里一个项目的完整记录（含别名与标签）。
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ProjectRecord {
    pub(crate) id: String,
    pub(crate) state: ProjectState,
    pub(crate) is_default: bool,
    pub(crate) attrs: Attrs,
    /// 别名（展示形式），按字典序。
    pub(crate) aliases: Vec<String>,
    /// 标签，按字典序。
    pub(crate) tags: Vec<String>,
    /// 创建时的 HLC（打包值）。
    pub(crate) created_hlc: i64,
    /// 最后修改时的 HLC；从未修改过为 `None`。
    pub(crate) updated_hlc: Option<i64>,
}

impl fmt::Debug for ProjectRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProjectRecord")
            .field("id", &self.id)
            .field("state", &self.state)
            .field("is_default", &self.is_default)
            .finish_non_exhaustive()
    }
}

/// 新建项目的原始输入（用户输入的文本，尚未校验）。
#[derive(Clone, Default)]
pub(crate) struct NewProject {
    pub(crate) company_name: String,
    pub(crate) short_name: String,
    pub(crate) project_name: Option<String>,
    pub(crate) english_name: Option<String>,
    pub(crate) aliases: Vec<String>,
    pub(crate) uscc: Option<String>,
    pub(crate) project_type: Option<String>,
    pub(crate) period_start: Option<String>,
    pub(crate) period_end: Option<String>,
    pub(crate) authorization: Option<String>,
    pub(crate) tags: Vec<String>,
    pub(crate) remark: Option<String>,
}

/// 校验后的新项目：属性、别名（展示形式与比较键）与标签。
#[derive(Clone)]
pub(crate) struct ValidNew {
    pub(crate) attrs: Attrs,
    pub(crate) aliases: Vec<(String, String)>,
    pub(crate) tags: Vec<String>,
}

/// 可选字段的输入：整理后为空视为没有给。
fn optional(
    text: Option<&String>,
    check: impl FnOnce(&str) -> Result<String, ProjectError>,
) -> Result<Option<String>, ProjectError> {
    match text {
        Some(text) if !names::tidy(text).is_empty() => check(text).map(Some),
        _ => Ok(None),
    }
}

/// 别名列表：按比较键去重，保留先出现的。
fn alias_list(items: &[String]) -> Result<Vec<(String, String)>, ProjectError> {
    let mut out: Vec<(String, String)> = Vec::new();
    for item in items {
        let (shown, key) = names::alias(item)?;
        if !out.iter().any(|(_, existing)| *existing == key) {
            out.push((shown, key));
        }
    }
    Ok(out)
}

/// 标签列表：按展示形式去重。
fn tag_list(items: &[String]) -> Result<Vec<String>, ProjectError> {
    let mut out: Vec<String> = Vec::new();
    for item in items {
        let tag = names::tag(item)?;
        if !out.contains(&tag) {
            out.push(tag);
        }
    }
    Ok(out)
}

impl NewProject {
    /// 校验并规范化（PRJ-002）：公司全称与公司简称必填；项目名称缺省与公司简称相同；
    /// 信用代码做校验位校验；日期、别名、标签逐项校验。错误只含字段名，不回显值。
    pub(crate) fn validate(&self) -> Result<ValidNew, ProjectError> {
        let company_name = names::name("company_name", &self.company_name)?;
        let short_name = names::name("short_name", &self.short_name)?;
        let project_name = match optional(self.project_name.as_ref(), |t| {
            names::name("project_name", t)
        })? {
            Some(name) => name,
            None => short_name.clone(),
        };
        let attrs = Attrs {
            company_name: Some(company_name),
            short_name: Some(short_name),
            english_name: optional(self.english_name.as_ref(), |t| {
                names::name("english_name", t)
            })?,
            project_name: Some(project_name),
            uscc: optional(self.uscc.as_ref(), names::uscc)?,
            project_type: optional(self.project_type.as_ref(), |t| {
                names::short_text("project_type", t)
            })?,
            period_start: optional(self.period_start.as_ref(), |t| {
                names::date("period_start", t)
            })?,
            period_end: optional(self.period_end.as_ref(), |t| names::date("period_end", t))?,
            authorization: optional(self.authorization.as_ref(), |t| {
                names::short_text("authorization", t)
            })?,
            remark: optional(self.remark.as_ref(), names::remark)?,
        };
        names::check_period(attrs.period_start.as_deref(), attrs.period_end.as_deref())?;
        let aliases = alias_list(&self.aliases)?;
        let tags = tag_list(&self.tags)?;
        if aliases.len() > LIST_MAX_ITEMS {
            return Err(ProjectError::Invalid {
                field: "alias",
                reason: "个数太多",
            });
        }
        if tags.len() > LIST_MAX_ITEMS {
            return Err(ProjectError::Invalid {
                field: "tag",
                reason: "个数太多",
            });
        }
        Ok(ValidNew {
            attrs,
            aliases,
            tags,
        })
    }
}

/// 对一个项目的修改请求（尚未校验）。可选属性给空文本表示清除；没有给出的保持不变。
#[derive(Clone, Default)]
pub(crate) struct ProjectPatch {
    pub(crate) company_name: Option<String>,
    pub(crate) short_name: Option<String>,
    pub(crate) project_name: Option<String>,
    pub(crate) english_name: Option<String>,
    pub(crate) uscc: Option<String>,
    pub(crate) project_type: Option<String>,
    pub(crate) period_start: Option<String>,
    pub(crate) period_end: Option<String>,
    pub(crate) authorization: Option<String>,
    pub(crate) remark: Option<String>,
    pub(crate) alias_add: Vec<String>,
    pub(crate) alias_remove: Vec<String>,
    pub(crate) tag_add: Vec<String>,
    pub(crate) tag_remove: Vec<String>,
}

impl ProjectPatch {
    /// 没有给出任何要修改的内容。
    pub(crate) fn is_empty(&self) -> bool {
        [
            &self.company_name,
            &self.short_name,
            &self.project_name,
            &self.english_name,
            &self.uscc,
            &self.project_type,
            &self.period_start,
            &self.period_end,
            &self.authorization,
            &self.remark,
        ]
        .iter()
        .all(|field| field.is_none())
            && self.alias_add.is_empty()
            && self.alias_remove.is_empty()
            && self.tag_add.is_empty()
            && self.tag_remove.is_empty()
    }
}

/// 规划好的修改：新的属性、是否转正、哪些属性变了、别名与标签要增删哪些。
#[derive(Clone)]
pub(crate) struct Planned {
    pub(crate) attrs: Attrs,
    pub(crate) is_default: bool,
    /// 默认项目转为正式项目。
    pub(crate) promoted: bool,
    /// 发生变化的属性名（见 `ProjectSetResult::changed`）；空表示没有变化。
    pub(crate) changed: Vec<&'static str>,
    /// 要新增的别名（展示形式与比较键）。
    pub(crate) alias_add: Vec<(String, String)>,
    /// 要删除的别名的比较键。
    pub(crate) alias_remove: Vec<String>,
    pub(crate) tag_add: Vec<String>,
    pub(crate) tag_remove: Vec<String>,
}

impl Planned {
    /// 修改涉及公司全称、公司简称或项目名称（审计里记 `project_rename`）。
    pub(crate) fn renames(&self) -> bool {
        self.changed
            .iter()
            .any(|name| matches!(*name, "company_name" | "short_name" | "project_name"))
    }
}

/// 应用一个可选文本字段的修改：没给出保持不变，给空文本清除，否则校验后替换。
fn patched(
    old: &Option<String>,
    patch: Option<&String>,
    check: impl FnOnce(&str) -> Result<String, ProjectError>,
) -> Result<Option<String>, ProjectError> {
    match patch {
        None => Ok(old.clone()),
        Some(text) if names::tidy(text).is_empty() => Ok(None),
        Some(text) => check(text).map(Some),
    }
}

/// 正式项目的必填字段不能被清空。
fn require(field: &'static str, value: &Option<String>) -> Result<(), ProjectError> {
    if value.is_some() {
        Ok(())
    } else {
        Err(ProjectError::Invalid {
            field,
            reason: "正式项目不能清空",
        })
    }
}

fn differs(old: &Option<String>, new: &Option<String>) -> bool {
    old != new
}

impl ProjectRecord {
    /// 规划一次修改（PRJ-005）：校验输入、套用到当前属性上、判断是否转正、列出变化。
    ///
    /// - 没有给出任何内容：[`ProjectError::NothingToChange`]；
    /// - 默认项目补全公司全称与公司简称后转为正式项目（PRJ-001），项目名称缺省取公司简称；
    /// - 正式项目的公司全称、公司简称、项目名称不能清空；
    /// - 起止日期要有先后。
    pub(crate) fn plan(&self, patch: &ProjectPatch) -> Result<Planned, ProjectError> {
        if patch.is_empty() {
            return Err(ProjectError::NothingToChange);
        }
        let old = &self.attrs;
        let mut attrs = Attrs {
            company_name: patched(&old.company_name, patch.company_name.as_ref(), |t| {
                names::name("company_name", t)
            })?,
            short_name: patched(&old.short_name, patch.short_name.as_ref(), |t| {
                names::name("short_name", t)
            })?,
            english_name: patched(&old.english_name, patch.english_name.as_ref(), |t| {
                names::name("english_name", t)
            })?,
            project_name: patched(&old.project_name, patch.project_name.as_ref(), |t| {
                names::name("project_name", t)
            })?,
            uscc: patched(&old.uscc, patch.uscc.as_ref(), names::uscc)?,
            project_type: patched(&old.project_type, patch.project_type.as_ref(), |t| {
                names::short_text("project_type", t)
            })?,
            period_start: patched(&old.period_start, patch.period_start.as_ref(), |t| {
                names::date("period_start", t)
            })?,
            period_end: patched(&old.period_end, patch.period_end.as_ref(), |t| {
                names::date("period_end", t)
            })?,
            authorization: patched(&old.authorization, patch.authorization.as_ref(), |t| {
                names::short_text("authorization", t)
            })?,
            remark: patched(&old.remark, patch.remark.as_ref(), names::remark)?,
        };
        names::check_period(attrs.period_start.as_deref(), attrs.period_end.as_deref())?;

        // 默认项目补全公司全称与公司简称后转正；项目名称缺省取公司简称。
        let promoted =
            self.is_default && attrs.company_name.is_some() && attrs.short_name.is_some();
        if promoted && attrs.project_name.is_none() {
            attrs.project_name.clone_from(&attrs.short_name);
        }
        let is_default = self.is_default && !promoted;
        if !is_default {
            require("company_name", &attrs.company_name)?;
            require("short_name", &attrs.short_name)?;
            require("project_name", &attrs.project_name)?;
        }

        let mut changed: Vec<&'static str> = Vec::new();
        for (name, before, after) in [
            ("company_name", &old.company_name, &attrs.company_name),
            ("short_name", &old.short_name, &attrs.short_name),
            ("project_name", &old.project_name, &attrs.project_name),
            ("english_name", &old.english_name, &attrs.english_name),
            ("uscc", &old.uscc, &attrs.uscc),
            ("project_type", &old.project_type, &attrs.project_type),
            ("period_start", &old.period_start, &attrs.period_start),
            ("period_end", &old.period_end, &attrs.period_end),
            ("authorization", &old.authorization, &attrs.authorization),
            ("remark", &old.remark, &attrs.remark),
        ] {
            if differs(before, after) {
                changed.push(name);
            }
        }

        // 别名：删除只对已有的生效；新增只加没有的；同一个键不能既加又删。
        let existing_keys: Vec<String> = self.aliases.iter().map(|a| names::normalize(a)).collect();
        let wanted_add = alias_list(&patch.alias_add)?;
        let mut alias_remove: Vec<String> = Vec::new();
        for text in &patch.alias_remove {
            let (_, key) = names::alias(text)?;
            if wanted_add.iter().any(|(_, add)| *add == key) {
                return Err(ProjectError::Invalid {
                    field: "alias_remove",
                    reason: "与 alias_add 冲突",
                });
            }
            if existing_keys.contains(&key) && !alias_remove.contains(&key) {
                alias_remove.push(key);
            }
        }
        let alias_add: Vec<(String, String)> = wanted_add
            .into_iter()
            .filter(|(_, key)| !existing_keys.contains(key))
            .collect();
        if existing_keys.len() - alias_remove.len() + alias_add.len() > LIST_MAX_ITEMS {
            return Err(ProjectError::Invalid {
                field: "alias_add",
                reason: "别名个数太多",
            });
        }
        if !alias_add.is_empty() || !alias_remove.is_empty() {
            changed.push("aliases");
        }

        let wanted_tags = tag_list(&patch.tag_add)?;
        let mut tag_remove: Vec<String> = Vec::new();
        for text in &patch.tag_remove {
            let tag = names::tag(text)?;
            if wanted_tags.contains(&tag) {
                return Err(ProjectError::Invalid {
                    field: "tag_remove",
                    reason: "与 tag_add 冲突",
                });
            }
            if self.tags.contains(&tag) && !tag_remove.contains(&tag) {
                tag_remove.push(tag);
            }
        }
        let tag_add: Vec<String> = wanted_tags
            .into_iter()
            .filter(|tag| !self.tags.contains(tag))
            .collect();
        if self.tags.len() - tag_remove.len() + tag_add.len() > LIST_MAX_ITEMS {
            return Err(ProjectError::Invalid {
                field: "tag_add",
                reason: "标签个数太多",
            });
        }
        if !tag_add.is_empty() || !tag_remove.is_empty() {
            changed.push("tags");
        }

        Ok(Planned {
            attrs,
            is_default,
            promoted,
            changed,
            alias_add,
            alias_remove,
            tag_add,
            tag_remove,
        })
    }
}
