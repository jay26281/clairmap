//! [`Inputs`] 的真实现：按文档 ID 从导入模块的记录取输入、按扩展名分派种类（ADR-0035 D51 第 3 点、D54 第 7 点）。
//!
//! 两样查询都只读项目库：输入经 `modules::ingest::parse_input`（对象 ID、长度、SHA-256、最早出处的扩展名），来源经
//! `modules::ingest::document_origin`（随手记的 `format_hint` 固定给 `md`，D52 第 9 点）；种类由 `kinds::kind_for_extension`
//! 按扩展名查表（纯字符串比较，缺省 `text`），容器类属性由 `infra::sandbox::kind_spec` 的登记给出。不读 `ing_` 表（ARC-005）。
//!
//! 改派：本切片对全部二进制族返回 `None`（D51 第 4 点：它们还没有登记种类），任务记 `unsupported`。

use clairmap_contracts::worker::{MagicFamily, Reason, WorkerKind};

use super::kinds::{kind_for_extension, kind_for_family};
use super::lane::{InputSpec, Inputs};
use crate::infra::db::{Db, Query};
use crate::infra::sandbox::worker::kind_spec;
use crate::modules::ingest::{self, DocumentOrigin};

/// 笔记的 `format_hint`（D52 第 9 点）：核心经 ingest 得知文档来自笔记时给 `md`；worker 照常识别，不为笔记开旁路。
pub(crate) const NOTE_FORMAT_HINT: &str = "md";

/// 消费运行的输入查询：持有项目的库（只读）。
pub(crate) struct SessionInputs<'a> {
    pub(crate) db: &'a Db,
    changed_sources: (bool, bool, bool),
}

impl<'a> SessionInputs<'a> {
    pub(crate) fn new(db: &'a Db) -> Self {
        Self {
            db,
            changed_sources: (false, false, false),
        }
    }

    /// 进入消费前读取当前的 OCR 和模型配置。
    pub(crate) fn with_changed_sources(mut self, ocr: bool, note: bool, block: bool) -> Self {
        self.changed_sources = (ocr, note, block);
        self
    }

    /// 文档的输入规格（[`Inputs::input`] 的实现，不经 trait 便于命令层与测试直接调用）。
    pub(crate) fn spec_of(&self, subject_id: &str) -> Result<Option<InputSpec>, Reason> {
        self.db
            .read(|view| Ok(Self::spec_in(view, subject_id)))
            .map_err(|_| Reason::Internal)?
    }

    /// 同 [`SessionInputs::spec_of`]，在调用方已打开的读快照里查（[`Inputs::input_in`]）。
    fn spec_in(view: &Query<'_>, subject_id: &str) -> Result<Option<InputSpec>, Reason> {
        let input = ingest::parse_input(view, subject_id).map_err(|_| Reason::Internal)?;
        let origin = ingest::document_origin(view, subject_id).map_err(|_| Reason::Internal)?;
        // 文档不存在（或已墓碑、记录坏了）为 `Ok(None)`：消费循环让任务以 `integrity` 失败（[`Inputs::input`] 的约定）。
        let (Some(input), Some(origin)) = (input, origin) else {
            return Ok(None);
        };
        let declared_extension = match origin {
            DocumentOrigin::Note => Some(NOTE_FORMAT_HINT.to_string()),
            DocumentOrigin::File => input.format_hint,
        };
        // 用户指定按表格读的，只换交给解析的格式提示；声明的扩展名仍是真实文件名的（D201）。
        let read_as_table =
            ingest::reads_as_table(view, subject_id).map_err(|_| Reason::Internal)?;
        let format_hint = if read_as_table {
            Some(ingest::TABLE_HINT.to_string())
        } else {
            declared_extension.clone()
        };
        let worker_kind = kind_for_extension(format_hint.as_deref());
        let container = kind_spec(&worker_kind)
            .map(|spec| spec.container)
            .unwrap_or(false);
        Ok(Some(InputSpec {
            object_id: input.object_id,
            plain_len: input.plain_len,
            sha256: input.sha256,
            declared_extension,
            format_hint,
            read_as_table,
            worker_kind,
            container,
        }))
    }
}

impl Inputs for SessionInputs<'_> {
    fn changed_sources_ready(&self, ocr: bool, model: bool, note: bool) -> bool {
        (!ocr || self.changed_sources.0)
            && (!model
                || if note {
                    self.changed_sources.1
                } else {
                    self.changed_sources.2
                })
    }

    fn input(&self, subject_id: &str) -> Result<Option<InputSpec>, Reason> {
        self.spec_of(subject_id)
    }

    fn input_in(&self, view: &Query<'_>, subject_id: &str) -> Result<Option<InputSpec>, Reason> {
        Self::spec_in(view, subject_id)
    }

    fn kind_for(&self, family: MagicFamily) -> Option<(WorkerKind, bool)> {
        // 本切片没有为任何二进制族登记种类（D51 第 4 点）：`kinds::kind_for_family` 对全部族返回 `None`。
        kind_for_family(family)
    }
}
