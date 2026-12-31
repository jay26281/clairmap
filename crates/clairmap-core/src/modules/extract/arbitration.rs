//! 对已提交的当前候选重算仲裁，不读取人工决定的存储，不修改提及。

#![allow(dead_code, reason = "9b 的内部读接缝，本步不提前接图谱")]

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;
use std::sync::LazyLock;

use clairmap_contracts::ontology::{EntityType, IdScheme, MentionPart, RelationType};
use clairmap_rules::engine::arbitration::{
    self, Candidate, Dependency, DocumentInput, Evidence, Flags, Hints, Identity, Location,
    ManualSelections, OverlapFamily, SiblingBinding, SupportKey,
};
use clairmap_rules::engine::support;

use super::{projection::parts, store};
use crate::infra::db::{Query, SqlError, parse_enum};
use crate::infra::ids::HmacIds;
use crate::infra::jobs::{self, JobKind, TaskState};
use crate::modules::parse;

/// 一份资料发布进图谱最多这么多内容块（表格一格算一块）。放不下的提示与拆表的行数也从这里算。
pub(crate) const MAX_BLOCKS: u64 = clairmap_contracts::ir::MAX_GRAPH_DOCUMENT_BLOCKS;
/// 一份资料发布进图谱最多这么多提及，图谱、实体与提示都用这一个数。
pub(crate) const MAX_MENTIONS: u32 = 20_000;
const MAX_BLOCK_BYTES: usize = 16 * 1024 * 1024;
const NEAR_PASSWORD_RULE: &str = "cred.password-near-cn";

#[derive(Clone, Copy)]
pub(crate) struct NearPasswordHit<'a> {
    pub(crate) block_id: &'a str,
    pub(crate) kind: EntityType,
    pub(crate) rule: Option<&'a str>,
    pub(crate) span: (u64, u64),
    pub(crate) credential_kind_password: bool,
    pub(crate) rejected: bool,
    pub(crate) user_rejected: bool,
    pub(crate) user_protected: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) enum NearPasswordDecision {
    #[default]
    None,
    Rejected,
    Protected,
}

pub(crate) type NearPasswordSelections = BTreeSet<(String, u64, u64, EntityType)>;

pub(crate) struct NearPasswordDecisions<'a> {
    pub(crate) selected: NearPasswordSelections,
    pub(crate) lookup: &'a dyn Fn(&str, &str) -> NearPasswordDecision,
}

impl Default for NearPasswordDecisions<'_> {
    fn default() -> Self {
        Self {
            selected: NearPasswordSelections::new(),
            lookup: &|_, _| NearPasswordDecision::None,
        }
    }
}

fn near_password_hits_by_block<'a>(
    hits: &[NearPasswordHit<'a>],
    current: &[bool],
) -> HashMap<&'a str, Vec<NearPasswordHit<'a>>> {
    let mut grouped = HashMap::new();
    for (hit, &current) in hits.iter().zip(current) {
        if current {
            grouped
                .entry(hit.block_id)
                .or_insert_with(Vec::new)
                .push(*hit);
        }
    }
    grouped
}

fn is_near_password_rule(rule: Option<&str>) -> bool {
    rule.is_some_and(|rule| rule == NEAR_PASSWORD_RULE || rule.ends_with("/cred.password-near-cn"))
}

fn spans_overlap(left: (u64, u64), right: (u64, u64)) -> bool {
    left.0 < right.1 && right.0 < left.1
}

static PASSWORD_ACCOUNT_PATTERNS: LazyLock<Vec<String>> = LazyLock::new(|| {
    let secrets = ["口令", "密码"];
    let accounts = ["账号", "帐号", "用户名", "登录名"];
    let connectors = [
        ("同", ""),
        ("与", "相同"),
        ("和", "相同"),
        ("跟", "相同"),
        ("与", "一致"),
        ("和", "一致"),
        ("跟", "一致"),
        ("与", "一样"),
        ("和", "一样"),
        ("跟", "一样"),
    ];
    let mut patterns = Vec::with_capacity(secrets.len() * accounts.len() * connectors.len() * 2);
    for secret in secrets {
        for account in accounts {
            for (prefix, suffix) in connectors {
                patterns.push(format!("{secret}{prefix}{account}{suffix}"));
                patterns.push(format!("{account}{prefix}{secret}{suffix}"));
            }
        }
    }
    patterns
});

struct NearPasswordBlockCache<'a> {
    text: &'a str,
    matching_lines: Vec<Range<usize>>,
}

impl<'a> NearPasswordBlockCache<'a> {
    fn new(text: &'a str) -> Self {
        let mut matching_lines = Vec::new();
        let mut start = 0;
        let ends = text
            .match_indices(['\r', '\n'])
            .map(|(index, _)| index)
            .chain(std::iter::once(text.len()));
        let mut compact = String::new();
        for end in ends {
            let range = start..end;
            if text
                .get(range.clone())
                .is_some_and(|line| line_has_password_account_phrase(line, &mut compact))
            {
                matching_lines.push(range);
            }
            let Some(next_start) = end.checked_add(1) else {
                break;
            };
            start = next_start;
        }
        Self {
            text,
            matching_lines,
        }
    }

    fn says_password_equals_account(&self, span: (u64, u64)) -> bool {
        let (Ok(start), Ok(end)) = (usize::try_from(span.0), usize::try_from(span.1)) else {
            return false;
        };
        let Some(value) = self.text.get(start..end) else {
            return false;
        };
        let index = self.matching_lines.partition_point(|line| line.end < start);
        // 已核过候选区间。同一行包含整个区间，就一定包含该值。
        if self
            .matching_lines
            .get(index)
            .is_some_and(|line| line.start <= start && end <= line.end)
        {
            return true;
        }
        // cred.password-near-cn 只捕获可打印 ASCII。若已有提及的区间跨行，
        // 仍按旧办法取区间两端外侧的换行符，合在一起查。
        value.contains(['\r', '\n'])
            && self
                .text
                .get(..start)
                .zip(self.text.get(end..))
                .and_then(|(before, after)| {
                    let line_start = before.rfind(['\r', '\n']).and_then(|i| i.checked_add(1));
                    let line_end = after.find(['\r', '\n']).and_then(|i| end.checked_add(i));
                    self.text
                        .get(line_start.unwrap_or(0)..line_end.unwrap_or(self.text.len()))
                })
                .is_some_and(|line| line_has_password_account_phrase(line, &mut String::new()))
    }
}

fn line_has_password_account_phrase(line: &str, compact: &mut String) -> bool {
    compact.clear();
    compact.extend(line.chars().filter(|ch| {
        !ch.is_whitespace() && !matches!(ch, ':' | '：' | '也' | '都' | '均' | '为' | '是')
    }));
    PASSWORD_ACCOUNT_PATTERNS
        .iter()
        .any(|pattern| compact.contains(pattern))
}

pub(crate) fn near_password_is_shadowed(
    candidate: &NearPasswordHit<'_>,
    hits: &[NearPasswordHit<'_>],
    text: Option<&str>,
) -> bool {
    near_password_is_shadowed_with_decisions(
        candidate,
        hits,
        |span| {
            text.is_some_and(|text| {
                NearPasswordBlockCache::new(text).says_password_equals_account(span)
            })
        },
        &NearPasswordSelections::new(),
    )
}

pub(crate) fn near_password_is_shadowed_with_decisions(
    candidate: &NearPasswordHit<'_>,
    hits: &[NearPasswordHit<'_>],
    says_password_equals_account: impl FnOnce((u64, u64)) -> bool,
    selected: &NearPasswordSelections,
) -> bool {
    if !is_near_password_rule(candidate.rule) || candidate.kind != EntityType::Credential {
        return false;
    }
    let key = (
        candidate.block_id.to_owned(),
        candidate.span.0,
        candidate.span.1,
        candidate.kind,
    );
    if selected.contains(&key) || candidate.user_protected {
        return false;
    }
    let account_overlap = hits.iter().any(|other| {
        !other.rejected
            && spans_overlap(candidate.span, other.span)
            && other.block_id == candidate.block_id
            && other.kind == EntityType::Account
    });
    if account_overlap && says_password_equals_account(candidate.span) {
        return false;
    }
    let has_direct_password = hits.iter().any(|other| {
        !other.rejected
            && spans_overlap(candidate.span, other.span)
            && other.block_id == candidate.block_id
            && other.kind == EntityType::Credential
            && !is_near_password_rule(other.rule)
            && other.credential_kind_password
    });
    if has_direct_password {
        return false;
    }
    let blockers = hits.iter().filter(|other| {
        !other.rejected
            && spans_overlap(candidate.span, other.span)
            && other.block_id == candidate.block_id
            && matches!(
                other.kind,
                EntityType::Account
                    | EntityType::Domain
                    | EntityType::Host
                    | EntityType::Url
                    | EntityType::WebPath
            )
    });
    let mut found = false;
    let mut all_rejected = true;
    for other in blockers {
        found = true;
        if !other.user_rejected {
            all_rejected = false;
        }
    }
    found && !all_rejected
}

/// 当前有多少条提及，与仲裁读的是同一批。
pub(crate) fn mention_count(view: &Query<'_>, document: &str) -> Result<u64, SqlError> {
    view.query_i64(
        "SELECT count(*) FROM ext_mention WHERE document_id=?1 AND deleted=0",
        &[document.into()],
    )
    .map(i64::unsigned_abs)
}

/// 这一代最近一次抽取登记的提及数，不逐条数；没有抽取过的是 0。
pub(crate) fn recorded_mentions(
    view: &Query<'_>,
    document: &str,
    generation: u32,
) -> Result<u64, SqlError> {
    view.query_opt(
        "SELECT mentions FROM ext_doc_state
         WHERE document_id=?1 AND parse_generation=?2 AND task_id<>''",
        &[document.into(), generation.into()],
        |row| row.get_i64(0),
    )
    .map(|count| count.map_or(0, i64::unsigned_abs))
}

/// 直接登记一次抽取的提及数，测大小判断用。
#[cfg(test)]
pub(crate) fn set_recorded_mentions_for_tests(
    tx: &mut crate::infra::db::Tx<'_>,
    document: &str,
    generation: u32,
    mentions: u32,
) -> Result<(), SqlError> {
    tx.execute(
        "INSERT INTO ext_doc_state (document_id,parse_generation,extract_generation,ruleset_fp,canon_v,
           engine_version,mentions,truncated,task_id,extracted_hlc)
         VALUES (?1,?2,0,?3,1,'1',?4,1,'task',1)
         ON CONFLICT (document_id) DO UPDATE SET mentions=excluded.mentions",
        &[
            document.into(),
            generation.into(),
            "0".repeat(64).as_str().into(),
            mentions.into(),
        ],
    )?;
    Ok(())
}

/// 让抽取结果写不进库（`on` 为真），或恢复：抽取照常开始、匹配，到提交时出错。
#[cfg(test)]
pub(crate) fn fail_commits_for_tests(db: &crate::infra::db::Db, on: bool) {
    db.tamper_for_tests(if on {
        "CREATE TRIGGER ext_fixture_fail BEFORE INSERT ON ext_doc_state
         BEGIN SELECT RAISE(ABORT,'fixture'); END;
         CREATE TRIGGER ext_fixture_fail_again BEFORE UPDATE OF extract_generation ON ext_doc_state
         BEGIN SELECT RAISE(ABORT,'fixture'); END"
    } else {
        "DROP TRIGGER ext_fixture_fail; DROP TRIGGER ext_fixture_fail_again"
    })
    .unwrap();
}

/// 这份资料里同一个值最多出现多少处。
pub(crate) fn most_repeated_value(view: &Query<'_>, document: &str) -> Result<u64, SqlError> {
    view.query_i64(
        "SELECT coalesce(max(n),0) FROM (SELECT count(*) AS n FROM ext_mention
         WHERE document_id=?1 AND deleted=0 AND normalized IS NOT NULL
         GROUP BY entity_type,normalized)",
        &[document.into()],
    )
    .map(i64::unsigned_abs)
}

/// 每条生效提及所在的块；一块有几条就出现几次。
pub(crate) fn mention_blocks(view: &Query<'_>, document: &str) -> Result<Vec<String>, SqlError> {
    view.query_all(
        "SELECT block_id FROM ext_mention WHERE document_id=?1 AND deleted=0",
        &[document.into()],
        |row| row.get_text(0),
    )
}

/// 已提交且与当前代次对应的派生结论；不是一份新的事实表。
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ArbitrationSnapshot {
    pub(crate) revision: u32,
    pub(crate) ruleset: [u8; 32],
    pub(crate) parse_generation: u32,
    pub(crate) winners: Vec<String>,
    pub(crate) relations: Vec<(RelationType, String, String)>,
    pub(crate) pending: usize,
    pub(crate) diagnostics: arbitration::Diagnostics,
}

/// 从一个快照同时重验提及与 IR；尚未发布、错代、截断或超预算没有完整结论。
/// 调用方传入本文件的已验证人工选择；清除或不存在时传空映射。
pub(crate) fn arbitrate_document(
    view: &Query<'_>,
    document: &str,
    ids: &HmacIds,
    manual: &ManualSelections<'_>,
    decisions: &NearPasswordDecisions<'_>,
) -> Result<Option<ArbitrationSnapshot>, SqlError> {
    let Some(state) = store::state_of(view, document)?.filter(|s| !s.truncated) else {
        return Ok(None);
    };
    if !jobs::latest_task_of(view, JobKind::Extract, document)?
        .is_some_and(|task| task.state == TaskState::Done && task.task_id == state.task_id)
    {
        return Ok(None);
    }
    let Some(head) = parse::current_ir(view, document)?
        .filter(|head| head.generation == state.parse_generation && head.blocks <= MAX_BLOCKS)
    else {
        return Ok(None);
    };
    let rows = store::active_for_document(view, document, MAX_MENTIONS + 1)?;
    if rows.len() > MAX_MENTIONS as usize {
        return Ok(None);
    }
    let mut texts = BTreeMap::new();
    let mut after = None;
    let mut bytes = 0;
    loop {
        let page = parse::ir_blocks_after(view, document, head.generation, after, 16)?;
        if page.is_empty() {
            break;
        }
        for block in page {
            bytes += block.text.len();
            if bytes > MAX_BLOCK_BYTES {
                return Ok(None);
            }
            texts.insert(block.block_id, block.text);
            after = Some(block.seq);
        }
    }
    if texts.len() as u64 != head.blocks {
        return Ok(None);
    }
    let blocks = texts
        .iter()
        .map(|(id, text)| (id.as_str(), text.len() as u32))
        .collect();
    let generation = u64::from(head.generation);
    let fingerprint =
        decode_fingerprint(&state.ruleset_fp).ok_or_else(|| SqlError::row_shape(0))?;
    let attributes: Vec<Vec<clairmap_contracts::ontology::AttributePair>> = rows
        .iter()
        .map(|row| serde_json::from_str(&row.attributes).map_err(|_| SqlError::row_shape(15)))
        .collect::<Result<_, _>>()?;
    let parts = rows.iter().map(parts).collect::<Result<Vec<_>, _>>()?;
    let types: Vec<EntityType> = rows
        .iter()
        .map(|row| parse_enum(&row.entity_type).ok_or_else(|| SqlError::row_shape(6)))
        .collect::<Result<_, _>>()?;
    let tokens: Vec<Option<String>> = rows
        .iter()
        .zip(&types)
        .map(|(row, ty)| {
            row.canon_v
                .zip(row.normalized.as_deref())
                .and_then(|(v, value)| ids.entity_id(*ty, v, value).ok())
        })
        .collect();
    let revisions = super::commit::revisions(view, document)?;
    let (near_hits, current): (Vec<_>, Vec<_>) = rows
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let current = super::commit::mention_current(
                &row.extractor_id,
                &attributes[index],
                &revisions,
                head.generation,
            );
            let decision = tokens[index]
                .as_deref()
                .map(|id| (decisions.lookup)(id, &row.id))
                .unwrap_or_default();
            (
                NearPasswordHit {
                    block_id: &row.block_id,
                    kind: types[index],
                    rule: row.rule.as_deref(),
                    span: (row.span_start, row.span_end),
                    credential_kind_password: attributes[index].iter().any(|attribute| {
                        attribute.name == "credential_kind" && attribute.value == "password"
                    }),
                    rejected: false,
                    user_rejected: decision == NearPasswordDecision::Rejected,
                    user_protected: decision == NearPasswordDecision::Protected,
                },
                current,
            )
        })
        .unzip();
    let near_hits_by_block = near_password_hits_by_block(&near_hits, &current);
    let mut near_password_caches = HashMap::new();
    let loc_ok = |block: &str, start: u32, end: u32| {
        texts
            .get(block)
            .is_some_and(|text| start < end && text.get(start as usize..end as usize).is_some())
    };
    let key = |index: usize| SupportKey {
        mention_id: &rows[index].id,
        source: &rows[index].extractor_id,
    };
    let by_id: HashMap<_, _> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| (r.id.as_str(), i))
        .collect();
    let mut candidates = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let ty = types[index];
        let start = u32::try_from(row.span_start).unwrap_or(u32::MAX);
        let end = u32::try_from(row.span_end).unwrap_or(u32::MAX);
        let covered = current[index]
            && loc_ok(&row.block_id, start, end)
            && parts[index]
                .iter()
                .all(|MentionPart { block_id, span }| loc_ok(block_id, span.start, span.end));
        let identity = match (ty.id_scheme(), tokens[index].as_deref()) {
            (IdScheme::Deterministic, Some(token)) => Identity::Deterministic(token),
            (IdScheme::Random, _) => Identity::Unanchored,
            _ => Identity::Unsupported,
        };
        let mut candidate = Candidate::new(
            key(index),
            Evidence {
                document_id: document,
                ir_revision: generation,
                location: Location {
                    block_id: &row.block_id,
                    start,
                    end,
                },
                parts: &parts[index],
            },
            ty,
            identity,
            row.confidence as f32,
        );
        let hint = support::read(&attributes[index]);
        let attr = |name| {
            attributes[index]
                .iter()
                .find(|a| a.name == name)
                .map(|a| a.value.as_str())
        };
        let ambiguous = hint.is_some_and(|h| h.ambiguous)
            || (hint.is_none() && (row.parent_id.is_some() || attr("bind_group").is_some()));
        let block_id = row.block_id.as_str();
        candidate.flags = Flags {
            retired: row.deleted,
            partial: row.partial,
            unbound: row.unbound,
            example: row.example,
            unsupported: !covered
                || hint.is_some_and(|h| h.unsupported)
                || near_password_is_shadowed_with_decisions(
                    &near_hits[index],
                    near_hits_by_block
                        .get(block_id)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]),
                    |span| {
                        near_password_caches
                            .entry(block_id)
                            .or_insert_with(|| {
                                texts
                                    .get(block_id)
                                    .map(|text| NearPasswordBlockCache::new(text))
                            })
                            .as_ref()
                            .is_some_and(|cache| cache.says_password_equals_account(span))
                    },
                    &decisions.selected,
                ),
            ambiguous,
            low_entropy: hint.is_some_and(|h| h.low_entropy),
            worker_pending: attr("canon_pending") == Some("worker"),
        };
        let family = match ty {
            EntityType::MobileDeviceId | EntityType::BankCard => {
                Some(OverlapFamily::MobileIdOrBankCard)
            }
            EntityType::Credential | EntityType::PasswordHash => {
                Some(OverlapFamily::SecretOrPasswordHash)
            }
            EntityType::FilePath | EntityType::WebPath => Some(OverlapFamily::FileOrWebPath),
            _ => None,
        };
        candidate.hints = Hints {
            structure: hint.is_some_and(|h| h.structure),
            context: hint.is_some_and(|h| h.context),
            exclusive_family: family,
            // 同主区间、同完整证据须另由仲裁核验。
            wechat_phone: hint
                .filter(|h| h.wechat_phone)
                .map(|_| row.block_id.as_str()),
        };
        candidate.sibling_binding = if hint.is_some() && !ambiguous {
            attr("bind_group")
                .zip(attr("bind_role"))
                .map(|(group, role)| SiblingBinding { group, role })
        } else {
            None
        };
        if let Some(parent) = row.parent_id.as_deref() {
            if let Some((parent, relation)) = by_id
                .get(parent)
                .zip(attr("nested_rel").and_then(parse_enum))
            {
                candidate.dependency = if candidate.sibling_binding.is_some()
                    && rows[*parent].block_id != row.block_id
                {
                    Dependency::Sibling {
                        parent: key(*parent),
                        relation,
                    }
                } else {
                    Dependency::Nested {
                        parent: key(*parent),
                        relation,
                    }
                };
            } else {
                candidate.flags.ambiguous = true;
            }
        }
        candidates.push(candidate);
    }
    let outcome = arbitration::arbitrate(
        DocumentInput {
            document_id: document,
            ir_revision: generation,
            blocks: &blocks,
            ruleset_fingerprint: fingerprint,
            max_supports: MAX_MENTIONS as usize,
            preview_types: &[],
        },
        &candidates,
        manual,
    )
    .map_err(|_| SqlError::row_shape(0))?;
    Ok(Some(ArbitrationSnapshot {
        revision: outcome.revision,
        ruleset: outcome.ruleset_fingerprint,
        parse_generation: head.generation,
        winners: outcome
            .winners
            .into_iter()
            .map(|winner| winner.representative.key.mention_id.to_owned())
            .collect(),
        relations: outcome
            .relations
            .into_iter()
            .map(|edge| {
                (
                    edge.relation,
                    edge.from.mention_id.to_owned(),
                    edge.to.mention_id.to_owned(),
                )
            })
            .collect(),
        pending: outcome
            .selections
            .values()
            .filter(|state| matches!(state, arbitration::SelectionState::Pending))
            .count(),
        diagnostics: outcome.diagnostics,
    }))
}

fn decode_fingerprint(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 {
        return None;
    }
    let mut result = [0; 32];
    for (slot, pair) in result.iter_mut().zip(text.as_bytes().as_chunks::<2>().0) {
        let pair = std::str::from_utf8(pair).ok()?;
        *slot = u8::from_str_radix(pair, 16).ok()?;
    }
    Some(result)
}

#[cfg(test)]
mod near_password_tests {
    use super::*;

    fn says_password_equals_account_before(
        text: &str,
        span: (u64, u64),
        account_overlap: bool,
    ) -> bool {
        if !account_overlap {
            return false;
        }
        let Ok(start) = usize::try_from(span.0) else {
            return false;
        };
        let Ok(end) = usize::try_from(span.1) else {
            return false;
        };
        let Some(value) = text.get(start..end) else {
            return false;
        };
        let line_start = text[..start].rfind(['\n', '\r']).map_or(0, |i| i + 1);
        let line_end = text[end..]
            .find(['\n', '\r'])
            .map_or(text.len(), |i| end + i);
        let line = &text[line_start..line_end];
        if !line.contains(value) {
            return false;
        }
        let compact: String = line
            .chars()
            .filter(|ch| {
                !ch.is_whitespace() && !matches!(ch, ':' | '：' | '也' | '都' | '均' | '为' | '是')
            })
            .collect();
        let secrets = ["口令", "密码"];
        let accounts = ["账号", "帐号", "用户名", "登录名"];
        secrets.iter().any(|secret| {
            accounts.iter().any(|account| {
                [
                    format!("{secret}同{account}"),
                    format!("{secret}与{account}相同"),
                    format!("{secret}和{account}相同"),
                    format!("{secret}跟{account}相同"),
                    format!("{secret}与{account}一致"),
                    format!("{secret}和{account}一致"),
                    format!("{secret}跟{account}一致"),
                    format!("{secret}与{account}一样"),
                    format!("{secret}和{account}一样"),
                    format!("{secret}跟{account}一样"),
                    format!("{account}同{secret}"),
                    format!("{account}与{secret}相同"),
                    format!("{account}和{secret}相同"),
                    format!("{account}跟{secret}相同"),
                    format!("{account}与{secret}一致"),
                    format!("{account}和{secret}一致"),
                    format!("{account}跟{secret}一致"),
                    format!("{account}与{secret}一样"),
                    format!("{account}和{secret}一样"),
                    format!("{account}跟{secret}一样"),
                ]
                .iter()
                .any(|pattern| compact.contains(pattern))
            })
        })
    }

    #[test]
    fn ext_012_near_password_decisions_five_by_four_match_the_main_route() {
        let candidate = NearPasswordHit {
            block_id: "block",
            kind: EntityType::Credential,
            rule: Some(NEAR_PASSWORD_RULE),
            span: (10, 20),
            credential_kind_password: false,
            rejected: false,
            user_rejected: false,
            user_protected: false,
        };
        let blocker = NearPasswordHit {
            block_id: "block",
            kind: EntityType::Account,
            rule: Some("sys.account-label"),
            span: (10, 20),
            credential_kind_password: false,
            rejected: false,
            user_rejected: false,
            user_protected: false,
        };
        for near_state in ["none", "selected", "confirmed", "merged", "rejected"] {
            for blocker_state in ["none", "confirmed", "merged", "rejected"] {
                let mut candidate = candidate;
                let mut blocker = blocker;
                let mut selected = NearPasswordSelections::new();
                match near_state {
                    "selected" => {
                        selected.insert(("block".to_owned(), 10, 20, EntityType::Credential));
                    }
                    "confirmed" | "merged" => candidate.user_protected = true,
                    "rejected" => candidate.user_rejected = true,
                    _ => {}
                }
                blocker.user_rejected = blocker_state == "rejected";
                let shadowed = near_password_is_shadowed_with_decisions(
                    &candidate,
                    &[candidate, blocker],
                    |_| false,
                    &selected,
                );
                let expected = !matches!(near_state, "selected" | "confirmed" | "merged")
                    && blocker_state != "rejected";
                assert_eq!(
                    shadowed, expected,
                    "近口令={near_state} 压制者={blocker_state}"
                );
            }
        }
    }

    #[test]
    fn ext_012_password_equals_account_phrase_only_applies_on_the_same_line() {
        let check = |text: &str, shadowed| {
            let start = text.find("Fict#102").expect("候选值");
            let candidate = NearPasswordHit {
                block_id: "block",
                kind: EntityType::Credential,
                rule: Some(NEAR_PASSWORD_RULE),
                span: (start as u64, (start + "Fict#102".len()) as u64),
                credential_kind_password: false,
                rejected: false,
                user_rejected: false,
                user_protected: false,
            };
            let blocker = NearPasswordHit {
                block_id: "block",
                kind: EntityType::Account,
                rule: Some("sys.account-label"),
                span: candidate.span,
                credential_kind_password: false,
                rejected: false,
                user_rejected: false,
                user_protected: false,
            };
            assert_eq!(
                near_password_is_shadowed(&candidate, &[candidate, blocker], Some(text)),
                shadowed,
                "文本={text:?}"
            );
        };

        for separator in ["\n", "\r\n", "\r"] {
            let phrase = "口令和账号一样";
            let candidate = "账号 Fict#102";
            check(
                &format!("上行{separator}{candidate}，{phrase}{separator}下行"),
                false,
            );
            check(&format!("{phrase}{separator}{candidate}"), true);
            check(&format!("{candidate}{separator}{phrase}"), true);
        }
    }

    #[test]
    fn ext_012_near_password_fast_check_matches_the_previous_writing() {
        let mut phrases = Vec::new();
        for secret in ["口令", "密码"] {
            for account in ["账号", "帐号", "用户名", "登录名"] {
                phrases.push(format!("{secret}同{account}"));
                phrases.push(format!("{account}同{secret}"));
                for join in ["与", "和", "跟"] {
                    for equal in ["相同", "一致", "一样"] {
                        phrases.push(format!("{secret}{join}{account}{equal}"));
                        phrases.push(format!("{account}{join}{secret}{equal}"));
                    }
                }
            }
        }
        assert_eq!(phrases.len(), 160);
        let mut seed = 0x6f24_bbb1_u32;
        let mut sample = |bound: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as usize % bound
        };
        let separators = ["\n", "\r\n", "\r"];
        let inserts = [
            "", "也", "都", "均", "为", "是", ":", "：", " ", "\t", "\u{a0}", "\u{3000}",
        ];
        let mut candidates = 0;
        const TEXTS: usize = 3_200;
        for case in 0..TEXTS {
            let (phrase, placement) = if case < phrases.len() {
                (&phrases[case], 0)
            } else {
                (&phrases[sample(phrases.len())], sample(4))
            };
            let mut decorated = String::new();
            for ch in phrase.chars() {
                decorated.push(ch);
                decorated.push_str(inserts[sample(inserts.len())]);
            }
            let separator = separators[sample(separators.len())];
            let count = if case % 400 == 0 { 220 } else { 1 + sample(5) };
            let mut text = String::new();
            if placement == 1 {
                text.push_str(&decorated);
                text.push_str(separator);
            }
            let mut spans = Vec::with_capacity(count);
            if placement == 0 {
                text.push_str(&decorated);
                text.push('，');
            }
            for index in 0..count {
                text.push_str("账号 ");
                let value = format!("Fict{case}_{index}102");
                let start = text.len();
                text.push_str(&value);
                text.push('，');
                spans.push((start as u64, (start + value.len()) as u64));
            }
            if placement == 2 {
                text.push_str(separator);
                text.push_str(&decorated);
            }
            if case >= phrases.len() && sample(2) == 0 {
                text.push_str(separator);
                text.push_str("账号 ");
                let start = text.len();
                text.push_str("FictExtra102");
                spans.push((start as u64, text.len() as u64));
                text.push('，');
                text.push_str(&decorated);
            }
            let cache = NearPasswordBlockCache::new(&text);
            for (index, span) in spans.into_iter().enumerate() {
                let account_overlap = (index == 0 && case < phrases.len()) || sample(2) == 0;
                let old = says_password_equals_account_before(&text, span, account_overlap);
                if index == 0 && case < phrases.len() {
                    assert!(old, "句式 {case} 未进入旧判断的正例");
                }
                let new = account_overlap && cache.says_password_equals_account(span);
                assert_eq!(
                    new, old,
                    "样例 {case}，范围 {span:?}，与账号重叠 {account_overlap}，合成文本 {text:?}"
                );
                candidates += 1;
            }
        }
        println!("对照 {TEXTS} 份合成文本、{candidates} 个候选");
    }

    #[test]
    fn ext_012_password_equals_account_ignores_invalid_spans() {
        let text = "口令同账号，账号 Fict102";
        let cache = NearPasswordBlockCache::new(text);
        for span in [(1, 4), (0, 1), (3, 0), (0, u64::MAX), (u64::MAX, u64::MAX)] {
            assert!(!cache.says_password_equals_account(span), "范围 {span:?}");
        }
    }
}
