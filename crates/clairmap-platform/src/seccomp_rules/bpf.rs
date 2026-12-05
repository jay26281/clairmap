//! 经典 BPF（cBPF）的指令常量、程序组装与合法性检查。
//!
//! 过滤器只用四种指令：按绝对偏移读 `seccomp_data` 的 32 位字段、与常量比较后跳转、无条件跳转、按常量返回。
//! 这里的常量取自内核的 `include/uapi/linux/bpf_common.h`（指令类、尺寸、模式）与 `bpf.h`（操作码）。

use super::{RulesError, SockFilter};

/// `BPF_MAXINSNS`：一个程序的指令数上限。
pub(super) const MAX_INSNS: usize = 4096;

/// `sizeof(struct seccomp_data)`（x86_64）：`nr` 4 字节、`arch` 4 字节、`instruction_pointer` 8 字节、`args[6]` 48 字节。
/// 内核加载过滤器时由 eBPF 校验器检查：绝对读取越界的程序装不上（`EINVAL`）。
pub(super) const SECCOMP_DATA_SIZE: u32 = 64;

/// `offsetof(struct seccomp_data, nr)`。
pub(super) const OFF_NR: u32 = 0;
/// `offsetof(struct seccomp_data, arch)`。
pub(super) const OFF_ARCH: u32 = 4;
/// `offsetof(struct seccomp_data, args)`。
const OFF_ARGS: u32 = 16;

/// `args[arg]` 的低 32 位：内核按 `int`、`unsigned int` 读取的参数只看这一半。
pub(super) const fn arg_low(arg: u8) -> u32 {
    OFF_ARGS + 8 * arg as u32
}

/// `args[arg]` 的高 32 位：要求 64 位参数的高位为零时用。
pub(super) const fn arg_high(arg: u8) -> u32 {
    OFF_ARGS + 8 * arg as u32 + 4
}

// 指令类（`code` 的低 3 位）。
const CLS_LD: u16 = 0x00;
const CLS_JMP: u16 = 0x05;
const CLS_RET: u16 = 0x06;
// 尺寸。
const SZ_W: u16 = 0x00;
// 寻址模式。
const MODE_ABS: u16 = 0x20;
// 跳转操作。
const JMP_JEQ: u16 = 0x10;
const JMP_JSET: u16 = 0x40;
// 操作数来源。
const SRC_K: u16 = 0x00;
// 返回值的来源。
const RVAL_K: u16 = 0x00;

/// `BPF_LD | BPF_W | BPF_ABS`：把 `data[k..k + 4]` 按本机字节序读入累加器 A。
pub(super) const LD_W_ABS: u16 = CLS_LD | SZ_W | MODE_ABS;
/// `BPF_JMP | BPF_JEQ | BPF_K`：A == k 时跳 `jt`，否则跳 `jf`。
pub(super) const JMP_JEQ_K: u16 = CLS_JMP | JMP_JEQ | SRC_K;
/// `BPF_JMP | BPF_JSET | BPF_K`：A & k != 0 时跳 `jt`，否则跳 `jf`。
pub(super) const JMP_JSET_K: u16 = CLS_JMP | JMP_JSET | SRC_K;
/// `BPF_RET | BPF_K`：返回 k（动作在高 16 位，数据在低 16 位）。
pub(super) const RET_K: u16 = CLS_RET | RVAL_K;

/// 组装程序：只能追加，跳转偏移在追加时算好（`jt`、`jf` 是 8 位，目标必须在 255 条指令以内）。
#[derive(Debug, Default)]
pub(super) struct Builder {
    program: Vec<SockFilter>,
}

impl Builder {
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// 下一条指令的下标。
    pub(super) fn position(&self) -> usize {
        self.program.len()
    }

    pub(super) fn load_abs(&mut self, offset: u32) {
        self.program.push(SockFilter {
            code: LD_W_ABS,
            jt: 0,
            jf: 0,
            k: offset,
        });
    }

    pub(super) fn jump_eq(&mut self, k: u32, jt: u8, jf: u8) {
        self.program.push(SockFilter {
            code: JMP_JEQ_K,
            jt,
            jf,
            k,
        });
    }

    pub(super) fn jump_set(&mut self, k: u32, jt: u8, jf: u8) {
        self.program.push(SockFilter {
            code: JMP_JSET_K,
            jt,
            jf,
            k,
        });
    }

    pub(super) fn ret(&mut self, value: u32) {
        self.program.push(SockFilter {
            code: RET_K,
            jt: 0,
            jf: 0,
            k: value,
        });
    }

    pub(super) fn into_program(self) -> Vec<SockFilter> {
        self.program
    }
}

/// 把 `jt`、`jf` 之一写成 `offset`、另一个写成 0 的前提：偏移放得进 8 位。
pub(super) fn jump_offset(offset: usize) -> u8 {
    debug_assert!(offset <= u8::MAX as usize, "跳转偏移超过 255");
    offset.min(u8::MAX as usize) as u8
}

/// 按内核 cBPF 校验器的规则检查一个程序，比内核略严：没有不可达的指令，非跳转指令的 `jt`、`jf` 为 0，
/// 只出现本文件用到的三种指令。任一条不满足都算 [`RulesError::TooLong`]（内核也会以 `EINVAL` 拒绝这个程序）。
pub(super) fn validate(program: &[SockFilter]) -> Result<(), RulesError> {
    let invalid = || Err(RulesError::TooLong);
    if program.is_empty() || program.len() > MAX_INSNS {
        return invalid();
    }
    // 最后一条必须是返回指令。
    if program
        .last()
        .is_none_or(|last| last.code & 0x07 != CLS_RET)
    {
        return invalid();
    }
    // 从第 0 条出发做深度优先搜索，记下每条可达指令的下一个位置。
    let mut reachable = vec![false; program.len()];
    let mut stack = vec![0usize];
    while let Some(pc) = stack.pop() {
        if reachable[pc] {
            continue;
        }
        reachable[pc] = true;
        let instruction = &program[pc];
        // 这条指令之后可能执行到的位置：落到的下一条，以及 `jt`、`jf` 的目标（目标 = 下一条 + 偏移）。
        let next = pc + 1;
        let mut successors = [next; 3];
        let count = match instruction.code {
            LD_W_ABS => {
                if instruction.jt != 0 || instruction.jf != 0 {
                    return invalid();
                }
                // 读取不得越过 seccomp_data 的末尾。
                if instruction
                    .k
                    .checked_add(4)
                    .is_none_or(|end| end > SECCOMP_DATA_SIZE)
                {
                    return invalid();
                }
                1
            }
            JMP_JEQ_K | JMP_JSET_K => {
                successors[1] = next + instruction.jt as usize;
                successors[2] = next + instruction.jf as usize;
                3
            }
            RET_K => {
                if instruction.jt != 0 || instruction.jf != 0 {
                    return invalid();
                }
                // 没有后继；返回之后不能靠“落下去”执行到别的指令。
                0
            }
            _ => return invalid(),
        };
        // 后继必须是程序里的下标：跳过末尾时内核拒绝加载。
        if successors[..count]
            .iter()
            .any(|&target| target >= program.len())
        {
            return invalid();
        }
        stack.extend(&successors[..count]);
    }
    // 没有不可达的指令，也没有从末尾掉下去的路径。
    if !reachable.iter().all(|&seen| seen) {
        return invalid();
    }
    Ok(())
}
