//! Mach-O 的要点（ADR-0036 D70 第 4 点）：ipa 主程序与 `Frameworks/` 下框架主程序的动态库、`__TEXT,__cstring` 与
//! `__TEXT,__cfstring` 字符串、`LC_ENCRYPTION_INFO(_64)` 的 `cryptid`。胖二进制只取 arm64（没有 arm64 时取第一个
//! Mach-O 架构）。用 `goblin` 读取（只开 Mach-O 与 ELF），不执行、不加载、不解析指令。
//!
//! `cryptid` 为 1 表示 App Store 加密过的可执行文件，这时字符串段是密文：只给元数据（`encrypted`），不产出字符串。
//! 测试人员手里的包常是已解密的（`cryptid` 为 0），字符串都能取到。

use goblin::mach::Mach;
use goblin::mach::constants::cputype::CPU_TYPE_ARM64;
use goblin::mach::load_command::CommandVariant;

/// 一个 Mach-O 里提取到的要点。
#[derive(Default)]
pub(crate) struct MachSummary {
    /// 链接的动态库与框架。
    pub(crate) libs: Vec<String>,
    /// `__cstring` 里的字符串（去重、按出现顺序）。
    pub(crate) cstrings: Vec<String>,
    /// `__cfstring` 里的字符串（按常量结构的指针取出来；去重）。
    pub(crate) cfstrings: Vec<String>,
    /// `LC_ENCRYPTION_INFO(_64)` 的 `cryptid` 非 0。
    pub(crate) encrypted: bool,
    /// CPU 类型的名字（`arm64`、`x86_64` 等）。
    pub(crate) cputype: Option<String>,
    /// 有一部分内容没能解析（某个段 / 节的结构不对）。
    pub(crate) partial: bool,
}

/// 一段虚拟地址到文件偏移的映射（`__cfstring` 的字符串指针用）。
struct Mapping {
    vmaddr: u64,
    fileoff: u64,
    filesize: u64,
}

/// 解析一个 Mach-O（thin 或 fat）。不是 Mach-O、fat 里没有 Mach-O 时返回 `None`。
pub(crate) fn parse(bytes: &[u8]) -> Option<MachSummary> {
    let mach = Mach::parse(bytes).ok()?;
    let macho = match mach {
        Mach::Binary(macho) => macho,
        Mach::Fat(multi) => {
            // 胖二进制只取 arm64；没有 arm64 时取第一个架构
            let arches = multi.arches().ok()?;
            let arch = arches
                .iter()
                .find(|arch| arch.cputype == CPU_TYPE_ARM64)
                .or_else(|| arches.first())?;
            let slice = arch.slice(bytes);
            match Mach::parse(slice).ok()? {
                Mach::Binary(macho) => macho,
                Mach::Fat(_) => return None,
            }
        }
    };
    let mut summary = MachSummary {
        cputype: cputype_name(macho.header.cputype),
        ..MachSummary::default()
    };
    for lib in &macho.libs {
        // goblin 对非动态库主体会插入占位名 "self"；它不是链接的库
        if *lib != "self" {
            summary.libs.push((*lib).to_owned());
        }
    }
    for command in &macho.load_commands {
        match &command.command {
            CommandVariant::EncryptionInfo32(info) if info.cryptid != 0 => summary.encrypted = true,
            CommandVariant::EncryptionInfo64(info) if info.cryptid != 0 => summary.encrypted = true,
            _ => {}
        }
    }
    let mut mappings = Vec::new();
    for segment in macho.segments.iter() {
        mappings.push(Mapping {
            vmaddr: segment.vmaddr,
            fileoff: segment.fileoff,
            filesize: segment.filesize,
        });
    }
    let mut cstring_seen = std::collections::HashSet::new();
    let mut cfstring_seen = std::collections::HashSet::new();
    for segment in macho.segments.iter() {
        let Ok(sections) = segment.sections() else {
            summary.partial = true;
            continue;
        };
        for (section, data) in sections {
            let Ok(name) = section.name() else {
                summary.partial = true;
                continue;
            };
            match name {
                "__cstring" => {
                    for text in cstrings(data) {
                        if summary.cstrings.len() >= super::MAX_STRING_ITEMS as usize {
                            summary.partial = true;
                            break;
                        }
                        if cstring_seen.insert(text.clone()) {
                            summary.cstrings.push(text);
                        }
                    }
                }
                "__cfstring" => {
                    for text in cfstrings(data, bytes, &mappings, macho.is_64) {
                        if summary.cfstrings.len() >= super::MAX_STRING_ITEMS as usize {
                            summary.partial = true;
                            break;
                        }
                        if cfstring_seen.insert(text.clone()) {
                            summary.cfstrings.push(text);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    Some(summary)
}

/// `__cstring`：按 NUL 切分，只留可打印的 UTF-8。
fn cstrings(data: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    for run in data.split(|byte| *byte == 0) {
        if run.len() < 4 {
            continue;
        }
        let Ok(text) = std::str::from_utf8(run) else {
            continue;
        };
        if text.chars().all(|ch| !ch.is_control() || ch == '\t') {
            out.push(text.to_owned());
        }
    }
    out
}

/// `__cfstring`：`__builtin_CFString` 的常量结构数组，按指针取出真正的字符。
///
/// 64 位的结构是 `{isa, flags, str, length}` 各 8 字节，32 位各 4 字节（iOS 上是小端）。`str` 是虚拟地址，
/// 经所在的段换算成文件偏移；`length` 是字符数。编码按内容判定：字节里奇数位多为 NUL 时按 UTF-16LE，否则按 UTF-8。
fn cfstrings(data: &[u8], file: &[u8], mappings: &[Mapping], is_64: bool) -> Vec<String> {
    let entry = if is_64 { 32 } else { 16 };
    let mut out = Vec::new();
    for chunk in data.chunks_exact(entry) {
        let read = |offset: usize, size: usize| -> Option<u64> {
            let bytes = chunk.get(offset..offset + size)?;
            let mut value = 0_u64;
            for (index, byte) in bytes.iter().enumerate() {
                value |= u64::from(*byte) << (index * 8);
            }
            Some(value)
        };
        let values = if is_64 {
            (read(8, 8), read(16, 8), read(24, 8))
        } else {
            (read(4, 4), read(8, 4), read(12, 4))
        };
        let (Some(flags), Some(pointer), Some(length)) = values else {
            continue;
        };
        if length == 0 || length > 4096 {
            continue;
        }
        let wide = translate(file, mappings, pointer, length as usize * 2);
        let narrow = translate(file, mappings, pointer, length as usize);
        let bytes = match (wide, narrow) {
            (Some(bytes), _) => bytes,
            (None, Some(bytes)) => bytes,
            (None, None) => continue,
        };
        // UTF-16 的判定：flags 的低位像 UTF-16，或数据里奇数位多为 NUL
        let odd_nuls = bytes
            .iter()
            .skip(1)
            .step_by(2)
            .filter(|byte| **byte == 0)
            .count();
        let utf16_like = flags & 0x0100 != 0 || odd_nuls * 2 >= length as usize;
        let text = if utf16_like {
            #[allow(
                unknown_lints,
                clippy::chunks_exact_to_as_chunks,
                reason = "2 字节的 UTF-16 码元，手写索引最清楚"
            )]
            let units = bytes
                .chunks_exact(2)
                .take(length as usize)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect::<Vec<_>>();
            String::from_utf16_lossy(&units)
        } else {
            String::from_utf8_lossy(&bytes[..length as usize]).into_owned()
        };
        if !text.is_empty() && text.chars().all(|ch| !ch.is_control() || ch == '\t') {
            out.push(text);
        }
    }
    out
}

/// 虚拟地址 → 文件字节。
fn translate<'a>(
    file: &'a [u8],
    mappings: &[Mapping],
    address: u64,
    length: usize,
) -> Option<&'a [u8]> {
    for mapping in mappings {
        let end = mapping.vmaddr.checked_add(mapping.filesize)?;
        if address < mapping.vmaddr || address.checked_add(length as u64)? > end {
            continue;
        }
        let offset = mapping
            .fileoff
            .checked_add(address - mapping.vmaddr)?
            .try_into()
            .ok()?;
        return file.get(offset..offset + length);
    }
    None
}

fn cputype_name(cputype: u32) -> Option<String> {
    let name = match cputype {
        0x0100_000C => "arm64",
        0x0100_0007 => "x86_64",
        0x0000_000C => "arm",
        0x0000_0007 => "i386",
        _ => return None,
    };
    Some(name.to_owned())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// 构造一个只有头、`__TEXT,__cstring`、一个动态库与加密信息命令的 64 位 Mach-O。
    pub(crate) fn build(encrypted: bool) -> Vec<u8> {
        let payload = b"https://api.example.com/v1\0secret-token\0short\0";
        let dylib_name = b"/usr/lib/libSystem.B.dylib\0";
        let dylib_padded = dylib_name.len().div_ceil(8) * 8;
        let dylib_size = 24 + dylib_padded;
        let segment_size = 72 + 80;
        let encryption_size = 24;
        let sizeofcmds = segment_size + dylib_size + encryption_size;
        let data_offset = 32 + sizeofcmds;
        let file_size = data_offset + payload.len();
        let mut out = Vec::with_capacity(file_size);
        // mach_header_64
        out.extend_from_slice(&0xFEED_FACF_u32.to_le_bytes());
        out.extend_from_slice(&0x0100_000C_u32.to_le_bytes()); // CPU_TYPE_ARM64
        out.extend_from_slice(&0_u32.to_le_bytes());
        out.extend_from_slice(&2_u32.to_le_bytes()); // MH_EXECUTE
        out.extend_from_slice(&3_u32.to_le_bytes()); // ncmds
        out.extend_from_slice(&(sizeofcmds as u32).to_le_bytes());
        out.extend_from_slice(&0_u32.to_le_bytes());
        out.extend_from_slice(&0_u32.to_le_bytes());
        // LC_SEGMENT_64
        out.extend_from_slice(&0x19_u32.to_le_bytes());
        out.extend_from_slice(&(segment_size as u32).to_le_bytes());
        out.extend_from_slice(&segment_name("__TEXT"));
        out.extend_from_slice(&0x1_0000_0000_u64.to_le_bytes()); // vmaddr
        out.extend_from_slice(&(file_size as u64).to_le_bytes()); // vmsize
        out.extend_from_slice(&0_u64.to_le_bytes()); // fileoff
        out.extend_from_slice(&(file_size as u64).to_le_bytes()); // filesize
        out.extend_from_slice(&7_u32.to_le_bytes());
        out.extend_from_slice(&5_u32.to_le_bytes());
        out.extend_from_slice(&1_u32.to_le_bytes()); // nsects
        out.extend_from_slice(&0_u32.to_le_bytes());
        // section_64 __cstring
        out.extend_from_slice(&section_name("__cstring"));
        out.extend_from_slice(&segment_name("__TEXT"));
        out.extend_from_slice(&(0x1_0000_0000_u64 + data_offset as u64).to_le_bytes());
        out.extend_from_slice(&(payload.len() as u64).to_le_bytes());
        out.extend_from_slice(&(data_offset as u32).to_le_bytes());
        out.extend_from_slice(&0_u32.to_le_bytes()); // align
        out.extend_from_slice(&0_u32.to_le_bytes()); // reloff
        out.extend_from_slice(&0_u32.to_le_bytes()); // nreloc
        out.extend_from_slice(&0_u32.to_le_bytes()); // flags
        out.extend_from_slice(&0_u32.to_le_bytes());
        out.extend_from_slice(&0_u32.to_le_bytes());
        out.extend_from_slice(&0_u32.to_le_bytes());
        // LC_LOAD_DYLIB
        out.extend_from_slice(&0xC_u32.to_le_bytes());
        out.extend_from_slice(&(dylib_size as u32).to_le_bytes());
        out.extend_from_slice(&24_u32.to_le_bytes()); // name offset
        out.extend_from_slice(&0_u32.to_le_bytes()); // timestamp
        out.extend_from_slice(&0x1_0000_u32.to_le_bytes());
        out.extend_from_slice(&0x1_0000_u32.to_le_bytes());
        out.extend_from_slice(dylib_name);
        out.extend(std::iter::repeat_n(0_u8, dylib_padded - dylib_name.len()));
        // LC_ENCRYPTION_INFO_64
        out.extend_from_slice(&0x2C_u32.to_le_bytes());
        out.extend_from_slice(&(encryption_size as u32).to_le_bytes());
        out.extend_from_slice(&0_u32.to_le_bytes()); // cryptoff
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes()); // cryptsize
        out.extend_from_slice(&(if encrypted { 1_u32 } else { 0 }).to_le_bytes()); // cryptid
        out.extend_from_slice(&0_u32.to_le_bytes()); // pad
        assert_eq!(out.len(), data_offset);
        out.extend_from_slice(payload);
        out
    }

    fn segment_name(name: &str) -> [u8; 16] {
        let mut bytes = [0_u8; 16];
        bytes[..name.len()].copy_from_slice(name.as_bytes());
        bytes
    }

    fn section_name(name: &str) -> [u8; 16] {
        segment_name(name)
    }

    // REQ: PRS-014（Mach-O：动态库、__cstring 字符串与加密标记）
    #[test]
    fn prs_014_macho_reads_libs_cstrings_and_encryption_flag() {
        let binary = build(false);
        let summary = parse(&binary).expect("Mach-O");
        assert!(!summary.partial);
        assert!(!summary.encrypted);
        assert_eq!(summary.cputype.as_deref(), Some("arm64"));
        assert_eq!(summary.libs, vec!["/usr/lib/libSystem.B.dylib"]);
        assert!(
            summary
                .cstrings
                .iter()
                .any(|text| text == "https://api.example.com/v1")
        );
        assert!(summary.cstrings.iter().any(|text| text == "secret-token"));
        let encrypted = parse(&build(true)).expect("Mach-O");
        assert!(encrypted.encrypted);
        // 畸形与截断不 panic
        for cut in 0..binary.len() {
            let _ = parse(&binary[..cut]);
        }
        assert!(parse(b"not a mach-o").is_none());
    }
}
