//! Redis 3.x、5.x、6.x、7.x 的指令名与参数形状。
//! 通用指令和不具备类型的参数只参与逐行核对。

use std::borrow::Cow;
use std::net::{IpAddr, Ipv6Addr};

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
    ShutdownFlags,
    TlsProtocols,
    Port,
    Integer(i64, i64),
    LegacyInteger((i64, i64), (i64, i64)),
    NonnegativeInt,
    NonnegativeLong,
    Size(u64, u64),
    TokenOrEmpty,
    ProcTitle,
    Path,
    PathOrEmpty,
    Filename,
    HostOrEmpty,
    HumanNodename,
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
// 3.x、5.x 的 config.c/loadServerConfigFromString 用 atoi 或 strtoll。
// 旧写法允许正号、前导零和引号内的前导空白，仍须有完整数字且能存进目标字段。
const LEGACY_NONNEGATIVE_INT: Shape = Shape::LegacyInteger((0, I32_MAX), (0, I32_MAX));
const LEGACY_POSITIVE_INT: Shape = Shape::LegacyInteger((1, I32_MAX), (1, I32_MAX));
const LEGACY_NONNEGATIVE_LONG: Shape = Shape::LegacyInteger((0, i64::MAX), (0, i64::MAX));
const LEGACY_PORT: Shape = Shape::LegacyInteger((0, 65535), (0, 65535));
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
    (
        "active-defrag-cycle-max",
        LegacyInteger((1, 99), (1, 99)),
        Evidence,
    ),
    (
        "active-defrag-cycle-min",
        LegacyInteger((1, 99), (1, 99)),
        Evidence,
    ),
    ("active-defrag-ignore-bytes", Size(1, I64_MAX_U), Evidence),
    (
        "active-defrag-max-scan-fields",
        LegacyInteger((1, i64::MAX), (1, i64::MAX)),
        Evidence,
    ),
    (
        "active-defrag-threshold-lower",
        LegacyInteger((0, 1000), (0, 1000)),
        Evidence,
    ),
    (
        "active-defrag-threshold-upper",
        LegacyInteger((0, 1000), (0, 1000)),
        Evidence,
    ),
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
    (
        "auto-aof-rewrite-percentage",
        LEGACY_NONNEGATIVE_INT,
        Evidence,
    ),
    ("bgsave-cpulist", CpuList, Other),
    ("bgsave_cpulist", CpuList, Other),
    ("bind", Bindings, Other),
    ("bind-source-addr", IpOrEmpty, Evidence),
    ("bio-cpulist", CpuList, Other),
    ("bio_cpulist", CpuList, Other),
    ("busy-reply-threshold", NonnegativeLong, Evidence),
    ("client-output-buffer-limit", BufferLimits, Evidence),
    ("client-query-buffer-limit", Size(0, I64_MAX_U), Evidence),
    ("cluster-allow-pubsubshard-when-down", YesNo, Evidence),
    ("cluster-allow-reads-when-down", YesNo, Evidence),
    ("cluster-allow-replica-migration", YesNo, Evidence),
    ("cluster-announce-bus-port", LEGACY_PORT, Evidence),
    ("cluster-announce-hostname", HostOrEmpty, Other),
    ("cluster-announce-human-nodename", HumanNodename, Other),
    ("cluster-announce-ip", IpOrEmpty, Evidence),
    ("cluster-announce-port", LEGACY_PORT, Evidence),
    ("cluster-announce-tls-port", Port, Evidence),
    ("cluster-config-file", PathOrEmpty, Evidence),
    ("cluster-enabled", YesNo, Evidence),
    ("cluster-link-sendbuf-limit", Size(0, u64::MAX), Evidence),
    (
        "cluster-migration-barrier",
        LEGACY_NONNEGATIVE_INT,
        Evidence,
    ),
    (
        "cluster-node-timeout",
        LegacyInteger((0, i64::MAX), (1, i64::MAX)),
        Evidence,
    ),
    ("cluster-port", Port, Evidence),
    (
        "cluster-preferred-endpoint-type",
        Choice(&["ip", "hostname", "unknown-endpoint"]),
        Evidence,
    ),
    ("cluster-replica-no-failover", YesNo, Evidence),
    (
        "cluster-replica-validity-factor",
        LEGACY_NONNEGATIVE_INT,
        Evidence,
    ),
    ("cluster-require-full-coverage", YesNo, Evidence),
    ("cluster-slave-no-failover", YesNo, Evidence),
    (
        "cluster-slave-validity-factor",
        LEGACY_NONNEGATIVE_INT,
        Evidence,
    ),
    ("crash-log-enabled", YesNo, Evidence),
    ("crash-memcheck-enabled", YesNo, Evidence),
    ("daemonize", YesNo, Other),
    ("databases", LEGACY_POSITIVE_INT, Evidence),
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
    ("hash-max-ziplist-entries", Size(0, I64_MAX_U), Evidence),
    ("hash-max-ziplist-value", Size(0, I64_MAX_U), Evidence),
    ("hide-user-data-from-log", YesNo, Evidence),
    ("hll-sparse-max-bytes", Size(0, I64_MAX_U), Evidence),
    ("hz", LEGACY_NONNEGATIVE_INT, Other),
    ("ignore-warnings", TokenOrEmpty, Other),
    ("include", Path, Other),
    ("io-threads", Integer(1, 128), Evidence),
    ("io-threads-do-reads", YesNo, Evidence),
    ("jemalloc-bg-thread", YesNo, Other),
    (
        "latency-monitor-threshold",
        LEGACY_NONNEGATIVE_LONG,
        Evidence,
    ),
    ("latency-tracking", YesNo, Evidence),
    ("latency-tracking-info-percentiles", Percentiles, Evidence),
    ("lazyfree-lazy-eviction", YesNo, Evidence),
    ("lazyfree-lazy-expire", YesNo, Evidence),
    ("lazyfree-lazy-server-del", YesNo, Evidence),
    ("lazyfree-lazy-user-del", YesNo, Evidence),
    ("lazyfree-lazy-user-flush", YesNo, Evidence),
    ("lfu-decay-time", LEGACY_NONNEGATIVE_INT, Evidence),
    ("lfu-log-factor", LEGACY_NONNEGATIVE_INT, Evidence),
    ("list-compress-depth", LEGACY_NONNEGATIVE_INT, Evidence),
    (
        "list-max-listpack-size",
        Integer(I32_MIN, I32_MAX),
        Evidence,
    ),
    // Redis 3.0 的两项阈值可带单位，3.2 改为有符号的 size。
    ("list-max-ziplist-entries", Size(0, I64_MAX_U), Evidence),
    (
        "list-max-ziplist-size",
        LegacyInteger((I32_MIN, I32_MAX), (I32_MIN, I32_MAX)),
        Evidence,
    ),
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
    (
        "lua-time-limit",
        LegacyInteger((0, i64::MAX), (i64::MIN, i64::MAX)),
        Evidence,
    ),
    ("masterauth", TokenOrEmpty, Password),
    ("masteruser", TokenOrEmpty, Other),
    ("max-new-connections-per-cycle", Integer(1, 1000), Evidence),
    (
        "max-new-tls-connections-per-cycle",
        Integer(1, 1000),
        Evidence,
    ),
    (
        "maxclients",
        LegacyInteger((1, U32_MAX), (1, I32_MAX)),
        Other,
    ),
    ("maxmemory", Size(0, u64::MAX), Evidence),
    ("maxmemory-clients", ClientMemory, Evidence),
    ("maxmemory-eviction-tenacity", Integer(0, 100), Evidence),
    ("maxmemory-policy", Choice(MAXMEMORY_POLICIES), Evidence),
    ("maxmemory-samples", LEGACY_POSITIVE_INT, Evidence),
    ("min-replicas-max-lag", LEGACY_NONNEGATIVE_INT, Evidence),
    ("min-replicas-to-write", LEGACY_NONNEGATIVE_INT, Evidence),
    ("min-slaves-max-lag", LEGACY_NONNEGATIVE_INT, Evidence),
    ("min-slaves-to-write", LEGACY_NONNEGATIVE_INT, Evidence),
    ("no-appendfsync-on-rewrite", YesNo, Evidence),
    ("notify-keyspace-events", KeyspaceEvents, Evidence),
    (
        "oom-score-adj",
        Choice(&["no", "yes", "relative", "absolute"]),
        Other,
    ),
    ("oom-score-adj-values", Numbers(3, -2000, 2000), Other),
    ("pidfile", PathOrEmpty, Other),
    ("port", LEGACY_PORT, Other),
    ("proc-title-template", ProcTitle, Other),
    (
        "propagation-error-behavior",
        Choice(&["ignore", "panic", "panic-on-replicas"]),
        Evidence,
    ),
    ("protected-mode", YesNo, Evidence),
    ("proto-max-bulk-len", Size(0, I64_MAX_U), Evidence),
    ("rdb-del-sync-files", YesNo, Evidence),
    ("rdb-save-incremental-fsync", YesNo, Evidence),
    ("rdbchecksum", YesNo, Evidence),
    ("rdbcompression", YesNo, Evidence),
    ("rename-command", Rename, Other),
    ("repl-backlog-size", Size(1, I64_MAX_U), Evidence),
    (
        "repl-backlog-ttl",
        LegacyInteger((0, i64::MAX), (0, I32_MAX)),
        Evidence,
    ),
    ("repl-disable-tcp-nodelay", YesNo, Evidence),
    (
        "repl-diskless-load",
        Choice(&["disabled", "on-empty-db", "swapdb"]),
        Evidence,
    ),
    ("repl-diskless-sync", YesNo, Evidence),
    ("repl-diskless-sync-delay", LEGACY_NONNEGATIVE_INT, Evidence),
    ("repl-diskless-sync-max-replicas", NonnegativeInt, Evidence),
    ("repl-ping-replica-period", LEGACY_POSITIVE_INT, Evidence),
    ("repl-ping-slave-period", LEGACY_POSITIVE_INT, Evidence),
    ("repl-timeout", LEGACY_POSITIVE_INT, Evidence),
    ("replica-announce-ip", IpOrEmpty, Evidence),
    ("replica-announce-port", LEGACY_PORT, Evidence),
    ("replica-announced", YesNo, Evidence),
    ("replica-ignore-disk-write-errors", YesNo, Evidence),
    ("replica-ignore-maxmemory", YesNo, Evidence),
    ("replica-lazy-flush", YesNo, Evidence),
    (
        "replica-priority",
        LegacyInteger((0, I32_MAX), (I32_MIN, I32_MAX)),
        Evidence,
    ),
    ("replica-read-only", YesNo, Evidence),
    ("replica-serve-stale-data", YesNo, Evidence),
    ("replicaof", HostPort, Evidence),
    ("requirepass", TokenOrEmpty, Password),
    (
        "sanitize-dump-payload",
        Choice(&["no", "yes", "clients"]),
        Evidence,
    ),
    ("save", Save, Other),
    ("server-cpulist", CpuList, Other),
    ("server_cpulist", CpuList, Other),
    ("set-max-intset-entries", Size(0, I64_MAX_U), Evidence),
    ("set-max-listpack-entries", NonnegativeLong, Evidence),
    ("set-max-listpack-value", NonnegativeLong, Evidence),
    ("set-proc-title", YesNo, Other),
    ("shutdown-on-sigint", ShutdownFlags, Evidence),
    ("shutdown-on-sigterm", ShutdownFlags, Evidence),
    ("shutdown-timeout", NonnegativeInt, Other),
    ("slave-announce-ip", IpOrEmpty, Evidence),
    ("slave-announce-port", LEGACY_PORT, Evidence),
    ("slave-ignore-maxmemory", YesNo, Evidence),
    ("slave-lazy-flush", YesNo, Evidence),
    (
        "slave-priority",
        LegacyInteger((0, I32_MAX), (I32_MIN, I32_MAX)),
        Evidence,
    ),
    ("slave-read-only", YesNo, Evidence),
    ("slave-serve-stale-data", YesNo, Evidence),
    ("slaveof", HostPort, Evidence),
    (
        "slowlog-log-slower-than",
        LegacyInteger((i64::MIN, i64::MAX), (i64::MIN, i64::MAX)),
        Evidence,
    ),
    ("slowlog-max-len", LEGACY_NONNEGATIVE_LONG, Evidence),
    ("socket-mark-id", Integer(0, U32_MAX), Other),
    ("stop-writes-on-bgsave-error", YesNo, Evidence),
    ("stream-node-max-bytes", Size(0, I64_MAX_U), Evidence),
    (
        "stream-node-max-entries",
        LegacyInteger((0, i64::MAX), (0, I32_MAX)),
        Evidence,
    ),
    (
        "supervised",
        Choice(&["upstart", "systemd", "auto", "no"]),
        Other,
    ),
    ("syslog-enabled", YesNo, Other),
    ("syslog-facility", Choice(SYSLOG_FACILITIES), Other),
    ("syslog-ident", TokenOrEmpty, Other),
    ("tcp-backlog", LEGACY_NONNEGATIVE_INT, Other),
    ("tcp-keepalive", LEGACY_NONNEGATIVE_INT, Other),
    ("timeout", LEGACY_NONNEGATIVE_INT, Other),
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
    ("tls-protocols", TlsProtocols, Other),
    ("tls-replication", YesNo, Evidence),
    ("tls-session-cache-size", NonnegativeInt, Other),
    ("tls-session-cache-timeout", NonnegativeInt, Other),
    ("tls-session-caching", YesNo, Other),
    ("tracking-table-max-keys", NonnegativeLong, Evidence),
    ("unixsocket", PathOrEmpty, Other),
    ("unixsocketperm", OctalPermissions, Other),
    ("zset-max-listpack-entries", NonnegativeLong, Evidence),
    ("zset-max-listpack-value", Size(0, I64_MAX_U), Evidence),
    ("zset-max-ziplist-entries", Size(0, I64_MAX_U), Evidence),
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
    Some(
        if (role == Evidence && !shape.supplies_evidence(value))
            || (role == Password && single(value).as_deref() == Some(""))
        {
            Other
        } else {
            role
        },
    )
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
            let group = grouped_args(value);
            let mut addresses = arguments(&group).peekable();
            self.ip_bindings = addresses.peek().is_some()
                && addresses.all(|arg| {
                    arg.is_ok_and(|arg| binding_address(&arg).parse::<IpAddr>().is_ok())
                });
        } else if key.eq_ignore_ascii_case("port") {
            self.tcp_port = single(value)
                .as_deref()
                .and_then(legacy_decimal)
                .is_some_and(|n| n > 0);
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
            PathOrEmpty => single(value).as_deref().is_some_and(explicit_path),
            IpOrEmpty | KeyspaceEvents => single(value).is_some_and(|arg| !arg.is_empty()),
            BufferLimits | Percentiles => arguments(&grouped_args(value)).next().is_some(),
            _ => true,
        }
    }

    fn matches(self, value: &str) -> bool {
        match self {
            // config.c/boolConfigSet、enumConfigSet：单参数，不区分大小写。
            YesNo => single(value).is_some_and(|arg| one_of(&arg, &["yes", "no"])),
            Choice(choices) => single(value).is_some_and(|arg| one_of(&arg, choices)),
            ShutdownFlags => shutdown_flags(value),
            // config.c/stringConfigSet 将空串设为缺省。tls.c/parseProtocolsConfig
            // 只以单个 ASCII 空格分词，重复协议累加。
            TlsProtocols => single(value).is_some_and(|arg| {
                arg.is_empty()
                    || arg
                        .split(' ')
                        .all(|name| one_of(name, &["TLSv1", "TLSv1.1", "TLSv1.2", "TLSv1.3"]))
            }),
            // config.c/numericParseString、numericBoundaryCheck；普通整数走 util.c/string2ll。
            Port => Integer(0, 65535).matches(value),
            Integer(min, max) => single(value)
                .as_deref()
                .and_then(decimal)
                .is_some_and(|n| (min..=max).contains(&n)),
            LegacyInteger((min, max), (legacy_min, legacy_max)) => {
                Integer(min, max).matches(value)
                    || single(value)
                        .as_deref()
                        .and_then(legacy_decimal)
                        .is_some_and(|n| (legacy_min..=legacy_max).contains(&n))
            }
            NonnegativeInt => Integer(0, I32_MAX).matches(value),
            NonnegativeLong => Integer(0, i64::MAX).matches(value),
            // util.c/memtoll（至 6.x）、memtoull（7.x）；使用受检乘法。
            Size(min, max) => single(value)
                .as_deref()
                .and_then(bytes)
                .is_some_and(|n| (min..=max).contains(&n)),
            // config.c/loadServerConfigFromString、stringConfigSet、sdsConfigSet：单个参数。
            TokenOrEmpty => single(value).is_some(),
            ProcTitle => single(value).as_deref().is_some_and(proc_title),
            Path => single(value).as_deref().is_some_and(path),
            PathOrEmpty => single(value).is_some_and(|arg| arg.is_empty() || path(&arg)),
            // config.c/isValidDBfilename、isValidAOFfilename、isValidAOFdirname 使用 util.c/pathIsBaseName。
            Filename => single(value).is_some_and(|arg| {
                path(&arg) && !arg.contains(['/', '\\']) && !matches!(arg.as_ref(), "." | "..")
            }),
            // config.c/isValidAnnouncedHostname 校验字面值，anet.c/anetResolve 解析网络地址。
            HostOrEmpty => single(value).as_deref().is_some_and(announced_hostname),
            // Redis 7.4.7 cluster.c/isValidAuxString、isValidAuxChar。
            HumanNodename => single(value).is_some_and(|arg| {
                arg.bytes()
                    .all(|b| !b"!#$%&()*+:;<>?@[]^{|}~\0".contains(&b))
            }),
            IpOrEmpty => single(value).is_some_and(|arg| arg.is_empty() || ip_literal(&arg)),
            Bindings => bindings(value),
            HostPort => replica(value),
            // config.c/numericParseString：百分号前仍走 string2ll，大小分支走 memtoull。
            ClientMemory => single(value).is_some_and(|arg| {
                if let Some(percent) = arg.strip_suffix('%') {
                    decimal(percent).is_some_and(|n| (0..=100).contains(&n))
                } else {
                    bytes(&arg).is_some_and(|n| n <= I64_MAX_U)
                }
            }),
            // config.c/loadServerConfigFromString：loadmodule 至少一个路径，剩余参数交给模块。
            LoadModule => {
                let mut args = arguments(value);
                args.next()
                    .is_some_and(|arg| arg.as_deref().is_ok_and(path))
                    && args.all(|arg| arg.is_ok())
            }
            Rename => rename(value),
            Save => save(value),
            BufferLimits => buffer_limits(value),
            // config.c/numericParseString：strtoll(base 8)，再核配置字段的 0..0777。
            OctalPermissions => single(value).is_some_and(|arg| {
                i64::from_str_radix(arg.trim_ascii_start(), 8)
                    .is_ok_and(|mode| (0..=0o777).contains(&mode))
            }),
            // config.c/setConfigOOMScoreAdjValuesOption：固定个数，使用十进制 strtoll。
            Numbers(count, min, max) => {
                let group = grouped_args(value);
                let mut args = arguments(&group);
                (0..count).all(|_| {
                    args.next()
                        .and_then(Result::ok)
                        .as_deref()
                        .and_then(legacy_decimal)
                        .is_some_and(|n| (min..=max).contains(&n))
                }) && args.next().is_none()
            }
            CpuList => single(value).is_some_and(|arg| arg.is_empty() || cpu_list(&arg)),
            // config.c/setConfigLatencyTrackingInfoPercentilesOutputOption：空参数是清空。
            Percentiles => {
                let group = grouped_args(value);
                arguments(&group).all(|arg| arg.as_deref().is_ok_and(percentile))
            }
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

// config.c/setConfigBindOption、server.h/CONFIG_BINDADDR_MAX；3.0.7 的同名限制也是 16。
// server.c/listenToPort 和 anet.c/_anetTcpServer 允许主机名、通配符及可选地址。
fn bindings(value: &str) -> bool {
    let group = grouped_args(value);
    arguments(&group).enumerate().all(|(index, arg)| {
        index < 16
            && arg.is_ok_and(|arg| {
                let address = binding_address(&arg);
                matches!(address, "*" | "::*") || host(address)
            })
    })
}

// config.c/configEnumGetValue、isValidShutdownOnSigFlags：重复标志幂等，save 与 nosave 互斥。
fn shutdown_flags(value: &str) -> bool {
    let mut save = false;
    let mut nosave = false;
    let group = grouped_args(value);
    let mut args = arguments(&group).peekable();
    args.peek().is_some()
        && args.all(|arg| {
            arg.is_ok_and(|arg| {
                save |= arg.eq_ignore_ascii_case("save");
                nosave |= arg.eq_ignore_ascii_case("nosave");
                one_of(&arg, &["default", "save", "nosave", "now", "force"]) && !(save && nosave)
            })
        })
}

// sds.c/sdssplitargs 和 config.c/loadServerConfigFromString：
// Redis 7.x 的多参数设置允许把整组参数放在一对引号内。
fn arguments(mut input: &str) -> impl Iterator<Item = Result<Cow<'_, str>, ()>> {
    std::iter::from_fn(move || {
        input = input.trim_ascii_start();
        if input.is_empty() {
            return None;
        }
        let argument = next_argument(input);
        input = argument.as_ref().map_or("", |(_, rest)| *rest);
        Some(argument.map(|(value, _)| value).ok_or(()))
    })
}

fn next_argument(input: &str) -> Option<(Cow<'_, str>, &str)> {
    let boundary = input
        .find(|ch: char| ch.is_ascii_whitespace() || matches!(ch, '\'' | '"'))
        .unwrap_or(input.len());
    let (prefix, tail) = input.split_at(boundary);
    if prefix.contains(|ch: char| ch.is_control() || ch.is_whitespace()) {
        return None;
    }
    let Some(quote @ (b'\'' | b'"')) = tail.bytes().next() else {
        return Some((Cow::Borrowed(prefix), tail));
    };
    let body = &tail[1..];
    let mut chars = body.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        if ch == '\\' && (quote == b'"' || chars.peek().is_some_and(|&(_, next)| next == '\'')) {
            chars.next()?;
        } else if ch == char::from(quote) {
            let rest = &body[index + 1..];
            if !rest.is_empty() && !rest.starts_with(|ch: char| ch.is_ascii_whitespace()) {
                return None;
            }
            return Some((decode_quoted(prefix, &body[..index], quote)?, rest));
        } else if ch.is_control() && ch != '\t' {
            return None;
        }
    }
    None
}

// sds.c/sdssplitargs：双引号支持十六进制和反斜杠转义；单引号只转义单引号。
// 这里只给形状校验解码，输出块仍引用原文。
fn decode_quoted<'a>(prefix: &str, body: &'a str, quote: u8) -> Option<Cow<'a, str>> {
    if prefix.is_empty() && !body.contains('\\') {
        return Some(Cow::Borrowed(body));
    }
    let mut value = Vec::with_capacity(prefix.len() + body.len());
    value.extend_from_slice(prefix.as_bytes());
    let mut bytes = body.as_bytes();
    while let Some((&byte, rest)) = bytes.split_first() {
        bytes = rest;
        let decoded = match (byte, quote, bytes) {
            (b'\\', b'"', [b'x', hi, lo, rest @ ..])
                if hi.is_ascii_hexdigit() && lo.is_ascii_hexdigit() =>
            {
                bytes = rest;
                ((char::from(*hi).to_digit(16)? << 4) | char::from(*lo).to_digit(16)?) as u8
            }
            (b'\\', b'"', [next, rest @ ..]) => {
                bytes = rest;
                match next {
                    b'n' => b'\n',
                    b'r' => b'\r',
                    b't' => b'\t',
                    b'b' => 8,
                    b'a' => 7,
                    _ => *next,
                }
            }
            (b'\\', b'\'', [b'\'', rest @ ..]) => {
                bytes = rest;
                b'\''
            }
            _ => byte,
        };
        if decoded == 0 {
            return None;
        }
        value.push(decoded);
    }
    Some(Cow::Owned(String::from_utf8_lossy(&value).into_owned()))
}

fn single(input: &str) -> Option<Cow<'_, str>> {
    let mut args = arguments(input);
    let value = args.next()?.ok()?;
    args.next().is_none().then_some(value)
}

// config.c/loadServerConfigFromString：7.x 多参数配置可以在一对引号内给出。
fn grouped_args(value: &str) -> Cow<'_, str> {
    single(value).unwrap_or(Cow::Borrowed(value))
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

fn decimal(value: &str) -> Option<i64> {
    let digits = value.strip_prefix('-').unwrap_or(value);
    if value == "0" || matches!(digits.as_bytes().first(), Some(b'1'..=b'9')) {
        value.parse().ok()
    } else {
        None
    }
}

fn legacy_decimal(value: &str) -> Option<i64> {
    value.trim_ascii_start().parse().ok()
}

fn bytes(value: &str) -> Option<u64> {
    let unit_at = value
        .find(|ch: char| !ch.is_ascii_digit())
        .unwrap_or(value.len());
    let (digits, unit) = value.split_at(unit_at);
    // 上游缓冲区是 128 字节，另留结尾的 NUL。
    if digits.len() >= 128 {
        return None;
    }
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

fn ip_literal(value: &str) -> bool {
    value.parse::<IpAddr>().is_ok()
        || value.split_once('%').is_some_and(|(addr, scope)| {
            addr.parse::<Ipv6Addr>().is_ok()
                && !scope.is_empty()
                && scope
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        })
}

fn announced_hostname(value: &str) -> bool {
    value.len() < 256
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
}

// server.c/validateProcTitleTemplate、redisProcTitleGetVariable 与 sds.c/sdstemplate。
// 只校验变量和模板是否可能生成非空标题，变量的值取决于部署。
fn proc_title(mut template: &str) -> bool {
    let mut has_title = false;
    while let Some((text, rest)) = template.split_once('{') {
        has_title |= !text.trim_matches(' ').is_empty();
        if let Some(tail) = rest.strip_prefix('{') {
            has_title = true;
            template = tail;
            continue;
        }
        let Some((variable, tail)) = rest.split_once('}') else {
            return false;
        };
        match variable {
            "title" => {}
            "listen-addr" | "server-mode" | "config-file" | "port" | "tls-port" | "unixsocket" => {
                has_title = true;
            }
            _ => return false,
        }
        template = tail;
    }
    has_title || !template.trim_matches(' ').is_empty()
}

fn host(value: &str) -> bool {
    if ip_literal(value) {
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

// config.c/setConfigReplicaOfOption：主机加 strtol 端口，或 no one。3.x 只有 slaveof。
fn replica(value: &str) -> bool {
    let group = grouped_args(value);
    let mut args = arguments(&group);
    let [Some(Ok(address)), Some(Ok(port)), None] = [args.next(), args.next(), args.next()] else {
        return false;
    };
    (address.eq_ignore_ascii_case("no") && port.eq_ignore_ascii_case("one"))
        || (host(&address) && legacy_decimal(&port).is_some_and(|n| (0..=65535).contains(&n)))
}

// config.c/loadServerConfigFromString 的 rename-command 分支：两参，空目标表示禁用。
// 源命令存在与目标冲突由当时的命令表决定，静态读法只验命令形状。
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

// config.c/setConfigSaveOption、appendServerSaveParams：7.x 支持空值或多对，
// 3.x 到 6.x 的单对用 atoi。秒数至少为 1，变更数须放得进 int。
fn save(value: &str) -> bool {
    let group = grouped_args(value);
    let mut args = arguments(&group);
    while let Some(seconds) = args.next() {
        if !seconds
            .ok()
            .as_deref()
            .and_then(legacy_decimal)
            .is_some_and(|n| n >= 1)
            || !args
                .next()
                .and_then(Result::ok)
                .as_deref()
                .and_then(legacy_decimal)
                .is_some_and(|n| (0..=I32_MAX).contains(&n))
        {
            return false;
        }
    }
    true
}

// config.c/updateClientOutputBufferLimit、networking.c/getClientTypeByName：
// 每组四个参数，后写的同类覆盖前一组，replica 与 slave 是同类。
fn buffer_limits(value: &str) -> bool {
    // 7.x 只在没有参数时接受空列表；显式空串仍是一个不完整的分组。
    if single(value).as_deref() == Some("") {
        return false;
    }
    let group = grouped_args(value);
    let mut args = arguments(&group);
    while let Some(class) = args.next() {
        let [Some(Ok(hard)), Some(Ok(soft)), Some(Ok(seconds))] =
            [args.next(), args.next(), args.next()]
        else {
            return false;
        };
        if !class.is_ok_and(|name| one_of(&name, &["normal", "replica", "slave", "pubsub"]))
            || bytes(&hard).is_none()
            || bytes(&soft).is_none()
            || !legacy_decimal(&seconds).is_some_and(|n| (0..=I32_MAX).contains(&n))
        {
            return false;
        }
    }
    true
}

// setcpuaffinity.c/setcpuaffinity、next_num：逗号分项，数字以 int 存储。
// 可重复或重叠。CPU 是否存在取决于部署，只核对编号和步长的可表示范围。
fn cpu_list(value: &str) -> bool {
    let cpu_number = |n: &str| unsigned(n).filter(|&n| n <= I32_MAX as u64);
    value.split(',').all(|part| {
        let (range, step) = part
            .split_once(':')
            .map_or((part, None), |(r, s)| (r, Some(s)));
        if let Some((from, to)) = range.split_once('-') {
            matches!((cpu_number(from), cpu_number(to)), (Some(lo), Some(hi)) if lo <= hi)
                && step.is_none_or(|s| cpu_number(s).is_some_and(|n| n > 0))
        } else {
            step.is_none() && cpu_number(range).is_some()
        }
    })
}

// util.c/string2d 使用 strtod，接受指数与十六进制，拒绝前导空白、NaN 和下溢到零。
fn percentile(value: &str) -> bool {
    let magnitude = value.strip_prefix(['+', '-']).unwrap_or(value);
    if let Some(hex) = magnitude
        .strip_prefix("0x")
        .or_else(|| magnitude.strip_prefix("0X"))
    {
        return hex_float(hex).is_some_and(|n| n <= 100.0 && (n == 0.0 || !value.starts_with('-')));
    }
    value.parse::<f64>().is_ok_and(|n| {
        (0.0..=100.0).contains(&n)
            && (n != 0.0
                || !magnitude
                    .split(['e', 'E'])
                    .next()
                    .unwrap_or("")
                    .contains(['1', '2', '3', '4', '5', '6', '7', '8', '9']))
    })
}

fn hex_float(input: &str) -> Option<f64> {
    let (significand, exponent) = input.split_once(['p', 'P']).unwrap_or((input, "0"));
    let exponent = exponent.parse::<i64>().ok()?;
    let (whole, fraction) = significand.split_once('.').unwrap_or((significand, ""));
    if whole.is_empty() && fraction.is_empty() {
        return None;
    }

    let mut digits = whole.bytes().chain(fraction.bytes()).enumerate();
    let first = digits.find(|&(_, digit)| digit != b'0');
    let Some((index, first)) = first else {
        return Some(0.0);
    };
    let mut mantissa = f64::from(char::from(first).to_digit(16)?);
    let mut scale = 1.0 / 16.0;
    for (_, digit) in digits {
        // 校验所有数字，即使尾数已经不能再影响浮点值。
        mantissa += f64::from(char::from(digit).to_digit(16)?) * scale;
        scale /= 16.0;
    }
    let exponent = exponent.saturating_add(4 * (whole.len() as i64 - index as i64 - 1));
    let exponent = i32::try_from(exponent).ok()?;
    let number = if exponent < -1022 {
        (mantissa * 2.0_f64.powi(exponent.saturating_add(1022))) * f64::MIN_POSITIVE
    } else {
        mantissa * 2.0_f64.powi(exponent)
    };
    (number != 0.0).then_some(number)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prs_002_redis_parameter_boundaries_by_shape() {
        // 各分组直接跑真实指令表；同种形状的版本差异用不同指令名锁住。
        let cases: &[(&str, &[&str], &[&str])] = &[
            (
                "appendonly",
                &["yes", "NO", "\"YeS\""],
                &["on", "yes no", "\" yes \""],
            ),
            (
                "repl-diskless-load",
                &["disabled", "ON-EMPTY-DB", "\"swapdb\""],
                &["", "disabled swapdb", "swap"],
            ),
            (
                "shutdown-on-sigterm",
                &["save now", "\"SAVE force default save\"", "nosave nosave"],
                &["", "save nosave", "\"noSave now Save\"", "default other"],
            ),
            (
                "shutdown-on-sigint",
                &["default", "NOSAVE force"],
                &["save nosave", "yes"],
            ),
            (
                "tls-protocols",
                &["TLSv1.2", "\"\"", "\"tlsv1 TLSv1.3 TLSv1.3\""],
                &[
                    "TLSv1.2 TLSv1.3",
                    "\"TLSv1.2  TLSv1.3\"",
                    "\"TLSv1.2\tTLSv1.3\"",
                    "TLSv1.4",
                ],
            ),
            (
                "list-max-listpack-size",
                &["-2147483648", "2147483647", "0"],
                &["-2147483649", "+1", "-0", "00", "\" 1\""],
            ),
            (
                "list-max-ziplist-size",
                &["-2", "+001", "\" -02\""],
                &["++1", "1.0", "2147483648"],
            ),
            (
                "io-threads",
                &["1", "128", "\"\\x31\\x32\""],
                &["0", "129", "+1", "01", "1 2"],
            ),
            (
                "databases",
                &["1", "2147483647", "+001", "\" 1\""],
                &["0", "-1", "2147483648", "\"1 \""],
            ),
            (
                "tcp-backlog",
                &["-0", "0", "0511"],
                &["-1", "1e2", "2147483648", "yes"],
            ),
            (
                "shutdown-timeout",
                &["0", "2147483647"],
                &["-1", "01", "2147483648", "+1"],
            ),
            (
                "set-max-listpack-entries",
                &["0", "32", "9223372036854775807"],
                &["-1", "032", "+32", "9223372036854775808", "1k"],
            ),
            (
                "set-max-intset-entries",
                &["1k", "0001", "9223372036854775807"],
                &["+32", "1kbps", "9223372036854775808"],
            ),
            (
                "hash-max-ziplist-entries",
                &["256", "1KB"],
                &["1.5kb", "kb"],
            ),
            ("hash-max-listpack-entries", &["256", "0"], &["1KB", "+1"]),
            (
                "stream-node-max-entries",
                &["00", "9223372036854775807"],
                &["+2147483648", "9223372036854775808"],
            ),
            (
                "maxmemory",
                &["0", "08", "1kB", "9G", "1073741824", "18446744073709551615"],
                &[
                    "-1",
                    "+1",
                    "g",
                    "1KiB",
                    "1tb",
                    "\"1 mb\"",
                    "18446744073709551616",
                    "18446744073709551615gb",
                ],
            ),
            (
                "repl-backlog-size",
                &["1", "1mb", "9223372036854775807"],
                &["0", "9223372036854775808", "1.0mb"],
            ),
            (
                "maxmemory-clients",
                &["0%", "100%", "5%", "01mb"],
                &[
                    "05%",
                    "+5%",
                    "-0%",
                    "-5%",
                    "101%",
                    "5.0%",
                    "5 %",
                    "9223372036854775808",
                ],
            ),
            (
                "port",
                &["0", "65535", "+06379"],
                &["65536", "-1", "6379tcp"],
            ),
            (
                "tls-port",
                &["0", "65535"],
                &["06379", "+6379", "65536", "-1"],
            ),
            (
                "cluster-announce-ip",
                &["192.0.2.1", "::1", "\"\""],
                &["some-host", "192.0.2.256", "[::1]", "::1 192.0.2.1"],
            ),
            (
                "cluster-announce-hostname",
                &["node-01.invalid", "192.0.2.1", "\"\""],
                &["node_name", "a/b", "a b"],
            ),
            (
                "bind",
                &[
                    "",
                    "\"\"",
                    "127.0.0.1 -::1",
                    "* -::*",
                    "\"127.0.0.1 -::1\"",
                    "node.invalid",
                    "127.0.0.1 127.0.0.1",
                ],
                &["-", "300.0.0.1", "\"\" ::1", "127.0.0.1:6379"],
            ),
            (
                "save",
                &[
                    "",
                    "\"\"",
                    "1 0",
                    "+0900 0001",
                    "\"900 1 300 10\"",
                    "1 0 1 0",
                    "9223372036854775807 2147483647",
                ],
                &[
                    "0 1",
                    "1 -1",
                    "1 2147483648",
                    "9223372036854775808 0",
                    "1 0 3",
                    "one 0",
                ],
            ),
            (
                "client-output-buffer-limit",
                &[
                    "",
                    "normal 0 0 0",
                    "\"normal 1GB 010mb +60\"",
                    "replica 1mb 0 0 slave 0 0 1",
                ],
                &[
                    "\"\"",
                    "normal 1 2",
                    "master 0 0 0",
                    "normal 1tb 0 0",
                    "normal 18446744073709551615g 0 1",
                    "normal 0 0 2147483648",
                    "normal 0 0 -1",
                ],
            ),
            (
                "unixsocketperm",
                &["0", "0777", "\" +0770\""],
                &["1000", "780", "0o770", "770x", "\"770 \""],
            ),
            (
                "server-cpulist",
                &["0", "\"\"", "00,1-7:2", "0,0,0-2"],
                &[
                    "",
                    "1:2",
                    "1-0",
                    "1-3:0",
                    "1-3:2147483648",
                    "2147483648",
                    "1,,2",
                    "1, 2",
                    "+1",
                ],
            ),
            (
                "latency-tracking-info-percentiles",
                &[
                    "",
                    "\"\"",
                    "0 100",
                    "\"9e1 +99.5 99.5\"",
                    "0x1.8p+5",
                    "-0.0",
                ],
                &[
                    "-1",
                    "100.01",
                    "nan",
                    "inf",
                    "1e-9999",
                    "0x1p-9999",
                    "0x1p+8",
                    "90 98%",
                ],
            ),
            (
                "notify-keyspace-events",
                &["\"\"", "AKEg$lshzxetmdn", "KK"],
                &["", "KEon", "ke", "A E", "\"A E\""],
            ),
            (
                "rename-command",
                &["CONFIG \"\"", "command custom-name", "not supported"],
                &[
                    "CONFIG",
                    "\" \" foo",
                    "CONFIG rename extra",
                    "--- unsupported",
                ],
            ),
            (
                "replicaof",
                &[
                    "NO ONE",
                    "node.invalid. 0",
                    "::1 +06379",
                    "\"node.invalid 6379\"",
                ],
                &[
                    "... 6379",
                    "node.invalid 65536",
                    "node.invalid -1",
                    "node.invalid 6379junk",
                    "a..b 1",
                    "a 1 extra",
                ],
            ),
            (
                "oom-score-adj-values",
                &["-2000 0 2000", "\"0 +0200 -2\""],
                &["0 0", "0 0 0 0", "-2001 0 0", "0 0 2001", "0 0 1.5"],
            ),
            (
                "requirepass",
                &["value", "\"\"", "\"value with space\""],
                &["", "two words", "\"open"],
            ),
            (
                "proc-title-template",
                &["redis", "\"{title} {listen-addr}\"", "{{server-mode}"],
                &["\"\"", "{title}", "{unknown}", "{listen-addr"],
            ),
            (
                "include",
                &["relative.conf", "\"a b.conf\""],
                &["", "\"\"", "one.conf two.conf"],
            ),
            (
                "dbfilename",
                &["dump.rdb", "\"a b.rdb\""],
                &["", "/tmp/dump.rdb", ".."],
            ),
            (
                "loadmodule",
                &[
                    "./demo.so",
                    "./demo.so MODE \"test mode\"",
                    "./demo.so MODE=\"test mode\"",
                ],
                &["", "\"\"", "./demo.so \"open"],
            ),
        ];
        for &(key, valid, invalid) in cases {
            for value in valid {
                assert!(validate(key, value).is_some(), "{key} {value}");
            }
            for value in invalid {
                assert!(validate(key, value).is_none(), "{key} {value}");
            }
        }
        assert!(validate("latency-tracking-info-percentiles", "\"\"") == Some(Other));
        assert!(validate("client-output-buffer-limit", "") == Some(Other));
        assert!(validate("requirepass", "\"\"") == Some(Other));
        assert!(validate("aclfile", "\"./\\x20local.acl\"") == Some(Other));
    }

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
