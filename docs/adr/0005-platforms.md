# ADR-0005 平台范围：Windows 10 / 11 x64 与 Linux x86_64

- 状态：被 ADR-0022 取代
- 日期：2026-11-27
- 决策编号：D5
- 相关需求：PLT-002、PLT-003、NFR-004、ARC-010

## 背景

当前处于初步阶段，产品方要求先把基础场景做好，不铺开过多平台。

## 决策

- Windows 10 22H2 / 11（x64）；Windows Server 暂不做验证。
- Linux x86_64、glibc 2.28+，以 Ubuntu 22.04 / 24.04 为验证基准；随包附带所需动态库（PDFium、ONNX Runtime 等）。
- ARM64、LoongArch 与信创发行版暂不支持。

## 后果

- CI 在 Windows 与 Ubuntu 22.04 / 24.04 上构建和测试。
- 发布构建须在 glibc 2.28 环境中进行（如 manylinux_2_28 容器，或用 cargo-zigbuild 指定 glibc 版本），否则在 Ubuntu 22.04 上构建的二进制会依赖更高版本的 glibc。
- 动态库随包分发，通过相对 rpath 加载，普通用户解压即用。
- 出现信创需求时另立决策，届时要处理 4.19 / 5.10 内核（无 Landlock）与国产 CPU 架构。
