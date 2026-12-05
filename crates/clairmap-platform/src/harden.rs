//! 进程加固（crypto.md 第 8 节、SEC-008）：崩溃转储不得包含进程内存中的明文。
//!
//! - Windows：`SetErrorMode`（核心措施，对结构化异常与快速失败都有效）+ `WerSetFlags`
//!   + 终止型未处理异常过滤器；不使用 `WerAddExcludedApplication`（写注册表、持久改系统配置）。
//! - Linux：`prctl(PR_SET_DUMPABLE, 0)` + `RLIMIT_CORE = 0`。
//! - macOS：`RLIMIT_CORE = 0`。
//!
//! 约定（ADR-0026 第 6 条）：每个可执行文件（CLI、沙箱 worker、GUI 后端）在 `main` 第一行、
//! 读取任何密钥之前调用 [`harden_process`]；加载 PDFium、ONNX Runtime、SQLCipher 等可能自带崩溃处理的
//! 原生库之后再调用一次。函数幂等、不 panic、不写日志，失败只记入报告，由 [`verify_process_hardening`]
//! 在 `doctor` 中读回。
//!
//! 子进程注意：Windows 的错误模式会被子进程继承，启动用户外部程序（PRV-006）必须带
//! `CREATE_DEFAULT_ERROR_MODE`；Linux 的 dumpable 在 `execve` 后重置，每个可执行文件各自调用。

use crate::finding::Finding;

/// 加固级别。生产代码只用 [`harden_process`]（= `Full`）；其余级别只在崩溃实验里用来隔离各措施的效果。
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// 只关 WER 界面，其余保持系统默认（实验基线，WER 仍会工作）。
    Baseline,
    /// 基线 + SetErrorMode(SEM_NOGPFAULTERRORBOX…)。
    ErrorMode,
    /// 基线 + 未处理异常过滤器直接终止进程。
    Filter,
    /// 全部措施。
    Full,
}

/// 一个步骤的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub name: &'static str,
    pub ok: bool,
    pub detail: String,
}

/// 加固结果。失败不应阻止程序运行（权限受限的环境里个别调用可能失败），由 `doctor` 报告。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HardenReport {
    pub steps: Vec<Step>,
}

impl HardenReport {
    /// 所有步骤都成功。
    pub fn all_ok(&self) -> bool {
        self.steps.iter().all(|step| step.ok)
    }

    /// 失败的步骤。
    pub fn failed(&self) -> impl Iterator<Item = &Step> {
        self.steps.iter().filter(|step| !step.ok)
    }
}

/// 加固当前进程。幂等，不 panic，不写日志。
pub fn harden_process() -> HardenReport {
    harden_at(Level::Full)
}

/// 按级别加固，只供崩溃实验使用。
#[doc(hidden)]
pub fn harden_at(level: Level) -> HardenReport {
    #[cfg(windows)]
    {
        HardenReport {
            steps: crate::win::harden(level),
        }
    }
    #[cfg(unix)]
    {
        // Unix 上没有“部分措施”的分级；非 Full 级别什么都不做，只为让实验里能与未加固的情形对比。
        if level != Level::Full {
            return HardenReport::default();
        }
        HardenReport {
            steps: crate::unix::harden(),
        }
    }
}

/// 读回当前进程状态，返回缺失的措施（供 `doctor` 与测试使用）。空表示全部到位。
pub fn verify_process_hardening() -> Vec<Finding> {
    #[cfg(windows)]
    {
        crate::win::verify()
    }
    #[cfg(unix)]
    {
        crate::unix::verify()
    }
}

/// 只读检测系统级的崩溃转储配置：Windows 的 HKLM WER LocalDumps（只有管理员能改）。
///
/// 进程内加固挡不住所有路径（快速失败类崩溃仍会拉起 WerFault），该配置存在时必须提示管理员。
/// 其他平台没有对应配置，返回空。读取失败（无权限等）不报告，避免误报。
pub fn check_crash_dump_config() -> Vec<Finding> {
    #[cfg(windows)]
    {
        crate::win::check_local_dumps()
    }
    #[cfg(unix)]
    {
        Vec::new()
    }
}
