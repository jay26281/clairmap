//! 沙箱测试在 `cargo xtask ci` 里的几步，与只在一次性运行器上跑的 `cargo xtask sandbox-matrix`（ADR-0034；规范第 16.2、
//! 16.3、16.4、16.6 节）。
//!
//! - 带 `test-kinds` 的 worker：核心里起真进程的测试读环境变量 [`WORKER_ENV`]（规范第 16.4 节），没设就打印一行后跳过。
//!   这里先构建它，再复制到 cargo 不会覆盖的位置（同一输出目录下的 `test-kinds` 子目录）：之后的 `cargo test --workspace`
//!   会把不带特性的 worker 重新构建到原来的位置。核心的测试自己把它复制进临时的 `runtime` 目录，对路径没有别的要求。
//! - Linux 的 worker 是静态 musl 程序（glibc 构建的 worker 一建线程就因 `rseq` 被 seccomp 终止，规范第 4.7.3 节），
//!   所以传给核心的是 musl 构建；musl 目标没装时报错并给出 `rustup target add` 的命令，不悄悄跳过。
//!   worker 里的 UnRAR（C++）在这条构建里由 Zig 的 clang 编译（`clairmap-worker` 的 `build.rs`，ADR-0036 D65 第 4 点）：
//!   Zig 0.17 的路径经环境变量 [`ZIG_ENV`] 给出，没设时用 PATH 上的 `zig`；都没有就在构建之前报错并给出下载地址
//!   （不等到编译 C++ 时才失败）。
//! - `sandbox-matrix` 改机器级设置（注册表、挂卷、core_pattern 由工作流的步骤做，这里只核对前置），没有环境变量 `CI`
//!   也没有 [`I_UNDERSTAND`] 参数时拒绝运行。
//!
//! 步骤清单按平台与参数生成是纯函数（[`worker_test_steps`]、[`crash_matrix_step`]、[`matrix_steps`]），单独测试。

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::crt_static::{executables_from_build_messages, run_cargo_capture};

/// 核心里起真进程的测试读的环境变量：带 `test-kinds` 构建的 worker 可执行文件。
pub(crate) const WORKER_ENV: &str = "CLAIRMAP_TEST_WORKER_EXE";
/// 核心里用真解析器跑端到端的用例读的环境变量（规范第 16.4 节）：**生产形态**的 worker 可执行文件（不带 `test-kinds`）。
/// 它不接受测试用的 `unconfined` 参数，所以那些用例走真实的沙箱启动；没设就打印一行后跳过。
pub(crate) const PROD_WORKER_ENV: &str = "CLAIRMAP_TEST_PROD_WORKER_EXE";
/// 一次性运行器用例的第二道闸（`#[ignore]` 之外）：测试代码在运行时检查它等于 `1`。
pub(crate) const DISPOSABLE_ENV: &str = "CLAIRMAP_DISPOSABLE_RUNNER";
/// 一次性运行器上挂好的 FAT 卷（Windows 的 FAT32 / exFAT 虚拟磁盘，Linux 的 vfat 回环镜像）的根。
pub(crate) const FAT_ROOT_ENV: &str = "CLAIRMAP_TEST_FAT_ROOT";
/// 本机不是一次性运行器、又确实要跑时显式给的参数。
pub(crate) const I_UNDERSTAND: &str = "--disposable-runner-i-understand";
/// `clairmap-worker` 的 `build.rs` 找 Zig 的环境变量（与 `build.rs` 里的同名常量一致）：指向 Zig 0.17 的可执行文件。
pub(crate) const ZIG_ENV: &str = "CLAIRMAP_ZIG";
/// 要装的 Zig 版本（主次版本；`build.rs` 核对 `zig version` 以它开头）。
const ZIG_VERSION: &str = "0.17";
/// `build.rs` 认的 Zig 版本：官方发布版本与它的 SHA-256（`https://ziglang.org/download/<版本>/zig-<架构>-linux-<版本>.tar.xz`），
/// 与 `.github/scripts/install-zig.sh` 里写的一致（`main.rs` 的工作流测试核对）。
pub(crate) const ZIG_RELEASE: (&str, &str) = (
    "0.17.1",
    "3581863e3cbcfd0fce0efc682ce7e9e93da96668a977791d356a26d2a7e9b17a",
);

/// 另一条轨道还在写的 Linux 崩溃矩阵测试目标；文件不存在时那一步跳过并打印一行。
const CRASH_MATRIX_LINUX: &str = "crash_matrix_linux";

/// 平台：步骤清单只按它分支。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Os {
    Windows,
    Linux,
    /// macOS 与其他：沙箱是 M2 的事，沙箱步骤一律跳过。
    Other,
}

impl Os {
    pub(crate) fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "linux") {
            Self::Linux
        } else {
            Self::Other
        }
    }
}

/// 本机架构的 musl 目标（`.cargo/config.toml` 给 x86_64 与 aarch64 的 musl 目标都配了 `rust-lld`）。
pub(crate) fn musl_target() -> String {
    format!("{}-unknown-linux-musl", std::env::consts::ARCH)
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| (*arg).to_string()).collect()
}

/// `--locked` 插在第一个参数（子命令）之后，`--` 之前。
fn with_locked(mut args: Vec<String>, locked: bool) -> Vec<String> {
    if locked {
        args.insert(1, "--locked".to_string());
    }
    args
}

/// 构建带 `test-kinds` 的 worker 的命令行（不含 `--message-format`）。Linux 上是 musl 目标；其他平台没有这一步。
pub(crate) fn worker_build_args(os: Os, locked: bool, musl: &str) -> Option<Vec<String>> {
    let mut args = strings(&[
        "build",
        "-p",
        "clairmap-worker",
        "--bin",
        "clairmap-worker",
        "--features",
        "test-kinds",
    ]);
    match os {
        Os::Windows => {}
        Os::Linux => args.extend(["--target".to_string(), musl.to_string()]),
        Os::Other => return None,
    }
    Some(with_locked(args, locked))
}

/// 生产形态的 worker（不带 `test-kinds`）的构建命令行（不含 `--message-format`）：Linux 上同样是 musl 目标（产品形态是
/// 静态 musl 程序，UnRAR 由 Zig 编）；其他平台没有这一步。
pub(crate) fn production_worker_build_args(
    os: Os,
    locked: bool,
    musl: &str,
) -> Option<Vec<String>> {
    let mut args = strings(&["build", "-p", "clairmap-worker", "--bin", "clairmap-worker"]);
    match os {
        Os::Windows => {}
        Os::Linux => args.extend(["--target".to_string(), musl.to_string()]),
        Os::Other => return None,
    }
    Some(with_locked(args, locked))
}

/// `clairmap-worker` 自己在 `test-kinds` 下的测试（进程级会话、启动序列、真实沙箱里的结束方式）。
/// `cargo test --workspace` 不开这个特性，所以单独几步：Windows 一遍；Linux 上 glibc 与 musl 目标各一遍
/// （与 Linux 轨道的约定一致：musl 是产品形态，glibc 那一遍覆盖不施加沙箱的会话）；其他平台没有。
pub(crate) fn worker_test_steps(os: Os, locked: bool, musl: &str) -> Vec<Vec<String>> {
    let base = strings(&[
        "test",
        "-p",
        "clairmap-worker",
        "--features",
        "test-kinds",
        "--no-fail-fast",
    ]);
    match os {
        Os::Windows => vec![with_locked(base, locked)],
        Os::Linux => {
            let mut musl_step = base.clone();
            musl_step.extend(["--target".to_string(), musl.to_string()]);
            vec![with_locked(base, locked), with_locked(musl_step, locked)]
        }
        Os::Other => Vec::new(),
    }
}

/// `cargo xtask ci` 的崩溃矩阵一步（ADR-0026 第 7 条 c；规范第 16.3 节）。
///
/// - Windows：clairmap-platform 的 `crash-probe` 特性下 `crash_matrix` 里被 `#[ignore]` 的用例（含敌意 worker
///   `sec_008_hostile_worker_*`），单线程。其中只能在一次性运行器上跑的两个用例在运行时检查 [`DISPOSABLE_ENV`]，
///   这里不设，它们打印一行后返回。
/// - Linux：`crash_matrix_linux` 测试目标存在时跑它没被忽略的用例（`test-support` 特性；不改 core_pattern，按探测到的类型走分支）；
///   不存在时没有这一步，调用方打印一行。
/// - 其他平台：没有。
pub(crate) fn crash_matrix_step(
    os: Os,
    locked: bool,
    linux_matrix_present: bool,
) -> Option<Vec<String>> {
    let (target, filter): (&str, &[&str]) = match os {
        Os::Windows => ("crash_matrix", &["--ignored", "--test-threads=1"]),
        Os::Linux if linux_matrix_present => (CRASH_MATRIX_LINUX, &["--test-threads=1"]),
        Os::Linux | Os::Other => return None,
    };
    let mut args = with_locked(
        strings(&[
            "test",
            "-p",
            "clairmap-platform",
            "--features",
            crash_matrix_feature(os),
            "--test",
            target,
        ]),
        locked,
    );
    args.push("--".to_string());
    args.extend(strings(filter));
    Some(args)
}

/// 崩溃矩阵的测试目标在哪个特性下才有用例：Windows 的 `crash_matrix` 要 `crash-probe`（探针程序也在这个特性下），
/// Linux 的 `crash_matrix_linux` 整个文件在 `test-support` 下才编译。特性给错时测试目标照样构建、照样“通过”，
/// 只是一个用例都没有，所以两处调用都从这里取。
fn crash_matrix_feature(os: Os) -> &'static str {
    match os {
        Os::Windows => "crash-probe",
        Os::Linux | Os::Other => "test-support",
    }
}

/// Linux 的崩溃矩阵测试文件是否已经并入。
pub(crate) fn linux_crash_matrix_present(root: &Path) -> bool {
    root.join("crates/clairmap-platform/tests")
        .join(format!("{CRASH_MATRIX_LINUX}.rs"))
        .is_file()
}

/// musl 目标没装时的错误说明（含要执行的命令）。
pub(crate) fn musl_missing_message(target: &str) -> String {
    format!(
        "Rust 工具链没有安装 {target} 目标：Linux 上的沙箱 worker 是静态 musl 程序（ADR-0034；规范第 16.4 节），\
         测试要用它。请执行 `rustup target add {target}`（链接用工具链自带的 rust-lld，不需要系统的 musl 工具链）"
    )
}

/// Zig 不可用时的错误说明（`found` 是实际看到的情况）：含下载地址与 SHA-256。
pub(crate) fn zig_missing_message(found: &str) -> String {
    let (release, sha256) = ZIG_RELEASE;
    format!(
        "Zig {ZIG_VERSION} 不可用（实际看到的情况：{found}）：Linux 上的沙箱 worker 是静态 musl 程序，里面的 UnRAR（C++）由 \
         clairmap-worker 的 build.rs 用 Zig 的 clang 编成静态库（ADR-0036 D65 第 4 点）。请从 \
         https://ziglang.org/download/{release}/ 下载 zig-x86_64-linux-{release}.tar.xz（SHA-256 {sha256}），\
         核对后解压，把 zig 可执行文件的完整路径设进环境变量 {ZIG_ENV}（或把它所在目录加进 PATH）"
    )
}

/// 检查 Zig 0.17 可用：环境变量 [`ZIG_ENV`] 指向的可执行文件，没设时是 PATH 上的 `zig`；版本须以 [`ZIG_VERSION`] 开头。
/// 与 `clairmap-worker` 的 `build.rs` 同一个规则，这里先查是为了在构建开始前就报出清楚的原因。
pub(crate) fn check_zig_available() -> Result<()> {
    let explicit = std::env::var_os(ZIG_ENV);
    let program = explicit
        .clone()
        .map_or_else(|| PathBuf::from("zig"), PathBuf::from);
    let found = |what: String| {
        if explicit.is_some() {
            format!("环境变量 {ZIG_ENV} 指的 {} {what}", program.display())
        } else {
            format!("PATH 上的 zig {what}")
        }
    };
    let output = Command::new(&program)
        .arg("version")
        .output()
        .with_context(|| format!("运行 {} version 失败", program.display()))?;
    if !output.status.success() {
        bail!("{}", zig_missing_message(&found("运行失败".to_string())));
    }
    let version = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if !version.starts_with(ZIG_VERSION) {
        bail!(
            "{}",
            zig_missing_message(&found(format!("版本是 {version}")))
        );
    }
    Ok(())
}

/// 检查工具链里有 musl 目标的标准库（`<sysroot>/lib/rustlib/<目标>`），不依赖 rustup。
fn check_musl_installed(target: &str) -> Result<()> {
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_string());
    let output = Command::new(&rustc)
        .args(["--print", "sysroot"])
        .output()
        .with_context(|| format!("运行 {rustc} --print sysroot 失败"))?;
    if !output.status.success() {
        bail!("{rustc} --print sysroot 失败");
    }
    let sysroot = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
    if sysroot.join("lib").join("rustlib").join(target).is_dir() {
        Ok(())
    } else {
        bail!("{}", musl_missing_message(target))
    }
}

/// 构建带 `test-kinds` 的 worker，复制到同一输出目录下的 `test-kinds` 子目录（之后不带特性的构建不会覆盖它），
/// 返回副本的路径。没有沙箱 worker 的平台返回 `None` 并打印一行。
pub(crate) fn build_test_worker(root: &Path, os: Os, locked: bool) -> Result<Option<PathBuf>> {
    build_worker(
        root,
        os,
        worker_build_args(os, locked, &musl_target()),
        "test-kinds",
    )
}

/// 构建生产形态的 worker（不带 `test-kinds`），复制到同一输出目录下的 `production` 子目录，给核心里用真解析器跑端到端的
/// 用例（[`PROD_WORKER_ENV`]，规范第 16.4 节）。没有沙箱 worker 的平台返回 `None`。
pub(crate) fn build_production_worker(
    root: &Path,
    os: Os,
    locked: bool,
) -> Result<Option<PathBuf>> {
    build_worker(
        root,
        os,
        production_worker_build_args(os, locked, &musl_target()),
        "production",
    )
}

fn build_worker(
    root: &Path,
    os: Os,
    args: Option<Vec<String>>,
    subdir: &str,
) -> Result<Option<PathBuf>> {
    let musl = musl_target();
    let Some(mut args) = args else {
        println!("本平台没有沙箱 worker（macOS 是 M2），跳过构建 worker");
        return Ok(None);
    };
    if os == Os::Linux {
        check_musl_installed(&musl)?;
        check_zig_available()?;
    }
    args.insert(1, "--message-format=json-render-diagnostics".to_string());
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let stdout = run_cargo_capture(root, &refs)?;
    let built =
        executables_from_build_messages(&stdout, &[("clairmap-worker", "clairmap-worker")])?;
    let (_, exe) = built
        .into_iter()
        .next()
        .context("没有 clairmap-worker 的构建产物")?;
    let dir = exe
        .parent()
        .context("worker 的路径没有上级目录")?
        .join(subdir);
    fs::create_dir_all(&dir).with_context(|| format!("创建 {}", dir.display()))?;
    let copy = dir.join(exe.file_name().context("worker 的路径没有文件名")?);
    fs::copy(&exe, &copy)
        .with_context(|| format!("复制 {} 到 {}", exe.display(), copy.display()))?;
    println!("worker（{subdir}）：{}", copy.display());
    Ok(Some(copy))
}

/// 带额外环境变量运行一条 cargo 命令。
pub(crate) fn cargo_with_env(
    root: &Path,
    args: &[String],
    envs: &[(&str, OsString)],
) -> Result<()> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let shown: Vec<String> = envs
        .iter()
        .map(|(key, value)| format!("{key}={}", value.to_string_lossy()))
        .collect();
    println!("> {} cargo {}", shown.join(" "), args.join(" "));
    let status = Command::new(cargo)
        .args(args)
        .envs(envs.iter().map(|(key, value)| (key, value)))
        .current_dir(root)
        .status()?;
    if !status.success() {
        bail!("cargo {} 失败", args.join(" "));
    }
    Ok(())
}

// ----------------------------------------------------------------------
// cargo xtask sandbox-matrix
// ----------------------------------------------------------------------

/// `sandbox-matrix` 跑哪几组。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Group {
    /// 全部三组。
    All,
    /// clairmap-platform 的 `test-support` 下被忽略的用例（逃逸测试里要 FAT 卷的那些）。
    Escape,
    /// 崩溃矩阵（含对照组与崩溃对话框）：Windows 是 clairmap-platform 的 `crash-probe` 下的 `crash_matrix`，
    /// Linux 是 `test-support` 下的 `crash_matrix_linux`。windows-2022 检查任务在各种
    /// 本地转储与事后调试器配置下只重跑这一组。
    Crash,
    /// clairmap-core 里名字含 `matrix_` 的降级环境用例（规范第 16.2 节；由另一位同事补，现在为空属正常）。
    Core,
}

impl Group {
    fn parse(value: &str) -> Result<Self> {
        Ok(match value {
            "all" => Self::All,
            "escape" => Self::Escape,
            "crash" => Self::Crash,
            "core" => Self::Core,
            other => bail!("未知的 --group：{other}（可选 all、escape、crash、core）"),
        })
    }

    fn includes(self, other: Self) -> bool {
        self == Self::All || self == other
    }
}

/// Linux 上期望的 core_pattern 形态（工作流的 root 步骤设好，这里核对）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CorePattern {
    /// 管道式（`|` 开头，ubuntu 运行器缺省是 apport）。
    Pipe,
    /// 文件式。
    File,
}

/// 没有 `CI` 也没有显式参数时拒绝运行的说明；可以运行时返回 `None`。
pub(crate) fn refusal(ci: bool, i_understand: bool) -> Option<String> {
    if ci || i_understand {
        return None;
    }
    Some(format!(
        "sandbox-matrix 只在一次性运行器上跑：它的用例改机器与用户级设置（WER 的崩溃对话框与对照组会真的写报告、\
         可能上传；FAT 卷的用例要先挂卷），开发机上不要运行。CI 里（环境变量 CI 存在）自动放行；\
         确实是一次性的机器时显式加 {I_UNDERSTAND}"
    ))
}

/// 一步：cargo 的参数，以及这一步之前要打印的说明（例如“文件不存在，跳过”）。
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum MatrixStep {
    Cargo(Vec<String>),
    Skip(String),
}

/// `sandbox-matrix` 的步骤清单（构建 worker 之后）。全部步骤都带 [`DISPOSABLE_ENV`]`=1` 与 [`WORKER_ENV`]。
pub(crate) fn matrix_steps(
    os: Os,
    group: Group,
    locked: bool,
    linux_matrix_present: bool,
) -> Vec<MatrixStep> {
    if os == Os::Other {
        return vec![MatrixStep::Skip(
            "本平台没有沙箱（macOS 是 M2），sandbox-matrix 什么也不做".to_string(),
        )];
    }
    let mut steps = Vec::new();
    if group.includes(Group::Escape) {
        // 全部测试目标里被忽略的用例；Linux 的逃逸测试文件还没并入时自然为空。
        let mut args = with_locked(
            strings(&[
                "test",
                "-p",
                "clairmap-platform",
                "--features",
                "test-support",
                "--tests",
                "--no-fail-fast",
            ]),
            locked,
        );
        args.extend(strings(&["--", "--ignored", "--test-threads=1"]));
        steps.push(MatrixStep::Cargo(args));
    }
    if group.includes(Group::Crash) {
        let target = match os {
            Os::Windows => Some("crash_matrix"),
            _ if linux_matrix_present => Some(CRASH_MATRIX_LINUX),
            _ => None,
        };
        match target {
            Some(target) => {
                let mut args = with_locked(
                    strings(&[
                        "test",
                        "-p",
                        "clairmap-platform",
                        "--features",
                        crash_matrix_feature(os),
                        "--test",
                        target,
                    ]),
                    locked,
                );
                // Windows：没被忽略的只有子进程入口；Linux：文件式 core_pattern 那一遍要连没被忽略的一起跑。
                let filter = if os == Os::Windows {
                    "--ignored"
                } else {
                    "--include-ignored"
                };
                args.extend(strings(&["--", filter, "--test-threads=1"]));
                steps.push(MatrixStep::Cargo(args));
            }
            None => steps.push(MatrixStep::Skip(format!(
                "crates/clairmap-platform/tests/{CRASH_MATRIX_LINUX}.rs 还没有并入，跳过 Linux 的崩溃矩阵"
            ))),
        }
    }
    if group.includes(Group::Core) {
        let mut args = with_locked(
            strings(&["test", "-p", "clairmap-core", "--lib", "--tests"]),
            locked,
        );
        args.extend(strings(&[
            "--",
            "matrix_",
            "--include-ignored",
            "--test-threads=1",
        ]));
        steps.push(MatrixStep::Cargo(args));
    }
    steps
}

/// FAT 卷的前置：逃逸组要 [`FAT_ROOT_ENV`] 指向已挂好的卷根；Linux 上还要在 `/proc/mounts` 里是 vfat。
fn check_fat_root(os: Os) -> Result<()> {
    let Some(root) = std::env::var_os(FAT_ROOT_ENV).map(PathBuf::from) else {
        bail!(
            "逃逸组要先挂一块 FAT 卷并把 {FAT_ROOT_ENV} 设为它的根（工作流的 root / 管理员步骤做）；\
             前置做不成时不跳过。只跑别的组用 --group crash 或 --group core"
        );
    };
    if !root.is_dir() {
        bail!("{FAT_ROOT_ENV}={} 不是目录", root.display());
    }
    if os == Os::Linux {
        let mounts = fs::read_to_string("/proc/mounts").context("读取 /proc/mounts")?;
        if !is_vfat_mount(&mounts, &root) {
            bail!(
                "{FAT_ROOT_ENV}={} 不是 vfat 的挂载点（/proc/mounts 里没有）",
                root.display()
            );
        }
    }
    Ok(())
}

/// `/proc/mounts` 里有没有挂在 `root` 上的 vfat。
pub(crate) fn is_vfat_mount(mounts: &str, root: &Path) -> bool {
    let wanted = root.to_string_lossy();
    let wanted = wanted.trim_end_matches('/');
    mounts.lines().any(|line| {
        let mut fields = line.split_whitespace();
        let (_, Some(point), Some(kind)) = (fields.next(), fields.next(), fields.next()) else {
            return false;
        };
        point.trim_end_matches('/') == wanted && kind == "vfat"
    })
}

/// 判断 core_pattern 的形态。
pub(crate) fn core_pattern_kind(pattern: &str) -> CorePattern {
    if pattern.trim_start().starts_with('|') {
        CorePattern::Pipe
    } else {
        CorePattern::File
    }
}

fn check_core_pattern(expected: CorePattern) -> Result<()> {
    let pattern = fs::read_to_string("/proc/sys/kernel/core_pattern")
        .context("读取 /proc/sys/kernel/core_pattern")?;
    let actual = core_pattern_kind(&pattern);
    println!("core_pattern：{}（{actual:?}）", pattern.trim());
    if actual != expected {
        bail!(
            "期望 core_pattern 是 {expected:?}，实际是 {actual:?}：工作流的 root 步骤没有设好（前置做不成时不跳过）"
        );
    }
    Ok(())
}

/// `cargo xtask sandbox-matrix [--disposable-runner-i-understand] [--group all|escape|crash|core]
/// [--expect-core-pattern pipe|file]`。
pub(crate) fn run(root: &Path, args: &[String]) -> Result<()> {
    let ci = std::env::var_os("CI").is_some();
    if let Some(message) = refusal(ci, crate::has_flag(args, I_UNDERSTAND)) {
        bail!("{message}");
    }
    let group = match crate::flag_value(args, "--group") {
        Some(value) => Group::parse(&value)?,
        None => Group::All,
    };
    let expected_pattern = match crate::flag_value(args, "--expect-core-pattern").as_deref() {
        None => None,
        Some("pipe") => Some(CorePattern::Pipe),
        Some("file") => Some(CorePattern::File),
        Some(other) => bail!("未知的 --expect-core-pattern：{other}（可选 pipe、file）"),
    };
    let os = Os::current();
    if os == Os::Other {
        println!("本平台没有沙箱（macOS 是 M2），sandbox-matrix 什么也不做");
        return Ok(());
    }
    // 前置先核对，构建之前就暴露
    if group.includes(Group::Escape) {
        check_fat_root(os)?;
    }
    if let Some(expected) = expected_pattern {
        if os != Os::Linux {
            bail!("--expect-core-pattern 只用于 Linux");
        }
        check_core_pattern(expected)?;
    }
    let locked = ci;
    let worker = build_test_worker(root, os, locked)?.context("本平台应当有沙箱 worker")?;
    let envs = [
        (DISPOSABLE_ENV, OsString::from("1")),
        (WORKER_ENV, worker.into_os_string()),
    ];
    let mut failures = Vec::new();
    for step in matrix_steps(os, group, locked, linux_crash_matrix_present(root)) {
        match step {
            MatrixStep::Skip(message) => println!("{message}"),
            // 一组失败也跑完其余的，一次报出全部失败
            MatrixStep::Cargo(args) => {
                if let Err(error) = cargo_with_env(root, &args, &envs) {
                    failures.push(format!("{error:#}"));
                }
            }
        }
    }
    if !failures.is_empty() {
        bail!("sandbox-matrix 有失败的步骤：\n  {}", failures.join("\n  "));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{
        CorePattern, Group, I_UNDERSTAND, MatrixStep, Os, PROD_WORKER_ENV, WORKER_ENV, ZIG_ENV,
        core_pattern_kind, crash_matrix_step, is_vfat_mount, matrix_steps, musl_missing_message,
        production_worker_build_args, refusal, worker_build_args, worker_test_steps,
        zig_missing_message,
    };

    const MUSL: &str = "x86_64-unknown-linux-musl";

    fn cargo_args(step: &MatrixStep) -> &[String] {
        match step {
            MatrixStep::Cargo(args) => args,
            MatrixStep::Skip(message) => panic!("应是 cargo 步骤：{message}"),
        }
    }

    /// `--locked` 紧跟子命令，且在 `--` 之前（之后是测试程序的参数）。
    fn assert_locked_before_separator(args: &[String]) {
        assert_eq!(args[1], "--locked", "{args:?}");
        if let Some(separator) = args.iter().position(|arg| arg == "--") {
            assert!(1 < separator, "{args:?}");
        }
    }

    #[test]
    fn arc_010_the_test_worker_is_built_with_test_kinds_and_musl_on_linux() {
        assert_eq!(
            worker_build_args(Os::Windows, false, MUSL).unwrap(),
            [
                "build",
                "-p",
                "clairmap-worker",
                "--bin",
                "clairmap-worker",
                "--features",
                "test-kinds"
            ]
        );
        let linux = worker_build_args(Os::Linux, true, MUSL).unwrap();
        assert_locked_before_separator(&linux);
        assert!(linux.ends_with(&["--target".to_string(), MUSL.to_string()]));
        assert!(linux.contains(&"test-kinds".to_string()));
        assert_eq!(worker_build_args(Os::Other, false, MUSL), None);
        // 生产形态的 worker：不带任何特性（ARC-007 之外的生产形态），Linux 上同样是 musl 目标；两份副本互不覆盖
        assert_eq!(
            production_worker_build_args(Os::Windows, false, MUSL).unwrap(),
            ["build", "-p", "clairmap-worker", "--bin", "clairmap-worker"]
        );
        let linux = production_worker_build_args(Os::Linux, true, MUSL).unwrap();
        assert_locked_before_separator(&linux);
        assert!(linux.ends_with(&["--target".to_string(), MUSL.to_string()]));
        assert!(!linux.contains(&"test-kinds".to_string()));
        assert_eq!(production_worker_build_args(Os::Other, false, MUSL), None);
        assert_ne!(PROD_WORKER_ENV, WORKER_ENV);
        // musl 目标没装时说明要执行的命令，而不是悄悄跳过
        assert!(musl_missing_message(MUSL).contains(&format!("rustup target add {MUSL}")));
    }

    // 静态规则归 ARC-010（ADR-0036 D65 第 4 点）：musl 构建要 Zig，缺了的时候说明去哪里拿、怎么交给 build.rs
    #[test]
    fn arc_010_missing_zig_message_names_the_env_var_the_download_and_the_hash() {
        let message = zig_missing_message("PATH 上没有 zig");
        assert!(message.contains(ZIG_ENV), "{message}");
        assert!(
            message.contains("ziglang.org/download/0.17.1/"),
            "{message}"
        );
        assert!(
            message.contains("zig-x86_64-linux-0.17.1.tar.xz"),
            "{message}"
        );
        assert!(
            message.contains("3581863e3cbcfd0fce0efc682ce7e9e93da96668a977791d356a26d2a7e9b17a"),
            "{message}"
        );
        assert!(
            message.contains("实际看到的情况"),
            "带上实际情况：{message}"
        );
    }

    #[test]
    fn arc_010_worker_tests_run_once_on_windows_and_for_glibc_and_musl_on_linux() {
        let windows = worker_test_steps(Os::Windows, false, MUSL);
        assert_eq!(
            windows,
            [[
                "test",
                "-p",
                "clairmap-worker",
                "--features",
                "test-kinds",
                "--no-fail-fast"
            ]]
        );
        let linux = worker_test_steps(Os::Linux, true, MUSL);
        assert_eq!(linux.len(), 2);
        for step in &linux {
            assert_locked_before_separator(step);
            assert!(step.contains(&"test-kinds".to_string()));
        }
        assert!(
            !linux[0].contains(&"--target".to_string()),
            "第一遍是 glibc"
        );
        assert!(linux[1].ends_with(&["--target".to_string(), MUSL.to_string()]));
        assert!(worker_test_steps(Os::Other, false, MUSL).is_empty());
    }

    #[test]
    fn arc_010_ci_crash_matrix_step_by_platform() {
        let windows = crash_matrix_step(Os::Windows, false, false).expect("Windows 上有这一步");
        assert_eq!(
            windows,
            [
                "test",
                "-p",
                "clairmap-platform",
                "--features",
                "crash-probe",
                "--test",
                "crash_matrix",
                "--",
                "--ignored",
                "--test-threads=1"
            ]
        );
        let locked = crash_matrix_step(Os::Windows, true, false).unwrap();
        assert_locked_before_separator(&locked);
        // Linux：测试文件还没并入时没有这一步；并入后跑它没被忽略的用例（一次性运行器的用例在 sandbox-matrix 里）
        assert_eq!(crash_matrix_step(Os::Linux, false, false), None);
        let linux = crash_matrix_step(Os::Linux, false, true).unwrap();
        assert!(linux.contains(&"crash_matrix_linux".to_string()));
        // 这个文件整个在 test-support 下才编译：给成 crash-probe 时一个用例都没有，却照样“通过”
        assert!(linux.contains(&"test-support".to_string()), "{linux:?}");
        assert!(!linux.contains(&"crash-probe".to_string()), "{linux:?}");
        assert!(
            !linux.iter().any(|arg| arg.contains("ignored")),
            "{linux:?}"
        );
        assert_eq!(crash_matrix_step(Os::Other, false, true), None);
    }

    #[test]
    fn arc_010_sandbox_matrix_refuses_without_ci_or_explicit_flag() {
        let message = refusal(false, false).expect("开发机上拒绝");
        assert!(
            message.contains(I_UNDERSTAND) && message.contains("CI"),
            "{message}"
        );
        assert_eq!(refusal(true, false), None);
        assert_eq!(refusal(false, true), None);
    }

    #[test]
    fn arc_010_sandbox_matrix_steps_by_platform_and_group() {
        // Windows 全部三组：逃逸（test-support 的被忽略用例）、崩溃矩阵（crash-probe）、核心的 matrix_
        let steps = matrix_steps(Os::Windows, Group::All, false, false);
        assert_eq!(steps.len(), 3);
        let escape = cargo_args(&steps[0]);
        assert!(escape.contains(&"test-support".to_string()));
        assert!(escape.ends_with(&["--ignored".to_string(), "--test-threads=1".to_string()]));
        let crash = cargo_args(&steps[1]);
        assert!(crash.contains(&"crash_matrix".to_string()));
        assert!(crash.contains(&"--ignored".to_string()));
        let core = cargo_args(&steps[2]);
        assert!(core.contains(&"clairmap-core".to_string()));
        assert!(core.contains(&"matrix_".to_string()));
        // 单独一组
        let crash_only = matrix_steps(Os::Windows, Group::Crash, true, false);
        assert_eq!(crash_only.len(), 1);
        assert_locked_before_separator(cargo_args(&crash_only[0]));
        // Linux：崩溃矩阵的文件还没并入时打印一行跳过；并入后连没被忽略的一起跑
        let linux = matrix_steps(Os::Linux, Group::Crash, false, false);
        assert!(
            matches!(&linux[..], [MatrixStep::Skip(message)] if message.contains("crash_matrix_linux"))
        );
        let linux = matrix_steps(Os::Linux, Group::Crash, false, true);
        let args = cargo_args(&linux[0]);
        assert!(args.contains(&"crash_matrix_linux".to_string()));
        assert!(args.contains(&"--include-ignored".to_string()));
        assert!(args.contains(&"test-support".to_string()), "{args:?}");
        // 其他平台：只有一行说明
        assert!(matches!(
            &matrix_steps(Os::Other, Group::All, false, true)[..],
            [MatrixStep::Skip(_)]
        ));
        assert!(Group::parse("nope").is_err());
        assert_eq!(Group::parse("core").unwrap(), Group::Core);
    }

    #[test]
    fn arc_010_linux_prerequisites_are_read_not_assumed() {
        let mounts = "/dev/sda1 / ext4 rw 0 0\n/dev/loop3 /mnt/clairmap-fat vfat rw,relatime 0 0\n";
        assert!(is_vfat_mount(mounts, Path::new("/mnt/clairmap-fat")));
        assert!(is_vfat_mount(mounts, Path::new("/mnt/clairmap-fat/")));
        assert!(!is_vfat_mount(mounts, Path::new("/mnt")));
        assert!(!is_vfat_mount(mounts, Path::new("/")));
        assert_eq!(
            core_pattern_kind("|/usr/share/apport/apport -p%p %E\n"),
            CorePattern::Pipe
        );
        assert_eq!(core_pattern_kind("core.%p\n"), CorePattern::File);
    }
}
