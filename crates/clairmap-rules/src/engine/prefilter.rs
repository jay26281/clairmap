//! 没有门控的正则规则的预筛：从正则的 HIR 推出“必需部分”——每次命中都必须含有这些字节集合里各至少一个字节；
//! 一块文本（连同拼接部分）里缺了任何一个集合的字节，这条规则就不可能命中，不必跑。
//!
//! 推断只做保守的方向，推断不出来就不约束：字符类取它含有的 ASCII 字节（含非 ASCII 时不约束）；连接的各部分都必需；
//! 重复至少一次时其子式必需、可以零次时不约束；分支只保留每个分支都完全相同的部分；`.`、`\b` 这类不约束。
//! 预筛只决定“跑不跑”，位置与捕获组仍由规则自己的正则给出，所以推得再保守都不会漏。
//! 字节是否出现对文本只增不减，所以用最长的拼接长度看一次就够（与 `$`、`\b` 不同，不受截断长度影响）。

use regex_syntax::hir::{Class, Hir, HirKind};

/// 256 个字节的集合。
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(crate) struct ByteSet([u64; 4]);

impl ByteSet {
    fn add(&mut self, byte: u8) {
        self.0[usize::from(byte >> 6)] |= 1 << (byte & 63);
    }

    fn is_empty(&self) -> bool {
        self.0 == [0; 4]
    }

    /// 并入另一个集合。
    pub(crate) fn union_with(&mut self, other: &ByteSet) {
        for (mine, theirs) in self.0.iter_mut().zip(other.0.iter()) {
            *mine |= theirs;
        }
    }

    /// 两个集合有公共字节。
    pub(crate) fn intersects(&self, other: &ByteSet) -> bool {
        self.0
            .iter()
            .zip(other.0.iter())
            .any(|(left, right)| left & right != 0)
    }
}

/// 文本里出现过的字节。
pub(crate) fn present_bytes(text: &[u8]) -> ByteSet {
    let mut set = ByteSet::default();
    for &byte in text {
        set.add(byte);
    }
    set
}

impl ByteSet {
    fn from_bytes(bytes: impl IntoIterator<Item = u8>) -> ByteSet {
        let mut set = ByteSet::default();
        for byte in bytes {
            set.add(byte);
        }
        set
    }
}

/// 一条正则的预筛与捕获组信息。
#[derive(Default)]
pub(crate) struct RegexAnalysis {
    /// 必需部分；空表表示推不出约束（每个块都要跑）。
    pub mandatory: Vec<ByteSet>,
    /// 整个命中恰好是一个捕获组（正则最外层就是这一个组）时它的组号：这时抽取值组就是整条命中，不必解捕获组。
    pub whole_capture: Option<usize>,
}

/// 分析一条正则（已经解析好的 HIR）：必需部分（预筛用）与最外层的捕获组。
pub(crate) fn analyze(hir: &Hir) -> RegexAnalysis {
    let mut parts = Vec::new();
    walk(hir, &mut parts);
    let whole_capture = match hir.kind() {
        HirKind::Capture(capture) => usize::try_from(capture.index).ok(),
        _ => None,
    };
    RegexAnalysis {
        mandatory: parts,
        whole_capture,
    }
}

fn push(parts: &mut Vec<ByteSet>, set: ByteSet) {
    if !set.is_empty() && !parts.contains(&set) {
        parts.push(set);
    }
}

fn class_bytes(class: &Class) -> Option<ByteSet> {
    let mut set = ByteSet::default();
    match class {
        Class::Unicode(unicode) => {
            for range in unicode.ranges() {
                // 含非 ASCII 的类按 UTF-8 匹配，字节集合说不清：不约束。
                if range.end() as u32 > 0x7F {
                    return None;
                }
                for byte in range.start() as u8..=range.end() as u8 {
                    set.add(byte);
                }
            }
        }
        Class::Bytes(bytes) => {
            for range in bytes.ranges() {
                for byte in range.start()..=range.end() {
                    set.add(byte);
                }
            }
        }
    }
    Some(set)
}

fn walk(hir: &Hir, parts: &mut Vec<ByteSet>) {
    match hir.kind() {
        HirKind::Empty | HirKind::Look(_) => {}
        HirKind::Literal(literal) => push(parts, ByteSet::from_bytes(literal.0.iter().copied())),
        HirKind::Class(class) => push(parts, class_bytes(class).unwrap_or_default()),
        HirKind::Capture(capture) => walk(&capture.sub, parts),
        HirKind::Concat(subs) => {
            for sub in subs {
                walk(sub, parts);
            }
        }
        HirKind::Alternation(subs) => {
            // 每个分支各自必需的部分里，只有各分支完全相同的那些对整条分支都是必需的。
            let mut common: Option<Vec<ByteSet>> = None;
            for sub in subs {
                let mut mine = Vec::new();
                walk(sub, &mut mine);
                common = Some(match common {
                    None => mine,
                    Some(previous) => previous
                        .into_iter()
                        .filter(|set| mine.contains(set))
                        .collect(),
                });
            }
            parts.extend(common.unwrap_or_default());
        }
        HirKind::Repetition(repetition) => {
            if repetition.min >= 1 {
                walk(&repetition.sub, parts);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sets(pattern: &str) -> Vec<Vec<u8>> {
        analyze(&regex_syntax::Parser::new().parse(pattern).unwrap())
            .mandatory
            .into_iter()
            .map(|set| {
                (0u8..=255)
                    .filter(|byte| set.0[usize::from(byte >> 6)] & (1 << (byte & 63)) != 0)
                    .collect()
            })
            .collect()
    }

    fn hex() -> Vec<u8> {
        let mut bytes: Vec<u8> = (b'0'..=b'9').collect();
        bytes.extend(b'a'..=b'f');
        bytes
    }

    #[test]
    fn prefilter_hex_runs_need_hex_bytes() {
        assert_eq!(sets(r"[0-9a-f]{32}"), [hex()]);
    }

    #[test]
    fn prefilter_parts_follow_concat_alternation_and_repetition() {
        // 连接的各部分都必需：邮箱要有 `@`、要有一个点。
        assert_eq!(
            sets(r"[a-z0-9]+@[a-z]+\.[a-z]{2,}"),
            [
                (b'0'..=b'9').chain(b'a'..=b'z').collect::<Vec<u8>>(),
                vec![b'@'],
                (b'a'..=b'z').collect(),
                vec![b'.'],
            ]
        );
        // 分支只留下各分支相同的部分：第一种写法要十六进制与冒号，第二种写法的十六进制可以不出现，只剩冒号。
        assert_eq!(
            sets(r"(?:[0-9a-f]{1,4}:){7}[0-9a-f]{1,4}|[0-9a-f]*::[0-9a-f:]*"),
            [vec![b':']]
        );
        // 可以零次的重复不约束；至少一次的才约束。
        assert!(sets(r"a?b?").is_empty());
        assert_eq!(sets(r"(?:ab)+c"), [vec![b'a', b'b'], vec![b'c']]);
        // `.`、`\b`、捕获组、非 ASCII 的类不约束。
        assert!(sets(r".").is_empty());
        assert_eq!(sets(r"(?i:[a-z]+)@x"), [vec![b'@', b'x']]);
        assert_eq!(sets(r"(?P<v>x+)y"), [vec![b'x'], vec![b'y']]);
        assert_eq!(sets(r"(?i:k)ey"), [vec![b'e', b'y']]);
    }

    #[test]
    fn prefilter_whole_capture_is_the_outermost_group_only() {
        let whole = |pattern: &str| {
            analyze(&regex_syntax::Parser::new().parse(pattern).unwrap()).whole_capture
        };
        assert_eq!(whole(r"(?P<v>[0-9a-f]{32})"), Some(1));
        assert_eq!(whole(r"^(?P<v>[0-9a-f]{32})$"), None);
        assert_eq!(whole(r"(?P<v>a+)b"), None);
        assert_eq!(whole(r"[0-9]+"), None);
    }

    #[test]
    fn prefilter_present_bytes_and_intersection() {
        let present = present_bytes(b"ab c");
        assert!(ByteSet::from_bytes(b"c".iter().copied()).intersects(&present));
        assert!(!ByteSet::from_bytes(b"d".iter().copied()).intersects(&present));
        assert!(!ByteSet::default().intersects(&present));
    }
}
