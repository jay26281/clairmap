//! 表类别登记与结构检查（ADR-0027 第 1、7、8 条）。
//!
//! 每个模块在自己的 [`ModuleMigrations`](super::ModuleMigrations) 里声明它的表及类别。[`lint_schema`] 对照真实的库结构检查：
//!
//! - 库里的每张表都已登记，登记的表都存在；表名以模块键加下划线开头；
//! - 普通表是 STRICT 表；
//! - S、D、R 类表带齐 `created_by`、`created_hlc`、`updated_by`、`updated_hlc`、`deleted` 五列；
//! - 索引与触发器的名称带所属模块的前缀；
//! - 没有 `AUTOINCREMENT`；
//! - 单列整数主键只有白名单两处：`aud_event.seq` 与 `sch_block_map.rid`；
//! - 只有 L 类表可以有外键，且只能指向本模块的表。
//!
//! 每个模块的测试都应该对自己的库调用它；`cargo xtask arch` 负责源码层面的检查。

// 结构检查按设计只在测试里调用（storage.md 第 6 节），生产代码只声明表与类别：`lint_schema` 及其读取的登记字段、
// 保留的类别（`D`、`O`、`X` 由后续切片的表使用）在非测试构建里没有调用方。
#![cfg_attr(not(test), allow(dead_code))]

use std::collections::{BTreeMap, BTreeSet};

use super::error::SqlError;
use super::migrate::ModuleMigrations;
use super::sql::{Param, Query};
use super::tx::Tx;

/// 表的类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TableClass {
    /// 可同步事实：带五列元数据，同步。
    S,
    /// 派生结论：带五列元数据，不同步。
    #[allow(dead_code)] // 保留的类别：切片 3 起的抽取结论表使用
    D,
    /// 本机注册：带五列元数据，销毁时物理删除。
    R,
    /// 操作日志：只追加，自带等价字段。
    #[allow(dead_code)] // 保留的类别：用户操作日志（LOG-005，后续切片）的表使用
    O,
    /// 审计链。
    A,
    /// 本机状态：不同步，不随项目导出；可以有同模块内的外键。
    L,
    /// 基础设施。
    I,
    /// 派生索引（全文索引等）。
    #[allow(dead_code)] // 保留的类别：全文索引（检索切片）的表使用
    X,
}

impl TableClass {
    /// 是否必须带五列同步元数据。
    pub(crate) fn needs_meta_columns(self) -> bool {
        matches!(self, Self::S | Self::D | Self::R)
    }
}

/// 表的迁移初始化：在指定步骤的 DDL 之后、迁移审计之前执行。
pub(super) type TableInitializer = (u32, fn(&mut Tx<'_>) -> Result<(), SqlError>);

/// 一张已登记的表。
#[derive(Debug, Clone, Copy)]
pub(crate) struct TableSpec {
    pub(crate) name: &'static str,
    pub(crate) class: TableClass,
    /// 虚拟表（如 FTS5）：其影子表（名称以 `<name>_` 开头）一并视为已登记。
    pub(crate) virtual_table: bool,
    pub(super) initializer: Option<TableInitializer>,
}

impl TableSpec {
    /// 普通表。
    pub(crate) const fn table(name: &'static str, class: TableClass) -> Self {
        Self {
            name,
            class,
            virtual_table: false,
            initializer: None,
        }
    }

    /// 随表一同冻结的数据初始化；只允许通过模块接口读取别的模块的事实。
    pub(crate) const fn initialize_at(
        mut self,
        version: u32,
        initialize: fn(&mut Tx<'_>) -> Result<(), SqlError>,
    ) -> Self {
        self.initializer = Some((version, initialize));
        self
    }

    /// 虚拟表。
    #[allow(dead_code)] // 保留：检索切片的 FTS5 虚拟表使用
    pub(crate) const fn virtual_table(name: &'static str, class: TableClass) -> Self {
        Self {
            name,
            class,
            virtual_table: true,
            initializer: None,
        }
    }
}

/// 五列同步元数据（ADR-0027 第 1 条）。
pub(crate) const META_COLUMNS: [&str; 5] = [
    "created_by",
    "created_hlc",
    "updated_by",
    "updated_hlc",
    "deleted",
];

/// 允许用单列整数主键的两处（ADR-0027 第 5 条）。
const INTEGER_PK_ALLOWED: [(&str, &str); 2] = [("aud_event", "seq"), ("sch_block_map", "rid")];

/// 检查库结构，返回发现的问题（空表示全部符合）。`modules` 应含库里所有模块，`sys` 由本函数补上。
pub(crate) fn lint_schema(
    view: &Query<'_>,
    modules: &[&ModuleMigrations],
) -> Result<Vec<String>, SqlError> {
    let mut problems = Vec::new();

    // 登记表：表名 -> (模块键, 规格)
    let mut registered: BTreeMap<&str, (&str, super::registry::TableSpec)> = BTreeMap::new();
    let all = std::iter::once(&super::migrate::SYS).chain(modules.iter().copied());
    for module in all {
        for spec in module.tables {
            if !spec.name.starts_with(&format!("{}_", module.module)) {
                problems.push(format!(
                    "表 {} 的名称没有以模块键 {}_ 开头",
                    spec.name, module.module
                ));
            }
            if registered
                .insert(spec.name, (module.module, *spec))
                .is_some()
            {
                problems.push(format!("表 {} 被重复登记", spec.name));
            }
        }
    }

    // 库里的表
    struct Found {
        kind: String,
        strict: bool,
    }
    let mut found: BTreeMap<String, Found> = BTreeMap::new();
    view.for_each("PRAGMA table_list", &[], |row| {
        // 列：schema, name, type, ncol, wr, strict
        if row.get_text(0)? == "main" {
            let name = row.get_text(1)?;
            let kind = row.get_text(2)?;
            let strict = row.get_i64(5)? == 1;
            found.insert(name, Found { kind, strict });
        }
        Ok(true)
    })?;

    let virtual_prefixes: Vec<String> = registered
        .values()
        .filter(|(_, spec)| spec.virtual_table)
        .map(|(_, spec)| format!("{}_", spec.name))
        .collect();

    for (name, info) in &found {
        if name.starts_with("sqlite_") {
            continue;
        }
        if virtual_prefixes
            .iter()
            .any(|prefix| name.starts_with(prefix))
        {
            continue; // 虚拟表的影子表
        }
        let Some((module, spec)) = registered.get(name.as_str()).copied() else {
            problems.push(format!("表 {name} 没有登记模块与类别"));
            continue;
        };
        if info.kind == "table" && !info.strict {
            problems.push(format!("表 {name} 不是 STRICT 表"));
        }
        let _ = module;
        if info.kind != "table" {
            continue;
        }

        let columns = view.query_all(&format!("PRAGMA table_info({name})"), &[], |row| {
            Ok((row.get_text(1)?, row.get_text(2)?, row.get_i64(5)?))
        })?;
        let names: BTreeSet<&str> = columns
            .iter()
            .map(|(column, _, _)| column.as_str())
            .collect();
        if spec.class.needs_meta_columns() {
            for required in META_COLUMNS {
                if !names.contains(required) {
                    problems.push(format!(
                        "{} 类表 {name} 缺少元数据列 {required}",
                        class_letter(spec.class)
                    ));
                }
            }
        }
        let primary_keys: Vec<&(String, String, i64)> =
            columns.iter().filter(|(_, _, pk)| *pk > 0).collect();
        if let [(column, declared, _)] = primary_keys.as_slice()
            && declared.eq_ignore_ascii_case("INTEGER")
            && !INTEGER_PK_ALLOWED.contains(&(name.as_str(), column.as_str()))
        {
            problems.push(format!("表 {name} 的整数主键 {column} 不在白名单内"));
        }

        // 外键
        let foreign = view.query_all(&format!("PRAGMA foreign_key_list({name})"), &[], |row| {
            row.get_text(2)
        })?;
        for target in foreign {
            if spec.class != TableClass::L {
                problems.push(format!(
                    "{} 类表 {name} 不得有外键",
                    class_letter(spec.class)
                ));
            } else if !target.starts_with(&format!("{module}_")) {
                problems.push(format!("表 {name} 的外键指向了其他模块的表 {target}"));
            }
        }
    }

    for name in registered.keys() {
        if !found.contains_key(*name) {
            problems.push(format!("已登记的表 {name} 在库里不存在"));
        }
    }

    // 索引与触发器
    let owners: BTreeMap<&str, &str> = registered
        .iter()
        .map(|(table, (module, _))| (*table, *module))
        .collect();
    let objects = view.query_all(
        "SELECT type, name, tbl_name, sql FROM sqlite_master WHERE sql IS NOT NULL",
        &[] as &[Param<'_>],
        |row| {
            Ok((
                row.get_text(0)?,
                row.get_text(1)?,
                row.get_text(2)?,
                row.get_text(3)?,
            ))
        },
    )?;
    for (kind, name, table, sql) in objects {
        if sql.to_ascii_uppercase().contains("AUTOINCREMENT") {
            problems.push(format!("{name} 使用了 AUTOINCREMENT"));
        }
        if (kind == "index" || kind == "trigger")
            && let Some(module) = owners.get(table.as_str())
            && !name.starts_with(&format!("{module}_"))
        {
            problems.push(format!("{kind} {name} 没有以模块键 {module}_ 开头"));
        }
    }

    Ok(problems)
}

fn class_letter(class: TableClass) -> &'static str {
    match class {
        TableClass::S => "S",
        TableClass::D => "D",
        TableClass::R => "R",
        TableClass::O => "O",
        TableClass::A => "A",
        TableClass::L => "L",
        TableClass::I => "I",
        TableClass::X => "X",
    }
}
