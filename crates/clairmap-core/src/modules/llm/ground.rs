//! 落地校验（LLM-004；ADR-0041 D113）：模型说的每一项都要在原文里找得到，类型要在允许的范围里，关系的两端要合本体。
//!
//! - **实体**：值本身是 IP、邮箱、网址或 7 位以上号码的记 `forbidden_type`（不管模型安的什么类型）；AD 域不是域名写法、
//!   主机 / 数据库 / 网络区域里带口令常见符号的记 `bad_format`；`text` 必须逐字出现在本段的某个块里（比较前做轻量的规范化：全角 ASCII 转半角、连续空白并成一个、ASCII 不分大小写），
//!   落地位置是块 ID 与块内的字符偏移、长度（按原文算）；类型不认识的记 `unknown_type`，确定性格式类与秘密类型（以及 M3 之后的类型）
//!   记 `forbidden_type`，原文里找不到的记 `not_in_source`；
//! - **关系**：类型要在 [`super::template::RELATIONS`] 里；`from`、`to` 要是本次通过校验的实体（`bad_endpoint`），两端的类型要合本体
//!   （[`RelationType::allows`]，`bad_endpoint`；两端写反而反方向合本体的，方向由类型唯一确定，按反方向接受）；`evidence` 要逐字出现在某个块里且包含两端的原文（`no_evidence`）——只摘了半句的，扩到所在整句（按 。！？；与换行切）再看两端在不在；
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

    pub(super) fn column(block_id: &str, text: &str, index: u64, label: &str) -> Self {
        let mut candidate = Self::new("column", label, &index.to_string());
        candidate.block_id = Some(block_id.to_owned());
        candidate.offset = Some(0);
        candidate.length = Some(u32::try_from(text.chars().count()).unwrap_or(u32::MAX));
        candidate.evidence = Some(text.to_owned());
        candidate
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

/// 命中处所在的整句（按 。！？；与换行切，含句末标点）：模型常只摘半句，另一端在同一句的前后半句里。
fn sentence_around(blocks: &[(String, String)], hit: &Hit) -> Option<(String, Hit)> {
    let (_, text) = blocks.iter().find(|(id, _)| *id == hit.block_id)?;
    let chars: Vec<char> = text.chars().collect();
    let is_end = |c: char| matches!(c, '。' | '！' | '？' | '；' | '!' | '?' | ';' | '\n');
    let begin = usize::try_from(hit.offset).ok()?;
    let stop = begin + usize::try_from(hit.length).ok()?;
    let mut start = begin;
    while start > 0 && !is_end(chars[start - 1]) {
        start -= 1;
    }
    let mut end = stop.min(chars.len());
    while end < chars.len() && !is_end(chars[end]) {
        end += 1;
    }
    if end < chars.len() {
        end += 1;
    }
    let sentence: String = chars[start..end].iter().collect();
    let trimmed = sentence.trim_start();
    let start = start + (sentence.chars().count() - trimmed.chars().count());
    let sentence = trimmed.trim_end().to_string();
    Some((
        sentence.clone(),
        Hit {
            block_id: hit.block_id.clone(),
            offset: u32::try_from(start).ok()?,
            length: u32::try_from(sentence.chars().count()).ok()?,
        },
    ))
}

/// 值本身是确定性格式类：IP 地址、邮箱、网址，或 7 位以上的号码（电话、证件号、卡号）。
/// 模型把这类值安成别的类型（如把 IP 当主机名）也要拒绝，它们只由规则与校验器产出（D113）。
fn deterministic_looking(text: &str) -> bool {
    let text = text.trim();
    if text.parse::<std::net::IpAddr>().is_ok() {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return true;
    }
    if let Some((user, host)) = text.split_once('@')
        && !user.is_empty()
        && host.contains('.')
        && !host.contains('@')
    {
        return true;
    }
    let digits = text.chars().filter(char::is_ascii_digit).count();
    digits >= 7
        && text
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, ' ' | '-' | '+' | 'x' | 'X'))
}

/// 技术标识类实体的写法要像个名字：主机、数据库、网络区域里不该有口令常见的符号；AD 域要是域名的写法。
/// 不像的记 `bad_format`（常见于模型把口令、账号安成这些类型）。
fn fits_shape(kind: EntityType, text: &str) -> bool {
    const SECRET_MARKS: &[char] = &[
        '@', '!', '#', '$', '%', '^', '&', '*', '=', '+', '~', '`', '|', '\\', '/', '<', '>', '?',
        '\'', '"',
    ];
    match kind {
        EntityType::AdDomain => {
            let labels: Vec<&str> = text.split('.').collect();
            labels.len() >= 2
                && labels.iter().all(|label| {
                    !label.is_empty()
                        && label.len() <= 63
                        && !label.starts_with('-')
                        && !label.ends_with('-')
                        && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                })
        }
        EntityType::Host | EntityType::Database | EntityType::NetworkZone => {
            !text.contains(SECRET_MARKS)
        }
        _ => true,
    }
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
        // 类型不许，或值本身就是确定性格式类（IP、邮箱、号码、网址）而被安成了别的类型：都只由规则抽取。
        if !allowed.contains(&kind) || deterministic_looking(text) {
            results.push(candidate.reject("forbidden_type"));
            continue;
        }
        if !fits_shape(kind, text) {
            results.push(candidate.reject("bad_format"));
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
        let mut from = text_of(item, "from").trim();
        let mut to = text_of(item, "to").trim();
        let evidence = text_of(item, "evidence").trim();
        let relation = relation_type(label).filter(|relation| RELATIONS.contains(relation));
        let types = (endpoint(from), endpoint(to));
        // 两端写反了（本体只允许反方向，如 域 member_of 主机）：方向由两端的类型唯一确定，按反方向接受。
        if let (Some(relation), (Some(from_type), Some(to_type))) = (relation, types)
            && !relation.allows(from_type, to_type)
            && relation.allows(to_type, from_type)
        {
            std::mem::swap(&mut from, &mut to);
        }
        if !seen.insert((label.to_string(), normalized_key(from), normalized_key(to))) {
            continue;
        }
        let mut candidate = Grounded::new("relation", label, &format!("{from} → {to}"));
        candidate.from = Some(from.to_string());
        candidate.to = Some(to.to_string());
        candidate.evidence = Some(evidence.to_string());
        let Some(relation) = relation else {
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
            // 依据是原文但只摘了半句：扩到所在整句，整句里两端都在就以整句为依据。
            Some(hit) => match sentence_around(blocks, &hit) {
                Some((sentence, whole)) if contains(&sentence, from) && contains(&sentence, to) => {
                    candidate.evidence = Some(sentence);
                    results.push(candidate.at(&whole));
                }
                _ => results.push(candidate.reject("no_evidence")),
            },
            None => results.push(candidate.reject("no_evidence")),
        }
    }
    results
}

/// 表头映射的落地校验。`header` 是表头各列的（块 ID，表头文字），按列号排；`output` 已通过 Schema 校验。
pub(crate) fn header_map(header: &[(String, String)], output: &Value) -> Vec<Grounded> {
    let mut results = Vec::new();
    let items = output
        .get("columns")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let index_of = |item: &Value| {
        item.get("index")
            .and_then(Value::as_u64)
            .unwrap_or(u64::MAX)
    };
    let mut seen = HashSet::new();
    let mut duplicates = HashSet::new();
    for item in items {
        let index = index_of(item);
        if !seen.insert(index) {
            duplicates.insert(index);
        }
    }
    seen.clear();
    for item in items {
        let index = index_of(item);
        if !seen.insert(index) {
            continue;
        }
        let label = text_of(item, "type");
        let Some((block_id, text)) = usize::try_from(index)
            .ok()
            .and_then(|index| header.get(index))
        else {
            results.push(Grounded::new("column", label, &index.to_string()).reject("out_of_range"));
            continue;
        };
        let candidate = Grounded::column(block_id, text, index, label);
        results.push(if duplicates.contains(&index) {
            candidate.reject("ambiguous_column")
        } else if !COLUMN_TYPES.contains(&label) {
            candidate.reject("unknown_type")
        } else {
            candidate
        });
    }
    results
}

/// 文档分类：两条候选（类别与敏感度），没有落地位置。
pub(crate) fn classification(output: &Value) -> Vec<Grounded> {
    // 敏感度取模型给的与所勾要素的底线中较高的一个；勾的要素另记一条（`signals`，逗号分隔），便于看定级的依据。
    let rank = |level: &str| {
        template::SENSITIVITIES
            .iter()
            .position(|item| *item == level)
    };
    let signals: Vec<&str> = output
        .get("signals")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|name| template::SIGNALS.iter().any(|(known, _, _)| known == name))
        .collect();
    let mut sensitivity = text_of(output, "sensitivity");
    for name in &signals {
        if let Some((_, floor, _)) = template::SIGNALS.iter().find(|(known, _, _)| known == name)
            && rank(floor) > rank(sensitivity)
        {
            sensitivity = floor;
        }
    }
    vec![
        Grounded::new("classification", "category", text_of(output, "category")),
        Grounded::new("classification", "sensitivity", sensitivity),
        Grounded::new("classification", "signals", &signals.join(",")),
    ]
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
    fn llm_004_reversed_relation_is_taken_in_the_direction_the_ontology_allows() {
        // 部门 member_of 人不合本体，人 member_of 部门合：按反方向接受；两个方向都不合的照旧拒绝；
        // 反过来之后与已有的同一条关系重复的只留一条。
        let output = json!({
            "entities": [
                {"type": "person", "text": "李四"},
                {"type": "department", "text": "财务部"},
                {"type": "business_system", "text": "OA系统"},
                {"type": "person", "text": "张三"},
            ],
            "relations": [
                {"type": "member_of", "from": "财务部", "to": "李四", "evidence": "李四  是 财务部 的成员"},
                {"type": "member_of", "from": "李四", "to": "财务部", "evidence": "李四  是 财务部 的成员"},
                {"type": "responsible_for", "from": "OA系统", "to": "张三", "evidence": "张三负责ＯＡ系统的运维"},
                {"type": "member_of", "from": "OA系统", "to": "张三", "evidence": "张三负责ＯＡ系统"},
            ],
        });
        let results = extraction(&blocks(), &output);
        let relations: Vec<_> = results
            .iter()
            .filter(|item| item.kind == "relation")
            .collect();
        assert_eq!(relations.len(), 3, "{relations:?}");
        assert!(relations[0].accepted(), "{:?}", relations[0]);
        assert_eq!(relations[0].from.as_deref(), Some("李四"));
        assert_eq!(relations[0].to.as_deref(), Some("财务部"));
        assert_eq!(relations[0].value, "李四 → 财务部");
        assert!(relations[1].accepted(), "{:?}", relations[1]);
        assert_eq!(relations[1].from.as_deref(), Some("张三"));
        assert_eq!(relations[2].reason, Some("bad_endpoint"));
    }

    #[test]
    fn llm_004_half_sentence_evidence_is_widened_to_the_whole_sentence() {
        // 依据只摘了半句、另一端在同一句里：以整句为依据；整句里也没有的照旧拒绝；依据不是原文的照旧拒绝。
        let blocks = vec![(
            "b1".to_string(),
            "备忘：域控主机是 dc01，由信息安全部的吴刚管理。另有主机 web-02。".to_string(),
        )];
        let output = json!({
            "entities": [
                {"type": "person", "text": "吴刚"},
                {"type": "host", "text": "dc01"},
                {"type": "host", "text": "web-02"},
            ],
            "relations": [
                {"type": "responsible_for", "from": "吴刚", "to": "dc01", "evidence": "由信息安全部的吴刚管理"},
                {"type": "responsible_for", "from": "吴刚", "to": "web-02", "evidence": "由信息安全部的吴刚管理"},
                {"type": "manages", "from": "dc01", "to": "web-02", "evidence": "dc01 管理 web-02"},
            ],
        });
        let results = extraction(&blocks, &output);
        let relations: Vec<_> = results
            .iter()
            .filter(|item| item.kind == "relation")
            .collect();
        assert!(relations[0].accepted(), "{:?}", relations[0]);
        assert_eq!(
            relations[0].evidence.as_deref(),
            Some("备忘：域控主机是 dc01，由信息安全部的吴刚管理。")
        );
        assert_eq!(
            (relations[0].offset, relations[0].length),
            (Some(0), Some(26))
        );
        assert_eq!(relations[1].reason, Some("no_evidence"));
        assert_eq!(relations[2].reason, Some("no_evidence"));
    }

    #[test]
    fn llm_004_sensitivity_is_raised_to_the_floor_of_the_signals() {
        let level = |output: Value| {
            let results = classification(&output);
            (results[1].value.clone(), results[2].value.clone())
        };
        // 勾了证件号却给 sensitive：取底线 secret。
        assert_eq!(
            level(
                json!({"category": "inventory", "signals": ["personal_contact", "id_number"], "sensitivity": "sensitive"})
            ),
            (
                "secret".to_string(),
                "personal_contact,id_number".to_string()
            )
        );
        // 只往高调，不往低调；不认识的要素不算。
        assert_eq!(
            level(
                json!({"category": "log", "signals": ["public_release", "made_up"], "sensitivity": "secret"})
            ),
            ("secret".to_string(), "public_release".to_string())
        );
        // 没有要素：照模型给的。
        assert_eq!(
            level(json!({"category": "report", "signals": [], "sensitivity": "internal"})),
            ("internal".to_string(), String::new())
        );
    }

    #[test]
    fn llm_004_secret_or_deterministic_values_under_another_type_are_rejected() {
        // 模型把口令安成 AD 域、把 IP 安成主机、把手机号安成数据库：一律拒绝，正常的名字照常通过。
        let blocks = vec![(
            "b1".to_string(),
            "张伟把 OA 系统迁到 oa-app-03，口令 Lc@2026!xy，地址 10.20.3.15，域 corp.jiuyu.internal，电话 138-0013-8000，库 policy_db。"
                .to_string(),
        )];
        let output = json!({"entities": [
            {"type": "ad_domain", "text": "Lc@2026!xy"},
            {"type": "host", "text": "10.20.3.15"},
            {"type": "database", "text": "138-0013-8000"},
            {"type": "host", "text": "oa-app-03"},
            {"type": "ad_domain", "text": "corp.jiuyu.internal"},
            {"type": "database", "text": "policy_db"},
            {"type": "network_zone", "text": "Lc@2026!xy"},
        ], "relations": []});
        let results = extraction(&blocks, &output);
        let reasons: Vec<Option<&str>> = results.iter().map(|item| item.reason).collect();
        assert_eq!(
            reasons,
            vec![
                Some("bad_format"),
                Some("forbidden_type"),
                Some("forbidden_type"),
                None,
                None,
                None,
                Some("bad_format"),
            ]
        );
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
        assert!(results[0].accepted());
        assert_eq!(results[1].reason, Some("ambiguous_column"));
        assert_eq!(results[1].block_id.as_deref(), Some("c1"));
        assert_eq!(results[2].reason, Some("out_of_range"));
    }
}
