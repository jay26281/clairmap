//! 块级字面量门控（裁决 V4、D101 第 3 点）。
//!
//! 全部规则的字面量（正则的必需字面量、关键词规则的词条）与 `context.required` 的词进同一个
//! Aho-Corasick 自动机，ASCII 大小写不敏感。每个块先扫一遍：一条规则只有在它的某个字面量出现在块里、
//! 并且（如果它有必需词）某个必需词也出现在块里时才需要跑。没有可用字面量的规则不进门控，每个块都跑。
//!
//! 可靠性：门控只会多跑、不会漏跑——正则的必需字面量是“每次命中都必然以其中之一开头（或结尾）”的集合，
//! 必需词是“不出现就不产出”的词，两者都只按“块里有没有”判断，不看位置。

use std::collections::{HashMap, HashSet};

use aho_corasick::AhoCorasick;

/// 每个规则两位：字面量命中（`2 * i`）与必需词命中（`2 * i + 1`）。
#[derive(Debug, Clone, Default)]
pub(crate) struct GateHits {
    words: Vec<u64>,
}

impl GateHits {
    pub(crate) fn new(rule_count: usize) -> Self {
        Self {
            words: vec![0; rule_count.div_ceil(32)],
        }
    }

    fn set(&mut self, bit: usize) {
        self.words[bit / 64] |= 1 << (bit % 64);
    }

    fn get(&self, bit: usize) -> bool {
        self.words
            .get(bit / 64)
            .is_some_and(|word| word & (1 << (bit % 64)) != 0)
    }

    pub(crate) fn literal_hit(&self, rule: usize) -> bool {
        self.get(2 * rule)
    }

    pub(crate) fn required_hit(&self, rule: usize) -> bool {
        self.get(2 * rule + 1)
    }

    /// 有没有任何一个字面量命中（偶数位）。
    pub(crate) fn any_literal_hit(&self) -> bool {
        self.words
            .iter()
            .any(|word| word & 0x5555_5555_5555_5555 != 0)
    }
}

/// 建好的门控自动机。
pub(crate) struct Gate {
    ac: AhoCorasick,
    /// 每个模式属于哪些规则、是字面量（假）还是必需词（真）。
    owners: Vec<Vec<(usize, bool)>>,
}

impl Gate {
    /// 扫一块文本，把命中的位记进 `hits`（不清空原来的位）。
    pub(crate) fn scan(&self, text: &[u8], hits: &mut GateHits) {
        for hit in self.ac.find_overlapping_iter(text) {
            for &(rule, required) in &self.owners[hit.pattern().as_usize()] {
                hits.set(2 * rule + usize::from(required));
            }
        }
    }

    /// 扫一块文本一遍，同时记两种位：`hits` 是块里的全部命中；`head` 是给前一块的跨块匹配用的，
    /// 只记终点不超过该规则拼接长度（`stitch_of`）的命中。
    pub(crate) fn scan_with_head(
        &self,
        text: &[u8],
        hits: &mut GateHits,
        head: &mut GateHits,
        stitch_of: impl Fn(usize) -> usize,
    ) {
        for hit in self.ac.find_overlapping_iter(text) {
            let hit_end = hit.end();
            for &(rule, required) in &self.owners[hit.pattern().as_usize()] {
                let bit = 2 * rule + usize::from(required);
                hits.set(bit);
                if hit_end <= stitch_of(rule) {
                    head.set(bit);
                }
            }
        }
    }
}

/// 门控自动机的模式总数上限。超过的规则不进门控（宁可慢不可漏）。
pub(crate) const MAX_GATE_PATTERNS: usize = 8_192;

/// 门控自动机的构建：同样的字面量只放一个模式。
#[derive(Default)]
pub(crate) struct GateBuilder {
    patterns: Vec<Vec<u8>>,
    owners: Vec<Vec<(usize, bool)>>,
    ids: HashMap<Vec<u8>, usize>,
}

impl GateBuilder {
    /// 给规则 `rule` 登记一批字面量（`required` 为假）或必需词（为真）。
    /// 放不下（模式总数到上限）时一个都不放，返回假：调用方让这条规则不进门控。
    pub(crate) fn add(&mut self, rule: usize, literals: &[Vec<u8>], required: bool) -> bool {
        let fresh = literals
            .iter()
            .filter(|literal| !self.ids.contains_key(*literal))
            .collect::<HashSet<_>>()
            .len();
        if self.patterns.len() + fresh > MAX_GATE_PATTERNS {
            return false;
        }
        for literal in literals {
            let id = match self.ids.get(literal) {
                Some(&id) => id,
                None => {
                    let id = self.patterns.len();
                    self.patterns.push(literal.clone());
                    self.owners.push(Vec::new());
                    self.ids.insert(literal.clone(), id);
                    id
                }
            };
            if !self.owners[id].contains(&(rule, required)) {
                self.owners[id].push((rule, required));
            }
        }
        true
    }

    /// 撤掉下标不小于 `rule_count` 的规则的登记（一个包整包撤回时用）：再也没有归属者的模式一并去掉。
    pub(crate) fn truncate(&mut self, rule_count: usize) {
        let patterns = std::mem::take(&mut self.patterns);
        let owners = std::mem::take(&mut self.owners);
        self.ids.clear();
        for (pattern, mut owners) in patterns.into_iter().zip(owners) {
            owners.retain(|(rule, _)| *rule < rule_count);
            if owners.is_empty() {
                continue;
            }
            self.ids.insert(pattern.clone(), self.patterns.len());
            self.patterns.push(pattern);
            self.owners.push(owners);
        }
    }

    pub(crate) fn build(self) -> Option<Gate> {
        if self.patterns.is_empty() {
            return None;
        }
        // 重叠扫描只支持 Standard；它的构建在一个节点下有大量子节点（模式共享前缀）时是平方级的，
        // 所以模式总数有上限（[`MAX_GATE_PATTERALS`]），超出的规则不进门控。
        let ac = AhoCorasick::builder()
            .ascii_case_insensitive(true)
            .build(&self.patterns)
            .ok()?;
        Some(Gate {
            ac,
            owners: self.owners,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ext_004_gate_bits_are_per_rule_and_case_insensitive() {
        let mut builder = GateBuilder::default();
        assert!(builder.add(
            0,
            &[b"password".to_vec(), "密码".as_bytes().to_vec()],
            false
        ));
        assert!(builder.add(0, &[b"jdbc".to_vec()], true));
        assert!(
            builder.add(1, &[b"password".to_vec()], false),
            "同样的字面量只有一个模式"
        );
        let gate = builder.build().expect("自动机");
        let mut hits = GateHits::new(2);
        gate.scan(b"PASSWORD is here", &mut hits);
        assert!(hits.literal_hit(0) && hits.literal_hit(1));
        assert!(!hits.required_hit(0));
        assert!(hits.any_literal_hit());
        let mut hits = GateHits::new(2);
        gate.scan("密码：123456".as_bytes(), &mut hits);
        assert!(hits.literal_hit(0) && !hits.literal_hit(1));
        gate.scan("JDBC url".as_bytes(), &mut hits);
        assert!(hits.required_hit(0));
        let mut hits = GateHits::new(2);
        gate.scan(b"nothing relevant", &mut hits);
        assert!(!hits.any_literal_hit());
        // 重叠扫描把互相重叠的字面量都找出来。
        let mut shared = GateBuilder::default();
        assert!(shared.add(0, &[b"ab".to_vec(), b"bcd".to_vec()], false));
        assert!(shared.add(1, &[b"abc".to_vec()], false));
        let shared_gate = shared.build().expect("自动机");
        let mut hits = GateHits::new(2);
        shared_gate.scan(b"abcd", &mut hits);
        assert!(hits.literal_hit(0) && hits.literal_hit(1));
        // 一遍扫描同时记两种位：开头的位只记终点不超过该规则拼接长度的命中。
        let mut hits = GateHits::new(2);
        let mut head = GateHits::new(2);
        gate.scan_with_head(b"xxpassword yyyy", &mut hits, &mut head, |rule| {
            if rule == 0 { 13 } else { 9 }
        });
        assert!(hits.literal_hit(0) && hits.literal_hit(1));
        assert!(head.literal_hit(0), "password 在第 10 个字节结束");
        assert!(
            !head.literal_hit(1),
            "规则 1 只接 9 个字节时看不到 password"
        );
        assert!(GateBuilder::default().build().is_none());
        let big = GateHits::new(100);
        assert_eq!(big.words.len(), 4, "200 位要 4 个 64 位的字");
        // 模式总数到上限：一个都不放；已经在里面的不算新增。
        let mut capped = GateBuilder::default();
        let many: Vec<Vec<u8>> = (0..MAX_GATE_PATTERNS - 1)
            .map(|i| format!("p{i}").into_bytes())
            .collect();
        assert!(capped.add(0, &many, false));
        assert!(
            capped.add(1, &[many[0].clone(), b"last".to_vec()], false),
            "还放得下一个"
        );
        assert!(!capped.add(1, &[b"one".to_vec(), b"more".to_vec()], false));
        assert!(
            capped.add(1, &[b"last".to_vec()], false),
            "已经在里面的不算新增"
        );
        let full = capped.build().expect("自动机");
        let mut hits = GateHits::new(2);
        full.scan(b"p7 last one", &mut hits);
        assert!(hits.literal_hit(0) && hits.literal_hit(1));
    }

    #[test]
    fn ext_004_gate_truncate_drops_the_rules_of_a_withdrawn_pack() {
        // 规则 0、1 是留下的包，3–5 是撤回的包（预算用完）：撤回的登记都去掉，两个包共有的模式只归留下的规则。
        let mut builder = GateBuilder::default();
        assert!(builder.add(0, &[b"alpha".to_vec(), b"shared".to_vec()], false));
        assert!(builder.add(1, &[b"beta".to_vec()], true));
        assert!(builder.add(3, &[b"gamma".to_vec(), b"shared".to_vec()], false));
        assert!(builder.add(4, &[b"delta".to_vec()], true));
        assert!(builder.add(5, &[b"alpha".to_vec()], false));
        assert_eq!(builder.patterns.len(), 5);
        builder.truncate(3);
        assert_eq!(builder.patterns.len(), 3);
        // 撤回的包占的模式名额退回来：正好装满上限。
        let many: Vec<Vec<u8>> = (0..MAX_GATE_PATTERNS - 3)
            .map(|i| format!("q{i}").into_bytes())
            .collect();
        assert!(builder.add(2, &many, false));
        assert!(!builder.add(2, &[b"one".to_vec()], false));
        let gate = builder.build().expect("自动机");
        let mut hits = GateHits::new(6);
        gate.scan(b"alpha beta gamma delta shared", &mut hits);
        assert!(hits.literal_hit(0) && hits.required_hit(1));
        assert!(
            !hits.literal_hit(3) && !hits.required_hit(4) && !hits.literal_hit(5),
            "撤回的规则不再登记"
        );
        // 去掉全部登记之后没有模式，建不出自动机。
        let mut empty = GateBuilder::default();
        assert!(empty.add(7, &[b"x".to_vec()], false));
        empty.truncate(0);
        assert!(empty.patterns.is_empty() && empty.ids.is_empty());
        assert!(empty.build().is_none());
        // 什么都不撤时原样保留。
        let mut kept = GateBuilder::default();
        assert!(kept.add(4, &[b"x".to_vec(), b"y".to_vec()], false));
        kept.truncate(10);
        assert_eq!(kept.patterns.len(), 2);
        assert_eq!(kept.owners[0], vec![(4, false)]);
    }
}
