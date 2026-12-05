//! 解析的交互钩子（ADR-0036 D62 第 3 点、D63 第 5 点）：核心不碰终端，把“要不要继续展开这棵树”“要不要输入口令”交给适配层问。
//!
//! 适配层创建引擎后用 [`crate::Engine::with_parse_prompts`] 接上自己的实现：CLI 只在交互终端里（stdin 与 stderr 都是终端，没有
//! `--json` / `--quiet`）接上在终端里询问的实现（`clairmap-cli` 的 `confirm` 一侧），GUI 弹对话框，MCP / 本地 API 没有人可问、用
//! [`NonInteractivePrompts`]。没有接时核心也用 [`NonInteractivePrompts`]（按配置键 `parse.on_long_tree`）。实现要 `Send + Sync`：
//! `confirm_long_tree` 在消费循环另开的一个线程上调用（实现可以一直阻塞到有人回答），等回答期间消费循环照常处理别的树，
//! 只有这棵树的任务不取；`ask_password` 在消费循环的线程上调用（此时没有任务在进行）。

use zeroize::Zeroizing;

use clairmap_contracts::config::LongTreePolicy;

/// 长树的确认请求（[`ParsePrompts::confirm_long_tree`] 的输入）。只有文档 ID 与有界整数，没有名称与路径。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LongTreePrompt {
    /// 树根的容器文档 ID（`doc_` 加 32 位十六进制）：这棵树是展开它产生的。
    pub document_id: String,
    /// 这棵树里已经展开出来的子文件数。
    pub children: u64,
    /// 这些子文件的总字节数。
    pub bytes: u64,
    /// 这棵树里还排着的任务按本机速度预计还要处理多久（秒，墙钟，已按并发数折算）。
    pub estimated_secs: u64,
    /// 提醒阈值（分钟）：预计耗时超过了它才问；0 表示从不提醒（这时核心不会调用）。
    pub confirm_minutes: u32,
    /// 这次是不是“翻一倍再问”：用户对同一棵树选过“继续”之后，预计耗时又翻了一倍。
    pub doubled: bool,
}

/// 用户对长树的回答（[`ParsePrompts::confirm_long_tree`] 的输出）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LongTreeDecision {
    /// 继续：这棵树照常处理；同一棵树的预计耗时再翻一倍才会再问。
    Continue,
    /// 暂缓这个压缩包：这棵树还排着的任务进 `held`，以后 `parse run --resume-held` 接着处理。
    Hold,
    /// 本次都继续：这次运行里不再问任何一棵树。
    ContinueAll,
}

/// 解析的交互钩子。`Send + Sync`：`confirm_long_tree` 在消费循环另开的线程上调用，`ask_password` 在消费循环的线程上调用。
pub trait ParsePrompts: Send + Sync {
    /// 长树确认（D62 第 3 点）：容器任务提交、子文件入队之后，这棵树的预计耗时超过 `parse.confirm_minutes` 时调用一次
    /// （同一时刻只问一棵树；别的树超了阈值的排在后面，前面的答了再问）。
    /// 实现展示“压缩包 X 展开出 N 个文件（共 Y），按本机速度预计还要 Z 分钟。继续 / 暂缓这个压缩包 / 本次都继续”并等回答。
    fn confirm_long_tree(&self, prompt: &LongTreePrompt) -> LongTreeDecision;

    /// 口令输入（D63 第 5 点）：`import`、`parse run`、`doc reparse` 在交互终端里运行、且本次运行有任务进了 `blocked` 时，
    /// 在结束前调用一次，`waiting` 是等待口令的文件数。实现提示“N 个加密文件需要口令，输入口令（直接回车跳过）”并无回显读入；
    /// 返回 `None` 表示跳过。核心拿到口令后等同 `password add`（加入口令本、重新入队、接着消费），直到回车跳过或不再有新的
    /// `blocked`。口令在 [`Zeroizing`] 里，用后即清。
    fn ask_password(&self, waiting: u64) -> Option<Zeroizing<String>>;
}

/// 非交互的实现：没有人可问。长树按配置键 `parse.on_long_tree` 处理（`continue` 照常处理、结果里给出预计耗时与提示，每棵树各
/// 判断一次；`hold` 直接暂缓）；口令不问（只在结果里计数，下一步建议 `clairmap password add`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NonInteractivePrompts {
    /// `parse.on_long_tree` 的生效值。
    pub on_long_tree: LongTreePolicy,
}

impl NonInteractivePrompts {
    /// 按配置构造。
    pub fn new(on_long_tree: LongTreePolicy) -> Self {
        Self { on_long_tree }
    }
}

impl ParsePrompts for NonInteractivePrompts {
    fn confirm_long_tree(&self, _prompt: &LongTreePrompt) -> LongTreeDecision {
        match self.on_long_tree {
            // 每棵树各算一次（同一棵树翻倍后不再算）：结果里的“超过阈值的树数”才数得全。
            LongTreePolicy::Continue => LongTreeDecision::Continue,
            LongTreePolicy::Hold => LongTreeDecision::Hold,
        }
    }

    fn ask_password(&self, _waiting: u64) -> Option<Zeroizing<String>> {
        None
    }
}

/// 测试用的脚本化钩子：长树的回答与口令按脚本给，记下问过什么。
#[cfg(test)]
pub(crate) mod fake {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use zeroize::Zeroizing;

    use super::{LongTreeDecision, LongTreePrompt, ParsePrompts};

    #[derive(Default)]
    pub(crate) struct ScriptedPrompts {
        decisions: Mutex<VecDeque<LongTreeDecision>>,
        passwords: Mutex<VecDeque<Option<&'static str>>>,
        /// 问过的长树确认（按顺序）。
        prompts: Mutex<Vec<LongTreePrompt>>,
        /// 问过口令时给出的等待数（按顺序）。
        asked: Mutex<Vec<u64>>,
    }

    impl ScriptedPrompts {
        /// 长树依次回答 `decisions`（用完后一律“继续”）；口令依次给 `passwords`（`None` 是回车跳过，用完后不再给）。
        pub(crate) fn new(
            decisions: &[LongTreeDecision],
            passwords: &[Option<&'static str>],
        ) -> Self {
            Self {
                decisions: Mutex::new(decisions.iter().copied().collect()),
                passwords: Mutex::new(passwords.iter().copied().collect()),
                ..Self::default()
            }
        }

        pub(crate) fn prompts(&self) -> Vec<LongTreePrompt> {
            self.prompts.lock().unwrap().clone()
        }

        pub(crate) fn asked(&self) -> Vec<u64> {
            self.asked.lock().unwrap().clone()
        }
    }

    impl ParsePrompts for ScriptedPrompts {
        fn confirm_long_tree(&self, prompt: &LongTreePrompt) -> LongTreeDecision {
            self.prompts.lock().unwrap().push(prompt.clone());
            self.decisions
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or(LongTreeDecision::Continue)
        }

        fn ask_password(&self, waiting: u64) -> Option<Zeroizing<String>> {
            self.asked.lock().unwrap().push(waiting);
            self.passwords
                .lock()
                .unwrap()
                .pop_front()
                .flatten()
                .map(|secret| Zeroizing::new(secret.to_string()))
        }
    }
}
