//! 解析器面对的块发射接口：在 [`IrEmitter`](crate::emit::IrEmitter)（攒批、截断、计数）之上，给解析器一个带**限额计数、
//! 截断与略去量统计**的发射口（ADR-0035 D53 第 5 点；sandbox.md 第 11.2 节）。
//!
//! 解析器不自己拼 `WireBlock` 的 JSON，只描述“这一块是什么”：类型、文本、定位、父块、来源。发射器负责：
//!
//! - 块数到 `max_blocks`、输出到停止线：返回 [`Flow::Stop`]，解析器停止产出；之后的块只计入略去量；
//! - 单块文本到 `max_block_text`、非正文字符串到 `max_string`：在字符边界上截断，计入 `truncated_texts`；
//! - 嵌套深度到 `max_depth`：按核心的规则（`parent` 只能指向更早的块）拒绝，返回 [`Flow::Stop`]；
//! - 一切经 `IrEmitter` 发出（去掉 NUL、攒批、帧上限）。
//!
//! 调用方在 `Flow::Stop` 之后仍可继续解析以算出略去了多少（`skip_block(bytes)`），但不发帧。

use clairmap_contracts::ir::{BlockKind, HiddenReason, Locator, QualityFlag, TextOrigin};
use clairmap_contracts::worker::WireBlock;

use crate::emit::{Flow, IrEmitter};

/// 一块的描述（解析器给出；`seq` 由发射器分配）。不实现 `Debug`：文本是资料内容。
#[derive(Clone, PartialEq)]
pub(crate) struct BlockSpec {
    pub(crate) kind: BlockKind,
    pub(crate) text: String,
    pub(crate) locator: Locator,
    /// 父块的块号（发射器返回的 [`BlockNo`]），只能指向更早的块。
    pub(crate) parent: Option<BlockNo>,
    pub(crate) hidden: Option<HiddenReason>,
    pub(crate) origin: TextOrigin,
    pub(crate) confidence: Option<f32>,
}

impl BlockSpec {
    /// 最常用的一块：可见、文件自带的文本、没有父块。
    pub(crate) fn new(kind: BlockKind, text: impl Into<String>, locator: Locator) -> Self {
        Self {
            kind,
            text: text.into(),
            locator,
            parent: None,
            hidden: None,
            origin: TextOrigin::Native,
            confidence: None,
        }
    }

    /// 设父块。
    pub(crate) fn with_parent(mut self, parent: BlockNo) -> Self {
        self.parent = Some(parent);
        self
    }

    /// 设文本来源（字符串兜底用 `Strings`）。
    pub(crate) fn with_origin(mut self, origin: TextOrigin) -> Self {
        self.origin = origin;
        self
    }
}

/// 发射器分配的块号（即到达序号；`ir-blocks.first` 的计数基础）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct BlockNo(pub(crate) u32);

/// 解析器的发射口。包着一个 [`IrEmitter`]，统计截断与略去；`finish` 给出 `done` 要的汇总与要加的质量标记。
pub(crate) struct BlockEmitter<'e, S> {
    emitter: &'e mut IrEmitter,
    sink: std::marker::PhantomData<S>,
    /// 被截断过的文本数（单块文本或非正文字符串超限）。
    truncated_texts: u32,
    /// 因嵌套深度超限被拒的块数。
    depth_omitted: u32,
    /// 解析器自己截掉的内容的字节数（[`BlockEmitter::note_omitted`]，轨道 T1 追加）：发射器不知道这一项。
    omitted_bytes: u64,
    /// 经 [`BlockEmitter::skip`] 记下的字节数：调用方据此不重复记没读的输入。
    skipped_bytes: u64,
    structure: Option<usize>,
}

impl<'e, S> BlockEmitter<'e, S> {
    /// 包住一个 `IrEmitter`（调用方先 `IrEmitter::new(&task.limits)`）。
    pub(crate) fn new(emitter: &'e mut IrEmitter) -> Self {
        Self {
            emitter,
            sink: std::marker::PhantomData,
            truncated_texts: 0,
            depth_omitted: 0,
            omitted_bytes: 0,
            skipped_bytes: 0,
            structure: None,
        }
    }

    pub(crate) fn with_structure(mut self, max_string: Option<usize>) -> Self {
        self.structure = max_string;
        self
    }

    pub(crate) fn structure_enabled(&self) -> bool {
        self.structure.is_some()
    }

    /// 发一块。返回发出的块号（之后可以作子块的 `parent`），或 `None` 表示已停止（这一块计入略去量）。
    /// 文本在字符边界上截断到 `max_block_text`；非正文字符串（键路径、语言名）截断到 `max_string`。
    pub(crate) fn emit<Sink: crate::frame::IrSink>(
        &mut self,
        sink: &mut Sink,
        mut spec: BlockSpec,
    ) -> Result<Option<BlockNo>, crate::frame::ConnError> {
        let index = self.emitter.next_index();
        if spec.locator.structure.as_ref().is_some_and(|structure| {
            self.structure
                .is_none_or(|max_string| !structure.bounded(max_string))
        }) {
            spec.locator.structure = None;
        }
        let mut block = WireBlock {
            kind: spec.kind,
            text: spec.text,
            locator: spec.locator,
            parent: spec.parent.map(|BlockNo(index)| index),
            hidden: spec.hidden,
            origin: spec.origin,
            confidence: spec.confidence,
        };
        // 这里只做形状；截断与计数由 IrEmitter 做（它按 limits.max_block_text / max_string 截）。
        let _ = &mut block;
        match self.emitter.push(sink, block)? {
            Flow::Continue => Ok(Some(BlockNo(index))),
            Flow::Stop => Ok(None),
        }
    }

    /// 把攒着的块马上发出（ADR-0038 D86：识别完一张图就发，核心据此续期、边收边存）。
    pub(crate) fn flush<Sink: crate::frame::IrSink>(
        &mut self,
        sink: &mut Sink,
    ) -> Result<(), crate::frame::ConnError> {
        self.emitter.flush(sink)
    }

    /// 发射器已停止（块数或输出到了上限）：解析器应停止产出，之后用 `skip` 计略去量。
    pub(crate) fn stopped(&self) -> bool {
        self.emitter.stopped()
    }

    /// 记一块因停止而略去（`bytes` 是它的文本长度，计入略去字节）。
    pub(crate) fn skip(&mut self, bytes: usize) {
        self.skipped_bytes = self.skipped_bytes.saturating_add(bytes as u64);
        self.emitter.note_unread(bytes as u64);
    }

    /// 记略去的字节数但不停机（轨道 T1 追加，向后兼容）：解析器自己截掉的内容（如 csv 超过上限的字段文本），
    /// 不是没读的输入，所以不影响发射器继续收块。调用方把 [`BlockEmitter::omitted_bytes`] 并入 `done.stats.omitted_bytes`，
    /// 有这一项时 `done.quality` 要有 `truncated`。
    pub(crate) fn note_omitted(&mut self, bytes: u64) {
        self.omitted_bytes = self.omitted_bytes.saturating_add(bytes);
    }

    /// 经 [`BlockEmitter::note_omitted`] 记下的字节数。
    pub(crate) fn omitted_bytes(&self) -> u64 {
        self.omitted_bytes
    }

    /// 经 [`BlockEmitter::skip`] 记下的字节数（没读或没解析就略去的输入）。
    pub(crate) fn skipped_bytes(&self) -> u64 {
        self.skipped_bytes
    }

    /// 发出外部引用（`ir-refs` 帧，PRS-005 只记录不访问；轨道 T1 追加，向后兼容）：先冲出攒着的块，之后不能再发块。
    /// 本切片的四个解析器没有子文件，`children` 恒为空；外部引用超过 `max_external_refs` 的部分略去并标 `truncated`。
    pub(crate) fn refs<Sink: crate::frame::IrSink>(
        &mut self,
        sink: &mut Sink,
        external: Vec<clairmap_contracts::worker::WireExternalRef>,
    ) -> Result<(), crate::frame::ConnError> {
        self.emitter.refs(sink, Vec::new(), external)
    }

    /// 解析器自己截断了一段文本（如 csv 单行 1 GB、注释过长）：记一次，`done` 带 `truncated`。
    pub(crate) fn note_truncation(&mut self) {
        self.truncated_texts = self.truncated_texts.saturating_add(1);
    }

    /// 嵌套深度超限：核心会拒收，所以这里不发；计入略去并标 `truncated`。
    pub(crate) fn note_depth_omitted(&mut self) {
        self.depth_omitted = self.depth_omitted.saturating_add(1);
    }

    /// 解析器结束：给出要加进 `done.quality` 的标记（`truncated` 当且仅当有截断或略去；`partial_failure` 与 `unparsed_format`
    /// 由调用方按解析结果另加）。
    pub(crate) fn quality(&self) -> Vec<QualityFlag> {
        let mut quality = Vec::new();
        if self.truncated_texts > 0 || self.depth_omitted > 0 || self.emitter.stopped() {
            quality.push(QualityFlag::Truncated);
        }
        quality
    }

    /// 本层统计的截断文本数（并入 `done.stats.truncated_texts`）。
    pub(crate) fn truncated_texts(&self) -> u32 {
        self.truncated_texts
    }
}
