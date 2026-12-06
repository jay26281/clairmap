//! 把一页的字形排成行与段（ADR-0038 D84 第 1、2 点），并判定乱码页。不碰引擎：输入是 [`PageGlyph`]。
//!
//! 1. **片段**：按内容流顺序，同一基线（纵向差不超过字号的 [`BASELINE_TOLERANCE`]）、往右接续、字距不超过字号的
//!    [`TAB_GAP`] 倍的字形连成一段；字距超过字号的 [`SPACE_GAP`] 倍且两边都不是空白时补一个空格。映射不出的字形记 U+FFFD。
//! 2. **行**：同一基线上的片段（不论在内容流里隔了多远）并成一行，按横坐标排；相邻两段的字距超过字号的 1.5 倍时用制表符
//!    连接（表格同行的单元格落在同一行，D84 第 2 点）；与前一段重叠且文字相同的（重复绘制的假粗体）丢掉。行的顺序是它的
//!    第一段在内容流里出现的顺序。旋转、竖排的字形按内容流顺序成段，不与别的段合并。
//! 3. **段落**：相邻两行（按行序）的基线往下的间距超过两行字号较大者的 [`PARAGRAPH_GAP`] 倍、往上回跳、字号差得多或
//!    段落满 [`PARAGRAPH_MAX_LINES`] 行时另起一段。
//! 4. **乱序**：行序里出现往上回跳超过页高四分之一（且至少 5 个字号）、其后还有至少 3 行的，记这一页可能乱序（多栏、
//!    内容流顺序与阅读顺序不一致）。
//!
//! 乱码页（D84 第 1 点）：本页字形里 U+FFFD（含映射不出的字形）与私用区字符合计超过 30%、且至少 8 个。

use super::engine::PageGlyph;

/// 同一基线的纵向容差（字号的倍数，另有 0.5 pt 的下限）。
const BASELINE_TOLERANCE: f32 = 0.25;
/// 字距超过字号的这个倍数时，在行内用制表符连接（D84 第 2 点）。
pub(crate) const TAB_GAP: f32 = 1.5;
/// 字距超过字号的这个倍数时补一个空格。
const SPACE_GAP: f32 = 0.2;
/// 行距超过字号的这个倍数时另起一段。
const PARAGRAPH_GAP: f32 = 1.6;
/// 一段至多这么多行。
pub(crate) const PARAGRAPH_MAX_LINES: usize = 64;
/// 乱码页：至少这么多个映射不出的字符。
const GARBLED_MIN: usize = 8;
/// 乱码页：映射不出的比例（百分比）超过它。
const GARBLED_PERCENT: usize = 30;
/// 字形的上伸部分占字号的比例（行框的上沿）。
const ASCENT: f32 = 0.8;

/// 一行文字。坐标是页面坐标（pt，左上角原点）。不实现 `Debug`。
pub(crate) struct Line {
    pub(crate) text: String,
    pub(crate) x0: f32,
    pub(crate) y0: f32,
    pub(crate) x1: f32,
    pub(crate) y1: f32,
    baseline: f32,
    size: f32,
    rotated: bool,
}

/// 一段（若干行）。
pub(crate) struct Paragraph {
    pub(crate) lines: Vec<Line>,
}

impl Paragraph {
    /// 各行的外接矩形 `(x0, y0, x1, y1)`。
    pub(crate) fn bounds(&self) -> (f32, f32, f32, f32) {
        self.lines.iter().fold(
            (f32::MAX, f32::MAX, f32::MIN, f32::MIN),
            |(x0, y0, x1, y1), line| {
                (
                    x0.min(line.x0),
                    y0.min(line.y0),
                    x1.max(line.x1),
                    y1.max(line.y1),
                )
            },
        )
    }
}

/// 一页排好的文字。
pub(crate) struct PageText {
    pub(crate) paragraphs: Vec<Paragraph>,
    /// 行序里有明显的往上回跳（多栏或乱序）。
    pub(crate) out_of_order: bool,
}

/// 本页的文本层是否不可信（D84 第 1 点的乱码兜底条件）。
pub(crate) fn garbled(glyphs: &[PageGlyph]) -> bool {
    let (mut bad, mut total) = (0_usize, 0_usize);
    for glyph in glyphs {
        match &glyph.text {
            None => {
                bad += 1;
                total += 1;
            }
            Some(text) => {
                for c in text.chars().filter(|c| !c.is_whitespace()) {
                    total += 1;
                    if c == '\u{FFFD}' || is_private_use(c) {
                        bad += 1;
                    }
                }
            }
        }
    }
    bad >= GARBLED_MIN && bad * 100 > total * GARBLED_PERCENT
}

fn is_private_use(c: char) -> bool {
    matches!(u32::from(c), 0xE000..=0xF8FF | 0xF_0000..=0xF_FFFD | 0x10_0000..=0x10_FFFD)
}

/// 片段：同一基线上连续的一串字形。
struct Fragment {
    text: String,
    x0: f32,
    x1: f32,
    baseline: f32,
    size: f32,
    rotated: bool,
    /// 竖排 / 旋转的片段的外接框（纵向范围）。
    top: f32,
    bottom: f32,
}

impl Fragment {
    fn start(glyph: &PageGlyph) -> Self {
        let mut fragment = Self {
            text: String::new(),
            x0: glyph.x,
            x1: glyph.x,
            baseline: glyph.y,
            size: glyph.size,
            rotated: glyph.rotated,
            top: glyph.y - glyph.size * ASCENT,
            bottom: glyph.y + glyph.size * (1.0 - ASCENT),
        };
        fragment.push(glyph);
        fragment
    }

    fn push(&mut self, glyph: &PageGlyph) {
        match &glyph.text {
            Some(text) => self.text.push_str(text),
            None => self.text.push('\u{FFFD}'),
        }
        self.x0 = self.x0.min(glyph.x);
        self.x1 = self.x1.max(glyph.x + glyph.advance);
        self.size = self.size.max(glyph.size);
        self.top = self.top.min(glyph.y - glyph.size * ASCENT);
        self.bottom = self.bottom.max(glyph.y + glyph.size * (1.0 - ASCENT));
    }

    /// `glyph` 能否接在这一段后面：同一基线、往右接续、字距不大。返回要不要先补空格。
    fn accepts(&self, glyph: &PageGlyph) -> Option<bool> {
        if self.rotated || glyph.rotated {
            return (self.rotated && glyph.rotated).then_some(false);
        }
        let size = self.size.max(glyph.size).max(0.1);
        if (glyph.y - self.baseline).abs() > (BASELINE_TOLERANCE * size).max(0.5) {
            return None;
        }
        let gap = glyph.x - self.x1;
        if gap < -0.5 * size || gap > TAB_GAP * size {
            return None;
        }
        let boundary_space = self.text.ends_with(char::is_whitespace)
            || glyph
                .text
                .as_deref()
                .is_some_and(|text| text.starts_with(char::is_whitespace));
        Some(gap > SPACE_GAP * size && !boundary_space)
    }
}

/// 把一页的字形排成段落与行。`page_height` 用于乱序判定。
pub(crate) fn layout(glyphs: &[PageGlyph], page_height: f32) -> PageText {
    let fragments = fragments(glyphs);
    let lines = merge_lines(fragments);
    let out_of_order = out_of_order(&lines, page_height);
    PageText {
        paragraphs: paragraphs(lines),
        out_of_order,
    }
}

fn fragments(glyphs: &[PageGlyph]) -> Vec<Fragment> {
    let mut out: Vec<Fragment> = Vec::new();
    for glyph in glyphs {
        if glyph.size.is_nan() || glyph.size <= 0.0 {
            continue;
        }
        if let Some(current) = out.last_mut()
            && let Some(space) = current.accepts(glyph)
        {
            if space {
                current.text.push(' ');
            }
            current.push(glyph);
            continue;
        }
        // 单独的空白字形不起新段。
        if glyph
            .text
            .as_deref()
            .is_some_and(|text| text.chars().all(char::is_whitespace))
        {
            continue;
        }
        out.push(Fragment::start(glyph));
    }
    out
}

/// 同一基线的片段并成行（行序是第一段出现的顺序）。
fn merge_lines(fragments: Vec<Fragment>) -> Vec<Line> {
    // 行（片段列表）与按基线分桶的索引（1 pt 一桶，查邻近几桶）。
    let mut groups: Vec<Vec<Fragment>> = Vec::new();
    let mut buckets: std::collections::HashMap<i64, Vec<usize>> = std::collections::HashMap::new();
    for fragment in fragments {
        let text_empty = fragment.text.trim().is_empty();
        if text_empty {
            continue;
        }
        if fragment.rotated {
            groups.push(vec![fragment]);
            continue;
        }
        let key = fragment.baseline.round() as i64;
        let reach = ((BASELINE_TOLERANCE * fragment.size).max(0.5).ceil() as i64).min(64);
        let mut found = None;
        'search: for bucket in key - reach..=key + reach {
            if let Some(candidates) = buckets.get(&bucket) {
                for &index in candidates {
                    let line = &groups[index][0];
                    let size = line.size.max(fragment.size).max(0.1);
                    let similar = line.size.min(fragment.size) * 2.0 >= size;
                    if similar
                        && (line.baseline - fragment.baseline).abs()
                            <= (BASELINE_TOLERANCE * size).max(0.5)
                        && found.is_none_or(|current| index < current)
                    {
                        found = Some(index);
                        if bucket >= key {
                            break 'search;
                        }
                    }
                }
            }
        }
        match found {
            Some(index) => groups[index].push(fragment),
            None => {
                buckets.entry(key).or_default().push(groups.len());
                groups.push(vec![fragment]);
            }
        }
    }
    groups.into_iter().filter_map(join_line).collect()
}

/// 一行的片段按横坐标连起来。
fn join_line(mut fragments: Vec<Fragment>) -> Option<Line> {
    let rotated = fragments.first()?.rotated;
    if !rotated {
        fragments.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    }
    let mut text = String::new();
    let mut previous: Option<&Fragment> = None;
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    let mut size: f32 = 0.0;
    let baseline = fragments[0].baseline;
    for fragment in &fragments {
        if let Some(prev) = previous {
            let unit = prev.size.max(fragment.size).max(0.1);
            let gap = fragment.x0 - prev.x1;
            if !rotated && gap < -0.5 * unit && fragment.text == prev.text {
                // 重复绘制（假粗体、阴影）：丢掉。
                continue;
            }
            if !rotated && gap > TAB_GAP * unit {
                text.push('\t');
            } else if !rotated
                && gap > SPACE_GAP * unit
                && !text.ends_with(char::is_whitespace)
                && !fragment.text.starts_with(char::is_whitespace)
            {
                text.push(' ');
            }
        }
        text.push_str(&fragment.text);
        x0 = x0.min(fragment.x0);
        x1 = x1.max(fragment.x1);
        y0 = y0.min(fragment.top);
        y1 = y1.max(fragment.bottom);
        size = size.max(fragment.size);
        previous = Some(fragment);
    }
    let text = text.trim_end().to_string();
    if text.trim().is_empty() {
        return None;
    }
    if rotated {
        // 旋转的段：x 方向的范围按字号粗估（横坐标是起点）。
        x1 = x1.max(x0 + size);
    }
    Some(Line {
        text,
        x0,
        y0,
        x1,
        y1,
        baseline,
        size,
        rotated,
    })
}

fn out_of_order(lines: &[Line], page_height: f32) -> bool {
    let threshold = (page_height * 0.25).max(1.0);
    lines.windows(2).enumerate().any(|(index, pair)| {
        let jump = pair[0].baseline - pair[1].baseline;
        !pair[0].rotated
            && !pair[1].rotated
            && jump > threshold
            && jump > 5.0 * pair[0].size.max(pair[1].size)
            && lines.len() - (index + 1) >= 3
    })
}

fn paragraphs(lines: Vec<Line>) -> Vec<Paragraph> {
    let mut out: Vec<Paragraph> = Vec::new();
    for line in lines {
        let starts_new = match out.last().and_then(|paragraph| paragraph.lines.last()) {
            None => true,
            Some(prev) => {
                let unit = prev.size.max(line.size).max(0.1);
                let dy = line.baseline - prev.baseline;
                let ratio = prev.size.max(line.size) / prev.size.min(line.size).max(0.1);
                prev.rotated != line.rotated
                    || line.rotated
                    || dy <= 0.0
                    || dy > PARAGRAPH_GAP * unit
                    || ratio > 1.3
                    || out
                        .last()
                        .is_some_and(|p| p.lines.len() >= PARAGRAPH_MAX_LINES)
            }
        };
        if starts_new {
            out.push(Paragraph { lines: vec![line] });
        } else if let Some(paragraph) = out.last_mut() {
            paragraph.lines.push(line);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glyphs(text: &str, x: f32, y: f32, size: f32) -> Vec<PageGlyph> {
        let advance = size * 0.5;
        text.chars()
            .enumerate()
            .map(|(index, c)| PageGlyph {
                text: Some(c.to_string()),
                x: x + advance * index as f32,
                y,
                size,
                advance,
                rotated: false,
            })
            .collect()
    }

    fn texts(page: &PageText) -> Vec<Vec<String>> {
        page.paragraphs
            .iter()
            .map(|p| p.lines.iter().map(|l| l.text.clone()).collect())
            .collect()
    }

    // REQ: PRS-003（同一基线上相隔较远的几段用制表符连成一行；表格按列画也落在同一行；段落按行距分）
    #[test]
    fn prs_003_layout_joins_same_baseline_with_tabs_and_splits_paragraphs() {
        let mut all = Vec::new();
        // 表格按列绘制：先画第一列两格，再画第二列两格
        all.extend(glyphs("账号", 72.0, 100.0, 10.0));
        all.extend(glyphs("口令", 72.0, 112.0, 10.0));
        all.extend(glyphs("admin", 200.0, 100.0, 10.0));
        all.extend(glyphs("P@ss", 200.0, 112.0, 10.0));
        // 隔开一段距离的新段落
        all.extend(glyphs("second", 72.0, 160.0, 10.0));
        let page = layout(&all, 842.0);
        assert_eq!(
            texts(&page),
            [vec!["账号\tadmin", "口令\tP@ss"], vec!["second"]]
        );
        assert!(!page.out_of_order);
        let line = &page.paragraphs[0].lines[0];
        assert_eq!((line.x0, line.y0), (72.0, 92.0));
        assert!(line.x1 >= 200.0 + 5.0 * 4.0);
        // 小字距补空格、相接的不补
        let mut words = glyphs("ab", 72.0, 300.0, 10.0);
        words.extend(glyphs("cd", 72.0 + 10.0 + 3.0, 300.0, 10.0));
        words.extend(glyphs("ef", 72.0 + 23.0, 300.0, 10.0));
        let page = layout(&words, 842.0);
        assert_eq!(texts(&page), [vec!["ab cdef"]]);
    }

    // REQ: PRS-007（行序往上大幅回跳且其后还有内容：可能乱序）
    #[test]
    fn prs_007_layout_flags_big_upward_jumps() {
        let mut all = Vec::new();
        for (index, y) in [100.0, 112.0, 124.0, 700.0, 712.0].iter().enumerate() {
            all.extend(glyphs(&format!("left{index}"), 72.0, *y, 10.0));
        }
        for (index, y) in [106.0, 118.0, 130.0, 142.0].iter().enumerate() {
            all.extend(glyphs(&format!("right{index}"), 320.0, *y, 10.0));
        }
        assert!(layout(&all, 842.0).out_of_order);
        let ordered = glyphs("only", 72.0, 100.0, 10.0);
        assert!(!layout(&ordered, 842.0).out_of_order);
    }

    // REQ: PRS-007（乱码页：映射不出与私用区合计超过 30% 且至少 8 个）
    #[test]
    fn prs_007_garbled_needs_ratio_and_count() {
        let mut page = glyphs("abcdefghijklmnop", 0.0, 10.0, 10.0);
        for glyph in page.iter_mut().take(7) {
            glyph.text = None;
        }
        assert!(!garbled(&page), "7 个不够");
        page[7].text = Some("\u{E001}".into());
        assert!(garbled(&page), "8 / 16");
        let mut long = glyphs(&"x".repeat(100), 0.0, 10.0, 10.0);
        for glyph in long.iter_mut().take(20) {
            glyph.text = Some("\u{FFFD}".into());
        }
        assert!(!garbled(&long), "20% 不算");
    }
}
