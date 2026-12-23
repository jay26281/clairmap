//! 重新解析会让人工登记的实体失效：做之前留下来问，做完之后说清哪几个、怎么接回（EXT-010、NTE-003）。
//!
//! 所有会让已有资料换一代的入口都过 [`Gate`]，规矩只在这里：没有影响的照做；有影响的没得到确认就不做，
//! 旧结果照常可用。判断和入队在同一个写事务里；入队之后不许再登记（`parse::reparse_pending`），
//! 所以提交新一代时失效的一定是用户看过的那几个。

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::audit::Via;
use clairmap_contracts::cli::{ErrorCode, ErrorInfo};
use clairmap_contracts::ingest::ReadAs;
use clairmap_contracts::registered::{
    HeldDocument, HoldReason, ImpactKind, RecoveryAction, RegisteredHold, RegisteredImpact,
    RegisteredLoss, RegisteredNext,
};
use sha2::{Digest, Sha256};

use crate::Engine;
use crate::infra::db::{DbError, Query, SqlError};
use crate::modules::project::ProjectSession;
use crate::modules::resolve::{self, Impact, Recovery, RegisteredSupport};
use crate::runtime::Runtime;

/// 一次回执里最多列多少份资料、每处最多列多少个实体；其余只给个数。
const MAX_DOCUMENTS: usize = 50;
const MAX_ENTITIES: usize = 50;

/// 用户对“会失效”的答复。
#[derive(Default)]
pub(super) struct Consent<'a> {
    /// 对点名的这一份资料明确同意。只有单份的命令能给。
    pub(super) named: bool,
    /// 看过的名单代号：名单没变才算数。
    pub(super) listed: Option<&'a str>,
}

/// 重新入队之前的关口。先 `new` 读出全项目还活着的登记，再对每份资料问 [`Gate::admit`]。
pub(super) struct Gate {
    registered: BTreeMap<String, BTreeSet<RegisteredSupport>>,
    released: bool,
    held: BTreeSet<String>,
}

impl Gate {
    pub(super) fn new(view: &Query<'_>) -> Result<Self, SqlError> {
        let mut registered = BTreeMap::<_, BTreeSet<_>>::new();
        for support in resolve::live_registrations(view)? {
            registered
                .entry(support.document.clone())
                .or_default()
                .insert(support);
        }
        Ok(Self {
            registered,
            released: false,
            held: BTreeSet::new(),
        })
    }

    /// 这些资料要一起重新解析；用户的答复对得上就全部放行。
    pub(super) fn consent(&mut self, documents: &[String], consent: &Consent<'_>) {
        let affected: Vec<_> = documents
            .iter()
            .filter(|doc| self.registered.contains_key(*doc))
            .collect();
        self.released = consent.listed.map_or(consent.named, |listed| {
            listed == list_code(affected.iter().flat_map(|doc| &self.registered[*doc]))
        });
    }

    /// 能不能重新解析这份资料；不能的记下来，由 [`Gate::hold`] 列出。
    pub(super) fn admit(&mut self, document: &str) -> bool {
        if self.released || !self.registered.contains_key(document) {
            return true;
        }
        self.held.insert(document.to_owned());
        false
    }

    /// 留下来的资料与会受影响的实体；没有则为空。
    pub(super) fn hold(
        &self,
        view: &Query<'_>,
        ocr_enabled: bool,
    ) -> Result<Option<RegisteredHold>, SqlError> {
        if self.held.is_empty() {
            return Ok(None);
        }
        let supports = |doc: &String| self.registered[doc].iter().cloned();
        let all: BTreeSet<_> = self.held.iter().flat_map(supports).collect();
        let mut items = Vec::new();
        for document in self.held.iter().take(MAX_DOCUMENTS) {
            let impacts = resolve::impacts(view, &supports(document).collect())?;
            let omitted = impacts.len().saturating_sub(MAX_ENTITIES) as u64;
            items.push(HeldDocument {
                document_id: document.clone(),
                name: crate::modules::ingest::pipeline_file_name(view, document)?,
                read_as: None,
                entities: impacts
                    .into_iter()
                    .take(MAX_ENTITIES)
                    .map(|impact| shown(impact, ocr_enabled, Vec::new()))
                    .collect(),
                omitted,
            });
        }
        let entities: BTreeSet<_> = resolve::impacts(view, &all)?
            .into_iter()
            .map(|impact| impact.entity)
            .collect();
        Ok(Some(RegisteredHold {
            reason: HoldReason::RegisteredEntities,
            documents: self.held.len() as u64,
            entities: entities.len() as u64,
            omitted: (self.held.len() - items.len()) as u64,
            items,
            confirmation: Some(list_code(&all)),
        }))
    }
}

/// 这些资料要改成的读法写进名单：确认时照样带上。
pub(super) fn with_read_as(held: &mut RegisteredHold, read_as: Option<ReadAs>) {
    for item in &mut held.items {
        item.read_as = read_as;
    }
}

/// 导入带 `--read-as` 时留着没改读法的资料（D201）。确认只能逐份做，所以多于一份时不给整张名单的代号。
pub(super) fn import_hold(
    view: &Query<'_>,
    documents: &[String],
    read_as: ReadAs,
    ocr_enabled: bool,
) -> Result<Option<RegisteredHold>, SqlError> {
    if documents.is_empty() {
        return Ok(None);
    }
    let mut gate = Gate::new(view)?;
    for document in documents {
        gate.admit(document);
    }
    let mut held = gate.hold(view, ocr_enabled)?;
    if let Some(held) = &mut held {
        with_read_as(held, Some(read_as));
        if held.documents > 1 {
            held.confirmation = None;
        }
    }
    Ok(held)
}

/// 还没补做文字识别、因为会让人工登记的实体失效而留着的资料，各会影响几处登记。
/// 每次现算：确认做完、实体失效或改掉之后自己消失，不另存一份状态。
pub(super) fn reparse_waiting(view: &Query<'_>) -> Result<BTreeMap<String, u64>, SqlError> {
    let mut out = BTreeMap::new();
    for (document, supports) in Gate::new(view)?.registered {
        if crate::modules::parse::ocr_pending_generation(view, &document)?.is_some() {
            let entities: BTreeSet<_> = supports.iter().map(|s| s.entity.as_str()).collect();
            let count = entities.len() as u64;
            out.insert(document, count);
        }
    }
    Ok(out)
}

/// 名单的代号：资料、登记与现在归属的实体都不变才相同。只用来认出名单变没变，不是凭据。
fn list_code<'a>(supports: impl IntoIterator<Item = &'a RegisteredSupport>) -> String {
    let mut digest = Sha256::new();
    for support in supports.into_iter().collect::<BTreeSet<_>>() {
        for part in [&support.document, &support.basis, &support.entity] {
            digest.update(part.as_bytes());
            digest.update([0]);
        }
    }
    digest.finalize()[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn shown(impact: Impact, ocr_enabled: bool, next: Vec<RegisteredNext>) -> RegisteredImpact {
    RegisteredImpact {
        entity_id: impact.entity,
        name: impact.name,
        state: impact.state,
        impact: impact.kind,
        documents: impact.documents.into_iter().collect(),
        needs_ocr: impact.from_ocr && !ocr_enabled,
        next,
    }
}

pub(super) fn next_step(recovery: &Recovery) -> RegisteredNext {
    let action = match recovery {
        Recovery::Reextract { .. } => RecoveryAction::Reextract,
        Recovery::Register { .. } => RecoveryAction::Register,
        Recovery::Find { .. } => RecoveryAction::Find,
        Recovery::Unrecognized { .. } => RecoveryAction::Unrecognized,
        Recovery::EnableOcr { .. } => RecoveryAction::EnableOcr,
        Recovery::Automatic => RecoveryAction::Automatic,
        Recovery::SourceRemoved => RecoveryAction::SourceRemoved,
    };
    let (mention_id, moved) = match recovery {
        Recovery::Register { mention, moved, .. } => (Some(mention.clone()), *moved),
        _ => (None, false),
    };
    RegisteredNext {
        action,
        document_id: recovery.document().map(str::to_owned),
        mention_id,
        moved,
    }
}

/// 一次处理之前还活着的登记；处理完再比一次，少掉的就是这次弄没的。
/// 重新解析、补做识别、重抽、后台推进都用它，不按入口各写一套。
pub(super) struct Before(BTreeSet<RegisteredSupport>);

impl Before {
    pub(super) fn read(session: &ProjectSession) -> Result<Self, DbError> {
        session.db.read(resolve::live_registrations).map(Self)
    }

    /// 这次失效了哪几个、各处怎么接回。
    pub(super) fn loss(
        self,
        runtime: &Runtime,
        session: &ProjectSession,
    ) -> Result<Option<RegisteredLoss>, DbError> {
        if self.0.is_empty() {
            return Ok(None);
        }
        session.db.read(|view| {
            let after: BTreeSet<_> = resolve::live_registrations(view)?
                .into_iter()
                .map(|s| (s.basis, s.document))
                .collect();
            let lost: BTreeSet<_> = self
                .0
                .into_iter()
                .filter(|s| !after.contains(&(s.basis.clone(), s.document.clone())))
                .collect();
            if lost.is_empty() {
                return Ok(None);
            }
            let impacts = resolve::impacts(view, &lost)?;
            let recoveries = resolve::recoveries(
                view,
                &session.id,
                &runtime.client,
                impacts.iter().flat_map(|impact| &impact.registrations),
            )
            .map_err(decision_sql)?;
            let mut entities = Vec::new();
            for impact in impacts {
                let next: Vec<_> = impact
                    .registrations
                    .iter()
                    .filter_map(|id| recoveries.get(id))
                    .map(next_step)
                    .collect();
                // 资料是用户自己删的，不算这次弄没的。
                if next
                    .iter()
                    .all(|step| step.action == RecoveryAction::SourceRemoved)
                {
                    continue;
                }
                entities.push(shown(impact, true, next));
            }
            if entities.is_empty() {
                return Ok(None);
            }
            let total = entities.len();
            entities.truncate(MAX_ENTITIES);
            Ok(Some(RegisteredLoss {
                total: total as u64,
                omitted: (total - entities.len()) as u64,
                entities,
                held: None,
            }))
        })
    }
}

fn decision_sql(error: resolve::EntityDecisionError) -> SqlError {
    match error {
        resolve::EntityDecisionError::Sql(error) => error,
        _ => SqlError::row_shape(0),
    }
}

/// 不能代人确认、也不交付资料内容的入口：只给编号与个数。
pub(super) fn redact(engine: &Engine, loss: &mut RegisteredLoss) {
    if engine.via != Via::Mcp {
        return;
    }
    let hide = |entities: &mut Vec<RegisteredImpact>| {
        for impact in entities {
            impact.name = None;
        }
    };
    hide(&mut loss.entities);
    if let Some(held) = &mut loss.held {
        held.confirmation = None;
        for item in &mut held.items {
            item.name = None;
            hide(&mut item.entities);
        }
    }
}

/// 同一条命令分几段推进（中途问过口令）时合成一份；各段失效的登记不会重复。
pub(super) fn merge(
    first: Option<RegisteredLoss>,
    next: Option<RegisteredLoss>,
) -> Option<RegisteredLoss> {
    match (first, next) {
        (Some(mut first), Some(next)) => {
            first.total += next.total;
            first.omitted += next.omitted;
            first.entities.extend(next.entities);
            first.omitted += first.entities.len().saturating_sub(MAX_ENTITIES) as u64;
            first.entities.truncate(MAX_ENTITIES);
            first.held = first.held.or(next.held);
            Some(first)
        }
        (first, next) => first.or(next),
    }
}

/// 把留下的资料并进回执。
pub(super) fn with_hold(
    loss: Option<RegisteredLoss>,
    held: Option<RegisteredHold>,
) -> Option<RegisteredLoss> {
    match (loss, held) {
        (loss, None) => loss,
        (loss, held) => Some(RegisteredLoss {
            held,
            ..loss.unwrap_or_default()
        }),
    }
}

/// 整条没做：单份重新解析没有得到确认。文字只有个数，名字在结果数据里。
pub(super) fn refused(held: &RegisteredHold) -> ErrorInfo {
    let (retired, partial) = held.items.iter().flat_map(|item| &item.entities).fold(
        (0, 0),
        |(retired, partial), impact| match impact.impact {
            ImpactKind::Retired => (retired + 1, partial),
            ImpactKind::Partial => (retired, partial + 1),
        },
    );
    let text = match (retired, partial) {
        (_, 0) => format!("会让 {} 个人工登记的实体失效", held.entities),
        (0, _) => format!("会让 {} 个人工登记的实体少掉这份资料的证据", held.entities),
        _ => format!(
            "会影响 {} 个人工登记的实体，有的整个失效，有的只少掉这份资料的证据",
            held.entities
        ),
    };
    ErrorInfo {
        code: ErrorCode::Usage,
        message: format!("没有重新解析：{text}，要你确认才做。什么都没有改动"),
        hint: None,
        advice: None,
    }
}

/// 导入照做了，只有这些没改读法。
pub(super) fn unread(held: &RegisteredHold) -> String {
    format!(
        "{} 份没改读法，因为上面有人工登记的人：改读法要重新解析，会影响其中 {} 个，要你逐份确认才做；其余的已照做",
        held.documents, held.entities
    )
}

/// 批量的做了一部分：没有影响的照做，其余留着。
pub(super) fn partial(held: &RegisteredHold) -> ErrorInfo {
    ErrorInfo {
        code: ErrorCode::Partial,
        message: format!(
            "有 {} 份资料留着没有重新解析：会影响 {} 个人工登记的实体，要你确认才做；其余的已照做",
            held.documents, held.entities
        ),
        hint: None,
        advice: None,
    }
}
