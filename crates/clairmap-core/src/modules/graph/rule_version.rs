//! 图谱目标的规则证明。抽取与图谱共用装配输入的修订校验。

use crate::infra::db::{Query, SqlError, Tx};
use crate::modules::extract;
pub(super) use crate::modules::extract::RuleProof;

const KEY: &str = "grf_rule_proof_v1";

pub(super) fn save(tx: &mut Tx<'_>, proof: &RuleProof) -> Result<(), SqlError> {
    proof.save(tx, KEY)
}

pub(super) fn verified(
    global: &Query<'_>,
    project: &Query<'_>,
) -> Result<Option<RuleProof>, SqlError> {
    extract::verified_rule_proof(KEY, global, project)
}

pub(super) fn stored(project: &Query<'_>) -> Result<Option<RuleProof>, SqlError> {
    extract::stored_rule_proof(KEY, project)
}

pub(super) fn current(global: &Query<'_>, project: &Query<'_>) -> Result<Option<String>, SqlError> {
    Ok(verified(global, project)?.map(|p| p.fingerprint))
}

#[cfg(test)]
pub(super) fn remove_proof_for_test(tx: &mut Tx<'_>) -> Result<(), SqlError> {
    crate::infra::db::meta_set(tx, KEY, "").map(|_| ())
}
