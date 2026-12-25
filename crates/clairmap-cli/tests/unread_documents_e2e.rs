//! 没读全、没算风险的资料照实写（FND-001）：用生产 worker 走各种没读全、没读成的情形，核对人读输出与 JSON。

mod common;

use std::fmt::Write as _;
use std::path::PathBuf;

use common::{Sandbox, write_file};

fn production_worker() -> Option<PathBuf> {
    let worker = std::env::var_os("CLAIRMAP_TEST_PROD_WORKER_EXE").map(PathBuf::from);
    if worker.is_none() {
        eprintln!("跳过：未设置 CLAIRMAP_TEST_PROD_WORKER_EXE");
    }
    worker
}

fn assert_text(sandbox: &Sandbox, parts: &[&str]) {
    for args in [
        &["pipeline", "status"][..],
        &["pipeline", "run"],
        &["finding", "list"],
        &["finding", "run"],
    ] {
        let text = sandbox.run(args).success().combined();
        for part in parts {
            assert!(text.contains(part), "{args:?} 缺“{part}”\n{text}");
        }
        assert!(
            !text.lines().any(|line| {
                line.starts_with("风险 · 已追平 ·")
                    && parts.iter().any(|part| part.contains("没有算风险"))
            }),
            "{args:?} 只写了已追平\n{text}"
        );
    }
}

// REQ: FND-001（输出上限 1 MB、5.8 MB 以上的文本：头一次导入就只读了一部分）
#[test]
fn fnd_001_a_text_file_cut_at_the_output_limit_says_its_risk_was_not_analyzed() {
    let Some(worker) = production_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("unread-truncated", &worker);
    sandbox.init();
    sandbox
        .run(&["config", "set", "sandbox.max_output_mb", "1"])
        .success();
    let mut body = String::from("虚构日志\n\n\npassword=Synthetic-Cut-7319!\n");
    let mut line = 0_u32;
    while body.len() < 6_000_000 {
        let _ = writeln!(body, "{line:08} 虚构的普通日志行，没有要找的东西");
        line += 1;
    }
    let big = write_file(&sandbox.src(), "big.txt", body.as_bytes());
    sandbox.import_ok(&[&big], &[]);
    let status = sandbox.json_data(&["pipeline", "status"]);
    assert_eq!(status["unpublished"]["not_analyzed"], 1, "{status}");
    assert_eq!(
        status["unpublished"]["documents"][0]["reason"],
        "partial_parse"
    );
    assert_text(
        &sandbox,
        &["有 1 份资料没有算风险", "big.txt", "只读了一部分"],
    );
}

// REQ: FND-001（关着识别导入一份扫描件）
#[test]
fn fnd_001_an_image_imported_without_ocr_says_so_with_the_command_to_catch_up() {
    let Some(worker) = production_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("unread-image", &worker);
    sandbox.init();
    let scan = write_file(
        &sandbox.src(),
        "scan.png",
        include_bytes!("../../clairmap-worker/tests/data/image/ocr-lines.png"),
    );
    sandbox.import_ok(&[&scan], &["--no-ocr"]);
    let list = sandbox.json_data(&["finding", "list"]);
    assert_eq!(list["coverage"]["ocr_skipped"]["total"], 1, "{list}");
    assert_text(
        &sandbox,
        &[
            "有 1 份资料的图片没有识别",
            "scan.png",
            "clairmap parse run --ocr-pending",
        ],
    );
}

// REQ: FND-001（一份坏的 PDF、一份程序：没读成的说清楚，还不支持的另起一行；只有程序时不写没有发现）
#[test]
fn fnd_001_unread_files_are_named_and_never_reported_as_no_findings() {
    let Some(worker) = production_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("unread-files", &worker);
    sandbox.init();
    let exe = write_file(
        &sandbox.src(),
        "tool.exe",
        b"MZ\x90\0\x03\0\0\0\x04\0\0\0\xff\xff\0\0",
    );
    sandbox.import(&[&exe], &[]);
    let text = sandbox.run(&["finding", "list"]).success().combined();
    assert!(text.contains("另有 1 份是还不支持的格式，没有读"), "{text}");
    assert!(!text.contains("没有匹配的风险发现"), "{text}");
    let pdf = write_file(
        &sandbox.src(),
        "broken.pdf",
        b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog\n",
    );
    sandbox.import(&[&pdf], &[]);
    let status = sandbox.json_data(&["pipeline", "status"]);
    assert_eq!(status["not_read"]["parse_failed"], 1, "{status}");
    assert_eq!(status["not_read"]["unsupported"], 1, "{status}");
    assert_text(
        &sandbox,
        &[
            "有 1 份资料没读成，没有算风险：解析失败 1 份",
            "broken.pdf",
            "clairmap parse status --failed",
            "另有 1 份是还不支持的格式，没有读",
            "tool.exe",
        ],
    );
}

// REQ: FND-001（两份加密的压缩包，给口令之前：写等口令 2 份，不写没有发现）
#[test]
fn fnd_001_encrypted_archives_waiting_for_a_password_are_counted() {
    let Some(worker) = production_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("unread-encrypted", &worker);
    sandbox.init();
    let archive = include_bytes!(
        "../../../testdata/corpus/civil-aviation/归档/C检资料/B-Q306 C检外委进场人员与工卡包（加密）.zip"
    );
    let first = write_file(&sandbox.src(), "a.zip", archive);
    // 这个包末尾有注释，只改注释的最后一个字节，就是另一份资料。
    let mut other = archive.to_vec();
    if let Some(last) = other.last_mut() {
        *last = b'.';
    }
    let second = write_file(&sandbox.src(), "b.zip", &other);
    sandbox.import(&[&first, &second], &[]);
    let status = sandbox.json_data(&["pipeline", "status"]);
    assert_eq!(status["not_read"]["awaiting_password"], 2, "{status}");
    assert_eq!(status["not_read"]["total"], 2, "{status}");
    // 填错两次，每次都换了一代；命令行每条命令都是新起的程序，等于重启后再看。
    for secret in [None, Some("wrong-one"), Some("wrong-two")] {
        if let Some(secret) = secret {
            let added = sandbox
                .run_stdin(
                    &["password", "add", "--stdin", "--json"],
                    format!("{secret}\n").as_bytes(),
                )
                .success()
                .data();
            assert_eq!(added["requeued"], 2, "{added}");
        }
        let status = sandbox.json_data(&["pipeline", "status"]);
        assert_eq!(status["not_read"]["awaiting_password"], 2, "{status}");
        assert_text(
            &sandbox,
            &[
                "有 2 份资料没读成，没有算风险：等口令 2 份",
                "a.zip",
                "b.zip",
            ],
        );
        let text = sandbox.run(&["finding", "list"]).success().combined();
        assert!(!text.contains("没有匹配的风险发现"), "{text}");
    }
}

/// 只有一个成员、不压缩的 zip。
fn stored_zip(name: &str, body: &[u8]) -> Vec<u8> {
    let mut crc = u32::MAX;
    for byte in body {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
        }
    }
    let size = u32::try_from(body.len()).unwrap();
    let mut common = vec![20, 0, 0, 0, 0, 0, 0, 0, 0x21, 0x5A];
    for value in [!crc, size, size] {
        common.extend(value.to_le_bytes());
    }
    common.extend(u16::try_from(name.len()).unwrap().to_le_bytes());
    common.extend([0, 0]);
    let mut out = b"PK\x03\x04".to_vec();
    out.extend(&common);
    out.extend(name.as_bytes());
    out.extend(body);
    let start = u32::try_from(out.len()).unwrap();
    out.extend(b"PK\x01\x02\x14\0");
    out.extend(&common);
    out.extend([0; 14]);
    out.extend(name.as_bytes());
    let length = u32::try_from(out.len()).unwrap() - start;
    out.extend(b"PK\x05\x06\0\0\0\0\x01\0\x01\0");
    out.extend(length.to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend([0, 0]);
    out
}

/// 目录里的一项：名字、上一级的序号、内容（没有内容的是存储）。
type OleEntry<'a> = (&'a str, usize, Option<Vec<u8>>);

/// 拼一份 OLE 复合文档。内容都放在小流里，合计至多 8 KB；同一级的项按名字长短、再按字母排好。
fn ole(entries: &[OleEntry<'_>]) -> Vec<u8> {
    const END: u32 = 0xFFFF_FFFE;
    const NONE: u32 = u32::MAX;
    fn le(values: &[u32]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect()
    }
    let (mut mini, mut mini_fat) = (Vec::new(), Vec::new());
    let mut spots = Vec::new();
    for (_, _, body) in entries {
        let start = u32::try_from(mini_fat.len()).unwrap();
        let Some(body) = body else {
            spots.push((0, 0));
            continue;
        };
        spots.push((start, u32::try_from(body.len()).unwrap()));
        mini.extend(body);
        mini.resize(mini.len().next_multiple_of(64), 0);
        while mini_fat.len() * 64 < mini.len() {
            mini_fat.push(u32::try_from(mini_fat.len()).unwrap() + 1);
        }
        *mini_fat.last_mut().unwrap() = END;
    }
    assert!(mini_fat.len() <= 128);
    let mini_len = u32::try_from(mini.len()).unwrap();
    mini.resize(mini.len().next_multiple_of(512), 0);
    mini_fat.resize(128, NONE);

    let mut directory = Vec::new();
    let all = entries.len() + 1;
    for index in 0..all.next_multiple_of(4) {
        // 0 是根；同一级的只用右兄弟串起来。
        let parent = (index > 0 && index < all).then(|| entries[index - 1].1);
        let next =
            parent.and_then(|parent| (index + 1..all).find(|other| entries[other - 1].1 == parent));
        let child = (1..all).find(|other| entries[other - 1].1 == index);
        let link = |to: Option<usize>| to.map_or(NONE, |to| u32::try_from(to).unwrap());
        let (name, kind, (start, len)) = match index {
            0 => (
                "Root Entry",
                5,
                (if mini_len == 0 { END } else { 3 }, mini_len),
            ),
            _ if index >= all => ("", 0, (0, 0)),
            _ => {
                let (name, _, body) = &entries[index - 1];
                (*name, if body.is_some() { 2 } else { 1 }, spots[index - 1])
            }
        };
        let mut units: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let name_len = if name.is_empty() { 0 } else { units.len() + 2 };
        units.resize(64, 0);
        directory.extend(units);
        directory.extend(u16::try_from(name_len).unwrap().to_le_bytes());
        directory.extend([kind, 1]);
        directory.extend(le(&[NONE, link(next), link(child)]));
        directory.extend([0; 36]);
        directory.extend(le(&[start, len, 0]));
    }
    // 扇区：0 是 FAT，1 是小 FAT，2 空着，3 起是小流，再后面是目录。
    let mini_sectors = u32::try_from(mini.len() / 512).unwrap();
    let directory_at = 3 + mini_sectors;
    let sectors = directory_at + u32::try_from(directory.len() / 512).unwrap();
    let mut fat = vec![0xFFFF_FFFD, END, NONE];
    for sector in 3..sectors {
        let last = sector + 1 == directory_at || sector + 1 == sectors;
        fat.push(if last { END } else { sector + 1 });
    }
    fat.resize(128, NONE);

    let mut out = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    out.extend([0; 16]);
    out.extend([0x3E, 0, 3, 0, 0xFE, 0xFF, 9, 0, 6, 0]);
    out.extend([0; 10]);
    out.extend(le(&[1, directory_at, 0, 4096, 1, 1, END, 0, 0]));
    out.resize(512, 0xFF);
    out.extend(le(&fat));
    out.extend(le(&mini_fat));
    out.extend([0; 512]);
    out.extend(mini);
    out.extend(directory);
    out
}

/// 旧版 Word 文档，正文为空，带一个宏模块；`encrypted` 时按 RC4 加密标出，正文读不了。
fn macro_doc(encrypted: bool, code: &str) -> Vec<u8> {
    /// MS-OVBA 的压缩格式，只用原样的字节。
    fn packed(data: &[u8]) -> Vec<u8> {
        assert!(data.len() <= 3000);
        let mut chunk = Vec::new();
        for eight in data.chunks(8) {
            chunk.push(0);
            chunk.extend(eight);
        }
        let mut out = vec![1];
        out.extend((0xB000 | u16::try_from(chunk.len() - 1).unwrap()).to_le_bytes());
        out.extend(chunk);
        out
    }
    fn record(id: u16, body: &[u8]) -> Vec<u8> {
        let mut out = id.to_le_bytes().to_vec();
        out.extend(u32::try_from(body.len()).unwrap().to_le_bytes());
        out.extend(body);
        out
    }
    let wide = |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };
    let dir: Vec<u8> = [
        record(0x01, &1_u32.to_le_bytes()),
        record(0x02, &0x0409_u32.to_le_bytes()),
        record(0x14, &0x0409_u32.to_le_bytes()),
        record(0x03, &1252_u16.to_le_bytes()),
        record(0x04, b"Project"),
        record(0x05, b""),
        record(0x40, b""),
        record(0x06, b""),
        record(0x3D, b""),
        record(0x07, &[0; 4]),
        record(0x08, &[0; 4]),
        [&[9, 0, 4, 0, 0, 0][..], &[1, 0, 0, 0, 1, 0]].concat(),
        record(0x0C, b""),
        record(0x3C, b""),
        record(0x0F, &1_u16.to_le_bytes()),
        record(0x13, &[0xFF, 0xFF]),
        record(0x19, b"Module1"),
        record(0x47, &wide("Module1")),
        record(0x1A, b"Module1"),
        record(0x32, &wide("Module1")),
        record(0x1C, b""),
        record(0x48, b""),
        record(0x31, &[0; 4]),
        record(0x1E, &[0; 4]),
        record(0x2C, &[0xFF, 0xFF]),
        record(0x21, b""),
        record(0x2B, b""),
        record(0x10, b""),
    ]
    .concat();

    // FIB：Word 97，正文只有一个段落标记，和存空文件时一样；表流里只有加密头，或一段的分段表与空的段落属性表。
    let table = if encrypted {
        [&[1, 0, 1, 0][..], &[0; 48]].concat()
    } else {
        {
            let mut table = vec![2, 16, 0, 0, 0];
            table.extend([0, 0, 0, 0, 1, 0, 0, 0]);
            table.extend([0, 0, 0, 8, 0, 0x40, 0, 0]);
            table.extend([0; 12]);
            table
        }
    };
    let mut fib = Vec::new();
    let flags = if encrypted { 0x0300_u16 } else { 0x0200 };
    for value in [0xA5EC, 0x00C1, 0, 0x0804, 0, flags] {
        fib.extend(value.to_le_bytes());
    }
    fib.resize(32, 0);
    fib.extend(14_u16.to_le_bytes());
    fib.extend([0; 28]);
    fib.extend(22_u16.to_le_bytes());
    fib.extend(0x400_u32.to_le_bytes());
    fib.extend([0; 8]);
    fib.extend(1_u32.to_le_bytes());
    fib.extend([0; 72]);
    fib.extend(93_u16.to_le_bytes());
    let pairs = fib.len();
    fib.resize(0x400, 0);
    fib.push(0x0D);
    if !encrypted {
        for (index, start, len) in [(33, 0_u32, 21_u32), (13, 21, 12)] {
            let at = pairs + index * 8;
            fib[at..at + 4].copy_from_slice(&start.to_le_bytes());
            fib[at + 4..at + 8].copy_from_slice(&len.to_le_bytes());
        }
    }
    ole(&[
        ("1Table", 0, Some(table)),
        ("Macros", 0, None),
        ("WordDocument", 0, Some(fib)),
        ("VBA", 2, None),
        (
            "PROJECT",
            2,
            Some(b"ID=\"{x}\"\r\nModule=Module1\r\n".to_vec()),
        ),
        ("dir", 4, Some(packed(&dir))),
        ("Module1", 4, Some(packed(code.as_bytes()))),
    ])
}

const MACRO: &str = "Attribute VB_Name = \"Module1\"\r\nSub Connect()\r\n' username=review-macro\r\n' password=Synthetic-Macro-7319!\r\nEnd Sub\r\n";

// REQ: FND-001（加密的旧版 Word 带宏：正文没读，写读不了、只读到了宏代码，宏里的口令照常报；没加密、只有宏的算读成）
#[test]
fn fnd_001_an_encrypted_word_file_with_macros_says_only_the_macros_were_read() {
    let Some(worker) = production_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("unread-macros", &worker);
    sandbox.init();
    let open = write_file(&sandbox.src(), "open.doc", &macro_doc(false, MACRO));
    sandbox.import(&[&open], &[]);
    let list = sandbox.json_data(&["finding", "list"]);
    assert!(!list["items"].as_array().unwrap().is_empty(), "{list}");
    for field in ["not_read", "partly_read", "unpublished"] {
        assert!(list["coverage"].get(field).is_none(), "{field}: {list}");
    }

    let sandbox = Sandbox::with_worker("unread-macros-encrypted", &worker);
    sandbox.init();
    let locked = write_file(&sandbox.src(), "locked.doc", &macro_doc(true, MACRO));
    sandbox.import(&[&locked], &[]);
    let list = sandbox.json_data(&["finding", "list"]);
    assert!(
        !list["items"].as_array().unwrap().is_empty(),
        "宏里的口令照常报：{list}"
    );
    let hint = &list["coverage"]["not_read"];
    assert_eq!(hint["unreadable"], 1, "{list}");
    assert_eq!(hint["macros_only"], 1, "{list}");
    assert_eq!(hint["nothing_read"], true, "{list}");
    assert_text(
        &sandbox,
        &["加密或分卷，读不了 1 份", "只读到了宏代码", "locked.doc"],
    );

    // 宏里没有要找的东西时，不能写没有发现。
    let sandbox = Sandbox::with_worker("unread-macros-quiet", &worker);
    sandbox.init();
    let quiet = macro_doc(true, "Sub Hello()\r\nEnd Sub\r\n");
    let quiet = write_file(&sandbox.src(), "quiet.doc", &quiet);
    sandbox.import(&[&quiet], &[]);
    let text = sandbox.run(&["finding", "list"]).success().combined();
    assert!(!text.contains("没有匹配的风险发现"), "{text}");
    assert!(text.contains("只读到了宏代码"), "{text}");
}

// REQ: FND-001（只装着程序的压缩包、认不出细类的 OLE：一份都没读成，不写没有发现）
#[test]
fn fnd_001_a_project_with_only_programs_never_claims_no_findings() {
    let Some(worker) = production_worker() else {
        return;
    };
    let program = b"MZ\x90\0\x03\0\0\0\x04\0\0\0\xff\xff\0\0";
    for (name, body) in [
        ("tools.zip", stored_zip("tool.exe", program)),
        ("setup.msi", ole(&[])),
    ] {
        let sandbox = Sandbox::with_worker("unread-programs", &worker);
        sandbox.init();
        let file = write_file(&sandbox.src(), name, &body);
        sandbox.import(&[&file], &[]);
        let list = sandbox.json_data(&["finding", "list"]);
        let hint = &list["coverage"]["not_read"];
        assert_eq!(hint["unsupported"], 1, "{name}: {list}");
        assert_eq!(hint["nothing_read"], true, "{name}: {list}");
        let text = sandbox.run(&["finding", "list"]).success().combined();
        assert!(!text.contains("没有匹配的风险发现"), "{name}: {text}");
        assert!(text.contains("一份资料都没读成"), "{name}: {text}");
    }
}
