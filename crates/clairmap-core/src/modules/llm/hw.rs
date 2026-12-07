//! `llm hw`（LLM-008；ADR-0041 D109）：看本机能跑几档模型，给出模型规模与量化的建议。
//!
//! 只给建议，不装、不下载、不跑任何推理引擎（clairmap 不内置推理引擎）。判断很粗：
//!
//! - **1 档**（终端小模型，3B–9B 稠密，Q4）：至少 4 个物理核（或 6 个逻辑核）、8 GiB 内存；任务书的基准机是 5–8 核、10–12 GiB、无独显；
//! - **2 档**（约 27B 稠密或 35B 级 MoE、每次激活约 3B，Q4）：内存或显存至少 24 GiB；MoE 在纯 CPU 上也能跑得动，稠密 27B 需要 GPU；
//! - **3 档**（企业私有部署的大模型）：本机不建议，接入自托管服务；
//! - 指令集：x86 上没有 AVX2 的机器推理很慢，单独提醒。
//!
//! 数值与选型实验的记录见 ADR-0041。

use clairmap_contracts::llm_cmd::{LlmGpu, LlmHardware, LlmRecommendation};

const MIB: u64 = 1024 * 1024;

/// 本机支持的、对推理速度要紧的指令集扩展。
fn isa() -> Vec<String> {
    let mut found = Vec::new();
    #[cfg(target_arch = "x86_64")]
    {
        let checks: [(&str, bool); 6] = [
            ("avx2", std::arch::is_x86_feature_detected!("avx2")),
            ("fma", std::arch::is_x86_feature_detected!("fma")),
            ("f16c", std::arch::is_x86_feature_detected!("f16c")),
            ("avx512f", std::arch::is_x86_feature_detected!("avx512f")),
            ("avxvnni", std::arch::is_x86_feature_detected!("avxvnni")),
            (
                "avx512vnni",
                std::arch::is_x86_feature_detected!("avx512vnni"),
            ),
        ];
        found.extend(
            checks
                .iter()
                .filter(|(_, ok)| *ok)
                .map(|(name, _)| (*name).to_string()),
        );
    }
    #[cfg(target_arch = "aarch64")]
    {
        let checks: [(&str, bool); 3] = [
            ("neon", std::arch::is_aarch64_feature_detected!("neon")),
            (
                "dotprod",
                std::arch::is_aarch64_feature_detected!("dotprod"),
            ),
            ("i8mm", std::arch::is_aarch64_feature_detected!("i8mm")),
        ];
        found.extend(
            checks
                .iter()
                .filter(|(_, ok)| *ok)
                .map(|(name, _)| (*name).to_string()),
        );
    }
    found
}

/// 按探测结果给出建议（纯函数，便于测试）。
pub(crate) fn assess(hardware: &clairmap_platform::hw::Hardware, isa: Vec<String>) -> LlmHardware {
    let memory = hardware.memory_total.unwrap_or(0) / MIB;
    let cores = hardware
        .physical_cores
        .unwrap_or(hardware.logical_cores / 2)
        .max(1);
    let gpu_memory = hardware
        .gpus
        .iter()
        .filter(|gpu| !gpu.unified)
        .filter_map(|gpu| gpu.memory)
        .max()
        .unwrap_or(0)
        / MIB;
    let unified = hardware
        .gpus
        .iter()
        .any(|gpu| gpu.unified && gpu.vendor == "apple");
    let mut notes = Vec::new();
    let mut recommendations = Vec::new();
    let tier1 = memory >= 8 * 1024 && (cores >= 4 || hardware.logical_cores >= 6);
    if tier1 {
        recommendations.push(LlmRecommendation {
            tier: 1,
            model_class: "3B–9B 稠密模型（如 4B 级）".into(),
            quantization: "Q4_K_M".into(),
            memory_mb: 6 * 1024,
            note: "纯 CPU 可用：单并发、关闭思考；先跑 clairmap llm test 写入档位".into(),
        });
    }
    let big_memory = memory.max(gpu_memory);
    if big_memory >= 24 * 1024 {
        recommendations.push(LlmRecommendation {
            tier: 2,
            model_class: "35B 级 MoE（每次激活约 3B）".into(),
            quantization: "Q4_K_M".into(),
            memory_mb: 22 * 1024,
            note: "MoE 每个 token 只算一小部分参数，纯 CPU 也能有可用的速度；内存要装得下全部参数"
                .into(),
        });
    }
    if gpu_memory >= 20 * 1024 || (unified && memory >= 32 * 1024) {
        recommendations.push(LlmRecommendation {
            tier: 2,
            model_class: "约 27B 稠密模型".into(),
            quantization: "Q4_K_M".into(),
            memory_mb: 18 * 1024,
            note: "稠密 27B 需要 GPU（或 Apple 芯片的统一内存）才有可用的速度".into(),
        });
    }
    let suggested_tier = recommendations
        .iter()
        .map(|item| item.tier)
        .max()
        .unwrap_or(0);
    if suggested_tier == 0 {
        notes.push("这台机器跑本地模型会很慢：建议不配置模型（不影响其他功能），或接入局域网里的自托管服务".into());
    }
    notes.push("3 档（企业私有部署的大模型）不建议在终端上跑：接入自托管服务即可（llm config-add --kind self-hosted）".into());
    #[cfg(target_arch = "x86_64")]
    if !isa.iter().any(|name| name == "avx2") {
        notes.push("这颗 CPU 没有 AVX2：本地推理会明显变慢".into());
    }
    if !hardware.gpu_detection {
        notes.push("本平台没有探测 GPU：有独显时可按显存大小参考 2 档的建议".into());
    }
    LlmHardware {
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        logical_cores: hardware.logical_cores,
        physical_cores: hardware.physical_cores,
        isa,
        memory_total_mb: hardware.memory_total.map(|bytes| bytes / MIB),
        memory_available_mb: hardware.memory_available.map(|bytes| bytes / MIB),
        gpus: hardware
            .gpus
            .iter()
            .map(|gpu| LlmGpu {
                vendor: gpu.vendor.clone(),
                memory_mb: gpu.memory.map(|bytes| bytes / MIB),
                unified: gpu.unified,
            })
            .collect(),
        gpu_detection: hardware.gpu_detection,
        suggested_tier,
        recommendations,
        notes,
    }
}

/// `llm hw`。
pub(crate) fn report() -> LlmHardware {
    assess(&clairmap_platform::hw::probe(), isa())
}

#[cfg(test)]
mod tests {
    use clairmap_platform::hw::{Gpu, Hardware};

    use super::*;

    fn machine(cores: u32, memory_gib: u64, gpus: Vec<Gpu>) -> Hardware {
        Hardware {
            logical_cores: cores * 2,
            physical_cores: Some(cores),
            memory_total: Some(memory_gib * 1024 * MIB),
            memory_available: None,
            gpus,
            gpu_detection: true,
        }
    }

    #[test]
    fn llm_008_terminal_baseline_is_tier_one() {
        let report = assess(&machine(6, 12, vec![]), vec!["avx2".into()]);
        assert_eq!(report.suggested_tier, 1);
        assert_eq!(report.recommendations.len(), 1);
    }

    #[test]
    fn llm_008_large_memory_suggests_moe_and_gpu_suggests_dense() {
        let report = assess(&machine(8, 32, vec![]), vec!["avx2".into()]);
        assert_eq!(report.suggested_tier, 2);
        assert!(
            report
                .recommendations
                .iter()
                .any(|item| item.model_class.contains("MoE"))
        );
        assert!(
            !report
                .recommendations
                .iter()
                .any(|item| item.model_class.contains("27B"))
        );
        let gpu = Gpu {
            vendor: "nvidia".into(),
            memory: Some(24 * 1024 * MIB),
            unified: false,
        };
        let report = assess(&machine(8, 16, vec![gpu]), vec!["avx2".into()]);
        assert!(
            report
                .recommendations
                .iter()
                .any(|item| item.model_class.contains("27B"))
        );
    }

    #[test]
    fn llm_008_small_machine_gets_no_recommendation() {
        let report = assess(&machine(2, 4, vec![]), vec![]);
        assert_eq!(report.suggested_tier, 0);
        assert!(report.recommendations.is_empty());
        assert!(!report.notes.is_empty());
    }
}
