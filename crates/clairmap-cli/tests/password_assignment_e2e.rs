//! 通过生产 worker 验证赋值口令、明文发现及原文定位。输入均为虚构数据。

mod common;

use std::{collections::BTreeSet, path::PathBuf};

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

fn located_findings(sandbox: &Sandbox) -> BTreeSet<String> {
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
    let mut located = BTreeSet::new();
    for item in list["items"].as_array().unwrap() {
        let detail = sandbox.json_data(&["finding", "show", item["id"].as_str().unwrap()]);
        for evidence in detail["evidence"].as_array().unwrap() {
            let reference = &evidence["reference"];
            if reference["kind"] != "mention"
                || evidence["unavailable"] != false
                || evidence["retired"] != false
            {
                continue;
            }
            let doc = reference["document_id"].as_str().unwrap();
            let mention = reference["mention_id"].as_str().unwrap();
            let result = sandbox.json_data(&["doc", "locate", doc, "--mention", mention]);
            if result["state"] == "exact" {
                located.insert(mention.to_owned());
            }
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
            "dbPassword = admin\n\n```sh\nexport REDIS_PASS=p@ss#w0rd$1!\n```\n",
            &["admin", "p@ss#w0rd$1!"],
        ),
        (
            "audit.log",
            "2026-12-14 INFO smtp_pwd=123456,JENKINS_ADMIN_PASSWD=Grove!19 host=db\n",
            &["123456", "Grove!19"],
        ),
        (
            "setup.sh",
            "docker run -e DB_PASSWORD=Flint#21 demo\nDB_PASSWORD=Birch$42 ./run.sh\nDB_PASSWORD=Beech!62\\\n true\n",
            &["Flint#21", "Birch$42", "Beech!62"],
        ),
        (
            "Dockerfile",
            "FROM scratch\nENV DB_PASSWORD=Maple!71\nARG REDIS_PASS=Cedar@58\nENV DB_PASSWORD=Alder!27\\\n NEXT=1\n",
            &["Maple!71", "Cedar@58", "Alder!27"],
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
            "db.password=Willow#71 # 后置注释\ndb-password=Elm@45 // 后置注释\nDB_PASSWORD=Rowan!34;\nDB_PASSWORD=Oak#33,\nDB_PASSWORD=Ash!36;next=yes\nDB_PASSWORD=Yew!43，完成\nDB_PASSWORD=Teak!54 \\\n  --flag\nDB_PASSWORD=Fir!65\\\ncontinued\n",
            &[
                "Willow#71",
                "Elm@45",
                "Rowan!34",
                "Oak#33",
                "Ash!36",
                "Yew!43",
                "Teak!54",
                "Fir!65\\",
            ],
        ),
        (
            "boundaries.log",
            "2026-12-14 INFO user=a&password=Elm!30&next=1\n2026-12-14 INFO DB_PASSWORD=Pearl&Steel password=Quill!87\\\nDB_PASSWORD=admin 请尽快改掉\nDB_PASSWORD: root123，上线前要换\n",
            &["Elm!30", "Pearl&Steel", "Quill!87\\", "admin", "root123"],
        ),
    ];
    let docs = cases
        .iter()
        .map(|(name, text, _)| document(&sandbox, name, text))
        .collect::<Vec<_>>();
    let note = sandbox
        .run_stdin(
            &["note", "add", "--text", "-", "--json"],
            b"DB_PASSWORD=Pine!92\\",
        )
        .success()
        .data();
    let note_doc = note["document_id"].as_str().expect("随手记文档 ID");
    sandbox.json_data(&["pipeline", "run", "--segment", "graph"]);
    let located = located_findings(&sandbox);
    let mut failures = Vec::new();
    for ((name, _, values), doc) in cases.iter().zip(&docs) {
        let mentions = credentials(&sandbox, doc);
        for (index, value) in values.iter().enumerate() {
            let matching = mentions
                .iter()
                .filter(|item| item["raw"] == *value && item["type"] == "credential")
                .collect::<Vec<_>>();
            if matching.len() != 1
                || !matching
                    .iter()
                    .all(|item| located.contains(item["id"].as_str().unwrap()))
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
        .any(|item| item["raw"] == "Pine!92\\" && located.contains(item["id"].as_str().unwrap()))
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
    let cases = [
        ("equals.txt", "password=123456\n", "123456"),
        ("colon.txt", "password: 123456\n", "123456"),
        (
            "structured.ini",
            "[application]\npassword = 123456\n",
            "123456",
        ),
        ("prefixed.txt", "DB_PASS=123456\n", "123456"),
        (
            "prefixed.ini",
            "[application]\nDB_PASSWORD = 123456\n",
            "123456",
        ),
    ];
    let docs = cases.map(|(name, text, _)| document(&sandbox, name, text));
    let controls = [
        document(
            &sandbox,
            "verification.txt",
            "password is 447713\n验证码：337791\n",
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
                item["raw"] == value && located.contains(item["id"].as_str().unwrap())
            }),
            "{name} 缺少可定位的短数字口令风险"
        );
    }
    assert!(controls.iter().all(|doc| {
        !credentials(&sandbox, doc)
            .iter()
            .any(|item| located.contains(item["id"].as_str().unwrap()))
    }));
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
DB_PASSWORD=xxx
DB_PASSWORD=changeme
DB_PASSWORD=your_password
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
    let findings = located_findings(&sandbox);
    let counts = docs
        .iter()
        .map(|doc| credentials(&sandbox, doc).len())
        .collect::<Vec<_>>();
    assert!(
        counts.iter().all(|&count| count == 0) && findings.is_empty(),
        "反例提及数 {counts:?}，可定位明文发现 {} 处",
        findings.len()
    );
}

#[test]
fn grf_002_unquoted_password_example_stays_visible_at_lower_severity() {
    let Some(sandbox) = production("unquoted-password-example") else {
        return;
    };
    let doc = document(
        &sandbox,
        "sample.md",
        "示例：DB_PASSWORD=secret123\n\n示例：password=secret123\n\n# 用法示例\n\nDB_PASSWORD=Real!Fiction59\n\npassword=xxx\n\nDB_PASSWORD=xxx\n",
    );
    let located = located_findings(&sandbox);
    let findings = sandbox.json_data(&["finding", "list", "--type", "plaintext_credential"]);
    let rows = findings["items"].as_array().unwrap();
    assert!(
        rows.len() == 2
            && rows
                .iter()
                .filter(|row| row["example_only"] == true && row["severity"] == "medium")
                .count()
                == 1
            && rows
                .iter()
                .filter(|row| row["example_only"] == false && row["severity"] == "high")
                .count()
                == 1,
        "同行示例降级，只有示例标题的正文维持高风险"
    );
    let mentions = credentials(&sandbox, &doc);
    assert_eq!(
        mentions
            .iter()
            .filter(|item| item["raw"] == "secret123")
            .count(),
        2
    );
    assert_eq!(mentions.len(), 3, "带前缀和裸标签的占位都应过滤");
    assert!(
        mentions
            .iter()
            .all(|item| located.contains(item["id"].as_str().unwrap()))
    );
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
        edge["type"] == "uses_credential" && edge["from"]["label"] == "svc_ledger"
    }));
    let located = located_findings(&sandbox);
    assert!(credentials(&sandbox, &doc).iter().any(|item| {
        item["raw"] == "Qx#Fiction2031" && located.contains(item["id"].as_str().unwrap())
    }));
}
