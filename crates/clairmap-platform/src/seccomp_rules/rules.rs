//! 规则表与编译：三层过滤器各匹配哪些调用、在什么参数条件下匹配（规范第 4.7 节），以及把规则表编成 BPF 程序。
//!
//! 规则表由 [`tables`] 按 [`FilterParams`] 组装：每项是“调用号 + 若干匹配形式（或）”，每个匹配形式是“若干前提（与）”，
//! 调用号按名字从 [`super::x86_64`] 取。[`compile`] 把一张表编成一段完整的程序：先是架构检查（非 x86_64、x32 调用号
//! 一律按违规动作处理），再逐项“是这个调用号吗？”，命中就返回本层的动作，最后返回本层的缺省动作。

use super::bpf::{self, Builder};
use super::x86_64::nr;
use super::{
    AUDIT_ARCH_X86_64, FilterParams, FilterSet, ReadScope, RulesError, SECCOMP_RET_ALLOW,
    SECCOMP_RET_ERRNO, SECCOMP_RET_KILL_PROCESS, SECCOMP_RET_TRAP, SockFilter, ViolationAction,
    X32_SYSCALL_BIT,
};

/// `EACCES`：B 层返回的错误码。
pub(super) const EACCES: u32 = 13;
/// `ENOSYS`：C 层返回的错误码。
pub(super) const ENOSYS: u32 = 38;
/// `SIGSYS`：没有“终止进程”时不得为它装处理器（规范第 4.7.2 节）。
pub(super) const SIGSYS: u32 = 31;

/// `SECCOMP_RET_ERRNO | errno`。
const fn errno(code: u32) -> u32 {
    SECCOMP_RET_ERRNO | code
}

impl ViolationAction {
    /// 违规时过滤器返回的值。没有“只终止线程”这一选项。
    pub(super) fn ret(self) -> u32 {
        match self {
            Self::KillProcess => SECCOMP_RET_KILL_PROCESS,
            Self::Trap => SECCOMP_RET_TRAP,
        }
    }
}

// ---------- x86_64 的常量（内核 uapi） ----------

/// `O_WRONLY`。
const O_WRONLY: u32 = 0o1;
/// `O_RDWR`。
const O_RDWR: u32 = 0o2;
/// `O_CREAT`。
const O_CREAT: u32 = 0o100;
/// `O_TRUNC`。
const O_TRUNC: u32 = 0o1000;
/// `O_APPEND`。
const O_APPEND: u32 = 0o2000;
/// `__O_TMPFILE`（x86_64）。
const O_TMPFILE: u32 = 0o2000_0000;
/// 写类标志：带其中任何一位的 `open`、`openat` 由 B 层拒绝（规范第 4.7.1 节“写、创建、截断、追加、O_TMPFILE”）。
/// 不含 `O_LARGEFILE`（0o100000，musl 的 `open` 总是带它）与 `O_PATH`、`O_DIRECTORY`、`O_NOFOLLOW` 这些不写的标志。
pub(super) const WRITE_FLAGS: u32 = O_WRONLY | O_RDWR | O_CREAT | O_TRUNC | O_APPEND | O_TMPFILE;

/// `CLONE_THREAD`：放行 `clone` 的必要条件。
pub(super) const CLONE_THREAD: u32 = 0x0001_0000;
/// `clone` 的全部命名空间位：`CLONE_NEWTIME`、`NEWNS`、`NEWCGROUP`、`NEWUTS`、`NEWIPC`、`NEWUSER`、`NEWPID`、`NEWNET`。
/// `CLONE_INTO_CGROUP`（1 << 33）在高 32 位，由“高 32 位必须为零”挡住。
pub(super) const CLONE_NS_BITS: u32 = 0x0000_0080
    | 0x0002_0000
    | 0x0200_0000
    | 0x0400_0000
    | 0x0800_0000
    | 0x1000_0000
    | 0x2000_0000
    | 0x4000_0000;

/// `PR_SET_NAME`：`prctl` 唯一放行的“设置”。
pub(super) const PR_SET_NAME: u32 = 15;
/// `PR_GET_*` 的全部取值（内核 7.0 的 `linux/prctl.h`；含其他架构的查询号，在 x86_64 上内核返回 `EINVAL`）。
pub(super) const PR_GET_ALL: &[u32] = &[
    2,           // PR_GET_PDEATHSIG
    3,           // PR_GET_DUMPABLE
    5,           // PR_GET_UNALIGN
    7,           // PR_GET_KEEPCAPS
    9,           // PR_GET_FPEMU
    11,          // PR_GET_FPEXC
    13,          // PR_GET_TIMING
    16,          // PR_GET_NAME
    19,          // PR_GET_ENDIAN
    21,          // PR_GET_SECCOMP
    25,          // PR_GET_TSC
    27,          // PR_GET_SECUREBITS
    30,          // PR_GET_TIMERSLACK
    37,          // PR_GET_CHILD_SUBREAPER
    39,          // PR_GET_NO_NEW_PRIVS
    40,          // PR_GET_TID_ADDRESS
    42,          // PR_GET_THP_DISABLE
    46,          // PR_GET_FP_MODE（MIPS）
    51,          // PR_SVE_GET_VL（arm64）
    52,          // PR_GET_SPECULATION_CTRL
    56,          // PR_GET_TAGGED_ADDR_CTRL（arm64）
    58,          // PR_GET_IO_FLUSHER
    61,          // PR_PAC_GET_ENABLED_KEYS（arm64）
    66,          // PR_GET_MDWE
    68,          // PR_GET_MEMORY_MERGE
    70,          // PR_RISCV_V_GET_CONTROL（riscv）
    72,          // PR_PPC_GET_DEXCR（powerpc）
    74,          // PR_GET_SHADOW_STACK_STATUS
    80,          // PR_GET_CFI
    0x4155_5856, // PR_GET_AUXV
];

/// `fcntl` 放行的命令（第二个参数）：复制描述符、读改描述符标志、读改状态标志。规范写的是整个 `fcntl`，
/// 这里收窄的原因见模块说明的取舍：`F_SETOWN` 一类能把 `SIGIO` 定向到别的进程。
pub(super) const FCNTL_CMDS: &[u32] = &[
    0,    // F_DUPFD
    1,    // F_GETFD
    2,    // F_SETFD
    3,    // F_GETFL
    4,    // F_SETFL
    1030, // F_DUPFD_CLOEXEC
];

// ---------- 规则表的写法 ----------

/// 对一个 32 位值的比较。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Cmp {
    /// 等于。
    Eq(u32),
    /// 不等于。
    Ne(u32),
    /// 这些位里至少一位为 1。
    BitsSet(u32),
    /// 这些位全为 0。
    BitsClear(u32),
}

/// 一条前提：`args[arg]` 的低 32 位（内核按 `int` 读取的参数只看这一半）或高 32 位满足比较。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Cond {
    Low { arg: u8, cmp: Cmp },
    High { arg: u8, cmp: Cmp },
}

/// 若干前提同时成立。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Rule {
    conds: Vec<Cond>,
}

/// 规则表的一项：调用号，以及它的若干匹配形式（“或”）。`rules` 为空表示任何参数都匹配。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Entry {
    nr: u32,
    rules: Vec<Rule>,
}

/// 三层的规则表（安装次序）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Tables {
    /// C 层：命中返回 ENOSYS。
    pub clone3: Vec<Entry>,
    /// B 层：命中返回 EACCES。
    pub deny: Vec<Entry>,
    /// A 层：命中放行，其余按违规动作处理。
    pub allow: Vec<Entry>,
}

impl Rule {
    fn all(conds: impl IntoIterator<Item = Cond>) -> Self {
        Self {
            conds: conds.into_iter().collect(),
        }
    }

    fn low(arg: u8, cmp: Cmp) -> Self {
        Self::all([Cond::Low { arg, cmp }])
    }
}

impl Entry {
    /// 任何参数都匹配。
    fn any(n: u32) -> Self {
        Self {
            nr: n,
            rules: Vec::new(),
        }
    }

    /// 匹配其中一条规则时命中。
    fn when(n: u32, rules: impl IntoIterator<Item = Rule>) -> Self {
        Self {
            nr: n,
            rules: rules.into_iter().collect(),
        }
    }

    /// 同一个调用、任何参数都匹配：A 层用它放行 C、B 两层管到的调用。
    fn unconditional(&self) -> Self {
        Self {
            nr: self.nr,
            rules: Vec::new(),
        }
    }

    /// 这项的调用号。
    #[cfg(test)]
    pub(super) fn nr(&self) -> u32 {
        self.nr
    }
}

impl Cond {
    /// 前提对 `args` 成立吗。测试与文档用；编译后的程序按同样的意思执行。
    #[cfg(test)]
    pub(super) fn holds(&self, args: &[u64; 6]) -> bool {
        let (value, cmp) = match self {
            Self::Low { arg, cmp } => (args[*arg as usize] as u32, cmp),
            Self::High { arg, cmp } => ((args[*arg as usize] >> 32) as u32, cmp),
        };
        match cmp {
            Cmp::Eq(k) => value == *k,
            Cmp::Ne(k) => value != *k,
            Cmp::BitsSet(mask) => value & mask != 0,
            Cmp::BitsClear(mask) => value & mask == 0,
        }
    }
}

impl Rule {
    /// 每条前提都成立。
    #[cfg(test)]
    pub(super) fn holds(&self, args: &[u64; 6]) -> bool {
        self.conds.iter().all(|cond| cond.holds(args))
    }
}

impl Entry {
    /// 这个调用号、这组参数命中这一项吗。
    #[cfg(test)]
    pub(super) fn matches(&self, nr: u32, args: &[u64; 6]) -> bool {
        self.nr == nr && (self.rules.is_empty() || self.rules.iter().any(|rule| rule.holds(args)))
    }
}

// ---------- 三层的规则表 ----------

/// B 层两种范围共有的部分：`creat`、`openat2`、`chdir`，按路径查元数据的一类，`socket` 与 `socketpair`。
/// 元数据一律拒绝，包括带 `AT_EMPTY_PATH` 的 `newfstatat`、`statx`：内核对非空路径仍按路径解析（规范第 4.7.5 节）。
fn layer_b_common() -> Vec<Entry> {
    use nr::{
        ACCESS, CHDIR, CREAT, FACCESSAT, FACCESSAT2, GETXATTR, LGETXATTR, LISTXATTR, LLISTXATTR,
        LSTAT, NEWFSTATAT, OPENAT2, READLINK, READLINKAT, SOCKET, SOCKETPAIR, STAT, STATFS, STATX,
    };
    [
        CREAT, OPENAT2, CHDIR, STAT, LSTAT, NEWFSTATAT, STATX, ACCESS, FACCESSAT, FACCESSAT2,
        READLINK, READLINKAT, STATFS, GETXATTR, LGETXATTR, LISTXATTR, LLISTXATTR, SOCKET,
        SOCKETPAIR,
    ]
    .into_iter()
    .map(Entry::any)
    .collect()
}

/// B 层：返回 EACCES 的那一组（规范第 4.7.1 节“B 层的范围”）。
fn layer_b(scope: ReadScope) -> Vec<Entry> {
    let mut entries = layer_b_common();
    match scope {
        // L2（有 Landlock）：`open`、`openat` 只在带写类标志时拒绝，只读打开放过去交给 Landlock。
        ReadScope::Landlock => {
            // `open(pathname, flags, mode)`：标志在 args[1]；`openat(dirfd, pathname, flags, mode)`：标志在 args[2]。
            entries.push(Entry::when(
                nr::OPEN,
                [Rule::low(1, Cmp::BitsSet(WRITE_FLAGS))],
            ));
            entries.push(Entry::when(
                nr::OPENAT,
                [Rule::low(2, Cmp::BitsSet(WRITE_FLAGS))],
            ));
        }
        // L1（没有 Landlock，仅锁死）：任何标志的 `open`、`openat`，以及 `getcwd`、`inotify_add_watch`、`uselib` 等
        // 其余只读的按路径调用（`statmount`、`listmount` 看挂载点，`fanotify_mark` 与 `inotify_add_watch` 同类）。
        // 写类的按路径调用不在这里：它们由 A 层按违规终止，比 EACCES 严格，内核取最严格的动作。
        ReadScope::LockOnly => {
            use nr::{
                FANOTIFY_MARK, GETCWD, INOTIFY_ADD_WATCH, LISTMOUNT, OPEN, OPENAT, STATMOUNT,
                USELIB,
            };
            entries.extend(
                [
                    OPEN,
                    OPENAT,
                    GETCWD,
                    INOTIFY_ADD_WATCH,
                    USELIB,
                    STATMOUNT,
                    LISTMOUNT,
                    FANOTIFY_MARK,
                ]
                .into_iter()
                .map(Entry::any),
            );
        }
    }
    entries
}

/// A 层的整张表：缺省拒绝的白名单（规范第 4.7.3 节的“最小放行清单”加“稳妥项”），加 C、B 两层管到的调用
/// （无条件放行，让那两层的错误码生效）。常用的排在前面。
/// 不含 `tkill`、`tgkill`、`kill`：签名里没有自身进程号，“目标必须等于自身”写不进过滤器，一个都不放行。
fn layer_a(params: &FilterParams) -> Vec<Entry> {
    use nr::{
        BRK, CLOCK_NANOSLEEP, CLONE, CLONE3, CLOSE, EXIT, EXIT_GROUP, FCNTL, FSTAT, FUTEX,
        GETRANDOM, GETTID, MADVISE, MMAP, MPROTECT, MREMAP, MUNMAP, PRCTL, READ, RESTART_SYSCALL,
        RT_SIGACTION, RT_SIGPROCMASK, RT_SIGRETURN, SCHED_YIELD, SIGALTSTACK, WRITE,
    };
    let mut entries = vec![
        Entry::any(READ),
        // `write` 只允许 fd 1、2。
        Entry::when(WRITE, [Rule::low(0, Cmp::Eq(1)), Rule::low(0, Cmp::Eq(2))]),
        Entry::any(FUTEX),
        Entry::any(CLOCK_NANOSLEEP),
        Entry::any(RT_SIGPROCMASK),
        Entry::any(RT_SIGRETURN),
        Entry::any(MMAP),
        Entry::any(MUNMAP),
        Entry::any(MPROTECT),
        // `mremap`：C 库的 `realloc` 扩大一块以 mmap 分配的大块时走它（musl 的 mallocng 与 glibc 都是这样）。L1 在真内核上
        // 跑 worker 的工作负载实测：`Vec` 逐 MiB 增长的第一步就被拦下，所以它是 Rust worker 正常运行必需的。只是本进程
        // 虚拟内存的整理（搬移、伸缩已有的映射），与 `mmap`、`munmap`、`mprotect` 同类，参数不限。
        Entry::any(MREMAP),
        Entry::any(MADVISE),
        Entry::any(BRK),
        Entry::any(GETTID),
        Entry::any(GETRANDOM),
        Entry::any(CLOSE),
        Entry::any(SCHED_YIELD),
        Entry::any(RESTART_SYSCALL),
        Entry::any(FSTAT),
        Entry::when(
            FCNTL,
            FCNTL_CMDS.iter().map(|cmd| Rule::low(1, Cmp::Eq(*cmd))),
        ),
        Entry::any(SIGALTSTACK),
        // `clone` 必须带 `CLONE_THREAD`、不带任何命名空间位、高 32 位为零。
        Entry::when(
            CLONE,
            [Rule::all([
                Cond::High {
                    arg: 0,
                    cmp: Cmp::Eq(0),
                },
                Cond::Low {
                    arg: 0,
                    cmp: Cmp::BitsClear(CLONE_NS_BITS),
                },
                Cond::Low {
                    arg: 0,
                    cmp: Cmp::BitsSet(CLONE_THREAD),
                },
            ])],
        ),
        // `prctl` 只放行 `PR_SET_NAME` 与 `PR_GET_*`（规范第 4.7.4 节）。
        Entry::when(
            PRCTL,
            [Rule::low(0, Cmp::Eq(PR_SET_NAME))].into_iter().chain(
                PR_GET_ALL
                    .iter()
                    .map(|option| Rule::low(0, Cmp::Eq(*option))),
            ),
        ),
        Entry::any(EXIT),
        Entry::any(EXIT_GROUP),
    ];
    // 没有“终止进程”时的 SIGSYS 守卫：`rt_sigaction` 的信号编号不得是 SIGSYS（规范第 4.7.2 节）。
    entries.push(match params.action {
        ViolationAction::KillProcess => Entry::any(RT_SIGACTION),
        ViolationAction::Trap => Entry::when(RT_SIGACTION, [Rule::low(0, Cmp::Ne(SIGSYS))]),
    });
    // C、B 两层管到的调用在 A 层放行。
    entries.push(Entry::any(CLONE3));
    entries.extend(layer_b(params.scope).iter().map(Entry::unconditional));
    entries
}

/// 按 [`FilterParams`] 组装三层规则表（安装次序 C、B、A）。
pub(super) fn tables(params: &FilterParams) -> Tables {
    Tables {
        clone3: vec![Entry::any(nr::CLONE3)],
        deny: layer_b(params.scope),
        allow: layer_a(params),
    }
}

// ---------- 编译 ----------

/// 架构检查：`arch` 不是 x86_64（含 `int 0x80` 的 i386 调用约定）、调用号带 x32 位，一律按违规动作处理。
/// 规范第 4.7.2 节：由本产品生成，三层都带，动作与 A 层一致；不得出现“只终止线程”。
fn arch_check(builder: &mut Builder, violation: u32) {
    builder.load_abs(bpf::OFF_ARCH);
    builder.jump_eq(AUDIT_ARCH_X86_64, 1, 0);
    builder.ret(violation);
    builder.load_abs(bpf::OFF_NR);
    builder.jump_set(X32_SYSCALL_BIT, 0, 1);
    builder.ret(violation);
}

/// 架构检查的指令数（测试核对程序开头时用）。
#[cfg(test)]
pub(super) const ARCH_CHECK_INSNS: usize = 6;

/// 编出一项：`JEQ nr`；是就进入各条规则的检查，命中返回 `matched`；不是、或没有一条规则成立，就重新读入调用号继续下一项。
fn emit_entry(builder: &mut Builder, entry: &Entry, matched: u32) {
    if entry.rules.is_empty() {
        // 不等就跳过返回指令。
        builder.jump_eq(entry.nr, 0, 1);
        builder.ret(matched);
        return;
    }
    // 每条规则占“2 × 前提数 + 1”条（每个前提一次读取一次跳转，末尾一条返回），最后一条是重新读入调用号。
    let body: usize = entry
        .rules
        .iter()
        .map(|rule| 2 * rule.conds.len() + 1)
        .sum();
    builder.jump_eq(entry.nr, 0, bpf::jump_offset(body));
    for rule in &entry.rules {
        // 一条规则占“2 × 前提数 + 1”条；前提不成立就落到这条规则之后：下一条规则，最后一条之后是重新读入调用号。
        let rule_at = builder.position();
        let after_rule = rule_at + 2 * rule.conds.len() + 1;
        for cond in &rule.conds {
            let (offset, cmp) = match cond {
                Cond::Low { arg, cmp } => (bpf::arg_low(*arg), cmp),
                Cond::High { arg, cmp } => (bpf::arg_high(*arg), cmp),
            };
            builder.load_abs(offset);
            // 落到下一条 = 前提成立；跳走 = 不成立，去这条规则之后。
            let fail = bpf::jump_offset(after_rule - (builder.position() + 1));
            match cmp {
                Cmp::Eq(k) => builder.jump_eq(*k, 0, fail),
                Cmp::Ne(k) => builder.jump_eq(*k, fail, 0),
                Cmp::BitsSet(mask) => builder.jump_set(*mask, 0, fail),
                Cmp::BitsClear(mask) => builder.jump_set(*mask, fail, 0),
            }
        }
        builder.ret(matched);
    }
    builder.load_abs(bpf::OFF_NR);
}

/// 把一张表编成一段程序：命中返回 `matched`，其余返回 `default`，架构不符与 x32 返回 `violation`。
fn compile(entries: &[Entry], matched: u32, default: u32, violation: u32) -> Vec<SockFilter> {
    let mut builder = Builder::new();
    arch_check(&mut builder, violation);
    for entry in entries {
        emit_entry(&mut builder, entry, matched);
    }
    builder.ret(default);
    builder.into_program()
}

/// 生成三层（规范第 4.7.1 节）。每段都经 [`bpf::validate`]，装不上的程序不会交出去。
pub(super) fn build(params: &FilterParams) -> Result<FilterSet, RulesError> {
    let violation = params.action.ret();
    let tables = tables(params);
    let c = compile(&tables.clone3, errno(ENOSYS), SECCOMP_RET_ALLOW, violation);
    let b = compile(&tables.deny, errno(EACCES), SECCOMP_RET_ALLOW, violation);
    let a = compile(&tables.allow, SECCOMP_RET_ALLOW, violation, violation);
    for program in [&c, &b, &a] {
        bpf::validate(program)?;
    }
    Ok(FilterSet {
        clone3: c,
        deny: b,
        allow: a,
    })
}
