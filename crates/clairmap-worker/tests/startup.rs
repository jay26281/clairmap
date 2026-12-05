//! 起真进程跑 `clairmap-worker`，不经核心的沙箱启动：验证 worker 自己的启动序列与退出码（规范第 4.6、7.2、8.9 节）。
//!
//! 不在沙箱里时各平台的预期不同：Windows 的限制全靠核心在创建进程时施加，worker 自检必然不过，不发 `hello`；
//! Linux 的限制由 worker 自己施加（Landlock 与 seccomp），内核支持时它照样锁死自己、通过自检并发出 `hello`。

use std::io::Read;
use std::process::{Command, Output, Stdio};

use clairmap_contracts::worker::{WORKER_PROTOCOL_VERSION, exit_code};

/// 起一个 worker：空环境、标准输入为空，收集标准输出与标准错误。
fn run_worker(args: &[&str]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_clairmap-worker"))
        .args(args)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("启动 clairmap-worker");
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    child
        .stdout
        .take()
        .expect("标准输出")
        .read_to_end(&mut stdout)
        .expect("读标准输出");
    child
        .stderr
        .take()
        .expect("标准错误")
        .read_to_end(&mut stderr)
        .expect("读标准错误");
    let status = child.wait().expect("等待 clairmap-worker");
    Output {
        status,
        stdout,
        stderr,
    }
}

#[test]
fn sbx_001_worker_outside_a_sandbox_never_says_hello_unless_it_locked_itself() {
    let version = WORKER_PROTOCOL_VERSION.to_string();
    let output = run_worker(&["selfcheck", &version]);
    assert!(
        output.stderr.is_empty(),
        "标准错误应为空：{} 字节",
        output.stderr.len()
    );
    let code = output.status.code().expect("以退出码结束，不是被信号终止");
    if code == 0 {
        // 只有 Linux 的 worker 能自己锁死：自检全过才发 `hello`，标准输入在帧边界结束后以 0 退出。
        #[cfg(not(target_os = "linux"))]
        panic!("这个平台不在沙箱里时不该发 hello");
        #[cfg(target_os = "linux")]
        assert!(!output.stdout.is_empty(), "以 0 退出时应已发出 hello");
    } else {
        assert!(
            output.stdout.is_empty(),
            "自检不过时标准输出应为空：{} 字节",
            output.stdout.len()
        );
        assert!(exit_code::is_self_check(code), "退出码 {code}");
    }
    if cfg!(windows) {
        // 不在沙箱里：要么继承到了三根标准句柄之外的句柄（句柄自检），要么网络没有被拦（网络自检）。
        assert!(
            code == exit_code::FD_CHECK_FAILED || code == exit_code::NET_CHECK_FAILED,
            "退出码 {code}"
        );
    }
}

#[test]
fn sbx_001_worker_rejects_bad_fixed_arguments_without_output() {
    let version = WORKER_PROTOCOL_VERSION.to_string();
    for args in [
        vec![],
        vec!["selfcheck"],
        vec!["selfcheck", "999999"],
        vec!["no_such_kind", version.as_str()],
        vec!["selfcheck", version.as_str(), "--extra"],
    ] {
        let output = run_worker(&args);
        assert!(output.stdout.is_empty(), "{args:?}");
        assert!(output.stderr.is_empty(), "{args:?}");
        assert_eq!(
            output.status.code(),
            Some(exit_code::ARGS_INVALID),
            "{args:?}"
        );
    }
}
