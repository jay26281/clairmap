//! SQL 建账号、改口令语句在各种前置内容下认不认得出（EXT-008）。值全是虚构的。
//!
//! 要守的是：漏掉真口令比多报一条注释里的示例严重。引擎不判断注释：账号语句规则只认从行首开始的
//! 语句，整行注释掉的因此认不出；原有通用规则认的写法，注释里的照样报。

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

/// 语句前面同一行看着像注释开头的写法：`(名字, 语句前, 语句后)`。
const SAME_LINE: [(&str, &str, &str); 20] = [
    ("str-dash", "SELECT 'a\n-- b'; ", ""),
    ("str-hash", "SELECT 'a\n# b'; ", ""),
    ("str-blk", "SELECT 'a\n/* b'; ", " */"),
    ("str-blk2", "SELECT 'a\n/* b'; ", " /* c */"),
    ("dq-dash", "SELECT \"a\n-- b\"; ", ""),
    ("bt-dash", "SELECT `a\n-- b`; ", ""),
    ("dollar-dash", "SELECT $$a\n-- b$$; ", ""),
    ("br-dash", "SELECT [a\n-- b]; ", ""),
    ("br-hash", "SELECT [a\n# b]; ", ""),
    ("br-blk", "SELECT [a\n/* b]; ", " */"),
    ("q-dash", "SELECT q'[a\n-- b]'; ", ""),
    ("q-dash-apos", "SELECT q'[a\n-- it's]'; ", ""),
    ("q-blk-apos", "SELECT q'[a\n/* it's]'; ", " */"),
    ("tmp-table", "INSERT INTO\n#t VALUES (1); ", ""),
    ("tmp-select", "SELECT * INTO\n#work FROM t; ", ""),
    ("glued-hash", "SELECT 1 x#it's\n-- y'; ", ""),
    ("data-dash", "SELECT $$\n-- ", "\n$$;"),
    ("data-blk", "SELECT $$\n/* ", " */\n$$;"),
    ("data-dq", "SET @t = \"\n-- ", "\n\";"),
    ("data-q", "SELECT q'[\n/* ", " */\n]' FROM dual;"),
];

const LOGIN_STATEMENTS: [(&str, &str, &str); 4] = [
    (
        "mslogin",
        "CREATE LOGIN app_ro WITH PASSWORD = 'Flint#683';",
        "Flint#683",
    ),
    (
        "alterlogin",
        "ALTER LOGIN app_ro WITH PASSWORD = 'Onyx#935';",
        "Onyx#935",
    ),
    (
        "msuser",
        "CREATE USER app_ro WITH PASSWORD = 'Jade#457';",
        "Jade#457",
    ),
    (
        "pg",
        "CREATE ROLE app_ro LOGIN PASSWORD 'Birch#786';",
        "Birch#786",
    ),
];

/// 各种写法各一条与应当认出的口令；空表示一个都不认（含仍认不出的写法）。
const SYNTAX: [(&str, &str, &[&str]); 56] = [
    (
        "m01",
        r##"CREATE USER 'svc_a'@'%' IDENTIFIED BY 'Vb9#mole-01';"##,
        &[r##"Vb9#mole-01"##],
    ),
    (
        "m02",
        r##"CREATE USER svc_b IDENTIFIED BY 'Vb9#mole-02';"##,
        &[r##"Vb9#mole-02"##],
    ),
    (
        "m03",
        r##"CREATE USER IF NOT EXISTS 'svc_c'@'10.0.%' IDENTIFIED BY 'Vb9#mole-03';"##,
        &[r##"Vb9#mole-03"##],
    ),
    (
        "m04",
        r##"CREATE USER 'svc_d'@'%' IDENTIFIED WITH mysql_native_password BY 'Vb9#mole-04';"##,
        &[r##"Vb9#mole-04"##],
    ),
    (
        "m05",
        r##"ALTER USER 'svc_e'@'%' IDENTIFIED BY 'Vb9#mole-05';"##,
        &[r##"Vb9#mole-05"##],
    ),
    (
        "m06",
        r##"ALTER USER USER() IDENTIFIED BY 'Vb9#mole-06';"##,
        &[],
    ),
    (
        "m07",
        r##"ALTER USER 'svc_f'@'%' IDENTIFIED BY 'Vb9#mole-07' REPLACE 'Vb9#mole-57';"##,
        &[],
    ),
    (
        "m08",
        r##"GRANT SELECT ON app.* TO 'svc_g'@'%' IDENTIFIED BY 'Vb9#mole-08';"##,
        &[r##"Vb9#mole-08"##],
    ),
    (
        "m09",
        r##"SET PASSWORD FOR 'svc_h'@'%' = 'Vb9#mole-09';"##,
        &[r##"Vb9#mole-09"##],
    ),
    (
        "m10",
        r##"SET PASSWORD = 'Vb9#mole-10';"##,
        &[r##"Vb9#mole-10"##],
    ),
    (
        "m11",
        r##"SET PASSWORD FOR 'svc_i'@'%' = PASSWORD('Vb9#mole-11');"##,
        &[],
    ),
    (
        "m12",
        r##"SET PASSWORD = 'Vb9#mole-12' REPLACE 'Vb9#mole-62';"##,
        &[r##"Vb9#mole-12"##],
    ),
    (
        "m13",
        r##"CREATE USER 'svc_j'@'%' IDENTIFIED BY "Vb9#mole-13";"##,
        &[],
    ),
    (
        "m14",
        r##"CREATE USER 'svc_k'@'%' IDENTIFIED VIA mysql_native_password USING PASSWORD('Vb9#mole-14');"##,
        &[],
    ),
    (
        "m15",
        r##"create user 'svc_l'@'%' identified by 'Vb9#mole-15';"##,
        &[r##"Vb9#mole-15"##],
    ),
    (
        "m16",
        r##"CREATE USER 'svc_m'@'%' IDENTIFIED BY 'Vb9 mole 16';"##,
        &[r##"Vb9 mole 16"##],
    ),
    (
        "m17",
        r##"CREATE USER 'svc_n'@'%' IDENTIFIED BY 'Vb9\'mole-17';"##,
        &[r##"Vb9\'mole-17"##],
    ),
    (
        "m18",
        r##"CREATE USER 'svc_o'@'%' IDENTIFIED BY 'Vb9''mole-18';"##,
        &[r##"Vb9''mole-18"##],
    ),
    (
        "m19",
        r##"CREATE USER 'svc_p'@'%' IDENTIFIED BY 'Vb9#mole-19', 'svc_q'@'%' IDENTIFIED BY 'Vb9#mole-69';"##,
        &[r##"Vb9#mole-19"##],
    ),
    (
        "m20",
        r##"CREATE USER 'svc_r'@'%'
  IDENTIFIED BY 'Vb9#mole-20';"##,
        &[],
    ),
    (
        "m21",
        r##"CREATE USER 'svc_s'@'%' IDENTIFIED BY '/*Vb9#mole-21';"##,
        &[r##"/*Vb9#mole-21"##],
    ),
    (
        "m22",
        r##"SET PASSWORD FOR 'svc_s2'@'%' = '/*Vb9#mole-22';"##,
        &[r##"/*Vb9#mole-22"##],
    ),
    (
        "m23",
        r##"CHANGE MASTER TO MASTER_HOST='10.1.2.3', MASTER_USER='repl', MASTER_PASSWORD='Vb9#mole-23';"##,
        &[r##"Vb9#mole-23"##],
    ),
    (
        "m24",
        r##"CREATE USER 'svc_t'@'%' IDENTIFIED BY PASSWORD '*7A3F19C2D5E8B4A69D0C1B2E3F4A5B6C7D8E9F01';"##,
        &[],
    ),
    (
        "m25",
        r##"CREATE USER 'svc_u'@'%' IDENTIFIED WITH mysql_native_password AS '*7A3F19C2D5E8B4A69D0C1B2E3F4A5B6C7D8E9F01';"##,
        &[],
    ),
    (
        "m26",
        r##"CREATE USER 'svc_v'@'%' IDENTIFIED BY RANDOM PASSWORD;"##,
        &[],
    ),
    (
        "m27",
        r##"SET PASSWORD FOR 'svc_w'@'%' = '*7A3F19C2D5E8B4A69D0C1B2E3F4A5B6C7D8E9F01';"##,
        &[],
    ),
    (
        "m28",
        r##"-- CREATE USER 'old_a'@'%' IDENTIFIED BY 'Vb9#mole-28';"##,
        &[],
    ),
    (
        "m29",
        r##"# CREATE USER 'old_b'@'%' IDENTIFIED BY 'Vb9#mole-29';"##,
        &[],
    ),
    (
        "m30",
        r##"/* CREATE USER 'old_c'@'%' IDENTIFIED BY 'Vb9#mole-30'; */"##,
        &[],
    ),
    (
        "m31",
        r##"/*
CREATE USER 'old_d'@'%' IDENTIFIED BY 'Vb9#mole-31';
*/"##,
        &[r##"Vb9#mole-31"##],
    ),
    (
        "m32",
        r##"-- 上线后 app 账号口令: Vb9#mole-32"##,
        &[r##"Vb9#mole-32"##],
    ),
    (
        "o01",
        r##"CREATE USER apps1 IDENTIFIED BY "Vb9#mole-101";"##,
        &[r##"Vb9#mole-101"##],
    ),
    (
        "o02",
        r##"CREATE USER apps2 IDENTIFIED BY Vb9_mole_102;"##,
        &[],
    ),
    (
        "o03",
        r##"ALTER USER apps3 IDENTIFIED BY "Vb9#mole-103" REPLACE "Vb9#mole-153";"##,
        &[r##"Vb9#mole-103"##],
    ),
    (
        "o04",
        r##"CREATE DATABASE LINK l1 CONNECT TO remote_u IDENTIFIED BY "Vb9#mole-104" USING 'orcl';"##,
        &[],
    ),
    (
        "o05",
        r##"CREATE USER apps4
  IDENTIFIED BY "Vb9#mole-105";"##,
        &[],
    ),
    (
        "o06",
        r##"CREATE USER apps5 IDENTIFIED BY "/*Vb9#mole-106";"##,
        &[r##"/*Vb9#mole-106"##],
    ),
    (
        "o07",
        r##"ALTER USER apps6 IDENTIFIED BY VALUES 'S:8F2A19C4D7E6B5A40312F1E0D9C8B7A6';"##,
        &[],
    ),
    (
        "s01",
        r##"CREATE LOGIN app_a WITH PASSWORD = 'Vb9#mole-201';"##,
        &[r##"Vb9#mole-201"##],
    ),
    (
        "s02",
        r##"CREATE LOGIN app_b WITH PASSWORD = N'Vb9#mole-202';"##,
        &[r##"Vb9#mole-202"##],
    ),
    (
        "s03",
        r##"ALTER LOGIN app_c WITH PASSWORD = 'Vb9#mole-203' OLD_PASSWORD = 'Vb9#mole-253';"##,
        &[r##"Vb9#mole-203"##, r##"Vb9#mole-253"##],
    ),
    (
        "s04",
        r##"CREATE USER app_d WITH PASSWORD = 'Vb9#mole-204';"##,
        &[r##"Vb9#mole-204"##],
    ),
    ("s05", r##"EXEC sp_addlogin 'app_e', 'Vb9#mole-205';"##, &[]),
    (
        "s06",
        r##"CREATE CREDENTIAL c1 WITH IDENTITY = 'svc', SECRET = 'Vb9#mole-206';"##,
        &[r##"Vb9#mole-206"##],
    ),
    (
        "s07",
        r##"CREATE LOGIN app_f
  WITH PASSWORD = 'Vb9#mole-207';"##,
        &[r##"Vb9#mole-207"##],
    ),
    (
        "s08",
        r##"CREATE LOGIN app_g WITH PASSWORD = '/*Vb9#mole-208';"##,
        &[r##"/*Vb9#mole-208"##],
    ),
    (
        "s09",
        r##"CREATE LOGIN app_h WITH PASSWORD = 0x0200A1B2C3D4E5F60718293A4B5C6D7E8F90 HASHED;"##,
        &[],
    ),
    (
        "s10",
        r##"-- CREATE LOGIN old_e WITH PASSWORD = 'Vb9#mole-210';"##,
        &[r##"Vb9#mole-210"##],
    ),
    (
        "p01",
        r##"CREATE USER pg_a WITH PASSWORD 'Vb9#mole-301';"##,
        &[r##"Vb9#mole-301"##],
    ),
    (
        "p02",
        r##"CREATE ROLE pg_b LOGIN PASSWORD 'Vb9#mole-302';"##,
        &[r##"Vb9#mole-302"##],
    ),
    (
        "p03",
        r##"ALTER ROLE pg_c WITH ENCRYPTED PASSWORD 'Vb9#mole-303';"##,
        &[r##"Vb9#mole-303"##],
    ),
    (
        "p04",
        r##"ALTER ROLE pg_d PASSWORD 'md5a1b2c3d4e5f60718293a4b5c6d7e8f90';"##,
        &[r##"md5a1b2c3d4e5f60718293a4b5c6d7e8f90"##],
    ),
    (
        "p05",
        r##"ALTER ROLE pg_e PASSWORD 'SCRAM-SHA-256$4096:c2FsdHNhbHQ=$a2V5a2V5a2V5a2V5:c2VydmVyc2VydmVy';"##,
        &[r##"SCRAM-SHA-256$4096:c2FsdHNhbHQ=$a2V5a2V5a2V5a2V5:c2VydmVyc2VydmVy"##],
    ),
    (
        "x01",
        r##"CREATE USER wh_a PASSWORD = 'Vb9#mole-401';"##,
        &[r##"Vb9#mole-401"##],
    ),
    (
        "x02",
        r##"CREATE USER ch_a IDENTIFIED WITH plaintext_password BY 'Vb9#mole-402';"##,
        &[r##"Vb9#mole-402"##],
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
        add(
            format!("blk-ml-{name}"),
            format!("/*\n{statement}\n*/"),
            &[password],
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
    // 语句前面同一行是注释的开头，可这个开头有时不是注释。这几种写法由通用规则认，都要认得出。
    for (shape, before, after) in SAME_LINE {
        for (name, statement, password) in LOGIN_STATEMENTS {
            add(
                format!("{shape}-{name}"),
                format!("{before}{statement}{after}"),
                &[password],
            );
        }
    }
    for (id, sql, want) in SYNTAX {
        add(format!("syntax-{id}"), sql.into(), want);
    }
    // 长得像哈希的口令：语法上没说是哈希的照认。
    let like = "*7A3F19C2D5E8B4A69D0C1B2E3F4A5B6C7D8E9F01";
    let hex = "0x0200A1B2C3D4E5F60718293A4B5C6D7E8F90";
    for (id, sql, value) in [
        ("my", "CREATE USER 'a'@'%' IDENTIFIED BY '{v}';", like),
        ("ora", r#"CREATE USER app_ro IDENTIFIED BY "{v}";"#, like),
        ("set", "SET PASSWORD = '{v}';", like),
        ("ms-star", "CREATE LOGIN a WITH PASSWORD = '{v}';", like),
        ("ms-hex", "CREATE LOGIN a WITH PASSWORD = '{v}';", hex),
        ("ms-hexn", "CREATE LOGIN a WITH PASSWORD = N'{v}';", hex),
        (
            "ms-word",
            "CREATE LOGIN a WITH PASSWORD = '{v}';",
            "0x0200A1B2C3D4E5F60718293A4B5C6D7E8F90 HASHED",
        ),
        ("pg", "CREATE ROLE a LOGIN PASSWORD '{v}';", like),
    ] {
        add(
            format!("hash-like-{id}"),
            sql.replace("{v}", value),
            &[value],
        );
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

/// `--`、`#`、同一行 `/*` 起头的行里，账号语句规则靠行首锚点认不出；原有通用规则认的两种写法
/// 照样报（主线如此）。多行注释里单独一行的语句都认。
#[test]
fn ext_008_sql_commented_account_statements() {
    const STATEMENTS: [(&str, &str, &str, bool); 8] = [
        (
            "ora",
            r#"CREATE USER app_ro IDENTIFIED BY "Slate#731";"#,
            "Slate#731",
            false,
        ),
        (
            "my",
            "CREATE USER 'app_ro'@'%' IDENTIFIED BY 'Cedar#329';",
            "Cedar#329",
            false,
        ),
        (
            "alt",
            "ALTER USER 'app_ro'@'%' IDENTIFIED BY 'Larch#641';",
            "Larch#641",
            false,
        ),
        (
            "grant",
            "GRANT SELECT ON app.* TO 'app_ro'@'%' IDENTIFIED BY 'Hazel#918';",
            "Hazel#918",
            false,
        ),
        (
            "setpw",
            "SET PASSWORD FOR 'app_ro'@'%' = 'Maple#264';",
            "Maple#264",
            false,
        ),
        (
            "msn",
            "ALTER LOGIN app_ro WITH PASSWORD = N'Heron#552';",
            "Heron#552",
            false,
        ),
        (
            "ms",
            "CREATE LOGIN app_ro WITH PASSWORD = 'Flint#683';",
            "Flint#683",
            true,
        ),
        (
            "pg",
            "CREATE ROLE app_ro LOGIN PASSWORD 'Birch#786';",
            "Birch#786",
            true,
        ),
    ];
    let ruleset = ruleset();
    for (name, statement, password, generic) in STATEMENTS {
        let reported = BTreeSet::from([password.to_string()]);
        let line = if generic {
            reported.clone()
        } else {
            BTreeSet::new()
        };
        for (form, sql) in [
            ("dash", format!("-- {statement}")),
            ("hash", format!("# {statement}")),
            ("block", format!("/* {statement} */")),
            ("tail", format!("SELECT 1; -- {statement}")),
        ] {
            assert!(credentials(&ruleset, &sql) == line, "{form}-{name}");
        }
        for (form, sql) in [
            ("multi", format!("/*\n{statement}\n*/")),
            ("cross", format!("/*\n{}{statement}\n*/", filler(40))),
            ("mid", format!("SELECT 1; /*\n{statement}\n*/")),
            ("open", format!("/*\n{statement}")),
            ("after", format!("/*\n{statement}\n*/ SELECT 1;")),
            ("nested", format!("/* 见 /data/* 目录\n{statement}\n*/")),
            ("hint", format!("/*+\n{statement}\n*/")),
        ] {
            assert!(credentials(&ruleset, &sql) == reported, "{form}-{name}");
        }
    }
}

/// 哈希的判断只在 SQL 代码块里做：别的文件里同样的写法照旧认。
#[test]
fn ext_008_sql_hash_filter_leaves_other_files_alone() {
    let ruleset = ruleset();
    let hash = "*7A3F19C2D5E8B4A69D0C1B2E3F4A5B6C7D8E9F01";
    let text = leak(&format!(
        "ALTER USER 'a'@'%' IDENTIFIED BY PASSWORD '{hash}';\n"
    ));
    assert!(
        credentials(&ruleset, text).is_empty(),
        "SQL 代码块里不当口令"
    );
    for kind in [BlockKind::Paragraph, code("shell"), code("python")] {
        let got = extracted(&ruleset, &[InputBlock::paragraph("blk_0", text).kind(kind)]);
        assert_eq!(got, BTreeSet::from([hash.to_string()]));
    }
}
