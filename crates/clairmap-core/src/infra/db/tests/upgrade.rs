//! 升级测试框架（NFR-006；ADR-0033 第 2 节，决策 D36）。
//!
//! # 冻结点
//!
//! 一个冻结点是一份“旧版本的数据目录”的描述，全部用代码表达，不入库二进制库文件：
//!
//! - 两个库（`global.db`、`project.db`）里各模块停在第几步迁移（含 `sys`）；
//! - 一段种子数据：用冻结点自带的 SQL 写业务行（当前代码不一定跑得动旧表结构），写入走正常的写入口，所以同时产生审计事件；
//! - 升级之后要成立的断言（[`FreezePoint::check`]），只经当前的公开查询接口读取。
//!
//! 已发布的迁移不可修改、校验和被钉住，所以“截取各模块的前 N 步”重放出来的就是当时的库。
//!
//! # 每个冻结点的统一断言（[`run_point`]）
//!
//! 1. 有待迁移项的库在升级前生成了一份密文备份；没有待迁移项的库不备份；
//! 2. 每一步迁移各有一条 `db_migrate` 事件，升级的那几步按执行顺序排列，并标明做过备份；
//! 3. 两条审计链完整；
//! 4. 当前模块集合的结构检查（`lint_schema`）通过；
//! 5. 种子写入时的审计事件还在，冻结点自己的断言通过；
//! 6. 再次打开不再迁移、不再备份。
//!
//! # 防遗忘
//!
//! [`nfr_006_the_latest_freeze_point_matches_the_current_module_set`]：清单里最后一个冻结点必须与当前的模块集合逐模块同步数。
//! 哪个切片给某个模块加了迁移，这条测试就失败，直到：
//!
//! 1. 把“加迁移之前”的状态（也就是现在清单里的最后一个点）补上覆盖到受影响表的种子数据与断言；
//! 2. 在清单末尾追加一个新的冻结点，版本等于当前状态，并为它写一个 `nfr_006_upgrade_from_<名称>_…` 测试（调用 [`run_point`]）；
//! 3. 把新冻结点登记进 [`PINNED`]（只追加）。
//!
//! [`nfr_006_freeze_points_are_append_only_and_each_has_its_upgrade_test`] 把清单与 [`PINNED`] 逐项比对（名称、版本、种子摘要），
//! 并检查每个冻结点都有调用 `run_point(<名称>)` 的升级测试：直接把最后一个点改成新版本、改已有冻结点的种子、
//! 追加冻结点却忘了写测试，都会失败。
//!
//! 多进程同时升级、迁移失败回滚已由 ARC-005 的用例覆盖（`migrate.rs`、`cross_process.rs`），不进框架。
//!
//! 本文件在 `infra/db/tests` 下，种子 SQL 可以写任何模块的表（数据库层的测试代码免检 R1、R2、R5，见 xtask/src/storage_rules.rs）。

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::config_cmd::ConfigSource;
use clairmap_contracts::ingest::{
    BatchKindFilter, BatchListParams, BatchShowParams, DocListParams, DocProvenanceParams,
    DocShowParams, DuplicatePolicy,
};

use crate::config::{self, EnvSource};
use crate::infra::crypto::keystore::{create_client, create_master_key, create_project_keys};
use crate::infra::db::{
    AuditDetail, Db, DbKind, Migration, ModuleMigrations, OpSpec, OpenOptions, ReadOnlyDb, SYS,
    SqlError, lint_schema,
};
use crate::infra::ids::uuid_v7;
use crate::infra::jobs::{self, JobKind};
use crate::modules::audit::{ChainVerdict, SqlAuditor, list_events, verify_chain};
use crate::modules::parse;
use crate::modules::project::{self, LifecycleLock, ProjectSession, ProjectState};
use crate::modules::{ingest, project_db_modules};
use crate::runtime::Runtime;
use crate::runtime::test_support::Env;

mod dictionary_sources;
mod first_command;

/// 一个库里各模块停在第几步迁移（模块键，版本）。没有列出的模块尚不存在（版本 0）；`sys` 必须列出。
type Versions = &'static [(&'static str, u32)];

/// 一个冻结点。
struct FreezePoint {
    /// 名称：测试名 `nfr_006_upgrade_from_<名称>_…` 里的那一段。
    name: &'static str,
    /// 全局库各模块的版本。
    global: Versions,
    /// 项目库各模块的版本。
    project: Versions,
    /// 全局库的种子 SQL（每条一句，见 [`seed`] 的占位符）。必须把 `$PROJECT` 登记为可用的默认项目，运行时才能走快路径加载。
    seed_global: &'static [&'static str],
    /// 项目库的种子 SQL。
    seed_project: &'static [&'static str],
    /// 升级之后的断言：只经当前的公开查询接口读取。
    check: fn(&Upgraded),
}

const MENTION_STATUS_COUNTS_PROJECT: Versions = &[
    ("sys", 1),
    ("aud", 2),
    ("job", 4),
    ("ing", 6),
    ("nte", 2),
    ("prs", 5),
    ("ext", 4),
    ("llm", 3),
    ("sch", 2),
    ("ers", 2),
    ("grf", 4),
    ("qa", 1),
    ("nav", 1),
    ("cls", 1),
    ("rsk", 10),
];

/// 冻结点清单，按时间先后。最后一个必须等于当前的模块集合（见防遗忘的元测试）。
const FREEZE_POINTS: &[FreezePoint] = &[
    FreezePoint {
        // 切片 1b 的项目库：只有审计模块。原用例只覆盖项目库，全局库沿用首次提交时的状态。
        name: "slice_1b",
        global: &[("sys", 1), ("aud", 2), ("prj", 3)],
        project: &[("sys", 1), ("aud", 2)],
        seed_global: GLOBAL_SEED_PRJ_V3,
        seed_project: &[],
        check: check_slice_1b,
    },
    FreezePoint {
        // 首次提交（4ba450e）：M0 工程基线与 M1 切片 1–2。
        name: "first_commit",
        global: &[("sys", 1), ("aud", 2), ("prj", 3)],
        project: &[("sys", 1), ("aud", 2), ("job", 1), ("ing", 1), ("nte", 1)],
        seed_global: GLOBAL_SEED_PRJ_V3,
        seed_project: PROJECT_SEED_FIRST_COMMIT,
        check: check_first_commit,
    },
    FreezePoint {
        // 切片 2b：全局库的 `prj` 加了第 4 步（项目层配置 `prj_config`，ARC-013、ADR-0033 第 6 节）；项目库不变。
        name: "slice_2b",
        global: &[("sys", 1), ("aud", 2), ("prj", 4)],
        project: &[("sys", 1), ("aud", 2), ("job", 1), ("ing", 1), ("nte", 1)],
        seed_global: GLOBAL_SEED_PRJ_V4,
        seed_project: PROJECT_SEED_FIRST_COMMIT,
        check: check_slice_2b,
    },
    FreezePoint {
        // 切片 3：项目库的 `job` 加了第 2 步（任务状态机的新列与尝试记录表 `job_attempt`，sandbox.md 第 12.2、13 节）；全局库不变。
        name: "slice_3",
        global: &[("sys", 1), ("aud", 2), ("prj", 4)],
        project: &[("sys", 1), ("aud", 2), ("job", 2), ("ing", 1), ("nte", 1)],
        seed_global: GLOBAL_SEED_PRJ_V4,
        seed_project: PROJECT_SEED_SLICE_3,
        check: check_slice_3,
    },
    FreezePoint {
        // 切片 4：项目库加了 `prs` 模块（解析结果 `prs_result`、`prs_block`、`prs_external_ref`，ADR-0035 D54）；其余不变。
        name: "slice_4",
        global: &[("sys", 1), ("aud", 2), ("prj", 4)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 2),
            ("ing", 1),
            ("nte", 1),
            ("prs", 1),
        ],
        seed_global: GLOBAL_SEED_PRJ_V4,
        seed_project: PROJECT_SEED_SLICE_4,
        check: check_slice_4,
    },
    FreezePoint {
        // 切片 5：项目库的 `ing` 加了第 2 步（出处指向容器：`parent_document_id`、`relation`，ADR-0036 D61 第 2 点），
        // `prs` 加了第 2 步（`prs_block.record` 与口令本 `prs_password`，D63 第 4 点、D66 第 7 点）。种子沿用切片 4 的
        // （写进旧表结构，升级后按新列读回）；全局库不变。
        name: "slice_5",
        global: &[("sys", 1), ("aud", 2), ("prj", 4)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 2),
            ("ing", 2),
            ("nte", 1),
            ("prs", 2),
        ],
        seed_global: GLOBAL_SEED_PRJ_V4,
        seed_project: PROJECT_SEED_SLICE_4,
        check: check_slice_5,
    },
    FreezePoint {
        // 切片 5 收口：项目库的 `ing` 加了第 3 步（`ing_batch_run.streams`，批次收入的 NTFS 备用数据流个数，ADR-0036 D67）。
        // 种子沿用切片 4 的（运行记录那一行升级后 `streams` 读回 0）；全局库不变。
        name: "slice_5b",
        global: &[("sys", 1), ("aud", 2), ("prj", 4)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 2),
            ("ing", 3),
            ("nte", 1),
            ("prs", 2),
        ],
        seed_global: GLOBAL_SEED_PRJ_V4,
        seed_project: PROJECT_SEED_SLICE_4,
        check: check_slice_5b,
    },
    FreezePoint {
        // 切片 5 修复：项目库的 `job` 加了第 3 步（`job_attempt.slot_ms`，任务占用并发槽位的时间，耗时估算的样本）。
        // 种子沿用切片 4 的（那条成功尝试升级后 `slot_ms` 为空，估算退回 `duration_ms`）；全局库不变。
        name: "slice_5c",
        global: &[("sys", 1), ("aud", 2), ("prj", 4)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 3),
            ("ing", 3),
            ("nte", 1),
            ("prs", 2),
        ],
        seed_global: GLOBAL_SEED_PRJ_V4,
        seed_project: PROJECT_SEED_SLICE_4,
        check: check_slice_5c,
    },
    FreezePoint {
        // 切片 7：项目库的 `prs` 加了第 3 步（OCR 缓存表 `prs_ocr_cache`，ADR-0038 D86）。新表在升级前不存在，没有可补的种子；
        // 种子沿用切片 4 的，全局库不变。
        name: "slice_7",
        global: &[("sys", 1), ("aud", 2), ("prj", 4)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 3),
            ("ing", 3),
            ("nte", 1),
            ("prs", 3),
        ],
        seed_global: GLOBAL_SEED_PRJ_V4,
        seed_project: PROJECT_SEED_SLICE_4,
        check: check_slice_7,
    },
    FreezePoint {
        // 切片 8：项目库与全局库各加了 `ext` 模块（提及、文档标签、抽取状态、规则集、词典；导入的规则包、启停、全局词典，
        // ADR-0039 D94、D96、D97）。种子在切片 4 的基础上加 `ext_` 各表的少量行与一条 `extract` 任务。
        name: "slice_8",
        global: &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 3),
            ("ing", 3),
            ("nte", 1),
            ("prs", 3),
            ("ext", 1),
        ],
        seed_global: GLOBAL_SEED_SLICE_8,
        seed_project: PROJECT_SEED_SLICE_8,
        check: check_slice_8,
    },
    FreezePoint {
        // M2 第一包：全局库加了 `llm` 模块（模型配置 `llm_config`），项目库加了 `llm` 模块（队列、任务、调用、候选，
        // ADR-0041 D112）。新表在升级前不存在，没有可补的种子；种子沿用切片 8 的。
        name: "m2_llm",
        global: &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 1)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 3),
            ("ing", 3),
            ("nte", 1),
            ("prs", 3),
            ("ext", 1),
            ("llm", 1),
        ],
        seed_global: GLOBAL_SEED_SLICE_8,
        seed_project: PROJECT_SEED_SLICE_8,
        check: check_m2_llm,
    },
    FreezePoint {
        name: "m2_llm_adaptation",
        global: &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 2)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 3),
            ("ing", 3),
            ("nte", 1),
            ("prs", 3),
            ("ext", 1),
            ("llm", 2),
        ],
        seed_global: GLOBAL_SEED_SLICE_8,
        seed_project: PROJECT_SEED_SLICE_8,
        check: check_m2_llm,
    },
    FreezePoint {
        // 切片 10a：项目库追加检索模块；冻结种子不含派生索引。
        name: "slice_10a",
        global: &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 2)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 3),
            ("ing", 3),
            ("nte", 1),
            ("prs", 3),
            ("ext", 1),
            ("llm", 2),
            ("sch", 1),
        ],
        seed_global: GLOBAL_SEED_SLICE_8,
        seed_project: PROJECT_SEED_SLICE_8,
        check: check_slice_10a,
    },
    FreezePoint {
        // 切片 9b 接口：项目库追加实体与关系模块；冻结种子仍只含既有事实，没有人工决定或已发布图谱。
        name: "slice_9b",
        global: &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 2)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 3),
            ("ing", 3),
            ("nte", 1),
            ("prs", 3),
            ("ext", 1),
            ("llm", 2),
            ("sch", 1),
            ("ers", 1),
            ("grf", 1),
        ],
        seed_global: GLOBAL_SEED_SLICE_8,
        seed_project: PROJECT_SEED_SLICE_8,
        check: check_slice_9b,
    },
    FreezePoint {
        // 第二包 b：只增加候选与表头模板，不从历史提及自动填入。
        name: "m2b_relaxed",
        global: &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 2)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 3),
            ("ing", 3),
            ("nte", 1),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 1),
            ("ers", 1),
            ("grf", 1),
        ],
        seed_global: GLOBAL_SEED_SLICE_8,
        seed_project: PROJECT_SEED_SLICE_8,
        check: check_m2b_relaxed,
    },
    FreezePoint {
        // 切片 10b B 接口：生命周期表、回收待办与子件抑制。
        name: "slice_10b_lifecycle",
        global: &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 2)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 3),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 1),
            ("ers", 1),
            ("grf", 1),
        ],
        seed_global: GLOBAL_SEED_SLICE_8,
        seed_project: PROJECT_SEED_SLICE_8,
        check: check_10b_lifecycle,
    },
    FreezePoint {
        // 问答 1a：项目库追加问答模块，全局库追加模型共享调度表。
        name: "qa_1a",
        global: &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 3),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 1),
            ("ers", 1),
            ("grf", 1),
            ("qa", 1),
        ],
        seed_global: GLOBAL_SEED_QA_1A,
        seed_project: PROJECT_SEED_QA_1A,
        check: check_qa_1a,
    },
    FreezePoint {
        name: "job_queue",
        global: &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 1),
            ("ers", 1),
            ("grf", 1),
            ("qa", 1),
        ],
        seed_global: GLOBAL_SEED_SLICE_8,
        seed_project: PROJECT_SEED_SLICE_8,
        check: check_job_queue,
    },
    FreezePoint {
        name: "pipeline_failure",
        global: &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 1),
            ("ers", 1),
            ("grf", 1),
            ("qa", 1),
        ],
        seed_global: GLOBAL_SEED_SLICE_8,
        seed_project: PIPELINE_FAILURE_SEED,
        check: check_pipeline_failure,
    },
    FreezePoint {
        name: "pipeline_current",
        global: &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 2),
            ("qa", 1),
        ],
        seed_global: GLOBAL_SEED_SLICE_8,
        seed_project: PIPELINE_FAILURE_SEED,
        check: check_pipeline_failure,
    },
    FreezePoint {
        name: "navigation_classify",
        global: &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 2),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
        ],
        seed_global: GLOBAL_SEED_SLICE_8,
        seed_project: PIPELINE_FAILURE_SEED,
        check: check_pipeline_failure,
    },
    FreezePoint {
        name: "risk_1",
        global: &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 2),
            ("qa", 1),
            ("rsk", 1),
        ],
        seed_global: GLOBAL_SEED_SLICE_8,
        seed_project: PIPELINE_FAILURE_SEED,
        check: check_risk_1,
    },
    FreezePoint {
        name: "navigation_classify_risk",
        global: &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 2),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 1),
        ],
        seed_global: GLOBAL_SEED_SLICE_8,
        seed_project: PIPELINE_FAILURE_SEED,
        check: check_risk_1,
    },
    FreezePoint {
        name: "graph_xref",
        global: &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 3),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 1),
        ],
        seed_global: GLOBAL_SEED_SLICE_8,
        seed_project: PIPELINE_FAILURE_SEED,
        check: check_risk_1,
    },
    FreezePoint {
        name: "risk_2",
        global: &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 2),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 2),
        ],
        seed_global: GLOBAL_SEED_SLICE_8,
        seed_project: PIPELINE_FAILURE_SEED,
        check: check_risk_1,
    },
    FreezePoint {
        name: "risk_3",
        global: &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 2),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 5),
        ],
        seed_global: GLOBAL_SEED_SLICE_8,
        seed_project: PIPELINE_FAILURE_SEED,
        check: check_risk_1,
    },
    FreezePoint {
        name: "graph_xref_risk_totals",
        global: &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 3),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 6),
        ],
        seed_global: GLOBAL_SEED_SLICE_8,
        seed_project: PIPELINE_FAILURE_SEED,
        check: check_risk_1,
    },
    FreezePoint {
        name: "graph_xref_risk_pii_recheck",
        global: &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 3),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 7),
        ],
        seed_global: GLOBAL_SEED_SLICE_8,
        seed_project: PIPELINE_FAILURE_SEED,
        check: check_risk_1,
    },
    FreezePoint {
        name: "graph_xref_risk_upstream_wait",
        global: &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 3),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 8),
        ],
        seed_global: GLOBAL_SEED_SLICE_8,
        seed_project: PIPELINE_FAILURE_SEED,
        check: check_risk_1,
    },
    FreezePoint {
        name: "model_dictionary_sources",
        global: &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 3),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 3),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 8),
        ],
        seed_global: GLOBAL_SEED_SLICE_8,
        seed_project: PIPELINE_FAILURE_SEED,
        check: check_risk_1,
    },
    FreezePoint {
        // 用户指定的读取方式：`ing` 加了第 5 步，`prs` 加了第 4 步。
        name: "read_as",
        global: &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 5),
            ("nte", 2),
            ("prs", 4),
            ("ext", 3),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 3),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 8),
        ],
        seed_global: GLOBAL_SEED_SLICE_8,
        seed_project: READ_AS_SEED,
        check: check_read_as,
    },
    FreezePoint {
        // 逐份记下风险规则：`rsk` 加了第 9 步。
        name: "risk_document_rules",
        global: &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 5),
            ("nte", 2),
            ("prs", 4),
            ("ext", 3),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 3),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 9),
        ],
        seed_global: GLOBAL_SEED_SLICE_8,
        seed_project: READ_AS_SEED,
        check: check_read_as,
    },
    FreezePoint {
        // 重新登记的份数与逐份标记：`ing` 加了第 6 步。
        name: "restored",
        global: &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 6),
            ("nte", 2),
            ("prs", 4),
            ("ext", 3),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 3),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 9),
        ],
        seed_global: GLOBAL_SEED_SLICE_8,
        seed_project: RESTORED_SEED,
        check: check_restored,
    },
    FreezePoint {
        // 汇总类逐个记下计入的值：`rsk` 加了第 10 步。
        name: "counted_values",
        global: &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 6),
            ("nte", 2),
            ("prs", 4),
            ("ext", 3),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 3),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 10),
        ],
        seed_global: GLOBAL_SEED_SLICE_8,
        seed_project: RESTORED_SEED,
        check: check_restored,
    },
    FreezePoint {
        // 读法号：`prs` 加了第 5 步。
        name: "reading_revision",
        global: &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 6),
            ("nte", 2),
            ("prs", 5),
            ("ext", 3),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 3),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 10),
        ],
        seed_global: GLOBAL_SEED_SLICE_8,
        seed_project: RESTORED_SEED,
        check: check_restored,
    },
    FreezePoint {
        // 实体和关系各加一条分页覆盖索引。
        name: "entity_page_keys",
        global: &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 6),
            ("nte", 2),
            ("prs", 4),
            ("ext", 3),
            ("llm", 3),
            ("sch", 2),
            ("ers", 2),
            ("grf", 4),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 10),
        ],
        seed_global: GLOBAL_SEED_SLICE_8,
        seed_project: RESTORED_SEED,
        check: check_entity_page_keys,
    },
    FreezePoint {
        // 读法号与实体、关系分页索引在同一个版本生效。
        name: "reading_revision_entity_page_keys",
        global: &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        project: &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 6),
            ("nte", 2),
            ("prs", 5),
            ("ext", 3),
            ("llm", 3),
            ("sch", 2),
            ("ers", 2),
            ("grf", 4),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 10),
        ],
        seed_global: GLOBAL_SEED_SLICE_8,
        seed_project: RESTORED_SEED,
        check: check_entity_page_keys,
    },
    FreezePoint {
        name: "mention_status_counts",
        global: &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        project: MENTION_STATUS_COUNTS_PROJECT,
        seed_global: GLOBAL_SEED_SLICE_8,
        seed_project: RESTORED_SEED,
        check: check_entity_page_keys,
    },
];

#[test]
fn nfr_006_upgrade_keeps_old_reading_revision_null() {
    run_point_with(
        "read_as",
        Some(|upgraded| {
            upgraded
                .session
                .db
                .read(|view| {
                    assert!(view.query_i64("SELECT count(*) FROM prs_result", &[])? > 0);
                    assert_eq!(
                        view.query_i64(
                            "SELECT count(*) FROM prs_result WHERE reading_revision IS NOT NULL",
                            &[],
                        )?,
                        0
                    );
                    assert_eq!(view.query_i64(
            "SELECT count(*) FROM pragma_table_info('prs_result') WHERE name IN ('changed_consent','changed_registrations')",
            &[],
        )?, 0);
        assert_eq!(view.query_i64(
            "SELECT count(*) FROM sqlite_master WHERE type='index' AND tbl_name='prs_result' AND name IN ('prs_current_reading_revision','prs_changed_consent','prs_changed_registrations')",
            &[],
        )?, 1);
        Ok(())
                })
                .expect("升级只增加可空列");
        }),
    );
}

/// 已经登记过的冻结点：（名称，全局库版本，项目库版本，种子 SQL 的摘要）。**只追加，已有的行不得修改。**
///
/// 由 [`nfr_006_freeze_points_are_append_only_and_each_has_its_upgrade_test`] 与 [`FREEZE_POINTS`] 逐项比对：
/// 有人把最后一个冻结点“改成”新版本（而不是追加一个新点）、或改了已有冻结点的种子，比对就失败——那样做会让
/// “加迁移之前的状态”悄悄失去覆盖。加新冻结点时在这里追加一行；摘要由比对失败时的信息给出。
///
/// 唯一一次例外：产品定名为 `clairmap` 时，种子 SQL 里的产品名随之改了，`slice_3` 起的种子摘要重新登记过一次（版本不变）。
const PINNED: &[(&str, Versions, Versions, u64)] = &[
    (
        "slice_1b",
        &[("sys", 1), ("aud", 2), ("prj", 3)],
        &[("sys", 1), ("aud", 2)],
        0x64e2_75a5_b189_ecba,
    ),
    (
        "first_commit",
        &[("sys", 1), ("aud", 2), ("prj", 3)],
        &[("sys", 1), ("aud", 2), ("job", 1), ("ing", 1), ("nte", 1)],
        0x82a3_ae25_d7dc_d1ca,
    ),
    (
        "slice_2b",
        &[("sys", 1), ("aud", 2), ("prj", 4)],
        &[("sys", 1), ("aud", 2), ("job", 1), ("ing", 1), ("nte", 1)],
        0x13d6_c39c_3fef_12d8,
    ),
    (
        "slice_3",
        &[("sys", 1), ("aud", 2), ("prj", 4)],
        &[("sys", 1), ("aud", 2), ("job", 2), ("ing", 1), ("nte", 1)],
        0xe063_8428_731d_2972,
    ),
    (
        "slice_4",
        &[("sys", 1), ("aud", 2), ("prj", 4)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 2),
            ("ing", 1),
            ("nte", 1),
            ("prs", 1),
        ],
        0x3f6c_dce1_11c1_a1f6,
    ),
    // 切片 5 第 0 步的冻结点沿用切片 4 的种子（`PROJECT_SEED_SLICE_4`），摘要只覆盖种子 SQL，所以与上一行相同。
    (
        "slice_5",
        &[("sys", 1), ("aud", 2), ("prj", 4)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 2),
            ("ing", 2),
            ("nte", 1),
            ("prs", 2),
        ],
        0x3f6c_dce1_11c1_a1f6,
    ),
    // 切片 5 收口的冻结点同样沿用切片 4 的种子，摘要不变。
    (
        "slice_5b",
        &[("sys", 1), ("aud", 2), ("prj", 4)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 2),
            ("ing", 3),
            ("nte", 1),
            ("prs", 2),
        ],
        0x3f6c_dce1_11c1_a1f6,
    ),
    // 切片 5 修复的冻结点同样沿用切片 4 的种子，摘要不变。
    (
        "slice_5c",
        &[("sys", 1), ("aud", 2), ("prj", 4)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 3),
            ("ing", 3),
            ("nte", 1),
            ("prs", 2),
        ],
        0x3f6c_dce1_11c1_a1f6,
    ),
    // 切片 7 的冻结点同样沿用切片 4 的种子，摘要不变。
    (
        "slice_7",
        &[("sys", 1), ("aud", 2), ("prj", 4)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 3),
            ("ing", 3),
            ("nte", 1),
            ("prs", 3),
        ],
        0x3f6c_dce1_11c1_a1f6,
    ),
    // 切片 8 的冻结点带 `ext_` 各表的种子（项目库与全局库），摘要覆盖它们。
    (
        "slice_8",
        &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 3),
            ("ing", 3),
            ("nte", 1),
            ("prs", 3),
            ("ext", 1),
        ],
        0x58ca_471b_9764_3b5b,
    ),
    // M2 第一包的冻结点沿用切片 8 的种子，摘要与上一行相同。
    (
        "m2_llm",
        &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 1)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 3),
            ("ing", 3),
            ("nte", 1),
            ("prs", 3),
            ("ext", 1),
            ("llm", 1),
        ],
        0x58ca_471b_9764_3b5b,
    ),
    (
        "m2_llm_adaptation",
        &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 2)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 3),
            ("ing", 3),
            ("nte", 1),
            ("prs", 3),
            ("ext", 1),
            ("llm", 2),
        ],
        0x58ca_471b_9764_3b5b,
    ),
    (
        "slice_10a",
        &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 2)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 3),
            ("ing", 3),
            ("nte", 1),
            ("prs", 3),
            ("ext", 1),
            ("llm", 2),
            ("sch", 1),
        ],
        0x58ca_471b_9764_3b5b,
    ),
    (
        "slice_9b",
        &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 2)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 3),
            ("ing", 3),
            ("nte", 1),
            ("prs", 3),
            ("ext", 1),
            ("llm", 2),
            ("sch", 1),
            ("ers", 1),
            ("grf", 1),
        ],
        0x58ca_471b_9764_3b5b,
    ),
    (
        "m2b_relaxed",
        &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 2)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 3),
            ("ing", 3),
            ("nte", 1),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 1),
            ("ers", 1),
            ("grf", 1),
        ],
        0x58ca_471b_9764_3b5b,
    ),
    (
        "slice_10b_lifecycle",
        &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 2)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 3),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 1),
            ("ers", 1),
            ("grf", 1),
        ],
        0x58ca_471b_9764_3b5b,
    ),
    (
        "qa_1a",
        &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 3),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 1),
            ("ers", 1),
            ("grf", 1),
            ("qa", 1),
        ],
        0x2d4c_c82a_090d_9ace,
    ),
    (
        "job_queue",
        &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 1),
            ("ers", 1),
            ("grf", 1),
            ("qa", 1),
        ],
        0x58ca_471b_9764_3b5b,
    ),
    (
        "pipeline_failure",
        &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 1),
            ("ers", 1),
            ("grf", 1),
            ("qa", 1),
        ],
        0xd423_eb4f_d828_3f80,
    ),
    (
        "pipeline_current",
        &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 2),
            ("qa", 1),
        ],
        0xd423_eb4f_d828_3f80,
    ),
    (
        "navigation_classify",
        &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 2),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
        ],
        0xd423_eb4f_d828_3f80,
    ),
    (
        "risk_1",
        &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 2),
            ("qa", 1),
            ("rsk", 1),
        ],
        0xd423_eb4f_d828_3f80,
    ),
    (
        "navigation_classify_risk",
        &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 2),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 1),
        ],
        0xd423_eb4f_d828_3f80,
    ),
    (
        "graph_xref",
        &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 3),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 1),
        ],
        0xd423_eb4f_d828_3f80,
    ),
    (
        "risk_2",
        &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 2),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 2),
        ],
        0xd423_eb4f_d828_3f80,
    ),
    (
        "risk_3",
        &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 2),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 5),
        ],
        0xd423_eb4f_d828_3f80,
    ),
    (
        "graph_xref_risk_totals",
        &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 3),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 6),
        ],
        0xd423_eb4f_d828_3f80,
    ),
    (
        "graph_xref_risk_pii_recheck",
        &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 3),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 7),
        ],
        0xd423_eb4f_d828_3f80,
    ),
    (
        "graph_xref_risk_upstream_wait",
        &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 2),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 3),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 8),
        ],
        0xd423_eb4f_d828_3f80,
    ),
    (
        "model_dictionary_sources",
        &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 4),
            ("nte", 2),
            ("prs", 3),
            ("ext", 3),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 3),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 8),
        ],
        0xd423_eb4f_d828_3f80,
    ),
    (
        "read_as",
        &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 5),
            ("nte", 2),
            ("prs", 4),
            ("ext", 3),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 3),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 8),
        ],
        0x2c4b_a1b4_8f8f_ae47,
    ),
    (
        "risk_document_rules",
        &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 5),
            ("nte", 2),
            ("prs", 4),
            ("ext", 3),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 3),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 9),
        ],
        0x2c4b_a1b4_8f8f_ae47,
    ),
    (
        "restored",
        &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 6),
            ("nte", 2),
            ("prs", 4),
            ("ext", 3),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 3),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 9),
        ],
        0x0996_8e2a_aadc_3bc0,
    ),
    (
        "counted_values",
        &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 6),
            ("nte", 2),
            ("prs", 4),
            ("ext", 3),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 3),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 10),
        ],
        0x0996_8e2a_aadc_3bc0,
    ),
    (
        "reading_revision",
        &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 6),
            ("nte", 2),
            ("prs", 5),
            ("ext", 3),
            ("llm", 3),
            ("sch", 2),
            ("ers", 1),
            ("grf", 3),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 10),
        ],
        0x0996_8e2a_aadc_3bc0,
    ),
    (
        "entity_page_keys",
        &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 6),
            ("nte", 2),
            ("prs", 4),
            ("ext", 3),
            ("llm", 3),
            ("sch", 2),
            ("ers", 2),
            ("grf", 4),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 10),
        ],
        0x0996_8e2a_aadc_3bc0,
    ),
    (
        "reading_revision_entity_page_keys",
        &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 6),
            ("nte", 2),
            ("prs", 5),
            ("ext", 3),
            ("llm", 3),
            ("sch", 2),
            ("ers", 2),
            ("grf", 4),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 10),
        ],
        0x0996_8e2a_aadc_3bc0,
    ),
    (
        "mention_status_counts",
        &[("sys", 1), ("aud", 2), ("prj", 4), ("ext", 1), ("llm", 3)],
        &[
            ("sys", 1),
            ("aud", 2),
            ("job", 4),
            ("ing", 6),
            ("nte", 2),
            ("prs", 5),
            ("ext", 4),
            ("llm", 3),
            ("sch", 2),
            ("ers", 2),
            ("grf", 4),
            ("qa", 1),
            ("nav", 1),
            ("cls", 1),
            ("rsk", 10),
        ],
        0x0996_8e2a_aadc_3bc0,
    ),
];

/// 冻结点种子 SQL 的摘要（FNV-1a 64 位，只用来发现“改过”，不是安全用途）：全局库与项目库的语句依次计入，语句之间、两库之间各有分隔。
fn seed_digest(point: &FreezePoint) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for statements in [point.seed_global, point.seed_project] {
        for statement in statements {
            feed(statement.as_bytes());
            feed(&[0]);
        }
        feed(&[1]);
    }
    hash
}

// ---------------------------------------------------------------------------------------------
// 种子数据（只追加：已有冻结点的种子与断言不再修改）
// ---------------------------------------------------------------------------------------------

/// 另一个正式项目（已归档、带别名与标签、是当前项目上下文）。
const OTHER_PROJECT: &str = "0190aaaa-0000-7000-8000-0000000000b2";
/// 一个已销毁项目的 ID（只留销毁记录）。
const DESTROYED_PROJECT: &str = "0190aaaa-0000-7000-8000-0000000000b3";
/// 种子写入时审计事件的 `target`：升级之后它必须原样还在。
const SEED_TARGET: &str = "nfr-006-seed";

/// `prj` 第 3 版的全局库：默认项目、一个已归档的正式项目（别名、标签、当前项目上下文）、一条销毁记录。
///
/// 语句由宏给出，后续版本的种子在它之上追加（只追加：这里的语句不再修改）。
macro_rules! global_seed_prj_v3 {
    ($($more:expr),* $(,)?) => {
        &[
            "INSERT INTO prj_registry (id, state, is_default, created_by, created_hlc) \
             VALUES ('$PROJECT', 'active', 1, '$CLIENT', $HLC)",
            "INSERT INTO prj_registry (id, state, is_default, company_full_name, company_short_name, project_name, \
             uscc, company_full_norm, project_name_norm, norm_version, created_by, created_hlc) \
             VALUES ('0190aaaa-0000-7000-8000-0000000000b2', 'archived', 0, '甲乙丙科技有限公司', '甲乙丙', \
             '年度安全评估', '91110000MA00000000', '甲乙丙科技有限公司', '年度安全评估', 1, '$CLIENT', $HLC)",
            "INSERT INTO prj_alias (project_id, alias_norm, alias, kind, created_by, created_hlc) \
             VALUES ('0190aaaa-0000-7000-8000-0000000000b2', '甲方', '甲方', 'alias', '$CLIENT', $HLC)",
            "INSERT INTO prj_tag (project_id, tag, created_by, created_hlc) \
             VALUES ('0190aaaa-0000-7000-8000-0000000000b2', '重点', '$CLIENT', $HLC)",
            "INSERT INTO prj_context (name, project_id, updated_at) \
             VALUES ('current', '0190aaaa-0000-7000-8000-0000000000b2', '2026-11-30T00:00:00.000Z')",
            "INSERT INTO prj_destroyed (project_id, destroyed_at, object_count, byte_count, manifest_digest, \
             name_digest, file_count, created_by, created_hlc) \
             VALUES ('0190aaaa-0000-7000-8000-0000000000b3', '2026-11-29T00:00:00.000Z', 3, 4096, \
             'abababababababababababababababababababababababababababababababab', NULL, 5, '$CLIENT', $HLC)",
            $($more,)*
        ]
    };
}

const GLOBAL_SEED_PRJ_V3: &[&str] = global_seed_prj_v3!();

/// `prj` 第 4 版的全局库：第 3 版的种子，加上项目层配置（默认项目一个键；已归档的正式项目一个键与一条墓碑）。
const GLOBAL_SEED_PRJ_V4: &[&str] = global_seed_prj_v3!(
    "INSERT INTO prj_config (project_id, key, value, created_by, created_hlc) \
     VALUES ('$PROJECT', 'import.on_duplicate', 'remind', '$CLIENT', $HLC)",
    "INSERT INTO prj_config (project_id, key, value, created_by, created_hlc) \
     VALUES ('0190aaaa-0000-7000-8000-0000000000b2', 'display.mask_secrets', 'true', '$CLIENT', $HLC)",
    "INSERT INTO prj_config (project_id, key, value, created_by, created_hlc, updated_by, updated_hlc, deleted) \
     VALUES ('0190aaaa-0000-7000-8000-0000000000b2', 'import.skip_hidden', 'true', '$CLIENT', $HLC, \
     '$CLIENT', $HLC, 1)",
);

const BATCH: &str = "0190aaaa-0000-7000-8000-0000000000d1";
const NOTE_BATCH: &str = "0190aaaa-0000-7000-8000-0000000000d2";
const FILE_DOC: &str = "doc_11111111111111111111111111111111";
const NOTE_DOC: &str = "doc_22222222222222222222222222222222";

/// 首次提交时项目库的导入与随手记：一个文件导入批次（文档、对象事实、出处、条目、运行结果）、一条随手记（笔记批次、文档、
/// 出处、笔记与版本）。任务表的种子随 `job` 的版本不同，由调用方接在后面（只追加：这里的语句不再修改）。
macro_rules! project_seed_ingest_notes {
    ($($more:expr),* $(,)?) => {
        &[
    "INSERT INTO ing_batch (batch_id, kind, source, on_duplicate, created_by, created_hlc) \
     VALUES ('0190aaaa-0000-7000-8000-0000000000d1', 'import', '客户提供', 'append', '$CLIENT', $HLC)",
    "INSERT INTO ing_batch_run (batch_id, state, request, request_key, runs, started_ms, finished_ms, \
     files_seen, imported) \
     VALUES ('0190aaaa-0000-7000-8000-0000000000d1', 'done', '{\"roots\":[\"D:/资料\"]}', \
     '00112233445566778899aabbccddeeff', 1, 1764547200000, 1764547201000, 1, 1)",
    "INSERT INTO ing_document (document_id, object_id, sha256, size, created_by, created_hlc) \
     VALUES ('doc_11111111111111111111111111111111', \
     '1111111111111111111111111111111111111111111111111111111111111111', \
     'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 5, '$CLIENT', $HLC)",
    "INSERT INTO ing_object (object_id, document_id, key_id, stored_size) \
     VALUES ('1111111111111111111111111111111111111111111111111111111111111111', \
     'doc_11111111111111111111111111111111', '0123456789abcdef', 96)",
    "INSERT INTO ing_provenance (provenance_id, batch_id, document_id, method, ordinal, rel_path, abs_path, \
     file_name, size, file_modified_ms, created_by, created_hlc) \
     VALUES ('prv_33333333333333333333333333333333', '0190aaaa-0000-7000-8000-0000000000d1', \
     'doc_11111111111111111111111111111111', 'file', 0, '报告.txt', 'D:/资料/报告.txt', '报告.txt', 5, \
     1764547100000, '$CLIENT', $HLC)",
    "INSERT INTO ing_item (batch_id, item_key, seq, entry, status, provenance_id, document_id, path, size, \
     finished_ms) \
     VALUES ('0190aaaa-0000-7000-8000-0000000000d1', '33333333333333333333333333333333', 0, 'file', \
     'imported', 'prv_33333333333333333333333333333333', 'doc_11111111111111111111111111111111', \
     'D:/资料/报告.txt', 5, 1764547201000)",
    "INSERT INTO ing_batch (batch_id, kind, source, on_duplicate, created_by, created_hlc) \
     VALUES ('0190aaaa-0000-7000-8000-0000000000d2', 'note', NULL, 'append', '$CLIENT', $HLC)",
    "INSERT INTO ing_batch_run (batch_id, state, runs, started_ms, finished_ms, files_seen, imported) \
     VALUES ('0190aaaa-0000-7000-8000-0000000000d2', 'done', 1, 1764547300000, 1764547300001, 1, 1)",
    "INSERT INTO ing_document (document_id, object_id, sha256, size, created_by, created_hlc) \
     VALUES ('doc_22222222222222222222222222222222', \
     '2222222222222222222222222222222222222222222222222222222222222222', \
     'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb', 9, '$CLIENT', $HLC)",
    "INSERT INTO ing_provenance (provenance_id, batch_id, document_id, method, ordinal, created_by, created_hlc) \
     VALUES ('prv_44444444444444444444444444444444', '0190aaaa-0000-7000-8000-0000000000d2', \
     'doc_22222222222222222222222222222222', 'note', 0, '$CLIENT', $HLC)",
    "INSERT INTO nte_note (note_id, created_by, created_hlc) \
     VALUES ('0190aaaa-0000-7000-8000-0000000000e1', '$CLIENT', $HLC)",
    "INSERT INTO nte_note_version (note_id, version_id, document_id, provenance_id, created_by, created_hlc) \
     VALUES ('0190aaaa-0000-7000-8000-0000000000e1', '0190aaaa-0000-7000-8000-0000000000e2', \
     'doc_22222222222222222222222222222222', 'prv_44444444444444444444444444444444', '$CLIENT', $HLC)",
            $($more,)*
        ]
    };
}

/// 首次提交时的项目库：导入与随手记（`project_seed_ingest_notes!`），加一个排队的解析任务（`job`@1 的表结构）。
const PROJECT_SEED_FIRST_COMMIT: &[&str] = project_seed_ingest_notes!(
    "INSERT INTO job_task (task_id, kind, subject_id, generation, state, priority, attempts, created_hlc, \
     updated_hlc) \
     VALUES ('0190aaaa-0000-7000-8000-0000000000f1', 'parse', 'doc_11111111111111111111111111111111', 0, \
     'queued', 0, 0, $HLC, $HLC)",
);

/// 切片 3 的项目库种子的语句（供切片 4 的种子在其后追加）：导入与随手记、一个排队的根任务、一个已完成的根任务与两条尝试记录。
macro_rules! project_seed_slice_3_plus {
    ($($more:expr),* $(,)?) => {
        project_seed_ingest_notes!(
            "INSERT INTO job_task (task_id, kind, subject_id, generation, state, priority, attempts, created_hlc, \
             updated_hlc, root_task_id) \
             VALUES ('0190aaaa-0000-7000-8000-0000000000f1', 'parse', 'doc_11111111111111111111111111111111', 0, \
             'queued', 0, 0, $HLC, $HLC, '0190aaaa-0000-7000-8000-0000000000f1')",
            "INSERT INTO job_task (task_id, kind, subject_id, generation, state, priority, attempts, created_hlc, \
             updated_hlc, root_task_id) \
             VALUES ('0190aaaa-0000-7000-8000-0000000000f3', 'parse', 'doc_22222222222222222222222222222222', 0, \
             'done', 0, 1, $HLC, $HLC, '0190aaaa-0000-7000-8000-0000000000f3')",
            "INSERT INTO job_attempt (attempt_id, task_id, op_id, ordinal, started_hlc, ended_hlc, result, reason) \
             VALUES ('0190aaaa-0000-7000-8000-0000000000a1', '0190aaaa-0000-7000-8000-0000000000f3', \
             '0190aaaa-0000-7000-8000-0000000000a0', 1, $HLC, $HLC, 'interrupted', 'interrupted')",
            "INSERT INTO job_attempt (attempt_id, task_id, op_id, ordinal, started_hlc, ended_hlc, duration_ms, result, \
             sandbox_level, missing, worker_kind, worker_version, parser_id, parser_version, peak_memory, bytes_read, \
             read_charged, output_bytes, warnings, stderr_bytes, exit_kind, exit_code) \
             VALUES ('0190aaaa-0000-7000-8000-0000000000a2', '0190aaaa-0000-7000-8000-0000000000f3', \
             '0190aaaa-0000-7000-8000-0000000000a9', 2, $HLC, $HLC, 12, 'done', 'L3', '[]', 'test_echo', '0.1.0', \
             'clairmap.text', '0.1.0', 4194304, 9, 65536, 512, \
             '{\"truncated\":0,\"nul_removed\":0,\"external_refs\":0,\"hidden_content\":0}', 0, 'exited', 0)",
            $($more,)*
        )
    };
}

/// 排队的解析任务（种子里的任务 ID）。
const QUEUED_TASK: &str = "0190aaaa-0000-7000-8000-0000000000f1";
/// 已完成的解析任务（切片 3 的种子）。
const DONE_TASK: &str = "0190aaaa-0000-7000-8000-0000000000f3";

/// 切片 4 的项目库（`prs`@1）：切片 3 的种子，加解析结果——笔记文档有生效的一代（一个 `paragraph` 块、一个外部引用），
/// 文件文档有一行 `unsupported` 的结果行（没有块）。块 ID 与定位的列按 `modules/parse/store` 的写法。
const PROJECT_SEED_SLICE_4: &[&str] = project_seed_slice_3_plus!(
    "INSERT INTO prs_result (document_id, generation, state, task_id, parser_id, parser_version, \
     detected, encoding, declared_extension, extension_mismatch, quality, blocks, omitted_blocks, \
     omitted_bytes, external_refs, created_hlc, created_by) \
     VALUES ('doc_22222222222222222222222222222222', 0, 'current', '0190aaaa-0000-7000-8000-0000000000f3', \
     'clairmap.text', '1', 'md', 'utf-8', NULL, 0, '[]', 1, 0, 0, 1, $HLC, '$CLIENT')",
    "INSERT INTO prs_block (document_id, generation, seq, block_id, parent_seq, kind, attrs, text, \
     line_start, line_end, source_span, origin) \
     VALUES ('doc_22222222222222222222222222222222', 0, 0, 'blk_55555555555555555555555555555555', NULL, \
     'paragraph', NULL, '口令 Abc123', 1, 1, '{\"start\":0,\"end\":10}', 'native')",
    "INSERT INTO prs_external_ref (document_id, generation, seq, kind, target, block_seq) \
     VALUES ('doc_22222222222222222222222222222222', 0, 0, 'hyperlink', 'http://example.invalid/', 0)",
    "INSERT INTO prs_result (document_id, generation, state, task_id, detected, declared_extension, \
     extension_mismatch, created_hlc, created_by) \
     VALUES ('doc_11111111111111111111111111111111', 0, 'unsupported', '0190aaaa-0000-7000-8000-0000000000f1', \
     'pdf', 'txt', 1, $HLC, '$CLIENT')",
);

/// 切片 3 的项目库（`job`@2）：首次提交的导入与随手记；一个排队的根任务、一个已完成的根任务与它的两条尝试记录
/// （第一次被启动恢复记为 interrupted，第二次成功）。
const PROJECT_SEED_SLICE_3: &[&str] = project_seed_ingest_notes!(
    "INSERT INTO job_task (task_id, kind, subject_id, generation, state, priority, attempts, created_hlc, \
     updated_hlc, root_task_id) \
     VALUES ('0190aaaa-0000-7000-8000-0000000000f1', 'parse', 'doc_11111111111111111111111111111111', 0, \
     'queued', 0, 0, $HLC, $HLC, '0190aaaa-0000-7000-8000-0000000000f1')",
    "INSERT INTO job_task (task_id, kind, subject_id, generation, state, priority, attempts, created_hlc, \
     updated_hlc, root_task_id) \
     VALUES ('0190aaaa-0000-7000-8000-0000000000f3', 'parse', 'doc_22222222222222222222222222222222', 0, \
     'done', 0, 1, $HLC, $HLC, '0190aaaa-0000-7000-8000-0000000000f3')",
    "INSERT INTO job_attempt (attempt_id, task_id, op_id, ordinal, started_hlc, ended_hlc, result, reason) \
     VALUES ('0190aaaa-0000-7000-8000-0000000000a1', '0190aaaa-0000-7000-8000-0000000000f3', \
     '0190aaaa-0000-7000-8000-0000000000a0', 1, $HLC, $HLC, 'interrupted', 'interrupted')",
    "INSERT INTO job_attempt (attempt_id, task_id, op_id, ordinal, started_hlc, ended_hlc, duration_ms, result, \
     sandbox_level, missing, worker_kind, worker_version, parser_id, parser_version, peak_memory, bytes_read, \
     read_charged, output_bytes, warnings, stderr_bytes, exit_kind, exit_code) \
     VALUES ('0190aaaa-0000-7000-8000-0000000000a2', '0190aaaa-0000-7000-8000-0000000000f3', \
     '0190aaaa-0000-7000-8000-0000000000a9', 2, $HLC, $HLC, 12, 'done', 'L3', '[]', 'test_echo', '0.1.0', \
     'clairmap.text', '0.1.0', 4194304, 9, 65536, 512, \
     '{\"truncated\":0,\"nul_removed\":0,\"external_refs\":0,\"hidden_content\":0}', 0, 'exited', 0)",
);

/// 切片 8 的全局库（`prj`@4、`ext`@1）：切片 2b 的种子，加上导入的规则包（一个启用、一个已停用的墓碑）、一条启停与一个全局词典。
const GLOBAL_SEED_SLICE_8: &[&str] = global_seed_prj_v3!(
    "INSERT INTO prj_config (project_id, key, value, created_by, created_hlc) \
     VALUES ('$PROJECT', 'import.on_duplicate', 'remind', '$CLIENT', $HLC)",
    "INSERT INTO prj_config (project_id, key, value, created_by, created_hlc) \
     VALUES ('0190aaaa-0000-7000-8000-0000000000b2', 'display.mask_secrets', 'true', '$CLIENT', $HLC)",
    "INSERT INTO prj_config (project_id, key, value, created_by, created_hlc, updated_by, updated_hlc, deleted) \
     VALUES ('0190aaaa-0000-7000-8000-0000000000b2', 'import.skip_hidden', 'true', '$CLIENT', $HLC, \
     '$CLIENT', $HLC, 1)",
    "INSERT INTO ext_rule_pack (pack_id, version, digest, source, signed, key_id, enabled, rules, created_by, created_hlc) \
     VALUES ('example.custom', '1.0.0', 'cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc', \
     'format_version = 1\nid = \"example.custom\"\nname = \"自定义规则\"\nversion = \"1.0.0\"\nrules = []\n', \
     0, NULL, 1, 0, '$CLIENT', $HLC)",
    "INSERT INTO ext_rule_pack (pack_id, version, digest, source, signed, key_id, enabled, rules, created_by, created_hlc, \
     updated_by, updated_hlc, deleted) \
     VALUES ('example.old', '0.9.0', 'dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd', \
     'format_version = 1\nid = \"example.old\"\n', 0, NULL, 0, 1, '$CLIENT', $HLC, '$CLIENT', $HLC, 1)",
    "INSERT INTO ext_rule_override (rule_ref, enabled, created_by, created_hlc) \
     VALUES ('clairmap.preview', 0, '$CLIENT', $HLC)",
    "INSERT INTO ext_dictionary (dict_id, version, kind, digest, source, signed, enabled, created_by, created_hlc) \
     VALUES ('example.products', '0.1.0', 'product_alias', 'eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee', \
     'format_version = 1\nid = \"example.products\"\n', 0, 1, '$CLIENT', $HLC)",
);

/// 切片 8 的项目库（`prs`@3、`ext`@1）：切片 4 的种子，加上笔记文档的四条提及（生效的三条：普通提及、带附加区间的复合提及、
/// 以复合提及为父的嵌套提及；一条墓碑）、一个文档标签、抽取状态、用过的规则集、一个项目词典、那条抽取任务（`kind = extract`），
/// 以及 `sys_meta` 的 `canon_v` 与 `ontology_revision`（第一次抽取提交时写入）。提及的原文用文档保留段与块里已有的虚构值。
const PROJECT_SEED_SLICE_8: &[&str] = project_seed_slice_3_plus!(
    "INSERT INTO prs_result (document_id, generation, state, task_id, parser_id, parser_version, \
     detected, encoding, declared_extension, extension_mismatch, quality, blocks, omitted_blocks, \
     omitted_bytes, external_refs, created_hlc, created_by) \
     VALUES ('doc_22222222222222222222222222222222', 0, 'current', '0190aaaa-0000-7000-8000-0000000000f3', \
     'clairmap.text', '1', 'md', 'utf-8', NULL, 0, '[]', 1, 0, 0, 1, $HLC, '$CLIENT')",
    "INSERT INTO prs_block (document_id, generation, seq, block_id, parent_seq, kind, attrs, text, \
     line_start, line_end, source_span, origin) \
     VALUES ('doc_22222222222222222222222222222222', 0, 0, 'blk_55555555555555555555555555555555', NULL, \
     'paragraph', NULL, '口令 Abc123', 1, 1, '{\"start\":0,\"end\":10}', 'native')",
    "INSERT INTO prs_external_ref (document_id, generation, seq, kind, target, block_seq) \
     VALUES ('doc_22222222222222222222222222222222', 0, 0, 'hyperlink', 'http://example.invalid/', 0)",
    "INSERT INTO prs_result (document_id, generation, state, task_id, detected, declared_extension, \
     extension_mismatch, created_hlc, created_by) \
     VALUES ('doc_11111111111111111111111111111111', 0, 'unsupported', '0190aaaa-0000-7000-8000-0000000000f1', \
     'pdf', 'txt', 1, $HLC, '$CLIENT')",
    "INSERT INTO job_task (task_id, kind, subject_id, generation, state, priority, attempts, created_hlc, \
     updated_hlc, root_task_id) \
     VALUES ('0190aaaa-0000-7000-8000-0000000000f4', 'extract', 'doc_22222222222222222222222222222222', 0, \
     'done', 0, 1, $HLC, $HLC, '0190aaaa-0000-7000-8000-0000000000f4')",
    "INSERT INTO ext_mention (mention_id, document_id, block_id, span_start, span_end, parts, entity_type, raw, \
     normalized, canon_v, extractor_id, extractor_version, rule, pack_version, confidence, attributes, example, \
     partial, unbound, parent_id, created_by, created_hlc) \
     VALUES ('men_66666666666666666666666666666666', 'doc_22222222222222222222222222222222', \
     'blk_55555555555555555555555555555555', 0, 10, NULL, 'ip', '192.0.2.10', '192.0.2.10', 1, \
     'clairmap.rules', '1', 'clairmap.network/ipv4', '1.0.0', 0.5, '[]', 0, 0, 0, NULL, '$CLIENT', $HLC)",
    "INSERT INTO ext_mention (mention_id, document_id, block_id, span_start, span_end, parts, entity_type, raw, \
     normalized, canon_v, extractor_id, extractor_version, rule, pack_version, confidence, attributes, example, \
     partial, unbound, parent_id, created_by, created_hlc, updated_by, updated_hlc, deleted) \
     VALUES ('men_77777777777777777777777777777777', 'doc_22222222222222222222222222222222', \
     'blk_55555555555555555555555555555555', 7, 13, NULL, 'credential', 'Abc123', NULL, NULL, \
     'clairmap.rules', '1', 'clairmap.credential/password-context', '1.0.0', 0.4, '[]', 0, 0, 0, NULL, \
     '$CLIENT', $HLC, '$CLIENT', $HLC, 1)",
    "INSERT INTO ext_mention (mention_id, document_id, block_id, span_start, span_end, parts, entity_type, raw, \
     normalized, canon_v, extractor_id, extractor_version, rule, pack_version, confidence, attributes, example, \
     partial, unbound, parent_id, created_by, created_hlc) \
     VALUES ('men_99999999999999999999999999999999', 'doc_22222222222222222222222222222222', \
     'blk_55555555555555555555555555555555', 0, 6, \
     '[{\"block_id\":\"blk_55555555555555555555555555555555\",\"span\":{\"start\":7,\"end\":13}}]', \
     'account', '口令' || char(9) || 'Abc123', NULL, NULL, 'clairmap.rules', '1', 'clairmap.credential/account-context', \
     '1.0.0', 0.5, '[{\"name\":\"account_kind\",\"value\":\"os\"}]', 0, 0, 0, NULL, '$CLIENT', $HLC)",
    "INSERT INTO ext_mention (mention_id, document_id, block_id, span_start, span_end, parts, entity_type, raw, \
     normalized, canon_v, extractor_id, extractor_version, rule, pack_version, confidence, attributes, example, \
     partial, unbound, parent_id, created_by, created_hlc) \
     VALUES ('men_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 'doc_22222222222222222222222222222222', \
     'blk_55555555555555555555555555555555', 7, 13, NULL, 'credential', 'Abc123', NULL, NULL, \
     'clairmap.rules', '1', 'clairmap.credential/password-context', '1.0.0', 0.6, '[]', 0, 0, 0, \
     'men_99999999999999999999999999999999', '$CLIENT', $HLC)",
    "INSERT INTO sys_meta (key, value) VALUES ('canon_v', '1')",
    "INSERT INTO sys_meta (key, value) VALUES ('ontology_revision', '1')",
    "INSERT INTO ext_doc_tag (tag_id, document_id, tag, source, rule, pack_version, created_by, created_hlc) \
     VALUES ('dtg_88888888888888888888888888888888', 'doc_22222222222222222222222222222222', \
     'external_ref:hyperlink', 'rule', 'clairmap.web/external-ref', '1.0.0', '$CLIENT', $HLC)",
    "INSERT INTO ext_doc_state (document_id, parse_generation, extract_generation, ruleset_fp, canon_v, \
     engine_version, mentions, suppressed, dropped, truncated, task_id, extracted_hlc, yara_digest, \
     classify_generation, classified_hlc, classify_skipped) \
     VALUES ('doc_22222222222222222222222222222222', 0, 0, \
     'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 1, '1', 1, 2, 0, 0, \
     '0190aaaa-0000-7000-8000-0000000000f4', $HLC, NULL, NULL, NULL, NULL)",
    "INSERT INTO ext_ruleset (ruleset_fp, engine_version, canon_v, ontology_revision, packs, dictionaries, \
     first_used_hlc) \
     VALUES ('aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', '1', 1, 1, '[]', '[]', $HLC)",
    "INSERT INTO ext_project_dict (dict_id, version, kind, digest, source, signed, enabled, created_by, created_hlc) \
     VALUES ('example.internal-suffix', '0.1.0', 'internal_suffix', \
     'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb', \
     'format_version = 1\nid = \"example.internal-suffix\"\n', 0, 1, '$CLIENT', $HLC)",
);

// ---------------------------------------------------------------------------------------------
// 各冻结点的断言
// ---------------------------------------------------------------------------------------------

/// `prj` 第 3 版的全局库种子：项目属性、别名、标签、当前项目上下文与销毁记录都经项目模块的公开接口读得到。
fn check_global_seed_prj_v3(upgraded: &Upgraded) {
    let global = &upgraded.runtime.global;
    let records = project::list_records(global).expect("项目列表");
    let default = records
        .iter()
        .find(|record| record.id == upgraded.project_id)
        .expect("默认项目还在");
    assert!(default.is_default && default.state == ProjectState::Active);
    let other = records
        .iter()
        .find(|record| record.id == OTHER_PROJECT)
        .expect("正式项目还在");
    assert_eq!(other.state, ProjectState::Archived);
    assert_eq!(
        other.attrs.company_name.as_deref(),
        Some("甲乙丙科技有限公司")
    );
    assert_eq!(other.attrs.project_name.as_deref(), Some("年度安全评估"));
    assert_eq!(other.attrs.uscc.as_deref(), Some("91110000MA00000000"));
    assert_eq!(other.aliases, ["甲方"]);
    assert_eq!(other.tags, ["重点"]);
    let current = project::current(global, None).expect("当前项目");
    assert_eq!(current.record.id, OTHER_PROJECT, "当前项目上下文保留");
    let destroyed = project::destroyed_records(global).expect("销毁记录");
    assert_eq!(destroyed.len(), 1);
    assert_eq!(destroyed[0].project_id, DESTROYED_PROJECT);
    assert_eq!(
        (
            destroyed[0].object_count,
            destroyed[0].file_count,
            destroyed[0].byte_count
        ),
        (3, 5, 4096)
    );
}

fn check_slice_1b(upgraded: &Upgraded) {
    check_global_seed_prj_v3(upgraded);
    // 空旧库升级：在迁移时持久化已发布的空图，不由读取命令补写。
    assert_graph_initial_state(upgraded, "current", 1);
    assert_eq!(
        upgraded
            .session
            .db
            .read(crate::modules::graph::projection_status)
            .unwrap()
            .state,
        clairmap_contracts::entity::ProjectionState::Current,
    );
    let engine = upgraded.env.engine();
    let error = engine
        .run_command(
            "entity.show",
            serde_json::json!({
                "project": upgraded.project_id, "id": "ent_0123456789abcdef0123456789abcdef"
            }),
        )
        .expect_err("空图没有这个实体");
    assert_eq!(error.code, clairmap_contracts::cli::ErrorCode::NotFound);
    // 新加入的模块的表都是空的，升级后的库立即可写（新表带五列元数据，HLC 与客户端 ID 由写入口提供）。
    let session = &upgraded.session;
    let batches = ingest::batch_list(
        session,
        &BatchListParams {
            kind: Some(BatchKindFilter::All),
            ..BatchListParams::default()
        },
    )
    .expect("批次列表");
    assert_eq!(batches.total, 0);
    let documents = ingest::document_list(session, &DocListParams::default()).expect("文档列表");
    assert_eq!(documents.page.total, 0);
    assert_eq!(
        session
            .db
            .read(|view| jobs::count(view, JobKind::Parse))
            .expect("任务计数"),
        0
    );
    session
        .db
        .write(OpSpec::new(AuditAction::Import, Via::Cli), |tx| {
            let hlc = tx.hlc_packed();
            let client = tx.client_id().to_string();
            tx.execute(
                "INSERT INTO ing_batch (batch_id, kind, source, on_duplicate, created_by, created_hlc) \
                 VALUES (?1, 'import', NULL, 'append', ?2, ?3)",
                &[
                    crate::infra::db::Param::from(BATCH),
                    crate::infra::db::Param::from(&client),
                    crate::infra::db::Param::from(hlc),
                ],
            )?;
            Ok::<(), SqlError>(())
        })
        .expect("升级后的库可写");
}

fn check_first_commit(upgraded: &Upgraded) {
    check_global_seed_prj_v3(upgraded);
    check_project_seed_first_commit(upgraded);
    check_project_config_added(upgraded);
    check_job_attempt_added(upgraded);
}

/// `prj` 第 4 步（项目层配置 `prj_config`，切片 2b）之前的全局库升级之后：新表对每个项目都是空的，
/// 经项目模块的公开接口可写、写了读得回来（ARC-013）。
fn check_project_config_added(upgraded: &Upgraded) {
    let global = &upgraded.runtime.global;
    for id in [upgraded.project_id.as_str(), OTHER_PROJECT] {
        assert!(
            project::config_values(global, id)
                .expect("项目层配置")
                .is_empty(),
            "升级前没有项目层配置"
        );
    }
    let lock = LifecycleLock::acquire(
        &upgraded.runtime.locations.data_dir.path,
        Duration::from_secs(10),
    )
    .expect("生命周期锁");
    let changed = project::set_config(
        &upgraded.runtime.project_env(),
        &lock,
        &upgraded.project_id,
        "import.on_duplicate",
        Some("remind"),
        AuditAction::ConfigChange,
        AuditDetail::new().id("key", "import.on_duplicate"),
    )
    .expect("升级后的项目层配置可写");
    drop(lock);
    assert!(changed);
    assert_eq!(
        project::config_values(global, &upgraded.project_id).expect("读回"),
        [("import.on_duplicate".to_string(), "remind".to_string())]
    );
}

/// 切片 2b 的数据目录：首次提交的种子都在，项目层配置经项目模块读得到（墓碑不算），并且当前的解析器读得懂存下的值。
fn check_slice_2b(upgraded: &Upgraded) {
    check_global_seed_prj_v3(upgraded);
    check_project_seed_first_commit(upgraded);
    let global = &upgraded.runtime.global;
    let stored =
        project::config_values(global, &upgraded.project_id).expect("默认项目的项目层配置");
    assert_eq!(
        stored,
        [("import.on_duplicate".to_string(), "remind".to_string())]
    );
    let other = project::config_values(global, OTHER_PROJECT).expect("正式项目的项目层配置");
    assert_eq!(
        other,
        [("display.mask_secrets".to_string(), "true".to_string())],
        "墓碑不算"
    );
    let data_dir = upgraded.env.data_dir();
    let no_env = EnvSource::fixed(std::iter::empty());
    let resolved = config::resolve(&data_dir, &no_env, Some(&stored)).expect("合成默认项目的配置");
    assert_eq!(resolved.config.import.on_duplicate, DuplicatePolicy::Remind);
    assert_eq!(
        resolved.source(config::find_key("import.on_duplicate").expect("键")),
        ConfigSource::Project
    );
    let resolved = config::resolve(&data_dir, &no_env, Some(&other)).expect("合成正式项目的配置");
    assert!(resolved.config.display.mask_secrets);
    assert!(!resolved.config.import.skip_hidden, "墓碑不生效");
    check_job_attempt_added(upgraded);
}

/// 首次提交时的项目库种子：批次、文档、随手记、任务都经公开接口读得到。
fn check_project_seed_first_commit(upgraded: &Upgraded) {
    check_project_seed_ingest_notes(upgraded);
    assert_eq!(
        upgraded
            .session
            .db
            .read(|view| jobs::count(view, JobKind::Parse))
            .expect("任务计数"),
        1
    );
}

/// `job` 第 2 步（切片 3：任务状态机的新列与尝试记录表）之前的项目库升级之后：已有的任务原样还在、是自己的根，
/// 新列取缺省值，尝试记录表为空；之后照常入队（sandbox.md 第 12.2 节）。
fn check_job_attempt_added(upgraded: &Upgraded) {
    let session = &upgraded.session;
    let (root, op, counters, attempts) = session
        .db
        .read(|view| {
            let row = view
                .query_opt(
                    "SELECT root_task_id, op_id, depth + tree_children + tree_child_bytes \
                     FROM job_task WHERE task_id = ?1",
                    &[crate::infra::db::Param::from(QUEUED_TASK)],
                    |row| Ok((row.get_text(0)?, row.get_opt_text(1)?, row.get_i64(2)?)),
                )?
                .expect("种子里的任务还在");
            Ok((
                row.0,
                row.1,
                row.2,
                view.query_i64("SELECT count(*) FROM job_attempt", &[])?,
            ))
        })
        .expect("任务表");
    assert_eq!(root, QUEUED_TASK, "旧行的 root_task_id 回填为自身");
    assert_eq!((op, counters, attempts), (None, 0, 0));
}

/// 首次提交时项目库的导入与随手记：批次、文档、随手记都经公开接口读得到（任务另查）。
fn check_project_seed_ingest_notes(upgraded: &Upgraded) {
    let session = &upgraded.session;

    let batches = ingest::batch_list(
        session,
        &BatchListParams {
            kind: Some(BatchKindFilter::All),
            ..BatchListParams::default()
        },
    )
    .expect("批次列表");
    assert_eq!(batches.total, 2);
    let import = batches
        .batches
        .iter()
        .find(|summary| summary.batch.batch_id == BATCH)
        .expect("导入批次");
    assert_eq!(import.batch.kind, "import");
    assert_eq!(import.batch.state, "done");
    assert_eq!(import.batch.source.as_deref(), Some("客户提供"));
    assert_eq!(import.batch.roots, ["D:/资料"]);
    assert_eq!(import.batch.runs, 1);
    assert_eq!(import.counts.imported, 1);
    assert!(
        batches
            .batches
            .iter()
            .any(|summary| summary.batch.batch_id == NOTE_BATCH && summary.batch.kind == "note")
    );

    let documents = ingest::document_list(session, &DocListParams::default()).expect("文档列表");
    assert_eq!(documents.page.total, 2);
    let file = documents
        .documents
        .iter()
        .find(|document| document.document_id == FILE_DOC)
        .expect("文件文档");
    assert_eq!(file.size, 5);
    assert_eq!(file.first_batch_id.as_deref(), Some(BATCH));
    assert_eq!(file.first_file_name.as_deref(), Some("报告.txt"));
    assert_eq!(file.first_method.as_deref(), Some("file"));
    let detail = ingest::document_detail(
        session,
        &DocShowParams {
            document: FILE_DOC.to_string(),
            project: None,
            content: false,
            limit: None,
            offset: None,
        },
    )
    .expect("文档详情");
    let object = detail.object.expect("对象事实");
    assert_eq!(
        (object.key_id.as_str(), object.stored_size),
        ("0123456789abcdef", 96)
    );
    let note = documents
        .documents
        .iter()
        .find(|document| document.document_id == NOTE_DOC)
        .expect("随手记文档");
    assert_eq!(note.first_method.as_deref(), Some("note"));

    // 随手记没有列表接口：按行数核对。
    let (notes, versions) = session
        .db
        .read(|view| {
            Ok((
                view.query_i64("SELECT count(*) FROM nte_note", &[])?,
                view.query_i64("SELECT count(*) FROM nte_note_version", &[])?,
            ))
        })
        .expect("随手记");
    assert_eq!((notes, versions), (1, 1));
}

/// 切片 5 的数据目录（项目库 `ing`@2、`prs`@2）以当前程序打开：切片 4 的种子都在；升级前写下的出处没有“指向容器”的两列
/// （读回为空），块没有记录号；口令本是空表；新加的只读接口照常工作（任务状态里没有 `held`，`parse status` 的三个新计数为 0）。
fn check_slice_5(upgraded: &Upgraded) {
    check_slice_4(upgraded);
    let session = &upgraded.session;
    let provenance = ingest::document_provenance(
        session,
        &DocProvenanceParams {
            document: FILE_DOC.to_string(),
            project: None,
            limit: None,
            offset: None,
        },
    )
    .expect("出处");
    assert!(
        provenance
            .provenance
            .iter()
            .all(|entry| entry.parent_document_id.is_none() && entry.relation.is_none()),
        "升级前写下的出处不指向容器"
    );
    let parts = session
        .db
        .read(|view| {
            parse::detail_parts(
                view,
                NOTE_DOC,
                Some("2026-11-30T08:00:00.000Z"),
                Some((0, 200)),
            )
        })
        .expect("解析摘要");
    let page = parts.content.as_ref().expect("内容页");
    assert_eq!(
        page.blocks[0].locator.record, None,
        "升级前写下的块没有记录号"
    );
    let states = session.db.read(jobs::state_counts).expect("各状态的任务数");
    assert!(
        states
            .iter()
            .all(|(state, _)| *state != jobs::TaskState::Held),
        "升级前没有暂缓的任务"
    );
    let status = session
        .db
        .read(|view| parse::status_report(view, None))
        .expect("parse status");
    assert_eq!(
        (status.awaiting_credentials, status.over_limit, status.held),
        (0, 0, 0)
    );
    let (passwords, block_columns): (i64, i64) = session
        .db
        .read(|view| {
            Ok((
                view.query_i64("SELECT count(*) FROM prs_password", &[])?,
                view.query_i64(
                    "SELECT count(*) FROM pragma_table_info('prs_block') WHERE name = 'record'",
                    &[],
                )?,
            ))
        })
        .expect("口令本");
    assert_eq!(
        (passwords, block_columns),
        (0, 1),
        "口令本是空表，块表有 record 列"
    );
}

/// 切片 5 收口的数据目录（项目库 `ing`@3，`ing_batch_run` 多了 `streams` 列）以当前程序打开：此前的种子都在；升级前写下的
/// 批次经公开接口读回的计数里，备用数据流的个数是新列的缺省值 0，恒等式 `files_seen = imported + duplicate + skipped + failed`
/// 仍成立。
fn check_slice_5b(upgraded: &Upgraded) {
    check_slice_5(upgraded);
    let session = &upgraded.session;
    let report = ingest::batch_report(
        session,
        &BatchShowParams {
            batch: BATCH.to_string(),
            project: None,
            status: None,
            limit: None,
            offset: None,
        },
    )
    .expect("批次报告");
    let counts = &report.counts;
    assert_eq!(counts.streams, 0, "升级前的批次没有备用数据流的计数");
    assert_eq!((counts.files_seen, counts.imported), (1, 1));
    assert_eq!(
        counts.files_seen,
        counts.imported + counts.duplicate + counts.skipped + counts.failed,
        "恒等式仍成立"
    );
    check_attempt_samples_without_slot(upgraded);
}

/// 升级前写下的那条成功尝试（`job` 第 3 步之前，没有 `slot_ms` 列）经耗时估算的取样接口读回：尝试耗时还在，槽位时间为空
/// （估算对它退回 `duration_ms` 加随包的固定开销，见 `modules::parse::estimate::sample_millis`）。
fn check_attempt_samples_without_slot(upgraded: &Upgraded) {
    let samples = upgraded
        .session
        .db
        .read(|view| jobs::recent_successful_attempts(view, "test_echo", 10))
        .expect("成功尝试的样本");
    assert_eq!(
        samples,
        [jobs::AttemptSample {
            subject_id: "doc_22222222222222222222222222222222".to_string(),
            bytes_read: 9,
            duration_ms: Some(12),
            slot_ms: None,
        }]
    );
}

/// 切片 5 修复的数据目录（项目库 `job`@3，`job_attempt` 多了 `slot_ms` 列）以当前程序打开：此前的种子都在，升级前的
/// 成功尝试没有槽位时间。
fn check_slice_5c(upgraded: &Upgraded) {
    check_slice_5b(upgraded);
}

/// 切片 5 修复之后的数据目录以当前程序打开都会建出 OCR 缓存表；切片 7 的数据目录（项目库 `prs`@3）也是。
/// 此前的种子都在，缓存是空的（升级不凭空写缓存）。
fn check_slice_7(upgraded: &Upgraded) {
    check_slice_5c(upgraded);
    let stats = upgraded
        .session
        .db
        .read(parse::ocr_cache_stats)
        .expect("OCR 缓存统计");
    assert_eq!(stats, (0, 0, 0));
}

/// 切片 8 的数据目录（项目库与全局库各多 `ext`@1）以当前程序打开：此前的种子都在；`ext_` 各表的种子行按行读得回来，
/// 队列里多出的 `extract` 任务不影响解析任务的计数。
fn check_slice_8(upgraded: &Upgraded) {
    check_slice_7(upgraded);
    let session = &upgraded.session;
    let (live, retired, tags, states, rulesets, dicts, extract_tasks, parse_tasks) = session
        .db
        .read(|view| {
            Ok((
                view.query_i64("SELECT count(*) FROM ext_mention WHERE deleted = 0", &[])?,
                view.query_i64("SELECT count(*) FROM ext_mention WHERE deleted = 1", &[])?,
                view.query_i64("SELECT count(*) FROM ext_doc_tag", &[])?,
                view.query_i64("SELECT count(*) FROM ext_doc_state", &[])?,
                view.query_i64("SELECT count(*) FROM ext_ruleset", &[])?,
                view.query_i64("SELECT count(*) FROM ext_project_dict", &[])?,
                jobs::count(view, JobKind::Extract)?,
                jobs::count(view, JobKind::Parse)?,
            ))
        })
        .expect("项目库的 ext 表");
    assert_eq!(
        (live, retired, tags, states, rulesets, dicts),
        (3, 1, 1, 1, 1, 1)
    );
    assert_eq!((extract_tasks, parse_tasks), (1, 2));
    // 抽取模块的只读接口在升级后的库上可用：种子里的抽取一节（任务、规则集指纹、按类型的提及数、标签）。
    let extraction = session
        .db
        .read(|view| crate::modules::extract::document_extraction(view, NOTE_DOC))
        .expect("抽取一节")
        .expect("种子文档抽取过");
    assert_eq!(extraction.state.as_deref(), Some("done"));
    assert_eq!(extraction.ruleset.as_deref(), Some("a".repeat(64).as_str()));
    assert_eq!(
        extraction.mentions,
        [
            clairmap_contracts::extract_cmd::TypeCount {
                entity_type: clairmap_contracts::ontology::EntityType::Account,
                count: 1,
            },
            clairmap_contracts::extract_cmd::TypeCount {
                entity_type: clairmap_contracts::ontology::EntityType::Credential,
                count: 1,
            },
            clairmap_contracts::extract_cmd::TypeCount {
                entity_type: clairmap_contracts::ontology::EntityType::Ip,
                count: 1,
            },
        ],
        "生效的三条提及按类型（墓碑不算）"
    );
    assert_eq!(extraction.tags, ["external_ref:hyperlink"]);
    assert_eq!(extraction.suppressed, 2);
    assert!(!extraction.truncated && !extraction.classified);
    // 带附加区间的复合提及与以它为父的嵌套提及：`mention show` 读得出附加区间、证据与子提及。
    let detail = session
        .db
        .read(|view| {
            crate::modules::extract::mention_detail(
                view,
                "men_99999999999999999999999999999999",
                false,
            )
        })
        .expect("提及详情")
        .expect("有这条提及");
    assert_eq!(detail.mention.parts.len(), 1);
    assert_eq!(detail.evidence.len(), 2);
    assert_eq!(detail.children.len(), 1);
    assert_eq!(
        detail.children[0].id,
        "men_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    );
    // `sys_meta` 的两个键（第一次抽取提交时写入的）。
    let meta = session
        .db
        .read(|view| {
            Ok((
                crate::infra::db::meta_get(view, "canon_v")?,
                crate::infra::db::meta_get(view, "ontology_revision")?,
            ))
        })
        .expect("库元信息");
    assert_eq!(meta, (Some("1".to_string()), Some("1".to_string())));
    let (packs, overrides, dictionaries) = upgraded
        .runtime
        .global
        .read(|view| {
            Ok((
                view.query_i64("SELECT count(*) FROM ext_rule_pack", &[])?,
                view.query_i64("SELECT count(*) FROM ext_rule_override", &[])?,
                view.query_i64("SELECT count(*) FROM ext_dictionary", &[])?,
            ))
        })
        .expect("全局库的 ext 表");
    assert_eq!((packs, overrides, dictionaries), (2, 1, 1));
}

/// `ext` 模块的八张表都存在且是空的（升级只建表，不凭空写行）：项目库五张、全局库三张。
fn check_ext_tables_are_empty(upgraded: &Upgraded) {
    let project = upgraded
        .session
        .db
        .read(|view| {
            let count = |table: &str| view.query_i64(&format!("SELECT count(*) FROM {table}"), &[]);
            Ok((
                count("ext_mention")?,
                count("ext_doc_tag")?,
                count("ext_doc_state")?,
                count("ext_ruleset")?,
                count("ext_project_dict")?,
            ))
        })
        .expect("项目库的 ext 表");
    assert_eq!(project, (0, 0, 0, 0, 0));
    let global = upgraded
        .runtime
        .global
        .read(|view| {
            let count = |table: &str| view.query_i64(&format!("SELECT count(*) FROM {table}"), &[]);
            Ok((
                count("ext_rule_pack")?,
                count("ext_rule_override")?,
                count("ext_dictionary")?,
            ))
        })
        .expect("全局库的 ext 表");
    assert_eq!(global, (0, 0, 0));
    // 原有数据不变：解析任务还是两条。
    assert_eq!(
        upgraded
            .session
            .db
            .read(|view| jobs::count(view, JobKind::Parse))
            .expect("任务计数"),
        2
    );
}

/// M2 第一包的数据目录（两库的 `llm`@1，在切片 8 之上）；更早的数据目录升级后建出空的 `llm` 表：没有模型配置，
/// 默认项目里也没有候选，语义分析不会运行（LLM-008：没有模型时与基线一致）。切片 8 的种子与断言照样成立。
fn check_m2_llm(upgraded: &Upgraded) {
    check_slice_8(upgraded);
    check_llm_tables_are_empty(upgraded);
}

/// `llm` 模块在两个库里的表都是空的：没有模型配置，默认项目里的种子文档没有候选。
fn check_llm_tables_are_empty(upgraded: &Upgraded) {
    let configs = crate::modules::llm::config::list(&upgraded.runtime.global).expect("模型配置");
    assert!(configs.configs.is_empty() && configs.default.is_none());
    let candidates = upgraded
        .session
        .db
        .read(|view| crate::modules::llm::candidates_of_document(view, NOTE_DOC))
        .expect("候选");
    assert!(candidates.is_empty());
}

/// 切片 4 的数据目录（项目库 `prs`@1）以当前程序打开：此前的种子都在；解析结果经 `modules::parse` 的只读接口读得回来
/// （生效的一代：解析器、识别出的格式、一个块、一个外部引用；`unsupported` 的一行没有块）。
fn check_slice_4(upgraded: &Upgraded) {
    check_slice_3(upgraded);
    let session = &upgraded.session;
    let parts = session
        .db
        .read(|view| {
            parse::detail_parts(
                view,
                NOTE_DOC,
                Some("2026-11-30T08:00:00.000Z"),
                Some((0, 200)),
            )
        })
        .expect("解析摘要");
    let summary = parts.parse.as_ref().expect("笔记文档有生效的一代");
    assert_eq!(summary.state, "current");
    assert_eq!(summary.parser_id.as_deref(), Some("clairmap.text"));
    assert_eq!(summary.parser_version.as_deref(), Some("1"));
    assert_eq!(summary.detected.as_deref(), Some("md"));
    assert_eq!(
        summary.encoding,
        Some(clairmap_contracts::ir::TextEncoding::Utf8)
    );
    assert_eq!(summary.blocks, 1);
    assert!(!summary.extension_mismatch);
    let chain = parts.chain.as_ref().expect("处理链");
    assert_eq!(chain.imported_at, "2026-11-30T08:00:00.000Z");
    assert_eq!(chain.attempts.len(), 2, "两次尝试：interrupted 与 done");
    let page = parts.content.as_ref().expect("内容页");
    assert_eq!(page.blocks.len(), 1);
    assert_eq!(page.page.total, 1);
    assert!(
        page.blocks[0].text.contains("Abc123"),
        "块的文本是资料内容，原样读回"
    );
    let states = session
        .db
        .read(|view| parse::document_parse_states(view, &[FILE_DOC.to_string()]))
        .expect("解析状态");
    assert_eq!(
        states,
        [(FILE_DOC.to_string(), "pending".to_string())],
        "文件文档的任务仍在排队（没有 done 的结果行）"
    );
    let unsupported = session
        .db
        .read(|view| parse::detail_parts(view, FILE_DOC, None, None))
        .expect("解析摘要");
    let row = unsupported.parse.as_ref().expect("unsupported 的一行");
    assert_eq!(row.state, "unsupported");
    assert_eq!(row.detected.as_deref(), Some("pdf"));
    assert!(row.extension_mismatch, ".txt 实为 PDF");
    assert_eq!(row.blocks, 0);
}

/// 切片 3 的数据目录（项目库 `job`@2，带尝试记录）以当前程序打开：此前的种子都在；任务与尝试记录按行读得回来
/// （任务队列与尝试记录还没有列表接口，按行核对）。
fn check_slice_3(upgraded: &Upgraded) {
    check_global_seed_prj_v3(upgraded);
    check_project_seed_ingest_notes(upgraded);
    let session = &upgraded.session;
    assert_eq!(
        session
            .db
            .read(|view| jobs::count(view, JobKind::Parse))
            .expect("任务计数"),
        2
    );
    let attempts: Vec<(i64, String, Option<String>, Option<String>)> = session
        .db
        .read(|view| {
            view.query_all(
                "SELECT ordinal, result, reason, sandbox_level FROM job_attempt WHERE task_id = ?1 \
                 ORDER BY ordinal",
                &[crate::infra::db::Param::from(DONE_TASK)],
                |row| {
                    Ok((
                        row.get_i64(0)?,
                        row.get_text(1)?,
                        row.get_opt_text(2)?,
                        row.get_opt_text(3)?,
                    ))
                },
            )
        })
        .expect("尝试记录");
    assert_eq!(
        attempts,
        [
            (
                1,
                "interrupted".to_string(),
                Some("interrupted".to_string()),
                None
            ),
            (2, "done".to_string(), None, Some("L3".to_string())),
        ]
    );
}

// ---------------------------------------------------------------------------------------------
// 框架
// ---------------------------------------------------------------------------------------------

/// 全局库当前的模块集合（含 `sys`），按执行顺序。
fn current_global() -> Vec<&'static ModuleMigrations> {
    std::iter::once(&SYS)
        .chain(project::global_db_modules())
        .collect()
}

/// 项目库当前的模块集合（含 `sys`），按执行顺序。
fn current_project(kind: &DbKind) -> Vec<&'static ModuleMigrations> {
    std::iter::once(&SYS)
        .chain(project_db_modules(kind))
        .collect()
}

/// 模块集合的版本：（模块键，步数）。
fn versions_of(modules: &[&ModuleMigrations]) -> Vec<(&'static str, u32)> {
    modules
        .iter()
        .map(|module| {
            (
                module.module,
                u32::try_from(module.steps.len()).expect("步数"),
            )
        })
        .collect()
}

fn version_in(versions: Versions, module: &str) -> u32 {
    versions
        .iter()
        .find(|(key, _)| *key == module)
        .map_or(0, |(_, version)| *version)
}

/// 按冻结点截取当前模块集合：每个模块只保留前 N 步，N 为 0 的模块不出现。顺序沿用当前的执行顺序，`sys` 在最前。
fn frozen_modules(
    current: &[&'static ModuleMigrations],
    frozen: Versions,
) -> Vec<ModuleMigrations> {
    for (key, _) in frozen {
        assert!(
            current.iter().any(|module| module.module == *key),
            "冻结点里的模块 {key} 不在当前的模块集合里"
        );
    }
    assert!(version_in(frozen, SYS.module) >= 1, "冻结点必须列出 sys");
    current
        .iter()
        .filter_map(|module| {
            let version = usize::try_from(version_in(frozen, module.module)).expect("版本");
            assert!(
                version <= module.steps.len(),
                "冻结点里 {} 的版本 {version} 高于程序",
                module.module
            );
            (version > 0).then(|| ModuleMigrations {
                module: module.module,
                tables: module.tables,
                steps: &module.steps[..version],
            })
        })
        .collect()
}

/// 用种子 SQL 写业务行：一次 `Db::write`（记一条 `action` 事件，`target` 是 [`SEED_TARGET`]）。占位符：
/// `$CLIENT`（本事务的客户端 ID）、`$HLC`（本事务的打包 HLC）、`$PROJECT`（默认项目 ID）。
fn seed(db: &Db, action: AuditAction, statements: &[&str], project_id: &str) {
    db.write(OpSpec::new(action, Via::Cli).target(SEED_TARGET), |tx| {
        let client = tx.client_id().to_string();
        let hlc = tx.hlc_packed().to_string();
        for statement in statements {
            let sql = statement
                .replace("$CLIENT", &client)
                .replace("$HLC", &hlc)
                .replace("$PROJECT", project_id);
            tx.execute(&sql, &[])?;
        }
        Ok::<(), SqlError>(())
    })
    .unwrap_or_else(|error| panic!("种子数据写不进去：{error:?}"));
}

/// 库里的迁移事件：（模块，起，止，是否备份），按序号。
fn migrations(db: &Db) -> Vec<(String, u64, u64, bool)> {
    list_events(db)
        .expect("读事件")
        .into_iter()
        .filter(|event| event.action == "db_migrate")
        .map(|event| {
            let detail = event.detail.expect("迁移事件带 detail");
            (
                detail["module"].as_str().expect("模块").to_string(),
                detail["from_version"].as_u64().expect("起"),
                detail["to_version"].as_u64().expect("止"),
                detail["backup"].as_bool().expect("备份标志"),
            )
        })
        .collect()
}

/// 升级应当补上的步骤：当前模块集合里，冻结点之后的每一步，按执行顺序。
fn expected_upgrade(current: &[&ModuleMigrations], frozen: Versions) -> Vec<(String, u64, u64)> {
    let mut steps = Vec::new();
    for module in current {
        let from = version_in(frozen, module.module);
        for to in from + 1..=u32::try_from(module.steps.len()).expect("步数") {
            steps.push((module.module.to_string(), u64::from(to - 1), u64::from(to)));
        }
    }
    steps
}

/// `dir/backups` 下这个库的迁移前备份。
fn backups(dir: &Path, file: &str) -> Vec<String> {
    match fs::read_dir(dir.join("backups")) {
        Ok(entries) => entries
            .map(|entry| {
                entry
                    .expect("目录项")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .filter(|name| {
                name.starts_with(&format!("{file}.")) && name.ends_with(".pre-migrate.bak")
            })
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// 升级之后的状态：运行时（全局库已升级）、默认项目的读会话（项目库已升级）。
struct Upgraded {
    /// 默认项目的读会话。
    session: ProjectSession,
    /// 运行时。
    runtime: Runtime,
    /// 默认项目 ID。
    project_id: String,
    /// 临时目录（最后释放）。
    env: Env,
}

/// 已应用的迁移与逐步审计在顺序打开和并发打开时都只记一次。
fn assert_migration_audit(
    what: &str,
    db: &Db,
    current: &[&ModuleMigrations],
    frozen: Versions,
    before: usize,
) {
    let expected = expected_upgrade(current, frozen);
    let events = migrations(db);
    // 每一步迁移恰好一条事件：库里一共有当前全部步数那么多。
    let total: usize = current.iter().map(|module| module.steps.len()).sum();
    assert_eq!(events.len(), total, "{what}：{events:?}");
    let upgrade: Vec<(String, u64, u64)> = events[before..]
        .iter()
        .map(|(module, from, to, _)| (module.clone(), *from, *to))
        .collect();
    assert_eq!(upgrade, expected, "{what}：升级补上的步骤");
    assert!(
        events[before..].iter().all(|(_, _, _, backup)| *backup),
        "{what}：升级的每一步都标明做过备份：{events:?}"
    );
}

/// 一个库按冻结点单次升级的前后对照。
fn assert_upgraded(
    what: &str,
    db: &Db,
    (dir, file): (&Path, &str),
    current: &[&ModuleMigrations],
    frozen: Versions,
    before: usize,
    interrupted: bool,
) {
    assert_migration_audit(what, db, current, frozen, before);
    let expected = expected_upgrade(current, frozen);
    let (partial, found): (Vec<_>, Vec<_>) = backups(dir, file)
        .into_iter()
        .partition(|name| name.contains("-partial."));
    assert_eq!(
        found.len(),
        usize::from(!expected.is_empty()),
        "{what}：有待迁移项才备份，且只备份一次：{found:?}"
    );
    // 途中被打断、已有步骤提交的，续跑前另留一份部分快照（storage.md 第 6.4 节）。
    assert_eq!(
        partial.len(),
        usize::from(interrupted),
        "{what}：{partial:?}"
    );
    assert!(
        matches!(verify_chain(db).expect("校验"), ChainVerdict::Intact { .. }),
        "{what}：审计链完整"
    );
    let modules: Vec<&ModuleMigrations> = current
        .iter()
        .copied()
        .filter(|module| module.module != SYS.module)
        .collect();
    let problems = db
        .read(|view| lint_schema(view, &modules))
        .expect("结构检查");
    assert!(problems.is_empty(), "{what}：{problems:?}");
    assert!(
        list_events(db)
            .expect("读事件")
            .iter()
            .any(|event| event.target.as_deref() == Some(SEED_TARGET)),
        "{what}：种子写入时的审计事件还在"
    );
}

/// 按冻结点建出旧版本的数据目录，用当前程序打开（升级），做统一断言与冻结点自己的断言，最后再打开一次确认不再迁移。
fn run_point(name: &str) {
    run_point_with(name, None);
}

/// 同 [`run_point`]，另在升级之后、再次打开之前执行调用方附加的断言 `extra`（只读）。同一个冻结点可以有多条升级测试
/// （各带自己的附加断言），所以这个变体与 `run_point(<名称>)` 一样要经 `nfr_006_freeze_points_are_append_only_…` 核对。
fn run_point_with(name: &str, extra: Option<fn(&Upgraded)>) {
    run_point_with_legacy(name, None, extra, None, None);
}

type LegacyProjectSeed = fn(
    &Db,
    &crate::infra::crypto::keystore::ProjectKeys,
    &crate::infra::crypto::keystore::ClientIdentity,
    &str,
);

fn run_point_with_legacy(
    name: &str,
    legacy: Option<LegacyProjectSeed>,
    extra: Option<fn(&Upgraded)>,
    fixture_parent: Option<&Path>,
    before_upgrade: Option<fn(&Env, &str)>,
) {
    let point = FREEZE_POINTS
        .iter()
        .find(|point| point.name == name)
        .unwrap_or_else(|| panic!("没有冻结点 {name}"));
    let env = fixture_parent.map_or_else(Env::new, Env::new_in);
    if fixture_parent.is_some() {
        clairmap_platform::ensure_private_dir(&env.root()).expect("收紧验收夹具根目录权限");
    }
    let data_dir = env.data_dir();
    let project_id = uuid_v7().expect("项目 ID");
    let project_dir = project::project_dir(&data_dir, &project_id);
    let kind = DbKind::Project {
        project_id: project_id.clone(),
    };

    // 1. 旧版本的数据目录：真实的主密钥、客户端记录与项目密钥，两个库各自停在冻结点的版本，写入种子数据。
    let (global_before, project_before) = {
        let master = create_master_key(&env.key_dir()).expect("主密钥");
        let client = create_client(&data_dir, &master).expect("客户端记录");
        let global_modules = frozen_modules(&current_global(), point.global);
        let global_refs: Vec<&ModuleMigrations> = global_modules.iter().collect();
        let global = Db::open(
            &data_dir.join(crate::runtime::GLOBAL_DB_FILE),
            &master.global_db_key(),
            OpenOptions::new(DbKind::Global, client.client_id()),
            Arc::new(SqlAuditor::new()),
            &global_refs,
        )
        .expect("按冻结点建全局库");
        seed(
            &global,
            AuditAction::ProjectCreate,
            point.seed_global,
            &project_id,
        );

        fs::create_dir_all(&project_dir).expect("项目目录");
        let keys = create_project_keys(&master, &project_dir, &project_id).expect("项目密钥");
        let project_modules = frozen_modules(&current_project(&kind), point.project);
        let project_refs: Vec<&ModuleMigrations> = project_modules.iter().collect();
        let project_db = Db::open(
            &project_dir.join(project::PROJECT_DB_FILE),
            &keys.db_key(),
            OpenOptions::new(kind.clone(), client.client_id()),
            Arc::new(SqlAuditor::new()),
            &project_refs,
        )
        .expect("按冻结点建项目库");
        seed(
            &project_db,
            AuditAction::Import,
            point.seed_project,
            &project_id,
        );
        if let Some(legacy) = legacy {
            legacy(&project_db, &keys, &client, &project_id);
        }
        if point.name == "pipeline_failure" {
            project_db
                .read(|view| {
                    let status = crate::modules::search::status(view)?;
                    assert_eq!(status.failed_by_reason[0].reason, "internal");
                    Ok(())
                })
                .expect("索引状态可只读查询旧失败目标");
        }
        if point.name == "m2b_relaxed" {
            // ing@3 尚无物化表；真正只读的搜索路径仍应接受原有事实。
            use crate::modules::ingest;
            project_db
                .read(|view| {
                    assert!(ingest::search_document(view, NOTE_DOC)?);
                    assert!(ingest::location_document(view, NOTE_DOC)?.is_some());
                    assert!(
                        ingest::search_document_ids(view, "", 10)?
                            .iter()
                            .any(|id| id == NOTE_DOC)
                    );
                    Ok(())
                })
                .expect("v3 只读查询不依赖新表");
        }
        assert!(
            backups(&data_dir, "global.db").is_empty()
                && backups(&project_dir, "project.db").is_empty(),
            "新建的库首次迁移不备份"
        );
        (migrations(&global).len(), migrations(&project_db).len())
    };

    if fixture_parent.is_some() {
        // 两个旧库均已关闭。交给独立的新版 CLI 做首次升级。
        let keys =
            clairmap_platform::check_private_dir(&env.key_dir()).expect("核对夹具密钥目录权限");
        assert!(keys.is_ok(), "夹具密钥目录及其文件须通过权限检查");
        fs::write(env.root().join("project-id.txt"), format!("{project_id}\n"))
            .expect("登记夹具项目 ID");
        let root = env.keep();
        println!("夹具目录名 {}", root.file_name().unwrap().to_string_lossy());
        return;
    }

    if name == "m2_llm_adaptation" {
        // 桌面上只读命令不升级，旧库照样能搜。
        let engine = env.engine().with_via(Via::Gui);
        let lookup = engine
            .run_command(
                "search.text",
                serde_json::json!({"project": project_id, "query": "报告"}),
            )
            .expect("只读查询旧库");
        assert_eq!(lookup.data["projects"][0]["state"], "unbuilt");
        assert!(backups(&project_dir, "project.db").is_empty());
    }

    if let Some(before_upgrade) = before_upgrade {
        before_upgrade(&env, &project_id);
    }
    // 正式打开之前已经有部分快照，说明升级被打断后又续跑过；这一次打开沿用它，不再多留。
    let interrupted = backups(&project_dir, "project.db")
        .iter()
        .any(|name| name.contains("-partial."));

    // 2. 用当前程序打开：运行时升级全局库，打开项目会话升级项目库。
    let (runtime, _) = env.open().expect("当前程序打开旧数据目录");
    let session =
        project::open_session_for_read(&runtime.project_env(), &project_id).expect("打开默认项目");
    let upgraded = Upgraded {
        session,
        runtime,
        project_id: project_id.clone(),
        env,
    };

    // 3. 统一断言与冻结点自己的断言。
    assert_upgraded(
        "全局库",
        &upgraded.runtime.global,
        (&data_dir, "global.db"),
        &current_global(),
        point.global,
        global_before,
        false,
    );
    assert_upgraded(
        "项目库",
        &upgraded.session.db,
        (&project_dir, "project.db"),
        &current_project(&kind),
        point.project,
        project_before,
        interrupted,
    );
    assert_eq!(
        mention_status_index_count(&upgraded.session.db),
        1,
        "{name}"
    );
    if legacy.is_none() {
        (point.check)(&upgraded);
    }
    if let Some(extra) = extra {
        extra(&upgraded);
    }

    // 4. 再次打开：不再迁移、不再备份。
    let Upgraded {
        session,
        runtime,
        env,
        ..
    } = upgraded;
    let counts = (
        migrations(&runtime.global).len(),
        migrations(&session.db).len(),
    );
    let backup_counts = (
        backups(&data_dir, "global.db").len(),
        backups(&project_dir, "project.db").len(),
    );
    drop(session);
    drop(runtime);
    let (runtime, _) = env.open().expect("再次打开");
    let session =
        project::open_session_for_read(&runtime.project_env(), &project_id).expect("再次打开项目");
    assert_eq!(
        (
            migrations(&runtime.global).len(),
            migrations(&session.db).len()
        ),
        counts,
        "再次打开不再迁移"
    );
    assert_eq!(
        (
            backups(&data_dir, "global.db").len(),
            backups(&project_dir, "project.db").len()
        ),
        backup_counts,
        "再次打开不再备份"
    );
    drop(session);
    drop(runtime);
    drop(env);
}

// ---------------------------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------------------------

/// 防遗忘：清单里最后一个冻结点与当前的模块集合逐模块同步数（模块集合也相同）。失败时按本文件开头“防遗忘”一节补冻结点。
#[test]
fn nfr_006_the_latest_freeze_point_matches_the_current_module_set() {
    let latest = FREEZE_POINTS.last().expect("至少一个冻结点");
    let kind = DbKind::Project {
        project_id: "0190aaaa-0000-7000-8000-0000000000b1".to_string(),
    };
    for (what, current, frozen) in [
        ("全局库", versions_of(&current_global()), latest.global),
        (
            "项目库",
            versions_of(&current_project(&kind)),
            latest.project,
        ),
    ] {
        let mut frozen: Vec<(&str, u32)> = frozen.to_vec();
        let mut current = current;
        frozen.sort_unstable();
        current.sort_unstable();
        assert_eq!(
            frozen, current,
            "{what}的模块集合变了（{}）：把它之前的状态补成带种子数据的冻结点，并在清单末尾追加与当前状态一致的冻结点\
             （infra/db/tests/upgrade.rs 开头的“防遗忘”一节）",
            latest.name
        );
    }
}

/// 清单本身：名称唯一且可作测试名的一段；版本只增不减；每个库都列出 `sys`，所有模块都在当前集合里。
#[test]
fn nfr_006_freeze_points_are_well_formed_and_in_order() {
    let kind = DbKind::Project {
        project_id: "0190aaaa-0000-7000-8000-0000000000b1".to_string(),
    };
    let mut names = Vec::new();
    for point in FREEZE_POINTS {
        assert!(
            point
                .name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'),
            "{}",
            point.name
        );
        assert!(!names.contains(&point.name), "冻结点重名：{}", point.name);
        names.push(point.name);
        // 截取本身会检查模块存在、版本不高于程序、列出了 sys。
        frozen_modules(&current_global(), point.global);
        frozen_modules(&current_project(&kind), point.project);
    }
    let point = |name| {
        FREEZE_POINTS
            .iter()
            .find(|point| point.name == name)
            .unwrap()
    };
    for pair in FREEZE_POINTS.windows(2) {
        let later = &pair[1];
        // 两条线都冻结了独立的项目库。分别从共同父点升级，再汇入合并后的冻结点。
        let parents = match later.name {
            "risk_1" => vec![point("pipeline_current")],
            "navigation_classify_risk" => vec![&pair[0], point("navigation_classify")],
            "graph_xref" => vec![point("navigation_classify_risk")],
            "risk_2" => vec![point("navigation_classify_risk")],
            "graph_xref_risk_totals" => vec![point("graph_xref"), point("risk_3")],
            "entity_page_keys" => vec![point("counted_values")],
            "reading_revision_entity_page_keys" => {
                vec![point("reading_revision"), point("entity_page_keys")]
            }
            _ => vec![&pair[0]],
        };
        for parent in parents {
            for (old, new) in [
                (parent.global, later.global),
                (parent.project, later.project),
            ] {
                for (module, version) in old {
                    assert!(
                        version_in(new, module) >= *version,
                        "{} 到 {} 的 {module} 版本变小了",
                        parent.name,
                        later.name
                    );
                }
            }
        }
    }
}

/// 防遗忘（续）：冻结点清单只追加——与 [`PINNED`] 逐项一致（名称、两个库的版本、种子摘要）；每个冻结点都有自己的
/// `nfr_006_upgrade_from_<名称>_…` 测试，并且那个测试调用的正是 `run_point(<名称>)`。只比对“最后一个点等于当前状态”挡不住
/// 直接把最后一个点改成新版本，也发现不了追加了冻结点却忘了写测试。
#[test]
fn nfr_006_freeze_points_are_append_only_and_each_has_its_upgrade_test() {
    let listed: Vec<(&str, Versions, Versions, u64)> = FREEZE_POINTS
        .iter()
        .map(|point| (point.name, point.global, point.project, seed_digest(point)))
        .collect();
    for (index, pinned) in PINNED.iter().enumerate() {
        let actual = listed.get(index);
        assert_eq!(
            actual,
            Some(pinned),
            "冻结点 {} 与登记的不一致：已登记的冻结点（版本与种子）不得修改，新的状态要在清单末尾追加新的冻结点\
             （infra/db/tests/upgrade.rs 开头的“防遗忘”一节）。当前清单：{listed:#x?}",
            pinned.0
        );
    }
    assert_eq!(
        listed.len(),
        PINNED.len(),
        "清单末尾追加了冻结点：把它登记进 PINNED（当前清单：{listed:#x?}）"
    );

    const SOURCE: &str = include_str!("upgrade.rs");
    for point in FREEZE_POINTS {
        let header = format!("fn nfr_006_upgrade_from_{}_", point.name);
        let start = SOURCE
            .find(&header)
            .unwrap_or_else(|| panic!("冻结点 {} 没有自己的升级测试（{header}…）", point.name));
        let body = &SOURCE[start..];
        let call = body
            .find("run_point")
            .map(|at| &body[at..])
            .unwrap_or_default();
        assert!(
            call.starts_with(&format!("run_point({:?})", point.name))
                || call.starts_with(&format!("run_point_with({:?},", point.name)),
            "{header}… 应调用 run_point({:?}) 或 run_point_with({:?}, …)",
            point.name,
            point.name
        );
    }
}

/// 切片 1b 的项目库（只有审计模块）升级到当前：新模块各补一步，旧事件与链完整，新表为空且立即可写。
#[test]
fn nfr_006_upgrade_from_slice_1b_keeps_audit_and_adds_the_new_modules() {
    run_point("slice_1b");
}

/// 首次提交（4ba450e）的数据目录升级到当前：项目注册表、批次、文档、随手记、任务都经公开接口读得到。
#[test]
fn nfr_006_upgrade_from_first_commit_keeps_registry_ingest_notes_and_jobs() {
    run_point("first_commit");
}

/// 切片 2b 的数据目录（全局库 `prj`@4，带项目层配置）以当前程序打开：项目层配置与此前的种子都经公开接口读得到。
#[test]
fn nfr_006_upgrade_from_slice_2b_keeps_project_layer_config() {
    run_point("slice_2b");
}

/// 切片 3 的数据目录（项目库 `job`@2，带尝试记录）以当前程序打开：任务、尝试记录与此前的种子都读得到。
#[test]
fn nfr_006_upgrade_from_slice_3_keeps_jobs_and_attempts() {
    run_point("slice_3");
}

/// 切片 4 的数据目录（项目库 `prs`@1，带解析结果）以当前程序打开：解析结果与此前的种子都读得到。
#[test]
fn nfr_006_upgrade_from_slice_4_keeps_parse_results() {
    run_point("slice_4");
}

#[test]
fn nfr_006_upgrade_from_slice_5_keeps_provenance_blocks_and_an_empty_password_book() {
    run_point("slice_5");
}

/// 切片 5 收口的数据目录（项目库 `ing`@3、`job`@2）以当前程序打开：`job` 迁移到第 3 步，此前的种子与断言都成立，成功尝试的
/// 槽位时间为空。
#[test]
fn nfr_006_upgrade_from_slice_5b_keeps_batch_counts_and_adds_the_stream_counter() {
    run_point("slice_5b");
}

/// 切片 5 修复的数据目录（项目库 `job`@3）以当前程序打开：`prs` 迁移到第 3 步（OCR 缓存表），此前的种子与断言都成立。
#[test]
fn nfr_006_upgrade_from_slice_5c_keeps_attempts_and_adds_the_slot_time() {
    run_point("slice_5c");
}

/// 切片 7 的数据目录（项目库 `prs`@3）以当前程序打开：两个库各补 `ext` 与 `llm` 的第 1 步迁移，此前的种子与断言都成立，OCR 缓存是空的。
#[test]
fn nfr_006_upgrade_from_slice_7_keeps_everything_and_has_an_empty_ocr_cache() {
    run_point("slice_7");
}

/// 切片 7 的数据目录（没有 `ext` 模块）升级到当前：项目库与全局库的 `ext_` 表建出来且是空的，原有数据不变。
#[test]
fn nfr_006_upgrade_from_slice_7_creates_empty_ext_tables() {
    run_point_with("slice_7", Some(check_ext_tables_are_empty));
}

/// 切片 8 的数据目录（项目库与全局库各 `ext`@1）以当前程序打开：两个库各补 `llm` 的第 1 步迁移，`ext_` 各表的种子行都在。
#[test]
fn nfr_006_upgrade_from_slice_8_keeps_mentions_tags_states_and_rule_packs() {
    run_point("slice_8");
}

/// 切片 8 的数据目录（没有 `llm` 模块）升级到当前：两个库的 `llm_` 表建出来且是空的，原有数据不变。
#[test]
fn nfr_006_upgrade_from_slice_8_creates_empty_llm_tables() {
    run_point_with("slice_8", Some(check_llm_tables_are_empty));
}

/// M2 第一包的数据目录升级时，全局库补适配字段，项目库加任务价值排序。
#[test]
fn nfr_006_upgrade_from_m2_llm_keeps_everything_and_has_no_model_config() {
    run_point("m2_llm");
}

/// 第二包 a 当前冻结点：无模型时行为不变。
#[test]
fn nfr_006_upgrade_from_m2_llm_adaptation_keeps_everything_and_has_no_model_config() {
    run_point("m2_llm_adaptation");
}

fn check_slice_10a(upgraded: &Upgraded) {
    check_m2_llm(upgraded);
    assert!(
        upgraded
            .session
            .db
            .read(crate::modules::search::is_unbuilt)
            .expect("索引状态")
    );
}

#[test]
fn nfr_006_upgrade_from_slice_10a_keeps_authoritative_data_without_building_index() {
    run_point("slice_10a");
}

fn check_slice_9b(upgraded: &Upgraded) {
    check_slice_10a(upgraded);
    check_unbuilt_graph(upgraded);
}

fn assert_graph_initial_state(upgraded: &Upgraded, phase: &str, scan_complete: i64) {
    let state = upgraded.session.db.read(|view| {
        view.query_row("SELECT phase, generation, scan_complete, target_documents, published_documents, pending_documents \
                        FROM grf_projection_state WHERE key = 'project'", &[], |r| {
            Ok((r.get_text(0)?, r.get_i64(1)?, r.get_i64(2)?, r.get_i64(3)?, r.get_i64(4)?, r.get_i64(5)?))
        })
    }).expect("初始项目图状态");
    assert_eq!(state, (phase.to_owned(), 0, scan_complete, 0, 0, 0));
}

fn check_unbuilt_graph(upgraded: &Upgraded) {
    use clairmap_contracts::entity::ProjectionState;

    let db = &upgraded.session.db;
    let projection = db
        .read(crate::modules::graph::projection_status)
        .expect("图谱投影进度");
    assert_eq!(projection.state, ProjectionState::BackfillRequired);
    assert_eq!(projection.pending, None);
    let retired = db
        .read(|view| {
            crate::modules::extract::mention_detail(
                view,
                "men_77777777777777777777777777777777",
                false,
            )
        })
        .expect("读取旧提及")
        .expect("退役提及仍可查");
    assert!(retired.retired);
    assert_eq!(retired.mention.document_id, NOTE_DOC);
    assert_eq!(retired.evidence.len(), 1);

    // 项目状态行之外，迁移与读取都不写图谱或决定。
    db.read(|view| {
        for table in [
            "ers_decision",
            "ers_entity",
            "ers_entity_mention",
            "ers_alias",
            "ers_arbitration",
            "grf_relation",
            "grf_relation_evidence",
            "grf_doc_projection",
        ] {
            let count = view.query_i64(&format!("SELECT count(*) FROM {table}"), &[])?;
            assert_eq!(count, 0, "{table} 不应在升级时填充");
        }
        Ok(())
    })
    .expect("图谱表");
}

/// 从实际上一冻结点升级：保留历史提及，迁移只建表，且备份仍是密文。
#[test]
fn nfr_006_upgrade_from_slice_10a_installs_empty_entity_and_graph_tables() {
    run_point_with(
        "slice_10a",
        Some(|upgraded| {
            check_unbuilt_graph(upgraded);
            assert_graph_initial_state(upgraded, "backfill_required", 0);
            let engine = upgraded.env.engine();
            let detail = crate::commands::with_test_read_budget(None, || {
                engine.run_command(
                    "entity.show",
                    serde_json::json!({
                        "project": upgraded.project_id, "id": "ent_0123456789abcdef0123456789abcdef"
                    }),
                )
            })
            .expect("尚未回填时返回投影状态");
            assert!(detail.error.is_none() && detail.data.is_null());
            assert_eq!(
                detail.projection.unwrap().state,
                clairmap_contracts::entity::ProjectionState::BackfillRequired
            );
            let db = &upgraded.session.db;
            let backup = backups(&upgraded.session.dir, "project.db");
            assert_eq!(backup.len(), 1);
            let backup = fs::read(super::super::default_backup_dir(db.path()).join(&backup[0]))
                .expect("读取密文备份");
            let canary = "口令 Abc123".as_bytes();
            assert!(!backup.windows(canary.len()).any(|window| window == canary));
            assert!(!backup.starts_with(b"SQLite format 3\0"));
        }),
    );
}

#[test]
fn nfr_006_upgrade_from_slice_9b_preserves_mentions_without_backfilling_graph() {
    run_point_with("slice_9b", Some(check_m2b_relaxed));
}

fn check_m2b_relaxed(upgraded: &Upgraded) {
    check_slice_9b(upgraded);
    upgraded
        .session
        .db
        .read(|view| -> Result<(), SqlError> {
            for sql in [
                "SELECT count(*) FROM ext_relaxed_candidate",
                "SELECT count(*) FROM llm_header_template",
            ] {
                assert_eq!(
                    view.query_i64(sql, &[])?,
                    0,
                    "升级不得臆造候选或自动确认映射"
                );
            }
            Ok(())
        })
        .expect("新表为空");
}

fn check_10b_lifecycle(upgraded: &Upgraded) {
    use crate::modules::ingest::{self, DocumentVisibility};

    check_m2b_relaxed(upgraded);
    upgraded
        .session
        .db
        .read(|view| {
            for sql in [
                "SELECT count(*) FROM ing_doc_lifecycle",
                "SELECT count(*) FROM ing_gc_pending",
                "SELECT count(*) FROM ing_child_suppression",
            ] {
                assert_eq!(
                    view.query_i64(sql, &[])?,
                    0,
                    "迁移不得猜填生命周期、回收或抑制状态"
                );
            }
            assert_eq!(
                ingest::document_visibility(view, NOTE_DOC)?,
                Some(DocumentVisibility::Current)
            );
            assert!(ingest::retained_input(view, NOTE_DOC)?.is_some());
            assert!(ingest::location_document(view, NOTE_DOC)?.is_some());
            assert!(ingest::search_document(view, FILE_DOC)?);
            Ok(())
        })
        .expect("升级前的文档、当前笔记和出处保留原可见性");
}

const GLOBAL_SEED_QA_1A: &[&str] = global_seed_prj_v3!(
    "INSERT INTO llm_dispatch (config_id, next_start_ms, backoff_until_ms) \
     VALUES ('0190aaaa-0000-7000-8000-0000000000e1', 1000, 2000)",
);

const PROJECT_SEED_QA_1A: &[&str] = &[
    "INSERT INTO qa_conversation (conversation_id, title, activity_hlc, tool_attempts, \
     tool_read_bytes, tool_elapsed_ms, created_by, created_hlc) \
     VALUES ('0190aaaa-0000-7000-8000-0000000000e2', '核对记录', $HLC, 1, 64, 100, '$CLIENT', $HLC)",
    "INSERT INTO qa_turn (turn_id, conversation_id, op_id, question, model_snapshot_json, config_revision, \
     status, reason, counts_json, created_by, created_hlc) \
     VALUES ('0190aaaa-0000-7000-8000-0000000000e3', '0190aaaa-0000-7000-8000-0000000000e2', \
     '0190aaaa-0000-7000-8000-0000000000e4', '哪条记录？', \
     '{\"config_id\":\"0190aaaa-0000-7000-8000-0000000000e1\",\"config_name\":\"qa-fixture\", \
     \"protocol\":\"openai\",\"model\":\"test\",\"destination\":\"local\",\"structured\":\"strict_parse\", \
     \"template_version\":\"1\",\"parameters\":{\"context_tokens\":16384,\"max_output_tokens\":1024}}', \
     $HLC, 'interrupted', 'interrupted', \
     '{\"model_attempts\":0,\"tool_attempts\":1,\"read_bytes\":0,\"admitted_bytes\":0,\"truncated\":false,\"citation_count\":0}', \
     '$CLIENT', $HLC)",
    "INSERT INTO qa_budget (reservation_id, turn_id, tool_ordinal, reserved_read_bytes, \
     reserved_elapsed_ms, created_by, created_hlc) \
     VALUES ('0190aaaa-0000-7000-8000-0000000000e5', '0190aaaa-0000-7000-8000-0000000000e3', \
     0, 64, 100, '$CLIENT', $HLC)",
];

fn check_qa_1a(upgraded: &Upgraded) {
    upgraded
        .runtime
        .global
        .read(|view| {
            assert_eq!(
                view.query_i64("SELECT backoff_until_ms FROM llm_dispatch", &[])?,
                2000
            );
            Ok(())
        })
        .expect("保留调度状态");
    upgraded
        .session
        .db
        .read(|view| {
            assert_eq!(
                view.query_text("SELECT title FROM qa_conversation", &[])?,
                "核对记录"
            );
            assert_eq!(
                view.query_text("SELECT status FROM qa_turn", &[])?,
                "interrupted"
            );
            assert_eq!(
                view.query_i64(
                    "SELECT reserved_read_bytes FROM qa_budget WHERE settled_hlc IS NULL",
                    &[]
                )?,
                64
            );
            Ok(())
        })
        .expect("保留问答及未结算的记账");
}

fn check_empty_qa(upgraded: &Upgraded) {
    upgraded
        .runtime
        .global
        .read(|view| {
            assert_eq!(view.query_i64("SELECT count(*) FROM llm_dispatch", &[])?, 0);
            Ok(())
        })
        .expect("升级不回填调度状态");
    upgraded
        .session
        .db
        .read(|view| {
            for sql in [
                "SELECT count(*) FROM qa_conversation",
                "SELECT count(*) FROM qa_turn",
                "SELECT count(*) FROM qa_segment",
                "SELECT count(*) FROM qa_citation",
                "SELECT count(*) FROM qa_exchange",
                "SELECT count(*) FROM qa_budget",
            ] {
                assert_eq!(view.query_i64(sql, &[])?, 0);
            }
            Ok(())
        })
        .expect("升级不回填问答历史");
}

#[test]
fn nfr_006_upgrade_from_before_qa() {
    run_point_with("slice_10b_lifecycle", Some(check_empty_qa));
}

#[test]
fn nfr_006_upgrade_from_qa_1a_preserves_history_and_dispatch_state() {
    run_point("qa_1a");
}

const PIPELINE_FAILURE_SEED: &[&str] = &[
    "INSERT INTO sch_doc_state (epoch, document_id, channel, revision, task_id, status)
     VALUES ('initial', 'doc_11111111111111111111111111111111', 'metadata', 'legacy', 'legacy', 'failed')",
    "INSERT INTO sch_doc_state (epoch, document_id, channel, revision, task_id, status)
     VALUES ('initial', 'doc_11111111111111111111111111111111', 'ir', 'legacy', 'legacy', 'pending')",
    "INSERT INTO grf_doc_projection (document_id, state, reason)
     VALUES ('doc_11111111111111111111111111111111', 'pending', 'failed')",
];

fn check_pipeline_failure(upgraded: &Upgraded) {
    upgraded.session.db.read(|view| {
        let status = crate::modules::search::status(view)?;
        assert_eq!(status.pending, 1);
        assert_eq!(status.failed, 1);
        assert_eq!(status.failed_by_reason[0].reason, "internal");
        assert_eq!(status.failed_by_reason[0].count, 1);
        assert_eq!(view.query_i64(
            "SELECT count(*) FROM grf_doc_projection WHERE attempts=0 AND attempt_hlc=0 AND reason='failed'",
            &[],
        )?, 1);
        Ok(())
    }).expect("升级保留旧索引目标及图谱失败");
}

#[test]
fn nfr_006_upgrade_from_pipeline_failure_preserves_old_targets() {
    run_point("pipeline_failure");
}

#[test]
fn nfr_006_upgrade_from_pipeline_current_keeps_project_data() {
    run_point("pipeline_current");
}

#[test]
fn nfr_006_upgrade_from_risk_1_keeps_project_data() {
    run_point("risk_1");
}

#[test]
fn nfr_006_grf_008_legacy_project_pii_retires_after_last_document() {
    legacy_project_pii(None);
}

#[test]
#[ignore = "显式生成非空风险 v1 验收夹具"]
fn nfr_006_generate_legacy_risk_v1_fixture() {
    let parent = std::env::var_os("CLAIRMAP_TEST_RISK_V1_FIXTURE_PARENT")
        .expect("请指定已存在的夹具父目录 CLAIRMAP_TEST_RISK_V1_FIXTURE_PARENT");
    legacy_project_pii(Some(Path::new(&parent)));
}

fn legacy_project_pii(fixture_parent: Option<&Path>) {
    use crate::infra::{
        crypto::keystore::{ClientIdentity, ProjectKeys},
        ids::{HmacIds, uuid_v7_at},
    };
    use base64::prelude::{BASE64_STANDARD, Engine as _};
    use clairmap_contracts::finding::{
        AnchorKind, DECISION_ENVELOPE_VERSION, Disposition, EvidenceRef, EvidenceRole,
        FindingDecisionEnvelope, FindingDecisionPayload, FindingEvidence, FindingType,
    };
    use clairmap_rules::risk::stable_finding_id;
    use serde_json::json;

    const RETIRED: &str = "doc_71000000000000000000000000000001";
    const LAST: &str = "doc_71000000000000000000000000000002";
    // 保留版要能用当前 CLI 展示旧行内明细。
    fn payload() -> String {
        json!({
            "subkind": "low",
            "title": "大量个人信息暴露",
            "remediation": "限制访问",
            "severity": {"base":"low","level":"low","factors":[]},
            "confidence": {
                "version":"finding-confidence-v1","prior":0.9,"score":0.9,
                "band":"high","signals":[]
            },
            "score": {
                "version":"risk-score-v1","score":2.25,"severity_weight":2.5,
                "confidence":0.9,"importance":3,"importance_factor":1.0,
                "importance_source":"default"
            },
            "impact":[],"evidence_counts":[],"evidence_count":1,
            "document_count":1,"impact_count":0,"truncated":false
        })
        .to_string()
    }
    let seed_legacy = |db: &Db, keys: &ProjectKeys, signer: &ClientIdentity, project: &str| {
        let ids = HmacIds::new(keys.id_key());
        let id = stable_finding_id(
            &|label, parts| ids.labelled(label, parts),
            FindingType::BulkPiiExposure,
            AnchorKind::Project,
            "pii",
        )
        .unwrap();
        db.write(OpSpec::new(AuditAction::RiskAnalyze, Via::Cli), |tx| {
            let client = tx.client_id().to_owned();
            let stamp = tx.hlc_packed();
            tx.execute("INSERT INTO rsk_finding(id,canonical_id,anchor_kind,anchor_key,finding_type,rule,
                severity,score,band,display_state,active,model_only,fingerprint,payload,last_seen,created_by,created_hlc)
                VALUES (?1,?1,'project','pii','bulk_pii_exposure','clairmap.risk/bulk-pii-exposure',
                1,2.25,'high','confirmed',1,0,'legacy',?4,?2,?3,?2)",
                &[id.as_str().into(), stamp.into(), client.as_str().into(), payload().as_str().into()])?;
            for (doc, first, deleted) in [(RETIRED, 0, false), (LAST, 50, true)] {
                tx.execute(r#"INSERT INTO rsk_doc_profile VALUES (?1,'legacy','{}','{"below_threshold":1}')"#, &[doc.into()])?;
                for n in first..first + 50 {
                    let entity = format!("ent_{n:032x}");
                    tx.execute(
                        "INSERT INTO rsk_value_ref VALUES (?1,?2,'sensitive_pii')",
                        &[entity.as_str().into(), doc.into()],
                    )?;
                }
                let key = format!("location:{doc}");
                let evidence = serde_json::to_string(&FindingEvidence {
                    role: EvidenceRole::Location,
                    reference: EvidenceRef::Document { document_id: doc.into() },
                    hidden: None,
                    block_kind: None,
                    subkind: None,
                    source: None,
                    origin: None,
                    band: None,
                    first_seen: None,
                    retired: deleted,
                    unavailable: false,
                    unplaced: false,
                }).unwrap();
                tx.execute("INSERT INTO rsk_finding_evidence(finding_id,reference_key,document_id,payload,last_seen,created_by,created_hlc,deleted)
                    VALUES (?1,?2,?3,?7,?4,?5,?4,?6)",
                    &[id.as_str().into(), key.as_str().into(), doc.into(), stamp.into(), client.as_str().into(), deleted.into(), evidence.as_str().into()])?;
            }
            tx.execute(r#"UPDATE rsk_state SET project_pii=100,exclusions='{"below_threshold":2}' WHERE key='project'"#, &[])?;
            // v1 已退役一份资料，另一份仍有旧摘要，分两次交给升级后的程序。
            tx.execute("INSERT INTO rsk_pending VALUES ('document',?1,'visibility',?2,NULL)", &[RETIRED.into(),stamp.into()])?;
            let mut envelope = FindingDecisionEnvelope {
                schema_version: DECISION_ENVELOPE_VERSION,
                id: uuid_v7_at(tx.hlc().wall_ms).unwrap(),
                project_id: project.into(),
                client_id: client.clone(),
                seq: 1,
                hlc: tx.hlc(),
                payload: FindingDecisionPayload::SetDisposition {
                    finding_id: id,
                    disposition: Disposition::Confirmed,
                    reason: None,
                    note: None,
                    until: None,
                },
                signature: String::new(),
            };
            let mut unsigned = serde_json::to_value(&envelope).unwrap();
            unsigned.as_object_mut().unwrap().remove("signature");
            let body = crate::modules::audit::jcs_canonicalize(&unsigned).unwrap();
            envelope.signature = BASE64_STANDARD.encode(signer.sign(body.as_bytes()));
            let saved = serde_json::to_string(&envelope).unwrap();
            let FindingDecisionPayload::SetDisposition { finding_id, .. } = &envelope.payload else {
                unreachable!()
            };
            tx.execute("INSERT INTO rsk_decision VALUES (?1,?2,?3,1,?4,?5)",
                &[envelope.id.as_str().into(), finding_id.as_str().into(), client.as_str().into(), stamp.into(),
                    saved.as_str().into()])?;
            Ok::<_, SqlError>(())
        }).unwrap();
    };
    let check_legacy = |upgraded: &Upgraded| {
        let engine = upgraded.env.engine();
        let db = &upgraded.session.db;
        let initial = engine
            .run_command("finding.list", json!({"project":upgraded.project_id}))
            .unwrap();
        assert_eq!(initial.data["items"][0]["state"], "confirmed");
        let decision = db
            .read(|view| {
                assert_eq!(
                    view.query_i64(
                        "SELECT count(*) FROM rsk_finding_evidence WHERE deleted=0",
                        &[]
                    )?,
                    1
                );
                assert_eq!(
                    view.query_i64(
                        "SELECT count(*) FROM rsk_finding_evidence WHERE deleted=1",
                        &[]
                    )?,
                    1
                );
                assert_eq!(
                    view.query_i64("SELECT count(*) FROM rsk_value_ref WHERE indexed=0", &[])?,
                    100
                );
                view.query_row("SELECT envelope FROM rsk_decision", &[], |row| {
                    row.get_text(0)
                })
            })
            .unwrap();

        let run = || {
            engine
                .run_command("finding.run", json!({"project":upgraded.project_id}))
                .unwrap()
                .data
        };
        let first = run();
        assert_eq!(first["documents"], 1);
        assert_eq!(first["findings_gone"], 0);
        assert_eq!(first["caught_up"], false);
        let stats = engine
            .run_command("finding.stats", json!({"project":upgraded.project_id}))
            .unwrap();
        assert_eq!(stats.data["exclusions_complete"], false);
        assert_eq!(stats.data["excluded"], json!([]));

        // 在旧成员未齐时加入一份只有少量个人信息的新资料，不能用部分计数判消失。
        let body = "测试样本·虚拟数据\n电子邮箱：risk-upgrade-example@example.com";
        let note = engine
            .run_command(
                "note.add",
                json!({"project":upgraded.project_id,"text":body,"no_parse":true}),
            )
            .unwrap();
        let doc = note.data["document_id"].as_str().unwrap();
        crate::modules::graph::stage_paragraphs(&upgraded.session, doc, 1, false, &[body]);
        crate::modules::graph::with_test_run_budget(std::time::Duration::from_secs(60), || {
            let result = engine
                .run_command(
                    "pipeline.run",
                    json!({"project":upgraded.project_id,"segment":["extract","graph"]}),
                )
                .unwrap();
            assert!(result.error.is_none());
        });
        assert_eq!(run()["findings_gone"], 0);
        let entity = db.read(|view| {
            assert_eq!(view.query_i64("SELECT count(*) FROM rsk_input_scope WHERE document_id=?1 AND scope_key='project_pii'", &[doc.into()])?, 1);
            assert_eq!(view.query_i64("SELECT count(*) FROM rsk_finding WHERE active=1 AND finding_type='bulk_pii_exposure'", &[])?, 1);
            view.query_row(
                "SELECT substr(scope_key,3) FROM rsk_input_scope
                 WHERE document_id=?1 AND scope_key LIKE 'e:%' LIMIT 1",
                &[doc.into()], |row| row.get_text(0),
            )
        }).unwrap();
        for filter in [json!({"doc":doc}), json!({"entity":entity})] {
            let mut filter = filter;
            filter["project"] = json!(upgraded.project_id);
            let stats = engine.run_command("finding.stats", filter).unwrap();
            assert_eq!(stats.data["exclusions_complete"], false);
            assert_eq!(stats.data["excluded"], json!([]));
        }

        db.write(OpSpec::new(AuditAction::RiskAnalyze, Via::Cli), |tx| {
            tx.execute(
                "INSERT INTO rsk_pending(kind,scope_id,reason,queued_hlc)
                 VALUES ('document',?1,'visibility',?2)",
                &[LAST.into(), tx.hlc_packed().into()],
            )?;
            Ok::<_, SqlError>(())
        })
        .unwrap();
        let final_run = run();
        assert_eq!(
            final_run["findings_gone"], 1,
            "v1 的最后一份资料退役后必须复核项目级发现"
        );
        assert_eq!(final_run["caught_up"], true);
        let stats = engine
            .run_command("finding.stats", json!({"project":upgraded.project_id}))
            .unwrap();
        assert!(stats.data.get("exclusions_complete").is_none());
        db.read(|view| {
            assert_eq!(view.query_i64("SELECT count(*) FROM rsk_finding WHERE active=1 AND finding_type='bulk_pii_exposure'", &[])?, 0);
            assert_eq!(view.query_i64("SELECT count(*) FROM rsk_finding WHERE payload=?1", &[payload().as_str().into()])?, 1);
            assert_eq!(view.query_i64("SELECT count(*) FROM rsk_finding_evidence WHERE deleted=1", &[])?, 2);
            assert_eq!(view.query_i64("SELECT count(*) FROM rsk_pending", &[])?, 0);
            assert_eq!(view.query_row("SELECT envelope FROM rsk_decision", &[], |row| row.get_text(0))?, decision);
            Ok(())
        }).unwrap();
    };
    run_point_with_legacy(
        "risk_1",
        Some(seed_legacy),
        Some(check_legacy),
        fixture_parent,
        None,
    );
}

#[test]
fn nfr_006_grf_008_risk_v1_read_error_explains_how_to_upgrade() {
    use serde_json::json;

    run_point_with_legacy(
        "risk_1",
        None,
        None,
        None,
        Some(|env, project| {
            let params = json!({"project": project});
            let gui = env.engine().with_via(Via::Gui);
            gui.run_command("project.list", json!({})).unwrap();
            gui.run_command("project.use", params.clone()).unwrap();

            let cli = env.engine();
            let expected =
                format!("运行 clairmap project stats --project {project} 升级项目库，再重试。");
            for command in ["finding.list", "finding.stats"] {
                let error = gui.run_command(command, params.clone()).unwrap_err();
                assert_eq!(error.code, clairmap_contracts::cli::ErrorCode::Conflict);
                assert_eq!(error.hint.as_deref(), Some(expected.as_str()));
            }

            // 命令行自己先升级，不叫用户多跑一条。
            cli.run_command("finding.list", params.clone()).unwrap();
            gui.run_command("finding.list", params).unwrap();
        }),
    );
}

#[test]
fn nfr_006_upgrade_from_risk_2_keeps_project_data() {
    run_point("risk_2");
}

#[test]
fn nfr_006_upgrade_from_risk_3_keeps_project_data() {
    run_point("risk_3");
}

fn check_risk_1(upgraded: &Upgraded) {
    check_pipeline_failure(upgraded);
    upgraded
        .session
        .db
        .read(|view| {
            assert_eq!(view.query_i64("SELECT count(*) FROM rsk_finding", &[])?, 0);
            assert_eq!(view.query_i64("SELECT count(*) FROM rsk_decision", &[])?, 0);
            assert_eq!(view.query_i64("SELECT count(*) FROM rsk_pending", &[])?, 0);
            assert_eq!(
                view.query_i64("SELECT count(*) FROM rsk_input_scope", &[])?,
                0
            );
            Ok(())
        })
        .expect("迁移不计算风险");
}

fn check_job_queue(upgraded: &Upgraded) {
    upgraded.session.db.read(|view| {
        let counts = view.query_all(
            "SELECT kind, count(*) FROM job_task WHERE state = 'queued' GROUP BY kind ORDER BY kind",
            &[],
            |row| Ok((row.get_text(0)?, row.get_i64(1)?)),
        )?;
        assert!(counts.iter().any(|(kind, count)| kind == "parse" && *count == 1));
        let stored = view.query_all(
            "SELECT kind, queued FROM job_queue_count WHERE queued > 0 ORDER BY kind",
            &[],
            |row| Ok((row.get_text(0)?, row.get_i64(1)?)),
        )?;
        assert_eq!(stored, counts);
        Ok(())
    }).expect("逐种类保留待办计数");
}

#[test]
fn nfr_006_job_queue_backfills_counts_from_existing_tasks() {
    run_point_with("slice_10b_lifecycle", Some(check_job_queue));
}

#[test]
fn nfr_006_upgrade_from_job_queue_preserves_counts() {
    run_point("job_queue");
}

#[test]
fn nfr_006_concurrent_qa_upgrade_applies_each_step_once() {
    let env = Env::new();
    let project_kind = DbKind::Project {
        project_id: uuid_v7().expect("项目 ID"),
    };
    let old = FREEZE_POINTS
        .iter()
        .find(|point| point.name == "slice_10b_lifecycle")
        .expect("问答前冻结点");
    for (file, kind, current, versions) in [
        ("global.db", DbKind::Global, current_global(), old.global),
        (
            "project.db",
            project_kind.clone(),
            current_project(&project_kind),
            old.project,
        ),
    ] {
        let path = env.root().join(file);
        let open = |modules: &[&ModuleMigrations]| {
            Db::open(
                &path,
                &[0x41; 32],
                OpenOptions::new(kind.clone(), OTHER_PROJECT).busy_timeout(Duration::from_secs(30)),
                Arc::new(SqlAuditor::new()),
                modules,
            )
        };
        let legacy = frozen_modules(&current, versions);
        let previous = open(&legacy.iter().collect::<Vec<_>>()).expect("建立旧库");
        seed(&previous, AuditAction::Import, &[], OTHER_PROJECT);
        let before = migrations(&previous).len();
        drop(previous);

        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            for _ in 0..2 {
                scope.spawn(|| {
                    barrier.wait();
                    open(&current).expect("两次并发打开均成功");
                });
            }
        });
        let db = open(&current).expect("再打开");
        assert_migration_audit(file, &db, &current, versions, before);
        assert!(matches!(
            verify_chain(&db).expect("核对并发后的审计链"),
            ChainVerdict::Intact { .. }
        ));
        let mut after = backups(&env.root(), file);
        after.sort_unstable();
        // 每个打开者最多备份一次。若第二个打开者在若干步骤提交后才得到写锁，
        // 剩余步骤的迁移前快照就和第一个不同；相同快照仍须复用备份。
        assert!(
            (1..=2).contains(&after.len()),
            "每个打开者最多留一份密文备份"
        );
        let old_steps: BTreeSet<_> = versions
            .iter()
            .flat_map(|(module, version)| {
                (1..=*version).map(|step| (module.to_string(), i64::from(step)))
            })
            .collect();
        let current_steps: BTreeSet<_> = current
            .iter()
            .flat_map(|module| {
                module
                    .steps
                    .iter()
                    .map(|step| (module.module.to_string(), i64::from(step.version)))
            })
            .collect();
        let dir = env.root().join("backups");
        let mut has_frozen_snapshot = false;
        for name in &after {
            let backup = ReadOnlyDb::open(&dir.join(name), &[0x41; 32], kind.clone())
                .expect("以只读方式打开迁移备份");
            let applied: BTreeSet<_> = backup
                .read(|view| {
                    view.query_all("SELECT module,version FROM sys_migration", &[], |row| {
                        Ok((row.get_text(0)?, row.get_i64(1)?))
                    })
                })
                .unwrap()
                .into_iter()
                .collect();
            assert!(
                old_steps.is_subset(&applied),
                "备份应保留旧冻结点的每个步骤"
            );
            assert!(
                applied.is_subset(&current_steps) && applied != current_steps,
                "每份备份都须是迁移完成前的快照"
            );
            has_frozen_snapshot |= applied == old_steps;
        }
        assert!(has_frozen_snapshot, "至少一份备份取自旧冻结点");
        if let [first, second] = after.as_slice() {
            assert!(
                fs::read(dir.join(first)).unwrap() != fs::read(dir.join(second)).unwrap(),
                "相同的密文快照应复用同一份备份"
            );
        }
        drop(db);
        let _db = open(&current).expect("无待迁移项时打开");
        let mut reopened = backups(&env.root(), file);
        reopened.sort_unstable();
        assert_eq!(reopened, after);
    }
}

#[test]
fn nfr_006_upgrade_from_m2b_relaxed_keeps_frozen_facts() {
    run_point_with("m2b_relaxed", Some(check_10b_lifecycle));
}

#[test]
fn nfr_006_upgrade_from_slice_10b_lifecycle_preserves_reads() {
    run_point("slice_10b_lifecycle");
}

#[test]
fn nfr_006_upgrade_from_m2_llm_adaptation_adds_only_an_unbuilt_search_index() {
    run_point_with(
        "m2_llm_adaptation",
        Some(|upgraded| {
            check_slice_10a(upgraded);
            let backup = backups(&upgraded.session.dir, "project.db");
            assert_eq!(backup.len(), 1);
            let backup = fs::read(
                super::super::default_backup_dir(upgraded.session.db.path()).join(&backup[0]),
            )
            .expect("读取密文备份");
            let canary = "口令 Abc123".as_bytes();
            assert!(!backup.windows(canary.len()).any(|w| w == canary));
            assert!(!backup.starts_with(b"SQLite format 3\0"));
            let engine = upgraded.env.engine();
            let run = engine
                .run_command(
                    "search.index-run",
                    serde_json::json!({"project": upgraded.project_id}),
                )
                .expect("补建");
            // 冻结点只保存库的事实，没有对象文件，因此笔记原文失败不影响已发布的 IR。
            assert_eq!(run.data["index"]["state"], "ready");
            let found = engine
                .run_command(
                    "search.text",
                    serde_json::json!({"project": upgraded.project_id, "query": "口令"}),
                )
                .expect("检索");
            assert_eq!(found.data["hits"][0]["kind"], "body");
        }),
    );
}

#[test]
fn nfr_006_search_migration_excludes_an_idle_legacy_writer() {
    use std::time::Duration;
    let env = Env::new();
    let id = uuid_v7().expect("项目 ID");
    let kind = DbKind::Project { project_id: id };
    let temp = env.root().join("project.db");
    let key = [0x31; 32];
    let current = project_db_modules(&kind);
    let search = current
        .iter()
        .position(|module| module.module == "sch")
        .expect("检索模块");
    let old = &current[..search];
    let with_search = &current[..=search];
    let open = |modules: &[&ModuleMigrations]| {
        Db::open(
            &temp,
            &key,
            OpenOptions::new(kind.clone(), OTHER_PROJECT).busy_timeout(Duration::from_millis(50)),
            Arc::new(SqlAuditor::new()),
            modules,
        )
    };
    let previous = open(old).expect("旧程序仍打开库");
    assert!(matches!(
        open(with_search),
        Err(crate::infra::db::DbError::Busy { .. })
    ));
    assert!(backups(&env.root(), "project.db").is_empty());
    drop(previous);
    let migrated = open(with_search).expect("旧连接退出后可升级");
    assert!(migrated.read(crate::modules::search::is_unbuilt).unwrap());
    drop(migrated);
    assert!(matches!(
        open(old),
        Err(crate::infra::db::DbError::Migration(
            crate::infra::db::MigrationError::UnknownModule { .. }
        ))
    ));
}

#[test]
fn log_003_qa_recovery_seals_only_open_calls_and_audits_once() {
    use crate::infra::db::Param;

    let env = Env::new();
    let kind = DbKind::Project {
        project_id: uuid_v7().expect("项目 ID"),
    };
    let path = env.root().join("project.db");
    let open = || {
        Db::open(
            &path,
            &[0x41; 32],
            OpenOptions::new(kind.clone(), OTHER_PROJECT),
            Arc::new(SqlAuditor::new()),
            &project_db_modules(&kind),
        )
        .expect("打开问答项目库")
    };
    let (conversation_id, turn_id, config_id) = (
        "0190aaaa-0000-7000-8000-0000000000e2",
        "0190aaaa-0000-7000-8000-0000000000e3",
        "0190aaaa-0000-7000-8000-0000000000e1",
    );
    let exchange_id = "0190aaaa-0000-7000-8000-0000000000e6";
    let db = open();
    seed(
        &db,
        AuditAction::QaConversationChange,
        &PROJECT_SEED_QA_1A[..1],
        OTHER_PROJECT,
    );
    let op = db
        .begin_op(
            OpSpec::new(AuditAction::QaTurn, Via::Gui)
                .target(conversation_id)
                .exclusive(),
        )
        .expect("登记问答");
    let op_id = op.id().to_string();
    op.write(|tx| {
        let client = tx.client_id().to_owned();
        let hlc = tx.hlc_packed();
        tx.execute(
            "INSERT INTO qa_turn (turn_id, conversation_id, op_id, question, model_snapshot_json, \
             config_revision, status, counts_json, egress_attempted, created_by, created_hlc) \
             VALUES (?1, ?2, ?3, '恢复测试', '{}', ?5, 'running', '{}', 1, ?4, ?5)",
            &[
                Param::from(turn_id),
                Param::from(conversation_id),
                Param::from(&op_id),
                Param::from(&client),
                Param::from(hlc),
            ],
        )?;
        let sql = "INSERT INTO qa_exchange (exchange_id, turn_id, ordinal, config_id, config_revision, \
                   protocol, model, template_version, tool_contract_version, structured, parameters_json, \
                   context_tokens, max_output_tokens, destination, admitted_payload_json, status, \
                   finished_hlc, created_by, created_hlc) \
                   VALUES (?1, ?2, ?3, ?4, ?5, 'openai', 'test', '1', '1', 'strict_parse', '{}', \
                   16384, 1024, 'self-hosted', '{}', ?6, ?7, ?8, ?5)";
        for (id, ordinal, status, finished) in [
            (exchange_id, 0_i64, "pending", Param::Absent),
            ("0190aaaa-0000-7000-8000-0000000000e7", 1, "completed", Param::from(hlc)),
        ] {
            tx.execute(
                sql,
                &[
                    Param::from(id),
                    Param::from(turn_id),
                    Param::from(ordinal),
                    Param::from(config_id),
                    Param::from(hlc),
                    Param::from(status),
                    finished,
                    Param::from(&client),
                ],
            )?;
        }
        Ok::<(), SqlError>(())
    })
    .expect("写题目与调用记录");
    op.simulate_crash();
    // 同一进程继续模拟另一轮在写题目之前中断。
    let unwritten = db
        .begin_op(
            OpSpec::new(AuditAction::QaTurn, Via::Cli)
                .target(conversation_id)
                .exclusive(),
        )
        .expect("登记尚无题目的轮");
    let unwritten_id = unwritten.id().to_string();
    unwritten.simulate_crash();
    drop(db);

    for _ in 0..2 {
        let db = open();
        db.read(|view| {
            assert_eq!(
                view.query_text("SELECT status FROM qa_turn", &[])?,
                "interrupted",
            );
            assert_eq!(
                view.query_text("SELECT question FROM qa_turn", &[])?,
                "恢复测试",
            );
            assert_eq!(
                view.query_text("SELECT status FROM qa_exchange WHERE ordinal = 0", &[])?,
                "interrupted",
            );
            assert_eq!(
                view.query_text("SELECT status FROM qa_exchange WHERE ordinal = 1", &[])?,
                "completed",
            );
            assert_eq!(
                view.query_i64(
                    "SELECT count(*) FROM qa_exchange WHERE finished_hlc IS NOT NULL AND admitted_payload_json = '{}'",
                    &[],
                )?,
                2
            );
            Ok(())
        })
        .expect("恢复只处理未终结的行");
        let events = list_events(&db).expect("审计");
        let calls: Vec<_> = events
            .iter()
            .filter(|event| event.action == "llm_call")
            .collect();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].target.as_deref(), Some(turn_id));
        assert_eq!(calls[0].via, "gui");
        let call_detail = calls[0].detail.as_ref().expect("调用细节");
        assert_eq!(call_detail["exchange_id"], exchange_id);
        assert_eq!(call_detail["config_id"], config_id);
        assert_eq!(call_detail["status"], "interrupted");
        assert_eq!(call_detail["kind"], "self_hosted");

        let failed: Vec<_> = events
            .iter()
            .filter(|event| {
                event.action == "qa_turn"
                    && event
                        .detail
                        .as_ref()
                        .is_some_and(|detail| detail["phase"] == "failed")
            })
            .collect();
        assert_eq!(failed.len(), 2);
        for event in failed {
            let detail = event.detail.as_ref().expect("终态细节");
            assert_eq!(detail["error_class"], "interrupted");
            if detail["op_id"] == op_id {
                assert_eq!(detail["turn_id"], turn_id);
            } else {
                assert_eq!(detail["op_id"], unwritten_id);
                assert!(detail.get("turn_id").is_none());
            }
        }
        assert!(matches!(
            verify_chain(&db).expect("校验"),
            ChainVerdict::Intact { .. }
        ));
    }
}

#[test]
fn nfr_006_upgrade_from_navigation_classify_preserves_projects() {
    run_point("navigation_classify");
}

#[test]
fn sch_004_plt_019_nfr_006_upgrade_backfills_navigation_after_background_status() {
    use clairmap_contracts::pipeline::{PipelineSegment, PipelineStatus, SegmentState};

    run_point_with(
        "slice_5c",
        Some(|upgraded| {
            let engine = upgraded.env.engine().with_via(Via::Gui);
            let params = serde_json::json!({"project":upgraded.project_id});
            let status = || {
                let reply = engine
                    .run_command("pipeline.status", params.clone())
                    .unwrap();
                serde_json::from_value::<PipelineStatus>(reply.data).unwrap()
            };
            let facets = || {
                engine
                    .run_command("doc.facets", params.clone())
                    .unwrap()
                    .data
            };
            let before = facets();
            assert_eq!(before["total"], 0);
            assert_eq!(before["summary_incomplete"], true);
            // 模拟后台轮询：能做的工作由只读状态发现，即使抽取任务计数已经归零。
            let initial = status();
            assert!(!initial.caught_up);
            let extract = initial
                .segments
                .iter()
                .find(|row| row.segment == PipelineSegment::Extract)
                .unwrap();
            assert_eq!(extract.state, SegmentState::Queued);
            assert_eq!((extract.pending, extract.running), (0, 0));
            assert_eq!(extract.summary_pending, Some(true));
            assert!(extract.waiting.is_empty());
            let reply = engine
                .run_command(
                    "pipeline.run",
                    serde_json::json!({
                        "project":upgraded.project_id,"segment":["extract"],"budget_secs":30
                    }),
                )
                .unwrap();
            assert!(reply.error.is_none());
            assert_eq!(reply.data["segments"][1]["segment"], "extract");
            assert_eq!(reply.data["segments"][1]["processed"], 2);
            let after = status();
            let extract = after
                .segments
                .iter()
                .find(|row| row.segment == PipelineSegment::Extract)
                .unwrap();
            assert_eq!(extract.state, SegmentState::Idle);
            assert_eq!(extract.summary_pending, None);
            let completed = facets();
            assert_eq!(completed["total"], 2);
            assert_ne!(completed["summary_incomplete"], true);
            let batch = completed["facets"]
                .as_array()
                .unwrap()
                .iter()
                .find(|facet| facet["facet"] == "batch")
                .unwrap()["values"]
                .as_array()
                .unwrap()
                .iter()
                .find(|value| value["value"] == BATCH)
                .unwrap();
            // 冻结点的真实开始毫秒与写入夹具的 HLC 不同。
            let started = crate::infra::db::rfc3339_utc_ms(1_764_547_200_000);
            assert_eq!(batch["label"], format!("导入于 {started}"));
        }),
    );
}

#[test]
fn nfr_006_upgrade_from_navigation_classify_risk_preserves_projects() {
    run_point("navigation_classify_risk");
}

#[test]
fn nfr_006_upgrade_from_graph_xref_preserves_projects() {
    run_point("graph_xref");
}

#[test]
fn nfr_006_upgrade_from_graph_xref_risk_totals_preserves_projects() {
    run_point("graph_xref_risk_totals");
}

#[test]
fn nfr_006_upgrade_from_graph_xref_risk_pii_recheck_preserves_projects() {
    run_point("graph_xref_risk_pii_recheck");
}

#[test]
fn nfr_006_upgrade_from_graph_xref_risk_upstream_wait_preserves_projects() {
    run_point("graph_xref_risk_upstream_wait");
}

#[test]
fn nfr_006_risk_v6_nonempty_upgrades_through_v7_and_v8() {
    let env = Env::new();
    let path = env.root().join("risk-v6.db");
    let kind = DbKind::Project {
        project_id: OTHER_PROJECT.to_owned(),
    };
    let current = current_project(&kind);
    let open_at = |name| {
        let point = FREEZE_POINTS
            .iter()
            .find(|point| point.name == name)
            .unwrap();
        let modules = frozen_modules(&current, point.project);
        Db::open(
            &path,
            &[0x41; 32],
            OpenOptions::new(kind.clone(), OTHER_PROJECT),
            Arc::new(SqlAuditor::new()),
            &modules.iter().collect::<Vec<_>>(),
        )
        .unwrap()
    };
    let old = open_at("graph_xref_risk_totals");
    seed(
        &old,
        AuditAction::RiskAnalyze,
        &[
            "INSERT INTO rsk_doc_profile(document_id,input_revision,counters,exclusions,indexed)
             VALUES ('doc_v6','revision-v6','{}','{}',1)",
            "INSERT INTO rsk_value_ref(entity_id,document_id,category,indexed,high_confidence)
             VALUES ('ent_v6','doc_v6','phone',1,1)",
            "UPDATE rsk_state SET pii_values=1,pii_high=1 WHERE key='project'",
            "INSERT INTO rsk_finding(id,canonical_id,anchor_kind,anchor_key,finding_type,rule,
              severity,score,band,display_state,active,model_only,fingerprint,payload,last_seen,created_by,created_hlc)
             VALUES ('fnd_v6','fnd_v6','project','$PROJECT','bulk_pii_exposure','bundled',3,70.0,
              'high','active',1,0,'fingerprint-v6','{}',$HLC,'$CLIENT',$HLC)",
            "INSERT INTO rsk_finding_evidence(finding_id,reference_key,document_id,payload,last_seen,created_by,created_hlc)
             VALUES ('fnd_v6','ref-v6','doc_v6','{}',$HLC,'$CLIENT',$HLC)",
            "INSERT INTO rsk_exclusion_scope(scope_key,subject_kind,subject_id,reason,count)
             VALUES ('scope-v6','project','','fixture',2)",
        ],
        OTHER_PROJECT,
    );
    let rows = |db: &Db| {
        db.read(|view| {
            [
                "SELECT json_array(finding_type,severity,band,display_state,expiry,total) FROM rsk_finding_totals",
                "SELECT json_array(reason,total) FROM rsk_project_exclusion_totals",
                "SELECT json_array(totals_ready,pii_values,pii_high) FROM rsk_state WHERE key='project'",
                "SELECT json_array(id,active,payload,created_hlc) FROM rsk_finding",
                "SELECT json_array(finding_id,reference_key,document_id,payload,created_hlc) FROM rsk_finding_evidence",
            ]
            .map(|sql| view.query_row(sql, &[], |row| row.get_text(0)))
            .into_iter()
            .collect::<Result<Vec<_>, SqlError>>()
        })
        .unwrap()
    };
    let before = rows(&old);
    assert_eq!(before[0], r#"["bulk_pii_exposure",3,"high","active","",1]"#);
    assert_eq!(before[1], r#"["fixture",2]"#);
    assert_eq!(before[2], "[1,1,1]");
    let steps = migrations(&old).len();
    drop(old);

    let upgraded = open_at("graph_xref_risk_pii_recheck");
    assert_eq!(
        &migrations(&upgraded)[steps..],
        &[("rsk".to_owned(), 6, 7, true)]
    );
    assert_eq!(rows(&upgraded), before);
    assert_eq!(
        upgraded
            .read(|view| view.query_i64("SELECT project_pii_recheck FROM rsk_state", &[]))
            .unwrap(),
        0
    );
    seed(
        &upgraded,
        AuditAction::RiskAnalyze,
        &["INSERT INTO rsk_pending(kind,scope_id,reason,queued_hlc)
           VALUES ('document','doc_v6','visibility',$HLC)"],
        OTHER_PROJECT,
    );
    let queued = |db: &Db| {
        db.read(|view| {
            view.query_row(
                "SELECT kind,scope_id,reason,queued_hlc,error_class FROM rsk_pending",
                &[],
                |row| {
                    Ok((
                        row.get_text(0)?,
                        row.get_text(1)?,
                        row.get_text(2)?,
                        row.get_i64(3)?,
                        row.get_opt_text(4)?,
                    ))
                },
            )
        })
        .unwrap()
    };
    let previous_queue = queued(&upgraded);
    let steps = migrations(&upgraded).len();
    drop(upgraded);

    let v8 = open_at("graph_xref_risk_upstream_wait");
    assert_eq!(&migrations(&v8)[steps..], &[("rsk".to_owned(), 7, 8, true)]);
    assert_eq!(rows(&v8), before);
    assert_eq!(queued(&v8), previous_queue);
    assert_eq!(
        v8.read(
            |view| view.query_row("SELECT upstream_wait FROM rsk_pending", &[], |row| {
                row.get_opt_text(0)
            })
        )
        .unwrap(),
        None
    );
}

#[test]
fn nfr_006_upgrade_from_model_dictionary_sources_keeps_project_data() {
    run_point("model_dictionary_sources");
}

#[test]
fn nfr_006_upgrade_from_reading_revision_keeps_project_data() {
    run_point("reading_revision");
}

#[test]
fn nfr_006_upgrade_from_counted_values_keeps_project_data() {
    run_point_with("counted_values", Some(check_entity_page_keys));
}

#[test]
fn nfr_006_upgrade_from_entity_page_keys_keeps_project_data() {
    run_point("entity_page_keys");
}

#[test]
fn nfr_006_upgrade_from_reading_revision_entity_page_keys_keeps_project_data() {
    run_point("reading_revision_entity_page_keys");
}

#[test]
fn nfr_006_upgrade_from_mention_status_counts_keeps_project_data() {
    run_point("mention_status_counts");
}

fn mention_status_index_count(db: &Db) -> i64 {
    db.read(|view| {
        view.query_i64(
            "SELECT count(*) FROM sqlite_schema
             WHERE type='index' AND name='ext_mention_status_counts' AND tbl_name='ext_mention'",
            &[],
        )
    })
    .expect("读提及计数索引")
}

#[test]
fn nfr_006_mention_status_index_rolls_back_before_migration_commit() {
    let env = super::Env::new();
    let current = &crate::modules::extract::PROJECT_MIGRATIONS;
    let at = current
        .steps
        .iter()
        .position(|step| step.name == "mention_status_counts")
        .expect("提及计数迁移");
    let old = ModuleMigrations {
        steps: &current.steps[..at],
        ..*current
    };
    let through_index = ModuleMigrations {
        steps: &current.steps[..=at],
        ..*current
    };
    let open = |module: &ModuleMigrations, auditor: Arc<dyn crate::infra::db::Auditor>| {
        env.open_with("project.db", super::Env::project_kind(), auditor, &[module])
    };
    let db = open(&old, Arc::new(SqlAuditor::new())).expect("旧库");
    let before = migrations(&db);
    assert_eq!(mention_status_index_count(&db), 0);
    drop(db);

    // 索引已经创建时让迁移审计失败，验证 DDL 与版本记录仍一起回滚。
    let failing = super::FlakyAuditor::new();
    failing.start_failing();
    assert!(matches!(
        open(&through_index, failing),
        Err(crate::infra::db::DbError::Audit(_))
    ));
    let db = open(&old, Arc::new(SqlAuditor::new())).expect("仍能按旧版打开");
    assert_eq!(mention_status_index_count(&db), 0);
    assert_eq!(migrations(&db), before);
    drop(db);

    for _ in 0..2 {
        let db = open(&through_index, Arc::new(SqlAuditor::new())).expect("续跑迁移");
        assert_eq!(mention_status_index_count(&db), 1);
        assert_eq!(
            migrations(&db)[before.len()..],
            [(
                "ext".to_owned(),
                at as u64,
                u64::from(current.steps[at].version),
                true
            )]
        );
        assert!(matches!(
            verify_chain(&db).expect("检查审计链"),
            ChainVerdict::Intact { .. }
        ));
    }
}

fn check_entity_page_keys(upgraded: &Upgraded) {
    check_restored(upgraded);
    upgraded
        .session
        .db
        .read(|view| {
            for (name, pragma, columns, predicate) in [
                (
                    "ers_entity_page_keys",
                    "PRAGMA index_xinfo(ers_entity_page_keys)",
                    &[
                        ("entity_type", 0),
                        ("confidence", 1),
                        ("id", 0),
                        ("state", 0),
                    ][..],
                    "id=canonical_id AND deleted=0 AND state<>'rejected'",
                ),
                (
                    "grf_relation_page_keys",
                    "PRAGMA index_xinfo(grf_relation_page_keys)",
                    &[
                        ("from_entity_id", 0),
                        ("to_entity_id", 0),
                        ("relation_type", 0),
                        ("identity_attributes_json", 0),
                        ("state", 0),
                    ][..],
                    "deleted=0 AND state<>'rejected' AND from_entity_id<>to_entity_id",
                ),
            ] {
                let keys: Vec<_> = view
                    .query_all(pragma, &[], |row| {
                        if row.get_i64(5)? == 0 {
                            return Ok(None);
                        }
                        Ok(Some((row.get_text(2)?, row.get_i64(3)?)))
                    })?
                    .into_iter()
                    .flatten()
                    .collect();
                assert!(
                    keys.iter()
                        .map(|(column, desc)| (column.as_str(), *desc))
                        .eq(columns.iter().copied()),
                    "{name}"
                );
                let sql = view.query_row(
                    "SELECT sql FROM sqlite_schema WHERE type='index' AND name=?1",
                    &[name.into()],
                    |row| row.get_text(0),
                )?;
                assert_eq!(
                    sql.split_once("WHERE")
                        .unwrap()
                        .1
                        .trim()
                        .trim_end_matches(';'),
                    predicate
                );
            }
            Ok::<_, SqlError>(())
        })
        .unwrap();
}

/// 第 8 版带处置与证据的风险结果，升级后原样留着，旧证据行标明还没认过。
#[test]
fn nfr_006_grf_008_upgrade_keeps_decided_findings_and_their_evidence() {
    use clairmap_contracts::finding::{EvidenceRef, EvidenceRole, FindingEvidence};

    const FINDING: &str = "fnd_72000000000000000000000000000000";
    const DOC: &str = "doc_72000000000000000000000000000001";
    fn evidence(retired: bool) -> String {
        serde_json::to_string(&FindingEvidence {
            role: EvidenceRole::Location,
            reference: EvidenceRef::Document {
                document_id: DOC.into(),
            },
            hidden: None,
            block_kind: None,
            subkind: None,
            source: None,
            origin: None,
            band: None,
            first_seen: None,
            retired,
            unavailable: false,
            unplaced: false,
        })
        .unwrap()
    }
    let seed_old = |db: &Db,
                    _: &crate::infra::crypto::keystore::ProjectKeys,
                    _: &crate::infra::crypto::keystore::ClientIdentity,
                    _: &str| {
        db.write(OpSpec::new(AuditAction::RiskAnalyze, Via::Cli), |tx| {
            let client = tx.client_id().to_owned();
            tx.execute(
                "INSERT INTO rsk_finding(id,canonical_id,anchor_kind,anchor_key,finding_type,rule,severity,score,
                   band,display_state,active,model_only,fingerprint,payload,last_seen,created_by,created_hlc)
                 VALUES (?1,?1,'document',?2,'plaintext_credential','fixture',2,1.0,'high','fixed',1,0,
                   'legacy','{}',30,?3,10)",
                &[FINDING.into(), DOC.into(), client.as_str().into()],
            )?;
            for (key, first, updated, deleted) in [("old", 10, 30, true), ("new", 30, 30, false)] {
                tx.execute(
                    "INSERT INTO rsk_finding_evidence(finding_id,reference_key,document_id,payload,last_seen,
                       created_by,created_hlc,updated_by,updated_hlc,deleted)
                     VALUES (?1,?2,?3,?4,?5,?6,?5,?6,?7,?8)",
                    &[
                        FINDING.into(),
                        key.into(),
                        DOC.into(),
                        evidence(deleted).as_str().into(),
                        i64::from(first).into(),
                        client.as_str().into(),
                        i64::from(updated).into(),
                        deleted.into(),
                    ],
                )?;
            }
            tx.execute(
                "INSERT INTO rsk_decision VALUES ('dec_fixture',?1,?2,1,20,'{\"fixture\":true}')",
                &[FINDING.into(), client.as_str().into()],
            )?;
            Ok::<_, SqlError>(())
        })
        .unwrap();
    };
    let check = |upgraded: &Upgraded| {
        upgraded
            .session
            .db
            .read(|view| {
                assert_eq!(
                    view.query_all(
                        "SELECT reference_key,payload,created_hlc,updated_hlc,deleted,absent IS NULL
                         FROM rsk_finding_evidence ORDER BY created_hlc",
                        &[],
                        |row| Ok((
                            row.get_text(0)?,
                            row.get_text(1)?,
                            row.get_i64(2)?,
                            row.get_i64(3)?,
                            row.get_i64(4)?,
                            row.get_i64(5)?,
                        ))
                    )?,
                    [
                        ("old".to_owned(), evidence(true), 10, 30, 1, 1),
                        ("new".to_owned(), evidence(false), 30, 30, 0, 1),
                    ]
                );
                assert_eq!(
                    view.query_row(
                        "SELECT f.id||f.display_state||d.hlc||d.envelope
                         FROM rsk_finding f JOIN rsk_decision d ON d.finding_id=f.id",
                        &[],
                        |row| row.get_text(0),
                    )?,
                    format!("{FINDING}fixed20{{\"fixture\":true}}")
                );
                assert_eq!(
                    view.query_i64("SELECT count(*) FROM rsk_counted_value", &[])?,
                    0
                );
                Ok(())
            })
            .unwrap();
    };
    run_point_with_legacy(
        "model_dictionary_sources",
        Some(seed_old),
        Some(check),
        None,
        None,
    );
}

/// 上一个冻结点没有资料：另写入旧资料与导入批次，再升级。
#[test]
fn nfr_006_upgrade_leaves_old_documents_without_a_read_as_choice() {
    run_point_with_legacy(
        "model_dictionary_sources",
        Some(seed_documents_before_read_as),
        Some(check_no_read_as),
        None,
        None,
    );
}

const DOCUMENTS_BEFORE_READ_AS: &[&str] = project_seed_slice_3_plus!(
    "INSERT INTO prs_result (document_id, generation, state, task_id, parser_id, parser_version, detected, \
     declared_extension, created_hlc, created_by) \
     VALUES ('doc_11111111111111111111111111111111', 0, 'current', '0190aaaa-0000-7000-8000-0000000000f1', \
     'clairmap.text', '1', 'text', 'txt', $HLC, '$CLIENT')",
    "UPDATE ing_batch_run SET state = 'running', finished_ms = NULL \
     WHERE batch_id = '0190aaaa-0000-7000-8000-0000000000d1'",
);

fn seed_documents_before_read_as(
    db: &Db,
    _keys: &crate::infra::crypto::keystore::ProjectKeys,
    _client: &crate::infra::crypto::keystore::ClientIdentity,
    project_id: &str,
) {
    seed(
        db,
        AuditAction::Import,
        DOCUMENTS_BEFORE_READ_AS,
        project_id,
    );
}

/// 两个模块的迁移之间出错：`ing` 的一步已提交，`prs` 的一步整步回滚；旧资料不动，修好后再打开接着升级。
#[test]
fn nfr_006_a_read_as_upgrade_that_fails_halfway_can_be_resumed() {
    let point = FREEZE_POINTS
        .iter()
        .find(|point| point.name == "model_dictionary_sources")
        .expect("冻结点");
    let env = Env::new();
    let project_id = uuid_v7().expect("项目 ID");
    let project_dir = project::project_dir(&env.data_dir(), &project_id);
    let kind = DbKind::Project {
        project_id: project_id.clone(),
    };
    let master = create_master_key(&env.key_dir()).expect("主密钥");
    let client = create_client(&env.data_dir(), &master).expect("客户端记录");
    fs::create_dir_all(&project_dir).expect("项目目录");
    let keys = create_project_keys(&master, &project_dir, &project_id).expect("项目密钥");
    let open = |modules: &[&ModuleMigrations]| {
        Db::open(
            &project_dir.join(project::PROJECT_DB_FILE),
            &keys.db_key(),
            OpenOptions::new(kind.clone(), client.client_id()),
            Arc::new(SqlAuditor::new()),
            modules,
        )
    };
    let count = |db: &Db, sql: &str| db.read(|view| view.query_i64(sql, &[])).expect("读");
    let documents = "SELECT count(*) FROM ing_document";
    let column = |table: &str| {
        format!("SELECT count(*) FROM pragma_table_info('{table}') WHERE name = 'read_as'")
    };

    let current = current_project(&kind);
    let frozen = frozen_modules(&current, point.project);
    let db = open(&frozen.iter().collect::<Vec<_>>()).expect("旧库");
    seed(
        &db,
        AuditAction::Import,
        DOCUMENTS_BEFORE_READ_AS,
        &project_id,
    );
    let before = count(&db, documents);
    drop(db);

    let mut broken = frozen_modules(&current, point.project);
    for module in &mut broken {
        let full = current
            .iter()
            .find(|full| full.module == module.module)
            .expect("模块");
        module.steps = match module.module {
            "ing" => &full.steps[..5],
            "prs" => {
                let mut steps: Vec<Migration> = full.steps[..3]
                    .iter()
                    .map(|step| Migration {
                        version: step.version,
                        name: step.name,
                        sql: step.sql,
                    })
                    .collect();
                steps.push(Migration {
                    version: 4,
                    name: "read_as",
                    sql: "ALTER TABLE prs_result ADD COLUMN read_as TEXT;\nALTER TABLE prs_result ADD",
                });
                Box::leak(steps.into_boxed_slice())
            }
            _ => module.steps,
        };
    }
    assert!(open(&broken.iter().collect::<Vec<_>>()).is_err());
    assert_eq!(backups(&project_dir, "project.db").len(), 1, "起点有备份");
    let mut halfway = frozen_modules(&current, point.project);
    for module in &mut halfway {
        if module.module == "ing" {
            module.steps = &current
                .iter()
                .find(|full| full.module == "ing")
                .expect("模块")
                .steps[..5];
        }
    }
    let db = open(&halfway.iter().collect::<Vec<_>>()).expect("停在两步之间");
    assert_eq!(count(&db, documents), before);
    assert_eq!(count(&db, &column("ing_document")), 1);
    assert_eq!(count(&db, &column("prs_result")), 0, "失败的一步不留半截");
    drop(db);

    for _ in 0..2 {
        let db = open(&current).expect("接着升级，再次打开");
        assert_eq!(count(&db, documents), before);
        assert_eq!(count(&db, &column("prs_result")), 1);
        assert_eq!(
            count(
                &db,
                "SELECT count(*) FROM prs_result WHERE read_as IS NOT NULL"
            ),
            0
        );
        let steps: usize = current.iter().map(|module| module.steps.len()).sum();
        assert_eq!(migrations(&db).len(), steps, "每一步只记一次");
        assert!(matches!(
            verify_chain(&db).expect("校验"),
            ChainVerdict::Intact { .. }
        ));
    }
}

/// 旧资料升级后没有指定过读法，条目也没有处置（只加可空列，不回填）。
fn check_no_read_as(upgraded: &Upgraded) {
    upgraded
        .session
        .db
        .read(|view| {
            assert!(view.query_i64("SELECT count(*) FROM ing_document", &[])? > 0);
            assert_eq!(
                view.query_i64(
                    "SELECT count(*) FROM ing_document WHERE read_as IS NOT NULL",
                    &[],
                )?,
                0
            );
            assert_eq!(
                view.query_i64(
                    "SELECT count(*) FROM ing_item \
                     WHERE read_as_outcome IS NOT NULL OR read_as_task_id IS NOT NULL",
                    &[],
                )?,
                0
            );
            assert_eq!(
                view.query_i64(
                    "SELECT count(*) FROM prs_result WHERE state = 'current' AND read_as IS NULL \
                     AND read_as_from_generation IS NULL AND read_as_table_content IS NULL",
                    &[],
                )?,
                1
            );
            Ok(())
        })
        .expect("旧资料没有读法选择");
}

/// 中断的一批导入（登记了处置）与指定按表格读的资料。
const READ_AS_SEED: &[&str] = project_seed_slice_3_plus!(
    "UPDATE ing_batch_run SET state = 'running', finished_ms = NULL \
     WHERE batch_id = '0190aaaa-0000-7000-8000-0000000000d1'",
    "UPDATE ing_document SET read_as = 'table' \
     WHERE document_id = 'doc_11111111111111111111111111111111'",
    "UPDATE ing_item SET read_as_outcome = 'registered', \
     read_as_task_id = '0190aaaa-0000-7000-8000-0000000000f1' \
     WHERE document_id = 'doc_11111111111111111111111111111111'",
    "INSERT INTO prs_result (document_id, generation, state, task_id, parser_id, parser_version, detected, \
     declared_extension, created_hlc, created_by, read_as, read_as_from_generation, read_as_table_content) \
     VALUES ('doc_11111111111111111111111111111111', 1, 'current', '0190aaaa-0000-7000-8000-0000000000f1', \
     'clairmap.text', '1', 'tsv', 'txt', $HLC, '$CLIENT', 'table', 1, 'first_column_only')",
);

fn check_read_as(upgraded: &Upgraded) {
    upgraded
        .session
        .db
        .read(|view| {
            assert_eq!(
                view.query_i64(
                    "SELECT count(*) FROM ing_document WHERE read_as = 'table'",
                    &[],
                )?,
                1
            );
            assert_eq!(
                view.query_i64(
                    "SELECT count(*) FROM ing_item WHERE read_as_outcome = 'registered' \
                     AND read_as_task_id = '0190aaaa-0000-7000-8000-0000000000f1'",
                    &[],
                )?,
                1
            );
            assert_eq!(
                view.query_i64(
                    "SELECT count(*) FROM prs_result WHERE read_as = 'table' \
                     AND read_as_from_generation = 1 \
                     AND read_as_table_content = 'first_column_only'",
                    &[],
                )?,
                1
            );
            Ok(())
        })
        .expect("读法选择、处置与摘要保留");
}

/// 指定读取方式之后的数据目录以当前程序打开：选择与条目处置都还在。
#[test]
fn nfr_006_upgrade_from_read_as_keeps_choices_and_outcomes() {
    run_point("read_as");
}

#[test]
fn nfr_006_upgrade_from_risk_document_rules_keeps_project_data() {
    run_point("risk_document_rules");
}

/// 升级只加列和索引：旧结果留着，每份资料按哪版规则算的留空，等用户启动重算。
#[test]
fn nfr_006_grf_008_risk_v8_results_upgrade_without_a_rule_record() {
    let env = Env::new();
    let path = env.root().join("risk-v8.db");
    let kind = DbKind::Project {
        project_id: OTHER_PROJECT.to_owned(),
    };
    let current = current_project(&kind);
    let open_at = |name| {
        let point = FREEZE_POINTS
            .iter()
            .find(|point| point.name == name)
            .unwrap();
        let modules = frozen_modules(&current, point.project);
        Db::open(
            &path,
            &[0x41; 32],
            OpenOptions::new(kind.clone(), OTHER_PROJECT),
            Arc::new(SqlAuditor::new()),
            &modules.iter().collect::<Vec<_>>(),
        )
        .unwrap()
    };
    let old = open_at("read_as");
    seed(
        &old,
        AuditAction::RiskAnalyze,
        &[
            r#"INSERT INTO rsk_doc_profile(document_id,input_revision,counters,exclusions,indexed)
             VALUES ('doc_v8','revision-v8','{"a":1}','{}',1)"#,
            "UPDATE rsk_state SET fingerprint='fingerprint-v8' WHERE key='project'",
        ],
        OTHER_PROJECT,
    );
    let rows = |db: &Db| {
        db.read(|view| {
            view.query_row(
                "SELECT json_array(document_id,input_revision,counters,exclusions,indexed,
                   (SELECT fingerprint FROM rsk_state WHERE key='project')) FROM rsk_doc_profile",
                &[],
                |row| row.get_text(0),
            )
        })
        .unwrap()
    };
    let before = rows(&old);
    let steps = migrations(&old).len();
    drop(old);

    let upgraded = open_at("risk_document_rules");
    assert_eq!(
        &migrations(&upgraded)[steps..],
        &[("rsk".to_owned(), 8, 9, true)]
    );
    assert_eq!(rows(&upgraded), before);
    assert_eq!(
        upgraded
            .read(|view| view.query_row(
                "SELECT rules_fingerprint,project_rules_fingerprint FROM rsk_doc_profile JOIN rsk_state",
                &[],
                |row| Ok((row.get_opt_text(0)?, row.get_opt_text(1)?)),
            ))
            .unwrap(),
        (None, None)
    );
}

/// 旧版留下的批次：`remind` 有一条带出处（当时重新登记了）、一条不带；`append`、展开成员与随手记各有一条重复；
/// 没有收尾的 `remind`；只有新增的（种子里原有的）。
const DUPLICATES_BEFORE_RESTORED: &[&str] = &[
    "INSERT INTO ing_batch (batch_id, kind, source, on_duplicate, created_by, created_hlc) \
     VALUES ('0190aaaa-0000-7000-8000-0000000000d3', 'import', NULL, 'remind', '$CLIENT', $HLC), \
     ('0190aaaa-0000-7000-8000-0000000000d4', 'import', NULL, 'append', '$CLIENT', $HLC), \
     ('0190aaaa-0000-7000-8000-0000000000d5', 'expand', NULL, 'append', '$CLIENT', $HLC), \
     ('0190aaaa-0000-7000-8000-0000000000d6', 'note', NULL, 'append', '$CLIENT', $HLC), \
     ('0190aaaa-0000-7000-8000-0000000000d7', 'import', NULL, 'remind', '$CLIENT', $HLC)",
    "INSERT INTO ing_batch_run (batch_id, state, runs, started_ms, finished_ms, files_seen, duplicate) \
     VALUES ('0190aaaa-0000-7000-8000-0000000000d3', 'done', 1, 1, 2, 2, 2), \
     ('0190aaaa-0000-7000-8000-0000000000d4', 'done', 1, 1, 2, 1, 1), \
     ('0190aaaa-0000-7000-8000-0000000000d5', 'done', 1, 1, 2, 1, 1), \
     ('0190aaaa-0000-7000-8000-0000000000d6', 'done', 1, 1, 2, 1, 1), \
     ('0190aaaa-0000-7000-8000-0000000000d7', 'running', 1, 1, NULL, 0, 0)",
    "INSERT INTO ing_item (batch_id, item_key, seq, entry, status, provenance_id, document_id, path, size, \
     finished_ms) VALUES \
     ('0190aaaa-0000-7000-8000-0000000000d3', '55555555555555555555555555555555', 0, 'file', 'duplicate', \
     'prv_55555555555555555555555555555555', 'doc_11111111111111111111111111111111', 'a.txt', 5, 2), \
     ('0190aaaa-0000-7000-8000-0000000000d3', '66666666666666666666666666666666', 1, 'file', 'duplicate', \
     NULL, 'doc_11111111111111111111111111111111', 'b.txt', 5, 2), \
     ('0190aaaa-0000-7000-8000-0000000000d4', '77777777777777777777777777777777', 0, 'file', 'duplicate', \
     'prv_77777777777777777777777777777777', 'doc_11111111111111111111111111111111', 'c.txt', 5, 2), \
     ('0190aaaa-0000-7000-8000-0000000000d7', '88888888888888888888888888888888', 0, 'file', 'duplicate', \
     'prv_88888888888888888888888888888888', 'doc_11111111111111111111111111111111', 'd.txt', 5, 2)",
];

fn seed_duplicates_before_restored(
    db: &Db,
    _keys: &crate::infra::crypto::keystore::ProjectKeys,
    _client: &crate::infra::crypto::keystore::ClientIdentity,
    project_id: &str,
) {
    seed(
        db,
        AuditAction::Import,
        DUPLICATES_BEFORE_RESTORED,
        project_id,
    );
}

/// 各批的份数与各条的标记，按 ID 排。
type RestoredRows = Vec<(String, Option<i64>)>;

fn restored_rows(upgraded: &Upgraded, table: &str, key: &str) -> RestoredRows {
    upgraded
        .session
        .db
        .read(|view| {
            view.query_all(
                &format!("SELECT {key}, restored FROM {table} ORDER BY {key}"),
                &[],
                |row| Ok((row.get_text(0)?, row.get_opt_i64(1)?)),
            )
        })
        .expect("读")
}

/// `remind` 的照实补上，`append` 的重复项分不出来，留空；没有重复项的批次是 0；没有收尾的留空。
fn check_backfilled(upgraded: &Upgraded) {
    let expected = |rows: &[(&str, Option<i64>)]| -> RestoredRows {
        rows.iter()
            .map(|(key, value)| ((*key).to_string(), *value))
            .collect()
    };
    assert_eq!(
        restored_rows(upgraded, "ing_batch_run", "batch_id"),
        expected(&[
            // 种子里的这一批没有收尾
            ("0190aaaa-0000-7000-8000-0000000000d1", None),
            ("0190aaaa-0000-7000-8000-0000000000d2", Some(0)),
            ("0190aaaa-0000-7000-8000-0000000000d3", Some(1)),
            ("0190aaaa-0000-7000-8000-0000000000d4", None),
            ("0190aaaa-0000-7000-8000-0000000000d5", None),
            ("0190aaaa-0000-7000-8000-0000000000d6", None),
            ("0190aaaa-0000-7000-8000-0000000000d7", None),
        ])
    );
    let marked: RestoredRows = restored_rows(upgraded, "ing_item", "item_key")
        .into_iter()
        .filter(|(_, value)| value.is_some())
        .collect();
    assert_eq!(
        marked,
        expected(&[
            ("55555555555555555555555555555555", Some(1)),
            ("66666666666666666666666666666666", Some(0)),
            ("88888888888888888888888888888888", Some(1)),
        ])
    );
}

#[test]
fn nfr_006_upgrade_fills_in_what_old_batches_can_tell_and_leaves_the_rest_unknown() {
    run_point_with_legacy(
        "read_as",
        Some(seed_duplicates_before_restored),
        Some(check_backfilled),
        None,
        None,
    );
}

const RESTORED_SEED: &[&str] = project_seed_slice_3_plus!(
    "UPDATE ing_batch_run SET restored = 1, duplicate = 1 \
     WHERE batch_id = '0190aaaa-0000-7000-8000-0000000000d1'",
    "UPDATE ing_item SET status = 'duplicate', restored = 1 \
     WHERE document_id = 'doc_11111111111111111111111111111111'",
);

fn check_restored(upgraded: &Upgraded) {
    let total = |rows: RestoredRows| -> i64 { rows.iter().filter_map(|row| row.1).sum() };
    assert_eq!(
        total(restored_rows(upgraded, "ing_batch_run", "batch_id")),
        1
    );
    assert_eq!(total(restored_rows(upgraded, "ing_item", "item_key")), 1);
}

/// 记了重新登记份数之后的数据目录以当前程序打开：份数与逐份标记都还在。
#[test]
fn nfr_006_upgrade_from_restored_keeps_counts_and_marks() {
    run_point("restored");
}
