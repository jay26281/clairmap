//! 需求文档校验（ARC-003、ARC-004）：编号、验收方式标记、交叉引用、决策引用、统计表、ADR 覆盖，
//! 以及验收记录（docs/acceptance/）的行是否写对（结果只能是 通过 / 不通过 / 待验收，编号要在需求清单里）。
//! 决策编号、ADR 编号与需求清单版本号的查重在子模块 `numbering` 里。

mod numbering;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};
use regex::Regex;

/// 需求清单中的模块代码。
pub const MODULES: [&str; 20] = [
    "PLT", "SEC", "PRJ", "ING", "NTE", "SBX", "PRS", "PRV", "EXT", "PLG", "LLM", "ERS", "GRF",
    "SCH", "RPT", "MCP", "LOG", "ARC", "NFR", "SYN",
];

/// 需求清单中的一条需求。
pub struct Requirement {
    /// 编号，如 `ING-004`。
    pub id: String,
    /// 模块代码。
    pub module: String,
    /// 模块内序号。
    pub number: u32,
    /// 优先级：P0 / P1 / P2。
    pub priority: String,
    /// 最早阶段，如 `M1`；无法识别时为空。
    pub phase: String,
    /// 验收标准原文。
    pub acceptance: String,
    /// 是否已废弃（需求列含"已废弃"）。
    pub deprecated: bool,
}

impl Requirement {
    /// 验收方式标记，如 `T/R`。
    pub fn methods(&self) -> String {
        let tag = Regex::new("〔([TDRI])〕").expect("正则有效");
        let mut methods: Vec<String> = Vec::new();
        for caps in tag.captures_iter(&self.acceptance) {
            let method = caps[1].to_string();
            if !methods.contains(&method) {
                methods.push(method);
            }
        }
        methods.join("/")
    }
}

/// docs/requirements/ 下的三份文档。
pub struct Docs {
    /// 需求清单。
    pub requirements: String,
    /// 需求解读与头脑风暴。
    pub analysis: String,
    /// 决策记录。
    pub decisions: String,
}

impl Docs {
    /// 读取三份文档。
    pub fn load(root: &Path) -> Result<Self> {
        let dir = root.join("docs").join("requirements");
        let read = |name: &str| {
            fs::read_to_string(dir.join(name))
                .with_context(|| format!("读取 docs/requirements/{name} 失败"))
        };
        Ok(Self {
            requirements: read("01-requirements.md")?,
            analysis: read("00-analysis.md")?,
            decisions: read("02-open-decisions.md")?,
        })
    }
}

/// 解析需求表格行：`| 编号 | 需求 | 优先级 | 阶段 | 验收标准 | 来源 |`。
pub fn parse_requirements(text: &str) -> Vec<Requirement> {
    let row = Regex::new(r"(?m)^\| ([A-Z]{3})-(\d{3}) \|(.+?)\| (P\d) \|(.+?)\|(.+?)\|(.+?)\|\s*$")
        .expect("正则有效");
    let phase = Regex::new(r"M\d").expect("正则有效");
    row.captures_iter(text)
        .map(|caps| {
            let module = caps[1].to_string();
            let number: u32 = caps[2].parse().unwrap_or_default();
            Requirement {
                id: format!("{module}-{}", &caps[2]),
                module,
                number,
                priority: caps[4].to_string(),
                phase: phase
                    .find(&caps[5])
                    .map(|m| m.as_str().to_string())
                    .unwrap_or_default(),
                acceptance: caps[6].trim().to_string(),
                deprecated: caps[3].contains("已废弃"),
            }
        })
        .collect()
}

/// 运行全部检查；发现问题时返回错误。
pub fn run(root: &Path) -> Result<()> {
    let docs = Docs::load(root)?;
    let all = parse_requirements(&docs.requirements);
    let mut errors = Vec::new();

    check_rows(&docs, &all, &mut errors);
    check_references(&docs, &all, &mut errors);
    check_decisions(&docs, &mut errors);
    check_stats(&docs, &all, &mut errors);
    check_adr_coverage(root, &docs, &mut errors)?;
    // 两条线各取了同一个号，文本上往往不冲突，合并之后靠这里发现
    let next = numbering::check(root, &docs, &mut errors)?;
    // 验收记录（docs/acceptance/）：结果写成三种取值之外的、编号不在需求清单里的行，会让待验收的行悄悄失效（ARC-004）
    errors.extend(crate::trace::record_errors(root, &all)?);
    errors.sort();
    errors.dedup();

    let active: Vec<&Requirement> = all.iter().filter(|r| !r.deprecated).collect();
    println!(
        "需求条目 {} 条：有效 {} 条，已废弃 {} 条",
        all.len(),
        active.len(),
        all.len() - active.len()
    );
    let mut by_phase: BTreeMap<&str, usize> = BTreeMap::new();
    for requirement in &active {
        *by_phase.entry(requirement.phase.as_str()).or_default() += 1;
    }
    let summary: Vec<String> = by_phase
        .iter()
        .map(|(phase, count)| format!("{phase} {count} 条"))
        .collect();
    println!("按最早阶段：{}", summary.join("、"));
    // 取号的人照着用：正式编号只在只改文档的设计 PR 里取，取号前先取回最新的 main
    println!("下一个可用的编号：{next}");

    if errors.is_empty() {
        println!("需求文档检查通过");
        return Ok(());
    }
    for error in &errors {
        eprintln!("  - {error}");
    }
    bail!("需求文档检查发现 {} 个问题", errors.len())
}

fn check_rows(docs: &Docs, all: &[Requirement], errors: &mut Vec<String>) {
    let id_lines = Regex::new(r"(?m)^\| [A-Z]{3}-\d{3} \|")
        .expect("正则有效")
        .find_iter(&docs.requirements)
        .count();
    if id_lines != all.len() {
        errors.push(format!(
            "有 {id_lines} 行以需求编号开头，但只解析出 {} 条，存在格式不规范的行",
            all.len()
        ));
    }
    let tag = Regex::new(r"^〔[TDRI]〕").expect("正则有效");
    let mut seen = BTreeSet::new();
    let mut numbers: BTreeMap<&str, Vec<u32>> = BTreeMap::new();
    for requirement in all {
        let id = &requirement.id;
        if !seen.insert(id.as_str()) {
            errors.push(format!("编号重复：{id}"));
        }
        if !MODULES.contains(&requirement.module.as_str()) {
            errors.push(format!("未知模块：{id}"));
        }
        if !tag.is_match(&requirement.acceptance) {
            errors.push(format!("验收标准缺少方式标记：{id}"));
        }
        if requirement.phase.is_empty() {
            errors.push(format!("阶段无法识别：{id}"));
        }
        numbers
            .entry(requirement.module.as_str())
            .or_default()
            .push(requirement.number);
    }
    for (module, list) in &mut numbers {
        list.sort_unstable();
        for (index, number) in list.iter().enumerate() {
            let expected = index + 1;
            if *number as usize != expected {
                errors.push(format!(
                    "{module} 编号不连续：第 {expected} 个应为 {expected:03}，实为 {number:03}"
                ));
                break;
            }
        }
    }
}

fn check_references(docs: &Docs, all: &[Requirement], errors: &mut Vec<String>) {
    let ids: BTreeSet<&str> = all.iter().map(|r| r.id.as_str()).collect();
    let deprecated: BTreeSet<&str> = all
        .iter()
        .filter(|r| r.deprecated)
        .map(|r| r.id.as_str())
        .collect();
    let reference = Regex::new(r"\b([A-Z]{3})-(\d{3})((?:/\d{3})*)").expect("正则有效");
    let wildcard = Regex::new(r"\b([A-Z]{3})-\*").expect("正则有效");
    let sources = [
        ("需求清单", &docs.requirements),
        ("需求解读", &docs.analysis),
        ("决策记录", &docs.decisions),
    ];
    for (name, text) in sources {
        let is_requirements = name == "需求清单";
        for caps in reference.captures_iter(text) {
            let module = &caps[1];
            if !MODULES.contains(&module) {
                continue;
            }
            let mut targets = vec![format!("{module}-{}", &caps[2])];
            targets.extend(
                caps[3]
                    .split('/')
                    .filter(|part| !part.is_empty())
                    .map(|part| format!("{module}-{part}")),
            );
            for target in targets {
                if !ids.contains(target.as_str()) {
                    errors.push(format!("{name}引用了不存在的需求：{target}"));
                } else if !is_requirements && deprecated.contains(target.as_str()) {
                    errors.push(format!("{name}引用了已废弃的需求：{target}"));
                }
            }
        }
        if !is_requirements {
            for caps in wildcard.captures_iter(text) {
                let module = &caps[1];
                if !MODULES.contains(&module) {
                    errors.push(format!("{name}引用了不存在的模块：{module}-*"));
                }
            }
        }
    }
}

fn check_decisions(docs: &Docs, errors: &mut Vec<String>) {
    let defined: BTreeSet<String> = Regex::new(r"(?m)^\| (D\d+) \|")
        .expect("正则有效")
        .captures_iter(&docs.decisions)
        .map(|caps| caps[1].to_string())
        .collect();
    let used = Regex::new(r"\bD(\d+)\b").expect("正则有效");
    for text in [&docs.requirements, &docs.analysis] {
        for caps in used.captures_iter(text) {
            let id = format!("D{}", &caps[1]);
            if !defined.contains(&id) {
                errors.push(format!("引用了未定义的决策：{id}"));
            }
        }
    }
}

fn check_stats(docs: &Docs, all: &[Requirement], errors: &mut Vec<String>) {
    let active: Vec<&Requirement> = all.iter().filter(|r| !r.deprecated).collect();
    let count = |module: Option<&str>| -> [usize; 4] {
        let rows: Vec<&&Requirement> = active
            .iter()
            .filter(|r| module.is_none_or(|m| r.module == m))
            .collect();
        let by_priority = |level: &str| rows.iter().filter(|r| r.priority == level).count();
        [
            rows.len(),
            by_priority("P0"),
            by_priority("P1"),
            by_priority("P2"),
        ]
    };

    let module_row = Regex::new(r"(?m)^\| ([A-Z]{3}) [^|]*\| (\d+) \| (\d+) \| (\d+) \| (\d+) \|")
        .expect("正则有效");
    let mut documented = BTreeSet::new();
    for caps in module_row.captures_iter(&docs.requirements) {
        let module = caps[1].to_string();
        let in_doc = [
            number(&caps[2]),
            number(&caps[3]),
            number(&caps[4]),
            number(&caps[5]),
        ];
        let actual = count(Some(module.as_str()));
        if in_doc != actual {
            errors.push(format!(
                "统计表 {module} 行为 {in_doc:?}（合计、P0、P1、P2），实际为 {actual:?}"
            ));
        }
        documented.insert(module);
    }
    for module in MODULES {
        if !documented.contains(module) {
            errors.push(format!("统计表缺少模块 {module}"));
        }
    }

    let total_row = Regex::new(
        r"(?m)^\| \*\*[^|]*\*\* \| \*\*(\d+)\*\* \| \*\*(\d+)\*\* \| \*\*(\d+)\*\* \| \*\*(\d+)\*\* \|",
    )
    .expect("正则有效");
    match total_row.captures(&docs.requirements) {
        Some(caps) => {
            let in_doc = [
                number(&caps[1]),
                number(&caps[2]),
                number(&caps[3]),
                number(&caps[4]),
            ];
            let actual = count(None);
            if in_doc != actual {
                errors.push(format!(
                    "统计表合计行为 {in_doc:?}（合计、P0、P1、P2），实际为 {actual:?}"
                ));
            }
        }
        None => errors.push("统计表缺少合计行".to_string()),
    }
}

fn number(text: &str) -> usize {
    text.parse().unwrap_or(usize::MAX)
}

/// 决策记录中"已决定"的每个条目（D 编号与 Q1–Q3）都要有一篇 ADR（ARC-003）。
fn check_adr_coverage(root: &Path, docs: &Docs, errors: &mut Vec<String>) -> Result<()> {
    let decided_part = docs.decisions.split("## 待决策").next().unwrap_or_default();
    let row = Regex::new(r"(?m)^\| (D\d+|Q\d+–Q\d+|Q\d+) \|").expect("正则有效");
    let range = Regex::new(r"^Q(\d+)–Q(\d+)$").expect("正则有效");
    let mut decided = Vec::new();
    for caps in row.captures_iter(decided_part) {
        let id = &caps[1];
        if let Some(bounds) = range.captures(id) {
            let first: u32 = bounds[1].parse()?;
            let last: u32 = bounds[2].parse()?;
            decided.extend((first..=last).map(|n| format!("Q{n}")));
        } else {
            decided.push(id.to_string());
        }
    }

    let mut files = Vec::new();
    crate::collect_files(&root.join("docs").join("adr"), "md", &mut files)?;
    let field = Regex::new(r"决策编号：([^\n]+)").expect("正则有效");
    let token = Regex::new(r"[DQ]\d+").expect("正则有效");
    let mut covered = BTreeSet::new();
    for file in files {
        let name = file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if name == "README.md" || name == "template.md" {
            continue;
        }
        let text =
            fs::read_to_string(&file).with_context(|| format!("读取 {} 失败", file.display()))?;
        for caps in field.captures_iter(&text) {
            covered.extend(token.find_iter(&caps[1]).map(|m| m.as_str().to_string()));
        }
    }
    for id in decided {
        if !covered.contains(&id) {
            errors.push(format!("已决定的 {id} 没有对应的 ADR（ARC-003）"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arc_004_parses_rows_and_flags_deprecated() {
        let text = "| ING-004 | **批次与导入报告**：说明 | P0 | M1 | 〔T〕计数一致 | R3 |\n\
                    | SYN-003 | **离线同步包**（已废弃）：说明 | P2 | M4 | 〔R〕已废弃，不验收 | 新增 |\n";
        let rows = parse_requirements(text);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, "ING-004");
        assert_eq!(rows[0].number, 4);
        assert_eq!(rows[0].phase, "M1");
        assert_eq!(rows[0].methods(), "T");
        assert!(!rows[0].deprecated);
        assert!(rows[1].deprecated);
    }
}
