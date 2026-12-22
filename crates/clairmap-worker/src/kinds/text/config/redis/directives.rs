//! Redis 3.x、5.x、6.x、7.x 的指令名与参数形状。
//! 通用指令和不具备类型的参数只参与逐行核对。

use std::net::IpAddr;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    Password,
    Evidence,
    Other,
}

#[derive(Clone, Copy)]
enum Shape {
    YesNo,
    Choice(&'static [&'static str]),
    Options(&'static [&'static str]),
    QuotedOptions(&'static [&'static str]),
    Port,
    Integer(i64, i64),
    NonnegativeInt,
    PositiveInt,
    NonnegativeLong,
    Size(u64, u64),
    Token,
    TokenOrEmpty,
    Path,
    PathOrEmpty,
    Filename,
    HostOrEmpty,
    IpOrEmpty,
    Bindings,
    HostPort,
    ClientMemory,
    LoadModule,
    Rename,
    Save,
    BufferLimits,
    OctalPermissions,
    Numbers(usize, i64, i64),
    CpuList,
    Percentiles,
    KeyspaceEvents,
}

const I32_MAX: i64 = i32::MAX as i64;
const I32_MIN: i64 = i32::MIN as i64;
const U32_MAX: i64 = u32::MAX as i64;
const I64_MAX_U: u64 = i64::MAX as u64;
const MAXMEMORY_POLICIES: &[&str] = &[
    "volatile-lru",
    "allkeys-lru",
    "volatile-lfu",
    "allkeys-lfu",
    "volatile-random",
    "allkeys-random",
    "volatile-ttl",
    "noeviction",
];
const SYSLOG_FACILITIES: &[&str] = &[
    "user", "local0", "local1", "local2", "local3", "local4", "local5", "local6", "local7",
];

use Role::*;
use Shape::*;

// 按指令名的字节序排列，供二分查找。
const DIRECTIVES: &[(&str, Shape, Role)] = &[
    (
        "acl-pubsub-default",
        Choice(&["allchannels", "resetchannels"]),
        Evidence,
    ),
    ("aclfile", PathOrEmpty, Evidence),
    ("acllog-max-len", NonnegativeLong, Evidence),
    ("active-defrag-cycle-max", Integer(1, 99), Evidence),
    ("active-defrag-cycle-min", Integer(1, 99), Evidence),
    ("active-defrag-ignore-bytes", Size(1, I64_MAX_U), Evidence),
    (
        "active-defrag-max-scan-fields",
        Integer(1, i64::MAX),
        Evidence,
    ),
    ("active-defrag-threshold-lower", Integer(0, 1000), Evidence),
    ("active-defrag-threshold-upper", Integer(0, 1000), Evidence),
    ("active-expire-effort", Integer(1, 10), Evidence),
    ("activedefrag", YesNo, Evidence),
    ("activerehashing", YesNo, Evidence),
    ("always-show-logo", YesNo, Other),
    ("aof-load-truncated", YesNo, Evidence),
    ("aof-rewrite-cpulist", CpuList, Other),
    ("aof-rewrite-incremental-fsync", YesNo, Evidence),
    ("aof-timestamp-enabled", YesNo, Evidence),
    ("aof-use-rdb-preamble", YesNo, Evidence),
    ("aof_rewrite_cpulist", CpuList, Other),
    ("appenddirname", Filename, Other),
    ("appendfilename", Filename, Other),
    (
        "appendfsync",
        Choice(&["always", "everysec", "no"]),
        Evidence,
    ),
    ("appendonly", YesNo, Evidence),
    ("auto-aof-rewrite-min-size", Size(0, I64_MAX_U), Evidence),
    ("auto-aof-rewrite-percentage", NonnegativeInt, Evidence),
    ("bgsave-cpulist", CpuList, Other),
    ("bgsave_cpulist", CpuList, Other),
    ("bind", Bindings, Other),
    ("bind-source-addr", IpOrEmpty, Evidence),
    ("bio-cpulist", CpuList, Other),
    ("bio_cpulist", CpuList, Other),
    ("busy-reply-threshold", NonnegativeLong, Evidence),
    ("client-output-buffer-limit", BufferLimits, Evidence),
    (
        "client-query-buffer-limit",
        Size(1024 * 1024, I64_MAX_U),
        Evidence,
    ),
    ("cluster-allow-pubsubshard-when-down", YesNo, Evidence),
    ("cluster-allow-reads-when-down", YesNo, Evidence),
    ("cluster-allow-replica-migration", YesNo, Evidence),
    ("cluster-announce-bus-port", Port, Evidence),
    ("cluster-announce-hostname", HostOrEmpty, Other),
    ("cluster-announce-human-nodename", TokenOrEmpty, Other),
    ("cluster-announce-ip", IpOrEmpty, Evidence),
    ("cluster-announce-port", Port, Evidence),
    ("cluster-announce-tls-port", Port, Evidence),
    ("cluster-config-file", PathOrEmpty, Evidence),
    ("cluster-enabled", YesNo, Evidence),
    ("cluster-link-sendbuf-limit", Size(0, u64::MAX), Evidence),
    ("cluster-migration-barrier", NonnegativeInt, Evidence),
    ("cluster-node-timeout", NonnegativeLong, Evidence),
    ("cluster-port", Port, Evidence),
    (
        "cluster-preferred-endpoint-type",
        Choice(&["ip", "hostname", "unknown-endpoint"]),
        Evidence,
    ),
    ("cluster-replica-no-failover", YesNo, Evidence),
    ("cluster-replica-validity-factor", NonnegativeInt, Evidence),
    ("cluster-require-full-coverage", YesNo, Evidence),
    ("cluster-slave-no-failover", YesNo, Evidence),
    ("cluster-slave-validity-factor", NonnegativeInt, Evidence),
    ("crash-log-enabled", YesNo, Evidence),
    ("crash-memcheck-enabled", YesNo, Evidence),
    ("daemonize", YesNo, Other),
    ("databases", PositiveInt, Evidence),
    ("dbfilename", Filename, Other),
    ("dir", Path, Other),
    ("disable-thp", YesNo, Other),
    ("dynamic-hz", YesNo, Evidence),
    (
        "enable-debug-command",
        Choice(&["no", "yes", "local"]),
        Evidence,
    ),
    (
        "enable-module-command",
        Choice(&["no", "yes", "local"]),
        Evidence,
    ),
    (
        "enable-protected-configs",
        Choice(&["no", "yes", "local"]),
        Evidence,
    ),
    ("gopher-enabled", YesNo, Evidence),
    ("hash-max-listpack-entries", NonnegativeLong, Evidence),
    ("hash-max-listpack-value", Size(0, I64_MAX_U), Evidence),
    ("hash-max-ziplist-entries", NonnegativeLong, Evidence),
    ("hash-max-ziplist-value", Size(0, I64_MAX_U), Evidence),
    ("hide-user-data-from-log", YesNo, Evidence),
    ("hll-sparse-max-bytes", Size(0, I64_MAX_U), Evidence),
    ("hz", NonnegativeInt, Other),
    ("ignore-warnings", TokenOrEmpty, Other),
    ("include", Path, Other),
    ("io-threads", Integer(1, 128), Evidence),
    ("io-threads-do-reads", YesNo, Evidence),
    ("jemalloc-bg-thread", YesNo, Other),
    ("latency-monitor-threshold", NonnegativeLong, Evidence),
    ("latency-tracking", YesNo, Evidence),
    ("latency-tracking-info-percentiles", Percentiles, Evidence),
    ("lazyfree-lazy-eviction", YesNo, Evidence),
    ("lazyfree-lazy-expire", YesNo, Evidence),
    ("lazyfree-lazy-server-del", YesNo, Evidence),
    ("lazyfree-lazy-user-del", YesNo, Evidence),
    ("lazyfree-lazy-user-flush", YesNo, Evidence),
    ("lfu-decay-time", NonnegativeInt, Evidence),
    ("lfu-log-factor", NonnegativeInt, Evidence),
    ("list-compress-depth", NonnegativeInt, Evidence),
    (
        "list-max-listpack-size",
        Integer(I32_MIN, I32_MAX),
        Evidence,
    ),
    // Redis 3.0 的两项阈值可带单位，3.2 改为有符号的 size。
    ("list-max-ziplist-entries", Size(0, I64_MAX_U), Evidence),
    ("list-max-ziplist-size", Integer(I32_MIN, I32_MAX), Evidence),
    ("list-max-ziplist-value", Size(0, I64_MAX_U), Evidence),
    ("loadmodule", LoadModule, Other),
    ("locale-collate", TokenOrEmpty, Other),
    ("logfile", PathOrEmpty, Other),
    (
        "loglevel",
        Choice(&["debug", "verbose", "notice", "warning", "nothing"]),
        Other,
    ),
    ("lua-replicate-commands", YesNo, Evidence),
    ("lua-time-limit", NonnegativeLong, Evidence),
    ("masterauth", Token, Password),
    ("masteruser", TokenOrEmpty, Other),
    ("max-new-connections-per-cycle", Integer(1, 1000), Evidence),
    (
        "max-new-tls-connections-per-cycle",
        Integer(1, 1000),
        Evidence,
    ),
    ("maxclients", Integer(1, U32_MAX), Other),
    ("maxmemory", Size(0, u64::MAX), Evidence),
    ("maxmemory-clients", ClientMemory, Evidence),
    ("maxmemory-eviction-tenacity", Integer(0, 100), Evidence),
    ("maxmemory-policy", Choice(MAXMEMORY_POLICIES), Evidence),
    ("maxmemory-samples", PositiveInt, Evidence),
    ("min-replicas-max-lag", NonnegativeInt, Evidence),
    ("min-replicas-to-write", NonnegativeInt, Evidence),
    ("min-slaves-max-lag", NonnegativeInt, Evidence),
    ("min-slaves-to-write", NonnegativeInt, Evidence),
    ("no-appendfsync-on-rewrite", YesNo, Evidence),
    ("notify-keyspace-events", KeyspaceEvents, Evidence),
    (
        "oom-score-adj",
        Choice(&["no", "yes", "relative", "absolute"]),
        Other,
    ),
    ("oom-score-adj-values", Numbers(3, -2000, 2000), Other),
    ("pidfile", PathOrEmpty, Other),
    ("port", Port, Other),
    ("proc-title-template", TokenOrEmpty, Other),
    (
        "propagation-error-behavior",
        Choice(&["ignore", "panic", "panic-on-replicas"]),
        Evidence,
    ),
    ("protected-mode", YesNo, Evidence),
    ("proto-max-bulk-len", Size(1024 * 1024, I64_MAX_U), Evidence),
    ("rdb-del-sync-files", YesNo, Evidence),
    ("rdb-save-incremental-fsync", YesNo, Evidence),
    ("rdbchecksum", YesNo, Evidence),
    ("rdbcompression", YesNo, Evidence),
    ("rename-command", Rename, Other),
    ("repl-backlog-size", Size(1, I64_MAX_U), Evidence),
    ("repl-backlog-ttl", NonnegativeLong, Evidence),
    ("repl-disable-tcp-nodelay", YesNo, Evidence),
    (
        "repl-diskless-load",
        Choice(&["disabled", "on-empty-db", "swapdb"]),
        Evidence,
    ),
    ("repl-diskless-sync", YesNo, Evidence),
    ("repl-diskless-sync-delay", NonnegativeInt, Evidence),
    ("repl-diskless-sync-max-replicas", NonnegativeInt, Evidence),
    ("repl-ping-replica-period", PositiveInt, Evidence),
    ("repl-ping-slave-period", PositiveInt, Evidence),
    ("repl-timeout", PositiveInt, Evidence),
    ("replica-announce-ip", IpOrEmpty, Evidence),
    ("replica-announce-port", Port, Evidence),
    ("replica-announced", YesNo, Evidence),
    ("replica-ignore-disk-write-errors", YesNo, Evidence),
    ("replica-ignore-maxmemory", YesNo, Evidence),
    ("replica-lazy-flush", YesNo, Evidence),
    ("replica-priority", NonnegativeInt, Evidence),
    ("replica-read-only", YesNo, Evidence),
    ("replica-serve-stale-data", YesNo, Evidence),
    ("replicaof", HostPort, Evidence),
    ("requirepass", Token, Password),
    (
        "sanitize-dump-payload",
        Choice(&["no", "yes", "clients"]),
        Evidence,
    ),
    ("save", Save, Other),
    ("server-cpulist", CpuList, Other),
    ("server_cpulist", CpuList, Other),
    ("set-max-intset-entries", NonnegativeLong, Evidence),
    ("set-max-listpack-entries", NonnegativeLong, Evidence),
    ("set-max-listpack-value", NonnegativeLong, Evidence),
    ("set-proc-title", YesNo, Other),
    (
        "shutdown-on-sigint",
        Options(&["default", "save", "nosave", "now", "force"]),
        Evidence,
    ),
    (
        "shutdown-on-sigterm",
        Options(&["default", "save", "nosave", "now", "force"]),
        Evidence,
    ),
    ("shutdown-timeout", NonnegativeInt, Other),
    ("slave-announce-ip", IpOrEmpty, Evidence),
    ("slave-announce-port", Port, Evidence),
    ("slave-ignore-maxmemory", YesNo, Evidence),
    ("slave-lazy-flush", YesNo, Evidence),
    ("slave-priority", NonnegativeInt, Evidence),
    ("slave-read-only", YesNo, Evidence),
    ("slave-serve-stale-data", YesNo, Evidence),
    ("slaveof", HostPort, Evidence),
    ("slowlog-log-slower-than", Integer(-1, i64::MAX), Evidence),
    ("slowlog-max-len", NonnegativeLong, Evidence),
    ("socket-mark-id", Integer(0, U32_MAX), Other),
    ("stop-writes-on-bgsave-error", YesNo, Evidence),
    ("stream-node-max-bytes", Size(0, I64_MAX_U), Evidence),
    ("stream-node-max-entries", NonnegativeLong, Evidence),
    (
        "supervised",
        Choice(&["upstart", "systemd", "auto", "no"]),
        Other,
    ),
    ("syslog-enabled", YesNo, Other),
    ("syslog-facility", Choice(SYSLOG_FACILITIES), Other),
    ("syslog-ident", TokenOrEmpty, Other),
    ("tcp-backlog", NonnegativeInt, Other),
    ("tcp-keepalive", NonnegativeInt, Other),
    ("timeout", NonnegativeInt, Other),
    (
        "tls-auth-clients",
        Choice(&["no", "yes", "optional"]),
        Other,
    ),
    ("tls-ca-cert-dir", PathOrEmpty, Other),
    ("tls-ca-cert-file", PathOrEmpty, Other),
    ("tls-cert-file", PathOrEmpty, Other),
    ("tls-ciphers", TokenOrEmpty, Other),
    ("tls-ciphersuites", TokenOrEmpty, Other),
    ("tls-client-cert-file", PathOrEmpty, Other),
    ("tls-client-key-file", PathOrEmpty, Other),
    ("tls-client-key-file-pass", TokenOrEmpty, Other),
    ("tls-cluster", YesNo, Evidence),
    ("tls-dh-params-file", PathOrEmpty, Other),
    ("tls-key-file", PathOrEmpty, Other),
    ("tls-key-file-pass", TokenOrEmpty, Other),
    ("tls-port", Port, Other),
    ("tls-prefer-server-ciphers", YesNo, Other),
    (
        "tls-protocols",
        QuotedOptions(&["TLSv1", "TLSv1.1", "TLSv1.2", "TLSv1.3"]),
        Other,
    ),
    ("tls-replication", YesNo, Evidence),
    ("tls-session-cache-size", NonnegativeInt, Other),
    ("tls-session-cache-timeout", NonnegativeInt, Other),
    ("tls-session-caching", YesNo, Other),
    ("tracking-table-max-keys", NonnegativeLong, Evidence),
    ("unixsocket", PathOrEmpty, Other),
    ("unixsocketperm", OctalPermissions, Other),
    ("zset-max-listpack-entries", NonnegativeLong, Evidence),
    ("zset-max-listpack-value", Size(0, I64_MAX_U), Evidence),
    ("zset-max-ziplist-entries", NonnegativeLong, Evidence),
    ("zset-max-ziplist-value", Size(0, I64_MAX_U), Evidence),
];

pub(super) fn validate(key: &str, value: &str) -> Option<Role> {
    let index = DIRECTIVES
        .binary_search_by(|(name, _, _)| {
            name.bytes()
                .cmp(key.bytes().map(|b| b.to_ascii_lowercase()))
        })
        .ok()?;
    let (_, shape, role) = DIRECTIVES[index];
    if !shape.matches(value) {
        return None;
    }
    Some(if role == Evidence && !shape.supplies_evidence(value) {
        Other
    } else {
        role
    })
}

/// 单项都是通用设置。三项一起才佐证短配置显式启用了后台 TCP 服务。
#[derive(Default)]
pub(super) struct DaemonListener {
    ip_bindings: bool,
    tcp_port: bool,
    daemonized: bool,
}

impl DaemonListener {
    /// 同一指令重复时，最后一项有效。这里只在该行通过形状校验后调用。
    pub(super) fn observe(&mut self, key: &str, value: &str) {
        if key.eq_ignore_ascii_case("bind") {
            self.ip_bindings =
                all_args(value, |arg| binding_address(arg).parse::<IpAddr>().is_ok());
        } else if key.eq_ignore_ascii_case("port") {
            self.tcp_port = single(value).and_then(unsigned).is_some_and(|n| n > 0);
        } else if key.eq_ignore_ascii_case("daemonize") {
            self.daemonized = single(value).is_some_and(|arg| arg.eq_ignore_ascii_case("yes"));
        }
    }

    pub(super) fn supplies_evidence(&self) -> bool {
        self.ip_bindings && self.tcp_port && self.daemonized
    }
}

impl Shape {
    fn supplies_evidence(self, value: &str) -> bool {
        match self {
            PathOrEmpty => single(value).is_some_and(explicit_path),
            IpOrEmpty | KeyspaceEvents => single(value).is_some_and(|arg| !arg.is_empty()),
            _ => true,
        }
    }

    fn matches(self, value: &str) -> bool {
        match self {
            YesNo => single(value).is_some_and(|arg| one_of(arg, &["yes", "no"])),
            Choice(choices) => single(value).is_some_and(|arg| one_of(arg, choices)),
            Options(choices) => all_args(value, |arg| one_of(arg, choices)),
            QuotedOptions(choices) => {
                single(value).is_some_and(|arg| all_args(arg, |option| one_of(option, choices)))
            }
            Port => single(value).is_some_and(|arg| unsigned(arg).is_some_and(|n| n <= 65535)),
            Integer(min, max) => single(value).is_some_and(|arg| integer(arg, min, max)),
            NonnegativeInt => Integer(0, I32_MAX).matches(value),
            PositiveInt => Integer(1, I32_MAX).matches(value),
            NonnegativeLong => Integer(0, i64::MAX).matches(value),
            Size(min, max) => single(value)
                .and_then(bytes)
                .is_some_and(|n| (min..=max).contains(&n)),
            Token => single(value).is_some_and(|arg| !arg.is_empty()),
            TokenOrEmpty => single(value).is_some(),
            Path => single(value).is_some_and(path),
            PathOrEmpty => single(value).is_some_and(|arg| arg.is_empty() || path(arg)),
            Filename => single(value).is_some_and(|arg| {
                path(arg) && !arg.contains(['/', '\\']) && !matches!(arg, "." | "..")
            }),
            HostOrEmpty => single(value).is_some_and(|arg| arg.is_empty() || host(arg)),
            IpOrEmpty => {
                single(value).is_some_and(|arg| arg.is_empty() || arg.parse::<IpAddr>().is_ok())
            }
            Bindings => {
                single(value) == Some("")
                    || all_args(value, |arg| {
                        let address = binding_address(arg);
                        matches!(address, "*" | "::*")
                            || address.eq_ignore_ascii_case("localhost")
                            || address.parse::<IpAddr>().is_ok()
                    })
            }
            HostPort => replica(value),
            ClientMemory => single(value).is_some_and(|arg| {
                if let Some(percent) = arg.strip_suffix('%') {
                    unsigned(percent).is_some_and(|n| n <= 100)
                } else {
                    bytes(arg).is_some_and(|n| n <= I64_MAX_U)
                }
            }),
            LoadModule => {
                let mut args = arguments(value);
                args.next().is_some_and(|arg| arg.is_ok_and(path)) && args.all(|arg| arg.is_ok())
            }
            Rename => rename(value),
            Save => save(value),
            BufferLimits => buffer_limits(value),
            OctalPermissions => single(value).is_some_and(|arg| {
                !arg.is_empty()
                    && arg.bytes().all(|b| matches!(b, b'0'..=b'7'))
                    && u16::from_str_radix(arg, 8).is_ok_and(|mode| mode <= 0o777)
            }),
            Numbers(count, min, max) => {
                let mut args = arguments(value);
                (0..count).all(|_| {
                    args.next()
                        .is_some_and(|arg| arg.is_ok_and(|x| integer(x, min, max)))
                }) && args.next().is_none()
            }
            CpuList => single(value).is_some_and(cpu_list),
            Percentiles => all_args(value, |arg| {
                arg.parse::<f64>().is_ok_and(|n| (0.0..=100.0).contains(&n))
            }),
            // 官方 src/notify.c 的 keyspaceEventsStringToFlags。较早版本没有 t、m、d、n。
            KeyspaceEvents => single(value)
                .is_some_and(|arg| arg.bytes().all(|b| b"Ag$lshzxeKEtmdn".contains(&b))),
        }
    }
}

fn path(arg: &str) -> bool {
    // 路径可以是相对的，可含通配符和成对引号包住的空白，只核对文本。
    !arg.trim_ascii().is_empty()
}

fn explicit_path(arg: &str) -> bool {
    !arg.contains(char::is_whitespace)
        && (arg.starts_with('/')
            || arg.starts_with("./")
            || arg.starts_with(".\\")
            || arg.starts_with("\\\\")
            || matches!(arg.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic()))
}

fn binding_address(arg: &str) -> &str {
    arg.strip_prefix('-').unwrap_or(arg)
}

fn arguments(mut input: &str) -> impl Iterator<Item = Result<&str, ()>> {
    std::iter::from_fn(move || {
        input = input.trim_ascii_start();
        if input.is_empty() {
            return None;
        }
        let argument = next_argument(input);
        input = argument.map_or("", |(_, rest)| rest);
        Some(argument.map(|(value, _)| value).ok_or(()))
    })
}

fn next_argument(input: &str) -> Option<(&str, &str)> {
    let first = input.as_bytes()[0];
    if matches!(first, b'\'' | b'"') {
        let mut chars = input[1..].char_indices().peekable();
        while let Some((offset, ch)) = chars.next() {
            if ch == '\\' && (first == b'"' || chars.peek().is_some_and(|&(_, next)| next == '\''))
            {
                let (_, escaped) = chars.next()?;
                if escaped.is_control() && escaped != '\t' {
                    return None;
                }
            } else if ch == char::from(first) {
                let rest = &input[offset + 2..];
                return (rest.is_empty() || rest.as_bytes()[0].is_ascii_whitespace())
                    .then_some((&input[1..offset + 1], rest));
            } else if ch.is_control() && ch != '\t' {
                return None;
            }
        }
        return None;
    }
    let split = input
        .find(|ch: char| ch.is_ascii_whitespace())
        .unwrap_or(input.len());
    let (arg, rest) = input.split_at(split);
    (!arg.contains(|ch: char| ch.is_whitespace() || ch.is_control() || matches!(ch, '\'' | '"')))
        .then_some((arg, rest))
}

fn single(input: &str) -> Option<&str> {
    let mut args = arguments(input);
    let value = args.next()?.ok()?;
    args.next().is_none().then_some(value)
}

fn all_args(input: &str, check: impl Fn(&str) -> bool) -> bool {
    let mut args = arguments(input).peekable();
    args.peek().is_some() && args.all(|arg| arg.is_ok_and(&check))
}

fn one_of(value: &str, choices: &[&str]) -> bool {
    choices
        .iter()
        .any(|choice| value.eq_ignore_ascii_case(choice))
}

fn unsigned(value: &str) -> Option<u64> {
    if value.bytes().all(|b| b.is_ascii_digit()) {
        value.parse().ok()
    } else {
        None
    }
}

fn integer(value: &str, min: i64, max: i64) -> bool {
    value.parse::<i64>().is_ok_and(|n| (min..=max).contains(&n))
}

fn bytes(value: &str) -> Option<u64> {
    let unit_at = value
        .find(|ch: char| !ch.is_ascii_digit())
        .unwrap_or(value.len());
    let (digits, unit) = value.split_at(unit_at);
    let (_, scale) = [
        ("", 1),
        ("b", 1),
        ("k", 1000),
        ("kb", 1024),
        ("m", 1_000_000),
        ("mb", 1024 * 1024),
        ("g", 1_000_000_000),
        ("gb", 1024 * 1024 * 1024),
    ]
    .into_iter()
    .find(|(name, _)| unit.eq_ignore_ascii_case(name))?;
    digits.parse::<u64>().ok()?.checked_mul(scale)
}

fn host(value: &str) -> bool {
    if value.parse::<IpAddr>().is_ok() {
        return true;
    }
    let name = value.strip_suffix('.').unwrap_or(value);
    name.len() <= 253
        && name.bytes().any(|b| b.is_ascii_alphabetic())
        && name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

fn replica(value: &str) -> bool {
    let mut args = arguments(value);
    let [Some(Ok(address)), Some(Ok(port)), None] = [args.next(), args.next(), args.next()] else {
        return false;
    };
    (address.eq_ignore_ascii_case("no") && port.eq_ignore_ascii_case("one"))
        || (host(address) && unsigned(port).is_some_and(|n| (1..=65535).contains(&n)))
}

fn rename(value: &str) -> bool {
    let mut args = arguments(value);
    let [Some(Ok(command)), Some(Ok(_)), None] = [args.next(), args.next(), args.next()] else {
        return false;
    };
    command
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphabetic)
        && command
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn save(value: &str) -> bool {
    let single_arg = single(value);
    if single_arg == Some("") {
        return true;
    }
    let mut args = arguments(single_arg.unwrap_or(value)).peekable();
    if args.peek().is_none() {
        return false;
    }
    while let Some(seconds) = args.next() {
        if !seconds.is_ok_and(|n| integer(n, 1, i64::MAX))
            || !args
                .next()
                .is_some_and(|changes| changes.is_ok_and(|n| integer(n, 0, i64::MAX)))
        {
            return false;
        }
    }
    true
}

fn buffer_limits(value: &str) -> bool {
    let mut args = arguments(single(value).unwrap_or(value)).peekable();
    if args.peek().is_none() {
        return false;
    }
    while let Some(class) = args.next() {
        let [Some(Ok(hard)), Some(Ok(soft)), Some(Ok(seconds))] =
            [args.next(), args.next(), args.next()]
        else {
            return false;
        };
        if !class.is_ok_and(|name| one_of(name, &["normal", "replica", "slave", "pubsub"]))
            || bytes(hard).is_none()
            || bytes(soft).is_none()
            || !integer(seconds, 0, i64::MAX)
        {
            return false;
        }
    }
    true
}

fn cpu_list(value: &str) -> bool {
    value.split(',').all(|part| {
        let (range, step) = part
            .split_once(':')
            .map_or((part, None), |(r, s)| (r, Some(s)));
        if let Some((from, to)) = range.split_once('-') {
            matches!((unsigned(from), unsigned(to)), (Some(lo), Some(hi)) if lo <= hi)
                && step.is_none_or(|s| unsigned(s).is_some_and(|n| n > 0))
        } else {
            step.is_none() && unsigned(range).is_some()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prs_002_explanatory_words_are_not_redis_evidence() {
        let probes = [
            "disabled",
            "on",
            "off",
            "optional",
            "unavailable",
            "string",
            "none",
            "\"Name of the option\"",
            "=",
        ];
        for &(key, _, _) in DIRECTIVES {
            for value in probes {
                let evidence = validate(key, value) == Some(Evidence);
                // 这些值中，只有 Redis 的这个正式枚举值可以佐证。
                assert_eq!(
                    evidence,
                    (key, value) == ("repl-diskless-load", "disabled"),
                    "{key} {value}"
                );
            }
        }
    }
}
