//! openssl-src 构建 OpenSSL 需要可用的 perl（ADR-0029 第 5 条）。
//!
//! Windows：必须是原生 Windows Perl。`openssl-src` 用环境变量 `OPENSSL_SRC_PERL` 指定的 perl，没有设置时用
//! PATH 上的 `perl`。PortableGit 自带的 MSYS / Cygwin 构建的 perl 不能用：它认的是 `/c/…` 形式的路径，
//! OpenSSL 的 Configure 与 nmake 用的是 Windows 路径，构建到一半才失败，报错看不出原因。
//! 所以 `cargo xtask ci` 开始前先问一次 perl 当前目录是什么：原生 perl 输出带反斜杠的 `C:\…`，
//! MSYS / Cygwin 的 perl 输出 `/c/…` 或 `/cygdrive/c/…`。
//!
//! Linux 与 macOS：要求完整的 perl。只装了 `perl-base` 的最小镜像缺 `IPC::Cmd`、`File::Compare` 等核心模块，
//! OpenSSL 的 Configure 跑到一半才失败，所以同样提前试一次 `-MFindBin -MFile::Compare -MFile::Copy -MIPC::Cmd`。
//!
//! 经 `cargo xtask` 启动时，`~/.cargo/config.toml` 的 `[env]` 已经由 cargo 放进 xtask 进程的环境变量；
//! 直接运行 xtask 的二进制时拿不到，所以环境变量没有时再读 cargo 配置文件里的 `[env]`。
//! perl 的参数由 `Command` 直接传递，不经过 shell：PowerShell 5.1 会吃掉带引号的参数里的内层引号。
//! 探测带超时：挂住的 perl 不会让 `cargo xtask ci` 卡死。

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};

const ENV_NAME: &str = "OPENSSL_SRC_PERL";

/// perl 探测的最长时间。
const PROBE_TIMEOUT: Duration = Duration::from_secs(30);

/// Windows：让 perl 输出当前目录的绝对路径。整条参数列表由 `Command` 逐个传递，不经 shell。
const NATIVE_PROBE_ARGS: [&str; 3] = ["-MFile::Spec", "-e", "print File::Spec->rel2abs('.')"];

/// Linux 与 macOS：载入 openssl-src 的 Configure 要用的核心模块。
const MODULE_PROBE_ARGS: [&str; 6] = [
    "-MFindBin",
    "-MFile::Compare",
    "-MFile::Copy",
    "-MIPC::Cmd",
    "-e",
    "1",
];

/// perl 路径从哪里来，用在错误提示里。
#[derive(Debug, Clone, PartialEq, Eq)]
enum Origin {
    /// 环境变量 `OPENSSL_SRC_PERL`（包括 cargo 的 `[env]` 放进来的）。
    Environment,
    /// cargo 配置文件的 `[env]` 段。
    CargoConfig(PathBuf),
    /// 没有配置，用 PATH 上的 `perl`。
    Path,
}

/// 在线程里把管道读到底。
fn drain(pipe: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut buffer = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut buffer);
        }
        buffer
    })
}

/// 运行命令，超时就杀掉并返回 `TimedOut`。stdout 与 stderr 分别由线程读，免得管道写满卡住子进程。
fn run_with_timeout(command: &mut Command, timeout: Duration) -> io::Result<Output> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("运行超过 {} 秒仍未结束，已终止", timeout.as_secs()),
            ));
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    Ok(Output {
        status,
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    })
}

/// 运行 `perl <args>`（`cwd` 为工作目录），成功时返回去掉首尾空白的 stdout，失败时错误里带 stderr。
fn run_perl(perl: &str, args: &[&str], cwd: &Path, timeout: Duration) -> io::Result<String> {
    let output = run_with_timeout(Command::new(perl).args(args).current_dir(cwd), timeout)?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(io::Error::other(if stderr.is_empty() {
            format!("退出状态 {}", output.status)
        } else {
            stderr
        }));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// 修复建议，附在每条错误后面。
const ADVICE: &str = "修复：安装 Strawberry Perl（strawberryperl.com），把 OPENSSL_SRC_PERL 设为它的 perl.exe 完整路径。\
    可以设环境变量，也可以写进 ~/.cargo/config.toml 的 [env] 段，例如\n    \
    [env]\n    OPENSSL_SRC_PERL = \"C:/Strawberry/perl/bin/perl.exe\"\n\
    PortableGit 自带的 perl（MSYS / Cygwin 构建）不可用。";

/// Linux 与 macOS 的修复建议。
const UNIX_ADVICE: &str = "修复：安装完整的 perl（Debian / Ubuntu：apt install perl；Fedora / RHEL：dnf install perl-core；\
    macOS：系统自带的 perl 即可），或把 OPENSSL_SRC_PERL 设为完整 perl 的路径。只装了 perl-base 的最小镜像不够。";

/// perl 找不到时的说明：按来源说明在哪里找不到。
fn not_found(perl: &str, origin: &Origin) -> String {
    match origin {
        Origin::Path => "但 PATH 上找不到 perl".to_string(),
        Origin::Environment => format!("但环境变量 {ENV_NAME} 指向的 {perl} 不存在"),
        Origin::CargoConfig(file) => format!(
            "但 {} 的 [env] 里 {ENV_NAME} 指向的 {perl} 不存在",
            file.display()
        ),
    }
}

/// Windows：根据探测结果判断 perl 是否可用；不可用时返回完整的中文说明。
fn evaluate(perl: &str, origin: &Origin, probed: io::Result<String>) -> Result<(), String> {
    let prefix =
        "openssl-src 需要原生 Windows Perl 来构建 SQLCipher 依赖的 OpenSSL（ADR-0029 第 5 条），";
    let problem = match probed {
        Err(error) if error.kind() == io::ErrorKind::NotFound => not_found(perl, origin),
        Err(error) => format!("但运行 {perl} 失败：{error}"),
        Ok(output) if output.is_empty() => {
            format!("但 {perl} 没有输出当前目录，不是可用的 perl")
        }
        Ok(output) if !output.contains('\\') => format!(
            "但 {perl} 是 MSYS / Cygwin 构建的 perl（它报告的当前目录是 {output}，没有反斜杠），OpenSSL 的构建脚本无法使用它"
        ),
        Ok(_) => return Ok(()),
    };
    Err(format!("{prefix}{problem}。\n{ADVICE}"))
}

/// Linux 与 macOS：根据“载入核心模块”的结果判断 perl 是否完整；不可用时返回完整的中文说明。
fn evaluate_modules(perl: &str, origin: &Origin, probed: io::Result<String>) -> Result<(), String> {
    let prefix =
        "openssl-src 需要完整的 perl 来构建 SQLCipher 依赖的 OpenSSL（ADR-0029 第 5 条），";
    let problem = match probed {
        Ok(_) => return Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => not_found(perl, origin),
        Err(error) if error.kind() == io::ErrorKind::TimedOut => {
            format!("但运行 {perl} 时{error}")
        }
        Err(error) => format!(
            "但 {perl} 载入不了 FindBin、File::Compare、File::Copy、IPC::Cmd 这几个核心模块：{error}"
        ),
    };
    Err(format!("{prefix}{problem}。\n{UNIX_ADVICE}"))
}

/// 从 cargo 配置文件的文本里取 `[env]` 下的 `OPENSSL_SRC_PERL`，返回（值，是否相对路径）。
/// 认三种写法：`OPENSSL_SRC_PERL = "…"`、`OPENSSL_SRC_PERL = { value = "…", relative = true }`、
/// `[env.OPENSSL_SRC_PERL]` 表。
fn perl_from_cargo_config(text: &str) -> Option<(String, bool)> {
    let unquote = |value: &str| value.trim().trim_matches(['"', '\'']).replace("\\\\", "\\");
    let inline_field = |inline: &str, field: &str| -> Option<String> {
        let at = inline.find(field)?;
        let rest = inline[at + field.len()..].trim_start().strip_prefix('=')?;
        let rest = rest.trim_start();
        let end = if rest.starts_with(['"', '\'']) {
            let quote = rest.chars().next()?;
            rest[1..].find(quote).map(|at| at + 2)?
        } else {
            rest.find([',', '}']).unwrap_or(rest.len())
        };
        Some(unquote(&rest[..end]))
    };
    let mut table = String::new();
    let mut value: Option<String> = None;
    let mut relative = false;
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or_default().trim();
        if let Some(header) = line.strip_prefix('[') {
            table = header
                .trim_end_matches(']')
                .split('.')
                .map(str::trim)
                .collect::<Vec<_>>()
                .join(".");
            continue;
        }
        let Some((key, rhs)) = line.split_once('=') else {
            continue;
        };
        let (key, rhs) = (key.trim(), rhs.trim());
        match table.as_str() {
            "env" if key == ENV_NAME => {
                if rhs.starts_with('{') {
                    value = inline_field(rhs, "value");
                    relative = inline_field(rhs, "relative").is_some_and(|flag| flag == "true");
                } else {
                    value = Some(unquote(rhs));
                }
            }
            t if t == format!("env.{ENV_NAME}") => match key {
                "value" => value = Some(unquote(rhs)),
                "relative" => relative = rhs == "true",
                _ => {}
            },
            _ => {}
        }
    }
    value.filter(|v| !v.is_empty()).map(|v| (v, relative))
}

/// cargo 查找配置文件的目录，按优先级从高到低：从 `root` 向上逐级的 `.cargo`，最后是 cargo 主目录
/// （`CARGO_HOME`，没有设置时是 `~/.cargo`）。`cargo_home` 与 `home` 由调用方从环境里取，方便测试。
fn cargo_config_dirs(
    root: &Path,
    cargo_home: Option<PathBuf>,
    home: Option<PathBuf>,
) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = root.ancestors().map(|dir| dir.join(".cargo")).collect();
    dirs.extend(cargo_home.or_else(|| home.map(|home| home.join(".cargo"))));
    dirs
}

/// 按顺序在每个目录的 `config.toml`、`config` 里找 perl 的配置，第一个有的为准，返回（路径，所在文件）。
/// `relative = true` 的路径相对 `.cargo` 的上一级目录（cargo 的规则）。
fn perl_from_cargo_configs_in(dirs: &[PathBuf]) -> Option<(String, PathBuf)> {
    for dir in dirs {
        for name in ["config.toml", "config"] {
            let file = dir.join(name);
            let Ok(text) = std::fs::read_to_string(&file) else {
                continue;
            };
            if let Some((value, relative)) = perl_from_cargo_config(&text) {
                let value = if relative {
                    dir.parent()
                        .map_or_else(|| PathBuf::from(&value), |base| base.join(&value))
                        .to_string_lossy()
                        .into_owned()
                } else {
                    value
                };
                return Some((value, file));
            }
        }
    }
    None
}

/// 确定要用的 perl：环境变量（非空）最优先，其次 cargo 配置，最后 PATH 上的 `perl`。
fn locate_perl_from(env_value: Option<String>, config_dirs: &[PathBuf]) -> (String, Origin) {
    if let Some(value) = env_value.filter(|value| !value.trim().is_empty()) {
        return (value, Origin::Environment);
    }
    match perl_from_cargo_configs_in(config_dirs) {
        Some((value, file)) => (value, Origin::CargoConfig(file)),
        None => ("perl".to_string(), Origin::Path),
    }
}

fn locate_perl(root: &Path) -> (String, Origin) {
    let dirs = cargo_config_dirs(
        root,
        std::env::var_os("CARGO_HOME").map(PathBuf::from),
        std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from),
    );
    locate_perl_from(std::env::var(ENV_NAME).ok(), &dirs)
}

/// `cargo xtask ci` 的前置检查：Windows 上确认 openssl-src 会用到的 perl 是原生 Windows Perl，
/// Linux 与 macOS 上确认它是能载入 Configure 所需核心模块的完整 perl。
pub(crate) fn check(root: &Path) -> Result<()> {
    let (perl, origin) = locate_perl(root);
    let verdict = if cfg!(windows) {
        let probed = run_perl(&perl, &NATIVE_PROBE_ARGS, root, PROBE_TIMEOUT);
        evaluate(&perl, &origin, probed)
    } else {
        let probed = run_perl(&perl, &MODULE_PROBE_ARGS, root, PROBE_TIMEOUT);
        evaluate_modules(&perl, &origin, probed)
    };
    match verdict {
        Ok(()) => Ok(()),
        Err(message) => bail!("{message}"),
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Duration;

    use super::{
        MODULE_PROBE_ARGS, NATIVE_PROBE_ARGS, Origin, cargo_config_dirs, evaluate,
        evaluate_modules, locate_perl_from, perl_from_cargo_config, perl_from_cargo_configs_in,
        run_perl, run_with_timeout,
    };

    const NATIVE: &str = r"C:\Users\dev\work\clairmap";

    #[test]
    fn perl_native_windows_perl_is_accepted() {
        for origin in [
            Origin::Path,
            Origin::Environment,
            Origin::CargoConfig(PathBuf::from("config.toml")),
        ] {
            assert_eq!(
                evaluate("perl", &origin, Ok(NATIVE.to_string())),
                Ok(()),
                "{origin:?}"
            );
        }
        // 盘符根目录
        assert_eq!(
            evaluate("perl", &Origin::Path, Ok(r"D:\".to_string())),
            Ok(())
        );
    }

    #[test]
    fn perl_msys_and_cygwin_perl_are_rejected_with_the_fix() {
        for output in [
            "/c/Users/dev/work/clairmap",
            "/cygdrive/c/Users/dev/work/clairmap",
        ] {
            let message = evaluate("perl", &Origin::Path, Ok(output.to_string()))
                .expect_err("MSYS / Cygwin 的 perl 应被拒绝");
            assert!(message.contains("MSYS / Cygwin"), "{message}");
            assert!(message.contains(output), "{message}");
            assert!(message.contains("Strawberry Perl"), "{message}");
            assert!(message.contains("OPENSSL_SRC_PERL"), "{message}");
            assert!(message.contains("[env]"), "{message}");
            assert!(message.contains("ADR-0029"), "{message}");
        }
    }

    #[test]
    fn perl_missing_or_broken_windows_perl_is_rejected_with_the_fix() {
        let missing = || io::Error::from(io::ErrorKind::NotFound);
        let on_path = evaluate("perl", &Origin::Path, Err(missing())).expect_err("找不到 perl");
        assert!(on_path.contains("PATH 上找不到 perl"), "{on_path}");
        assert!(on_path.contains("Strawberry Perl"), "{on_path}");

        let from_env = evaluate("C:/x/perl.exe", &Origin::Environment, Err(missing()))
            .expect_err("环境变量指向不存在的文件");
        assert!(
            from_env.contains("OPENSSL_SRC_PERL") && from_env.contains("C:/x/perl.exe"),
            "{from_env}"
        );

        let from_config = evaluate(
            "C:/x/perl.exe",
            &Origin::CargoConfig(PathBuf::from("home/.cargo/config.toml")),
            Err(missing()),
        )
        .expect_err("cargo 配置指向不存在的文件");
        assert!(from_config.contains("config.toml"), "{from_config}");

        let failed = evaluate(
            "perl",
            &Origin::Path,
            Err(io::Error::other("Can't locate File/Spec.pm")),
        )
        .expect_err("perl 运行失败");
        assert!(failed.contains("Can't locate File/Spec.pm"), "{failed}");
        assert!(failed.contains("Strawberry Perl"), "{failed}");

        let silent = evaluate("perl", &Origin::Path, Ok(String::new())).expect_err("没有输出");
        assert!(silent.contains("没有输出"), "{silent}");

        let hung = evaluate(
            "perl",
            &Origin::Path,
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "运行超过 30 秒仍未结束，已终止",
            )),
        )
        .expect_err("perl 挂住");
        assert!(hung.contains("30 秒"), "{hung}");
    }

    #[test]
    fn perl_unix_perl_must_load_the_configure_modules() {
        assert_eq!(
            evaluate_modules("perl", &Origin::Path, Ok(String::new())),
            Ok(())
        );
        let missing = io::Error::from(io::ErrorKind::NotFound);
        let message =
            evaluate_modules("perl", &Origin::Path, Err(missing)).expect_err("PATH 上没有 perl");
        assert!(message.contains("PATH 上找不到 perl"), "{message}");
        assert!(message.contains("apt install perl"), "{message}");

        let minimal = io::Error::other("Can't locate IPC/Cmd.pm in @INC");
        let message = evaluate_modules("perl", &Origin::Environment, Err(minimal))
            .expect_err("最小镜像缺核心模块");
        assert!(
            message.contains("IPC::Cmd") && message.contains("Can't locate IPC/Cmd.pm"),
            "{message}"
        );
        assert!(
            message.contains("perl-base") && message.contains("ADR-0029"),
            "{message}"
        );

        let hung = io::Error::new(io::ErrorKind::TimedOut, "运行超过 30 秒仍未结束，已终止");
        let message = evaluate_modules("perl", &Origin::Path, Err(hung)).expect_err("挂住");
        assert!(message.contains("30 秒"), "{message}");
    }

    #[test]
    fn perl_probe_arguments_are_passed_one_by_one_without_a_shell() {
        // 带引号与空格的脚本是一个独立参数，由 Command 直接传给 perl（ADR-0029 验证中发现的坑）
        assert_eq!(NATIVE_PROBE_ARGS[1], "-e");
        assert_eq!(NATIVE_PROBE_ARGS[2], "print File::Spec->rel2abs('.')");
        assert!(NATIVE_PROBE_ARGS[0].starts_with("-M"));
        for module in ["FindBin", "File::Compare", "File::Copy", "IPC::Cmd"] {
            assert!(
                MODULE_PROBE_ARGS.contains(&format!("-M{module}").as_str()),
                "{module}"
            );
        }
        assert_eq!(&MODULE_PROBE_ARGS[4..], ["-e", "1"]);
    }

    /// 测试二进制本身当“perl”用：它认 `--list`、会拒绝未知参数，足够验证命令的启动、参数、输出与错误处理。
    fn this_binary() -> String {
        std::env::current_exe()
            .expect("测试二进制路径")
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn perl_run_perl_returns_trimmed_stdout_and_reports_failures() {
        let cwd = std::env::temp_dir();
        let listing = run_perl(&this_binary(), &["--list"], &cwd, Duration::from_secs(60))
            .expect("--list 应成功");
        assert!(
            listing.contains("perl_run_perl_returns_trimmed_stdout_and_reports_failures"),
            "{listing}"
        );
        assert_eq!(listing, listing.trim());

        let error = run_perl(
            &this_binary(),
            &["--no-such-flag"],
            &cwd,
            Duration::from_secs(60),
        )
        .expect_err("未知参数应失败");
        assert_ne!(error.kind(), io::ErrorKind::NotFound);
        assert!(!error.to_string().is_empty());

        let error = run_perl(
            "clairmap-no-such-perl-binary",
            &["-e", "1"],
            &cwd,
            Duration::from_secs(5),
        )
        .expect_err("不存在的可执行文件");
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    /// 超时测试的帮手：只有被 `--ignored --exact` 点名、且设了环境变量时才睡，平时与 `--ignored` 全量运行时都立刻返回。
    #[test]
    #[ignore = "只作为超时测试的子进程"]
    fn perl_sleep_helper_for_the_timeout_test() {
        if std::env::var_os("CLAIRMAP_XTASK_SLEEP_HELPER").is_some() {
            std::thread::sleep(Duration::from_secs(120));
        }
    }

    #[test]
    fn perl_a_hung_process_is_killed_after_the_timeout() {
        let started = std::time::Instant::now();
        let mut command = std::process::Command::new(this_binary());
        command
            .args([
                "--ignored",
                "--exact",
                "openssl_perl::tests::perl_sleep_helper_for_the_timeout_test",
            ])
            .env("CLAIRMAP_XTASK_SLEEP_HELPER", "1");
        let error = run_with_timeout(&mut command, Duration::from_millis(1500))
            .expect_err("睡着的进程应超时");
        assert_eq!(error.kind(), io::ErrorKind::TimedOut, "{error}");
        assert!(error.to_string().contains("已终止"), "{error}");
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "超时后应立即返回，而不是等子进程睡完"
        );
    }

    #[test]
    fn perl_path_is_read_from_cargo_config_env_tables() {
        let inline =
            "[env]\nOPENSSL_SRC_PERL = \"C:/Strawberry/perl/bin/perl.exe\"\nOTHER = \"x\"\n";
        assert_eq!(
            perl_from_cargo_config(inline),
            Some(("C:/Strawberry/perl/bin/perl.exe".to_string(), false))
        );
        let table = "[build]\njobs = 4\n[env]\nOPENSSL_SRC_PERL = { value = \"tools/perl.exe\", relative = true, force = true }\n";
        assert_eq!(
            perl_from_cargo_config(table),
            Some(("tools/perl.exe".to_string(), true))
        );
        let section = "[env.OPENSSL_SRC_PERL]\nvalue = 'D:\\perl\\bin\\perl.exe'\n";
        assert_eq!(
            perl_from_cargo_config(section),
            Some((r"D:\perl\bin\perl.exe".to_string(), false))
        );
        // 反斜杠转义
        let escaped = "[env]\nOPENSSL_SRC_PERL = \"C:\\\\perl\\\\bin\\\\perl.exe\"\n";
        assert_eq!(
            perl_from_cargo_config(escaped),
            Some((r"C:\perl\bin\perl.exe".to_string(), false))
        );
    }

    #[test]
    fn perl_path_is_not_taken_from_other_tables_or_comments() {
        assert_eq!(
            perl_from_cargo_config("[alias]\nOPENSSL_SRC_PERL = \"x\"\n"),
            None
        );
        assert_eq!(
            perl_from_cargo_config("[env]\n# OPENSSL_SRC_PERL = \"x\"\n"),
            None
        );
        assert_eq!(
            perl_from_cargo_config("[env]\nOPENSSL_SRC_PERL = \"\"\n"),
            None
        );
        assert_eq!(perl_from_cargo_config(""), None);
    }

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    /// 每个测试一个空目录，下面放若干 `<目录>/.cargo/config.toml`；返回根目录。
    fn temp_root() -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "clairmap-xtask-perl-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("建目录");
        root
    }

    fn write_config(dir: &Path, file: &str, perl: &str) {
        std::fs::create_dir_all(dir).expect("建目录");
        std::fs::write(
            dir.join(file),
            format!("[env]\nOPENSSL_SRC_PERL = \"{perl}\"\n"),
        )
        .expect("写文件");
    }

    #[test]
    fn perl_config_dirs_go_from_the_nearest_ancestor_up_to_cargo_home() {
        let root = Path::new("/w/a/b");
        let dirs = cargo_config_dirs(root, Some(PathBuf::from("/ch")), Some(PathBuf::from("/h")));
        assert_eq!(
            dirs[..3],
            [
                root.join(".cargo"),
                Path::new("/w/a").join(".cargo"),
                Path::new("/w").join(".cargo")
            ]
        );
        assert_eq!(
            dirs.last(),
            Some(&PathBuf::from("/ch")),
            "CARGO_HOME 在最后"
        );
        // 没有 CARGO_HOME 时退回 ~/.cargo
        let dirs = cargo_config_dirs(root, None, Some(PathBuf::from("/h")));
        assert_eq!(dirs.last(), Some(&Path::new("/h").join(".cargo")));
        // 两者都没有：只有祖先目录
        let dirs = cargo_config_dirs(root, None, None);
        assert!(dirs.iter().all(|dir| dir.ends_with(".cargo")));
    }

    #[test]
    fn perl_the_nearest_cargo_config_wins() {
        let root = temp_root();
        let near = root.join("a").join("b").join(".cargo");
        let far = root.join("a").join(".cargo");
        write_config(&far, "config.toml", "far/perl");
        write_config(&near, "config.toml", "near/perl");
        let home = root.join("home").join(".cargo");
        write_config(&home, "config.toml", "home/perl");
        let dirs = [near.clone(), far.clone(), home.clone()];

        let found = perl_from_cargo_configs_in(&dirs).expect("有配置");
        assert_eq!(found, ("near/perl".to_string(), near.join("config.toml")));
        // 近处没有时用上一级，最后才是 CARGO_HOME
        assert_eq!(
            perl_from_cargo_configs_in(&dirs[1..]).map(|found| found.0),
            Some("far/perl".to_string())
        );
        assert_eq!(
            perl_from_cargo_configs_in(&dirs[2..]).map(|found| found.0),
            Some("home/perl".to_string())
        );
        assert_eq!(perl_from_cargo_configs_in(&[]), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn perl_cargo_config_without_extension_and_relative_paths_are_understood() {
        let root = temp_root();
        // 旧写法：没有扩展名的 `.cargo/config`
        let legacy = root.join("legacy").join(".cargo");
        write_config(&legacy, "config", "legacy/perl");
        assert_eq!(
            perl_from_cargo_configs_in(std::slice::from_ref(&legacy)).map(|found| found.0),
            Some("legacy/perl".to_string())
        );
        // relative = true：相对 `.cargo` 的上一级目录，不是 `.cargo` 本身，也不是当前目录
        let project = root.join("project").join(".cargo");
        std::fs::create_dir_all(&project).expect("建目录");
        std::fs::write(
            project.join("config.toml"),
            "[env]\nOPENSSL_SRC_PERL = { value = \"tools/perl.exe\", relative = true }\n",
        )
        .expect("写文件");
        let (value, file) =
            perl_from_cargo_configs_in(std::slice::from_ref(&project)).expect("有配置");
        assert_eq!(
            PathBuf::from(value),
            root.join("project").join("tools").join("perl.exe")
        );
        assert_eq!(file, project.join("config.toml"));
        // 配置文件里没有 perl 时继续找下一个目录
        let other = root.join("other").join(".cargo");
        std::fs::create_dir_all(&other).expect("建目录");
        std::fs::write(other.join("config.toml"), "[build]\njobs = 2\n").expect("写文件");
        assert_eq!(
            perl_from_cargo_configs_in(&[other, legacy]).map(|found| found.0),
            Some("legacy/perl".to_string())
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn perl_environment_beats_cargo_config_which_beats_path() {
        let root = temp_root();
        let dir = root.join(".cargo");
        write_config(&dir, "config.toml", "from/config");
        let dirs = [dir.clone()];

        // 环境变量最优先
        assert_eq!(
            locate_perl_from(Some("from/env".to_string()), &dirs),
            ("from/env".to_string(), Origin::Environment)
        );
        // 环境变量为空或只有空白，等于没设
        for blank in ["", "   "] {
            assert_eq!(
                locate_perl_from(Some(blank.to_string()), &dirs),
                (
                    "from/config".to_string(),
                    Origin::CargoConfig(dir.join("config.toml"))
                )
            );
        }
        // 没有环境变量：cargo 配置
        assert_eq!(
            locate_perl_from(None, &dirs),
            (
                "from/config".to_string(),
                Origin::CargoConfig(dir.join("config.toml"))
            )
        );
        // 都没有：PATH 上的 perl
        assert_eq!(
            locate_perl_from(None, &[]),
            ("perl".to_string(), Origin::Path)
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 本机检查：用真实的 perl 跑一遍（Windows 上要求原生 Windows Perl，Linux 与 macOS 上要求完整 perl）。
    /// 默认不运行：`cargo test -p xtask -- --ignored perl_real_perl`。`cargo xtask ci` 的第一步也会做同样的检查。
    #[test]
    #[ignore = "需要本机装有可用的 perl"]
    fn perl_real_perl_on_this_machine_is_usable() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("xtask 位于工作区根目录下")
            .to_path_buf();
        super::check(&root).unwrap_or_else(|error| panic!("{error:#}"));
    }
}
