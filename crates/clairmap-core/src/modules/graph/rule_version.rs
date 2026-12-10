//! 发布时认证实际装配的规则指纹；只读快照只查输入版本，不编译或写库。

use std::sync::LazyLock;

use clairmap_contracts::ontology::{CANON_VERSION, ONTOLOGY_REVISION};
use clairmap_rules::{ENGINE_REVISION, ENGINE_VERSION, builtin};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::infra::db::{Query, SqlError, Tx, hex_lower, meta_get, meta_set};
use crate::modules::{audit, extract};

const KEY: &str = "grf_rule_proof_v1";

/// 发布程序换版、内嵌材料改变或官方签名密钥变化，旧证明均不可续用。
static EMBEDDED: LazyLock<[u8; 32]> = LazyLock::new(|| {
    let mut hash = Sha256::new();
    for n in [
        ENGINE_VERSION,
        ENGINE_REVISION,
        CANON_VERSION,
        ONTOLOGY_REVISION,
    ] {
        hash.update(n.to_be_bytes());
    }
    for (_, text) in builtin::packs().iter().chain(builtin::dictionaries()) {
        feed(&mut hash, text.as_bytes());
    }
    for text in [builtin::registry(), builtin::vocabulary()] {
        feed(&mut hash, text.as_bytes());
    }
    for (id, key) in extract::OFFICIAL_RULE_KEYS {
        feed(&mut hash, id.as_bytes());
        feed(&mut hash, key);
    }
    hash.finalize().into()
});

fn feed(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_be_bytes());
    hash.update(bytes);
}

fn revision(view: &Query<'_>, project: bool) -> Result<String, SqlError> {
    let mut hash = Sha256::new();
    hash.update(*EMBEDDED);
    // 启停、词典及规则包的写入口都用短事务记 rule_change。计数还覆盖审计化的内容修复。
    let changes = audit::count_events(
        view,
        &audit::EventFilter {
            actions: &["rule_change".into()],
            ..Default::default()
        },
    )?;
    hash.update(changes.to_be_bytes());
    // 模型配置能改变装配选项；不能在读侧继续信任模型配置变更前的证明。
    if !project {
        let changes = audit::count_events(
            view,
            &audit::EventFilter {
                actions: &["llm_config_change".into()],
                ..Default::default()
            },
        )?;
        if changes != 0 {
            hash.update(b"llm_config_change");
            hash.update(changes.to_be_bytes());
        }
    }
    for (id, digest, hlc, client) in extract::graph_rule_inputs(view, project)? {
        feed(&mut hash, id.as_bytes());
        feed(&mut hash, digest.as_bytes());
        hash.update(hlc.to_be_bytes());
        feed(&mut hash, client.as_bytes());
    }
    Ok(hex_lower(&hash.finalize()))
}

#[derive(PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RuleProof {
    pub(super) fingerprint: String,
    #[serde(default)]
    pub(super) options: extract::RulesetOptions,
    global: String,
    project: String,
}

impl RuleProof {
    /// 仅由核对事实的写路径调用；输入与实际编译结果来自同一对快照。
    pub(super) fn certify(
        global: &Query<'_>,
        project: &Query<'_>,
        fingerprint: String,
        options: extract::RulesetOptions,
    ) -> Result<Self, SqlError> {
        Ok(Self {
            fingerprint,
            options,
            global: revision(global, false)?,
            project: revision(project, true)?,
        })
    }

    pub(super) fn matches(
        &self,
        global: &Query<'_>,
        project: &Query<'_>,
    ) -> Result<bool, SqlError> {
        Ok(self.global == revision(global, false)? && self.project == revision(project, true)?)
    }

    pub(super) fn save(&self, tx: &mut Tx<'_>) -> Result<(), SqlError> {
        let text = serde_json::to_string(self).map_err(|_| SqlError::row_shape(0))?;
        meta_set(tx, KEY, &text)?;
        Ok(())
    }
}

/// 无证明的旧图、或规则已变均不能冒充当前；不降级为读侧重新编译。
pub(super) fn verified(
    global: &Query<'_>,
    project: &Query<'_>,
) -> Result<Option<RuleProof>, SqlError> {
    let Some(encoded) = meta_get(project, KEY)? else {
        return Ok(None);
    };
    if encoded.is_empty() {
        return Ok(None);
    }
    if encoded.len() > 512 {
        return Err(SqlError::row_shape(0));
    }
    let proof: RuleProof = serde_json::from_str(&encoded).map_err(|_| SqlError::row_shape(0))?;
    for value in [&proof.fingerprint, &proof.global, &proof.project] {
        if value.len() != 64 || !value.bytes().all(|b| matches!(b,b'0'..=b'9'|b'a'..=b'f')) {
            return Err(SqlError::row_shape(0));
        }
    }
    Ok(proof.matches(global, project)?.then_some(proof))
}

pub(super) fn current(global: &Query<'_>, project: &Query<'_>) -> Result<Option<String>, SqlError> {
    Ok(verified(global, project)?.map(|p| p.fingerprint))
}

#[cfg(test)]
pub(super) fn remove_proof_for_test(tx: &mut Tx<'_>) -> Result<(), SqlError> {
    // 以不带证明的已发布快照模拟升级；测试不跨模块删元数据行。
    meta_set(tx, KEY, "")?;
    Ok(())
}
