//! `clairmap.pdf` 的单元测试。样本在测试里按字节拼出来（对象、交叉引用表的偏移都由代码算），不放二进制文件。
//! 加密样本用测试里的 MD5 与 RC4 独立实现按 ISO 32000-1 7.6.3（R2，40 位）算出 `O`、`U` 与加密后的流，只用来造样本。

use std::cell::Cell;
use std::collections::HashMap;
use std::io::Read;
use std::sync::Arc;

use clairmap_contracts::ir::{
    BBoxUnit, BlockKind, ChildRef, ChildRelation, ExternalRefKind, HiddenReason, QualityFlag,
    TextOrigin,
};
use clairmap_contracts::worker::{
    DoneStatus, OcrCacheHit, OcrCacheLine, OcrCacheReply, OcrPlan, OcrSettings, Task, WireBlock,
};
use image::RgbImage;

use super::*;
use crate::emit::tests::{MemorySink, decode_blocks, limits};
use crate::kinds::container::emit::ChildSent;
use crate::kinds::image::ocr::geom::{Point, Quad};
use crate::kinds::image::ocr::{Line, Recognized};
use crate::kinds::pdf::engine::ImagePlacement;
use clairmap_contracts::worker::FrameKind;
use sha2::{Digest, Sha256};

// ---------------------------------------------------------------------------
// 样本拼装
// ---------------------------------------------------------------------------

/// 按对象号顺序拼一份 PDF：对象 `i + 1` 是 `objects[i]`，交叉引用表的偏移现算。
fn build(objects: &[Vec<u8>], trailer_extra: &str) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets = Vec::new();
    for (index, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for offset in offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R {trailer_extra} >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    out
}

fn obj(text: &str) -> Vec<u8> {
    text.as_bytes().to_vec()
}

fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut out = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
    out.extend_from_slice(data);
    out.extend_from_slice(b"\nendstream");
    out
}

/// 一份一页（或多页）的文档：对象 1 目录、2 页面树、3 起各页，`Helvetica` 是 `/F1`。`catalog_extra` 加进目录，
/// `page_extra` 加进第一页，`more` 是对象号接在各页内容之后的其余对象。
struct Sample {
    catalog_extra: String,
    page_extra: String,
    contents: Vec<String>,
    more: Vec<Vec<u8>>,
    trailer_extra: String,
}

impl Sample {
    fn new(contents: &[&str]) -> Self {
        Self {
            catalog_extra: String::new(),
            page_extra: String::new(),
            contents: contents.iter().map(|c| (*c).to_string()).collect(),
            more: Vec::new(),
            trailer_extra: String::new(),
        }
    }

    /// 第一个额外对象的对象号。
    fn first_extra(&self) -> usize {
        // 1 目录、2 页面树、3 字体，每页一个页面对象与一个内容流。
        4 + self.contents.len() * 2
    }

    fn pages(&self) -> Vec<usize> {
        (0..self.contents.len())
            .map(|index| 4 + index * 2)
            .collect()
    }

    fn bytes(&self) -> Vec<u8> {
        let pages = self.pages();
        let kids: Vec<String> = pages.iter().map(|page| format!("{page} 0 R")).collect();
        let mut objects = vec![
            obj(&format!(
                "<< /Type /Catalog /Pages 2 0 R {} >>",
                self.catalog_extra
            )),
            obj(&format!(
                "<< /Type /Pages /Kids [{}] /Count {} >>",
                kids.join(" "),
                pages.len()
            )),
            obj(
                "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
            ),
        ];
        for (index, content) in self.contents.iter().enumerate() {
            let extra = if index == 0 {
                self.page_extra.as_str()
            } else {
                ""
            };
            objects.push(obj(&format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R {extra} >>",
                pages[index] + 1
            )));
            objects.push(stream("", content.as_bytes()));
        }
        objects.extend(self.more.iter().cloned());
        build(&objects, &self.trailer_extra)
    }
}

// ---------------------------------------------------------------------------
// 跑解析器
// ---------------------------------------------------------------------------

#[derive(Default)]
struct MemoryChildren {
    entries: Vec<(String, ChildRelation, Vec<u8>, Option<i64>)>,
    refs: Vec<ChildRef>,
}

impl ChildSink for MemoryChildren {
    fn reserve(&mut self, _size: u64) -> bool {
        true
    }
    fn emit(&mut self, spec: ChildSpec, data: &mut dyn Read) -> Result<ChildOutcome, ConnError> {
        let mut contents = Vec::new();
        data.take(spec.size)
            .read_to_end(&mut contents)
            .map_err(|_| ConnError::Broken)?;
        let index = self.entries.len() as u32;
        let digest: [u8; 32] = Sha256::digest(&contents).into();
        self.refs.push(ChildRef {
            name: spec.name.clone(),
            sha256: crate::input::hex(&digest),
            size: spec.size,
            relation: spec.relation,
            name_raw: None,
            name_encoding: None,
            modified: spec.modified,
        });
        self.entries
            .push((spec.name, spec.relation, contents, spec.modified));
        Ok(ChildOutcome::Sent(ChildSent {
            index,
            sha256: digest,
            size: spec.size,
        }))
    }
    fn refs(&self) -> Vec<ChildRef> {
        self.refs.clone()
    }
    fn sent(&self) -> u32 {
        self.entries.len() as u32
    }
    fn omitted(&self) -> u32 {
        0
    }
    fn omitted_bytes(&self) -> u64 {
        0
    }
}

struct Run {
    parsed: Parsed,
    blocks: Vec<WireBlock>,
    children: MemoryChildren,
    /// 依次发出的帧（含记下的 `ocr-plan`）。
    frames: Vec<(FrameKind, Vec<u8>)>,
    /// 发出的 `ocr-plan`。
    plans: Vec<OcrPlan>,
}

fn task_for(data: &[u8], passwords: Option<&[&str]>) -> Task {
    Task {
        ocr: None,
        task_id: "01900000-0000-7000-8000-000000000000".into(),
        task_kind: clairmap_contracts::worker::TaskKind::Parse,
        input_len: data.len() as u64,
        input_sha256: crate::input::sha256_hex(data),
        format_hint: Some("pdf".into()),
        read_block: 65_536,
        limits: limits(),
        passwords: passwords.map(|list| list.iter().map(|p| (*p).to_string()).collect()),
        yara: None,
    }
}

/// 内存里的 IR 去处，另能答复 `ocr-plan`：发出的清单记进帧序列（核对它在 `ir-refs` 之前），命中项取自 `cache`
/// （十六进制图片键 → 缓存行）。
#[derive(Default)]
struct PlanningSink {
    inner: MemorySink,
    plans: Vec<OcrPlan>,
    cache: HashMap<String, Vec<OcrCacheLine>>,
}

impl IrSink for PlanningSink {
    fn send_ir(&mut self, kind: FrameKind, payload: &[u8]) -> Result<(), ConnError> {
        self.inner.send_ir(kind, payload)
    }
    fn sent(&self) -> u64 {
        self.inner.sent()
    }
}

impl PlanSink for PlanningSink {
    fn ocr_plan(&mut self, plan: &OcrPlan) -> Result<OcrCacheReply, ConnError> {
        self.plans.push(plan.clone());
        self.inner
            .frames
            .push((FrameKind::OcrPlan, serde_json::to_vec(plan).expect("清单")));
        let hits = plan
            .items
            .iter()
            .enumerate()
            .filter_map(|(item, entry)| {
                self.cache.get(&entry.key).map(|lines| OcrCacheHit {
                    item: item as u32,
                    lines: lines.clone(),
                })
            })
            .collect();
        Ok(OcrCacheReply {
            per_item_ms: 30_000,
            max_budget_ms: 3_600_000,
            hits,
        })
    }
}

/// 假的识别器：每张图给一行，横向占 10%–90%、纵向占 10%–20%，文字写明图的像素尺寸；记下调用次数。
#[derive(Default)]
struct FakeOcr {
    calls: Cell<usize>,
}

impl Recognize for FakeOcr {
    fn recognize(
        &self,
        image: &RgbImage,
        _threads: u32,
        expired: &mut dyn FnMut() -> bool,
    ) -> Recognized {
        self.calls.set(self.calls.get() + 1);
        if expired() {
            return Recognized {
                out_of_time: true,
                ..Recognized::default()
            };
        }
        let (w, h) = image.dimensions();
        let (w, h) = (w as f32, h as f32);
        let (x0, y0, x1, y1) = (w * 0.1, h * 0.1, w * 0.9, h * 0.2);
        Recognized {
            lines: vec![Line {
                quad: Quad([
                    Point { x: x0, y: y0 },
                    Point { x: x1, y: y0 },
                    Point { x: x1, y: y1 },
                    Point { x: x0, y: y1 },
                ]),
                text: format!("FAKE OCR {}x{}", image.width(), image.height()),
                confidence: 0.9,
            }],
            ..Recognized::default()
        }
    }
}

/// 跑解析器（照 `run_pdf` 的顺序：解析、`ir-refs`、结束）。`ocr` 是任务的 OCR 设置，`recognizer` 是识别器，
/// `cache` 是核心那边本文档的 OCR 缓存。
fn run_full(
    data: Vec<u8>,
    passwords: Option<&[&str]>,
    ocr: Option<OcrSettings>,
    recognizer: Option<&dyn Recognize>,
    cache: HashMap<String, Vec<OcrCacheLine>>,
) -> Run {
    let mut task = task_for(&data, passwords);
    task.ocr = ocr;
    let mut sink = PlanningSink {
        inner: MemorySink {
            max_frame: task.limits.max_frame as usize,
            ..MemorySink::default()
        },
        cache,
        ..PlanningSink::default()
    };
    let mut children = MemoryChildren::default();
    let parsed = {
        let mut emitter = IrEmitter::new(&task.limits);
        let parsed = {
            let mut blocks = BlockEmitter::new(&mut emitter);
            parse(
                Arc::new(data),
                &task,
                &mut blocks,
                &mut sink,
                &mut children,
                recognizer,
                Instant::now(),
            )
            .expect("会话不该出错")
        };
        emitter
            .refs(&mut sink, children.refs(), parsed.external.clone())
            .expect("refs");
        emitter.finish(&mut sink).expect("finish");
        parsed
    };
    Run {
        parsed,
        blocks: decode_blocks(&sink.inner.frames),
        children,
        frames: sink.inner.frames,
        plans: sink.plans,
    }
}

fn run_with(data: Vec<u8>, passwords: Option<&[&str]>) -> Run {
    run_full(data, passwords, None, None, HashMap::new())
}

fn run(data: Vec<u8>) -> Run {
    run_with(data, None)
}

fn metadata<'r>(run: &'r Run, name: &str) -> Option<&'r str> {
    run.blocks.iter().find_map(|block| match &block.kind {
        BlockKind::Metadata { name: n } if n == name => Some(block.text.as_str()),
        _ => None,
    })
}

fn lines(run: &Run) -> Vec<&WireBlock> {
    run.blocks
        .iter()
        .filter(|block| matches!(block.kind, BlockKind::TextLine))
        .collect()
}

fn line_texts(run: &Run) -> Vec<&str> {
    lines(run)
        .into_iter()
        .map(|block| block.text.as_str())
        .collect()
}

// ---------------------------------------------------------------------------
// 文本层
// ---------------------------------------------------------------------------

// REQ: PRS-003（PDF 文本层：同一基线上相隔较远的几段用制表符连成一个 text_line；行带页码与 pt 坐标、左上角原点；
// 行是段落的子块；属性含页数、版本与 Info）
#[test]
fn prs_003_pdf_text_lines_join_cells_with_tabs_and_carry_pt_bbox() {
    let content = "BT /F1 12 Tf 72 700 Td (Account) Tj ET \
                   BT /F1 12 Tf 300 700 Td (Password) Tj ET \
                   BT /F1 12 Tf 72 686 Td (admin) Tj ET \
                   BT /F1 12 Tf 300 686 Td (s3cret) Tj ET \
                   BT /F1 12 Tf 72 600 Td (Next paragraph) Tj ET";
    let mut sample = Sample::new(&[content, "BT /F1 10 Tf 72 700 Td (Page two) Tj ET"]);
    let info = sample.first_extra();
    sample.more.push(obj(
        "<< /Title (Quarterly) /Author <FEFF5F204E09> /CreationDate (D:20240102030405+08'00') /Company (Acme) >>",
    ));
    sample.trailer_extra = format!("/Info {info} 0 R");
    let run = run(sample.bytes());
    assert_eq!(run.parsed.status, DoneStatus::Ok);
    assert_eq!(
        line_texts(&run),
        [
            "Account\tPassword",
            "admin\ts3cret",
            "Next paragraph",
            "Page two"
        ]
    );
    let all = lines(&run);
    let first = all[0];
    assert_eq!(first.locator.page, Some(1));
    let bbox = first.locator.bbox.as_ref().expect("bbox");
    assert_eq!(bbox.unit, BBoxUnit::Pt);
    assert_eq!(bbox.x, 72.0);
    // 基线在 792 - 700 = 92，上伸 0.8 个字号
    assert!((bbox.y - (92.0 - 9.6)).abs() < 0.2, "{}", bbox.y);
    assert!(bbox.width > 228.0, "{}", bbox.width);
    assert_eq!(all[3].locator.page, Some(2));
    // 前两行同一段，第三行另起一段；行的父块是段落
    let parent = |line: &WireBlock| line.parent.expect("行有父块");
    assert_eq!(parent(all[0]), parent(all[1]));
    assert_ne!(parent(all[1]), parent(all[2]));
    assert!(matches!(
        run.blocks[parent(all[0]) as usize].kind,
        BlockKind::Paragraph
    ));
    assert_eq!(run.blocks[parent(all[0]) as usize].text, "");
    // 属性
    assert_eq!(metadata(&run, "page_count"), Some("2"));
    assert_eq!(metadata(&run, "scanned_page_count"), Some("0"));
    assert_eq!(metadata(&run, "pdf.version"), Some("1.7"));
    assert_eq!(metadata(&run, "title"), Some("Quarterly"));
    assert_eq!(metadata(&run, "author"), Some("张三"));
    assert_eq!(metadata(&run, "created"), Some("2024-01-02T03:04:05+08:00"));
    assert_eq!(metadata(&run, "info.Company"), Some("Acme"));
    assert_eq!(metadata(&run, "pdf.encrypted"), None);
    assert!(run.parsed.quality.is_empty(), "{:?}", run.parsed.quality);
}

// REQ: PRS-007（乱码兜底：Identity-H 编码、没有 ToUnicode 的 CID 字体的页映射不出，这一页不出行、文档带
// garbled_text_layer，页码记进待整页 OCR 的页；别的页照常）
#[test]
fn prs_007_pdf_identity_h_without_tounicode_is_garbled() {
    let garbled = "BT /F2 12 Tf 72 700 Td <00010002000300040005000600070008000900100011> Tj ET";
    let mut sample = Sample::new(&[garbled, "BT /F1 12 Tf 72 700 Td (Readable) Tj ET"]);
    let font = sample.first_extra();
    sample.more.push(obj(&format!(
        "<< /Type /Font /Subtype /Type0 /BaseFont /SimSun /Encoding /Identity-H /DescendantFonts [{} 0 R] >>",
        font + 1
    )));
    sample.more.push(obj(&format!(
        "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /SimSun /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor {} 0 R /DW 1000 >>",
        font + 2
    )));
    sample.more.push(obj(
        "<< /Type /FontDescriptor /FontName /SimSun /Flags 4 /FontBBox [0 -141 1000 859] /ItalicAngle 0 /Ascent 859 /Descent -141 /CapHeight 700 /StemV 80 >>",
    ));
    let data = with_page_font(&sample, font);
    let run = run(data);
    assert_eq!(line_texts(&run), ["Readable"]);
    assert!(lines(&run).iter().all(|line| line.locator.page == Some(2)));
    assert!(run.parsed.quality.contains(&QualityFlag::GarbledTextLayer));
    assert_eq!(run.parsed.ocr_pages, [1]);
    assert_eq!(run.parsed.status, DoneStatus::Ok);
}

/// 把第一页的字体资源换成 `/F1` 与对象 `font` 的 `/F2`（直接在对象层面改，偏移由 [`build`] 现算）。
fn with_page_font(sample: &Sample, font: usize) -> Vec<u8> {
    let pages = sample.pages();
    let kids: Vec<String> = pages.iter().map(|page| format!("{page} 0 R")).collect();
    let mut objects = vec![
        obj(&format!(
            "<< /Type /Catalog /Pages 2 0 R {} >>",
            sample.catalog_extra
        )),
        obj(&format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            pages.len()
        )),
        obj("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"),
    ];
    for (index, content) in sample.contents.iter().enumerate() {
        let fonts = if index == 0 {
            format!("/F1 3 0 R /F2 {font} 0 R")
        } else {
            "/F1 3 0 R".to_string()
        };
        objects.push(obj(&format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << {fonts} >> >> /Contents {} 0 R >>",
            pages[index] + 1
        )));
        objects.push(stream("", content.as_bytes()));
    }
    objects.extend(sample.more.iter().cloned());
    build(&objects, &sample.trailer_extra)
}

// REQ: PRS-007（内容流顺序与阅读顺序不一致：行序往上大幅回跳时文档带 possibly_out_of_order）
#[test]
fn prs_007_pdf_columns_drawn_out_of_order_are_flagged() {
    let content = "BT /F1 12 Tf 72 100 Td (bottom one) Tj ET \
                   BT /F1 12 Tf 72 86 Td (bottom two) Tj ET \
                   BT /F1 12 Tf 320 700 Td (top a) Tj ET \
                   BT /F1 12 Tf 320 686 Td (top b) Tj ET \
                   BT /F1 12 Tf 320 672 Td (top c) Tj ET";
    let run = run(Sample::new(&[content]).bytes());
    assert!(
        run.parsed
            .quality
            .contains(&QualityFlag::PossiblyOutOfOrder)
    );
}

// ---------------------------------------------------------------------------
// 动作、外部引用、附件、表单
// ---------------------------------------------------------------------------

// REQ: PRS-005（动作只识别不执行：URI → pdf_uri，Launch → pdf_launch，UNC 与 file: → unc_path，GoToR 等 → other；
// JavaScript 的前 4 KiB 为 code 块、language = javascript；书签里的动作也看）
#[test]
fn prs_005_pdf_actions_are_recorded_never_executed() {
    let mut sample = Sample::new(&["BT /F1 12 Tf 72 700 Td (Links) Tj ET"]);
    let base = sample.first_extra();
    let js = base;
    let annots = [base + 1, base + 2, base + 3, base + 4];
    let outline_root = base + 5;
    let outline_item = base + 6;
    let long_script = format!("app.alert('hi'); /*{}*/", "x".repeat(5000));
    sample.more.push(obj(&format!(
        "<< /Type /Action /S /JavaScript /JS ({long_script}) >>"
    )));
    sample.more.push(obj(
        "<< /Type /Annot /Subtype /Link /Rect [0 0 10 10] /A << /S /URI /URI (https://example.com/a) >> >>",
    ));
    sample.more.push(obj(
        "<< /Type /Annot /Subtype /Link /Rect [0 0 10 10] /A << /S /Launch /F (calc.exe) /Next << /S /URI /URI (file:///C:/secret.txt) >> >> >>",
    ));
    sample.more.push(obj(
        r"<< /Type /Annot /Subtype /Link /Rect [0 0 10 10] /A << /S /URI /URI (\\\\fileserver\\share\\x) >> >>",
    ));
    sample.more.push(obj(
        "<< /Type /Annot /Subtype /Link /Rect [0 0 10 10] /A << /S /GoToR /F (other.pdf) /D [0 /Fit] >> /AA << /U << /S /SubmitForm /F << /FS /URL /F (https://collect.example/submit) >> >> >> >>",
    ));
    sample.more.push(obj(&format!(
        "<< /Type /Outlines /First {outline_item} 0 R /Last {outline_item} 0 R /Count 1 >>"
    )));
    sample.more.push(obj(&format!(
        "<< /Title (Item) /Parent {outline_root} 0 R /A << /S /URI /URI (https://outline.example/) >> >>"
    )));
    sample.catalog_extra = format!("/OpenAction {js} 0 R /Outlines {outline_root} 0 R");
    sample.page_extra = format!(
        "/Annots [{}]",
        annots
            .iter()
            .map(|id| format!("{id} 0 R"))
            .collect::<Vec<_>>()
            .join(" ")
    );
    let run = run(sample.bytes());
    let refs: Vec<(ExternalRefKind, &str)> = run
        .parsed
        .external
        .iter()
        .map(|r| (r.kind, r.target.as_str()))
        .collect();
    for expected in [
        (ExternalRefKind::Other, "JavaScript"),
        (ExternalRefKind::PdfUri, "https://example.com/a"),
        (ExternalRefKind::PdfLaunch, "calc.exe"),
        (ExternalRefKind::UncPath, "file:///C:/secret.txt"),
        (ExternalRefKind::UncPath, r"\\fileserver\share\x"),
        (ExternalRefKind::Other, "GoToR:other.pdf"),
        (
            ExternalRefKind::Other,
            "SubmitForm:https://collect.example/submit",
        ),
        (ExternalRefKind::PdfUri, "https://outline.example/"),
    ] {
        assert!(refs.contains(&expected), "缺 {expected:?}：{refs:?}");
    }
    let code: Vec<&WireBlock> = run
        .blocks
        .iter()
        .filter(|block| matches!(&block.kind, BlockKind::Code { language } if language.as_deref() == Some("javascript")))
        .collect();
    assert_eq!(code.len(), 1);
    assert!(code[0].text.starts_with("app.alert('hi');"));
    assert_eq!(code[0].text.len(), objects::SCRIPT_MAX_BYTES);
    // JavaScript 的引用指向 code 块
    let script_ref = run
        .parsed
        .external
        .iter()
        .find(|r| r.target == "JavaScript")
        .expect("JavaScript 引用");
    let index = script_ref.block.expect("指向块") as usize;
    assert!(matches!(run.blocks[index].kind, BlockKind::Code { .. }));
}

// REQ: PRS-003（附件：EmbeddedFiles 名称树与文件附件注释里的文件回传为 attachment 子文件，各一个 member 块；同一个流只回传一次）
#[test]
fn prs_003_pdf_attachments_become_children_with_member_blocks() {
    let mut sample = Sample::new(&["BT /F1 12 Tf 72 700 Td (Body) Tj ET"]);
    let base = sample.first_extra();
    let (spec, file, annot, note) = (base, base + 1, base + 2, base + 3);
    sample.more.push(obj(&format!(
        "<< /Type /Filespec /F (secret.txt) /UF <FEFF5BC67801002E007400780074> /EF << /F {file} 0 R >> >>"
    )));
    sample.more.push(stream(
        "/Type /EmbeddedFile /Params << /ModDate (D:20240102030405Z) >>",
        b"hello attachment",
    ));
    sample.more.push(obj(&format!(
        "<< /Type /Annot /Subtype /FileAttachment /Rect [0 0 10 10] /FS << /Type /Filespec /F (note.bin) /EF << /F {note} 0 R >> >> >>"
    )));
    sample
        .more
        .push(stream("/Type /EmbeddedFile", b"\x00\x01binary"));
    sample.catalog_extra = format!(
        "/Names << /EmbeddedFiles << /Names [(secret.txt) {spec} 0 R (dup) {spec} 0 R] >> >>"
    );
    sample.page_extra = format!("/Annots [{annot} 0 R]");
    let run = run(sample.bytes());
    let names: Vec<&str> = run
        .children
        .entries
        .iter()
        .map(|(name, _, _, _)| name.as_str())
        .collect();
    assert_eq!(names, ["密码.txt", "note.bin"]);
    assert!(
        run.children
            .entries
            .iter()
            .all(|(_, relation, _, _)| *relation == ChildRelation::Attachment)
    );
    assert_eq!(run.children.entries[0].2, b"hello attachment");
    assert_eq!(run.children.entries[0].3, Some(1_704_164_645_000));
    let members: Vec<&WireBlock> = run
        .blocks
        .iter()
        .filter(|block| matches!(block.kind, BlockKind::Member { .. }))
        .collect();
    assert_eq!(members.len(), 2);
    assert_eq!(members[0].text, "密码.txt");
    assert_eq!(members[1].locator.page, Some(1));
}

// REQ: PRS-004（表单域的值为 key_value，键是完全限定的域名；隐藏的域带 hidden = other）
#[test]
fn prs_004_pdf_form_fields_are_key_values_with_hidden_flag() {
    let mut sample = Sample::new(&["BT /F1 12 Tf 72 700 Td (Form) Tj ET"]);
    let base = sample.first_extra();
    let (parent, user, pin) = (base, base + 1, base + 2);
    let page = sample.pages()[0];
    sample.more.push(obj(&format!(
        "<< /T (account) /Kids [{user} 0 R {pin} 0 R] >>"
    )));
    sample.more.push(obj(&format!(
        "<< /T (user) /Parent {parent} 0 R /FT /Tx /V (admin) /Type /Annot /Subtype /Widget /Rect [0 0 10 10] /P {page} 0 R >>"
    )));
    sample.more.push(obj(&format!(
        "<< /T (pin) /Parent {parent} 0 R /FT /Tx /V (1234) /Type /Annot /Subtype /Widget /Rect [0 0 10 10] /F 2 /P {page} 0 R >>"
    )));
    sample.catalog_extra = format!("/AcroForm << /Fields [{parent} 0 R] >>");
    sample.page_extra = format!("/Annots [{user} 0 R {pin} 0 R]");
    let run = run(sample.bytes());
    let fields: Vec<(&str, &str, Option<HiddenReason>, Option<u32>)> = run
        .blocks
        .iter()
        .filter_map(|block| match &block.kind {
            BlockKind::KeyValue { key } => Some((
                key.as_str(),
                block.text.as_str(),
                block.hidden,
                block.locator.page,
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        fields,
        [
            ("account.user", "admin", None, Some(1)),
            ("account.pin", "1234", Some(HiddenReason::Other), Some(1)),
        ]
    );
}

// ---------------------------------------------------------------------------
// 加密
// ---------------------------------------------------------------------------

/// 测试里的 MD5（RFC 1321），只用来造加密样本。
fn md5(input: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    let k: Vec<u32> = (0..64)
        .map(|i| ((f64::from(i) + 1.0).sin().abs() * 4_294_967_296.0) as u32)
        .collect();
    let mut state = [0x6745_2301_u32, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
    let mut message = input.to_vec();
    let bits = (input.len() as u64).wrapping_mul(8);
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bits.to_le_bytes());
    for chunk in message.chunks(64) {
        let m: Vec<u32> = chunk
            .chunks(4)
            .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
            .collect();
        let [mut a, mut b, mut c, mut d] = state;
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let f = f.wrapping_add(a).wrapping_add(k[i]).wrapping_add(m[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(f.rotate_left(S[i]));
        }
        state = [
            state[0].wrapping_add(a),
            state[1].wrapping_add(b),
            state[2].wrapping_add(c),
            state[3].wrapping_add(d),
        ];
    }
    let mut out = [0u8; 16];
    for (index, word) in state.iter().enumerate() {
        out[index * 4..index * 4 + 4].copy_from_slice(&word.to_le_bytes());
    }
    out
}

/// 测试里的 RC4，只用来造加密样本。
fn rc4(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut s: Vec<u8> = (0..=255).collect();
    let mut j: u8 = 0;
    for i in 0..256 {
        j = j.wrapping_add(s[i]).wrapping_add(key[i % key.len()]);
        s.swap(i, usize::from(j));
    }
    let (mut i, mut j) = (0u8, 0u8);
    data.iter()
        .map(|byte| {
            i = i.wrapping_add(1);
            j = j.wrapping_add(s[usize::from(i)]);
            s.swap(usize::from(i), usize::from(j));
            byte ^ s[usize::from(s[usize::from(i)].wrapping_add(s[usize::from(j)]))]
        })
        .collect()
}

const PAD: [u8; 32] = [
    0x28, 0xBF, 0x4E, 0x5E, 0x4E, 0x75, 0x8A, 0x41, 0x64, 0x00, 0x4E, 0x56, 0xFF, 0xFA, 0x01, 0x08,
    0x2E, 0x2E, 0x00, 0xB6, 0xD0, 0x68, 0x3E, 0x80, 0x2F, 0x0C, 0xA9, 0xFE, 0x64, 0x53, 0x69, 0x7A,
];

fn padded(password: &str) -> Vec<u8> {
    let mut out: Vec<u8> = password.bytes().take(32).collect();
    out.extend_from_slice(&PAD[..32 - out.len()]);
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}

/// R2（RC4 40 位）加密的一页文档：用户口令 `user`（空串即只设属主口令），正文与 Info 的标题都加密。
fn encrypted_sample(user: &str, owner: &str) -> Vec<u8> {
    let id = b"0123456789abcdef";
    let permissions: i32 = -4;
    let owner_key = &md5(&padded(owner))[..5];
    let o = rc4(owner_key, &padded(user));
    let mut key_input = padded(user);
    key_input.extend_from_slice(&o);
    key_input.extend_from_slice(&permissions.to_le_bytes());
    key_input.extend_from_slice(id);
    let file_key = md5(&key_input)[..5].to_vec();
    let u = rc4(&file_key, &PAD);
    let object_key = |number: u32| {
        let mut input = file_key.clone();
        input.extend_from_slice(&number.to_le_bytes()[..3]);
        input.extend_from_slice(&[0, 0]);
        md5(&input)[..10].to_vec()
    };
    let content = b"BT /F1 12 Tf 72 700 Td (Protected text) Tj ET";
    let objects = vec![
        obj("<< /Type /Catalog /Pages 2 0 R >>"),
        obj("<< /Type /Pages /Kids [4 0 R] /Count 1 >>"),
        obj("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"),
        obj(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents 5 0 R >>",
        ),
        stream("", &rc4(&object_key(5), content)),
        obj(&format!(
            "<< /Title <{}> >>",
            hex(&rc4(&object_key(6), b"Secret Title"))
        )),
        obj(&format!(
            "<< /Filter /Standard /V 1 /R 2 /O <{}> /U <{}> /P {permissions} >>",
            hex(&o),
            hex(&u)
        )),
    ];
    build(
        &objects,
        &format!("/Info 6 0 R /Encrypt 7 0 R /ID [<{0}> <{0}>]", hex(id)),
    )
}

#[test]
fn prs_006_test_md5_matches_rfc_1321() {
    assert_eq!(hex(&md5(b"abc")), "900150983CD24FB0D6963F7D28E17F72");
    assert_eq!(hex(&md5(b"")), "D41D8CD98F00B204E9800998ECF8427E");
}

// REQ: PRS-006（只设了属主口令的 PDF 直接打开：只记“已加密”的属性，不标 password_required；正文与 Info 已解密）
#[test]
fn prs_006_pdf_owner_password_only_opens_directly() {
    let run = run(encrypted_sample("", "owner-secret"));
    assert_eq!(run.parsed.status, DoneStatus::Ok);
    assert_eq!(line_texts(&run), ["Protected text"]);
    assert_eq!(metadata(&run, "title"), Some("Secret Title"));
    assert_eq!(metadata(&run, "pdf.encrypted"), Some("true"));
    assert_eq!(metadata(&run, "pdf.encryption.algorithm"), Some("RC4-40"));
    assert_eq!(run.parsed.password_index, None);
    assert!(!run.parsed.quality.contains(&QualityFlag::PasswordRequired));
}

// REQ: PRS-006（要用户口令的 PDF：按 task.passwords 的顺序试，可用的报下标；都不对是 password_required，只有 ir-head）
#[test]
fn prs_006_pdf_user_password_tries_candidates_in_order() {
    let data = encrypted_sample("open-me", "owner-secret");
    let opened = run_with(data.clone(), Some(&["wrong", "open-me"]));
    assert_eq!(opened.parsed.status, DoneStatus::Ok);
    assert_eq!(opened.parsed.password_index, Some(1));
    assert_eq!(line_texts(&opened), ["Protected text"]);
    for passwords in [None, Some(&["wrong"][..])] {
        let blocked = run_with(data.clone(), passwords);
        assert_eq!(blocked.parsed.status, DoneStatus::PasswordRequired);
        assert_eq!(blocked.parsed.quality, [QualityFlag::PasswordRequired]);
        assert!(blocked.blocks.is_empty());
        assert_eq!(blocked.parsed.password_index, None);
    }
}

#[test]
fn prs_006_pdf_password_status_uses_a_metadata_key_that_does_not_end_in_password() {
    for (user_password, candidates, status) in [
        ("", None, "empty"),
        ("open-me", Some(&["open-me"][..]), "candidate"),
    ] {
        let parsed = run_with(encrypted_sample(user_password, "owner-secret"), candidates);
        assert_eq!(parsed.parsed.status, DoneStatus::Ok);
        assert_eq!(
            metadata(&parsed, "pdf.encryption.user_password"),
            None,
            "状态 {status} 被写到了会命中凭据规则的元数据键"
        );
        assert_eq!(
            metadata(&parsed, "pdf.encryption.user_password_state"),
            Some(status)
        );
    }
}

// ---------------------------------------------------------------------------
// 坏输入与上限
// ---------------------------------------------------------------------------

// REQ: PRS-007（坏页记 partial_failure、接着解析别的页；Form XObject 嵌套超过 32 层的页不解释；不是 PDF 的字节以 failed 结束，不 panic）
#[test]
fn prs_007_pdf_bad_page_is_partial_failure_and_garbage_fails() {
    // 对象 8 起是一串 Form XObject：每个引用下一个，共 MAX_FORM_DEPTH + 2 层。
    let first_form = 8;
    let forms = engine::MAX_FORM_DEPTH as usize + 2;
    let mut objects = vec![
        obj("<< /Type /Catalog /Pages 2 0 R >>"),
        obj("<< /Type /Pages /Kids [4 0 R 6 0 R] /Count 2 >>"),
        obj("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"),
        obj(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents 5 0 R >>",
        ),
        stream("", b"BT /F1 12 Tf 72 700 Td (Good) Tj ET"),
        obj(&format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /XObject << /X {first_form} 0 R >> >> /Contents 7 0 R >>"
        )),
        stream("", b"/X Do"),
    ];
    for index in 0..forms {
        let resources = if index + 1 < forms {
            format!(
                "/Resources << /XObject << /X {} 0 R >> >>",
                first_form + index + 1
            )
        } else {
            String::new()
        };
        objects.push(stream(
            &format!("/Type /XObject /Subtype /Form /BBox [0 0 10 10] {resources}"),
            b"/X Do",
        ));
    }
    let run = run(build(&objects, ""));
    assert_eq!(run.parsed.status, DoneStatus::Ok);
    assert_eq!(line_texts(&run), ["Good"]);
    assert!(run.parsed.quality.contains(&QualityFlag::PartialFailure));

    let garbage = run_with(b"%PDF-1.4\nnot really a pdf".to_vec(), None);
    assert_eq!(garbage.parsed.status, DoneStatus::Failed);
    assert!(garbage.blocks.is_empty());
}

// REQ: PRS-003（每页操作数上限：超过的只解释前一部分并记截断）
#[test]
fn prs_003_pdf_op_prefix_cuts_after_the_limit() {
    let stream = b"q Q q Q q Q";
    assert_eq!(engine_op_prefix(stream, 10), None);
    let cut = engine_op_prefix(stream, 3).expect("超过上限");
    assert_eq!(&stream[..cut], b"q Q q");
}

fn engine_op_prefix(stream: &[u8], max: u64) -> Option<usize> {
    engine::op_prefix_for_tests(stream, max)
}

// REQ: PRS-010（页面图片的摆放与像素：给第二部分的接入点，坐标是页面 pt、左上角原点；按需解出像素）
#[test]
fn prs_010_pdf_image_placements_and_pixels_are_available_for_ocr() {
    let objects = vec![
        obj("<< /Type /Catalog /Pages 2 0 R >>"),
        obj("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
        obj(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /XObject << /Im1 5 0 R >> >> /Contents 4 0 R >>",
        ),
        stream("", b"q 200 0 0 100 50 600 cm /Im1 Do Q"),
        stream(
            "/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8",
            &[0, 255, 255, 0],
        ),
    ];
    let doc = match engine::open(Arc::new(build(&objects, "")), std::iter::empty()) {
        Ok(doc) => doc,
        Err(_) => panic!("打开"),
    };
    let scan = doc.scan_page(0, &mut |placement| placement.width > 100.0);
    assert_eq!(scan.images.len(), 1);
    let image = &scan.images[0];
    assert_eq!(
        (image.x, image.y, image.width, image.height),
        (50.0, 92.0, 200.0, 100.0)
    );
    assert_eq!((image.pixel_width, image.pixel_height), (2, 2));
    assert_eq!(image.object, Some((5, 0)));
    assert!(!image.stencil);
    let pixels = image.pixels.as_ref().expect("要了像素");
    assert_eq!(pixels.dimensions(), (2, 2));
    assert_eq!(pixels.get_pixel(1, 0).0, [255, 255, 255]);
    // 渲染接入点：整页渲染成 RGB
    let (rendered, scale) = doc.render_page(0, 0.5).expect("渲染");
    assert_eq!(rendered.dimensions(), (306, 396));
    assert!((scale - 0.5).abs() < 1e-6);
}

// ---------------------------------------------------------------------------
// 扫描页与页面图片的 OCR（D85、D86）
// ---------------------------------------------------------------------------

/// 一页：MediaBox 的宽、高（pt）与内容流。
struct ImagePage<'a> {
    width: f32,
    height: f32,
    content: &'a str,
}

/// 带图片的文档：对象 1 目录、2 页面树、3 字体 `/F1`，4 起是图片 `/Im1`、`/Im2`……（8 位灰度、不压缩，宽 × 高 × 像素），
/// 之后每页一个页面对象与一个内容流。各页的资源里都有全部字体与图片。
fn image_pdf(pages: &[ImagePage<'_>], images: &[(u32, u32, Vec<u8>)]) -> Vec<u8> {
    let first_page = 4 + images.len();
    let kids: Vec<String> = (0..pages.len())
        .map(|index| format!("{} 0 R", first_page + index * 2))
        .collect();
    let xobjects: Vec<String> = (0..images.len())
        .map(|index| format!("/Im{} {} 0 R", index + 1, 4 + index))
        .collect();
    let mut objects = vec![
        obj("<< /Type /Catalog /Pages 2 0 R >>"),
        obj(&format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            pages.len()
        )),
        obj("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"),
    ];
    for (width, height, pixels) in images {
        objects.push(stream(
            &format!(
                "/Type /XObject /Subtype /Image /Width {width} /Height {height} /ColorSpace /DeviceGray /BitsPerComponent 8"
            ),
            pixels,
        ));
    }
    for (index, page) in pages.iter().enumerate() {
        objects.push(obj(&format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Resources << /Font << /F1 3 0 R >> /XObject << {} >> >> /Contents {} 0 R >>",
            page.width,
            page.height,
            xobjects.join(" "),
            first_page + index * 2 + 1
        )));
        objects.push(stream("", page.content.as_bytes()));
    }
    build(&objects, "")
}

/// 灰度图的像素：斜条纹（渲染出来不是纯色）。
fn stripes(width: u32, height: u32) -> (u32, u32, Vec<u8>) {
    let pixels = (0..height)
        .flat_map(|y| (0..width).map(move |x| if (x + y) % 16 < 8 { 0 } else { 255 }))
        .collect();
    (width, height, pixels)
}

fn ocr_on(budget_ms: u64) -> Option<OcrSettings> {
    Some(OcrSettings {
        enabled: true,
        threads: 1,
        budget_ms,
    })
}

/// 坐标取到 0.1 pt，宽高是两个取整值之差：按 0.001 的误差比较。
fn assert_close(got: (f32, f32, f32, f32), want: (f32, f32, f32, f32)) {
    let pairs = [
        (got.0, want.0),
        (got.1, want.1),
        (got.2, want.2),
        (got.3, want.3),
    ];
    assert!(
        pairs.iter().all(|(a, b)| (a - b).abs() < 1e-3),
        "{got:?} ≠ {want:?}"
    );
}

fn images(run: &Run) -> Vec<(usize, &WireBlock)> {
    run.blocks
        .iter()
        .enumerate()
        .filter(|(_, block)| matches!(block.kind, BlockKind::Image { .. }))
        .collect()
}

fn ocr_lines(run: &Run) -> Vec<&WireBlock> {
    lines(run)
        .into_iter()
        .filter(|line| line.origin == TextOrigin::Ocr)
        .collect()
}

/// 一页扫描件：2 × 2 英寸的页面铺满一张 500 × 500 像素的图（有效分辨率 250 dpi），另有两个字的文本层。
fn scanned_sample() -> Vec<u8> {
    image_pdf(
        &[ImagePage {
            width: 144.0,
            height: 144.0,
            content: "q 144 0 0 144 0 0 cm /Im1 Do Q BT /F1 8 Tf 10 10 Td (p1) Tj ET",
        }],
        &[stripes(500, 500)],
    )
}

/// 扫描页按 250 dpi 渲染出的页面图的图片键（与解析器一样渲染一遍）。
fn scanned_page_key(data: &[u8]) -> String {
    let doc = match engine::open(Arc::new(data.to_vec()), std::iter::empty()) {
        Ok(doc) => doc,
        Err(_) => panic!("打开"),
    };
    let (pixels, _) = doc.render_page(0, 250.0 / 72.0).expect("渲染");
    assert_eq!(pixels.dimensions(), (500, 500));
    plan::hex(&ocr::page_key(250, &pixels))
}

// REQ: PRS-009（扫描页：字少、图片铺满页面 → 按页面图片的有效分辨率（250 dpi，在 200–300 之间）渲染整页识别；`image` 块
// 的宽高是渲染尺寸、`locator.bbox` 是整页，OCR 行的坐标换算回页面 pt，替换文本层；全部页是扫描页时带 no_text_layer；
// ocr-plan 在 ir-refs 之前只发一次，图片键计入渲染器标识）
#[test]
fn prs_009_pdf_scanned_page_is_rendered_and_ocr_replaces_text_layer() {
    let data = scanned_sample();
    let key = scanned_page_key(&data);
    let fake = FakeOcr::default();
    let run = run_full(data, None, ocr_on(600_000), Some(&fake), HashMap::new());
    assert_eq!(fake.calls.get(), 1);
    assert_eq!(run.plans.len(), 1, "ocr-plan 只发一次");
    assert_eq!(run.plans[0].items.len(), 1);
    assert_eq!(run.plans[0].items[0].key, key);
    assert_eq!(run.plans[0].items[0].pixels, 250_000);
    let plan_at = run
        .frames
        .iter()
        .position(|(kind, _)| *kind == FrameKind::OcrPlan)
        .expect("发了 ocr-plan");
    // 解析（含 ocr-plan）在 ir-refs 之前；这份样本没有子文件与外部引用，ir-refs 不发帧，至少核对 ocr-plan 之前没有它，
    // 且页面的块都在 ocr-plan 之后发出。
    assert!(
        !run.frames[..plan_at]
            .iter()
            .any(|(kind, _)| *kind == FrameKind::IrRefs)
    );
    assert!(
        run.frames[plan_at..]
            .iter()
            .any(|(kind, _)| *kind == FrameKind::IrBlocks)
    );

    let found = images(&run);
    assert_eq!(found.len(), 1);
    let (image_at, image) = found[0];
    match &image.kind {
        BlockKind::Image {
            width,
            height,
            ocr,
            ocr_profile,
            ocr_key,
            ocr_cached,
            ..
        } => {
            assert_eq!((*width, *height), (Some(500), Some(500)));
            assert_eq!(*ocr, Some(OcrState::Done));
            assert!(ocr_profile.is_some());
            assert_eq!(ocr_key.as_deref(), Some(key.as_str()));
            assert!(!ocr_cached);
        }
        _ => unreachable!(),
    }
    assert_eq!(image.locator.page, Some(1));
    let bbox = image.locator.bbox.expect("整页");
    assert_eq!(
        (bbox.x, bbox.y, bbox.width, bbox.height, bbox.unit),
        (0.0, 0.0, 144.0, 144.0, BBoxUnit::Pt)
    );
    // 文本层的“p1”被 OCR 行替换
    let all = lines(&run);
    assert_eq!(all.len(), 1, "只有 OCR 行");
    let line = all[0];
    assert_eq!(line.text, "FAKE OCR 500x500");
    assert_eq!(line.origin, TextOrigin::Ocr);
    assert_eq!(line.parent, Some(image_at as u32));
    assert_eq!(line.confidence, Some(0.9));
    let bbox = line.locator.bbox.expect("坐标");
    // 像素 (50, 50)–(450, 100) → pt：× 144 / 500
    assert_eq!(bbox.unit, BBoxUnit::Pt);
    assert_close(
        (bbox.x, bbox.y, bbox.width, bbox.height),
        (14.4, 14.4, 115.2, 14.4),
    );
    assert_eq!(run.parsed.ocr_pages, [1]);
    assert_eq!(metadata(&run, "scanned_page_count"), Some("1"));
    for flag in [QualityFlag::OcrApplied, QualityFlag::NoTextLayer] {
        assert!(run.parsed.quality.contains(&flag), "{flag:?}");
    }
    for flag in [
        QualityFlag::PartialFailure,
        QualityFlag::OcrSkipped,
        QualityFlag::Truncated,
    ] {
        assert!(!run.parsed.quality.contains(&flag), "{flag:?}");
    }
}

// REQ: PRS-009（缓存命中：不再识别，`image` 块带 ocr_cached 与图片键，OCR 行取自缓存、坐标从渲染图的像素换回页面 pt）
#[test]
fn prs_009_pdf_cache_hit_reuses_lines_without_recognition() {
    let data = scanned_sample();
    let key = scanned_page_key(&data);
    let cache = HashMap::from([(
        key.clone(),
        vec![OcrCacheLine {
            text: "CACHED LINE".into(),
            confidence: 0.8,
            x: 100,
            y: 250,
            width: 250,
            height: 50,
        }],
    )]);
    let fake = FakeOcr::default();
    let run = run_full(data, None, ocr_on(600_000), Some(&fake), cache);
    assert_eq!(fake.calls.get(), 0, "命中的页不再识别");
    let found = images(&run);
    assert_eq!(found.len(), 1);
    match &found[0].1.kind {
        BlockKind::Image {
            ocr,
            ocr_key,
            ocr_cached,
            ..
        } => {
            assert_eq!(*ocr, Some(OcrState::Done));
            assert_eq!(ocr_key.as_deref(), Some(key.as_str()));
            assert!(*ocr_cached);
        }
        _ => unreachable!(),
    }
    let ocr = ocr_lines(&run);
    assert_eq!(ocr.len(), 1);
    assert_eq!(ocr[0].text, "CACHED LINE");
    let bbox = ocr[0].locator.bbox.expect("坐标");
    assert_close(
        (bbox.x, bbox.y, bbox.width, bbox.height),
        (28.8, 72.0, 72.0, 14.4),
    );
    assert!(run.parsed.quality.contains(&QualityFlag::OcrApplied));
}

// REQ: PRS-009（OCR 关掉或不可用：不发 ocr-plan、不渲染识别；扫描页照常出文本层，`image` 块记 skipped_disabled /
// skipped_unavailable，宽高是该有的渲染尺寸；文档带 ocr_skipped，不带 partial_failure）
#[test]
fn prs_009_pdf_ocr_disabled_or_unavailable_marks_scanned_page_skipped() {
    let disabled = Some(OcrSettings {
        enabled: false,
        threads: 1,
        budget_ms: 600_000,
    });
    let fake = FakeOcr::default();
    for (ocr, recognizer, want) in [
        (
            disabled,
            Some(&fake as &dyn Recognize),
            OcrState::SkippedDisabled,
        ),
        (
            None,
            Some(&fake as &dyn Recognize),
            OcrState::SkippedDisabled,
        ),
        (ocr_on(600_000), None, OcrState::SkippedUnavailable),
    ] {
        let run = run_full(scanned_sample(), None, ocr, recognizer, HashMap::new());
        assert!(run.plans.is_empty());
        let found = images(&run);
        assert_eq!(found.len(), 1);
        match &found[0].1.kind {
            BlockKind::Image {
                width,
                height,
                ocr,
                ocr_key,
                ..
            } => {
                assert_eq!((*width, *height), (Some(500), Some(500)));
                assert_eq!(*ocr, Some(want));
                assert!(ocr_key.is_none());
            }
            _ => unreachable!(),
        }
        assert_eq!(line_texts(&run), ["p1"], "文本层照常");
        assert!(run.parsed.quality.contains(&QualityFlag::OcrSkipped));
        assert!(run.parsed.quality.contains(&QualityFlag::NoTextLayer));
        assert!(!run.parsed.quality.contains(&QualityFlag::PartialFailure));
        assert!(!run.parsed.quality.contains(&QualityFlag::OcrApplied));
    }
    assert_eq!(fake.calls.get(), 0);
}

// REQ: PRS-009（预算已用完：整页不识别，`image` 块记 skipped_budget，文本层照常，文档带 partial_failure）
#[test]
fn prs_009_pdf_spent_budget_keeps_text_layer_and_flags_partial_failure() {
    let fake = FakeOcr::default();
    let run = run_full(
        scanned_sample(),
        None,
        ocr_on(0),
        Some(&fake),
        HashMap::new(),
    );
    assert_eq!(fake.calls.get(), 0);
    let found = images(&run);
    assert!(matches!(
        found[0].1.kind,
        BlockKind::Image {
            ocr: Some(OcrState::SkippedBudget),
            ocr_key: None,
            ..
        }
    ));
    assert_eq!(line_texts(&run), ["p1"]);
    assert!(run.parsed.quality.contains(&QualityFlag::PartialFailure));
    assert!(!run.parsed.quality.contains(&QualityFlag::OcrSkipped));
}

// REQ: PRS-009（乱码页按扫描页处理：整页渲染识别，文本层的行不输出，文档带 garbled_text_layer；识别完整时不再带
// partial_failure；别的页照常）
#[test]
fn prs_009_pdf_garbled_page_is_recognized_and_loses_its_text_lines() {
    let garbled = "BT /F2 12 Tf 72 700 Td <00010002000300040005000600070008000900100011> Tj ET";
    let mut sample = Sample::new(&[garbled, "BT /F1 12 Tf 72 700 Td (Readable) Tj ET"]);
    let font = sample.first_extra();
    sample.more.push(obj(&format!(
        "<< /Type /Font /Subtype /Type0 /BaseFont /SimSun /Encoding /Identity-H /DescendantFonts [{} 0 R] >>",
        font + 1
    )));
    sample.more.push(obj(&format!(
        "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /SimSun /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor {} 0 R /DW 1000 >>",
        font + 2
    )));
    sample.more.push(obj(
        "<< /Type /FontDescriptor /FontName /SimSun /Flags 4 /FontBBox [0 -141 1000 859] /ItalicAngle 0 /Ascent 859 /Descent -141 /CapHeight 700 /StemV 80 >>",
    ));
    let data = with_page_font(&sample, font);
    let fake = FakeOcr::default();
    let run = run_full(data, None, ocr_on(600_000), Some(&fake), HashMap::new());
    assert_eq!(fake.calls.get(), 1);
    assert_eq!(run.plans.len(), 1);
    assert_eq!(run.parsed.ocr_pages, [1]);
    // 第 1 页只剩 OCR 行（612 × 792 pt 按 200 dpi 渲染：宽 1699.99… 截断为 1699，高 2200 像素）
    let page_one: Vec<&WireBlock> = lines(&run)
        .into_iter()
        .filter(|line| line.locator.page == Some(1))
        .collect();
    assert_eq!(page_one.len(), 1);
    assert_eq!(page_one[0].text, "FAKE OCR 1699x2200");
    assert_eq!(page_one[0].origin, TextOrigin::Ocr);
    let native: Vec<&str> = lines(&run)
        .into_iter()
        .filter(|line| line.origin == TextOrigin::Native)
        .map(|line| line.text.as_str())
        .collect();
    assert_eq!(native, ["Readable"]);
    assert!(run.parsed.quality.contains(&QualityFlag::GarbledTextLayer));
    assert!(run.parsed.quality.contains(&QualityFlag::OcrApplied));
    assert!(!run.parsed.quality.contains(&QualityFlag::PartialFailure));
    assert!(!run.parsed.quality.contains(&QualityFlag::NoTextLayer));
}

// REQ: PRS-010（文本页上的图片：显示不小于 64 × 64 pt 的才识别，`image` 块带它在页面上的位置与像素尺寸，OCR 行换算到
// 页面 pt；同一个图片对象在两页出现只进清单、只识别一次；小图不识别）
#[test]
fn prs_010_pdf_same_page_image_on_two_pages_is_recognized_once() {
    let text = "BT /F1 12 Tf 72 700 Td (This page has plenty of readable text on it.) Tj ET";
    let page =
        format!("{text} q 200 0 0 100 100 400 cm /Im1 Do Q q 40 0 0 40 400 400 cm /Im2 Do Q");
    let data = image_pdf(
        &[
            ImagePage {
                width: 612.0,
                height: 792.0,
                content: &page,
            },
            ImagePage {
                width: 612.0,
                height: 792.0,
                content: &page,
            },
        ],
        &[stripes(400, 200), stripes(100, 100)],
    );
    let fake = FakeOcr::default();
    let run = run_full(data, None, ocr_on(600_000), Some(&fake), HashMap::new());
    assert_eq!(fake.calls.get(), 1, "同一个图片对象只识别一次");
    assert_eq!(run.plans.len(), 1);
    assert_eq!(run.plans[0].items.len(), 1);
    let stripes_key = plan::hex(&plan::key(
        &RgbImage::from_raw(
            400,
            200,
            stripes(400, 200)
                .2
                .iter()
                .flat_map(|v| [*v, *v, *v])
                .collect(),
        )
        .expect("图"),
    ));
    assert_eq!(run.plans[0].items[0].key, stripes_key);
    let found = images(&run);
    assert_eq!(found.len(), 1, "第 2 页的同一张图与小图都没有块");
    let (_, image) = found[0];
    assert_eq!(image.locator.page, Some(1));
    let bbox = image.locator.bbox.expect("位置");
    assert_eq!(
        (bbox.x, bbox.y, bbox.width, bbox.height),
        (100.0, 292.0, 200.0, 100.0)
    );
    assert!(matches!(
        image.kind,
        BlockKind::Image {
            width: Some(400),
            height: Some(200),
            ocr: Some(OcrState::Done),
            ocr_cached: false,
            ..
        }
    ));
    let ocr = ocr_lines(&run);
    assert_eq!(ocr.len(), 1);
    assert_eq!(ocr[0].text, "FAKE OCR 400x200");
    // 像素 (40, 20)–(360, 40) → pt：原点 (100, 292)，横向 × 0.5、纵向 × 0.5
    let bbox = ocr[0].locator.bbox.expect("坐标");
    assert_close(
        (bbox.x, bbox.y, bbox.width, bbox.height),
        (120.0, 302.0, 160.0, 10.0),
    );
    // 文本层照常（两页）
    let native = lines(&run)
        .into_iter()
        .filter(|line| line.origin == TextOrigin::Native)
        .count();
    assert_eq!(native, 2);
    assert!(run.parsed.ocr_pages.is_empty());
    assert!(run.parsed.quality.contains(&QualityFlag::OcrApplied));
    assert!(!run.parsed.quality.contains(&QualityFlag::NoTextLayer));

    // OCR 关掉：同一张图记 skipped_disabled（只在第一次出现处），不解像素
    let run = run_full(
        image_pdf(
            &[ImagePage {
                width: 612.0,
                height: 792.0,
                content: &page,
            }],
            &[stripes(400, 200), stripes(100, 100)],
        ),
        None,
        None,
        Some(&fake),
        HashMap::new(),
    );
    let found = images(&run);
    assert_eq!(found.len(), 1);
    assert!(matches!(
        found[0].1.kind,
        BlockKind::Image {
            ocr: Some(OcrState::SkippedDisabled),
            ..
        }
    ));
    assert!(run.parsed.quality.contains(&QualityFlag::OcrSkipped));
    assert_eq!(fake.calls.get(), 1);
}

fn placement(x: f32, width: f32, pixels: u32, object: Option<(u32, i32)>) -> ImagePlacement {
    ImagePlacement {
        object,
        x,
        y: 0.0,
        width,
        height: width,
        pixel_width: pixels,
        pixel_height: pixels,
        stencil: false,
        pixels: None,
    }
}

// REQ: PRS-010（页面图片的选择：显示面积与像素阈值、按对象号去重、每页至多 64 张，多出的记截断）
#[test]
fn prs_010_pdf_page_image_selection_limits_and_dedupes() {
    let mut seen = HashSet::new();
    let images = vec![
        placement(0.0, 63.0, 500, Some((1, 0))),
        placement(0.0, 64.0, 23, Some((2, 0))),
        placement(0.0, 64.0, 64, Some((3, 0))),
        placement(0.0, 64.0, 64, Some((3, 0))),
        placement(0.0, 64.0, 64, None),
        placement(0.0, 64.0, 64, None),
    ];
    let selection = ocr::select(&images, &mut seen);
    assert_eq!(selection.picks, [2, 4, 5]);
    assert!(!selection.truncated);
    assert!(
        ocr::select(&images, &mut seen).picks == [4, 5],
        "对象 3 已选过"
    );
    let many: Vec<ImagePlacement> = (0..70)
        .map(|index| placement(0.0, 100.0, 100, Some((100 + index, 0))))
        .collect();
    let selection = ocr::select(&many, &mut HashSet::new());
    assert_eq!(selection.picks.len(), ocr::MAX_PAGE_IMAGES);
    assert!(selection.truncated);
}

// REQ: PRS-009（页面分类与渲染分辨率：字少且图片覆盖过半才是扫描页；U+FFFD 过半按字少；渲染分辨率按最大那张图的
// 有效分辨率夹到 200–300 dpi）
#[test]
fn prs_009_pdf_page_classification_and_render_dpi() {
    let glyph = |text: Option<&str>| engine::PageGlyph {
        text: text.map(str::to_string),
        x: 0.0,
        y: 0.0,
        size: 10.0,
        advance: 5.0,
        rotated: false,
    };
    let mut scan = PageScan::default();
    // 半页的图（上半页）：不过半
    scan.images.push(placement(0.0, 100.0, 1000, None));
    scan.images[0].width = 200.0;
    scan.images[0].height = 100.0;
    assert!(!ocr::is_scanned(&scan, 200.0, 200.0));
    // 再加一张盖住下半页的一部分：过半
    let mut lower = placement(0.0, 100.0, 1000, None);
    lower.y = 100.0;
    lower.height = 20.0;
    lower.width = 200.0;
    scan.images.push(lower);
    assert!(ocr::is_scanned(&scan, 200.0, 200.0));
    // 32 个可见字：不是扫描页；其中 U+FFFD 过半：按字少
    scan.glyphs = (0..32).map(|_| glyph(Some("a"))).collect();
    assert!(!ocr::is_scanned(&scan, 200.0, 200.0));
    scan.glyphs.extend((0..33).map(|_| glyph(None)));
    assert!(ocr::is_scanned(&scan, 200.0, 200.0));
    // 空白不算字
    scan.glyphs = (0..40).map(|_| glyph(Some(" "))).collect();
    assert!(ocr::is_scanned(&scan, 200.0, 200.0));

    // 有效分辨率：72 pt 显示 100 像素是 100 dpi → 200；500 像素 → 500 dpi → 300；250 像素 → 250
    for (pixels, want) in [(100, 200), (500, 300), (250, 250)] {
        assert_eq!(ocr::render_dpi(&[placement(0.0, 72.0, pixels, None)]), want);
    }
    assert_eq!(ocr::render_dpi(&[]), ocr::RENDER_DPI);
    assert_eq!(
        ocr::renderer_id(250),
        format!("{}@250dpi", engine::RENDERER)
    );
    // 渲染器标识进了图片键：同一张图换分辨率或不带标识，键都不同
    let pixels = RgbImage::new(4, 4);
    assert_ne!(ocr::page_key(200, &pixels), ocr::page_key(250, &pixels));
    assert_ne!(ocr::page_key(200, &pixels), plan::key(&pixels));
}

// REQ: PRS-009（渲染器标识里的版本就是 Cargo.lock 锁定的 hayro 版本：升级引擎时缓存键自然失效）
#[test]
fn prs_009_pdf_renderer_id_tracks_the_locked_hayro_version() {
    let lock = include_str!("../../../../../Cargo.lock");
    let version = lock
        .split("[[package]]")
        .find_map(|package| {
            let mut lines = package.lines().map(str::trim);
            let name = lines.find(|line| line.starts_with("name = "))?;
            (name == "name = \"hayro\"").then(|| {
                lines
                    .find(|line| line.starts_with("version = "))
                    .map(|line| line.trim_start_matches("version = ").trim_matches('"'))
            })?
        })
        .expect("Cargo.lock 里有 hayro");
    assert_eq!(engine::RENDERER, format!("hayro-{version}"));
}

/// 用真模型识别一页扫描件：仓库里的 OCR 小样本（英文与数字）按 200 dpi 铺满页面。模型目录由 `CLAIRMAP_OCR_MODELS`
/// 给出（没有时跳过）。
// REQ: PRS-009
#[test]
fn prs_009_pdf_scanned_page_is_recognized_with_real_models() {
    let Some(dir) = std::env::var_os("CLAIRMAP_OCR_MODELS") else {
        eprintln!("跳过：没有设置 CLAIRMAP_OCR_MODELS");
        return;
    };
    let engine = crate::kinds::image::ocr::Engine::load(std::path::Path::new(&dir))
        .expect("模型应能加载、哈希应一致");
    let fixture =
        image::load_from_memory(include_bytes!("../../../tests/data/image/ocr-lines.png"))
            .expect("fixture")
            .to_luma8();
    let (w, h) = fixture.dimensions();
    let (page_w, page_h) = (w as f32 * 72.0 / 200.0, h as f32 * 72.0 / 200.0);
    let content = format!("q {page_w} 0 0 {page_h} 0 0 cm /Im1 Do Q");
    let data = image_pdf(
        &[ImagePage {
            width: page_w,
            height: page_h,
            content: &content,
        }],
        &[(w, h, fixture.into_raw())],
    );
    let run = run_full(data, None, ocr_on(600_000), Some(&engine), HashMap::new());
    let texts: Vec<String> = ocr_lines(&run)
        .iter()
        .map(|line| line.text.replace(' ', ""))
        .collect();
    assert_eq!(
        texts,
        [
            "TESTSAMPLE-FICTIONALDATA",
            "jdbc:mysql://192.0.2.15:3306/core",
            "user=apppassword=Tz7w2Lc2026",
        ]
    );
    for line in ocr_lines(&run) {
        let bbox = line.locator.bbox.expect("坐标");
        assert_eq!(bbox.unit, BBoxUnit::Pt);
        assert!(bbox.x + bbox.width <= page_w + 0.1 && bbox.y + bbox.height <= page_h + 0.1);
    }
    assert!(run.parsed.quality.contains(&QualityFlag::OcrApplied));
    assert!(!run.parsed.quality.contains(&QualityFlag::PartialFailure));
}

/// 8 × 8 的 CCITT G4（MMR）数据：每行第 2–5 列是黑的。第一行对着假想的全白参考行用水平模式（`001`、白游程 2 `0111`、
/// 黑游程 4 `011`），再用 V0（`1`）走到行尾；其余七行与上一行相同，每行三个 V0。共 32 位。
const G4_BAR: [u8; 4] = [0b0010_1110, 0xFF, 0xFF, 0xFF];

/// 只含一个 MMR 通用区域的 JBIG2 嵌入流：页面信息段（48）、立即通用区域段（38，MMR）、页尾段（49）。
fn jbig2_bar() -> Vec<u8> {
    fn segment(number: u32, kind: u8, data: &[u8]) -> Vec<u8> {
        let mut out = number.to_be_bytes().to_vec();
        out.extend_from_slice(&[kind, 0, 1]);
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(data);
        out
    }
    let mut page = Vec::new();
    for value in [8_u32, 8, 0, 0] {
        page.extend_from_slice(&value.to_be_bytes());
    }
    page.extend_from_slice(&[0, 0, 0]);
    let mut region = Vec::new();
    for value in [8_u32, 8, 0, 0] {
        region.extend_from_slice(&value.to_be_bytes());
    }
    region.push(0);
    region.push(0x01);
    region.extend_from_slice(&G4_BAR);
    let mut out = segment(0, 48, &page);
    out.extend(segment(1, 38, &region));
    out.extend(segment(2, 49, &[]));
    out
}

// REQ: PRS-009（扫描件常用的 CCITT G4 与 JBIG2（MMR 通用区域）图片能解码、渲染：作为普通图片与作为模板图片都按扫描页
// 整页渲染，黑条落在该在的位置）
#[test]
fn prs_009_pdf_ccitt_and_jbig2_scanned_pages_render() {
    let ccitt = "/Filter /CCITTFaxDecode /DecodeParms << /K -1 /Columns 8 /Rows 8 >>";
    let cases = [
        (
            format!("/ColorSpace /DeviceGray /BitsPerComponent 1 {ccitt}"),
            G4_BAR.to_vec(),
        ),
        (
            format!("/ImageMask true /BitsPerComponent 1 {ccitt}"),
            G4_BAR.to_vec(),
        ),
        (
            "/ColorSpace /DeviceGray /BitsPerComponent 1 /Filter /JBIG2Decode".to_string(),
            jbig2_bar(),
        ),
    ];
    for (dict, data) in cases {
        let objects = vec![
            obj("<< /Type /Catalog /Pages 2 0 R >>"),
            obj("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
            obj(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 144 144] /Resources << /XObject << /Im1 5 0 R >> >> /Contents 4 0 R >>",
            ),
            stream("", b"q 144 0 0 144 0 0 cm /Im1 Do Q"),
            stream(
                &format!("/Type /XObject /Subtype /Image /Width 8 /Height 8 {dict}"),
                &data,
            ),
        ];
        let pdf = build(&objects, "");
        let doc = match engine::open(Arc::new(pdf.clone()), std::iter::empty()) {
            Ok(doc) => doc,
            Err(_) => panic!("打开"),
        };
        let scan = doc.scan_page(0, &mut |_| true);
        assert!(ocr::is_scanned(&scan, 144.0, 144.0), "{dict}");
        let decoded = scan.images[0].pixels.as_ref().expect("解出像素");
        assert_eq!(decoded.dimensions(), (8, 8));
        assert_eq!(decoded.get_pixel(3, 4).0, [0, 0, 0], "{dict}");
        assert_eq!(decoded.get_pixel(0, 4).0, [255, 255, 255], "{dict}");
        let (rendered, _) = doc.render_page(0, 200.0 / 72.0).expect("渲染");
        assert_eq!(rendered.dimensions(), (400, 400));
        // 第 2–5 列（像素 100–300）是黑条，两侧是白底
        assert!(rendered.get_pixel(200, 200).0[0] < 64, "{dict}");
        assert!(rendered.get_pixel(20, 200).0[0] > 192, "{dict}");
        assert!(rendered.get_pixel(380, 200).0[0] > 192, "{dict}");
        // 关掉 OCR 时这一页按扫描页记下
        let run = run(pdf);
        assert_eq!(run.parsed.ocr_pages, [1]);
    }
}
