//! 编译期语句授权：SQLite 授权回调（ADR-0028 第 1、8 条，storage.md 第 5.2 节）。
//!
//! SQL 守卫（`sql.rs` 的 [`check_statement`](super::sql::check_statement)）只看语句文本，词法上总能被绕过
//! （前导分号、多语句、注释）。授权回调由 SQLite 自己在编译每条语句时调用，看到的是解析后的动作
//! （`BEGIN`、`ATTACH`、`PRAGMA`、`CREATE TRIGGER` ……），与文本怎么写无关；被拒绝的语句编译失败，
//! 包括 `PRAGMA` 在内都不会产生任何效果。文本守卫保留为第二层。
//!
//! # 规则
//!
//! 连接有两种角色，没有特权范围时按角色的规则授权：
//!
//! - 写连接（[`Policy::Write`]）：业务语句只允许查询与 `INSERT` / `UPDATE` / `DELETE`；
//!   事务控制、保存点、`ATTACH` / `DETACH`、`PRAGMA`、全部 DDL、虚拟表一律拒绝；`sqlite_` 开头的系统表不得写入。
//! - 读连接（[`Policy::Read`]）：只允许查询与白名单内的只读 `PRAGMA`（`table_info` 等，不带赋值）；写入一律拒绝。
//!
//! 数据库层自己需要的语句（事务控制、打开序列与检查点的 `PRAGMA`、迁移脚本的 DDL）在特权范围里编译：
//! [`internal`] 放行全部，[`migration`] 只额外放行 DDL（含 FTS5 虚拟表，不含其他虚拟表与临时对象）与建表时对
//! `sqlite_master` 的写入、只读的检查类 `PRAGMA`。范围是线程局部的，覆盖内部语句或迁移脚本的编译与执行
//! （包括 `sqlite3_step` 触发的自动重编译），不包住业务闭包；构造函数只对 `infra::db` 可见，业务模块无法进入特权范围。
//!
//! 授权回调只看到动作与对象名（表名、列名、PRAGMA 名与参数），看不到行内容与绑定的参数值，
//! 也不记录任何东西，不违反“不注册会回调 SQL 内容的钩子”的约定（SEC-006）。

use std::cell::Cell;

use rusqlite::Connection;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};

/// 没有特权范围时连接适用的规则。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Policy {
    /// 写连接：业务语句。
    Write,
    /// 读连接：只读查询。
    Read,
}

/// 特权范围。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    /// 数据库层自己的语句：全部放行。
    Internal,
    /// 迁移脚本：在业务语句的基础上放行 DDL。
    Migration,
}

thread_local! {
    static SCOPE: Cell<Option<Scope>> = const { Cell::new(None) };
}

/// 离开范围（含 panic 展开）时恢复进入前的范围。
struct Restore(Option<Scope>);

impl Drop for Restore {
    fn drop(&mut self) {
        SCOPE.with(|cell| cell.set(self.0));
    }
}

fn within<R>(scope: Scope, f: impl FnOnce() -> R) -> R {
    let _restore = Restore(SCOPE.with(|cell| cell.replace(Some(scope))));
    f()
}

/// 在数据库层的特权范围里编译并执行语句：打开序列与检查点的 `PRAGMA`、`BEGIN` / `COMMIT` / `ROLLBACK`。
/// 只能包住数据库层自己写死的语句，不得包住业务闭包。
pub(super) fn internal<R>(f: impl FnOnce() -> R) -> R {
    within(Scope::Internal, f)
}

/// 在迁移范围里编译并执行迁移脚本：放行 DDL（虚拟表仅限 FTS5），仍然拒绝事务控制、`ATTACH` 与设置类 `PRAGMA`。
pub(super) fn migration<R>(f: impl FnOnce() -> R) -> R {
    within(Scope::Migration, f)
}

#[cfg(test)]
thread_local! {
    static COMPILED: Cell<u64> = const { Cell::new(0) };
    static COMPILED_TRANSACTIONS: Cell<u64> = const { Cell::new(0) };
}

/// 本线程到现在编译过多少个查询（子查询各算一个），换了绑定值而重新编译的也算。
#[cfg(test)]
pub(crate) fn compiled_queries() -> u64 {
    COMPILED.get()
}

/// 编译过的事务控制语句数，用来核对普通开库是否额外建立快照。
#[cfg(test)]
pub(super) fn compiled_transactions() -> u64 {
    COMPILED_TRANSACTIONS.get()
}

/// 给连接装上授权回调。打开序列走完之后调用：此后连接上的每条语句都要经过 [`decide`]。
pub(super) fn install(conn: &mut Connection, policy: Policy) -> rusqlite::Result<()> {
    conn.authorizer(Some(move |ctx: AuthContext<'_>| {
        #[cfg(test)]
        match ctx.action {
            AuthAction::Select => COMPILED.set(COMPILED.get() + 1),
            AuthAction::Transaction { .. } => {
                COMPILED_TRANSACTIONS.set(COMPILED_TRANSACTIONS.get() + 1);
            }
            _ => {}
        }
        decide(policy, SCOPE.with(Cell::get), &ctx.action)
    }))
}

/// 必须拒绝的函数：加载扩展与导出整库。这个构建没有启用扩展加载，这里是第二层。
fn function_denied(name: &str) -> bool {
    ["load_extension", "sqlcipher_export"]
        .iter()
        .any(|denied| name.eq_ignore_ascii_case(denied))
}

/// SQLite 的内部系统表（`sqlite_master`、`sqlite_sequence` ……）不得被语句直接写入。
fn is_system_table(name: &str) -> bool {
    name.get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("sqlite_"))
}

/// 读连接上允许的 `PRAGMA`：只读检查类，或不带值的状态读取。
///
/// 授权回调里 `PRAGMA name = value` 与 `PRAGMA name(value)` 都带 `value`，所以状态类 PRAGMA 要求没有值；
/// 检查类 PRAGMA 的参数是表名，带不带都只是读取。
pub(super) fn read_pragma_allowed(name: &str, value: Option<&str>) -> bool {
    const INSPECTION: &[&str] = &[
        "table_info",
        "table_xinfo",
        "table_list",
        "index_list",
        "index_info",
        "index_xinfo",
        "foreign_key_list",
        "foreign_key_check",
        "integrity_check",
        "quick_check",
        "cipher_integrity_check",
    ];
    const STATE: &[&str] = &[
        "cipher_version",
        "journal_mode",
        "query_only",
        "temp_store",
        "secure_delete",
        "foreign_keys",
        "recursive_triggers",
        "cipher_memory_security",
        "page_count",
        "freelist_count",
        "data_version",
        "schema_version",
        "user_version",
        "application_id",
    ];
    let in_list = |list: &[&str]| list.iter().any(|item| name.eq_ignore_ascii_case(item));
    in_list(INSPECTION) || (value.is_none() && in_list(STATE))
}

fn is_fts5_data_version(name: &str, value: Option<&str>) -> bool {
    value.is_none() && name.eq_ignore_ascii_case("data_version")
}

/// 迁移范围里额外放行的 DDL：不含临时对象，虚拟表只放行 SQLite 自带的 FTS5（全文检索，SCH-001）。
fn is_migration_ddl(action: &AuthAction<'_>) -> bool {
    match action {
        AuthAction::CreateTable { .. }
        | AuthAction::CreateIndex { .. }
        | AuthAction::CreateTrigger { .. }
        | AuthAction::CreateView { .. }
        | AuthAction::DropTable { .. }
        | AuthAction::DropIndex { .. }
        | AuthAction::DropTrigger { .. }
        | AuthAction::DropView { .. }
        | AuthAction::AlterTable { .. }
        | AuthAction::Reindex { .. } => true,
        AuthAction::CreateVtable { module_name, .. }
        | AuthAction::DropVtable { module_name, .. } => module_name.eq_ignore_ascii_case("fts5"),
        _ => false,
    }
}

fn allow_if(condition: bool) -> Authorization {
    if condition {
        Authorization::Allow
    } else {
        Authorization::Deny
    }
}

fn decide(policy: Policy, scope: Option<Scope>, action: &AuthAction<'_>) -> Authorization {
    if scope == Some(Scope::Internal) {
        return Authorization::Allow;
    }
    match action {
        AuthAction::Select | AuthAction::Recursive | AuthAction::Read { .. } => {
            Authorization::Allow
        }
        AuthAction::Function { function_name } => allow_if(!function_denied(function_name)),
        AuthAction::Insert { table_name }
        | AuthAction::Delete { table_name }
        | AuthAction::Update { table_name, .. } => allow_if(
            policy == Policy::Write
                // 建表、建索引、删触发器等 DDL 在编译时对 `sqlite_master` 报告 INSERT / UPDATE / DELETE：
                // 迁移范围里放行（直接写 `sqlite_master` 另有 DEFENSIVE 挡着），业务语句不得写系统表。
                && (!is_system_table(table_name) || scope == Some(Scope::Migration)),
        ),
        AuthAction::Pragma {
            pragma_name,
            pragma_value,
        } => allow_if(
            // 读连接：白名单内的只读 PRAGMA。迁移范围里同样放行白名单：给 STRICT 表（或带 CHECK 的表）
            // `ALTER TABLE … ADD COLUMN` 时 SQLite 内部会对表跑 `quick_check`，那是读取，不改任何设置。
            ((policy == Policy::Read || scope == Some(Scope::Migration))
                && read_pragma_allowed(pragma_name, *pragma_value))
                // FTS5 读写索引时自己会编译 `PRAGMA data_version`（判断库是否被别的连接改过）；它只读一个计数器。
                // 业务 SQL 本身仍然写不出 PRAGMA（文本守卫挡掉以 PRAGMA 开头的语句）
                || is_fts5_data_version(pragma_name, *pragma_value),
        ),
        other => allow_if(
            policy == Policy::Write && scope == Some(Scope::Migration) && is_migration_ddl(other),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(action: AuthAction<'_>) -> Authorization {
        decide(Policy::Write, None, &action)
    }

    fn read(action: AuthAction<'_>) -> Authorization {
        decide(Policy::Read, None, &action)
    }

    #[test]
    fn arc_005_write_policy_allows_dml_and_denies_everything_else() {
        assert_eq!(write(AuthAction::Select), Authorization::Allow);
        assert_eq!(
            write(AuthAction::Insert {
                table_name: "tst_note"
            }),
            Authorization::Allow
        );
        assert_eq!(
            write(AuthAction::Update {
                table_name: "tst_note",
                column_name: "body"
            }),
            Authorization::Allow
        );
        assert_eq!(
            write(AuthAction::Delete {
                table_name: "tst_note"
            }),
            Authorization::Allow
        );
        // FTS5 内部会编译的只读 PRAGMA
        assert_eq!(
            write(AuthAction::Pragma {
                pragma_name: "data_version",
                pragma_value: None
            }),
            Authorization::Allow
        );
        for denied in [
            AuthAction::Transaction {
                operation: rusqlite::hooks::TransactionOperation::Begin,
            },
            AuthAction::Savepoint {
                operation: rusqlite::hooks::TransactionOperation::Begin,
                savepoint_name: "x",
            },
            AuthAction::Attach { filename: "x.db" },
            AuthAction::Detach { database_name: "x" },
            AuthAction::Pragma {
                pragma_name: "writable_schema",
                pragma_value: Some("1"),
            },
            AuthAction::Pragma {
                pragma_name: "table_info",
                pragma_value: Some("tst_note"),
            },
            AuthAction::Pragma {
                pragma_name: "data_version",
                pragma_value: Some("1"),
            },
            AuthAction::CreateTable { table_name: "x" },
            AuthAction::DropTrigger {
                trigger_name: "aud_event_no_update",
                table_name: "aud_event",
            },
            AuthAction::AlterTable {
                database_name: "main",
                table_name: "x",
            },
            AuthAction::CreateVtable {
                table_name: "x",
                module_name: "fts5",
            },
            AuthAction::Reindex { index_name: "x" },
            AuthAction::Analyze { table_name: "x" },
        ] {
            assert_eq!(write(denied), Authorization::Deny, "{denied:?}");
        }
    }

    #[test]
    fn arc_005_system_tables_and_dangerous_functions_are_never_writable_or_callable() {
        for table in ["sqlite_master", "SQLITE_SCHEMA", "sqlite_sequence"] {
            assert_eq!(
                write(AuthAction::Update {
                    table_name: table,
                    column_name: "sql"
                }),
                Authorization::Deny,
                "{table}"
            );
            assert_eq!(
                write(AuthAction::Delete { table_name: table }),
                Authorization::Deny,
                "{table}"
            );
        }
        for function in ["load_extension", "LOAD_EXTENSION", "sqlcipher_export"] {
            assert_eq!(
                write(AuthAction::Function {
                    function_name: function
                }),
                Authorization::Deny,
                "{function}"
            );
        }
        assert_eq!(
            write(AuthAction::Function {
                function_name: "length"
            }),
            Authorization::Allow
        );
    }

    #[test]
    fn arc_005_read_policy_is_read_only_with_a_pragma_whitelist() {
        assert_eq!(read(AuthAction::Select), Authorization::Allow);
        assert_eq!(
            read(AuthAction::Read {
                table_name: "aud_event",
                column_name: "seq"
            }),
            Authorization::Allow
        );
        for denied in [
            AuthAction::Insert { table_name: "a" },
            AuthAction::Delete { table_name: "a" },
            AuthAction::Update {
                table_name: "a",
                column_name: "b",
            },
            AuthAction::CreateTable { table_name: "a" },
        ] {
            assert_eq!(read(denied), Authorization::Deny, "{denied:?}");
        }
        for (name, value, allowed) in [
            ("table_info", Some("tst_note"), true),
            ("TABLE_LIST", None, true),
            ("integrity_check", None, true),
            ("cipher_integrity_check", None, true),
            ("journal_mode", None, true),
            ("query_only", None, true),
            ("temp_store", None, true),
            // 赋值与函数式调用都带值
            ("temp_store", Some("FILE"), false),
            ("temp_store", Some("1"), false),
            ("query_only", Some("OFF"), false),
            ("journal_mode", Some("DELETE"), false),
            ("user_version", Some("5"), false),
            ("foreign_keys", Some("OFF"), false),
            // SQLCipher 的进程级设置与改密钥
            ("cipher_memory_security", Some("OFF"), false),
            ("cipher_log_level", Some("DEBUG"), false),
            ("key", Some("x'00'"), false),
            ("rekey", Some("x'00'"), false),
            ("writable_schema", Some("1"), false),
            ("wal_checkpoint", Some("TRUNCATE"), false),
            ("unknown_pragma", None, false),
        ] {
            assert_eq!(
                read_pragma_allowed(name, value),
                allowed,
                "PRAGMA {name} {value:?}"
            );
            assert_eq!(
                read(AuthAction::Pragma {
                    pragma_name: name,
                    pragma_value: value
                }),
                if allowed {
                    Authorization::Allow
                } else {
                    Authorization::Deny
                },
                "PRAGMA {name} {value:?}"
            );
        }
    }

    #[test]
    fn arc_005_privileged_scopes_widen_only_what_they_name() {
        let begin = AuthAction::Transaction {
            operation: rusqlite::hooks::TransactionOperation::Begin,
        };
        let create = AuthAction::CreateTable {
            table_name: "tst_x",
        };
        let pragma = AuthAction::Pragma {
            pragma_name: "journal_mode",
            pragma_value: Some("wal"),
        };
        // 数据库层自己的语句：全部放行
        for action in [&begin, &create, &pragma] {
            assert_eq!(
                decide(Policy::Write, Some(Scope::Internal), action),
                Authorization::Allow
            );
        }
        // 迁移：只放行 DDL
        assert_eq!(
            decide(Policy::Write, Some(Scope::Migration), &create),
            Authorization::Allow
        );
        assert_eq!(
            decide(Policy::Write, Some(Scope::Migration), &begin),
            Authorization::Deny
        );
        assert_eq!(
            decide(Policy::Write, Some(Scope::Migration), &pragma),
            Authorization::Deny
        );
        assert_eq!(
            decide(
                Policy::Write,
                Some(Scope::Migration),
                &AuthAction::Attach { filename: "x" }
            ),
            Authorization::Deny
        );
        assert_eq!(
            decide(
                Policy::Write,
                Some(Scope::Migration),
                &AuthAction::CreateVtable {
                    table_name: "x",
                    module_name: "m"
                }
            ),
            Authorization::Deny
        );
        // 读连接没有迁移范围
        assert_eq!(
            decide(Policy::Read, Some(Scope::Migration), &create),
            Authorization::Deny
        );
        // 虚拟表：迁移里只放行 FTS5，别的模块（含 fts5 以外的任何扩展）与业务语句都不行
        for (module, allowed) in [
            ("fts5", true),
            ("FTS5", true),
            ("rtree", false),
            ("x", false),
        ] {
            let create_vtable = AuthAction::CreateVtable {
                table_name: "sch_fts",
                module_name: module,
            };
            let drop_vtable = AuthAction::DropVtable {
                table_name: "sch_fts",
                module_name: module,
            };
            for action in [&create_vtable, &drop_vtable] {
                let expected = if allowed {
                    Authorization::Allow
                } else {
                    Authorization::Deny
                };
                assert_eq!(
                    decide(Policy::Write, Some(Scope::Migration), action),
                    expected,
                    "{action:?}"
                );
                assert_eq!(decide(Policy::Write, None, action), Authorization::Deny);
            }
        }
    }

    #[test]
    fn arc_005_migration_scope_allows_what_ddl_needs_internally_and_nothing_more() {
        // 建表、建索引、改表在编译时对 sqlite_master 报告写入；ALTER TABLE 给 STRICT 表加列时内部会跑 quick_check
        for action in [
            AuthAction::Insert {
                table_name: "sqlite_master",
            },
            AuthAction::Update {
                table_name: "sqlite_master",
                column_name: "sql",
            },
            AuthAction::Delete {
                table_name: "sqlite_master",
            },
            AuthAction::Pragma {
                pragma_name: "quick_check",
                pragma_value: Some("tst_note"),
            },
        ] {
            assert_eq!(
                decide(Policy::Write, Some(Scope::Migration), &action),
                Authorization::Allow,
                "{action:?}"
            );
            // 业务语句里同样的动作不放行（quick_check 对写连接的业务语句也是 PRAGMA，拒绝）
            assert_eq!(
                decide(Policy::Write, None, &action),
                Authorization::Deny,
                "{action:?}"
            );
        }
        // 迁移范围里仍然拒绝会改变连接设置的 PRAGMA 与事务控制
        for action in [
            AuthAction::Pragma {
                pragma_name: "writable_schema",
                pragma_value: Some("1"),
            },
            AuthAction::Pragma {
                pragma_name: "temp_store",
                pragma_value: Some("FILE"),
            },
            AuthAction::Pragma {
                pragma_name: "recursive_triggers",
                pragma_value: Some("OFF"),
            },
            AuthAction::Transaction {
                operation: rusqlite::hooks::TransactionOperation::Rollback,
            },
            AuthAction::Attach { filename: "x.db" },
        ] {
            assert_eq!(
                decide(Policy::Write, Some(Scope::Migration), &action),
                Authorization::Deny,
                "{action:?}"
            );
        }
    }

    #[test]
    fn arc_005_scopes_nest_and_are_restored_even_after_a_panic() {
        assert_eq!(SCOPE.with(Cell::get), None);
        internal(|| {
            assert_eq!(SCOPE.with(Cell::get), Some(Scope::Internal));
            migration(|| assert_eq!(SCOPE.with(Cell::get), Some(Scope::Migration)));
            assert_eq!(SCOPE.with(Cell::get), Some(Scope::Internal));
        });
        assert_eq!(SCOPE.with(Cell::get), None);
        let unwound = std::panic::catch_unwind(|| internal(|| panic!("测试：范围内 panic")));
        assert!(unwound.is_err());
        assert_eq!(SCOPE.with(Cell::get), None, "展开时恢复进入前的范围");
    }
}
