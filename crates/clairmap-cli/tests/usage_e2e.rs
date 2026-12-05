//! 命令行层的黑盒测试（真实的 `clairmap` 二进制）：
//!
//! - CLI-01、LOG-004：clap 层的用法错误不回显用户给的内容（笔记正文、选项取值、很长的未知命令名），文本与 `--json` 信封都一样，
//!   也没有原始控制字节；
//! - CLI-04：stdout 的读端提前关闭（`| head`、`| less` 退出）时不 panic、不是 101，保持命令本来的退出码；
//! - CLI-05：全局选项带值写在命令之前时，`-h` 与缺少必填参数仍显示该命令的帮助。

mod common;

use std::io::Read;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use common::{CLAIRMAP, Sandbox, marker, path_arg, raw_unsafe_chars, write_file};

// ---------------------------------------------------------------------------------------------
// CLI-01、LOG-004：用法错误不回显输入
// ---------------------------------------------------------------------------------------------

#[test]
fn log_004_clap_usage_errors_never_echo_a_note_body_an_option_value_or_a_long_command_name() {
    let sandbox = Sandbox::new("usage-echo");
    let secret = marker("SECRET-NOTE");
    // 忘写 --text：整段正文被当作多出来的位置参数。
    let body = format!("OA admin / {secret}");
    // 选项的取值：带 ESC 序列（改终端标题）与响铃。
    let value = format!("{secret}\u{1b}]0;PWNED\u{7}red");
    // 未知命令名：开头有控制字符，标记在回显上限（32 个字符）之外。
    let command = format!("\u{1b}]0;x\u{7}{}{secret}", "y".repeat(40));
    let cases: [(&str, Vec<&str>); 4] = [
        ("note add <正文>", vec!["note", "add", &body]),
        ("--depth <值>", vec!["import", "x", "--depth", &value]),
        (
            "--on-duplicate <值>",
            vec!["import", "x", "--on-duplicate", &value],
        ),
        ("未知命令", vec![&command]),
    ];
    for (label, args) in cases {
        for json in [false, true] {
            let mut full = args.clone();
            if json {
                full.push("--json");
            }
            let run = sandbox.run(&full);
            assert_eq!(run.code, 2, "{label}：{}", run.stderr);
            assert!(
                !run.combined().contains(&secret),
                "{label}（json={json}）：输出回显了输入\n{}",
                run.combined()
            );
            for (name, text) in [("标准输出", &run.stdout), ("标准错误", &run.stderr)] {
                let bad = raw_unsafe_chars(text);
                assert!(
                    bad.is_empty(),
                    "{label}（json={json}）：{name}里有原始控制字符 {bad:?}\n{text}"
                );
            }
            if json {
                assert_eq!(run.error_code(), "USAGE", "{label}");
                assert!(run.stderr.is_empty(), "{label}：--json 时错误只在信封里");
            }
        }
    }
    // 用法错误发生在初始化之前：什么状态都没有创建。
    assert!(!sandbox.keys().exists() && !sandbox.data().exists());

    // 提示仍然有用：位置参数形态告诉用户笔记正文怎么给；取值无效给出可选值。
    let run = sandbox.run(&["note", "add", &body]);
    assert!(run.stderr.contains("--text -"), "{}", run.stderr);
    let run = sandbox.run(&["import", "x", "--on-duplicate", &value]);
    assert!(run.stderr.contains("append"), "{}", run.stderr);
}

// ---------------------------------------------------------------------------------------------
// CLI-05：全局选项带值写在命令之前
// ---------------------------------------------------------------------------------------------

/// 端到端测试不受运行它的机器上的 `CLAIRMAP_…` 变量影响：开发机或 CI 上设置的配置变量（这里在命令上模拟一个，
/// 大小写混写的也算）经测试工具去掉之后，`config get` 读到的是缺省值、来源层是 `default`。
#[test]
fn arc_013_e2e_commands_ignore_clairmap_variables_set_around_the_tests() {
    let sandbox = Sandbox::new("env-isolation");
    let mut command = sandbox.command(&["config", "get", "import.on_duplicate", "--json"]);
    command
        .env("CLAIRMAP_IMPORT_ON_DUPLICATE", "remind")
        .env("Clairmap_Log_Level", "not-a-level");
    common::without_clairmap_env(&mut command);
    let output = command
        .stdin(Stdio::null())
        .output()
        .expect("运行 clairmap");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let envelope: serde_json::Value = serde_json::from_str(&stdout).expect("JSON");
    assert_eq!(envelope["data"]["value"], "append", "{stdout}");
    assert_eq!(envelope["data"]["source"], "default", "{stdout}");
}

/// 不带沙盒目录参数地运行（全局选项由测试自己放在想要的位置）。
fn bare(args: &[&str]) -> (i32, String, String) {
    let mut command = Command::new(CLAIRMAP);
    command.args(args).stdin(Stdio::null());
    common::without_clairmap_env(&mut command);
    let output = command.output().expect("运行 clairmap");
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn plt_018_help_and_usage_errors_show_the_command_page_when_global_options_with_values_come_first()
{
    let sandbox = Sandbox::new("global-first");
    let (keys, data) = (path_arg(&sandbox.keys()), path_arg(&sandbox.data()));
    let (_, page, _) = bare(&["note", "add", "-h"]);
    assert!(page.starts_with("记一条随手记"), "{page}");
    for args in [
        vec!["--data-dir", &data, "note", "add", "-h"],
        vec![
            "--key-dir",
            &keys,
            "--data-dir",
            &data,
            "note",
            "add",
            "--help",
        ],
        vec!["--data-dir", &data, "--quiet", "note", "add", "-h"],
    ] {
        let (code, stdout, _) = bare(&args);
        assert_eq!(code, 0, "{args:?}");
        assert_eq!(stdout, page, "{args:?}");
    }
    // 缺少必填参数：该命令的用法与示例。
    let (code, _, stderr) = bare(&["--data-dir", &data, "--key-dir", &keys, "import"]);
    assert_eq!(code, 2);
    assert!(
        stderr.contains("用法：clairmap import <路径>..."),
        "{stderr}"
    );
    assert!(stderr.contains("示例："), "{stderr}");
    // 什么状态都没有创建。
    assert!(!sandbox.keys().exists() && !sandbox.data().exists());
}

// ---------------------------------------------------------------------------------------------
// CLI-04：输出管道提前关闭
// ---------------------------------------------------------------------------------------------

#[test]
fn plt_009_a_closed_stdout_pipe_neither_panics_nor_changes_the_exit_code() {
    let sandbox = Sandbox::new("closed-pipe");
    // 输出要远大于管道缓冲（Windows 的匿名管道只有 4 KiB，Linux 是 64 KiB）：读一个字节就关闭读端时，
    // 命令一定还在写。名称长一些，几百个文件的报告就有一二百 KiB。
    let root = sandbox.src().join("很多文件");
    let padding = "x".repeat(100);
    for index in 0..800 {
        write_file(
            &root,
            &format!("{index:04}-{padding}.txt"),
            format!("第 {index} 个文件的内容").as_bytes(),
        );
    }
    let mut child = sandbox
        .command(&[
            "import",
            &path_arg(&root),
            "--recursive",
            "--max-items",
            "10000",
            "--quiet",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("启动 clairmap");
    let mut stdout = child.stdout.take().expect("标准输出管道");
    let mut stderr = child.stderr.take().expect("标准错误管道");
    let stderr_reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stderr.read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    });
    // 导入完成之后才有输出：读到第一个字节，立刻关闭读端。
    let mut first = [0u8; 1];
    stdout.read_exact(&mut first).expect("读到输出的第一个字节");
    drop(stdout);
    let deadline = Instant::now() + Duration::from_secs(120);
    let status = loop {
        match child.try_wait().expect("查询子进程") {
            Some(status) => break status,
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                panic!("命令在读端关闭之后没有退出");
            }
            None => thread::sleep(Duration::from_millis(20)),
        }
    };
    let stderr = stderr_reader.join().expect("读取标准错误的线程");
    assert!(
        !stderr.contains("panicked") && !stderr.contains("failed printing"),
        "不得 panic：{stderr}"
    );
    assert_eq!(
        status.code(),
        Some(0),
        "导入本身成功：退出码不变，不是 101\n{stderr}"
    );
}
