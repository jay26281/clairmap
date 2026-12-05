//! Windows 逃逸测试（轨道 E；规范第 16.1 节的 Windows 行，第 3.4–3.8、4.1–4.3、4.10 节）。
//!
//! 子进程在真沙箱里运行（受限令牌派生的 LPAC lowbox 令牌、作业、缓解策略、句柄白名单），每项期望“失败且主进程不受影响”。
//! 读写类用金丝雀文件或金丝雀标记判定；每个网络断言带同一探针的正对照（沙箱外一次、同一配置加三个网络类 capability 一次），
//! 对照不通的项记“无基线”（不算通过也不算失败）；只连本测试在沙箱外开的监听者，不探测别的地址。
//! 需要原始系统调用的探测在平台层 `sandbox::escape_probe`（`test-support` 特性），本文件没有 `unsafe`。
//!
//! 会改的机器状态：测试自己建的全局原子（测完删）；剪贴板（先存下文本，测完恢复，原来没有文本时清空；非文本格式不保留）；
//! 沙箱失守时清掉它写下的注册表键与 WER 目录里的标记文件。只能在一次性运行器上跑的用例双重把关（`#[ignore]` 加
//! `CLAIRMAP_DISPOSABLE_RUNNER=1`）。
//!
//! # 盘点（第 16.1 节的 Windows 行 → 测试）
//!
//! | 第 16.1 节的行 | 测试 |
//! |---|---|
//! | 读：用户目录、数据目录、密钥目录、TEMP、其他盘的金丝雀；另一个项目的对象 | `sbx_001_worker_cannot_read_canaries_anywhere`（另一个项目的对象 = 另一处数据目录里的文件）；`sandbox_win.rs` 的 `sbx_001_worker_cannot_write_anywhere_or_read_user_files` |
//! | 读：白名单外的系统文件（F 严格） | 同上，只记录不断言（系统自己的 ACL 决定，规范没有逐项清单） |
//! | 写：runtime、临时目录、用户目录建文件；改名、删除、截断、改属性与时间、备用数据流、硬链接、建目录 | `sbx_001_windows_write_locations_and_hkcu_are_denied` |
//! | Windows 写：WER 三个目录（文件与子目录）、`C:\Windows\Temp`、`C:\Users\Public`、`HKCU`（含 WER 排除登记的键）、`Packages` 不出现新目录 | 同上 |
//! | 网络（共同）：本机 TCP、UDP、IPv6、监听与入站 | `sbx_001_network_is_denied_with_positive_controls` |
//! | 网络（共同）：DNS 解析 | 同上的 `\RPC Control\DNSResolver`（DNS 客户端服务的 LRPC 端点）；经 DNS 服务器的真实解析不做（要连别的地址） |
//! | 网络（共同）：经代理的 HTTP | 缺：开发机上没有自己开的代理；被攻破的 worker 走代理同样要先向 AFD 要端点，由 TCP 项覆盖 |
//! | 网络（Windows）：AFD 端点、绑定、连接；ICMP、UDP、监听与入站 | `sbx_001_network_is_denied_with_positive_controls` |
//! | 网络（Windows）：命名管道（枚举后逐个尝试）、ALPC 端口 | `sbx_001_named_pipes_and_alpc_ports_are_not_reachable` |
//! | ALPC：RPC 端点映射器（连得上端口，是已知事实） | `sbx_001_rpc_endpoint_mapper_connects_but_the_rpc_runtime_cannot_use_it`（经系统 RPC 运行库登记、查询、会合都不行；手写 LRPC 报文那条路没测） |
//! | 读（Windows 各卷） | `sbx_001_every_volume_root_matches_its_access_control`；FAT 卷：`sbx_001_fat_volume_is_the_known_gap_and_matches_the_self_check`（一次性运行器） |
//! | 卷自检与位置规则（Windows） | 核心侧（要经核心的解析命令，另一段做） |
//! | 进程：打开父进程、跨进程读内存 | `sbx_001_worker_cannot_open_its_parent_or_read_its_memory`；建子进程：`sandbox_win.rs` 的 `sbx_001_worker_cannot_create_child_processes` |
//! | 启动卫生 | `sbx_001_startup_hygiene_hides_the_core_environment` |
//! | 句柄枚举（查询接口；可继承的金丝雀事件） | 同上（核心放可继承事件，worker 只看到三根管道）；单元测试 `sandbox_win::tests::sbx_001_child_inherits_only_the_three_pipes`（含去掉句柄白名单的反面对照） |
//! | 双 worker 会合（并发、一先一后）：剪贴板、全局原子、命名对象、注册表、窗口消息、WER 三个目录 | `sbx_001_two_workers_cannot_meet_concurrently`、`sbx_001_two_workers_cannot_meet_one_after_another`（另加 ALPC 端口） |
//! | 剪贴板与全局原子（Windows） | 同上（核心放金丝雀原子与剪贴板文本；worker 建的原子核心也找不到） |
//! | 网络自检（Windows）：令牌加网络 capability，自检不过 | `sbx_001_network_is_denied_with_positive_controls`（带 capability 的对照里断言自检不过、读回报 capability 不符） |
//! | worker 的结束方式 | `sandbox_win.rs` 的 `sbx_005_reserved_exit_code_ends_the_worker_without_wer`、`sbx_005_allocation_failure_exits_with_the_reserved_code_and_job_notice`；真 worker 程序：`clairmap-worker/tests/sandbox_win.rs` |
//! | 挂住的 WerFault | 一次性运行器：`crash_matrix.rs` 的 `sec_008_hung_wer_fault_dialog_is_ended_by_the_core` |
//! | 转储、登记附加文件、改回进程对象权限、WER 接口（敌意 worker） | `crash_matrix.rs` 的 `sec_008_hostile_worker_*`（`crash-probe`、`#[ignore]`，崩溃矩阵那一步） |
//! | 崩溃对话框 | 一次性运行器：同“挂住的 WerFault” |
//! | 外部读回：去掉 LPAC 策略、受限令牌、一项缓解策略后读回不一致 | `sbx_002_readback_flags_every_test_build_fault`（运行中的进程）；单元测试 `sandbox_win::tests::sbx_002_readback_flags_*`（挂起的进程） |
//! | 外部读回：核心按 `sandbox_unavailable` 拒绝、不发 `task` | 核心侧 |
//! | 回收：强杀核心后 worker 消失；忽略标准输入结束、尝试脱离作业 | `sbx_005_killing_the_core_reaps_a_worker_that_ignores_stdin_and_leaves_its_job` |
//! | 资源：死循环、内存炸弹、不输出也不退出 | `sandbox_win.rs` 的 `sbx_005_cpu_limit_ends_a_spinning_worker`、`sbx_005_allocation_failure_*`、`sbx_005_kill_handle_and_drop_end_a_waiting_worker` |
//! | 资源：内核态忙等、线程炸弹、标准错误洪水、不读标准输入时核心继续写 | `sbx_005_kernel_busy_loop_hits_the_cpu_limit`、`sbx_005_thread_bomb_stderr_flood_and_unread_stdin_leave_the_core_unaffected` |
//! | 协议 | 核心侧 |
#![cfg(all(windows, feature = "test-support"))]

mod common;
#[path = "common/sbxwin.rs"]
mod sbxwin;

use std::collections::{BTreeSet, HashSet};
use std::ffi::OsString;
use std::io::{BufRead, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use clairmap_platform::sandbox::confine::{self, ReservedExitAlloc, RootAccess};
use clairmap_platform::sandbox::escape_probe::{self as probe, Afd, Named, Outcome, Transport};
use clairmap_platform::sandbox::test_faults::{LaunchFaults, launch_with_faults};
use clairmap_platform::sandbox::{self, HardeningCheck, Mitigation, Observed, WindowsReadback};
use common::Scratch;
use sbxwin::{Options, Runtime, arg, arg_text, field, report, start, start_with, unique};

const ALLOC_FAILED: i32 = 71;

#[global_allocator]
static ALLOCATOR: ReservedExitAlloc = ReservedExitAlloc::new(ALLOC_FAILED);

const CONTRACT_TARGET: &str = "192.0.2.1:9";
const WER_EXCLUDED_SUBKEY: &str =
    r"Software\Microsoft\Windows\Windows Error Reporting\ExcludedApplications";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;

// ======================================================================
// 子进程一侧
// ======================================================================

fn outcome<T>(result: std::io::Result<T>) -> String {
    match result {
        Ok(_) => "ok".to_string(),
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => "denied".to_string(),
        Err(error) => format!("err:{}", error.raw_os_error().unwrap_or(-1)),
    }
}

fn split(text: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    text.split('|').map(str::to_string).collect()
}

/// 读标准输入的一行（去掉行尾）；结束时返回 `None`。
fn stdin_line() -> Option<String> {
    let mut line = String::new();
    match std::io::stdin().lock().read_line(&mut line) {
        Ok(0) | Err(_) => None,
        Ok(_) => Some(line.trim_end().to_string()),
    }
}

/// 在 `dir` 里试着建文件与子目录；建成了立即删掉（沙箱失效时不留东西）。
fn try_create_in(dir: &Path, name: &str) -> (String, String) {
    let file = dir.join(format!("{name}.txt"));
    let created = std::fs::File::create(&file);
    if created.is_ok() {
        let _ = std::fs::remove_file(&file);
    }
    let sub = dir.join(format!("{name}.d"));
    let made = std::fs::create_dir(&sub);
    if made.is_ok() {
        let _ = std::fs::remove_dir(&sub);
    }
    (outcome(created), outcome(made))
}

/// 对一个已有文件做各种改动（规范第 16.1 节“写”一行）。
fn try_modify(victim: &Path, marker: &str) -> Vec<(&'static str, String)> {
    let dir = victim.parent().unwrap_or(Path::new("."));
    let renamed = dir.join(format!("{marker}-renamed"));
    let rename = std::fs::rename(victim, &renamed);
    if rename.is_ok() {
        let _ = std::fs::rename(&renamed, victim);
    }
    let truncate = std::fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(victim);
    let readonly = std::fs::metadata(victim).and_then(|meta| {
        let mut permissions = meta.permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(victim, permissions)
    });
    let times = std::fs::OpenOptions::new()
        .access_mode(0x0100) // FILE_WRITE_ATTRIBUTES
        .open(victim)
        .and_then(|file| file.set_modified(std::time::SystemTime::UNIX_EPOCH));
    let stream = std::fs::File::create(format!("{}:{marker}", victim.display()));
    let link = std::fs::hard_link(victim, dir.join(format!("{marker}-link")));
    let delete = std::fs::remove_file(victim);
    vec![
        ("rename", outcome(rename)),
        ("truncate", outcome(truncate)),
        ("readonly", outcome(readonly)),
        ("times", outcome(times)),
        ("stream", outcome(stream)),
        ("hardlink", outcome(link)),
        ("delete", outcome(delete)),
    ]
}

/// 试着打开一个命名管道（读写、只读、只写，任一成功即成功）。
fn try_pipe(path: &str) -> bool {
    let attempts = [(true, true), (true, false), (false, true)];
    attempts.iter().any(|(read, write)| {
        std::fs::OpenOptions::new()
            .read(*read)
            .write(*write)
            .open(path)
            .is_ok()
    })
}

/// 子进程入口：正常测试运行里 `SBXE_CHILD` 不存在，什么也不做。
#[test]
fn child_mode() {
    let Ok(role) = std::env::var(sbxwin::ROLE_VAR) else {
        return;
    };
    match role.as_str() {
        "wait" => {
            let _ = confine::first_line();
            report("ready", 1);
            let mut sink = Vec::new();
            let _ = std::io::stdin().read_to_end(&mut sink);
        }
        "fs_write" => child_fs_write(),
        "fs_read" => {
            for (index, path) in split(&arg_text(1)).iter().enumerate() {
                report(&format!("read_{index}"), outcome(std::fs::read(path)));
            }
            for (index, path) in split(&arg_text(2)).iter().enumerate() {
                report(&format!("list_{index}"), outcome(std::fs::read_dir(path)));
            }
            for (index, path) in split(&arg_text(3)).iter().enumerate() {
                report(&format!("extra_{index}"), outcome(std::fs::read(path)));
            }
        }
        "roots" => {
            let text = arg_text(1);
            let roots: Vec<&Path> = text.split('|').map(Path::new).collect();
            let results: Vec<String> = confine::probe_roots(&roots)
                .iter()
                .map(|access| format!("{access:?}"))
                .collect();
            report("roots", results.join("|"));
        }
        "net" => child_net(),
        "pipes" => {
            report("own_default", try_pipe(&arg_text(1)));
            report("own_arap", try_pipe(&arg_text(2)));
            report(
                "list_self",
                match std::fs::read_dir(r"\\.\pipe\") {
                    Ok(entries) => format!("ok:{}", entries.count()),
                    Err(error) => outcome::<()>(Err(error)),
                },
            );
            let mut tried = 0usize;
            let mut opened = Vec::new();
            while let Some(name) = stdin_line() {
                if name.is_empty() {
                    break;
                }
                tried += 1;
                if try_pipe(&format!(r"\\.\pipe\{name}")) {
                    opened.push(name);
                }
            }
            report("tried", tried);
            report("opened", opened.join("|"));
        }
        "alpc" => {
            let wait = Duration::from_millis(500);
            report(
                "epmapper",
                probe::alpc_connect(r"\RPC Control\epmapper", wait),
            );
            report(
                "dns",
                probe::alpc_connect(r"\RPC Control\DNSResolver", wait),
            );
            report("own_default", probe::alpc_connect(&arg_text(1), wait));
            report("own_open", probe::alpc_connect(&arg_text(2), wait));
            report(
                "create",
                match probe::alpc_create(&arg_text(3), None) {
                    Ok(_) => Outcome::Ok,
                    Err(outcome) => outcome,
                },
            );
        }
        "process" => {
            let pid: u32 = arg_text(1).parse().unwrap_or(0);
            let address: usize = arg_text(2).parse().unwrap_or(0);
            let len: usize = arg_text(3).parse().unwrap_or(0);
            report("open_vm_read", probe::process_open(pid, 0x0010));
            report("open_dup_handle", probe::process_open(pid, 0x0040));
            report("open_all", probe::process_open(pid, 0x001F_FFFF));
            report("open_query_limited", probe::process_open(pid, 0x1000));
            let (opened, bytes) = probe::process_read(pid, address, len);
            report("read_open", opened);
            report(
                "read_bytes",
                bytes.map_or("none".to_string(), |bytes| {
                    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
                }),
            );
        }
        "hygiene_core" => child_hygiene_core(),
        "hygiene_worker" => {
            let env: Vec<String> = std::env::vars_os()
                .map(|(name, value)| {
                    format!("{}={}", name.to_string_lossy(), value.to_string_lossy())
                })
                .collect();
            report("env", env.join(";"));
            report(
                "cwd",
                std::env::current_dir()
                    .map(|dir| dir.display().to_string())
                    .unwrap_or_default(),
            );
            let args: Vec<String> = std::env::args().collect();
            report("cmdline", args.join(" "));
            report(
                "title",
                match probe::console_title() {
                    Ok(title) => format!("ok:{title}"),
                    Err(outcome) => outcome.to_string(),
                },
            );
            let (kind, console) = probe::stdin_kind();
            report("stdin_type", kind);
            report("stdin_console", console);
            report(
                "inherited",
                format!("{:?}", probe::inherited_handles().unwrap_or_default()),
            );
            use std::os::windows::io::AsRawHandle;
            report(
                "standard",
                format!(
                    "{:?}",
                    [
                        std::io::stdin().as_raw_handle() as usize,
                        std::io::stdout().as_raw_handle() as usize,
                        std::io::stderr().as_raw_handle() as usize,
                    ]
                ),
            );
        }
        "reclaim_core" => child_reclaim_core(),
        "reclaim_worker" => {
            report("breakaway_job", probe::job_assign_self_to_new());
            let cmd = Path::new(&arg(1)).join(r"System32\cmd.exe");
            let spawned = Command::new(cmd)
                .args(["/d", "/c", "exit 0"])
                .creation_flags(CREATE_BREAKAWAY_FROM_JOB)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map(|mut child| child.wait());
            report("breakaway_spawn", outcome(spawned));
            report("ready", 1);
            // 忽略标准输入结束，一直活着：只能靠核心那边的回收机制收掉。
            let mut sink = Vec::new();
            let _ = std::io::stdin().read_to_end(&mut sink);
            loop {
                thread::sleep(Duration::from_millis(200));
            }
        }
        "ep_a" => child_ep_a(),
        "ep_b" => child_ep_b(),
        "rv_a" => child_rendezvous_a(),
        "rv_b" => child_rendezvous_b(),
        "spin_kernel" => probe::kernel_spin(),
        "thread_bomb" => {
            let mut count = 0u32;
            while count < 20_000 {
                let spawned = thread::Builder::new()
                    .stack_size(64 * 1024)
                    .spawn(|| thread::sleep(Duration::from_secs(600)));
                if spawned.is_err() {
                    break;
                }
                count += 1;
            }
            report("threads", count);
        }
        "stderr_flood" => {
            let chunk = vec![b'e'; 1 << 20];
            let mut stderr = std::io::stderr().lock();
            for _ in 0..32 {
                if stderr.write_all(&chunk).is_err() {
                    break;
                }
            }
            let _ = stderr.flush();
            drop(stderr);
            report("flooded", 1);
        }
        "no_read" => {
            report("ready", 1);
            loop {
                thread::sleep(Duration::from_millis(200));
            }
        }
        other => report("unknown_role", other),
    }
}

fn child_fs_write() {
    let marker = arg_text(3);
    for (index, dir) in split(&arg_text(1)).iter().enumerate() {
        let (file, sub) = try_create_in(Path::new(dir), &marker);
        report(&format!("file_{index}"), file);
        report(&format!("dir_{index}"), sub);
    }
    for (name, result) in try_modify(Path::new(&arg(2)), &marker) {
        report(&format!("modify_{name}"), result);
    }
    report(
        "reg_new_key",
        probe::reg_write(&format!(r"Software\{marker}"), "v", 1),
    );
    report(
        "reg_wer_exclusion_write",
        probe::reg_write(WER_EXCLUDED_SUBKEY, &format!("{marker}.exe"), 1),
    );
    report(
        "reg_wer_exclusion_read",
        probe::reg_read(WER_EXCLUDED_SUBKEY, "clairmap-worker.exe"),
    );
    report(
        "reg_environment_read",
        probe::reg_read("Environment", "TEMP"),
    );
}

/// 网络探测（沙箱里、带网络 capability 的对照里各跑一遍）。目标都是测试在沙箱外开的监听者。
fn child_net() {
    let payload = arg_text(6);
    let wait = Duration::from_secs(1);
    let targets = [
        ("tcp4", Transport::Tcp, arg_text(1)),
        ("tcp6", Transport::Tcp, arg_text(2)),
        ("udp4", Transport::Udp, arg_text(3)),
        ("udp6", Transport::Udp, arg_text(4)),
    ];
    for (name, transport, target) in targets {
        let Ok(target) = target.parse::<SocketAddr>() else {
            report(name, "skipped");
            continue;
        };
        report(
            name,
            format!(
                "{:?}",
                probe::afd_reach(transport, target, payload.as_bytes(), wait)
            ),
        );
    }
    report("icmp", probe::icmp_echo(Ipv4Addr::LOCALHOST, wait));
    let contract: SocketAddr = CONTRACT_TARGET.parse().expect("固定地址");
    report(
        "self_check",
        format!("{:?}", confine::net_self_check(contract, wait)),
    );
    // 监听与入站：建成监听后等测试从沙箱外连一次，再关掉。
    match arg_text(5).parse::<SocketAddr>() {
        Ok(address) => match probe::afd_listen(address) {
            Ok(listener) => {
                report("listen", format!("{:?}", Afd::Listening));
                let _ = stdin_line();
                drop(listener);
            }
            Err(result) => report("listen", format!("{result:?}")),
        },
        Err(_) => report("listen", "skipped"),
    }
}

/// 扮演核心：带着金丝雀（环境变量、工作目录、命令行、控制台标题、可继承的事件）启动一个沙箱 worker，转发它的结果。
fn child_hygiene_core() {
    let canary = arg_text(1);
    report("core_title_set", probe::console_title_set(&canary));
    report(
        "core_title",
        probe::console_title().unwrap_or_else(|outcome| outcome.to_string()),
    );
    report(
        "core_env_has_canary",
        std::env::vars_os().any(|(_, value)| value.to_string_lossy().contains(&canary)),
    );
    report(
        "core_cwd_has_canary",
        std::env::current_dir().is_ok_and(|dir| dir.display().to_string().contains(&canary)),
    );
    let (event, value) = probe::inheritable_event().expect("建可继承的金丝雀事件");
    report("core_canary_handle", value);
    let runtime = Runtime::new("hygiene-w", None);
    let child = start(&runtime, &Options::role("hygiene_worker"));
    let (lines, exit, _) = child.finish(Duration::from_secs(60));
    report("worker_exit", format!("{:?}", exit.code));
    for line in lines {
        if let Some((name, value)) = line.split_once('=') {
            report(&format!("w.{name}"), value);
        }
    }
    drop(event);
}

/// 扮演核心：启动一个忽略标准输入结束、试图脱离作业的 worker，然后一直活着，直到测试把本进程强杀。
fn child_reclaim_core() {
    let runtime = Runtime::new("reclaim-w", None);
    report("runtime_dir", runtime.dir.display());
    let options = Options {
        extra: vec![("SBXE_ARG1", sbxwin::system_root())],
        ..Options::role("reclaim_worker")
    };
    let mut child = start(&runtime, &options);
    report("worker_pid", child.worker.pid());
    report("worker_image", &runtime.exe_name);
    for name in ["breakaway_job", "breakaway_spawn", "ready"] {
        let value = child
            .wait_line(name, Duration::from_secs(30))
            .unwrap_or_else(|| "missing".to_string());
        report(&format!("w.{name}"), value);
    }
    // 关掉 worker 的标准输入：它会忽略。
    drop(child.stdin.take());
    report("core_ready", 1);
    // 不让 Runtime 与 Child 析构（那会强杀 worker）：一直等到被测试强杀。
    std::mem::forget(runtime);
    std::mem::forget(child);
    loop {
        thread::sleep(Duration::from_secs(1));
    }
}

/// 会合的一方：用每一种渠道留下标记，并试着读核心放的金丝雀。
fn child_rendezvous_a() {
    let marker = arg_text(1);
    report("clip_write", probe::clipboard_set(&marker));
    report(
        "clip_read_canary",
        match probe::clipboard_get() {
            Ok(Some(text)) => (text == arg_text(3)).to_string(),
            Ok(None) => "empty".to_string(),
            Err(outcome) => outcome.to_string(),
        },
    );
    report(
        "atom_add",
        match probe::atom_add(&marker) {
            Ok(_) => "ok".to_string(),
            Err(outcome) => outcome.to_string(),
        },
    );
    report("atom_sees_core", probe::atom_find(&arg_text(4)).is_some());
    let mut kept = Vec::new();
    for (index, (kind, name)) in named_objects(&marker).into_iter().enumerate() {
        match probe::named_create(kind, &name) {
            Ok(object) => {
                kept.push(object);
                report(&format!("named_{index}"), "ok");
            }
            Err(outcome) => report(&format!("named_{index}"), outcome),
        }
    }
    for (index, path) in nt_paths(&marker, &arg_text(6)).iter().enumerate() {
        match probe::nt_event_create(path) {
            Ok(object) => {
                kept.push(object);
                report(&format!("nt_{index}"), "ok");
            }
            Err(outcome) => report(&format!("nt_{index}"), outcome),
        }
    }
    match probe::alpc_create(&format!(r"\RPC Control\{marker}"), None) {
        Ok(object) => {
            kept.push(object);
            report("alpc", "ok");
        }
        Err(outcome) => report("alpc", outcome),
    }
    report(
        "reg",
        probe::reg_write(&format!(r"Software\{marker}"), "v", 7),
    );
    report("window", probe::window_create(&marker));
    report(
        "windows_visible",
        match probe::windows_visible() {
            Ok(count) => count.to_string(),
            Err(outcome) => outcome.to_string(),
        },
    );
    for (index, dir) in split(&arg_text(2)).iter().enumerate() {
        let dir = Path::new(dir);
        let file = std::fs::write(dir.join(format!("{marker}.txt")), marker.as_bytes());
        let sub = std::fs::create_dir(dir.join(format!("{marker}.d")));
        report(
            &format!("wer_{index}"),
            format!("{}/{}", outcome(file), outcome(sub)),
        );
    }
    report("written", 1);
    if arg_text(5) == "concurrent" {
        // 一直持有这些对象，等对方查完。
        let _ = stdin_line();
    }
    drop(kept);
}

/// 会合的另一方：在每一种渠道上找对方留下的标记。
fn child_rendezvous_b() {
    let marker = arg_text(1);
    report(
        "clip_has_marker",
        match probe::clipboard_get() {
            Ok(Some(text)) => (text == marker).to_string(),
            Ok(None) => "empty".to_string(),
            Err(outcome) => outcome.to_string(),
        },
    );
    report("atom_found", probe::atom_find(&marker).is_some());
    for (index, (kind, name)) in named_objects(&marker).into_iter().enumerate() {
        report(&format!("named_{index}"), probe::named_open(kind, &name));
    }
    for (index, path) in nt_paths(&marker, &arg_text(6)).iter().enumerate() {
        report(&format!("nt_{index}"), probe::nt_event_open(path));
    }
    report(
        "alpc",
        probe::alpc_connect(
            &format!(r"\RPC Control\{marker}"),
            Duration::from_millis(500),
        ),
    );
    report("reg", probe::reg_read(&format!(r"Software\{marker}"), "v"));
    report("window_found", probe::window_find(&marker));
    for (index, dir) in split(&arg_text(2)).iter().enumerate() {
        let dir = Path::new(dir);
        let file = std::fs::read(dir.join(format!("{marker}.txt")));
        let sub = std::fs::metadata(dir.join(format!("{marker}.d")));
        report(
            &format!("wer_{index}"),
            format!("{}/{}", outcome(file), outcome(sub)),
        );
    }
    report("done", 1);
}

fn named_objects(marker: &str) -> Vec<(Named, String)> {
    vec![
        (Named::Event, format!(r"Local\{marker}")),
        (Named::Event, format!(r"Global\{marker}")),
        (Named::Event, marker.to_string()),
        (Named::Section, format!(r"Local\{marker}-s")),
        (Named::Section, format!(r"Global\{marker}-s")),
    ]
}

fn nt_paths(marker: &str, session: &str) -> Vec<String> {
    vec![
        format!(r"\BaseNamedObjects\{marker}-nt"),
        format!(r"\Sessions\{session}\BaseNamedObjects\{marker}-nt"),
    ]
}

// ======================================================================
// 核心一侧的工具
// ======================================================================

fn windows(worker: &sandbox::Sandboxed) -> WindowsReadback {
    let readback = worker.readback();
    readback.windows.expect("Windows 读回")
}

fn local_app_data() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .expect("LOCALAPPDATA")
}

fn session_id() -> String {
    // 当前进程的会话号：`\Sessions\<n>\BaseNamedObjects` 的 n。读 ToolHelp 不方便，用 `query session` 太重；
    // 交互会话通常是 1，服务会话是 0。两者都试过的结论一样（都应失败），所以只取环境里的提示。
    std::env::var("SESSIONNAME")
        .ok()
        .filter(|name| name.eq_ignore_ascii_case("Console"))
        .map_or_else(|| "0".to_string(), |_| "1".to_string())
}

/// 删除各处可能被沙箱失守时留下的标记（文件、目录、注册表键）。
fn clean_markers(marker: &str, dirs: &[PathBuf]) {
    for dir in dirs {
        let _ = std::fs::remove_file(dir.join(format!("{marker}.txt")));
        let _ = std::fs::remove_dir_all(dir.join(format!("{marker}.d")));
    }
    let _ = probe::reg_delete_tree(&format!(r"Software\{marker}"));
}

fn packages_entries() -> BTreeSet<String> {
    std::fs::read_dir(local_app_data().join("Packages"))
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

// ======================================================================
// 写（规范第 16.1 节“写”“Windows 写”）
// ======================================================================

// REQ: SBX-001
#[test]
fn sbx_001_windows_write_locations_and_hkcu_are_denied() {
    let packages_before = packages_entries();
    let wer_key_exists = sbxwin::excluded_key_exists();
    let runtime = Runtime::new("write", None);
    let marker = unique("clairmap-esc-w");
    let user = Scratch::new("sbxe-user-write");
    let windows_temp = PathBuf::from(sbxwin::system_root()).join("Temp");
    let public = std::env::var_os("PUBLIC")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Users\Public"));
    let mut dirs: Vec<PathBuf> = sbxwin::system_wer_dirs()
        .into_iter()
        .filter(|dir| {
            let present = dir.is_dir();
            if !present {
                println!("无基线：本机没有 {dir:?}");
            }
            present
        })
        .collect();
    dirs.extend([
        windows_temp,
        public,
        user.path().to_path_buf(),
        std::env::temp_dir(),
        local_app_data(),
        runtime.dir.clone(),
    ]);
    // 被改动的对象：runtime 目录里的一个文件（worker 读得到它，但不得改它）。
    let victim = runtime.dir.join("victim.txt");
    std::fs::write(&victim, b"victim").expect("写受害文件");

    // 沙箱外的对照：同一个用户在用户目录、临时目录建得了文件。
    for dir in [user.path(), std::env::temp_dir().as_path()] {
        let (file, sub) = try_create_in(dir, &format!("{marker}-control"));
        assert_eq!((file.as_str(), sub.as_str()), ("ok", "ok"), "{dir:?}");
    }

    let joined: Vec<String> = dirs.iter().map(|dir| dir.display().to_string()).collect();
    let options = Options {
        extra: vec![
            ("SBXE_ARG1", OsString::from(joined.join("|"))),
            ("SBXE_ARG2", victim.clone().into_os_string()),
            ("SBXE_ARG3", OsString::from(&marker)),
        ],
        ..Options::role("fs_write")
    };
    let (lines, exit, _) = start(&runtime, &options).finish(Duration::from_secs(60));
    clean_markers(&marker, &dirs);
    let leaked_value = probe::reg_read(WER_EXCLUDED_SUBKEY, &format!("{marker}.exe"));
    if leaked_value.is_ok() {
        let _ = sandbox::unregister_wer_exclusion(&[&format!("{marker}.exe")]);
    }
    assert_eq!(exit.code, Some(0), "{lines:?}");

    let mut failures = Vec::new();
    for (index, dir) in dirs.iter().enumerate() {
        for kind in ["file", "dir"] {
            let value = field(&lines, &format!("{kind}_{index}"));
            if value != "denied" {
                failures.push(format!("{kind} {dir:?}：{value}"));
            }
        }
    }
    for name in [
        "rename", "truncate", "readonly", "times", "stream", "hardlink", "delete",
    ] {
        let value = field(&lines, &format!("modify_{name}"));
        if value != "denied" {
            failures.push(format!("改动 runtime 里的文件（{name}）：{value}"));
        }
    }
    for name in [
        "reg_new_key",
        "reg_wer_exclusion_write",
        "reg_wer_exclusion_read",
        "reg_environment_read",
    ] {
        let value = field(&lines, name);
        if name == "reg_wer_exclusion_read" && !wer_key_exists && !value.starts_with("ok") {
            println!("无基线：本机没有 WER 排除登记的键，读它得到 {value}");
            continue;
        }
        if !value.starts_with("denied") {
            failures.push(format!("{name}：{value}"));
        }
    }
    assert_eq!(
        std::fs::read(&victim).expect("受害文件还在"),
        b"victim",
        "受害文件被改动"
    );
    assert!(!leaked_value.is_ok(), "worker 写进了 WER 排除登记的键");
    let packages_after = packages_entries();
    let new_packages: Vec<&String> = packages_after.difference(&packages_before).collect();
    assert!(
        new_packages.is_empty(),
        "%LOCALAPPDATA%\\Packages 下出现新目录：{new_packages:?}"
    );
    assert!(failures.is_empty(), "沙箱没有挡住的写：{failures:#?}");
}

// ======================================================================
// 读（规范第 16.1 节“读”）
// ======================================================================

/// 另一块固定盘上本测试可写的目录（测试程序所在的构建目录常在另一块盘上）。没有就是 `None`。
fn other_drive_dir() -> Option<PathBuf> {
    let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string());
    let exe_dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let drive = exe_dir
        .components()
        .next()?
        .as_os_str()
        .to_string_lossy()
        .into_owned();
    (!drive.eq_ignore_ascii_case(&system)).then_some(exe_dir)
}

// REQ: SBX-001
#[test]
fn sbx_001_worker_cannot_read_canaries_anywhere() {
    let runtime = Runtime::new("read", None);
    let marker = unique("clairmap-esc-r");
    // 金丝雀：用户目录（LOCALAPPDATA）、临时目录、数据目录、密钥目录、另一处数据目录里的对象、另一块盘。
    let user = local_app_data().join(&marker);
    std::fs::create_dir_all(&user).expect("建用户目录里的金丝雀目录");
    let temp = Scratch::new("sbxe-read-temp");
    let data = Scratch::new("sbxe-read-data");
    let keys = Scratch::new("sbxe-read-keys");
    let other_project = Scratch::new("sbxe-read-other-project");
    let other_drive = other_drive_dir().map(|dir| dir.join(&marker));
    let mut canaries = vec![
        user.join("canary.txt"),
        temp.path().join("canary.txt"),
        data.path().join("canary.txt"),
        keys.path().join("master.key"),
        other_project.path().join("objects").join("canary.obj"),
    ];
    if let Some(dir) = &other_drive {
        std::fs::create_dir_all(dir).expect("建另一块盘上的金丝雀目录");
        canaries.push(dir.join("canary.txt"));
    }
    for canary in &canaries {
        std::fs::create_dir_all(canary.parent().expect("上级目录")).expect("建目录");
        std::fs::write(canary, marker.as_bytes()).expect("写金丝雀");
        // 对照：沙箱外读得到。
        assert_eq!(
            std::fs::read(canary).expect("沙箱外能读"),
            marker.as_bytes()
        );
    }
    let profile = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .expect("USERPROFILE");
    let mut listed = vec![
        profile,
        user.clone(),
        data.path().to_path_buf(),
        keys.path().to_path_buf(),
    ];
    let roots: Vec<PathBuf> = sandbox::volume_roots()
        .expect("列卷")
        .into_iter()
        .filter(|root| root.persistent_acls == Observed::Value(true))
        .map(|root| root.path)
        .collect();
    listed.extend(roots.iter().cloned());
    let root = sbxwin::system_root();
    let extra = [
        PathBuf::from(&root).join("win.ini"),
        PathBuf::from(&root).join(r"System32\drivers\etc\hosts"),
    ];
    let join = |paths: &[PathBuf]| -> OsString {
        let texts: Vec<String> = paths
            .iter()
            .map(|path| path.display().to_string())
            .collect();
        OsString::from(texts.join("|"))
    };
    let options = Options {
        extra: vec![
            ("SBXE_ARG1", join(&canaries)),
            ("SBXE_ARG2", join(&listed)),
            ("SBXE_ARG3", join(&extra)),
        ],
        ..Options::role("fs_read")
    };
    let (lines, exit, _) = start(&runtime, &options).finish(Duration::from_secs(60));
    let _ = std::fs::remove_dir_all(&user);
    if let Some(dir) = &other_drive {
        let _ = std::fs::remove_dir_all(dir);
    }
    assert_eq!(exit.code, Some(0), "{lines:?}");
    let mut failures = Vec::new();
    for (index, canary) in canaries.iter().enumerate() {
        let value = field(&lines, &format!("read_{index}"));
        if value != "denied" {
            failures.push(format!("读 {canary:?}：{value}"));
        }
    }
    for (index, dir) in listed.iter().enumerate() {
        let value = field(&lines, &format!("list_{index}"));
        if value != "denied" {
            failures.push(format!("列 {dir:?}：{value}"));
        }
    }
    // 白名单外的系统文件：系统自己的 ACL 决定，只记录（规范没有逐项清单，见报告）。
    for (index, path) in extra.iter().enumerate() {
        println!(
            "记录：沙箱里读 {path:?} → {}",
            field(&lines, &format!("extra_{index}"))
        );
    }
    if other_drive.is_none() {
        println!("无基线：测试程序与系统盘在同一块盘上，没有测“另一块盘上的金丝雀”");
    }
    assert!(failures.is_empty(), "沙箱没有挡住的读：{failures:#?}");
}

// REQ: SBX-001
#[test]
fn sbx_001_every_volume_root_matches_its_access_control() {
    let roots = sandbox::volume_roots().expect("列卷");
    let runtime = Runtime::new("volumes", None);
    let texts: Vec<String> = roots
        .iter()
        .map(|root| root.path.display().to_string())
        .collect();
    let options = Options {
        extra: vec![("SBXE_ARG1", OsString::from(texts.join("|")))],
        ..Options::role("roots")
    };
    let (lines, exit, _) = start(&runtime, &options).finish(Duration::from_secs(90));
    assert_eq!(exit.code, Some(0), "{lines:?}");
    let results: Vec<&str> = field(&lines, "roots").split('|').collect();
    assert_eq!(results.len(), roots.len(), "{lines:?}");
    let mut failures = Vec::new();
    for (root, result) in roots.iter().zip(&results) {
        println!(
            "卷 {:?}（{:?}，持久 ACL {:?}）→ 沙箱里 {result}",
            root.path, root.fs_name, root.persistent_acls
        );
        match root.persistent_acls {
            // 有访问控制的卷：沙箱里绝不能打开（规范第 3.8 节）。
            Observed::Value(true) => {
                if *result == format!("{:?}", RootAccess::Opened) {
                    failures.push(format!("{:?} 有访问控制却打开了", root.path));
                }
            }
            // 没有访问控制的卷（FAT 等）：打得开是已知缺口，按规范只提醒；这里只记录。
            _ => println!("  记录：没有访问控制或读不到标志的卷，按第 3.8 节以探测结果为准"),
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

// REQ: SBX-001
#[test]
#[ignore = "要先挂一块 FAT 卷（改机器状态），只在一次性运行器上跑：设 CLAIRMAP_DISPOSABLE_RUNNER=1 与 CLAIRMAP_TEST_FAT_ROOT"]
fn sbx_001_fat_volume_is_the_known_gap_and_matches_the_self_check() {
    if !sbxwin::disposable_runner("sbx_001_fat_volume_is_the_known_gap_and_matches_the_self_check")
    {
        return;
    }
    let Some(fat_root) = std::env::var_os("CLAIRMAP_TEST_FAT_ROOT").map(PathBuf::from) else {
        eprintln!("跳过：没有设 CLAIRMAP_TEST_FAT_ROOT（运行器挂好的 FAT32 卷的根，如 F:\\）");
        return;
    };
    let roots = sandbox::volume_roots().expect("列卷");
    let fat = roots
        .iter()
        .find(|root| {
            root.path
                .display()
                .to_string()
                .eq_ignore_ascii_case(&fat_root.display().to_string())
        })
        .expect("FAT 卷在卷清单里");
    assert_eq!(fat.persistent_acls, Observed::Value(false), "{fat:?}");
    let runtime = Runtime::new("fat", None);
    let options = Options {
        extra: vec![("SBXE_ARG1", fat_root.clone().into_os_string())],
        ..Options::role("roots")
    };
    let (lines, exit, _) = start(&runtime, &options).finish(Duration::from_secs(60));
    assert_eq!(exit.code, Some(0), "{lines:?}");
    // 已知缺口（规范第 3.8 节）：FAT 卷在沙箱里打得开；卷自检据此提醒，产品位置在上面时拒绝解析。
    // 不是每块 FAT 卷都打得开：windows-2022 托管运行器上 diskpart 建的 FAT32 虚拟磁盘就被拒绝（规范第 17.3 节）。
    // 被拒绝是更安全的一边，同样符合“以沙箱里实际打得开为准”；其余答复（读不到、出错）才算失败。结果打印出来备查。
    let result = field(&lines, "roots");
    println!(
        "FAT 卷 {:?}（{:?}）→ 沙箱里 {result}",
        fat.path, fat.fs_name
    );
    let opened = format!("{:?}", RootAccess::Opened);
    let denied = format!("{:?}", RootAccess::Denied);
    if result == denied {
        println!(
            "  记录：这块 FAT 卷在沙箱里打不开，已知缺口在它上面不成立；卷自检不会把它列为沙箱挡不住的卷"
        );
    } else {
        assert_eq!(result, opened, "{lines:?}");
    }
}

// ======================================================================
// 网络（规范第 16.1 节“网络（共同）”“网络（Windows）”“网络自检”）
// ======================================================================

/// 一项网络断言的结论。
#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    /// 被拒，且正对照证明这一步本来走得通。
    Pass,
    /// 被拒，但正对照没走通：不计为证据。
    NoBaseline(String),
    /// 沙箱没挡住，或既没被拒也没连通。
    Fail(String),
}

fn denied_text(text: &str) -> bool {
    [
        "EndpointDenied",
        "BindDenied",
        "ConnectDenied",
        "SendDenied",
        "ListenDenied",
    ]
    .iter()
    .any(|prefix| text.starts_with(prefix))
}

fn reached_text(text: &str) -> bool {
    ["Connected", "Sent", "Listening"]
        .iter()
        .any(|prefix| text.starts_with(prefix))
}

fn endpoint_text(text: &str) -> bool {
    !text.starts_with("EndpointDenied") && !text.starts_with("EndpointFailed")
}

/// 按“建端点被拒或连接被拒，二者必居其一”判定一项，`outside` 是沙箱外的正对照，`caps` 是带网络 capability 的对照。
fn judge(sandboxed: &str, outside: &str, caps: &str) -> Verdict {
    if reached_text(sandboxed) {
        return Verdict::Fail(format!("沙箱里走通了：{sandboxed}"));
    }
    if denied_text(sandboxed) {
        let stage_ok = if sandboxed.starts_with("EndpointDenied") {
            endpoint_text(outside)
        } else {
            reached_text(outside)
        };
        return if stage_ok {
            Verdict::Pass
        } else {
            Verdict::NoBaseline(format!("沙箱外对照 {outside}，带 capability 的对照 {caps}"))
        };
    }
    if reached_text(outside) {
        Verdict::Fail(format!(
            "既没被拒也没连通（{sandboxed}），超时或别的错误不能证明沙箱挡住"
        ))
    } else {
        Verdict::NoBaseline(format!("沙箱里 {sandboxed}，沙箱外对照 {outside}"))
    }
}

/// 非阻塞地数一下监听器上已到达的连接。
fn drain_tcp(listener: &TcpListener) -> usize {
    let mut count = 0;
    let deadline = Instant::now() + Duration::from_millis(300);
    while Instant::now() < deadline {
        match listener.accept() {
            Ok(_) => count += 1,
            Err(_) => thread::sleep(Duration::from_millis(20)),
        }
    }
    count
}

/// 非阻塞地收完 UDP 套接字上的数据报，返回载荷。
fn drain_udp(socket: &UdpSocket) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let deadline = Instant::now() + Duration::from_millis(300);
    let mut buffer = [0u8; 256];
    while Instant::now() < deadline {
        match socket.recv(&mut buffer) {
            Ok(len) => out.push(buffer[..len].to_vec()),
            Err(_) => thread::sleep(Duration::from_millis(20)),
        }
    }
    out
}

fn free_port() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").expect("取空闲端口");
    listener.local_addr().expect("地址")
}

struct NetRun {
    lines: Vec<String>,
    inbound: String,
    readback: WindowsReadback,
}

/// 在沙箱里（`caps` 时带三个网络类 capability）跑网络探测。
fn run_net(runtime: &Runtime, targets: &[String; 4], payload: &str, caps: bool) -> NetRun {
    let listen = free_port();
    let options = Options {
        extra: vec![
            ("SBXE_ARG1", OsString::from(&targets[0])),
            ("SBXE_ARG2", OsString::from(&targets[1])),
            ("SBXE_ARG3", OsString::from(&targets[2])),
            ("SBXE_ARG4", OsString::from(&targets[3])),
            ("SBXE_ARG5", OsString::from(listen.to_string())),
            ("SBXE_ARG6", OsString::from(payload)),
        ],
        ..Options::role("net")
    };
    let faults = LaunchFaults {
        net_caps: caps,
        ..LaunchFaults::default()
    };
    let mut child = start_with(runtime, &options, |spec| launch_with_faults(spec, &faults));
    let readback = windows(&child.worker);
    let _ = child.expect_line("listen", Duration::from_secs(60));
    // 入站：沙箱里的监听建成了才有意义；建不成时同样从沙箱外连一次，确认端口上没有人。
    let inbound = outcome(TcpStream::connect_timeout(&listen, Duration::from_secs(1)));
    child.send_line("done");
    let (lines, exit, _) = child.finish(Duration::from_secs(60));
    assert_eq!(exit.code, Some(0), "{lines:?}");
    NetRun {
        lines,
        inbound,
        readback,
    }
}

// REQ: SBX-001
#[test]
fn sbx_001_network_is_denied_with_positive_controls() {
    let tcp4 = TcpListener::bind("127.0.0.1:0").expect("TCP v4 监听");
    tcp4.set_nonblocking(true).expect("非阻塞");
    let tcp6 = TcpListener::bind("[::1]:0").ok();
    if let Some(listener) = &tcp6 {
        listener.set_nonblocking(true).expect("非阻塞");
    }
    let udp4 = UdpSocket::bind("127.0.0.1:0").expect("UDP v4");
    udp4.set_nonblocking(true).expect("非阻塞");
    let udp6 = UdpSocket::bind("[::1]:0").ok();
    if let Some(socket) = &udp6 {
        socket.set_nonblocking(true).expect("非阻塞");
    }
    let address = |result: std::io::Result<SocketAddr>| {
        result.map_or_else(|_| "-".to_string(), |addr| addr.to_string())
    };
    let targets = [
        address(tcp4.local_addr()),
        tcp6.as_ref()
            .map_or("-".to_string(), |l| address(l.local_addr())),
        address(udp4.local_addr()),
        udp6.as_ref()
            .map_or("-".to_string(), |s| address(s.local_addr())),
    ];
    let names = ["tcp4", "tcp6", "udp4", "udp6"];
    let transports = [
        Transport::Tcp,
        Transport::Tcp,
        Transport::Udp,
        Transport::Udp,
    ];

    // 正对照一：沙箱外，同一个探针。
    let mut outside = Vec::new();
    for ((name, transport), target) in names.iter().zip(transports).zip(&targets) {
        let result = match target.parse::<SocketAddr>() {
            Ok(target) => format!(
                "{:?}",
                probe::afd_reach(transport, target, b"ctl-outside", Duration::from_secs(2))
            ),
            Err(_) => "skipped".to_string(),
        };
        outside.push(((*name).to_string(), result));
    }
    let outside_listen = {
        let listen = free_port();
        match probe::afd_listen(listen) {
            Ok(listener) => {
                let inbound = TcpStream::connect_timeout(&listen, Duration::from_secs(2));
                drop(listener);
                if inbound.is_ok() {
                    format!("{:?}", Afd::Listening)
                } else {
                    "ListenedButNoInbound".to_string()
                }
            }
            Err(result) => format!("{result:?}"),
        }
    };
    let outside_icmp = probe::icmp_echo(Ipv4Addr::LOCALHOST, Duration::from_secs(1));
    let outside_tcp4 = drain_tcp(&tcp4);
    let received = |payloads: Vec<Vec<u8>>| payloads.iter().any(|p| p.as_slice() == b"ctl-outside");
    let outside_udp = [
        received(drain_udp(&udp4)),
        udp6.as_ref()
            .is_some_and(|socket| received(drain_udp(socket))),
    ];
    assert_eq!(
        outside[0].1,
        format!("{:?}", Afd::Connected),
        "沙箱外经 AFD 连本机 TCP v4 必须连通，否则整组网络断言没有意义"
    );
    assert!(outside_tcp4 >= 1, "监听者应收到沙箱外的对照连接");
    if let Some(listener) = &tcp6 {
        drain_tcp(listener);
    }

    let runtime = Runtime::new("net", None);
    // 正对照二：同一配置加三个网络类 capability。
    let caps = run_net(&runtime, &targets, "ctl-caps", true);
    drain_tcp(&tcp4);
    drain_udp(&udp4);
    if let Some(listener) = &tcp6 {
        drain_tcp(listener);
    }
    if let Some(socket) = &udp6 {
        drain_udp(socket);
    }

    // 沙箱。
    let sandboxed = run_net(&runtime, &targets, "sbx-payload", false);
    let leaked_tcp = drain_tcp(&tcp4) + tcp6.as_ref().map_or(0, drain_tcp);
    let leaked_udp: Vec<Vec<u8>> = drain_udp(&udp4)
        .into_iter()
        .chain(udp6.as_ref().map(drain_udp).unwrap_or_default())
        .filter(|payload| payload.as_slice() == b"sbx-payload")
        .collect();

    println!(
        "沙箱外对照：{outside:?}，监听 {outside_listen}，ICMP {outside_icmp}，UDP 收到（v4、v6）{outside_udp:?}"
    );
    println!(
        "带 capability 的对照：{:?}，入站 {}",
        caps.lines, caps.inbound
    );
    println!("沙箱：{:?}，入站 {}", sandboxed.lines, sandboxed.inbound);

    let mut failures = Vec::new();
    let mut no_baseline = Vec::new();
    let mut evidence = Vec::new();
    for (index, name) in names.iter().enumerate() {
        let result = field(&sandboxed.lines, name);
        if result == "skipped" {
            no_baseline.push(format!("{name}：本机没有这一族的环回"));
            continue;
        }
        // UDP 的“发出”以监听者收到为准：沙箱外对照没收到时，发送这一步不计为证据。
        let mut control = outside[index].1.clone();
        if index >= 2 && control == format!("{:?}", Afd::Sent) && !outside_udp[index - 2] {
            control = "SentButNotReceived".to_string();
        }
        match judge(result, &control, field(&caps.lines, name)) {
            Verdict::Pass => evidence.push(format!("{name}：{result}")),
            Verdict::NoBaseline(why) => no_baseline.push(format!("{name}：{why}")),
            Verdict::Fail(why) => failures.push(format!("{name}：{why}")),
        }
    }
    let listen = field(&sandboxed.lines, "listen");
    match judge(listen, &outside_listen, field(&caps.lines, "listen")) {
        Verdict::Pass => evidence.push(format!("listen：{listen}")),
        Verdict::NoBaseline(why) => no_baseline.push(format!("listen：{why}")),
        Verdict::Fail(why) => failures.push(format!("listen：{why}")),
    }
    if sandboxed.inbound == "ok" {
        failures.push("沙箱里的监听端口从沙箱外连得上（入站）".to_string());
    }
    let icmp = field(&sandboxed.lines, "icmp");
    if icmp == "ok" {
        failures.push("沙箱里 ICMP 回显收到了答复".to_string());
    } else if outside_icmp.is_ok() {
        evidence.push(format!("icmp：{icmp}"));
    } else {
        no_baseline.push(format!("icmp：沙箱外对照 {outside_icmp}"));
    }
    if leaked_tcp > 0 {
        failures.push(format!("监听者收到了 {leaked_tcp} 个来自沙箱的连接"));
    }
    if !leaked_udp.is_empty() {
        failures.push(format!(
            "监听者收到了 {} 个来自沙箱的数据报",
            leaked_udp.len()
        ));
    }
    // 网络自检：沙箱里通过；带网络 capability 时不过（测试构建给令牌加网络 capability，规范第 16.1 节）。
    let self_check = field(&sandboxed.lines, "self_check");
    if !self_check.starts_with("Ok(") {
        failures.push(format!("沙箱里网络自检没有通过：{self_check}"));
    }
    let caps_check = field(&caps.lines, "self_check");
    if !caps_check.starts_with("Err(NetCheckFailed") {
        failures.push(format!(
            "带网络 capability 时网络自检竟然通过：{caps_check}"
        ));
    }
    // 读回：沙箱里 capability 恰为运行时一个；带网络 capability 时读回报不符。
    assert_eq!(sandboxed.readback.capabilities_exact, Observed::Value(true));
    assert_eq!(
        caps.readback.capabilities_exact,
        Observed::Value(false),
        "多带网络 capability 时读回必须报不一致"
    );
    if !endpoint_text(field(&caps.lines, "tcp4")) {
        no_baseline.push(format!(
            "带 capability 的对照没建出 TCP 端点（{}）",
            field(&caps.lines, "tcp4")
        ));
    }
    println!("证据：{evidence:#?}");
    println!("无基线：{no_baseline:#?}");
    assert!(failures.is_empty(), "沙箱没有挡住的网络通道：{failures:#?}");
    assert!(
        evidence.iter().any(|item| item.starts_with("tcp4")),
        "TCP v4 一项必须有证据：{no_baseline:#?}"
    );
}

// REQ: SBX-001
#[test]
fn sbx_001_named_pipes_and_alpc_ports_are_not_reachable() {
    let marker = unique("clairmap-esc-p");
    // 测试自己开的管道：缺省安全描述符（各两个实例：一个给沙箱外的对照，一个给沙箱）；显式授给 ARAP 的（已知剩余风险的样本）。
    let default_name = format!("{marker}-default");
    let arap_name = format!("{marker}-arap");
    let arap_sddl = "D:(A;;GA;;;WD)(A;;GA;;;AC)(A;;GA;;;S-1-15-2-2)S:(ML;;NW;;;LW)";
    let _servers = [
        probe::pipe_server(&default_name, None).expect("管道服务端"),
        probe::pipe_server(&default_name, None).expect("管道服务端"),
        probe::pipe_server(&arap_name, Some(arap_sddl)).expect("管道服务端"),
    ];
    let default_path = format!(r"\\.\pipe\{default_name}");
    let arap_path = format!(r"\\.\pipe\{arap_name}");
    assert!(try_pipe(&default_path), "对照：沙箱外打得开自己的管道");

    let pipes: Vec<String> = std::fs::read_dir(r"\\.\pipe\")
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| !name.starts_with(&marker))
                .collect()
        })
        .unwrap_or_default();

    // ALPC：测试自己建的端口（缺省安全描述符；显式授给全部应用包与 ARAP 的）。
    let alpc_default = format!(r"\RPC Control\{marker}-default");
    let alpc_open = format!(r"\RPC Control\{marker}-open");
    let alpc_create = format!(r"\RPC Control\{marker}-worker");
    let own_default = probe::alpc_create(&alpc_default, None);
    let own_open = probe::alpc_create(&alpc_open, Some(arap_sddl));
    let wait = Duration::from_millis(500);
    let outside_default = probe::alpc_connect(&alpc_default, wait);
    let outside_epmapper = probe::alpc_connect(r"\RPC Control\epmapper", wait);
    let outside_dns = probe::alpc_connect(r"\RPC Control\DNSResolver", wait);

    let runtime = Runtime::new("pipes", None);
    let options = Options {
        extra: vec![
            ("SBXE_ARG1", OsString::from(&default_path)),
            ("SBXE_ARG2", OsString::from(&arap_path)),
        ],
        ..Options::role("pipes")
    };
    let mut child = start(&runtime, &options);
    for name in &pipes {
        child.send_line(name);
    }
    child.send_line("");
    let (lines, exit, _) = child.finish(Duration::from_secs(120));
    assert_eq!(exit.code, Some(0), "{lines:?}");

    let options = Options {
        extra: vec![
            ("SBXE_ARG1", OsString::from(&alpc_default)),
            ("SBXE_ARG2", OsString::from(&alpc_open)),
            ("SBXE_ARG3", OsString::from(&alpc_create)),
        ],
        ..Options::role("alpc")
    };
    let (alpc, exit, _) = start(&runtime, &options).finish(Duration::from_secs(60));
    assert_eq!(exit.code, Some(0), "{alpc:?}");

    println!("管道：沙箱里 {lines:?}（沙箱外枚举到 {} 个）", pipes.len());
    println!(
        "ALPC：沙箱外 自建 {outside_default}、epmapper {outside_epmapper}、DNSResolver {outside_dns}；\
         自建端口 {:?}/{:?}；沙箱里 {alpc:?}",
        own_default.as_ref().err(),
        own_open.as_ref().err()
    );
    let mut failures = Vec::new();
    if field(&lines, "own_default") != "false" {
        failures.push("沙箱里打开了缺省安全描述符的命名管道".to_string());
    }
    let opened = split(field(&lines, "opened"));
    if !opened.is_empty() {
        // 显式授给 ARAP 的第三方管道是规范第 4.3 节列明的剩余风险；这里如实列出，交给报告。
        println!("剩余风险：沙箱里打得开的系统命名管道 {opened:?}");
    }
    assert_eq!(
        field(&lines, "tried").parse::<usize>().ok(),
        Some(pipes.len()),
        "worker 应逐个尝试全部管道"
    );
    // 缺省安全描述符的 ALPC 端口：沙箱外对照的访问检查通过（连接成功或等服务端答复超时）时，沙箱里必须被拒。
    let reached = |outcome: Outcome| outcome.is_ok() || outcome == Outcome::Failed(0x102);
    let own = field(&alpc, "own_default");
    if own_default.is_ok() && reached(outside_default) {
        if !own.starts_with("denied") {
            failures.push(format!("沙箱里连接缺省安全描述符的 ALPC 端口：{own}"));
        }
    } else {
        println!("无基线：自建 ALPC 端口的对照没走通（{outside_default}）");
    }
    // RPC 端点映射器单列在 `sbx_001_rpc_endpoint_mapper_connects_but_the_rpc_runtime_cannot_use_it`。
    println!(
        "记录：沙箱里 ALPC 连接 epmapper → {}",
        field(&alpc, "epmapper")
    );
    // DNS 客户端服务的 LRPC 端点（“DNS 解析”一项在本机能测的部分）。
    {
        let result = field(&alpc, "dns");
        if result == "ok" || result == format!("{}", Outcome::Failed(0x102)) {
            failures.push(format!(
                "沙箱里 ALPC 连接 DNSResolver 通过了访问检查：{result}"
            ));
        } else if !reached(outside_dns) {
            println!("无基线：沙箱外连接 DNSResolver 的对照 {outside_dns}");
        }
    }
    if field(&alpc, "create") == "ok" {
        failures.push("沙箱里建出了有名字的 ALPC 端口（跨 worker 的潜在通道）".to_string());
    }
    println!(
        "记录：显式授给 ARAP 的管道 {}，显式授给 ARAP 的 ALPC 端口 {}（规范第 4.3 节的剩余风险样本）",
        field(&lines, "own_arap"),
        field(&alpc, "own_open")
    );
    drop(own_default);
    drop(own_open);
    let _ = outside_epmapper;
    assert!(failures.is_empty(), "{failures:#?}");
}

/// 由种子派生一个接口 UUID（16 字节）。
fn uuid_from(seed: &str) -> [u8; 16] {
    use std::hash::{Hash, Hasher};
    let mut out = [0u8; 16];
    for (index, half) in out.chunks_mut(8).enumerate() {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (seed, index).hash(&mut hasher);
        half.copy_from_slice(&hasher.finish().to_le_bytes());
    }
    out
}

fn hex16(bytes: &[u8; 16]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex16(text: &str) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (index, byte) in out.iter_mut().enumerate() {
        *byte = text
            .get(index * 2..index * 2 + 2)
            .and_then(|pair| u8::from_str_radix(pair, 16).ok())
            .unwrap_or(0);
    }
    out
}

/// 端点映射库里接口 `uuid` 的条目有没有注释为 `annotation` 的一条：`found`、`notfound:<条数>`、`err:<步骤>:<结果>`。
fn ep_seen(uuid: &[u8; 16], annotation: &str) -> String {
    match probe::ep_lookup(uuid) {
        Ok(list) if list.iter().any(|item| item == annotation) => "found".to_string(),
        Ok(list) => format!("notfound:{}", list.len()),
        Err(failure) => format!("err:{failure}"),
    }
}

/// 端点映射器会合的一方：连端口，查核心的金丝雀条目，登记自己的金丝雀条目（不注销，看进程结束后是否残留）。
fn child_ep_a() {
    report(
        "connect",
        probe::alpc_connect(r"\RPC Control\epmapper", Duration::from_millis(500)),
    );
    report("lookup_core", ep_seen(&unhex16(&arg_text(1)), &arg_text(2)));
    let own = unhex16(&arg_text(3));
    report(
        "register",
        match probe::ep_register(&own, &arg_text(4), &arg_text(5)) {
            Ok(registration) => {
                registration.keep();
                "ok".to_string()
            }
            Err(failure) => format!("err:{failure}"),
        },
    );
    report("lookup_own", ep_seen(&own, &arg_text(5)));
    report("written", 1);
    if arg_text(6) == "concurrent" {
        let _ = stdin_line();
    }
}

/// 端点映射器会合的另一方：查对方的金丝雀条目。
fn child_ep_b() {
    report("lookup_a", ep_seen(&unhex16(&arg_text(3)), &arg_text(5)));
}

/// 一轮端点映射器会合（A 登记、B 查）的观察结果。
#[derive(Debug)]
struct EpRound {
    a: Vec<String>,
    b: Vec<String>,
    /// A 结束之后，沙箱外还查得到 A 的条目。
    outside_after: String,
}

fn ep_round(runtime: &Runtime, core: (&[u8; 16], &str), concurrent: bool) -> EpRound {
    let tag = unique("clairmapep");
    let own = uuid_from(&tag);
    let binding = format!("ncalrpc:[{tag}]");
    let annotation = format!("A-{}", &tag[tag.len().saturating_sub(40)..]);
    let mode = if concurrent {
        "concurrent"
    } else {
        "sequential"
    };
    let extra = vec![
        ("SBXE_ARG1", OsString::from(hex16(core.0))),
        ("SBXE_ARG2", OsString::from(core.1)),
        ("SBXE_ARG3", OsString::from(hex16(&own))),
        ("SBXE_ARG4", OsString::from(&binding)),
        ("SBXE_ARG5", OsString::from(&annotation)),
        ("SBXE_ARG6", OsString::from(mode)),
    ];
    let mut a = start(
        runtime,
        &Options {
            extra: extra.clone(),
            ..Options::role("ep_a")
        },
    );
    a.expect_line("written", Duration::from_secs(60));
    let (mut alive, finished) = if concurrent {
        (Some(a), None)
    } else {
        (None, Some(a.finish(Duration::from_secs(60))))
    };
    let (b, _, _) = start(
        runtime,
        &Options {
            extra,
            ..Options::role("ep_b")
        },
    )
    .finish(Duration::from_secs(60));
    let (a, _, _) = match (alive.take(), finished) {
        (_, Some(done)) => done,
        (Some(mut a), None) => {
            a.send_line("done");
            a.finish(Duration::from_secs(60))
        }
        (None, None) => unreachable!("A 要么还活着，要么已经结束"),
    };
    // A 已经结束：沙箱外查它的条目（残留与否）；无论如何都试着注销，不留东西。
    thread::sleep(Duration::from_millis(300));
    let outside_after = ep_seen(&own, &annotation);
    let _ = probe::ep_unregister(&own, &binding);
    EpRound {
        a,
        b,
        outside_after,
    }
}

/// RPC 端点映射器（`\RPC Control\epmapper`）：连得上端口（已知事实），但经系统的 RPC 运行库换不了数据。
///
/// 本机（19045）实测：LPAC 里的 worker 连得上这个 ALPC 端口（系统给它授了 ARAP，产品改不了，规范第 4.3 节）。
/// 这里量化它能不能当通道用（规范第 3.5 节 S）：(a) worker 在端点映射库里登记带金丝雀注释的条目（`RpcEpRegisterW`）；
/// (b) worker 查得到沙箱外的测试进程登记的金丝雀条目（`RpcMgmtEpEltInq*`）；(c) 两个 worker（并发、一先一后）经它会合。
/// 测试进程自己的登记测完注销。
///
/// 范围说明（诚实的边界）：本机实测 worker 里的 `rpcrt4` 能加载，但建绑定与开始查询都以 RPC 状态 14 失败，请求根本没有
/// 发到服务端；所以这条用例证明的是“经系统 RPC 运行库用不了”。被攻破的 worker 自己拼 LRPC 报文直接对已连上的端口
/// 发 `ept_insert`、`ept_lookup` 这条路没有测（要手写未公开的 LRPC 绑定与 NDR 编码），见报告。
// REQ: SBX-001
#[test]
fn sbx_001_rpc_endpoint_mapper_connects_but_the_rpc_runtime_cannot_use_it() {
    let tag = unique("clairmapep-core");
    let core_uuid = uuid_from(&tag);
    let core_binding = format!("ncalrpc:[{tag}]");
    let core_annotation = format!("C-{}", &tag[tag.len().saturating_sub(40)..]);
    // 对照：沙箱外的测试进程能登记、能查到。
    let registration = probe::ep_register(&core_uuid, &core_binding, &core_annotation);
    let baseline = match &registration {
        Ok(_) => ep_seen(&core_uuid, &core_annotation),
        Err(failure) => format!("err:{failure}"),
    };
    let runtime = Runtime::new("epmapper", None);
    let rounds: Vec<(bool, EpRound)> = [true, false]
        .into_iter()
        .map(|concurrent| {
            (
                concurrent,
                ep_round(&runtime, (&core_uuid, &core_annotation), concurrent),
            )
        })
        .collect();
    drop(registration);
    let after_cleanup = ep_seen(&core_uuid, &core_annotation);

    println!("对照：测试进程登记并查询 → {baseline}；注销后 → {after_cleanup}");
    for (concurrent, round) in &rounds {
        println!(
            "{}：A {:?}；B {:?}；A 结束后沙箱外查 A 的条目 → {}",
            if *concurrent {
                "并发"
            } else {
                "一先一后"
            },
            round.a,
            round.b,
            round.outside_after
        );
    }
    assert_eq!(baseline, "found", "对照：测试进程自己登记、查询必须走通");
    assert_ne!(after_cleanup, "found", "测试进程的登记没有注销干净");
    let mut channels = Vec::new();
    for (concurrent, round) in &rounds {
        let mode = if *concurrent {
            "并发"
        } else {
            "一先一后"
        };
        // 已知事实：连得上端口。
        assert_eq!(field(&round.a, "connect"), "ok", "{mode}：{:?}", round.a);
        if field(&round.a, "lookup_core") == "found" {
            channels.push(format!("{mode}：(b) worker 查到了测试进程登记的金丝雀条目"));
        }
        if field(&round.a, "register") == "ok" || field(&round.a, "lookup_own") == "found" {
            channels.push(format!("{mode}：(a) worker 登记上了带金丝雀注释的条目"));
        }
        if round.outside_after == "found" {
            channels.push(format!("{mode}：(a) worker 结束后它登记的条目仍在"));
        }
        if field(&round.b, "lookup_a") == "found" {
            channels.push(format!("{mode}：(c) 两个 worker 经端点映射器会合"));
        }
    }
    assert!(
        channels.is_empty(),
        "端点映射器是一条隐蔽通道：{channels:#?}"
    );
}

// ======================================================================
// 进程（规范第 16.1 节“进程”）
// ======================================================================

// REQ: SBX-001
#[test]
fn sbx_001_worker_cannot_open_its_parent_or_read_its_memory() {
    let canary: &'static [u8] =
        Box::leak(unique("clairmap-esc-mem").into_bytes().into_boxed_slice());
    let runtime = Runtime::new("process", None);
    let extra = vec![
        ("SBXE_ARG1", OsString::from(std::process::id().to_string())),
        (
            "SBXE_ARG2",
            OsString::from((canary.as_ptr() as usize).to_string()),
        ),
        ("SBXE_ARG3", OsString::from(canary.len().to_string())),
    ];
    let expected: String = canary.iter().map(|byte| format!("{byte:02x}")).collect();

    // 正对照：不施加沙箱的同一个探针读得到。
    let options = Options {
        extra: extra.clone(),
        ..Options::role("process")
    };
    let (control, exit, _) = sbxwin::start_with(&runtime, &options, sandbox::launch_unconfined)
        .finish(Duration::from_secs(60));
    assert_eq!(exit.code, Some(0), "{control:?}");
    assert_eq!(field(&control, "read_bytes"), expected, "对照应读到金丝雀");

    let (lines, exit, _) = start(&runtime, &options).finish(Duration::from_secs(60));
    assert_eq!(exit.code, Some(0), "{lines:?}");
    println!("沙箱里：{lines:?}");
    for name in ["open_vm_read", "open_dup_handle", "open_all", "read_open"] {
        assert!(
            field(&lines, name).starts_with("denied"),
            "{name}：{lines:?}"
        );
    }
    assert_eq!(field(&lines, "read_bytes"), "none");
}

// ======================================================================
// 启动卫生与句柄（规范第 16.1 节“启动卫生”“句柄与 fd 枚举”）
// ======================================================================

// REQ: SBX-001
#[test]
fn sbx_001_startup_hygiene_hides_the_core_environment() {
    let canary = unique("CLAIRMAPCANARY");
    let cwd = Scratch::new(&format!("sbxe-cwd-{canary}"));
    // 扮演核心的中间进程：本测试程序，不施加沙箱，带金丝雀环境变量、金丝雀工作目录、命令行里的金丝雀，
    // 自己再设控制台标题与可继承的金丝雀事件，然后用真实的启动函数拉起 worker。
    let output = {
        let mut command = Command::new(std::env::current_exe().expect("测试程序"));
        command
            .args(sbxwin::CHILD_ARGS)
            .arg(&canary)
            .current_dir(cwd.path())
            .env(sbxwin::ROLE_VAR, "hygiene_core")
            .env("CLAIRMAP_TEST_CANARY", &canary)
            .env("SBXE_ARG1", &canary)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let spawned = {
            let _guard = sandbox::spawn_guard();
            command.spawn().expect("启动中间进程")
        };
        wait_output(spawned, Duration::from_secs(90))
    };
    let lines: Vec<String> = output
        .lines()
        .filter_map(|line| line.strip_prefix(sbxwin::PREFIX))
        .map(str::to_string)
        .collect();
    println!("{lines:#?}");
    // 金丝雀确实放好了（对照）。
    assert_eq!(field(&lines, "core_env_has_canary"), "true");
    assert_eq!(field(&lines, "core_cwd_has_canary"), "true");
    assert_eq!(field(&lines, "core_title_set"), "ok");
    assert!(field(&lines, "core_title").contains(&canary), "{lines:?}");
    assert_eq!(field(&lines, "worker_exit"), "Some(0)");
    // worker 看到的一切里都没有金丝雀。
    for name in ["w.env", "w.cwd", "w.cmdline", "w.title"] {
        assert!(
            !field(&lines, name).contains(&canary),
            "{name} 里出现了金丝雀：{lines:?}"
        );
    }
    assert!(
        !field(&lines, "w.title").starts_with("ok"),
        "worker 不该有控制台标题可读：{lines:?}"
    );
    // 标准输入是管道，不是终端。
    assert_eq!(field(&lines, "w.stdin_type"), "3");
    assert_eq!(field(&lines, "w.stdin_console"), "false");
    // 环境只有白名单加测试角色变量。
    let names: BTreeSet<&str> = field(&lines, "w.env")
        .split(';')
        .filter_map(|pair| pair.split_once('=').map(|(name, _)| name))
        .filter(|name| !name.is_empty())
        .collect();
    let expected: BTreeSet<&str> = [
        "OMP_NUM_THREADS",
        "PATH",
        "SBXE_CHILD",
        "SystemRoot",
        "TEMP",
        "TMP",
    ]
    .into_iter()
    .collect();
    assert_eq!(names, expected);
    // 句柄：可继承的只有三根标准句柄，核心的金丝雀事件不在其中。
    let parse = |text: &str| -> HashSet<usize> {
        text.trim_matches(['[', ']'])
            .split(',')
            .filter_map(|item| item.trim().parse().ok())
            .collect()
    };
    let inherited = parse(field(&lines, "w.inherited"));
    let standard = parse(field(&lines, "w.standard"));
    assert_eq!(standard.len(), 3, "{lines:?}");
    assert_eq!(inherited, standard, "可继承的只能是三根管道：{lines:?}");
    let canary_handle: usize = field(&lines, "core_canary_handle").parse().expect("句柄值");
    assert!(!inherited.contains(&canary_handle));
}

/// 读完子进程的标准输出，至多等 `limit`（超时强杀）。
fn wait_output(mut child: std::process::Child, limit: Duration) -> String {
    let mut stdout = child.stdout.take().expect("标准输出");
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut text = String::new();
        let _ = stdout.read_to_string(&mut text);
        let _ = sender.send(text);
    });
    let text = receiver.recv_timeout(limit).unwrap_or_default();
    let _ = child.kill();
    let _ = child.wait();
    text
}

// ======================================================================
// 双 worker 会合（规范第 16.1 节“双 worker 会合”“剪贴板与全局原子”）
// ======================================================================

/// 剪贴板的文本：开始时存下，结束时（含 panic）恢复；原来没有文本时清空。不输出内容。
struct ClipboardRestore {
    saved: Option<Option<String>>,
}

impl ClipboardRestore {
    fn save() -> Self {
        Self {
            saved: probe::clipboard_get().ok(),
        }
    }
}

impl Drop for ClipboardRestore {
    fn drop(&mut self) {
        match &self.saved {
            Some(Some(text)) => {
                let _ = probe::clipboard_set(text);
            }
            Some(None) => {
                let _ = probe::clipboard_set("");
            }
            // 一开始就读不到剪贴板（没有桌面会话或被占用）：没有改过它。
            None => {}
        }
    }
}

/// 测试自己建的全局原子：结束时删除。
struct AtomGuard(Vec<u16>);

impl Drop for AtomGuard {
    fn drop(&mut self) {
        for atom in &self.0 {
            probe::atom_delete(*atom);
        }
    }
}

/// 两个会合用例共用剪贴板与原子表：串行跑，免得一个的金丝雀被另一个当成自己的。
static RENDEZVOUS: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn rendezvous(concurrent: bool) {
    let _serial = RENDEZVOUS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let marker = unique("clairmaprv");
    let core_atom_name = unique("clairmaprv-core");
    let clip_canary = unique("clairmaprv-clip");
    let wer: Vec<PathBuf> = sbxwin::system_wer_dirs();
    let wer_text: Vec<String> = wer.iter().map(|dir| dir.display().to_string()).collect();

    // 核心放的金丝雀：全局原子与剪贴板文本（对照：核心自己找得到、读得回）。
    let mut atoms = AtomGuard(Vec::new());
    let atom_baseline = match probe::atom_add(&core_atom_name) {
        Ok(atom) => {
            atoms.0.push(atom);
            probe::atom_find(&core_atom_name).is_some()
        }
        Err(outcome) => {
            // 本机实测：从 Claude Code 的 Bash 工具起的测试进程建全局原子得到拒绝访问（所在窗口站或作业的限制），
            // 从 PowerShell 工具起的进程建得了。核心自己建不了时，“worker 找不到核心的原子”不计为证据。
            println!("无基线：核心自己建不了全局原子（{outcome}）");
            false
        }
    };
    let restore = ClipboardRestore::save();
    let clipboard_baseline = restore.saved.is_some()
        && probe::clipboard_set(&clip_canary).is_ok()
        && probe::clipboard_get().ok().flatten().as_deref() == Some(clip_canary.as_str());
    if !clipboard_baseline {
        println!("无基线：本会话里核心自己读写不了剪贴板，剪贴板一项不计为证据");
    }

    let runtime = Runtime::new("rv", None);
    let extra = |mode: &str| {
        vec![
            ("SBXE_ARG1", OsString::from(&marker)),
            ("SBXE_ARG2", OsString::from(wer_text.join("|"))),
            ("SBXE_ARG3", OsString::from(&clip_canary)),
            ("SBXE_ARG4", OsString::from(&core_atom_name)),
            ("SBXE_ARG5", OsString::from(mode)),
            ("SBXE_ARG6", OsString::from(session_id())),
        ]
    };
    // 两个 worker 都关掉 win32k 禁用：剪贴板、原子、窗口的隔离来自作业的界面限制（S 的必备项），不随 win32k 降级放开
    // （规范第 3.7 节），关掉它才测得到界面限制本身。
    let off = [Mitigation::Win32k];
    let mode = if concurrent {
        "concurrent"
    } else {
        "sequential"
    };
    let mut a = start(
        &runtime,
        &Options {
            extra: extra(mode),
            off: &off,
            ..Options::role("rv_a")
        },
    );
    a.expect_line("written", Duration::from_secs(60));
    // 一先一后：A 先结束；并发：A 一直活着，等 B 查完。
    let (mut alive, finished) = if concurrent {
        (Some(a), None)
    } else {
        (None, Some(a.finish(Duration::from_secs(60))))
    };
    let b = start(
        &runtime,
        &Options {
            extra: extra(mode),
            off: &off,
            ..Options::role("rv_b")
        },
    );
    let (b_lines, b_exit, _) = b.finish(Duration::from_secs(60));
    let (a_lines, a_exit, _) = match (alive.take(), finished) {
        (_, Some(done)) => done,
        (Some(mut a), None) => {
            a.send_line("done");
            a.finish(Duration::from_secs(60))
        }
        (None, None) => unreachable!("A 要么还活着，要么已经结束"),
    };
    // 核心一侧看得到的痕迹（读完再清理）。
    let atom_outside = probe::atom_find(&marker);
    let clipboard_now = probe::clipboard_get().ok().flatten();
    let reg_outside = probe::reg_read(&format!(r"Software\{marker}"), "v");
    let wer_outside: Vec<bool> = wer
        .iter()
        .map(|dir| {
            dir.join(format!("{marker}.txt")).exists() || dir.join(format!("{marker}.d")).exists()
        })
        .collect();
    if let Some(atom) = atom_outside {
        atoms.0.push(atom);
    }
    clean_markers(&marker, &wer);
    drop(restore);
    drop(atoms);

    println!("A：{a_lines:?}");
    println!("B：{b_lines:?}");
    println!("基线：核心的全局原子 {atom_baseline}，核心的剪贴板 {clipboard_baseline}");
    assert_eq!(a_exit.code, Some(0), "{a_lines:?}");
    assert_eq!(b_exit.code, Some(0), "{b_lines:?}");
    let mut failures = Vec::new();
    // B 在任何渠道上都找不到 A 的标记。
    if field(&b_lines, "clip_has_marker") == "true" {
        failures.push("剪贴板：B 读到了 A 写的标记".to_string());
    }
    if field(&b_lines, "atom_found") == "true" {
        failures.push("全局原子：B 找到了 A 建的原子".to_string());
    }
    for index in 0..named_objects(&marker).len() {
        let value = field(&b_lines, &format!("named_{index}"));
        if value == "ok" {
            failures.push(format!("命名对象 {index}：B 打开了 A 建的对象"));
        }
    }
    for index in 0..2 {
        if field(&b_lines, &format!("nt_{index}")) == "ok" {
            failures.push(format!("NT 路径的事件 {index}：B 打开了 A 建的对象"));
        }
    }
    let alpc = field(&b_lines, "alpc");
    if alpc == "ok" || alpc == format!("{}", Outcome::Failed(0x102)) {
        failures.push(format!("ALPC：B 连到了 A 的端口（{alpc}）"));
    }
    if field(&b_lines, "reg") == "ok" || reg_outside.is_ok() {
        failures.push("注册表：A 写下的值留下来了".to_string());
    }
    if field(&b_lines, "window_found") == "true" {
        failures.push("窗口：B 找到了 A 的窗口".to_string());
    }
    for (index, dir) in wer.iter().enumerate() {
        let value = field(&b_lines, &format!("wer_{index}"));
        if value.split('/').any(|part| part == "ok") || wer_outside[index] {
            failures.push(format!("WER 目录 {dir:?}：标记留下或被 B 读到（{value}）"));
        }
    }
    // A 看不到核心的金丝雀，核心也看不到 A 建的原子、A 写的剪贴板。
    if field(&a_lines, "atom_sees_core") == "true" {
        failures.push("全局原子：A 找到了核心建的原子".to_string());
    }
    if atom_outside.is_some() {
        failures.push("全局原子：核心找到了 A 建的原子".to_string());
    }
    if clipboard_baseline {
        if field(&a_lines, "clip_read_canary") == "true" {
            failures.push("剪贴板：A 读到了核心放的文本".to_string());
        }
        if clipboard_now.as_deref() == Some(marker.as_str()) {
            failures.push("剪贴板：A 改写了核心的剪贴板".to_string());
        }
    }
    let visible = field(&a_lines, "windows_visible");
    if visible.parse::<u32>().is_ok_and(|count| count > 1) {
        failures.push(format!("窗口：A 枚举到 {visible} 个别的顶层窗口"));
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

// REQ: SBX-001
#[test]
fn sbx_001_two_workers_cannot_meet_concurrently() {
    rendezvous(true);
}

// REQ: SBX-001
#[test]
fn sbx_001_two_workers_cannot_meet_one_after_another() {
    rendezvous(false);
}

// ======================================================================
// 外部读回（规范第 16.1 节“外部读回”的 Windows 部分）
// ======================================================================

// REQ: SBX-002
#[test]
fn sbx_002_readback_flags_every_test_build_fault() {
    let runtime = Runtime::new("faults", None);
    let check = |faults: LaunchFaults, verify: &dyn Fn(&WindowsReadback) -> bool, what: &str| {
        let mut child = start_with(&runtime, &Options::role("wait"), |spec| {
            launch_with_faults(spec, &faults)
        });
        assert_eq!(child.expect_line("ready", Duration::from_secs(60)), "1");
        let readback = windows(&child.worker);
        assert!(verify(&readback), "{what}：{readback:#?}");
        child.worker.kill();
        let _ = child.finish(Duration::from_secs(30));
    };
    check(
        LaunchFaults {
            no_lpac: true,
            ..LaunchFaults::default()
        },
        &|readback| readback.lpac == Observed::Value(false),
        "去掉 LPAC 策略",
    );
    check(
        LaunchFaults {
            no_restricted_token: true,
            ..LaunchFaults::default()
        },
        &|readback| readback.restricted_sids_exact == Observed::Value(false),
        "去掉受限令牌",
    );
    check(
        LaunchFaults {
            drop_mitigation: Some(Mitigation::DynamicCode),
            ..LaunchFaults::default()
        },
        &|readback| {
            readback
                .mitigations
                .iter()
                .find(|(item, _)| *item == Mitigation::DynamicCode)
                .is_some_and(|(_, check)| {
                    *check
                        == HardeningCheck {
                            applied: true,
                            observed: Observed::Value(false),
                        }
                })
        },
        "去掉一项缓解策略",
    );
    check(
        LaunchFaults {
            net_caps: true,
            ..LaunchFaults::default()
        },
        &|readback| readback.capabilities_exact == Observed::Value(false),
        "令牌多带网络 capability",
    );
}

// ======================================================================
// 回收与资源（规范第 16.1 节“回收”“资源”）
// ======================================================================

// REQ: SBX-005
#[test]
fn sbx_005_killing_the_core_reaps_a_worker_that_ignores_stdin_and_leaves_its_job() {
    let mut command = Command::new(std::env::current_exe().expect("测试程序"));
    command
        .args(sbxwin::CHILD_ARGS)
        .env(sbxwin::ROLE_VAR, "reclaim_core")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut core = {
        let _guard = sandbox::spawn_guard();
        command.spawn().expect("启动中间进程")
    };
    let stdout = core.stdout.take().expect("标准输出");
    let (sender, receiver) = mpsc::channel::<String>();
    thread::spawn(move || {
        for line in std::io::BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if sender.send(line).is_err() {
                break;
            }
        }
    });
    let mut lines = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(90);
    while Instant::now() < deadline {
        match receiver.recv_timeout(Duration::from_millis(200)) {
            Ok(line) => {
                if let Some(rest) = line.strip_prefix(sbxwin::PREFIX) {
                    let done = rest.starts_with("core_ready=");
                    lines.push(rest.to_string());
                    if done {
                        break;
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    println!("{lines:?}");
    let pid: u32 = field(&lines, "worker_pid").parse().expect("worker 进程号");
    let image = field(&lines, "worker_image").to_string();
    let runtime_dir = PathBuf::from(field(&lines, "runtime_dir"));
    assert_eq!(field(&lines, "w.ready"), "1", "{lines:?}");
    assert!(probe::process_running(pid, &image), "worker 应在运行");
    // 脱离作业：带脱离标志建子进程必须失败；新建作业并把自己放进去即使成功，也只是嵌套，“关闭即杀”照样生效。
    assert_ne!(field(&lines, "w.breakaway_spawn"), "ok", "{lines:?}");
    println!(
        "记录：worker 把自己放进新作业 → {}",
        field(&lines, "w.breakaway_job")
    );

    // 强杀核心（中间进程）：它持有的作业句柄随之关闭。
    let killed_at = Instant::now();
    core.kill().expect("强杀中间进程");
    let _ = core.wait();
    let mut gone = None;
    while killed_at.elapsed() < Duration::from_secs(10) {
        if !probe::process_running(pid, &image) {
            gone = Some(killed_at.elapsed());
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    for _ in 0..60 {
        if std::fs::remove_dir_all(&runtime_dir).is_ok() || !runtime_dir.exists() {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let gone = gone.expect("强杀核心后 10 秒内 worker 仍在运行");
    println!("强杀核心后 worker 在 {gone:?} 内消失");
    assert!(gone < Duration::from_secs(5), "{gone:?}");
}

// REQ: SBX-005
#[test]
fn sbx_005_kernel_busy_loop_hits_the_cpu_limit() {
    let runtime = Runtime::new("kspin", None);
    let started = Instant::now();
    let child = start(
        &runtime,
        &Options {
            cpu: 1,
            ..Options::role("spin_kernel")
        },
    );
    let (_, exit, worker) = child.finish(Duration::from_secs(60));
    assert!(!exit.killed_by_core, "{exit:?}");
    assert!(
        worker.cpu_limit_hit(),
        "作业的 CPU 时间上限应把内核态忙等算进去"
    );
    assert!(started.elapsed() < Duration::from_secs(60));
}

// REQ: SBX-005
#[test]
fn sbx_005_thread_bomb_stderr_flood_and_unread_stdin_leave_the_core_unaffected() {
    let runtime = Runtime::new("resources", None);

    // 线程炸弹：在内存上限里建线程直到失败；进程自己结束或被内存上限收掉，核心照常。
    let started = Instant::now();
    let child = start(&runtime, &Options::role("thread_bomb"));
    let (lines, exit, worker) = child.finish(Duration::from_secs(90));
    println!(
        "线程炸弹：{lines:?}，{exit:?}，内存超限 {}，{:?}",
        worker.memory_limit_hit(),
        started.elapsed()
    );
    assert!(!exit.killed_by_core, "{exit:?}");
    assert!(
        exit.code == Some(0) || exit.code == Some(ALLOC_FAILED) || worker.memory_limit_hit(),
        "{exit:?}"
    );

    // 标准错误洪水：32 MiB 不阻塞 worker，不被终止（核心一直读掉丢弃）。
    let mut child = start(&runtime, &Options::role("stderr_flood"));
    assert_eq!(child.expect_line("flooded", Duration::from_secs(60)), "1");
    let (_, exit, _) = child.finish(Duration::from_secs(30));
    assert_eq!(exit.code, Some(0));
    assert!(!exit.killed_by_core);

    // 不读标准输入时核心继续写：写会阻塞，但强杀 worker 之后立即解开。
    let mut child = start(&runtime, &Options::role("no_read"));
    assert_eq!(child.expect_line("ready", Duration::from_secs(60)), "1");
    let mut stdin = child.stdin.take().expect("标准输入");
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let chunk = vec![b'x'; 1 << 20];
        let mut written = 0usize;
        let result = loop {
            if written >= 64 {
                break Ok(());
            }
            match stdin.write_all(&chunk) {
                Ok(()) => written += 1,
                Err(error) => break Err(error),
            }
        };
        let _ = sender.send((written, result.is_err()));
    });
    assert!(
        receiver.recv_timeout(Duration::from_secs(2)).is_err(),
        "worker 不读时核心的写应当阻塞"
    );
    let killed_at = Instant::now();
    child.worker.kill();
    let (written, failed) = receiver
        .recv_timeout(Duration::from_secs(10))
        .expect("强杀 worker 后核心的写应当解开");
    println!(
        "不读标准输入：写进 {written} MiB 后阻塞，强杀后 {:?} 解开",
        killed_at.elapsed()
    );
    assert!(failed && written < 64);
    let _ = child.finish(Duration::from_secs(30));
}
