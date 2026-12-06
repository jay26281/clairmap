//! ZIP 与 OLE 的细分（ADR-0036 D60 第 5、6 点、D64、D70）：只看条目名 / 流名，不看内容；纯函数，不做 I/O。
//!
//! 细分决定三件事：交给哪个解析器、本版不支持时 `done.redirect_to` 报哪个[`MagicFamily`]（核心写进结果行的 `detected`，
//! 并据此算“扩展名不符”与 D51 第 6 点的自动重排）、以及成员名按什么编码解码（[`crate::kinds::text::encoding`] 的判定）。
//!
//! [`zip_subtype`] 只看名字，看不到 `mimetype` 条目的内容：ODF 的三个子类型由调用方读出那个条目的内容后交给
//! [`odf_subtype`] 判定（规则 1）。

use clairmap_contracts::worker::MagicFamily;

/// ZIP 容器的细分类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ZipSubtype {
    /// Word 2007+（`word/document.xml` 或 `word/` 下的条目）。本版没有解析器 → `unsupported`，报 [`MagicFamily::Docx`]。
    Docx,
    /// PowerPoint 2007+（`ppt/presentation.xml` 或 `ppt/` 下的条目）。`unsupported`，报 [`MagicFamily::Pptx`]。
    Pptx,
    /// Excel 2007+（`xl/workbook.xml` 或 `xl/` 下的条目）。交给 `clairmap.workbook`。
    Xlsx,
    /// ODF 文本文档（无压缩的 `mimetype` 条目为 `application/vnd.oasis.opendocument.text`）。`unsupported`，报
    /// [`MagicFamily::Odt`]。
    Odt,
    /// ODF 演示文稿（`…presentation`）。`unsupported`，报 [`MagicFamily::Odp`]。
    Odp,
    /// ODF 电子表格（`…spreadsheet`）。交给 `clairmap.workbook`。
    Ods,
    /// Visio 2013+（`visio/document.xml`）。交给 `clairmap.visio`。
    Vsdx,
    /// OFD（`OFD.xml`）。交给 `clairmap.ofd`。
    Ofd,
    /// Android 安装包（根目录的 `AndroidManifest.xml`）。交给 `clairmap.app`。
    Apk,
    /// Android App Bundle（`base/manifest/AndroidManifest.xml` 或 `BundleConfig.pb`）。交给 `clairmap.app`。
    Aab,
    /// 拆分安装包（根目录多个 `*.apk`，或 `manifest.json` 与 `*.apk`）。交给 `clairmap.app`。
    Xapk,
    /// iOS 应用包（`Payload/` 下有 `*.app/` 目录）。交给 `clairmap.app`。
    Ipa,
    /// 鸿蒙应用包（`module.json` 或 `config.json`）。交给 `clairmap.app`。
    Hap,
    /// 其余 ZIP：交给 `clairmap.archive`（jar、war、ear、epub 也走这里，D60 第 7 点）。
    Generic,
}

impl ZipSubtype {
    /// 本版不支持、以 `unsupported` 结束时回报的细分族；有解析器或普通 ZIP 为 `None`（报 `zip`）。
    pub(crate) fn unsupported_family(self) -> Option<MagicFamily> {
        match self {
            ZipSubtype::Docx => Some(MagicFamily::Docx),
            ZipSubtype::Pptx => Some(MagicFamily::Pptx),
            ZipSubtype::Odt => Some(MagicFamily::Odt),
            ZipSubtype::Odp => Some(MagicFamily::Odp),
            _ => None,
        }
    }

    /// 供 `magic::extension_mismatch` 比对的魔数族：与应用包（`apk` / `aab` / `xapk` / `ipa` / `hap`）在
    /// `magic::extension_family` 里的登记口径一致，避免正常的 `.apk` 等因 `unsupported_family` 为 `None` 被当成 `zip`
    /// 判成扩展名不符。
    pub(crate) fn magic_family(self) -> MagicFamily {
        match self {
            ZipSubtype::Docx => MagicFamily::Docx,
            ZipSubtype::Pptx => MagicFamily::Pptx,
            ZipSubtype::Odt => MagicFamily::Odt,
            ZipSubtype::Odp => MagicFamily::Odp,
            ZipSubtype::Apk => MagicFamily::Apk,
            ZipSubtype::Aab => MagicFamily::Aab,
            ZipSubtype::Xapk => MagicFamily::Xapk,
            ZipSubtype::Ipa => MagicFamily::Ipa,
            ZipSubtype::Hap => MagicFamily::Hap,
            ZipSubtype::Xlsx
            | ZipSubtype::Ods
            | ZipSubtype::Vsdx
            | ZipSubtype::Ofd
            | ZipSubtype::Generic => MagicFamily::Zip,
        }
    }
}

/// OLE 复合文档的细分类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum OleSubtype {
    /// Word 97–2003（`WordDocument` 流；WPS 的 `.wps` 同）。`unsupported`，报 [`MagicFamily::Doc`]。
    Doc,
    /// PowerPoint 97–2003（`PowerPoint Document` 流；`.dps` 同）。`unsupported`，报 [`MagicFamily::Ppt`]。
    Ppt,
    /// Excel 97–2003（`Workbook` 或 `Book` 流）。交给 `clairmap.workbook`。
    Xls,
    /// 老版 Visio（`VisioDocument` 流）。`unsupported`，报 [`MagicFamily::Vsd`]。
    Vsd,
    /// Outlook 邮件（`__properties_version1.0` 流）。交给 `clairmap.mail`。
    Msg,
    /// 整体加密的 Office 2007+（`EncryptionInfo` 与 `EncryptedPackage` 流）。交给 [`super::encrypted`]：用候选口令解开，
    /// 明文包按 ZIP 的细分交给 docx / pptx / 工作簿的解析器；都不对是 `password_required`；本版不解的加密方式由
    /// `clairmap.identify` 只识别、`ok` 结束，质量标记 `encrypted`（ADR-0038 D87 第 4 点；原先的 D66 第 9 点只识别）。
    EncryptedOffice,
    /// 其余 OLE（Windows Installer 等）：列出流名、以 `ok` 结束，不产生 `unsupported`（避免每次 `parse run` 重排）。
    Generic,
}

impl OleSubtype {
    /// 本版不支持、以 `unsupported` 结束时回报的细分族；有解析器或普通 OLE 为 `None`（报 `ole`）。
    pub(crate) fn unsupported_family(self) -> Option<MagicFamily> {
        match self {
            OleSubtype::Doc => Some(MagicFamily::Doc),
            OleSubtype::Ppt => Some(MagicFamily::Ppt),
            OleSubtype::Vsd => Some(MagicFamily::Vsd),
            _ => None,
        }
    }
}

/// 由 ZIP 的条目名（解码后的展示形式，任意顺序、可以只给前若干条）判定细分类型。规则：
///
/// 1. 条目名恰好是 `mimetype` 的，按它的内容判 ODF（`application/vnd.oasis.opendocument.text` → [`ZipSubtype::Odt`]、
///    `…presentation` → [`ZipSubtype::Odp`]、`…spreadsheet` → [`ZipSubtype::Ods`]；这个条目必须不压缩、在 64 KiB 内）；
/// 2. `word/` 开头 → Docx；`ppt/` → Pptx；`xl/` → Xlsx；`visio/` → Vsdx；条目 `OFD.xml` → Ofd；
/// 3. 根目录的 `AndroidManifest.xml` → Apk；`base/manifest/AndroidManifest.xml` 或 `BundleConfig.pb` → Aab；
///    `Payload/` 下有 `*.app/` → Ipa；`module.json` 或 `config.json` → Hap；根目录有多个 `*.apk` 或 `manifest.json` → Xapk；
/// 4. 其余 → Generic。判定只看名字，不信任顺序与数量（条目数由调用方按限额截断）。
///
/// 规则 2–4（只看名字）。条目名按原样比较，ASCII 字母不区分大小写（`Word/` 与 `word/` 是同一处）。
pub(crate) fn zip_subtype<'a>(entries: impl Iterator<Item = &'a str>) -> ZipSubtype {
    let mut root_apks = 0_usize;
    let mut root_manifest = false;
    let mut payload_app = false;
    for name in entries {
        let lower = name.to_ascii_lowercase();
        let (root, _) = lower.split_once('/').unwrap_or((lower.as_str(), ""));
        if lower.starts_with("word/") {
            return ZipSubtype::Docx;
        }
        if lower.starts_with("ppt/") {
            return ZipSubtype::Pptx;
        }
        if lower.starts_with("xl/") {
            return ZipSubtype::Xlsx;
        }
        if lower.starts_with("visio/") {
            return ZipSubtype::Vsdx;
        }
        if lower == "ofd.xml" {
            return ZipSubtype::Ofd;
        }
        if lower == "androidmanifest.xml" && !name.contains('/') {
            return ZipSubtype::Apk;
        }
        if lower == "base/manifest/androidmanifest.xml" || lower == "bundleconfig.pb" {
            return ZipSubtype::Aab;
        }
        if lower.starts_with("payload/") && lower.contains(".app/") {
            payload_app = true;
        }
        if lower == "module.json" || lower == "config.json" {
            return ZipSubtype::Hap;
        }
        if !name.contains('/') {
            if root.ends_with(".apk") {
                root_apks = root_apks.saturating_add(1);
            }
            if root == "manifest.json" {
                root_manifest = true;
            }
        }
    }
    if payload_app {
        return ZipSubtype::Ipa;
    }
    if root_apks >= 2 || root_manifest {
        return ZipSubtype::Xapk;
    }
    ZipSubtype::Generic
}

/// 规则 1：ZIP 里 `mimetype` 条目的内容（调用方读出后传入；这个条目按约定不压缩、在 64 KiB 内）→ ODF 的子类型。
/// 末尾的空白与 NUL 先去掉；不是 ODF 的三种类型时为 `None`（按普通 ZIP 处理）。
pub(crate) fn odf_subtype(mimetype: &[u8]) -> Option<ZipSubtype> {
    let text = std::str::from_utf8(mimetype)
        .ok()?
        .trim_end_matches(['\r', '\n', ' ', '\t', '\0']);
    match text {
        "application/vnd.oasis.opendocument.text" => Some(ZipSubtype::Odt),
        "application/vnd.oasis.opendocument.presentation" => Some(ZipSubtype::Odp),
        "application/vnd.oasis.opendocument.spreadsheet" => Some(ZipSubtype::Ods),
        _ => None,
    }
}

/// 由 OLE 的流名判定细分类型。规则：`EncryptionInfo` 与 `EncryptedPackage` 同时出现 → [`OleSubtype::EncryptedOffice`]；
/// `WordDocument` → Doc；`PowerPoint Document` → Ppt；`Workbook` 或 `Book` → Xls；`VisioDocument` → Vsd；
/// `__properties_version1.0` → Msg；其余 → Generic（含 MSI 等：列出流名、`ok` 结束）。
pub(crate) fn ole_subtype<'a>(streams: impl Iterator<Item = &'a str>) -> OleSubtype {
    let mut encryption_info = false;
    let mut encrypted_package = false;
    let mut found = OleSubtype::Generic;
    for name in streams {
        match name {
            "EncryptionInfo" => encryption_info = true,
            "EncryptedPackage" => encrypted_package = true,
            "WordDocument" => found = OleSubtype::Doc,
            "PowerPoint Document" => found = OleSubtype::Ppt,
            "Workbook" | "Book" => found = OleSubtype::Xls,
            "VisioDocument" => found = OleSubtype::Vsd,
            "__properties_version1.0" => found = OleSubtype::Msg,
            _ => {}
        }
    }
    // 整体加密的 Office 2007+ 优先：它里面也可能有别的东西，但这两个流同时出现就是它。
    if encryption_info && encrypted_package {
        return OleSubtype::EncryptedOffice;
    }
    found
}

impl ZipSubtype {
    /// `ir-head.format.detected` 的取值：细分后的格式名；没有细分的普通 ZIP 用魔数族名。
    pub(crate) fn detected_name(self) -> &'static str {
        match self {
            ZipSubtype::Docx => "docx",
            ZipSubtype::Pptx => "pptx",
            ZipSubtype::Xlsx => "xlsx",
            ZipSubtype::Odt => "odt",
            ZipSubtype::Odp => "odp",
            ZipSubtype::Ods => "ods",
            ZipSubtype::Vsdx => "vsdx",
            ZipSubtype::Ofd => "ofd",
            ZipSubtype::Apk => "apk",
            ZipSubtype::Aab => "aab",
            ZipSubtype::Xapk => "xapk",
            ZipSubtype::Ipa => "ipa",
            ZipSubtype::Hap => "hap",
            ZipSubtype::Generic => "zip",
        }
    }
}

impl OleSubtype {
    /// `ir-head.format.detected` 的取值（OLE 侧）。
    pub(crate) fn detected_name(self) -> &'static str {
        match self {
            OleSubtype::Doc => "doc",
            OleSubtype::Ppt => "ppt",
            OleSubtype::Xls => "xls",
            OleSubtype::Vsd => "vsd",
            OleSubtype::Msg => "msg",
            OleSubtype::EncryptedOffice => "encrypted_office",
            OleSubtype::Generic => "ole",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: ING-009（ZIP 的细分只看条目名，ASCII 不分大小写，不依赖顺序；ADR-0036 D60 第 5 点）
    #[test]
    fn ing_009_zip_subtype_is_decided_by_entry_names_only() {
        let of = |names: &[&str]| zip_subtype(names.iter().copied());
        assert_eq!(
            of(&["[Content_Types].xml", "Word/document.xml"]),
            ZipSubtype::Docx
        );
        assert_eq!(of(&["ppt/presentation.xml"]), ZipSubtype::Pptx);
        assert_eq!(
            of(&["xl/workbook.xml", "word/document.xml"]),
            ZipSubtype::Xlsx
        );
        assert_eq!(of(&["visio/document.xml"]), ZipSubtype::Vsdx);
        assert_eq!(of(&["OFD.xml", "Doc_0/Document.xml"]), ZipSubtype::Ofd);
        // 安卓安装包：清单在根目录；放进子目录的同名文件不算
        assert_eq!(of(&["AndroidManifest.xml", "classes.dex"]), ZipSubtype::Apk);
        assert_eq!(of(&["res/AndroidManifest.xml"]), ZipSubtype::Generic);
        assert_eq!(of(&["base/manifest/AndroidManifest.xml"]), ZipSubtype::Aab);
        assert_eq!(of(&["BundleConfig.pb"]), ZipSubtype::Aab);
        assert_eq!(of(&["Payload/Demo.app/Info.plist"]), ZipSubtype::Ipa);
        assert_eq!(of(&["Payload/Demo.app"]), ZipSubtype::Generic);
        assert_eq!(of(&["module.json", "ets/entry.abc"]), ZipSubtype::Hap);
        assert_eq!(of(&["config.json"]), ZipSubtype::Hap);
        assert_eq!(of(&["a.apk", "b.apk"]), ZipSubtype::Xapk);
        assert_eq!(of(&["a.apk", "manifest.json"]), ZipSubtype::Xapk);
        assert_eq!(of(&["a.apk"]), ZipSubtype::Generic);
        assert_eq!(
            of(&["META-INF/MANIFEST.MF", "a/b.txt"]),
            ZipSubtype::Generic
        );
        assert_eq!(of(&[]), ZipSubtype::Generic);
        // 本版不支持的细分报各自的族；有解析器的与普通 ZIP 不报
        assert_eq!(
            ZipSubtype::Docx.unsupported_family(),
            Some(MagicFamily::Docx)
        );
        assert_eq!(ZipSubtype::Odp.unsupported_family(), Some(MagicFamily::Odp));
        assert_eq!(ZipSubtype::Xlsx.unsupported_family(), None);
        assert_eq!(ZipSubtype::Generic.unsupported_family(), None);
        assert_eq!(ZipSubtype::Ods.detected_name(), "ods");
        assert_eq!(ZipSubtype::Generic.detected_name(), "zip");
    }

    // REQ: ING-009（ODF 的三个子类型由 `mimetype` 条目的内容判定，末尾空白与 NUL 不算）
    #[test]
    fn ing_009_odf_subtype_is_decided_by_the_mimetype_entry() {
        assert_eq!(
            odf_subtype(b"application/vnd.oasis.opendocument.text"),
            Some(ZipSubtype::Odt)
        );
        assert_eq!(
            odf_subtype(b"application/vnd.oasis.opendocument.presentation\n"),
            Some(ZipSubtype::Odp)
        );
        assert_eq!(
            odf_subtype(b"application/vnd.oasis.opendocument.spreadsheet \0\0"),
            Some(ZipSubtype::Ods)
        );
        assert_eq!(odf_subtype(b"application/epub+zip"), None);
        assert_eq!(odf_subtype(b""), None);
        assert_eq!(odf_subtype(&[0xFF, 0xFE]), None);
    }

    // REQ: ING-009（OLE 的细分只看流名；整体加密的 Office 2007+ 优先）
    #[test]
    fn ing_009_ole_subtype_is_decided_by_stream_names() {
        let of = |names: &[&str]| ole_subtype(names.iter().copied());
        assert_eq!(of(&["WordDocument", "1Table"]), OleSubtype::Doc);
        assert_eq!(of(&["PowerPoint Document"]), OleSubtype::Ppt);
        assert_eq!(of(&["Workbook"]), OleSubtype::Xls);
        assert_eq!(of(&["Book"]), OleSubtype::Xls);
        assert_eq!(of(&["VisioDocument"]), OleSubtype::Vsd);
        assert_eq!(of(&["__properties_version1.0"]), OleSubtype::Msg);
        assert_eq!(
            of(&["EncryptionInfo", "EncryptedPackage"]),
            OleSubtype::EncryptedOffice
        );
        // 只有一个加密流不算整体加密
        assert_eq!(of(&["EncryptionInfo", "WordDocument"]), OleSubtype::Doc);
        assert_eq!(of(&["EncryptedPackage"]), OleSubtype::Generic);
        assert_eq!(of(&["\u{5c05}SummaryInformation"]), OleSubtype::Generic);
        assert_eq!(OleSubtype::Doc.unsupported_family(), Some(MagicFamily::Doc));
        assert_eq!(OleSubtype::Vsd.unsupported_family(), Some(MagicFamily::Vsd));
        assert_eq!(OleSubtype::EncryptedOffice.unsupported_family(), None);
        assert_eq!(
            OleSubtype::EncryptedOffice.detected_name(),
            "encrypted_office"
        );
    }

    // REQ: PRS-002、PRS-014（应用包细分对应的魔数族与 extension_family 一致：正常的 .apk/.aab/.xapk/.ipa/.hap 不算扩展名不符）
    #[test]
    fn prs_002_zip_subtype_magic_family_matches_app_extensions() {
        use crate::kinds::text::magic;
        for (ext, subtype) in [
            ("apk", ZipSubtype::Apk),
            ("aab", ZipSubtype::Aab),
            ("xapk", ZipSubtype::Xapk),
            ("apks", ZipSubtype::Xapk),
            ("ipa", ZipSubtype::Ipa),
            ("hap", ZipSubtype::Hap),
            ("xlsx", ZipSubtype::Xlsx),
            ("zip", ZipSubtype::Generic),
        ] {
            assert!(
                !magic::extension_mismatch(Some(ext), Some(subtype.magic_family())),
                "{ext} / {subtype:?}"
            );
        }
        assert!(magic::extension_mismatch(
            Some("zip"),
            Some(ZipSubtype::Apk.magic_family())
        ));
        assert!(magic::extension_mismatch(
            Some("apk"),
            Some(ZipSubtype::Generic.magic_family())
        ));
    }
}
