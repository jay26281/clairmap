//! 密钥与加密：主密钥文件、信封加密层级、项目 ID 密钥、对象流式加密、算法套件（SEC-*，见 docs/specs/crypto.md）。
//! 基础设施：只被业务模块使用，适配层不得直接调用（PLT-001）。
//!
//! 目前已实现：
//!
//! - [`object`]：对象流式加密（ADR-0025）。STREAM（`aead-stream` 的 BE32）加 XChaCha20-Poly1305，对象文件布局 v1（`std-v1`）。
//!   `aead-stream`、`chacha20poly1305` 只在这个子模块里使用，对外只有 clairmap 自有的类型与函数。
//!   各子模块各管各的类型与错误，所以不在这里平铺再导出（避免以后出现多个 `Error`）。
//! - [`keystore`]：密钥层级与密钥文件（crypto.md 第 3–5 节）。主密钥 `master.key`、HKDF 子密钥、信封包裹、
//!   客户端记录 `client.json`（设备身份）、项目密钥文件 `project.key`（DEK 与项目 ID 密钥）。

pub mod keystore;
pub mod object;
