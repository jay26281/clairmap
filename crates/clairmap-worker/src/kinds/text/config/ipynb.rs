//! Jupyter Notebook（`.ipynb`）按单元格分块（ADR-0036 D66 第 10 点：附录 B 的 P1 顺带项）。
//!
//! 放在 `clairmap.config` 的 JSON 路径上：顶层是带 `cells` 数组与 `nbformat` 的 JSON 对象时按 notebook 处理，
//! 其余 JSON 照常走 `config/json.rs`。
//!
//! - 每个单元格一个块：代码单元格是 `code`，`language` 取 `metadata.language_info.name`（没有时
//!   `metadata.kernelspec.language`，再没有就留空）；Markdown 与 raw 单元格是 `paragraph`；
//! - 代码单元格的输出：`outputs` 里每个含 `text`（`stream`）或 `data["text/plain"]`（`execute_result` /
//!   `display_data`）的项各一个 `paragraph`；
//! - `source` / `text` 写成字符串数组时按行直接连接（notebook 的每一行自带换行）；
//! - 定位只有块序：notebook 的块是按阅读顺序排列的，`key_value` 不适用。
//!
//! 安全：`serde_json` 只解析、不求值；解析失败的输入交给正常的 JSON 解析器（它失败时退回行组分块）；
//! 块数与文本由发射器按任务限额截断。

use clairmap_contracts::ir::{BlockKind, Locator};
use clairmap_contracts::worker::{DoneStats, Task};
use serde_json::Value;

use super::TextOutcome;
use crate::frame::{ConnError, IrSink};
use crate::kinds::text::blocks::{BlockEmitter, BlockSpec};

/// 按 notebook 解析的输入上限（字节）：超过就按普通 JSON 走（每个叶子仍是 `key_value`，内容不丢），
/// 不把整份文档建成 `serde_json::Value` 树，免得嵌套结构把 worker 的内存顶到上限。
pub(crate) const NOTEBOOK_MAX_BYTES: usize = 16 << 20;

/// 是否是 notebook：顶层对象带 `cells` 数组与 `nbformat`。不是（或 JSON 不合法、超过
/// [`NOTEBOOK_MAX_BYTES`]）时为 `None`，调用方按普通 JSON 处理。
pub(crate) fn as_notebook(text: &str) -> Option<Value> {
    if text.len() > NOTEBOOK_MAX_BYTES || !text.trim_start().starts_with('{') {
        return None;
    }
    let value: Value = serde_json::from_str(text).ok()?;
    let object = value.as_object()?;
    if !object.get("cells").is_some_and(Value::is_array) || object.get("nbformat").is_none() {
        return None;
    }
    Some(value)
}

/// 解析一个 notebook：每个单元格一块，代码输出各一块。见模块文档。
pub(crate) fn parse<Sink: IrSink>(
    notebook: &Value,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    _task: &Task,
) -> Result<TextOutcome, ConnError> {
    let language = notebook
        .pointer("/metadata/language_info/name")
        .and_then(Value::as_str)
        .or_else(|| {
            notebook
                .pointer("/metadata/kernelspec/language")
                .and_then(Value::as_str)
        })
        .map(str::to_owned);
    let cells = notebook
        .get("cells")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    for cell in cells {
        if emitter.stopped() {
            break;
        }
        let cell_type = cell.get("cell_type").and_then(Value::as_str).unwrap_or("");
        let source = cell.get("source").and_then(text_of).unwrap_or_default();
        if !source.trim().is_empty() {
            let kind = if cell_type == "code" {
                BlockKind::Code {
                    language: language.clone(),
                }
            } else {
                BlockKind::Paragraph
            };
            let spec = BlockSpec::new(kind, source, Locator::default());
            emitter.emit(sink, spec)?;
        }
        if cell_type != "code" {
            continue;
        }
        let outputs = cell
            .get("outputs")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        for output in outputs {
            if emitter.stopped() {
                break;
            }
            let text = output.get("text").and_then(text_of).or_else(|| {
                output
                    .get("data")
                    .and_then(|data| data.get("text/plain"))
                    .and_then(text_of)
            });
            if let Some(text) = text
                && !text.trim().is_empty()
            {
                let spec = BlockSpec::new(BlockKind::Paragraph, text, Locator::default());
                emitter.emit(sink, spec)?;
            }
        }
    }
    Ok(TextOutcome {
        stats: DoneStats::default(),
        quality: emitter.quality(),
    })
}

/// notebook 里的字符串或字符串数组（数组的每一项是源文件里的一行，自带换行）。
fn text_of(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Array(items) => {
            let mut text = String::new();
            for item in items {
                if let Some(line) = item.as_str() {
                    text.push_str(line);
                }
            }
            Some(text)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::ir::BlockKind;
    use clairmap_contracts::worker::Task;
    use serde_json::json;

    use super::*;
    use crate::emit::IrEmitter;
    use crate::emit::tests::{decode_blocks, limits};

    fn run(
        notebook: &Value,
    ) -> (
        Vec<clairmap_contracts::worker::WireBlock>,
        Vec<clairmap_contracts::ir::QualityFlag>,
    ) {
        let task = Task {
            ocr: None,
            task_id: "01900000-0000-7000-8000-000000000000".into(),
            task_kind: clairmap_contracts::worker::TaskKind::Parse,
            input_len: 0,
            input_sha256: "0".repeat(64),
            format_hint: Some("ipynb".into()),
            read_block: 65_536,
            limits: limits(),
            passwords: None,
            yara: None,
        };
        let mut sink = crate::emit::tests::MemorySink {
            max_frame: task.limits.max_frame as usize,
            ..crate::emit::tests::MemorySink::default()
        };
        let outcome = {
            let mut emitter = IrEmitter::new(&task.limits);
            let mut blocks = BlockEmitter::new(&mut emitter);
            let outcome = parse(notebook, &mut blocks, &mut sink, &task).expect("解析");
            emitter.finish(&mut sink).expect("finish");
            outcome
        };
        (decode_blocks(&sink.frames), outcome.quality)
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_ipynb_cells_become_code_and_paragraph_blocks_with_outputs() {
        let notebook = json!({
            "nbformat": 4,
            "nbformat_minor": 5,
            "metadata": {"language_info": {"name": "python"}},
            "cells": [
                {"cell_type": "markdown", "source": ["# 标题\n", "说明文字"], "metadata": {}},
                {"cell_type": "code", "source": "token = 'secret'\nprint(token)\n", "metadata": {},
                 "outputs": [
                    {"output_type": "stream", "name": "stdout", "text": ["secret\n"]},
                    {"output_type": "execute_result", "data": {"text/plain": ["'secret'"]}},
                    {"output_type": "display_data", "data": {"image/png": "..."}}
                 ]},
                {"cell_type": "raw", "source": "原样", "metadata": {}}
            ]
        });
        let (blocks, quality) = run(&notebook);
        assert!(quality.is_empty(), "{quality:?}");
        assert_eq!(blocks.len(), 5, "单元格 3 块 + 输出 2 块");
        assert!(matches!(blocks[0].kind, BlockKind::Paragraph));
        assert_eq!(blocks[0].text, "# 标题\n说明文字");
        match &blocks[1].kind {
            BlockKind::Code { language } => assert_eq!(language.as_deref(), Some("python")),
            _ => panic!("应是代码块"),
        }
        assert_eq!(blocks[1].text, "token = 'secret'\nprint(token)\n");
        assert_eq!(blocks[2].text, "secret\n");
        assert_eq!(blocks[3].text, "'secret'");
        assert_eq!(blocks[4].text, "原样");
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_ipynb_language_falls_back_to_kernelspec_and_absent() {
        let notebook = json!({
            "nbformat": 4,
            "metadata": {"kernelspec": {"language": "julia"}},
            "cells": [{"cell_type": "code", "source": "1 + 1", "outputs": []}]
        });
        let (blocks, _) = run(&notebook);
        match &blocks[0].kind {
            BlockKind::Code { language } => assert_eq!(language.as_deref(), Some("julia")),
            _ => panic!("应是代码块"),
        }
        let notebook =
            json!({"nbformat": 4, "cells": [{"cell_type": "code", "source": "x", "outputs": []}]});
        let (blocks, _) = run(&notebook);
        match &blocks[0].kind {
            BlockKind::Code { language } => assert!(language.is_none()),
            _ => panic!("应是代码块"),
        }
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_ipynb_detection_requires_cells_and_nbformat() {
        assert!(as_notebook("{\"nbformat\": 4, \"cells\": []}").is_some());
        assert!(as_notebook("{\"cells\": []}").is_none());
        assert!(as_notebook("{\"nbformat\": 4}").is_none());
        assert!(as_notebook("{\"nbformat\": 4, \"cells\": {}}").is_none());
        assert!(as_notebook("not json").is_none());
        assert!(as_notebook("[1, 2]").is_none());
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_ipynb_blocks_stop_at_the_block_limit() {
        let cells: Vec<Value> = (0..100)
            .map(|i| json!({"cell_type": "markdown", "source": format!("第 {i} 段")}))
            .collect();
        let notebook = json!({"nbformat": 4, "cells": cells});
        let task = Task {
            ocr: None,
            task_id: "01900000-0000-7000-8000-000000000000".into(),
            task_kind: clairmap_contracts::worker::TaskKind::Parse,
            input_len: 0,
            input_sha256: "0".repeat(64),
            format_hint: Some("ipynb".into()),
            read_block: 65_536,
            limits: limits(),
            passwords: None,
            yara: None,
        };
        let mut task = task;
        task.limits.max_blocks = 7;
        let mut sink = crate::emit::tests::MemorySink {
            max_frame: task.limits.max_frame as usize,
            ..crate::emit::tests::MemorySink::default()
        };
        let outcome = {
            let mut emitter = IrEmitter::new(&task.limits);
            let mut blocks = BlockEmitter::new(&mut emitter);
            let outcome = parse(&notebook, &mut blocks, &mut sink, &task).expect("解析");
            emitter.finish(&mut sink).expect("finish");
            outcome
        };
        assert_eq!(decode_blocks(&sink.frames).len(), 7);
        assert!(
            outcome
                .quality
                .contains(&clairmap_contracts::ir::QualityFlag::Truncated)
        );
    }
}
