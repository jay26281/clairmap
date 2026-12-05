//! 对象文件被别的程序占用（K6，ING-003、ING-001）：导入遇到被占用的对象文件（Windows 共享冲突、锁冲突）时，
//! 不把它当作损坏去重写，而是让该条目 `failed(locked)`，批次 PARTIAL；放开后重跑即可。
//!
//! 共享冲突只有 Windows 才有（Unix 的建议性锁不阻止读取），所以真实占用的用例只在 Windows 上运行；
//! 与平台无关的判定（哪些系统错误码算占用）在 `infra::vault` 的测试里。

#[cfg(windows)]
mod windows_only {
    use std::fs;

    use clairmap_contracts::ingest::{DuplicatePolicy, codes};
    use sha2::{Digest, Sha256};

    use super::super::fixture::Tree;
    use super::super::pipeline::{import, request_for};
    use crate::infra::vault::VaultError;
    use crate::modules::ingest::test_support::{TestProject, ids_of, vault_of, write_tx};
    use crate::modules::ingest::{
        ContentContext, ImportRequest, IngestError, ObjectPlan, ProvenanceKind, plan_object,
        prepare_bytes, record_content,
    };

    fn hold_exclusively(path: &std::path::Path) -> fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        // 不共享读写、删除：杀毒软件、搜索索引、备份程序扫描文件时的样子
        fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(path)
            .expect("独占打开")
    }

    /// 导入报告里这个文件名对应的条目（状态，原因）。
    fn outcome_of(
        report: &clairmap_contracts::ingest::ImportReport,
        name: &str,
    ) -> (String, Option<String>) {
        let item = report
            .items
            .iter()
            .find(|item| item.path.ends_with(name))
            .unwrap_or_else(|| panic!("报告里没有 {name}"));
        (item.status.clone(), item.reason.clone())
    }

    // REQ: ING-003
    #[test]
    fn ing_003_a_locked_object_with_a_database_row_fails_the_item_as_locked_and_is_not_rewritten() {
        let project = TestProject::new();
        let tree = Tree::new();
        let content = b"busy object content";
        tree.write("busy.txt", content);
        let request: ImportRequest = request_for(&[tree.plain()]);

        let first = import(&project.session, &request);
        assert_eq!(first.report.counts.imported, 1);
        let ids = ids_of(&project.session);
        let object_id = ids.object_id(&Sha256::digest(content).into());
        let vault = vault_of(&project.session);
        let path = vault.object_path_for_tests(&object_id);
        let before = fs::read(&path).expect("读对象");

        // 别的程序占着对象文件时再导入同一棵树：库里有行，便宜的检查读不了它——不是损坏，不重写
        {
            let _held = hold_exclusively(&path);
            let second = import(&project.session, &request);
            assert!(second.is_partial(), "有失败条目就是 PARTIAL");
            assert_eq!(second.report.counts.failed, 1);
            assert_eq!(second.report.counts.repaired, 0, "占用不算修复");
            assert_eq!(second.report.repaired_objects, 0);
            assert_eq!(
                outcome_of(&second.report, "busy.txt"),
                (
                    codes::status::FAILED.to_string(),
                    Some(codes::reason::LOCKED.to_string())
                )
            );
            // 它是条目级失败：批次照常走完，不是致命错误
            assert_eq!(second.report.batch.state, codes::state::DONE);
        }
        assert_eq!(fs::read(&path).expect("读对象"), before, "对象原封不动");

        // 放开后重跑：正常识别为重复，没有修复、没有失败
        let third = import(&project.session, &request);
        assert!(!third.is_partial());
        assert_eq!(third.report.counts.duplicate, 1);
        assert_eq!(third.report.counts.repaired, 0);
        assert_eq!(fs::read(&path).expect("读对象"), before);
        assert_eq!(
            vault.verify(&object_id).expect("校验"),
            content.len() as u64
        );
    }

    // REQ: ING-003
    #[test]
    fn ing_003_a_locked_orphan_object_fails_the_item_as_locked_and_is_reused_once_released() {
        let project = TestProject::new();
        let tree = Tree::new();
        let content = b"orphan object content";
        tree.write("orphan.txt", content);

        // 崩溃遗留的孤儿：对象在盘上，库里没有行
        let prepared = prepare_bytes(&project.session, content).expect("只写对象，不记录");
        let vault = vault_of(&project.session);
        let path = vault.object_path_for_tests(&prepared.object_id);
        let before = fs::read(&path).expect("读对象");
        let request = request_for(&[tree.plain()]);

        {
            let _held = hold_exclusively(&path);
            let blocked = import(&project.session, &request);
            assert!(blocked.is_partial());
            assert_eq!(blocked.report.counts.failed, 1);
            assert_eq!(blocked.report.counts.imported, 0);
            assert_eq!(
                outcome_of(&blocked.report, "orphan.txt"),
                (
                    codes::status::FAILED.to_string(),
                    Some(codes::reason::LOCKED.to_string())
                )
            );
        }
        assert_eq!(
            fs::read(&path).expect("读对象"),
            before,
            "孤儿原封不动，没有被重写"
        );

        // 放开后：完整校验通过，沿用孤儿（不是重写）
        let done = import(&project.session, &request);
        assert!(!done.is_partial());
        assert_eq!(done.report.counts.imported, 1);
        assert_eq!(done.report.counts.repaired, 0, "孤儿通过校验就沿用");
        assert_eq!(fs::read(&path).expect("读对象"), before);
    }

    // REQ: ING-003
    #[test]
    fn ing_003_plan_object_reports_a_locked_object_instead_of_planning_a_rewrite() {
        let project = TestProject::new();
        let session = &project.session;
        let content = b"plan object content";
        let size = content.len() as u64;
        let prepared = prepare_bytes(session, content).expect("只写对象，不记录");
        let vault = vault_of(session);
        let path = vault.object_path_for_tests(&prepared.object_id);
        let plan = || {
            plan_object(
                &session.db,
                &vault,
                &prepared.object_id,
                &prepared.document_id,
                size,
            )
        };
        let is_locked = |result: Result<ObjectPlan, IngestError>| {
            matches!(result, Err(IngestError::Vault(VaultError::Locked)))
        };

        // 库里没有行（孤儿）：完整校验读不了它，不是损坏，不计划重写
        {
            let _held = hold_exclusively(&path);
            assert!(is_locked(plan()), "孤儿被占用");
        }
        assert!(
            matches!(plan(), Ok(ObjectPlan::Reuse(_))),
            "放开后孤儿通过校验，沿用"
        );

        // 库里有行：便宜的检查读不了它，同样不计划重写
        let ids = ids_of(session);
        write_tx(session, |tx| {
            record_content(
                tx,
                &prepared,
                &ContentContext {
                    on_duplicate: DuplicatePolicy::Append,
                    source: None,
                    kind: ProvenanceKind::Note {
                        note_id: "0190cccc-0000-7000-8000-0000000000c3",
                        ids: &ids,
                    },
                },
            )
        });
        {
            let _held = hold_exclusively(&path);
            assert!(is_locked(plan()), "有库里的行，对象被占用");
        }
        assert!(matches!(plan(), Ok(ObjectPlan::Reuse(_))));

        // 真正损坏的对象仍然计划重写（占用的判定没有吞掉损坏）
        fs::write(&path, vec![0x41u8; 100]).expect("写垃圾");
        assert!(matches!(plan(), Ok(ObjectPlan::Write { repair: true, .. })));
    }
}

// REQ: ING-003
#[cfg(not(windows))]
#[test]
fn ing_003_locked_objects_only_exist_on_windows() {
    super::fixture::skip("共享冲突只有 Windows 才有；Unix 的建议性锁不阻止读取");
}
