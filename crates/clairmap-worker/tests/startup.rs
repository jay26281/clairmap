//! 起真进程跑 `clairmap-worker`，不经核心的沙箱启动：验证 worker 自己的启动序列与退出码（规范第 4.6、7.2、8.9 节）。
//!
//! 不在沙箱里时各平台的预期不同：Windows 的限制全靠核心在创建进程时施加，worker 自检必然不过，不发 `hello`；
//! Linux 的限制由 worker 自己施加（Landlock 与 seccomp），内核支持时它照样锁死自己、通过自检并发出 `hello`。

use std::process::{Command, Output, Stdio};

use clairmap_contracts::worker::{
    FrameHeader, FrameKind, Hello, MAX_FRAME_BYTES, NetCheck, WORKER_PROTOCOL_VERSION, WorkerKind,
    exit_code,
};

/// 与核心一样用管道启动。`output` 会关闭输入管道的写端，再收集输出与退出状态。
fn run_worker(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_clairmap-worker"))
        .args(args)
        .env_clear()
        .stdin(Stdio::piped())
        .output()
        .expect("运行 clairmap-worker")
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
    if output.stdout.is_empty() {
        assert!(exit_code::is_self_check(code), "自检退出码 {code}");
    } else {
        assert!(
            cfg!(target_os = "linux"),
            "这个平台不在沙箱里时不该发 hello"
        );
        let (header, payload) = output
            .stdout
            .split_at_checked(FrameHeader::LEN)
            .expect("完整的 hello 帧头");
        let frame = FrameHeader::decode(header.try_into().unwrap(), MAX_FRAME_BYTES)
            .expect("合规的 hello 帧头");
        assert_eq!(frame.kind, FrameKind::Hello);
        assert_eq!(payload.len(), frame.len as usize);
        let hello: Hello = serde_json::from_slice(payload).expect("合规的 hello 载荷");
        assert_eq!(hello.protocol, WORKER_PROTOCOL_VERSION);
        assert_eq!(hello.worker_kind, WorkerKind::Selfcheck);
        assert!(hello.locked);
        assert_eq!(hello.net_check, NetCheck::SocketDenied);
        assert!(
            code == 0,
            "已发出 hello，标准输入在帧边界关闭，会话退出码 {code}"
        );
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
