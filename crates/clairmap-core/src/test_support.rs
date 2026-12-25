//! 只供测试的接口（本 crate 的 `cfg(test)`，或适配层在开发依赖里启用的 `test-support` 特性；发布构建里没有它）。
//!
//! 适配层只能经核心的公开接口工作（PLT-001），不直接依赖 `clairmap-platform`；它的测试要模拟“密钥目录在不能限制访问的位置上”
//! （FAT32、exFAT、NFS、SMB 等，ADR-0033 的补充，2026-12-02）时经这里固定文件系统的判定。

use std::path::Path;

use clairmap_platform::AccessControl;
use clairmap_platform::volume::test_hooks;

mod relaxed_locate;
pub use crate::modules::llm::test_http::{
    Answer as ModelFixtureResponse, FakeServer as LoopbackModel, Seen as ModelFixtureRequest,
};
pub use relaxed_locate::{prepend_test_block_space, publish_relaxed_mentions};

/// 为命令行测试写入升级后来源未知的虚构人名。
#[cfg(feature = "test-support")]
pub fn seed_unknown_model_dictionary(engine: &crate::Engine, terms: &[&str]) {
    use clairmap_contracts::{audit::AuditAction, ontology::EntityType};

    use crate::infra::db::OpSpec;
    use crate::modules::{extract, project};

    let runtime = engine.runtime().expect("打开测试运行时");
    let env = runtime.project_env();
    let session =
        project::open_session_for_write(&env, &runtime.default_project_id).expect("打开测试项目");
    let added = session
        .db
        .write(OpSpec::new(AuditAction::LlmQueueChange, env.via), |tx| {
            extract::collect_model_dictionary_fixture(
                tx,
                "",
                terms.iter().map(|word| (EntityType::Person, *word)),
            )
        })
        .expect("写入来源未知的测试词条");
    assert_eq!(added, terms.len());
}

/// 让适配层测试用同一份合成笔记提供已知来源并检查抽取命中。
#[cfg(feature = "test-support")]
pub fn seed_model_dictionary_source(
    engine: &crate::Engine,
    document_id: &str,
    text: &str,
    known: &str,
) {
    use clairmap_contracts::{audit::AuditAction, ontology::EntityType};

    use crate::infra::db::{OpSpec, SqlError};
    use crate::modules::{extract, parse, project};

    let runtime = engine.runtime().expect("打开测试运行时");
    let env = runtime.project_env();
    let session =
        project::open_session_for_write(&env, &runtime.default_project_id).expect("打开测试项目");
    session
        .db
        .write(OpSpec::new(AuditAction::LlmQueueChange, env.via), |tx| {
            parse::seed_stable_current_text(tx, document_id, &[("paragraph", None, text, None)])?;
            extract::collect_model_dictionary_fixture(
                tx,
                document_id,
                [(EntityType::Person, known)],
            )?;
            Ok::<_, SqlError>(())
        })
        .expect("写入虚构来源及测试内容");
}

/// 给测试笔记提交解析夹具，使图谱测试可以独立于 worker。
pub fn stage_graph_fixture_note(engine: &crate::Engine, document: &str, text: &str) {
    crate::modules::graph::stage_fixture_note(engine, document, text);
}

/// 把一份资料已有的命中判断改写成旧版提示（修订 2）留下的样子，用来测升级。返回改写的条数。
pub fn age_hit_judgements(engine: &crate::Engine, document: &str) -> usize {
    use crate::infra::db::OpSpec;
    use crate::modules::{extract, project};

    let runtime = engine.runtime().expect("打开测试运行时");
    let env = runtime.project_env();
    let session =
        project::open_session_for_write(&env, &runtime.default_project_id).expect("打开测试项目");
    let words = runtime
        .global
        .read(extract::required_words)
        .expect("规则的必需词");
    session
        .db
        .write(
            OpSpec::new(
                clairmap_contracts::audit::AuditAction::LlmQueueChange,
                env.via,
            ),
            |tx| extract::age_judgements_for_test(tx, document, &words),
        )
        .expect("改写判断缓存")
}

/// 守卫：存活期间，当前线程看到的 `root` 及其下面的路径所在的文件系统一律是“确知没有访问控制”（按 vfat 处理）；
/// 释放时恢复。只对当前线程、只对按路径的判定生效（Unix 上按句柄的判定不受影响）。
#[must_use = "守卫一释放，判定就恢复"]
pub struct ForcedAccessControl(test_hooks::Forced);

/// 让 `root` 及其下面的路径看起来在不能限制访问的文件系统上（见 [`ForcedAccessControl`]）。`root` 不必已经存在。
pub fn force_no_access_control_under(root: &Path) -> ForcedAccessControl {
    ForcedAccessControl(test_hooks::force_under(
        root,
        AccessControl::Absent("vfat / msdos"),
    ))
}

thread_local! {
    static CROSS_PROJECT_SEARCH_DEADLINE: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// 测试在当前线程覆盖跨项目检索的时间预算，保留行数与字节预算。
pub fn without_cross_project_search_deadline<T>(run: impl FnOnce() -> T) -> T {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            CROSS_PROJECT_SEARCH_DEADLINE.set(self.0);
        }
    }
    let _reset = Reset(CROSS_PROJECT_SEARCH_DEADLINE.replace(false));
    run()
}

pub(crate) fn cross_project_search_deadline_enabled() -> bool {
    CROSS_PROJECT_SEARCH_DEADLINE.get()
}

/// 仅在当前线程缩短问答单次请求“没数据就断”的时限，测试不用真等 60 秒。
#[cfg(test)]
pub(crate) enum IdleLimit {}

#[cfg(test)]
thread_local! {
    static IDLE_LIMIT: std::cell::Cell<Option<std::time::Duration>> =
        const { std::cell::Cell::new(None) };
}

#[cfg(test)]
impl IdleLimit {
    pub(crate) fn with<T>(limit: std::time::Duration, run: impl FnOnce() -> T) -> T {
        struct Reset(Option<std::time::Duration>);
        impl Drop for Reset {
            fn drop(&mut self) {
                IDLE_LIMIT.set(self.0);
            }
        }
        let _reset = Reset(IDLE_LIMIT.replace(Some(limit)));
        run()
    }

    pub(crate) fn current() -> Option<std::time::Duration> {
        IDLE_LIMIT.get()
    }
}

/// 仅在当前线程让问答把一轮当作已经过了这么久，测试整轮时限不用真等。
#[cfg(test)]
pub(crate) enum TurnElapsed {}

#[cfg(test)]
thread_local! {
    static TURN_ELAPSED: std::cell::Cell<std::time::Duration> =
        const { std::cell::Cell::new(std::time::Duration::ZERO) };
}

#[cfg(test)]
impl TurnElapsed {
    pub(crate) fn with<T>(elapsed: std::time::Duration, run: impl FnOnce() -> T) -> T {
        struct Reset(std::time::Duration);
        impl Drop for Reset {
            fn drop(&mut self) {
                TURN_ELAPSED.set(self.0);
            }
        }
        let _reset = Reset(TURN_ELAPSED.replace(elapsed));
        run()
    }

    pub(crate) fn current() -> std::time::Duration {
        TURN_ELAPSED.get()
    }
}

#[cfg(test)]
#[derive(Clone, Copy)]
pub(crate) enum ReadDeadline {
    Unbounded,
    Expired,
    /// 只让追问读历史的期限已过，别的读取不设期限。
    HistoryExpired,
}

#[cfg(test)]
thread_local! {
    static READ_DEADLINE: std::cell::Cell<Option<ReadDeadline>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
impl ReadDeadline {
    /// 仅在当前线程覆盖索引扫描和问答快照的时间期限。
    pub(crate) fn with<T>(self, run: impl FnOnce() -> T) -> T {
        struct Reset(Option<ReadDeadline>);
        impl Drop for Reset {
            fn drop(&mut self) {
                READ_DEADLINE.set(self.0);
            }
        }
        let _reset = Reset(READ_DEADLINE.replace(Some(self)));
        run()
    }
}

/// 追问读历史用的期限。
#[cfg(test)]
pub(crate) fn history_deadline(deadline: std::time::Instant) -> Option<std::time::Instant> {
    match READ_DEADLINE.get() {
        Some(ReadDeadline::HistoryExpired) => Some(std::time::Instant::now()),
        _ => read_deadline(deadline),
    }
}

#[cfg(test)]
pub(crate) fn read_deadline(deadline: std::time::Instant) -> Option<std::time::Instant> {
    match READ_DEADLINE.get() {
        None => Some(deadline),
        Some(ReadDeadline::Unbounded | ReadDeadline::HistoryExpired) => None,
        Some(ReadDeadline::Expired) => Some(std::time::Instant::now()),
    }
}
