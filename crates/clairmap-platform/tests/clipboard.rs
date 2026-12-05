//! 剪贴板文本（`clairmap_platform::clipboard`）的集成测试（NTE-001、D33）。
//!
//! 纯函数（缓冲转文本、外部工具的信任规则与参数、环境变量白名单）在所有平台运行；真实读取需要桌面会话，
//! 没有会话（或剪贴板里没有文本）时说明原因并跳过。测试从不改写剪贴板，也从不输出剪贴板内容。
//! 带超时与限长的子进程运行（`run_capture`）在 `src/clipboard.rs` 的单元测试里。

use std::ffi::OsString;

use clairmap_platform::clipboard::{
    self, CLIPBOARD_MAX_BYTES, ClipboardError, ToolExit, ToolFlavor, classify_tool_exit,
    passed_environment, text_from_utf8_output, text_from_utf16_buffer, tool_is_trusted, tool_specs,
};

fn utf16(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

// REQ: NTE-001
#[test]
fn nte_001_utf16_buffer_without_a_terminating_nul_is_taken_whole() {
    // CF_UNICODETEXT 的内存里不一定有结尾 NUL：按缓冲长度取全部。
    let text = text_from_utf16_buffer(&utf16("没有结尾的 NUL 文本")).expect("应能转换");
    assert_eq!(text.as_str(), "没有结尾的 NUL 文本");
}

// REQ: NTE-001
#[test]
fn nte_001_utf16_buffer_stops_at_the_first_nul_and_ignores_what_follows() {
    let mut buffer = utf16("first");
    buffer.push(0);
    buffer.extend(utf16("garbage after the terminator"));
    assert_eq!(
        text_from_utf16_buffer(&buffer).expect("应能转换").as_str(),
        "first"
    );
    // 带结尾 NUL 的常规情形
    let mut buffer = utf16("plain");
    buffer.push(0);
    assert_eq!(
        text_from_utf16_buffer(&buffer).expect("应能转换").as_str(),
        "plain"
    );
}

// REQ: NTE-001
#[test]
fn nte_001_empty_utf16_buffers_are_no_text() {
    assert_eq!(
        text_from_utf16_buffer(&[]).unwrap_err(),
        ClipboardError::NoText
    );
    assert_eq!(
        text_from_utf16_buffer(&[0]).unwrap_err(),
        ClipboardError::NoText
    );
    assert_eq!(
        text_from_utf16_buffer(&[0, 0x61, 0x62]).unwrap_err(),
        ClipboardError::NoText,
        "第一个单元就是 NUL：空文本"
    );
}

// REQ: NTE-001
#[test]
fn nte_001_lone_surrogates_in_utf16_become_replacement_characters_not_errors() {
    let buffer = [
        u16::from(b'a'),
        0xD800,
        u16::from(b'b'),
        0xDC00,
        u16::from(b'c'),
    ];
    let text = text_from_utf16_buffer(&buffer).expect("应能转换");
    assert_eq!(text.as_str(), "a\u{FFFD}b\u{FFFD}c");
    // 合法的代理项对（U+1F600）正常转换
    let pair = utf16("x\u{1F600}y");
    assert_eq!(pair.len(), 4);
    assert_eq!(
        text_from_utf16_buffer(&pair).expect("代理项对").as_str(),
        "x\u{1F600}y"
    );
}

// REQ: NTE-001
#[test]
fn nte_001_utf16_buffer_at_the_limit_is_accepted_and_beyond_it_is_too_large() {
    let at_limit = vec![u16::from(b'a'); CLIPBOARD_MAX_BYTES];
    let text = text_from_utf16_buffer(&at_limit).expect("刚好等于上限");
    assert_eq!(text.len(), CLIPBOARD_MAX_BYTES);
    drop(text);
    let beyond = vec![u16::from(b'a'); CLIPBOARD_MAX_BYTES + 1];
    assert_eq!(
        text_from_utf16_buffer(&beyond).unwrap_err(),
        ClipboardError::TooLarge
    );
    // 单元数没超限，但 UTF-8 字节数超限（每个汉字 3 字节）
    let wide = vec![0x6587u16; CLIPBOARD_MAX_BYTES / 3 + 1];
    assert!(wide.len() < CLIPBOARD_MAX_BYTES);
    assert_eq!(
        text_from_utf16_buffer(&wide).unwrap_err(),
        ClipboardError::TooLarge
    );
    // 超限之后有 NUL 截断：只看 NUL 之前的部分
    let mut truncated = vec![u16::from(b'a'); 10];
    truncated.push(0);
    truncated.extend(vec![u16::from(b'b'); CLIPBOARD_MAX_BYTES + 5]);
    assert_eq!(
        text_from_utf16_buffer(&truncated)
            .expect("NUL 之前很短")
            .len(),
        10
    );
}

// REQ: NTE-001
#[test]
fn nte_001_utf8_tool_output_is_validated_and_bounded() {
    assert_eq!(
        text_from_utf8_output("UTF-8 文本\n第二行".as_bytes())
            .expect("合法")
            .as_str(),
        "UTF-8 文本\n第二行"
    );
    assert_eq!(
        text_from_utf8_output(b"").unwrap_err(),
        ClipboardError::NoText,
        "空输出"
    );
    assert_eq!(
        text_from_utf8_output(b"bad \xFF byte").unwrap_err(),
        ClipboardError::InvalidEncoding
    );
    assert_eq!(
        text_from_utf8_output(&vec![b'a'; CLIPBOARD_MAX_BYTES + 1]).unwrap_err(),
        ClipboardError::TooLarge
    );
    assert_eq!(
        text_from_utf8_output(&vec![b'a'; CLIPBOARD_MAX_BYTES])
            .expect("刚好等于上限")
            .len(),
        CLIPBOARD_MAX_BYTES
    );
    // 结尾不带 NUL 的普通文本；BOM 与换行原样保留（解码与规整由核心的 decode_input 负责）
    assert_eq!(
        text_from_utf8_output("\u{FEFF}text\r\n".as_bytes())
            .expect("合法")
            .as_str(),
        "\u{FEFF}text\r\n"
    );
}

// REQ: NTE-001
#[test]
fn nte_001_external_tools_have_fixed_arguments_and_a_fixed_order() {
    let linux: Vec<(&str, &[&str])> = tool_specs(ToolFlavor::Linux)
        .iter()
        .map(|spec| (spec.file_name, spec.args))
        .collect();
    assert_eq!(
        linux,
        [
            ("wl-paste", &["--no-newline"][..]),
            ("xclip", &["-selection", "clipboard", "-o"][..]),
            ("xsel", &["-ob"][..]),
        ]
    );
    let mac = tool_specs(ToolFlavor::MacOs);
    assert_eq!(mac.len(), 1);
    assert_eq!((mac[0].file_name, mac[0].args), ("pbpaste", &[][..]));
    // 文件名里没有路径分隔符：只能在固定目录里找
    for spec in tool_specs(ToolFlavor::Linux).iter().chain(mac) {
        assert!(!spec.file_name.contains(['/', '\\']), "{}", spec.file_name);
    }
    assert_eq!(clipboard::TOOL_DIRS, ["/usr/bin", "/bin"]);
    assert_eq!(clipboard::TOOL_TIMEOUT.as_secs(), 3);
}

// REQ: NTE-001
#[test]
fn nte_001_external_tool_files_must_be_root_owned_executable_and_not_group_or_world_writable() {
    assert!(tool_is_trusted(true, 0, 0o755));
    assert!(
        tool_is_trusted(true, 0, 0o100_755),
        "st_mode 带文件类型位也行"
    );
    assert!(tool_is_trusted(true, 0, 0o555));
    assert!(
        tool_is_trusted(true, 0, 0o4755),
        "setuid 位不影响这里的判断"
    );
    assert!(!tool_is_trusted(true, 1000, 0o755), "属主不是 root");
    assert!(!tool_is_trusted(true, 0, 0o775), "组可写");
    assert!(!tool_is_trusted(true, 0, 0o757), "其他人可写");
    assert!(!tool_is_trusted(true, 0, 0o777));
    assert!(!tool_is_trusted(true, 0, 0o644), "没有执行位");
    assert!(
        !tool_is_trusted(false, 0, 0o755),
        "不是普通文件（目录、设备）"
    );
}

// REQ: NTE-001
#[test]
fn nte_001_external_tools_only_receive_display_related_environment_variables() {
    let environment = |name: &str| -> Option<OsString> {
        match name {
            "DISPLAY" => Some(":0".into()),
            "WAYLAND_DISPLAY" => Some("wayland-0".into()),
            "XDG_RUNTIME_DIR" => Some("/run/user/1000".into()),
            "XAUTHORITY" => Some("/home/user/.Xauthority".into()),
            "PATH" => Some("/tmp/evil".into()),
            "HOME" => Some("/home/user".into()),
            "LD_PRELOAD" => Some("/tmp/evil.so".into()),
            "ANTHROPIC_API_KEY" => Some("secret".into()),
            _ => None,
        }
    };
    let passed = passed_environment(environment);
    let names: Vec<&str> = passed.iter().map(|(name, _)| *name).collect();
    assert_eq!(
        names,
        [
            "DISPLAY",
            "WAYLAND_DISPLAY",
            "XDG_RUNTIME_DIR",
            "XAUTHORITY"
        ]
    );
    // 没设置或为空的变量不传
    let sparse = |name: &str| -> Option<OsString> {
        match name {
            "DISPLAY" => Some(":1".into()),
            "WAYLAND_DISPLAY" => Some(OsString::new()),
            _ => None,
        }
    };
    let passed = passed_environment(sparse);
    assert_eq!(passed.len(), 1);
    assert_eq!(passed[0].0, "DISPLAY");
    assert!(passed_environment(|_| None).is_empty());
}

// REQ: NTE-001
#[test]
fn nte_001_error_codes_are_stable_and_messages_never_carry_content() {
    let all = [
        (ClipboardError::Unavailable, "unavailable"),
        (ClipboardError::NoText, "no_text"),
        (ClipboardError::TooLarge, "too_large"),
        (ClipboardError::InvalidEncoding, "invalid_encoding"),
        (ClipboardError::Busy, "busy"),
        (ClipboardError::Timeout, "timeout"),
        (ClipboardError::Failed, "failed"),
    ];
    for (error, code) in all {
        assert_eq!(error.code(), code);
        assert!(!error.to_string().is_empty());
    }
}

// REQ: NTE-001
#[test]
fn nte_001_a_silent_non_zero_exit_within_the_timeout_means_no_text_not_a_failed_tool() {
    // xclip -o（“target STRING not available”）与 wl-paste（“Nothing is copied”）在剪贴板为空或没有文本类型时
    // 以退出码 1 结束，stdout 为空（stderr 已丢弃）：这是“没有文本”（命令层按 USAGE 提示改用 stdin），不是工具故障。
    assert_eq!(classify_tool_exit(Some(1), 0, false), ToolExit::NoText);
    assert_eq!(classify_tool_exit(Some(2), 0, false), ToolExit::NoText);
    assert_eq!(classify_tool_exit(Some(-1), 0, false), ToolExit::NoText);
    // 非零退出却有输出：工具自己出了问题
    assert_eq!(classify_tool_exit(Some(1), 1, false), ToolExit::Failed);
    assert_eq!(classify_tool_exit(Some(127), 4096, false), ToolExit::Failed);
    // 被信号终止（没有退出码）：无论有没有输出都是工具故障
    assert_eq!(classify_tool_exit(None, 0, false), ToolExit::Failed);
    assert_eq!(classify_tool_exit(None, 10, false), ToolExit::Failed);
    // 退出码 0：交给调用方解码；输出为空时解码得到 NoText
    assert_eq!(classify_tool_exit(Some(0), 0, false), ToolExit::Completed);
    assert_eq!(classify_tool_exit(Some(0), 5, false), ToolExit::Completed);
    // 超时优先于一切：不管退出码与输出
    for code in [None, Some(0), Some(1)] {
        for len in [0, 7] {
            assert_eq!(classify_tool_exit(code, len, true), ToolExit::TimedOut);
        }
    }
    // 归类对应的错误类别
    assert_eq!(ToolExit::Completed.error(), None);
    assert_eq!(ToolExit::NoText.error(), Some(ClipboardError::NoText));
    assert_eq!(ToolExit::Failed.error(), Some(ClipboardError::Failed));
    assert_eq!(ToolExit::TimedOut.error(), Some(ClipboardError::Timeout));
    // 一致性：所有“没有文本”的原因都是同一个错误类别，输出为空的解码也一样
    assert_eq!(
        text_from_utf8_output(b"").expect_err("空输出"),
        ClipboardError::NoText
    );
}

// REQ: NTE-001
#[test]
fn nte_001_reading_the_real_clipboard_is_skipped_without_a_desktop_session() {
    match clipboard::read_text() {
        Ok(text) => {
            // 只断言形状，不输出内容：剪贴板可能是用户的资料。
            assert!(!text.is_empty());
            assert!(text.len() <= CLIPBOARD_MAX_BYTES);
        }
        Err(error) => eprintln!("跳过：没有可读的剪贴板文本（{}）", error.code()),
    }
}
