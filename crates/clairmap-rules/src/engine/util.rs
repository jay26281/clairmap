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

/// `pos` 所在的那一行在 `text` 里的字节区间（不含行结束符）；`pos` 夹在文本范围内。
/// “同一行”是近邻绑定与降噪过滤器的最小范围。
pub(crate) fn line_range(text: &str, pos: usize) -> (usize, usize) {
    let pos = pos.min(text.len());
    let start = match text[..pos].rfind('\n') {
        Some(newline) => newline + 1,
        None => 0,
    };
    let end = match text[pos..].find('\n') {
        Some(newline) => pos + newline,
        None => text.len(),
    };
    (start, end)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_util_line_ranges_and_boundaries() {
        let text = "第一行 192.0.2.1\n第二行\t8080\n\n第四行";
        assert_eq!(line_range(text, 0), (0, 19));
        assert_eq!(line_range(text, 19), (0, 19), "行结束符属于前一行");
        assert_eq!(line_range(text, 20), (20, 34));
        assert_eq!(line_range(text, 35), (35, 35), "空行");
        assert_eq!(line_range(text, usize::MAX), (36, 45));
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
