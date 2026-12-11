//! 沙箱 worker（ADR-0034 第 7 节；sandbox 规范第 4.6、7、8 节）。
//!
//! 由核心在沙箱里启动：工作目录是 `runtime` 子目录，命令行只有 `<种类标识> <协议版本>` 两个固定参数，
//! 环境由核心从空白构造。启动序列（规范第 4.6、7.2 节）：
//!
//! 1. 第一行：进程加固与不可转储（`confine::first_line`），随即装 panic 钩子；
//! 2. 固定参数；
//! 3. 预加载（期间不建线程）；
//! 4. 线程检查、列出 fd、锁死（`confine::lock_down`）；
//! 5. fd 自检、路径自检，最后是网络自检；
//! 6. 再查一次线程，发 `hello`，进入会话（[`session`]）。
//!
//! 第 1–5 步任何一步失败都不发 `hello`，以契约登记的保留退出码经 `confine::exit_reserved` 立即结束
//! （规范第 6.4、8.9 节；映射见 [`startup::exit_code_for`]）。正式种类（`selfcheck`，以及切片 4 起的解析种类）
//! 只能走这条路：平台层的锁死或自检还是占位、返回“不支持”时，按规范以保留退出码失败，不绕开。
//!
//! 只在 `test-kinds` 构建里，测试种类可以带第三个固定参数 `unconfined`，跳过第 4、5 步（线程检查照做），
//! `hello` 如实报告未锁死（[`startup::unconfined_hello`]）。
//!
//! 本进程不向标准错误写任何东西；标准输出只承载协议帧（红线 1）。本 crate 不写 unsafe。
//
// 全局分配器（规范第 6.4 节，W1）：见下面的 `ALLOCATOR`，任何一次分配失败都以 `alloc_failed` 保留退出码结束进程。

// 取数、占位解析器与 IR 产出：发布构建里 `selfcheck` 只用到会话的 hello 与 probe 部分，`text` 种类的真解析器随轨道 T1–T3
// 接上；为免发布构建报未使用，这几个模块现在放行 dead_code（接上后去掉）。
#[cfg_attr(not(feature = "test-kinds"), allow(dead_code))]
mod emit;
#[cfg_attr(not(feature = "test-kinds"), allow(dead_code))]
mod frame;
#[cfg(test)]
mod fuzz_tests;
#[cfg_attr(not(feature = "test-kinds"), allow(dead_code))]
mod input;
mod kinds;
#[cfg_attr(not(feature = "test-kinds"), allow(dead_code))]
mod protocol;
#[cfg_attr(not(feature = "test-kinds"), allow(dead_code))]
mod session;
mod startup;
#[cfg_attr(not(feature = "test-kinds"), allow(dead_code))]
mod text;
mod threads;

use std::ffi::OsString;
use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;

use clairmap_contracts::worker::{
    Hello, NET_CHECK_TARGET, NET_CHECK_TIMEOUT_MS, WorkerKind, exit_code,
};
use clairmap_platform::sandbox::confine::{self, ConfineError, LockSpec, ReservedExitAlloc};

use crate::protocol::Role;
use crate::startup::{Confinement, Step, exit_code_for};

/// worker 的全局分配器：转给系统分配器，分配失败不返回空指针、不走 abort，而是以 `alloc_failed` 保留退出码直接结束进程
/// （核心据此记 `memory_limit`）。`unsafe impl GlobalAlloc` 在平台层（本 crate 不写 unsafe）。
#[global_allocator]
static ALLOCATOR: ReservedExitAlloc = ReservedExitAlloc::new(exit_code::ALLOC_FAILED);

/// Linux 上 Landlock 另外只读授权的设备文件（规范第 3.3 节）。
#[cfg(target_os = "linux")]
const READ_FILES: &[&str] = &["/dev/null", "/dev/urandom"];
#[cfg(not(target_os = "linux"))]
const READ_FILES: &[&str] = &[];

fn main() {
    // 规范第 4.6 节第 1 步：必须是 main 的第一行。
    if let Err(error) = confine::first_line() {
        fail(Step::FirstLine, &error);
    }
    // panic 不展开、不 abort、不写标准错误：直接以 PANIC 保留码结束整个进程（规范第 6.4 节）。
    // panic 信息可能含不可信内容，钩子不读它。
    std::panic::set_hook(Box::new(|_| confine::exit_reserved(exit_code::PANIC)));

    // 固定参数（种类标识、协议版本）。不回显任何参数内容。
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let Ok(launch) = startup::parse_args(&args) else {
        confine::exit_reserved(Step::Args.fallback_code());
    };
    let kind = launch.kind;

    // 第 2 步：预加载（期间不得创建任何线程）。
    if preload(&kind).is_err() {
        confine::exit_reserved(Step::Preload.fallback_code());
    }

    let hello = match launch.confinement {
        Confinement::Applied => confine_and_check(&kind),
        Confinement::Unconfined => startup::unconfined_hello(&kind),
    };

    // 发 hello 之前再查一次：锁死之后也不该有人建过线程。
    if let Err(error) = startup::thread_check(threads::spawned()) {
        fail(Step::LockDown, &error);
    }

    let code = run(&kind, hello, launch.structure);
    if code != 0 {
        std::process::exit(code);
    }
}

/// 第 3–7 步：线程检查、列出 fd、锁死、各项自检，网络自检在最后。全部通过才得到 `hello`。
fn confine_and_check(kind: &WorkerKind) -> Hello {
    // 第 3 步：锁死前不得有别的线程（Linux 上 lock_down 另读 /proc/self/status）。
    if let Err(error) = startup::thread_check(threads::spawned()) {
        fail(Step::LockDown, &error);
    }
    // 锁死前列出全部 fd（之后 /proc 不可读）。
    let fds = confine::list_fds().unwrap_or_else(|error| fail(Step::FdSnapshot, &error));

    // 第 4–6 步：锁死。runtime 子目录就是核心给的工作目录（规范第 3.4 节第 2 条）。
    let Ok(runtime_dir) = std::env::current_dir() else {
        confine::exit_reserved(Step::LockDown.fallback_code());
    };
    let read_files: Vec<&Path> = READ_FILES.iter().map(Path::new).collect();
    let spec = LockSpec {
        runtime_dir: &runtime_dir,
        read_files: &read_files,
        lockable: lockable(kind),
    };
    let locked = confine::lock_down(&spec).unwrap_or_else(|error| fail(Step::LockDown, &error));

    // 第 7 步：自检，网络自检在最后。
    if let Err(error) = confine::fd_self_check(&fds) {
        fail(Step::FdCheck, &error);
    }
    if let Err(error) = confine::path_self_check(&spec) {
        fail(Step::PathCheck, &error);
    }
    let target = SocketAddr::from(NET_CHECK_TARGET);
    let timeout = Duration::from_millis(u64::from(NET_CHECK_TIMEOUT_MS));
    let net = confine::net_self_check(target, timeout)
        .unwrap_or_else(|error| fail(Step::NetCheck, &error));

    startup::confined_hello(kind, &locked, net)
}

/// 第 8 步起：发 `hello`，进入会话。返回退出码。
fn run(kind: &WorkerKind, hello: Hello, structure: bool) -> i32 {
    match kind {
        WorkerKind::Selfcheck => {
            let mut conn = session::open(Role::Probe);
            session::exit_code(session::run_selfcheck(&mut conn, &hello))
        }
        WorkerKind::Text => {
            let mut conn = session::open(Role::Task);
            session::exit_code(kinds::text::run_session(&mut conn, &hello, structure))
        }
        WorkerKind::Container => {
            let mut conn = session::open(Role::Task);
            session::exit_code(kinds::container::run_session(&mut conn, &hello))
        }
        WorkerKind::Image => {
            let mut conn = session::open(Role::Task);
            session::exit_code(kinds::image::run_session(&mut conn, &hello))
        }
        WorkerKind::Pdf => {
            let mut conn = session::open(Role::Task);
            session::exit_code(kinds::pdf::run_session(&mut conn, &hello))
        }
        // ADR-0039 D92（切片 8）：`yara` 种类只接 `classify` 任务，对文档的原始字节跑 YARA，只回 `classified` 帧。
        WorkerKind::Yara => {
            let mut conn = session::open(Role::Task);
            session::exit_code(kinds::yara::run_session(&mut conn, &hello))
        }
        WorkerKind::Test(test) => run_test(test.as_str(), hello),
    }
}

#[cfg(feature = "test-kinds")]
fn run_test(name: &str, mut hello: Hello) -> i32 {
    match kinds::test::lookup(name) {
        Some(behavior) => {
            kinds::test::adjust_hello(behavior, &mut hello);
            kinds::test::run(behavior, &hello)
        }
        None => session::EXIT_SESSION_BROKEN,
    }
}

/// 发布构建不接受测试种类（参数解析时就拒绝了），走不到这里。
#[cfg(not(feature = "test-kinds"))]
fn run_test(_name: &str, _hello: Hello) -> i32 {
    session::EXIT_SESSION_BROKEN
}

/// 以这一步、这个错误对应的保留退出码结束进程。不输出任何东西。
fn fail(step: Step, error: &ConfineError) -> ! {
    confine::exit_reserved(exit_code_for(step, error))
}

/// 预加载该种类的代码、库与模型（规范第 4.6 节第 2 步）。Rust 种类的代码已在可执行文件里；`image` 与 `pdf` 种类在这里读 OCR
/// 模型并建推理图（不建线程，ADR-0037 D74 第 1 点、ADR-0038 D88 第 1 点；模型有问题只让 OCR 不可用，不让种类启动失败）。
/// 测试种类在这里执行“锁死之前”的动作（建线程、提前退出、挂起）。
fn preload(kind: &WorkerKind) -> Result<(), ()> {
    if matches!(kind, WorkerKind::Image | WorkerKind::Pdf) {
        kinds::image::ocr::preload();
    }
    // `yara` 种类没有进程级的初始化：引擎不生成代码、不读模型，规则随任务到达、在锁死之后才编译（ADR-0039 D92）。
    #[cfg(feature = "test-kinds")]
    if let WorkerKind::Test(test) = kind
        && let Some(behavior) = kinds::test::lookup(test.as_str())
    {
        kinds::test::before_lock(behavior);
    }
    let _ = kind;
    Ok(())
}

/// 该种类能否“预加载后锁死”（规范第 7.1 节的种类声明）。`selfcheck` 只用标准库，可以锁死；测试种类同样只用标准库。
fn lockable(kind: &WorkerKind) -> bool {
    match kind {
        WorkerKind::Selfcheck
        | WorkerKind::Text
        | WorkerKind::Container
        | WorkerKind::Image
        | WorkerKind::Pdf
        // 落点 B（裁决 V1）：boreal 解释执行、不生成代码，与其他种类一样可锁死，不关任何缓解策略。
        | WorkerKind::Yara
        | WorkerKind::Test(_) => true,
    }
}
