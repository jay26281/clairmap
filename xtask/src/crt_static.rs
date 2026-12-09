//! Windows 上产品可执行文件不得依赖 C 运行库的 DLL（ADR-0026 补充 2026-12-01）。
//!
//! 产品要求拷过去就能跑。干净的 Windows Server 2016 上，动态链接 C 运行库的程序缺 VC 运行库，起不来（0xC0000135）。
//! 所以 `.cargo/config.toml` 给 Windows MSVC 目标加了 `-C target-feature=+crt-static`。
//!
//! 本模块是防回退的检查，`cargo xtask ci` 只在 Windows 上运行它：
//!
//! 1. 用 `cargo metadata` 列出工作区里的全部可执行文件，每个都必须登记为产品（[`PRODUCT_EXECUTABLES`]）
//!    或非产品（[`NON_PRODUCT_EXECUTABLES`]，写明理由）。新增的可执行文件不会漏检。
//! 2. 构建全部产品可执行文件，从 cargo 的 JSON 消息里取得实际路径（不假定 target 目录）。
//! 3. 读每个文件的 PE 导入表与延迟导入表，得到 DLL 名单。名单里有 [`is_c_runtime_dll`] 认定的 DLL 即失败。
//!
//! PE 解析器只读导入目录，手写、不引入第三方 crate（ARC-010）。输入畸形时返回错误，不 panic。

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use serde_json::Value;

/// 随产品发布的可执行文件：（包名，bin 名）。新增产品可执行文件时在这里登记。
/// 沙箱 worker 与 `clairmap` 一起分发，同样要在没有 VC 运行库的机器上运行（ADR-0034 第 7 节）。
pub(crate) const PRODUCT_EXECUTABLES: &[(&str, &str)] = &[
    ("clairmap-cli", "clairmap"),
    ("clairmap-worker", "clairmap-worker"),
    // 桌面界面（ADR-0040）：同样要在没有 VC 运行库的机器上运行
    ("clairmap-gui", "clairmap-gui"),
];

/// 在沙箱里运行的产品可执行文件（bin 名）：除 C 运行库外，还不得导入 [`SANDBOX_HOSTILE_DLLS`] 里的 DLL。
pub(crate) const SANDBOXED_EXECUTABLES: &[&str] = &["clairmap-worker"];

/// 在沙箱里初始化不了的系统 DLL：（DLL 名，原因）。导入表里有它，程序还没到入口就退出（0xC0000142）。
///
/// `bcrypt.dll`：Windows Server 2016（14393）上它的初始化在 LPAC 沙箱里失败（`LoadLibrary` 报 1114），
/// 实机验证时发现（沙箱规范第 17.4 节）。`bcryptprimitives.dll` 没有这个问题，Rust 标准库取随机数用的是它。
pub(crate) const SANDBOX_HOSTILE_DLLS: &[(&str, &str)] = &[(
    "bcrypt.dll",
    "Windows Server 2016 上它在 LPAC 沙箱里初始化失败，worker 会起不来",
)];

/// 工作区里不随产品发布的可执行文件：（包名，bin 名，理由）。它们不做本检查。
pub(crate) const NON_PRODUCT_EXECUTABLES: &[(&str, &str, &str)] = &[
    (
        "clairmap-platform",
        "crash_probe",
        "崩溃矩阵测试用的探针，只在 crash-probe 特性下构建",
    ),
    ("xtask", "xtask", "开发任务入口，不发布"),
];

/// 判断 DLL 名是不是 C 运行库：`vcruntime*.dll`、`msvcp*.dll`、`ucrtbase*.dll`、`api-ms-win-crt-*.dll`，不分大小写。
///
/// 这些 DLL 来自 VC 运行库安装包或通用 C 运行库，干净的旧系统上可能没有。
/// `api-ms-win-core-*` 等系统 API 集不在其中。
pub(crate) fn is_c_runtime_dll(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let Some(stem) = name.strip_suffix(".dll") else {
        return false;
    };
    ["vcruntime", "msvcp", "ucrtbase", "api-ms-win-crt-"]
        .iter()
        .any(|prefix| stem.starts_with(prefix))
}

/// 一个 PE 文件导入的 DLL：普通导入表与延迟导入表分开列，保持文件里的顺序。
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct PeImports {
    pub(crate) imports: Vec<String>,
    pub(crate) delay_imports: Vec<String>,
}

impl PeImports {
    /// 两张表里的全部 DLL 名。
    pub(crate) fn all(&self) -> impl Iterator<Item = &str> {
        self.imports
            .iter()
            .chain(&self.delay_imports)
            .map(String::as_str)
    }
}

/// 导入描述符的个数上限，防止畸形文件让循环跑很久。正常程序只有几十个。
const MAX_DESCRIPTORS: usize = 4096;
/// DLL 名的长度上限（字节）。
const MAX_NAME_LEN: usize = 260;
/// 数据目录的下标：导入表、延迟导入表。
const IMPORT_DIRECTORY: u32 = 1;
const DELAY_IMPORT_DIRECTORY: u32 = 13;

/// 从 `data` 的 `at` 处读 N 个字节，越界返回错误。
fn read_array<const N: usize>(data: &[u8], at: u64) -> Result<[u8; N]> {
    let start = usize::try_from(at).ok();
    start
        .and_then(|start| data.get(start..start.checked_add(N)?))
        .and_then(|bytes| <[u8; N]>::try_from(bytes).ok())
        .with_context(|| {
            format!(
                "偏移 {at:#x} 处读 {N} 字节超出文件（文件长 {} 字节）",
                data.len()
            )
        })
}

fn read_u16(data: &[u8], at: u64) -> Result<u16> {
    read_array(data, at).map(u16::from_le_bytes)
}

fn read_u32(data: &[u8], at: u64) -> Result<u32> {
    read_array(data, at).map(u32::from_le_bytes)
}

fn read_u64(data: &[u8], at: u64) -> Result<u64> {
    read_array(data, at).map(u64::from_le_bytes)
}

/// 节表中的一项，只留地址换算需要的字段。
struct Section {
    virtual_address: u64,
    virtual_size: u64,
    raw_size: u64,
    raw_offset: u64,
}

/// 解析所需的 PE 头信息。
struct PeLayout {
    image_base: u64,
    size_of_headers: u64,
    /// 数据目录：（RVA，大小）。
    directories: Vec<(u32, u32)>,
    sections: Vec<Section>,
}

impl PeLayout {
    fn parse(data: &[u8]) -> Result<Self> {
        if read_array::<2>(data, 0)? != *b"MZ" {
            bail!("不是 PE 文件：开头不是 MZ");
        }
        let pe = u64::from(read_u32(data, 0x3c)?);
        if read_array::<4>(data, pe)? != *b"PE\0\0" {
            bail!("不是 PE 文件：偏移 {pe:#x} 处没有 PE 签名");
        }
        let coff = pe + 4;
        let section_count = read_u16(data, coff + 2)?;
        let optional_size = u64::from(read_u16(data, coff + 16)?);
        let optional = coff + 20;
        // PE32 与 PE32+ 只在映像基址的宽度和数据目录的起点上不同
        let (image_base, count_at, directories_at) = match read_u16(data, optional)? {
            0x10b => (u64::from(read_u32(data, optional + 28)?), 92, 96),
            0x20b => (read_u64(data, optional + 24)?, 108, 112),
            other => bail!("未知的可选头魔数 {other:#x}"),
        };
        let size_of_headers = u64::from(read_u32(data, optional + 60)?);
        // 数据目录的个数以头里写的为准，但不超过 16 项，也不超出可选头
        let declared = u64::from(read_u32(data, optional + count_at)?).min(16);
        let fits = optional_size.saturating_sub(directories_at) / 8;
        let mut directories = Vec::new();
        for index in 0..declared.min(fits) {
            let at = optional + directories_at + index * 8;
            directories.push((read_u32(data, at)?, read_u32(data, at + 4)?));
        }
        let table = optional + optional_size;
        let mut sections = Vec::with_capacity(usize::from(section_count));
        for index in 0..u64::from(section_count) {
            let at = table + index * 40;
            sections.push(Section {
                virtual_size: u64::from(read_u32(data, at + 8)?),
                virtual_address: u64::from(read_u32(data, at + 12)?),
                raw_size: u64::from(read_u32(data, at + 16)?),
                raw_offset: u64::from(read_u32(data, at + 20)?),
            });
        }
        Ok(Self {
            image_base,
            size_of_headers,
            directories,
            sections,
        })
    }

    /// 数据目录第 `index` 项的 RVA；不存在或为空时返回 None。
    fn directory(&self, index: u32) -> Option<u32> {
        let (rva, size) = *self.directories.get(usize::try_from(index).ok()?)?;
        (rva != 0 && size != 0).then_some(rva)
    }

    /// RVA 换算为文件偏移。落在节的未初始化部分（文件里没有）或任何节之外时返回错误。
    fn offset_of(&self, rva: u64) -> Result<u64> {
        for section in &self.sections {
            let span = section.virtual_size.max(section.raw_size);
            if rva >= section.virtual_address && rva - section.virtual_address < span {
                let delta = rva - section.virtual_address;
                if delta >= section.raw_size {
                    bail!("RVA {rva:#x} 落在节的未初始化部分，文件里没有对应数据");
                }
                return Ok(section.raw_offset + delta);
            }
        }
        if rva < self.size_of_headers {
            return Ok(rva);
        }
        bail!("RVA {rva:#x} 不在任何节内")
    }

    /// 读 RVA 处以 NUL 结尾的 DLL 名：必须是可打印 ASCII，长度不超过 [`MAX_NAME_LEN`]。
    fn name_at(&self, data: &[u8], rva: u64) -> Result<String> {
        let start = self.offset_of(rva)?;
        let mut name = String::new();
        for index in 0..=MAX_NAME_LEN as u64 {
            let [byte] = read_array::<1>(data, start + index)
                .with_context(|| format!("RVA {rva:#x} 处的 DLL 名没有结尾"))?;
            match byte {
                0 if name.is_empty() => bail!("RVA {rva:#x} 处的 DLL 名为空"),
                0 => return Ok(name),
                0x21..=0x7e => name.push(char::from(byte)),
                other => bail!("RVA {rva:#x} 处的 DLL 名含非可打印 ASCII 字节 {other:#04x}"),
            }
        }
        bail!("RVA {rva:#x} 处的 DLL 名超过 {MAX_NAME_LEN} 字节")
    }
}

/// 解析 PE 文件（PE32 或 PE32+）的导入表与延迟导入表，返回导入的 DLL 名单。
///
/// 只读导入目录，不跟随导入名表与地址表。结束条件与 Windows 加载器一致：导入描述符的 Name 或 FirstThunk 为 0、
/// 延迟导入描述符的 DllNameRVA 为 0。旧式（属性第 0 位为 0）的延迟导入描述符里存的是虚拟地址，减去映像基址后再换算。
/// 任何越界、溢出、没有结尾都返回错误，不 panic。
pub(crate) fn parse_pe_imports(data: &[u8]) -> Result<PeImports> {
    let layout = PeLayout::parse(data)?;
    let mut result = PeImports::default();
    if let Some(rva) = layout.directory(IMPORT_DIRECTORY) {
        let table = layout.offset_of(u64::from(rva)).context("导入表")?;
        let mut terminated = false;
        for index in 0..MAX_DESCRIPTORS as u64 {
            let at = table + index * 20;
            let name = read_u32(data, at + 12).context("导入表")?;
            let first_thunk = read_u32(data, at + 16).context("导入表")?;
            if name == 0 || first_thunk == 0 {
                terminated = true;
                break;
            }
            result
                .imports
                .push(layout.name_at(data, u64::from(name)).context("导入表")?);
        }
        if !terminated {
            bail!("导入描述符超过 {MAX_DESCRIPTORS} 个，没有结尾");
        }
    }
    if let Some(rva) = layout.directory(DELAY_IMPORT_DIRECTORY) {
        let table = layout.offset_of(u64::from(rva)).context("延迟导入表")?;
        let mut terminated = false;
        for index in 0..MAX_DESCRIPTORS as u64 {
            let at = table + index * 32;
            let attributes = read_u32(data, at).context("延迟导入表")?;
            let name = read_u32(data, at + 4).context("延迟导入表")?;
            if name == 0 {
                terminated = true;
                break;
            }
            let name_rva = if attributes & 1 == 1 {
                u64::from(name)
            } else {
                u64::from(name)
                    .checked_sub(layout.image_base)
                    .context("延迟导入表：旧式描述符的 DLL 名地址小于映像基址")?
            };
            result
                .delay_imports
                .push(layout.name_at(data, name_rva).context("延迟导入表")?);
        }
        if !terminated {
            bail!("延迟导入描述符超过 {MAX_DESCRIPTORS} 个，没有结尾");
        }
    }
    Ok(result)
}

/// 从 `cargo metadata --no-deps --format-version 1` 的输出里取工作区的全部可执行文件：（包名，bin 名）。
fn workspace_bins(metadata: &Value) -> Result<BTreeSet<(String, String)>> {
    let packages = metadata["packages"]
        .as_array()
        .context("cargo metadata 的输出里没有 packages")?;
    let mut bins = BTreeSet::new();
    for package in packages {
        let package_name = package["name"].as_str().context("包没有 name")?;
        let targets = package["targets"].as_array().context("包没有 targets")?;
        for target in targets {
            let is_bin = target["kind"]
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|kind| kind == "bin"));
            if is_bin {
                let name = target["name"].as_str().context("目标没有 name")?;
                bins.insert((package_name.to_string(), name.to_string()));
            }
        }
    }
    Ok(bins)
}

/// 对照登记：工作区里没登记的可执行文件、登记了却不存在的条目，各给一条说明。
fn registration_problems(found: &BTreeSet<(String, String)>) -> Vec<String> {
    let registered: BTreeSet<(String, String)> = PRODUCT_EXECUTABLES
        .iter()
        .map(|(package, bin)| (package.to_string(), bin.to_string()))
        .chain(
            NON_PRODUCT_EXECUTABLES
                .iter()
                .map(|(package, bin, _)| (package.to_string(), bin.to_string())),
        )
        .collect();
    let mut problems = Vec::new();
    for (package, bin) in found.difference(&registered) {
        problems.push(format!(
            "可执行文件 {bin}（包 {package}）没有登记：随产品发布的登记到 xtask/src/crt_static.rs 的 PRODUCT_EXECUTABLES，\
             否则登记到 NON_PRODUCT_EXECUTABLES 并写明理由"
        ));
    }
    for (package, bin) in registered.difference(found) {
        problems.push(format!(
            "xtask/src/crt_static.rs 登记了可执行文件 {bin}（包 {package}），但工作区里没有它"
        ));
    }
    problems
}

/// 从 `cargo build --message-format=json-render-diagnostics` 的标准输出里取每个想要的 bin 的可执行文件路径。
/// 有任何一个没找到就返回错误。
pub(crate) fn executables_from_build_messages(
    stdout: &str,
    wanted: &[(&str, &str)],
) -> Result<Vec<(String, PathBuf)>> {
    let mut found = Vec::new();
    for line in stdout.lines() {
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if message["reason"] != "compiler-artifact" {
            continue;
        }
        let (Some(name), Some(executable)) = (
            message["target"]["name"].as_str(),
            message["executable"].as_str(),
        ) else {
            continue;
        };
        let is_bin = message["target"]["kind"]
            .as_array()
            .is_some_and(|kinds| kinds.iter().any(|kind| kind == "bin"));
        if is_bin && wanted.iter().any(|(_, bin)| *bin == name) {
            found.push((name.to_string(), PathBuf::from(executable)));
        }
    }
    for (package, bin) in wanted {
        if !found.iter().any(|(name, _)| name == bin) {
            bail!("cargo 的构建消息里没有可执行文件 {bin}（包 {package}）");
        }
    }
    Ok(found)
}

/// 一个可执行文件的检查结果：导入的 C 运行库 DLL（空即通过）。
fn c_runtime_imports(imports: &PeImports) -> Vec<String> {
    imports
        .all()
        .filter(|name| is_c_runtime_dll(name))
        .map(str::to_string)
        .collect()
}

/// 沙箱里的可执行文件导入的、在沙箱里初始化不了的 DLL（空即通过）。延迟导入也算：一用到就同样失败。
fn sandbox_hostile_imports(imports: &PeImports) -> Vec<String> {
    imports
        .all()
        .filter_map(|name| {
            SANDBOX_HOSTILE_DLLS
                .iter()
                .find(|(dll, _)| dll.eq_ignore_ascii_case(name))
                .map(|(dll, reason)| format!("{dll}（{reason}）"))
        })
        .collect()
}

pub(crate) fn run_cargo_capture(root: &Path, args: &[&str]) -> Result<String> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    println!("> cargo {}", args.join(" "));
    let output = Command::new(cargo)
        .args(args)
        .current_dir(root)
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()
        .with_context(|| format!("运行 cargo {} 失败", args.join(" ")))?;
    if !output.status.success() {
        bail!("cargo {} 失败", args.join(" "));
    }
    String::from_utf8(output.stdout).context("cargo 的输出不是 UTF-8")
}

/// `cargo xtask ci` 的一步（只在 Windows 上调用）：核对登记、构建产品可执行文件、检查导入表。
/// `locked` 为真时 cargo 带 `--locked`。
pub(crate) fn check(root: &Path, locked: bool) -> Result<()> {
    let mut metadata_args = vec!["metadata", "--no-deps", "--format-version", "1"];
    if locked {
        metadata_args.push("--locked");
    }
    let metadata: Value = serde_json::from_str(&run_cargo_capture(root, &metadata_args)?)
        .context("解析 cargo metadata 的输出")?;
    let problems = registration_problems(&workspace_bins(&metadata)?);
    if !problems.is_empty() {
        bail!(
            "可执行文件登记不全（ADR-0026 补充）：\n  {}",
            problems.join("\n  ")
        );
    }

    let mut build_args = vec!["build", "--message-format=json-render-diagnostics"];
    if locked {
        build_args.push("--locked");
    }
    for (package, bin) in PRODUCT_EXECUTABLES {
        build_args.extend(["-p", package, "--bin", bin]);
    }
    let stdout = run_cargo_capture(root, &build_args)?;
    let executables = executables_from_build_messages(&stdout, PRODUCT_EXECUTABLES)?;

    let mut failures = Vec::new();
    let mut hostile = Vec::new();
    for (name, path) in &executables {
        let data = fs::read(path).with_context(|| format!("读取 {}", path.display()))?;
        let imports =
            parse_pe_imports(&data).with_context(|| format!("解析 {} 的导入表", path.display()))?;
        let all: Vec<&str> = imports.all().collect();
        if SANDBOXED_EXECUTABLES.contains(&name.as_str()) {
            let found = sandbox_hostile_imports(&imports);
            if !found.is_empty() {
                hostile.push(format!("{}：{}", path.display(), found.join("、")));
            }
        }
        let bad = c_runtime_imports(&imports);
        if bad.is_empty() {
            println!(
                "{name}：导入 {} 个 DLL，没有 C 运行库（{}）",
                all.len(),
                all.join("、")
            );
        } else {
            failures.push(format!("{}：{}", path.display(), bad.join("、")));
        }
    }
    if !failures.is_empty() {
        bail!(
            "可执行文件导入了 C 运行库的 DLL，在没装 VC 运行库的机器上起不来（ADR-0026 补充）：\n  {}\n\
             检查 .cargo/config.toml 里 Windows MSVC 目标的 `-C target-feature=+crt-static` 是否还在；\
             环境变量 RUSTFLAGS 或 CARGO_ENCODED_RUSTFLAGS 会整体取代它",
            failures.join("\n  ")
        );
    }
    if !hostile.is_empty() {
        bail!(
            "沙箱里运行的可执行文件导入了在沙箱里初始化不了的 DLL（沙箱规范第 17.4 节）：\n  {}\n\
             看是哪段代码把它带进了 worker：这类调用只能留在核心一侧",
            hostile.join("\n  ")
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{
        NON_PRODUCT_EXECUTABLES, PRODUCT_EXECUTABLES, SANDBOXED_EXECUTABLES, c_runtime_imports,
        executables_from_build_messages, is_c_runtime_dll, parse_pe_imports, registration_problems,
        sandbox_hostile_imports, workspace_bins,
    };

    /// 构造测试用 PE 文件的参数。
    struct Image<'a> {
        pe32_plus: bool,
        imports: &'a [&'a str],
        delay_imports: &'a [&'a str],
        /// 延迟导入描述符用 RVA（属性第 0 位为 1）还是旧式的虚拟地址。
        delay_rva_based: bool,
    }

    const SECTION_RVA: u32 = 0x1000;
    const SECTION_OFFSET: u32 = 0x200;
    const IMAGE_BASE_PE32_PLUS: u64 = 0x1_4000_0000;
    const IMAGE_BASE_PE32: u32 = 0x40_0000;

    fn put_u16(buf: &mut [u8], at: usize, value: u16) {
        buf[at..at + 2].copy_from_slice(&value.to_le_bytes());
    }
    fn put_u32(buf: &mut [u8], at: usize, value: u32) {
        buf[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    fn put_u64(buf: &mut [u8], at: usize, value: u64) {
        buf[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
    fn rva(offset_in_section: usize) -> u32 {
        SECTION_RVA + u32::try_from(offset_in_section).unwrap()
    }

    /// 生成一个最小的 PE 文件：头部 0x200 字节，一个 `.idata` 节放导入描述符、延迟导入描述符与 DLL 名。
    fn build(image: &Image) -> Vec<u8> {
        // 节内容：导入描述符（各 20 字节，以全零结尾）、延迟导入描述符（各 32 字节，以全零结尾）、DLL 名
        let imports_at = 0;
        let delay_at = (image.imports.len() + 1) * 20;
        let names_at = delay_at + (image.delay_imports.len() + 1) * 32;
        let mut section = vec![0u8; names_at];
        for (index, name) in image.imports.iter().chain(image.delay_imports).enumerate() {
            let name_rva = rva(section.len());
            section.extend_from_slice(name.as_bytes());
            section.push(0);
            if index < image.imports.len() {
                let at = imports_at + index * 20;
                put_u32(&mut section, at + 12, name_rva);
                put_u32(&mut section, at + 16, rva(0)); // FirstThunk：非零即可，解析器不跟随
            } else {
                let at = delay_at + (index - image.imports.len()) * 32;
                if image.delay_rva_based {
                    put_u32(&mut section, at, 1);
                    put_u32(&mut section, at + 4, name_rva);
                } else {
                    // 旧式描述符的字段是 32 位虚拟地址，只用于 PE32
                    assert!(!image.pe32_plus, "旧式延迟导入只构造 PE32");
                    put_u32(&mut section, at + 4, IMAGE_BASE_PE32 + name_rva);
                }
            }
        }
        let section_len = section.len();
        section.resize(section_len.div_ceil(0x200) * 0x200, 0);

        let optional_size: usize = if image.pe32_plus { 240 } else { 224 };
        let mut headers = vec![0u8; SECTION_OFFSET as usize];
        headers[0..2].copy_from_slice(b"MZ");
        put_u32(&mut headers, 0x3c, 0x40);
        headers[0x40..0x44].copy_from_slice(b"PE\0\0");
        let coff = 0x44;
        put_u16(
            &mut headers,
            coff,
            if image.pe32_plus { 0x8664 } else { 0x14c },
        );
        put_u16(&mut headers, coff + 2, 1);
        put_u16(
            &mut headers,
            coff + 16,
            u16::try_from(optional_size).unwrap(),
        );
        let optional = coff + 20;
        let directories_at = if image.pe32_plus {
            put_u16(&mut headers, optional, 0x20b);
            put_u64(&mut headers, optional + 24, IMAGE_BASE_PE32_PLUS);
            put_u32(&mut headers, optional + 108, 16);
            optional + 112
        } else {
            put_u16(&mut headers, optional, 0x10b);
            put_u32(&mut headers, optional + 28, IMAGE_BASE_PE32);
            put_u32(&mut headers, optional + 92, 16);
            optional + 96
        };
        put_u32(&mut headers, optional + 60, SECTION_OFFSET);
        if !image.imports.is_empty() {
            put_u32(&mut headers, directories_at + 8, rva(imports_at));
            put_u32(&mut headers, directories_at + 12, 20);
        }
        if !image.delay_imports.is_empty() {
            put_u32(&mut headers, directories_at + 13 * 8, rva(delay_at));
            put_u32(&mut headers, directories_at + 13 * 8 + 4, 32);
        }
        let table = optional + optional_size;
        headers[table..table + 6].copy_from_slice(b".idata");
        put_u32(&mut headers, table + 8, u32::try_from(section_len).unwrap());
        put_u32(&mut headers, table + 12, SECTION_RVA);
        put_u32(
            &mut headers,
            table + 16,
            u32::try_from(section.len()).unwrap(),
        );
        put_u32(&mut headers, table + 20, SECTION_OFFSET);

        headers.extend_from_slice(&section);
        headers
    }

    fn sample(pe32_plus: bool) -> Vec<u8> {
        build(&Image {
            pe32_plus,
            imports: &[
                "KERNEL32.dll",
                "VCRUNTIME140.dll",
                "api-ms-win-crt-runtime-l1-1-0.dll",
            ],
            delay_imports: &["bcrypt.dll", "MSVCP140.dll"],
            delay_rva_based: true,
        })
    }

    #[test]
    fn arc_010_c_runtime_dll_names_are_recognised_case_insensitively() {
        for name in [
            "VCRUNTIME140.dll",
            "vcruntime140_1.dll",
            "VCRUNTIME140D.DLL",
            "MSVCP140.dll",
            "msvcp140_atomic_wait.dll",
            "ucrtbase.dll",
            "UCRTBASED.DLL",
            "api-ms-win-crt-runtime-l1-1-0.dll",
            "API-MS-WIN-CRT-HEAP-L1-1-0.DLL",
        ] {
            assert!(is_c_runtime_dll(name), "{name} 是 C 运行库");
        }
        for name in [
            "KERNEL32.dll",
            "ntdll.dll",
            "ADVAPI32.dll",
            "bcryptprimitives.dll",
            "api-ms-win-core-synch-l1-2-0.dll",
            "ws2_32.dll",
            // 只认 .dll 结尾的名字
            "vcruntime140",
            "",
        ] {
            assert!(!is_c_runtime_dll(name), "{name} 不是 C 运行库");
        }
    }

    #[test]
    fn arc_010_pe_imports_and_delay_imports_are_listed_in_order() {
        for pe32_plus in [true, false] {
            let imports = parse_pe_imports(&sample(pe32_plus)).expect("解析成功");
            assert_eq!(
                imports.imports,
                [
                    "KERNEL32.dll",
                    "VCRUNTIME140.dll",
                    "api-ms-win-crt-runtime-l1-1-0.dll"
                ]
            );
            assert_eq!(imports.delay_imports, ["bcrypt.dll", "MSVCP140.dll"]);
            // 延迟导入里的 C 运行库同样被找出来
            assert_eq!(
                c_runtime_imports(&imports),
                [
                    "VCRUNTIME140.dll",
                    "api-ms-win-crt-runtime-l1-1-0.dll",
                    "MSVCP140.dll"
                ]
            );
        }
        let clean = build(&Image {
            pe32_plus: true,
            imports: &["KERNEL32.dll", "ntdll.dll"],
            delay_imports: &[],
            delay_rva_based: true,
        });
        let imports = parse_pe_imports(&clean).expect("解析成功");
        assert_eq!(imports.imports, ["KERNEL32.dll", "ntdll.dll"]);
        assert!(imports.delay_imports.is_empty());
        assert!(c_runtime_imports(&imports).is_empty());
    }

    #[test]
    fn arc_010_old_style_delay_import_descriptors_use_virtual_addresses() {
        let image = build(&Image {
            pe32_plus: false,
            imports: &["KERNEL32.dll"],
            delay_imports: &["vcruntime140.dll"],
            delay_rva_based: false,
        });
        let imports = parse_pe_imports(&image).expect("解析成功");
        assert_eq!(imports.delay_imports, ["vcruntime140.dll"]);
        // 虚拟地址小于映像基址：错误，不 panic
        let mut bad = image.clone();
        let delay_name = 0x200 + 2 * 20 + 4;
        bad[delay_name..delay_name + 4].copy_from_slice(&0x10u32.to_le_bytes());
        assert!(parse_pe_imports(&bad).is_err());
    }

    #[test]
    fn arc_010_malformed_pe_files_are_errors_not_panics() {
        let good = sample(true);
        // 每一种截断都只能是成功或错误，不能 panic；截掉节内容之后必定是错误
        for len in 0..good.len() {
            let result = parse_pe_imports(&good[..len]);
            if len < 0x200 + 0x80 {
                assert!(result.is_err(), "截断到 {len} 字节应报错");
            }
        }
        let expect_err = |data: &[u8], what: &str| {
            let error = parse_pe_imports(data).expect_err(what);
            assert!(!format!("{error:#}").is_empty());
        };
        expect_err(&[], "空文件");
        expect_err(b"MZ", "只有 MZ");
        let mut bad = good.clone();
        bad[0] = b'X';
        expect_err(&bad, "开头不是 MZ");
        let mut bad = good.clone();
        bad[0x3c..0x40].copy_from_slice(&u32::MAX.to_le_bytes());
        expect_err(&bad, "PE 头偏移指到文件外");
        let mut bad = good.clone();
        bad[0x40] = b'N';
        expect_err(&bad, "没有 PE 签名");
        let mut bad = good.clone();
        bad[0x58..0x5a].copy_from_slice(&0x30bu16.to_le_bytes());
        expect_err(&bad, "未知的可选头魔数");
        // 导入表 RVA 指到任何节之外
        let mut bad = good.clone();
        let import_dir = 0x58 + 112 + 8;
        bad[import_dir..import_dir + 4].copy_from_slice(&0x7fff_0000u32.to_le_bytes());
        expect_err(&bad, "导入表不在任何节内");
        // 节的文件偏移加大小溢出 u32：用 u64 计算，越界即错误
        let mut bad = good.clone();
        let table = 0x58 + 240;
        bad[table + 20..table + 24].copy_from_slice(&u32::MAX.to_le_bytes());
        expect_err(&bad, "节的文件偏移在文件外");
        // 节的虚拟大小大于文件里的大小：导入表落在未初始化部分
        let mut bad = good.clone();
        bad[table + 8..table + 12].copy_from_slice(&0x10_0000u32.to_le_bytes());
        bad[table + 16..table + 20].copy_from_slice(&0u32.to_le_bytes());
        expect_err(&bad, "导入表在未初始化部分");
        // DLL 名没有结尾：把节内从名字开始的字节全部改成字母
        let mut bad = good.clone();
        let first_name = 0x200 + 4 * 20 + 3 * 32;
        for byte in &mut bad[first_name..] {
            *byte = b'a';
        }
        expect_err(&bad, "DLL 名没有结尾");
        // DLL 名含控制字符
        let mut bad = good.clone();
        bad[first_name] = 0x01;
        expect_err(&bad, "DLL 名含控制字符");
        // 导入描述符里的名字地址无效
        let mut bad = good.clone();
        for byte in &mut bad[0x200..] {
            *byte = 0x11;
        }
        expect_err(&bad, "名字地址无效");
        // 导入描述符没有结尾：名字放在头部的空闲处（RVA 小于头部大小时按原值换算），
        // 每一项都指向它，一直排到节的末尾。节小时读出文件外，节大时触到描述符个数上限，都是错误。
        for section_len in [0x200usize, 0x1_4000] {
            let mut bad = good[..0x200].to_vec();
            bad[0x1f0..0x1f6].copy_from_slice(b"a.dll\0");
            bad.resize(0x200 + section_len, 0);
            let len = u32::try_from(section_len).unwrap();
            bad[table + 8..table + 12].copy_from_slice(&len.to_le_bytes());
            bad[table + 16..table + 20].copy_from_slice(&len.to_le_bytes());
            let mut at = 0x200;
            while at + 20 <= bad.len() {
                bad[at + 12..at + 16].copy_from_slice(&0x1f0u32.to_le_bytes());
                bad[at + 16..at + 20].copy_from_slice(&1u32.to_le_bytes());
                at += 20;
            }
            let error = parse_pe_imports(&bad).expect_err("导入描述符没有结尾");
            if section_len > 4096 * 20 {
                assert!(format!("{error:#}").contains("4096"), "{error:#}");
            }
        }
    }

    #[test]
    fn arc_010_random_byte_corruption_never_panics() {
        // 确定性的伪随机改写（不引入依赖）：只要求不 panic
        let good = sample(true);
        let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..3000 {
            let mut data = good.clone();
            for _ in 0..1 + next() % 8 {
                let at = usize::try_from(next() % u64::try_from(data.len()).unwrap()).unwrap();
                data[at] = u8::try_from(next() & 0xff).unwrap();
            }
            let _ = parse_pe_imports(&data);
        }
    }

    /// 沙箱 worker 的导入表里出现 `bcrypt.dll`（导入或延迟导入，不分大小写）即报出来；`bcryptprimitives.dll` 不算。
    /// 登记的沙箱可执行文件都得是产品可执行文件，否则这条检查落空。
    #[test]
    fn arc_010_sandboxed_executables_must_not_import_dlls_that_fail_in_the_sandbox() {
        let clean = build(&Image {
            pe32_plus: true,
            imports: &["KERNEL32.dll", "ntdll.dll", "bcryptprimitives.dll"],
            delay_imports: &[],
            delay_rva_based: true,
        });
        let imports = parse_pe_imports(&clean).expect("解析");
        assert_eq!(sandbox_hostile_imports(&imports), Vec::<String>::new());

        let direct = build(&Image {
            pe32_plus: true,
            imports: &["KERNEL32.dll", "BCRYPT.DLL"],
            delay_imports: &[],
            delay_rva_based: true,
        });
        let found = sandbox_hostile_imports(&parse_pe_imports(&direct).expect("解析"));
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].starts_with("bcrypt.dll"), "{found:?}");

        let delayed = build(&Image {
            pe32_plus: true,
            imports: &["KERNEL32.dll"],
            delay_imports: &["bcrypt.dll"],
            delay_rva_based: true,
        });
        let found = sandbox_hostile_imports(&parse_pe_imports(&delayed).expect("解析"));
        assert_eq!(found.len(), 1, "{found:?}");

        for name in SANDBOXED_EXECUTABLES {
            assert!(
                PRODUCT_EXECUTABLES.iter().any(|(_, bin)| bin == name),
                "{name} 没有登记为产品可执行文件"
            );
        }
    }

    // 本测试程序和产品可执行文件用同一份 rustflags 构建：它导入了 C 运行库，说明 crt-static 没有生效
    #[cfg(windows)]
    #[test]
    fn arc_010_this_test_binary_does_not_import_the_c_runtime() {
        let path = std::env::current_exe().expect("取得测试程序路径");
        let data = std::fs::read(&path).expect("读取测试程序");
        let imports = parse_pe_imports(&data).expect("解析测试程序的导入表");
        assert!(
            imports
                .all()
                .any(|name| name.eq_ignore_ascii_case("kernel32.dll")),
            "解析结果应包含 KERNEL32.dll：{imports:?}"
        );
        assert_eq!(
            c_runtime_imports(&imports),
            Vec::<String>::new(),
            "测试程序导入了 C 运行库：检查 .cargo/config.toml 的 crt-static 与环境变量 RUSTFLAGS"
        );
    }

    #[test]
    fn arc_010_every_workspace_executable_is_registered() {
        let metadata = serde_json::json!({
            "packages": [
                {"name": "clairmap-cli", "targets": [
                    {"name": "clairmap_cli", "kind": ["lib"]},
                    {"name": "clairmap", "kind": ["bin"]},
                    {"name": "import_e2e", "kind": ["test"]}
                ]},
                {"name": "clairmap-platform", "targets": [
                    {"name": "clairmap_platform", "kind": ["lib"]},
                    {"name": "crash_probe", "kind": ["bin"]}
                ]},
                {"name": "clairmap-worker", "targets": [
                    {"name": "clairmap-worker", "kind": ["bin"]},
                    {"name": "startup", "kind": ["test"]}
                ]},
                {"name": "clairmap-gui", "targets": [
                    {"name": "clairmap-gui", "kind": ["bin"]},
                    {"name": "build-script-build", "kind": ["custom-build"]}
                ]},
                {"name": "xtask", "targets": [{"name": "xtask", "kind": ["bin"]}]}
            ]
        });
        let found = workspace_bins(&metadata).expect("解析 metadata");
        assert!(registration_problems(&found).is_empty());
        // 沙箱 worker 是产品可执行文件：要在没有 VC 运行库的机器上运行
        assert!(PRODUCT_EXECUTABLES.contains(&("clairmap-worker", "clairmap-worker")));
        // 桌面界面同样随产品发布（ADR-0040）
        assert!(PRODUCT_EXECUTABLES.contains(&("clairmap-gui", "clairmap-gui")));

        // 新增可执行文件而不登记：报出来，并说明登记到哪里
        let mut with_new = found.clone();
        with_new.insert(("clairmap-mcp".to_string(), "clairmap-mcp".to_string()));
        let problems = registration_problems(&with_new);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].contains("clairmap-mcp") && problems[0].contains("PRODUCT_EXECUTABLES")
        );

        // worker 从工作区消失而登记还在：报出来
        let mut without_worker = found.clone();
        without_worker.remove(&("clairmap-worker".to_string(), "clairmap-worker".to_string()));
        let problems = registration_problems(&without_worker);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("clairmap-worker"));

        // 登记了却不存在：同样报出来
        let mut without_cli = found;
        without_cli.remove(&("clairmap-cli".to_string(), "clairmap".to_string()));
        let problems = registration_problems(&without_cli);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("clairmap"));

        // 产品与非产品不重叠，非产品都写了理由
        let products: BTreeSet<_> = PRODUCT_EXECUTABLES.iter().collect();
        for (package, bin, reason) in NON_PRODUCT_EXECUTABLES {
            assert!(!products.contains(&(*package, *bin)), "{bin} 重复登记");
            assert!(!reason.trim().is_empty(), "{bin} 没写理由");
        }
    }

    #[test]
    fn arc_010_executable_paths_come_from_cargo_build_messages() {
        let stdout = [
            r#"{"reason":"compiler-artifact","target":{"name":"clairmap_core","kind":["lib"]},"executable":null}"#,
            r#"{"reason":"compiler-artifact","target":{"name":"clairmap","kind":["bin"]},"executable":"D:\\t\\debug\\clairmap.exe"}"#,
            r#"{"reason":"compiler-artifact","target":{"name":"clairmap-worker","kind":["bin"]},"executable":"D:\\t\\debug\\clairmap-worker.exe"}"#,
            r#"{"reason":"compiler-artifact","target":{"name":"clairmap-gui","kind":["bin"]},"executable":"D:\\t\\debug\\clairmap-gui.exe"}"#,
            r#"{"reason":"build-finished","success":true}"#,
            "不是 JSON 的行被跳过",
        ]
        .join("\n");
        let found = executables_from_build_messages(&stdout, &[("clairmap-cli", "clairmap")])
            .expect("找到 clairmap");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, "clairmap");
        // 整条路径原样比较：样例是 Windows 写法，Linux 上反斜杠不是分隔符，`Path::ends_with` 会把它当成一整段
        assert_eq!(
            found[0].1,
            std::path::PathBuf::from(r"D:\t\debug\clairmap.exe")
        );
        // 登记的全部产品可执行文件都能找到
        let both = executables_from_build_messages(&stdout, PRODUCT_EXECUTABLES).expect("全部找到");
        assert_eq!(both.len(), PRODUCT_EXECUTABLES.len(), "{both:?}");
        // 想要的可执行文件不在消息里：报错，而不是静默地什么也不检查
        let error = executables_from_build_messages(
            &stdout,
            &[
                ("clairmap-cli", "clairmap"),
                ("clairmap-mcp", "clairmap-mcp"),
            ],
        )
        .expect_err("缺 clairmap-mcp");
        assert!(format!("{error:#}").contains("clairmap-mcp"));
    }
}
