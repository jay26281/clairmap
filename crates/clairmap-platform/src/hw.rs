//! 本机硬件的粗略探测（LLM-008；ADR-0041 D109）：逻辑与物理核数、内存总量与可用量、GPU 的厂商与显存。
//!
//! 只为给出“这台机器适合几档模型”的建议，探测不到的项一律为 `None`，不报错：
//!
//! - Linux：`/proc/meminfo`、`/proc/cpuinfo`、`/sys/class/drm/card*/device`（厂商 ID；AMD 另有 `mem_info_vram_total`，NVIDIA 的显存
//!   sysfs 不给，为 `None`）；
//! - Windows：`GlobalMemoryStatusEx`（`win.rs`）；GPU 不探测（`gpu_detection` 为假，建议里说明）；
//! - macOS：`sysctl`（`hw.memsize`、`hw.physicalcpu`，`unix.rs`）；Apple 芯片的 GPU 与内存共用（`unified`）。

/// 一块 GPU。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gpu {
    /// 厂商：`nvidia`、`amd`、`intel`、`apple`，其他为 PCI 厂商 ID 的十六进制。
    pub vendor: String,
    /// 显存（字节）；探测不到为 `None`。
    pub memory: Option<u64>,
    /// 与系统内存共用（Apple 芯片、核显）。
    pub unified: bool,
}

/// 探测结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hardware {
    pub logical_cores: u32,
    pub physical_cores: Option<u32>,
    /// 内存总量（字节）。
    pub memory_total: Option<u64>,
    /// 可用内存（字节）。
    pub memory_available: Option<u64>,
    pub gpus: Vec<Gpu>,
    /// 本平台做没做 GPU 探测（Windows 上没有）。
    pub gpu_detection: bool,
}

/// 探测本机。
pub fn probe() -> Hardware {
    let logical_cores = std::thread::available_parallelism()
        .map_or(1, |count| u32::try_from(count.get()).unwrap_or(u32::MAX));
    let mut hardware = Hardware {
        logical_cores,
        physical_cores: None,
        memory_total: None,
        memory_available: None,
        gpus: Vec::new(),
        gpu_detection: false,
    };
    platform(&mut hardware);
    hardware
}

#[cfg(target_os = "linux")]
fn platform(hardware: &mut Hardware) {
    if let Ok(text) = std::fs::read_to_string("/proc/meminfo") {
        let (total, available) = parse_meminfo(&text);
        hardware.memory_total = total;
        hardware.memory_available = available;
    }
    if let Ok(text) = std::fs::read_to_string("/proc/cpuinfo") {
        hardware.physical_cores = parse_cpuinfo(&text);
    }
    hardware.gpus = linux_gpus();
    hardware.gpu_detection = true;
}

#[cfg(target_os = "macos")]
fn platform(hardware: &mut Hardware) {
    hardware.memory_total = crate::unix::sysctl_u64("hw.memsize");
    hardware.physical_cores =
        crate::unix::sysctl_u64("hw.physicalcpu").and_then(|n| u32::try_from(n).ok());
    if cfg!(target_arch = "aarch64") {
        hardware.gpus.push(Gpu {
            vendor: "apple".to_string(),
            memory: hardware.memory_total,
            unified: true,
        });
    }
    hardware.gpu_detection = true;
}

#[cfg(windows)]
fn platform(hardware: &mut Hardware) {
    if let Some((total, available)) = crate::win::memory_status() {
        hardware.memory_total = Some(total);
        hardware.memory_available = Some(available);
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn platform(_hardware: &mut Hardware) {}

/// `/proc/meminfo` → （总量，可用量），字节。
pub fn parse_meminfo(text: &str) -> (Option<u64>, Option<u64>) {
    let field = |name: &str| {
        text.lines().find_map(|line| {
            let rest = line.strip_prefix(name)?.strip_prefix(':')?;
            let kib: u64 = rest.trim().trim_end_matches("kB").trim().parse().ok()?;
            kib.checked_mul(1024)
        })
    };
    (field("MemTotal"), field("MemAvailable"))
}

/// `/proc/cpuinfo` → 物理核数（`physical id` 与 `core id` 的不同组合数）；没有这两项（如部分 ARM 内核）为 `None`。
pub fn parse_cpuinfo(text: &str) -> Option<u32> {
    let mut cores = std::collections::BTreeSet::new();
    let mut physical = None;
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        match key.trim() {
            "physical id" => physical = Some(value.trim().to_string()),
            "core id" => {
                cores.insert((
                    physical.clone().unwrap_or_default(),
                    value.trim().to_string(),
                ));
            }
            _ => {}
        }
    }
    if cores.is_empty() {
        None
    } else {
        u32::try_from(cores.len()).ok()
    }
}

/// PCI 厂商 ID → 名字。
pub fn vendor_name(id: &str) -> String {
    match id.trim().to_ascii_lowercase().as_str() {
        "0x10de" => "nvidia".to_string(),
        "0x1002" => "amd".to_string(),
        "0x8086" => "intel".to_string(),
        other => other.trim_start_matches("0x").to_string(),
    }
}

#[cfg(target_os = "linux")]
fn linux_gpus() -> Vec<Gpu> {
    let mut gpus = Vec::new();
    let Ok(entries) = std::fs::read_dir("/sys/class/drm") else {
        return gpus;
    };
    let mut names: Vec<String> = entries
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| {
            name.starts_with("card")
                && name[4..].bytes().all(|b| b.is_ascii_digit())
                && name.len() > 4
        })
        .collect();
    names.sort();
    for name in names {
        let device = std::path::Path::new("/sys/class/drm")
            .join(&name)
            .join("device");
        let Ok(vendor) = std::fs::read_to_string(device.join("vendor")) else {
            continue;
        };
        let vendor = vendor_name(&vendor);
        let memory = std::fs::read_to_string(device.join("mem_info_vram_total"))
            .ok()
            .and_then(|text| text.trim().parse().ok());
        gpus.push(Gpu {
            unified: vendor == "intel",
            vendor,
            memory,
        });
    }
    gpus
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn llm_008_meminfo_and_cpuinfo_parsing() {
        let meminfo =
            "MemTotal:       16303340 kB\nMemFree:  100 kB\nMemAvailable:   12000000 kB\n";
        assert_eq!(
            parse_meminfo(meminfo),
            (Some(16_303_340 * 1024), Some(12_000_000 * 1024))
        );
        let cpuinfo = "processor\t: 0\nphysical id\t: 0\ncore id\t\t: 0\n\nprocessor\t: 1\nphysical id\t: 0\ncore id\t\t: 0\n\n\
                       processor\t: 2\nphysical id\t: 0\ncore id\t\t: 1\n";
        assert_eq!(parse_cpuinfo(cpuinfo), Some(2));
        assert_eq!(parse_cpuinfo("processor : 0\n"), None);
        assert_eq!(vendor_name("0x10de\n"), "nvidia");
        assert_eq!(vendor_name("0x1234"), "1234");
    }

    #[test]
    fn llm_008_probe_never_fails() {
        let hardware = probe();
        assert!(hardware.logical_cores >= 1);
    }
}
