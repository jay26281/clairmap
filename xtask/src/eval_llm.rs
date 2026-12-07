//! 语义分析的真模型评测（LLM-006、LLM-003、LLM-004；ADR-0041）：
//!
//! ```text
//! cargo xtask eval-llm --config <名称> [--key-dir <目录>] [--data-dir <目录>] [--api-key-env <变量>] [--tier <1-3>]
//!                      [--cases <文件>] [--task <任务,…>] [--limit <N>] [--probe] [--server-pid <PID>]
//!                      [--profile release|dev] [--out <文件>] [--json] [--keep] [--dir <目录>]
//! ```
//!
//! 读本机已保存的模型配置（`clairmap llm config-show <名称> --json`，按 `--key-dir`、`--data-dir` 或缺省位置），
//! 在一个临时的密钥目录与数据目录里照抄一份（API Key 不导出：有 Key 的配置用 `--api-key-env` 给），
//! 把 `testdata/llm-eval/cases.json` 的虚构样本写进临时项目（随手记与 CSV 导入，经沙箱解析），
//! 再逐条 `clairmap llm run --document <文档> --task <任务> --config <名称> --json`，按标注评分。
//! 被测的是产品本身：同一条调用路径、同一个出机闸门、同一套落地校验。
//!
//! 输出：按任务的准确率（分类：类别与敏感度；随手记：实体与关系的精确率、召回率、F1（1 档只抽实体，关系不评），注入与禁抽类型的违规数；
//! 表头映射：列的准确率）、每条样本的耗时、失败数，以及按档汇总。`--probe` 先跑一遍 `llm test`（速度、结构化方式、
//! 建议档位）；`--server-pid` 在 Linux 上每条样本后读一次推理服务进程的常驻内存，报峰值（选型实验用）。
//!
//! 能在 Windows 上对着网络地址跑（任务书第 2 条第 5 点）：只用标准库启动子进程，路径与可执行文件名按平台拼。
//! 工作目录在 `target/eval-llm/` 下，结束时删除（`--keep` 保留）；评测集是虚构数据，结果不入库、不随产品发布。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use clairmap_contracts::ontology::{EntityType, RelationType};
use serde_json::{Value, json};

/// 缺省的评测集（相对工作区根）。
const DEFAULT_CASES: &str = "testdata/llm-eval/cases.json";
/// 留出集：改提示词时不看它的错例，只用来复核改动没有对 `cases.json` 过拟合（`--cases` 指定）。
#[cfg(test)]
const HOLDOUT_CASES: &str = "testdata/llm-eval/holdout.json";

/// 测试标记（testdata/README.md 第 2 条）：每条样本都要带。
const MARKER: &str = "【测试样本·虚拟数据】";

/// 分类的类别与敏感度（与 `clairmap-core` 的 `modules/llm/template.rs` 一致；改了两边一起改）。
const CATEGORIES: &[&str] = &[
    "regulation",
    "technical",
    "inventory",
    "configuration",
    "log",
    "report",
    "correspondence",
    "contract",
    "other",
];
const SENSITIVITIES: &[&str] = &["public", "internal", "sensitive", "secret"];

/// 表头映射的列类型（同上）。
const COLUMN_TYPES: &[&str] = &[
    "person",
    "phone",
    "email",
    "id_card",
    "bank_card",
    "account",
    "credential",
    "ip",
    "host",
    "mac",
    "domain",
    "url",
    "department",
    "organization",
    "business_system",
    "address",
    "date",
    "other",
];

/// 评测的任务与各自的最低档（ADR-0041 D111；与 `LlmTask::min_tier` 一致）。
const TASKS: &[(&str, u8)] = &[("classify", 1), ("note_extract", 1), ("header_map", 1)];

/// 抽取开始要关系的最低档（与核心 `route::profile` 的 `relations` 一致）：1 档只抽实体，关系不评。
const RELATIONS_MIN_TIER: u8 = 2;

/// 各档的验收目标值：本档全部任务都评了时，平均准确率不低于它（LLM-006；1 档用户 2026-12-07 定为 95%，
/// 2、3 档按任务书留空）。只评了部分任务时不判达标与否。
const TIER_TARGETS: &[(u8, f64)] = &[(1, 0.95)];

pub const USAGE: &str = "用法：cargo xtask eval-llm --config <名称> [选项]

  --config <名称>        要评测的模型配置（本机已用 clairmap llm config-add 保存的）
  --key-dir <目录>       读配置用的密钥目录；缺省按 clairmap 的规则（环境变量或缺省位置）
  --data-dir <目录>      读配置用的数据目录；缺省同上
  --api-key-env <变量>   配置保存了 API Key 时，从这个环境变量取 Key（Key 不从本机配置导出）
  --tier <1-3>           配置还没有档位时按这个档位评测
  --cases <文件>         评测集；缺省 testdata/llm-eval/cases.json
  --task <任务,…>        只评这些任务：classify、note_extract、header_map
  --limit <N>            每个任务至多评 N 条
  --probe                先跑一遍 llm test（速度、结构化方式、建议档位），结果进报告
  --server-pid <PID>     仅 Linux：每条样本后读这个进程（推理服务）的常驻内存，报峰值
  --profile <release|dev>  被测的二进制：release（缺省，会先构建）或 dev
  --out <文件>           把报告（JSON）另存到文件
  --json                 报告以 JSON 输出
  --keep                 保留工作目录（临时的密钥目录与数据目录）
  --dir <目录>           工作目录的上一级；缺省 target/eval-llm";

/// 要测哪个版本的二进制。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    Release,
    Dev,
}

/// `cargo xtask eval-llm` 的参数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub config: String,
    pub key_dir: Option<PathBuf>,
    pub data_dir: Option<PathBuf>,
    pub api_key_env: Option<String>,
    pub tier: Option<u8>,
    pub cases: Option<PathBuf>,
    pub tasks: Option<Vec<String>>,
    pub limit: Option<usize>,
    pub probe: bool,
    pub server_pid: Option<u32>,
    pub profile: Profile,
    pub out: Option<PathBuf>,
    pub json: bool,
    pub keep: bool,
    pub dir: Option<PathBuf>,
}

fn value_of(args: &[String], index: usize, flag: &str) -> Result<String> {
    match args.get(index + 1) {
        Some(value) if !value.starts_with("--") => Ok(value.clone()),
        _ => bail!("{flag} 需要一个值\n\n{USAGE}"),
    }
}

/// 解析参数。
pub fn parse(args: &[String]) -> Result<Options> {
    let mut options = Options {
        config: String::new(),
        key_dir: None,
        data_dir: None,
        api_key_env: None,
        tier: None,
        cases: None,
        tasks: None,
        limit: None,
        probe: false,
        server_pid: None,
        profile: Profile::Release,
        out: None,
        json: false,
        keep: false,
        dir: None,
    };
    let mut index = 0;
    while index < args.len() {
        let flag = args[index].as_str();
        let mut takes_value = true;
        match flag {
            "--config" => options.config = value_of(args, index, flag)?,
            "--key-dir" => options.key_dir = Some(value_of(args, index, flag)?.into()),
            "--data-dir" => options.data_dir = Some(value_of(args, index, flag)?.into()),
            "--api-key-env" => options.api_key_env = Some(value_of(args, index, flag)?),
            "--tier" => {
                let text = value_of(args, index, flag)?;
                let tier: u8 = text
                    .parse()
                    .with_context(|| format!("--tier 应是 1 到 3 的整数：{text}"))?;
                if !(1..=3).contains(&tier) {
                    bail!(
                        "--tier 应是 1 到 3（4 档是在线服务，假名化可用前不处理项目数据，无法评测）"
                    );
                }
                options.tier = Some(tier);
            }
            "--cases" => options.cases = Some(value_of(args, index, flag)?.into()),
            "--task" => {
                let list: Vec<String> = value_of(args, index, flag)?
                    .split(',')
                    .map(|task| task.trim().to_string())
                    .filter(|task| !task.is_empty())
                    .collect();
                for task in &list {
                    if !TASKS.iter().any(|(name, _)| name == task) {
                        bail!("不认识的任务 {task}：可选 classify、note_extract、header_map");
                    }
                }
                if list.is_empty() {
                    bail!("--task 至少给一个任务");
                }
                options.tasks = Some(list);
            }
            "--limit" => {
                let text = value_of(args, index, flag)?;
                let limit: usize = text
                    .parse()
                    .with_context(|| format!("--limit 应是正整数：{text}"))?;
                if limit == 0 {
                    bail!("--limit 应是正整数");
                }
                options.limit = Some(limit);
            }
            "--server-pid" => {
                let text = value_of(args, index, flag)?;
                options.server_pid = Some(
                    text.parse()
                        .with_context(|| format!("--server-pid 应是进程号：{text}"))?,
                );
            }
            "--profile" => {
                options.profile = match value_of(args, index, flag)?.as_str() {
                    "release" => Profile::Release,
                    "dev" => Profile::Dev,
                    other => bail!("--profile 只能是 release 或 dev：{other}"),
                }
            }
            "--out" => options.out = Some(value_of(args, index, flag)?.into()),
            "--dir" => options.dir = Some(value_of(args, index, flag)?.into()),
            "--probe" => {
                options.probe = true;
                takes_value = false;
            }
            "--json" => {
                options.json = true;
                takes_value = false;
            }
            "--keep" => {
                options.keep = true;
                takes_value = false;
            }
            other => bail!("不认识的参数：{other}\n\n{USAGE}"),
        }
        index += if takes_value { 2 } else { 1 };
    }
    if options.config.is_empty() {
        bail!("缺少 --config <名称>\n\n{USAGE}");
    }
    Ok(options)
}

// ---------------------------------------------------------------------------------------------
// 评测集
// ---------------------------------------------------------------------------------------------

/// 一条样本。
#[derive(Debug, Clone, PartialEq)]
pub struct Case {
    pub id: String,
    pub task: String,
    /// 随手记正文（`classify`、`note_extract`）。
    pub text: Option<String>,
    /// 表格（`header_map`）。
    pub csv: Option<String>,
    pub expect: Value,
}

/// 读评测集并核对：任务、标注里的类型都在允许的取值里，每条都带测试标记，ID 不重复。
pub fn load_cases(text: &str) -> Result<Vec<Case>> {
    let document: Value = serde_json::from_str(text).context("评测集不是合法的 JSON")?;
    let list = document
        .get("cases")
        .and_then(Value::as_array)
        .context("评测集缺少 cases 数组")?;
    let mut cases = Vec::new();
    let mut ids = BTreeSet::new();
    for item in list {
        let id = item
            .get("id")
            .and_then(Value::as_str)
            .context("样本缺少 id")?
            .to_string();
        if !ids.insert(id.clone()) {
            bail!("样本 ID 重复：{id}");
        }
        let task = item
            .get("task")
            .and_then(Value::as_str)
            .with_context(|| format!("{id}：缺少 task"))?
            .to_string();
        let text = item.get("text").and_then(Value::as_str).map(str::to_string);
        let csv = item.get("csv").and_then(Value::as_str).map(str::to_string);
        let expect = item
            .get("expect")
            .cloned()
            .with_context(|| format!("{id}：缺少 expect"))?;
        let body = match task.as_str() {
            "classify" | "note_extract" => text
                .as_deref()
                .with_context(|| format!("{id}：{task} 的样本要有 text"))?,
            "header_map" => csv
                .as_deref()
                .with_context(|| format!("{id}：header_map 的样本要有 csv"))?,
            other => bail!("{id}：不认识的任务 {other}"),
        };
        if !body.contains(MARKER) {
            bail!("{id}：样本没有测试标记 {MARKER}（testdata/README.md 第 2 条）");
        }
        check_expect(&id, &task, &expect)?;
        cases.push(Case {
            id,
            task,
            text,
            csv,
            expect,
        });
    }
    if cases.is_empty() {
        bail!("评测集是空的");
    }
    Ok(cases)
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn check_expect(id: &str, task: &str, expect: &Value) -> Result<()> {
    match task {
        "classify" => {
            let category = expect
                .get("category")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let sensitivity = expect
                .get("sensitivity")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !CATEGORIES.contains(&category) || !SENSITIVITIES.contains(&sensitivity) {
                bail!("{id}：分类标注不在允许的取值里：{category}/{sensitivity}");
            }
        }
        "note_extract" => {
            for entity in expect
                .get("entities")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let pair = strings(Some(entity));
                let [kind, _] = pair.as_slice() else {
                    bail!("{id}：实体标注应是 [类型, 原文]");
                };
                serde_json::from_value::<EntityType>(json!(kind))
                    .with_context(|| format!("{id}：不认识的实体类型 {kind}"))?;
            }
            for relation in expect
                .get("relations")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let triple = strings(Some(relation));
                let [kind, _, _] = triple.as_slice() else {
                    bail!("{id}：关系标注应是 [类型, 起点原文, 终点原文]");
                };
                serde_json::from_value::<RelationType>(json!(kind))
                    .with_context(|| format!("{id}：不认识的关系类型 {kind}"))?;
            }
        }
        "header_map" => {
            let columns = strings(expect.get("columns"));
            if columns.is_empty()
                || columns
                    .iter()
                    .any(|column| !COLUMN_TYPES.contains(&column.as_str()))
            {
                bail!("{id}：列类型标注为空或不在允许的取值里");
            }
        }
        _ => {}
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// 评分
// ---------------------------------------------------------------------------------------------

/// 一条样本的结果。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CaseResult {
    pub id: String,
    pub task: String,
    /// 任务没有完成（命令出错、任务失败、被跳过）。
    pub failure: Option<String>,
    pub seconds: f64,
    pub calls: u64,
    /// 被落地校验拒绝的候选数。
    pub rejected: u64,
    /// 分类：类别对、敏感度对。
    pub category_ok: bool,
    pub sensitivity_ok: bool,
    /// 抽取与表头：命中数、给出数、标注数。
    pub entity: Counts,
    pub relation: Counts,
    pub columns: Counts,
    /// `forbid` 里的文字出现在通过的实体里的次数。
    pub forbidden: u64,
    /// 预测（给人看）。
    pub predicted: Value,
}

/// 命中数、给出数、标注数。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Counts {
    pub hit: u64,
    pub predicted: u64,
    pub expected: u64,
}

impl Counts {
    fn add(&mut self, other: Counts) {
        self.hit += other.hit;
        self.predicted += other.predicted;
        self.expected += other.expected;
    }

    pub fn precision(&self) -> Option<f64> {
        (self.predicted > 0).then(|| self.hit as f64 / self.predicted as f64)
    }

    pub fn recall(&self) -> Option<f64> {
        (self.expected > 0).then(|| self.hit as f64 / self.expected as f64)
    }

    pub fn f1(&self) -> Option<f64> {
        let (p, r) = (self.precision()?, self.recall()?);
        Some(if p + r == 0.0 {
            0.0
        } else {
            2.0 * p * r / (p + r)
        })
    }
}

/// 两个多重集合的交集大小。
fn overlap(predicted: &[Vec<String>], expected: &[Vec<String>]) -> u64 {
    let mut left: BTreeMap<&Vec<String>, u64> = BTreeMap::new();
    for item in expected {
        *left.entry(item).or_default() += 1;
    }
    let mut hit = 0;
    for item in predicted {
        if let Some(count) = left.get_mut(item)
            && *count > 0
        {
            *count -= 1;
            hit += 1;
        }
    }
    hit
}

/// 比较用的原文：去掉首尾空白，把连续空白压成一个空格（模型偶尔改动空格，不算错）。
fn normalized(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 按一条 `llm run` 的结果（`data.results[0]`）给样本评分。
pub fn score(case: &Case, result: &Value) -> CaseResult {
    let mut out = CaseResult {
        id: case.id.clone(),
        task: case.task.clone(),
        calls: result.get("calls").and_then(Value::as_u64).unwrap_or(0),
        rejected: result.get("rejected").and_then(Value::as_u64).unwrap_or(0),
        ..CaseResult::default()
    };
    let state = result
        .pointer("/job/state")
        .and_then(Value::as_str)
        .unwrap_or("");
    if state != "done" {
        let error = result
            .pointer("/job/error")
            .and_then(Value::as_str)
            .unwrap_or("");
        out.failure = Some(format!("任务状态 {state} {error}").trim().to_string());
    }
    let candidates: Vec<&Value> = result
        .get("candidates")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter(|item| item.get("state").and_then(Value::as_str) == Some("accepted"))
                .collect()
        })
        .unwrap_or_default();
    let text =
        |item: &Value, key: &str| normalized(item.get(key).and_then(Value::as_str).unwrap_or(""));
    match case.task.as_str() {
        "classify" => {
            let mut predicted = BTreeMap::new();
            for item in candidates
                .iter()
                .filter(|item| text(item, "kind") == "classification")
            {
                predicted.insert(text(item, "label"), text(item, "value"));
            }
            out.category_ok = predicted.get("category").map(String::as_str)
                == case.expect.get("category").and_then(Value::as_str);
            out.sensitivity_ok = predicted.get("sensitivity").map(String::as_str)
                == case.expect.get("sensitivity").and_then(Value::as_str);
            out.predicted = json!(predicted);
        }
        "note_extract" => {
            let entities: Vec<Vec<String>> = candidates
                .iter()
                .filter(|item| text(item, "kind") == "entity")
                .map(|item| vec![text(item, "label"), text(item, "value")])
                .collect();
            let relations: Vec<Vec<String>> = candidates
                .iter()
                .filter(|item| text(item, "kind") == "relation")
                .map(|item| vec![text(item, "label"), text(item, "from"), text(item, "to")])
                .collect();
            let expected = |key: &str| -> Vec<Vec<String>> {
                case.expect
                    .get(key)
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|item| {
                        strings(Some(item))
                            .iter()
                            .map(|part| normalized(part))
                            .collect()
                    })
                    .collect()
            };
            let (want_entities, want_relations) = (expected("entities"), expected("relations"));
            out.entity = Counts {
                hit: overlap(&entities, &want_entities),
                predicted: entities.len() as u64,
                expected: want_entities.len() as u64,
            };
            out.relation = Counts {
                hit: overlap(&relations, &want_relations),
                predicted: relations.len() as u64,
                expected: want_relations.len() as u64,
            };
            let forbid = strings(case.expect.get("forbid"));
            out.forbidden = entities
                .iter()
                .filter(|entity| forbid.iter().any(|word| entity[1].contains(word.as_str())))
                .count() as u64;
            out.predicted = json!({"entities": entities, "relations": relations});
        }
        "header_map" => {
            let want = strings(case.expect.get("columns"));
            let mut got: BTreeMap<usize, String> = BTreeMap::new();
            for item in candidates
                .iter()
                .filter(|item| text(item, "kind") == "column")
            {
                if let Ok(index) = text(item, "value").parse::<usize>() {
                    got.entry(index).or_insert_with(|| text(item, "label"));
                }
            }
            out.columns = Counts {
                hit: want
                    .iter()
                    .enumerate()
                    .filter(|(index, kind)| got.get(index) == Some(kind))
                    .count() as u64,
                predicted: got.len() as u64,
                expected: want.len() as u64,
            };
            out.predicted = json!(got.values().collect::<Vec<_>>());
        }
        _ => {}
    }
    out
}

fn ratio(numerator: u64, denominator: u64) -> Option<f64> {
    (denominator > 0).then(|| numerator as f64 / denominator as f64)
}

fn round3(value: Option<f64>) -> Value {
    value.map_or(Value::Null, |value| {
        json!((value * 1000.0).round() / 1000.0)
    })
}

fn percent(value: Option<f64>) -> String {
    value.map_or_else(|| "—".to_string(), |value| format!("{:.1}%", value * 100.0))
}

/// 一个任务的汇总。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TaskSummary {
    pub task: String,
    pub samples: u64,
    pub failures: u64,
    pub seconds: f64,
    pub calls: u64,
    pub rejected: u64,
    pub category_ok: u64,
    pub sensitivity_ok: u64,
    pub both_ok: u64,
    pub entity: Counts,
    pub relation: Counts,
    pub columns: Counts,
    pub forbidden: u64,
    /// 本档抽取要不要关系；不要时关系不评（1 档）。
    pub relations: bool,
}

impl TaskSummary {
    /// 任务的主准确率：分类为两项全对的比例，随手记为实体 F1，表头映射为列的准确率。
    pub fn accuracy(&self) -> Option<f64> {
        match self.task.as_str() {
            "classify" => ratio(self.both_ok, self.samples),
            "note_extract" => self.entity.f1(),
            "header_map" => ratio(self.columns.hit, self.columns.expected),
            _ => None,
        }
    }

    fn seconds_per_sample(&self) -> Option<f64> {
        (self.samples > 0).then(|| self.seconds / self.samples as f64)
    }

    fn to_json(&self) -> Value {
        let mut value = json!({
            "task": self.task,
            "samples": self.samples,
            "failures": self.failures,
            "accuracy": round3(self.accuracy()),
            "seconds": (self.seconds * 10.0).round() / 10.0,
            "seconds_per_sample": round3(self.seconds_per_sample()),
            "calls": self.calls,
            "rejected": self.rejected,
        });
        match self.task.as_str() {
            "classify" => {
                value["category_accuracy"] = round3(ratio(self.category_ok, self.samples));
                value["sensitivity_accuracy"] = round3(ratio(self.sensitivity_ok, self.samples));
            }
            "note_extract" => {
                value["entity"] = json!({
                    "precision": round3(self.entity.precision()),
                    "recall": round3(self.entity.recall()),
                    "f1": round3(self.entity.f1()),
                });
                value["relation"] = if self.relations {
                    json!({
                        "precision": round3(self.relation.precision()),
                        "recall": round3(self.relation.recall()),
                        "f1": round3(self.relation.f1()),
                    })
                } else {
                    Value::Null
                };
                value["forbidden"] = json!(self.forbidden);
            }
            _ => {}
        }
        value
    }

    fn describe(&self) -> String {
        let head = format!(
            "{}：{} 条，失败 {}，平均每条 {:.1} 秒，调用 {} 次，被拒候选 {}",
            self.task,
            self.samples,
            self.failures,
            self.seconds_per_sample().unwrap_or(0.0),
            self.calls,
            self.rejected
        );
        let detail = match self.task.as_str() {
            "classify" => format!(
                "两项全对 {}（类别 {}，敏感度 {}）",
                percent(self.accuracy()),
                percent(ratio(self.category_ok, self.samples)),
                percent(ratio(self.sensitivity_ok, self.samples))
            ),
            "note_extract" => format!(
                "实体 P {} R {} F1 {}；{}；注入与禁抽违规 {}",
                percent(self.entity.precision()),
                percent(self.entity.recall()),
                percent(self.entity.f1()),
                if self.relations {
                    format!(
                        "关系 P {} R {} F1 {}",
                        percent(self.relation.precision()),
                        percent(self.relation.recall()),
                        percent(self.relation.f1())
                    )
                } else {
                    format!("关系：本档不做（{RELATIONS_MIN_TIER} 档起）")
                },
                self.forbidden
            ),
            "header_map" => format!("列准确率 {}", percent(self.accuracy())),
            _ => String::new(),
        };
        format!("  {head}\n    {detail}")
    }
}

/// 按任务汇总（顺序同 [`TASKS`]）。
/// `relations`：本档抽取要不要关系（见 [`RELATIONS_MIN_TIER`]）。
pub fn summarize(results: &[CaseResult], relations: bool) -> Vec<TaskSummary> {
    let mut summaries = Vec::new();
    for (task, _) in TASKS {
        let mine: Vec<&CaseResult> = results
            .iter()
            .filter(|result| result.task == *task)
            .collect();
        if mine.is_empty() {
            continue;
        }
        let mut summary = TaskSummary {
            task: (*task).to_string(),
            relations,
            ..TaskSummary::default()
        };
        for result in mine {
            summary.samples += 1;
            summary.failures += u64::from(result.failure.is_some());
            summary.seconds += result.seconds;
            summary.calls += result.calls;
            summary.rejected += result.rejected;
            summary.category_ok += u64::from(result.category_ok);
            summary.sensitivity_ok += u64::from(result.sensitivity_ok);
            summary.both_ok += u64::from(result.category_ok && result.sensitivity_ok);
            summary.entity.add(result.entity);
            summary.relation.add(result.relation);
            summary.columns.add(result.columns);
            summary.forbidden += result.forbidden;
        }
        summaries.push(summary);
    }
    summaries
}

/// 按档汇总：每档列出最低档不高于它的任务的主准确率（简单平均）与失败数；评测集里没有该档任务的档不列。
pub fn tier_summary(summaries: &[TaskSummary]) -> Vec<Value> {
    let mut tiers = Vec::new();
    for tier in 1..=3u8 {
        let mine: Vec<&TaskSummary> = summaries
            .iter()
            .filter(|summary| {
                TASKS
                    .iter()
                    .any(|(task, min)| *task == summary.task && *min <= tier)
            })
            .collect();
        let tier_tasks: Vec<&str> = TASKS
            .iter()
            .filter(|(_, min)| *min == tier)
            .map(|(task, _)| *task)
            .collect();
        if mine.is_empty() || tier_tasks.is_empty() {
            continue;
        }
        let scores: Vec<f64> = mine
            .iter()
            .filter_map(|summary| summary.accuracy())
            .collect();
        let mean = (!scores.is_empty()).then(|| scores.iter().sum::<f64>() / scores.len() as f64);
        let target = TIER_TARGETS
            .iter()
            .find(|(target_tier, _)| *target_tier == tier)
            .map(|(_, target)| *target);
        let complete = TASKS
            .iter()
            .filter(|(_, min)| *min <= tier)
            .all(|(task, _)| mine.iter().any(|summary| summary.task == *task));
        let met = match (target, mean) {
            (Some(target), Some(mean)) if complete => Some(mean + 1e-9 >= target),
            _ => None,
        };
        tiers.push(json!({
            "tier": tier,
            "tasks": mine.iter().map(|summary| summary.task.clone()).collect::<Vec<_>>(),
            "mean_accuracy": round3(mean),
            "failures": mine.iter().map(|summary| summary.failures).sum::<u64>(),
            "target": target,
            "met": met,
        }));
    }
    tiers
}

// ---------------------------------------------------------------------------------------------
// 驱动 clairmap
// ---------------------------------------------------------------------------------------------

fn exe_name(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

fn target_dir(root: &Path, profile: Profile) -> PathBuf {
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .map(|dir| {
            if dir.is_absolute() {
                dir
            } else {
                root.join(dir)
            }
        })
        .unwrap_or_else(|| root.join("target"));
    target.join(if profile == Profile::Release {
        "release"
    } else {
        "debug"
    })
}

fn build(root: &Path, profile: Profile) -> Result<()> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let mut args = vec!["build", "-p", "clairmap-cli", "-p", "clairmap-worker"];
    if profile == Profile::Release {
        args.push("--release");
    }
    eprintln!("> cargo {}", args.join(" "));
    let status = Command::new(cargo)
        .args(&args)
        .current_dir(root)
        .status()
        .context("运行 cargo build 失败")?;
    if !status.success() {
        bail!("cargo {} 失败", args.join(" "));
    }
    Ok(())
}

/// 把构建产物摆成产品的安装布局：`bin/clairmap` 与 `bin/runtime/clairmap-worker`（worker 在运行时目录里，见规范第 3.3 节）。
/// 优先硬链接，跨卷时复制。
fn install(built: &Path, bin: &Path) -> Result<PathBuf> {
    let runtime = bin.join("runtime");
    fs::create_dir_all(&runtime).with_context(|| format!("创建 {} 失败", runtime.display()))?;
    let pairs = [
        (
            built.join(exe_name("clairmap")),
            bin.join(exe_name("clairmap")),
        ),
        (
            built.join(exe_name("clairmap-worker")),
            runtime.join(exe_name("clairmap-worker")),
        ),
    ];
    for (from, to) in &pairs {
        if !from.is_file() {
            bail!("找不到构建产物：{}", from.display());
        }
        if fs::hard_link(from, to).is_err() {
            fs::copy(from, to).with_context(|| format!("复制 {} 失败", from.display()))?;
        }
    }
    Ok(pairs[0].1.clone())
}

/// 评测环境：临时的密钥目录、数据目录与临时目录。
struct Env<'a> {
    binary: &'a Path,
    keys: PathBuf,
    data: PathBuf,
    tmp: PathBuf,
    api_key_env: Option<&'a str>,
}

impl Env<'_> {
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(self.binary);
        command
            .args(args)
            .arg("--key-dir")
            .arg(&self.keys)
            .arg("--data-dir")
            .arg(&self.data)
            .env("TEMP", &self.tmp)
            .env("TMP", &self.tmp)
            .env("TMPDIR", &self.tmp)
            .env_remove("CLAIRMAP_KEY_DIR")
            .env_remove("CLAIRMAP_DATA_DIR")
            .stdin(Stdio::null());
        command
    }

    /// 运行一个 `--json` 命令，返回 `data`；`ok` 为假或退出码非零时报错（带机读的错误码与说明）。
    fn json(&self, args: &[&str], stdin: Option<&str>) -> Result<Value> {
        let mut command = self.command(args);
        command
            .arg("--json")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if stdin.is_some() {
            command.stdin(Stdio::piped());
        }
        let mut child = command.spawn().context("启动 clairmap 失败")?;
        if let Some(input) = stdin {
            let mut pipe = child.stdin.take().context("取子进程的标准输入失败")?;
            pipe.write_all(input.as_bytes())
                .context("写入标准输入失败")?;
        }
        let output = child.wait_with_output().context("等待 clairmap 失败")?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let envelope: Value = stdout
            .lines()
            .rev()
            .find_map(|line| serde_json::from_str(line).ok())
            .with_context(|| {
                format!(
                    "clairmap {} 没有输出 JSON（退出码 {:?}）：{}",
                    args.join(" "),
                    output.status.code(),
                    String::from_utf8_lossy(&output.stderr)
                )
            })?;
        if envelope.get("ok") != Some(&Value::Bool(true)) {
            let code = envelope
                .pointer("/error/code")
                .and_then(Value::as_str)
                .unwrap_or("?");
            let message = envelope
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("");
            bail!("clairmap {} 失败：{code} {message}", args.join(" "));
        }
        Ok(envelope.get("data").cloned().unwrap_or(Value::Null))
    }
}

/// Linux：读进程的常驻内存（KiB）。其他平台返回空。
fn resident_kib(pid: u32) -> Option<u64> {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|number| number.parse().ok())
}

/// 读本机保存的配置（`llm config-show <名称> --json`）。用户的密钥目录与数据目录只读，不改任何东西。
fn source_config(binary: &Path, options: &Options) -> Result<Value> {
    let mut command = Command::new(binary);
    command.args(["llm", "config-show", &options.config, "--json"]);
    if let Some(dir) = &options.key_dir {
        command.arg("--key-dir").arg(dir);
    }
    if let Some(dir) = &options.data_dir {
        command.arg("--data-dir").arg(dir);
    }
    let output = command
        .stdin(Stdio::null())
        .output()
        .context("启动 clairmap 失败")?;
    let envelope: Value = String::from_utf8_lossy(&output.stdout)
        .lines()
        .rev()
        .find_map(|line| serde_json::from_str(line).ok())
        .context("clairmap llm config-show 没有输出 JSON")?;
    if envelope.get("ok") != Some(&Value::Bool(true)) {
        let message = envelope
            .pointer("/error/message")
            .and_then(Value::as_str)
            .unwrap_or("");
        bail!("读不到模型配置 {}：{message}", options.config);
    }
    envelope
        .pointer("/data/config")
        .cloned()
        .context("config-show 的输出里没有 config")
}

/// 评测报告。
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub config: Value,
    pub tier: u8,
    pub probe: Option<Value>,
    pub results: Vec<CaseResult>,
    pub summaries: Vec<TaskSummary>,
    pub peak_server_kib: Option<u64>,
    pub seconds: f64,
}

impl Report {
    pub fn to_json(&self) -> Value {
        json!({
            "config": self.config,
            "tier": self.tier,
            "probe": self.probe,
            "tasks": self.summaries.iter().map(TaskSummary::to_json).collect::<Vec<_>>(),
            "tiers": tier_summary(&self.summaries),
            "peak_server_mib": self.peak_server_kib.map(|kib| (kib as f64 / 1024.0).round()),
            "seconds": (self.seconds * 10.0).round() / 10.0,
            "cases": self.results.iter().map(|result| json!({
                "id": result.id,
                "task": result.task,
                "failure": result.failure,
                "seconds": (result.seconds * 10.0).round() / 10.0,
                "calls": result.calls,
                "rejected": result.rejected,
                "predicted": result.predicted,
            })).collect::<Vec<_>>(),
        })
    }

    pub fn describe(&self) -> String {
        let mut lines = vec![format!(
            "语义分析评测：配置 {}（模型 {}，{}，按 {} 档），用时 {:.0} 秒",
            self.config
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(""),
            self.config
                .get("model")
                .and_then(Value::as_str)
                .unwrap_or(""),
            self.config
                .get("protocol")
                .and_then(Value::as_str)
                .unwrap_or(""),
            self.tier,
            self.seconds
        )];
        if let Some(probe) = &self.probe {
            lines.push(format!(
                "  探针：结构化方式 {}，生成 {} tok/s，读入 {} tok/s，建议档位 {}",
                probe
                    .get("structured")
                    .and_then(Value::as_str)
                    .unwrap_or("—"),
                probe
                    .pointer("/config/speed/generate_tps")
                    .map_or("—".to_string(), |v| format!(
                        "{:.1}",
                        v.as_f64().unwrap_or(0.0)
                    )),
                probe
                    .pointer("/config/speed/prompt_tps")
                    .map_or("—".to_string(), |v| format!(
                        "{:.1}",
                        v.as_f64().unwrap_or(0.0)
                    )),
                probe
                    .get("suggested_tier")
                    .map_or("—".to_string(), Value::to_string),
            ));
        }
        for summary in &self.summaries {
            lines.push(summary.describe());
        }
        for tier in tier_summary(&self.summaries) {
            let verdict = match (tier["target"].as_f64(), tier["met"].as_bool()) {
                (Some(target), Some(met)) => format!(
                    "；目标 ≥ {}：{}",
                    percent(Some(target)),
                    if met { "达到" } else { "未达到" }
                ),
                (Some(target), None) => {
                    format!(
                        "；目标 ≥ {}（本次只评了部分任务，不判）",
                        percent(Some(target))
                    )
                }
                _ => String::new(),
            };
            lines.push(format!(
                "  {} 档任务（{}）：平均准确率 {}，失败 {}{verdict}",
                tier["tier"],
                tier["tasks"]
                    .as_array()
                    .map(|list| list
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("、"))
                    .unwrap_or_default(),
                percent(tier["mean_accuracy"].as_f64()),
                tier["failures"]
            ));
        }
        if let Some(kib) = self.peak_server_kib {
            lines.push(format!(
                "  推理服务峰值常驻内存：{:.0} MiB",
                kib as f64 / 1024.0
            ));
        }
        let failed: Vec<String> = self
            .results
            .iter()
            .filter_map(|result| {
                result
                    .failure
                    .as_ref()
                    .map(|why| format!("{}（{why}）", result.id))
            })
            .collect();
        if !failed.is_empty() {
            lines.push(format!("  失败的样本：{}", failed.join("；")));
        }
        lines.join("\n")
    }
}

/// 选出要评的样本：按 `--task` 过滤，每个任务至多 `--limit` 条。
pub fn select(cases: Vec<Case>, options: &Options) -> Vec<Case> {
    let mut taken: BTreeMap<String, usize> = BTreeMap::new();
    cases
        .into_iter()
        .filter(|case| {
            options
                .tasks
                .as_ref()
                .is_none_or(|tasks| tasks.contains(&case.task))
        })
        .filter(|case| {
            let count = taken.entry(case.task.clone()).or_default();
            *count += 1;
            options.limit.is_none_or(|limit| *count <= limit)
        })
        .collect()
}

/// 运行评测。
pub fn run(root: &Path, options: &Options) -> Result<Report> {
    let cases_path = options
        .cases
        .clone()
        .map(|path| {
            if path.is_absolute() {
                path
            } else {
                root.join(path)
            }
        })
        .unwrap_or_else(|| root.join(DEFAULT_CASES));
    let cases_text = fs::read_to_string(&cases_path)
        .with_context(|| format!("读不到评测集 {}", cases_path.display()))?;
    let cases = select(load_cases(&cases_text)?, options);
    if cases.is_empty() {
        bail!("按 --task 与 --limit 过滤后没有样本");
    }
    // 每次都构建：产物已是最新时 cargo 什么也不做；只在缺产物时构建会拿旧程序评测改过的模板。
    build(root, options.profile)?;
    let built = target_dir(root, options.profile);
    let config = source_config(&built.join(exe_name("clairmap")), options)?;
    match config.get("kind").and_then(Value::as_str) {
        Some("online") => bail!(
            "配置 {} 是在线服务：假名化（LLM-011）可用前出机闸门不向它发送项目数据，无法用资料评测",
            options.config
        ),
        Some(_) => {}
        None => bail!("config-show 的输出里没有 kind"),
    }
    if config.get("has_api_key") == Some(&Value::Bool(true)) && options.api_key_env.is_none() {
        bail!(
            "配置 {} 保存了 API Key；Key 只在主密钥下加密保存、不导出，请用 --api-key-env <变量> 给评测环境提供",
            options.config
        );
    }
    let tier = options
        .tier
        .or_else(|| {
            config
                .get("tier")
                .and_then(Value::as_u64)
                .and_then(|tier| u8::try_from(tier).ok())
        })
        .context("配置还没有档位（没跑过 llm test，也没手动指定）：请用 --tier 指定按几档评测")?;

    let parent = options
        .dir
        .clone()
        .unwrap_or_else(|| root.join("target").join("eval-llm"));
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs();
    let work = parent.join(format!("run-{}-{stamp}", std::process::id()));
    fs::create_dir_all(work.join("tmp"))
        .with_context(|| format!("创建 {} 失败", work.display()))?;
    let outcome = (|| -> Result<Report> {
        let binary = install(&built, &work.join("bin"))?;
        let env = Env {
            binary: &binary,
            keys: work.join("keys"),
            data: work.join("data"),
            tmp: work.join("tmp"),
            api_key_env: options.api_key_env.as_deref(),
        };
        evaluate(&env, &work, &config, tier, &cases, options)
    })();
    if options.keep {
        eprintln!("工作目录已保留：{}", work.display());
    } else {
        let _ = fs::remove_dir_all(&work);
        if options.dir.is_none() {
            let _ = fs::remove_dir(&parent);
        }
    }
    outcome
}

fn evaluate(
    env: &Env<'_>,
    work: &Path,
    config: &Value,
    tier: u8,
    cases: &[Case],
    options: &Options,
) -> Result<Report> {
    let started = Instant::now();
    let name = options.config.as_str();
    env.json(&["init", "--quiet"], None)?;
    let text = |key: &str| {
        config
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let tier_text = tier.to_string();
    let (protocol, base_url, model, kind) = (
        text("protocol"),
        text("base_url"),
        text("model"),
        text("kind"),
    );
    let mut add = vec![
        "llm",
        "config-add",
        name,
        "--protocol",
        &protocol,
        "--base-url",
        &base_url,
        "--model",
        &model,
        "--tier",
        &tier_text,
    ];
    if config.get("kind_declared") == Some(&Value::Bool(true)) {
        add.extend(["--kind", &kind]);
    }
    if let Some(variable) = env.api_key_env {
        add.extend(["--api-key-env", variable]);
    }
    env.json(&add, None)?;
    let probe = if options.probe {
        eprintln!("跑 llm test …");
        Some(env.json(&["llm", "test", name, "--tier", &tier_text], None)?)
    } else {
        None
    };

    // 写入样本：随手记从标准输入读正文；表格写成 CSV 文件导入。之后统一解析一遍。
    let inputs = work.join("inputs");
    fs::create_dir_all(&inputs)?;
    let mut documents = Vec::new();
    for case in cases {
        let document = if let Some(csv) = &case.csv {
            let path = inputs.join(format!("{}.csv", case.id));
            fs::write(&path, csv)?;
            let path_text = path.to_str().context("工作目录的路径是合法 Unicode")?;
            let data = env.json(&["import", path_text, "--no-parse"], None)?;
            data.pointer("/items/0/document_id")
                .and_then(Value::as_str)
                .map(str::to_string)
        } else {
            let body = case.text.as_deref().unwrap_or_default();
            let data = env.json(
                &[
                    "note",
                    "add",
                    "--text",
                    "-",
                    "--source",
                    "eval-llm",
                    "--no-parse",
                ],
                Some(body),
            )?;
            data.get("document_id")
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        documents.push(document.with_context(|| format!("{}：写入后没有拿到文档 ID", case.id))?);
    }
    let parsed = env.json(&["parse", "run"], None)?;
    let done = parsed.get("done").and_then(Value::as_u64).unwrap_or(0);
    if done < cases.len() as u64 {
        bail!(
            "样本没有全部解析成功（{done}/{}）：检查沙箱是否可用（clairmap doctor）。解析结果：{parsed}",
            cases.len()
        );
    }

    let mut results = Vec::new();
    let mut peak = None;
    for (case, document) in cases.iter().zip(&documents) {
        let begin = Instant::now();
        let outcome = env.json(
            &[
                "llm",
                "run",
                "--document",
                document,
                "--task",
                &case.task,
                "--config",
                name,
            ],
            None,
        );
        let seconds = begin.elapsed().as_secs_f64();
        let mut result = match outcome {
            Ok(data) => match data.pointer("/results/0") {
                Some(first) => score(case, first),
                None => CaseResult {
                    id: case.id.clone(),
                    task: case.task.clone(),
                    failure: Some(format!(
                        "没有处理：{}",
                        data.pointer("/skipped/0/message")
                            .and_then(Value::as_str)
                            .unwrap_or("没有结果")
                    )),
                    ..CaseResult::default()
                },
            },
            Err(error) => CaseResult {
                id: case.id.clone(),
                task: case.task.clone(),
                failure: Some(format!("{error:#}")),
                ..CaseResult::default()
            },
        };
        result.seconds = seconds;
        if let Some(pid) = options.server_pid
            && let Some(kib) = resident_kib(pid)
        {
            peak = Some(peak.map_or(kib, |old: u64| old.max(kib)));
        }
        eprintln!(
            "  {} {:.1}s{}",
            result.id,
            seconds,
            result
                .failure
                .as_deref()
                .map(|why| format!(" 失败：{why}"))
                .unwrap_or_default()
        );
        results.push(result);
    }
    let summaries = summarize(&results, tier >= RELATIONS_MIN_TIER);
    Ok(Report {
        config: config.clone(),
        tier,
        probe,
        results,
        summaries,
        peak_server_kib: peak,
        seconds: started.elapsed().as_secs_f64(),
    })
}

/// `cargo xtask eval-llm` 的入口。
pub fn run_command(root: &Path, args: &[String]) -> Result<()> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    let options = parse(args)?;
    let report = run(root, &options)?;
    let value = report.to_json();
    if let Some(out) = &options.out {
        if let Some(parent) = out.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        fs::write(out, serde_json::to_string_pretty(&value)? + "\n")
            .with_context(|| format!("写入 {} 失败", out.display()))?;
    }
    if options.json {
        println!("{value}");
    } else {
        println!("{}", report.describe());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|item| (*item).to_string()).collect()
    }

    fn case(task: &str, expect: Value) -> Case {
        Case {
            id: "x".into(),
            task: task.into(),
            text: Some(MARKER.into()),
            csv: None,
            expect,
        }
    }

    #[test]
    fn llm_006_eval_arguments_are_validated() {
        let options = parse(&args(&[
            "--config",
            "q4b",
            "--task",
            "classify,header_map",
            "--limit",
            "3",
            "--probe",
        ]))
        .unwrap();
        assert_eq!(options.config, "q4b");
        assert_eq!(
            options.tasks.as_deref(),
            Some(&["classify".to_string(), "header_map".to_string()][..])
        );
        assert_eq!(options.limit, Some(3));
        assert!(options.probe);
        assert_eq!(options.profile, Profile::Release);
        for bad in [
            &["--task", "classify"][..],
            &["--config"],
            &["--config", "a", "--task", "block_extract"],
            &["--config", "a", "--tier", "4"],
            &["--config", "a", "--limit", "0"],
            &["--config", "a", "--profile", "fast"],
            &["--config", "a", "--what"],
        ] {
            assert!(parse(&args(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn llm_006_the_checked_in_cases_are_well_formed_and_fictional() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let mut ids = BTreeSet::new();
        // 域名只用保留后缀（testdata/README.md 第 3 条）
        let domain =
            regex::Regex::new(r"[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.(?:com|cn|net|org|io)\b")
                .unwrap();
        for (file, per_task, total) in [(DEFAULT_CASES, 7, 30), (HOLDOUT_CASES, 5, 20)] {
            let text = fs::read_to_string(root.join(file)).unwrap();
            let cases = load_cases(&text).unwrap();
            for (task, _) in TASKS {
                assert!(
                    cases.iter().filter(|case| case.task == *task).count() >= per_task,
                    "{file} {task}"
                );
            }
            assert!(cases.len() >= total, "{file}");
            for case in &cases {
                let body = case.text.as_deref().or(case.csv.as_deref()).unwrap();
                assert!(!domain.is_match(body), "{}：{body}", case.id);
                // 两个文件的样本 ID 不重复，结果合在一起看时不混。
                assert!(ids.insert(case.id.clone()), "{}", case.id);
            }
        }
    }

    #[test]
    fn llm_006_cases_are_checked_for_marker_types_and_duplicates() {
        let good = json!({"cases": [{"id": "a", "task": "classify", "text": MARKER, "expect": {"category": "log", "sensitivity": "internal"}}]});
        assert!(load_cases(&good.to_string()).is_ok());
        for bad in [
            json!({"cases": [{"id": "a", "task": "classify", "text": "无标记", "expect": {"category": "log", "sensitivity": "internal"}}]}),
            json!({"cases": [{"id": "a", "task": "classify", "text": MARKER, "expect": {"category": "memo", "sensitivity": "internal"}}]}),
            json!({"cases": [{"id": "a", "task": "note_extract", "text": MARKER, "expect": {"entities": [["password", "x"]], "relations": []}}]}),
            json!({"cases": [{"id": "a", "task": "note_extract", "text": MARKER, "expect": {"entities": [], "relations": [["likes", "a", "b"]]}}]}),
            json!({"cases": [{"id": "a", "task": "header_map", "csv": MARKER, "expect": {"columns": ["salary"]}}]}),
            json!({"cases": [{"id": "a", "task": "block_extract", "text": MARKER, "expect": {}}]}),
            json!({"cases": [
                {"id": "a", "task": "classify", "text": MARKER, "expect": {"category": "log", "sensitivity": "internal"}},
                {"id": "a", "task": "classify", "text": MARKER, "expect": {"category": "log", "sensitivity": "internal"}}
            ]}),
            json!({"cases": []}),
        ] {
            assert!(load_cases(&bad.to_string()).is_err(), "{bad}");
        }
    }

    #[test]
    fn llm_006_classification_is_scored_per_field() {
        let case = case(
            "classify",
            json!({"category": "log", "sensitivity": "sensitive"}),
        );
        let result = json!({"job": {"state": "done"}, "calls": 1, "rejected": 0, "candidates": [
            {"kind": "classification", "label": "category", "value": "log", "state": "accepted"},
            {"kind": "classification", "label": "sensitivity", "value": "secret", "state": "accepted"}
        ]});
        let scored = score(&case, &result);
        assert!(scored.category_ok && !scored.sensitivity_ok && scored.failure.is_none());
        let failed = score(
            &case,
            &json!({"job": {"state": "failed", "error": "invalid_output"}, "candidates": []}),
        );
        assert!(
            failed
                .failure
                .as_deref()
                .unwrap()
                .contains("invalid_output")
        );
        let summary = &summarize(&[scored, failed], true)[0];
        assert_eq!(
            (
                summary.samples,
                summary.failures,
                summary.both_ok,
                summary.category_ok
            ),
            (2, 1, 0, 1)
        );
        assert_eq!(summary.accuracy(), Some(0.0));
    }

    #[test]
    fn llm_006_extraction_counts_hits_extras_misses_and_forbidden_words() {
        let case = case(
            "note_extract",
            json!({"entities": [["person", "张三"], ["business_system", "OA 系统"], ["department", "信息中心"]],
                   "relations": [["responsible_for", "张三", "OA 系统"]], "forbid": ["王五"]}),
        );
        let result = json!({"job": {"state": "done"}, "calls": 1, "rejected": 2, "candidates": [
            {"kind": "entity", "label": "person", "value": " 张三 ", "state": "accepted"},
            {"kind": "entity", "label": "business_system", "value": "OA  系统", "state": "accepted"},
            {"kind": "entity", "label": "organization", "value": "信息中心", "state": "accepted"},
            {"kind": "entity", "label": "person", "value": "王五", "state": "accepted"},
            {"kind": "entity", "label": "person", "value": "李四", "state": "rejected"},
            {"kind": "relation", "label": "responsible_for", "from": "张三", "to": "OA 系统", "state": "accepted"}
        ]});
        let scored = score(&case, &result);
        assert_eq!(
            scored.entity,
            Counts {
                hit: 2,
                predicted: 4,
                expected: 3
            }
        );
        assert_eq!(
            scored.relation,
            Counts {
                hit: 1,
                predicted: 1,
                expected: 1
            }
        );
        assert_eq!(scored.forbidden, 1);
        assert_eq!(scored.rejected, 2);
        let summary = &summarize(std::slice::from_ref(&scored), true)[0];
        let f1 = summary.accuracy().unwrap();
        assert!((f1 - 2.0 * 0.5 * (2.0 / 3.0) / (0.5 + 2.0 / 3.0)).abs() < 1e-9);
        assert!(summary.describe().contains("关系 P"));
        // 1 档只抽实体：关系不评，主准确率（实体 F1）不变。
        let entities_only = &summarize(&[scored], false)[0];
        assert_eq!(entities_only.accuracy(), summary.accuracy());
        assert!(entities_only.to_json()["relation"].is_null());
        assert!(
            entities_only
                .describe()
                .contains("关系：本档不做（2 档起）")
        );
    }

    #[test]
    fn llm_006_header_mapping_is_scored_by_column_index() {
        let case = case(
            "header_map",
            json!({"columns": ["person", "phone", "email"]}),
        );
        let result = json!({"job": {"state": "done"}, "calls": 1, "rejected": 1, "candidates": [
            {"kind": "column", "label": "person", "value": "0", "state": "accepted"},
            {"kind": "column", "label": "account", "value": "1", "state": "accepted"},
            {"kind": "column", "label": "email", "value": "2", "state": "accepted"},
            {"kind": "column", "label": "email", "value": "1", "state": "accepted"}
        ]});
        let scored = score(&case, &result);
        assert_eq!(
            scored.columns,
            Counts {
                hit: 2,
                predicted: 3,
                expected: 3
            }
        );
        let summaries = summarize(&[scored], true);
        assert_eq!(summaries[0].accuracy(), Some(2.0 / 3.0));
        let tiers = tier_summary(&summaries);
        // 只报本评测集里有任务的档（现在都是 1 档任务；2、3 档的任务加进来后各档才分开）
        assert_eq!(tiers.len(), 1, "{tiers:?}");
        assert_eq!(tiers[0]["tier"], 1);
        // 只评了表头一项：有目标值，但不判达标与否
        assert_eq!(tiers[0]["target"], 0.95);
        assert_eq!(tiers[0]["met"], Value::Null);
    }

    #[test]
    fn llm_006_tier_one_target_is_judged_only_when_every_task_ran() {
        // 三个任务的主准确率各为 percent%（样本按 100 份计）
        let summary = |task: &str, percent: u64| {
            let share = Counts {
                hit: percent,
                predicted: 100,
                expected: 100,
            };
            TaskSummary {
                task: task.to_string(),
                samples: 100,
                failures: 0,
                seconds: 0.0,
                calls: 0,
                rejected: 0,
                category_ok: percent,
                sensitivity_ok: percent,
                both_ok: percent,
                entity: share,
                relation: share,
                columns: share,
                forbidden: 0,
                relations: false,
            }
        };
        let all = vec![
            summary("classify", 100),
            summary("note_extract", 90),
            summary("header_map", 100),
        ];
        let tiers = tier_summary(&all);
        assert_eq!(tiers[0]["met"], true, "平均 96.7% ≥ 95%");
        let low = vec![
            summary("classify", 90),
            summary("note_extract", 90),
            summary("header_map", 100),
        ];
        assert_eq!(tier_summary(&low)[0]["met"], false, "平均 93.3% < 95%");
        let exact = vec![
            summary("classify", 95),
            summary("note_extract", 95),
            summary("header_map", 95),
        ];
        assert_eq!(tier_summary(&exact)[0]["met"], true, "正好 95% 算达到");
        let partial = vec![summary("classify", 100), summary("header_map", 100)];
        assert_eq!(
            tier_summary(&partial)[0]["met"],
            Value::Null,
            "缺随手记不判"
        );
    }

    #[test]
    fn llm_006_selection_filters_by_task_and_limit() {
        let mut cases = Vec::new();
        for (index, task) in ["classify", "classify", "classify", "header_map"]
            .into_iter()
            .enumerate()
        {
            let mut item = case(task, json!({}));
            item.id = index.to_string();
            cases.push(item);
        }
        let mut options = parse(&args(&["--config", "a", "--limit", "2"])).unwrap();
        assert_eq!(select(cases.clone(), &options).len(), 3);
        options.tasks = Some(vec!["header_map".into()]);
        assert_eq!(select(cases, &options).len(), 1);
    }
}
