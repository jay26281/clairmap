//! pptx 解析器的单元测试：在内存里拼 pptx，跑解析器，检查块、外部引用与子文件。

use clairmap_contracts::ir::{
    BlockKind, ChildRelation, ExternalRefKind, HiddenReason, QualityFlag,
};
use clairmap_contracts::worker::WireBlock;

use super::super::office::test_support::{Run, kind, rels_xml, run_bytes, zip_of};

const P_NS: &str = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main""#;
const MODERN_COMMENTS: &str = "http://schemas.microsoft.com/office/2018/10/relationships/comments";
const MODERN_AUTHORS: &str = "http://schemas.microsoft.com/office/2018/10/relationships/authors";

/// 一个文本形状；`placeholder` 为占位符类型（`Some("")` 表示不写类型的占位符）。
fn shape(placeholder: Option<&str>, hidden: bool, paragraphs: &[&str]) -> String {
    let ph = match placeholder {
        Some("") => "<p:ph idx=\"1\"/>".to_owned(),
        Some(kind) => format!("<p:ph type=\"{kind}\"/>"),
        None => String::new(),
    };
    let hidden = if hidden { " hidden=\"1\"" } else { "" };
    let body: String = paragraphs
        .iter()
        .map(|text| format!("<a:p><a:r><a:rPr lang=\"zh-CN\"/><a:t>{text}</a:t></a:r></a:p>"))
        .collect();
    format!(
        "<p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"s\"{hidden}/><p:cNvSpPr/><p:nvPr>{ph}</p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/>{body}</p:txBody></p:sp>"
    )
}

fn slide(attrs: &str, shapes: &str) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><p:sld {P_NS}{attrs}><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{shapes}</p:spTree></p:cSld></p:sld>"#
    )
    .into_bytes()
}

fn notes(shapes: &str) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0"?><p:notes {P_NS}><p:cSld><p:spTree>{shapes}</p:spTree></p:cSld></p:notes>"#
    )
    .into_bytes()
}

/// 关系表里的一条：`(id, 类型, 目标, 是否外部)`。
type RelSpec<'a> = (&'a str, &'a str, &'a str, bool);
/// 一张幻灯片：`(部件名, 内容, 关系表)`。
type SlideSpec<'a> = (&'a str, Vec<u8>, Vec<RelSpec<'a>>);

/// 一份 pptx：`slides` 是 `(部件名, 内容, 关系表)`，`order` 是 `sldIdLst` 里的部件名顺序。
fn pptx(
    slides: Vec<SlideSpec<'_>>,
    order: &[&str],
    presentation_rels: &[(&str, &str, &str, bool)],
    extra: Vec<(&str, Vec<u8>)>,
) -> Vec<u8> {
    let mut rels: Vec<(String, String, String, bool)> = Vec::new();
    let mut list = String::new();
    for (index, (name, _, _)) in slides.iter().enumerate() {
        let id = format!("rIdS{index}");
        rels.push((
            id.clone(),
            "slide".into(),
            name.trim_start_matches("ppt/").to_owned(),
            false,
        ));
    }
    for name in order {
        let index = slides
            .iter()
            .position(|(slide, _, _)| slide == name)
            .expect("顺序里的幻灯片");
        list.push_str(&format!(
            "<p:sldId id=\"{}\" r:id=\"rIdS{index}\"/>",
            256 + list.len()
        ));
    }
    for (id, kind, target, external) in presentation_rels {
        rels.push(((*id).into(), (*kind).into(), (*target).into(), *external));
    }
    let borrowed: Vec<(&str, &str, &str, bool)> = rels
        .iter()
        .map(|(id, kind, target, external)| {
            (id.as_str(), kind.as_str(), target.as_str(), *external)
        })
        .collect();
    let presentation = format!(
        r#"<?xml version="1.0"?><p:presentation {P_NS}><p:sldIdLst>{list}</p:sldIdLst></p:presentation>"#
    );
    let mut entries: Vec<(String, Vec<u8>)> = vec![
        (
            "_rels/.rels".into(),
            rels_xml(&[("rId1", "officeDocument", "ppt/presentation.xml", false)]),
        ),
        ("ppt/presentation.xml".into(), presentation.into_bytes()),
        (
            "ppt/_rels/presentation.xml.rels".into(),
            rels_xml(&borrowed),
        ),
    ];
    for (name, content, slide_rels) in &slides {
        let file = name.rsplit('/').next().unwrap_or(name);
        entries.push(((*name).into(), content.clone()));
        entries.push((
            format!("ppt/slides/_rels/{file}.rels"),
            rels_xml(slide_rels),
        ));
    }
    for (name, content) in extra {
        entries.push((name.into(), content));
    }
    let borrowed: Vec<(&str, Vec<u8>)> = entries
        .iter()
        .map(|(name, content)| (name.as_str(), content.clone()))
        .collect();
    zip_of(&borrowed)
}

fn run(data: Vec<u8>) -> Run {
    run_bytes(super::parse, data, "pptx")
}

fn content(blocks: &[WireBlock]) -> Vec<&WireBlock> {
    blocks
        .iter()
        .filter(|block| {
            !matches!(
                block.kind,
                BlockKind::Metadata { .. } | BlockKind::Member { .. }
            )
        })
        .collect()
}

#[test]
fn prs_003_pptx_slides_follow_sld_id_list_with_title_first() {
    let first = slide(
        "",
        &format!(
            "{}{}",
            shape(Some(""), false, &["要点一", "要点二"]),
            shape(Some("title"), false, &["需求背景"])
        ),
    );
    let second = slide(
        "",
        &format!(
            "{}{}",
            shape(Some("ctrTitle"), false, &["封面标题"]),
            shape(None, false, &["文本框：联系人 运维值班"])
        ),
    );
    let third = slide("", &shape(None, false, &["没有标题的一页"]));
    let data = pptx(
        vec![
            ("ppt/slides/slide1.xml", first, vec![]),
            ("ppt/slides/slide2.xml", second, vec![]),
            ("ppt/slides/slide3.xml", third, vec![]),
        ],
        &[
            "ppt/slides/slide2.xml",
            "ppt/slides/slide1.xml",
            "ppt/slides/slide3.xml",
        ],
        &[],
        Vec::new(),
    );
    let run = run(data);
    assert!(run.outcome.quality.is_empty(), "不该有质量标记");
    // 幻灯片数（doc show 用，ADR-0038 D89 第 1 点）
    let count = run
        .blocks
        .iter()
        .find(|block| matches!(&block.kind, BlockKind::Metadata { name } if name == "slide_count"))
        .expect("幻灯片数");
    assert_eq!(count.text, "3");
    let seen: Vec<(String, &str, Option<u32>, Option<&str>)> = content(&run.blocks)
        .into_iter()
        .map(|block| {
            (
                kind(&block.kind),
                block.text.as_str(),
                block.locator.slide,
                block.locator.member.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        vec![
            (
                kind(&BlockKind::Heading { level: 1 }),
                "封面标题",
                Some(1),
                Some("ppt/slides/slide2.xml")
            ),
            (
                kind(&BlockKind::Paragraph),
                "文本框：联系人 运维值班",
                Some(1),
                Some("ppt/slides/slide2.xml")
            ),
            (
                kind(&BlockKind::Heading { level: 1 }),
                "需求背景",
                Some(2),
                Some("ppt/slides/slide1.xml")
            ),
            (
                kind(&BlockKind::Paragraph),
                "要点一",
                Some(2),
                Some("ppt/slides/slide1.xml")
            ),
            (
                kind(&BlockKind::Paragraph),
                "要点二",
                Some(2),
                Some("ppt/slides/slide1.xml")
            ),
            (
                kind(&BlockKind::Paragraph),
                "没有标题的一页",
                Some(3),
                Some("ppt/slides/slide3.xml")
            ),
        ]
    );
}

#[test]
fn prs_004_pptx_notes_hidden_slide_and_hidden_shape() {
    let notes_part = notes(&format!(
        "{}{}{}",
        shape(Some("sldImg"), false, &[]),
        shape(
            Some("body"),
            false,
            &["讲到这里提一下", "备用口令在值班本上"]
        ),
        shape(Some("sldNum"), false, &["2"])
    ));
    let visible = slide(
        "",
        &format!(
            "{}{}",
            shape(Some("title"), false, &["公开页"]),
            shape(None, true, &["藏起来的形状"])
        ),
    );
    let hidden = slide(
        " show=\"0\"",
        &format!(
            "{}{}",
            shape(Some("title"), false, &["隐藏页标题"]),
            shape(None, false, &["隐藏页内容"])
        ),
    );
    let data = pptx(
        vec![
            ("ppt/slides/slide1.xml", visible, vec![]),
            (
                "ppt/slides/slide2.xml",
                hidden,
                vec![(
                    "rId2",
                    "notesSlide",
                    "../notesSlides/notesSlide2.xml",
                    false,
                )],
            ),
        ],
        &["ppt/slides/slide1.xml", "ppt/slides/slide2.xml"],
        &[],
        vec![("ppt/notesSlides/notesSlide2.xml", notes_part)],
    );
    let run = run(data);
    let seen: Vec<(String, &str, Option<u32>, Option<HiddenReason>)> = content(&run.blocks)
        .into_iter()
        .map(|block| {
            (
                kind(&block.kind),
                block.text.as_str(),
                block.locator.slide,
                block.hidden,
            )
        })
        .collect();
    assert_eq!(
        seen,
        vec![
            (
                kind(&BlockKind::Heading { level: 1 }),
                "公开页",
                Some(1),
                None
            ),
            (
                kind(&BlockKind::Paragraph),
                "藏起来的形状",
                Some(1),
                Some(HiddenReason::Other)
            ),
            (
                kind(&BlockKind::Heading { level: 1 }),
                "隐藏页标题",
                Some(2),
                Some(HiddenReason::Slide)
            ),
            (
                kind(&BlockKind::Paragraph),
                "隐藏页内容",
                Some(2),
                Some(HiddenReason::Slide)
            ),
            (
                kind(&BlockKind::Notes),
                "讲到这里提一下\n备用口令在值班本上",
                Some(2),
                Some(HiddenReason::Slide)
            ),
        ]
    );
    let notes_block = run
        .blocks
        .iter()
        .find(|block| matches!(block.kind, BlockKind::Notes))
        .expect("备注");
    assert_eq!(
        notes_block.locator.member.as_deref(),
        Some("ppt/notesSlides/notesSlide2.xml")
    );
}

#[test]
fn prs_004_pptx_legacy_and_modern_comments_carry_authors() {
    let legacy_authors = r#"<?xml version="1.0"?><p:cmAuthorLst xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cmAuthor id="0" name="陈经理" initials="C" lastIdx="1" clrIdx="0"/></p:cmAuthorLst>"#.as_bytes();
    let legacy = r#"<?xml version="1.0"?><p:cmLst xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cm authorId="0" dt="2026-05-01T08:00:00.000" idx="1"><p:pos x="10" y="10"/><p:text>这页的数字要核对</p:text></p:cm></p:cmLst>"#.as_bytes();
    let modern_authors = r#"<?xml version="1.0"?><p188:authorLst xmlns:p188="http://schemas.microsoft.com/office/powerpoint/2018/8/main"><p188:author id="{A1}" name="孙工" initials="S" userId="sun" providerId="None"/><p188:author id="{B2}" name="钱总" initials="Q" userId="qian" providerId="None"/></p188:authorLst>"#.as_bytes();
    let modern = r#"<?xml version="1.0"?><p188:cmLst xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:p188="http://schemas.microsoft.com/office/powerpoint/2018/8/main"><p188:cm id="{C1}" authorId="{A1}" created="2026-05-02T08:00:00.000"><p188:replyLst><p188:reply id="{R1}" authorId="{B2}" created="2026-05-03T08:00:00.000"><p188:txBody><a:bodyPr/><a:p><a:r><a:t>已核对</a:t></a:r></a:p></p188:txBody></p188:reply></p188:replyLst><p188:txBody><a:bodyPr/><a:p><a:r><a:t>服务器地址</a:t></a:r></a:p><a:p><a:r><a:t>请脱敏</a:t></a:r></a:p></p188:txBody></p188:cm></p188:cmLst>"#.as_bytes();
    let data = pptx(
        vec![(
            "ppt/slides/slide1.xml",
            slide("", &shape(Some("title"), false, &["部署架构"])),
            vec![
                ("rId3", "comments", "../comments/comment1.xml", false),
                (
                    "rId4",
                    MODERN_COMMENTS,
                    "../comments/modernComment_1.xml",
                    false,
                ),
            ],
        )],
        &["ppt/slides/slide1.xml"],
        &[
            ("rIdA", "commentAuthors", "commentAuthors.xml", false),
            ("rIdB", MODERN_AUTHORS, "authors.xml", false),
        ],
        vec![
            ("ppt/commentAuthors.xml", legacy_authors.to_vec()),
            ("ppt/comments/comment1.xml", legacy.to_vec()),
            ("ppt/authors.xml", modern_authors.to_vec()),
            ("ppt/comments/modernComment_1.xml", modern.to_vec()),
        ],
    );
    let run = run(data);
    assert!(run.outcome.quality.is_empty());
    let comments: Vec<(String, &str)> = run
        .blocks
        .iter()
        .filter(|block| matches!(block.kind, BlockKind::Comment { .. }))
        .map(|block| (kind(&block.kind), block.text.as_str()))
        .collect();
    assert_eq!(
        comments,
        vec![
            (
                kind(&BlockKind::Comment {
                    author: Some("陈经理".into())
                }),
                "这页的数字要核对"
            ),
            (
                kind(&BlockKind::Comment {
                    author: Some("钱总".into())
                }),
                "已核对"
            ),
            (
                kind(&BlockKind::Comment {
                    author: Some("孙工".into())
                }),
                "服务器地址\n请脱敏"
            ),
        ]
    );
    for block in run
        .blocks
        .iter()
        .filter(|block| matches!(block.kind, BlockKind::Comment { .. }))
    {
        assert_eq!(block.locator.slide, Some(1));
    }
}

#[test]
fn prs_003_pptx_table_cells_with_merges() {
    let table = r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="4" name="表格"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w="1"/><a:gridCol w="1"/><a:gridCol w="1"/></a:tblGrid>
<a:tr h="1"><a:tc gridSpan="2"><a:txBody><a:bodyPr/><a:p><a:r><a:t>系统</a:t></a:r></a:p></a:txBody></a:tc><a:tc hMerge="1"><a:txBody><a:bodyPr/><a:p/></a:txBody></a:tc><a:tc><a:txBody><a:bodyPr/><a:p><a:r><a:t>地址</a:t></a:r></a:p></a:txBody></a:tc></a:tr>
<a:tr h="1"><a:tc rowSpan="2"><a:txBody><a:bodyPr/><a:p><a:r><a:t>核心</a:t></a:r></a:p></a:txBody></a:tc><a:tc><a:txBody><a:bodyPr/><a:p><a:r><a:t>主</a:t></a:r></a:p><a:p><a:r><a:t>备</a:t></a:r></a:p></a:txBody></a:tc><a:tc><a:txBody><a:bodyPr/><a:p><a:r><a:t>10.0.0.1</a:t></a:r></a:p></a:txBody></a:tc></a:tr>
<a:tr h="1"><a:tc vMerge="1"><a:txBody><a:bodyPr/><a:p/></a:txBody></a:tc><a:tc><a:txBody><a:bodyPr/><a:p><a:r><a:t>灾备</a:t></a:r></a:p></a:txBody></a:tc><a:tc><a:txBody><a:bodyPr/><a:p/></a:txBody></a:tc></a:tr>
</a:tbl></a:graphicData></a:graphic></p:graphicFrame>"#;
    let data = pptx(
        vec![(
            "ppt/slides/slide1.xml",
            slide(
                "",
                &format!("{}{table}", shape(Some("title"), false, &["资产清单"])),
            ),
            vec![],
        )],
        &["ppt/slides/slide1.xml"],
        &[],
        Vec::new(),
    );
    let run = run(data);
    assert!(run.outcome.quality.is_empty());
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
                assert_eq!(block.parent, Some(table as u32));
                assert_eq!(block.locator.slide, Some(1));
                Some((row, column, row_span, col_span, block.text.as_str()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        cells,
        vec![
            (0, 0, 1, 2, "系统"),
            (0, 2, 1, 1, "地址"),
            (1, 0, 2, 1, "核心"),
            (1, 1, 1, 1, "主\n备"),
            (1, 2, 1, 1, "10.0.0.1"),
            (2, 1, 1, 1, "灾备"),
        ]
    );
}

#[test]
fn prs_010_pptx_embedded_image_child_and_external_link() {
    let image = b"\xff\xd8\xff\xe0JPEGDATA".to_vec();
    let picture = r#"<p:pic><p:nvPicPr><p:cNvPr id="5" name="图片"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="rId7"/></p:blipFill><p:spPr/></p:pic><p:pic><p:nvPicPr><p:cNvPr id="6" name="外链"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:link="rId8"/></p:blipFill><p:spPr/></p:pic>"#;
    let data = pptx(
        vec![(
            "ppt/slides/slide1.xml",
            slide(
                "",
                &format!("{}{picture}", shape(Some("title"), false, &["机房照片"])),
            ),
            vec![
                ("rId7", "image", "../media/image1.jpeg", false),
                ("rId8", "image", "\\\\nas01\\photos\\rack.jpg", true),
                ("rId9", "hyperlink", "https://wiki.example.test/rack", true),
            ],
        )],
        &["ppt/slides/slide1.xml"],
        &[],
        vec![
            ("ppt/media/image1.jpeg", image.clone()),
            (
                "ppt/embeddings/Microsoft_Excel_Worksheet.xlsx",
                b"PK".to_vec(),
            ),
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
            ("ppt/media/image1.jpeg", ChildRelation::EmbeddedImage),
            (
                "ppt/embeddings/Microsoft_Excel_Worksheet.xlsx",
                ChildRelation::EmbeddedObject
            ),
        ]
    );
    let images: Vec<&WireBlock> = run
        .blocks
        .iter()
        .filter(|block| matches!(block.kind, BlockKind::Image { .. }))
        .collect();
    assert_eq!(images.len(), 1, "外链图片不出占位块");
    match &images[0].kind {
        BlockKind::Image { child_sha256, .. } => assert_eq!(
            child_sha256.as_deref(),
            Some(crate::input::sha256_hex(&image).as_str())
        ),
        _ => unreachable!(),
    }
    assert_eq!(images[0].locator.slide, Some(1));
    assert_eq!(
        images[0].locator.member.as_deref(),
        Some("ppt/media/image1.jpeg")
    );
    let mut refs = run.refs.clone();
    refs.sort_by(|a, b| a.1.cmp(&b.1));
    assert_eq!(
        refs,
        vec![
            (
                ExternalRefKind::UncPath,
                "\\\\nas01\\photos\\rack.jpg".to_owned()
            ),
            (
                ExternalRefKind::Hyperlink,
                "https://wiki.example.test/rack".to_owned()
            ),
        ]
    );
    let members: Vec<&str> = run
        .blocks
        .iter()
        .filter(|block| matches!(block.kind, BlockKind::Member { .. }))
        .map(|block| block.text.as_str())
        .collect();
    assert_eq!(
        members,
        vec![
            "ppt/media/image1.jpeg",
            "ppt/embeddings/Microsoft_Excel_Worksheet.xlsx"
        ]
    );
}

#[test]
fn prs_003_pptx_vba_flag_and_malformed_slide_keeps_going() {
    let data = pptx(
        vec![
            (
                "ppt/slides/slide1.xml",
                b"<?xml version=\"1.0\"?><p:sld xmlns:p=\"x\"><p:cSld><a:p>".to_vec(),
                vec![],
            ),
            (
                "ppt/slides/slide2.xml",
                slide("", &shape(Some("title"), false, &["第二张照常"])),
                vec![],
            ),
        ],
        &["ppt/slides/slide1.xml", "ppt/slides/slide2.xml"],
        &[(
            "rIdV",
            "http://schemas.microsoft.com/office/2006/relationships/vbaProject",
            "vbaProject.bin",
            false,
        )],
        vec![("ppt/vbaProject.bin", b"not a valid VBA project".to_vec())],
    );
    let run = run(data);
    assert!(run.outcome.quality.contains(&QualityFlag::PartialFailure));
    let flag = run
        .blocks
        .iter()
        .find(|block| matches!(&block.kind, BlockKind::Metadata { name } if name == "has_macros"))
        .expect("宏标记");
    assert_eq!(flag.text, "true");
    let heading = run
        .blocks
        .iter()
        .find(|block| matches!(block.kind, BlockKind::Heading { .. }))
        .expect("第二张的标题");
    assert_eq!(heading.text, "第二张照常");
    assert_eq!(heading.locator.slide, Some(2));
}

#[test]
fn prs_003_pptx_without_sld_id_list_orders_slides_by_number() {
    let mut rels = Vec::new();
    let mut entries = vec![
        (
            "_rels/.rels",
            rels_xml(&[("rId1", "officeDocument", "ppt/presentation.xml", false)]),
        ),
        (
            "ppt/presentation.xml",
            format!(r#"<?xml version="1.0"?><p:presentation {P_NS}/>"#).into_bytes(),
        ),
    ];
    for (id, target) in [
        ("rId3", "slides/slide10.xml"),
        ("rId2", "slides/slide2.xml"),
    ] {
        rels.push((id, "slide", target, false));
    }
    entries.push(("ppt/_rels/presentation.xml.rels", rels_xml(&rels)));
    entries.push((
        "ppt/slides/slide10.xml",
        slide("", &shape(None, false, &["第十"])),
    ));
    entries.push((
        "ppt/slides/slide2.xml",
        slide("", &shape(None, false, &["第二"])),
    ));
    let run = run(zip_of(&entries));
    let seen: Vec<(&str, Option<u32>)> = content(&run.blocks)
        .into_iter()
        .map(|block| (block.text.as_str(), block.locator.slide))
        .collect();
    assert_eq!(seen, vec![("第二", Some(1)), ("第十", Some(2))]);
}
