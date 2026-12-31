//! 状态只复用同一装配输入算出的摘要。规则包与词典从两个当前快照核对原值。

use std::collections::VecDeque;
use std::sync::{LazyLock, Mutex};

use sha2::{Digest, Sha256};

use super::ruleset::{
    ACTIVE_PACK_SOURCES, DISABLED_RULES, RulesetOptions, active_ruleset_with_options,
};
use super::store::{DictTable, visit_dictionaries};
use crate::infra::db::{Query, SqlError, hex_lower};

#[cfg(test)]
thread_local! {
    // 摘要读取失败一次。完整装配仍能读取同一个快照。
    static FAIL_SNAPSHOT_READ: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[derive(Clone)]
pub(super) struct RuleSummary {
    pub(super) fingerprint: String,
    pub(super) yara_rules: u32,
}

impl RuleSummary {
    pub(super) fn assemble(
        global: &Query<'_>,
        project: &Query<'_>,
        options: RulesetOptions,
    ) -> Result<Self, SqlError> {
        let rules = active_ruleset_with_options(global, Some(project), options)?.ruleset;
        Ok(Self {
            fingerprint: hex_lower(&rules.fingerprint()),
            yara_rules: rules.yara_rules().len() as u32,
        })
    }
}

fn feed(hash: &mut Sha256, value: &str) {
    hash.update((value.len() as u64).to_be_bytes());
    hash.update(value.as_bytes());
}

fn builtin_input_digest() -> String {
    hex_lower(&clairmap_rules::builtin::status_input_digest())
}

fn builtin_summary(options: RulesetOptions) -> Option<RuleSummary> {
    static SUMMARIES: LazyLock<Option<[RuleSummary; 3]>> = LazyLock::new(|| {
        read_builtin_summaries(include_str!("builtin-status.txt"), &builtin_input_digest())
    });
    SUMMARIES
        .as_ref()
        .map(|rows| rows[usize::from(u8::from(options.relax_level))].clone())
}

fn read_builtin_summaries(text: &str, input_digest: &str) -> Option<[RuleSummary; 3]> {
    let mut lines = text.lines();
    if lines.next()? != input_digest {
        return None;
    }
    let summaries = lines
        .map(|line| {
            let (fingerprint, yara_rules) = line.split_once(' ')?;
            (fingerprint.len() == 64
                && fingerprint
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
            .then_some(())?;
            Some(RuleSummary {
                fingerprint: fingerprint.to_owned(),
                yara_rules: yara_rules.parse().ok()?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    summaries.try_into().ok()
}

#[derive(PartialEq, Eq)]
struct CacheKey {
    digest: [u8; 32],
    options: RulesetOptions,
}

// 逐行散列实际内容，不在缓存里存原文或依赖登记摘要、审计计数与库修订号。
struct Inputs {
    hash: Sha256,
    customized: bool,
}

impl Inputs {
    fn row(&mut self, fields: &[&str]) -> Result<bool, SqlError> {
        self.customized = true;
        self.hash.update([1]);
        for field in fields {
            feed(&mut self.hash, field);
        }
        Ok(true)
    }

    fn finish_group(&mut self) {
        self.hash.update([0]);
    }
}

fn snapshot_key(
    global: &Query<'_>,
    project: &Query<'_>,
    options: RulesetOptions,
) -> Result<(CacheKey, bool), SqlError> {
    #[cfg(test)]
    if FAIL_SNAPSHOT_READ.with(|flag| flag.replace(false)) {
        return Err(SqlError::row_shape(0));
    }
    let mut inputs = Inputs {
        hash: Sha256::new(),
        customized: false,
    };
    global.for_each(ACTIVE_PACK_SOURCES, &[], |row| {
        inputs.row(&[row.get_str(0)?, row.get_str(1)?])
    })?;
    inputs.finish_group();
    global.for_each(DISABLED_RULES, &[], |row| inputs.row(&[row.get_str(0)?]))?;
    inputs.finish_group();
    for (db, table) in [(global, DictTable::Global), (project, DictTable::Project)] {
        // 保留禁用行。模型词表的撤销哨兵以行存在为准，且模型词表核对其他登记字段。
        visit_dictionaries(db, table, |row| {
            let signed = if row.get_i64(5)? == 0 { "0" } else { "1" };
            let enabled = if row.get_i64(6)? == 0 { "0" } else { "1" };
            inputs.row(&[
                row.get_str(0)?,
                row.get_str(1)?,
                row.get_str(2)?,
                row.get_str(3)?,
                row.get_str(4)?,
                signed,
                enabled,
            ])
        })?;
        inputs.finish_group();
    }
    let digest = inputs.hash.finalize().into();
    #[cfg(test)]
    let digest = if std::env::var_os("CLAIRMAP_TEST_IGNORE_RULE_SUMMARY_INPUTS").is_some() {
        [0; 32]
    } else {
        digest
    };
    Ok((CacheKey { digest, options }, inputs.customized))
}

pub(super) fn current(
    global: &Query<'_>,
    project: &Query<'_>,
    options: RulesetOptions,
) -> Result<RuleSummary, SqlError> {
    // 进程内跨窗口复用，最多十六项。只有摘要和固定长度的键；失配时重算，尾项淘汰。
    const LIMIT: usize = 16;
    static CACHE: Mutex<VecDeque<(CacheKey, RuleSummary)>> = Mutex::new(VecDeque::new());
    let (key, customized) = snapshot_key(global, project, options)?;
    if !customized && let Some(summary) = builtin_summary(options) {
        return Ok(summary);
    }
    {
        let mut cache = CACHE.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(index) = cache.iter().position(|(candidate, _)| *candidate == key)
            && let Some(entry) = cache.remove(index)
        {
            let summary = entry.1.clone();
            cache.push_front(entry);
            return Ok(summary);
        }
    }
    let summary = RuleSummary::assemble(global, project, options)?;
    let mut cache = CACHE.lock().unwrap_or_else(|error| error.into_inner());
    cache.retain(|(candidate, _)| *candidate != key);
    if cache.len() == LIMIT {
        cache.pop_back();
    }
    cache.push_front((key, summary.clone()));
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::ingest::test_support::TestProject;

    #[test]
    fn ext_002_status_propagates_digest_read_failure() {
        let p = TestProject::new();
        p.session
            .db
            .read(|project| {
                Ok(p.runtime.global.read(|global| {
                    let options = RulesetOptions::default();
                    FAIL_SNAPSHOT_READ.with(|flag| flag.set(true));
                    assert!(current(global, project, options).is_err());
                    let restored = current(global, project, options)?;
                    assert_eq!(
                        restored.fingerprint,
                        RuleSummary::assemble(global, project, options)?.fingerprint
                    );
                    Ok(())
                }))
            })
            .expect("读项目库")
            .expect("读全局库");
    }

    #[test]
    fn ext_002_installed_builtin_summary_is_bound_to_its_contents() {
        let file = include_str!("builtin-status.txt");
        assert!(read_builtin_summaries(file, &"0".repeat(64)).is_none());
        let p = TestProject::new();
        p.session
            .db
            .read(|project| {
                Ok(p.runtime.global.read(|global| {
                    for level in 0..3 {
                        for model_dictionary in [false, true] {
                            let options = RulesetOptions {
                                model_dictionary,
                                relax_level: level.try_into().expect("放宽档位"),
                            };
                            let actual = RuleSummary::assemble(global, project, options)?;
                            let embedded = builtin_summary(options).expect("内置摘要必须命中");
                            assert!(
                                actual.fingerprint == embedded.fingerprint
                                    && actual.yara_rules == embedded.yara_rules,
                                "档位 {level} 的内置摘要应与完整装配一致"
                            );
                        }
                    }
                    Ok(())
                }))
            })
            .expect("读项目库")
            .expect("读全局库");
    }
}
