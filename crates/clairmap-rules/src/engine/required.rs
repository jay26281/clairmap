//! 各规则必须在命中前后出现的词（`rules.context.required`）。只读规则包里的这一项，不编译整套规则。

use std::collections::HashMap;
use std::ops::Range;

use clairmap_contracts::rulepack::RulePack;

use super::rule::CompiledContext;

/// 规则引用（`<包 ID>/<规则 ID>`）→ 它的必需词。没有必需词的规则不在里面。
#[derive(Clone, Default)]
pub struct RequiredWords(HashMap<String, CompiledContext>);

impl RequiredWords {
    /// 收下一个包里的规则。已有同名规则的不覆盖，所以先收内置包。
    pub fn add(&mut self, pack: &RulePack) {
        for rule in &pack.rules {
            let Some(context) = &rule.context else {
                continue;
            };
            let (context, _) = CompiledContext::new(context);
            if context.required > 0 {
                self.0
                    .entry(format!("{}/{}", pack.id, rule.id))
                    .or_insert(context);
            }
        }
    }

    /// 让这处命中成立的必需词不在命中所在行里时，返回离它最近的那一行里的必需词在 `text` 里的位置。
    /// 本行或 `label`（键名、列名）里有必需词时为空。窗口与匹配时相同；一样近取上一行。
    pub fn beside(
        &self,
        rule: &str,
        text: &str,
        hit: Range<usize>,
        label: &str,
    ) -> Option<Range<usize>> {
        let context = self.0.get(rule)?;
        if context.words(label, 0..label.len()).next().is_some() {
            return None;
        }
        context.beside(text, hit)
    }
}
