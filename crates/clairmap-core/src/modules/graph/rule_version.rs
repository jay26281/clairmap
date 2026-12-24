//! 图谱目标的规则证明。抽取与图谱共用装配输入的修订校验。
//!
//! 自动抽取不带模型词表，用户发起的重抽带。资料按它自己抽取时的选项仍是当前规则，就照常发布，
//! 所以有词表的项目同时有两个有效指纹。两份证明绑定同一组装配输入：规则或词表一变，两份一起失效。

use crate::infra::db::{Query, SqlError, Tx};
pub(super) use crate::modules::extract::RuleProof;
use crate::modules::extract::{self, FingerprintUse, RulesetOptions};
use clairmap_contracts::rulepack::RelaxLevel;

/// 用户重抽所用指纹的证明。没有模型词表时，自动抽取也是这一个。
const KEY: &str = "grf_rule_proof_v1";
/// 自动抽取所用指纹的证明，只在它与上一个不同时使用。旧版程序不认识这个键，会忽略它。
const AUTOMATIC_KEY: &str = "grf_rule_proof_automatic_v1";

/// 当前仍有效的规则指纹，检查点的目标在最前。
#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct ValidRules(Vec<RuleProof>);

impl ValidRules {
    pub(super) fn contains(&self, fingerprint: &str) -> bool {
        self.0.iter().any(|proof| proof.fingerprint == fingerprint)
    }

    pub(super) fn target(&self) -> Option<&str> {
        self.0.first().map(|proof| proof.fingerprint.as_str())
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    #[cfg(test)]
    pub(super) fn has_automatic(&self) -> bool {
        self.0.len() > 1
    }

    #[cfg(test)]
    pub(super) fn for_test(proof: Option<RuleProof>) -> Self {
        Self(proof.into_iter().collect())
    }

    pub(super) fn into_fingerprints(self) -> Vec<String> {
        self.0.into_iter().map(|proof| proof.fingerprint).collect()
    }

    /// 供 SQL 的 `json_each` 使用。
    pub(super) fn json(&self) -> Result<String, SqlError> {
        let fingerprints: Vec<_> = self.0.iter().map(|proof| &proof.fingerprint).collect();
        serde_json::to_string(&fingerprints).map_err(|_| SqlError::row_shape(0))
    }
}

pub(super) fn stored(project: &Query<'_>) -> Result<Option<RuleProof>, SqlError> {
    extract::stored_rule_proof(KEY, project)
}

/// 还缺的一份证明。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Missing {
    key: &'static str,
    options: RulesetOptions,
}

/// 已证明仍有效的指纹。缺证明的那个不在里面。
pub(super) fn valid(global: &Query<'_>, project: &Query<'_>) -> Result<ValidRules, SqlError> {
    Ok(inspect(global, project, None)?.0)
}

/// 两份证明都齐时才返回。缺一份时有的资料还判断不了，不能据此写结论。
pub(super) fn complete(
    global: &Query<'_>,
    project: &Query<'_>,
) -> Result<Option<ValidRules>, SqlError> {
    let (rules, missing) = inspect(global, project, None)?;
    Ok(missing.is_none().then_some(rules))
}

/// 还缺哪一份证明，先补用户重抽所用的那份。
pub(super) fn missing(
    global: &Query<'_>,
    project: &Query<'_>,
    relax: Option<RelaxLevel>,
) -> Result<Option<Missing>, SqlError> {
    Ok(inspect(global, project, relax)?.1)
}

/// 装配输入只核对一次：两份证明绑定同一组输入，一份有效，另一份比对即可。
fn inspect(
    global: &Query<'_>,
    project: &Query<'_>,
    relax: Option<RelaxLevel>,
) -> Result<(ValidRules, Option<Missing>), SqlError> {
    let target = stored(project)?;
    let automatic = extract::stored_rule_proof(AUTOMATIC_KEY, project)?;
    let relax_level = relax
        .or(target.as_ref().map(|proof| proof.options.relax_level))
        .unwrap_or_default();
    let target = match target {
        Some(proof) if proof.matches(global, project)? => Some(proof),
        _ => None,
    };
    let automatic = match (&target, automatic) {
        (Some(target), Some(proof)) => proof.same_inputs(target).then_some(proof),
        (None, Some(proof)) => proof.matches(global, project)?.then_some(proof),
        (_, None) => None,
    };
    // 词表读不出来时算不出带词表的指纹，自动抽取仍照常发布。已有的证明不受影响。
    let certified = target
        .as_ref()
        .is_some_and(|proof| proof.options.model_dictionary);
    let model_dictionary = extract::has_model_dictionary(project)?
        && (certified || extract::check_model_dictionary(project).is_ok());
    let options = RulesetOptions {
        model_dictionary,
        relax_level,
    };
    let settled = target.as_ref().is_some_and(|proof| {
        proof.options.relax_level == relax_level
            && (proof.options.model_dictionary || !options.model_dictionary)
    });
    let missing = if !settled {
        Some(Missing { key: KEY, options })
    } else if options != RulesetOptions::default() && automatic.is_none() {
        Some(Missing {
            key: AUTOMATIC_KEY,
            options: RulesetOptions::default(),
        })
    } else {
        None
    };
    let automatic = automatic.filter(|proof| {
        target
            .as_ref()
            .is_none_or(|target| target.fingerprint != proof.fingerprint)
    });
    let rules = target.into_iter().chain(automatic).collect();
    Ok((ValidRules(rules), missing))
}

/// 补一份证明。先用抽取已经核对过的，都不合适才装配一次规则集。
pub(super) fn certify(
    global: &Query<'_>,
    project: &Query<'_>,
    missing: Missing,
) -> Result<RuleProof, SqlError> {
    let wanted = missing.options;
    let layered = extract::has_model_dictionary(project)?;
    let suits = |options: RulesetOptions| {
        options.relax_level == wanted.relax_level
            && (options.model_dictionary == wanted.model_dictionary || !layered)
    };
    let mut proof =
        extract::verified_rule_proof(KEY, global, project)?.filter(|proof| suits(proof.options));
    if proof.is_none() {
        for (fingerprint, _) in extract::fingerprint_counts(project)? {
            proof = extract::extraction_proof(global, project, &fingerprint)?
                .filter(|proof| suits(proof.options));
            if proof.is_some() {
                break;
            }
        }
    }
    if let Some(mut proof) = proof {
        proof.options = wanted;
        return Ok(proof);
    }
    let fingerprint =
        extract::cached_fingerprint(global, project, FingerprintUse::Extraction(wanted), || {
            let active = extract::active_ruleset_with_options(global, Some(project), wanted)?;
            Ok(crate::infra::db::hex_lower(&active.ruleset.fingerprint()))
        })?;
    RuleProof::certify(global, project, fingerprint, wanted)
}

/// 不靠已存的证明算出全部有效指纹，用户重抽所用的在最前。可能要装配规则集。
pub(super) fn computed(global: &Query<'_>, project: &Query<'_>) -> Result<Vec<String>, SqlError> {
    let (rules, missing) = inspect(global, project, None)?;
    let Some(missing) = missing else {
        return Ok(rules.into_fingerprints());
    };
    let mut fingerprints = vec![if missing.key == KEY {
        certify(global, project, missing)?.fingerprint
    } else {
        rules.target().unwrap_or_default().to_owned()
    }];
    if missing.key == AUTOMATIC_KEY || missing.options != RulesetOptions::default() {
        let automatic = Missing {
            key: AUTOMATIC_KEY,
            options: RulesetOptions::default(),
        };
        let automatic = certify(global, project, automatic)?.fingerprint;
        if !fingerprints.contains(&automatic) {
            fingerprints.push(automatic);
        }
    }
    Ok(fingerprints)
}

/// 改写用户重抽的那份时，原来那份若正是自动抽取的，挪过去接着用，不必重新装配。
pub(super) fn save(
    tx: &mut Tx<'_>,
    global: &Query<'_>,
    missing: Missing,
    proof: &RuleProof,
) -> Result<(), SqlError> {
    if missing.key == KEY
        && proof.options != RulesetOptions::default()
        && let Some(previous) = extract::verified_rule_proof(KEY, global, &tx.query_view())?
        && previous.options == RulesetOptions::default()
    {
        previous.save(tx, AUTOMATIC_KEY)?;
    }
    proof.save(tx, missing.key)
}

#[cfg(test)]
pub(super) fn save_target_for_test(tx: &mut Tx<'_>, proof: &RuleProof) -> Result<(), SqlError> {
    proof.save(tx, KEY)
}

#[cfg(test)]
pub(super) fn remove_proof_for_test(tx: &mut Tx<'_>) -> Result<(), SqlError> {
    crate::infra::db::meta_set(tx, KEY, "").map(|_| ())
}

/// 旧版程序留下的样子：主证明是自动抽取的那一份，第二份没有。
#[cfg(test)]
pub(super) fn keep_automatic_only_for_test(tx: &mut Tx<'_>) -> Result<(), SqlError> {
    let automatic = extract::stored_rule_proof(AUTOMATIC_KEY, &tx.query_view())?;
    automatic.expect("夹具须有第二份证明").save(tx, KEY)?;
    crate::infra::db::meta_set(tx, AUTOMATIC_KEY, "").map(|_| ())
}

/// 引擎换版以后的样子：已存的抽取与发布都按旧指纹，证明还在，但对不上当前程序。
#[cfg(test)]
pub(super) fn age_for_test(tx: &mut Tx<'_>) -> Result<(), SqlError> {
    let old = "0".repeat(64);
    for key in [KEY, AUTOMATIC_KEY] {
        let text = crate::infra::db::meta_get(&tx.query_view(), key)?.unwrap_or_default();
        if text.is_empty() {
            continue;
        }
        let mut proof: serde_json::Value = serde_json::from_str(&text).unwrap();
        proof["fingerprint"] = old.as_str().into();
        proof["global"] = old.as_str().into();
        crate::infra::db::meta_set(tx, key, &proof.to_string())?;
    }
    for sql in [
        // xtask-allow(R1): 测试造旧版引擎留下的抽取状态
        "UPDATE ext_doc_state SET ruleset_fp=?1",
        "UPDATE grf_doc_projection SET published_ruleset=?1,
         published_input=json_set(published_input,'$.ruleset_fp',?1) WHERE state='current'",
        "UPDATE grf_projection_state SET target_input=?1",
    ] {
        tx.execute(sql, &[old.as_str().into()])?;
    }
    Ok(())
}
