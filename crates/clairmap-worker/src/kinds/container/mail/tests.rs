//! `clairmap.mail` 的测试：多部分 eml、GBK 头与附件名、quoted-printable、mht、最小 msg、畸形与截断输入。
//! 样本全部在测试代码里生成（ADR-0036 D69 第 1 点），不含真实邮件。

use std::io::Read;

use clairmap_contracts::ir::{
    BlockKind, ChildRelation, ExternalRefKind, NameEncoding, QualityFlag,
};
use clairmap_contracts::worker::{
    DoneStats, FrameKind, IrRefs, Task, TaskKind, TaskLimits, WireBlock, WireExternalRef,
};
use sha2::{Digest, Sha256};

use crate::emit::IrEmitter;
use crate::emit::tests::{MemorySink, decode_blocks, limits};
use crate::frame::ConnError;
use crate::input::{hex, sha256_hex};
use crate::kinds::container::ParserContext;
use crate::kinds::container::emit::{ChildOutcome, ChildSent, ChildSink, ChildSpec, base64};
use crate::kinds::container::input::{BlockSource, InputError, SeekableInput};
use crate::kinds::container::passwords::Candidates;
use crate::kinds::text::blocks::BlockEmitter;

use super::{MailFormat, Outcome};

/// 一次解析的全部产出。
struct Run {
    outcome: Outcome,
    blocks: Vec<WireBlock>,
    children: MockChildren,
    refs: Vec<WireExternalRef>,
}

fn task_for(input: &[u8]) -> Task {
    Task {
        ocr: None,
        task_id: "01900000-0000-7000-8000-000000000000".into(),
        task_kind: TaskKind::Parse,
        input_len: input.len() as u64,
        input_sha256: sha256_hex(input),
        format_hint: None,
        read_block: 4096,
        limits: limits(),
        passwords: None,
        yara: None,
    }
}

fn run(input: &[u8], format: MailFormat) -> Run {
    let task = task_for(input);
    let mut source = SeekableInput::new(
        MemorySource {
            data: input.to_vec(),
        },
        input.len() as u64,
        4096,
        1 << 20,
    );
    let mut sink = MemorySink {
        max_frame: task.limits.max_frame as usize,
        ..MemorySink::default()
    };
    let mut emitter = IrEmitter::new(&task.limits);
    let mut children = MockChildren::new(&task.limits);
    let outcome = {
        let mut blocks = BlockEmitter::new(&mut emitter);
        let context = ParserContext {
            task: &task,
            passwords: Candidates::new(&task),
        };
        super::parse(
            &mut source,
            format,
            &mut blocks,
            &mut sink,
            &mut children,
            &context,
        )
        .expect("parse")
    };
    emitter.finish(&mut sink).expect("finish");
    let blocks = decode_blocks(&sink.frames);
    let mut refs = Vec::new();
    for (kind, payload) in &sink.frames {
        if *kind == FrameKind::IrRefs {
            let batch: IrRefs = serde_json::from_slice(payload).expect("ir-refs");
            assert!(batch.children.is_empty(), "子文件引用由调用方发");
            refs.extend(batch.external_refs);
        }
    }
    Run {
        outcome,
        blocks,
        children,
        refs,
    }
}

fn texts(blocks: &[WireBlock]) -> Vec<&str> {
    blocks.iter().map(|block| block.text.as_str()).collect()
}

fn metadata(blocks: &[WireBlock], name: &str) -> Option<String> {
    blocks.iter().find_map(|block| match &block.kind {
        BlockKind::Metadata { name: found } if found.as_str() == name => Some(block.text.clone()),
        _ => None,
    })
}

fn all_metadata(blocks: &[WireBlock], name: &str) -> Vec<String> {
    blocks
        .iter()
        .filter_map(|block| match &block.kind {
            BlockKind::Metadata { name: found } if found.as_str() == name => {
                Some(block.text.clone())
            }
            _ => None,
        })
        .collect()
}

fn has_text(blocks: &[WireBlock], needle: &str) -> bool {
    blocks.iter().any(|block| block.text.contains(needle))
}

fn child_names(children: &MockChildren) -> Vec<&str> {
    children
        .sent
        .iter()
        .map(|child| child.name.as_str())
        .collect()
}

// ---------------------------------------------------------------------------------------------
// 测试替身：内存输入与子文件去处
// ---------------------------------------------------------------------------------------------

struct MemorySource {
    data: Vec<u8>,
}

impl BlockSource for MemorySource {
    fn fetch(&mut self, offset: u64, len: u32) -> Result<Vec<u8>, InputError> {
        let start = offset as usize;
        let end = start + len as usize;
        if end > self.data.len() {
            return Err(InputError::Broken);
        }
        Ok(self.data[start..end].to_vec())
    }
}

struct SentChild {
    name: String,
    name_raw: Option<Vec<u8>>,
    name_encoding: Option<NameEncoding>,
    relation: ChildRelation,
    bytes: Vec<u8>,
}

struct MockChildren {
    max_children: u32,
    max_child_bytes: u64,
    sent: Vec<SentChild>,
    refs: Vec<clairmap_contracts::ir::ChildRef>,
    bytes: u64,
    omitted: u32,
}

impl MockChildren {
    fn new(limits: &TaskLimits) -> Self {
        Self {
            max_children: limits.max_children,
            max_child_bytes: limits.max_child_bytes,
            sent: Vec::new(),
            refs: Vec::new(),
            bytes: 0,
            omitted: 0,
        }
    }

    fn can_reserve(&self, size: u64) -> bool {
        (self.sent.len() as u32) < self.max_children
            && self.bytes.saturating_add(size) <= self.max_child_bytes
    }
}

impl ChildSink for MockChildren {
    fn reserve(&mut self, size: u64) -> bool {
        self.can_reserve(size)
    }

    fn emit(&mut self, spec: ChildSpec, data: &mut dyn Read) -> Result<ChildOutcome, ConnError> {
        if !self.can_reserve(spec.size) {
            self.omitted += 1;
            return Ok(ChildOutcome::Omitted { bytes: spec.size });
        }
        let mut buffer = Vec::new();
        data.read_to_end(&mut buffer)
            .map_err(|_| ConnError::Broken)?;
        if buffer.len() as u64 != spec.size {
            return Err(ConnError::Broken);
        }
        let digest: [u8; 32] = Sha256::digest(&buffer).into();
        let index = self.refs.len() as u32;
        self.refs.push(clairmap_contracts::ir::ChildRef {
            name: spec.name.clone(),
            sha256: hex(&digest),
            size: spec.size,
            relation: spec.relation,
            name_raw: spec.name_raw.as_deref().map(base64),
            name_encoding: spec.name_encoding,
            modified: spec.modified,
        });
        self.bytes = self.bytes.saturating_add(spec.size);
        self.sent.push(SentChild {
            name: spec.name,
            name_raw: spec.name_raw,
            name_encoding: spec.name_encoding,
            relation: spec.relation,
            bytes: buffer,
        });
        Ok(ChildOutcome::Sent(ChildSent {
            index,
            sha256: digest,
            size: spec.size,
        }))
    }

    fn refs(&self) -> Vec<clairmap_contracts::ir::ChildRef> {
        self.refs.clone()
    }

    fn sent(&self) -> u32 {
        self.sent.len() as u32
    }

    fn omitted(&self) -> u32 {
        self.omitted
    }

    fn omitted_bytes(&self) -> u64 {
        0
    }
}

// ---------------------------------------------------------------------------------------------
// 样本
// ---------------------------------------------------------------------------------------------

/// 多部分 eml：纯文本 + HTML + 附件 + 内嵌图片 + 嵌套邮件。
fn multipart_eml() -> Vec<u8> {
    br#"From: Alice <alice@example.invalid>
To: Bob <bob@example.invalid>
Cc: carol@example.invalid
Subject: Q3 report
Date: Tue, 02 Dec 2025 10:00:00 +0800
Message-ID: <id-1@example.invalid>
In-Reply-To: <id-0@example.invalid>
Return-Path: <bounce@example.invalid>
Received: from mx1.example.invalid by mx2.example.invalid; Tue, 02 Dec 2025 02:00:00 +0000
X-Originating-IP: [203.0.113.7]
X-Mailer: ExampleMail 1.0
MIME-Version: 1.0
Content-Type: multipart/mixed; boundary="outer"

--outer
Content-Type: multipart/alternative; boundary="alt"

--alt
Content-Type: text/plain; charset=utf-8
Content-Transfer-Encoding: quoted-printable

Hello=2C team.
Line two.

--alt
Content-Type: text/html; charset=utf-8

<html><body><h2>Q3 report</h2><p>See <a href="https://example.invalid/q3">the dashboard</a>.</p><script>var token="sk-1";</script></body></html>

--alt--
--outer
Content-Type: application/pdf; name="report.pdf"
Content-Disposition: attachment; filename="report.pdf"
Content-Transfer-Encoding: base64

JVBERi0xLjQK
--outer
Content-Type: image/png
Content-Disposition: inline
Content-ID: <logo@example.invalid>
Content-Transfer-Encoding: base64

iVBORw0KGgo=
--outer
Content-Type: message/rfc822
Content-Disposition: attachment; filename="forwarded.eml"

From: dave@example.invalid
To: bob@example.invalid
Subject: forwarded

Inner body.
--outer--
"#
    .to_vec()
}

/// GBK 主题（RFC 2047）与 GBK 附件名（RFC 2231 与 RFC 2047）。
fn gbk_eml() -> Vec<u8> {
    let mut message = br#"From: =?gb2312?B?1cXI/Q==?= <sender@example.invalid>
Subject: =?gb2312?B?sai45g==?=
MIME-Version: 1.0
Content-Type: multipart/mixed; boundary="b"

--b
Content-Type: text/plain; charset=gbk
Content-Transfer-Encoding: 8bit

"#
    .to_vec();
    message.extend_from_slice(&[0xB1, 0xA8, 0xB8, 0xE6]); // “报告”的 GBK 字节
    message.extend_from_slice(
        b"\r\n--b\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename*=gb2312''%B1%A8%B8%E6.txt\r\n\r\ndata\r\n--b\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=\"=?gb2312?B?sai45g==?=.pdf\"\r\n\r\nPDF\r\n--b--\r\n",
    );
    message
}

/// 最小 msg：根存储的属性流 + 一个按值附件；全部在测试里用 cfb 写出。
fn minimal_msg() -> Vec<u8> {
    use std::io::Cursor;

    let mut file = cfb::OpenOptions::new()
        .create_with(Cursor::new(Vec::new()))
        .expect("创建复合文档");
    let mut root = vec![0_u8; 32];
    let push = |header: &mut Vec<u8>, id: u16, ty: u16| {
        header.extend_from_slice(&((u32::from(id) << 16) | u32::from(ty)).to_le_bytes());
        header.extend_from_slice(&[0_u8; 4]);
        header.extend_from_slice(&[0_u8; 8]);
    };
    // 属性条目只是占位（变长属性真正的值在 substg 流里）。
    for (id, ty) in [
        (0x0037_u16, 0x001F_u16), // Subject
        (0x0C1A, 0x001F),         // SenderName
        (0x0C1F, 0x001F),         // SenderEmailAddress
        (0x1000, 0x001F),         // Body
        (0x1035, 0x001F),         // InternetMessageId
    ] {
        push(&mut root, id, ty);
    }
    write_stream(&mut file, "/__properties_version1.0", &root);
    write_utf16(&mut file, "/__substg1.0_0037001F", "季度报告");
    write_utf16(&mut file, "/__substg1.0_0C1A001F", "张三");
    write_utf16(&mut file, "/__substg1.0_0C1F001F", "zhang@example.invalid");
    write_utf16(
        &mut file,
        "/__substg1.0_1000001F",
        "正文第一段。\r\n\r\n第二段。",
    );
    write_utf16(
        &mut file,
        "/__substg1.0_1035001F",
        "<msg-1@example.invalid>",
    );

    let storage = "/__attach_version1.0_#00000000";
    file.create_storage(storage).expect("附件存储");
    let mut attach = vec![0_u8; 8];
    // PR_ATTACH_METHOD = 1（按值）
    attach.extend_from_slice(&0x3705_0003_u32.to_le_bytes());
    attach.extend_from_slice(&[0_u8; 4]);
    attach.extend_from_slice(&1_u32.to_le_bytes());
    attach.extend_from_slice(&[0_u8; 4]);
    // PR_ATTACH_LONG_FILENAME（PT_UNICODE）
    attach.extend_from_slice(&0x3707_001F_u32.to_le_bytes());
    attach.extend_from_slice(&[0_u8; 4]);
    attach.extend_from_slice(&[0_u8; 8]);
    write_stream(
        &mut file,
        &format!("{storage}/__properties_version1.0"),
        &attach,
    );
    write_utf16(
        &mut file,
        &format!("{storage}/__substg1.0_3707001F"),
        "报告.docx",
    );
    write_stream(
        &mut file,
        &format!("{storage}/__substg1.0_37010102"),
        b"PK\x03\x04demo",
    );
    file.flush().expect("落盘");
    let cursor = file.into_inner();
    cursor.into_inner()
}

fn write_stream(file: &mut cfb::CompoundFile<std::io::Cursor<Vec<u8>>>, path: &str, bytes: &[u8]) {
    use std::io::Write;
    let mut stream = file.create_stream(path).expect("创建流");
    stream.write_all(bytes).expect("写流");
}

fn write_utf16(file: &mut cfb::CompoundFile<std::io::Cursor<Vec<u8>>>, path: &str, text: &str) {
    let mut bytes = Vec::new();
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes.extend_from_slice(&[0, 0]);
    write_stream(file, path, &bytes);
}

// ---------------------------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------------------------

// REQ: PRS-003 ING-009
#[test]
fn prs_003_ing_009_multipart_eml_has_headers_bodies_and_children() {
    let run = run(&multipart_eml(), MailFormat::Eml);
    assert_eq!(
        metadata(&run.blocks, "from").as_deref(),
        Some("Alice <alice@example.invalid>")
    );
    assert_eq!(
        metadata(&run.blocks, "subject").as_deref(),
        Some("Q3 report")
    );
    assert_eq!(
        metadata(&run.blocks, "cc").as_deref(),
        Some("carol@example.invalid")
    );
    assert_eq!(
        metadata(&run.blocks, "message-id").as_deref(),
        Some("<id-1@example.invalid>")
    );
    assert_eq!(
        metadata(&run.blocks, "in-reply-to").as_deref(),
        Some("<id-0@example.invalid>")
    );
    assert_eq!(
        metadata(&run.blocks, "return-path").as_deref(),
        Some("<bounce@example.invalid>")
    );
    assert_eq!(
        metadata(&run.blocks, "x-originating-ip").as_deref(),
        Some("[203.0.113.7]")
    );
    assert_eq!(
        metadata(&run.blocks, "x-mailer").as_deref(),
        Some("ExampleMail 1.0")
    );
    assert_eq!(
        all_metadata(&run.blocks, "received").len(),
        1,
        "Received 链每条一个块"
    );

    // 纯文本正文按 clairmap.text 的分段规则（quoted-printable 已解）。
    assert!(
        has_text(&run.blocks, "Hello, team."),
        "{:?}",
        texts(&run.blocks)
    );
    assert!(has_text(&run.blocks, "Line two."));
    // HTML 正文同时输出（multipart/alternative 的两份都留）：标题、段落与脚本。
    assert!(run.blocks.iter().any(|block| block.kind == BlockKind::Heading { level: 2 }
        && block.text == "Q3 report"));
    assert!(has_text(&run.blocks, "the dashboard"));
    assert!(
        run.blocks.iter().any(
            |block| matches!(block.kind, BlockKind::Code { .. }) && block.text.contains("sk-1")
        )
    );
    assert!(
        run.refs
            .iter()
            .any(|reference| reference.target == "https://example.invalid/q3"),
        "{:?}",
        run.refs
            .iter()
            .map(|r| r.target.as_str())
            .collect::<Vec<_>>()
    );

    // 三个子文件：附件、内嵌图片、嵌套邮件。
    assert_eq!(
        child_names(&run.children),
        ["report.pdf", "attachment-2.png", "forwarded.eml"]
    );
    let pdf = &run.children.sent[0];
    assert_eq!(pdf.relation, ChildRelation::Attachment);
    assert_eq!(pdf.bytes.as_slice(), &b"%PDF-1.4\n"[..]);
    let logo = &run.children.sent[1];
    assert_eq!(logo.relation, ChildRelation::EmbeddedImage);
    assert_eq!(logo.bytes.as_slice(), &b"\x89PNG\r\n\x1a\n"[..]);
    let nested = &run.children.sent[2];
    assert_eq!(nested.relation, ChildRelation::Attachment);
    assert!(String::from_utf8_lossy(&nested.bytes).contains("Inner body."));
    assert_eq!(nested.name, "forwarded.eml", "嵌套邮件按附件名命名");

    // 每个附件另有 member 块（D61 第 5 点）。
    let members: Vec<&WireBlock> = run
        .blocks
        .iter()
        .filter(|block| matches!(block.kind, BlockKind::Member { .. }))
        .collect();
    assert_eq!(members.len(), 3, "{:?}", texts(&run.blocks));
    assert!(members.iter().any(|block| block.text == "report.pdf"));
    // 内嵌图片另有一个 image 占位块，指向回传的子文件（ADR-0037 D78 第 2 点，切片 6；PRS-010）；附件与嵌套邮件没有。
    let images: Vec<&WireBlock> = run
        .blocks
        .iter()
        .filter(|block| matches!(block.kind, BlockKind::Image { .. }))
        .collect();
    assert_eq!(images.len(), 1, "{:?}", texts(&run.blocks));
    assert_eq!(
        images[0].locator.member.as_deref(),
        Some("attachment-2.png")
    );
    let expected = sha256_hex(b"\x89PNG\r\n\x1a\n");
    assert!(matches!(
        &images[0].kind,
        BlockKind::Image { child_sha256: Some(sha), ocr: None, .. } if *sha == expected
    ));
    assert_eq!(
        run.outcome.status,
        clairmap_contracts::worker::DoneStatus::Ok
    );
}

// REQ: ING-010 ING-009
#[test]
fn ing_010_gbk_subject_and_attachment_names_are_decoded() {
    let run = run(&gbk_eml(), MailFormat::Eml);
    assert_eq!(metadata(&run.blocks, "subject").as_deref(), Some("报告"));
    assert!(has_text(&run.blocks, "报告"), "{:?}", texts(&run.blocks));

    assert_eq!(child_names(&run.children), ["报告.txt", "报告.pdf"]);
    let txt = &run.children.sent[0];
    assert_eq!(txt.name_encoding, Some(NameEncoding::Gb18030));
    assert_eq!(
        txt.name_raw.as_deref(),
        Some(&[0xB1_u8, 0xA8, 0xB8, 0xE6, b'.', b't', b'x', b't'][..])
    );
    let pdf = &run.children.sent[1];
    assert_eq!(pdf.name, "报告.pdf");
    assert_eq!(pdf.name_encoding, Some(NameEncoding::Gb18030));
}

// REQ: PRS-005
#[test]
fn prs_005_mht_html_body_is_extracted_and_resources_become_children() {
    let mht = br#"From: <Saved by Blink>
MIME-Version: 1.0
Content-Type: multipart/related; boundary="mht"

--mht
Content-Type: text/html; charset="utf-8"
Content-Transfer-Encoding: quoted-printable
Content-Location: https://example.invalid/page.htm

<html><body><p>Saved=20page</p><img src=3D"logo.png"></body></html>

--mht
Content-Type: image/png
Content-Transfer-Encoding: base64
Content-Location: https://example.invalid/assets/logo.png

iVBORw0KGgo=
--mht--
"#;
    let run = run(mht, MailFormat::Mht);
    assert!(
        has_text(&run.blocks, "Saved page"),
        "{:?}",
        texts(&run.blocks)
    );
    assert_eq!(child_names(&run.children), ["logo.png"]);
    assert_eq!(run.children.sent[0].relation, ChildRelation::EmbeddedImage);
    assert_eq!(
        run.children.sent[0].bytes.as_slice(),
        &b"\x89PNG\r\n\x1a\n"[..]
    );
    // 相对地址 logo.png 不算外部引用。
    assert!(run.refs.is_empty());
}

// REQ: PRS-003 ING-009
#[test]
fn prs_003_ing_009_minimal_msg_has_headers_body_and_attachment() {
    let run = run(&minimal_msg(), MailFormat::Msg);
    assert_eq!(
        metadata(&run.blocks, "subject").as_deref(),
        Some("季度报告")
    );
    assert_eq!(
        metadata(&run.blocks, "from").as_deref(),
        Some("张三 <zhang@example.invalid>")
    );
    assert_eq!(
        metadata(&run.blocks, "message-id").as_deref(),
        Some("<msg-1@example.invalid>")
    );
    assert!(
        has_text(&run.blocks, "正文第一段。"),
        "{:?}",
        texts(&run.blocks)
    );
    assert!(has_text(&run.blocks, "第二段。"));
    assert_eq!(child_names(&run.children), ["报告.docx"]);
    assert_eq!(run.children.sent[0].relation, ChildRelation::Attachment);
    assert_eq!(
        run.children.sent[0].name_encoding,
        Some(NameEncoding::Utf16)
    );
    assert_eq!(run.children.sent[0].bytes.as_slice(), b"PK\x03\x04demo");
    assert!(
        run.blocks.iter().any(
            |block| matches!(block.kind, BlockKind::Member { .. }) && block.text == "报告.docx"
        )
    );
}

// REQ: PRS-003
#[test]
fn prs_003_malformed_and_truncated_mail_does_not_panic() {
    // 不像邮件的字节与空输入：都按 ok 结束（内容层的问题体现在质量标记与块上）。
    for (input, format) in [
        (&b"\x00\x01\x02 not a message\r\n"[..], MailFormat::Eml),
        (&b""[..], MailFormat::Eml),
    ] {
        let parsed = run(input, format);
        assert_eq!(
            parsed.outcome.status,
            clairmap_contracts::worker::DoneStatus::Ok
        );
    }
    // 不是 OLE 的 .msg：不 panic、不留块、标 partial_failure。
    let parsed = run(b"this is not an ole compound file", MailFormat::Msg);
    assert_eq!(
        parsed.outcome.status,
        clairmap_contracts::worker::DoneStatus::Ok
    );
    assert!(parsed.blocks.is_empty());
    assert!(
        parsed
            .outcome
            .quality
            .contains(&QualityFlag::PartialFailure)
    );

    // 没有结束边界的 multipart：能读到的部分照常输出。
    let truncated = b"Subject: t\r\nContent-Type: multipart/mixed; boundary=x\r\n\r\n--x\r\nContent-Type: text/plain\r\n\r\nbody without end";
    let parsed = run(truncated, MailFormat::Eml);
    assert_eq!(
        parsed.outcome.status,
        clairmap_contracts::worker::DoneStatus::Ok
    );
    assert!(
        has_text(&parsed.blocks, "body without end"),
        "{:?}",
        texts(&parsed.blocks)
    );
}

// REQ: PRS-003
#[test]
fn prs_003_mail_header_count_is_capped_and_reported() {
    let mut eml = String::from("Subject: many headers\r\n");
    for index in 0..2500 {
        eml.push_str(&format!(
            "Received: from hop{index}.example.invalid by next.example.invalid\r\n"
        ));
    }
    eml.push_str("Content-Type: text/plain\r\n\r\nbody\r\n");
    let run = run(eml.as_bytes(), MailFormat::Eml);
    assert!(run.outcome.quality.contains(&QualityFlag::Truncated));
    let headers = run
        .blocks
        .iter()
        .filter(|block| matches!(block.kind, BlockKind::Metadata { .. }))
        .count();
    assert!(headers <= 2048, "{headers}");
    assert!(has_text(&run.blocks, "body"));
}

// REQ: PRS-005 ING-010
#[test]
fn prs_005_html_body_external_refs_are_reported() {
    let eml = b"From: a@example.invalid\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<img src=\"https://example.invalid/x.png\"><a href=\"mailto:x@example.invalid\">m</a>";
    let run = run(eml, MailFormat::Eml);
    assert_eq!(run.refs.len(), 1);
    assert_eq!(run.refs[0].kind, ExternalRefKind::ExternalImage);
    assert_eq!(run.refs[0].target, "https://example.invalid/x.png");
    // 外部引用计入 done.stats（调用方随后把子文件引用与它合并）。
    assert_eq!(run.outcome.stats.external_refs, 1);
    assert_eq!(run.outcome.stats.blocks, run.blocks.len() as u32);
    let expected = DoneStats {
        blocks: run.outcome.stats.blocks,
        external_refs: 1,
        ..DoneStats::default()
    };
    assert_eq!(run.outcome.stats, expected);
}
