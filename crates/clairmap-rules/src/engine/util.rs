//! 引擎内部的小工具：行范围、字符边界、键路径的切分、契约枚举的序列化名。

use clairmap_contracts::common::Span;
use clairmap_contracts::ir::{ExternalRefKind, HiddenReason};

/// 块的隐藏原因的序列化名（属性 `hidden` 的取值）。
pub(crate) fn hidden_reason_name(reason: HiddenReason) -> &'static str {
    match reason {
        HiddenReason::Sheet => "sheet",
        HiddenReason::VeryHiddenSheet => "very_hidden_sheet",
        HiddenReason::Row => "row",
        HiddenReason::Column => "column",
        HiddenReason::Slide => "slide",
        HiddenReason::Text => "text",
        HiddenReason::Other => "other",
        HiddenReason::Revision => "revision",
    }
}

/// 外部引用种类的序列化名（属性 `ref_kind` 的取值，文档标签 `external_ref:<名>` 的后半段）。
pub(crate) fn external_ref_kind_name(kind: ExternalRefKind) -> &'static str {
    match kind {
        ExternalRefKind::RemoteTemplate => "remote_template",
        ExternalRefKind::ExternalImage => "external_image",
        ExternalRefKind::UncPath => "unc_path",
        ExternalRefKind::Hyperlink => "hyperlink",
        ExternalRefKind::PdfUri => "pdf_uri",
        ExternalRefKind::PdfLaunch => "pdf_launch",
        ExternalRefKind::Other => "other",
    }
}

/// 不超过 `index` 的最大字符边界。
pub(crate) fn floor_char_boundary(text: &str, index: usize) -> usize {
    if index >= text.len() {
        return text.len();
    }
    let mut at = index;
    while at > 0 && !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// 不小于 `index` 的最小字符边界。
pub(crate) fn ceil_char_boundary(text: &str, index: usize) -> usize {
    if index >= text.len() {
        return text.len();
    }
    let mut at = index;
    while at < text.len() && !text.is_char_boundary(at) {
        at += 1;
    }
    at
}

/// 每块只建一次行界和源码中注释、字符串的区间。
pub(super) struct LineIndex {
    newlines: Vec<usize>,
    protected: Vec<(std::ops::Range<usize>, CodeRegion)>,
}

#[derive(Clone, Copy)]
pub(super) enum CodeRegion {
    Comment,
    Quoted(u8),
}

impl LineIndex {
    pub(super) fn new(text: &str, kind: &clairmap_contracts::ir::BlockKind) -> Self {
        let bytes = text.as_bytes();
        let newlines = bytes
            .iter()
            .enumerate()
            .filter_map(|(at, &b)| (b == b'\n').then_some(at))
            .collect();
        let mut protected = Vec::new();
        let clairmap_contracts::ir::BlockKind::Code {
            language: Some(language),
        } = kind
        else {
            return Self {
                newlines,
                protected,
            };
        };
        let hash_comment = matches!(
            language.as_str(),
            "python" | "powershell" | "shell" | "sh" | "bash" | "ruby"
        );
        let mut at = 0;
        while at < bytes.len() {
            let tail = &bytes[at..];
            let (end, region) = if tail.starts_with(b"//") || hash_comment && tail[0] == b'#' {
                let end = tail
                    .iter()
                    .position(|&b| b == b'\n')
                    .map_or(bytes.len(), |len| at + len);
                (end, CodeRegion::Comment)
            } else if tail.starts_with(b"/*") {
                let end = tail[2..]
                    .windows(2)
                    .position(|w| w == b"*/")
                    .map_or(bytes.len(), |len| at + len + 4);
                (end, CodeRegion::Comment)
            } else if matches!(tail[0], b'"' | b'\'' | b'`')
                && !(language == "rust"
                    && tail[0] == b'\''
                    && tail.get(1).is_some_and(u8::is_ascii_alphabetic)
                    && tail.get(2) != Some(&b'\''))
            {
                let quote = tail[0];
                let mut end = at + 1;
                while end < bytes.len() {
                    let byte = bytes[end];
                    end += 1;
                    if byte == quote {
                        break;
                    }
                    if byte == b'\\' {
                        end = (end + 1).min(bytes.len());
                    } else if byte == b'\n' && quote == b'\'' {
                        break;
                    }
                }
                (end, CodeRegion::Quoted(quote))
            } else {
                at += 1;
                continue;
            };
            protected.push((at..end, region));
            at = end;
        }
        Self {
            newlines,
            protected,
        }
    }

    pub(super) fn range(&self, at: usize, len: usize) -> (usize, usize) {
        let row = self.newlines.partition_point(|&end| end < at);
        let start = row
            .checked_sub(1)
            .map_or(0, |previous| self.newlines[previous] + 1);
        let end = self.newlines.get(row).copied().unwrap_or(len);
        (start, end)
    }

    pub(super) fn code_region(&self, at: usize) -> Option<CodeRegion> {
        let index = self.protected.partition_point(|(range, _)| range.end <= at);
        self.protected
            .get(index)
            .and_then(|(range, region)| range.contains(&at).then_some(*region))
    }
}

/// 查同一行里最后一个 URL 协议分隔符，以及其后是否还在用户信息段。
pub(super) struct UrlIndex {
    authorities: Vec<usize>,
    breaks: Vec<usize>,
}

impl UrlIndex {
    pub(super) fn new(text: &str) -> Self {
        let bytes = text.as_bytes();
        Self {
            authorities: bytes
                .windows(3)
                .enumerate()
                .filter_map(|(at, w)| (w == b"://").then_some(at + 3))
                .collect(),
            breaks: bytes
                .iter()
                .enumerate()
                .filter_map(|(at, &b)| matches!(b, b'/' | b'@').then_some(at))
                .collect(),
        }
    }

    pub(super) fn authority_start(&self, line_start: usize, at: usize) -> Option<usize> {
        let i = self.authorities.partition_point(|&end| end <= at);
        let end = *self.authorities.get(i.checked_sub(1)?)?;
        (end - 3 >= line_start).then_some(end)
    }

    pub(super) fn has_authority_break(&self, authority: usize, end: usize) -> bool {
        let i = self.breaks.partition_point(|&at| at < authority);
        self.breaks.get(i).is_some_and(|&at| at < end)
    }
}

/// 去掉首尾空白之后的区间；全是空白时没有区间。
pub(crate) fn trimmed_span(text: &str) -> Option<Span> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let start = text.len() - text.trim_start().len();
    Some(Span {
        start: start as u32,
        end: (start + trimmed.len()) as u32,
    })
}

/// 键路径的末段：按 `.`、`/`、`[`、`:`、`\` 切分，去掉数组下标的收尾括号与 XML 属性的 `@`。
/// `spring.datasource.password` → `password`，`ssh.Host[1].HostName` → `HostName`，
/// `HKEY_LOCAL_MACHINE\SOFTWARE\X\Debug` → `Debug`，`@version` → `version`。
pub(crate) fn key_last_segment(key: &str) -> &str {
    let last = key
        .rsplit(['.', '/', '[', ':', '\\'])
        .find(|piece| !piece.is_empty())
        .unwrap_or(key);
    let last = last.strip_suffix(']').unwrap_or(last);
    last.strip_prefix('@').unwrap_or(last)
}

/// 键路径的末段在 `key` 里的起点（最后一个分隔符之后）。
fn last_segment_start(key: &str) -> usize {
    key.char_indices()
        .filter(|(_, c)| matches!(c, '.' | '/' | '[' | ':' | '\\'))
        .map(|(at, _)| at + 1)
        .next_back()
        .unwrap_or(0)
}

/// 键路径里末段之前的部分（含分隔符）：`spring.datasource.url` → `spring.datasource.`，
/// `ssh.Host[1].HostName` → `ssh.Host[1].`。没有上一级时是空串。
pub(crate) fn key_prefix(key: &str) -> &str {
    &key[..last_segment_start(key)]
}

/// 香农熵（bit/字符）：按 Unicode 字符统计频率，`-Σ p·log2(p)`。空串是 0。
/// 规则的 `min_entropy` 用它（借鉴 gitleaks 的规则级 `entropy` 与 detect-secrets 的高熵串插件，自己实现）。
/// ASCII 用定长计数表；非 ASCII 字符先收集、排序，再数连续段（O(n log n)）。
pub(crate) fn shannon_entropy(value: &str) -> f64 {
    let mut ascii = [0u32; 128];
    let mut others: Vec<char> = Vec::new();
    let mut total = 0u32;
    for c in value.chars() {
        total += 1;
        if c.is_ascii() {
            ascii[c as usize] += 1;
        } else {
            others.push(c);
        }
    }
    if total == 0 {
        return 0.0;
    }
    others.sort_unstable();
    let total = f64::from(total);
    let term = |count: u32| {
        let p = f64::from(count) / total;
        -p * p.log2()
    };
    let mut sum: f64 = ascii
        .iter()
        .filter(|count| **count > 0)
        .map(|count| term(*count))
        .sum();
    let mut run = 0u32;
    for (index, c) in others.iter().enumerate() {
        run += 1;
        if others.get(index + 1) != Some(c) {
            sum += term(run);
            run = 0;
        }
    }
    sum
}

/// HTML 分段后仍留在当前块开头的枚举分隔符。
pub(super) fn enumerated_password_tail(text: &str) -> Option<&str> {
    let token = text.trim().strip_prefix(['、', '，', ','])?.trim();
    ((6..=64).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_graphic()))
        .then_some(token)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ext_008_shannon_entropy_per_char() {
        // REQ: EXT-008
        assert_eq!(shannon_entropy(""), 0.0);
        assert_eq!(shannon_entropy("aaaaaaaa"), 0.0);
        assert!((shannon_entropy("abcd") - 2.0).abs() < 1e-9);
        assert!((shannon_entropy("0123456789abcdef") - 4.0).abs() < 1e-9);
        // 按字符而不是字节：四个不同的汉字是 2 bit
        assert!((shannon_entropy("口令密钥") - 2.0).abs() < 1e-9);
        assert!((shannon_entropy("口口令令") - 1.0).abs() < 1e-9);
        assert!((shannon_entropy("a口a口") - 1.0).abs() < 1e-9);
    }

    #[test]
    fn engine_util_line_ranges_and_boundaries() {
        let text = "第一行 192.0.2.1\n第二行\t8080\n\n第四行";
        let index = LineIndex::new(text, &clairmap_contracts::ir::BlockKind::Paragraph);
        assert_eq!(index.range(0, text.len()), (0, 19));
        assert_eq!(index.range(19, text.len()), (0, 19), "行结束符属于前一行");
        assert_eq!(index.range(20, text.len()), (20, 34));
        assert_eq!(index.range(35, text.len()), (35, 35), "空行");
        assert_eq!(index.range(text.len(), text.len()), (36, 45));
        assert_eq!(floor_char_boundary(text, 1), 0);
        assert_eq!(floor_char_boundary(text, 3), 3);
        assert_eq!(ceil_char_boundary(text, 1), 3);
        assert_eq!(ceil_char_boundary(text, 999), text.len());
        assert_eq!(
            trimmed_span("  Admin@123\t"),
            Some(Span { start: 2, end: 11 })
        );
        assert_eq!(trimmed_span("   "), None);
        assert_eq!(trimmed_span(""), None);
    }

    #[test]
    fn engine_util_key_paths() {
        assert_eq!(key_last_segment("spring.datasource.password"), "password");
        assert_eq!(key_last_segment("ssh.Host[1].HostName"), "HostName");
        assert_eq!(
            key_last_segment("HKEY_LOCAL_MACHINE\\SOFTWARE\\X\\Debug"),
            "Debug"
        );
        assert_eq!(key_last_segment("@version"), "version");
        assert_eq!(key_last_segment("wireguard.Peer[0].Endpoint"), "Endpoint");
        assert_eq!(key_last_segment("android:versionName"), "versionName");
        assert_eq!(key_last_segment("password"), "password");
        assert_eq!(key_last_segment("a/b/c"), "c");
        assert_eq!(key_prefix("spring.datasource.url"), "spring.datasource.");
        assert_eq!(key_prefix("url"), "");
        assert_eq!(key_prefix("ssh.Host[1].HostName"), "ssh.Host[1].");
        assert_eq!(
            key_prefix("HKEY_LOCAL_MACHINE\\SOFTWARE\\X\\Debug"),
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\X\\"
        );
        assert_eq!(key_prefix("trailing."), "trailing.");
        assert_eq!(key_prefix("a..b"), "a..");
    }
}
