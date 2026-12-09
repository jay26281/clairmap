//! D153 的项目披露入口：归档项目也可记披露审计，不授予内容或索引写权限。

use std::time::Duration;

use clairmap_contracts::audit::AuditAction;

use super::{LifecycleLock, ProjectEnv, ProjectError, config_values, open_session_for_read};
use crate::config::{self, EnvSource};
use crate::infra::db::{AuditDetail, OpSpec, Query};
use crate::modules::audit;

/// 求项目的有效遮挡模式（本机层面或项目层收紧）。临时 `--mask` 由普通读调用方再叠加。
pub(crate) fn effective_mask(
    env: &ProjectEnv<'_>,
    config_env: &EnvSource,
    id: &str,
) -> Result<bool, ProjectError> {
    let stored = config_values(env.global, id)?;
    let resolved =
        config::resolve(env.data_dir, config_env, Some(&stored)).map_err(ProjectError::Config)?;
    Ok(resolved.config.display.mask_secrets)
}

/// 为已选定的完整项目 ID 生成一次披露结果。只有 `reveal` 审计提交成功后才交还结果。
///
/// 锁内重验与普通读取相同的资格（`active` / `archived`），读取有效模式。闭包在审计写事务持有写锁期间，用真正的只读快照
/// 重验相关资料/代次，生成**有界**的本次结果与实际获准解遮的顶层条目数（无解遮项为 0）。布尔值是未应用 `--reveal` 时是否会遮挡。
/// 闭包不得发送数据或进度，不得做提示、终端输入或渲染；跨项目调用方须在各自项目内生成、记账，不得共用许可。
/// 库的打开沿用普通项目读入口的启动维护；本入口不给调用方会话、写事务或自选审计动作。
pub(crate) fn reveal<R>(
    env: &ProjectEnv<'_>,
    config_env: &EnvSource,
    id: &str,
    read: impl FnOnce(&Query<'_>, bool) -> Result<(R, u64), ProjectError>,
) -> Result<R, ProjectError> {
    let lock = LifecycleLock::acquire(env.data_dir, Duration::from_secs(30))?;
    let session = open_session_for_read(env, id)?;
    let db = &session.db;
    let result = db.write(OpSpec::new(AuditAction::Reveal, env.via).target(id), |tx| {
        // 配置修改也用生命周期锁。写事务已经 BEGIN IMMEDIATE，直到审计提交前都没有其他项目库写者。
        // 不把仍然挂在写连接上的 Tx::query_view 交给调用方；只读连接可见的是同一份已提交的数据。
        let masked = effective_mask(env, config_env, id)?;
        let (result, items) = db.read(|view| Ok(read(view, masked)))??;
        tx.set_detail(AuditDetail::new().count("items", items));
        Ok::<_, ProjectError>(result)
    });
    drop(lock);
    // 与普通写命令一致：检查点是尽力收尾，不替代本次已提交的披露事件。
    if let Some(signer) = &env.signer {
        let _ = audit::checkpoint_if_due(db, signer.as_ref(), env.via);
    }
    Ok(result?)
}

/// 测试：在一次性项目库里让追加披露事件失败，不影响开库与普通查询。
#[cfg(test)]
pub(crate) fn set_reveal_audit_failure_for_tests(db: &crate::infra::db::Db, fail: bool) {
    let sql = if fail {
        // xtask-allow(R1): 在测试库模拟审计追加失败，只在测试构建里注入触发器，不访问审计数据。
        "CREATE TRIGGER prj_test_fail_reveal BEFORE INSERT ON aud_event \
            WHEN NEW.action = 'reveal' BEGIN SELECT RAISE(ABORT, 'test audit failure'); END;"
    } else {
        "DROP TRIGGER prj_test_fail_reveal"
    };
    db.tamper_for_tests(sql).expect("设置披露审计故障");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infra::db::SqlErrorKind;
    use crate::modules::project::{ProjectState, set_state_for_tests};
    use crate::runtime::test_support::Env;

    // REQ: SEC-012
    // REQ: LOG-003
    #[test]
    fn sec_012_reveal_view_cannot_write_and_only_opens_readable_projects() {
        let env = Env::new();
        let engine = env.engine();
        let runtime = engine.runtime().expect("状态");
        let project = runtime.project_env();
        let id = &runtime.default_project_id;
        let db = crate::modules::project::open_project_db(&project, id).expect("项目库");
        db.tamper_for_tests("CREATE TABLE prj_reveal_probe(value INTEGER); INSERT INTO prj_reveal_probe VALUES (0);")
            .expect("只读视图探针");
        reveal(&project, engine.env(), id, |view, _| {
            assert!(LifecycleLock::try_acquire(project.data_dir)?.is_none());
            let error = view
                .query_i64("UPDATE prj_reveal_probe SET value = 1 RETURNING value", &[])
                .expect_err("披露视图不能写，即使语句会返回行");
            assert_eq!(error.kind(), SqlErrorKind::Misuse);
            Ok(((), 0))
        })
        .expect("只追加披露审计");
        assert!(
            LifecycleLock::try_acquire(project.data_dir)
                .expect("尝试取锁")
                .is_some()
        );

        // 模拟调用方已经选定 ID，结果交付前项目开始删除。
        set_state_for_tests(project.global, id, ProjectState::Deleting).expect("改状态");
        let error = reveal::<()>(&project, engine.env(), id, |_, _| {
            panic!("不应对正在删除的项目执行披露查询")
        })
        .expect_err("重验时必须失败");
        assert!(matches!(error, ProjectError::StateChanged));
    }
}
