//! 缓存已经编译的精确指纹，复用时核对两库的装配输入修订。

use std::collections::VecDeque;
use std::sync::{LazyLock, Mutex};

use clairmap_contracts::ontology::{CANON_VERSION, ONTOLOGY_REVISION};
use clairmap_rules::{ENGINE_REVISION, ENGINE_VERSION, builtin};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{RulesetOptions, graph_read::rule_inputs, ruleset::OFFICIAL_RULE_KEYS};
use crate::infra::db::{Query, SqlError, Tx, hex_lower, meta_get, meta_set};
use crate::modules::audit;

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
    for (id, key) in OFFICIAL_RULE_KEYS {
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
    for (id, digest, hlc, client) in rule_inputs(view, project)? {
        feed(&mut hash, id.as_bytes());
        feed(&mut hash, digest.as_bytes());
        hash.update(hlc.to_be_bytes());
        feed(&mut hash, client.as_bytes());
    }
    Ok(hex_lower(&hash.finalize()))
}

/// 装配输入的摘要：词典与规则包的内容、启停和每一次改动。两次相同，装出来的规则就相同。
pub(crate) fn rule_input_digest(
    global: &Query<'_>,
    project: &Query<'_>,
) -> Result<String, SqlError> {
    Ok(revision(global, false)? + &revision(project, true)?)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FingerprintUse {
    Extraction(RulesetOptions),
    Risk,
}

#[derive(PartialEq, Eq)]
struct FingerprintInput {
    global: String,
    project: String,
    use_for: FingerprintUse,
}

/// 状态查询可复用相同装配输入算出的指纹。缓存只持有摘要，编译仍在锁外进行。
pub(crate) fn cached_fingerprint(
    global: &Query<'_>,
    project: &Query<'_>,
    use_for: FingerprintUse,
    assemble: impl FnOnce() -> Result<String, SqlError>,
) -> Result<String, SqlError> {
    const LIMIT: usize = 16;
    static CACHE: Mutex<VecDeque<(FingerprintInput, String)>> = Mutex::new(VecDeque::new());
    let key = FingerprintInput {
        global: revision(global, false)?,
        project: revision(project, true)?,
        use_for,
    };
    {
        let mut cache = CACHE.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(index) = cache.iter().position(|(input, _)| input == &key)
            && let Some(entry) = cache.remove(index)
        {
            let fingerprint = entry.1.clone();
            cache.push_front(entry);
            return Ok(fingerprint);
        }
    }
    let fingerprint = assemble()?;
    let mut cache = CACHE.lock().unwrap_or_else(|error| error.into_inner());
    if let Some(index) = cache.iter().position(|(input, _)| input == &key) {
        cache.remove(index);
    }
    cache.push_front((key, fingerprint.clone()));
    cache.truncate(LIMIT);
    Ok(fingerprint)
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RuleProof {
    pub(crate) fingerprint: String,
    #[serde(default)]
    pub(crate) options: RulesetOptions,
    global: String,
    project: String,
}

impl RuleProof {
    /// 仅由核对事实的写路径调用；输入与实际编译结果来自同一对快照。
    pub(crate) fn certify(
        global: &Query<'_>,
        project: &Query<'_>,
        fingerprint: String,
        options: RulesetOptions,
    ) -> Result<Self, SqlError> {
        Ok(Self {
            fingerprint,
            options,
            global: revision(global, false)?,
            project: revision(project, true)?,
        })
    }

    pub(crate) fn matches(
        &self,
        global: &Query<'_>,
        project: &Query<'_>,
    ) -> Result<bool, SqlError> {
        Ok(self.global == revision(global, false)? && self.project == revision(project, true)?)
    }

    /// 两份证明出自同一组装配输入，一份有效另一份也有效。
    pub(crate) fn same_inputs(&self, other: &Self) -> bool {
        self.global == other.global && self.project == other.project
    }

    pub(crate) fn save(&self, tx: &mut Tx<'_>, key: &str) -> Result<(), SqlError> {
        let text = serde_json::to_string(self).map_err(|_| SqlError::row_shape(0))?;
        meta_set(tx, key, &text)?;
        Ok(())
    }
}

/// 只在同一对快照下验证缓存，规则输入改变时由后续写路径重新装配。
pub(crate) fn verified(
    key: &str,
    global: &Query<'_>,
    project: &Query<'_>,
) -> Result<Option<RuleProof>, SqlError> {
    let Some(proof) = read(key, project)? else {
        return Ok(None);
    };
    Ok(proof.matches(global, project)?.then_some(proof))
}

/// 读取已保存的证明。是否还适用于当前装配输入由调用方核对。
pub(crate) fn read(key: &str, project: &Query<'_>) -> Result<Option<RuleProof>, SqlError> {
    let Some(encoded) = meta_get(project, key)? else {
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
    Ok(Some(proof))
}

fn extraction_key(fingerprint: &str) -> String {
    format!("ext_rule_proof_v1:{fingerprint}")
}

pub(crate) fn global_rule_revision(global: &Query<'_>) -> Result<String, SqlError> {
    revision(global, false)
}

/// 规则判断在项目事务里复核词典等装配输入。旧版只有任务证明时沿用原核对口径。
pub(super) fn extraction_project_current(
    project: &Query<'_>,
    fingerprint: &str,
    active: Option<(&str, RulesetOptions)>,
) -> Result<bool, SqlError> {
    let Some(proof) = read(&extraction_key(fingerprint), project)? else {
        return Ok(active.is_none());
    };
    Ok(proof.fingerprint == fingerprint
        && active
            .is_none_or(|(global, options)| proof.global == global && proof.options == options)
        && proof.project == revision(project, true)?)
}

/// 与实际用到它的抽取事实同事务登记。按指纹保留各装配选项的结果。
pub(super) fn save_extraction(tx: &mut Tx<'_>, proof: &RuleProof) -> Result<(), SqlError> {
    proof.save(tx, &extraction_key(&proof.fingerprint))
}

pub(crate) fn extraction_proof(
    global: &Query<'_>,
    project: &Query<'_>,
    fingerprint: &str,
) -> Result<Option<RuleProof>, SqlError> {
    Ok(verified(&extraction_key(fingerprint), global, project)?
        .filter(|proof| proof.fingerprint == fingerprint))
}

pub(super) fn stored_extraction_proof(
    project: &Query<'_>,
    fingerprint: &str,
) -> Result<Option<RuleProof>, SqlError> {
    Ok(read(&extraction_key(fingerprint), project)?
        .filter(|proof| proof.fingerprint == fingerprint))
}

pub(crate) fn verified_extraction(
    global: &Query<'_>,
    project: &Query<'_>,
    fingerprint: &str,
) -> Result<bool, SqlError> {
    Ok(extraction_proof(global, project, fingerprint)?.is_some())
}
