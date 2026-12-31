//! `cargo xtask eval-extract`：抽取评测与 CI 回归（ADR-0039 D100；ARC-012、EXT-006、EXT-008）。
//!
//! 复用 [`crate::eval_parse`] 的语料遍历、manifest 读取与“解析一个文件并收齐 IR 块”，用 `clairmap-rules` 的**内置规则包**
//! （`compile` 一次复用）抽取，按 manifest 的 `planted[]` 核对：
//!
//! - **召回**：某个埋入值被**同类型**的提及命中（`raw` 相等，或去首尾空白后相等；manifest 给了 `normalized` 时规范值相等也算）；
//! - **精确率**：某类型的提及能对上任一埋入值的比例（语料里未标注的真实值会拉低它，只作参考门槛）；
//! - **示例命中**：命中的提及里带 `example` 标记的个数，单列。
//!
//! 容器成员（压缩包成员、邮件附件、嵌入对象）与顶层文件走同一条解析路径，提及归到 manifest 里对应的顶层条目。
//! `--no-ocr` 跳过图片、PDF 不做 OCR（CI 用）：语料里的图片型埋设值因此没有提及。
//!
//! # 语料 manifest 的评测扩展（公开语料的转换脚本用，`xtask/src/eval_parse.rs` 不认识）
//!
//! - `unscored_types`：不计分的类型。命中不算对得上、也不算误报，埋入不计入召回的分母；只在报告里单列计数。
//! - `unscored_values`：`{相对路径: [{type, value}]}` 的不计分埋入值（如不满足 Luhn 的银行卡号）：埋入不计入召回的分母，
//!   与它对得上的提及也不计入精确率；只在报告里单列计数。
//! - `loose`：`{相对路径: [{type, value}]}` 的宽松期望。该类型任一提及只要原文是 `value`（样例行）的一部分就算命中，
//!   在 `--types` 里按“宽松命中”单独计数。对方规则的正则编译不了、取不出捕获组时才用。
//! - 阴性集：manifest 没有埋入值的文件（如 Loghub 的全部文件、规则反例）——那里的提及都是误报（不计分类型除外），
//!   报告按类型给提及数与每 10 KB 提及数。
//! - `labeled_lines`：`{相对路径: {"true": [行号], "false": [行号], "unknown": [行号]}}` 的按行标注（行号从 1 起，
//!   只对顶层文件；CredData 这类只标注了部分行的语料用）。有按行标注的文件里，没对上埋入值的提及按它所在的行归类：
//!   在已标阴性的行上是误报，在已标阳性的行上算“落在阳性行”、不算误报也不算对上，在 `unknown` 行与未标注的行上
//!   只计数、不进精确率（未标注的行不保证是阴性）。这样的文件不进阴性集。
//! - `planted[].label`：埋入值的标注类别（如 CredData 的 Category）；给了时报按类别的召回。
//!
//! 本机排查：`--dump-misses` 写漏检、`--dump-mentions` 写提及（可按 `--dump-types` 过滤），都带语料里的值，
//! 只能写到 `target/` 下。
//! `--diagnostics` 只报告仓库虚构语料的标注位置、命中状态、IR 结构与每条提及的规则归因。
//!
//! # 噪声集
//!
//! `testdata/eval/noise/`（没有时回退到 `testdata/noise/`，都没有就跳过并在报告里写明）里的提及按类型给“每 10 KB 文本的
//! 误报数”。秘密类型（credential、private_key、access_key、connection_string、password_hash、webhook）的误报应为 0，其余每 10 KB
//! 不超过 1。按降噪的设计（ADR-0039 D98），下面三类提及不算误报、在报告里单列：对上该文件 `planted[]` 的真值（噪声集的
//! manifest 只放应当被命中的真值）、带 `example` 标记的示例值与占位符、`scope = platform_owned` 的平台自有域名。
//!
//! # 门槛与基线
//!
//! 门槛（ADR-0039 D100 第 2 点，★ 待用户定，这里只是建议值）：有规则类型的合计召回 ≥ 90%、埋入数 ≥ 50 的类型各 ≥ 80%、
//! 合计精确率 ≥ 80%、噪声集秘密类型误报 0、其余每 10 KB ≤ 1。不达标只在报告里标出，**不让命令失败**。
//!
//! `--check` 与 `testdata/eval/extract-baseline.json` 比较：合计召回或精确率下降超过 1 个百分点，或基线里埋入数 ≥ 30 的类型
//! 召回下降超过 3 个百分点，命令失败；升高不失败。基线只有类型、计数与比率（[`BaselineFile`]），没有值。
//!
//! # 输出纪律
//!
//! 报告只有类型、计数、比率与相对路径；埋入值、提及原文与规范值只在内存里比对（SEC-006、LOG-004）。
//! 带值的类型（[`MentionRecord`]、[`eval_parse::Planted`]）刻意不实现 `Debug`。
//! `--relaxed-counts`（D122）只做离线候选计数，复用沙箱 IR 和严格抽取，不输出路径或资料内容。

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::{self, BufRead};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use clairmap_contracts::dictionary::{Dictionary, PlatformRegistry, Vocabulary};
use clairmap_contracts::extract_cmd::{MentionFlag, MentionList, MentionRow};
use clairmap_contracts::ingest::DocumentDetail;
use clairmap_contracts::ir::{BlockKind, QualityFlag};
use clairmap_contracts::llm_cmd::{LlmRunReport, LlmTask};
use clairmap_contracts::ontology::EntityType;
use clairmap_contracts::rulepack::RelaxLevel;
use clairmap_contracts::worker::WireBlock;
use clairmap_rules::builtin;
use clairmap_rules::engine::{
    BlockInput, Budget, CandidateMention, DocInput, ExternalRefInput, ExtractError, ExtractStats,
    Ruleset, RulesetInput, compile_with_level,
};
use clairmap_rules::noise::{NoiseContext, NoiseVerdict, filters as noise_filters};
use clairmap_rules::pack::{LoadLimits, PackOrigin, parse_pack};
use serde_json::{Value, json};

use crate::eval_llm::{EvalCli, has_test_marker};
use crate::eval_parse::{self, ParseRequest, Planted};

pub const USAGE: &str = "用法：cargo xtask eval-extract --worker <clairmap-worker 路径> [选项]

  --worker <路径>      构建好的 clairmap-worker 可执行文件（发布构建的建议用
                       target/x86_64-unknown-linux-musl/release/clairmap-worker）
  --corpus <目录>      语料根目录；缺省 testdata/corpus（每个一级目录一个行业、带 manifest.json）
  --industry <名>      只评测这个行业（一级目录名），可以给多次；缺省全部
  --no-ocr             跳过图片、PDF 不做 OCR（CI 用；语料里图片上的埋设值因此没有提及）
  --ocr-models <目录>  三份 OCR 模型所在目录（.github/scripts/install-ocr-models.sh 准备）；给了图片与扫描页
                       才真的做 OCR，不给时 OCR 降级为不可用。不与 --no-ocr、--check、--write-baseline 同用
                       （基线只记不做 OCR 的口径）
  --types              按类型的明细（命中方式与精确率的拆分）
  --out <文件>         把报告写进文件（同时打印到标准输出）
  --dump-misses <文件> 把未命中的埋入值、所在文件、块种类与文本片段写进文件（调试用）。
                       输出含语料里的值，只供本机排查：文件必须在 target/ 下，不要提交、不要贴进报告
  --dump-mentions <文件> 把每条提及的类型、规则、所在文件、块种类、原文与文本片段写进文件（排查误报用；
                       可用 --dump-types 限定类型）。同样的限制：只能在 target/ 下，不要提交、不要贴进报告
  --dump-types <列表>  --dump-mentions 只写这些类型（逗号分隔）；不给时写全部类型
  --diagnostics <文件> 按文件写 JSONL：埋入项位置和命中状态、提及的规则及结构位置。
                       只对仓库虚构语料使用，IR 只输出结构和定位信息
  --check              与基线比较，合计召回或精确率下降超过 1 个百分点、或埋入数 ≥ 30 的类型
                       下降超过 3 个百分点时失败（门槛不达标不失败）
  --baseline <文件>    基线的路径；缺省 testdata/eval/extract-baseline.json
  --write-baseline     把这次的结果写成基线（只给主会话用；不与 --industry、--check 同用）
  --relaxed-counts     D122：只离线统计 L0 与 L1/L2 候选的标注覆盖；不做 OCR 或模型判断，不输出值。
                       不与基线、--llm-*、--ocr-models 或 --dump-* 同用；支持 --corpus 与 --industry
  --annotations-stdin 随 --relaxed-counts 从标准输入读逐行 JSON 标注，打开 --corpus 内已有原件，不复制文件
  --llm-structured     成对评测用表头映射与命中判断，重做完整能力探针，增列各置信度档位。
  --llm-config <名称>  改跑成对的生产口径：仅规则与规则加模型（块抽取、表头映射）。
                       只用仓库虚构语料、正向标注不作筛选条件；不做 OCR，不与基线或排查输出同用
  --llm-cli <文件>     已构建的 clairmap CLI，必须含模型提及发布功能
  --llm-key-dir <目录> 现有模型配置的密钥目录；只经 CLI 读取配置，不读取保存的 API Key
  --llm-data-dir <目录> 现有模型配置的数据目录；仅支持本机或自部署配置（已指定 1–3 档）
  --llm-api-key-env <变量> 可选，评测模型的 API Key 来自这个环境变量（只传变量名）
  --llm-limit <N>      行业筛选后按相对路径取前 N 个清单条目，便于控制评测规模

用构建好的 worker 逐个解析 testdata/corpus 里的文件（容器成员一并解析），用内置规则包抽取，
按 manifest.json 的 planted[] 核对召回与精确率，按行业与类型汇总，并给噪声集的误报率
（ADR-0039 D100；ARC-012、EXT-006、EXT-008）。";

// ---------------------------------------------------------------------------------------------
// 参数
// ---------------------------------------------------------------------------------------------

/// `cargo xtask eval-extract` 的参数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub worker: PathBuf,
    pub corpus: PathBuf,
    pub industries: Vec<String>,
    pub no_ocr: bool,
    /// OCR 模型目录（`--ocr-models`）：给了才真的做 OCR。
    pub ocr_models: Option<PathBuf>,
    pub types_detail: bool,
    pub out: Option<PathBuf>,
    /// 未命中埋入值的排查输出（含语料里的值；只允许写到 `target/` 下）。
    pub dump_misses: Option<PathBuf>,
    /// 全部提及的排查输出（含语料里的值；只允许写到 `target/` 下），只写 `dump_types` 里的类型。
    pub dump_mentions: Option<PathBuf>,
    pub dump_types: Vec<String>,
    diagnostics: Option<PathBuf>,
    pub check: bool,
    pub baseline: PathBuf,
    pub write_baseline: bool,
    relaxed_counts: bool,
    annotations_stdin: bool,
    llm: Option<LlmEvalOptions>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LlmEvalOptions {
    config: String,
    cli: PathBuf,
    key_dir: PathBuf,
    data_dir: PathBuf,
    api_key_env: Option<String>,
    structured: bool,
    limit: Option<usize>,
}

/// 解析参数（不含子命令名）。
pub fn parse(args: &[String]) -> Result<Options> {
    const LLM_FLAGS: [&str; 6] = [
        "--llm-config",
        "--llm-cli",
        "--llm-key-dir",
        "--llm-data-dir",
        "--llm-api-key-env",
        "--llm-limit",
    ];
    const FLAGS_WITH_VALUE: [&str; 10] = [
        "--worker",
        "--corpus",
        "--ocr-models",
        "--industry",
        "--out",
        "--baseline",
        "--dump-misses",
        "--dump-mentions",
        "--dump-types",
        "--diagnostics",
    ];
    const SWITCHES: [&str; 7] = [
        "--no-ocr",
        "--types",
        "--check",
        "--write-baseline",
        "--relaxed-counts",
        "--annotations-stdin",
        "--llm-structured",
    ];
    let mut index = 0;
    let mut relaxed_counts = false;
    let mut llm_values = BTreeMap::new();
    while index < args.len() {
        let arg = args[index].as_str();
        if LLM_FLAGS.contains(&arg) {
            let value = args
                .get(index + 1)
                .filter(|value| !value.trim().is_empty() && !value.starts_with("--"))
                .with_context(|| format!("{arg} 后面缺少值"))?;
            if llm_values.insert(arg, value.clone()).is_some() {
                bail!("{arg} 只可指定一次");
            }
            index += 2;
        } else if FLAGS_WITH_VALUE.contains(&arg) {
            if args
                .get(index + 1)
                .is_none_or(|value| value.starts_with("--"))
            {
                bail!("{arg} 后面缺少值\n\n{USAGE}");
            }
            index += 2;
        } else if SWITCHES.contains(&arg) {
            relaxed_counts |= arg == "--relaxed-counts";
            index += 1;
        } else {
            bail!("未知参数：{arg}\n\n{USAGE}");
        }
    }
    let worker =
        flag_value(args, "--worker").with_context(|| format!("缺少 --worker\n\n{USAGE}"))?;
    let industries = flag_values(args, "--industry");
    let check = args.iter().any(|arg| arg == "--check");
    let write_baseline = args.iter().any(|arg| arg == "--write-baseline");
    let annotations_stdin = args.iter().any(|arg| arg == "--annotations-stdin");
    let diagnostics = flag_value(args, "--diagnostics").map(PathBuf::from);
    if diagnostics.is_some()
        && (relaxed_counts || !llm_values.is_empty() || flag_value(args, "--corpus").is_some())
    {
        bail!("--diagnostics 只支持仓库虚构语料的规则评测");
    }
    if annotations_stdin
        && (!relaxed_counts || !industries.is_empty() || flag_value(args, "--corpus").is_none())
    {
        bail!("--annotations-stdin 要求 --relaxed-counts 与 --corpus，不能同时按行业筛选");
    }
    if relaxed_counts
        && (check
            || write_baseline
            || !llm_values.is_empty()
            || [
                "--baseline",
                "--ocr-models",
                "--dump-misses",
                "--dump-mentions",
                "--dump-types",
            ]
            .iter()
            .any(|flag| flag_value(args, flag).is_some()))
    {
        bail!("--relaxed-counts 不与基线、模型或排查输出同用");
    }
    if check && write_baseline {
        bail!("--check 与 --write-baseline 不能同时用");
    }
    if write_baseline && !industries.is_empty() {
        bail!("--write-baseline 要跑整个语料，不能与 --industry 同用");
    }
    if check && !industries.is_empty() {
        bail!("--check 比较的是整个语料的基线，不能与 --industry 同用");
    }
    let no_ocr = args.iter().any(|arg| arg == "--no-ocr");
    let ocr_models = flag_value(args, "--ocr-models").map(PathBuf::from);
    if ocr_models.is_some() && no_ocr {
        bail!("--ocr-models 与 --no-ocr 不能同时用");
    }
    if ocr_models.is_some() && (check || write_baseline) {
        bail!("基线只记不做 OCR 的口径：--ocr-models 不能与 --check、--write-baseline 同用");
    }
    let structured = args.iter().any(|arg| arg == "--llm-structured");
    let llm = if llm_values.is_empty() {
        if structured {
            bail!("--llm-structured 需要模型评测配置");
        }
        None
    } else {
        let mut required = |flag: &str| {
            llm_values
                .remove(flag)
                .with_context(|| format!("模型评测缺少 {flag}"))
        };
        let config = required("--llm-config")?;
        let cli = required("--llm-cli")?.into();
        let key_dir = required("--llm-key-dir")?.into();
        let data_dir = required("--llm-data-dir")?.into();
        if check
            || write_baseline
            || flag_value(args, "--baseline").is_some()
            || ocr_models.is_some()
            || ["--dump-misses", "--dump-mentions", "--dump-types"]
                .iter()
                .any(|flag| flag_value(args, flag).is_some())
        {
            bail!("模型评测不与基线、OCR 模型或排查输出同用");
        }
        if flag_value(args, "--corpus").is_some() {
            bail!("模型评测只用仓库的虚构语料，不接受 --corpus");
        }
        let limit = llm_values
            .remove("--llm-limit")
            .map(|value| {
                value
                    .parse::<usize>()
                    .ok()
                    .filter(|&n| n > 0)
                    .context("--llm-limit 必须是正整数")
            })
            .transpose()?;
        Some(LlmEvalOptions {
            config,
            cli,
            key_dir,
            data_dir,
            api_key_env: llm_values.remove("--llm-api-key-env"),
            structured,
            limit,
        })
    };
    Ok(Options {
        worker: PathBuf::from(worker),
        corpus: PathBuf::from(
            flag_value(args, "--corpus").unwrap_or_else(|| "testdata/corpus".to_string()),
        ),
        industries,
        no_ocr: no_ocr || relaxed_counts,
        ocr_models,
        types_detail: args.iter().any(|arg| arg == "--types"),
        out: flag_value(args, "--out").map(PathBuf::from),
        diagnostics,
        dump_misses: flag_value(args, "--dump-misses").map(PathBuf::from),
        dump_mentions: flag_value(args, "--dump-mentions").map(PathBuf::from),
        dump_types: flag_value(args, "--dump-types")
            .map(|list| {
                list.split(',')
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
        check,
        baseline: PathBuf::from(
            flag_value(args, "--baseline")
                .unwrap_or_else(|| "testdata/eval/extract-baseline.json".to_string()),
        ),
        write_baseline,
        relaxed_counts,
        annotations_stdin,
        llm,
    })
}

fn flag_value(args: &[String], flag: &str) -> Option<String> {
    let index = args.iter().position(|arg| arg == flag)?;
    args.get(index + 1).cloned()
}

fn flag_values(args: &[String], flag: &str) -> Vec<String> {
    let mut values = Vec::new();
    for (index, arg) in args.iter().enumerate() {
        if arg == flag
            && let Some(value) = args.get(index + 1)
        {
            values.push(value.clone());
        }
    }
    values
}

/// 命令入口：解析参数、解析相对路径、跑评测、打印并写报告、按需写基线或与基线比较。
pub fn run_command(root: &Path, args: &[String]) -> Result<()> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    let mut options = parse(args)?;
    if options.relaxed_counts {
        if options.corpus.is_relative() {
            options.corpus = root.join(&options.corpus);
        }
        options.worker = options
            .worker
            .canonicalize()
            .ok()
            .filter(|path| path.is_file())
            .context("离线评测的 worker 路径无效")?;
        let text = run_relaxed_counts(&options)?;
        println!("{text}");
        if let Some(out) = &options.out {
            write_report(out, &text).map_err(|_| anyhow::anyhow!("写离线计数报告失败"))?;
        }
        return Ok(());
    }
    if let Some(llm) = &options.llm {
        let text = run_llm_extract(root, &options, llm)?;
        println!("{text}");
        if let Some(out) = &options.out {
            write_report(out, &text).map_err(|_| anyhow::anyhow!("写评测报告失败"))?;
        }
        return Ok(());
    }
    if options.worker.is_relative() {
        options.worker = std::env::current_dir()
            .context("取当前目录失败")?
            .join(&options.worker);
    }
    options.worker = options
        .worker
        .canonicalize()
        .with_context(|| format!("worker 路径无效：{}", options.worker.display()))?;
    if !options.worker.is_file() {
        bail!("worker 不存在：{}", options.worker.display());
    }
    if options.corpus.is_relative() {
        options.corpus = root.join(&options.corpus);
    }
    if options.baseline.is_relative() {
        options.baseline = root.join(&options.baseline);
    }
    if let Some(dump) = &mut options.dump_misses {
        if dump.is_relative() {
            *dump = root.join(&*dump);
        }
        if !dump.starts_with(root.join("target")) {
            bail!("--dump-misses 只能写到 target/ 下（输出含语料里的值，只供本机排查）");
        }
    }
    if let Some(dump) = &mut options.dump_mentions {
        if dump.is_relative() {
            *dump = root.join(&*dump);
        }
        if !dump.starts_with(root.join("target")) {
            bail!("--dump-mentions 只能写到 target/ 下（输出含语料里的值，只供本机排查）");
        }
    }
    if !options.dump_types.is_empty() && options.dump_mentions.is_none() {
        bail!("--dump-types 只与 --dump-mentions 同用\n\n{USAGE}");
    }
    let report = run(&options)?;
    let text = report.describe();
    println!("{text}");
    if let Some(out) = &options.out {
        write_report(out, &text)?;
    }
    if options.write_baseline {
        let baseline = report.baseline();
        let bytes = serde_json::to_vec_pretty(&baseline.to_json()).context("序列化基线失败")?;
        if let Some(parent) = options.baseline.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .with_context(|| format!("创建 {} 失败", parent.display()))?;
        }
        fs::write(&options.baseline, [&bytes[..], b"\n"].concat())
            .with_context(|| format!("写 {} 失败", options.baseline.display()))?;
        println!(
            "已写基线：{}（{} 个类型、合计埋入 {}）",
            display_path(root, &options.baseline),
            baseline.types.len(),
            baseline.overall.planted
        );
    }
    if options.check {
        let bytes = fs::read(&options.baseline)
            .with_context(|| format!("读基线 {} 失败", options.baseline.display()))?;
        let value: serde_json::Value = serde_json::from_slice(&bytes)
            .with_context(|| format!("基线 {} 不是合法的 JSON", options.baseline.display()))?;
        let baseline = BaselineFile::from_json(&value)?;
        if baseline.version != BASELINE_VERSION {
            bail!(
                "基线的格式版本是 {}，本程序是 {BASELINE_VERSION}；请用主会话重新生成基线",
                baseline.version
            );
        }
        let current = report.baseline();
        let failures = compare_baseline(&baseline, &current);
        if failures.is_empty() {
            println!(
                "--check：通过（合计召回 {:.1}%、精确率 {:.1}%，与基线相比没有超过阈值的下降）",
                current.overall.recall, current.overall.precision
            );
        } else {
            for failure in &failures {
                println!("--check：{failure}");
            }
            bail!("抽取评测相对基线下降（{} 项）", failures.len());
        }
    }
    Ok(())
}

fn write_report(out: &Path, text: &str) -> Result<()> {
    if let Some(parent) = out.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).with_context(|| format!("创建 {} 失败", parent.display()))?;
    }
    fs::write(out, text).with_context(|| format!("写 {} 失败", out.display()))
}

/// `cargo xtask ci` 调用的入口：用刚构建的生产形态 worker 跑整个语料（跳过 OCR）并与基线比较。
pub fn run_ci(root: &Path, worker: &Path) -> Result<()> {
    let worker = if worker.is_relative() {
        root.join(worker)
    } else {
        worker.to_path_buf()
    };
    println!(
        "> cargo xtask eval-extract --check --no-ocr --worker {}",
        worker.display()
    );
    run_command(
        root,
        &[
            "--worker".to_string(),
            worker.display().to_string(),
            "--check".to_string(),
            "--no-ocr".to_string(),
        ],
    )
}

fn display_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

// ---------------------------------------------------------------------------------------------
// 规则集
// ---------------------------------------------------------------------------------------------

/// 编译好的内置规则集与它产出的类型。
pub(crate) struct BuiltinRules {
    pub(crate) ruleset: Ruleset,
    /// 启用规则产出的实体类型（序列化名，如 `credential`）。
    pub(crate) types: BTreeSet<String>,
    /// 启用的规则条数。
    pub(crate) enabled_rules: usize,
}

/// 编译全部内置包（与核心的加载路径一致：内置来源、无停用项），可另加词典（bench-extract 的关键词词典）。
pub(crate) fn compile_builtin(extra: Vec<Dictionary>) -> Result<BuiltinRules> {
    compile_builtin_disabled(extra, &BTreeSet::new())
}

/// 同 [`compile_builtin`]，但带上停用项（bench-extract 的按包计时用）。
pub(crate) fn compile_builtin_disabled(
    extra: Vec<Dictionary>,
    disabled: &BTreeSet<String>,
) -> Result<BuiltinRules> {
    compile_builtin_at_level(extra, disabled, RelaxLevel::L0)
}

fn compile_builtin_at_level(
    extra: Vec<Dictionary>,
    disabled: &BTreeSet<String>,
    max_level: RelaxLevel,
) -> Result<BuiltinRules> {
    let mut packs = Vec::new();
    for (file, text) in builtin::packs() {
        let pack = parse_pack(text, &LoadLimits::BUILTIN)
            .map_err(|issue| anyhow::anyhow!("内置包 {file} 不能按契约解析：{issue:?}"))?;
        packs.push((pack, PackOrigin::Builtin));
    }
    let mut types = BTreeSet::new();
    let mut enabled_rules = 0;
    for (pack, _) in &packs {
        for rule in &pack.rules {
            if rule.enabled && rule.relax_level.unwrap_or_default() == RelaxLevel::L0 {
                enabled_rules += 1;
                if let Some(entity_type) = rule.produces {
                    types.insert(entity_type_name(entity_type));
                }
            }
        }
    }
    let vocabulary: Vocabulary =
        toml::from_str(builtin::vocabulary()).context("内置词表不能按契约解析")?;
    let registry: PlatformRegistry =
        toml::from_str(builtin::registry()).context("平台注册表不能按契约解析")?;
    let mut dictionaries = Vec::new();
    for (file, text) in builtin::dictionaries() {
        let dictionary: Dictionary =
            toml::from_str(text).with_context(|| format!("内置词典 {file} 不能按契约解析"))?;
        dictionaries.push(dictionary);
    }
    dictionaries.extend(extra);
    let (ruleset, report) = compile_with_level(
        RulesetInput {
            packs,
            disabled,
            dictionaries,
            registry: Some(registry),
            vocabulary: &vocabulary,
            limits_user: LoadLimits::USER,
        },
        max_level,
    );
    if !report.errors.is_empty() {
        // 错误只带代码与规则 ID（V8），不带样例或正则文本。
        bail!(
            "内置规则包有 {} 条加载错误（用 cargo test -p clairmap-rules 看详情）",
            report.errors.len()
        );
    }
    if !report.warnings.is_empty() {
        println!("内置规则包有 {} 条加载告警", report.warnings.len());
    }
    Ok(BuiltinRules {
        ruleset,
        types,
        enabled_rules,
    })
}

/// 实体类型的序列化名（`EntityType::Ip` → `ip`）。
pub(crate) fn entity_type_name(entity_type: EntityType) -> String {
    serde_json::to_value(entity_type)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------------------------
// 提及与核对
// ---------------------------------------------------------------------------------------------

/// 评测用的一条提及（只留核对需要的字段）。刻意不实现 `Debug`：带原文与规范值（LOG-004）。
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct MentionRecord {
    pub(crate) entity_type: String,
    pub(crate) raw: String,
    pub(crate) normalized: Option<String>,
    pub(crate) example: bool,
    /// `scope = platform_owned`（平台自有的域名）。
    pub(crate) platform_owned: bool,
    /// 命中的规则（`<包 ID>/<规则 ID>`）；只给 `--dump-mentions` 用。
    pub(crate) rule: String,
    /// 所在块；只给 `--dump-mentions` 用。
    pub(crate) block_id: String,
    /// 在块文本里的起点（字节）；`--dump-mentions` 与按行标注的归类用。
    pub(crate) start: u64,
    /// 所在文件里的行号（从 1 起；块的起始行加块文本里提及之前的换行数）。块不带行号、或语料没有按行标注时为 `None`。
    pub(crate) line: Option<u32>,
    /// 嵌套提及（有父提及）。
    pub(crate) nested: bool,
}

/// 一条提及与一个埋入值怎么对上的。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum MatchKind {
    /// 原文相等。
    Raw,
    /// 去首尾空白后相等。
    Trimmed,
    /// 规范值相等（manifest 给了 `normalized`）。
    Normalized,
    /// 整段类型的提及原文**包含**埋入值：私钥、证书的埋入值是头行，规则产出整段（本轮裁决，EXT-006）。
    Contained,
    /// 宽松期望：提及原文是样例行的一部分（对方规则的正则编译不了、取不出捕获组时的退路；
    /// 只由 `pubeval` 语料的 `loose` 扩展产生，单独计数）。
    Loose,
}

/// 提及是整段原文的类型：manifest 的埋入值只是开头的一段（如 PEM 的头行），提及原文包含它就算命中。
fn is_whole_segment_type(entity_type: &str) -> bool {
    matches!(entity_type, "private_key" | "certificate")
}

/// 一条期望（manifest 的 `planted[]`，或 `pubeval` 语料扩展里的宽松期望）。
///
/// 刻意不实现 `Debug`：值是资料内容（LOG-004）。
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Expected {
    pub(crate) entity_type: String,
    pub(crate) value: String,
    pub(crate) normalized: Option<String>,
    /// 宽松期望：提及原文是 `value`（样例行）的一部分即算命中；只用于对方规则取不出精确值时，单独计数。
    pub(crate) loose: bool,
}

impl Expected {
    pub(crate) fn exact(planted: &Planted) -> Self {
        Self {
            entity_type: planted.entity_type.clone(),
            value: planted.value.clone(),
            normalized: planted.normalized.clone(),
            loose: false,
        }
    }
}

/// 宽松期望里提及原文的最小长度：太短的提及（一个字符、一个标点）在样例行里几乎必然出现，不算命中。
pub(crate) const LOOSE_MENTION_MIN_CHARS: usize = 4;

/// 一条提及与一个期望是否算对上（同类型；原文、去空白或规范值相等；整段类型另有包含判定；
/// 宽松期望按“提及原文包含在样例行里”判定）。返回最强的对上方式。
pub(crate) fn match_expected(mention: &MentionRecord, expected: &Expected) -> Option<MatchKind> {
    if mention.entity_type != expected.entity_type {
        return None;
    }
    if expected.loose {
        if mention.raw.chars().count() >= LOOSE_MENTION_MIN_CHARS
            && expected.value.contains(&mention.raw)
        {
            return Some(MatchKind::Loose);
        }
        return None;
    }
    if mention.raw == expected.value {
        return Some(MatchKind::Raw);
    }
    if mention.raw.trim() == expected.value.trim() {
        return Some(MatchKind::Trimmed);
    }
    match (&mention.normalized, &expected.normalized) {
        (Some(actual), Some(want)) if actual == want => return Some(MatchKind::Normalized),
        _ => {}
    }
    if is_whole_segment_type(&expected.entity_type)
        && !expected.value.trim().is_empty()
        && mention.raw.contains(&expected.value)
    {
        return Some(MatchKind::Contained);
    }
    None
}

/// 一个范围的计数（全部类型或某一类型）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct TypeStats {
    /// 埋入值数。
    pub(crate) planted: u64,
    /// 命中的埋入值数，按对上方式拆开。
    pub(crate) hits_raw: u64,
    pub(crate) hits_trimmed: u64,
    pub(crate) hits_normalized: u64,
    pub(crate) hits_contained: u64,
    pub(crate) hits_loose: u64,
    /// 提及数。
    pub(crate) mentions: u64,
    /// 对得上埋入值的提及数，按对上方式拆开。
    pub(crate) matched_raw: u64,
    pub(crate) matched_trimmed: u64,
    pub(crate) matched_normalized: u64,
    pub(crate) matched_contained: u64,
    pub(crate) matched_loose: u64,
    /// 对得上的提及里带 `example` 标记的个数。
    pub(crate) example_matched: u64,
    /// 没对上埋入值、落在已标阳性（`true`）行上的提及数：算“落在阳性行”，进精确率的分母、按行口径时算对上。
    pub(crate) on_true_line: u64,
    /// 没对上埋入值、落在已标阴性（`false`）行上的提及数：误报。
    pub(crate) on_false_line: u64,
    /// 没对上埋入值、落在 `unknown` 行上的提及数：只计数，不进任何比率。
    pub(crate) on_unknown_line: u64,
    /// 没对上埋入值、落在未标注的行上的提及数：只计数，不进任何比率（不保证是阴性）。
    pub(crate) on_unlabeled_line: u64,
}

impl TypeStats {
    #[cfg(test)]
    fn add(&mut self, other: &Self) {
        self.planted += other.planted;
        self.hits_raw += other.hits_raw;
        self.hits_trimmed += other.hits_trimmed;
        self.hits_normalized += other.hits_normalized;
        self.hits_contained += other.hits_contained;
        self.hits_loose += other.hits_loose;
        self.mentions += other.mentions;
        self.matched_raw += other.matched_raw;
        self.matched_trimmed += other.matched_trimmed;
        self.matched_normalized += other.matched_normalized;
        self.matched_contained += other.matched_contained;
        self.matched_loose += other.matched_loose;
        self.example_matched += other.example_matched;
        self.on_true_line += other.on_true_line;
        self.on_false_line += other.on_false_line;
        self.on_unknown_line += other.on_unknown_line;
        self.on_unlabeled_line += other.on_unlabeled_line;
    }

    /// 没对上埋入值的提及落在哪一类行上；计入对应的计数。阳性行与阴性行上的提及进 `mentions`（精确率的分母），
    /// `unknown` 与未标注的行上的只单独计数。
    fn add_unmatched_on(&mut self, class: LineClass) {
        match class {
            LineClass::True => {
                self.mentions += 1;
                self.on_true_line += 1;
            }
            LineClass::False => {
                self.mentions += 1;
                self.on_false_line += 1;
            }
            LineClass::Unknown => self.on_unknown_line += 1,
            LineClass::Unlabeled => self.on_unlabeled_line += 1,
        }
    }

    fn add_planted(&mut self) {
        self.planted += 1;
    }

    /// 记一条提及：对上的按对上方式记；没对上的给了行类别时按行归类（只有阳性、阴性行上的进 `mentions`），
    /// 没给行类别时照常进 `mentions`。
    fn add_mention_on(&mut self, example: bool, kind: Option<MatchKind>, class: Option<LineClass>) {
        match (kind, class) {
            (Some(kind), _) => self.add_mention(example, Some(kind)),
            (None, Some(class)) => self.add_unmatched_on(class),
            (None, None) => self.add_mention(example, None),
        }
    }

    fn add_hit(&mut self, kind: MatchKind) {
        match kind {
            MatchKind::Raw => self.hits_raw += 1,
            MatchKind::Trimmed => self.hits_trimmed += 1,
            MatchKind::Normalized => self.hits_normalized += 1,
            MatchKind::Contained => self.hits_contained += 1,
            MatchKind::Loose => self.hits_loose += 1,
        }
    }

    fn add_mention(&mut self, example: bool, kind: Option<MatchKind>) {
        self.mentions += 1;
        let Some(kind) = kind else { return };
        match kind {
            MatchKind::Raw => self.matched_raw += 1,
            MatchKind::Trimmed => self.matched_trimmed += 1,
            MatchKind::Normalized => self.matched_normalized += 1,
            MatchKind::Contained => self.matched_contained += 1,
            MatchKind::Loose => self.matched_loose += 1,
        }
        if example {
            self.example_matched += 1;
        }
    }

    /// 命中的埋入值数。
    pub(crate) fn hits(&self) -> u64 {
        self.hits_raw
            + self.hits_trimmed
            + self.hits_normalized
            + self.hits_contained
            + self.hits_loose
    }

    /// 对得上埋入值的提及数。
    pub(crate) fn matched(&self) -> u64 {
        self.matched_raw
            + self.matched_trimmed
            + self.matched_normalized
            + self.matched_contained
            + self.matched_loose
    }

    /// 召回（百分比）；没有埋入值时为 `None`。
    pub(crate) fn recall(&self) -> Option<f64> {
        (self.planted > 0).then(|| self.hits() as f64 * 100.0 / self.planted as f64)
    }

    /// 精确率（百分比）；没有提及时为 `None`。对得上的是与埋入值对上的提及；按行标注的语料里落在阳性行、没对上的提及
    /// 在分母里、不在分子里（按值口径）。
    pub(crate) fn precision(&self) -> Option<f64> {
        (self.mentions > 0).then(|| self.matched() as f64 * 100.0 / self.mentions as f64)
    }

    /// 按行口径的精确率（百分比；只对有按行标注的语料有意义）：落在阳性行上的提及（对上的与没对上的）÷ 落在阳性或阴性行上的提及。
    pub(crate) fn line_precision(&self) -> Option<f64> {
        (self.mentions > 0)
            .then(|| (self.matched() + self.on_true_line) as f64 * 100.0 / self.mentions as f64)
    }
}

/// 有按行标注的文件里，一条没对上埋入值的提及所在的行属于哪一类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LineClass {
    /// 已标阳性的行（`labeled_lines` 的 `true`）。
    True,
    /// 已标阴性的行（`false`）：提及是误报。
    False,
    /// 已标 `unknown` 的行：只计数。
    Unknown,
    /// 没有标注的行：只计数。
    Unlabeled,
}

impl LineClass {
    fn name(self) -> &'static str {
        match self {
            Self::True => "T",
            Self::False => "F",
            Self::Unknown => "X",
            Self::Unlabeled => "未标注",
        }
    }
}

/// 一个文件的按行标注（manifest 顶层的 `labeled_lines`，行号从 1 起）。同一行既在 `true` 又在 `false` 里时按 `true` 算。
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct LabeledLines {
    pub(crate) true_lines: BTreeSet<u32>,
    pub(crate) false_lines: BTreeSet<u32>,
    pub(crate) unknown_lines: BTreeSet<u32>,
}

impl LabeledLines {
    /// 某一行属于哪一类；三类都不是时是未标注。
    pub(crate) fn class_of(&self, line: u32) -> LineClass {
        if self.true_lines.contains(&line) {
            LineClass::True
        } else if self.false_lines.contains(&line) {
            LineClass::False
        } else if self.unknown_lines.contains(&line) {
            LineClass::Unknown
        } else {
            LineClass::Unlabeled
        }
    }
}

/// 一个行业在两个口径下的计数。
#[derive(Debug, Clone, Copy, Default)]
struct IndustryStats {
    all: TypeStats,
    with_rules: TypeStats,
}

/// 整个评测的汇总。
#[derive(Default)]
pub(crate) struct Aggregate {
    types: BTreeMap<String, TypeStats>,
    all: TypeStats,
    with_rules: TypeStats,
    /// 不计分类型的埋入与提及：只用于报告，不进任何比率（pubeval 语料的 `unscored_types` 与 `unscored_values`）。
    unscored: BTreeMap<String, TypeStats>,
    industries: BTreeMap<String, IndustryStats>,
    /// 按标注类别的召回（manifest 的 `planted[].label`）：（类别, 类型）→ 计数。
    labels: BTreeMap<(String, String), TypeStats>,
}

/// 把一个文件的埋入值与提及计进汇总。不计分类型（`unscored`）只计数，不进召回分母、也不算误报。
///
/// `labels` 与 `expected` 的前 `labels.len()` 项对齐（埋入值的标注类别；宽松期望没有类别）。
/// `lines` 是这个文件的按行标注：有它时，没对上埋入值的提及按所在的行归类（[`LineClass`]），
/// 落在 `unknown` 与未标注行上的只计数、不进精确率。
#[allow(
    clippy::too_many_arguments,
    reason = "一份文件的计数：期望值、类别、提及、有规则的类型、不计分的类型与值、按行标注"
)]
fn tally_file(
    aggregate: &mut Aggregate,
    industry: &str,
    expected: &[Expected],
    labels: &[Option<String>],
    mentions: &[MentionRecord],
    types_with_rules: &BTreeSet<String>,
    unscored: &BTreeSet<String>,
    unscored_values: &[Expected],
    lines: Option<&LabeledLines>,
) {
    let industry_stats = aggregate
        .industries
        .entry(industry.to_string())
        .or_default();
    for (index, value) in expected.iter().enumerate() {
        if unscored.contains(&value.entity_type) {
            aggregate
                .unscored
                .entry(value.entity_type.clone())
                .or_default()
                .add_planted();
            continue;
        }
        aggregate
            .types
            .entry(value.entity_type.clone())
            .or_default()
            .add_planted();
        aggregate.all.add_planted();
        industry_stats.all.add_planted();
        if types_with_rules.contains(&value.entity_type) {
            aggregate.with_rules.add_planted();
            industry_stats.with_rules.add_planted();
        }
        if let Some(label) = labels.get(index).and_then(Option::as_deref) {
            aggregate
                .labels
                .entry((label.to_owned(), value.entity_type.clone()))
                .or_default()
                .add_planted();
        }
    }
    // 不计分的埋入值（如不满足 Luhn 的银行卡号）：埋入不计入分母；
    // 与它对得上的提及也不计入精确率（否则校验器拒掉的值会变成“误报”）。
    for value in unscored_values {
        aggregate
            .unscored
            .entry(value.entity_type.clone())
            .or_default()
            .add_planted();
    }
    for mention in mentions {
        if unscored_values
            .iter()
            .any(|value| match_expected(mention, value).is_some())
        {
            aggregate
                .unscored
                .entry(mention.entity_type.clone())
                .or_default()
                .add_mention(mention.example, Some(MatchKind::Raw));
            continue;
        }
        let kind = expected
            .iter()
            .filter_map(|value| match_expected(mention, value))
            .min();
        if unscored.contains(&mention.entity_type) {
            aggregate
                .unscored
                .entry(mention.entity_type.clone())
                .or_default()
                .add_mention(mention.example, kind);
            continue;
        }
        // 有按行标注的文件：没对上的提及按所在的行归类。落在 `unknown` 与未标注行上的只进按类型的计数，不进合计。
        let class = lines.map(|lines| {
            mention
                .line
                .map_or(LineClass::Unlabeled, |line| lines.class_of(line))
        });
        let in_totals =
            kind.is_some() || matches!(class, None | Some(LineClass::True | LineClass::False));
        aggregate
            .types
            .entry(mention.entity_type.clone())
            .or_default()
            .add_mention_on(mention.example, kind, class);
        if in_totals {
            aggregate.all.add_mention(mention.example, kind);
            industry_stats.all.add_mention(mention.example, kind);
            if types_with_rules.contains(&mention.entity_type) {
                aggregate.with_rules.add_mention(mention.example, kind);
                industry_stats.with_rules.add_mention(mention.example, kind);
            }
        }
    }
    for (index, value) in expected.iter().enumerate() {
        if unscored.contains(&value.entity_type) {
            continue;
        }
        let kind = mentions
            .iter()
            .filter_map(|mention| match_expected(mention, value))
            .min();
        let Some(kind) = kind else {
            continue;
        };
        aggregate
            .types
            .entry(value.entity_type.clone())
            .or_default()
            .add_hit(kind);
        aggregate.all.add_hit(kind);
        industry_stats.all.add_hit(kind);
        if types_with_rules.contains(&value.entity_type) {
            aggregate.with_rules.add_hit(kind);
            industry_stats.with_rules.add_hit(kind);
        }
        if let Some(label) = labels.get(index).and_then(Option::as_deref) {
            aggregate
                .labels
                .entry((label.to_owned(), value.entity_type.clone()))
                .or_default()
                .add_hit(kind);
        }
    }
}

/// 两种评测入口共用标注扩展的读取与计分。
struct AnnotationForTally<'a> {
    industry: &'a str,
    expected: Vec<Expected>,
    unscored_values: Vec<Expected>,
    labels: &'a [Option<String>],
    lines: Option<&'a LabeledLines>,
}

impl<'a> AnnotationForTally<'a> {
    fn new(
        rel: &'a str,
        annotation: &eval_parse::Annotation,
        extensions: &'a CorpusExtensions,
    ) -> Self {
        let mut expected: Vec<Expected> = annotation.planted.iter().map(Expected::exact).collect();
        if let Some(loose) = extensions.loose.get(rel) {
            expected.extend(loose.iter().map(|entry| Expected {
                entity_type: entry.entity_type.clone(),
                value: entry.value.clone(),
                normalized: None,
                loose: true,
            }));
        }
        let unscored_values: Vec<Expected> = extensions
            .unscored_values
            .get(rel)
            .map(|entries| {
                entries
                    .iter()
                    .map(|entry| Expected {
                        entity_type: entry.entity_type.clone(),
                        value: entry.value.clone(),
                        normalized: None,
                        loose: false,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let lines = extensions.labeled_lines.get(rel);
        let labels = extensions.labels.get(rel).map_or(&[][..], Vec::as_slice);
        Self {
            industry: rel.split('/').next().unwrap_or_default(),
            expected,
            unscored_values,
            labels,
            lines,
        }
    }

    fn tally(
        &self,
        aggregate: &mut Aggregate,
        mentions: &[MentionRecord],
        types_with_rules: &BTreeSet<String>,
        unscored_types: &BTreeSet<String>,
    ) {
        tally_file(
            aggregate,
            self.industry,
            &self.expected,
            self.labels,
            mentions,
            types_with_rules,
            unscored_types,
            &self.unscored_values,
            self.lines,
        );
    }
}

/// 把一份文件里没命中的埋入值写进排查串（每行：类型、文件、块种类、埋入值、降噪裁决、文本片段）。
/// 输出含语料里的值，只供本机排查；返回写入的条数。
fn append_miss_dump(
    dump: &mut String,
    file_rel: &str,
    planted: &[Planted],
    labels: &[Option<String>],
    mentions: &[MentionRecord],
    blocks: &[DebugBlock],
    ruleset: &Ruleset,
) -> u64 {
    let mut count = 0;
    for (index, value) in planted.iter().enumerate() {
        // 埋入值的标注类别（manifest 的 `planted[].label`；没有时为 `-`）。
        let label = labels.get(index).and_then(Option::as_deref).unwrap_or("-");
        if mentions
            .iter()
            .any(|mention| match_expected(mention, &Expected::exact(value)).is_some())
        {
            continue;
        }
        count += 1;
        match blocks
            .iter()
            .find(|block| block.text.contains(&value.value))
        {
            Some(block) => dump.push_str(&format!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                value.entity_type,
                block.rel,
                block.kind,
                value.value,
                noise_verdict(ruleset, &value.entity_type, &value.value, block),
                snippet(&block.text, &value.value),
                label
            )),
            None => dump.push_str(&format!(
                "{}\t{}\t（块里没有原文）\t{}\t-\t\t{}\n",
                value.entity_type, file_rel, value.value, label
            )),
        }
    }
    count
}

/// 漏检排查：这个埋入值出现在所在块的第一行上时，降噪过滤器的第一个不是保留的裁决（过滤器名，或 `example` / `annotate`）；
/// 都保留时为 `-`。类型名不是实体类型、或过滤器压掉时记 `suppress:<过滤器名>`。它只说明过滤器对这一行上这个值的态度，
/// 规则本身没命中时也照算。
fn noise_verdict(ruleset: &Ruleset, entity_type: &str, value: &str, block: &DebugBlock) -> String {
    let Ok(entity_type) = serde_json::from_str::<EntityType>(&format!("\"{entity_type}\"")) else {
        return "-".to_string();
    };
    let Some(at) = block.text.find(value) else {
        return "-".to_string();
    };
    let line_start = block.text[..at].rfind('\n').map_or(0, |at| at + 1);
    let line_end = block.text[at..]
        .find('\n')
        .map_or(block.text.len(), |end| at + end);
    let context = NoiseContext {
        occurrence: None,
        entity_type,
        value,
        line: &block.text[line_start..line_end],
        block_kind: &block.block_kind,
        exclusions: ruleset.dictionaries().exclusions(),
    };
    noise_filters()
        .iter()
        .find_map(|filter| match filter.judge(&context) {
            NoiseVerdict::Keep => None,
            NoiseVerdict::Suppress => Some(format!("suppress:{}", filter.name())),
            NoiseVerdict::Example => Some("example".to_string()),
            NoiseVerdict::Annotate { .. } => Some("annotate".to_string()),
        })
        .unwrap_or_else(|| "-".to_string())
}

/// 把一份文件里的提及写进排查串（每行：类型、规则、文件、块种类、主提及或嵌套、原文、文本片段；
/// 第五栏在有按行标注的语料里再带行号与行的类别）。`types` 非空时只写这些类型。输出含语料里的值，只供本机排查；
/// 返回写入的条数。
fn append_mention_dump(
    dump: &mut String,
    file_rel: &str,
    mentions: &[MentionRecord],
    blocks: &[DebugBlock],
    types: &[String],
    lines: Option<&LabeledLines>,
) -> u64 {
    let mut count = 0;
    let blocks_by_id: HashMap<&str, &DebugBlock> = blocks
        .iter()
        .map(|block| (block.block_id.as_str(), block))
        .collect();
    for mention in mentions {
        if !types.is_empty() && !types.contains(&mention.entity_type) {
            continue;
        }
        count += 1;
        // 第五栏：main / nested，再带示例标记与平台自有域名的标记；有按行标注时带行号与行的类别
        let mut position = format!(
            "{}{}{}",
            if mention.nested { "nested" } else { "main" },
            if mention.example { ",example" } else { "" },
            if mention.platform_owned {
                ",platform_owned"
            } else {
                ""
            }
        );
        if let Some(lines) = lines {
            let class = mention
                .line
                .map_or(LineClass::Unlabeled, |line| lines.class_of(line));
            position.push_str(&format!(
                ",line={},{}",
                mention.line.unwrap_or(0),
                class.name()
            ));
        }
        let block = blocks_by_id.get(mention.block_id.as_str()).copied();
        match block {
            Some(block) => dump.push_str(&format!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                mention.entity_type,
                mention.rule,
                block.rel,
                block.kind,
                position,
                mention.raw,
                line_snippet(&block.text, mention.start as usize)
            )),
            None => dump.push_str(&format!(
                "{}\t{}\t{}\t（找不到块）\t{}\t{}\t\n",
                mention.entity_type, mention.rule, file_rel, position, mention.raw
            )),
        }
    }
    count
}

/// 提及所在的那一行（降噪过滤器看到的“一行”）：过长时只留提及前后各 120 个字符，换行与制表符换成空格。
fn line_snippet(text: &str, at: usize) -> String {
    let at = at.min(text.len());
    if !text.is_char_boundary(at) {
        return String::new();
    }
    let start = text[..at].rfind('\n').map_or(0, |line| line + 1);
    let end = text[at..].find('\n').map_or(text.len(), |line| at + line);
    let from = text[start..at]
        .char_indices()
        .rev()
        .nth(119)
        .map_or(start, |(index, _)| start + index);
    let to = text[at..end]
        .char_indices()
        .nth(120)
        .map_or(end, |(index, _)| at + index);
    text[from..to].replace(['\r', '\n', '\t'], " ")
}

/// 值在块文本里前后各 60 个字符的片段，换行与制表符换成空格（一行一条，便于本机排查）。
fn snippet(text: &str, needle: &str) -> String {
    let Some(at) = text.find(needle) else {
        return String::new();
    };
    let start = text[..at]
        .char_indices()
        .rev()
        .nth(59)
        .map(|(index, _)| index)
        .unwrap_or(0);
    let after = at + needle.len();
    let end = text[after..]
        .char_indices()
        .nth(60)
        .map(|(index, _)| after + index)
        .unwrap_or(text.len());
    text[start..end].replace(['\r', '\n', '\t'], " ")
}

// ---------------------------------------------------------------------------------------------
// 解析与抽取
// ---------------------------------------------------------------------------------------------

/// 子文件的递归深度上限（语料的压缩包最多三层嵌套；超过就记下来，不再往下）。
const MAX_CHILD_DEPTH: u32 = 8;

/// 一份文档的抽取时限（契约的 `extract.doc_timeout_secs` 缺省值）。
const DOC_TIMEOUT_SECS: u64 =
    clairmap_contracts::config::ExtractConfig::DOC_TIMEOUT_SECS.default as u64;

/// 一份文档的候选上限（契约的 `extract.max_mentions_per_doc` 缺省值）。
const MAX_MENTIONS_PER_DOC: u32 =
    clairmap_contracts::config::ExtractConfig::MAX_MENTIONS_PER_DOC.default;

/// 排查用的一块：块 ID、文件、块种类与原文（含语料里的值，只在 `--dump-misses` / `--dump-mentions` 时收集）。
struct DebugBlock {
    block_id: String,
    rel: String,
    kind: String,
    text: String,
    /// 块种类的原值（漏检排查时按降噪过滤器的接口裁决）。
    block_kind: BlockKind,
    site: Option<Value>,
}

/// 只投影定位数字和枚举；键、工作表名、批注作者等字段可能含有资料内容。
fn diagnostic_site(seq: u32, block: &WireBlock) -> Value {
    let kind = match &block.kind {
        BlockKind::Paragraph => "paragraph",
        BlockKind::Heading { .. } => "heading",
        BlockKind::ListItem { .. } => "list_item",
        BlockKind::Table { .. } => "table",
        BlockKind::TableCell { .. } => "table_cell",
        BlockKind::Code { .. } => "code",
        BlockKind::KeyValue { .. } => "key_value",
        BlockKind::Image { .. } => "image",
        BlockKind::TextLine => "text_line",
        BlockKind::Comment { .. } => "comment",
        BlockKind::Revision { .. } => "revision",
        BlockKind::Notes => "notes",
        BlockKind::Metadata { .. } => "metadata",
        BlockKind::Member { .. } => "member",
        BlockKind::QrCode => "qr_code",
    };
    let mut site = json!({
        "kind": kind, "seq": seq, "parent": block.parent, "hidden": block.hidden,
        "page": block.locator.page, "slide": block.locator.slide, "line": block.locator.line_start,
    });
    match &block.kind {
        BlockKind::TableCell { row, column, .. } => {
            site["row"] = json!(row);
            site["column"] = json!(column);
        }
        BlockKind::KeyValue { key } => {
            site["key_depth"] = json!(key.split('.').count());
            site["indexed_key"] = json!(key.contains('['));
        }
        _ => {}
    }
    site
}

fn diagnostic_file(
    rel: &str,
    annotation: &eval_parse::Annotation,
    scoring: &AnnotationForTally<'_>,
    unscored_types: &BTreeSet<String>,
    positions: &[Option<String>],
    out: &FileEval,
) -> Value {
    let site =
        |block: &DebugBlock| json!({ "member": block.rel.strip_prefix(rel), "ir": block.site });
    // `where` 是虚构语料的人工注记，也可能复述同一文件的埋入秘密或账号。
    let mut sensitive: Vec<_> = annotation
        .planted
        .iter()
        .filter(|entry| {
            entry.entity_type == "account"
                || serde_json::from_value::<EntityType>(json!(entry.entity_type))
                    .is_ok_and(EntityType::is_secret)
        })
        .flat_map(|entry| std::iter::once(entry.value.as_str()).chain(entry.normalized.as_deref()))
        .filter(|value| !value.is_empty())
        .collect();
    sensitive.sort_unstable_by_key(|value| std::cmp::Reverse(value.len()));
    let planted: Vec<_> = annotation.planted.iter().enumerate().map(|(index, value)| {
        let expected = &scoring.expected[index];
        let mut blocks = out.debug_blocks.iter().filter(|block| block.text.contains(&value.value));
        let first = blocks.next();
        let position = positions.get(index).and_then(Option::as_ref).map(|position| {
            sensitive.iter().fold(position.clone(), |position, value| position.replace(value, "〔值〕"))
        });
        json!({
            "index": index + 1, "type": value.entity_type, "where": position,
            "hit": out.mentions.iter().any(|mention| match_expected(mention, expected).is_some()),
            "scored": !unscored_types.contains(&value.entity_type), "site": first.map(site),
            "multiple_ir_occurrences": blocks.next().is_some(),
        })
    }).collect();
    let mentions: Vec<_> = out.mentions.iter()
        .zip(out.diagnostic_mentions.iter().flatten())
        .map(|(mention, diagnostic)| {
            let block = diagnostic.block.map(|index| &out.debug_blocks[index]);
            let matching: Vec<_> = scoring.expected.iter().enumerate()
                .filter(|(_, value)| match_expected(mention, value).is_some())
                .map(|(index, _)| index + 1)
                .collect();
            json!({
                "type": mention.entity_type, "rule": mention.rule, "site": block.map(site),
                "start": mention.start, "nested": mention.nested, "example": mention.example,
                "matched": !matching.is_empty(), "matched_indices": matching,
                "record_group": diagnostic.group, "record_role": diagnostic.role,
                "confidence": diagnostic.confidence, "confidence_evidence": diagnostic.confidence_evidence,
                "scored": !unscored_types.contains(&mention.entity_type)
                    && !scoring.unscored_values.iter().any(|value| match_expected(mention, value).is_some()),
            })
        }).collect();
    json!({
        "path": rel, "planted": planted, "mentions": mentions, "images_skipped": out.images_skipped,
        "password_required": out.password_required, "unsupported": out.unsupported,
        "failures": out.failures.len(),
    })
}

#[derive(Default)]
struct DiagnosticMention {
    block: Option<usize>,
    group: Option<String>,
    role: Option<String>,
    confidence: f32,
    confidence_evidence: Option<clairmap_contracts::extract_cmd::ConfidenceEvidence>,
}

/// 一次文件评测（含它的容器成员）收集到的东西。
#[derive(Default)]
struct FileEval {
    /// 实际抽取了的文档数（顶层 + 子文件）。
    documents: u64,
    /// 按 `--no-ocr` 跳过的图片。
    images_skipped: u64,
    /// 需要口令、没有解析的文档。
    password_required: u64,
    /// 本切片没有解析器的文档（改派 / 暂不支持）。
    unsupported: u64,
    /// `archive_limit` 的文档。
    archive_limit: u64,
    /// 子文件超过收集上限的文档。
    children_truncated: u64,
    /// 解析失败或抽取失败的相对路径。
    failures: Vec<String>,
    /// 抽取出来的提及。
    mentions: Vec<MentionRecord>,
    /// 喂给引擎的 IR 文本字节数。
    ir_bytes: u64,
    /// 解析耗时（worker 的部分；来自每个任务的总耗时）。
    parse_time: Duration,
    /// 抽取耗时（引擎的部分）。
    extract_time: Duration,
    /// 引擎统计。
    stats: ExtractStats,
    /// 排查用的块（含语料里的值；只在本机排查时收集）。
    debug_blocks: Vec<DebugBlock>,
    /// 每条提及对应的调试块下标；每个子文档的块序号从头开始。
    diagnostic_mentions: Option<Vec<DiagnosticMention>>,
    /// 候选只留到顶层条目核对结束。默认评测不运行放宽层。
    relaxed: Option<RelaxedFile>,
}

#[derive(Default)]
struct RelaxedFile {
    candidates: [Vec<MentionRecord>; 2],
    partial: u64,
    ir_truncated: u64,
    strict_truncated: u64,
    truncated: u64,
    failed: u64,
}

impl FileEval {
    fn add_stats(&mut self, stats: &ExtractStats) {
        self.stats.blocks += stats.blocks;
        self.stats.bytes += stats.bytes;
        self.stats.candidates += stats.candidates;
        self.stats.suppressed += stats.suppressed;
        self.stats.dropped_oversize += stats.dropped_oversize;
        self.stats.dropped_invalid += stats.dropped_invalid;
        self.stats.duplicates += stats.duplicates;
    }
}

/// 块的起始行号与块文本里各个换行的字节偏移：把提及在块文本里的起点换成所在文件里的行号
/// （语料有按行标注时才算）。
struct BlockLines {
    line_start: Option<u32>,
    newlines: Vec<usize>,
}

impl BlockLines {
    fn of(line_start: Option<u32>, text: &str) -> Self {
        Self {
            line_start,
            newlines: text
                .bytes()
                .enumerate()
                .filter(|(_, byte)| *byte == b'\n')
                .map(|(at, _)| at)
                .collect(),
        }
    }

    /// 提及的起点（块文本里的字节偏移）所在的行号：块的起始行加它之前的换行数；块不带行号时为 `None`。
    fn line_of(&self, start: usize) -> Option<u32> {
        let line_start = self.line_start?;
        let before = self.newlines.partition_point(|&at| at < start);
        Some(line_start.saturating_add(u32::try_from(before).unwrap_or(u32::MAX)))
    }
}

fn engine_block<'a>(seq: u32, block_id: &'a str, block: &'a WireBlock) -> BlockInput<'a> {
    BlockInput {
        seq,
        block_id,
        parent_seq: block.parent,
        kind: &block.kind,
        text: &block.text,
        locator: &block.locator,
        hidden: block.hidden,
        origin: block.origin,
        confidence: block.confidence,
    }
}

fn scoring_mention(
    mention: CandidateMention,
    block_lines: &HashMap<String, BlockLines>,
) -> MentionRecord {
    MentionRecord {
        line: block_lines
            .get(&mention.block_id)
            .and_then(|lines| lines.line_of(mention.span.start as usize)),
        entity_type: entity_type_name(mention.entity_type),
        raw: mention.raw,
        normalized: mention.normalized,
        example: mention.example,
        platform_owned: mention
            .attributes
            .iter()
            .any(|attribute| attribute.name == "scope" && attribute.value == "platform_owned"),
        rule: mention.rule,
        block_id: mention.block_id,
        start: u64::from(mention.span.start),
        nested: mention.parent.is_some(),
    }
}

/// 放宽和 L0 用同一份 IR、同一文档 ID，但时限、候选上限与结果分开；不喂外部引用。
fn collect_relaxed(
    ruleset: &Ruleset,
    document_id: String,
    blocks: &[(u32, WireBlock)],
    strict: &[CandidateMention],
    block_lines: &HashMap<String, BlockLines>,
    out: &mut RelaxedFile,
) {
    let Some(mut session) = ruleset.begin_relaxed(
        DocInput { document_id },
        Budget {
            deadline: Some(Instant::now() + Duration::from_secs(DOC_TIMEOUT_SECS)),
            max_mentions: MAX_MENTIONS_PER_DOC,
        },
    ) else {
        return;
    };
    let result = blocks
        .iter()
        .try_for_each(|(seq, block)| {
            let block_id = format!("blk_{seq:032x}");
            session.feed(&engine_block(*seq, &block_id, block))
        })
        .and_then(|()| session.finish(strict));
    let Ok(extraction) = result else {
        out.failed += 1;
        return;
    };
    out.truncated += u64::from(extraction.truncated);
    for candidate in extraction.candidates {
        let layer = match candidate.level {
            RelaxLevel::L0 => continue,
            RelaxLevel::L1 => 0,
            RelaxLevel::L2 => 1,
        };
        out.candidates[layer].push(scoring_mention(candidate.mention, block_lines));
    }
}

/// 解析并抽取一份文档（顶层文件或容器成员），子文件递归处理；提及都记进同一个 [`FileEval`]。
/// `want_lines` 为真时每条提及带所在文件里的行号（语料有按行标注时）。
#[allow(
    clippy::too_many_arguments,
    reason = "解析上下文：规则集、worker、运行时目录、相对路径、名字、字节、版本字符串、OCR 开关、排查用块、行号、深度、结果"
)]
fn eval_document(
    ruleset: &Ruleset,
    worker: &Path,
    runtime: &Path,
    rel: &str,
    name: &Path,
    bytes: &[u8],
    worker_version: &mut String,
    no_ocr: bool,
    collect_blocks: bool,
    want_lines: bool,
    depth: u32,
    documents: &mut u64,
    out: &mut FileEval,
) {
    if depth > MAX_CHILD_DEPTH {
        out.failures
            .push(format!("{rel}（嵌套超过 {MAX_CHILD_DEPTH} 层）"));
        return;
    }
    if no_ocr && eval_parse::initial_kind(name) == clairmap_contracts::worker::WorkerKind::Image {
        out.images_skipped += 1;
        return;
    }
    let parsed = match eval_parse::parse_file(ParseRequest {
        worker,
        runtime,
        rel,
        name,
        bytes,
        passwords: &[],
        worker_version,
        collect: true,
        no_ocr,
    }) {
        Ok(parsed) => parsed,
        Err(error) => {
            out.failures.push(format!("{rel}：{error}"));
            return;
        }
    };
    out.parse_time += Duration::from_millis(u64::try_from(parsed.case.millis).unwrap_or(u64::MAX));
    if parsed.children_truncated {
        out.children_truncated += 1;
    }
    if let Some(relaxed) = &mut out.relaxed {
        relaxed.partial += u64::from(parsed.case.class == eval_parse::Class::Partial);
        relaxed.ir_truncated += u64::from(parsed.case.quality.contains(&QualityFlag::Truncated));
    }
    match parsed.case.class {
        eval_parse::Class::Failed => {
            out.failures.push(format!(
                "{rel}：{}",
                parsed.case.note.as_deref().unwrap_or("解析失败")
            ));
            return;
        }
        eval_parse::Class::PasswordRequired => {
            out.password_required += 1;
            return;
        }
        eval_parse::Class::ArchiveLimit => {
            out.archive_limit += 1;
            return;
        }
        eval_parse::Class::Unsupported => {
            out.unsupported += 1;
            return;
        }
        eval_parse::Class::Success | eval_parse::Class::Partial => {}
    }
    *documents += 1;
    out.documents += 1;
    let document_id = format!("eval-{}", *documents);
    let extract_start = Instant::now();
    let mut session = ruleset
        .begin(
            DocInput {
                document_id: document_id.clone(),
            },
            Budget {
                deadline: Some(Instant::now() + Duration::from_secs(DOC_TIMEOUT_SECS)),
                max_mentions: MAX_MENTIONS_PER_DOC,
            },
        )
        .with_parser_id(Some(&parsed.case.parser));
    let first_debug_block = out.debug_blocks.len();
    let fed = (|| -> std::result::Result<(), ExtractError> {
        for (seq, block) in &parsed.blocks {
            let block_id = format!("blk_{seq:032x}");
            session.feed(&engine_block(*seq, &block_id, block))?;
            out.ir_bytes = out.ir_bytes.saturating_add(block.text.len() as u64);
            if collect_blocks && out.diagnostic_mentions.is_none() {
                out.debug_blocks.push(DebugBlock {
                    block_id: block_id.clone(),
                    rel: rel.to_string(),
                    kind: serde_json::to_string(&block.kind).unwrap_or_default(),
                    text: block.text.clone(),
                    block_kind: block.kind.clone(),
                    site: None,
                });
            }
        }
        for reference in &parsed.external_refs {
            session.feed_external_ref(&ExternalRefInput {
                kind: reference.kind,
                target: &reference.target,
                block_seq: reference.block,
            })?;
        }
        Ok(())
    })();
    let extraction = fed.and_then(|()| session.finish());
    out.extract_time += extract_start.elapsed();
    if out.diagnostic_mentions.is_some() {
        // 结构排查的开销不计入抽取时间，也不挤占引擎的文档时限。
        out.debug_blocks
            .extend(parsed.blocks.iter().map(|(seq, block)| DebugBlock {
                block_id: format!("blk_{seq:032x}"),
                rel: rel.to_string(),
                kind: serde_json::to_string(&block.kind).unwrap_or_default(),
                text: block.text.clone(),
                block_kind: block.kind.clone(),
                site: Some(diagnostic_site(*seq, block)),
            }));
    }
    let extraction = match extraction {
        Ok(extraction) => extraction,
        Err(error) => {
            out.failures.push(format!(
                "{rel}：抽取{}",
                match error {
                    ExtractError::Timeout => "超时",
                    ExtractError::Internal => "内部错误",
                }
            ));
            return;
        }
    };
    if extraction.truncated {
        if let Some(relaxed) = &mut out.relaxed {
            relaxed.strict_truncated += 1;
        } else {
            out.failures
                .push(format!("{rel}：候选数达到上限，结果被截断"));
        }
    }
    out.add_stats(&extraction.stats);
    if let Some(indices) = &mut out.diagnostic_mentions {
        let local_blocks: HashMap<_, _> = out.debug_blocks[first_debug_block..]
            .iter()
            .enumerate()
            .map(|(index, block)| (block.block_id.as_str(), first_debug_block + index))
            .collect();
        indices.extend(extraction.mentions.iter().map(|mention| {
            let attribute = |name| {
                mention
                    .attributes
                    .iter()
                    .find(|attribute| attribute.name == name)
                    .map(|attribute| attribute.value.clone())
            };
            DiagnosticMention {
                block: local_blocks.get(mention.block_id.as_str()).copied(),
                group: attribute("_record_group"),
                role: attribute("_record_role"),
                confidence: mention.confidence,
                confidence_evidence: clairmap_rules::engine::confidence::read(&mention.attributes),
            }
        }));
    }
    // 块 ID → 行号信息：块文本与解析时喂给引擎的相同。行号只对顶层文件有意义（子文件的标注不按行）。
    let block_lines: HashMap<String, BlockLines> = if want_lines {
        parsed
            .blocks
            .iter()
            .map(|(seq, block)| {
                (
                    format!("blk_{seq:032x}"),
                    BlockLines::of(block.locator.line_start, &block.text),
                )
            })
            .collect()
    } else {
        HashMap::new()
    };
    if !extraction.truncated
        && let Some(relaxed) = &mut out.relaxed
    {
        collect_relaxed(
            ruleset,
            document_id,
            &parsed.blocks,
            &extraction.mentions,
            &block_lines,
            relaxed,
        );
    }
    out.mentions.extend(
        extraction
            .mentions
            .into_iter()
            .map(|mention| scoring_mention(mention, &block_lines)),
    );
    for child in parsed.children {
        if child.bytes.is_empty() {
            continue;
        }
        // 成员的路径是容器里的内容（不可信），报告里只给序号，不给名字。
        let child_rel = format!("{rel}（容器成员 #{}）", child.index);
        eval_document(
            ruleset,
            worker,
            runtime,
            &child_rel,
            Path::new(&child.name),
            &child.bytes,
            worker_version,
            no_ocr,
            collect_blocks,
            want_lines,
            depth + 1,
            documents,
            out,
        );
    }
}

// ---------------------------------------------------------------------------------------------
// D122：离线候选量与已标注值覆盖
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
struct LayerCounts {
    candidates: u64,
    matched: u64,
    /// 只用该层候选可覆盖多少条标注（可能与 L0 或另一层重合）。
    covered: u64,
    /// 在 L0 与更低放宽层均未覆盖的标注，只记首次覆盖它的层。
    added: u64,
}

#[derive(Default)]
struct CoverageCounts {
    planted: u64,
    strict: u64,
    candidates_only: u64,
    layers: [LayerCounts; 2],
}

impl CoverageCounts {
    fn tally_candidate(&mut self, layer: usize, matched: bool) {
        self.layers[layer].candidates += 1;
        self.layers[layer].matched += u64::from(matched);
    }

    fn tally_expected(&mut self, strict: bool, covered: [bool; 2]) {
        self.planted += 1;
        self.strict += u64::from(strict);
        self.candidates_only += u64::from(covered[0] || covered[1]);
        for (layer, hit) in self.layers.iter_mut().zip(covered) {
            layer.covered += u64::from(hit);
        }
        if !strict && let Some(first) = covered.iter().position(|&hit| hit) {
            self.layers[first].added += 1;
        }
    }

    fn describe(&self, text: &mut String, name: &str) {
        let recall =
            |hits| rate((self.planted > 0).then_some(hits as f64 * 100.0 / self.planted as f64));
        let mut cumulative = self.strict;
        for (level, layer) in ["L1", "L2"].into_iter().zip(&self.layers) {
            cumulative += layer.added;
            text.push_str(&format!(
                "| {name} | {level} | {} | {} | {} | {} | {} | {} | {} |\n",
                layer.candidates,
                layer.matched,
                layer.covered,
                recall(layer.covered),
                layer.added,
                cumulative,
                recall(cumulative),
            ));
        }
    }

    fn describe_base(&self, text: &mut String, name: &str) {
        let recall =
            |hits| rate((self.planted > 0).then_some(hits as f64 * 100.0 / self.planted as f64));
        text.push_str(&format!(
            "| {name} | {} | {} | {} | {} | {} |\n",
            self.planted,
            self.strict,
            recall(self.strict),
            self.candidates_only,
            recall(self.candidates_only),
        ));
    }
}

#[derive(Default)]
struct RelaxedReport {
    all: CoverageCounts,
    contextual: CoverageCounts,
    by_type: BTreeMap<String, CoverageCounts>,
    files: usize,
    documents: u64,
    read_failed: u64,
    parse_or_strict_failed: usize,
    images_skipped: u64,
    password_required: u64,
    unsupported: u64,
    archive_limit: u64,
    children_truncated: u64,
    partial: u64,
    ir_truncated: u64,
    strict_truncated: u64,
    relaxed_truncated: u64,
    relaxed_failed: u64,
}

impl RelaxedReport {
    fn tally(
        &mut self,
        annotation: &AnnotationForTally<'_>,
        out: &FileEval,
        relaxed: &RelaxedFile,
        unscored_types: &BTreeSet<String>,
    ) {
        // 报告只允许输出本体定义里的类型；任意清单字符串不进入报告。
        let counts_by_type = &mut self.by_type;
        let expected: Vec<_> = annotation
            .expected
            .iter()
            .filter(|value| !unscored_types.contains(&value.entity_type))
            .collect();
        let mut covered = vec![[false; 2]; expected.len()];
        let mut contextual = vec![false; expected.len()];
        for (level, candidates) in relaxed.candidates.iter().enumerate() {
            for candidate in candidates {
                let mut matched = false;
                let context_password =
                    candidate.rule == clairmap_rules::engine::CONTEXTUAL_PASSWORD_RULE;
                for (index, value) in expected.iter().enumerate() {
                    if match_expected(candidate, value).is_some() {
                        matched = true;
                        covered[index][level] = true;
                        contextual[index] |= context_password;
                    }
                }
                if context_password {
                    self.contextual.tally_candidate(0, matched);
                }
                self.all.tally_candidate(level, matched);
                if let Some(counts) = counts_by_type.get_mut(&candidate.entity_type) {
                    counts.tally_candidate(level, matched);
                }
            }
        }
        for ((value, hits), context) in expected.into_iter().zip(covered).zip(contextual) {
            let strict = out
                .mentions
                .iter()
                .any(|mention| match_expected(mention, value).is_some());
            self.all.tally_expected(strict, hits);
            if value.entity_type == "credential" {
                self.contextual.tally_expected(strict, [context, false]);
            }
            if let Some(counts) = counts_by_type.get_mut(&value.entity_type) {
                counts.tally_expected(strict, hits);
            }
        }
        self.parse_or_strict_failed += out.failures.len();
        self.images_skipped += out.images_skipped;
        self.password_required += out.password_required;
        self.unsupported += out.unsupported;
        self.archive_limit += out.archive_limit;
        self.children_truncated += out.children_truncated;
        self.partial += relaxed.partial;
        self.ir_truncated += relaxed.ir_truncated;
        self.strict_truncated += relaxed.strict_truncated;
        self.relaxed_truncated += relaxed.truncated;
        self.relaxed_failed += relaxed.failed;
    }

    fn describe(&self) -> String {
        let mut text = format!(
            "# D122 放宽候选离线统计\n\n\
             文件 {}；抽取文档 {}（含容器成员）；不做 OCR。\n\
             候选按最低放宽层计数，提及 ID 已与 L0 及较低层去重。\n\
             对标注按同文件、同类型和值核对；无匹配不代表误报，只有阳性行而无值匹配不算对上。\n\
             召回上限只针对本次实际取得的候选，假定所有对上标注的候选都能保留；不是判断后精度或实测召回。\n\n\
             读文件失败 {}；解析或 L0 失败（含嵌套超限）{}；放宽失败 {}。\n\
             IR 部分解析 {}（其中标记截断 {}）；容器成员收集截断 {}；L0 截断 {}（跳过放宽）；放宽截断 {}。\n\
             跳过图片 {}；需口令 {}；不支持 {}；容器限额 {}。\n\n",
            self.files,
            self.documents,
            self.read_failed,
            self.parse_or_strict_failed,
            self.relaxed_failed,
            self.partial,
            self.ir_truncated,
            self.children_truncated,
            self.strict_truncated,
            self.relaxed_truncated,
            self.images_skipped,
            self.password_required,
            self.unsupported,
            self.archive_limit,
        );
        let rows = || {
            std::iter::once(("合计", &self.all)).chain(
                self.by_type
                    .iter()
                    .filter(|(_, counts)| {
                        counts.planted > 0 || counts.layers.iter().any(|l| l.candidates > 0)
                    })
                    .map(|(kind, counts)| (kind.as_str(), counts)),
            )
        };
        text.push_str(
            "| 范围 | 计分标注 | L0 命中 | L0 召回 | 仅候选覆盖（L1∪L2） | 仅候选召回上限（L1∪L2） |\n\
             |---|---:|---:|---:|---:|---:|\n",
        );
        for (name, counts) in rows() {
            counts.describe_base(&mut text, name);
        }
        text.push_str(
            "\n| 范围 | 最低层 | 候选数 | 对上标注的候选数 | 本层覆盖的标注 | 仅本层候选召回上限 | 本层新增覆盖 | 累计覆盖（含 L0） | 累计召回上限（含 L0） |\n\
             |---|---|---:|---:|---:|---:|---:|---:|---:|\n",
        );
        for (name, counts) in rows() {
            counts.describe(&mut text, name);
        }
        let contextual = &self.contextual.layers[0];
        text.push_str(&format!(
            "\n宽窗口口令单规则：候选 {} 条，标注匹配 {} 条，绕过 L0 新增覆盖 {} 项。\n",
            contextual.candidates, contextual.matched, contextual.added,
        ));
        text
    }
}

/// 标注流只处理显式列出的相对原件，记录错误不打印任何输入内容。
fn annotation_stream(
    input: impl BufRead,
    root: &Path,
) -> Result<BTreeMap<PathBuf, eval_parse::Annotation>> {
    let mut records = BTreeMap::new();
    for line in input.lines() {
        let line = line.map_err(|_| anyhow::anyhow!("读取标注流失败"))?;
        if line.is_empty() {
            continue;
        }
        let input_error = || anyhow::anyhow!("标注流行格式不合规");
        let entry: serde_json::Value = serde_json::from_str(&line).map_err(|_| input_error())?;
        let rel = Path::new(entry["path"].as_str().ok_or_else(input_error)?);
        if !rel
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
        {
            bail!("标注流必须使用语料根下的相对路径");
        }
        let path = root
            .join(rel)
            .canonicalize()
            .map_err(|_| anyhow::anyhow!("标注流的原件不存在"))?;
        if !path.starts_with(root) || !path.is_file() {
            bail!("标注流的原件不在语料根内");
        }
        let annotation = eval_parse::Annotation {
            planted: entry["planted"]
                .as_array()
                .ok_or_else(input_error)?
                .iter()
                .map(|item| {
                    Ok(eval_parse::Planted {
                        entity_type: item["type"].as_str().ok_or_else(input_error)?.into(),
                        value: item["value"].as_str().ok_or_else(input_error)?.into(),
                        normalized: item["normalized"].as_str().map(str::to_owned),
                    })
                })
                .collect::<Result<_>>()?,
            ..Default::default()
        };
        if records.insert(path, annotation).is_some() {
            bail!("标注流重复指定原件");
        }
    }
    Ok(records)
}

fn run_relaxed_counts(options: &Options) -> Result<String> {
    if !cfg!(any(windows, target_os = "linux")) {
        bail!("--relaxed-counts 只在有沙箱的 Windows 和 Linux 上运行");
    }
    let builtin = compile_builtin_at_level(Vec::new(), &BTreeSet::new(), RelaxLevel::L2)?;
    let corpus = options
        .corpus
        .canonicalize()
        .map_err(|_| anyhow::anyhow!("语料根不存在"))?;
    let (files, manifests, extensions, streamed) = if options.annotations_stdin {
        let records = annotation_stream(io::stdin().lock(), &corpus)?;
        (
            records.keys().cloned().collect(),
            BTreeMap::new(),
            CorpusExtensions::default(),
            records,
        )
    } else {
        let manifests = eval_parse::load_manifests(&options.corpus)
            .map_err(|_| anyhow::anyhow!("读语料清单失败"))?;
        let extensions = load_corpus_extensions(&options.corpus)
            .map_err(|_| anyhow::anyhow!("读语料标注扩展失败"))?;
        let files = selected_corpus_files(options).map_err(|_| anyhow::anyhow!("列举语料失败"))?;
        (files, manifests, extensions, BTreeMap::new())
    };
    if files.is_empty() {
        bail!("所选行业没有可评测文件");
    }
    let runtime = std::env::temp_dir().join(format!(
        "clairmap-eval-relaxed-counts-{}",
        std::process::id()
    ));
    fs::create_dir(&runtime).map_err(|_| anyhow::anyhow!("创建离线评测运行时目录失败"))?;
    let worker = match eval_parse::prepare_launch(&options.worker, &runtime) {
        Ok(worker) => worker,
        Err(_) => {
            eval_parse::finish_runtime(&runtime);
            bail!("准备沙箱 worker 失败");
        }
    };
    let mut report = RelaxedReport {
        files: files.len(),
        by_type: if options.types_detail {
            EntityType::ALL
                .into_iter()
                .map(|kind| (entity_type_name(kind), CoverageCounts::default()))
                .collect()
        } else {
            BTreeMap::new()
        },
        ..Default::default()
    };
    let mut worker_version = String::new();
    for path in files {
        let rel = relative(&options.corpus, &path);
        let empty = eval_parse::Annotation::default();
        let annotation = streamed
            .get(&path)
            .or_else(|| manifests.get(&rel))
            .unwrap_or(&empty);
        let scoring = AnnotationForTally::new(&rel, annotation, &extensions);
        let mut out = FileEval {
            relaxed: Some(RelaxedFile::default()),
            ..Default::default()
        };
        match fs::read(&path) {
            Ok(bytes) => eval_document(
                &builtin.ruleset,
                &worker,
                &runtime,
                &rel,
                &path,
                &bytes,
                &mut worker_version,
                true,
                false,
                false,
                0,
                &mut report.documents,
                &mut out,
            ),
            Err(_) => report.read_failed += 1,
        }
        // 失败或部分解析的文件仍进标注分母；不把没读到的文档当作全部匹配。
        if let Some(relaxed) = &out.relaxed {
            report.tally(&scoring, &out, relaxed, &extensions.unscored_types);
        }
    }
    eval_parse::finish_runtime(&runtime);
    Ok(report.describe())
}

// ---------------------------------------------------------------------------------------------
// 生产口径：同一份资料的仅规则与规则加模型
// ---------------------------------------------------------------------------------------------

/// 临时目录内只有运行时文件与产品自己的库；不另存原件或提及明文。
struct LlmWork(PathBuf);

impl LlmWork {
    fn new() -> Result<Self> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "clairmap-eval-extract-{}-{stamp}",
            std::process::id()
        ));
        let access = clairmap_platform::private_dir::create_private_dir(&path)
            .map_err(|_| anyhow::anyhow!("无法创建模型评测工作目录"))?;
        let work = Self(path);
        if !access.is_enforced() {
            bail!("评测临时目录无法保证仅当前用户可访问，请换到支持访问控制的位置");
        }
        fs::create_dir(work.0.join("tmp"))
            .map_err(|_| anyhow::anyhow!("无法创建模型评测的临时子目录"))?;
        Ok(work)
    }
}

impl Drop for LlmWork {
    fn drop(&mut self) {
        if fs::remove_dir_all(&self.0).is_err() {
            eprintln!("模型评测工作目录未完全清理");
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PairOmission {
    Failed(&'static str),
    Unscored(&'static str),
}

type PairResult<T> = std::result::Result<T, PairOmission>;

#[derive(Default)]
struct LlmExtractReport {
    rules: Aggregate,
    combined: Aggregate,
    bands: Option<[[Aggregate; 3]; 2]>,
    scored: u64,
    failed: BTreeMap<&'static str, u64>,
    unscored: BTreeMap<&'static str, u64>,
}

impl LlmExtractReport {
    fn tally(
        &mut self,
        annotation: &AnnotationForTally<'_>,
        rules: &[MentionRecord],
        combined: &[MentionRecord],
        unscored_types: &BTreeSet<String>,
    ) {
        self.scored += 1;
        // 成对报告没有「有规则类型」的单独分组。
        let types_with_rules = BTreeSet::new();
        annotation.tally(&mut self.rules, rules, &types_with_rules, unscored_types);
        annotation.tally(
            &mut self.combined,
            combined,
            &types_with_rules,
            unscored_types,
        );
    }

    fn tally_bands(
        &mut self,
        annotation: &AnnotationForTally<'_>,
        rows: [&[MentionRow]; 2],
        lines: &HashMap<String, BlockLines>,
        unscored_types: &BTreeSet<String>,
    ) {
        use clairmap_contracts::extract_cmd::ConfidenceBand;
        let Some(bands) = &mut self.bands else { return };
        for (source, bins) in rows.into_iter().zip(bands) {
            let mut by_band: [Vec<_>; 3] = Default::default();
            for row in source {
                let index = match ConfidenceBand::of(row.confidence) {
                    ConfidenceBand::High => 0,
                    ConfidenceBand::Medium => 1,
                    ConfidenceBand::Low => 2,
                };
                by_band[index].push(to_scoring_row(row.clone(), lines));
            }
            for (bin, values) in bins.iter_mut().zip(&by_band) {
                annotation.tally(bin, values, &BTreeSet::new(), unscored_types);
            }
        }
    }

    fn omit(&mut self, reason: PairOmission) {
        let (counts, reason) = match reason {
            PairOmission::Failed(reason) => (&mut self.failed, reason),
            PairOmission::Unscored(reason) => (&mut self.unscored, reason),
        };
        *counts.entry(reason).or_default() += 1;
    }

    fn describe(&self) -> String {
        let mut out = String::from("# 抽取评测：仅规则与规则加模型（D121）\n\n");
        out.push_str("仅比较均可评分的同一批顶层虚构文件（不做 OCR、不含容器成员）。仅规则取启用模型前由产品落库的提及。精确率按埋入值匹配计算，未标出的真实值可能降低该数字。\n\n");
        if self.bands.is_some() {
            out.push_str("模型阶段运行表头映射与命中判断。待判断和判假候选从放宽列表查看。各档召回的分母都是全部计分标注，一个值可能在多档命中。\n\n");
        } else {
            out.push_str("模型阶段只合并块抽取和表头映射实际发布的提及。\n\n");
        }
        out.push_str(&format!(
            "成对计分 {} 份；失败 {} 份；未评分 {} 份。\n",
            self.scored,
            self.failed.values().sum::<u64>(),
            self.unscored.values().sum::<u64>()
        ));
        let unscored_mentions = |aggregate: &Aggregate| {
            aggregate
                .unscored
                .values()
                .map(|stats| stats.mentions)
                .sum::<u64>()
        };
        let unscored_planted: u64 = self
            .rules
            .unscored
            .values()
            .map(|stats| stats.planted)
            .sum();
        if unscored_planted > 0 || !self.combined.unscored.is_empty() {
            out.push_str(&format!(
                "- 清单排除：埋入 {unscored_planted} 个，提及仅规则 {} 条、合并 {} 条。\n",
                unscored_mentions(&self.rules),
                unscored_mentions(&self.combined)
            ));
        }
        for (label, counts) in [("失败", &self.failed), ("未评分", &self.unscored)] {
            for (reason, count) in counts {
                out.push_str(&format!("- {label}：{reason} {count} 份\n"));
            }
        }
        out.push_str("\n| 类型 | 埋入 | 仅规则精确率 | 规则加模型精确率 | 仅规则召回 | 规则加模型召回 | 召回增量（百分点） |\n| --- | ---: | ---: | ---: | ---: | ---: | ---: |\n");
        append_pair_rates(&mut out, "合计", self.rules.all, self.combined.all);
        for kind in self
            .rules
            .types
            .keys()
            .chain(self.combined.types.keys())
            .collect::<BTreeSet<_>>()
        {
            append_pair_rates(
                &mut out,
                kind,
                self.rules.types.get(kind).copied().unwrap_or_default(),
                self.combined.types.get(kind).copied().unwrap_or_default(),
            );
        }
        if let Some([before, after]) = &self.bands {
            out.push_str("\n| 档位 | 埋入 | 仅规则精确率 | 规则加模型精确率 | 仅规则召回 | 规则加模型召回 | 召回增量（百分点） |\n| --- | ---: | ---: | ---: | ---: | ---: | ---: |\n");
            for ((name, before), after) in ["高", "中", "低"].into_iter().zip(before).zip(after)
            {
                append_pair_rates(&mut out, name, before.all, after.all);
            }
        }
        out
    }
}

fn append_pair_rates(out: &mut String, kind: &str, rules: TypeStats, combined: TypeStats) {
    let delta = rules
        .recall()
        .zip(combined.recall())
        .map_or_else(|| "—".to_owned(), |(a, b)| format!("{:+.1}", b - a));
    out.push_str(&format!(
        "| {kind} | {} | {} | {} | {} | {} | {delta} |\n",
        rules.planted,
        rate(rules.precision()),
        rate(combined.precision()),
        rate(rules.recall()),
        rate(combined.recall())
    ));
}

fn production_mentions(cli: &EvalCli<'_>, doc: &str) -> PairResult<Vec<MentionRow>> {
    let failure = PairOmission::Failed("读取生产提及失败、结果被遮挡或模型提及缺少有效坐标");
    let mut rows = Vec::new();
    let mut cursors = BTreeSet::new();
    let mut cursor: Option<String> = None;
    loop {
        let mut args = vec!["mention", "list", "--doc", doc, "--limit", "1000"];
        if let Some(after) = cursor.as_deref() {
            args.extend(["--cursor", after]);
        }
        let data = cli.json(&args).map_err(|_| failure)?;
        let page: MentionList = serde_json::from_value(data).map_err(|_| failure)?;
        if page.masked
            || page.items.iter().any(|row| {
                row.retired
                    || row.document_id != doc
                    || is_model_mention(row)
                        && (row.block_id.is_none()
                            || row.span.is_none_or(|span| span.start >= span.end))
            })
        {
            return Err(failure);
        }
        rows.extend(page.items);
        let Some(next) = page.next_cursor else {
            return Ok(rows);
        };
        if !cursors.insert(next.clone()) {
            return Err(failure);
        }
        cursor = Some(next);
    }
}

fn to_scoring_row(row: MentionRow, lines: &HashMap<String, BlockLines>) -> MentionRecord {
    let block_id = row.block_id.unwrap_or_default();
    let start = row.span.map(|span| span.start);
    MentionRecord {
        entity_type: entity_type_name(row.entity_type),
        raw: row.raw,
        normalized: row.normalized,
        example: row.flags.contains(&MentionFlag::Example),
        platform_owned: false,
        rule: row.rule.unwrap_or_default(),
        line: start.and_then(|at| lines.get(&block_id)?.line_of(at as usize)),
        block_id,
        start: start.map_or(0, u64::from),
        nested: row.parent.is_some(),
    }
}

fn is_model_mention(row: &MentionRow) -> bool {
    // 目前列表不公开抽取器字段。生产模板名没有规则包的「包 ID/」前缀。
    matches!(
        row.rule.as_deref(),
        Some(
            "block_extract"
                | "block_extract.entities"
                | "note_extract"
                | "note_extract.entities"
                | "header_map"
        )
    )
}

fn combine_production_mentions(
    rules: &[MentionRow],
    after: Vec<MentionRow>,
    lines: &HashMap<String, BlockLines>,
) -> Vec<MentionRecord> {
    paired_mentions(rules, after, false)
        .into_iter()
        .map(|row| to_scoring_row(row, lines))
        .collect()
}

fn paired_mentions(
    rules: &[MentionRow],
    after: Vec<MentionRow>,
    structured: bool,
) -> Vec<MentionRow> {
    let evidence = |row: &MentionRow| {
        row.block_id
            .clone()
            .zip(row.span)
            .map(|(block, span)| (block, span.start, span.end, row.entity_type))
    };
    let mut seen: BTreeSet<_> = rules.iter().filter_map(evidence).collect();
    let mut combined = rules.to_vec();
    combined.extend(after.into_iter().filter(|row| {
        (is_model_mention(row)
            || structured
                && row.rule.as_deref() == Some(clairmap_rules::engine::CONTEXTUAL_PASSWORD_RULE))
            && evidence(row).is_some_and(|key| seen.insert(key))
    }));
    combined
}

fn check_model_jobs(report: &LlmRunReport, doc: &str) -> PairResult<()> {
    check_requested_jobs(report, doc, LlmTask::BlockExtract)
}

fn check_requested_jobs(report: &LlmRunReport, doc: &str, extra: LlmTask) -> PairResult<()> {
    let failure = PairOmission::Failed("模型任务失败或未处理完");
    if report.remaining != 0 || report.busy || report.paused || report.budget_exhausted {
        return Err(failure);
    }
    let mut done = BTreeSet::new();
    let mut skipped = BTreeSet::new();
    let intended = BTreeSet::from([extra, LlmTask::HeaderMap]);
    for item in &report.results {
        let job = &item.job;
        if job.document_id != doc
            || job.state != "done"
            || job.error.is_some()
            || job.chunks_done != job.chunks_total
            || !intended.contains(&job.task)
            || !done.insert(job.task)
        {
            return Err(failure);
        }
    }
    for item in &report.skipped {
        if item.document_id.as_deref() != Some(doc)
            || item.code != "not_applicable"
            || !intended.contains(&item.task)
            || done.contains(&item.task)
            || !skipped.insert(item.task)
        {
            return Err(failure);
        }
    }
    if done.len() + skipped.len() != intended.len() || done.len() != report.enqueued as usize {
        return Err(failure);
    }
    if done.is_empty() {
        return Err(PairOmission::Unscored("无适用的模型任务"));
    }
    Ok(())
}

fn production_detail(cli: &EvalCli<'_>, doc: &str, offset: u32) -> PairResult<DocumentDetail> {
    let failure = PairOmission::Failed("读取生产文档失败");
    let data = cli
        .json(&[
            "doc",
            "show",
            doc,
            "--content",
            "--limit",
            "1000",
            "--offset",
            &offset.to_string(),
        ])
        .map_err(|_| failure)?;
    serde_json::from_value(data).map_err(|_| failure)
}

fn scoring_lines(
    cli: &EvalCli<'_>,
    doc: &str,
    want_lines: bool,
) -> PairResult<HashMap<String, BlockLines>> {
    let first = production_detail(cli, doc, 0)?;
    if matches!(
        first.document.parse_status.as_deref(),
        Some("unsupported" | "blocked" | "held")
    ) {
        return Err(PairOmission::Unscored("本次无法解析的资料"));
    }
    let parse_failure = PairOmission::Failed("解析失败或结果截断");
    let parsed = first.parse.ok_or(parse_failure)?;
    if parsed.state != "current"
        || parsed.omitted_blocks != 0
        || parsed.omitted_bytes != 0
        || parsed
            .quality
            .iter()
            .any(|flag| matches!(flag, QualityFlag::Truncated | QualityFlag::PartialFailure))
    {
        return Err(parse_failure);
    }
    if parsed.members.is_some() {
        return Err(PairOmission::Unscored("含容器成员的文件"));
    }
    let extracted = first
        .extraction
        .ok_or(PairOmission::Failed("规则抽取未完成"))?;
    if extracted.state.as_deref() != Some("done") || extracted.truncated {
        return Err(PairOmission::Failed("规则抽取失败或结果截断"));
    }
    let mut page = first.content.ok_or(parse_failure)?;
    if page.page.offset != 0 || page.generation != parsed.generation {
        return Err(parse_failure);
    }
    let mut lines = HashMap::new();
    let mut marker = false;
    loop {
        for block in &page.blocks {
            marker |= has_test_marker(&block.text);
            if want_lines && block.locator.line_start.is_some() {
                lines.insert(
                    block.id.clone(),
                    BlockLines::of(block.locator.line_start, &block.text),
                );
            }
        }
        if marker && !want_lines {
            return Ok(lines);
        }
        let next = u64::from(page.page.offset) + page.blocks.len() as u64;
        if next >= page.page.total {
            break;
        }
        if page.blocks.is_empty() {
            return Err(parse_failure);
        }
        let offset = u32::try_from(next).map_err(|_| parse_failure)?;
        page = production_detail(cli, doc, offset)?
            .content
            .ok_or(parse_failure)?;
        if page.page.offset != offset || page.generation != parsed.generation {
            return Err(parse_failure);
        }
    }
    if !marker {
        return Err(PairOmission::Unscored("可见内容无虚构数据标记"));
    }
    Ok(lines)
}

fn import_corpus_file(cli: &EvalCli<'_>, corpus: &Path, rel: &str) -> PairResult<String> {
    let invalid = PairOmission::Unscored("原件路径不在语料目录或不是文件");
    let failure = PairOmission::Failed("产品导入失败");
    // 用 manifest 的相对路径与 CLI 返回的文档 ID 对齐，不靠文件名、结果顺序或模型内容猜测。
    let path = corpus.join(rel).canonicalize().map_err(|_| failure)?;
    if !path.starts_with(corpus) || !path.is_file() {
        return Err(invalid);
    }
    let data = cli
        .json(&["import", path.to_str().ok_or(invalid)?, "--no-parse"])
        .map_err(|_| failure)?;
    data.pointer("/items/0/document_id")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .ok_or(failure)
}

fn run_llm_extract(root: &Path, options: &Options, llm: &LlmEvalOptions) -> Result<String> {
    let corpus = root
        .join(&options.corpus)
        .canonicalize()
        .map_err(|_| anyhow::anyhow!("无法找到仓库的虚构语料"))?;
    let manifests =
        eval_parse::load_manifests(&corpus).map_err(|_| anyhow::anyhow!("无法读取语料清单"))?;
    let extensions =
        load_corpus_extensions(&corpus).map_err(|_| anyhow::anyhow!("无法读取语料的评测扩展"))?;
    let manifests: Vec<_> = manifests
        .into_iter()
        .filter(|(rel, _)| {
            let industry = rel.split('/').next().unwrap_or_default();
            options.industries.is_empty() || options.industries.iter().any(|item| item == industry)
        })
        .take(llm.limit.unwrap_or(usize::MAX))
        .collect();
    if manifests.is_empty() {
        bail!("没有符合筛选条件的清单条目");
    }
    let work = LlmWork::new()?;
    let binary = EvalCli::install(&llm.cli, &options.worker, &work.0)?;
    let cli = EvalCli::new(&binary, &work.0, llm.api_key_env.as_deref());
    let config = cli.read_model(&llm.config, &llm.key_dir, &llm.data_dir)?;
    cli.json(&["init", "--quiet"])
        .map_err(|_| anyhow::anyhow!("无法初始化隔离的评测库"))?;
    let mut report = LlmExtractReport::default();
    let mut documents = Vec::new();
    let mut seen = BTreeSet::new();
    for (rel, annotation) in manifests {
        match import_corpus_file(&cli, &corpus, &rel) {
            Ok(doc) if seen.insert(doc.clone()) => documents.push((rel, doc, annotation)),
            Ok(_) => report.omit(PairOmission::Unscored("原件内容重复")),
            Err(reason) => report.omit(reason),
        }
    }
    if documents.is_empty() {
        return Ok(report.describe());
    }
    // 产品在解析后自动运行当前规则；此前隔离库中没有模型配置，规则保持 L0。
    if cli.json(&["parse", "run", "--no-ocr"]).is_err() {
        report
            .failed
            .insert("生产解析命令未完成", documents.len() as u64);
        return Ok(report.describe());
    }
    if llm.structured {
        cli.add_model_with_probe(&config, true)?;
        report.bands = Some(Default::default());
    } else {
        cli.add_model(&config)?;
    }
    for (rel, doc, annotation) in documents {
        let outcome = (|| -> PairResult<_> {
            let lines = scoring_lines(&cli, &doc, extensions.labeled_lines.contains_key(&rel))?;
            let rules = production_mentions(&cli, &doc)?;
            if rules.iter().any(is_model_mention) {
                return Err(PairOmission::Failed("规则快照已有模型提及"));
            }
            let failed = PairOmission::Failed("模型命令或结果读取失败");
            let data = cli
                .json(&[
                    "llm",
                    "run",
                    "--document",
                    &doc,
                    "--task",
                    if llm.structured {
                        "header_map,hit_judge"
                    } else {
                        "block_extract,header_map"
                    },
                    "--config",
                    &config.name,
                ])
                .map_err(|_| failed)?;
            let jobs: LlmRunReport = serde_json::from_value(data).map_err(|_| failed)?;
            if llm.structured {
                check_requested_jobs(&jobs, &doc, LlmTask::HitJudge)?;
            } else {
                check_model_jobs(&jobs, &doc)?;
            }
            let after = production_mentions(&cli, &doc)?;
            Ok((rules, after, lines))
        })();
        let (before, after, lines) = match outcome {
            Ok(pair) => pair,
            Err(reason) => {
                report.omit(reason);
                continue;
            }
        };
        let annotation = AnnotationForTally::new(&rel, &annotation, &extensions);
        let rules: Vec<_> = before
            .iter()
            .cloned()
            .map(|row| to_scoring_row(row, &lines))
            .collect();
        let combined = if llm.structured {
            let combined = paired_mentions(&before, after, true);
            report.tally_bands(
                &annotation,
                [&before, &combined],
                &lines,
                &extensions.unscored_types,
            );
            combined
                .into_iter()
                .map(|row| to_scoring_row(row, &lines))
                .collect()
        } else {
            combine_production_mentions(&before, after, &lines)
        };
        report.tally(&annotation, &rules, &combined, &extensions.unscored_types);
    }
    Ok(report.describe())
}

// ---------------------------------------------------------------------------------------------
// 语料遍历与汇总
// ---------------------------------------------------------------------------------------------

/// 跑一遍评测。
fn selected_corpus_files(options: &Options) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    eval_parse::walk(&options.corpus, &mut files)?;
    let selected: BTreeSet<&str> = options.industries.iter().map(String::as_str).collect();
    if !selected.is_empty() {
        files.retain(|path| {
            let rel = relative(&options.corpus, path);
            let industry = rel.split('/').next().unwrap_or_default();
            selected.contains(industry)
        });
    }
    files.sort();
    Ok(files)
}

fn run(options: &Options) -> Result<Report> {
    let started = Instant::now();
    let builtin = compile_builtin(Vec::new())?;
    let runtime =
        std::env::temp_dir().join(format!("clairmap-eval-extract-{}", std::process::id()));
    fs::create_dir_all(&runtime).with_context(|| format!("创建 {} 失败", runtime.display()))?;
    if let Some(models) = &options.ocr_models {
        eval_parse::install_ocr_models(models, &runtime)?;
    }
    // 模型拷完再准备启动（Windows 上授权要覆盖 `ocr/` 里的模型）。
    let worker = eval_parse::prepare_launch(&options.worker, &runtime)?;
    let manifests = eval_parse::load_manifests(&options.corpus)?;
    let extensions = read_corpus_extensions(&options.corpus, options.diagnostics.is_some())?;
    let files = selected_corpus_files(options)?;
    if files.is_empty() {
        eval_parse::finish_runtime(&runtime);
        bail!(
            "{} 里没有可评测的文件{}",
            options.corpus.display(),
            if options.industries.is_empty() {
                String::new()
            } else {
                format!("（--industry：{}）", options.industries.join("、"))
            }
        );
    }
    let industries: BTreeSet<String> = files
        .iter()
        .filter_map(|path| {
            relative(&options.corpus, path)
                .split('/')
                .next()
                .map(str::to_string)
        })
        .collect();
    let mut worker_version = String::new();
    let mut aggregate = Aggregate::default();
    let mut documents = 0_u64;
    let mut ir_bytes = 0_u64;
    let mut parse_time = Duration::ZERO;
    let mut extract_time = Duration::ZERO;
    let mut stats = ExtractStats::default();
    let mut failures = Vec::new();
    let mut images_skipped = 0_u64;
    let mut password_required = 0_u64;
    let mut unsupported = 0_u64;
    let mut archive_limit = 0_u64;
    let mut children_truncated = 0_u64;
    let collect_blocks = options.dump_misses.is_some()
        || options.dump_mentions.is_some()
        || options.diagnostics.is_some();
    // 有按行标注的文件才需要每条提及的行号。
    let want_lines = !extensions.labeled_lines.is_empty();
    let mut miss_dump = String::new();
    let mut miss_count = 0_u64;
    let mut mention_dump = String::new();
    let mut mention_count = 0_u64;
    let mut diagnostics = String::new();
    let mut negative = NegativeStats::default();
    // 各过滤器压掉的计数是线程局部的：语料循环之前清掉别的调用留下的，循环之后取走。
    clairmap_rules::noise::take_suppressed_by_filter();
    for path in &files {
        let rel = relative(&options.corpus, path);
        let annotation = manifests.get(&rel).cloned().unwrap_or_default();
        let scoring = AnnotationForTally::new(&rel, &annotation, &extensions);
        let lines = scoring.lines;
        let labels = scoring.labels;
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) => {
                failures.push(format!("{rel}：读文件失败（{error}）"));
                continue;
            }
        };
        let mut out = FileEval {
            diagnostic_mentions: options.diagnostics.as_ref().map(|_| Vec::new()),
            ..FileEval::default()
        };
        eval_document(
            &builtin.ruleset,
            &worker,
            &runtime,
            &rel,
            path,
            &bytes,
            &mut worker_version,
            options.no_ocr,
            collect_blocks,
            want_lines,
            0,
            &mut documents,
            &mut out,
        );
        scoring.tally(
            &mut aggregate,
            &out.mentions,
            &builtin.types,
            &extensions.unscored_types,
        );
        // 有按行标注的文件不进阴性集：它的误报按行算（落在已标阴性的行上才是）。
        if annotation.planted.is_empty()
            && !extensions.loose.contains_key(&rel)
            && !extensions.unscored_values.contains_key(&rel)
            && lines.is_none()
        {
            tally_negative(
                &mut negative,
                &out.mentions,
                out.ir_bytes,
                &extensions.unscored_types,
            );
        }
        if options.dump_misses.is_some() {
            miss_count += append_miss_dump(
                &mut miss_dump,
                &rel,
                &annotation.planted,
                labels,
                &out.mentions,
                &out.debug_blocks,
                &builtin.ruleset,
            );
        }
        if options.dump_mentions.is_some() {
            mention_count += append_mention_dump(
                &mut mention_dump,
                &rel,
                &out.mentions,
                &out.debug_blocks,
                &options.dump_types,
                lines,
            );
        }
        if options.diagnostics.is_some() {
            let entry = diagnostic_file(
                &rel,
                &annotation,
                &scoring,
                &extensions.unscored_types,
                extensions.positions.get(&rel).map_or(&[], Vec::as_slice),
                &out,
            );
            diagnostics.push_str(&entry.to_string());
            diagnostics.push('\n');
        }
        ir_bytes = ir_bytes.saturating_add(out.ir_bytes);
        parse_time += out.parse_time;
        extract_time += out.extract_time;
        images_skipped += out.images_skipped;
        password_required += out.password_required;
        unsupported += out.unsupported;
        archive_limit += out.archive_limit;
        children_truncated += out.children_truncated;
        failures.extend(out.failures);
        stats.blocks += out.stats.blocks;
        stats.bytes += out.stats.bytes;
        stats.candidates += out.stats.candidates;
        stats.suppressed += out.stats.suppressed;
        stats.dropped_oversize += out.stats.dropped_oversize;
        stats.dropped_invalid += out.stats.dropped_invalid;
        stats.duplicates += out.stats.duplicates;
    }
    if let Some(path) = &options.dump_misses {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .with_context(|| format!("创建 {} 失败", parent.display()))?;
        }
        fs::write(path, &miss_dump).with_context(|| format!("写 {} 失败", path.display()))?;
        // 只报计数与路径，不带任何埋入值。
        println!(
            "漏检排查：{} 条已写 {}（含语料里的值，只供本机排查，勿提交、勿贴进报告）",
            miss_count,
            display_path(&crate::workspace_root(), path)
        );
    }
    if let Some(path) = &options.dump_mentions {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .with_context(|| format!("创建 {} 失败", parent.display()))?;
        }
        fs::write(path, &mention_dump).with_context(|| format!("写 {} 失败", path.display()))?;
        // 只报计数与路径，不带任何值。
        println!(
            "提及排查：{} 条已写 {}（含语料里的值，只供本机排查，勿提交、勿贴进报告）",
            mention_count,
            display_path(&crate::workspace_root(), path)
        );
    }
    let suppressed_by_filter = clairmap_rules::noise::take_suppressed_by_filter();
    // 噪声集用单独的文档计数，报告里的“抽取的文档”只算语料。
    let corpus_documents = documents;
    let mut noise_documents = 0_u64;
    let mut noise = evaluate_noise(
        &builtin.ruleset,
        &worker,
        &runtime,
        options.no_ocr,
        &mut worker_version,
        &mut noise_documents,
    );
    if let Some(noise) = noise.as_mut() {
        noise.suppressed_by_filter = clairmap_rules::noise::take_suppressed_by_filter();
    }
    eval_parse::finish_runtime(&runtime);
    if let Some(path) = &options.diagnostics {
        write_report(path, &diagnostics).map_err(|_| anyhow::anyhow!("写结构排查报告失败"))?;
    }
    // 按行标注的汇总在 `extensions` 的字段被移走之前算，标注类别在 `aggregate` 被移走之前取。
    let labeled = (!extensions.labeled_lines.is_empty()).then(|| LabeledCorpus {
        files: extensions.labeled_lines.len() as u64,
        true_lines: labeled_total(&extensions, |lines| &lines.true_lines),
        false_lines: labeled_total(&extensions, |lines| &lines.false_lines),
        unknown_lines: labeled_total(&extensions, |lines| &lines.unknown_lines),
    });
    let labels = std::mem::take(&mut aggregate.labels);
    Ok(Report {
        corpus: display_path(&crate::workspace_root(), &options.corpus),
        files: files.len() as u64,
        documents: corpus_documents,
        industries: industries.into_iter().collect(),
        no_ocr: options.no_ocr,
        ocr_models: options.ocr_models.is_some(),
        types_detail: options.types_detail,
        aggregate,
        types_with_rules: builtin.types,
        enabled_rules: builtin.enabled_rules,
        fingerprint: builtin.ruleset.fingerprint(),
        ir_bytes,
        parse_time,
        extract_time,
        elapsed: started.elapsed(),
        images_skipped,
        password_required,
        unsupported,
        archive_limit,
        children_truncated,
        failures,
        stats,
        noise,
        suppressed_by_filter,
        unscored_types: extensions.unscored_types,
        negative: (negative.files > 0).then_some(negative),
        labeled,
        labels,
        worker_version,
    })
}

/// 有按行标注的文件里某一类行的总数（报告用）。
fn labeled_total(
    extensions: &CorpusExtensions,
    pick: impl Fn(&LabeledLines) -> &BTreeSet<u32>,
) -> u64 {
    extensions
        .labeled_lines
        .values()
        .map(|lines| pick(lines).len() as u64)
        .sum()
}

/// 相对语料根的路径（`/` 分隔）。
fn relative(corpus: &Path, path: &Path) -> String {
    path.strip_prefix(corpus)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

// ---------------------------------------------------------------------------------------------
// 语料的评测扩展（公开语料的转换脚本写进 manifest.json 的额外顶层字段）
// ---------------------------------------------------------------------------------------------

/// 一条宽松期望：`value` 是样例行，该类型的任一提及只要原文是它的一部分就算命中。
///
/// 刻意不实现 `Debug`：值是资料内容（LOG-004）。
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct LooseExpectation {
    pub(crate) entity_type: String,
    pub(crate) value: String,
}

/// 语料 manifest 的评测扩展：不计分的类型、不计分的埋入值与宽松期望（`eval_parse` 不认识的字段，只由本命令读）。
#[derive(Default)]
pub(crate) struct CorpusExtensions {
    /// 命中不算对得上也不算误报、埋入不计入召回分母的类型（如本阶段不抽取的 address）。
    pub(crate) unscored_types: BTreeSet<String>,
    /// 文件（相对语料根）→ 宽松期望。
    pub(crate) loose: BTreeMap<String, Vec<LooseExpectation>>,
    /// 文件（相对语料根）→ 不计分的埋入值（如不满足 Luhn 的银行卡号）：只在“不计分”一节计数，
    /// 与它对得上的提及不计入精确率。
    pub(crate) unscored_values: BTreeMap<String, Vec<LooseExpectation>>,
    /// 文件（相对语料根）→ 按行标注（CredData 这类只标注了部分行的语料）。
    pub(crate) labeled_lines: BTreeMap<String, LabeledLines>,
    /// 文件（相对语料根）→ 埋入值的标注类别（与 `eval_parse::load_manifests` 读出的 `planted[]` 对齐；全都没给时不记）。
    pub(crate) labels: BTreeMap<String, Vec<Option<String>>>,
    /// 文件（相对语料根）→ 虚构语料标注的 `where`；仅排查时读取。
    positions: BTreeMap<String, Vec<Option<String>>>,
}

/// 从 manifest 读与评测埋入项对齐的可选标注（`type` 和 `value` 都是字符串的条目）。
fn manifest_plant_field(
    value: &serde_json::Value,
    industry: &str,
    field: &str,
) -> BTreeMap<String, Vec<Option<String>>> {
    let mut result = BTreeMap::new();
    let Some(files) = value.get("files").and_then(|files| files.as_array()) else {
        return result;
    };
    for file in files {
        let Some(path) = file.get("path").and_then(|path| path.as_str()) else {
            continue;
        };
        let Some(planted) = file.get("planted").and_then(|planted| planted.as_array()) else {
            continue;
        };
        let labels: Vec<Option<String>> = planted
            .iter()
            .filter(|entry| {
                entry
                    .get("type")
                    .is_some_and(|value| value.as_str().is_some())
                    && entry
                        .get("value")
                        .is_some_and(|value| value.as_str().is_some())
            })
            .map(|entry| {
                entry
                    .get(field)
                    .and_then(|label| label.as_str())
                    .filter(|label| !label.is_empty())
                    .map(str::to_owned)
            })
            .collect();
        if labels.iter().any(Option::is_some) {
            result.insert(format!("{industry}/{path}"), labels);
        }
    }
    result
}

/// manifest 顶层的 `labeled_lines`：`{相对路径: {"true" | "false" | "unknown": [行号]}}`；不是正整数的行号跳过。
fn manifest_labeled_lines(
    value: &serde_json::Value,
    industry: &str,
) -> BTreeMap<String, LabeledLines> {
    fn lines_of(value: &serde_json::Value, key: &str) -> BTreeSet<u32> {
        value
            .get(key)
            .and_then(|lines| lines.as_array())
            .map(|lines| {
                lines
                    .iter()
                    .filter_map(|line| line.as_u64())
                    .filter(|line| (1..=u64::from(u32::MAX)).contains(line))
                    .map(|line| u32::try_from(line).unwrap_or(u32::MAX))
                    .collect()
            })
            .unwrap_or_default()
    }
    let mut result = BTreeMap::new();
    let Some(entries) = value
        .get("labeled_lines")
        .and_then(|field| field.as_object())
    else {
        return result;
    };
    for (path, lines) in entries {
        let lines = LabeledLines {
            true_lines: lines_of(lines, "true"),
            false_lines: lines_of(lines, "false"),
            unknown_lines: lines_of(lines, "unknown"),
        };
        if lines.true_lines.is_empty()
            && lines.false_lines.is_empty()
            && lines.unknown_lines.is_empty()
        {
            continue;
        }
        result.insert(format!("{industry}/{path}"), lines);
    }
    result
}

/// manifest 顶层一个“文件 → [{type, value}]”的扩展字段。
fn manifest_expectations(
    value: &serde_json::Value,
    key: &str,
    industry: &str,
) -> BTreeMap<String, Vec<LooseExpectation>> {
    let mut result = BTreeMap::new();
    let Some(entries) = value.get(key).and_then(|field| field.as_object()) else {
        return result;
    };
    for (path, entries) in entries {
        let Some(entries) = entries.as_array() else {
            continue;
        };
        let expectations: Vec<LooseExpectation> = entries
            .iter()
            .filter_map(|entry| {
                let entity_type = entry.get("type").and_then(|value| value.as_str())?;
                let value = entry.get("value").and_then(|value| value.as_str())?;
                // 空串对不上任何提及，等于没写。
                (!value.is_empty()).then(|| LooseExpectation {
                    entity_type: entity_type.to_string(),
                    value: value.to_string(),
                })
            })
            .collect();
        if !expectations.is_empty() {
            result.insert(format!("{industry}/{path}"), expectations);
        }
    }
    result
}

/// 读语料根下每个一级目录的 `manifest.json`，取 `unscored_types`、`loose`、`unscored_values`、`labeled_lines` 与
/// `planted[].label` 这几个扩展字段；没有这些字段时为空。其余字段一律不看（埋入值仍由 `eval_parse::load_manifests` 读取）。
pub(crate) fn load_corpus_extensions(corpus: &Path) -> Result<CorpusExtensions> {
    read_corpus_extensions(corpus, false)
}

fn read_corpus_extensions(corpus: &Path, report_positions: bool) -> Result<CorpusExtensions> {
    let mut extensions = CorpusExtensions::default();
    let entries = fs::read_dir(corpus).with_context(|| format!("读 {} 失败", corpus.display()))?;
    for entry in entries {
        let entry = entry.with_context(|| format!("读 {} 失败", corpus.display()))?;
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let industry = dir
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let manifest = dir.join("manifest.json");
        if !manifest.is_file() {
            continue;
        }
        let bytes =
            fs::read(&manifest).with_context(|| format!("读 {} 失败", manifest.display()))?;
        let value: serde_json::Value = serde_json::from_slice(&bytes)
            .with_context(|| format!("{} 不是合法 JSON", manifest.display()))?;
        if let Some(types) = value
            .get("unscored_types")
            .and_then(|types| types.as_array())
        {
            for entity_type in types.iter().filter_map(|entry| entry.as_str()) {
                extensions.unscored_types.insert(entity_type.to_string());
            }
        }
        // 键里带行业前缀，各行业目录的合并进来（不是覆盖上一个行业的）。
        extensions
            .loose
            .extend(manifest_expectations(&value, "loose", &industry));
        extensions.unscored_values.extend(manifest_expectations(
            &value,
            "unscored_values",
            &industry,
        ));
        extensions
            .labeled_lines
            .extend(manifest_labeled_lines(&value, &industry));
        extensions
            .labels
            .extend(manifest_plant_field(&value, &industry, "label"));
        if report_positions {
            extensions
                .positions
                .extend(manifest_plant_field(&value, &industry, "where"));
        }
    }
    Ok(extensions)
}

// ---------------------------------------------------------------------------------------------
// 阴性集（manifest 没有埋入值的文件）
// ---------------------------------------------------------------------------------------------

/// 阴性集的计数：这些文件没有期望值，出现的任何提及都是误报（不计分类型除外）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct NegativeStats {
    pub(crate) files: u64,
    pub(crate) bytes: u64,
    pub(crate) mentions: BTreeMap<String, u64>,
}

impl NegativeStats {
    /// 某类型每 10 KB 文本的提及数；没有文本时为 0。
    pub(crate) fn per_10kb(&self, entity_type: &str) -> f64 {
        if self.bytes == 0 {
            return 0.0;
        }
        self.mentions.get(entity_type).copied().unwrap_or(0) as f64 * 10_240.0 / self.bytes as f64
    }
}

/// 把一份阴性文件的提及计进阴性集（不计分类型不算误报）。
fn tally_negative(
    negative: &mut NegativeStats,
    mentions: &[MentionRecord],
    bytes: u64,
    unscored: &BTreeSet<String>,
) {
    negative.files += 1;
    negative.bytes = negative.bytes.saturating_add(bytes);
    for mention in mentions {
        if unscored.contains(&mention.entity_type) {
            continue;
        }
        *negative
            .mentions
            .entry(mention.entity_type.clone())
            .or_insert(0) += 1;
    }
}

// ---------------------------------------------------------------------------------------------
// 噪声集
// ---------------------------------------------------------------------------------------------

/// 噪声集的计数（`bytes` 是喂给引擎的 IR 文本字节数）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct NoiseStats {
    /// 噪声集根目录（相对工作区根的路径）。
    pub(crate) root: String,
    pub(crate) files: u64,
    pub(crate) documents: u64,
    pub(crate) bytes: u64,
    /// 算误报的提及（按类型）。
    pub(crate) mentions: BTreeMap<String, u64>,
    /// 带 `example` 标记的提及（按类型）：示例值与占位符，保留但不算误报。
    pub(crate) example: BTreeMap<String, u64>,
    /// `scope = platform_owned` 的提及（按类型）：平台自有的域名，不算误报。
    pub(crate) platform_owned: BTreeMap<String, u64>,
    /// 对上该文件 `planted[]` 的提及数：噪声集里埋入的真值被命中，不算误报。
    pub(crate) truths: u64,
    /// 降噪压掉的候选数（引擎的统计）。
    pub(crate) suppressed: u64,
    /// 噪声集上各降噪过滤器压掉的候选数（按过滤器名）。
    pub(crate) suppressed_by_filter: Vec<(&'static str, u64)>,
}

/// 噪声集里的一个提及归到哪一类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NoiseClass {
    Truth,
    Example,
    PlatformOwned,
    FalsePositive,
}

/// 噪声集的一条提及怎么归类：先看是否对上该文件的埋入值，再看示例标记与平台自有域名，其余是误报。
fn classify_noise_mention(mention: &MentionRecord, expected: &[Expected]) -> NoiseClass {
    if expected
        .iter()
        .any(|value| match_expected(mention, value).is_some())
    {
        return NoiseClass::Truth;
    }
    if mention.example {
        return NoiseClass::Example;
    }
    if mention.platform_owned {
        return NoiseClass::PlatformOwned;
    }
    NoiseClass::FalsePositive
}

impl NoiseStats {
    /// 某类型每 10 KB 文本的误报数；没有文本时为 0。
    pub(crate) fn per_10kb(&self, entity_type: &str) -> f64 {
        if self.bytes == 0 {
            return 0.0;
        }
        self.mentions.get(entity_type).copied().unwrap_or(0) as f64 * 10_240.0 / self.bytes as f64
    }
}

/// 噪声集的目录：`testdata/eval/noise/`（EXT-008 的噪声样本集，含 fmtkit 反例的副本）；`testdata/noise/` 是任务书最初的写法，兼容。
const NOISE_DIRS: [&str; 2] = ["testdata/noise", "testdata/eval/noise"];

/// 找噪声集目录（相对工作区根）。
fn noise_root(root: &Path) -> Option<(PathBuf, String)> {
    for candidate in NOISE_DIRS {
        let path = root.join(candidate);
        if path.is_dir() {
            return Some((path, candidate.to_string()));
        }
    }
    None
}

/// 噪声集：解析里面的全部文件并抽取，没有对上埋入值、也不是示例值或平台自有域名的提及算误报。找不到目录时返回 `None`。
fn evaluate_noise(
    ruleset: &Ruleset,
    worker: &Path,
    runtime: &Path,
    no_ocr: bool,
    worker_version: &mut String,
    documents: &mut u64,
) -> Option<NoiseStats> {
    let root = crate::workspace_root();
    let (dir, label) = noise_root(&root)?;
    let mut files = Vec::new();
    if eval_parse::walk(&dir, &mut files).is_err() {
        return None;
    }
    files.sort();
    let manifests = eval_parse::load_manifests(&dir).unwrap_or_default();
    let mut stats = NoiseStats {
        root: label,
        ..NoiseStats::default()
    };
    for path in &files {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(_) => continue,
        };
        let rel = relative(&dir, path);
        let expected: Vec<Expected> = manifests
            .get(&rel)
            .map(|annotation| annotation.planted.iter().map(Expected::exact).collect())
            .unwrap_or_default();
        let mut out = FileEval::default();
        eval_document(
            ruleset,
            worker,
            runtime,
            &rel,
            path,
            &bytes,
            worker_version,
            no_ocr,
            false,
            false,
            0,
            documents,
            &mut out,
        );
        stats.files += 1;
        stats.documents += out.documents;
        stats.bytes = stats.bytes.saturating_add(out.ir_bytes);
        stats.suppressed += out.stats.suppressed;
        for mention in out.mentions {
            match classify_noise_mention(&mention, &expected) {
                NoiseClass::Truth => stats.truths += 1,
                NoiseClass::Example => {
                    *stats.example.entry(mention.entity_type).or_insert(0) += 1;
                }
                NoiseClass::PlatformOwned => {
                    *stats.platform_owned.entry(mention.entity_type).or_insert(0) += 1;
                }
                NoiseClass::FalsePositive => {
                    *stats.mentions.entry(mention.entity_type).or_insert(0) += 1;
                }
            }
        }
    }
    Some(stats)
}

// ---------------------------------------------------------------------------------------------
// 门槛
// ---------------------------------------------------------------------------------------------

/// 有规则类型的合计召回门槛（百分比，★ 待用户定）。
pub(crate) const TOTAL_RECALL_MIN: f64 = 90.0;
/// 单个类型的召回门槛（百分比，只对埋入数 ≥ [`TYPE_PLANTED_MIN`] 的类型）。
pub(crate) const TYPE_RECALL_MIN: f64 = 80.0;
/// 单个类型适用召回门槛的最小埋入数。
pub(crate) const TYPE_PLANTED_MIN: u64 = 50;
/// 合计精确率门槛（百分比）。
pub(crate) const TOTAL_PRECISION_MIN: f64 = 80.0;
/// 噪声集里秘密类型的误报上限（每 10 KB）。
pub(crate) const NOISE_SECRET_MAX: f64 = 0.0;
/// 噪声集里其余类型的误报上限（每 10 KB）。
pub(crate) const NOISE_OTHER_MAX: f64 = 1.0;

/// 噪声集里的秘密类型：误报必须为 0。
pub(crate) const NOISE_SECRET_TYPES: [&str; 6] = [
    "credential",
    "private_key",
    "access_key",
    "connection_string",
    "password_hash",
    "webhook",
];

/// 某类型是否适用召回门槛（有规则且埋入数够）。
pub(crate) fn type_threshold_applies(stats: &TypeStats, has_rules: bool) -> bool {
    has_rules && stats.planted >= TYPE_PLANTED_MIN
}

// ---------------------------------------------------------------------------------------------
// 报告与基线
// ---------------------------------------------------------------------------------------------

/// 评测报告的全部数据。
struct Report {
    /// 语料目录的展示路径（相对工作区根；不在工作区下时只用目录名）。
    pub corpus: String,
    pub files: u64,
    pub documents: u64,
    pub industries: Vec<String>,
    pub no_ocr: bool,
    /// 是否给了 OCR 模型（`--ocr-models`）。
    pub ocr_models: bool,
    /// 是否输出按类型的明细（`--types`）。
    pub types_detail: bool,
    pub aggregate: Aggregate,
    pub types_with_rules: BTreeSet<String>,
    pub enabled_rules: usize,
    pub fingerprint: [u8; 32],
    pub ir_bytes: u64,
    pub parse_time: Duration,
    pub extract_time: Duration,
    pub elapsed: Duration,
    pub images_skipped: u64,
    pub password_required: u64,
    pub unsupported: u64,
    pub archive_limit: u64,
    pub children_truncated: u64,
    pub failures: Vec<String>,
    pub stats: ExtractStats,
    pub noise: Option<NoiseStats>,
    /// 语料上各降噪过滤器压掉的候选数（按过滤器名）。
    pub suppressed_by_filter: Vec<(&'static str, u64)>,
    /// 语料里标为不计分的类型（manifest 的 `unscored_types`）。
    pub unscored_types: BTreeSet<String>,
    /// 阴性集（manifest 没有埋入值的文件）；没有这样的文件时为 `None`。
    pub negative: Option<NegativeStats>,
    /// 有按行标注的文件（manifest 的 `labeled_lines`）的汇总；没有这样的文件时为 `None`。
    pub labeled: Option<LabeledCorpus>,
    /// 按标注类别的召回（manifest 的 `planted[].label`）：（类别, 类型）→ 计数；没给类别时为空。
    pub labels: BTreeMap<(String, String), TypeStats>,
    pub worker_version: String,
}

/// 有按行标注的文件的汇总（报告用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LabeledCorpus {
    pub files: u64,
    pub true_lines: u64,
    pub false_lines: u64,
    pub unknown_lines: u64,
}

impl Report {
    /// 报告的基线形态：只留计数与比率（没有值、没有文件）。
    pub(crate) fn baseline(&self) -> BaselineFile {
        BaselineFile {
            version: BASELINE_VERSION,
            no_ocr: self.no_ocr,
            overall: counts_of(&self.aggregate.all),
            types: self
                .aggregate
                .types
                .iter()
                .map(|(entity_type, stats)| BaselineType {
                    entity_type: entity_type.clone(),
                    counts: counts_of(stats),
                })
                .collect(),
        }
    }

    /// 渲染成 Markdown 报告（只有类型、计数、比率与相对路径）。
    fn describe(&self) -> String {
        let mut out = String::new();
        out.push_str("# 抽取评测（cargo xtask eval-extract）\n\n");
        out.push_str(&format!(
            "- 语料：`{}`；{} 个文件（{} 个行业：{}）\n",
            self.corpus,
            self.files,
            self.industries.len(),
            if self.industries.is_empty() {
                "全部".to_string()
            } else {
                self.industries.join("、")
            }
        ));
        out.push_str(&format!(
            "- OCR：{}\n",
            if self.no_ocr {
                "跳过图片、PDF 不做 OCR（--no-ocr）"
            } else if self.ocr_models {
                "已给模型（--ocr-models），图片与扫描页真的做 OCR"
            } else {
                "没给 --ocr-models：OCR 降级为不可用，图片与扫描页识别不出文字"
            }
        ));
        out.push_str(&format!(
            "- worker：版本 `{}`（本次用的可执行文件由 `--worker` 给出）\n",
            self.worker_version
        ));
        out.push_str(&format!(
            "- 规则：内置包 13 个，启用规则 {} 条，有规则的类型 {} 个；规则集指纹 `{}`\n",
            self.enabled_rules,
            self.types_with_rules.len(),
            hex16(&self.fingerprint)
        ));
        out.push_str(&format!(
            "- 解析：顶层文件 {} 个，抽取的文档（含容器成员）{} 个；需要口令 {}、本切片无解析器 {}、archive_limit {}、跳过图片 {}、子文件超收集上限 {}\n",
            self.files,
            self.documents,
            self.password_required,
            self.unsupported,
            self.archive_limit,
            self.images_skipped,
            self.children_truncated
        ));
        out.push_str(&format!(
            "- 引擎：喂入块 {}、文本 {:.1} MiB；候选 {}（降噪压掉 {}、超长丢弃 {}、无效丢弃 {}、去重 {}）\n",
            self.stats.blocks,
            self.ir_bytes as f64 / (1024.0 * 1024.0),
            self.stats.candidates,
            self.stats.suppressed,
            self.stats.dropped_oversize,
            self.stats.dropped_invalid,
            self.stats.duplicates
        ));
        if !self.suppressed_by_filter.is_empty() {
            let parts: Vec<String> = self
                .suppressed_by_filter
                .iter()
                .map(|(name, count)| format!("{name} {count}"))
                .collect();
            out.push_str(&format!(
                "- 降噪：各过滤器在语料上压掉的候选（{}）；噪声集上的见“噪声集”一节\n",
                parts.join("、")
            ));
        }
        out.push_str(&format!(
            "- 耗时：合计 {:.2} 秒（解析 {:.2} 秒、抽取 {:.2} 秒）；抽取吞吐 {:.1} MiB/s，端到端 {:.1} MiB/s\n",
            self.elapsed.as_secs_f64(),
            self.parse_time.as_secs_f64(),
            self.extract_time.as_secs_f64(),
            mib_per_second(self.ir_bytes, self.extract_time),
            mib_per_second(self.ir_bytes, self.elapsed)
        ));
        if !self.failures.is_empty() {
            out.push_str(&format!(
                "\n解析或抽取失败的 {} 项：\n\n",
                self.failures.len()
            ));
            for failure in self.failures.iter().take(20) {
                out.push_str(&format!("- `{failure}`\n"));
            }
            if self.failures.len() > 20 {
                out.push_str(&format!("- ……其余 {} 项略\n", self.failures.len() - 20));
            }
        }

        out.push_str("\n## 合计\n\n");
        out.push_str(
            "| 范围 | 埋入 | 命中 | 召回 | 提及 | 对得上 | 精确率 | 示例命中 |\n\
             |---|---:|---:|---:|---:|---:|---:|---:|\n",
        );
        for (label, stats) in [
            ("全部类型", &self.aggregate.all),
            ("有规则的类型", &self.aggregate.with_rules),
        ] {
            out.push_str(&format!(
                "| {label} | {} | {} | {} | {} | {} | {} | {} |\n",
                stats.planted,
                stats.hits(),
                rate(stats.recall()),
                stats.mentions,
                stats.matched(),
                rate(stats.precision()),
                stats.example_matched
            ));
        }
        out.push_str(&format!(
            "\n门槛（ADR-0039 D100 第 2 点，★ 待用户定，这里只是建议值；不达标只标注、不让命令失败）：\
             有规则类型的合计召回 ≥ {TOTAL_RECALL_MIN:.0}%：{}；合计精确率 ≥ {TOTAL_PRECISION_MIN:.0}%：{}\n",
            reached(self.aggregate.with_rules.recall(), TOTAL_RECALL_MIN),
            reached(self.aggregate.all.precision(), TOTAL_PRECISION_MIN)
        ));

        out.push_str("\n## 按类型（有规则的类型）\n\n");
        out.push_str(
            "| 类型 | 埋入 | 命中 | 召回 | 提及 | 对得上 | 精确率 | 示例命中 | 门槛 |\n\
             |---|---:|---:|---:|---:|---:|---:|---:|---|\n",
        );
        let mut has_rules: Vec<(&String, &TypeStats)> = self
            .aggregate
            .types
            .iter()
            .filter(|(entity_type, stats)| {
                self.types_with_rules.contains(*entity_type)
                    && (stats.planted > 0 || stats.mentions > 0)
            })
            .collect();
        has_rules.sort_by(|a, b| a.0.cmp(b.0));
        for (entity_type, stats) in &has_rules {
            out.push_str(&format!(
                "| `{entity_type}` | {} | {} | {} | {} | {} | {} | {} | {} |\n",
                stats.planted,
                stats.hits(),
                rate(stats.recall()),
                stats.mentions,
                stats.matched(),
                rate(stats.precision()),
                stats.example_matched,
                if type_threshold_applies(stats, true) {
                    reached(stats.recall(), TYPE_RECALL_MIN)
                } else {
                    "—".to_string()
                }
            ));
        }
        out.push_str(&format!(
            "\n口径：召回 = 同类型提及命中埋入值（原文、去首尾空白或规范值相等；私钥与证书这类“提及是整段”的类型，\
             提及原文包含埋入值也算）；精确率 = 对得上埋入值的提及 ÷ 该类型全部提及\
             （语料里未标注的真实值会拉低它，只作参考）。类型召回门槛只对埋入数 ≥ {TYPE_PLANTED_MIN} 的类型标注。\n"
        ));

        let mut without_rules: Vec<(&String, &TypeStats)> = self
            .aggregate
            .types
            .iter()
            .filter(|(entity_type, stats)| {
                !self.types_with_rules.contains(*entity_type) && stats.planted > 0
            })
            .collect();
        without_rules.sort_by(|a, b| a.0.cmp(b.0));
        if !without_rules.is_empty() {
            out.push_str("\n## 本阶段没有规则的类型\n\n");
            out.push_str(
                "这些类型有埋设值但没有启用的规则，召回为 0 是预期的（8b 补规则），不计入上面的门槛。\n\n\
                 | 类型 | 埋入 | 提及 |\n|---|---:|---:|\n",
            );
            for (entity_type, stats) in &without_rules {
                out.push_str(&format!(
                    "| `{entity_type}` | {} | {} |\n",
                    stats.planted, stats.mentions
                ));
            }
        }

        // 不计分：整类（`unscored_types`）与单个埋入值（`unscored_values`，如不满足 Luhn 的银行卡号）。
        let value_only_unscored: Vec<&String> = self
            .aggregate
            .unscored
            .keys()
            .filter(|entity_type| !self.unscored_types.contains(*entity_type))
            .collect();
        if !self.unscored_types.is_empty() || !value_only_unscored.is_empty() {
            out.push_str("\n## 不计分的类型与埋入值\n\n");
            out.push_str(
                "manifest 的 `unscored_types`（整类）与 `unscored_values`（单个埋入值，如不满足 Luhn 的银行卡号）：\n\
                 命中不算对得上也不算误报，埋入不计入召回的分母。\n\n\
                 | 类型 | 整类不计分 | 埋入（不计分） | 提及（不计分） |\n|---|---|---:|---:|\n",
            );
            for entity_type in &self.unscored_types {
                let stats = self.aggregate.unscored.get(entity_type);
                out.push_str(&format!(
                    "| `{entity_type}` | 是 | {} | {} |\n",
                    stats.map_or(0, |stats| stats.planted),
                    stats.map_or(0, |stats| stats.mentions)
                ));
            }
            for entity_type in &value_only_unscored {
                let stats = &self.aggregate.unscored[*entity_type];
                out.push_str(&format!(
                    "| `{entity_type}` | 否（只计不计分的那些值） | {} | {} |\n",
                    stats.planted, stats.mentions
                ));
            }
        }

        out.push_str("\n## 按行业\n\n");
        out.push_str(
            "| 行业 | 埋入（有规则） | 命中 | 召回（有规则） | 埋入（全部） | 命中（全部） | 召回（全部） | 提及 | 对得上 | 精确率 |\n\
             |---|---:|---:|---:|---:|---:|---:|---:|---:|---:|\n",
        );
        for (industry, stats) in &self.aggregate.industries {
            out.push_str(&format!(
                "| `{industry}` | {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
                stats.with_rules.planted,
                stats.with_rules.hits(),
                rate(stats.with_rules.recall()),
                stats.all.planted,
                stats.all.hits(),
                rate(stats.all.recall()),
                stats.all.mentions,
                stats.all.matched(),
                rate(stats.all.precision())
            ));
        }

        out.push_str("\n## 噪声集\n\n");
        match &self.noise {
            Some(noise) => {
                out.push_str(&format!(
                    "- 目录：`{}`；文件 {} 个，抽取的文档 {} 个，IR 文本 {} 字节；对不上埋入值、也不是示例值或平台自有域名的提及算误报\n",
                    noise.root, noise.files, noise.documents, noise.bytes
                ));
                let mut types: Vec<(&String, &u64)> = noise.mentions.iter().collect();
                types.sort_by(|a, b| a.0.cmp(b.0));
                if types.is_empty() {
                    out.push_str("- 没有提及，误报为 0\n");
                } else {
                    out.push_str(
                        "\n| 类型 | 提及（误报） | 每 10 KB | 门槛 |\n|---|---:|---:|---|\n",
                    );
                    for (entity_type, mentions) in types {
                        let rate = noise.per_10kb(entity_type);
                        let secret = NOISE_SECRET_TYPES.contains(&entity_type.as_str());
                        let limit = if secret {
                            NOISE_SECRET_MAX
                        } else {
                            NOISE_OTHER_MAX
                        };
                        out.push_str(&format!(
                            "| `{entity_type}` | {mentions} | {rate:.2} | {} |\n",
                            if rate <= limit {
                                "达标"
                            } else {
                                "未达标"
                            }
                        ));
                    }
                }
                let examples: u64 = noise.example.values().sum();
                let owned: u64 = noise.platform_owned.values().sum();
                out.push_str(&format!(
                    "- 不算误报的提及：对上埋入值的真值 {} 条；带 example 标记的示例值 {} 条；平台自有域名（scope = platform_owned）{} 条\n",
                    noise.truths, examples, owned
                ));
                if !noise.suppressed_by_filter.is_empty() {
                    let parts: Vec<String> = noise
                        .suppressed_by_filter
                        .iter()
                        .map(|(name, count)| format!("{name} {count}"))
                        .collect();
                    out.push_str(&format!(
                        "- 降噪压掉 {} 个候选（{}）\n",
                        noise.suppressed,
                        parts.join("、")
                    ));
                }
                if examples > 0 {
                    out.push_str("- 带 example 标记的提及（按类型）：");
                    out.push_str(
                        &noise
                            .example
                            .iter()
                            .map(|(entity_type, count)| format!("`{entity_type}` {count}"))
                            .collect::<Vec<_>>()
                            .join("、"),
                    );
                    out.push('\n');
                }
                if owned > 0 {
                    out.push_str("- 平台自有域名的提及（按类型）：");
                    out.push_str(
                        &noise
                            .platform_owned
                            .iter()
                            .map(|(entity_type, count)| format!("`{entity_type}` {count}"))
                            .collect::<Vec<_>>()
                            .join("、"),
                    );
                    out.push('\n');
                }
            }
            None => out.push_str(
                "没有噪声集（`testdata/noise/` 与 `testdata/eval/noise/` 都不存在），跳过误报评测。\n",
            ),
        }

        out.push_str("\n## 阴性集（manifest 没有埋入值的文件）\n\n");
        match &self.negative {
            Some(negative) => {
                out.push_str(&format!(
                    "- 文件 {} 个，IR 文本 {} 字节；这些文件没有期望值，出现的提及都算误报（不计分类型除外）\n",
                    negative.files, negative.bytes
                ));
                let mut types: Vec<(&String, &u64)> = negative.mentions.iter().collect();
                types.sort_by(|a, b| a.0.cmp(b.0));
                if types.is_empty() {
                    out.push_str("- 没有提及，误报为 0\n");
                } else {
                    out.push_str("\n| 类型 | 提及（误报） | 每 10 KB |\n|---|---:|---:|\n");
                    for (entity_type, mentions) in types {
                        out.push_str(&format!(
                            "| `{entity_type}` | {mentions} | {:.2} |\n",
                            negative.per_10kb(entity_type)
                        ));
                    }
                }
            }
            None => out.push_str("没有这样的文件。\n"),
        }

        if let Some(labeled) = &self.labeled {
            self.describe_labeled_lines(&mut out, labeled);
        }
        if !self.labels.is_empty() {
            out.push_str("\n## 按标注类别（manifest 的 `planted[].label`）\n\n");
            out.push_str(
                "给了标注类别的埋入值按（类别, 类型）分别计召回；提及与精确率仍是按类型的，这里不拆。\n\n| 类别 | 类型 | 埋入 | 命中 | 召回 |\n|---|---|---:|---:|---:|\n",
            );
            for ((label, entity_type), stats) in &self.labels {
                out.push_str(&format!(
                    "| `{label}` | `{entity_type}` | {} | {} | {} |\n",
                    stats.planted,
                    stats.hits(),
                    rate(stats.recall())
                ));
            }
        }
        if self.types_detail {
            self.describe_types_detail(&mut out);
        }
        out
    }

    /// 按行标注一节：没对上埋入值的提及按所在的行归类的结果，与两种口径的精确率。
    fn describe_labeled_lines(&self, out: &mut String, labeled: &LabeledCorpus) {
        out.push_str("\n## 按行的标注（manifest 的 `labeled_lines`）\n\n");
        out.push_str(&format!(
            "- 有按行标注的文件 {} 个：已标阳性的行 {}、已标阴性的行 {}、`unknown` 的行 {}；这些文件不进阴性集\n",
            labeled.files, labeled.true_lines, labeled.false_lines, labeled.unknown_lines
        ));
        out.push_str(
            "- 口径：没对上埋入值的提及按它所在的行归类。落在已标阴性的行上是误报；落在已标阳性的行上不算误报、也不算对上（按值口径在精确率的分母里，按行口径算对上）；落在 `unknown` 行与未标注的行上只计数、不进任何比率（未标注的行不保证是阴性）。按行精确率 = 落在阳性行上的提及 ÷ 落在阳性或阴性行上的提及；按值精确率 = 对上埋入值的提及 ÷（对上的 + 落在阴性行上的）。\n",
        );
        let mut types: Vec<(&String, &TypeStats)> = self
            .aggregate
            .types
            .iter()
            .filter(|(_, stats)| {
                stats.on_true_line
                    + stats.on_false_line
                    + stats.on_unknown_line
                    + stats.on_unlabeled_line
                    > 0
            })
            .collect();
        types.sort_by(|a, b| a.0.cmp(b.0));
        if types.is_empty() {
            out.push_str("- 没有没对上的提及\n");
            return;
        }
        out.push_str(
            "\n| 类型 | 对得上 | 落在阳性行（没对上） | 落在阴性行（误报） | 落在 `unknown` 行 | 落在未标注行 | 按行精确率 | 按值精确率 |\n\
             |---|---:|---:|---:|---:|---:|---:|---:|\n",
        );
        for (entity_type, stats) in types {
            let matched = stats.matched();
            let (on_true, on_false) = (stats.on_true_line, stats.on_false_line);
            let by_line = stats.line_precision();
            let by_value = (matched + on_false > 0)
                .then(|| matched as f64 * 100.0 / (matched + on_false) as f64);
            out.push_str(&format!(
                "| `{entity_type}` | {matched} | {on_true} | {on_false} | {} | {} | {} | {} |\n",
                stats.on_unknown_line,
                stats.on_unlabeled_line,
                rate(by_line),
                rate(by_value)
            ));
        }
    }

    /// `--types` 的明细：每个类型的命中与对上方式。
    fn describe_types_detail(&self, out: &mut String) {
        out.push_str("\n## 按类型的明细（--types）\n\n");
        out.push_str(
            "| 类型 | 埋入 | 原值命中 | 去空白命中 | 规范值命中 | 包含命中 | 宽松命中 | 未命中 | 提及 | 原值对得上 | 去空白对得上 | 规范值对得上 | 包含对得上 | 宽松对得上 | 精确率 | 示例提及 |\n\
             |---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|\n",
        );
        let mut types: Vec<(&String, &TypeStats)> = self.aggregate.types.iter().collect();
        types.sort_by(|a, b| a.0.cmp(b.0));
        for (entity_type, stats) in types {
            out.push_str(&format!(
                "| `{entity_type}` | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
                stats.planted,
                stats.hits_raw,
                stats.hits_trimmed,
                stats.hits_normalized,
                stats.hits_contained,
                stats.hits_loose,
                stats.planted.saturating_sub(stats.hits()),
                stats.mentions,
                stats.matched_raw,
                stats.matched_trimmed,
                stats.matched_normalized,
                stats.matched_contained,
                stats.matched_loose,
                rate(stats.precision()),
                stats.example_matched
            ));
        }
    }
}

fn mib_per_second(bytes: u64, elapsed: Duration) -> f64 {
    if elapsed.is_zero() {
        return 0.0;
    }
    bytes as f64 / (1024.0 * 1024.0) / elapsed.as_secs_f64()
}

/// 比率单元格。
fn rate(value: Option<f64>) -> String {
    value.map_or_else(|| "—".to_string(), |value| format!("{value:.1}%"))
}

/// 门槛判定。
fn reached(value: Option<f64>, minimum: f64) -> String {
    match value {
        Some(value) if value >= minimum => "达标".to_string(),
        Some(_) => "未达标".to_string(),
        None => "—".to_string(),
    }
}

fn hex16(digest: &[u8; 32]) -> String {
    digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

// ---------------------------------------------------------------------------------------------
// 基线
// ---------------------------------------------------------------------------------------------

/// 基线文件的格式版本。
pub(crate) const BASELINE_VERSION: u32 = 1;

/// 基线：只有类型、计数与比率（ARC-012 的 CI 回归用）。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BaselineFile {
    pub(crate) version: u32,
    pub(crate) no_ocr: bool,
    pub(crate) overall: BaselineCounts,
    pub(crate) types: Vec<BaselineType>,
}

impl BaselineFile {
    /// 序列化成 JSON 值（JSON 里只有类型、计数与比率）。
    pub(crate) fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "version": self.version,
            "no_ocr": self.no_ocr,
            "overall": counts_json(&self.overall),
            "types": self
                .types
                .iter()
                .map(|entry| {
                    let mut value = counts_json(&entry.counts);
                    value["type"] = serde_json::Value::String(entry.entity_type.clone());
                    value
                })
                .collect::<Vec<_>>(),
        })
    }

    /// 从 JSON 值读回基线；字段缺失或类型不对时报错（错误里只有字段名，没有内容）。
    pub(crate) fn from_json(value: &serde_json::Value) -> Result<Self> {
        let version = value
            .get("version")
            .and_then(serde_json::Value::as_u64)
            .context("基线缺少整数 version")?;
        let no_ocr = value
            .get("no_ocr")
            .and_then(serde_json::Value::as_bool)
            .context("基线缺少布尔 no_ocr")?;
        let overall = counts_from_json(value.get("overall").context("基线缺少 overall")?)?;
        let types = value
            .get("types")
            .and_then(serde_json::Value::as_array)
            .context("基线缺少 types 数组")?
            .iter()
            .map(|entry| {
                Ok(BaselineType {
                    entity_type: entry
                        .get("type")
                        .and_then(serde_json::Value::as_str)
                        .context("基线的一个类型缺少 type")?
                        .to_string(),
                    counts: counts_from_json(entry)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            version: u32::try_from(version).unwrap_or(u32::MAX),
            no_ocr,
            overall,
            types,
        })
    }
}

/// 一个范围（合计或单个类型）的计数与比率。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct BaselineCounts {
    pub(crate) planted: u64,
    pub(crate) hits: u64,
    pub(crate) recall: f64,
    pub(crate) mentions: u64,
    pub(crate) matched: u64,
    pub(crate) precision: f64,
}

/// 基线里的一个类型。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BaselineType {
    pub(crate) entity_type: String,
    pub(crate) counts: BaselineCounts,
}

fn counts_json(counts: &BaselineCounts) -> serde_json::Value {
    serde_json::json!({
        "planted": counts.planted,
        "hits": counts.hits,
        "recall": counts.recall,
        "mentions": counts.mentions,
        "matched": counts.matched,
        "precision": counts.precision,
    })
}

fn counts_from_json(value: &serde_json::Value) -> Result<BaselineCounts> {
    let count = |name: &str| -> Result<u64> {
        value
            .get(name)
            .and_then(serde_json::Value::as_u64)
            .with_context(|| format!("基线缺少整数 {name}"))
    };
    let ratio = |name: &str| -> Result<f64> {
        value
            .get(name)
            .and_then(serde_json::Value::as_f64)
            .with_context(|| format!("基线缺少数值 {name}"))
    };
    Ok(BaselineCounts {
        planted: count("planted")?,
        hits: count("hits")?,
        recall: ratio("recall")?,
        mentions: count("mentions")?,
        matched: count("matched")?,
        precision: ratio("precision")?,
    })
}

fn counts_of(stats: &TypeStats) -> BaselineCounts {
    BaselineCounts {
        planted: stats.planted,
        hits: stats.hits(),
        recall: stats.recall().unwrap_or(0.0),
        mentions: stats.mentions,
        matched: stats.matched(),
        precision: stats.precision().unwrap_or(0.0),
    }
}

/// 合计召回 / 精确率的允许下降（百分点）。
pub(crate) const CHECK_TOTAL_DROP: f64 = 1.0;
/// 类型召回的允许下降（百分点）与适用它的最小埋入数。
pub(crate) const CHECK_TYPE_DROP: f64 = 3.0;
pub(crate) const CHECK_TYPE_PLANTED_MIN: u64 = 30;

/// 基线的比率（按计数重算，序列化里的比率只作记录）。
fn counts_rate(counts: &BaselineCounts) -> (f64, f64) {
    let recall = if counts.planted > 0 {
        counts.hits as f64 * 100.0 / counts.planted as f64
    } else {
        0.0
    };
    let precision = if counts.mentions > 0 {
        counts.matched as f64 * 100.0 / counts.mentions as f64
    } else {
        0.0
    };
    (recall, precision)
}

/// 与基线比较：返回失败原因（不含值）。合计召回或精确率下降超过 1 个百分点，
/// 或基线里埋入数 ≥ 30 的类型召回下降超过 3 个百分点即失败；升高不失败。
pub(crate) fn compare_baseline(baseline: &BaselineFile, current: &BaselineFile) -> Vec<String> {
    let mut failures = Vec::new();
    if baseline.no_ocr != current.no_ocr {
        failures.push(format!(
            "OCR 设置与基线不同（基线 --no-ocr = {}，本次 = {}）",
            baseline.no_ocr, current.no_ocr
        ));
    }
    let (base_recall, base_precision) = counts_rate(&baseline.overall);
    let (now_recall, now_precision) = counts_rate(&current.overall);
    for (name, base, now) in [
        ("合计召回", base_recall, now_recall),
        ("合计精确率", base_precision, now_precision),
    ] {
        if base - now > CHECK_TOTAL_DROP {
            failures.push(format!(
                "{name}从 {base:.1}% 降到 {now:.1}%（下降 {:.1} 个百分点，超过 {CHECK_TOTAL_DROP:.0}）",
                base - now
            ));
        }
    }
    for baseline_type in &baseline.types {
        if baseline_type.counts.planted < CHECK_TYPE_PLANTED_MIN {
            continue;
        }
        let (base, _) = counts_rate(&baseline_type.counts);
        let now = current
            .types
            .iter()
            .find(|current_type| current_type.entity_type == baseline_type.entity_type)
            .map(|current_type| counts_rate(&current_type.counts).0)
            .unwrap_or(0.0);
        if base - now > CHECK_TYPE_DROP {
            failures.push(format!(
                "类型 {} 的召回从 {base:.1}% 降到 {now:.1}%（下降 {:.1} 个百分点，超过 {CHECK_TYPE_DROP:.0}）",
                baseline_type.entity_type,
                base - now
            ));
        }
    }
    failures
}

// ---------------------------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    #[test]
    fn ext_006_annotation_stream_uses_only_existing_files_inside_corpus() {
        let work = LlmWork::new().expect("测试语料目录");
        let root = work.0.canonicalize().expect("规范路径");
        fs::write(root.join("sample.txt"), "虚构样本").expect("测试原件");
        let input = br#"{"path":"sample.txt","planted":[{"type":"credential","value":"fixture"}]}"#;
        let records = annotation_stream(&input[..], &root).expect("读取标注");
        assert_eq!(records.len(), 1);
        assert_eq!(records.values().next().map(|a| a.planted.len()), Some(1));
        let outside = br#"{"path":"../outside.txt","planted":[]}"#;
        assert!(annotation_stream(&outside[..], &root).is_err());
        let args = [
            "--worker",
            "worker",
            "--annotations-stdin",
            "--corpus",
            "corpus",
        ]
        .map(str::to_string);
        assert!(parse(&args).is_err());
    }

    #[test]
    fn ext_006_relaxed_counts_is_opt_in_and_excludes_other_modes() {
        let args = |words: &[&str]| {
            words
                .iter()
                .map(|word| (*word).to_owned())
                .collect::<Vec<_>>()
        };
        let base = args(&["--worker", "worker"]);
        assert!(!parse(&base).expect("默认 L0").relaxed_counts);
        let mut offline = base.clone();
        offline.extend(args(&[
            "--relaxed-counts",
            "--corpus",
            "external",
            "--industry",
            "dev",
            "--types",
        ]));
        let options = parse(&offline).expect("离线模式");
        assert!(options.relaxed_counts && options.no_ocr && options.types_detail);
        assert!(options.llm.is_none());
        assert_eq!(options.corpus, Path::new("external"));
        assert_eq!(options.industries, ["dev"]);
        for extra in [
            &["--check"][..],
            &["--write-baseline"],
            &["--baseline", "base"],
            &["--ocr-models", "models"],
            &["--dump-mentions", "dump"],
            &["--dump-misses", "dump"],
            &["--dump-types", "credential"],
            &["--llm-config", "name"],
            &["--llm-cli", "cli"],
            &["--llm-key-dir", "keys"],
            &["--llm-data-dir", "data"],
            &["--llm-api-key-env", "env_name"],
            &["--llm-limit", "2"],
        ] {
            let mut conflicting = offline.clone();
            conflicting.extend(args(extra));
            assert!(parse(&conflicting).is_err());
        }
        assert!(parse(&args(&["--worker", "--relaxed-counts", "--llm-cli", "cli"])).is_err());
    }

    #[test]
    fn ext_006_relaxed_counts_distinguishes_candidate_load_and_label_union() {
        let annotation = AnnotationForTally {
            industry: "industry-not-in-report",
            expected: vec![
                expected("credential", "STRICT_OVERLAP", None),
                expected("credential", "LAYER_OVERLAP", None),
                expected("credential", "L2_ONLY", Some("CANONICAL_VALUE")),
                expected("credential", "NOT_FOUND", None),
                expected("unknown-not-in-report", "NOT_FOUND", None),
                expected("email", "UNSCORED_TYPE", None),
            ],
            unscored_values: vec![expected("credential", "UNSCORED_VALUE", None)],
            labels: &[],
            lines: None,
        };
        let out = FileEval {
            mentions: vec![mention("credential", "STRICT_OVERLAP", None)],
            failures: vec!["diagnostic-not-in-report".into()],
            ..Default::default()
        };
        let relaxed = RelaxedFile {
            candidates: [
                vec![
                    mention("credential", "STRICT_OVERLAP", None),
                    mention("credential", "LAYER_OVERLAP", None),
                    mention("credential", "LAYER_OVERLAP", None),
                    mention("credential", "UNSCORED_VALUE", None),
                    mention("email", "UNSCORED_TYPE", None),
                ],
                vec![
                    mention("credential", "LAYER_OVERLAP", None),
                    mention("credential", "DIFFERENT_RAW", Some("CANONICAL_VALUE")),
                ],
            ],
            truncated: 1,
            ..Default::default()
        };
        let mut report = RelaxedReport {
            by_type: BTreeMap::from([("credential".into(), CoverageCounts::default())]),
            ..Default::default()
        };
        report.tally(
            &annotation,
            &out,
            &relaxed,
            &BTreeSet::from(["email".into()]),
        );
        let all = &report.all;
        assert_eq!((all.planted, all.strict, all.candidates_only), (5, 1, 3));
        let [l1, l2] = &all.layers;
        assert_eq!(
            (l1.candidates, l1.matched, l1.covered, l1.added),
            (5, 3, 2, 1)
        );
        assert_eq!(
            (l2.candidates, l2.matched, l2.covered, l2.added),
            (2, 2, 2, 1)
        );
        let text = report.describe();
        assert!(text.contains("| 合计 | L2 | 2 | 2 | 2 | 40.0% | 1 | 3 | 60.0% |"));
        assert!(text.contains("| credential | L1 | 4 | 3 | 2 | 50.0% | 1 | 2 | 50.0% |"));
        assert!(text.contains("放宽截断 1"));
        for private in [
            "STRICT_OVERLAP",
            "LAYER_OVERLAP",
            "CANONICAL_VALUE",
            "UNSCORED_VALUE",
            "industry-not-in-report",
            "unknown-not-in-report",
            "diagnostic-not-in-report",
        ] {
            assert!(!text.contains(private));
        }
    }

    #[test]
    fn ext_006_relaxed_counts_feeds_both_builtin_candidate_layers() {
        let builtin = compile_builtin_at_level(Vec::new(), &BTreeSet::new(), RelaxLevel::L2)
            .expect("加载内置规则");
        let blocks = [
            "交接笔记：口令 → Invented!",
            "  Sy8_mkW5aG1vZ0-qN6DfX9P2jR4eCtL3  ",
        ]
        .map(|text| WireBlock {
            kind: BlockKind::Paragraph,
            text: text.into(),
            locator: Default::default(),
            parent: None,
            hidden: None,
            origin: Default::default(),
            confidence: None,
        });
        let [first, second] = blocks;
        let blocks = [(0, first), (1, second)];
        let mut out = RelaxedFile::default();
        collect_relaxed(
            &builtin.ruleset,
            "offline-test".into(),
            &blocks,
            &[],
            &HashMap::new(),
            &mut out,
        );
        assert_eq!([out.candidates[0].len(), out.candidates[1].len()], [1, 1]);
        assert_eq!((out.failed, out.truncated), (0, 0));
    }

    #[test]
    fn llm_006_extract_model_option_is_explicit_and_never_enters_baseline() {
        let args = |words: &[&str]| {
            words
                .iter()
                .map(|word| (*word).to_owned())
                .collect::<Vec<_>>()
        };
        for flag in ["--check", "--write-baseline"] {
            let default =
                parse(&args(&["--worker", "worker", "--no-ocr", flag])).expect("默认入口");
            assert!(default.llm.is_none());
        }
        let mut enabled = args(&[
            "--worker",
            "worker",
            "--llm-config",
            "bench",
            "--llm-cli",
            "cli",
            "--llm-key-dir",
            "keys",
            "--llm-data-dir",
            "data",
            "--llm-limit",
            "5",
        ]);
        let pair = parse(&enabled).expect("成对模式").llm.expect("已开启");
        assert_eq!(pair.limit, Some(5));
        assert_eq!(pair.cli, Path::new("cli"));
        for extra in [
            &["--check"][..],
            &["--write-baseline"],
            &["--baseline", "base"],
            &["--ocr-models", "models"],
            &["--dump-mentions", "dump"],
            &["--dump-misses", "dump"],
            &["--corpus", "other"],
            &["--llm-api-key-env", "--types"],
        ] {
            let mut conflicts = enabled.clone();
            conflicts.extend(args(extra));
            assert!(parse(&conflicts).is_err());
        }
        *enabled.last_mut().expect("限额") = "0".into();
        assert!(parse(&enabled).is_err());
        assert!(parse(&args(&["--worker", "worker", "--llm-cli", "cli"])).is_err());
    }

    // REQ: LLM-006
    #[test]
    fn published_mentions_use_shared_value_and_line_metrics_without_double_counting() {
        // 用产品 JSON 形状读入真实评测入口消费的 DTO，不需要启动模型。
        let row = |id, rule, block, start, end, raw| {
            serde_json::json!({
                "id": id, "document_id": "doc", "type": "department", "block_id": block,
                "span": {"start": start, "end": end}, "raw": raw, "rule": rule,
                "confidence": 0.5, "retired": false
            })
        };
        let rule = row("r1", "pack/rule", "b1", 0, 6, "后勤");
        let normalized = serde_json::json!("研发部");
        let mut good_rule = row("r2", "pack/rule", "b3", 0, 6, "研发");
        good_rule["normalized"] = normalized;
        let page: MentionList = serde_json::from_value(serde_json::json!({
            "masked": false, "items": [rule.clone(), good_rule.clone()]
        }))
        .expect("仅规则快照");
        let after: MentionList = serde_json::from_value(serde_json::json!({
            "masked": false, "items": [rule, good_rule,
                row("m1", "block_extract.entities", "b1", 0, 6, "后勤"),
                row("m2", "block_extract", "b2", 0, 6, "后勤"),
                row("m3", "header_map", "b4", 7, 13, "客服"),
                row("m4", "header_map", "b5", 0, 6, "水务"),
                row("pending", "pack/relaxed", "b1", 6, 12, "其他")]
        }))
        .expect("合并快照");
        let lines = HashMap::from([
            ("b1".into(), BlockLines::of(Some(1), "后勤")),
            ("b2".into(), BlockLines::of(Some(1), "后勤")),
            ("b4".into(), BlockLines::of(Some(1), "你好\n客服")),
            ("b5".into(), BlockLines::of(Some(3), "水务")),
        ]);
        let combined = combine_production_mentions(&page.items, after.items, &lines);
        let rules: Vec<_> = page
            .items
            .into_iter()
            .map(|row| to_scoring_row(row, &lines))
            .collect();
        assert_eq!(combined.len(), 5);
        assert_eq!(combined[3].line, Some(2));
        let rel = "industry/example.txt";
        let annotation = eval_parse::Annotation {
            planted: vec![
                Planted {
                    entity_type: "department".into(),
                    value: "研发部门".into(),
                    normalized: Some("研发部".into()),
                },
                Planted {
                    entity_type: "department".into(),
                    value: "客服".into(),
                    normalized: None,
                },
            ],
            ..Default::default()
        };
        let mut extensions = CorpusExtensions::default();
        extensions.labeled_lines.insert(
            rel.to_owned(),
            LabeledLines {
                false_lines: BTreeSet::from([1]),
                unknown_lines: BTreeSet::from([3]),
                ..Default::default()
            },
        );
        let annotation = AnnotationForTally::new(rel, &annotation, &extensions);
        let mut report = LlmExtractReport::default();
        report.tally(&annotation, &rules, &combined, &extensions.unscored_types);
        report.omit(PairOmission::Unscored("不适用"));
        report.omit(PairOmission::Failed("任务失败"));
        assert_eq!(report.rules.all.mentions, 2);
        assert_eq!(report.combined.all.mentions, 4);
        assert_eq!(report.combined.types["department"].on_unknown_line, 1);
        let text = report.describe();
        assert!(text.contains("成对计分 1 份；失败 1 份；未评分 1 份"));
        assert!(text.contains("| department | 2 | 50.0% | 50.0% | 50.0% | 100.0% | +50.0 |"));
        for raw in ["后勤", "研发", "客服", "水务", rel] {
            assert!(!text.contains(raw));
        }
    }

    #[test]
    fn llm_006_extract_job_failure_is_distinct_from_success_with_no_mentions() {
        use clairmap_contracts::llm_cmd::{LlmJobResult, LlmJobView, LlmPriority, LlmSkip};
        let skipped = |task| LlmSkip {
            advice: None,
            task,
            document_id: Some("doc".into()),
            code: "not_applicable".into(),
            needs_tier: None,
            message: String::new(),
        };
        let mut report = LlmRunReport {
            enqueued: 0,
            skipped: vec![skipped(LlmTask::BlockExtract), skipped(LlmTask::HeaderMap)],
            results: Vec::new(),
            paused: false,
            remaining: 0,
            eta_seconds: None,
            busy: false,
            budget_exhausted: false,
            stopped: None,
        };
        assert!(matches!(
            check_model_jobs(&report, "doc"),
            Err(PairOmission::Unscored(_))
        ));
        report.skipped.remove(0);
        report.enqueued = 1;
        report.results.push(LlmJobResult {
            advice: None,
            job: LlmJobView {
                job_id: "job".into(),
                document_id: "doc".into(),
                task: LlmTask::BlockExtract,
                state: "done".into(),
                priority: LlmPriority::Normal,
                config: "bench".into(),
                chunks_total: 1,
                chunks_done: 1,
                eta_seconds: None,
                error: None,
                gaps: None,
                created_at: String::new(),
            },
            accepted: 0,
            rejected: 0,
            uncertain: 0,
            calls: 1,
            output_tokens: None,
            candidates: Vec::new(),
            comparison: None,
        });
        assert!(check_model_jobs(&report, "doc").is_ok());
        assert!(matches!(
            check_model_jobs(&report, "another"),
            Err(PairOmission::Failed(_))
        ));
        report.results[0].job.state = "failed".into();
        report.results[0].job.error = Some("partial_output".into());
        assert!(matches!(
            check_model_jobs(&report, "doc"),
            Err(PairOmission::Failed(_))
        ));
        report.results.clear();
        report.skipped[0].code = "gate".into();
        assert!(matches!(
            check_model_jobs(&report, "doc"),
            Err(PairOmission::Failed(_))
        ));
    }

    fn expected(entity_type: &str, value: &str, normalized: Option<&str>) -> Expected {
        Expected {
            entity_type: entity_type.to_string(),
            value: value.to_string(),
            normalized: normalized.map(str::to_owned),
            loose: false,
        }
    }

    fn loose(entity_type: &str, line: &str) -> Expected {
        Expected {
            entity_type: entity_type.to_string(),
            value: line.to_string(),
            normalized: None,
            loose: true,
        }
    }

    fn mention(entity_type: &str, raw: &str, normalized: Option<&str>) -> MentionRecord {
        MentionRecord {
            platform_owned: false,
            entity_type: entity_type.to_string(),
            raw: raw.to_string(),
            normalized: normalized.map(str::to_owned),
            example: false,
            rule: String::new(),
            block_id: String::new(),
            start: 0,
            line: None,
            nested: false,
        }
    }

    /// `--dump-mentions`：按类型过滤，标出嵌套提及，带上块种类与片段。
    /// ARC-012：`--ocr-models` 只出报告，不与跳过 OCR、基线比较或重写基线同用。
    #[test]
    fn arc_012_ocr_models_is_parsed_and_excludes_no_ocr_and_baseline_modes() {
        let args = |list: &[&str]| -> Vec<String> { list.iter().map(|s| s.to_string()).collect() };
        let options = parse(&args(&["--worker", "w", "--ocr-models", "models"])).expect("解析");
        assert_eq!(options.ocr_models, Some(PathBuf::from("models")));
        assert!(!options.no_ocr);
        assert_eq!(
            parse(&args(&["--worker", "w"])).expect("解析").ocr_models,
            None
        );
        for extra in ["--no-ocr", "--check", "--write-baseline"] {
            assert!(
                parse(&args(&["--worker", "w", "--ocr-models", "models", extra])).is_err(),
                "--ocr-models 不应与 {extra} 同用"
            );
        }
        assert!(parse(&args(&["--worker", "w", "--ocr-models"])).is_err());
    }

    #[test]
    fn arc_012_diagnostics_use_scored_matches_without_writing_values() {
        let rel = "industry/example.xlsx";
        let annotation = eval_parse::Annotation {
            planted: vec![Planted {
                entity_type: "credential".into(),
                normalized: Some("fixture-secret-normalized".into()),
                value: "fixture-secret-raw".into(),
            }],
            ..Default::default()
        };
        let extensions = CorpusExtensions::default();
        let scoring = AnnotationForTally::new(rel, &annotation, &extensions);
        let wire = WireBlock {
            kind: BlockKind::Comment {
                author: Some("fixture-author".into()),
            },
            text: "fixture-comment".into(),
            locator: clairmap_contracts::ir::Locator::default(),
            parent: None,
            hidden: None,
            origin: Default::default(),
            confidence: None,
        };
        let out = FileEval {
            diagnostic_mentions: Some(
                (0..2)
                    .map(|_| DiagnosticMention {
                        block: Some(0),
                        ..Default::default()
                    })
                    .collect(),
            ),
            debug_blocks: vec![DebugBlock {
                block_id: "b".into(),
                rel: format!("{rel}（容器成员 #1）"),
                kind: String::new(),
                text: wire.text.clone(),
                block_kind: wire.kind.clone(),
                site: Some(diagnostic_site(0, &wire)),
            }],
            mentions: vec![
                mention(
                    "credential",
                    "fixture-different",
                    Some("fixture-secret-normalized"),
                ),
                mention("account", "fixture-unmatched", None),
            ],
            ..Default::default()
        };
        let report = diagnostic_file(
            rel,
            &annotation,
            &scoring,
            &extensions.unscored_types,
            &[Some("F2 fixture-secret-raw".into())],
            &out,
        );
        assert_eq!(report["planted"][0]["where"], "F2 〔值〕");
        assert_eq!(report["planted"][0]["hit"], true);
        assert_eq!(report["mentions"][1]["matched"], false);
        assert_eq!(report["mentions"][1]["site"]["ir"]["kind"], "comment");
        assert!(!report.to_string().contains("fixture-"));
        let args = ["--worker", "w", "--diagnostics", "d", "--corpus", "other"];
        assert!(parse(&args.map(str::to_owned)).is_err());
    }

    #[test]
    fn ext_006_mention_dump_filters_types_and_marks_nested() {
        let blocks = vec![DebugBlock {
            block_id: "blk_00000000000000000000000000000000".to_string(),
            rel: "a/x.txt".to_string(),
            kind: "paragraph".to_string(),
            text: "before 192.0.2.10 after".to_string(),
            block_kind: BlockKind::Paragraph,
            site: None,
        }];
        let mut ip = mention("ip", "192.0.2.10", None);
        ip.rule = "clairmap.network/net.ipv4-doc-example".to_string();
        ip.block_id = blocks[0].block_id.clone();
        let mut nested = mention("credential", "s3cr3t-demo", None);
        nested.rule = "clairmap.network/net.url".to_string();
        nested.nested = true;
        nested.block_id = blocks[0].block_id.clone();
        let mut dump = String::new();
        assert_eq!(
            append_mention_dump(
                &mut dump,
                "a/x.txt",
                &[ip, nested.clone()],
                &blocks,
                &["ip".to_string()],
                None,
            ),
            1
        );
        assert_eq!(
            dump,
            "ip\tclairmap.network/net.ipv4-doc-example\ta/x.txt\tparagraph\tmain\t192.0.2.10\tbefore 192.0.2.10 after\n"
        );
        let mut dump = String::new();
        assert_eq!(
            append_mention_dump(&mut dump, "a/x.txt", &[nested], &blocks, &[], None),
            1,
            "不给类型时写全部类型"
        );
        assert!(dump.contains("\tnested\ts3cr3t-demo\t"));
    }

    /// EXT-008：噪声集的提及分类——对上埋入值的是真值，示例值与平台自有域名不算误报，其余才是误报。
    // REQ: EXT-008
    #[test]
    fn ext_008_noise_mentions_are_classified() {
        let expected = [expected("ip", "192.0.2.53", None)];
        assert_eq!(
            classify_noise_mention(&mention("ip", "192.0.2.53", None), &expected),
            NoiseClass::Truth
        );
        let mut example = mention("domain", "api.example.test", None);
        example.example = true;
        assert_eq!(
            classify_noise_mention(&example, &expected),
            NoiseClass::Example
        );
        let mut owned = mention("url", "https://packages.example.test/x", None);
        owned.platform_owned = true;
        assert_eq!(
            classify_noise_mention(&owned, &expected),
            NoiseClass::PlatformOwned
        );
        assert_eq!(
            classify_noise_mention(&mention("domain", "console.info", None), &expected),
            NoiseClass::FalsePositive
        );
        // 真值优先于示例标记
        let mut truth_example = mention("ip", "192.0.2.53", None);
        truth_example.example = true;
        assert_eq!(
            classify_noise_mention(&truth_example, &expected),
            NoiseClass::Truth
        );
    }

    /// EXT-006：埋入值与提及的三种对上方式（原文、去首尾空白、规范值），并要求同类型。
    // REQ: EXT-006
    #[test]
    fn ext_006_recall_matching_rules() {
        let value = expected("ip", "192.0.2.10", None);
        assert_eq!(
            match_expected(&mention("ip", "192.0.2.10", None), &value),
            Some(MatchKind::Raw)
        );
        assert_eq!(
            match_expected(&mention("ip", "  192.0.2.10\n", None), &value),
            Some(MatchKind::Trimmed)
        );
        assert_eq!(
            match_expected(&mention("domain", "192.0.2.10", None), &value),
            None
        );
        assert_eq!(
            match_expected(&mention("ip", "192.0.2.11", None), &value),
            None
        );

        let service = expected(
            "service",
            "192.0.2.20:8443/tcp",
            Some("192.0.2.20:8443/tcp"),
        );
        assert_eq!(
            match_expected(
                &mention("service", "192.0.2.20 8443", Some("192.0.2.20:8443/tcp")),
                &service
            ),
            Some(MatchKind::Normalized)
        );
        // 规范值只与 manifest 给出的规范值比；manifest 没给时退回原文。
        assert_eq!(
            match_expected(
                &mention("service", "192.0.2.20", Some("x")),
                &expected("service", "192.0.2.20", None)
            ),
            Some(MatchKind::Raw)
        );

        // 一个埋入值被同类型提及命中算召回；提及对上任一埋入值算对得上。
        let planted_values = [
            expected("ip", "192.0.2.10", None),
            expected("ip", "198.51.100.20", None),
        ];
        let mentions = [
            mention("ip", "192.0.2.10", None),
            mention("ip", "203.0.113.30", None),
        ];
        let mut stats = TypeStats::default();
        let aggregate_file =
            |aggregate: &mut Aggregate, expected: &[Expected], mentions: &[MentionRecord]| {
                let types = BTreeSet::from(["ip".to_string()]);
                tally_file(
                    aggregate,
                    "t",
                    expected,
                    &[],
                    mentions,
                    &types,
                    &BTreeSet::new(),
                    &[],
                    None,
                );
            };
        let mut aggregate = Aggregate::default();
        aggregate_file(&mut aggregate, &planted_values, &mentions);
        stats.add(aggregate.types.get("ip").expect("ip"));
        assert_eq!(
            (stats.planted, stats.hits(), stats.mentions, stats.matched()),
            (2, 1, 2, 1)
        );
        assert_eq!(stats.recall(), Some(50.0));
        assert_eq!(stats.precision(), Some(50.0));
        // 没有规则的类型只进“全部类型”口径。
        let mut aggregate = Aggregate::default();
        aggregate_file(
            &mut aggregate,
            &[expected("person", "张三", None)],
            &[mention("person", "张三", None)],
        );
        assert_eq!(aggregate.all.planted, 1);
        assert_eq!(aggregate.all.matched(), 1);
        assert_eq!(aggregate.with_rules.planted, 0);
        assert_eq!(aggregate.with_rules.mentions, 0);
    }

    /// EXT-006：私钥与证书这类“提及是整段”的类型，提及原文包含埋入值（manifest 只记头行）就算命中；
    /// 其它类型不做包含判定，避免短值误命中。
    // REQ: EXT-006
    #[test]
    fn ext_006_whole_segment_types_match_by_containment() {
        let header = expected("private_key", "-----BEGIN RSA PRIVATE KEY-----", None);
        let whole =
            "-----BEGIN RSA PRIVATE KEY-----\nMIIBOgIBAAJBAKj3\n-----END RSA PRIVATE KEY-----";
        assert_eq!(
            match_expected(&mention("private_key", whole, None), &header),
            Some(MatchKind::Contained)
        );
        assert_eq!(
            match_expected(
                &mention(
                    "certificate",
                    "-----BEGIN CERTIFICATE-----\nMIIBszCC\n-----END CERTIFICATE-----",
                    None
                ),
                &expected("certificate", "-----BEGIN CERTIFICATE-----", None)
            ),
            Some(MatchKind::Contained)
        );
        // 其它类型仍是原文 / 去空白 / 规范值三种口径。
        assert_eq!(
            match_expected(
                &mention("credential", "prefix Abc#2026x suffix", None),
                &expected("credential", "Abc#2026x", None)
            ),
            None
        );
        // 原文相等优先于包含，命中方式不变。
        assert_eq!(
            match_expected(
                &mention("private_key", "-----BEGIN RSA PRIVATE KEY-----", None),
                &header
            ),
            Some(MatchKind::Raw)
        );
    }

    /// pubeval：宽松期望按“提及原文是样例行的一部分”判定，单独计数；类型不同或提及太短不算。
    #[test]
    fn pubeval_loose_expectation_matches_line_contains() {
        let line = loose(
            "credential",
            "export AWS_SECRET_ACCESS_KEY=ded7db27a4558eea9bbf0bf36e0e8521618f366c",
        );
        assert_eq!(
            match_expected(
                &mention(
                    "credential",
                    "ded7db27a4558eea9bbf0bf36e0e8521618f366c",
                    None
                ),
                &line
            ),
            Some(MatchKind::Loose)
        );
        // 类型不同不算。
        assert_eq!(
            match_expected(
                &mention(
                    "access_key",
                    "ded7db27a4558eea9bbf0bf36e0e8521618f366c",
                    None
                ),
                &line
            ),
            None
        );
        // 太短的提及不算（几乎必然出现在样例行里，不能当命中）。
        assert_eq!(
            match_expected(&mention("credential", "AWS", None), &line),
            None
        );
    }

    /// pubeval：不计分类型的埋入不进召回分母、提及不算误报，但仍然计数供报告用。
    // REQ: EXT-006
    #[test]
    fn pubeval_unscored_types_are_excluded_from_scoring() {
        let mut aggregate = Aggregate::default();
        let unscored = BTreeSet::from(["address".to_string()]);
        tally_file(
            &mut aggregate,
            "t",
            &[
                expected("address", "北京市朝阳区", None),
                expected("phone", "13800001234", None),
            ],
            &[],
            &[
                mention("address", "北京市朝阳区", None),
                mention("phone", "13800001234", None),
            ],
            &BTreeSet::from(["phone".to_string()]),
            &unscored,
            &[],
            None,
        );
        assert_eq!(aggregate.all.planted, 1);
        assert_eq!(aggregate.all.hits(), 1);
        assert_eq!(aggregate.all.mentions, 1);
        assert_eq!(aggregate.with_rules.planted, 1);
        assert!(!aggregate.types.contains_key("address"));
        assert_eq!(aggregate.unscored["address"].planted, 1);
        assert_eq!(aggregate.unscored["address"].mentions, 1);
    }

    /// pubeval：不计分的埋入值（不满足 Luhn 的银行卡号）不进召回分母，对得上的提及也不算误报。
    #[test]
    fn pubeval_unscored_values_are_excluded_from_scoring() {
        let mut aggregate = Aggregate::default();
        let planted = [
            expected("bank_card", "4111111111111111", None),
            expected("phone", "13800001234", None),
        ];
        let unscored_values = [expected("bank_card", "4111111111111112", None)];
        let mentions = [
            mention("bank_card", "4111111111111111", None),
            // 校验器没拒掉的一条“不满足 Luhn”的值：只因为它对上了不计分的埋入值，不该拉低精确率。
            mention("bank_card", "4111111111111112", None),
            mention("phone", "13800001234", None),
        ];
        tally_file(
            &mut aggregate,
            "t",
            &planted,
            &[],
            &mentions,
            &BTreeSet::from(["phone".to_string(), "bank_card".to_string()]),
            &BTreeSet::new(),
            &unscored_values,
            None,
        );
        assert_eq!(aggregate.all.planted, 2);
        assert_eq!(aggregate.all.hits(), 2);
        assert_eq!(aggregate.all.mentions, 2, "对上不计分埋入值的提及不计入");
        assert_eq!(aggregate.all.matched(), 2);
        assert_eq!(aggregate.unscored["bank_card"].planted, 1);
        assert_eq!(aggregate.unscored["bank_card"].mentions, 1);
    }

    /// pubeval：阴性集按类型给提及数与每 10 KB；不计分类型不算误报。
    // REQ: EXT-008
    #[test]
    fn pubeval_negative_stats_count_mentions_per_10kb() {
        let mut negative = NegativeStats::default();
        let unscored = BTreeSet::from(["address".to_string()]);
        tally_negative(
            &mut negative,
            &[
                mention("ip", "192.0.2.1", None),
                mention("address", "北京市", None),
                mention("ip", "192.0.2.2", None),
            ],
            20_480,
            &unscored,
        );
        assert_eq!(negative.files, 1);
        assert_eq!(negative.bytes, 20_480);
        assert_eq!(negative.mentions.get("ip"), Some(&2));
        assert!(!negative.mentions.contains_key("address"));
        assert_eq!(negative.per_10kb("ip"), 1.0);
        assert_eq!(NegativeStats::default().per_10kb("ip"), 0.0);
    }

    /// pubeval：manifest 的 `unscored_types` 与 `loose` 扩展字段能读出来，其它字段不看。
    // REQ: EXT-006
    #[test]
    fn pubeval_corpus_extensions_parse_manifest_fields() {
        let dir = std::env::temp_dir().join(format!(
            "clairmap-eval-ext-extensions-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("ind")).expect("创建临时目录");
        std::fs::write(
            dir.join("ind/manifest.json"),
            r#"{"files":[{"path":"a.txt","planted":[]}],
                "unscored_types":["address","vehicle_id"],
                "loose":{"positive/x.txt":[{"type":"credential","value":"line with secret"}]},
                "unscored_values":{"batch-0000.txt":[{"type":"bank_card","value":"6222020000000000"},
                                                      {"type":"bank_card","value":""}]}}"#,
        )
        .expect("写 manifest");
        let extensions = load_corpus_extensions(&dir).expect("读取扩展");
        assert!(extensions.unscored_types.contains("address"));
        assert!(extensions.unscored_types.contains("vehicle_id"));
        assert_eq!(
            extensions.loose.get("ind/positive/x.txt").map(Vec::len),
            Some(1)
        );
        assert_eq!(
            extensions.loose["ind/positive/x.txt"][0].entity_type,
            "credential"
        );
        assert_eq!(
            extensions
                .unscored_values
                .get("ind/batch-0000.txt")
                .map(Vec::len),
            Some(1),
            "缺字段的条目跳过"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// pubeval：语料根下有不止一个行业目录时，各目录 manifest 的扩展字段合并在一起，后面的行业不覆盖前面的。
    // REQ: EXT-006
    #[test]
    fn pubeval_corpus_extensions_merge_every_industry() {
        let dir =
            std::env::temp_dir().join(format!("clairmap-eval-ext-two-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for industry in ["first", "second"] {
            std::fs::create_dir_all(dir.join(industry)).expect("创建临时目录");
        }
        std::fs::write(
            dir.join("first/manifest.json"),
            r#"{"files":[{"path":"a.txt","planted":[{"type":"ip","value":"192.0.2.1","label":"LabelA"}]}],
                "loose":{"a.txt":[{"type":"credential","value":"demo-first"}]},
                "unscored_values":{"a.txt":[{"type":"bank_card","value":"demo-card-first"}]},
                "labeled_lines":{"a.txt":{"true":[2],"false":[],"unknown":[]}}}"#,
        )
        .expect("写 manifest");
        std::fs::write(
            dir.join("second/manifest.json"),
            r#"{"files":[{"path":"b.txt","planted":[{"type":"ip","value":"192.0.2.2","label":"LabelB"}]}],
                "loose":{"b.txt":[{"type":"credential","value":"demo-second"}]},
                "unscored_values":{"b.txt":[{"type":"bank_card","value":"demo-card-second"}]},
                "labeled_lines":{"b.txt":{"true":[],"false":[4],"unknown":[]}}}"#,
        )
        .expect("写 manifest");
        let extensions = load_corpus_extensions(&dir).expect("读取扩展");
        assert_eq!(extensions.loose.len(), 2);
        assert!(extensions.loose.contains_key("first/a.txt"));
        assert!(extensions.loose.contains_key("second/b.txt"));
        assert_eq!(extensions.unscored_values.len(), 2);
        assert!(extensions.unscored_values.contains_key("first/a.txt"));
        assert!(extensions.unscored_values.contains_key("second/b.txt"));
        assert_eq!(extensions.labeled_lines.len(), 2);
        assert_eq!(
            extensions.labeled_lines["first/a.txt"].class_of(2),
            LineClass::True
        );
        assert_eq!(
            extensions.labeled_lines["second/b.txt"].class_of(4),
            LineClass::False
        );
        assert_eq!(extensions.labels.len(), 2);
        assert_eq!(
            extensions.labels["first/a.txt"][0].as_deref(),
            Some("LabelA")
        );
        assert_eq!(
            extensions.labels["second/b.txt"][0].as_deref(),
            Some("LabelB")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// pubeval：manifest 的 `labeled_lines`（按行标注）与 `planted[].label`（标注类别）能读出来；空类别、
    /// 不是正整数的行号、三类都没有的文件都跳过。
    // REQ: EXT-006
    #[test]
    fn pubeval_labeled_lines_and_labels_parse_manifest_fields() {
        let dir =
            std::env::temp_dir().join(format!("clairmap-eval-ext-labeled-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("ind")).expect("创建临时目录");
        std::fs::write(
            dir.join("ind/manifest.json"),
            r#"{"files":[
                    {"path":"a.py","planted":[
                        {"type":"credential","value":"demo-secret-1","label":"Password"},
                        {"type":"credential","value":"demo-secret-2"},
                        {"type":"credential","value":"demo-secret-3","label":""},
                        {"type":"credential"}]},
                    {"path":"b.py","planted":[{"type":"credential","value":"demo-secret-4"}]}],
                "labeled_lines":{
                    "a.py":{"true":[1,5],"false":[3,"x",0,-1],"unknown":[7.5,9]},
                    "b.py":{"true":[],"false":[],"unknown":[]},
                    "c.py":{"true":"1"}}}"#,
        )
        .expect("写 manifest");
        let extensions = load_corpus_extensions(&dir).expect("读取扩展");
        let lines = extensions
            .labeled_lines
            .get("ind/a.py")
            .expect("a.py 有按行标注");
        assert_eq!(lines.true_lines, BTreeSet::from([1, 5]));
        assert_eq!(
            lines.false_lines,
            BTreeSet::from([3]),
            "不是正整数的行号跳过"
        );
        assert_eq!(lines.unknown_lines, BTreeSet::from([9]));
        assert_eq!(lines.class_of(5), LineClass::True);
        assert_eq!(lines.class_of(3), LineClass::False);
        assert_eq!(lines.class_of(9), LineClass::Unknown);
        assert_eq!(lines.class_of(4), LineClass::Unlabeled);
        assert!(
            !extensions.labeled_lines.contains_key("ind/b.py"),
            "三类都没有的文件不记"
        );
        assert!(
            !extensions.labeled_lines.contains_key("ind/c.py"),
            "形状不对的条目跳过"
        );
        let labels = extensions.labels.get("ind/a.py").expect("a.py 有标注类别");
        assert_eq!(
            labels.len(),
            3,
            "与 eval_parse 读出的埋入值对齐：缺 value 的条目两边都不算"
        );
        assert_eq!(labels[0].as_deref(), Some("Password"));
        assert_eq!(labels[1], None);
        assert_eq!(labels[2], None, "空类别当作没给");
        assert!(
            !extensions.labels.contains_key("ind/b.py"),
            "全都没给类别的文件不记"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// pubeval：有按行标注的文件里，没对上埋入值的提及按所在的行归类——落在阴性行上的是误报，落在阳性行上的
    /// 进精确率的分母，落在 `unknown` 行与未标注行上的只计数；标注类别各计自己的召回。
    // REQ: EXT-006
    #[test]
    fn pubeval_labeled_lines_classify_unmatched_mentions() {
        let mut aggregate = Aggregate::default();
        let planted = [
            expected("credential", "demo-secret-1", None),
            expected("credential", "demo-secret-2", None),
        ];
        let labels = [Some("Password".to_string()), Some("Key".to_string())];
        let on = |raw: &str, line: Option<u32>| {
            let mut mention = mention("credential", raw, None);
            mention.line = line;
            mention
        };
        let mentions = [
            on("demo-secret-1", Some(1)),
            on("noise-on-false", Some(3)),
            on("noise-on-true", Some(5)),
            on("noise-on-unknown", Some(7)),
            on("noise-on-unlabeled", Some(9)),
            on("noise-without-line", None),
        ];
        let lines = LabeledLines {
            true_lines: BTreeSet::from([1, 5]),
            false_lines: BTreeSet::from([3]),
            unknown_lines: BTreeSet::from([7]),
        };
        tally_file(
            &mut aggregate,
            "t",
            &planted,
            &labels,
            &mentions,
            &BTreeSet::from(["credential".to_string()]),
            &BTreeSet::new(),
            &[],
            Some(&lines),
        );
        let stats = &aggregate.types["credential"];
        assert_eq!(stats.planted, 2);
        assert_eq!(stats.hits(), 1);
        assert_eq!(stats.matched(), 1);
        assert_eq!(stats.on_true_line, 1);
        assert_eq!(stats.on_false_line, 1);
        assert_eq!(stats.on_unknown_line, 1);
        assert_eq!(stats.on_unlabeled_line, 2, "没有行号的提及当作未标注");
        assert_eq!(
            stats.mentions, 3,
            "只有对上的与落在阳性、阴性行上的进精确率的分母"
        );
        assert_eq!(aggregate.all.mentions, 3, "`unknown` 与未标注的不进合计");
        assert_eq!(aggregate.with_rules.mentions, 3);
        assert_eq!(aggregate.industries["t"].all.mentions, 3);
        assert_eq!(stats.precision(), Some(100.0 / 3.0));
        assert_eq!(stats.line_precision(), Some(200.0 / 3.0));
        assert_eq!(
            aggregate.labels[&("Password".to_string(), "credential".to_string())].hits(),
            1
        );
        let key = aggregate.labels[&("Key".to_string(), "credential".to_string())];
        assert_eq!((key.planted, key.hits()), (1, 0));
    }

    /// 没有按行标注的文件照旧：没对上的提及都进 `mentions`，行类别不计。
    // REQ: EXT-006
    #[test]
    fn pubeval_files_without_labeled_lines_are_unchanged() {
        let mut aggregate = Aggregate::default();
        let mut unmatched = mention("credential", "noise-value", None);
        unmatched.line = Some(3);
        tally_file(
            &mut aggregate,
            "t",
            &[expected("credential", "demo-secret-1", None)],
            &[None],
            &[mention("credential", "demo-secret-1", None), unmatched],
            &BTreeSet::from(["credential".to_string()]),
            &BTreeSet::new(),
            &[],
            None,
        );
        let stats = &aggregate.types["credential"];
        assert_eq!(stats.mentions, 2);
        assert_eq!(stats.on_false_line + stats.on_true_line, 0);
        assert_eq!(stats.precision(), Some(50.0));
    }

    /// 块的行号信息：块的起始行加块文本里提及之前的换行数；块不带行号时没有行号。
    // REQ: EXT-006
    #[test]
    fn pubeval_block_lines_map_offsets_to_file_lines() {
        let text = "alpha\nbeta\n汉字\ndelta";
        // “汉字”占 6 个字节：第三个换行在字节 13（含两字节字符之后的偏移仍按字节算）。
        let lines = BlockLines::of(Some(40), text);
        assert_eq!(lines.line_of(0), Some(40));
        assert_eq!(lines.line_of(5), Some(40));
        assert_eq!(lines.line_of(6), Some(41), "换行之后是下一行");
        assert_eq!(lines.line_of(text.len()), Some(43));
        assert_eq!(BlockLines::of(None, text).line_of(0), None);
        assert_eq!(BlockLines::of(Some(1), "").line_of(0), Some(1));
    }

    /// `--dump-mentions` 在有按行标注的语料里带行号与行的类别。
    // REQ: EXT-006
    #[test]
    fn pubeval_mention_dump_marks_labeled_line_class() {
        let blocks = [DebugBlock {
            block_id: String::new(),
            rel: "a/x.py".to_string(),
            kind: "code".to_string(),
            text: "password = demo-secret-1".to_string(),
            block_kind: BlockKind::Code {
                language: Some("python".to_string()),
            },
            site: None,
        }];
        let mut matched = mention("credential", "demo-secret-1", None);
        matched.line = Some(3);
        let mut noise = mention("credential", "demo-secret-2", None);
        noise.line = Some(4);
        let lines = LabeledLines {
            true_lines: BTreeSet::from([3]),
            false_lines: BTreeSet::from([4]),
            unknown_lines: BTreeSet::new(),
        };
        let mut dump = String::new();
        assert_eq!(
            append_mention_dump(
                &mut dump,
                "a/x.py",
                &[matched, noise],
                &blocks,
                &[],
                Some(&lines)
            ),
            2
        );
        assert!(dump.contains("\tmain,line=3,T\tdemo-secret-1\t"));
        assert!(dump.contains("\tmain,line=4,F\tdemo-secret-2\t"));
    }

    fn baseline_counts(planted: u64, hits: u64, mentions: u64, matched: u64) -> BaselineCounts {
        BaselineCounts {
            planted,
            hits,
            recall: if planted > 0 {
                hits as f64 * 100.0 / planted as f64
            } else {
                0.0
            },
            mentions,
            matched,
            precision: if mentions > 0 {
                matched as f64 * 100.0 / mentions as f64
            } else {
                0.0
            },
        }
    }

    fn baseline(overall: BaselineCounts, types: Vec<(&str, BaselineCounts)>) -> BaselineFile {
        BaselineFile {
            version: BASELINE_VERSION,
            no_ocr: true,
            overall,
            types: types
                .into_iter()
                .map(|(entity_type, counts)| BaselineType {
                    entity_type: entity_type.to_string(),
                    counts,
                })
                .collect(),
        }
    }

    /// ARC-012：合计召回或精确率下降超过 1 个百分点、或埋入数 ≥ 30 的类型下降超过 3 个百分点要失败。
    // REQ: ARC-012
    #[test]
    fn arc_012_check_flags_drop_beyond_threshold() {
        // 100 个埋入、90 命中、100 提及、90 对得上
        let base = baseline(
            baseline_counts(100, 90, 100, 90),
            vec![("ip", baseline_counts(40, 36, 50, 45))],
        );
        // 没有下降：通过。
        assert!(compare_baseline(&base, &base).is_empty());
        // 恰好下降 1 个百分点：不失败。
        let one_point = baseline(
            baseline_counts(100, 89, 100, 90),
            vec![("ip", baseline_counts(40, 36, 50, 45))],
        );
        assert!(compare_baseline(&base, &one_point).is_empty());
        // 合计召回下降 1.5 个百分点：失败。
        let recall_drop = baseline(
            baseline_counts(100, 88, 100, 90),
            vec![("ip", baseline_counts(40, 36, 50, 45))],
        );
        let failures = compare_baseline(&base, &recall_drop);
        assert_eq!(failures.len(), 1, "{failures:?}");
        assert!(failures[0].contains("合计召回"), "{failures:?}");
        // 合计精确率下降 2 个百分点（提及里对得上的少了）：失败。
        let precision_drop = baseline(
            baseline_counts(100, 90, 100, 88),
            vec![("ip", baseline_counts(40, 36, 50, 45))],
        );
        let failures = compare_baseline(&base, &precision_drop);
        assert_eq!(failures.len(), 1, "{failures:?}");
        assert!(failures[0].contains("精确率"), "{failures:?}");
        // 类型召回下降 4 个百分点（埋入 40 ≥ 30）：失败。
        let type_drop = baseline(
            baseline_counts(100, 90, 100, 90),
            vec![("ip", baseline_counts(40, 27, 50, 45))],
        );
        let failures = compare_baseline(&base, &type_drop);
        assert!(
            failures.iter().any(|failure| failure.contains("类型 ip")),
            "{failures:?}"
        );
        // 埋入数不足 30 的类型不按类型判（合计同样下降时仍按合计判）。
        let small_type = baseline(
            baseline_counts(100, 90, 100, 90),
            vec![
                ("ip", baseline_counts(40, 36, 50, 45)),
                ("mac", baseline_counts(20, 10, 50, 45)),
            ],
        );
        assert!(compare_baseline(&base, &small_type).is_empty());
        // OCR 设置不同：失败。
        let mut ocr = base.clone();
        ocr.no_ocr = false;
        assert!(!compare_baseline(&base, &ocr).is_empty());
    }

    /// ARC-012：指标升高不失败。
    // REQ: ARC-012
    #[test]
    fn arc_012_check_passes_on_improvement() {
        let base = baseline(
            baseline_counts(100, 80, 100, 70),
            vec![("ip", baseline_counts(40, 30, 50, 35))],
        );
        let better = baseline(
            baseline_counts(100, 95, 100, 92),
            vec![("ip", baseline_counts(40, 39, 50, 49))],
        );
        assert!(
            compare_baseline(&base, &better).is_empty(),
            "{:?}",
            compare_baseline(&base, &better)
        );
        // 类型召回升高、合计不变也不失败。
        let type_better = baseline(
            baseline_counts(100, 80, 100, 70),
            vec![("ip", baseline_counts(40, 40, 50, 50))],
        );
        assert!(compare_baseline(&base, &type_better).is_empty());
    }

    /// EXT-008：噪声集按“每 10 KB 文本的误报数”给，秘密类型门槛 0、其余 1。
    // REQ: EXT-008
    #[test]
    fn ext_008_noise_report_counts_per_10kb() {
        let noise = NoiseStats {
            root: "testdata/noise".to_string(),
            files: 1,
            documents: 1,
            bytes: 20_480,
            mentions: BTreeMap::from([("credential".to_string(), 1), ("domain".to_string(), 3)]),
            truths: 4,
            suppressed: 9,
            suppressed_by_filter: vec![("java_package", 9)],
            ..NoiseStats::default()
        };
        assert_eq!(noise.suppressed_by_filter, vec![("java_package", 9)]);
        assert_eq!(noise.per_10kb("credential"), 0.5);
        assert_eq!(noise.per_10kb("domain"), 1.5);
        assert_eq!(noise.per_10kb("ip"), 0.0);
        assert_eq!(NOISE_SECRET_MAX, 0.0);
        assert!(NOISE_SECRET_TYPES.contains(&"credential"));
        assert!(NOISE_SECRET_TYPES.contains(&"webhook"));
        assert!(!NOISE_SECRET_TYPES.contains(&"domain"));
        // 没有文本时不算除零。
        let empty = NoiseStats::default();
        assert_eq!(empty.per_10kb("ip"), 0.0);
    }

    /// 基线文件只有类型、计数与比率：值不出现。
    // REQ: ARC-012
    #[test]
    fn arc_012_baseline_has_only_types_counts_and_ratios() {
        let mut aggregate = Aggregate::default();
        tally_file(
            &mut aggregate,
            "finance-bank",
            &[expected("credential", "Lc#Core2026", None)],
            &[],
            &[mention("credential", "Lc#Core2026", None)],
            &BTreeSet::from(["credential".to_string()]),
            &BTreeSet::new(),
            &[],
            None,
        );
        let report = Report {
            corpus: "testdata/corpus".to_string(),
            files: 1,
            documents: 1,
            industries: vec!["finance-bank".to_string()],
            no_ocr: true,
            ocr_models: false,
            types_detail: false,
            aggregate,
            types_with_rules: BTreeSet::from(["credential".to_string()]),
            enabled_rules: 1,
            fingerprint: [0; 32],
            ir_bytes: 10,
            parse_time: Duration::ZERO,
            extract_time: Duration::ZERO,
            elapsed: Duration::ZERO,
            images_skipped: 0,
            password_required: 0,
            unsupported: 0,
            archive_limit: 0,
            children_truncated: 0,
            failures: Vec::new(),
            stats: ExtractStats::default(),
            noise: None,
            suppressed_by_filter: Vec::new(),
            unscored_types: BTreeSet::new(),
            negative: None,
            labeled: None,
            labels: BTreeMap::new(),
            worker_version: String::new(),
        };
        let json = serde_json::to_string(&report.baseline().to_json()).expect("序列化");
        assert!(!json.contains("Lc#Core2026"), "基线里不出现值：{json}");
        let value: Value = serde_json::from_str(&json).expect("合法 JSON");
        assert_eq!(value["overall"]["planted"], 1);
        assert_eq!(value["types"][0]["type"], "credential");
        assert_eq!(value["types"][0]["hits"], 1);
        // 读回来与写出去的一致（CI 的 --check 走这条路）。
        let read = BaselineFile::from_json(&value).expect("读回基线");
        assert_eq!(read, report.baseline());
    }
}
