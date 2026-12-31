//! 结构性噪声过滤器（ADR-0039 D98 第 2 点；EXT-008、EXT-012）。
//!
//! 引擎在每个候选收尾时调用 [`filters`]（`engine::session::emit_draft`），先于规范化与示例值：
//!
//! - [`NoiseVerdict::Suppress`]：压掉、不落库，计进 `ExtractStats::suppressed`——形似 IP 的版本号与 OID、形似域名的文件名、
//!   形似端口的时间、包名与类全名、点号连接的代码标识符、git 提交号与校验和、形似 web_path 的文件系统路径、
//!   XML 命名空间里的地址、依赖锁文件里的完整性哈希、代码里的间接引用（函数调用、属性链、变量）；
//! - [`NoiseVerdict::Example`]：保留、打 `example` 标记、置信度封顶 0.3——占位符、排除表里登记的示例值、模板与变量引用、
//!   接口文档的示例字段、顺序串与键盘串形态的长密钥、由常见英文词拼成的标识符；
//! - [`NoiseVerdict::Annotate`]：保留并加属性——公共 DNS 地址的 `scope = special`（平台自有域名的
//!   `scope = platform_owned` 由平台注册表在收尾时加，不在这里）。
//!
//! 每类噪声一个过滤器，[`NoiseFilter::name`] 稳定，用于计数：[`take_suppressed_by_filter`] 取走当前线程上各过滤器
//! 压掉的候选数（评测与测试用，不进引擎的统计）。压掉是“直接不落库”，所以判据从严：拿不准的留给使用者看。
//!
//! 过滤器只看候选的类型、原文、所在的那一行与块的种类（[`NoiseContext`]）。表格单元看不到表头、整块没有换行时“一行”
//! 就是整块——这类上下文压不掉的在各过滤器的说明里写明。

mod code_reference;
mod exclusion;
mod filename_like_domain;
mod fs_path_like_web_path;
mod hash_like_commit;
mod hash_like_identifier;
mod java_package;
mod lockfile_hash;
mod openapi_example;
mod placeholder;
mod sequential_value;
mod tables;
mod template_reference;
mod time_like_port;
mod util;
mod version_like_ip;
mod word_identifier;
mod xml_namespace;

use std::cell::RefCell;
use std::collections::BTreeMap;

use clairmap_contracts::ir::BlockKind;
use clairmap_contracts::ontology::EntityType;

use crate::dict::ExclusionEntry;

pub(crate) use code_reference::CODE_REFERENCE;
pub(crate) use exclusion::EXCLUSION_TABLE;
pub(crate) use filename_like_domain::{FILENAME_LIKE_DOMAIN, is_filename_like_domain};
pub(crate) use fs_path_like_web_path::FS_PATH_LIKE_WEB_PATH;
pub(crate) use hash_like_commit::HASH_LIKE_COMMIT;
pub(crate) use hash_like_identifier::{HASH_LIKE_IDENTIFIER, is_signing_fingerprint_label};
pub(crate) use java_package::JAVA_PACKAGE;
pub(crate) use lockfile_hash::LOCKFILE_HASH;
pub(crate) use openapi_example::OPENAPI_EXAMPLE;
pub(crate) use placeholder::PLACEHOLDER;
pub(crate) use sequential_value::SEQUENTIAL_VALUE;
pub(crate) use template_reference::TEMPLATE_REFERENCE;
pub(crate) use time_like_port::TIME_LIKE_PORT;
pub(crate) use version_like_ip::VERSION_LIKE_IP;
pub(crate) use word_identifier::WORD_IDENTIFIER;
pub(crate) use xml_namespace::XML_NAMESPACE_URI;

/// 过滤器对一个候选的裁决。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoiseVerdict {
    /// 保留。
    Keep,
    /// 压掉、不落库（按规则计数）。
    Suppress,
    /// 保留并标成示例值（置信度封顶 0.3）。
    Example,
    /// 保留并加属性 `name = value`（如公共 DNS 的 `scope = special`）。
    Annotate {
        /// 属性名。
        name: &'static str,
        /// 属性值。
        value: &'static str,
    },
}

/// 一个噪声过滤器。
pub trait NoiseFilter: Send + Sync {
    /// 过滤器的名字（进统计与评测报告）。
    fn name(&self) -> &'static str;

    /// 裁决一个候选。
    fn judge(&self, ctx: &NoiseContext<'_>) -> NoiseVerdict;
}

/// 裁决一个候选时看到的上下文。不实现 `Debug`：块类型与候选的值来自资料（LOG-004）。
#[derive(Clone, Copy)]
pub struct NoiseContext<'a> {
    /// 候选的实体类型。
    pub entity_type: EntityType,
    /// 候选的值（原文）。
    pub value: &'a str,
    /// 候选所在的那一行文本。
    pub line: &'a str,
    /// 只有新增裸值候选提供其在局部行窗口中的准确区间。
    pub occurrence: Option<(usize, usize)>,
    /// 候选所在的块类型（键值块与元数据块带着键名）。
    pub block_kind: &'a BlockKind,
    /// 生效的排除表条目（内置、全局与项目的 `kind = exclusion` 词典，按词典 ID 与词条顺序）。
    pub exclusions: &'a [ExclusionEntry],
}

impl NoiseContext<'_> {
    pub(crate) fn any_occurrence(
        &self,
        value: &str,
        mut predicate: impl FnMut(util::Occurrence<'_>) -> bool,
    ) -> bool {
        match self.occurrence {
            Some((start, end)) => predicate(util::Occurrence {
                before: &self.line[..start],
                after: &self.line[end..],
            }),
            None => util::any_occurrence(self.line, value, predicate),
        }
    }
}

thread_local! {
    /// 当前线程上各过滤器压掉的候选数（只用于评测与测试）。
    static SUPPRESSED_BY: RefCell<BTreeMap<&'static str, u64>> = const { RefCell::new(BTreeMap::new()) };
}

/// 取走当前线程上各过滤器压掉的候选数（按过滤器名排序），取后清零。评测与测试用；引擎的统计在 `ExtractStats`。
pub fn take_suppressed_by_filter() -> Vec<(&'static str, u64)> {
    SUPPRESSED_BY.with(|counts| {
        std::mem::take(&mut *counts.borrow_mut())
            .into_iter()
            .collect()
    })
}

/// 压掉并计数。
pub(crate) fn suppress(filter: &'static str) -> NoiseVerdict {
    SUPPRESSED_BY.with(|counts| *counts.borrow_mut().entry(filter).or_default() += 1);
    NoiseVerdict::Suppress
}

/// 全部内置过滤器，按裁决顺序：先查排除表（数据驱动的压掉、示例与标注），再按噪声类别，最后是占位符。
/// 便宜的、判得准的放前面：形似文件名的域名一眼可辨，先于包名那套启发式；候选一旦被压掉，后面的过滤器就不用跑了。
static FILTERS: &[&dyn NoiseFilter] = &[
    &EXCLUSION_TABLE,
    &VERSION_LIKE_IP,
    &FILENAME_LIKE_DOMAIN,
    &JAVA_PACKAGE,
    &TIME_LIKE_PORT,
    &HASH_LIKE_COMMIT,
    &HASH_LIKE_IDENTIFIER,
    &LOCKFILE_HASH,
    &CODE_REFERENCE,
    &FS_PATH_LIKE_WEB_PATH,
    &XML_NAMESPACE_URI,
    &PLACEHOLDER,
    &TEMPLATE_REFERENCE,
    &OPENAPI_EXAMPLE,
    &SEQUENTIAL_VALUE,
    &WORD_IDENTIFIER,
];

/// 全部内置过滤器，按裁决顺序（见 [`FILTERS`]）。
pub fn filters() -> &'static [&'static dyn NoiseFilter] {
    FILTERS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ext_008_filters_have_distinct_stable_names() {
        // REQ: EXT-008
        let names: Vec<&'static str> = filters().iter().map(|filter| filter.name()).collect();
        assert_eq!(
            names,
            [
                "exclusion_table",
                "version_like_ip",
                "filename_like_domain",
                "java_package",
                "time_like_port",
                "hash_like_commit",
                "hash_like_identifier",
                "lockfile_hash",
                "code_reference",
                "fs_path_like_web_path",
                "xml_namespace_uri",
                "placeholder",
                "template_reference",
                "openapi_example",
                "sequential_value",
                "word_identifier",
            ]
        );
    }

    #[test]
    fn ext_008_suppressed_counts_are_per_thread() {
        // REQ: EXT-008
        assert!(take_suppressed_by_filter().is_empty());
        assert_eq!(suppress("example.filter"), NoiseVerdict::Suppress);
        suppress("example.filter");
        assert_eq!(take_suppressed_by_filter(), vec![("example.filter", 2)]);
        assert!(take_suppressed_by_filter().is_empty());
    }
}
