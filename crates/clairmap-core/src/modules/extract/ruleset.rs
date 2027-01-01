//! 规则集的装配：内置包 + 导入的包 + 停用清单 + 内置词典、注册表与词表（ADR-0039 D93 第 6 点、D96；8b 起词典与注册表的装配归 s8-b2）。
//!
//! 每次抽取运行装配一次规则集；首次用到时把组成登记进 `ext_ruleset`（由 `run` 在第一次提交的写事务里做）。
//! 签名验证用审计模块的 JCS 与核心已有的 Ed25519 封装（规则 crate 不碰密码学，V6）。
//!
//! 装配失败的导入包**整包跳过并记进报告**（`doctor` 用），不让一个坏包拖垮抽取（能提醒就不拒绝）。

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, LazyLock};

use base64::prelude::{BASE64_STANDARD, Engine as _};
use clairmap_contracts::common::Signature;
use clairmap_contracts::dictionary::{Dictionary, PlatformRegistry, Vocabulary};
use clairmap_contracts::rule_cmd::{PackIssue, PackIssueCode};
use clairmap_contracts::rulepack::{Matcher, RelaxLevel, RulePack};
use clairmap_rules::dict::{
    DictLimits, parse_dictionary, select_dictionaries,
    signing_payload_json as dictionary_payload_json,
};
use clairmap_rules::engine::{
    RequiredWords, Ruleset, RulesetInput, compile_with_contextual_passwords,
};
use clairmap_rules::pack::{
    LoadLimits, LoadReport, PackOrigin, parse_pack, signing_payload_json, text_digest,
};

use super::backend::{DictInfo, PackInfo, RulesetComposition};
use super::store::{self, DictTable, StoredDictRow};
use crate::infra::crypto::keystore::verify_signature;
use crate::infra::db::{Query, SqlError, hex_lower};
use crate::modules::audit::jcs_canonicalize_floats;

/// 官方规则包的签名公钥表：（密钥 ID，公钥）。M1 为空——还没有单独发布的官方包；`clairmap.` 前缀的包 ID 留给官方，
/// 导入的包用这个前缀而没有有效官方签名时拒绝（D96 第 3 点、V7）。
#[allow(
    dead_code,
    reason = "切片 8：s8-a4 登记命令、s8-b4 接入分类前没有模块外的调用方"
)]
pub(crate) const OFFICIAL_RULE_KEYS: &[(&str, [u8; 32])] = &[];

/// 导入的包数的上限（D96 第 4 点：`rule import` 拒绝第 65 个；装配时超出的也跳过并记进报告）。
pub(super) const MAX_IMPORTED_PACKS: usize = 64;

/// 官方保留的包 ID 前缀。
const OFFICIAL_PREFIX: &str = "clairmap.";

/// 当前生效的规则集与它的组成、装配报告。
#[allow(
    dead_code,
    reason = "切片 8：s8-a4 登记命令、s8-b4 接入分类前没有模块外的调用方"
)]
pub(crate) struct ActiveRuleset {
    /// 编译好的规则集。
    pub(crate) ruleset: Ruleset,
    /// 装配与编译的报告：出错的包整包跳过并记在 `errors` 里；告警不影响编译。
    pub(crate) report: LoadReport,
    /// 指纹之外的组成（写进 `ext_ruleset`）。
    pub(crate) composition: RulesetComposition,
    /// 被跳过的导入包：（包 ID，问题）。`report.errors` 里对应的问题不带包 ID，这里补上。
    pub(crate) skipped: Vec<(String, PackIssue)>,
    /// 被跳过的用户词典（全局或项目层）：（词典 ID，问题）。问题同时在 `report.errors` 里。
    pub(crate) skipped_dictionaries: Vec<(String, PackIssue)>,
}

/// 导入包的签名状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(
    dead_code,
    reason = "切片 8：s8-a4 登记命令、s8-b4 接入分类前没有模块外的调用方"
)]
pub(crate) enum SignatureState {
    /// 没有签名（`rule list` 标“未签名”，只提醒）。
    Absent,
    /// 带有效的官方签名。
    Valid,
    /// 有签名但无效（算法不是 `ed25519`、密钥不在官方公钥表里、签名值不是 64 字节 base64、或验签不通过）。
    Invalid,
}

/// 装配当前生效的规则集：`global` 是全局库（导入的包、启停、全局词典），`project` 是项目库（项目级词典）；
/// 没有项目库时 `project` 为 `None`。
///
/// 组成：内置包（`clairmap_rules::builtin`）+ 全局库里启用的导入包（`ext_rule_pack`，至多 64 个）+ 启停覆盖
/// （`ext_rule_override` 里 `enabled = 0` 的整包或单条规则）+ 内置词典、平台注册表与词表 + 用户词典
/// （全局库 `ext_dictionary` 与项目库 `ext_project_dict` 里启用的行；同一 ID 版本高者生效，相同时项目层生效，
/// D97 第 2 点）。装配失败的用户词典跳过并记进报告（`skipped_dictionaries`），不让一个坏词典拖垮抽取。
#[allow(
    dead_code,
    reason = "切片 8：s8-a4 登记命令、s8-b4 接入分类前没有模块外的调用方"
)]
pub(crate) fn active_ruleset(
    global: &Query<'_>,
    project: Option<&Query<'_>>,
) -> Result<ActiveRuleset, SqlError> {
    active_ruleset_with_options(global, project, RulesetOptions::default())
}

#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RulesetOptions {
    pub(crate) model_dictionary: bool,
    /// 由命令层在内部准入后明确指定。默认 L0，保持未接模型时的既有指纹。
    pub(crate) relax_level: RelaxLevel,
}

#[cfg(test)]
thread_local! {
    static ASSEMBLIES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn assembly_count() -> u64 {
    ASSEMBLIES.get()
}

/// 内置包里各规则的必需词。
pub(super) fn builtin_required_words() -> Arc<RequiredWords> {
    static BUILTIN: LazyLock<Arc<RequiredWords>> = LazyLock::new(|| {
        let mut words = RequiredWords::default();
        for (_, text) in clairmap_rules::builtin::packs() {
            if let Ok(pack) = parse_pack(text, &LoadLimits::BUILTIN) {
                words.add(&pack);
            }
        }
        Arc::new(words)
    });
    Arc::clone(&BUILTIN)
}

/// 内置包与启用的导入包里，各规则的必需词。读不了的包跳过：它的规则也不会产生命中。
pub(crate) fn required_words(global: &Query<'_>) -> Result<Arc<RequiredWords>, SqlError> {
    let mut words = builtin_required_words();
    for source in global.query_all(
        "SELECT source FROM ext_rule_pack WHERE deleted = 0 AND enabled = 1 ORDER BY pack_id",
        &[],
        |row| row.get_text(0),
    )? {
        if let Ok(pack) = parse_pack(&source, &LoadLimits::USER) {
            Arc::make_mut(&mut words).add(&pack);
        }
    }
    Ok(words)
}

pub(super) const DISABLED_RULES: &str =
    "SELECT rule_ref FROM ext_rule_override WHERE deleted = 0 AND enabled = 0 ORDER BY rule_ref";
pub(super) const ACTIVE_PACK_SOURCES: &str = "SELECT pack_id, source FROM ext_rule_pack
     WHERE deleted = 0 AND enabled = 1 ORDER BY pack_id";

pub(crate) fn active_ruleset_with_options(
    global: &Query<'_>,
    project: Option<&Query<'_>>,
    options: RulesetOptions,
) -> Result<ActiveRuleset, SqlError> {
    #[cfg(test)]
    ASSEMBLIES.set(ASSEMBLIES.get() + 1);
    let vocabulary: Vocabulary = toml::from_str(clairmap_rules::builtin::vocabulary())
        .map_err(|_| builtin_broken("词表"))?;
    let registry: PlatformRegistry = toml::from_str(clairmap_rules::builtin::registry())
        .map_err(|_| builtin_broken("平台注册表"))?;

    let mut report = LoadReport::default();
    let mut skipped: Vec<(String, PackIssue)> = Vec::new();
    let disabled: BTreeSet<String> = global
        .query_all(DISABLED_RULES, &[], |row| row.get_text(0))?
        .into_iter()
        .collect();

    // 内置包：随程序内嵌，不需要签名；解析失败是程序缺陷（测试强制内置文件都能解析），记进报告后跳过。
    let mut packs: Vec<(RulePack, PackOrigin)> = Vec::new();
    let mut composition = RulesetComposition {
        engine_version: clairmap_rules::ENGINE_VERSION.to_string(),
        packs: Vec::new(),
        dictionaries: Vec::new(),
    };
    let mut builtin_ids: BTreeSet<String> = BTreeSet::new();
    for (_, text) in clairmap_rules::builtin::packs() {
        match parse_pack(text, &LoadLimits::BUILTIN) {
            Ok(pack) => {
                builtin_ids.insert(pack.id.clone());
                composition.packs.push(PackInfo {
                    id: pack.id.clone(),
                    version: pack.version.clone(),
                    digest: hex_lower(&text_digest(text)),
                    builtin: true,
                    signed: true,
                });
                packs.push((pack, PackOrigin::Builtin));
            }
            Err(issue) => report.errors.push(issue),
        }
    }

    // 导入的包：只取启用且未墓碑的；被启停覆盖停用的整包不进规则集（停用清单仍进指纹）。
    let imported: Vec<(String, String)> = global.query_all(ACTIVE_PACK_SOURCES, &[], |row| {
        Ok((row.get_text(0)?, row.get_text(1)?))
    })?;
    let mut imported_count = 0_usize;
    for (pack_id, source) in imported {
        if disabled.contains(&pack_id) {
            continue;
        }
        if imported_count >= MAX_IMPORTED_PACKS {
            skipped.push((pack_id, issue(PackIssueCode::TooLarge)));
            continue;
        }
        imported_count += 1;
        let pack = match parse_pack(&source, &LoadLimits::USER) {
            Ok(pack) => pack,
            Err(problem) => {
                skipped.push((pack_id, problem));
                continue;
            }
        };
        if pack.id != pack_id || builtin_ids.contains(&pack.id) {
            // 库里的包 ID 与包文本里的不一致（或与内置包重名）：库里被改过或导入有缺陷，不用它。
            skipped.push((pack_id, issue(PackIssueCode::Schema)));
            continue;
        }
        if pack.rules.iter().any(|rule| matches!(&rule.matcher, Matcher::Keywords { dictionary: Some(id), .. } if super::dict::is_model_dictionary_id(id))) {
            skipped.push((pack_id, issue(PackIssueCode::ReservedNamespace)));
            continue;
        }
        let signature = signature_state(&pack);
        let reserved = pack.id.starts_with(OFFICIAL_PREFIX) && signature != SignatureState::Valid;
        if reserved {
            // 官方前缀而没有有效官方签名：拒绝（防冒充，D96 第 3 点）。正常情况下 `rule import` 就不会让它进库。
            skipped.push((pack_id, issue(PackIssueCode::ReservedNamespace)));
            continue;
        }
        if signature == SignatureState::Invalid {
            // 签名只说明来源：无效签名的包按未签名处理，照常启用，只提醒（D96 第 3 点）。
            report.warnings.push(issue(PackIssueCode::BadSignature));
        }
        composition.packs.push(PackInfo {
            id: pack.id.clone(),
            version: pack.version.clone(),
            digest: hex_lower(&text_digest(&source)),
            builtin: false,
            signed: signature == SignatureState::Valid,
        });
        packs.push((
            pack,
            PackOrigin::Imported {
                signed: signature == SignatureState::Valid,
            },
        ));
    }
    let DictionaryInput {
        dictionaries,
        info,
        skipped: skipped_dictionaries,
    } = dictionary_input(global, project, options.model_dictionary)?;
    composition.dictionaries = info;
    composition.packs.sort_by(|a, b| a.id.cmp(&b.id));
    composition.dictionaries.sort_by(|a, b| a.id.cmp(&b.id));

    let (ruleset, compiled) = compile_with_contextual_passwords(
        RulesetInput {
            packs,
            disabled: &disabled,
            dictionaries,
            registry: Some(registry),
            vocabulary: &vocabulary,
            limits_user: LoadLimits::USER,
        },
        options.relax_level,
    );
    for problem in compiled.errors {
        report.errors.push(problem);
    }
    for problem in compiled.warnings {
        report.warnings.push(problem);
    }
    for (_, problem) in skipped.iter().chain(skipped_dictionaries.iter()) {
        report.errors.push(problem.clone());
    }
    Ok(ActiveRuleset {
        ruleset,
        report,
        composition,
        skipped,
        skipped_dictionaries,
    })
}

/// 按与抽取相同的口径选出词典，不为只读消费者编译抽取规则。
pub(crate) struct DictionaryInput {
    pub dictionaries: Vec<Dictionary>,
    pub info: Vec<DictInfo>,
    skipped: Vec<(String, PackIssue)>,
}

pub(crate) fn has_user_dictionaries(
    global: &Query<'_>,
    project: &Query<'_>,
) -> Result<bool, SqlError> {
    Ok(global.query_i64(
        "SELECT EXISTS(SELECT 1 FROM ext_dictionary WHERE enabled=1 AND deleted=0)",
        &[],
    )? != 0
        || project.query_i64(
            "SELECT EXISTS(SELECT 1 FROM ext_project_dict WHERE enabled=1 AND deleted=0)",
            &[],
        )? != 0)
}

pub(crate) fn dictionary_input(
    global: &Query<'_>,
    project: Option<&Query<'_>>,
    include_model: bool,
) -> Result<DictionaryInput, SqlError> {
    // 内置词典；随后是全局层与项目层的用户词典（按这个顺序给出：同一 ID 版本相同时后面的生效）。
    let mut dictionaries: Vec<Dictionary> = Vec::new();
    let mut builtin_digests: BTreeMap<String, String> = BTreeMap::new();
    for (_, text) in clairmap_rules::builtin::dictionaries() {
        let dictionary: Dictionary =
            toml::from_str(text).map_err(|_| builtin_broken("内置词典"))?;
        builtin_digests.insert(dictionary.id.clone(), hex_lower(&text_digest(text)));
        dictionaries.push(dictionary);
    }
    let mut skipped = Vec::new();
    let mut user_rows: Vec<StoredDictRow> = store::stored_dicts(global, DictTable::Global)?;
    if let Some(project) = project {
        user_rows.extend(store::stored_dicts(project, DictTable::Project)?);
    }
    // 用户词典的摘要按（ID, 版本）记：组成里只列 `select_dictionaries` 选中的那一版，摘要必须跟着那一版走
    // （全局层与项目层各导入过同一 ID 的不同版本时，后写入的那一版的摘要不能配给先导入的版本）。
    let mut user_digests: BTreeMap<(String, String), String> = BTreeMap::new();
    for row in user_rows {
        if !row.enabled || super::dict::is_model_dictionary_id(&row.dict_id) {
            continue;
        }
        match parse_dictionary(&row.source, &DictLimits::USER) {
            Ok(dictionary) if dictionary.id == row.dict_id => {
                user_digests.insert(
                    (dictionary.id.clone(), dictionary.version.clone()),
                    row.digest.clone(),
                );
                dictionaries.push(dictionary);
            }
            Ok(_) => skipped.push((row.dict_id, issue(PackIssueCode::Schema))),
            Err(problem) => skipped.push((row.dict_id, problem)),
        }
    }
    if let Some(project) = project {
        for (dictionary, digest) in super::dict::load_model_dictionaries(project, include_model)? {
            user_digests.insert((dictionary.id.clone(), dictionary.version.clone()), digest);
            dictionaries.push(dictionary);
        }
    }
    // 组成里记生效的词典（同一 ID 只留版本高者，版本相同时项目层优先）：用户词典按导入时的摘要（选中版本的），
    // 内置词典按内嵌文本的摘要。
    let mut info = Vec::new();
    for (id, dictionary) in select_dictionaries(&dictionaries) {
        let digest = user_digests
            .get(&(id.clone(), dictionary.version.clone()))
            .or_else(|| builtin_digests.get(&id))
            .cloned()
            .unwrap_or_default();
        info.push(DictInfo {
            id,
            version: dictionary.version.clone(),
            digest,
        });
    }
    Ok(DictionaryInput {
        dictionaries,
        info,
        skipped,
    })
}

/// 导入包的签名状态：Ed25519 覆盖去掉 `signature` 后的 JSON 形态的 JCS（D96 第 3 点）。
///
/// 规则包里有 `Rule.confidence` 与 `ContextBoost.weight` 两个小数（契约里是 `f64`），签名载荷的数字按 RFC 8785
/// 第 3.2.2.3 节（ECMAScript 的 Number 序列化）输出（裁决 V10）；审计事件用的 [`crate::modules::audit::jcs_canonicalize`]
/// 仍然拒绝浮点。
#[allow(
    dead_code,
    reason = "切片 8：s8-a4 登记命令、s8-b4 接入分类前没有模块外的调用方"
)]
pub(crate) fn signature_state(pack: &RulePack) -> SignatureState {
    signed_state(pack.signature.as_ref(), &signing_payload_json(pack))
}

/// 词典的签名状态：与规则包同一套（D97 第 3 点），载荷是词典去掉 `signature` 后的 JSON 形态。
pub(crate) fn dictionary_signature_state(dictionary: &Dictionary) -> SignatureState {
    signed_state(
        dictionary.signature.as_ref(),
        &dictionary_payload_json(dictionary),
    )
}

/// 一个签名对它的载荷是否有效：Ed25519 覆盖载荷的 JCS（数字按 RFC 8785 输出，裁决 V10）。
fn signed_state(signature: Option<&Signature>, payload: &serde_json::Value) -> SignatureState {
    let Some(signature) = signature else {
        return SignatureState::Absent;
    };
    if signature.algorithm != "ed25519" {
        return SignatureState::Invalid;
    }
    let keys = official_keys();
    let Some((_, public_key)) = keys.iter().find(|(key_id, _)| *key_id == signature.key_id) else {
        return SignatureState::Invalid;
    };
    let Ok(bytes) = BASE64_STANDARD.decode(signature.value.as_bytes()) else {
        return SignatureState::Invalid;
    };
    let Ok(value) = <[u8; 64]>::try_from(bytes.as_slice()) else {
        return SignatureState::Invalid;
    };
    let Ok(payload) = jcs_canonicalize_floats(payload) else {
        return SignatureState::Invalid;
    };
    if verify_signature(public_key, payload.as_bytes(), &value) {
        SignatureState::Valid
    } else {
        SignatureState::Invalid
    }
}

/// 官方公钥表。测试构建另带一把测试密钥（固定种子），生产构建只有 [`OFFICIAL_RULE_KEYS`]。
fn official_keys() -> Vec<(&'static str, [u8; 32])> {
    #[cfg_attr(not(test), allow(unused_mut, reason = "测试构建才追加测试密钥"))]
    let mut keys: Vec<(&'static str, [u8; 32])> = OFFICIAL_RULE_KEYS.to_vec();
    #[cfg(test)]
    keys.push((TEST_RULE_KEY_ID, test_rule_public_key()));
    keys
}

/// 只有代码与位置的问题（不带自由文本）。
fn issue(code: PackIssueCode) -> PackIssue {
    PackIssue {
        code,
        rule: None,
        field: None,
        line: None,
    }
}

/// 随程序内嵌的数据文件解析失败：程序缺陷（测试保证可解析），按被拒绝的用法报错，文字写死、不含文件内容。
fn builtin_broken(what: &'static str) -> SqlError {
    match what {
        "词表" => SqlError::invalid_input("内置词表无法解析"),
        "平台注册表" => SqlError::invalid_input("内置平台注册表无法解析"),
        _ => SqlError::invalid_input("内置词典无法解析"),
    }
}

/// 测试密钥的 ID（公钥指纹的替身：测试里只核对它与 [`test_rule_public_key`] 配对）。
#[cfg(test)]
pub(crate) const TEST_RULE_KEY_ID: &str = "test-rule-key-0000000000000000";

/// 测试密钥的种子（固定，不随机）。
#[cfg(test)]
pub(crate) const TEST_RULE_KEY_SEED: [u8; 32] = [0x52; 32];

/// 测试密钥的公钥。
#[cfg(test)]
pub(crate) fn test_rule_public_key() -> [u8; 32] {
    ed25519_dalek::SigningKey::from_bytes(&TEST_RULE_KEY_SEED)
        .verifying_key()
        .to_bytes()
}

#[cfg(test)]
mod tests {
    use base64::prelude::BASE64_STANDARD;
    use clairmap_contracts::audit::{AuditAction, Via};
    use clairmap_contracts::common::Signature;
    use ed25519_dalek::{Signer, SigningKey};

    use super::*;
    use crate::infra::db::{OpSpec, Param};
    use crate::modules::ingest::test_support::TestProject;

    const PACK_TOML: &str = r#"
format_version = 1
id = "example.custom"
name = "自定义"
version = "1.0.0"
rules = []
"#;

    /// 在全局库里登记一个导入的包（模拟 `rule import` 写下的行）。
    fn import_pack(project: &TestProject, pack_id: &str, source: &str, enabled: bool) {
        project
            .runtime
            .global
            .write(
                OpSpec::new(AuditAction::RuleChange, Via::Cli),
                |tx| -> Result<(), SqlError> {
                    let client = tx.client_id().to_string();
                    let hlc = tx.hlc_packed();
                    tx.execute(
                        "INSERT INTO ext_rule_pack (pack_id, version, digest, source, signed, key_id, \
                             enabled, rules, created_by, created_hlc) \
                         VALUES (?1, ?2, ?3, ?4, 0, NULL, ?5, 0, ?6, ?7)",
                        &[
                            Param::from(pack_id),
                            Param::from("1.0.0"),
                            Param::from(hex_lower(&text_digest(source)).as_str()),
                            Param::from(source),
                            Param::from(enabled),
                            Param::from(client.as_str()),
                            Param::from(hlc),
                        ],
                    )?;
                    Ok(())
                },
            )
            .expect("登记导入的包");
    }

    /// 给包文本加上测试密钥的签名（覆盖去掉 `signature` 后的 JSON 形态的 JCS，数字按 RFC 8785 输出）。
    fn signed_toml(toml_text: &str) -> String {
        let mut pack = parse_pack(toml_text, &LoadLimits::USER).expect("测试包可以解析");
        let payload = jcs_canonicalize_floats(&signing_payload_json(&pack)).expect("JCS");
        let signature = SigningKey::from_bytes(&TEST_RULE_KEY_SEED).sign(payload.as_bytes());
        pack.signature = Some(Signature {
            algorithm: "ed25519".to_string(),
            key_id: TEST_RULE_KEY_ID.to_string(),
            value: BASE64_STANDARD.encode(signature.to_bytes()),
        });
        toml::to_string(&pack).expect("序列化")
    }

    fn assemble(project: &TestProject) -> ActiveRuleset {
        project
            .runtime
            .global
            .read(|global| active_ruleset(global, None))
            .expect("装配")
    }

    /// 没有导入的包时：13 个内置包都在组成里，报告为空。
    // REQ: EXT-002
    #[test]
    fn ext_002_builtin_packs_are_assembled_without_issues() {
        let project = TestProject::new();
        let active = assemble(&project);
        assert!(active.report.is_empty(), "{:?}", active.report.errors);
        assert_eq!(
            active.composition.packs.len(),
            clairmap_rules::builtin::packs().len()
        );
        assert!(
            active
                .composition
                .packs
                .iter()
                .all(|pack| pack.builtin && pack.signed && pack.id.starts_with(OFFICIAL_PREFIX)),
            "内置包不需要签名"
        );
        assert_eq!(
            active.composition.dictionaries.len(),
            clairmap_rules::builtin::dictionaries().len()
        );
        assert_eq!(
            active.composition.engine_version,
            clairmap_rules::ENGINE_VERSION.to_string()
        );
        assert!(OFFICIAL_RULE_KEYS.is_empty(), "M1 没有官方公钥");
    }

    #[test]
    fn llm_006_default_ruleset_is_l0_and_relaxation_changes_the_fingerprint() {
        let project = TestProject::new();
        let fingerprint = |level| {
            project
                .runtime
                .global
                .read(|global| {
                    Ok(active_ruleset_with_options(
                        global,
                        None,
                        RulesetOptions {
                            relax_level: level,
                            ..Default::default()
                        },
                    )?
                    .ruleset
                    .fingerprint())
                })
                .expect("装配指定级别")
        };
        let default_fp = assemble(&project).ruleset.fingerprint();
        // 规则引擎的黄金字节固定 L0 算法；这里核对核心的默认装配没有切换级别。
        assert_eq!(default_fp, fingerprint(RelaxLevel::L0));
        let l1 = fingerprint(RelaxLevel::L1);
        let l2 = fingerprint(RelaxLevel::L2);
        assert_ne!(default_fp, l1);
        assert_ne!(default_fp, l2);
        assert_ne!(l1, l2);
    }

    /// 导入的包带测试密钥的有效签名：组成里标“已签名”，`signature_state` 为 `Valid`；官方公钥表里没有这把密钥时为 `Invalid`。
    // REQ: EXT-005
    #[test]
    fn ext_005_imported_pack_signature_verified_with_test_key() {
        let project = TestProject::new();
        let signed = signed_toml(PACK_TOML);
        import_pack(&project, "example.custom", &signed, true);
        let active = assemble(&project);
        assert!(active.skipped.is_empty(), "{:?}", active.skipped);
        assert!(active.report.is_empty(), "{:?}", active.report);
        let pack = active
            .composition
            .packs
            .iter()
            .find(|pack| pack.id == "example.custom")
            .expect("导入的包在组成里");
        assert!(!pack.builtin && pack.signed, "带有效签名");
        assert_eq!(pack.digest, hex_lower(&text_digest(&signed)));

        let parsed = parse_pack(&signed, &LoadLimits::USER).expect("解析");
        assert_eq!(signature_state(&parsed), SignatureState::Valid);
        // 换一把不在表里的密钥 ID：验不过。
        let mut other = parsed.clone();
        other.signature.as_mut().expect("有签名").key_id = "someone-elses-key".to_string();
        assert_eq!(signature_state(&other), SignatureState::Invalid);
    }

    /// 带小数（`confidence = 0.8`、`context.weight`）的包用测试密钥签名后验签通过：签名载荷里的数字按 RFC 8785
    /// 第 3.2.2.3 节输出（裁决 V10）。
    // REQ: EXT-005
    #[test]
    fn ext_005_signed_pack_with_confidence_verifies() {
        const WITH_CONFIDENCE: &str = r#"
format_version = 1
id = "example.confidence"
name = "带小数的包"
version = "1.0.0"

[[rules]]
id = "secret"
name = "口令"
category = "credential"
severity = "high"
produces = "credential"
confidence = 0.8
[rules.matcher]
type = "regex"
pattern = "(?i)password[ \\t]*=[ \\t]*(?P<v>[^ \\t]+)"
value_group = "v"
[rules.context]
keywords = ["口令", "密码"]
window = 64
weight = 0.25
[[rules.examples.positive]]
text = "password = example-value"
[[rules.examples.negative]]
text = "没有键值"
"#;
        let project = TestProject::new();
        let signed = signed_toml(WITH_CONFIDENCE);
        import_pack(&project, "example.confidence", &signed, true);
        let parsed = parse_pack(&signed, &LoadLimits::USER).expect("解析");
        assert_eq!(signature_state(&parsed), SignatureState::Valid);
        // 签名载荷里确实有小数，且按 ECMAScript 的数字序列化输出。
        let payload = jcs_canonicalize_floats(&signing_payload_json(&parsed)).expect("JCS");
        assert!(payload.contains("\"confidence\":0.8"), "{payload}");
        assert!(payload.contains("\"weight\":0.25"), "{payload}");
        assert!(!payload.contains("0.800000"), "{payload}");
        let active = assemble(&project);
        assert!(active.skipped.is_empty(), "{:?}", active.skipped);
        let pack = active
            .composition
            .packs
            .iter()
            .find(|pack| pack.id == "example.confidence")
            .expect("包在组成里");
        assert!(pack.signed, "带有效签名");
        // 改一个数字后签名失效（验签覆盖数字）。
        let tampered = signed.replace("weight = 0.25", "weight = 0.26");
        let tampered = parse_pack(&tampered, &LoadLimits::USER).expect("解析");
        assert_eq!(signature_state(&tampered), SignatureState::Invalid);
    }

    /// 签名无效（改了包内容、或签名值不是 64 字节 base64）的导入包：按未签名处理，照常进规则集，报告里有一条 `bad_signature` 告警。
    // REQ: EXT-005
    #[test]
    fn ext_005_bad_signature_treated_as_unsigned() {
        let project = TestProject::new();
        let mut tampered = signed_toml(PACK_TOML);
        tampered = tampered.replace("version = \"1.0.0\"", "version = \"1.0.1\"");
        import_pack(&project, "example.custom", &tampered, true);
        // 另一个包：签名值是合法 base64 但不是 64 字节。
        let malformed = PACK_TOML.replace("example.custom", "example.malformed").replace(
            "rules = []",
            "rules = []\n[signature]\nalgorithm = \"ed25519\"\nkey_id = \"test-rule-key-0000000000000000\"\nvalue = \"AA\"",
        );
        import_pack(&project, "example.malformed", &malformed, true);

        let active = assemble(&project);
        assert!(
            active.skipped.is_empty(),
            "签名无效不跳过：{:?}",
            active.skipped
        );
        let warnings: Vec<PackIssueCode> = active
            .report
            .warnings
            .iter()
            .map(|warning| warning.code)
            .collect();
        assert_eq!(
            warnings,
            [PackIssueCode::BadSignature, PackIssueCode::BadSignature]
        );
        let imported: Vec<&PackInfo> = active
            .composition
            .packs
            .iter()
            .filter(|pack| !pack.builtin)
            .collect();
        assert_eq!(imported.len(), 2);
        assert!(imported.iter().all(|pack| !pack.signed), "按未签名处理");
        // 没有签名的包：`signature_state` 为 `Absent`，也是“未签名”。
        let unsigned = parse_pack(PACK_TOML, &LoadLimits::USER).expect("解析");
        assert_eq!(signature_state(&unsigned), SignatureState::Absent);
    }

    /// 装配失败的导入包整包跳过并记进报告，不拖垮抽取；停用（未启用、启停覆盖）的包不进规则集；
    /// 官方前缀而没有有效签名的包被跳过（防冒充）。
    // REQ: EXT-005
    #[test]
    fn ext_005_broken_disabled_and_reserved_packs_are_skipped_and_reported() {
        let project = TestProject::new();
        let broken = "format_version = 1\nid = \"example.broken\"\nname = \n";
        import_pack(&project, "example.broken", broken, true);
        let disabled_pack = PACK_TOML.replace("example.custom", "example.disabled");
        import_pack(&project, "example.disabled", &disabled_pack, false);
        let overridden = PACK_TOML.replace("example.custom", "example.overridden");
        import_pack(&project, "example.overridden", &overridden, true);
        let reserved = PACK_TOML.replace("example.custom", "clairmap.pretender");
        import_pack(&project, "clairmap.pretender", &reserved, true);
        let good = PACK_TOML.replace("example.custom", "example.good");
        import_pack(&project, "example.good", &good, true);

        // 启停覆盖：停用 `example.overridden` 的整包与内置包 `clairmap.preview` 的一条规则。
        project
            .runtime
            .global
            .write(
                OpSpec::new(AuditAction::RuleChange, Via::Cli),
                |tx| -> Result<(), SqlError> {
                    let client = tx.client_id().to_string();
                    let hlc = tx.hlc_packed();
                    for reference in ["example.overridden", "clairmap.preview/rule-1"] {
                        tx.execute(
                            "INSERT INTO ext_rule_override (rule_ref, enabled, created_by, created_hlc) \
                             VALUES (?1, 0, ?2, ?3)",
                            &[
                                Param::from(reference),
                                Param::from(client.as_str()),
                                Param::from(hlc),
                            ],
                        )?;
                    }
                    Ok(())
                },
            )
            .expect("启停覆盖");

        let active = assemble(&project);
        let ids: Vec<&str> = active
            .composition
            .packs
            .iter()
            .map(|pack| pack.id.as_str())
            .collect();
        assert!(ids.contains(&"example.good"), "好的包照常参与");
        assert!(!ids.contains(&"example.disabled"), "未启用的包不参与");
        assert!(!ids.contains(&"example.overridden"), "被覆盖停用的包不参与");
        assert!(!ids.contains(&"clairmap.pretender"), "冒充官方的包不参与");
        assert!(
            ids.contains(&"clairmap.preview"),
            "只停用一条规则，整包仍在"
        );
        let skipped: Vec<(&str, PackIssueCode)> = active
            .skipped
            .iter()
            .map(|(id, problem)| (id.as_str(), problem.code))
            .collect();
        assert_eq!(
            skipped,
            [
                ("clairmap.pretender", PackIssueCode::ReservedNamespace),
                ("example.broken", PackIssueCode::Syntax),
            ],
            "按包 ID 排序：两个出错的包被跳过并记进报告"
        );
        assert_eq!(active.report.errors.len(), 2, "报告里有这两个问题");
    }
}
