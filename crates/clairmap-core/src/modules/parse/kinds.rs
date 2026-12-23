//! 种类分派表（ADR-0035 D51 第 3、4 点，D52 第 7 点；ADR-0036 D60 第 4 点；规范 sandbox.md 第 7.5 节）。
//!
//! 核心只按**扩展名**（字符串比较）选 worker 种类，不做内容识别；内容识别（魔数、编码、容器内细分）只在 worker 里做（红线 2）。
//!
//! - [`kind_for_extension`]：扩展名 → 种类。图片扩展名登记到 [`WorkerKind::Image`]（切片 6），`pdf` 登记到 [`WorkerKind::Pdf`]（切片 7）。容器类格式（压缩包、工作簿、邮件、版式、移动应用包，以及 docx 这类“容器种类认得出、
//!   暂不支持”的 ZIP / OLE 文件）登记到 [`WorkerKind::Container`]，省掉一次从 `text` 改派的 worker 启动；
//!   其余扩展名与“查不到”都落到 [`WorkerKind::Text`]（缺省种类，D51 第 3 点）。
//! - [`family_for_extension`]：扩展名 → 已知的魔数族。只用于两件事：给 `unsupported` 的结果行算“扩展名不符”标志（D51 第 5 点），
//!   以及 D51 第 6 点的自动重排（按族名找 `unsupported` 的文档）。文本类之间不算不符（D52 第 7 点：`.conf` 里是 JSON，按 JSON 解析，不标记）。
//!   ZIP 与 OLE 的扩展名登记到**细分后**的族（`.docx` 是 [`MagicFamily::Docx`]，不是 `Zip`）：容器种类细分后以 `unsupported` 结束时
//!   报细分族，这样 `.docx` 认出 docx 不算不符，`.zip` 里其实是工作簿才算。
//! - [`REDIRECT_FAMILIES`]：`text` 种类验魔数后以 `redirect` 结束、改派给别的种类的二进制族（D51 第 4 点）。改派目标查
//!   [`FAMILY_TABLE`]：没有登记时核心记 `unsupported`。
//! - [`FAMILY_TABLE`]：族 → 种类。**一个族只登记在它的解析器已经能处理它的时候**：自动重排按这张表判断“这个族现在有没有种类”，
//!   把解析器还没有落地的族登记进来，会让那些 `unsupported` 的文档每次 `parse run` 都被重排一遍。所以这里只有
//!   `zip`、`ole`、`7z`、`rar`、`tar`、`gzip`、`bzip2`、`xz` 与 `wxapkg`（容器种类对它们都有处理：`ole` 认不出子类型时也以 `ok` 结束，
//!   把流名列成 `member` 块），切片 6 起加上六个图片族（`image` 种类），切片 7 起加上 `pdf`（`pdf` 种类）与 `docx`、`pptx`、
//!   `doc`、`ppt`（`container` 种类）；`apk` 这些细分族随各自的解析器登记（第三波 5c）。
//!
//! worker 一侧的 `kinds/text/magic.rs` 有一份同表的副本（worker 不依赖核心），两边各写一份、测试核对关键项。
//!
//! 纯数据与纯函数，不做 I/O。

use clairmap_contracts::worker::{MagicFamily, WorkerKind};

use crate::infra::sandbox::worker::kind_spec;

/// 缺省种类（D51 第 3 点）：扩展名查不到登记时用它。
pub(crate) const DEFAULT_KIND: WorkerKind = WorkerKind::Text;

/// `format_hint` 的形状：小写 ASCII 字母与数字，1–16 个字符（`worker.task.format_hint` 的 Schema）。
pub(crate) const FORMAT_HINT_MAX_LEN: usize = 16;

/// 扩展名 → 种类的分派表（只追加）。容器类格式直接派给 [`WorkerKind::Container`]（D60 第 4 点）：内容识别仍在 worker 里做，
/// 这里只决定启动哪个种类。表里的扩展名必须已经是规范化的（小写 ASCII、不含点），与 [`normalize_extension`] 的输出一致；
/// 同一个扩展名不得出现两次。
pub(crate) const EXTENSION_TABLE: &[(&str, WorkerKind)] = &[
    // 压缩包（clairmap.archive）
    ("zip", WorkerKind::Container),
    ("7z", WorkerKind::Container),
    ("rar", WorkerKind::Container),
    ("tar", WorkerKind::Container),
    ("gz", WorkerKind::Container),
    ("tgz", WorkerKind::Container),
    ("taz", WorkerKind::Container),
    ("bz2", WorkerKind::Container),
    ("tbz", WorkerKind::Container),
    ("tbz2", WorkerKind::Container),
    ("xz", WorkerKind::Container),
    ("txz", WorkerKind::Container),
    // 普通压缩包一样的 Java 包与电子书（D60 第 7 点）
    ("jar", WorkerKind::Container),
    ("war", WorkerKind::Container),
    ("ear", WorkerKind::Container),
    ("epub", WorkerKind::Container),
    // 工作簿（clairmap.workbook）
    ("xlsx", WorkerKind::Container),
    ("xlsm", WorkerKind::Container),
    ("xlsb", WorkerKind::Container),
    ("xls", WorkerKind::Container),
    ("xlt", WorkerKind::Container),
    ("et", WorkerKind::Container),
    ("ods", WorkerKind::Container),
    // 邮件与网页存档（clairmap.mail）
    ("eml", WorkerKind::Container),
    ("msg", WorkerKind::Container),
    ("mht", WorkerKind::Container),
    ("mhtml", WorkerKind::Container),
    // 版式与图示（clairmap.visio、clairmap.ofd）
    ("vsdx", WorkerKind::Container),
    ("ofd", WorkerKind::Container),
    // 移动应用包（clairmap.app，D70）
    ("apk", WorkerKind::Container),
    ("apks", WorkerKind::Container),
    ("xapk", WorkerKind::Container),
    ("ipa", WorkerKind::Container),
    ("hap", WorkerKind::Container),
    ("aab", WorkerKind::Container),
    ("wxapkg", WorkerKind::Container),
    // 容器种类认得出、暂不支持的文档（切片 7 起逐个登记解析器；细分在容器种类里做，D60 第 5 点）
    ("docx", WorkerKind::Container),
    ("docm", WorkerKind::Container),
    ("dotx", WorkerKind::Container),
    ("dotm", WorkerKind::Container),
    ("pptx", WorkerKind::Container),
    ("pptm", WorkerKind::Container),
    ("ppsx", WorkerKind::Container),
    ("potx", WorkerKind::Container),
    ("odt", WorkerKind::Container),
    ("ott", WorkerKind::Container),
    ("odp", WorkerKind::Container),
    ("otp", WorkerKind::Container),
    ("doc", WorkerKind::Container),
    ("dot", WorkerKind::Container),
    ("wps", WorkerKind::Container),
    ("ppt", WorkerKind::Container),
    ("dps", WorkerKind::Container),
    ("vsd", WorkerKind::Container),
    // OLE 复合文档里本版没有专门处理的（Windows Installer 等）：容器种类列出流名，以 ok 结束
    ("msi", WorkerKind::Container),
    // 图片（clairmap.image，ADR-0037 D71；切片 6）
    ("png", WorkerKind::Image),
    ("jpg", WorkerKind::Image),
    ("jpeg", WorkerKind::Image),
    ("bmp", WorkerKind::Image),
    ("gif", WorkerKind::Image),
    ("tif", WorkerKind::Image),
    ("tiff", WorkerKind::Image),
    ("webp", WorkerKind::Image),
    // PDF（clairmap.pdf，ADR-0038 D81 第 3 点、D87 第 1 点；切片 7）
    ("pdf", WorkerKind::Pdf),
];

/// 扩展名 → 已知的魔数族（只追加）。用于 `unsupported` 结果行的“扩展名不符”标志与自动重排。
///
/// 文本类扩展名不在这里（文本类之间不算不符）。同一扩展名只属于一个族；一个族可以有多个扩展名。
/// ZIP 与 OLE 按细分后的族登记（见模块说明）。
pub(crate) const EXTENSION_FAMILIES: &[(&str, MagicFamily)] = &[
    // 压缩格式（各自的魔数族）
    ("zip", MagicFamily::Zip),
    ("zipx", MagicFamily::Zip),
    ("jar", MagicFamily::Zip),
    ("war", MagicFamily::Zip),
    ("ear", MagicFamily::Zip),
    ("epub", MagicFamily::Zip),
    ("xlsx", MagicFamily::Zip),
    ("xlsm", MagicFamily::Zip),
    ("xlsb", MagicFamily::Zip),
    ("ods", MagicFamily::Zip),
    ("vsdx", MagicFamily::Zip),
    ("ofd", MagicFamily::Zip),
    ("gz", MagicFamily::Gzip),
    ("tgz", MagicFamily::Gzip),
    ("taz", MagicFamily::Gzip),
    ("bz2", MagicFamily::Bzip2),
    ("tbz", MagicFamily::Bzip2),
    ("tbz2", MagicFamily::Bzip2),
    ("xz", MagicFamily::Xz),
    ("txz", MagicFamily::Xz),
    ("7z", MagicFamily::SevenZip),
    ("rar", MagicFamily::Rar),
    ("tar", MagicFamily::Tar),
    // ZIP 细分（容器种类认出；细分后以 unsupported 结束时核心按它算不符）
    ("docx", MagicFamily::Docx),
    ("docm", MagicFamily::Docx),
    ("dotx", MagicFamily::Docx),
    ("dotm", MagicFamily::Docx),
    ("pptx", MagicFamily::Pptx),
    ("pptm", MagicFamily::Pptx),
    ("ppsx", MagicFamily::Pptx),
    ("potx", MagicFamily::Pptx),
    ("odt", MagicFamily::Odt),
    ("ott", MagicFamily::Odt),
    ("odp", MagicFamily::Odp),
    ("otp", MagicFamily::Odp),
    ("apk", MagicFamily::Apk),
    ("apks", MagicFamily::Xapk),
    ("xapk", MagicFamily::Xapk),
    ("aab", MagicFamily::Aab),
    ("ipa", MagicFamily::Ipa),
    ("hap", MagicFamily::Hap),
    ("wxapkg", MagicFamily::Wxapkg),
    // OLE：细分族（暂不支持的几类与加密 Office），其余保持 ole
    ("doc", MagicFamily::Doc),
    ("dot", MagicFamily::Doc),
    ("wps", MagicFamily::Doc),
    ("ppt", MagicFamily::Ppt),
    ("dps", MagicFamily::Ppt),
    ("vsd", MagicFamily::Vsd),
    ("xls", MagicFamily::Ole),
    ("xlt", MagicFamily::Ole),
    ("et", MagicFamily::Ole),
    ("msg", MagicFamily::Ole),
    ("msi", MagicFamily::Ole),
    // PDF、RTF
    ("pdf", MagicFamily::Pdf),
    ("rtf", MagicFamily::Rtf),
    // 图片
    ("png", MagicFamily::Png),
    ("jpg", MagicFamily::Jpeg),
    ("jpeg", MagicFamily::Jpeg),
    ("gif", MagicFamily::Gif),
    ("bmp", MagicFamily::Bmp),
    ("tif", MagicFamily::Tiff),
    ("tiff", MagicFamily::Tiff),
    ("webp", MagicFamily::Webp),
    // 数据库、可执行文件、抓包
    ("db", MagicFamily::Sqlite),
    ("sqlite", MagicFamily::Sqlite),
    ("sqlite3", MagicFamily::Sqlite),
    ("mdb", MagicFamily::Mdb),
    ("exe", MagicFamily::Pe),
    ("dll", MagicFamily::Pe),
    ("sys", MagicFamily::Pe),
    ("so", MagicFamily::Elf),
    ("pcap", MagicFamily::Pcap),
    ("pcapng", MagicFamily::Pcapng),
];

#[allow(
    dead_code,
    reason = "切片 5 第 0 步冻结的接口，还没有接入；第一波的各轨道接入时去掉"
)]
/// `text` 种类验魔数后以 `redirect` 结束的二进制族（D51 第 4 点）：核心的改派目标查 [`FAMILY_TABLE`]；没有登记种类的族任务记
/// `unsupported`。其余二进制族（PE、ELF、SQLite、mdb、pcap 与一切认不出的）由 `text` 种类自己做字符串兜底，核心不会收到它们的
/// `redirect`；收到了也按同样规则处理（没有登记种类 → `unsupported`）。
///
/// 切片 5 起表里的族都登记到了 `container`，切片 6 起图片登记到了 `image`，切片 7 起 PDF 登记到了 `pdf`（RTF 除外：
/// 附录 B 的 P1“待评测”）。
pub(crate) const REDIRECT_FAMILIES: &[MagicFamily] = &[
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
];

/// 扩展名 → 种类。查 [`EXTENSION_TABLE`]，查不到用 [`DEFAULT_KIND`]。`extension` 必须已规范化（[`normalize_extension`]）。
/// 纯字符串比较，不看内容。
pub(crate) fn kind_for_extension(extension: Option<&str>) -> WorkerKind {
    extension
        .and_then(|extension| {
            EXTENSION_TABLE
                .iter()
                .find(|(known, _)| *known == extension)
                .map(|(_, kind)| kind.clone())
        })
        .unwrap_or(DEFAULT_KIND)
}

/// 文本类的扩展名（只追加）：声明成这些而识别出二进制族时不符（D52 第 7 点：`.txt` 实为 PDF）。文本类**之间**不算不符
/// （`.conf` 里是 JSON 按 JSON 解析，不标记）。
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
];

/// 族 → 种类的改派表（只追加）。只登记解析器已经能处理的族（见模块说明的“一个族只登记在它的解析器已经能处理它的时候”）：
/// 切片 5 的容器类格式都改派到 [`WorkerKind::Container`]。切片 6、7 登记图片、PDF、Office 的种类时在这里加行，
/// 例如 `(MagicFamily::Docx, WorkerKind::Office)`，D51 第 6 点的自动重排随即对它们生效。
pub(crate) const FAMILY_TABLE: &[(&MagicFamily, WorkerKind)] = &[
    (&MagicFamily::Zip, WorkerKind::Container),
    (&MagicFamily::Ole, WorkerKind::Container),
    (&MagicFamily::SevenZip, WorkerKind::Container),
    (&MagicFamily::Rar, WorkerKind::Container),
    (&MagicFamily::Tar, WorkerKind::Container),
    (&MagicFamily::Gzip, WorkerKind::Container),
    (&MagicFamily::Bzip2, WorkerKind::Container),
    (&MagicFamily::Xz, WorkerKind::Container),
    (&MagicFamily::Wxapkg, WorkerKind::Container),
    // 切片 6：图片（ADR-0037 D71 第 1 点）。此前记 unsupported 的图片文档在下次 parse run 时按 D51 第 6 点自动重排。
    (&MagicFamily::Png, WorkerKind::Image),
    (&MagicFamily::Jpeg, WorkerKind::Image),
    (&MagicFamily::Gif, WorkerKind::Image),
    (&MagicFamily::Bmp, WorkerKind::Image),
    (&MagicFamily::Tiff, WorkerKind::Image),
    (&MagicFamily::Webp, WorkerKind::Image),
    // 切片 7：Office 与 WPS 文档（ADR-0038 D87 第 2 点）。此前记 unsupported 的这几族在下次 parse run 时自动重排。
    (&MagicFamily::Docx, WorkerKind::Container),
    (&MagicFamily::Pptx, WorkerKind::Container),
    (&MagicFamily::Doc, WorkerKind::Container),
    (&MagicFamily::Ppt, WorkerKind::Container),
    // 切片 7：PDF（ADR-0038 D81 第 3 点、D87 第 2 点）。此前记 unsupported 的 PDF 在下次 parse run 时自动重排。
    (&MagicFamily::Pdf, WorkerKind::Pdf),
];

/// `MagicFamily` 的全部成员（契约枚举只追加；新增成员时在这里补一行，测试核对 [`REDIRECT_FAMILIES`] 都在其中且没有重复）。
/// `unsupported` 的自动重排（D51 第 6 点）按它逐族查“这个族现在有没有种类”。
pub(crate) const ALL_FAMILIES: &[MagicFamily] = &[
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
    MagicFamily::Sqlite,
    MagicFamily::Pe,
    MagicFamily::Elf,
    MagicFamily::Pcap,
    MagicFamily::Pcapng,
    MagicFamily::Text,
    // 切片 5 追加（ADR-0036 D60 第 5、6 点、D66、D70）
    MagicFamily::Docx,
    MagicFamily::Pptx,
    MagicFamily::Odt,
    MagicFamily::Odp,
    MagicFamily::Doc,
    MagicFamily::Ppt,
    MagicFamily::Vsd,
    MagicFamily::EncryptedOffice,
    MagicFamily::Apk,
    MagicFamily::Aab,
    MagicFamily::Xapk,
    MagicFamily::Ipa,
    MagicFamily::Hap,
    MagicFamily::Wxapkg,
    MagicFamily::Kdbx,
    MagicFamily::Evtx,
    MagicFamily::Jks,
    MagicFamily::Pgp,
    MagicFamily::Mdb,
];

/// 魔数族 → 已登记的种类及其容器类属性（规范第 7.5 节的改派目标）。没有登记为 `None`。查 [`FAMILY_TABLE`]，
/// 再按核心的种类登记确认那个种类确实存在（容器类属性取自登记）。
pub(crate) fn kind_for_family(family: MagicFamily) -> Option<(WorkerKind, bool)> {
    let kind = FAMILY_TABLE
        .iter()
        .find(|(known, _)| **known == family)
        .map(|(_, kind)| kind.clone())?;
    kind_spec(&kind).map(|spec| (kind, spec.container))
}

/// 扩展名 → 已知的魔数族（[`EXTENSION_FAMILIES`]）。文本类与不认识的扩展名为 `None`。
pub(crate) fn family_for_extension(extension: Option<&str>) -> Option<MagicFamily> {
    extension.and_then(|extension| {
        EXTENSION_FAMILIES
            .iter()
            .find(|(known, _)| *known == extension)
            .map(|(_, family)| *family)
    })
}

/// 从文件名取扩展名并规范化：最后一个点之后、小写 ASCII 字母与数字、1–16 个字符；不合格（没有扩展名、太长、含其他字符、
/// 以点开头且没有其他点）为 `None`。不做任何内容判断。
///
/// 生产用的是 `modules::ingest::parse_input` 里按同一规则写的那一份（ingest 不能依赖 parse）；这里的一份现在只被测试用来
/// 核对表里的扩展名已是规范化形式，切片 5、7 登记种类时核心按它查表。
#[cfg_attr(
    not(test),
    allow(dead_code, reason = "切片 5、7 登记种类时用；现在只有测试核对分派表")
)]
pub(crate) fn normalize_extension(file_name: &str) -> Option<String> {
    let base = file_name.rsplit(['/', '\\']).next().unwrap_or(file_name);
    let (stem, extension) = base.rsplit_once('.')?;
    if stem.is_empty() || extension.is_empty() || extension.len() > FORMAT_HINT_MAX_LEN {
        return None;
    }
    let lowered = extension.to_ascii_lowercase();
    lowered
        .bytes()
        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        .then_some(lowered)
}

/// “扩展名不符”标志（D51 第 5 点、D52 第 7 点）给没有 IR 的结果行用：声明的扩展名属于某个已知族，而识别出的是另一个族；
/// 或者声明的是文本类的扩展名（[`TEXT_EXTENSIONS`]），而识别出的是二进制族（`.txt` 实为 PDF）。声明的是不认识的扩展名时
/// 不符为假。文本类之间不算不符（这个函数只在二进制族的结果行上调用）。
pub(crate) fn extension_mismatch(declared: Option<&str>, detected_family: MagicFamily) -> bool {
    let Some(declared) = declared else {
        return false;
    };
    match family_for_extension(Some(declared)) {
        Some(known) => known != detected_family,
        None => TEXT_EXTENSIONS.contains(&declared),
    }
}

/// 用户指定按表格读的（D201）：worker 是按换过的格式提示比的，这里拿文件真实的扩展名重新比，规则与 worker 相同。
/// `detected` 是 IR 头里的格式名：细分到格式的按它所在的族比，认不出的二进制说不上不符。
pub(crate) fn declared_mismatch(declared: Option<&str>, detected: &str) -> bool {
    let family = match detected {
        "unknown" => return false,
        "xlsx" | "ods" | "vsdx" | "ofd" => Some(MagicFamily::Zip),
        "xls" | "msg" => Some(MagicFamily::Ole),
        // 整体加密的 Office 2007+ 带着原来的扩展名是正常情形，其余按 OLE 比。
        "encrypted_office" => match (declared, family_for_extension(declared)) {
            (_, Some(MagicFamily::Docx | MagicFamily::Pptx))
            | (Some("xlsx" | "xlsm" | "xlsb"), _) => return false,
            _ => Some(MagicFamily::Ole),
        },
        name => serde_json::from_value(serde_json::Value::from(name)).ok(),
    };
    match family {
        Some(family) if family != MagicFamily::Text => extension_mismatch(declared, family),
        // 识别为文本而声明成二进制格式（`.pdf` 实为文本）。
        _ => family_for_extension(declared).is_some(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: PRS-002（D201：指定按表格读时，不符与否看真实的扩展名，两个方向都要对）
    #[test]
    fn prs_002_a_chosen_reading_is_compared_by_the_declared_extension() {
        for (declared, detected, expected) in [
            (Some("zip"), "zip", false),
            (Some("xlsx"), "xlsx", false),
            (Some("doc"), "doc", false),
            (Some("docx"), "encrypted_office", false),
            (Some("xlsx"), "encrypted_office", false),
            (Some("txt"), "encrypted_office", true),
            (Some("txt"), "zip", true),
            (Some("txt"), "seven_zip", true),
            (Some("zip"), "docx", true),
            (Some("pdf"), "tsv", true),
            (Some("zip"), "text", true),
            (Some("txt"), "tsv", false),
            (Some("log"), "tsv", false),
            (None, "zip", false),
            (None, "tsv", false),
            (Some("zip"), "unknown", false),
        ] {
            assert_eq!(
                declared_mismatch(declared, detected),
                expected,
                "{declared:?} {detected}"
            );
        }
    }

    // REQ: PRS-002
    #[test]
    fn prs_002_extension_tables_are_consistent_and_everything_defaults_to_text() {
        let mut seen = std::collections::BTreeSet::new();
        for (extension, family) in EXTENSION_FAMILIES {
            assert!(seen.insert(*extension), "扩展名重复：{extension}");
            assert_eq!(
                normalize_extension(&format!("a.{extension}")).as_deref(),
                Some(*extension),
                "表里的扩展名必须已是规范化形式：{extension}"
            );
            assert!(serde_json::to_value(family).is_ok());
        }
        // 两张表可以有同一个扩展名（`zip` 派给 container，族是 zip）；各自内部不重复。
        let mut kinds = std::collections::BTreeSet::new();
        for (extension, kind) in EXTENSION_TABLE {
            assert!(kinds.insert(*extension), "扩展名重复：{extension}");
            assert_eq!(
                normalize_extension(&format!("a.{extension}")).as_deref(),
                Some(*extension)
            );
            assert_ne!(*kind, WorkerKind::Selfcheck);
        }
        // 容器类格式直接派给 container；PDF 派给 pdf；查不到的（含文本类）落到缺省的 text
        for extension in [
            "zip", "7z", "docx", "xlsx", "msg", "vsdx", "apk", "wxapkg", "doc", "msi",
        ] {
            assert_eq!(
                kind_for_extension(Some(extension)),
                WorkerKind::Container,
                "{extension}"
            );
        }
        assert_eq!(kind_for_extension(Some("pdf")), WorkerKind::Pdf);
        for extension in [None, Some("txt"), Some("html"), Some("evtx"), Some("zzz")] {
            assert_eq!(
                kind_for_extension(extension),
                WorkerKind::Text,
                "{extension:?}"
            );
        }
        assert_eq!(DEFAULT_KIND, WorkerKind::Text);
    }

    #[test]
    fn prs_002_normalize_extension_is_a_pure_string_operation() {
        assert_eq!(normalize_extension("报告.txt").as_deref(), Some("txt"));
        assert_eq!(normalize_extension("A.TXT").as_deref(), Some("txt"));
        assert_eq!(
            normalize_extension("D:\\资料\\a.b.JSON").as_deref(),
            Some("json")
        );
        assert_eq!(normalize_extension(".env"), None, "点文件没有扩展名");
        assert_eq!(normalize_extension("a."), None);
        assert_eq!(normalize_extension(&format!("a.{}", "x".repeat(17))), None);
        assert_eq!(
            normalize_extension("a.t×t"),
            None,
            "非 ASCII 字母与数字不合格"
        );
        assert_eq!(normalize_extension("archive.tar.gz").as_deref(), Some("gz"));
    }

    // REQ: PRS-002（扩展名不符，D52 第 7 点）
    #[test]
    fn prs_002_extension_mismatch_only_across_known_families() {
        assert!(
            extension_mismatch(Some("txt"), MagicFamily::Pdf),
            ".txt 实为 PDF"
        );
        assert!(
            extension_mismatch(Some("pdf"), MagicFamily::Zip),
            ".pdf 实为 ZIP"
        );
        assert!(
            !extension_mismatch(Some("docx"), MagicFamily::Docx),
            ".docx 认出 docx：细分后的族，不算不符"
        );
        assert!(
            !extension_mismatch(Some("zip"), MagicFamily::Zip),
            "普通压缩包"
        );
        assert!(
            extension_mismatch(Some("docx"), MagicFamily::Zip),
            "声明 docx 而容器种类按普通压缩包展开（细分行只在 unsupported 时写）：不符"
        );
        assert!(
            extension_mismatch(Some("zip"), MagicFamily::Docx),
            ".zip 里其实是 docx：不符"
        );
        assert!(
            extension_mismatch(Some("txt"), MagicFamily::EncryptedOffice),
            ".txt 实为加密的 Office：不符"
        );
        assert!(
            !extension_mismatch(None, MagicFamily::Pdf),
            "没有扩展名不算不符"
        );
        assert!(
            !extension_mismatch(Some("zzz"), MagicFamily::Pdf),
            "不认识的扩展名不算不符"
        );
        assert!(
            extension_mismatch(Some("json"), MagicFamily::Zip),
            "声明成文本而实为二进制族也不符"
        );
        // 文本类内部不算不符：文本族不是二进制族，这个函数只在二进制族的结果行上调用
        assert_eq!(family_for_extension(Some("conf")), None);
        assert_eq!(family_for_extension(Some("json")), None);
        for family in REDIRECT_FAMILIES {
            assert!(
                EXTENSION_FAMILIES.iter().any(|(_, known)| known == family),
                "{family:?}"
            );
        }
        // 契约里 MagicFamily 的成员数；新增成员时同步
        assert_eq!(
            ALL_FAMILIES.len(),
            41,
            "22 个切片 3、4 的族加 19 个切片 5 的族"
        );
        for (index, family) in ALL_FAMILIES.iter().enumerate() {
            assert!(
                !ALL_FAMILIES[..index].contains(family),
                "成员重复：{family:?}"
            );
            assert!(serde_json::to_value(family).is_ok(), "{family:?} 能序列化");
        }
        for family in REDIRECT_FAMILIES {
            assert!(ALL_FAMILIES.contains(family), "{family:?}");
        }
        // 切片 7 起 FAMILY_TABLE 还登记了容器细分出的 Office 族（容器以 `unsupported` 结束时报的族，D51 第 6 点的自动重排按它查）。
        let office = [
            MagicFamily::Docx,
            MagicFamily::Pptx,
            MagicFamily::Doc,
            MagicFamily::Ppt,
        ];
        for (known, _) in FAMILY_TABLE {
            assert!(ALL_FAMILIES.contains(known), "{known:?}");
            assert!(
                REDIRECT_FAMILIES.contains(known) || office.contains(known),
                "{known:?}"
            );
        }
        // 切片 5：容器类格式改派到 container（容器类）；切片 6：图片改派到 image（非容器类）；切片 7：PDF 改派到 pdf
        // （容器类：附件回传子文件）；其余族还没有种类
        let images = [
            MagicFamily::Png,
            MagicFamily::Jpeg,
            MagicFamily::Gif,
            MagicFamily::Bmp,
            MagicFamily::Tiff,
            MagicFamily::Webp,
        ];
        for family in ALL_FAMILIES {
            let registered = FAMILY_TABLE.iter().any(|(known, _)| *known == family);
            let expected = if images.contains(family) {
                Some((WorkerKind::Image, false))
            } else if *family == MagicFamily::Pdf {
                Some((WorkerKind::Pdf, true))
            } else {
                registered.then_some((WorkerKind::Container, true))
            };
            assert_eq!(kind_for_family(*family), expected, "{family:?}");
        }
        for family in images {
            let extensions: Vec<&str> = EXTENSION_FAMILIES
                .iter()
                .filter(|(_, known)| *known == family)
                .map(|(extension, _)| *extension)
                .collect();
            assert!(!extensions.is_empty(), "{family:?}");
            for extension in extensions {
                assert_eq!(
                    kind_for_extension(Some(extension)),
                    WorkerKind::Image,
                    "{extension}"
                );
            }
        }
        // 解析器还没落地的细分族不得登记（odt、odp、vsd 等）；登记了会让 unsupported 的文档每次 parse run 都被重排
        for family in office {
            assert_eq!(
                kind_for_family(family),
                Some((WorkerKind::Container, true)),
                "{family:?}"
            );
        }
        assert_eq!(
            kind_for_family(MagicFamily::Rtf),
            None,
            "rtf 仍不登记（附录 B 的 P1“待评测”）"
        );
        for family in [
            MagicFamily::Odt,
            MagicFamily::Odp,
            MagicFamily::Vsd,
            MagicFamily::EncryptedOffice,
            MagicFamily::Apk,
            MagicFamily::Aab,
            MagicFamily::Xapk,
            MagicFamily::Ipa,
            MagicFamily::Hap,
        ] {
            assert!(!EXTENSION_FAMILIES.iter().any(|(_, known)| *known == family
                && matches!(*known, MagicFamily::Zip | MagicFamily::Ole)));
            assert_eq!(kind_for_family(family), None, "{family:?}");
        }
    }
}
