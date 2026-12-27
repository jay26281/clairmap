//! 库出错时各命令怎么说：权限、空间、介质与内存的问题写明原因和怎么办，真坏了才说完整性失败，认不出来的是内部错误。
//!
//! 把错误直接喂给每一处转换，不靠改文件权限：在哪个系统上、用哪个账号跑都一样。

use clairmap_contracts::cli::ErrorCode;
use clairmap_contracts::log_cmd::ChainIssue;

use super::*;
use crate::infra::db::failures_for_tests::{DAMAGE, ENVIRONMENT, LOST_LOCK, open, query};
use crate::infra::db::{DbError, SqlError, SqlErrorKind, WriteError};
use crate::infra::vault::VaultError;
use crate::modules::ingest::IngestError;
use crate::modules::llm::config::LlmError;
use crate::modules::note::NoteError;
use crate::modules::parse::{ParseError, PasswordError};
use crate::modules::project::ProjectError;
use crate::modules::search::structured::QueryError;
use crate::modules::{resolve, rsk};
use crate::runtime::RuntimeError;
use crate::runtime::test_support::Env;

type Convert<E> = (&'static str, fn(E) -> CommandError);

/// 打开时与查询途中的失败都会经过的转换。只是转手交给其中一处的（流水线、问答、资料分类与注销都交给检索那一处，词典与规则交给
/// 抽取那一处）不另列。新加的转换要加进来。
const FROM_DATABASE: [Convert<DbError>; 14] = [
    ("检索", search::fixed_error),
    ("检索读全局库", |error| {
        search::registry_error(RuntimeError::Db(error))
    }),
    ("实体、关系与图谱", entity::fixed_error),
    ("实体决定", |error| entity::decision_error(error.into())),
    ("启动", |error| RuntimeError::Db(error).into()),
    ("项目", |error| {
        project::command_error(ProjectError::Db(error))
    }),
    ("导入与资料", |error| {
        ingest::ingest_error(IngestError::Db(error))
    }),
    ("解析", |error| {
        parse::parse_failure(ParseError::Db(error))
    }),
    ("抽取", extract::store_failure),
    ("风险发现", |error| finding::error(error.into())),
    ("笔记", |error| note::note_error(NoteError::Db(error))),
    ("口令本", |error| {
        password::write_error(WriteError::Db(error))
    }),
    ("配置", |error| {
        config::write_failure(WriteError::Db(error))
    }),
    ("模型", |error| LlmError::from(error).into()),
];

/// 只会是查询途中的失败。
const FROM_QUERY: [Convert<SqlError>; 9] = [
    ("按条件检索", |error| {
        search::structured_error(QueryError::Sql(error))
    }),
    ("实体与关系的读取", |error| {
        entity::read_error(resolve::ReadError::Sql(error))
    }),
    ("实体决定", |error| entity::decision_error(error.into())),
    ("项目", |error| {
        project::command_error(ProjectError::Sql(error))
    }),
    ("导入与资料", |error| {
        ingest::ingest_error(IngestError::Sql(error))
    }),
    ("风险发现", |error| {
        finding::error(rsk::Error::from(error))
    }),
    ("笔记", |error| note::note_error(NoteError::Sql(error))),
    ("口令本", |error| {
        password::write_error(WriteError::Op(PasswordError::Sql(error)))
    }),
    ("模型", |error| LlmError::from(error).into()),
];

/// 一种失败经过每一处转换之后的样子。
fn every_answer(code: i32) -> Vec<(String, CommandError)> {
    let mut answers = Vec::new();
    for (name, convert) in FROM_DATABASE {
        answers.push((format!("{name}，打开时"), convert(open(code))));
        answers.push((format!("{name}，查询途中"), convert(query(code).into())));
    }
    for (name, convert) in FROM_QUERY {
        answers.push((format!("{name}，一条查询"), convert(query(code))));
    }
    answers
}

fn said(error: &CommandError) -> String {
    format!(
        "{} {}",
        error.message,
        error.hint.as_deref().unwrap_or_default()
    )
}

// REQ: SEC-005
#[test]
fn sec_005_no_command_calls_a_permission_or_disk_problem_damage() {
    for (code, reason) in ENVIRONMENT {
        for (name, error) in every_answer(code) {
            let said = said(&error);
            assert_eq!(error.code, ErrorCode::Internal, "{name}（{code}）：{said}");
            assert!(!said.contains("完整性"), "{name}（{code}）：{said}");
            // 索引写不下另有说法：待办已保留。
            assert!(
                said.contains(reason) || said.contains("空间不足"),
                "{name}（{code}）没有说清原因：{said}"
            );
            assert!(
                ["检查", "腾出空间"].iter().any(|step| said.contains(step)),
                "{name}（{code}）没有说怎么办：{said}"
            );
        }
        for error in [open(code), query(code).into()] {
            assert_eq!(log::issue_of_db(&error), ChainIssue::CannotOpen, "{code}");
        }
    }
}

// REQ: SEC-005
#[test]
fn sec_005_every_command_still_reports_real_damage() {
    for code in DAMAGE {
        for (name, error) in every_answer(code) {
            let said = said(&error);
            assert_eq!(error.code, ErrorCode::Integrity, "{name}（{code}）：{said}");
            assert!(said.contains("完整性"), "{name}（{code}）：{said}");
        }
        for error in [open(code), query(code).into()] {
            assert_eq!(log::issue_of_db(&error), ChainIssue::Integrity, "{code}");
        }
    }
}

/// 库里的表、行或记录和版本对不上也是坏了；认不出来的失败说内部错误，不猜是哪一种。
#[test]
fn sec_005_mismatched_records_are_damage_and_unknown_failures_are_internal() {
    let commands: [Convert<DbError>; 2] = [
        ("检索", search::fixed_error),
        ("实体、关系与图谱", entity::fixed_error),
    ];
    // 列号会和“没有权限”“内存不足”“只读”“读写出错”“打不开”这些结果码撞上，不能当成那些问题。
    let mismatched = [0, 3, 7, 8, 10, 13, 14].map(SqlError::row_shape);
    const NO_SUCH_TABLE: i32 = 1;
    const INTERRUPTED: i32 = 9;
    const UNKNOWN: i32 = 99;
    for (name, convert) in commands {
        for error in mismatched.iter().cloned().chain([query(NO_SUCH_TABLE)]) {
            let told = convert(error.clone().into());
            assert_eq!(told.code, ErrorCode::Integrity, "{name}：{error:?}");
        }
        for error in [
            query(INTERRUPTED).into(),
            query(UNKNOWN).into(),
            SqlError::misused_for_tests().into(),
            SqlError::id_unavailable().into(),
            DbError::OpNotOpen,
            DbError::CipherUnavailable,
        ] {
            let what = format!("{name}：{error:?}");
            let told = convert(error);
            assert_eq!(told.code, ErrorCode::Internal, "{what}");
            assert!(!said(&told).contains("完整性"), "{what}：{}", said(&told));
        }
    }
}

/// 抢锁抢了几十次都没抢到：打开时与查询途中都说正忙、稍后重试，不说库坏了，也不说内部错误。
#[test]
fn sec_005_losing_the_race_for_a_lock_is_busy_not_damage() {
    assert!(matches!(open(LOST_LOCK), DbError::Busy { .. }));
    assert_eq!(query(LOST_LOCK).kind(), SqlErrorKind::Busy);
    for (name, convert) in [
        ("检索", search::fixed_error as fn(DbError) -> CommandError),
        ("实体、关系与图谱", entity::fixed_error),
    ] {
        for error in [open(LOST_LOCK), query(LOST_LOCK).into()] {
            let told = convert(error);
            assert_eq!(told.code, ErrorCode::Conflict, "{name}：{told:?}");
            assert!(told.message.contains("重试"), "{name}：{told:?}");
        }
    }
}

/// 查询途中要另读的文件（对象、客户端记录）没读成，按原因说：读不了、被占用、盘满、太大都不是“记录对不上”。
#[test]
fn sec_005_an_unreadable_file_is_not_taken_for_a_mismatched_record() {
    let io = |kind| VaultError::Io {
        kind,
        os_code: None,
    };
    for (error, reason) in [
        (io(std::io::ErrorKind::PermissionDenied), "无法打开"),
        (io(std::io::ErrorKind::Other), "磁盘读写出错"),
        (VaultError::StorageFull, "磁盘已满"),
    ] {
        let told = SqlError::from(error).environment().expect("是环境问题");
        assert!(told.contains(reason), "{told}");
    }
    assert_eq!(
        SqlError::from(VaultError::Locked).kind(),
        SqlErrorKind::Busy
    );
    let large = SqlError::from(VaultError::TooLarge);
    assert!(large.is_too_large() && !large.is_structural_damage());
    for broken in [VaultError::Integrity, VaultError::Missing] {
        assert!(SqlError::from(broken).is_structural_damage());
    }

    let env = Env::new();
    drop(env.init());
    let (master, _, _) = env.open_parts();
    let record = env.data_dir().join("client.json");
    let told = |what: &str| {
        let read = entity::read_split_signer(&env.locations(), &master);
        entity::read_error(read.err().unwrap_or_else(|| panic!("{what}不能算读到了")))
    };
    // 同名的文件夹占住它的位置：哪个账号都读不了。
    std::fs::remove_file(&record).unwrap();
    std::fs::create_dir(&record).unwrap();
    let error = told("读不了");
    assert_eq!(error.code, ErrorCode::Internal, "{error:?}");
    assert!(!said(&error).contains("完整性"), "{error:?}");
    std::fs::remove_dir(&record).unwrap();
    std::fs::write(&record, "乱写的").unwrap();
    assert_eq!(told("坏了").code, ErrorCode::Integrity);
}
