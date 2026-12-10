//! 显示安全的字符规则（PRV-002、LOG-004）：哪些字符在界面里必须显示成可见的转义。
//!
//! 来自资料的文本（文档内容、文件名、路径、来源、审计事件里的对象）可以含零宽字符、双向控制字符与控制字节：它们没有字形，
//! 却能把后面的文字重排或藏起来（“evil\u{202E}txt.exe” 看上去是 “evilexe.txt”）。界面把这些字符画成带底色的转义
//! （`\u{202E}`、`\x1B`），与命令行 `doc show` 的写法相同。
//!
//! 同一份载荷还带实体类型的显示信息（中文名、所属大类、是不是秘密值），取自契约的本体表（ontology.md 2.2），
//! 检视器与阅读器的提及叠加层按它显示类型名、按大类分组、给凭据类的值用等宽字体；前端不另抄一份本体。
//!
//! 字符集合只在 `clairmap-core` 的 `text` 模块里定义一次（[`is_unsafe_char`]、[`is_format_char`]）。这里把它们展开成码点区间
//! 交给前端，前端按区间切分文本、不另抄一份清单，所以两个入口对“哪些字符要转义”永远一致。

use clairmap_contracts::ontology::{EntityType, RelationType};
use clairmap_core::text::{is_format_char, is_unsafe_char};
use serde::Serialize;

/// 交给前端的字符规则：闭区间 `[起, 止]` 的列表，按码点升序、互不相邻。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct DisplayRules {
    /// 名称类短文本（文件名、路径、来源、对象）里必须转义的字符：`text::safe_display` 的集合。
    pub names: Vec<[u32; 2]>,
    /// 内容块的文本里必须转义的字符：`text::safe_display_content` 的集合去掉换行与制表符。
    /// 界面按原样保留换行与制表（它们在预览区里就是换行与空白，不会移动光标或改写前面的行），其余与命令行一致。
    pub content: Vec<[u32; 2]>,
    /// 实体类型的显示信息，顺序是本体规范 2.2 的行序。
    pub entity_types: Vec<EntityTypeLabel>,
    /// 关系类型的标识，顺序是本体规范第 4 节的行序（实体页的类型筛选用；中文名在界面的文案表里，缺了就显示标识）。
    pub relation_types: Vec<String>,
}

/// 一个实体类型怎么显示。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct EntityTypeLabel {
    /// 类型标识，与命令输出里的 `type` 相同（如 `access_key`）。
    pub id: String,
    /// 中文名。
    pub name: &'static str,
    /// 所属大类的中文名。
    pub category: &'static str,
    /// 所属大类的标识，与 `graph neighbors`、`graph summary` 输出里的 `category` 相同（如 `credential`）。
    pub category_id: String,
    /// 是不是秘密值（遮挡模式下遮挡，SEC-012）。
    pub secret: bool,
}

fn entity_types() -> Vec<EntityTypeLabel> {
    EntityType::ALL
        .iter()
        .filter_map(|kind| {
            let id = serde_json::to_value(kind).ok()?.as_str()?.to_string();
            let category_id = serde_json::to_value(kind.category())
                .ok()?
                .as_str()?
                .to_string();
            Some(EntityTypeLabel {
                id,
                name: kind.name_zh(),
                category: kind.category().name_zh(),
                category_id,
                secret: kind.is_secret(),
            })
        })
        .collect()
}

fn relation_types() -> Vec<String> {
    RelationType::ALL
        .iter()
        .filter_map(|kind| Some(serde_json::to_value(kind).ok()?.as_str()?.to_string()))
        .collect()
}

/// 名称里要不要转义。
fn escape_in_name(c: char) -> bool {
    is_unsafe_char(c)
}

/// 内容里要不要转义。
fn escape_in_content(c: char) -> bool {
    c != '\n' && c != '\t' && (is_unsafe_char(c) || is_format_char(c))
}

/// 把一个字符谓词展开成闭区间列表（遍历全部 Unicode 标量值，一次约一百万次判断）。
fn ranges(predicate: fn(char) -> bool) -> Vec<[u32; 2]> {
    let mut out: Vec<[u32; 2]> = Vec::new();
    for code in 0..=u32::from(char::MAX) {
        let Some(c) = char::from_u32(code) else {
            continue;
        };
        if !predicate(c) {
            continue;
        }
        match out.last_mut() {
            Some(last) if last[1] + 1 == code => last[1] = code,
            _ => out.push([code, code]),
        }
    }
    out
}

/// 当前的字符规则。
pub(crate) fn display_rules() -> DisplayRules {
    DisplayRules {
        names: ranges(escape_in_name),
        content: ranges(escape_in_content),
        entity_types: entity_types(),
        relation_types: relation_types(),
    }
}

#[cfg(test)]
mod tests {
    use super::{DisplayRules, display_rules};

    fn covers(ranges: &[[u32; 2]], c: char) -> bool {
        let code = u32::from(c);
        ranges
            .iter()
            .any(|range| range[0] <= code && code <= range[1])
    }

    fn rules() -> DisplayRules {
        display_rules()
    }

    #[test]
    fn prv_002_gui_rules_make_zero_width_and_bidi_controls_visible() {
        let rules = rules();
        // 零宽字符、双向控制字符、BOM、ESC 与 C1 控制字符：名称与内容里都要显示成转义。
        for c in [
            '\u{200B}', '\u{200D}', '\u{200E}', '\u{202A}', '\u{202E}', '\u{2066}', '\u{2069}',
            '\u{FEFF}', '\u{001B}', '\u{0000}', '\u{007F}', '\u{0085}', '\u{2028}', '\r',
        ] {
            assert!(covers(&rules.names, c), "名称：U+{:04X}", u32::from(c));
            assert!(covers(&rules.content, c), "内容：U+{:04X}", u32::from(c));
        }
        // 标签字符（不可见，常用来夹带看不见的指令）：内容里一律可视化。
        assert!(covers(&rules.content, '\u{E0041}'));
        // 普通文字不动。
        for c in ['a', '中', ' ', '，', '😀', 'é'] {
            assert!(!covers(&rules.names, c), "名称：{c}");
            assert!(!covers(&rules.content, c), "内容：{c}");
        }
    }

    #[test]
    fn prv_002_gui_content_keeps_line_breaks_and_tabs_but_names_do_not() {
        let rules = rules();
        for c in ['\n', '\t'] {
            assert!(
                !covers(&rules.content, c),
                "内容里保留 U+{:04X}",
                u32::from(c)
            );
            // 名称是单行的：换行与制表也要转义，资料里的名称才不能伪造出新的一行。
            assert!(covers(&rules.names, c), "名称里转义 U+{:04X}", u32::from(c));
        }
    }

    #[test]
    fn prv_002_gui_rules_are_sorted_disjoint_closed_ranges() {
        let rules = rules();
        for ranges in [&rules.names, &rules.content] {
            assert!(!ranges.is_empty());
            for pair in ranges.windows(2) {
                assert!(pair[0][1] + 1 < pair[1][0], "{pair:?}");
            }
            for range in ranges.iter() {
                assert!(range[0] <= range[1]);
            }
        }
    }

    #[test]
    fn prv_002_gui_entity_type_labels_cover_the_ontology() {
        let labels = display_rules().entity_types;
        assert_eq!(
            labels.len(),
            clairmap_contracts::ontology::EntityType::ALL.len()
        );
        let access = labels
            .iter()
            .find(|label| label.id == "access_key")
            .expect("access_key");
        assert!(access.secret);
        assert_eq!(access.category, "凭据与密钥");
        assert_eq!(access.category_id, "credential");
        let ip = labels.iter().find(|label| label.id == "ip").expect("ip");
        assert!(!ip.secret);
        assert!(
            labels
                .iter()
                .all(|label| !label.name.is_empty() && !label.id.is_empty())
        );
    }

    /// 关系类型的标识随本体走，中文名在界面的文案表里：每个标识都要有一条，否则实体页只能显示标识。
    #[test]
    fn grf_001_gui_relation_types_cover_the_ontology_and_have_names() {
        let codes = display_rules().relation_types;
        assert_eq!(
            codes.len(),
            clairmap_contracts::ontology::RelationType::ALL.len()
        );
        assert_eq!(codes.first().map(String::as_str), Some("has_endpoint"));
        let messages = include_str!("../ui/src/lib/messages/zh-CN.ts");
        for code in &codes {
            assert!(
                messages.contains(&format!("\"relation.type.{code}\": ")),
                "界面文案缺少关系类型 {code} 的中文名"
            );
        }
    }
}
