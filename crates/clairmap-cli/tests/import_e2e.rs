//! 导入、批次、文档与随手记的黑盒测试（M1 切片 2，ING-001–008、ING-011、NTE-001、NTE-002、SEC-006、LOG-004、PLT-009、PLT-018）。
//!
//! 每个测试在自己的沙盒里运行真实的 `clairmap` 二进制（见 `common`）：密钥目录、数据目录与系统临时目录都在沙盒内，
//! 不碰本机的真实数据。流水线、续导与故障注入的细节在核心的单元测试里（`modules/ingest/tests/`），
//! 这里只验证“用户从命令行看到的行为”：退出码、`--json` 信封、终端文本、磁盘上有什么。
//!
//! 审计事件在加密的项目库里，命令行读不到；它们里没有名称与内容由核心的 `log_001_*` 测试断言。这里的 LOG-004 测试
//! 覆盖用户能看到的全部输出（标准输出、标准错误、错误信封）与磁盘上的全部字节。

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::{
    Sandbox, assert_matches_schema, files_under, find_plaintext, marker, path_arg,
    raw_unsafe_chars, sha256_hex, write_file,
};
use serde_json::Value;

// ---------------------------------------------------------------------------------------------
// 小工具
// ---------------------------------------------------------------------------------------------

/// 测试语料：`testdata/corpus/finance-bank`（只读）。
fn corpus_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("工作区根目录")
        .join("testdata")
        .join("corpus")
        .join("finance-bank")
}

/// 目录里每个文件的（路径、长度、修改时间），用来证明导入没有改动源文件。
fn fingerprints(dir: &Path) -> Vec<(PathBuf, u64, SystemTime)> {
    files_under(dir)
        .into_iter()
        .map(|path| {
            let meta = fs::metadata(&path).expect("读取元数据");
            (path, meta.len(), meta.modified().expect("修改时间"))
        })
        .collect()
}

fn count(data: &Value, key: &str) -> u64 {
    data["counts"][key]
        .as_u64()
        .unwrap_or_else(|| panic!("counts.{key} 应是整数：{}", data["counts"]))
}

/// 报告条目的路径最后一段（文件名）。
fn name_of(item: &Value) -> String {
    let path = item["path"].as_str().expect("条目有路径");
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_string()
}

fn items<'a>(data: &'a Value, status: &str) -> Vec<&'a Value> {
    data["items"]
        .as_array()
        .expect("条目列表")
        .iter()
        .filter(|item| item["status"] == status)
        .collect()
}

/// 某个状态的条目的（文件名 → 原因码）。
fn reasons(data: &Value, status: &str) -> BTreeMap<String, String> {
    items(data, status)
        .into_iter()
        .map(|item| {
            (
                name_of(item),
                item["reason"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect()
}

fn document_ids(data: &Value) -> Vec<String> {
    data["items"]
        .as_array()
        .expect("条目列表")
        .iter()
        .filter_map(|item| item["document_id"].as_str().map(ToString::to_string))
        .collect()
}

/// 把 Windows 的反斜杠换成斜杠，跨平台比较相对路径。
fn slashed(text: &str) -> String {
    text.replace('\\', "/")
}

// ---------------------------------------------------------------------------------------------
// ING-001：文件导入
// ---------------------------------------------------------------------------------------------

#[test]
fn ing_001_corpus_finance_bank_counts_match_manifest_and_the_hidden_env_file_is_imported() {
    let corpus = corpus_root();
    let manifest: Value = serde_json::from_str(
        &fs::read_to_string(corpus.join("manifest.json")).expect("读取 manifest.json"),
    )
    .expect("manifest 是 JSON");
    let listed = manifest["files"]
        .as_array()
        .expect("manifest 有文件清单")
        .len() as u64;
    let on_disk = files_under(&corpus).len() as u64;
    assert_eq!(
        on_disk,
        listed + 1,
        "磁盘上的文件是 manifest 列出的，加上 manifest.json 自身"
    );
    let before = fingerprints(&corpus);

    let sandbox = Sandbox::new("corpus");
    let data = sandbox.import_ok(&[&corpus], &[]);
    // 默认导入隐藏文件，所以口令常放的 .env 也在内；manifest.json 自身也是一个文件。
    assert_eq!(count(&data, "files_seen"), listed + 1, "{}", data["counts"]);
    assert_eq!(count(&data, "imported"), listed + 1, "{}", data["counts"]);
    for key in ["duplicate", "skipped", "failed"] {
        assert_eq!(count(&data, key), 0, "{key}：{}", data["counts"]);
    }
    assert!(
        items(&data, "imported")
            .iter()
            .any(|item| name_of(item) == ".env"),
        "隐藏的 .env 默认应被导入"
    );
    assert_matches_schema("cli.import-report", &data);

    // 导入后可以列出：文档数等于新增数。
    let docs = sandbox.json_data(&["doc", "list", "--limit", "1"]);
    assert_eq!(docs["page"]["total"].as_u64(), Some(listed + 1));
    assert_matches_schema("cli.doc-list", &docs);

    // 源文件没有被改动（内容长度与修改时间都不变）。
    assert_eq!(fingerprints(&corpus), before, "导入不得改动源文件");
}

#[test]
fn ing_001_single_files_and_several_roots_import_and_missing_roots_follow_the_exit_code_contract() {
    let sandbox = Sandbox::new("roots");
    let src = sandbox.src();
    let a = write_file(&src, "甲.txt", "甲的正文".as_bytes());
    let b = write_file(&src, "乙.txt", "乙的正文".as_bytes());

    // 多个文件作根：每个一个文档，出处方式为 file。
    let data = sandbox.import_ok(&[&a, &b], &[]);
    assert_eq!(count(&data, "imported"), 2);
    assert_eq!(data["batch"]["roots"].as_array().map(Vec::len), Some(2));
    let provenance = sandbox.json_data(&["doc", "provenance", &document_ids(&data)[0]]);
    assert_eq!(provenance["provenance"][0]["method"], "file");

    // 一个根不存在：其余照常导入，条目失败，整体 PARTIAL（退出码 10），信封 ok=false 且 data 完整。
    let missing = src.join("不存在.txt");
    let partial = sandbox.import(&[&a, &missing], &["--json"]);
    assert_eq!(partial.code, 10, "{}", partial.stderr);
    let envelope = partial.envelope();
    assert_eq!(envelope["ok"], false);
    assert_eq!(envelope["error"]["code"], "PARTIAL");
    assert_eq!(count(&envelope["data"], "failed"), 1);
    assert_eq!(count(&envelope["data"], "duplicate"), 1, "好的根照常处理");
    assert_eq!(
        reasons(&envelope["data"], "failed")
            .get("不存在.txt")
            .map(String::as_str),
        Some("not_found")
    );

    // 所有根都不存在：NOT_FOUND（退出码 3），不建批次。
    let batches_before = sandbox.json_data(&["batch", "list", "--kind", "all"])["total"].clone();
    let none = sandbox.import(&[&missing], &["--json"]);
    assert_eq!(none.code, 3, "{}", none.stderr);
    assert_eq!(none.error_code(), "NOT_FOUND");
    let batches_after = sandbox.json_data(&["batch", "list", "--kind", "all"])["total"].clone();
    assert_eq!(batches_before, batches_after, "全部不可用时不建批次");
}

// ---------------------------------------------------------------------------------------------
// ING-002：文件夹导入、不跟随链接
// ---------------------------------------------------------------------------------------------

#[test]
fn ing_002_directory_recursion_depth_limit_and_relative_paths() {
    let sandbox = Sandbox::new("recursion");
    let root = sandbox.src().join("资料");
    write_file(&root, "根.txt", b"root file");
    write_file(&root, "子目录/中.txt", b"middle file");
    write_file(&root, "子目录/更深/底.txt", b"deep file");

    // 不递归：只导入直接子文件，子目录记一条跳过。
    let texts = [path_arg(&root)];
    let flat = sandbox
        .run(&["import", &texts[0], "--json", "--max-items", "100"])
        .success()
        .data();
    assert_eq!(count(&flat, "imported"), 1);
    assert_eq!(count(&flat, "dirs_skipped"), 1);
    assert_eq!(
        reasons(&flat, "skipped").get("子目录").map(String::as_str),
        Some("not_recursive")
    );

    // 深度 1：导入根为 0 层，所以 `子目录` 里的文件在内，`更深` 超深被跳过；根里的文件已是重复。
    let shallow = sandbox
        .run(&["import", &texts[0], "--depth", "1", "--json"])
        .success()
        .data();
    assert_eq!(count(&shallow, "imported"), 1, "{}", shallow["counts"]);
    assert_eq!(count(&shallow, "duplicate"), 1);
    assert_eq!(
        reasons(&shallow, "skipped").get("更深").map(String::as_str),
        Some("too_deep")
    );

    // 递归：全部文件；相对导入根的路径正确入库。
    let full = sandbox.import_ok(&[&root], &[]);
    assert_eq!(count(&full, "files_seen"), 3);
    assert_eq!(
        count(&full, "imported"),
        1,
        "只有最深的文件是新的：{}",
        full["counts"]
    );
    let deep = items(&full, "imported")[0];
    assert_eq!(name_of(deep), "底.txt");
    let provenance =
        sandbox.json_data(&["doc", "provenance", deep["document_id"].as_str().unwrap()]);
    let entry = &provenance["provenance"][0];
    assert_eq!(
        slashed(entry["rel_path"].as_str().unwrap()),
        "子目录/更深/底.txt"
    );
    assert_eq!(entry["file_name"], "底.txt");
    assert_eq!(entry["method"], "folder");
    assert_eq!(count(&full, "failed"), 0);
}

/// 在 `link` 处建一个指向目录 `target` 的链接：Windows 用联接点（不需要管理员权限），Unix 用符号链接。
/// 建不出来时返回 false，由测试说明原因后跳过。
fn make_dir_link(link: &Path, target: &Path) -> bool {
    #[cfg(windows)]
    {
        std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false)
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
}

#[test]
fn ing_002_symlink_and_junction_loops_are_skipped_and_never_followed() {
    let sandbox = Sandbox::new("loops");
    let root = sandbox.src().join("环");
    write_file(&root, "一.txt", b"first file");
    write_file(&root, "子/二.txt", b"second file");
    // 子目录里的链接指回根：跟随它就会无限递归（路径越来越长），不跟随则只是一条跳过。
    if !make_dir_link(&root.join("子").join("回环"), &root) {
        eprintln!("跳过：本机建不出目录链接（Windows 联接点或 Unix 符号链接）");
        return;
    }
    #[cfg(unix)]
    {
        // 文件符号链接同样不跟随。
        std::os::unix::fs::symlink(root.join("一.txt"), root.join("链接.txt")).expect("建文件链接");
    }

    let data = sandbox.import_ok(&[&root], &[]);
    assert_eq!(
        count(&data, "imported"),
        2,
        "只有两个真实文件：{}",
        data["counts"]
    );
    assert_eq!(count(&data, "failed"), 0);
    let skipped = reasons(&data, "skipped");
    assert_eq!(
        skipped.get("回环").map(String::as_str),
        Some("symlink"),
        "{skipped:?}"
    );
    let link = items(&data, "skipped")
        .into_iter()
        .find(|item| name_of(item) == "回环")
        .expect("链接条目");
    assert_eq!(link["entry"], "link", "链接记为 link 条目");
    // 没有任何条目的路径落在链接之下：链接背后的内容没有被走一遍。
    let beneath = data["items"].as_array().unwrap().iter().any(|item| {
        let path = slashed(item["path"].as_str().unwrap());
        path.contains("/回环/")
    });
    assert!(!beneath, "不得跟随链接");
    #[cfg(unix)]
    assert_eq!(skipped.get("链接.txt").map(String::as_str), Some("symlink"));
}

/// 给文件打上“隐藏”标记：Windows 用 HIDDEN 属性；Unix 的隐藏靠名字（点开头），不需要标记。
fn hidden_file_name() -> &'static str {
    if cfg!(windows) {
        "隐藏的配置.txt"
    } else {
        ".隐藏的配置.txt"
    }
}

fn mark_hidden(path: &Path) {
    #[cfg(windows)]
    {
        let status = std::process::Command::new("attrib")
            .arg("+H")
            .arg(path)
            .status()
            .expect("运行 attrib");
        assert!(status.success(), "attrib +H 失败");
    }
    #[cfg(not(windows))]
    let _ = path;
}

#[test]
fn ing_002_hidden_files_are_imported_by_default_and_skipped_with_the_switch() {
    let sandbox = Sandbox::new("hidden");
    let root = sandbox.src().join("隐藏");
    write_file(&root, "可见.txt", b"visible content");
    let hidden = write_file(&root, hidden_file_name(), b"hidden content with a password");
    mark_hidden(&hidden);

    let default = sandbox.import_ok(&[&root], &[]);
    assert_eq!(
        count(&default, "imported"),
        2,
        "默认导入隐藏文件：{}",
        default["counts"]
    );

    let skipping = sandbox.import_ok(&[&root], &["--skip-hidden"]);
    assert_eq!(count(&skipping, "skipped"), 1, "{}", skipping["counts"]);
    assert_eq!(
        reasons(&skipping, "skipped")
            .get(hidden_file_name())
            .map(String::as_str),
        Some("hidden")
    );
}

// ---------------------------------------------------------------------------------------------
// ING-003：内容身份与 SHA-256
// ---------------------------------------------------------------------------------------------

#[test]
fn ing_003_the_independent_sha256_used_by_these_tests_matches_known_vectors() {
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex(&[b'a'; 1000]),
        "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3"
    );
}

#[test]
fn ing_003_same_content_gets_one_document_and_the_shown_sha256_matches_an_independent_hash() {
    let sandbox = Sandbox::new("identity");
    let root = sandbox.src().join("同内容");
    let body = format!("同一份内容 {}", marker("ID-MARK"));
    write_file(&root, "甲.txt", body.as_bytes());
    write_file(&root, "乙-另一个名字.dat", body.as_bytes());
    write_file(&root, "丙-不同.txt", b"another body entirely");

    let data = sandbox.import_ok(&[&root], &[]);
    assert_eq!(count(&data, "imported"), 2, "{}", data["counts"]);
    assert_eq!(count(&data, "duplicate"), 1);
    let ids = document_ids(&data);
    assert_eq!(ids.len(), 3);
    // 内容相同、文件名不同的两个文件是同一个文档。
    let by_name: BTreeMap<String, String> = data["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            (
                name_of(item),
                item["document_id"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(by_name["甲.txt"], by_name["乙-另一个名字.dat"]);
    assert_ne!(by_name["甲.txt"], by_name["丙-不同.txt"]);

    // `doc show` 展示的 SHA-256 与独立算出的一致。
    let shown = sandbox.json_data(&["doc", "show", &by_name["甲.txt"]]);
    assert_eq!(shown["document"]["sha256"], sha256_hex(body.as_bytes()));
    assert_eq!(shown["document"]["size"].as_u64(), Some(body.len() as u64));
    assert_matches_schema("cli.doc-detail", &shown);
    let other = sandbox.json_data(&["doc", "show", &by_name["丙-不同.txt"]]);
    assert_eq!(
        other["document"]["sha256"],
        sha256_hex(b"another body entirely")
    );

    // 数据目录里找不到明文哈希（对象用 HMAC 命名，库是加密的）。
    let hashes = [
        sha256_hex(body.as_bytes()),
        sha256_hex(b"another body entirely"),
    ];
    let markers: Vec<String> = hashes
        .iter()
        .flat_map(|hash| [hash.clone(), hash.to_ascii_uppercase()])
        .collect();
    let markers: Vec<&str> = markers.iter().map(String::as_str).collect();
    assert_eq!(
        find_plaintext(&sandbox.data(), &markers),
        Vec::<String>::new()
    );
}

// ---------------------------------------------------------------------------------------------
// ING-004：批次与导入报告
// ---------------------------------------------------------------------------------------------

#[test]
fn ing_004_mixed_sample_report_counts_match_and_partial_exits_with_10() {
    let sandbox = Sandbox::new("mixed");
    let root = sandbox.src().join("混合");
    let same = "相同的正文，会出现两次".as_bytes();
    write_file(&root, "a1.txt", same);
    write_file(&root, "a2-同内容.txt", same);
    write_file(&root, "b.txt", b"second distinct body");
    write_file(&root, "c.txt", b"third distinct body");
    write_file(&root, "临时.tmp", b"scratch one");
    write_file(&root, "缓存.tmp", b"scratch two");
    let missing = sandbox.src().join("没有这个目录");

    let run = sandbox.import(
        &[&root, &missing],
        &[
            "--recursive",
            "--exclude",
            "*.tmp",
            "--json",
            "--max-items",
            "100",
        ],
    );
    assert_eq!(run.code, 10, "部分失败的退出码是 10\n{}", run.stderr);
    let envelope = run.envelope();
    assert_eq!(envelope["ok"], false);
    assert_eq!(envelope["error"]["code"], "PARTIAL");
    assert!(
        run.stderr.contains("batch show"),
        "标准错误里给出怎么查看失败条目：{}",
        run.stderr
    );
    let data = &envelope["data"];
    assert_matches_schema("cli.import-report", data);
    assert_eq!(count(data, "imported"), 3, "{}", data["counts"]);
    assert_eq!(count(data, "duplicate"), 1);
    assert_eq!(count(data, "skipped"), 2);
    assert_eq!(count(data, "failed"), 1);
    assert_eq!(count(data, "files_seen"), 7);
    // 报告里列出的条目与计数一致。
    for (status, key) in [
        ("imported", "imported"),
        ("duplicate", "duplicate"),
        ("skipped", "skipped"),
        ("failed", "failed"),
    ] {
        assert_eq!(
            items(data, status).len() as u64,
            count(data, key),
            "{status}"
        );
    }
    assert_eq!(data["omitted"].as_u64().unwrap_or(0), 0);
    // 重复项带首次出现的信息，且没有打断后面文件的导入（c.txt 在重复项之后仍然入库）。
    let duplicate = items(data, "duplicate")[0];
    assert_eq!(name_of(duplicate), "a2-同内容.txt");
    assert_eq!(duplicate["duplicate_of"]["first_file_name"], "a1.txt");
    assert_eq!(
        duplicate["duplicate_of"]["first_batch_id"],
        data["batch"]["batch_id"]
    );
    assert!(
        items(data, "imported")
            .iter()
            .any(|item| name_of(item) == "c.txt"),
        "重复不打断导入"
    );
    assert_eq!(
        reasons(data, "skipped"),
        BTreeMap::from([
            ("临时.tmp".to_string(), "excluded".to_string()),
            ("缓存.tmp".to_string(), "excluded".to_string()),
        ])
    );
    assert_eq!(
        reasons(data, "failed"),
        BTreeMap::from([("没有这个目录".to_string(), "not_found".to_string())])
    );

    // 文本形式：摘要行与计数一致；失败条目可以按状态单独列出。
    let text = sandbox.run(&["batch", "show", "@last"]).success();
    assert!(
        text.stdout
            .contains("扫描 7 个文件：新增 3、重复 1、跳过 2、失败 1"),
        "{}",
        text.stdout
    );
    let failed = sandbox.json_data(&["batch", "show", "@last", "--status", "failed"]);
    assert_eq!(failed["page"]["total"].as_u64(), Some(1));
    assert_eq!(failed["items"][0]["reason"], "not_found");
    // 同样的命令不带 --json 也是退出码 10。
    let text_run = sandbox.import(&[&root, &missing], &["--recursive", "--exclude", "*.tmp"]);
    assert_eq!(text_run.code, 10);
}

#[cfg(windows)]
#[test]
fn ing_004_a_locked_file_fails_with_a_reason_and_imports_after_the_lock_is_released() {
    use std::os::windows::fs::OpenOptionsExt;

    let sandbox = Sandbox::new("locked");
    let root = sandbox.src().join("占用");
    write_file(&root, "正常.txt", b"ordinary file");
    let busy = write_file(&root, "被占用.txt", b"file held by another program");
    // 以独占方式打开：别的进程再读它会得到共享冲突。
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&busy)
        .expect("独占打开");

    let run = sandbox.import(&[&root], &["--recursive", "--json"]);
    assert_eq!(run.code, 10, "{}", run.stderr);
    let data = run.data();
    assert_eq!(count(&data, "imported"), 1, "{}", data["counts"]);
    assert_eq!(
        reasons(&data, "failed")
            .get("被占用.txt")
            .map(String::as_str),
        Some("locked")
    );
    drop(lock);

    // 释放后重新导入：之前失败的文件入库，已有的是重复。
    let again = sandbox.import_ok(&[&root], &[]);
    assert_eq!(count(&again, "failed"), 0, "{}", again["counts"]);
    assert_eq!(count(&again, "imported"), 1);
    assert_eq!(count(&again, "duplicate"), 1);
}

#[cfg(unix)]
#[test]
fn ing_004_an_unreadable_file_fails_with_a_reason_and_the_rest_is_imported() {
    use std::os::unix::fs::PermissionsExt;

    let sandbox = Sandbox::new("unreadable");
    let root = sandbox.src().join("不可读");
    write_file(&root, "正常.txt", b"ordinary file");
    let secret = write_file(&root, "无权读取.txt", b"file nobody may read");
    fs::set_permissions(&secret, fs::Permissions::from_mode(0o000)).expect("去掉权限");
    // root 用户读得了任何文件，这个场景在 root 下无法构造。
    if fs::read(&secret).is_ok() {
        eprintln!("跳过：当前用户读得了无权限的文件（root？）");
        return;
    }

    let run = sandbox.import(&[&root], &["--recursive", "--json"]);
    assert_eq!(run.code, 10, "{}", run.stderr);
    let data = run.data();
    assert_eq!(count(&data, "imported"), 1);
    assert_eq!(
        reasons(&data, "failed")
            .get("无权读取.txt")
            .map(String::as_str),
        Some("permission_denied")
    );
    fs::set_permissions(&secret, fs::Permissions::from_mode(0o600)).expect("恢复权限");
}

// ---------------------------------------------------------------------------------------------
// ING-005：重复处理
// ---------------------------------------------------------------------------------------------

#[test]
fn ing_005_reimport_appends_a_provenance_and_remind_only_reports() {
    let sandbox = Sandbox::new("duplicates");
    let root = sandbox.src().join("重复");
    write_file(&root, "甲.txt", "甲的正文".as_bytes());
    write_file(&root, "乙.txt", "乙的正文".as_bytes());

    let first = sandbox.import_ok(&[&root], &[]);
    assert_eq!(count(&first, "imported"), 2);
    let docs_before = sandbox.json_data(&["doc", "list"])["page"]["total"].as_u64();
    let doc = document_ids(&first)[0].clone();
    let provenance = |sandbox: &Sandbox| {
        let data = sandbox.json_data(&["doc", "provenance", &doc]);
        data["provenance"].as_array().expect("出处列表").len()
    };
    assert_eq!(provenance(&sandbox), 1);

    // 默认 append：全部重复，不新增文档，每个文档多一条出处，重复项带首次出现的信息。
    let second = sandbox.import_ok(&[&root], &[]);
    assert_eq!(count(&second, "imported"), 0);
    assert_eq!(count(&second, "duplicate"), 2);
    assert_eq!(count(&second, "bytes_new"), 0);
    assert_eq!(provenance(&sandbox), 2);
    assert_eq!(
        sandbox.json_data(&["doc", "list"])["page"]["total"].as_u64(),
        docs_before,
        "重复内容不新增文档"
    );
    let entries = sandbox.json_data(&["doc", "provenance", &doc]);
    assert_eq!(
        entries["provenance"][0].get("appended_duplicate"),
        None,
        "首次出处不是追加的"
    );
    assert_eq!(entries["provenance"][1]["appended_duplicate"], true);
    for item in items(&second, "duplicate") {
        assert_eq!(
            item["duplicate_of"]["first_batch_id"],
            first["batch"]["batch_id"]
        );
        assert!(item["duplicate_of"]["first_imported_at"].is_string());
    }

    // remind：只在报告里提醒，不追加出处。
    let third = sandbox.import_ok(&[&root], &["--on-duplicate", "remind"]);
    assert_eq!(count(&third, "duplicate"), 2);
    assert_eq!(third["batch"]["on_duplicate"], "remind");
    assert_eq!(provenance(&sandbox), 2, "remind 不追加出处");
    assert!(
        items(&third, "duplicate")
            .iter()
            .all(|item| item.get("provenance_id").is_none()),
        "remind 的重复项没有新出处"
    );
}

// ---------------------------------------------------------------------------------------------
// ING-006、ING-007：来源与出处元数据
// ---------------------------------------------------------------------------------------------

#[test]
fn ing_006_and_ing_007_source_overrides_are_stored_and_provenance_matches_the_files() {
    let sandbox = Sandbox::new("provenance");
    let src = sandbox.src();
    let mail = src.join("客户邮件");
    let share = src.join("甲方共享盘");
    let alone = write_file(&src, "单个文件.txt", "口述记录".as_bytes());
    let a = write_file(&mail, "邮件正文.txt", "邮件里的内容".as_bytes());
    let b = write_file(&share, "资产/台账.txt", "资产台账的内容".as_bytes());
    // 固定修改时间，核对出处里的文件时间。
    let stamp = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    for path in [&alone, &a, &b] {
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .and_then(|file| file.set_modified(stamp))
            .expect("设置修改时间");
    }
    let before = fingerprints(&src);

    let data = sandbox.import_ok(
        &[&mail, &share, &alone],
        &[
            "--source",
            "客户提供",
            "--source-for",
            &format!("{}=甲方共享盘导出", path_arg(&share)),
            "--source-for",
            &format!("{}=现场口述", path_arg(&alone)),
        ],
    );
    assert_eq!(data["batch"]["source"], "客户提供");
    let provenance_of = |name: &str| {
        let id = items(&data, "imported")
            .into_iter()
            .find(|item| name_of(item) == name)
            .unwrap_or_else(|| panic!("{name} 应已导入"))["document_id"]
            .as_str()
            .unwrap()
            .to_string();
        sandbox.json_data(&["doc", "provenance", &id])["provenance"][0].clone()
    };
    // 批次统一的来源、按根覆盖的来源，以及单个文件根的覆盖。
    assert_eq!(provenance_of("邮件正文.txt")["source"], "客户提供");
    assert_eq!(provenance_of("台账.txt")["source"], "甲方共享盘导出");
    assert_eq!(provenance_of("单个文件.txt")["source"], "现场口述");
    // 出处字段与源文件一致。
    let ledger = provenance_of("台账.txt");
    assert_eq!(
        slashed(ledger["rel_path"].as_str().unwrap()),
        "资产/台账.txt"
    );
    assert_eq!(ledger["file_name"], "台账.txt");
    assert_eq!(ledger["size"].as_u64(), Some("资产台账的内容".len() as u64));
    assert_eq!(ledger["file_modified_at"], "2023-11-14T22:13:20.000Z");
    assert_eq!(ledger["method"], "folder");
    assert_eq!(ledger["client_id"], data["batch"]["client_id"]);
    assert!(ledger["imported_at"].is_string() && ledger["provenance_id"].is_string());
    assert_eq!(
        slashed(ledger["path"].as_str().unwrap()),
        slashed(&path_arg(&b))
    );
    let single = provenance_of("单个文件.txt");
    assert_eq!(single["method"], "file");
    assert!(
        single.get("rel_path").is_none(),
        "根本身是文件时没有相对路径"
    );
    let shown = sandbox.json_data(&["doc", "provenance", &document_ids(&data)[0]]);
    assert_matches_schema("cli.doc-provenance", &shown);

    // 没填来源：存空值，JSON 里没有这个字段，文本里显示“无”，而不是把字符串“无”存进去。
    let plain = src.join("没填来源");
    write_file(&plain, "说明.txt", "没有来源的内容".as_bytes());
    let unsourced = sandbox.import_ok(&[&plain], &[]);
    assert!(unsourced["batch"].get("source").is_none());
    let doc = document_ids(&unsourced)[0].clone();
    let entry = sandbox.json_data(&["doc", "provenance", &doc])["provenance"][0].clone();
    assert!(entry.get("source").is_none(), "未填写时存 NULL：{entry}");
    let text = sandbox.run(&["doc", "provenance", &doc]).success();
    assert!(text.stdout.contains("来源：无"), "{}", text.stdout);

    // 导入不改动源文件。
    assert_eq!(
        fingerprints(&src).len(),
        before.len() + 1,
        "只多了刚造的文件"
    );
    for entry in before {
        assert!(
            fingerprints(&src).contains(&entry),
            "源文件被改动：{:?}",
            entry.0
        );
    }
}

// ---------------------------------------------------------------------------------------------
// ING-008：Zone.Identifier 下载来源（D31，仅 Windows）
// ---------------------------------------------------------------------------------------------

/// 标准 Base64 编码（独立于被测代码，核对 `zone_raw_b64`）。
#[cfg(windows)]
fn base64_of(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let group = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for index in 0..4 {
            if index <= chunk.len() {
                out.push(char::from(
                    ALPHABET[((group >> (18 - 6 * index)) & 63) as usize],
                ));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// 往 `<路径>:Zone.Identifier` 写数据流；临时目录所在卷不支持备用数据流（非 NTFS）时返回 `false`。
#[cfg(windows)]
fn write_zone_stream(path: &Path, content: &[u8]) -> bool {
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    fs::write(stream, content).is_ok()
}

/// 浏览器写入的下载来源数据流的格式；网址是保留域名，令牌是测试专用的标记。
#[cfg(windows)]
fn browser_zone(token: &str) -> String {
    format!(
        "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=https://example.test/download?id=7\r\nHostUrl=https://cdn.example.test/dl/installer.zip?sig={token}\r\n"
    )
}

#[cfg(windows)]
#[test]
fn ing_008_zone_identifier_gives_zone_id_download_address_and_an_automatic_source() {
    let sandbox = Sandbox::new("zone");
    let token = marker("ZONE-TOKEN");
    let root = sandbox.src().join("下载");
    let marked = write_file(&root, "安装包.zip", "来自互联网的内容".as_bytes());
    write_file(&root, "本机笔记.txt", "本机创建的内容".as_bytes());
    let broken = write_file(&root, "来源异常.bin", "来源数据流格式异常".as_bytes());
    let stream = browser_zone(&token);
    if !write_zone_stream(&marked, stream.as_bytes()) {
        return eprintln!("跳过：临时目录所在卷不支持备用数据流（非 NTFS）");
    }
    let broken_stream =
        format!("[ZoneTransfer]\r\nZoneId=abc\r\nHostUrl=https://example.test/x?sig={token}\r\n");
    assert!(write_zone_stream(&broken, broken_stream.as_bytes()));
    let before = fingerprints(&root);

    let run = sandbox.import(&[&root], &["--recursive", "--json", "--max-items", "10000"]);
    let report = run.success();
    let data = report.data();
    assert_eq!(count(&data, "imported"), 3);
    // 导入报告与标准错误里没有下载地址：它只在加密库里与 `doc` 命令的结果里。
    for (label, text) in [("报告", &report.stdout), ("标准错误", &report.stderr)] {
        assert!(
            !text.contains(&token),
            "{label}里不得有下载地址的令牌：{text}"
        );
        assert!(!text.contains("cdn.example.test"), "{label}：{text}");
    }
    let document_of = |name: &str| {
        items(&data, "imported")
            .into_iter()
            .find(|item| name_of(item) == name)
            .unwrap_or_else(|| panic!("{name} 应已导入"))["document_id"]
            .as_str()
            .unwrap()
            .to_string()
    };

    // `doc provenance --json`：安全区域、下载地址、引用页、自动来源与原始字节。
    let marked_doc = document_of("安装包.zip");
    let shown = sandbox.json_data(&["doc", "provenance", &marked_doc]);
    assert_matches_schema("cli.doc-provenance", &shown);
    let entry = &shown["provenance"][0];
    let host = format!("https://cdn.example.test/dl/installer.zip?sig={token}");
    assert_eq!(entry["zone_id"], 3);
    assert_eq!(entry["origin_url"], host.as_str());
    assert_eq!(entry["referrer_url"], "https://example.test/download?id=7");
    assert_eq!(entry["source"], host.as_str(), "没填来源时取 HostUrl");
    assert_eq!(entry["source_auto"], true);
    assert_eq!(
        entry["zone_raw_b64"],
        base64_of(stream.as_bytes()).as_str(),
        "原始字节原样保存"
    );

    // 文本输出：来源标注自动，下载地址、引用页、安全区域（数字加含义）照常显示，原始数据只给字节数。
    let text = sandbox.run(&["doc", "provenance", &marked_doc]).success();
    assert!(
        text.stdout.contains(&format!("来源：{host}（自动）")),
        "{}",
        text.stdout
    );
    assert!(
        text.stdout.contains(&format!("下载地址：{host}")),
        "{}",
        text.stdout
    );
    assert!(
        text.stdout
            .contains("引用页：https://example.test/download?id=7"),
        "{}",
        text.stdout
    );
    assert!(
        text.stdout.contains("安全区域：3（Internet）"),
        "{}",
        text.stdout
    );
    assert!(
        text.stdout.contains(&format!(
            "Zone.Identifier：已保存 {} 字节原始数据",
            stream.len()
        )),
        "{}",
        text.stdout
    );
    assert!(
        !text.stdout.contains(&base64_of(stream.as_bytes())),
        "原始数据不进文本输出"
    );
    assert!(
        raw_unsafe_chars(&text.stdout).is_empty(),
        "只有文本，没有控制字符"
    );
    assert!(!text.stdout.contains('\u{1b}'), "不输出 OSC 8 超链接");
    assert!(
        !text.stderr.contains(&token),
        "标准错误里没有令牌：{}",
        text.stderr
    );
    let doc_show = sandbox.run(&["doc", "show", &marked_doc]).success();
    assert!(doc_show.stdout.contains("（自动）"), "{}", doc_show.stdout);

    // 本机创建的文件：没有这几项，来源是“无”。
    let local_doc = document_of("本机笔记.txt");
    let entry = sandbox.json_data(&["doc", "provenance", &local_doc])["provenance"][0].clone();
    for key in [
        "zone_id",
        "origin_url",
        "referrer_url",
        "source",
        "source_auto",
        "zone_raw_b64",
    ] {
        assert!(entry.get(key).is_none(), "{key}：{entry}");
    }
    let text = sandbox.run(&["doc", "provenance", &local_doc]).success();
    assert!(text.stdout.contains("来源：无"), "{}", text.stdout);
    assert!(!text.stdout.contains("下载地址"), "{}", text.stdout);

    // 数据流格式异常：整体忽略，没有解析出的字段，原始字节仍在。
    let broken_doc = document_of("来源异常.bin");
    let entry = sandbox.json_data(&["doc", "provenance", &broken_doc])["provenance"][0].clone();
    for key in [
        "zone_id",
        "origin_url",
        "referrer_url",
        "source",
        "source_auto",
    ] {
        assert!(entry.get(key).is_none(), "{key}：{entry}");
    }
    assert_eq!(
        entry["zone_raw_b64"],
        base64_of(broken_stream.as_bytes()).as_str()
    );
    let text = sandbox.run(&["doc", "provenance", &broken_doc]).success();
    assert!(text.stdout.contains("来源：无"), "{}", text.stdout);
    assert!(
        text.stdout.contains("Zone.Identifier：已保存"),
        "{}",
        text.stdout
    );

    // 下载地址按敏感值对待：数据目录、密钥目录与专设的临时目录里都没有明文。
    for (label, dir) in [
        ("数据目录", sandbox.data()),
        ("密钥目录", sandbox.keys()),
        ("专设的临时目录", sandbox.tmp()),
    ] {
        assert_eq!(
            find_plaintext(&dir, &[token.as_str(), "cdn.example.test"]),
            Vec::<String>::new(),
            "{label}里不得有明文的下载地址"
        );
    }
    // 导入不改动源文件（含它们的数据流）。
    for entry in before {
        assert!(
            fingerprints(&root).contains(&entry),
            "源文件被改动：{:?}",
            entry.0
        );
    }
    assert_eq!(
        fs::read(format!("{}:Zone.Identifier", marked.display())).expect("数据流还在"),
        stream.as_bytes()
    );
}

#[cfg(windows)]
#[test]
fn ing_008_a_source_given_on_the_command_line_wins_over_the_download_address() {
    let sandbox = Sandbox::new("zone-source");
    let root = sandbox.src().join("下载");
    let marked = write_file(&root, "安装包.zip", "来自互联网的内容".as_bytes());
    if !write_zone_stream(&marked, browser_zone("TOKEN-NOT-SECRET").as_bytes()) {
        return eprintln!("跳过：临时目录所在卷不支持备用数据流（非 NTFS）");
    }
    let data = sandbox.import_ok(&[&root], &["--source", "客户邮件"]);
    let doc = document_ids(&data)[0].clone();
    let entry = sandbox.json_data(&["doc", "provenance", &doc])["provenance"][0].clone();
    assert_eq!(entry["source"], "客户邮件");
    assert!(
        entry.get("source_auto").is_none(),
        "用户填的来源不是自动的：{entry}"
    );
    assert_eq!(entry["zone_id"], 3);
    assert!(
        entry["origin_url"]
            .as_str()
            .is_some_and(|url| url.contains("installer.zip"))
    );
    let text = sandbox.run(&["doc", "provenance", &doc]).success();
    assert!(text.stdout.contains("来源：客户邮件\n"), "{}", text.stdout);
    assert!(!text.stdout.contains("（自动）"), "{}", text.stdout);
    assert!(
        text.stdout.contains("下载地址：https://cdn.example.test/"),
        "{}",
        text.stdout
    );
}

#[cfg(not(windows))]
#[test]
fn ing_008_without_ntfs_streams_the_zone_fields_are_empty_and_the_source_is_not_automatic() {
    // Linux 与 macOS 的下载来源不在 ING-008 的范围：任何文件都没有这几项。
    let sandbox = Sandbox::new("zone-none");
    let root = sandbox.src().join("下载");
    write_file(&root, "安装包.zip", "下载来的内容".as_bytes());
    let data = sandbox.import_ok(&[&root], &[]);
    let doc = document_ids(&data)[0].clone();
    let entry = sandbox.json_data(&["doc", "provenance", &doc])["provenance"][0].clone();
    for key in [
        "zone_id",
        "origin_url",
        "referrer_url",
        "source",
        "source_auto",
        "zone_raw_b64",
    ] {
        assert!(entry.get(key).is_none(), "{key}：{entry}");
    }
}

// ---------------------------------------------------------------------------------------------
// ING-011：导入策略
// ---------------------------------------------------------------------------------------------

#[test]
fn ing_011_size_limits_and_filters_skip_files_with_a_reason() {
    let sandbox = Sandbox::new("filters");
    let root = sandbox.src().join("筛选");
    write_file(&root, "小文件.txt", b"small");
    write_file(&root, "大文件.dat", &vec![b'z'; 3000]);
    write_file(&root, "日志.log", b"log line");
    write_file(&root, "缓存/临时.txt", b"cache file");

    // 大小上限：超过的计入“跳过”并注明原因。
    let sized = sandbox.import_ok(&[&root], &["--max-size", "1K"]);
    assert_eq!(
        reasons(&sized, "skipped"),
        BTreeMap::from([("大文件.dat".to_string(), "too_large".to_string())])
    );
    assert_eq!(count(&sized, "skipped"), 1);

    // 排除与只含：目录整棵排除；不匹配 include 的文件跳过。
    let excluded = sandbox.import_ok(&[&root], &["--exclude", "缓存", "--exclude", "*.log"]);
    assert_eq!(
        reasons(&excluded, "skipped"),
        BTreeMap::from([
            ("缓存".to_string(), "excluded".to_string()),
            ("日志.log".to_string(), "excluded".to_string()),
        ])
    );
    let included = sandbox.import_ok(&[&root], &["--include", "*.txt"]);
    assert_eq!(
        reasons(&included, "skipped"),
        BTreeMap::from([
            ("大文件.dat".to_string(), "not_included".to_string()),
            ("日志.log".to_string(), "not_included".to_string()),
        ])
    );

    // 扩展名黑名单与白名单（配置项）。
    sandbox
        .run(&[
            "config",
            "set",
            "import.deny_extensions",
            r#"["log", "dat"]"#,
            "--quiet",
        ])
        .success();
    let denied = sandbox.import_ok(&[&root], &[]);
    assert_eq!(
        reasons(&denied, "skipped"),
        BTreeMap::from([
            ("大文件.dat".to_string(), "extension_denied".to_string()),
            ("日志.log".to_string(), "extension_denied".to_string()),
        ])
    );
    sandbox
        .run(&["config", "unset", "import.deny_extensions", "--quiet"])
        .success();
    sandbox
        .run(&[
            "config",
            "set",
            "import.allow_extensions",
            r#"["txt"]"#,
            "--quiet",
        ])
        .success();
    let allowed = sandbox.import_ok(&[&root], &[]);
    assert_eq!(
        reasons(&allowed, "skipped"),
        BTreeMap::from([
            (
                "大文件.dat".to_string(),
                "extension_not_allowed".to_string()
            ),
            ("日志.log".to_string(), "extension_not_allowed".to_string()),
        ])
    );

    // 写不对的大小与模式是 USAGE，错误信息不回显输入。
    let bad_size = sandbox.import(&[&root], &["--max-size", "很大", "--json"]);
    assert_eq!(bad_size.code, 2);
    assert!(!bad_size.combined().contains("很大"));
    let bad_glob = sandbox.import(&[&root], &["--include", "[坏模式", "--json"]);
    assert_eq!(bad_glob.code, 2);
    assert!(!bad_glob.combined().contains("坏模式"));
}

// ---------------------------------------------------------------------------------------------
// NTE-001、NTE-002：随手记
// ---------------------------------------------------------------------------------------------

/// GB18030（与 GBK 在这些常用字上相同）编码的“中文口令”。
const GB18030_ZHONGWEN_KOULING: [u8; 8] = [0xD6, 0xD0, 0xCE, 0xC4, 0xBF, 0xDA, 0xC1, 0xEE];

#[test]
fn nte_001_text_stdin_and_other_encodings_store_the_same_content() {
    let sandbox = Sandbox::new("notes");
    let text = "中文口令";

    // `--text` 直接给正文。
    let first = sandbox.json_data(&["note", "add", "--text", text, "--source", "现场访谈"]);
    assert_eq!(first["created_note"], true);
    assert_eq!(first["created_document"], true);
    assert_eq!(first["size"].as_u64(), Some(text.len() as u64));
    assert_matches_schema("cli.note-add-result", &first);
    let document = first["document_id"].as_str().unwrap().to_string();

    // `--text -` 读标准输入：同样的内容得到同一个文档，并提醒重复（NTE-002）。
    let via_stdin = sandbox
        .run_stdin(&["note", "add", "--text", "-", "--json"], text.as_bytes())
        .success()
        .data();
    assert_eq!(via_stdin["document_id"], document.as_str());
    assert_eq!(via_stdin["created_document"], false);
    assert_eq!(via_stdin["created_note"], true, "append：仍新建一条笔记");
    assert_eq!(via_stdin["duplicate"]["first_method"], "note");
    assert_eq!(via_stdin["duplicate"]["first_source"], "现场访谈");

    // 带 BOM 的 UTF-8、带 BOM 的 UTF-16LE、GB18030：解码后按 UTF-8 保存，都是同一份内容。
    let mut with_bom = vec![0xEF, 0xBB, 0xBF];
    with_bom.extend_from_slice(text.as_bytes());
    let mut utf16 = vec![0xFF, 0xFE];
    utf16.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    for (label, bytes, notice) in [
        ("UTF-8 BOM", with_bom, None),
        ("UTF-16LE BOM", utf16, Some("UTF-16LE")),
        (
            "GB18030",
            GB18030_ZHONGWEN_KOULING.to_vec(),
            Some("GB18030"),
        ),
    ] {
        let run = sandbox
            .run_stdin(&["note", "add", "--text", "-", "--json"], &bytes)
            .success();
        assert_eq!(run.data()["document_id"], document.as_str(), "{label}");
        // 不是 UTF-8 时在标准错误里提示所用的编码（合法的 UTF-8 不提示）；标准输出仍只有信封。
        match notice {
            Some(encoding) => assert!(
                run.stderr.contains("已按") && run.stderr.contains(encoding),
                "{label}：{}",
                run.stderr
            ),
            None => assert!(!run.stderr.contains("已按"), "{label}：{}", run.stderr),
        }
    }

    // 笔记是 UTF-8 文本文档，出处方式为 note，没有路径。
    let provenance = sandbox.json_data(&["doc", "provenance", &document]);
    let entry = &provenance["provenance"][0];
    assert_eq!(entry["method"], "note");
    assert!(entry.get("path").is_none() && entry.get("rel_path").is_none());
    assert_eq!(entry["source"], "现场访谈");
    // 批次种类为 note，默认的批次列表不列它们，`--kind note` 才列。
    assert_eq!(sandbox.json_data(&["batch", "list"])["total"], 0);
    assert!(sandbox.json_data(&["batch", "list", "--kind", "note"])["total"].as_u64() >= Some(5));
}

#[test]
fn nte_001_bad_input_is_rejected_without_echoing_it_and_without_storing_anything() {
    let sandbox = Sandbox::new("note-errors");
    let secret = marker("NOTE-SECRET");
    let docs = || sandbox.json_data(&["doc", "list"])["page"]["total"].as_u64();
    assert_eq!(docs(), Some(0));

    // 空与只有空白：USAGE。
    for blank in ["", "   \r\n\t "] {
        let run = sandbox.run_stdin(&["note", "add", "--text", "-", "--json"], blank.as_bytes());
        assert_eq!(run.code, 2, "{}", run.stdout);
        assert_eq!(run.error_code(), "USAGE");
    }
    // 没有任何输入来源，也没有终端：USAGE，并提示用 --text -。
    let none = sandbox.run(&["note", "add", "--json"]);
    assert_eq!(none.code, 2);
    assert!(none.stdout.contains("--text -"), "{}", none.stdout);
    // 两个来源：USAGE，不读标准输入，也不回显正文。
    let two = sandbox.run_stdin(
        &[
            "note",
            "add",
            "--text",
            &secret,
            "--from-clipboard",
            "--json",
        ],
        b"ignored",
    );
    assert_eq!(two.code, 2);
    assert!(!two.combined().contains(&secret), "错误信息不得回显正文");
    // 含 NUL（二进制或没有 BOM 的 UTF-16）：USAGE，不回显前面的文字。
    let mut binary = format!("{secret} 之后是二进制").into_bytes();
    binary.extend_from_slice(&[0, 1, 2, 3]);
    let run = sandbox.run_stdin(&["note", "add", "--text", "-", "--json"], &binary);
    assert_eq!(run.code, 2);
    assert!(!run.combined().contains(&secret), "{}", run.combined());
    // 超过 16 MiB：USAGE，提示改存文件再导入；写了更多也不会被读完（读到上限加一字节就拒绝）。
    let oversized = vec![b'x'; 16 * 1024 * 1024 + 64 * 1024];
    let big = sandbox.run_stdin(&["note", "add", "--text", "-", "--json"], &oversized);
    assert_eq!(big.code, 2, "{}", big.stdout);
    assert!(
        big.stdout.contains("16 MiB") && big.stdout.contains("import"),
        "{}",
        big.stdout
    );

    assert_eq!(docs(), Some(0), "被拒绝的输入不得入库");
}

#[test]
fn nte_002_duplicates_are_reported_against_notes_and_imported_files_and_remind_creates_nothing() {
    let sandbox = Sandbox::new("note-duplicates");
    // 先把一段文字作为文件导入，再记同样内容的笔记：提醒里指出它首次是一个文件。
    let body = "OA 管理员账号说明：见内部台账";
    let file = write_file(&sandbox.src(), "口令说明.txt", body.as_bytes());
    sandbox.import_ok(&[&file], &["--source", "客户邮件"]);

    let remind = sandbox.json_data(&["note", "add", "--text", body, "--on-duplicate", "remind"]);
    assert_eq!(remind["created_note"], false);
    assert_eq!(remind["created_document"], false);
    assert!(remind.get("note_id").is_none() && remind.get("batch_id").is_none());
    assert_eq!(remind["duplicate"]["first_method"], "file");
    assert_eq!(remind["duplicate"]["first_file_name"], "口令说明.txt");
    assert_eq!(remind["duplicate"]["first_source"], "客户邮件");
    assert_eq!(
        sandbox.json_data(&["batch", "list", "--kind", "note"])["total"],
        0,
        "remind 不新建批次"
    );

    // 默认 append：新建笔记与出处，提醒仍然给出，文本输出建议查看全部出处。
    let appended = sandbox.run(&["note", "add", "--text", body]).success();
    assert!(appended.stdout.contains("提醒"), "{}", appended.stdout);
    assert!(
        appended.stderr.contains("doc provenance"),
        "{}",
        appended.stderr
    );
    let document = remind["document_id"].as_str().unwrap();
    let provenance = sandbox.json_data(&["doc", "provenance", document]);
    assert_eq!(provenance["provenance"].as_array().map(Vec::len), Some(2));
    assert_eq!(provenance["provenance"][1]["method"], "note");
    assert_eq!(provenance["provenance"][1]["appended_duplicate"], true);
}

// ---------------------------------------------------------------------------------------------
// SEC-006：明文不落盘
// ---------------------------------------------------------------------------------------------

#[test]
fn sec_006_no_known_plaintext_is_left_in_the_data_dir_key_dir_or_temp_dir() {
    let sandbox = Sandbox::new("plaintext");
    let name_mark = marker("NAME-MARK");
    let small_mark = marker("SMALL-BODY-MARK");
    let big_mark = marker("BIG-BODY-MARK");
    let note_mark = marker("NOTE-BODY-MARK");
    let root = sandbox.src().join("明文检查");
    write_file(
        &root,
        &format!("{name_mark}.txt"),
        format!("{small_mark}\n账号 admin 口令 Hunter2-示例").as_bytes(),
    );
    // 超过 4 MiB 走两遍读取的大文件路径：标记每隔几 KiB 就出现一次。
    let filler: Vec<u8> = (0..4096u32).map(|i| (i * 31 % 251) as u8).collect();
    let mut big = Vec::with_capacity(5 * 1024 * 1024 + 8192);
    while big.len() < 5 * 1024 * 1024 {
        big.extend_from_slice(big_mark.as_bytes());
        big.extend_from_slice(&filler);
    }
    write_file(&root, "大文件.bin", &big);

    let imported = sandbox.import_ok(&[&root], &[]);
    assert_eq!(count(&imported, "imported"), 2);
    let note = sandbox
        .run_stdin(
            &["note", "add", "--text", "-", "--json"],
            format!("{note_mark} 的笔记正文").as_bytes(),
        )
        .success()
        .data();
    assert_eq!(note["created_document"], true);

    let markers = [
        name_mark.as_str(),
        small_mark.as_str(),
        big_mark.as_str(),
        note_mark.as_str(),
        "Hunter2",
    ];
    for (label, dir) in [
        ("数据目录", sandbox.data()),
        ("密钥目录", sandbox.keys()),
        ("专设的临时目录", sandbox.tmp()),
    ] {
        assert_eq!(
            find_plaintext(&dir, &markers),
            Vec::<String>::new(),
            "{label}里不得有明文或文件名"
        );
    }
    // 项目目录里只有密文：对象数等于文档数，暂存目录是空的。
    let project = sandbox.project_dir();
    assert_eq!(common::object_count(&project), 3, "两个文件加一条笔记");
    assert_eq!(common::staging_count(&project), 0, "暂存目录不残留文件");
}

// ---------------------------------------------------------------------------------------------
// LOG-004：名称与内容不进错误信息，终端输出没有原始控制字节
// ---------------------------------------------------------------------------------------------

#[test]
fn log_004_names_and_contents_never_reach_stderr_or_error_envelopes() {
    let sandbox = Sandbox::new("no-leak");
    let secret_name = marker("SECRET-NAME");
    let secret_body = marker("SECRET-BODY");
    let root = sandbox.src().join("客户资料");
    write_file(&root, &format!("{secret_name}.txt"), secret_body.as_bytes());

    // 成功的导入：名称与内容在报告（用户自己的数据）里，但不在标准错误里。
    let ok = sandbox.import(&[&root], &["--recursive"]).success();
    assert!(ok.stdout.contains(&secret_name), "报告里有用户自己的数据");
    for leaked in [&secret_name, &secret_body] {
        assert!(
            !ok.stderr.contains(leaked.as_str()),
            "标准错误里不得有资料的名称或内容：{}",
            ok.stderr
        );
    }

    // 各种失败：错误信息只含类别与写死的说明，不回显路径、名称、模式与正文。
    let missing = root.join(format!("{secret_name}-不存在"));
    let bad_source_for = format!("{}=来源", path_arg(&root.join(&secret_name)));
    let failures: Vec<(&str, common::Run)> = vec![
        ("根不存在", sandbox.import(&[&missing], &["--json"])),
        ("根不存在（文本）", sandbox.import(&[&missing], &[])),
        (
            "坏模式",
            sandbox.import(
                &[&root],
                &["--include", &format!("[{secret_name}"), "--json"],
            ),
        ),
        (
            "坏大小",
            sandbox.import(&[&root], &["--max-size", &secret_name, "--json"]),
        ),
        (
            "来源覆盖没有对应根",
            sandbox.import(&[&root], &["--source-for", &bad_source_for, "--json"]),
        ),
        (
            "批次不存在",
            sandbox.run(&["batch", "show", &secret_name, "--json"]),
        ),
        (
            "文档不存在",
            sandbox.run(&["doc", "show", &format!("doc_{secret_name}"), "--json"]),
        ),
        (
            "笔记二进制",
            sandbox.run_stdin(
                &["note", "add", "--text", "-", "--json"],
                &[secret_body.as_bytes(), &[0, 0, 0]].concat(),
            ),
        ),
        (
            "笔记两个来源",
            sandbox.run(&[
                "note",
                "add",
                "--text",
                &secret_body,
                "--from-clipboard",
                "--json",
            ]),
        ),
    ];
    for (label, run) in &failures {
        assert_ne!(run.code, 0, "{label} 应失败：{}", run.stdout);
        let all = run.combined();
        for leaked in [&secret_name, &secret_body] {
            assert!(
                !all.contains(leaked.as_str()),
                "{label}：错误输出回显了输入\n{all}"
            );
        }
    }
}

/// 名字里带“右到左覆盖符”的文件（Windows 与 Unix 都能建）。名字不以 .exe 结尾：Windows Defender 会拦截
/// “右到左覆盖符加可执行扩展名”的文件，导入时读取就会失败，干扰这里要检查的东西。
const RLO_NAME: &str = "报告\u{202E}fdp.dat";

#[test]
fn log_004_terminal_output_escapes_control_and_bidi_characters_while_json_keeps_them() {
    let sandbox = Sandbox::new("terminal-safe");
    let root = sandbox.src().join("恶意名称");
    write_file(&root, RLO_NAME, b"left to right override in the name");
    write_file(
        &root,
        "零宽\u{200B}空格.txt",
        b"zero width space in the name",
    );
    // Unix 的文件名里可以有 ESC；Windows 不允许控制字符。
    #[cfg(unix)]
    write_file(&root, "\u{1b}[31m红色.txt", b"escape sequence in the name");

    let imported = sandbox.import(&[&root], &["--recursive"]).success();
    let doc_list = sandbox.run(&["doc", "list"]).success();
    let batch = sandbox.run(&["batch", "show", "@last"]).success();
    let listing = sandbox.run(&["batch", "list", "--kind", "all"]).success();
    let json = sandbox
        .import(&[&root], &["--recursive", "--json"])
        .success();
    let first_doc = json.data()["items"][0]["document_id"]
        .as_str()
        .unwrap()
        .to_string();
    let shown = sandbox.run(&["doc", "show", &first_doc]).success();
    let provenance = sandbox.run(&["doc", "provenance", &first_doc]).success();
    for (label, run) in [
        ("import", &imported),
        ("doc list", &doc_list),
        ("batch show", &batch),
        ("batch list", &listing),
        ("doc show", &shown),
        ("doc provenance", &provenance),
    ] {
        for text in [&run.stdout, &run.stderr] {
            let bad = raw_unsafe_chars(text);
            assert!(
                bad.is_empty(),
                "{label}：终端输出里有原始控制字符 {bad:?}\n{text}"
            );
        }
    }
    // 文本里是转义形式，用户看得出名字有问题。
    assert!(imported.stdout.contains("\\u{202E}"), "{}", imported.stdout);
    assert!(imported.stdout.contains("\\u{200B}"), "{}", imported.stdout);
    #[cfg(unix)]
    assert!(imported.stdout.contains("\\x1B[31m"), "{}", imported.stdout);
    // `--json` 保持原值，消费方自负转义；信封本身是合法 JSON。
    let names: Vec<String> = json.data()["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["path"].as_str().unwrap().to_string())
        .collect();
    assert!(
        names.iter().any(|name| name.contains('\u{202E}')),
        "{names:?}"
    );
    assert!(
        names.iter().any(|name| name.contains('\u{200B}')),
        "{names:?}"
    );
}

// ---------------------------------------------------------------------------------------------
// PLT-009、PLT-018：--json 信封、--quiet、下一步建议
// ---------------------------------------------------------------------------------------------

#[test]
fn plt_009_new_commands_emit_one_line_envelopes_that_match_their_schemas() {
    let sandbox = Sandbox::new("envelopes");
    let root = sandbox.src().join("信封");
    write_file(&root, "甲.txt", "甲".as_bytes());
    write_file(&root, "乙.txt", "乙".as_bytes());

    let import = sandbox
        .import(&[&root], &["--recursive", "--json"])
        .success();
    let envelope = import.envelope();
    assert_eq!(envelope["ok"], true);
    assert_matches_schema("cli.envelope", &envelope);
    assert_matches_schema("cli.import-report", &envelope["data"]);
    let batch = envelope["data"]["batch"]["batch_id"]
        .as_str()
        .unwrap()
        .to_string();
    let doc = document_ids(&envelope["data"])[0].clone();

    for (args, contract) in [
        (vec!["batch", "list"], "cli.batch-list"),
        (
            vec!["batch", "list", "--kind", "all", "--limit", "5"],
            "cli.batch-list",
        ),
        (vec!["batch", "show", batch.as_str()], "cli.import-report"),
        (
            vec![
                "batch", "show", "@last", "--status", "imported", "--limit", "1", "--offset", "1",
            ],
            "cli.import-report",
        ),
        (vec!["doc", "list"], "cli.doc-list"),
        (
            vec!["doc", "list", "--batch", batch.as_str(), "--limit", "1"],
            "cli.doc-list",
        ),
        (vec!["doc", "show", doc.as_str()], "cli.doc-detail"),
        (
            vec!["doc", "provenance", doc.as_str()],
            "cli.doc-provenance",
        ),
        (
            vec!["note", "add", "--text", "一条笔记"],
            "cli.note-add-result",
        ),
    ] {
        let mut full = args.clone();
        full.push("--json");
        let run = sandbox.run(&full).success();
        let envelope = run.envelope();
        assert_eq!(envelope["ok"], true, "{args:?}");
        assert_matches_schema("cli.envelope", &envelope);
        assert_matches_schema(contract, &envelope["data"]);
    }

    // 失败也是信封：ok=false 与错误码、退出码对应。
    for (args, code, exit) in [
        (vec!["batch", "show", "00000000"], "NOT_FOUND", 3),
        (vec!["doc", "show", "doc_ffffffffffffffff"], "NOT_FOUND", 3),
        (vec!["import"], "USAGE", 2),
        (vec!["note", "add", "--text", ""], "USAGE", 2),
    ] {
        let mut full = args.clone();
        full.push("--json");
        let run = sandbox.run(&full);
        assert_eq!(run.code, exit, "{args:?}：{}", run.stdout);
        let envelope = run.envelope();
        assert_eq!(envelope["ok"], false);
        assert_eq!(envelope["error"]["code"], code, "{args:?}");
        assert_matches_schema("cli.envelope", &envelope);
    }
}

#[test]
fn plt_018_next_steps_go_to_stderr_and_quiet_turns_them_and_other_notices_off() {
    let sandbox = Sandbox::new("quiet");
    let root = sandbox.src().join("安静");
    write_file(&root, "a.txt", b"quiet sample a");
    write_file(&root, "b.txt", b"quiet sample b");

    // 第一次运行：新生成主密钥，提示位置与备份；下一步建议在标准错误里（--json 时也一样，标准输出只有信封）。
    let first = sandbox
        .import(&[&root], &["--recursive", "--json"])
        .success();
    assert!(first.stderr.contains("主密钥"), "{}", first.stderr);
    assert!(first.stderr.contains("下一步"), "{}", first.stderr);
    assert!(
        first.stderr.contains("doc list --batch"),
        "{}",
        first.stderr
    );
    first.envelope();

    // 文本模式：建议只在标准错误里，标准输出是报告。
    let text = sandbox.import(&[&root], &["--recursive"]).success();
    assert!(text.stderr.contains("下一步") && !text.stdout.contains("下一步"));
    // 建议里只有批次 ID 与文档 ID（命令可直接复制），没有资料的名称。
    assert!(
        !text.stderr.contains("a.txt") && !text.stderr.contains("安静"),
        "{}",
        text.stderr
    );

    // --quiet：关闭下一步建议；报告与退出码不变；错误信息照常。
    let quiet = sandbox
        .import(&[&root], &["--recursive", "--quiet"])
        .success();
    assert!(!quiet.stderr.contains("下一步"), "{}", quiet.stderr);
    assert!(quiet.stdout.contains("扫描 2 个文件"), "{}", quiet.stdout);
    let missing = sandbox.import(&[&root.join("没有")], &["--quiet"]);
    assert_eq!(missing.code, 3);
    assert!(!missing.stderr.trim().is_empty(), "--quiet 不吞错误信息");

    // 主密钥提示不属于 --quiet 关闭的内容：全新环境里带 --quiet 仍然给出。
    let fresh = Sandbox::new("quiet-fresh");
    let first_quiet = fresh.run(&["init", "--quiet"]).success();
    assert!(
        first_quiet.stderr.contains("主密钥"),
        "{}",
        first_quiet.stderr
    );
}
