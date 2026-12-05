# ADR-0022 平台范围扩展：Windows Server、Windows 10 LTSC 与 macOS

- 状态：已接受
- 日期：2026-11-29
- 决策编号：D19
- 相关需求：PLT-002、PLT-004、PLT-007、PLT-010、PLT-014、PLT-016、PLT-017、SBX-008、SEC-002、SEC-003、SEC-008、NFR-004、ARC-010、LLM-008
- 取代：ADR-0005

## 背景

ADR-0005 只支持 Windows 10 22H2 / 11 与 Linux x86_64。产品方提出：如果可迁移性强，就把 Windows Server、老版本 Windows 与 macOS 一并支持；但如果为了兼容某些系统要做较大的架构或功能阉割，就不支持，优先保证产品能力。

## 决策

- **Windows**：Windows 10 22H2、LTSC 2019 / 2021，Windows 11，Windows Server 2019 / 2022 / 2025；Server 2016 尽力兼容、不做验证。Server Core 只提供 CLI。
- **Linux**：不变，x86_64、glibc 2.28+。
- **macOS**：14 及以上，Apple Silicon 与 Intel。CLI 在 M2，GUI 在 M3（与 Windows GUI 同期）。
- **不支持**：Windows 7 / 8.1 / Server 2012 R2；Linux ARM64 与信创维持 D5 的结论。

## 理由

- Windows Server 与 LTSC 不需要任何阉割：所需的系统 API、AppContainer、WebView2 都可用，而这些环境在政企客户中很常见。
- macOS 也不需要阉割，只是多一套沙箱实现（Seatbelt）和签名、公证流程；Tauri、PDFium、ONNX Runtime 都支持 macOS。
- Windows 7 / 8.1 属于较大阉割：
  - Rust 一级编译目标自 1.78 起要求 Windows 10，只能改用非官方目标；
  - Windows 7 没有 AppContainer，沙箱只能降级；
  - WebView2 已停止支持这些系统，无法提供 GUI。

## 后果

- CI 增加 macOS 构建与测试（自 M2 起）；发布 macOS 版本需要 Apple 开发者账号做签名与公证。
- Seatbelt 是 Apple 已不推荐的接口，但 Chromium 等仍在使用。要持续跟踪其可用性，必要时改用 App Sandbox。
- Windows Server 2016（14393）实测有 LPAC 且生效；沙箱等级按能力探测，不按系统版本号。它的 LPAC 网络隔离在连接时由系统过滤平台执行（“依赖过滤平台”），算拿到网络隔离，风险是机器上接管网络连接的软件可能让它失效（用户 2026-12-02 决定）。探测不到 LPAC 的系统实际等级 L0、禁用文件解析。本产品不使用普通 AppContainer。Windows 11（26H2）实测设计成立（ADR-0034 第 3 节）。
- 密钥保护增强（SEC-003）可增加 macOS 钥匙串；硬件推荐（LLM-008）要考虑 Apple Silicon 的统一内存。
