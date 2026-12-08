//! boreal 1.4.0（MIT OR Apache-2.0，纯 Rust、解释执行；裁决 V1 的落点 B）。
//!
//! - **不开任何模块**：编译器由 `CompilerBuilder::default()` 建起，一个模块都不登记，所以 `import "pe"` 这类导入一律是
//!   编译错误（M1 只开 YARA 语言本身，取舍 S5）。依赖也关掉了缺省特性：`hash`、`object`、`memmap`、`process`、
//!   `authenticode` 的代码根本不编进来，不只是运行时拒绝。
//! - **`include` 在编译参数里关掉**（`disable_includes`）：出现即编译错误，引擎不会去读文件。
//! - **不定义外部变量**；只用 `add_rules_str_in_namespace` 与 `scan_mem_with_callback`，不碰引擎里按路径读文件的入口
//!   （`add_rules_file`、`scan_file`、`scan_process`）。
//! - 编译与扫描都不建线程、不读环境变量、不取系统随机数（读过它的源码：非测试代码里没有 `thread::spawn`、`std::env`、
//!   `getrandom`；文件读写只在上面说的那几个入口和被关掉的 `include` 里）。
//! - **不给引擎设超时**：契约的 `task` 没有给分类任务的时间预算，而且 boreal 的超时打断不了正则验证的内层循环（裁决 V1）；
//!   时间保证由核心的墙钟强杀兜住，超时的任务由核心记 `timeout`。
//! - 错误只按下标、代码与行号回报。boreal 把解析错误与编译错误都包成私有类型、只公开诊断（`to_diagnostic`），这里按诊断
//!   文字的前缀分类（boreal 的版本用 `=` 锁定；文字变了，测试会失败），文字本身不出这个文件：不进帧、不进日志。

use std::collections::HashMap;

use boreal::compiler::{AddRuleError, CompilerBuilder, CompilerParams};
use boreal::scanner::{ScanCallbackResult, ScanError, ScanEvent, ScanParams, Scanner};
use clairmap_contracts::worker::{YaraCompileError, YaraErrorCode, YaraSource};

use super::{ScanFailure, YaraEngine, line_of};

/// 每个字符串至多记多少个匹配（`ScanParams::string_max_nb_matches`）。boreal 缺省只记 1,000 个，YARA 4.5 是 1,000,000
/// （`YR_MAX_STRING_MATCHES`）：不调的话 `#a > 1000`、`@a[1001]` 这类条件在 boreal 下永远不成立，同一份规则与 YARA
/// 的结论不一致。调到与 YARA 相同；匹配记录多占的内存由沙箱的内存上限兜住（超了按 `memory_limit` 失败）。
const STRING_MAX_NB_MATCHES: u32 = 1_000_000;

/// 命名空间的名字：`s<源码下标>`。每条源码独占一个命名空间，所以不同源码里的规则同名也不冲突，
/// 跨源码的规则引用（`condition: other_rule`）是未定义的标识符。
fn namespace_name(index: u32) -> String {
    format!("s{index}")
}

pub(crate) struct Boreal {
    scanner: Scanner,
    /// 命名空间名 → 源码下标（只含编译成功的源码）。
    namespaces: HashMap<String, u32>,
    sources: usize,
}

impl YaraEngine for Boreal {
    fn compile(sources: &[YaraSource]) -> Result<Self, Vec<YaraCompileError>> {
        let mut compiler = CompilerBuilder::default().build();
        compiler.set_params(CompilerParams::default().disable_includes(true));
        let mut namespaces = HashMap::with_capacity(sources.len());
        let mut errors = Vec::new();
        for source in sources {
            let namespace = namespace_name(source.index);
            match compiler.add_rules_str_in_namespace(&source.source, &namespace) {
                // 编译告警（未知的转义、正则里的非 ASCII 字符）不是错误，不回报。
                Ok(_) => {
                    namespaces.insert(namespace, source.index);
                }
                Err(error) => errors.push(error_of(&error, source)),
            }
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        let mut scanner = compiler.finalize();
        scanner.set_scan_params(ScanParams::default().string_max_nb_matches(STRING_MAX_NB_MATCHES));
        Ok(Self {
            scanner,
            namespaces,
            sources: sources.len(),
        })
    }

    fn scan(&self, data: &[u8], hits: &mut Vec<u32>) -> Result<(), ScanFailure> {
        let mut matched = vec![false; self.sources];
        let scanned = self.scanner.scan_mem_with_callback(data, |event| {
            // 只报命中的规则；私有规则由引擎自己压下，不会到这里（私有规则只用来被别的规则引用，不算命中）。
            if let ScanEvent::RuleMatch(rule) = event
                && let Some(&index) = self.namespaces.get(rule.namespace)
                && let Some(slot) = matched.get_mut(index as usize)
            {
                *slot = true;
            }
            ScanCallbackResult::Continue
        });
        scanned.map_err(|error| match error {
            ScanError::Timeout => ScanFailure::Timeout,
            _ => ScanFailure::Failed,
        })?;
        hits.extend(
            matched
                .iter()
                .enumerate()
                .filter(|(_, hit)| **hit)
                .map(|(index, _)| index as u32),
        );
        Ok(())
    }
}

/// 引擎的一条编译错误 → 契约的错误记录：下标、错误代码、行号，没有文字。
fn error_of(error: &AddRuleError, source: &YaraSource) -> YaraCompileError {
    let diagnostic = error.to_diagnostic();
    YaraCompileError {
        index: source.index,
        code: classify(&diagnostic.message),
        // 诊断的第一个标签是主标签，它的起点是出错的位置。
        line: diagnostic
            .labels
            .first()
            .and_then(|label| line_of(&source.source, label.range.start)),
    }
}

/// 诊断文字 → 错误代码。前缀表取自 boreal 1.4.0 与 boreal-parser 1.2.0 的全部诊断文字；不在表里的是 `Other`。
fn classify(message: &str) -> YaraErrorCode {
    /// 会读文件或不支持的语言特性。
    const UNSUPPORTED: &[&str] = &["includes are not allowed", "cannot include `"];
    /// `import` 了任何模块。
    const MODULE: &[&str] = &["unknown import "];
    /// 引用了未定义的标识符、变量或字段。
    const IDENTIFIER: &[&str] = &[
        "unknown identifier \"",
        "unknown variable $",
        "unknown field \"",
    ];
    /// 超过引擎的限制（条件深度、每条规则的字符串数、字节池、正则编译后的大小等）。
    const TOO_COMPLEX: &[&str] = &[
        "condition is too complex",
        "too many imbricated expressions",
        "too many imbricated groups in the regex",
        "too many imbricated groups in the hex string",
        "the rule contains more than ",
        "too much data added, bytes pool is full",
        "regex failed to build: ",
    ];
    /// 解析阶段的错误（boreal-parser）：语法、字符串与修饰符的写法。
    const SYNTAX: &[&str] = &[
        "syntax error",
        "base64 modifier alphabet must contain exactly 64 characters",
        "alphabets used for base64 and base64wide must be identical",
        "negating an unknown byte is not allowed",
        "invalid regex class range, start must be <= to end",
        "regex should only contain ascii bytes",
        "invalid regex range, start must be <= to end",
        "a list of tokens cannot start or end with a jump",
        "jump cannot have a length of 0",
        "invalid range for the jump",
        "jumps over ",
        "unbounded jumps not allowed inside alternations",
        "string modifier ",
        "string modifiers ",
        "multiplication ",
        "error converting to integer",
        "error converting hexadecimal notation to integer",
        "error converting octal notation to integer",
        "xor range value ",
        "xor range invalid",
    ];

    fn any(message: &str, prefixes: &[&str]) -> bool {
        prefixes.iter().any(|prefix| message.starts_with(prefix))
    }
    if any(message, UNSUPPORTED) {
        YaraErrorCode::Unsupported
    } else if any(message, MODULE) {
        YaraErrorCode::ModuleNotAllowed
    } else if any(message, IDENTIFIER) {
        YaraErrorCode::UnknownIdentifier
    } else if any(message, TOO_COMPLEX) {
        YaraErrorCode::TooComplex
    } else if any(message, SYNTAX) {
        YaraErrorCode::Syntax
    } else {
        YaraErrorCode::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(index: u32, text: &str) -> YaraSource {
        YaraSource {
            index,
            source: text.to_string(),
        }
    }

    fn compile_error(text: &str) -> YaraCompileError {
        let Err(errors) = Boreal::compile(&[source(0, text)]) else {
            panic!("应编译失败：{text:?}");
        };
        assert_eq!(errors.len(), 1, "{errors:?}");
        errors[0].clone()
    }

    #[test]
    fn ext_003_yara_import_module_is_compile_error() {
        for module in [
            "pe", "hash", "elf", "math", "time", "string", "console", "cuckoo",
        ] {
            let error = compile_error(&format!(
                "import \"{module}\"\nrule a {{ condition: true }}"
            ));
            assert_eq!(error.code, YaraErrorCode::ModuleNotAllowed, "{module}");
            assert_eq!(error.index, 0);
            assert_eq!(error.line, Some(1), "{module}");
        }
    }

    #[test]
    fn ext_003_yara_include_is_compile_error() {
        for text in [
            "include \"other.yar\"\nrule a { condition: true }",
            "include \"/etc/passwd\"\nrule a { condition: true }",
        ] {
            let error = compile_error(text);
            assert_eq!(error.code, YaraErrorCode::Unsupported, "{text}");
            assert_eq!(error.line, Some(1));
        }
    }

    #[test]
    fn ext_003_yara_compile_error_has_line_and_no_text() {
        let too_many_strings = format!(
            "rule a {{\n  strings:\n{}\n  condition: any of them\n}}\n",
            (0..10_001)
                .map(|n| format!("    $a{n} = \"s{n}\""))
                .collect::<Vec<_>>()
                .join("\n")
        );
        let cases: [(&str, YaraErrorCode, u32); 9] = [
            // 条件是空的：解析器在第三行的 `}` 处（它期待表达式的地方）报语法错误
            ("rule a {\n  condition: \n}\n", YaraErrorCode::Syntax, 3),
            // 少了右括号：第三行的 `}`
            (
                "rule a {\n  condition: (true\n}\n",
                YaraErrorCode::Syntax,
                3,
            ),
            // 未定义的标识符
            (
                "rule a {\n  condition: not_a_rule\n}\n",
                YaraErrorCode::UnknownIdentifier,
                2,
            ),
            // 条件太深
            (
                &format!(
                    "rule a {{\n  condition: {}\n}}\n",
                    "not ".repeat(60).to_string() + "true"
                ),
                YaraErrorCode::TooComplex,
                2,
            ),
            // 每条规则的字符串数超过上限：错误位置在最后一条字符串上（第 10003 行）
            (&too_many_strings, YaraErrorCode::TooComplex, 10_003),
            // 同一命名空间里重名（`Other`）
            (
                "rule a { condition: true }\nrule a { condition: false }\n",
                YaraErrorCode::Other,
                2,
            ),
            // 字符串的写法错误（解析阶段）
            (
                "rule a {\n  strings:\n    $a = \"x\" xor(0x100)\n  condition: $a\n}\n",
                YaraErrorCode::Syntax,
                3,
            ),
            // 用了未定义的字符串变量
            (
                "rule a {\n  condition: $missing\n}\n",
                YaraErrorCode::UnknownIdentifier,
                2,
            ),
            // 嵌套的括号太深（解析阶段的上限）
            (
                &format!(
                    "rule a {{\n  condition: {}true{}\n}}\n",
                    "(".repeat(300),
                    ")".repeat(300)
                ),
                YaraErrorCode::TooComplex,
                2,
            ),
        ];
        for (text, code, line) in cases {
            let error = compile_error(text);
            assert_eq!(error.code, code, "{error:?} for {text:?}");
            assert_eq!(error.line, Some(line), "{error:?} for {text:?}");
            assert_eq!(error.index, 0);
        }
        // 错误记录里没有文字：序列化后只有下标、代码与行号三个键
        let json = serde_json::to_value(compile_error("rule a { condition: nope }")).expect("JSON");
        assert_eq!(
            json,
            serde_json::json!({ "index": 0, "code": "unknown_identifier", "line": 1 })
        );
    }

    #[test]
    fn ext_003_yara_hits_map_to_source_index() {
        let sources = [
            // 0：按魔数
            source(0, "rule pdf { strings: $m = \"%PDF-\" condition: $m at 0 }"),
            // 1：按虚构的字符串
            source(
                1,
                "rule token { strings: $t = \"ACME-SECRET-TOKEN-0001\" condition: $t }",
            ),
            // 2：永不命中
            source(
                2,
                "rule never { strings: $n = \"zz-never-present-qq\" condition: $n }",
            ),
            // 3：同一源码里两条规则，一条不中、一条中
            source(
                3,
                "rule first { condition: uint32(0) == 0xdeadbeef }\nrule second { condition: filesize > 10 }",
            ),
            // 4：只有私有规则，命中也不算
            source(4, "private rule helper { condition: true }"),
            // 5：私有规则被别的规则引用，命中的是公开的那条
            source(
                5,
                "private rule base { condition: uint32(0) != 0xdeadbeef }\nrule uses_base { condition: base and filesize > 3 }",
            ),
        ];
        let engine = Boreal::compile(&sources).expect("编译");
        let mut hits = Vec::new();
        engine.scan(b"%PDF-1.4 stuff", &mut hits).expect("扫描");
        assert_eq!(hits, [0, 3, 5]);
        let mut hits = Vec::new();
        engine
            .scan(b"xx ACME-SECRET-TOKEN-0001 yy", &mut hits)
            .expect("扫描");
        assert_eq!(hits, [1, 3, 5]);
        // 不命中任何规则的小输入
        let mut hits = Vec::new();
        engine.scan(b"abc", &mut hits).expect("扫描");
        assert!(hits.is_empty());
        // 空输入
        let mut hits = Vec::new();
        engine.scan(b"", &mut hits).expect("扫描");
        assert!(hits.is_empty());
        // 同一条源码里多条规则命中，下标只出现一次
        let both = [source(
            0,
            "rule a { condition: true }\nrule b { condition: true }",
        )];
        let engine = Boreal::compile(&both).expect("编译");
        let mut hits = Vec::new();
        engine.scan(b"anything", &mut hits).expect("扫描");
        assert_eq!(hits, [0]);
    }

    #[test]
    fn ext_003_yara_string_match_count_like_yara() {
        // 每个字符串的匹配上限与 YARA 一致（1,000,000），不是 boreal 缺省的 1,000
        let engine = Boreal::compile(&[source(0, "rule a { condition: true }")]).expect("编译");
        assert_eq!(
            engine.scanner.scan_params().get_string_max_nb_matches(),
            1_000_000
        );
        assert_eq!(
            ScanParams::default().get_string_max_nb_matches(),
            1_000,
            "boreal 的缺省值变了，核对注释"
        );
        // 1,500 个匹配：缺省上限下 `#a` 停在 1,000，这里能数全
        let sources = [
            source(0, "rule many { strings: $a = \"x\" condition: #a == 1500 }"),
            source(1, "rule more { strings: $a = \"x\" condition: #a > 1500 }"),
            source(
                2,
                "rule at { strings: $a = \"x\" condition: @a[1500] == 1499 }",
            ),
            source(
                3,
                "rule capped { strings: $a = \"x\" condition: #a == 1000 }",
            ),
        ];
        let engine = Boreal::compile(&sources).expect("编译");
        let mut hits = Vec::new();
        engine.scan(&[b'x'; 1500], &mut hits).expect("扫描");
        assert_eq!(hits, [0, 2]);
    }

    #[test]
    fn ext_003_yara_compile_reports_every_broken_source() {
        // 一条出错不影响其余源码；错误按下标给出，行号各自算
        let sources = [
            source(0, "rule ok { condition: true }"),
            source(1, "import \"pe\"\nrule a { condition: true }"),
            source(2, "include \"x.yar\"\nrule b { condition: true }"),
            source(3, "rule c {\n  condition: )\n}\n"),
        ];
        let Err(errors) = Boreal::compile(&sources) else {
            panic!("应编译失败");
        };
        assert_eq!(
            errors,
            vec![
                YaraCompileError {
                    index: 1,
                    code: YaraErrorCode::ModuleNotAllowed,
                    line: Some(1),
                },
                YaraCompileError {
                    index: 2,
                    code: YaraErrorCode::Unsupported,
                    line: Some(1),
                },
                YaraCompileError {
                    index: 3,
                    code: YaraErrorCode::Syntax,
                    line: Some(2),
                },
            ]
        );
        // 没有规则、只有注释或空白的源码能编译，也不命中
        let empty = [
            source(0, ""),
            source(1, "// 只有注释\n"),
            source(2, "   \n\n"),
        ];
        let engine = Boreal::compile(&empty).expect("编译");
        let mut hits = Vec::new();
        engine.scan(b"anything at all", &mut hits).expect("扫描");
        assert!(hits.is_empty());
    }

    // ---------------------------------------------------------------------------------------------
    // 基准（报告用，缺省忽略）：N 条典型规则在一个进程里的编译时间、峰值内存，与 1 MiB / 100 MiB 输入的扫描时间。
    // 用发布构建跑：`cargo test --release -p clairmap-worker --target x86_64-unknown-linux-musl bench_yara -- --ignored --exact <名字> --nocapture`
    // ---------------------------------------------------------------------------------------------

    /// N 条“典型”规则：每条两个文本串、一个正则、一个十六进制串，条件 `any of them`；序号让规则各不相同。
    fn typical_rules(count: usize) -> Vec<YaraSource> {
        (0..count)
            .map(|n| {
                source(
                    n as u32,
                    &format!(
                        "rule sample_{n} {{\n  strings:\n    $a = \"ACME-TOKEN-{n:04}-ALPHA\"\n    $b = \"Internal-Only-{n:04}\" nocase\n    $c = /CMK-[0-9A-F]{{8}}-[0-9A-F]{{4}}/\n    $d = {{ 4d 5a ?? 00 00 }}\n  condition:\n    any of them\n}}\n"
                    ),
                )
            })
            .collect()
    }

    /// 半随机字节（线性同余），没有任何命中：每个模式都要扫完整段输入。
    fn bench_input(size: usize) -> Vec<u8> {
        let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut data = Vec::with_capacity(size);
        for _ in 0..size {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            data.push((state >> 33) as u8);
        }
        data
    }

    /// 本进程的峰值常驻内存（KiB，`VmHWM`）；只在 Linux 上有。
    fn peak_rss_kib() -> Option<u64> {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        status.lines().find_map(|line| {
            line.strip_prefix("VmHWM:")?
                .trim()
                .split(' ')
                .next()?
                .parse()
                .ok()
        })
    }

    fn bench(count: usize) {
        let sources = typical_rules(count);
        let started = std::time::Instant::now();
        let engine = Boreal::compile(&sources).expect("编译");
        let compile = started.elapsed();
        let peak_after_compile = peak_rss_kib();
        eprintln!(
            "rules={count} source_bytes={} compile={compile:?} peak_rss_after_compile={peak_after_compile:?} KiB",
            sources.iter().map(|s| s.source.len()).sum::<usize>()
        );
        for size in [1_usize << 20, 100 << 20] {
            let data = bench_input(size);
            let mut hits = Vec::new();
            let started = std::time::Instant::now();
            engine.scan(&data, &mut hits).expect("扫描");
            let scan = started.elapsed();
            eprintln!(
                "rules={count} input={} MiB scan={scan:?} hits={} peak_rss={:?} KiB",
                size >> 20,
                hits.len(),
                peak_rss_kib()
            );
        }
    }

    #[test]
    #[ignore = "基准，报告用"]
    fn bench_yara_10_rules() {
        bench(10);
    }

    #[test]
    #[ignore = "基准，报告用"]
    fn bench_yara_100_rules() {
        bench(100);
    }

    #[test]
    #[ignore = "基准，报告用"]
    fn bench_yara_1000_rules() {
        bench(1000);
    }

    /// strace 核对用（规范第 4.7.3 节的放行清单）：两行标记之间只做编译与扫描，标记之间出现的系统调用就是引擎
    /// （连同分配器）用到的全部调用。只在 strace 下手工运行。
    #[test]
    #[ignore = "只在 strace 下手工运行"]
    fn strace_yara_compile_and_scan() {
        let sources = typical_rules(100);
        let data = bench_input(1 << 20);
        eprintln!("STRACE-BEGIN");
        let engine = Boreal::compile(&sources).expect("编译");
        let mut hits = Vec::new();
        engine.scan(&data, &mut hits).expect("扫描");
        eprintln!("STRACE-END hits={}", hits.len());
    }

    #[test]
    fn ext_003_yara_external_variables_and_files_are_never_used() {
        // 外部变量没有定义：引用它的规则编译失败（`Other`：boreal 把它报成未定义的符号），
        // 引擎一侧没有任何调用去定义它。
        let error = compile_error("rule a { condition: ext_var }");
        assert_eq!(error.code, YaraErrorCode::UnknownIdentifier);
        assert_eq!(error.line, Some(1));
    }
}
