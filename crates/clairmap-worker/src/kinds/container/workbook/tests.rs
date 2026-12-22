//! `clairmap.workbook` 的测试：用 `zip` 在测试代码中拼装样本（ADR-0036 D69 第 1 点），另用政务语料验证重复解析。
//!
//! xls 的最小 BIFF 流没有在测试里生成（写 cfb 容器与 BIFF8 全局/工作表子流的成本高，`cfb` 只用于读）；
//! xls 分支的入口只用畸形字节验证“不 panic、failed”。xlsx、xlsb、ods 各有端到端样本。

use std::io::{Cursor, Read, Write};

use clairmap_contracts::ir::{ChildRef, HiddenReason, MemberEntry};
use clairmap_contracts::worker::{
    DoneStatus, FrameKind, IrRefs, TaskLimits, WireBlock, WireExternalRef,
};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::emit::tests::{MemorySink, decode_blocks, limits};
use crate::emit::{IrEmitter, Summary};
use crate::frame::ConnError;
use crate::session::tests::task_for;

use super::super::emit::{ChildOutcome, ChildSent, ChildSink, ChildSpec};
use super::super::input::{BlockSource, InputError, SeekableInput};
use super::super::passwords::Candidates;
use super::super::{Outcome, ParserContext};
use super::*;

// ---------------------------------------------------------------------------
// 测试替身
// ---------------------------------------------------------------------------

/// 内存输入源。
struct MemorySource {
    data: Vec<u8>,
}

impl BlockSource for MemorySource {
    fn fetch(&mut self, offset: u64, len: u32) -> Result<Vec<u8>, InputError> {
        let start = usize::try_from(offset).map_err(|_| InputError::Broken)?;
        let end = start
            .checked_add(usize::try_from(len).map_err(|_| InputError::Broken)?)
            .ok_or(InputError::Broken)?;
        if end > self.data.len() {
            return Err(InputError::Broken);
        }
        Ok(self.data[start..end].to_vec())
    }
}

/// 内存里的子文件接收端（与 `FrameChildSink` 的预算规则相同）。
#[derive(Default)]
struct MemoryChildren {
    items: Vec<(ChildSpec, Vec<u8>)>,
    sent: u32,
    omitted: u32,
    omitted_bytes: u64,
    max_children: u32,
    max_bytes: u64,
    used: u64,
}

impl ChildSink for MemoryChildren {
    fn reserve(&mut self, size: u64) -> bool {
        self.sent < self.max_children && self.used.saturating_add(size) <= self.max_bytes
    }

    fn emit(&mut self, spec: ChildSpec, data: &mut dyn Read) -> Result<ChildOutcome, ConnError> {
        if !self.reserve(spec.size) {
            self.omitted = self.omitted.saturating_add(1);
            self.omitted_bytes = self.omitted_bytes.saturating_add(spec.size);
            return Ok(ChildOutcome::Omitted { bytes: spec.size });
        }
        let mut bytes = vec![0_u8; usize::try_from(spec.size).unwrap_or(usize::MAX)];
        data.read_exact(&mut bytes).map_err(|_| ConnError::Broken)?;
        let index = self.sent;
        self.sent = self.sent.saturating_add(1);
        self.used = self.used.saturating_add(spec.size);
        self.items.push((spec.clone(), bytes));
        use sha2::Digest as _;
        let sha256: [u8; 32] =
            sha2::Sha256::digest(self.items.last().map_or(&[][..], |item| &item.1)).into();
        Ok(ChildOutcome::Sent(ChildSent {
            index,
            sha256,
            size: spec.size,
        }))
    }

    fn refs(&self) -> Vec<ChildRef> {
        self.items
            .iter()
            .map(|(spec, bytes)| ChildRef {
                name: spec.name.clone(),
                sha256: crate::input::sha256_hex(bytes),
                size: spec.size,
                relation: spec.relation,
                name_raw: None,
                name_encoding: None,
                modified: None,
            })
            .collect()
    }

    fn sent(&self) -> u32 {
        self.sent
    }

    fn omitted(&self) -> u32 {
        self.omitted
    }

    fn omitted_bytes(&self) -> u64 {
        self.omitted_bytes
    }
}

/// 一次解析的全部结果。
struct Run {
    blocks: Vec<WireBlock>,
    outcome: Outcome,
    summary: Summary,
    children: MemoryChildren,
    external: Vec<WireExternalRef>,
}

fn run_with_limit(
    input: &[u8],
    format: WorkbookFormat,
    limits: &TaskLimits,
    max_children: u32,
) -> Run {
    let mut task = task_for(input);
    task.limits = *limits;
    task.format_hint = Some("xlsx".into());
    let mut source = SeekableInput::new(
        MemorySource {
            data: input.to_vec(),
        },
        input.len() as u64,
        task.read_block,
        task.limits.max_read,
    );
    let mut sink = MemorySink {
        max_frame: limits.max_frame as usize,
        ..MemorySink::default()
    };
    let mut emitter = IrEmitter::new(limits);
    let mut children = MemoryChildren {
        max_children,
        max_bytes: u64::MAX,
        ..MemoryChildren::default()
    };
    let context = ParserContext {
        task: &task,
        passwords: Candidates::new(&task),
    };
    let outcome = {
        let mut blocks = BlockEmitter::new(&mut emitter);
        parse(
            &mut source,
            format,
            &mut blocks,
            &mut sink,
            &mut children,
            &context,
        )
        .expect("解析不返回会话错误")
    };
    let summary = emitter.finish(&mut sink).expect("finish");
    let blocks = decode_blocks(&sink.frames);
    let mut external = Vec::new();
    for (kind, payload) in &sink.frames {
        if *kind == FrameKind::IrRefs {
            let refs: IrRefs = serde_json::from_slice(payload).expect("ir-refs");
            assert!(refs.children.is_empty(), "子文件引用由接线的调用方发");
            external.extend(refs.external_refs);
        }
    }
    Run {
        blocks,
        outcome,
        summary,
        children,
        external,
    }
}

fn run_workbook(input: &[u8], format: WorkbookFormat) -> Run {
    run_with_limit(input, format, &limits(), 100)
}

// ---------------------------------------------------------------------------
// 样本拼装
// ---------------------------------------------------------------------------

/// 用 `zip` 写一个 ZIP；`deflate` 为真时用 deflate，否则 stored。
fn zip_of(entries: &[(String, Vec<u8>, bool)]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data, deflate) in entries {
        let method = if *deflate {
            CompressionMethod::Deflated
        } else {
            CompressionMethod::Stored
        };
        let options = SimpleFileOptions::default().compression_method(method);
        writer
            .start_file(name.as_str(), options)
            .expect("start_file");
        writer.write_all(data).expect("write");
    }
    writer.finish().expect("finish").into_inner()
}

fn part(entries: &mut Vec<(String, Vec<u8>, bool)>, name: &str, data: &[u8]) {
    entries.push((name.to_owned(), data.to_vec(), false));
}

const RELS_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";

fn rels(relationships: &[(&str, &str, &str, bool)]) -> Vec<u8> {
    let mut xml = format!("<?xml version=\"1.0\"?><Relationships xmlns=\"{RELS_NS}\">");
    for (id, kind, target, external) in relationships {
        let mode = if *external {
            " TargetMode=\"External\""
        } else {
            ""
        };
        xml.push_str(&format!(
            "<Relationship Id=\"{id}\" Type=\"{kind}\" Target=\"{target}\"{mode}/>"
        ));
    }
    xml.push_str("</Relationships>");
    xml.into_bytes()
}

/// 一份内容齐全的 xlsx：三张工作表（隐藏、深度隐藏）、隐藏行列、批注、文档属性、定义名称、嵌入对象与图片、
/// 超链接、外部工作簿链接、数据连接、公式外部引用、保护标志。
fn xlsx_sample() -> Vec<u8> {
    zip_of(&xlsx_sample_parts())
}

fn xlsx_sample_parts() -> Vec<(String, Vec<u8>, bool)> {
    let mut entries = Vec::new();
    part(
        &mut entries,
        "_rels/.rels",
        &rels(&[(
            "rId1",
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument",
            "xl/workbook.xml",
            false,
        )]),
    );
    part(
        &mut entries,
        "xl/workbook.xml",
        r#"<?xml version="1.0"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><workbookProtection workbookPassword="ABCD"/><sheets><sheet name="数据" sheetId="1" r:id="rId1"/><sheet name="隐藏" sheetId="2" state="hidden" r:id="rId2"/><sheet name="深度" sheetId="3" state="veryHidden" r:id="rId3"/></sheets><definedNames><definedName name="税率">数据!$B$1</definedName><definedName name="内部" hidden="1">数据!$A$1</definedName></definedNames></workbook>"#.as_bytes(),
    );
    part(
        &mut entries,
        "xl/_rels/workbook.xml.rels",
        &rels(&[
            (
                "rId1",
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet",
                "worksheets/sheet1.xml",
                false,
            ),
            (
                "rId2",
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet",
                "worksheets/sheet2.xml",
                false,
            ),
            (
                "rId3",
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet",
                "worksheets/sheet3.xml",
                false,
            ),
        ]),
    );
    part(
        &mut entries,
        "xl/worksheets/sheet1.xml",
        r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><cols><col min="2" max="2" hidden="1"/></cols><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>名称</t></is></c><c r="B1"><v>42</v></c><c r="C1"><v>3.5</v></c><c r="D1" t="b"><v>1</v></c></row><row r="2" hidden="1"><c r="A2" t="inlineStr"><is><t>隐藏行</t></is></c><c r="B2"><f>[1]数据!A1</f><v>7</v></c></row><row r="3"><c r="A3" t="e"><v>#DIV/0!</v></c><c r="B3" t="inlineStr"><is><t></t></is></c><c r="C3" t="inlineStr"><is><t>可见</t></is></c></row></sheetData><sheetProtection sheet="1" objects="1"/></worksheet>"#.as_bytes(),
    );
    part(
        &mut entries,
        "xl/worksheets/sheet2.xml",
        r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>隐藏表</t></is></c></row></sheetData></worksheet>"#.as_bytes(),
    );
    part(
        &mut entries,
        "xl/worksheets/sheet3.xml",
        r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData/></worksheet>"#.as_bytes(),
    );
    part(
        &mut entries,
        "xl/worksheets/_rels/sheet1.xml.rels",
        &rels(&[
            (
                "rId1",
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink",
                "https://example.com/报表",
                true,
            ),
            (
                "rId2",
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink",
                "\\\\srv\\share\\文件.xlsx",
                true,
            ),
            (
                "rId3",
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments",
                "../comments1.xml",
                false,
            ),
            (
                "rId4",
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing",
                "../drawings/drawing1.xml",
                false,
            ),
        ]),
    );
    // 切片 6：一张截图锚定在“数据”表的 C5（ADR-0037 D78 第 2 点）
    part(
        &mut entries,
        "xl/drawings/drawing1.xml",
        r#"<?xml version="1.0"?><xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><xdr:twoCellAnchor><xdr:from><xdr:col>2</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>4</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from><xdr:to><xdr:col>8</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>20</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to><xdr:pic><xdr:nvPicPr><xdr:cNvPr id="2" name="截图 1"/><xdr:cNvPicPr/></xdr:nvPicPr><xdr:blipFill><a:blip r:embed="rId1"/></xdr:blipFill><xdr:spPr/></xdr:pic><xdr:clientData/></xdr:twoCellAnchor></xdr:wsDr>"#.as_bytes(),
    );
    part(
        &mut entries,
        "xl/drawings/_rels/drawing1.xml.rels",
        &rels(&[(
            "rId1",
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image",
            "../media/image1.png",
            false,
        )]),
    );
    part(
        &mut entries,
        "xl/comments1.xml",
        r#"<?xml version="1.0"?><comments xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><authors><author>张三</author><author>李四</author></authors><commentList><comment ref="A1" authorId="0"><text><r><t>注意这一项</t></r></text></comment><comment ref="C3" authorId="1"><text><r><t>第二处</t></r></text></comment></commentList></comments>"#.as_bytes(),
    );
    part(
        &mut entries,
        "xl/externalLinks/_rels/externalLink1.xml.rels",
        &rels(&[(
            "rId1",
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/externalLinkPath",
            "file:///C:/share/源.xlsx",
            true,
        )]),
    );
    part(
        &mut entries,
        "xl/connections.xml",
        r#"<?xml version="1.0"?><connections xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><connection id="1" name="ERP" type="5"><dbPr connection="Data Source=srv01;Initial Catalog=erp;" command="SELECT 1"/><webPr url="http://bi.example.com/x"/></connection></connections>"#.as_bytes(),
    );
    part(
        &mut entries,
        "docProps/core.xml",
        r#"<?xml version="1.0"?><cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><dc:creator>张三</dc:creator><cp:lastModifiedBy>李四</cp:lastModifiedBy><dcterms:created xsi:type="dcterms:W3CDTF">2026-01-02T03:04:05Z</dcterms:created><dcterms:modified xsi:type="dcterms:W3CDTF">2026-02-03T04:05:06Z</dcterms:modified><dc:title>风险清单</dc:title><dc:subject>检查</dc:subject><cp:keywords>客户,风险</cp:keywords></cp:coreProperties>"#.as_bytes(),
    );
    part(
        &mut entries,
        "docProps/app.xml",
        r#"<?xml version="1.0"?><Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"><Application>Microsoft Excel</Application><Company>安全服务</Company></Properties>"#.as_bytes(),
    );
    part(&mut entries, "xl/embeddings/oleObject1.bin", b"OLE-OBJECT");
    part(
        &mut entries,
        "xl/media/image1.png",
        b"\x89PNG\r\n\x1a\nIMAGE",
    );
    entries
}

#[test]
fn prs_001_custom_properties_apply_the_cap_after_sorting() {
    use std::fmt::Write as _;

    for empty_name in [false, true] {
        let mut xml = String::from(
            r#"<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/custom-properties" xmlns:vt="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes">"#,
        );
        for index in (0..MAX_CUSTOM_PROPERTIES + 2).rev() {
            let value = if index == 0 { "" } else { "示例属性" };
            write!(
                xml,
                r#"<property pid="{}" name="K{index:04}"><vt:lpwstr>{value}</vt:lpwstr></property>"#,
                index + 2,
            )
            .expect("写入自定义属性");
        }
        if empty_name {
            xml.push_str(
                r#"<property pid="2000" name=""><vt:lpwstr>无名属性的值</vt:lpwstr></property>"#,
            );
        }
        xml.push_str("</Properties>");
        let mut parts = xlsx_sample_parts();
        part(&mut parts, "docProps/custom.xml", xml.as_bytes());
        let input = zip_of(&parts);
        let first = run_workbook(&input, WorkbookFormat::Ooxml);
        let second = run_workbook(&input, WorkbookFormat::Ooxml);
        let keys: Vec<_> = first
            .blocks
            .iter()
            .filter_map(|block| match &block.kind {
                BlockKind::Metadata { name } => name.strip_prefix("custom."),
                _ => None,
            })
            .collect();
        let expected: Vec<_> = empty_name
            .then(String::new)
            .into_iter()
            .chain((1..MAX_CUSTOM_PROPERTIES - usize::from(empty_name)).map(|i| format!("K{i:04}")))
            .collect();
        // 空值 K0000 占名额但不发块；没有键名的非空值仍能读到。
        assert_eq!(keys, expected);
        assert!(first.blocks == second.blocks, "两次发块的顺序与内容应一致");
    }
}

fn assert_repeated_workbook_blocks(input: &[u8], format: WorkbookFormat) {
    let first = run_workbook(input, format);
    let second = run_workbook(input, format);
    assert_eq!(first.outcome.status, DoneStatus::Ok);
    assert_eq!(second.outcome.status, DoneStatus::Ok);
    assert_eq!(first.blocks.len(), second.blocks.len());
    assert!(
        first
            .blocks
            .iter()
            .filter(|block| matches!(
                &block.kind, BlockKind::Metadata { name } if name.starts_with("custom.")
            ))
            .count()
            > 1
    );
    for (seq, (before, after)) in first.blocks.iter().zip(&second.blocks).enumerate() {
        assert!(before == after, "两次解析的第 {seq} 号块内容不一致");
    }
}

#[test]
fn prs_001_government_xlsx_repeats_blocks_in_order() {
    let input = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../testdata/corpus/government/数据共享/政务数据共享目录与接口调用清单_2026版.xlsx"
    ));
    assert_repeated_workbook_blocks(input, WorkbookFormat::Ooxml);
}

#[test]
fn prs_001_government_ods_repeats_blocks_in_order() {
    let input = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../testdata/corpus/government/数据开放/数据开放目录统计.ods"
    ));
    assert_repeated_workbook_blocks(input, WorkbookFormat::Odf);
}

/// 带一个伪造的 `xl/vbaProject.bin` 的 xlsx：宏标记为真；VBA 读不出来时标 partial_failure。
fn xlsx_with_macro_part() -> Vec<u8> {
    let mut entries = Vec::new();
    part(
        &mut entries,
        "_rels/.rels",
        &rels(&[(
            "rId1",
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument",
            "xl/workbook.xml",
            false,
        )]),
    );
    part(
        &mut entries,
        "xl/workbook.xml",
        r#"<?xml version="1.0"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="表" sheetId="1" r:id="rId1"/></sheets></workbook>"#.as_bytes(),
    );
    part(
        &mut entries,
        "xl/_rels/workbook.xml.rels",
        &rels(&[(
            "rId1",
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet",
            "worksheets/sheet1.xml",
            false,
        )]),
    );
    part(
        &mut entries,
        "xl/worksheets/sheet1.xml",
        r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>宏</t></is></c></row></sheetData></worksheet>"#.as_bytes(),
    );
    part(
        &mut entries,
        "xl/vbaProject.bin",
        b"not a valid VBA project",
    );
    zip_of(&entries)
}

/// 80 MiB 的零字节批注部件（deflate 后约 80 KiB，压缩比远超 1,000 倍）：炸弹判定应跳过它。
fn xlsx_with_bomb_comment_part() -> Vec<u8> {
    let mut entries = Vec::new();
    part(
        &mut entries,
        "_rels/.rels",
        &rels(&[(
            "rId1",
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument",
            "xl/workbook.xml",
            false,
        )]),
    );
    part(
        &mut entries,
        "xl/workbook.xml",
        r#"<?xml version="1.0"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="表" sheetId="1" r:id="rId1"/></sheets></workbook>"#.as_bytes(),
    );
    part(
        &mut entries,
        "xl/_rels/workbook.xml.rels",
        &rels(&[(
            "rId1",
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet",
            "worksheets/sheet1.xml",
            false,
        )]),
    );
    part(
        &mut entries,
        "xl/worksheets/sheet1.xml",
        r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>表</t></is></c></row></sheetData></worksheet>"#.as_bytes(),
    );
    part(
        &mut entries,
        "xl/worksheets/_rels/sheet1.xml.rels",
        &rels(&[(
            "rId1",
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments",
            "../comments1.xml",
            false,
        )]),
    );
    // 手工写 deflate 的批注部件：不用把 80 MiB 放进一个 Vec
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, data, deflate) in &entries {
        writer
            .start_file(
                name.as_str(),
                SimpleFileOptions::default().compression_method(if *deflate {
                    CompressionMethod::Deflated
                } else {
                    CompressionMethod::Stored
                }),
            )
            .expect("start_file");
        writer.write_all(data).expect("write");
    }
    writer
        .start_file("xl/comments1.xml", options)
        .expect("comments");
    let zeros = [0_u8; 1024 * 1024];
    for _ in 0..80 {
        writer.write_all(&zeros).expect("zero chunk");
    }
    writer.finish().expect("finish").into_inner()
}

// xlsb 记录 -----------------------------------------------------------------

/// 写一个 xlsb 记录：类型与长度都是 7 位变长整数。
fn record(out: &mut Vec<u8>, kind: u16, payload: &[u8]) {
    let mut value = u32::from(kind);
    loop {
        let mut byte = (value & 0x7F) as u8;
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if value == 0 {
            break;
        }
    }
    let mut len = payload.len() as u32;
    loop {
        let mut byte = (len & 0x7F) as u8;
        len >>= 7;
        if len != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if len == 0 {
            break;
        }
    }
    out.extend_from_slice(payload);
}

fn wide(text: &str) -> Vec<u8> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut out = Vec::with_capacity(4 + units.len() * 2);
    out.extend_from_slice(&(units.len() as u32).to_le_bytes());
    for unit in units {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

/// `BrtBundleSh`：可见性、工作表 ID、关系 ID、名称。
fn bundle_sh(visible: u32, id: u32, rid: &str, name: &str) -> Vec<u8> {
    let units: Vec<u16> = rid.encode_utf16().collect();
    let mut payload = Vec::new();
    payload.extend_from_slice(&visible.to_le_bytes());
    payload.extend_from_slice(&id.to_le_bytes());
    payload.extend_from_slice(&(units.len() as u32).to_le_bytes());
    for unit in units {
        payload.extend_from_slice(&unit.to_le_bytes());
    }
    payload.extend_from_slice(&wide(name));
    payload
}

fn cell_st(column: u32, text: &str) -> (u16, Vec<u8>) {
    let mut payload = Vec::new();
    payload.extend_from_slice(&column.to_le_bytes());
    payload.extend_from_slice(&0_u32.to_le_bytes());
    payload.extend_from_slice(&wide(text));
    (0x0006, payload)
}

fn cell_real(column: u32, value: f64) -> (u16, Vec<u8>) {
    let mut payload = Vec::new();
    payload.extend_from_slice(&column.to_le_bytes());
    payload.extend_from_slice(&0_u32.to_le_bytes());
    payload.extend_from_slice(&value.to_le_bytes());
    (0x0005, payload)
}

fn cell_bool(column: u32, value: bool) -> (u16, Vec<u8>) {
    let mut payload = Vec::new();
    payload.extend_from_slice(&column.to_le_bytes());
    payload.extend_from_slice(&0_u32.to_le_bytes());
    payload.push(u8::from(value));
    (0x0004, payload)
}

type XlsbCell = (u16, Vec<u8>);

fn xlsb_sheet(rows: &[(u32, Vec<XlsbCell>)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut dims = Vec::new();
    dims.extend_from_slice(&0_u32.to_le_bytes());
    dims.extend_from_slice(&(rows.len() as u32).to_le_bytes());
    dims.extend_from_slice(&0_u32.to_le_bytes());
    dims.extend_from_slice(&4_u32.to_le_bytes());
    record(&mut out, 0x0094, &dims); // BrtWsDim
    record(&mut out, 0x0091, &[]); // BrtBeginSheetData
    for (row, cells) in rows {
        record(&mut out, 0x0000, &row.to_le_bytes()); // BrtRowHdr
        for (kind, payload) in cells {
            record(&mut out, *kind, payload);
        }
    }
    record(&mut out, 0x0092, &[]); // BrtEndSheetData
    out
}

/// 最小的 xlsb：两张工作表（第二张隐藏），字符串、数值、布尔各一个单元格。
fn xlsb_sample() -> Vec<u8> {
    let mut workbook = Vec::new();
    record(&mut workbook, 0x009C, &bundle_sh(0, 1, "rId1", "数据"));
    record(&mut workbook, 0x009C, &bundle_sh(1, 2, "rId2", "隐藏"));
    record(&mut workbook, 0x0090, &[]); // BrtEndBundleShs
    record(&mut workbook, 0x009D, &[]); // BrtBeginNames：工作簿清单到此结束

    let sheet1 = xlsb_sheet(&[
        (0, vec![cell_st(0, "名称"), cell_real(1, 42.0)]),
        (1, vec![cell_bool(0, true)]),
    ]);
    let sheet2 = xlsb_sheet(&[(0, vec![cell_st(0, "秘密")])]);

    let mut entries = Vec::new();
    part(&mut entries, "xl/workbook.bin", &workbook);
    part(
        &mut entries,
        "xl/_rels/workbook.bin.rels",
        &rels(&[
            ("rId1", "worksheet", "worksheets/sheet1.bin", false),
            ("rId2", "worksheet", "worksheets/sheet2.bin", false),
        ]),
    );
    part(&mut entries, "xl/worksheets/sheet1.bin", &sheet1);
    part(&mut entries, "xl/worksheets/sheet2.bin", &sheet2);
    zip_of(&entries)
}

// ods 样本 ------------------------------------------------------------------

const ODS_MIMETYPE: &str = "application/vnd.oasis.opendocument.spreadsheet";

fn ods_sample() -> Vec<u8> {
    let mut entries = Vec::new();
    // mimetype 必须是第一个条目且不压缩
    part(&mut entries, "mimetype", ODS_MIMETYPE.as_bytes());
    part(
        &mut entries,
        "META-INF/manifest.xml",
        r#"<?xml version="1.0"?><manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0"><manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.spreadsheet"/></manifest:manifest>"#.as_bytes(),
    );
    part(
        &mut entries,
        "content.xml",
        r#"<?xml version="1.0"?><office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:xlink="http://www.w3.org/1999/xlink"><office:automatic-styles><style:style style:name="ta1" style:family="table"><style:table-properties table:display="true"/></style:style><style:style style:name="ta2" style:family="table"><style:table-properties table:display="false"/></style:style></office:automatic-styles><office:body><office:spreadsheet><table:table table:name="表一" table:style-name="ta1"><table:table-column table:number-columns-repeated="2" table:visibility="collapse"/><table:table-row table:visibility="collapse"><table:table-cell office:value-type="string"><text:p>隐藏行</text:p></table:table-cell><table:table-cell office:value-type="float" office:value="7"/></table:table-row><table:table-row><table:table-cell office:value-type="string"><text:p>可见</text:p><office:annotation><dc:creator>王五</dc:creator><text:p>批注内容</text:p></office:annotation></table:table-cell><table:table-cell table:formula="of:='file:///tmp/ext.ods'#$Sheet1.A1" office:value-type="float" office:value="42"/><table:table-cell office:value-type="string"><text:p>链接</text:p><text:a xlink:href="https://example.com/ods">外链</text:a></table:table-cell></table:table-row></table:table><table:table table:name="隐藏表" table:style-name="ta2"><table:table-row><table:table-cell office:value-type="string"><text:p>秘密</text:p></table:table-cell></table:table-row></table:table></office:spreadsheet></office:body></office:document-content>"#.as_bytes(),
    );
    part(
        &mut entries,
        "meta.xml",
        r#"<?xml version="1.0"?><office:document-meta xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:meta="urn:oasis:names:tc:opendocument:xmlns:meta:1.0" xmlns:dc="http://purl.org/dc/elements/1.1/"><office:meta><meta:initial-creator>张三</meta:initial-creator><dc:creator>李四</dc:creator><dc:title>ODS 标题</dc:title><meta:creation-date>2026-01-01T00:00:00</meta:creation-date><dc:date>2026-01-02T00:00:00</dc:date></office:meta></office:document-meta>"#.as_bytes(),
    );
    part(
        &mut entries,
        "Pictures/pic.png",
        b"\x89PNG\r\n\x1a\nPICTURE",
    );
    part(&mut entries, "Object 1/obj.bin", b"EMBEDDED");
    zip_of(&entries)
}

// ---------------------------------------------------------------------------
// 断言辅助
// ---------------------------------------------------------------------------

/// `(sheet, row, column, text, hidden)` 的全部单元格。
fn cells(run: &Run) -> Vec<(String, u32, u32, String, Option<HiddenReason>)> {
    run.blocks
        .iter()
        .filter_map(|block| match &block.kind {
            BlockKind::TableCell { row, column, .. } => Some((
                block.locator.sheet.clone().unwrap_or_default(),
                *row,
                *column,
                block.text.clone(),
                block.hidden,
            )),
            _ => None,
        })
        .collect()
}

fn cell_at<'a>(run: &'a Run, sheet: &str, row: u32, column: u32) -> Option<&'a WireBlock> {
    run.blocks.iter().find(|block| {
        matches!(&block.kind, BlockKind::TableCell { row: r, column: c, .. } if *r == row && *c == column)
            && block.locator.sheet.as_deref() == Some(sheet)
    })
}

/// `(sheet, rows, columns, hidden)` 的全部表格。
fn tables(run: &Run) -> Vec<(String, u32, u32, Option<HiddenReason>)> {
    run.blocks
        .iter()
        .filter_map(|block| match &block.kind {
            BlockKind::Table { rows, columns } => Some((
                block.locator.sheet.clone().unwrap_or_default(),
                *rows,
                *columns,
                block.hidden,
            )),
            _ => None,
        })
        .collect()
}

fn metadata(run: &Run, name: &str) -> Option<String> {
    run.blocks
        .iter()
        .find(|block| matches!(&block.kind, BlockKind::Metadata { name: n } if n == name))
        .map(|block| block.text.clone())
}

fn key_value(run: &Run, key: &str) -> Option<String> {
    run.blocks
        .iter()
        .find(|block| matches!(&block.kind, BlockKind::KeyValue { key: k } if k == key))
        .map(|block| block.text.clone())
}

fn kinds(run: &Run) -> Vec<&'static str> {
    run.blocks
        .iter()
        .map(|block| match &block.kind {
            BlockKind::Table { .. } => "table",
            BlockKind::TableCell { .. } => "cell",
            BlockKind::Metadata { .. } => "metadata",
            BlockKind::KeyValue { .. } => "key_value",
            BlockKind::Comment { .. } => "comment",
            BlockKind::Code { .. } => "code",
            BlockKind::Member { .. } => "member",
            _ => "other",
        })
        .collect()
}

fn targets(run: &Run) -> Vec<&str> {
    run.external.iter().map(|r| r.target.as_str()).collect()
}

// ---------------------------------------------------------------------------
// 纯函数
// ---------------------------------------------------------------------------

// REQ: PRS-004
#[test]
fn prs_004_a1_names_rows_and_columns_from_zero() {
    assert_eq!(a1(0, 0), "A1");
    assert_eq!(a1(0, 25), "Z1");
    assert_eq!(a1(0, 26), "AA1");
    assert_eq!(a1(9, 701), "ZZ10");
    assert_eq!(a1(9, 702), "AAA10");
}

// REQ: PRS-005
#[test]
fn prs_005_formula_targets_record_external_workbooks_urls_and_unc() {
    assert_eq!(formula_targets("[1]Sheet1!A1"), vec!["[1]"]);
    assert_eq!(
        formula_targets("'C:\\资料\\[x.xlsx]Sheet1'!A1"),
        vec!["C:\\资料\\[x.xlsx]Sheet1"]
    );
    assert_eq!(
        formula_targets("HYPERLINK(\"https://example.com/a\",\"x\")"),
        vec!["https://example.com/a"]
    );
    // ODF 的内部引用不是外部引用；外部文件地址是
    assert_eq!(formula_targets("[.Sheet1.A1]"), Vec::<&str>::new());
    assert_eq!(
        formula_targets("'file:///tmp/x.ods'#$Sheet1.A1"),
        vec!["file:///tmp/x.ods"]
    );
    // 去重
    assert_eq!(
        formula_targets("[1]+[1]+'\\\\srv\\share\\a.xlsx'"),
        vec!["[1]", "\\\\srv\\share\\a.xlsx"]
    );
}

// ---------------------------------------------------------------------------
// xlsx
// ---------------------------------------------------------------------------

// REQ: PRS-003
#[test]
fn prs_003_xlsx_one_table_per_sheet_with_a1_cells_and_display_values() {
    let sample = xlsx_sample();
    let run = run_workbook(&sample, WorkbookFormat::Ooxml);
    assert_eq!(run.outcome.status, DoneStatus::Ok);
    assert!(
        !run.outcome.quality.contains(&QualityFlag::PartialFailure),
        "{:?}",
        run.outcome.quality
    );
    // 三张工作表各一个 table；隐藏与深度隐藏带 hidden
    let tables = tables(&run);
    assert_eq!(tables.len(), 3, "{tables:?}");
    assert_eq!(tables[0], ("数据".into(), 0, 0, None));
    assert_eq!(tables[1].0, "隐藏");
    assert_eq!(tables[1].3, Some(HiddenReason::Sheet));
    assert_eq!(tables[2].0, "深度");
    assert_eq!(tables[2].3, Some(HiddenReason::VeryHiddenSheet));
    // 单元格：数值、日期以外的类型按 calamine 的文本；空单元格不产出
    let cells = cells(&run);
    assert_eq!(
        cell_at(&run, "数据", 0, 0).map(|b| b.text.as_str()),
        Some("名称")
    );
    assert_eq!(
        cell_at(&run, "数据", 0, 1).map(|b| b.text.as_str()),
        Some("42")
    );
    assert_eq!(
        cell_at(&run, "数据", 0, 2).map(|b| b.text.as_str()),
        Some("3.5")
    );
    assert_eq!(
        cell_at(&run, "数据", 0, 3).map(|b| b.text.as_str()),
        Some("true")
    );
    // 公式取缓存值，公式文本本身不输出
    assert_eq!(
        cell_at(&run, "数据", 1, 1).map(|b| b.text.as_str()),
        Some("7")
    );
    assert!(!cells.iter().any(|(_, _, _, text, _)| text.contains("[1]")));
    // 错误值
    assert_eq!(
        cell_at(&run, "数据", 2, 0).map(|b| b.text.as_str()),
        Some("#DIV/0!")
    );
    assert!(cell_at(&run, "数据", 2, 1).is_none(), "空单元格不产出");
    // 定位：A1 表示法与 row / column
    let a1_cell = cell_at(&run, "数据", 0, 0).expect("A1");
    assert_eq!(a1_cell.locator.cell.as_deref(), Some("A1"));
    let c3 = cell_at(&run, "数据", 2, 2).expect("C3");
    assert_eq!(c3.locator.cell.as_deref(), Some("C3"));
    // 每个单元格的 parent 指向本表的 table 块
    let table_index = run
        .blocks
        .iter()
        .position(|b| {
            matches!(&b.kind, BlockKind::Table { .. }) && b.locator.sheet.as_deref() == Some("数据")
        })
        .expect("table");
    for (index, block) in run.blocks.iter().enumerate() {
        if matches!(&block.kind, BlockKind::TableCell { .. })
            && block.locator.sheet.as_deref() == Some("数据")
        {
            assert_eq!(block.parent, Some(table_index as u32), "块 {index}");
        }
    }
}

// REQ: PRS-004
#[test]
fn prs_004_hidden_sheets_rows_columns_comments_properties_and_defined_names() {
    let sample = xlsx_sample();
    let run = run_workbook(&sample, WorkbookFormat::Ooxml);
    // 工作表清单是 metadata：隐藏 / 深度隐藏的带 hidden
    let sheet_meta: Vec<&WireBlock> = run
        .blocks
        .iter()
        .filter(|block| matches!(&block.kind, BlockKind::Metadata { name } if name == "sheet"))
        .collect();
    assert_eq!(sheet_meta.len(), 3);
    assert_eq!(sheet_meta[0].text, "数据");
    assert_eq!(sheet_meta[0].hidden, None);
    assert_eq!(sheet_meta[1].text, "隐藏");
    assert_eq!(sheet_meta[1].hidden, Some(HiddenReason::Sheet));
    assert_eq!(sheet_meta[2].text, "深度");
    assert_eq!(sheet_meta[2].hidden, Some(HiddenReason::VeryHiddenSheet));
    // 隐藏行优先于隐藏列
    assert_eq!(
        cell_at(&run, "数据", 1, 0).map(|b| b.hidden),
        Some(Some(HiddenReason::Row))
    );
    assert_eq!(
        cell_at(&run, "数据", 1, 1).map(|b| b.hidden),
        Some(Some(HiddenReason::Row))
    );
    // 第 0 行的 B 列隐藏
    assert_eq!(
        cell_at(&run, "数据", 0, 1).map(|b| b.hidden),
        Some(Some(HiddenReason::Column))
    );
    // 隐藏工作表的单元格带工作表原因
    assert_eq!(
        cell_at(&run, "隐藏", 0, 0).map(|b| b.hidden),
        Some(Some(HiddenReason::Sheet))
    );
    // 批注：作者进属性，定位带 sheet / cell
    let comments: Vec<&WireBlock> = run
        .blocks
        .iter()
        .filter(|block| matches!(block.kind, BlockKind::Comment { .. }))
        .collect();
    assert_eq!(comments.len(), 2, "{:?}", kinds(&run));
    assert_eq!(comments[0].text, "注意这一项");
    assert_eq!(comments[0].locator.cell.as_deref(), Some("A1"));
    assert_eq!(comments[0].locator.sheet.as_deref(), Some("数据"));
    match &comments[0].kind {
        BlockKind::Comment { author } => assert_eq!(author.as_deref(), Some("张三")),
        _ => unreachable!(),
    }
    assert_eq!(comments[1].text, "第二处");
    // 文档属性
    assert_eq!(metadata(&run, "author").as_deref(), Some("张三"));
    assert_eq!(metadata(&run, "last_modified_by").as_deref(), Some("李四"));
    assert_eq!(metadata(&run, "company").as_deref(), Some("安全服务"));
    assert_eq!(metadata(&run, "title").as_deref(), Some("风险清单"));
    assert_eq!(metadata(&run, "subject").as_deref(), Some("检查"));
    assert_eq!(metadata(&run, "keywords").as_deref(), Some("客户,风险"));
    assert_eq!(
        metadata(&run, "created").as_deref(),
        Some("2026-01-02T03:04:05Z")
    );
    assert_eq!(
        metadata(&run, "modified").as_deref(),
        Some("2026-02-03T04:05:06Z")
    );
    // 定义的名称（含 hidden="1" 的）
    assert_eq!(
        key_value(&run, "defined_name.税率").as_deref(),
        Some("数据!$B$1")
    );
    assert_eq!(
        key_value(&run, "defined_name.内部").as_deref(),
        Some("数据!$A$1")
    );
    // 保护标志只是元数据，照常解析
    assert_eq!(metadata(&run, "write_protection").as_deref(), Some("true"));
    assert_eq!(
        metadata(&run, "worksheet_protection").as_deref(),
        Some("true")
    );
    assert_eq!(metadata(&run, "has_macros").as_deref(), Some("false"));
}

// REQ: PRS-004
#[test]
fn prs_004_macro_part_sets_the_flag_and_unreadable_vba_is_a_partial_failure() {
    let run = run_workbook(&xlsx_with_macro_part(), WorkbookFormat::Ooxml);
    assert_eq!(run.outcome.status, DoneStatus::Ok);
    assert_eq!(metadata(&run, "has_macros").as_deref(), Some("true"));
    // 伪造的 vbaProject.bin 读不出模块：内容照常，标 partial_failure
    assert!(run.outcome.quality.contains(&QualityFlag::PartialFailure));
    assert!(!kinds(&run).contains(&"code"));
}

/// 切片 6（ADR-0037 D78 第 2 点）：锚定在工作表上的图片在那张表后面有一个 `image` 占位块，定位带表名与左上角单元格，
/// `child_sha256` 指向回传的图片子文件；子文件被预算略去时占位块仍在、没有 `child_sha256`。
// REQ: PRS-010
#[test]
fn prs_010_anchored_image_gets_a_placeholder_block_pointing_at_the_child() {
    use sha2::Digest as _;
    let sample = xlsx_sample();
    let run = run_with_limit(&sample, WorkbookFormat::Ooxml, &limits(), 100);
    let images: Vec<&WireBlock> = run
        .blocks
        .iter()
        .filter(|block| matches!(block.kind, BlockKind::Image { .. }))
        .collect();
    assert_eq!(images.len(), 1, "{:?}", kinds(&run));
    let image = images[0];
    assert_eq!(image.locator.sheet.as_deref(), Some("数据"));
    assert_eq!(image.locator.cell.as_deref(), Some("C5"));
    let expected: [u8; 32] = sha2::Sha256::digest(b"\x89PNG\r\n\x1a\nIMAGE").into();
    let expected: String = expected.iter().map(|b| format!("{b:02x}")).collect();
    match &image.kind {
        BlockKind::Image {
            child_sha256, ocr, ..
        } => {
            assert_eq!(child_sha256.as_deref(), Some(expected.as_str()));
            assert!(ocr.is_none(), "占位块不带 OCR 状态");
        }
        _ => unreachable!(),
    }
    // 占位块在“数据”表的单元格之后、下一张表之前
    let position =
        |predicate: &dyn Fn(&WireBlock) -> bool| run.blocks.iter().position(predicate).expect("块");
    let image_at = position(&|block| matches!(block.kind, BlockKind::Image { .. }));
    let next_table = position(&|block| {
        matches!(block.kind, BlockKind::Table { .. })
            && block.locator.sheet.as_deref() == Some("隐藏")
    });
    assert!(image_at < next_table);
    // 预算只够一个子文件：图片没有回传，占位块仍在、不指向子文件
    let run = run_with_limit(&sample, WorkbookFormat::Ooxml, &limits(), 1);
    let image = run
        .blocks
        .iter()
        .find(|block| matches!(block.kind, BlockKind::Image { .. }))
        .expect("占位块");
    assert!(matches!(
        &image.kind,
        BlockKind::Image {
            child_sha256: None,
            ..
        }
    ));
}

// REQ: ING-009
#[test]
fn ing_009_embedded_objects_and_images_are_children_with_member_blocks() {
    let sample = xlsx_sample();
    let run = run_with_limit(&sample, WorkbookFormat::Ooxml, &limits(), 100);
    assert_eq!(run.children.sent(), 2, "{:?}", run.children.items.len());
    let names: Vec<&str> = run
        .children
        .items
        .iter()
        .map(|(spec, _)| spec.name.as_str())
        .collect();
    assert_eq!(
        names,
        ["xl/embeddings/oleObject1.bin", "xl/media/image1.png"]
    );
    assert_eq!(
        run.children.items[0].0.relation,
        clairmap_contracts::ir::ChildRelation::EmbeddedObject
    );
    assert_eq!(
        run.children.items[1].0.relation,
        clairmap_contracts::ir::ChildRelation::EmbeddedImage
    );
    assert_eq!(run.children.items[0].1, b"OLE-OBJECT");
    // 每个条目一个 member 块（内容被预算略去时也列名）
    let members: Vec<&WireBlock> = run
        .blocks
        .iter()
        .filter(|block| matches!(block.kind, BlockKind::Member { .. }))
        .collect();
    assert_eq!(members.len(), 2);
    assert_eq!(members[0].text, "xl/embeddings/oleObject1.bin");
    assert_eq!(
        members[0].locator.member.as_deref(),
        Some("xl/embeddings/oleObject1.bin")
    );
    match &members[0].kind {
        BlockKind::Member { entry, size, .. } => {
            assert_eq!(*entry, MemberEntry::File);
            assert_eq!(*size, Some(10));
        }
        _ => unreachable!(),
    }
    // 预算不够：第二个子文件不发送，但 member 块仍列出
    let run = run_with_limit(&sample, WorkbookFormat::Ooxml, &limits(), 1);
    assert_eq!(run.children.sent(), 1);
    assert_eq!(run.children.omitted(), 1);
    assert_eq!(
        run.blocks
            .iter()
            .filter(|block| matches!(block.kind, BlockKind::Member { .. }))
            .count(),
        2
    );
}

// REQ: PRS-005
#[test]
fn prs_005_hyperlinks_external_links_connections_and_formula_refs_are_recorded_only() {
    let sample = xlsx_sample();
    let run = run_workbook(&sample, WorkbookFormat::Ooxml);
    let targets = targets(&run);
    assert!(targets.contains(&"https://example.com/报表"), "{targets:?}");
    assert!(
        targets.contains(&"\\\\srv\\share\\文件.xlsx"),
        "{targets:?}"
    );
    assert!(targets.contains(&"file:///C:/share/源.xlsx"), "{targets:?}");
    assert!(targets.contains(&"http://bi.example.com/x"), "{targets:?}");
    assert!(targets.contains(&"srv01"), "{targets:?}");
    assert!(targets.contains(&"[1]"), "公式里的外部工作簿：{targets:?}");
    // 引用只记录目标，不指向块（PRS-005 只要求记录）
    assert!(run.external.iter().all(|r| r.block.is_none()));
    // 连接串作为 key_value 文本输出
    assert_eq!(
        key_value(&run, "connections[0].@name").as_deref(),
        Some("ERP")
    );
    assert_eq!(
        key_value(&run, "connections[0].dbPr.@connection").as_deref(),
        Some("Data Source=srv01;Initial Catalog=erp;")
    );
    assert_eq!(
        key_value(&run, "connections[0].webPr.@url").as_deref(),
        Some("http://bi.example.com/x")
    );
    // 没有访问任何外部资源：外部引用的条数进 done.stats
    assert_eq!(run.outcome.stats.external_refs as usize, run.external.len());
}

// REQ: SBX-005
#[test]
fn sbx_005_block_limit_truncates_workbook_emission_and_reports_omissions() {
    let sample = xlsx_sample();
    let mut task_limits = limits();
    task_limits.max_blocks = 5;
    let run = run_with_limit(&sample, WorkbookFormat::Ooxml, &task_limits, 100);
    assert_eq!(run.outcome.status, DoneStatus::Ok);
    assert!(run.outcome.quality.contains(&QualityFlag::Truncated));
    assert_eq!(run.blocks.len(), 5);
    assert!(
        run.summary.stats.omitted_blocks > 0,
        "{:?}",
        run.summary.stats
    );
    assert_eq!(run.outcome.stats.blocks as usize, run.blocks.len());
}

// REQ: PRS-004
#[test]
fn prs_004_zip_part_bomb_is_skipped_and_flagged() {
    let sample = xlsx_with_bomb_comment_part();
    let run = run_workbook(&sample, WorkbookFormat::Ooxml);
    assert_eq!(run.outcome.status, DoneStatus::Ok);
    assert!(
        run.outcome.quality.contains(&QualityFlag::PartialFailure),
        "{:?}",
        run.outcome.quality
    );
    assert!(run.outcome.quality.contains(&QualityFlag::Truncated));
    // 批注部件被跳过，单元格照常
    assert!(!kinds(&run).contains(&"comment"));
    assert_eq!(
        cell_at(&run, "表", 0, 0).map(|b| b.text.as_str()),
        Some("表")
    );
}

// REQ: SBX-006
#[test]
fn sbx_006_malformed_workbooks_do_not_panic() {
    // 不是 ZIP
    let run = run_workbook(b"this is not a zip file", WorkbookFormat::Ooxml);
    assert_eq!(run.outcome.status, DoneStatus::Failed);
    assert!(run.blocks.is_empty());
    // ZIP 里缺 _rels/.rels：calamine 打不开
    let mut entries = Vec::new();
    part(&mut entries, "xl/workbook.xml", b"<workbook/>");
    let run = run_workbook(&zip_of(&entries), WorkbookFormat::Ooxml);
    assert_eq!(run.outcome.status, DoneStatus::Failed);
    // 工作表 XML 在读取时坏掉：表头已发，标 partial_failure
    let mut entries = Vec::new();
    part(
        &mut entries,
        "_rels/.rels",
        &rels(&[(
            "rId1",
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument",
            "xl/workbook.xml",
            false,
        )]),
    );
    part(
        &mut entries,
        "xl/workbook.xml",
        r#"<?xml version="1.0"?><workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="表" sheetId="1" r:id="rId1"/></sheets></workbook>"#.as_bytes(),
    );
    part(
        &mut entries,
        "xl/_rels/workbook.xml.rels",
        &rels(&[("rId1", "worksheet", "worksheets/sheet1.xml", false)]),
    );
    part(
        &mut entries,
        "xl/worksheets/sheet1.xml",
        b"<?xml version=\"1.0\"?><worksheet><sheetData><row r=\"1\"><c r=\"A1\"",
    );
    let run = run_workbook(&zip_of(&entries), WorkbookFormat::Ooxml);
    assert_eq!(run.outcome.status, DoneStatus::Ok);
    assert!(run.outcome.quality.contains(&QualityFlag::PartialFailure));
    // OLE 分支的畸形输入
    let run = run_workbook(b"not an OLE file either", WorkbookFormat::Ole);
    assert_eq!(run.outcome.status, DoneStatus::Failed);
}

// ---------------------------------------------------------------------------
// xlsb
// ---------------------------------------------------------------------------

// REQ: PRS-003
#[test]
fn prs_003_xlsb_streams_cells_and_reports_hidden_sheets() {
    let sample = xlsb_sample();
    let run = run_workbook(&sample, WorkbookFormat::Ooxml);
    assert_eq!(
        run.outcome.status,
        DoneStatus::Ok,
        "{:?}",
        run.outcome.quality
    );
    let tables = tables(&run);
    assert_eq!(tables.len(), 2, "{tables:?}");
    assert_eq!(tables[0], ("数据".into(), 0, 0, None));
    assert_eq!(tables[1], ("隐藏".into(), 0, 0, Some(HiddenReason::Sheet)));
    assert_eq!(metadata(&run, "sheet").as_deref(), Some("数据"));
    assert_eq!(
        cell_at(&run, "数据", 0, 0).map(|b| b.text.as_str()),
        Some("名称")
    );
    assert_eq!(
        cell_at(&run, "数据", 0, 1).map(|b| b.text.as_str()),
        Some("42")
    );
    assert_eq!(
        cell_at(&run, "数据", 1, 0).map(|b| b.text.as_str()),
        Some("true")
    );
    assert_eq!(
        cell_at(&run, "隐藏", 0, 0).map(|b| b.text.as_str()),
        Some("秘密")
    );
    assert_eq!(
        cell_at(&run, "隐藏", 0, 0).map(|b| b.hidden),
        Some(Some(HiddenReason::Sheet))
    );
}

// ---------------------------------------------------------------------------
// ods
// ---------------------------------------------------------------------------

// REQ: ING-009
#[test]
fn ing_009_ods_cells_hidden_content_comments_pictures_and_embedded_objects() {
    let sample = ods_sample();
    let run = run_workbook(&sample, WorkbookFormat::Odf);
    assert_eq!(
        run.outcome.status,
        DoneStatus::Ok,
        "{:?}",
        run.outcome.quality
    );
    // 隐藏工作表由 calamine 的样式属性识别
    let tables = tables(&run);
    assert_eq!(tables.len(), 2, "{tables:?}");
    assert_eq!(tables[0].0, "表一");
    assert_eq!(tables[0].3, None);
    assert_eq!(tables[1].0, "隐藏表");
    assert_eq!(tables[1].3, Some(HiddenReason::Sheet));
    // 可见性：隐藏行优先于隐藏列
    assert_eq!(
        cell_at(&run, "表一", 0, 0).map(|b| b.hidden),
        Some(Some(HiddenReason::Row))
    );
    assert_eq!(
        cell_at(&run, "表一", 1, 0).map(|b| b.hidden),
        Some(Some(HiddenReason::Column))
    );
    assert_eq!(cell_at(&run, "表一", 1, 2).map(|b| b.hidden), Some(None));
    assert_eq!(
        cell_at(&run, "表一", 1, 2).map(|b| b.text.as_str()),
        Some("链接外链")
    );
    assert_eq!(
        cell_at(&run, "隐藏表", 0, 0).map(|b| b.hidden),
        Some(Some(HiddenReason::Sheet))
    );
    // 批注：作者与文字
    let comments: Vec<&WireBlock> = run
        .blocks
        .iter()
        .filter(|block| matches!(block.kind, BlockKind::Comment { .. }))
        .collect();
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0].text, "批注内容");
    assert_eq!(comments[0].locator.sheet.as_deref(), Some("表一"));
    assert_eq!(comments[0].locator.cell.as_deref(), Some("A2"));
    match &comments[0].kind {
        BlockKind::Comment { author } => assert_eq!(author.as_deref(), Some("王五")),
        _ => unreachable!(),
    }
    // 文档属性：ODF 的 initial-creator / dc:creator 分别映射到作者与最后修改人
    assert_eq!(metadata(&run, "author").as_deref(), Some("张三"));
    assert_eq!(metadata(&run, "last_modified_by").as_deref(), Some("李四"));
    assert_eq!(metadata(&run, "title").as_deref(), Some("ODS 标题"));
    // 嵌入图片与对象
    let names: Vec<&str> = run
        .children
        .items
        .iter()
        .map(|(spec, _)| spec.name.as_str())
        .collect();
    assert_eq!(names, ["Pictures/pic.png", "Object 1/obj.bin"]);
    assert_eq!(
        run.children.items[1].0.relation,
        clairmap_contracts::ir::ChildRelation::EmbeddedObject
    );
    // 外部引用：text:a 与公式里的 file:///
    let targets = targets(&run);
    assert!(targets.contains(&"https://example.com/ods"), "{targets:?}");
    assert!(targets.contains(&"file:///tmp/ext.ods"), "{targets:?}");
}

// REQ: SBX-005
#[test]
fn sbx_005_ods_sheet_over_the_memory_budget_is_skipped() {
    // 129 行 × 16,384 列（calamine 的列上限）= 2,113,536 个单元格：估算超过 64 MiB 时跳过该表
    let mut entries = Vec::new();
    part(&mut entries, "mimetype", ODS_MIMETYPE.as_bytes());
    part(
        &mut entries,
        "META-INF/manifest.xml",
        r#"<?xml version="1.0"?><manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0"><manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.spreadsheet"/></manifest:manifest>"#.as_bytes(),
    );
    let row = "<table:table-row><table:table-cell table:number-columns-repeated=\"16384\" office:value-type=\"float\" office:value=\"1\"/></table:table-row>";
    let mut rows = String::new();
    for _ in 0..129 {
        rows.push_str(row);
    }
    let content = format!(
        "<?xml version=\"1.0\"?><office:document-content xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" xmlns:table=\"urn:oasis:names:tc:opendocument:xmlns:table:1.0\" xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\"><office:body><office:spreadsheet><table:table table:name=\"大表\">{rows}</table:table></office:spreadsheet></office:body></office:document-content>"
    );
    part(&mut entries, "content.xml", content.as_bytes());
    let run = run_workbook(&zip_of(&entries), WorkbookFormat::Odf);
    assert_eq!(run.outcome.status, DoneStatus::Ok);
    // 工作表超过预算：没有 table / 单元格，标 truncated
    assert!(!kinds(&run).contains(&"table"));
    assert!(run.outcome.quality.contains(&QualityFlag::Truncated));
    assert!(run.outcome.stats.omitted_bytes > 0);
}
