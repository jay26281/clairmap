//! `clairmap.config`（ADR-0035 D53 第 2 点）：json、yaml、toml、xml、ini / cfg / conf、properties、.env、XML 形态的 plist。
//!
//! - 每个叶子值一个 `key_value` 块，`key` 是完整键路径（对象用 `.` 连接，数组下标写 `[i]`，XML 的属性写 `@名字`），`text` 是值的文本形式；
//! - ★ **注释也保留**（yaml、toml、ini、properties、.env、xml 的注释各成 `paragraph` 块）：被注释掉的口令与连接串是现场常见的发现；
//! - 解析失败（语法错误、超过嵌套深度）时退回 `clairmap.text` 的行组分块，标 `partial_failure`；
//! - XML 不展开实体、不读外部 DTD（红线 3，PRS-005）：只识别并报告外部引用（DTD 的 SYSTEM / PUBLIC、`xml-stylesheet` 的 href、
//!   schemaLocation）为 `external_refs`；二进制 plist 本切片不做，走字符串兜底。
//!
//! # 结构
//!
//! 本文件是入口与冻结的签名、常量；八种格式在子模块里：`common`（行号索引、键路径、注释收集与发射门）、`json`（自写事件式
//! 词法器）、`yaml`（`saphyr-parser` 事件加自写的注释扫描）、`toml`（`toml_edit` 的 span 与 decor）、`xml`（`quick-xml`，也用于
//! plist）、`ini`、`properties`、`dotenv`（自写）。
//!
//! # 两阶段：先判定失败，再产出
//!
//! 每种格式都先把整份输入读进内存（配置文件不是 1 GB 的日志；受取数配额约束，超出的字节计为略去并标 `truncated`），
//! 在缓冲区上解析，把块描述攒进 [`Collected`]；**只有整份文档解析成功才发射**——语法错误或超过嵌套深度时一个块都不发，
//! 返回 [`ConfigOutcome::Fallback`]，调用方按 `clairmap.text` 的行组分块从头重来。
//! 发块前逐行核对源文，只接受能对上键路径、值、正文、合法语法或已精确计入略去的范围。
//! 少量未交代的原文另出段落，多于比例线时按行组分块。两种情况都以元数据块报告首个未交代行号和总数。
//!
//! # 安全（SBX-002、SBX-005、PRS-005）
//!
//! - 不 panic：越界一律用 `get`/检查过的切片；库的错误原样转成失败，错误信息不进任何输出（可能带资料内容）；
//! - 不无界递归：JSON 与 XML 用显式栈，TOML / YAML 按库的非递归事件加深度计数，超过 [`CONFIG_MAX_DEPTH`] 即失败；
//! - 不无界分配：键路径与单个值的文本在解析阶段就有上限（[`common::MAX_KEY_BYTES`]、[`common::MAX_VALUE_BYTES`]），
//!   超过即截断并记一次；注释按 [`common::MAX_COMMENT_BYTES`] 截断；块数与输出由发射器按 `task.limits` 把关；
//! - XML 不展开实体、不读外部 DTD、不访问任何外部资源：`&name;` 原样留在文本里；DOCTYPE 的 SYSTEM / PUBLIC、
//!   `xml-stylesheet` 的 href、`schemaLocation` 只识别并记为外部引用。

use clairmap_contracts::ir::{QualityFlag, TextEncoding};
use clairmap_contracts::worker::{Task, WireExternalRef};

use super::blocks::BlockEmitter;
use super::plain::TextOutcome;
use super::source::{Source, SourceError};
use crate::frame::{ConnError, IrSink};

mod common;
mod coverage;
mod dotenv;
mod ini;
mod ipynb;
mod json;
mod properties;
pub(super) mod redis;
mod toml;
mod xml;
mod yaml;

#[cfg(test)]
mod line_probe_tests;

use clairmap_contracts::worker::DoneStats;

/// 嵌套深度上限（超过即 `partial_failure`，退回行组分块）：JSON / YAML 的对象与数组层级。
pub(crate) const CONFIG_MAX_DEPTH: usize = 64;

/// 哪一种结构化配置格式（由 `dispatch` 按扩展名与内容特征选定；也是 `detected` 的取值）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ConfigFormat {
    Json,
    Yaml,
    Toml,
    Xml,
    Ini,
    Redis,
    Properties,
    DotEnv,
    PlistXml,
}

impl ConfigFormat {
    /// `detected` 的文本与块里的格式名。
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            ConfigFormat::Json => "json",
            ConfigFormat::Yaml => "yaml",
            ConfigFormat::Toml => "toml",
            ConfigFormat::Xml => "xml",
            ConfigFormat::Ini | ConfigFormat::Redis => "ini",
            ConfigFormat::Properties => "properties",
            ConfigFormat::DotEnv => "dotenv",
            ConfigFormat::PlistXml => "plist",
        }
    }

    /// 扩展名 → 格式（没有为 `None`；`.conf`、`.cfg`、`.cnf` 不在这里：按内容特征决定是 ini 还是 json / yaml，D52 第 7 点）。
    pub(crate) fn for_extension(extension: &str) -> Option<Self> {
        Some(match extension {
            "json" => ConfigFormat::Json,
            "yaml" | "yml" => ConfigFormat::Yaml,
            "toml" => ConfigFormat::Toml,
            "xml" => ConfigFormat::Xml,
            "ini" => ConfigFormat::Ini,
            "properties" => ConfigFormat::Properties,
            "env" => ConfigFormat::DotEnv,
            "plist" => ConfigFormat::PlistXml,
            _ => return None,
        })
    }
}

/// `clairmap.config` 的入口：按 `format` 解析，产出 `key_value` 块、注释块与外部引用。
///
/// - 语法错误或嵌套超过 [`CONFIG_MAX_DEPTH`]：退回行组分块（调用方改用 `plain::parse`），本函数返回 [`ConfigOutcome::Fallback`]
///   并带上已经读过的输入（调用方从头按纯文本重来；为简单起见调用方把 `source` 重新打开：实现时由轨道 T2 决定是这里内联退回
///   还是返回后由调用方处理，签名两种都支持）；
/// - `quality` 含 `partial_failure` 当且仅当有值解析失败但仍产出了块，或者输入里有不合法的字节序列（换成了 U+FFFD）；
/// - `stats`：`blocks` 是发出的块数；`omitted_blocks` 是解析阶段略去的整块数；`omitted_bytes` 是解析阶段截掉（键、值、注释）与因上限没攒的字节数，
///   `truncated_texts` 是截断文本数——发射器不知道这两项，由调用方并入 `done.stats`。
pub(crate) fn parse<S: Source, Sink: IrSink>(
    source: &mut S,
    encoding: TextEncoding,
    format: ConfigFormat,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    task: &Task,
) -> Result<ConfigOutcome, ConnError> {
    // 把全部输入读进内存。读失败是会话错误，原样返回；配额用尽不是错误，没读的字节由发射器计为略去。
    let mut raw = Vec::new();
    while !source.finished() {
        let chunk = match source.next_chunk() {
            Ok(chunk) => chunk,
            Err(SourceError::Io) => return Err(ConnError::Broken),
            Err(SourceError::Quota { .. }) => break,
        };
        if chunk.is_empty() {
            break;
        }
        raw.extend_from_slice(chunk);
        // 超过配置文档上限就不再往下读：反正要退回行组分块（调用方从头流式处理）。先读完整个输入再判断会让
        // 内存随输入线性涨——1 GiB 的 `.json` 会一直读到取数配额用尽（最多输入长度的 16 倍）
        if raw.len() > common::MAX_DOCUMENT_BYTES {
            return Ok(ConfigOutcome::fallback(Vec::new()));
        }
    }
    // 配额用尽时没读的字节：只在真的按配置解析成功时才计为略去（退回行组分块时由调用方从头处理）
    let unread = source.unread();
    // 配置文件不会到 1 GiB；真有这么大就不按配置解析（退回行组分块，那里是流式的）
    if raw.len() > common::MAX_DOCUMENT_BYTES {
        return Ok(ConfigOutcome::fallback(Vec::new()));
    }
    let decoded = common::decode(&raw, encoding);
    let invalid = decoded.invalid;
    let text = decoded.text;
    // 切片 5（D66 第 10 点）：`clairmap.config` 的 JSON 路径上识别 Jupyter Notebook，按单元格分块
    // （代码单元格 `code`、Markdown/raw `paragraph`、代码输出各一块）。
    if format == ConfigFormat::Json
        && let Some(notebook) = ipynb::as_notebook(&text)
    {
        let outcome = ipynb::parse(&notebook, emitter, sink, task)?;
        if unread > 0 {
            emitter.skip(usize::try_from(unread).unwrap_or(usize::MAX));
        }
        let mut quality = outcome.quality;
        if invalid && !quality.contains(&QualityFlag::PartialFailure) {
            quality.push(QualityFlag::PartialFailure);
        }
        return Ok(ConfigOutcome::Parsed(
            TextOutcome {
                stats: outcome.stats,
                quality,
            },
            Vec::new(),
        ));
    }
    let mut collected = common::Collected::default();
    collected.max_blocks = task.limits.max_blocks as usize;
    collected.max_bytes = usize::try_from(task.limits.output_stop).unwrap_or(usize::MAX);
    collected.structure = emitter.structure_enabled();
    let lines = if format == ConfigFormat::Redis {
        common::LineIndex::from_line_ends(&text, redis::line_ends(&text))
    } else {
        common::LineIndex::new(&text)
    };
    if !collect(&text, &lines, format, &mut collected) {
        // 一个块都没发过：调用方从头按纯文本重来，并标 partial_failure
        return Ok(ConfigOutcome::fallback(collected.external_refs));
    }
    let structured_count = collected.blocks.len();
    if let Some(missing) = collected.coverage.missing(&text, format) {
        if missing.needs_plain_text() {
            return Ok(ConfigOutcome::Fallback {
                missing: Some(missing),
                external: collected.external_refs,
            });
        }
        collected.quality.push(QualityFlag::PartialFailure);
        let coverage = std::mem::take(&mut collected.coverage);
        for line in missing.rows() {
            let (start, end) = lines.range(line);
            coverage.visit_line(&text[start..end], start, format, |range| {
                collected.paragraph(&text[range.clone()], range.start, range.end, &lines);
            });
        }
        collected.blocks.insert(
            structured_count,
            common::Pending {
                spec: missing.notice("保留结构化块并补存原文"),
            },
        );
    }
    // 先按源位置发原有块，再发提示和补文，既有块序与发射优先级不受补文影响。
    collected.blocks[..structured_count]
        .sort_by_key(|pending| pending.spec.locator.source_span.map(|s| s.start));
    let mut sent = 0u32;
    for pending in collected.blocks {
        if emitter.emit(sink, pending.spec)?.is_some() {
            sent = sent.saturating_add(1);
        }
    }
    if unread > 0 {
        emitter.skip(usize::try_from(unread).unwrap_or(usize::MAX));
    }
    let stats = DoneStats {
        blocks: sent,
        omitted_blocks: collected.omitted,
        // 解析阶段截掉与因上限没攒的字节数、截断文本数：由调用方并入 `done.stats`
        omitted_bytes: collected.omitted_bytes,
        truncated_texts: collected.truncated,
        ..DoneStats::default()
    };
    let mut quality = emitter.quality();
    for flag in collected.quality {
        if !quality.contains(&flag) {
            quality.push(flag);
        }
    }
    // 不合法的字节序列换成了 U+FFFD（D52 第 4 点）：与 clairmap.text 一致地标 partial_failure
    if invalid && !quality.contains(&QualityFlag::PartialFailure) {
        quality.push(QualityFlag::PartialFailure);
    }
    Ok(ConfigOutcome::Parsed(
        TextOutcome { stats, quality },
        collected.external_refs,
    ))
}

fn collect(
    text: &str,
    lines: &common::LineIndex,
    format: ConfigFormat,
    out: &mut common::Collected,
) -> bool {
    out.coverage = coverage::Coverage::new(text.len());
    match format {
        ConfigFormat::Json => json::parse(text, lines, out),
        ConfigFormat::Yaml => yaml::parse(text, lines, out),
        ConfigFormat::Toml => toml::parse(text, lines, out),
        ConfigFormat::Xml => xml::parse(text, lines, out, false),
        ConfigFormat::PlistXml => xml::parse(text, lines, out, true),
        ConfigFormat::Ini => ini::parse(text, lines, out),
        ConfigFormat::Redis => redis::parse(text, lines, out),
        ConfigFormat::Properties => properties::parse(text, lines, out),
        ConfigFormat::DotEnv => dotenv::parse(text, lines, out),
    }
}

/// `clairmap.config` 的结果。不实现 `Debug`：外部引用的目标是资料内容。
#[derive(Clone, PartialEq)]
pub(crate) enum ConfigOutcome {
    /// 成功：计数、质量标记、外部引用（只记录，PRS-005）。
    Parsed(TextOutcome, Vec<WireExternalRef>),
    /// 调用方按行组分块重来，另外发出已经确定的外部引用。
    Fallback {
        missing: Option<coverage::MissingLines>,
        external: Vec<WireExternalRef>,
    },
}

impl ConfigOutcome {
    fn fallback(external: Vec<WireExternalRef>) -> Self {
        Self::Fallback {
            missing: None,
            external,
        }
    }
}

#[cfg(test)]
mod structure_tests {
    use super::common::{Collected, LineIndex};
    use super::{ini, json, xml};

    fn collect(
        text: &str,
        parse: impl FnOnce(&str, &LineIndex, &mut Collected) -> bool,
    ) -> Collected {
        let mut out = Collected::default();
        out.max_blocks = 128;
        out.max_bytes = 8192;
        out.structure = true;
        assert!(parse(text, &LineIndex::new(text), &mut out));
        out
    }

    #[test]
    fn prs_001_records_isolate_array_elements_and_duplicate_sections() {
        let got = collect(
            r#"[{"user":"first","nested":{"password":"one"}},{"user":"second","password":"two"}]"#,
            json::parse,
        );
        let records: Vec<_> = got
            .blocks
            .iter()
            .map(|b| b.spec.locator.structure.as_ref().expect("记录").record)
            .collect();
        assert_eq!(records.len(), 4);
        assert_ne!(records[0], records[1]);
        assert_ne!(records[0], records[2]);
        assert_eq!(records[2], records[3]);

        let got = collect(
            "[account]\nuser=one\npassword=a\n[account]\nuser=two\npassword=b",
            ini::parse,
        );
        let mut records = got
            .blocks
            .iter()
            .map(|b| b.spec.locator.structure.as_ref().expect("重复节").record);
        let first = records.next().unwrap();
        assert_eq!(records.next(), Some(first));
        let second = records.next().unwrap();
        assert_ne!(first, second);
        assert_eq!(records.next(), Some(second));
    }

    #[test]
    fn ext_006_plist_key_and_xml_attr_label_value() {
        let cases = [
            (
                "<plist><dict><key>password</key><string>value-a</string></dict></plist>",
                true,
            ),
            (
                "<root><entry><name>password</name><value>value-a</value></entry></root>",
                false,
            ),
            ("<root><add value='value-a' key='password'/></root>", false),
            ("<root><entry password='value-a'/></root>", false),
        ];
        for (text, plist) in cases {
            let got = collect(text, |text, lines, out| xml::parse(text, lines, out, plist));
            let value = got
                .blocks
                .iter()
                .find(|b| b.spec.text == "value-a")
                .expect("值块");
            let field = value.spec.locator.structure.as_ref().expect("字段标签");
            assert_eq!(field.field_label(), Some("password"));
        }
        let ambiguous = [
            "<root><a><name>password</name></a><b><value>value-a</value></b></root>",
            "<root><entry><name>note</name><name>password</name><value>value-a</value></entry></root>",
            "<root><add key='password' name='password' value='value-a'/></root>",
        ];
        for text in ambiguous {
            let got = collect(text, |text, lines, out| xml::parse(text, lines, out, false));
            let value = got
                .blocks
                .iter()
                .find(|b| b.spec.text == "value-a")
                .expect("值块");
            assert!(
                value
                    .spec
                    .locator
                    .structure
                    .as_ref()
                    .is_some_and(|field| field.label.is_none())
            );
        }

        let got = collect(
            r#"[{"value":"value-a","key":"password"},{"name":"note","key":"password","value":"value-b"}]"#,
            json::parse,
        );
        let overridden: Vec<_> = got
            .blocks
            .iter()
            .filter(|b| {
                b.spec
                    .locator
                    .structure
                    .as_ref()
                    .is_some_and(|field| field.label.is_some())
            })
            .collect();
        assert_eq!(overridden.len(), 1);
        assert!(overridden[0].spec.text == "value-a");
    }

    #[test]
    fn prs_005_xml_external_entities_are_never_resolved() {
        let text = "<!DOCTYPE root [<!ENTITY external SYSTEM 'https://example.invalid/never'>]><root><name>password</name><value>&external;</value></root>";
        let got = collect(text, |text, lines, out| xml::parse(text, lines, out, false));
        assert!(got.blocks.iter().any(|b| b.spec.text == "&external;"));
        assert!(
            got.external_refs
                .iter()
                .any(|r| r.target == "https://example.invalid/never")
        );
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    //! 测试用的内存源：一次交出全部字节。`source::tests::VecSource` 的 `Source` 实现在轨道 T1，这里不依赖它。
    use super::*;

    pub(crate) struct ChunkSource {
        data: Vec<u8>,
        handed: bool,
    }

    impl ChunkSource {
        pub(crate) fn new(data: impl Into<Vec<u8>>) -> Self {
            Self {
                data: data.into(),
                handed: false,
            }
        }
    }

    impl Source for ChunkSource {
        fn len(&self) -> u64 {
            self.data.len() as u64
        }
        fn pos(&self) -> u64 {
            u64::from(self.handed) * self.len()
        }
        fn prefix(&mut self, n: usize) -> Result<&[u8], SourceError> {
            Ok(&self.data[..n.min(self.data.len())])
        }
        fn next_chunk(&mut self) -> Result<&[u8], SourceError> {
            if self.handed {
                return Ok(&[]);
            }
            self.handed = true;
            Ok(&self.data)
        }
        fn finished(&self) -> bool {
            self.handed
        }
        fn unread(&self) -> u64 {
            0
        }
        fn digest_check(self) -> Option<bool> {
            Some(true)
        }
    }
}

#[cfg(test)]
mod tests {

    // REQ: PRS-003
    #[test]
    fn prs_003_config_formats_follow_the_extension_and_have_stable_names() {
        assert_eq!(
            ConfigFormat::for_extension("json"),
            Some(ConfigFormat::Json)
        );
        assert_eq!(ConfigFormat::for_extension("yml"), Some(ConfigFormat::Yaml));
        assert_eq!(
            ConfigFormat::for_extension("env"),
            Some(ConfigFormat::DotEnv)
        );
        assert_eq!(
            ConfigFormat::for_extension("conf"),
            None,
            ".conf 按内容特征定"
        );
        for format in [
            ConfigFormat::Json,
            ConfigFormat::Yaml,
            ConfigFormat::Toml,
            ConfigFormat::Xml,
            ConfigFormat::Ini,
            ConfigFormat::Properties,
            ConfigFormat::DotEnv,
            ConfigFormat::PlistXml,
        ] {
            assert!(!format.as_str().is_empty());
        }
        assert_eq!(CONFIG_MAX_DEPTH, 64);
    }

    use clairmap_contracts::ir::{BlockKind, Locator, QualityFlag, TextEncoding};
    use clairmap_contracts::worker::{DoneStatus, WireBlock};

    use super::test_support::ChunkSource;
    use super::*;
    use crate::emit::IrEmitter;
    use crate::emit::tests::{MemorySink, decode_blocks, limits};
    use crate::session::tests::task_for;

    /// 跑一遍：返回（结果，全部块）。
    fn run(format: ConfigFormat, text: &str) -> (Result<ConfigOutcome, ConnError>, Vec<WireBlock>) {
        let bytes = text.as_bytes().to_vec();
        let task = task_for(&bytes);
        let mut sink = MemorySink {
            max_frame: limits().max_frame as usize,
            ..MemorySink::default()
        };
        let outcome = {
            let mut emitter = IrEmitter::new(&task.limits);
            let mut blocks = BlockEmitter::new(&mut emitter);
            let mut source = ChunkSource::new(bytes);
            let outcome = parse(
                &mut source,
                TextEncoding::Utf8,
                format,
                &mut blocks,
                &mut sink,
                &task,
            );
            let _ = emitter.finish(&mut sink);
            outcome
        };
        (outcome, decode_blocks(&sink.frames))
    }

    /// 键值块 → (键, 文本, 行起, 行止, span 起, span 止)。
    fn key_values(blocks: &[WireBlock]) -> Vec<(String, String, u32, u32, u32, u32)> {
        blocks
            .iter()
            .filter_map(|b| match &b.kind {
                BlockKind::KeyValue { key } => Some((
                    key.clone(),
                    b.text.clone(),
                    b.locator.line_start?,
                    b.locator.line_end?,
                    b.locator.source_span?.start,
                    b.locator.source_span?.end,
                )),
                _ => None,
            })
            .collect()
    }

    /// 注释块 → (文本, 行起)。
    fn comments(blocks: &[WireBlock]) -> Vec<(String, u32)> {
        blocks
            .iter()
            .filter(|b| matches!(b.kind, BlockKind::Paragraph))
            .map(|b| (b.text.clone(), b.locator.line_start.unwrap_or(0)))
            .collect()
    }

    fn parsed(outcome: Result<ConfigOutcome, ConnError>) -> (TextOutcome, Vec<WireExternalRef>) {
        match outcome.expect("会话不该出错") {
            ConfigOutcome::Parsed(outcome, refs) => (outcome, refs),
            ConfigOutcome::Fallback { missing: None, .. } => panic!("应当解析成功"),
            ConfigOutcome::Fallback {
                missing: Some(missing),
                ..
            } => panic!(
                "逐行核对失败：首个未交代行 {}，共 {} 行",
                missing.first, missing.count
            ),
        }
    }

    fn assert_fallback(outcome: Result<ConfigOutcome, ConnError>, blocks: &[WireBlock]) {
        assert!(matches!(
            outcome.expect("会话不该出错"),
            ConfigOutcome::Fallback { missing: None, .. }
        ));
        assert!(blocks.is_empty(), "失败时不得产出半份结果");
    }

    fn span_text(text: &str, start: u32, end: u32) -> &str {
        &text[start as usize..end as usize]
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_json_golden_paths_lines_and_spans() {
        let text = "{\n  \"name\": \"clairmap\",\n  \"数据库\": {\n    \"host\": \"127.0.0.1\",\n    \"port\": 5432,\n    \"tags\": [\"a\", \"b\"]\n  },\n  \"ok\": true\n}\n";
        let (outcome, blocks) = run(ConfigFormat::Json, text);
        let (result, refs) = parsed(outcome);
        assert!(refs.is_empty());
        assert_eq!(result.stats.blocks, 6);
        let kv = key_values(&blocks);
        assert_eq!(
            kv.iter().map(|k| k.0.as_str()).collect::<Vec<_>>(),
            [
                "name",
                "数据库.host",
                "数据库.port",
                "数据库.tags[0]",
                "数据库.tags[1]",
                "ok"
            ]
        );
        assert_eq!(kv[0].1, "clairmap");
        assert_eq!(kv[1].1, "127.0.0.1");
        assert_eq!(kv[2].1, "5432");
        assert_eq!((kv[1].2, kv[1].3), (4, 4));
        assert_eq!(span_text(text, kv[1].4, kv[1].5), "\"127.0.0.1\"");
        assert_eq!(span_text(text, kv[2].4, kv[2].5), "5432");
        assert_eq!(span_text(text, kv[3].4, kv[3].5), "\"a\"");
        assert_eq!(kv[0].4, 12, "第一个值的 span 从引号起");
        assert!(comments(&blocks).is_empty());
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_json_escapes_and_top_level_scalar() {
        let (_, blocks) = run(ConfigFormat::Json, r#""线\u4e0a: \n\t\"😀""#);
        assert_eq!(key_values(&blocks)[0].1, "线上: \n\t\"😀");
        let (_, blocks) = run(ConfigFormat::Json, "42");
        assert_eq!(
            key_values(&blocks)[0],
            (String::new(), "42".into(), 1, 1, 0, 2),
            "顶层标量：键为空串"
        );
        // 嵌套数组与空容器
        let (_, blocks) = run(ConfigFormat::Json, r#"{"a":[[1,2],[],{}]}"#);
        let kv = key_values(&blocks);
        assert_eq!(kv[0].0, "a[0][0]");
        assert_eq!(kv[1].0, "a[0][1]");
        assert_eq!(kv.len(), 2);
    }

    #[test]
    fn prs_007_config_gate_rejects_unrepresented_content_in_other_formats() {
        for (format, text, first) in [
            (
                ConfigFormat::Toml,
                "used = true\napp = { \"a,b\".c = 1, \"a,b\".d = 2 }\n",
                2,
            ),
            (ConfigFormat::Xml, "<root>yes</root>\noutside\n", 2),
            (ConfigFormat::DotEnv, "USED=true # unrepresented tail\n", 1),
        ] {
            let (outcome, blocks) = run(format, text);
            assert!(
                matches!(
                    outcome.unwrap(),
                    ConfigOutcome::Fallback { missing: Some(missing), .. }
                        if missing.first == first && missing.count == 1
                ),
                "该格式应报告未被出块交代的源文：{format:?}"
            );
            assert!(blocks.is_empty(), "{format:?}");
        }
    }

    #[test]
    fn prs_007_config_gate_supplements_only_the_uncovered_part_of_a_line() {
        let text = "A=first # 未保存尾文\nB=second\nC=third\nD=fourth\nE=fifth\nF=sixth\n";
        let (outcome, blocks) = run(ConfigFormat::DotEnv, text);
        let (outcome, _) = parsed(outcome);
        assert_eq!(key_values(&blocks).len(), 6);
        assert_eq!(key_values(&blocks)[0].1, "first");
        assert_eq!(comments(&blocks), [(" # 未保存尾文".into(), 1)]);
        assert_eq!(blocks.len(), 8);
        assert_eq!(outcome.stats.omitted_blocks, 0);
        assert_eq!(outcome.stats.omitted_bytes, 0);
        assert_eq!(outcome.quality, [QualityFlag::PartialFailure]);
    }

    #[test]
    fn prs_007_config_named_empty_collections_keep_their_keys() {
        for (format, text) in [
            (
                ConfigFormat::Json,
                "{\"used\": true, \"array\": [], \"object\": {}}",
            ),
            (ConfigFormat::Yaml, "used: true\narray: []\nobject: {}\n"),
            (ConfigFormat::Toml, "used = true\narray = []\nobject = {}\n"),
        ] {
            let (outcome, blocks) = run(format, text);
            parsed(outcome);
            let pairs: Vec<_> = key_values(&blocks)
                .into_iter()
                .map(|kv| (kv.0, kv.1))
                .collect();
            assert_eq!(
                pairs,
                [
                    ("used".into(), "true".into()),
                    ("array".into(), "".into()),
                    ("object".into(), "".into())
                ],
                "{format:?}"
            );
        }

        let (outcome, blocks) = run(ConfigFormat::Toml, "used = true\n[unused]\n");
        parsed(outcome);
        let pairs: Vec<_> = key_values(&blocks)
            .into_iter()
            .map(|kv| (kv.0, kv.1))
            .collect();
        assert_eq!(
            pairs,
            [("used".into(), "true".into()), ("unused".into(), "".into())]
        );
    }

    #[test]
    fn prs_007_properties_coverage_preserves_crlf_continuations_and_escaped_backslashes() {
        let (outcome, blocks) = run(
            ConfigFormat::Properties,
            "path=C:\\\\\r\njoined=one,\\\r\n  two\\\\\r\nlast=ok\r\n",
        );
        let (outcome, _) = parsed(outcome);
        let values = key_values(&blocks);
        assert!(outcome.quality.is_empty());
        assert_eq!(
            values.iter().map(|v| v.1.as_str()).collect::<Vec<_>>(),
            ["C:\\", "one,two\\", "ok"]
        );
        assert_eq!((values[1].2, values[1].3), (2, 3));
    }

    #[test]
    fn prs_007_yaml_alias_coverage_preserves_the_source_name() {
        let (outcome, blocks) = run(
            ConfigFormat::Yaml,
            "first: &example value\nalias: *example\na: 1\nb: 2\nc: 3\nd: 4\n",
        );
        parsed(outcome);
        assert!(
            key_values(&blocks)
                .iter()
                .any(|v| v.0 == "alias" && v.1 == "*example")
        );
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_json_syntax_error_falls_back_without_output() {
        for bad in [
            "{\"a\":}",
            "{\"a\":1,}",
            "[1,2",
            "{\"a\" 1}",
            "tru",
            "01",
            "\"\\ud800\"",
            "\"\\udc00\"",
            "{\"a\":1} x",
            "",
            "  \n",
        ] {
            let (outcome, blocks) = run(ConfigFormat::Json, bad);
            assert_fallback(outcome, &blocks);
        }
    }

    // REQ: SBX-002
    #[test]
    fn sbx_002_json_deep_nesting_fails_beyond_64() {
        let ok = format!("{}{}", "[".repeat(64), "]".repeat(64));
        let (outcome, blocks) = run(ConfigFormat::Json, &ok);
        assert!(matches!(outcome.unwrap(), ConfigOutcome::Parsed(..)));
        assert!(blocks.is_empty(), "空数组的嵌套没有叶子");
        let too_deep = format!(
            "{}1{}",
            "[".repeat(CONFIG_MAX_DEPTH + 1),
            "]".repeat(CONFIG_MAX_DEPTH + 1)
        );
        let (outcome, blocks) = run(ConfigFormat::Json, &too_deep);
        assert_fallback(outcome, &blocks);
        // 64 层对象里放一个值：刚好不超；65 层才超
        let ok_obj = format!(
            "{{\"a\":{}1{}}}",
            "{\"a\":".repeat(CONFIG_MAX_DEPTH - 1),
            "}".repeat(CONFIG_MAX_DEPTH - 1)
        );
        let (outcome, blocks) = run(ConfigFormat::Json, &ok_obj);
        assert!(
            matches!(outcome.unwrap(), ConfigOutcome::Parsed(..)),
            "64 层：刚好不超"
        );
        assert_eq!(key_values(&blocks).len(), 1);
        let too_deep_obj = format!(
            "{{\"a\":{}1{}}}",
            "{\"a\":".repeat(CONFIG_MAX_DEPTH),
            "}".repeat(CONFIG_MAX_DEPTH)
        );
        let (outcome, blocks) = run(ConfigFormat::Json, &too_deep_obj);
        assert_fallback(outcome, &blocks);
        // 灾难性的深嵌套（十万个 `[`）也不 panic、不无界递归
        let bomb = "[".repeat(100_000);
        let (outcome, blocks) = run(ConfigFormat::Json, &bomb);
        assert_fallback(outcome, &blocks);
    }

    // REQ: SBX-005
    #[test]
    fn sbx_005_json_huge_scalar_and_key_are_truncated() {
        let value = "v".repeat(2 << 20);
        let text = format!("{{\"k\":\"{value}\"}}");
        let (outcome, blocks) = run(ConfigFormat::Json, &text);
        let (result, _) = parsed(outcome);
        assert!(result.quality.contains(&QualityFlag::Truncated));
        // 解析阶段截到 MAX_VALUE_BYTES；发射器再按单帧上限（1 MiB 的批）对半截
        let len = key_values(&blocks)[0].1.len();
        assert!(len > 0 && len <= common::MAX_VALUE_BYTES);
        // 超长键路径：截断并标 truncated
        let key = "k".repeat(20_000);
        let text = format!("{{\"{key}\":1}}");
        let (outcome, blocks) = run(ConfigFormat::Json, &text);
        let (result, _) = parsed(outcome);
        assert!(result.quality.contains(&QualityFlag::Truncated));
        assert!(key_values(&blocks)[0].0.len() <= common::MAX_KEY_BYTES);
    }

    // REQ: SBX-005
    #[test]
    fn sbx_005_json_millions_of_leaves_are_bounded_by_max_blocks() {
        // 10 万个叶子的数组，max_blocks 调到 1000：只攒 1000 块，其余略去并标 truncated
        let text = format!(
            "[{}]",
            (0..100_000)
                .map(|i| i.to_string())
                .collect::<Vec<_>>()
                .join(",")
        );
        let task = task_for(text.as_bytes());
        let mut task = task;
        task.limits.max_blocks = 1000;
        let mut sink = MemorySink {
            max_frame: limits().max_frame as usize,
            ..MemorySink::default()
        };
        let outcome = {
            let mut emitter = IrEmitter::new(&task.limits);
            let mut blocks = BlockEmitter::new(&mut emitter);
            let mut source = ChunkSource::new(text.as_bytes().to_vec());
            let outcome = parse(
                &mut source,
                TextEncoding::Utf8,
                ConfigFormat::Json,
                &mut blocks,
                &mut sink,
                &task,
            );
            emitter.finish(&mut sink).unwrap();
            outcome
        };
        let (result, _) = parsed(outcome);
        assert_eq!(result.stats.blocks, 1000);
        assert!(result.quality.contains(&QualityFlag::Truncated));
        assert_eq!(decode_blocks(&sink.frames).len(), 1000);
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_yaml_golden_paths_comments_and_chinese() {
        let text = "# 服务配置\nserver:\n  # 监听地址\n  host: \"0.0.0.0\"  # 行内\n  port: 8080\n  ports:\n    - 80\n    - 443\n数据库:\n  用户名: root\n  密码: 'p@ss'   # 被注释的口令见下\n# password: secret123\n";
        let (outcome, blocks) = run(ConfigFormat::Yaml, text);
        let (result, _) = parsed(outcome);
        let kv = key_values(&blocks);
        assert_eq!(
            kv.iter().map(|k| k.0.as_str()).collect::<Vec<_>>(),
            [
                "server.host",
                "server.port",
                "server.ports[0]",
                "server.ports[1]",
                "数据库.用户名",
                "数据库.密码"
            ]
        );
        assert_eq!(kv[0].1, "0.0.0.0");
        assert_eq!(kv[1].1, "8080");
        assert_eq!((kv[1].2, kv[1].3), (5, 5));
        assert_eq!(span_text(text, kv[1].4, kv[1].5), "8080");
        assert_eq!(kv[5].1, "p@ss");
        assert_eq!((kv[5].2, kv[5].3), (11, 11));
        let cm = comments(&blocks);
        assert_eq!(
            cm,
            vec![
                ("服务配置".into(), 1),
                ("监听地址".into(), 3),
                ("行内".into(), 4),
                ("被注释的口令见下".into(), 11),
                ("password: secret123".into(), 12)
            ]
        );
        assert_eq!(result.stats.blocks, 11);
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_yaml_block_scalars_flow_and_empty_values() {
        let text = "desc: |\n  第一行\n  第二行\nnote: >-\n  折叠\n  文本\nlist: [1, two, \"三\"]\nempty:\nnested:\n  a: {x: 1, y: 2}\n";
        let (outcome, blocks) = run(ConfigFormat::Yaml, text);
        parsed(outcome);
        let kv = key_values(&blocks);
        // 块标量的 span 从内容起，所以按位置排序后落在后面
        let by_key = |k: &str| {
            kv.iter()
                .find(|e| e.0 == k)
                .map(|e| e.1.clone())
                .unwrap_or_default()
        };
        assert_eq!(by_key("desc"), "第一行\n第二行\n");
        assert_eq!(by_key("note"), "折叠 文本");
        assert_eq!(by_key("empty"), "");
        assert_eq!(by_key("list[2]"), "三");
        assert_eq!(kv.len(), 8);
        // 注释扫描不把块标量里的 # 当注释
        let text = "a: |\n  # 不是注释\n  x\nb: \"c # d\" # 是注释\n";
        let (outcome, blocks) = run(ConfigFormat::Yaml, text);
        parsed(outcome);
        assert_eq!(comments(&blocks), vec![("是注释".into(), 4)]);
        assert_eq!(key_values(&blocks)[1].1, "c # d");
    }

    // REQ: PRS-007

    // REQ: PRS-007
    #[test]
    fn prs_007_yaml_syntax_error_falls_back() {
        for bad in [
            "a: [1, 2",
            "a: b: c",
            "a:\n- 1\n b: 2",
            "{",
            "x: 1\ny: {a: [1, 2]}\nz: ]",
            "a: 1\n  b: 2",
        ] {
            let (outcome, blocks) = run(ConfigFormat::Yaml, bad);
            assert_fallback(outcome, &blocks);
        }
    }

    // REQ: SBX-002
    #[test]
    fn sbx_002_yaml_deep_nesting_fails_beyond_64() {
        let deep = (0..CONFIG_MAX_DEPTH)
            .map(|i| format!("{}k{}:\n", "  ".repeat(i), i))
            .collect::<String>()
            + &format!("{}v: 1", " ".repeat(CONFIG_MAX_DEPTH * 2 + 2));
        let (outcome, blocks) = run(ConfigFormat::Yaml, &deep);
        assert_fallback(outcome, &blocks);
        // 流式嵌套炸弹
        let bomb = format!("a: {}1{}", "[".repeat(100_000), "]".repeat(100_000));
        let (outcome, blocks) = run(ConfigFormat::Yaml, &bomb);
        assert_fallback(outcome, &blocks);
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_toml_golden_paths_comments_and_chinese() {
        // TOML 的裸键只有 ASCII 字母数字与 `-`、`_`，中文键要加引号
        let text = "# 顶部注释\n\"标题\" = \"示例\"\n[server]\n# 服务\nhost = \"本地\"  # 行内注释\nport = 8080\n[[items]]\nname = \"甲\"\n[[items]]\nname = \"乙\"\n[db.auth]\nuser = 'root'\ntags = [1, 2]\npoint = { x = 1, y = 2 }\n";
        let (outcome, blocks) = run(ConfigFormat::Toml, text);
        let (result, _) = parsed(outcome);
        let kv = key_values(&blocks);
        assert_eq!(
            kv.iter().map(|k| k.0.as_str()).collect::<Vec<_>>(),
            [
                "标题",
                "server.host",
                "server.port",
                "items[0].name",
                "items[1].name",
                "db.auth.user",
                "db.auth.tags[0]",
                "db.auth.tags[1]",
                "db.auth.point.x",
                "db.auth.point.y"
            ]
        );
        assert_eq!(kv[1].1, "本地");
        assert_eq!((kv[1].2, kv[1].3), (5, 5));
        assert_eq!(span_text(text, kv[1].4, kv[1].5), "\"本地\"");
        assert_eq!(kv[2].1, "8080");
        assert_eq!(kv[3].1, "甲");
        assert_eq!(kv[5].1, "root");
        let cm = comments(&blocks);
        assert_eq!(
            cm,
            vec![
                ("顶部注释".into(), 1),
                ("服务".into(), 4),
                ("行内注释".into(), 5)
            ]
        );
        assert_eq!(result.stats.blocks, 13);
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_toml_syntax_error_falls_back() {
        for bad in [
            "a = ",
            "a = 1\na = 2",
            "[a\nb = 1",
            "a = \"unterminated",
            "= 1",
        ] {
            let (outcome, blocks) = run(ConfigFormat::Toml, bad);
            assert_fallback(outcome, &blocks);
        }
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_xml_golden_attributes_siblings_comments_and_externals() {
        let text = "<?xml version=\"1.0\"?>\n<!-- 数据库配置 -->\n<config version=\"1\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:schemaLocation=\"http://x http://example.com/x.xsd\">\n  <server host=\"127.0.0.1\" port=\"80\"/>\n  <item>甲</item>\n  <item>乙</item>\n  <note>a &amp; b &custom; &#20013;</note>\n</config>\n";
        let (outcome, blocks) = run(ConfigFormat::Xml, text);
        let (result, refs) = parsed(outcome);
        let kv = key_values(&blocks);
        assert_eq!(
            kv.iter().map(|k| k.0.as_str()).collect::<Vec<_>>(),
            [
                "config[0].@version",
                "config[0].@xmlns:xsi",
                "config[0].@xsi:schemaLocation",
                "config[0].server[0].@host",
                "config[0].server[0].@port",
                "config[0].server[0]",
                "config[0].item[0]",
                "config[0].item[1]",
                "config[0].note[0]"
            ]
        );
        assert_eq!(kv[3].1, "127.0.0.1");
        assert_eq!((kv[3].2, kv[3].3), (4, 4));
        assert_eq!(
            span_text(text, kv[3].4, kv[3].5),
            "<server host=\"127.0.0.1\" port=\"80\"/>"
        );
        assert_eq!(kv[5].1, "");
        assert_eq!(kv[6].1, "甲");
        assert_eq!((kv[6].2, kv[6].3), (5, 5));
        assert_eq!(span_text(text, kv[6].4, kv[6].5), "甲");
        assert_eq!(
            kv[8].1, "a & b &custom; 中",
            "预定义实体与字符引用解出，自定义实体原样保留"
        );
        assert_eq!(comments(&blocks), vec![(" 数据库配置 ".into(), 2)]);
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].target, "http://example.com/x.xsd");
        assert_eq!(result.stats.blocks, 10);
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_xml_doctype_and_stylesheet_are_external_refs() {
        let text = "<?xml version=\"1.0\"?>\n<?xml-stylesheet type=\"text/xsl\" href=\"style.xsl\"?>\n<!DOCTYPE config SYSTEM \"http://example.com/config.dtd\" [\n<!ENTITY x \"y\">\n]>\n<config>&x;</config>\n";
        let (outcome, blocks) = run(ConfigFormat::Xml, text);
        let (_, refs) = parsed(outcome);
        assert_eq!(key_values(&blocks)[0].1, "&x;", "内部 DTD 的实体也不展开");
        let targets = refs.iter().map(|r| r.target.as_str()).collect::<Vec<_>>();
        assert_eq!(targets, ["style.xsl", "http://example.com/config.dtd"]);
        // plist 的 DTD 记 remote_template
        let text = "<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict><key>用户</key><string>root</string><key>ports</key><array><integer>80</integer></array></dict></plist>\n";
        let (outcome, blocks) = run(ConfigFormat::PlistXml, text);
        let (_, refs) = parsed(outcome);
        assert_eq!(
            refs[0].kind,
            clairmap_contracts::ir::ExternalRefKind::RemoteTemplate
        );
        let kv = key_values(&blocks);
        assert_eq!(
            kv.iter().map(|k| k.0.as_str()).collect::<Vec<_>>(),
            [
                "plist[0].@version",
                "plist[0].dict[0].key[0]",
                "plist[0].dict[0].string[0]",
                "plist[0].dict[0].key[1]",
                "plist[0].dict[0].array[0].integer[0]"
            ]
        );
        assert_eq!(kv[2].1, "root");
        assert_eq!(kv[4].1, "80");
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_xml_malformed_falls_back() {
        for bad in [
            "<a>",
            "<a></b>",
            "<a><!-- x -- y --></a>",
            "<a>&#x110000;</a>",
            "text",
            "<a><![CDATA[unclosed",
        ] {
            let (outcome, blocks) = run(ConfigFormat::Xml, bad);
            assert_fallback(outcome, &blocks);
        }
    }

    // REQ: SBX-002
    #[test]
    fn sbx_002_xml_deep_nesting_fails_beyond_64() {
        let deep = format!(
            "{}{}",
            "<a>".repeat(CONFIG_MAX_DEPTH + 1),
            "</a>".repeat(CONFIG_MAX_DEPTH + 1)
        );
        let (outcome, blocks) = run(ConfigFormat::Xml, &deep);
        assert_fallback(outcome, &blocks);
        let ok = format!(
            "{}{}",
            "<a>".repeat(CONFIG_MAX_DEPTH),
            "</a>".repeat(CONFIG_MAX_DEPTH)
        );
        let (outcome, _) = run(ConfigFormat::Xml, &ok);
        assert!(matches!(outcome.unwrap(), ConfigOutcome::Parsed(..)));
        let bomb = "<a>".repeat(200_000);
        let (outcome, blocks) = run(ConfigFormat::Xml, &bomb);
        assert_fallback(outcome, &blocks);
    }

    // REQ: SBX-005
    #[test]
    fn sbx_005_xml_entity_bomb_and_huge_scalar_do_not_expand_or_panic() {
        // 实体炸弹的“引信”：内部 DTD 声明了嵌套实体，正文引用一次。不展开，所以正文只是 &bomb; 七个字符。
        let text = "<?xml version=\"1.0\"?><!DOCTYPE lolz [<!ENTITY lol \"lol\"><!ENTITY lol1 \"&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;\"><!ENTITY lol2 \"&lol1;&lol1;&lol1;&lol1;&lol1;&lol1;&lol1;&lol1;&lol1;&lol1;\">]><lolz>&lol2;</lolz>";
        let (outcome, blocks) = run(ConfigFormat::Xml, text);
        parsed(outcome);
        assert_eq!(key_values(&blocks)[0].1, "&lol2;");
        // 超大标量：截断到上限并标 truncated
        let text = format!("<a>{}</a>", "x".repeat(2 << 20));
        let (outcome, blocks) = run(ConfigFormat::Xml, &text);
        let (result, _) = parsed(outcome);
        assert!(result.quality.contains(&QualityFlag::Truncated));
        let len = key_values(&blocks)[0].1.len();
        assert!(len > 0 && len <= common::MAX_VALUE_BYTES);
        // 超长注释：截断
        let text = format!("<a><!--{}--></a>", "c".repeat(100_000));
        let (outcome, blocks) = run(ConfigFormat::Xml, &text);
        let (result, _) = parsed(outcome);
        assert!(result.quality.contains(&QualityFlag::Truncated));
        assert_eq!(comments(&blocks)[0].0.len(), common::MAX_COMMENT_BYTES);
    }

    // REQ: PRS-003

    #[test]
    fn prs_003_ini_golden_sections_comments_and_chinese() {
        let text = "; 全局注释\n# 井号注释\n名称 = 测试\n[database]\nhost = 127.0.0.1 ; 行内\nport: 5432\nuser = root\n[spring.datasource]\nurl = jdbc:mysql://localhost/db ; 注释\npassword = p@ss ; 值里有 # 不算注释\n";
        let (outcome, blocks) = run(ConfigFormat::Ini, text);
        let (result, _) = parsed(outcome);
        let kv = key_values(&blocks);
        assert_eq!(
            kv.iter().map(|k| k.0.as_str()).collect::<Vec<_>>(),
            [
                "名称",
                "database.host",
                "database.port",
                "database.user",
                "spring.datasource.url",
                "spring.datasource.password"
            ]
        );
        assert_eq!(kv[1].1, "127.0.0.1");
        assert_eq!((kv[1].2, kv[1].3), (5, 5));
        assert_eq!(span_text(text, kv[1].4, kv[1].5), "127.0.0.1");
        assert_eq!(
            kv[5].1, "p@ss",
            "空白后的 ; 是行内注释（规则），所以这里被去掉"
        );
        assert_eq!(kv[5].2, 10);
        assert_eq!(
            comments(&blocks),
            vec![
                ("全局注释".into(), 1),
                ("井号注释".into(), 2),
                ("; 行内".into(), 5),
                ("; 注释".into(), 9),
                ("; 值里有 # 不算注释".into(), 10),
            ]
        );
        assert_eq!(result.stats.blocks, 11);
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_ini_multibyte_whitespace_between_key_and_value_does_not_panic() {
        // 回归：空白分隔的 `key value` 里，分隔符是全角空格（U+3000，3 字节）或不换行空格（U+00A0，2 字节）时
        // 曾按 1 字节跳过，切进字符中间 panic
        let (outcome, blocks) = run(ConfigFormat::Ini, "名称\u{3000}测试\nkey\u{00A0}value\n");
        let (result, _) = parsed(outcome);
        assert_eq!(result.stats.blocks, 2);
        let kv = key_values(&blocks);
        assert_eq!((kv[0].0.as_str(), kv[0].1.as_str()), ("名称", "测试"));
        assert_eq!((kv[1].0.as_str(), kv[1].1.as_str()), ("key", "value"));
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_ini_without_keys_falls_back_continuation_joins() {
        // ini 的 `key value` 形式（空白分隔）也是合法的，所以真的没有分隔符的才算失败
        let (outcome, blocks) = run(ConfigFormat::Ini, "justtext\nanother\n\n");
        assert_fallback(outcome, &blocks);
        let (_, blocks) = run(ConfigFormat::Ini, "a = one \\\n  two\nb\n[sect]\nc=d\n");
        let kv = key_values(&blocks);
        assert_eq!(kv[0].1, "one two", "续行接上");
        assert_eq!(kv[1].0, "sect.c", "没有分隔符的行 b 不算键");
        // 值里紧贴的 # 不是注释
        let (_, blocks) = run(ConfigFormat::Ini, "color = #ff0000\n");
        assert_eq!(key_values(&blocks)[0].1, "#ff0000");
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_properties_golden_escapes_continuation_and_chinese() {
        // 按 java.util.Properties：第一个未转义的 `=`、`:` 或空白是分隔符，所以 `key with spaces = v` 的键是 `key`
        let text = "# 数据库\n! 感叹号注释\napp.name=示例\napp.url = https\\://localhost/db\napp.list = a,b,\\\n    c\napp.path=C\\\\dir\\\\文件\napp.unicode=\\u4e2d\\u6587\nempty.key\nkey with spaces = v\n";
        let (outcome, blocks) = run(ConfigFormat::Properties, text);
        let (result, _) = parsed(outcome);
        let kv = key_values(&blocks);
        assert_eq!(
            kv.iter().map(|k| k.0.as_str()).collect::<Vec<_>>(),
            [
                "app.name",
                "app.url",
                "app.list",
                "app.path",
                "app.unicode",
                "empty.key",
                "key"
            ]
        );
        assert_eq!(kv[0].1, "示例");
        assert_eq!((kv[0].2, kv[0].3), (3, 3));
        assert_eq!(span_text(text, kv[0].4, kv[0].5), "示例");
        assert_eq!(kv[1].1, "https://localhost/db");
        assert_eq!(kv[2].1, "a,b,c");
        assert_eq!((kv[2].2, kv[2].3), (5, 6));
        assert_eq!(kv[3].1, "C\\dir\\文件");
        assert_eq!(kv[4].1, "中文");
        assert_eq!(kv[5].1, "");
        assert_eq!(
            comments(&blocks),
            vec![("数据库".into(), 1), ("感叹号注释".into(), 2)]
        );
        assert_eq!(result.stats.blocks, 9);
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_properties_without_keys_falls_back() {
        let (outcome, blocks) = run(ConfigFormat::Properties, "# only a comment\n\n");
        assert_fallback(outcome, &blocks);
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_dotenv_golden_quotes_exports_comments_and_chinese() {
        let text = "# 环境变量\nexport APP_NAME=示例\nDB_HOST=127.0.0.1\nDB_URL=\"https://localhost/db?x=1\"\nDB_PASS='p@ss # not comment'\nMESSAGE=\"line1\\nline2\"\nEMPTY=\nURL=http://x/#fragment\n";
        let (outcome, blocks) = run(ConfigFormat::DotEnv, text);
        let (result, _) = parsed(outcome);
        let kv = key_values(&blocks);
        assert_eq!(
            kv.iter().map(|k| k.0.as_str()).collect::<Vec<_>>(),
            [
                "APP_NAME", "DB_HOST", "DB_URL", "DB_PASS", "MESSAGE", "EMPTY", "URL"
            ]
        );
        assert_eq!(kv[0].1, "示例");
        assert_eq!((kv[0].2, kv[0].3), (2, 2));
        assert_eq!(span_text(text, kv[0].4, kv[0].5), "示例");
        assert_eq!(kv[2].1, "https://localhost/db?x=1");
        assert_eq!(kv[3].1, "p@ss # not comment");
        assert_eq!(kv[4].1, "line1\nline2");
        assert_eq!(kv[5].1, "");
        assert_eq!(kv[6].1, "http://x/#fragment", "贴着值的 # 不是注释");
        assert_eq!(comments(&blocks), vec![("环境变量".into(), 1)]);
        assert_eq!(result.stats.blocks, 8);
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_dotenv_without_keys_falls_back() {
        let (outcome, blocks) = run(ConfigFormat::DotEnv, "# nothing here\n\n");
        assert_fallback(outcome, &blocks);
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_config_blocks_are_sorted_by_source_position_and_locators_are_monotonic() {
        let text = "a: 1\n# 注释\nb: 2\n";
        let (outcome, blocks) = run(ConfigFormat::Yaml, text);
        parsed(outcome);
        let starts: Vec<u32> = blocks
            .iter()
            .map(|b| b.locator.source_span.as_ref().map(|s| s.start).unwrap_or(0))
            .collect();
        assert!(starts.windows(2).all(|w| w[0] <= w[1]), "{starts:?}");
        assert!(matches!(blocks[1].kind, BlockKind::Paragraph));
        for block in &blocks {
            let loc: &Locator = &block.locator;
            assert!(
                loc.line_start.is_some() && loc.line_end.is_some() && loc.source_span.is_some()
            );
        }
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_config_oversized_input_falls_back() {
        let mut source = ChunkSource::new(vec![b'a'; common::MAX_DOCUMENT_BYTES + 1]);
        let task = task_for(&[]);
        let mut sink = MemorySink::default();
        let outcome = {
            let mut emitter = IrEmitter::new(&task.limits);
            let mut blocks = BlockEmitter::new(&mut emitter);
            parse(
                &mut source,
                TextEncoding::Utf8,
                ConfigFormat::Json,
                &mut blocks,
                &mut sink,
                &task,
            )
        };
        assert!(matches!(
            outcome.unwrap(),
            ConfigOutcome::Fallback { missing: None, .. }
        ));
    }

    // REQ: PRS-003
    // REQ: SBX-005
    #[test]
    fn prs_003_config_stops_reading_once_the_document_is_over_the_cap() {
        // 回归：超过 64 MiB 上限后曾把整份输入读完（1 GiB 的 .json 会读到取数配额用尽，内存随输入线性涨）；
        // 现在读满超出上限的那一块就退回，调用方另行从头流式按行组处理。
        struct CountingSource {
            data: Vec<u8>,
            pos: usize,
            chunk: usize,
            handed: usize,
        }
        impl Source for CountingSource {
            fn len(&self) -> u64 {
                self.data.len() as u64
            }
            fn pos(&self) -> u64 {
                self.pos as u64
            }
            fn prefix(&mut self, n: usize) -> Result<&[u8], SourceError> {
                Ok(&self.data[..n.min(self.data.len())])
            }
            fn next_chunk(&mut self) -> Result<&[u8], SourceError> {
                if self.pos >= self.data.len() {
                    return Ok(&[]);
                }
                let end = (self.pos + self.chunk).min(self.data.len());
                let chunk = &self.data[self.pos..end];
                self.pos = end;
                self.handed += chunk.len();
                Ok(chunk)
            }
            fn finished(&self) -> bool {
                self.pos >= self.data.len()
            }
            fn unread(&self) -> u64 {
                (self.data.len() - self.pos) as u64
            }
            fn digest_check(self) -> Option<bool> {
                Some(true)
            }
        }
        let chunk = 1 << 20;
        let total = common::MAX_DOCUMENT_BYTES + 4 * chunk;
        let mut source = CountingSource {
            data: vec![b'a'; total],
            pos: 0,
            chunk,
            handed: 0,
        };
        let task = task_for(&[]);
        let mut sink = MemorySink::default();
        let outcome = {
            let mut emitter = IrEmitter::new(&task.limits);
            let mut blocks = BlockEmitter::new(&mut emitter);
            parse(
                &mut source,
                TextEncoding::Utf8,
                ConfigFormat::Json,
                &mut blocks,
                &mut sink,
                &task,
            )
        };
        assert!(matches!(
            outcome.unwrap(),
            ConfigOutcome::Fallback { missing: None, .. }
        ));
        assert!(
            source.handed <= common::MAX_DOCUMENT_BYTES + chunk,
            "只读到超过上限的那一块：{} 字节",
            source.handed
        );
        assert!(source.handed < total, "没有把整份输入读完");
    }

    // REQ: ING-010
    #[test]
    fn ing_010_config_decodes_gb18030_and_utf16_inputs() {
        let gbk = vec![0xD6, 0xD0, 0xCE, 0xC4]; // “中文” 的 GBK 编码
        let decoded = common::decode(&gbk, TextEncoding::Gb18030);
        assert_eq!(decoded.text, "中文");
        assert!(!decoded.invalid);
        let utf16 = "a: 中文"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<u8>>();
        assert_eq!(
            common::decode(&utf16, TextEncoding::Utf16Le).text,
            "a: 中文"
        );
        let utf16be = "a: 中文"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect::<Vec<u8>>();
        assert_eq!(
            common::decode(&utf16be, TextEncoding::Utf16Be).text,
            "a: 中文"
        );
        let bad = common::decode(&[0xff, b'a'], TextEncoding::Utf8);
        assert_eq!(bad.text, "\u{FFFD}a");
        assert!(bad.invalid);
        // BOM 核对后去掉；没有 BOM 什么都不丢（与 clairmap.text 同一条路径）
        let bom = common::decode(b"\xEF\xBB\xBFa: 1", TextEncoding::Utf8);
        assert_eq!(bom.text, "a: 1");
        let nobom = common::decode(b"a: 1", TextEncoding::Utf8);
        assert_eq!(nobom.text, "a: 1");
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_config_blocks_never_carry_nul_or_control_noise() {
        let (_, blocks) = run(ConfigFormat::Json, "{\"k\":\"a\\u0000b\\u0007\"}");
        assert_eq!(
            key_values(&blocks)[0].1,
            "ab\u{7}",
            "NUL 由发射器去掉，其余控制字符原样保留（ir.md 第 7 节）"
        );
        let _ = DoneStatus::Ok;
    }
}
