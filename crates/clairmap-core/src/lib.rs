//! 核心引擎（PLT-001）。
//!
//! 业务逻辑全部在这里；CLI、MCP、GUI、本地 API 都是适配层，只调用 [`Engine`] 与各业务模块的公开接口。
//!
//! - [`commands`]：命令注册表，每个命令只定义一次，驱动全部适配层（ARC-007）。
//! - [`paths`]：数据目录与密钥目录的解析（PLT-007）。
//! - `runtime`：首次初始化、全局状态的懒加载与启动恢复（PLT-005）：需要状态的命令才会触发，诊断命令不会。
//! - `modules/`：业务模块，每个模块拥有自己的表与迁移版本（ARC-005）。
//! - [`text`]：输入解码、有界读取、终端安全显示与文件名净化，适配层共用（NTE-001、LOG-004）。
//! - `infra/`：基础设施（加密、对象存储、数据库、任务队列、沙箱、插件宿主），只在本 crate 内使用。

pub mod commands;
mod config;
mod display;
mod doctor;
mod infra;
pub mod mcp;
pub mod modules;
pub mod paths;
pub mod product;
pub mod risk_read;
mod runtime;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
pub mod text;

use std::fmt;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, PoisonError};

use clairmap_contracts::audit::Via;
use clairmap_contracts::cli::{ContractVersion, VersionInfo};
use clairmap_contracts::system::{ClientInfo, DoctorReport, InitReport, KeyPathInfo};
use serde_json::Value;

use crate::runtime::Runtime;

pub use clairmap_platform::{HardenReport, harden_process};
pub use commands::{
    CommandError, CommandReply, LongTreeDecision, LongTreePrompt, NonInteractivePrompts,
    ParsePrompts, ProgressEvent, ProgressPhase,
};
pub use paths::{Locations, PathOverrides};
use zeroize::Zeroizing;

/// 进度回调：`Send + Sync`，在导入的提交线程里调用，事件不含路径或名称（见 [`Engine::with_progress`]）。
type ProgressSink = Arc<dyn Fn(ProgressEvent) + Send + Sync>;

/// 核心引擎的入口。
///
/// 持有运行环境（命令行对目录位置的覆盖、事件的入口）与懒加载的全局状态（主密钥、客户端记录、全局库），
/// 各适配层构造一次后反复调用。需要状态的命令首次运行时自动初始化（PLT-005），诊断命令不会。
pub struct Engine {
    overrides: PathOverrides,
    /// 环境变量的来源（目录解析与配置的环境变量层都从这里读）：生产代码是进程环境，测试注入固定的一组。
    env: config::EnvSource,
    via: Via,
    confirmation_window: String,
    /// 仅 stdio 授权分派器可设置，标记已经过项目白名单核验的原值读取入口。
    mcp_access: Option<Arc<clairmap_contracts::mcp::McpClientConfig>>,
    state: Mutex<Option<Arc<Runtime>>>,
    notices: Mutex<Vec<String>>,
    advice: Mutex<Vec<clairmap_contracts::cli::CommandAdvice>>,
    progress: Option<ProgressSink>,
    /// 适配层交给 `password add` 的一次性口令（[`Engine::with_password_input`]）：命令体取一次即清，`Zeroizing` 释放时清零。
    /// 口令不经命令行参数与参数 JSON（红线 8、LLM-001），只经这里在内存里交给核心。
    password_input: Mutex<Option<Zeroizing<String>>>,
    /// 带口令的调用（[`Engine::run_command_with_password`]）彼此串行：放进口令、执行、清掉剩下的，整段持有它，
    /// 免得一条调用的收尾清掉另一条刚放进去的口令。
    password_call: Mutex<()>,
    /// 解析的交互钩子（[`Engine::with_parse_prompts`]）；没有接时按配置给非交互的实现（[`commands::NonInteractivePrompts`]）。
    prompts: Option<Arc<dyn commands::ParsePrompts>>,
    /// 中断标志（[`Engine::with_interrupt`]）：适配层在 Ctrl-C 等时置起，支持中断的长操作看到后优雅收尾。
    interrupt: Option<Arc<AtomicBool>>,
    pipeline_yield: Option<Arc<AtomicBool>>,
    pipeline_rates: commands::pipeline::Rates,
}

/// 手写 `Debug`：进度回调与交互钩子是闭包，只说有没有；全局状态里有密钥，口令槽里可能有口令，都不经 `{:?}` 输出。
impl fmt::Debug for Engine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Engine")
            .field("via", &self.via)
            .field("has_progress", &self.progress.is_some())
            .field("has_password_input", &self.has_password_input())
            .field("has_prompts", &self.prompts.is_some())
            .field("has_interrupt", &self.interrupt.is_some())
            .finish_non_exhaustive()
    }
}

impl Default for Engine {
    fn default() -> Self {
        Self::with_overrides(PathOverrides::default())
    }
}

impl Engine {
    /// 创建引擎实例，目录位置按环境变量与默认位置解析。
    pub fn new() -> Self {
        Self::default()
    }

    /// 创建引擎实例，并带上命令行对目录位置的覆盖（`--key-dir`、`--data-dir`）。入口为 `cli`。
    pub fn with_overrides(overrides: PathOverrides) -> Self {
        // Linux：核心进程自己不可转储（docs/specs/sandbox.md 第 3.4 节第 8 条，H 的必备项）。各适配层都经这里构造引擎，
        // 在任何秘密值进入内存之前。失败不在这里处理：每次消费运行开始时的能力探测读回它，做不到即 `h` 缺失。
        #[cfg(target_os = "linux")]
        let _ = clairmap_platform::sandbox::make_core_nondumpable();
        Self {
            overrides,
            env: config::EnvSource::System,
            via: Via::Cli,
            confirmation_window: String::new(),
            mcp_access: None,
            state: Mutex::new(None),
            notices: Mutex::new(Vec::new()),
            advice: Mutex::new(Vec::new()),
            progress: None,
            password_input: Mutex::new(None),
            password_call: Mutex::new(()),
            prompts: None,
            interrupt: None,
            pipeline_yield: None,
            pipeline_rates: Default::default(),
        }
    }

    /// 指定写入审计事件的入口（`cli`、`mcp`、`gui`、`api` 等）。各适配层创建引擎后调用一次。
    #[must_use]
    pub fn with_via(mut self, via: Via) -> Self {
        self.via = via;
        self
    }

    /// 由桌面桥接层传入实际发起窗口的标签，供本进程内的拆分确认使用。
    #[must_use]
    pub fn with_confirmation_window(mut self, label: &str) -> Self {
        self.confirmation_window = label.to_owned();
        self
    }

    /// 不读以 `CLAIRMAP_` 开头的进程环境变量（前缀不区分大小写）：目录变量 `CLAIRMAP_KEY_DIR`、`CLAIRMAP_DATA_DIR` 与配置的环境变量层
    /// `CLAIRMAP_<键>` 都当作没有设置；其余变量（平台默认目录用到的 `LOCALAPPDATA`、`HOME` 等）照常，取的是此刻进程环境的快照。
    /// 给适配层自己的测试用：开发机或 CI 上设置的 `CLAIRMAP_…` 变量不会改变结果（ARC-013）。
    ///
    /// **只在测试构建里有**（本 crate 的 `cfg(test)`，或适配层在开发依赖里启用的 `test-support` 特性）：生产代码用它会让用户经
    /// 环境变量层打开的设置（如 `CLAIRMAP_DISPLAY_MASK_SECRETS=true`）被静默忽略，所以非测试构建里根本没有这个接口。
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn without_clairmap_env(mut self) -> Self {
        self.env = config::EnvSource::process_without_clairmap();
        self
    }

    /// 测试：用一组固定的环境变量代替进程环境（目录解析与配置的环境变量层都读它）。
    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_env(mut self, env: config::EnvSource) -> Self {
        self.env = env;
        self
    }

    /// 环境变量的来源。
    pub(crate) fn env(&self) -> &config::EnvSource {
        &self.env
    }

    /// 接上进度回调：长操作（`import`；切片 4 起还有解析的消费运行 `parse run` / `doc reparse`，每个任务结束后一次）运行时，
    /// 核心按各自的节奏调用它。
    ///
    /// 回调在导入的提交线程里调用，必须尽快返回（不要在里面做慢速 I/O 或长时间持锁）；事件只有计数，不含路径、文件名与来源
    /// （[`ProgressEvent`]）。各适配层创建引擎后调用一次；不接回调的引擎照常工作，只是没有进度。
    #[must_use]
    pub fn with_progress(mut self, sink: impl Fn(ProgressEvent) + Send + Sync + 'static) -> Self {
        self.progress = Some(Arc::new(sink));
        self
    }

    /// 接上解析的交互钩子（ADR-0036 D62 第 3 点、D63 第 5 点）：长树的确认与口令输入。核心不碰终端，把这两个问题交给
    /// 适配层问：CLI 在交互终端里询问，GUI 弹对话框；没有人可问的适配层用 [`NonInteractivePrompts`]。
    /// 不接时核心按配置键 `parse.on_long_tree` 用非交互的实现（长树照常处理或直接暂缓，不问口令）。
    /// 各适配层创建引擎后调用一次。
    #[must_use]
    pub fn with_parse_prompts(mut self, prompts: Arc<dyn commands::ParsePrompts>) -> Self {
        self.prompts = Some(prompts);
        self
    }

    /// 接上中断标志（ADR-0039 D93 第 8 点）：适配层在用户要求中断时置起它（CLI 是第一次 Ctrl-C，见
    /// `clairmap_platform::interrupt`），支持中断的长操作看到后不再认领新任务、进行中的不提交，以 `interrupted` 收尾，
    /// 结果数据照常返回（`interrupted` 为真）。目前只有 `extract run` 看这个标志；导入与解析的消费运行还没有中断机制，
    /// 不看它（中断它们只能结束进程，走崩溃恢复）。标志置起后不再复位。不接时不中断。
    #[must_use]
    pub fn with_interrupt(mut self, flag: Arc<AtomicBool>) -> Self {
        self.interrupt = Some(flag);
        self
    }

    /// 适配层在有前台工作时置起信号，流水线在批间让行。
    #[must_use]
    pub fn with_pipeline_yield(mut self, flag: Arc<AtomicBool>) -> Self {
        self.pipeline_yield = Some(flag);
        self
    }

    pub(crate) fn pipeline_should_yield(&self) -> bool {
        self.pipeline_yield
            .as_ref()
            .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
    }

    /// 适配层接上的中断标志（没有接时为 `None`）。
    pub(crate) fn interrupt(&self) -> Option<Arc<AtomicBool>> {
        self.interrupt.clone()
    }

    /// 交互钩子：适配层接上的那一个，或按配置给的非交互实现（`parse.on_long_tree` 的生效值由调用方传入）。
    pub(crate) fn parse_prompts(
        &self,
        on_long_tree: clairmap_contracts::config::LongTreePolicy,
    ) -> Arc<dyn commands::ParsePrompts> {
        self.prompts
            .clone()
            .unwrap_or_else(|| Arc::new(commands::NonInteractivePrompts::new(on_long_tree)))
    }

    /// 交给引擎一个一次性口令，供随后的 `password add` 取用（ADR-0036 D63 第 4 点）。适配层读入口令（交互终端里无回显读入，
    /// 或 `--stdin` 读一行）后、调用 `run_command("password.add", …)` 之前调用；命令体用 [`Engine::take_password_input`]
    /// 取一次即清，没有用上的口令随引擎释放时清零（`Zeroizing`）。口令不经命令行参数与参数 JSON，不进日志、审计与临时文件。
    #[must_use]
    pub fn with_password_input(self, password: Zeroizing<String>) -> Self {
        *self
            .password_input
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(password);
        self
    }

    /// 取走一次性口令（`password add` 的命令体用，只在本 crate 里调用）：取一次即清。
    pub(crate) fn take_password_input(&self) -> Option<Zeroizing<String>> {
        std::mem::take(
            &mut *self
                .password_input
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        )
    }

    fn has_password_input(&self) -> bool {
        self.password_input
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    /// 把核心的进度事件转给适配层的回调（没有回调时什么也不做）。
    pub(crate) fn emit_progress(&self, event: ProgressEvent) {
        if let Some(sink) = &self.progress {
            sink(event);
        }
    }

    /// 取走自上次以来产生的一次性提示（如新生成了主密钥，提示它的位置与备份建议），由适配层决定怎么呈现。
    ///
    /// 提示不属于命令的结果：CLI 把它写到 stderr，`--json` 时也只写 stderr，不污染 stdout 的 JSON。
    /// 命令失败时也应调用（例如运行时已经加载、提示已经产生，随后命令本身失败）。初始化自己失败的那次运行不产生
    /// “新生成了主密钥”的提示：它在初始化最终成功的那次运行里出现，恰好一次（见 `runtime` 模块文档的待办标记）。提示不含密钥内容。
    pub fn take_notices(&self) -> Vec<String> {
        let mut notices =
            std::mem::take(&mut *self.notices.lock().unwrap_or_else(PoisonError::into_inner));
        notices.extend(self.take_advice().into_iter().map(|advice| advice.message));
        notices
    }

    /// 取走结构化的一次性提示。需要代码的适配层先调用此方法，再取普通文字提示。
    pub fn take_advice(&self) -> Vec<clairmap_contracts::cli::CommandAdvice> {
        let mut advice =
            std::mem::take(&mut *self.advice.lock().unwrap_or_else(PoisonError::into_inner));
        if let Some(runtime) = self.loaded_runtime() {
            advice.extend(std::mem::take(
                &mut *runtime
                    .project_advice
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner),
            ));
        }
        advice
    }

    pub(crate) fn push_advice(&self, advice: clairmap_contracts::cli::CommandAdvice) {
        self.advice
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(advice);
    }

    fn remind_memory_protection_fallback(&self) {
        if self.via != Via::Mcp
            && infra::db::memory_protection_fell_back()
            && let Ok(locations) = self.locations()
            && let Some(advice) =
                doctor::memory_protection_fallback_advice(&locations.data_dir.path)
        {
            self.push_advice(advice);
        }
    }

    fn push_notices(&self, notices: Vec<String>) {
        self.notices
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(notices);
    }

    /// 全局状态：首次调用时加载，缺什么就补什么（自动初始化，见 `runtime` 模块文档），之后复用。
    /// 需要状态的命令从这里取；`doctor`、`key path`、`version` 不得调用它。
    pub(crate) fn runtime(&self) -> Result<Arc<Runtime>, CommandError> {
        let runtime = self.load_runtime()?;
        // 非只读命令在执行自身效果之前补记延后的主密钥导入（SEC-014，见 `runtime::settle_for_write_command`）：
        // 只在 `commands::run` 为非只读命令开的作用域里（与 `init` 自己开的写作用域里）发生，其余情形什么也不做。
        runtime::settle_for_write_command(&runtime)?;
        Ok(runtime)
    }

    fn load_runtime(&self) -> Result<Arc<Runtime>, CommandError> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(runtime) = state.as_ref() {
            return Ok(Arc::clone(runtime));
        }
        let locations = self.locations()?;
        let (runtime, notices) = runtime::open(&locations, self.via)?;
        self.push_notices(notices);
        let runtime = Arc::new(runtime);
        *state = Some(Arc::clone(&runtime));
        Ok(runtime)
    }

    /// 已经加载的全局状态；还没有加载时返回 `None`，**绝不触发初始化**。写命令收尾时的检查点钩子用它（LOG-002）：
    /// 没有加载运行时的命令（诊断命令、不自动初始化的命令）不会因为钩子而初始化。
    pub(crate) fn loaded_runtime(&self) -> Option<Arc<Runtime>> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(Arc::clone)
    }

    /// `init`：生成主密钥与客户端身份，建立全局库与默认项目（PLT-005）。可重复运行：已有的一概保留，
    /// 中途中断的补齐；每次都重新核对，报告反映这一次的真实情况。
    ///
    /// 只在本 crate 里调用（命令 `init` 经 [`Engine::run_command`]，适配层不直接调用它）；init 本身就是写命令，
    /// 不在任何命令作用域里被调用时自己开写作用域，所以照样先补记延后的主密钥导入（SEC-014）。
    pub(crate) fn init(&self) -> Result<InitReport, CommandError> {
        let _scope = runtime::WriteCommandScope::enter_write_if_outside();
        let locations = self.locations()?;
        let (runtime, notices) = runtime::open_for_init(&locations, self.via)?;
        self.push_notices(notices);
        runtime::settle_for_write_command(&runtime)?;
        let report = runtime.report();
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.is_none() {
            *state = Some(Arc::new(runtime));
        }
        Ok(report)
    }

    /// `client info`：本机的客户端 ID 与设备公钥（PLT-006）。需要状态，首次运行时自动初始化；只读命令，不补记延后的主密钥导入。
    /// 只在本 crate 里调用（命令 `client.info` 经 [`Engine::run_command`]）。
    pub(crate) fn client_info(&self) -> Result<ClientInfo, CommandError> {
        Ok(self.runtime()?.client_info())
    }

    /// 执行一个由核心引擎负责的命令（ARC-007）。
    ///
    /// `name` 是注册表里的规范名（如 `key.path`），`params` 是该命令参数类型的 JSON 形态
    /// （无参数的命令可传 `Value::Null`）。返回值的 `data` 是输出类型的 JSON 形态，
    /// `error` 不为空时表示带结果的失败（如 `doctor` 发现错误级问题）。
    pub fn run_command(&self, name: &str, params: Value) -> Result<CommandReply, CommandError> {
        commands::run(self, name, params)
    }

    /// 带一个口令执行命令（ADR-0043 D136）：给长期持有引擎的适配层（界面）用，效果同先 [`Engine::with_password_input`]
    /// 再 [`Engine::run_command`]，但不消耗引擎。只接受定义里标了 [`commands::CommandSpec::password_input`] 的命令，
    /// 其余以 `USAGE` 拒绝、不执行。命令结束后（无论成败）没有用上的口令立即清零丢弃，不留在引擎里给后面的命令。
    /// 同一个引擎上带口令的调用彼此串行（口令槽只有一个）。
    pub fn run_command_with_password(
        &self,
        name: &str,
        params: Value,
        password: Zeroizing<String>,
    ) -> Result<CommandReply, CommandError> {
        let takes_password = commands::registry()
            .iter()
            .any(|spec| spec.name == name && spec.password_input);
        if !takes_password {
            return Err(CommandError::usage(format!("命令 {name} 不接受口令输入")));
        }
        let _serial = self
            .password_call
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *self
            .password_input
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(password);
        let reply = self.run_command(name, params);
        drop(self.take_password_input());
        reply
    }

    /// 破坏性命令（副作用为 [`commands::Effect::Destructive`]）执行前要展示给用户的确认内容：
    /// 说明将要销毁什么、规模多大、能不能恢复（[`commands::Confirmation::text`]）。适配层把它展示给用户并请求确认
    /// （CLI 在终端里询问，没有终端时要求 `--yes`），确认后用 [`commands::Confirmation::params`]（选择文本已固定为确认时解析出的对象）
    /// 再带 `yes = true` 执行命令（SEC-011、command-api.md 第 4 节）。
    ///
    /// 非破坏性命令返回 `None`；被影响的对象不存在、或命令一定会被拒绝（如删除默认项目）时返回错误，不必再询问。
    pub fn confirmation(
        &self,
        name: &str,
        params: Value,
    ) -> Result<Option<commands::Confirmation>, CommandError> {
        commands::confirmation(self, name, &params)
    }

    /// 数据目录与密钥目录的位置（PLT-007）。优先级：命令参数 > 环境变量 > 默认位置。
    pub fn locations(&self) -> Result<Locations, paths::PathError> {
        paths::resolve(
            &self.overrides,
            &|name| self.env.get(name),
            paths::Os::current(),
        )
    }

    /// `key path`：密钥目录与主密钥文件的位置，不读取密钥内容。
    pub fn key_path_info(&self) -> Result<KeyPathInfo, CommandError> {
        Ok(doctor::key_path_info(&self.locations()?))
    }

    /// `doctor`：只读自检（PLT-011）。有错误级发现时由命令层转为 `CHECK_FAILED`。
    pub fn doctor(&self) -> Result<DoctorReport, CommandError> {
        let locations = self.locations()?;
        let data_dir = &locations.data_dir.path;
        infra::db::prepare_memory_protection(data_dir);
        let mut report = doctor::diagnose_system(&locations, self.via != Via::Gui);
        doctor::add_memory_protection(&mut report, data_dir);
        doctor::add_env_findings(&mut report, &self.env.clairmap_names());
        Ok(report)
    }

    /// 产品版本与各契约的主版本。
    pub fn version_info(&self) -> VersionInfo {
        VersionInfo {
            product: product::CODE_NAME.to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            contracts: clairmap_contracts::registry()
                .into_iter()
                .map(|contract| ContractVersion {
                    name: contract.name.to_string(),
                    version: contract.version,
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::system::{InitStatus, InitStep};

    use super::*;
    use crate::infra::ids::is_uuid_v7;
    use crate::modules::audit::list_events;
    use crate::runtime::test_support::Env;

    #[test]
    fn plt_001_engine_reports_product_and_contract_versions() {
        let info = Engine::new().version_info();
        assert_eq!(info.product, product::CODE_NAME);
        assert!(info.contracts.iter().any(|c| c.name == "ir.document"));
    }

    /// 两个目录都显式指定的引擎：位置不依赖本机环境变量，目录指向不存在的临时位置，不会创建任何东西；
    /// 也不读 `CLAIRMAP_` 开头的进程环境变量（本机设置的 `CLAIRMAP_…` 变量不影响结果）。
    fn engine_with_fake_dirs(tag: &str) -> (Engine, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!("clairmap-core-{}-{tag}", std::process::id()));
        let engine = Engine::with_overrides(PathOverrides {
            key_dir: Some(root.join("keys")),
            data_dir: Some(root.join("data")),
        })
        .without_clairmap_env();
        (engine, root)
    }

    #[test]
    fn plt_007_engine_applies_overrides_to_locations() {
        let (engine, root) = engine_with_fake_dirs("locations");
        let locations = engine.locations().expect("两个目录都已指定");
        assert_eq!(locations.key_dir.path, root.join("keys"));
        assert_eq!(locations.data_dir.path, root.join("data"));
        assert_eq!(
            locations.key_dir.source,
            clairmap_contracts::system::PathSource::Argument
        );
        assert_eq!(
            locations.master_key_path(),
            root.join("keys").join("master.key")
        );
    }

    #[test]
    fn plt_007_key_path_command_reports_overridden_location() {
        let (engine, root) = engine_with_fake_dirs("key-path");
        let reply = engine
            .run_command("key.path", Value::Null)
            .expect("key.path 成功");
        assert!(reply.error.is_none());
        let info: KeyPathInfo = serde_json::from_value(reply.data).expect("输出符合 KeyPathInfo");
        assert_eq!(info.key_dir.path, root.join("keys").display().to_string());
        assert_eq!(
            info.master_key.path,
            root.join("keys").join("master.key").display().to_string()
        );
        assert!(!info.master_key.exists);
        assert!(!root.exists(), "key path 不得创建任何目录");
    }

    #[test]
    fn plt_011_doctor_command_error_matches_its_report() {
        let (engine, root) = engine_with_fake_dirs("doctor");
        let reply = engine
            .run_command("doctor", Value::Null)
            .expect("doctor 有结果");
        let report: DoctorReport =
            serde_json::from_value(reply.data).expect("输出符合 DoctorReport");
        // 本测试进程可能尚未加固，加固类发现是否出现取决于测试顺序；只断言两者互相一致。
        match reply.error {
            Some(error) => {
                assert_eq!(error.code, clairmap_contracts::cli::ErrorCode::CheckFailed);
                assert!(report.summary.errors > 0);
            }
            None => assert_eq!(report.summary.errors, 0),
        }
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.code == doctor::codes::NOT_INITIALIZED)
        );
        assert!(!root.exists(), "doctor 不得创建任何目录");
    }

    #[test]
    fn plt_011_doctor_with_errors_fails_with_check_failed_but_keeps_the_report() {
        let (engine, _) = engine_with_fake_dirs("failed");
        let mut report = engine.doctor().expect("有报告");
        report.summary.errors = 2;
        let reply = commands::doctor_reply(report.clone());
        let error = reply.error.expect("有错误级发现时失败");
        assert_eq!(error.code, clairmap_contracts::cli::ErrorCode::CheckFailed);
        assert!(error.message.contains('2'));
        assert_eq!(reply.data.as_ref(), Some(&report), "失败时仍给出完整报告");

        report.summary.errors = 0;
        assert!(commands::doctor_reply(report).error.is_none());
    }

    #[test]
    fn plt_001_engine_can_be_shared_between_threads_by_the_adapters() {
        // MCP 与本地 API 常驻服务会在多个线程里共用一个引擎。
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<Engine>();
    }

    #[test]
    fn plt_005_init_command_reports_each_step_and_is_idempotent() {
        let env = Env::new();
        let engine = env.engine();
        let reply = engine.run_command("init", Value::Null).expect("init 成功");
        assert!(reply.error.is_none());
        let report: InitReport = serde_json::from_value(reply.data).expect("输出符合 InitReport");
        assert!(report.changed);
        // runtime 子目录的授权一步在测试构建里走替身，没给它目录时记 skipped（不碰真实的访问控制）；其余各步都是新建。
        let runtime_acl = |report: &InitReport| {
            report
                .steps
                .iter()
                .find(|result| result.step == InitStep::RuntimeAcl)
                .map(|result| result.status)
        };
        assert_eq!(runtime_acl(&report), Some(InitStatus::Skipped));
        assert!(
            report
                .steps
                .iter()
                .filter(|result| result.step != InitStep::RuntimeAcl)
                .all(|result| result.status == InitStatus::Created)
        );
        assert!(is_uuid_v7(&report.client_id) && is_uuid_v7(&report.default_project_id));
        assert_eq!(engine.take_notices().len(), 1, "新生成主密钥时提示一次");
        assert!(engine.take_notices().is_empty(), "提示取走后不再出现");
        let master_key = env.master_key_bytes();

        // 同一个引擎再运行，报告反映真实情况：已全部就绪，不再提示，密钥不变。
        let again: InitReport = serde_json::from_value(
            engine
                .run_command("init", Value::Null)
                .expect("再次 init")
                .data,
        )
        .expect("输出符合 InitReport");
        assert!(!again.changed);
        assert_eq!(runtime_acl(&again), Some(InitStatus::Skipped));
        assert!(
            again
                .steps
                .iter()
                .filter(|result| result.step != InitStep::RuntimeAcl)
                .all(|result| result.status == InitStatus::Existing)
        );
        assert_eq!(
            (&again.client_id, &again.default_project_id),
            (&report.client_id, &report.default_project_id)
        );
        assert!(engine.take_notices().is_empty());
        assert_eq!(env.master_key_bytes(), master_key);
    }

    #[test]
    fn plt_006_client_info_initializes_on_first_use_and_is_stable() {
        let env = Env::new();
        let engine = env.engine();
        let reply = engine
            .run_command("client.info", Value::Null)
            .expect("client info 成功");
        let info: ClientInfo = serde_json::from_value(reply.data).expect("输出符合 ClientInfo");
        assert!(is_uuid_v7(&info.client_id));
        assert_eq!(info.fingerprint.len(), 64);
        assert_eq!(
            engine.take_notices().len(),
            1,
            "自动初始化时同样提示密钥位置"
        );
        assert!(
            env.master_key_path().is_file(),
            "需要状态的命令首次运行时自动初始化"
        );

        // 与 client.json 里记录的公开部分一致；输出里没有私钥。
        let record: serde_json::Value = serde_json::from_slice(
            &std::fs::read(env.data_dir().join("client.json")).expect("读 client.json"),
        )
        .expect("JSON");
        assert_eq!(record["client_id"], info.client_id);
        assert_eq!(record["fingerprint"], info.fingerprint);
        assert_eq!(record["signing_public_key"], info.signing_public_key);
        assert_eq!(record["agreement_public_key"], info.agreement_public_key);
        let text = serde_json::to_string(&info).expect("序列化");
        assert!(!text.contains(record["sealed_private_keys"].as_str().expect("有密文")));

        // 另一个引擎实例得到同一份身份，也不再提示。
        let other = env.engine();
        let again = other.client_info().expect("再次读取");
        assert_eq!(again, info);
        assert!(other.take_notices().is_empty());
    }

    #[test]
    fn plt_006_fresh_environments_never_share_an_identity() {
        let (a, b) = (Env::new(), Env::new());
        let info_a = a.engine().client_info().expect("a");
        let info_b = b.engine().client_info().expect("b");
        assert_ne!(info_a.client_id, info_b.client_id);
        assert_ne!(info_a.fingerprint, info_b.fingerprint);
    }

    #[test]
    fn log_001_the_entry_point_is_recorded_in_events() {
        let env = Env::new();
        let engine = env.engine().with_via(Via::Mcp);
        engine.init().expect("初始化");
        let runtime = engine.runtime().expect("状态");
        let events = list_events(&runtime.global).expect("读事件");
        let init = events
            .iter()
            .find(|event| event.action == "init")
            .expect("init 事件");
        assert_eq!(init.via, "mcp");
        assert!(
            events
                .iter()
                .filter(|event| event.action == "project_create")
                .all(|event| event.via == "mcp")
        );
    }

    #[test]
    fn plt_005_diagnostic_commands_do_not_initialize_but_point_to_init() {
        let (engine, root) = engine_with_fake_dirs("no-auto-init");
        for name in ["doctor", "key.path", "version"] {
            engine
                .run_command(name, Value::Null)
                .unwrap_or_else(|error| panic!("{name} 应有结果：{error}"));
        }
        assert!(!root.exists(), "只读的诊断命令不得创建任何目录或文件");
        assert!(engine.take_notices().is_empty());
        let report = engine.doctor().expect("有报告");
        let finding = report
            .findings
            .iter()
            .find(|f| f.code == doctor::codes::NOT_INITIALIZED)
            .expect("报告未初始化");
        assert!(
            finding
                .fix
                .as_deref()
                .is_some_and(|fix| fix.contains("clairmap init"))
        );
    }
}
