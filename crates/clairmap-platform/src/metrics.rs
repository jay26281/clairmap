//! 子进程的峰值内存（NFR-001、NFR-002 的基准用，设计第 12 节）：`cargo xtask bench-import` 用它测
//! 被驱动的 `clairmap import` 进程的峰值常驻内存，不需要仅为基准引入环境变量或专用探针。

use std::io;
use std::process::{Child, ExitStatus};

/// 等待子进程退出，返回（退出状态，峰值内存字节数）。
///
/// - Windows：`Child::wait` 之后用子进程句柄调 `GetProcessMemoryInfo`，取 `PeakWorkingSetSize`（峰值工作集）。
/// - Unix：`wait4` 的 `rusage.ru_maxrss`（Linux 为 KiB、macOS 为字节，这里统一换算成字节）；
///   `wait4` 回收了子进程，调用之后不要再对同一个 `Child` 调 `wait` 或 `try_wait`。
///
/// 先关闭子进程的标准输入。取不到峰值内存时第二项为 `None`，不算错误。
///
/// 本函数只等待、不创建子进程；调用方创建子进程时应持有进程内共用的创建锁 [`crate::sandbox::spawn_guard`]
/// （本模块的测试即如此）。
pub fn child_peak_memory(child: &mut Child) -> io::Result<(ExitStatus, Option<u64>)> {
    #[cfg(windows)]
    {
        drop(child.stdin.take());
        let status = child.wait()?;
        let peak = crate::win::process_peak_working_set(child).ok();
        Ok((status, peak))
    }
    #[cfg(unix)]
    {
        crate::unix::wait_with_peak_memory(child)
    }
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    fn quick_child(exit_code: i32) -> Child {
        let _guard = crate::sandbox::spawn_guard();
        #[cfg(windows)]
        {
            Command::new("cmd")
                .args(["/C", &format!("exit {exit_code}")])
                .spawn()
                .expect("启动 cmd")
        }
        #[cfg(unix)]
        {
            Command::new("sh")
                .args(["-c", &format!("exit {exit_code}")])
                .spawn()
                .expect("启动 sh")
        }
    }

    // REQ: NFR-002
    #[test]
    fn nfr_002_child_peak_memory_reports_exit_status_and_a_positive_peak() {
        let mut child = quick_child(3);
        let (status, peak) = child_peak_memory(&mut child).expect("等待子进程");
        assert_eq!(status.code(), Some(3));
        let peak = peak.expect("应当取得峰值内存");
        // 一个 shell 进程的峰值内存在几百 KiB 到几十 MiB 之间；上界宽松，只防单位换算错 1000 倍。
        assert!(
            (100 * 1024..4 * 1024 * 1024 * 1024).contains(&peak),
            "峰值内存 {peak} 字节不在合理范围"
        );
    }

    #[test]
    fn nfr_002_child_peak_memory_reports_success_status() {
        let mut child = quick_child(0);
        let (status, _) = child_peak_memory(&mut child).expect("等待子进程");
        assert!(status.success());
    }
}
