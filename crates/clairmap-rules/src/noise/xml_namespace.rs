//! XML 的命名空间与 Schema 位置被当成网址、域名或网址里的路径 → [`NoiseVerdict::Suppress`]（ADR-0039 D98 第 2 点“结构性噪声”）。
//!
//! `xmlns="http://maven.apache.org/POM/4.0.0"`、`xmlns:android="http://schemas.android.com/apk/res/android"`、
//! `xsi:schemaLocation`、`xsi:noNamespaceSchemaLocation` 等属性里的地址也不是客户资产的证据。
//! 只按 XML 解析器生成的属性键（末段带 `@`）判：正文、普通配置键、仓库地址均不受影响。

use super::{NoiseContext, NoiseFilter, NoiseVerdict, suppress};
use clairmap_contracts::ir::BlockKind;
use clairmap_contracts::ontology::EntityType;

pub(crate) static XML_NAMESPACE_URI: XmlNamespaceUri = XmlNamespaceUri;

pub(crate) const NAME: &str = "xml_namespace_uri";

pub(crate) struct XmlNamespaceUri;

impl NoiseFilter for XmlNamespaceUri {
    fn name(&self) -> &'static str {
        NAME
    }

    fn judge(&self, ctx: &NoiseContext<'_>) -> NoiseVerdict {
        // 网址里再抽出的路径（`web.path-in-url` 的 WebPath）与网址、域名一样，都是同一个命名空间地址的一部分。
        if !matches!(
            ctx.entity_type,
            EntityType::Url | EntityType::Domain | EntityType::WebPath
        ) {
            return NoiseVerdict::Keep;
        }
        match ctx.block_kind {
            BlockKind::KeyValue { key } if is_namespace_key(key) => suppress(NAME),
            _ => NoiseVerdict::Keep,
        }
    }
}

/// XML worker 把完整的属性名放在键路径末段的 `@` 后（含命名空间前缀）。
fn is_namespace_key(key: &str) -> bool {
    let Some((_, attr)) = key.rsplit_once(".@") else {
        return false;
    };
    attr == "xmlns"
        || attr.strip_prefix("xmlns:").is_some_and(|ns| !ns.is_empty())
        || matches!(
            attr.rsplit(':').next().unwrap_or_default(),
            "targetNamespace" | "schemaLocation" | "noNamespaceSchemaLocation"
        )
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::ir::BlockKind;

    use super::*;

    fn judge(entity_type: EntityType, value: &str, kind: &BlockKind) -> NoiseVerdict {
        XML_NAMESPACE_URI.judge(&NoiseContext {
            occurrence: None,
            entity_type,
            value,
            line: value,
            block_kind: kind,
            exclusions: &[],
        })
    }

    #[test]
    fn xml_namespace_uris_in_attributes_are_suppressed() {
        // REQ: EXT-008
        assert_eq!(
            judge(
                EntityType::Url,
                "http://www.w3.org/2001/XMLSchema-instance",
                &BlockKind::KeyValue {
                    key: "project[0].@xmlns:xsi".to_string()
                }
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Domain,
                "maven.apache.org",
                &BlockKind::KeyValue {
                    key: "project[0].@xsi:schemaLocation".to_string()
                }
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Url,
                "http://schemas.android.com/apk/res/android",
                &BlockKind::KeyValue {
                    key: "manifest[0].@xmlns:android".to_string()
                }
            ),
            NoiseVerdict::Suppress
        );
        // 仓库地址、正文里的网址不压
        assert_eq!(
            judge(
                EntityType::Url,
                "https://nexus.example.test/repository/public/",
                &BlockKind::KeyValue {
                    key: "project[0].repositories[0].repository[0].url[0]".to_string()
                }
            ),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(
                EntityType::Url,
                "https://www.w3.org/2001/XMLSchema-instance",
                &BlockKind::Paragraph
            ),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(
                EntityType::Ip,
                "192.0.2.1",
                &BlockKind::KeyValue {
                    key: "config[0].@xmlns".to_string()
                }
            ),
            NoiseVerdict::Keep
        );
    }
}
