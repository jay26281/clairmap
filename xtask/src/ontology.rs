//! 本体一致性检查（ERS-001、ERS-010）：`docs/specs/ontology.md` 与 `clairmap-contracts` 逐项一致。
//!
//! 检查四件事，所有不一致一次性全部列出：
//!
//! 1. 2.2 类型总表的每一行（代码、中文、大类、ID、秘、阶段）与 `EntityType` 一致，行序与 `EntityType::ALL` 一致。
//! 2. 4.1、4.2 关系表的每一行（代码、端点组、对称性、身份属性、阶段）与 `RelationType` 一致，行序与 `RelationType::ALL` 一致。
//! 3. `testdata/tools/fmtkit/conventions.py` 里的 `ALL_ENTITY_TYPES` 元组与 `EntityType::ALL` 的代码与顺序一致。
//! 4. 2.6 的冻结小表条目与 `clairmap_rules::canon::frozen` 的常量一致（ADR-0039 D95 第 3 点）。
//!
//! 解析只认 Markdown 表格里「首列是反引号代码」的行；其余内容（说明文字、表头）一概忽略。

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};
use clairmap_contracts::ontology::{EndpointSet, EntityType, IdScheme, RelationType};
use regex::Regex;

/// 规范文档（相对工作区根）。
const ONTOLOGY_DOC: &str = "docs/specs/ontology.md";

/// 测试数据工具包的约定文件（相对工作区根）。
const CONVENTIONS: &str = "testdata/tools/fmtkit/conventions.py";

/// 2.2 表里「ID」列的三种写法。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IdKind {
    Deterministic,
    Random,
    RandomAnchorable,
}

impl IdKind {
    /// 文档里的写法。
    fn label(self) -> &'static str {
        match self {
            Self::Deterministic => "确定性",
            Self::Random => "随机",
            Self::RandomAnchorable => "随机（可锚定）",
        }
    }

    fn parse(cell: &str) -> Option<Self> {
        [Self::Deterministic, Self::Random, Self::RandomAnchorable]
            .into_iter()
            .find(|kind| kind.label() == cell)
    }
}

/// 一个实体类型的事实：来自文档的一行，或来自契约。
#[derive(Debug, Clone, PartialEq, Eq)]
struct EntityFacts {
    code: String,
    name_zh: String,
    category: String,
    id: IdKind,
    secret: bool,
    phase: String,
}

/// 关系一端的类型范围。
#[derive(Debug, Clone, PartialEq, Eq)]
enum Side {
    Any,
    Types(Vec<String>),
}

impl Side {
    fn display(&self) -> String {
        match self {
            Self::Any => "任意".to_string(),
            Self::Types(types) => types.join("、"),
        }
    }
}

/// 一组端点。
#[derive(Debug, Clone, PartialEq, Eq)]
struct GroupFacts {
    from: Side,
    to: Side,
}

/// 一个关系类型的事实：来自文档的一行，或来自契约。
#[derive(Debug, Clone, PartialEq, Eq)]
struct RelationFacts {
    code: String,
    groups: Vec<GroupFacts>,
    symmetric: bool,
    /// 身份属性名，已排序：文档里的书写顺序不重要，契约按字母序给出。
    identity: Vec<String>,
    phase: String,
}

/// 运行检查。
pub fn run(root: &Path) -> Result<()> {
    let doc_path = root.join(ONTOLOGY_DOC);
    let text = fs::read_to_string(&doc_path)
        .with_context(|| format!("读取 {} 失败", doc_path.display()))?;
    let mut problems = check_document(&text);
    problems.extend(check_conventions(root));
    problems.extend(check_frozen_tables(&text));
    if problems.is_empty() {
        println!(
            "本体一致性检查通过：{} 个实体类型、{} 个关系类型（{ONTOLOGY_DOC}、clairmap-contracts、{CONVENTIONS} 一致）",
            EntityType::ALL.len(),
            RelationType::ALL.len()
        );
        return Ok(());
    }
    for problem in &problems {
        eprintln!("  - {problem}");
    }
    bail!("本体一致性检查发现 {} 个问题", problems.len())
}

/// 文档与契约的比对：返回全部问题。
fn check_document(text: &str) -> Vec<String> {
    let text = text.replace("\r\n", "\n");
    let mut problems = Vec::new();

    let (entities, mut parse_problems) = parse_entity_rows(&text);
    problems.append(&mut parse_problems);
    diff_entities(&entities, &contract_entities(), &mut problems);

    let (relations, mut parse_problems) = parse_relation_rows(&text);
    problems.append(&mut parse_problems);
    diff_relations(&relations, &contract_relations(), &mut problems);
    problems
}

/// 检查 conventions.py 的 `ALL_ENTITY_TYPES`；文件或元组不存在也是问题。
fn check_conventions(root: &Path) -> Vec<String> {
    let path = root.join(CONVENTIONS);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) => {
            return vec![format!(
                "未找到 {CONVENTIONS}（{error}），无法检查 ALL_ENTITY_TYPES 与 EntityType::ALL 一致"
            )];
        }
    };
    let listed = match parse_conventions_tuple(&text) {
        Ok(listed) => listed,
        Err(message) => return vec![format!("{CONVENTIONS}：{message}")],
    };
    let contract: Vec<String> = EntityType::ALL.into_iter().map(entity_code).collect();
    let mut problems = Vec::new();
    let name = format!("{CONVENTIONS} 的 ALL_ENTITY_TYPES");
    diff_code_lists(
        "实体类型",
        &NamedCodes(&name, &listed),
        &NamedCodes("EntityType::ALL", &contract),
        &mut problems,
    );
    problems
}

// ---------------------------------------------------------------------------
// 契约一侧
// ---------------------------------------------------------------------------

fn entity_code(kind: EntityType) -> String {
    match serde_json::to_value(kind) {
        Ok(serde_json::Value::String(code)) => code,
        _ => unreachable!("实体类型序列化为字符串"),
    }
}

fn relation_code(kind: RelationType) -> String {
    match serde_json::to_value(kind) {
        Ok(serde_json::Value::String(code)) => code,
        _ => unreachable!("关系类型序列化为字符串"),
    }
}

fn contract_entities() -> Vec<EntityFacts> {
    EntityType::ALL
        .into_iter()
        .map(|kind| EntityFacts {
            code: entity_code(kind),
            name_zh: kind.name_zh().to_string(),
            category: kind.category().name_zh().to_string(),
            id: match (kind.id_scheme(), kind.anchorable()) {
                (IdScheme::Deterministic, _) => IdKind::Deterministic,
                (IdScheme::Random, false) => IdKind::Random,
                (IdScheme::Random, true) => IdKind::RandomAnchorable,
            },
            secret: kind.is_secret(),
            phase: kind.phase().label().to_string(),
        })
        .collect()
}

fn contract_side(set: EndpointSet) -> Side {
    match set {
        EndpointSet::Any => Side::Any,
        EndpointSet::Types(types) => Side::Types(types.iter().copied().map(entity_code).collect()),
    }
}

fn contract_relations() -> Vec<RelationFacts> {
    RelationType::ALL
        .into_iter()
        .map(|kind| {
            let mut identity: Vec<String> = kind
                .identity_attributes()
                .iter()
                .map(ToString::to_string)
                .collect();
            identity.sort();
            RelationFacts {
                code: relation_code(kind),
                groups: kind
                    .endpoints()
                    .iter()
                    .map(|group| GroupFacts {
                        from: contract_side(group.from),
                        to: contract_side(group.to),
                    })
                    .collect(),
                symmetric: kind.is_symmetric(),
                identity,
                phase: kind.phase().label().to_string(),
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// 文档一侧：解析
// ---------------------------------------------------------------------------

/// 把表格行拆成单元格；首列必须是反引号包起来的代码，否则不是数据行（表头、分隔行与普通文字都返回 `None`）。
fn data_row(line: &str) -> Option<(String, Vec<String>)> {
    let inner = line.trim().strip_prefix('|')?.strip_suffix('|')?;
    let mut cells = inner.split('|').map(str::trim);
    let first = cells.next()?;
    let code = first.strip_prefix('`')?.strip_suffix('`')?;
    if code.is_empty()
        || !code
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    {
        return None;
    }
    Some((code.to_string(), cells.map(str::to_string).collect()))
}

/// 解析 2.2 类型总表：每个 `#### 大类` 小节下的数据行。
fn parse_entity_rows(text: &str) -> (Vec<EntityFacts>, Vec<String>) {
    let mut rows = Vec::new();
    let mut problems = Vec::new();
    let mut in_table = false;
    let mut category: Option<String> = None;
    for line in text.lines() {
        if line.starts_with("### ") {
            in_table = line.starts_with("### 2.2");
            category = None;
            continue;
        }
        if !in_table {
            continue;
        }
        if let Some(title) = line.strip_prefix("#### ") {
            category = Some(title.trim().to_string());
            continue;
        }
        let Some((code, cells)) = data_row(line) else {
            continue;
        };
        // 类型、中文、ID、规范值、秘、阶段：除类型外还有 5 列
        if cells.len() != 5 {
            problems.push(format!(
                "{ONTOLOGY_DOC} 2.2：实体类型 `{code}` 这一行应有 6 列（类型、中文、ID、规范值、秘、阶段），实际 {} 列",
                cells.len() + 1
            ));
            continue;
        }
        let Some(category) = category.clone() else {
            problems.push(format!(
                "{ONTOLOGY_DOC} 2.2：实体类型 `{code}` 不在任何 `#### 大类` 小节下"
            ));
            continue;
        };
        let Some(id) = IdKind::parse(&cells[1]) else {
            problems.push(format!(
                "{ONTOLOGY_DOC} 2.2：实体类型 `{code}` 的 ID 列「{}」应为「确定性」「随机」或「随机（可锚定）」",
                cells[1]
            ));
            continue;
        };
        let secret = match cells[3].as_str() {
            "是" => true,
            "—" => false,
            other => {
                problems.push(format!(
                    "{ONTOLOGY_DOC} 2.2：实体类型 `{code}` 的秘列「{other}」应为「是」或「—」"
                ));
                continue;
            }
        };
        let phase = cells[4].clone();
        if !matches!(phase.as_str(), "M1" | "M2" | "M3+") {
            problems.push(format!(
                "{ONTOLOGY_DOC} 2.2：实体类型 `{code}` 的阶段列「{phase}」应为 M1、M2 或 M3+"
            ));
            continue;
        }
        rows.push(EntityFacts {
            code,
            name_zh: cells[0].clone(),
            category,
            id,
            secret,
            phase,
        });
    }
    if rows.is_empty() && problems.is_empty() {
        problems.push(format!(
            "{ONTOLOGY_DOC}：没有找到 2.2 类型总表里形如「| `代码` | 中文 | ID | 规范值 | 秘 | 阶段 |」的行"
        ));
    }
    (rows, problems)
}

/// 解析一端的类型列表：`任意` 或用「、」分隔的类型代码。
fn parse_side(text: &str) -> Result<Side, String> {
    let text = text.trim();
    if text == "任意" {
        return Ok(Side::Any);
    }
    let mut types = Vec::new();
    for part in text.split('、') {
        let code = part.trim();
        if code.is_empty()
            || !code
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        {
            return Err(format!("「{text}」里的「{code}」不是类型代码"));
        }
        types.push(code.to_string());
    }
    Ok(Side::Types(types))
}

/// 解析「起点 → 终点」列：用「；」分隔多组，`↔` 表示对称。返回各组与是否对称。
fn parse_endpoints(cell: &str) -> Result<(Vec<GroupFacts>, bool), String> {
    let mut groups = Vec::new();
    let mut symmetric: Option<bool> = None;
    for group in cell.split('；') {
        let group = group.trim();
        let (left, right, this_symmetric) = if let Some((left, right)) = group.split_once('↔') {
            (left, right, true)
        } else if let Some((left, right)) = group.split_once('→') {
            (left, right, false)
        } else {
            return Err(format!("「{group}」缺少 → 或 ↔"));
        };
        match symmetric {
            None => symmetric = Some(this_symmetric),
            Some(previous) if previous != this_symmetric => {
                return Err("同一关系的各组不能混用 → 与 ↔".to_string());
            }
            Some(_) => {}
        }
        groups.push(GroupFacts {
            from: parse_side(left)?,
            to: parse_side(right)?,
        });
    }
    Ok((groups, symmetric.unwrap_or(false)))
}

/// 解析 4.1 与 4.2 关系表：「| `代码` | 起点 → 终点 | 身份属性 | 含义 | 阶段 |」。
fn parse_relation_rows(text: &str) -> (Vec<RelationFacts>, Vec<String>) {
    let mut rows = Vec::new();
    let mut problems = Vec::new();
    let mut in_table = false;
    for line in text.lines() {
        if line.starts_with("### ") {
            in_table = line.starts_with("### 4.1") || line.starts_with("### 4.2");
            continue;
        }
        if !in_table {
            continue;
        }
        let Some((code, cells)) = data_row(line) else {
            continue;
        };
        // 类型、起点 → 终点、身份属性、含义、阶段：除类型外还有 4 列
        if cells.len() != 4 {
            problems.push(format!(
                "{ONTOLOGY_DOC} 第 4 节：关系 `{code}` 这一行应有 5 列（类型、起点 → 终点、身份属性、含义、阶段），实际 {} 列",
                cells.len() + 1
            ));
            continue;
        }
        let (groups, symmetric) = match parse_endpoints(&cells[0]) {
            Ok(parsed) => parsed,
            Err(message) => {
                problems.push(format!(
                    "{ONTOLOGY_DOC} 第 4 节：关系 `{code}` 的「起点 → 终点」列无法解析：{message}"
                ));
                continue;
            }
        };
        let mut identity: Vec<String> = if cells[1] == "—" {
            Vec::new()
        } else {
            cells[1]
                .split('、')
                .map(|name| name.trim().to_string())
                .collect()
        };
        identity.sort();
        let phase = cells[3].clone();
        if !matches!(phase.as_str(), "M1" | "M2" | "M3+") {
            problems.push(format!(
                "{ONTOLOGY_DOC} 第 4 节：关系 `{code}` 的阶段列「{phase}」应为 M1、M2 或 M3+"
            ));
            continue;
        }
        rows.push(RelationFacts {
            code,
            groups,
            symmetric,
            identity,
            phase,
        });
    }
    if rows.is_empty() && problems.is_empty() {
        problems.push(format!(
            "{ONTOLOGY_DOC}：没有找到 4.1、4.2 关系表里形如「| `代码` | 起点 → 终点 | 身份属性 | 含义 | 阶段 |」的行"
        ));
    }
    (rows, problems)
}

/// 解析 conventions.py 里的 `ALL_ENTITY_TYPES` 元组。
///
/// 写法固定为：一行 `ALL_ENTITY_TYPES: tuple = (` 开头，其后若干行双引号字符串（每行可以有多个，
/// 以逗号分隔，行尾可以有 `#` 注释），以单独一行 `)` 结束。
fn parse_conventions_tuple(text: &str) -> Result<Vec<String>, String> {
    const FORMAT: &str =
        "应写成「ALL_ENTITY_TYPES: tuple = (」开头、若干行双引号字符串、以单独一行「)」结束";
    let start =
        Regex::new(r"^ALL_ENTITY_TYPES\s*:\s*tuple\s*=\s*\(\s*(?:#.*)?$").expect("正则有效");
    let quoted = Regex::new(r#""([^"\\]*)""#).expect("正则有效");
    let mut lines = text.lines().enumerate();
    if !lines.by_ref().any(|(_, line)| start.is_match(line)) {
        return Err(format!("未找到 ALL_ENTITY_TYPES 元组（{FORMAT}）"));
    }
    let mut codes = Vec::new();
    for (index, line) in lines {
        let code_part = line.split('#').next().unwrap_or_default();
        if code_part.trim() == ")" {
            return Ok(codes);
        }
        let rest = quoted.replace_all(code_part, "");
        if rest.chars().any(|c| !(c == ',' || c.is_whitespace())) {
            return Err(format!(
                "ALL_ENTITY_TYPES 第 {} 行含有无法识别的内容（{FORMAT}）：{}",
                index + 1,
                line.trim()
            ));
        }
        codes.extend(
            quoted
                .captures_iter(code_part)
                .map(|capture| capture[1].to_string()),
        );
    }
    Err(format!("ALL_ENTITY_TYPES 元组没有结束（{FORMAT}）"))
}

// ---------------------------------------------------------------------------
// 比对
// ---------------------------------------------------------------------------

/// 带来源名称的代码列表，用在问题说明里。
struct NamedCodes<'a>(&'a str, &'a [String]);

/// 比对两份代码列表的成员、重复与顺序。成员相同但顺序不同时，只报第一处不同。
fn diff_code_lists(kind: &str, left: &NamedCodes, right: &NamedCodes, problems: &mut Vec<String>) {
    let mut members_differ = false;
    for NamedCodes(name, list) in [left, right] {
        let mut seen = BTreeSet::new();
        for code in *list {
            if !seen.insert(code) {
                problems.push(format!("{kind} `{code}` 在 {name} 里重复出现"));
                members_differ = true;
            }
        }
    }
    let left_set: BTreeSet<&String> = left.1.iter().collect();
    let right_set: BTreeSet<&String> = right.1.iter().collect();
    for code in left.1 {
        if !right_set.contains(code) {
            problems.push(format!(
                "{kind} `{code}` 在 {} 里有，{} 里没有",
                left.0, right.0
            ));
            members_differ = true;
        }
    }
    for code in right.1 {
        if !left_set.contains(code) {
            problems.push(format!(
                "{kind} `{code}` 在 {} 里有，{} 里没有",
                right.0, left.0
            ));
            members_differ = true;
        }
    }
    if members_differ {
        return;
    }
    if let Some(index) = (0..left.1.len()).find(|&index| left.1[index] != right.1[index]) {
        problems.push(format!(
            "{kind}的顺序不一致：第 {} 项，{} 是 `{}`，{} 是 `{}`",
            index + 1,
            left.0,
            left.1[index],
            right.0,
            right.1[index]
        ));
    }
}

fn diff_entities(doc: &[EntityFacts], contract: &[EntityFacts], problems: &mut Vec<String>) {
    let doc_codes: Vec<String> = doc.iter().map(|row| row.code.clone()).collect();
    let contract_codes: Vec<String> = contract.iter().map(|row| row.code.clone()).collect();
    diff_code_lists(
        "实体类型",
        &NamedCodes(ONTOLOGY_DOC, &doc_codes),
        &NamedCodes("EntityType::ALL", &contract_codes),
        problems,
    );
    for row in doc {
        let Some(other) = contract.iter().find(|candidate| candidate.code == row.code) else {
            continue;
        };
        let code = &row.code;
        if row.name_zh != other.name_zh {
            problems.push(format!(
                "实体类型 `{code}` 的中文名不一致：文档「{}」，契约「{}」",
                row.name_zh, other.name_zh
            ));
        }
        if row.category != other.category {
            problems.push(format!(
                "实体类型 `{code}` 的大类不一致：文档「{}」，契约「{}」",
                row.category, other.category
            ));
        }
        if row.id != other.id {
            problems.push(format!(
                "实体类型 `{code}` 的 ID 方式不一致：文档「{}」，契约「{}」",
                row.id.label(),
                other.id.label()
            ));
        }
        if row.secret != other.secret {
            problems.push(format!(
                "实体类型 `{code}` 的秘密标记不一致：文档「{}」，契约「{}」",
                secret_label(row.secret),
                secret_label(other.secret)
            ));
        }
        if row.phase != other.phase {
            problems.push(format!(
                "实体类型 `{code}` 的阶段不一致：文档 {}，契约 {}",
                row.phase, other.phase
            ));
        }
    }
}

fn secret_label(secret: bool) -> &'static str {
    if secret { "是" } else { "—" }
}

/// 说明一端的类型范围在文档与契约之间哪里不同；相同则返回 `None`。
fn diff_side(doc: &Side, contract: &Side) -> Option<String> {
    match (doc, contract) {
        _ if doc == contract => None,
        (Side::Types(doc_types), Side::Types(contract_types)) => {
            let only_doc: Vec<&str> = doc_types
                .iter()
                .filter(|code| !contract_types.contains(code))
                .map(String::as_str)
                .collect();
            let only_contract: Vec<&str> = contract_types
                .iter()
                .filter(|code| !doc_types.contains(code))
                .map(String::as_str)
                .collect();
            if only_doc.is_empty() && only_contract.is_empty() {
                Some(format!(
                    "类型相同但顺序或重复不同：文档「{}」，契约「{}」",
                    doc.display(),
                    contract.display()
                ))
            } else {
                Some(format!(
                    "文档多出「{}」，契约多出「{}」",
                    only_doc.join("、"),
                    only_contract.join("、")
                ))
            }
        }
        _ => Some(format!(
            "文档是「{}」，契约是「{}」",
            doc.display(),
            contract.display()
        )),
    }
}

fn diff_relations(doc: &[RelationFacts], contract: &[RelationFacts], problems: &mut Vec<String>) {
    let doc_codes: Vec<String> = doc.iter().map(|row| row.code.clone()).collect();
    let contract_codes: Vec<String> = contract.iter().map(|row| row.code.clone()).collect();
    diff_code_lists(
        "关系类型",
        &NamedCodes(ONTOLOGY_DOC, &doc_codes),
        &NamedCodes("RelationType::ALL", &contract_codes),
        problems,
    );
    for row in doc {
        let Some(other) = contract.iter().find(|candidate| candidate.code == row.code) else {
            continue;
        };
        let code = &row.code;
        if row.groups.len() != other.groups.len() {
            problems.push(format!(
                "关系 `{code}` 的端点组数量不一致：文档 {} 组，契约 {} 组",
                row.groups.len(),
                other.groups.len()
            ));
        }
        for (index, (doc_group, contract_group)) in row.groups.iter().zip(&other.groups).enumerate()
        {
            for (label, doc_end, contract_end) in [
                ("起点", &doc_group.from, &contract_group.from),
                ("终点", &doc_group.to, &contract_group.to),
            ] {
                if let Some(message) = diff_side(doc_end, contract_end) {
                    problems.push(format!(
                        "关系 `{code}` 第 {} 组的{label}不一致：{message}",
                        index + 1
                    ));
                }
            }
        }
        if row.symmetric != other.symmetric {
            problems.push(format!(
                "关系 `{code}` 的对称性不一致：文档{}，契约{}",
                symmetric_label(row.symmetric),
                symmetric_label(other.symmetric)
            ));
        }
        if row.identity != other.identity {
            problems.push(format!(
                "关系 `{code}` 的身份属性不一致：文档「{}」，契约「{}」",
                identity_label(&row.identity),
                identity_label(&other.identity)
            ));
        }
        if row.phase != other.phase {
            problems.push(format!(
                "关系 `{code}` 的阶段不一致：文档 {}，契约 {}",
                row.phase, other.phase
            ));
        }
    }
}

fn symmetric_label(symmetric: bool) -> &'static str {
    if symmetric {
        "是对称关系（↔）"
    } else {
        "不是对称关系（→）"
    }
}

fn identity_label(identity: &[String]) -> String {
    if identity.is_empty() {
        "—".to_string()
    } else {
        identity.join("、")
    }
}

// ---------------------------------------------------------------------------
// 2.6 冻结的小表（ontology.md 与 clairmap_rules::canon::frozen 一致）
// ---------------------------------------------------------------------------

/// 2.6 节的正文（从 `### 2.6` 到下一个 `### ` 之前）。
fn section_2_6(text: &str) -> Option<&str> {
    let start = text.find("### 2.6")?;
    let rest = &text[start..];
    let end = rest[1..]
        .find("\n### ")
        .map_or(rest.len(), |index| index + 1);
    Some(&rest[..end])
}

/// 2.6 里以 `- **标题**` 开头的一条。
fn frozen_bullet<'a>(section: &'a str, title: &str) -> Option<&'a str> {
    section
        .lines()
        .find(|line| line.starts_with("- **") && line.contains(title))
}

/// 全角冒号之后的条目（去掉句号，按「、」拆分）。
fn table_entries(line: &str) -> Vec<String> {
    line.split_once('：')
        .map(|(_, rest)| rest)
        .unwrap_or_default()
        .trim()
        .trim_end_matches('。')
        .split('、')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(ToString::to_string)
        .collect()
}

fn compare_entries(problems: &mut Vec<String>, label: &str, doc: &[String], code: &[&str]) {
    let code: Vec<String> = code.iter().map(ToString::to_string).collect();
    if doc != code {
        problems.push(format!(
            "{ONTOLOGY_DOC} 2.6 的{label}与 canon::frozen 不一致：文档「{}」，代码「{}」",
            doc.join("、"),
            code.join("、")
        ));
    }
}

fn check_frozen_tables(text: &str) -> Vec<String> {
    use clairmap_rules::canon::frozen;

    let mut problems = Vec::new();
    let Some(section) = section_2_6(text) else {
        return vec![format!(
            "{ONTOLOGY_DOC}：没有找到 2.6 节（冻结的小表与共享函数）"
        )];
    };
    for function in ["**host_key()**", "**site_key**", "**normalize_path()**"] {
        if !section.contains(function) {
            problems.push(format!("{ONTOLOGY_DOC} 2.6 缺少共享函数 {function}"));
        }
    }

    // 秘密查询键表。
    match frozen_bullet(section, "秘密查询键表") {
        Some(line) => compare_entries(
            &mut problems,
            "秘密查询键表",
            &table_entries(line),
            frozen::SECRET_QUERY_KEYS,
        ),
        None => problems.push(format!("{ONTOLOGY_DOC} 2.6 缺少「秘密查询键表」")),
    }

    // 跟踪参数表：`utm_ 开头、spm、fbclid、gclid`。
    match frozen_bullet(section, "跟踪参数表") {
        Some(line) => {
            let entries = table_entries(line);
            let (prefixes, keys): (Vec<&String>, Vec<&String>) =
                entries.iter().partition(|entry| entry.ends_with(" 开头"));
            let prefixes: Vec<String> = prefixes
                .iter()
                .map(|entry| entry.trim_end_matches(" 开头").to_string())
                .collect();
            let keys: Vec<String> = keys.iter().map(|entry| (*entry).clone()).collect();
            compare_entries(
                &mut problems,
                "跟踪参数表的前缀",
                &prefixes,
                frozen::TRACKING_QUERY_PREFIXES,
            );
            compare_entries(
                &mut problems,
                "跟踪参数表的固定键",
                &keys,
                frozen::TRACKING_QUERY_KEYS,
            );
        }
        None => problems.push(format!("{ONTOLOGY_DOC} 2.6 缺少「跟踪参数表」")),
    }

    // UDP 默认端口表。
    match frozen_bullet(section, "UDP 默认端口表") {
        Some(line) => {
            let doc: Vec<String> = table_entries(line);
            let code: Vec<String> = frozen::UDP_DEFAULT_PORTS
                .iter()
                .map(|port| port.to_string())
                .collect();
            if doc != code {
                problems.push(format!(
                    "{ONTOLOGY_DOC} 2.6 的 UDP 默认端口表与 canon::frozen 不一致：文档「{}」，代码「{}」",
                    doc.join("、"),
                    code.join("、")
                ));
            }
        }
        None => problems.push(format!("{ONTOLOGY_DOC} 2.6 缺少「UDP 默认端口表」")),
    }

    // 协议到系统标识粒度表。
    match frozen_bullet(section, "协议到系统标识粒度表") {
        Some(line) => {
            let rest = line
                .split_once('：')
                .map(|(_, rest)| rest)
                .unwrap_or_default();
            let mut groups = rest.split('；');
            let with_port = groups.next().unwrap_or_default();
            let host_level = groups.next().unwrap_or_default();
            let parse_entries = |group: &str| -> Vec<String> {
                group
                    .split_once('：')
                    .map(|(_, entries)| entries)
                    .unwrap_or_default()
                    .trim()
                    .trim_end_matches('。')
                    .split('、')
                    .map(str::trim)
                    .filter(|entry| !entry.is_empty())
                    .map(ToString::to_string)
                    .collect()
            };
            let doc_with_port = parse_entries(with_port);
            let code_with_port: Vec<String> = frozen::SERVICE_PROTOCOL_GRANULARITY
                .iter()
                .map(|(name, _, port)| format!("{name} {port}"))
                .collect();
            if doc_with_port != code_with_port {
                problems.push(format!(
                    "{ONTOLOGY_DOC} 2.6 的「协议到系统标识粒度表」带端口部分与 canon::frozen 不一致：文档「{}」，代码「{}」",
                    doc_with_port.join("、"),
                    code_with_port.join("、")
                ));
            }
            compare_entries(
                &mut problems,
                "「协议到系统标识粒度表」主机级部分",
                &parse_entries(host_level),
                frozen::HOST_LEVEL_SYSTEM_PROTOCOLS,
            );
        }
        None => problems.push(format!("{ONTOLOGY_DOC} 2.6 缺少「协议到系统标识粒度表」")),
    }

    // account 系统标识优先级。
    match frozen_bullet(section, "account 系统标识优先级") {
        Some(line) => {
            let rest = line
                .split_once('：')
                .map(|(_, rest)| rest)
                .unwrap_or_default();
            let doc: Vec<String> = rest
                .split('；')
                .next()
                .unwrap_or_default()
                .split(" > ")
                .map(|item| item.trim().trim_matches('`').to_string())
                .collect();
            compare_entries(
                &mut problems,
                "account 系统标识优先级",
                &doc,
                frozen::ACCOUNT_SYSTEM_PRIORITY,
            );
        }
        None => problems.push(format!("{ONTOLOGY_DOC} 2.6 缺少「account 系统标识优先级」")),
    }

    // 命名空间前缀表。
    match frozen_bullet(section, "命名空间前缀表") {
        Some(line) => {
            let rest = line
                .split_once('：')
                .map(|(_, rest)| rest)
                .unwrap_or_default();
            let groups: Vec<&str> = rest.split('；').collect();
            let groups_for: [(&str, &[&str]); 7] = [
                ("app_id", frozen::APP_ID_NAMESPACES),
                ("social_account", frozen::SOCIAL_ACCOUNT_NAMESPACES),
                ("chat_group", frozen::CHAT_GROUP_NAMESPACES),
                ("remote_access_id", frozen::REMOTE_ACCESS_NAMESPACES),
                ("cloud provider", frozen::CLOUD_PROVIDERS),
                ("对象存储", frozen::OBJECT_STORAGE_PROVIDERS),
                ("filing 体系", frozen::FILING_SYSTEMS),
            ];
            for (label, code) in groups_for {
                let prefix = format!("{label}：");
                let Some(group) = groups
                    .iter()
                    .find(|group| group.trim().starts_with(&prefix))
                else {
                    problems.push(format!(
                        "{ONTOLOGY_DOC} 2.6 的命名空间前缀表缺少「{label}」"
                    ));
                    continue;
                };
                let entries = group.trim().trim_end_matches('。');
                let entries = entries
                    .strip_prefix(prefix.as_str())
                    .unwrap_or(entries)
                    .replace("，及 ", "、");
                let entries = match entries.find(" 等 SDK 前缀") {
                    Some(index) => entries[..index].to_string(),
                    None => entries,
                };
                let doc: Vec<String> = entries
                    .split('、')
                    .map(str::trim)
                    .filter(|entry| !entry.is_empty())
                    .map(ToString::to_string)
                    .collect();
                compare_entries(
                    &mut problems,
                    &format!("命名空间前缀表「{label}」"),
                    &doc,
                    code,
                );
            }
        }
        None => problems.push(format!("{ONTOLOGY_DOC} 2.6 缺少「命名空间前缀表」")),
    }

    // 地址小表。
    match frozen_bullet(section, "地址小表") {
        Some(line) => {
            let rest = line
                .split_once('：')
                .map(|(_, rest)| rest)
                .unwrap_or_default();
            let mut parts = rest.split('；');
            let numerals = parts.next().unwrap_or_default().trim();
            let units = parts
                .next()
                .unwrap_or_default()
                .trim()
                .trim_end_matches('。');
            let doc_numerals = numerals
                .strip_prefix("汉字数字 ")
                .and_then(|item| item.strip_suffix(" 转阿拉伯数字"));
            match doc_numerals {
                Some(doc) => {
                    let doc: Vec<String> = doc.chars().map(|c| c.to_string()).collect();
                    let code: Vec<String> = frozen::ADDRESS_CHINESE_NUMERALS
                        .iter()
                        .map(char::to_string)
                        .collect();
                    if doc != code {
                        problems.push(format!(
                            "{ONTOLOGY_DOC} 2.6 的地址小表汉字数字与 canon::frozen 不一致：文档「{}」，代码「{}」",
                            doc.join(""),
                            code.join("")
                        ));
                    }
                }
                None => {
                    problems.push(format!("{ONTOLOGY_DOC} 2.6 的地址小表无法解析汉字数字部分"));
                }
            }
            match units.split_once("统一为") {
                Some((left, right)) => {
                    let doc: Vec<(char, char)> = left
                        .trim()
                        .split('、')
                        .filter_map(|item| item.trim().chars().next())
                        .map(|from| (from, right.trim().chars().next().unwrap_or('?')))
                        .collect();
                    if doc != frozen::ADDRESS_UNIT_REPLACEMENTS {
                        problems.push(format!(
                            "{ONTOLOGY_DOC} 2.6 的地址小表用字替换与 canon::frozen 不一致：文档「{left}统一为{right}」"
                        ));
                    }
                }
                None => {
                    problems.push(format!("{ONTOLOGY_DOC} 2.6 的地址小表无法解析用字替换部分"));
                }
            }
        }
        None => problems.push(format!("{ONTOLOGY_DOC} 2.6 缺少「地址小表」")),
    }

    // 哈希长度到算法。
    match frozen_bullet(section, "哈希长度到算法") {
        Some(line) => {
            let rest = line
                .split_once('：')
                .map(|(_, rest)| rest)
                .unwrap_or_default();
            let doc: Vec<String> = rest
                .split('；')
                .next()
                .unwrap_or_default()
                .trim()
                .split('、')
                .map(str::trim)
                .filter(|entry| !entry.is_empty())
                .map(ToString::to_string)
                .collect();
            let code: Vec<String> = frozen::HASH_LENGTH_TO_ALGORITHM
                .iter()
                .map(|(length, algorithm)| format!("{length} {algorithm}"))
                .collect();
            if doc != code {
                problems.push(format!(
                    "{ONTOLOGY_DOC} 2.6 的哈希长度到算法与 canon::frozen 不一致：文档「{}」，代码「{}」",
                    doc.join("、"),
                    code.join("、")
                ));
            }
            if !rest.contains("SM3 必须有关键词") {
                problems.push(format!(
                    "{ONTOLOGY_DOC} 2.6 的哈希长度到算法缺少「SM3 必须有关键词」的说明"
                ));
            }
        }
        None => problems.push(format!("{ONTOLOGY_DOC} 2.6 缺少「哈希长度到算法」")),
    }

    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENTITY_DOC: &str = "\
# 实体本体规范

### 2.1 建模原则

| `not_a_type` | 不在 2.2 里的表 | 确定性 | x | — | M1 |

### 2.2 类型总表

#### 网络与 Web 资产

| 类型 | 中文 | ID | 规范值 | 秘 | 阶段 |
|---|---|---|---|---|---|
| `ip` | IP 地址 | 确定性 | IPv4 去前导零 | — | M1 |
| `wifi` | 无线网络（SSID） | 随机 | 匹配键为 SSID | — | M3+ |

#### 移动与互联网应用

| 类型 | 中文 | ID | 规范值 | 秘 | 阶段 |
|---|---|---|---|---|---|
| `mobile_app` | APP | 随机（可锚定） | 匹配键：app_id | — | M1 |
| `webhook` | 机器人 Webhook 地址 | 确定性 | 规范化 URL | 是 | M2 |

### 2.3 判定规则
";

    fn entity(
        code: &str,
        name: &str,
        category: &str,
        id: IdKind,
        secret: bool,
        phase: &str,
    ) -> EntityFacts {
        EntityFacts {
            code: code.to_string(),
            name_zh: name.to_string(),
            category: category.to_string(),
            id,
            secret,
            phase: phase.to_string(),
        }
    }

    fn sample_entities() -> Vec<EntityFacts> {
        vec![
            entity(
                "ip",
                "IP 地址",
                "网络与 Web 资产",
                IdKind::Deterministic,
                false,
                "M1",
            ),
            entity(
                "wifi",
                "无线网络（SSID）",
                "网络与 Web 资产",
                IdKind::Random,
                false,
                "M3+",
            ),
            entity(
                "mobile_app",
                "APP",
                "移动与互联网应用",
                IdKind::RandomAnchorable,
                false,
                "M1",
            ),
            entity(
                "webhook",
                "机器人 Webhook 地址",
                "移动与互联网应用",
                IdKind::Deterministic,
                true,
                "M2",
            ),
        ]
    }

    fn codes(list: &[&str]) -> Vec<String> {
        list.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn ers_001_entity_rows_are_parsed_with_their_category() {
        let (rows, problems) = parse_entity_rows(ENTITY_DOC);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(rows, sample_entities());
    }

    #[test]
    fn ers_001_malformed_entity_rows_are_reported() {
        let doc = "\
### 2.2 类型总表

| `orphan` | 没有大类 | 确定性 | x | — | M1 |

#### 大类

| `short` | 列数不对 | 确定性 | M1 |
| `bad_id` | ID 写法错误 | 固定 | x | — | M1 |
| `bad_secret` | 秘密列错误 | 确定性 | x | 否 | M1 |
| `bad_phase` | 阶段错误 | 确定性 | x | — | M4 |
";
        let (rows, problems) = parse_entity_rows(doc);
        assert!(rows.is_empty());
        assert_eq!(problems.len(), 5, "{problems:#?}");
        assert!(problems[0].contains("`orphan`") && problems[0].contains("大类"));
        assert!(problems[1].contains("`short`") && problems[1].contains("6 列"));
        assert!(problems[2].contains("`bad_id`") && problems[2].contains("ID 列"));
        assert!(problems[3].contains("`bad_secret`") && problems[3].contains("秘列"));
        assert!(problems[4].contains("`bad_phase`") && problems[4].contains("阶段列"));

        let (rows, problems) = parse_entity_rows("没有任何表格\n");
        assert!(rows.is_empty());
        assert!(problems[0].contains("没有找到 2.2 类型总表"));
    }

    #[test]
    fn ers_001_entity_differences_are_all_listed() {
        let mut contract = sample_entities();
        contract[0].name_zh = "IP".to_string();
        contract[1].category = "金融".to_string();
        contract[2].id = IdKind::Random;
        contract[3].secret = false;
        contract[3].phase = "M1".to_string();
        let mut problems = Vec::new();
        diff_entities(&sample_entities(), &contract, &mut problems);
        assert_eq!(problems.len(), 5, "{problems:#?}");
        assert!(problems[0].contains("`ip`") && problems[0].contains("中文名"));
        assert!(problems[1].contains("`wifi`") && problems[1].contains("大类"));
        assert!(problems[2].contains("`mobile_app`") && problems[2].contains("随机（可锚定）"));
        assert!(problems[3].contains("`webhook`") && problems[3].contains("秘密标记"));
        assert!(problems[4].contains("`webhook`") && problems[4].contains("阶段"));

        let mut problems = Vec::new();
        diff_entities(&sample_entities(), &sample_entities(), &mut problems);
        assert!(problems.is_empty());
    }

    #[test]
    fn ers_001_missing_extra_and_reordered_codes_are_reported() {
        let doc = sample_entities();
        let mut contract = sample_entities();
        contract.pop();
        contract.push(entity(
            "extra",
            "多出的",
            "金融",
            IdKind::Deterministic,
            false,
            "M1",
        ));
        let mut problems = Vec::new();
        diff_entities(&doc, &contract, &mut problems);
        assert_eq!(problems.len(), 2, "{problems:#?}");
        assert!(
            problems[0].contains("`webhook`")
                && problems[0].contains("EntityType::ALL")
                && problems[0].contains("没有")
        );
        assert!(problems[1].contains("`extra`"));

        // 成员相同、顺序不同：只报第一处不同
        let mut contract = sample_entities();
        contract.swap(0, 1);
        let mut problems = Vec::new();
        diff_entities(&doc, &contract, &mut problems);
        assert_eq!(problems.len(), 1, "{problems:#?}");
        assert!(problems[0].contains("顺序不一致") && problems[0].contains("第 1 项"));

        // 重复
        let mut duplicated = sample_entities();
        duplicated.push(duplicated[0].clone());
        let mut problems = Vec::new();
        diff_entities(&duplicated, &doc, &mut problems);
        assert!(
            problems
                .iter()
                .any(|p| p.contains("重复") && p.contains("`ip`")),
            "{problems:#?}"
        );
    }

    const RELATION_DOC: &str = "\
### 4.1 原有关系

| 类型 | 起点 → 终点 | 身份属性 | 含义 | 阶段 |
|---|---|---|---|---|
| `has_endpoint` | business_system、host → ip、domain；mobile_app → url | — | 对外访问点 | M1 |
| `co_occurs` | 任意 ↔ 任意 | — | 共现 | M1 |

### 4.2 新增关系

| 类型 | 起点 → 终点 | 身份属性 | 含义 | 阶段 |
|---|---|---|---|---|
| `pairs_with` | private_key ↔ public_key、certificate；access_key ↔ credential | — | 成对 | M1 |
| `connects_to` | service → service | action、protocol、ports | 访问关系 | M1 |

### 4.3 说明

| `has_endpoint` | 说明里的表不算 | — | x | M1 |
";

    fn types(list: &[&str]) -> Side {
        Side::Types(codes(list))
    }

    fn group(from: Side, to: Side) -> GroupFacts {
        GroupFacts { from, to }
    }

    fn sample_relations() -> Vec<RelationFacts> {
        vec![
            RelationFacts {
                code: "has_endpoint".to_string(),
                groups: vec![
                    group(
                        types(&["business_system", "host"]),
                        types(&["ip", "domain"]),
                    ),
                    group(types(&["mobile_app"]), types(&["url"])),
                ],
                symmetric: false,
                identity: Vec::new(),
                phase: "M1".to_string(),
            },
            RelationFacts {
                code: "co_occurs".to_string(),
                groups: vec![group(Side::Any, Side::Any)],
                symmetric: true,
                identity: Vec::new(),
                phase: "M1".to_string(),
            },
            RelationFacts {
                code: "pairs_with".to_string(),
                groups: vec![
                    group(
                        types(&["private_key"]),
                        types(&["public_key", "certificate"]),
                    ),
                    group(types(&["access_key"]), types(&["credential"])),
                ],
                symmetric: true,
                identity: Vec::new(),
                phase: "M1".to_string(),
            },
            RelationFacts {
                code: "connects_to".to_string(),
                groups: vec![group(types(&["service"]), types(&["service"]))],
                symmetric: false,
                // 文档按 action、protocol、ports 书写，比对前排序
                identity: codes(&["action", "ports", "protocol"]),
                phase: "M1".to_string(),
            },
        ]
    }

    #[test]
    fn ers_001_relation_rows_are_parsed() {
        let (rows, problems) = parse_relation_rows(RELATION_DOC);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(rows, sample_relations());
    }

    #[test]
    fn ers_001_malformed_relation_rows_are_reported() {
        let doc = "\
### 4.2 新增关系

| `no_arrow` | ip、domain | — | x | M1 |
| `mixed` | ip → domain；domain ↔ ip | — | x | M1 |
| `bad_type` | ip → Domain! | — | x | M1 |
| `bad_phase` | ip → domain | — | x | M5 |
| `short` | ip → domain | M1 |
";
        let (rows, problems) = parse_relation_rows(doc);
        assert!(rows.is_empty());
        assert_eq!(problems.len(), 5, "{problems:#?}");
        assert!(problems[0].contains("`no_arrow`") && problems[0].contains("缺少 → 或 ↔"));
        assert!(problems[1].contains("`mixed`") && problems[1].contains("混用"));
        assert!(problems[2].contains("`bad_type`") && problems[2].contains("不是类型代码"));
        assert!(problems[3].contains("`bad_phase`") && problems[3].contains("阶段列"));
        assert!(problems[4].contains("`short`") && problems[4].contains("5 列"));

        let (rows, problems) = parse_relation_rows("没有任何表格\n");
        assert!(rows.is_empty());
        assert!(problems[0].contains("没有找到 4.1、4.2 关系表"));
    }

    #[test]
    fn ers_001_relation_differences_are_all_listed() {
        let mut contract = sample_relations();
        // has_endpoint：第 1 组起点少 host 多 cidr、第 2 组终点少 url、多一组
        contract[0].groups[0].from = types(&["business_system", "cidr"]);
        contract[0].groups[1].to = types(&["domain"]);
        contract[0]
            .groups
            .push(group(types(&["host"]), types(&["ip"])));
        // co_occurs：不再是任意
        contract[1].groups[0].to = types(&["ip"]);
        contract[1].symmetric = false;
        // pairs_with：同一组里仅顺序不同
        contract[2].groups[0].to = types(&["certificate", "public_key"]);
        // connects_to：身份属性与阶段
        contract[3].identity = codes(&["action"]);
        contract[3].phase = "M2".to_string();
        let mut problems = Vec::new();
        diff_relations(&sample_relations(), &contract, &mut problems);
        let all = problems.join("\n");
        assert!(
            all.contains("`has_endpoint` 的端点组数量不一致：文档 2 组，契约 3 组"),
            "{all}"
        );
        assert!(
            all.contains("`has_endpoint` 第 1 组的起点不一致：文档多出「host」，契约多出「cidr」"),
            "{all}"
        );
        assert!(
            all.contains("`has_endpoint` 第 2 组的终点不一致：文档多出「url」"),
            "{all}"
        );
        assert!(
            all.contains("`co_occurs` 第 1 组的终点不一致：文档是「任意」，契约是「ip」"),
            "{all}"
        );
        assert!(all.contains("`co_occurs` 的对称性不一致"), "{all}");
        assert!(
            all.contains("`pairs_with` 第 1 组的终点不一致：类型相同但顺序或重复不同"),
            "{all}"
        );
        assert!(
            all.contains(
                "`connects_to` 的身份属性不一致：文档「action、ports、protocol」，契约「action」"
            ),
            "{all}"
        );
        assert!(
            all.contains("`connects_to` 的阶段不一致：文档 M1，契约 M2"),
            "{all}"
        );

        let mut problems = Vec::new();
        diff_relations(&sample_relations(), &sample_relations(), &mut problems);
        assert!(problems.is_empty(), "{problems:#?}");
    }

    #[test]
    fn ers_001_missing_relation_and_order_are_reported() {
        let doc = sample_relations();
        let mut contract = sample_relations();
        contract.remove(1);
        let mut problems = Vec::new();
        diff_relations(&doc, &contract, &mut problems);
        assert_eq!(problems.len(), 1, "{problems:#?}");
        assert!(problems[0].contains("`co_occurs`") && problems[0].contains("RelationType::ALL"));

        let mut contract = sample_relations();
        contract.swap(2, 3);
        let mut problems = Vec::new();
        diff_relations(&doc, &contract, &mut problems);
        assert_eq!(problems.len(), 1, "{problems:#?}");
        assert!(problems[0].contains("顺序不一致") && problems[0].contains("第 3 项"));
    }

    #[test]
    fn ers_001_conventions_tuple_is_parsed() {
        let text = r#"
FEATURES = {}

ALL_ENTITY_TYPES: tuple = (
    # 网络与 Web 资产
    "ip", "cidr",
    "domain",  # 域名
    "url"
)

OTHER = ("a", "b")
"#;
        assert_eq!(
            parse_conventions_tuple(text),
            Ok(codes(&["ip", "cidr", "domain", "url"]))
        );
    }

    #[test]
    fn ers_001_conventions_tuple_problems_are_reported() {
        let missing = parse_conventions_tuple("FEATURES = {}\nOTHER = ('a',)\n");
        assert!(
            missing
                .as_ref()
                .is_err_and(|m| m.contains("未找到 ALL_ENTITY_TYPES")),
            "{missing:?}"
        );

        let unterminated = parse_conventions_tuple("ALL_ENTITY_TYPES: tuple = (\n    \"ip\",\n");
        assert!(
            unterminated.as_ref().is_err_and(|m| m.contains("没有结束")),
            "{unterminated:?}"
        );

        let garbage = parse_conventions_tuple(
            "ALL_ENTITY_TYPES: tuple = (\n    \"ip\",\n    EXTRA_TYPE,\n)\n",
        );
        assert!(
            garbage
                .as_ref()
                .is_err_and(|m| m.contains("第 3 行") && m.contains("EXTRA_TYPE")),
            "{garbage:?}"
        );
    }

    #[test]
    fn ers_001_conventions_differences_are_reported() {
        let contract: Vec<String> = EntityType::ALL.into_iter().map(entity_code).collect();
        let mut listed = contract.clone();
        listed.swap(0, 1);
        let mut problems = Vec::new();
        diff_code_lists(
            "实体类型",
            &NamedCodes("conventions.py", &listed),
            &NamedCodes("EntityType::ALL", &contract),
            &mut problems,
        );
        assert_eq!(problems.len(), 1, "{problems:#?}");
        assert!(problems[0].contains("顺序不一致") && problems[0].contains("conventions.py"));

        let mut listed = contract.clone();
        listed.pop();
        listed.push("not_a_type".to_string());
        let mut problems = Vec::new();
        diff_code_lists(
            "实体类型",
            &NamedCodes("conventions.py", &listed),
            &NamedCodes("EntityType::ALL", &contract),
            &mut problems,
        );
        assert_eq!(problems.len(), 2, "{problems:#?}");
    }

    /// 改动真实文档里以 `prefix` 开头的那一行，返回改动后的全文。
    fn mutate_line(text: &str, prefix: &str, change: impl Fn(&str) -> String) -> String {
        let mut changed = false;
        let lines: Vec<String> = text
            .lines()
            .map(|line| {
                if line.starts_with(prefix) {
                    changed = true;
                    change(line)
                } else {
                    line.to_string()
                }
            })
            .collect();
        assert!(changed, "文档里没有以 {prefix} 开头的行");
        lines.join("\n")
    }

    /// 一个改动用例：（改哪一行，怎么改，应当报出的内容）。
    type Mutation = (&'static str, fn(&str) -> String, &'static str);

    #[test]
    fn ers_001_ontology_document_mutations_are_detected() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("xtask 位于工作区根目录下");
        let text = fs::read_to_string(root.join(ONTOLOGY_DOC)).expect("读取 ontology.md");
        let cases: [Mutation; 7] = [
            (
                "| `webhook` |",
                |line| line.replace("| 是 |", "| — |"),
                "`webhook` 的秘密标记",
            ),
            (
                "| `webhook` |",
                |line| line.replace("| 确定性 |", "| 随机 |"),
                "`webhook` 的 ID 方式",
            ),
            (
                "| `ip` |",
                |line| line.replace("| M1 |", "| M2 |"),
                "`ip` 的阶段",
            ),
            (
                "| `trusts` |",
                |line| line.replace('↔', "→"),
                "`trusts` 的对称性",
            ),
            (
                "| `connects_to` |",
                |line| line.replace("action、protocol、ports", "action、protocol"),
                "`connects_to` 的身份属性",
            ),
            (
                "| `has_service` |",
                |line| {
                    // 去掉起点的最后一个类型
                    let (from, rest) = line.split_once(" → ").expect("有 →");
                    let cut = from.rfind('、').expect("起点不止一个类型");
                    format!("{} → {rest}", &from[..cut])
                },
                "`has_service` 第 1 组的起点",
            ),
            (
                "| `owned_by` |",
                |line| line.replace("→ organization、", "→ "),
                "`owned_by` 第 1 组的终点",
            ),
        ];
        for (prefix, change, expected) in cases {
            let mutated = mutate_line(&text, prefix, change);
            assert_ne!(
                mutated,
                text.replace("\r\n", "\n"),
                "{prefix} 的改动没有生效"
            );
            let problems = check_document(&mutated);
            assert_eq!(problems.len(), 1, "{prefix}：{problems:#?}");
            assert!(problems[0].contains(expected), "{prefix}：{problems:#?}");
        }
    }

    /// 在临时目录里放一份 conventions.py，返回检查结果；`None` 表示不创建文件。
    fn check_with_conventions(tag: &str, content: Option<&str>) -> Vec<String> {
        let root = std::env::temp_dir().join(format!(
            "clairmap-xtask-ontology-{tag}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        if let Some(content) = content {
            let file = root.join(CONVENTIONS);
            fs::create_dir_all(file.parent().expect("有父目录")).expect("创建目录");
            fs::write(&file, content).expect("写入 conventions.py");
        }
        let problems = check_conventions(&root);
        let _ = fs::remove_dir_all(&root);
        problems
    }

    #[test]
    fn ers_001_conventions_file_is_checked_against_the_contract() {
        let body: String = EntityType::ALL
            .into_iter()
            .map(|kind| format!("    \"{}\",\n", entity_code(kind)))
            .collect();
        let matching = format!("ALL_ENTITY_TYPES: tuple = (\n{body})\n");
        assert!(check_with_conventions("ok", Some(&matching)).is_empty());

        // 少一项
        let shorter = matching.replacen("    \"ip\",\n", "", 1);
        let problems = check_with_conventions("short", Some(&shorter));
        assert_eq!(problems.len(), 1, "{problems:#?}");
        assert!(problems[0].contains("`ip`") && problems[0].contains("conventions.py"));

        // 没有这个元组、没有这个文件：都是问题
        let problems = check_with_conventions("none", Some("FEATURES = {}\n"));
        assert!(
            problems.len() == 1 && problems[0].contains("未找到 ALL_ENTITY_TYPES"),
            "{problems:#?}"
        );
        let problems = check_with_conventions("nofile", None);
        assert!(
            problems.len() == 1 && problems[0].contains("未找到"),
            "{problems:#?}"
        );
    }

    #[test]
    fn ers_001_contract_side_has_the_expected_shape() {
        let entities = contract_entities();
        assert_eq!(entities.len(), 62);
        assert_eq!(entities[0].code, "ip");
        let k8s = entities
            .iter()
            .find(|row| row.code == "k8s_cluster")
            .expect("有 k8s_cluster");
        assert_eq!(k8s.id, IdKind::Random);
        let relations = contract_relations();
        assert_eq!(relations.len(), 52);
        let connects = relations
            .iter()
            .find(|row| row.code == "connects_to")
            .expect("有 connects_to");
        assert_eq!(connects.identity, codes(&["action", "ports", "protocol"]));
        let co_occurs = relations
            .iter()
            .find(|row| row.code == "co_occurs")
            .expect("有 co_occurs");
        assert_eq!(co_occurs.groups, [group(Side::Any, Side::Any)]);
    }

    #[test]
    fn ers_001_ontology_document_matches_the_contracts() {
        // 与 `cargo xtask ontology` 的文档部分相同：规范文档与 clairmap-contracts 不一致时，普通的 cargo test 也会失败
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("xtask 位于工作区根目录下");
        let text = fs::read_to_string(root.join(ONTOLOGY_DOC)).expect("读取 ontology.md");
        let problems = check_document(&text);
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

    #[test]
    fn arc_005_frozen_tables_match_the_document() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("xtask 位于工作区根目录下");
        let text = fs::read_to_string(root.join(ONTOLOGY_DOC)).expect("读取 ontology.md");
        let problems = check_frozen_tables(&text);
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

    #[test]
    fn arc_005_frozen_table_differences_are_reported() {
        const SECTION: &str = r#"### 2.6 冻结的小表与共享函数

下列表与函数属于契约，修改既有条目须升 canon_v，向命名空间前缀表追加条目不改任何既有 ID。

- **host_key()**：ip 或 FQDN（小写、去末尾点）；短主机名、localhost、loopback、0.0.0.0、link-local、通配地址不是全局主机键，绑定到文档所属主机，否则整体加前缀 `?doc:<document_id>#`。
- **site_key**：host_key，端口不是 80 或 443 时加 `:端口`。
- **normalize_path()**：去矩阵参数（`;jsessionid=` 等）；百分号解码非保留字符并统一大写十六进制；合并重复 `/`；解析 `.` 与 `..`；空路径补 `/`；url 与 web_path 共用，路径模板统一为 `{}` 仅用于 web_path。
- **秘密查询键表**：token、access_token、refresh_token、id_token、sign、signature、key、apikey、api_key、secret、client_secret、password、passwd、pwd、ticket、auth、sessionid、sid、x-amz-signature。
- **跟踪参数表**：utm_ 开头、spm、fbclid、gclid。
- **UDP 默认端口表**（无协议说明时取 udp）：53、67、68、69、123、161、162、500、514、520、1812、1813、4500。
- **协议到系统标识粒度表**：带端口（取 service 的完整规范值，缺端口补默认端口）：mysql 3306、postgresql 5432、oracle 1521、sqlserver 1433、mongodb 27017、redis 6379、memcached 11211、elasticsearch 9200、kafka 9092、amqp 5672、zookeeper 2181、ldap 389、ldaps 636、达梦 5236、人大金仓 54321、oceanbase 2881；主机级（忽略端口）：操作系统、ssh、rdp、winrm、telnet、控制台、vpn、堡垒机。
- **account 系统标识优先级**：`app:` > `cloud:` > `repo:` > `ad:` > 服务级 > 主机级 > 平台控制台域名；其余候选写别名；账号按最后一个 `@` 拆分。
- **命名空间前缀表**：app_id：android、ios、harmony、quickapp、wechat、wecom、alipay、douyin、baidu、kuaishou、qq、dingtalk、feishu、jd、meituan、apple_team、dcloud、wxpay_mch、alipay_pid、unionpay_mch，及 umeng、jpush、getui、amap、baidumap 等 SDK 前缀；social_account：qq、wechat、weibo、douyin、xiaohongshu、bilibili、telegram、dingtalk、feishu；chat_group：qq、wechat、dingtalk、feishu、wecom、telegram；remote_access_id：sunlogin、todesk、teamviewer、anydesk、rustdesk；cloud provider：aws、aliyun、tencent、huawei、azure、gcp、volcengine、baidu、ctyun、ecloud、wocloud、ucloud；对象存储：aws-s3、aliyun-oss、tencent-cos、huawei-obs、volc-tos、qiniu、azure-blob、minio；filing 体系：icp、psb、telecom_license、mlps、softcopyright、algorithm、crypto_product、sales_license、finance_license、medical_license、org_code、biz_reg_no。
- **地址小表**：汉字数字 零一二三四五六七八九十 转阿拉伯数字；弄、幢、座统一为栋。
- **哈希长度到算法**：32 md5、40 sha1、64 sha256、128 sha512；SM3 必须有关键词。
"#;
        let problems = check_frozen_tables(SECTION);
        assert!(problems.is_empty(), "{problems:#?}");

        let mutations = [
            ("access_token", "access-token", "秘密查询键表"),
            ("4500", "4501", "UDP 默认端口表"),
            ("baidumap", "baidu_map", "命名空间前缀表"),
            ("零一二三四五六七八九十", "零一二三四五六七八九", "地址小表"),
            ("64 sha256", "64 sha1", "哈希长度到算法"),
            ("> 服务级", "> 服务级别", "account 系统标识优先级"),
            ("堡垒机", "堡垒主机", "协议到系统标识粒度表"),
        ];
        for (from, to, label) in mutations {
            let mutated = SECTION.replace(from, to);
            assert_ne!(mutated, SECTION, "改动 {from} 应生效");
            let problems = check_frozen_tables(&mutated);
            assert!(
                problems.iter().any(|problem| problem.contains(label)),
                "改 {from} → {to} 应报「{label}」：{problems:#?}"
            );
        }
    }
}
