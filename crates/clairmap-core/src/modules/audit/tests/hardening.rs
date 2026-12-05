//! 审计链加固：`REPLACE` 冲突解决与 `UPSERT` 不得改写事件与链头，链头只能追随刚追加的事件前进（LOG-002、LOG-003；
//! ADR-0028 第 6 条，log-events.md 第 4.4 节）。
//!
//! 保护有两层，各自单独就挡得住：连接上的 `recursive_triggers = ON`（`REPLACE` 删旧行时触发 `DELETE` 触发器）
//! 与迁移 0002 的触发器（`BEFORE INSERT` 先于冲突解决执行）。

use clairmap_contracts::audit::{AuditAction, Via};

use super::chain::rejected_by_trigger;
use super::*;
use crate::infra::db::{
    AuditDetail, Db, Migration, ModuleMigrations, OpSpec, SqlError, SqlErrorKind, WriteError,
};
use crate::modules::audit::{ChainVerdict, verify_chain};

const ZERO_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

fn add_events(db: &Db, count: usize) {
    for i in 0..count {
        db.write(
            OpSpec::new(AuditAction::NoteAdd, Via::Cli).target(format!("note-{i}")),
            |tx| {
                tx.set_detail(AuditDetail::new().count("n", i as u64));
                Ok::<(), SqlError>(())
            },
        )
        .expect("写入");
    }
}

/// 全部事件的 (序号, ID, 哈希)。
fn chain_rows(db: &Db) -> Vec<(i64, String, String)> {
    db.read(|q| {
        q.query_all(
            "SELECT seq, id, hash FROM aud_event ORDER BY seq",
            &[],
            |row| Ok((row.get_i64(0)?, row.get_text(1)?, row.get_text(2)?)),
        )
    })
    .expect("读链")
}

/// 链头 (last_seq, last_hash, last_checkpoint_seq)。
fn head(db: &Db) -> (i64, String, i64) {
    db.read(|q| {
        q.query_row(
            "SELECT last_seq, last_hash, last_checkpoint_seq FROM aud_head",
            &[],
            |row| Ok((row.get_i64(0)?, row.get_text(1)?, row.get_i64(2)?)),
        )
    })
    .expect("读链头")
}

/// 序号接在链头之后、`prev_hash` 也对，只有 `id` 与第 2 条事件相同：`REPLACE` 会把旧事件静默删掉。
/// 链头会随每次被拒绝的尝试（各留下一条 failure 事件）前进，所以序号与 `prev_hash` 都从链头现读，写成同一条语句。
fn forged_event(verb: &str, suffix: &str) -> String {
    format!(
        "{verb} INTO aud_event (seq, id, schema_version, time, client_id, via, action, outcome, prev_hash, hash)          SELECT h.last_seq + 1, (SELECT id FROM aud_event WHERE seq = 2), 1, '2026-11-29T00:00:00.000Z', 'c', 'cli',                 'export', 'success', h.last_hash, '{}' FROM aud_head h WHERE true{suffix}",
        "a".repeat(64)
    )
}

/// 对事件表与链头的全部 REPLACE 与 UPSERT 写法：目标是抹掉旧事件、把链头重置回创世或改成别的值。
fn attacks() -> Vec<String> {
    let mut sql = Vec::new();
    for verb in ["INSERT OR REPLACE", "REPLACE"] {
        sql.push(forged_event(verb, ""));
        // 链头：整行重置回创世、或前进到一个没有对应事件的位置
        sql.push(format!(
            "{verb} INTO aud_head (name, last_seq, last_hash, last_checkpoint_seq) VALUES ('main', 0, '{ZERO_HASH}', 0)"
        ));
        sql.push(format!(
            "{verb} INTO aud_head (name, last_seq, last_hash, last_checkpoint_seq)              VALUES ('main', (SELECT last_seq + 1 FROM aud_head), '{}', 0)",
            "b".repeat(64)
        ));
    }
    // UPSERT：冲突时改写
    sql.push(forged_event(
        "INSERT",
        " ON CONFLICT(id) DO UPDATE SET target = 'rewritten', hash = 'x'",
    ));
    sql.push(format!(
        "INSERT INTO aud_head (name, last_seq, last_hash, last_checkpoint_seq) VALUES ('main', 0, '{ZERO_HASH}', 0)          ON CONFLICT(name) DO UPDATE SET last_seq = 0, last_hash = '{ZERO_HASH}', last_checkpoint_seq = 0"
    ));
    sql
}

/// 每种写法都被拒绝，事件与链头原封不动。`expect` 是被拒绝时必须出现的触发器说明之一。
fn assert_attacks_fail(db: &Db, expect: &[&str]) {
    add_events(db, 3);
    let rows_before = chain_rows(db);
    let head_before = head(db);
    let failures = events_of(db, "config_change").len();
    let attacks = attacks();
    assert!(attacks.len() >= 8);
    for sql in &attacks {
        let message = rejected_by_trigger(db, sql);
        assert!(
            expect.iter().any(|wanted| message.contains(wanted)),
            "{sql}\n被拒绝的原因不在预期之内：{message}"
        );
    }
    // 事件与链头原样：只多出每次被拒绝各留下的一条 failure 事件
    let rows_after = chain_rows(db);
    assert_eq!(rows_after[..rows_before.len()], rows_before[..]);
    assert_eq!(
        rows_after.len(),
        rows_before.len() + attacks.len(),
        "每次被拒绝的尝试各留下一条 failure 事件，没有别的变化"
    );
    assert_eq!(
        events_of(db, "config_change").len(),
        failures + attacks.len()
    );
    let (last_seq, _, checkpoint) = head(db);
    assert_eq!(
        last_seq as usize,
        rows_after.len(),
        "链头与最后一条事件一致"
    );
    assert_eq!(checkpoint, head_before.2);
    assert!(
        matches!(verify_chain(db).unwrap(), ChainVerdict::Intact { .. }),
        "链仍然完整"
    );
}

#[test]
fn log_002_replace_and_upsert_cannot_rewrite_events_or_the_head() {
    let env = Env::new();
    let db = env.open_project();
    assert_attacks_fail(
        &db,
        &[
            "event id already exists",
            "aud_head already exists",
            "append-only",
            "cannot be deleted",
            "advance by one",
        ],
    );
}

#[test]
fn log_002_the_recursive_triggers_setting_alone_stops_replace_attacks() {
    // 去掉 0002 的触发器，只剩连接上的 recursive_triggers = ON：REPLACE 删旧行时触发 0001 的 DELETE 触发器
    let env = Env::new();
    let db = env.open_project();
    assert_eq!(db.writer_pragma_for_tests("recursive_triggers"), "1");
    for trigger in ["aud_event_unique_id", "aud_head_no_insert"] {
        db.tamper_for_tests(&format!("DROP TRIGGER {trigger}"))
            .expect("去掉 0002 的触发器");
    }
    assert_attacks_fail(&db, &["append-only", "cannot be deleted", "advance by one"]);
}

#[test]
fn log_002_the_migration_triggers_alone_stop_replace_attacks() {
    // 把连接上的 recursive_triggers 关掉，只剩 0002 的触发器：BEFORE INSERT 先于冲突解决执行，旧行没机会被删
    let env = Env::new();
    let db = env.open_project();
    db.tamper_for_tests("PRAGMA recursive_triggers = OFF")
        .expect("关闭递归触发器");
    assert_eq!(db.writer_pragma_for_tests("recursive_triggers"), "0");
    assert_attacks_fail(&db, &["event id already exists", "aud_head already exists"]);
}

#[test]
fn log_002_the_head_only_advances_to_the_event_just_appended() {
    let env = Env::new();
    let db = env.open_project();
    add_events(&db, 2);

    // 每条语句的效果都是同一个：链头不是“前进一格并且指向刚追加的那条事件”
    for sql in [
        // 前进一格，但哈希不是任何事件的哈希
        format!(
            "UPDATE aud_head SET last_seq = last_seq + 1, last_hash = '{}'",
            "c".repeat(64)
        ),
        // 前进一格并且沿用上一条的哈希（没有对应的新事件）
        "UPDATE aud_head SET last_seq = last_seq + 1".to_string(),
        // 不前进，只改哈希或检查点序号
        format!("UPDATE aud_head SET last_hash = '{ZERO_HASH}'"),
        "UPDATE aud_head SET last_checkpoint_seq = 1".to_string(),
        // 改名
        "UPDATE aud_head SET name = 'main2'".to_string(),
        // 倒退
        "UPDATE aud_head SET last_seq = last_seq - 1".to_string(),
    ] {
        let message = rejected_by_trigger(&db, &sql);
        assert!(message.contains("advance by one"), "{sql}：{message}");
    }
    // 每次被拒绝的尝试各留下一条 failure 事件，链头始终与最后一条事件一致
    let (after_seq, after_hash, _) = head(&db);
    let rows = chain_rows(&db);
    assert_eq!(after_seq as usize, rows.len());
    assert_eq!(after_hash, rows.last().unwrap().2);
    assert!(matches!(
        verify_chain(&db).unwrap(),
        ChainVerdict::Intact { .. }
    ));

    // 正常追加（包括检查点事件）仍然让链头前进一格
    db.write(
        OpSpec::new(AuditAction::Checkpoint, Via::Cli).detail(
            crate::modules::audit::checkpoint::checkpoint_detail(
                1,
                "0123456789abcdef",
                "c2lnbmF0dXJl",
            ),
        ),
        |_tx| Ok::<(), SqlError>(()),
    )
    .expect("检查点事件");
    let (seq, _, checkpoint) = head(&db);
    assert_eq!(checkpoint, seq, "检查点事件让 last_checkpoint_seq 跟上");
    assert!(matches!(
        verify_chain(&db).unwrap(),
        ChainVerdict::Intact { .. }
    ));
}

/// 只有 0001 的审计模块：已发布的第一版，用来造一个旧库。
static OLD_CHAIN: ModuleMigrations = ModuleMigrations {
    module: "aud",
    tables: super::super::TABLES,
    steps: &[Migration {
        version: 1,
        name: "chain",
        sql: include_str!("../migrations/0001_chain.sql"),
    }],
};

fn open_old(env: &Env) -> Db {
    Db::open(
        &env.dir.path().join("project.db"),
        &KEY,
        OpenOptions::new(
            DbKind::Project {
                project_id: PROJECT.to_string(),
            },
            CLIENT,
        ),
        Arc::new(SqlAuditor::new()),
        &[&OLD_CHAIN],
    )
    .expect("按旧版本建库")
}

#[test]
fn log_002_the_first_chain_migration_alone_did_not_stop_replace_without_recursive_triggers() {
    // 负向对照：旧库（只有 0001）在连接没有开递归触发器时，INSERT OR REPLACE 确实能把链头重置回创世。
    // 说明上面的测试用的写法是有鉴别力的，也说明为什么要有 0002
    let env = Env::new();
    let db = open_old(&env);
    add_events(&db, 2);
    db.tamper_for_tests("PRAGMA recursive_triggers = OFF")
        .unwrap();
    // 抹掉第 2 条事件：同 id 的新事件接在链头之后，旧事件被 REPLACE 静默删除，没有触发任何触发器
    let before = chain_rows(&db).len();
    db.tamper_for_tests(&forged_event("INSERT OR REPLACE", ""))
        .expect("旧库没有这一层保护");
    assert_eq!(chain_rows(&db).len(), before, "多了一条、少了一条");
    assert!(
        !chain_rows(&db).iter().any(|(seq, _, _)| *seq == 2),
        "第 2 条事件被抹掉了"
    );
    // 链头重置回创世
    db.tamper_for_tests(&format!(
        "INSERT OR REPLACE INTO aud_head (name, last_seq, last_hash, last_checkpoint_seq) VALUES ('main', 0, '{ZERO_HASH}', 0)"
    ))
    .expect("旧库没有这一层保护");
    assert_eq!(head(&db).0, 0);
}

#[test]
fn log_002_a_database_with_only_the_first_chain_migration_is_upgraded_and_stays_verifiable() {
    let env = Env::new();
    {
        let db = open_old(&env);
        add_events(&db, 3);
    }
    let db = env.open_project();
    // 升级：审计模块的第 2 步已应用并记了迁移事件（旧库里只有第 1 步的事件），事件标明做过备份
    let steps: Vec<(u64, u64, bool)> = events_of(&db, "db_migrate")
        .iter()
        .filter_map(|event| event.detail.as_ref())
        .filter(|detail| detail["module"] == "aud")
        .map(|detail| {
            (
                detail["from_version"].as_u64().unwrap(),
                detail["to_version"].as_u64().unwrap(),
                detail["backup"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(steps, [(0, 1, false), (1, 2, true)]);
    let backups = std::fs::read_dir(env.dir.path().join("backups"))
        .expect("备份目录")
        .count();
    assert_eq!(backups, 1);
    // 旧事件原样，链完整，之后的追加照常
    assert!(matches!(
        verify_chain(&db).unwrap(),
        ChainVerdict::Intact { .. }
    ));
    add_events(&db, 1);
    assert!(matches!(
        verify_chain(&db).unwrap(),
        ChainVerdict::Intact { .. }
    ));
    // 升级之后，即使连接上的递归触发器被关掉，REPLACE 也挡得住
    db.tamper_for_tests("PRAGMA recursive_triggers = OFF")
        .unwrap();
    let result = db.write(OpSpec::new(AuditAction::ConfigChange, Via::Cli), |tx| {
        tx.execute(
            &format!(
                "INSERT OR REPLACE INTO aud_head (name, last_seq, last_hash, last_checkpoint_seq) VALUES ('main', 0, '{ZERO_HASH}', 0)"
            ),
            &[],
        )?;
        Ok::<(), SqlError>(())
    });
    let Err(WriteError::Op(err)) = result else {
        panic!("升级后应被拒绝：{result:?}");
    };
    assert_eq!(err.kind(), SqlErrorKind::Constraint);
}

#[test]
fn log_002_released_chain_migrations_keep_their_checksums() {
    // 迁移一旦发布就不得修改：库里记录着校验和，改了会让所有已有的库拒绝打开。这里把 0001 的校验和钉住。
    // 加固只能另起新的迁移步骤（0002）。
    let steps = super::super::STEPS;
    assert_eq!(steps[0].version, 1);
    assert_eq!(
        steps[0].checksum(),
        "6bc596a228a23563f416b3fbd7f8ef3c6877732bddfebc88e6e597e91670eb99"
    );
    assert_eq!(steps[1].version, 2);
    assert_eq!(
        steps[1].checksum(),
        "a665d72055e99830e520fce7f8059fd75d66fd9445d8722e873edfcb00a4e5d2"
    );
}
