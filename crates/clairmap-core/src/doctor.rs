//! `doctor` 自检（PLT-011）：只读，不创建、不修改任何文件，不迁移、不做启动恢复、不初始化，报告里不含任何秘密内容。
//!
//! 检查项：
//! - 密钥目录的位置与权限（`clairmap-platform` 的 `check_private_dir`，SEC-002）；密钥目录与数据目录在不能限制访问的位置上
//!   （FAT32、exFAT、NFS、SMB 等）时各给一条警告 `NO_ACL_SUPPORT`（ADR-0033 的补充，2026-12-02）；
//! - `master.key` 是否存在、是否是普通文件、是否为空（只看元数据）；
//! - 密钥目录与数据目录是否重合、是否位于云同步目录（PLT-007）；
//! - 进程加固是否到位、系统是否开启了转储（SEC-008，ADR-0026 第 5、6 条）；
//! - 状态检查（见 [`state`]）：主密钥能读且 `key_id` 一致、`client.json` 能解开、`global.db` 能打开、有无待执行的迁移、
//!   处于 `creating` / `deleting` 的项目、注册表里的项目缺少 `project.key` 或 `project.db`。
//!
//! - 沙箱（见 [`sandbox`]，docs/specs/sandbox.md 第 15.2 节）：预计等级与试启动等级、必备能力、WER 排除登记与机器级转储设置、
//!   `runtime` 子目录、白名单，Windows 上再做卷自检；只读，不补登记、不授权。
//!
//! - 本地 OCR（见 [`ocr`]）：模型、`image` 种类的试启动、配置标识；当前项目的 OCR 缓存统计在状态检查里（只读打开项目库，
//!   只取计数，ADR-0038 D89）。
//!
//! 模型服务连通性随对应模块落地后加入（PLT-011 的完整清单）。
//!
//! 每条发现带稳定编码、级别、说明与修复建议；平台层的编码见 `clairmap_platform::code`，本模块自己的编码见 [`codes`]。

mod extract;
pub(crate) mod ocr;
mod sandbox;
mod state;

use std::fs;
use std::path::Path;

use clairmap_contracts::config::SandboxConfig;
use clairmap_contracts::system::{
    DoctorFinding, DoctorReport, DoctorSummary, FileInfo, FindingLevel, LocationInfo,
    MinLevelSource,
};
use clairmap_platform::{Finding, Severity};

use crate::infra::crypto::keystore::KEY_IMPORT_PENDING_FILE;
use crate::paths::{Locations, ResolvedDir};
use crate::product;
use crate::runtime::{KeyDirScope, data_present, exists, unrestricted};

/// 本模块产生的发现编码，进入 `doctor` 的 JSON，改名等同于破坏性变更。
pub mod codes {
    /// 密钥目录与 master.key 都不存在，数据目录里也没有数据：尚未初始化（提示）。
    pub const NOT_INITIALIZED: &str = "NOT_INITIALIZED";
    /// 数据目录里已有数据，但找不到主密钥文件：没有它无法解密任何内容（错误）。
    pub const MASTER_KEY_LOST: &str = "MASTER_KEY_LOST";
    /// master.key 不是普通文件，或是空文件（错误）。
    pub const MASTER_KEY_INVALID: &str = "MASTER_KEY_INVALID";
    /// 无法检查密钥目录（系统调用失败，错误）。
    pub const KEY_DIR_UNREADABLE: &str = "KEY_DIR_UNREADABLE";
    /// master.key 存在，但读不出主密钥：格式错误、版本或保护方式不支持、`key_id` 与内容不一致、是符号链接（错误）。
    pub const MASTER_KEY_UNREADABLE: &str = "MASTER_KEY_UNREADABLE";
    /// client.json 无法使用：格式错误，或解不开设备私钥（主密钥不对、文件被改动，错误）。
    pub const CLIENT_RECORD_INVALID: &str = "CLIENT_RECORD_INVALID";
    /// 数据目录里已有数据，但找不到 client.json（错误）。
    pub const CLIENT_RECORD_MISSING: &str = "CLIENT_RECORD_MISSING";
    /// global.db 打不开：密钥不匹配或文件损坏，不区分原因（错误，完整性）。
    pub const GLOBAL_DB_INTEGRITY: &str = "GLOBAL_DB_INTEGRITY";
    /// global.db 无法读取：路径、权限、类别不符、引擎版本等（错误）。
    pub const GLOBAL_DB_UNREADABLE: &str = "GLOBAL_DB_UNREADABLE";
    /// 找不到 global.db，但数据目录里有项目目录：注册表已丢失（错误）。
    pub const GLOBAL_DB_MISSING: &str = "GLOBAL_DB_MISSING";
    /// global.db 里没有任何项目登记（空库或还没迁移），但数据目录里有项目目录：注册表被丢掉或被替换成了空库（错误）。
    pub const GLOBAL_DB_EMPTY: &str = "GLOBAL_DB_EMPTY";
    /// 数据目录里有一个项目目录，注册表里却没有它的登记：没人认领的孤儿目录（错误）。
    pub const PROJECT_ORPHAN_DIR: &str = "PROJECT_ORPHAN_DIR";
    /// 库由更新版本的程序写入：版本高于程序所知，或有不认识的模块（错误）。
    pub const DB_TOO_NEW: &str = "DB_TOO_NEW";
    /// 已应用的迁移与程序内嵌的内容不一致（错误）。
    pub const DB_MIGRATION_MISMATCH: &str = "DB_MIGRATION_MISMATCH";
    /// 有待执行的迁移（警告）：下次运行需要状态的命令时自动迁移。
    pub const MIGRATIONS_PENDING: &str = "MIGRATIONS_PENDING";
    /// 有项目处于 `creating`：创建没有完成（警告），启动恢复会回滚；回滚本身失败（目录被占用）时留着，下次运行再试。
    pub const PROJECT_CREATING: &str = "PROJECT_CREATING";
    /// 有项目处于 `deleting`：删除没有完成（警告），启动恢复会做完；删不掉（目录被占用）时留着，下次运行再试。
    pub const PROJECT_DELETING: &str = "PROJECT_DELETING";
    /// 项目处于本程序不认识的状态（警告）。
    pub const PROJECT_STATE_UNKNOWN: &str = "PROJECT_STATE_UNKNOWN";
    /// 注册表里的项目 ID 不是合法的 UUIDv7（错误）。
    pub const PROJECT_ID_INVALID: &str = "PROJECT_ID_INVALID";
    /// 注册表里的项目缺少 project.key（错误）。
    pub const PROJECT_KEY_MISSING: &str = "PROJECT_KEY_MISSING";
    /// 注册表里的项目缺少 project.db（错误）。
    pub const PROJECT_DB_MISSING: &str = "PROJECT_DB_MISSING";
    /// 项目库坏了：打不开（密钥不匹配或文件损坏，不区分原因）、有读不出的页、版本记录缺了或对不上（错误，完整性）。
    pub const PROJECT_DB_INTEGRITY: &str = "PROJECT_DB_INTEGRITY";
    /// 初始化只做了一部分（提示）：运行 `clairmap init` 补齐。
    pub const INIT_INCOMPLETE: &str = "INIT_INCOMPLETE";
    /// 密钥目录有错误级问题，没有读取主密钥，因此跳过了状态检查（提示）。
    pub const DEEP_CHECK_SKIPPED: &str = "DEEP_CHECK_SKIPPED";
    /// 有一条待补记的主密钥导入记录：下一个非只读命令会把它补记到全局审计链（提示，SEC-014）。
    pub const KEY_IMPORT_PENDING: &str = "KEY_IMPORT_PENDING";
    /// 待补记的导入记录属于另一把主密钥，或读不出：不会补记，也不会自动删除（警告，SEC-014）。
    pub const KEY_IMPORT_PENDING_MISMATCH: &str = "KEY_IMPORT_PENDING_MISMATCH";
    /// 有待补记的导入记录而没有 master.key：上次 key import 在安装主密钥之前中断了（警告，SEC-014）。
    pub const KEY_IMPORT_INTERRUPTED: &str = "KEY_IMPORT_INTERRUPTED";
    /// 有以 `CLAIRMAP_` 开头、本程序不认识的环境变量（警告）：多半是拼错的配置键，它不会生效（ARC-013）。
    pub const CONFIG_ENV_UNKNOWN: &str = "CONFIG_ENV_UNKNOWN";

    // —— 规则包与抽取（ADR-0039 D94 第 6 点、D96、D99 第 1 点；切片 8）——
    /// 导入的规则包在当前引擎下加载失败，装配时已跳过（警告；抽取照常进行）。
    pub const RULE_PACK_INVALID: &str = "RULE_PACK_INVALID";
    /// 导入的规则包没有有效的官方签名（提示；签名只说明来源，不影响使用）。
    pub const RULE_PACK_UNSIGNED: &str = "RULE_PACK_UNSIGNED";
    /// 有文档按旧规则集指纹抽取（警告；`extract run --stale` 重抽取）。
    pub const EXTRACT_STALE: &str = "EXTRACT_STALE";
    /// 项目库的 canon_v 或 ontology_revision 比程序新，抽取不可用（错误；其余功能照常）。
    pub const EXTRACT_META_NEWER: &str = "EXTRACT_META_NEWER";

    // —— 沙箱（docs/specs/sandbox.md 第 15.2 节；级别与条件见该节的表）——
    /// 预计等级（或试启动等级）、缺失项、生效的最低等级及其来源、判定依据（提示）。
    pub const SANDBOX_LEVEL: &str = "SANDBOX_LEVEL";
    /// 等级低于本平台在 M1 能达到的最高等级，但不低于最低等级（警告）。
    pub const SANDBOX_DEGRADED: &str = "SANDBOX_DEGRADED";
    /// 等级低于生效的最低等级：解析会被拒绝（错误）。
    pub const SANDBOX_BELOW_MINIMUM: &str = "SANDBOX_BELOW_MINIMUM";
    /// 等级低于 L2 的持续警示：L1 警告，L0 错误。
    pub const SANDBOX_BELOW_L2: &str = "SANDBOX_BELOW_L2";
    /// 某项必备能力拿不到，每项一条（错误）。
    pub const SANDBOX_REQUIRED_MISSING: &str = "SANDBOX_REQUIRED_MISSING";
    /// 存在不生效的环境变量 `CLAIRMAP_SANDBOX_MIN_LEVEL`（警告）。
    pub use clairmap_contracts::system::DATABASE_MEMORY_PROTECTION_CONFIG_UNREADABLE;
    pub const HIGH_THROUGHPUT_ENV: &str = "HIGH_THROUGHPUT_ENV";
    pub const SANDBOX_MIN_LEVEL_ENV: &str = "SANDBOX_MIN_LEVEL_ENV";
    /// worker 可执行文件或 `runtime` 子目录缺失（错误）。
    pub const SANDBOX_WORKER_MISSING: &str = "SANDBOX_WORKER_MISSING";
    /// Windows：`runtime` 子目录的授权不对（错误）。
    pub const SANDBOX_RUNTIME_ACL: &str = "SANDBOX_RUNTIME_ACL";
    /// 白名单与数据目录、密钥目录、项目目录互相包含，或路径上有链接（错误）。
    pub const SANDBOX_WHITELIST_OVERLAP: &str = "SANDBOX_WHITELIST_OVERLAP";
    /// Windows：当前用户缺少 worker 文件名的 WER 排除登记（错误；doctor 不补登记）。
    pub const SANDBOX_WER_EXCLUSION_MISSING: &str = "SANDBOX_WER_EXCLUSION_MISSING";
    /// Windows：登记了自动启动的事后调试器（错误）。
    pub const SANDBOX_POSTMORTEM_DEBUGGER: &str = "SANDBOX_POSTMORTEM_DEBUGGER";
    /// Windows：存在 WER 的组策略键（警告，只报告）。
    pub const SANDBOX_WER_POLICY: &str = "SANDBOX_WER_POLICY";
    /// Windows：另插着的、沙箱挡不住的卷，每卷一条（警告，解析照常）。
    pub const SANDBOX_NOACL_VOLUME: &str = "SANDBOX_NOACL_VOLUME";
    /// Windows：产品自己的位置在沙箱挡不住的卷上，每处一条（警告；文件解析不可用，doctor 不因它失败）。
    pub const SANDBOX_LOCATION_NOACL: &str = "SANDBOX_LOCATION_NOACL";
    /// Windows：网络自检“依赖过滤平台”（提示）。
    pub const SANDBOX_NET_FILTER: &str = "SANDBOX_NET_FILTER";
    /// Windows：要检查的根目录超过 256 项，超出的部分没有检查（提示）。
    pub const SANDBOX_VOLUME_LIST_TRUNCATED: &str = "SANDBOX_VOLUME_LIST_TRUNCATED";
    /// 本地 OCR 的综合状态与配置标识（提示；PRS-009、ADR-0037）。
    pub const OCR_STATUS: &str = "OCR_STATUS";
    /// 本地 OCR 的模型文件缺失（警告：图片照常解析，不识别文字）。
    pub const OCR_MODEL_MISSING: &str = "OCR_MODEL_MISSING";
    /// 本地 OCR 的模型文件读不出或哈希不符（警告：worker 不加载它）。
    pub const OCR_MODEL_MISMATCH: &str = "OCR_MODEL_MISMATCH";
    /// 沙箱自检通过，但 `image` 种类在沙箱里起不来（错误：图片解析失败）。
    pub const OCR_KIND_UNAVAILABLE: &str = "OCR_KIND_UNAVAILABLE";
    /// 沙箱自检通过，但 `pdf` 种类在沙箱里起不来（错误：PDF 解析失败；ADR-0038 D89 第 3 点）。
    pub const PDF_KIND_UNAVAILABLE: &str = "PDF_KIND_UNAVAILABLE";
    /// 当前项目的 OCR 缓存的项数、行数与字节数（提示；PRS-009、ADR-0038 D89）。缓存是空的不报。
    pub const OCR_CACHE: &str = "OCR_CACHE";
    /// 生效的规则集里有 YARA 规则，但 `yara` 种类的 worker 在沙箱里起不来（警告：文档不做 YARA 分类，抽取照常；ADR-0039 D92）。
    pub const YARA_ENGINE_UNAVAILABLE: &str = "YARA_ENGINE_UNAVAILABLE";
    /// 模型配置的出机提醒（LLM-002，ADR-0041 D107）：自托管配置解析到公网地址（明文离开本机网络，建议 HTTPS）、在线服务在
    /// 假名化之前不处理项目数据。只是提醒，不影响使用。
    pub const LLM_CONFIG_NOTICE: &str = "LLM_CONFIG_NOTICE";
    /// 当前项目有升级后继续生效的来源未知旧词条（提示）。
    pub const MODEL_DICTIONARY_UNKNOWN_SOURCES: &str = "MODEL_DICTIONARY_UNKNOWN_SOURCES";
    pub const MODEL_DICTIONARY_UPGRADE_STOPPED: &str = "MODEL_DICTIONARY_UPGRADE_STOPPED";
    /// 已发布的迁移备份与它的回滚适用范围（提示）。
    pub const MIGRATION_BACKUP: &str = "MIGRATION_BACKUP";

    /// 全部编码，供测试检查唯一性与格式。
    #[cfg(test)]
    pub const ALL: &[&str] = &[
        NOT_INITIALIZED,
        MASTER_KEY_LOST,
        MASTER_KEY_INVALID,
        KEY_DIR_UNREADABLE,
        MASTER_KEY_UNREADABLE,
        CLIENT_RECORD_INVALID,
        CLIENT_RECORD_MISSING,
        GLOBAL_DB_INTEGRITY,
        GLOBAL_DB_UNREADABLE,
        GLOBAL_DB_MISSING,
        GLOBAL_DB_EMPTY,
        PROJECT_ORPHAN_DIR,
        DB_TOO_NEW,
        DB_MIGRATION_MISMATCH,
        MIGRATIONS_PENDING,
        PROJECT_CREATING,
        PROJECT_DELETING,
        PROJECT_STATE_UNKNOWN,
        PROJECT_ID_INVALID,
        PROJECT_KEY_MISSING,
        PROJECT_DB_MISSING,
        PROJECT_DB_INTEGRITY,
        INIT_INCOMPLETE,
        DEEP_CHECK_SKIPPED,
        KEY_IMPORT_PENDING,
        KEY_IMPORT_PENDING_MISMATCH,
        KEY_IMPORT_INTERRUPTED,
        CONFIG_ENV_UNKNOWN,
        SANDBOX_LEVEL,
        SANDBOX_DEGRADED,
        SANDBOX_BELOW_MINIMUM,
        SANDBOX_BELOW_L2,
        SANDBOX_REQUIRED_MISSING,
        SANDBOX_MIN_LEVEL_ENV,
        DATABASE_MEMORY_PROTECTION_CONFIG_UNREADABLE,
        HIGH_THROUGHPUT_ENV,
        SANDBOX_WORKER_MISSING,
        SANDBOX_RUNTIME_ACL,
        SANDBOX_WHITELIST_OVERLAP,
        SANDBOX_WER_EXCLUSION_MISSING,
        SANDBOX_POSTMORTEM_DEBUGGER,
        SANDBOX_WER_POLICY,
        SANDBOX_NOACL_VOLUME,
        SANDBOX_LOCATION_NOACL,
        SANDBOX_NET_FILTER,
        SANDBOX_VOLUME_LIST_TRUNCATED,
        OCR_STATUS,
        OCR_MODEL_MISSING,
        OCR_MODEL_MISMATCH,
        OCR_KIND_UNAVAILABLE,
        OCR_CACHE,
        LLM_CONFIG_NOTICE,
        MODEL_DICTIONARY_UNKNOWN_SOURCES,
        MODEL_DICTIONARY_UPGRADE_STOPPED,
        MIGRATION_BACKUP,
        PDF_KIND_UNAVAILABLE,
        RULE_PACK_INVALID,
        RULE_PACK_UNSIGNED,
        EXTRACT_STALE,
        EXTRACT_META_NEWER,
        YARA_ENGINE_UNAVAILABLE,
    ];
}

/// 对系统环境的探测。生产代码用 [`diagnose_system`]；测试注入假探针，使结果与本机环境无关。
pub(crate) struct SystemProbes<'a> {
    /// 密钥目录与数据目录的位置分析：重合、云同步（PLT-007）。
    pub locations: &'a dyn Fn(&Path, &Path) -> Vec<Finding>,
    /// 进程加固读回（SEC-008）。
    pub process_hardening: &'a dyn Fn() -> Vec<Finding>,
    /// 系统级崩溃转储配置（Windows 的 WER LocalDumps）。
    pub crash_dump_config: &'a dyn Fn() -> Vec<Finding>,
    /// 沙箱检查的探测（docs/specs/sandbox.md 第 15.2 节）；`None` 时不做沙箱检查（报告里没有 `sandbox`，也没有 `SANDBOX_*`
    /// 发现），只供只测其他检查项的测试使用。
    pub sandbox: Option<&'a sandbox::SandboxProbes<'a>>,
    /// 本地 OCR 检查的探测（PRS-009）；`None` 或没有做沙箱检查时不做（报告里没有 `ocr`，也没有 `OCR_*` 发现）。
    pub ocr: Option<&'a ocr::OcrProbes<'a>>,
    /// 逐页核对全局库与各项目库的文件。库越大越久，桌面一进设置页就自检，不做这一项。
    pub database_pages: bool,
}

/// 用真实环境做自检。`database_pages` 见 [`SystemProbes`]。
pub(crate) fn diagnose_system(locations: &Locations, database_pages: bool) -> DoctorReport {
    diagnose(
        locations,
        &SystemProbes {
            locations: &clairmap_platform::analyze_system_locations,
            process_hardening: &clairmap_platform::verify_process_hardening,
            crash_dump_config: &clairmap_platform::check_crash_dump_config,
            sandbox: Some(&sandbox::SandboxProbes {
                probe: &clairmap_platform::sandbox::probe,
                machine_dump: &clairmap_platform::sandbox::machine_dump_config,
                wer_exclusions: &clairmap_platform::sandbox::wer_exclusion_status,
                install_dirs: &crate::infra::sandbox::install_dirs,
                layout: &sandbox::worker_layout,
                runtime_acl: &sandbox::runtime_acl,
                whitelist: &sandbox::whitelist_issue,
                plan_roots: &crate::infra::sandbox::volumes::plan_roots,
                trial: &crate::infra::sandbox::trial_launch,
            }),
            ocr: Some(&ocr::OcrProbes {
                model_state: &ocr::model_state,
                kind_trial: &crate::infra::sandbox::trial_image_kind,
                pdf_trial: &crate::infra::sandbox::trial_pdf_kind,
            }),
            database_pages,
        },
    )
}

/// 沙箱检查用的配置：`sandbox.*` 只读全局配置文件（`min_level` 本来就只认它；其余键的环境变量层 `doctor` 拿不到，
/// 试启动的内存上限按文件或缺省值）。文件读不出时按缺省值，并在 `SANDBOX_LEVEL` 里说明。只读，不建文件。
///
/// 第四项是全局配置文件里的 `ocr.enabled`（OCR 检查用；文件读不出时按缺省值 `true`）。
fn sandbox_config(data_dir: &Path) -> (SandboxConfig, MinLevelSource, bool, bool) {
    match crate::config::load(data_dir) {
        Ok(loaded) => {
            let from_file = crate::config::find_key(crate::config::MIN_LEVEL_KEY)
                .is_ok_and(|info| loaded.is_set(info));
            (
                loaded.config.sandbox.clone(),
                if from_file {
                    MinLevelSource::File
                } else {
                    MinLevelSource::Default
                },
                false,
                loaded.config.ocr.enabled,
            )
        }
        Err(_) => (
            SandboxConfig::default(),
            MinLevelSource::Default,
            true,
            clairmap_contracts::config::OcrConfig::default().enabled,
        ),
    }
}

/// 自检。除读取文件元数据、沙箱的试启动与读 OCR 模型算哈希外不做任何 I/O。
pub(crate) fn diagnose(locations: &Locations, probes: &SystemProbes<'_>) -> DoctorReport {
    let key_dir = &locations.key_dir.path;
    let data_dir = &locations.data_dir.path;
    let master_key = locations.master_key_path();
    let mut findings: Vec<DoctorFinding> = Vec::new();

    // 1. 密钥目录的位置与权限（含其下每个文件，master.key 的权限在这里检查）。
    //    与数据目录重合时，数据目录里的条目不是密钥，不按密钥的要求检查（PLT-007 只警告重合，见下面的位置分析）。
    //    密钥目录在不能限制访问的位置上（FAT32、exFAT、NFS、SMB 等）：警告，不是错误（ADR-0033 的补充，2026-12-02）。
    //    还不存在时按最近的已存在上级预先判断，让用户在 init 之前就看到。
    let scope = KeyDirScope::new(locations);
    match clairmap_platform::check_private_dir_skipping(key_dir, &|entry| {
        scope.is_data_entry(entry)
    }) {
        Ok(report) => {
            findings.extend(report.findings.iter().map(convert));
            if let Some(access) = report.access
                && !access.is_enforced()
            {
                findings.push(DoctorFinding {
                    code: clairmap_platform::code::NO_ACL_SUPPORT.to_string(),
                    level: FindingLevel::Warning,
                    message: unrestricted::key_dir_message(key_dir, access, report.exists),
                    fix: Some(unrestricted::key_dir_fix()),
                    path: Some(display(key_dir)),
                });
            }
        }
        Err(error) => findings.push(DoctorFinding {
            code: codes::KEY_DIR_UNREADABLE.to_string(),
            level: FindingLevel::Error,
            message: format!("无法检查密钥目录 {}：{error}", key_dir.display()),
            fix: Some("确认路径正确且当前用户有权访问；也可用 --key-dir 指定其他位置".to_string()),
            path: Some(display(key_dir)),
        }),
    }

    // 密钥目录本身已有错误（如路径上是个文件）时，再提示“尚未初始化”只会误导。
    let key_dir_broken = findings
        .iter()
        .any(|finding| finding.level == FindingLevel::Error);

    // 2. master.key：只看元数据。
    let key_state = master_key_state(&master_key);
    let has_data = data_present(data_dir);
    match key_state {
        MasterKeyState::Present => {}
        MasterKeyState::Missing if has_data => findings.push(DoctorFinding {
            code: codes::MASTER_KEY_LOST.to_string(),
            level: FindingLevel::Error,
            message: format!(
                "数据目录 {} 已有数据，但找不到主密钥文件 {}；没有它无法解密任何内容",
                data_dir.display(),
                master_key.display()
            ),
            fix: Some(format!(
                "用 clairmap key import 导入备份的主密钥文件（安装到 {}，导入前会核对它解得开这里的数据）；\
                 或用 --key-dir 指向存放它的密钥目录。没有备份时数据无法恢复",
                master_key.display()
            )),
            path: Some(display(&master_key)),
        }),
        MasterKeyState::Missing if key_dir_broken => {}
        // 有待补记的导入记录而没有 master.key：上次导入在安装主密钥之前中断了，init 不会新建主密钥。
        MasterKeyState::Missing if exists(&key_dir.join(KEY_IMPORT_PENDING_FILE)) => {
            findings.push(DoctorFinding {
                code: codes::KEY_IMPORT_INTERRUPTED.to_string(),
                level: FindingLevel::Warning,
                message: format!(
                    "密钥目录里有一条主密钥导入的待补记标记，却没有 master.key：上次 clairmap key import 很可能在安装主密钥之前中断了（{}）",
                    key_dir.join(KEY_IMPORT_PENDING_FILE).display()
                ),
                fix: Some(
                    "重新运行 clairmap key import 导入同一个文件即可完成；确认放弃那次导入时，移走这个标记文件再运行 clairmap init"
                        .to_string(),
                ),
                path: Some(display(&key_dir.join(KEY_IMPORT_PENDING_FILE))),
            });
        }
        MasterKeyState::Missing => findings.push(DoctorFinding {
            code: codes::NOT_INITIALIZED.to_string(),
            level: FindingLevel::Info,
            message: "尚未初始化：没有主密钥文件，数据目录里也没有数据".to_string(),
            fix: Some(
                "运行 clairmap init 生成主密钥与客户端 ID；首次运行需要数据的命令（如 clairmap client info）时也会自动完成；doctor 这类只读的诊断命令不会自动初始化"
                    .to_string(),
            ),
            path: Some(display(&master_key)),
        }),
        MasterKeyState::Invalid(reason) => findings.push(DoctorFinding {
            code: codes::MASTER_KEY_INVALID.to_string(),
            level: FindingLevel::Error,
            message: format!("主密钥文件 {} {reason}", master_key.display()),
            fix: Some(unusable_master_key_fix(&master_key, has_data)),
            path: Some(display(&master_key)),
        }),
    }

    // 2.5 状态检查：主密钥能读、client.json 能解开、global.db 能打开、迁移、项目、当前项目的 OCR 缓存统计（只读）。
    let mut ocr_cache = None;
    // 生效的规则集里有没有 YARA 规则（第 7 步据此决定要不要试启动 `yara` 种类）。
    let mut yara_rules = false;
    let mut master = None;
    if matches!(key_state, MasterKeyState::Present) {
        let key_dir_has_errors = findings
            .iter()
            .any(|finding| finding.level == FindingLevel::Error);
        master = state::check(
            locations,
            key_dir_has_errors,
            probes.database_pages,
            &mut findings,
            &mut ocr_cache,
        );
        // 2.6 规则包与抽取（ADR-0039 D99 第 1 点）：只读打开全局库与当前项目库；读不出来静默跳过（上面已报原因）。
        if !key_dir_has_errors {
            yara_rules = extract::check(locations, &mut findings);
        }
    }
    state::check_migration_backups(data_dir, master.as_ref(), &mut findings);
    drop(master);

    // 3. 位置分析：重合与云同步目录；数据目录在不能限制访问的位置上（警告：内容是加密的，但别人可以改动或删除）。
    findings.extend((probes.locations)(key_dir, data_dir).iter().map(convert));
    if let Ok(access) = clairmap_platform::access_control_at(data_dir)
        && !access.is_enforced()
    {
        findings.push(DoctorFinding {
            code: clairmap_platform::code::NO_ACL_SUPPORT.to_string(),
            level: FindingLevel::Warning,
            message: unrestricted::data_dir_message(data_dir, access, exists(data_dir)),
            fix: Some(unrestricted::data_dir_fix()),
            path: Some(display(data_dir)),
        });
    }

    // 4. 进程加固与系统转储配置。
    findings.extend((probes.process_hardening)().iter().map(convert));
    findings.extend((probes.crash_dump_config)().iter().map(convert));

    // 5. 沙箱（docs/specs/sandbox.md 第 15.2 节）：只读。
    let mut ocr_report = None;
    let sandbox = probes.sandbox.map(|sandbox_probes| {
        let (config, min_level_source, config_unreadable, ocr_enabled) = sandbox_config(data_dir);
        let (found, report) = sandbox::check(
            &sandbox::SandboxInput {
                data_dir,
                key_dir,
                config: &config,
                min_level_source,
                config_unreadable,
            },
            sandbox_probes,
        );
        findings.extend(found);
        // 6. 本地 OCR（PRS-009，ADR-0037）：模型、image 种类的试启动、配置标识。只在沙箱检查之后做（要用它的试启动结果）。
        if let Some(ocr_probes) = probes.ocr {
            let dirs = (sandbox_probes.install_dirs)().ok();
            let (found, ocr) = ocr::check(
                &ocr::OcrInput {
                    paths: dirs.as_ref().map(|dirs| dirs.paths(data_dir, key_dir)),
                    sandbox: &config,
                    enabled: ocr_enabled,
                    sandbox_trial_ok: report.trial.is_some(),
                },
                ocr_probes,
            );
            findings.extend(found);
            ocr_report = Some(ocr);
        }
        // 7. YARA 分类（ADR-0039 D92）：生效的规则集里有 YARA 规则时，试启动 `yara` 种类的 worker；起不来只影响分类。
        if yara_rules {
            extract::check_yara(
                data_dir,
                key_dir,
                &config,
                report.trial.is_some(),
                &mut findings,
            );
        }
        report
    });

    // 严重的在前；同级保持检查顺序。
    findings.sort_by_key(|finding| std::cmp::Reverse(finding.level));
    let summary = summarize(&findings);

    DoctorReport {
        product: product::CODE_NAME.to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        platform: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
        key_dir: location_info(&locations.key_dir),
        master_key: FileInfo {
            path: display(&master_key),
            exists: !matches!(key_state, MasterKeyState::Missing),
        },
        data_dir: location_info(&locations.data_dir),
        findings,
        summary,
        sandbox,
        ocr: ocr_report,
        ocr_cache,
        high_throughput: None,
        database_memory_protection: None,
    }
}

const MEMORY_PROTECTION_FALLBACK: &str = "配置文件读不出来，不知道你有没有打开数据库内存保护，这次先按打开运行，会慢一些。请改好配置文件，再重启。";
const MEMORY_PROTECTION_UNREADABLE: &str =
    "现在的配置文件读不出来。重启时要是还读不出，会按打开数据库内存保护运行。";
const MEMORY_PROTECTION_REPAIRED: &str =
    "这次启动时配置文件读不出来，先按打开数据库内存保护运行。现在读得出了，重启后按你的设置来。";

pub(crate) fn memory_protection_fallback_advice(
    data_dir: &Path,
) -> Option<clairmap_contracts::cli::CommandAdvice> {
    use crate::infra::db;
    if !db::memory_protection_fell_back() || db::memory_protection_active() != Some(true) {
        return None;
    }
    let message = if crate::config::load(data_dir).is_ok() {
        MEMORY_PROTECTION_REPAIRED
    } else {
        MEMORY_PROTECTION_FALLBACK
    };
    Some(clairmap_contracts::cli::CommandAdvice::new(
        codes::DATABASE_MEMORY_PROTECTION_CONFIG_UNREADABLE,
        message,
    ))
}

/// 设置值与本进程的实际状态，以及配置读不出来时该说的那一句。
pub(crate) fn memory_protection_status(
    data_dir: &Path,
) -> (
    clairmap_contracts::system::DoctorDatabaseMemoryProtection,
    Option<&'static str>,
) {
    use clairmap_contracts::system::{
        DoctorDatabaseMemoryProtection, DoctorMemoryProtectionSource,
    };

    use crate::infra::db;

    if db::memory_protection_active().is_none() {
        db::probe_memory_protection(data_dir);
    }
    let active = db::memory_protection_active();
    let (configured, source) = match crate::config::load(data_dir) {
        Ok(file) => match file.config.performance.database_memory_protection() {
            Some(on) => (Some(on), Some(DoctorMemoryProtectionSource::Global)),
            None => (Some(false), Some(DoctorMemoryProtectionSource::Default)),
        },
        Err(_) => (None, None),
    };
    // 只有重启会改变所选的策略时才说要重启：选了关而读回开的，重启也一样。
    let restart_required = configured.zip(active).map(|(configured, active)| {
        configured != active && db::memory_protection_requested() != Some(configured)
    });
    let fell_back = db::memory_protection_fell_back() && active == Some(true);
    let message = match (fell_back, configured.is_some()) {
        (true, false) => Some(MEMORY_PROTECTION_FALLBACK),
        (true, true) => Some(MEMORY_PROTECTION_REPAIRED),
        (false, false) => Some(MEMORY_PROTECTION_UNREADABLE),
        (false, true) => None,
    };
    (
        DoctorDatabaseMemoryProtection {
            configured,
            source,
            active,
            restart_required,
        },
        message,
    )
}

pub(crate) fn add_memory_protection(report: &mut DoctorReport, data_dir: &Path) {
    use clairmap_contracts::system::{DoctorHighThroughput, DoctorMemoryProtectionSource};

    let (state, message) = memory_protection_status(data_dir);
    report.database_memory_protection = Some(state);
    report.high_throughput = state.active.map(|active| DoctorHighThroughput {
        configured: state.configured == Some(false),
        source: match state.source {
            Some(DoctorMemoryProtectionSource::Global) => MinLevelSource::File,
            _ => MinLevelSource::Default,
        },
        active: !active,
    });
    if let Some(message) = message {
        report.findings.push(DoctorFinding {
            code: codes::DATABASE_MEMORY_PROTECTION_CONFIG_UNREADABLE.to_string(),
            level: FindingLevel::Warning,
            message: message.to_string(),
            fix: None,
            path: None,
        });
    }
}

/// 环境变量的检查（ARC-013、ADR-0033 第 6 节第 2 条）：以 `CLAIRMAP_` 开头、本程序不认识的变量各报一条警告。
/// 普通命令不管它们（不认识的变量不影响任何东西）；只看变量名，不读值。加入后重新排序并重算汇总。
pub(crate) fn add_env_findings(report: &mut DoctorReport, names: &[String]) {
    use crate::config::{EnvVarStatus, classify_env_var};
    // 大小写规则与读取时一致（`config::env_names_equal`）：Windows 上 CLAIRMAP_Import_On_Duplicate 确实生效，不报；
    // 其他平台上大小写不对的变量不生效，照报。
    // `CLAIRMAP_SANDBOX_MIN_LEVEL` 认识但按规定不生效（sandbox.md 第 5.5 节）：报 `SANDBOX_MIN_LEVEL_ENV`，不当作拼错的变量；只报一条。
    if names
        .iter()
        .any(|name| classify_env_var(name) == EnvVarStatus::MinLevelIgnored)
    {
        report.findings.push(DoctorFinding {
            code: codes::SANDBOX_MIN_LEVEL_ENV.to_string(),
            level: FindingLevel::Warning,
            message: crate::config::MIN_LEVEL_ENV_FINDING_MESSAGE.to_string(),
            fix: Some(crate::config::MIN_LEVEL_ENV_FINDING_FIX.to_string()),
            path: None,
        });
    }
    if let Some(message) = crate::config::ignored_memory_protection_env(names) {
        report.findings.push(DoctorFinding {
            code: codes::HIGH_THROUGHPUT_ENV.to_string(),
            level: FindingLevel::Warning,
            message,
            fix: Some("删除提示中列出的环境变量".to_string()),
            path: None,
        });
    }
    for name in names
        .iter()
        .filter(|name| classify_env_var(name) == EnvVarStatus::Unknown)
    {
        report.findings.push(DoctorFinding {
            code: codes::CONFIG_ENV_UNKNOWN.to_string(),
            level: FindingLevel::Warning,
            message: format!(
                "环境变量 {} 以 CLAIRMAP_ 开头（不区分大小写），但不是本程序认识的变量，不会生效",
                crate::text::safe_display(name)
            ),
            fix: Some(
                "检查拼写：配置键的变量名是 CLAIRMAP_ 加键名大写、点换成下划线（如 CLAIRMAP_IMPORT_ON_DUPLICATE；\
                 Windows 以外的系统区分大小写，要全部大写），clairmap config list --json 的 env_var 字段列出全部变量名；\
                 不需要就删除这个变量"
                    .to_string(),
            ),
            path: None,
        });
    }
    report
        .findings
        .sort_by_key(|finding| std::cmp::Reverse(finding.level));
    report.summary = summarize(&report.findings);
}

/// 主密钥文件存在但不可用（空文件、不是普通文件、读不出）时的修复建议。
///
/// 数据目录里没有依赖它的数据：很可能是上次创建被中断，没有备份可找，删除后重新运行 `clairmap init` 即可；
/// 已有数据：必须导入备份的主密钥（`key import`），新的主密钥解不开旧数据。
pub(crate) fn unusable_master_key_fix(master_key: &Path, has_data: bool) -> String {
    if has_data {
        format!(
            "先把 {} 移走保留，再用 clairmap key import 导入备份的主密钥文件（导入前会核对它解得开已有数据）；\
             不要手工编辑，也不要重新初始化：新的主密钥解不开已有的数据",
            master_key.display()
        )
    } else {
        format!(
            "数据目录里没有依赖它的数据，很可能是上次创建被中断：确认这把主密钥没有保护过别处的数据后，\
             删除 {} 并重新运行 clairmap init；若它保护过别处的数据，请改为把它移走保存，再用 clairmap key import 导入那份数据的主密钥备份",
            master_key.display()
        )
    }
}

/// 只给出 `key path` 需要的位置信息：不检查权限，不读文件内容。
pub(crate) fn key_path_info(locations: &Locations) -> clairmap_contracts::system::KeyPathInfo {
    let master_key = locations.master_key_path();
    clairmap_contracts::system::KeyPathInfo {
        key_dir: location_info(&locations.key_dir),
        master_key: FileInfo {
            exists: exists(&master_key),
            path: display(&master_key),
        },
    }
}

enum MasterKeyState {
    Present,
    Missing,
    /// 存在但不可用，附原因（接在路径之后读，如“不是普通文件”）。
    Invalid(&'static str),
}

fn master_key_state(path: &Path) -> MasterKeyState {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            MasterKeyState::Invalid("是符号链接，主密钥文件必须是普通文件")
        }
        Ok(metadata) if !metadata.is_file() => MasterKeyState::Invalid("不是普通文件"),
        Ok(metadata) if metadata.len() == 0 => MasterKeyState::Invalid("是空文件"),
        Ok(_) => MasterKeyState::Present,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => MasterKeyState::Missing,
        // 其他错误（权限、路径中间不是目录等）：文件无法使用，按不可用报告。
        Err(_) => MasterKeyState::Invalid("无法访问"),
    }
}

fn location_info(dir: &ResolvedDir) -> LocationInfo {
    LocationInfo {
        path: display(&dir.path),
        source: dir.source,
        exists: exists(&dir.path),
    }
}

fn display(path: &Path) -> String {
    path.display().to_string()
}

fn summarize(findings: &[DoctorFinding]) -> DoctorSummary {
    let count = |level| {
        u32::try_from(
            findings
                .iter()
                .filter(|finding| finding.level == level)
                .count(),
        )
        .unwrap_or(u32::MAX)
    };
    DoctorSummary {
        errors: count(FindingLevel::Error),
        warnings: count(FindingLevel::Warning),
        infos: count(FindingLevel::Info),
    }
}

/// 平台层发现转为契约里的发现项。平台层个别发现没有修复建议，这里补一条通用的（PLT-011）。
fn convert(finding: &Finding) -> DoctorFinding {
    DoctorFinding {
        code: finding.code.to_string(),
        level: match finding.severity {
            Severity::Warning => FindingLevel::Warning,
            Severity::Error => FindingLevel::Error,
        },
        message: finding.message.clone(),
        fix: Some(
            finding
                .fix
                .clone()
                .unwrap_or_else(|| fallback_fix(finding.code).to_string()),
        ),
        path: finding.path.as_deref().map(display),
    }
}

fn fallback_fix(code: &str) -> &'static str {
    if code.starts_with("HARDEN_") || code == clairmap_platform::code::WER_LOCAL_DUMPS {
        "重新运行 clairmap；仍未生效时请反馈，并附上本条编码（见 ADR-0026 第 5、6 条）"
    } else {
        "按说明处理；不要删除密钥目录，master.key 丢失后数据无法恢复。密钥目录的要求见 docs/specs/crypto.md 第 4 节"
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::ffi::OsString;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    use clairmap_contracts::system::PathSource;
    use clairmap_platform::code as platform_code;

    use super::*;
    use crate::infra::crypto::keystore::{create_client, create_master_key};
    use crate::infra::db::{Db, DbKind, OpenOptions, ReadOnlyDb};
    use crate::modules::audit::SqlAuditor;
    use crate::modules::project::{self, ProjectState};
    use crate::runtime::test_support::{Env, is_tolerated_owner_warning, loosen_permissions};

    /// 每个测试一个独立的临时目录，结束时删除。
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let path = std::env::temp_dir().join(format!(
                "clairmap-doctor-{}-{tag}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&path).expect("创建临时目录");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn locations(key_dir: &Path, data_dir: &Path) -> Locations {
        Locations {
            key_dir: ResolvedDir {
                path: key_dir.to_path_buf(),
                source: PathSource::Argument,
            },
            data_dir: ResolvedDir {
                path: data_dir.to_path_buf(),
                source: PathSource::Default,
            },
        }
    }

    /// 什么都不报告的探针：隔离本机的云同步、加固状态。
    fn quiet() -> SystemProbes<'static> {
        SystemProbes {
            locations: &|_, _| Vec::new(),
            process_hardening: &Vec::new,
            crash_dump_config: &Vec::new,
            sandbox: None,
            ocr: None,
            database_pages: true,
        }
    }

    fn codes_of(report: &DoctorReport) -> Vec<&str> {
        report
            .findings
            .iter()
            .map(|finding| finding.code.as_str())
            .collect()
    }

    /// 建好一个权限正确、带真实 master.key 的密钥目录（数据目录里什么都没有）。
    fn healthy_key_dir(root: &Path) -> PathBuf {
        let key_dir = root.join("keys");
        drop(create_master_key(&key_dir).expect("创建主密钥"));
        key_dir
    }

    /// 已完整初始化的环境。
    fn initialized() -> Env {
        let env = Env::new();
        drop(env.init());
        env
    }

    fn finding<'a>(report: &'a DoctorReport, code: &str) -> &'a DoctorFinding {
        report
            .findings
            .iter()
            .find(|finding| finding.code == code)
            .unwrap_or_else(|| panic!("应有发现 {code}：{:?}", codes_of(report)))
    }

    type Files = std::collections::BTreeMap<String, Vec<u8>>;

    /// 目录下全部文件的内容（相对路径 → 字节），不含 SQLite 的 `-wal`、`-shm` 辅助文件与生命周期锁。
    fn snapshot(root: &Path) -> Files {
        fn walk(dir: &Path, root: &Path, out: &mut Files) {
            for entry in fs::read_dir(dir).expect("读目录") {
                let path = entry.expect("目录项").path();
                if path.is_dir() {
                    walk(&path, root, out);
                    continue;
                }
                let name = path
                    .file_name()
                    .expect("文件名")
                    .to_string_lossy()
                    .into_owned();
                if name.ends_with("-wal") || name.ends_with("-shm") || name == ".lifecycle.lock" {
                    continue;
                }
                let relative = path
                    .strip_prefix(root)
                    .expect("相对路径")
                    .display()
                    .to_string();
                out.insert(relative, fs::read(&path).expect("读文件"));
            }
        }
        let mut out = Files::new();
        walk(root, root, &mut out);
        out
    }

    #[test]
    fn plt_011_codes_are_unique_screaming_snake_case() {
        let mut seen = HashSet::new();
        for code in codes::ALL {
            assert!(seen.insert(*code), "编码重复：{code}");
            // 全大写蛇形：大写字母开头，其后大写字母、数字与下划线（`SANDBOX_BELOW_L2` 带数字）。
            assert!(
                code.starts_with(|c: char| c.is_ascii_uppercase())
                    && code
                        .chars()
                        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'),
                "编码格式不符：{code}"
            );
            assert!(
                !clairmap_platform::code::ALL.contains(code),
                "与平台层编码冲突：{code}"
            );
        }
    }

    #[test]
    fn plt_011_fresh_environment_is_info_only_and_has_no_errors() {
        let temp = TempDir::new("fresh");
        let locations = locations(&temp.path().join("keys"), &temp.path().join("data"));
        let report = diagnose(&locations, &quiet());
        assert_eq!(codes_of(&report), [codes::NOT_INITIALIZED]);
        assert_eq!(report.summary.errors, 0);
        assert_eq!(report.summary.infos, 1);
        let finding = &report.findings[0];
        assert_eq!(finding.level, FindingLevel::Info);
        assert!(
            finding
                .fix
                .as_deref()
                .is_some_and(|fix| fix.contains("clairmap init")),
            "首次运行应提示 init：{finding:?}"
        );
        assert!(!report.key_dir.exists && !report.data_dir.exists && !report.master_key.exists);
        assert_eq!(report.key_dir.source, PathSource::Argument);
        assert_eq!(report.data_dir.source, PathSource::Default);
        assert!(report.master_key.path.ends_with("master.key"));
        assert!(!temp.path().join("keys").exists(), "doctor 不得创建目录");
    }

    #[test]
    fn plt_011_key_dir_that_is_a_file_is_an_error_without_a_misleading_init_hint() {
        let temp = TempDir::new("file-as-dir");
        let not_a_dir = temp.path().join("keys");
        fs::write(&not_a_dir, b"x").expect("写入");
        let report = diagnose(&locations(&not_a_dir, &temp.path().join("data")), &quiet());
        assert!(
            codes_of(&report).contains(&platform_code::NOT_A_DIRECTORY),
            "{report:?}"
        );
        assert!(
            !codes_of(&report).contains(&codes::NOT_INITIALIZED),
            "{report:?}"
        );
        assert!(report.summary.errors >= 1);
        assert!(report.findings.iter().all(|finding| finding.fix.is_some()));
    }

    /// 已初始化的密钥目录在不能限制访问的位置上（ADR-0033 的补充，2026-12-02）：只有一条警告级 `NO_ACL_SUPPORT`，没有错误，
    /// 状态检查照常进行；权限不检查（那里的权限说明不了谁能访问），所以放宽过的 master.key 也不报 `MODE_TOO_OPEN` 之类。
    /// “确知没有”与“无法确认”说法不同。
    // REQ: SEC-002
    #[test]
    fn sec_002_an_initialized_key_dir_without_access_control_is_a_warning_not_an_error() {
        let env = initialized();
        loosen_permissions(&env.master_key_path());
        for (control, says, never) in [
            (
                clairmap_platform::AccessControl::Absent("vfat / msdos"),
                "没有访问控制",
                "无法确认",
            ),
            (
                clairmap_platform::AccessControl::Unverifiable("nfs"),
                "无法确认",
                "没有访问控制",
            ),
        ] {
            let _forced =
                clairmap_platform::volume::test_hooks::force_under(&env.key_dir(), control);
            let report = diagnose(&env.locations(), &quiet());
            assert_eq!(
                codes_of(&report),
                [platform_code::NO_ACL_SUPPORT],
                "{:?}",
                report.findings
            );
            assert_eq!(report.summary.errors, 0);
            assert_eq!(report.summary.warnings, 1);
            let found = &report.findings[0];
            assert_eq!(found.level, FindingLevel::Warning);
            assert_eq!(
                found.path.as_deref(),
                Some(display(&env.key_dir()).as_str())
            );
            assert!(
                found.message.contains(&display(&env.key_dir()))
                    && found.message.contains(says)
                    && !found.message.contains(never)
                    && found.message.contains("master.key"),
                "{}",
                found.message
            );
            assert!(
                found
                    .fix
                    .as_deref()
                    .is_some_and(|fix| fix.contains("--key-dir") && fix.contains("clairmap init")),
                "{found:?}"
            );
        }
    }

    /// 数据目录在不能限制访问的位置上：一条警告级 `NO_ACL_SUPPORT`，文字针对数据目录（内容是加密的，但别人可以改动或删除）。
    // REQ: PLT-007
    #[test]
    fn plt_007_a_data_dir_without_access_control_is_a_warning_about_changes_by_others() {
        let env = initialized();
        let _forced = clairmap_platform::volume::test_hooks::force_under(
            &env.data_dir(),
            clairmap_platform::AccessControl::Absent("exfat"),
        );
        let report = diagnose(&env.locations(), &quiet());
        assert_eq!(
            codes_of(&report),
            [platform_code::NO_ACL_SUPPORT],
            "{:?}",
            report.findings
        );
        assert_eq!(report.summary.errors, 0);
        let found = &report.findings[0];
        assert_eq!(found.level, FindingLevel::Warning);
        assert_eq!(
            found.path.as_deref(),
            Some(display(&env.data_dir()).as_str())
        );
        assert!(
            found.message.contains("数据目录")
                && found.message.contains("加密")
                && found.message.contains("改动或删除"),
            "{}",
            found.message
        );
        assert!(
            found
                .fix
                .as_deref()
                .is_some_and(|fix| fix.contains("--data-dir")),
            "{found:?}"
        );
    }

    /// 两个目录都还不存在：按最近的已存在上级预先判断，各给一条警告（说明还没有建立），再加尚未初始化的提示；没有错误。
    // REQ: SEC-002
    #[test]
    fn sec_002_missing_dirs_without_access_control_are_warned_about_before_init() {
        let temp = TempDir::new("unrestricted-fresh");
        let locations = locations(&temp.path().join("keys"), &temp.path().join("data"));
        let _forced = clairmap_platform::volume::test_hooks::force_under(
            temp.path(),
            clairmap_platform::AccessControl::Absent("vfat / msdos"),
        );
        let report = diagnose(&locations, &quiet());
        assert_eq!(
            codes_of(&report),
            [
                platform_code::NO_ACL_SUPPORT,
                platform_code::NO_ACL_SUPPORT,
                codes::NOT_INITIALIZED
            ],
            "{:?}",
            report.findings
        );
        assert_eq!(report.summary.errors, 0);
        for finding in &report.findings[..2] {
            assert_eq!(finding.level, FindingLevel::Warning);
            assert!(
                finding.message.contains("还没有建立"),
                "{}",
                finding.message
            );
        }
        assert!(report.findings[0].message.starts_with("密钥目录"));
        assert!(report.findings[1].message.starts_with("数据目录"));
        assert!(!temp.path().join("keys").exists() && !temp.path().join("data").exists());
    }

    #[test]
    fn plt_011_initialized_environment_has_no_findings() {
        let env = initialized();
        let report = diagnose(&env.locations(), &quiet());
        assert!(report.findings.is_empty(), "{:?}", report.findings);
        assert!(report.key_dir.exists && report.master_key.exists && report.data_dir.exists);
        assert_eq!(report.summary, DoctorSummary::default());
    }

    #[test]
    fn sec_002_data_without_master_key_is_an_error_with_a_fix() {
        let temp = TempDir::new("lost");
        let key_dir = temp.path().join("keys");
        clairmap_platform::ensure_private_dir(&key_dir).expect("创建私有目录");
        let data_dir = temp.path().join("data");
        fs::create_dir_all(&data_dir).expect("创建数据目录");
        fs::write(data_dir.join("global.db"), b"x").expect("写入");
        let report = diagnose(&locations(&key_dir, &data_dir), &quiet());
        assert_eq!(codes_of(&report), [codes::MASTER_KEY_LOST]);
        assert_eq!(report.summary.errors, 1);
        // 修复建议引用 key import（SEC-014，ADR-0033 第 5 节第 6 条），并写出真实的安装位置。
        let fix = report.findings[0].fix.as_deref().expect("有修复建议");
        assert!(
            fix.contains(&key_dir.join("master.key").display().to_string())
                && fix.contains("备份")
                && fix.contains("clairmap key import"),
            "{fix}"
        );
    }

    /// 全部发现的说明与修复建议里，不得出现没有替换掉的占位符。
    fn assert_actionable(report: &DoctorReport) {
        for finding in &report.findings {
            let text = format!(
                "{} {}",
                finding.message,
                finding.fix.as_deref().unwrap_or("")
            );
            for bad in ["<路径>", "<文件>"] {
                assert!(!text.contains(bad), "{}：{text}", finding.code);
            }
        }
    }

    // REQ: PLT-011
    #[test]
    fn plt_011_fixes_never_point_at_commands_that_do_not_exist_or_leave_placeholders() {
        // 数据在、主密钥丢了 / 空文件 / 损坏。
        let env = initialized();
        let mut reports = Vec::new();
        let master = env.master_key_path();
        let saved = fs::read(&master).expect("读 master.key");
        fs::write(&master, b"").expect("清空");
        reports.push(diagnose(&env.locations(), &quiet()));
        fs::write(&master, br#"{"format":"clairmap-key-file","version":1}"#).expect("残缺");
        reports.push(diagnose(&env.locations(), &quiet()));
        fs::remove_file(&master).expect("删除");
        reports.push(diagnose(&env.locations(), &quiet()));
        // 权限被放宽：修复建议里是真实路径。
        fs::write(&master, &saved).expect("还原");
        let expected_code = loosen_permissions(&master);
        let loosened = diagnose(&env.locations(), &quiet());
        let found = finding(&loosened, expected_code);
        let fix = found.fix.as_deref().expect("有修复建议");
        assert!(fix.contains("clairmap init"), "{fix}");
        assert!(
            fix.contains(&env.key_dir().display().to_string()),
            "命令里是真实路径：{fix}"
        );
        reports.push(loosened);
        for report in &reports {
            assert!(report.summary.errors >= 1, "{:?}", report.findings);
            assert_actionable(report);
        }
    }

    // REQ: SEC-002
    #[test]
    fn sec_002_an_interrupted_master_key_is_told_apart_from_a_lost_one() {
        // 没有数据依赖它（上次创建被中断）：删除后重新运行 init；有数据：只能从备份恢复，不得建议删除。
        let temp = TempDir::new("interrupted");
        let key_dir = temp.path().join("keys");
        clairmap_platform::ensure_private_dir(&key_dir).expect("创建私有目录");
        let master = key_dir.join("master.key");
        // 先以私有权限建出文件（Windows 只授当前用户，Unix 0600），下面的 fs::write 是在已有文件上重写，不改变权限。
        // 直接用 fs::write 新建的话，Unix 上是 0644：权限检查报 MODE_TOO_OPEN，doctor 随即跳过深度检查，要测的发现就出不来。
        drop(clairmap_platform::create_private_file(&master).expect("创建私有文件"));
        let data_dir = temp.path().join("data");
        let truncated = br#"{"format":"clairmap-key-file","version":1,"key_id":"01"#;
        for (raw, code) in [
            (&b""[..], codes::MASTER_KEY_INVALID),
            (&truncated[..], codes::MASTER_KEY_UNREADABLE),
        ] {
            fs::write(&master, raw).expect("写入");
            let report = diagnose(&locations(&key_dir, &data_dir), &quiet());
            let found = finding(&report, code);
            assert_eq!(found.level, FindingLevel::Error);
            let fix = found.fix.as_deref().expect("有修复建议");
            assert!(
                fix.contains("删除")
                    && fix.contains("clairmap init")
                    && fix.contains(&master.display().to_string()),
                "{fix}"
            );
            assert_actionable(&report);

            // 同一个文件，但数据目录里有数据：不能建议删除。
            fs::create_dir_all(&data_dir).expect("建数据目录");
            fs::write(data_dir.join("global.db"), b"x").expect("写入");
            let report = diagnose(&locations(&key_dir, &data_dir), &quiet());
            let fix = finding(&report, code).fix.clone().expect("有修复建议");
            assert!(fix.contains("备份") && !fix.contains("删除 "), "{fix}");
            fs::remove_dir_all(&data_dir).expect("清理");
        }
    }

    // REQ: PLT-007
    #[test]
    fn plt_007_overlapping_dirs_after_init_report_only_the_overlap_warning() {
        // 重合时数据目录里的文件（数据库等）不是密钥，不按密钥的要求检查；doctor 只给重合警告，没有错误。
        let probes = SystemProbes {
            locations: &|key, data| {
                clairmap_platform::analyze_locations(
                    key,
                    data,
                    &clairmap_platform::Probes {
                        env: &|_: &str| None::<OsString>,
                        cloud_api: &|_: &Path| None,
                    },
                )
            },
            ..quiet()
        };
        let temp = TempDir::new("overlap-init");
        let both = temp.path().join("both");
        let nested_key = temp.path().join("k");
        for (key_dir, data_dir, code) in [
            (
                both.clone(),
                both.clone(),
                platform_code::KEY_DIR_SAME_AS_DATA_DIR,
            ),
            (
                nested_key.clone(),
                nested_key.join("data"),
                platform_code::DATA_DIR_IN_KEY_DIR,
            ),
            (
                temp.path().join("d").join("keys"),
                temp.path().join("d"),
                platform_code::KEY_DIR_IN_DATA_DIR,
            ),
        ] {
            let locations = locations(&key_dir, &data_dir);
            crate::runtime::open_for_init(&locations, clairmap_contracts::audit::Via::Cli)
                .expect("重合时初始化照常完成");
            let report = diagnose(&locations, &probes);
            assert_eq!(report.summary.errors, 0, "{:?}", report.findings);
            // 数据目录先由 std::fs 建出来，再被收紧成密钥目录：提升令牌下它的所有者是 Administrators，平台层按设计
            // 多报一条 ACL_OWNER_MISMATCH 警告。只在那种环境里容忍这一条，普通环境下照旧要求只有重合警告。
            let relevant: Vec<&DoctorFinding> = report
                .findings
                .iter()
                .filter(|finding| {
                    !is_tolerated_owner_warning(
                        &finding.code,
                        finding.level == FindingLevel::Warning,
                    )
                })
                .collect();
            let relevant_codes: Vec<&str> = relevant
                .iter()
                .map(|finding| finding.code.as_str())
                .collect();
            assert_eq!(relevant_codes, [code], "{:?}", report.findings);
            assert_eq!(relevant[0].level, FindingLevel::Warning);
            assert!(relevant[0].fix.is_some());
        }
    }

    #[test]
    fn sec_002_empty_or_non_regular_master_key_is_an_error() {
        let temp = TempDir::new("invalid");
        let key_dir = temp.path().join("keys");
        clairmap_platform::ensure_private_dir(&key_dir).expect("创建私有目录");
        // 空文件
        drop(clairmap_platform::create_private_file(&key_dir.join("master.key")).expect("创建"));
        let report = diagnose(&locations(&key_dir, &temp.path().join("data")), &quiet());
        assert!(
            codes_of(&report).contains(&codes::MASTER_KEY_INVALID),
            "{report:?}"
        );
        assert!(report.master_key.exists);

        // 目录冒充 master.key
        let other = TempDir::new("invalid-dir");
        let other_keys = other.path().join("keys");
        clairmap_platform::ensure_private_dir(&other_keys).expect("创建私有目录");
        clairmap_platform::create_private_dir(&other_keys.join("master.key")).expect("创建目录");
        let report = diagnose(
            &locations(&other_keys, &other.path().join("data")),
            &quiet(),
        );
        assert!(
            codes_of(&report).contains(&codes::MASTER_KEY_INVALID),
            "{report:?}"
        );
    }

    #[test]
    fn plt_007_overlapping_key_and_data_dirs_are_warned() {
        let temp = TempDir::new("overlap");
        let key_dir = healthy_key_dir(temp.path());
        // 用平台层真实的重合判断，云同步探针保持安静。
        let probes = SystemProbes {
            locations: &|key, data| {
                clairmap_platform::analyze_locations(
                    key,
                    data,
                    &clairmap_platform::Probes {
                        env: &|_: &str| None::<OsString>,
                        cloud_api: &|_: &Path| None,
                    },
                )
            },
            ..quiet()
        };
        let same = diagnose(&locations(&key_dir, &key_dir), &probes);
        assert!(
            codes_of(&same).contains(&platform_code::KEY_DIR_SAME_AS_DATA_DIR),
            "{same:?}"
        );
        let finding = same
            .findings
            .iter()
            .find(|finding| finding.code == platform_code::KEY_DIR_SAME_AS_DATA_DIR)
            .expect("有重合发现");
        assert_eq!(finding.level, FindingLevel::Warning);
        assert!(finding.fix.is_some(), "每个异常项附修复建议");
        assert_eq!(same.summary.errors, 0, "重合只是警告，不影响退出码");

        let inside = diagnose(&locations(&key_dir, temp.path()), &probes);
        assert!(
            codes_of(&inside).contains(&platform_code::DATA_DIR_IN_KEY_DIR)
                || codes_of(&inside).contains(&platform_code::KEY_DIR_IN_DATA_DIR),
            "{inside:?}"
        );
    }

    #[test]
    fn plt_007_cloud_sync_directories_are_warned() {
        let temp = TempDir::new("cloud");
        let key_dir = healthy_key_dir(temp.path());
        let probes = SystemProbes {
            locations: &|key, data| {
                clairmap_platform::analyze_locations(
                    key,
                    data,
                    &clairmap_platform::Probes {
                        env: &|_: &str| None::<OsString>,
                        // 假装系统云文件 API 把整个临时目录报告为同步根。
                        cloud_api: &|_: &Path| Some("TestCloud".to_string()),
                    },
                )
            },
            ..quiet()
        };
        let report = diagnose(&locations(&key_dir, &temp.path().join("data")), &probes);
        assert!(
            codes_of(&report).contains(&platform_code::CLOUD_SYNC_CONFIRMED),
            "{report:?}"
        );
        assert_eq!(report.summary.errors, 0);
        assert!(report.summary.warnings >= 1);
    }

    #[test]
    fn sec_008_hardening_findings_are_reported_as_errors_with_a_fix() {
        let temp = TempDir::new("harden");
        let key_dir = healthy_key_dir(temp.path());
        let probes = SystemProbes {
            process_hardening: &|| {
                vec![Finding::error(
                    platform_code::HARDEN_RLIMIT_CORE,
                    "RLIMIT_CORE 不为 0",
                )]
            },
            crash_dump_config: &|| {
                vec![Finding::warning(
                    platform_code::WER_LOCAL_DUMPS,
                    "已启用 LocalDumps",
                )]
            },
            ..quiet()
        };
        let report = diagnose(&locations(&key_dir, &temp.path().join("data")), &probes);
        assert_eq!(report.summary.errors, 1);
        assert_eq!(report.summary.warnings, 1);
        // 严重的在前。
        assert_eq!(report.findings[0].code, platform_code::HARDEN_RLIMIT_CORE);
        assert_eq!(report.findings[0].level, FindingLevel::Error);
        assert!(
            report.findings.iter().all(|finding| finding.fix.is_some()),
            "没有修复建议的平台发现应补通用建议：{:?}",
            report.findings
        );
    }

    #[test]
    fn plt_011_every_converted_finding_carries_a_fix() {
        for code in clairmap_platform::code::ALL {
            let converted = convert(&Finding::warning(code, "说明"));
            assert!(converted.fix.is_some(), "{code} 转换后没有修复建议");
        }
    }

    #[test]
    fn plt_011_real_probes_see_a_hardened_process() {
        // 与 CLI 的 main 一致：先加固，再自检。真实探针读回的状态不应再有加固类发现。
        clairmap_platform::harden_process();
        let temp = TempDir::new("real-harden");
        let key_dir = healthy_key_dir(temp.path());
        let report = diagnose_system(&locations(&key_dir, &temp.path().join("data")), true);
        let hardening: Vec<&str> = codes_of(&report)
            .into_iter()
            .filter(|code| code.starts_with("HARDEN_"))
            .collect();
        assert!(
            hardening.is_empty(),
            "加固后不应有加固类发现：{hardening:?}"
        );
    }

    #[test]
    fn plt_007_key_path_info_reports_locations_without_reading_the_key() {
        let temp = TempDir::new("keypath");
        let key_dir = healthy_key_dir(temp.path());
        let info = key_path_info(&locations(&key_dir, &temp.path().join("data")));
        assert!(info.key_dir.exists && info.master_key.exists);
        assert!(info.master_key.path.ends_with("master.key"));
        assert_eq!(info.key_dir.source, PathSource::Argument);

        let missing = key_path_info(&locations(
            &temp.path().join("none"),
            &temp.path().join("data"),
        ));
        assert!(!missing.key_dir.exists && !missing.master_key.exists);
    }

    #[test]
    fn plt_011_wrong_master_key_is_reported_as_integrity_errors_with_fixes() {
        let env = initialized();
        // 另一个密钥目录里的另一把主密钥：解不开 client.json，也打不开 global.db。
        let stranger = Env::new();
        drop(create_master_key(&stranger.key_dir()).expect("另一把主密钥"));
        let report = diagnose(&locations(&stranger.key_dir(), &env.data_dir()), &quiet());
        for code in [codes::CLIENT_RECORD_INVALID, codes::GLOBAL_DB_INTEGRITY] {
            let found = finding(&report, code);
            assert_eq!(found.level, FindingLevel::Error, "{code}");
            assert!(
                found
                    .fix
                    .as_deref()
                    .is_some_and(|fix| fix.contains("密钥目录")),
                "{code}"
            );
            assert!(found.path.is_some());
        }
        assert!(report.summary.errors >= 2);
        // 报告里没有任何密钥内容。
        let text = serde_json::to_string(&report).expect("序列化");
        let key_file: serde_json::Value =
            serde_json::from_slice(&stranger.master_key_bytes()).expect("JSON");
        assert!(!text.contains(key_file["master_key"].as_str().expect("字段")));
    }

    #[test]
    fn plt_011_unreadable_master_key_is_an_error_with_a_restore_hint() {
        let env = initialized();
        // 大小与权限都正常，内容却不是合法的密钥文件。
        fs::write(
            env.master_key_path(),
            br#"{"format":"clairmap-key-file","version":1}"#,
        )
        .expect("改写 master.key");
        let report = diagnose(&env.locations(), &quiet());
        let found = finding(&report, codes::MASTER_KEY_UNREADABLE);
        assert_eq!(found.level, FindingLevel::Error);
        assert!(found.fix.as_deref().is_some_and(|fix| fix.contains("备份")));
        // 读不了主密钥，后面的检查不再进行，也不会误报成 client.json 的问题。
        assert!(!codes_of(&report).contains(&codes::CLIENT_RECORD_INVALID));
    }

    #[test]
    fn plt_011_missing_client_record_next_to_data_is_an_error() {
        let env = initialized();
        fs::remove_file(env.data_dir().join("client.json")).expect("删除 client.json");
        let report = diagnose(&env.locations(), &quiet());
        let found = finding(&report, codes::CLIENT_RECORD_MISSING);
        assert_eq!(found.level, FindingLevel::Error);
        assert!(found.fix.is_some());
    }

    #[test]
    fn plt_011_half_initialized_environments_get_an_init_hint_not_an_error() {
        // 只有主密钥。
        let temp = TempDir::new("half-key");
        let key_dir = healthy_key_dir(temp.path());
        let report = diagnose(&locations(&key_dir, &temp.path().join("data")), &quiet());
        let hint = finding(&report, codes::INIT_INCOMPLETE);
        assert_eq!(hint.level, FindingLevel::Info);
        assert!(
            hint.fix
                .as_deref()
                .is_some_and(|fix| fix.contains("clairmap init"))
        );
        assert_eq!(report.summary.errors, 0, "{:?}", report.findings);

        // 主密钥与客户端记录，没有全局库。
        let env = Env::new();
        let master = create_master_key(&env.key_dir()).expect("主密钥");
        drop(create_client(&env.data_dir(), &master).expect("客户端记录"));
        let report = diagnose(&env.locations(), &quiet());
        assert_eq!(
            finding(&report, codes::INIT_INCOMPLETE).level,
            FindingLevel::Info
        );
        assert_eq!(report.summary.errors, 0, "{:?}", report.findings);
    }

    #[test]
    fn plt_011_missing_global_db_next_to_projects_is_an_error() {
        let env = initialized();
        for name in ["global.db", "global.db-wal", "global.db-shm"] {
            let _ = fs::remove_file(env.data_dir().join(name));
        }
        let report = diagnose(&env.locations(), &quiet());
        assert_eq!(
            finding(&report, codes::GLOBAL_DB_MISSING).level,
            FindingLevel::Error
        );
    }

    #[test]
    fn plt_011_an_empty_registry_next_to_project_directories_is_an_error() {
        // 全局库是空的（刚迁移、没有任何登记），projects 下却有项目目录：注册表丢失（RUN-05）。
        let env = initialized();
        for name in ["global.db", "global.db-wal", "global.db-shm"] {
            let _ = fs::remove_file(env.data_dir().join(name));
        }
        drop(env.open_parts());
        let report = diagnose(&env.locations(), &quiet());
        let found = finding(&report, codes::GLOBAL_DB_EMPTY);
        assert_eq!(found.level, FindingLevel::Error);
        assert!(found.message.contains('1'), "{}", found.message);
        let fix = found.fix.as_deref().expect("有修复建议");
        assert!(
            fix.contains("备份") && fix.contains("global.db-wal"),
            "{fix}"
        );
        assert!(
            !codes_of(&report).contains(&codes::PROJECT_ORPHAN_DIR),
            "空注册表只报一条，不逐个报孤儿：{:?}",
            report.findings
        );
        assert!(report.summary.errors >= 1);
    }

    #[test]
    fn plt_011_an_unmigrated_global_db_next_to_project_directories_is_an_error_not_just_a_pending_migration()
     {
        // 迁移版本为 0 的库（只拷了没带 -wal 的备份）：此前只报“待迁移”警告，而运行任意命令会触发静默重建。
        let env = Env::new();
        let master = create_master_key(&env.key_dir()).expect("主密钥");
        let client = create_client(&env.data_dir(), &master).expect("客户端记录");
        let old = Db::open(
            &env.data_dir().join("global.db"),
            &master.global_db_key(),
            OpenOptions::new(DbKind::Global, client.client_id()),
            std::sync::Arc::new(SqlAuditor::new()),
            &[crate::modules::audit::migrations(&DbKind::Global)],
        )
        .expect("建旧库");
        drop(old);
        let orphan = crate::infra::ids::uuid_v7().expect("ID");
        fs::create_dir_all(env.data_dir().join("projects").join(&orphan)).expect("项目目录");

        let report = diagnose(&env.locations(), &quiet());
        assert_eq!(
            finding(&report, codes::MIGRATIONS_PENDING).level,
            FindingLevel::Warning
        );
        assert_eq!(
            finding(&report, codes::GLOBAL_DB_EMPTY).level,
            FindingLevel::Error
        );
        assert!(report.summary.errors >= 1);
    }

    #[test]
    fn plt_011_a_project_directory_without_a_registry_row_is_an_error() {
        let env = initialized();
        let orphan = crate::infra::ids::uuid_v7().expect("ID");
        let orphan_dir = env.data_dir().join("projects").join(&orphan);
        fs::create_dir_all(&orphan_dir).expect("孤儿目录");
        // 名字不是项目 ID 的东西不算。
        fs::create_dir_all(env.data_dir().join("projects").join("not-an-id")).expect("杂项");
        let before = snapshot(&env.data_dir());

        let report = diagnose(&env.locations(), &quiet());
        let found = finding(&report, codes::PROJECT_ORPHAN_DIR);
        assert_eq!(found.level, FindingLevel::Error);
        assert!(found.message.contains(&orphan), "{}", found.message);
        assert_eq!(
            found.path.as_deref(),
            Some(orphan_dir.display().to_string().as_str())
        );
        assert!(
            found.fix.as_deref().is_some_and(|fix| fix.contains("备份")),
            "{:?}",
            found.fix
        );
        assert_eq!(
            report
                .findings
                .iter()
                .filter(|f| f.code == codes::PROJECT_ORPHAN_DIR)
                .count(),
            1
        );
        assert!(!codes_of(&report).contains(&codes::GLOBAL_DB_EMPTY));
        assert_eq!(snapshot(&env.data_dir()), before, "doctor 不改动任何文件");
    }

    #[test]
    fn plt_011_a_stuck_deletion_is_told_apart_by_whether_the_key_is_gone_and_never_loops_on_itself()
    {
        // 修复建议不能是“运行任意命令”这类会卡在同一处的循环：要说明占用的可能原因与手动处理的办法。
        let env = initialized();
        let (_, _, global) = env.open_parts();
        let id = project::find_default_project(&global)
            .expect("查询")
            .expect("有默认项目");
        project::set_state_for_tests(&global, &id, ProjectState::Deleting).expect("改状态");
        drop(global);
        let dir = env.data_dir().join("projects").join(&id);

        let report = diagnose(&env.locations(), &quiet());
        let found = finding(&report, codes::PROJECT_DELETING);
        assert!(found.message.contains("项目密钥还在"), "{}", found.message);
        let fix = found.fix.as_deref().expect("有修复建议");
        assert!(
            fix.contains("启动恢复")
                && fix.contains("占用")
                && fix.contains(&dir.display().to_string()),
            "{fix}"
        );
        assert!(!fix.contains("clairmap client info"), "{fix}");

        fs::remove_file(dir.join("project.key")).expect("模拟密钥已销毁");
        let report = diagnose(&env.locations(), &quiet());
        assert!(
            finding(&report, codes::PROJECT_DELETING)
                .message
                .contains("项目密钥已销毁")
        );
    }

    #[test]
    fn plt_011_corrupted_global_db_is_reported_as_an_integrity_error() {
        let env = initialized();
        fs::write(env.data_dir().join("global.db"), vec![0x5au8; 8192]).expect("损坏 global.db");
        let report = diagnose(&env.locations(), &quiet());
        let found = finding(&report, codes::GLOBAL_DB_INTEGRITY);
        assert_eq!(found.level, FindingLevel::Error);
        assert!(found.fix.as_deref().is_some_and(|fix| fix.contains("备份")));
        // 错误说明里没有文件内容。
        assert!(!found.message.contains("ZZZZ"));
    }

    #[test]
    fn plt_011_pending_migrations_are_reported_and_doctor_never_migrates() {
        // 一个只迁移到审计模块的旧库：缺 prj（与 llm）的迁移。
        let env = Env::new();
        let master = create_master_key(&env.key_dir()).expect("主密钥");
        let client = create_client(&env.data_dir(), &master).expect("客户端记录");
        let key = master.global_db_key();
        let old = Db::open(
            &env.data_dir().join("global.db"),
            &key,
            OpenOptions::new(DbKind::Global, client.client_id()),
            std::sync::Arc::new(SqlAuditor::new()),
            &[crate::modules::audit::migrations(&DbKind::Global)],
        )
        .expect("建旧库");
        drop(old);
        let before = snapshot(&env.data_dir());

        let report = diagnose(&env.locations(), &quiet());
        let found = finding(&report, codes::MIGRATIONS_PENDING);
        assert_eq!(found.level, FindingLevel::Warning);
        assert!(found.message.contains("prj"), "{}", found.message);
        assert!(
            found
                .fix
                .as_deref()
                .is_some_and(|fix| fix.contains("自动迁移"))
        );
        assert_eq!(report.summary.errors, 0, "{:?}", report.findings);

        // doctor 没有改动任何文件，库仍然停在旧版本。
        assert_eq!(snapshot(&env.data_dir()), before);
        let db = ReadOnlyDb::open(&env.data_dir().join("global.db"), &key, DbKind::Global)
            .expect("只读打开");
        let status = db
            .migration_status(&project::global_db_modules())
            .expect("迁移状况");
        // 缺 prj、ext 与 llm 三个模块的迁移（ext 是切片 8 加的；llm 是 M2 第一包加的，ADR-0041 D112）。
        let modules: Vec<&str> = status
            .pending
            .iter()
            .map(|item| item.module.as_str())
            .collect();
        assert_eq!(modules, ["prj", "ext", "llm"]);
        assert!(status.pending.iter().all(|item| item.db_version == 0));
    }

    #[test]
    fn plt_011_creating_and_deleting_projects_are_warned_but_never_recovered() {
        for (state, code) in [
            (ProjectState::Creating, codes::PROJECT_CREATING),
            (ProjectState::Deleting, codes::PROJECT_DELETING),
        ] {
            let env = initialized();
            let (_, _, global) = env.open_parts();
            let id = project::find_default_project(&global)
                .expect("查询")
                .expect("有默认项目");
            project::set_state_for_tests(&global, &id, state).expect("改状态");
            drop(global);
            let before = snapshot(&env.data_dir());

            let report = diagnose(&env.locations(), &quiet());
            let found = finding(&report, code);
            assert_eq!(found.level, FindingLevel::Warning);
            assert!(found.message.contains(&id));
            assert!(
                found
                    .fix
                    .as_deref()
                    .is_some_and(|fix| fix.contains("启动恢复"))
            );
            assert_eq!(report.summary.errors, 0, "{:?}", report.findings);

            // 没有恢复：项目目录与登记原样保留，库文件字节不变。
            assert_eq!(snapshot(&env.data_dir()), before);
            let (_, _, global) = env.open_parts();
            let entries = global
                .read(|view| Ok(project::registry_entries(view)?.unwrap_or_default()))
                .expect("读注册表");
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].state, state);
            assert!(
                env.data_dir()
                    .join("projects")
                    .join(&id)
                    .join("project.key")
                    .exists()
            );
        }
    }

    #[test]
    fn plt_011_registered_projects_missing_their_key_or_database_are_errors() {
        let env = initialized();
        let (_, _, global) = env.open_parts();
        let id = project::find_default_project(&global)
            .expect("查询")
            .expect("有默认项目");
        drop(global);
        let dir = env.data_dir().join("projects").join(&id);

        fs::remove_file(dir.join("project.key")).expect("删除 project.key");
        let report = diagnose(&env.locations(), &quiet());
        let found = finding(&report, codes::PROJECT_KEY_MISSING);
        assert_eq!(found.level, FindingLevel::Error);
        assert!(found.fix.as_deref().is_some_and(|fix| fix.contains("备份")));
        assert!(!codes_of(&report).contains(&codes::PROJECT_DB_MISSING));

        for name in ["project.db", "project.db-wal", "project.db-shm"] {
            let _ = fs::remove_file(dir.join(name));
        }
        let report = diagnose(&env.locations(), &quiet());
        assert_eq!(
            finding(&report, codes::PROJECT_DB_MISSING).level,
            FindingLevel::Error
        );
        assert!(report.summary.errors >= 2);
    }

    // REQ: PRS-009（doctor 报告当前项目的 OCR 缓存统计，只有计数，ADR-0038 D89）
    #[test]
    fn llm_002_doctor_reminds_about_public_self_hosted_and_online_configs_without_urls() {
        let env = initialized();
        {
            let engine = env.engine();
            for (name, url, kind) in [
                ("loop-a", "http://127.0.0.1:9/v1", None),
                ("vps-b", "http://203.0.113.5:8080/v1", Some("self-hosted")),
                ("cloud-c", "https://198.51.100.7/v1", Some("online")),
            ] {
                let mut params = serde_json::json!({
                    "name": name, "protocol": "openai", "base_url": url, "model": "m",
                });
                if let Some(kind) = kind {
                    params["kind"] = serde_json::json!(kind);
                }
                engine
                    .run_command("llm.config-add", params)
                    .expect("加配置");
            }
        }
        let report = diagnose(&env.locations(), &quiet());
        let notices: Vec<&DoctorFinding> = report
            .findings
            .iter()
            .filter(|finding| finding.code == codes::LLM_CONFIG_NOTICE)
            .collect();
        // 公网的自托管配置：公网地址与 http:// 各一条警告；在线服务一条提示；回环配置没有。
        assert_eq!(notices.len(), 3, "{notices:?}");
        let vps: Vec<_> = notices
            .iter()
            .filter(|f| f.message.contains("vps-b"))
            .collect();
        assert_eq!(vps.len(), 2);
        assert!(vps.iter().all(|f| f.level == FindingLevel::Warning));
        let cloud: Vec<_> = notices
            .iter()
            .filter(|f| f.message.contains("cloud-c"))
            .collect();
        assert_eq!(cloud.len(), 1);
        assert_eq!(cloud[0].level, FindingLevel::Info);
        assert!(!notices.iter().any(|f| f.message.contains("loop-a")));
        // 只有配置名与提醒：不含 Base URL 与地址。
        for finding in &notices {
            let text = format!("{} {:?}", finding.message, finding.fix);
            assert!(
                !text.contains("203.0.113.5") && !text.contains("198.51.100.7"),
                "{text}"
            );
            assert!(finding.fix.is_some());
        }
    }

    #[test]
    fn prs_009_doctor_reports_the_current_project_ocr_cache_counts_only() {
        use crate::infra::db::{OpSpec, SqlError};
        use clairmap_contracts::audit::AuditAction;
        use clairmap_contracts::system::DoctorOcrCache;

        const OCR_TEXT: &str = "缓存里的识别文字 TEST-OCR-7f3a";
        let env = initialized();
        let engine = env.engine();
        let runtime = engine.runtime().expect("状态");
        let project_id = runtime.default_project_id.clone();

        // 缓存是空的：报告里有计数，但没有发现项（初始化好的环境照旧没有任何发现）。
        let report = diagnose(&env.locations(), &quiet());
        assert!(report.findings.is_empty(), "{:?}", report.findings);
        assert_eq!(
            report.ocr_cache,
            Some(DoctorOcrCache {
                project_id: project_id.clone(),
                entries: 0,
                lines: 0,
                bytes: 0,
            })
        );

        let first = serde_json::json!([
            { "text": OCR_TEXT, "confidence": 0.9, "x": 1, "y": 2, "width": 30, "height": 8 },
            { "text": "第二行", "confidence": 0.8, "x": 1, "y": 12, "width": 20, "height": 8 }
        ])
        .to_string();
        let second = "[]".to_string();
        {
            let session =
                project::open_session_for_write(&runtime.project_env(), &project_id).expect("会话");
            session
                .db
                .write(
                    OpSpec::new(AuditAction::Parse, session.via),
                    |tx| -> Result<(), SqlError> {
                        crate::modules::parse::insert_ocr_cache_for_tests(
                            tx,
                            "doc_test_a",
                            &[1; 32],
                            &first,
                            2,
                        )?;
                        crate::modules::parse::insert_ocr_cache_for_tests(
                            tx,
                            "doc_test_b",
                            &[2; 32],
                            &second,
                            0,
                        )
                    },
                )
                .expect("写缓存");
        }
        drop(runtime);
        drop(engine);

        let before = (snapshot(&env.key_dir()), snapshot(&env.data_dir()));
        let report = diagnose(&env.locations(), &quiet());
        let bytes = (first.len() + second.len()) as u64;
        assert_eq!(
            report.ocr_cache,
            Some(DoctorOcrCache {
                project_id: project_id.clone(),
                entries: 2,
                lines: 2,
                bytes,
            })
        );
        let found = finding(&report, codes::OCR_CACHE);
        assert_eq!(found.level, FindingLevel::Info);
        assert!(
            found.message.contains(&project_id)
                && found.message.contains("2 项")
                && found.message.contains(&format!("{bytes} 字节")),
            "{}",
            found.message
        );
        assert!(
            found
                .fix
                .as_deref()
                .is_some_and(|fix| fix.contains("clairmap parse clear-cache")),
            "{found:?}"
        );
        let json = serde_json::to_string(&report).expect("序列化");
        assert!(!json.contains(OCR_TEXT), "报告里没有识别出的文字");
        assert_eq!(report.summary.errors, 0);
        assert_eq!(
            (snapshot(&env.key_dir()), snapshot(&env.data_dir())),
            before,
            "doctor 始终只读"
        );

        // 项目库打不开（project.key 不见了）时静默跳过：只有 PROJECT_KEY_MISSING，没有统计。
        let dir = env.data_dir().join("projects").join(&project_id);
        fs::remove_file(dir.join("project.key")).expect("删除 project.key");
        let report = diagnose(&env.locations(), &quiet());
        assert!(report.ocr_cache.is_none());
        assert!(!codes_of(&report).contains(&codes::OCR_CACHE));
        assert!(codes_of(&report).contains(&codes::PROJECT_KEY_MISSING));
    }

    #[test]
    fn plt_011_doctor_is_read_only_on_an_initialized_environment() {
        let env = initialized();
        let before = (snapshot(&env.key_dir()), snapshot(&env.data_dir()));
        for _ in 0..2 {
            let report = diagnose(&env.locations(), &quiet());
            assert!(report.findings.is_empty(), "{:?}", report.findings);
            assert_eq!(
                (snapshot(&env.key_dir()), snapshot(&env.data_dir())),
                before
            );
        }
    }

    #[test]
    fn plt_011_doctor_on_a_fresh_environment_creates_nothing_and_suggests_init() {
        let env = Env::new();
        let report = diagnose(&env.locations(), &quiet());
        assert_eq!(codes_of(&report), [codes::NOT_INITIALIZED]);
        assert!(
            report.findings[0]
                .fix
                .as_deref()
                .is_some_and(|fix| fix.contains("clairmap init") && fix.contains("不会自动初始化"))
        );
        assert!(!env.key_dir().exists() && !env.data_dir().exists());
    }
}
