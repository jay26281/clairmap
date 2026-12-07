//! `container` 种类登记的十一个解析器（切片 5 的七个加切片 7 的 docx、pptx、doc、ppt）的 ID 与版本（ADR-0036 D60 第 3 点、D66、D70）。
//!
//! 与核心的 `clairmap-core/src/infra/sandbox/parsers.rs` 是同一张表：worker 不依赖核心，所以两边各写一份，由 ADR 钉住；
//! 核心按自己那份校验 `ir-head.parser`。**版本是独立的整数串，只在输出会变时加一，不用包版本**（块 ID 的输入含它）。
//! `clairmap.identify` 同时登记在 `text` 与 `container` 两个种类下（同一个 ID、同一个版本）。

use clairmap_contracts::ir::ParserInfo;

/// `clairmap.archive`：zip、7z、rar、tar、gzip、bzip2、xz（含 jar、war、ear 这类普通压缩包，D60 第 7 点）。
pub(crate) const ARCHIVE_ID: &str = "clairmap.archive";
pub(crate) const ARCHIVE_VERSION: &str = "1";
/// `clairmap.workbook`：xlsx、xlsm、xlsb、xls、et、ods（D66 第 1 点）。
pub(crate) const WORKBOOK_ID: &str = "clairmap.workbook";
pub(crate) const WORKBOOK_VERSION: &str = "1";
/// `clairmap.mail`：eml、msg、mht / mhtml（D66 第 2 点）。
pub(crate) const MAIL_ID: &str = "clairmap.mail";
pub(crate) const MAIL_VERSION: &str = "1";
/// `clairmap.visio`：vsdx（D66 第 6 点）。
pub(crate) const VISIO_ID: &str = "clairmap.visio";
pub(crate) const VISIO_VERSION: &str = "1";
/// `clairmap.ofd`：ofd（D66 第 6 点）。
pub(crate) const OFD_ID: &str = "clairmap.ofd";
pub(crate) const OFD_VERSION: &str = "1";
/// `clairmap.app`：apk、aab、xapk / apks、ipa、hap、wxapkg（D70）。
pub(crate) const APP_ID: &str = "clairmap.app";
pub(crate) const APP_VERSION: &str = "1";
/// `clairmap.identify`：只识别不解析——整体加密的 Office 文档（OLE 里的 `EncryptedPackage` 流，D66 第 9 点）。
pub(crate) const IDENTIFY_ID: &str = "clairmap.identify";
pub(crate) const IDENTIFY_VERSION: &str = "1";
/// `clairmap.docx`：docx、docm、dotx、dotm（ADR-0038 D81 第 3 点，切片 7）。
pub(crate) const DOCX_ID: &str = "clairmap.docx";
pub(crate) const DOCX_VERSION: &str = "1";
/// `clairmap.pptx`：pptx、pptm、ppsx、potx（切片 7）。
pub(crate) const PPTX_ID: &str = "clairmap.pptx";
pub(crate) const PPTX_VERSION: &str = "1";
/// `clairmap.doc`：doc、dot、wps（OLE 的 `WordDocument` 流，切片 7）。
pub(crate) const DOC_ID: &str = "clairmap.doc";
pub(crate) const DOC_VERSION: &str = "1";
/// `clairmap.ppt`：ppt、pps、dps（OLE 的 `PowerPoint Document` 流，切片 7）。
pub(crate) const PPT_ID: &str = "clairmap.ppt";
pub(crate) const PPT_VERSION: &str = "1";

/// `container` 种类的解析器之一。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ContainerParser {
    Archive,
    Workbook,
    Mail,
    Visio,
    Ofd,
    App,
    Identify,
    Docx,
    Pptx,
    Doc,
    Ppt,
}

impl ContainerParser {
    /// 全部，按登记顺序（测试用）。
    #[cfg(test)]
    pub(crate) const ALL: [ContainerParser; 11] = [
        ContainerParser::Archive,
        ContainerParser::Workbook,
        ContainerParser::Mail,
        ContainerParser::Visio,
        ContainerParser::Ofd,
        ContainerParser::App,
        ContainerParser::Identify,
        ContainerParser::Docx,
        ContainerParser::Pptx,
        ContainerParser::Doc,
        ContainerParser::Ppt,
    ];

    /// `ir-head.parser`。
    pub(crate) fn info(self) -> ParserInfo {
        let (id, version) = match self {
            ContainerParser::Archive => (ARCHIVE_ID, ARCHIVE_VERSION),
            ContainerParser::Workbook => (WORKBOOK_ID, WORKBOOK_VERSION),
            ContainerParser::Mail => (MAIL_ID, MAIL_VERSION),
            ContainerParser::Visio => (VISIO_ID, VISIO_VERSION),
            ContainerParser::Ofd => (OFD_ID, OFD_VERSION),
            ContainerParser::App => (APP_ID, APP_VERSION),
            ContainerParser::Identify => (IDENTIFY_ID, IDENTIFY_VERSION),
            ContainerParser::Docx => (DOCX_ID, DOCX_VERSION),
            ContainerParser::Pptx => (PPTX_ID, PPTX_VERSION),
            ContainerParser::Doc => (DOC_ID, DOC_VERSION),
            ContainerParser::Ppt => (PPT_ID, PPT_VERSION),
        };
        ParserInfo {
            id: id.to_owned(),
            version: version.to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: PRS-008
    #[test]
    fn prs_008_container_parser_ids_and_versions_match_the_registry_in_the_core() {
        for parser in ContainerParser::ALL {
            let info = parser.info();
            assert!(info.id.starts_with("clairmap."), "{}", info.id);
            assert!(
                info.version.bytes().all(|b| b.is_ascii_digit()),
                "版本是整数串：{}",
                info.version
            );
        }
        assert_eq!(ContainerParser::Archive.info().id, "clairmap.archive");
        assert_eq!(ContainerParser::Identify.info().id, "clairmap.identify");
        // 两个种类共用的 clairmap.identify 是同一个 ID 与版本（`text::parsers` 里也有一个）。
        assert_eq!(
            ContainerParser::Identify.info(),
            crate::kinds::text::parsers::TextParser::Identify.info()
        );
    }
}
