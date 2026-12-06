//! 落地校验（LLM-004；ADR-0039 D97）：模型说的每一项都要在原文里找得到，类型要在允许的范围里，关系的两端要合本体。
//!
//! - **实体**：`text` 必须逐字出现在本段的某个块里（比较前做轻量的规范化：全角 ASCII 转半角、连续空白并成一个、ASCII 不分大小写），
//!   落地位置是块 ID 与块内的字符偏移、长度（按原文算）；类型不认识的记 `unknown_type`，确定性格式类与秘密类型（以及 M3 之后的类型）
//!   记 `forbidden_type`，原文里找不到的记 `not_in_source`；
//! - **关系**：类型要在 [`super::template::RELATIONS`] 里；`from`、`to` 要是本次通过校验的实体（`bad_endpoint`），两端的类型要合本体
//!   （[`RelationType::allows`]，`bad_endpoint`）；`evidence` 要逐字出现在某个块里且包含两端的原文（`no_evidence`）；
//! - **表头映射**：列号要在表的列数以内（`out_of_range`），类型要在列类型里（`unknown_type`）；同一列只取第一条。
//!
//! 通过的记 `accepted`，没通过的记 `rejected` 与原因——都落库（拒绝的也留着，便于看模型错在哪、比对模板）。
//! 候选到此为止，不进入提及层。

use std::collections::HashSet;

use clairmap_contracts::ontology::{EntityType, RelationType};
use serde_json::Value;

use super::template::{self, COLUMN_TYPES, RELATIONS};

/// 一条落地校验后的候选。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Grounded {
    /// `entity` / `relation` / `classification` / `column`。
    pub(crate) kind: &'static str,
    pub(crate) label: String,
    pub(crate) value: String,
    pub(crate) block_id: Option<String>,
    pub(crate) offset: Option<u32>,
    pub(crate) length: Option<u32>,
    pub(crate) evidence: Option<String>,
    pub(crate) from: Option<String>,
    pub(crate) to: Option<String>,
    /// 拒绝原因；通过时为空。
    pub(crate) reason: Option<&'static str>,
}

impl Grounded {
    fn new(kind: &'static str, label: &str, value: &str) -> Self {
        Self {
            kind,
            label: label.to_string(),
            value: value.to_string(),
            block_id: None,
            offset: None,
            length: None,
            evidence: None,
            from: None,
            to: None,
            reason: None,
        }
    }

    fn reject(mut self, reason: &'static str) -> Self {
        self.reason = Some(reason);
        self
    }

    fn at(mut self, hit: &Hit) -> Self {
        self.block_id = Some(hit.block_id.clone());
        self.offset = Some(hit.offset);
        self.length = Some(hit.length);
        self
    }

    pub(crate) fn accepted(&self) -> bool {
        self.reason.is_none()
    }
}

/// 规范化一个字符：全角 ASCII 与全角空格转半角，ASCII 转小写，空白统一成空格。
fn fold(c: char) -> char {
    let c = match c {
        '\u{3000}' => ' ',
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(u32::from(c) - 0xFEE0).unwrap_or(c),
        _ => c,
    };
    if c.is_whitespace() {
        ' '
    } else {
        c.to_ascii_lowercase()
    }
}

/// 规范化后的文本与每个字符在原文里的字符位置（连续空白只留第一个）。
fn normalize(text: &str) -> (Vec<char>, Vec<usize>) {
    let mut chars = Vec::new();
    let mut origin = Vec::new();
    for (index, c) in text.chars().enumerate() {
        let folded = fold(c);
        if folded == ' ' && chars.last() == Some(&' ') {
            continue;
        }
        chars.push(folded);
        origin.push(index);
    }
    (chars, origin)
}

fn normalized_key(text: &str) -> Vec<char> {
    let (chars, _) = normalize(text.trim());
    chars
}

/// 原文里的一处命中。
#[derive(Debug, Clone)]
struct Hit {
    block_id: String,
    offset: u32,
    length: u32,
}

/// 在若干块里找 `needle`（规范化后逐字比较），取第一处。
fn find(blocks: &[(String, String)], needle: &str) -> Option<Hit> {
    let needle = normalized_key(needle);
    if needle.is_empty() {
        return None;
    }
    for (block_id, text) in blocks {
        let (chars, origin) = normalize(text);
        if chars.len() < needle.len() {
            continue;
        }
        if let Some(start) = chars
            .windows(needle.len())
            .position(|window| window == needle.as_slice())
        {
            let first = origin[start];
            let last = origin[start + needle.len() - 1];
            return Some(Hit {
                block_id: block_id.clone(),
                offset: u32::try_from(first).unwrap_or(u32::MAX),
                length: u32::try_from(last + 1 - first).unwrap_or(u32::MAX),
            });
        }
    }
    None
}

fn contains(haystack: &str, needle: &str) -> bool {
    let haystack = normalized_key(haystack);
    let needle = normalized_key(needle);
    !needle.is_empty()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle.as_slice())
}

/// 实体类型名 → 类型；不认识为 `None`。
fn entity_type(name: &str) -> Option<EntityType> {
    serde_json::from_value(Value::String(name.to_string())).ok()
}

fn relation_type(name: &str) -> Option<RelationType> {
    serde_json::from_value(Value::String(name.to_string())).ok()
}

fn text_of<'v>(item: &'v Value, key: &str) -> &'v str {
    item.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// 抽取任务（`note_extract` / `block_extract`）的落地校验。`output` 已通过 Schema 校验。
pub(crate) fn extraction(blocks: &[(String, String)], output: &Value) -> Vec<Grounded> {
    let allowed = template::model_entity_types();
    let mut results = Vec::new();
    // 通过的实体：规范化文本 → 类型。
    let mut accepted: Vec<(Vec<char>, EntityType)> = Vec::new();
    let mut seen = HashSet::new();
    for item in output
        .get("entities")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let label = text_of(item, "type");
        let text = text_of(item, "text").trim();
        if !seen.insert((label.to_string(), normalized_key(text))) {
            continue;
        }
        let candidate = Grounded::new("entity", label, text);
        let Some(kind) = entity_type(label) else {
            results.push(candidate.reject("unknown_type"));
            continue;
        };
        if !allowed.contains(&kind) {
            results.push(candidate.reject("forbidden_type"));
            continue;
        }
        match find(blocks, text) {
            Some(hit) => {
                let mut candidate = candidate.at(&hit);
                candidate.evidence = Some(text.to_string());
                accepted.push((normalized_key(text), kind));
                results.push(candidate);
            }
            None => results.push(candidate.reject("not_in_source")),
        }
    }
    let endpoint = |text: &str| {
        let key = normalized_key(text);
        accepted
            .iter()
            .find(|(entity, _)| *entity == key)
            .map(|(_, kind)| *kind)
    };
    let mut seen = HashSet::new();
    for item in output
        .get("relations")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let label = text_of(item, "type");
        let from = text_of(item, "from").trim();
        let to = text_of(item, "to").trim();
        let evidence = text_of(item, "evidence").trim();
        if !seen.insert((label.to_string(), normalized_key(from), normalized_key(to))) {
            continue;
        }
        let mut candidate = Grounded::new("relation", label, &format!("{from} → {to}"));
        candidate.from = Some(from.to_string());
        candidate.to = Some(to.to_string());
        candidate.evidence = Some(evidence.to_string());
        let Some(relation) = relation_type(label).filter(|relation| RELATIONS.contains(relation))
        else {
            results.push(candidate.reject("unknown_type"));
            continue;
        };
        let (Some(from_type), Some(to_type)) = (endpoint(from), endpoint(to)) else {
            results.push(candidate.reject("bad_endpoint"));
            continue;
        };
        if !relation.allows(from_type, to_type) {
            results.push(candidate.reject("bad_endpoint"));
            continue;
        }
        match find(blocks, evidence) {
            Some(hit) if contains(evidence, from) && contains(evidence, to) => {
                results.push(candidate.at(&hit));
            }
            _ => results.push(candidate.reject("no_evidence")),
        }
    }
    results
}

/// 表头映射的落地校验。`header` 是表头各列的（块 ID，表头文字），按列号排；`output` 已通过 Schema 校验。
pub(crate) fn header_map(header: &[(String, String)], output: &Value) -> Vec<Grounded> {
    let mut results = Vec::new();
    let mut seen = HashSet::new();
    for item in output
        .get("columns")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let index = item
            .get("index")
            .and_then(Value::as_u64)
            .unwrap_or(u64::MAX);
        let label = text_of(item, "type");
        if !seen.insert(index) {
            continue;
        }
        let candidate = Grounded::new("column", label, &index.to_string());
        let Some((block_id, text)) = usize::try_from(index)
            .ok()
            .and_then(|index| header.get(index))
        else {
            results.push(candidate.reject("out_of_range"));
            continue;
        };
        if !COLUMN_TYPES.contains(&label) {
            results.push(candidate.reject("unknown_type"));
            continue;
        }
        let mut candidate = candidate;
        candidate.block_id = Some(block_id.clone());
        candidate.offset = Some(0);
        candidate.length = Some(u32::try_from(text.chars().count()).unwrap_or(u32::MAX));
        candidate.evidence = Some(text.clone());
        results.push(candidate);
    }
    results
}

/// 文档分类：两条候选（类别与敏感度），没有落地位置。
pub(crate) fn classification(output: &Value) -> Vec<Grounded> {
    ["category", "sensitivity"]
        .into_iter()
        .map(|key| Grounded::new("classification", key, text_of(output, key)))
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn blocks() -> Vec<(String, String)> {
        vec![
            (
                "b1".to_string(),
                "信息中心的张三负责ＯＡ系统的运维。".to_string(),
            ),
            (
                "b2".to_string(),
                "李四  是 财务部 的成员，电话 13800000000。".to_string(),
            ),
        ]
    }

    #[test]
    fn llm_004_entities_must_be_found_in_the_source() {
        let output = json!({
            "entities": [
                {"type": "person", "text": "张三"},
                {"type": "business_system", "text": "OA系统"},
                {"type": "person", "text": "王五"},
                {"type": "phone", "text": "13800000000"},
                {"type": "spaceship", "text": "张三"},
                {"type": "person", "text": "李四 是"},
            ],
            "relations": [],
        });
        let results = extraction(&blocks(), &output);
        let by_text = |text: &str| results.iter().find(|item| item.value == text).unwrap();
        let zhang = by_text("张三");
        assert!(zhang.accepted());
        assert_eq!(
            (zhang.block_id.as_deref(), zhang.offset, zhang.length),
            (Some("b1"), Some(5), Some(2))
        );
        // 全角的 ＯＡ 与模型写的半角 OA 视为同一写法，位置按原文算。
        let oa = by_text("OA系统");
        assert!(oa.accepted());
        assert_eq!((oa.offset, oa.length), (Some(9), Some(4)));
        assert_eq!(by_text("王五").reason, Some("not_in_source"));
        assert_eq!(by_text("13800000000").reason, Some("forbidden_type"));
        assert!(
            results
                .iter()
                .any(|item| item.label == "spaceship" && item.reason == Some("unknown_type"))
        );
        // 连续空白规范化后命中，长度按原文（含两个空格）。
        let li = by_text("李四 是");
        assert!(li.accepted());
        assert_eq!(li.length, Some(5));
    }

    #[test]
    fn llm_004_relations_need_valid_endpoints_and_evidence() {
        let output = json!({
            "entities": [
                {"type": "person", "text": "张三"},
                {"type": "business_system", "text": "OA系统"},
                {"type": "person", "text": "李四"},
                {"type": "department", "text": "财务部"},
            ],
            "relations": [
                {"type": "responsible_for", "from": "张三", "to": "OA系统", "evidence": "张三负责ＯＡ系统的运维"},
                {"type": "member_of", "from": "李四", "to": "财务部", "evidence": "李四是财务部的成员"},
                {"type": "member_of", "from": "OA系统", "to": "张三", "evidence": "张三负责ＯＡ系统"},
                {"type": "member_of", "from": "王五", "to": "财务部", "evidence": "财务部"},
                {"type": "trusts", "from": "张三", "to": "李四", "evidence": "张三"},
            ],
        });
        let results = extraction(&blocks(), &output);
        let relations: Vec<_> = results
            .iter()
            .filter(|item| item.kind == "relation")
            .collect();
        assert!(relations[0].accepted(), "{:?}", relations[0]);
        assert_eq!(relations[0].block_id.as_deref(), Some("b1"));
        // 依据句不是原文（少了空格之外的字）→ 不在原文。
        assert_eq!(relations[1].reason, Some("no_evidence"));
        assert_eq!(relations[2].reason, Some("bad_endpoint"));
        assert_eq!(relations[3].reason, Some("bad_endpoint"));
        assert_eq!(relations[4].reason, Some("unknown_type"));
    }

    #[test]
    fn llm_004_header_columns_must_exist() {
        let header = vec![
            ("c0".to_string(), "姓名".to_string()),
            ("c1".to_string(), "手机".to_string()),
        ];
        let output = json!({"columns": [
            {"index": 0, "type": "person"},
            {"index": 1, "type": "phone"},
            {"index": 1, "type": "email"},
            {"index": 7, "type": "ip"},
        ]});
        let results = header_map(&header, &output);
        assert_eq!(results.len(), 3);
        assert!(results[0].accepted() && results[1].accepted());
        assert_eq!(results[1].block_id.as_deref(), Some("c1"));
        assert_eq!(results[2].reason, Some("out_of_range"));
    }
}
