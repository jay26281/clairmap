//! doc 解析器的单元测试：在内存里按 [MS-DOC] 拼最小的 Word 97 文档（FIB、表流、分段表、PAPX 页），跑解析器，检查块、
//! 外部引用、质量标记与子文件。

use clairmap_contracts::ir::{BlockKind, ChildRelation, ExternalRefKind, QualityFlag, TextOrigin};
use clairmap_contracts::worker::WireBlock;

use super::super::legacy::test_support::{ole_of, png_blip, property_set, tiny_png};
use super::super::office::test_support::{Run, kind, run_bytes};

/// 一段正文：UTF-16 或压缩的 8 位字符。
enum Chunk<'a> {
    Wide(&'a str),
    Narrow(&'a [u8]),
}

/// 段落标记的属性：样式号、在表格里、行尾、列表。
#[derive(Clone, Copy, Default)]
struct Para {
    istd: u16,
    in_table: bool,
    row_end: bool,
    list: bool,
}

/// 拼文档用的参数。
#[derive(Default)]
struct Spec<'a> {
    /// 各子文档的字符数（FIB 里 ccpText 起的八项）；`ccp[0]` 为 0 时取剩下的全部正文。
    ccp: [u32; 8],
    /// 每个段落标记（0x0D / 0x07）的属性，按出现顺序；为空时不写 PAPX。
    paras: Vec<Para>,
    /// 批注：`PlcfandTxt` 的 CP 边界、作者。
    comments: Option<(Vec<u32>, Vec<&'a str>)>,
    encrypted: bool,
    /// 额外的流。
    extra: Vec<(&'a str, Vec<u8>)>,
}

const TEXT_START: usize = 0x400;

/// 拼一份 Word 97 文档：正文按 `chunks` 顺序排在 0x400 起，每段一个分段表项。
fn word_doc(chunks: &[Chunk<'_>], spec: Spec<'_>) -> Vec<u8> {
    let mut wd = vec![0_u8; TEXT_START];
    // (起始 CP, fc 字段)
    let mut pieces: Vec<(u32, u32)> = Vec::new();
    // 每个段落标记的 FC 与宽度
    let mut marks: Vec<(u32, u32)> = Vec::new();
    let mut cp = 0_u32;
    for chunk in chunks {
        let at = wd.len() as u32;
        match chunk {
            Chunk::Wide(text) => {
                let units: Vec<u16> = text.encode_utf16().collect();
                for (index, unit) in units.iter().enumerate() {
                    if *unit == 0x0D || *unit == 0x07 {
                        marks.push((at + 2 * index as u32, 2));
                    }
                    wd.extend_from_slice(&unit.to_le_bytes());
                }
                pieces.push((cp, at));
                cp += units.len() as u32;
            }
            Chunk::Narrow(bytes) => {
                for (index, byte) in bytes.iter().enumerate() {
                    if *byte == 0x0D || *byte == 0x07 {
                        marks.push((at + index as u32, 1));
                    }
                }
                wd.extend_from_slice(bytes);
                pieces.push((cp, (at * 2) | 0x4000_0000));
                cp += bytes.len() as u32;
            }
        }
        if wd.len() % 2 == 1 {
            wd.push(0);
        }
    }
    let mut fclcb = vec![(0_u32, 0_u32); 93];
    let mut table: Vec<u8> = Vec::new();
    if spec.encrypted {
        // EncryptionVersionInfo 1.1（RC4）
        table.extend_from_slice(&[1, 0, 1, 0]);
        table.extend_from_slice(&[0; 48]);
    }
    let mut put = |table: &mut Vec<u8>, index: usize, data: Vec<u8>| {
        fclcb[index] = (table.len() as u32, data.len() as u32);
        table.extend_from_slice(&data);
    };
    // STSH：样式 0 为 Normal（sti 0），样式 1 为标题 1（sti 1）
    let mut stsh = 18_u16.to_le_bytes().to_vec();
    let mut stshi = vec![0_u8; 18];
    stshi[0..2].copy_from_slice(&2_u16.to_le_bytes());
    stsh.extend_from_slice(&stshi);
    for sti in [0_u16, 1] {
        stsh.extend_from_slice(&10_u16.to_le_bytes());
        let mut std = sti.to_le_bytes().to_vec();
        std.extend_from_slice(&[0; 8]);
        stsh.extend_from_slice(&std);
    }
    put(&mut table, 1, stsh);
    // PAPX：一页 FKP，每个段落标记一个区间
    if !spec.paras.is_empty() {
        while !wd.len().is_multiple_of(512) {
            wd.push(0);
        }
        let pn = (wd.len() / 512) as u32;
        let mut page = vec![0_u8; 512];
        let count = marks.len();
        assert!(count <= 20, "测试文档的段落太多");
        let mut boundaries = vec![TEXT_START as u32];
        for (fc, width) in &marks {
            boundaries.push(fc + width);
        }
        for (index, fc) in boundaries.iter().enumerate() {
            page[4 * index..4 * index + 4].copy_from_slice(&fc.to_le_bytes());
        }
        let mut free = 510_usize;
        for (index, para) in spec.paras.iter().enumerate().take(count) {
            let mut grpprl = para.istd.to_le_bytes().to_vec();
            if para.in_table {
                grpprl.extend_from_slice(&[0x16, 0x24, 1]);
            }
            if para.row_end {
                grpprl.extend_from_slice(&[0x48, 0x24, 1]);
            }
            if para.list {
                grpprl.extend_from_slice(&[0x0B, 0x46, 1, 0, 0x0A, 0x26, 1]);
            }
            if grpprl.len() % 2 == 1 {
                grpprl.push(0);
            }
            let mut papx = vec![0_u8, (grpprl.len() / 2) as u8];
            papx.extend_from_slice(&grpprl);
            free -= papx.len();
            free -= free % 2;
            page[free..free + papx.len()].copy_from_slice(&papx);
            page[4 * (count + 1) + 13 * index] = (free / 2) as u8;
        }
        page[511] = count as u8;
        wd.extend_from_slice(&page);
        let mut plc = Vec::new();
        plc.extend_from_slice(&(TEXT_START as u32).to_le_bytes());
        plc.extend_from_slice(&boundaries.last().copied().unwrap_or(0).to_le_bytes());
        plc.extend_from_slice(&pn.to_le_bytes());
        put(&mut table, 13, plc);
    }
    // 批注
    if let Some((bounds, authors)) = &spec.comments {
        let mut txt = Vec::new();
        for bound in bounds {
            txt.extend_from_slice(&bound.to_le_bytes());
        }
        put(&mut table, 5, txt);
        let count = bounds.len() - 1;
        let mut reference = Vec::new();
        for index in 0..=count {
            reference.extend_from_slice(&(index as u32).to_le_bytes());
        }
        for index in 0..count {
            let mut atrd = vec![0_u8; 30];
            atrd[20..22].copy_from_slice(&(index as u16).to_le_bytes());
            reference.extend_from_slice(&atrd);
        }
        put(&mut table, 4, reference);
        let mut owners = Vec::new();
        for author in authors {
            let units: Vec<u16> = author.encode_utf16().collect();
            owners.extend_from_slice(&(units.len() as u16).to_le_bytes());
            owners.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
        }
        put(&mut table, 36, owners);
    }
    // CLX：一个 PlcPcd
    let mut plc = Vec::new();
    for (start, _) in &pieces {
        plc.extend_from_slice(&start.to_le_bytes());
    }
    plc.extend_from_slice(&cp.to_le_bytes());
    for (_, fc) in &pieces {
        plc.extend_from_slice(&0_u16.to_le_bytes());
        plc.extend_from_slice(&fc.to_le_bytes());
        plc.extend_from_slice(&0_u16.to_le_bytes());
    }
    let mut clx = vec![0x02];
    clx.extend_from_slice(&(plc.len() as u32).to_le_bytes());
    clx.extend_from_slice(&plc);
    put(&mut table, 33, clx);

    // FIB
    let mut ccp = spec.ccp;
    if ccp[0] == 0 {
        ccp[0] = cp - ccp[1..].iter().sum::<u32>();
    }
    let mut flags = 0x0200_u16;
    if spec.encrypted {
        flags |= 0x0100;
    }
    let mut fib = Vec::new();
    fib.extend_from_slice(&0xA5EC_u16.to_le_bytes());
    fib.extend_from_slice(&0x00C1_u16.to_le_bytes());
    fib.extend_from_slice(&0_u16.to_le_bytes());
    fib.extend_from_slice(&0x0804_u16.to_le_bytes());
    fib.extend_from_slice(&0_u16.to_le_bytes());
    fib.extend_from_slice(&flags.to_le_bytes());
    fib.resize(32, 0);
    fib.extend_from_slice(&14_u16.to_le_bytes());
    fib.extend_from_slice(&[0; 28]);
    fib.extend_from_slice(&22_u16.to_le_bytes());
    let mut lw = [0_u32; 22];
    lw[0] = wd.len() as u32;
    lw[3..11].copy_from_slice(&ccp);
    for value in lw {
        fib.extend_from_slice(&value.to_le_bytes());
    }
    fib.extend_from_slice(&93_u16.to_le_bytes());
    for (fc, lcb) in &fclcb {
        fib.extend_from_slice(&fc.to_le_bytes());
        fib.extend_from_slice(&lcb.to_le_bytes());
    }
    fib.extend_from_slice(&0_u16.to_le_bytes());
    assert!(fib.len() <= TEXT_START);
    wd[..fib.len()].copy_from_slice(&fib);

    let mut streams = vec![("WordDocument", wd), ("1Table", table)];
    streams.extend(spec.extra);
    ole_of(&streams)
}

fn run(data: Vec<u8>) -> Run {
    run_bytes(super::parse, data, "doc")
}

fn texts_of(blocks: &[WireBlock], pick: impl Fn(&BlockKind) -> bool) -> Vec<&str> {
    blocks
        .iter()
        .filter(|block| pick(&block.kind))
        .map(|block| block.text.as_str())
        .collect()
}

fn paragraphs(blocks: &[WireBlock]) -> Vec<&str> {
    texts_of(blocks, |kind| matches!(kind, BlockKind::Paragraph))
}

fn has(run: &Run, flag: QualityFlag) -> bool {
    run.outcome.quality.contains(&flag)
}

#[test]
fn prs_003_doc_paragraphs_from_utf16_and_8bit_pieces() {
    let data = word_doc(
        &[
            Chunk::Wide("运维手册\r数据库口令：Kx#2024，请妥善保管。\r"),
            Chunk::Narrow(b"admin \x93quoted\x94 \x96 caf\xe9\r"),
            Chunk::Wide("第三段\x0b换行\r"),
        ],
        Spec {
            paras: vec![
                Para {
                    istd: 1,
                    ..Para::default()
                },
                Para::default(),
                Para {
                    list: true,
                    ..Para::default()
                },
                Para::default(),
            ],
            ..Spec::default()
        },
    );
    let run = run(data);
    assert!(run.outcome.quality.is_empty(), "不该有质量问题");
    let heading = texts_of(&run.blocks, |kind| {
        matches!(kind, BlockKind::Heading { level: 1 })
    });
    assert_eq!(heading, ["运维手册"]);
    assert_eq!(
        paragraphs(&run.blocks),
        ["数据库口令：Kx#2024，请妥善保管。", "第三段\n换行"]
    );
    // 8 位分段按 CP1252 的特殊表解码
    let list = texts_of(&run.blocks, |kind| {
        matches!(kind, BlockKind::ListItem { level: 1 })
    });
    assert_eq!(list, ["admin \u{201c}quoted\u{201d} \u{2013} caf\u{e9}"]);
    let block = run
        .blocks
        .iter()
        .find(|block| block.text == "第三段\n换行")
        .expect("块");
    assert_eq!(block.locator.member.as_deref(), Some("WordDocument/main"));
    assert_eq!(block.origin, TextOrigin::Native);
}

#[test]
fn prs_003_doc_table_rows_from_cell_marks_with_paragraph_properties() {
    let cell = Para {
        in_table: true,
        ..Para::default()
    };
    let row_end = Para {
        in_table: true,
        row_end: true,
        ..Para::default()
    };
    let data = word_doc(
        &[Chunk::Wide(
            "前言\r账号\x07口令\x07\x07root\r第二行\x07\x07\x07之后\r",
        )],
        Spec {
            paras: vec![
                Para::default(),
                cell,
                cell,
                row_end,
                cell,
                cell,
                cell,
                row_end,
                Para::default(),
            ],
            ..Spec::default()
        },
    );
    let run = run(data);
    assert!(run.outcome.quality.is_empty(), "不该有质量问题");
    let table = run
        .blocks
        .iter()
        .find(|block| matches!(block.kind, BlockKind::Table { .. }))
        .expect("表格");
    assert_eq!(
        kind(&table.kind),
        kind(&BlockKind::Table {
            rows: 2,
            columns: 2
        })
    );
    let cells: Vec<(u32, u32, &str)> = run
        .blocks
        .iter()
        .filter_map(|block| match block.kind {
            BlockKind::TableCell { row, column, .. } => Some((row, column, block.text.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(
        cells,
        [(0, 0, "账号"), (0, 1, "口令"), (1, 0, "root\n第二行")]
    );
    assert_eq!(paragraphs(&run.blocks), ["前言", "之后"]);
}

#[test]
fn prs_003_doc_table_rows_inferred_without_paragraph_properties() {
    let data = word_doc(
        &[Chunk::Wide("A1\x07B1\x07\x07A2\x07B2\x07\x07之后\r")],
        Spec::default(),
    );
    let run = run(data);
    let table = run
        .blocks
        .iter()
        .find(|block| matches!(block.kind, BlockKind::Table { .. }))
        .expect("表格");
    assert_eq!(
        kind(&table.kind),
        kind(&BlockKind::Table {
            rows: 2,
            columns: 2
        })
    );
    let cells = texts_of(&run.blocks, |kind| {
        matches!(kind, BlockKind::TableCell { .. })
    });
    assert_eq!(cells, ["A1", "B1", "A2", "B2"]);
    assert_eq!(paragraphs(&run.blocks), ["之后"]);
    // 没有段落属性：行是推断出来的，标 partial_failure
    assert!(has(&run, QualityFlag::PartialFailure));
}

#[test]
fn prs_005_doc_field_result_kept_and_targets_recorded_not_fetched() {
    let data = word_doc(
        &[Chunk::Wide(concat!(
            "见\u{13} HYPERLINK \"http://intranet.example/login\" \\o \"提示\" \u{14}内网登录页\u{15}。\r",
            "\u{13}INCLUDEPICTURE \"\\\\\\\\fileserver\\\\share\\\\logo.png\" \\d\u{14}\u{15}图\r",
            "\u{13} INCLUDETEXT \"http://intranet.example/inc.docx\" \u{14}\u{13} PAGE \u{14}3\u{15}\u{15}结束\r",
        ))],
        Spec::default(),
    );
    let run = run(data);
    assert_eq!(paragraphs(&run.blocks), ["见内网登录页。", "图", "3结束"]);
    let refs: Vec<(String, &str)> = run
        .refs
        .iter()
        .map(|(kind, target)| (serde_json::to_string(kind).expect("类型"), target.as_str()))
        .collect();
    let wanted = [
        (ExternalRefKind::Hyperlink, "http://intranet.example/login"),
        (ExternalRefKind::UncPath, "\\\\fileserver\\share\\logo.png"),
        (ExternalRefKind::Other, "http://intranet.example/inc.docx"),
    ];
    let wanted: Vec<(String, &str)> = wanted
        .iter()
        .map(|(kind, target)| (serde_json::to_string(kind).expect("类型"), *target))
        .collect();
    assert_eq!(refs, wanted);
    // 只记录，不取：没有任何子文件
    assert!(run.children.entries.is_empty());
}

#[test]
fn prs_006_doc_rc4_encrypted_is_identified_not_decrypted() {
    let data = word_doc(
        &[Chunk::Wide("不该被读出的密文\r")],
        Spec {
            encrypted: true,
            ..Spec::default()
        },
    );
    let run = run(data);
    assert!(has(&run, QualityFlag::Encrypted));
    assert!(!has(&run, QualityFlag::UnparsedFormat));
    assert!(paragraphs(&run.blocks).is_empty());
    let version = run
        .blocks
        .iter()
        .find(|block| {
            matches!(&block.kind, BlockKind::Metadata { name } if name == "office.encryption.version")
        })
        .expect("加密方式");
    assert_eq!(version.text, "rc4");
}

#[test]
fn prs_003_doc_corrupt_fib_falls_back_to_strings() {
    let mut wd = vec![0x12_u8, 0x34, 0xFF, 0x00, 0x01];
    wd.extend_from_slice(b"root:Toor#2023 ");
    wd.extend_from_slice(&[0, 0, 0xFF]);
    wd.extend(
        "服务器管理员口令为Secret#123"
            .encode_utf16()
            .flat_map(u16::to_le_bytes),
    );
    wd.extend_from_slice(&[0xFF; 7]);
    let data = ole_of(&[("WordDocument", wd), ("1Table", vec![0; 16])]);
    let run = run(data);
    assert!(has(&run, QualityFlag::UnparsedFormat));
    assert!(has(&run, QualityFlag::PartialFailure));
    let strings: Vec<&WireBlock> = run
        .blocks
        .iter()
        .filter(|block| block.origin == TextOrigin::Strings)
        .collect();
    let all: String = strings.iter().map(|block| block.text.as_str()).collect();
    assert!(all.contains("root:Toor#2023"));
    assert!(all.contains("服务器管理员口令为Secret#123"));
    assert_eq!(strings[0].locator.member.as_deref(), Some("WordDocument"));
}

#[test]
fn prs_004_doc_footnotes_and_comments_with_author() {
    // 正文 5 个字符、脚注 8 个、批注 12 个（两条）
    let data = word_doc(
        &[Chunk::Wide(
            "正文段落\r脚注：备用口令\r\u{5}第一条批注\r\u{5}第二条\r",
        )],
        Spec {
            ccp: [5, 8, 0, 0, 12, 0, 0, 0],
            comments: Some((vec![0, 7, 12], vec!["张三", "李四"])),
            ..Spec::default()
        },
    );
    let run = run(data);
    assert_eq!(paragraphs(&run.blocks), ["正文段落", "脚注：备用口令"]);
    let footnote = run
        .blocks
        .iter()
        .find(|block| block.text == "脚注：备用口令")
        .expect("脚注");
    assert_eq!(
        footnote.locator.member.as_deref(),
        Some("WordDocument/footnotes")
    );
    let comments: Vec<(Option<String>, &str)> = run
        .blocks
        .iter()
        .filter_map(|block| match &block.kind {
            BlockKind::Comment { author } => Some((author.clone(), block.text.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(
        comments,
        [
            (Some("张三".to_owned()), "第一条批注"),
            (Some("李四".to_owned()), "第二条"),
        ]
    );
}

#[test]
fn prs_010_doc_pictures_objects_macros_and_properties() {
    let png = tiny_png(7);
    let mut data_stream = vec![0_u8; 68];
    data_stream.extend_from_slice(&png_blip(&png));
    let mut native = Vec::new();
    native.extend_from_slice(&0_u32.to_le_bytes());
    native.extend_from_slice(&2_u16.to_le_bytes());
    native.extend_from_slice(b"accounts.txt\0C:\\tmp\\accounts.txt\0");
    native.extend_from_slice(&[0; 8]);
    native.extend_from_slice(b"C:\\temp\\accounts.txt\0");
    native.extend_from_slice(&9_u32.to_le_bytes());
    native.extend_from_slice(b"user:pass");
    let summary = property_set(
        [
            0xE0, 0x85, 0x9F, 0xF2, 0xF9, 0x4F, 0x68, 0x10, 0xAB, 0x91, 0x08, 0x00, 0x2B, 0x27,
            0xB3, 0xD9,
        ],
        &[(2, "移交清单"), (4, "王五")],
    );
    let data = word_doc(
        &[Chunk::Wide("正文\r")],
        Spec {
            extra: vec![
                ("Data", data_stream),
                ("ObjectPool/_1234/\u{1}Ole10Native", native),
                ("ObjectPool/_1234/\u{1}CompObj", vec![0; 8]),
                ("Macros/PROJECT", b"ID=\"{x}\"".to_vec()),
                ("\u{5}SummaryInformation", summary),
            ],
            ..Spec::default()
        },
    );
    let run = run(data);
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
    let image = serde_json::to_string(&ChildRelation::EmbeddedImage).expect("关系");
    let object = serde_json::to_string(&ChildRelation::EmbeddedObject).expect("关系");
    assert_eq!(
        children,
        [
            ("Data/image1.png", image, png.as_slice()),
            (
                "ObjectPool/_1234/accounts.txt",
                object,
                b"user:pass".as_slice()
            ),
        ]
    );
    // 图片占位块指向回传的图片；每个子文件一个 member 块
    let placeholder = run
        .blocks
        .iter()
        .find(|block| matches!(block.kind, BlockKind::Image { .. }))
        .expect("图片占位");
    let BlockKind::Image { child_sha256, .. } = &placeholder.kind else {
        unreachable!("上面按 Image 找的");
    };
    assert_eq!(
        child_sha256.as_deref(),
        Some(crate::input::sha256_hex(&png).as_str())
    );
    let members = texts_of(&run.blocks, |kind| matches!(kind, BlockKind::Member { .. }));
    assert_eq!(
        members,
        ["Data/image1.png", "ObjectPool/_1234/accounts.txt"]
    );
    let metadata = |wanted: &str| {
        run.blocks
            .iter()
            .find(|block| matches!(&block.kind, BlockKind::Metadata { name } if name == wanted))
            .map(|block| block.text.as_str())
    };
    assert_eq!(metadata("has_macros"), Some("true"));
    assert_eq!(metadata("title"), Some("移交清单"));
    assert_eq!(metadata("author"), Some("王五"));
}

#[test]
fn prs_003_doc_garbage_input_reports_partial_failure() {
    let run = run(b"not an ole file at all".to_vec());
    assert!(has(&run, QualityFlag::PartialFailure));
    assert!(run.blocks.is_empty());
}
