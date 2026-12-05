//! 线程的记账（规范第 4.6 节第 2、3 步）：锁死之前不得创建任何线程，发 `hello` 之前建过线程就不发 `hello`。
//!
//! 正式代码在锁死之前从不创建线程；只有测试种类（如 `test_thread_before_lock`）经 [`spawn_parked`] 建线程，所以这里的
//! 计数就是本进程代码在锁死前建过的线程数。`image` 种类的 OCR 线程池（ADR-0037 D74 第 2 点）在锁死之后、处理第一个任务时
//! 才建，不经这里记账（那时已经发过 `hello`，这道检查早已做完）。它是 worker 自己的一道检查：
//! - Linux 上真正的把关是平台层 `lock_down` 读 `/proc/self/status` 的 `Threads`（L1 实现），它也看得到运行库建的线程；
//! - Windows 上平台层目前没有线程数的读回（门面里没有这个函数），在补上之前只有这道记账检查。

use std::sync::atomic::{AtomicU32, Ordering};

static SPAWNED: AtomicU32 = AtomicU32::new(0);

/// 本进程代码建过的线程数（不含主线程）。
pub(crate) fn spawned() -> u32 {
    SPAWNED.load(Ordering::SeqCst)
}

/// 测试种类：建一个永远停着的线程（先记账再创建）。
#[cfg(feature = "test-kinds")]
pub(crate) fn spawn_parked() {
    SPAWNED.fetch_add(1, Ordering::SeqCst);
    std::thread::spawn(|| {
        loop {
            std::thread::park();
        }
    });
}
