# ADR-0004 技术栈：Rust + Tauri 2

- 状态：已接受（解析部分由 ADR-0021 修订：按格式择优，Rust 与内置 Python 并存）
- 日期：2026-11-27
- 决策编号：D4
- 相关需求：PLT-001、PLT-004、ARC-006、ARC-007、ARC-010

## 背景

产品需要 Windows 与 Linux 的单文件 CLI、之后的 Windows GUI、沙箱 worker 与 MCP 服务，并且要大量解析不可信文件。产品方对技术栈不设限，要求"哪个合适用哪个"。

## 决策

| 组件 | 选型 |
|---|---|
| 核心、CLI、MCP、沙箱 worker | Rust（clap、官方 MCP SDK rmcp） |
| GUI | Tauri 2（WebView2）+ 前端图谱库 |
| 数据库与检索 | SQLite + SQLCipher（rusqlite）；FTS5 + jieba-rs 预分词 |
| 规则引擎 | regex（线性时间）、aho-corasick、YARA-X |
| PDF | PDFium（pdfium-render） |
| Office / WPS / OFD | calamine；zip + quick-xml；cfb |
| OCR | PP-OCR 系列模型 + ONNX Runtime（ort） |
| 压缩包 | Rust 原生库；rar 使用 UnRAR 源码 |
| 长尾格式 | 插件协议（stdio JSON-RPC），任意语言实现 |
| JSON Schema | 以 Rust 类型为源（schemars）生成 |

> 检索分词由 [ADR-0044 D140](0044-full-text-search.md) 修订：保留 SQLCipher 与 FTS5，改用字符位置短语，不引入 jieba-rs。

## 后果

- 单文件分发；解析代码本身内存安全，与沙箱叠加形成两层防线。
- 契约以 Rust 类型为单一来源，生成的 Schema 入库并由 CI 校验一致（ARC-006）；GUI 的 TypeScript 类型由 Schema 生成。
- Windows 构建需要 MSVC 生成工具。
- 依赖须做许可证审计（ARC-010）：PDFium（BSD 类）可用；MuPDF / PyMuPDF（AGPL）排除；UnRAR 许可证只允许解压用途，引入时单独评估。
- 插件协议让长尾格式不受限于 Rust 生态。
