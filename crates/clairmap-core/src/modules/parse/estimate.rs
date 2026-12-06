//! 展开一棵树要处理多久（ADR-0036 D62 第 3 点）：按本机实测拟合耗时模型，估算一棵树里还排着的任务的预计墙钟耗时。
//!
//! # 模型
//!
//! 每份文档的耗时 ≈ 固定开销 + 每 MiB 的耗时：`duration_ms ≈ per_doc_ms + per_mib_ms × 输入的 MiB 数`。
//! 固定开销是 worker 启动、沙箱施加、握手、提交这些与大小无关的部分（Windows 上一次 worker 启动就要不少时间，
//! 一万个小文件的压缩包是一万次启动）；按 worker 种类各拟合一个模型（[`WorkerKind::Container`]、[`WorkerKind::Text`]，切片 6 起加 [`WorkerKind::Image`]）。
//!
//! - 样本：本项目最近 [`SAMPLE_LIMIT`] 次该种类的成功尝试的**槽位时间**与按文档取到的输入字节数。槽位时间是尝试记录的
//!   `slot_ms`：这个任务占用一个并发槽位的墙钟时间，从认领到结果在写事务里提交完成（含 worker 启动、握手、尝试本身、外部读回与
//!   核心提交），由消费循环在提交时写入。尝试本身（`duration_ms`）只是其中一段：Windows 上小文件的尝试耗时 P90 只有 20–30 毫秒，
//!   而每个任务实际占用槽位约 330 毫秒，按尝试耗时拟合会少估一个数量级（切片 5 的修复，sandbox.md 第 7.4 节）。`slot_ms` 为空的
//!   旧行（`job` 第 3 步之前写下的）退回 `duration_ms` 加该种类随包初值的固定开销（[`sample_millis`]）；
//! - 样本不到 [`MIN_SAMPLES`] 个时用随包初值 [`builtin`]；样本够但拟合退化（斜率或截距为负、输入大小没有差别）时，固定开销取
//!   样本的平均值、每 MiB 的耗时取随包初值的（宁可多估）；
//! - 一棵树的预计耗时：按每个还排着的任务的输入大小求和（子文件的长度已知，种类按扩展名查；嵌套的容器按已知部分算，
//!   所以预计只会越算越大），除以并发数（`sandbox.workers`，0 按“自动”折算成实际并发数）得到墙钟时间；
//! - 超过 `parse.confirm_minutes`（0 为从不提醒）时提醒；用户选“继续”后同一棵树的阈值翻一倍再问。
//!
//! 输入字节数与种类按文档 ID 经 [`DocMetaOf`] 查：消费循环把它接到 `Lane::doc_meta` 上，生产的实现走导入模块的公开函数
//! `ingest::parse_input`（本模块不读 `ing_` 表，ARC-005），测试注入假的大小。估算尽力而为：查不到输入的文档不计入，
//! 任务数超过 [`EXACT_LIMIT`] 时按已算部分的平均值外推。

use clairmap_contracts::worker::WorkerKind;

use crate::infra::db::{Query, SqlError};
use crate::infra::jobs;

/// 拟合用的样本数上限（本项目最近这么多成功尝试）。
pub(crate) const SAMPLE_LIMIT: u32 = 500;

/// 样本少于此数时用随包初值。
pub(crate) const MIN_SAMPLES: usize = 20;

/// 逐个计算的任务数上限：一棵树或整个队列里还排着的任务超过它时，按已算部分的平均值外推（估算是一次只读查询，不因队列大而变慢）。
pub(crate) const EXACT_LIMIT: u32 = 20_000;

const MIB: u64 = 1 << 20;

/// 耗时模型：每份文档的固定开销（毫秒）与每 MiB 的耗时（毫秒）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CostModel {
    /// 与大小无关的固定开销：worker 启动、沙箱施加、握手与提交。
    pub(crate) per_doc_ms: u64,
    /// 输入每多 1 MiB 增加的耗时（解密、取数、解析）。
    pub(crate) per_mib_ms: u64,
}

impl CostModel {
    /// 一份输入为 `bytes` 字节的文档的预计耗时（毫秒）：固定开销加按比例的每 MiB 耗时（向上取整到整毫秒）。小文件只按
    /// 实际大小计（不到半个 MiB 的不算一整个 MiB）。乘法在 128 位里做，加法不溢出（饱和）。
    pub(crate) fn millis_for(&self, bytes: u64) -> u64 {
        let scaled = if self.per_mib_ms == 0 {
            0
        } else {
            let value = (u128::from(self.per_mib_ms) * u128::from(bytes)).div_ceil(u128::from(MIB));
            u64::try_from(value).unwrap_or(u64::MAX)
        };
        self.per_doc_ms.saturating_add(scaled)
    }
}

/// 随包初值（保守：宁可多估）：每个种类的（固定开销毫秒，每 MiB 毫秒）。初值与拟合出的模型同一含义：一个任务占用并发槽位的
/// 时间（见模块文档）。
///
/// **Linux 这一组待按槽位时间重测**：下表是按尝试耗时（`duration_ms`）、在 debug 构建的核心下测的。固定开销原取 40 / 60 毫秒，
/// 而 Windows 上按槽位时间实测每个任务约 330 毫秒，其中大半是核心的逐任务开销（与平台关系不大）——尝试耗时漏掉的正是这一段。
/// 主会话 2026-12-05 裁决：在 Linux 测试机上按槽位时间补测之前，Linux 的固定开销先取与 Windows 相同的保守值（300 / 350 毫秒），
/// 每 MiB 仍用下表的值（debug 核心下偏大，宁可多估）；本项目样本攒够 [`MIN_SAMPLES`] 个之后按槽位时间拟合，自动替换。
///
/// 来源：2026-12-04 在 Linux 测试机（x86_64、2 核、固态盘、ext4）上用**生产形态**的 worker（musl 静态、release，
/// Landlock + seccomp 沙箱）实测——`cargo test -p clairmap-core --lib -- --ignored --nocapture estimate_bench`
/// （`infra/sandbox/e2e_production.rs`，`CLAIRMAP_TEST_PROD_WORKER_EXE` 指向生产的 worker）：并发 2，1224 个任务，墙钟 162 秒。
/// 尝试耗时是 `job_attempt.duration_ms`（发出 `task` 帧到 `done`），取 P90 附近的值，固定开销再把尝试之外的部分
/// （worker 启动与握手、核心提交）摊进去（整次运行里这一段平均约 37 毫秒/任务，小任务更低）。“机器忙时”是同一台机器
/// 同时在编译时的另一次取数（文本 64 KiB P90 105、4 MiB P90 3932），取值以它为下限：
///
/// | 组 | 实测 P90（毫秒） | 取值 |
/// |---|---|---|
/// | `text` 200 字节（n=80） | 23（最大 38） | — |
/// | `text` 64 KiB（n=40） | 95 | — |
/// | `text` 1 MiB（n=12） | 757 | — |
/// | `text` 4 MiB（n=6） | 3880 | — |
/// | `text` 16 MiB（n=3） | 44142（超线性，见下） | — |
/// | `text` 固定开销 | | `per_doc_ms = 40` |
/// | `text` 每 MiB（4 MiB 处的割线 970） | | `per_mib_ms = 1100` |
/// | `container` 一个 200 字节成员的 `.zip`（n=60） | 14（机器忙时 36） | — |
/// | `container` 一个 1 MiB stored 成员的 `.zip`（n=10） | 2467（机器忙时 2910） | — |
/// | `container` 一个 4 MiB stored 成员的 `.zip`（n=5） | 8553（机器忙时 12003） | — |
/// | `container` 固定开销 | | `per_doc_ms = 60` |
/// | `container` 每 MiB（两点割线 2029，机器忙时 3031；含子文件的匿名暂存写入） | | `per_mib_ms = 2400` |
///
/// 已知的偏差：文本类在 16 MiB 处超线性（4 MiB 用 3.9 秒、16 MiB 用 39.5 秒），线性模型按小文件与中等文件取值，大文件会少估；
/// 容器类的耗时还随成员数增长（200 个小成员约 15 毫秒/个），模型里没有这一项，成员数在展开之前也不知道。两者都由本项目的
/// 实测样本（[`MIN_SAMPLES`] 个起）拟合后自动修正。
///
/// Windows 的初值见下面 `cfg(windows)` 的那一组（来源与原始数字写在它的注释里）。
pub(crate) mod builtin {
    use super::CostModel;

    /// `text` 种类的初值（Linux：固定开销暂取 Windows 的槽位实测值，每 MiB 取 Linux 测试机 2026-12-04 的实测，见上）。
    #[cfg(not(windows))]
    pub(crate) const TEXT: CostModel = CostModel {
        per_doc_ms: 300,
        per_mib_ms: 1100,
    };
    /// `container` 种类的初值（含子文件的匿名暂存写入；Linux：固定开销暂取 Windows 的槽位实测值，每 MiB 取 Linux 测试机的实测）。
    #[cfg(not(windows))]
    pub(crate) const CONTAINER: CostModel = CostModel {
        per_doc_ms: 350,
        per_mib_ms: 2400,
    };

    /// Windows 的初值（2026-12-04，Windows 10 22H2 开发机：Intel Core Haswell 8 逻辑核，固态盘，NTFS；生产形态的 worker：
    /// release、静态 CRT，lowbox 沙箱）。两部分数据：
    ///
    /// 1. 取数用例 `estimate_bench`（核心也用 release 构建，并发 2，1233 个任务，两遍墙钟各 104.6、104.5 秒）。尝试耗时
    ///    （`job_attempt.duration_ms`）P90（毫秒，两遍）：`text` 200 字节 21/23，64 KiB 22/20，1 MiB 77/69，4 MiB 1322/1292
    ///    （n=6，波动大，最小 478），16 MiB 3717/3417（n=3）；子文件（`text`，200 字节，n=1010）P90 27/29；`container` 一个
    ///    200 字节成员的 `.zip` 55/62（偶有 2.5 秒的离群值），1 MiB stored 成员 96/87，4 MiB 230/232，200 个小成员 8778/9056
    ///    （n=5，约 18 毫秒/个）；16 MiB 成员的 `.zip` 以 `crashed` 结束（已知，见取数用例里的注释）。
    ///    **尝试之外的开销很大**：墙钟 × 并发 = 209 秒，尝试耗时合计只有 74 秒，其余约 110 毫秒/任务是 worker 启动（建 lowbox
    ///    令牌与容器、创建进程）、握手与核心提交——Linux 上同一项只有约 37 毫秒。
    /// 2. 端到端：`clairmap import`（release，并发为自动取值，8 核至多 4）一个含 10,000 个 1–4 KiB 文本文件的 `.zip`（9.3 MiB），
    ///    共 10,001 个任务，墙钟 820.6 秒（12.2 文档/秒，每任务约 328 毫秒的并发槽位时间）；一个 1,000 个文本文件的 `.zip`
    ///    再套一层 `.tar.gz`（0.84 MiB），1,002 个任务，墙钟 75.2 秒（13.3 文档/秒）。小文件时核心进程自己占了大头（整次运行
    ///    核心进程累计 CPU 时间约 1250 秒，worker 只在等它），所以 `per_doc_ms` 取端到端折算的值而不是尝试耗时的 P90。
    ///
    /// 取值（宁可多估）：`text` 固定开销 300（端到端折算 328，减去并发争用之外的余量；取数用例里的 P90 23 加启动 110 约 135，
    /// 并发 4 时争用把它推到这个量级），每 MiB 350（4 MiB 处的割线约 320，16 MiB 处约 210，取偏大的）；`container` 固定开销 350
    /// （小 `.zip` 的 P90 62 加启动与提交，再加展开后发布子文件的提交），每 MiB 350（实测 1 MiB 到 4 MiB 的两点割线只有约 50，但
    /// 16 MiB 成员的取数以 `crashed` 结束、没有大成员的数据，且测试要求容器类不比文本类快，故取与 `text` 相同的值；容器的耗时还随成员数增长，模型里没有这一项，成员的耗时由子文件任务按 `text` 的初值各算各的）。
    #[cfg(windows)]
    pub(crate) const TEXT: CostModel = CostModel {
        per_doc_ms: 300,
        per_mib_ms: 350,
    };
    #[cfg(windows)]
    pub(crate) const CONTAINER: CostModel = CostModel {
        per_doc_ms: 350,
        per_mib_ms: 350,
    };

    /// `image` 种类的初值（ADR-0037，切片 6；两个平台相同）。图片的耗时主要是 OCR，随像素与文字行数增长，与字节数关系不大：
    /// 技术验证（ADR-0037 V6，4 核、musl、4 线程）里 2560×1440、40 行的截图整张约 4.7 秒（1 线程约 9.9 秒），常见的几百行宽
    /// 截图 1–3 秒。固定开销取 5000 毫秒（按 1–2 个推理线程、加上模型预加载与 worker 启动，宁可多估），每 MiB 取 2000 毫秒
    /// （多帧 GIF、多页 TIFF 按字节数近似页数）。本项目样本攒够之后按槽位时间拟合，自动替换。
    pub(crate) const IMAGE: CostModel = CostModel {
        per_doc_ms: 5000,
        per_mib_ms: 2000,
    };

    /// `pdf` 种类的初值（ADR-0038，切片 7；两个平台相同；还没有实测）。有文本层的页很快，耗时主要在扫描页与页内截图的
    /// OCR（D85）和启动时读入 OCR 模型：固定开销取 2000 毫秒（worker 启动加模型预加载，宁可多估），每 MiB 取 2000 毫秒
    /// （与 `image` 相同：扫描件的字节数大致随页数增长）。本项目样本攒够之后按槽位时间拟合，自动替换。
    pub(crate) const PDF: CostModel = CostModel {
        per_doc_ms: 2000,
        per_mib_ms: 2000,
    };
}

/// 某个种类的随包初值（没有专门初值的种类——测试种类、自检种类——按 `text` 算）。
pub(crate) fn builtin_for(kind: WorkerKind) -> CostModel {
    match kind {
        WorkerKind::Container => builtin::CONTAINER,
        WorkerKind::Image => builtin::IMAGE,
        WorkerKind::Pdf => builtin::PDF,
        _ => builtin::TEXT,
    }
}

/// 一次估算的结果（契约 `ParseEstimate` 的内部形态；结果数据与审计 detail 里只有这些有界整数与枚举）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Estimate {
    /// 这些任务的预计墙钟耗时（秒），已按并发数折算。
    pub(crate) remaining_secs: u64,
    /// 提醒阈值（分钟），即配置 `parse.confirm_minutes`；0 表示从不提醒。
    pub(crate) confirm_minutes: u32,
    /// 依据：`measured`（本项目的样本拟合）或 `builtin`（随包初值）。
    pub(crate) basis: &'static str,
    /// 本次运行里超过阈值的树数（继续了多少棵都算在内；暂缓的任务另计入 `ParseOutcome::held`）。由调用方填。
    pub(crate) long_trees: u64,
    /// 还排着的任务数与输入字节总数（嵌套容器只算已知的部分；外推时按已算部分的平均值放大）。
    pub(crate) documents: u64,
    pub(crate) bytes: u64,
    /// 预计耗时的合计（毫秒，未除并发数）：消费循环按它增减进度事件的剩余时间。
    pub(crate) millis: u64,
}

impl Estimate {
    /// 预计耗时是否超过提醒阈值；阈值为 0 表示从不提醒。
    pub(crate) fn exceeds(&self) -> bool {
        self.confirm_minutes > 0
            && self.remaining_secs > u64::from(self.confirm_minutes).saturating_mul(60)
    }
}

/// 一个拟合样本：输入字节数与占用槽位的时间（毫秒）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sample {
    pub(crate) bytes: u64,
    pub(crate) millis: u64,
}

/// 向上取整的整数除法（分母不为 0）。
fn ceil_div(value: u64, divisor: u64) -> u64 {
    value.div_ceil(divisor.max(1))
}

/// 用样本拟合模型（最小二乘：`millis ≈ a + b × MiB`）。样本不足、输入大小没有差别（斜率无从拟合）、斜率或截距为负时
/// 返回 `None`，由调用方退化处理。纯函数，不读库。两个系数都向上取整到整毫秒。
pub(crate) fn fit_model(samples: &[Sample]) -> Option<CostModel> {
    if samples.len() < MIN_SAMPLES {
        return None;
    }
    let n = samples.len() as f64;
    let (mut sum_x, mut sum_y, mut sum_xx, mut sum_xy) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    for sample in samples {
        let x = sample.bytes as f64 / MIB as f64;
        let y = sample.millis as f64;
        sum_x += x;
        sum_y += y;
        sum_xx += x * x;
        sum_xy += x * y;
    }
    // x 的离差平方和：全部样本一样大（例如都不到 1 字节）时为 0，斜率无从拟合。
    let var_x = sum_xx - sum_x * sum_x / n;
    if !var_x.is_finite() || var_x <= f64::EPSILON {
        return None;
    }
    let slope = (sum_xy - sum_x * sum_y / n) / var_x;
    let intercept = (sum_y - slope * sum_x) / n;
    if !(slope.is_finite() && intercept.is_finite()) || slope < 0.0 || intercept < 0.0 {
        return None;
    }
    let ceil = |value: f64| {
        if value >= u64::MAX as f64 {
            u64::MAX
        } else {
            value.ceil() as u64
        }
    };
    Some(CostModel {
        per_doc_ms: ceil(intercept),
        per_mib_ms: ceil(slope),
    })
}

/// 文档的输入（估算用）：明文字节数与按扩展名选定的种类（耗时模型分容器类、`image`、`pdf` 与其余四种）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DocMeta {
    /// 输入明文的字节数（库里的记录）。
    pub(crate) bytes: u64,
    /// 按扩展名选定的 worker 种类是容器类（可以回传子文件）。
    pub(crate) container: bool,
    /// 按扩展名选定的 worker 种类是 `image`（切片 6：耗时主要是 OCR，单独一个模型）。
    pub(crate) image: bool,
    /// 按扩展名选定的 worker 种类是 `pdf`（切片 7：单独一个模型）。
    pub(crate) pdf: bool,
}

impl DocMeta {
    /// 按输入规格构造（种类取 [`WorkerKind::Container`]、[`WorkerKind::Image`]、[`WorkerKind::Pdf`] 与否）。
    pub(crate) fn new(bytes: u64, kind: &WorkerKind) -> Self {
        Self {
            bytes,
            container: matches!(kind, WorkerKind::Container),
            image: matches!(kind, WorkerKind::Image),
            pdf: matches!(kind, WorkerKind::Pdf),
        }
    }
}

/// 按文档 ID 查输入长度与种类：查不到（文档已删、查询失败）为 `None`，估算不计入它。`FnMut`：调用方可以边查边记住结果。
pub(crate) type DocMetaOf<'a> = &'a mut dyn FnMut(&str) -> Option<DocMeta>;

/// 一个样本的耗时（毫秒）：有槽位时间（`slot_ms`）就用它；没有的旧行退回尝试耗时（`duration_ms`）加 `builtin`（该种类的随包
/// 初值）的固定开销——补上尝试之外的 worker 启动、握手与核心提交；两者都没有为 `None`（不作样本）。
pub(crate) fn sample_millis(attempt: &jobs::AttemptSample, builtin: CostModel) -> Option<u64> {
    attempt.slot_ms.or_else(|| {
        attempt
            .duration_ms
            .map(|millis| millis.saturating_add(builtin.per_doc_ms))
    })
}

/// 本项目某个种类的模型与依据：样本（[`jobs::recent_successful_attempts`] 取最近 [`SAMPLE_LIMIT`] 次成功尝试，输入字节数
/// 按文档 ID 经 `doc_meta` 取，耗时按 [`sample_millis`] 取槽位时间）不到 [`MIN_SAMPLES`] 个时用随包初值；样本够但拟合退化时
/// 固定开销取样本的平均值、每 MiB 的耗时取随包初值的。只读。
pub(crate) fn model_for(
    view: &Query<'_>,
    kind: WorkerKind,
    doc_meta: DocMetaOf<'_>,
) -> Result<(CostModel, &'static str), SqlError> {
    let attempts = jobs::recent_successful_attempts(view, kind.as_str(), SAMPLE_LIMIT)?;
    let builtin = builtin_for(kind);
    let mut samples = Vec::with_capacity(attempts.len());
    let mut millis_sum = 0_u64;
    for attempt in attempts {
        let Some(millis) = sample_millis(&attempt, builtin) else {
            continue;
        };
        let Some(meta) = doc_meta(&attempt.subject_id) else {
            continue;
        };
        millis_sum = millis_sum.saturating_add(millis);
        samples.push(Sample {
            bytes: meta.bytes,
            millis,
        });
    }
    if samples.len() < MIN_SAMPLES {
        return Ok((builtin, "builtin"));
    }
    Ok(match fit_model(&samples) {
        Some(model) => (model, "measured"),
        None => (
            CostModel {
                per_doc_ms: ceil_div(millis_sum, samples.len() as u64),
                per_mib_ms: builtin.per_mib_ms,
            },
            "measured",
        ),
    })
}

/// 四个种类的模型（一次消费运行拟合一次）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Models {
    pub(crate) text: (CostModel, &'static str),
    pub(crate) container: (CostModel, &'static str),
    /// 切片 6：`image` 种类（OCR）。
    pub(crate) image: (CostModel, &'static str),
    /// 切片 7：`pdf` 种类。
    pub(crate) pdf: (CostModel, &'static str),
}

impl Models {
    /// 随包初值的四个模型（还没有拟合）。
    pub(crate) fn builtin() -> Self {
        Self {
            text: (builtin_for(WorkerKind::Text), "builtin"),
            container: (builtin_for(WorkerKind::Container), "builtin"),
            image: (builtin_for(WorkerKind::Image), "builtin"),
            pdf: (builtin_for(WorkerKind::Pdf), "builtin"),
        }
    }

    /// 拟合本项目的四个模型。只读。
    pub(crate) fn fit(view: &Query<'_>, doc_meta: DocMetaOf<'_>) -> Result<Self, SqlError> {
        Ok(Self {
            text: model_for(view, WorkerKind::Text, &mut *doc_meta)?,
            container: model_for(view, WorkerKind::Container, &mut *doc_meta)?,
            image: model_for(view, WorkerKind::Image, &mut *doc_meta)?,
            pdf: model_for(view, WorkerKind::Pdf, doc_meta)?,
        })
    }

    /// 一份文档的预计耗时（毫秒）。容器类、`image` 与 `pdf` 之外的种类都按 `text` 的模型算。
    pub(crate) fn millis_for(&self, meta: DocMeta) -> u64 {
        if meta.pdf {
            self.pdf.0.millis_for(meta.bytes)
        } else if meta.container {
            self.container.0.millis_for(meta.bytes)
        } else if meta.image {
            self.image.0.millis_for(meta.bytes)
        } else {
            self.text.0.millis_for(meta.bytes)
        }
    }

    /// 依据：`text` 与 `container` 两个种类都是样本拟合才是 `measured`，否则是 `builtin`。`image` 与 `pdf` 不参与判定：很多项目
    /// 没有或很少有图片与 PDF，它们的样本攒不够不应让整体依据退回 `builtin`（没有样本时用随包初值，宁可多估）。
    pub(crate) fn basis(&self) -> &'static str {
        if self.text.1 == "measured" && self.container.1 == "measured" {
            "measured"
        } else {
            "builtin"
        }
    }
}

/// 一棵树里还排着的任务（`queued` 与 `held`，按 `root_task_id`；`None` 为本项目全部）的预计耗时：每个任务按文档的输入字节数
/// 与所属种类的模型算，除以 `workers`（实际的并发数，调用方按 `sandbox.workers` = 0 时的自动值折算后传入，至少 1）。
/// 任务数超过 [`EXACT_LIMIT`] 时只逐个算前那么多，按它们的平均值放大到全部。`long_trees` 由调用方填。只读。
pub(crate) fn estimate_tree(
    view: &Query<'_>,
    root_task_id: Option<&str>,
    workers: u32,
    confirm_minutes: u32,
    models: &Models,
    doc_meta: DocMetaOf<'_>,
) -> Result<Estimate, SqlError> {
    let (total, subjects) = jobs::pending_subjects(view, root_task_id, EXACT_LIMIT)?;
    let (mut millis, mut bytes, mut counted) = (0_u64, 0_u64, 0_u64);
    for subject in &subjects {
        if let Some(meta) = doc_meta(subject) {
            millis = millis.saturating_add(models.millis_for(meta));
            bytes = bytes.saturating_add(meta.bytes);
            counted += 1;
        }
    }
    if total > subjects.len() as u64 && counted > 0 {
        // 外推：已算部分每个任务的平均耗时与字节数，放大到全部任务。
        millis = ceil_div(millis, counted).saturating_mul(total);
        bytes = ceil_div(bytes, counted).saturating_mul(total);
    }
    let workers = u64::from(workers.max(1));
    let remaining_secs = ceil_div(ceil_div(millis, workers), 1000);
    Ok(Estimate {
        remaining_secs,
        confirm_minutes,
        basis: models.basis(),
        long_trees: 0,
        documents: total,
        bytes,
        millis,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(bytes: u64, millis: u64) -> Sample {
        Sample { bytes, millis }
    }

    /// 精确落在一条直线上的样本（固定开销 40 毫秒、每 MiB 100 毫秒）。
    fn line(count: usize) -> Vec<Sample> {
        (0..count)
            .map(|index| {
                let bytes = (index as u64 + 1) * 256 * 1024;
                sample(bytes, 40 + 100 * bytes / MIB)
            })
            .collect()
    }

    // REQ: ING-009（耗时模型的拟合：最小二乘；样本不足、斜率或截距为负、输入大小没有差别时退化；ADR-0036 D62 第 3 点）
    #[test]
    fn ing_009_fit_model_is_least_squares_and_degenerates_to_the_mean() {
        let model = fit_model(&line(30)).expect("样本够且不退化");
        assert_eq!(
            model,
            CostModel {
                per_doc_ms: 40,
                per_mib_ms: 100
            }
        );
        // 带噪声的样本：仍在真值附近（误差不到 5%）。
        let noisy: Vec<Sample> = line(40)
            .into_iter()
            .enumerate()
            .map(|(index, sample)| {
                let jitter = if index % 2 == 0 { 3 } else { u64::MAX - 2 };
                Sample {
                    millis: sample.millis.wrapping_add(jitter),
                    ..sample
                }
            })
            .collect();
        let model = fit_model(&noisy).expect("拟合");
        assert!((35..=45).contains(&model.per_doc_ms), "{model:?}");
        assert!((95..=105).contains(&model.per_mib_ms), "{model:?}");
        // 样本不足：没有模型。
        assert_eq!(fit_model(&line(MIN_SAMPLES - 1)), None);
        assert_eq!(fit_model(&[]), None);
        // 输入大小没有差别（都一样大）：斜率无从拟合。
        let same = vec![sample(1000, 50); MIN_SAMPLES];
        assert_eq!(fit_model(&same), None);
        // 斜率为负（越大的文件反而越快）：退化。
        let falling: Vec<Sample> = (0..MIN_SAMPLES)
            .map(|index| sample((index as u64 + 1) * MIB, 1000 - 10 * index as u64))
            .collect();
        assert_eq!(fit_model(&falling), None);
        // 截距为负（小文件几乎没有开销、大文件慢得多）：退化，宁可多估。
        let negative_intercept: Vec<Sample> = (0..MIN_SAMPLES)
            .map(|index| sample((index as u64 + 1) * MIB, 500 * index as u64))
            .collect();
        assert_eq!(fit_model(&negative_intercept), None);
    }

    // REQ: ING-009（随包初值：两种类都有正的固定开销与每 MiB 耗时，宁可多估；取值来自 2026-12-04 Linux 测试机的实测）
    #[test]
    fn ing_009_builtin_models_are_positive_and_conservative() {
        for model in [builtin::TEXT, builtin::CONTAINER] {
            assert!(model.per_doc_ms > 0, "{model:?}");
            assert!(model.per_mib_ms > 0, "{model:?}");
            // 固定开销之下，每 MiB 的耗时按比例计（向上取整到毫秒）：半个 MiB 是它的一半向上取整，1 MiB 正好是它。
            assert_eq!(model.millis_for(0), model.per_doc_ms);
            assert_eq!(
                model.millis_for(MIB / 2),
                model.per_doc_ms + model.per_mib_ms.div_ceil(2)
            );
            assert_eq!(model.millis_for(MIB), model.per_doc_ms + model.per_mib_ms);
            // 不溢出：输入大到上限时每 MiB 的耗时乘以 MiB 数，再加固定开销。
            assert_eq!(
                model.millis_for(u64::MAX),
                model
                    .per_doc_ms
                    .saturating_add(model.per_mib_ms.saturating_mul(1 << 44))
            );
            assert!(model.millis_for(u64::MAX) > model.millis_for(MIB));
        }
        // 容器类展开要解压、加密写入子文件，不比文本类快。
        const {
            assert!(builtin::CONTAINER.per_doc_ms >= builtin::TEXT.per_doc_ms);
            assert!(builtin::CONTAINER.per_mib_ms >= builtin::TEXT.per_mib_ms);
        }
        assert_eq!(builtin_for(WorkerKind::Container), builtin::CONTAINER);
        assert_eq!(builtin_for(WorkerKind::Text), builtin::TEXT);
    }

    // REQ: ING-009（`millis_for` 每 MiB 耗时为 0 时只有固定开销；饱和；小文件只按实际大小计）
    #[test]
    fn ing_009_millis_for_handles_a_zero_rate_and_saturates() {
        let model = CostModel {
            per_doc_ms: 10,
            per_mib_ms: 0,
        };
        assert_eq!(model.millis_for(u64::MAX), 10);
        let huge = CostModel {
            per_doc_ms: u64::MAX,
            per_mib_ms: u64::MAX,
        };
        assert_eq!(huge.millis_for(1), u64::MAX);
        assert_eq!(huge.millis_for(u64::MAX), u64::MAX);
        // 1 KiB 的文件只多算千分之一个 MiB 的耗时（向上取整到 1 毫秒）。
        let model = CostModel {
            per_doc_ms: 40,
            per_mib_ms: 1000,
        };
        assert_eq!(model.millis_for(1024), 41);
        assert_eq!(model.millis_for(1), 41);
        assert_eq!(model.millis_for(0), 40);
    }
}
