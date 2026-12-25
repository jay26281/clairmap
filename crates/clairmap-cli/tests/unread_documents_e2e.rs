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

/// 只有根目录的 OLE 文件：认得出是 OLE，认不出是哪一种，和安装包一样。
fn bare_ole() -> Vec<u8> {
    let mut out = vec![0_u8; 512 * 3];
    let mut put = |at: usize, bytes: &[u8]| out[at..at + bytes.len()].copy_from_slice(bytes);
    put(0, &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]);
    put(24, &[0x3E, 0, 3, 0, 0xFE, 0xFF, 9, 0, 6, 0]);
    put(44, &1_u32.to_le_bytes()); // FAT 占一个扇区
    put(48, &1_u32.to_le_bytes()); // 目录从 1 号扇区起
    put(56, &4096_u32.to_le_bytes());
    put(60, &0xFFFF_FFFE_u32.to_le_bytes());
    put(68, &0xFFFF_FFFE_u32.to_le_bytes());
    put(76, &[0xFF; 436]);
    put(76, &0_u32.to_le_bytes());
    put(512, &[0xFF; 512]);
    put(512, &0xFFFF_FFFD_u32.to_le_bytes());
    put(516, &0xFFFF_FFFE_u32.to_le_bytes());
    let name: Vec<u8> = "Root Entry\0"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    put(1024, &name);
    put(1024 + 64, &[22, 0, 5, 1]);
    for entry in 0..4 {
        put(1024 + entry * 128 + 68, &[0xFF; 12]);
    }
    put(1024 + 116, &0xFFFF_FFFE_u32.to_le_bytes());
    out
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
        ("setup.msi", bare_ole()),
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
