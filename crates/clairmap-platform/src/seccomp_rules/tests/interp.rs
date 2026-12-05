//! 测试用的经典 BPF 解释器：按内核 `__bpf_prog_run`（`net/core/filter.c`）的语义执行 `sock_filter` 数组，
//! 数据就是 `struct seccomp_data` 的 64 字节。测试靠它“执行”生成的程序，而不是比对指令序列。
//!
//! 语义上跟内核一致的地方：绝对读取越界、除以零、落出程序末尾、不认识的指令都让程序返回 0
//! （对 seccomp 来说 0 就是“只终止线程”）；无条件跳转的偏移是 32 位；条件跳转的偏移是 8 位。

use super::SockFilter;

/// `struct seccomp_data`（x86_64）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SeccompData {
    pub nr: u32,
    pub arch: u32,
    pub instruction_pointer: u64,
    pub args: [u64; 6],
}

impl SeccompData {
    /// 本机 x86_64 的一次调用。
    pub(super) fn new(nr: u32, args: [u64; 6]) -> Self {
        Self {
            nr,
            arch: super::AUDIT_ARCH_X86_64,
            instruction_pointer: 0x4000_1234,
            args,
        }
    }

    /// 按本机字节序（小端）排成 64 字节。
    pub(super) fn bytes(&self) -> [u8; 64] {
        let mut data = [0u8; 64];
        data[0..4].copy_from_slice(&self.nr.to_le_bytes());
        data[4..8].copy_from_slice(&self.arch.to_le_bytes());
        data[8..16].copy_from_slice(&self.instruction_pointer.to_le_bytes());
        for (index, arg) in self.args.iter().enumerate() {
            let start = 16 + 8 * index;
            data[start..start + 8].copy_from_slice(&arg.to_le_bytes());
        }
        data
    }
}

// 指令类。
const CLS_LD: u16 = 0x00;
const CLS_LDX: u16 = 0x01;
const CLS_ST: u16 = 0x02;
const CLS_STX: u16 = 0x03;
const CLS_ALU: u16 = 0x04;
const CLS_JMP: u16 = 0x05;
const CLS_RET: u16 = 0x06;
const CLS_MISC: u16 = 0x07;
// 尺寸掩码与寻址模式。
const SIZE_MASK: u16 = 0x18;
const MODE_MASK: u16 = 0xe0;
const MODE_IMM: u16 = 0x00;
const MODE_ABS: u16 = 0x20;
const MODE_IND: u16 = 0x40;
const MODE_MEM: u16 = 0x60;
const MODE_LEN: u16 = 0x80;
const MODE_MSH: u16 = 0xa0;
// ALU 与跳转的操作码。
const OP_ADD: u16 = 0x00;
const OP_SUB: u16 = 0x10;
const OP_MUL: u16 = 0x20;
const OP_DIV: u16 = 0x30;
const OP_OR: u16 = 0x40;
const OP_AND: u16 = 0x50;
const OP_LSH: u16 = 0x60;
const OP_RSH: u16 = 0x70;
const OP_NEG: u16 = 0x80;
const OP_MOD: u16 = 0x90;
const OP_XOR: u16 = 0xa0;
const OP_JA: u16 = 0x00;
const OP_JEQ: u16 = 0x10;
const OP_JGT: u16 = 0x20;
const OP_JGE: u16 = 0x30;
const OP_JSET: u16 = 0x40;
// 操作数来自 X 的标志位。
const SRC_X: u16 = 0x08;
// 返回值的来源。
const RVAL_A: u16 = 0x10;
// MISC 操作。
const MISC_TAX: u16 = 0x00;
const MISC_TXA: u16 = 0x80;

/// 解释器中途放弃的原因（都对应内核让程序返回 0 的情形），让测试的失败信息能说清是哪里。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Abort {
    UnknownInstruction,
    OutOfBoundsLoad,
    DivisionByZero,
    FellOffTheEnd,
    StepLimit,
}

/// 执行程序，返回 `SECCOMP_RET_*` 值。
pub(super) fn run(program: &[SockFilter], data: &[u8]) -> u32 {
    run_checked(program, data).unwrap_or_else(|abort| {
        panic!("解释器中止：{abort:?}（内核在这种情况下让程序返回 0）");
    })
}

/// 执行程序；按内核语义会“返回 0”的情形在这里返回 `Err`，好让测试区分“程序真的返回 0”与“程序有毛病”。
pub(super) fn run_checked(program: &[SockFilter], data: &[u8]) -> Result<u32, Abort> {
    let mut a: u32 = 0;
    let mut x: u32 = 0;
    let mut mem = [0u32; 16];
    let mut pc = 0usize;
    let mut steps = 0usize;
    let load = |offset: u32, size: u16| -> Result<u32, Abort> {
        let start = offset as usize;
        let end = start
            + match size {
                0x00 => 4,
                0x08 => 2,
                0x10 => 1,
                _ => return Err(Abort::UnknownInstruction),
            };
        if end > data.len() {
            return Err(Abort::OutOfBoundsLoad);
        }
        let mut value = 0u32;
        for (index, byte) in data[start..end].iter().enumerate() {
            value |= u32::from(*byte) << (8 * index);
        }
        Ok(value)
    };
    loop {
        steps += 1;
        if steps > 100_000 {
            return Err(Abort::StepLimit);
        }
        let Some(instruction) = program.get(pc) else {
            return Err(Abort::FellOffTheEnd);
        };
        let code = instruction.code;
        let k = instruction.k;
        pc += 1;
        let class = code & 0x07;
        match class {
            CLS_LD | CLS_LDX => {
                let size = code & SIZE_MASK;
                let value = match code & MODE_MASK {
                    MODE_IMM => k,
                    MODE_ABS => load(k, size)?,
                    MODE_IND => load(x.wrapping_add(k), size)?,
                    MODE_MEM => mem[(k & 0x0f) as usize],
                    MODE_LEN if class == CLS_LDX => data.len() as u32,
                    MODE_MSH if class == CLS_LDX && size == 0x10 => (load(k, size)? & 0x0f) << 2,
                    _ => return Err(Abort::UnknownInstruction),
                };
                if class == CLS_LD {
                    a = value;
                } else {
                    x = value;
                }
            }
            CLS_ST => mem[(k & 0x0f) as usize] = a,
            CLS_STX => mem[(k & 0x0f) as usize] = x,
            CLS_ALU => {
                let operand = if code & SRC_X != 0 { x } else { k };
                a = match code & 0xf0 {
                    OP_ADD => a.wrapping_add(operand),
                    OP_SUB => a.wrapping_sub(operand),
                    OP_MUL => a.wrapping_mul(operand),
                    OP_DIV => {
                        if operand == 0 {
                            return Err(Abort::DivisionByZero);
                        }
                        a / operand
                    }
                    OP_OR => a | operand,
                    OP_AND => a & operand,
                    OP_XOR => a ^ operand,
                    OP_LSH => a.checked_shl(operand).unwrap_or(0),
                    OP_RSH => a.checked_shr(operand).unwrap_or(0),
                    OP_NEG => a.wrapping_neg(),
                    OP_MOD => {
                        if operand == 0 {
                            return Err(Abort::DivisionByZero);
                        }
                        a % operand
                    }
                    _ => return Err(Abort::UnknownInstruction),
                };
            }
            CLS_JMP => {
                let op = code & 0xf0;
                if op == OP_JA {
                    pc = pc.wrapping_add(k as usize);
                    continue;
                }
                let operand = if code & SRC_X != 0 { x } else { k };
                let taken = match op {
                    OP_JEQ => a == operand,
                    OP_JGT => a > operand,
                    OP_JGE => a >= operand,
                    OP_JSET => a & operand != 0,
                    _ => return Err(Abort::UnknownInstruction),
                };
                pc += if taken {
                    instruction.jt as usize
                } else {
                    instruction.jf as usize
                };
            }
            CLS_RET => {
                return match code & 0x18 {
                    0x00 => Ok(k),
                    RVAL_A => Ok(a),
                    _ => Err(Abort::UnknownInstruction),
                };
            }
            CLS_MISC => match code & 0xf8 {
                MISC_TAX => x = a,
                MISC_TXA => a = x,
                _ => return Err(Abort::UnknownInstruction),
            },
            _ => return Err(Abort::UnknownInstruction),
        }
    }
}
