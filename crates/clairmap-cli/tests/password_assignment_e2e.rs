//! 通过生产 worker 验证赋值口令、明文发现及原文定位。输入均为虚构数据。

mod common;

use std::{collections::BTreeMap, path::PathBuf};

use common::{Sandbox, write_file};
use serde_json::Value;

fn production(tag: &str) -> Option<Sandbox> {
    let Some(worker) = std::env::var_os("CLAIRMAP_TEST_PROD_WORKER_EXE") else {
        eprintln!("跳过：未设置 CLAIRMAP_TEST_PROD_WORKER_EXE");
        return None;
    };
    let sandbox = Sandbox::with_worker(tag, &PathBuf::from(worker));
    sandbox.init();
    Some(sandbox)
}

fn document(sandbox: &Sandbox, name: &str, text: &str) -> String {
    let path = write_file(&sandbox.src(), name, text.as_bytes());
    let report = sandbox.import_ok(&[&path], &["--no-ocr", "--until", "graph"]);
    assert_eq!(report["parse"]["done"], 1, "{name} 必须实际解析");
    report["items"][0]["document_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn credentials(sandbox: &Sandbox, doc: &str) -> Vec<Value> {
    sandbox.json_data(&["mention", "list", "--doc", doc, "--limit", "1000"])["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| matches!(row["type"].as_str(), Some("credential" | "access_key")))
        .cloned()
        .collect()
}

fn located_findings(sandbox: &Sandbox) -> BTreeMap<String, (bool, String, String)> {
    let run = sandbox.json_data(&["finding", "run", "--all"]);
    assert_eq!(run["caught_up"], true);
    let list = sandbox.json_data(&[
        "finding",
        "list",
        "--type",
        "plaintext_credential",
        "--limit",
        "1000",
    ]);
    let mut located = BTreeMap::new();
    for item in list["items"].as_array().unwrap() {
        let detail = sandbox.json_data(&["finding", "show", item["id"].as_str().unwrap()]);
        if detail["finding"]["subkind"] != "password" {
            continue;
        }
        let example = item["example_only"].as_bool().unwrap();
        let severity = item["severity"].as_str().unwrap();
        for evidence in detail["evidence"].as_array().unwrap() {
            let reference = &evidence["reference"];
            if evidence["role"] != "subject"
                || reference["kind"] != "mention"
                || evidence["unavailable"] != false
                || evidence["retired"] != false
            {
                continue;
            }
            let doc = reference["document_id"].as_str().unwrap();
            let mention = reference["mention_id"].as_str().unwrap();
            let result = sandbox.json_data(&["doc", "locate", doc, "--mention", mention]);
            assert_eq!(result["state"], "exact");
            let mut raw = String::new();
            for window in result["windows"].as_array().unwrap() {
                assert_eq!(window["range_truncated"], false);
                let excerpt = &window["excerpt"];
                let origin = excerpt["start"].as_u64().unwrap() as usize;
                let text = excerpt["text"].as_str().unwrap();
                for range in window["ranges"].as_array().unwrap() {
                    let start = range["start"].as_u64().unwrap() as usize;
                    let end = range["end"].as_u64().unwrap() as usize;
                    raw.push_str(&text[start - origin..end - origin]);
                }
            }
            let previous = located.insert(mention.to_owned(), (example, severity.to_owned(), raw));
            assert!(previous.is_none(), "同一口令主体只能出一条明文风险");
        }
    }
    located
}

#[test]
fn ext_008_grf_002_unquoted_password_assignments_are_located() {
    let Some(sandbox) = production("unquoted-passwords") else {
        return;
    };
    let cases: &[(&str, &str, &[&str])] = &[
        (
            "plain.txt",
            "DB_PASSWORD=Abc#2026x\nMYSQL_ROOT_PASSWORD: root123\n",
            &["Abc#2026x", "root123"],
        ),
        (
            "readme.md",
            "dbPassword = admin\n\n```sh\nexport REDIS_PASS=p@ss#w0rd1!\n```\n",
            &["admin", "p@ss#w0rd1"],
        ),
        (
            "audit.log",
            "2026-12-14 INFO smtp_pwd=123456, JENKINS_ADMIN_PASSWD=Grove!19 host=db\n",
            &["123456", "Grove!19"],
        ),
        (
            "setup.sh",
            "docker run -e DB_PASSWORD=Flint#21 demo\nDB_PASSWORD=Birch42 ./run.sh\nDB_PASSWORD=Beech!62\\\n true\n",
            &["Flint#21", "Birch42"],
        ),
        (
            "Dockerfile",
            "FROM scratch\nENV DB_PASSWORD=Maple!71\nARG REDIS_PASS=Cedar@58\nENV DB_PASSWORD=Alder!27\\\n NEXT=1\n",
            &["Maple!71", "Cedar@58"],
        ),
        (
            "docker-compose.yml",
            "services:\n  db:\n    environment:\n      - DB_PASSWORD=Larch#27\n",
            &["Larch#27"],
        ),
        (".env.production", "DB_PASSWORD=Hazel@65\n", &["Hazel@65"]),
        (".env.local", "set DB_PASSWORD=Aspen!37\n", &["Aspen!37"]),
        (
            "demo.service",
            "[Service]\nEnvironment=DB_PASSWORD=Walnut#47\n",
            &["Walnut#47"],
        ),
        (
            "query.log",
            "jdbc:postgresql://db.example.test/catalog?password=Pine%26Demo&ssl=true\n",
            &["Pine%26Demo"],
        ),
        (
            "punctuation.txt",
            "db.password=Willow#71 # 后置注释\ndb-password=Elm@45 // 后置注释\nDB_PASSWORD=Rowan!34;\nDB_PASSWORD=Oak#33,\nDB_PASSWORD=Ash!36; next=yes\nDB_PASSWORD=Yew!43，完成\nDB_PASSWORD=Teak!54 \\\n  --flag\nDB_PASSWORD=Fir!65\\\ncontinued\n",
            &["Willow#71", "Elm@45", "Ash!36", "Yew!43", "Teak!54"],
        ),
        (
            "boundaries.log",
            "2026-12-14 INFO user=a&password=Elm!30&next=1\n2026-12-14 INFO DB_PASSWORD=Pearl&Steel CACHE_PASSWORD=Quill!87\\\nDB_PASSWORD=admin 请尽快改掉\nDB_PASSWORD: root123，上线前要换\n",
            &["admin", "root123"],
        ),
    ];
    let docs = cases
        .iter()
        .map(|(name, text, _)| document(&sandbox, name, text))
        .collect::<Vec<_>>();
    let note = sandbox
        .run_stdin(
            &["note", "add", "--text", "-", "--json"],
            b"DB_PASSWORD=Pine!92",
        )
        .success()
        .data();
    let note_doc = note["document_id"].as_str().expect("随手记文档 ID");
    sandbox.json_data(&["pipeline", "run", "--segment", "graph"]);
    let located = located_findings(&sandbox);
    let mut failures = Vec::new();
    for ((name, _, values), doc) in cases.iter().zip(&docs) {
        let mentions = credentials(&sandbox, doc);
        assert_eq!(mentions.len(), values.len(), "{name} 的口令数");
        for (index, value) in values.iter().enumerate() {
            let matching = mentions
                .iter()
                .filter(|item| item["raw"] == *value && item["type"] == "credential")
                .collect::<Vec<_>>();
            if matching.len() != 1
                || !matching.iter().all(|item| {
                    let id = item["id"].as_str().unwrap();
                    let normalized = if *value == "Pine%26Demo" {
                        "Pine&Demo"
                    } else {
                        value
                    };
                    item["normalized"] == normalized
                        && if *name == "query.log" {
                            // 主线只产生 JDBC 连接串风险，查询口令本身保留提及。
                            item["rule"] == "clairmap.credential/cred.conn-jdbc-query-password"
                                && !located.contains_key(id)
                        } else {
                            located.get(id).is_some_and(|(_, _, raw)| raw == value)
                        }
                })
            {
                failures.push(format!(
                    "{name} 第 {} 处：精确提及 {}，可定位风险未对齐",
                    index + 1,
                    matching.len()
                ));
            }
        }
    }
    if !credentials(&sandbox, note_doc)
        .iter()
        .any(|item| item["raw"] == "Pine!92" && located.contains_key(item["id"].as_str().unwrap()))
    {
        failures.push("随手记：缺可定位的明文口令风险".to_owned());
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn grf_002_short_numbers_require_explicit_password_assignment() {
    let Some(sandbox) = production("explicit-numeric-password") else {
        return;
    };
    let cases = [("prefixed.txt", "DB_PASS=123456\n", "123456")];
    let docs = cases.map(|(name, text, _)| document(&sandbox, name, text));
    let controls = [
        document(
            &sandbox,
            "verification.txt",
            "password is 447713\n验证码：337791\n",
        ),
        document(
            &sandbox,
            "short-controls.txt",
            "OTP_PASS=731294\nCVV_PASS=371\nPIN_PASSWORD=2580\nPORT_PASS=8080\nPASS=35 FAIL=2\nTEST_PASS=\"120\"\n",
        ),
        document(
            &sandbox,
            "verification.ini",
            "[application]\ncvv=773\npin=4471\notp=665537\n",
        ),
    ];
    let located = located_findings(&sandbox);
    for ((name, _, value), doc) in cases.into_iter().zip(docs) {
        assert!(
            credentials(&sandbox, &doc).iter().any(|item| {
                item["raw"] == value && located.contains_key(item["id"].as_str().unwrap())
            }),
            "{name} 缺少可定位的短数字口令风险"
        );
    }
    for doc in controls {
        assert_no_bare_password(&sandbox, &doc);
    }
}

fn assert_no_bare_password(sandbox: &Sandbox, doc: &str) {
    assert!(
        credentials(sandbox, doc)
            .iter()
            .all(|row| { row["rule"] != "clairmap.credential/cred.assignment-password-unquoted" }),
        "反例资料 {doc} 产生了新增裸值提及"
    );
}

#[test]
fn ext_008_grf_002_unquoted_password_controls_do_not_report() {
    let Some(sandbox) = production("unquoted-password-controls") else {
        return;
    };
    let mut inputs = vec![(
        "controls.txt",
        r#"db_password = get_password()
password = os.environ["DB_PASSWORD"]
DB_PASSWORD=${DB_PASSWORD}
配置为 {DB_PASSWORD=${DB_PASSWORD}}
配置为 (DB_PASSWORD=$(cat /run/db))
DB_PASSWORD=Lake83.
DB_PASSWORD=Pearl&Steel
DB_PASSWORD=人生若只如初见
DB_PASSWORD=[Mint#72]
DB_PASSWORD=$DB_PASSWORD
DB_PASSWORD=$1
DB_PASSWORD={{ db_password }}
DB_PASSWORD={password}
DB_PASSWORD=<password>
DB_PASSWORD=%PASSWORD%
DB_PASSWORD=%s
DB_PASSWORD=?
DB_PASSWORD=:password
DB_PASSWORD=@password
DB_PASSWORD=self.password
DB_PASSWORD=config.password;
DB_PASSWORD=os.Getenv("X")
user_password: string;
db_password: Optional[str] = None
unblocking_password: bool
log_passwd: __u32
HAS_PASSWORD = ffi::G_URI_…
user_password VARCHAR(64) NOT NULL
MATCH_PASS = 0x04
DB_PASSWORD: !vault |
DB_PASSWORD: !Ref DbPassword
DB_PASSWORD: !secret db_password
DB_PASSWORD=ENC(vaultvalue)
DB_PASSWORD=vault:secret/data/db
DB_PASSWORD=/run/secrets/db_password
DB_PASSWORD=true
DB_PASSWORD=required
DB_PASSWORD=string
DB_PASSWORD=null
DB_PASSWORD=******
DB_PASSWORD=待定
DB_PASSWORD=同上
DB_PASSWORD: 数据库口令，见保险柜
DB_PASSWORD:
NEXT_FIELD=fiction
db_password is required
login_password: invalid
password authentication failed
password_length=12
PASSWORD_POLICY=strong
DB_PASSWORD_FILE=/run/secrets/x
password_hash=masked
reset_password_url=https://example.test/reset
bypass=1
compass=north
passenger=ready
total_pass=35
TEST_PASS=120
pass_rate=98%
PWD=/home/app
OLDPWD=/home
"#,
    )];
    inputs.push((
        "controls.env",
        "PWD=/home/app\nTEST_PASS=120\nDB_PASSWORD=${DB_PASSWORD}\n",
    ));
    let docs = inputs
        .iter()
        .map(|(name, text)| document(&sandbox, name, text))
        .collect::<Vec<_>>();
    // PWD 的旧误报交给主线规则，这组只约束新增规则。
    for doc in docs {
        assert_no_bare_password(&sandbox, &doc);
    }

    for (name, text) in [
        (
            "references.ps1",
            "$rows = @{ AccountPassword = $bootstrap; DB_PASSWORD = $keyForBuild }\n",
        ),
        (
            "format.rs",
            r#"let uri = format!("{}?db_password={}", base, value);"#,
        ),
        (
            "template.sh",
            r#"mysql --password="${DB_PASSWORD}"
psql --password='<password>'
"#,
        ),
        ("panel.vue", "this.form.operatorPassword = FIXTURE_REF;\n"),
    ] {
        let doc = document(&sandbox, name, text);
        assert_no_bare_password(&sandbox, &doc);
    }
}

#[test]
fn grf_002_unquoted_password_example_stays_visible_at_lower_severity() {
    let Some(sandbox) = production("unquoted-password-example") else {
        return;
    };
    let doc = document(
        &sandbox,
        "sample.md",
        concat!(
            "示例：DB_PASSWORD=secret123\n\n示例：CACHE_PASS=secret123\n\n",
            "# 用法示例\n\nDB_PASSWORD=Real!Fiction59\n\n",
            "password=changeme\n\nDB_PASSWORD=changeme\n\n",
            "password=xxxxxx\n\nDB_PASSWORD=xxxxxx\n\n",
            "password=your_password\n\nDB_PASSWORD=your_password\n\n",
            "password=example\n\nDB_PASSWORD=example\n\n",
            "team=example password=Fiction44\n",
        ),
    );
    let located = located_findings(&sandbox);
    let mut expected = [
        ("secret123", true, "medium"),
        ("secret123", true, "medium"),
        ("Real!Fiction59", false, "high"),
        ("changeme", true, "medium"),
        ("changeme", true, "medium"),
        ("xxxxxx", true, "medium"),
        ("xxxxxx", true, "medium"),
        ("your_password", true, "medium"),
        ("your_password", true, "medium"),
        ("example", true, "medium"),
        ("example", true, "medium"),
        ("Fiction44", false, "critical"),
    ];
    expected.sort_unstable();
    let mentions = credentials(&sandbox, &doc);
    let mut actual = mentions
        .iter()
        .map(|item| {
            let id = item["id"].as_str().unwrap();
            let raw = item["raw"].as_str().unwrap();
            let (example, severity, located_raw) = &located[id];
            assert_eq!(located_raw, raw);
            assert_eq!(item["normalized"], raw);
            (raw, *example, severity.as_str())
        })
        .collect::<Vec<_>>();
    actual.sort_unstable();
    assert_eq!(actual, expected);
}

#[test]
fn ext_006_grf_002_password_assignment_preserves_account_and_host() {
    let Some(sandbox) = production("password-assignment-relations") else {
        return;
    };
    let doc = document(
        &sandbox,
        "application.properties",
        "app.db.host=db-ledger.corp.example\napp.db.username=svc_ledger\napp.db.password=Qx#Fiction2031\n",
    );
    let related = sandbox.json_data(&["relation", "list", "--doc", &doc, "--limit", "100"]);
    let edges = related["items"].as_array().unwrap();
    assert!(edges.iter().any(|edge| {
        edge["type"] == "has_account"
            && edge["from"]["label"] == "db-ledger.corp.example"
            && edge["to"]["label"] == "svc_ledger"
    }));
    assert!(edges.iter().any(|edge| {
        edge["type"] == "uses_credential"
            && edge["from"]["label"] == "svc_ledger"
            && edge["to"]["label"] == "Qx#Fiction2031"
    }));
    let located = located_findings(&sandbox);
    assert!(credentials(&sandbox, &doc).iter().any(|item| {
        item["raw"] == "Qx#Fiction2031" && located.contains_key(item["id"].as_str().unwrap())
    }));

    let paragraph = document(
        &sandbox,
        "relationship.txt",
        "账号 svc_stage；口令 Grove#Stage29 DB_PASSWORD=Qx#Isolated41\n",
    );
    let mentions = credentials(&sandbox, &paragraph);
    assert_eq!(mentions.len(), 2);
    assert!(
        mentions
            .iter()
            .any(|row| row["normalized"] == "Grove#Stage29")
    );
    assert!(
        mentions
            .iter()
            .any(|row| row["normalized"] == "Qx#Isolated41")
    );
    let related = sandbox.json_data(&["relation", "list", "--doc", &paragraph, "--limit", "100"]);
    let uses = related["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|edge| edge["type"] == "uses_credential")
        .collect::<Vec<_>>();
    assert_eq!(uses.len(), 1);
    assert_eq!(uses[0]["from"]["label"], "svc_stage");
    assert_eq!(uses[0]["to"]["label"], "Grove#Stage29");
}

#[test]
fn ext_008_grf_002_reviewed_password_boundaries_and_bulk_count() {
    let Some(sandbox) = production("password-boundaries-reviewed") else {
        return;
    };
    let doc = document(
        &sandbox,
        "review.txt",
        concat!(
            "password=Welcome,1\n",
            "DB_PASSWORD=$pring2028\n",
            "DB_PASSWORD=人生若只如初见\n",
            "db.password=BlueFox27; user admin\n",
            "DB_PASSWORD=[Mint#72]\n",
            "password=Oak72’West8\n",
            "password=Oak73`West8\n",
            "password=Willow24. Then log in\n",
            "(password=Parcel36)\n",
            "[password=Final37]\n",
            "{password: Harbor38}\n",
            "password=Grover39（测试环境）\n",
        ),
    );
    let expected = [
        "Welcome",
        "BlueFox27",
        "Oak72’West8",
        "Oak73`West8",
        "Willow24",
        "Parcel36)",
        "Final37]",
        "Harbor38}",
        "Grover39（测试环境）",
    ];
    let bulk = document(
        &sandbox,
        "bulk.log",
        "2026-12-31 INFO DB_PASSWORD=Alder!71\n2026-12-31 INFO DB_PASSWORD=Birch!72\n2026-12-31 INFO DB_PASSWORD=Cedar!73\n2026-12-31 INFO DB_PASSWORD=Aspen!74\n2026-12-31 INFO DB_PASSWORD=Larch!75\n",
    );
    let located = located_findings(&sandbox);
    let mentions = credentials(&sandbox, &doc);
    assert_eq!(mentions.len(), expected.len());
    for raw in expected {
        let row = mentions
            .iter()
            .find(|item| item["raw"] == raw)
            .expect("必须取到完整值");
        assert_eq!(row["normalized"], raw);
        assert_eq!(located[row["id"].as_str().unwrap()].2, raw);
    }
    let hits = sandbox.json_data(&[
        "finding",
        "list",
        "--doc",
        &bulk,
        "--type",
        "bulk_credential_exposure",
    ]);
    let risks = hits["items"].as_array().unwrap();
    assert_eq!(risks.len(), 1, "五条带前缀口令达到集中存放门槛");
    assert_eq!(risks[0]["confidence"].as_f64(), Some(f64::from(0.70_f32)));
    assert_eq!(risks[0]["score"].as_f64(), Some(f64::from(5.30_f32)));
    let detail = sandbox.json_data(&["finding", "show", risks[0]["id"].as_str().unwrap()]);
    let counted: u64 = detail["evidence_counts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["count"].as_u64().unwrap())
        .sum();
    assert_eq!(counted, 5);
    let mentions = credentials(&sandbox, &bulk);
    let mut subjects: Vec<_> = detail["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| {
            row["role"] == "subject" && row["retired"] == false && row["unavailable"] == false
        })
        .map(|row| {
            let reference = &row["reference"];
            assert_eq!(reference["document_id"], bulk);
            let mention = mentions
                .iter()
                .find(|m| m["id"] == reference["mention_id"])
                .unwrap();
            assert_eq!(
                mention["confidence"].as_f64(),
                Some(f64::from(0.65_f32 - 0.10_f32))
            );
            mention["normalized"].as_str().unwrap()
        })
        .collect();
    subjects.sort_unstable();
    assert_eq!(
        subjects,
        ["Alder!71", "Aspen!74", "Birch!72", "Cedar!73", "Larch!75"]
    );
}

#[test]
fn grf_008_bare_password_reextract_does_not_merge_a_trailing_period() {
    let Some(sandbox) = production("password-period-upgrade") else {
        return;
    };
    let bare = "clairmap.credential/cred.assignment-password-unquoted";
    sandbox.json_data(&["rule", "disable", bare]);
    let doc = document(
        &sandbox,
        "start.sh",
        concat!(
            "password=Lake83 DB_PASSWORD=Lake83. ./run.sh\n",
            "env \"DB_PASSWORD=Lake83\". ./run.sh\n",
        ),
    );
    let before = credentials(&sandbox, &doc);
    assert_eq!(before.len(), 1);
    assert_eq!(before[0]["raw"], "Lake83");
    let located = located_findings(&sandbox);
    assert_eq!(located.len(), 1);
    let list = sandbox.json_data(&["finding", "list", "--type", "plaintext_credential"]);
    let id = list["items"][0]["id"].as_str().unwrap();
    sandbox.json_data(&[
        "finding", "decide", id, "--as", "fixed", "--reason", "rotated",
    ]);

    sandbox.json_data(&["rule", "enable", bare]);
    sandbox.json_data(&["extract", "run", "--all"]);
    sandbox.json_data(&["pipeline", "run", "--segment", "graph"]);
    let after = credentials(&sandbox, &doc);
    assert_eq!(after.len(), 1);
    for field in ["id", "raw", "normalized", "span", "confidence"] {
        assert_eq!(after[0][field], before[0][field]);
    }
    assert_eq!(located_findings(&sandbox), located);
    let detail = sandbox.json_data(&["finding", "show", id]);
    assert_eq!(detail["finding"]["state"], "fixed");
    assert_eq!(
        detail["finding"]["new_evidence_since_decision"]
            .as_u64()
            .unwrap_or(0),
        0
    );

    let control = production("password-period-upgrade-control").unwrap();
    let doc = document(
        &control,
        "start.sh",
        concat!(
            "password=Lake83 DB_PASSWORD=Lake83 ./run.sh\n",
            "env \"DB_PASSWORD=Lake83\" ./run.sh\n",
        ),
    );
    let mentions = credentials(&control, &doc);
    assert_eq!(mentions.len(), 3);
    assert_eq!(
        mentions
            .iter()
            .filter(|row| row["rule"] == bare && row["raw"] == "Lake83")
            .count(),
        2
    );
}
