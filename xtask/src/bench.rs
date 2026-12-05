//! 导入基准夹具（NFR-001、NFR-002；设计第 12 节、ADR-0032）：
//!
//! ```text
//! cargo xtask bench-import --files <N> --size-mb <M> [--workers <W>] [--mixed] [--keep] [--json]
//!                          [--profile release|dev] [--dir <工作目录>]
//! ```
//!
//! 合成一棵文件树（`N` 个内容互不相同的文件，总共约 `M` MiB；`--mixed` 为少量巨大文件加大量小文件），
//! 驱动 **release 版** `clairmap import`（`--profile dev` 用调试版，只给冒烟用），输出
//! 导入吞吐（文件每秒、MiB 每秒）与子进程的峰值内存（`clairmap_platform::metrics::child_peak_memory`）。
//! 先导入一遍（全部是新内容），再把同一棵树导入一遍（全部是重复），分别计时。
//!
//! 吞吐不是通过门槛，是 NFR-002 目标值的输入（设计第 12 节的提议目标：固态盘、4 核上平均 100 KiB 的小文件
//! 不低于 300 个/秒，大文件连续导入不低于 150 MiB/秒，全部重复的重新导入不低于 2000 个/秒，
//! 10 万文件导入过程中峰值内存不超过 200 MiB）。10 万文件的手工验收在开启 Defender 的机器上跑，
//! 结果记入 docs/acceptance/M1.md；CI 只跑缩小规模的冒烟（[`smoke`]，在 `cargo xtask ci` 的最后一步）。
//!
//! 工作目录里有 `tree/`（资料）、`keys/` 与 `data/`（被测的密钥目录与数据目录）、`tmp/`（子进程的 TEMP），
//! 与本机真实的数据互不相干；结束时删除，`--keep` 保留。生成的内容是伪随机字节：不含任何真实数据。

use std::fs::{self, File};
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

const MIB: u64 = 1024 * 1024;

/// `--files` 的上限：导入的缺省 `import.max_files`（契约里的 `DEFAULT_IMPORT_MAX_FILES`，500 万）。
const MAX_FILES: u64 = clairmap_contracts::config::DEFAULT_IMPORT_MAX_FILES;

/// 每个文件至少这么大：开头 29 字节是文件序号，保证内容互不相同（重复内容会被判重，不进入吞吐的分母）。
const MIN_FILE_BYTES: u64 = 32;

/// `--mixed` 时巨大文件合计占总字节数的百分比。
const MIXED_HUGE_PERCENT: u64 = 60;

/// 每个叶子目录最多放这么多文件（目录太大会让枚举与排序的成本掩盖导入本身）。
const FILES_PER_DIR: u64 = 100;

/// 要测哪个版本的二进制。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    Release,
    Dev,
}

/// `cargo xtask bench-import` 的参数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// 文件个数。
    pub files: u64,
    /// 全部文件的总大小（MiB）。
    pub size_mb: u64,
    /// `import.io_threads`；缺省用程序的默认值。
    pub workers: Option<u32>,
    /// 少量巨大文件加大量小文件。
    pub mixed: bool,
    /// 结束时保留工作目录。
    pub keep: bool,
    /// 以 JSON 输出结果（一行）。
    pub json: bool,
    pub profile: Profile,
    /// 工作目录的上一级；缺省为 `target/bench-import`。
    pub dir: Option<PathBuf>,
}

pub const USAGE: &str =
    "用法：cargo xtask bench-import --files <个数> --size-mb <总大小 MiB> [选项]

  --files <个数>       1 到 5000000（导入缺省的 import.max_files；再多，导入会停在上限并以 PARTIAL 结束）
  --workers <W>        导入的工作线程数（配置 import.io_threads，1 到 32）；缺省用程序的默认值
  --mixed              少量巨大文件加大量小文件（巨大文件合计占总大小的 60%）；缺省所有文件一样大
  --profile <release|dev>  被测的二进制：release（缺省，会先构建）或 dev（调试版，只给冒烟用）
  --keep               结束时保留工作目录（树、密钥目录、数据目录）
  --dir <目录>         工作目录的上一级；缺省 target/bench-import
  --json               结果以一行 JSON 输出

例：cargo xtask bench-import --files 100000 --size-mb 2000
    cargo xtask bench-import --files 100000 --size-mb 2000 --mixed";

fn number_flag(args: &[String], flag: &str) -> Result<Option<u64>> {
    let Some(index) = args.iter().position(|arg| arg == flag) else {
        return Ok(None);
    };
    let text = args
        .get(index + 1)
        .with_context(|| format!("{flag} 后面缺少数值\n\n{USAGE}"))?;
    let value = text
        .parse::<u64>()
        .with_context(|| format!("{flag} 要写非负整数：{text}\n\n{USAGE}"))?;
    Ok(Some(value))
}

/// 解析 `bench-import` 的参数（不含子命令名）。
pub fn parse(args: &[String]) -> Result<Options> {
    const FLAGS_WITH_VALUE: [&str; 5] = ["--files", "--size-mb", "--workers", "--profile", "--dir"];
    const SWITCHES: [&str; 3] = ["--mixed", "--keep", "--json"];
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        if FLAGS_WITH_VALUE.contains(&arg) {
            index += 2;
        } else if SWITCHES.contains(&arg) {
            index += 1;
        } else {
            bail!("未知参数：{arg}\n\n{USAGE}");
        }
    }
    let files =
        number_flag(args, "--files")?.with_context(|| format!("缺少 --files\n\n{USAGE}"))?;
    let size_mb =
        number_flag(args, "--size-mb")?.with_context(|| format!("缺少 --size-mb\n\n{USAGE}"))?;
    // 上限与导入的缺省 `import.max_files` 一致：基准驱动的 `clairmap import` 没有改这个配置，超过它的树会在枚举到
    // 上限时以 PARTIAL（退出码 10）结束，而基准把非零退出当失败，此时树（可能要生成几小时）已经白造了
    if !(1..=MAX_FILES).contains(&files) {
        bail!(
            "--files 应在 1 到 {MAX_FILES} 之间（import.max_files 的缺省值，超过它导入会停在上限）：{files}"
        );
    }
    if size_mb == 0 {
        bail!("--size-mb 应至少为 1");
    }
    let workers = number_flag(args, "--workers")?
        .map(|workers| {
            u32::try_from(workers)
                .ok()
                .filter(|workers| (1..=32).contains(workers))
                .with_context(|| format!("--workers 应在 1 到 32 之间：{workers}"))
        })
        .transpose()?;
    let profile = match flag_text(args, "--profile")?.as_deref() {
        None | Some("release") => Profile::Release,
        Some("dev") => Profile::Dev,
        Some(other) => bail!("--profile 只能是 release 或 dev：{other}"),
    };
    Ok(Options {
        files,
        size_mb,
        workers,
        mixed: args.iter().any(|arg| arg == "--mixed"),
        keep: args.iter().any(|arg| arg == "--keep"),
        json: args.iter().any(|arg| arg == "--json"),
        profile,
        dir: flag_text(args, "--dir")?.map(PathBuf::from),
    })
}

fn flag_text(args: &[String], flag: &str) -> Result<Option<String>> {
    let Some(index) = args.iter().position(|arg| arg == flag) else {
        return Ok(None);
    };
    Ok(Some(
        args.get(index + 1)
            .with_context(|| format!("{flag} 后面缺少取值\n\n{USAGE}"))?
            .clone(),
    ))
}

// ---------------------------------------------------------------------------------------------
// 文件树的规划与生成
// ---------------------------------------------------------------------------------------------

/// 每个文件多大：普通模式一样大，`--mixed` 为少量巨大文件加大量小文件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    files: u64,
    /// 普通（小）文件的大小；多出的余数摊给前面的小文件，每个多 1 字节。
    small: u64,
    small_remainder: u64,
    /// 巨大文件的个数与每个的大小；普通模式为 0 个。
    huge: u64,
    huge_size: u64,
}

impl Plan {
    /// 按文件数与总大小（MiB）规划。每个文件至少 [`MIN_FILE_BYTES`] 字节，所以总大小太小时实际总量会略大于要求。
    pub fn new(files: u64, size_mb: u64, mixed: bool) -> Self {
        let total = size_mb * MIB;
        if !mixed || files == 1 {
            return Self::uniform(files, total);
        }
        let huge = (files / 2000).clamp(1, 20).min(files - 1);
        let huge_size = (total * MIXED_HUGE_PERCENT / 100 / huge).max(MIN_FILE_BYTES);
        let rest = total.saturating_sub(huge_size * huge);
        let small_files = files - huge;
        Self {
            files,
            small: (rest / small_files).max(MIN_FILE_BYTES),
            small_remainder: if rest / small_files >= MIN_FILE_BYTES {
                rest % small_files
            } else {
                0
            },
            huge,
            huge_size,
        }
    }

    fn uniform(files: u64, total: u64) -> Self {
        let each = total / files;
        Self {
            files,
            small: each.max(MIN_FILE_BYTES),
            small_remainder: if each >= MIN_FILE_BYTES {
                total % files
            } else {
                0
            },
            huge: 0,
            huge_size: 0,
        }
    }

    /// 第 `index` 个文件是不是巨大文件：均匀散布在文件序号里，让它们与小文件交错出现。
    fn is_huge(&self, index: u64) -> bool {
        self.huge > 0 && (0..self.huge).any(|slot| slot * self.files / self.huge == index)
    }

    /// 第 `index` 个文件的大小（字节）。
    pub fn size_of(&self, index: u64) -> u64 {
        if self.is_huge(index) {
            return self.huge_size;
        }
        // 小文件的序号：把巨大文件让出去之后的名次，余数摊给名次靠前的
        let rank = index.saturating_sub(
            (0..self.huge)
                .filter(|slot| slot * self.files / self.huge < index)
                .count() as u64,
        );
        self.small + u64::from(rank < self.small_remainder)
    }

    /// 全部文件的总大小（字节）；生成时用实际写入的字节数，这里给测试核对规划。
    #[cfg(test)]
    pub fn total_bytes(&self) -> u64 {
        (0..self.files).map(|index| self.size_of(index)).sum()
    }

    /// 巨大文件的个数。
    pub fn huge_files(&self) -> u64 {
        self.huge
    }
}

/// 第 `index` 个文件相对树根的路径：每个叶子目录至多 [`FILES_PER_DIR`] 个文件。
pub fn relative_path(index: u64) -> PathBuf {
    let leaf = index / FILES_PER_DIR;
    PathBuf::from(format!("d{:04}", leaf / FILES_PER_DIR))
        .join(format!("e{:02}", leaf % FILES_PER_DIR))
        .join(format!("f{index:08}.bin"))
}

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// 第 `index` 个文件的内容（`size` 字节）写进 `out`：开头是文件序号（保证内容互不相同），其后是由序号定的伪随机字节。
/// 同一个序号永远生成同样的字节，不同序号开头就不同。`buffer` 是调用方复用的缓冲。
pub fn write_content(
    out: &mut impl Write,
    index: u64,
    size: u64,
    buffer: &mut Vec<u8>,
) -> Result<()> {
    let header = format!("clairmap-bench-{index:016x}\n");
    let mut remaining = size;
    let head = header.as_bytes();
    let take = (head.len() as u64).min(remaining) as usize;
    out.write_all(&head[..take])?;
    remaining -= take as u64;
    let mut state = index ^ 0xA5A5_A5A5_5A5A_5A5A;
    while remaining > 0 {
        let chunk = remaining.min(MIB) as usize;
        buffer.clear();
        buffer.reserve(chunk + 8);
        while buffer.len() < chunk {
            buffer.extend_from_slice(&splitmix64(&mut state).to_le_bytes());
        }
        buffer.truncate(chunk);
        out.write_all(buffer)?;
        remaining -= chunk as u64;
    }
    Ok(())
}

/// 在 `root` 下生成整棵树，返回实际写入的总字节数。
pub fn generate_tree(root: &Path, plan: &Plan) -> Result<u64> {
    let mut buffer = Vec::new();
    let mut total = 0;
    let mut last_dir = PathBuf::new();
    for index in 0..plan.files {
        let relative = relative_path(index);
        let path = root.join(&relative);
        let dir = path.parent().context("文件有父目录")?.to_path_buf();
        if dir != last_dir {
            fs::create_dir_all(&dir).with_context(|| format!("创建 {} 失败", dir.display()))?;
            last_dir = dir;
        }
        let size = plan.size_of(index);
        let file = File::create(&path).with_context(|| format!("创建 {} 失败", path.display()))?;
        let mut writer = BufWriter::with_capacity(256 * 1024, file);
        write_content(&mut writer, index, size, &mut buffer)?;
        writer.flush()?;
        total += size;
    }
    Ok(total)
}

// ---------------------------------------------------------------------------------------------
// 运行与报告
// ---------------------------------------------------------------------------------------------

/// 一次导入的测量。
#[derive(Debug, Clone, PartialEq)]
pub struct Measurement {
    pub seconds: f64,
    pub imported: u64,
    pub duplicate: u64,
    pub failed: u64,
    pub skipped: u64,
    pub bytes_new: u64,
    pub bytes_dup: u64,
    /// 子进程的峰值内存（字节）；取不到时为空。
    pub peak_memory: Option<u64>,
}

impl Measurement {
    fn files(&self) -> u64 {
        self.imported + self.duplicate
    }

    fn bytes(&self) -> u64 {
        self.bytes_new + self.bytes_dup
    }

    /// 文件每秒。
    pub fn files_per_second(&self) -> f64 {
        self.files() as f64 / self.seconds.max(1e-9)
    }

    /// MiB 每秒。
    pub fn mib_per_second(&self) -> f64 {
        self.bytes() as f64 / MIB as f64 / self.seconds.max(1e-9)
    }

    fn to_json(&self) -> Value {
        json!({
            "seconds": round2(self.seconds),
            "imported": self.imported,
            "duplicate": self.duplicate,
            "failed": self.failed,
            "skipped": self.skipped,
            "bytes": self.bytes(),
            "files_per_second": round2(self.files_per_second()),
            "mib_per_second": round2(self.mib_per_second()),
            "peak_memory_mib": self.peak_memory.map(|bytes| round2(bytes as f64 / MIB as f64)),
        })
    }

    fn describe(&self, label: &str) -> String {
        let memory = self
            .peak_memory
            .map(|bytes| format!("{:.1} MiB", bytes as f64 / MIB as f64))
            .unwrap_or_else(|| "取不到".to_string());
        format!(
            "{label}：{:.1} 秒，{:.0} 个文件/秒，{:.1} MiB/秒，峰值内存 {memory}（新增 {}、重复 {}、失败 {}、跳过 {}）",
            self.seconds,
            self.files_per_second(),
            self.mib_per_second(),
            self.imported,
            self.duplicate,
            self.failed,
            self.skipped
        )
    }
}

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

/// 从 `clairmap import --json` 的输出（信封）里取出计数。
pub fn parse_counts(stdout: &str) -> Result<Measurement> {
    let envelope: Value =
        serde_json::from_str(stdout.trim()).context("导入的输出不是 JSON 信封")?;
    let counts = envelope
        .get("data")
        .and_then(|data| data.get("counts"))
        .context("信封里没有 data.counts")?;
    let count = |key: &str| counts.get(key).and_then(Value::as_u64).unwrap_or(0);
    Ok(Measurement {
        seconds: 0.0,
        imported: count("imported"),
        duplicate: count("duplicate"),
        failed: count("failed"),
        skipped: count("skipped"),
        bytes_new: count("bytes_new"),
        bytes_dup: count("bytes_dup"),
        peak_memory: None,
    })
}

/// 基准的全部结果。
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub options: Options,
    pub total_bytes: u64,
    pub huge_files: u64,
    pub generate_seconds: f64,
    pub first: Measurement,
    pub again: Measurement,
}

impl Report {
    pub fn to_json(&self) -> Value {
        json!({
            "files": self.options.files,
            "size_mib": round2(self.total_bytes as f64 / MIB as f64),
            "mixed": self.options.mixed,
            "huge_files": self.huge_files,
            "workers": self.options.workers,
            "profile": if self.options.profile == Profile::Release { "release" } else { "dev" },
            "first_import": self.first.to_json(),
            "reimport": self.again.to_json(),
        })
    }

    pub fn describe(&self) -> String {
        let shape = if self.options.mixed {
            format!(
                "混合：{} 个巨大文件加 {} 个小文件",
                self.huge_files,
                self.options.files - self.huge_files
            )
        } else {
            "每个文件一样大".to_string()
        };
        let workers = self
            .options
            .workers
            .map_or_else(|| "默认".to_string(), |workers| workers.to_string());
        format!(
            "基准：{} 个文件，共 {:.1} MiB（{shape}），工作线程 {workers}，{}版\n{}\n{}",
            self.options.files,
            self.total_bytes as f64 / MIB as f64,
            if self.options.profile == Profile::Release {
                "release"
            } else {
                "dev"
            },
            self.first.describe("首次导入（全部是新内容）"),
            self.again.describe("再导入一遍（全部是重复）"),
        )
    }
}

/// 被测二进制的路径（`target/<profile>/clairmap`）。
fn binary_path(root: &Path, profile: Profile) -> PathBuf {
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
    let name = if cfg!(windows) {
        "clairmap.exe"
    } else {
        "clairmap"
    };
    target
        .join(if profile == Profile::Release {
            "release"
        } else {
            "debug"
        })
        .join(name)
}

fn build(root: &Path, profile: Profile) -> Result<()> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let mut args = vec!["build", "-p", "clairmap-cli"];
    if profile == Profile::Release {
        args.push("--release");
    }
    if std::env::var_os("CI").is_some() {
        args.push("--locked");
    }
    println!("> cargo {}", args.join(" "));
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

/// 被测环境：工作目录里的密钥目录、数据目录与专设的临时目录。
struct Bench<'a> {
    binary: &'a Path,
    keys: PathBuf,
    data: PathBuf,
    tmp: PathBuf,
}

impl Bench<'_> {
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

    /// 运行一个不计时的命令（init、config set），失败即报错。
    fn run(&self, args: &[&str]) -> Result<()> {
        let output = self.command(args).output().context("启动 clairmap 失败")?;
        if !output.status.success() {
            bail!(
                "clairmap {} 失败（退出码 {:?}）：{}",
                args.join(" "),
                output.status.code(),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        Ok(())
    }

    /// 导入一遍并测量：标准输出写进文件（管道的缓冲只有几 KiB，不读会让子进程在退出前阻塞），
    /// 用 `child_peak_memory` 等它结束并取峰值内存。
    fn import(&self, tree: &Path, scratch: &Path) -> Result<Measurement> {
        let out_path = scratch.join("import-stdout.json");
        let err_path = scratch.join("import-stderr.txt");
        let tree_text = tree.to_str().context("树的路径是合法 Unicode")?;
        let mut command = self.command(&[
            "import",
            tree_text,
            "--recursive",
            "--json",
            "--quiet",
            "--max-items",
            "1",
        ]);
        command
            .stdout(File::create(&out_path)?)
            .stderr(File::create(&err_path)?);
        let started = Instant::now();
        let mut child = command.spawn().context("启动 clairmap import 失败")?;
        let (status, peak) = clairmap_platform::metrics::child_peak_memory(&mut child)
            .context("等待 clairmap import 失败")?;
        let elapsed = started.elapsed();
        let mut stdout = String::new();
        File::open(&out_path)?.read_to_string(&mut stdout)?;
        if !status.success() {
            let stderr = fs::read_to_string(&err_path).unwrap_or_default();
            bail!(
                "clairmap import 失败（退出码 {:?}）：{}{}",
                status.code(),
                stderr,
                stdout
            );
        }
        let mut measurement = parse_counts(&stdout)?;
        measurement.seconds = elapsed.as_secs_f64();
        measurement.peak_memory = peak;
        Ok(measurement)
    }
}

/// 运行基准：构建（release 时）、生成树、导入两遍、清理。
pub fn run(root: &Path, options: &Options) -> Result<Report> {
    let plan = Plan::new(options.files, options.size_mb, options.mixed);
    build(root, options.profile)?;
    let binary = binary_path(root, options.profile);
    if !binary.is_file() {
        bail!("找不到被测的二进制：{}", binary.display());
    }

    let parent = options
        .dir
        .clone()
        .unwrap_or_else(|| root.join("target").join("bench-import"));
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs();
    let work = parent.join(format!("run-{}-{stamp}", std::process::id()));
    let tree = work.join("tree");
    fs::create_dir_all(&tree).with_context(|| format!("创建 {} 失败", tree.display()))?;
    let bench = Bench {
        binary: &binary,
        keys: work.join("keys"),
        data: work.join("data"),
        tmp: work.join("tmp"),
    };
    fs::create_dir_all(&bench.tmp)?;

    let outcome = (|| -> Result<Report> {
        let started = Instant::now();
        let total_bytes = generate_tree(&tree, &plan)?;
        let generate_seconds = started.elapsed().as_secs_f64();
        if !options.json {
            println!(
                "已生成 {} 个文件，{:.1} MiB，用时 {generate_seconds:.1} 秒：{}",
                options.files,
                total_bytes as f64 / MIB as f64,
                tree.display()
            );
        }
        bench.run(&["init", "--quiet"])?;
        if let Some(workers) = options.workers {
            bench.run(&[
                "config",
                "set",
                "import.io_threads",
                &workers.to_string(),
                "--quiet",
            ])?;
        }
        let first = bench.import(&tree, &work)?;
        let again = bench.import(&tree, &work)?;
        Ok(Report {
            options: options.clone(),
            total_bytes,
            huge_files: plan.huge_files(),
            generate_seconds,
            first,
            again,
        })
    })();

    if options.keep {
        println!("工作目录已保留：{}", work.display());
    } else {
        let _ = fs::remove_dir_all(&work);
        // 缺省的上一级目录（target/bench-import）空了就一起清掉；用户用 --dir 指定的目录不动
        if options.dir.is_none() {
            let _ = fs::remove_dir(&parent);
        }
    }
    let report = outcome?;
    // 内容互不相同：第一遍应全部新增，第二遍应全部重复；对不上说明基准本身有问题（或被测程序出了错）
    if report.first.imported != options.files
        || report.first.failed != 0
        || report.first.skipped != 0
    {
        bail!(
            "首次导入的结果与预期不符：应新增 {} 个文件、没有失败与跳过，实际 {}",
            options.files,
            report.first.describe("首次导入")
        );
    }
    if report.again.duplicate != options.files || report.again.failed != 0 {
        bail!(
            "再导入一遍的结果与预期不符：应全部 {} 个文件重复，实际 {}",
            options.files,
            report.again.describe("再导入")
        );
    }
    Ok(report)
}

/// `cargo xtask bench-import` 的入口。
pub fn run_command(root: &Path, args: &[String]) -> Result<()> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    let options = parse(args)?;
    let report = run(root, &options)?;
    if options.json {
        println!("{}", report.to_json());
    } else {
        println!("{}", report.describe());
    }
    Ok(())
}

/// CI 的冒烟：缩小规模（几百个小文件加两个较大的文件）跑一遍调试版，只证明夹具没坏、被测程序能导入并重复判重；
/// 不看吞吐（CI 机器的速度没有意义）。
pub fn smoke(root: &Path) -> Result<()> {
    let options = Options {
        files: 300,
        size_mb: 12,
        workers: Some(2),
        mixed: true,
        keep: false,
        json: false,
        profile: Profile::Dev,
        dir: None,
    };
    let report = run(root, &options)?;
    println!("{}", report.describe());
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn nfr_002_bench_arguments_are_validated() {
        let options = parse(&args(&["--files", "100000", "--size-mb", "2000"])).expect("最小参数");
        assert_eq!(
            options,
            Options {
                files: 100_000,
                size_mb: 2000,
                workers: None,
                mixed: false,
                keep: false,
                json: false,
                profile: Profile::Release,
                dir: None,
            }
        );
        let full = parse(&args(&[
            "--files",
            "10",
            "--size-mb",
            "5",
            "--workers",
            "8",
            "--mixed",
            "--keep",
            "--json",
            "--profile",
            "dev",
            "--dir",
            "x",
        ]))
        .expect("全部参数");
        assert_eq!(full.workers, Some(8));
        assert!(full.mixed && full.keep && full.json);
        assert_eq!(full.profile, Profile::Dev);
        assert_eq!(full.dir, Some(PathBuf::from("x")));

        // --files 的上限是导入缺省的 import.max_files（500 万）：恰好等于它可以，多一个就在开始前被拒绝
        assert_eq!(MAX_FILES, 5_000_000);
        let at_limit = parse(&args(&["--files", "5000000", "--size-mb", "5"])).expect("上限");
        assert_eq!(at_limit.files, 5_000_000);
        let over = parse(&args(&["--files", "5000001", "--size-mb", "5"])).expect_err("超过上限");
        let message = format!("{over:#}");
        assert!(
            message.contains("5000000") && message.contains("import.max_files"),
            "{message}"
        );
        assert!(parse(&args(&["--files", "50000000", "--size-mb", "5"])).is_err());

        for bad in [
            vec!["--size-mb", "5"],
            vec!["--files", "5"],
            vec!["--files", "0", "--size-mb", "5"],
            vec!["--files", "5", "--size-mb", "0"],
            vec!["--files", "x", "--size-mb", "5"],
            vec!["--files", "5", "--size-mb", "5", "--workers", "0"],
            vec!["--files", "5", "--size-mb", "5", "--workers", "33"],
            vec!["--files", "5", "--size-mb", "5", "--profile", "fast"],
            vec!["--files", "5", "--size-mb", "5", "--bogus"],
            vec!["--files", "5", "--size-mb"],
        ] {
            assert!(parse(&args(&bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn nfr_002_plain_plan_spreads_the_total_over_equal_files() {
        let plan = Plan::new(1000, 10, false);
        assert_eq!(plan.huge_files(), 0);
        assert_eq!(plan.total_bytes(), 10 * MIB, "总量精确等于要求");
        let sizes: BTreeSet<u64> = (0..1000).map(|index| plan.size_of(index)).collect();
        assert!(
            sizes.len() <= 2,
            "只有 {sizes:?} 两种大小（余数摊给前面的文件）"
        );
        // 总大小太小时每个文件至少 MIN_FILE_BYTES，总量会略大于要求
        let tiny = Plan::new(1_000_000, 1, false);
        assert_eq!(tiny.size_of(0), MIN_FILE_BYTES);
        assert_eq!(tiny.total_bytes(), 1_000_000 * MIN_FILE_BYTES);
        // 单个文件
        assert_eq!(Plan::new(1, 3, true).total_bytes(), 3 * MIB);
    }

    #[test]
    fn nfr_002_mixed_plan_has_a_few_huge_files_among_many_small_ones() {
        let plan = Plan::new(100_000, 2000, true);
        assert_eq!(
            plan.huge_files(),
            20,
            "每 2000 个文件一个巨大文件，至多 20 个"
        );
        let huge: Vec<u64> = (0..100_000).filter(|&index| plan.is_huge(index)).collect();
        assert_eq!(huge.len(), 20);
        assert!(
            huge.windows(2).all(|pair| pair[1] - pair[0] > 1000),
            "巨大文件均匀散布：{huge:?}"
        );
        let huge_bytes: u64 = huge.iter().map(|&index| plan.size_of(index)).sum();
        let total = plan.total_bytes();
        assert_eq!(total, 2000 * MIB, "总量精确等于要求");
        assert_eq!(
            huge_bytes * 100 / total,
            MIXED_HUGE_PERCENT,
            "巨大文件合计占六成"
        );
        let small = plan.size_of(1);
        assert!(!plan.is_huge(1));
        assert!(
            small < 1024 * 1024 && huge_bytes / 20 > 50 * MIB,
            "小文件 {small} 字节，巨大文件几十 MiB"
        );
        // 小规模：至少一个巨大文件，且不把全部文件都变成巨大文件
        let few = Plan::new(5, 8, true);
        assert_eq!(few.huge_files(), 1);
        assert_eq!(few.total_bytes(), 8 * MIB);
        let two = Plan::new(2, 8, true);
        assert_eq!(two.huge_files(), 1);
    }

    #[test]
    fn nfr_002_paths_are_unique_and_directories_stay_small() {
        let mut dirs: std::collections::BTreeMap<PathBuf, u64> = Default::default();
        let mut seen = BTreeSet::new();
        for index in 0..25_000 {
            let path = relative_path(index);
            assert!(seen.insert(path.clone()), "{path:?} 重复");
            *dirs
                .entry(path.parent().unwrap().to_path_buf())
                .or_default() += 1;
        }
        assert!(dirs.values().all(|&count| count <= FILES_PER_DIR));
        assert_eq!(
            relative_path(123_456),
            PathBuf::from("d0012").join("e34").join("f00123456.bin")
        );
    }

    fn content(index: u64, size: u64) -> Vec<u8> {
        let mut out = Vec::new();
        write_content(&mut out, index, size, &mut Vec::new()).expect("写入内存");
        out
    }

    #[test]
    fn nfr_002_generated_content_has_the_exact_size_and_never_repeats() {
        for size in [32, 33, 100, MIB - 1, MIB, MIB + 7, 3 * MIB + 5] {
            assert_eq!(content(1, size).len() as u64, size, "{size}");
        }
        assert_eq!(content(7, 1000), content(7, 1000), "同一序号生成同样的字节");
        let mut seen = BTreeSet::new();
        for index in 0..2000 {
            assert!(
                seen.insert(content(index, 64)),
                "序号 {index} 与别的文件内容相同"
            );
        }
        // 太小的文件只写得下序号的开头也不会 panic
        assert_eq!(content(3, 5).len(), 5);
    }

    #[test]
    fn nfr_002_generate_tree_writes_every_file_with_its_planned_size() {
        let root =
            std::env::temp_dir().join(format!("clairmap-xtask-bench-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let plan = Plan::new(250, 1, true);
        let written = generate_tree(&root, &plan).expect("生成");
        assert_eq!(written, plan.total_bytes());
        let mut count = 0;
        let mut bytes = 0;
        let mut stack = vec![root.clone()];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir).expect("读目录") {
                let entry = entry.expect("目录项");
                let meta = entry.metadata().expect("元数据");
                if meta.is_dir() {
                    stack.push(entry.path());
                } else {
                    count += 1;
                    bytes += meta.len();
                }
            }
        }
        let _ = fs::remove_dir_all(&root);
        assert_eq!(count, 250);
        assert_eq!(bytes, written);
    }

    #[test]
    fn nfr_002_counts_are_read_from_the_import_envelope() {
        let stdout = r#"{"ok":true,"data":{"batch":{},"counts":{"imported":7,"duplicate":3,"failed":1,"skipped":2,"bytes_new":1048576,"bytes_dup":524288,"files_seen":13},"items":[],"page":{"limit":1,"offset":0,"total":13}}}"#;
        let mut measurement = parse_counts(stdout).expect("解析");
        assert_eq!(
            (
                measurement.imported,
                measurement.duplicate,
                measurement.failed,
                measurement.skipped
            ),
            (7, 3, 1, 2)
        );
        measurement.seconds = 2.0;
        assert_eq!(measurement.files(), 10);
        assert!((measurement.files_per_second() - 5.0).abs() < 1e-9);
        assert!((measurement.mib_per_second() - 0.75).abs() < 1e-9);
        assert!(parse_counts("not json").is_err());
        assert!(parse_counts(r#"{"ok":false}"#).is_err());
        measurement.peak_memory = Some(150 * MIB);
        let text = measurement.describe("首次导入");
        assert!(
            text.contains("150.0 MiB") && text.contains("5 个文件/秒"),
            "{text}"
        );
        assert_eq!(measurement.to_json()["peak_memory_mib"], 150.0);
        measurement.peak_memory = None;
        assert!(measurement.describe("x").contains("取不到"));
        assert!(measurement.to_json()["peak_memory_mib"].is_null());
    }

    #[test]
    fn nfr_002_binary_path_follows_the_profile() {
        let root = Path::new("/work/space");
        let release = binary_path(root, Profile::Release);
        let dev = binary_path(root, Profile::Dev);
        assert_ne!(release, dev);
        assert!(release.to_string_lossy().contains("release"));
        assert!(dev.to_string_lossy().contains("debug"));
        assert!(
            release
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("clairmap"))
        );
    }
}
