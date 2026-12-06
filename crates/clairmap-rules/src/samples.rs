//! 样例执行的内部实现（ADR-0039 D96 第 7 点；由 s8-a2 实现），经
//! [`Ruleset::run_samples`](crate::engine::Ruleset::run_samples) 暴露。
//!
//! 每条规则至少一正一负样例；正样例必须命中并满足 `expect_*`，负样例必须不命中。
//! 失败只报规则 ID、样例下标与失败方式，不带样例文本（LOG-004）。
//!
//! 步骤 0 的骨架：空文件，逻辑全在 [`Ruleset::run_samples`](crate::engine::Ruleset::run_samples) 的空实现里。
