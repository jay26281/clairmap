//! 改读法会让人工登记的实体失效时，MCP 只留下资料、给编号与个数，名字、文件名与名单代号都不给。

use std::path::PathBuf;

use super::{Client, PROFILE, Sandbox, enable, json, setup, wait_for, write_file};

/// 与下面 `body` 同样的字节。
const BODY: &str = "5qCP5LiACeagj+S6jArjgJDmtYvor5XmoLfmnKzCt+iZmuaLn+aVsOaNruOAkQnmnpfnn6XpgaUK";
const PEOPLE: &str = r#"
format_version = 1
id = "example.mcp-people"
name = "虚构人名"
version = "1.0.0"
kind = "keywords"
produces = "person"

[[entries]]
key = "林知遥"
"#;

// REQ: MCP-005, PRS-008, EXT-010, NTE-003
#[test]
fn mcp_005_held_reading_changes_give_ids_and_counts_but_no_names() {
    let Some(worker) = std::env::var_os("CLAIRMAP_TEST_PROD_WORKER_EXE").map(PathBuf::from) else {
        eprintln!("跳过：没有设置 CLAIRMAP_TEST_PROD_WORKER_EXE");
        return;
    };
    let sandbox = Sandbox::with_worker("mcp-registered", &worker);
    let (project, _) = setup(&sandbox);
    enable(&sandbox);
    let dictionary = write_file(&sandbox.src(), "people.dict.toml", PEOPLE.as_bytes());
    let dictionary = dictionary.to_str().unwrap();
    sandbox
        .run(&["dict", "import", dictionary, "--json"])
        .success();
    let body = "栏一\t栏二\n【测试样本·虚拟数据】\t林知遥\n";
    let path = write_file(&sandbox.src(), "独家文件名.txt", body.as_bytes());
    let imported = sandbox.json_data(&["import", "--no-ocr", path.to_str().unwrap()]);
    let document = imported["items"][0]["document_id"].as_str().unwrap();
    // 忙的机器上导入接着处理的那一段可能没做完。
    sandbox.run(&["pipeline", "run", "--json"]).success();
    let mentions = sandbox.json_data(&["mention", "list", "--doc", document]);
    let mention = mentions["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["entity_type"] == "person")
        .unwrap()["id"]
        .as_str()
        .unwrap();
    let created = sandbox.json_data(&["entity", "create", mention]);
    let entity = created["canonical_entity_ids"][0].as_str().unwrap();

    let mut client = Client::start(&sandbox, PROFILE, true);
    client.handshake();
    // 上传写别的文件名：回执里出现原来的名字，就是从名单漏出来的。
    let upload = json!({
        "project":project,"file_name":"上传.txt","content_base64":BODY,"until":"none","read_as":"table"
    });
    let by_path = json!({"project":project,"paths":[path],"until":"none","read_as":"table"});
    for (arguments, own_name) in [(upload, false), (by_path, true)] {
        let submitted = client.data("ingest_path", arguments);
        let job = submitted["job_id"].as_str().unwrap();
        let done = wait_for(&mut client, &project, job, "partial");
        let report = &done["report"];
        assert_eq!(report["read_as"]["registered_entities"], 1, "{done}");
        let held = &report["registered_loss"]["held"];
        assert_eq!(
            (&held["documents"], &held["entities"]),
            (&json!(1), &json!(1))
        );
        assert!(held.get("confirmation").is_none(), "{held}");
        let item = &held["items"][0];
        assert_eq!(item["document_id"], document);
        assert_eq!(item["entities"][0]["entity_id"], entity);
        assert!(item.get("name").is_none(), "{held}");
        assert!(item["entities"][0].get("name").is_none(), "{held}");
        // 整份任务状态里都没有人名；路径导入的条目照旧写自己的路径。
        let whole = done.to_string();
        assert!(!whole.contains("林知遥"), "{whole}");
        assert_eq!(whole.contains("独家文件名"), own_name, "{whole}");
    }
    client.finish();
    let shown = sandbox.json_data(&["doc", "show", document]);
    assert_eq!(shown["parse"]["generation"], 0);
    assert!(shown["read_as"].get("choice").is_none(), "{shown}");
}
