# 覆盖率引导测试（ARC-011）

Linux x86_64，稳定版 Rust；用 `rustup component add llvm-tools-preview` 安装与构建同版本的 LLVM 工具。需要 Python 3.9+、能构建 worker 的 C++ 工具链。没有新 crate、nightly、默认 `RUSTFLAGS` 或发布构建改动。

```sh
python3 -I fuzz/coverage.py --self-test
python3 -I fuzz/coverage.py --seconds 60
```

- Rust 测试二进制用 `cargo rustc --profile test` 单独插桩，Python 驱动每例通过 stdin 传不超过 8 KiB 的合成输入。每例的 `llvm-profdata` 计数以函数、函数哈希、计数序号区分；变异命中新计数才进入后续变异队列。报告给命中数、变异数与留种数。计数只覆盖 worker crate 自身（含展开及单态化到该 crate 的代码），不覆盖单独编译的第三方库及 C++；没有 ASan/UBSan。
- `parser` 经内存中的核心替身运行正式 text、container、PDF、image 解析会话（无 OCR 模型）；`protocol` 检查 worker 方向的帧、任务 JSON、限额及取数答复。测试 harness 不代替真实沙箱、核心接收方向的输出验证或现有恶意样本回归。输入通过管道传输；测试进程不转储，panic 不回显输入；每例 5 秒，CI 每目标 30 秒（不含构建）。回归种子总会先运行，包含初始合成种子及 `regressions/<目标>/*.hex`。
- CI 不上传用例或 profile。失败只报目标、变异种子、例号与输入 SHA-256；同提交、同工具链及同一 Python 版本下可用相同 `--seed`、更长的 `--seconds`，并用 `--max-mutations` 控制执行到失败附近。本地可选 `--failure-dir <私有目录>` 保留**只由测试生成**的失败输入，不要放用户资料。审核输入、缩小到最小可复现样本、修正后用 `--target parser|protocol --replay <样本.hex>` 验证；提交纯合成的最小样本到 `regressions/<目标>/`，并说明覆盖的解析契约。能在真实沙箱回归的再补现有端到端测试。不要从系统转储或产品数据目录复制样本。
