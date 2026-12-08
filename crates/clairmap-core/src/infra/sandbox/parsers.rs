//! 核心的解析器登记（规范 7.1 节的“解析器”声明项；ADR-0035 D51 第 2 点，ADR-0036 D60 第 3 点、D66、D70）。
//!
//! 每个 worker 种类声明它可产出的解析器及版本（`KindSpec.parsers`）；worker 的 `ir-head.parser` 必须是其中之一，
//! 块 ID 的输入含“解析器 ID@版本”（ir.md 第 5 节）。**解析器版本是各自独立的整数串，只在输出会变时加一，不用包版本**：
//! 跟着包版本走的话每次发版全部块 ID 都变。
//!
//! - `text` 种类（切片 4 的四个加切片 5 的八个）：表见 [`TEXT_PARSER_IDS`]、[`text_parsers`]；
//! - `container` 种类（切片 5 新增，切片 7 加 docx、pptx、doc、ppt 四个，ADR-0038 D81 第 3 点）：表见 [`CONTAINER_PARSER_IDS`]、[`container_parsers`]；
//! - `image` 种类（切片 6 新增，ADR-0037 D71）：只有 `clairmap.image`，见 [`image_parsers`]；
//! - `pdf` 种类（切片 7 新增，ADR-0038 D81 第 3 点）：只有 `clairmap.pdf`，见 [`pdf_parsers`]；
//! - `yara` 种类（切片 8 新增，ADR-0039 D92）：不产出 IR，解析器表为空；`classify` 任务的尝试记录记分类器
//!   `clairmap.yara`，见 [`yara_classifier`]。
//!
//! 这里只有 ID 与版本常量，解析逻辑全在 `clairmap-worker`；核心不解析任何内容（红线 2）。`clairmap-worker` 一侧在自己的
//! `kinds/text/parsers.rs` 与 `kinds/container/parsers.rs` 里复制同一组常量（worker 不依赖核心），两处由 ADR 的表钉住。
//!
//! 切片 5 第 0 步只登记常量：worker 里新解析器的函数体还是占位，所以这些解析器现在产不出结果；登记在前，是为了
//! 第一波的各轨道接入时核心一侧不再改动。`clairmap.identify`（只识别不解析：KeePass、整体加密的 Office、PGP）同时登记在
//! 两个种类下：加密的 Office 是 OLE 容器，由容器种类认出（D60 第 5 点），其余由 `text` 种类处理（D66 第 9 点）。

use clairmap_contracts::ir::ParserInfo;

// ---- text 种类：切片 4 ----

/// `clairmap.text`：纯文本、Markdown 等标记文本、日志、源代码与脚本、网络设备配置（D53 第 1 点）。
pub(crate) const PARSER_TEXT_ID: &str = "clairmap.text";
pub(crate) const PARSER_TEXT_VERSION: &str = "1";
/// `clairmap.config`：json、yaml、toml、xml、ini / cfg / conf、properties、.env、XML 形态的 plist（D53 第 2 点）。
pub(crate) const PARSER_CONFIG_ID: &str = "clairmap.config";
pub(crate) const PARSER_CONFIG_VERSION: &str = "1";
/// `clairmap.table`：csv、tsv（D53 第 3 点）。
pub(crate) const PARSER_TABLE_ID: &str = "clairmap.table";
pub(crate) const PARSER_TABLE_VERSION: &str = "1";
/// `clairmap.strings`：未识别格式的字符串兜底（PRS-011，D53 第 4 点）。
pub(crate) const PARSER_STRINGS_ID: &str = "clairmap.strings";
pub(crate) const PARSER_STRINGS_VERSION: &str = "1";

// ---- text 种类：切片 5（ADR-0036 D60 第 3 点、D66、D70）----

/// `clairmap.html`：html、htm、xhtml（D66 第 3 点）；`clairmap.mail` 的 HTML 部分复用同一套抽取。
pub(crate) const PARSER_HTML_ID: &str = "clairmap.html";
pub(crate) const PARSER_HTML_VERSION: &str = "1";
/// `clairmap.drawio`：drawio、dio（D66 第 6 点）。
pub(crate) const PARSER_DRAWIO_ID: &str = "clairmap.drawio";
pub(crate) const PARSER_DRAWIO_VERSION: &str = "1";
/// `clairmap.keys`：PEM、DER、PKCS#8、PKCS#12、JKS / JCEKS、OpenSSH 私钥、PuTTY ppk、known_hosts、authorized_keys（D66 第 4 点）。
pub(crate) const PARSER_KEYS_ID: &str = "clairmap.keys";
pub(crate) const PARSER_KEYS_VERSION: &str = "1";
/// `clairmap.connection`：rdp、ovpn、WireGuard 配置、ssh_config、tnsnames.ora（D66 第 5 点）。
pub(crate) const PARSER_CONNECTION_ID: &str = "clairmap.connection";
pub(crate) const PARSER_CONNECTION_VERSION: &str = "1";
/// `clairmap.reg`：注册表导出文件（D66 第 8 点）。
pub(crate) const PARSER_REG_ID: &str = "clairmap.reg";
pub(crate) const PARSER_REG_VERSION: &str = "1";
/// `clairmap.evtx`：Windows 事件日志（D66 第 7 点）。
pub(crate) const PARSER_EVTX_ID: &str = "clairmap.evtx";
pub(crate) const PARSER_EVTX_VERSION: &str = "1";
/// `clairmap.provision`：mobileprovision（D70 第 1 点）。
pub(crate) const PARSER_PROVISION_ID: &str = "clairmap.provision";
pub(crate) const PARSER_PROVISION_VERSION: &str = "1";
/// `clairmap.identify`：只识别不解析——KeePass（kdbx）、整体加密的 Office 文档、PGP 加密数据等（D66 第 9 点）。
/// 两个种类都登记它。
pub(crate) const PARSER_IDENTIFY_ID: &str = "clairmap.identify";
pub(crate) const PARSER_IDENTIFY_VERSION: &str = "1";

// ---- container 种类：切片 5（ADR-0036 D60 第 1、3 点，D70）----

/// `clairmap.archive`：zip、7z、rar、tar、gzip、bzip2、xz（含 jar、war、ear 这类普通压缩包，D60 第 7 点）。
pub(crate) const PARSER_ARCHIVE_ID: &str = "clairmap.archive";
pub(crate) const PARSER_ARCHIVE_VERSION: &str = "1";
/// `clairmap.workbook`：xlsx、xlsm、xlsb、xls、et、ods（D66 第 1 点）。
pub(crate) const PARSER_WORKBOOK_ID: &str = "clairmap.workbook";
pub(crate) const PARSER_WORKBOOK_VERSION: &str = "1";
/// `clairmap.mail`：eml、msg、mht / mhtml（D66 第 2 点）。
pub(crate) const PARSER_MAIL_ID: &str = "clairmap.mail";
pub(crate) const PARSER_MAIL_VERSION: &str = "1";
/// `clairmap.visio`：vsdx（D66 第 6 点）。
pub(crate) const PARSER_VISIO_ID: &str = "clairmap.visio";
pub(crate) const PARSER_VISIO_VERSION: &str = "1";
/// `clairmap.ofd`：ofd（D66 第 6 点）。
pub(crate) const PARSER_OFD_ID: &str = "clairmap.ofd";
pub(crate) const PARSER_OFD_VERSION: &str = "1";
/// `clairmap.app`：apk、aab、xapk / apks、ipa、hap、wxapkg（D70）。
pub(crate) const PARSER_APP_ID: &str = "clairmap.app";
pub(crate) const PARSER_APP_VERSION: &str = "1";

// ---- container 种类：切片 7（ADR-0038 D81 第 3 点）----

/// `clairmap.docx`：docx、docm、dotx、dotm（含 WPS 存成 OOXML 的 wps）。
pub(crate) const PARSER_DOCX_ID: &str = "clairmap.docx";
pub(crate) const PARSER_DOCX_VERSION: &str = "1";
/// `clairmap.pptx`：pptx、pptm、ppsx、potx（含 WPS 存成 OOXML 的 dps）。
pub(crate) const PARSER_PPTX_ID: &str = "clairmap.pptx";
pub(crate) const PARSER_PPTX_VERSION: &str = "1";
/// `clairmap.doc`：doc、dot、wps（OLE 里的 `WordDocument` 流）。
pub(crate) const PARSER_DOC_ID: &str = "clairmap.doc";
pub(crate) const PARSER_DOC_VERSION: &str = "1";
/// `clairmap.ppt`：ppt、pps、dps（OLE 里的 `PowerPoint Document` 流）。
pub(crate) const PARSER_PPT_ID: &str = "clairmap.ppt";
pub(crate) const PARSER_PPT_VERSION: &str = "1";

// ---- image 种类：切片 6（ADR-0037 D71）----

/// `clairmap.image`：png、jpg / jpeg、bmp、gif、tif / tiff、webp（解码、EXIF、二维码、OCR）。OCR 用的模型另有档案标识
/// （图片块的 `ocr_profile`），换模型不改这里的版本（D73）。
pub(crate) const PARSER_IMAGE_ID: &str = "clairmap.image";
pub(crate) const PARSER_IMAGE_VERSION: &str = "1";

// ---- pdf 种类：切片 7（ADR-0038 D81 第 3 点、D84）----

/// `clairmap.pdf`：pdf（文本层、属性、动作、附件、表单域；扫描页与页内截图的 OCR 见 D85）。OCR 用的模型另有档案标识，
/// 换模型不改这里的版本（同 `clairmap.image`）。
pub(crate) const PARSER_PDF_ID: &str = "clairmap.pdf";
pub(crate) const PARSER_PDF_VERSION: &str = "1";

/// 一个种类的解析器表：ID 与版本成对，顺序即 ADR 表中的顺序。
const TEXT_TABLE: &[(&str, &str)] = &[
    (PARSER_TEXT_ID, PARSER_TEXT_VERSION),
    (PARSER_CONFIG_ID, PARSER_CONFIG_VERSION),
    (PARSER_TABLE_ID, PARSER_TABLE_VERSION),
    (PARSER_STRINGS_ID, PARSER_STRINGS_VERSION),
    (PARSER_HTML_ID, PARSER_HTML_VERSION),
    (PARSER_DRAWIO_ID, PARSER_DRAWIO_VERSION),
    (PARSER_KEYS_ID, PARSER_KEYS_VERSION),
    (PARSER_CONNECTION_ID, PARSER_CONNECTION_VERSION),
    (PARSER_REG_ID, PARSER_REG_VERSION),
    (PARSER_EVTX_ID, PARSER_EVTX_VERSION),
    (PARSER_PROVISION_ID, PARSER_PROVISION_VERSION),
    (PARSER_IDENTIFY_ID, PARSER_IDENTIFY_VERSION),
];

const CONTAINER_TABLE: &[(&str, &str)] = &[
    (PARSER_ARCHIVE_ID, PARSER_ARCHIVE_VERSION),
    (PARSER_WORKBOOK_ID, PARSER_WORKBOOK_VERSION),
    (PARSER_MAIL_ID, PARSER_MAIL_VERSION),
    (PARSER_VISIO_ID, PARSER_VISIO_VERSION),
    (PARSER_OFD_ID, PARSER_OFD_VERSION),
    (PARSER_APP_ID, PARSER_APP_VERSION),
    (PARSER_IDENTIFY_ID, PARSER_IDENTIFY_VERSION),
    (PARSER_DOCX_ID, PARSER_DOCX_VERSION),
    (PARSER_PPTX_ID, PARSER_PPTX_VERSION),
    (PARSER_DOC_ID, PARSER_DOC_VERSION),
    (PARSER_PPT_ID, PARSER_PPT_VERSION),
];

const IMAGE_TABLE: &[(&str, &str)] = &[(PARSER_IMAGE_ID, PARSER_IMAGE_VERSION)];

const PDF_TABLE: &[(&str, &str)] = &[(PARSER_PDF_ID, PARSER_PDF_VERSION)];

fn parsers_of(table: &[(&str, &str)]) -> Vec<ParserInfo> {
    table
        .iter()
        .map(|(id, version)| ParserInfo {
            id: (*id).to_owned(),
            version: (*version).to_owned(),
        })
        .collect()
}

/// `text` 种类的解析器表（切片 4 的四个加切片 5 的八个）。`ParserInfo` 含 `String`，所以是函数而不是常量；
/// `kind_spec(WorkerKind::Text)` 每次调用它得到 `KindSpec.parsers`。
pub(crate) fn text_parsers() -> Vec<ParserInfo> {
    parsers_of(TEXT_TABLE)
}

#[allow(
    dead_code,
    reason = "切片 5 第 0 步冻结的接口，还没有接入；第一波的各轨道接入时去掉"
)]
/// `text` 种类的解析器 ID（与 [`text_parsers`] 同序，测试核对用）。
pub(crate) const TEXT_PARSER_IDS: [&str; 12] = [
    PARSER_TEXT_ID,
    PARSER_CONFIG_ID,
    PARSER_TABLE_ID,
    PARSER_STRINGS_ID,
    PARSER_HTML_ID,
    PARSER_DRAWIO_ID,
    PARSER_KEYS_ID,
    PARSER_CONNECTION_ID,
    PARSER_REG_ID,
    PARSER_EVTX_ID,
    PARSER_PROVISION_ID,
    PARSER_IDENTIFY_ID,
];

/// `container` 种类的解析器表（ADR-0036 D60 第 3 点，加两个种类共用的 `clairmap.identify`）。
pub(crate) fn container_parsers() -> Vec<ParserInfo> {
    parsers_of(CONTAINER_TABLE)
}

#[allow(
    dead_code,
    reason = "切片 5 第 0 步冻结的接口，还没有接入；第一波的各轨道接入时去掉"
)]
/// `container` 种类的解析器 ID（与 [`container_parsers`] 同序，测试核对用）。
pub(crate) const CONTAINER_PARSER_IDS: [&str; 11] = [
    PARSER_ARCHIVE_ID,
    PARSER_WORKBOOK_ID,
    PARSER_MAIL_ID,
    PARSER_VISIO_ID,
    PARSER_OFD_ID,
    PARSER_APP_ID,
    PARSER_IDENTIFY_ID,
    PARSER_DOCX_ID,
    PARSER_PPTX_ID,
    PARSER_DOC_ID,
    PARSER_PPT_ID,
];

/// `image` 种类的解析器表（ADR-0037 D71）。
pub(crate) fn image_parsers() -> Vec<ParserInfo> {
    parsers_of(IMAGE_TABLE)
}

/// `pdf` 种类的解析器表（ADR-0038 D81 第 3 点）。
pub(crate) fn pdf_parsers() -> Vec<ParserInfo> {
    parsers_of(PDF_TABLE)
}

// ---- yara 种类：切片 8（ADR-0039 D92 第 2 点） ----

/// `clairmap.yara`：YARA 分类（`classify` 任务）的标识，写进分类尝试的 `parser_id`。`yara` 种类对文档的原始字节跑 YARA，
/// 不产出 IR，所以它不在任何种类的解析器表里（`KindSpec.parsers` 为空，`ir-head` 永远不会出现）。
pub(crate) const CLASSIFIER_YARA_ID: &str = "clairmap.yara";
/// 分类器版本：命中的语义整体变化时加一（引擎按 YARA 4.5 的语义，ADR-0039 的“调研结论”第 1 点）。
pub(crate) const CLASSIFIER_YARA_VERSION: &str = "1";

/// `yara` 种类的分类器标识（成功的分类尝试记它）。
pub(crate) fn yara_classifier() -> ParserInfo {
    ParserInfo {
        id: CLASSIFIER_YARA_ID.to_owned(),
        version: CLASSIFIER_YARA_VERSION.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: PRS-008（解析器标识与版本）
    #[test]
    fn prs_008_parsers_have_stable_independent_integer_versions() {
        assert_eq!(
            TEXT_PARSER_IDS,
            [
                "clairmap.text",
                "clairmap.config",
                "clairmap.table",
                "clairmap.strings",
                "clairmap.html",
                "clairmap.drawio",
                "clairmap.keys",
                "clairmap.connection",
                "clairmap.reg",
                "clairmap.evtx",
                "clairmap.provision",
                "clairmap.identify",
            ]
        );
        assert_eq!(
            CONTAINER_PARSER_IDS,
            [
                "clairmap.archive",
                "clairmap.workbook",
                "clairmap.mail",
                "clairmap.visio",
                "clairmap.ofd",
                "clairmap.app",
                "clairmap.identify",
                "clairmap.docx",
                "clairmap.pptx",
                "clairmap.doc",
                "clairmap.ppt",
            ]
        );
        assert_eq!(
            image_parsers(),
            vec![ParserInfo {
                id: "clairmap.image".to_owned(),
                version: "1".to_owned(),
            }]
        );
        assert_eq!(
            pdf_parsers(),
            vec![ParserInfo {
                id: "clairmap.pdf".to_owned(),
                version: "1".to_owned(),
            }]
        );
        for parsers in [
            text_parsers(),
            container_parsers(),
            image_parsers(),
            pdf_parsers(),
        ] {
            let mut seen = std::collections::BTreeSet::new();
            for parser in &parsers {
                assert!(
                    parser.version.bytes().all(|b| b.is_ascii_digit()),
                    "解析器版本是整数串，不用包版本：{}",
                    parser.id
                );
                assert!(seen.insert(parser.id.as_str()), "解析器重复：{}", parser.id);
                assert!(parser.id.starts_with("clairmap."), "{}", parser.id);
            }
        }
        assert_eq!(text_parsers().len(), TEXT_PARSER_IDS.len());
        assert_eq!(container_parsers().len(), CONTAINER_PARSER_IDS.len());
        assert_eq!(text_parsers()[0].version, "1");
        // 两个种类共用的只有 clairmap.identify：同一个 ID 在两处的版本一致（同一段代码）。
        let text = text_parsers();
        let container = container_parsers();
        let in_text = text
            .iter()
            .find(|parser| parser.id == PARSER_IDENTIFY_ID)
            .expect("text 登记了 identify");
        let in_container = container
            .iter()
            .find(|parser| parser.id == PARSER_IDENTIFY_ID)
            .expect("container 登记了 identify");
        assert_eq!(in_text, in_container);
        for id in CONTAINER_PARSER_IDS {
            if id != PARSER_IDENTIFY_ID {
                assert!(!TEXT_PARSER_IDS.contains(&id), "{id} 只属于 container");
            }
        }
        assert!(!TEXT_PARSER_IDS.contains(&"clairmap.pdf"));
        assert!(!CONTAINER_PARSER_IDS.contains(&"clairmap.pdf"));
    }
}
