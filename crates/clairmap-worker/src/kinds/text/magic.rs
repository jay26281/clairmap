//! 魔数识别（ADR-0035 D52 第 1 点，D51 第 4 点；ADR-0036 D60 第 5、6 点、D66、D70）：`MagicFamily` 里“只看开头就能认出”
//! 的族的魔数比较（三十余条）；不引入魔数嗅探 crate。ZIP / OLE 的细分族（docx、xlsx、apk……）与 OLE 里的加密 Office
//! 在 `container` 种类里按条目名 / 流名细分，不在这里嗅。
//!
//! 纯函数、不做 I/O：`prefix` 是输入的开头一段（判定用前 1 MiB 的一部分即可，这里只看至多 512 字节）。
//! 空输入与没有任何已知魔数的输入是 [`MagicFamily::Text`] 候选（是不是文本、是什么编码由 `encoding.rs` 判）。
//!
//! 两种用途：
//! - [`sniff`]：识别出的族，进 `done.redirect_to` 与 `ir-head.format.detected`（二进制用族名）；
//! - [`has_parser_later`]：这个族是不是“以后会有专门解析器的二进制族”（D51 第 4 点：zip、ole、pdf、rtf、各压缩格式、各图片格式）——
//!   是就以 `redirect` 结束，核心记 `unsupported`；不是（PE、ELF、SQLite、pcap 与一切认不出的）走字符串兜底。
//! - [`extension_family`]：声明的扩展名属于哪个已知族，算“扩展名不符”用（D52 第 7 点）；文本类之间不算不符。

use clairmap_contracts::worker::MagicFamily;

/// 判定与分流：输入的前 `SNIFF_LEN` 个字节。
pub(crate) const SNIFF_LEN: usize = 512;

/// 识别输入开头的魔数族。没有可识别的魔数为 `None`（调用方再做文本 / 二进制的判断）。
///
/// 覆盖“开头就能认出”的族（三十余条前缀比较，长的先比，短的且被长的包含的后比）：
///
/// | 族 | 魔数 |
/// |---|---|
/// | zip | `PK\x03\x04`、`PK\x05\x06`（空包）、`PK\x07\x08`（跨卷） |
/// | ole | `D0 CF 11 E0 A1 B1 1A E1` |
/// | pdf | `%PDF-` |
/// | rtf | `{\rtf` |
/// | gzip | `1F 8B` |
/// | bzip2 | `BZh` + 等级位 `1`–`9` + `PI Y`（`31 41 59 26 53 59`） |
/// | xz | `FD 37 7A 58 5A 00` |
/// | 7z | `37 7A BC AF 27 1C` |
/// | rar | `Rar!\x1A\x07`（含 `\x00` v4 与 `\x01\x00` v5） |
/// | tar | `ustar` 在偏移 257（`ustar\x00` POSIX 或 `ustar  \x00` GNU）；偏移 257 的 `ustar` 也覆盖老式 tar 的判别 |
/// | png | `89 50 4E 47 0D 0A 1A 0A` |
/// | jpeg | `FF D8 FF` |
/// | gif | `GIF87a`、`GIF89a` |
/// | bmp | `BM` |
/// | tiff | `II*\x00`、`MM\x00*` |
/// | webp | `RIFF` + 偏移 8 的 `WEBP` |
/// | sqlite | `SQLite format 3\x00` |
/// | pe | `MZ` 且偏移 `0x3C` 处的四个字节是 PE 头偏移、那里是 `PE\x00\x00`（看不出来就只是 `MZ`，也归 pe） |
/// | elf | `\x7F ELF` |
/// | pcap | `D4 C3 B2 A1` 或 `A1 B2 C3 D4`（含纳秒变体 `4D 3C B2 A1` / `A1 B2 3C 4D`） |
/// | pcapng | `0A 0D 0D 0A` |
/// | evtx | `ElfFile\0` |
/// | kdbx | `03 D9 A2 9A`（KeePass 2.x 的签名，小端） |
/// | jks | `FE ED FE ED`（JKS）与 `CE CE CE CE`（JCEKS，结构也不同） |
/// | mdb | 偏移 4 的 `Standard Jet DB` 或 `Standard ACE DB` |
/// | pgp | ASCII 装甲 `-----BEGIN PGP ` |
/// | wxapkg | 首字节 `BE`、偏移 13 的 `ED` |
///
/// BMP 的 `BM` 与 RTF 的 `{\rtf` 只有 2–5 字节，文本里可能碰巧以此开头：`{\rtf` 开头的也是文本，按 RTF 族处理是预期
/// （D51 第 4 点：rtf 以后有专门解析器）；`BM` 开头的纯文本罕见，接受这一点。
pub(crate) fn sniff(prefix: &[u8]) -> Option<MagicFamily> {
    let has = |offset: usize, magic: &[u8]| {
        prefix.len() >= offset + magic.len() && &prefix[offset..offset + magic.len()] == magic
    };
    macro_rules! at {
        ($offset:expr, $magic:expr) => {
            has($offset, $magic)
        };
    }
    // wxapkg：首字节 `BE`、偏移 13 的 `ED`（不是 ZIP，D70 第 6 点）
    if prefix.len() >= 14 && prefix[0] == 0xBE && prefix[13] == 0xED {
        return Some(MagicFamily::Wxapkg);
    }
    // MDB：偏移 4 的 `Standard Jet DB` 或 `Standard ACE DB`
    if at!(4, b"Standard Jet DB") || at!(4, b"Standard ACE DB") {
        return Some(MagicFamily::Mdb);
    }
    // PGP：ASCII 装甲（二进制包标签太容易误判，只在 `clairmap.identify` 里按需细分）
    if at!(0, b"-----BEGIN PGP ") {
        return Some(MagicFamily::Pgp);
    }
    // tar：`ustar` 在偏移 257
    if at!(257, b"ustar") {
        return Some(MagicFamily::Tar);
    }
    // RIFF 容器：WEBP 在偏移 8
    if at!(0, b"RIFF") && at!(8, b"WEBP") {
        return Some(MagicFamily::Webp);
    }
    // PE：MZ 且 PE 头可定位；只看 MZ 时也算 pe（其他 MZ 开头的 DOS 文件同样没有专门解析器）
    if at!(0, b"MZ") {
        return Some(MagicFamily::Pe);
    }
    let table: &[(&[u8], MagicFamily)] = &[
        (b"PK\x03\x04", MagicFamily::Zip),
        (b"PK\x05\x06", MagicFamily::Zip),
        (b"PK\x07\x08", MagicFamily::Zip),
        (b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1", MagicFamily::Ole),
        (b"%PDF-", MagicFamily::Pdf),
        (b"{\\rtf", MagicFamily::Rtf),
        (b"\x1F\x8B", MagicFamily::Gzip),
        (b"\xFD7zXZ\x00", MagicFamily::Xz),
        (b"7z\xBC\xAF\x27\x1C", MagicFamily::SevenZip),
        (b"Rar!\x1A\x07", MagicFamily::Rar),
        (b"\x89PNG\r\n\x1A\n", MagicFamily::Png),
        (b"\xFF\xD8\xFF", MagicFamily::Jpeg),
        (b"GIF87a", MagicFamily::Gif),
        (b"GIF89a", MagicFamily::Gif),
        (b"BM", MagicFamily::Bmp),
        (b"II*\x00", MagicFamily::Tiff),
        (b"MM\x00*", MagicFamily::Tiff),
        (b"SQLite format 3\x00", MagicFamily::Sqlite),
        (b"\x7FELF", MagicFamily::Elf),
        (b"\xD4\xC3\xB2\xA1", MagicFamily::Pcap),
        (b"\xA1\xB2\xC3\xD4", MagicFamily::Pcap),
        (b"\x4D\x3C\xB2\xA1", MagicFamily::Pcap),
        (b"\xA1\xB2\x3C\x4D", MagicFamily::Pcap),
        (b"\x0A\x0D\x0D\x0A", MagicFamily::Pcapng),
        (b"ElfFile\x00", MagicFamily::Evtx),
        // KeePass 2.x：签名值 0x9AA2D903 小端存盘，即 `03 D9 A2 9A`
        (b"\x03\xD9\xA2\x9A", MagicFamily::Kdbx),
        // JKS 与 JCEKS 的魔数不同、结构也不同（ADR-0036 D66 第 4 点）
        (b"\xFE\xED\xFE\xED", MagicFamily::Jks),
        (b"\xCE\xCE\xCE\xCE", MagicFamily::Jks),
    ];
    for (magic, family) in table {
        if at!(0, magic) {
            return Some(*family);
        }
    }
    // bzip2：`BZh` + '1'..'9' + 块魔数 `1AY&SY`（被 PI Y 的 31 41 59 26 53 59 覆盖）
    if prefix.len() >= 10
        && &prefix[..3] == b"BZh"
        && (b'1'..=b'9').contains(&prefix[3])
        && &prefix[4..10] == b"\x31\x41\x59\x26\x53\x59"
    {
        return Some(MagicFamily::Bzip2);
    }
    None
}

/// 这个族是不是“以后会有专门解析器的二进制族”（D51 第 4 点）：是 → `text` 种类以 `redirect` 结束，核心记 `unsupported`
/// 或改派给已登记的种类（切片 5 起压缩格式与 wxapkg 改派给 `container`），**不做字符串兜底**（D51 第 5 点 ★：docx、xlsx、
/// pdf、压缩包里的内容是压缩过的，提字符串只会得到乱码与误报）。
/// 其余二进制族里，kdbx、evtx、jks、pgp 有专用解析器（`dispatch::choose` 按族选），pe、elf、sqlite、mdb、pcap、pcapng
/// 与认不出的一律走 `clairmap.strings`。
pub(crate) fn has_parser_later(family: MagicFamily) -> bool {
    matches!(
        family,
        MagicFamily::Zip
            | MagicFamily::Ole
            | MagicFamily::Pdf
            | MagicFamily::Rtf
            | MagicFamily::Gzip
            | MagicFamily::Bzip2
            | MagicFamily::Xz
            | MagicFamily::SevenZip
            | MagicFamily::Rar
            | MagicFamily::Tar
            | MagicFamily::Png
            | MagicFamily::Jpeg
            | MagicFamily::Gif
            | MagicFamily::Bmp
            | MagicFamily::Tiff
            | MagicFamily::Webp
            | MagicFamily::Wxapkg
    )
}

/// 文本类的扩展名（与核心的 `modules::parse::kinds::TEXT_EXTENSIONS` 同一张表）：声明成这些而识别出二进制族时不符（D52 第 7 点）。
pub(crate) const TEXT_EXTENSIONS: &[&str] = &[
    "txt",
    "text",
    "log",
    "out",
    "err",
    "md",
    "markdown",
    "json",
    "yaml",
    "yml",
    "toml",
    "xml",
    "ini",
    "cfg",
    "conf",
    "cnf",
    "properties",
    "env",
    "csv",
    "tsv",
    "plist",
    "rtf",
    "sh",
    "ps1",
    "bat",
    "cmd",
    "py",
    "rs",
    "js",
    "ts",
    "go",
    "java",
    "c",
    "h",
    "cpp",
    "cs",
    "rb",
    "php",
    "sql",
    // 切片 5 轨道 K（D66 第 4、5、8 点）：文本形态的密钥、连接配置与注册表导出。
    // `.asc` 不在这里：它登记在 [`extension_family`] 的 Pgp 族（装甲 PGP 的魔数就是 `-----BEGIN PGP `），
    // 放在这里会让正常的装甲文件在魔数分支之外被判成扩展名不符。
    "pem",
    "crt",
    "cer",
    "pub",
    "ppk",
    "p8",
    "key",
    "csr",
    "rdp",
    "ovpn",
    "ora",
    "reg",
];

/// “扩展名不符”（D52 第 7 点）：声明的扩展名属于某个已知族而识别出的是另一个族；或声明的是文本类的扩展名而识别出的是二进制族；
/// 文本类之间不算不符。给 `ir-head.format.extension_mismatch` 用。
pub(crate) fn extension_mismatch(declared: Option<&str>, detected: Option<MagicFamily>) -> bool {
    let Some(declared) = declared else {
        return false;
    };
    match (extension_family(declared), detected) {
        (Some(known), Some(detected)) => known != detected,
        // 声明成文本而识别出二进制族：不符；声明成文本、识别为文本：不算
        (None, Some(_)) => TEXT_EXTENSIONS.contains(&declared),
        // 识别为文本而声明成二进制族的扩展名（`.pdf` 实为文本）：不符
        (Some(_), None) => true,
        (None, None) => false,
    }
}

/// 声明的扩展名（小写、不含点）属于哪个已知族；文本类与不认识的扩展名为 `None`。与核心的
/// `modules::parse::kinds::EXTENSION_FAMILIES` 同一张表（两边各写一份，由 ADR 钉住）。ZIP 与 OLE 按细分后的族登记：
/// `.docx` 是 `Docx` 而不是 `Zip`，`.doc` 是 `Doc` 而不是 `Ole`。
pub(crate) fn extension_family(extension: &str) -> Option<MagicFamily> {
    let family = match extension {
        // 压缩格式（各自的魔数族）
        "zip" | "zipx" | "jar" | "war" | "ear" | "epub" | "xlsx" | "xlsm" | "xlsb" | "ods"
        | "vsdx" | "ofd" => MagicFamily::Zip,
        "gz" | "tgz" | "taz" => MagicFamily::Gzip,
        "bz2" | "tbz" | "tbz2" => MagicFamily::Bzip2,
        "xz" | "txz" => MagicFamily::Xz,
        "7z" => MagicFamily::SevenZip,
        "rar" => MagicFamily::Rar,
        "tar" => MagicFamily::Tar,
        // ZIP 细分
        "docx" | "docm" | "dotx" | "dotm" => MagicFamily::Docx,
        "pptx" | "pptm" | "ppsx" | "potx" => MagicFamily::Pptx,
        "odt" | "ott" => MagicFamily::Odt,
        "odp" | "otp" => MagicFamily::Odp,
        "apk" => MagicFamily::Apk,
        "apks" | "xapk" => MagicFamily::Xapk,
        "aab" => MagicFamily::Aab,
        "ipa" => MagicFamily::Ipa,
        "hap" => MagicFamily::Hap,
        "wxapkg" => MagicFamily::Wxapkg,
        // OLE：细分族（暂不支持的几类），其余保持 ole
        "doc" | "dot" | "wps" => MagicFamily::Doc,
        "ppt" | "dps" => MagicFamily::Ppt,
        "vsd" => MagicFamily::Vsd,
        "xls" | "xlt" | "et" | "msg" | "msi" => MagicFamily::Ole,
        "pdf" => MagicFamily::Pdf,
        "rtf" => MagicFamily::Rtf,
        "png" => MagicFamily::Png,
        "jpg" | "jpeg" => MagicFamily::Jpeg,
        "gif" => MagicFamily::Gif,
        "bmp" => MagicFamily::Bmp,
        "tif" | "tiff" => MagicFamily::Tiff,
        "webp" => MagicFamily::Webp,
        "db" | "sqlite" | "sqlite3" => MagicFamily::Sqlite,
        "mdb" => MagicFamily::Mdb,
        "exe" | "dll" | "sys" => MagicFamily::Pe,
        "so" => MagicFamily::Elf,
        "pcap" => MagicFamily::Pcap,
        "pcapng" => MagicFamily::Pcapng,
        // 切片 5 轨道 K（D66 第 4、9 点）：密钥库与 PGP
        "jks" | "jceks" => MagicFamily::Jks,
        "kdbx" => MagicFamily::Kdbx,
        "pgp" | "gpg" | "asc" | "sig" => MagicFamily::Pgp,
        _ => return None,
    };
    Some(family)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn starts_with(prefix: &[u8], family: MagicFamily) {
        assert_eq!(sniff(prefix), Some(family), "{prefix:02x?}");
    }

    // REQ: PRS-002
    #[test]
    fn prs_002_every_family_is_recognised_by_its_magic() {
        starts_with(b"PK\x03\x04rest", MagicFamily::Zip);
        starts_with(b"PK\x05\x06", MagicFamily::Zip);
        starts_with(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1", MagicFamily::Ole);
        starts_with(b"%PDF-1.7\n", MagicFamily::Pdf);
        starts_with(b"{\\rtf1", MagicFamily::Rtf);
        starts_with(b"\x1F\x8B\x08", MagicFamily::Gzip);
        starts_with(b"BZh9\x31\x41\x59\x26\x53\x59", MagicFamily::Bzip2);
        starts_with(b"\xFD7zXZ\x00", MagicFamily::Xz);
        starts_with(b"7z\xBC\xAF\x27\x1C", MagicFamily::SevenZip);
        starts_with(b"Rar!\x1A\x07\x00", MagicFamily::Rar);
        starts_with(b"Rar!\x1A\x07\x01\x00", MagicFamily::Rar);
        starts_with(b"\x89PNG\r\n\x1A\n", MagicFamily::Png);
        starts_with(b"\xFF\xD8\xFF\xE0", MagicFamily::Jpeg);
        starts_with(b"GIF89a", MagicFamily::Gif);
        starts_with(b"BM\x00\x00", MagicFamily::Bmp);
        starts_with(b"II*\x00", MagicFamily::Tiff);
        starts_with(b"MM\x00*", MagicFamily::Tiff);
        starts_with(b"RIFF\x00\x00\x00\x00WEBPVP8 ", MagicFamily::Webp);
        starts_with(b"SQLite format 3\x00", MagicFamily::Sqlite);
        starts_with(b"MZ\x90\x00", MagicFamily::Pe);
        starts_with(b"\x7FELF\x02\x01\x01", MagicFamily::Elf);
        starts_with(b"\xD4\xC3\xB2\xA1", MagicFamily::Pcap);
        starts_with(b"\xA1\xB2\xC3\xD4", MagicFamily::Pcap);
        starts_with(b"\x0A\x0D\x0D\x0A", MagicFamily::Pcapng);
        starts_with(b"ElfFile\x00\x00\x00", MagicFamily::Evtx);
        starts_with(b"\x03\xD9\xA2\x9A\x67\xFB", MagicFamily::Kdbx);
        starts_with(b"\xFE\xED\xFE\xED\x00\x00", MagicFamily::Jks);
        starts_with(b"\x00\x01\x00\x00Standard Jet DB", MagicFamily::Mdb);
        starts_with(b"\x00\x01\x00\x00Standard ACE DB", MagicFamily::Mdb);
        starts_with(b"-----BEGIN PGP MESSAGE-----", MagicFamily::Pgp);
        let mut wxapkg = vec![0u8; 16];
        wxapkg[0] = 0xBE;
        wxapkg[13] = 0xED;
        starts_with(&wxapkg, MagicFamily::Wxapkg);
        let mut tar = vec![0u8; 600];
        tar[257..262].copy_from_slice(b"ustar");
        starts_with(&tar, MagicFamily::Tar);
        // 认不出：空输入、普通文本、只有 BZh 没有块魔数
        assert_eq!(sniff(b""), None);
        assert_eq!(sniff(b"hello world\n"), None);
        assert_eq!(sniff(b"BZh9nope"), None);
        assert_eq!(sniff(b"RIFFxxxxWAVE"), None, "RIFF 但不是 WEBP");
    }

    #[test]
    fn prs_002_redirect_families_and_extension_families_agree() {
        for family in [
            MagicFamily::Zip,
            MagicFamily::Ole,
            MagicFamily::Pdf,
            MagicFamily::Rtf,
            MagicFamily::Gzip,
            MagicFamily::Bzip2,
            MagicFamily::Xz,
            MagicFamily::SevenZip,
            MagicFamily::Rar,
            MagicFamily::Tar,
            MagicFamily::Png,
            MagicFamily::Jpeg,
            MagicFamily::Gif,
            MagicFamily::Bmp,
            MagicFamily::Tiff,
            MagicFamily::Webp,
            MagicFamily::Wxapkg,
        ] {
            assert!(has_parser_later(family), "{family:?}");
        }
        for family in [
            MagicFamily::Sqlite,
            MagicFamily::Pe,
            MagicFamily::Elf,
            MagicFamily::Pcap,
            MagicFamily::Pcapng,
            MagicFamily::Text,
            MagicFamily::Kdbx,
            MagicFamily::Evtx,
            MagicFamily::Jks,
            MagicFamily::Pgp,
            MagicFamily::Mdb,
        ] {
            assert!(!has_parser_later(family), "{family:?}");
        }
        // 扩展名表：每个二进制族都至少有一个扩展名；文本类不算
        for family in [
            MagicFamily::Zip,
            MagicFamily::Ole,
            MagicFamily::Pdf,
            MagicFamily::SevenZip,
            MagicFamily::Webp,
            MagicFamily::Sqlite,
            MagicFamily::Pcapng,
        ] {
            assert!(
                [
                    "zip", "docx", "doc", "xls", "pdf", "7z", "webp", "sqlite", "pcapng", "exe",
                    "wxapkg"
                ]
                .iter()
                .any(|ext| extension_family(ext) == Some(family)),
                "{family:?}"
            );
        }
        assert_eq!(extension_family("txt"), None);
        assert_eq!(extension_family("json"), None);
        assert_eq!(extension_family(""), None);
        assert!(
            extension_mismatch(Some("txt"), Some(MagicFamily::Pdf)),
            ".txt 实为 PDF"
        );
        assert!(extension_mismatch(Some("pdf"), None), ".pdf 实为文本");
        assert!(
            !extension_mismatch(Some("docx"), Some(MagicFamily::Docx)),
            ".docx 认出 docx 不算不符"
        );
        assert!(
            extension_mismatch(Some("docx"), Some(MagicFamily::Pptx)),
            ".docx 里其实是 pptx：不符"
        );
        assert!(
            !extension_mismatch(Some("conf"), None),
            "文本类之间不算不符"
        );
        assert!(!extension_mismatch(None, Some(MagicFamily::Pdf)));
        assert!(!extension_mismatch(Some("zzz"), Some(MagicFamily::Pdf)));
    }
}
