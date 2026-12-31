//! 重新解析会让人工处理过的实体失效：做之前留下来问，做完之后说清哪几个、怎么接回（EXT-010、NTE-003）。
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
    RegisteredLoss, RegisteredNext, SelectedText,
};
use sha2::{Digest, Sha256};

use crate::Engine;
use crate::infra::db::{DbError, Query, SqlError};
use crate::modules::project::ProjectSession;
use crate::modules::resolve::{self, Current, Impact, Loose, People, Recovery, Redo, Standing};
use crate::runtime::Runtime;

/// 一次回执里最多列多少份资料、每处最多列多少个实体；其余只给个数。
const MAX_DOCUMENTS: usize = 500;
const MAX_ENTITIES: usize = 50;
/// 事前的名单尽量给全：要看过才确认。文本输出自己截短。
const MAX_LISTED: usize = 2000;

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

/// 重新入队之前的关口。先 `new` 读出人工处理过的人与他们的全部证据，再对每份资料问 [`Gate::admit`]。
pub(super) struct Gate {
    people: People,
    /// 要改成的读法；没有改读法为空。
    read_as: Option<ReadAs>,
    ocr: OcrReady,
    /// 用户确认过的那几份。
    released: BTreeSet<String>,
    held: BTreeSet<String>,
}

impl Gate {
    /// `documents` 是这条命令可能重新解析的全部资料。
    pub(super) fn new(
        view: &Query<'_>,
        documents: &BTreeSet<String>,
        read_as: Option<ReadAs>,
        ocr: OcrReady,
    ) -> Result<Self, SqlError> {
        let people = People::read(view, documents, Current::Parsed)?;
        Ok(Self {
            people,
            read_as,
            ocr,
            released: BTreeSet::new(),
            held: BTreeSet::new(),
        })
    }

    /// 这些资料要一起重新解析；用户的答复对得上就放行名单上的，之外的照旧要问。名单按现在的影响重算，和他看到的不一样就不算答复过。
    pub(super) fn consent(
        &mut self,
        view: &Query<'_>,
        documents: &[String],
        consent: &Consent<'_>,
    ) -> Result<(), SqlError> {
        let held: BTreeSet<_> = documents
            .iter()
            .filter(|doc| self.people.affected(doc))
            .cloned()
            .collect();
        let agreed = match consent.listed {
            None => consent.named,
            Some(listed) => listed == self.list_code(&held, &self.forecast(view, &held)?),
        };
        if agreed {
            self.released = held;
        }
        Ok(())
    }

    fn forecast(
        &self,
        view: &Query<'_>,
        documents: &BTreeSet<String>,
    ) -> Result<Vec<Impact>, SqlError> {
        self.people.forecast(
            view,
            &Redo {
                documents,
                read_as: self.read_as,
                ocr_ready: self.ocr == OcrReady::Ready,
            },
        )
    }

    /// 能不能重新解析这份资料；不能的记下来，由 [`Gate::hold`] 列出。
    pub(super) fn admit(&mut self, document: &str) -> bool {
        if !self.released.contains(document) && self.people.affected(document) {
            self.held.insert(document.to_owned());
            return false;
        }
        true
    }

    /// 留下来的资料与会受影响的实体；没有则为空。每份的影响与代号按只做那一份算，整张名单的按一起做算。
    pub(super) fn hold(
        &self,
        view: &Query<'_>,
        batch: Batch<'_>,
    ) -> Result<Option<RegisteredHold>, SqlError> {
        if self.held.is_empty() {
            return Ok(None);
        }
        let ocr = self.ocr;
        let together = self.forecast(view, &self.held)?;
        let useless = |doc: &String| match batch {
            Batch::OcrPending(documents) => {
                ocr != OcrReady::Ready && documents.binary_search(doc).is_ok()
            }
            Batch::None => false,
        };
        let mut items = Vec::new();
        for document in self.held.iter().take(MAX_DOCUMENTS) {
            let only = [document.clone()].into();
            let mut impacts = self.forecast(view, &only)?;
            let confirmation = (!useless(document)).then(|| self.list_code(&only, &impacts));
            // 别处没有证据的最可能整个失效，排在前面。
            // 多半会自动接上的放最后，显示时只给个数。
            impacts.sort_by_key(|impact| (impact.minor, !impact.only_here));
            let omitted = impacts.len().saturating_sub(MAX_LISTED) as u64;
            items.push(HeldDocument {
                document_id: document.clone(),
                name: crate::modules::ingest::pipeline_file_name(view, document)?,
                read_as: self.read_as,
                entities: impacts
                    .into_iter()
                    .take(MAX_LISTED)
                    .map(|impact| shown(impact, ocr, Vec::new()))
                    .collect(),
                selections: self.people.loose(&only).into_iter().map(selected).collect(),
                confirmation,
                omitted,
            });
        }
        let count = |kind| together.iter().filter(|i| i.kind == kind).count() as u64;
        let blocked = self.held.iter().any(useless);
        // 整批的代号只管一条命令做得到的那几份：单独一份，或这次轮到补做识别的。自动重排留下的混在里面时另外逐份确认。
        let batched: BTreeSet<String> = match batch {
            _ if self.held.len() == 1 => self.held.clone(),
            Batch::OcrPending(documents) => self
                .held
                .iter()
                .filter(|doc| documents.binary_search(doc).is_ok())
                .cloned()
                .collect(),
            Batch::None => BTreeSet::new(),
        };
        let confirmation = if batched.is_empty() || blocked {
            None
        } else {
            Some(self.list_code(&batched, &self.forecast(view, &batched)?))
        };
        Ok(Some(RegisteredHold {
            reason: if blocked {
                HoldReason::OcrUnavailable
            } else {
                HoldReason::RegisteredEntities
            },
            documents: self.held.len() as u64,
            entities: together.len() as u64,
            retired: count(ImpactKind::Retired),
            possible: count(ImpactKind::Possible),
            omitted: (self.held.len() - items.len()) as u64,
            items,
            confirmation_documents: (confirmation.is_some() && batched.len() < self.held.len())
                .then_some(batched.len() as u64),
            confirmation,
        }))
    }

    /// 名单的代号：资料、各人的证据与归属、影响程度、要改成的读法、识别能不能用都不变才相同。
    /// 只用来认出名单变没变，不是凭据。
    fn list_code(&self, documents: &BTreeSet<String>, impacts: &[Impact]) -> String {
        let mut digest = Sha256::new();
        let mut part = |text: &str| {
            digest.update(text.as_bytes());
            digest.update([0]);
        };
        part(self.read_as.map_or("", ReadAs::as_str));
        part(match self.ocr {
            OcrReady::Ready => "ocr",
            OcrReady::Disabled | OcrReady::NoModel => "no_ocr",
        });
        for impact in impacts {
            part(&impact.entity);
            part(if impact.dormant { "dormant" } else { "shown" });
        }
        for found in self.people.fingerprint(documents) {
            part(&found);
        }
        digest.finalize()[..8]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}

/// 只列不做：这几份重新解析会影响哪些人工处理过的实体。确认只能逐份做。
pub(super) fn preview(
    view: &Query<'_>,
    documents: &[String],
    read_as: Option<ReadAs>,
    ocr: OcrReady,
) -> Result<Option<RegisteredHold>, SqlError> {
    if documents.is_empty() {
        return Ok(None);
    }
    let named = documents.iter().cloned().collect();
    let mut gate = Gate::new(view, &named, read_as, ocr)?;
    for document in documents {
        if gate.people.affected(document) {
            gate.held.insert(document.clone());
        }
    }
    gate.hold(view, Batch::None)
}

/// 还没补做文字识别、因为会让人工处理过的实体失效而留着的资料，各会影响几处登记。
/// 每次现算：确认做完、实体失效或改掉之后自己消失，不另存一份状态。
pub(super) fn reparse_waiting(view: &Query<'_>) -> Result<BTreeMap<String, u64>, SqlError> {
    // 后台状态每隔几秒就查一次：没有等着补做的就不去读那些人。
    let pending = crate::modules::parse::ocr_pending(view)?;
    if pending.is_empty() {
        return Ok(BTreeMap::new());
    }
    let documents = pending
        .iter()
        .map(|(document, _)| document.clone())
        .collect();
    let people = People::read(view, &documents, Current::Parsed)?;
    Ok(pending
        .into_iter()
        .filter_map(|(document, _)| {
            let count = people.count_affected(&document) as u64;
            (count > 0).then_some((document, count))
        })
        .collect())
}

/// 注销这几份以后会整个失效的人：现在靠它们还在，其余的证据都在等着重新解析的资料上。
/// 重新解析时的名单写的是“还在”，所以注销之前要再说一次。
#[derive(serde::Serialize)]
pub(super) struct Stranded(Vec<(String, Option<String>)>);

impl Stranded {
    pub(super) fn read(view: &Query<'_>, documents: &BTreeSet<String>) -> Result<Self, SqlError> {
        resolve::stranded(view, documents).map(Self)
    }

    /// 注销做完以后写进结果：带 `--yes` 的没看过确认框。
    pub(super) fn into_result(
        self,
        view: &Query<'_>,
    ) -> Result<(Vec<RegisteredImpact>, u64), SqlError> {
        let omitted = self.0.len().saturating_sub(MAX_ENTITIES) as u64;
        let mut out = Vec::new();
        for (entity, _) in self.0.into_iter().take(MAX_ENTITIES) {
            out.push(shown(
                resolve::described(view, &entity)?,
                OcrReady::Ready,
                Vec::new(),
            ));
        }
        Ok((out, omitted))
    }

    /// 确认框里另起的一段；没有时为空。
    pub(super) fn text(&self) -> String {
        const SHOWN: usize = 20;
        if self.0.is_empty() {
            return String::new();
        }
        let names: Vec<_> = self
            .0
            .iter()
            .take(SHOWN)
            .map(|(id, name)| match name {
                Some(name) => format!("{}（{id}）", crate::text::safe_display(name)),
                None => id.clone(),
            })
            .collect();
        let more = if self.0.len() > SHOWN { " 等" } else { "" };
        format!(
            "\n有 {} 个人工处理过的实体现在靠它还在，其余的证据都在等着重新解析的资料上，注销后会整个失效：{}{more}。要留住就等重新解析做完再注销。",
            self.0.len(),
            names.join("、"),
        )
    }
}

pub(super) fn shown(impact: Impact, ocr: OcrReady, next: Vec<RegisteredNext>) -> RegisteredImpact {
    RegisteredImpact {
        entity_id: impact.entity,
        name: impact.name,
        state: impact.state,
        impact: impact.kind,
        together: None,
        documents: impact.documents.into_iter().collect(),
        needs_ocr: impact.from_ocr && ocr != OcrReady::Ready,
        needs_model: impact.from_model,
        dormant: impact.dormant,
        returns: impact.minor,
        lost: impact.lost,
        next,
    }
}

pub(super) fn selected(found: Loose) -> SelectedText {
    SelectedText {
        mention_id: found.mention,
        document_id: found.document,
        text: Some(found.text),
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

/// 一次处理之前牵得到的人工决定；处理完再比一次，只说这一次少了的。
/// 重新解析、补做识别、重抽、后台推进都用它，不按入口各写一套。
pub(super) struct Before(Standing);

impl Before {
    pub(super) fn read(session: &ProjectSession) -> Result<Self, DbError> {
        let standing = session.db.read(|view| Standing::read(view, &|| false))?;
        Ok(Self(standing.ok_or_else(|| SqlError::row_shape(0))?))
    }

    /// `stop` 为真就不读完，返回空。
    pub(super) fn read_unless(
        session: &ProjectSession,
        stop: &dyn Fn() -> bool,
    ) -> Result<Option<Self>, DbError> {
        let standing = session.db.read(|view| Standing::read(view, stop))?;
        Ok(standing.map(Self))
    }

    /// 这次失效了哪几个、各处怎么接回。
    pub(super) fn loss(
        self,
        runtime: &Runtime,
        session: &ProjectSession,
    ) -> Result<Option<RegisteredLoss>, DbError> {
        session.db.read(|view| {
            let resolve::Losses {
                entities: lost,
                selections,
                kept,
            } = self.0.losses(view)?;
            // 资料是用户自己删的，不算这次弄没的。
            let mut impacts = Vec::new();
            for impact in lost {
                let mut left = false;
                for document in &impact.documents {
                    left |= crate::modules::ingest::search_document(view, document)?;
                }
                if left {
                    impacts.push(impact);
                }
            }
            if impacts.is_empty() && selections.is_empty() && kept == 0 {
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
                    let mut next: Vec<_> = impact
                        .registrations
                        .iter()
                        .filter_map(|id| recoveries.get(id))
                        .map(next_step)
                        .collect();
                    // 里面没有登记过的：再认出来自己回来，决定也在。
                    if next.is_empty() {
                        next.push(next_step(&Recovery::Automatic));
                    }
                    shown(impact, OcrReady::Ready, next)
                })
                .collect();
            Ok(Some(RegisteredLoss {
                total: total as u64,
                omitted: (total - entities.len()) as u64,
                kept,
                entities,
                selections: selections.into_iter().map(selected).collect(),
                project: Some(session.id.clone()),
                held: None,
            }))
        })
    }
}

pub(super) fn decision_sql(error: resolve::EntityDecisionError) -> SqlError {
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
    let hide_text = |selections: &mut Vec<SelectedText>| {
        for selection in selections {
            selection.text = None;
        }
    };
    hide(&mut loss.entities);
    hide_text(&mut loss.selections);
    if let Some(held) = &mut loss.held {
        held.confirmation = None;
        for item in &mut held.items {
            item.name = None;
            item.confirmation = None;
            hide(&mut item.entities);
            hide_text(&mut item.selections);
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
            first.kept += next.kept;
            first.omitted += next.omitted;
            first.entities.extend(next.entities);
            first.omitted += first.entities.len().saturating_sub(MAX_ENTITIES) as u64;
            first.entities.truncate(MAX_ENTITIES);
            first.selections.extend(next.selections);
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

/// 影响怎么说：现在的名单不判断谁一定没了。
const MAY: &str = "重新解析后，有的会自动认回来，有的要重新登记；做完会写明谁没了、怎么找回";

/// 整条没做：单份重新解析没有得到确认。文字只有个数，名字在结果数据里。
pub(super) fn refused(held: &RegisteredHold) -> ErrorInfo {
    ErrorInfo {
        code: ErrorCode::Usage,
        message: format!(
            "没有重新解析：这份资料上有 {} 个人工处理过的实体，{MAY}。要你确认才做，什么都没有改动",
            held.entities
        ),
        hint: None,
        advice: None,
    }
}

/// 导入照做了，只有这些没改读法。
pub(super) fn unread(held: &RegisteredHold) -> String {
    format!(
        "{} 份没改读法，因为上面有 {} 个人工处理过的实体，要你逐份确认才改；其余的已照做",
        held.documents, held.entities
    )
}

/// 批量的做了一部分：没有影响的照做，其余留着。
pub(super) fn partial(held: &RegisteredHold) -> ErrorInfo {
    let ask = match held.reason {
        HoldReason::OcrUnavailable => {
            "没有可用的文字识别模型，做了也认不出字、登记白白失效，所以没有做，确认也不做；先装好模型"
        }
        _ => "重新解析后可能要重新登记，要你确认才做",
    };
    ErrorInfo {
        code: ErrorCode::Partial,
        message: format!(
            "有 {} 份资料留着没有重新解析：上面有 {} 个人工处理过的实体，{ask}；其余的已照做",
            held.documents, held.entities
        ),
        hint: None,
        advice: None,
    }
}
