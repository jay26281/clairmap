//! 已有人工类别的资料再导入一次、另外指定类别：不改，回执写明几份没改、现在是什么、怎样改过去（ING-017）。

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::{Sandbox, path_arg, write_file};
use serde_json::{Value, json};

const FIRST: &str = "credentials";
const MANUAL: &str = "network_assets";
const LATER: &str = "business_data";

fn import(sandbox: &Sandbox, root: &Path, extra: &[&str]) -> Value {
    let mut options = vec!["--no-parse"];
    options.extend_from_slice(extra);
    sandbox.import_ok(&[root], &options)
}

fn id(data: &Value) -> String {
    data["items"][0]["document_id"]
        .as_str()
        .expect("文档 ID")
        .to_owned()
}

/// 文件名 →（类别，来源依据）。
fn categories(sandbox: &Sandbox) -> BTreeMap<String, (String, String)> {
    sandbox.json_data(&["doc", "list", "--limit", "1000"])["documents"]
        .as_array()
        .expect("清单")
        .iter()
        .map(|row| {
            let text = |key: &str| row["category"][key].as_str().unwrap_or("").to_owned();
            (
                row["first_file_name"].as_str().unwrap_or("").to_owned(),
                (text("value"), text("basis")),
            )
        })
        .collect()
}

/// 命令拆成参数（没有引号要处理），去掉开头的 `clairmap`。
fn args(command: &Value) -> Vec<String> {
    let mut words = command.as_str().expect("命令").split_whitespace();
    assert_eq!(words.next(), Some("clairmap"));
    words.map(str::to_owned).collect()
}

fn run(sandbox: &Sandbox, command: &[String]) -> Value {
    sandbox.json_data(&command.iter().map(String::as_str).collect::<Vec<_>>())
}

/// 五份资料：手动归过、以前导入指定、随手记指定、没归过、手动清掉。
fn mixed(tag: &str) -> (Sandbox, PathBuf) {
    let sandbox = Sandbox::new(tag);
    let src = sandbox.src();
    let file = |name: &str| write_file(&src, name, format!("虚构资料 {name}\n").as_bytes());
    let classify = |document: &str, extra: &[&str]| {
        let mut args = vec!["doc", "classify", document];
        args.extend_from_slice(extra);
        sandbox.json_data(&args)
    };
    let manual = id(&import(
        &sandbox,
        &file("a-manual.txt"),
        &["--category", FIRST, "--tag", "甲"],
    ));
    classify(&manual, &["--category", MANUAL, "--tag", "手打的"]);
    import(&sandbox, &file("b-import.txt"), &["--category", FIRST]);
    let note = file("c-note.txt");
    let text = std::fs::read(&note).expect("读");
    sandbox
        .run_stdin(
            &[
                "note",
                "add",
                "--text",
                "-",
                "--category",
                MANUAL,
                "--no-parse",
            ],
            &text,
        )
        .success();
    import(&sandbox, &file("d-none.txt"), &[]);
    let cleared = id(&import(
        &sandbox,
        &file("e-cleared.txt"),
        &["--category", FIRST],
    ));
    classify(&cleared, &["--clear-category"]);
    (sandbox, src)
}

// REQ: ING-017、ING-005
#[test]
fn ing_017_importing_again_keeps_every_human_category_and_says_so() {
    let (sandbox, src) = mixed("keep");
    let before = categories(&sandbox);
    let receipt = import(&sandbox, &src, &["--category", LATER, "--tag", "乙"]);
    let after = categories(&sandbox);
    for name in ["a-manual.txt", "b-import.txt"] {
        assert_eq!(after[name], before[name], "{name}：类别和来源都不变");
    }
    assert_eq!(before["a-manual.txt"], (MANUAL.into(), "cli".into()));
    assert_eq!(before["b-import.txt"], (FIRST.into(), "import".into()));
    for name in ["d-none.txt", "e-cleared.txt"] {
        assert_eq!(after[name], (LATER.into(), "import".into()), "{name}");
    }
    let category = &receipt["category"];
    assert_eq!(
        (&category["requested"], &category["kept"]),
        (&json!(LATER), &json!(3))
    );
    assert_eq!(
        category["groups"],
        json!([
            {"category": MANUAL, "source": "manual", "count": 2},
            {"category": FIRST, "source": "import", "count": 1},
        ])
    );
    assert_eq!(category["documents"].as_array().expect("清单").len(), 3);
    let marked = receipt["items"]
        .as_array()
        .expect("条目")
        .iter()
        .filter(|item| item.get("kept_category").is_some())
        .count();
    assert_eq!(marked, 3, "逐份标得出");

    // 批次报告同样写着；文本写明份数、现在的类别与命令。
    let batch = receipt["batch"]["batch_id"].as_str().expect("批次");
    assert_eq!(
        sandbox.json_data(&["batch", "show", batch])["category"],
        *category
    );
    let text = sandbox.run(&["batch", "show", batch]).success().stdout;
    for part in [
        "3 份已有人工类别，没有改成这次指定的“业务数据”",
        "网络与资产 2 份（手动归的）",
        "账号与凭据 1 份（以前导入时指定的）",
    ] {
        assert!(text.contains(part), "{part}\n{text}");
    }

    // 标签照旧往上加，手动打的不丢。
    let listed = sandbox.json_data(&["doc", "list", "--limit", "1000"]);
    let tags: Vec<&str> = listed["documents"]
        .as_array()
        .expect("清单")
        .iter()
        .find(|row| row["first_file_name"] == "a-manual.txt")
        .and_then(|row| row["tags"].as_array())
        .expect("标签")
        .iter()
        .filter_map(|tag| tag["value"].as_str())
        .collect();
    assert_eq!(tags, ["乙", "手打的", "甲"]);

    // 照命令改：先不带 --apply 看一遍，什么都不改；两种来源分开改，只改没改的那几份。
    let commands = category["commands"].as_array().expect("命令");
    assert_eq!(commands.len(), 2);
    let import_command = commands
        .iter()
        .find(|row| row["source"] == "import")
        .expect("导入指定的");
    let words = args(&import_command["command"]);
    let look: Vec<String> = words
        .iter()
        .filter(|word| *word != "--apply")
        .cloned()
        .collect();
    let preview = run(&sandbox, &look);
    assert_eq!(preview["category_changed"], 0);
    assert_eq!(
        preview["preview"],
        json!([{"category": FIRST, "source": "import", "count": 1}])
    );
    assert_eq!(categories(&sandbox), after, "预告不改");
    assert_eq!(run(&sandbox, &words)["category_changed"], 1);
    let changed = categories(&sandbox);
    assert_eq!(changed["b-import.txt"], (LATER.into(), "cli".into()));
    assert_eq!(
        changed["a-manual.txt"], before["a-manual.txt"],
        "手动归的没动"
    );
    let left = sandbox.json_data(&["batch", "show", batch]);
    assert_eq!(left["category"]["kept"], 2);

    let manual = args(&left["category"]["commands"][0]["command"]);
    assert_eq!(run(&sandbox, &manual)["category_changed"], 2);
    assert!(
        sandbox
            .json_data(&["batch", "show", batch])
            .get("category")
            .is_none(),
        "都改过去以后不再提"
    );
}

// REQ: ING-017
#[test]
fn ing_017_the_same_category_or_a_later_choice_is_not_a_conflict() {
    let (sandbox, src) = mixed("keep-same");
    let file = src.join("a-manual.txt");
    let before = categories(&sandbox)["a-manual.txt"].clone();
    let same = import(&sandbox, &file, &["--category", MANUAL]);
    assert!(same.get("category").is_none(), "{same}");
    assert!(same["items"][0].get("kept_category").is_none());
    assert_eq!(
        categories(&sandbox)["a-manual.txt"],
        before,
        "来源不许变成导入"
    );
    assert!(import(&sandbox, &file, &[]).get("category").is_none());

    // 导入时照指定的归了，之后用户自己改成别的：不是“没改”。
    let new = write_file(&src, "f-new.txt", b"new\n");
    let first = import(&sandbox, &new, &["--category", LATER]);
    let batch = first["batch"]["batch_id"].as_str().expect("批次");
    sandbox.json_data(&["doc", "classify", &id(&first), "--category", MANUAL]);
    assert!(
        sandbox
            .json_data(&["batch", "show", batch])
            .get("category")
            .is_none()
    );
}

// REQ: ING-017、ING-005（只提醒的什么都不登记，类别也没有用上）
#[test]
fn ing_017_reminded_duplicates_say_the_category_was_not_used() {
    let (sandbox, src) = mixed("keep-remind");
    let before = categories(&sandbox);
    let receipt = import(
        &sandbox,
        &src,
        &["--category", LATER, "--on-duplicate", "remind"],
    );
    assert_eq!(categories(&sandbox), before);
    assert_eq!(
        (
            &receipt["category"]["kept"],
            &receipt["category"]["not_registered"]
        ),
        (&json!(0), &json!(5))
    );
    let batch = receipt["batch"]["batch_id"].as_str().expect("批次");
    let text = sandbox.run(&["batch", "show", batch]).success().stdout;
    assert!(
        text.contains("5 份重复的资料只提醒、什么都没登记"),
        "{text}"
    );
}

// REQ: ING-017、ING-004（注销以后重新登记：以前的人工类别还在，照样不改）
#[test]
fn ing_017_a_document_registered_again_keeps_its_category() {
    for policy in ["append", "remind"] {
        let (sandbox, src) = mixed("keep-restored");
        let file = src.join("a-manual.txt");
        let document = id(&import(&sandbox, &file, &[]));
        sandbox.json_data(&["doc", "delete", &document, "--yes"]);
        let receipt = import(
            &sandbox,
            &file,
            &["--category", LATER, "--on-duplicate", policy],
        );
        assert_eq!(receipt["counts"]["restored"], 1, "{policy}");
        assert_eq!(receipt["category"]["kept"], 1, "{policy}");
        assert_eq!(categories(&sandbox)["a-manual.txt"].0, MANUAL);
        let batch = receipt["batch"]["batch_id"].as_str().expect("批次");
        let text = sandbox.run(&["batch", "show", batch]).success().stdout;
        assert!(
            text.contains("重新登记 1 份") && text.contains("1 份已有人工类别"),
            "{text}"
        );
    }
}

// REQ: NTE-002、ING-017
#[test]
fn nte_002_a_note_with_the_same_text_keeps_the_category() {
    let (sandbox, src) = mixed("keep-note");
    let text = std::fs::read(src.join("a-manual.txt")).expect("读");
    let add = |category: &str| {
        sandbox
            .run_stdin(
                &[
                    "note",
                    "add",
                    "--text",
                    "-",
                    "--category",
                    category,
                    "--no-parse",
                    "--json",
                ],
                &text,
            )
            .success()
            .data()
    };
    let kept = add(LATER);
    assert_eq!(
        kept["kept_category"],
        json!({"category": MANUAL, "source": "manual"})
    );
    assert_eq!(
        categories(&sandbox)["a-manual.txt"],
        (MANUAL.into(), "cli".into())
    );
    assert!(add(MANUAL).get("kept_category").is_none());
    // 只提醒的什么都没登记，类别没有用上；现在就是这个类别的不提。
    for (category, unused) in [(LATER, true), (MANUAL, false)] {
        let args = [
            "note",
            "add",
            "--text",
            "-",
            "--category",
            category,
            "--on-duplicate",
            "remind",
            "--no-parse",
        ];
        let json = sandbox
            .run_stdin(&[&args[..], &["--json"]].concat(), &text)
            .success()
            .data();
        assert_eq!(json["created_note"], false);
        assert_eq!(json.get("category_not_used").is_some(), unused, "{json}");
        let shown = sandbox.run_stdin(&args, &text).success().stdout;
        assert_eq!(shown.contains("这次指定的类别没有用上"), unused, "{shown}");
    }
    assert_eq!(
        run(&sandbox, &args(&kept["classify_command"]))["category_changed"],
        1
    );
    assert_eq!(categories(&sandbox)["a-manual.txt"].0, LATER);
}

// REQ: NTE-002、ING-017（同正文的几条、重新登记、类别没用上：各说各的，都在，不打架）
#[test]
fn nte_002_a_note_receipt_says_duplicates_restoring_and_category_together() {
    let sandbox = Sandbox::new("keep-note-together");
    sandbox.init();
    let add = |category: &str, policy: &str| {
        let args = [
            "note",
            "add",
            "--text",
            "-",
            "--no-parse",
            "--category",
            category,
            "--on-duplicate",
            policy,
        ];
        let run = |args: &[&str]| {
            sandbox
                .run_stdin(args, "虚构的交接记录".as_bytes())
                .success()
        };
        run(&[&args[..], &["--json"]].concat()).data()
    };
    let shown = |category: &str, policy: &str| {
        let args = [
            "note",
            "add",
            "--text",
            "-",
            "--no-parse",
            "--category",
            category,
            "--on-duplicate",
            policy,
        ];
        sandbox
            .run_stdin(&args, "虚构的交接记录".as_bytes())
            .success()
            .stdout
    };
    let check = |text: &str, said: &[&str], unsaid: &[&str]| {
        for part in said {
            assert!(text.contains(part), "应写 {part}\n{text}");
        }
        for part in unsaid {
            assert!(!text.contains(part), "不应写 {part}\n{text}");
        }
    };
    let first = add(MANUAL, "append");
    let again = add(LATER, "append");
    assert_eq!(again["existing_notes_total"], 1);
    assert_eq!(again["kept_category"]["category"], MANUAL);
    let text = shown(LATER, "append");
    check(
        &text,
        &[
            "已记下一条笔记",
            "已有同样内容的 2 条随手记",
            "类别没有改",
            "要改过去",
        ],
        &["没有用上", "重新登记", "没有新记一条"],
    );
    let text = shown(LATER, "remind");
    check(
        &text,
        &[
            "没有新记一条",
            "已有同样内容的 3 条随手记",
            "这次指定的类别没有用上",
        ],
        &["类别没有改", "重新登记", "已记下"],
    );

    // 几条都删掉以后再记：重新登记，没有同正文的可列，原来的类别还在。
    let document = first["document_id"].as_str().expect("文档");
    let notes = sandbox.json_data(&["doc", "show", document]);
    for note in notes["notes"].as_array().expect("随手记") {
        let note = note["note_id"].as_str().expect("编号");
        sandbox.json_data(&["note", "delete", note, "--yes"]);
    }
    let text = shown(LATER, "remind");
    check(
        &text,
        &["已记下一条笔记", "已重新登记", "类别没有改"],
        &["已有同样内容", "没有用上", "没有新记一条"],
    );
}

// REQ: ING-017、ING-009（外层与子文件各按自己的判，回执把子文件也算进去）
#[test]
fn ing_017_container_members_count_in_the_receipt() {
    let Some(worker) = std::env::var_os("CLAIRMAP_TEST_PROD_WORKER_EXE") else {
        eprintln!("跳过：未设置 CLAIRMAP_TEST_PROD_WORKER_EXE");
        return;
    };
    let sandbox = Sandbox::with_worker("keep-container", Path::new(&worker));
    sandbox.init();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/corpus/finance-bank/压缩包/payfe_conf_backup_20261016.tar");
    let archive = write_file(
        &sandbox.src(),
        "synthetic.tar",
        &std::fs::read(fixture).expect("样本"),
    );
    let import = |category: &str| {
        let path = path_arg(&archive);
        let args = [
            "import",
            &path,
            "--category",
            category,
            "--until",
            "parse",
            "--json",
        ];
        sandbox
            .run_within(&args, Duration::from_secs(300))
            .success()
            .data()
    };
    let first = import(FIRST);
    assert!(first.get("category").is_none(), "{}", first["category"]);
    let outer = id(&first);
    let members = sandbox.json_data(&["doc", "list", "--parent", &outer, "--limit", "1000"]);
    let members = members["documents"].as_array().expect("子文件").clone();
    assert!(members.len() > 2);
    let changed = members[0]["document_id"].as_str().expect("ID");
    sandbox.json_data(&["doc", "classify", changed, "--category", MANUAL]);
    let cleared = members[1]["document_id"].as_str().expect("ID");
    sandbox.json_data(&["doc", "classify", cleared, "--clear-category"]);

    let again = import(LATER);
    let category = &again["category"];
    // 外层与没动过的子文件是导入时指定的，一份是手动归的；清掉的那份没有类别，不算没改，也不按这次的归。
    let total = members.len() as u64;
    assert_eq!(category["kept"], total, "{category}");
    assert_eq!(
        category["groups"],
        json!([
            {"category": MANUAL, "source": "manual", "count": 1},
            {"category": FIRST, "source": "import", "count": total - 1},
        ])
    );
    let still = sandbox.json_data(&["doc", "show", cleared]);
    assert_ne!(still["document"]["category"]["value"], LATER);
    let command = category["commands"]
        .as_array()
        .expect("命令")
        .iter()
        .find(|row| row["source"] == "import")
        .expect("导入指定的");
    assert_eq!(
        run(&sandbox, &args(&command["command"]))["category_changed"],
        total - 1
    );
}

/// 装好 worker 的沙盒与一份压缩包；没有生产 worker 时为空。
fn with_archive(tag: &str) -> Option<(Sandbox, String)> {
    let Some(worker) = std::env::var_os("CLAIRMAP_TEST_PROD_WORKER_EXE") else {
        eprintln!("跳过：未设置 CLAIRMAP_TEST_PROD_WORKER_EXE");
        return None;
    };
    let sandbox = Sandbox::with_worker(tag, Path::new(&worker));
    sandbox.init();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/corpus/finance-bank/压缩包/payfe_conf_backup_20261016.tar");
    let body = std::fs::read(fixture).expect("样本");
    let archive = path_arg(&write_file(&sandbox.src(), "synthetic.tar", &body));
    Some((sandbox, archive))
}

fn members(sandbox: &Sandbox, outer: &str) -> Vec<Value> {
    sandbox.json_data(&["doc", "list", "--parent", outer, "--limit", "1000"])["documents"]
        .as_array()
        .expect("子文件")
        .clone()
}

// REQ: ING-017、ING-009（两次导入之后才展开：子文件归成第一次指定的，第二批的回执与命令都要管到）
#[test]
fn ing_017_members_expanded_after_a_second_import_are_counted_and_changed() {
    let Some((sandbox, archive)) = with_archive("keep-late") else {
        return;
    };
    let import = |category: &str| {
        sandbox.json_data(&["import", &archive, "--category", category, "--no-parse"])
    };
    let outer = id(&import(FIRST));
    let second = import(LATER);
    assert_eq!(second["category"]["kept"], 1, "只有外层");
    sandbox
        .run_within(&["parse", "run", "--json"], Duration::from_secs(300))
        .success();
    let total = members(&sandbox, &outer).len() as u64 + 1;
    assert!(total > 3);
    let batch = second["batch"]["batch_id"].as_str().expect("批次");
    let category = sandbox.json_data(&["batch", "show", batch])["category"].clone();
    assert_eq!(
        category["groups"],
        json!([{"category": FIRST, "source": "import", "count": total}])
    );
    let command = args(&category["commands"][0]["command"]);
    assert_eq!(run(&sandbox, &command)["category_changed"], total);
    assert!(
        sandbox
            .json_data(&["batch", "show", batch])
            .get("category")
            .is_none()
    );
}

// REQ: ING-017、ING-009（没归过类的子文件不按这次的归，回执写明）
#[test]
fn ing_017_unclassified_members_of_an_archive_are_mentioned() {
    let Some((sandbox, archive)) = with_archive("keep-members") else {
        return;
    };
    let import = |extra: &[&str]| {
        let mut args = vec!["import", &archive, "--until", "parse", "--json"];
        args.extend_from_slice(extra);
        sandbox
            .run_within(&args, Duration::from_secs(300))
            .success()
            .data()
    };
    let outer = id(&import(&[]));
    let receipt = import(&["--category", LATER]);
    let count = members(&sandbox, &outer).len();
    assert_eq!(receipt["category"]["kept"], 0);
    assert_eq!(
        receipt["category"]["members_unclassified"], count,
        "{receipt}"
    );
    let batch = receipt["batch"]["batch_id"].as_str().expect("批次");
    let text = sandbox.run(&["batch", "show", batch]).success().stdout;
    assert!(
        text.contains(&format!("{count} 份子文件没归过类")),
        "{text}"
    );
}

// REQ: ING-017
#[test]
fn ing_017_only_kept_is_refused_with_anything_else() {
    let (sandbox, _) = mixed("keep-usage");
    for extra in [
        &["--only-kept", "manual"][..],
        &["--only-kept", "manual", "--batch", "@last"],
        &[
            "--only-kept",
            "manual",
            "--batch",
            "@last",
            "--category",
            LATER,
            "--tag",
            "甲",
        ],
        &["--batch", "@last", "--category", LATER, "--apply"],
    ] {
        let args: Vec<&str> = ["doc", "classify"].iter().chain(extra).copied().collect();
        sandbox.run(&args).exits(2);
    }
}
