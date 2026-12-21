//! 选解析器（ADR-0035 D51 第 4 点、D52 第 6、7 点）：扩展名提示加内容特征，决定 `text` 种类里哪个解析器处理、`detected` 写什么、
//! 是否与扩展名不符。纯函数，不做 I/O；输入是 `magic::sniff` 与 `encoding::detect` 的结果与扩展名提示。
//!
//! # 规则
//!
//! 1. 输入有魔数：族是“以后会有专门解析器的族” → [`Decision::Redirect`]（核心记 `unsupported`）；其余族 → `clairmap.strings`，
//!    `detected` 是族名，标 `unparsed_format`；
//! 2. 没有魔数、编码认不出（二进制）：`clairmap.strings`，`detected = unknown`；
//! 3. 文本：按扩展名提示选——
//!    - `csv` / `tsv` → `clairmap.table`；
//!    - json / yaml / yml / toml / xml / ini / properties / env / plist → `clairmap.config`；
//!    - 源代码扩展名（`plain::language_for_extension`）→ `clairmap.text`，`detected` 是语言名，块是 `code`；
//!    - 日志扩展名（`log`、`out`、`err`）→ `clairmap.text`，`detected = log`，行组 `paragraph`；
//!    - 笔记（提示 `md`）→ `clairmap.text`，`detected = md`；
//!    - 其余 → `clairmap.text`，`detected = text`；
//!    - `.conf`、`.cfg`、`.cnf`、没有扩展名：按内容特征（第一个非空白字符 `{` / `[` → json；`<` → xml / plist；
//!      行首 `key:` → yaml；`[section]` → ini；`key = value` → ini；否则文本），文本类之间不算不符（D52 第 7 点）。
//!      没有扩展名时再看是不是日志（`plain::looks_like_log`）：是 → `detected = log`。
//!    - 切片 5 轨道 K（D66 第 4、5 点）：`.conf` / `.cfg` / `.cnf` / 没有扩展名的文本先认 WireGuard
//!      （`[Interface]` / `[Peer]` 加 WireGuard 的键）与 ssh_config（`Host` 行加 OpenSSH 关键字），都不是再按配置格式；
//!      没有扩展名或 `.txt` 的文本里出现 PEM 块、PuTTY ppk、`known_hosts` / `authorized_keys` 行时交给 `clairmap.keys`。
//!    - `.conf` 在通用配置嗅探前核对 Redis 配置，符合专用指令特征时走 Redis 读法，仍记为 `ini`。
//!    - `.txt` 和没有扩展名的文本：专用格式、配置和日志优先，其余符合制表符表格特征的交给 `clairmap.table`，记为 `tsv`。
//! 4. `extension_mismatch`：声明的扩展名属于某个已知二进制族（`magic::extension_family`），而识别出的是另一个族 → 真；
//!    声明的是二进制族的扩展名而内容是文本（`.pdf` 实为文本）→ 真；文本类之间不算。
//!
//! # 内容特征怎么看
//!
//! 判定用的开头一段按识别出的编码解码（有损，只为看形状），取前 [`SNIFF_TEXT_BYTES`] 个字节。
//! 原有内容特征规则至多看 [`SNIFF_TEXT_LINES`] 行：
//!
//! - 第一个非空白字符 `{` → json；`[` 开头先区分 JSON 数组与方括号行；
//! - `<` 开头：前 1 KiB 里出现 `<plist` → plist，否则 xml；
//! - 非空、非注释的行里，`key: value` / `key:`（`:` 后是空白或行尾）占多数且没有 `=` → yaml；
//! - `[section]` 或多数行是 `key = value` → ini（properties / .env 只按扩展名）。两个分支判断键时都先去掉首尾空白。
//! - INI 嗅探核对前 60 个非空、非注释行：方括号日志行（`[…] 正文` 或方括号内以时间戳起头）达到半数时按文本处理，避免混合日志里的赋值行主导判定。
//!   `[…] ; …` 结合这段样本判定：有方括号时间标签或符合多行日志时间特征时计为日志，其余按带注释的节名处理。
//!   节名与键值行合计须过半且至少有一条键值行，键值支持等号、冒号和空白分隔，以认出一节一键的短 INI。
//! - TSV 和 Redis 证据不足时沿用原分流。两者都把 CR、LF、CRLF 作为换行。
//! - Redis 须在字节限额内取得整份配置，每个非空、非注释行都是参数形状合格的已知指令。
//!   单参数 `requirepass` 与另外两种不同的 Redis 专用指令相互印证，读时按第一个空白分开指令和值。
//! - TSV 只看前 60 个非空完整行，无制表符的整行注释不计。至少两行同宽、至少两列，同宽的行达到三分之二才算表格。
//! - 按引号外的制表符计算原始列宽，空单元格保留。至少一行须有两个非空单元格。
//! - 首列和补齐到最大行宽后的最右列都须有内容。短行末格仍在原列。
//! - TSV 核对日志也按 CR、LF、CRLF 分行。级别词与时间同现，或行首是方括号级别时，该行计为日志。日志行达到半数时沿用旧分流。
//! - TSV 探测中仅时间特征命中时，首行须给出同宽且不带时间的列名。纯文本兜底保留原日志判定。
//! - 指令名是至少含一个 ASCII 字母的标识符。两列里的单个记号、引号包住的单参数或以 `;` 收尾的参数计作指令。
//! - 多个 Tab 对齐的指令需要 ASCII 参数或分号结尾作佐证，避免把中间有空列的表也算成指令。
//! - 同名指令反复出现且多参数以 `;` 收尾时也计作指令行。指令行占多数则沿用旧分流。
//!
//! 改分流规则的，必须过这张表；新发现的误判先加进表。见 `prs_002_format_regression_cases`。

use std::collections::BTreeMap;

use clairmap_contracts::ir::TextEncoding;
use clairmap_contracts::worker::MagicFamily;

use super::config::{ConfigFormat, redis};
use super::parsers::TextParser;
use super::table::TableFormat;
use super::{connection, keys, magic, plain, table};

/// `detected` 的取值（D52 第 6 点）：文本类用格式名，二进制用魔数族名，认不出是 `unknown`。
pub(crate) mod detected {
    /// 纯文本。
    pub const TEXT: &str = "text";
    /// 日志。
    pub const LOG: &str = "log";
    /// 笔记与 Markdown。
    pub const MD: &str = "md";
    /// 认不出。
    pub const UNKNOWN: &str = "unknown";
}

/// 内容特征看的解码后文本长度与行数。
const SNIFF_TEXT_BYTES: usize = 64 * 1024;
const SNIFF_TEXT_LINES: usize = 200;
const STRUCTURED_SNIFF_LINES: usize = 60;

/// 分派的决定。
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Decision {
    /// 以 `redirect` 结束：识别出的族以后有专门解析器，本切片不做（核心记 `unsupported`）。
    Redirect(MagicFamily),
    /// 交给某个解析器。`detected` 进 `ir-head.format.detected`；`encoding` 为 `None` 表示二进制（字符串兜底）；
    /// `extension_mismatch` 进 `ir-head.format.extension_mismatch`；`fallback_text` 为真表示配置解析失败时按纯文本重来。
    Parse {
        parser: TextParser,
        detected: String,
        encoding: Option<TextEncoding>,
        extension_mismatch: bool,
        /// `parser` 为 `Config` 时的格式。
        format: Option<ConfigFormat>,
        /// `parser` 为 `Table` 时的格式。
        table: Option<TableFormat>,
    },
}

/// 分派。`head` 是输入开头至多 `SNIFF_BYTES` 个字节，`input_len` 是完整输入的字节数。
/// `hint` 是声明的扩展名（小写、不含点；笔记为 `md`）。
pub(crate) fn choose(head: &[u8], hint: Option<&str>, input_len: u64) -> Decision {
    let hint = hint.map(str::to_ascii_lowercase);
    let hint = hint.as_deref();

    // 1–2：有魔数
    if let Some(family) = magic::sniff(&head[..head.len().min(magic::SNIFF_LEN)]) {
        if magic::has_parser_later(family) {
            return Decision::Redirect(family);
        }
        // 切片 5：有专用解析器的二进制族（D66 第 7、9 点）。
        let parser = match family {
            MagicFamily::Evtx => Some(TextParser::Evtx),
            MagicFamily::Kdbx | MagicFamily::Pgp => Some(TextParser::Identify),
            MagicFamily::Jks => Some(TextParser::Keys),
            _ => None,
        };
        return Decision::Parse {
            parser: parser.unwrap_or(TextParser::Strings),
            detected: family_name(family).to_string(),
            encoding: None,
            extension_mismatch: magic::extension_mismatch(hint, Some(family)),
            format: None,
            table: None,
        };
    }

    // 3：没有魔数——文本还是二进制
    let binary_parser = hint.and_then(binary_named_parser);
    // 密钥文件的 BMPString 属性会集中出现偶数或奇数位的 NUL。先核对 PKCS#8 结构，再猜文本编码。
    let encoding = if matches!(binary_parser, Some((TextParser::Keys, _)))
        && keys::looks_like_pkcs8(head, input_len)
    {
        None
    } else {
        super::encoding::detect(head)
    };
    let Some(encoding) = encoding else {
        // 切片 5：声明成二进制密钥 / 事件日志扩展名而内容认不出时，仍交给对应的解析器（它们自己再判结构）。
        if let Some((parser, detected)) = binary_parser {
            return Decision::Parse {
                parser,
                detected: detected.to_string(),
                encoding: None,
                // 没有识别结果可比：不算不符
                extension_mismatch: false,
                format: None,
                table: None,
            };
        }
        return Decision::Parse {
            parser: TextParser::Strings,
            detected: detected::UNKNOWN.to_string(),
            encoding: None,
            // 没有识别结果可比（声明的是二进制族的扩展名而内容认不出）：不算不符
            extension_mismatch: false,
            format: None,
            table: None,
        };
    };
    let encoding = encoding.encoding;
    // 文本却声明成二进制族（`.pdf` 实为文本）：不符
    let extension_mismatch = magic::extension_mismatch(hint, None);
    let hint = hint.unwrap_or("");

    if let Some(table) = TableFormat::for_extension(hint) {
        return Decision::Parse {
            parser: TextParser::Table,
            detected: table.as_str().to_string(),
            encoding: Some(encoding),
            extension_mismatch,
            format: None,
            table: Some(table),
        };
    }
    if let Some(format) = ConfigFormat::for_extension(hint).or_else(|| appended_config_format(hint))
    {
        // `.ipynb` 在 clairmap.config 的 JSON 路径上按单元格分块（D66 第 10 点），detected 仍报它自己的名字
        let detected = if hint == "ipynb" {
            "ipynb"
        } else {
            format.as_str()
        };
        return Decision::Parse {
            parser: TextParser::Config,
            detected: detected.to_string(),
            encoding: Some(encoding),
            extension_mismatch,
            format: Some(format),
            table: None,
        };
    }
    // 切片 5：有专用解析器的文本扩展名（D66 第 3–6、8 点，D70 第 1 点）。
    if let Some((parser, detected)) = named_text_parser(hint) {
        return Decision::Parse {
            parser,
            detected: detected.to_string(),
            encoding: Some(encoding),
            extension_mismatch,
            format: None,
            table: None,
        };
    }
    // 切片 5 轨道 K：运维连接配置按内容认（D66 第 5 点）——WireGuard 与 ssh_config 先于 clairmap.config；
    // 没有扩展名或文本扩展名的 PEM / known_hosts / authorized_keys 交给 clairmap.keys（D66 第 4 点）。
    let mut sniffed_log = false;
    if matches!(hint, "" | "conf" | "cfg" | "cnf" | "txt" | "text") {
        let (decoded, complete) = decode_head_text(head, encoding);
        let feature_text = limit_feature_lines(&decoded);
        let whole_input = complete && input_len == head.len() as u64;
        if matches!(hint, "" | "conf" | "cfg" | "cnf") {
            if connection::looks_like_wireguard(feature_text) {
                return Decision::Parse {
                    parser: TextParser::Connection,
                    detected: "wireguard".to_string(),
                    encoding: Some(encoding),
                    extension_mismatch,
                    format: None,
                    table: None,
                };
            }
            if connection::looks_like_ssh_config(feature_text) {
                return Decision::Parse {
                    parser: TextParser::Connection,
                    detected: "ssh_config".to_string(),
                    encoding: Some(encoding),
                    extension_mismatch,
                    format: None,
                    table: None,
                };
            }
        }
        if matches!(hint, "" | "txt" | "text") && keys::looks_like_text(feature_text) {
            return Decision::Parse {
                parser: TextParser::Keys,
                detected: "keys".to_string(),
                encoding: Some(encoding),
                extension_mismatch,
                format: None,
                table: None,
            };
        }
        // Redis 指令的参数可能含等号或冒号，整份核对通过后才优先于通用配置。
        if matches!(hint, "" | "conf" | "cfg" | "cnf")
            && let Some(format) =
                (hint == "conf" && whole_input && redis::looks_like_conf(&decoded))
                    .then_some(ConfigFormat::Redis)
                    .or_else(|| smells_like_config(head, encoding))
        {
            return Decision::Parse {
                parser: TextParser::Config,
                detected: format.as_str().to_string(),
                encoding: Some(encoding),
                extension_mismatch,
                format: Some(format),
                table: None,
            };
        }
        if matches!(hint, "" | "txt") {
            sniffed_log = hint.is_empty() && plain::looks_like_log(feature_text);
            // .txt 的配置特征只用于排除表格，原有纯文本读法照常兜底。
            if looks_like_tsv(&decoded, whole_input)
                && (hint.is_empty() || smells_like_config(head, encoding).is_none())
            {
                return Decision::Parse {
                    parser: TextParser::Table,
                    detected: TableFormat::Tsv.as_str().to_string(),
                    encoding: Some(encoding),
                    extension_mismatch,
                    format: None,
                    table: Some(TableFormat::Tsv),
                };
            }
        }
    }
    // 源代码 / 日志 / 笔记 / 其余
    let detected = match hint {
        "log" | "out" | "err" => detected::LOG,
        "md" | "markdown" => detected::MD,
        "" if sniffed_log => detected::LOG,
        other => plain::language_for_extension(other).unwrap_or(detected::TEXT),
    };
    Decision::Parse {
        parser: TextParser::Text,
        detected: detected.to_string(),
        encoding: Some(encoding),
        extension_mismatch,
        format: None,
        table: None,
    }
}

/// 切片 5 附带（ADR-0036 D66 第 10 点，附录 B 的 P1 项）：开发工具导出与远程工具会话的扩展名，归到已有的配置形态。
///
/// Postman（`.postman_collection.json`）与 OpenAPI（`.json` / `.yaml`）本来就走 JSON / YAML；Terraform 的
/// `.tfstate` 是 JSON，`.tf` / `.tfvars` 是 HCL 文本（走 `clairmap.text`）。SecureCRT 的会话与 `MobaXterm.ini`
/// 本来就是 `.ini`，FinalShell 的连接文件是 `.json`。
fn appended_config_format(hint: &str) -> Option<ConfigFormat> {
    match hint {
        // Jupyter Notebook、HTTP Archive、Terraform 状态文件：JSON
        "ipynb" | "har" | "tfstate" => Some(ConfigFormat::Json),
        // Xshell 会话（.xsh）与 MobaXterm 会话（.mxtsessions）：ini
        "xsh" | "mxtsessions" => Some(ConfigFormat::Ini),
        // Navicat 连接导出：XML
        "ncx" => Some(ConfigFormat::Xml),
        _ => None,
    }
}

/// 文本扩展名 → 切片 5 的专用解析器与 `detected`。只在编码识别为文本之后调用（二进制扩展名见 [`binary_named_parser`]）。
/// `.conf` / `.cfg` 不在这里：它们按内容特征判（可能是 JSON、ini、yaml 或纯文本）。
fn named_text_parser(hint: &str) -> Option<(TextParser, &'static str)> {
    match hint {
        "html" | "htm" | "xhtml" => Some((TextParser::Html, "html")),
        "drawio" | "dio" => Some((TextParser::Drawio, "drawio")),
        "reg" => Some((TextParser::Reg, "reg")),
        "rdp" | "ovpn" | "ora" => Some((TextParser::Connection, "connection")),
        "mobileprovision" => Some((TextParser::Provision, "mobileprovision")),
        "pem" | "crt" | "cer" | "pub" | "ppk" | "p8" | "jks" | "jceks" | "key" | "csr" | "der"
        | "p12" | "pfx" => Some((TextParser::Keys, "keys")),
        // 装甲的 PGP 文本（内容其实是二进制包时也交给 clairmap.identify 自己判）
        "asc" => Some((TextParser::Identify, "pgp")),
        _ => None,
    }
}

/// 二进制扩展名 → 切片 5 的专用解析器与 `detected`：内容认不出编码（二进制）时仍交给它们。`.p12` / `.pfx` 是 PKCS#12
/// （DER），`.der` / `.p8` / `.crt` / `.cer` 常是 DER 的 ASN.1 结构，`.jks` / `.jceks` 是 Java 密钥库，`.evtx` 是事件日志，
/// `.mobileprovision` 常是二进制的 plist：各自的解析器自己判结构。
fn binary_named_parser(hint: &str) -> Option<(TextParser, &'static str)> {
    match hint {
        "jks" | "jceks" | "p12" | "pfx" | "der" | "p8" | "crt" | "cer" | "key" => {
            Some((TextParser::Keys, "keys"))
        }
        "evtx" => Some((TextParser::Evtx, "evtx")),
        // 二进制 PGP 包与 KeePass 数据库：魔数认不出的也交给 clairmap.identify 自己判结构
        "pgp" | "gpg" | "sig" | "asc" => Some((TextParser::Identify, "pgp")),
        "kdbx" => Some((TextParser::Identify, "kdbx")),
        // 描述文件（通常是二进制的 plist）：识别不出编码时仍交给 clairmap.provision。
        "mobileprovision" => Some((TextParser::Provision, "mobileprovision")),
        _ => None,
    }
}

/// 把开头一段按识别出的编码有损解码（去掉 BOM），取前 [`SNIFF_TEXT_BYTES`] 字节、[`SNIFF_TEXT_LINES`] 行，供内容特征判定。
fn head_text(head: &[u8], encoding: TextEncoding) -> String {
    let (mut text, _) = decode_head_text(head, encoding);
    text.truncate(limit_feature_lines(&text).len());
    text
}

/// 同时报告字节限额是否截掉了传入的前缀，供按完整行计数的嗅探使用。
fn decode_head_text(head: &[u8], encoding: TextEncoding) -> (String, bool) {
    let mut decoder = super::encoding::Decoder::new(super::encoding::Detected {
        encoding,
        bom: true,
    });
    let mut text = String::new();
    decoder.decode(
        &head[..head.len().min(super::encoding::SNIFF_BYTES)],
        true,
        &mut text,
    );
    let mut end = text.len().min(SNIFF_TEXT_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let complete = end == text.len() && head.len() <= super::encoding::SNIFF_BYTES;
    text.truncate(end);
    (text, complete)
}

/// 原有配置和专用格式嗅探只看前 200 个 LF 分隔行。
fn limit_feature_lines(text: &str) -> &str {
    text.match_indices('\n')
        .nth(SNIFF_TEXT_LINES - 1)
        .map_or(text, |(index, _)| &text[..=index])
}

fn complete_nonempty_lines(text: &str, complete: bool) -> impl Iterator<Item = &str> {
    super::lines_with_endings(text)
        .take_while(move |line| complete || line.ends_with(['\r', '\n']))
        .map(|line| line.trim_end_matches(['\r', '\n']))
        .filter(|line| !line.trim().is_empty())
        .take(STRUCTURED_SNIFF_LINES)
}

fn looks_like_tsv(text: &str, complete: bool) -> bool {
    fn cell_content(field: &str) -> &str {
        field
            .strip_prefix('"')
            .and_then(|quoted| quoted.strip_suffix('"'))
            .unwrap_or(field)
            .trim()
    }

    let rows: Vec<_> = complete_nonempty_lines(text, complete)
        .filter(|row| {
            row.contains('\t')
                || !["#", ";", "//", "--"]
                    .iter()
                    .any(|prefix| row.trim_start().starts_with(prefix))
        })
        .collect();
    let mut widths = Vec::new();
    let mut header_width = None;
    let mut first_has_content = false;
    let mut rightmost_content = 0;
    let mut has_separated_values = false;
    let mut log_lines = 0;
    let mut directive_lines = 0;
    let mut multi_argument_keys = BTreeMap::<String, usize>::new();
    for row in &rows {
        let Some(fields) = table::tsv_columns(row) else {
            return false;
        };
        if widths.is_empty()
            && fields
                .iter()
                .map(|field| cell_content(field))
                .all(|label| label.starts_with(char::is_alphabetic) && !field_has_timestamp(label))
        {
            header_width = Some(fields.len());
        }
        widths.push(fields.len());
        log_lines += usize::from(has_log_features(&fields));
        if fields.len() < 2 {
            continue;
        }
        let has_content = |field: &&str| !cell_content(field).is_empty();
        if let (Some(first), Some(last)) = (
            fields.iter().position(has_content),
            fields.iter().rposition(has_content),
        ) {
            first_has_content |= first == 0;
            rightmost_content = rightmost_content.max(last + 1);
            has_separated_values |= first < last;
        }
        match tabbed_directive_line(&fields) {
            Some(DirectiveShape::SingleValue) => directive_lines += 1,
            Some(DirectiveShape::MultipleArguments(key)) => {
                *multi_argument_keys
                    .entry(key.to_ascii_lowercase())
                    .or_default() += 1;
            }
            None => {}
        }
    }
    directive_lines += multi_argument_keys
        .values()
        .filter(|&&count| count >= 2)
        .sum::<usize>();
    widths.sort_unstable();
    if !first_has_content
        || !has_separated_values
        || widths.last() != Some(&rightmost_content)
        || log_lines * 2 >= widths.len()
        || directive_lines * 2 > widths.len()
    {
        return false;
    }
    // TSV 的宽度与两道日志证据共用 CR、LF、CRLF 切分出的完整行。
    let log = plain::looks_like_log(&rows.join("\n"));
    // 少数说明行或缺尾列的记录可以保留，但同宽的行至少要占三分之二。
    widths.chunk_by(|left, right| left == right).any(|same| {
        let width = same[0];
        width >= 2
            && same.len() >= 2
            && same.len() * 3 >= widths.len() * 2
            && (!log || header_width == Some(width))
    })
}

fn field_has_timestamp(field: &str) -> bool {
    field
        .split_ascii_whitespace()
        .any(|word| plain::line_has_stamp(word.as_bytes()))
}

fn has_log_features(fields: &[&str]) -> bool {
    fn level(word: &str) -> bool {
        [
            "TRACE", "DEBUG", "INFO", "WARN", "WARNING", "ERROR", "ERR", "FATAL", "NOTICE",
            "CRITICAL", "CRIT", "ALERT", "EMERG", "PANIC",
        ]
        .iter()
        .any(|label| word.eq_ignore_ascii_case(label))
    }

    if fields.first().is_some_and(|first| {
        first
            .trim()
            .strip_prefix('[')
            .and_then(|tag| tag.strip_suffix(']'))
            .is_some_and(level)
    }) {
        return true;
    }
    let has_level = fields
        .iter()
        .flat_map(|field| field.split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_')))
        .any(level);
    has_level && fields.iter().any(|field| field_has_timestamp(field))
}

enum DirectiveShape<'a> {
    SingleValue,
    MultipleArguments(&'a str),
}

fn tabbed_directive_line<'a>(fields: &[&'a str]) -> Option<DirectiveShape<'a>> {
    let (key, arguments) = fields.split_first()?;
    let key = key.trim();
    if !key.bytes().any(|byte| byte.is_ascii_alphabetic())
        || !key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
    {
        return None;
    }
    // 多个 Tab 可以用来对齐。只把非空单元格当成参数。
    let mut arguments = arguments
        .iter()
        .map(|value| value.trim())
        .filter(|value| !value.is_empty());
    let value = arguments.next()?;
    match arguments.next_back() {
        Some(last) if last.ends_with(';') => Some(DirectiveShape::MultipleArguments(key)),
        None if value.ends_with(';')
            || ((fields.len() == 2 || value.is_ascii())
                && (!value.contains(char::is_whitespace) || super::is_quoted_argument(value))) =>
        {
            Some(DirectiveShape::SingleValue)
        }
        _ => None,
    }
}

/// 内容特征：是哪种结构化配置格式；不像为 `None`（按纯文本）。规则见模块文档。
pub(crate) fn smells_like_config(head: &[u8], encoding: TextEncoding) -> Option<ConfigFormat> {
    fn brackets(line: &str) -> Option<(&str, &str)> {
        let (name, tail) = line.strip_prefix('[')?.split_once(']')?;
        Some((name.trim(), tail.trim()))
    }

    fn section_name(name: &str) -> bool {
        !name.is_empty() && !name.contains([',', '{', '}', '"', '[', '\\'])
    }

    fn clock_label(name: &str) -> bool {
        let bytes = name.as_bytes();
        // 跳过 YYYY-MM-DD、YYYY/MM/DD 或 Apache 的 DD/Mon/YYYY 日期前缀。
        let clock = if let Some((date, [b' ' | b'T' | b't', clock @ ..])) =
            bytes.split_at_checked(10)
            && matches!(date[4], b'-' | b'/')
            && date[4] == date[7]
            && date[..4]
                .iter()
                .chain(&date[5..7])
                .chain(&date[8..])
                .all(u8::is_ascii_digit)
        {
            clock
        } else if let Some((date, [b':', clock @ ..])) = bytes.split_at_checked(11)
            && date[2] == b'/'
            && date[6] == b'/'
            && date[3..6].iter().all(u8::is_ascii_alphabetic)
            && date[..2].iter().chain(&date[7..]).all(u8::is_ascii_digit)
        {
            clock
        } else {
            bytes
        };
        // 嗅探只看时分秒的形状，后面的毫秒和时区不影响识别。
        matches!(
            clock.trim_ascii_start(),
            [
                b'0'..=b'9',
                b'0'..=b'9',
                b':',
                b'0'..=b'9',
                b'0'..=b'9',
                b':',
                b'0'..=b'9',
                b'0'..=b'9',
                ..
            ]
        )
    }

    let text = head_text(head, encoding);
    let first = text.trim_start();
    if first.is_empty() {
        return None;
    }
    match first.as_bytes()[0] {
        b'{' => return Some(ConfigFormat::Json),
        b'[' => {
            // 单独的节名或带正文的方括号行，继续看整段。数组可以单独以 `[` 起行，也可以嵌套数组或对象。
            let line = first.lines().next().unwrap_or("");
            let bracketed_text = brackets(line).is_some_and(|(name, tail)| {
                section_name(name)
                    || clock_label(name)
                    || (!tail.is_empty() && !name.contains(['{', '"', '[']))
            });
            if !bracketed_text {
                return Some(ConfigFormat::Json);
            }
        }
        b'<' => {
            // 只在字符边界上取前 1 KiB 找 `<plist`（输入是多字节文本时 1024 可能落在字符中间）
            let mut upto = text.len().min(1024);
            while !text.is_char_boundary(upto) {
                upto -= 1;
            }
            let plist = text[..upto].contains("<plist");
            return Some(if plist {
                ConfigFormat::PlistXml
            } else {
                ConfigFormat::Xml
            });
        }
        _ => {}
    }
    // 行级特征：只看非空、非注释的行
    let mut colon = 0;
    let mut equals = 0;
    let mut section = 0;
    let mut section_keys = 0;
    let mut bracketed_log_lines = 0;
    let mut semicolon_lines = 0;
    let mut has_clock_label = false;
    let mut lines = 0;
    let candidates = text
        .lines()
        .map(str::trim)
        .filter(|line| {
            !line.is_empty()
                && !line.starts_with('#')
                && !line.starts_with("//")
                && !line.starts_with(';')
                && !line.starts_with("--")
        })
        .take(60);
    for line in candidates.clone() {
        lines += 1;
        if let Some((name, tail)) = brackets(line) {
            if clock_label(name) {
                has_clock_label = true;
                bracketed_log_lines += 1;
            } else if section_name(name) && tail.starts_with(';') {
                semicolon_lines += 1;
            } else if tail.is_empty() {
                section += usize::from(section_name(name));
            } else {
                bracketed_log_lines += 1;
            }
            continue;
        }
        // 有节名佐证时，采用 INI 解析器的宽松分隔方式。
        let ini_key_end = line
            .find(['=', ':'])
            .or_else(|| line.find(char::is_whitespace));
        if ini_key_end.is_some_and(|end| !line[..end].trim().is_empty()) {
            section_keys += 1;
        }
        let key_end = line.find(['=', ':']);
        let Some(key_end) = key_end else {
            continue;
        };
        let (key, sep, rest) = (
            line[..key_end].trim(),
            line.as_bytes()[key_end],
            &line[key_end + 1..],
        );
        let key_ok = !key.is_empty()
            && !key.contains(' ')
            && !key.starts_with('"')
            && !key.starts_with('\'');
        match sep {
            b'=' if key_ok => equals += 1,
            b':' if key_ok && (rest.is_empty() || rest.starts_with(char::is_whitespace)) => {
                colon += 1
            }
            _ => {}
        }
    }
    if semicolon_lines > 0 {
        if has_clock_label
            || super::plain::looks_like_log(&candidates.collect::<Vec<_>>().join("\n"))
        {
            bracketed_log_lines += semicolon_lines;
        } else {
            section += semicolon_lines;
        }
    }
    if lines == 0 || bracketed_log_lines * 2 >= lines {
        return None;
    }
    if (section > 0 && section_keys > 0 && (section + section_keys) * 2 > lines)
        || (equals * 2 >= lines && equals > colon)
    {
        return Some(ConfigFormat::Ini);
    }
    if colon * 2 >= lines {
        return Some(ConfigFormat::Yaml);
    }
    None
}

/// 魔数族的 `detected` 文本：`MagicFamily` 的序列化名（`seven_zip`、`pcapng` 等）。
pub(crate) fn family_name(family: MagicFamily) -> &'static str {
    match family {
        MagicFamily::Zip => "zip",
        MagicFamily::Ole => "ole",
        MagicFamily::Pdf => "pdf",
        MagicFamily::Rtf => "rtf",
        MagicFamily::Gzip => "gzip",
        MagicFamily::Bzip2 => "bzip2",
        MagicFamily::Xz => "xz",
        MagicFamily::SevenZip => "seven_zip",
        MagicFamily::Rar => "rar",
        MagicFamily::Tar => "tar",
        MagicFamily::Png => "png",
        MagicFamily::Jpeg => "jpeg",
        MagicFamily::Gif => "gif",
        MagicFamily::Bmp => "bmp",
        MagicFamily::Tiff => "tiff",
        MagicFamily::Webp => "webp",
        MagicFamily::Sqlite => "sqlite",
        MagicFamily::Pe => "pe",
        MagicFamily::Elf => "elf",
        MagicFamily::Pcap => "pcap",
        MagicFamily::Pcapng => "pcapng",
        MagicFamily::Text => detected::TEXT,
        // 切片 5 追加（ADR-0036 D60、D66、D70）
        MagicFamily::Docx => "docx",
        MagicFamily::Pptx => "pptx",
        MagicFamily::Odt => "odt",
        MagicFamily::Odp => "odp",
        MagicFamily::Doc => "doc",
        MagicFamily::Ppt => "ppt",
        MagicFamily::Vsd => "vsd",
        MagicFamily::EncryptedOffice => "encrypted_office",
        MagicFamily::Apk => "apk",
        MagicFamily::Aab => "aab",
        MagicFamily::Xapk => "xapk",
        MagicFamily::Ipa => "ipa",
        MagicFamily::Hap => "hap",
        MagicFamily::Wxapkg => "wxapkg",
        MagicFamily::Kdbx => "kdbx",
        MagicFamily::Evtx => "evtx",
        MagicFamily::Jks => "jks",
        MagicFamily::Pgp => "pgp",
        MagicFamily::Mdb => "mdb",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choose(head: &[u8], hint: Option<&str>) -> Decision {
        super::choose(head, hint, head.len() as u64)
    }

    fn parse_of(
        head: &[u8],
        hint: Option<&str>,
    ) -> (TextParser, String, Option<TextEncoding>, bool) {
        match choose(head, hint) {
            Decision::Parse {
                parser,
                detected,
                encoding,
                extension_mismatch,
                ..
            } => (parser, detected, encoding, extension_mismatch),
            other => panic!("不该是 {other:?}"),
        }
    }

    const REDIS_PADDED_VALUES: &[u8] =
        b"requirepass\tsample-a==\nmasterauth\tsample-b==\nappendonly\tyes";

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Reading {
        Text,
        Log,
        Tsv,
        Ini,
        Redis,
    }

    impl Reading {
        fn decision(self) -> (TextParser, &'static str, Option<ConfigFormat>) {
            match self {
                Self::Text => (TextParser::Text, "text", None),
                Self::Log => (TextParser::Text, "log", None),
                Self::Tsv => (TextParser::Table, "tsv", None),
                Self::Ini => (TextParser::Config, "ini", Some(ConfigFormat::Ini)),
                Self::Redis => (TextParser::Config, "ini", Some(ConfigFormat::Redis)),
            }
        }
    }

    #[derive(Clone, Copy)]
    enum IntentionalChange {
        TabularText,
        RedisConfig,
    }

    #[test]
    fn prs_002_format_regression_cases() {
        use IntentionalChange::{RedisConfig, TabularText};
        use Reading::{Ini, Log, Redis, Text, Tsv};

        let late_redis_prose = "requirepass sample-value\nmaxmemory 100mb\nappendonly yes\n"
            .to_owned()
            + &"# 说明\n".repeat(205)
            + "Late reference text.\n";
        let name_then_date = "姓名\t日期\n张三\t2026-10-17\n李四\t2026-10-18\n王五\t2026-10-19\n";
        let date_and_level = "日期\t级别\n2026-10-17\tINFO\n2026-10-18\tWARN\n2026-10-19\tDEBUG";
        let english_keys = b"cache.max\t256m\rqueue.mode\tasync\rqueue.limit\t32\r";
        let nginx = b"user\twww-data;\nworker_processes\tauto;\npid\t/run/nginx.pid;\n";
        let redis = b"requirepass\tsample-value\nmaxmemory\t100mb\nappendonly\tyes\n";

        let redis_probe = b"requirepass fabricated\nmaxmemory 100mb\nappendonly yes\n";
        let redis_at_limit = [
            redis_probe.as_slice(),
            b"#",
            &vec![b'x'; 65_536 - redis_probe.len() - 1],
        ]
        .concat();
        let redis_over_limit = [redis_at_limit.as_slice(), b"x"].concat();
        let mut redis_utf16 = vec![0xff, 0xfe];
        redis_utf16.extend("#   中文😀\r\n\r   requirepass\t  模拟😀:凭据==  \r\nmasterauth\tOtherOnly==\rappendonly yes\n".encode_utf16().flat_map(u16::to_le_bytes));

        type FormatCase<'a> = (
            &'a str,
            &'a [u8],
            Option<&'a str>,
            Reading,
            Reading,
            Option<IntentionalChange>,
        );
        // 用例、原始字节、后缀、main（1364be6d）的判法、预期判法、有意改变。
        // 两类已接受的文本兜底都与 main 一致。
        #[rustfmt::skip]
        let cases: &[FormatCase<'_>] = &[
            // A：证据不足沿用原分流，通用配置和明确后缀照常处理。
            ("传统 INI", b"[service]\r\nrequirepass = shown-in-docs\r\nmaxmemory = 100mb\r\nappendonly = yes\r\n", Some("conf"), Ini, Ini, None),
            ("无后缀配置优先", b"setting=one\tmore rows\noption=two\tmore rows\n", None, Ini, Ini, None),
            ("TXT 的配置形状否决 TSV", b"setting=one\tmore rows\noption=two\tmore rows\n", Some("txt"), Text, Text, None),
            ("英文键值显式 TSV", english_keys, Some("tsv"), Tsv, Tsv, None),
            // B：Redis 的整份核对、参数形状与通用配置嗅探的先后。
            ("三行英文说明", b"requirepass sets the login password\nmaxmemory limits memory usage\nappendonly controls the log\n", Some("conf"), Text, Text, None),
            ("单词夹在英文说明中", b"Field reference only.\nValues show defaults.\nNo passwords here.\nrequirepass optional\nmaxmemory 100mb\nappendonly yes\nEnd of reference.\n", Some("conf"), Text, Text, None),
            ("指令后混入说明", b"requirepass sample-value\r\nmaxmemory 100mb\r\nappendonly yes\r\nUsage notes only.\n", Some("conf"), Text, Text, None),
            ("注释之后仍核对末行", late_redis_prose.as_bytes(), Some("conf"), Text, Text, None),
            ("未知指令", b"requirepass sample-value\r\nmaxmemory 100mb\r\nappendonly yes\r\none_unknown yes\n", Some("conf"), Text, Text, None),
            ("错误 daemonize 值", b"requirepass sample-value\r\nmaxmemory 100mb\r\nappendonly yes\r\ndaemonize sometimes\n", Some("conf"), Text, Text, None),
            ("句子不是口令参数", b"requirepass sets the login password\nmaxmemory 100mb\nappendonly yes\n", Some("conf"), Text, Text, None),
            ("非大小参数", b"requirepass sample-value\nmaxmemory giant\nappendonly yes\n", Some("conf"), Text, Text, None),
            ("非布尔参数", b"requirepass sample-value\nmaxmemory 100mb\nappendonly sometimes\n", Some("conf"), Text, Text, None),
            ("非端口参数", b"requirepass sample-value\nmaxmemory 100mb\nappendonly yes\nport serves clients\n", Some("conf"), Text, Text, None),
            ("端口参数", b"requirepass sample-value\nmaxmemory 100mb\nappendonly yes\nport 6380\n", Some("conf"), Text, Redis, Some(RedisConfig)),
            ("单独的 requirepass", b"requirepass sample-value\n", Some("conf"), Text, Text, None),
            ("注释掉的 requirepass", b"# requirepass sample-value\nmaxmemory 128mb\nmaxmemory-policy allkeys-lru\n", Some("conf"), Text, Text, None),
            ("大小写与混合换行", "#   说明\r\n\r\n\tReQuIrEpAsS sample-value\rMAXMEMORY 100MB\n  APPENDONLY YES".as_bytes(), Some("conf"), Text, Redis, Some(RedisConfig)),
            ("仅 CR 换行", b"maxmemory 100mb\rappendonly yes\rrequirepass sample==", Some("conf"), Text, Redis, Some(RedisConfig)),
            ("值含冒号", b"maxmemory 100mb\nappendonly yes\nrequirepass sample:value\n", Some("conf"), Text, Redis, Some(RedisConfig)),
            ("值以等号结尾", b"maxmemory 100mb\nappendonly yes\nrequirepass sample==\n", Some("conf"), Text, Redis, Some(RedisConfig)),
            ("Tab 与多个尾等号", REDIS_PADDED_VALUES, Some("conf"), Ini, Redis, Some(RedisConfig)),
            ("缩进及混合换行的 Tab 口令", b"\tREQUIREPASS\talpha==\r\n  MaStErAuTh\t beta:gamma==\r APPENDONLY\tnO\n", Some("conf"), Ini, Redis, Some(RedisConfig)),
            // C：原始列宽包括空单元格，整张表的边缘至少各有一格有内容。
            ("空行分隔的缩进段落", "\t第一段。\n\n\t第二段。\n\n\t第三段。\n".as_bytes(), Some("txt"), Text, Text, None),
            ("缩进的竖线分隔文本", "\t甲|乙\n\t丙|丁\n".as_bytes(), Some("txt"), Text, Text, None),
            ("行尾 Tab 空白", "第一行\t \n第二行\t \n".as_bytes(), Some("txt"), Text, Text, None),
            ("末列间歇缺值", "账号\t姓名\t部门\nuser.one\t甲\t\nuser.two\t乙\t行政\nuser.three\t丙\t\n".as_bytes(), Some("txt"), Text, Tsv, Some(TabularText)),
            ("首列交替留空的层级表", "部门\t姓名\t状态\n研发\t甲\t在职\n\t乙\t在职\n\t丙\t在职\n行政\t丁\t离职\n\t戊\t在职\n".as_bytes(), Some("txt"), Text, Tsv, Some(TabularText)),
            ("首尾引号内的制表符", "\"甲\t乙\"\t值\t\"一\t二\"\r\"丙\t丁\"\t数\t\"三\t四\"\r".as_bytes(), Some("txt"), Text, Tsv, Some(TabularText)),
            ("全表首列空", "\t甲\t乙\r\n\t丙\t丁\r\n\t戊\t己\r\n".as_bytes(), Some("txt"), Text, Text, None),
            ("全表末列空，前面有标题", "目录\n甲\t乙\t \n丙\t丁\t\n戊\t己\t\n".as_bytes(), Some("txt"), Text, Text, None),
            ("首列是引号包住的空白", "\" \t \"\t甲\t乙\n\"\"\t丙\t丁\n".as_bytes(), Some("txt"), Text, Text, None),
            // D：日志的时间和级别可处于不同列，日期也可以出现在真实表格里。
            ("首列为方括号级别的短日志", b"[INFO]\tstarted\n[WARN]\tretry\n[ERROR]\tfailed", None, Text, Text, None),
            ("两行时间戳与级别", b"2026-10-17 10:00:00\tINFO\tstart\n2026-10-17 10:00:01\tWARN\tretry", Some("txt"), Text, Text, None),
            ("时间在第二列", b"INFO\t2026-10-17 10:00:00\tstarted\nWARN\t2026-10-17 10:00:01\tretry\nERROR\t2026-10-17 10:00:02\tfailed", None, Log, Log, None),
            ("主机名在第一列", b"node-a\t2026-10-17 10:00:00\tINFO\tstarted\nnode-b\t2026-10-17 10:00:01\tWARN\tretry\nnode-a\t2026-10-17 10:00:02\tERROR\tfailed", Some("txt"), Text, Text, None),
            ("时间在末列，级别大小写混合", b"started\t node-a\t [dEbUg] \t10:00:00\r\nretry\t node-b\t warning \t10:00:01\r\nstop\t node-c\t fatal \t10:00:02\r\n", Some("txt"), Text, Text, None),
            ("仅 CR 换行的短日志", b"start\t[trace]\t12:30:00\rretry\t eRrOr \t12:30:01\r", None, Text, Text, None),
            ("普通行也提供日志证据", "服务\t日期\t情况\n主机\t2026-10-17 10:00:00\tINFO started\n2026-10-17 10:00:01 ERROR failed".as_bytes(), Some("txt"), Text, Text, None),
            ("有标题的无级别审计日志", "设备审计记录\n2026-10-17 10:00:00\tnode-a\tlogin\n2026-10-17 10:00:01\tnode-b\tlogout\n2026-10-17 10:00:02\tnode-a\tlogin".as_bytes(), None, Log, Log, None),
            ("首行就是无级别日志记录", b"node-a 2026-10-17 10:00:00\tlogin\r\nnode-b 2026-10-17 10:00:01\tlogout\r\nnode-a 2026-10-17 10:00:02\tlogin", Some("txt"), Text, Text, None),
            ("时间为表格数据", "设备\t时间\t状态\r\n甲\t2026-10-17 10:00:00\t在线\r\n乙\t2026-10-17 10:00:01\t离线\r\n丙\t2026-10-17 10:00:02\t在线".as_bytes(), None, Log, Tsv, Some(TabularText)),
            ("姓名和日期", name_then_date.as_bytes(), Some("txt"), Text, Tsv, Some(TabularText)),
            ("无后缀姓名和日期", name_then_date.as_bytes(), None, Log, Tsv, Some(TabularText)),
            ("日期在首列", "日期\t姓名\r\n2026-10-17\t张三\r\n2026-10-18\t李四\r\n2026-10-19\t王五\r\n".as_bytes(), Some("txt"), Text, Tsv, Some(TabularText)),
            ("无后缀日期在首列", "日期\t姓名\n2026-10-17\t张三\n2026-10-18\t李四".as_bytes(), None, Log, Tsv, Some(TabularText)),
            ("有日期和级别的真表沿用旧分流", date_and_level.as_bytes(), Some("txt"), Text, Text, None),
            ("显式 TSV 的日期级别表", date_and_level.as_bytes(), Some("tsv"), Tsv, Tsv, None),
            // E：不看指令名清单或口令，只看两列指令与参数的形状。
            ("Tab 分隔的 nginx 指令", nginx, None, Text, Text, None),
            ("TXT 的 nginx 指令", nginx, Some("txt"), Text, Text, None),
            ("无后缀 Tab 分隔的 Redis 指令", redis, None, Text, Text, None),
            ("TXT 的 Redis 指令", redis, Some("txt"), Text, Text, None),
            ("CONF 的 Redis 指令", redis, Some("conf"), Text, Redis, Some(RedisConfig)),
            ("无口令的 Redis 指令", b"maxmemory\t100mb\nappendonly\tyes\nport\t6379", None, Text, Text, None),
            ("换一组 nginx 指令", b"client_max_body_size\t8m;\nsendfile\ton;\ntcp_nopush\ton;", Some("txt"), Text, Text, None),
            ("点、横杠、下划线和多记号分号", b"  Net.Scope_2\talpha beta ;\r\nretry-ms\t300\r\nLIMIT_3\t42", None, Text, Text, None),
            ("多数值还是单记号", "timeout\t 快速重试 \rpath-cache\t /srv/data/\rmax-jobs\t32".as_bytes(), Some("txt"), Text, Text, None),
            ("引号包住单个参数", b"cache.label\t\"edge gateway\"\r\ncache.path\t'/srv/shared cache'\r\ncache.mode\tasync", Some("txt"), Text, Text, None),
            ("英文键值表沿用旧分流", english_keys, Some("txt"), Text, Text, None),
            ("多词说明表", "名称\t说明\nnetwork\t本地 网络\nmode\t双机 运行".as_bytes(), None, Text, Tsv, Some(TabularText)),
            // 评审新增的输入，保留原始字节。
            ("首尾非空分布在不同行", "\t第一段。\n\n第二段。\t\n\n\t第三段。\n\n第四段。\t\n".as_bytes(), Some("txt"), Text, Text, None),
            ("末行引号未闭合", "账号\t部门\nuser.one\t财务\nuser.two\t\"未闭合\n".as_bytes(), Some("txt"), Text, Text, None),
            ("节名和带 Tab 的赋值", "[service]\r\nmode=sync\tdaily\r\nlimit=2\titems\r\n".as_bytes(), None, Ini, Ini, None),
            ("中间夹未知指令", "requirepass fabricated\none_unknown yes\r\nmaxmemory 100mb\nappendonly yes\n".as_bytes(), Some("conf"), Text, Text, None),
            ("最后一行是 include", "requirepass fabricated\nmaxmemory 100mb\nappendonly yes\ninclude extra.conf\n".as_bytes(), Some("conf"), Text, Text, None),
            ("刚好在字节限额内", redis_at_limit.as_slice(), Some("conf"), Text, Redis, Some(RedisConfig)),
            ("超过字节限额一个字节", redis_over_limit.as_slice(), Some("conf"), Text, Text, None),
            ("带 BOM 的混合换行 Redis", redis_utf16.as_slice(), Some("conf"), Ini, Redis, Some(RedisConfig)),
            ("中间列全空", "账号\t\t部门\ruser.one\t\t研发\r\nuser.two\t\t行政\n".as_bytes(), Some("txt"), Text, Tsv, Some(TabularText)),
            ("补齐后最右列全空", "甲\t乙\t\n丙\t丁\t\n戊\t己\n".as_bytes(), Some("txt"), Text, Text, None),
            ("引号圈住的中间空列", "姓名\t代号\t城市\r\n张三\t\"\"\t杭州\r李四\t\"\"\t苏州".as_bytes(), Some("txt"), Text, Tsv, Some(TabularText)),
            ("半数有级别，纯 LF", "2026-10-17 10:00:00\tINFO\tstarted\n2026-10-17 10:00:01\t-\tconnected\n2026-10-17 10:00:02\tWARN\tretry\n2026-10-17 10:00:03\t-\tclosed\n".as_bytes(), None, Log, Log, None),
            ("半数有级别，混合换行", "2026-10-17 10:00:00\tINFO\tstarted\r2026-10-17 10:00:01\t-\tconnected\r\n2026-10-17 10:00:02\tWARN\tretry\r2026-10-17 10:00:03\t-\tclosed\n".as_bytes(), None, Text, Text, None),
            ("半数有级别，另半是缩进续行", "2026-10-17 10:00:00\tINFO\tstarted\n\t\tfirst detail\n2026-10-17 10:00:02\tWARN\tretry\n\t\tsecond detail\n".as_bytes(), None, Text, Text, None),
            ("数字工号与姓名", "账号\t姓名\n100001\t甲\n100002\t乙\n100003\t丙\n".as_bytes(), Some("txt"), Text, Tsv, Some(TabularText)),
            ("重复指令含多个参数", "proxy_set_header\tHost\t$host;\nproxy_set_header\tX-Real-IP\t$remote_addr;\nproxy_set_header\tX-Forwarded-For\t$proxy_add_x_forwarded_for;\n".as_bytes(), None, Text, Text, None),
            ("多个 Tab 对齐指令", "maxmemory\t\t100mb\nappendonly\t\tyes\nport\t\t6379\n".as_bytes(), Some("txt"), Text, Text, None),
            ("纯数字序号与账号", "序号\t账号\n1\tuser.one\n2\tuser.two\n3\tuser.three\n".as_bytes(), Some("txt"), Text, Tsv, Some(TabularText)),
            // A：本轮补充的独立边界。
            ("隔行的空白与引号空串", "\t\"首项\"\r\"次项\"\t\"\"\r\n \t\"三项\"\n\"末项\"\t ".as_bytes(), Some("txt"), Text, Text, None),
            ("完整行后还有未闭合的多行引用", "对象\t归属\r\n甲\t研发\n乙\t\"未闭合\r尾文".as_bytes(), None, Text, Text, None),
            ("混合换行的节名和赋值", "[profile]\nmode=standby\tmanual\r\nretry=on\tqueued\n".as_bytes(), None, Ini, Ini, None),
            ("四行里只有两行宽度相同", "名字\t处室\r\n额外说明\n甲\t行政\r乙\t一组\t启用".as_bytes(), Some("txt"), Text, Text, None),
            ("三列只有单格且占位交错", "\t\t右一\r左二\t\t\r\n\t中三\t\n\t\t右四".as_bytes(), Some("txt"), Text, Text, None),
            // B：本轮补充的独立边界。
            ("大小写混用但出现未知指令", "\tREQUIREPASS  demo-value\rMaXmEmOrY  100MB\r\nlog_notice yes\nAPPENDONLY YES".as_bytes(), Some("conf"), Text, Text, None),
            ("分数不是 Redis 大小参数", "requirepass demo-value\r\nmaxmemory 1.5gb\rappendonly yes".as_bytes(), Some("conf"), Text, Text, None),
            ("带空格的单个引号参数", "REQUIREPASS  \"demo phrase\"\r\nAPPENDONLY no\nmaxmemory 100mb\rport\t65535".as_bytes(), Some("conf"), Text, Redis, Some(RedisConfig)),
            ("仅一类佐证重复出现", "requirepass demo-value\r\nAppendOnly yes\nAPPENDONLY no\rport 6379".as_bytes(), Some("conf"), Text, Text, None),
            ("超过端口数值范围", "requirepass sample:value\nmaxmemory 100mb\r\nappendonly no\rport 65536".as_bytes(), Some("conf"), Text, Text, None),
            // C：本轮补充的独立边界。
            ("短行末格无法填充第四列", "甲\t乙\t丙\t\"\"\r丁\t戊\t己\t\r\n庚\t辛\t壬\t　\n癸\t子\t丑".as_bytes(), Some("txt"), Text, Text, None),
            ("中间留空的数字工号表", "员工\t\t状态\n2501\t\t在职\r\n2502\t\t离职\r2503\t\t在职".as_bytes(), Some("txt"), Text, Tsv, Some(TabularText)),
            ("中间与两侧的空值分布不同", "部门\t\t姓名\n甲组\t\t张三\r\n\t留存\t李四\r乙组\t\t王五".as_bytes(), None, Text, Tsv, Some(TabularText)),
            ("仅表头填了最右列", "姓名\t城市\t备注\r\n甲\t杭州\t\r乙\t苏州".as_bytes(), Some("txt"), Text, Tsv, Some(TabularText)),
            ("唯一较宽的行尾只有空白", "甲\t乙\t丙\n丁\t戊\t己\r庚\t辛\t壬\r\n癸\t子\t丑\t".as_bytes(), Some("txt"), Text, Text, None),
            // D：本轮补充的独立边界。
            ("级别占半数且时间在末列", "node-a\tINFO\t12:00:01\rnode-b\t-\t12:00:02\r\nnode-a\t-\t12:00:03\rnode-b\tWaRn\t12:00:04\n".as_bytes(), None, Text, Text, None),
            ("前两列都较长的带级别日志", "listener-main-service-with-long-name\tstarted for node-main-east\t[ERROR] 12:01:01\r\nlistener-main-service-with-long-name\tfinished for node-main-west\tINFO 12:01:02".as_bytes(), Some("txt"), Text, Text, None),
            ("少数级别但无表头的时间记录", "12:00:01\tINFO\t启动\r12:00:02\t–\t就绪\r\n12:00:03\t–\t结束\n".as_bytes(), Some("txt"), Text, Text, None),
            ("同宽表头和少数级别词", "时间\t状态\t次数\r\n12:00:01\tINFO\t2\n12:00:02\t启用\t3\r12:00:03\t禁用\t1".as_bytes(), Some("txt"), Text, Tsv, Some(TabularText)),
            ("只有级别词而无时间", "状态\t姓名\t次数\nINFO\t张三\t2\r\nWARN\t李四\t3\rERROR\t王五\t1".as_bytes(), Some("txt"), Text, Tsv, Some(TabularText)),
            // E：本轮补充的独立边界。
            ("纯数字含分隔符的编号", "编号\t名称\r100.001\t甲\r\n100-002\t乙\n100003\t丙".as_bytes(), Some("txt"), Text, Tsv, Some(TabularText)),
            ("三列有分号但首列各不相同", "键\t单位\t名称\rtoken-a\t组甲\t说明一;\nitem-b\t组乙\t说明二;\r\njob-c\t组丙\t说明三;".as_bytes(), Some("txt"), Text, Tsv, Some(TabularText)),
            ("带分号的多参数指令跨大小写重复", "MAP_VALUE\targ-one\talpha;\rmap_value\targ-two\tbeta;\r\nMap_Value\targ-three\tgamma;\n".as_bytes(), None, Text, Text, None),
            ("空白对齐和单个引号参数", "cache-path\t \t\t \"/tmp/local data\"\rcache.size\t\t256m\r\nCACHE_MODE\t \tasync\n".as_bytes(), Some("txt"), Text, Text, None),
            ("重复首列且末列无分号的三列表", "编号\t位置\t状态\r\nsensor-1\t南区\t启用\rsensor-1\t北区\t停用\nsensor-1\t东区\t启用".as_bytes(), Some("txt"), Text, Tsv, Some(TabularText)),
        ];

        let mut failures = Vec::new();
        for &(case, input, hint, main, expected, change) in cases {
            let Decision::Parse {
                parser,
                detected,
                format,
                extension_mismatch,
                ..
            } = choose(input, hint)
            else {
                failures.push(format!("{case} 意外改派"));
                continue;
            };
            let actual = (parser, detected.as_str(), format);
            let original = main.decision();
            assert_eq!(expected != main, change.is_some(), "{case} 的变更标记");
            match change {
                Some(TabularText) => assert!(
                    matches!(hint, None | Some("txt"))
                        && matches!(main, Text | Log)
                        && expected == Tsv,
                    "{case} 须是按内容认出的 TSV"
                ),
                Some(RedisConfig) => assert!(
                    hint == Some("conf") && matches!(main, Text | Ini) && expected == Redis,
                    "{case} 须是 Redis 专用读法"
                ),
                None => {}
            }
            if extension_mismatch
                || actual != expected.decision()
                || (actual != original) != change.is_some()
            {
                failures.push(format!(
                    "{case}：main {original:?}，实际 {actual:?}，预期 {:?}，后缀不符 {extension_mismatch}",
                    expected.decision()
                ));
            }
        }
        assert!(failures.is_empty(), "分流不符：\n{}", failures.join("\n"));
    }

    #[test]
    fn prs_002_partial_conf_keeps_original_dispatch() {
        let config = b"requirepass sample-value\nmaxmemory 100mb\nappendonly yes\n";
        assert!(matches!(
            super::choose(config, Some("conf"), config.len() as u64 + 8),
            Decision::Parse {
                parser: TextParser::Text,
                ..
            }
        ));
    }

    #[test]
    fn prs_002_redis_precedes_general_config_for_padded_tab_values() {
        assert_eq!(
            smells_like_config(REDIS_PADDED_VALUES, TextEncoding::Utf8),
            Some(ConfigFormat::Ini)
        );
        assert!(matches!(
            choose(REDIS_PADDED_VALUES, Some("conf")),
            Decision::Parse {
                format: Some(ConfigFormat::Redis),
                ..
            }
        ));
        let ini = b"[service]\r\nrequirepass = shown-in-docs\r\nmaxmemory = 100mb\r\nappendonly = yes\r\n";
        assert!(matches!(
            choose(ini, Some("conf")),
            Decision::Parse {
                format: Some(ConfigFormat::Ini),
                ..
            }
        ));
    }

    #[test]
    fn prs_002_tabular_text_and_plain_text_are_dispatched_by_shape() {
        for (case, input, expected) in [
            ("两列短表", "甲\t乙\n丙\t丁", "tsv"),
            ("表头", "账号\t部门\n甲\t研发\n乙\t行政\n", "tsv"),
            ("夹注释", "甲\t乙\n丙\t丁\n# 说明\n; 说明\n// 说明\n", "tsv"),
            ("参差表", "a\tb\tc\n1\t2\t3\n4\t5", "tsv"),
            (
                "偶尔有制表符",
                "这是第一句。\n此处\t是缩进。\n这也是正文。",
                "text",
            ),
            ("引号内制表符", "\"甲\t乙\"\n\"丙\t丁\"\n", "text"),
            ("证据不足", "a\tb\n一行正文\nc\td\n另一行正文", "text"),
        ] {
            for hint in [Some("txt"), None] {
                let (parser, format, _, mismatch) = parse_of(input.as_bytes(), hint);
                assert_eq!(format, expected, "{case} {hint:?}");
                assert_eq!(
                    parser,
                    if expected == "tsv" {
                        TextParser::Table
                    } else {
                        TextParser::Text
                    }
                );
                assert!(!mismatch);
            }
        }

        let log = b"2026-10-17 10:00:00\tINFO\tstart\n2026-10-17 10:00:01\tINFO\twork\n2026-10-17 10:00:02\tINFO\tend\n";
        assert_eq!(parse_of(log, None).1, "log");
        assert_eq!(parse_of(log, Some("txt")).1, "text");

        let config = b"setting=one\tmore\noption=two\tmore\n";
        assert_eq!(parse_of(config, None).1, "ini");
        assert_eq!(parse_of(config, Some("txt")).1, "text");
    }

    #[test]
    fn prs_002_tabular_text_accepts_utf16_bom() {
        let sample = "账号\t部门\r\n甲\t研发";
        let mut le = vec![0xFF, 0xFE];
        le.extend(sample.encode_utf16().flat_map(u16::to_le_bytes));
        let mut be = vec![0xFE, 0xFF];
        be.extend(sample.encode_utf16().flat_map(u16::to_be_bytes));
        for (input, encoding) in [(le, TextEncoding::Utf16Le), (be, TextEncoding::Utf16Be)] {
            for hint in [None, Some("txt")] {
                assert_eq!(
                    parse_of(&input, hint),
                    (TextParser::Table, "tsv".into(), Some(encoding), false)
                );
            }
        }
    }

    #[test]
    fn prs_002_tabular_text_only_counts_complete_nonempty_head_lines() {
        let first = "甲\t乙\n丙\t丁".as_bytes();
        assert_eq!(parse_of(first, Some("txt")).1, "tsv");
        assert!(matches!(
            super::choose(first, Some("txt"), first.len() as u64 + 1),
            Decision::Parse {
                parser: TextParser::Text,
                ..
            }
        ));
        let truncated_by_bytes = format!("甲\t乙\n丙\t{}", "x".repeat(SNIFF_TEXT_BYTES));
        assert_eq!(
            parse_of(truncated_by_bytes.as_bytes(), Some("txt")).1,
            "text"
        );
        let late = "正文\n".repeat(60) + &"甲\t乙\n".repeat(120);
        assert_eq!(parse_of(late.as_bytes(), Some("txt")).1, "text");
    }

    #[test]
    fn prs_002_redis_conf_needs_active_requirepass_and_distinct_redis_directives() {
        let redis = b"# cache\nbind 127.0.0.1\nport 6380\nrequirepass sample-value\nmaxmemory 128mb\nmaxmemory-policy allkeys-lru\n";
        assert_eq!(parse_of(redis, Some("conf")).1, "ini");
        assert_eq!(parse_of(redis, Some("txt")).1, "text");
        assert_eq!(parse_of(redis, None).1, "text");

        for (case, input) in [
            ("单行", "requirepass sample-value\n"),
            (
                "注释",
                "# requirepass sample-value\nmaxmemory 128mb\nmaxmemory-policy allkeys-lru\n",
            ),
            (
                "通用和重复指令",
                "requirepass sample-value\nport 6380\nmaxmemory 128mb\nMAXMEMORY 256mb\n",
            ),
            (
                "nginx",
                "user www-data;\nworker_processes auto;\nserver {\nlisten 8080;\n}\n",
            ),
        ] {
            let (parser, detected, _, _) = parse_of(input.as_bytes(), Some("conf"));
            assert_eq!(parser, TextParser::Text, "{case}");
            assert_eq!(detected, "text", "{case}");
        }
    }

    // REQ: PRS-002
    #[test]
    fn prs_002_dispatch_by_magic_extension_and_content() {
        // 魔数：以后有专门解析器的族 → redirect
        assert_eq!(
            choose(b"%PDF-1.7\n", Some("pdf")),
            Decision::Redirect(MagicFamily::Pdf)
        );
        assert_eq!(
            choose(b"PK\x03\x04", Some("docx")),
            Decision::Redirect(MagicFamily::Zip)
        );
        // 魔数：没有专门解析器的族 → 字符串兜底，detected 是族名；声明成文本（.txt）而实为二进制族 → 扩展名不符
        let sqlite = choose(b"SQLite format 3\x00", Some("txt"));
        assert_eq!(
            sqlite,
            Decision::Parse {
                parser: TextParser::Strings,
                detected: "sqlite".into(),
                encoding: None,
                extension_mismatch: true,
                format: None,
                table: None,
            }
        );
        // 二进制认不出 → unknown
        let binary = [0xFF; 64];
        assert!(matches!(
            choose(&binary, None),
            Decision::Parse {
                parser: TextParser::Strings,
                detected: _,
                encoding: None,
                extension_mismatch: false,
                ..
            }
        ));
        // 文本：按扩展名
        let (parser, detected, encoding, _) = parse_of(b"hello\n", Some("txt"));
        assert_eq!((parser, detected.as_str()), (TextParser::Text, "text"));
        assert_eq!(encoding, Some(TextEncoding::Utf8));
        assert!(matches!(
            choose(b"a,b\n1,2\n", Some("csv")),
            Decision::Parse {
                parser: TextParser::Table,
                table: Some(TableFormat::Csv),
                ..
            }
        ));
        assert!(matches!(
            choose(b"{}", Some("json")),
            Decision::Parse {
                parser: TextParser::Config,
                format: Some(ConfigFormat::Json),
                detected,
                extension_mismatch: false,
                ..
            } if detected == "json"
        ));
        assert_eq!(detected::UNKNOWN, "unknown");
        assert_eq!(family_name(MagicFamily::SevenZip), "seven_zip");
    }

    // REQ: PRS-002
    #[test]
    fn prs_002_extension_mismatch_between_text_and_binary_families() {
        // `.pdf` 实为文本：不符；`.txt` 实为文本：不算；没有扩展名：不算
        let (_, _, _, mismatch) = parse_of(b"just text\n", Some("pdf"));
        assert!(mismatch);
        let (_, _, _, mismatch) = parse_of(b"just text\n", Some("txt"));
        assert!(!mismatch);
        let (_, _, _, mismatch) = parse_of(b"just text\n", None);
        assert!(!mismatch);
        // `.exe` 实为文本：不符；`.conf` 里是 JSON：按 JSON 解析，不标记
        let (parser, _, _, mismatch) = parse_of(b"just text\n", Some("exe"));
        assert!(mismatch && parser == TextParser::Text);
        let (parser, detected, _, mismatch) = parse_of(b"{\"a\": 1}\n", Some("conf"));
        assert_eq!(
            (parser, detected.as_str(), mismatch),
            (TextParser::Config, "json", false)
        );
        // 文本类之间不算不符：`.conf` 实为 yaml / csv 实为文本等
        let (_, _, _, mismatch) = parse_of(b"a: 1\n", Some("conf"));
        assert!(!mismatch);
    }

    // REQ: PRS-002
    #[test]
    fn prs_002_content_features_pick_config_format_for_conf_and_missing_extensions() {
        let cases: &[(&[u8], ConfigFormat)] = &[
            (b"{\n  \"name\": \"x\"\n}\n", ConfigFormat::Json),
            (b"[1, 2, 3]\n", ConfigFormat::Json),
            (b"[\n  [1],\n  [2]\n]\n", ConfigFormat::Json),
            (b"[main]\nkey = value\n", ConfigFormat::Ini),
            (b"[main]\nkey: value\n", ConfigFormat::Ini),
            (
                b"<?xml version=\"1.0\"?>\n<a b=\"c\"/>\n",
                ConfigFormat::Xml,
            ),
            (
                b"<?xml version=\"1.0\"?>\n<plist version=\"1.0\">\n<dict/>\n</plist>\n",
                ConfigFormat::PlistXml,
            ),
            (b"name: x\nitems:\n  - a\n  - b\n", ConfigFormat::Yaml),
            (b"server:\n  port: 8080\n  host: a\n", ConfigFormat::Yaml),
        ];
        for (head, format) in cases {
            for hint in [None, Some("conf"), Some("cfg"), Some("cnf")] {
                let (parser, detected, _, mismatch) = parse_of(head, hint);
                assert_eq!(
                    (parser, detected.as_str()),
                    (TextParser::Config, format.as_str()),
                    "{hint:?} {}",
                    String::from_utf8_lossy(head)
                );
                assert!(!mismatch);
            }
        }
        // 不像配置的：文本；文本类扩展名不做内容判定
        for head in [
            &b"hello world\nsecond line\n"[..],
            b"",
            b"a < b and c > d\n",
        ] {
            let (parser, detected, _, _) = parse_of(head, None);
            assert_eq!(
                (parser, detected.as_str()),
                (TextParser::Text, "text"),
                "{}",
                String::from_utf8_lossy(head)
            );
        }
        let (parser, detected, _, _) = parse_of(b"{\"a\": 1}\n", Some("txt"));
        assert_eq!(
            (parser, detected.as_str()),
            (TextParser::Text, "text"),
            "`.txt` 不做内容判定"
        );
        // 非 UTF-8 的开头也能看：GBK 的 ini
        let gbk_ini = b"[db]\r\npass = \xC3\xDC\xC2\xEB\r\n";
        let (parser, detected, encoding, _) = parse_of(gbk_ini, Some("conf"));
        assert_eq!((parser, detected.as_str()), (TextParser::Config, "ini"));
        assert_eq!(encoding, Some(TextEncoding::Gb18030));
    }

    #[test]
    fn prs_002_repository_ini_samples_keep_their_format() {
        let samples: &[(&[u8], &str)] = &[
            (
                include_bytes!("../../../../../testdata/corpus/finance-bank/配置/odbc/odbc.ini"),
                "ini",
            ),
            (
                include_bytes!(
                    "../../../../../testdata/corpus/insurance/影像系统/img-sync/sync.cfg"
                ),
                "cfg",
            ),
        ];
        for &(sample, extension) in samples {
            for hint in [None, Some(extension)] {
                let (parser, detected, _, _) = parse_of(sample, hint);
                assert_eq!((parser, detected.as_str()), (TextParser::Config, "ini"));
            }
        }
    }

    #[test]
    fn prs_002_conf_accepts_whitespace_around_key_value_separator() {
        let cases: &[(&[u8], &str)] = &[
            (b"secret = example\n", "ini"),
            (b"secret \t=\t example\n", "ini"),
            (b"secret=example\n", "ini"),
            (
                b"client example {\n  ipaddr = 192.0.2.1\n\tsecret = example\n}\n",
                "ini",
            ),
            (b"name : example\nport : 8080\n", "yaml"),
        ];
        for (head, expected) in cases {
            for hint in [None, Some("conf"), Some("cfg"), Some("cnf")] {
                let (parser, detected, _, _) = parse_of(head, hint);
                assert_eq!((parser, detected.as_str()), (TextParser::Config, *expected));
            }
        }
    }

    #[test]
    fn prs_002_conf_still_detects_non_key_value_blocks_as_text() {
        for head in [
            &b"server {\n    listen 8080;\n    server_name example.test;\n}\n"[..],
            b"two words = example\ntwo words : example\n",
        ] {
            let (parser, detected, _, _) = parse_of(head, Some("conf"));
            assert_eq!((parser, detected.as_str()), (TextParser::Text, "text"));
        }
    }

    // REQ: PRS-002
    #[test]
    fn prs_002_content_probe_never_splits_a_multibyte_character() {
        // 回归：内容嗅探取前 1 KiB 找 `<plist` 时曾按固定字节数切，第 1024 字节落在“中”的中间就 panic。
        // `<a>` 3 字节 + 340 个“中”（1020 字节）：字符边界在 3 + 3k，1024 不是边界
        let mut html = String::from("<a>");
        html.push_str(&"中".repeat(400));
        assert!(!html.is_char_boundary(1024), "前提：1024 落在字符中间");
        let (parser, detected, _, _) = parse_of(html.as_bytes(), None);
        assert_eq!((parser, detected.as_str()), (TextParser::Config, "xml"));
        // plist 同样：`<plist >` 8 字节 + 400 个“中”，1024 落在字符中间
        let mut plist = String::from("<plist >");
        plist.push_str(&"中".repeat(400));
        assert!(!plist.is_char_boundary(1024), "前提：1024 落在字符中间");
        let (parser, detected, _, _) = parse_of(plist.as_bytes(), Some("conf"));
        assert_eq!((parser, detected.as_str()), (TextParser::Config, "plist"));
    }

    // REQ: PRS-002
    #[test]
    fn prs_002_log_lines_without_extension_are_detected_as_log() {
        let log = b"2026-12-02 10:00:00 INFO started\n2026-12-02 10:00:01 WARN x\n2026-12-02 10:00:02 ERROR y\n";
        let (parser, detected, _, _) = parse_of(log, None);
        assert_eq!((parser, detected.as_str()), (TextParser::Text, "log"));
        let (parser, detected, _, _) = parse_of(b"first\nsecond\n", Some("log"));
        assert_eq!(
            (parser, detected.as_str()),
            (TextParser::Text, "log"),
            "`log` 扩展名不看内容"
        );
        let (parser, detected, _, _) = parse_of(b"first\nsecond\n", Some("txt"));
        assert_eq!((parser, detected.as_str()), (TextParser::Text, "text"));
        let (parser, detected, _, _) = parse_of(b"fn main() {}\n", Some("rs"));
        assert_eq!((parser, detected.as_str()), (TextParser::Text, "rust"));
        let md = "# 标题\n".as_bytes();
        let (parser, detected, _, _) = parse_of(md, Some("md"));
        assert_eq!((parser, detected.as_str()), (TextParser::Text, "md"));
    }

    #[test]
    fn prs_002_bracketed_log_lines_do_not_trigger_ini_sniffing() {
        let cases = [
            (
                "夹杂一条节名形状",
                "导出操作记录\n[2026-10-17 08:00:00] 开始\n[状态]\n[2026-10-17 08:00:01] user=example\n[2026-10-17 08:00:02] 结束\n",
                "log",
            ),
            (
                "首行带正文",
                "[标签] 开始\n[状态]\n[标记]\n[标签] user=example\n[标签] 结束\n",
                "text",
            ),
            (
                "首行是节名形状",
                "[状态]\n[标签] 开始\n[标签] value=one [另一个标签]\n[标签] 继续\n[标签] 结束\n",
                "text",
            ),
        ];
        for (name, input, expected) in cases {
            for hint in [None, Some("conf"), Some("cfg"), Some("cnf")] {
                let (parser, detected, _, _) = parse_of(input.as_bytes(), hint);
                let expected = if hint.is_none() { expected } else { "text" };
                assert_eq!(
                    (parser, detected.as_str()),
                    (TextParser::Text, expected),
                    "{name}，扩展名 {hint:?}"
                );
            }
        }
    }

    #[test]
    fn prs_002_mixed_logs_keep_all_lines_under_both_ini_rules() {
        use crate::kinds::text::tests::{run_fake, task_for};

        for (hint, input, format) in [
            (
                None,
                "[10:00:00] start\n[10:00:01]\n[10:00:02] end\n[10:00:03]\nstatus=ok\n",
                "log",
            ),
            (
                Some("conf"),
                "[10:00:00] start\nstep=1\n[10:00:01] end\nstep=2\n",
                "text",
            ),
        ] {
            let task = task_for(input.as_bytes(), hint);
            let (head, _, blocks) = run_fake(input.as_bytes(), &task, 0);
            let head = head.expect("ir-head");
            let body: String = blocks.iter().map(|block| block.text.as_str()).collect();
            assert_eq!(
                body, input,
                "混合日志应保留所有行，扩展名 {hint:?}，识别为 {}",
                head.format.detected
            );
            assert_eq!(head.format.detected, format, "{hint:?}");
        }
    }

    #[test]
    fn prs_002_short_ini_retains_its_section_key_path() {
        use crate::kinds::text::tests::{run_fake, task_for};
        use clairmap_contracts::ir::BlockKind;

        for (hint, line, key) in [
            ("cfg", "port 5432", "db.port"),
            ("cnf", "port:5432", "db.port"),
            ("conf", "Server Name=demo", "db.Server Name"),
        ] {
            let input = format!("[db]\n{line}\n");
            let task = task_for(input.as_bytes(), Some(hint));
            let (head, _, blocks) = run_fake(input.as_bytes(), &task, 0);
            assert_eq!(head.expect("ir-head").format.detected, "ini", ".{hint}");
            assert!(
                blocks.iter().any(|block| matches!(
                    &block.kind,
                    BlockKind::KeyValue { key: found } if found == key
                )),
                ".{hint} 应保留键 {key}"
            );
        }
    }

    #[test]
    fn prs_002_timestamp_labels_with_dates_fractions_and_zones_stay_in_the_log() {
        use crate::kinds::text::tests::{run_fake, task_for};

        for timestamp in [
            "2026-10-17 10:00:01",
            "2026/10/17 10:00:01.123",
            "2026-10-17 10:00:01,123",
            "2026-10-17 10:00:01 +0800",
            "2026-10-17 10:00:01 UTC",
            "2026-10-17T10:00:01.123Z",
            "2026-10-17T10:00:01.123+08:00",
            "17/Oct/2026:10:00:01 +0800",
            "10:00:01.123",
            "10:00:01Z",
        ] {
            for (hint, input) in [
                (
                    None,
                    format!(
                        "[{timestamp}] start\n[{timestamp}]\n[{timestamp}] end\n[{timestamp}]\nstatus=ok"
                    ),
                ),
                (
                    Some("conf"),
                    format!("[{timestamp}]\nstep=1\n[{timestamp}] ; end\nstep=2"),
                ),
            ] {
                let task = task_for(input.as_bytes(), hint);
                let (head, _, blocks) = run_fake(input.as_bytes(), &task, 0);
                let expected = if hint.is_none() { "log" } else { "text" };
                let body: String = blocks.iter().map(|block| block.text.as_str()).collect();
                assert_eq!(
                    (
                        head.expect("ir-head").format.detected.as_str(),
                        body.as_str()
                    ),
                    (expected, input.as_str()),
                    "{timestamp}，扩展名 {hint:?}"
                );
            }
        }
    }

    #[test]
    fn prs_002_ini_section_with_inline_comment_keeps_tail_and_key_path() {
        use crate::kinds::text::tests::{run_fake, task_for};
        use clairmap_contracts::ir::BlockKind;

        let input = b"# demo\n[db] ; note\nport=5432";
        for hint in [Some("cfg"), Some("conf"), Some("cnf"), None] {
            let task = task_for(input, hint);
            let (head, _, blocks) = run_fake(input, &task, 0);
            assert_eq!(head.expect("ir-head").format.detected, "ini", "{hint:?}");
            assert!(
                blocks
                    .iter()
                    .any(|block| matches!(block.kind, BlockKind::Paragraph)
                        && block.text == "; note"
                        && block.locator.line_start == Some(2)),
                "{hint:?} 应保留节名尾文"
            );
            assert!(
                blocks.iter().any(
                    |block| matches!(&block.kind, BlockKind::KeyValue { key } if key == "db.port")
                        && block.text == "5432"
                ),
                "{hint:?} 应保留 db.port"
            );
        }
    }

    #[test]
    fn prs_002_ini_probe_checks_sixty_effective_lines() {
        let mut input = "[日志] 运行\n# 注释\nstep=1\n; 注释\n".repeat(29);
        input.push_str("// 注释\nstep=2\n");
        assert_eq!(
            smells_like_config(input.as_bytes(), TextEncoding::Utf8),
            Some(ConfigFormat::Ini),
            "第 59 个有效行：等号行过半"
        );
        input.push_str("-- 注释\n[日志] 完成\n");
        assert_eq!(
            smells_like_config(input.as_bytes(), TextEncoding::Utf8),
            None,
            "第 60 个有效行：方括号正文恰好半数"
        );
        input.push_str("step=3\n");
        assert_eq!(
            smells_like_config(input.as_bytes(), TextEncoding::Utf8),
            None,
            "第 61 个有效行不能改变结果"
        );
    }

    #[test]
    fn prs_002_single_scalar_json_arrays_are_not_ini_sections() {
        use crate::kinds::text::tests::{run_fake, task_for};
        use clairmap_contracts::ir::BlockKind;

        for (input, value) in [("[1]", "1"), ("[true]", "true")] {
            for hint in [None, Some("conf")] {
                assert_ne!(parse_of(input.as_bytes(), hint).1, "ini");
            }
            let task = task_for(input.as_bytes(), Some("json"));
            let (head, _, blocks) = run_fake(input.as_bytes(), &task, 0);
            assert_eq!(head.expect("ir-head").format.detected, "json");
            assert_eq!(blocks.len(), 1);
            assert!(matches!(&blocks[0].kind, BlockKind::KeyValue { key } if key == "[0]"));
            assert_eq!(blocks[0].text, value);
        }
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_appendix_b_remote_sessions_reach_config_parsers_with_key_paths() {
        use clairmap_contracts::ir::BlockKind;
        use clairmap_contracts::worker::DoneStatus;

        use crate::kinds::text::tests::{run_fake, task_for};

        // Xshell（ini）、MobaXterm（ini）、Navicat（xml）各一份，断定键路径确实产出
        let cases: Vec<(&str, &str, &str)> = vec![
            (
                "xsh",
                "[CONNECTION]\nHost=10.0.0.1\nPort=22\n[CONNECTION:AUTHENTICATION]\nUserName=root\n",
                "CONNECTION.Host",
            ),
            ("mxtsessions", "[Sessions]\n0=root@10.0.0.2\n", "Sessions.0"),
            (
                "ncx",
                "<Connections><Connection name=\"a\"><Host>10.0.0.3</Host><Port>3306</Port></Connection></Connections>",
                "Connections[0].Connection[0].Host[0]",
            ),
        ];
        for (hint, input, key) in cases {
            let task = task_for(input.as_bytes(), Some(hint));
            let (head, done, blocks) = run_fake(input.as_bytes(), &task, 0);
            let head = head.expect("ir-head");
            assert_eq!(head.parser.id, "clairmap.config", "{hint}");
            assert_eq!(done.status, DoneStatus::Ok, "{hint}");
            let found = blocks
                .iter()
                .any(|block| matches!(&block.kind, BlockKind::KeyValue { key: k } if k == key));
            assert!(found, "{hint}: 没有键 {key}，块 {:?}", blocks.len());
        }
        // SecureCRT（.ini）与 MobaXterm.ini、FinalShell（.json）走已有扩展名
        for (hint, input, key) in [
            ("ini", "[SSH2]\nHostname=10.0.0.4\n", "SSH2.Hostname"),
            ("json", "{\"host\":\"10.0.0.5\",\"port\":22}", "host"),
        ] {
            let task = task_for(input.as_bytes(), Some(hint));
            let (_, done, blocks) = run_fake(input.as_bytes(), &task, 0);
            assert_eq!(done.status, DoneStatus::Ok, "{hint}");
            assert!(
                blocks.iter().any(|block| matches!(
                    &block.kind,
                    BlockKind::KeyValue { key: k } if k == key
                )),
                "{hint}"
            );
        }
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_appendix_b_har_and_terraform_state_are_json_and_hcl_is_text() {
        // har、tfstate：clairmap.config 的 JSON 路径
        for (hint, input) in [
            ("har", "{\"log\":{\"version\":\"1.2\",\"entries\":[]}}"),
            ("tfstate", "{\"version\":4,\"resources\":[]}"),
        ] {
            let (parser, detected, encoding, _) = parse_of(input.as_bytes(), Some(hint));
            assert_eq!(
                (parser, detected.as_str()),
                (TextParser::Config, "json"),
                "{hint}"
            );
            assert_eq!(encoding, Some(TextEncoding::Utf8), "{hint}");
        }
        // Postman 与 OpenAPI 走已有扩展名
        let postman = "{\"info\":{\"name\":\"x\"},\"item\":[]}";
        let (parser, detected, _, _) = parse_of(postman.as_bytes(), Some("json"));
        assert_eq!((parser, detected.as_str()), (TextParser::Config, "json"));
        let openapi = "openapi: 3.0.0\npaths: {}\n";
        let (parser, detected, _, _) = parse_of(openapi.as_bytes(), Some("yaml"));
        assert_eq!((parser, detected.as_str()), (TextParser::Config, "yaml"));
        // Terraform 的 .tf / .tfvars 是 HCL 文本：走 clairmap.text，不按配置解析
        for hint in ["tf", "tfvars"] {
            let (parser, _, encoding, _) = parse_of(b"variable \"x\" {}\n", Some(hint));
            assert_eq!(parser, TextParser::Text, "{hint}");
            assert_eq!(encoding, Some(TextEncoding::Utf8), "{hint}");
        }
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_ipynb_dispatches_to_config_json_path_and_emits_cell_blocks() {
        use clairmap_contracts::ir::BlockKind;
        use clairmap_contracts::worker::DoneStatus;

        use crate::kinds::text::tests::{run_fake, task_for};

        let notebook = r#"{"nbformat":4,"metadata":{"language_info":{"name":"python"}},"cells":[{"cell_type":"markdown","source":"说明"},{"cell_type":"code","source":"print(1)","outputs":[{"output_type":"stream","text":"1\n"}]}]}"#;
        let task = task_for(notebook.as_bytes(), Some("ipynb"));
        let (head, done, blocks) = run_fake(notebook.as_bytes(), &task, 0);
        let head = head.expect("ir-head");
        assert_eq!(head.parser.id, "clairmap.config");
        assert_eq!(head.format.detected, "ipynb");
        assert_eq!(done.status, DoneStatus::Ok);
        assert_eq!(blocks.len(), 3);
        assert!(matches!(blocks[0].kind, BlockKind::Paragraph));
        match &blocks[1].kind {
            BlockKind::Code { language } => assert_eq!(language.as_deref(), Some("python")),
            _ => panic!("应是代码块"),
        }
        assert_eq!(blocks[2].text, "1\n");
    }
}
