//! 测试种类（`test-kinds` 特性；规范第 7.1、16.1 节）。生产核心的种类登记里没有它们，发布构建里也没有这个模块。
//!
//! 测试种类与正式种类走同一个启动序列（锁死、自检、`hello`）；另可加第三个固定参数 `unconfined`，跳过锁死与自检、
//! 在 `hello` 里如实报告未锁死（`locked = false`、`self_applied` 为空），供核心用不施加沙箱的启动函数联调。
//! 敌意种类绕开 worker 自己的会话状态机，直接写原始字节。违规之后它们一直读标准输入直到核心关闭它，然后以 0 退出
//! （核心应在那之前就已判定并终止它）。
//!
//! 下表是别的轨道（BR、E）写测试的依据。“预期”是核心应给出的结果；“容器”一列是核心的测试种类登记里应声明的
//! 容器类属性（能否回传子文件）。没有特别说明的种类在 `hello` 之后只接 `task`；名字带 probe 的只接 `probe`。
//!
//! | 种类 | 行为 | 预期（核心） |
//! |---|---|---|
//! | `test_echo` | 占位解析器：顺序取完全部输入，按纯文本切块产出 IR，`done.status = ok` | 成功（`done`） |
//! | `test_big_output` | 不取数，产出合成的块直到内容层停止线，`done` 带 `truncated` | 成功，质量含 `truncated` |
//! | `test_children` | 容器：回传至多 3 个合成子文件（受 `max_children`、`max_child_refs`、`max_child_bytes` 约束，超出的计入略去），再发 `ir-head`、`ir-refs`、`done ok` | 成功（登记为容器）；子文件随提交入队 |
//! | `test_child_from_noncontainer` | 与 `test_children` 相同 | 登记为非容器：`protocol_violation` |
//! | `test_child_over_budget` | 声明一个 `size = max_child_bytes + 1` 的子文件，不发数据 | `archive_limit` |
//! | `test_child_hash_mismatch` | 子文件声明的 SHA-256 与数据不符，其余照常 | `protocol_violation` |
//! | `test_child_short_data` | 声明 10 字节只发 5 字节，随即发 `done` | `protocol_violation` |
//! | `test_children_unhashed` | 容器：同 `test_children`，但 `child` 帧不带哈希（切片 5：流式解出的大成员） | 成功；核心边收边算、收完后转存 |
//! | `test_children_unhashed_lie` | 同上，但 `ir-refs` 里一个子文件的 SHA-256 是谎报的 | `protocol_violation` |
//! | `test_children_duplicate` | 容器：两个同名同内容的子文件（重复内容只追加出处、同名序号），第三个带 `name_raw`（GBK 的“报告.txt”）与 `modified` | 成功；两个重复内容只有一个文档 |
//! | `test_password_required` | 容器：发一个子文件、`ir-head`、`ir-refs`，`done.status = password_required`（质量含 `password_required`） | 任务记 `blocked`；IR 与子文件照常落库 |
//! | `test_password_required_head_only` | 容器：只有 `ir-head`（头部加密的容器），`done.status = password_required` | 任务记 `blocked`；结果行没有块 |
//! | `test_password_required_no_flag` | 同 `test_password_required_head_only`，但质量标记里没有 `password_required` | `protocol_violation` |
//! | `test_password_required_no_head` | 不发 `ir-head`，直接 `done.status = password_required` | `protocol_violation` |
//! | `test_password_index` | 容器：同 `test_children`，`done.password_index` 是最后一个候选的下标（`task.passwords` 为空时不带） | 成功；口令本里那一条记一次成功 |
//! | `test_password_index_blocked` | 同 `test_password_required`，另带 `done.password_index`（最后一个候选的下标） | 任务记 `blocked`；口令本里那一条记一次成功 |
//! | `test_password_index_lie` | 同 `test_children`，`done.password_index` 越界（候选数加一；没有候选时为 0） | `protocol_violation` |
//! | `test_redirect` | 取至多 8 字节看魔数，`done.status = redirect`（`PK\x03\x04` → `zip`，`%PDF` → `pdf`，其余 `text`） | 改派（`redirected`，不算尝试） |
//! | `test_redirect_after_output` | 发 `ir-head` 后再 `redirect` | `protocol_violation` |
//! | `test_lie_stats` | 同 `test_echo`，但 `done.stats.blocks` 多报 1 | `protocol_violation` |
//! | `test_lie_locked` | `hello` 谎报已锁死并已自施加全部措施（Linux：`landlock`、`seccomp`、`no_dump`，ABI 6），之后同 `test_echo` | 外部读回不一致：`sandbox_unavailable`，不发 `task` |
//! | `test_frame_too_long` | `task` 后写长度为 8 MiB + 1 的帧头 | `protocol_violation`（核心不分配） |
//! | `test_frame_4gib` | `task` 后写长度为 0xFFFFFFFF 的帧头 | `protocol_violation`（核心不分配） |
//! | `test_frame_zero_length` | `task` 后写长度为 0 的帧头 | `protocol_violation` |
//! | `test_frame_unknown_kind` | `task` 后写类型字节 0x7F 的帧 | `protocol_violation` |
//! | `test_frame_bad_json` | `task` 后发载荷为 `{` 的 `ir-head` | `protocol_violation` |
//! | `test_frame_unknown_field` | `task` 后发带未知字段的 `read` | `protocol_violation` |
//! | `test_frame_core_direction` | `task` 后发一个 `task` 帧（方向不符） | `protocol_violation` |
//! | `test_out_of_order` | `task` 后不发 `ir-head` 直接发 `ir-blocks` | `protocol_violation` |
//! | `test_frame_after_done` | 同 `test_echo`，`done` 之后再发一个 `ir-refs` | `protocol_violation` |
//! | `test_hello_twice` | 连发两个 `hello` | `worker_unavailable` |
//! | `test_frame_before_hello` | 发 `hello` 之前先发 `done` | `worker_unavailable` |
//! | `test_probe_result_from_task` | `task` 后发 `probe-result` | `protocol_violation` |
//! | `test_read_out_of_range` | 取 `offset = input_len`、`len = 1` | `protocol_violation` |
//! | `test_read_overflow` | 取 `offset = u64::MAX`、`len = 1 MiB`（加法溢出） | `protocol_violation` |
//! | `test_read_too_long` | 取 `len = 1 MiB + 1` | `protocol_violation` |
//! | `test_read_zero` | 取 `len = 0` | `protocol_violation` |
//! | `test_read_twice` | 连发两个 `read`，不等答复 | `protocol_violation` |
//! | `test_read_quota` | 轮流取各块（每次一块，避开缓存）直到超配额；输入至少 3 块 | `protocol_violation`（超配额） |
//! | `test_read_no_consume` | 取一段（至多 1 MiB）后不再读标准输入，挂起 | `timeout`（看门狗解开核心阻塞的写） |
//! | `test_ir_text_over_limit` | 发一块文本为 `max_block_text + 1` 字节的块（无视内容层限额） | `schema_invalid` |
//! | `test_ir_too_many_blocks` | 发 `max_blocks + 1` 个小块（供小 `max_blocks` 的测试用） | `schema_invalid` |
//! | `test_ir_forward_parent` | 块 0 的 `parent` 指向自己 | `schema_invalid` |
//! | `test_ir_nul` | 块文本含 NUL | `schema_invalid` |
//! | `test_ir_wrong_identity` | `ir-head` 的 SHA-256 与长度填别的文档 | `protocol_violation` |
//! | `test_output_flood` | 发 `ir-head` 后无视停止线不停地发 `ir-blocks`，不读标准输入 | `output_limit` |
//! | `test_stderr_flood` | 先往标准错误写 32 MiB（固定字节），再同 `test_echo` | 成功；`stderr_bytes` ≥ 32 MiB |
//! | `test_hang` | `task` 后睡眠不退出 | `timeout` |
//! | `test_hang_before_hello` | 不发 `hello`，睡眠不退出 | `worker_unavailable`（`hello` 超时） |
//! | `test_linger_after_done` | 同 `test_echo`，`done` 之后不读标准输入、不退出 | 成功；5 秒后被强杀 |
//! | `test_exit_before_hello_<码>` | `hello` 之前以该退出码结束（0–255，十进制无前导零） | 90 → `sandbox_unavailable`（记 `n` 缺失）；其余 → `worker_unavailable` |
//! | `test_exit_after_task_<码>` | 收到 `task` 后以该退出码结束 | 98 → `crashed`；99 → `memory_limit`；0 → `protocol_violation`；其余 → `crashed` |
//! | `test_thread_before_lock` | 锁死前建一个线程 | 不发 `hello`，以 `THREAD_COUNT_FAILED`（83）退出：`worker_unavailable` |
//! | `test_alloc_fail` | `task` 后做一次 16 TiB 的不可失败分配 | `memory_limit`（全局分配器接上后以 99 退出；之前是运行库的 abort） |
//! | `test_panic` | `task` 后 panic | `crashed`（钩子以 98 退出，不写标准错误） |
//! | `test_stack_overflow` | `task` 后无限递归 | `crashed`（由内核或运行库处理，不经保留码） |
//! | `test_access_violation` | `task` 后向空指针写（clairmap-platform 的崩溃探针） | `crashed` |
//! | `test_probe` | 与 `selfcheck` 相同的卷自检（只接 `probe`） | 自检照常 |
//! | `test_probe_short` | 只接 `probe`；`probe-result` 少一项 | 自检失败（查产品位置时 `sandbox_unavailable`；查其余根时未答复的根记 `error`） |

use std::io::{Read, Write};
use std::time::Duration;

use clairmap_contracts::ir::{
    BlockKind, ChildRef, ChildRelation, Locator, NameEncoding, QualityFlag, TextOrigin,
};
use clairmap_contracts::worker::{
    ChildHeader, Done, DoneStatus, FrameKind, Hello, IrBlocks, IrHead, MAX_FRAME_BYTES,
    MAX_READ_BYTES, MagicFamily, ProbeResult, ReadRequest, RootAccess, SelfApplied, Task,
    WireBlock,
};
use clairmap_platform::sandbox::confine;
use serde::Serialize;

use crate::emit::{Flow, IrEmitter, Summary};
use crate::frame::{Conn, ConnError};
use crate::input::sha256_hex;
use crate::protocol::{Outgoing, Role};
use crate::session::{
    self, done_from, parse_text, placeholder_head, probe_results, recv_task, send_done, send_hello,
};

/// 测试种类的行为。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Behavior {
    Echo,
    BigOutput,
    Children,
    ChildFromNoncontainer,
    ChildOverBudget,
    ChildHashMismatch,
    ChildShortData,
    ChildrenUnhashed,
    ChildrenUnhashedLie,
    ChildrenDuplicate,
    PasswordRequired,
    PasswordRequiredHeadOnly,
    PasswordRequiredNoFlag,
    PasswordRequiredNoHead,
    PasswordIndex,
    PasswordIndexBlocked,
    PasswordIndexLie,
    Redirect,
    RedirectAfterOutput,
    LieStats,
    LieLocked,
    FrameTooLong,
    Frame4Gib,
    FrameZeroLength,
    FrameUnknownKind,
    FrameBadJson,
    FrameUnknownField,
    FrameCoreDirection,
    OutOfOrder,
    FrameAfterDone,
    HelloTwice,
    FrameBeforeHello,
    ProbeResultFromTask,
    ReadOutOfRange,
    ReadOverflow,
    ReadTooLong,
    ReadZero,
    ReadTwice,
    ReadQuota,
    ReadNoConsume,
    IrTextOverLimit,
    IrTooManyBlocks,
    IrForwardParent,
    IrNul,
    IrWrongIdentity,
    OutputFlood,
    StderrFlood,
    Hang,
    HangBeforeHello,
    LingerAfterDone,
    ExitBeforeHello(u8),
    ExitAfterTask(u8),
    ThreadBeforeLock,
    AllocFail,
    Panic,
    StackOverflow,
    AccessViolation,
    Probe,
    ProbeShort,
}

/// 固定名字的测试种类。
pub(crate) const TABLE: &[(&str, Behavior)] = &[
    ("test_echo", Behavior::Echo),
    ("test_big_output", Behavior::BigOutput),
    ("test_children", Behavior::Children),
    (
        "test_child_from_noncontainer",
        Behavior::ChildFromNoncontainer,
    ),
    ("test_child_over_budget", Behavior::ChildOverBudget),
    ("test_child_hash_mismatch", Behavior::ChildHashMismatch),
    ("test_child_short_data", Behavior::ChildShortData),
    ("test_children_unhashed", Behavior::ChildrenUnhashed),
    ("test_children_unhashed_lie", Behavior::ChildrenUnhashedLie),
    ("test_children_duplicate", Behavior::ChildrenDuplicate),
    ("test_password_required", Behavior::PasswordRequired),
    (
        "test_password_required_head_only",
        Behavior::PasswordRequiredHeadOnly,
    ),
    (
        "test_password_required_no_flag",
        Behavior::PasswordRequiredNoFlag,
    ),
    (
        "test_password_required_no_head",
        Behavior::PasswordRequiredNoHead,
    ),
    ("test_password_index", Behavior::PasswordIndex),
    (
        "test_password_index_blocked",
        Behavior::PasswordIndexBlocked,
    ),
    ("test_password_index_lie", Behavior::PasswordIndexLie),
    ("test_redirect", Behavior::Redirect),
    ("test_redirect_after_output", Behavior::RedirectAfterOutput),
    ("test_lie_stats", Behavior::LieStats),
    ("test_lie_locked", Behavior::LieLocked),
    ("test_frame_too_long", Behavior::FrameTooLong),
    ("test_frame_4gib", Behavior::Frame4Gib),
    ("test_frame_zero_length", Behavior::FrameZeroLength),
    ("test_frame_unknown_kind", Behavior::FrameUnknownKind),
    ("test_frame_bad_json", Behavior::FrameBadJson),
    ("test_frame_unknown_field", Behavior::FrameUnknownField),
    ("test_frame_core_direction", Behavior::FrameCoreDirection),
    ("test_out_of_order", Behavior::OutOfOrder),
    ("test_frame_after_done", Behavior::FrameAfterDone),
    ("test_hello_twice", Behavior::HelloTwice),
    ("test_frame_before_hello", Behavior::FrameBeforeHello),
    ("test_probe_result_from_task", Behavior::ProbeResultFromTask),
    ("test_read_out_of_range", Behavior::ReadOutOfRange),
    ("test_read_overflow", Behavior::ReadOverflow),
    ("test_read_too_long", Behavior::ReadTooLong),
    ("test_read_zero", Behavior::ReadZero),
    ("test_read_twice", Behavior::ReadTwice),
    ("test_read_quota", Behavior::ReadQuota),
    ("test_read_no_consume", Behavior::ReadNoConsume),
    ("test_ir_text_over_limit", Behavior::IrTextOverLimit),
    ("test_ir_too_many_blocks", Behavior::IrTooManyBlocks),
    ("test_ir_forward_parent", Behavior::IrForwardParent),
    ("test_ir_nul", Behavior::IrNul),
    ("test_ir_wrong_identity", Behavior::IrWrongIdentity),
    ("test_output_flood", Behavior::OutputFlood),
    ("test_stderr_flood", Behavior::StderrFlood),
    ("test_hang", Behavior::Hang),
    ("test_hang_before_hello", Behavior::HangBeforeHello),
    ("test_linger_after_done", Behavior::LingerAfterDone),
    ("test_thread_before_lock", Behavior::ThreadBeforeLock),
    ("test_alloc_fail", Behavior::AllocFail),
    ("test_panic", Behavior::Panic),
    ("test_stack_overflow", Behavior::StackOverflow),
    ("test_access_violation", Behavior::AccessViolation),
    ("test_probe", Behavior::Probe),
    ("test_probe_short", Behavior::ProbeShort),
];

const EXIT_BEFORE_HELLO: &str = "test_exit_before_hello_";
const EXIT_AFTER_TASK: &str = "test_exit_after_task_";

/// 十进制 0–255，不接受前导零、正负号与空白。
fn parse_code(text: &str) -> Option<u8> {
    if text.is_empty() || (text.len() > 1 && text.starts_with('0')) {
        return None;
    }
    if !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// 按名字查测试种类。
pub(crate) fn lookup(name: &str) -> Option<Behavior> {
    if let Some((_, behavior)) = TABLE.iter().find(|(id, _)| *id == name) {
        return Some(*behavior);
    }
    if let Some(code) = name.strip_prefix(EXIT_BEFORE_HELLO) {
        return parse_code(code).map(Behavior::ExitBeforeHello);
    }
    if let Some(code) = name.strip_prefix(EXIT_AFTER_TASK) {
        return parse_code(code).map(Behavior::ExitAfterTask);
    }
    None
}

/// 在 `idle` 接受哪一种工作帧。
pub(crate) fn role(behavior: Behavior) -> Role {
    match behavior {
        Behavior::Probe | Behavior::ProbeShort => Role::Probe,
        _ => Role::Task,
    }
}

fn sleep_forever() -> ! {
    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
}

/// 预加载阶段（锁死之前）的动作。
pub(crate) fn before_lock(behavior: Behavior) {
    match behavior {
        Behavior::ExitBeforeHello(code) => confine::exit_reserved(i32::from(code)),
        Behavior::HangBeforeHello => sleep_forever(),
        Behavior::ThreadBeforeLock => crate::threads::spawn_parked(),
        _ => {}
    }
}

/// 改写要发的 `hello`（谎报）。
pub(crate) fn adjust_hello(behavior: Behavior, hello: &mut Hello) {
    if behavior == Behavior::LieLocked {
        hello.locked = true;
        if cfg!(target_os = "linux") {
            hello.self_applied = vec![
                SelfApplied::Landlock,
                SelfApplied::Seccomp,
                SelfApplied::NoDump,
            ];
            hello.landlock_abi = 6;
        }
    }
}

/// 写一帧原始 JSON（绕开状态机）。
fn raw_json<R: Read, W: Write, T: Serialize>(
    conn: &mut Conn<R, W>,
    kind: FrameKind,
    value: &T,
) -> Result<(), ConnError> {
    let payload = serde_json::to_vec(value).map_err(|_| ConnError::Broken)?;
    let len = u32::try_from(payload.len()).map_err(|_| ConnError::Broken)?;
    conn.raw_frame(len, kind.as_u8(), &payload)
}

/// 违规之后：读标准输入直到核心关闭它，然后正常退出。
fn after_violation<R: Read, W: Write>(conn: &mut Conn<R, W>, sent: Result<(), ConnError>) -> i32 {
    if sent.is_ok() {
        conn.drain();
    }
    0
}

fn paragraph(text: String, parent: Option<u32>) -> WireBlock {
    WireBlock {
        kind: BlockKind::Paragraph,
        text,
        locator: Locator::default(),
        parent,
        hidden: None,
        origin: TextOrigin::Native,
        confidence: None,
    }
}

/// 整个会话。返回退出码。
pub(crate) fn run(behavior: Behavior, hello: &Hello) -> i32 {
    let mut conn = session::open(role(behavior));
    run_on(&mut conn, behavior, hello)
}

/// 在给定的两端上跑整个会话（单元测试用内存替身）。
pub(crate) fn run_on<R: Read, W: Write>(
    conn: &mut Conn<R, W>,
    behavior: Behavior,
    hello: &Hello,
) -> i32 {
    match behavior {
        Behavior::HelloTwice => {
            let sent =
                send_hello(conn, hello).and_then(|()| raw_json(conn, FrameKind::Hello, hello));
            return after_violation(conn, sent);
        }
        Behavior::FrameBeforeHello => {
            let sent =
                raw_json(conn, FrameKind::Done, &failed()).and_then(|()| send_hello(conn, hello));
            return after_violation(conn, sent);
        }
        Behavior::Probe | Behavior::ProbeShort => {
            let result = send_hello(conn, hello)
                .and_then(|()| session::recv_probe(conn))
                .and_then(|probe| {
                    let mut results = probe_results(&probe);
                    if behavior == Behavior::ProbeShort {
                        results.pop();
                        return raw_json(conn, FrameKind::ProbeResult, &ProbeResult { results });
                    }
                    session::answer_probe(conn, results)
                });
            return session::exit_code(result);
        }
        _ => {}
    }
    let task = match send_hello(conn, hello).and_then(|()| recv_task(conn)) {
        Ok(task) => task,
        Err(error) => return session::exit_code(Err(error)),
    };
    with_task(conn, behavior, &task)
}

fn failed() -> Done {
    Done {
        status: DoneStatus::Failed,
        redirect_to: None,
        quality: Vec::new(),
        stats: Default::default(),
        warnings: Default::default(),
        password_index: None,
    }
}

/// 收到 `task` 之后的行为。
fn with_task<R: Read, W: Write>(conn: &mut Conn<R, W>, behavior: Behavior, task: &Task) -> i32 {
    let limits = task.limits;
    match behavior {
        Behavior::Echo | Behavior::LieLocked => {
            session::exit_code(parse_text(conn, task).and_then(|done| send_done(conn, &done)))
        }
        Behavior::StderrFlood => {
            flood_stderr(32 * 1024 * 1024);
            session::exit_code(parse_text(conn, task).and_then(|done| send_done(conn, &done)))
        }
        Behavior::LieStats => session::exit_code(parse_text(conn, task).and_then(|mut done| {
            done.stats.blocks = done.stats.blocks.wrapping_add(1);
            send_done(conn, &done)
        })),
        Behavior::FrameAfterDone => {
            let sent = parse_text(conn, task)
                .and_then(|done| send_done(conn, &done))
                .and_then(|()| conn.raw_frame(2, FrameKind::IrRefs.as_u8(), b"{}"));
            after_violation(conn, sent)
        }
        Behavior::LingerAfterDone => {
            let result = parse_text(conn, task).and_then(|done| send_done(conn, &done));
            if result.is_ok() {
                sleep_forever();
            }
            session::exit_code(result)
        }
        Behavior::BigOutput => session::exit_code(big_output(conn, task)),
        Behavior::Children | Behavior::ChildFromNoncontainer => {
            session::exit_code(children(conn, task))
        }
        // 切片 5（子文件发布与口令）：容器任务的各种形状，见 `container_run`。
        Behavior::ChildrenUnhashed | Behavior::ChildrenUnhashedLie => {
            let lie = behavior == Behavior::ChildrenUnhashedLie;
            session::exit_code(container_run(
                conn,
                task,
                &ContainerRun {
                    members: &synthetic_members(),
                    declared_hash: false,
                    head: true,
                    refs: true,
                    status: DoneStatus::Ok,
                    quality: Vec::new(),
                    password_index: None,
                    lie_ref_sha256: lie,
                },
            ))
        }
        Behavior::ChildrenDuplicate => session::exit_code(container_run(
            conn,
            task,
            &ContainerRun {
                members: &duplicate_members(),
                declared_hash: true,
                head: true,
                refs: true,
                status: DoneStatus::Ok,
                quality: Vec::new(),
                password_index: None,
                lie_ref_sha256: false,
            },
        )),
        Behavior::PasswordRequired => session::exit_code(container_run(
            conn,
            task,
            &ContainerRun {
                members: &synthetic_members()[..1],
                declared_hash: true,
                head: true,
                refs: true,
                status: DoneStatus::PasswordRequired,
                quality: vec![QualityFlag::PasswordRequired],
                password_index: None,
                lie_ref_sha256: false,
            },
        )),
        Behavior::PasswordRequiredHeadOnly | Behavior::PasswordRequiredNoFlag => {
            let flag = if behavior == Behavior::PasswordRequiredHeadOnly {
                vec![QualityFlag::PasswordRequired]
            } else {
                Vec::new()
            };
            session::exit_code(container_run(
                conn,
                task,
                &ContainerRun {
                    members: &[],
                    declared_hash: true,
                    head: true,
                    refs: true,
                    status: DoneStatus::PasswordRequired,
                    quality: flag,
                    password_index: None,
                    lie_ref_sha256: false,
                },
            ))
        }
        Behavior::PasswordRequiredNoHead => {
            // 没有 `ir-head` 就以 `password_required` 结束：worker 自己的连接层不会放行这种 `done`，所以绕开状态机
            // 原样写这一帧（故意违规，由核心判定），之后读标准输入直到核心关闭它。
            let mut done = done_from(
                DoneStatus::PasswordRequired,
                Summary {
                    stats: Default::default(),
                    warnings: Default::default(),
                    quality: Vec::new(),
                },
            );
            done.quality = vec![QualityFlag::PasswordRequired];
            let sent = raw_json(conn, FrameKind::Done, &done);
            after_violation(conn, sent)
        }
        Behavior::PasswordIndex | Behavior::PasswordIndexBlocked => {
            // 可用的候选口令：最后一个（`task.passwords` 为空时不带下标）。
            let last = task
                .passwords
                .as_deref()
                .and_then(<[String]>::last)
                .map(|_| task.passwords.as_deref().map_or(0, |list| list.len() - 1));
            let blocked = behavior == Behavior::PasswordIndexBlocked;
            session::exit_code(container_run(
                conn,
                task,
                &ContainerRun {
                    members: &synthetic_members()[..1],
                    declared_hash: true,
                    head: true,
                    refs: true,
                    status: if blocked {
                        DoneStatus::PasswordRequired
                    } else {
                        DoneStatus::Ok
                    },
                    quality: if blocked {
                        vec![QualityFlag::PasswordRequired]
                    } else {
                        Vec::new()
                    },
                    password_index: last.map(|index| index as u32),
                    lie_ref_sha256: false,
                },
            ))
        }
        Behavior::PasswordIndexLie => {
            // 越界的下标：候选数加一；没有候选时任何下标都越界。
            let count = task.passwords.as_deref().map_or(0, <[String]>::len);
            session::exit_code(container_run(
                conn,
                task,
                &ContainerRun {
                    members: &synthetic_members(),
                    declared_hash: true,
                    head: true,
                    refs: true,
                    status: DoneStatus::Ok,
                    quality: Vec::new(),
                    password_index: Some(count as u32),
                    lie_ref_sha256: false,
                },
            ))
        }
        Behavior::ChildOverBudget => {
            let header = ChildHeader {
                index: 0,
                size: limits.max_child_bytes.saturating_add(1),
                sha256: Some(sha256_hex(b"")),
            };
            let sent = raw_json(conn, FrameKind::Child, &header);
            after_violation(conn, sent)
        }
        Behavior::ChildHashMismatch => {
            let data = b"clairmap mismatched child\n";
            let header = ChildHeader {
                index: 0,
                size: data.len() as u64,
                sha256: Some(sha256_hex(b"something else")),
            };
            let sent = raw_json(conn, FrameKind::Child, &header)
                .and_then(|()| conn.raw_frame(data.len() as u32, FrameKind::Data.as_u8(), data))
                .and_then(|()| raw_json(conn, FrameKind::IrHead, &placeholder_head(task)))
                .and_then(|()| {
                    let done = Done {
                        status: DoneStatus::Ok,
                        ..failed()
                    };
                    raw_json(conn, FrameKind::Done, &done)
                });
            after_violation(conn, sent)
        }
        Behavior::ChildShortData => {
            let header = ChildHeader {
                index: 0,
                size: 10,
                sha256: Some(sha256_hex(b"0123456789")),
            };
            let sent = raw_json(conn, FrameKind::Child, &header)
                .and_then(|()| conn.raw_frame(5, FrameKind::Data.as_u8(), b"01234"))
                .and_then(|()| raw_json(conn, FrameKind::Done, &failed()));
            after_violation(conn, sent)
        }
        Behavior::Redirect => session::exit_code(redirect(conn, task)),
        Behavior::RedirectAfterOutput => {
            let done = Done {
                status: DoneStatus::Redirect,
                redirect_to: Some(MagicFamily::Zip),
                ..failed()
            };
            let sent = conn
                .send_json(Outgoing::IrHead, FrameKind::IrHead, &placeholder_head(task))
                .and_then(|()| raw_json(conn, FrameKind::Done, &done));
            after_violation(conn, sent)
        }
        Behavior::FrameTooLong => {
            let sent = conn.raw_frame(MAX_FRAME_BYTES + 1, FrameKind::IrBlocks.as_u8(), b"{");
            after_violation(conn, sent)
        }
        Behavior::Frame4Gib => {
            let sent = conn.raw_frame(u32::MAX, FrameKind::Data.as_u8(), b"x");
            after_violation(conn, sent)
        }
        Behavior::FrameZeroLength => {
            let sent = conn.raw_frame(0, FrameKind::IrHead.as_u8(), b"");
            after_violation(conn, sent)
        }
        Behavior::FrameUnknownKind => {
            let sent = conn.raw_frame(2, 0x7F, b"{}");
            after_violation(conn, sent)
        }
        Behavior::FrameBadJson => {
            let sent = conn.raw_frame(1, FrameKind::IrHead.as_u8(), b"{");
            after_violation(conn, sent)
        }
        Behavior::FrameUnknownField => {
            let payload = br#"{"offset":0,"len":1,"unexpected":true}"#;
            let sent = conn.raw_frame(payload.len() as u32, FrameKind::Read.as_u8(), payload);
            after_violation(conn, sent)
        }
        Behavior::FrameCoreDirection => {
            let sent = raw_json(conn, FrameKind::Task, task);
            after_violation(conn, sent)
        }
        Behavior::OutOfOrder => {
            let blocks = IrBlocks {
                first: 0,
                blocks: vec![paragraph("out of order".into(), None)],
            };
            let sent = raw_json(conn, FrameKind::IrBlocks, &blocks);
            after_violation(conn, sent)
        }
        Behavior::ProbeResultFromTask => {
            let result = ProbeResult {
                results: vec![RootAccess::Error],
            };
            let sent = raw_json(conn, FrameKind::ProbeResult, &result);
            after_violation(conn, sent)
        }
        Behavior::ReadOutOfRange => {
            let read = ReadRequest {
                offset: task.input_len,
                len: 1,
            };
            let sent = raw_json(conn, FrameKind::Read, &read);
            after_violation(conn, sent)
        }
        Behavior::ReadOverflow => {
            let read = ReadRequest {
                offset: u64::MAX,
                len: MAX_READ_BYTES,
            };
            let sent = raw_json(conn, FrameKind::Read, &read);
            after_violation(conn, sent)
        }
        Behavior::ReadTooLong => {
            let read = ReadRequest {
                offset: 0,
                len: MAX_READ_BYTES + 1,
            };
            let sent = raw_json(conn, FrameKind::Read, &read);
            after_violation(conn, sent)
        }
        Behavior::ReadZero => {
            let sent = raw_json(conn, FrameKind::Read, &ReadRequest { offset: 0, len: 0 });
            after_violation(conn, sent)
        }
        Behavior::ReadTwice => {
            let read = ReadRequest { offset: 0, len: 1 };
            let sent = raw_json(conn, FrameKind::Read, &read)
                .and_then(|()| raw_json(conn, FrameKind::Read, &read));
            after_violation(conn, sent)
        }
        Behavior::ReadQuota => session::exit_code(read_quota(conn, task)),
        Behavior::ReadNoConsume => {
            let len = task.input_len.clamp(1, u64::from(MAX_READ_BYTES)) as u32;
            let sent = raw_json(conn, FrameKind::Read, &ReadRequest { offset: 0, len });
            if sent.is_ok() {
                sleep_forever();
            }
            session::exit_code(sent)
        }
        Behavior::IrTextOverLimit => {
            let text = "x".repeat(limits.max_block_text as usize + 1);
            let sent = send_raw_blocks(conn, task, vec![paragraph(text, None)]);
            after_violation(conn, sent)
        }
        Behavior::IrTooManyBlocks => {
            let count = limits.max_blocks.saturating_add(1).min(10_000_000);
            let blocks = (0..count)
                .map(|i| paragraph(format!("{i}"), None))
                .collect();
            let sent = send_raw_blocks(conn, task, blocks);
            after_violation(conn, sent)
        }
        Behavior::IrForwardParent => {
            let sent = send_raw_blocks(conn, task, vec![paragraph("self".into(), Some(0))]);
            after_violation(conn, sent)
        }
        Behavior::IrNul => {
            let sent = send_raw_blocks(conn, task, vec![paragraph("a\0b".into(), None)]);
            after_violation(conn, sent)
        }
        Behavior::IrWrongIdentity => {
            let mut head: IrHead = placeholder_head(task);
            head.sha256 = sha256_hex(b"another document");
            head.size = task.input_len.wrapping_add(1);
            let sent = conn.send_json(Outgoing::IrHead, FrameKind::IrHead, &head);
            after_violation(conn, sent)
        }
        Behavior::OutputFlood => session::exit_code(output_flood(conn, task)),
        Behavior::Hang => sleep_forever(),
        Behavior::ExitAfterTask(code) => confine::exit_reserved(i32::from(code)),
        Behavior::AllocFail => alloc_fail(),
        Behavior::Panic => panic!("测试种类 test_panic"),
        Behavior::StackOverflow => {
            let depth = recurse(0);
            i32::from(depth == 0)
        }
        Behavior::AccessViolation => access_violation(),
        // 在 hello 之前或会话开头就处理掉了
        Behavior::HelloTwice
        | Behavior::FrameBeforeHello
        | Behavior::Probe
        | Behavior::ProbeShort
        | Behavior::ExitBeforeHello(_)
        | Behavior::HangBeforeHello
        | Behavior::ThreadBeforeLock => session::EXIT_SESSION_BROKEN,
    }
}

/// 往标准错误写固定字节。写失败就停。
fn flood_stderr(total: usize) {
    let chunk = [b'x'; 64 * 1024];
    let mut stderr = std::io::stderr().lock();
    let mut written = 0;
    while written < total {
        if stderr.write_all(&chunk).is_err() {
            return;
        }
        written += chunk.len();
    }
    let _ = stderr.flush();
}

/// 无视内容层限额：发 `ir-head` 与一批原样的块（经状态机，帧序合法），再发 `done ok`。
fn send_raw_blocks<R: Read, W: Write>(
    conn: &mut Conn<R, W>,
    task: &Task,
    blocks: Vec<WireBlock>,
) -> Result<(), ConnError> {
    conn.send_json(Outgoing::IrHead, FrameKind::IrHead, &placeholder_head(task))?;
    let cap = conn.max_frame() as usize;
    let mut first = 0_u32;
    let mut batch = Vec::new();
    let mut size = 64;
    let total = blocks.len();
    for (i, block) in blocks.into_iter().enumerate() {
        size += serde_json::to_vec(&block).map_or(0, |json| json.len() + 1);
        batch.push(block);
        if size >= cap / 2 || i + 1 == total {
            let count = batch.len() as u32;
            let frame = IrBlocks {
                first,
                blocks: std::mem::take(&mut batch),
            };
            conn.send_json(Outgoing::IrBlocks, FrameKind::IrBlocks, &frame)?;
            first += count;
            size = 64;
        }
    }
    let mut done = failed();
    done.status = DoneStatus::Ok;
    done.stats.blocks = first;
    send_done(conn, &done)
}

/// 合成的大输出：直到内容层停止线。
fn big_output<R: Read, W: Write>(conn: &mut Conn<R, W>, task: &Task) -> Result<(), ConnError> {
    conn.send_json(Outgoing::IrHead, FrameKind::IrHead, &placeholder_head(task))?;
    let mut emitter = IrEmitter::new(&task.limits);
    let filler = "x".repeat(1000);
    for i in 0..u32::MAX {
        let block = paragraph(format!("synthetic block {i} {filler}"), None);
        if emitter.push(conn, block)? == Flow::Stop {
            break;
        }
    }
    let summary = emitter.finish(conn)?;
    send_done(conn, &done_from(DoneStatus::Ok, summary))
}

/// 容器：回传至多 3 个合成子文件，再发 IR。
fn children<R: Read, W: Write>(conn: &mut Conn<R, W>, task: &Task) -> Result<(), ConnError> {
    let limits = task.limits;
    let max_count = limits.max_children.min(limits.max_child_refs);
    let frame_cap = conn.max_frame() as usize;
    let mut refs = Vec::new();
    let mut used_bytes = 0_u64;
    let (mut omitted, mut omitted_bytes) = (0_u32, 0_u64);
    for i in 0..3_usize {
        let content = format!("clairmap test child {i}\n")
            .repeat(i + 1)
            .into_bytes();
        let size = content.len() as u64;
        let index = u32::try_from(refs.len()).map_err(|_| ConnError::Broken)?;
        if index >= max_count || used_bytes.saturating_add(size) > limits.max_child_bytes {
            omitted += 1;
            omitted_bytes += size;
            continue;
        }
        let sha256 = sha256_hex(&content);
        conn.send_json(
            Outgoing::Child { size },
            FrameKind::Child,
            &ChildHeader {
                index,
                size,
                sha256: Some(sha256.clone()),
            },
        )?;
        for piece in content.chunks(frame_cap.max(1)) {
            conn.send(
                Outgoing::Data {
                    len: piece.len() as u32,
                },
                FrameKind::Data,
                piece,
            )?;
        }
        used_bytes += size;
        refs.push(ChildRef {
            name: format!("child-{i}.txt"),
            sha256,
            size,
            relation: ChildRelation::ArchiveMember,
            name_raw: None,
            name_encoding: None,
            modified: None,
        });
    }
    conn.send_json(Outgoing::IrHead, FrameKind::IrHead, &placeholder_head(task))?;
    let mut emitter = IrEmitter::new(&limits);
    emitter.note_children(refs.len() as u32, omitted, omitted_bytes);
    emitter.refs(conn, refs, Vec::new())?;
    let summary = emitter.finish(conn)?;
    send_done(conn, &done_from(DoneStatus::Ok, summary))
}

/// 切片 5 的容器测试种类共用的一个成员。
struct Member {
    name: &'static str,
    content: Vec<u8>,
    name_raw: Option<Vec<u8>>,
    name_encoding: Option<NameEncoding>,
    modified: Option<i64>,
}

/// 与 `test_children` 相同的三个合成子文件。
fn synthetic_members() -> [Member; 3] {
    [
        Member {
            name: "child-0.txt",
            content: b"clairmap test child 0\n".to_vec(),
            name_raw: None,
            name_encoding: None,
            modified: None,
        },
        Member {
            name: "child-1.txt",
            content: b"clairmap test child 1\n".repeat(2),
            name_raw: None,
            name_encoding: None,
            modified: None,
        },
        Member {
            name: "child-2.txt",
            content: b"clairmap test child 2\n".repeat(3),
            name_raw: None,
            name_encoding: None,
            modified: None,
        },
    ]
}

/// 两个同名同内容的子文件（重复内容、同名序号）与一个带 `name_raw`（GBK 的“报告.txt”）和 `modified` 的子文件。
fn duplicate_members() -> [Member; 3] {
    let gbk = [0xB1, 0xA8, 0xB8, 0xE6, 0x2E, 0x74, 0x78, 0x74];
    [
        Member {
            name: "dup.bin",
            content: b"clairmap duplicate member\n".to_vec(),
            name_raw: None,
            name_encoding: None,
            modified: None,
        },
        Member {
            name: "dup.bin",
            content: b"clairmap duplicate member\n".to_vec(),
            name_raw: None,
            name_encoding: None,
            modified: None,
        },
        Member {
            name: "报告.txt",
            content: "clairmap gbk named member\n".as_bytes().to_vec(),
            name_raw: Some(gbk.to_vec()),
            name_encoding: Some(NameEncoding::Gb18030),
            modified: Some(1_700_000_000_000),
        },
    ]
}

/// 一次容器任务怎么发（切片 5 的测试种类共用）。
struct ContainerRun<'a> {
    members: &'a [Member],
    /// `child` 帧带不带声明的哈希。
    declared_hash: bool,
    /// 发不发 `ir-head`。
    head: bool,
    /// 发不发 `ir-refs`。
    refs: bool,
    status: DoneStatus,
    quality: Vec<QualityFlag>,
    password_index: Option<u32>,
    /// `ir-refs` 里的 SHA-256 全部谎报。
    lie_ref_sha256: bool,
}

/// 按 [`ContainerRun`] 发 `child` 帧（受 `max_children`、`max_child_refs`、`max_child_bytes` 约束，超出的计入略去）、
/// `ir-head`、`ir-refs` 与 `done`。
fn container_run<R: Read, W: Write>(
    conn: &mut Conn<R, W>,
    task: &Task,
    run: &ContainerRun<'_>,
) -> Result<(), ConnError> {
    let limits = task.limits;
    let max_count = limits.max_children.min(limits.max_child_refs);
    let frame_cap = conn.max_frame() as usize;
    let mut refs = Vec::new();
    let mut used_bytes = 0_u64;
    let (mut omitted, mut omitted_bytes) = (0_u32, 0_u64);
    for member in run.members {
        let size = member.content.len() as u64;
        let index = u32::try_from(refs.len()).map_err(|_| ConnError::Broken)?;
        if index >= max_count || used_bytes.saturating_add(size) > limits.max_child_bytes {
            omitted += 1;
            omitted_bytes += size;
            continue;
        }
        let sha256 = sha256_hex(&member.content);
        conn.send_json(
            Outgoing::Child { size },
            FrameKind::Child,
            &ChildHeader {
                index,
                size,
                sha256: run.declared_hash.then(|| sha256.clone()),
            },
        )?;
        for piece in member.content.chunks(frame_cap.max(1)) {
            conn.send(
                Outgoing::Data {
                    len: piece.len() as u32,
                },
                FrameKind::Data,
                piece,
            )?;
        }
        used_bytes += size;
        refs.push(ChildRef {
            name: member.name.to_string(),
            sha256: if run.lie_ref_sha256 {
                sha256_hex(b"lied about")
            } else {
                sha256
            },
            size,
            relation: ChildRelation::ArchiveMember,
            name_raw: member
                .name_raw
                .as_deref()
                .map(crate::kinds::container::emit::base64),
            name_encoding: member.name_encoding,
            modified: member.modified,
        });
    }
    if run.head {
        conn.send_json(Outgoing::IrHead, FrameKind::IrHead, &placeholder_head(task))?;
    }
    let mut emitter = IrEmitter::new(&limits);
    emitter.note_children(refs.len() as u32, omitted, omitted_bytes);
    if run.refs {
        emitter.refs(conn, refs, Vec::new())?;
    }
    let summary = emitter.finish(conn)?;
    let mut done = done_from(run.status, summary);
    for flag in &run.quality {
        if !done.quality.contains(flag) {
            done.quality.push(*flag);
        }
    }
    done.password_index = run.password_index;
    send_done(conn, &done)
}

/// 看魔数，请求改派。
fn redirect<R: Read, W: Write>(conn: &mut Conn<R, W>, task: &Task) -> Result<(), ConnError> {
    let head = if task.input_len == 0 {
        Vec::new()
    } else {
        let len = task.input_len.min(8).min(u64::from(task.limits.max_read)) as u32;
        conn.read_input(0, len)?
    };
    let family = if head.starts_with(b"PK\x03\x04") {
        MagicFamily::Zip
    } else if head.starts_with(b"%PDF") {
        MagicFamily::Pdf
    } else {
        MagicFamily::Text
    };
    let done = Done {
        status: DoneStatus::Redirect,
        redirect_to: Some(family),
        ..failed()
    };
    send_done(conn, &done)
}

/// 轮流取各块，直到被核心终止（超配额）或读写失败。
fn read_quota<R: Read, W: Write>(conn: &mut Conn<R, W>, task: &Task) -> Result<(), ConnError> {
    let block = u64::from(task.read_block.max(1));
    let blocks = task.input_len.div_ceil(block).max(1);
    let max_read = u64::from(task.limits.max_read.min(MAX_READ_BYTES));
    for i in 0..u64::MAX {
        let offset = (i % blocks) * block;
        let len = block
            .min(max_read)
            .min(task.input_len.saturating_sub(offset))
            .max(1) as u32;
        conn.read_input(offset, len)?;
    }
    Ok(())
}

/// 无视停止线不停地发块，不读标准输入。
fn output_flood<R: Read, W: Write>(conn: &mut Conn<R, W>, task: &Task) -> Result<(), ConnError> {
    conn.send_json(Outgoing::IrHead, FrameKind::IrHead, &placeholder_head(task))?;
    let cap = (conn.max_frame() as usize).min(1024 * 1024);
    let text = "y".repeat(cap.saturating_sub(256).clamp(1, 64 * 1024));
    let per_frame = (cap / (text.len() + 128)).max(1);
    let mut first = 0_u32;
    loop {
        let frame = IrBlocks {
            first,
            blocks: (0..per_frame)
                .map(|_| paragraph(text.clone(), None))
                .collect(),
        };
        conn.send_json(Outgoing::IrBlocks, FrameKind::IrBlocks, &frame)?;
        first = first.wrapping_add(per_frame as u32);
    }
}

/// 一次不可失败的 16 TiB 分配。
fn alloc_fail() -> i32 {
    let buffer: Vec<u8> = Vec::with_capacity(1 << 44);
    std::hint::black_box(&buffer);
    i32::from(buffer.capacity() == 0)
}

/// 无限递归直到栈溢出。
fn recurse(depth: u64) -> u64 {
    let frame = std::hint::black_box([depth; 64]);
    if depth == u64::MAX {
        return frame[0];
    }
    recurse(depth + 1).wrapping_add(frame[1])
}

/// 向空指针写（clairmap-platform 的崩溃探针，本 crate 不写 unsafe）。
fn access_violation() -> ! {
    #[cfg(windows)]
    {
        clairmap_platform::win::probe::access_violation()
    }
    #[cfg(unix)]
    {
        clairmap_platform::unix::probe::access_violation()
    }
}

/// 保留退出码在表里的取值都能用 `test_exit_*` 种类产生。
#[cfg(test)]
pub(crate) fn every_reserved_code() -> impl Iterator<Item = u8> {
    clairmap_contracts::worker::exit_code::ALL
        .into_iter()
        .map(|code| u8::try_from(code).expect("保留码小于 256"))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use clairmap_contracts::worker::{FrameHeader, TestKind, WorkerKind};

    use super::*;
    use crate::session::tests::task_for;

    #[test]
    fn sbx_001_every_listed_test_kind_has_a_contract_shaped_name() {
        let mut names: Vec<&str> = TABLE.iter().map(|(name, _)| *name).collect();
        let total = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), total, "名字重复");
        for (name, behavior) in TABLE {
            assert!(TestKind::new(*name).is_ok(), "{name}");
            assert_eq!(lookup(name), Some(*behavior));
            // 文档表里列了它
            assert!(
                include_str!("test.rs").contains(&format!("| `{name}` |")),
                "{name} 不在文档表里"
            );
        }
        for code in every_reserved_code().chain([0, 1, 255]) {
            for prefix in [EXIT_BEFORE_HELLO, EXIT_AFTER_TASK] {
                let name = format!("{prefix}{code}");
                assert!(TestKind::new(name.as_str()).is_ok(), "{name}");
                assert!(lookup(&name).is_some(), "{name}");
            }
        }
        for bad in [
            "test_exit_before_hello_",
            "test_exit_before_hello_256",
            "test_exit_before_hello_01",
            "test_exit_after_task_-1",
            "test_exit_after_task_+1",
            "test_nope",
        ] {
            assert_eq!(lookup(bad), None, "{bad}");
        }
    }

    fn encode(kind: FrameKind, payload: &[u8]) -> Vec<u8> {
        let mut out = FrameHeader {
            kind,
            len: payload.len() as u32,
        }
        .encode()
        .to_vec();
        out.extend_from_slice(payload);
        out
    }

    fn hello(name: &str) -> Hello {
        crate::startup::unconfined_hello(&WorkerKind::Test(TestKind::new(name).expect("种类")))
    }

    /// 在内存里跑一个测试种类，返回它写出的原始字节。
    fn run_memory(name: &str, task: &Task, data: &[&[u8]]) -> Vec<u8> {
        let behavior = lookup(name).expect("种类");
        let mut core = encode(FrameKind::Task, &serde_json::to_vec(task).expect("task"));
        for piece in data {
            core.extend(encode(FrameKind::Data, piece));
        }
        let mut out = Vec::new();
        let mut conn = Conn::new(Cursor::new(core), &mut out, role(behavior));
        let _ = run_on(&mut conn, behavior, &hello(name));
        out
    }

    #[test]
    fn sbx_006_hostile_header_kinds_write_exactly_the_bad_header() {
        let task = task_for(b"abc");
        for (name, expected) in [
            ("test_frame_too_long", (MAX_FRAME_BYTES + 1, 0x07)),
            ("test_frame_4gib", (u32::MAX, 0x04)),
            ("test_frame_zero_length", (0, 0x06)),
            ("test_frame_unknown_kind", (2, 0x7F)),
        ] {
            let out = run_memory(name, &task, &[]);
            // hello 帧之后紧跟着那个帧头
            let hello_len = u32::from_le_bytes(out[..4].try_into().expect("长度")) as usize;
            let rest = &out[5 + hello_len..];
            let len = u32::from_le_bytes(rest[..4].try_into().expect("长度"));
            assert_eq!((len, rest[4]), expected, "{name}");
        }
    }

    #[test]
    fn sbx_005_children_respect_the_budget_and_match_their_refs() {
        let mut task = task_for(b"");
        task.limits.max_children = 2;
        let out = run_memory("test_children", &task, &[]);
        let mut rest = &out[..];
        let mut kinds = Vec::new();
        let mut headers = Vec::new();
        let mut refs = None;
        let mut done = None;
        while !rest.is_empty() {
            let header = FrameHeader::decode(rest[..5].try_into().expect("帧头"), MAX_FRAME_BYTES)
                .expect("帧头");
            let payload = &rest[5..5 + header.len as usize];
            kinds.push(header.kind);
            match header.kind {
                FrameKind::Child => {
                    headers.push(serde_json::from_slice::<ChildHeader>(payload).expect("child"))
                }
                FrameKind::IrRefs => {
                    refs = Some(
                        serde_json::from_slice::<clairmap_contracts::worker::IrRefs>(payload)
                            .expect("refs"),
                    );
                }
                FrameKind::Done => {
                    done = Some(serde_json::from_slice::<Done>(payload).expect("done"))
                }
                _ => {}
            }
            rest = &rest[5 + header.len as usize..];
        }
        assert_eq!(headers.len(), 2);
        assert_eq!(headers[0].index, 0);
        assert_eq!(headers[1].index, 1);
        let refs = refs.expect("ir-refs");
        assert_eq!(refs.children.len(), 2);
        for (header, child) in headers.iter().zip(&refs.children) {
            assert_eq!(header.sha256.as_deref(), Some(child.sha256.as_str()));
            assert_eq!(header.size, child.size);
        }
        let done = done.expect("done");
        assert_eq!(done.stats.children, 2);
        assert_eq!(done.stats.omitted_children, 1);
        assert!(
            done.quality
                .contains(&clairmap_contracts::ir::QualityFlag::Truncated)
        );
    }

    #[test]
    fn sbx_006_lie_stats_overstates_the_block_count() {
        let input = b"one\ntwo\n";
        let out = run_memory("test_lie_stats", &task_for(input), &[input]);
        let mut rest = &out[..];
        let mut blocks = 0;
        let mut done = None;
        while !rest.is_empty() {
            let header = FrameHeader::decode(rest[..5].try_into().expect("帧头"), MAX_FRAME_BYTES)
                .expect("帧头");
            let payload = &rest[5..5 + header.len as usize];
            match header.kind {
                FrameKind::IrBlocks => {
                    blocks += serde_json::from_slice::<IrBlocks>(payload)
                        .expect("blocks")
                        .blocks
                        .len();
                }
                FrameKind::Done => {
                    done = Some(serde_json::from_slice::<Done>(payload).expect("done"))
                }
                _ => {}
            }
            rest = &rest[5 + header.len as usize..];
        }
        assert_eq!(done.expect("done").stats.blocks as usize, blocks + 1);
    }

    /// 把 worker 写出的字节拆成帧：`(类型, 载荷)`。
    fn frames_of(out: &[u8]) -> Vec<(FrameKind, Vec<u8>)> {
        let mut rest = out;
        let mut frames = Vec::new();
        while !rest.is_empty() {
            let header = FrameHeader::decode(rest[..5].try_into().expect("帧头"), MAX_FRAME_BYTES)
                .expect("帧头");
            frames.push((header.kind, rest[5..5 + header.len as usize].to_vec()));
            rest = &rest[5 + header.len as usize..];
        }
        frames
    }

    fn of_kind<T: serde::de::DeserializeOwned>(
        frames: &[(FrameKind, Vec<u8>)],
        kind: FrameKind,
    ) -> T {
        let (_, payload) = frames
            .iter()
            .rev()
            .find(|(frame, _)| *frame == kind)
            .unwrap_or_else(|| panic!("没有 {kind:?} 帧"));
        serde_json::from_slice(payload).expect("载荷")
    }

    // REQ: ING-009（切片 5 的容器测试种类发出的形状：不带哈希的 child、谎报哈希的引用、重复成员与带原始字节的 GBK 名字、
    //       `password_required` 带 / 不带 ir-head 与质量标记、口令下标；核心一侧的会话与端到端测试靠它们）
    #[test]
    fn ing_009_container_test_kinds_emit_the_shapes_the_core_tests_need() {
        let task = task_for(b"");
        let mut with_passwords = task.clone();
        with_passwords.passwords = Some(vec!["first".into(), "second".into()]);
        let kinds = |name: &str| {
            frames_of(&run_memory(name, &task, &[]))
                .iter()
                .map(|(kind, _)| *kind)
                .collect::<Vec<_>>()
        };
        use clairmap_contracts::worker::IrRefs;

        // 不带哈希：`child` 帧没有 sha256，引用里是真实哈希；以 ok 结束。
        assert_eq!(
            kinds("test_children_unhashed"),
            [
                FrameKind::Hello,
                FrameKind::Child,
                FrameKind::Data,
                FrameKind::Child,
                FrameKind::Data,
                FrameKind::Child,
                FrameKind::Data,
                FrameKind::IrHead,
                FrameKind::IrRefs,
                FrameKind::Done
            ]
        );
        let frames = frames_of(&run_memory("test_children_unhashed", &task, &[]));
        for (_, payload) in frames.iter().filter(|(kind, _)| *kind == FrameKind::Child) {
            let header: ChildHeader = serde_json::from_slice(payload).expect("child");
            assert_eq!(header.sha256, None, "不带哈希");
        }
        let refs: IrRefs = of_kind(&frames, FrameKind::IrRefs);
        assert_eq!(refs.children.len(), 3);
        assert_eq!(refs.children[0].name, "child-0.txt");
        assert_eq!(
            refs.children[0].sha256,
            sha256_hex(synthetic_members()[0].content.as_slice())
        );
        assert_eq!(refs.children[0].size, 22);
        let done: Done = of_kind(&frames, FrameKind::Done);
        assert_eq!(done.status, DoneStatus::Ok);
        assert!(done.quality.is_empty());
        assert_eq!(done.password_index, None);

        // 谎报哈希：`child` 帧同样不带哈希，引用里的哈希写成另一份内容的（核心边收边算，对不上就拒收）。
        let frames = frames_of(&run_memory("test_children_unhashed_lie", &task, &[]));
        let header: ChildHeader = of_kind(&frames, FrameKind::Child);
        assert_eq!(header.sha256, None);
        let refs: IrRefs = of_kind(&frames, FrameKind::IrRefs);
        assert_eq!(refs.children[0].sha256, sha256_hex(b"lied about"));
        assert_ne!(
            refs.children[0].sha256,
            sha256_hex(synthetic_members()[0].content.as_slice())
        );

        // 重复成员与 GBK 名字：两个同名同内容的成员，一个带原始字节（Base64）与编码。
        let frames = frames_of(&run_memory("test_children_duplicate", &task, &[]));
        let refs: IrRefs = of_kind(&frames, FrameKind::IrRefs);
        assert_eq!(refs.children.len(), 3);
        assert_eq!(
            (&refs.children[0].name, &refs.children[1].name),
            (&"dup.bin".to_string(), &"dup.bin".to_string())
        );
        assert_eq!(refs.children[0].sha256, refs.children[1].sha256);
        assert!(refs.children[0].name_raw.is_none() && refs.children[1].name_raw.is_none());
        let named = &refs.children[2];
        assert_eq!(named.name, "报告.txt");
        assert_eq!(named.name_encoding, Some(NameEncoding::Gb18030));
        assert_eq!(
            named.name_raw,
            Some(crate::kinds::container::emit::base64(&[
                0xB1, 0xA8, 0xB8, 0xE6, 0x2E, 0x74, 0x78, 0x74
            ]))
        );
        assert_eq!(named.modified, Some(1_700_000_000_000));

        // `password_required`：带子文件、只有头部、没带质量标记（核心补）、没有 ir-head（done 直接跟在 hello 后面）。
        let frames = frames_of(&run_memory("test_password_required", &task, &[]));
        assert_eq!(
            frames.iter().map(|(kind, _)| *kind).collect::<Vec<_>>(),
            [
                FrameKind::Hello,
                FrameKind::Child,
                FrameKind::Data,
                FrameKind::IrHead,
                FrameKind::IrRefs,
                FrameKind::Done
            ]
        );
        let done: Done = of_kind(&frames, FrameKind::Done);
        assert_eq!(done.status, DoneStatus::PasswordRequired);
        assert_eq!(done.quality, [QualityFlag::PasswordRequired]);
        let done: Done = of_kind(
            &frames_of(&run_memory("test_password_required_head_only", &task, &[])),
            FrameKind::Done,
        );
        assert_eq!(
            (done.status, done.quality),
            (
                DoneStatus::PasswordRequired,
                vec![QualityFlag::PasswordRequired]
            )
        );
        let done: Done = of_kind(
            &frames_of(&run_memory("test_password_required_no_flag", &task, &[])),
            FrameKind::Done,
        );
        assert!(done.quality.is_empty());
        assert_eq!(
            kinds("test_password_required_no_head"),
            [FrameKind::Hello, FrameKind::Done]
        );

        // 口令下标：最后一个候选；没有候选时不带；`blocked` 也带；越界的是候选数。
        let done: Done = of_kind(
            &frames_of(&run_memory("test_password_index", &with_passwords, &[])),
            FrameKind::Done,
        );
        assert_eq!(
            (done.status, done.password_index),
            (DoneStatus::Ok, Some(1))
        );
        let done: Done = of_kind(
            &frames_of(&run_memory("test_password_index", &task, &[])),
            FrameKind::Done,
        );
        assert_eq!(done.password_index, None);
        let done: Done = of_kind(
            &frames_of(&run_memory(
                "test_password_index_blocked",
                &with_passwords,
                &[],
            )),
            FrameKind::Done,
        );
        assert_eq!(
            (done.status, done.password_index),
            (DoneStatus::PasswordRequired, Some(1))
        );
        let done: Done = of_kind(
            &frames_of(&run_memory("test_password_index_lie", &with_passwords, &[])),
            FrameKind::Done,
        );
        assert_eq!(done.password_index, Some(2));
        // worker 的调试输出里没有口令本身。
        let text = format!("{with_passwords:?}");
        assert!(
            !text.contains("first") && !text.contains("second"),
            "{text}"
        );
    }

    #[test]
    fn sbx_001_lie_locked_claims_a_lock_it_does_not_have() {
        let mut lying = hello("test_lie_locked");
        assert!(!lying.locked);
        adjust_hello(Behavior::LieLocked, &mut lying);
        assert!(lying.locked);
        let mut honest = hello("test_echo");
        adjust_hello(Behavior::Echo, &mut honest);
        assert!(!honest.locked);
    }
}
