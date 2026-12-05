//! SQLCipher：密文落盘、错误密钥、打开序列的各项设置（SEC-005、SEC-006，ADR-0029）。

use std::fs;
use std::sync::Arc;

use clairmap_contracts::audit::{AuditAction, Via};

use super::*;
use crate::infra::db::{DbError, DbKind};

const MARKER_ASCII: &str = "CLAIRMAP-MARKER-7f3a91c2-plaintext-canary";
const MARKER_CJK: &str = "密码账号-金丝雀-启明星";

fn write_markers(db: &Db) {
    db.write(OpSpec::new(AuditAction::NoteAdd, Via::Cli), |tx| {
        insert_note(tx, "marker-1", MARKER_ASCII)?;
        insert_note(tx, "marker-2", MARKER_CJK)?;
        Ok::<(), TestError>(())
    })
    .expect("写入标记");
}

fn first_16_bytes(path: &std::path::Path) -> Vec<u8> {
    fs::read(path)
        .expect("读文件")
        .into_iter()
        .take(16)
        .collect()
}

#[test]
fn sec_005_database_files_contain_no_plaintext() {
    let env = Env::new();
    let path = env.path("project.db");
    let db = env.open_project();
    write_markers(&db);

    // 连接仍然打开：内容还在 -wal 里
    let family = db_family(&path);
    let wal = &family[1];
    assert!(wal.exists(), "WAL 文件应存在");
    assert!(
        fs::metadata(wal).unwrap().len() > 0,
        "WAL 不应为空，扫描才有意义"
    );
    for file in &family {
        assert!(
            !file_contains(file, MARKER_ASCII.as_bytes()),
            "{file:?} 含 ASCII 明文"
        );
        assert!(
            !file_contains(file, MARKER_CJK.as_bytes()),
            "{file:?} 含中文明文"
        );
    }

    // 检查点之后，主库文件也不得含明文；文件头不是标准 SQLite 魔数
    db.checkpoint_for_tests();
    for file in &family {
        assert!(
            !file_contains(file, MARKER_ASCII.as_bytes()),
            "检查点后 {file:?} 含 ASCII 明文"
        );
        assert!(
            !file_contains(file, MARKER_CJK.as_bytes()),
            "检查点后 {file:?} 含中文明文"
        );
    }
    assert_ne!(
        first_16_bytes(&path),
        b"SQLite format 3\0",
        "文件头不得是标准 SQLite 魔数"
    );
    // 审计表、HLC 状态等其余内容同样加密：库里的表名也不可见
    assert!(!file_contains(&path, b"tst_note"));
    assert!(!file_contains(&path, b"aud_event"));
    assert!(!file_contains(&path, b"sys_hlc_state"));

    // 数据确实写进去了
    assert_eq!(count(&db, "tst_note"), 2);
}

#[test]
fn sec_005_the_plaintext_scan_does_detect_plaintext() {
    // 负向对照：扫描方法对明文文件有效，上一个测试的“没找到”才有意义。
    let dir = tempfile::tempdir().unwrap();
    let plain = dir.path().join("plain.bin");
    fs::write(&plain, format!("header {MARKER_ASCII} {MARKER_CJK} tail")).unwrap();
    assert!(file_contains(&plain, MARKER_ASCII.as_bytes()));
    assert!(file_contains(&plain, MARKER_CJK.as_bytes()));
    assert!(!file_contains(&plain, b"not-present"));
}

#[test]
fn sec_005_reopen_with_the_same_key_keeps_the_data_and_passes_integrity_checks() {
    let env = Env::new();
    {
        let db = env.open_project();
        write_markers(&db);
    }
    let db = env.open_project();
    assert_eq!(count(&db, "tst_note"), 2);
    let integrity = db
        .read(|q| q.query_text("PRAGMA integrity_check", &[]))
        .unwrap();
    assert_eq!(integrity, "ok");
    let bad_pages = db
        .read(|q| q.query_all("PRAGMA cipher_integrity_check", &[], |row| row.get_text(0)))
        .unwrap();
    assert!(bad_pages.is_empty(), "每页的 HMAC 都应通过：{bad_pages:?}");
}

#[test]
fn sec_005_wrong_key_is_rejected_with_a_uniform_error() {
    let env = Env::new();
    {
        let db = env.open_project();
        write_markers(&db);
    }
    let path = env.path("project.db");
    let open = |key: &[u8; 32], path: &std::path::Path| {
        Db::open(
            path,
            key,
            OpenOptions::new(Env::project_kind(), CLIENT),
            Arc::new(SqlAuditor::new()),
            &[
                crate::modules::audit::migrations(&Env::project_kind()),
                &TST_V1,
            ],
        )
    };

    // 与正确密钥只差一个字节
    let wrong = open(&WRONG_KEY, &path).expect_err("错误密钥不能打开");
    // 一个根本不是数据库的文件
    let garbage = env.path("garbage.db");
    fs::write(&garbage, vec![0x5a_u8; 8192]).unwrap();
    let corrupt = open(&KEY, &garbage).expect_err("不是数据库的文件不能打开");
    // 文件头被破坏的库文件（头部 16 字节是页密钥派生用的盐）
    let truncated = env.path("damaged.db");
    let mut bytes = fs::read(&path).unwrap();
    bytes[5] ^= 0xff;
    fs::write(&truncated, &bytes).unwrap();
    let cut = open(&KEY, &truncated).expect_err("损坏的库不能打开");

    for (error, file) in [(&wrong, &path), (&corrupt, &garbage), (&cut, &truncated)] {
        match error {
            DbError::Integrity { path } => assert_eq!(path, file),
            other => panic!("应统一归为完整性错误：{other:?}"),
        }
    }
    // 错误信息不说明是密钥错还是文件坏：三者除路径外措辞完全相同
    let message = |error: &DbError, file: &std::path::Path| {
        error
            .to_string()
            .replace(&file.display().to_string(), "<path>")
    };
    assert_eq!(message(&wrong, &path), message(&corrupt, &garbage));
    assert_eq!(message(&wrong, &path), message(&cut, &truncated));

    // 错误的尝试不破坏库：正确密钥仍可打开，数据还在
    let db = open(&KEY, &path).expect("正确密钥仍可打开");
    assert_eq!(count(&db, "tst_note"), 2);
}

#[test]
fn sec_006_errors_and_debug_output_never_contain_key_material() {
    let env = Env::new();
    drop(env.open_project());
    let path = env.path("project.db");
    let error = Db::open(
        &path,
        &WRONG_KEY,
        OpenOptions::new(Env::project_kind(), CLIENT),
        Arc::new(SqlAuditor::new()),
        &[
            crate::modules::audit::migrations(&Env::project_kind()),
            &TST_V1,
        ],
    )
    .expect_err("错误密钥");
    let text = format!("{error} {error:?}");
    let wrong_hex: String = WRONG_KEY.iter().map(|b| format!("{b:02x}")).collect();
    let right_hex: String = KEY.iter().map(|b| format!("{b:02x}")).collect();
    for hex in [&wrong_hex, &right_hex] {
        assert!(!text.contains(hex.as_str()), "错误信息含密钥：{text}");
        assert!(!text.contains(&hex[..16]), "错误信息含密钥片段：{text}");
    }
    assert!(!text.contains("PRAGMA key"), "{text}");

    // Db 的 Debug 输出也不含密钥与内容
    let db = env.open_project();
    let debug = format!("{db:?}");
    assert!(!debug.contains(&right_hex[..16]), "{debug}");
}

#[test]
fn sec_005_open_sequence_settings_are_in_effect_on_both_connections() {
    let env = Env::new();
    let db = env.open_project();
    // 临时表与排序不落盘：写连接与读连接都是 MEMORY（2）
    assert_eq!(db.writer_pragma_for_tests("temp_store"), "2");
    assert_eq!(db.reader_pragma_for_tests("temp_store"), "2");
    // WAL
    assert_eq!(db.writer_pragma_for_tests("journal_mode"), "wal");
    assert_eq!(db.reader_pragma_for_tests("journal_mode"), "wal");
    // 内存安全（锁页并在释放前清零）
    assert_eq!(db.writer_pragma_for_tests("cipher_memory_security"), "1");
    assert_eq!(db.reader_pragma_for_tests("cipher_memory_security"), "1");
    // 每次写入都落盘
    assert_eq!(db.writer_pragma_for_tests("synchronous"), "2");
    // 外键约束开启（只有 L 类表允许外键）
    assert_eq!(db.writer_pragma_for_tests("foreign_keys"), "1");
    // 递归触发器：REPLACE 冲突删除旧行时也触发 DELETE 触发器（审计表的只追加保护依赖它，DB-03）
    assert_eq!(db.writer_pragma_for_tests("recursive_triggers"), "1");
    assert_eq!(db.reader_pragma_for_tests("recursive_triggers"), "1");
    // WAL 体积上限：检查点之后文件缩回，批量写入不会让它一直占着磁盘（DB-01）
    assert_eq!(db.writer_pragma_for_tests("journal_size_limit"), "67108864");
    // 读连接只读
    assert_eq!(db.reader_pragma_for_tests("query_only"), "1");
    // 链接的是 SQLCipher，SQLite 版本满足 STRICT 表
    assert!(!db.writer_pragma_for_tests("cipher_version").is_empty());
    let version = db
        .read(|q| q.query_text("SELECT sqlite_version()", &[]))
        .unwrap();
    let mut parts = version.split('.').map(|p| p.parse::<u32>().unwrap());
    let (major, minor) = (parts.next().unwrap(), parts.next().unwrap());
    assert!((major, minor) >= (3, 37), "{version}");
}

#[test]
fn sec_005_secure_delete_is_on_for_the_global_database() {
    // ADR-0027 第 10 条：global.db 持有项目名称，删除的内容必须被覆盖。
    // 由打开参数控制（OpenOptions::new 对全局库默认开启）；SQLCipher 默认也把它编译为开启，这里显式设置并读回。
    let env = Env::new();
    let global = env.open_global();
    assert_eq!(global.writer_pragma_for_tests("secure_delete"), "1");
    assert!(OpenOptions::new(DbKind::Global, CLIENT).secure_delete);
    assert!(!OpenOptions::new(Env::project_kind(), CLIENT).secure_delete);

    // 写入再删除一行：库文件是密文，扫描文件内容对 secure_delete 没有鉴别力，所以这里只确认设置读回为开启、
    // 删除后数据库仍然可用且完整；WAL 里旧页的清除由 `Db::checkpoint_truncate` 负责，见下面的测试
    let marker = "全局库里的项目名称-待删除";
    global
        .write(
            OpSpec::new(
                clairmap_contracts::audit::AuditAction::ConfigChange,
                clairmap_contracts::audit::Via::Cli,
            ),
            |tx| {
                insert_note(tx, "gone", marker)?;
                Ok::<(), TestError>(())
            },
        )
        .unwrap();
    global
        .write(
            OpSpec::new(
                clairmap_contracts::audit::AuditAction::ConfigChange,
                clairmap_contracts::audit::Via::Cli,
            ),
            |tx| {
                tx.execute("DELETE FROM tst_note WHERE id = 'gone'", &[])?;
                Ok::<(), TestError>(())
            },
        )
        .unwrap();
    assert_eq!(count(&global, "tst_note"), 0);
    let integrity = global
        .read(|q| q.query_text("PRAGMA integrity_check", &[]))
        .unwrap();
    assert_eq!(integrity, "ok");
}

#[test]
fn sec_005_database_identity_is_checked_before_any_migration() {
    let env = Env::new();
    drop(env.open_global());
    // 用项目库的参数打开全局库文件
    let wrong_kind = env.open_with(
        "global.db",
        Env::project_kind(),
        Arc::new(SqlAuditor::new()),
        &[&TST_V1],
    );
    assert!(
        matches!(wrong_kind, Err(DbError::WrongDatabase { .. })),
        "{wrong_kind:?}"
    );

    drop(env.open_project());
    // 用另一个项目的 ID 打开项目库
    let other = DbKind::Project {
        project_id: "0190aaaa-0000-7000-8000-0000000000b2".to_string(),
    };
    let wrong_project = env.open_with("project.db", other, Arc::new(SqlAuditor::new()), &[&TST_V1]);
    assert!(
        matches!(wrong_project, Err(DbError::WrongDatabase { .. })),
        "{wrong_project:?}"
    );

    // 被拒绝的打开没有改动任何东西
    let db = env.open_project();
    assert_eq!(
        events_of(&db, "db_migrate").len(),
        4,
        "sys、aud（两步）、tst，没有多余事件"
    );
}

#[test]
fn sec_005_open_options_must_use_well_formed_ids() {
    let env = Env::new();
    let mut opts = OpenOptions::new(Env::project_kind(), "含有 空格 与中文");
    let result = env.open_opts("a.db", opts, Arc::new(SqlAuditor::new()), &[]);
    assert!(matches!(result, Err(DbError::InvalidOptions(_))));
    opts = OpenOptions::new(
        DbKind::Project {
            project_id: "bad id".to_string(),
        },
        CLIENT,
    );
    let result = env.open_opts("b.db", opts, Arc::new(SqlAuditor::new()), &[]);
    assert!(matches!(result, Err(DbError::InvalidOptions(_))));
    assert!(
        !env.path("a.db").exists() && !env.path("b.db").exists(),
        "参数不合法时不创建文件"
    );
}

#[test]
fn sec_005_a_new_database_is_created_by_the_same_sequence() {
    let env = Env::new();
    let path = env.path("fresh.db");
    assert!(!path.exists());
    let db = env
        .open_with(
            "fresh.db",
            Env::project_kind(),
            Arc::new(SqlAuditor::new()),
            &[&TST_V1],
        )
        .expect("新建");
    assert!(path.exists());
    assert_ne!(first_16_bytes(&path), b"SQLite format 3\0");
    assert_eq!(db.writer_pragma_for_tests("journal_mode"), "wal");
    let meta = db
        .read(|q| {
            q.query_all("SELECT key, value FROM sys_meta ORDER BY key", &[], |row| {
                Ok((row.get_text(0)?, row.get_text(1)?))
            })
        })
        .unwrap();
    let get = |key: &str| meta.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
    assert_eq!(get("kind").as_deref(), Some("project"));
    assert_eq!(get("project_id").as_deref(), Some(PROJECT));
    assert_eq!(get("created_by").as_deref(), Some(CLIENT));
    assert_eq!(get("storage_format").as_deref(), Some("1"));
    assert!(crate::infra::ids::is_uuid_v7(&get("db_id").unwrap()));
    assert!(get("created_at").unwrap().ends_with('Z'));
}

/// `-wal` 文件的长度；文件不存在返回 `None`。
fn wal_len(env: &Env, name: &str) -> Option<u64> {
    let wal = &db_family(&env.path(name))[1];
    fs::metadata(wal).ok().map(|meta| meta.len())
}

#[test]
fn sec_005_closing_the_database_checkpoints_the_wal_so_the_main_file_alone_is_complete() {
    // DB-01：关闭时读连接先于写连接关闭，写连接是最后一个连接，检查点并截断 WAL；
    // 只复制主库文件（备份工具、U 盘拷贝忽略了 -wal）也得到完整的库
    let env = Env::new();
    {
        let db = env.open_project();
        write_markers(&db);
        assert!(
            wal_len(&env, "project.db").is_some_and(|len| len > 0),
            "对照：库还开着时数据在 -wal 里"
        );
    }
    assert!(
        wal_len(&env, "project.db").is_none_or(|len| len == 0),
        "关闭之后 -wal 不存在或为空：{:?}",
        wal_len(&env, "project.db")
    );

    fs::copy(env.path("project.db"), env.path("copy.db")).expect("只复制主库文件");
    let copy = env
        .open_with(
            "copy.db",
            Env::project_kind(),
            Arc::new(SqlAuditor::new()),
            &[&TST_V1],
        )
        .expect("复制出来的库可以打开");
    assert_eq!(count(&copy, "tst_note"), 2, "已提交的数据一条不少");
    assert!(
        matches!(
            crate::modules::audit::verify_chain(&copy).unwrap(),
            crate::modules::audit::ChainVerdict::Intact { .. }
        ),
        "审计链也完整"
    );
}

#[test]
fn sec_011_checkpoint_truncate_removes_the_old_pages_of_deleted_rows_from_the_wal() {
    // DB-01：删除敏感数据（销毁项目）之后，旧页还留在 WAL 的旧帧里，secure_delete 只清零当前页；
    // `checkpoint_truncate` 把 WAL 并入主库并截断，旧帧才真正从磁盘上消失
    let env = Env::new();
    let global = env.open_global();
    let spec = || OpSpec::new(AuditAction::ConfigChange, Via::Cli);
    global
        .write(spec(), |tx| {
            insert_note(tx, "gone", "全局库里的项目名称-待删除")?;
            Ok::<(), TestError>(())
        })
        .unwrap();
    global
        .write(spec(), |tx| {
            tx.execute("DELETE FROM tst_note WHERE id = 'gone'", &[])?;
            Ok::<(), TestError>(())
        })
        .unwrap();
    assert!(
        wal_len(&env, "global.db").is_some_and(|len| len > 0),
        "对照：删除之后旧页仍在 -wal 里"
    );

    global.checkpoint_truncate().expect("截断");
    assert_eq!(wal_len(&env, "global.db"), Some(0), "旧帧已清除");
    // 之后仍可写、仍可读
    global
        .write(spec(), |tx| {
            insert_note(tx, "after", "x")?;
            Ok::<(), TestError>(())
        })
        .unwrap();
    assert_eq!(count(&global, "tst_note"), 1);
    drop(global);
    assert!(wal_len(&env, "global.db").is_none_or(|len| len == 0));
}

#[test]
fn sec_011_checkpoint_truncate_reports_busy_while_another_connection_reads_the_wal() {
    // 别的连接（另一个进程里的读事务）占着 WAL 时没法截断：明确返回 Busy，调用方知道旧帧可能还在
    let env = Env::new();
    let writer = env
        .open_opts(
            "project.db",
            OpenOptions::new(Env::project_kind(), CLIENT)
                .busy_timeout(std::time::Duration::from_millis(100)),
            Arc::new(SqlAuditor::new()),
            &[&TST_V1],
        )
        .expect("打开");
    write_markers(&writer);
    let reader = env.open_project();

    let during = reader
        .read(|q| {
            // 读事务已经开始并读过数据：它的快照停在 WAL 里
            q.query_i64("SELECT count(*) FROM tst_note", &[])?;
            Ok(writer.checkpoint_truncate())
        })
        .expect("读事务");
    assert!(
        matches!(during, Err(DbError::Busy { .. })),
        "读者还在时不能截断：{during:?}"
    );
    assert!(wal_len(&env, "project.db").is_some_and(|len| len > 0));

    writer.checkpoint_truncate().expect("读者走了之后可以截断");
    assert_eq!(wal_len(&env, "project.db"), Some(0));
}

#[test]
fn sec_011_checkpoint_truncate_retries_while_another_connection_is_checkpointing() {
    // 检查点锁（同一时刻只有一个连接在检查点）被占着时，SQLite 立即返回“忙”，不调用忙处理器、不等 `busy_timeout`。
    // 另一个进程里的检查点（它的关闭、迁移前备份）通常很短，`busy_timeout` 之内就该成功，不能因为恰好撞上它就报告 Busy
    // （曾在多个进程同时启动时让启动偶发失败，见 cross_process.rs）。
    // 构造：第三个连接的检查点在忙处理器里等一个读者放手，期间一直持有检查点锁；写连接的检查点此时撞上它
    use std::time::Duration;
    let env = Env::new();
    let writer = env
        .open_opts(
            "project.db",
            OpenOptions::new(Env::project_kind(), CLIENT).busy_timeout(Duration::from_secs(30)),
            Arc::new(SqlAuditor::new()),
            &[&TST_V1],
        )
        .expect("打开");
    write_markers(&writer);
    let reader = env.open_project();
    let checkpointer = env.open_project();
    let hold = Duration::from_millis(600);

    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let holder = scope.spawn(|| {
            reader
                .read(|q| {
                    q.query_i64("SELECT count(*) FROM tst_note", &[])?;
                    ready_tx.send(()).expect("通知主线程");
                    std::thread::sleep(hold);
                    Ok(())
                })
                .expect("读事务");
        });
        ready_rx.recv().expect("读事务已开始");
        // 第三个连接开始检查点：在忙处理器里等读者放手，持有检查点锁
        let blocked = scope.spawn(|| checkpointer.checkpoint_for_tests());
        std::thread::sleep(Duration::from_millis(150));
        writer
            .checkpoint_truncate()
            .expect("检查点锁被占着时重试，等它放手之后截断成功");
        blocked.join().expect("检查点线程");
        holder.join().expect("读线程");
    });
    assert_eq!(wal_len(&env, "project.db"), Some(0));
}
