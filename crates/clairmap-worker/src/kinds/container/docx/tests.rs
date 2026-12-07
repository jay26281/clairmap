//! docx 解析器的单元测试：在内存里拼 docx，跑解析器，检查块、外部引用与子文件。

use clairmap_contracts::ir::{
    BlockKind, ChildRelation, ExternalRefKind, HiddenReason, QualityFlag, RevisionChange,
};
use clairmap_contracts::worker::WireBlock;

use super::super::office::test_support::{Run, kind, rels_xml, run_bytes, zip_of};

const W_NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006""#;

/// 正文部件：`body` 是 `w:body` 里的内容。
fn document(body: &str) -> Vec<u8> {
    format!(r#"<?xml version="1.0" encoding="UTF-8"?><w:document {W_NS}><w:body>{body}</w:body></w:document>"#)
        .into_bytes()
}

fn para(text: &str) -> String {
    format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
}

/// 一份 docx：包级关系、正文与正文的关系表，另加 `extra` 里的部件。
fn docx(
    body: &str,
    document_rels: &[(&str, &str, &str, bool)],
    extra: Vec<(&str, Vec<u8>)>,
) -> Vec<u8> {
    let mut entries = vec![
        (
            "_rels/.rels",
            rels_xml(&[
                ("rId1", "officeDocument", "word/document.xml", false),
                (
                    "rId2",
                    "http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties",
                    "docProps/core.xml",
                    false,
                ),
            ]),
        ),
        ("word/document.xml", document(body)),
        ("word/_rels/document.xml.rels", rels_xml(document_rels)),
    ];
    entries.extend(extra);
    zip_of(&entries)
}

fn run(data: Vec<u8>) -> Run {
    run_bytes(super::parse, data, "docx")
}

fn texts_of(blocks: &[WireBlock], pick: impl Fn(&BlockKind) -> bool) -> Vec<&str> {
    blocks
        .iter()
        .filter(|block| pick(&block.kind))
        .map(|block| block.text.as_str())
        .collect()
}

fn position(blocks: &[WireBlock], text: &str) -> usize {
    blocks
        .iter()
        .position(|block| block.text == text)
        .unwrap_or_else(|| panic!("找不到块"))
}

fn quality(run: &Run) -> &[QualityFlag] {
    &run.outcome.quality
}

const STYLES: &str = r#"<?xml version="1.0"?><w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:style w:type="paragraph" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
<w:style w:type="paragraph" w:styleId="1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/></w:style>
<w:style w:type="paragraph" w:styleId="Sub"><w:name w:val="Custom Sub"/><w:basedOn w:val="Normal"/><w:pPr><w:outlineLvl w:val="1"/></w:pPr></w:style>
<w:style w:type="paragraph" w:styleId="Bullet"><w:name w:val="List Bullet"/><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="3"/></w:numPr></w:pPr></w:style>
<w:style w:type="character" w:styleId="Secret"><w:name w:val="Secret"/><w:rPr><w:vanish/></w:rPr></w:style>
</w:styles>"#;

#[test]
fn prs_003_docx_body_headings_lists_and_paragraphs_in_order() {
    let body = format!(
        r#"<w:p><w:pPr><w:pStyle w:val="1"/></w:pPr><w:r><w:t>项目概述</w:t></w:r></w:p>
<w:p><w:pPr><w:pStyle w:val="Sub"/></w:pPr><w:r><w:t>背景</w:t></w:r></w:p>
<w:p><w:r><w:t xml:space="preserve">机房位于 </w:t></w:r><w:r><w:t>A 栋</w:t></w:r><w:r><w:tab/><w:t>三层</w:t></w:r></w:p>
<w:p><w:pPr><w:pStyle w:val="Bullet"/></w:pPr><w:r><w:t>第一项</w:t></w:r></w:p>
<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr></w:pPr><w:r><w:t>第二项</w:t></w:r></w:p>
<mc:AlternateContent><mc:Choice Requires="wps">{}</mc:Choice><mc:Fallback>{}</mc:Fallback></mc:AlternateContent>"#,
        para("文本框内容"),
        para("文本框内容"),
    );
    let data = docx(
        &body,
        &[("rId1", "styles", "styles.xml", false)],
        vec![
            ("word/styles.xml", STYLES.as_bytes().to_vec()),
            (
                "docProps/core.xml",
                r#"<?xml version="1.0"?><cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:creator>王五</dc:creator></cp:coreProperties>"#.as_bytes().to_vec(),
            ),
        ],
    );
    let run = run(data);
    assert!(quality(&run).is_empty(), "不该有质量标记");
    let content: Vec<(String, &str)> = run
        .blocks
        .iter()
        .filter(|block| {
            !matches!(
                block.kind,
                BlockKind::Metadata { .. } | BlockKind::Member { .. }
            )
        })
        .map(|block| (kind(&block.kind), block.text.as_str()))
        .collect();
    assert_eq!(
        content,
        vec![
            (kind(&BlockKind::Heading { level: 1 }), "项目概述"),
            (kind(&BlockKind::Heading { level: 2 }), "背景"),
            (kind(&BlockKind::Paragraph), "机房位于 A 栋\t三层"),
            (kind(&BlockKind::ListItem { level: 1 }), "第一项"),
            (kind(&BlockKind::ListItem { level: 0 }), "第二项"),
            (kind(&BlockKind::Paragraph), "文本框内容"),
        ]
    );
    let author = run
        .blocks
        .iter()
        .find(|block| matches!(&block.kind, BlockKind::Metadata { name } if name == "author"))
        .expect("作者属性");
    assert_eq!(author.text, "王五");
    let macros = run
        .blocks
        .iter()
        .find(|block| matches!(&block.kind, BlockKind::Metadata { name } if name == "has_macros"))
        .expect("宏标记");
    assert_eq!(macros.text, "false");
    for block in &run.blocks {
        if matches!(block.kind, BlockKind::Paragraph | BlockKind::Heading { .. }) {
            assert_eq!(block.locator.member.as_deref(), Some("word/document.xml"));
        }
    }
}

#[test]
fn prs_003_docx_table_cells_carry_row_column_spans_and_join_paragraphs() {
    let body = r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol/><w:gridCol/><w:gridCol/></w:tblGrid>
<w:tr><w:tc><w:p><w:r><w:t>序号</w:t></w:r></w:p></w:tc><w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p><w:r><w:t>设备</w:t></w:r></w:p></w:tc></w:tr>
<w:tr><w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>1</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>核心交换机</w:t></w:r></w:p><w:p><w:r><w:t>两台</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>10.1.1.1</w:t></w:r></w:p></w:tc></w:tr>
<w:tr><w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc><w:tc><w:p><w:r><w:t>防火墙</w:t></w:r></w:p></w:tc><w:tc><w:p/></w:tc></w:tr>
</w:tbl>"#;
    let run = run(docx(body, &[], Vec::new()));
    assert!(quality(&run).is_empty());
    let table = run
        .blocks
        .iter()
        .position(|block| matches!(block.kind, BlockKind::Table { .. }))
        .expect("表格");
    assert_eq!(
        kind(&run.blocks[table].kind),
        kind(&BlockKind::Table {
            rows: 3,
            columns: 3
        })
    );
    let cells: Vec<(u32, u32, u32, u32, &str)> = run
        .blocks
        .iter()
        .filter_map(|block| match block.kind {
            BlockKind::TableCell {
                row,
                column,
                row_span,
                col_span,
            } => {
                assert_eq!(block.parent, Some(table as u32), "格挂在表格下");
                Some((row, column, row_span, col_span, block.text.as_str()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        cells,
        vec![
            (0, 0, 1, 1, "序号"),
            (0, 1, 1, 2, "设备"),
            (1, 0, 2, 1, "1"),
            (1, 1, 1, 1, "核心交换机\n两台"),
            (1, 2, 1, 1, "10.1.1.1"),
            (2, 1, 1, 1, "防火墙"),
        ]
    );
    assert!(
        !run.blocks
            .iter()
            .any(|block| matches!(block.kind, BlockKind::Paragraph)),
        "格里的段落不另出块"
    );
}

#[test]
fn prs_004_docx_revisions_with_author_and_date() {
    let body = r#"<w:p><w:r><w:t xml:space="preserve">合同金额为 </w:t></w:r><w:del w:id="1" w:author="李四" w:date="2026-03-01T10:00:00Z"><w:r><w:delText>120 万元</w:delText></w:r></w:del><w:ins w:id="2" w:author="张三" w:date="2026-03-02T09:30:00Z"><w:r><w:t>150 万元</w:t></w:r></w:ins><w:r><w:rPr><w:rPrChange w:id="3" w:author="赵六"><w:rPr><w:vanish/></w:rPr></w:rPrChange></w:rPr><w:t>。</w:t></w:r></w:p>"#;
    let run = run(docx(body, &[], Vec::new()));
    let paragraph = texts_of(&run.blocks, |kind| matches!(kind, BlockKind::Paragraph));
    assert_eq!(
        paragraph,
        vec!["合同金额为 150 万元。"],
        "删除的文字不进正文"
    );
    let revisions: Vec<&WireBlock> = run
        .blocks
        .iter()
        .filter(|block| matches!(block.kind, BlockKind::Revision { .. }))
        .collect();
    assert_eq!(revisions.len(), 2, "格式修订不出块");
    assert_eq!(
        kind(&revisions[0].kind),
        kind(&BlockKind::Revision {
            change: RevisionChange::Deleted,
            author: Some("李四".into()),
            date: Some("2026-03-01T10:00:00Z".into()),
        })
    );
    assert_eq!(revisions[0].text, "120 万元");
    assert_eq!(revisions[0].hidden, Some(HiddenReason::Revision));
    assert_eq!(
        kind(&revisions[1].kind),
        kind(&BlockKind::Revision {
            change: RevisionChange::Inserted,
            author: Some("张三".into()),
            date: Some("2026-03-02T09:30:00Z".into()),
        })
    );
    assert_eq!(revisions[1].text, "150 万元");
    assert_eq!(revisions[1].hidden, None);
    assert!(position(&run.blocks, "合同金额为 150 万元。") < position(&run.blocks, "120 万元"));
}

#[test]
fn prs_004_docx_comment_author_follows_the_referencing_paragraph() {
    let comments = r#"<?xml version="1.0"?><w:comments xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:comment w:id="0" w:author="周审核" w:date="2026-01-01T00:00:00Z"><w:p><w:r><w:t>口令不要写在文档里</w:t></w:r></w:p><w:p><w:r><w:t>请删除</w:t></w:r></w:p></w:comment>
<w:comment w:id="7" w:author="孤立"><w:p><w:r><w:t>没被引用的批注</w:t></w:r></w:p></w:comment>
</w:comments>"#.as_bytes();
    let body = format!(
        r#"<w:p><w:r><w:t>管理口令见附件</w:t></w:r><w:r><w:commentReference w:id="0"/></w:r></w:p>{}"#,
        para("下一段")
    );
    let run = run(docx(
        &body,
        &[("rId9", "comments", "comments.xml", false)],
        vec![("word/comments.xml", comments.to_vec())],
    ));
    let comment_blocks: Vec<&WireBlock> = run
        .blocks
        .iter()
        .filter(|block| matches!(block.kind, BlockKind::Comment { .. }))
        .collect();
    assert_eq!(comment_blocks.len(), 2);
    assert_eq!(
        kind(&comment_blocks[0].kind),
        kind(&BlockKind::Comment {
            author: Some("周审核".into())
        })
    );
    assert_eq!(comment_blocks[0].text, "口令不要写在文档里\n请删除");
    assert_eq!(
        comment_blocks[0].locator.member.as_deref(),
        Some("word/comments.xml")
    );
    assert_eq!(comment_blocks[1].text, "没被引用的批注");
    let referenced = position(&run.blocks, "口令不要写在文档里\n请删除");
    assert_eq!(referenced, position(&run.blocks, "管理口令见附件") + 1);
    assert!(referenced < position(&run.blocks, "下一段"));
    assert!(position(&run.blocks, "没被引用的批注") > position(&run.blocks, "下一段"));
}

#[test]
fn prs_004_docx_hidden_text_is_a_separate_hidden_block() {
    let body = r#"<w:p><w:r><w:t xml:space="preserve">公开内容 </w:t></w:r><w:r><w:rPr><w:vanish/></w:rPr><w:t>隐藏的</w:t></w:r><w:r><w:rPr><w:vanish/></w:rPr><w:t>账号</w:t></w:r><w:r><w:t>继续</w:t></w:r><w:r><w:rPr><w:rStyle w:val="Secret"/></w:rPr><w:t>样式隐藏</w:t></w:r><w:r><w:rPr><w:vanish w:val="0"/></w:rPr><w:t>。</w:t></w:r></w:p>"#;
    let run = run(docx(
        body,
        &[("rId1", "styles", "styles.xml", false)],
        vec![("word/styles.xml", STYLES.as_bytes().to_vec())],
    ));
    let visible: Vec<&WireBlock> = run
        .blocks
        .iter()
        .filter(|block| matches!(block.kind, BlockKind::Paragraph) && block.hidden.is_none())
        .collect();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].text, "公开内容 继续。");
    let hidden: Vec<(&str, Option<HiddenReason>)> = run
        .blocks
        .iter()
        .filter(|block| block.hidden.is_some())
        .map(|block| (block.text.as_str(), block.hidden))
        .collect();
    assert_eq!(
        hidden,
        vec![
            ("隐藏的账号", Some(HiddenReason::Text)),
            ("样式隐藏", Some(HiddenReason::Text)),
        ]
    );
}

#[test]
fn prs_005_docx_external_template_hyperlink_and_unc_are_recorded_not_fetched() {
    let body = r#"<w:p><w:hyperlink r:id="rId5"><w:r><w:t>共享目录</w:t></w:r></w:hyperlink></w:p>
<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> INCLUDEPICTURE  "http://img.example.test/track.png" \d \* MERGEFORMATINET </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>图</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>
<w:p><w:fldSimple w:instr=" INCLUDETEXT &quot;\\\\fs02\\docs\\part.docx&quot; "><w:r><w:t>引用</w:t></w:r></w:fldSimple></w:p>
<w:p><w:fldSimple w:instr=" HYPERLINK \l &quot;书签&quot; "><w:r><w:t>文内链接</w:t></w:r></w:fldSimple></w:p>"#;
    let data = docx(
        body,
        &[
            ("rId4", "settings", "settings.xml", false),
            ("rId5", "hyperlink", "file:///\\\\fs01\\share\\plan.xlsx", true),
            ("rId6", "hyperlink", "https://portal.example.test/a", true),
            ("rId7", "image", "http://img.example.test/remote.png", true),
        ],
        vec![
            (
                "word/settings.xml",
                r#"<?xml version="1.0"?><w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:attachedTemplate r:id="rId1"/></w:settings>"#.as_bytes().to_vec(),
            ),
            (
                "word/_rels/settings.xml.rels",
                rels_xml(&[(
                    "rId1",
                    "attachedTemplate",
                    "https://tpl.example.test/normal.dotm",
                    true,
                )]),
            ),
        ],
    );
    let run = run(data);
    let mut refs = run.refs.clone();
    refs.sort_by(|a, b| a.1.cmp(&b.1));
    let mut expected = vec![
        (
            ExternalRefKind::UncPath,
            "file:///\\\\fs01\\share\\plan.xlsx".to_owned(),
        ),
        (
            ExternalRefKind::Hyperlink,
            "https://portal.example.test/a".to_owned(),
        ),
        (
            ExternalRefKind::ExternalImage,
            "http://img.example.test/remote.png".to_owned(),
        ),
        (
            ExternalRefKind::RemoteTemplate,
            "https://tpl.example.test/normal.dotm".to_owned(),
        ),
        (
            ExternalRefKind::ExternalImage,
            "http://img.example.test/track.png".to_owned(),
        ),
        (
            ExternalRefKind::UncPath,
            "\\\\fs02\\docs\\part.docx".to_owned(),
        ),
    ];
    expected.sort_by(|a, b| a.1.cmp(&b.1));
    assert_eq!(refs, expected, "书签链接不算外部引用");
    assert!(run.children.entries.is_empty(), "外部资源不取");
    let paragraphs = texts_of(&run.blocks, |kind| matches!(kind, BlockKind::Paragraph));
    assert_eq!(paragraphs, vec!["共享目录", "图", "引用", "文内链接"]);
}

#[test]
fn prs_003_docx_vba_project_sets_macro_flag() {
    let data = docx(
        &para("宏文档"),
        &[(
            "rId3",
            "http://schemas.microsoft.com/office/2006/relationships/vbaProject",
            "vbaProject.bin",
            false,
        )],
        vec![("word/vbaProject.bin", b"not a valid VBA project".to_vec())],
    );
    let run = run(data);
    let flag = run
        .blocks
        .iter()
        .find(|block| matches!(&block.kind, BlockKind::Metadata { name } if name == "has_macros"))
        .expect("宏标记");
    assert_eq!(flag.text, "true");
    assert!(
        quality(&run).contains(&QualityFlag::PartialFailure),
        "读不出的 VBA 标 partial_failure"
    );
    assert_eq!(
        texts_of(&run.blocks, |kind| matches!(kind, BlockKind::Paragraph)),
        vec!["宏文档"]
    );
}

#[test]
fn prs_010_docx_embedded_image_becomes_child_with_placeholder() {
    let image = b"\x89PNG\r\n\x1a\nPIXELS".to_vec();
    let body = r#"<w:p><w:r><w:t>拓扑图如下</w:t></w:r><w:r><w:drawing><a:graphic><a:graphicData><a:blip r:embed="rId8"/></a:graphicData></a:graphic></w:drawing></w:r></w:p>"#;
    let data = docx(
        body,
        &[("rId8", "image", "media/image1.png", false)],
        vec![
            ("word/media/image1.png", image.clone()),
            ("word/embeddings/oleObject1.bin", b"OLE".to_vec()),
        ],
    );
    let run = run(data);
    let children: Vec<(&str, ChildRelation)> = run
        .children
        .entries
        .iter()
        .map(|(name, relation, _)| (name.as_str(), *relation))
        .collect();
    assert_eq!(
        children,
        vec![
            ("word/media/image1.png", ChildRelation::EmbeddedImage),
            (
                "word/embeddings/oleObject1.bin",
                ChildRelation::EmbeddedObject
            ),
        ]
    );
    let paragraph = position(&run.blocks, "拓扑图如下");
    let image_block = &run.blocks[paragraph + 1];
    match &image_block.kind {
        BlockKind::Image { child_sha256, .. } => {
            assert_eq!(
                child_sha256.as_deref(),
                Some(crate::input::sha256_hex(&image).as_str())
            );
        }
        _ => panic!("段落之后应是图片占位块"),
    }
    assert_eq!(
        image_block.locator.member.as_deref(),
        Some("word/media/image1.png")
    );
    let members = texts_of(&run.blocks, |kind| matches!(kind, BlockKind::Member { .. }));
    assert_eq!(
        members,
        vec!["word/media/image1.png", "word/embeddings/oleObject1.bin"]
    );
}

#[test]
fn prs_003_docx_headers_footnotes_and_malformed_part_keep_going() {
    let body = format!(
        "{}<w:p><w:r><w:t>正文</w:t></w:r><w:r><w:footnoteReference w:id=\"1\"/></w:r></w:p>",
        para("首段")
    );
    let data = docx(
        &body,
        &[
            ("rId1", "header", "header1.xml", false),
            ("rId2", "footer", "footer1.xml", false),
            ("rId3", "footnotes", "footnotes.xml", false),
        ],
        vec![
            (
                "word/header1.xml",
                format!(r#"<?xml version="1.0"?><w:hdr {W_NS}>{}</w:hdr>"#, para("内部资料")).into_bytes(),
            ),
            (
                "word/footer1.xml",
                format!(r#"<?xml version="1.0"?><w:ftr {W_NS}><w:p><w:r><w:t>坏的</w:t></w:r></w:ftr>"#).into_bytes(),
            ),
            (
                "word/footnotes.xml",
                format!(
                    r#"<?xml version="1.0"?><w:footnotes {W_NS}><w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/><w:t>分隔</w:t></w:r></w:p></w:footnote><w:footnote w:id="1">{}</w:footnote></w:footnotes>"#,
                    para("数据来源：内部统计")
                )
                .into_bytes(),
            ),
        ],
    );
    let run = run(data);
    assert!(quality(&run).contains(&QualityFlag::PartialFailure));
    let paragraphs: Vec<(&str, Option<&str>)> = run
        .blocks
        .iter()
        .filter(|block| matches!(block.kind, BlockKind::Paragraph))
        .map(|block| (block.text.as_str(), block.locator.member.as_deref()))
        .collect();
    assert_eq!(
        paragraphs,
        vec![
            ("首段", Some("word/document.xml")),
            ("正文", Some("word/document.xml")),
            ("内部资料", Some("word/header1.xml")),
            ("坏的", Some("word/footer1.xml")),
            ("数据来源：内部统计", Some("word/footnotes.xml")),
        ]
    );
}

#[test]
fn prs_003_docx_pages_follow_rendered_page_breaks() {
    let body = r#"<w:p><w:r><w:t>第一页</w:t></w:r></w:p><w:p><w:r><w:lastRenderedPageBreak/><w:t>第二页</w:t></w:r></w:p><w:p><w:r><w:br w:type="page"/></w:r><w:r><w:t>仍算第二页</w:t></w:r></w:p>"#;
    let run = run(docx(body, &[], Vec::new()));
    let pages: Vec<(&str, Option<u32>)> = run
        .blocks
        .iter()
        .filter(|block| matches!(block.kind, BlockKind::Paragraph))
        .map(|block| (block.text.as_str(), block.locator.page))
        .collect();
    assert_eq!(
        pages,
        vec![
            ("第一页", Some(1)),
            ("第二页", Some(2)),
            ("仍算第二页", Some(2))
        ]
    );
}

#[test]
fn prs_003_docx_garbage_input_reports_partial_failure() {
    let run = run(b"PK\x03\x04 not really a zip".to_vec());
    assert!(quality(&run).contains(&QualityFlag::PartialFailure));
    let no_body = run_bytes(
        super::parse,
        zip_of(&[("readme.txt", b"x".to_vec())]),
        "docx",
    );
    assert!(
        no_body
            .outcome
            .quality
            .contains(&QualityFlag::PartialFailure)
    );
}

#[test]
fn field_targets_skip_switch_arguments() {
    assert_eq!(
        super::field_target(r#"HYPERLINK \o "提示" "https://a.example.test/""#),
        Some((
            ExternalRefKind::Hyperlink,
            "https://a.example.test/".to_owned()
        ))
    );
    assert_eq!(super::field_target(r#"HYPERLINK \l "_Toc1""#), None);
    assert_eq!(super::field_target("PAGE"), None);
    assert_eq!(
        super::field_target(r"INCLUDEPICTURE \\\\srv\\a.png"),
        Some((ExternalRefKind::UncPath, r"\\srv\a.png".to_owned()))
    );
}
