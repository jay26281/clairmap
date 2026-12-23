//! SQL 建账号、改口令语句在各种前置内容下认不认得出（EXT-008）。值全是虚构的。
//!
//! 要守的是：漏掉真口令比多报一条注释里的示例严重。整个落在确定的块注释或整行注释里的语句不报，
//! 其余拿不准的都报。

mod common;

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::ir::BlockKind;
use clairmap_contracts::ontology::EntityType;
use clairmap_rules::builtin;
use clairmap_rules::engine::Ruleset;
use clairmap_rules::pack::{LoadLimits, PackOrigin, parse_pack};

use common::*;

fn ruleset() -> Ruleset {
    let packs: Vec<_> = builtin::packs()
        .iter()
        .map(|(_, text)| {
            (
                parse_pack(text, &LoadLimits::BUILTIN).expect("内置包可以解析"),
                PackOrigin::Builtin,
            )
        })
        .collect();
    let dictionaries = builtin::dictionaries()
        .iter()
        .map(|(_, text)| dictionary(text))
        .collect();
    let (ruleset, report) = compile_with(&packs, &BTreeSet::new(), dictionaries);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    ruleset
}

fn code(language: &str) -> BlockKind {
    BlockKind::Code {
        language: Some(language.into()),
    }
}

/// 一段 SQL 当一个代码块抽取，返回认出的口令原文。
fn credentials(ruleset: &Ruleset, sql: &str) -> BTreeSet<String> {
    let text = leak(&format!("{sql}\n"));
    extracted(
        ruleset,
        &[InputBlock::paragraph("blk_0", text).kind(code("sql"))],
    )
}

fn extracted(ruleset: &Ruleset, blocks: &[InputBlock<'_>]) -> BTreeSet<String> {
    run(ruleset, blocks)
        .mentions
        .into_iter()
        .filter(|mention| mention.entity_type == EntityType::Credential)
        .map(|mention| mention.raw)
        .collect()
}

/// 四种库的建账号语句与它们的口令。
const STATEMENTS: [(&str, &str, &str); 4] = [
    (
        "ora",
        r#"CREATE USER app_ro IDENTIFIED BY "Slate#731";"#,
        "Slate#731",
    ),
    (
        "my",
        "CREATE USER 'app_ro'@'%' IDENTIFIED BY 'Cedar#329';",
        "Cedar#329",
    ),
    (
        "ms",
        "CREATE LOGIN app_ro WITH PASSWORD = 'Flint#683';",
        "Flint#683",
    ),
    (
        "pg",
        "CREATE ROLE app_ro LOGIN PASSWORD 'Birch#786';",
        "Birch#786",
    ),
];

/// 语句前面的内容：客户端命令、引号与转义、各种注释。语句都要认得出。
/// 第三项为真的另在语句后面加一段正常注释，看前面的 `/*` 会不会一直吃到它的收尾。
const PREAMBLES: [(&str, &str, bool); 19] = [
    ("none", "", false),
    ("host", "HOST rm -f /u01/dump/*", true),
    ("bang", "!ls /u01/dump/*.dmp", true),
    ("prompt", "PROMPT /* step 1", true),
    ("sqlcmd", r":!!del /data/bk/*", true),
    ("atat", "@@/u01/scripts/*", false),
    ("spool", "SPOOL /u01/log/*.lst", false),
    ("nstr", "SELECT N'D:\\Backup\\';\nSELECT '/data/*';", true),
    (
        "rem",
        "REM Don't run twice\nSELECT '/data/*' FROM dual;",
        true,
    ),
    ("hashq", "#don't\nSELECT '/data/*';", true),
    (
        "qquote",
        "SELECT q'[it's]' FROM dual;\nSELECT '/data/*' FROM dual;",
        true,
    ),
    ("dashc", "-- cleanup /u01/dump/*", false),
    ("hashc", "# cleanup /var/dump/*", false),
    ("blk1", "/* header */", false),
    ("blkm", "/*\n header\n*/", false),
    ("midblk", "SELECT 1; /* note */", false),
    ("strc", "SELECT '/*' AS marker;", false),
    ("brk", "SELECT [a/*b] FROM t;", false),
    ("bsl", r"SELECT 'C:\\dir\\' AS p, '/data/*';", false),
];

/// 一条例子：编号、SQL、应当认出的口令（空表示一个都不认）。
fn cases() -> Vec<(String, String, Vec<String>)> {
    let mut cases = Vec::new();
    let mut add = |id: String, sql: String, want: &[&str]| {
        cases.push((
            id,
            sql,
            want.iter().map(|value| value.to_string()).collect(),
        ));
    };
    for (preamble, before, with_tail) in PREAMBLES {
        for (name, statement, password) in STATEMENTS {
            let sql = if before.is_empty() {
                statement.to_string()
            } else {
                format!("{before}\n{statement}")
            };
            if with_tail {
                add(
                    format!("{preamble}+end-{name}"),
                    format!("{sql}\n/* end */"),
                    &[password],
                );
            }
            add(format!("{preamble}-{name}"), sql, &[password]);
        }
    }
    for (name, statement, password) in STATEMENTS {
        for (id, sql) in [
            ("exec-ml", format!("/*!50706\n{statement}\n*/")),
            ("exec-mm", format!("/*M!100100\n{statement}\n*/")),
            ("exec-1l", format!("/*!50706 {statement} */")),
        ] {
            add(format!("{id}-{name}"), sql, &[password]);
        }
        // 多行块注释里的照报；整行注释掉的不认。PostgreSQL 的这种写法由通用规则认，照样报（主线如此）。
        add(
            format!("blk-ml-{name}"),
            format!("/*\n{statement}\n*/"),
            &[password],
        );
        let commented: &[&str] = if name == "pg" { &[password] } else { &[] };
        add(
            format!("neg-blk-{name}"),
            format!("/* {statement} */"),
            commented,
        );
        add(
            format!("neg-dash-{name}"),
            format!("-- {statement}"),
            commented,
        );
        // 行首的 `/*` 其实不是注释开头、后面又有行末的 `*/`。
        for (at, shape) in [
            "SELECT '\n/*it's#'\n{s}it'sx*/",
            "SELECT [a\n/* b];\n{s}\n*/",
            "SELECT q'[a\n/* it's]';\n{s}\n*/",
            "SELECT 'x\n/* y';\nSELECT q'[it's]';\n{s}\n*/",
            "SELECT 'x\n/* y';\nSELECT [it's];\n{s}\n*/",
            "HOST rm -\n/*.tmp\n{s}\n*/",
        ]
        .into_iter()
        .enumerate()
        {
            add(
                format!("shape{at}-{name}"),
                shape.replace("{s}", statement),
                &[password],
            );
        }
    }
    add(
        "exec-ml-dq".into(),
        "/*!50706\nCREATE USER app_ro IDENTIFIED BY \"Larch#418\"\n*/".into(),
        &["Larch#418"],
    );
    // 仍认不出的写法（主线同样认不出）。认得出了就从这里挪走。
    for (id, sql) in [
        (
            "k-role",
            "CREATE USER 'svc_a'@'%' IDENTIFIED BY 'Vb9#mole-41' DEFAULT ROLE app_read;",
        ),
        (
            "k-retain",
            "ALTER USER 'svc_a'@'%' IDENTIFIED BY 'Vb9#mole-42' RETAIN CURRENT PASSWORD;",
        ),
        (
            "k-failed",
            "CREATE USER 'svc_a'@'%' IDENTIFIED BY 'Vb9#mole-43' FAILED_LOGIN_ATTEMPTS 3 PASSWORD_LOCK_TIME 2;",
        ),
        (
            "k-qplugin",
            "CREATE USER 'svc_a'@'%' IDENTIFIED WITH 'mysql_native_password' BY 'Vb9#mole-44';",
        ),
        (
            "k-orrep",
            "CREATE OR REPLACE USER 'svc_a'@'%' IDENTIFIED BY 'Vb9#mole-45';",
        ),
        (
            "k-dqacct",
            "CREATE USER \"svc_a\"@\"%\" IDENTIFIED BY 'Vb9#mole-46';",
        ),
        (
            "k-second-my",
            "USE app; CREATE USER 'svc_a'@'%' IDENTIFIED BY 'Vb9#mole-47';",
        ),
        (
            "k-second-ora",
            "SET DEFINE OFF; CREATE USER app_ro IDENTIFIED BY \"Vb9#mole-48\";",
        ),
        (
            "k-nospace",
            "CREATE USER 'svc_a'@'%' IDENTIFIED BY'Vb9#mole-49';",
        ),
        (
            "k-nospace-ora",
            "CREATE USER app_ro IDENTIFIED BY\"Vb9#mole-50\";",
        ),
    ] {
        add(id.into(), sql.into(), &[]);
    }
    for (id, word) in [
        ("k-ora-wordpw", "password"),
        ("k-ora-wordex", "example"),
        ("k-ora-stars", "******"),
    ] {
        add(
            id.into(),
            format!("CREATE USER app_ro IDENTIFIED BY \"{word}\";"),
            &[word],
        );
    }
    // 不带 FOR 的 SET PASSWORD 由通用规则认，哈希现在也报成明文口令（主线如此）。
    let hash = "*7A3F19C2D5E8B4A69D0C1B2E3F4A5B6C7D8E9F01";
    add(
        "h-nofor".into(),
        format!("SET PASSWORD = '{hash}';"),
        &[hash],
    );
    add(
        "n-alterlogin".into(),
        "ALTER LOGIN app_ro WITH PASSWORD = N'Vb9#mole-51';".into(),
        &["Vb9#mole-51"],
    );
    add(
        "n-createuser".into(),
        "CREATE USER app_ro WITH PASSWORD = N'Vb9#mole-52';".into(),
        &["Vb9#mole-52"],
    );
    // 行首的 `/*` 不一定是注释：折行的路径、多行字符串里的一行。
    for (name, statement, password) in STATEMENTS {
        add(
            format!("wrapped-path-{name}"),
            format!("HOST rm -f -\n/*.tmp\n{statement}\n/* end */"),
            &[password],
        );
        add(
            format!("string-line-{name}"),
            format!("INSERT INTO t VALUES ('a\n/* b');\n{statement}\n/* end */"),
            &[password],
        );
    }
    // 注释在行中间就关掉了，后面的语句会执行。
    for (name, statement, password) in STATEMENTS {
        for (id, closer) in [("dash", "-- */"), ("hash", "# */"), ("text", "旧账号 */")] {
            add(
                format!("{id}-close-{name}"),
                format!("/*\n{closer} {statement}"),
                &[password],
            );
        }
        // `/*/` 收掉上一段注释：两条都要认。
        let old = format!("{password}9");
        add(
            format!("slash-close-{name}"),
            format!(
                "/*\n{}\n/*/\n{statement}\n--*/",
                statement.replace(password, &old)
            ),
            &[password, &old],
        );
        // 行首的 `/*` 是引号里的一行，或折行命令的下一行：后面的 `--*/` 只是行注释。
        add(
            format!("quoted-opener-{name}"),
            format!("INSERT INTO t VALUES ('a\n/* b');\n{statement}\n--*/"),
            &[password],
        );
        add(
            format!("continued-{name}"),
            format!("HOST rm -f -\n/*.tmp\n{statement}\n--*/"),
            &[password],
        );
    }
    add(
        "blk-ml-set".into(),
        "/*\nSET PASSWORD FOR app_ro = 'Vb9#mole-53';\n*/".into(),
        &["Vb9#mole-53"],
    );
    add(
        "blk-ml-many".into(),
        "/*\n-- 只读账号\nCREATE USER 'a'@'%' IDENTIFIED BY 'Vb9#mole-54';\nCREATE USER 'b'@'%' IDENTIFIED BY 'Vb9#mole-55';\n*/".into(),
        &["Vb9#mole-54", "Vb9#mole-55"],
    );
    // 同一行的第二条语句不能把第一条顶掉（第二条两边都认不出）。
    for (name, statement, password) in &STATEMENTS[..2] {
        let second = statement.replace(password, &format!("{password}9"));
        add(
            format!("same-line-{name}"),
            format!("{statement} /* x */ {second}"),
            &[password],
        );
    }
    // 语句里空白很多。Oracle 规则要求 "identified" 在口令前 2048 个字节内。
    for blanks in [70, 500, 2000] {
        let gap = " ".repeat(blanks);
        add(
            format!("gap-{blanks}"),
            format!("CREATE USER app_ro IDENTIFIED BY{gap}\"Vb9#mole-56\";"),
            &["Vb9#mole-56"],
        );
    }
    // 整个值是脚本变量或格式占位的不认；像口令的照认。
    for (at, (value, secret)) in [
        ("$(DB_PASSWORD)", false),
        ("%s%s", false),
        ("%s%d", false),
        ("$DB_PWD", false),
        ("$MYSQL_PASSWORD", false),
        ("@APP_SECRET@", false),
        ("@DB_PW_1@", false),
        ("$ummer2024", true),
        ("@Abc123@", true),
        ("$HOME_DIR", true),
        ("@VERSION@", true),
        ("$(Ab)1234", true),
        ("%s#Vb9mole", true),
    ]
    .into_iter()
    .enumerate()
    {
        let want: &[&str] = if secret { &[value] } else { &[] };
        add(
            format!("var-my-{at}"),
            format!("CREATE USER 'a'@'%' IDENTIFIED BY '{value}';"),
            want,
        );
        add(
            format!("var-set-{at}"),
            format!("SET PASSWORD FOR 'a'@'%' = '{value}';"),
            want,
        );
    }
    cases
}

fn check(layout: &str, wrap: impl Fn(&str) -> String) {
    let ruleset = ruleset();
    let mut wrong = BTreeMap::new();
    for (id, sql, want) in cases() {
        let want: BTreeSet<String> = want.into_iter().collect();
        let got = credentials(&ruleset, &wrap(&sql));
        if got != want {
            // 只报缺几个、多几个，不带值（LOG-004）。
            wrong.insert(
                id,
                (want.difference(&got).count(), got.difference(&want).count()),
            );
        }
    }
    assert!(wrong.is_empty(), "{layout}（缺，多）：{wrong:?}");
}

/// 语句前后的填充行。SQL 按 32 行一块。
fn filler(lines: usize) -> String {
    "SELECT 1;\n".repeat(lines)
}

#[test]
fn ext_008_sql_statements_survive_their_surroundings() {
    check("整块就是例子", str::to_string);
}

#[test]
fn ext_008_sql_statements_survive_at_the_block_head() {
    check("块头", |sql| format!("{sql}\n{}", filler(26)));
}

#[test]
fn ext_008_sql_statements_survive_in_the_block_middle() {
    check("块中", |sql| {
        format!("{}{sql}\n{}", filler(13), filler(13))
    });
}

#[test]
fn ext_008_sql_statements_survive_at_the_block_tail() {
    check("块尾", |sql| format!("{}{sql}", filler(26)));
}

/// 注释过滤只在 SQL 代码块里生效：别的文件里同样的写法照旧认。
#[test]
fn ext_008_sql_comment_filter_leaves_other_files_alone() {
    let ruleset = ruleset();
    let login = "# CREATE LOGIN app_ro WITH PASSWORD = 'Vb9#mole-57';\n";
    let block = "/* CREATE LOGIN app_ro WITH PASSWORD = 'Vb9#mole-58'; */\n";
    for (text, password) in [(login, "Vb9#mole-57"), (block, "Vb9#mole-58")] {
        assert!(credentials(&ruleset, text).is_empty(), "SQL 代码块里不认");
        for kind in [BlockKind::Paragraph, code("shell"), code("python")] {
            let got = extracted(&ruleset, &[InputBlock::paragraph("blk_0", text).kind(kind)]);
            assert_eq!(got, BTreeSet::from([password.to_string()]));
        }
    }
}

/// 口令被分块切开时不做注释过滤。
#[test]
fn ext_008_sql_comment_filter_skips_passwords_split_across_blocks() {
    let ruleset = ruleset();
    let head = "-- CREATE LOGIN app_ro WITH PASSWORD = 'Vb9#mo";
    let tail = "le-59';\n";
    let whole = format!("{head}{tail}");
    assert!(
        credentials(&ruleset, &whole).is_empty(),
        "整行注释，一块里不认"
    );
    let at = head.len() as u32;
    let first = InputBlock::paragraph("blk_0", head)
        .kind(code("sql"))
        .source_span(0, at);
    let second = InputBlock::paragraph("blk_1", tail)
        .kind(code("sql"))
        .source_span(at, at + tail.len() as u32);
    let got = extracted(&ruleset, &[first, second]);
    assert_eq!(got.len(), 1, "跨块的口令照认");
}
