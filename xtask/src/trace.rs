//! 需求—测试追溯矩阵（ARC-004）。
//!
//! 测试来源：`#[test]` 函数名中的 `<模块小写>_<三位编号>`，以及测试中以 `REQ:` 开头的注释。
//! 验收记录来源：docs/acceptance/ 中的表格行，三列依次是编号、方式、结果：
//!
//! - 结果为"通过"：计入覆盖；
//! - 结果为"待验收"或"不通过"：矩阵单列一栏标出。`--strict`（阶段验收）时，有这样的行的 P0 需求**视为未覆盖**，
//!   即使它已有自动化测试：只验完一部分的需求（例如导入与列出验完了、预览与检索还没有）不能因为另一部分有测试就算验收通过，
//!   待验收的缺口要么补上验收、要么拆成别的需求，不能被测试盖住。
//!
//! 结果列只能是这三个值之一：编号合格（形如 `ING-001`）而结果写成别的（`待验收（部分）`、`未通过`、空），或编号不在需求清单里的行，
//! 一律报错（`cargo xtask trace` 与 `cargo xtask reqs` 都失败）——否则写错一个字就会让本该挡住阶段验收的“待验收”行悄悄失效。
//!
//! 待验收规则从 [`PENDING_STRICT_FROM_PHASE`]（M1）起生效：`--phase M0 --strict` 不看待验收行。M0 的验收记录里有等产品方评审、
//! 等 CI 首次运行的行（PLT-001、ARC-006 等），它们是 M0 收尾后才补的，M0 当时的验收口径是“测试或通过的记录”；
//! 若在 M0 就套用这条规则，`--phase M0 --strict` 会因这些评审行变红。M1 及以后（含不带 `--phase` 的全阶段检查）
//! 它们仍然开着的话会挡住阶段验收，这是想要的结果。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use regex::Regex;

use crate::reqs::{Docs, MODULES, Requirement, parse_requirements};

/// 待验收与不通过的行从这个阶段起让 `--strict` 把需求视为未覆盖（见模块文档）。
const PENDING_STRICT_FROM_PHASE: u32 = 1;

/// `cargo xtask trace` 的参数。
pub struct Options {
    /// 矩阵输出文件；缺省只打印摘要。
    pub out: Option<PathBuf>,
    /// 只检查最早阶段不晚于此阶段的需求，如 `M1`。
    pub phase: Option<String>,
    /// 有未覆盖的 P0 需求时返回失败（含有待验收或不通过记录的，见模块文档）。
    pub strict: bool,
}

/// 验收记录里的行，按编号归档。
#[derive(Debug, Default, PartialEq, Eq)]
struct Records {
    /// 结果为"通过"的行：需求编号 → 记录文件名。
    passed: BTreeMap<String, Vec<String>>,
    /// 结果为"待验收"或"不通过"的行：需求编号 → `文件名（结果）`。
    open: BTreeMap<String, Vec<String>>,
}

/// 一条需求在 `--strict` 下的判定。
#[derive(Debug, PartialEq, Eq)]
enum Strict {
    /// 在检查范围之外、不是 P0，或已覆盖且没有开着的验收记录。
    Fine,
    /// P0 需求没有自动化测试，也没有通过的验收记录。
    Uncovered,
    /// P0 需求有测试或通过的记录，但验收记录里还有待验收或不通过的行：视为未覆盖。
    Open,
}

/// 待验收规则在这次检查的范围里是否生效：不带 `--phase`（全阶段）或 `--phase` 不早于 [`PENDING_STRICT_FROM_PHASE`]。
fn pending_rule_applies(limit: Option<u32>) -> bool {
    limit.is_none_or(|max| max >= PENDING_STRICT_FROM_PHASE)
}

/// `covered`：有自动化测试或通过的验收记录；`open`：验收记录里有待验收或不通过的行；`limit`：`--phase` 的阶段号。
fn strict_status(
    requirement: &Requirement,
    covered: bool,
    open: bool,
    limit: Option<u32>,
) -> Strict {
    let in_scope =
        limit.is_none_or(|max| phase_number(&requirement.phase).is_some_and(|n| n <= max));
    if !in_scope || requirement.priority != "P0" {
        return Strict::Fine;
    }
    if !covered {
        return Strict::Uncovered;
    }
    if open && pending_rule_applies(limit) {
        return Strict::Open;
    }
    Strict::Fine
}

/// 生成追溯矩阵。
pub fn run(root: &Path, options: &Options) -> Result<()> {
    let docs = Docs::load(root)?;
    let all = parse_requirements(&docs.requirements);
    let known = known_ids(&all);
    let requirements: Vec<_> = all.into_iter().filter(|r| !r.deprecated).collect();
    let tests = scan_tests(root)?;
    let (records, record_errors) = scan_records(root, &known)?;
    if !record_errors.is_empty() {
        bail!("{}", format_record_errors(&record_errors));
    }
    let limit = options
        .phase
        .as_deref()
        .map(|phase| phase_number(phase).with_context(|| format!("阶段应写作 M0 到 M4：{phase}")))
        .transpose()?;

    let mut matrix = String::from(
        "# 需求—测试追溯矩阵\n\n> 由 `cargo xtask trace` 生成，请勿手工编辑。\n\n\
         | 编号 | 优先级 | 阶段 | 验收方式 | 自动化测试 | 验收记录 | 待验收或不通过 |\n|---|---|---|---|---|---|---|\n",
    );
    let mut covered = 0;
    let mut open_requirements = 0;
    let mut uncovered_p0 = Vec::new();
    let mut open_p0 = Vec::new();
    for requirement in &requirements {
        let tests_cell = tests
            .get(&requirement.id)
            .map(|v| v.join("<br>"))
            .unwrap_or_default();
        let records_cell = records
            .passed
            .get(&requirement.id)
            .map(|v| v.join("<br>"))
            .unwrap_or_default();
        let open_cell = records
            .open
            .get(&requirement.id)
            .map(|v| v.join("<br>"))
            .unwrap_or_default();
        let is_covered = !tests_cell.is_empty() || !records_cell.is_empty();
        if is_covered {
            covered += 1;
        }
        if !open_cell.is_empty() {
            open_requirements += 1;
        }
        match strict_status(requirement, is_covered, !open_cell.is_empty(), limit) {
            Strict::Fine => {}
            Strict::Uncovered => uncovered_p0.push(requirement.id.clone()),
            Strict::Open => open_p0.push(requirement.id.clone()),
        }
        matrix.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} |\n",
            requirement.id,
            requirement.priority,
            requirement.phase,
            requirement.methods(),
            dash(&tests_cell),
            dash(&records_cell),
            dash(&open_cell)
        ));
    }

    println!(
        "追溯矩阵：有效需求 {} 条，已有测试或验收记录 {covered} 条",
        requirements.len()
    );
    let scope = options
        .phase
        .as_deref()
        .map(|phase| format!("{phase} 及之前"))
        .unwrap_or_else(|| "全部阶段".to_string());
    println!("{scope}未覆盖的 P0 需求 {} 条", uncovered_p0.len());
    let rule = if pending_rule_applies(limit) {
        "--strict 时视为未覆盖"
    } else {
        "M0 阶段不适用该规则"
    };
    println!(
        "验收记录里有待验收或不通过的行的需求 {open_requirements} 条；{scope}的 P0 需求里，有测试或通过记录却仍有这样的行的 {} 条（{rule}）",
        open_p0.len()
    );
    if let Some(out) = &options.out {
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(out, matrix).with_context(|| format!("写入 {} 失败", out.display()))?;
        println!("已写入 {}", out.display());
    }
    if options.strict && (!uncovered_p0.is_empty() || !open_p0.is_empty()) {
        let mut problems = Vec::new();
        if !uncovered_p0.is_empty() {
            problems.push(format!(
                "以下 P0 需求没有测试或验收记录：{}",
                uncovered_p0.join("、")
            ));
        }
        if !open_p0.is_empty() {
            problems.push(format!(
                "以下 P0 需求的验收记录里还有待验收或不通过的行（视为未覆盖，见 docs/acceptance/）：{}",
                open_p0.join("、")
            ));
        }
        bail!("{}", problems.join("；"));
    }
    Ok(())
}

fn dash(text: &str) -> &str {
    if text.is_empty() { "—" } else { text }
}

fn phase_number(phase: &str) -> Option<u32> {
    phase.strip_prefix('M')?.parse().ok()
}

/// 扫描 crates/ 与 xtask/ 中的测试，返回 需求编号 → 测试位置。
fn scan_tests(root: &Path) -> Result<BTreeMap<String, Vec<String>>> {
    let function = Regex::new(r"\bfn\s+([A-Za-z0-9_]+)").expect("正则有效");
    let tag =
        Regex::new(r"REQ:\s*([A-Z]{3}-\d{3}(?:\s*[,，、]\s*[A-Z]{3}-\d{3})*)").expect("正则有效");
    let id = Regex::new(r"[A-Z]{3}-\d{3}").expect("正则有效");
    let mut files = Vec::new();
    for dir in ["crates", "xtask"] {
        crate::collect_files(&root.join(dir), "rs", &mut files)?;
    }
    let mut found: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for file in files {
        let text =
            fs::read_to_string(&file).with_context(|| format!("读取 {} 失败", file.display()))?;
        let relative = file
            .strip_prefix(root)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        let mut pending_test = false;
        for (index, line) in text.lines().enumerate() {
            let location = format!("{relative}:{}", index + 1);
            let trimmed = line.trim_start();
            if trimmed.starts_with("#[test]") || trimmed.starts_with("#[tokio::test") {
                pending_test = true;
                continue;
            }
            if pending_test {
                if let Some(caps) = function.captures(line) {
                    for requirement in ids_in_name(&caps[1]) {
                        found.entry(requirement).or_default().push(location.clone());
                    }
                    pending_test = false;
                } else if !(trimmed.is_empty()
                    || trimmed.starts_with("#[")
                    || trimmed.starts_with("//"))
                {
                    pending_test = false;
                }
            }
            for caps in tag.captures_iter(line) {
                for m in id.find_iter(&caps[1]) {
                    found
                        .entry(m.as_str().to_string())
                        .or_default()
                        .push(location.clone());
                }
            }
        }
    }
    for locations in found.values_mut() {
        locations.dedup();
    }
    Ok(found)
}

/// 从测试函数名中取出需求编号，如 `ing_004_batch_report_counts` → `ING-004`。
fn ids_in_name(name: &str) -> Vec<String> {
    let parts: Vec<&str> = name.split('_').collect();
    parts
        .windows(2)
        .filter_map(|pair| {
            let module = pair[0].to_ascii_uppercase();
            let number = pair[1];
            let is_number = number.len() == 3 && number.bytes().all(|b| b.is_ascii_digit());
            (is_number && MODULES.contains(&module.as_str())).then(|| format!("{module}-{number}"))
        })
        .collect()
}

/// 验收记录里的合法结果。
const RESULTS: [&str; 3] = ["通过", "待验收", "不通过"];

/// 需求清单里的全部编号（含已废弃的：对已废弃需求留的记录不算写错）。
fn known_ids(all: &[Requirement]) -> BTreeSet<String> {
    all.iter().map(|r| r.id.clone()).collect()
}

/// 把一个验收记录文件里的表格行归入 `records`：第一列是需求编号，第三列是结果（通过、待验收、不通过）。
/// 表头、分隔行与说明文字不算行；第一列是合格编号（`ING-001`）的行必须写对：编号要在需求清单 `known` 里，
/// 结果只能是三种取值之一（空也不行），否则记入 `errors`，不进 `records`。
fn parse_records(
    file_name: &str,
    text: &str,
    known: &BTreeSet<String>,
    records: &mut Records,
    errors: &mut Vec<String>,
) {
    let row_id = Regex::new(r"^[A-Z]{3}-\d{3}$").expect("正则有效");
    for (index, line) in text.lines().enumerate() {
        let cells: Vec<&str> = line
            .trim()
            .trim_matches('|')
            .split('|')
            .map(str::trim)
            .collect();
        // 表格行以竖线开头；没有竖线的只在有三列以上时才当作行（单独一个编号的说明文字不是行）
        let is_row = line.trim_start().starts_with('|') || cells.len() >= 3;
        if !is_row || !row_id.is_match(cells[0]) {
            continue;
        }
        let id = cells[0].to_string();
        let place = format!("docs/acceptance/{file_name}:{}", index + 1);
        if !known.contains(&id) {
            errors.push(format!(
                "{place}：{id} 不在需求清单（docs/requirements/01-requirements.md）里；编号写错的记录不会对应任何需求"
            ));
        }
        let result = cells.get(2).copied().unwrap_or_default();
        match result {
            "通过" => {
                let entry = records.passed.entry(id).or_default();
                if !entry.iter().any(|name| name == file_name) {
                    entry.push(file_name.to_string());
                }
            }
            "待验收" | "不通过" => {
                let label = format!("{file_name}（{result}）");
                let entry = records.open.entry(id).or_default();
                if !entry.contains(&label) {
                    entry.push(label);
                }
            }
            other => {
                let shown = if other.is_empty() {
                    "空".to_string()
                } else {
                    format!("「{other}」")
                };
                errors.push(format!(
                    "{place}：{id} 的结果应为 {}，实为 {shown}；写错的结果不会被当作“待验收”，这一行会悄悄失效（ARC-004，见 docs/acceptance/README.md）",
                    RESULTS.join("、")
                ));
            }
        }
    }
}

/// 扫描 docs/acceptance/ 中的验收记录，返回归档的记录与不合规的行（见 [`parse_records`]）。
fn scan_records(root: &Path, known: &BTreeSet<String>) -> Result<(Records, Vec<String>)> {
    let mut files = Vec::new();
    crate::collect_files(&root.join("docs").join("acceptance"), "md", &mut files)?;
    let mut records = Records::default();
    let mut errors = Vec::new();
    for file in files {
        let text =
            fs::read_to_string(&file).with_context(|| format!("读取 {} 失败", file.display()))?;
        let name = file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        parse_records(&name, &text, known, &mut records, &mut errors);
    }
    Ok((records, errors))
}

fn format_record_errors(errors: &[String]) -> String {
    let mut text = format!("验收记录有 {} 处不合规：", errors.len());
    for error in errors {
        text.push_str("\n  - ");
        text.push_str(error);
    }
    text
}

/// 验收记录里不合规的行（结果不是 通过 / 不通过 / 待验收，或编号不在需求清单里）。
/// `cargo xtask reqs` 把它们并入需求文档检查的问题清单；`cargo xtask trace` 遇到时直接失败。
pub(crate) fn record_errors(root: &Path, all: &[Requirement]) -> Result<Vec<String>> {
    Ok(scan_records(root, &known_ids(all))?.1)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    use super::{
        Options, Records, Requirement, Strict, ids_in_name, parse_records, pending_rule_applies,
        record_errors, run, strict_status,
    };
    use crate::reqs::{Docs, parse_requirements};

    #[test]
    fn arc_004_extracts_requirement_ids_from_test_names() {
        assert_eq!(ids_in_name("ing_004_batch_report_counts"), ["ING-004"]);
        assert_eq!(
            ids_in_name("sec_002_and_log_004_redaction"),
            ["SEC-002", "LOG-004"]
        );
        assert!(ids_in_name("abc_004_unknown_module").is_empty());
        assert!(ids_in_name("ing_04_too_short").is_empty());
    }

    fn requirement(id: &str, priority: &str, phase: &str) -> Requirement {
        Requirement {
            id: id.to_string(),
            module: id[..3].to_string(),
            number: id[4..].parse().expect("编号"),
            priority: priority.to_string(),
            phase: phase.to_string(),
            acceptance: "〔T〕测试".to_string(),
            deprecated: false,
        }
    }

    fn known(ids: &[&str]) -> BTreeSet<String> {
        ids.iter().map(ToString::to_string).collect()
    }

    /// 解析一个记录文件，返回（归档的记录，不合规的行）。
    fn parse(file_name: &str, text: &str, ids: &[&str]) -> (Records, Vec<String>) {
        let mut records = Records::default();
        let mut errors = Vec::new();
        parse_records(file_name, text, &known(ids), &mut records, &mut errors);
        (records, errors)
    }

    const KNOWN: [&str; 6] = [
        "ING-001", "ING-002", "ING-003", "NFR-002", "SEC-006", "PLT-001",
    ];

    const SAMPLE: &str = "# M1 验收记录\n\n> 状态：说明文字里提到 ING-001 | 待验收 不算行\n\nING-002\n\n\
        | 编号 | 方式 | 结果 | 日期 | 说明 |\n|---|---|---|---|---|\n\
        | ING-001 | T | 通过 | 2026-11-30 | 导入与列出 |\n\
        | ING-001 | T | 待验收 | | 预览与检索 |\n\
        | ING-001 | T | 待验收 | | 重复的行只记一次 |\n\
        | NFR-002 | T | 不通过 | 2026-11-30 | 吞吐未达标 |\n\
        | SEC-006 | T | 通过 | 2026-11-30 | 扫描无明文 |\n\
        | SEC-006 | T | 通过 | 2026-12-01 | 同一文件里再记一行 |\n\
        | ING-12 | T | 通过 | | 编号不合格：不是需求编号的写法，不当作记录行 |\n\
        | 说明 | T | 通过 | | 第一列不是编号 |\n";

    #[test]
    fn arc_004_acceptance_rows_are_sorted_into_passed_and_open() {
        let (mut records, errors) = parse("M1.md", SAMPLE, &KNOWN);
        assert_eq!(errors, Vec::<String>::new(), "样例里的行都合规");
        assert_eq!(
            records.passed.get("ING-001").map(Vec::as_slice),
            Some(&["M1.md".to_string()][..])
        );
        assert_eq!(
            records.passed.get("SEC-006").map(Vec::as_slice),
            Some(&["M1.md".to_string()][..]),
            "同一文件里的多行通过只记一次"
        );
        assert_eq!(
            records.open.get("ING-001").map(Vec::as_slice),
            Some(&["M1.md（待验收）".to_string()][..])
        );
        assert_eq!(
            records.open.get("NFR-002").map(Vec::as_slice),
            Some(&["M1.md（不通过）".to_string()][..])
        );
        // 不是记录行的：不合格的编号、说明文字、孤零零的一个编号
        for ignored in ["ING-002", "ING-12", "说明"] {
            assert!(!records.passed.contains_key(ignored), "{ignored}");
            assert!(!records.open.contains_key(ignored), "{ignored}");
        }
        // 多个文件的记录合并，并保留各自的文件名
        let mut more = Vec::new();
        parse_records(
            "M0.md",
            "| ING-001 | R | 待验收 | | 评审 |\n",
            &known(&KNOWN),
            &mut records,
            &mut more,
        );
        assert!(more.is_empty());
        assert_eq!(
            records.open["ING-001"],
            ["M1.md（待验收）", "M0.md（待验收）"]
        );
    }

    /// 编号合格而结果写错的行不能悄悄失效：`待验收（部分）`、`未通过`、`暂缓`、空，都是错误，而且不进归档。
    #[test]
    fn arc_004_rows_with_a_result_other_than_the_three_values_are_errors() {
        for (result, shown) in [
            ("暂缓", "「暂缓」"),
            ("待验收（部分）", "「待验收（部分）」"),
            ("未通过", "「未通过」"),
            ("通过(部分)", "「通过(部分)」"),
            ("PASS", "「PASS」"),
            ("", "空"),
        ] {
            let text = format!("| ING-002 | D | {result} | | 说明 |\n");
            let (records, errors) = parse("M1.md", &text, &KNOWN);
            assert_eq!(errors.len(), 1, "{result}：{errors:?}");
            assert!(
                errors[0].starts_with(
                    "docs/acceptance/M1.md:1：ING-002 的结果应为 通过、待验收、不通过"
                ) && errors[0].contains(shown),
                "{errors:?}"
            );
            assert!(
                !records.passed.contains_key("ING-002") && !records.open.contains_key("ING-002"),
                "写错的行不进归档：{result}"
            );
        }
        // 少于三列的行（缺结果列）同样是错误；行号是它在文件里的行号
        let text = "# 记录\n\n| 编号 | 方式 | 结果 |\n|---|---|---|\n| ING-001 | T | 通过 |\n| ING-002 | D |\n";
        let (records, errors) = parse("M1.md", text, &KNOWN);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            errors[0].starts_with("docs/acceptance/M1.md:6：ING-002") && errors[0].contains("空"),
            "{errors:?}"
        );
        assert!(records.passed.contains_key("ING-001"));
        // 一次报全：每个坏行一条
        let text = "| ING-001 | T | 暂缓 | | |\n| ING-002 | T | 通过 | | |\n| ING-003 | T | 未通过 | | |\n";
        let (records, errors) = parse("M1.md", text, &KNOWN);
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(errors[0].contains(":1：ING-001") && errors[1].contains(":3：ING-003"));
        assert!(records.passed.contains_key("ING-002"));
    }

    #[test]
    fn arc_004_rows_for_ids_outside_the_requirement_list_are_errors() {
        // 编号合格（三个大写字母、横线、三位数字）但不在需求清单里：写错了模块或序号
        for id in ["ING-999", "ABC-001", "ING-013", "SHA-256"] {
            let text = format!("| {id} | T | 通过 | | 说明 |\n");
            let (records, errors) = parse("M1.md", &text, &KNOWN);
            assert_eq!(errors.len(), 1, "{id}：{errors:?}");
            assert!(
                errors[0].starts_with("docs/acceptance/M1.md:1：")
                    && errors[0].contains(id)
                    && errors[0].contains("需求清单"),
                "{errors:?}"
            );
            // 结果本身是合法的：记录仍然归档（报错已经让检查失败，归档只是不再丢信息）
            assert!(records.passed.contains_key(id), "{id}");
        }
        // 编号错且结果也错：两条
        let (_, errors) = parse("M1.md", "| ING-999 | T | 暂缓 | | |\n", &KNOWN);
        assert_eq!(errors.len(), 2, "{errors:?}");
        // 需求清单里有的编号不报错
        let (_, errors) = parse("M1.md", "| PLT-001 | R I | 待验收 | | |\n", &KNOWN);
        assert!(errors.is_empty(), "{errors:?}");
    }

    fn copy_dir(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).expect("建目录");
        for entry in std::fs::read_dir(from).expect("读目录") {
            let entry = entry.expect("目录项");
            let target = to.join(entry.file_name());
            if entry.file_type().expect("类型").is_dir() {
                copy_dir(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), target).expect("复制");
            }
        }
    }

    /// 真实的验收记录全部合规；在副本里写错一行，`trace` 与 `reqs` 都要失败，并指出是哪个文件的哪一行。
    #[test]
    fn arc_004_malformed_acceptance_rows_fail_both_trace_and_reqs() {
        let root = crate::workspace_root();
        let docs = Docs::load(&root).expect("读取需求文档");
        let all = parse_requirements(&docs.requirements);
        assert_eq!(
            record_errors(&root, &all).expect("读取验收记录"),
            Vec::<String>::new(),
            "仓库里的验收记录应全部合规"
        );

        let copy =
            std::env::temp_dir().join(format!("clairmap-xtask-trace-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&copy);
        for part in ["requirements", "adr", "acceptance"] {
            copy_dir(&root.join("docs").join(part), &copy.join("docs").join(part));
        }
        let options = Options {
            out: None,
            phase: None,
            strict: false,
        };
        // 副本原样：两个检查都通过
        crate::reqs::run(&copy).expect("副本的需求文档检查应通过");
        run(&copy, &options).expect("副本的追溯应通过");

        let record = copy.join("docs").join("acceptance").join("M1.md");
        let original = std::fs::read_to_string(&record).expect("读取 M1.md");
        let first_id = all
            .iter()
            .find(|r| !r.deprecated)
            .expect("有需求")
            .id
            .clone();
        for bad in [
            format!("| {first_id} | T | 待验收（部分） | | 写错的结果 |"),
            "| ING-999 | T | 通过 | | 不存在的编号 |".to_string(),
        ] {
            let kept = original.trim_end();
            std::fs::write(&record, format!("{kept}\n{bad}\n")).expect("写 M1.md");
            let message = format!("{:#}", run(&copy, &options).expect_err("trace 应失败"));
            assert!(
                message.contains(&format!(
                    "docs/acceptance/M1.md:{}",
                    kept.lines().count() + 1
                )),
                "{message}"
            );
            assert!(message.contains("验收记录有 1 处不合规"), "{message}");
            let message = format!("{:#}", crate::reqs::run(&copy).expect_err("reqs 应失败"));
            assert!(message.contains("需求文档检查发现 1 个问题"), "{message}");
        }
        // 改回合规的写法，两个检查又都通过
        std::fs::write(&record, original).expect("还原 M1.md");
        crate::reqs::run(&copy).expect("还原后 reqs 通过");
        run(&copy, &options).expect("还原后 trace 通过");
        let _ = std::fs::remove_dir_all(&copy);
    }

    #[test]
    fn arc_004_open_rows_make_a_p0_requirement_uncovered_in_strict_mode_from_m1() {
        let p0_m1 = requirement("ING-001", "P0", "M1");
        // 有测试或通过的记录、没有待验收行：没问题
        assert_eq!(strict_status(&p0_m1, true, false, Some(1)), Strict::Fine);
        // 有测试，但验收记录里还有待验收的行：视为未覆盖，单独列出
        assert_eq!(strict_status(&p0_m1, true, true, Some(1)), Strict::Open);
        assert_eq!(strict_status(&p0_m1, true, true, None), Strict::Open);
        assert_eq!(strict_status(&p0_m1, true, true, Some(2)), Strict::Open);
        // 没有任何测试与通过的记录：是“未覆盖”，不论有没有待验收行
        assert_eq!(
            strict_status(&p0_m1, false, true, Some(1)),
            Strict::Uncovered
        );
        assert_eq!(strict_status(&p0_m1, false, false, None), Strict::Uncovered);
        // 只有 P0 受约束；检查范围之外的需求不看
        let p1 = requirement("ING-011", "P1", "M1");
        assert_eq!(strict_status(&p1, true, true, Some(1)), Strict::Fine);
        assert_eq!(strict_status(&p1, false, false, Some(1)), Strict::Fine);
        let later = requirement("NTE-007", "P0", "M3");
        assert_eq!(strict_status(&later, false, true, Some(1)), Strict::Fine);
        assert_eq!(
            strict_status(&later, false, true, Some(3)),
            Strict::Uncovered
        );
    }

    #[test]
    fn arc_004_m0_strict_check_does_not_look_at_open_rows() {
        // 待验收规则从 M1 起生效：M0 的验收记录里等评审、等 CI 的行不让 `--phase M0 --strict` 变红
        assert!(!pending_rule_applies(Some(0)));
        assert!(pending_rule_applies(Some(1)));
        assert!(pending_rule_applies(Some(4)));
        assert!(pending_rule_applies(None), "不带 --phase 是全阶段检查");
        let m0 = requirement("PLT-001", "P0", "M0");
        assert_eq!(strict_status(&m0, true, true, Some(0)), Strict::Fine);
        // 没有测试也没有通过记录的仍然是未覆盖，M0 也一样
        assert_eq!(strict_status(&m0, false, true, Some(0)), Strict::Uncovered);
        // 到了 M1 的阶段验收，M0 遗留的待验收行会挡住验收
        assert_eq!(strict_status(&m0, true, true, Some(1)), Strict::Open);
    }
}
