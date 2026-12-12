//! 启动序列的纯逻辑部分（规范第 4.6、7.2 节）：步骤、平台层错误到契约退出码的映射、固定参数的解析。
//!
//! 这里没有任何系统调用，`main` 负责按次序调用 `clairmap_platform::sandbox::confine` 并在失败时以这里算出的退出码结束。

use std::ffi::OsString;

use clairmap_contracts::worker::{
    Hello, NetCheck, SelfApplied, WORKER_PROTOCOL_VERSION, WorkerKind, exit_code,
};
use clairmap_platform::sandbox::confine::{self, ConfineError, Locked, NetResult};

/// 启动序列中会失败的步骤，按执行次序（规范第 4.6 节第 1–7 步，第 7.2 节第 2 步）。
///
/// 线程数检查不单列：平台层在 [`Step::LockDown`] 里先查线程数（`ConfineError::MultiThreaded`），
/// 所以它的退出码 `THREAD_COUNT_FAILED` 来自错误变体，不来自步骤。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Step {
    /// `main` 第一行：进程加固与不可转储（`confine::first_line`）。
    FirstLine,
    /// 固定参数：种类标识与协议版本。
    Args,
    /// 预加载代码、库与模型（期间不得创建线程）。
    Preload,
    /// 锁死前列出全部 fd（`confine::list_fds`）。
    FdSnapshot,
    /// 锁死：线程数、Landlock、seccomp（`confine::lock_down`）。确定 `runtime` 目录也算在这一步里。
    LockDown,
    /// fd 复查（`confine::fd_self_check`）。
    FdCheck,
    /// 路径自检（`confine::path_self_check`）。
    PathCheck,
    /// 网络自检（`confine::net_self_check`），`hello` 之前的最后一步。
    NetCheck,
}

impl Step {
    /// 全部步骤，按执行次序。
    #[cfg(test)]
    pub(crate) const ALL: [Step; 8] = [
        Step::FirstLine,
        Step::Args,
        Step::Preload,
        Step::FdSnapshot,
        Step::LockDown,
        Step::FdCheck,
        Step::PathCheck,
        Step::NetCheck,
    ];

    /// 这一步失败、而错误本身说明不了是哪一项时用的退出码（`Unsupported`、`Io`，以及出现在不该出现的步骤上的变体）。
    ///
    /// 网络自检这一步**不**用 `NET_CHECK_FAILED`：只有平台层明确报告“网络自检不通过”才用它（核心据此记 `n` 缺失）；
    /// 本平台或本构建不支持、或别的系统调用失败，都不能让核心误记 `n` 缺失，所以退回第一个自检码，核心记 `worker_unavailable`。
    pub(crate) const fn fallback_code(self) -> i32 {
        match self {
            Step::FirstLine => exit_code::HARDEN_FAILED,
            Step::Args => exit_code::ARGS_INVALID,
            Step::Preload => exit_code::PRELOAD_FAILED,
            Step::FdSnapshot => exit_code::FD_SNAPSHOT_FAILED,
            Step::LockDown => exit_code::LANDLOCK_FAILED,
            Step::FdCheck => exit_code::FD_CHECK_FAILED,
            Step::PathCheck => exit_code::PATH_READ_CHECK_FAILED,
            Step::NetCheck => exit_code::SELF_CHECK_FIRST,
        }
    }
}

/// 路径自检失败时，平台层的步骤名以它开头表示“以写方式打开白名单内的固定路径竟然成功”，
/// 其余步骤名都按“打开白名单外的固定路径竟然成功”处理。L1 实现 `path_self_check` 时照此命名。
pub(crate) const PATH_WRITE_STEP_PREFIX: &str = "write";

/// 平台层的自施加或自检错误 → 契约登记的保留退出码（规范第 6.4、8.9 节）。
///
/// - 错误变体能说明是哪一项时按变体给码（例如 `lock_down` 报 `MultiThreaded` 即 `THREAD_COUNT_FAILED`）；
/// - `Unsupported`、`Io` 按步骤给码（[`Step::fallback_code`]）；
/// - `NET_CHECK_FAILED` 只在网络自检这一步、且错误是 `NetCheckFailed` 时给出，别的情形一律不会得到它。
pub(crate) fn exit_code_for(step: Step, error: &ConfineError) -> i32 {
    match error {
        ConfineError::NetCheckFailed { .. } if step == Step::NetCheck => {
            exit_code::NET_CHECK_FAILED
        }
        ConfineError::NetCheckFailed { .. }
        | ConfineError::Unsupported
        | ConfineError::Io { .. } => step.fallback_code(),
        ConfineError::Hardening { .. } => exit_code::HARDEN_FAILED,
        ConfineError::MultiThreaded { .. } => exit_code::THREAD_COUNT_FAILED,
        ConfineError::Landlock { .. } => exit_code::LANDLOCK_FAILED,
        ConfineError::Seccomp { .. } => exit_code::SECCOMP_FAILED,
        ConfineError::FdLeak { .. } => exit_code::FD_CHECK_FAILED,
        ConfineError::PathCheck { step: name } => {
            if name.starts_with(PATH_WRITE_STEP_PREFIX) {
                exit_code::PATH_WRITE_CHECK_FAILED
            } else {
                exit_code::PATH_READ_CHECK_FAILED
            }
        }
    }
}

/// 锁死前与发 `hello` 前的线程检查（规范第 4.6 节第 3 步、第 7.2 节）：本进程代码建过线程就不发 `hello`，
/// 以 `THREAD_COUNT_FAILED` 结束。平台层 `lock_down` 在 Linux 上另读 `/proc/self/status` 把关。
pub(crate) fn thread_check(spawned: u32) -> Result<(), ConfineError> {
    if spawned == 0 {
        Ok(())
    } else {
        Err(ConfineError::MultiThreaded {
            threads: spawned.saturating_add(1),
        })
    }
}

/// 沙箱的施加方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Confinement {
    /// 正常：锁死、自检，全部通过才发 `hello`。正式种类只有这一种。
    Applied,
    /// 只在 `test-kinds` 构建里、只对测试种类：跳过锁死与自检（核心以 `launch_unconfined` 启动、没有沙箱时用），
    /// `hello` 如实报告未锁死、未自施加任何措施。发布构建里没有这个取值的来源。
    #[cfg_attr(not(feature = "test-kinds"), allow(dead_code))]
    Unconfined,
}

/// 第三个固定参数：不施加沙箱（只在 `test-kinds` 构建里、只对测试种类接受）。
#[cfg(feature = "test-kinds")]
pub(crate) const UNCONFINED_ARG: &str = "unconfined";

/// 解析后的固定参数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Launch {
    pub(crate) kind: WorkerKind,
    pub(crate) confinement: Confinement,
    pub(crate) structure: bool,
}

/// 固定参数不合格。不带任何参数内容：参数来自核心，但错误信息一律不回显输入。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ArgsInvalid;

/// 解析固定参数（不含 argv\[0\]）：恰好两项，`<种类标识> <协议版本>`（规范第 3.4 节 H：命令行只含固定参数）。
///
/// - 种类：`selfcheck`、`text`（切片 4，ADR-0035 D51）、`container`（切片 5，ADR-0036 D60）、`image`（切片 6）、`pdf`（切片 7）、
///   `yara`（切片 8，ADR-0039 D92：YARA 分类）；开启 `test-kinds` 特性时另接受测试种类表里的标识（`crate::kinds::test`）；
/// - 协议版本：十进制文本，必须与本构建的 [`WORKER_PROTOCOL_VERSION`] 逐字相同（不接受前导零、正号、空白）；
/// - 只在 `test-kinds` 构建里、只对测试种类：可以有第三项 `unconfined`（[`Confinement::Unconfined`]）。
pub(crate) fn parse_args(args: &[OsString]) -> Result<Launch, ArgsInvalid> {
    let (kind, version, confinement, structure) = match args {
        [kind, version] => (kind, version, Confinement::Applied, false),
        [kind, version, extra]
            if kind.to_str() == Some("text")
                && extra.to_str() == Some(clairmap_contracts::worker::STRUCTURE_V1_ARG) =>
        {
            (kind, version, Confinement::Applied, true)
        }
        #[cfg(feature = "test-kinds")]
        [kind, version, extra] if extra.to_str() == Some(UNCONFINED_ARG) => {
            (kind, version, Confinement::Unconfined, false)
        }
        _ => return Err(ArgsInvalid),
    };
    let (Some(kind), Some(version)) = (kind.to_str(), version.to_str()) else {
        return Err(ArgsInvalid);
    };
    if version != WORKER_PROTOCOL_VERSION.to_string() {
        return Err(ArgsInvalid);
    }
    let kind = parse_kind(kind)?;
    if confinement == Confinement::Unconfined && !matches!(kind, WorkerKind::Test(_)) {
        return Err(ArgsInvalid);
    }
    Ok(Launch {
        kind,
        confinement,
        structure,
    })
}

fn parse_kind(kind: &str) -> Result<WorkerKind, ArgsInvalid> {
    if kind == "selfcheck" {
        return Ok(WorkerKind::Selfcheck);
    }
    if kind == WorkerKind::Text.as_str() {
        return Ok(WorkerKind::Text);
    }
    if kind == WorkerKind::Container.as_str() {
        return Ok(WorkerKind::Container);
    }
    if kind == WorkerKind::Image.as_str() {
        return Ok(WorkerKind::Image);
    }
    if kind == WorkerKind::Pdf.as_str() {
        return Ok(WorkerKind::Pdf);
    }
    if kind == WorkerKind::Yara.as_str() {
        return Ok(WorkerKind::Yara);
    }
    #[cfg(feature = "test-kinds")]
    {
        if crate::kinds::test::lookup(kind).is_some()
            && let Ok(test) = clairmap_contracts::worker::TestKind::new(kind)
        {
            return Ok(WorkerKind::Test(test));
        }
    }
    Err(ArgsInvalid)
}

/// 平台层的自施加措施 → 契约的枚举。
fn self_applied(item: confine::SelfApplied) -> SelfApplied {
    match item {
        confine::SelfApplied::Landlock => SelfApplied::Landlock,
        confine::SelfApplied::LandlockNet => SelfApplied::LandlockNet,
        confine::SelfApplied::LandlockScope => SelfApplied::LandlockScope,
        confine::SelfApplied::Seccomp => SelfApplied::Seccomp,
        confine::SelfApplied::NoDump => SelfApplied::NoDump,
        confine::SelfApplied::Seatbelt => SelfApplied::Seatbelt,
    }
}

/// 平台层的网络自检结果 → 契约的枚举。
pub(crate) fn net_check(result: NetResult) -> NetCheck {
    match result {
        NetResult::AfdEndpointDenied => NetCheck::AfdEndpointDenied,
        NetResult::AfdConnectDenied => NetCheck::AfdConnectDenied,
        NetResult::SocketDenied => NetCheck::SocketDenied,
    }
}

/// 锁死与自检都通过后的 `hello`（规范第 8.5 节）。`self_applied` 排序去重。
pub(crate) fn confined_hello(kind: &WorkerKind, locked: &Locked, net: NetResult) -> Hello {
    let mut applied: Vec<SelfApplied> = locked
        .self_applied
        .iter()
        .copied()
        .map(self_applied)
        .collect();
    applied.sort_unstable();
    applied.dedup();
    Hello {
        protocol: WORKER_PROTOCOL_VERSION,
        worker_kind: kind.clone(),
        worker_version: WORKER_VERSION.to_string(),
        locked: true,
        self_applied: applied,
        landlock_abi: locked.landlock_abi,
        net_check: net_check(net),
    }
}

/// 不施加沙箱时的 `hello`：如实报告未锁死、没有自施加任何措施、Landlock ABI 为 0。
///
/// `net_check` 没有“未检查”的取值（契约里只有通过的取值），这里填本平台的那一个；核心凭 `locked = false`
/// 与外部读回就知道没有沙箱，不会据此记 N。
#[cfg_attr(not(feature = "test-kinds"), allow(dead_code))]
pub(crate) fn unconfined_hello(kind: &WorkerKind) -> Hello {
    let net_check = if cfg!(windows) {
        NetCheck::AfdEndpointDenied
    } else {
        NetCheck::SocketDenied
    };
    Hello {
        protocol: WORKER_PROTOCOL_VERSION,
        worker_kind: kind.clone(),
        worker_version: WORKER_VERSION.to_string(),
        locked: false,
        self_applied: Vec::new(),
        landlock_abi: 0,
        net_check,
    }
}

/// 随包版本（`hello.worker_version`）。
pub(crate) const WORKER_VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::ffi::OsString;

    use clairmap_contracts::worker::{WORKER_PROTOCOL_VERSION, WorkerKind, exit_code};
    use clairmap_platform::sandbox::confine::ConfineError;

    use clairmap_contracts::worker::{NetCheck, SelfApplied};
    use clairmap_platform::sandbox::confine::{self, Locked, NetResult};

    use super::{
        ArgsInvalid, Confinement, Launch, PATH_WRITE_STEP_PREFIX, Step, confined_hello,
        exit_code_for, parse_args, parse_kind, thread_check, unconfined_hello,
    };

    fn applied(kind: WorkerKind) -> Result<Launch, ArgsInvalid> {
        Ok(Launch {
            kind,
            confinement: Confinement::Applied,
            structure: false,
        })
    }

    /// 平台层错误的每个变体各一个样本。
    fn every_error() -> Vec<ConfineError> {
        vec![
            ConfineError::Unsupported,
            ConfineError::Hardening { step: "dumpable" },
            ConfineError::MultiThreaded { threads: 2 },
            ConfineError::Landlock {
                step: "restrict_self",
                os_error: Some(1),
            },
            ConfineError::Seccomp {
                step: "install",
                os_error: None,
            },
            ConfineError::FdLeak { fd: 1023 },
            ConfineError::PathCheck {
                step: "read_outside",
            },
            ConfineError::PathCheck {
                step: "write_runtime",
            },
            ConfineError::NetCheckFailed { os_error: Some(97) },
            ConfineError::Io {
                step: "proc_status",
                os_error: Some(13),
            },
        ]
    }

    #[test]
    fn sbx_005_every_error_variant_maps_to_its_reserved_exit_code() {
        // REQ: SBX-001
        for step in Step::ALL {
            assert_eq!(
                exit_code_for(step, &ConfineError::Hardening { step: "dumpable" }),
                exit_code::HARDEN_FAILED
            );
            assert_eq!(
                exit_code_for(step, &ConfineError::MultiThreaded { threads: 3 }),
                exit_code::THREAD_COUNT_FAILED
            );
            assert_eq!(
                exit_code_for(
                    step,
                    &ConfineError::Landlock {
                        step: "x",
                        os_error: None
                    }
                ),
                exit_code::LANDLOCK_FAILED
            );
            assert_eq!(
                exit_code_for(
                    step,
                    &ConfineError::Seccomp {
                        step: "x",
                        os_error: Some(38)
                    }
                ),
                exit_code::SECCOMP_FAILED
            );
            assert_eq!(
                exit_code_for(step, &ConfineError::FdLeak { fd: 200 }),
                exit_code::FD_CHECK_FAILED
            );
            assert_eq!(
                exit_code_for(step, &ConfineError::PathCheck { step: "etc_passwd" }),
                exit_code::PATH_READ_CHECK_FAILED
            );
            assert_eq!(
                exit_code_for(
                    step,
                    &ConfineError::PathCheck {
                        step: "write_runtime_file"
                    }
                ),
                exit_code::PATH_WRITE_CHECK_FAILED
            );
            // 不能说明是哪一项的错误：按步骤给码
            assert_eq!(
                exit_code_for(step, &ConfineError::Unsupported),
                step.fallback_code()
            );
            assert_eq!(
                exit_code_for(
                    step,
                    &ConfineError::Io {
                        step: "x",
                        os_error: None
                    }
                ),
                step.fallback_code()
            );
        }
        assert!(PATH_WRITE_STEP_PREFIX.starts_with("write"));
    }

    #[test]
    fn sbx_005_each_step_has_its_own_fallback_code_in_startup_order() {
        // REQ: SBX-001
        let expected = [
            (Step::FirstLine, exit_code::HARDEN_FAILED),
            (Step::Args, exit_code::ARGS_INVALID),
            (Step::Preload, exit_code::PRELOAD_FAILED),
            (Step::FdSnapshot, exit_code::FD_SNAPSHOT_FAILED),
            (Step::LockDown, exit_code::LANDLOCK_FAILED),
            (Step::FdCheck, exit_code::FD_CHECK_FAILED),
            (Step::PathCheck, exit_code::PATH_READ_CHECK_FAILED),
            (Step::NetCheck, exit_code::SELF_CHECK_FIRST),
        ];
        for (step, code) in expected {
            assert_eq!(step.fallback_code(), code, "{step:?}");
            assert!(exit_code::is_self_check(code), "{step:?}");
        }
        // 除网络自检之外，各步骤的回退码互不相同且随启动次序递增
        let codes: Vec<i32> = Step::ALL[..7]
            .iter()
            .map(|step| step.fallback_code())
            .collect();
        assert!(codes.windows(2).all(|pair| pair[0] < pair[1]), "{codes:?}");
    }

    #[test]
    fn sbx_001_a_spawned_thread_fails_the_thread_check_with_its_reserved_code() {
        assert_eq!(thread_check(0), Ok(()));
        let error = thread_check(1).expect_err("建过线程");
        assert_eq!(error, ConfineError::MultiThreaded { threads: 2 });
        assert_eq!(
            exit_code_for(Step::LockDown, &error),
            exit_code::THREAD_COUNT_FAILED
        );
        assert!(thread_check(u32::MAX).is_err());
    }

    #[test]
    fn sbx_001_hello_reports_what_was_applied_and_unconfined_hello_is_honest() {
        let locked = Locked {
            landlock_abi: 6,
            self_applied: vec![
                confine::SelfApplied::Seccomp,
                confine::SelfApplied::NoDump,
                confine::SelfApplied::Landlock,
                confine::SelfApplied::Seccomp,
            ],
            ..Locked::default()
        };
        let hello = confined_hello(&WorkerKind::Selfcheck, &locked, NetResult::SocketDenied);
        assert!(hello.locked);
        assert_eq!(hello.protocol, WORKER_PROTOCOL_VERSION);
        assert_eq!(hello.landlock_abi, 6);
        assert_eq!(
            hello.self_applied,
            vec![
                SelfApplied::Landlock,
                SelfApplied::Seccomp,
                SelfApplied::NoDump
            ]
        );
        assert_eq!(hello.net_check, NetCheck::SocketDenied);
        assert_eq!(hello.worker_version, env!("CARGO_PKG_VERSION"));
        // 按契约严格解析（拒绝未知字段）能读回
        let json = serde_json::to_vec(&hello).expect("序列化");
        let back: clairmap_contracts::worker::Hello = serde_json::from_slice(&json).expect("解析");
        assert_eq!(back, hello);
        for (platform, contract) in [
            (NetResult::AfdEndpointDenied, NetCheck::AfdEndpointDenied),
            (NetResult::AfdConnectDenied, NetCheck::AfdConnectDenied),
            (NetResult::SocketDenied, NetCheck::SocketDenied),
        ] {
            assert_eq!(super::net_check(platform), contract);
        }
        let plain = unconfined_hello(&WorkerKind::Selfcheck);
        assert!(!plain.locked);
        assert!(plain.self_applied.is_empty());
        assert_eq!(plain.landlock_abi, 0);
    }

    #[test]
    fn sbx_005_only_a_real_network_check_failure_yields_net_check_failed() {
        // REQ: SBX-001
        for step in Step::ALL {
            for error in every_error() {
                let code = exit_code_for(step, &error);
                assert!(exit_code::is_self_check(code), "{step:?} {error:?}");
                let real_failure =
                    step == Step::NetCheck && matches!(error, ConfineError::NetCheckFailed { .. });
                assert_eq!(
                    code == exit_code::NET_CHECK_FAILED,
                    real_failure,
                    "{step:?} {error:?}"
                );
                // 自检阶段不会给出 panic 与分配失败的码
                assert_ne!(code, exit_code::PANIC);
                assert_ne!(code, exit_code::ALLOC_FAILED);
            }
        }
        // 网络自检这一步“不支持”（第 0 步的占位）不能让核心误记 n 缺失
        assert_eq!(
            exit_code_for(Step::NetCheck, &ConfineError::Unsupported),
            exit_code::SELF_CHECK_FIRST
        );
        // 出现在别的步骤上的 NetCheckFailed 按那一步处理
        assert_eq!(
            exit_code_for(
                Step::FdCheck,
                &ConfineError::NetCheckFailed { os_error: None }
            ),
            exit_code::FD_CHECK_FAILED
        );
    }

    #[test]
    fn sbx_005_the_mapping_reaches_every_self_check_code() {
        // REQ: SBX-001
        let mut reached = BTreeSet::new();
        for step in Step::ALL {
            reached.insert(step.fallback_code());
            for error in every_error() {
                reached.insert(exit_code_for(step, &error));
            }
        }
        let self_check: BTreeSet<i32> =
            (exit_code::SELF_CHECK_FIRST..=exit_code::SELF_CHECK_LAST).collect();
        assert_eq!(reached, self_check);
    }

    fn args(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    #[test]
    fn sbx_001_fixed_arguments_are_kind_and_exact_protocol_version() {
        let version = WORKER_PROTOCOL_VERSION.to_string();
        assert_eq!(
            parse_args(&args(&["selfcheck", &version])),
            applied(WorkerKind::Selfcheck)
        );
        for bad in [
            // 正式种类永远不接受“不施加沙箱”
            args(&["selfcheck", &version, "unconfined"]),
            args(&[]),
            args(&["selfcheck"]),
            args(&["selfcheck", &version, "extra"]),
            args(&["selfcheck", "0"]),
            args(&["selfcheck", &format!("0{version}")]),
            args(&["selfcheck", &format!("+{version}")]),
            args(&["selfcheck", &format!(" {version}")]),
            args(&["Selfcheck", &version]),
            args(&["", &version]),
            args(&[&version, "selfcheck"]),
        ] {
            assert_eq!(parse_args(&bad), Err(ArgsInvalid), "{bad:?}");
        }
    }

    #[cfg(not(feature = "test-kinds"))]
    #[test]
    fn sbx_001_production_builds_reject_test_kinds() {
        let version = WORKER_PROTOCOL_VERSION.to_string();
        assert_eq!(
            parse_args(&args(&["test_echo", &version])),
            Err(ArgsInvalid)
        );
        assert_eq!(
            parse_args(&args(&["test_echo", &version, "unconfined"])),
            Err(ArgsInvalid)
        );
    }

    #[cfg(feature = "test-kinds")]
    #[test]
    fn sbx_001_test_builds_accept_listed_test_kinds_only() {
        let version = WORKER_PROTOCOL_VERSION.to_string();
        let parsed = parse_args(&args(&["test_echo", &version])).expect("测试种类");
        assert_eq!(parsed.kind.as_str(), "test_echo");
        assert_eq!(parsed.confinement, Confinement::Applied);
        let plain = parse_args(&args(&["test_echo", &version, "unconfined"])).expect("不施加");
        assert_eq!(plain.confinement, Confinement::Unconfined);
        for bad in [
            "test_",
            "test_Echo",
            "echo",
            "test-echo",
            "test_no_such_kind",
            "test_exit_before_hello_256",
            "test_exit_after_task_007",
        ] {
            assert_eq!(
                parse_args(&args(&[bad, &version])),
                Err(ArgsInvalid),
                "{bad}"
            );
        }
        assert_eq!(
            parse_args(&args(&["test_echo", &version, "Unconfined"])),
            Err(ArgsInvalid)
        );
    }

    /// 正式种类都按标识接受（切片 8 起含 `yara`，ADR-0039 D92）；正式种类永远不接受“不施加沙箱”的第三个参数。
    // REQ: EXT-003
    // REQ: SBX-001
    #[test]
    fn ext_003_the_yara_kind_is_a_registered_production_kind() {
        let version = WORKER_PROTOCOL_VERSION.to_string();
        for registered in ["selfcheck", "text", "container", "image", "pdf", "yara"] {
            assert_eq!(
                parse_args(&args(&[registered, &version])),
                applied(parse_kind(registered).expect("种类"))
            );
        }
        assert_eq!(parse_kind("yara"), Ok(WorkerKind::Yara));
        assert_eq!(WorkerKind::Yara.as_str(), "yara");
        assert_eq!(
            parse_args(&args(&["yara", &version, "unconfined"])),
            Err(ArgsInvalid)
        );
        for bad in ["Yara", "yar", "yara2", ""] {
            assert_eq!(parse_kind(bad), Err(ArgsInvalid), "{bad}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn sbx_001_non_utf8_arguments_are_rejected() {
        use std::os::unix::ffi::OsStringExt;
        let bad = vec![
            OsString::from_vec(vec![0xff, b's']),
            OsString::from(WORKER_PROTOCOL_VERSION.to_string()),
        ];
        assert_eq!(parse_args(&bad), Err(ArgsInvalid));
    }
}
