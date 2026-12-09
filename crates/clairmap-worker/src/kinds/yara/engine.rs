//! YARA 引擎的接口（ADR-0039 D92 第 2 点）。
//!
//! `yara` 种类的其余代码只经这里的两个方法用引擎；换引擎只改 `engine/` 下的实现（按调研结论只有 boreal 一种，裁决 V1）。
//! 两个方向上都不带文本：进来的只有规则源码（半可信的配置，D91 第 3 点），出去的只有下标、错误代码与行号。
//! 引擎给出的错误文字一律不出 `engine/`：不进帧、不进日志（红线 1）。

use clairmap_contracts::worker::{YaraCompileError, YaraSource};

mod boreal;
pub(crate) use self::boreal::Boreal;

/// 扫描没有完成：不回部分命中，任务以失败结束。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScanFailure {
    /// 超过了给引擎的时限。
    Timeout,
    /// 引擎在扫描中出错。
    Failed,
}

pub(crate) trait YaraEngine: Sized {
    /// 编译全部源码。每条源码放进自己的命名空间（`s<下标>`），命中按命名空间映射回源码下标。
    /// 失败时按下标给出错误代码与行号，不带任何文本；一条源码出错不影响其余源码的编译（全部错误一起返回）。
    fn compile(sources: &[YaraSource]) -> Result<Self, Vec<YaraCompileError>>;

    /// 扫描整段输入；`hits` 按下标升序、去重（一条源码里任一非私有规则命中即算该下标命中）。
    fn scan(&self, data: &[u8], hits: &mut Vec<u32>) -> Result<(), ScanFailure>;
}

/// 一条源码的行数：换行符的个数，末尾不是换行时再加一；空源码为 0。
/// 引擎报的行号以它为界（核心一侧用同一个定义核对 `classified.errors[].line`）。
pub(crate) fn line_count(source: &str) -> usize {
    if source.is_empty() {
        return 0;
    }
    source.bytes().filter(|&byte| byte == b'\n').count() + usize::from(!source.ends_with('\n'))
}

/// 字节偏移所在的行（从 1 起），不超过源码的行数；偏移落在多字节字符中间时退到字符边界。
pub(crate) fn line_of(source: &str, offset: usize) -> Option<u32> {
    let lines = line_count(source);
    if lines == 0 {
        return None;
    }
    let mut offset = offset.min(source.len());
    while !source.is_char_boundary(offset) {
        offset -= 1;
    }
    let line = source[..offset]
        .bytes()
        .filter(|&byte| byte == b'\n')
        .count()
        .saturating_add(1);
    Some(u32::try_from(line.min(lines)).unwrap_or(u32::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ext_003_line_numbers_are_bounded_by_the_source() {
        assert_eq!(line_count(""), 0);
        assert_eq!(line_count("rule a"), 1);
        assert_eq!(line_count("rule a\n"), 1);
        assert_eq!(line_count("a\nb\n"), 2);
        assert_eq!(line_count("a\n\nb"), 3);
        let source = "rule a {\n  condition: true\n}\n";
        assert_eq!(line_of(source, 0), Some(1));
        assert_eq!(line_of(source, 9), Some(2));
        assert_eq!(line_of(source, 27), Some(3));
        // 末尾之后（文件结束处的错误）与越界的偏移都落在最后一行
        assert_eq!(line_of(source, source.len()), Some(3));
        assert_eq!(line_of(source, usize::MAX), Some(3));
        assert_eq!(line_of("", 0), None);
        // 多字节字符的中间
        let wide = "规则\nrule a { condition: true }";
        assert_eq!(line_of(wide, 1), Some(1));
        assert_eq!(line_of(wide, 7), Some(2));
    }
}
