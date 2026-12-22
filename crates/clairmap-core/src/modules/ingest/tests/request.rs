//! 导入请求的校验、规范化与根的解析（设计 6.1）：ING-001、ING-002、ING-005、ING-006、ING-007、ING-011、LOG-004。
//!
//! 文本规则（大小、来源、glob、扩展名、`--source-for`、数值上界）是纯函数，在所有平台运行；需要真实目录的用例
//! （根的解析、去重、嵌套、自身数据保护）用临时目录，建不了链接时说明原因并跳过。

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use clairmap_contracts::config::ImportConfig;
use clairmap_contracts::ingest::{DuplicatePolicy, ImportParams, codes};

use super::fixture::{Tree, make_dir_link, params, plan_for, recursive, skip};
use crate::modules::ingest::error::IngestError;
use crate::modules::ingest::request::{
    CASE_INSENSITIVE_FS, ImportSpec, Limits, PatternSet, ProtectedSet, RootOutcome,
    absolutize_root, effective_io_threads, extension_of, key_is_inside, match_source_for,
    normalize_source, parse_size, path_key_with, prepare,
};
#[cfg(windows)]
use crate::modules::ingest::request::{check_scoped_paths, root_contains};
use crate::modules::ingest::test_support::{TestProject, ids_of};
use crate::modules::ingest::{
    DEFAULT_IO_THREADS_MAX, DEFAULT_MAX_ITEMS, ImportRequest, MAX_DEPTH, MAX_DIR_ENTRIES,
    MAX_ITEMS_CAP, MAX_PATH_STORED, SKIPPED_ITEMS_CAP,
};

fn usage_reason(result: Result<impl Sized, IngestError>) -> &'static str {
    match result {
        Err(IngestError::Usage { reason }) => reason,
        Err(other) => panic!("期望 USAGE，得到 {other}"),
        Ok(_) => panic!("期望 USAGE，却成功了"),
    }
}

fn parse(params: &ImportParams) -> Result<ImportSpec, IngestError> {
    ImportSpec::parse(params, &ImportConfig::default())
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_string()).collect()
}

// ---------- 大小文本 ----------

// REQ: ING-011
#[test]
fn ing_011_size_text_uses_binary_units_and_rejects_nonsense() {
    let ok = |text: &str| parse_size(text).unwrap_or_else(|error| panic!("{text}：{error}"));
    assert_eq!(ok("0"), 0);
    assert_eq!(ok("1024"), 1024);
    assert_eq!(ok("1B"), 1);
    assert_eq!(ok("1k"), 1024);
    assert_eq!(ok("1KB"), 1024);
    assert_eq!(ok("10KiB"), 10 * 1024);
    assert_eq!(ok("500M"), 500 * 1024 * 1024);
    assert_eq!(ok("500mb"), 500 * 1024 * 1024);
    assert_eq!(ok("2G"), 2 * 1024 * 1024 * 1024);
    assert_eq!(ok("2 GB"), 2 * 1024 * 1024 * 1024);
    assert_eq!(ok(" 1T "), 1u64 << 40);
    assert_eq!(ok("1TB"), 1u64 << 40);
    for bad in [
        "",
        " ",
        "M",
        "1.5G",
        "-1",
        "+1",
        "12X",
        "1 2",
        "1MBB",
        "１０",
        "0x10",
        "1e3",
        "99999999999T",
        "18446744073709551616",
    ] {
        usage_reason(parse_size(bad));
    }
    // 错误信息不回显输入。
    let reason = usage_reason(parse_size("SECRET-MARKER"));
    assert!(!reason.contains("SECRET-MARKER"));
}

// ---------- 来源文本 ----------

// REQ: ING-006
#[test]
fn ing_006_source_text_is_trimmed_validated_and_empty_means_null() {
    assert_eq!(
        normalize_source("  客户 IT 邮件 ").expect("合法"),
        Some("客户 IT 邮件".to_string())
    );
    assert_eq!(normalize_source("").expect("空"), None);
    assert_eq!(normalize_source("  \t ").expect("全空白"), None);
    assert_eq!(
        normalize_source(&"字".repeat(200)).expect("200 个字符"),
        Some("字".repeat(200))
    );
    usage_reason(normalize_source(&"字".repeat(201)));
    for bad in [
        "a\nb",
        "a\u{1b}[31mb",
        "a\u{202e}b",
        "a\u{200b}b",
        "a\u{feff}b",
        "a\0b",
    ] {
        usage_reason(normalize_source(bad));
    }
    let reason = usage_reason(normalize_source("SECRET\nMARKER"));
    assert!(!reason.contains("SECRET"));
}

// REQ: ING-006
#[test]
fn ing_006_source_text_rejects_every_character_the_terminal_display_escapes() {
    // 行与段分隔符（Zl、Zp）不是 Cc，阿拉伯字母标记（U+061C）与蒙古文元音分隔符（U+180E）是格式字符：
    // 来源与 `text::is_unsafe_char`（终端显示转义的集合）用同一份集合，不能有一个字符能存进来源却在显示时要转义。
    for bad in [
        "a\u{2028}b",
        "a\u{2029}b",
        "a\u{061c}b",
        "a\u{180e}b",
        "a\u{85}b",
        "a\u{ad}b",
        "a\u{2066}b",
        "a\u{fff9}b",
    ] {
        usage_reason(normalize_source(bad));
    }
    // 两端的不可见字符不是空白（trim 不会去掉），同样被拒；而一般的空白与全角空格在两端被去掉，在中间保留。
    usage_reason(normalize_source("\u{061c}客户"));
    assert_eq!(
        normalize_source("\u{3000}客户\u{3000}邮件 ").expect("合法"),
        Some("客户\u{3000}邮件".to_string())
    );
    // 集合只有一份：凡是终端显示要转义的字符，出现在来源中间都不被接受。
    for c in (0u32..=0x2FFFF).filter_map(char::from_u32) {
        if crate::text::is_unsafe_char(c) {
            let source = format!("来{c}源");
            assert!(
                matches!(normalize_source(&source), Err(IngestError::Usage { .. })),
                "U+{:04X} 要转义显示，来源不应接受",
                u32::from(c)
            );
        }
    }
    // 批次来源与 `--source-for` 走同一条规则。
    let tree = Tree::new();
    tree.mkdir("a");
    let a = tree.plain().join("a");
    let mut request = params(&[a.as_path()]);
    request.source = Some("批次\u{2028}来源".to_string());
    usage_reason(parse(&request));
    let mut request = params(&[a.as_path()]);
    request.source_for = vec![format!("{}=根\u{061c}来源", a.to_string_lossy())];
    usage_reason(parse(&request));
}

// ---------- --source-for ----------

// REQ: ING-006
#[test]
fn ing_006_source_for_takes_the_longest_matching_root_when_paths_contain_equals() {
    let tree = Tree::new();
    let short = tree.mkdir("a");
    let long = tree.mkdir("a=b");
    let text = |path: &Path| path.to_string_lossy().into_owned();
    // 两个根都给：`<a=b>=src` 有两种切分，取与已给根匹配的最长一种（左半是 `a=b`，来源是 `src`）。
    let mut request = params(&[
        tree.plain().join("a").as_path(),
        tree.plain().join("a=b").as_path(),
    ]);
    request.source_for = vec![format!("{}=src", text(&tree.plain().join("a=b")))];
    let spec = parse(&request).expect("解析");
    let plan = spec.resolve(ProtectedSet::empty()).expect("解析根");
    assert_eq!(plan.roots[0].source, None, "第一个根没有来源");
    assert_eq!(plan.roots[1].source.as_deref(), Some("src"));

    // 只给 `a`：同一条值只有一种切分有效：左半 `a`，来源 `b=src`。
    let mut request = params(&[tree.plain().join("a").as_path()]);
    request.source_for = vec![format!("{}=b=src", text(&tree.plain().join("a")))];
    let plan = parse(&request)
        .expect("解析")
        .resolve(ProtectedSet::empty())
        .expect("解析根");
    assert_eq!(plan.roots[0].source.as_deref(), Some("b=src"));
    let _ = (short, long);

    // 来源里再带 `=` 也不影响：根 `a=b`，来源 `x=y`。
    let mut request = params(&[tree.plain().join("a=b").as_path()]);
    request.source_for = vec![format!("{}=x=y", text(&tree.plain().join("a=b")))];
    let plan = parse(&request)
        .expect("解析")
        .resolve(ProtectedSet::empty())
        .expect("解析根");
    assert_eq!(plan.roots[0].source.as_deref(), Some("x=y"));
}

// REQ: ING-006
#[test]
fn ing_006_source_for_without_a_matching_root_or_for_the_same_root_twice_is_usage() {
    let tree = Tree::new();
    tree.mkdir("a");
    tree.mkdir("b");
    let a = tree.plain().join("a");
    let b = tree.plain().join("b");
    let text = |path: &Path| path.to_string_lossy().into_owned();
    for bad in [
        format!("{}=x", text(&b)),    // b 不是给定的根
        "no-equals-sign".to_string(), // 没有等号
        "=only-source".to_string(),   // 路径为空
        format!("{}x=y", text(&a)),   // 路径只是前缀相同，不是同一个根
    ] {
        let mut request = params(&[a.as_path()]);
        request.source_for = vec![bad];
        usage_reason(parse(&request));
    }
    // 同一个根给了两个来源。
    let mut request = params(&[a.as_path()]);
    request.source_for = vec![format!("{}=x", text(&a)), format!("{}=y", text(&a))];
    usage_reason(parse(&request));
    // 来源本身不合法。
    let mut request = params(&[a.as_path()]);
    request.source_for = vec![format!("{}=bad\nvalue", text(&a))];
    usage_reason(parse(&request));
    // 路径写法不同但指向同一个根（末尾的分隔符、`.` 段）算同一个。
    let mut request = params(&[a.as_path()]);
    request.source_for = vec![format!(
        "{}{}.{}=x",
        text(&a),
        std::path::MAIN_SEPARATOR,
        ""
    )];
    let spec = parse(&request);
    assert!(spec.is_ok(), "带 `.` 段的写法仍应匹配：{:?}", spec.err());
}

// REQ: ING-006
#[test]
fn ing_006_match_source_for_is_case_folded_only_when_the_platform_is_case_insensitive() {
    let tree = Tree::new();
    let upper = tree.plain().join("Data");
    let lower = tree.plain().join("data");
    let text = |path: &Path| path.to_string_lossy().into_owned();
    let keys = |ci: bool| vec![path_key_with(&upper, ci)];
    let entry = format!("{}=x", text(&lower));
    assert!(match_source_for(&entry, &keys(true), true).is_ok());
    usage_reason(match_source_for(&entry, &keys(false), false));
}

// REQ: ING-006
#[test]
fn ing_006_source_for_overrides_one_root_and_a_nested_root_keeps_its_own_source() {
    let tree = Tree::new();
    tree.write("outer/a.txt", b"a");
    tree.write("outer/inner/b.txt", b"b");
    let outer = tree.plain().join("outer");
    let inner = tree.plain().join("outer").join("inner");
    let mut request = params(&[outer.as_path(), inner.as_path()]);
    request.source = Some("批次来源".to_string());
    request.source_for = vec![format!("{}=外层来源", outer.to_string_lossy())];
    let plan = parse(&request)
        .expect("解析")
        .resolve(ProtectedSet::empty())
        .expect("解析根");
    assert_eq!(plan.roots[0].source.as_deref(), Some("外层来源"));
    assert_eq!(
        plan.roots[1].source.as_deref(),
        Some("批次来源"),
        "嵌套的内层根取自己的来源，不继承外层的覆盖"
    );
    // 空来源明确清空批次来源。
    let mut request = params(&[outer.as_path()]);
    request.source = Some("批次来源".to_string());
    request.source_for = vec![format!("{}=", outer.to_string_lossy())];
    let plan = parse(&request)
        .expect("解析")
        .resolve(ProtectedSet::empty())
        .expect("解析根");
    assert_eq!(plan.roots[0].source, None);
}

// ---------- glob ----------

// REQ: ING-002
#[test]
fn ing_002_glob_name_patterns_match_at_any_depth_and_path_patterns_from_the_root() {
    let set =
        |patterns: &[&str], ci: bool| PatternSet::compile(&strings(patterns), ci).expect("编译");
    let names = set(&["*.tmp", "node_modules", "~$*"], false);
    assert!(names.is_match("a.tmp", "x/y/a.tmp"));
    assert!(names.is_match("node_modules", "web/node_modules"));
    assert!(names.is_match("~$report.docx", "~$report.docx"));
    assert!(!names.is_match("a.txt", "a.txt"));
    assert!(!names.is_match("a.tmpx", "a.tmpx"));
    // 名称模式不拿路径去匹配：目录名叫 x.tmp 才会命中，上级目录是 x.tmp 不会命中里面的文件。
    assert!(!names.is_match("inner.txt", "x.tmp/inner.txt"));

    let paths = set(&["docs/*.md", "**/build/**", "/top.txt", "a/b"], false);
    assert!(paths.is_match("readme.md", "docs/readme.md"));
    assert!(
        !paths.is_match("readme.md", "docs/sub/readme.md"),
        "* 不跨目录"
    );
    assert!(
        !paths.is_match("readme.md", "other/docs/readme.md"),
        "路径模式锚定在导入根"
    );
    assert!(paths.is_match("x.o", "src/build/x.o"));
    assert!(paths.is_match("x.o", "build/deep/x.o"));
    assert!(
        paths.is_match("top.txt", "top.txt"),
        "开头的 / 去掉，仍锚定在根"
    );
    assert!(!paths.is_match("top.txt", "sub/top.txt"));
    assert!(paths.is_match("b", "a/b"));

    // 结尾的 / 去掉：`docs/` 就是名为 docs 的条目。
    let trailing = set(&["docs/"], false);
    assert!(trailing.is_match("docs", "x/docs"));

    // 大小写规则
    let sensitive = set(&["*.TXT"], false);
    assert!(!sensitive.is_match("a.txt", "a.txt"));
    assert!(sensitive.is_match("a.TXT", "a.TXT"));
    let insensitive = set(&["*.TXT", "Docs/*.MD"], true);
    assert!(insensitive.is_match("a.txt", "a.txt"));
    assert!(insensitive.is_match("x.md", "docs/x.md"));

    // 没有模式
    assert!(set(&[], false).is_empty());
}

// REQ: ING-002
#[test]
fn ing_002_invalid_and_empty_globs_are_usage_and_never_echo_the_pattern() {
    for bad in ["", "/", "//", "[abc", "a{b", "**/**/[", "\0"] {
        let reason = usage_reason(PatternSet::compile(&strings(&[bad]), false));
        assert!(!reason.contains("abc"));
    }
    // 命令参数里的非法 glob 同样是 USAGE。
    let tree = Tree::new();
    let mut request = params(&[tree.plain()]);
    request.include = strings(&["[SECRET-MARKER"]);
    let reason = usage_reason(parse(&request));
    assert!(!reason.contains("SECRET-MARKER"));
    let mut request = params(&[tree.plain()]);
    request.exclude = strings(&["[SECRET-MARKER"]);
    usage_reason(parse(&request));
}

// ---------- 扩展名名单 ----------

// REQ: ING-011
#[test]
fn ing_011_extension_lists_look_at_deny_first_then_allow() {
    assert_eq!(extension_of(OsStr::new("a.TXT")).as_deref(), Some("txt"));
    assert_eq!(extension_of(OsStr::new("a.tar.GZ")).as_deref(), Some("gz"));
    assert_eq!(
        extension_of(OsStr::new(".env")),
        None,
        "只有前导点的名字没有扩展名"
    );
    assert_eq!(extension_of(OsStr::new("noext")), None);
    assert_eq!(extension_of(OsStr::new("trailing.")), None);

    let tree = Tree::new();
    let verdict = |allow: &[&str], deny: &[&str], name: &str| {
        let config = ImportConfig {
            allow_extensions: strings(allow),
            deny_extensions: strings(deny),
            ..ImportConfig::default()
        };
        ImportSpec::parse(&params(&[tree.plain()]), &config)
            .expect("解析")
            .filter
            .extension_verdict(OsStr::new(name))
    };
    assert_eq!(verdict(&[], &[], "a.exe"), None);
    assert_eq!(
        verdict(&[], &["exe", ".TMP"], "a.exe"),
        Some(codes::reason::EXTENSION_DENIED)
    );
    assert_eq!(
        verdict(&[], &["exe", ".TMP"], "b.tmp"),
        Some(codes::reason::EXTENSION_DENIED)
    );
    assert_eq!(verdict(&[], &["exe"], "a.txt"), None);
    assert_eq!(verdict(&["docx", "xlsx"], &[], "a.docx"), None);
    assert_eq!(verdict(&["docx", "xlsx"], &[], "a.DOCX"), None);
    assert_eq!(
        verdict(&["docx"], &[], "a.pdf"),
        Some(codes::reason::EXTENSION_NOT_ALLOWED)
    );
    assert_eq!(
        verdict(&["docx"], &[], "noext"),
        Some(codes::reason::EXTENSION_NOT_ALLOWED)
    );
    assert_eq!(
        verdict(&["docx"], &["docx"], "a.docx"),
        Some(codes::reason::EXTENSION_DENIED),
        "同时设置时先看 deny 名单"
    );
    // 名单里的无效项
    for bad in ["", ".", "a.b", "a/b", "a b"] {
        let config = ImportConfig {
            deny_extensions: strings(&[bad]),
            ..ImportConfig::default()
        };
        usage_reason(ImportSpec::parse(&params(&[tree.plain()]), &config));
    }
}

// ---------- 根文本 ----------

// REQ: ING-002
#[test]
fn ing_002_empty_and_nul_roots_are_rejected_everywhere() {
    for bad in ["", "a\0b"] {
        let reason = usage_reason(absolutize_root(bad));
        assert!(reason.contains("invalid_root"));
    }
    let mut request = params(&[]);
    request.paths = Vec::new();
    usage_reason(parse(&request));
}

// REQ: ING-002
#[cfg(windows)]
#[test]
fn ing_002_reserved_name_root_is_rejected() {
    for bad in [
        "CON",
        r"C:\data\NUL",
        r"C:\data\con.txt",
        r"\\.\pipe\x",
        r"\\.\C:\x",
        r"C:\data\file.",
        r"C:\data\file ",
        "a.txt:Zone.Identifier",
        r"C:\data\a.txt::$DATA",
        r"\\?\GLOBALROOT\Device\x",
    ] {
        let reason = usage_reason(absolutize_root(bad));
        assert!(reason.contains("invalid_root"), "{reason}");
        // 回显检查：错误信息不含输入。
        assert!(!reason.contains("Zone.Identifier") && !reason.contains("pipe"));
    }
    // `\\?\` 形式的保留名是普通文件名，允许；普通根照常。
    for ok in [
        r"\\?\C:\data\CON",
        r"\\?\C:\data\file.",
        r"C:\data",
        r"C:\data\a b.txt",
    ] {
        assert!(absolutize_root(ok).is_ok(), "{ok}");
    }
    // 命令参数里同样被拒，并且不建任何计划。
    let request = params(&[Path::new("CON")]);
    usage_reason(parse(&request));
}

// REQ: ING-002
#[cfg(not(windows))]
#[test]
fn ing_002_reserved_name_root_is_rejected() {
    // Unix 没有保留名：`CON` 与带冒号的名字都是普通文件名，只拒绝空与 NUL。
    skip(
        "Unix 没有 Windows 的保留名规则；根文本的 Windows 规则在 clairmap-platform 的纯函数测试里全平台覆盖",
    );
    assert!(absolutize_root("CON").is_ok());
    assert!(absolutize_root("a:b").is_ok());
}

// ---------- 数值与合并 ----------

// REQ: ING-011
#[test]
fn ing_011_config_and_command_line_merge_with_command_line_winning() {
    let tree = Tree::new();
    let base = params(&[tree.plain()]);

    // 缺省：不设大小上限（D34），隐藏文件照常导入（D30），重复追加，文件数上限 5,000,000。
    let spec = parse(&base).expect("缺省");
    assert_eq!(spec.filter.max_size, None);
    assert!(!spec.filter.skip_hidden);
    assert!(!spec.filter.recursive);
    assert_eq!(spec.on_duplicate, DuplicatePolicy::Append);
    assert_eq!(spec.limits.max_files, 5_000_000);
    assert_eq!(spec.max_items, DEFAULT_MAX_ITEMS);
    assert!(!spec.fresh);

    // 配置的 MiB 换算成字节；命令行的大小文本优先。
    let config = ImportConfig {
        max_file_size_mb: Some(5),
        max_files: 77,
        on_duplicate: DuplicatePolicy::Remind,
        skip_hidden: true,
        ..ImportConfig::default()
    };
    let spec = ImportSpec::parse(&base, &config).expect("配置");
    assert_eq!(spec.filter.max_size, Some(5 * 1024 * 1024));
    assert_eq!(spec.limits.max_files, 77);
    assert_eq!(spec.on_duplicate, DuplicatePolicy::Remind);
    assert!(spec.filter.skip_hidden);
    let mut request = base.clone();
    request.max_size = Some("1K".to_string());
    request.max_files = Some(9);
    request.on_duplicate = Some(DuplicatePolicy::Append);
    request.skip_hidden = false;
    let spec = ImportSpec::parse(&request, &config).expect("命令行");
    assert_eq!(spec.filter.max_size, Some(1024));
    assert_eq!(spec.limits.max_files, 9);
    assert_eq!(spec.on_duplicate, DuplicatePolicy::Append);
    assert!(
        spec.filter.skip_hidden,
        "skip_hidden 与配置取“或”：单次运行关不掉配置里的 true"
    );

    // 配置的 MiB 溢出。
    let huge = ImportConfig {
        max_file_size_mb: Some(u64::MAX),
        ..ImportConfig::default()
    };
    let reason = usage_reason(ImportSpec::parse(&base, &huge));
    assert_eq!(reason, "import.max_file_size_mb（配置）太大");
    // 命令行给了大小时，配置里的溢出值不起作用。
    let mut request = base.clone();
    request.max_size = Some("1K".to_string());
    assert_eq!(
        ImportSpec::parse(&request, &huge)
            .expect("命令行优先")
            .filter
            .max_size,
        Some(1024)
    );
    // 数值的边界。
    let mut request = base.clone();
    request.max_items = Some(MAX_ITEMS_CAP + 1);
    usage_reason(parse(&request));
    request.max_items = Some(MAX_ITEMS_CAP);
    assert_eq!(parse(&request).expect("上限").max_items, MAX_ITEMS_CAP);
    request.max_items = Some(0);
    assert_eq!(parse(&request).expect("0 条").max_items, 0);
    let mut request = base.clone();
    request.max_files = Some(0);
    let reason = usage_reason(parse(&request));
    assert!(
        reason.contains("max_files（命令参数）") && !reason.contains("import."),
        "来自命令参数：{reason}"
    );
    let zero = ImportConfig {
        max_files: 0,
        ..ImportConfig::default()
    };
    // 来自配置的非法值：报错写明配置键与来源（CLI-02），命令层据此把建议换成 config get / unset 这个键。
    let reason = usage_reason(ImportSpec::parse(&base, &zero));
    assert_eq!(reason, "import.max_files（配置）至少为 1");
    // 命令行给了合法值时，配置里的 0 不起作用（命令行优先）。
    let mut request = base.clone();
    request.max_files = Some(3);
    assert_eq!(
        ImportSpec::parse(&request, &zero)
            .expect("命令行优先")
            .limits
            .max_files,
        3
    );
    let mut request = base.clone();
    request.max_size = Some("abc".to_string());
    usage_reason(parse(&request));
}

// REQ: ING-002
#[test]
fn ing_002_depth_implies_recursion_and_exclude_unions_config_and_command_line() {
    let tree = Tree::new();
    let mut request = params(&[tree.plain()]);
    request.depth = Some(2);
    let spec = parse(&request).expect("解析");
    assert!(spec.filter.recursive, "给了深度就是要进入子目录");
    assert_eq!(spec.filter.depth, Some(2));
    assert_eq!(spec.filter.depth_limit(&spec.limits), 2);
    request.depth = Some(100_000);
    let spec = parse(&request).expect("解析");
    assert_eq!(
        spec.filter.depth_limit(&spec.limits),
        MAX_DEPTH,
        "实现上限 256 层"
    );

    let config = ImportConfig {
        exclude: strings(&["*.tmp"]),
        ..ImportConfig::default()
    };
    let mut request = params(&[tree.plain()]);
    request.exclude = strings(&["*.bak"]);
    let spec = ImportSpec::parse(&request, &config).expect("解析");
    assert!(spec.filter.excluded("a.tmp", "a.tmp"));
    assert!(spec.filter.excluded("a.bak", "a.bak"));
    assert!(!spec.filter.excluded("a.txt", "a.txt"));
}

// REQ: ING-002
#[test]
fn ing_002_resource_limits_default_to_the_documented_constants_and_io_threads_are_clamped() {
    let limits = Limits::new(123);
    assert_eq!(limits.max_depth, 256);
    assert_eq!(limits.max_dir_entries, 2_000_000);
    assert_eq!(limits.max_files, 123);
    assert_eq!(limits.skipped_items_cap, 50_000);
    assert_eq!(limits.max_path_units, MAX_PATH_STORED);
    assert_eq!(
        (MAX_DEPTH, MAX_DIR_ENTRIES, SKIPPED_ITEMS_CAP),
        (256, 2_000_000, 50_000)
    );
    assert_eq!(MAX_PATH_STORED, if cfg!(windows) { 32_768 } else { 4096 });

    // 未设置：min(4, 核数)，至少 1。
    assert_eq!(effective_io_threads(None, 1), 1);
    assert_eq!(effective_io_threads(None, 2), 2);
    assert_eq!(effective_io_threads(None, 64), DEFAULT_IO_THREADS_MAX);
    assert_eq!(effective_io_threads(None, 0), 1);
    // 设置了：钳制在 1..=32。
    assert_eq!(effective_io_threads(Some(0), 8), 1);
    assert_eq!(effective_io_threads(Some(1), 8), 1);
    assert_eq!(effective_io_threads(Some(8), 1), 8);
    assert_eq!(effective_io_threads(Some(32), 8), 32);
    assert_eq!(effective_io_threads(Some(33), 8), 32);
    assert_eq!(effective_io_threads(Some(u32::MAX), 8), 32);
}

// ---------- 路径键 ----------

// REQ: ING-002
#[test]
fn ing_002_path_keys_compare_by_component_boundary_and_optional_case_folding() {
    let key = |text: &str, ci: bool| path_key_with(Path::new(text), ci);
    if cfg!(windows) {
        assert!(key_is_inside(
            &key(r"C:\Data\Sub", true),
            &key(r"c:\data", true)
        ));
        assert!(key_is_inside(
            &key(r"C:\data", true),
            &key(r"C:\data\", true)
        ));
        assert!(!key_is_inside(
            &key(r"C:\data2", true),
            &key(r"C:\data", true)
        ));
        assert!(!key_is_inside(
            &key(r"C:\Data", false),
            &key(r"C:\data", false)
        ));
        assert_eq!(
            key(r"\\?\C:\Data\", true),
            key(r"c:\data", true),
            "去掉 \\?\\ 前缀与结尾的分隔符"
        );
        assert_eq!(key(r"\\?\UNC\srv\share", true), key(r"\\srv\share", true));
    } else {
        assert!(key_is_inside(
            &key("/data/sub", false),
            &key("/data", false)
        ));
        assert!(!key_is_inside(&key("/data2", false), &key("/data", false)));
        assert!(!key_is_inside(&key("/Data", false), &key("/data", false)));
        assert!(key_is_inside(&key("/Data/x", true), &key("/data", true)));
        assert!(key_is_inside(&key("/anything", false), &key("/", false)));
    }
}

// ---------- 根的解析 ----------

// REQ: ING-001
#[test]
fn ing_001_duplicate_roots_keep_the_first_and_a_missing_root_is_unavailable_not_fatal() {
    let tree = Tree::new();
    tree.write("d/a.txt", b"a");
    let d = tree.plain().join("d");
    let dotted = tree.plain().join("d").join(".");
    let missing = tree.plain().join("missing");
    let plan = plan_for(&params(&[d.as_path(), dotted.as_path(), missing.as_path()]));
    assert_eq!(plan.given.len(), 3, "给定的全部根都记着");
    assert_eq!(plan.roots.len(), 2, "标识相同的根只保留第一个");
    assert_eq!(plan.roots[0].index, 0);
    assert!(matches!(plan.roots[0].outcome, RootOutcome::Ready { .. }));
    assert_eq!(plan.roots[1].index, 2);
    assert!(matches!(
        plan.roots[1].outcome,
        RootOutcome::Unavailable { reason } if reason == codes::reason::NOT_FOUND
    ));
    assert_eq!(plan.root_texts().len(), 3);
}

// REQ: ING-001
#[test]
fn ing_001_all_roots_missing_is_not_found_and_builds_no_plan() {
    let tree = Tree::new();
    let missing = tree.plain().join("missing");
    let other = tree.plain().join("missing-too");
    let spec = parse(&params(&[missing.as_path(), other.as_path()])).expect("解析");
    match spec.resolve(ProtectedSet::empty()) {
        Err(IngestError::NotFound { .. }) => {}
        Err(other) => panic!("期望 NOT_FOUND，得到 {other}"),
        Ok(_) => panic!("期望 NOT_FOUND"),
    }
}

// REQ: ING-002
#[test]
fn ing_002_a_root_inside_another_directory_root_is_linked_so_the_outer_walk_skips_it() {
    let tree = Tree::new();
    tree.write("outer/a.txt", b"a");
    tree.write("outer/inner/b.txt", b"b");
    tree.write("outer/inner/deep/c.txt", b"c");
    let outer = tree.plain().join("outer");
    let inner = tree.plain().join("outer").join("inner");
    let file = tree
        .plain()
        .join("outer")
        .join("inner")
        .join("deep")
        .join("c.txt");
    let plan = plan_for(&params(&[outer.as_path(), inner.as_path(), file.as_path()]));
    let inner_of = |index: usize| match &plan.roots[index].outcome {
        RootOutcome::Ready { inner, .. } => inner.len(),
        RootOutcome::Unavailable { .. } => panic!("不可用"),
    };
    assert_eq!(inner_of(0), 2, "外层记着落在它里面的另外两个根");
    assert_eq!(inner_of(1), 1, "中间层记着最里面的文件根");
    assert_eq!(inner_of(2), 0);
}

// REQ: ING-002
#[test]
fn ing_002_a_link_root_is_resolved_once_and_the_given_form_is_kept_for_provenance() {
    let tree = Tree::new();
    tree.write("real/a.txt", b"a");
    let link = tree.plain().join("link");
    if !make_dir_link(&link, &tree.plain().join("real")) {
        return skip("建不了目录链接");
    }
    let plan = plan_for(&params(&[link.as_path()]));
    let root = &plan.roots[0];
    assert_eq!(root.given, link, "出处保留用户给的形式");
    match &root.outcome {
        RootOutcome::Ready { resolved, .. } => {
            assert_eq!(
                path_key_with(&resolved.path, CASE_INSENSITIVE_FS),
                path_key_with(&tree.root().join("real"), CASE_INSENSITIVE_FS),
                "遍历在解析后的规范路径上进行"
            );
        }
        RootOutcome::Unavailable { .. } => panic!("链接根应当可用"),
    }
}

// ---------- 自身数据保护 ----------

fn denied(result: Result<impl Sized, IngestError>) -> bool {
    matches!(
        result,
        Err(IngestError::Denied { error_class }) if error_class == codes::reason::OWN_DATA
    )
}

// REQ: ING-002
#[test]
fn ing_002_roots_inside_the_data_or_key_directories_are_denied_and_ancestors_continue() {
    let project = TestProject::new();
    let env = &project.env;
    let protected = || ProtectedSet::discover(&env.data_dir(), &env.key_dir());
    let spec = |path: &Path| parse(&params(&[path])).expect("解析");

    // 根在数据目录、密钥目录之内（含它们本身）：拒绝。
    assert!(denied(spec(&env.data_dir()).resolve(protected())));
    assert!(denied(
        spec(&env.data_dir().join("projects")).resolve(protected())
    ));
    assert!(denied(spec(&env.key_dir()).resolve(protected())));
    assert!(denied(spec(&env.master_key_path()).resolve(protected())));
    assert!(denied(
        spec(&env.data_dir().join("client.json")).resolve(protected())
    ));
    // 项目密钥文件与项目库文件。
    let project_dir = env.data_dir().join("projects").join(&project.project_id);
    assert!(denied(
        spec(&project_dir.join("project.key")).resolve(protected())
    ));
    assert!(denied(
        spec(&project_dir.join("project.db")).resolve(protected())
    ));

    // 根是它们的祖先：继续（遍历时跳过受保护的目录）。
    let plan = spec(&env.root())
        .resolve(protected())
        .expect("祖先根可以继续");
    assert_eq!(plan.roots.len(), 1);
    assert!(!plan.protected.is_empty());

    // 与受保护数据无关的目录不受影响。
    let other = Tree::new();
    other.write("a.txt", b"a");
    assert!(spec(other.plain()).resolve(protected()).is_ok());
}

// REQ: ING-002
#[test]
fn ing_002_protection_can_be_built_from_the_project_directory_and_the_key_directory() {
    let project = TestProject::new();
    let env = &project.env;
    let protected = ProtectedSet::for_project(&project.session.dir, &env.key_dir());
    // 数据目录取项目目录的上两级：数据目录与密钥目录里的东西都受保护。
    assert!(denied(
        parse(&params(&[env.data_dir().as_path()]))
            .expect("解析")
            .resolve(protected)
    ));
    let protected = ProtectedSet::for_project(&project.session.dir, &env.key_dir());
    assert!(denied(
        parse(&params(&[env.master_key_path().as_path()]))
            .expect("解析")
            .resolve(protected)
    ));
}

// REQ: ING-002
#[test]
fn ing_002_a_hard_link_copy_of_a_key_file_is_denied_by_file_identity() {
    let project = TestProject::new();
    let env = &project.env;
    let other = Tree::new();
    let copy = other.join("not-a-secret.txt");
    if std::fs::hard_link(env.master_key_path(), &copy).is_err() {
        return skip("建不了硬链接（文件系统不支持）");
    }
    let protected = ProtectedSet::discover(&env.data_dir(), &env.key_dir());
    let spec = parse(&params(&[other.plain().join("not-a-secret.txt").as_path()])).expect("解析");
    assert!(
        denied(spec.resolve(protected)),
        "硬链接形式的副本按文件标识命中"
    );
}

// REQ: ING-002
#[test]
fn ing_002_a_link_root_pointing_into_the_data_directory_is_denied_after_resolution() {
    let project = TestProject::new();
    let env = &project.env;
    let other = Tree::new();
    let link = other.plain().join("into-data");
    if !make_dir_link(&link, &env.data_dir()) {
        return skip("建不了目录链接");
    }
    let protected = ProtectedSet::discover(&env.data_dir(), &env.key_dir());
    let spec = parse(&params(&[link.as_path()])).expect("解析");
    assert!(
        denied(spec.resolve(protected)),
        "链接根解析一次，按解析后的路径判断"
    );
}

// REQ: ING-002
#[test]
fn ing_002_protected_file_names_match_the_product_constants() {
    use crate::infra::crypto::keystore::{CLIENT_RECORD_FILE, PROJECT_KEY_FILE};
    use crate::modules::ingest::request as req;
    use crate::modules::project::{PROJECT_DB_FILE, PROJECTS_DIR};
    use crate::paths::MASTER_KEY_FILE;
    use crate::runtime::GLOBAL_DB_FILE;
    assert_eq!(req::MASTER_KEY_FILE, MASTER_KEY_FILE);
    assert_eq!(req::CLIENT_RECORD_FILE, CLIENT_RECORD_FILE);
    assert_eq!(req::PROJECTS_DIR, PROJECTS_DIR);
    assert!(req::PROJECT_FILES.contains(&PROJECT_KEY_FILE));
    assert!(req::PROJECT_FILES.contains(&PROJECT_DB_FILE));
    assert!(req::GLOBAL_DB_FILES.contains(&GLOBAL_DB_FILE));
    for wal in [
        format!("{PROJECT_DB_FILE}-wal"),
        format!("{PROJECT_DB_FILE}-shm"),
    ] {
        assert!(req::PROJECT_FILES.contains(&wal.as_str()), "{wal}");
    }
}

// ---------- 规范化请求与 request_key ----------

// REQ: ING-005
#[test]
fn ing_005_request_key_ignores_threads_report_size_and_fresh_but_not_filters_or_roots() {
    let project = TestProject::new();
    let ids = ids_of(&project.session);
    let tree = Tree::new();
    tree.mkdir("a");
    tree.mkdir("b");
    let a = tree.plain().join("a");
    let b = tree.plain().join("b");
    let key_of = |request: &ImportParams, config: &ImportConfig| {
        ImportSpec::parse(request, config)
            .expect("解析")
            .resolve(ProtectedSet::empty())
            .expect("解析根")
            .request_key(&ids)
            .expect("键")
    };
    let base = params(&[a.as_path()]);
    let config = ImportConfig::default();
    let key = key_of(&base, &config);
    assert_eq!(key.len(), 32);
    assert!(key.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(key, key_of(&base, &config), "同一请求同一个键");

    // 不进键：io_threads、max_items、fresh。
    let mut same = base.clone();
    same.max_items = Some(5);
    same.fresh = true;
    let threaded = ImportConfig {
        io_threads: Some(7),
        ..ImportConfig::default()
    };
    assert_eq!(key, key_of(&same, &threaded));
    // `project` 是命令级的项目覆盖，不属于导入请求本身。
    same.project = Some("other".to_string());
    assert_eq!(key, key_of(&same, &config));

    // 进键：根、顺序、过滤、来源、策略、递归、深度、隐藏、跨挂载、大小、文件数、扩展名名单。
    let mut keys = vec![key.clone()];
    let mut vary = |edit: &dyn Fn(&mut ImportParams), cfg: &ImportConfig| {
        let mut request = base.clone();
        edit(&mut request);
        let changed = key_of(&request, cfg);
        assert!(!keys.contains(&changed), "改动后的键应当与之前的都不同");
        keys.push(changed);
    };
    vary(
        &|r| r.paths = vec![b.to_string_lossy().into_owned()],
        &config,
    );
    vary(
        &|r| {
            r.paths = vec![
                a.to_string_lossy().into_owned(),
                b.to_string_lossy().into_owned(),
            ];
        },
        &config,
    );
    vary(
        &|r| {
            r.paths = vec![
                b.to_string_lossy().into_owned(),
                a.to_string_lossy().into_owned(),
            ];
        },
        &config,
    );
    vary(&|r| r.recursive = true, &config);
    vary(&|r| r.include = strings(&["*.txt"]), &config);
    vary(&|r| r.exclude = strings(&["*.tmp"]), &config);
    vary(&|r| r.source = Some("甲方".to_string()), &config);
    vary(&|r| r.max_size = Some("1M".to_string()), &config);
    vary(&|r| r.max_files = Some(10), &config);
    vary(&|r| r.skip_hidden = true, &config);
    vary(&|r| r.cross_mounts = true, &config);
    vary(&|r| r.on_duplicate = Some(DuplicatePolicy::Remind), &config);
    vary(
        &|r| r.source_for = vec![format!("{}=x", a.to_string_lossy())],
        &config,
    );
    vary(
        &|_| {},
        &ImportConfig {
            allow_extensions: strings(&["docx"]),
            ..ImportConfig::default()
        },
    );
    vary(
        &|_| {},
        &ImportConfig {
            deny_extensions: strings(&["exe"]),
            ..ImportConfig::default()
        },
    );
    // 项目 ID 密钥不同则键不同。
    let other = TestProject::new();
    let other_ids = ids_of(&other.session);
    let plan = plan_for(&base);
    assert_ne!(
        plan.request_key(&ids).expect("键"),
        plan.request_key(&other_ids).expect("键")
    );
}

// REQ: ING-005
#[test]
fn ing_005_canonical_request_is_stable_json_in_declared_order_with_normalized_lists() {
    let tree = Tree::new();
    let a = tree.plain().join("a");
    let mut request = params(&[a.as_path()]);
    request.include = strings(&["z.txt", "a.txt", "a.txt"]);
    request.depth = Some(3);
    let config = ImportConfig {
        deny_extensions: strings(&[".EXE", "bat"]),
        ..ImportConfig::default()
    };
    let spec = ImportSpec::parse(&request, &config).expect("解析");
    let json: serde_json::Value = serde_json::from_str(spec.canonical_json()).expect("合法 JSON");
    assert_eq!(json["v"], 1);
    assert_eq!(
        json["include"],
        serde_json::json!(["a.txt", "z.txt"]),
        "排序去重"
    );
    assert_eq!(
        json["deny_extensions"],
        serde_json::json!(["bat", "exe"]),
        "小写、去点、排序"
    );
    assert_eq!(json["recursive"], true, "深度隐含递归");
    assert_eq!(json["depth"], 3);
    assert_eq!(json["max_files"], 5_000_000);
    assert_eq!(json["on_duplicate"], "append");
    assert!(json["roots"][0].as_str().expect("根").ends_with('a'));
    assert!(
        json.get("io_threads").is_none()
            && json.get("max_items").is_none()
            && json.get("fresh").is_none()
    );
    // 字段顺序固定：同一请求逐字节相同。
    let again = ImportSpec::parse(&request, &config).expect("解析");
    assert_eq!(spec.canonical_json(), again.canonical_json());
    assert!(spec.canonical_json().starts_with(r#"{"v":1,"roots":["#));
}

// ---------- prepare 与调试输出 ----------

// REQ: ING-001
#[test]
fn ing_001_prepare_builds_a_plan_from_an_import_request() {
    let tree = Tree::new();
    tree.write("a.txt", b"a");
    let request = ImportRequest::new(recursive(tree.plain()), ImportConfig::default());
    let plan = prepare(&request, ProtectedSet::empty()).expect("计划");
    assert_eq!(plan.roots.len(), 1);
    assert!(plan.filter.recursive);
    assert!(plan.canonical_json().contains(r#""recursive":true"#));
    let usage = ImportRequest::new(params(&[]), ImportConfig::default());
    usage_reason(prepare(&usage, ProtectedSet::empty()));
}

// REQ: LOG-004
#[test]
fn log_004_request_debug_output_and_errors_never_contain_paths_or_sources() {
    let tree = Tree::new();
    tree.write("SECRET-DIR/a.txt", b"a");
    let root = tree.plain().join("SECRET-DIR");
    let mut request = params(&[root.as_path()]);
    request.source = Some("SECRET-SOURCE".to_string());
    let spec = parse(&request).expect("解析");
    let shown = format!("{spec:?}");
    assert!(!shown.contains("SECRET"), "{shown}");
    let plan = spec.resolve(ProtectedSet::empty()).expect("解析根");
    for text in [
        format!("{plan:?}"),
        format!("{:?}", plan.roots[0]),
        format!("{:?}", plan.protected),
    ] {
        assert!(!text.contains("SECRET"), "{text}");
    }
    // 错误：不可用的根与 NotFound 都不含路径。
    let missing = tree.plain().join("SECRET-MISSING");
    let error = parse(&params(&[missing.as_path()]))
        .expect("解析")
        .resolve(ProtectedSet::empty())
        .expect_err("全部不可用");
    assert!(!error.to_string().contains("SECRET"));
    let _ = PathBuf::new();
}

// ---------- MCP 的允许根 ----------

#[test]
fn mcp_003_ing_017_scoped_import_preserves_classification_and_checks_the_root() {
    let tree = Tree::new();
    tree.write("allowed/sample.txt", b"synthetic sample");
    tree.write("outside/sample.txt", b"another synthetic sample");
    let allowed = tree.plain().join("allowed");
    let roots = crate::modules::ingest::allowed_roots(&[allowed.to_str().unwrap().to_owned()])
        .expect("解析允许根");
    let classify_request = |file: &Path| {
        let mut params = params(&[file]);
        params.category = Some("network_assets".into());
        params.tag = strings(&["虚拟标签"]);
        let mut request = ImportRequest::new(params, ImportConfig::default());
        request.allowed_roots = Some(roots.clone());
        request
    };
    let plan = prepare(
        &classify_request(&allowed.join("sample.txt")),
        ProtectedSet::empty(),
    )
    .expect("根内导入保留分类");
    assert!(plan.scoped);
    assert_eq!(plan.category.as_deref(), Some("network_assets"));
    assert_eq!(plan.tags, strings(&["虚拟标签"]));
    assert!(matches!(
        prepare(
            &classify_request(&tree.plain().join("outside/sample.txt")),
            ProtectedSet::empty(),
        ),
        Err(IngestError::Denied {
            error_class: "mcp_root_denied",
        })
    ));
}

/// 允许根之内的路径无论写成 8.3 短名、带不带 `\\?\` 前缀、大小写不同都受理；根本身受理；
/// 名字以根为前缀的兄弟目录（`C:\a` 与 `C:\ab`）与根外的路径一律拒绝。允许根按 MCP 配置的处理取最终路径。
#[cfg(windows)]
#[test]
fn mcp_003_allowed_root_check_uses_final_paths_on_windows() {
    use crate::modules::ingest::request::{ProtectedSet, allowed_roots};

    let tree = Tree::new();
    // 名字足够长，打开 8.3 短名的卷上一定有短名 `MCP003~1`。
    let parent = tree.plain().join("mcp003-long-directory-name");
    let root = parent.join("allowed");
    let sibling = parent.join("allowedX");
    std::fs::create_dir_all(&root).expect("允许根");
    std::fs::create_dir_all(&sibling).expect("兄弟目录");
    std::fs::write(root.join("inside.txt"), b"x").expect("根内文件");
    std::fs::write(sibling.join("outside.txt"), b"x").expect("根外文件");

    let text = |path: &Path| path.to_str().expect("测试路径是 UTF-8").to_owned();
    let allowed = allowed_roots(&[text(&root)]).expect("允许根取最终路径");
    let protected = ProtectedSet::empty();
    let ok = |path: &Path| check_scoped_paths(&[text(path)], &allowed, &protected).is_ok();

    assert!(ok(&root), "根本身");
    assert!(ok(&root.join("inside.txt")));
    assert!(ok(&root.join("not-yet.txt")), "根内还不存在的路径");
    let verbatim = PathBuf::from(format!(r"\\?\{}", text(&root.join("inside.txt"))));
    assert!(ok(&verbatim), "带 \\\\?\\ 前缀");
    let upper = PathBuf::from(text(&root.join("inside.txt")).to_uppercase());
    assert!(ok(&upper), "大小写不同");
    assert!(!ok(&sibling), "C:\\a 不包含 C:\\ab");
    assert!(!ok(&sibling.join("outside.txt")));
    assert!(!ok(&sibling.join("missing.txt")));
    assert!(!ok(&parent));

    let short = tree.plain().join("MCP003~1");
    if short.is_dir() {
        assert!(ok(&short.join("allowed").join("inside.txt")), "8.3 短名");
        assert!(
            ok(&short.join("allowed").join("not-yet.txt")),
            "8.3 短名下还不存在的路径"
        );
        assert!(!ok(&short.join("allowedX").join("outside.txt")));
        // 配置里写短名，取最终路径之后同样生效。
        let by_short = allowed_roots(&[text(&short.join("allowed"))]).expect("短名的允许根");
        assert_eq!(by_short, allowed);
    } else {
        eprintln!("这个卷没有 8.3 短名，跳过短名的部分");
    }

    let key = |dir: &str, path: &str| root_contains(Path::new(dir), Path::new(path));
    assert!(key(r"\\?\C:\a", r"C:\a\b"));
    assert!(key(r"C:\a", r"\\?\C:\a"));
    assert!(!key(r"\\?\C:\a", r"\\?\C:\ab"));
    assert!(key(r"\\?\C:\", r"\\?\C:\x"));
}

// REQ: ING-012（D201：读取方式明写才进规范化请求；省略时与从前逐字节相同，旧的中断批次照样能续）
#[test]
fn ing_012_read_as_enters_the_request_only_when_given() {
    use clairmap_contracts::ingest::ReadAs;
    let tree = Tree::new();
    let canonical = |read_as| {
        let given = ImportParams {
            read_as,
            ..params(&[tree.plain()])
        };
        ImportSpec::parse(&given, &ImportConfig::default())
            .expect("解析")
            .canonical_json()
            .to_string()
    };
    let omitted = canonical(None);
    assert!(
        omitted.ends_with(r#""on_duplicate":"append"}"#),
        "末尾仍是原来的最后一项"
    );
    let base = omitted.strip_suffix('}').expect("对象");
    for read_as in [ReadAs::Auto, ReadAs::Table] {
        assert_eq!(
            canonical(Some(read_as)),
            format!(r#"{base},"read_as":"{}"}}"#, read_as.as_str())
        );
    }
}
