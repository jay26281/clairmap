//! 进程加固的集成测试（SEC-008、PLT-011）。
//!
//! - 常规测试：在独立子进程里加固并读回状态（子进程就是本测试程序自己，用环境变量选择行为），
//!   不改变测试进程自身的异常处理；
//! - 崩溃矩阵见 `wer_matrix.rs`（`#[ignore]`，需要 `crash-probe` 特性，只在 Windows）。

use std::process::{Command, Stdio};

use clairmap_platform::{
    Severity, check_crash_dump_config, harden_process, has_error, verify_process_hardening,
};

const CHILD_MODE: &str = "CLAIRMAP_PLATFORM_TEST_CHILD_MODE";

/// 子进程入口：不设环境变量时什么也不做（正常的测试运行里它是个空测试）。
/// 父测试用 `current_exe --exact child_entry --nocapture` 再次启动本程序并设置 `CHILD_MODE`。
#[test]
fn child_entry() {
    let Ok(mode) = std::env::var(CHILD_MODE) else {
        return;
    };
    // 测试框架在 `--nocapture` 下会先输出 `test child_entry ... ` 而不换行，先换行才能让后面的行独立成行。
    println!();
    match mode.as_str() {
        "unhardened" => {}
        "hardened" => {
            let report = harden_process();
            println!("REPORT ok={}", report.all_ok());
        }
        other => panic!("未知子进程模式 {other}"),
    }
    let findings = verify_process_hardening();
    for finding in &findings {
        println!("FINDING {} {:?}", finding.code, finding.severity);
    }
    println!("VERIFY findings={}", findings.len());
}

/// 在子进程里运行 `child_entry`，返回它打印的 `FINDING` 编码与 `REPORT` / `VERIFY` 行。
fn run_child(mode: &str) -> Vec<String> {
    let exe = std::env::current_exe().expect("当前可执行文件");
    let output = Command::new(exe)
        .args(["--exact", "child_entry", "--nocapture", "--test-threads=1"])
        .env(CHILD_MODE, mode)
        .stdin(Stdio::null())
        .output()
        .expect("启动子进程");
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        output.status.success(),
        "子进程失败：{text}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    text.lines()
        .filter(|line| {
            line.starts_with("FINDING ")
                || line.starts_with("REPORT ")
                || line.starts_with("VERIFY ")
        })
        .map(str::to_string)
        .collect()
}

// REQ: SEC-008
#[test]
fn sec_008_hardened_process_passes_self_verification() {
    let lines = run_child("hardened");
    assert!(lines.contains(&"REPORT ok=true".to_string()), "{lines:?}");
    assert!(
        lines.contains(&"VERIFY findings=0".to_string()),
        "加固后读回应无缺失：{lines:?}"
    );
}

#[test]
fn sec_008_unhardened_process_fails_self_verification() {
    // 对照：没加固的进程，读回必须报缺失，证明读回不是恒真。
    let lines = run_child("unhardened");
    let joined = lines.join("\n");
    #[cfg(windows)]
    {
        // 错误模式会从父进程继承，所以这里不一定缺 HARDEN_ERROR_MODE；WER 标志与过滤器一定缺。
        assert!(joined.contains("FINDING HARDEN_WER_FLAGS"), "{joined}");
        assert!(joined.contains("FINDING HARDEN_FILTER_MISSING"), "{joined}");
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    assert!(joined.contains("FINDING HARDEN_DUMPABLE"), "{joined}");
    #[cfg(not(any(windows, target_os = "linux", target_os = "android")))]
    {
        // macOS 的 RLIMIT_CORE 默认值取决于启动环境，没有可靠的“未加固”判据，只确认读回能运行。
        assert!(joined.contains("VERIFY findings="), "{joined}");
    }
}

#[test]
fn sec_008_hardening_is_idempotent_and_never_regresses_a_hardened_process() {
    let first = harden_process();
    let second = harden_process();
    assert!(first.all_ok(), "{first:?}");
    assert!(second.all_ok(), "{second:?}");
    assert_eq!(first.failed().count(), 0);
    // 本测试进程也已加固：读回应无 Error 级缺失。
    let errors: Vec<_> = verify_process_hardening()
        .into_iter()
        .filter(|finding| finding.severity == Severity::Error)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
    assert!(!has_error(&verify_process_hardening()));
}

#[cfg(windows)]
mod windows {
    use clairmap_platform::eval::{
        SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SEM_NOOPENFILEERRORBOX, WER_FLAG_NOHEAP,
    };
    use clairmap_platform::win;

    use super::*;

    // REQ: SEC-008
    #[test]
    fn sec_008_harden_process_sets_error_mode_wer_flags_and_filter() {
        let report = harden_process();
        assert!(report.all_ok(), "{report:?}");
        let names: Vec<&str> = report.steps.iter().map(|step| step.name).collect();
        assert_eq!(names, ["wer_flags", "error_mode", "unhandled_filter"]);

        let state = win::hardening_state();
        let required = SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX;
        assert_eq!(
            state.error_mode & required,
            required,
            "SetErrorMode 标志读回：0x{:X}",
            state.error_mode
        );
        let wer_flags = state.wer_flags.expect("WerGetFlags 应成功");
        assert_ne!(wer_flags & WER_FLAG_NOHEAP, 0, "WER 标志：0x{wer_flags:X}");
        assert!(state.own_filter_installed, "终止型过滤器应已安装");
    }

    #[test]
    fn sec_008_harden_keeps_inherited_error_mode_bits() {
        // 错误模式是“原值 | 标志”：已有的位不得被清掉。
        let before = win::hardening_state().error_mode;
        drop(harden_process());
        let after = win::hardening_state().error_mode;
        assert_eq!(after & before, before, "0x{before:X} -> 0x{after:X}");
    }

    // 以下用 HKCU 下的私有测试键验证 LocalDumps 读取逻辑，不碰 HKLM；用 reg.exe 写入与清理（测试辅助）。
    struct RegGuard(String);

    impl RegGuard {
        fn new() -> Self {
            Self(format!(
                r"Software\clairmap-platform-test-{}",
                std::process::id()
            ))
        }

        fn full(&self, sub: &str) -> String {
            format!(r"HKCU\{}\{sub}", self.0)
        }

        fn set_dump_type(&self, sub: &str, value: u32) {
            let status = Command::new("reg")
                .args(["add", &self.full(sub), "/v", "DumpType", "/t", "REG_DWORD"])
                .args(["/d", &value.to_string(), "/f"])
                .output()
                .expect("运行 reg.exe")
                .status;
            assert!(status.success(), "reg add 失败");
        }
    }

    impl Drop for RegGuard {
        fn drop(&mut self) {
            let _ = Command::new("reg")
                .args(["delete", &format!(r"HKCU\{}", self.0), "/f"])
                .output();
        }
    }

    // REQ: PLT-011
    #[test]
    fn plt_011_local_dumps_probe_reads_dword_and_per_app_override() {
        use clairmap_platform::eval::LocalDumpsConfig;
        use windows_sys::Win32::System::Registry::HKEY_CURRENT_USER;

        let guard = RegGuard::new();
        let read = || {
            win::local_dumps_in(HKEY_CURRENT_USER, &guard.0, "clairmap.exe").expect("读取注册表")
        };
        assert_eq!(read(), None, "未配置");
        guard.set_dump_type("LocalDumps", 2);
        assert_eq!(
            read(),
            Some(LocalDumpsConfig {
                dump_type: 2,
                per_app: false
            })
        );
        guard.set_dump_type(r"LocalDumps\clairmap.exe", 1);
        assert_eq!(
            read(),
            Some(LocalDumpsConfig {
                dump_type: 1,
                per_app: true
            }),
            "针对本程序的配置优先"
        );
        // 其他程序名的单独配置不影响本程序：回到全局配置。
        assert_eq!(
            win::local_dumps_in(HKEY_CURRENT_USER, &guard.0, "other.exe")
                .expect("读取注册表")
                .map(|config| config.per_app),
            Some(false)
        );
    }

    #[test]
    fn plt_011_machine_crash_dump_config_probe_is_read_only_and_well_formed() {
        // 只读 HKLM：本机未配置时为空；配置过则带编码与修复建议。
        let findings = check_crash_dump_config();
        for finding in &findings {
            assert_eq!(finding.code, "WER_LOCAL_DUMPS");
            assert_eq!(finding.severity, Severity::Warning);
            assert!(finding.fix.is_some());
        }
        println!("本机 LocalDumps 检测结果：{findings:?}");
    }
}

#[cfg(unix)]
mod unix {
    use clairmap_platform::unix;

    use super::*;

    // REQ: SEC-008
    #[test]
    fn sec_008_harden_process_zeroes_core_limit_and_clears_dumpable() {
        let report = harden_process();
        assert!(report.all_ok(), "{report:?}");
        let state = unix::hardening_state();
        assert!(state.core_limit_is_zero, "RLIMIT_CORE 应为 0");
        #[cfg(any(target_os = "linux", target_os = "android"))]
        assert_eq!(state.dumpable, Some(false), "PR_GET_DUMPABLE 应为 0");
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        assert_eq!(state.dumpable, None);
    }

    #[test]
    fn plt_011_crash_dump_config_probe_has_nothing_to_report_on_unix() {
        assert!(check_crash_dump_config().is_empty());
    }
}
