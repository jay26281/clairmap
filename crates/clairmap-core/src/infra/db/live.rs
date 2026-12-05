//! 测试：统计同时打开着的项目库句柄（LOG-007 的 `log query --all` 同时只开一个项目库，ADR-0033 第 3 节）。
//!
//! 计数挂在打开项目库的唯一底层入口上：读写的 [`Db`](super::Db) 与只读的 [`ReadOnlyDb`](super::ReadOnlyDb) 打开项目库时
//! 各计入一个句柄，句柄释放（连同它的连接关闭）时减去。所以不论经哪个公开接口（`open_project_db`、`open_project_db_read_only`、
//! 项目会话）打开、在哪一层持有，同时开着的项目库都数得到，不只是某个函数内部的那一段。
//!
//! 计数归属于**创建句柄的线程**（每个测试一个线程，并行的测试互不干扰）；句柄在别的线程释放时减的仍是创建它的那个线程的计数。

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::DbKind;

/// 一个线程的计数：此刻打开着的项目库句柄数，与自上次取走以来的最大值。
#[derive(Debug, Default)]
struct Counter {
    open: AtomicUsize,
    max: AtomicUsize,
}

thread_local! {
    static COUNTER: Arc<Counter> = Arc::new(Counter::default());
}

/// 一个打开着的项目库句柄（全局库不计）。
#[derive(Debug)]
pub(crate) struct LiveHandle(Option<Arc<Counter>>);

impl LiveHandle {
    /// 打开一个库时调用：项目库计入当前线程，全局库什么也不做。
    pub(crate) fn enter(kind: &DbKind) -> Self {
        if kind.project_id().is_none() {
            return Self(None);
        }
        let counter = COUNTER.with(Arc::clone);
        let now = counter.open.fetch_add(1, Ordering::SeqCst) + 1;
        counter.max.fetch_max(now, Ordering::SeqCst);
        Self(Some(counter))
    }
}

impl Drop for LiveHandle {
    fn drop(&mut self) {
        if let Some(counter) = &self.0 {
            counter.open.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// 当前线程自上次调用以来同时打开着的项目库句柄数的最大值；调用后从此刻打开着的个数重新算起。
pub(crate) fn take_max_open_project_dbs() -> usize {
    COUNTER.with(|counter| {
        let open = counter.open.load(Ordering::SeqCst);
        counter.max.swap(open, Ordering::SeqCst)
    })
}
