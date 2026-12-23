//! 第四遍初验固定种子的逐行对照。

use clairmap_contracts::ir::BlockKind;
use clairmap_contracts::worker::WireBlock;
use serde::Deserialize;

use super::{
    ConfigFormat, collect,
    common::{Collected, LineIndex},
};
use crate::kinds::text::tests::{run_fake, task_for};

#[derive(Deserialize)]
struct Sample<'a> {
    name: &'a str,
    text: String,
    lost_at_base: bool,
    lost_at_both: bool,
}

fn line_present(raw: &str, line: u32, blocks: &[WireBlock]) -> bool {
    blocks.iter().any(|block| {
        block
            .locator
            .line_start
            .is_some_and(|start| line >= start && line <= block.locator.line_end.unwrap_or(start))
            && !matches!(block.kind, BlockKind::Metadata { .. })
            && (block.text.lines().any(|text| text == raw)
                || matches!(&block.kind, BlockKind::KeyValue { key } if key == raw))
    })
}

fn ini_projection(text: &str, blocks: &[WireBlock]) -> bool {
    let mut section = "";
    for (index, line) in text.lines().enumerate() {
        let source_line = index as u32 + 1;
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let paragraph = |text: &str| {
            text.is_empty()
                || blocks.iter().any(|block| {
                    matches!(block.kind, BlockKind::Paragraph)
                        && block.text == text
                        && block.locator.line_start == Some(source_line)
                })
        };
        if let Some(comment) = line.strip_prefix([';', '#']) {
            if !paragraph(comment.trim()) {
                return false;
            }
            continue;
        }
        if let Some((name, tail)) = line.strip_prefix('[').and_then(|rest| rest.split_once(']')) {
            section = name;
            let prefix = format!("{section}.");
            if !paragraph(tail.trim()) || !blocks.iter().any(|block| {
                matches!(&block.kind, BlockKind::KeyValue { key } if key.starts_with(&prefix))
            }) {
                return false;
            }
            continue;
        }
        let Some(at) = line
            .find(['=', ':'])
            .or_else(|| line.find(char::is_whitespace))
        else {
            return false;
        };
        let key = format!("{section}.{}", line[..at].trim());
        let value = line[at + 1..].trim();
        if !blocks.iter().any(|block| {
            matches!(&block.kind, BlockKind::KeyValue { key: candidate } if *candidate == key)
                && block.text == value
                && block.locator.line_start == Some(source_line)
        }) {
            return false;
        }
    }
    true
}

fn raw_missing<'a>(text: &'a str, blocks: &[WireBlock]) -> Vec<&'a str> {
    text.lines()
        .enumerate()
        .filter_map(|(index, line)| {
            (!line.trim().is_empty() && !line_present(line, index as u32 + 1, blocks))
                .then_some(line)
        })
        .collect()
}

#[test]
fn prs_007_config_line_probe_accounts_for_every_nonempty_line() {
    let fixture = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../testdata/config-line-probe/inputs.jsonl"
    ));
    let mut tested = [0; 3];
    let mut raw_differences = [0; 3];
    let mut losses = [0; 3];
    let mut both = 0;
    let mut both_raw = 0;
    let mut both_lost = 0;
    let mut base = 0;
    let mut base_lost = 0;
    let mut failures = Vec::new();
    let mut supplemented = [0; 3];
    let mut coverage_fallbacks = [0; 3];
    let mut syntax_fallbacks = [0; 3];
    for input in fixture.lines() {
        let sample: Sample<'_> = serde_json::from_str(input).expect("探针记录");
        let group = match sample.name.split_once('-').expect("样本类型").0 {
            "log" => 0,
            "mixed" => 1,
            "ini" => 2,
            _ => unreachable!("未知样本类型"),
        };
        tested[group] += 1;
        let extension = sample.name.rsplit_once('.').map(|(_, extension)| extension);
        let input = sample.text.as_bytes();
        let (head, done, blocks) = run_fake(input, &task_for(input, extension), 0);
        let head = head.expect("ir-head");
        let format = head.format.detected;
        if group < 2 && head.parser.id == "clairmap.config" {
            assert!(
                blocks.iter().all(|block| matches!(
                    block.kind,
                    BlockKind::Paragraph | BlockKind::Metadata { .. }
                )),
                "{} 的配置误判应整份退回",
                sample.name
            );
        }
        let note = blocks.iter().find(
            |b| matches!(&b.kind, BlockKind::Metadata { name } if name == "config.line_coverage"),
        );
        match note {
            Some(note) if note.text.contains("保留结构化块并补存原文") => {
                supplemented[group] += 1;
            }
            Some(note) => {
                assert!(note.text.contains("按纯文本处理"), "{}", sample.name);
                coverage_fallbacks[group] += 1;
            }
            None if head.parser.id == "clairmap.config"
                && done
                    .quality
                    .contains(&clairmap_contracts::ir::QualityFlag::PartialFailure) =>
            {
                syntax_fallbacks[group] += 1;
            }
            None => {}
        }
        let missing = raw_missing(&sample.text, &blocks);
        let raw_differs = !missing.is_empty();
        let projected = group == 2 && format == "ini" && ini_projection(&sample.text, &blocks);
        let lost = raw_differs && !projected;
        raw_differences[group] += usize::from(raw_differs);
        losses[group] += usize::from(lost);
        if sample.lost_at_both {
            both += 1;
            both_raw += usize::from(raw_differs);
            both_lost += usize::from(lost);
        }
        if sample.lost_at_base {
            base += 1;
            base_lost += usize::from(lost);
        }
        if lost {
            failures.push((sample.name, format, missing.len()));
        }
    }
    assert_eq!(tested, [112, 112, 112]);
    assert_eq!(both, 106);
    assert_eq!(base, 111);
    eprintln!("日志、混杂、真 INI 的整行字面差异：{raw_differences:?}，丢行：{losses:?}");
    eprintln!("历史两头都丢的 {both} 份，整行字面差异 {both_raw}，仍丢 {both_lost}");
    eprintln!("历史基线丢的 {base} 份，仍丢 {base_lost}");
    eprintln!(
        "补文 {supplemented:?}，核对退回 {coverage_fallbacks:?}，语法退回 {syntax_fallbacks:?}"
    );
    assert_eq!(&supplemented[..2], [0, 0]);
    assert_eq!(losses, [0, 0, 0], "{failures:?}");
    assert_eq!(both_lost, 0);
    assert_eq!(base_lost, 0);
}

#[test]
fn prs_007_ini_bare_lines_do_not_dilute_a_log_into_structure() {
    // 三条散行留成段落，但不算结构证据：未交代的 1 行对 3 行仍过线，退回纯文本。
    // 若把散行计进分母就成了 1 对 6，这份日志会被当成配置。
    let log = "[WARN];retry\nid=23\nstate=ready\nDISCONNECT\nRESTART\nRECONNECT\n";
    let input = log.as_bytes();
    let (_, done, blocks) = run_fake(input, &task_for(input, Some("ini")), 0);
    assert!(
        done.quality
            .contains(&clairmap_contracts::ir::QualityFlag::PartialFailure),
        "应退回纯文本"
    );
    assert!(
        blocks
            .iter()
            .all(|block| !matches!(block.kind, BlockKind::KeyValue { .. })),
        "日志不派生键"
    );
    assert!(raw_missing(log, &blocks).is_empty(), "正文应保留全文");
}

/// 走完整的解码路径：BOM 不进文本，行尾是 CRLF，散行是中文，最后一行没有换行。
#[test]
fn prs_001_ini_bare_line_location_with_bom_crlf_and_no_final_newline() {
    let text = "[客户]\r\nhost = 10.0.0.1\r\n  待确认的说明 \r\nport = 22\r\n末行散文";
    let input = [b"\xEF\xBB\xBF".as_slice(), text.as_bytes()].concat();
    let (head, done, blocks) = run_fake(&input, &task_for(&input, Some("ini")), 0);
    assert_eq!(head.unwrap().format.detected, "ini");
    assert_eq!(
        (done.stats.omitted_blocks, done.stats.omitted_bytes),
        (0, 0)
    );
    let bare: Vec<_> = blocks
        .iter()
        .filter(|block| matches!(block.kind, BlockKind::Paragraph))
        .map(|block| {
            let span = block.locator.source_span.unwrap();
            assert_eq!(
                &text[span.start as usize..span.end as usize],
                block.text,
                "偏移按去掉 BOM 之后的文本算"
            );
            (
                block.text.as_str(),
                block.locator.line_start,
                block.locator.line_end,
            )
        })
        .collect();
    assert_eq!(
        bare,
        [
            ("待确认的说明", Some(3), Some(3)),
            ("末行散文", Some(5), Some(5))
        ]
    );
}

#[test]
#[ignore = "手工量测评测配置的逐行核对耗时"]
fn prs_007_measure_config_coverage_on_corpus() {
    use std::{hint::black_box, path::Path, time::Instant};

    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/corpus");
    let samples = [
        (
            "finance-bank/开发/手机银行接口调试.postman_collection.json",
            ConfigFormat::Json,
        ),
        (
            "government/开发/电子证照开放接口_openapi.yaml",
            ConfigFormat::Yaml,
        ),
        (
            "finance-bank/开发/企业网银开放接口.openapi.yaml",
            ConfigFormat::Yaml,
        ),
        (
            "finance-bank/远程工具/Navicat/connections_prod.ncx",
            ConfigFormat::Xml,
        ),
        (
            "finance-bank/远程工具/MobaXterm/MobaXterm.ini",
            ConfigFormat::Ini,
        ),
    ];
    for (file, format) in samples {
        let raw = std::fs::read(corpus.join(file)).expect("读取语料");
        let encoding = crate::kinds::text::encoding::detect(&raw)
            .expect("语料编码")
            .encoding;
        let text = super::common::decode(&raw, encoding).text;
        let mut out = Collected::default();
        out.max_blocks = 500_000;
        out.max_bytes = 16 * 1024 * 1024;
        assert!(
            collect(&text, &LineIndex::new(&text), format, &mut out),
            "{file}"
        );
        let mut times = Vec::with_capacity(301);
        for _ in 0..301 {
            let start = Instant::now();
            black_box(out.coverage.missing(black_box(&text), format));
            times.push(start.elapsed());
        }
        times.sort_unstable();
        eprintln!(
            "{file}：{} 字节，{} 行，逐行核对中位数 {:?}",
            raw.len(),
            text.lines().count(),
            times[times.len() / 2],
        );
    }
}
