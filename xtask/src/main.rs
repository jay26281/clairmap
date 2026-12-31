//! 开发任务入口：`cargo xtask <命令>`（别名定义在 .cargo/config.toml）。

mod arch;
mod bench;
mod bench_extract;
mod builtin_status;
mod crt_static;
mod eval_extract;
mod eval_findings;
mod eval_llm;
mod eval_parse;
mod gui_ui;
mod licenses;
mod lints;
mod ocr_models;
mod ontology;
mod openssl_perl;
mod reqs;
mod sandbox_matrix;
mod scan;
mod schema;
mod storage_rules;
mod trace;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::LazyLock;

use anyhow::{Context, Result, bail};

const USAGE: &str = "用法：cargo xtask <命令>

  builtin-status [--check]  生成随发行版分发的内置规则摘要，或与完整装配对照
  schema [--check]      生成 schemas/ 下的 JSON Schema；--check 只检查是否与代码一致（ARC-006）
  ontology              本体一致性：docs/specs/ontology.md 的实体类型与关系表同 clairmap-contracts 逐项一致，
                        testdata/tools/fmtkit/conventions.py 的 ALL_ENTITY_TYPES 与 EntityType::ALL 一致（ERS-001、ERS-010）
  reqs                  校验需求文档：编号、验收方式、引用、统计表、ADR 覆盖，以及 docs/acceptance/ 里验收记录的写法
                        （结果只能是 通过、不通过、待验收，编号要在需求清单里，否则报错；ARC-003、ARC-004）
  trace [--out <文件>] [--phase <M0-M4>] [--strict]
                        生成需求—测试追溯矩阵；--strict 时有未覆盖的 P0 需求即失败（ARC-004）；
                        验收记录里有待验收或不通过的行的需求单列一栏，--strict 在 M1 及以后（含不带 --phase）视为未覆盖；
                        验收记录里结果写错、编号不在需求清单里的行让 trace 失败（与 reqs 相同）
  arch                  架构检查：工作区 crate 必须先登记角色（适配层、核心、契约、平台、工具）、适配层依赖、分层规则、
                        核心的 test-support 特性只在开发依赖里启用、模块 store 私有、unsafe 白名单、crate 继承工作区 lints、许可证策略与 [bans] 禁用清单（deny.toml 里的
                        infer、tree_magic_mini、file-format、magic 一项都不能少）、
                        沙箱 worker 不依赖核心、数据库、加密与网络类 crate、核心不依赖解析类 crate（压缩包、XML、PDF、
                        Office、图片、邮件）、[bans] 里的 birdcage、hakoniwa 与四个 libseccomp 绑定一项都不能少、
                        表名前缀与跨模块表引用（R1）、DDL 名称（R2）、rusqlite 与事务控制的位置（R3、R6）、
                        整数主键（R5）、Auditor 实现与命名（R7）、配置里没有审计开关（R8）、
                        导入、随手记与解析模块的非测试代码不直接访问文件系统、不启动子进程，Zone.Identifier 的解析函数
                        在 crates/ 里只有 ingest/file.rs 的一处调用（R11）、encoding_rs 只在 text.rs 且
                        源文件访问层不引用网络类型（R12）、核心的非测试代码没有 std::process::Command（R13）、
                        沙箱启动函数只在核心的 infra/sandbox 里调用、confine 的函数只在 clairmap-worker 里调用（R14）
                        （PLT-001、ARC-005、ARC-009、ARC-010、LOG-003、ADR-0026、ADR-0027、ADR-0028、ADR-0032、ADR-0034）
                        R1 因列名、提示文案误报时，在同一行或上一行写 `xtask-allow(R1): <理由>`（理由必填）；
                        其余规则是安全与存储红线，没有逃生口。详见 xtask/src/storage_rules.rs 的模块文档
  bench-import --files <N> --size-mb <M> [--workers <W>] [--mixed] [--keep] [--json] [--profile release|dev] [--dir <目录>]
                        导入基准：合成 N 个文件共约 M MiB（--mixed 为少量巨大文件加大量小文件），驱动 release 版
                        `clairmap import`，输出文件每秒、MiB 每秒与峰值内存；先导入一遍新内容，再导入一遍重复（NFR-001、NFR-002）。
                        10 万文件的手工验收见 docs/acceptance/M1.md；CI 只跑缩小规模的冒烟
  bench-extract [--mb <N>] [--dict-terms <K>] [--threads 1] [--by-pack] [--by-rule] [--single-doc] [--corpus <目录>]
                        抽取吞吐基准（ADR-0039 D100 第 4 点、D101 第 6 点；EXT-001）：生成合成文本（日志、配置键值、
                        表格、自由文本，按比例埋入虚构值），单线程跑全部内置包加一个 K 词的关键词词典，报 MiB/s、
                        候选数与（--by-pack 时）各包的耗时占比；目标单核 ≥ 10 MiB/s 只标注、不让命令失败；
                        --corpus 改用本机目录里的日志文件（按日志形态切块，每个文件一份文档），输出只有数量与耗时
  bench-risk            风险段热库基准（D184）：合成 2 万份资料，测全量及增量、列表、标记、处置的 p95
                        冒烟规模可经 CLAIRMAP_BENCH_RISK_FILES、CLAIRMAP_BENCH_RISK_ROWS、CLAIRMAP_BENCH_RISK_SAMPLES 调整
  sandbox-matrix [--disposable-runner-i-understand] [--group all|escape|crash|core] [--expect-core-pattern pipe|file]
                        只在一次性运行器上跑的沙箱用例（ADR-0034；规范第 16.2、16.3、16.6 节）：构建带 test-kinds 的 worker，
                        设 CLAIRMAP_DISPOSABLE_RUNNER=1 与 CLAIRMAP_TEST_WORKER_EXE，跑 clairmap-platform 的 test-support（escape）与
                        crash-probe（crash）两组被 #[ignore] 的用例，以及 clairmap-core 里名字含 matrix_ 的降级环境用例（core）。
                        它的用例改机器与用户级设置：没有环境变量 CI、也没有 --disposable-runner-i-understand 时拒绝运行。
                        escape 组要求 CLAIRMAP_TEST_FAT_ROOT 指向已挂好的 FAT 卷（Linux 上须是 vfat 挂载点）；
                        --expect-core-pattern 核对 Linux 的 core_pattern 形态。挂卷、改 core_pattern、改注册表由工作流的
                        root / 管理员步骤做，这里只核对，前置不满足即失败。不在 ci 里运行（CI 里单独的任务）
  eval-parse --worker <路径> [--corpus <目录>] [--out <文件>] [--max-files <N>]
                        解析评测（ADR-0035 D58；PRS-003、PRS-012）：用构建好的 clairmap-worker 逐个解析 testdata/corpus
                        里的文件，按 manifest.json 的标注核对编码与扩展名不符，按格式报成功 / partial / failed /
                        unsupported、块数与编码符合情况
  eval-findings --cli <路径> --worker <路径> [--set samples|corpus|noise|all] [--industry <名>]
                        [--no-ocr] [--check | --write-baseline] [--out <文件>]
                        风险样本、行业语料与噪声评测（ADR-0053 D187，GRF-002）
  eval-extract --worker <路径> [--corpus <目录>] [--industry <名>] [--no-ocr | --ocr-models <目录>] [--types] [--out <文件>]
                        [--check] [--baseline <文件>] [--write-baseline]
                        抽取评测与 CI 回归（ADR-0039 D100；ARC-012、EXT-006、EXT-008）：复用 eval-parse 的语料遍历与
                        解析，用内置规则包抽取，按 manifest.json 的 planted[] 报各类型的召回与精确率、按行业与类型的
                        明细，并给噪声集的误报率；--check 与 testdata/eval/extract-baseline.json 比较，指标下降超过
                        阈值即失败（门槛不达标只在报告里标出）
  eval-llm --config <名称> [--task <任务,…>] [--limit <N>] [--probe] [--server-pid <PID>] [--api-key-env <变量>] [--out <文件>]
                        语义分析的真模型评测（LLM-006；ADR-0041）：照抄本机保存的模型配置到临时环境，把 testdata/llm-eval
                        的虚构样本写进临时项目，逐条 llm run，按任务报准确率、每条耗时与失败数，按档汇总。不在 ci 里运行；
                        不要与 ci 同时跑（内存）
  gui-ui                构建桌面界面的前端（crates/clairmap-gui/ui，ADR-0040）：npm ci（严格按锁文件）、类型检查、单元测试、
                        打包到 ui/dist，随后构建 clairmap-gui 时编进可执行文件。需要 Node.js：npm 的位置取环境变量
                        CLAIRMAP_NPM（指向 npm 可执行文件，Windows 上是 npm.cmd），没设时用 PATH 上的。ci 在 Windows 与
                        macOS 上先跑这一步；Linux 上没有桌面界面，不需要 Node.js。npm 锁文件的许可证与来源检查在 arch 里
  crt-static            仅 Windows：构建登记的产品可执行文件（clairmap.exe、clairmap-worker.exe 与 clairmap-gui.exe），读 PE 导入表与延迟导入表，
                        导入了 C 运行库（vcruntime*、msvcp*、ucrtbase*、api-ms-win-crt-*）即失败；工作区里没登记的
                        可执行文件也报错（ADR-0026 补充：静态链接 C 运行库）。其他平台什么也不做
  checks                只跑秒级检查：fmt 与 schema / ontology / reqs / arch / trace（与 ci 开头的那几步是同一份定义）；
                        只改了文档的变更在 GitHub 工作流里跑它（docs-checks 任务），不构建核心、不跑 clippy 与 test
  ci [--full] [--test-shard k/n] [--timed-test-shards]
                        缺省为 PR 快档，跳过函数名以 slow_ci_ 开头的测试。--full 跑这些测试及额外的 clippy 与 worker 构建组合
                        先检查工具链与 Perl，再跑 checks；Windows 与 macOS 还构建桌面界面前端；然后 clippy、构建两种 worker、
                        eval-extract 与 eval-findings（快档跑样本，全档另跑行业与噪声）、工作区测试（带真实 worker）、Windows C 运行库导入检查与导入基准冒烟
                        两档都跑完整抽取语料与基线；快档的 worker 测试只跑一次（Linux 用 musl，Windows 用 MSVC，均带 test-kinds）
                        --test-shard 按名称拆为 2 到 9 片（5 到 9 片只有 Windows 的分片表），合起来等于不分片；快档共用检查由第一片负责
                        两片时默认沿用旧过滤条件，--timed-test-shards 改用按历史用时分配的表
                        Linux 需安装 musl Rust 目标并用 Zig 0.17 构建 UnRAR（CLAIRMAP_ZIG 或 PATH）；CI 环境下构建带 --locked";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("错误：{error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = workspace_root();
    let Some((command, rest)) = args.split_first() else {
        println!("{USAGE}");
        return Ok(());
    };
    match command.as_str() {
        "schema" => schema::run(&root, has_flag(rest, "--check")),
        "ontology" => ontology::run(&root),
        "reqs" => reqs::run(&root),
        "trace" => trace::run(
            &root,
            &trace::Options {
                out: flag_value(rest, "--out").map(PathBuf::from),
                phase: flag_value(rest, "--phase"),
                strict: has_flag(rest, "--strict"),
            },
        ),
        "arch" => arch::run(&root),
        "bench-import" => bench::run_command(&root, rest),
        "bench-extract" => bench_extract::run_command(&root, rest),
        "bench-risk" if rest.is_empty() => cargo(
            &root,
            &[
                "test",
                "--release",
                "-p",
                "clairmap-core",
                "--lib",
                "slow_ci_nfr_002_grf_008_risk_pipeline_benchmark",
                "--",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ],
        ),
        "crt-static" => crt_static_command(&root),
        "gui-ui" => gui_ui::run(&root),
        "eval-parse" => eval_parse::run_command(&root, rest),
        "eval-extract" => eval_extract::run_command(&root, rest),
        "eval-findings" => eval_findings::run_command(&root, rest),
        "eval-llm" => eval_llm::run_command(&root, rest),
        "sandbox-matrix" => sandbox_matrix::run(&root, rest),
        "builtin-status" => builtin_status::run(&root, rest),
        "checks" => quick_checks(&root),
        "ci" => ci(&root, rest),
        "ci-list-test-args" => ci_list_test_args(rest),
        "help" | "--help" | "-h" => {
            println!("{USAGE}");
            Ok(())
        }
        other => bail!("未知命令：{other}\n\n{USAGE}"),
    }
}

/// 工作区根目录：xtask 位于根目录下一层。
pub(crate) fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask 位于工作区根目录下")
        .to_path_buf()
}

fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|arg| arg == flag)
}

fn flag_value(args: &[String], flag: &str) -> Option<String> {
    let index = args.iter().position(|arg| arg == flag)?;
    args.get(index + 1).cloned()
}

/// 解析 `rustc -vV` 的输出，host 是 `*-windows-gnu` 时返回错误说明。
///
/// Windows 开发与发布只支持 MSVC 工具链（ADR-0026）：clairmap-platform 依赖 windows-sys，
/// GNU 工具链下它需要完整的 MinGW binutils（dlltool、as）才能链接，否则报
/// `error calling dlltool 'dlltool.exe': program not found`。
fn windows_gnu_host_error(rustc_version_verbose: &str) -> Option<String> {
    let host = rustc_version_verbose
        .lines()
        .find_map(|line| line.strip_prefix("host:"))?
        .trim();
    if host.ends_with("-windows-gnu") {
        Some(format!(
            "当前 Rust 工具链的 host 是 {host}：Windows 只支持 MSVC 工具链（ADR-0026）。\
             windows-sys 在 GNU 工具链下需要完整的 MinGW binutils（dlltool、as）才能链接。\
             请安装 Visual Studio Build Tools，并执行 `rustup default stable-x86_64-pc-windows-msvc`"
        ))
    } else {
        None
    }
}

/// 检查本机 Rust 工具链的 host，不是 MSVC 的 Windows 工具链就直接报错。
fn check_host_toolchain() -> Result<()> {
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_string());
    let output = Command::new(&rustc)
        .arg("-vV")
        .output()
        .with_context(|| format!("运行 {rustc} -vV 失败"))?;
    if !output.status.success() {
        bail!("{rustc} -vV 失败");
    }
    match windows_gnu_host_error(&String::from_utf8_lossy(&output.stdout)) {
        Some(message) => bail!("{message}"),
        None => Ok(()),
    }
}

/// 工作区测试按 libtest 名称过滤，片号从 1 开始。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TestShard {
    k: usize,
    n: usize,
    timed: bool,
}

/// 保留既有 1/2、2/2 的分法。非核心测试也按同一过滤器分配。
const SHARD_FILTERS: &[&str] = &[
    "modules::ingest",
    "modules::extract",
    "doctor::tests",
    "modules::project",
    "infra::sandbox",
    "commands::rule_tests",
];
/// Windows 日志显示这些模块累计耗时约 21 个测试线程分钟。快档将它们移到第一片，
/// 抵消第一片移走的导入长测和第二片其余 CLI 端到端测试的耗时。
const WINDOWS_FAST_EXTRA_FILTERS: &[&str] = &["modules::graph", "modules::llm", "modules::parse"];

// filters 保存正向过滤组，最后一片接收余下名称。
static TIMED_SHARD_FILTERS: LazyLock<BTreeMap<String, Vec<Vec<String>>>> = LazyLock::new(|| {
    let mut table: toml::Table =
        toml::from_str(include_str!("../test-shards.toml")).expect("读取按用时分配的测试分片表");
    table
        .remove("filters")
        .expect("分片表应有 filters")
        .try_into()
        .expect("filters 应为按平台分组的名称过滤词")
});

/// 测试函数名的前缀。libtest 把被跳过的测试记为 filtered out。
const SLOW_TEST_PREFIX: &str = "slow_ci_";

impl TestShard {
    /// 缺省不分片，出现分片参数时必须给出有效的片号与总片数。
    fn parse(args: &[String]) -> Result<Option<Self>> {
        const USAGE: &str = "用法：--test-shard k/n，n 为 2 到 9（Linux 最多 6），k 为 1 到 n";
        let timed = has_flag(args, "--timed-test-shards");
        let mut flags = args
            .iter()
            .enumerate()
            .filter(|(_, arg)| *arg == "--test-shard" || arg.starts_with("--test-shard="));
        let Some((index, flag)) = flags.next() else {
            anyhow::ensure!(!timed, "{USAGE}");
            return Ok(None);
        };
        anyhow::ensure!(flag == "--test-shard" && flags.next().is_none(), "{USAGE}");
        let value = args.get(index + 1).context(USAGE)?;
        let (k, n) = value.split_once('/').context(USAGE)?;
        let k = k.parse::<usize>().context(USAGE)?;
        let n = n.parse::<usize>().context(USAGE)?;
        anyhow::ensure!((2..=9).contains(&n) && (1..=n).contains(&k), "{USAGE}");
        Ok(Some(Self { k, n, timed }))
    }

    /// 附加在 `cargo test ... --` 之后的参数。
    fn ensure_supported(self, os: sandbox_matrix::Os) -> Result<()> {
        if os != sandbox_matrix::Os::Windows && self.n > 6 {
            anyhow::bail!("Linux 与其他非 Windows 平台的分片数只能是 2 到 6")
        }
        Ok(())
    }

    fn test_args(self, full: bool, os: sandbox_matrix::Os) -> Vec<String> {
        let groups: Vec<Vec<&str>> = if self.n == 2 && !self.timed {
            let extra = if !full && os == sandbox_matrix::Os::Windows {
                WINDOWS_FAST_EXTRA_FILTERS
            } else {
                &[]
            };
            vec![SHARD_FILTERS.iter().chain(extra).copied().collect()]
        } else {
            let plan = match (self.n, os) {
                (2, _) => "linux_two",
                (_, sandbox_matrix::Os::Windows) => "windows",
                (3, sandbox_matrix::Os::Linux) => "linux_three",
                _ => "linux_full",
            };
            TIMED_SHARD_FILTERS[plan]
                .get(..self.n - 1)
                .expect("这个平台的分片表组数不够分这么多片")
                .iter()
                .map(|group| group.iter().map(String::as_str).collect())
                .collect()
        };

        // 本组正向匹配，并排除前面各组。最后一片只排除前面的组。
        let index = self.k - 1;
        let mut args = Vec::new();
        if let Some(words) = groups.get(index) {
            args.extend(words.iter().map(|word| (*word).to_string()));
        }
        for word in groups[..index].iter().flat_map(|words| words.iter()) {
            args.extend(["--skip".to_string(), (*word).to_string()]);
        }
        args
    }
}

const TEST_FEATURES: &str =
    "clairmap-platform/test-support,clairmap-platform/crash-probe,clairmap-worker/test-kinds";

fn clippy_steps(locked: bool, full: bool) -> Vec<Vec<&'static str>> {
    let mut workspace = vec!["clippy", "--workspace", "--all-targets"];
    if !full {
        workspace.extend(["--features", TEST_FEATURES]);
    }

    // 发布构建的特性集需要单独检查：工作区含测试目标时，CLI 的开发依赖给核心打开了 test-support。
    let release = vec!["clippy", "-p", "clairmap-core", "-p", "clairmap-cli"];
    let mut steps = vec![workspace, release];
    if full {
        steps.push(vec![
            "clippy",
            "-p",
            "clairmap-platform",
            "-p",
            "clairmap-worker",
            "--all-targets",
            "--features",
            TEST_FEATURES,
        ]);
    }
    for args in &mut steps {
        if locked {
            args.push("--locked");
        }
        args.extend(["--", "-D", "warnings"]);
    }
    steps
}

fn workspace_test_args(locked: bool, full: bool, os: sandbox_matrix::Os) -> Vec<String> {
    // 某个测试程序失败后继续跑其他测试程序。
    let mut args = vec!["test", "--workspace", "--no-fail-fast"];
    if locked {
        args.push("--locked");
    }
    if !full && os != sandbox_matrix::Os::Other {
        // 快档在后面单独跑带 test-kinds 的 worker，Linux 直接选产品使用的 musl 目标。
        args.extend(["--exclude", "clairmap-worker"]);
    }
    args.into_iter().map(str::to_string).collect()
}

fn append_test_filters(
    args: &mut Vec<String>,
    full: bool,
    os: sandbox_matrix::Os,
    shard: Option<TestShard>,
) {
    if full && shard.is_none() {
        return;
    }
    args.push("--".to_string());
    if let Some(shard) = shard {
        args.extend(shard.test_args(full, os));
    }
    if !full {
        args.extend(["--skip".to_string(), SLOW_TEST_PREFIX.to_string()]);
    }
}

/// 手动观察用，仅供 observe 的逐名比对脚本读取实际的 Cargo 参数。
fn ci_list_test_args(rest: &[String]) -> Result<()> {
    let full = has_flag(rest, "--full");
    let shard = TestShard::parse(rest)?;
    let os = sandbox_matrix::Os::current();
    if let Some(shard) = shard {
        shard.ensure_supported(os)?;
    }
    let mut workspace = workspace_test_args(true, full, os);
    append_test_filters(&mut workspace, full, os, shard);
    let workers: Vec<_> = if shard.is_none_or(|shard| shard.k == 1) {
        sandbox_matrix::worker_test_steps(os, true, &sandbox_matrix::musl_target(), full)
            .into_iter()
            .map(|mut args| {
                append_test_filters(&mut args, full, os, None);
                args
            })
            .collect()
    } else {
        Vec::new()
    };
    println!(
        "{}",
        serde_json::json!({"workspace": workspace, "workers": workers})
    );
    Ok(())
}

/// 秒级检查：格式、Schema、本体、需求、架构、追溯。`cargo xtask ci` 的开头与 `cargo xtask checks` 都走这里，
/// 两处是同一份定义。只改了文档的变更在 GitHub 工作流里只跑 `checks`（docs-checks 任务）：文档能影响的检查都在这几步里
/// （测试里嵌入文档的 crate 由该任务另外跑它们的测试），不需要构建核心。
fn quick_checks(root: &Path) -> Result<()> {
    cargo(root, &["fmt", "--all", "--", "--check"])?;
    builtin_status::run(root, &["--check".to_owned()])?;
    schema::run(root, true)?;
    ontology::run(root)?;
    reqs::run(root)?;
    arch::run(root)?;
    trace::run(
        root,
        &trace::Options {
            out: Some(root.join("target").join("traceability.md")),
            phase: None,
            strict: false,
        },
    )
}

/// 两档都先做便宜的检查，再 lint、构建两种 worker、跑完整抽取评测与功能测试。
/// 需要改变机器设置的用例由单独的 `cargo xtask sandbox-matrix` 执行。
fn ci(root: &Path, rest: &[String]) -> Result<()> {
    let full = has_flag(rest, "--full");
    let shard = TestShard::parse(rest)?;
    let os = sandbox_matrix::Os::current();
    if let Some(shard) = shard {
        shard.ensure_supported(os)?;
    }
    let first_or_unsharded = shard.is_none_or(|shard| shard.k == 1);
    let shared_checks = first_or_unsharded;
    if full {
        println!("CI 全档：运行含 {SLOW_TEST_PREFIX} 标记的慢测试");
    } else {
        println!("CI 快档：跳过 {SLOW_TEST_PREFIX} 标记的慢测试，libtest 计为 filtered out");
    }
    if !shared_checks {
        println!("CI 分片：clippy、抽取与风险评测及其他共用检查由第一片运行");
    }
    check_host_toolchain()?;
    // openssl-src 需要可用的 perl（Windows：原生 Windows Perl；Linux 与 macOS：完整 perl），
    // 缺了要到编译 OpenSSL 时才报错（ADR-0029 第 5 条）
    openssl_perl::check(root)?;
    if shared_checks {
        quick_checks(root)?;
    }
    // 真模型的 OCR 测试读 CLAIRMAP_OCR_MODELS：设了就先核对模型（ADR-0037 D73）
    ocr_models::check_env()?;
    // 桌面界面的前端（ADR-0040）：Windows 与 macOS 上先安装依赖、类型检查、跑单元测试并打包，后面编进 clairmap-gui 的才是
    // 当前的页面；Linux 上没有桌面界面（clairmap-gui 是空壳），不需要 Node.js
    if shared_checks && gui_ui::required_on_this_platform() {
        gui_ui::run(root)?;
    }
    let locked = std::env::var_os("CI").is_some();
    if shared_checks {
        for args in clippy_steps(locked, full) {
            cargo(root, &args)?;
        }
    }
    // 两份 worker 都复制到不会被下面的 test 覆盖的位置，经环境变量交给核心的测试（规范第 16.4 节）：带 test-kinds 的给起真
    // 进程的用例，生产形态的（不带 test-kinds，Linux 上同样是 musl）给用真解析器跑端到端的用例。
    let mut envs: Vec<(&str, std::ffi::OsString)> = Vec::new();
    let mut prod_worker: Option<PathBuf> = None;
    for (key, worker) in [
        (
            sandbox_matrix::WORKER_ENV,
            sandbox_matrix::build_test_worker(root, os, locked)?,
        ),
        (
            sandbox_matrix::PROD_WORKER_ENV,
            sandbox_matrix::build_production_worker(root, os, locked)?,
        ),
    ] {
        if let Some(worker) = worker {
            if key == sandbox_matrix::PROD_WORKER_ENV {
                prod_worker = Some(worker.clone());
            }
            envs.push((key, worker.into_os_string()));
        }
    }
    // 规则抽取的 CI 回归（ARC-012、ADR-0039 D100 第 3 点）：刚构建的生产形态 worker 跑语料里非 OCR 的部分，
    // 与提交的基线比较；指标下降超过阈值即失败。没有沙箱 worker 的平台（macOS）跳过。
    match &prod_worker {
        Some(worker) => {
            sandbox_matrix::check_production_worker(worker)?;
            let cli = first_or_unsharded
                .then(|| eval_findings::build_cli(root, locked))
                .transpose()?;
            if shared_checks {
                eval_extract::run_ci(root, worker)?;
            }
            if let Some(cli) = cli {
                eval_findings::run_ci(root, &cli, worker, full)?;
            }
        }
        None => println!("本平台没有生产形态的 worker，跳过抽取与风险发现的 CI 回归"),
    }
    let mut test = workspace_test_args(locked, full, os);
    append_test_filters(&mut test, full, os, shard);
    sandbox_matrix::cargo_with_env(root, &test, &envs)?;
    if first_or_unsharded {
        for mut args in
            sandbox_matrix::worker_test_steps(os, locked, &sandbox_matrix::musl_target(), full)
        {
            append_test_filters(&mut args, full, os, None);
            sandbox_matrix::cargo_with_env(root, &args, &envs)?;
        }
    }
    // 产品可执行文件静态链接 C 运行库（ADR-0026 补充）：test 已经构建过，这里多半只是读导入表
    if cfg!(windows) && shared_checks {
        crt_static::check(root, locked)?;
    }
    // 导入基准的冒烟：缩小规模，用刚构建好的调试版，只证明夹具与被测程序能一起跑通（NFR-001、NFR-002）
    if full || (os == sandbox_matrix::Os::Linux && first_or_unsharded) {
        bench::smoke(root)?;
    }
    Ok(())
}

/// `cargo xtask crt-static`：只在 Windows 上检查；其他平台没有 C 运行库 DLL 的问题，说明一句后返回。
fn crt_static_command(root: &Path) -> Result<()> {
    if cfg!(windows) {
        crt_static::check(root, std::env::var_os("CI").is_some())
    } else {
        println!("crt-static 只在 Windows 上检查，本平台跳过");
        Ok(())
    }
}

fn cargo(root: &Path, args: &[&str]) -> Result<()> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    println!("> cargo {}", args.join(" "));
    let status = Command::new(cargo).args(args).current_dir(root).status()?;
    if !status.success() {
        bail!("cargo {} 失败", args.join(" "));
    }
    Ok(())
}

/// 递归收集目录下指定扩展名的文件，跳过 `target`、`node_modules`、`dist` 与隐藏目录；结果按路径排序。
pub(crate) fn collect_files(dir: &Path, extension: &str, out: &mut Vec<PathBuf>) -> Result<()> {
    if !dir.is_dir() {
        return Ok(());
    }
    let mut entries = fs::read_dir(dir)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|entry| entry.path());
    for entry in entries {
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            let name = entry.file_name().to_string_lossy().into_owned();
            // node_modules 与 dist 是桌面界面前端的依赖与产物（crates/clairmap-gui/ui），不是工作区的源码
            if name != "target"
                && name != "node_modules"
                && name != "dist"
                && !name.starts_with('.')
            {
                collect_files(&path, extension, out)?;
            }
        } else if file_type.is_file() && path.extension().is_some_and(|ext| ext == extension) {
            out.push(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{clippy_steps, windows_gnu_host_error, workspace_test_args};

    fn rustc_vv(host: &str) -> String {
        [
            "rustc 1.100.1 (3acc79c0c 2026-11-05)",
            "binary: rustc",
            "commit-hash: 3acc79c0c",
            "commit-date: 2026-11-05",
            &format!("host: {host}"),
            "release: 1.100.1",
            "LLVM version: 22.1.0",
        ]
        .join("\n")
    }

    #[test]
    fn toolchain_windows_gnu_host_is_rejected_with_the_reason() {
        for host in ["x86_64-pc-windows-gnu", "i686-pc-windows-gnu"] {
            let message = windows_gnu_host_error(&rustc_vv(host))
                .unwrap_or_else(|| panic!("{host} 应被拒绝"));
            assert!(
                message.contains(host) && message.contains("MSVC") && message.contains("ADR-0026"),
                "{message}"
            );
            assert!(message.contains("dlltool"), "说明原因：{message}");
        }
    }

    #[test]
    fn toolchain_msvc_and_non_windows_hosts_are_accepted() {
        for host in [
            "x86_64-pc-windows-msvc",
            "aarch64-pc-windows-msvc",
            "x86_64-unknown-linux-gnu",
            "aarch64-apple-darwin",
        ] {
            assert_eq!(windows_gnu_host_error(&rustc_vv(host)), None, "{host}");
        }
        // 看不出 host（输出格式异常）时不拦截，由后续的 cargo 步骤自己报错。
        assert_eq!(windows_gnu_host_error("rustc 1.100.1\n"), None);
    }

    #[test]
    fn arc_010_ci_lints_release_and_test_features_in_both_modes() {
        for locked in [false, true] {
            let fast = clippy_steps(locked, false);
            let full = clippy_steps(locked, true);
            assert_eq!(fast.len(), 2);
            assert_eq!(full.len(), 3);
            assert_eq!(fast[1], full[1]);
            assert!(!fast[1].contains(&"--all-targets"));
            assert!(!fast[1].contains(&"--features"));
            assert!(fast[0].contains(&super::TEST_FEATURES));
            assert!(!full[0].contains(&"--features"));
            assert!(full[2].contains(&super::TEST_FEATURES));
            for step in fast.iter().chain(&full) {
                assert!(step.ends_with(&["--", "-D", "warnings"]));
                assert_eq!(step.contains(&"--locked"), locked);
            }
        }
    }

    #[test]
    fn arc_010_ci_excludes_the_default_worker_suite_in_fast_mode() {
        use super::sandbox_matrix::Os;

        for os in [Os::Linux, Os::Windows, Os::Other] {
            for full in [false, true] {
                let args = workspace_test_args(true, full, os);
                assert!(args.starts_with(&["test".to_string(), "--workspace".to_string()]));
                assert!(args.iter().any(|arg| arg == "--locked"));
                assert!(args.iter().any(|arg| arg == "--no-fail-fast"));
                assert_eq!(
                    args.iter().any(|arg| arg == "--exclude"),
                    !full && os != Os::Other
                );
            }
        }
    }

    #[test]
    fn arc_010_ci_test_shard_arg_is_optional_and_strict() {
        assert_eq!(super::TestShard::parse(&[]).unwrap(), None);
        for value in [
            "0/3", "4/3", "1/0", "a/b", "1/3/4", "1/1", "1/10", "--full", "",
        ] {
            let mut args = vec!["--test-shard".into()];
            if !value.is_empty() {
                args.push(value.into());
            }
            let error = super::TestShard::parse(&args).unwrap_err().to_string();
            assert!(error.contains("--test-shard k/n"), "{args:?}: {error}");
        }
        assert!(super::TestShard::parse(&["--test-shard=0/3".into()]).is_err());
        assert_eq!(
            super::TestShard::parse(&["--test-shard".into(), "1/6".into()])
                .unwrap()
                .unwrap()
                .k,
            1
        );
        assert_eq!(
            super::TestShard::parse(&["--test-shard".into(), "6/6".into()])
                .unwrap()
                .unwrap()
                .k,
            6
        );
        assert!(super::TestShard::parse(&["--test-shard".into(), "1/10".into()]).is_err());
        assert_eq!(
            super::TestShard::parse(&["--test-shard".into(), "9/9".into()])
                .unwrap()
                .unwrap()
                .k,
            9
        );
        assert!(
            super::TestShard::parse(&["--test-shard".into(), "1/7".into()])
                .unwrap()
                .unwrap()
                .ensure_supported(super::sandbox_matrix::Os::Linux)
                .is_err()
        );
        assert!(super::TestShard::parse(&["--timed-test-shards".into()]).is_err());
        assert!(
            super::TestShard::parse(&["--test-shard".into(), "1/2".into(), "--test-shard".into()])
                .is_err()
        );
    }

    fn shard_args(
        k: u8,
        n: u8,
        full: bool,
        os: super::sandbox_matrix::Os,
        timed: bool,
    ) -> Vec<String> {
        let mut flags = vec!["--test-shard".into(), format!("{k}/{n}")];
        if timed {
            flags.push("--timed-test-shards".into());
        }
        let shard = super::TestShard::parse(&flags).unwrap().unwrap();
        let mut args = Vec::new();
        super::append_test_filters(&mut args, full, os, Some(shard));
        args
    }

    #[test]
    fn arc_010_ci_two_shards_keep_the_original_arguments() {
        use super::sandbox_matrix::Os;

        for os in [Os::Linux, Os::Windows] {
            for full in [false, true] {
                let mut words = vec![
                    "modules::ingest",
                    "modules::extract",
                    "doctor::tests",
                    "modules::project",
                    "infra::sandbox",
                    "commands::rule_tests",
                ];
                if !full && os == Os::Windows {
                    words.extend(["modules::graph", "modules::llm", "modules::parse"]);
                }
                let mut first = vec!["--"];
                first.extend(words.iter().copied());
                let mut second = vec!["--"];
                second.extend(words.into_iter().flat_map(|word| ["--skip", word]));
                if !full {
                    first.extend(["--skip", "slow_ci_"]);
                    second.extend(["--skip", "slow_ci_"]);
                }
                assert_eq!(shard_args(1, 2, full, os, false), first);
                assert_eq!(shard_args(2, 2, full, os, false), second);
            }
        }
    }

    #[test]
    fn arc_010_ci_three_linux_shards_use_the_fast_filters() {
        use super::sandbox_matrix::Os;

        let first_words = [
            "modules::ingest",
            "modules::extract",
            "doctor::tests",
            "modules::project",
            "infra::sandbox",
            "commands::rule_tests",
            "modules::llm",
            "modules::parse",
            "modules::search",
            "commands::log_tests::",
        ];
        let second_words = ["modules::rsk", "modules::resolve", "modules::graph"];
        for full in [false, true] {
            let mut first = vec!["--"];
            first.extend(first_words);
            let mut second = vec!["--"];
            second.extend(second_words);
            second.extend(first_words.iter().flat_map(|word| ["--skip", *word]));
            let mut third = vec!["--"];
            third.extend(
                first_words
                    .iter()
                    .chain(second_words.iter())
                    .flat_map(|word| ["--skip", *word]),
            );
            if !full {
                first.extend(["--skip", "slow_ci_"]);
                second.extend(["--skip", "slow_ci_"]);
                third.extend(["--skip", "slow_ci_"]);
            }
            assert_eq!(shard_args(1, 3, full, Os::Linux, true), first);
            assert_eq!(shard_args(2, 3, full, Os::Linux, true), second);
            assert_eq!(shard_args(3, 3, full, Os::Linux, true), third);
        }
    }

    #[test]
    fn arc_010_ci_three_shards_keep_windows_and_other_plans() {
        use super::sandbox_matrix::Os;

        fn expected_timed_args(plan: &str, k: usize, full: bool) -> Vec<String> {
            let groups = super::TIMED_SHARD_FILTERS[plan]
                .get(..2)
                .expect("三片预期表应有两组过滤词");
            let mut args = Vec::new();
            if let Some(words) = groups.get(k - 1) {
                args.extend(words.iter().cloned());
            }
            for word in groups[..k - 1].iter().flatten() {
                args.extend(["--skip".to_string(), word.clone()]);
            }
            if !full {
                args.extend(["--skip".to_string(), "slow_ci_".to_string()]);
            }
            args.insert(0, "--".to_string());
            args
        }

        for full in [false, true] {
            for k in 1..=3 {
                assert_eq!(
                    shard_args(k, 3, full, Os::Windows, true),
                    expected_timed_args("windows", k.into(), full),
                    "Windows 三片不得改用 Linux 表"
                );
                assert_eq!(
                    shard_args(k, 3, full, Os::Other, true),
                    expected_timed_args("linux_full", k.into(), full),
                    "其他系统三片不得改用 Linux 快档表"
                );
            }
        }
    }

    // libtest 正向词之间取并集，命中任意 --skip 就排除。
    fn libtest_selects(args: &[String], name: &str) -> bool {
        let mut args = args.iter().skip(1);
        let mut positives = Vec::new();
        while let Some(arg) = args.next() {
            if arg == "--skip" {
                if name.contains(args.next().unwrap()) {
                    return false;
                }
            } else {
                positives.push(arg);
            }
        }
        positives.is_empty() || positives.into_iter().any(|word| name.contains(word))
    }

    #[test]
    fn arc_010_ci_shards_are_complementary_in_each_mode() {
        use super::sandbox_matrix::Os;

        for os in [Os::Linux, Os::Windows, Os::Other] {
            for full in [false, true] {
                let mut unsharded = Vec::new();
                super::append_test_filters(&mut unsharded, full, os, None);
                for (n, timed) in [
                    (2, false),
                    (2, true),
                    (3, true),
                    (4, true),
                    (5, true),
                    (6, true),
                    (7, true),
                    (8, true),
                    (9, true),
                ] {
                    // Linux 的分片表最多 6 片。
                    if n > 6 && os != Os::Windows {
                        continue;
                    }
                    let shards: Vec<_> =
                        (1..=n).map(|k| shard_args(k, n, full, os, timed)).collect();
                    let words: std::collections::BTreeSet<_> = shards
                        .iter()
                        .flatten()
                        .filter(|arg| !arg.starts_with('-') && arg.as_str() != "slow_ci_")
                        .collect();
                    for left in &words {
                        for right in &words {
                            for prefix in ["", "slow_ci_"] {
                                let name = format!("{left}::{prefix}{right}_test");
                                let count = shards
                                    .iter()
                                    .filter(|args| libtest_selects(args, &name))
                                    .count();
                                assert_eq!(
                                    count,
                                    usize::from(libtest_selects(&unsharded, &name)),
                                    "{os:?} full={full} n={n} {name}",
                                );
                            }
                        }
                    }
                    assert_eq!(
                        shards
                            .iter()
                            .position(|args| libtest_selects(args, "a_new_unmatched_test")),
                        Some(usize::from(n - 1)),
                    );
                    for group in &shards[..usize::from(n - 1)] {
                        assert!(!group[1].starts_with('-'), "{os:?} {group:?}");
                    }
                    if n > 2 {
                        let overlap = format!("{}::{}::a_test", shards[0][1], shards[1][1]);
                        assert!(libtest_selects(&shards[0], &overlap));
                        assert!(!libtest_selects(&shards[1], &overlap));
                    }
                }
            }
        }
    }

    #[test]
    fn arc_010_sandbox_matrix_is_listed_in_help_and_not_part_of_ci() {
        assert!(super::USAGE.contains("sandbox-matrix"));
        assert!(super::USAGE.contains("--disposable-runner-i-understand"));
        // 不进 ci：ci 的慢步骤与崩溃矩阵里都没有它，也不设一次性运行器的环境变量
        for step in clippy_steps(false, true) {
            assert!(!step.contains(&"sandbox-matrix"), "{step:?}");
        }
        let ci = std::fs::read_to_string(super::workspace_root().join("xtask/src/main.rs"))
            .expect("读取 main.rs");
        let body = ci
            .split("fn ci(root: &Path, rest: &[String])")
            .nth(1)
            .and_then(|rest| rest.split("\n}\n").next())
            .expect("找到 fn ci");
        assert!(
            !body.contains("DISPOSABLE"),
            "ci 不得设一次性运行器的环境变量"
        );
        assert!(
            !body.contains("sandbox_matrix::run"),
            "ci 不得调用 sandbox-matrix"
        );
    }

    /// ARC-012：ci 在构建生产形态 worker 之后跑 `eval-extract --check --no-ocr`。
    // REQ: ARC-012
    #[test]
    fn arc_012_ci_runs_eval_extract_check() {
        let root = super::workspace_root();
        let source = std::fs::read_to_string(root.join("xtask/src/main.rs")).expect("读取 main.rs");
        let body = source
            .split("fn ci(root: &Path, rest: &[String])")
            .nth(1)
            .and_then(|rest| rest.split("\n}\n").next())
            .expect("找到 fn ci");
        assert!(
            body.contains("eval_extract::run_ci"),
            "ci 应在构建生产形态 worker 之后跑 eval-extract"
        );
        let extract = std::fs::read_to_string(root.join("xtask/src/eval_extract.rs"))
            .expect("读取 eval_extract.rs");
        assert!(
            extract.contains("\"--check\"") && extract.contains("\"--no-ocr\""),
            "eval-extract 的 CI 步骤应带 --check 与 --no-ocr"
        );
        assert!(super::USAGE.contains("eval-extract"));
    }

    #[test]
    fn arc_012_ci_runs_fast_and_full_findings_after_extraction_on_the_first_shard() {
        let root = super::workspace_root();
        let source = std::fs::read_to_string(root.join("xtask/src/main.rs")).expect("读取 main.rs");
        let body = source
            .split("fn ci(root: &Path, rest: &[String])")
            .nth(1)
            .and_then(|rest| rest.split("\n}\n").next())
            .expect("找到 fn ci");
        let build = body.find(".then(|| eval_findings::build_cli").unwrap();
        let extract = body.find("eval_extract::run_ci").unwrap();
        let findings = body.find("eval_findings::run_ci").unwrap();
        assert!(build < extract && extract < findings);
        assert!(body[findings..].starts_with("eval_findings::run_ci(root, &cli, worker, full)"));
        let evaluator = std::fs::read_to_string(root.join("xtask/src/eval_findings.rs"))
            .expect("读取 eval_findings.rs");
        assert!(evaluator.contains("if full { \"all\" } else { \"samples\" }"));
        assert!(
            body[..build]
                .trim_end()
                .ends_with("let cli = first_or_unsharded")
        );
    }

    #[test]
    fn ci_workflow_runs_the_same_checks_as_cargo_xtask_ci() {
        let root = super::workspace_root();
        let workflow = std::fs::read_to_string(root.join(".github/workflows/ci.yml"))
            .expect("读取 .github/workflows/ci.yml");
        // 逐步写的检查会和 `cargo xtask ci` 各改各的，所以工作流只调用它
        assert!(
            workflow
                .lines()
                .any(|line| line.trim().starts_with("run: cargo xtask ci")),
            "ci.yml 的 test 任务应运行 `cargo xtask ci`"
        );
        // Windows 上 openssl-src 要用原生 Windows Perl（ADR-0029 第 5 条）
        assert!(
            workflow.contains("OPENSSL_SRC_PERL") && workflow.contains("Strawberry"),
            "Windows 任务应把 OPENSSL_SRC_PERL 指向 Strawberry Perl"
        );
        // 依赖审计任务仍在（ARC-010）
        assert!(workflow.contains("cargo-deny"));
        // Linux 的 worker 是静态 musl 程序：ubuntu 上装 musl 目标，否则 `cargo xtask ci` 构建 worker 一步失败
        assert!(workflow.contains("x86_64-unknown-linux-musl"));
        // worker 里的 UnRAR 是 C++，musl 构建由 Zig 编译（ADR-0036 D65 第 4 点；`clairmap-worker` 的 build.rs 读
        // `CLAIRMAP_ZIG`）：两个 Linux 任务（test 的 ubuntu 矩阵与 sandbox-matrix）都先用同一个脚本装它，脚本从
        // ziglang.org 下载、核对 SHA-256、把路径写进 CLAIRMAP_ZIG；版本与哈希和 sandbox_matrix.rs 登记的一致
        let lines: Vec<&str> = workflow.lines().collect();
        let installs: Vec<usize> = lines
            .iter()
            .enumerate()
            .filter(|(_, line)| line.trim() == "run: ./.github/scripts/install-zig.sh")
            .map(|(index, _)| index)
            .collect();
        assert_eq!(
            installs.len(),
            2,
            "ci.yml 的两个 Linux 任务都应运行 install-zig.sh"
        );
        for index in installs {
            assert_eq!(
                (
                    lines[index - 2].trim(),
                    lines[index - 1].trim(),
                    lines[index].trim()
                ),
                (
                    "if: runner.os == 'Linux'",
                    "shell: bash",
                    "run: ./.github/scripts/install-zig.sh"
                ),
                "install-zig.sh 只在 Linux 上跑（Windows 用 MSVC，不需要 Zig）"
            );
        }
        let script = std::fs::read_to_string(root.join(".github/scripts/install-zig.sh"))
            .expect("读取 .github/scripts/install-zig.sh");
        let (release, sha256) = super::sandbox_matrix::ZIG_RELEASE;
        for expected in [
            "https://ziglang.org/download/",
            "sha256sum -c -",
            super::sandbox_matrix::ZIG_ENV,
        ] {
            assert!(script.contains(expected), "install-zig.sh 应含 {expected}");
        }
        assert!(
            script.contains(&format!("version={release}")),
            "install-zig.sh 的版本应是 {release}"
        );
        assert!(
            script.contains(sha256),
            "install-zig.sh 的 SHA-256 与登记的不一致"
        );
        // 本地 OCR 的模型（ADR-0037 D73）：Linux 的 test 任务用 install-ocr-models.sh 准备，路径经 CLAIRMAP_OCR_MODELS
        // 交给真模型的测试；脚本与登记的一致由 ocr_models.rs 的测试核对
        let ocr: Vec<usize> = lines
            .iter()
            .enumerate()
            .filter(|(_, line)| line.trim() == format!("run: ./{}", super::ocr_models::SCRIPT))
            .map(|(index, _)| index)
            .collect();
        assert_eq!(
            ocr.len(),
            1,
            "ci.yml 的 test 任务应运行 install-ocr-models.sh"
        );
        assert_eq!(
            (lines[ocr[0] - 2].trim(), lines[ocr[0] - 1].trim()),
            ("if: runner.os == 'Linux'", "shell: bash"),
            "install-ocr-models.sh 只在 Linux 上跑"
        );
        assert!(
            ocr[0]
                < lines
                    .iter()
                    .position(|line| line.trim().starts_with("run: cargo xtask ci"))
                    .unwrap_or(0),
            "OCR 模型要在 `cargo xtask ci` 之前准备好"
        );
        // 一次性运行器上的两个任务：跑 `cargo xtask sandbox-matrix`，第一次跑通之前不拦合并
        for job in ["sandbox-matrix:", "windows-2022-checks:"] {
            assert!(
                workflow
                    .lines()
                    .any(|line| line.trim_end() == format!("  {job}")),
                "ci.yml 应有任务 {job}"
            );
        }
        assert!(workflow.contains("cargo xtask sandbox-matrix"));
        // 一次性运行器上的任务已计入结果（gate 核对它们）。只有不影响 test 结论的估算步骤可以继续执行。
        let lines: Vec<_> = workflow.lines().collect();
        let estimate_start = lines
            .iter()
            .position(|line| line.trim() == "- name: 快档后的全档分片估算（仅 PR 第一片）")
            .expect("找到分片估算步骤");
        let estimate_end = lines[estimate_start + 1..]
            .iter()
            .position(|line| line.starts_with("      - name:"))
            .map_or(lines.len(), |offset| estimate_start + 1 + offset);
        let estimate_step = lines[estimate_start..estimate_end].join("\n");
        assert!(estimate_step.contains("continue-on-error: true"));
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.trim() == "continue-on-error: true")
                .count(),
            1,
            "只有分片估算步骤可以 continue-on-error"
        );
        assert!(workflow.contains("workflow_dispatch"));
        // 不设置 RUSTFLAGS：它会整体取代 .cargo/config.toml 里 Windows 的 +crt-static（ADR-0026 补充）
        for forbidden in ["RUSTFLAGS:", "RUSTFLAGS="] {
            assert!(
                !workflow.contains(forbidden),
                "ci.yml 不应设置 RUSTFLAGS（{forbidden}）"
            );
        }
    }
}
