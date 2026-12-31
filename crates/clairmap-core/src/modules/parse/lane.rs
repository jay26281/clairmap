//! 运行序列与 broker 之间的一层（[`Lane`]）：消费循环（`run.rs`）只面向它。
//!
//! - 真实现 [`DispatcherLane`]：把认领的任务变成 [`Dispatch`]（查输入、打开对象、算限额与墙钟时限），交给 [`Dispatcher`]；成功提交时
//!   发布暂存的子文件。
//! - 测试用脚本化的假实现（`tests.rs`），因为 [`Dispatch`] 与暂存的子文件要借用真的对象存储，按范围读取与暂存由轨道 B 实现。
//!
//! 限额按规范第 6.2 节的固定值与第 10 节的子文件预算算出；墙钟时限为 `sandbox.timeout_secs` 加输入每 MiB 1 秒，总上限 4 小时。
//!
//! 切片 5（子文件发布轨道）在这里接上的部分：构造派发时取口令本的候选并记下快照的条目 ID；提交成功的结果（`ok` 与
//! `password_required`）时在同一写事务里把暂存的子文件交给 `modules::ingest::record_children`（发布对象、建文档、入队、写成员出处），
//! 并给 `done.password_index` 指向的那条口令记一次成功；本次运行的 `expand` 批次由 [`DispatcherLane`] 持有，在消费循环收尾的
//! 写事务里记 `done`（[`Lane::settle_run`]）。
//!
//! 耗时估算（ADR-0036 D62 第 3 点，[`super::estimate`]）要的两样也经这里：按文档 ID 查输入长度与种类（[`Lane::doc_meta`]，生产实现
//! 走导入模块的公开函数 `ingest::parse_input`，不读 `ing_` 表），提交子文件时交回新建文档的输入长度与种类（[`Published`]）。

use std::collections::HashMap;
use std::sync::mpsc;
use std::task::Poll;
use std::time::{Duration, Instant};

use base64::prelude::{BASE64_STANDARD, Engine as _};

use clairmap_contracts::worker::{
    MAX_FRAME_BYTES, MAX_READ_BYTES, MagicFamily, NetBasis, Reason, TaskLimits, WorkerKind,
};

use crate::infra::crypto::object::ObjectId;
use crate::infra::db::Db;
use crate::infra::db::Query;
use crate::infra::db::SqlError;
use crate::infra::db::Tx;
use crate::infra::ids::HmacIds;
use crate::infra::jobs::{
    self, Claimed, MAX_DEPTH, MAX_TASK_CHILDREN, MAX_TREE_CHILDREN, TreeBudget,
};
use crate::infra::sandbox::{
    AttemptOutcome, Completion, Dispatch, Dispatcher, OcrCacheEntry, OcrStore, Prepared, RunAbort,
    RunContext, StagedChild, StagedIr, StagedResult, vault_reason,
};
use crate::infra::vault::Vault;
use crate::modules::ingest::{self, ChildInput, ChildSpec, ExpandBatch, IngestError};

use super::estimate::DocMeta;
use super::kinds::{declared_mismatch, kind_for_extension};

const MIB: u64 = 1024 * 1024;

/// wxapkg 的声明扩展名（`format_hint`）：这些任务的候选口令前面放出处路径里的小程序 AppID（ADR-0036 D70 第 6 点）。
const WXAPKG_HINT: &str = "wxapkg";

/// IR 块数上限（规范第 6.2 节，暂定，切片 4）。
const MAX_BLOCKS: u32 = 5_000_000;
/// IR 单块文本上限：1 MiB。
const MAX_BLOCK_TEXT: u32 = 1024 * 1024;
/// IR 嵌套深度上限。
const MAX_IR_DEPTH: u32 = 64;
/// IR 非正文字符串上限：4 KiB。
const MAX_STRING: u32 = 4 * 1024;
/// IR 外部引用数上限（暂定，切片 4）。
const MAX_EXTERNAL_REFS: u32 = 100_000;
/// 取数配额：输入长度的倍数，且至少 64 MiB。
const READ_QUOTA_FACTOR: u64 = 16;
const READ_QUOTA_MIN: u64 = 64 * MIB;
/// 墙钟时限的总上限：4 小时（与 `infra::sandbox::WALL_CLOCK_CAP` 是同一个值）。
use crate::infra::sandbox::WALL_CLOCK_CAP;

/// 一个任务的输入（按文档 ID 从导入模块的记录查出，见 `inputs::SessionInputs`）。只含 ID、长度、哈希与种类，不含名称与路径。
#[derive(Clone)]
pub(crate) struct InputSpec {
    /// 输入对象的 ID。
    pub(crate) object_id: ObjectId,
    /// 输入明文的字节数（库里的记录）。
    pub(crate) plain_len: u64,
    /// 输入明文的 SHA-256（库里的记录）。
    pub(crate) sha256: [u8; 32],
    /// 声明的扩展名：规范化后的小写 ASCII 字母与数字，至多 16 个字符；没有为 `None`（规范第 7.5 节：取最早一条出处的扩展名；
    /// 随手记固定给 `md`，D52 第 9 点）。
    pub(crate) format_hint: Option<String>,
    /// 文件名里真实的扩展名，填 IR 的声明扩展名（D201）；没有用户指定时与 `format_hint` 相同。
    pub(crate) declared_extension: Option<String>,
    /// 用户指定按表格读（D201）：派发时的快照，成功提交时记进结果行。
    pub(crate) read_as_table: bool,
    /// 按扩展名查种类声明选定的 worker 种类（查不到用登记的缺省种类 `text`，D51 第 3 点）。
    pub(crate) worker_kind: WorkerKind,
    /// 该种类是不是容器类（可以回传子文件）；非容器类的 `max_children` 为 0。
    pub(crate) container: bool,
}

/// 消费运行要的两样查询。真实现是 `inputs::SessionInputs`（经 `modules::ingest::parse_input` 取数、按 `kinds` 分派）；
/// 测试用脚本化的假实现（`tests.rs`）。
pub(crate) trait Inputs {
    fn changed_sources_ready(&self, ocr: bool, model: bool, _note: bool) -> bool {
        !ocr && !model
    }

    /// 文档 `subject_id` 的输入。文档或对象记录不存在为 `Ok(None)`（任务以 `integrity` 失败）；查询本身失败给出原因
    /// （通常是 `internal`，可重试）。
    fn input(&self, subject_id: &str) -> Result<Option<InputSpec>, Reason>;

    /// 同 [`Inputs::input`]，但在调用方已经打开的读快照 `view` 里查。调用方正在 `Db::read` 的闭包里时必须用这一个：
    /// 读连接的锁不可重入，在闭包里再走 [`Inputs::input`]（它自己开读快照）会在同一线程上自锁，整个运行卡死。
    fn input_in(&self, view: &Query<'_>, subject_id: &str) -> Result<Option<InputSpec>, Reason>;

    /// 改派：魔数族对应的已登记种类（以及它是不是容器类）；没有为 `None`（任务记 `unsupported`，第 7.5 节）。
    /// 本切片对全部二进制族返回 `None`（D51 第 4 点：它们还没有登记种类）。
    fn kind_for(&self, family: MagicFamily) -> Option<(WorkerKind, bool)>;
}

/// 一个任务结束（[`Lane::next`]），即 `Completion` 去掉对对象存储的借用之后的形状。
pub(crate) struct LaneDone<S> {
    /// 任务 ID。
    pub(crate) task_id: String,
    /// 本次尝试的结果。
    pub(crate) outcome: AttemptOutcome,
    /// 暂存的结果（只在成功时不为空）。
    pub(crate) staged: S,
    /// 改派时 worker 报告的魔数族；`unsupported` 时是容器内细分后认出的族。
    pub(crate) redirect_to: Option<MagicFamily>,
    /// 这个 worker 的 N 的依据。
    pub(crate) net_basis: Option<NetBasis>,
    /// `done.password_index`（已核对不越界）。
    pub(crate) password_index: Option<u32>,
}

/// 一个容器任务提交的子文件（[`Lane::commit`] 与 [`Lane::commit_blocked`] 的返回）。
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Published {
    /// 发布的子文件数（新文档与已有文档各算一个；结果数据的 `children_published` 按它累计）。
    pub(crate) count: u64,
    /// 其中新建了文档并入队了解析任务的：文档 ID 与它的输入（长度、按成员名查到的种类）。耗时估算按它们增加剩余时间。
    pub(crate) enqueued: Vec<(String, DocMeta)>,
}

/// 消费循环面对的边界。调用约定同 [`Dispatcher`]：`prepare` 一次 → 反复 `build` / `submit` / `next` / `publish` / `settle_run` →
/// `shutdown` 一次。
pub(crate) trait Lane {
    /// 一个派发。
    type Job;
    /// 暂存的结果。
    type Staged;

    fn changed_sources_ready(&self, ocr: bool, model: bool, _note: bool) -> bool {
        !ocr && !model
    }

    /// 运行开始（[`Dispatcher::prepare`]）。
    fn prepare(&mut self) -> Result<Prepared, RunAbort>;
    /// 长操作登记成功（本运行已独占这个项目的解析）之后、取第一个任务之前调用一次：清理上一次运行崩溃遗留的东西。
    /// 尽力而为，失败不影响运行。缺省什么也不做。
    fn begin(&mut self) {}
    /// 为认领的任务构造派发；失败给出这次尝试的原因（不派发）。
    fn build(&mut self, task: &Claimed) -> Result<Self::Job, Reason>;
    /// 改派：为同一任务构造派往 `family` 对应种类的派发。没有已登记的种类为 `None`。
    fn rebuild(&mut self, task: &Claimed, family: MagicFamily)
    -> Option<Result<Self::Job, Reason>>;
    /// 提交成功的结果时整棵树的子文件预算（构造派发时已算出；没有为绝对上限）。
    fn budget(&self, task_id: &str) -> TreeBudget;
    /// [`Dispatcher::submit`]：没有空位时交还派发。
    fn submit(&mut self, job: Self::Job) -> Result<(), Self::Job>;
    /// [`Dispatcher::next`]。
    fn next(&mut self) -> Option<LaneDone<Self::Staged>>;
    /// [`Dispatcher::next_until`]：最多等到 `deadline`，有进行中的任务而此前没有结果时返回 [`Poll::Pending`]（有待回答的
    /// 长树提醒时，消费循环借此回去处理回答）。缺省实现不等、直接调 [`Lane::next`]。
    fn next_until(&mut self, deadline: Instant) -> Poll<Option<LaneDone<Self::Staged>>> {
        let _ = deadline;
        Poll::Ready(self.next())
    }
    /// 按文档 ID 查输入长度与种类（耗时估算用，ADR-0036 D62 第 3 点）。文档不存在或查询失败为 `None`（估算不计入它）。
    /// 在调用方给出的读快照 `view` 里查，不另开读快照：估算都在 `Db::read` 的闭包里进行，而读连接的锁不可重入。
    fn doc_meta(&self, view: &Query<'_>, subject_id: &str) -> Option<DocMeta>;
    /// 测试钩子（[`super::ParseFault::before_commit`]）：结果已校验、已暂存、尚未提交时把暂存的 IR 交给钩子。缺省什么也不做。
    #[cfg(test)]
    fn before_commit(
        staged: &mut Self::Staged,
        hook: fn(&mut crate::infra::sandbox::StagedIr<'_>),
    ) {
        let _ = (staged, hook);
    }

    /// 在把任务记 `done` 的**同一个写事务**里提交暂存的结果（D54 第 4 点）：先 `jobs::finish_with_budget` 的条件提交
    /// 已成功，这里把暂存的 IR 写进 `prs_result` / `prs_block` / `prs_external_ref`、把上一代改成 `superseded` 并删它的块，
    /// 再发布暂存的子文件。任一步失败（磁盘满、暂存认证失败）给出原因：事务回滚，调用方放弃这次结果、以那个原因重记一次失败。
    /// `claimed` 是这次认领（文档 ID、代次、任务 ID 都从它来）；`outcome` 是 `done` 的尝试结果（略去量等写进结果行）。
    /// 返回发布的子文件（[`Published`]），消费循环据它判断要不要估算这棵树。
    fn commit(
        &mut self,
        tx: &mut Tx<'_>,
        claimed: &Claimed,
        outcome: &AttemptOutcome,
        staged: Self::Staged,
    ) -> Result<Published, Reason>;
    /// 任务以 `unsupported` 结束（认得出但这一版不能解析，D51 第 5 点）：在同一个写事务里写一行没有块的结果行
    /// （`detected` 是识别出的魔数族，`redirect_to` 给出；没有给出族时不写行——那是“没有能处理它的种类”的旧情形）。
    fn commit_unsupported(
        &mut self,
        tx: &mut Tx<'_>,
        claimed: &Claimed,
        outcome: &AttemptOutcome,
        redirect_to: Option<MagicFamily>,
    ) -> Result<(), Reason>;
    /// 任务以 `password_required` 结束（文件已加密、没有可用的候选口令；ADR-0036 D63 第 3 点，切片 5）：条件提交已把任务记
    /// `blocked`，这里在同一个写事务里把已经发出的 IR 与未加密成员的子文件落库并发布（[`super::commit_blocked`]，不取代上一代），
    /// `password_index` 有值时先给口令本那一条记一次成功。任一步失败同 [`Lane::commit`]。
    ///
    fn commit_blocked(
        &mut self,
        tx: &mut Tx<'_>,
        claimed: &Claimed,
        outcome: &AttemptOutcome,
        staged: Self::Staged,
        password_index: Option<u32>,
    ) -> Result<Published, Reason>;

    /// 任务结束、不再需要它的预算时调用。
    fn forget(&mut self, task_id: &str);
    /// [`Dispatcher::shutdown`]。
    fn shutdown(&mut self);
    /// 消费运行收尾（成功或中止都调用一次），在长操作记 `done` / `failure` 的**同一个写事务**里（D61 第 4 点）：收尾本次运行的
    /// `expand` 批次（建了就记 `done`）。返回本次运行发布的子文件数。失败时事务回滚、长操作没有收尾，调用方改用不带这一步的
    /// 收尾（批次留在 `running`，`batch list` 显示为 `interrupted`，不影响已提交的任务结果）。
    /// **缺省实现什么也不做**（没有批次的实现，如测试用的脚本化实现）。
    fn settle_run(&mut self, tx: &mut Tx<'_>) -> Result<u64, Reason> {
        let _ = tx;
        Ok(0)
    }

    /// 有没有会话交来、还没写库的 OCR 缓存项（ADR-0038 D86 第 4 点：边收边存）。缺省没有。
    fn ocr_pending(&mut self) -> bool {
        false
    }
    /// 在一个写事务里写入待写的 OCR 缓存项（不清空：事务因数据库忙重试时再写一遍）。缺省什么也不做。
    fn store_ocr(&mut self, tx: &mut Tx<'_>) -> Result<(), SqlError> {
        let _ = tx;
        Ok(())
    }
    /// 上一次 [`Lane::store_ocr`] 的事务已提交：清空待写的项。
    fn ocr_stored(&mut self) {}
}

/// 本任务的限额（`worker.task.limits`，规范第 6.2、8.5、10 节）。
pub(crate) fn task_limits(
    max_output_mb: u32,
    input_len: u64,
    container: bool,
    task: &Claimed,
    budget: TreeBudget,
) -> TaskLimits {
    let max_output = u64::from(max_output_mb).saturating_mul(MIB);
    // 单任务的上限与整棵树的剩余额度取小（规范第 10 节）：层数到上限的任务不得回传子文件。
    let max_children = if !container || task.depth >= MAX_DEPTH {
        0
    } else {
        MAX_TASK_CHILDREN.min(MAX_TREE_CHILDREN.saturating_sub(task.tree_children))
    };
    let max_children = u32::try_from(max_children).unwrap_or(u32::MAX);
    let max_child_bytes = if max_children == 0 {
        0
    } else {
        budget.max_child_bytes.saturating_sub(task.tree_child_bytes)
    };
    TaskLimits {
        max_blocks: MAX_BLOCKS,
        max_block_text: MAX_BLOCK_TEXT,
        max_depth: MAX_IR_DEPTH,
        max_string: MAX_STRING,
        max_child_refs: max_children,
        max_external_refs: MAX_EXTERNAL_REFS,
        max_output,
        output_stop: max_output / 10 * 9,
        max_frame: MAX_FRAME_BYTES,
        max_read: MAX_READ_BYTES,
        read_quota: input_len
            .saturating_mul(READ_QUOTA_FACTOR)
            .max(READ_QUOTA_MIN),
        max_children,
        max_child_bytes,
    }
}

/// 子文件登记失败（`modules::ingest::record_children`）对应的尝试原因：对象存储的错误按 [`vault_reason`] 归类，
/// 库里的记录自相矛盾是 `integrity`，其余是核心自身的错误（`internal`，可重试）。
fn ingest_reason(error: &IngestError) -> Reason {
    match error {
        IngestError::Vault(error) => vault_reason(error),
        IngestError::Integrity { .. } => Reason::Integrity,
        _ => Reason::Internal,
    }
}

/// 墙钟时限：基础值 + 输入每 MiB（向上取整）1 秒，总上限 4 小时（规范第 6.2 节）。
pub(crate) fn wall_clock(timeout_secs: u32, input_len: u64) -> Duration {
    let extra = input_len.div_ceil(MIB);
    Duration::from_secs(u64::from(timeout_secs).saturating_add(extra)).min(WALL_CLOCK_CAP)
}

/// [`Lane`] 的真实现：[`Dispatcher`] 加上对象存储与输入查询。
pub(crate) struct DispatcherLane<'v, 'r, D> {
    dispatcher: &'r mut D,
    run: &'r RunContext<'r>,
    vault: &'v Vault,
    ids: &'v HmacIds,
    inputs: &'r dyn Inputs,
    db: &'r Db,
    budgets: HashMap<String, TreeBudget>,
    /// 本次运行的 `expand` 批次（懒建；D61 第 4 点）。
    expand: ExpandBatch,
    /// 每个已派发任务的候选里各条对应的口令本条目 ID（与派发时交给 worker 的候选口令按下标一一对应；wxapkg 的
    /// AppID 候选不是口令本里的条目，为 `None`）。
    password_ids: HashMap<String, Vec<Option<String>>>,
    /// 每个已取回结果的任务的 `done.password_index`（`next` 记下，`commit` / `commit_blocked` 读）。
    password_index: HashMap<String, Option<u32>>,
    /// 每个已派发任务是不是按用户指定的表格读的（D201）。
    read_as_table: HashMap<String, bool>,
    /// 写 OCR 缓存的通道（D86 第 4 点）：发送端随派发交给会话，接收端在这里；收到的项先放进 `ocr_waiting`，由消费循环
    /// 在一个写事务里写库。
    ocr_sender: mpsc::Sender<OcrCacheEntry>,
    ocr_receiver: mpsc::Receiver<OcrCacheEntry>,
    ocr_waiting: Vec<OcrCacheEntry>,
}

impl<'v, 'r, D: Dispatcher<'v>> DispatcherLane<'v, 'r, D> {
    /// [`Dispatcher::next`] 的结果转成 [`LaneDone`]：`ok` 的结果也带 `password_index`（D63 第 1 点）；消费循环只把它传给
    /// `commit_blocked`，所以 `ok` 的下标记在这里，随后的 `commit` 读它（两者之间消费循环不会再取别的结果）。
    fn converted(&mut self, done: Completion<'v>) -> LaneDone<StagedResult<'v>> {
        self.password_index
            .insert(done.task_id.clone(), done.password_index);
        LaneDone {
            task_id: done.task_id,
            outcome: done.outcome,
            staged: done.staged,
            redirect_to: done.redirect_to,
            net_basis: done.net_basis,
            password_index: done.password_index,
        }
    }
    pub(crate) fn new(
        dispatcher: &'r mut D,
        run: &'r RunContext<'r>,
        vault: &'v Vault,
        ids: &'v HmacIds,
        inputs: &'r dyn Inputs,
        db: &'r Db,
    ) -> Self {
        let (ocr_sender, ocr_receiver) = mpsc::channel();
        Self {
            dispatcher,
            run,
            vault,
            ids,
            inputs,
            db,
            budgets: HashMap::new(),
            expand: ExpandBatch::new(),
            password_ids: HashMap::new(),
            password_index: HashMap::new(),
            read_as_table: HashMap::new(),
            ocr_sender,
            ocr_receiver,
            ocr_waiting: Vec::new(),
        }
    }

    /// 派发时是不是按用户指定的表格读的。是的话 worker 比的是换过的格式提示，“扩展名不符”按真实扩展名重新算（D201）。
    fn settle_reading(&self, claimed: &Claimed, ir: &mut StagedIr<'_>) -> bool {
        let read_as_table = self.read_as_table.get(&claimed.task_id) == Some(&true);
        if read_as_table {
            ir.head.extension_mismatch =
                declared_mismatch(ir.head.declared_extension.as_deref(), &ir.head.detected);
        }
        read_as_table
    }

    /// 给 `done.password_index` 指向的那条口令记一次成功（按派发时的快照找条目 ID；没有下标或快照里没有这一条时什么也不做）。
    fn note_password(&self, tx: &mut Tx<'_>, task_id: &str) -> Result<(), Reason> {
        let Some(index) = self.password_index.get(task_id).copied().flatten() else {
            return Ok(());
        };
        let Some(ids) = self.password_ids.get(task_id) else {
            return Ok(());
        };
        let password_id = match ids.get(index as usize) {
            // 不是口令本里的候选（wxapkg 的 AppID）：没有条目可记。
            Some(None) => return Ok(()),
            Some(Some(password_id)) => password_id,
            // 会话已按协议核对过下标不越界；快照与派发是同一个来源，对不上是核心一侧的缺陷。
            None => return Err(Reason::Internal),
        };
        super::note_password_success(tx, password_id).map_err(|error| super::store_reason(&error))
    }

    /// 把暂存的子文件登记成文档（`modules::ingest::record_children`，D61 第 1 点）：发布对象、建文档、入队、写成员出处。
    /// `ir.children` 与暂存的子文件按顺序一一对应（会话已核对）；对不上是核心一侧的缺陷，按 `internal` 放弃这次结果。
    fn publish_children(
        &mut self,
        tx: &mut Tx<'_>,
        claimed: &Claimed,
        ir: &StagedIr<'_>,
        children: Vec<StagedChild<'v>>,
    ) -> Result<Published, Reason> {
        if children.is_empty() {
            return Ok(Published::default());
        }
        if ir.children.len() != children.len() {
            return Err(Reason::Internal);
        }
        // `name_raw` 是 Base64（会话已按形状复核过：合法 Base64、解码后至多 4 KiB）；这里解出来作为名称的无损字节。
        // 核心不做编码识别，也不拿它去解码核对 `name`（红线 2）。先全部解好，再让 `ChildSpec` 借用它们。
        let mut raws = Vec::with_capacity(children.len());
        for reference in &ir.children {
            raws.push(match reference.name_raw.as_deref() {
                Some(raw) => Some(BASE64_STANDARD.decode(raw).map_err(|_| Reason::Internal)?),
                None => None,
            });
        }
        let mut inputs = Vec::with_capacity(children.len());
        // 每个子文件的输入长度与按成员名查到的种类：新建文档的那些交给耗时估算（核心不做编码识别，只切扩展名）。
        let mut metas = Vec::with_capacity(children.len());
        for ((child, reference), name_raw) in children
            .into_iter()
            .zip(ir.children.iter())
            .zip(raws.iter())
        {
            metas.push(DocMeta::new(
                child.size,
                &kind_for_extension(ingest::extension_of(&reference.name).as_deref()),
            ));
            inputs.push(ChildInput {
                staged: child.object,
                sha256: child.sha256,
                size: child.size,
                spec: ChildSpec {
                    name: &reference.name,
                    name_raw: name_raw.as_deref(),
                    relation: reference.relation,
                    modified: reference.modified,
                },
            });
        }
        let recorded = ingest::record_children(tx, self.ids, claimed, &mut self.expand, inputs)
            .map_err(|error| ingest_reason(&error))?;
        let mut published = Published {
            count: recorded.len() as u64,
            enqueued: Vec::new(),
        };
        for record in recorded {
            if record.enqueued {
                published
                    .enqueued
                    .push((record.document_id, metas[record.input_index]));
            }
        }
        Ok(published)
    }

    /// 根任务的输入长度（子文件预算的 200 倍上限）：根任务就是自己时用自己的长度，否则按根任务的文档查。
    fn root_len(&self, task: &Claimed, own_len: u64) -> Result<u64, Reason> {
        if task.root_task_id == task.task_id {
            return Ok(own_len);
        }
        let subject = self
            .db
            .read(|view| jobs::subject_of(view, &task.root_task_id))
            .map_err(|_| Reason::Internal)?
            .ok_or(Reason::Integrity)?;
        if let Some(input) = self.inputs.input(&subject)? {
            return Ok(input.plain_len);
        }
        // 仍有独立活出处的子件保留队列工作。对已退役的旧根只取原字节数计算树限额。
        self.db
            .read(|view| ingest::quota_document_len(view, &subject))
            .map_err(|_| Reason::Internal)?
            .ok_or(Reason::Integrity)
    }

    fn dispatch(
        &mut self,
        task: &Claimed,
        spec: &InputSpec,
        worker_kind: WorkerKind,
        container: bool,
    ) -> Result<Dispatch<'v>, Reason> {
        let budget = TreeBudget::for_root_len(self.root_len(task, spec.plain_len)?);
        let input = self
            .vault
            .open_ranged(&spec.object_id, spec.plain_len)
            .map_err(|error| vault_reason(&error))?;
        self.budgets.insert(task.task_id.clone(), budget);
        self.read_as_table
            .insert(task.task_id.clone(), spec.read_as_table);
        // 候选口令（`task.passwords`，D63 第 1 点）：只发给容器类种类；口令本为空且没有 AppID 候选时不带。wxapkg 任务另把
        // 出处路径里的小程序 AppID 放在最前（D70 第 6 点）。同时记下每个候选对应的口令本条目 ID，`done.password_index`
        // 按它换算成条目再记成功（口令本在任务进行中可能被改，下标会对错条目）。
        let candidates = if container {
            self.db
                .read(|view| {
                    let snapshot = super::password_snapshot(view)?;
                    let appids = if spec.format_hint.as_deref() == Some(WXAPKG_HINT) {
                        let paths =
                            crate::modules::ingest::provenance_paths(view, &task.subject_id)
                                .map_err(|_| SqlError::row_shape(0))?;
                        super::wxapkg_appids(&paths)
                    } else {
                        Vec::new()
                    };
                    Ok(super::task_candidates(appids, snapshot))
                })
                .map_err(|_| Reason::Internal)?
        } else {
            super::TaskCandidates::default()
        };
        let super::TaskCandidates {
            passwords,
            entry_ids: password_ids,
        } = candidates;
        self.password_ids.insert(task.task_id.clone(), password_ids);
        // 做 OCR 的种类带上本文档的 OCR 缓存（ADR-0038 D86 第 3 点）：缓存只是加速，读不出来按空缓存派发。
        let ocr_cache = if does_ocr(&worker_kind) {
            self.db
                .read(|view| super::ocr_cache::load(view, &task.subject_id))
                .unwrap_or_default()
        } else {
            crate::infra::sandbox::OcrCacheSet::default()
        };
        let ocr_store = does_ocr(&worker_kind).then(|| OcrStore {
            document_id: task.subject_id.clone(),
            attempt_id: task.attempt_id.clone(),
            sender: self.ocr_sender.clone(),
        });
        let config = self.run.config;
        Ok(Dispatch {
            task_id: task.task_id.clone(),
            worker_kind,
            input,
            input_sha256: spec.sha256,
            input_len: spec.plain_len,
            format_hint: spec.format_hint.clone(),
            declared_extension: spec.declared_extension.clone(),
            limits: task_limits(
                config.max_output_mb,
                spec.plain_len,
                container,
                task,
                budget,
            ),
            wall_clock: wall_clock(config.timeout_secs, spec.plain_len),
            depth: task.depth,
            vault: self.vault,
            ids: self.ids,
            passwords,
            ocr_cache,
            ocr_store,
            // 解析任务不带 YARA 规则源码（分类任务由 `modules::extract::classify` 派发，ADR-0039 D92）。
            yara: None,
        })
    }
}

/// 做 OCR 的种类（任务带 `task.ocr`、可以发 `ocr-plan`）：`image`（切片 6）与 `pdf`（切片 7，ADR-0038 D85 第 4 点）。
pub(crate) fn does_ocr(kind: &WorkerKind) -> bool {
    matches!(kind, WorkerKind::Image | WorkerKind::Pdf)
}

impl<'v, D: Dispatcher<'v>> Lane for DispatcherLane<'v, '_, D> {
    type Job = Dispatch<'v>;
    type Staged = StagedResult<'v>;

    fn changed_sources_ready(&self, ocr: bool, model: bool, note: bool) -> bool {
        self.inputs.changed_sources_ready(ocr, model, note)
    }

    #[cfg(test)]
    fn before_commit(
        staged: &mut Self::Staged,
        hook: fn(&mut crate::infra::sandbox::StagedIr<'_>),
    ) {
        if let Some(ir) = staged.ir.as_mut() {
            hook(ir);
        }
    }

    fn prepare(&mut self) -> Result<Prepared, RunAbort> {
        self.dispatcher.prepare(self.run)
    }

    fn begin(&mut self) {
        // 崩溃的运行遗留的子文件暂存与 IR 暂存：一个项目同时只有一个消费运行（规范第 14.1 节），这时没有任何活着的暂存指向它们。
        // 清扫失败（权限、占用）不影响解析：遗留的暂存只是占点空间（规范第 12.7 节）。
        let _ = self.vault.sweep_child_staging();
        let _ = self.vault.sweep_ir_staging();
    }

    fn build(&mut self, task: &Claimed) -> Result<Dispatch<'v>, Reason> {
        let spec = self
            .inputs
            .input(&task.subject_id)?
            .ok_or(Reason::Integrity)?;
        let kind = spec.worker_kind.clone();
        let container = spec.container;
        self.dispatch(task, &spec, kind, container)
    }

    fn rebuild(
        &mut self,
        task: &Claimed,
        family: MagicFamily,
    ) -> Option<Result<Dispatch<'v>, Reason>> {
        let (kind, container) = self.inputs.kind_for(family)?;
        Some(
            self.inputs
                .input(&task.subject_id)
                .and_then(|spec| spec.ok_or(Reason::Integrity))
                .and_then(|spec| self.dispatch(task, &spec, kind, container)),
        )
    }

    fn doc_meta(&self, view: &Query<'_>, subject_id: &str) -> Option<DocMeta> {
        self.inputs
            .input_in(view, subject_id)
            .ok()
            .flatten()
            .map(|spec| DocMeta::new(spec.plain_len, &spec.worker_kind))
    }

    fn budget(&self, task_id: &str) -> TreeBudget {
        self.budgets
            .get(task_id)
            .copied()
            .unwrap_or(TreeBudget::ABSOLUTE)
    }

    fn submit(&mut self, job: Dispatch<'v>) -> Result<(), Dispatch<'v>> {
        self.dispatcher.submit(job).map_err(|busy| *busy.0)
    }

    fn next(&mut self) -> Option<LaneDone<StagedResult<'v>>> {
        self.dispatcher.next().map(|done| self.converted(done))
    }

    fn next_until(&mut self, deadline: Instant) -> Poll<Option<LaneDone<StagedResult<'v>>>> {
        self.dispatcher
            .next_until(deadline)
            .map(|done| done.map(|done| self.converted(done)))
    }

    fn commit(
        &mut self,
        tx: &mut Tx<'_>,
        claimed: &Claimed,
        outcome: &AttemptOutcome,
        staged: StagedResult<'v>,
    ) -> Result<Published, Reason> {
        // IR 落库与状态变化在同一个写事务里（D54 第 4 点）；暂存的 IR 读回失败（认证、文件被删）为 `integrity`，
        // SQL 失败为 `internal`（都是可重试的，任务回队列再来一次）。
        let mut staged = staged;
        let Some(mut ir) = staged.ir.take() else {
            // 带子文件却没有 IR（会话保证 `ok` 必有 `ir-head`）：核心一侧的缺陷。不发布没有文档记录的对象。
            return if staged.children.is_empty() {
                Ok(Published::default())
            } else {
                Err(Reason::Internal)
            };
        };
        let read_as_table = self.settle_reading(claimed, &mut ir);
        super::commit_staged_read_as(tx, claimed, outcome, &mut ir, read_as_table)
            .map_err(|error| super::store_reason(&error))?;
        self.note_password(tx, &claimed.task_id)?;
        // 子文件发布为对象并登记成文档（D61 第 1 点；同一个写事务）。
        self.publish_children(tx, claimed, &ir, staged.children)
    }

    fn commit_unsupported(
        &mut self,
        tx: &mut Tx<'_>,
        claimed: &Claimed,
        outcome: &AttemptOutcome,
        redirect_to: Option<MagicFamily>,
    ) -> Result<(), Reason> {
        // D51 第 5 点：认得出但这一版不能解析 → 一行没有块的结果行，带识别出的族与“扩展名不符”标志。
        let Some(family) = redirect_to else {
            return Ok(());
        };
        let declared = self
            .inputs
            .input(&claimed.subject_id)?
            .and_then(|spec| spec.declared_extension);
        super::commit_unsupported(tx, claimed, outcome, family, declared.as_deref())
            .map_err(|error| super::store_reason(&error))
    }

    fn commit_blocked(
        &mut self,
        tx: &mut Tx<'_>,
        claimed: &Claimed,
        outcome: &AttemptOutcome,
        staged: StagedResult<'v>,
        password_index: Option<u32>,
    ) -> Result<Published, Reason> {
        // `password_required` 带结果（D63 第 3 点）：已经发出的 IR 与未加密成员的子文件照 `ok` 的路径落库并发布，
        // 任务记 `blocked`；不取代上一代。
        let mut staged = staged;
        let Some(mut ir) = staged.ir.take() else {
            return if staged.children.is_empty() {
                Ok(Published::default())
            } else {
                Err(Reason::Internal)
            };
        };
        self.settle_reading(claimed, &mut ir);
        super::commit_blocked(tx, claimed, outcome, &mut ir)
            .map_err(|error| super::store_reason(&error))?;
        if password_index.is_some() {
            self.password_index
                .insert(claimed.task_id.clone(), password_index);
        }
        self.note_password(tx, &claimed.task_id)?;
        self.publish_children(tx, claimed, &ir, staged.children)
    }

    fn forget(&mut self, task_id: &str) {
        self.budgets.remove(task_id);
        self.password_ids.remove(task_id);
        self.password_index.remove(task_id);
        self.read_as_table.remove(task_id);
    }

    fn settle_run(&mut self, tx: &mut Tx<'_>) -> Result<u64, Reason> {
        // D61 第 4 点：批次建了就记 `done`。失败（库里的记录自相矛盾、SQL 失败）由调用方退回不带这一步的收尾。
        ingest::finish_expand_batch(tx, &self.expand).map_err(|error| ingest_reason(&error))?;
        Ok(self.expand.published())
    }

    fn ocr_pending(&mut self) -> bool {
        while let Ok(entry) = self.ocr_receiver.try_recv() {
            self.ocr_waiting.push(entry);
        }
        !self.ocr_waiting.is_empty()
    }

    fn store_ocr(&mut self, tx: &mut Tx<'_>) -> Result<(), SqlError> {
        for entry in &self.ocr_waiting {
            let view = tx.query_view();
            if ingest::search_document(&view, &entry.document_id)?
                && jobs::accepts_ocr_cache(&view, &entry.document_id, &entry.attempt_id)?
            {
                super::ocr_cache::store(tx, entry)?;
            }
        }
        Ok(())
    }

    fn ocr_stored(&mut self) {
        self.ocr_waiting.clear();
    }

    fn shutdown(&mut self) {
        self.dispatcher.shutdown();
    }
}
