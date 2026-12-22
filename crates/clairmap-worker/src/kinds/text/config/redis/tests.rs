use super::{MAX_INPUT_BYTES, TextEncoding, matches_input};
use crate::kinds::text::config::ConfigFormat;
use crate::kinds::text::dispatch::{Decision, choose};
use crate::kinds::text::tests::{run_fake_full, task_for};
use clairmap_contracts::ir::BlockKind;

fn chosen(input: &[u8], hint: Option<&str>) -> (String, Option<ConfigFormat>) {
    let prefix = &input[..input.len().min(MAX_INPUT_BYTES)];
    let Decision::Parse {
        detected, format, ..
    } = choose(prefix, hint, input.len() as u64)
    else {
        panic!("文本应交给解析器");
    };
    (detected, format)
}

fn assert_text(input: &str) {
    assert_eq!(
        chosen(input.as_bytes(), Some("conf")),
        ("text".into(), None)
    );
}

macro_rules! plain_cases {
    ($($name:ident: $input:expr),+ $(,)?) => {$(
        #[test]
        fn $name() {
            assert_text($input);
        }
    )+};
}

const OPTION_MATRIX: &str =
    "# Option support matrix (documentation only)\nrequirepass optional\nmasterauth optional\n";

plain_cases! {
    prs_002_option_matrix: &format!("{OPTION_MATRIX}rename-command not supported\n"),
    prs_002_rename_punctuation: &format!("{OPTION_MATRIX}rename-command --- unsupported\n"),
    prs_002_rename_explanation: &format!("{OPTION_MATRIX}rename-command not currently supported\n"),
    prs_002_replica_ellipsis: "requirepass optional\nmaxmemory 100mb\nreplicaof ... 6379\n",
    prs_002_memory_unit_overflow: "requirepass optional\nmaxmemory 18446744073709551615gb\nappendonly yes\n",
    prs_002_memory_digits_overflow: "requirepass optional\nmaxmemory 18446744073709551616gb\nappendonly yes\n",
    prs_002_only_generic_options: "requirepass fabricated\r\nport 6350\rsave 90 1\nlogfile \"\"\ndir /tmp\rbind 127.0.0.1\ndaemonize no\n",
    prs_002_replica_bad_port: "requirepass fabricated\r\nappendonly no\nmaxmemory 5mb\rreplicaof example.invalid 65536\r",
    prs_002_binding_bad_address: "requirepass fabricated\r\nappendonly no\nmaxmemory 5mb\rbind 300.0.0.1\r",
    prs_002_unclosed_quote: "requirepass \"not closed\nappendonly yes\nmaxmemory 100mb\n",
    prs_002_extra_password_argument: "requirepass \"sample\" another\nappendonly yes\nmaxmemory 100mb\n",
    prs_002_empty_password: "requirepass \"\"\nappendonly yes\nmaxmemory 100mb\n",
    prs_002_deprecated_option_matrix: &format!("{OPTION_MATRIX}rename-command is deprecated\n"),
    prs_002_unknown_directive: "requirepass fabricated\none_unknown yes\r\nmaxmemory 100mb\nappendonly yes\n",
    prs_002_requirepass_and_port: "requirepass fabricated\nport 6379\n",
    prs_002_acl_user: "user audit on nopass ~* +@read\nrequirepass fabricated\nrdbcompression yes\n",
    prs_002_only_generic_new_options: "requirepass fabricated\ninclude local.conf\ntimeout 60\nloglevel warning\npidfile run.pid\n",
    prs_002_unknown_after_sniff_lines: &format!(
        "requirepass fabricated\nmaxmemory 100mb\n{}not_a_directive here\n",
        "# 注释\r\n".repeat(240)
    ),
    prs_002_unclosed_rename: "requirepass fabricated\nmaxmemory 100mb\nrename-command DEL \"unterminated\n",
    prs_002_redis_explained_acl_file: "# Feature support matrix (documentation only)\nrequirepass disabled\naclfile disabled\n",
    prs_002_redis_explained_cluster_file: "# Field descriptions\nrequirepass \"Password for login\"\ncluster-config-file \"Name of the cluster configuration file\"\n",
    prs_002_redis_invalid_event_flags: "# Compatibility report\nrequirepass unavailable\nnotify-keyspace-events on\n",
}

#[test]
fn prs_002_redis_full_input_and_size_bounds() {
    let prefix = "requirepass sample:value==\nmaxmemory 0\n";
    for (size, redis) in [
        (65_536, true),
        (65_537, true),
        (MAX_INPUT_BYTES, true),
        (MAX_INPUT_BYTES + 1, false),
    ] {
        let mut data = prefix.as_bytes().to_vec();
        let comment = "# 配置\n".as_bytes();
        while data.len() + comment.len() <= size {
            data.extend_from_slice(comment);
        }
        if data.len() < size {
            data.push(b'#');
            data.resize(size, b' ');
        }
        let time = std::time::Instant::now();
        assert_eq!(
            matches_input(&data, TextEncoding::Utf8, data.len() as u64),
            redis
        );
        if size == MAX_INPUT_BYTES {
            eprintln!("1 MiB Redis 整份核对耗时 {:?}", time.elapsed());
            assert!(!matches_input(
                &data[..size - 1],
                TextEncoding::Utf8,
                size as u64
            ));
        }
        let expected = if redis {
            ("ini".into(), Some(ConfigFormat::Redis))
        } else {
            ("text".into(), None)
        };
        assert_eq!(chosen(&data, Some("conf")), expected, "{size} 字节");
    }
}

#[test]
fn prs_002_redis_is_only_considered_for_conf() {
    for hint in [None, Some("txt"), Some("cfg"), Some("cnf")] {
        assert_eq!(
            chosen(b"requirepass demo\nmaxmemory 0\n", hint),
            ("text".into(), None)
        );
    }
}

fn assert_slices(input: &[u8], text: &str, indices: &[u32]) {
    assert_eq!(
        chosen(input, Some("conf")),
        ("ini".into(), Some(ConfigFormat::Redis))
    );
    let result = run_fake_full(input, &task_for(input, Some("conf")), 5);
    assert_eq!(result.head.unwrap().format.detected, "ini");
    assert!(result.done.quality.is_empty());
    assert_eq!(result.blocks.len(), indices.len());
    for (block, line) in result.blocks.iter().zip(indices) {
        let span = block.locator.source_span.as_ref().unwrap();
        assert!(text.get(span.start as usize..span.end as usize) == Some(block.text.as_str()));
        assert_eq!(block.locator.line_start, Some(*line));
    }
}

#[test]
fn ing_010_redis_utf16_bom_and_mixed_newlines() {
    let text = "#   示例😀\r\n  requirepass\t \"示例😀:\\\"abc==\"\r\nmasterauth\tfoo:bar==\rappendonly no\nrename-command CONFIG \"\"";
    let le: Vec<u8> = [0xff, 0xfe]
        .into_iter()
        .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    let be: Vec<u8> = [0xfe, 0xff]
        .into_iter()
        .chain(text.encode_utf16().flat_map(u16::to_be_bytes))
        .collect();
    for input in [&le, &be] {
        assert_slices(input, text, &[1, 2, 3, 4, 5]);
    }
}

#[test]
fn prs_002_redis_cr_and_crlf() {
    for text in [
        "requirepass demo:value==\rmaxmemory 0\rappendonly yes\r",
        "requirepass demo:value==\rmaxmemory 0\r\nappendonly yes\r",
    ] {
        assert_slices(text.as_bytes(), text, &[1, 2, 3]);
    }
}

#[test]
fn prs_002_redis_password_trim_and_equals() {
    let text = "requirepass\t\u{a0}fictional:value==\u{a0}\nappendonly yes\nmaxmemory 100mb\n";
    assert_slices(text.as_bytes(), text, &[1, 2, 3]);
    let result = run_fake_full(text.as_bytes(), &task_for(text.as_bytes(), Some("conf")), 5);
    let value = &result.blocks[0];
    assert!(matches!(&value.kind, BlockKind::KeyValue { key } if key == "requirepass"));
    assert!(value.text == "fictional:value==");
    let span = value.locator.source_span.as_ref().unwrap();
    assert_eq!((span.start, span.end), (14, 31));
}

#[test]
fn prs_005_redis_include_with_double_equals_keeps_values() {
    let text = "requirepass\tfake1==\nmasterauth\tfake2==\nappendonly\tyes\ninclude\tmore.conf\n";
    assert_slices(text.as_bytes(), text, &[1, 2, 3, 4]);
    let result = run_fake_full(text.as_bytes(), &task_for(text.as_bytes(), Some("conf")), 5);
    assert!(result.refs.is_empty());
}

#[test]
fn prs_002_redis_typed_arguments_and_cross_version_aliases() {
    let valid = [
        "replicaof cache-01.example.invalid. 6379",
        "replicaof example.invalid 0",
        "slaveof no one",
        "loadmodule ./demo.so MODE \"test mode\"",
        "bind * -::1",
        "bind * -::*",
        "bind \"\"",
        "client-output-buffer-limit normal 0 0 0 replica 16mb 8mb 30",
        "client-output-buffer-limit \"normal 0 0 0\"",
        "include \"config files/*.conf\"",
        "maxmemory 1073741824",
        "maxmemory-clients 5%",
        "save 900 1 300 100",
        "save \"900 1 300 10\"",
        "tls-auth-clients optional",
        "tls-protocols \"TLSv1.2 TLSv1.3\"",
        "tls-ca-cert-file ca/example.pem",
        "list-max-ziplist-size -2",
        "cluster-slave-validity-factor 7",
        "slave-read-only yes",
        "unixsocketperm 770",
        "server-cpulist 0-7:2,11",
        "oom-score-adj-values 0 200 800",
        "notify-keyspace-events AKEg$lshzxetmdn",
    ];
    let invalid = [
        "replicaof cache..example.invalid 6379",
        "tls-auth-clients required",
        "tls-protocols \"TLSv1.2 unknown\"",
        "loadmodule ./demo.so MODE \"test mode",
        "maxmemory 1.5gb",
        "maxmemory-clients 101%",
        "save 1 2 3",
        "include extra.conf further.conf",
        "cluster-announce-port 65536",
        "client-output-buffer-limit other 0 0 0",
        "client-output-buffer-limit normal 0 0",
        "tcp-backlog 2147483648",
        "unixsocketperm 790",
        "notify-keyspace-events KEon",
    ];
    let base = "requirepass fabricated\nrdbcompression yes\n";
    for line in valid {
        let input = format!("{base}{line}\n");
        assert_eq!(
            chosen(input.as_bytes(), Some("conf")).1,
            Some(ConfigFormat::Redis),
            "{line}"
        );
    }
    for line in invalid {
        let input = format!("{base}{line}\n");
        assert_eq!(chosen(input.as_bytes(), Some("conf")).1, None, "{line}");
    }
}

#[test]
fn prs_002_redis_defers_to_explicit_assignments() {
    for (text, detected, format) in [
        (
            "# Settings\nrequirepass =\naclfile =\n",
            "ini",
            ConfigFormat::Ini,
        ),
        (
            "requirepass =changeme\naclfile =disabled\n",
            "ini",
            ConfigFormat::Ini,
        ),
        (
            "requirepass: changeme\naclfile: disabled\n",
            "yaml",
            ConfigFormat::Yaml,
        ),
        ("requirepass :\naclfile :\n", "yaml", ConfigFormat::Yaml),
        (
            "[cache]\nrequirepass : changeme\naclfile : disabled\n",
            "ini",
            ConfigFormat::Ini,
        ),
    ] {
        assert_eq!(
            chosen(text.as_bytes(), Some("conf")),
            (detected.into(), Some(format))
        );
    }
    for text in [
        "requirepass sample:value==\nbind ::1\nappendonly yes\n",
        "requirepass \"=sample:value==\"\nbind ::1\nappendonly yes\n",
        "requirepass :sample=value==\nbind ::1\nappendonly yes\n",
    ] {
        assert_eq!(
            chosen(text.as_bytes(), Some("conf")).1,
            Some(ConfigFormat::Redis)
        );
    }
}

#[test]
fn prs_002_redis_requires_context_for_generic_settings() {
    for directive in [
        "bind 127.0.0.1",
        "daemonize yes",
        "daemonize no",
        "dir /var/example",
        "save 900 1",
        "loglevel warning",
        "supervised systemd",
        "aclfile local.acl",
        "dbfilename dump.rdb",
        "cluster-announce-hostname node.example.invalid",
        "bind-source-addr \"\"",
    ] {
        assert_text(&format!("requirepass fabricated\n{directive}\n"));
    }
    for directive in ["aclfile /etc/cache.acl", "cluster-config-file ./nodes.conf"] {
        let text = format!("requirepass fabricated\n{directive}\n");
        assert_eq!(
            chosen(text.as_bytes(), Some("conf")).1,
            Some(ConfigFormat::Redis)
        );
    }
    for directive in [
        "bind * -::*\nport 6379\ndaemonize yes\n",
        "bind \"\"\nport 6379\ndaemonize yes\n",
        "bind localhost\nport 6379\ndaemonize yes\n",
        "bind 127.0.0.1\nport 0\ndaemonize yes\n",
        "bind 127.0.0.1\nport 6379\ndaemonize yes\ndaemonize no\n",
    ] {
        assert_text(&format!("requirepass fabricated\n{directive}"));
    }
}

#[test]
fn prs_002_redis_rewrite_empty_percentiles_remain_valid_without_evidence() {
    let input = "requirepass foobared\nlatency-tracking-info-percentiles \"\"\n";
    assert_text(input);
    let with_evidence = format!("{input}appendonly yes\n");
    assert_eq!(
        chosen(with_evidence.as_bytes(), Some("conf")).1,
        Some(ConfigFormat::Redis)
    );
}

#[test]
fn prs_002_redis_blank_comments_do_not_consume_blocks() {
    let input = b"#   \r\n#\rrequirepass synthetic\nappendonly yes\n";
    let mut task = task_for(input, Some("conf"));
    task.limits.max_blocks = 1;
    let run = run_fake_full(input, &task, 5);
    assert_eq!(run.blocks.len(), 1);
    let block = &run.blocks[0];
    assert!(matches!(&block.kind, BlockKind::KeyValue { key } if key == "requirepass"));
    assert_eq!(block.locator.line_start, Some(3));

    let text = "# \r\n##\r#!\nrequirepass synthetic\nappendonly yes\n";
    assert_slices(text.as_bytes(), text, &[2, 3, 4, 5]);
    let run = run_fake_full(text.as_bytes(), &task_for(text.as_bytes(), Some("conf")), 5);
    assert_eq!(run.blocks[0].text, "#");
    assert_eq!(run.blocks[1].text, "!");
}

#[test]
fn prs_002_redis_legacy_typed_directives_supply_evidence() {
    for (valid, invalid) in [
        (
            "list-max-ziplist-entries 384",
            "list-max-ziplist-entries -1",
        ),
        (
            "list-max-ziplist-value 1kb",
            "list-max-ziplist-value 18446744073709551615gb",
        ),
        (
            "lua-replicate-commands no",
            "lua-replicate-commands optional",
        ),
    ] {
        let input = format!("requirepass fabricated\n{valid}\n");
        assert_eq!(
            chosen(input.as_bytes(), Some("conf")).1,
            Some(ConfigFormat::Redis),
            "{valid}"
        );
        // 已有独立佐证，仍须核对旧指令的参数形状。
        assert_text(&format!(
            "requirepass fabricated\nrdbcompression yes\n{invalid}\n"
        ));
    }
}
