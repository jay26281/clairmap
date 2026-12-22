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
//! - TSV 从候选表头起抽样最多 60 个非空完整行，须至少有十行数据；每行原始制表符数相同且至少有两个制表符。
//!   整行注释会排除 TSV。
//!   一列或两列沿用原分流。
//! - 按内容转 TSV 时，表头前允许最多 3 行无制表符的前言，每行最多 200 个字符，足以保留短声明，又限制了从普通文本向后找表头的范围。
//!   显式 TSV 从文件开头读。
//! - 第一行含制表符的行须是表头：格子去掉外侧空白后非空、名称各不相同，没有纯数字。
//!   含制表符的说明若和后面的记录同宽且满足表头条件，也会作为表头。
//!   列名不以左方括号开头，也不含等号、冒号、分号、美元符号、花括号、井号或单双引号。
//!   合法的引用表头也会沿用原分流。显式 TSV 支持引用表头。
//!   每个列名最多 16 个字符，给常见字段名留出空间，同时排除带制表符的长说明和日志正文。
//! - 表头至少有两格是内置规则已知的列名。缺少已知列名的三列及以上表沿用原分流。
//!   用户自定义规则包提供的列名不参与 worker 嗅探。规则仍可从文本中识别值。
//! - 抽样中若有数据格重复所在列的列名，则沿用原分流。比较时去掉 TSV 引用和外侧空白，保留大小写。
//! - TSV 准入在整个抽样前缀与去掉前言后的正文中分别核对配置和日志特征，并补查单独 CR 换行。
//!   任一检查命中都沿用原分流。
//!
//! 改分流规则的，必须过这张表；新发现的误判先加进表。见 `prs_002_format_regression_cases`。

use std::collections::BTreeSet;

use clairmap_contracts::ir::TextEncoding;
use clairmap_contracts::worker::MagicFamily;

use super::config::ConfigFormat;
use super::parsers::TextParser;
use super::table::{TableFormat, TableStart};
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
const TSV_MIN_DATA_ROWS: usize = 10;
const TSV_HEADER_MAX_CHARS: usize = 16;
const TSV_PREFACE_MAX_LINES: u32 = 3;
const TSV_PREFACE_MAX_CHARS: usize = 200;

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
        /// 表头在解码后的原文中开始的位置。
        table_start: TableStart,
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
            table_start: TableStart::default(),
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
                table_start: TableStart::default(),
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
            table_start: TableStart::default(),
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
            table_start: TableStart::default(),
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
            table_start: TableStart::default(),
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
            table_start: TableStart::default(),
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
                    table_start: TableStart::default(),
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
                    table_start: TableStart::default(),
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
                table_start: TableStart::default(),
            };
        }
        // `.conf`、`.cfg`、`.cnf`、没有扩展名：按旧配置嗅探分流。
        if matches!(hint, "" | "conf" | "cfg" | "cnf")
            && let Some(format) = smells_like_config(head, encoding)
        {
            return Decision::Parse {
                parser: TextParser::Config,
                detected: format.as_str().to_string(),
                encoding: Some(encoding),
                extension_mismatch,
                format: Some(format),
                table: None,
                table_start: TableStart::default(),
            };
        }
        if matches!(hint, "" | "txt") {
            let log = plain::looks_like_log(feature_text);
            sniffed_log = hint.is_empty() && log;
            // TSV 准入同时保留原分行否决，并补查单独 CR 换行。
            if !log
                && let Some(table_start) = tsv_start(&decoded, whole_input)
                && smells_like_config_text(feature_text).is_none()
                && !tsv_has_cr_log_or_config_evidence(&decoded)
                && !tsv_body_has_log_or_config_evidence(&decoded, table_start)
            {
                return Decision::Parse {
                    parser: TextParser::Table,
                    detected: TableFormat::Tsv.as_str().to_string(),
                    encoding: Some(encoding),
                    extension_mismatch,
                    format: None,
                    table: Some(TableFormat::Tsv),
                    table_start,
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
        table_start: TableStart::default(),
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

fn tsv_has_cr_log_or_config_evidence(decoded: &str) -> bool {
    if !decoded
        .match_indices('\r')
        .any(|(index, _)| !decoded[index + 1..].starts_with('\n'))
    {
        return false;
    }
    let features = decoded.replace("\r\n", "\n").replace('\r', "\n");
    let text = limit_feature_lines(&features);
    plain::looks_like_log(text) || smells_like_config_text(text).is_some()
}

/// 全文已核过。仅当前言改变了抽样范围时，从原文表头处再核对一次。
fn tsv_body_has_log_or_config_evidence(decoded: &str, start: TableStart) -> bool {
    if start.offset == 0 {
        return false;
    }
    let body = &decoded[start.offset..];
    let feature_text = limit_feature_lines(body);
    plain::looks_like_log(feature_text)
        || smells_like_config_text(feature_text).is_some()
        || tsv_has_cr_log_or_config_evidence(body)
}

fn tsv_start(text: &str, complete: bool) -> Option<TableStart> {
    let text = if complete {
        text
    } else {
        text.rsplit_once(['\r', '\n'])
            .map_or("", |(lines, _)| lines)
    };
    let first_tab = text.find('\t')?;
    let offset = text[..first_tab]
        .rfind(['\r', '\n'])
        .map_or(0, |index| index + 1);
    let (mut preface, text) = text.split_at(offset);
    let mut line = 1;
    while let Some(end) = preface.find(['\r', '\n']) {
        if line > TSV_PREFACE_MAX_LINES || preface[..end].chars().count() > TSV_PREFACE_MAX_CHARS {
            return None;
        }
        let width = if preface[end..].starts_with("\r\n") {
            2
        } else {
            1
        };
        line += 1;
        preface = &preface[end + width..];
    }

    let mut rows = text.split_terminator(['\r', '\n']);
    let header = rows.next()?;
    let tabs = count_tabs(header);
    if tabs < 2 || is_comment_row(header) || header.contains(['"', '\'']) {
        return None;
    }

    let width = tabs + 1;
    let mut names = BTreeSet::new();
    if !header.split('\t').map(str::trim).all(|name| {
        !name.is_empty()
            && name.chars().count() <= TSV_HEADER_MAX_CHARS
            && !name.chars().all(char::is_numeric)
            && !name.starts_with('[')
            && !name.contains(['=', ':', ';', '$', '{', '}', '#'])
            && names.insert(name)
    }) {
        return None;
    }
    // 使用原始单元格，和规则引擎在规范化前检查字节长度的口径一致。
    if header
        .split('\t')
        .filter(|name| header_labels::is_known(name))
        .take(2)
        .count()
        < 2
    {
        return None;
    }

    let mut records = 0;
    for row in rows
        .filter(|line| !line.trim().is_empty())
        .take(STRUCTURED_SNIFF_LINES - 1)
    {
        if is_comment_row(row) || count_tabs(row) != tabs {
            return None;
        }
        let fields = table::tsv_columns(row)?;
        if fields.len() != width {
            return None;
        }
        for (field, name) in fields.into_iter().zip(header.split('\t').map(str::trim)) {
            let value = field
                .strip_prefix('"')
                .and_then(|quoted| quoted.strip_suffix('"'))
                .unwrap_or(field);
            if value.trim() == name {
                return None;
            }
        }
        records += 1;
    }
    (records >= TSV_MIN_DATA_ROWS).then_some(TableStart { offset, line })
}

fn count_tabs(row: &str) -> usize {
    row.bytes().filter(|byte| *byte == b'\t').count()
}

fn is_comment_row(row: &str) -> bool {
    let row = row.trim_start();
    row.starts_with(['#', ';']) || row.starts_with("//") || row.starts_with("--")
}

/// 内容特征：是哪种结构化配置格式；不像为 `None`（按纯文本）。规则见模块文档。
pub(crate) fn smells_like_config(head: &[u8], encoding: TextEncoding) -> Option<ConfigFormat> {
    smells_like_config_text(&head_text(head, encoding))
}

fn smells_like_config_text(text: &str) -> Option<ConfigFormat> {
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

mod header_labels;

#[cfg(test)]
mod format_cases;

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

    #[test]
    fn prs_002_tabular_text_only_counts_complete_nonempty_head_lines() {
        let nine = "姓名\t部门\t小组\n".to_owned() + &"甲\t乙\t一组\n".repeat(9) + "\n";
        let first = format!("{nine}丙\t丁\t二组");
        let first = first.as_bytes();
        assert_eq!(parse_of(first, Some("txt")).1, "tsv");
        assert!(matches!(
            super::choose(first, Some("txt"), first.len() as u64 + 1),
            Decision::Parse {
                parser: TextParser::Text,
                ..
            }
        ));
        let truncated_by_bytes = format!("{nine}丙\t丁\t{}", "x".repeat(SNIFF_TEXT_BYTES));
        assert_eq!(
            parse_of(truncated_by_bytes.as_bytes(), Some("txt")).1,
            "text"
        );
        let late = "正文\n".repeat(60) + &"甲\t乙\t一组\n".repeat(120);
        assert_eq!(parse_of(late.as_bytes(), Some("txt")).1, "text");
    }

    #[test]
    fn prs_002_inferred_tsv_locates_the_header_in_decoded_bytes() {
        let preface = "导出说明\r\n第二行😀\r第三行\n";
        let data = "甲\t技术\t一组\r\n乙\t行政\t二组\n".repeat(5);
        let text = format!("{preface}姓名\t部门\t小组\r{data}");
        let mut le = vec![0xff, 0xfe];
        le.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        let mut be = vec![0xfe, 0xff];
        be.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
        for input in [text.as_bytes(), &le, &be] {
            for hint in [None, Some("txt")] {
                let Decision::Parse {
                    parser,
                    table,
                    table_start,
                    ..
                } = choose(input, hint)
                else {
                    panic!("应交给 TSV 读法");
                };
                assert_eq!(parser, TextParser::Table);
                assert_eq!(table, Some(TableFormat::Tsv));
                assert_eq!(
                    table_start,
                    TableStart {
                        offset: preface.len(),
                        line: 4
                    }
                );
            }
        }
    }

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
                table_start: TableStart::default(),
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
