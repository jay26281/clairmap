//! 各规则必须在命中前后出现的词（`rules.context.required`）。只读规则包里的这一项，不编译整套规则。

use std::collections::HashMap;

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

    /// 规则写了必需词，而这几段文本里都没有。
    pub fn lacks(&self, rule: &str, texts: &[&str]) -> bool {
        self.0
            .get(rule)
            .is_some_and(|context| !texts.iter().any(|text| context.has_required(text)))
    }
}
