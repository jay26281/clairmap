//! worker 一侧的会话状态机（规范第 8.4 节）。纯逻辑，不做 I/O。
//!
//! 核心一侧有同一张表的严格实现（轨道 BR-1）；worker 这一份的用途是“自己不发违规的帧”：每发一帧、每收一帧之前
//! 先问状态机，不允许就不发（发了核心也会判 `protocol_violation`）。敌意测试种类故意绕开它，直接写原始字节。
//!
//! 状态与核心的表一一对应：`starting` → `idle` → `working` / `probing` → … → `closing`；`reading` 与 `child_data`
//! 是挂在 `working`、`emitting`、`refs` 上的子状态，结束后回到原状态；`child_data` 里也可以 `read`（成员比输入缓存大时
//! 边取数边解压边发，`child_reading`），答复后回到 `child_data`（切片 5 第五轮）。`planning` 挂在 `working`、`emitting` 上：
//! 发出 `ocr-plan` 后只能收一个 `ocr-cache`，收到后回到原状态；每个任务最多一次（切片 7，ADR-0038 D86）。
//! `classified` 是 `yara` 种类自己的阶段（切片 8，ADR-0039 D92）：`working` 下发过 `classified` 之后只能以 `ok` 或 `failed`
//! 的 `done` 结束——不能再取数、不能再发第二个 `classified`。

use clairmap_contracts::worker::{DoneStatus, MAX_READ_BYTES};

/// 这个 worker 在 `idle` 状态接受哪一种工作帧（规范第 8.3 节：`selfcheck` 只接 `probe`，处理任务的种类只接 `task`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    /// 处理任务的种类：只接 `task`。
    Task,
    /// 自检种类：只接 `probe`。
    Probe,
}

/// 有任务时的主状态（规范第 8.4 节的 `working`、`emitting`、`refs`，加切片 8 的 `classified`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    /// 有任务，尚未发出 IR 帧（`yara` 种类：尚未发出 `classified`）。
    Working,
    /// 已发出 `ir-head`。
    Emitting,
    /// 已发出 `ir-refs`。
    Refs,
    /// `yara` 种类已发出本任务唯一的 `classified` 帧（ADR-0039 D92）：之后只能 `done`。
    Classified,
}

/// 会话状态（规范第 8.4 节）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    /// 进程已创建，`hello` 尚未发出。
    Starting,
    /// 已发 `hello`，等任务或自检清单。
    Idle,
    /// `selfcheck` 正在检查。
    Probing,
    /// 有任务。
    Active(Phase),
    /// 有一个未答复的 `read`：只能收一个恰好 `len` 字节的数据帧。
    Reading { phase: Phase, len: u32 },
    /// `child` 的字节未传完：可以发数据帧，也可以 `read` 输入（边取数边解压边发）；累计等于声明的长度后回到原状态。
    ChildData { phase: Phase, remaining: u64 },
    /// `child_data` 里有一个未答复的 `read`：只能收一个恰好 `len` 字节的数据帧，答复后回到 `child_data`（已传的字节数不变）。
    ChildReading {
        phase: Phase,
        remaining: u64,
        len: u32,
    },
    /// 已发 `ocr-plan`：只能收一个 `ocr-cache`，收到后回到原状态（切片 7）。
    Planning { phase: Phase },
    /// 已发 `done` 或 `probe-result`：不再收发任何帧。
    Closing,
}

/// worker 要发的帧（只带状态机需要的信息）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outgoing {
    Hello,
    Read {
        len: u32,
    },
    Data {
        len: u32,
    },
    Child {
        size: u64,
    },
    IrHead,
    IrBlocks,
    IrRefs,
    /// 切片 7：要识别的图片清单（每个任务最多一次）。
    OcrPlan,
    /// 切片 8：YARA 分类的结果（每个任务恰好一次，只由 `yara` 种类在 `working` 下发；ADR-0039 D92）。
    Classified,
    Done {
        status: DoneStatus,
    },
    ProbeResult,
}

/// worker 收到的帧（核心只会发这四种）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Incoming {
    Task,
    Probe,
    Data {
        len: u32,
    },
    /// 切片 7：对 `ocr-plan` 的答复。
    OcrCache,
}

/// 状态不允许这一帧。不带任何内容。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Illegal;

/// 会话状态机。
#[derive(Debug, Clone)]
pub(crate) struct Protocol {
    role: Role,
    state: State,
    /// 本任务是否已发出过 `child`（`redirect` 只允许在发出任何 `child` 或 IR 帧之前，规范第 7.5 节）。
    child_sent: bool,
    /// 本任务是否已发出过 `ocr-plan`（每个任务最多一次，ADR-0038 D86）。
    planned: bool,
}

impl Protocol {
    pub(crate) fn new(role: Role) -> Self {
        Self {
            role,
            state: State::Starting,
            child_sent: false,
            planned: false,
        }
    }

    #[cfg(test)]
    pub(crate) fn state(&self) -> State {
        self.state
    }

    /// 发一帧之前调用：允许则迁移状态，否则返回 [`Illegal`] 且状态不变。
    pub(crate) fn send(&mut self, frame: Outgoing) -> Result<(), Illegal> {
        let next = self.after_send(frame)?;
        if matches!(frame, Outgoing::Child { .. }) {
            self.child_sent = true;
        }
        if frame == Outgoing::OcrPlan {
            self.planned = true;
        }
        self.state = next;
        Ok(())
    }

    /// 收到一帧之后调用：允许则迁移状态，否则返回 [`Illegal`] 且状态不变。
    pub(crate) fn recv(&mut self, frame: Incoming) -> Result<(), Illegal> {
        let next = match (self.state, frame) {
            (State::Idle, Incoming::Task) if self.role == Role::Task => {
                self.child_sent = false;
                self.planned = false;
                State::Active(Phase::Working)
            }
            (State::Idle, Incoming::Probe) if self.role == Role::Probe => State::Probing,
            (State::Reading { phase, len }, Incoming::Data { len: got }) if got == len => {
                State::Active(phase)
            }
            (
                State::ChildReading {
                    phase,
                    remaining,
                    len,
                },
                Incoming::Data { len: got },
            ) if got == len => State::ChildData { phase, remaining },
            (State::Planning { phase }, Incoming::OcrCache) => State::Active(phase),
            _ => return Err(Illegal),
        };
        self.state = next;
        Ok(())
    }

    fn after_send(&self, frame: Outgoing) -> Result<State, Illegal> {
        match (self.state, frame) {
            (State::Starting, Outgoing::Hello) => Ok(State::Idle),
            (State::Probing, Outgoing::ProbeResult) => Ok(State::Closing),
            (State::Active(phase @ (Phase::Working | Phase::Emitting)), Outgoing::OcrPlan)
                if !self.planned =>
            {
                Ok(State::Planning { phase })
            }
            // YARA 分类（ADR-0039 D92）：`classified` 只在 `working` 下发，发过之后只能以 ok 或 failed 结束（不再取数、
            // 不发 IR 帧、不第二个 `classified`；ok 在这里不要求 ir-head，因为分类任务不产出 IR）。
            (State::Active(Phase::Working), Outgoing::Classified) => {
                Ok(State::Active(Phase::Classified))
            }
            (
                State::Active(Phase::Classified),
                Outgoing::Done {
                    status: DoneStatus::Ok | DoneStatus::Failed,
                },
            ) => Ok(State::Closing),
            (State::Active(Phase::Classified), _) | (State::Active(_), Outgoing::Classified) => {
                Err(Illegal)
            }
            (State::Active(phase), frame) => Self::active(phase, self.child_sent, frame),
            (State::ChildData { phase, remaining }, Outgoing::Data { len })
                if len >= 1 && u64::from(len) <= remaining =>
            {
                let remaining = remaining - u64::from(len);
                Ok(if remaining == 0 {
                    State::Active(phase)
                } else {
                    State::ChildData { phase, remaining }
                })
            }
            // child_data 里的 read（规范第 8.4 节的 child_reading）：长度合法就等答复，答复后回到 child_data。
            (State::ChildData { phase, remaining }, Outgoing::Read { len })
                if (1..=MAX_READ_BYTES).contains(&len) =>
            {
                Ok(State::ChildReading {
                    phase,
                    remaining,
                    len,
                })
            }
            _ => Err(Illegal),
        }
    }

    /// `working`、`emitting`、`refs` 下可发的帧（规范第 8.4 节的表）。
    fn active(phase: Phase, child_sent: bool, frame: Outgoing) -> Result<State, Illegal> {
        match (phase, frame) {
            (_, Outgoing::Read { len }) if (1..=MAX_READ_BYTES).contains(&len) => {
                Ok(State::Reading { phase, len })
            }
            (Phase::Working | Phase::Emitting, Outgoing::Child { size }) => Ok(if size == 0 {
                State::Active(phase)
            } else {
                State::ChildData {
                    phase,
                    remaining: size,
                }
            }),
            (Phase::Working, Outgoing::IrHead) => Ok(State::Active(Phase::Emitting)),
            (Phase::Emitting, Outgoing::IrBlocks) => Ok(State::Active(Phase::Emitting)),
            (Phase::Emitting | Phase::Refs, Outgoing::IrRefs) => Ok(State::Active(Phase::Refs)),
            (_, Outgoing::Done { status }) => match status {
                // ok 与 password_required 都要求已发出 ir-head（规范第 8.4 节；切片 5 起 password_required 可以带
                // ir-head 与子文件，但同样不能在 working 下结束）
                DoneStatus::Ok | DoneStatus::PasswordRequired if phase == Phase::Working => {
                    Err(Illegal)
                }
                // redirect 只允许在 working 且尚未发出 child 时
                DoneStatus::Redirect if phase != Phase::Working || child_sent => Err(Illegal),
                _ => Ok(State::Closing),
            },
            _ => Err(Illegal),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_STATUS: [DoneStatus; 6] = [
        DoneStatus::Ok,
        DoneStatus::Unsupported,
        DoneStatus::PasswordRequired,
        DoneStatus::Failed,
        DoneStatus::ArchiveLimit,
        DoneStatus::Redirect,
    ];

    fn every_outgoing() -> Vec<Outgoing> {
        let mut all = vec![
            Outgoing::Hello,
            Outgoing::Read { len: 1 },
            Outgoing::Read { len: 0 },
            Outgoing::Read {
                len: MAX_READ_BYTES + 1,
            },
            Outgoing::Data { len: 1 },
            Outgoing::Child { size: 0 },
            Outgoing::Child { size: 3 },
            Outgoing::IrHead,
            Outgoing::IrBlocks,
            Outgoing::IrRefs,
            Outgoing::OcrPlan,
            Outgoing::Classified,
            Outgoing::ProbeResult,
        ];
        all.extend(ALL_STATUS.map(|status| Outgoing::Done { status }));
        all
    }

    fn every_incoming() -> [Incoming; 5] {
        [
            Incoming::Task,
            Incoming::Probe,
            Incoming::Data { len: 1 },
            Incoming::Data { len: 7 },
            Incoming::OcrCache,
        ]
    }

    /// 走到某个状态的协议实例。
    fn at(role: Role, steps: &[Step]) -> Protocol {
        let mut protocol = Protocol::new(role);
        for step in steps {
            match step {
                Step::Out(frame) => protocol.send(*frame).expect("前置迁移"),
                Step::In(frame) => protocol.recv(*frame).expect("前置迁移"),
            }
        }
        protocol
    }

    #[derive(Clone, Copy)]
    enum Step {
        Out(Outgoing),
        In(Incoming),
    }

    const HELLO: Step = Step::Out(Outgoing::Hello);
    const TASK: Step = Step::In(Incoming::Task);
    const HEAD: Step = Step::Out(Outgoing::IrHead);
    const REFS: Step = Step::Out(Outgoing::IrRefs);

    /// 某个状态下，每一种待发帧是否允许，与期望的集合逐一比对；不允许时状态不变。
    fn assert_sends(protocol: &Protocol, allowed: &[Outgoing]) {
        for frame in every_outgoing() {
            let mut probe = protocol.clone();
            let before = probe.state();
            let result = probe.send(frame);
            assert_eq!(
                result.is_ok(),
                allowed.contains(&frame),
                "{before:?} 下发 {frame:?}"
            );
            if result.is_err() {
                assert_eq!(probe.state(), before, "非法迁移不改状态");
            }
        }
    }

    fn assert_recvs(protocol: &Protocol, allowed: &[Incoming]) {
        for frame in every_incoming() {
            let mut probe = protocol.clone();
            let before = probe.state();
            let result = probe.recv(frame);
            assert_eq!(
                result.is_ok(),
                allowed.contains(&frame),
                "{before:?} 下收 {frame:?}"
            );
            if result.is_err() {
                assert_eq!(probe.state(), before);
            }
        }
    }

    #[test]
    fn sbx_006_starting_only_sends_hello_and_receives_nothing() {
        for role in [Role::Task, Role::Probe] {
            let protocol = Protocol::new(role);
            assert_eq!(protocol.state(), State::Starting);
            assert_sends(&protocol, &[Outgoing::Hello]);
            assert_recvs(&protocol, &[]);
        }
    }

    #[test]
    fn sbx_006_idle_receives_only_the_work_frame_of_its_role() {
        let task = at(Role::Task, &[HELLO]);
        assert_eq!(task.state(), State::Idle);
        assert_sends(&task, &[]);
        assert_recvs(&task, &[Incoming::Task]);
        let probe = at(Role::Probe, &[HELLO]);
        assert_sends(&probe, &[]);
        assert_recvs(&probe, &[Incoming::Probe]);
    }

    #[test]
    fn sbx_006_probing_sends_only_probe_result_then_closes() {
        let mut protocol = at(Role::Probe, &[HELLO, Step::In(Incoming::Probe)]);
        assert_eq!(protocol.state(), State::Probing);
        assert_sends(&protocol, &[Outgoing::ProbeResult]);
        assert_recvs(&protocol, &[]);
        protocol.send(Outgoing::ProbeResult).expect("probe-result");
        assert_eq!(protocol.state(), State::Closing);
        assert_sends(&protocol, &[]);
        assert_recvs(&protocol, &[]);
    }

    #[test]
    fn sbx_006_working_allows_read_child_head_and_done_except_ok_and_password_required() {
        let protocol = at(Role::Task, &[HELLO, TASK]);
        assert_eq!(protocol.state(), State::Active(Phase::Working));
        assert_sends(
            &protocol,
            &[
                Outgoing::Read { len: 1 },
                Outgoing::Child { size: 0 },
                Outgoing::Child { size: 3 },
                Outgoing::IrHead,
                Outgoing::OcrPlan,
                // 切片 8（ADR-0039 D92）：`yara` 种类在 working 下发 classified，之后只等 done
                Outgoing::Classified,
                Outgoing::Done {
                    status: DoneStatus::Unsupported,
                },
                Outgoing::Done {
                    status: DoneStatus::Failed,
                },
                // worker 判定的炸弹特征（D62 第 2 点）：与 failed 一样不要求 ir-head
                Outgoing::Done {
                    status: DoneStatus::ArchiveLimit,
                },
                Outgoing::Done {
                    status: DoneStatus::Redirect,
                },
            ],
        );
        // password_required 与 ok 一样要求先发 ir-head（切片 5，D63 第 3 点）
        for status in [DoneStatus::Ok, DoneStatus::PasswordRequired] {
            assert!(
                protocol.clone().send(Outgoing::Done { status }).is_err(),
                "{status:?} 在 working 下不得结束"
            );
        }
        assert_recvs(&protocol, &[]);
    }

    #[test]
    fn sbx_006_emitting_allows_blocks_refs_and_ok_but_not_redirect() {
        let protocol = at(Role::Task, &[HELLO, TASK, HEAD]);
        assert_eq!(protocol.state(), State::Active(Phase::Emitting));
        let mut allowed = vec![
            Outgoing::Read { len: 1 },
            Outgoing::Child { size: 0 },
            Outgoing::Child { size: 3 },
            Outgoing::IrBlocks,
            Outgoing::IrRefs,
            Outgoing::OcrPlan,
        ];
        allowed.extend(
            [
                DoneStatus::Ok,
                DoneStatus::Unsupported,
                DoneStatus::PasswordRequired,
                DoneStatus::Failed,
                DoneStatus::ArchiveLimit,
            ]
            .map(|status| Outgoing::Done { status }),
        );
        assert_sends(&protocol, &allowed);
    }

    #[test]
    fn sbx_006_refs_allows_only_read_more_refs_and_done() {
        let protocol = at(Role::Task, &[HELLO, TASK, HEAD, REFS]);
        assert_eq!(protocol.state(), State::Active(Phase::Refs));
        let mut allowed = vec![Outgoing::Read { len: 1 }, Outgoing::IrRefs];
        allowed.extend(
            [
                DoneStatus::Ok,
                DoneStatus::Unsupported,
                DoneStatus::PasswordRequired,
                DoneStatus::Failed,
                DoneStatus::ArchiveLimit,
            ]
            .map(|status| Outgoing::Done { status }),
        );
        assert_sends(&protocol, &allowed);
        // 发出 ir-refs 之后不能再发块
        assert!(
            at(Role::Task, &[HELLO, TASK, HEAD, REFS])
                .send(Outgoing::IrBlocks)
                .is_err()
        );
    }

    #[test]
    fn sbx_006_reading_waits_for_exactly_one_data_frame_of_the_requested_length() {
        for (prefix, phase) in [
            (vec![HELLO, TASK], Phase::Working),
            (vec![HELLO, TASK, HEAD], Phase::Emitting),
            (vec![HELLO, TASK, HEAD, REFS], Phase::Refs),
        ] {
            let mut steps = prefix.clone();
            steps.push(Step::Out(Outgoing::Read { len: 7 }));
            let mut protocol = at(Role::Task, &steps);
            assert_eq!(protocol.state(), State::Reading { phase, len: 7 });
            // 等数据时什么都不能发（包括第二个 read）
            assert_sends(&protocol, &[]);
            assert_recvs(&protocol, &[Incoming::Data { len: 7 }]);
            protocol.recv(Incoming::Data { len: 7 }).expect("答复");
            assert_eq!(protocol.state(), State::Active(phase));
        }
    }

    #[test]
    fn sbx_006_child_data_accepts_data_until_the_declared_size_then_returns() {
        let mut protocol = at(
            Role::Task,
            &[HELLO, TASK, Step::Out(Outgoing::Child { size: 3 })],
        );
        assert_eq!(
            protocol.state(),
            State::ChildData {
                phase: Phase::Working,
                remaining: 3
            }
        );
        assert_sends(
            &protocol,
            &[Outgoing::Data { len: 1 }, Outgoing::Read { len: 1 }],
        );
        assert!(protocol.clone().send(Outgoing::Data { len: 4 }).is_err());
        assert!(protocol.clone().send(Outgoing::Data { len: 0 }).is_err());
        protocol.send(Outgoing::Data { len: 2 }).expect("两字节");
        protocol.send(Outgoing::Data { len: 1 }).expect("一字节");
        assert_eq!(protocol.state(), State::Active(Phase::Working));
        // 长度为 0 的子文件不进 child_data
        let zero = at(
            Role::Task,
            &[HELLO, TASK, Step::Out(Outgoing::Child { size: 0 })],
        );
        assert_eq!(zero.state(), State::Active(Phase::Working));
        // emitting 下发的子文件回到 emitting
        let mut emitting = at(
            Role::Task,
            &[HELLO, TASK, HEAD, Step::Out(Outgoing::Child { size: 1 })],
        );
        emitting.send(Outgoing::Data { len: 1 }).expect("数据");
        assert_eq!(emitting.state(), State::Active(Phase::Emitting));
    }

    // REQ: SBX-006（child_data 里可以 read 输入：等答复时什么都不能发、只收恰好 len 字节的数据帧，答复后回到 child_data
    //       且已传的字节数不变；长度不合法的 read 仍被拒；规范第 8.4 节的 child_reading）
    #[test]
    fn sbx_006_child_data_can_read_input_between_data_frames() {
        for (prefix, phase) in [
            (vec![HELLO, TASK], Phase::Working),
            (vec![HELLO, TASK, HEAD], Phase::Emitting),
        ] {
            let mut steps = prefix.clone();
            steps.push(Step::Out(Outgoing::Child { size: 5 }));
            steps.push(Step::Out(Outgoing::Data { len: 2 }));
            let mut protocol = at(Role::Task, &steps);
            assert_eq!(
                protocol.state(),
                State::ChildData {
                    phase,
                    remaining: 3
                }
            );
            // 长度不合法的 read 不改状态。
            let before = protocol.state();
            assert!(protocol.clone().send(Outgoing::Read { len: 0 }).is_err());
            assert!(
                protocol
                    .clone()
                    .send(Outgoing::Read {
                        len: MAX_READ_BYTES + 1
                    })
                    .is_err()
            );
            assert_eq!(protocol.state(), before);
            protocol.send(Outgoing::Read { len: 7 }).expect("取数");
            assert_eq!(
                protocol.state(),
                State::ChildReading {
                    phase,
                    remaining: 3,
                    len: 7
                }
            );
            // 等数据时什么都不能发（包括第二个 read 与数据帧），只收恰好 7 字节的数据帧。
            assert_sends(&protocol, &[]);
            assert_recvs(&protocol, &[Incoming::Data { len: 7 }]);
            protocol.recv(Incoming::Data { len: 7 }).expect("答复");
            assert_eq!(
                protocol.state(),
                State::ChildData {
                    phase,
                    remaining: 3
                }
            );
            // 连续取数也行；数据帧合计仍不得超过声明。
            protocol.send(Outgoing::Read { len: 1 }).expect("再取数");
            protocol.recv(Incoming::Data { len: 1 }).expect("答复");
            assert!(protocol.clone().send(Outgoing::Data { len: 4 }).is_err());
            protocol.send(Outgoing::Data { len: 3 }).expect("传完");
            assert_eq!(protocol.state(), State::Active(phase));
        }
    }

    #[test]
    fn sbx_006_redirect_is_refused_after_any_child_or_ir_frame() {
        let child = at(
            Role::Task,
            &[HELLO, TASK, Step::Out(Outgoing::Child { size: 0 })],
        );
        assert!(
            child
                .clone()
                .send(Outgoing::Done {
                    status: DoneStatus::Redirect
                })
                .is_err()
        );
        let mut fresh = at(Role::Task, &[HELLO, TASK]);
        fresh
            .send(Outgoing::Done {
                status: DoneStatus::Redirect,
            })
            .expect("改派");
        assert_eq!(fresh.state(), State::Closing);
    }

    // REQ: PRS-009（ocr-plan 只在 working、emitting 下发、每个任务一次；等答复时什么都不能发、只收 ocr-cache，收到后
    //       回到原状态；refs 下不能发；下一个任务重新计数，ADR-0038 D86）
    #[test]
    fn prs_009_ocr_plan_waits_for_one_cache_reply_and_is_sent_once_per_task() {
        for (prefix, phase) in [
            (vec![HELLO, TASK], Phase::Working),
            (vec![HELLO, TASK, HEAD], Phase::Emitting),
        ] {
            let mut protocol = at(Role::Task, &prefix);
            protocol.send(Outgoing::OcrPlan).expect("清单");
            assert_eq!(protocol.state(), State::Planning { phase });
            assert_sends(&protocol, &[]);
            assert_recvs(&protocol, &[Incoming::OcrCache]);
            protocol.recv(Incoming::OcrCache).expect("答复");
            assert_eq!(protocol.state(), State::Active(phase));
            assert!(protocol.clone().send(Outgoing::OcrPlan).is_err(), "第二次");
        }
        let refs = at(Role::Task, &[HELLO, TASK, HEAD, REFS]);
        assert!(refs.clone().send(Outgoing::OcrPlan).is_err());
        // 未发清单时收到 ocr-cache 不合法
        assert!(
            at(Role::Task, &[HELLO, TASK])
                .recv(Incoming::OcrCache)
                .is_err()
        );
    }

    /// `yara` 种类的阶段（ADR-0039 D92）：`classified` 只能在 `working` 下发一次；发过之后只有 ok 与 failed 的 `done` 可发，
    /// 其余（取数、第二个 `classified`、改派、unsupported 等）都不合法；`emitting`、`refs` 下不能发 `classified`。
    // REQ: SBX-006
    #[test]
    fn sbx_006_classified_is_sent_once_in_working_then_only_done() {
        let mut protocol = at(Role::Task, &[HELLO, TASK]);
        assert_eq!(protocol.state(), State::Active(Phase::Working));
        protocol.send(Outgoing::Classified).expect("classified");
        assert_eq!(protocol.state(), State::Active(Phase::Classified));
        assert_sends(
            &protocol,
            &[
                Outgoing::Done {
                    status: DoneStatus::Ok,
                },
                Outgoing::Done {
                    status: DoneStatus::Failed,
                },
            ],
        );
        assert_recvs(&protocol, &[]);
        protocol
            .send(Outgoing::Done {
                status: DoneStatus::Ok,
            })
            .expect("done");
        assert_eq!(protocol.state(), State::Closing);

        // 取数之后仍可发 classified；发过之后不能再取数
        let mut protocol = at(
            Role::Task,
            &[HELLO, TASK, Step::Out(Outgoing::Read { len: 7 })],
        );
        protocol.recv(Incoming::Data { len: 7 }).expect("答复");
        protocol.send(Outgoing::Classified).expect("classified");
        assert!(protocol.clone().send(Outgoing::Read { len: 1 }).is_err());

        // IR 帧之后不能发 classified
        for steps in [vec![HELLO, TASK, HEAD], vec![HELLO, TASK, HEAD, REFS]] {
            assert!(
                at(Role::Task, &steps)
                    .clone()
                    .send(Outgoing::Classified)
                    .is_err()
            );
        }
    }

    #[test]
    fn sbx_006_closing_allows_nothing() {
        for status in [DoneStatus::Failed, DoneStatus::Ok] {
            let mut protocol = at(Role::Task, &[HELLO, TASK, HEAD]);
            protocol.send(Outgoing::Done { status }).expect("done");
            assert_eq!(protocol.state(), State::Closing);
            assert_sends(&protocol, &[]);
            assert_recvs(&protocol, &[]);
        }
    }
}
