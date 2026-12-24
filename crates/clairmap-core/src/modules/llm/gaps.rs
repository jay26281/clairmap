//! 没答好的块：为什么没答好、该不该再试、连着几块都这样就停下整个队列，以及给人看的说明。

use std::sync::Mutex;
use std::time::{Duration, Instant};

use clairmap_contracts::llm_cmd::{LlmGapReason, LlmJobGaps, LlmStopped, LlmTask};

use super::store::project::{self as store, JobRow};
use crate::infra::db::{Query, SqlError, Tx, meta_get, meta_set};

/// 一块没答好的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Fault {
    /// 答得不合规（不是 JSON、不合 Schema、被截断）。
    Invalid,
    Timeout,
    /// 连不上、连接断开、没答完就结束，或网关说后面的服务不在（502–504）。
    Unreachable,
    /// 408、429。
    Busy,
    Server,
    /// 服务不收这一块（400、413、422）。
    Rejected,
    /// 响应读不懂或太大。
    BadResponse,
    /// 其他 4xx、重定向、证书不对：换一块也一样。
    Refused,
}

impl Fault {
    fn code(self) -> &'static str {
        match self {
            Self::Invalid => "invalid_output",
            Self::Timeout => "timeout",
            Self::Unreachable => "unreachable",
            Self::Busy => "busy",
            Self::Server => "server_error",
            Self::Rejected => "rejected",
            Self::BadResponse => "bad_response",
            Self::Refused => "refused",
        }
    }

    fn text(self) -> &'static str {
        match self {
            Self::Invalid => "答得不合规",
            Self::Timeout => "超时",
            Self::Unreachable => "连不上或断开",
            Self::Busy => "服务太忙",
            Self::Server => "服务报错",
            Self::Rejected => "服务不收这一块",
            Self::BadResponse => "响应读不懂或太大",
            Self::Refused => "服务拒绝，多半是密钥、地址或模型名不对",
        }
    }

    /// 服务本身用不了，不是这一块的问题。
    fn outage(self) -> bool {
        matches!(
            self,
            Self::Timeout | Self::Unreachable | Self::Busy | Self::Server
        )
    }

    fn stopped_text(self) -> &'static str {
        match self {
            Self::Timeout => "模型一直没回话，可能太慢或停了",
            Self::Busy => "模型服务太忙，请求太多",
            Self::Server => "模型服务一直报错",
            Self::Refused => "模型服务拒绝了请求，多半是密钥、地址或模型名不对",
            _ => "模型服务连不上",
        }
    }
}

/// 一次调用失败之后怎么办。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Recovery {
    /// 过一会儿再问同一块。带时长的是服务要求等的，已设上限。
    Retry(Fault, Option<Duration>),
    /// 再问也一样，只算这一块没答好，接着问后面的。
    Skip(Fault),
    /// 每一块都会这样，停下整个队列。
    Stop(Fault),
    /// 取消、闸门拒绝等，由调用方按类别结束任务。
    Fatal,
}

/// 连着几块（每块都已试满次数）服务用不了，就不再往下问。
const STOP_AFTER: usize = 3;
/// 每次超时都要空等，两块就停。
const STOP_AFTER_TIMEOUTS: usize = 2;
/// 后台自动处理停下之后，隔多久再试一项。
const AUTOMATIC_PAUSE: Duration = Duration::from_secs(300);

#[derive(Default)]
struct Streak {
    faults: Vec<Fault>,
    stopped: Option<(Fault, LlmTask, String, Instant)>,
}

/// 模型服务是不是用不了了。跨任务累计；并行的几路共用一份。
#[derive(Default)]
pub(super) struct Outage(Mutex<Streak>);

impl Outage {
    fn streak(&self) -> std::sync::MutexGuard<'_, Streak> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// 问完一块。服务有正常回应就重新数，答得不合规也算回应。返回要不要停下。
    pub(super) fn note(&self, task: LlmTask, document: &str, fault: Option<Fault>) -> bool {
        let mut streak = self.streak();
        let Some(fault) = fault.filter(|fault| fault.outage() || *fault == Fault::Refused) else {
            streak.faults.clear();
            return false;
        };
        streak.faults.push(fault);
        let count = streak.faults.len();
        let all = |kind| streak.faults.iter().all(|fault| *fault == kind);
        if fault != Fault::Refused
            && count < STOP_AFTER
            && !(count >= STOP_AFTER_TIMEOUTS && all(Fault::Timeout))
        {
            return false;
        }
        let shown = if fault == Fault::Refused || all(fault) {
            fault
        } else {
            Fault::Unreachable
        };
        if streak.stopped.is_none() {
            streak.stopped = Some((shown, task, document.to_owned(), Instant::now()));
        }
        true
    }

    pub(super) fn stopped(&self) -> bool {
        self.streak().stopped.is_some()
    }

    /// 后台自动处理用：停下还没满一段时间的，这次不做。满了就放一项过去试。
    pub(super) fn resting(&self) -> bool {
        let mut streak = self.streak();
        match &streak.stopped {
            Some((.., at)) if at.elapsed() < AUTOMATIC_PAUSE => true,
            _ => {
                streak.stopped = None;
                false
            }
        }
    }

    pub(super) fn report(&self, remaining: u32) -> Option<LlmStopped> {
        let streak = self.streak();
        let (fault, task, document, _) = streak.stopped.as_ref()?;
        let rest = if remaining > 0 {
            format!("还有 {remaining} 份在排队")
        } else {
            "没有别的在排队".into()
        };
        Some(LlmStopped {
            reason: fault.code().into(),
            task: *task,
            document_id: document.clone(),
            message: format!("{}，已停下。{rest}。", fault.stopped_text()),
        })
    }
}

/// 一项任务问到最后的结果，写成给人看的一份。
pub(super) struct Tally<'a> {
    pub(super) task: LlmTask,
    pub(super) total: usize,
    pub(super) answered: usize,
    pub(super) faults: &'a [Fault],
    /// 命中判断：判了几处、没判成几处。
    pub(super) hits: Option<(usize, usize)>,
    pub(super) tries: u32,
}

/// 同一处答得不合规试过这么多轮，就不再劝人重跑。
const TRIED_ENOUGH: u32 = 2;

impl Tally<'_> {
    pub(super) fn gaps(&self) -> LlmJobGaps {
        let number = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        let unasked = self.total.saturating_sub(self.answered + self.faults.len());
        let mut kinds = self.faults.to_vec();
        kinds.sort_unstable();
        kinds.dedup();
        let counts: Vec<_> = kinds
            .into_iter()
            .map(|kind| (kind, self.faults.iter().filter(|f| **f == kind).count()))
            .collect();
        let unit = match self.task {
            LlmTask::HitJudge => "组",
            LlmTask::HeaderMap => "张表",
            _ => "块",
        };
        let mut why = counts
            .iter()
            .map(|(kind, count)| format!("{} {count} {unit}", kind.text()))
            .collect::<Vec<_>>()
            .join("，");
        if unasked > 0 {
            why.push_str(&format!("；中途停下，还有 {unasked} {unit}没问"));
        }
        let lead = match self.hits {
            Some((0, missed)) => format!("{missed} 处都没判成，保持原样"),
            Some((judged, missed)) => format!("判了 {judged} 处，{missed} 处没判成，保持原样"),
            None if self.answered == 0 => "一块都没答好，这次没有结果".into(),
            None => format!(
                "答好 {} {unit}，因为有 {} {unit}没答好，这次都没生效",
                self.answered,
                self.faults.len()
            ),
        };
        let next = match (self.hits, self.tries) {
            (None, _) => String::new(),
            (_, tries) if tries >= TRIED_ENOUGH => format!(
                "答得不合规的已试过 {tries} 轮，再跑多半还是这样：换更强的模型，或就这样用。"
            ),
            _ => "再跑一次只补没判成的。".into(),
        };
        LlmJobGaps {
            answered: number(self.answered),
            unanswered: number(self.faults.len()),
            unasked: number(unasked),
            reasons: counts
                .iter()
                .map(|(kind, count)| LlmGapReason {
                    reason: kind.code().into(),
                    count: number(*count),
                })
                .collect(),
            judged: self.hits.map(|(judged, _)| number(judged)),
            unjudged: self.hits.map(|(_, missed)| number(missed)),
            tries: (self.tries > 0).then_some(self.tries),
            message: format!("{lead}。原因：{why}。{next}"),
        }
    }
}

fn key(job: &str) -> String {
    format!("llm_job_gaps_v1:{job}")
}

/// 只有计数与说明，不含资料内容。`None` 清掉上一轮留下的。
pub(super) fn save(tx: &mut Tx<'_>, job: &str, gaps: Option<&LlmJobGaps>) -> Result<(), SqlError> {
    let key = key(job);
    let text = match gaps {
        Some(gaps) => serde_json::to_string(gaps).map_err(|_| SqlError::row_shape(0))?,
        None if meta_get(&tx.query_view(), &key)?.is_none() => return Ok(()),
        None => String::new(),
    };
    meta_set(tx, &key, &text)?;
    Ok(())
}

/// 读不懂的（更新的程序写的）当作没有。
pub(super) fn of(view: &Query<'_>, job: &JobRow) -> Result<Option<LlmJobGaps>, SqlError> {
    if job.state != store::FAILED && job.state != store::PARTIAL {
        return Ok(None);
    }
    Ok(meta_get(view, &key(&job.job_id))?.and_then(|text| serde_json::from_str(&text).ok()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TASK: LlmTask = LlmTask::BlockExtract;

    // REQ: LLM-009
    #[test]
    fn llm_009_outage_counts_across_jobs_and_any_answer_resets_it() {
        let outage = Outage::default();
        let (a, b) = ("a", "b");
        assert!(!outage.note(TASK, a, Some(Fault::Unreachable)));
        assert!(!outage.note(TASK, a, Some(Fault::Server)));
        // 答得不合规也说明服务在。
        assert!(!outage.note(TASK, a, Some(Fault::Invalid)));
        assert!(!outage.note(TASK, a, Some(Fault::Unreachable)));
        assert!(!outage.note(TASK, b, Some(Fault::Timeout)));
        assert!(!outage.stopped() && outage.report(1).is_none());
        assert!(outage.note(TASK, b, Some(Fault::Timeout)));
        let report = outage.report(12).unwrap();
        assert_eq!(
            (report.document_id.as_str(), report.reason.as_str()),
            ("b", "unreachable")
        );
        assert_eq!(report.message, "模型服务连不上，已停下。还有 12 份在排队。");
    }

    // REQ: LLM-009
    #[test]
    fn llm_009_two_timeouts_or_one_refusal_are_enough() {
        let slow = Outage::default();
        assert!(!slow.note(TASK, "a", Some(Fault::Timeout)));
        assert!(slow.note(TASK, "a", Some(Fault::Timeout)));
        let text = slow.report(0).unwrap().message;
        assert!(text.contains("可能太慢或停了") && !text.contains("连不上"));
        let refused = Outage::default();
        assert!(refused.note(TASK, "a", Some(Fault::Refused)));
        assert!(
            refused
                .report(0)
                .unwrap()
                .message
                .contains("密钥、地址或模型名")
        );
        assert!(refused.resting());
    }
}
