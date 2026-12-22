//! 用生产 worker 核对 Redis 配置的抽取、发现与原文定位。

mod common;

use std::path::{Path, PathBuf};

use common::{Sandbox, sha256_hex, write_file};
use serde_json::Value;

fn production(tag: &str) -> Option<Sandbox> {
    let Some(worker) = std::env::var_os("CLAIRMAP_TEST_PROD_WORKER_EXE") else {
        eprintln!("跳过：没有设置 CLAIRMAP_TEST_PROD_WORKER_EXE（生产构建的 worker）");
        return None;
    };
    let sandbox = Sandbox::with_worker(tag, &PathBuf::from(worker));
    sandbox.init();
    Some(sandbox)
}

fn import(sandbox: &Sandbox, path: &Path) -> String {
    let result = sandbox.import_ok(&[path], &["--no-ocr", "--until", "graph"]);
    assert_eq!(result["parse"]["done"], 1);
    result["items"][0]["document_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn credentials(sandbox: &Sandbox, doc: &str) -> Value {
    sandbox.json_data(&[
        "mention",
        "list",
        "--doc",
        doc,
        "--entity-type",
        "credential",
    ])
}

fn findings(sandbox: &Sandbox, doc: &str) -> Value {
    sandbox.json_data(&["finding", "list", "--doc", doc])
}

fn run_findings(sandbox: &Sandbox) {
    assert_eq!(
        sandbox.json_data(&["finding", "run", "--all"])["caught_up"],
        true
    );
}

#[test]
fn ext_006_grf_002_original_redis_conf_matches_properties_and_locates_exactly() {
    let Some(redis) = production("redis-original") else {
        return;
    };
    let props = production("redis-properties").unwrap();
    let manifest: Value = serde_json::from_str(include_str!(
        "../../../testdata/corpus/finance-bank/manifest.json"
    ))
    .unwrap();
    let planted = &manifest["files"][53]["planted"];
    let password = planted[1]["value"].as_str().unwrap();
    let address = planted[4]["value"].as_str().unwrap();
    // 复原银行嵌套 ZIP 内 135 字节的原件，用摘要核对后单独导入。
    let conf = format!(
        "# redis.conf 节选（{address}）\nbind {address}\nport 6379\nrequirepass {password}\n\
         maxmemory 4gb\nmaxmemory-policy allkeys-lru\n"
    );
    assert_eq!(
        sha256_hex(conf.as_bytes()),
        "94bbe698f20df1614aa76c6abfd6143817bb25d2faeea05c5cb26047fda5065b"
    );
    let redis_path = write_file(&redis.src(), "redis-excerpt.conf", conf.as_bytes());
    let props_path = write_file(
        &props.src(),
        "application-prod.properties",
        format!("spring.redis.password={password}\n").as_bytes(),
    );
    let redis_doc = import(&redis, &redis_path);
    let props_doc = import(&props, &props_path);

    let redis_mentions = credentials(&redis, &redis_doc);
    let mentions = redis_mentions["items"].as_array().unwrap();
    assert_eq!(mentions.len(), 1, "原始 Redis 配置的凭据提及数");
    assert!(mentions[0]["raw"].as_str() == Some(password));
    let located = redis.json_data(&[
        "doc",
        "locate",
        &redis_doc,
        "--mention",
        mentions[0]["id"].as_str().unwrap(),
    ]);
    assert_eq!(located["state"], "exact");

    let other_mentions = credentials(&props, &props_doc);
    assert_eq!(other_mentions["items"].as_array().unwrap().len(), 1);
    assert!(other_mentions["items"][0]["raw"].as_str() == Some(password));
    run_findings(&redis);
    run_findings(&props);
    let redis_findings = findings(&redis, &redis_doc);
    let props_findings = findings(&props, &props_doc);
    assert_eq!(redis_findings["items"].as_array().unwrap().len(), 1);
    assert_eq!(props_findings["items"].as_array().unwrap().len(), 1);
    for key in ["type", "subkind", "severity"] {
        assert_eq!(
            redis_findings["items"][0][key],
            props_findings["items"][0][key]
        );
    }
    assert_eq!(redis_findings["items"][0]["type"], "plaintext_credential");
    assert_eq!(redis_findings["items"][0]["severity"], "high");
    assert_eq!(redis_findings["items"][0]["example_only"], false);
}

#[test]
fn ext_006_prv_003_redis_comments_are_searchable_and_locate_like_ini() {
    let Some(sandbox) = production("redis-comment-evidence") else {
        return;
    };
    let old = format!("Zq{}Legacy!", 76381429);
    let active = format!("Vn{}Current!", 86311742);
    let ip = "198.51.100.37";
    let comments = format!("  # password is {old}\r\n  # former cache node {ip}\r\n");
    let redis = format!("{comments}requirepass {active}\r\nrdbcompression yes\r\n");
    let ini = format!("{comments}requirepass = {active}\r\nrdbcompression = yes\r\n");
    let redis_doc = import(
        &sandbox,
        &write_file(&sandbox.src(), "comments.conf", redis.as_bytes()),
    );
    let ini_doc = import(
        &sandbox,
        &write_file(&sandbox.src(), "comments.ini", ini.as_bytes()),
    );
    assert_eq!(sandbox.json_data(&["search", "index-run"])["remaining"], 0);

    for doc in [&redis_doc, &ini_doc] {
        let detail = sandbox.json_data(&["doc", "show", doc]);
        assert_eq!(detail["parse"]["detected"], "ini");
        let all = sandbox.json_data(&["mention", "list", "--doc", doc, "--limit", "100"]);
        let mentions = all["items"].as_array().unwrap();
        assert_eq!(mentions.len(), 3, "两个口令和一个 IP");
        for (kind, value, line) in [("credential", old.as_str(), 1), ("ip", ip, 2)] {
            let matches: Vec<_> = mentions
                .iter()
                .filter(|mention| mention["type"] == kind && mention["raw"] == value)
                .collect();
            assert_eq!(matches.len(), 1, "{kind} 的注释提及数");
            let located = sandbox.json_data(&[
                "doc",
                "locate",
                doc,
                "--mention",
                matches[0]["id"].as_str().unwrap(),
            ]);
            assert_eq!(located["state"], "exact");
            assert_eq!(located["location"]["locator"]["line_start"], line);
            let search = sandbox
                .run_stdin(
                    &[
                        "search", "text", "--stdin", "--doc", doc, "--mask", "--json",
                    ],
                    format!("{value}\n").as_bytes(),
                )
                .success()
                .data();
            assert!(
                search["hits"].as_array().unwrap().iter().any(|hit| {
                    hit["document_id"] == doc.as_str()
                        && hit["kind"] == "body"
                        && hit["location"]["line_start"] == line
                }),
                "全文检索须命中 {kind} 注释行"
            );
        }
    }
}

struct Case<'a> {
    name: &'a str,
    input: Vec<u8>,
    format: &'a str,
    credentials: usize,
    other_findings: usize,
}

fn check_cases(sandbox: &Sandbox, cases: &[Case<'_>]) {
    let paths: Vec<_> = cases
        .iter()
        .map(|case| write_file(&sandbox.src(), case.name, &case.input))
        .collect();
    let refs: Vec<_> = paths.iter().map(PathBuf::as_path).collect();
    let imported = sandbox.import_ok(&refs, &["--no-ocr", "--until", "graph"]);
    assert_eq!(imported["parse"]["done"], cases.len());
    run_findings(sandbox);
    for case in cases {
        let doc = imported["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| {
                Path::new(item["path"].as_str().unwrap()).file_name() == Some(case.name.as_ref())
            })
            .unwrap()["document_id"]
            .as_str()
            .unwrap();
        let detail = sandbox.json_data(&["doc", "show", doc]);
        assert_eq!(detail["parse"]["detected"], case.format, "{}", case.name);
        let mentions = credentials(sandbox, doc);
        assert_eq!(
            mentions["items"].as_array().unwrap().len(),
            case.credentials,
            "{} 的凭据数",
            case.name
        );
        let found = findings(sandbox, doc);
        let items = found["items"].as_array().unwrap();
        assert_eq!(
            items.len(),
            case.credentials + case.other_findings,
            "{} 的发现数",
            case.name
        );
        let cleartext: Vec<_> = items
            .iter()
            .filter(|finding| finding["type"] == "plaintext_credential")
            .collect();
        assert_eq!(
            cleartext.len(),
            case.credentials,
            "{} 的明文凭据发现数",
            case.name
        );
        for finding in items
            .iter()
            .filter(|item| item["type"] != "plaintext_credential")
        {
            assert_eq!(finding["type"], "default_or_weak_password", "{}", case.name);
        }
    }
}

#[test]
fn prs_002_grf_002_redis_option_examples_and_boundaries() {
    let Some(sandbox) = production("redis-negative") else {
        return;
    };
    let matrix =
        "# Option support matrix (documentation only)\nrequirepass optional\nmasterauth optional\n";
    let mut cases = [
        ("options.conf", format!("{matrix}rename-command not supported\n")),
        ("punctuation.conf", format!("{matrix}rename-command --- unsupported\n")),
        ("explanation.conf", format!("{matrix}rename-command not currently supported\n")),
        ("ellipsis.conf", "requirepass optional\nmaxmemory 100mb\nreplicaof ... 6379\n".into()),
        ("size-overflow.conf", "requirepass optional\nmaxmemory 18446744073709551615gb\nappendonly yes\n".into()),
        ("digits-overflow.conf", "requirepass optional\nmaxmemory 18446744073709551616gb\nappendonly yes\n".into()),
        ("generic.conf", "requirepass fabricated\r\nport 6350\rsave 90 1\nlogfile \"\"\ndir /tmp\rbind 127.0.0.1\ndaemonize no\n".into()),
        ("replica-port.conf", "requirepass fabricated\r\nappendonly no\nmaxmemory 5mb\rreplicaof example.invalid 65536\r".into()),
        ("invalid-bind.conf", "requirepass fabricated\r\nappendonly no\nmaxmemory 5mb\rbind 300.0.0.1\r".into()),
        ("quoting.conf", "requirepass \"not closed\nappendonly yes\nmaxmemory 100mb\n".into()),
        ("extra-argument.conf", "requirepass \"sample\" another\nappendonly yes\nmaxmemory 100mb\n".into()),
        ("empty-argument.conf", "requirepass \"\"\nappendonly yes\nmaxmemory 100mb\n".into()),
        ("deprecated.conf", format!("{matrix}rename-command is deprecated\n")),
        ("commented-example.conf", "# requirepass foobared\nrdbcompression yes\n".into()),
        ("notes.conf", "Field reference only.\nValues show defaults.\nNo passwords here.\nrequirepass optional\nmaxmemory 100mb\nappendonly yes\nEnd of reference.\n".into()),
        ("nginx.conf", "client_max_body_size\t8m;\nsendfile\ton;\ntcp_nopush\ton;\n".into()),
        ("no-password.conf", "maxmemory 100mb\nappendonly yes\nport 6379\n".into()),
        ("acl.conf", "user audit on nopass ~* +@read\nrequirepass fabricated\nrdbcompression yes\n".into()),
        ("only-port.conf", "requirepass fabricated\nport 6379\n".into()),
        ("unknown.conf", "requirepass fabricated\none_unknown yes\r\nmaxmemory 100mb\nappendonly yes\n".into()),
    ]
    .into_iter()
    .map(|(name, text)| Case {
        name,
        input: text.into_bytes(),
        format: "text",
        credentials: 0,
        other_findings: 0,
    })
    .collect::<Vec<_>>();

    let utf16 = "#   示例😀\r\n  requirepass\t \"示例😀:\\\"abc==\"\r\nmasterauth\tfoo:bar==\rappendonly no\nrename-command CONFIG \"\"";
    cases.extend([
        Case {
            name: "utf16be.conf",
            input: [0xfe, 0xff]
                .into_iter()
                .chain(utf16.encode_utf16().flat_map(u16::to_be_bytes))
                .collect(),
            format: "ini",
            credentials: 2,
            other_findings: 0,
        },
        Case {
            name: "padding.conf",
            input: "requirepass\t\u{a0}fictional:value==\u{a0}\nappendonly yes\nmaxmemory 100mb\n"
                .as_bytes()
                .to_vec(),
            format: "ini",
            credentials: 1,
            other_findings: 0,
        },
        Case {
            name: "include.conf",
            input:
                b"requirepass\tfake1==\nmasterauth\tfake2==\nappendonly\tyes\ninclude\tmore.conf\n"
                    .to_vec(),
            format: "ini",
            credentials: 2,
            // 短口令各有一条弱口令发现，明文凭据发现仍是两条。
            other_findings: 2,
        },
    ]);
    check_cases(&sandbox, &cases);
}

#[test]
fn prs_002_grf_002_typed_redis_directive_can_complete_an_option_matrix() {
    let Some(sandbox) = production("redis-option-matrix") else {
        return;
    };
    let path = write_file(
        &sandbox.src(),
        "matrix-with-redis-option.conf",
        b"# Option support matrix (documentation only)\nrequirepass optional\nmasterauth optional\nrename-command not supported\nrdbcompression yes\n",
    );
    let doc = import(&sandbox, &path);
    let detail = sandbox.json_data(&["doc", "show", &doc]);
    assert_eq!(detail["parse"]["detected"], "ini");
    let got = credentials(&sandbox, &doc);
    let mentions = got["items"].as_array().unwrap();
    assert_eq!(mentions.len(), 2);
    assert!(mentions.iter().all(|mention| mention["raw"] == "optional"));
    run_findings(&sandbox);
    let got = findings(&sandbox, &doc);
    let items = got["items"].as_array().unwrap();
    let mut types: Vec<_> = items
        .iter()
        .map(|item| item["type"].as_str().unwrap())
        .collect();
    types.sort_unstable();
    assert_eq!(types, ["default_or_weak_password", "plaintext_credential"]);
    assert!(items.iter().all(|item| item["example_only"] == false));
}

fn assert_example_finding(sandbox: &Sandbox, doc: &str, expected: &str) {
    let found = credentials(sandbox, doc);
    let mentions = found["items"].as_array().unwrap();
    assert_eq!(mentions.len(), 1, "示例凭据提及数");
    assert!(mentions[0]["normalized"] == expected);
    assert!(
        mentions[0]["flags"]
            .as_array()
            .is_some_and(|flags| flags.iter().any(|flag| flag == "example"))
    );
    run_findings(sandbox);
    let found = findings(sandbox, doc);
    let items = found["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "示例值只出一条发现");
    assert_eq!(items[0]["type"], "plaintext_credential");
    assert_eq!(items[0]["example_only"], true);
    assert_eq!(items[0]["severity"], "medium");
}

#[test]
fn ext_008_grf_002_redis_example_passwords_are_reported() {
    let Some(sandbox) = production("redis-examples") else {
        return;
    };
    for value in ["foobared", "changeme"] {
        let path = write_file(
            &sandbox.src(),
            &format!("{value}.conf"),
            format!("requirepass {value}\nrdbcompression yes\n").as_bytes(),
        );
        let doc = import(&sandbox, &path);
        assert_example_finding(&sandbox, &doc, value);
    }
}

#[test]
fn ext_008_grf_002_sshpass_env_example_is_reported() {
    let Some(sandbox) = production("sshpass-example") else {
        return;
    };
    let path = write_file(&sandbox.src(), "ssh.env", b"SSHPASS=changeme\n");
    let doc = import(&sandbox, &path);
    assert_example_finding(&sandbox, &doc, "changeme");
}

#[test]
fn prs_002_grf_002_redis_leaves_explicit_assignments_to_original_parser() {
    let Some(sandbox) = production("redis-explicit-assignments") else {
        return;
    };
    let empty = b"# Settings\nrequirepass =\naclfile =\n";
    let path = write_file(&sandbox.src(), "empty-assignments.conf", empty);
    let doc = import(&sandbox, &path);
    let detail = sandbox.json_data(&["doc", "show", &doc, "--content"]);
    assert_eq!(detail["parse"]["detected"], "ini");
    let blocks = detail["content"]["blocks"].as_array().unwrap();
    assert_eq!(blocks.len(), 3);
    for (block, key) in blocks[1..].iter().zip(["requirepass", "aclfile"]) {
        assert_eq!(block["kind"]["type"], "key_value");
        assert_eq!(block["kind"]["key"], key);
        assert!(block["text"] == "");
    }
    assert_eq!(
        credentials(&sandbox, &doc)["items"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    run_findings(&sandbox);
    assert_eq!(
        findings(&sandbox, &doc)["items"].as_array().unwrap().len(),
        0
    );

    for (name, input, detected) in [
        (
            "equals.conf",
            "requirepass =changeme\naclfile =disabled\n",
            "ini",
        ),
        (
            "colon.conf",
            "requirepass: changeme\naclfile: disabled\n",
            "yaml",
        ),
    ] {
        // 独立项目让风险结果只反映这一份资料。
        let case = production(name).unwrap();
        let path = write_file(&case.src(), name, input.as_bytes());
        let doc = import(&case, &path);
        let detail = case.json_data(&["doc", "show", &doc]);
        assert_eq!(detail["parse"]["detected"], detected);
        assert_example_finding(&case, &doc, "changeme");
    }
}

#[test]
fn prs_002_grf_002_redis_path_descriptions_and_invalid_event_flags_stay_text() {
    let Some(sandbox) = production("redis-review-descriptions") else {
        return;
    };
    let cases = [
        ("path-matrix.conf", "# Feature support matrix (documentation only)\nrequirepass disabled\naclfile disabled\n"),
        ("quoted-path-matrix.conf", "# Field descriptions\nrequirepass \"Password for login\"\ncluster-config-file \"Name of the cluster configuration file\"\n"),
        ("event-flags-matrix.conf", "# Compatibility report\nrequirepass unavailable\nnotify-keyspace-events on\n"),
    ].map(|(name, input)| Case {
        name,
        input: input.as_bytes().to_vec(),
        format: "text",
        credentials: 0,
        other_findings: 0,
    });
    check_cases(&sandbox, &cases);
}

#[test]
fn prs_002_grf_002_redis_rejects_invalid_cluster_human_nodename() {
    let Some(sandbox) = production("redis-invalid-cluster-nodename") else {
        return;
    };
    check_cases(
        &sandbox,
        &[Case {
            name: "cluster-nodename.conf",
            input: b"# Option support matrix (documentation only)\nrequirepass optional\nmasterauth required\ncluster-announce-human-nodename <node-name>\nrdbcompression yes\n".to_vec(),
            format: "text",
            credentials: 0,
            other_findings: 0,
        }],
    );
}

#[test]
fn prs_002_grf_002_redis_preserves_unicode_indentation_in_directive_names() {
    let Some(sandbox) = production("redis-unicode-indentation") else {
        return;
    };
    check_cases(
        &sandbox,
        &[Case {
            name: "unicode-indentation.conf",
            input: "# 参数说明\n\u{3000}requirepass optional\nrdbcompression yes\n"
                .as_bytes()
                .to_vec(),
            format: "text",
            credentials: 0,
            other_findings: 0,
        }],
    );
}

#[test]
fn prs_002_grf_002_redis_rejects_invalid_parameters_even_with_other_evidence() {
    let inventory = |count| {
        let addresses = (1..=count)
            .map(|n| format!("192.0.2.{n}"))
            .collect::<Vec<_>>()
            .join(" ");
        format!(
            "# Listener inventory\nbind {addresses}\nport 6379\ndaemonize yes\nrequirepass optional\n"
        )
    };
    let reports = [
        ("bind", inventory(17), inventory(16)),
        (
            "shutdown",
            "# Supported shutdown options\nrequirepass optional\nshutdown-on-sigterm save nosave\n"
                .into(),
            "# Supported shutdown options\nrequirepass optional\nshutdown-on-sigterm save now\n"
                .into(),
        ),
        (
            "quota",
            "# Client quota table\nrequirepass optional\nmaxmemory-clients 05%\n".into(),
            "# Client quota table\nrequirepass optional\nmaxmemory-clients 5%\n".into(),
        ),
        (
            "listpack",
            "# Limits by build\nrequirepass optional\nset-max-listpack-entries +32\n".into(),
            "# Limits by build\nrequirepass optional\nset-max-listpack-entries 32\n".into(),
        ),
    ];
    for (name, invalid, valid) in reports {
        // 四种合法版本共享示例值，独立项目避免把它们连成一条口令复用发现。
        let Some(sandbox) = production(name) else {
            return;
        };
        let extra_evidence = format!("{invalid}rdbcompression yes\n");
        let cases = [
            ("original.conf", invalid, false),
            ("with-evidence.conf", extra_evidence, false),
            ("legal.conf", valid, true),
        ]
        .map(|(name, text, valid)| Case {
            name,
            input: text.into_bytes(),
            format: if valid { "ini" } else { "text" },
            credentials: usize::from(valid),
            other_findings: usize::from(valid),
        });
        check_cases(&sandbox, &cases);
    }
}

#[test]
fn ext_006_grf_002_short_redis_daemon_configuration_is_recognized() {
    let Some(sandbox) = production("redis-short-daemon") else {
        return;
    };
    let password = format!("Nm{}Qx!", 28514637);
    let text = format!("bind 127.0.0.1\nport 6379\ndaemonize yes\nrequirepass {password}\n");
    let path = write_file(&sandbox.src(), "redis.conf", text.as_bytes());
    let doc = import(&sandbox, &path);
    let detail = sandbox.json_data(&["doc", "show", &doc]);
    assert_eq!(detail["parse"]["detected"], "ini");
    let got = credentials(&sandbox, &doc);
    let mentions = got["items"].as_array().unwrap();
    assert_eq!(mentions.len(), 1);
    assert!(mentions[0]["raw"] == password);
    run_findings(&sandbox);
    let got = findings(&sandbox, &doc);
    let items = got["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["type"], "plaintext_credential");
    assert_eq!(items[0]["severity"], "high");
}

#[test]
fn ext_006_grf_002_full_redis_config_with_and_without_password() {
    let Some(sandbox) = production("redis-full-config") else {
        return;
    };
    let controls = concat!(
        "bind 127.0.0.1 -::1\n",
        "protected-mode yes\n",
        "port 6381\n",
        "tcp-backlog 640\n",
        "tcp-keepalive 180\n",
        "timeout 120\n",
        "daemonize no\n",
        "supervised systemd\n",
        "pidfile run/cache.pid\n",
        "loglevel notice\n",
        "logfile \"\"\n",
        "databases 4\n",
        "save 240 5 30 500\n",
        "rdbcompression yes\n",
        "rdbchecksum yes\n",
        "dbfilename staging.rdb\n",
        "dir ./data\n",
        "maxclients 3456\n",
        "maxmemory 1073741824\n",
        "maxmemory-policy allkeys-lfu\n",
        "appendonly yes\n",
        "appendfilename staging.aof\n",
        "appendfsync everysec\n",
        "auto-aof-rewrite-min-size 48mb\n",
        "io-threads 3\n",
        "io-threads-do-reads yes\n",
        "aclfile local.acl\n",
        "tls-port 0\n",
        "tls-auth-clients optional\n",
        "tls-protocols \"TLSv1.2 TLSv1.3\"\n",
        "cluster-enabled no\n",
        "cluster-node-timeout 4200\n",
        "slowlog-log-slower-than 15000\n",
        "slowlog-max-len 90\n",
        "client-output-buffer-limit replica 20mb 10mb 30\n",
        "include conf.d/local.conf\n",
    );
    let comments = concat!(
        "# 调整缓存容量前，先记录工作日的高峰吞吐与连接数。\n",
        "# 缓存节点的运行目录由部署程序建立，磁盘切换后重新核对持久化。\n",
    )
    .repeat(420);
    assert!(comments.len() > 65_536);
    let password = format!("Qm{}zV!", 371586239);
    let cases = [
        Case {
            name: "active.conf",
            input: format!("{comments}{controls}requirepass {password}\n").into_bytes(),
            format: "ini",
            credentials: 1,
            other_findings: 0,
        },
        Case {
            name: "commented.conf",
            input: format!("{comments}{controls}# requirepass {password}\n").into_bytes(),
            format: "text",
            credentials: 0,
            other_findings: 0,
        },
    ];
    check_cases(&sandbox, &cases);
}

#[test]
fn ext_006_grf_002_redis_legacy_config_with_and_without_password() {
    let Some(sandbox) = production("redis-legacy-config") else {
        return;
    };
    let controls = concat!(
        "# 副本缓存节点配置\n",
        "port 6382\n",
        "slaveof cache-primary.example.invalid 6379\n",
        "slave-read-only yes\n",
        "repl-ping-slave-period 11\n",
        "list-max-ziplist-entries 744\n",
        "list-max-ziplist-value 72\n",
        "hash-max-ziplist-value 60\n",
        "lua-replicate-commands no\n",
        "client-output-buffer-limit slave 16mb 8mb 30\n",
    );
    let password = format!("Vq{}F8!", 72981645);
    let cases = [
        Case {
            name: "legacy-active.conf",
            input: format!("{controls}requirepass {password}\n").into_bytes(),
            format: "ini",
            credentials: 1,
            other_findings: 0,
        },
        Case {
            name: "legacy-commented.conf",
            input: format!("{controls}# requirepass {password}\n").into_bytes(),
            format: "text",
            credentials: 0,
            other_findings: 0,
        },
    ];
    check_cases(&sandbox, &cases);
}
