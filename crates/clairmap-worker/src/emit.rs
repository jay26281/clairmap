//! IR 帧的产出与内容层截断（规范第 8.8、11.2 节：worker 的义务，核心复核）。
//!
//! worker 的义务，逐条对应：
//! - 块数到 `max_blocks`、单块文本到 `max_block_text`、子文件引用数到 `max_child_refs`、外部引用数到 `max_external_refs`、
//!   非正文字符串到 `max_string`：在限额内截断，`done.quality` 含 `truncated`，`done.stats` 报告略去量；
//! - 帧层累计输出写到停止线就不再发块（停止线取 `output_stop`，并给 `done` 等收尾帧留出余量，不超过 `max_output`）；
//! - 去掉字符串里的 NUL（`warnings.nul_removed` 计去掉过 NUL 的字符串数）；
//! - 每帧载荷不超过 `max_frame`：块攒成批，批满即发；单块的 JSON 放不进一帧时继续截短其文本。
//!
//! 块文本一律在字符边界上截断，所以帧里的字符串都是合法 UTF-8（serde_json 只会产出合法的 JSON 字符串）。

use clairmap_contracts::ir::{ChildRef, QualityFlag};
use clairmap_contracts::worker::{
    DoneStats, DoneWarnings, FrameKind, IrRefs, TaskLimits, WireBlock, WireExternalRef,
};

use crate::frame::{ConnError, IrSink};

/// 给 `done` 等收尾帧留的余量（字节）：停止线不超过 `max_output` 减去它。
pub(crate) const CLOSING_RESERVE: u64 = 4096;

/// 一个 `ir-blocks` 帧的目标载荷上限（字节）：再受 `max_frame` 约束。小一些的批让内存占用与文档大小无关。
pub(crate) const BATCH_TARGET: usize = 1024 * 1024;

/// `{"first":<至多 10 位>,"blocks":[` 与 `]}` 的最大字节数。
const BLOCKS_OVERHEAD: usize = r#"{"first":4294967295,"blocks":[]}"#.len();

/// 再收一块还是到此为止。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Flow {
    Continue,
    Stop,
}

/// 收尾时交给 `done` 的内容。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Summary {
    pub(crate) stats: DoneStats,
    pub(crate) warnings: DoneWarnings,
    pub(crate) quality: Vec<QualityFlag>,
}

/// 内容层的发送器：攒批、截断、计数。
pub(crate) struct IrEmitter {
    limits: TaskLimits,
    stop_at: u64,
    frame_cap: usize,
    /// 已序列化、尚未发出的块，以逗号连接。
    batch: Vec<u8>,
    batch_count: u32,
    emitted: u32,
    /// 不再发块（块数或输出到了停止线）。
    stopped: bool,
    stats: DoneStats,
    warnings: DoneWarnings,
}

/// 去掉 NUL；返回是否去掉过。
fn strip_nul(text: &mut String) -> bool {
    if text.contains('\0') {
        text.retain(|ch| ch != '\0');
        true
    } else {
        false
    }
}

/// 在字符边界上截到不超过 `max` 字节；返回截掉的字节数。
fn truncate_to(text: &mut String, max: usize) -> usize {
    if text.len() <= max {
        return 0;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let cut = text.len() - end;
    text.truncate(end);
    cut
}

impl IrEmitter {
    pub(crate) fn new(limits: &TaskLimits) -> Self {
        let stop_at = limits
            .output_stop
            .min(limits.max_output.saturating_sub(CLOSING_RESERVE));
        let frame_cap = usize::try_from(limits.max_frame)
            .unwrap_or(usize::MAX)
            .min(BATCH_TARGET);
        Self {
            limits: *limits,
            stop_at,
            frame_cap,
            batch: Vec::new(),
            batch_count: 0,
            emitted: 0,
            stopped: false,
            stats: DoneStats::default(),
            warnings: DoneWarnings::default(),
        }
    }

    /// 已发出（含已攒批）的块数，即下一块的到达序号。
    pub(crate) fn next_index(&self) -> u32 {
        self.emitted.saturating_add(self.batch_count)
    }

    pub(crate) fn stopped(&self) -> bool {
        self.stopped
    }

    /// 记一次因限额没有处理的输入（如取数配额用尽后没读的字节）：计入略去字节并标 `truncated`。
    pub(crate) fn note_unread(&mut self, bytes: u64) {
        if bytes > 0 {
            self.stats.omitted_bytes = self.stats.omitted_bytes.saturating_add(bytes);
            self.stop();
        }
    }

    /// 记子文件的计数（`child` 帧由调用方发，这里只汇总进 `done.stats`）。
    pub(crate) fn note_children(&mut self, sent: u32, omitted: u32, omitted_bytes: u64) {
        self.stats.children = sent;
        self.stats.omitted_children = self.stats.omitted_children.saturating_add(omitted);
        self.stats.omitted_bytes = self.stats.omitted_bytes.saturating_add(omitted_bytes);
    }

    fn stop(&mut self) {
        if !self.stopped {
            self.stopped = true;
            self.warnings.truncated = self.warnings.truncated.saturating_add(1);
        }
    }

    fn omit(&mut self, text_len: usize) {
        self.stats.omitted_blocks = self.stats.omitted_blocks.saturating_add(1);
        self.stats.omitted_bytes = self
            .stats
            .omitted_bytes
            .saturating_add(u64::try_from(text_len).unwrap_or(u64::MAX));
    }

    /// 收一块。返回 [`Flow::Stop`] 后调用方应停止产出（之后再送来的块只计入略去量）。
    pub(crate) fn push<S: IrSink>(
        &mut self,
        sink: &mut S,
        mut block: WireBlock,
    ) -> Result<Flow, ConnError> {
        if self.stopped {
            self.omit(block.text.len());
            return Ok(Flow::Stop);
        }
        if self.next_index() >= self.limits.max_blocks {
            self.stop();
            self.omit(block.text.len());
            return Ok(Flow::Stop);
        }
        // 隐藏内容（PRS-004）：带 `hidden` 的块计入 `done.warnings.hidden_content`（发出的块才算，略去的不算）。
        if block.hidden.is_some() {
            self.warnings.hidden_content = self.warnings.hidden_content.saturating_add(1);
        }
        if strip_nul(&mut block.text) {
            self.warnings.nul_removed = self.warnings.nul_removed.saturating_add(1);
        }
        let max_text = usize::try_from(self.limits.max_block_text).unwrap_or(usize::MAX);
        let mut cut = truncate_to(&mut block.text, max_text);
        // 单块的 JSON 要放得进一帧：放不进就继续对半截短文本
        let mut json = serde_json::to_vec(&block).map_err(|_| ConnError::Broken)?;
        while json.len() + BLOCKS_OVERHEAD > self.frame_cap && !block.text.is_empty() {
            let half = block.text.len() / 2;
            cut += truncate_to(&mut block.text, half);
            json = serde_json::to_vec(&block).map_err(|_| ConnError::Broken)?;
        }
        if cut > 0 {
            self.stats.truncated_texts = self.stats.truncated_texts.saturating_add(1);
            self.warnings.truncated = self.warnings.truncated.saturating_add(1);
            self.stats.omitted_bytes = self
                .stats
                .omitted_bytes
                .saturating_add(u64::try_from(cut).unwrap_or(u64::MAX));
        }
        if json.len() + BLOCKS_OVERHEAD > self.frame_cap {
            // 连空文本的块都放不进一帧（max_frame 极小）：这一块略去，到此为止
            self.stop();
            self.omit(block.text.len());
            return Ok(Flow::Stop);
        }
        if self.batch_count > 0
            && self.batch.len() + 1 + json.len() + BLOCKS_OVERHEAD > self.frame_cap
        {
            self.flush(sink)?;
        }
        let pending = self.batch.len() + usize::from(self.batch_count > 0) + json.len();
        let projected = sink
            .sent()
            .saturating_add(u64::try_from(pending + BLOCKS_OVERHEAD).unwrap_or(u64::MAX));
        if projected > self.stop_at {
            self.stop();
            self.omit(block.text.len());
            return Ok(Flow::Stop);
        }
        if self.batch_count > 0 {
            self.batch.push(b',');
        }
        self.batch.extend_from_slice(&json);
        self.batch_count += 1;
        Ok(Flow::Continue)
    }

    /// 把攒着的块作为一个 `ir-blocks` 帧发出。
    pub(crate) fn flush<S: IrSink>(&mut self, sink: &mut S) -> Result<(), ConnError> {
        if self.batch_count == 0 {
            return Ok(());
        }
        let mut payload = Vec::with_capacity(self.batch.len() + BLOCKS_OVERHEAD);
        payload.extend_from_slice(br#"{"first":"#);
        payload.extend_from_slice(self.emitted.to_string().as_bytes());
        payload.extend_from_slice(br#","blocks":["#);
        payload.extend_from_slice(&self.batch);
        payload.extend_from_slice(b"]}");
        sink.send_ir(FrameKind::IrBlocks, &payload)?;
        self.emitted += self.batch_count;
        self.stats.blocks = self.emitted;
        self.batch.clear();
        self.batch_count = 0;
        Ok(())
    }

    /// 发出子文件引用与外部引用（一个或几个 `ir-refs` 帧）。先冲出攒着的块：`ir-refs` 之后不能再发块。
    ///
    /// 子文件引用必须与已发的 `child` 帧一一对应，调用方已按 `max_child_refs` 控制了 `child` 的个数，这里全发；
    /// 外部引用超过 `max_external_refs` 的部分略去并标 `truncated`。可以调用多次（解析器在末尾发自己找到的外部引用，
    /// 入口随后发子文件引用）：`done.stats.external_refs` 与上限都是各次累计的。
    pub(crate) fn refs<S: IrSink>(
        &mut self,
        sink: &mut S,
        mut children: Vec<ChildRef>,
        mut external: Vec<WireExternalRef>,
    ) -> Result<(), ConnError> {
        self.flush(sink)?;
        let max_string = usize::try_from(self.limits.max_string).unwrap_or(usize::MAX);
        for child in &mut children {
            self.clean_string(&mut child.name, max_string);
        }
        let max_external = usize::try_from(self.limits.max_external_refs).unwrap_or(usize::MAX);
        // 上限按各次调用累计：此前已经发出几个，这次最多再发剩下的。
        let remaining = max_external
            .saturating_sub(usize::try_from(self.stats.external_refs).unwrap_or(usize::MAX));
        if external.len() > remaining {
            external.truncate(remaining);
            self.stop();
        }
        for reference in &mut external {
            self.clean_string(&mut reference.target, max_string);
        }
        // 累加，不覆盖：解析器自己发过的外部引用（上一次调用）仍然计入 done.stats。
        self.stats.external_refs = self
            .stats
            .external_refs
            .saturating_add(u32::try_from(external.len()).unwrap_or(u32::MAX));
        self.warnings.external_refs = self.stats.external_refs;
        if children.is_empty() && external.is_empty() {
            return Ok(());
        }
        // 按帧上限分批：每批至少一项
        let mut children = children.into_iter().peekable();
        let mut external = external.into_iter().peekable();
        while children.peek().is_some() || external.peek().is_some() {
            let mut batch = IrRefs {
                children: Vec::new(),
                external_refs: Vec::new(),
            };
            let mut size: usize = 32;
            while let Some(child) = children.peek() {
                let len = serde_json::to_vec(child).map_or(usize::MAX, |json| json.len() + 1);
                if !batch.children.is_empty() && size.saturating_add(len) > self.frame_cap {
                    break;
                }
                size = size.saturating_add(len);
                batch.children.extend(children.next());
            }
            while let Some(reference) = external.peek() {
                let len = serde_json::to_vec(reference).map_or(usize::MAX, |json| json.len() + 1);
                let empty = batch.children.is_empty() && batch.external_refs.is_empty();
                if !empty && size.saturating_add(len) > self.frame_cap {
                    break;
                }
                size = size.saturating_add(len);
                batch.external_refs.extend(external.next());
            }
            let payload = serde_json::to_vec(&batch).map_err(|_| ConnError::Broken)?;
            sink.send_ir(FrameKind::IrRefs, &payload)?;
        }
        Ok(())
    }

    fn clean_string(&mut self, value: &mut String, max: usize) {
        if strip_nul(value) {
            self.warnings.nul_removed = self.warnings.nul_removed.saturating_add(1);
        }
        if truncate_to(value, max) > 0 {
            self.stats.truncated_texts = self.stats.truncated_texts.saturating_add(1);
            self.warnings.truncated = self.warnings.truncated.saturating_add(1);
        }
    }

    /// 冲出最后一批，给出 `done` 的计数与质量标记。
    pub(crate) fn finish<S: IrSink>(mut self, sink: &mut S) -> Result<Summary, ConnError> {
        self.flush(sink)?;
        Ok(self.summary())
    }

    /// 当前的计数与质量标记（不发帧）。
    pub(crate) fn summary(&self) -> Summary {
        let stats = self.stats;
        let omitted = stats.omitted_blocks > 0
            || stats.omitted_children > 0
            || stats.omitted_bytes > 0
            || stats.truncated_texts > 0;
        let quality = if self.stopped || omitted {
            vec![QualityFlag::Truncated]
        } else {
            Vec::new()
        };
        Summary {
            stats,
            warnings: self.warnings,
            quality,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use clairmap_contracts::ir::{
        BlockKind, ChildRelation, ExternalRefKind, HiddenReason, Locator, TextOrigin,
    };
    use clairmap_contracts::worker::{IrBlocks, MAX_FRAME_BYTES, MAX_READ_BYTES};

    use super::*;

    /// 内存里的 IR 去处：记下每一帧。
    #[derive(Default)]
    pub(crate) struct MemorySink {
        pub(crate) frames: Vec<(FrameKind, Vec<u8>)>,
        pub(crate) sent: u64,
        pub(crate) max_frame: usize,
    }

    impl IrSink for MemorySink {
        fn send_ir(&mut self, kind: FrameKind, payload: &[u8]) -> Result<(), ConnError> {
            assert!(
                !payload.is_empty() && payload.len() <= self.max_frame,
                "帧长 {}",
                payload.len()
            );
            self.sent += payload.len() as u64;
            self.frames.push((kind, payload.to_vec()));
            Ok(())
        }

        fn sent(&self) -> u64 {
            self.sent
        }
    }

    pub(crate) fn limits() -> TaskLimits {
        TaskLimits {
            max_blocks: 5_000_000,
            max_block_text: 1 << 20,
            max_depth: 64,
            max_string: 4096,
            max_child_refs: 100,
            max_external_refs: 100_000,
            max_output: 256 << 20,
            output_stop: (256 << 20) / 10 * 9,
            max_frame: MAX_FRAME_BYTES,
            max_read: MAX_READ_BYTES,
            read_quota: 64 << 20,
            max_children: 100,
            max_child_bytes: 1 << 30,
        }
    }

    fn block(text: &str) -> WireBlock {
        WireBlock {
            kind: BlockKind::Paragraph,
            text: text.into(),
            locator: Locator::default(),
            parent: None,
            hidden: None,
            origin: TextOrigin::Native,
            confidence: None,
        }
    }

    fn sink(limits: &TaskLimits) -> MemorySink {
        MemorySink {
            max_frame: limits.max_frame as usize,
            ..MemorySink::default()
        }
    }

    /// 把全部 ir-blocks 帧按契约严格解析，检查 first 连续，返回全部块。
    pub(crate) fn decode_blocks(frames: &[(FrameKind, Vec<u8>)]) -> Vec<WireBlock> {
        let mut blocks = Vec::new();
        for (kind, payload) in frames {
            if *kind != FrameKind::IrBlocks {
                continue;
            }
            let batch: IrBlocks = serde_json::from_slice(payload).expect("按契约解析 ir-blocks");
            assert_eq!(
                batch.first as usize,
                blocks.len(),
                "first 必须等于已收到的块数"
            );
            assert!(!batch.blocks.is_empty());
            blocks.extend(batch.blocks);
        }
        blocks
    }

    #[test]
    fn sbx_006_blocks_are_batched_into_valid_frames_with_consecutive_first() {
        let mut limits = limits();
        limits.max_frame = 300;
        let mut out = sink(&limits);
        let mut emitter = IrEmitter::new(&limits);
        for i in 0..50 {
            assert_eq!(
                emitter
                    .push(&mut out, block(&format!("块 {i}")))
                    .expect("push"),
                Flow::Continue
            );
        }
        let summary = emitter.finish(&mut out).expect("finish");
        assert!(out.frames.len() > 1);
        let blocks = decode_blocks(&out.frames);
        assert_eq!(blocks.len(), 50);
        assert_eq!(blocks[49].text, "块 49");
        assert_eq!(summary.stats.blocks, 50);
        assert!(summary.quality.is_empty());
        assert_eq!(summary.stats.omitted_blocks, 0);
    }

    #[test]
    fn sbx_005_block_count_limit_truncates_and_reports_omitted_blocks() {
        let mut limits = limits();
        limits.max_blocks = 3;
        let mut out = sink(&limits);
        let mut emitter = IrEmitter::new(&limits);
        let mut flows = Vec::new();
        for i in 0..5 {
            flows.push(
                emitter
                    .push(&mut out, block(&format!("{i}")))
                    .expect("push"),
            );
        }
        assert_eq!(flows[..3], [Flow::Continue; 3]);
        assert_eq!(flows[3..], [Flow::Stop; 2]);
        let summary = emitter.finish(&mut out).expect("finish");
        assert_eq!(decode_blocks(&out.frames).len(), 3);
        assert_eq!(summary.stats.blocks, 3);
        assert_eq!(summary.stats.omitted_blocks, 2);
        assert_eq!(summary.quality, vec![QualityFlag::Truncated]);
        assert!(summary.warnings.truncated >= 1);
    }

    #[test]
    fn sbx_005_output_stops_at_the_stop_line_and_never_crosses_it() {
        let mut limits = limits();
        limits.max_output = 64 * 1024;
        limits.output_stop = limits.max_output / 10 * 9;
        let mut out = sink(&limits);
        out.sent = 500; // hello、read 等已经发过的控制帧
        let mut emitter = IrEmitter::new(&limits);
        let text = "x".repeat(1000);
        let mut pushed = 0;
        while emitter.push(&mut out, block(&text)).expect("push") == Flow::Continue {
            pushed += 1;
            assert!(pushed < 1000, "必须在停止线停下");
        }
        let summary = emitter.finish(&mut out).expect("finish");
        assert!(
            out.sent <= limits.output_stop,
            "{} > {}",
            out.sent,
            limits.output_stop
        );
        // 余量足够：再放一块就会越过停止线
        assert!(out.sent + 1000 > limits.output_stop - 2000);
        assert_eq!(summary.stats.blocks as usize, pushed);
        assert_eq!(summary.stats.omitted_blocks, 1);
        assert_eq!(summary.stats.omitted_bytes, 1000);
        assert_eq!(summary.quality, vec![QualityFlag::Truncated]);
        // 停止线不得高于 max_output 减去收尾余量
        limits.output_stop = limits.max_output;
        let emitter = IrEmitter::new(&limits);
        assert_eq!(emitter.stop_at, limits.max_output - CLOSING_RESERVE);
    }

    #[test]
    fn sbx_006_nul_is_removed_and_overlong_text_truncated_on_char_boundaries() {
        let mut limits = limits();
        limits.max_block_text = 7;
        let mut out = sink(&limits);
        let mut emitter = IrEmitter::new(&limits);
        emitter.push(&mut out, block("a\0b")).expect("push");
        emitter.push(&mut out, block("甲乙丙")).expect("push");
        let summary = emitter.finish(&mut out).expect("finish");
        let blocks = decode_blocks(&out.frames);
        assert_eq!(blocks[0].text, "ab");
        assert_eq!(blocks[1].text, "甲乙");
        assert_eq!(summary.warnings.nul_removed, 1);
        assert_eq!(summary.stats.truncated_texts, 1);
        assert_eq!(summary.stats.omitted_bytes, 3);
        assert_eq!(summary.quality, vec![QualityFlag::Truncated]);
        for payload in out.frames.iter().map(|(_, payload)| payload) {
            assert!(!payload.contains(&0));
        }
    }

    #[test]
    fn sbx_005_a_block_whose_json_exceeds_the_frame_is_shortened_to_fit() {
        let mut limits = limits();
        limits.max_frame = 200;
        let mut out = sink(&limits);
        let mut emitter = IrEmitter::new(&limits);
        // 控制字符在 JSON 里膨胀为 6 字节
        let text = "\u{1}".repeat(150);
        emitter.push(&mut out, block(&text)).expect("push");
        let summary = emitter.finish(&mut out).expect("finish");
        let blocks = decode_blocks(&out.frames);
        assert_eq!(blocks.len(), 1);
        assert!(blocks[0].text.len() < 150);
        assert_eq!(summary.stats.truncated_texts, 1);
    }

    #[test]
    fn sbx_006_refs_follow_blocks_and_respect_external_limits() {
        let mut limits = limits();
        limits.max_external_refs = 2;
        limits.max_string = 5;
        let mut out = sink(&limits);
        let mut emitter = IrEmitter::new(&limits);
        emitter.push(&mut out, block("正文")).expect("push");
        let children = vec![ChildRef {
            name: "long-name.txt".into(),
            sha256: "0".repeat(64),
            size: 3,
            relation: ChildRelation::ArchiveMember,
            name_raw: None,
            name_encoding: None,
            modified: None,
        }];
        let external = (0..3)
            .map(|i| WireExternalRef {
                kind: ExternalRefKind::Hyperlink,
                target: format!("u{i}"),
                block: Some(0),
            })
            .collect();
        emitter.note_children(1, 0, 0);
        emitter.refs(&mut out, children, external).expect("refs");
        let summary = emitter.finish(&mut out).expect("finish");
        let kinds: Vec<FrameKind> = out.frames.iter().map(|(kind, _)| *kind).collect();
        assert_eq!(kinds, [FrameKind::IrBlocks, FrameKind::IrRefs]);
        let refs: IrRefs = serde_json::from_slice(&out.frames[1].1).expect("ir-refs");
        assert_eq!(refs.children.len(), 1);
        assert_eq!(refs.children[0].name, "long-");
        assert_eq!(refs.external_refs.len(), 2);
        assert_eq!(summary.stats.external_refs, 2);
        assert_eq!(summary.stats.children, 1);
        assert_eq!(summary.quality, vec![QualityFlag::Truncated]);
    }

    // REQ: PRS-005（解析器先发外部引用、入口再发子文件引用：两次 ir-refs 的外部引用累计，上限也按累计算）
    #[test]
    fn prs_005_refs_called_twice_accumulates_external_refs_under_one_limit() {
        let mut limits = limits();
        limits.max_external_refs = 3;
        let mut out = sink(&limits);
        let mut emitter = IrEmitter::new(&limits);
        let reference = |target: &str| WireExternalRef {
            kind: ExternalRefKind::Hyperlink,
            target: target.into(),
            block: None,
        };
        // 解析器（如 clairmap.mail）在末尾发 2 个外部引用……
        emitter
            .refs(
                &mut out,
                Vec::new(),
                vec![reference("http://a.invalid"), reference("http://b.invalid")],
            )
            .expect("refs");
        let midway = emitter.summary();
        assert_eq!(midway.stats.external_refs, 2);
        // ……入口随后发子文件引用，再带 3 个外部引用：只剩 1 个名额，多的略去并标 truncated。
        emitter
            .refs(
                &mut out,
                Vec::new(),
                vec![
                    reference("http://c.invalid"),
                    reference("http://d.invalid"),
                    reference("http://e.invalid"),
                ],
            )
            .expect("refs");
        let summary = emitter.finish(&mut out).expect("finish");
        assert_eq!(summary.stats.external_refs, 3, "累计而不是覆盖");
        assert_eq!(summary.warnings.external_refs, 3);
        assert_eq!(summary.quality, vec![QualityFlag::Truncated]);
        let frames: Vec<IrRefs> = out
            .frames
            .iter()
            .map(|(_, payload)| serde_json::from_slice(payload).expect("ir-refs"))
            .collect();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].external_refs.len(), 2);
        assert_eq!(frames[1].external_refs.len(), 1);
        assert_eq!(frames[1].external_refs[0].target, "http://c.invalid");
    }

    // REQ: PRS-004（带 hidden 的块计入 done.warnings.hidden_content；略去的块不算）
    #[test]
    fn prs_004_hidden_blocks_are_counted_in_warnings_hidden_content() {
        let mut limits = limits();
        limits.max_blocks = 3;
        let mut out = sink(&limits);
        let mut emitter = IrEmitter::new(&limits);
        let mut hidden = block("隐藏的注释");
        hidden.hidden = Some(HiddenReason::Text);
        let mut shown = block("可见的段落");
        shown.hidden = None;
        emitter.push(&mut out, shown).expect("push");
        emitter.push(&mut out, hidden.clone()).expect("push");
        emitter.push(&mut out, hidden).expect("push");
        // 第 4 块（也带 hidden）超过块数上限被略去：不计入隐藏内容。
        let mut omitted = block("再多一块隐藏的");
        omitted.hidden = Some(HiddenReason::Other);
        assert_eq!(emitter.push(&mut out, omitted).expect("push"), Flow::Stop);
        let summary = emitter.finish(&mut out).expect("finish");
        assert_eq!(summary.stats.blocks, 3);
        assert_eq!(summary.warnings.hidden_content, 2);
    }

    #[test]
    fn sbx_006_no_blocks_means_no_frames_and_clean_stats() {
        let limits = limits();
        let mut out = sink(&limits);
        let summary = IrEmitter::new(&limits).finish(&mut out).expect("finish");
        assert!(out.frames.is_empty());
        assert_eq!(summary.stats, DoneStats::default());
        assert!(summary.quality.is_empty());
    }
}
