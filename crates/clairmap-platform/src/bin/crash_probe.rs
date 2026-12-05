//! 崩溃探针：按参数应用加固级别，再以指定方式崩溃，供崩溃矩阵观察 WER 与核心转储的行为。
//!
//! 只在 `crash-probe` 特性下构建（`cargo build -p clairmap-platform --features crash-probe`），
//! 生产构建不含它（ADR-0026 第 7 条 c）。
//!
//! 用法：`crash_probe <级别> <方式> [--wait]`
//! - 级别：none | baseline | errmode | filter | full（后四个仅 Windows 有区别，Unix 只有 full 生效）
//! - 方式：exit0 | panic | av | abort | stack | ucrt_abort | failfast | verify | info | spawn-info
//! - `--wait`：先打印 READY，等 stdin 收到一行再执行（让测试先开始观察）。

use std::io::{BufRead, Write};

use clairmap_platform::harden::{Level, harden_at};

/// 无限递归：栈溢出（Windows 0xC00000FD，Unix SIGSEGV）。
#[allow(unconditional_recursion)]
fn recurse(depth: u64) -> u64 {
    let buffer = [depth as u8; 4096];
    std::hint::black_box(&buffer);
    recurse(depth + 1) + u64::from(buffer[0])
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let level = args.get(1).map(String::as_str).unwrap_or("full");
    let mode = args.get(2).map(String::as_str).unwrap_or("exit0");
    let wait = args.iter().any(|arg| arg == "--wait");

    match level {
        "none" => {}
        "baseline" => drop(harden_at(Level::Baseline)),
        "errmode" => drop(harden_at(Level::ErrorMode)),
        "filter" => drop(harden_at(Level::Filter)),
        "full" => drop(harden_at(Level::Full)),
        other => {
            eprintln!("未知级别 {other}");
            std::process::exit(64);
        }
    }

    // 金丝雀：运行时在堆上拼出的字符串（源码与镜像里没有完整字面量），
    // 供实验机上检查转储是否含进程内存（ADR-0026 第 7 条 d）。
    let canary: &'static str = Box::leak(
        ["CLAIRMAP-", "CANARY-", "7f3a91c2e5b4"]
            .concat()
            .into_boxed_str(),
    );
    std::hint::black_box(canary);

    if wait {
        println!("READY {}", std::process::id());
        std::io::stdout().flush().ok();
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line).ok();
    }

    match mode {
        "exit0" => {}
        "panic" => panic!("探针：普通 panic"),
        "abort" => std::process::abort(),
        "stack" => std::process::exit(i32::try_from(recurse(0) & 0x7f).unwrap_or(1)),
        "av" => access_violation(),
        "ucrt_abort" => ucrt_abort(),
        "failfast" => failfast(),
        "info" => info(),
        "spawn-info" => spawn_info(),
        "verify" => {
            let findings = clairmap_platform::verify_process_hardening();
            for finding in &findings {
                println!("{} {}", finding.code, finding.message);
            }
            println!("VERIFY findings={}", findings.len());
            std::process::exit(if findings.is_empty() { 0 } else { 2 });
        }
        other => {
            eprintln!("未知方式 {other}");
            std::process::exit(64);
        }
    }
}

#[cfg(windows)]
fn access_violation() -> ! {
    clairmap_platform::win::probe::access_violation()
}

#[cfg(unix)]
fn access_violation() -> ! {
    clairmap_platform::unix::probe::access_violation()
}

#[cfg(windows)]
fn ucrt_abort() {
    clairmap_platform::win::probe::crt_abort()
}

#[cfg(unix)]
fn ucrt_abort() {
    eprintln!("ucrt_abort 仅 Windows 有意义");
    std::process::exit(64);
}

#[cfg(windows)]
fn failfast() {
    clairmap_platform::win::probe::fast_fail()
}

#[cfg(unix)]
fn failfast() {
    eprintln!("failfast 仅 Windows 有意义");
    std::process::exit(64);
}

/// 打印转储相关状态：Windows 是从父进程继承来的错误模式，Unix 是 dumpable 与 RLIMIT_CORE。
fn info() {
    #[cfg(windows)]
    println!(
        "INHERITED_ERROR_MODE=0x{:X}",
        clairmap_platform::win::probe::error_mode()
    );
    #[cfg(unix)]
    println!("{}", clairmap_platform::unix::probe::info());
}

/// 验证子进程的继承规则：
/// Windows 的错误模式默认被继承，带 `CREATE_DEFAULT_ERROR_MODE` 才从系统默认开始；
/// Unix 的 dumpable 在 execve 后重置为 1，RLIMIT_CORE 则被继承（所以每个可执行文件必须各自加固）。
fn spawn_info() {
    let Ok(exe) = std::env::current_exe() else {
        eprintln!("取不到当前可执行文件路径");
        std::process::exit(1);
    };
    let mut inherit = std::process::Command::new(&exe);
    inherit.args(["none", "info"]);
    let Ok(output) = inherit.output() else {
        eprintln!("启动子进程失败");
        std::process::exit(1);
    };
    println!(
        "默认继承：{}",
        String::from_utf8_lossy(&output.stdout).trim()
    );
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_DEFAULT_ERROR_MODE: u32 = 0x0400_0000;
        let mut fresh = std::process::Command::new(&exe);
        fresh
            .args(["none", "info"])
            .creation_flags(CREATE_DEFAULT_ERROR_MODE);
        if let Ok(output) = fresh.output() {
            println!(
                "CREATE_DEFAULT_ERROR_MODE：{}",
                String::from_utf8_lossy(&output.stdout).trim()
            );
        }
    }
}
