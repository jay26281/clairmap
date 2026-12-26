//! 重新解析人工处理过的实体所在的资料：做之前留下来问，做完说清哪几个、怎么接回（EXT-010、NTE-003、PRS-009）。
//! 需要 CLAIRMAP_TEST_PROD_WORKER_EXE 指向生产 worker；没设时跳过。样本全是虚构内容。

mod common;

use std::path::PathBuf;
use std::time::Duration;

use common::{Run, Sandbox, path_arg, write_file};
use serde_json::Value;

const LIMIT: Duration = Duration::from_secs(120);
const PEOPLE: &str = r#"
format_version = 1
id = "example.reparse-people"
name = "虚构人名"
version = "1.0.0"
kind = "keywords"
produces = "person"

[[entries]]
key = "林知遥"

[[entries]]
key = "FICTIONAL"
"#;

/// 识别模型所在的目录；没设时沙盒里没有模型，补做识别照样会跳过。
fn models() -> Option<PathBuf> {
    std::env::var_os("CLAIRMAP_OCR_MODELS").map(PathBuf::from)
}

fn sandbox(tag: &str) -> Option<Sandbox> {
    let worker = std::env::var_os("CLAIRMAP_TEST_PROD_WORKER_EXE")
        .map(PathBuf::from)
        .filter(|path| path.is_file());
    let Some(worker) = worker else {
        eprintln!("跳过：没有设置 CLAIRMAP_TEST_PROD_WORKER_EXE");
        return None;
    };
    let sandbox = Sandbox::with_worker(tag, &worker);
    if let Some(from) = models() {
        let to = sandbox.root().join("install/runtime/ocr");
        std::fs::create_dir_all(&to).unwrap();
        for model in &clairmap_contracts::ocr::MODELS {
            std::fs::copy(from.join(model.file), to.join(model.file)).expect("复制识别模型");
        }
    }
    sandbox.init();
    let dict = write_file(&sandbox.src(), "people.dict.toml", PEOPLE.as_bytes());
    sandbox
        .run(&["dict", "import", &path_arg(&dict), "--json"])
        .success();
    Some(sandbox)
}

fn import(sandbox: &Sandbox, name: &str, body: &[u8]) -> String {
    let path = write_file(&sandbox.src(), name, body);
    let data = sandbox
        .run_within(&["import", "--no-ocr", &path_arg(&path), "--json"], LIMIT)
        .success()
        .data();
    assert_eq!(data["parse"]["done"], 1, "{data}");
    // 忙的机器上导入接着处理的那一段可能没做完。
    run(sandbox, &["pipeline", "run"]);
    data["items"][0]["document_id"].as_str().unwrap().into()
}

fn mention(sandbox: &Sandbox, doc: &str) -> String {
    let list = sandbox.json_data(&["mention", "list", "--doc", doc, "--entity-type", "person"]);
    assert_eq!(list["items"].as_array().map(Vec::len), Some(1), "{list}");
    list["items"][0]["id"].as_str().unwrap().into()
}

fn register(sandbox: &Sandbox, doc: &str) -> String {
    let created = sandbox.json_data(&["entity", "create", &mention(sandbox, doc)]);
    created["canonical_entity_ids"][0].as_str().unwrap().into()
}

fn generation(sandbox: &Sandbox, doc: &str) -> u64 {
    sandbox.json_data(&["doc", "show", doc])["parse"]["generation"]
        .as_u64()
        .unwrap()
}

fn retired(sandbox: &Sandbox, entity: &str) -> bool {
    sandbox.json_data(&["entity", "show", entity])["entity"]["retired"] == true
}

fn run(sandbox: &Sandbox, args: &[&str]) -> Run {
    sandbox.run_within(args, LIMIT)
}

/// 一页文字加一页扫描图的 PDF。PNG 的 IDAT 就是带预测器的 Flate 数据，直接放进图片对象。
fn mixed_pdf(line: &str) -> Vec<u8> {
    let png = include_bytes!("../../clairmap-worker/tests/data/image/ocr-lines.png");
    let word = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
    let (width, height, depth, color) = (word(16), word(20), png[24], png[25]);
    let (space, colors) = match color {
        0 => ("/DeviceGray", 1),
        2 => ("/DeviceRGB", 3),
        _ => panic!("样本 PNG 应是灰度或 RGB"),
    };
    let mut idat = Vec::new();
    let mut at = 8;
    while at + 8 <= png.len() {
        let len = word(at) as usize;
        if &png[at + 4..at + 8] == b"IDAT" {
            idat.extend_from_slice(&png[at + 8..at + 8 + len]);
        }
        at += len + 12;
    }
    let stream = |dict: &str, body: &[u8]| {
        let mut out = format!("<<{dict}/Length {}>>stream\n", body.len()).into_bytes();
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendstream");
        out
    };
    let page = |resources: &str, content: u32| {
        format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 640 400]/Resources<<{resources}>>/Contents {content} 0 R>>").into_bytes()
    };
    let objects = [
        b"<</Type/Catalog/Pages 2 0 R>>".to_vec(),
        b"<</Type/Pages/Count 2/Kids[3 0 R 4 0 R]>>".to_vec(),
        page("/Font<</F1 5 0 R>>", 6),
        page("/XObject<</I 8 0 R>>", 7),
        b"<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".to_vec(),
        stream(
            "",
            format!("BT /F1 18 Tf 40 300 Td ({line}) Tj ET").as_bytes(),
        ),
        stream(
            "",
            format!("q {width} 0 0 {height} 0 100 cm /I Do Q").as_bytes(),
        ),
        stream(
            &format!(
                "/Type/XObject/Subtype/Image/Width {width}/Height {height}/BitsPerComponent {depth}/ColorSpace{space}/Filter/FlateDecode/DecodeParms<</Predictor 15/Colors {colors}/BitsPerComponent {depth}/Columns {width}>>"
            ),
            &idat,
        ),
    ];
    let mut pdf = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        pdf.extend_from_slice(object);
        pdf.extend_from_slice(b"\nendobj\n");
    }
    let xref = pdf.len();
    pdf.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for offset in offsets {
        pdf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer<</Size {}/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    pdf
}

// REQ: EXT-010, NTE-003
#[test]
fn ext_010_reparse_asks_first_and_tells_how_to_register_again() {
    let Some(s) = sandbox("reparse-asks") else {
        return;
    };
    let doc = import(
        &s,
        "值班.txt",
        "【测试样本·虚拟数据】值班人：林知遥\n".as_bytes(),
    );
    let plain = import(
        &s,
        "说明.txt",
        "【测试样本·虚拟数据】没有登记过谁\n".as_bytes(),
    );
    let entity = register(&s, &doc);
    s.run(&["entity", "confirm", &entity, "--json"]).success();

    // 不带参数：什么都不做，名单与确认的办法都给出来。
    let refused = run(&s, &["doc", "reparse", &doc, "--json"]).exits(2);
    assert_eq!(refused.error_code(), "USAGE");
    let held = refused.data()["registered_loss"]["held"].clone();
    assert_eq!(
        (&held["reason"], &held["documents"], &held["entities"]),
        (&"registered_entities".into(), &1.into(), &1.into()),
        "{held}"
    );
    let row = &held["items"][0]["entities"][0];
    assert_eq!(
        (&row["entity_id"], &row["impact"], &row["state"]),
        (
            &entity.as_str().into(),
            &"possible".into(),
            &"confirmed".into()
        )
    );
    assert_eq!(generation(&s, &doc), 0);
    assert!(!retired(&s, &entity));
    let text = run(&s, &["doc", "reparse", &doc]).exits(2);
    assert!(text.stdout.contains("林知遥"), "{}", text.stdout);
    assert!(
        text.stdout.contains(&format!(
            "clairmap doc reparse {doc} --registered-confirmation {} --project ",
            held["confirmation"].as_str().unwrap()
        )),
        "{}",
        text.stdout
    );
    assert!(!text.stdout.contains("解析完成"), "{}", text.stdout);
    // 错误文字会进日志与终端记录，不带资料里的名字。
    assert!(!text.stderr.contains("林知遥"), "{}", text.stderr);

    // 只列不做：同一份名单、同一个代号。
    let list = |doc: &str| run(&s, &["doc", "reparse", doc, "--list-registered", "--json"]);
    let listed = list(&doc).success().data();
    assert_eq!(listed["registered_loss"]["held"], held);
    let none = list(&plain).success().data();
    assert!(none.get("registered_loss").is_none(), "{none}");
    assert_eq!((generation(&s, &doc), generation(&s, &plain)), (0, 0));
    let text = run(&s, &["doc", "reparse", &plain, "--list-registered"]).success();
    assert!(text.stdout.contains("什么都没有做"), "{}", text.stdout);

    // 没有登记过的资料照旧。
    let same = run(&s, &["doc", "reparse", &plain, "--json"])
        .success()
        .data();
    assert!(same.get("registered_loss").is_none(), "{same}");

    // 名单在这期间变了，旧代号不算数。
    let stale = run(
        &s,
        &[
            "doc",
            "reparse",
            &doc,
            "--registered-confirmation",
            "0000000000000000",
            "--json",
        ],
    )
    .exits(2);
    assert_eq!(stale.data()["registered_loss"]["held"], held);

    let done = run(
        &s,
        &["doc", "reparse", &doc, "--invalidate-registered", "--json"],
    )
    .success()
    .data();
    let loss = &done["registered_loss"];
    assert_eq!(loss["total"], 1, "{done}");
    let next = &loss["entities"][0]["next"][0];
    assert_eq!(next["action"], "register", "{loss}");
    assert!(retired(&s, &entity));
    let shown = s.run(&["entity", "show", &entity]).success();
    let command = format!(
        "clairmap entity create {}",
        next["mention_id"].as_str().unwrap()
    );
    assert!(shown.stdout.contains(&command), "{}", shown.stdout);
    let again = s.json_data(&["entity", "create", next["mention_id"].as_str().unwrap()]);
    assert_ne!(again["canonical_entity_ids"][0], entity.as_str());
}

// REQ: EXT-010, NTE-003
#[test]
fn nte_003_reparsing_one_of_two_documents_separates_partial_from_retired() {
    let Some(s) = sandbox("reparse-partial") else {
        return;
    };
    let first = import(
        &s,
        "甲.txt",
        "【测试样本·虚拟数据】值班人：林知遥\n".as_bytes(),
    );
    let second = import(
        &s,
        "乙.txt",
        "【测试样本·虚拟数据】联系人是林知遥，备用\n".as_bytes(),
    );
    let (a, b) = (register(&s, &first), register(&s, &second));
    let merged = s.json_data(&["entity", "merge", &a, &b]);
    let whole = merged["canonical_entity_ids"][0]
        .as_str()
        .unwrap()
        .to_owned();

    let held = run(&s, &["doc", "reparse", &first, "--json"])
        .exits(2)
        .data();
    let row = &held["registered_loss"]["held"]["items"][0]["entities"][0];
    assert_eq!(row["impact"], "possible", "{held}");
    let text = run(&s, &["doc", "reparse", &first, "--invalidate-registered"]).success();
    assert!(text.stdout.contains("还在、但少了"), "{}", text.stdout);
    assert!(!text.stdout.contains("整个失效了的"), "{}", text.stdout);
    assert!(!retired(&s, &whole));
    // 照提示接回来：先登记这份上的提及，再并到还在的实体。
    let current = s.json_data(&["entity", "show", &whole])["entity"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        text.stdout
            .contains(&format!("clairmap entity merge {current}")),
        "{}",
        text.stdout
    );
    let new = register(&s, &first);
    s.run(&["entity", "merge", &current, &new, "--json"])
        .success();
    let documents: std::collections::BTreeSet<_> =
        s.json_data(&["entity", "show", &current])["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["retired"] == false)
            .map(|item| item["document_id"].as_str().unwrap().to_owned())
            .collect();
    assert_eq!(documents, [first, second].into());
}

// REQ: PRS-009, EXT-010, PLT-019
#[test]
fn prs_009_ocr_catch_up_keeps_registered_documents_visible_until_confirmed() {
    let Some(s) = sandbox("ocr-registered") else {
        return;
    };
    let a = import(&s, "a.pdf", &mixed_pdf("TEST SAMPLE alpha FICTIONAL"));
    let b = import(&s, "b.pdf", &mixed_pdf("TEST SAMPLE beta FICTIONAL"));
    let free = import(&s, "c.pdf", &mixed_pdf("TEST SAMPLE gamma"));
    let one = register(&s, &a);

    // 没有登记的照做，有登记的留着；第二次再跑仍然列出。
    for (round, taken) in [(1, 2), (2, 0)] {
        let batch = run(&s, &["parse", "run", "--ocr-pending", "--json"]).exits(10);
        assert_eq!(batch.error_code(), "PARTIAL");
        let data = batch.data();
        if round == 1 || models().is_some() {
            // 沙盒里没有模型时补做仍是“跳过”，第二次还会再排，数目不同。
            assert!(data["taken"].as_u64().unwrap() >= taken, "{data}");
        }
        assert_eq!(data["failed"], 0, "{data}");
        let held = &data["registered_loss"]["held"];
        assert_eq!(held["items"].as_array().map(Vec::len), Some(1), "{held}");
        assert_eq!(held["items"][0]["document_id"], a.as_str());
        assert_eq!(generation(&s, &a), 0);
        assert!(generation(&s, &b) > 0 && generation(&s, &free) > 0);
        assert!(!retired(&s, &one));
    }
    let status = s.json_data(&["pipeline", "status"]);
    let parse = &status["segments"][0];
    assert!(
        parse["waiting"].as_array().unwrap().iter().any(|wait| {
            wait["count"] == 1
                && wait["condition"]
                    == if models().is_some() {
                        "registered_entities"
                    } else {
                        "registered_ocr_unavailable"
                    }
        }),
        "{parse}"
    );
    assert_eq!(parse["state"], "waiting", "{parse}");
    let listed = s.json_data(&["doc", "list"]);
    for row in listed["documents"].as_array().unwrap() {
        let waiting = row.get("reparse_waiting").and_then(Value::as_u64);
        assert_eq!(
            waiting,
            (row["document_id"] == a.as_str()).then_some(1),
            "{row}"
        );
    }
    assert!(
        s.run(&["doc", "list"])
            .success()
            .stdout
            .contains("还没补做文字识别")
    );

    // 识别关着：没有要确认的，不写“等你确认”。
    s.run(&["config", "set", "ocr.enabled", "false"]).success();
    let off = s.run(&["pipeline", "status"]).success();
    assert!(
        off.stdout.contains("识别现在关着，打开以后才需要确认"),
        "{}",
        off.stdout
    );
    s.run(&["config", "set", "ocr.enabled", "true"]).success();

    // 光有参数不算看过名单；名单带代号，之后又登记一个，旧代号就不算数。
    let bare = run(
        &s,
        &[
            "parse",
            "run",
            "--ocr-pending",
            "--invalidate-registered",
            "--json",
        ],
    )
    .exits(10)
    .data();
    let models = models().is_some();
    let code = bare["registered_loss"]["held"]["confirmation"]
        .as_str()
        .unwrap_or("0000000000000000")
        .to_owned();
    // 有模型时 b 已经识别过，图里的同名也在清单上：取第一处。
    let listed = s.json_data(&["mention", "list", "--doc", &b, "--entity-type", "person"]);
    let created = s.json_data(&[
        "entity",
        "create",
        listed["items"][0]["id"].as_str().unwrap(),
    ]);
    let two = created["canonical_entity_ids"][0]
        .as_str()
        .unwrap()
        .to_owned();
    let confirm = |code: &str| {
        run(
            &s,
            &[
                "parse",
                "run",
                "--ocr-pending",
                "--invalidate-registered",
                "--registered-confirmation",
                code,
                "--json",
            ],
        )
    };
    if models {
        // b 已经补做过，不在名单里：代号不变，刚登记的不受影响。
        let done = confirm(&code).success().data();
        assert_eq!(done["registered_loss"]["total"], 1, "{done}");
        assert!(retired(&s, &one) && !retired(&s, &two));
        // 真的识别过了：没有还等着补做的。
        let left = s.json_data(&["pipeline", "status"]);
        assert!(
            left["segments"][0]
                .get("waiting")
                .is_none_or(|w| w == &serde_json::json!([])),
            "{left}"
        );
    } else {
        // 没有模型：做了也认不出字，不给代号，确认过也不做，登记一个都不动。
        let changed = confirm(&code).exits(10).data();
        let held = &changed["registered_loss"]["held"];
        assert_eq!(
            (&held["documents"], &held["entities"]),
            (&2.into(), &2.into()),
            "{held}"
        );
        assert_eq!(held["reason"], "ocr_unavailable", "{held}");
        assert!(held.get("confirmation").is_none(), "{held}");
        assert!(held["items"][0].get("confirmation").is_none(), "{held}");
        assert!(!retired(&s, &one) && !retired(&s, &two));
        let text = run(&s, &["parse", "run", "--ocr-pending"]).exits(10);
        assert!(text.stdout.contains("先装好模型"), "{}", text.stdout);
        assert!(!text.stdout.contains("doc reparse"), "{}", text.stdout);
    }
}

/// 回执里照抄的命令，去掉程序名；读法与项目都在里面。
fn arguments(command: &str) -> Vec<&str> {
    command.split_whitespace().skip(1).collect()
}

// REQ: PRS-008, EXT-010, NTE-003
#[test]
fn prs_008_changing_the_reading_keeps_registered_documents_until_confirmed() {
    let Some(s) = sandbox("read-as-registered") else {
        return;
    };
    let body = |who: &str| format!("栏一\t栏二\n【测试样本·虚拟数据】\t{who}\n");
    let doc = import(&s, "甲.txt", body("林知遥").as_bytes());
    let free = import(&s, "乙.txt", body("没有登记过谁").as_bytes());
    let entity = register(&s, &doc);
    let paths = ["甲.txt", "乙.txt"].map(|name| path_arg(&s.src().join(name)));
    let again = |read_as: &str| {
        run(
            &s,
            &[
                "import",
                "--no-ocr",
                &paths[0],
                &paths[1],
                "--read-as",
                read_as,
                "--json",
            ],
        )
    };
    let choice = |doc: &str| s.json_data(&["doc", "show", doc])["read_as"]["choice"].clone();

    // 整批导入：没有登记的照改，有登记的留着，选择也没有记下。
    let batch = again("table").exits(10);
    assert_eq!(batch.error_code(), "PARTIAL");
    let data = batch.data();
    assert_eq!(
        (
            &data["read_as"]["registered"],
            &data["read_as"]["registered_entities"]
        ),
        (&1.into(), &1.into()),
        "{data}"
    );
    let held = &data["registered_loss"]["held"];
    assert_eq!(held["documents"], 1, "{data}");
    assert_eq!(
        (
            &held["items"][0]["document_id"],
            &held["items"][0]["read_as"]
        ),
        (&doc.as_str().into(), &"table".into())
    );
    assert_eq!(
        held["items"][0]["entities"][0]["entity_id"],
        entity.as_str()
    );
    assert_eq!((generation(&s, &doc), generation(&s, &free)), (0, 1));
    assert_eq!((choice(&doc), choice(&free)), (Value::Null, "table".into()));
    assert!(!retired(&s, &entity));

    // 提示说清为什么没改，不说成条目失败。
    let error = batch.envelope()["error"]["message"].to_string();
    assert!(
        error.contains("1 份没改读法，因为上面有 1 个人工处理过的实体"),
        "{error}"
    );
    assert!(!error.contains("失败"), "{error}");
    assert_eq!(data["counts"]["failed"], 0);

    // 原样再导入一次还是留着，不会悄悄改掉。
    let repeated = again("table").exits(10).data();
    assert_eq!(
        (
            &repeated["read_as"]["registered"],
            &repeated["read_as"]["unchanged"],
            &repeated["read_as"]["registered_entities"]
        ),
        (&0.into(), &1.into(), &1.into()),
        "{repeated}"
    );
    assert_eq!(&repeated["registered_loss"]["held"], held);
    assert_eq!((generation(&s, &doc), generation(&s, &free)), (0, 1));
    assert_eq!(choice(&doc), Value::Null);
    assert!(!retired(&s, &entity));

    // 之后在批次里还看得见；给人看的回执列出名字、读法与能照抄的命令。
    let id = data["batch"]["batch_id"].as_str().unwrap();
    let shown = s.run(&["batch", "show", id]).success().stdout;
    let command = format!("clairmap doc reparse {doc} --read-as table --project ");
    assert!(shown.contains(&command), "{shown}");
    let text = run(
        &s,
        &[
            "import",
            "--no-ocr",
            &paths[0],
            &paths[1],
            "--read-as",
            "table",
        ],
    )
    .exits(10);
    for part in [
        "林知遥",
        "有的会自动认回来，有的要重新登记",
        "--read-as table --registered-confirmation ",
        " --project ",
    ] {
        assert!(text.stdout.contains(part), "{part}\n{}", text.stdout);
    }
    assert!(!text.stderr.contains("林知遥"), "{}", text.stderr);

    // 照命令改：先列名单，确认才做；改回文本同一条规矩。
    let mut entity = entity;
    for (step, read_as) in ["table", "auto"].into_iter().enumerate() {
        let step = step as u64;
        let before = choice(&doc);
        let refused = run(
            &s,
            &["doc", "reparse", &doc, "--read-as", read_as, "--json"],
        )
        .exits(2)
        .data();
        let held = &refused["registered_loss"]["held"];
        assert_eq!(held["items"][0]["read_as"], read_as, "{refused}");
        assert_eq!(refused["read_as"]["registered"], false, "{refused}");
        assert_eq!((choice(&doc), generation(&s, &doc)), (before, step));
        let code = held["confirmation"].as_str().unwrap();
        let done = run(
            &s,
            &[
                "doc",
                "reparse",
                &doc,
                "--read-as",
                read_as,
                "--registered-confirmation",
                code,
                "--json",
            ],
        )
        .success()
        .data();
        assert_eq!(done["read_as"]["applied"], true, "{done}");
        assert_eq!(done["registered_loss"]["total"], 1, "{done}");
        assert!(retired(&s, &entity));
        assert_eq!(generation(&s, &doc), step + 1);
        entity = register(&s, &doc);
    }

    // 读法没变的不重新解析，登记也不受影响。
    let same = again("auto").success().data();
    assert!(same.get("registered_loss").is_none(), "{same}");
    assert!(!retired(&s, &entity));
}

/// 两万多格的表，调试构建在忙的机器上要几分钟。
fn slow(sandbox: &Sandbox, args: &[&str]) -> Run {
    sandbox.run_within(args, Duration::from_secs(600))
}

// REQ: PRS-008, ING-001, EXT-010
#[test]
fn ing_001_too_large_and_registered_are_told_side_by_side() {
    let Some(s) = sandbox("read-as-both") else {
        return;
    };
    let mut table = "【测试样本·虚拟数据】值班人\t林知遥\n".to_string();
    for row in 0..2_100 {
        table.push_str(&format!(
            "{row}\t100\t200\t300\t400\t500\t600\t700\t800\t900\n"
        ));
    }
    let doc = import(&s, "大表.txt", table.as_bytes());
    let entity = register(&s, &doc);
    let path = path_arg(&s.src().join("大表.txt"));

    // 确认之前：会失效的人和放不下都写明，读法没有改。
    let held = slow(&s, &["import", "--no-ocr", &path, "--read-as", "table"]).exits(10);
    for part in [
        "读法没有改",
        "图谱可能放不下",
        "林知遥",
        "有的会自动认回来，有的要重新登记",
    ] {
        assert!(held.stdout.contains(part), "{part}\n{}", held.stdout);
    }
    assert!(!retired(&s, &entity));

    // 确认之后：这份的图谱没有更新，登记还停在旧的一代上，只写放不下和怎么改回。
    let done = slow(
        &s,
        &[
            "doc",
            "reparse",
            &doc,
            "--read-as",
            "table",
            "--invalidate-registered",
        ],
    )
    .success();
    for part in ["图谱放不下", "--read-as auto"] {
        assert!(done.stdout.contains(part), "{part}\n{}", done.stdout);
    }
    // 图谱停在旧的一代，推进流水线也没用：这时登记不成，要给有用的下一步。
    let blocked = s.run(&["entity", "create", &mention(&s, &doc)]).exits(4);
    let hint = format!("clairmap doc show {doc}");
    assert!(blocked.stderr.contains(&hint), "{}", blocked.stderr);
    assert!(
        !blocked.stderr.contains("pipeline run"),
        "{}",
        blocked.stderr
    );
    let command = format!("doc reparse {doc} --read-as auto --invalidate-registered --json");
    let back = slow(&s, &arguments(&format!("clairmap {command}"))).success();
    let back = back.data();
    assert_eq!(back["read_as"]["applied"], true, "{back}");
    assert_eq!(back["registered_loss"]["total"], 1, "{back}");
}

/// 同一个人在两份资料上各登记一次，合并成一个；两份都等着补做文字识别。
fn one_person_on_two_documents(s: &Sandbox) -> (String, String, String) {
    let a = import(s, "a.pdf", &mixed_pdf("TEST SAMPLE alpha FICTIONAL"));
    let b = import(s, "b.pdf", &mixed_pdf("TEST SAMPLE beta FICTIONAL"));
    let (one, two) = (register(s, &a), register(s, &b));
    let merged = s.json_data(&["entity", "merge", &one, &two]);
    let person = merged["canonical_entity_ids"][0].as_str().unwrap().into();
    (a, b, person)
}

// REQ: EXT-010, NTE-003, PRS-009
#[test]
fn ext_010_done_together_the_person_on_both_documents_is_listed_as_lost() {
    let Some(s) = sandbox("both-together") else {
        return;
    };
    let (_, _, person) = one_person_on_two_documents(&s);
    let held = run(&s, &["parse", "run", "--ocr-pending", "--json"])
        .exits(10)
        .data()["registered_loss"]["held"]
        .clone();
    // 只做一份还在；两份一起做就整个失效。名单不分，都写可能。
    assert_eq!(
        (&held["documents"], &held["entities"], &held["possible"]),
        (&2.into(), &1.into(), &1.into()),
        "{held}"
    );
    for item in held["items"].as_array().unwrap() {
        let row = &item["entities"][0];
        assert_eq!(
            (&row["entity_id"], &row["impact"], &row["together"]),
            (&person.as_str().into(), &"possible".into(), &Value::Null),
            "{held}"
        );
    }
    let text = run(&s, &["parse", "run", "--ocr-pending"]).exits(10).stdout;
    assert!(text.contains("有的会自动认回来，有的要重新登记"), "{text}");
    // 整批照做的结果和名单说的一样。
    if models().is_some() {
        let code = held["confirmation"].as_str().unwrap();
        assert!(text.contains(code), "{text}");
        let args = [
            "parse",
            "run",
            "--ocr-pending",
            "--invalidate-registered",
            "--registered-confirmation",
            code,
            "--json",
        ];
        let done = run(&s, &args).success().data();
        assert_eq!(
            done["registered_loss"]["entities"][0]["impact"], "retired",
            "{done}"
        );
        assert!(retired(&s, &person));
    }
}

// REQ: EXT-010, NTE-003
#[test]
fn ext_010_done_one_by_one_whoever_is_lost_was_on_both_lists() {
    let Some(s) = sandbox("one-by-one") else {
        return;
    };
    let (a, b, person) = one_person_on_two_documents(&s);
    let list = |doc: &str| {
        run(&s, &["doc", "reparse", doc, "--json"]).exits(2).data()["registered_loss"]["held"]
            .clone()
    };
    let with = |doc: &str, code: &Value, until: &str| {
        run(
            &s,
            &[
                "doc",
                "reparse",
                doc,
                "--registered-confirmation",
                code.as_str().unwrap(),
                "--until",
                until,
                "--json",
            ],
        )
    };
    let (first, second) = (list(&a), list(&b));
    assert_eq!(second["items"][0]["entities"][0]["impact"], "possible");
    // 甲先做，乙的名单早写过他可能失效，说法没变，代号照样算数。
    with(&a, &first["confirmation"], "none").success();
    run(&s, &["parse", "run", "--json"]).success();
    assert!(!retired(&s, &person));
    let done = with(&b, &second["confirmation"], "all").success().data();
    assert_eq!(done["registered_loss"]["entities"][0]["impact"], "retired");
    assert!(retired(&s, &person));
}

// REQ: EXT-010, NTE-003
#[test]
fn ext_010_more_than_fifty_lost_still_tell_how_to_register_the_listed_ones() {
    const PEOPLE_COUNT: usize = 52;
    const LISTED: usize = 50;
    let Some(s) = sandbox("reparse-many") else {
        return;
    };
    let names: Vec<_> = "甲乙丙丁戊己庚"
        .chars()
        .flat_map(|a| "春夏秋冬晨昏昼夜".chars().map(move |b| format!("虚{a}{b}")))
        .take(PEOPLE_COUNT)
        .collect();
    let mut dict = PEOPLE.replace("example.reparse-people", "example.reparse-many");
    let mut body = String::from("【测试样本·虚拟数据】\n");
    for name in &names {
        dict.push_str(&format!("\n[[entries]]\nkey = \"{name}\"\n"));
        body.push_str(&format!("值班人：{name}\n\n"));
    }
    let dict = write_file(&s.src(), "many.dict.toml", dict.as_bytes());
    s.run(&["dict", "import", &path_arg(&dict), "--json"])
        .success();
    let doc = import(&s, "名册.txt", body.as_bytes());
    let mentions = s.json_data(&[
        "mention",
        "list",
        "--doc",
        &doc,
        "--entity-type",
        "person",
        "--limit",
        "100",
    ]);
    let mentions = mentions["items"].as_array().unwrap();
    assert_eq!(mentions.len(), PEOPLE_COUNT, "{mentions:?}");
    let people: std::collections::BTreeSet<_> = mentions
        .iter()
        .map(|item| {
            let made = s.json_data(&["entity", "create", item["id"].as_str().unwrap()]);
            made["canonical_entity_ids"][0].as_str().unwrap().to_owned()
        })
        .collect();
    assert_eq!(people.len(), PEOPLE_COUNT);

    let args = ["doc", "reparse", &doc, "--invalidate-registered"];
    let text = run(&s, &args).success().stdout;
    let shown = text.matches("重新登记：clairmap entity create ").count();
    assert_eq!(shown, LISTED, "{text}");
    assert!(
        text.contains(
            "一共 52 个，上面列了 50 个，另有 2 个没有列出：clairmap entity list --include-retired --project "
        ),
        "{text}"
    );

    // 照“没列的怎么看”去看：52 个都在，每个都说得出怎么登记回来。
    let all = s.json_data(&["entity", "list", "--include-retired", "--limit", "1000"]);
    let gone: std::collections::BTreeSet<_> = all["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["retired"] == true)
        .map(|item| item["id"].as_str().unwrap().to_owned())
        .collect();
    assert!(people.is_subset(&gone), "{all}");
    let unlisted: Vec<_> = people.iter().filter(|id| !text.contains(*id)).collect();
    assert_eq!(unlisted.len(), PEOPLE_COUNT - LISTED);
    for id in unlisted {
        let shown = s.run(&["entity", "show", id]).success().stdout;
        assert!(shown.contains("clairmap entity create men_"), "{shown}");
    }
}

// REQ: NTE-003, EXT-010
#[test]
fn nte_003_editing_a_note_is_not_held_and_the_new_version_can_be_registered() {
    let Some(s) = sandbox("note-edit") else {
        return;
    };
    let stdin = |args: &[&str], text: &str| s.run_stdin(args, text.as_bytes()).success().data();
    let note = stdin(
        &["note", "add", "--text", "-", "--json"],
        "【测试样本·虚拟数据】值班人：林知遥\n",
    );
    // 记笔记只顺带推进很短一段时间，忙的机器上抽取还没做。
    let catch_up = || run(&s, &["pipeline", "run"]).success();
    catch_up();
    let id = note["note_id"].as_str().unwrap();
    let person = register(&s, note["document_id"].as_str().unwrap());
    let history = s.json_data(&["note", "history", id]);
    let base = history["versions"][0]["version_id"].as_str().unwrap();
    let edit = [
        "note",
        "edit",
        id,
        "--base-version",
        base,
        "--text",
        "-",
        "--json",
    ];
    // 规范写明的例外：不留下来问，也不写进 `registered_loss`。
    let same = stdin(&edit, "【测试样本·虚拟数据】值班人：林知遥\n");
    assert_eq!(same["unchanged"], true, "{same}");
    assert!(!retired(&s, &person));
    let edited = stdin(&edit, "【测试样本·虚拟数据】改过，值班人：林知遥\n");
    assert!(!edited.to_string().contains("registered_loss"), "{edited}");
    catch_up();
    assert!(retired(&s, &person));
    // 要保留的，在新版本上重新登记。
    let again = register(&s, edited["document_id"].as_str().unwrap());
    assert_ne!(again, person);
    assert!(!retired(&s, &again));
}

// REQ: EXT-010, PRS-008
#[test]
fn prs_008_reading_change_lists_a_person_kept_only_by_recognized_evidence() {
    let Some(s) = sandbox("read-as-merged") else {
        return;
    };
    let path = write_file(
        &s.src(),
        "名册.txt",
        "姓名\t手机号\n林知遥\t13800138001\n沈雨浦\t13800138002\n林知遥\t\n".as_bytes(),
    );
    let made = run(
        &s,
        &[
            "import",
            "--no-ocr",
            &path_arg(&path),
            "--read-as",
            "table",
            "--json",
        ],
    )
    .success()
    .data();
    let doc = made["items"][0]["document_id"].as_str().unwrap();
    let id = |value: &Value| value.as_str().unwrap().to_owned();
    // 有手机号的那行自动建了人；另一行只有名字，人工登记，再合并。
    let auto = s.json_data(&["entity", "list", "--type", "person"]);
    let auto = auto["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["label"] == "林知遥")
        .map(|item| id(&item["id"]))
        .expect("有手机号的那行自动建了人");
    // 登记自动认出的那一处会把证据接过来，自动建的人就没了：要避开它。
    let own = s.json_data(&["entity", "show", &auto])["evidence"].to_string();
    let listed = s.json_data(&["mention", "list", "--doc", doc, "--entity-type", "person"]);
    let created = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["raw"] == "林知遥" && !own.contains(item["id"].as_str().unwrap()))
        .map(|item| s.run(&["entity", "create", &id(&item["id"]), "--json"]))
        .find(|run| run.code == 0)
        .expect("只有名字的那行可以登记")
        .data();
    let created = id(&created["canonical_entity_ids"][0]);
    let whole = s.json_data(&["entity", "merge", &created, &auto]);
    let whole = id(&whole["canonical_entity_ids"][0]);

    let same = run(&s, &["doc", "reparse", doc]).exits(2).stdout;
    assert!(same.contains("有的会自动认回来，有的要重新登记"), "{same}");
    let args = ["doc", "reparse", doc, "--read-as", "auto", "--json"];
    let held = run(&s, &args).exits(2).data()["registered_loss"]["held"].clone();
    assert_eq!(
        held["items"][0]["entities"][0]["impact"], "possible",
        "{held}"
    );
    let code = id(&held["confirmation"]);
    let mut args = args.to_vec();
    args.extend(["--registered-confirmation", &code]);
    let done = run(&s, &args).success().data();
    assert_eq!(
        done["registered_loss"]["entities"][0]["impact"], "retired",
        "{done}"
    );
    assert!(retired(&s, &whole));
}

// REQ: EXT-010, PRS-006
#[test]
fn ext_010_an_encrypted_document_waiting_again_says_to_give_the_password_first() {
    let Some(s) = sandbox("password-again") else {
        return;
    };
    let corpus = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/corpus/securities/应急演练")
        .join("2026年交易系统同城灾备切换应急演练报告（加密）.docx");
    let path = write_file(
        &s.src(),
        "演练报告（加密）.docx",
        &std::fs::read(corpus).unwrap(),
    );
    let add = || {
        s.run_stdin(&["password", "add", "--stdin", "--json"], b"Yjyl#0613dr\n")
            .success();
        run(&s, &["pipeline", "run"]).success();
    };
    let made = run(&s, &["import", "--no-ocr", &path_arg(&path), "--json"])
        .success()
        .data();
    let doc = made["items"][0]["document_id"].as_str().unwrap().to_owned();
    add();
    // 正文里能登记的取前两处。
    let list = s.json_data(&["mention", "list", "--doc", &doc, "--limit", "500"]);
    let mut places = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap());
    let mut register = || {
        places.find_map(|id| {
            let made = s.run(&["entity", "create", id, "--json"]);
            (made.code == 0).then(|| {
                made.data()["canonical_entity_ids"][0]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
        })
    };
    let person = register().expect("有能登记的提及");
    // 口令删掉以后重新解析，又等口令：旧的一代照常可用，登记还在。
    s.run(&["password", "remove", "--all", "--json"]).success();
    let again = ["doc", "reparse", &doc, "--invalidate-registered", "--json"];
    run(&s, &again);
    run(&s, &["pipeline", "run"]);
    assert!(!retired(&s, &person));
    // 不能登记的提及（退出码 2）跳过，取头一处能登记的。
    let refused = places
        .map(|id| s.run(&["entity", "create", id, "--json"]))
        .find(|refused| refused.code != 2)
        .expect("还有能登记的提及");
    assert_eq!(refused.code, 4, "{}", refused.stdout);
    let refused: Value = serde_json::from_str(&refused.stdout).unwrap();
    assert_eq!(
        refused["error"]["advice"]["params"]["needs"], "password",
        "{refused}"
    );
    // 填上口令，新的一代做完，回执点名。
    let done = s
        .run_stdin(&["password", "add", "--stdin", "--json"], b"Yjyl#0613dr\n")
        .success()
        .data();
    run(&s, &["pipeline", "run"]);
    assert!(retired(&s, &person), "{done}");
}
