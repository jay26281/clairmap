//! 没答好的块：为什么没答好、该不该再试、连着几块都这样就停下整个队列，以及给人看的说明。

use std::collections::HashSet;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use clairmap_contracts::llm_cmd::{LlmGapReason, LlmJobGaps, LlmKind, LlmStopped, LlmTask};
use serde::{Deserialize, Serialize};

use super::lifecycle::Input;
use super::store::global::ConfigRow;
use super::store::project::{self as store, JobRow};
use crate::infra::db::{Query, SqlError, Tx, meta_get, meta_scan, meta_set, now_unix_ms};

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
    /// 服务不收这一块（400、422）。
    Rejected,
    /// 这一块太长（413）。
    TooLong,
    /// 响应读不懂或太大。
    BadResponse,
    /// 401、403：密钥或权限不对。
    Auth,
    /// 404：模型名或地址不对。
    NotFound,
    /// 其他 4xx、重定向、证书不对。和前两种一样，换一块也不会好。
    Refused,
    /// 答得不合规，换的更高档模型又用不了。
    Higher,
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
            Self::TooLong => "too_long",
            Self::Auth => "auth",
            Self::NotFound => "not_found",
            Self::Refused => "refused",
            Self::Higher => "higher_unavailable",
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
            Self::TooLong => "这一块太长，服务不收",
            Self::Auth => "密钥或权限不对",
            Self::NotFound => "模型名或地址不对",
            Self::Refused => "服务拒绝请求",
            Self::Higher => "答得不合规，换的更高档模型又用不了",
        }
    }

    /// 用户该做什么。
    fn advice(self) -> &'static str {
        match self {
            Self::Invalid => "换更强的模型",
            Self::Timeout | Self::Unreachable => "确认模型服务在运行，再重试",
            Self::Busy | Self::Server => "稍后重试",
            Self::Rejected => "检查模型名与参数",
            Self::TooLong => "换上下文更长的模型",
            Self::BadResponse => "检查地址与协议",
            Self::Auth => "检查 API Key 和权限",
            Self::NotFound => "检查模型名和地址",
            Self::Refused => "检查地址和证书",
            Self::Higher => "确认更高档的模型能用",
        }
    }

    /// 换一块也不会好，立刻停。
    fn refused(self) -> bool {
        matches!(self, Self::Auth | Self::NotFound | Self::Refused)
    }

    /// 服务本身用不了，不是这一块的问题。
    pub(super) fn outage(self) -> bool {
        matches!(
            self,
            Self::Timeout | Self::Unreachable | Self::Busy | Self::Server
        )
    }

    fn stopped_text(self) -> &'static str {
        match self {
            Self::Timeout => "模型一直没回话，可能太慢或停了",
            Self::Busy => "模型服务太忙，请求太多，请稍后再跑",
            Self::Server => "模型服务一直报错",
            Self::Rejected => "模型服务一块也不收，多半是模型名或参数不对",
            Self::Auth => "模型服务不认密钥或没有权限，请检查 API Key",
            Self::NotFound => "模型服务上找不到这个模型或地址，请检查模型名和地址",
            Self::Refused => "模型服务拒绝了请求，请检查地址和证书",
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
/// 后台自动处理停下之后，隔多久再测一次连不连得通。
const AUTOMATIC_PAUSE: Duration = Duration::from_secs(300);

#[derive(Default)]
struct Streak {
    faults: Vec<Fault>,
    stopped: Option<(Fault, LlmTask, String)>,
    /// 服务正常回应过。
    answered: bool,
    /// 同时在问的路数。几路一起断开只是同一次故障，不能就算连着几块。
    lanes: usize,
    /// 后台处理在本进程里停下（或测过不通）的时刻。
    paused: Option<Instant>,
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

    pub(super) fn set_lanes(&self, lanes: usize) {
        self.streak().lanes = lanes;
    }

    /// 问完一块。服务有正常回应就重新数，答得不合规也算回应。返回要不要停下。
    pub(super) fn note(&self, task: LlmTask, document: &str, fault: Option<Fault>) -> bool {
        let mut streak = self.streak();
        let unreadable = |fault| matches!(fault, Fault::Rejected | Fault::BadResponse);
        let Some(fault) = fault.filter(|fault| {
            fault.outage()
                || fault.refused()
                // 答好过别的块，就只是这一块的问题；一块都没答好过，多半是模型名或参数不对。
                || unreadable(*fault) && !streak.answered
        }) else {
            // 说这一块太长、不收这一块，不能证明模型名与参数是对的。
            streak.answered |=
                !fault.is_some_and(|fault| unreadable(fault) || fault == Fault::TooLong);
            streak.faults.clear();
            return false;
        };
        streak.faults.push(fault);
        let count = streak.faults.len();
        let all = |kind| streak.faults.iter().all(|fault| *fault == kind);
        let spare = streak.lanes.saturating_sub(1);
        if !fault.refused()
            && count < STOP_AFTER + spare
            && !(count >= STOP_AFTER_TIMEOUTS + spare && all(Fault::Timeout))
        {
            return false;
        }
        let shown = if fault.refused() || all(fault) && fault != Fault::BadResponse {
            fault
        } else if streak.faults.iter().all(|fault| unreadable(*fault)) {
            Fault::Rejected
        } else {
            Fault::Unreachable
        };
        if streak.stopped.is_none() {
            streak.stopped = Some((shown, task, document.to_owned()));
        }
        true
    }

    pub(super) fn stopped(&self) -> bool {
        self.streak().stopped.is_some()
    }

    /// 后台处理停下了，从现在起歇一阵。
    pub(super) fn pause(&self) {
        self.streak().paused = Some(Instant::now());
    }

    /// 本进程停下后还没歇够。
    pub(super) fn paused(&self) -> bool {
        (self.streak().paused).is_some_and(|at| at.elapsed() < AUTOMATIC_PAUSE)
    }

    /// 测过又通了，从头数。
    pub(super) fn reset(&self) {
        *self.streak() = Streak::default();
    }

    pub(super) fn report(&self, remaining: u32) -> Option<LlmStopped> {
        let streak = self.streak();
        let (fault, task, document) = streak.stopped.as_ref()?;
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
    /// 没判成的各组里，答得不合规的各试过几轮。
    pub(super) rounds: &'a [u32],
}

/// 用户该做什么，相同的只写一次。
fn advise(counts: &[(Fault, usize)]) -> String {
    let mut advice: Vec<_> = counts.iter().map(|(kind, _)| kind.advice()).collect();
    advice.dedup();
    advice.join("；")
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
        let mut counts: Vec<_> = kinds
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
        let reasons = counts
            .iter()
            .map(|(kind, count)| LlmGapReason {
                reason: kind.code().into(),
                count: number(*count),
            })
            .collect();
        let tries = self.rounds.iter().copied().max().unwrap_or_default();
        // 有超时、没问到的，再跑还有用，不劝人放弃。
        let exhausted = self.hits.is_some()
            && unasked == 0
            && self.rounds.len() == self.faults.len()
            && self.rounds.iter().all(|rounds| *rounds >= TRIED_ENOUGH);
        let next = match self.hits {
            None => format!("{}。", advise(&counts)),
            _ if exhausted => format!(
                "答得不合规的已试过 {tries} 轮，再跑多半还是这样：换更强的模型，或就这样用。"
            ),
            _ => {
                // 只是答得不合规的，再跑一轮就行；别的先照着改。
                counts.retain(|(kind, _)| *kind != Fault::Invalid);
                let first = advise(&counts);
                let gap = if first.is_empty() { "" } else { "；" };
                format!("{first}{gap}再跑一次只补没判成的。")
            }
        };
        LlmJobGaps {
            answered: number(self.answered),
            unanswered: number(self.faults.len()),
            unasked: number(unasked),
            reasons,
            judged: self.hits.map(|(judged, _)| number(judged)),
            unjudged: self.hits.map(|(_, missed)| number(missed)),
            tries: (tries > 0).then_some(tries),
            exhausted,
            message: format!("{lead}。原因：{why}。{next}"),
        }
    }
}

const PREFIX: &str = "llm_job_gaps_v1:";

fn key(job: &str) -> String {
    format!("{PREFIX}{job}")
}

/// 存下来的一份。多记当时有哪些模型可用：换了模型，“再跑多半还是这样”就不作数了。
#[derive(Serialize, Deserialize)]
struct Stored {
    #[serde(flatten)]
    gaps: LlmJobGaps,
    #[serde(default)]
    models: String,
}

/// 能处理项目数据的模型配置。增删、重测、换档都会变。
fn models(configs: &[ConfigRow]) -> String {
    let mut usable: Vec<_> = configs
        .iter()
        .filter(|config| config.kind != LlmKind::Online)
        .map(|config| {
            format!(
                "{}:{:?}:{:?}:{:?}",
                config.config_id, config.tier, config.resource_level, config.tested_hlc
            )
        })
        .collect();
    usable.sort_unstable();
    usable.join(";")
}

/// 只有计数、说明与模型配置的编号，不含资料内容。`None` 清掉上一轮留下的。
pub(super) fn save(
    tx: &mut Tx<'_>,
    job: &str,
    gaps: Option<(&LlmJobGaps, &[ConfigRow])>,
) -> Result<(), SqlError> {
    let key = key(job);
    let text = match gaps {
        Some((gaps, configs)) => serde_json::to_string(&Stored {
            gaps: gaps.clone(),
            models: models(configs),
        })
        .map_err(|_| SqlError::row_shape(0))?,
        None if meta_get(&tx.query_view(), &key)?.is_none() => return Ok(()),
        None => String::new(),
    };
    meta_set(tx, &key, &text)?;
    Ok(())
}

const STOPPED: &str = "llm_stopped_until_ms";

/// 后台自动处理因为模型服务用不了而停下。记在项目库里，别的进程看状态时也知道。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Halt {
    /// 没有停下。
    No,
    /// 停下了，还在歇。
    Resting,
    /// 歇够了；先测通了才往下做。
    Due,
}

pub(super) fn halt(view: &Query<'_>) -> Result<Halt, SqlError> {
    let until = meta_get(view, STOPPED)?
        .and_then(|text| text.parse::<u64>().ok())
        .filter(|until| *until != 0);
    let now = now_unix_ms();
    // 时钟往回拨过的，不让它一直歇下去。
    let longest = now.saturating_add(AUTOMATIC_PAUSE.as_millis() as u64);
    Ok(match until {
        None => Halt::No,
        Some(until) if until > now && until <= longest => Halt::Resting,
        Some(_) => Halt::Due,
    })
}

/// 记下停了（从现在起歇一阵），或者（`false`）又能用了。
pub(super) fn set_stopped(tx: &mut Tx<'_>, stopped: bool) -> Result<(), SqlError> {
    if !stopped && halt(&tx.query_view())? == Halt::No {
        return Ok(());
    }
    let until = if stopped {
        now_unix_ms().saturating_add(AUTOMATIC_PAUSE.as_millis() as u64)
    } else {
        0
    };
    meta_set(tx, STOPPED, &until.to_string())?;
    Ok(())
}

/// 读不懂的（更新的程序写的）当作没有。
pub(super) fn of(view: &Query<'_>, job: &JobRow) -> Result<Option<LlmJobGaps>, SqlError> {
    if job.state != store::FAILED && job.state != store::PARTIAL {
        return Ok(None);
    }
    Ok(meta_get(view, &key(&job.job_id))?.and_then(|text| serde_json::from_str(&text).ok()))
}

/// 命中判断试过多轮仍答不出、再跑也没用的资料：最近一次判断就是这样结束的，之后资料没有重新解析，模型也没有变。
pub(super) fn unanswered(
    view: &Query<'_>,
    configs: &[ConfigRow],
) -> Result<HashSet<String>, SqlError> {
    let current = models(configs);
    let jobs = meta_scan(view, PREFIX, |text| {
        let stored: Option<Stored> = serde_json::from_str(text).ok();
        Ok(stored
            .filter(|stored| stored.gaps.exhausted && stored.models == current)
            .map(drop))
    })?;
    let mut documents = HashSet::new();
    for (key, ()) in jobs {
        let id = key.strip_prefix(PREFIX).unwrap_or_default();
        let Some(job) = store::job(view, id)? else {
            continue;
        };
        // 指定配置跑的不算：不指定时会用别的模型。
        if job.pinned_config.is_none()
            && store::latest_job_for(view, &job.document_id, job.task, None, false)?
                .is_some_and(|latest| latest.job_id == job.job_id)
            && Input::of_job(view, id)? == Input::current(view, &job.document_id)?
        {
            documents.insert(job.document_id);
        }
    }
    Ok(documents)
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
        assert!(refused.note(TASK, "a", Some(Fault::Auth)));
        assert!(refused.report(0).unwrap().message.contains("API Key"));
    }

    // REQ: LLM-009
    #[test]
    fn llm_009_lanes_that_fail_together_do_not_stop_the_queue_by_themselves() {
        let outage = Outage::default();
        outage.set_lanes(4);
        for _ in 0..5 {
            assert!(!outage.note(TASK, "a", Some(Fault::Unreachable)));
        }
        assert!(outage.note(TASK, "a", Some(Fault::Unreachable)));
    }

    // REQ: LLM-009
    #[test]
    fn llm_009_rejections_stop_only_when_nothing_was_ever_answered() {
        let wrong = Outage::default();
        assert!(!wrong.note(TASK, "a", Some(Fault::Rejected)));
        assert!(!wrong.note(TASK, "a", Some(Fault::BadResponse)));
        assert!(wrong.note(TASK, "a", Some(Fault::Rejected)));
        assert!(
            wrong
                .report(0)
                .unwrap()
                .message
                .contains("模型名或参数不对")
        );
        let long = Outage::default();
        assert!(!long.note(TASK, "a", None));
        for _ in 0..5 {
            assert!(!long.note(TASK, "a", Some(Fault::Rejected)));
        }
        // 太长的几块说明不了什么，不停。
        let tall = Outage::default();
        for _ in 0..5 {
            assert!(!tall.note(TASK, "a", Some(Fault::TooLong)));
        }
    }

    // REQ: LLM-006、LLM-009
    #[test]
    fn llm_009_judgements_also_say_what_to_fix() {
        let message = |faults: &[Fault]| {
            let tally = Tally {
                task: LlmTask::HitJudge,
                total: 3,
                answered: 1,
                faults,
                hits: Some((1, 2)),
                rounds: &[],
            };
            let gaps = tally.gaps();
            assert_eq!(gaps.reasons.len(), 1);
            gaps.message
        };
        assert!(message(&[Fault::Auth]).ends_with("检查 API Key 和权限；再跑一次只补没判成的。"));
        assert!(message(&[Fault::NotFound]).contains("检查模型名和地址；再跑"));
        let invalid = message(&[Fault::Invalid]);
        assert!(invalid.ends_with("。再跑一次只补没判成的。"), "{invalid}");
    }
}
