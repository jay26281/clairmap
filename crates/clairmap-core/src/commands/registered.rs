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

/// 文字识别现在能不能做。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum OcrReady {
    Ready,
    /// 配置里关着，或这次命令不做。
    Disabled,
    /// 开着，但没有可用的模型。
    NoModel,
}

/// 留下来的这几份能不能用一条命令一起做。
#[derive(Clone, Copy)]
pub(super) enum Batch<'a> {
    None,
    /// `parse run --ocr-pending`，这次轮到的资料，按编号升序。
    OcrPending(&'a [String]),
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

    /// 这些资料要一起重新解析；用户的答复对得上就全部放行。名单按现在的影响重算，和他看到的不一样就不算答复过。
    pub(super) fn consent(
        &mut self,
        view: &Query<'_>,
        documents: &[String],
        consent: &Consent<'_>,
    ) -> Result<(), SqlError> {
        self.released = match consent.listed {
            None => consent.named,
            Some(listed) => {
                let supports = self.supports(documents);
                let impacts = resolve::impacts(view, &supports, &self.going(view)?)?;
                listed == list_code(&supports, &impacts)
            }
        };
        Ok(())
    }

    fn supports<'a>(
        &self,
        documents: impl IntoIterator<Item = &'a String>,
    ) -> BTreeSet<RegisteredSupport> {
        documents
            .into_iter()
            .filter_map(|doc| self.registered.get(doc))
            .flatten()
            .cloned()
            .collect()
    }

    /// 别的资料已经在换代的，那上面的登记不再算作证据。
    fn going(&self, view: &Query<'_>) -> Result<BTreeSet<RegisteredSupport>, SqlError> {
        resolve::already_going(view, self.registered.values().flatten())
    }

    /// 能不能重新解析这份资料；不能的记下来，由 [`Gate::hold`] 列出。
    pub(super) fn admit(&mut self, document: &str) -> bool {
        if self.released || !self.registered.contains_key(document) {
            return true;
        }
        self.held.insert(document.to_owned());
        false
    }

    /// 留下来的资料与会受影响的实体；没有则为空。每份的影响与代号按只做那一份算，整张名单的按一起做算。
    pub(super) fn hold(
        &self,
        view: &Query<'_>,
        ocr: OcrReady,
        batch: Batch<'_>,
    ) -> Result<Option<RegisteredHold>, SqlError> {
        if self.held.is_empty() {
            return Ok(None);
        }
        let all = self.supports(&self.held);
        let going = self.going(view)?;
        let together = resolve::impacts(view, &all, &going)?;
        let kinds: BTreeMap<_, _> = together.iter().map(|i| (&i.entity, i.kind)).collect();
        let useless = |doc: &String| match batch {
            Batch::OcrPending(documents) => {
                ocr != OcrReady::Ready && documents.binary_search(doc).is_ok()
            }
            Batch::None => false,
        };
        let mut items = Vec::new();
        for document in self.held.iter().take(MAX_DOCUMENTS) {
            let supports = self.supports([document]);
            let impacts = resolve::impacts(view, &supports, &going)?;
            let confirmation = (!useless(document)).then(|| list_code(&supports, &impacts));
            let omitted = impacts.len().saturating_sub(MAX_ENTITIES) as u64;
            items.push(HeldDocument {
                document_id: document.clone(),
                name: crate::modules::ingest::pipeline_file_name(view, document)?,
                read_as: None,
                entities: impacts
                    .into_iter()
                    .take(MAX_ENTITIES)
                    .map(|impact| {
                        let together = kinds
                            .get(&impact.entity)
                            .copied()
                            .filter(|kind| *kind != impact.kind);
                        RegisteredImpact {
                            together,
                            ..shown(impact, ocr, Vec::new())
                        }
                    })
                    .collect(),
                confirmation,
                omitted,
            });
        }
        let retired = |impact: &&Impact| impact.kind == ImpactKind::Retired;
        let blocked = self.held.iter().any(useless);
        // 整批的代号只在有一条命令正好做这几份时才给。
        let whole = self.held.len() == 1
            || matches!(batch, Batch::OcrPending(documents)
                if self.held.iter().all(|doc| documents.binary_search(doc).is_ok()));
        Ok(Some(RegisteredHold {
            reason: if blocked {
                HoldReason::OcrUnavailable
            } else {
                HoldReason::RegisteredEntities
            },
            documents: self.held.len() as u64,
            entities: together.len() as u64,
            retired: together.iter().filter(retired).count() as u64,
            omitted: (self.held.len() - items.len()) as u64,
            items,
            confirmation: (whole && !blocked).then(|| list_code(&all, &together)),
        }))
    }
}

/// 这些资料要改成的读法写进名单：确认时照样带上。
pub(super) fn with_read_as(held: &mut RegisteredHold, read_as: Option<ReadAs>) {
    for item in &mut held.items {
        item.read_as = read_as;
    }
}

/// 只列不做：这几份重新解析会影响哪些人工登记的实体。确认只能逐份做。
pub(super) fn preview(
    view: &Query<'_>,
    documents: &[String],
    read_as: Option<ReadAs>,
    ocr: OcrReady,
) -> Result<Option<RegisteredHold>, SqlError> {
    if documents.is_empty() {
        return Ok(None);
    }
    let mut gate = Gate::new(view)?;
    for document in documents {
        gate.admit(document);
    }
    let mut held = gate.hold(view, ocr, Batch::None)?;
    if let Some(held) = &mut held {
        with_read_as(held, read_as);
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

/// 名单的代号：资料、登记、现在归属的实体与各自的影响程度都不变才相同。只用来认出名单变没变，不是凭据。
fn list_code(supports: &BTreeSet<RegisteredSupport>, impacts: &[Impact]) -> String {
    let mut digest = Sha256::new();
    let mut part = |text: &str| {
        digest.update(text.as_bytes());
        digest.update([0]);
    };
    for support in supports {
        part(&support.document);
        part(&support.basis);
        part(&support.entity);
    }
    for impact in impacts {
        part(&impact.entity);
        part(match impact.kind {
            ImpactKind::Retired => "retired",
            ImpactKind::Partial => "partial",
        });
    }
    digest.finalize()[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn shown(impact: Impact, ocr: OcrReady, next: Vec<RegisteredNext>) -> RegisteredImpact {
    RegisteredImpact {
        entity_id: impact.entity,
        name: impact.name,
        state: impact.state,
        impact: impact.kind,
        together: None,
        documents: impact.documents.into_iter().collect(),
        needs_ocr: impact.from_ocr && ocr != OcrReady::Ready,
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
            // 资料是用户自己删的，不算这次弄没的。
            let mut impacts = Vec::new();
            for impact in resolve::impacts(view, &lost, &BTreeSet::new())? {
                let mut kept = false;
                for document in &impact.documents {
                    kept |= crate::modules::ingest::search_document(view, document)?;
                }
                if kept {
                    impacts.push(impact);
                }
            }
            if impacts.is_empty() {
                return Ok(None);
            }
            // 先截到要列的个数，再逐个算找回的办法：一次弄没几千个时不白算。
            let total = impacts.len();
            impacts.truncate(MAX_ENTITIES);
            let recoveries = resolve::recoveries(
                view,
                &session.id,
                &runtime.client,
                impacts.iter().flat_map(|impact| &impact.registrations),
            )
            .map_err(decision_sql)?;
            let entities: Vec<_> = impacts
                .into_iter()
                .map(|impact| {
                    let next = impact
                        .registrations
                        .iter()
                        .filter_map(|id| recoveries.get(id))
                        .map(next_step)
                        .collect();
                    shown(impact, OcrReady::Ready, next)
                })
                .collect();
            Ok(Some(RegisteredLoss {
                total: total as u64,
                omitted: (total - entities.len()) as u64,
                entities,
                project: Some(session.id.clone()),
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
            item.confirmation = None;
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
    project: &str,
) -> Option<RegisteredLoss> {
    match (loss, held) {
        (loss, None) => loss,
        (loss, held) => Some(RegisteredLoss {
            held,
            project: Some(project.to_owned()),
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
    let retired = if held.retired > 0 {
        format!("，一起做会整个失效 {} 个", held.retired)
    } else {
        String::new()
    };
    let ask = match held.reason {
        HoldReason::OcrUnavailable => {
            "没有可用的文字识别模型，做了也认不出字、登记白白失效，所以没有做，确认也不做；先装好模型"
        }
        _ => "要你确认才做",
    };
    ErrorInfo {
        code: ErrorCode::Partial,
        message: format!(
            "有 {} 份资料留着没有重新解析：会影响 {} 个人工登记的实体{retired}，{ask}；其余的已照做",
            held.documents, held.entities
        ),
        hint: None,
        advice: None,
    }
}
