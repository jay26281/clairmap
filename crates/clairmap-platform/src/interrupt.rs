//! Ctrl-C 与终止信号（ADR-0039 D93 第 8 点）：第一次只置一个中断标志，让核心按已有逻辑优雅收尾；第二次立即退出。
//!
//! - [`install`]：安装进程级的处理（幂等，重复调用返回同一个中断源）。Windows 用 `SetConsoleCtrlHandler`，处理
//!   `CTRL_C_EVENT` 与 `CTRL_BREAK_EVENT`；Unix 用 `sigaction`，处理 `SIGINT` 与 `SIGTERM`。系统调用只在 `win.rs` /
//!   `unix.rs`（全部 `unsafe` 限定在那两个文件），本模块是安全的门面与按键计数的逻辑。
//! - 第一次收到：记下退出码、置起标志，**不退出**；调用方（核心的长操作）看到标志后不再认领新任务、进行中的不提交，
//!   以 `interrupted` 收尾。第二次收到：立即以退出码结束进程（Windows 是 `TerminateProcess`，Unix 是 `_exit`），
//!   不跑任何收尾——这就是“进程被杀”的崩溃路径，下次启动时由启动恢复处理。
//! - 信号处理函数里只做原子操作（加载已初始化的状态、计数、置标志）与立即退出，都是异步信号安全的；
//!   “再按一次强制退出”之类的提示由调用方在自己的轮询或收尾处打印。
//! - 标志是一次性的：置起后不再复位。CLI 每个进程只跑一条命令，正合适；常驻的适配层（GUI）不用信号，用 [`Interrupt::manual`]。
//!
//! 退出码：Ctrl-C（Unix 的 `SIGINT`、Windows 的 Ctrl-C 与 Ctrl-Break）是 130，`SIGTERM` 是 143，即 shell 的“128 加信号编号”约定。

use std::io;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

/// Ctrl-C（`SIGINT`）中断后的退出码：128 加信号编号 2。
pub const EXIT_CODE_INTERRUPT: u8 = 130;

/// 一次按键（或一个信号）之后该怎么做。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Press {
    /// 第一次：标志已置起，不退出，等调用方优雅收尾。
    Graceful,
    /// 第二次及以后：立即以这个退出码结束进程。
    Force(u8),
}

/// 中断的共享状态：标志、收到的次数与第一次的退出码。信号处理函数只读写这里的原子量。
#[derive(Debug)]
struct State {
    flag: Arc<AtomicBool>,
    presses: AtomicU32,
    code: AtomicU8,
}

impl State {
    fn new() -> Self {
        Self {
            flag: Arc::new(AtomicBool::new(false)),
            presses: AtomicU32::new(0),
            code: AtomicU8::new(0),
        }
    }

    /// 记一次按键：第一次记下退出码、置起标志；之后的每一次都要求立即退出。只有原子操作，可以在信号处理函数里调用。
    fn press(&self, code: u8) -> Press {
        if self.presses.fetch_add(1, Ordering::SeqCst) == 0 {
            self.code.store(code, Ordering::SeqCst);
            self.flag.store(true, Ordering::SeqCst);
            Press::Graceful
        } else {
            Press::Force(code)
        }
    }
}

/// 进程级的状态：先建好再装系统处理，所以处理函数运行时它一定已经初始化。
static GLOBAL: OnceLock<Arc<State>> = OnceLock::new();
/// 系统处理是否已经装上（装失败时下次还可以再试）。
static INSTALLED: Mutex<bool> = Mutex::new(false);

/// 中断源：可以克隆，克隆之间共享同一个标志。
#[derive(Debug, Clone)]
pub struct Interrupt {
    state: Arc<State>,
}

impl Interrupt {
    /// 不接任何信号的中断源（GUI 的“停止”按钮、测试）：只有调用 [`Interrupt::request`] 才会置起标志，永远不会强制退出。
    pub fn manual() -> Self {
        Self {
            state: Arc::new(State::new()),
        }
    }

    /// 中断标志，交给核心（如 `Engine::with_interrupt`）；置起后不再复位。
    pub fn flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.state.flag)
    }

    /// 是否已经要求中断。
    pub fn requested(&self) -> bool {
        self.state.flag.load(Ordering::SeqCst)
    }

    /// 已经要求中断时，进程应以哪个退出码结束（130 或 143，见模块文档）；还没有要求时为 `None`。
    pub fn exit_code(&self) -> Option<u8> {
        self.requested()
            .then(|| match self.state.code.load(Ordering::SeqCst) {
                0 => EXIT_CODE_INTERRUPT,
                code => code,
            })
    }

    /// 以程序的方式要求中断（等同第一次 Ctrl-C，退出码 130）；再次调用不会强制退出。
    pub fn request(&self) {
        let _ = self.state.press(EXIT_CODE_INTERRUPT);
    }
}

/// 安装进程级的 Ctrl-C 与终止信号处理（见模块文档），返回中断源。幂等：再次调用返回同一个中断源，不重复安装。
///
/// 安装失败（系统调用报错）时返回错误，进程保持系统缺省的行为（Ctrl-C 直接结束进程）；调用方照常运行即可。
/// Unix 上启动时就被忽略的信号（如 `nohup`、非交互 shell 的后台作业里的 `SIGINT`）保持忽略，不接管。
pub fn install() -> io::Result<Interrupt> {
    let state = Arc::clone(GLOBAL.get_or_init(|| Arc::new(State::new())));
    let mut installed = INSTALLED.lock().unwrap_or_else(PoisonError::into_inner);
    if !*installed {
        #[cfg(windows)]
        crate::win::install_interrupt_handler()?;
        #[cfg(unix)]
        crate::unix::install_interrupt_handler()?;
        *installed = true;
    }
    Ok(Interrupt { state })
}

/// 系统处理函数的入口（`win.rs` / `unix.rs` 调用，可能在信号处理上下文里）：只做原子操作。
/// 返回 `Some(退出码)` 时调用方必须立即结束进程。进程级状态还不存在时（不会发生：先建状态再装处理）按立即退出处理。
pub(crate) fn on_signal(code: u8) -> Option<u8> {
    match GLOBAL.get().map(|state| state.press(code)) {
        Some(Press::Graceful) => None,
        Some(Press::Force(code)) => Some(code),
        None => Some(code),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 第一次只置标志、不退出，并记下退出码；第二次（不论哪个信号）要求立即退出，退出码按这一次的信号。
    // REQ: NFR-005
    #[test]
    fn nfr_005_first_press_only_sets_the_flag_and_the_second_forces_exit() {
        let state = State::new();
        assert!(!state.flag.load(Ordering::SeqCst));
        assert_eq!(state.press(130), Press::Graceful);
        assert!(state.flag.load(Ordering::SeqCst), "第一次置起标志");
        assert_eq!(state.press(130), Press::Force(130));
        assert_eq!(state.press(143), Press::Force(143));
        assert!(state.flag.load(Ordering::SeqCst), "标志不复位");
        assert_eq!(state.code.load(Ordering::SeqCst), 130, "退出码按第一次");
    }

    /// 手动的中断源：不置标志时没有退出码；`request` 置起标志、退出码 130，多次调用也不会要求强制退出；克隆共享同一个标志。
    // REQ: NFR-005
    #[test]
    fn nfr_005_manual_interrupt_shares_one_flag_and_never_forces_exit() {
        let interrupt = Interrupt::manual();
        let clone = interrupt.clone();
        let flag = interrupt.flag();
        assert!(!interrupt.requested());
        assert_eq!(interrupt.exit_code(), None);
        clone.request();
        clone.request();
        assert!(flag.load(Ordering::SeqCst));
        assert!(interrupt.requested());
        assert_eq!(interrupt.exit_code(), Some(EXIT_CODE_INTERRUPT));
    }

    /// 第一次是 `SIGTERM` 时退出码是 143（128 + 15）。
    // REQ: NFR-005
    #[test]
    fn nfr_005_exit_code_follows_the_first_signal() {
        let interrupt = Interrupt::manual();
        assert_eq!(interrupt.state.press(143), Press::Graceful);
        assert_eq!(interrupt.exit_code(), Some(143));
    }
}
