//! 没读全、没算风险的资料照实写（FND-001）：用生产 worker 走输出到上限、图片没识别两种，核对人读输出与 JSON。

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
                line.starts_with("风险 · 已追平")
                    && !line.contains("没有算风险")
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
    assert!(
        !text.contains("没有匹配的风险发现\n") || text.contains("读到的资料里"),
        "{text}"
    );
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
            "clairmap parse status --failed",
            "另有 1 份是还不支持的格式，没有读",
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
    assert_text(&sandbox, &["有 2 份资料没读成，没有算风险：等口令 2 份"]);
    let text = sandbox.run(&["finding", "list"]).success().combined();
    assert!(
        !text.contains("\n没有匹配的风险发现") && !text.starts_with("没有匹配的风险发现"),
        "{text}"
    );
}
