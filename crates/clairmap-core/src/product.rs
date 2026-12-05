//! 产品标识。产品名为 `clairmap`；再改名时修改这里与各 crate 名称（见 AGENTS.md）。

/// 产品名，也用作 CLI 二进制名。
pub const CODE_NAME: &str = "clairmap";

/// 环境变量前缀，如 `CLAIRMAP_KEY_DIR`。
pub const ENV_PREFIX: &str = "CLAIRMAP_";

/// 数据目录名：Windows `%LOCALAPPDATA%\clairmap`，Linux `~/.local/share/clairmap`（PLT-007）。
pub const DATA_DIR_NAME: &str = "clairmap";

/// 密钥目录名，位于用户主目录下（PLT-007、D3）。
pub const KEY_DIR_NAME: &str = ".clairmap";

/// 沙箱 worker 可执行文件的名字（不含扩展名；Windows 上加 `.exe`）：放在运行时目录里，Windows 上按文件名登记 WER 排除
/// （docs/specs/sandbox.md 第 7.1、15.1 节）。改名时与 `crates/clairmap-worker` 的二进制名一起改。
pub const WORKER_BIN_NAME: &str = "clairmap-worker";
