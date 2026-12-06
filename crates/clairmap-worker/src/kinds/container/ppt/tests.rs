//! ppt 解析器的单元测试：在内存里按 [MS-PPT] 拼最小的演示文稿（记录树、持久对象目录、`UserEditAtom`、
//! `Current User`），跑解析器，检查幻灯片顺序、标题、备注、隐藏页、外部引用与子文件。

use std::io::Write as _;

use clairmap_contracts::ir::{BlockKind, ExternalRefKind, HiddenReason, QualityFlag, TextOrigin};
use clairmap_contracts::worker::WireBlock;
use flate2::Compression;
use flate2::write::ZlibEncoder;

use super::super::legacy::test_support::{ole_of, png_blip, tiny_png};
use super::super::office::test_support::{Run, run_bytes};

/// 一条原子记录。
fn atom(typ: u16, inst: u16, body: &[u8]) -> Vec<u8> {
    let mut rec = (inst << 4).to_le_bytes().to_vec();
    rec.extend_from_slice(&typ.to_le_bytes());
    rec.extend_from_slice(&(body.len() as u32).to_le_bytes());
    rec.extend_from_slice(body);
    rec
}

/// 一个容器记录。
fn container(typ: u16, inst: u16, children: &[Vec<u8>]) -> Vec<u8> {
    let body = children.concat();
    let mut rec = ((inst << 4) | 0xF).to_le_bytes().to_vec();
    rec.extend_from_slice(&typ.to_le_bytes());
    rec.extend_from_slice(&(body.len() as u32).to_le_bytes());
    rec.extend_from_slice(&body);
    rec
}

fn chars(text: &str) -> Vec<u8> {
    atom(
        0x0FA0,
        0,
        &text
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<u8>>(),
    )
}

fn header(kind: u32) -> Vec<u8> {
    atom(0x0F9F, 0, &kind.to_le_bytes())
}

fn slide_persist(persist: u32, slide_id: u32) -> Vec<u8> {
    let mut body = [0_u8; 20];
    body[0..4].copy_from_slice(&persist.to_le_bytes());
    body[12..16].copy_from_slice(&slide_id.to_le_bytes());
    atom(0x03F3, 0, &body)
}

/// 绘图：每个 `(类型, 文本)` 一个形状的文本框；`tail` 追加在形状组的末尾（用来放坏记录）。
fn drawing(boxes: &[(u32, &str)], tail: &[u8]) -> Vec<u8> {
    let mut shapes: Vec<Vec<u8>> = boxes
        .iter()
        .map(|(kind, text)| {
            container(
                0xF004,
                0,
                &[
                    atom(0xF00A, 0, &[0; 8]),
                    container(0xF00D, 0, &[header(*kind), chars(text)]),
                ],
            )
        })
        .collect();
    shapes.push(tail.to_vec());
    container(
        0x040C,
        0,
        &[container(0xF002, 0, &[container(0xF003, 0, &shapes)])],
    )
}

/// 拼演示文稿用的参数。
#[derive(Default)]
struct Spec {
    /// 第一张幻灯片的绘图里追加一条越界的记录。
    corrupt: bool,
    /// `Current User` 里写加密标记。
    encrypted: bool,
}

/// 两张幻灯片（文件里第 2 张在前）、第 1 张的备注、一个超链接、一个压缩的嵌入对象、`Pictures` 里一张 PNG。
fn presentation(spec: Spec) -> (Vec<u8>, Vec<u8>) {
    let mut stream: Vec<u8> = Vec::new();
    let mut offsets: Vec<u32> = Vec::new();
    let mut place = |stream: &mut Vec<u8>, record: Vec<u8>| {
        offsets.push(stream.len() as u32);
        stream.extend_from_slice(&record);
    };
    // 持久对象 1：第 2 张（隐藏）
    let mut show_info = [0_u8; 16];
    show_info[10..12].copy_from_slice(&0x0004_u16.to_le_bytes());
    place(
        &mut stream,
        container(
            0x03EE,
            0,
            &[
                atom(0x03EF, 0, &[0; 24]),
                atom(0x03F9, 0, &show_info),
                drawing(&[], &[]),
            ],
        ),
    );
    // 持久对象 2：第 1 张；绘图里的正文与列表重复，另有一个普通文本框
    let tail = if spec.corrupt {
        let mut bad = atom(0xF00D, 0, &[0; 4]);
        bad[4..8].copy_from_slice(&0x00FF_FFFF_u32.to_le_bytes());
        bad
    } else {
        Vec::new()
    };
    place(
        &mut stream,
        container(
            0x03EE,
            0,
            &[
                atom(0x03EF, 0, &[0; 24]),
                drawing(
                    &[(1, "正文第一段\r正文第二段"), (4, "文本框里的口令：abc123")],
                    &tail,
                ),
            ],
        ),
    );
    // 持久对象 3：第 1 张的备注
    let mut notes_atom = [0_u8; 8];
    notes_atom[0..4].copy_from_slice(&256_u32.to_le_bytes());
    place(
        &mut stream,
        container(
            0x03F0,
            0,
            &[
                atom(0x03F1, 1, &notes_atom),
                drawing(&[(2, "备注：演讲时别念密码")], &[]),
            ],
        ),
    );
    // 持久对象 4：压缩的嵌入对象（一个“包”对象的 OLE 文件）
    let mut native = Vec::new();
    native.extend_from_slice(&0_u32.to_le_bytes());
    native.extend_from_slice(&2_u16.to_le_bytes());
    native.extend_from_slice(b"vpn.txt\0C:\\vpn.txt\0");
    native.extend_from_slice(&[0; 8]);
    native.extend_from_slice(b"C:\\temp\\vpn.txt\0");
    native.extend_from_slice(&6_u32.to_le_bytes());
    native.extend_from_slice(b"vpn=on");
    let object = ole_of(&[("\u{1}Ole10Native", native)]);
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&object).expect("压缩");
    let mut body = (object.len() as u32).to_le_bytes().to_vec();
    body.extend_from_slice(&encoder.finish().expect("压缩"));
    place(&mut stream, atom(0x1011, 1, &body));
    // 持久对象 5：DocumentContainer
    let hyperlink = container(
        0x0FD7,
        0,
        &[
            atom(0x0FD3, 0, &[0; 4]),
            atom(
                0x0FBA,
                1,
                &"http://intranet.example/wiki"
                    .encode_utf16()
                    .flat_map(u16::to_le_bytes)
                    .collect::<Vec<u8>>(),
            ),
        ],
    );
    let slides = container(
        0x0FF0,
        0,
        &[
            slide_persist(2, 256),
            header(0),
            chars("季度汇报"),
            header(1),
            chars("正文第一段\r正文第二段"),
            slide_persist(1, 257),
            header(0),
            atom(0x0FA8, 0, b"Hidden title"),
            header(1),
            chars("隐藏页内容"),
        ],
    );
    place(
        &mut stream,
        container(
            0x03E8,
            0,
            &[
                atom(0x03E9, 0, &[0; 40]),
                container(0x0409, 0, &[hyperlink]),
                slides,
            ],
        ),
    );
    // 持久对象目录与 UserEditAtom
    let directory_at = stream.len() as u32;
    let mut directory = (1_u32 | ((offsets.len() as u32) << 20))
        .to_le_bytes()
        .to_vec();
    for offset in &offsets {
        directory.extend_from_slice(&offset.to_le_bytes());
    }
    stream.extend_from_slice(&atom(0x1772, 0, &directory));
    let edit_at = stream.len() as u32;
    let mut edit = [0_u8; 28];
    edit[12..16].copy_from_slice(&directory_at.to_le_bytes());
    edit[16..20].copy_from_slice(&5_u32.to_le_bytes());
    stream.extend_from_slice(&atom(0x0FF5, 0, &edit));
    // Current User
    let token: u32 = if spec.encrypted {
        0xF3D1_C4DF
    } else {
        0xE391_C05F
    };
    let mut current = 0x14_u32.to_le_bytes().to_vec();
    current.extend_from_slice(&token.to_le_bytes());
    current.extend_from_slice(&edit_at.to_le_bytes());
    current.extend_from_slice(&[0; 8]);
    (stream, atom(0x0FF6, 0, &current))
}

fn ppt_file(spec: Spec, pictures: Option<Vec<u8>>) -> Vec<u8> {
    let (stream, current) = presentation(spec);
    let mut streams = vec![("PowerPoint Document", stream), ("Current User", current)];
    if let Some(pictures) = pictures {
        streams.push(("Pictures", pictures));
    }
    ole_of(&streams)
}

fn run(data: Vec<u8>) -> Run {
    run_bytes(super::parse, data, "ppt")
}

fn has(run: &Run, flag: QualityFlag) -> bool {
    run.outcome.quality.contains(&flag)
}

/// `(幻灯片号, 块类型, 文本, 是否隐藏)`，只看幻灯片上的块。
fn slide_blocks(blocks: &[WireBlock]) -> Vec<(u32, &'static str, &str, bool)> {
    blocks
        .iter()
        .filter_map(|block| {
            let slide = block.locator.slide?;
            let kind = match block.kind {
                BlockKind::Heading { level: 1 } => "heading",
                BlockKind::Paragraph => "paragraph",
                BlockKind::Notes => "notes",
                _ => "other",
            };
            let hidden = matches!(block.hidden, Some(HiddenReason::Slide));
            Some((slide, kind, block.text.as_str(), hidden))
        })
        .collect()
}

#[test]
fn prs_003_ppt_slide_order_title_first_and_drawing_text_deduped() {
    let run = run(ppt_file(Spec::default(), None));
    assert!(run.outcome.quality.is_empty(), "不该有质量问题");
    let blocks = slide_blocks(&run.blocks);
    assert_eq!(
        blocks[..4],
        [
            (1, "heading", "季度汇报", false),
            (1, "paragraph", "正文第一段", false),
            (1, "paragraph", "正文第二段", false),
            (1, "paragraph", "文本框里的口令：abc123", false),
        ]
    );
    assert!(blocks.iter().all(|(_, kind, _, _)| *kind != "other"));
    assert!(
        run.blocks
            .iter()
            .all(|block| block.origin == TextOrigin::Native)
    );
}

#[test]
fn prs_004_ppt_notes_and_hidden_slide() {
    let run = run(ppt_file(Spec::default(), None));
    let blocks = slide_blocks(&run.blocks);
    assert_eq!(
        blocks[4..],
        [
            (1, "notes", "备注：演讲时别念密码", false),
            (2, "heading", "Hidden title", true),
            (2, "paragraph", "隐藏页内容", true),
        ]
    );
    // 幻灯片数（doc show 用，ADR-0038 D89 第 1 点）
    let count = run
        .blocks
        .iter()
        .find(|block| matches!(&block.kind, BlockKind::Metadata { name } if name == "slide_count"))
        .expect("幻灯片数");
    assert_eq!(count.text, "2");
}

#[test]
fn prs_010_ppt_png_blip_and_ole_object_become_children_hyperlink_recorded() {
    let png = tiny_png(3);
    let mut pictures = png_blip(&png);
    // 同一张图存两次只回传一次
    pictures.extend_from_slice(&png_blip(&png));
    let run = run(ppt_file(Spec::default(), Some(pictures)));
    let children: Vec<(&str, String, &[u8])> = run
        .children
        .entries
        .iter()
        .map(|(name, relation, data)| {
            (
                name.as_str(),
                serde_json::to_string(relation).expect("关系"),
                data.as_slice(),
            )
        })
        .collect();
    assert_eq!(children.len(), 2);
    assert_eq!(children[0].0, "Pictures/image1.png");
    assert_eq!(children[0].1, "\"embedded_image\"");
    assert_eq!(children[0].2, png.as_slice());
    assert_eq!(children[1].0, "ExOleObjStg/1/vpn.txt");
    assert_eq!(children[1].1, "\"embedded_object\"");
    assert_eq!(children[1].2, b"vpn=on");
    let refs: Vec<(String, &str)> = run
        .refs
        .iter()
        .map(|(kind, target)| (serde_json::to_string(kind).expect("类型"), target.as_str()))
        .collect();
    assert_eq!(
        refs,
        [(
            serde_json::to_string(&ExternalRefKind::Hyperlink).expect("类型"),
            "http://intranet.example/wiki"
        )]
    );
}

#[test]
fn prs_003_ppt_record_length_out_of_bounds_keeps_going() {
    let run = run(ppt_file(
        Spec {
            corrupt: true,
            ..Spec::default()
        },
        None,
    ));
    assert!(has(&run, QualityFlag::PartialFailure));
    assert!(!has(&run, QualityFlag::UnparsedFormat));
    let blocks = slide_blocks(&run.blocks);
    // 越界的那条之前的形状、其余幻灯片与备注照常读出
    assert_eq!(
        blocks,
        [
            (1, "heading", "季度汇报", false),
            (1, "paragraph", "正文第一段", false),
            (1, "paragraph", "正文第二段", false),
            (1, "paragraph", "文本框里的口令：abc123", false),
            (1, "notes", "备注：演讲时别念密码", false),
            (2, "heading", "Hidden title", true),
            (2, "paragraph", "隐藏页内容", true),
        ]
    );
}

#[test]
fn prs_006_ppt_encrypted_is_identified_not_parsed() {
    let run = run(ppt_file(
        Spec {
            encrypted: true,
            ..Spec::default()
        },
        None,
    ));
    assert!(has(&run, QualityFlag::Encrypted));
    assert!(!has(&run, QualityFlag::UnparsedFormat));
    assert!(slide_blocks(&run.blocks).is_empty());
    assert!(
        run.blocks
            .iter()
            .any(|block| matches!(&block.kind, BlockKind::Metadata { name } if name == "office.encryption.detected"))
    );
}

#[test]
fn prs_003_ppt_unreadable_structure_falls_back_to_strings() {
    let mut stream = vec![0xFF_u8; 16];
    stream.extend_from_slice(b"ftp://backup:Passw0rd@10.0.0.5 ");
    stream.extend_from_slice(&[0xFF; 3]);
    stream.extend("备份服务器口令".encode_utf16().flat_map(u16::to_le_bytes));
    stream.extend_from_slice(&[0xFF; 9]);
    let run = run(ole_of(&[("PowerPoint Document", stream)]));
    assert!(has(&run, QualityFlag::UnparsedFormat));
    assert!(has(&run, QualityFlag::PartialFailure));
    let all: String = run
        .blocks
        .iter()
        .filter(|block| block.origin == TextOrigin::Strings)
        .map(|block| block.text.as_str())
        .collect();
    assert!(all.contains("ftp://backup:Passw0rd@10.0.0.5"));
    assert!(all.contains("备份服务器口令"));
}
