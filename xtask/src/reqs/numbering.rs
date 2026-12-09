//! 编号检查（ARC-003）：决策编号、ADR 编号、需求清单的版本号。
//!
//! 两条开发线各在自己的分支上取了同一个号，文本上往往不冲突：两篇 ADR 的文件名不同；决策表里的两行落在不同的小节；
//! 两边把标题改成同一个新版本时 git 会当成同一处改动干净合并。合并之后只有这里能发现
//! （`docs/process/parallel-development.md` 第 5 节）。
//!
//! 检查都是对文本的纯函数，读文件只在 [`check`] 里。

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use regex::Regex;

/// 下一个可用的编号。`cargo xtask reqs` 在结尾报出，取号的人照着用。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NextFree {
    /// 下一个决策编号（`D<n>`）。
    pub decision: u32,
    /// 下一个 ADR 编号（文件名里的四位数）。
    pub adr: u32,
    /// 需求清单的下一个版本号（主、次）。
    pub requirements_version: (u32, u32),
}

impl fmt::Display for NextFree {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (major, minor) = self.requirements_version;
        write!(
            f,
            "决策 D{}，ADR {:04}，需求清单 v{major}.{minor}",
            self.decision, self.adr
        )
    }
}

/// 一篇 ADR：文件名，与正文里“决策编号：”各行冒号之后的原文。
#[derive(Debug, Clone)]
pub struct AdrFile {
    /// 文件名，如 `0039-rules-and-extraction.md`。
    pub name: String,
    /// “决策编号：”字段的原文；绝大多数 ADR 恰好一行。
    pub decision_fields: Vec<String>,
}

/// 读 `docs/adr/` 与三份需求文档，做全部编号检查，返回下一个可用的编号。
pub fn check(root: &Path, docs: &super::Docs, errors: &mut Vec<String>) -> Result<NextFree> {
    let dir = root.join("docs").join("adr");
    let mut paths = Vec::new();
    crate::collect_files(&dir, "md", &mut paths)?;
    let field = Regex::new(r"决策编号：([^\n]+)").expect("正则有效");
    let mut files = Vec::new();
    let mut index = String::new();
    for path in paths {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if name == "template.md" {
            continue;
        }
        let text =
            fs::read_to_string(&path).with_context(|| format!("读取 {} 失败", path.display()))?;
        if name == "README.md" {
            index = text;
            continue;
        }
        files.push(AdrFile {
            name,
            decision_fields: field
                .captures_iter(&text)
                .map(|caps| caps[1].trim().to_string())
                .collect(),
        });
    }
    files.sort_by(|a, b| a.name.cmp(&b.name));

    let decisions = decision_numbers(&docs.decisions, errors);
    let last_adr = check_adrs(&files, &index, &decisions, errors);
    let version = check_requirements_version(&docs.requirements, errors);
    let (major, minor) = version.unwrap_or_default();
    Ok(NextFree {
        decision: decisions.last().map_or(1, |last| last + 1),
        adr: last_adr + 1,
        requirements_version: (major, minor + 1),
    })
}

/// 决策记录里每个以 `| D<n> |` 开头的表行定义一个决策。同一个号定义两次即报错；返回全部已定义的号。
pub fn decision_numbers(decisions: &str, errors: &mut Vec<String>) -> BTreeSet<u32> {
    let row = Regex::new(r"(?m)^\| D(\d+) \|").expect("正则有效");
    let mut defined = BTreeSet::new();
    for caps in row.captures_iter(decisions) {
        let Ok(number) = caps[1].parse::<u32>() else {
            errors.push(format!("决策编号写得不对：D{}", &caps[1]));
            continue;
        };
        if !defined.insert(number) {
            errors.push(format!(
                "决策编号重复定义：D{number}（决策记录里有两行以它开头；两条线各取了同一个号时，后合并的一方改号）"
            ));
        }
    }
    defined
}

/// “决策编号”一栏认领的编号：`D26、D35` 是两个，`D51–D58` 是八个，`Q1` 是一个。
///
/// 括号里的是说明，不算认领：`D29、D30（D31 见第 2 条）`、`D123、D124（立项时编为 D101、D102）`。
pub fn claimed_ids(field: &str) -> Vec<String> {
    let mut depth = 0usize;
    let mut plain = String::new();
    for ch in field.chars() {
        match ch {
            '（' | '(' => depth += 1,
            '）' | ')' => depth = depth.saturating_sub(1),
            _ if depth == 0 => plain.push(ch),
            _ => {}
        }
    }
    let token = Regex::new(r"([DQ])(\d+)(?:\s*[–—-]\s*[DQ]?(\d+))?").expect("正则有效");
    let mut ids = Vec::new();
    for caps in token.captures_iter(&plain) {
        let prefix = &caps[1];
        let Ok(first) = caps[2].parse::<u32>() else {
            continue;
        };
        let last = caps
            .get(3)
            .and_then(|m| m.as_str().parse::<u32>().ok())
            .unwrap_or(first);
        // 写反了或者跨度离谱的区间不展开，只取两端，免得一处笔误报出几百条
        if last >= first && last - first <= 500 {
            ids.extend((first..=last).map(|n| format!("{prefix}{n}")));
        } else {
            ids.push(format!("{prefix}{first}"));
            ids.push(format!("{prefix}{last}"));
        }
    }
    ids
}

/// ADR 的编号与索引：
///
/// - 文件名是“四位编号-名称.md”，编号不重复；
/// - 一个决策编号只归一篇 ADR，而且在决策记录里有定义；
/// - 索引（`docs/adr/README.md`）与文件一一对应，两处写的决策编号一致。
///
/// 返回最大的 ADR 编号（没有文件时为 0）。
pub fn check_adrs(
    files: &[AdrFile],
    index: &str,
    decisions: &BTreeSet<u32>,
    errors: &mut Vec<String>,
) -> u32 {
    let name_pattern = Regex::new(r"^(\d{4})-.+\.md$").expect("正则有效");
    let mut by_number: BTreeMap<u32, Vec<&str>> = BTreeMap::new();
    let mut owners: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    let mut claims_by_file: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for file in files {
        let name = file.name.as_str();
        let claims: BTreeSet<String> = file
            .decision_fields
            .iter()
            .flat_map(|field| claimed_ids(field))
            .collect();
        match name_pattern
            .captures(name)
            .and_then(|caps| caps[1].parse::<u32>().ok())
        {
            Some(number) => by_number.entry(number).or_default().push(name),
            None => errors.push(format!(
                "ADR 的文件名不是“四位编号-名称.md”：docs/adr/{name}"
            )),
        }
        for id in &claims {
            owners.entry(id.clone()).or_default().insert(name);
            let undefined = id
                .strip_prefix('D')
                .and_then(|digits| digits.parse::<u32>().ok())
                .is_some_and(|number| !decisions.contains(&number));
            if undefined {
                errors.push(format!("docs/adr/{name} 认领的 {id} 在决策记录里没有定义"));
            }
        }
        claims_by_file.insert(name, claims);
    }
    for (number, names) in &by_number {
        if names.len() > 1 {
            errors.push(format!(
                "ADR 编号重复：{number:04}（{}；后合并的一方改号）",
                names.join("、")
            ));
        }
    }
    for (id, names) in &owners {
        if names.len() > 1 {
            let names: Vec<&str> = names.iter().copied().collect();
            errors.push(format!(
                "{id} 被两篇 ADR 认领：{}（一个决策编号只归一篇 ADR；后合并的一方改号）",
                names.join("、")
            ));
        }
    }

    let row =
        Regex::new(r"(?m)^\| \[(\d{4})\]\(([^)]+)\) \|[^|\n]*\|([^|\n]*)\|").expect("正则有效");
    let mut indexed = BTreeSet::new();
    for caps in row.captures_iter(index) {
        let (label, link, column) = (&caps[1], &caps[2], &caps[3]);
        if !link.starts_with(label) {
            errors.push(format!("ADR 索引里 [{label}] 指向 {link}，编号对不上"));
        }
        if !indexed.insert(link.to_string()) {
            errors.push(format!("ADR 索引里 {link} 出现了两次"));
        }
        let Some(in_file) = claims_by_file.get(link) else {
            errors.push(format!("ADR 索引指向不存在的文件：docs/adr/{link}"));
            continue;
        };
        let in_index: BTreeSet<String> = claimed_ids(column).into_iter().collect();
        if &in_index != in_file {
            errors.push(format!(
                "ADR 索引里 {label} 的决策编号与 docs/adr/{link} 里写的不一致"
            ));
        }
    }
    for file in files {
        if !indexed.contains(&file.name) {
            errors.push(format!(
                "docs/adr/{} 没有写进索引（docs/adr/README.md）",
                file.name
            ));
        }
    }
    by_number.keys().next_back().copied().unwrap_or(0)
}

/// 需求清单的版本号：标题里的版本等于附录 C（修订记录）最新的一行；附录 C 里的版本不重复、从上到下递增。
///
/// 返回当前版本（标题与附录 C 里较大的那个）；两处都读不出来时为 `None`。
pub fn check_requirements_version(
    requirements: &str,
    errors: &mut Vec<String>,
) -> Option<(u32, u32)> {
    let version = |caps: &regex::Captures<'_>| -> Option<(u32, u32)> {
        Some((caps[1].parse().ok()?, caps[2].parse().ok()?))
    };
    let title = Regex::new(r"(?m)^# 需求清单 v(\d+)\.(\d+)")
        .expect("正则有效")
        .captures(requirements)
        .and_then(|caps| version(&caps));
    if title.is_none() {
        errors.push("需求清单的标题里没有版本号（应为“# 需求清单 v<主>.<次>”）".to_string());
    }

    let mut rows: Vec<(u32, u32)> = Vec::new();
    match requirements.split_once("## 附录 C") {
        Some((_, appendix)) => {
            let row = Regex::new(r"(?m)^\| v(\d+)\.(\d+) \|").expect("正则有效");
            rows.extend(
                row.captures_iter(appendix)
                    .filter_map(|caps| version(&caps)),
            );
        }
        None => errors.push("需求清单缺少“## 附录 C”（修订记录）".to_string()),
    }
    let mut seen = BTreeSet::new();
    for (index, current) in rows.iter().enumerate() {
        let (major, minor) = *current;
        if !seen.insert(*current) {
            errors.push(format!(
                "附录 C 里 v{major}.{minor} 出现了两次（两条线各取了同一个版本号时，后合并的一方改号）"
            ));
            continue;
        }
        if let Some(previous) = index.checked_sub(1).map(|at| rows[at])
            && *current < previous
        {
            errors.push(format!(
                "附录 C 的版本号不是递增的：v{major}.{minor} 排在 v{}.{} 之后",
                previous.0, previous.1
            ));
        }
    }
    let latest = rows.iter().max().copied();
    if let (Some(title), Some(last)) = (title, rows.last().copied())
        && title != last
    {
        errors.push(format!(
            "需求清单的标题是 v{}.{}，附录 C 最新的一行是 v{}.{}",
            title.0, title.1, last.0, last.1
        ));
    }
    title.max(latest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adr(name: &str, field: &str) -> AdrFile {
        AdrFile {
            name: name.to_string(),
            decision_fields: vec![field.to_string()],
        }
    }

    fn index_row(file: &AdrFile) -> String {
        format!(
            "| [{}]({}) | 标题 | {} | 已接受 | 2026-12-09 |\n",
            &file.name[..4],
            file.name,
            file.decision_fields.join("、")
        )
    }

    fn index_of(files: &[AdrFile]) -> String {
        files.iter().map(index_row).collect()
    }

    fn adr_errors(files: &[AdrFile], index: &str, decisions: &[u32]) -> Vec<String> {
        let mut errors = Vec::new();
        let decisions: BTreeSet<u32> = decisions.iter().copied().collect();
        check_adrs(files, index, &decisions, &mut errors);
        errors
    }

    #[test]
    fn arc_003_a_decision_number_defined_twice_is_reported() {
        // 两条线各取了 D3：两行内容不同、落在不同小节，git 合并不会冲突
        let text = "## 已决定\n\n| 编号 | 议题 |\n|---|---|\n| D1 | 甲 |\n| D2 | 乙 |\n| D3 | 实体线的决定 |\n\n\
                    ## 界面的决定\n\n| D3 | 界面线的决定 |\n| D4 | 丁 |\n";
        let mut errors = Vec::new();
        let defined = decision_numbers(text, &mut errors);
        assert_eq!(defined.into_iter().collect::<Vec<_>>(), [1, 2, 3, 4]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("决策编号重复定义：D3"), "{errors:?}");

        let mut errors = Vec::new();
        decision_numbers(
            "| D1 | 甲 |\n| D2 | 乙 |\n正文里提到 D1 不算定义\n",
            &mut errors,
        );
        assert!(errors.is_empty(), "{errors:?}");
    }

    #[test]
    fn arc_003_claims_expand_ranges_and_skip_parenthesized_notes() {
        assert_eq!(claimed_ids("D26、D35"), ["D26", "D35"]);
        assert_eq!(claimed_ids("D51–D54"), ["D51", "D52", "D53", "D54"]);
        assert_eq!(claimed_ids("Q1"), ["Q1"]);
        // 括号里的说明不算认领：这里的 D101–D106 是改号之前的旧号，现在归另一篇 ADR
        assert_eq!(
            claimed_ids(
                "D123、D124、D103–D104（立项时编为 D101–D106；D101、D102 与另一篇重号（见说明））"
            ),
            ["D123", "D124", "D103", "D104"]
        );
        assert_eq!(
            claimed_ids("D29、D30（D31 见第 2 条）、D32"),
            ["D29", "D30", "D32"]
        );
        // 写反的区间不展开
        assert_eq!(claimed_ids("D9–D7"), ["D9", "D7"]);
        assert!(claimed_ids("无").is_empty());
    }

    #[test]
    fn arc_003_two_adrs_taking_the_same_number_are_reported() {
        // 两条线各写了一篇 0003：文件名不同，git 合并不会冲突
        let files = [
            adr("0001-a.md", "D1"),
            adr("0002-b.md", "D2"),
            adr("0003-entity.md", "D3"),
            adr("0003-search.md", "D4"),
        ];
        let errors = adr_errors(&files, &index_of(&files), &[1, 2, 3, 4]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            errors[0].contains("ADR 编号重复：0003（0003-entity.md、0003-search.md"),
            "{errors:?}"
        );

        let files = [adr("0001-a.md", "D1"), adr("adr-two.md", "D2")];
        let errors = adr_errors(&files, &index_of(&files[..1]), &[1, 2]);
        assert!(
            errors
                .iter()
                .any(|e| e.contains("文件名不是“四位编号-名称.md”：docs/adr/adr-two.md")),
            "{errors:?}"
        );
    }

    #[test]
    fn arc_003_a_decision_claimed_by_two_adrs_or_undefined_is_reported() {
        // 第二篇的区间 D3–D5 与第一篇的 D3 重叠
        let files = [adr("0001-a.md", "D1–D3"), adr("0002-b.md", "D3–D5")];
        let errors = adr_errors(&files, &index_of(&files), &[1, 2, 3, 4, 5]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            errors[0].contains("D3 被两篇 ADR 认领：0001-a.md、0002-b.md"),
            "{errors:?}"
        );

        // 括号里提到别人的号不算认领
        let files = [
            adr("0001-a.md", "D1、D2"),
            adr("0002-b.md", "D3（立项时编为 D1；与 0001 重号后改）"),
        ];
        assert!(adr_errors(&files, &index_of(&files), &[1, 2, 3]).is_empty());

        // ADR 认领了决策记录里没有的号
        let files = [adr("0001-a.md", "D1、D7"), adr("0002-b.md", "Q1")];
        let errors = adr_errors(&files, &index_of(&files), &[1]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            errors[0].contains("docs/adr/0001-a.md 认领的 D7 在决策记录里没有定义"),
            "{errors:?}"
        );
    }

    #[test]
    fn arc_003_the_adr_index_matches_the_files() {
        let files = [adr("0001-a.md", "D1"), adr("0002-b.md", "D2–D3")];
        let good = index_of(&files);
        assert!(adr_errors(&files, &good, &[1, 2, 3]).is_empty());

        // 文件没进索引
        let errors = adr_errors(&files, &index_row(&files[0]), &[1, 2, 3]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            errors[0].contains("docs/adr/0002-b.md 没有写进索引"),
            "{errors:?}"
        );

        // 索引指向不存在的文件、同一篇出现两次、链接文字与文件编号对不上
        let index = format!(
            "{good}{}| [0003](0003-gone.md) | 标题 | D9 | 已接受 | 2026-12-09 |\n\
             | [0007](0002-b.md) | 标题 | D2–D3 | 已接受 | 2026-12-09 |\n",
            index_row(&files[0])
        );
        let errors = adr_errors(&files, &index, &[1, 2, 3]);
        for expected in [
            "ADR 索引里 0001-a.md 出现了两次",
            "ADR 索引指向不存在的文件：docs/adr/0003-gone.md",
            "ADR 索引里 [0007] 指向 0002-b.md，编号对不上",
            "ADR 索引里 0002-b.md 出现了两次",
        ] {
            assert!(
                errors.iter().any(|e| e.contains(expected)),
                "{expected}：{errors:?}"
            );
        }
        assert_eq!(errors.len(), 4, "{errors:?}");

        // 改号只改了一处：文件里是 D2–D3，索引里还是旧的 D2、D4
        let index = format!(
            "{}| [0002](0002-b.md) | 标题 | D2、D4 | 已接受 | 2026-12-09 |\n",
            index_row(&files[0])
        );
        let errors = adr_errors(&files, &index, &[1, 2, 3, 4]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            errors[0].contains("ADR 索引里 0002 的决策编号与 docs/adr/0002-b.md 里写的不一致"),
            "{errors:?}"
        );
    }

    fn requirements(title: &str, rows: &[&str]) -> String {
        let mut text = format!(
            "# 需求清单 {title}（定稿后修订）\n\n> 说明里提到 v0.5 定稿\n\n## 附录 C：修订记录\n\n| 版本 | 日期 | 说明 |\n|---|---|---|\n"
        );
        for row in rows {
            text.push_str(&format!("| {row} | 2026-12-09 | 说明 |\n"));
        }
        text.push_str("\n### v0.3 的修订明细\n\n正文里写 v9.9 不算。\n");
        text
    }

    #[test]
    fn arc_003_requirements_version_matches_appendix_c_and_never_repeats() {
        let mut errors = Vec::new();
        // 跳号是允许的（v0.4 当年就跳过了）
        let text = requirements("v0.5", &["v0.1", "v0.2", "v0.3", "v0.5"]);
        assert_eq!(check_requirements_version(&text, &mut errors), Some((0, 5)));
        assert!(errors.is_empty(), "{errors:?}");

        // 两条线各升到 v0.6：标题那一行两边改得一样，git 干净合并；附录 C 里留下两行 v0.6
        let text = requirements("v0.6", &["v0.5", "v0.6", "v0.6"]);
        let mut errors = Vec::new();
        assert_eq!(check_requirements_version(&text, &mut errors), Some((0, 6)));
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            errors[0].contains("附录 C 里 v0.6 出现了两次"),
            "{errors:?}"
        );

        // 附录 C 加了一行，标题没跟上
        let text = requirements("v0.5", &["v0.5", "v0.6"]);
        let mut errors = Vec::new();
        assert_eq!(check_requirements_version(&text, &mut errors), Some((0, 6)));
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            errors[0].contains("需求清单的标题是 v0.5，附录 C 最新的一行是 v0.6"),
            "{errors:?}"
        );

        // 次版本按数值比较：v0.10 在 v0.9 之后
        let text = requirements("v0.10", &["v0.9", "v0.10"]);
        let mut errors = Vec::new();
        assert_eq!(
            check_requirements_version(&text, &mut errors),
            Some((0, 10))
        );
        assert!(errors.is_empty(), "{errors:?}");

        let text = requirements("v0.9", &["v0.10", "v0.9"]);
        let mut errors = Vec::new();
        check_requirements_version(&text, &mut errors);
        assert!(
            errors
                .iter()
                .any(|e| e.contains("附录 C 的版本号不是递增的：v0.9 排在 v0.10 之后")),
            "{errors:?}"
        );

        let mut errors = Vec::new();
        assert_eq!(
            check_requirements_version("# 需求清单\n", &mut errors),
            None
        );
        assert_eq!(errors.len(), 2, "{errors:?}");
    }

    #[test]
    fn arc_003_next_free_numbers_are_printed_ready_to_use() {
        let next = NextFree {
            decision: 125,
            adr: 43,
            requirements_version: (0, 19),
        };
        assert_eq!(next.to_string(), "决策 D125，ADR 0043，需求清单 v0.19");
    }

    /// 仓库里现在的文档通过全部编号检查，而且报出的下一个编号紧跟在已有的最大编号之后。
    #[test]
    fn arc_003_the_repository_documents_pass_the_numbering_checks() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("xtask 在工作区根目录下");
        let docs = crate::reqs::Docs::load(root).expect("读取需求文档");
        let mut errors = Vec::new();
        let next = check(root, &docs, &mut errors).expect("读取 ADR");
        assert!(errors.is_empty(), "{errors:?}");
        let defined = decision_numbers(&docs.decisions, &mut Vec::new());
        assert_eq!(Some(next.decision), defined.last().map(|last| last + 1));
        assert!(next.adr > 42, "ADR 编号至少已经用到 0042：{next}");
        assert!(next.requirements_version >= (0, 19), "{next}");
    }
}
