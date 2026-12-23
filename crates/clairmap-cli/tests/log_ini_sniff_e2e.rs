//! 用生产 worker 导入 #312 的原始 BZ2，核对唯一子件的正文、检索和提及。

mod common;

use std::{
    fs,
    path::{Path, PathBuf},
};

use common::{Sandbox, sha256_hex, write_file};
use serde_json::{Value, json};

fn sandbox_with_prod_worker(tag: &str) -> Option<Sandbox> {
    let Some(worker) = std::env::var_os("CLAIRMAP_TEST_PROD_WORKER_EXE") else {
        eprintln!("跳过：没有设置 CLAIRMAP_TEST_PROD_WORKER_EXE（生产构建的 worker）");
        return None;
    };
    let sandbox = Sandbox::with_worker(tag, &PathBuf::from(worker));
    sandbox.init();
    Some(sandbox)
}

#[test]
fn prs_007_eq_assignments_keep_review_configs_structured() {
    let Some(sandbox) = sandbox_with_prod_worker("config-ratio-bands") else {
        return;
    };
    // 第五遍初验的 20 份配置。口令用合成值替换。
    let cases = [
        (
            "profile.ini",
            "[profile team/dev]\nregion=west\nclient_secret=VALUE\noutput=json",
            3,
        ),
        (
            "service.ini",
            "[service@blue]\nport=8450\nsecret=VALUE\nuser=ops\ntls=on",
            4,
        ),
        (
            "tenant.ini",
            "[tenant]\nserver=app.invalid\npassword=VALUE\noptions[]=keepalive\ntimeout=30",
            4,
        ),
        (
            "mirror.ini",
            "[mirror]\nbaseurl=local\nmirror[0]=node\nsecret=VALUE\nverify=true\npriority=2",
            5,
        ),
        (
            "datasource.ini",
            "[datasource]\nusername=ops\npassword=VALUE\n[optional]",
            2,
        ),
        (
            "paths.ini",
            "[storage]\nname=cache\nsecret=VALUE\npath=/srv/cache\npermissions=private\n[aliases]",
            4,
        ),
        (
            "php.ini",
            "[client]\nusername=ops\npassword=VALUE\nhost=local\nflags[]=compact\nflags[]=tls\nport=9000",
            6,
        ),
        (
            "standard.ini",
            "[app]\n\n; Maintenance note: x=y\n# active profile\npassword=VALUE\nmode=stable",
            2,
        ),
        (
            "winscp.ini",
            "[Sessions\\ops%20qa]\nHostName=test.invalid\nUserName=viewer\nPassword=VALUE\nPortNumber=2222",
            4,
        ),
        (
            "winscp-long.ini",
            "[Sessions\\ops%20qa]\nHostName=lab.invalid\nUserName=viewer\nPassword=VALUE\nPortNumber=2222\nFSProtocol=2\nPingInterval=60",
            6,
        ),
        (
            "session.xsh",
            "[CONNECTION:AUTHENTICATION]\nUserName=viewer\nPassword=VALUE\nMethod=PASSWORD\n[CONNECTION:PROXY]",
            3,
        ),
        (
            "session-long.xsh",
            "[CONNECTION]\nHost=dev.invalid\nPort=2222\n[CONNECTION:AUTHENTICATION]\nUserName=viewer\nPassword=VALUE\n[CONNECTION:PROXY]",
            4,
        ),
        (
            "bookmarks.mxtsessions",
            "[Bookmarks]\nSubRep=Team\nImgNum=42\nqa@node=ssh\n[Credentials]\nPassword=VALUE",
            4,
        ),
        (
            "backup.mxtsessions",
            "[Bookmarks]\nSubRep=Lab\nqa@node=ssh\n[Credentials]\nPassword=VALUE",
            3,
        ),
        (
            "proxy.conf",
            "[proxy]\nserver=qa.invalid\nshared_secret=VALUE\n[failover]",
            2,
        ),
        (
            "radius.conf",
            "[client:lab]\nsecret=VALUE\nport=1812\nmode=safe\n[backup]",
            3,
        ),
        (
            "client.conf",
            "[client]\nsecret=VALUE\nport=4422\nmode=dev\naddress[0]=localhost\nsecure=yes",
            5,
        ),
        (
            "pool.conf",
            "[pool]\nuser=ops\npassword=VALUE\nserver=qa.invalid\n[pool@standby]\nserver=reserve.invalid\nmode=cold",
            5,
        ),
        (
            "cluster.conf",
            "[cluster]\nclient_secret=VALUE\npeer[0]=test.invalid\npeer[1]=test2.invalid\nretry=2\nmode=manual\nport=8989\nkeepalive=1",
            7,
        ),
        (
            "plain.conf",
            "[backup]\nuser=viewer\npassword=VALUE\nretry=3",
            3,
        ),
    ];
    let mut paths = Vec::new();
    use std::fmt::Write as _;
    for (index, (name, text, _)) in cases.iter().enumerate() {
        let mut input = String::new();
        if name.ends_with(".conf") {
            for line in 0..44 {
                let comment = if line % 2 == 0 { '#' } else { ';' };
                writeln!(
                    input,
                    "{comment} archived profile {line:02} {}",
                    "note = optional; ".repeat(10)
                )
                .unwrap();
            }
        }
        let fake = if name.ends_with(".xsh") {
            format!("xAuazQlp2m64Demo20{index:02}==")
        } else {
            format!("ExampleQap{index:02}Z489")
        };
        writeln!(input, "{}", text.replace("VALUE", &fake)).unwrap();
        paths.push(write_file(&sandbox.src(), name, input.as_bytes()));
    }
    let imported = sandbox.import_ok(&paths.iter().map(PathBuf::as_path).collect::<Vec<_>>(), &[]);
    let mut failures = Vec::new();
    for (name, _, keys) in cases {
        let doc = imported_document(&imported, name);
        let detail = sandbox.json_data(&["doc", "show", doc, "--content"]);
        let blocks = detail["content"]["blocks"].as_array().expect("正文块");
        let actual = blocks
            .iter()
            .filter(|b| b["kind"]["type"] == "key_value")
            .count();
        let credentials = mentions_of(&sandbox, doc, "credential");
        if actual != keys || credentials != 1 {
            failures.push((name, actual, keys, credentials));
        }
    }
    assert!(
        failures.is_empty(),
        "配置、实际键、预期键、凭据：{failures:?}"
    );
}

#[test]
fn prs_007_log_labels_dont_supply_ini_keys() {
    let Some(sandbox) = sandbox_with_prod_worker("ini-log-labels") else {
        return;
    };
    let cases = [
        (
            "warn.conf",
            "[WARN];retry\nid=23\nstate=ready\njob=9\nrc=22\n[db]\n",
            "WARN.",
        ),
        (
            "omitted.conf",
            "[WARN];retry\nid=23\nstate=ready\nDISCONNECT\nRESTART\n[db]\n",
            "WARN.",
        ),
        (
            "clock.ini",
            "[03]\nid=23\nstate=ready\njob=9\nrc=22\nnext=yes\ntask=1\nlast=8\n",
            "03.",
        ),
        (
            "short-clock.ini",
            "[3:15];retry\nid=23\nstate=ready\njob=9\nrc=22\nnext=yes\ntask=1\nlast=8\n",
            "3:15.",
        ),
        (
            "critical.ini",
            "[CRITICAL]\nid=23\nstate=ready\njob=9\nrc=22\nnext=yes\ntask=1\nlast=8\n",
            "CRITICAL.",
        ),
    ];
    for (name, input, prefix) in cases {
        let path = write_file(&sandbox.src(), name, input.as_bytes());
        let imported = sandbox.import_ok(&[&path], &[]);
        let doc = imported_document(&imported, name);
        let detail = sandbox.json_data(&["doc", "show", doc, "--content"]);
        let blocks = detail["content"]["blocks"].as_array().expect("正文块");
        assert!(
            !blocks.iter().any(|b| b["kind"]["key"]
                .as_str()
                .is_some_and(|k| k.starts_with(prefix))),
            "{name} 从伪节派生了键"
        );
    }
}

#[test]
fn ext_006_named_empty_config_collections_do_not_create_credentials() {
    let Some(sandbox) = sandbox_with_prod_worker("empty-config-collections") else {
        return;
    };
    let cases = [
        (
            "empty.json",
            "{\"password\": [], \"secret\": {}, \"nested\": {\"password\": [[], {}]}}",
        ),
        (
            "empty.yaml",
            "password: []\nsecret: {}\nnested:\n  password: [[], {}]\n",
        ),
        (
            "commented.yaml",
            "password: [ # 192.0.2.89\n  ]\nsecret: {}\n",
        ),
    ];
    let paths: Vec<_> = cases
        .iter()
        .map(|(name, text)| write_file(&sandbox.src(), name, text.as_bytes()))
        .collect();
    let imported = sandbox.import_ok(&paths.iter().map(PathBuf::as_path).collect::<Vec<_>>(), &[]);
    let mut failures = Vec::new();
    for (name, _) in cases {
        let doc = imported_document(&imported, name);
        let detail = sandbox.json_data(&["doc", "show", doc, "--content"]);
        let blocks = detail["content"]["blocks"].as_array().expect("正文块");
        let keys = blocks
            .iter()
            .filter(|b| b["kind"]["type"] == "key_value" && b["text"] == "")
            .count();
        let credentials = mentions_of(&sandbox, doc, "credential");
        let ips = mentions_of(&sandbox, doc, "ip");
        let comments = blocks
            .iter()
            .filter(|b| {
                b["kind"]["type"] == "paragraph"
                    && b["text"]
                        .as_str()
                        .is_some_and(|text| text.contains("192.0.2.89"))
            })
            .count();
        let expected = if name == "commented.yaml" {
            (2, 0, 1, 1)
        } else {
            (3, 0, 0, 0)
        };
        if (keys, credentials, ips, comments) != expected {
            failures.push((name, keys, credentials, ips, comments));
        }
    }
    assert!(
        failures.is_empty(),
        "文件、空值键、凭据、IP、IP 注释：{failures:?}"
    );
}

#[test]
fn prs_005_xml_coverage_fallback_keeps_external_ref_warning() {
    let Some(sandbox) = sandbox_with_prod_worker("xml-fallback-ref") else {
        return;
    };
    let input = "<?xml-stylesheet href=\"https://assets.example.invalid/one.xsl\"?>\n<?xml-model href=\"MarkModel.rng\"?>\n<root>ok</root>\n";
    let path = write_file(&sandbox.src(), "style.xml", input.as_bytes());
    let imported = sandbox.import_ok(&[&path], &[]);
    let doc = imported_document(&imported, "style.xml");
    let detail = sandbox.json_data(&["doc", "show", doc, "--content"]);
    let blocks = detail["content"]["blocks"].as_array().expect("正文块");
    assert!(blocks.iter().any(|b| {
        b["kind"]["name"] == "config.line_coverage"
            && b["text"]
                .as_str()
                .is_some_and(|s| s.contains("按纯文本处理"))
    }));
    assert_eq!(
        imported["parse"]["warnings"]["external_refs"], 1,
        "导入告警应保留样式表引用"
    );
}

#[test]
fn prs_007_xml_and_dotenv_coverage_keeps_actual_source_content() {
    let Some(sandbox) = sandbox_with_prod_worker("config-coverage-markers") else {
        return;
    };
    let cases = [
        (
            "pi.xml",
            "<root>start\n<?processing MarkIgnored?>\nend</root>\n",
            "MarkIgnored",
        ),
        (
            "close.xml",
            "<root>\n<MarkEmpty></MarkEmpty>\n<other>ok</other>\n</root>\n",
            "MarkEmpty",
        ),
        (
            "quote.env",
            "APP=\"hello\" # MarkComment\nNEXT=ok\n",
            "MarkComment",
        ),
    ];
    let paths: Vec<_> = cases
        .iter()
        .map(|(name, text, _)| write_file(&sandbox.src(), name, text.as_bytes()))
        .collect();
    let imported = sandbox.import_ok(&paths.iter().map(PathBuf::as_path).collect::<Vec<_>>(), &[]);
    let mut failures = Vec::new();
    for (name, _, marker) in cases {
        let doc = imported_document(&imported, name);
        let found = sandbox.json_data(&["search", "text", marker, "--doc", doc]);
        if found["hits"].as_array().expect("检索结果").is_empty() {
            failures.push(name);
        }
    }
    assert!(failures.is_empty(), "源文标记查不到：{failures:?}");
}

fn imported_document<'a>(imported: &'a Value, name: &str) -> &'a str {
    imported["items"]
        .as_array()
        .expect("导入项")
        .iter()
        .find_map(|item| {
            let path = item["path"].as_str()?;
            if Path::new(path).file_name()?.to_str()? == name {
                item["document_id"].as_str()
            } else {
                None
            }
        })
        .expect("文档 ID")
}

fn mentions_of(sandbox: &Sandbox, doc: &str, kind: &str) -> usize {
    let mentions = sandbox.json_data(&["mention", "list", "--doc", doc, "--limit", "1000"]);
    mentions["items"]
        .as_array()
        .expect("提及列表")
        .iter()
        .filter(|item| item["type"] == kind)
        .count()
}

#[test]
fn ext_006_securecrt_description_keeps_the_session_credential_searchable() {
    // REQ: PRS-007
    let Some(sandbox) = sandbox_with_prod_worker("securecrt-description") else {
        return;
    };
    // 模拟会话里的不透明字段，只造符合提取规则形状的测试值。
    let stored = format!("02:{}", "37b6e9a1".repeat(4));
    let host = format!("10.{}.{}.{}", 242, 17, 8);
    let description = " 【巡检台测试】 兼容性核对\r\n 交接记录：周三确认\r\n 机房编号=试验三号";
    let input = format!(
        "\u{feff}S:\"Username\"=test-operator\r\n\
         S:\"Password V2\"={stored}\r\n\
         D:\"Session Password Saved\"=00000001\r\n\
         S:\"Hostname\"={host}\r\n\
         Z:\"Description\"=00000003\r\n{description}\r\n\
         D:\"Is Session\"=00000001\r\n"
    );
    let path = write_file(&sandbox.src(), "synthetic-securecrt.ini", input.as_bytes());
    let imported = sandbox.import_ok(&[&path], &[]);
    let doc = imported["items"][0]["document_id"]
        .as_str()
        .expect("文档 ID");
    let mentions = sandbox.json_data(&["mention", "list", "--doc", doc, "--limit", "1000"]);
    let items = mentions["items"].as_array().expect("提及列表");
    for (kind, value) in [("credential", stored.as_str()), ("ip", host.as_str())] {
        assert_eq!(
            items
                .iter()
                .filter(|item| item["type"] == kind && item["raw"] == value)
                .count(),
            1,
            "SecureCRT 应保留一项 {kind} 标注命中"
        );
    }

    let detail = sandbox.json_data(&["doc", "show", doc, "--content"]);
    assert_eq!(detail["parse"]["detected"], "ini");
    let quality = &detail["parse"]["quality"];
    assert!(quality.is_null() || quality == &json!([]));
    assert_eq!(detail["parse"]["omitted_blocks"], 0);
    assert_eq!(detail["parse"]["omitted_bytes"], 0);
    let blocks = detail["content"]["blocks"].as_array().expect("正文块列表");
    assert!(
        blocks.iter().any(|block| {
            block["kind"]["key"] == "Z"
                && block["text"] == format!("\"Description\"=00000003\r\n{description}")
                && block["locator"]["line_start"] == 5
                && block["locator"]["line_end"] == 8
        }),
        "描述头和三行续文应在同一键值块中"
    );
    assert!(
        blocks.iter().any(|block| {
            block["kind"]["key"] == "D" && block["text"] == "\"Is Session\"=00000001"
        }),
        "描述之后的设置仍应独立出块"
    );
    for line in description.lines() {
        let found = sandbox
            .run_stdin(
                &["search", "text", "--stdin", "--doc", doc, "--json"],
                line.trim().as_bytes(),
            )
            .success()
            .data();
        assert_eq!(found["hits"].as_array().expect("检索结果").len(), 1);
    }
}

#[test]
fn prs_007_unowned_ini_sections_fall_back_with_a_line_count_and_searchable_body() {
    let Some(sandbox) = sandbox_with_prod_worker("ini-coverage") else {
        return;
    };
    let cases = [
        (
            "empty-sections.ini",
            "[head]\n[db]\nport=5432\nUNASSIGNED\n[last]\n",
            1,
            2,
        ),
        ("clock-short", "[WARN];retry\n\n[16:52]\nid=53", 1, 2),
        ("empty-last.cnf", "[TRACE]; closed\nid: 98\n[db]\n", 1, 2),
        ("clock-inline.conf", "[DEBUG];done\n[06:41]\nstep: 63", 1, 2),
    ];
    for (name, input, first, count) in cases {
        let path = write_file(&sandbox.src(), name, input.as_bytes());
        let imported = sandbox.import_ok(&[&path], &[]);
        let doc = imported["items"][0]["document_id"]
            .as_str()
            .expect("文档 ID");
        let detail = sandbox.json_data(&["doc", "show", doc, "--content"]);
        let blocks = detail["content"]["blocks"].as_array().expect("正文块列表");
        let (notes, body): (Vec<_>, Vec<_>) = blocks.iter().partition(|block| {
            block["kind"]["type"] == "metadata" && block["kind"]["name"] == "config.line_coverage"
        });
        assert_eq!(notes.len(), 1, "{name} 应有一条逐行核对提示");
        assert_eq!(
            notes[0]["text"],
            format!(
                "结构化解析没通过逐行核对，按纯文本处理。首个未交代行 {first}，共 {count} 行。"
            )
        );
        assert!(
            body.iter()
                .all(|block| block["kind"]["type"] == "paragraph"),
            "{name} 的正文按普通行组保存"
        );
        let actual: String = body
            .iter()
            .map(|block| block["text"].as_str().unwrap())
            .collect();
        assert!(actual == input, "{name} 的全文应逐字保留");
        assert_eq!(detail["parse"]["omitted_blocks"], 0, "{name}");
        assert_eq!(detail["parse"]["omitted_bytes"], 0, "{name}");
        assert_eq!(
            detail["parse"]["quality"],
            json!(["partial_failure"]),
            "{name}"
        );
        for line in input.lines().filter(|line| !line.is_empty()) {
            let found = sandbox
                .run_stdin(
                    &["search", "text", "--stdin", "--doc", doc, "--json"],
                    line.as_bytes(),
                )
                .success()
                .data();
            assert_eq!(
                found["hits"].as_array().expect("检索结果").len(),
                1,
                "{name}"
            );
        }
    }
}

#[test]
fn prs_007_ini_line_coverage_preserves_keys_up_to_the_ratio_limit() {
    let Some(sandbox) = sandbox_with_prod_worker("ini-coverage-ratio") else {
        return;
    };
    let unknown = [
        "[layout{compatibility}]",
        "[layout{extra}]",
        "[layout{future}]",
        "[layout{preview}]",
    ];
    // 统计非空正文行，独立注释不影响比例。
    let cases = [
        ("below.ini", 2, 10, " ", true),     // 2/13
        ("at.ini", 1, 4, " ", true),         // 1/6
        ("above.ini", 1, 3, " ", false),     // 本应略去的裸行不把 1/5 稀释到 1/6
        ("majority.ini", 3, 1, " ", false),  // 3/5
        ("at-half.ini", 3, 2, "=", true),    // 3/6
        ("over-half.ini", 4, 2, "=", false), // 4/7
    ];
    for (name, missing, keys, separator, supplement) in cases {
        let mut input = String::from("# 兼容性对照\n\n");
        for line in &unknown[..missing] {
            input.push_str(line);
            input.push('\n');
        }
        if name == "above.ini" {
            input.push_str("DISCONNECT\n");
        }
        input.push_str("[db]\n");
        for index in 0..keys {
            input.push_str(&format!("field{index}{separator}value{index}\n"));
        }
        let path = write_file(&sandbox.src(), name, input.as_bytes());
        let imported = sandbox.import_ok(&[&path], &[]);
        let doc = imported["items"][0]["document_id"]
            .as_str()
            .expect("文档 ID");
        let detail = sandbox.json_data(&["doc", "show", doc, "--content"]);
        let blocks = detail["content"]["blocks"].as_array().expect("正文块列表");
        let (notes, body): (Vec<_>, Vec<_>) = blocks.iter().partition(|block| {
            block["kind"]["type"] == "metadata" && block["kind"]["name"] == "config.line_coverage"
        });
        assert_eq!(notes.len(), 1, "{name}");
        let action = if supplement {
            "保留结构化块并补存原文"
        } else {
            "按纯文本处理"
        };
        let text = format!("结构化解析没通过逐行核对，{action}。首个未交代行 3，共 {missing} 行。");
        assert_eq!(notes[0]["text"], text, "{name}");
        assert_eq!(detail["parse"]["omitted_blocks"], 0, "{name}");
        assert_eq!(detail["parse"]["omitted_bytes"], 0, "{name}");
        assert_eq!(
            detail["parse"]["quality"],
            json!(["partial_failure"]),
            "{name}"
        );
        if supplement {
            assert_eq!(body.len(), keys + missing + 1, "{name}");
            for index in 0..keys {
                assert!(
                    body.iter().any(|block| {
                        block["kind"]["key"] == format!("db.field{index}")
                            && block["text"] == format!("value{index}")
                    }),
                    "{name} 缺键路径"
                );
            }
            for (index, line) in unknown[..missing].iter().enumerate() {
                assert_eq!(
                    body.iter()
                        .filter(|block| {
                            block["kind"]["type"] == "paragraph"
                                && block["text"] == *line
                                && block["locator"]["line_start"] == index + 3
                        })
                        .count(),
                    1,
                    "{name} 应逐行补存一次"
                );
            }
        } else {
            assert!(
                body.iter()
                    .all(|block| block["kind"]["type"] == "paragraph"),
                "{name}"
            );
            let actual: String = body
                .iter()
                .map(|block| block["text"].as_str().unwrap())
                .collect();
            assert!(actual == input, "{name} 应保留全文");
        }
        for line in &unknown[..missing] {
            let found = sandbox
                .run_stdin(
                    &["search", "text", "--stdin", "--doc", doc, "--json"],
                    line.as_bytes(),
                )
                .success()
                .data();
            assert_eq!(
                found["hits"].as_array().expect("检索结果").len(),
                1,
                "{name}"
            );
        }
    }
}

#[test]
fn prs_007_ini_coverage_keeps_comments_sections_and_clock_values_structured() {
    let Some(sandbox) = sandbox_with_prod_worker("ini-shift") else {
        return;
    };
    let cases = [
        (
            "shift.conf",
            "[shift] ; UTC\nstart = 09:00:00\nend = 17:00:00",
        ),
        (
            "commented-shift.ini",
            "# 工作时段\n\n[shift] ; UTC\n; 保留说明\n\nstart = 09:00:00\nend = 17:00:00\n",
        ),
    ];
    for (name, input) in cases {
        let path = write_file(&sandbox.src(), name, input.as_bytes());
        let imported = sandbox.import_ok(&[&path], &[]);
        let doc = imported["items"][0]["document_id"]
            .as_str()
            .expect("文档 ID");
        let detail = sandbox.json_data(&["doc", "show", doc, "--content"]);
        assert_eq!(detail["parse"]["detected"], "ini", "{name}");
        let quality = &detail["parse"]["quality"];
        assert!(quality.is_null() || quality == &json!([]), "{name}");
        let blocks = detail["content"]["blocks"].as_array().expect("正文块列表");
        for (key, value) in [("shift.start", "09:00:00"), ("shift.end", "17:00:00")] {
            assert!(
                blocks
                    .iter()
                    .any(|b| b["kind"]["key"] == key && b["text"] == value),
                "{name}"
            );
        }
        assert!(blocks.iter().any(|b| b["text"] == "; UTC"), "{name}");
    }
}

#[test]
fn ext_006_bug_18_freeradius_keeps_config_credentials() {
    let Some(sandbox) = sandbox_with_prod_worker("bug-18-config-credentials") else {
        return;
    };
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/corpus");
    let cases = [
        ("education", "网络中心/freeradius/clients.conf", 1, 3),
        ("telecom", "AAA平台/raddb/clients.conf", 2, 4),
    ];
    for (industry, relative, distinct, total) in cases {
        let root = corpus.join(industry);
        let manifest: Value =
            serde_json::from_slice(&fs::read(root.join("manifest.json")).expect("语料清单"))
                .expect("清单 JSON");
        let entry = manifest["files"]
            .as_array()
            .expect("清单文件")
            .iter()
            .find(|item| item["path"] == relative)
            .expect("BUG-18 样本标注");
        let credentials: Vec<_> = entry["planted"]
            .as_array()
            .expect("埋设标注")
            .iter()
            .filter(|item| item["type"] == "credential")
            .map(|item| item["value"].as_str().expect("标注值"))
            .collect();
        assert_eq!(credentials.len(), distinct, "{industry}");
        let path = root.join(relative);
        let imported = sandbox.import_ok(&[&path], &[]);
        let doc = imported["items"][0]["document_id"]
            .as_str()
            .expect("文档 ID");
        let detail = sandbox.json_data(&["doc", "show", doc, "--content"]);
        assert_eq!(detail["parse"]["detected"], "ini", "{industry}");
        let mentions = sandbox.json_data(&["mention", "list", "--doc", doc, "--limit", "1000"]);
        let items = mentions["items"].as_array().expect("提及列表");
        let mentions: Vec<_> = items
            .iter()
            .filter(|item| item["type"] == "credential")
            .collect();
        assert_eq!(mentions.len(), total, "{industry}");
        assert!(
            credentials
                .iter()
                .all(|value| mentions.iter().any(|m| m["raw"] == *value)),
            "{industry}"
        );
    }
}

#[test]
fn prs_002_finance_bank_bzip2_log_keeps_all_lines_searchable() {
    // REQ: PRS-007
    let Some(sandbox) = sandbox_with_prod_worker("log-ini-sniff") else {
        return;
    };

    // finance-bank.py 生成的原样本，清单下标从零起。只复制压缩件，明文留在内存中。
    let corpus =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/corpus/finance-bank");
    let manifest: Value =
        serde_json::from_slice(&fs::read(corpus.join("manifest.json")).expect("读取清单"))
            .expect("清单是 JSON");
    let entry = &manifest["files"][59];
    let relative = entry["path"].as_str().expect("原样本路径");
    let original = corpus.join(relative);
    let payload = fs::read(&original).expect("读取 BZ2 原件");
    assert_eq!(payload.len(), 1361);
    let source = write_file(&sandbox.src(), relative, &payload);
    let imported = sandbox.import_ok(&[&source], &["--source", "邮件和压缩包核对"]);
    assert_eq!(imported["counts"]["imported"], 1);
    let parent = imported["items"][0]["document_id"]
        .as_str()
        .expect("压缩件 ID");
    sandbox.run(&["pipeline", "run"]).success();
    let children = sandbox.json_data(&["doc", "list", "--parent", parent]);
    let children = children["documents"].as_array().expect("子件列表");
    assert_eq!(children.len(), 1);
    let child = children[0]["document_id"].as_str().expect("子件 ID");

    let shown = sandbox.run(&[
        "doc",
        "show",
        child,
        "--content",
        "--limit",
        "1000",
        "--json",
    ]);
    assert_eq!(shown.code, 0, "应能读取子件正文");
    let shown: Value = serde_json::from_str(&shown.stdout).expect("正文响应是 JSON");
    let detail = &shown["data"];
    let blocks = detail["content"]["blocks"].as_array().expect("正文块列表");
    let located_lines: u64 = blocks
        .iter()
        .map(|block| {
            let locator = &block["locator"];
            let start = locator["line_start"].as_u64().expect("起始行");
            let end = locator["line_end"].as_u64().expect("结束行");
            end + 1 - start
        })
        .sum();
    let body: String = blocks
        .iter()
        .map(|block| block["text"].as_str().expect("正文块文本"))
        .collect();
    let parse = &detail["parse"];
    assert_eq!(
        located_lines,
        46,
        "#312 子件正文应完整（detected={}，块数={}）",
        parse["detected"],
        blocks.len()
    );
    assert_eq!(parse["parser_id"], "clairmap.text");
    assert_eq!(parse["detected"], "log");
    assert_eq!(parse["omitted_blocks"], 0);
    assert_eq!(parse["omitted_bytes"], 0);
    assert_eq!(body.lines().count(), 46);
    assert_eq!(body.len(), 2477);
    // 对原件用标准 bz2 解压得到的摘要，覆盖全部 46 行和换行符。
    assert_eq!(
        sha256_hex(body.as_bytes()),
        "933db49f60b8884898d4cede2d953f60f863dd923e17cec4a4371eb3a3b0d6eb"
    );

    for query in ["登录", "口令", "账号", "sqlplus", "database"] {
        let found = sandbox.run_stdin(
            &[
                "search", "text", "--stdin", "--doc", child, "--mask", "--limit", "100", "--json",
            ],
            query.as_bytes(),
        );
        assert_eq!(found.code, 0, "检索命令应成功");
        let found = found.data();
        assert!(
            found["hits"]
                .as_array()
                .is_some_and(|hits| !hits.is_empty()),
            "子件正文应能检索到 {query}"
        );
        assert_eq!(found["truncated"], false);
    }

    let listed = sandbox.run(&[
        "mention", "list", "--doc", child, "--limit", "1000", "--json",
    ]);
    assert_eq!(listed.code, 0, "应能读取子件提及");
    let listed: Value = serde_json::from_str(&listed.stdout).expect("提及响应是 JSON");
    let mentions = listed["data"]["items"].as_array().expect("提及列表");
    let credentials: Vec<_> = entry["planted"]
        .as_array()
        .expect("埋设标注")
        .iter()
        .filter(|item| item["type"] == "credential")
        .map(|item| item["value"].as_str().expect("口令标注"))
        .collect();
    assert_eq!(credentials.len(), 2);
    for &value in &credentials {
        assert!(body.contains(value), "子件正文应包含标注口令");
    }
    let matched: Vec<_> = credentials
        .iter()
        .map(|value| {
            mentions
                .iter()
                .filter(|row| row["type"] == "credential" && row["raw"] == *value)
                .count()
        })
        .collect();
    // 原反馈的 TXT 对照确认了第一种值的精确提及。
    assert!(matched[0] > 0, "第一种标注口令应有精确提及");
    eprintln!("两种标注口令各自的精确提及数：{matched:?}");
}

#[test]
fn prs_001_ini_section_suffix_is_visible_and_searchable() {
    // REQ: PRS-007
    let Some(sandbox) = sandbox_with_prod_worker("ini-section-suffix") else {
        return;
    };
    let suffix = "searchable suffix";
    let input = format!("[main]  {suffix}\r\nport=1234\r\n");
    let path = write_file(&sandbox.src(), "section.ini", input.as_bytes());
    let imported = sandbox.import_ok(&[&path], &[]);
    let doc = imported["items"][0]["document_id"]
        .as_str()
        .expect("文档 ID");
    let detail = sandbox.json_data(&["doc", "show", doc, "--content"]);
    let blocks = detail["content"]["blocks"].as_array().expect("正文块列表");
    assert!(
        blocks.iter().any(|block| {
            block["kind"]["type"] == "paragraph"
                && block["text"] == suffix
                && block["locator"]["line_start"] == 1
                && block["locator"]["line_end"] == 1
                && block["locator"]["source_span"]
                    == json!({"start": "[main]  ".len(), "end": "[main]  ".len() + suffix.len()})
        }),
        "节名尾文应在 doc show 的第一行正文块中"
    );
    let hits = sandbox.json_data(&["search", "text", "searchable", "--doc", doc]);
    assert!(!hits["hits"].as_array().expect("检索结果").is_empty());
}

#[test]
fn prs_002_dated_mixed_log_keeps_empty_timestamp_searchable() {
    // REQ: PRS-007
    assert_dated_log_keeps_all_lines(
        "dated-log",
        "[2026-10-17 10:00:00] start\n[2026-10-17 10:00:01]\n[2026-10-17 10:00:02] end\n[2026-10-17 10:00:03]\nstatus=ok",
        "log",
    );
}

#[test]
fn prs_002_dated_mixed_conf_keeps_empty_timestamp_searchable() {
    // REQ: PRS-007
    assert_dated_log_keeps_all_lines(
        "dated-log.conf",
        "[2026-10-17 10:00:00] start\nstep=1\n[2026-10-17 10:00:01]\nstep=2",
        "text",
    );
}

fn assert_dated_log_keeps_all_lines(name: &str, input: &str, expected_format: &str) {
    let Some(sandbox) = sandbox_with_prod_worker("dated-mixed-log") else {
        return;
    };
    let path = write_file(&sandbox.src(), name, input.as_bytes());
    let imported = sandbox.import_ok(&[&path], &[]);
    let doc = imported["items"][0]["document_id"]
        .as_str()
        .expect("文档 ID");
    let detail = sandbox.json_data(&["doc", "show", doc, "--content"]);
    let blocks = detail["content"]["blocks"].as_array().expect("正文块列表");
    let body: String = blocks
        .iter()
        .map(|block| block["text"].as_str().expect("正文块文本"))
        .collect();
    let timestamp = "[2026-10-17 10:00:01]";
    let found = sandbox
        .run_stdin(
            &["search", "text", "--stdin", "--doc", doc, "--json"],
            timestamp.as_bytes(),
        )
        .success()
        .data();
    let hits = found["hits"].as_array().expect("检索结果");
    assert_eq!(
        (
            detail["parse"]["detected"].as_str(),
            body.as_str(),
            hits.len()
        ),
        (Some(expected_format), input, 1),
        "{name} 应逐行保留正文，且空时间戳有一处命中"
    );
    assert!(
        hits[0]["excerpt"]["text"]
            .as_str()
            .is_some_and(|text| text.lines().any(|line| line == timestamp)),
        "命中应包含空时间戳这一整行"
    );
}

#[test]
fn prs_001_large_ini_omission_preserves_the_following_key() {
    let Some(sandbox) = sandbox_with_prod_worker("ini-output-budget") else {
        return;
    };
    sandbox
        .run(&["config", "set", "sandbox.max_output_mb", "1"])
        .success();
    let large = "x".repeat(950_000);
    for (name, separator) in [("suffix.ini", " "), ("bare.ini", "\n")] {
        let input = format!("[main]{separator}{large}\nport=1234\n");
        let path = write_file(&sandbox.src(), name, input.as_bytes());
        let imported = sandbox.import_ok(&[&path], &["--until", "graph"]);
        let doc = imported["items"][0]["document_id"]
            .as_str()
            .expect("文档 ID");
        let detail = sandbox.json_data(&["doc", "show", doc, "--content"]);
        assert_eq!(detail["parse"]["detected"], "ini", "{name}");
        assert_graph_blocked(&sandbox, doc, name);
        let blocks = detail["content"]["blocks"].as_array().expect("正文块列表");
        assert!(
            blocks.iter().any(|block| {
                block["kind"]["type"] == "key_value"
                    && block["kind"]["key"] == "main.port"
                    && block["text"] == "1234"
            }),
            "{name} 应保留 main.port 键，实际块数 {}",
            blocks.len()
        );
        if separator == "\n" {
            // 裸行留下单段上限以内的开头，其余仍记省略。
            assert_eq!(detail["parse"]["omitted_bytes"], 884_464);
        } else {
            let suffix = blocks
                .iter()
                .find(|block| block["kind"]["type"] == "paragraph")
                .and_then(|block| block["text"].as_str())
                .expect("应保留节名尾文");
            assert_eq!(suffix.len(), 65_536);
            assert!(large.starts_with(suffix));
            assert_eq!(detail["parse"]["omitted_bytes"], 884_464);
            assert!(
                detail["parse"]["quality"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|flag| flag == "truncated")
            );
        }
    }
}

/// 内容因超限不完整时，图谱仍不发布，并写明原因。
fn assert_graph_blocked(sandbox: &Sandbox, doc: &str, name: &str) {
    let projection = sandbox.json_data(&["entity", "list", "--doc", doc])["projection"].clone();
    assert_eq!(projection["state"], "failed", "{name}");
    assert_eq!(projection["reason"], "partial_parse", "{name}");
}

type IniBlock<'a> = (u64, Option<&'a str>, &'a str);

enum ExpectedContent<'a> {
    Original(&'a str),
    Ini {
        blocks: &'a [IniBlock<'a>],
        omitted_blocks: u64,
        omitted_bytes: u64,
    },
}

struct PreservationCase<'a> {
    name: String,
    input: &'a str,
    query: &'a str,
    expected: ExpectedContent<'a>,
}

// 第三遍评审的分号日志探针。最后一列为无后缀时的识别结果。
const SEMICOLON_PROBES: &[(&str, &str, &str, &str)] = &[
    (
        "clock",
        "[10:00:00] ; ok\nstep=1\n[10:00:01] ; done\nstep=2",
        "[10:00:00]",
        "text",
    ),
    (
        "mid",
        "[WARN] a; b\nstep=1\n[INFO] c; d\nstep=2",
        "[WARN]",
        "text",
    ),
    (
        "both",
        "[10:00:00] ; ok\nstep=1\n[WARN] a; b\nstep=2",
        "[WARN]",
        "text",
    ),
    (
        "iso",
        "[2026-10-17T10:00:00.123Z] ; ok\nstep=1\n[2026-10-17T10:00:01.123Z] ; end\nstep=2",
        "[2026-10-17T10:00:00.123Z]",
        "text",
    ),
    (
        "apache",
        "[17/Oct/2026:10:00:00 +0800] ; ok\nstep=1\n[17/Oct/2026:10:00:01 +0800] ; end\nstep=2",
        "[17/Oct/2026:10:00:00 +0800]",
        "text",
    ),
    (
        "mixed",
        "[10:00:00] start\n[WARN] ; retry\n[10:00:01]\nnext_retry=10:00:02\nstatus=pending",
        "[10:00:01]",
        "log",
    ),
    (
        "mixed-control",
        "[10:00:00] start\n[WARN] retry; soon\n[10:00:01]\nnext_retry=10:00:02\nstatus=pending",
        "[10:00:01]",
        "log",
    ),
    (
        "mixed-plain",
        "[10:00:00] ; ok\n[WARN] ; retry\n[10:00:01]\n10:00:02 retrying\n10:00:03 done",
        "[10:00:01]",
        "log",
    ),
    (
        "separated",
        "[INFO];10:00:00;start\n[WARN];10:00:01;retry\n[ERROR];10:00:02;timeout\nstatus=failed",
        "[WARN]",
        "log",
    ),
    (
        "padded",
        "[INFO] ; 10:00:00 start\n[WARN] ; 10:00:01 retry\n[ERROR] ; 10:00:02 timeout\nstatus=failed",
        "[WARN]",
        "log",
    ),
    (
        "level-time",
        "[INFO 10:00:00] ; start\n[WARN 10:00:01] ; retry\n[ERROR 10:00:02] ; timeout\nstatus=failed",
        "[WARN 10:00:01]",
        "log",
    ),
    (
        "mixed-equals",
        "[10:00:00] ; ok\nstep=1\n[WARN] ; retry\nstep=2",
        "[10:00:00]",
        "text",
    ),
    (
        "both-extra",
        "[10:00:00] ; ok\n[WARN] a; b\n[ERROR] ; retry\nfrom=10:00:00\nto=10:00:01",
        "[WARN]",
        "log",
    ),
];

const EARLIER_LOGS: &[(&str, &str, &str, &str)] = &[
    (
        "single-section",
        "导出操作记录\n[2026-10-17 08:00:00] 开始\n[状态]\n[2026-10-17 08:00:01] user=example\n[2026-10-17 08:00:02] 结束\n",
        "[状态]",
        "log",
    ),
    (
        "prose-first",
        "[标签] 开始\n[状态]\n[标记]\n[标签] user=example\n[标签] 结束\n",
        "[标记]",
        "text",
    ),
    (
        "section-first",
        "[状态]\n[标签] 开始\n[标签] value=one [另一个标签]\n[标签] 继续\n[标签] 结束\n",
        "[状态]",
        "text",
    ),
];

#[test]
fn prs_002_document_lines_survive_sniffing_and_reach_search() {
    // REQ: PRS-007
    let large = "x".repeat(950_000);
    let long_suffix = format!("[main] {large}\nport=1234\n");
    let long_bare = format!("[main]\n{large}\nport=1234\n");
    let suffix_blocks = [(1, None, &large[..65_536]), (2, Some("main.port"), "1234")];
    let bare_blocks = [(2, None, &large[..65_536]), (3, Some("main.port"), "1234")];
    let mut failures = Vec::new();
    let mut checked = 0;
    for hint in ["", ".conf", ".cfg", ".cnf"] {
        // 同一原件按不同扩展名导入独立的库，避免按内容去重沿用首个解析结果。
        let Some(sandbox) = sandbox_with_prod_worker("log-line-preservation") else {
            return;
        };
        sandbox
            .run(&["config", "set", "sandbox.max_output_mb", "1"])
            .success();
        let mut cases = vec![PreservationCase {
            name: format!("short{hint}"),
            input: "# demo\n[db] ; note\nport=5432",
            query: "; note",
            expected: ExpectedContent::Ini {
                blocks: &[
                    (1, None, "demo"),
                    (2, None, "; note"),
                    (3, Some("db.port"), "5432"),
                ],
                omitted_blocks: 0,
                omitted_bytes: 0,
            },
        }];
        for &(name, input, query, bare_format) in SEMICOLON_PROBES
            .iter()
            .filter(|(name, ..)| {
                matches!(hint, "" | ".conf") || matches!(*name, "both" | "mixed" | "separated")
            })
            .chain(EARLIER_LOGS)
        {
            cases.push(PreservationCase {
                name: format!("{name}{hint}"),
                input,
                query,
                expected: ExpectedContent::Original(if hint.is_empty() {
                    bare_format
                } else {
                    "text"
                }),
            });
        }
        if hint.is_empty() {
            cases.extend([
                PreservationCase {
                    name: "dated-log".to_owned(),
                    input: "[2026-10-17 10:00:00] start\n[2026-10-17 10:00:01]\n[2026-10-17 10:00:02] end\n[2026-10-17 10:00:03]\nstatus=ok",
                    query: "[2026-10-17 10:00:01]",
                    expected: ExpectedContent::Original("log"),
                },
                PreservationCase {
                    name: "dated-log.conf".to_owned(),
                    input: "[2026-10-17 10:00:00] start\nstep=1\n[2026-10-17 10:00:01]\nstep=2",
                    query: "[2026-10-17 10:00:01]",
                    expected: ExpectedContent::Original("text"),
                },
                PreservationCase {
                    name: "mixed-clock".to_owned(),
                    input: "[10:00:00] start\n[10:00:01]\n[10:00:02] end\n[10:00:03]\nstatus=ok\n",
                    query: "[10:00:01]",
                    expected: ExpectedContent::Original("log"),
                },
                PreservationCase {
                    name: "mixed-step.conf".to_owned(),
                    input: "[10:00:00] start\nstep=1\n[10:00:01] end\nstep=2\n",
                    query: "[10:00:01]",
                    expected: ExpectedContent::Original("text"),
                },
                PreservationCase {
                    name: "short-tail.ini".to_owned(),
                    input: "[main]  searchable suffix\r\nport=1234\r\n",
                    query: "searchable",
                    expected: ExpectedContent::Ini {
                        blocks: &[(1, None, "searchable suffix"), (2, Some("main.port"), "1234")],
                        omitted_blocks: 0,
                        omitted_bytes: 0,
                    },
                },
                PreservationCase {
                    name: "long-tail.ini".to_owned(),
                    input: &long_suffix,
                    query: "1234",
                    expected: ExpectedContent::Ini {
                        blocks: &suffix_blocks,
                        omitted_blocks: 0,
                        omitted_bytes: 884_464,
                    },
                },
                PreservationCase {
                    name: "long-bare.ini".to_owned(),
                    input: &long_bare,
                    query: "1234",
                    expected: ExpectedContent::Ini {
                        blocks: &bare_blocks,
                        omitted_blocks: 0,
                        omitted_bytes: 884_464,
                    },
                },
            ]);
        }
        let short_key: Option<(&str, &str, &[IniBlock<'_>])> = match hint {
            ".cfg" => Some(("[db]\nport 5432\n", "5432", &[(2, Some("db.port"), "5432")])),
            ".cnf" => Some(("[db]\nport:5432\n", "5432", &[(2, Some("db.port"), "5432")])),
            ".conf" => Some((
                "[db]\nServer Name=demo\n",
                "demo",
                &[(2, Some("db.Server Name"), "demo")],
            )),
            _ => None,
        };
        if let Some((input, query, blocks)) = short_key {
            cases.push(PreservationCase {
                name: format!("short-key{hint}"),
                input,
                query,
                expected: ExpectedContent::Ini {
                    blocks,
                    omitted_blocks: 0,
                    omitted_bytes: 0,
                },
            });
        }
        checked += check_preservation_cases(&sandbox, &cases, &mut failures);
    }
    assert_eq!(checked, 58, "38 份评审样例和 20 份此前回归输入");
    assert!(
        failures.is_empty(),
        "{}/{} 份未满足正文与检索断言：\n{}",
        failures.len(),
        checked,
        failures.join("\n")
    );
}

fn check_preservation_cases(
    sandbox: &Sandbox,
    cases: &[PreservationCase<'_>],
    failures: &mut Vec<String>,
) -> usize {
    let paths: Vec<_> = cases
        .iter()
        .map(|case| write_file(&sandbox.src(), &case.name, case.input.as_bytes()))
        .collect();
    let paths: Vec<_> = paths.iter().map(PathBuf::as_path).collect();
    let imported = sandbox.import_ok(&paths, &[]);
    assert_eq!(
        imported["counts"]["imported"].as_u64(),
        Some(cases.len() as u64)
    );
    let items = imported["items"].as_array().expect("导入条目");
    for case in cases {
        let item = items
            .iter()
            .find(|item| {
                item["path"]
                    .as_str()
                    .and_then(|path| Path::new(path).file_name()?.to_str())
                    == Some(case.name.as_str())
            })
            .expect("样本在导入条目中");
        let doc = item["document_id"].as_str().expect("文档 ID");
        let detail = sandbox.json_data(&["doc", "show", doc, "--content"]);
        let detected = detail["parse"]["detected"].as_str().unwrap_or("");
        let blocks = detail["content"]["blocks"].as_array().expect("正文块列表");
        let found = sandbox
            .run_stdin(
                &["search", "text", "--stdin", "--doc", doc, "--json"],
                case.query.as_bytes(),
            )
            .success()
            .data();
        let hits = found["hits"].as_array().expect("检索结果").len();
        let omitted = detail["parse"]["omitted_bytes"]
            .as_u64()
            .expect("省略字节数");
        let (format, body_ok, expected_blocks, expected_bytes) = match case.expected {
            ExpectedContent::Original(format) => {
                let body: String = blocks
                    .iter()
                    .map(|block| block["text"].as_str().expect("块文本"))
                    .collect();
                (format, body == case.input, 0, 0)
            }
            ExpectedContent::Ini {
                blocks: expected,
                omitted_blocks,
                omitted_bytes,
            } => {
                // 真 INI 对照逐行核对解析后的注释、尾文和键值。节名由键路径表示。
                let body_ok = blocks.len() == expected.len()
                    && blocks
                        .iter()
                        .zip(expected)
                        .all(|(block, &(line, key, text))| {
                            let kind = if key.is_some() {
                                "key_value"
                            } else {
                                "paragraph"
                            };
                            block["locator"]["line_start"] == line
                                && block["locator"]["line_end"] == line
                                && block["kind"]["type"] == kind
                                && block["kind"]["key"].as_str() == key
                                && block["text"] == text
                        });
                ("ini", body_ok, omitted_blocks, omitted_bytes)
            }
        };
        if case.name == "long-bare.ini" {
            assert_graph_blocked(sandbox, doc, &case.name);
        }
        let truncated = detail["parse"]["quality"]
            .as_array()
            .is_some_and(|flags| flags.iter().any(|flag| flag == "truncated"));
        if detected != format
            || !body_ok
            || hits != 1
            || omitted != expected_bytes
            || detail["parse"]["omitted_blocks"] != expected_blocks
            || truncated != (expected_bytes > 0)
        {
            failures.push(format!(
                "{}：识别 {detected}（预期 {format}），正文一致 {body_ok}，命中 {hits}，省略 {} 块 / {omitted} 字节（预期 {expected_blocks} 块 / {expected_bytes} 字节）",
                case.name, detail["parse"]["omitted_blocks"]
            ));
        }
    }
    cases.len()
}
