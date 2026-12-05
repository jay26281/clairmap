//! `text` 种类登记的解析器的 ID 与版本（切片 4 的四个加切片 5 的八个；ADR-0035 D51 第 2 点、ADR-0036 D66、D70）。
//!
//! 与核心的 `clairmap-core/src/infra/sandbox/parsers.rs` 是同一张表：worker 不依赖核心，所以两边各写一份，由 ADR 钉住；
//! 核心按自己那份校验 `ir-head.parser`。**版本是独立的整数串，只在输出会变时加一，不用包版本**（块 ID 的输入含它）。

use clairmap_contracts::ir::ParserInfo;

/// `clairmap.text`：纯文本、Markdown 等标记文本、日志、源代码与脚本、网络设备配置。
pub(crate) const TEXT_ID: &str = "clairmap.text";
pub(crate) const TEXT_VERSION: &str = "1";
/// `clairmap.config`：json、yaml、toml、xml、ini / cfg / conf、properties、.env、XML 形态的 plist。
pub(crate) const CONFIG_ID: &str = "clairmap.config";
pub(crate) const CONFIG_VERSION: &str = "1";
/// `clairmap.table`：csv、tsv。
pub(crate) const TABLE_ID: &str = "clairmap.table";
pub(crate) const TABLE_VERSION: &str = "1";
/// `clairmap.strings`：未识别格式的字符串兜底。
pub(crate) const STRINGS_ID: &str = "clairmap.strings";
pub(crate) const STRINGS_VERSION: &str = "1";
/// `clairmap.html`：html、htm、xhtml（D66 第 3 点）；`clairmap.mail` 的 HTML 部分复用同一套抽取（[`super::html`]）。
pub(crate) const HTML_ID: &str = "clairmap.html";
pub(crate) const HTML_VERSION: &str = "1";
/// `clairmap.drawio`：drawio、dio（D66 第 6 点）。
pub(crate) const DRAWIO_ID: &str = "clairmap.drawio";
pub(crate) const DRAWIO_VERSION: &str = "1";
/// `clairmap.keys`：PEM、DER、PKCS#8、PKCS#12、JKS / JCEKS、OpenSSH 私钥、PuTTY ppk、known_hosts、authorized_keys（D66 第 4 点）。
pub(crate) const KEYS_ID: &str = "clairmap.keys";
pub(crate) const KEYS_VERSION: &str = "1";
/// `clairmap.connection`：rdp、ovpn、WireGuard 配置、ssh_config、tnsnames.ora（D66 第 5 点）。
pub(crate) const CONNECTION_ID: &str = "clairmap.connection";
pub(crate) const CONNECTION_VERSION: &str = "1";
/// `clairmap.reg`：注册表导出文件（D66 第 8 点）。
pub(crate) const REG_ID: &str = "clairmap.reg";
pub(crate) const REG_VERSION: &str = "1";
/// `clairmap.evtx`：Windows 事件日志（D66 第 7 点）。
pub(crate) const EVTX_ID: &str = "clairmap.evtx";
pub(crate) const EVTX_VERSION: &str = "1";
/// `clairmap.provision`：mobileprovision（D70 第 1 点）。
pub(crate) const PROVISION_ID: &str = "clairmap.provision";
pub(crate) const PROVISION_VERSION: &str = "1";
/// `clairmap.identify`：只识别不解析——KeePass（kdbx）、PGP 加密数据等（D66 第 9 点）；容器种类也登记它。
pub(crate) const IDENTIFY_ID: &str = "clairmap.identify";
pub(crate) const IDENTIFY_VERSION: &str = "1";

/// `text` 种类的解析器之一（切片 4 的四个加切片 5 的八个）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum TextParser {
    Text,
    Config,
    Table,
    Strings,
    Html,
    Drawio,
    Keys,
    Connection,
    Reg,
    Evtx,
    Provision,
    Identify,
}

impl TextParser {
    /// 全部十二个，按登记顺序（与核心的 `TEXT_PARSER_IDS` 同序）。
    pub(crate) const ALL: [TextParser; 12] = [
        TextParser::Text,
        TextParser::Config,
        TextParser::Table,
        TextParser::Strings,
        TextParser::Html,
        TextParser::Drawio,
        TextParser::Keys,
        TextParser::Connection,
        TextParser::Reg,
        TextParser::Evtx,
        TextParser::Provision,
        TextParser::Identify,
    ];

    /// `ir-head.parser`。
    pub(crate) fn info(self) -> ParserInfo {
        let (id, version) = match self {
            TextParser::Text => (TEXT_ID, TEXT_VERSION),
            TextParser::Config => (CONFIG_ID, CONFIG_VERSION),
            TextParser::Table => (TABLE_ID, TABLE_VERSION),
            TextParser::Strings => (STRINGS_ID, STRINGS_VERSION),
            TextParser::Html => (HTML_ID, HTML_VERSION),
            TextParser::Drawio => (DRAWIO_ID, DRAWIO_VERSION),
            TextParser::Keys => (KEYS_ID, KEYS_VERSION),
            TextParser::Connection => (CONNECTION_ID, CONNECTION_VERSION),
            TextParser::Reg => (REG_ID, REG_VERSION),
            TextParser::Evtx => (EVTX_ID, EVTX_VERSION),
            TextParser::Provision => (PROVISION_ID, PROVISION_VERSION),
            TextParser::Identify => (IDENTIFY_ID, IDENTIFY_VERSION),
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
    fn prs_008_parser_ids_and_versions_match_the_registry_in_the_core() {
        for parser in TextParser::ALL {
            let info = parser.info();
            assert!(info.id.starts_with("clairmap."), "{}", info.id);
            assert!(
                info.version.bytes().all(|b| b.is_ascii_digit()),
                "版本是整数串：{}",
                info.version
            );
        }
        assert_eq!(TextParser::Text.info().id, "clairmap.text");
        assert_eq!(TextParser::Strings.info().id, "clairmap.strings");
        assert_eq!(TextParser::ALL.len(), 12);
        // 两个种类共用的 clairmap.identify 是同一个 ID 与版本。
        assert_eq!(
            TextParser::Identify.info(),
            crate::kinds::container::parsers::ContainerParser::Identify.info()
        );
    }
}
