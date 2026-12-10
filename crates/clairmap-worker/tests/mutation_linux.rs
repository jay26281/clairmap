//! 确定性变异测试（ARC-011、SBX-005 的真实样本；ADR-0035 D58 第 3 点；Linux）。
//!
//! 不用 cargo-fuzz（要 nightly）。固定种子的生成器从 `testdata/corpus` 的真实样本与手写种子出发，对 `text` 种类的全部解析器
//! （`clairmap.text`、`clairmap.config` 的八种格式、`clairmap.table`、`clairmap.strings`）与编码判定做截断、位翻转、片段重复、拼接、
//! 插入超长串 / NUL / 非法序列、深嵌套，每个用例起一个真实的沙箱 worker（三根管道、Landlock + seccomp 全部施加），
//! 扮演核心答复取数，按契约严格解析每一帧。worker 经 `clairmap_platform::sandbox::launch` 启动（与产品的启动路径同一条，
//! 自写 fork/exec）：它不继承测试进程的环境与句柄，**也收拾掉继承来的、没有 CLOEXEC 的 fd**。直接 `std::process::Command`
//! 起 worker 时，测试进程从运行器继承的多余 fd 会被带进 worker，worker 的 fd 自检以退出码 87（`FD_CHECK_FAILED`）结束——
//! GitHub 运行器上就是如此（Linux 测试机上没有这样的 fd，一直是绿的）。每个用例断言：
//!
//! - 不 panic、不崩：退出码 0、标准错误零字节、`done` 之后标准输出才结束；每例有墙钟上限（看门狗强杀算失败）；
//! - 输出合契约：`hello`、`ir-head`、`ir-blocks`、`ir-refs`、`done` 都用 `clairmap-contracts` 的类型反序列化（`deny_unknown_fields`），
//!   帧序与 `first` 连续；`redirect` 时没有 `ir-head`；字符串兜底时编码为空，其余解析器编码非空；
//! - 不超限额：块数 ≤ `max_blocks`、单块文本 ≤ `max_block_text`、累计载荷 ≤ `max_output`、单帧 ≤ `max_frame`、取数在范围内且
//!   ≤ `read_quota`，`done.stats.blocks` 与收到的块数一致；有略去或截断时质量标记必有 `truncated`；SHA-256 正确时状态不是 `failed`；
//! - 同一输入两次运行，标准输出的全部字节与退出码逐字节相同。
//!
//! 限额一半用例取产品值，一半随机收紧（块数、单块文本、输出、配额、引用数、取数块），让截断与略去的路径也被变异到。
//!
//! 轮数：缺省一轮（用例数见 [`CASES_PER_ROUND`]），调试构建下整个文件约一分钟内跑完；环境变量 `CLAIRMAP_MUTATION_ROUNDS`
//! 是倍数（加大后跑长测，结果记在 docs/acceptance/M1.md）。`CLAIRMAP_MUTATION_CASE=<序号>` 只跑那一个用例（复现用）。
//! 失败信息只给用例序号与变异配方，不含输入内容（红线 1）。
#![cfg(target_os = "linux")]

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use clairmap_platform::sandbox::{self, LaunchSpec, WorkerPipes};

use clairmap_contracts::ir::QualityFlag;
use clairmap_contracts::worker::{
    ChildHeader, Done, DoneStatus, FrameHeader, FrameKind, Hello, IrBlocks, IrHead, IrRefs,
    MAX_FRAME_BYTES, MAX_READ_BYTES, OcrSettings, ReadRequest, Task, TaskKind, TaskLimits,
    WORKER_PROTOCOL_VERSION, WorkerKind,
};
use sha2::{Digest, Sha256};

/// 一轮的用例数。每个用例起两次 worker（逐字节对比），在这台 2 核开发机上调试构建下整个测试文件（含敌意样本）
/// 并行跑约 25–50 秒；环境变量 `CLAIRMAP_MUTATION_CASES` 可覆盖。
const CASES_PER_ROUND: usize = 800;
/// 每个用例两次运行合计的墙钟上限；超过即强杀并判失败。
const CASE_DEADLINE: Duration = Duration::from_secs(20);
/// 语料样本取文件开头这么多字节（变异后的输入另行放大）。
const SEED_MAX_BYTES: usize = 16 * 1024;
/// 固定种子。
const SEED: u64 = 0x005E_ED20_2612_03E1;

/// 本切片能解析或要兜底的扩展名（语料里按它挑样本；变异时也随机换成其中之一当 `format_hint`）。
const HINTS: &[&str] = &[
    "txt",
    "log",
    "out",
    "md",
    "json",
    "yaml",
    "yml",
    "toml",
    "xml",
    "plist",
    "ini",
    "cfg",
    "conf",
    "cnf",
    "properties",
    "env",
    "csv",
    "tsv",
    "py",
    "rs",
    "sh",
    "ps1",
    "sql",
    "pdf",
    "docx",
    "png",
    "zip",
    "7z",
    "rar",
    "tar",
    "gz",
    "bz2",
    "xz",
    "xlsx",
    "xls",
    "ods",
    "eml",
    "msg",
    "mht",
    "html",
    "drawio",
    "vsdx",
    "ofd",
    "pem",
    "key",
    "der",
    "jks",
    "p12",
    "reg",
    "kdbx",
    "xsh",
    "db",
];

/// 容器类扩展名（与核心的 `EXTENSION_TABLE` 一致）：变异用例按它决定起 `container` 还是 `text` 种类。
const CONTAINER_EXTENSIONS: &[&str] = &[
    "zip", "7z", "rar", "tar", "gz", "tgz", "bz2", "xz", "jar", "war", "ear", "xlsx", "xlsm",
    "xlsb", "xls", "et", "ods", "eml", "msg", "mht", "mhtml", "vsdx", "ofd", "apk", "xapk", "ipa",
    "hap", "aab", "wxapkg", "docx", "docm", "pptx", "pptm", "odt", "odp", "doc", "ppt", "msi",
];

/// 语料里参与变异的扩展名（本切片的格式、走字符串兜底或改派的几种二进制）。
const CORPUS_EXTENSIONS: &[&str] = &[
    "txt",
    "log",
    "md",
    "json",
    "yaml",
    "yml",
    "toml",
    "xml",
    "plist",
    "ini",
    "cfg",
    "conf",
    "cnf",
    "properties",
    "env",
    "csv",
    "tsv",
    "py",
    "rs",
    "sh",
    "ps1",
    "sql",
    "pdf",
    "docx",
    "png",
    "zip",
    "db",
    "eml",
    "rtf",
    "html",
    // 切片 5：容器类与更多 Rust 解析器（ADR-0036 D69 第 5 点）
    "7z",
    "rar",
    "tar",
    "gz",
    "tgz",
    "bz2",
    "xz",
    "xlsx",
    "xlsm",
    "xls",
    "et",
    "ods",
    "msg",
    "mht",
    "drawio",
    "vsdx",
    "ofd",
    "pem",
    "key",
    "cer",
    "crt",
    "der",
    "jks",
    "p12",
    "pfx",
    "ppk",
    "pub",
    "ora",
    "ovpn",
    "rdp",
    "xsh",
    "reg",
    "kdbx",
    "ipynb",
    "har",
    "tfstate",
    "tnsnames",
];
/// 每种扩展名至多取多少个语料文件（按路径排序后等距取）。
const PER_EXTENSION: usize = 4;

// ---------------------------------------------------------------------------
// 固定种子的生成器
// ---------------------------------------------------------------------------

/// splitmix64：足够散、实现短、结果与平台无关。
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// `[0, n)` 内的整数；`n` 为 0 时返回 0。
    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }

    /// `[lo, hi]` 内的整数（闭区间）。
    fn between(&mut self, lo: usize, hi: usize) -> usize {
        lo + self.below(hi.saturating_sub(lo) + 1)
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }

    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
}

/// 一个语料样本：名字（失败信息里用）、声明的扩展名、字节、起始种类。
struct Seed {
    name: String,
    hint: Option<&'static str>,
    bytes: Vec<u8>,
    container: bool,
}

fn corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("testdata")
        .join("corpus")
}

/// 容器类的种子取完整样本（ZIP 的中央目录在末尾，截断会把结构破坏掉）；文本类照旧只取开头一段。
const CONTAINER_SEED_MAX_BYTES: usize = 256 * 1024;

fn seed_limit(container: bool) -> usize {
    if container {
        CONTAINER_SEED_MAX_BYTES
    } else {
        SEED_MAX_BYTES
    }
}

fn is_container_extension(ext: &str) -> bool {
    CONTAINER_EXTENSIONS
        .iter()
        .any(|candidate| candidate.eq_ignore_ascii_case(ext))
}

/// 收集语料：`testdata/corpus` 里 [`CORPUS_EXTENSIONS`] 的文件按扩展名各取至多 [`PER_EXTENSION`] 个，加手写种子、
/// 入库的 RAR 样本与自建的最小应用包。
fn collect_seeds() -> Vec<Seed> {
    let mut seeds = Vec::new();
    let root = corpus_dir();
    let mut paths = Vec::new();
    walk(&root, &mut paths);
    paths.sort();
    for ext in CORPUS_EXTENSIONS {
        let mine: Vec<&PathBuf> = paths
            .iter()
            .filter(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case(ext))
            })
            .collect();
        if mine.is_empty() {
            continue;
        }
        let take = mine.len().min(PER_EXTENSION);
        let container = is_container_extension(ext);
        for i in 0..take {
            let path = mine[i * mine.len() / take];
            let Ok(bytes) = std::fs::read(path) else {
                continue;
            };
            let name = path
                .strip_prefix(&root)
                .unwrap_or(path)
                .to_string_lossy()
                .into_owned();
            let limit = seed_limit(container);
            seeds.push(Seed {
                name,
                hint: Some(*ext),
                bytes: bytes[..bytes.len().min(limit)].to_vec(),
                container,
            });
        }
    }
    for (name, hint, bytes) in handwritten_seeds() {
        let container = hint.is_some_and(is_container_extension);
        seeds.push(Seed {
            name: name.to_string(),
            hint,
            bytes,
            container,
        });
    }
    // 入库的 RAR 样本（libarchive 的回归集，A2 轨道随 worker 提交）：固实、加密、文件名加密、分卷、畸形等。
    let rar_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("data")
        .join("rar");
    if let Ok(entries) = std::fs::read_dir(&rar_dir) {
        let mut files: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
        files.sort();
        for path in files {
            if path.extension().and_then(|ext| ext.to_str()) != Some("rar") {
                continue;
            }
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            seeds.push(Seed {
                name: format!(
                    "入库 RAR 样本 {}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                ),
                hint: Some("rar"),
                bytes: bytes[..bytes.len().min(CONTAINER_SEED_MAX_BYTES)].to_vec(),
                container: true,
            });
        }
    }
    // 自建的最小应用包（不放真实应用，ADR-0036 D69 第 7 点）：只测路径与畸形输入的拒绝。
    for (name, hint, bytes) in app_package_seeds() {
        seeds.push(Seed {
            name: name.to_string(),
            hint: Some(hint),
            bytes,
            container: true,
        });
    }
    seeds
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk(&path, out);
        } else {
            out.push(path);
        }
    }
}

/// 用 `zip` crate 生成一个最小的 ZIP（只在测试里用）。
fn zip_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write as _;
    let mut writer = ::zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, data) in entries {
        writer
            .start_file(
                *name,
                ::zip::write::SimpleFileOptions::default()
                    .compression_method(::zip::CompressionMethod::Stored),
            )
            .expect("ZIP 条目");
        writer.write_all(data).expect("写 ZIP 数据");
    }
    writer.finish().expect("finish").into_inner()
}

/// 自建的最小应用包（不放真实应用，ADR-0036 D69 第 7 点）：有效的最小 ipa / hap / xapk / wxapkg，
/// 以及清单是无效二进制的 apk / aab（测拒绝路径）。
fn app_package_seeds() -> Vec<(&'static str, &'static str, Vec<u8>)> {
    const INFO_PLIST: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>com.example.clairmap</string>
<key>CFBundleName</key><string>Clairmap</string>
<key>CFBundleShortVersionString</key><string>1.0</string>
<key>CFBundleExecutable</key><string>Clairmap</string>
<key>MinimumOSVersion</key><string>15.0</string>
<key>NSAppTransportSecurity</key><dict><key>NSAllowsArbitraryLoads</key><true/></dict>
</dict></plist>"#;
    const MODULE_JSON: &[u8] = br#"{"app":{"bundleName":"com.example.clairmap","versionName":"1.0","versionCode":1},"module":{"name":"entry","abilities":[{"name":"EntryAbility","exported":true}]}}"#;
    let ipa = zip_bytes(&[("Payload/Clairmap.app/Info.plist", INFO_PLIST)]);
    let hap = zip_bytes(&[("module.json", MODULE_JSON)]);
    let xapk = zip_bytes(&[
        (
            "manifest.json",
            br#"{"package_name":"com.example.clairmap","version_name":"1.0"}"#,
        ),
        (
            "base.apk",
            &zip_bytes(&[("AndroidManifest.xml", b"not-axml")])[..],
        ),
    ]);
    let apk = zip_bytes(&[
        ("AndroidManifest.xml", b"\x03\x00\x08\x00not a real axml"),
        ("classes.dex", b"dex\n035\x00"),
    ]);
    let aab = zip_bytes(&[
        ("base/manifest/AndroidManifest.xml", b"\x0a\x04abcd"),
        ("BundleConfig.pb", b"\x08\x01"),
    ]);
    // 明文 wxapkg：头部 + 索引 + 数据区（与实现的格式一致）。
    let files: [(&str, &[u8]); 2] = [
        ("app.json", br#"{"pages":["pages/index/index"]}"#),
        ("pages/index/index.js", b"Page({data:{}});"),
    ];
    let index_len = 4 + files
        .iter()
        .map(|(name, _)| 4 + name.len() + 8)
        .sum::<usize>();
    let data_start = 14 + index_len;
    let body_len: usize = files.iter().map(|(_, data)| data.len()).sum();
    let mut wxapkg = Vec::new();
    wxapkg.push(0xBE);
    wxapkg.extend_from_slice(&0_u32.to_be_bytes());
    wxapkg.extend_from_slice(&(index_len as u32).to_be_bytes());
    wxapkg.extend_from_slice(&(body_len as u32).to_be_bytes());
    wxapkg.push(0xED);
    wxapkg.extend_from_slice(&(files.len() as u32).to_be_bytes());
    let mut offset = data_start as u32;
    for (name, data) in &files {
        wxapkg.extend_from_slice(&(name.len() as u32).to_be_bytes());
        wxapkg.extend_from_slice(name.as_bytes());
        wxapkg.extend_from_slice(&offset.to_be_bytes());
        wxapkg.extend_from_slice(&(data.len() as u32).to_be_bytes());
        offset += data.len() as u32;
    }
    for (_, data) in &files {
        wxapkg.extend_from_slice(data);
    }
    vec![
        ("自建最小 ipa", "ipa", ipa),
        ("自建最小 hap", "hap", hap),
        ("自建最小 xapk", "xapk", xapk),
        ("自建最小 apk（清单是无效 AXML）", "apk", apk),
        ("自建最小 aab（清单是无效 protobuf）", "aab", aab),
        ("自建最小 wxapkg", "wxapkg", wxapkg),
    ]
}

/// 手写种子：每种格式一份小的合法样本，外加编码样本与几种二进制的开头。
fn handwritten_seeds() -> Vec<(&'static str, Option<&'static str>, Vec<u8>)> {
    let utf16 = |text: &str, big_endian: bool| -> Vec<u8> {
        text.encode_utf16()
            .flat_map(|u| {
                if big_endian {
                    u.to_be_bytes()
                } else {
                    u.to_le_bytes()
                }
            })
            .collect()
    };
    vec![
        ("空文件", Some("txt"), Vec::new()),
        ("单字节", Some("txt"), b"a".to_vec()),
        ("只有 BOM", Some("txt"), b"\xEF\xBB\xBF".to_vec()),
        ("只有换行", Some("log"), b"\n\n\n".to_vec()),
        ("纯文本", Some("txt"), "第一段。\n\n第二段：口令 = Lc#Core2026\n\t缩进行\n".as_bytes().to_vec()),
        ("日志", Some("log"), "2026-12-02 10:00:00 INFO  users: root 10.0.0.1 login ok\n2026-12-02 10:00:01 WARN  disk 90%\n".as_bytes().to_vec()),
        ("笔记", Some("md"), "# 标题\n\n- 项一\n- 项二 `code`\n\n```sh\necho hi\n```\n".as_bytes().to_vec()),
        ("源码", Some("py"), "def f(x):\n    return x + 1  # 注释\n\nprint(f(2))\n".as_bytes().to_vec()),
        ("json", Some("json"), b"{\"a\": 1, \"b\": [true, null, \"\\u4e2d\"], \"c\": {\"d\": \"e\"}}\n".to_vec()),
        ("json 数组", Some("json"), b"[1, 2, {\"k\": \"v\"}, []]\n".to_vec()),
        ("yaml", Some("yaml"), "a: 1\nb:\n  - x\n  - y: z\nc: |\n  块\n# 注释\n".as_bytes().to_vec()),
        ("toml", Some("toml"), "[server]\nport = 8080\nname = \"x\" # c\narr = [1, 2]\n".as_bytes().to_vec()),
        ("xml", Some("xml"), b"<?xml version=\"1.0\"?><a b=\"c\"><d>&amp;e</d><!-- x --></a>\n".to_vec()),
        ("plist", Some("plist"), b"<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>a</key><string>1</string><key>b</key><array><integer>2</integer></array></dict></plist>".to_vec()),
        ("ini", Some("ini"), b"[db]\nport = 5432\n; c\nname = a=b\n[empty]\n".to_vec()),
        ("properties", Some("properties"), b"a.b = 1\n! c\nc:d = value \\\n  continued\n".to_vec()),
        ("env", Some("env"), b"# c\nA=1\nexport B=\"x y\"\nEMPTY=\n".to_vec()),
        ("csv", Some("csv"), "a,b,c\n1,\"x,y\",3\n4,5\n\"a\nb\",6\n".as_bytes().to_vec()),
        ("tsv", Some("tsv"), "a\tb\tc\n1\t2\t3\n".as_bytes().to_vec()),
        ("宽 csv", Some("csv"), format!("{}\n", (1..=5000).map(|i| i.to_string()).collect::<Vec<_>>().join(",")).into_bytes()),
        ("UTF-16LE 带 BOM", Some("txt"), [&b"\xFF\xFE"[..], &utf16("安全服务\npassword = 123456\n", false)].concat()),
        ("UTF-16BE 带 BOM", Some("log"), [&b"\xFE\xFF"[..], &utf16("line one\nline two\n", true)].concat()),
        ("UTF-16LE 无 BOM", Some("json"), utf16("{\"a\": \"b\"}\n", false)),
        ("GBK", Some("ini"), b"[db]\nname = \xB0\xB2\xC8\xAB\xB7\xFE\xCE\xF1\r\n".to_vec()),
        ("GB18030 四字节", Some("txt"), b"\x81\x39\xEE\x39\x95\x32\x82\x36\nabc\n".to_vec()),
        ("NUL 洪水", Some("txt"), vec![0u8; 4096]),
        ("PDF 头", Some("pdf"), b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n1 0 obj\n<< /Type /Catalog >>\nendobj\n".to_vec()),
        ("PNG", Some("png"), b"\x89PNG\r\n\x1A\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x06\x00\x00\x00\x1F\x15\xC4\x89".to_vec()),
        ("ZIP", Some("zip"), b"PK\x03\x04\x14\x00\x00\x00\x08\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00a.txt\x00\x00".to_vec()),
        ("SQLite", Some("db"), b"SQLite format 3\x00\x10\x00\x01\x01\x00@ 20\x00\x00\x00\x00\x00\x00\x00CREATE TABLE t(x)\x00".to_vec()),
        ("PE 头", Some("exe"), b"MZ\x90\x00\x03\x00\x00\x00\x04\x00\x00\x00\xFF\xFF\x00\x00\xB8\x00\x00\x00\x00\x00\x00\x00@".to_vec()),
        ("深嵌套 JSON", Some("json"), format!("{}{}", "[".repeat(70), "]".repeat(70)).into_bytes()),
        ("实体炸弹", Some("xml"), b"<?xml version=\"1.0\"?><!DOCTYPE a [<!ENTITY x \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"><!ENTITY y \"&x;&x;&x;&x;&x;&x;&x;&x;&x;&x;\"><!ENTITY z \"&y;&y;&y;&y;&y;&y;&y;&y;&y;&y;\">]><a>&z;</a>".to_vec()),
        ("CRLF", Some("properties"), b"a=1\r\nb=2\r\n".to_vec()),
        ("超长单行", Some("log"), vec![b'x'; 300_000]),
    ]
}

// ---------------------------------------------------------------------------
// 变异
// ---------------------------------------------------------------------------

/// 一次变异的配方（失败信息里原样打印，按它可复现）。
#[derive(Debug, Clone)]
struct Recipe {
    seed: usize,
    hint: Option<&'static str>,
    limits: LimitsChoice,
    steps: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum LimitsChoice {
    Production,
    Tight,
}

/// 要插入的超长串的元素：重复它凑出 1 KiB–64 KiB。
const RUN_PIECES: &[&str] = &[
    "A",
    "ä",
    "中",
    "\u{FFFD}",
    " ",
    "\t",
    "[",
    "{",
    "<a>",
    "\"",
    "'",
    "\\",
    "&amp;",
    "&e;",
    "\r\n",
    "- ",
    "0,",
    "key: value\n",
    "  ",
    "\u{0301}",
    "\u{200B}",
    "\u{202E}",
    "= ",
    "#",
    "%",
    "$",
    "{{",
    "}}",
    "]]",
    "--",
    "<?",
    "<!--",
    "]]>",
    "\\u",
    "\\u00",
    "\\x",
    "0x",
    "::",
    "..",
    "e",
    "+",
    "-",
    ".",
    "null",
    "true",
    "NaN",
    "\"\",",
];

/// 非法的 UTF-8 序列（过长编码、代理区、超出范围、截断的多字节、单独的续字节）。
const INVALID_SEQUENCES: &[&[u8]] = &[
    b"\xC0\x80",
    b"\xE0\x80\x80",
    b"\xED\xA0\x80",
    b"\xED\xBF\xBF",
    b"\xF4\x90\x80\x80",
    b"\xF5\x80\x80\x80",
    b"\xC2",
    b"\xE4\xB8",
    b"\x80",
    b"\xBF\xBF",
    b"\xFE",
    b"\xFF",
    b"\xFF\xFE\x00",
    b"\xC2\xC2",
    b"\xE0\xA0",
];

/// 深嵌套的开头元素：重复 60–300 次。
const NEST_PIECES: &[&str] = &[
    "[",
    "{",
    "<a>",
    "<a b='c'>",
    "  - ",
    "a:\n  ",
    "(",
    "((",
    "\"",
    "'",
    "&",
    "\\",
    "- ",
    "---\n",
    "<?xml ",
    "<!--",
    "<!DOCTYPE a [<!ENTITY e '",
    "  key: [",
    "{{",
    "[[",
    "{ \"k\": [",
    "\\",
    "*/",
    "%(",
    "#{{",
];

/// 一种变异操作。
#[derive(Debug, Clone, Copy, PartialEq)]
enum Operator {
    Truncate,
    BitFlip,
    ByteSet,
    DuplicateChunk,
    InsertRun,
    InsertNul,
    InsertInvalid,
    DeepNest,
    Splice,
    PrependBom,
    RepeatLine,
    AppendTail,
}

const OPERATORS: &[Operator] = &[
    Operator::Truncate,
    Operator::BitFlip,
    Operator::ByteSet,
    Operator::DuplicateChunk,
    Operator::InsertRun,
    Operator::InsertNul,
    Operator::InsertInvalid,
    Operator::DeepNest,
    Operator::Splice,
    Operator::PrependBom,
    Operator::RepeatLine,
    Operator::AppendTail,
];

impl Operator {
    fn name(self) -> &'static str {
        match self {
            Operator::Truncate => "截断",
            Operator::BitFlip => "位翻转",
            Operator::ByteSet => "改字节",
            Operator::DuplicateChunk => "片段重复",
            Operator::InsertRun => "插入超长串",
            Operator::InsertNul => "插入 NUL",
            Operator::InsertInvalid => "插入非法序列",
            Operator::DeepNest => "深嵌套",
            Operator::Splice => "拼接",
            Operator::PrependBom => "加 BOM",
            Operator::RepeatLine => "重复一行",
            Operator::AppendTail => "接尾巴",
        }
    }
}

/// 在 `data` 上施加 1–3 个变异操作，返回新输入与每一步的描述。
fn mutate(rng: &mut Rng, data: &[u8], seeds: &[Seed]) -> (Vec<u8>, Vec<String>) {
    let mut data = data.to_vec();
    let mut steps = Vec::new();
    let count = rng.between(1, 3);
    for _ in 0..count {
        let operator = *rng.pick(OPERATORS);
        let detail = match operator {
            Operator::Truncate => {
                if data.is_empty() {
                    continue;
                }
                // 截到 0–全长之间，偏向截掉不多
                let before = data.len();
                let len = if rng.chance(50) {
                    rng.below(data.len())
                } else {
                    data.len() - rng.between(1, data.len().min(64))
                };
                data.truncate(len);
                format!("{before}→{len} 字节")
            }
            Operator::BitFlip => {
                if data.is_empty() {
                    continue;
                }
                let flips = rng.between(1, 4);
                for _ in 0..flips {
                    let at = rng.below(data.len());
                    data[at] ^= 1 << rng.below(8);
                }
                format!("{flips} 处")
            }
            Operator::ByteSet => {
                if data.is_empty() {
                    continue;
                }
                let specials: &[u8] = &[
                    0x00, 0xFF, 0xFE, 0xC0, 0x80, 0xBF, 0xED, 0xE0, 0xF5, 0x7F, 0x1B, b'"', b'\\',
                    b'<', b'>', b'&', b'#', b'[', b']', b'{', b'}', b'=', b':', b',', b';', b'\t',
                    b'\n', b'\r', b' ', b'/', b'\'', b'`', 0x81, 0xB0, 0xE4, 0x9C, 0x80,
                ];
                let sets = rng.between(1, 6);
                for _ in 0..sets {
                    let at = rng.below(data.len());
                    let byte = if rng.chance(80) {
                        *rng.pick(specials)
                    } else {
                        rng.next() as u8
                    };
                    data[at] = byte;
                }
                format!("{sets} 处")
            }
            Operator::DuplicateChunk => {
                if data.len() < 2 {
                    continue;
                }
                let len = rng.between(1, data.len().min(4096));
                let start = rng.below(data.len() - len + 1);
                let at = rng.below(data.len() + 1);
                let chunk = data[start..start + len].to_vec();
                data.splice(at..at, chunk);
                format!("{len} 字节")
            }
            Operator::InsertRun => {
                let piece = *rng.pick(RUN_PIECES);
                let total = rng.between(1024, 64 * 1024);
                let run: Vec<u8> = piece.bytes().cycle().take(total).collect();
                let at = rng.below(data.len() + 1);
                data.splice(at..at, run);
                format!("{} 字节", total)
            }
            Operator::InsertNul => {
                let total = rng.between(1, 8192);
                let at = rng.below(data.len() + 1);
                data.splice(at..at, vec![0u8; total]);
                format!("{total} 个")
            }
            Operator::InsertInvalid => {
                let seq = *rng.pick(INVALID_SEQUENCES);
                let copies = rng.between(1, 3);
                let at = if rng.chance(30) {
                    data.len()
                } else {
                    rng.below(data.len() + 1)
                };
                let run: Vec<u8> = seq
                    .iter()
                    .copied()
                    .cycle()
                    .take(seq.len() * copies)
                    .collect();
                data.splice(at..at, run);
                format!("{copies} 份")
            }
            Operator::DeepNest => {
                let piece = *rng.pick(NEST_PIECES);
                let depth = rng.between(60, 300);
                let at = if rng.chance(70) {
                    0
                } else {
                    rng.below(data.len() + 1)
                };
                let run: Vec<u8> = piece.bytes().cycle().take(piece.len() * depth).collect();
                data.splice(at..at, run);
                format!("{depth} 层")
            }
            Operator::Splice => {
                let other = rng.pick(seeds);
                let take = other.bytes.len().min(SEED_MAX_BYTES);
                let front = rng.chance(50);
                let piece = other.bytes[..take].to_vec();
                if front {
                    let mut joined = piece;
                    joined.extend_from_slice(&data);
                    data = joined;
                } else {
                    data.extend_from_slice(&piece);
                }
                format!("{}{}", if front { "前接 " } else { "后接 " }, other.name)
            }
            Operator::PrependBom => {
                let boms: &[&[u8]] = &[
                    b"\xEF\xBB\xBF",
                    b"\xFF\xFE",
                    b"\xFE\xFF",
                    b"\xFF\xFE\x00\x00",
                    b"\x00\x00\xFE\xFF",
                ];
                let bom = *rng.pick(boms);
                let at = if rng.chance(60) {
                    0
                } else {
                    rng.below(data.len() + 1)
                };
                data.splice(at..at, bom.iter().copied());
                format!("{} 字节 BOM", bom.len())
            }
            Operator::RepeatLine => {
                let line_end = data
                    .iter()
                    .position(|&b| b == b'\n')
                    .map_or(data.len(), |i| i + 1);
                if line_end == 0 || line_end > 4096 {
                    continue;
                }
                let copies = rng.between(2, 2000);
                let line = data[..line_end].to_vec();
                let at = rng.below(data.len() + 1);
                let run: Vec<u8> = line
                    .iter()
                    .copied()
                    .cycle()
                    .take(line.len() * copies)
                    .collect();
                data.splice(at..at, run);
                format!("{copies} 份")
            }
            Operator::AppendTail => {
                let tails: &[&[u8]] = &[
                    b"\n",
                    b"\r",
                    b"\xFF",
                    b"\x00",
                    b"\xE4\xB8",
                    b"\xC2",
                    b"]",
                    b"}",
                    b"</a>",
                    b"\n\n\n",
                    b"\xEF\xBB\xBF",
                ];
                let tail = *rng.pick(tails);
                data.extend_from_slice(tail);
                format!("{} 字节", tail.len())
            }
        };
        steps.push(format!("{}（{detail}）", operator.name()));
    }
    if steps.is_empty() {
        steps.push("原样".to_string());
    }
    (data, steps)
}

/// 随机收紧的限额：每项独立地以一定概率收紧，其余取产品值。
fn tight_limits(rng: &mut Rng, kind: WorkerKind) -> TaskLimits {
    let mut limits = production_limits(kind.clone());
    if rng.chance(60) {
        limits.max_blocks = rng.between(0, 64) as u32;
    }
    if rng.chance(60) {
        limits.max_block_text = rng.between(8, 4096) as u32;
    }
    if rng.chance(50) {
        limits.max_string = rng.between(16, 1024) as u32;
    }
    if rng.chance(50) {
        limits.max_external_refs = rng.between(0, 8) as u32;
    }
    if rng.chance(50) {
        limits.max_depth = rng.between(0, 64) as u32;
    }
    if rng.chance(60) {
        limits.max_output = rng.between(1024, 65_536) as u64;
        limits.output_stop = limits.max_output / 10 * rng.between(0, 9) as u64;
    }
    if rng.chance(50) {
        limits.max_frame = rng.between(1024, MAX_FRAME_BYTES as usize) as u32;
    }
    if rng.chance(60) {
        limits.max_read = rng.between(1, MAX_READ_BYTES as usize) as u32;
    }
    if rng.chance(50) {
        limits.read_quota = rng.between(1024, 4 * 1024 * 1024) as u64;
    }
    if matches!(kind, WorkerKind::Container | WorkerKind::Pdf) {
        if rng.chance(70) {
            let children = rng.between(0, 8) as u32;
            limits.max_children = children;
            limits.max_child_refs = children;
        }
        if rng.chance(70) {
            limits.max_child_bytes = rng.between(0, 4 * 1024 * 1024) as u64;
        }
    }
    limits
}

fn production_limits(kind: WorkerKind) -> TaskLimits {
    // `pdf` 也是容器类：附件回传子文件。
    let container = matches!(kind, WorkerKind::Container | WorkerKind::Pdf);
    let children = if container { 200_000 } else { 0 };
    TaskLimits {
        max_blocks: 5_000_000,
        max_block_text: 1 << 20,
        max_depth: 64,
        max_string: 4096,
        max_child_refs: children,
        max_external_refs: 100_000,
        max_output: 256 << 20,
        output_stop: (256 << 20) / 10 * 9,
        max_frame: MAX_FRAME_BYTES,
        max_read: MAX_READ_BYTES,
        read_quota: 64 << 20,
        max_children: children,
        max_child_bytes: if container { 1024 << 20 } else { 0 },
    }
}

/// 第 `index` 个用例：确定性生成。
fn make_case(index: usize, seeds: &[Seed]) -> (Vec<u8>, Task, Recipe, WorkerKind) {
    let mut rng = Rng(SEED ^ (index as u64).wrapping_mul(0xA24B_AED4_963E_E407));
    let seed = &seeds[index % seeds.len()];
    let kind = if seed.container {
        WorkerKind::Container
    } else {
        WorkerKind::Text
    };
    let (input, steps) = mutate(&mut rng, &seed.bytes, seeds);
    let hint = match rng.below(10) {
        0..=4 => seed.hint,
        5..=8 => Some(*rng.pick(HINTS)),
        _ => None,
    };
    let limits_choice = if rng.chance(50) {
        LimitsChoice::Production
    } else {
        LimitsChoice::Tight
    };
    let limits = match limits_choice {
        LimitsChoice::Production => production_limits(kind.clone()),
        LimitsChoice::Tight => tight_limits(&mut rng, kind.clone()),
    };
    // 容器类的输入含完整样本（至多 256 KiB）；取数额度与核心一致（max(输入 × 16, 64 MiB)，生产限额里已是后者）。
    let read_block = if limits_choice == LimitsChoice::Tight && rng.chance(50) {
        rng.between(1, 65_536) as u32
    } else {
        65_536
    };
    let task = Task {
        task_id: "01900000-0000-7000-8000-000000000001".into(),
        task_kind: TaskKind::Parse,
        input_len: input.len() as u64,
        input_sha256: hex(&Sha256::digest(&input)),
        format_hint: hint.map(str::to_string),
        read_block,
        limits,
        passwords: None,
        yara: None,
        ocr: None,
    };
    let recipe = Recipe {
        seed: index % seeds.len(),
        hint,
        limits: limits_choice,
        steps,
    };
    (input, task, recipe, kind)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

// ---------------------------------------------------------------------------
// 驱动 worker
// ---------------------------------------------------------------------------

/// 一次运行的原始结果：退出码、标准输出的全部字节、标准错误的字节数、是否被看门狗强杀、子文件计数与协议问题。
struct RawRun {
    code: Option<i32>,
    stdout: Vec<u8>,
    stderr_bytes: usize,
    killed: bool,
    children: u32,
    child_bytes: u64,
    violation: Option<String>,
}

/// 起一个 `text` 或 `container` 种类的 worker（经平台层的 `launch`：自写 fork/exec，收拾继承来的 fd），送 `task`，
/// 按协议答复取数、接收子文件数据，收到 `done` 后等进程结束。环境块与 `k_sandbox_linux.rs` 相同（规范第 3.4 节的白名单）。
fn run_worker(exe: &Path, runtime: &Path, kind: WorkerKind, task: &Task, input: &[u8]) -> RawRun {
    let version = WORKER_PROTOCOL_VERSION.to_string();
    let env = [
        ("PATH", runtime.to_str().expect("UTF-8")),
        ("TMPDIR", "/nonexistent"),
        ("LC_ALL", "C.UTF-8"),
        ("TZ", "UTC0"),
    ];
    let env: Vec<(&str, &std::ffi::OsStr)> = env
        .iter()
        .map(|(key, value)| (*key, std::ffi::OsStr::new(value)))
        .collect();
    let kind_arg = kind.as_str().to_string();
    let args = [kind_arg.as_str(), version.as_str()];
    let spec = LaunchSpec {
        exe,
        runtime_dir: runtime,
        args: &args,
        env: &env,
        // 图片与 PDF 种类给 1 GiB（比产品缺省的 2048 MB 紧；解码一亿像素以内的图、整份读进内存的 PDF 要几百 MB）；
        // 其余种类 256 MiB 足够
        memory_bytes: if matches!(kind, WorkerKind::Image | WorkerKind::Pdf) {
            1 << 30
        } else {
            256 << 20
        },
        cpu_secs: 60,
        capability_name: "clairmapRuntime",
        container_prefix: "clairmap",
        mitigations_off: &[],
        microsoft_signed_only: false,
    };
    let mut sandboxed =
        sandbox::launch(&spec).unwrap_or_else(|error| panic!("启动 clairmap-worker：{error}"));
    let WorkerPipes {
        mut stdin,
        mut stdout,
        stderr,
    } = sandboxed.take_stdio().expect("管道");
    // 标准错误只计字节数（红线 1：内容不进输出，也不留在内存里）。
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut stderr = stderr;
        let mut total = 0usize;
        let mut buffer = [0u8; 64 << 10];
        while let Ok(read) = stderr.read(&mut buffer) {
            if read == 0 {
                break;
            }
            total += read;
        }
        let _ = sender.send(total);
    });
    // 看门狗：到时没结束就强杀并记下来；主线程等进程结束后让它自己退出（短的用例不必等满期限）。
    let kill = sandboxed.kill_handle();
    let finished = Arc::new(AtomicBool::new(false));
    let killed = Arc::new(AtomicBool::new(false));
    let watchdog = {
        let finished = Arc::clone(&finished);
        let killed = Arc::clone(&killed);
        std::thread::spawn(move || {
            let start = Instant::now();
            while !finished.load(Ordering::Relaxed) {
                if start.elapsed() > CASE_DEADLINE {
                    killed.store(true, Ordering::Relaxed);
                    kill.kill();
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        })
    };

    let mut out = Vec::new();
    let _ = send_frame(
        &mut stdin,
        FrameKind::Task,
        &serde_json::to_vec(task).expect("task"),
    );
    let mut charged = 0_u64;
    let mut child_count = 0_u32;
    let mut child_bytes = 0_u64;
    let mut open_child: Option<u64> = None;
    let mut violation: Option<String> = None;
    while let Some((frame_kind, payload)) = recv_frame(&mut stdout, &mut out) {
        match frame_kind {
            FrameKind::Read => {
                let Ok(read) = serde_json::from_slice::<ReadRequest>(&payload) else {
                    violation = Some("read 不合契约".into());
                    break;
                };
                let end = read.offset.saturating_add(u64::from(read.len));
                if end > input.len() as u64 {
                    violation = Some("read 越出输入范围".into());
                    break;
                }
                let block = u64::from(task.read_block);
                charged = charged.saturating_add(
                    ((end - 1) / block - read.offset / block + 1).saturating_mul(block),
                );
                if charged > task.limits.read_quota {
                    violation = Some("取数超过配额".into());
                    break;
                }
                if send_frame(
                    &mut stdin,
                    FrameKind::Data,
                    &input[read.offset as usize..end as usize],
                )
                .is_err()
                {
                    violation = Some("写数据帧失败".into());
                    break;
                }
            }
            FrameKind::Child => {
                if open_child.is_some() {
                    violation = Some("上一个子文件没传完就来了新的 child".into());
                    break;
                }
                let Ok(header) = serde_json::from_slice::<ChildHeader>(&payload) else {
                    violation = Some("child 不合契约".into());
                    break;
                };
                if header.index != child_count {
                    violation = Some(format!(
                        "child.index = {}，应为 {child_count}",
                        header.index
                    ));
                    break;
                }
                child_count = child_count.saturating_add(1);
                if child_count > task.limits.max_children {
                    violation = Some(format!("子文件数超过限额 {}", task.limits.max_children));
                    break;
                }
                let allowed = task.limits.max_child_bytes.saturating_sub(child_bytes);
                if header.size > allowed {
                    violation = Some(format!(
                        "子文件声明 {} 字节，超出剩余额度 {allowed}",
                        header.size
                    ));
                    break;
                }
                if header.size > 0 {
                    open_child = Some(header.size);
                }
            }
            FrameKind::Data => {
                let Some(remaining) = open_child else {
                    violation = Some("不在 child_data 里却收到数据帧".into());
                    break;
                };
                let len = payload.len() as u64;
                if len > remaining {
                    violation = Some(format!("子文件数据 {len} 字节超过剩余 {remaining}"));
                    break;
                }
                child_bytes = child_bytes.saturating_add(len);
                open_child = (remaining > len).then_some(remaining - len);
            }
            FrameKind::Done => break,
            _ => {}
        }
    }
    if let Some(remaining) = open_child {
        violation = Some(format!("done 之前子文件还差 {remaining} 字节"));
    }
    drop(stdin);
    // 读尽标准输出（done 之后 worker 应当结束，标准输出随之关闭）
    let _ = stdout.read_to_end(&mut out);
    // 等进程结束；看门狗到 CASE_DEADLINE 会强杀，留一点余量之后再判“没有结束”。
    let wait_started = Instant::now();
    let exit = loop {
        match sandboxed
            .wait_timeout(Duration::from_millis(50))
            .expect("等待")
        {
            Some(exit) => break exit,
            None if wait_started.elapsed() > CASE_DEADLINE + Duration::from_secs(30) => {
                panic!("worker 没有结束")
            }
            None => {}
        }
    };
    finished.store(true, Ordering::Relaxed);
    watchdog.join().expect("看门狗");
    let stderr_bytes = receiver.recv().unwrap_or(usize::MAX);
    drop(sandboxed);
    RawRun {
        code: exit.code,
        stdout: out,
        stderr_bytes,
        killed: killed.load(Ordering::Relaxed),
        children: child_count,
        child_bytes,
        violation,
    }
}

fn send_frame(stdin: &mut impl Write, kind: FrameKind, payload: &[u8]) -> std::io::Result<()> {
    let header = FrameHeader {
        kind,
        len: u32::try_from(payload.len()).expect("长度"),
    };
    stdin.write_all(&header.encode())?;
    stdin.write_all(payload)?;
    stdin.flush()
}

/// 读一帧并把原始字节追加到 `sink`；标准输出在帧边界前结束返回 `None`，中途断开也返回 `None`。
fn recv_frame(stdout: &mut impl Read, sink: &mut Vec<u8>) -> Option<(FrameKind, Vec<u8>)> {
    let mut raw = [0_u8; FrameHeader::LEN];
    read_exact_or_eof(stdout, &mut raw)?;
    let header = FrameHeader::decode(raw, MAX_FRAME_BYTES).ok()?;
    let mut payload = vec![0_u8; header.len as usize];
    read_exact_or_eof(stdout, &mut payload)?;
    sink.extend_from_slice(&raw);
    sink.extend_from_slice(&payload);
    Some((header.kind, payload))
}

fn read_exact_or_eof(stdout: &mut impl Read, buf: &mut [u8]) -> Option<()> {
    let mut got = 0;
    while got < buf.len() {
        match stdout.read(&mut buf[got..]) {
            Ok(0) => return None,
            Ok(n) => got += n,
            Err(_) => return None,
        }
    }
    Some(())
}

// ---------------------------------------------------------------------------
// 校验
// ---------------------------------------------------------------------------

/// 一个 `child` 帧经核对后的摘要。
struct ChildDigest {
    size: u64,
    sha256: String,
}

/// 一次运行经契约类型解析后的产出。
struct Parsed {
    hello: Hello,
    head: Option<IrHead>,
    blocks: Vec<clairmap_contracts::worker::WireBlock>,
    /// `ir-refs` 里的外部引用数。
    external_refs: usize,
    /// `ir-refs` 里的子文件引用（按到达顺序）。
    child_refs: Vec<clairmap_contracts::ir::ChildRef>,
    /// `child` 帧与数据帧重算出的子文件摘要（按到达顺序）。
    children: Vec<ChildDigest>,
    done: Option<Done>,
    output_bytes: u64,
    frames: usize,
}

/// 按帧序拆开标准输出：`hello` 在最前，`done` 在最后；IR 帧严格反序列化；帧序与 `first` 连续。
fn parse_output(raw: &RawRun, task: &Task, kind: &WorkerKind) -> Parsed {
    let mut bytes = raw.stdout.as_slice();
    let mut frames = Vec::new();
    while !bytes.is_empty() {
        let raw_header: [u8; FrameHeader::LEN] =
            bytes[..FrameHeader::LEN].try_into().expect("帧头");
        let header = FrameHeader::decode(raw_header, MAX_FRAME_BYTES).expect("合格的帧头");
        let len = header.len as usize;
        assert!(bytes.len() >= FrameHeader::LEN + len, "帧载荷不完整");
        frames.push((
            header.kind,
            &bytes[FrameHeader::LEN..FrameHeader::LEN + len],
        ));
        bytes = &bytes[FrameHeader::LEN + len..];
    }
    assert!(
        frames.len() >= 2,
        "至少 hello 与 done 两帧，实际 {}",
        frames.len()
    );
    assert_eq!(frames[0].0, FrameKind::Hello, "第一帧必须是 hello");
    assert_eq!(
        frames.last().expect("最后一帧").0,
        FrameKind::Done,
        "最后一帧必须是 done"
    );
    let hello: Hello = serde_json::from_slice(frames[0].1).expect("hello 合契约");
    let done: Done = serde_json::from_slice(frames.last().expect("done").1).expect("done 合契约");
    let mut parsed = Parsed {
        hello,
        head: None,
        blocks: Vec::new(),
        external_refs: 0,
        child_refs: Vec::new(),
        children: Vec::new(),
        done: Some(done),
        output_bytes: 0,
        frames: frames.len(),
    };
    // 正在传的子文件：帧头、已收字节数、哈希。
    let mut open_child: Option<(u64, u64, Sha256)> = None;
    for (frame_kind, payload) in &frames[1..frames.len() - 1] {
        // 子文件的数据帧不计入帧层输出上限（规范第 8.5 节：不含子文件的数据帧），其余控制帧与 IR 帧都计。
        if *frame_kind != FrameKind::Data {
            parsed.output_bytes += payload.len() as u64;
        }
        assert!(payload.len() <= task.limits.max_frame as usize, "单帧超限");
        match frame_kind {
            FrameKind::IrHead => {
                assert!(parsed.head.is_none(), "至多一个 ir-head");
                let head: IrHead = serde_json::from_slice(payload).expect("ir-head 合契约");
                assert_eq!(head.sha256, task.input_sha256);
                assert_eq!(head.size, task.input_len);
                parsed.head = Some(head);
            }
            FrameKind::IrBlocks => {
                let batch: IrBlocks = serde_json::from_slice(payload).expect("ir-blocks 合契约");
                assert_eq!(
                    batch.first as usize,
                    parsed.blocks.len(),
                    "first 必须等于已收到的块数"
                );
                parsed.blocks.extend(batch.blocks);
            }
            FrameKind::IrRefs => {
                let batch: IrRefs = serde_json::from_slice(payload).expect("ir-refs 合契约");
                if *kind == WorkerKind::Text {
                    assert!(batch.children.is_empty(), "text 种类没有子文件");
                }
                parsed.external_refs += batch.external_refs.len();
                parsed.child_refs.extend(batch.children);
            }
            FrameKind::Child => {
                assert!(open_child.is_none(), "上一个 child 的数据没传完");
                assert!(raw.violation.is_none(), "驱动层已记下协议问题");
                let header: ChildHeader = serde_json::from_slice(payload).expect("child 合契约");
                assert_eq!(
                    header.index as usize,
                    parsed.children.len(),
                    "child.index 必须连续"
                );
                let hasher = Sha256::new();
                if header.size == 0 {
                    parsed.children.push(ChildDigest {
                        size: 0,
                        sha256: hex(&hasher.finalize()),
                    });
                } else {
                    open_child = Some((header.size, 0, hasher));
                }
            }
            FrameKind::Data => {
                let (size, got, hasher) = open_child.as_mut().expect("数据帧只属于 child_data");
                hasher.update(payload);
                *got += payload.len() as u64;
                assert!(*got <= *size, "子文件数据超过声明长度");
                if *got == *size {
                    let (size, _, hasher) = open_child.take().expect("传完");
                    parsed.children.push(ChildDigest {
                        size,
                        sha256: hex(&hasher.finalize()),
                    });
                }
            }
            FrameKind::Read => {
                let read: ReadRequest = serde_json::from_slice(payload).expect("read 合契约");
                assert!(read.len >= 1 && read.len <= task.limits.max_read);
                assert!(read.offset.saturating_add(u64::from(read.len)) <= task.input_len);
            }
            FrameKind::Hello | FrameKind::Done => panic!("hello / done 不该出现在中间"),
            other => panic!("不该出现的帧 {other:?}"),
        }
    }
    assert!(open_child.is_none(), "done 之前子文件没传完");
    parsed
}

/// 对一个用例的全部断言。`label` 是失败信息的前缀。
fn check_case(label: &str, task: &Task, kind: &WorkerKind, runs: &[RawRun; 2]) {
    assert!(
        !runs[0].killed && !runs[1].killed,
        "{label}：超时（{} 秒）",
        CASE_DEADLINE.as_secs()
    );
    assert_eq!(runs[0].code, Some(0), "{label}：退出码 {:?}", runs[0].code);
    assert_eq!(
        runs[0].stderr_bytes, 0,
        "{label}：标准输出之外有输出（{} 字节）",
        runs[0].stderr_bytes
    );
    assert!(
        runs[0].violation.is_none(),
        "{label}：协议问题：{}",
        runs[0].violation.as_deref().unwrap_or_default()
    );
    assert_eq!(
        runs[0].stdout, runs[1].stdout,
        "{label}：两次运行的输出不同"
    );
    assert_eq!(runs[0].code, runs[1].code, "{label}：两次运行的退出码不同");

    let parsed = parse_output(&runs[0], task, kind);
    let hello = &parsed.hello;
    assert_eq!(hello.protocol, WORKER_PROTOCOL_VERSION, "{label}");
    assert_eq!(hello.worker_kind, *kind, "{label}");
    assert!(hello.locked, "{label}：沙箱必须已施加");
    assert!(!hello.self_applied.is_empty(), "{label}：自施加项不能为空");

    let done = parsed.done.as_ref().expect("done");
    let limits = &task.limits;
    // 已经接入的解析器：`ir-head.parser.id` 可以是这些（文字类与容器类各一张表，ADR-0036 D60 第 3 点）。
    const TEXT_PARSERS: &[&str] = &[
        "clairmap.text",
        "clairmap.config",
        "clairmap.table",
        "clairmap.strings",
        "clairmap.html",
        "clairmap.keys",
        "clairmap.connection",
        "clairmap.reg",
        "clairmap.identify",
        "clairmap.provision",
        "clairmap.drawio",
        "clairmap.evtx",
    ];
    const CONTAINER_PARSERS: &[&str] = &[
        "clairmap.archive",
        "clairmap.workbook",
        "clairmap.mail",
        "clairmap.visio",
        "clairmap.ofd",
        "clairmap.app",
        "clairmap.identify",
    ];
    assert!(
        parsed.blocks.len() <= limits.max_blocks as usize,
        "{label}：块数 {} 超限 {}",
        parsed.blocks.len(),
        limits.max_blocks
    );
    for block in &parsed.blocks {
        assert!(
            block.text.len() <= limits.max_block_text as usize,
            "{label}：单块文本 {} 超限 {}",
            block.text.len(),
            limits.max_block_text
        );
    }
    assert!(
        parsed.output_bytes <= limits.max_output,
        "{label}：累计载荷 {} 超限 {}",
        parsed.output_bytes,
        limits.max_output
    );
    assert!(
        parsed.external_refs <= limits.max_external_refs as usize,
        "{label}：外部引用 {} 超限 {}",
        parsed.external_refs,
        limits.max_external_refs
    );
    assert_eq!(
        done.stats.blocks as usize,
        parsed.blocks.len(),
        "{label}：done.stats.blocks 与收到的不一致"
    );
    assert_eq!(
        done.stats.external_refs as usize, parsed.external_refs,
        "{label}：done.stats.external_refs 与收到的不一致"
    );
    assert_eq!(
        done.stats.children as usize,
        parsed.children.len(),
        "{label}：done.stats.children 与收到的 child 帧不一致"
    );
    assert!(
        parsed.children.len() <= limits.max_children as usize,
        "{label}：子文件数 {} 超限 {}",
        parsed.children.len(),
        limits.max_children
    );
    assert!(
        parsed.child_refs.len() <= limits.max_child_refs as usize,
        "{label}：子文件引用 {} 超限 {}",
        parsed.child_refs.len(),
        limits.max_child_refs
    );
    let child_bytes: u64 = parsed.children.iter().map(|child| child.size).sum();
    assert_eq!(
        runs[0].children as usize,
        parsed.children.len(),
        "{label}：驱动层收到的 child 帧数与解析不一致"
    );
    assert_eq!(
        runs[0].child_bytes, child_bytes,
        "{label}：驱动层收到的子文件字节与解析不一致"
    );
    assert!(
        child_bytes <= limits.max_child_bytes,
        "{label}：子文件字节 {child_bytes} 超限 {}",
        limits.max_child_bytes
    );
    assert!(done.password_index.is_none(), "{label}：没有给候选口令");
    // `ok` 与 `password_required` 都要求 ir-refs 的子文件引用与 child 帧一一对应（规范第 11.2 节）。
    if matches!(done.status, DoneStatus::Ok | DoneStatus::PasswordRequired) {
        assert_eq!(
            parsed.child_refs.len(),
            parsed.children.len(),
            "{label}：子文件引用与 child 帧数量不一致"
        );
        for (reference, child) in parsed.child_refs.iter().zip(&parsed.children) {
            assert_eq!(reference.size, child.size, "{label}：子文件长度不一致");
            assert_eq!(reference.sha256, child.sha256, "{label}：子文件哈希不一致");
        }
    }
    match (&done.status, kind) {
        (DoneStatus::Redirect, _) => {
            assert!(parsed.head.is_none(), "{label}：redirect 不发 ir-head");
            assert!(done.redirect_to.is_some(), "{label}");
            assert!(parsed.blocks.is_empty(), "{label}");
            assert!(parsed.children.is_empty(), "{label}：redirect 前不发 child");
        }
        (DoneStatus::Ok | DoneStatus::PasswordRequired, _) => {
            let head = parsed
                .head
                .as_ref()
                .unwrap_or_else(|| panic!("{label}：{:?} 必须有 ir-head", done.status));
            assert!(done.redirect_to.is_none(), "{label}");
            if *kind == WorkerKind::Text {
                assert_eq!(done.status, DoneStatus::Ok, "{label}：text 不该要口令");
                let strings = head.parser.id == "clairmap.strings";
                // 二进制形态（JKS、kdbx、二进制 PGP）没有编码；文本形态一定有。这两类都允许。
                if !matches!(
                    head.parser.id.as_str(),
                    "clairmap.keys" | "clairmap.connection" | "clairmap.reg" | "clairmap.identify"
                ) {
                    assert_eq!(
                        head.format.encoding.is_none(),
                        strings,
                        "{label}：编码只对字符串兜底为空（{}）",
                        head.parser.id
                    );
                }
                assert!(
                    TEXT_PARSERS.contains(&head.parser.id.as_str()),
                    "{label}：解析器 ID {}",
                    head.parser.id
                );
            } else if *kind == WorkerKind::Image {
                assert_eq!(done.status, DoneStatus::Ok, "{label}：image 不该要口令");
                assert_eq!(head.parser.id, "clairmap.image", "{label}");
                assert!(head.format.encoding.is_none(), "{label}：图片没有文本编码");
            } else if *kind == WorkerKind::Pdf {
                assert_eq!(head.parser.id, "clairmap.pdf", "{label}");
                assert!(head.format.encoding.is_none(), "{label}：PDF 没有文本编码");
                if done.status == DoneStatus::PasswordRequired {
                    assert!(parsed.blocks.is_empty(), "{label}：要口令时只有 ir-head");
                }
            } else {
                assert!(
                    head.format.encoding.is_none(),
                    "{label}：容器类没有文本编码"
                );
                assert!(
                    CONTAINER_PARSERS.contains(&head.parser.id.as_str()),
                    "{label}：容器类解析器 ID {}",
                    head.parser.id
                );
            }
        }
        (DoneStatus::Unsupported, WorkerKind::Container) => {
            // 容器内细分出本版没有解析器的格式（docx、pptx 等）：不发 IR，redirect_to 是细分族。
            assert!(parsed.head.is_none(), "{label}：unsupported 不发 ir-head");
            assert!(parsed.blocks.is_empty(), "{label}");
        }
        (DoneStatus::ArchiveLimit, WorkerKind::Container) => {
            assert!(done.redirect_to.is_none(), "{label}");
        }
        (DoneStatus::Failed, WorkerKind::Text) => {
            panic!("{label}：text 种类 SHA-256 正确时不得 failed");
        }
        (DoneStatus::Failed, WorkerKind::Pdf) => {
            // 交叉引用表与对象都修复不出来、或每一页都坏：核心按 failed 记一次解析失败。
            assert!(done.redirect_to.is_none(), "{label}");
        }
        (DoneStatus::Failed, WorkerKind::Image) => {
            // 一帧也解不出来（截断、声明超限、坏数据）：核心按 failed 记一次解析失败。
            assert!(done.redirect_to.is_none(), "{label}");
        }
        (DoneStatus::Failed, WorkerKind::Container) => {
            // 变异后的压缩包内容坏掉是正常结局；核心按 failed 记一次解析失败。
            assert!(done.redirect_to.is_none(), "{label}");
        }
        (status, _) => panic!("{label}：{kind:?} 种类不该给 {status:?}"),
    }
    if done.stats.omitted_bytes > 0
        || done.stats.truncated_texts > 0
        || done.stats.omitted_blocks > 0
        || done.stats.omitted_children > 0
    {
        assert!(
            done.quality.contains(&QualityFlag::Truncated),
            "{label}：有略去时质量标记必须有 truncated（{:?}）",
            done.quality
        );
    }
    if !parsed.blocks.is_empty() {
        assert!(
            parsed.frames >= 4,
            "{label}：hello、task 之外还应有 ir-head、ir-blocks、done"
        );
    }
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

/// worker 可执行文件的来源：验证包里用 `CLAIRMAP_TEST_WORKER` 指定（测试程序与 worker 拷到别的机器上时构建路径不存在）。
fn worker_exe() -> PathBuf {
    std::env::var_os("CLAIRMAP_TEST_WORKER")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_clairmap-worker")))
}

/// 每个测试自己的 runtime 目录与其中拷贝的 worker（测试默认并行跑，共用目录会在一个测试收尾删除时让另一个测试的启动失败）。
/// `launch` 要求 worker 在 runtime 子目录里（规范第 3.4 节），每个测试拷一次、各用例共用。
fn worker_in_runtime(tag: &str) -> (PathBuf, PathBuf) {
    let runtime =
        std::env::temp_dir().join(format!("clairmap-mutation-{}-{tag}", std::process::id()));
    std::fs::create_dir_all(&runtime).expect("runtime 目录");
    let source = worker_exe();
    let exe = runtime.join(source.file_name().unwrap_or_default());
    std::fs::copy(&source, &exe).expect("拷 worker 到 runtime");
    (exe, runtime)
}

fn rounds() -> usize {
    std::env::var("CLAIRMAP_MUTATION_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1)
        .max(1)
}

/// 缺省的用例总数；`CLAIRMAP_MUTATION_CASES` 可覆盖（调试时跑少量用例）。
fn case_count() -> usize {
    std::env::var("CLAIRMAP_MUTATION_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(CASES_PER_ROUND)
}

/// 跑一个用例（两次）并断言；失败信息带序号与配方。
fn exercise(index: usize, seeds: &[Seed], exe: &Path, runtime: &Path) {
    let (input, task, recipe, kind) = make_case(index, seeds);
    let label = format!(
        "用例 {index}：种子 {}（{}）、{} 种类、扩展名 {:?}、限额 {:?} {:?}、变异 {:?}",
        recipe.seed,
        seeds[recipe.seed].name,
        kind.as_str(),
        recipe.hint,
        recipe.limits,
        task.limits,
        recipe.steps
    );
    let runs = [
        run_worker(exe, runtime, kind.clone(), &task, &input),
        run_worker(exe, runtime, kind.clone(), &task, &input),
    ];
    check_case(&label, &task, &kind, &runs);
}

// REQ: ARC-011
// REQ: SBX-005
#[test]
fn arc_011_sbx_005_mutated_inputs_never_crash_hang_exceed_limits_or_differ() {
    if std::env::var_os("CLAIRMAP_MUTATION_CASE").is_some() {
        return;
    }
    let seeds = collect_seeds();
    assert!(seeds.len() > 100, "语料样本 {} 个", seeds.len());
    let (exe, runtime) = worker_in_runtime("random");
    let start = Instant::now();
    let total = case_count() * rounds();
    for index in 0..total {
        exercise(index, &seeds, &exe, &runtime);
    }
    let _ = std::fs::remove_dir_all(&runtime);
    eprintln!(
        "变异测试：{total} 个用例，{} 个种子，用时 {:.1} 秒",
        seeds.len(),
        start.elapsed().as_secs_f64()
    );
}

/// 只跑 `CLAIRMAP_MUTATION_CASE=<序号>` 指定的那一个用例（复现失败用）。
// REQ: ARC-011
#[test]
fn arc_011_replay_one_mutation_case() {
    let Some(index) = std::env::var("CLAIRMAP_MUTATION_CASE")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
    else {
        return;
    };
    let seeds = collect_seeds();
    let (exe, runtime) = worker_in_runtime("replay");
    exercise(index, &seeds, &exe, &runtime);
    let _ = std::fs::remove_dir_all(&runtime);
}

/// 必跑的一组“敌意”输入（不用随机数）：深嵌套、实体炸弹、超宽行、NUL 洪水、奇数长度的 UTF-16、空的与只有 BOM 的输入，
/// 用产品限额与收紧限额各跑一遍。SBX-005 真实样本里本切片负责的几种都在这里。
// REQ: SBX-005
// REQ: SBX-002
// REQ: PRS-007
#[test]
fn sbx_005_hostile_inputs_are_cut_within_limits() {
    let deep_json = format!("{}{}", "[".repeat(20_000), "]".repeat(20_000)).into_bytes();
    let deep_xml = {
        let mut v = b"<?xml version=\"1.0\"?>\n".to_vec();
        for i in 0..5_000 {
            v.extend_from_slice(format!("<a{i}>").as_bytes());
        }
        v.extend_from_slice(&b"</a>".repeat(5_000));
        v
    };
    let deep_yaml = (0..70)
        .map(|i| format!("k{i}:\n"))
        .collect::<String>()
        .into_bytes();
    let bomb = {
        // 八层“十倍”的内部实体：展开后 10^8 个字符
        let mut v = b"<!DOCTYPE a [<!ENTITY e0 \"aaaaaaaaaa\">".to_vec();
        for i in 1..8 {
            v.extend_from_slice(
                format!("<!ENTITY e{i} \"{}\">", format!("&e{};", i - 1).repeat(10)).as_bytes(),
            );
        }
        v.extend_from_slice(b"]><a>&e7;</a>");
        v
    };
    let wide = format!(
        "{}\n",
        (1..=100_000)
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join(",")
    )
    .into_bytes();
    let long_line = vec![b'x'; 1024 * 1024];
    let mut cases: Vec<(&str, Option<&str>, Vec<u8>)> = vec![
        ("深嵌套 JSON 两万层", Some("json"), deep_json),
        ("深嵌套 XML 五千层", Some("xml"), deep_xml),
        (
            "YAML 别名链",
            Some("yaml"),
            b"a: &a [1, 2]\nb: *a\nc: &c [*a, *a]\nd: &d [*c, *c]\ne: &e [*d, *d]\nf: [*e, *e]\n"
                .to_vec(),
        ),
        ("YAML 七十层嵌套", Some("yaml"), deep_yaml),
        ("实体炸弹", Some("xml"), bomb),
        ("10 万列的一行", Some("csv"), wide),
        ("1 MiB 单行", Some("log"), long_line),
        ("NUL 洪水 256 KiB", Some("txt"), vec![0u8; 256 * 1024]),
        (
            "奇数长度的 UTF-16",
            Some("txt"),
            [&b"\xFF\xFE"[..], &b"a\x00b\x00c"[..]].concat(),
        ),
        (
            "GB18030 四字节截断",
            Some("txt"),
            b"\x81\x39\xEE\x39\x95\x32\x82".to_vec(),
        ),
        (
            "UTF-8 截断在中间",
            Some("json"),
            b"{\"a\": \"\xE4\xB8".to_vec(),
        ),
        ("空的 JSON", Some("json"), Vec::new()),
        ("只有 BOM 的 YAML", Some("yaml"), b"\xEF\xBB\xBF".to_vec()),
        (
            "只有 DOCTYPE",
            Some("xml"),
            b"<!DOCTYPE a [<!ENTITY e 'x'>]>\n".to_vec(),
        ),
        ("注释没闭合", Some("xml"), b"<!-- never ends".to_vec()),
        ("引号没闭合", Some("csv"), b"a,\"never ends\n1,2\n".to_vec()),
        ("TOML 表名没闭合", Some("toml"), b"[a.b\n x = 1\n".to_vec()),
        (
            "properties 续行",
            Some("properties"),
            b"\\\n  "
                .iter()
                .copied()
                .cycle()
                .take(100_000)
                .collect::<Vec<u8>>(),
        ),
        (
            "末尾的 BOM",
            Some("log"),
            "一\n二\n三\n"
                .encode_utf16()
                .flat_map(u16::to_be_bytes)
                .chain([0xFE, 0xFF])
                .collect::<Vec<u8>>(),
        ),
    ];
    let utf16be = [
        &b"\xFE\xFF"[..],
        &"一\n二\n三\n"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect::<Vec<_>>(),
    ]
    .concat();
    cases.push(("UTF-16BE 带 BOM", Some("log"), utf16be));
    let (exe, runtime) = worker_in_runtime("hostile");
    let mut rng = Rng(SEED);
    let tight = tight_limits(&mut rng, WorkerKind::Text);
    for (name, hint, input) in &cases {
        for limits in [production_limits(WorkerKind::Text), tight] {
            let task = Task {
                task_id: "01900000-0000-7000-8000-000000000002".into(),
                task_kind: TaskKind::Parse,
                input_len: input.len() as u64,
                input_sha256: hex(&Sha256::digest(input)),
                format_hint: hint.map(str::to_string),
                read_block: 65_536,
                limits,
                passwords: None,
                yara: None,
                ocr: None,
            };
            let label = format!(
                "敌意样本 {name:?}（{} 字节，限额 {}）",
                input.len(),
                if limits.max_blocks == 5_000_000 {
                    "产品"
                } else {
                    "收紧"
                }
            );
            let runs = [
                run_worker(&exe, &runtime, WorkerKind::Text, &task, input),
                run_worker(&exe, &runtime, WorkerKind::Text, &task, input),
            ];
            check_case(&label, &task, &WorkerKind::Text, &runs);
        }
    }
    let _ = std::fs::remove_dir_all(&runtime);
}

/// 容器类的必跑敌意样本（不用随机数）：截断与坏掉的 ZIP、成员数炸弹、遍历名、加密 wxapkg 的短头、
/// 入库的 RAR 样本与自建的最小应用包，用产品限额与收紧限额各跑一遍（ADR-0036 D69 第 1、2、7 点）。
// REQ: SBX-005
// REQ: ARC-011
// REQ: ING-009
#[test]
fn sbx_005_container_hostile_inputs_are_cut_within_limits() {
    let valid_zip = zip_bytes(&[
        ("a.txt", b"first member\n"),
        ("dir/b.txt", b"second member\n"),
    ]);
    let mut corrupt_eocd = valid_zip.clone();
    let eocd = corrupt_eocd.len();
    for byte in &mut corrupt_eocd[eocd.saturating_sub(8)..] {
        *byte ^= 0xFF;
    }
    let truncated = valid_zip[..valid_zip.len() / 2].to_vec();
    let traversal = zip_bytes(&[
        ("../escape.txt", b"x"),
        ("/absolute.txt", b"y"),
        ("a/../../b.txt", b"z"),
    ]);
    let many: Vec<(String, Vec<u8>)> = (0..200)
        .map(|i| (format!("d{}/f{i}.txt", i % 7), vec![b'x'; 4]))
        .collect();
    let many_refs: Vec<(&str, &[u8])> = many
        .iter()
        .map(|(name, data)| (name.as_str(), data.as_slice()))
        .collect();
    let many_zip = zip_bytes(&many_refs);
    let mut encrypted_short = b"V1MMWX".to_vec();
    encrypted_short.extend_from_slice(&[0_u8; 10]);

    let mut cases: Vec<(&str, &str, Vec<u8>)> = vec![
        ("完整的小 ZIP", "zip", valid_zip.clone()),
        ("EOCD 被改坏的 ZIP", "zip", corrupt_eocd),
        ("截断一半的 ZIP", "zip", truncated),
        ("遍历名的 ZIP", "zip", traversal),
        ("200 个成员的 ZIP", "zip", many_zip),
        ("加密 wxapkg 的短头", "wxapkg", encrypted_short),
    ];
    // 入库的 RAR 样本取前三个，各截断到一半。
    let rar_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("data")
        .join("rar");
    if let Ok(entries) = std::fs::read_dir(&rar_dir) {
        let mut files: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
        files.sort();
        for path in files
            .iter()
            .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("rar"))
            .take(3)
        {
            if let Ok(bytes) = std::fs::read(path) {
                cases.push((
                    "截断一半的入库 RAR",
                    "rar",
                    bytes[..bytes.len() / 2].to_vec(),
                ));
            }
        }
    }
    // 自建的最小应用包原样跑一遍（有效的最小 ipa / hap / wxapkg）。
    for (name, hint, bytes) in app_package_seeds() {
        if matches!(hint, "ipa" | "hap" | "wxapkg") {
            cases.push((name, hint, bytes));
        }
    }

    let (exe, runtime) = worker_in_runtime("container-hostile");
    let mut rng = Rng(SEED);
    let tight = tight_limits(&mut rng, WorkerKind::Container);
    for (name, hint, input) in &cases {
        for limits in [production_limits(WorkerKind::Container), tight] {
            let task = Task {
                task_id: "01900000-0000-7000-8000-000000000003".into(),
                task_kind: TaskKind::Parse,
                input_len: input.len() as u64,
                input_sha256: hex(&Sha256::digest(input)),
                format_hint: Some((*hint).to_string()),
                read_block: 65_536,
                limits,
                passwords: None,
                yara: None,
                ocr: None,
            };
            let label = format!(
                "容器敌意样本 {name:?}（{} 字节，限额 {}）",
                input.len(),
                if limits.max_blocks == 5_000_000 {
                    "产品"
                } else {
                    "收紧"
                }
            );
            let runs = [
                run_worker(&exe, &runtime, WorkerKind::Container, &task, input),
                run_worker(&exe, &runtime, WorkerKind::Container, &task, input),
            ];
            check_case(&label, &task, &WorkerKind::Container, &runs);
        }
    }
    let _ = std::fs::remove_dir_all(&runtime);
}

// ---------------------------------------------------------------------------
// 图片种类（ADR-0037 D76；切片 6）
// ---------------------------------------------------------------------------

/// 图片种类的变异用例数（每例起两次 worker）。`CLAIRMAP_MUTATION_ROUNDS` 同样是倍数。
const IMAGE_CASES_PER_ROUND: usize = 120;
/// 图片种类会用到的扩展名（`format_hint` 随机换成其中之一，也测扩展名与内容不符）。
const IMAGE_HINTS: &[&str] = &["png", "jpg", "gif", "bmp", "tif", "webp"];

/// PNG 的一个块：长度、类型、数据、CRC-32。
fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut crc = flate2::Crc::new();
    crc.update(kind);
    crc.update(data);
    let mut out = (data.len() as u32).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc.sum().to_be_bytes());
    out
}

/// 一张灰度 8 位的 PNG：`rows` 是未压缩的扫描行（每行先一个滤波字节），按 zlib 压缩进一个 IDAT。
fn gray_png(width: u32, height: u32, rows: &[u8]) -> Vec<u8> {
    let mut ihdr = width.to_be_bytes().to_vec();
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 0, 0, 0, 0]);
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    encoder.write_all(rows).expect("压缩");
    let idat = encoder.finish().expect("压缩完成");
    let mut out = b"\x89PNG\r\n\x1A\n".to_vec();
    out.extend(png_chunk(b"IHDR", &ihdr));
    out.extend(png_chunk(b"IDAT", &idat));
    out.extend(png_chunk(b"IEND", &[]));
    out
}

/// 一个 1×1 的 GIF 帧（图像描述符加 LZW 数据）。
const GIF_FRAME: &[u8] = b"\x2C\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02\x44\x01\x00";

/// GIF：逻辑屏幕 `width`×`height`、两色全局色表、`frames` 个 1×1 帧。
fn gif(width: u16, height: u16, frames: usize) -> Vec<u8> {
    let mut out = b"GIF89a".to_vec();
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(b"\x80\x00\x00\x00\x00\x00\xFF\xFF\xFF");
    for _ in 0..frames {
        out.extend_from_slice(GIF_FRAME);
    }
    out.push(0x3B);
    out
}

/// 小端 TIFF：一个 IFD，`entries` 是（标签，类型，个数，值）；`next` 是下一个 IFD 的偏移（0 表示没有）。
fn tiff(entries: &[(u16, u16, u32, u32)], next: u32) -> Vec<u8> {
    let mut out = b"II*\x00".to_vec();
    out.extend_from_slice(&8_u32.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    for (tag, kind, count, value) in entries {
        out.extend_from_slice(&tag.to_le_bytes());
        out.extend_from_slice(&kind.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&next.to_le_bytes());
    out.extend_from_slice(&[0_u8; 64]);
    out
}

/// 图片的种子：仓库里的三张样本，加手写的敌意样本（截断、声明超大尺寸、解压炸弹、帧数炸弹、IFD 自环、只有魔数）。
fn image_seeds() -> Vec<(String, Option<&'static str>, Vec<u8>)> {
    let data = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("data")
        .join("image");
    let mut seeds = Vec::new();
    for name in ["qr.png", "ocr-lines.png", "ocr-upside-down.png"] {
        let bytes = std::fs::read(data.join(name)).expect("图片样本");
        seeds.push((
            format!("截断一半的 {name}"),
            Some("png"),
            bytes[..bytes.len() / 2].to_vec(),
        ));
        seeds.push((format!("样本 {name}"), Some("png"), bytes));
    }
    // 4000×4000 全零：压缩后几十 KB，解出来 1600 万像素（解压炸弹，但在像素上限以内，要能照常处理完）
    let bomb_rows = vec![0_u8; 4000 * 4001];
    let mut declared_huge = gray_png(1, 1, &[0, 0]);
    // IHDR 的宽高改成 10 万×10 万（重算 CRC）：超过像素上限，不解码
    let mut ihdr = 100_000_u32.to_be_bytes().to_vec();
    ihdr.extend_from_slice(&100_000_u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 0, 0, 0, 0]);
    declared_huge.splice(8..8 + 25, png_chunk(b"IHDR", &ihdr));
    let mut jpeg_huge = b"\xFF\xD8\xFF\xC0\x00\x11\x08\xFF\xFF\xFF\xFF\x03".to_vec();
    jpeg_huge.extend_from_slice(b"\x01\x22\x00\x02\x11\x01\x03\x11\x01\xFF\xD9");
    let mut bmp_huge = b"BM".to_vec();
    bmp_huge.extend_from_slice(&[0x46, 0, 0, 0, 0, 0, 0, 0, 0x36, 0, 0, 0, 0x28, 0, 0, 0]);
    bmp_huge.extend_from_slice(&100_000_i32.to_le_bytes());
    bmp_huge.extend_from_slice(&(-100_000_i32).to_le_bytes());
    bmp_huge.extend_from_slice(&[1, 0, 24, 0]);
    bmp_huge.extend_from_slice(&[0_u8; 24]);
    bmp_huge.extend_from_slice(&[0_u8; 16]);
    let tiff_huge = tiff(
        &[
            (256, 4, 1, 100_000),
            (257, 4, 1, 100_000),
            (258, 3, 1, 8),
            (259, 3, 1, 1),
            (262, 3, 1, 1),
            (273, 4, 1, 8),
            (278, 4, 1, 100_000),
            (279, 4, 1, 64),
        ],
        0,
    );
    let tiff_loop = tiff(
        &[
            (256, 3, 1, 1),
            (257, 3, 1, 1),
            (258, 3, 1, 8),
            (273, 4, 1, 8),
            (279, 4, 1, 1),
        ],
        8,
    );
    seeds.extend([
        (
            "PNG 解压炸弹 4000×4000".to_string(),
            Some("png"),
            gray_png(4000, 4000, &bomb_rows),
        ),
        (
            "PNG 声明 10 万×10 万".to_string(),
            Some("png"),
            declared_huge,
        ),
        (
            "小 PNG".to_string(),
            Some("png"),
            gray_png(2, 2, &[0, 1, 2, 0, 3, 4]),
        ),
        (
            "GIF 声明 65535×65535".to_string(),
            Some("gif"),
            gif(65535, 65535, 1),
        ),
        (
            "GIF 帧数炸弹 500 帧".to_string(),
            Some("gif"),
            gif(1, 1, 500),
        ),
        (
            "JPEG SOF 声明 65535×65535".to_string(),
            Some("jpg"),
            jpeg_huge,
        ),
        ("BMP 声明 10 万×10 万".to_string(), Some("bmp"), bmp_huge),
        ("TIFF 声明 10 万×10 万".to_string(), Some("tif"), tiff_huge),
        ("TIFF IFD 自环".to_string(), Some("tif"), tiff_loop),
        (
            "WebP 坏块".to_string(),
            Some("webp"),
            b"RIFF\x20\x00\x00\x00WEBPVP8 \x14\x00\x00\x00garbage-garbage-garb".to_vec(),
        ),
    ]);
    for (name, hint, magic) in [
        ("只有 PNG 魔数", "png", &b"\x89PNG\r\n\x1A\n"[..]),
        ("只有 GIF 魔数", "gif", &b"GIF89a"[..]),
        ("只有 TIFF 魔数", "tif", &b"II*\x00"[..]),
        ("只有 JPEG 魔数", "jpg", &b"\xFF\xD8\xFF"[..]),
        ("只有 BMP 魔数", "bmp", &b"BM"[..]),
    ] {
        seeds.push((name.to_string(), Some(hint), magic.to_vec()));
    }
    seeds
}

/// 图片种类的一个任务：OCR 设置随机开关（runtime 里没有模型，开着时走“OCR 不可用”的降级）。
fn image_task(input: &[u8], hint: Option<&str>, limits: TaskLimits, ocr: bool) -> Task {
    Task {
        task_id: "01900000-0000-7000-8000-000000000003".into(),
        task_kind: TaskKind::Parse,
        input_len: input.len() as u64,
        input_sha256: hex(&Sha256::digest(input)),
        format_hint: hint.map(str::to_string),
        read_block: 65_536,
        limits,
        passwords: None,
        yara: None,
        ocr: Some(OcrSettings {
            enabled: ocr,
            threads: 1,
            budget_ms: 10_000,
        }),
    }
}

/// 图片种类的必跑敌意样本与确定性变异（ADR-0037 D76 第 3 点、验证第 3 点）：截断、超大尺寸声明、解压炸弹、帧数炸弹、
/// 畸形 GIF / TIFF / JPEG / BMP / WebP，以及在它们与仓库样本上做截断、位翻转、拼接等变异。每例起真实沙箱里的 `image`
/// worker 两次：不崩、不超时、不超限额、输出合契约且两次逐字节相同；解不出来的给 `failed`，不影响主进程。
// REQ: SBX-005
// REQ: ARC-011
// REQ: PRS-009
#[test]
fn slow_ci_sbx_005_image_hostile_and_mutated_inputs_are_rejected_safely() {
    let seeds = image_seeds();
    let (exe, runtime) = worker_in_runtime("image");
    let mut rng = Rng(SEED ^ 0x1A6E);
    // 先把每个种子原样跑一遍（产品限额与收紧限额）
    for (name, hint, input) in &seeds {
        let tight = tight_limits(&mut rng, WorkerKind::Image);
        for (limits, ocr) in [(production_limits(WorkerKind::Image), true), (tight, false)] {
            let task = image_task(input, *hint, limits, ocr);
            let label = format!("图片敌意样本 {name:?}（{} 字节，OCR {ocr}）", input.len());
            let runs = [
                run_worker(&exe, &runtime, WorkerKind::Image, &task, input),
                run_worker(&exe, &runtime, WorkerKind::Image, &task, input),
            ];
            check_case(&label, &task, &WorkerKind::Image, &runs);
        }
    }
    // 再做确定性变异；拼接用的种子池只放图片
    let pool: Vec<Seed> = seeds
        .iter()
        .map(|(name, hint, bytes)| Seed {
            name: name.clone(),
            hint: *hint,
            bytes: bytes[..bytes.len().min(CONTAINER_SEED_MAX_BYTES)].to_vec(),
            container: false,
        })
        .collect();
    let total = IMAGE_CASES_PER_ROUND * rounds();
    for index in 0..total {
        let mut rng = Rng(SEED ^ 0x1A6E ^ (index as u64).wrapping_mul(0xA24B_AED4_963E_E407));
        let seed = &pool[index % pool.len()];
        let (input, steps) = mutate(&mut rng, &seed.bytes, &pool);
        let hint = if rng.chance(70) {
            seed.hint
        } else {
            Some(*rng.pick(IMAGE_HINTS))
        };
        let limits = if rng.chance(50) {
            production_limits(WorkerKind::Image)
        } else {
            tight_limits(&mut rng, WorkerKind::Image)
        };
        let task = image_task(&input, hint, limits, rng.chance(50));
        let label = format!(
            "图片变异用例 {index}：种子 {}、扩展名 {hint:?}、变异 {steps:?}",
            seed.name
        );
        let runs = [
            run_worker(&exe, &runtime, WorkerKind::Image, &task, &input),
            run_worker(&exe, &runtime, WorkerKind::Image, &task, &input),
        ];
        check_case(&label, &task, &WorkerKind::Image, &runs);
    }
    let _ = std::fs::remove_dir_all(&runtime);
}

// ---------------------------------------------------------------------------
// PDF 种类（ADR-0038 D88 第 4、5 点）
// ---------------------------------------------------------------------------

/// PDF 种类每轮的变异用例数（另加每个种子原样跑两遍）。
const PDF_CASES_PER_ROUND: usize = 120;
/// 语料里取作种子的 PDF 个数上限（按文件名排序后均匀取）。
const PDF_CORPUS_SEEDS: usize = 8;

/// 按对象号顺序拼一份 PDF：对象 `i + 1` 是 `objects[i]`，交叉引用表的偏移现算。
fn pdf(objects: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (index, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for offset in offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    out
}

fn pdf_stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut out = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
    out.extend_from_slice(data);
    out.extend_from_slice(b"\nendstream");
    out
}

/// 一页文档的前四个对象（目录、页面树、页面、字体）：页面的内容流是对象 5，资源另加 `resources`。
fn pdf_page(resources: &str, extra: &str) -> Vec<Vec<u8>> {
    vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> {resources} >> /Contents 5 0 R {extra} >>"
        )
        .into_bytes(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
    ]
}

/// PDF 的种子：语料里的几份 PDF，加手写的敌意样本（Form XObject 自环与超深嵌套、页面树成环、注释与书签成环、
/// 解压炸弹、超多操作、声明超大的图片、坏的加密字典、只有魔数）。
fn pdf_seeds() -> Vec<(String, Vec<u8>)> {
    let root = corpus_dir();
    let mut paths = Vec::new();
    walk(&root, &mut paths);
    paths.retain(|path| {
        path.extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
    });
    paths.sort();
    let mut seeds = Vec::new();
    let take = paths.len().min(PDF_CORPUS_SEEDS);
    for index in 0..take {
        let path = &paths[index * paths.len() / take];
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        if bytes.len() > CONTAINER_SEED_MAX_BYTES {
            continue;
        }
        let name = path
            .strip_prefix(&root)
            .unwrap_or(path)
            .to_string_lossy()
            .into_owned();
        seeds.push((
            format!("截断一半的 {name}"),
            bytes[..bytes.len() / 2].to_vec(),
        ));
        seeds.push((format!("语料 {name}"), bytes));
    }

    let text = b"BT /F1 12 Tf 72 700 Td (TEST SAMPLE) Tj ET".to_vec();
    // Form XObject 引用自己
    let mut self_form = pdf_page("/XObject << /X 6 0 R >>", "");
    self_form.push(pdf_stream("", b"/X Do"));
    self_form.push(pdf_stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources << /XObject << /X 6 0 R >> >>",
        b"/X Do",
    ));
    // 两个 Form XObject 互相引用
    let mut mutual_form = pdf_page("/XObject << /X 6 0 R >>", "");
    mutual_form.push(pdf_stream("", b"/X Do"));
    mutual_form.push(pdf_stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources << /XObject << /Y 7 0 R >> >>",
        b"/Y Do",
    ));
    mutual_form.push(pdf_stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources << /XObject << /X 6 0 R >> >>",
        b"/X Do",
    ));
    // 60 层嵌套的 Form XObject（超过 32 层的上限）
    let mut deep_form = pdf_page("/XObject << /X 6 0 R >>", "");
    deep_form.push(pdf_stream("", b"/X Do"));
    for level in 0..60 {
        let next = if level + 1 < 60 {
            format!("/Resources << /XObject << /X {} 0 R >> >>", 7 + level)
        } else {
            String::new()
        };
        deep_form.push(pdf_stream(
            &format!("/Type /XObject /Subtype /Form /BBox [0 0 10 10] {next}"),
            b"/X Do",
        ));
    }
    // 页面树成环：页面树节点把自己列为子节点
    let page_loop = pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [2 0 R 3 0 R] /Count 2 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>".to_vec(),
    ]);
    // 注释的动作链成环、书签成环
    let mut action_loop = pdf_page("", "/Annots [6 0 R]");
    action_loop[0] =
        b"<< /Type /Catalog /Pages 2 0 R /Outlines 8 0 R /OpenAction 7 0 R >>".to_vec();
    action_loop.push(pdf_stream("", &text));
    action_loop.push(b"<< /Type /Annot /Subtype /Link /Rect [0 0 1 1] /A 7 0 R >>".to_vec());
    action_loop.push(b"<< /S /URI /URI (https://192.0.2.1/) /Next 7 0 R >>".to_vec());
    action_loop.push(b"<< /Type /Outlines /First 9 0 R >>".to_vec());
    action_loop.push(b"<< /Title (a) /Parent 8 0 R /Next 9 0 R /First 9 0 R /A 7 0 R >>".to_vec());
    // 内容流是 Flate 解压炸弹（几十 KB 解出几百 MB 的空白）——用存储块拼不出高压缩比，这里用重复的操作代替：
    // 一页 200 万个 `q Q`（约 8 MB，在 1,000 万操作的上限以内，要照常处理完）
    let mut many_ops = pdf_page("", "");
    many_ops.push(pdf_stream("", &b"q Q ".repeat(2_000_000)));
    // 声明 10 万 × 10 万的图片，数据只有几个字节
    let mut huge_image = pdf_page("/XObject << /Im 6 0 R >>", "");
    huge_image.push(pdf_stream("", b"q 100 0 0 100 0 0 cm /Im Do Q"));
    huge_image.push(pdf_stream(
        "/Type /XObject /Subtype /Image /Width 100000 /Height 100000 /ColorSpace /DeviceRGB /BitsPerComponent 8",
        b"\x00\x01\x02",
    ));
    // 坏的加密字典（缺 O、U、ID）
    let mut bad_encrypt = pdf_page("", "");
    bad_encrypt.push(pdf_stream("", &text));
    bad_encrypt.push(b"<< /Filter /Standard /V 2 /R 3 /Length 128 /P -4 >>".to_vec());
    let mut bad_encrypt = pdf(&bad_encrypt);
    let trailer = bad_encrypt
        .windows(9)
        .rposition(|window| window == b"/Root 1 0")
        .expect("trailer");
    bad_encrypt.splice(trailer..trailer, b"/Encrypt 6 0 R ".iter().copied());
    // 附件：名称树里一个嵌入文件，再加一个指向不存在对象的
    let mut attachment = pdf_page("", "");
    attachment[0] = b"<< /Type /Catalog /Pages 2 0 R /Names << /EmbeddedFiles << /Names [(a.txt) 6 0 R (b.txt) 99 0 R] >> >> >>".to_vec();
    attachment.push(pdf_stream("", &text));
    attachment.push(b"<< /Type /Filespec /F (a.txt) /EF << /F 7 0 R >> >>".to_vec());
    attachment.push(pdf_stream("/Type /EmbeddedFile", b"TEST SAMPLE attachment"));

    let mut plain = pdf_page("", "");
    plain.push(pdf_stream("", &text));
    seeds.extend([
        ("一页文字".to_string(), pdf(&plain)),
        ("Form XObject 自环".to_string(), pdf(&self_form)),
        ("Form XObject 互相引用".to_string(), pdf(&mutual_form)),
        ("Form XObject 嵌套 60 层".to_string(), pdf(&deep_form)),
        ("页面树成环".to_string(), page_loop),
        ("动作链与书签成环".to_string(), pdf(&action_loop)),
        ("一页 200 万个操作".to_string(), pdf(&many_ops)),
        ("图片声明 10 万 × 10 万".to_string(), pdf(&huge_image)),
        ("坏的加密字典".to_string(), bad_encrypt),
        ("附件".to_string(), pdf(&attachment)),
        ("只有魔数".to_string(), b"%PDF-1.7\n".to_vec()),
        (
            "没有交叉引用表".to_string(),
            b"%PDF-1.4\n1 0 obj << /Type /Catalog >> endobj\n%%EOF".to_vec(),
        ),
    ]);
    seeds
}

/// PDF 种类的一个任务：OCR 设置随机开关（runtime 里没有模型，开着时走“OCR 不可用”的降级）。
fn pdf_task(input: &[u8], hint: Option<&str>, limits: TaskLimits, ocr: bool) -> Task {
    Task {
        task_id: "01900000-0000-7000-8000-000000000004".into(),
        task_kind: TaskKind::Parse,
        input_len: input.len() as u64,
        input_sha256: hex(&Sha256::digest(input)),
        format_hint: hint.map(str::to_string),
        read_block: 65_536,
        limits,
        passwords: None,
        yara: None,
        ocr: Some(OcrSettings {
            enabled: ocr,
            threads: 1,
            budget_ms: 10_000,
        }),
    }
}

/// PDF 种类的必跑敌意样本与确定性变异（ADR-0038 D88 第 4、5 点）：Form XObject 成环与超深嵌套、页面树与动作链成环、
/// 超多操作、声明超大的图片、坏的加密字典、截断，以及在它们与语料上做截断、位翻转、拼接等变异。每例起真实沙箱里的
/// `pdf` worker 两次：不崩、不超时、不超限额、输出合契约且两次逐字节相同；修复不出来的给 `failed`，不影响主进程。
// REQ: SBX-005
// REQ: ARC-011
// REQ: PRS-007
#[test]
fn sbx_005_pdf_hostile_and_mutated_inputs_are_rejected_safely() {
    let seeds = pdf_seeds();
    let (exe, runtime) = worker_in_runtime("pdf");
    let mut rng = Rng(SEED ^ 0x0BDF);
    for (name, input) in &seeds {
        let tight = tight_limits(&mut rng, WorkerKind::Pdf);
        for (limits, ocr) in [(production_limits(WorkerKind::Pdf), true), (tight, false)] {
            let task = pdf_task(input, Some("pdf"), limits, ocr);
            let label = format!("PDF 敌意样本 {name:?}（{} 字节，OCR {ocr}）", input.len());
            let runs = [
                run_worker(&exe, &runtime, WorkerKind::Pdf, &task, input),
                run_worker(&exe, &runtime, WorkerKind::Pdf, &task, input),
            ];
            check_case(&label, &task, &WorkerKind::Pdf, &runs);
        }
    }
    let pool: Vec<Seed> = seeds
        .iter()
        .map(|(name, bytes)| Seed {
            name: name.clone(),
            hint: Some("pdf"),
            bytes: bytes[..bytes.len().min(CONTAINER_SEED_MAX_BYTES)].to_vec(),
            container: true,
        })
        .collect();
    let total = PDF_CASES_PER_ROUND * rounds();
    for index in 0..total {
        let mut rng = Rng(SEED ^ 0x0BDF ^ (index as u64).wrapping_mul(0xA24B_AED4_963E_E407));
        let seed = &pool[index % pool.len()];
        let (input, steps) = mutate(&mut rng, &seed.bytes, &pool);
        let limits = if rng.chance(50) {
            production_limits(WorkerKind::Pdf)
        } else {
            tight_limits(&mut rng, WorkerKind::Pdf)
        };
        let task = pdf_task(&input, Some("pdf"), limits, rng.chance(50));
        let label = format!("PDF 变异用例 {index}：种子 {}、变异 {steps:?}", seed.name);
        let runs = [
            run_worker(&exe, &runtime, WorkerKind::Pdf, &task, &input),
            run_worker(&exe, &runtime, WorkerKind::Pdf, &task, &input),
        ];
        check_case(&label, &task, &WorkerKind::Pdf, &runs);
    }
    let _ = std::fs::remove_dir_all(&runtime);
}
