//! `clairmap.connection`：rdp、ovpn、WireGuard 配置、ssh_config、tnsnames.ora（ADR-0036 D66 第 5 点）。
//!
//! 只给格式自己的键路径，主机、端口、用户名的语义归类是切片 8 的规则：
//!
//! | 格式 | 键路径 | 说明 |
//! |---|---|---|
//! | rdp | `rdp.<名称>` | UTF-16LE 的 `名称:类型:值`；`password 51:b:` 这类加密存储的口令只写一条 metadata，不解密 |
//! | ovpn | `ovpn.<指令>`、`ovpn.<指令>[n]` | 重复的指令带下标；`<ca>`、`<cert>`、`<key>`、`<tls-auth>` 等内联段照原样发成 `code` 块 |
//! | WireGuard | `wireguard.Interface.<键>`、`wireguard.Peer[n].<键>` | 按内容认（`[Interface]`/`[Peer]` 加 `PrivateKey`/`PublicKey` 之类），`.conf` 里不是 WireGuard 的仍走 `clairmap.config` |
//! | ssh_config | `ssh.Host[n].<关键字>`、`ssh.<关键字>` | `Host` / `Match` 起一个块，块外的关键字在根上 |
//! | tnsnames.ora | `tns.<别名>.<键>…` | 括号嵌套；同一层里同名的键第二次起带下标（`ADDRESS[1]`） |
//!
//! 注释（`#`、`;`）与空行跳过；拼不对的行标 `partial_failure` 后继续。所有内容都在内存里按行处理（至多 64 MiB，
//! 见 [`super::keys::MAX_INPUT_BYTES`]），不做任何外部访问（`Include`、证书文件路径只作为值记录）。

use std::collections::HashMap;

use clairmap_contracts::ir::{BlockKind, Locator, QualityFlag, TextEncoding};
use clairmap_contracts::worker::Task;

use super::blocks::BlockEmitter;
use super::keys::{self, Acc, Lines, emit_block, emit_key_value, emit_metadata};
use super::plain::TextOutcome;
use super::source::Source;
use crate::frame::{ConnError, IrSink};

/// 支持的格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConnFormat {
    Rdp,
    Ovpn,
    WireGuard,
    SshConfig,
    Tnsnames,
}

/// 入口：从 `source` 读输入（文本类编码由 `encoding` 给出，二进制类为 `None`），产出块。见模块文档。
pub(crate) fn parse<S: Source, Sink: IrSink>(
    source: &mut S,
    encoding: Option<TextEncoding>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    task: &Task,
) -> Result<TextOutcome, ConnError> {
    let raw = keys::read_all(source)?;
    let mut acc = Acc::default();
    let Some(encoding) = encoding else {
        // 连接配置都是文本；认不出编码说明扩展名与内容不符，只记一条
        emit_metadata(
            emitter,
            sink,
            "format",
            "unknown",
            Locator::default(),
            None,
            &mut acc,
        )?;
        acc.flag(QualityFlag::UnparsedFormat);
        return Ok(acc.outcome());
    };
    let decoded = keys::decode_text(&raw, encoding);
    if decoded.invalid {
        acc.flag(QualityFlag::PartialFailure);
    }
    let hint = task.format_hint.as_deref().unwrap_or("");
    match choose_format(hint, &decoded.text) {
        ConnFormat::Rdp => parse_rdp(
            &decoded.text,
            task.limits.max_string as usize,
            emitter,
            sink,
            &mut acc,
        )?,
        ConnFormat::Ovpn => parse_ovpn(&decoded.text, emitter, sink, &mut acc)?,
        ConnFormat::WireGuard => parse_wireguard(&decoded.text, emitter, sink, &mut acc)?,
        ConnFormat::SshConfig => parse_ssh_config(&decoded.text, emitter, sink, &mut acc)?,
        ConnFormat::Tnsnames => parse_tnsnames(&decoded.text, emitter, sink, &mut acc)?,
    }
    Ok(acc.outcome())
}

/// 按扩展名与内容特征选格式（`dispatch` 已经做过一次；这里兜底，直接在单元测试里调用 `parse` 时也成立）。
fn choose_format(hint: &str, text: &str) -> ConnFormat {
    match hint {
        "rdp" => ConnFormat::Rdp,
        "ovpn" => ConnFormat::Ovpn,
        "ora" => ConnFormat::Tnsnames,
        _ => {
            if looks_like_wireguard(text) {
                ConnFormat::WireGuard
            } else if looks_like_ssh_config(text) {
                ConnFormat::SshConfig
            } else if looks_like_tnsnames(text) {
                ConnFormat::Tnsnames
            } else {
                ConnFormat::Ovpn
            }
        }
    }
}

/// 文本像不像 WireGuard 配置（`dispatch` 的内容特征用）：有 `[Interface]` 或 `[Peer]` 段，且至少一个
/// WireGuard 的键。只看前 200 行。
pub(crate) fn looks_like_wireguard(text: &str) -> bool {
    let mut section = false;
    let mut keys = 0;
    for line in text.lines().take(200) {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            let name = name.trim();
            if name.eq_ignore_ascii_case("interface") || name.eq_ignore_ascii_case("peer") {
                section = true;
            }
            continue;
        }
        if let Some((key, _)) = line.split_once('=')
            && matches!(
                key.trim(),
                "PrivateKey"
                    | "PublicKey"
                    | "PresharedKey"
                    | "AllowedIPs"
                    | "Endpoint"
                    | "ListenPort"
                    | "Address"
                    | "PersistentKeepalive"
            )
        {
            keys += 1;
        }
    }
    section && keys > 0
}

/// 文本像不像 ssh_config：至少一个 `Host` 行、至少两个认识的 OpenSSH 关键字。
pub(crate) fn looks_like_ssh_config(text: &str) -> bool {
    let mut hosts = 0;
    let mut keywords = 0;
    for line in text.lines().take(200) {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let key = line
            .split(|ch: char| ch.is_whitespace() || ch == '=')
            .next()
            .unwrap_or("");
        if key.eq_ignore_ascii_case("host") {
            hosts += 1;
            keywords += 1;
            continue;
        }
        const KNOWN: &[&str] = &[
            "hostname",
            "user",
            "port",
            "identityfile",
            "proxyjump",
            "proxycommand",
            "forwardagent",
            "serveraliveinterval",
            "serveralivecountmax",
            "stricthostkeychecking",
            "userknownhostsfile",
            "globalknownhostsfile",
            "identityagent",
            "include",
            "match",
            "localforward",
            "remoteforward",
            "dynamicforward",
            "compression",
            "preferredauthentications",
            "pubkeyauthentication",
            "passwordauthentication",
            "kbdinteractiveauthentication",
            "connecttimeout",
            "loglevel",
            "identitiesonly",
            "certificatefile",
            "canonicalizehostname",
            "sendenv",
            "setenv",
        ];
        if KNOWN.iter().any(|known| key.eq_ignore_ascii_case(known)) {
            keywords += 1;
        }
    }
    hosts > 0 && keywords >= 2
}

/// 文本像不像 tnsnames.ora：有括号嵌套的描述节。
fn looks_like_tnsnames(text: &str) -> bool {
    let upper = text.to_ascii_uppercase();
    (upper.contains("(DESCRIPTION") || upper.contains("(ADDRESS")) && upper.contains('=')
}

/// 去掉行内注释（空白后的 `#`）。
fn strip_inline_comment(value: &str) -> &str {
    for pattern in [" #", "\t#"] {
        if let Some(index) = value.find(pattern) {
            return value[..index].trim_end();
        }
    }
    value.trim_end()
}

// ---------------------------------------------------------------------------
// rdp
// ---------------------------------------------------------------------------

/// rdp：每行 `名称:类型:值`（UTF-16LE 已由调用方解码）。加密存储的口令只写 metadata。
fn parse_rdp<Sink: IrSink>(
    text: &str,
    max_string: usize,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<(), ConnError> {
    let lines = Lines::new(text);
    for index in 0..lines.count() {
        let (start, end) = lines.range(index);
        let line = text[start..end].trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        let mut parts = line.splitn(3, ':');
        let (Some(name), Some(kind)) = (parts.next(), parts.next()) else {
            acc.flag(QualityFlag::PartialFailure);
            continue;
        };
        let value = parts.next().unwrap_or("").trim_end();
        let name = name.trim();
        let kind = kind.trim();
        if name.is_empty() {
            acc.flag(QualityFlag::PartialFailure);
            continue;
        }
        let locator = lines.locator(start, end);
        if is_stored_credential(name, kind) {
            // 只标记，不解密（D66 第 5 点）。用状态后缀避免固定说明被凭据规则抽取。
            emit_metadata(
                emitter,
                sink,
                rdp_key(name, ".encryption_state", max_string),
                "含加密存储的凭据（未解密）",
                locator,
                None,
                acc,
            )?;
        } else {
            emit_key_value(
                emitter,
                sink,
                rdp_key(name, "", max_string),
                value,
                locator,
                None,
                acc,
            )?;
        }
    }
    keys::skip_after_line_cap(&lines, text, emitter, acc);
    Ok(())
}

/// 先给前缀和状态后缀留出字节。长字段改用短键，整条属性及原行位置照常发出。
fn rdp_key(name: &str, suffix: &str, max_string: usize) -> String {
    const PREFIX: &str = "rdp.";
    let max_name = max_string.saturating_sub(PREFIX.len() + suffix.len());
    let name = if name.len() <= max_name {
        name
    } else {
        "long_field"
    };
    format!("{PREFIX}{name}{suffix}")
}

/// `password 51:b:` 这类：名字以 password 开头、类型是二进制（密文）。
fn is_stored_credential(name: &str, kind: &str) -> bool {
    name.to_ascii_lowercase().starts_with("password") && kind.eq_ignore_ascii_case("b")
}

// ---------------------------------------------------------------------------
// ovpn
// ---------------------------------------------------------------------------

/// ovpn：指令 + 内联的 `<ca>`、`<cert>`、`<key>`、`<tls-auth>` 段（段内原文保留为 `code` 块）。
fn parse_ovpn<Sink: IrSink>(
    text: &str,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<(), ConnError> {
    let lines = Lines::new(text);
    let count = lines.count();
    let mut seen: HashMap<String, u32> = HashMap::new();
    let mut index = 0usize;
    while index < count {
        let (line_start, line_end) = lines.range(index);
        let line = text[line_start..line_end].trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            index += 1;
            continue;
        }
        if line.starts_with('<') && line.ends_with('>') && !line.starts_with("</") && line.len() > 2
        {
            let name = line[1..line.len() - 1].trim().to_string();
            let closing = format!("</{name}>");
            let mut end_index = None;
            let mut j = index.saturating_add(1);
            while j < count {
                if lines.line(j).trim().eq_ignore_ascii_case(&closing) {
                    end_index = Some(j);
                    break;
                }
                j += 1;
            }
            let (content_from, content_to, next) = match end_index {
                Some(j) => (index + 1, j, j + 1),
                None => {
                    acc.flag(QualityFlag::PartialFailure);
                    (index + 1, count, count)
                }
            };
            let mut content = String::new();
            for k in content_from..content_to {
                if !content.is_empty() {
                    content.push('\n');
                }
                content.push_str(lines.line(k));
            }
            let locator = if content_to > content_from {
                let end = lines.range(content_to.saturating_sub(1)).1;
                lines.locator(line_start, end)
            } else {
                lines.locator(line_start, line_end)
            };
            let language = is_inline_secret(&name).then(|| "pem".to_string());
            emit_block(
                emitter,
                sink,
                BlockKind::Code { language },
                content,
                locator,
                None,
                acc,
            )?;
            index = next;
            continue;
        }
        let split = line.find(char::is_whitespace).unwrap_or(line.len());
        let (key, value) = line.split_at(split);
        let key = key.trim();
        if key.is_empty() {
            acc.flag(QualityFlag::PartialFailure);
            index += 1;
            continue;
        }
        let segment = indexed(key, &mut seen);
        emit_key_value(
            emitter,
            sink,
            format!("ovpn.{segment}"),
            value.trim(),
            lines.locator(line_start, line_end),
            None,
            acc,
        )?;
        index += 1;
    }
    keys::skip_after_line_cap(&lines, text, emitter, acc);
    Ok(())
}

/// 内联段是不是证书/私钥（用 `code` 块 + `pem` 语言标记，切片 8 的规则在原文里找私钥）。
fn is_inline_secret(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "ca" | "cert" | "key" | "tls-auth" | "tls-crypt" | "tls-crypt-v2"
    )
}

// ---------------------------------------------------------------------------
// WireGuard
// ---------------------------------------------------------------------------

/// WireGuard：`[Interface]` 与重复的 `[Peer]`；键路径 `wireguard.<段>.<键>`，同一段里重复的键带下标。
fn parse_wireguard<Sink: IrSink>(
    text: &str,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<(), ConnError> {
    let lines = Lines::new(text);
    let mut section: Option<String> = None;
    let mut peers = 0u32;
    let mut seen: HashMap<String, u32> = HashMap::new();
    for index in 0..lines.count() {
        let (start, end) = lines.range(index);
        let line = text[start..end].trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            let name = name.trim();
            seen.clear();
            if name.eq_ignore_ascii_case("interface") {
                section = Some("Interface".to_string());
                peers = 0;
            } else if name.eq_ignore_ascii_case("peer") {
                let peer = peers;
                peers = peers.saturating_add(1);
                section = Some(format!("Peer[{peer}]"));
            } else {
                section = Some(name.to_string());
            }
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            acc.flag(QualityFlag::PartialFailure);
            continue;
        };
        let Some(section) = section.as_deref() else {
            acc.flag(QualityFlag::PartialFailure);
            continue;
        };
        let key = key.trim();
        if key.is_empty() {
            acc.flag(QualityFlag::PartialFailure);
            continue;
        }
        let segment = indexed(key, &mut seen);
        emit_key_value(
            emitter,
            sink,
            format!("wireguard.{section}.{segment}"),
            strip_inline_comment(value.trim()),
            lines.locator(start, end),
            None,
            acc,
        )?;
    }
    keys::skip_after_line_cap(&lines, text, emitter, acc);
    Ok(())
}

// ---------------------------------------------------------------------------
// ssh_config
// ---------------------------------------------------------------------------

/// ssh_config：`Host` / `Match` 起一个块，块内的关键字挂在块下，块外的在根上。
fn parse_ssh_config<Sink: IrSink>(
    text: &str,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<(), ConnError> {
    let lines = Lines::new(text);
    let mut block: Option<(&'static str, u32)> = None;
    let mut hosts = 0u32;
    let mut matches = 0u32;
    let mut seen: HashMap<String, u32> = HashMap::new();
    for index in 0..lines.count() {
        let (start, end) = lines.range(index);
        let line = text[start..end].trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = split_keyword(line);
        if key.is_empty() {
            acc.flag(QualityFlag::PartialFailure);
            continue;
        }
        let locator = lines.locator(start, end);
        if key.eq_ignore_ascii_case("host") {
            let number = hosts;
            hosts = hosts.saturating_add(1);
            block = Some(("Host", number));
            seen.clear();
            emit_key_value(
                emitter,
                sink,
                format!("ssh.Host[{number}].Host"),
                value,
                locator,
                None,
                acc,
            )?;
            continue;
        }
        if key.eq_ignore_ascii_case("match") {
            let number = matches;
            matches = matches.saturating_add(1);
            block = Some(("Match", number));
            seen.clear();
            emit_key_value(
                emitter,
                sink,
                format!("ssh.Match[{number}].Match"),
                value,
                locator,
                None,
                acc,
            )?;
            continue;
        }
        let segment = indexed(key, &mut seen);
        let path = match block {
            Some((kind, number)) => format!("ssh.{kind}[{number}].{segment}"),
            None => format!("ssh.{segment}"),
        };
        emit_key_value(emitter, sink, path, value, locator, None, acc)?;
    }
    keys::skip_after_line_cap(&lines, text, emitter, acc);
    Ok(())
}

/// 关键字与值：以空白或 `=` 分隔（OpenSSH 两种都接受）。
fn split_keyword(line: &str) -> (&str, &str) {
    let split = line
        .find(|ch: char| ch.is_whitespace() || ch == '=')
        .unwrap_or(line.len());
    let key = line[..split].trim();
    let value = line[split..]
        .trim_start_matches(|ch: char| ch.is_whitespace() || ch == '=')
        .trim();
    (key, value)
}

// ---------------------------------------------------------------------------
// tnsnames.ora
// ---------------------------------------------------------------------------

/// tnsnames.ora：括号嵌套的 `别名 = (DESCRIPTION = (ADDRESS = …))`。先解析成叶子，再按出现顺序发块。
fn parse_tnsnames<Sink: IrSink>(
    text: &str,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<(), ConnError> {
    let lines = Lines::new(text);
    let (leaves, malformed) = tns::parse(text);
    for leaf in leaves {
        emit_key_value(
            emitter,
            sink,
            format!("tns.{}", leaf.key),
            leaf.value,
            lines.locator(leaf.start, leaf.end),
            None,
            acc,
        )?;
    }
    if malformed {
        acc.flag(QualityFlag::PartialFailure);
    }
    keys::flag_line_cap(&lines, acc);
    Ok(())
}

/// tnsnames 的括号解析（纯函数，见 [`parse_tnsnames`]）。
mod tns {
    use std::collections::HashMap;

    /// 一个叶子键值与它在输入里的字节区间。
    pub(super) struct Leaf {
        pub(super) key: String,
        pub(super) value: String,
        pub(super) start: usize,
        pub(super) end: usize,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Kind {
        Word,
        Eq,
        LParen,
        RParen,
    }

    #[derive(Debug, Clone, Copy)]
    struct Token<'a> {
        kind: Kind,
        text: &'a str,
        start: usize,
        end: usize,
    }

    /// 一份文件最多看的 token 数（防止构造出几百万个 token 把内存吃光）。
    const MAX_TOKENS: usize = 500_000;

    /// 词法：空白分隔；`(`、`)`、`=` 各自成 token；`#` 到行尾是注释；双引号里是字面值。
    /// 超过 [`MAX_TOKENS`] 时停止，返回 `true` 表示被截断（调用方把文档标成结构错误）。
    fn tokenize(text: &str) -> (Vec<Token<'_>>, bool) {
        let bytes = text.as_bytes();
        let mut tokens = Vec::new();
        let mut i = 0usize;
        while i < bytes.len() {
            if tokens.len() >= MAX_TOKENS {
                return (tokens, true);
            }
            let byte = bytes[i];
            if byte.is_ascii_whitespace() {
                i += 1;
                continue;
            }
            if byte == b'#' {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            let start = i;
            match byte {
                b'(' => {
                    tokens.push(Token {
                        kind: Kind::LParen,
                        text: "(",
                        start,
                        end: start + 1,
                    });
                    i += 1;
                }
                b')' => {
                    tokens.push(Token {
                        kind: Kind::RParen,
                        text: ")",
                        start,
                        end: start + 1,
                    });
                    i += 1;
                }
                b'=' => {
                    tokens.push(Token {
                        kind: Kind::Eq,
                        text: "=",
                        start,
                        end: start + 1,
                    });
                    i += 1;
                }
                b'"' => {
                    i += 1;
                    let inner = i;
                    while i < bytes.len() && bytes[i] != b'"' {
                        i += 1;
                    }
                    tokens.push(Token {
                        kind: Kind::Word,
                        text: &text[inner..i.min(text.len())],
                        start: inner,
                        end: i.min(text.len()),
                    });
                    if i < bytes.len() {
                        i += 1;
                    }
                }
                _ => {
                    while i < bytes.len()
                        && !bytes[i].is_ascii_whitespace()
                        && !matches!(bytes[i], b'(' | b')' | b'=' | b'"' | b'#')
                    {
                        i += 1;
                    }
                    tokens.push(Token {
                        kind: Kind::Word,
                        text: &text[start..i],
                        start,
                        end: i,
                    });
                }
            }
        }
        (tokens, false)
    }

    struct Parser<'a> {
        tokens: Vec<Token<'a>>,
        pos: usize,
        leaves: Vec<Leaf>,
        malformed: bool,
    }

    impl<'a> Parser<'a> {
        fn peek(&self) -> Option<&Token<'a>> {
            self.tokens.get(self.pos)
        }

        fn word(&mut self) -> Option<Token<'a>> {
            let token = self.tokens.get(self.pos)?;
            if token.kind != Kind::Word {
                return None;
            }
            let token = *token;
            self.pos += 1;
            Some(token)
        }

        /// 顶层：`别名 = 值` 重复。
        fn parse_file(&mut self) {
            let mut seen: HashMap<String, u32> = HashMap::new();
            while self.pos < self.tokens.len() {
                let Some(name) = self.word() else {
                    self.malformed = true;
                    break;
                };
                let Some(token) = self.peek() else {
                    self.malformed = true;
                    break;
                };
                if token.kind != Kind::Eq {
                    self.malformed = true;
                    break;
                }
                self.pos += 1;
                let segment = indexed(name.text, &mut seen);
                let mut prefix = vec![segment];
                if !self.parse_value(&mut prefix, 0) {
                    self.malformed = true;
                    break;
                }
            }
        }

        /// 值：一个词，或一串括号组；括号组里的每个 `键 = 值` 作为路径的一段。
        fn parse_value(&mut self, prefix: &mut Vec<String>, depth: u8) -> bool {
            if depth > 32 {
                return false;
            }
            if let Some(word) = self.word() {
                self.leaf(prefix, word);
            }
            let mut seen: HashMap<String, u32> = HashMap::new();
            loop {
                let Some(token) = self.peek() else {
                    return true;
                };
                match token.kind {
                    Kind::LParen => {
                        if !self.parse_group(prefix, &mut seen, depth.saturating_add(1)) {
                            return false;
                        }
                    }
                    _ => return true,
                }
            }
        }

        /// 一个括号组：`(` 键 `=` 值 `)`；没有 `=` 时把组里的词当成一个叶子。
        fn parse_group(
            &mut self,
            prefix: &mut Vec<String>,
            seen: &mut HashMap<String, u32>,
            depth: u8,
        ) -> bool {
            if depth > 32 || self.pos >= self.tokens.len() {
                return false;
            }
            self.pos += 1; // (
            let Some(first) = self.word() else {
                return false;
            };
            let is_key = self.peek().is_some_and(|token| token.kind == Kind::Eq);
            if is_key {
                self.pos += 1; // =
                let segment = indexed(first.text, seen);
                prefix.push(segment);
                let ok = self.parse_value(prefix, depth);
                prefix.pop();
                if !ok {
                    return false;
                }
            } else {
                self.leaf(prefix, first);
                // 组内其余的词也作为叶子（少见，但不丢内容）
                while let Some(word) = self.word() {
                    self.leaf(prefix, word);
                }
            }
            let Some(token) = self.peek() else {
                return false;
            };
            if token.kind != Kind::RParen {
                return false;
            }
            self.pos += 1;
            true
        }

        fn leaf(&mut self, prefix: &[String], token: Token<'a>) {
            if prefix.is_empty() {
                return;
            }
            self.leaves.push(Leaf {
                key: prefix.join("."),
                value: token.text.to_string(),
                start: token.start,
                end: token.end,
            });
        }
    }

    /// 同一层里同名的键：第一次不带下标，之后带 `[n]`。
    fn indexed(name: &str, seen: &mut HashMap<String, u32>) -> String {
        let count = seen.entry(name.to_string()).or_insert(0);
        let segment = if *count == 0 {
            name.to_string()
        } else {
            format!("{name}[{count}]")
        };
        *count = count.saturating_add(1);
        segment
    }

    /// 解析整份文件；返回（叶子，是否遇到结构错误）。
    pub(super) fn parse(text: &str) -> (Vec<Leaf>, bool) {
        let (tokens, capped) = tokenize(text);
        let mut parser = Parser {
            tokens,
            pos: 0,
            leaves: Vec::new(),
            malformed: false,
        };
        parser.parse_file();
        if parser.leaves.is_empty() && !text.trim().is_empty() {
            parser.malformed = true;
        }
        (parser.leaves, parser.malformed || capped)
    }
}

/// 同一段里重复出现的键：第一次不带下标，之后带 `[n]`。
fn indexed(name: &str, seen: &mut HashMap<String, u32>) -> String {
    let count = seen.entry(name.to_string()).or_insert(0);
    let segment = if *count == 0 {
        name.to_string()
    } else {
        format!("{name}[{count}]")
    };
    *count = count.saturating_add(1);
    segment
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::ir::BlockKind;
    use clairmap_contracts::worker::WireBlock;

    use super::*;
    use crate::emit::IrEmitter;
    use crate::emit::tests::{MemorySink, decode_blocks};

    fn task_for(input: &[u8], hint: Option<&str>) -> Task {
        crate::kinds::text::keys::tests::task_for(input, hint)
    }

    fn run(
        input: &[u8],
        encoding: Option<TextEncoding>,
        hint: Option<&str>,
    ) -> (Vec<WireBlock>, Acc) {
        let task = task_for(input, hint);
        let mut source = crate::kinds::text::source::tests::VecSource::chunked(input.to_vec(), 0);
        let mut sink = MemorySink {
            max_frame: task.limits.max_frame as usize,
            ..MemorySink::default()
        };
        let mut emitter = IrEmitter::new(&task.limits);
        let outcome = {
            let mut blocks = BlockEmitter::new(&mut emitter);
            parse(&mut source, encoding, &mut blocks, &mut sink, &task).expect("parse")
        };
        let _ = emitter.finish(&mut sink);
        (
            decode_blocks(&sink.frames),
            Acc {
                blocks: outcome.stats.blocks,
                quality: outcome.quality,
            },
        )
    }

    fn value<'a>(blocks: &'a [WireBlock], key: &str) -> Option<&'a str> {
        blocks.iter().find_map(|block| match &block.kind {
            BlockKind::KeyValue { key: field } if field == key => Some(block.text.as_str()),
            _ => None,
        })
    }

    fn metadata<'a>(blocks: &'a [WireBlock], name: &str) -> Option<&'a str> {
        blocks.iter().find_map(|block| match &block.kind {
            BlockKind::Metadata { name: field } if field == name => Some(block.text.as_str()),
            _ => None,
        })
    }

    // REQ: ING-010
    #[test]
    fn ing_010_rdp_utf16_values_and_encrypted_password() {
        let text = "full address:s:host.example:3389\r\n\
                    username:s:admin\r\n\
                    password 51:b:01000000D08C9DDF0115D1118C7A00C04FC297EB\r\n\
                    gatewayusagemethod:i:1\r\n";
        let input: Vec<u8> = std::iter::once(0xFFu8)
            .chain(std::iter::once(0xFE))
            .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        let (blocks, acc) = run(&input, Some(TextEncoding::Utf16Le), Some("rdp"));
        assert!(!acc.quality.contains(&QualityFlag::PartialFailure));
        assert_eq!(
            value(&blocks, "rdp.full address"),
            Some("host.example:3389"),
            "值里的冒号保留"
        );
        assert_eq!(value(&blocks, "rdp.username"), Some("admin"));
        assert_eq!(value(&blocks, "rdp.gatewayusagemethod"), Some("1"));
        // 加密存储的口令：只有一条 metadata，没有 key_value
        assert_eq!(
            metadata(&blocks, "rdp.password 51.encryption_state"),
            Some("含加密存储的凭据（未解密）")
        );
        assert!(blocks.iter().all(|block| {
            !matches!(&block.kind, BlockKind::KeyValue { key } if key.starts_with("rdp.password"))
        }));
    }

    #[test]
    fn ing_010_rdp_encrypted_password_notes_use_status_keys() {
        let names = [
            "password",
            "passwordpasswd",
            "passwordsecret",
            "passwordtoken",
            "passwordsecretkey",
        ];
        let plaintext_sample = "Cinder#624x";
        let mut input =
            format!("full address:s:host.example:3389\r\npassword:s:{plaintext_sample}\r\n");
        for name in names {
            input.push_str(&format!("{name}:b:0000\r\n"));
        }
        let (blocks, acc) = run(input.as_bytes(), Some(TextEncoding::Utf8), Some("rdp"));
        assert!(!acc.quality.contains(&QualityFlag::PartialFailure));
        assert!(value(&blocks, "rdp.password") == Some(plaintext_sample));
        for name in names {
            assert_eq!(
                metadata(&blocks, &format!("rdp.{name}")),
                None,
                "加密状态说明使用了可匹配凭据的键 rdp.{name}"
            );
            assert_eq!(
                metadata(&blocks, &format!("rdp.{name}.encryption_state")),
                Some("含加密存储的凭据（未解密）")
            );
        }
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_ovpn_directives_and_inline_ca_block() {
        let text = "client\n\
                    dev tun\n\
                    remote vpn.example 1194 udp\n\
                    remote backup.example 1194 tcp\n\
                    <ca>\n\
                    -----BEGIN CERTIFICATE-----\n\
                    AAAA\n\
                    -----END CERTIFICATE-----\n\
                    </ca>\n\
                    remote-cert-tls server\n";
        let (blocks, acc) = run(text.as_bytes(), Some(TextEncoding::Utf8), Some("ovpn"));
        assert!(!acc.quality.contains(&QualityFlag::PartialFailure));
        assert_eq!(value(&blocks, "ovpn.client"), Some(""));
        assert_eq!(value(&blocks, "ovpn.remote"), Some("vpn.example 1194 udp"));
        assert_eq!(
            value(&blocks, "ovpn.remote[1]"),
            Some("backup.example 1194 tcp")
        );
        assert_eq!(value(&blocks, "ovpn.remote-cert-tls"), Some("server"));
        // 内联段原文保留为 code 块
        let code = blocks
            .iter()
            .find(|block| matches!(block.kind, BlockKind::Code { .. }))
            .expect("内联段");
        assert!(code.text.contains("-----BEGIN CERTIFICATE-----"));
        assert_eq!(code.text.lines().count(), 3);
        assert!(
            matches!(&code.kind, BlockKind::Code { language: Some(language) } if language == "pem")
        );
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_wireguard_is_recognised_by_content_and_indexes_peers() {
        let text = "[Interface]\n\
                    PrivateKey = AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\n\
                    Address = 10.0.0.1/24\n\
                    ListenPort = 51820\n\
                    \n\
                    [Peer]\n\
                    PublicKey = BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB=\n\
                    AllowedIPs = 0.0.0.0/0\n\
                    AllowedIPs = ::/0\n\
                    Endpoint = vpn.example:51820\n";
        assert!(looks_like_wireguard(text));
        let (blocks, acc) = run(text.as_bytes(), Some(TextEncoding::Utf8), Some("conf"));
        assert!(!acc.quality.contains(&QualityFlag::PartialFailure));
        assert_eq!(
            value(&blocks, "wireguard.Interface.PrivateKey"),
            Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=")
        );
        assert_eq!(
            value(&blocks, "wireguard.Interface.ListenPort"),
            Some("51820")
        );
        assert_eq!(
            value(&blocks, "wireguard.Peer[0].PublicKey"),
            Some("BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB=")
        );
        assert_eq!(
            value(&blocks, "wireguard.Peer[0].AllowedIPs"),
            Some("0.0.0.0/0")
        );
        assert_eq!(
            value(&blocks, "wireguard.Peer[0].AllowedIPs[1]"),
            Some("::/0")
        );
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_non_wireguard_conf_is_not_mistaken_for_wireguard() {
        assert!(!looks_like_wireguard("[main]\nkey = value\n"));
        let (blocks, _) = run(
            b"[main]\nkey = value\n",
            Some(TextEncoding::Utf8),
            Some("conf"),
        );
        // 直接调用时按指令行兜底；dispatch 里这类文件仍走 clairmap.config
        assert!(blocks.iter().any(|block| matches!(
            &block.kind,
            BlockKind::KeyValue { key } if key == "ovpn.[main]"
        )));
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_ssh_config_host_blocks_and_global_options() {
        let text = "# 测试\n\
                    CanonicalizeHostname yes\n\
                    Host bastion\n\
                    \tHostName bastion.example\n\
                    \tUser jump\n\
                    \tPort 2222\n\
                    \tIdentityFile ~/.ssh/id_ed25519\n\
                    \tIdentityFile ~/.ssh/id_rsa\n\
                    Host *.internal\n\
                    \tProxyJump bastion\n";
        assert!(looks_like_ssh_config(text));
        let (blocks, acc) = run(text.as_bytes(), Some(TextEncoding::Utf8), None);
        assert!(!acc.quality.contains(&QualityFlag::PartialFailure));
        assert_eq!(value(&blocks, "ssh.CanonicalizeHostname"), Some("yes"));
        assert_eq!(value(&blocks, "ssh.Host[0].Host"), Some("bastion"));
        assert_eq!(
            value(&blocks, "ssh.Host[0].HostName"),
            Some("bastion.example")
        );
        assert_eq!(value(&blocks, "ssh.Host[0].Port"), Some("2222"));
        assert_eq!(
            value(&blocks, "ssh.Host[0].IdentityFile[1]"),
            Some("~/.ssh/id_rsa")
        );
        assert_eq!(value(&blocks, "ssh.Host[1].Host"), Some("*.internal"));
        assert_eq!(value(&blocks, "ssh.Host[1].ProxyJump"), Some("bastion"));
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_tnsnames_nested_parentheses() {
        let text = "# tnsnames\n\
                    ORCL =\n\
                    \x20 (DESCRIPTION =\n\
                    \x20   (ADDRESS_LIST =\n\
                    \x20     (ADDRESS = (PROTOCOL = TCP)(HOST = db1.example)(PORT = 1521))\n\
                    \x20     (ADDRESS = (PROTOCOL = TCP)(HOST = db2.example)(PORT = 1521))\n\
                    \x20   )\n\
                    \x20   (CONNECT_DATA =\n\
                    \x20     (SERVICE_NAME = orcl.example)\n\
                    \x20   )\n\
                    \x20 )\n";
        let (blocks, acc) = run(text.as_bytes(), Some(TextEncoding::Utf8), Some("ora"));
        assert!(!acc.quality.contains(&QualityFlag::PartialFailure));
        assert_eq!(
            value(
                &blocks,
                "tns.ORCL.DESCRIPTION.ADDRESS_LIST.ADDRESS.PROTOCOL"
            ),
            Some("TCP")
        );
        assert_eq!(
            value(&blocks, "tns.ORCL.DESCRIPTION.ADDRESS_LIST.ADDRESS.HOST"),
            Some("db1.example")
        );
        assert_eq!(
            value(&blocks, "tns.ORCL.DESCRIPTION.ADDRESS_LIST.ADDRESS[1].HOST"),
            Some("db2.example")
        );
        assert_eq!(
            value(&blocks, "tns.ORCL.DESCRIPTION.CONNECT_DATA.SERVICE_NAME"),
            Some("orcl.example")
        );
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_malformed_connection_input_does_not_panic() {
        for (input, hint) in [
            (&b"no-colon-line\n"[..], Some("rdp")),
            (b"<ca>\nunterminated\n", Some("ovpn")),
            (b"= value\n[Peer]\n", Some("conf")),
            (b"ALIAS = (\n", Some("ora")),
            (b"\xFF\xFE\x00", Some("rdp")),
        ] {
            let encoding = Some(TextEncoding::Utf8);
            let _ = run(input, encoding, hint);
            let _ = run(input, None, hint);
        }
    }
}
