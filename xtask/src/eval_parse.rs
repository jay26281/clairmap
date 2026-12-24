//! `cargo xtask eval-parse`：解析评测脚手架（ADR-0035 D58 第 4 点；PRS-003、PRS-012 的登记依据）。
//!
//! 遍历 `testdata/corpus` 里的全部文件，用构建好的 `clairmap-worker`（`--worker` 给出路径）逐个解析：按扩展名选
//! `text` 或 `container` 种类起一个真实的沙箱 worker（自己施加 Landlock / seccomp），扮演核心按协议答复取数、接收子文件，
//! 用 `clairmap-contracts` 的类型严格解析每一帧，汇总成按格式的报告：
//!
//! - 每种格式：文件数、成功 / partial / 需要口令 / archive_limit / failed / unsupported、总块数、子文件数、编码判定与
//!   标注的核对结果；
//! - 每种解析器（`clairmap.text`、`clairmap.config`、…、`clairmap.archive`、`clairmap.workbook`、…）：同样的计数；
//! - 质量标记的分布；
//! - 标注不符与未标注的观察（编码、扩展名不符、声明为可解析格式却改派、解析失败）。
//!
//! 分派与核心一致（ADR-0036 D60 第 4 点）：扩展名在 [`CONTAINER_EXTENSIONS`] 里就起 `container` 种类；否则先起 `text`，
//! 首次尝试以 `redirect` 给出受支持的魔数族时，按目标种类再起一次，包括 PDF 改派到 ZIP。
//! 这样改名成 `.dat` 的压缩包也按核心的路径评测到。
//!
//! `--passwords <文件>` 给容器类与 PDF 任务带候选口令（每行一个，每个至多 256 字节；只是候选，内容不进任何输出）。
//! `[<行业目录>]` 一行开始一节，节里的口令只给该行业的文件（每个行业相当于一个项目的口令本）；一个文件拿到的候选口令
//! （节外的加上它那一节的）至多 32 个。
//! 语料里的加密样本用各自的虚构口令；不提供时它们以 `password_required` 结束，按“需要口令”单列，不算解析失败。
//!
//! # 期望从哪来
//!
//! 不另设期望文件：`testdata/README.md` 的既有约定（每个行业的 `manifest.json`，`files[].format` 与
//! `files[].features`）就是标注。评测按它核对：
//!
//! - `features` 含 `non_utf8_encoding` 的文件被解析时，判定出的编码必须不是 UTF-8（GB18030 / UTF-16LE / UTF-16BE）；
//!   压缩包的这一项指成员名，按 `ir-refs.children[].name_encoding` 核对；
//! - `features` 含 `gbk_filename` 的文件，至少一个子文件名的 `name_encoding` 是 `gb18030`（ING-010）；
//! - `features` 含 `extension_mismatch` 的文件被解析时，`ir-head.format.extension_mismatch` 必须为真；
//!   改派（本切片没有该族的解析器）时无法核对，单列；
//! - 声明为文本 / 配置 / 表格格式却被改派给别的族：列进标注不符。
//!
//! 标注错的资料**不改**（项目约定：资料够测试用即可），只进报告。
//!
//! # 限额
//!
//! 与核心给 worker 的任务限额一致（sandbox 规范第 6.2 节与 `clairmap-core` 的 `modules/parse/lane.rs`）：
//! 块数 5,000,000、单块文本 1 MiB、嵌套深度 64、非正文字符串 4 KiB、外部引用 100,000、累计输出 256 MiB、
//! 内容层停止线 90%、单帧 8 MiB、单次取数 1 MiB、取数配额 max(输入 × 16, 64 MiB)。
//!
//! # 状态口径
//!
//! - **成功**：`done.status = ok` 且质量标记为空；
//! - **partial**：`done.status = ok` 但带 `partial_failure` / `unparsed_format` / `truncated` / `encrypted` / `multi_volume`
//!   等质量标记（如语法错误退回行组分块、二进制走字符串兜底、加密的密钥库只标记不解密）；
//! - **需要口令**：`done.status = password_required`（没有提供候选口令或都不对）。这是加密文件的正确结局，单列，
//!   不计入解析失败；
//! - **archive_limit**：`done.status = archive_limit`（worker 判定了炸弹特征）；评测语料里不该出现，出现就单列；
//! - **failed**：`done.status = failed`、worker 非零退出、协议错误或超时；
//! - **unsupported**：`done.status = redirect`（本切片没有该魔数族的解析器）或 `unsupported`（容器内细分出 docx、pptx 这类
//!   本切片还没有解析器的格式）。
//!
//! D59 的暂定目标值（完全成功率 ≥ 90%、不失败率 ≥ 99%）按“已登记解析器处理的文件”算：分母是成功、partial、需要口令、
//! archive_limit 与 failed 的和，`unsupported` 的改派/暂不支持不计入；完全成功 = 成功，不失败 = 成功或 partial。
//! “成功”是 `done.status = ok` 且没有会扣分的质量标记；`ocr_applied` 只说明文字来自识别、不算毛病，不扣分
//! （用户 2026-12-05 定，D59 的口径补充；识别好坏另看下面的 OCR 字符准确率）；`no_text_layer` 与
//! `garbled_text_layer` 说的是输入本身，文档同时带 `ocr_applied` 时不扣分，单独出现仍扣分（用户 2026-12-06 定），
//! 见 [`degrades`]。
//! 报告同时给出分母不含“需要口令”的数字，便于区分解析器质量与“评测没有提供口令”这件事。
//!
//! # OCR 指标（ADR-0037 验证第 2 点；PRS-009）
//!
//! 图片（扩展名 png / jpg / jpeg / bmp / gif / tif / tiff / webp，或 `text` 改派到图片魔数族）起 `image` 种类。
//! `--ocr-models <目录>` 给出三份模型（`.github/scripts/install-ocr-models.sh` 准备，先按 `clairmap_contracts::ocr::MODELS`
//! 核对哈希）时拷进 worker 运行时目录的 `ocr/`，图片会真的做 OCR；不给时 worker 走“OCR 不可用”的降级，OCR 指标不评测。
//!
//! 真值是 manifest 的 `files[].ocr_text`（图片上绘制的全部文字，逐行）。字符准确率 = 1 − 编辑距离 ÷ 真值字符数
//! （识别出的行与真值各按顺序用换行连起来、去掉全部空白后按 Unicode 字符比；小于 0 记 0）；汇总按字符数加权
//! （Σ 编辑距离 ÷ Σ 真值字符数）；另按字符类别（中文 = CJK 统一表意文字、其余）各算一次。D80 的目标（用户 2026-12-05
//! 定）：合计与中文字符准确率都 ≥ 90%，报告里给出判定。PDF（切片 7）的 OCR 行另起一行算准确率，不计入图片的合计与判定；
//! docx、pptx 里的嵌入截图由核心展开成子文件后才识别，评测不展开子文件，它们单列为“有真值但没有 OCR 路径”。
//!
//! 输入内容不进任何输出（红线 1）：报告只有相对路径、格式名、计数与判定结果；识别出的文字只在内存里比对，不写出。
//!
//! # 怎么起 worker
//!
//! Windows 与 Linux 上都像核心一样经 `clairmap_platform::sandbox::launch` 起每个 worker（[`spawn_worker`]），不用标准库
//! 直接起。Windows 上 worker 的句柄自检只放行三根标准句柄，句柄白名单、令牌与作业都要在创建进程时施加（sandbox 规范
//! 第 4.3 节），标准库起的进程在第一步就以 87 退出；所以先把 `--worker` 拷进运行时目录、给目录授读权限（与
//! `clairmap init` 的 `runtime_acl` 一步调用同一个平台函数）再启动。Linux 上 worker 自己锁死并自检，但 fd 自检同样不
//! 容许三根管道之外的描述符：标准库只保证自己打开的 fd 带 close-on-exec，评测进程从上层继承来的描述符会原样带进
//! worker（CI 的运行器上就有），自检不过、不发 `hello`；平台层的启动在 `exec` 之前把它们全部关掉。其余平台没有沙箱
//! 启动，仍用标准库直接起。

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
#[cfg(not(any(windows, target_os = "linux")))]
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clairmap_contracts::ir::{BlockKind, ChildRef, TextOrigin};
use clairmap_contracts::ir::{NameEncoding, QualityFlag, TextEncoding};
use clairmap_contracts::worker::{
    ChildHeader, Done, DoneStatus, FrameHeader, FrameKind, Hello, IrBlocks, IrHead, IrRefs,
    MAX_FRAME_BYTES, MAX_READ_BYTES, MagicFamily, OcrCacheReply, OcrPlan, OcrSettings, ReadRequest,
    Task, TaskKind, TaskLimits, WORKER_PROTOCOL_VERSION, WireBlock, WireExternalRef, WorkerKind,
};
use sha2::{Digest, Sha256};

pub const USAGE: &str = "用法：cargo xtask eval-parse --worker <clairmap-worker 路径> [选项]

  --worker <路径>   构建好的 clairmap-worker 可执行文件（发布构建的建议用 target/x86_64-unknown-linux-musl/release/clairmap-worker；
                    Windows 上用 target\\release\\clairmap-worker.exe，评测时拷进运行时目录、经沙箱启动）
  --corpus <目录>   语料根目录；缺省 testdata/corpus
  --out <文件>      把报告写进文件（同时打印到标准输出）
  --max-files <N>   只跑前 N 个文件（调试用）
  --passwords <文件>  候选口令，每行一个（每个至多 256 字节）；`[<行业目录>]` 开始只给该行业的一节，
                    每个文件拿到的至多 32 个；内容不进报告
  --ocr-models <目录>  三份 OCR 模型所在目录（.github/scripts/install-ocr-models.sh 准备）；给了才评测 OCR 准确率

逐个文件起真实的沙箱 worker（按扩展名与魔数族选 text / container / image 种类，容器类可以回传子文件），
按 manifest.json 的标注核对编码与扩展名不符，按格式汇总结局、块数、子文件数与编码核对结果
（ADR-0035 D58、ADR-0036 D69；PRS-003、PRS-012）。";

/// 一个任务一次运行的墙钟上限（输入每 MiB 加 1 秒；容器类另给 120 秒的固定余量，UnRAR 与压缩格式的启动开销在内）。
fn deadline(input_len: u64) -> Duration {
    Duration::from_secs(120_u64.saturating_add(input_len.div_ceil(1024 * 1024)))
}

/// 与核心一致的限额（见模块文档）。容器类的子文件额度取核心的暂定安全上限（sandbox.md 第 10 节：
/// 单任务 200,000 个、整棵树与 1 GiB）。
fn task_limits(input_len: u64, kind: WorkerKind) -> TaskLimits {
    const MIB: u64 = 1024 * 1024;
    let max_output = 256 * MIB;
    // `pdf` 种类同样是容器类（附件回传子文件，ADR-0038 D81 第 2 点）。
    let container = matches!(kind, WorkerKind::Container | WorkerKind::Pdf);
    let max_children = if container { 200_000 } else { 0 };
    TaskLimits {
        max_blocks: 5_000_000,
        max_block_text: 1024 * 1024,
        max_depth: 64,
        max_string: 4 * 1024,
        max_child_refs: max_children,
        max_external_refs: 100_000,
        max_output,
        output_stop: max_output / 10 * 9,
        max_frame: MAX_FRAME_BYTES,
        max_read: MAX_READ_BYTES,
        read_quota: input_len.saturating_mul(16).max(64 * MIB),
        max_children,
        max_child_bytes: if container { 1024 * MIB } else { 0 },
    }
}

#[derive(Debug, Clone)]
pub struct Options {
    pub worker: PathBuf,
    pub corpus: PathBuf,
    pub out: Option<PathBuf>,
    pub max_files: Option<usize>,
    /// 候选口令文件（每行一个）；内容不进任何输出。
    pub passwords: Option<PathBuf>,
    /// OCR 模型目录（三份模型）；没有时图片的 OCR 降级为不可用，不评测准确率。
    pub ocr_models: Option<PathBuf>,
}

pub fn parse(args: &[String]) -> Result<Options> {
    const FLAGS_WITH_VALUE: [&str; 6] = [
        "--worker",
        "--corpus",
        "--out",
        "--max-files",
        "--passwords",
        "--ocr-models",
    ];
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        if FLAGS_WITH_VALUE.contains(&arg) {
            if index + 1 >= args.len() {
                bail!("{arg} 后面缺少值\n\n{USAGE}");
            }
            index += 2;
        } else {
            bail!("未知参数：{arg}\n\n{USAGE}");
        }
    }
    let worker =
        flag_value(args, "--worker").with_context(|| format!("缺少 --worker\n\n{USAGE}"))?;
    let corpus = flag_value(args, "--corpus").unwrap_or_else(|| "testdata/corpus".to_string());
    let out = flag_value(args, "--out").map(PathBuf::from);
    let passwords = flag_value(args, "--passwords").map(PathBuf::from);
    let ocr_models = flag_value(args, "--ocr-models").map(PathBuf::from);
    let max_files = flag_value(args, "--max-files")
        .map(|text| {
            text.parse::<usize>()
                .with_context(|| format!("--max-files 要写正整数：{text}"))
        })
        .transpose()?;
    let worker = PathBuf::from(worker);
    if !worker.is_file() {
        bail!("worker 不存在：{}\n\n{USAGE}", worker.display());
    }
    Ok(Options {
        worker,
        corpus: PathBuf::from(corpus),
        out,
        max_files,
        passwords,
        ocr_models,
    })
}

fn flag_value(args: &[String], flag: &str) -> Option<String> {
    let index = args.iter().position(|arg| arg == flag)?;
    args.get(index + 1).cloned()
}

/// 容器类扩展名：与核心的 `EXTENSION_TABLE`（`clairmap-core/src/modules/parse/kinds.rs`）一致，这里只用于选起始种类。
/// 内容识别仍在 worker 里做；核心那边是权威，改表时两边一起改（`cargo xtask arch` 不检查这一份）。
const CONTAINER_EXTENSIONS: &[&str] = &[
    "zip", "7z", "rar", "tar", "gz", "tgz", "taz", "bz2", "tbz", "tbz2", "xz", "txz", "jar", "war",
    "ear", "epub", "xlsx", "xlsm", "xlsb", "xls", "xlt", "et", "ods", "eml", "msg", "mht", "mhtml",
    "vsdx", "ofd", "apk", "apks", "xapk", "ipa", "hap", "aab", "wxapkg", "docx", "docm", "dotx",
    "dotm", "pptx", "pptm", "ppsx", "potx", "odt", "ott", "odp", "otp", "doc", "dot", "wps", "ppt",
    "dps", "vsd", "msi",
];

/// 起 `image` 种类的扩展名（与核心的 `EXTENSION_TABLE` 里 `WorkerKind::Image` 的行一致，测试核对）。
const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "bmp", "gif", "tif", "tiff", "webp"];

/// 起 `pdf` 种类的扩展名（与核心的 `EXTENSION_TABLE` 里 `WorkerKind::Pdf` 的行一致，测试核对；ADR-0038 D87 第 1 点）。
const PDF_EXTENSIONS: &[&str] = &["pdf"];

/// 起始种类：扩展名在 [`CONTAINER_EXTENSIONS`] 里就起容器类，在 [`IMAGE_EXTENSIONS`] 里起图片，否则起 `text`
/// （与核心的 `kind_for_extension` 同规则）。
pub(crate) fn initial_kind(path: &Path) -> WorkerKind {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.to_ascii_lowercase());
    match extension {
        Some(extension) if CONTAINER_EXTENSIONS.contains(&extension.as_str()) => {
            WorkerKind::Container
        }
        Some(extension) if IMAGE_EXTENSIONS.contains(&extension.as_str()) => WorkerKind::Image,
        Some(extension) if PDF_EXTENSIONS.contains(&extension.as_str()) => WorkerKind::Pdf,
        _ => WorkerKind::Text,
    }
}

/// `text` 改派到这些魔数族时，核心会再起一个图片 worker（`FAMILY_TABLE` 的图片行）。
fn is_image_family(family: MagicFamily) -> bool {
    matches!(
        family,
        MagicFamily::Png
            | MagicFamily::Jpeg
            | MagicFamily::Gif
            | MagicFamily::Bmp
            | MagicFamily::Tiff
            | MagicFamily::Webp
    )
}

/// 报告里的种类名。
fn kind_name(kind: &WorkerKind) -> &'static str {
    match kind {
        WorkerKind::Container => "container",
        WorkerKind::Image => "image",
        WorkerKind::Pdf => "pdf",
        _ => "text",
    }
}

/// `text` 改派到这些魔数族时，核心会再起一个容器类 worker（`FAMILY_TABLE`）。
fn is_container_family(family: MagicFamily) -> bool {
    matches!(
        family,
        MagicFamily::Zip
            | MagicFamily::Ole
            | MagicFamily::SevenZip
            | MagicFamily::Rar
            | MagicFamily::Tar
            | MagicFamily::Gzip
            | MagicFamily::Bzip2
            | MagicFamily::Xz
            | MagicFamily::Wxapkg
            | MagicFamily::Docx
            | MagicFamily::Pptx
            | MagicFamily::Doc
            | MagicFamily::Ppt
    )
}

/// 候选口令本：节外的行对全部文件生效；`[<行业目录>]` 开始一节，节里的行只对该行业目录（语料根下第一级目录）里的文件
/// 生效。语料的每个行业相当于一个客户项目、各有一本口令本（容量 32，ADR-0036 D63 第 1 点），全部虚构口令合在一起
/// 会超过一本的容量，所以按节分开；一个文件拿到的候选口令是节外的加上它那一节的，至多 32 个。
#[derive(Debug, Default, PartialEq, Eq)]
struct PasswordBook {
    shared: Vec<String>,
    sections: BTreeMap<String, Vec<String>>,
}

impl PasswordBook {
    /// 一个文件（语料根下的相对路径，`/` 分隔）的候选口令。
    fn for_file(&self, rel: &str) -> Vec<String> {
        let industry = rel.split('/').next().unwrap_or_default();
        let mut candidates = self.shared.clone();
        if let Some(section) = self.sections.get(industry) {
            candidates.extend(section.iter().cloned());
        }
        candidates
    }

    /// 口令总数（报告用，只给个数）。
    fn len(&self) -> usize {
        self.shared.len() + self.sections.values().map(Vec::len).sum::<usize>()
    }
}

/// 读候选口令文件：每行一个（去掉行尾的 `\r`），空行跳过；`[<行业目录>]` 开始一节（见 [`PasswordBook`]）；
/// 每个文件拿到的候选口令至多 32 个、每个至多 256 字节。
/// 出错信息只给行号、节名与长度，绝不回显口令内容（红线 1）。
fn load_passwords(path: &Path) -> Result<PasswordBook> {
    let text = fs::read_to_string(path)
        .with_context(|| format!("读候选口令文件 {} 失败（要是 UTF-8 文本）", path.display()))?;
    let mut book = PasswordBook::default();
    let mut section: Option<String> = None;
    for (index, line) in text.lines().enumerate() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            continue;
        }
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
            .filter(|name| !name.is_empty() && !name.contains('/'))
        {
            book.sections.entry(name.to_string()).or_default();
            section = Some(name.to_string());
            continue;
        }
        if line.len() > 256 {
            bail!(
                "候选口令文件第 {} 行有 {} 字节，超过上限 256",
                index + 1,
                line.len()
            );
        }
        match &section {
            Some(name) => book
                .sections
                .entry(name.clone())
                .or_default()
                .push(line.to_string()),
            None => book.shared.push(line.to_string()),
        }
    }
    if book.shared.len() > 32 {
        bail!("节外的候选口令 {} 个，超过上限 32", book.shared.len());
    }
    for (name, section) in &book.sections {
        let count = book.shared.len() + section.len();
        if count > 32 {
            bail!("节 [{name}] 加上节外的候选口令共 {count} 个，超过上限 32");
        }
    }
    Ok(book)
}

pub fn run_command(root: &Path, args: &[String]) -> Result<()> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    let mut options = parse(args)?;
    if options.worker.is_relative() {
        options.worker = std::env::current_dir()
            .context("取当前目录失败")?
            .join(&options.worker);
    }
    options.worker = options
        .worker
        .canonicalize()
        .with_context(|| format!("worker 路径无效：{}", options.worker.display()))?;
    if options.corpus.is_relative() {
        options.corpus = root.join(&options.corpus);
    }
    let report = run(&options)?;
    let text = report.describe();
    println!("{text}");
    if let Some(out) = &options.out {
        if let Some(parent) = out.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .with_context(|| format!("创建 {} 失败", parent.display()))?;
        }
        fs::write(out, &text).with_context(|| format!("写 {} 失败", out.display()))?;
    }
    Ok(())
}

/// 一个文件的结局分类（报告的口径见模块文档）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    Success,
    Partial,
    PasswordRequired,
    ArchiveLimit,
    Failed,
    Unsupported,
}

impl Class {
    fn name(self) -> &'static str {
        match self {
            Class::Success => "成功",
            Class::Partial => "partial",
            Class::PasswordRequired => "需要口令",
            Class::ArchiveLimit => "archive_limit",
            Class::Failed => "failed",
            Class::Unsupported => "unsupported",
        }
    }
}

/// 一个文件的评测结果。
#[derive(Debug, Clone)]
pub struct Case {
    /// 相对语料根的路径（`<行业>/<文件>`）。
    pub rel: String,
    /// manifest 声明的格式；没有登记时用扩展名，没有扩展名用 `(none)`。
    pub declared: String,
    /// manifest 的 `features`。
    pub features: Vec<String>,
    pub class: Class,
    /// `clairmap.text` / `clairmap.config` / … / `clairmap.archive` / `改派:<族>` / `?`。
    pub parser: String,
    /// 起过的 worker 种类（`text` / `container`）。
    pub kind: &'static str,
    pub detected: Option<String>,
    pub encoding: Option<TextEncoding>,
    pub extension_mismatch: Option<bool>,
    pub quality: Vec<QualityFlag>,
    pub blocks: u64,
    /// 回传的子文件数与字节数（容器类）。
    pub children: u64,
    pub child_bytes: u64,
    /// 子文件名按 GB18030 解码的个数（ING-010 的 ZIP 内 GBK 文件名据此核对）。
    pub gbk_children: u64,
    /// 可用候选口令的下标（只在提供了候选口令时出现）。
    pub password_index: Option<u32>,
    /// 失败或无法核对的原因（不含输入内容）。
    pub note: Option<String>,
    pub millis: u128,
    /// manifest 的 `ocr_text`（OCR 真值，逐行）；只在内存里比对，不进报告。
    pub ocr_truth: Vec<String>,
    /// worker 识别出的 OCR 行（`text_line`，来源 `ocr`），按出现顺序；只在内存里比对，不进报告。
    pub ocr_lines: Vec<String>,
}

/// 报告的全部数据。
pub struct Report {
    pub worker: PathBuf,
    pub worker_version: String,
    pub corpus: PathBuf,
    pub cases: Vec<Case>,
    pub elapsed: Duration,
    /// 候选口令个数（内容不保留、不输出）。
    pub password_candidates: usize,
    /// 是否给了 OCR 模型（没给时不评测 OCR 准确率）。
    pub ocr_models: bool,
}

#[derive(Debug, Default, Clone)]
struct Tally {
    files: u64,
    success: u64,
    partial: u64,
    password_required: u64,
    archive_limit: u64,
    failed: u64,
    unsupported: u64,
    blocks: u64,
    children: u64,
    encoding_checked: u64,
    encoding_matched: u64,
    encoding_mismatched: u64,
    encoding_undecided: u64,
    /// 标注 `gbk_filename` 的文件：检查数与至少有一个 GB18030 成员名的个数。
    gbk_checked: u64,
    gbk_matched: u64,
}

impl Tally {
    fn add(&mut self, case: &Case, annotated_non_utf8: bool) {
        self.files += 1;
        self.blocks += case.blocks;
        self.children += case.children;
        match case.class {
            Class::Success => self.success += 1,
            Class::Partial => self.partial += 1,
            Class::PasswordRequired => self.password_required += 1,
            Class::ArchiveLimit => self.archive_limit += 1,
            Class::Failed => self.failed += 1,
            Class::Unsupported => self.unsupported += 1,
        }
        if case
            .features
            .iter()
            .any(|feature| feature == "gbk_filename")
        {
            self.gbk_checked += 1;
            if case.gbk_children > 0 {
                self.gbk_matched += 1;
            }
        }
        if annotated_non_utf8 {
            match (case.class, case.encoding) {
                (
                    Class::Success | Class::Partial | Class::PasswordRequired | Class::ArchiveLimit,
                    Some(encoding),
                ) => {
                    self.encoding_checked += 1;
                    if encoding == TextEncoding::Utf8 {
                        self.encoding_mismatched += 1;
                    } else {
                        self.encoding_matched += 1;
                    }
                }
                // 压缩包没有文本编码；它的 non_utf8_encoding 指的是成员名，按成员名的 GB18030 判定核对。
                (
                    Class::Success | Class::Partial | Class::PasswordRequired | Class::ArchiveLimit,
                    None,
                ) if case.gbk_children > 0 => {
                    self.encoding_checked += 1;
                    self.encoding_matched += 1;
                }
                _ => self.encoding_undecided += 1,
            }
        }
    }

    /// D59 的分母。
    fn judged(&self) -> u64 {
        self.success + self.partial + self.password_required + self.archive_limit + self.failed
    }

    fn success_rate(&self) -> Option<f64> {
        let judged = self.judged();
        (judged > 0).then_some(self.success as f64 * 100.0 / judged as f64)
    }

    fn non_failure_rate(&self) -> Option<f64> {
        let judged = self.judged();
        (judged > 0).then(|| (self.success + self.partial) as f64 * 100.0 / judged as f64)
    }

    /// 不含“需要口令”的分母（区分解析器质量与评测没有提供口令）。
    fn judged_without_passwords(&self) -> u64 {
        self.success + self.partial + self.archive_limit + self.failed
    }

    fn success_rate_without_passwords(&self) -> Option<f64> {
        let judged = self.judged_without_passwords();
        (judged > 0).then_some(self.success as f64 * 100.0 / judged as f64)
    }

    fn non_failure_rate_without_passwords(&self) -> Option<f64> {
        let judged = self.judged_without_passwords();
        (judged > 0).then(|| (self.success + self.partial) as f64 * 100.0 / judged as f64)
    }

    fn reaches_target(&self) -> Option<bool> {
        Some(self.success_rate()? >= 90.0 && self.non_failure_rate()? >= 99.0 && self.judged() >= 1)
    }

    fn format_has_no_failures(&self) -> Option<bool> {
        let judged = self.judged();
        (judged > 0).then_some(self.success + self.partial == judged)
    }

    fn encoding_cell(&self) -> String {
        if self.encoding_checked + self.encoding_undecided == 0 {
            return "—".to_string();
        }
        let mut text = format!("{}/{}", self.encoding_matched, self.encoding_checked);
        if self.encoding_mismatched > 0 {
            text.push_str(&format!("，不符 {}", self.encoding_mismatched));
        }
        if self.encoding_undecided > 0 {
            text.push_str(&format!("，无法核对 {}", self.encoding_undecided));
        }
        text
    }

    fn gbk_cell(&self) -> String {
        if self.gbk_checked == 0 {
            return "—".to_string();
        }
        if self.gbk_matched == self.gbk_checked {
            format!("{}/{}", self.gbk_matched, self.gbk_checked)
        } else {
            format!(
                "{}/{}，不符 {}",
                self.gbk_matched,
                self.gbk_checked,
                self.gbk_checked - self.gbk_matched
            )
        }
    }
}

/// 跑一遍评测。
pub fn run(options: &Options) -> Result<Report> {
    let runtime = std::env::temp_dir().join(format!("clairmap-eval-parse-{}", std::process::id()));
    fs::create_dir_all(&runtime).with_context(|| format!("创建 {} 失败", runtime.display()))?;
    let passwords = match &options.passwords {
        Some(path) => load_passwords(path)?,
        None => PasswordBook::default(),
    };
    if let Some(models) = &options.ocr_models {
        install_ocr_models(models, &runtime)?;
    }
    // 模型拷完再准备启动（Windows 上授权要覆盖 `ocr/` 里的模型）。
    let worker = prepare_launch(&options.worker, &runtime)?;
    let manifests = load_manifests(&options.corpus)?;
    let mut files = Vec::new();
    walk(&options.corpus, &mut files)?;
    files.sort();
    if let Some(max) = options.max_files {
        files.truncate(max);
    }
    if files.is_empty() {
        bail!("{} 里没有文件", options.corpus.display());
    }
    let start = Instant::now();
    let mut cases = Vec::with_capacity(files.len());
    let mut worker_version = String::new();
    for path in &files {
        let rel = path
            .strip_prefix(&options.corpus)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        let Annotation {
            format: declared,
            features,
            ocr_text,
            planted: _,
        } = manifests.get(&rel).cloned().unwrap_or_else(|| Annotation {
            format: path
                .extension()
                .and_then(|ext| ext.to_str())
                .map(|ext| ext.to_ascii_lowercase())
                .unwrap_or_else(|| "(none)".to_string()),
            features: Vec::new(),
            ocr_text: Vec::new(),
            planted: Vec::new(),
        });
        let bytes = fs::read(path).with_context(|| format!("读 {} 失败", path.display()))?;
        let result = evaluate(
            &worker,
            &runtime,
            &rel,
            path,
            &bytes,
            &passwords.for_file(&rel),
            &mut worker_version,
        )?;
        cases.push(Case {
            rel,
            declared,
            features,
            ocr_truth: ocr_text,
            ..result
        });
    }
    finish_runtime(&runtime);
    Ok(Report {
        worker: options.worker.clone(),
        worker_version,
        corpus: options.corpus.clone(),
        cases,
        elapsed: start.elapsed(),
        password_candidates: passwords.len(),
        ocr_models: options.ocr_models.is_some(),
    })
}

/// 把三份 OCR 模型拷进 worker 运行时目录的 `ocr/`（worker 预加载时从那里读）；先按契约里的表核对哈希。
pub(crate) fn install_ocr_models(models: &Path, runtime: &Path) -> Result<()> {
    let target = runtime.join(clairmap_contracts::ocr::MODEL_DIR);
    fs::create_dir_all(&target).with_context(|| format!("创建 {} 失败", target.display()))?;
    for model in clairmap_contracts::ocr::MODELS {
        let source = models.join(model.file);
        let bytes = fs::read(&source).with_context(|| format!("读 {} 失败", source.display()))?;
        if hex(&Sha256::digest(&bytes)) != model.sha256 {
            bail!(
                "{} 的 SHA-256 与登记的不一致（用 .github/scripts/install-ocr-models.sh 重新准备）",
                source.display()
            );
        }
        fs::write(target.join(model.file), &bytes)
            .with_context(|| format!("写 {} 失败", target.display()))?;
    }
    Ok(())
}

pub(crate) fn finish_runtime(runtime: &Path) {
    let _ = fs::remove_dir_all(runtime);
}

/// 评测给运行时目录授权、起 worker 用的运行时 capability 名（Windows；Linux 上平台层不用它）：授权与启动用同一个名字
/// 即可。与产品的名字分开，评测给临时目录授的权限与产品安装目录的授权互不相干。
#[cfg(any(windows, target_os = "linux"))]
const EVAL_CAPABILITY: &str = "clairmapEvalRuntime";

/// 容器名的前缀（Windows；Linux 上平台层不用它）：平台层在后面加 128 位随机数，每个 worker 一个独立的容器 SID。
#[cfg(any(windows, target_os = "linux"))]
const EVAL_CONTAINER_PREFIX: &str = "clairmapEval";

/// worker 的 CPU 时间硬上限（Windows 作业、Linux 的 `RLIMIT_CPU`）：与核心相同取 4 小时；每个文件的墙钟时限由看门狗管。
#[cfg(any(windows, target_os = "linux"))]
const EVAL_CPU_SECS: u64 = 4 * 60 * 60;

/// 起 worker 用的可执行文件。Windows：把 `--worker` 拷进运行时目录，再给运行时目录授读权限（与 `clairmap init` 的
/// `runtime_acl` 一步调用同一个平台函数；在模型与可执行文件都拷进去之后做）。其他平台原样用 `--worker`。Windows 与
/// Linux 上每个 worker 都经平台层的沙箱启动（[`spawn_worker`]）。
pub(crate) fn prepare_launch(worker: &Path, runtime: &Path) -> Result<PathBuf> {
    #[cfg(windows)]
    {
        let target = runtime.join(format!("clairmap-worker{}", std::env::consts::EXE_SUFFIX));
        fs::copy(worker, &target)
            .with_context(|| format!("把 {} 拷进运行时目录失败", worker.display()))?;
        clairmap_platform::sandbox::grant_runtime_dir(runtime, EVAL_CAPABILITY)
            .with_context(|| format!("给 {} 授读权限失败", runtime.display()))?;
        Ok(target)
    }
    #[cfg(not(windows))]
    {
        let _ = runtime;
        Ok(worker.to_path_buf())
    }
}

/// 起来的 worker：三根管道，以及结束、查询它的办法（[`Process`] 由看门狗与主线程共用）。
struct Spawned {
    stdin: fs::File,
    stdout: fs::File,
    stderr: fs::File,
    process: Process,
}

/// 结束与查询一个 worker 进程。
#[derive(Clone)]
struct Process {
    #[cfg(not(any(windows, target_os = "linux")))]
    inner: Arc<Mutex<std::process::Child>>,
    #[cfg(any(windows, target_os = "linux"))]
    inner: Arc<Mutex<clairmap_platform::sandbox::Sandboxed>>,
}

#[cfg(not(any(windows, target_os = "linux")))]
impl Process {
    fn kill(&self) {
        let _ = self.inner.lock().expect("锁").kill();
    }

    /// 已经结束时给出退出码（被信号结束时为 `None`）；还在运行时为 `Ok(None)`。
    fn try_exit(&self) -> std::io::Result<Option<Option<i32>>> {
        let status = self.inner.lock().expect("锁").try_wait()?;
        Ok(status.map(|status| status.code()))
    }
}

#[cfg(any(windows, target_os = "linux"))]
impl Process {
    fn kill(&self) {
        self.inner.lock().expect("锁").kill();
    }

    /// 已经结束时给出退出码；还在运行时为 `Ok(None)`。
    fn try_exit(&self) -> std::io::Result<Option<Option<i32>>> {
        let exit = self
            .inner
            .lock()
            .expect("锁")
            .wait_timeout(Duration::ZERO)?;
        Ok(exit.map(|info| info.code))
    }
}

/// 起一个 worker（Windows、Linux 之外的平台）：标准库直接起，清空环境，工作目录是运行时目录。平台层在这些平台上
/// 没有沙箱启动。
#[cfg(not(any(windows, target_os = "linux")))]
fn spawn_worker(
    worker: &Path,
    runtime: &Path,
    kind: &WorkerKind,
    structure: bool,
) -> std::result::Result<Spawned, String> {
    let version = WORKER_PROTOCOL_VERSION.to_string();
    let mut child = Command::new(worker)
        .args([kind.as_str(), &version])
        .args(structure.then_some(clairmap_contracts::worker::STRUCTURE_V1_ARG))
        .env_clear()
        .current_dir(runtime)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("启动 worker 失败：{error}"))?;
    let stdin = child.stdin.take().ok_or("没有标准输入")?;
    let stdout = child.stdout.take().ok_or("没有标准输出")?;
    let stderr = child.stderr.take().ok_or("没有标准错误")?;
    Ok(Spawned {
        stdin: fs::File::from(std::os::fd::OwnedFd::from(stdin)),
        stdout: fs::File::from(std::os::fd::OwnedFd::from(stdout)),
        stderr: fs::File::from(std::os::fd::OwnedFd::from(stderr)),
        process: Process {
            inner: Arc::new(Mutex::new(child)),
        },
    })
}

/// worker 的环境块：与核心的白名单一致（`clairmap-core` 的 `env_block`，规范第 3.4 节），从空白构造。
#[cfg(any(windows, target_os = "linux"))]
fn worker_env(runtime: &Path) -> Vec<(&'static str, std::ffi::OsString)> {
    use std::ffi::OsString;

    let no_temp = runtime.join("no-temp").into_os_string();
    let mut env: Vec<(&'static str, OsString)> = Vec::new();
    if cfg!(windows) {
        let system_root = std::env::var_os("SystemRoot")
            .or_else(|| std::env::var_os("windir"))
            .unwrap_or_else(|| OsString::from("C:\\Windows"));
        env.push(("SystemRoot", system_root));
        env.push(("PATH", runtime.as_os_str().to_owned()));
        env.push(("TEMP", no_temp.clone()));
        env.push(("TMP", no_temp));
    } else {
        env.push(("PATH", runtime.as_os_str().to_owned()));
        env.push(("TMPDIR", no_temp));
        env.push(("LC_ALL", OsString::from("C.UTF-8")));
        env.push(("TZ", OsString::from("UTC0")));
        env.push(("MALLOC_ARENA_MAX", OsString::from("2")));
    }
    for name in ["OMP_NUM_THREADS", "OPENBLAS_NUM_THREADS", "MKL_NUM_THREADS"] {
        env.push((name, OsString::from("1")));
    }
    env
}

/// 起一个 worker（Windows、Linux）：与核心一样经平台层的沙箱启动。Windows 上受限令牌加 lowbox 令牌、作业、缓解策略与
/// 句柄白名单都在创建进程时施加；Linux 上平台层自写的 `fork` / `exec` 在 `exec` 之前关掉三根管道之外的全部描述符、
/// 施加资源限额（worker 的 fd 自检不容许多余的描述符：用标准库直接起时，评测进程从上层继承来的描述符会带进 worker，
/// worker 自检不过、不发 `hello`）。环境块按核心的白名单构造；内存上限取 `sandbox.memory_mb` 的缺省值；按种类关闭的
/// 缓解策略与核心一致（目前三个种类都不关）。
///
/// Linux 上父进程死亡信号绑定的是调用本函数的线程：[`worker_call`] 在同一个线程里起 worker 并等它结束，满足这一条。
#[cfg(any(windows, target_os = "linux"))]
fn spawn_worker(
    worker: &Path,
    runtime: &Path,
    kind: &WorkerKind,
    structure: bool,
) -> std::result::Result<Spawned, String> {
    use clairmap_platform::sandbox::{LaunchSpec, launch};

    let version = WORKER_PROTOCOL_VERSION.to_string();
    let owned_env = worker_env(runtime);
    let env: Vec<(&str, &std::ffi::OsStr)> = owned_env
        .iter()
        .map(|(name, value)| (*name, value.as_os_str()))
        .collect();
    let args: Vec<_> = [kind.as_str(), version.as_str()]
        .into_iter()
        .chain(structure.then_some(clairmap_contracts::worker::STRUCTURE_V1_ARG))
        .collect();
    let memory_mb = clairmap_contracts::config::SandboxConfig::MEMORY_MB.default;
    let spec = LaunchSpec {
        exe: worker,
        runtime_dir: runtime,
        args: &args,
        env: &env,
        memory_bytes: u64::from(memory_mb) * 1024 * 1024,
        cpu_secs: EVAL_CPU_SECS,
        capability_name: EVAL_CAPABILITY,
        container_prefix: EVAL_CONTAINER_PREFIX,
        mitigations_off: &[],
        microsoft_signed_only: false,
    };
    let mut sandboxed = launch(&spec).map_err(|error| format!("启动 worker 失败：{error}"))?;
    let pipes = sandboxed.take_stdio().ok_or("没有标准输入输出")?;
    Ok(Spawned {
        stdin: pipes.stdin,
        stdout: pipes.stdout,
        stderr: pipes.stderr,
        process: Process {
            inner: Arc::new(Mutex::new(sandboxed)),
        },
    })
}

/// manifest 里一个埋设值（`planted[]`）。值只用于内存比对，绝不进报告（SEC-006）。
///
/// 刻意不实现 `Debug`：值是资料内容（LOG-004）。
#[derive(Clone, PartialEq, Eq, Default)]
pub(crate) struct Planted {
    /// 实体类型（manifest 里的代码，如 `credential`）。
    pub(crate) entity_type: String,
    /// 原文。
    pub(crate) value: String,
    /// 期望规范值；没有时为空。
    pub(crate) normalized: Option<String>,
}

/// manifest 里一个文件的标注。
#[derive(Clone, Default)]
pub(crate) struct Annotation {
    pub(crate) format: String,
    pub(crate) features: Vec<String>,
    /// OCR 真值（`ocr_text`，逐行）；没有图片时为空。
    pub(crate) ocr_text: Vec<String>,
    /// 埋设值（`planted[]`）；eval-extract 用，eval-parse 不看。
    pub(crate) planted: Vec<Planted>,
}

/// `manifest.json` 的登记：相对路径 → 标注。路径用 `/` 分隔。
pub(crate) fn load_manifests(corpus: &Path) -> Result<BTreeMap<String, Annotation>> {
    let mut manifests = BTreeMap::new();
    let entries = fs::read_dir(corpus).with_context(|| format!("读 {} 失败", corpus.display()))?;
    for entry in entries {
        let entry = entry.with_context(|| format!("读 {} 失败", corpus.display()))?;
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let manifest = dir.join("manifest.json");
        if !manifest.is_file() {
            continue;
        }
        let bytes =
            fs::read(&manifest).with_context(|| format!("读 {} 失败", manifest.display()))?;
        let value: serde_json::Value = serde_json::from_slice(&bytes)
            .with_context(|| format!("{} 不是合法 JSON", manifest.display()))?;
        let industry = dir
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let Some(files) = value.get("files").and_then(|files| files.as_array()) else {
            continue;
        };
        for file in files {
            let Some(path) = file.get("path").and_then(|path| path.as_str()) else {
                continue;
            };
            let format = file
                .get("format")
                .and_then(|format| format.as_str())
                .unwrap_or_default()
                .to_string();
            let features = file
                .get("features")
                .and_then(|features| features.as_array())
                .map(|features| {
                    features
                        .iter()
                        .filter_map(|feature| feature.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            let ocr_text = file
                .get("ocr_text")
                .and_then(|lines| lines.as_array())
                .map(|lines| {
                    lines
                        .iter()
                        .filter_map(|line| line.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            let planted = file
                .get("planted")
                .and_then(|planted| planted.as_array())
                .map(|planted| {
                    planted
                        .iter()
                        .filter_map(|entry| {
                            Some(Planted {
                                entity_type: entry.get("type")?.as_str()?.to_owned(),
                                value: entry.get("value")?.as_str()?.to_owned(),
                                normalized: entry
                                    .get("normalized")
                                    .and_then(|value| value.as_str())
                                    .map(str::to_owned),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            manifests.insert(
                format!("{industry}/{path}"),
                Annotation {
                    format,
                    features,
                    ocr_text,
                    planted,
                },
            );
        }
    }
    Ok(manifests)
}

pub(crate) fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => return Err(error).with_context(|| format!("读 {} 失败", dir.display())),
    };
    for entry in entries {
        let entry = entry.with_context(|| format!("读 {} 失败", dir.display()))?;
        let path = entry.path();
        if path.is_dir() {
            walk(&path, out)?;
        } else if path.file_name().and_then(|name| name.to_str()) != Some("manifest.json") {
            out.push(path);
        }
    }
    Ok(())
}

/// 一个文件的结果（`case` 的 `rel` / `declared` / `features` 由调用方补上）。
type Outcome = Case;

/// 一个容器成员（回传了内容的子文件）。评测递归解析它；名字来自 `ir-refs`，只用来取扩展名与报告。
///
/// 刻意不实现 `Debug`：`bytes` 是资料内容（LOG-004）。
pub(crate) struct ParsedChild {
    pub(crate) index: u32,
    pub(crate) name: String,
    pub(crate) bytes: Vec<u8>,
}

/// 一个文件的完整解析结果（eval-extract 用；eval-parse 只取 `case`）。
///
/// 刻意不实现 `Debug`：块、外部引用与子文件都是资料内容（LOG-004）。
pub(crate) struct ParsedIr {
    pub(crate) case: Case,
    /// 块与到达序号（`ir-blocks.first` 加本批偏移）。
    pub(crate) blocks: Vec<(u32, WireBlock)>,
    /// 外部引用（只识别、不访问）。
    pub(crate) external_refs: Vec<WireExternalRef>,
    /// 回传了内容的子文件，按容器里的顺序。
    pub(crate) children: Vec<ParsedChild>,
    /// 子文件超过评测的收集上限，后面的没有保留字节。
    pub(crate) children_truncated: bool,
}

/// 一次运行的结局与它用到的种类（`parse_file` 据此决定要不要按改派再起一次容器类 worker）。
struct Attempt {
    case: Case,
    status: DoneStatus,
    family: Option<MagicFamily>,
    ir: Collected,
}

/// `parse_file` 的参数。
pub(crate) struct ParseRequest<'a> {
    pub(crate) worker: &'a Path,
    pub(crate) runtime: &'a Path,
    /// 相对语料根的路径（只用于报告，不含内容）。
    pub(crate) rel: &'a str,
    /// 用来取扩展名的名字（顶层文件是路径，容器成员是成员名）。
    pub(crate) name: &'a Path,
    pub(crate) bytes: &'a [u8],
    pub(crate) passwords: &'a [String],
    pub(crate) worker_version: &'a mut String,
    /// 收集块、外部引用与子文件字节（eval-extract）；false 时与 eval-parse 原来的行为相同。
    pub(crate) collect: bool,
    /// 跳过图片、PDF 不做 OCR（评测的 CI 用）。
    pub(crate) no_ocr: bool,
}

/// 跑一个文件：按扩展名选起始种类，然后和核心一样至多跟进一次受支持的魔数改派。
/// `no_ocr` 时图片直接跳过、PDF 不带 OCR 设置（扫描页没有文字）。
pub(crate) fn parse_file(request: ParseRequest<'_>) -> Result<ParsedIr> {
    let start = Instant::now();
    let initial = initial_kind(request.name);
    let hint = hint_of(request.name);
    let mut runner = Runner {
        worker: request.worker,
        runtime: request.runtime,
        rel: request.rel,
        bytes: request.bytes,
        passwords: request.passwords,
        worker_version: request.worker_version,
        collect: request.collect,
        no_ocr: request.no_ocr,
    };
    if request.no_ocr && initial == WorkerKind::Image {
        return Ok(skipped_ir(
            request.rel,
            "image",
            "按 --no-ocr 跳过图片（扫描页没有文字）",
        ));
    }
    let first = runner.run(initial.clone(), hint.clone(), start)?;
    if first.status == DoneStatus::Redirect
        && let Some(kind) = redirect_kind(&initial, first.family, request.no_ocr)
    {
        let second = runner.run(kind, hint, start)?;
        return Ok(ir_of(second));
    }
    Ok(ir_of(first))
}

fn redirect_kind(
    initial: &WorkerKind,
    family: Option<MagicFamily>,
    no_ocr: bool,
) -> Option<WorkerKind> {
    let family = family?;
    let target = if is_container_family(family) {
        WorkerKind::Container
    } else if is_image_family(family) && !no_ocr {
        WorkerKind::Image
    } else if family == MagicFamily::Pdf {
        WorkerKind::Pdf
    } else {
        return None;
    };
    (&target != initial).then_some(target)
}

/// 一次运行的结局转成对外的解析结果。
fn ir_of(attempt: Attempt) -> ParsedIr {
    ParsedIr {
        case: attempt.case,
        blocks: attempt.ir.blocks,
        external_refs: attempt.ir.external_refs,
        children: attempt.ir.children,
        children_truncated: attempt.ir.truncated_children,
    }
}

/// 评测按 `--no-ocr` 跳过图片时的结局：没有解析、没有块，类别记 unsupported（评估时按跳过计数）。
fn skipped_ir(rel: &str, kind: &'static str, note: &str) -> ParsedIr {
    ParsedIr {
        case: Case {
            rel: rel.to_string(),
            declared: String::new(),
            features: Vec::new(),
            class: Class::Unsupported,
            parser: "skip".into(),
            kind,
            detected: None,
            encoding: None,
            extension_mismatch: None,
            quality: Vec::new(),
            blocks: 0,
            children: 0,
            child_bytes: 0,
            gbk_children: 0,
            password_index: None,
            note: Some(note.to_string()),
            millis: 0,
            ocr_truth: Vec::new(),
            ocr_lines: Vec::new(),
        },
        blocks: Vec::new(),
        external_refs: Vec::new(),
        children: Vec::new(),
        children_truncated: false,
    }
}

/// 跑一个文件、只要结局（eval-parse 用；不收集块与子文件）。
fn evaluate(
    worker: &Path,
    runtime: &Path,
    rel: &str,
    path: &Path,
    bytes: &[u8],
    passwords: &[String],
    worker_version: &mut String,
) -> Result<Outcome> {
    Ok(parse_file(ParseRequest {
        worker,
        runtime,
        rel,
        name: path,
        bytes,
        passwords,
        worker_version,
        collect: false,
        no_ocr: false,
    })?
    .case)
}

/// 一次评测的运行上下文（`parse_file` 建一次，改派到容器类时复用；`rel` 只用于报告，不含内容）。
struct Runner<'a> {
    worker: &'a Path,
    runtime: &'a Path,
    rel: &'a str,
    bytes: &'a [u8],
    passwords: &'a [String],
    worker_version: &'a mut String,
    collect: bool,
    no_ocr: bool,
}

impl Runner<'_> {
    /// 起一次 worker、走一遍会话、按结局分类。
    fn run(&mut self, kind: WorkerKind, hint: Option<String>, start: Instant) -> Result<Attempt> {
        let worker = self.worker;
        let runtime = self.runtime;
        let rel = self.rel;
        let bytes = self.bytes;
        let passwords = self.passwords;
        let failed = |note: String| Attempt {
            case: Case {
                rel: rel.to_string(),
                declared: String::new(),
                features: Vec::new(),
                class: Class::Failed,
                parser: "?".into(),
                kind: kind_name(&kind),
                detected: None,
                encoding: None,
                extension_mismatch: None,
                quality: Vec::new(),
                blocks: 0,
                children: 0,
                child_bytes: 0,
                gbk_children: 0,
                password_index: None,
                note: Some(note),
                millis: start.elapsed().as_millis(),
                ocr_truth: Vec::new(),
                ocr_lines: Vec::new(),
            },
            status: DoneStatus::Failed,
            family: None,
            ir: Collected::default(),
        };
        let candidates =
            if matches!(kind, WorkerKind::Container | WorkerKind::Pdf) && !passwords.is_empty() {
                Some(passwords.to_vec())
            } else {
                None
            };
        // 图片与 PDF 任务带 OCR 设置：预算给看门狗时限的九成（核心另有余量公式，这里只要不被看门狗先杀）；
        // 评测的 `--no-ocr` 时 PDF 不带 OCR（扫描页没有文字），图片在 `parse_file` 里已经跳过。
        let ocr = matches!(kind, WorkerKind::Image | WorkerKind::Pdf)
            .then(|| OcrSettings {
                enabled: true,
                threads: 2,
                budget_ms: u64::try_from(deadline(bytes.len() as u64).as_millis() / 10 * 9)
                    .unwrap_or(u64::MAX)
                    .max(1),
            })
            .filter(|_| !self.no_ocr);
        let task = Task {
            ocr,
            task_id: "01900000-0000-7000-8000-000000000001".into(),
            task_kind: TaskKind::Parse,
            input_len: bytes.len() as u64,
            input_sha256: hex(&Sha256::digest(bytes)),
            format_hint: hint,
            read_block: 65_536,
            limits: task_limits(bytes.len() as u64, kind.clone()),
            passwords: candidates,
            yara: None,
        };
        let run = match worker_call(
            worker,
            runtime,
            kind.clone(),
            &task,
            bytes,
            deadline(bytes.len() as u64),
            self.collect,
        ) {
            Ok(run) => run,
            Err(error) => return Ok(failed(error)),
        };
        if !run.done_seen {
            let reason = if run.killed {
                format!("超时（{} 秒）", deadline(bytes.len() as u64).as_secs())
            } else {
                format!("done 之前标准输出结束（退出码 {:?}）", run.code)
            };
            return Ok(failed(reason));
        }
        if run.code != Some(0) {
            return Ok(failed(format!("worker 退出码 {:?}（done 之后）", run.code)));
        }
        if run.stderr_bytes > 0 {
            return Ok(failed(format!(
                "worker 向标准错误写了 {} 字节",
                run.stderr_bytes
            )));
        }
        if self.worker_version.is_empty() {
            *self.worker_version = run.hello.worker_version.clone();
        }
        let done = run.done.expect("done 已收到");
        // 与核心的 check_done 同一组核对：子文件计数、带 IR 的结束方式下引用与 child 帧一一对应。
        if done.stats.children != run.children {
            return Ok(failed(format!(
                "done.stats.children = {}，收到 {} 个 child 帧",
                done.stats.children, run.children
            )));
        }
        if matches!(done.status, DoneStatus::Ok | DoneStatus::PasswordRequired)
            && run.child_refs != run.children
        {
            return Ok(failed(format!(
                "ir-refs 里的子文件引用 {} 个，child 帧 {} 个",
                run.child_refs, run.children
            )));
        }
        let class = match done.status {
            DoneStatus::Redirect | DoneStatus::Unsupported => Class::Unsupported,
            DoneStatus::Ok => {
                if fully_successful(&done.quality) {
                    Class::Success
                } else {
                    Class::Partial
                }
            }
            DoneStatus::PasswordRequired => Class::PasswordRequired,
            DoneStatus::ArchiveLimit => Class::ArchiveLimit,
            DoneStatus::Failed => Class::Failed,
        };
        let parser = match (&done.status, &run.head) {
            (DoneStatus::Redirect, _) => match done.redirect_to {
                Some(family) => format!("改派:{family:?}").to_ascii_lowercase(),
                None => "改派".into(),
            },
            (DoneStatus::Unsupported, None) => match done.redirect_to {
                Some(family) => format!("细分:{family:?}").to_ascii_lowercase(),
                None => "细分为暂不支持的格式".into(),
            },
            (_, Some(head)) => head.parser.id.clone(),
            _ => "?".into(),
        };
        let note = match (&done.status, class) {
            (DoneStatus::Redirect, _) => Some(format!("改派到 {:?}", done.redirect_to)),
            (DoneStatus::Unsupported, _) => Some(match done.redirect_to {
                Some(family) => format!("暂不支持：{family:?}"),
                None => "done.status = unsupported".into(),
            }),
            (DoneStatus::Failed, _) => {
                Some(format!("done.status = failed（质量 {:?}）", done.quality))
            }
            (DoneStatus::ArchiveLimit, _) => Some("done.status = archive_limit".into()),
            (DoneStatus::PasswordRequired, _) => {
                Some("done.status = password_required（没有可用口令）".into())
            }
            _ => None,
        };
        // 口令下标越界是协议违规（核心同一规则）。
        if let Some(index) = done.password_index {
            let count = task.passwords.as_ref().map_or(0, Vec::len);
            if usize::try_from(index).map_or(true, |index| index >= count) {
                return Ok(failed(format!(
                    "done.password_index = {index} 越界（候选口令 {count} 个）"
                )));
            }
        }
        let detected = run
            .head
            .as_ref()
            .map(|head| head.format.detected.clone())
            .or_else(|| {
                done.redirect_to
                    .map(|family| format!("{family:?}").to_ascii_lowercase())
            });
        Ok(Attempt {
            case: Case {
                rel: rel.to_string(),
                declared: String::new(),
                features: Vec::new(),
                class,
                parser,
                kind: kind_name(&kind),
                detected,
                encoding: run.head.as_ref().and_then(|head| head.format.encoding),
                extension_mismatch: run.head.as_ref().map(|head| head.format.extension_mismatch),
                quality: done.quality.clone(),
                blocks: u64::from(done.stats.blocks),
                children: u64::from(run.children),
                child_bytes: run.child_bytes,
                gbk_children: run.gbk_children,
                password_index: done.password_index,
                note,
                millis: start.elapsed().as_millis(),
                ocr_truth: Vec::new(),
                ocr_lines: run.ocr_lines,
            },
            status: done.status,
            family: done.redirect_to,
            ir: run.ir,
        })
    }
}

/// 扩展名提示：小写 ASCII 字母与数字、1–16 个字符（与核心给 `task.format_hint` 的规范化相同）；否则没有。
fn hint_of(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if (1..=16).contains(&ext.len())
        && ext
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
    {
        Some(ext)
    } else {
        None
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// 评测收集的块、外部引用与容器成员（`collect = false` 时为空，eval-parse 不付这份内存）。
#[derive(Default)]
struct Collected {
    /// 块与到达序号。
    blocks: Vec<(u32, WireBlock)>,
    external_refs: Vec<WireExternalRef>,
    /// `ir-refs` 里的子文件引用（按顺序与 `child` 帧一一对应，用来给子文件起名）。
    child_refs: Vec<ChildRef>,
    children: Vec<ParsedChild>,
    truncated_children: bool,
}

/// 评测收集子文件的字节上限（防御性上限：语料远小于它；超过后保留计数、不再留字节）。
const COLLECT_CHILD_BYTES_MAX: u64 = 256 * 1024 * 1024;
/// 评测收集子文件的个数上限。
const COLLECT_CHILDREN_MAX: u32 = 10_000;

/// 一次会话的原始结果。
struct RawRun {
    hello: Hello,
    head: Option<IrHead>,
    done: Option<Done>,
    done_seen: bool,
    code: Option<i32>,
    stderr_bytes: usize,
    killed: bool,
    /// 收到的 `child` 帧数与数据字节数（容器类）。
    children: u32,
    child_bytes: u64,
    /// 子文件名按 GB18030 解码的个数（ING-010）。
    gbk_children: u64,
    /// `ir-refs` 里的子文件引用数。
    child_refs: u32,
    /// OCR 识别出的行（`text_line`，来源 `ocr`），按出现顺序。
    ocr_lines: Vec<String>,
    /// 评测收集的块与子文件（`collect = false` 时为空）。
    ir: Collected,
}

#[derive(Clone, Copy)]
struct OutputMode {
    collect: bool,
    structure: bool,
}

/// 起 worker、送任务、按协议答复取数与子文件数据，收到 `done` 后等进程结束。
fn worker_call(
    worker: &Path,
    runtime: &Path,
    kind: WorkerKind,
    task: &Task,
    input: &[u8],
    deadline: Duration,
    collect: bool,
) -> std::result::Result<RawRun, String> {
    let structure = collect && kind == WorkerKind::Text;
    worker_call_with_mode(
        worker,
        runtime,
        kind,
        task,
        input,
        deadline,
        OutputMode { collect, structure },
    )
}

fn worker_call_with_mode(
    worker: &Path,
    runtime: &Path,
    kind: WorkerKind,
    task: &Task,
    input: &[u8],
    deadline: Duration,
    mode: OutputMode,
) -> std::result::Result<RawRun, String> {
    let collect = mode.collect;
    let Spawned {
        mut stdin,
        mut stdout,
        mut stderr,
        process,
    } = spawn_worker(worker, runtime, &kind, mode.structure)?;
    let stderr = std::thread::spawn(move || {
        let mut sink = Vec::new();
        stderr.read_to_end(&mut sink).unwrap_or(usize::MAX)
    });
    let killed = Arc::new(Mutex::new(false));
    let watchdog = {
        let process = process.clone();
        let killed = Arc::clone(&killed);
        std::thread::spawn(move || {
            let start = Instant::now();
            loop {
                if start.elapsed() > deadline {
                    *killed.lock().expect("锁") = true;
                    process.kill();
                    return;
                }
                if process.try_exit().ok().flatten().is_some() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        })
    };

    // 发任务（worker 在发完 hello 之后等它；先写进去，管道会缓冲）
    let task_bytes =
        serde_json::to_vec(task).map_err(|error| format!("序列化任务失败：{error}"))?;
    let _ = send_frame(&mut stdin, FrameKind::Task, &task_bytes);

    let mut hello = None;
    let mut head = None;
    let mut done = None;
    let mut done_seen = false;
    let mut charged = 0_u64;
    // 子文件：`child` 帧声明长度，其后的数据帧合计恰好这么多字节；`child_data` 里 worker 也可以取数
    // （sandbox.md 第 8.4 节的 child_reading），所以 `read` 任何时候都照常答复。
    let mut child_count = 0_u32;
    let mut child_bytes = 0_u64;
    let mut gbk_children = 0_u64;
    let mut child_refs = 0_u32;
    let mut ocr_lines: Vec<String> = Vec::new();
    let mut open_child: Option<u64> = None;
    let mut collected = Collected::default();
    // 正在收集字节的子文件（下标，字节）；不在收集或这个子文件超过收集上限时为空。
    let mut collect_child: Option<(u32, Vec<u8>)> = None;
    let mut collect_bytes: u64 = 0;
    let mut fault: Option<String> = None;
    while let Some((frame_kind, payload)) = recv_frame(&mut stdout) {
        match frame_kind {
            FrameKind::Hello => {
                if hello.is_some() {
                    fault = Some("重复的 hello 帧".into());
                    break;
                }
                match serde_json::from_slice::<Hello>(&payload) {
                    Ok(value) => hello = Some(value),
                    Err(_) => {
                        fault = Some("hello 不合契约".into());
                        break;
                    }
                }
            }
            FrameKind::IrHead => {
                if head.is_some() || done_seen {
                    fault = Some("重复或过晚的 ir-head 帧".into());
                    break;
                }
                match serde_json::from_slice::<IrHead>(&payload) {
                    Ok(value) => head = Some(value),
                    Err(_) => {
                        fault = Some("ir-head 不合契约".into());
                        break;
                    }
                }
            }
            FrameKind::IrBlocks => match serde_json::from_slice::<IrBlocks>(&payload) {
                Ok(batch) => {
                    if collect {
                        // 与核心的检查一致：`first` 是此前已收到的块数，父块只能指向更早的块。
                        let expected = collected.blocks.len() as u32;
                        if batch.first != expected
                            || batch.blocks.iter().enumerate().any(|(offset, block)| {
                                let seq = expected.saturating_add(offset as u32);
                                block.parent.is_some_and(|parent| parent >= seq)
                            })
                        {
                            fault = Some("ir-blocks 的 first 或 parent 不连续".into());
                            break;
                        }
                    }
                    let first = batch.first;
                    let mut offset = 0_u32;
                    for block in batch.blocks {
                        if matches!(block.kind, BlockKind::TextLine)
                            && block.origin == TextOrigin::Ocr
                        {
                            ocr_lines.push(block.text.clone());
                        }
                        if collect {
                            collected.blocks.push((first.saturating_add(offset), block));
                        }
                        offset = offset.saturating_add(1);
                    }
                }
                Err(_) => {
                    fault = Some("ir-blocks 不合契约".into());
                    break;
                }
            },
            FrameKind::IrRefs => match serde_json::from_slice::<IrRefs>(&payload) {
                Ok(refs) => {
                    child_refs = child_refs
                        .saturating_add(u32::try_from(refs.children.len()).unwrap_or(u32::MAX));
                    gbk_children = gbk_children.saturating_add(
                        refs.children
                            .iter()
                            .filter(|child| child.name_encoding == Some(NameEncoding::Gb18030))
                            .count() as u64,
                    );
                    if collect {
                        collected.child_refs.extend(refs.children);
                        collected.external_refs.extend(refs.external_refs);
                    }
                }
                Err(_) => {
                    fault = Some("ir-refs 不合契约".into());
                    break;
                }
            },
            FrameKind::Child => {
                if open_child.is_some() {
                    fault = Some("上一个子文件的数据还没传完就来了新的 child 帧".into());
                    break;
                }
                let Ok(header) = serde_json::from_slice::<ChildHeader>(&payload) else {
                    fault = Some("child 不合契约".into());
                    break;
                };
                if header.index != child_count {
                    fault = Some(format!(
                        "child.index = {}，应为 {child_count}",
                        header.index
                    ));
                    break;
                }
                child_count += 1;
                if child_count > task.limits.max_children {
                    fault = Some(format!("子文件数超过限额 {}", task.limits.max_children));
                    break;
                }
                let allowed = task.limits.max_child_bytes.saturating_sub(child_bytes);
                if header.size > allowed {
                    fault = Some(format!(
                        "子文件声明 {} 字节，超出剩余额度 {allowed}",
                        header.size
                    ));
                    break;
                }
                if header.size > 0 {
                    open_child = Some(header.size);
                }
                if collect {
                    let fits = child_count <= COLLECT_CHILDREN_MAX
                        && collect_bytes.saturating_add(header.size) <= COLLECT_CHILD_BYTES_MAX;
                    if !fits {
                        collected.truncated_children = true;
                    } else if header.size == 0 {
                        collected.children.push(ParsedChild {
                            index: header.index,
                            name: String::new(),
                            bytes: Vec::new(),
                        });
                    } else {
                        collect_bytes = collect_bytes.saturating_add(header.size);
                        let reserve = usize::try_from(header.size.min(1024 * 1024)).unwrap_or(0);
                        collect_child = Some((header.index, Vec::with_capacity(reserve)));
                    }
                }
            }
            FrameKind::Data => {
                let Some(remaining) = open_child else {
                    fault = Some("不在 child_data 里却收到数据帧".into());
                    break;
                };
                let len = payload.len() as u64;
                if len > remaining {
                    fault = Some(format!("子文件数据帧 {len} 字节，超过剩余 {remaining}"));
                    break;
                }
                child_bytes = child_bytes.saturating_add(len);
                open_child = (remaining > len).then_some(remaining - len);
                if let Some((_, bytes)) = &mut collect_child {
                    bytes.extend_from_slice(&payload);
                }
                if open_child.is_none()
                    && let Some((index, bytes)) = collect_child.take()
                {
                    collected.children.push(ParsedChild {
                        index,
                        name: String::new(),
                        bytes,
                    });
                }
            }
            FrameKind::Read => {
                let Ok(read) = serde_json::from_slice::<ReadRequest>(&payload) else {
                    fault = Some("read 不合契约".into());
                    break;
                };
                let end = read.offset.saturating_add(u64::from(read.len));
                if end > input.len() as u64 {
                    fault = Some("read 越出输入范围".into());
                    break;
                }
                let block = u64::from(task.read_block);
                charged = charged.saturating_add(
                    ((end - 1) / block - read.offset / block + 1).saturating_mul(block),
                );
                if charged > task.limits.read_quota {
                    fault = Some("取数超过配额".into());
                    break;
                }
                if send_frame(
                    &mut stdin,
                    FrameKind::Data,
                    &input[read.offset as usize..end as usize],
                )
                .is_err()
                {
                    fault = Some("写数据帧失败".into());
                    break;
                }
            }
            // OCR 缓存的协商（ADR-0038 D86）：评测没有缓存，答复“全不命中”、不续期（预算就是任务给的）。
            FrameKind::OcrPlan => {
                if serde_json::from_slice::<OcrPlan>(&payload).is_err() {
                    fault = Some("ocr-plan 不合契约".into());
                    break;
                }
                let budget_ms = task.ocr.map_or(0, |ocr| ocr.budget_ms);
                let reply = OcrCacheReply {
                    per_item_ms: 0,
                    max_budget_ms: budget_ms,
                    hits: Vec::new(),
                };
                let bytes = serde_json::to_vec(&reply).expect("序列化 ocr-cache");
                if send_frame(&mut stdin, FrameKind::OcrCache, &bytes).is_err() {
                    fault = Some("写 ocr-cache 帧失败".into());
                    break;
                }
            }
            FrameKind::Done => {
                match serde_json::from_slice::<Done>(&payload) {
                    Ok(value) => {
                        done = Some(value);
                        done_seen = true;
                    }
                    Err(_) => fault = Some("done 不合契约".into()),
                }
                break;
            }
            other => {
                fault = Some(format!("不该出现的帧 {other:?}"));
                break;
            }
        }
    }
    if let Some(remaining) = open_child {
        fault = Some(format!("done 之前子文件还差 {remaining} 字节"));
    }
    if let Some(fault) = fault {
        return Err(fault);
    }
    drop(stdin);
    let mut rest = Vec::new();
    let _ = stdout.read_to_end(&mut rest);
    let stderr_bytes = stderr.join().unwrap_or(usize::MAX);
    let code = loop {
        if let Some(code) = process.try_exit().expect("等待") {
            break code;
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    watchdog.join().expect("看门狗");
    let killed = *killed.lock().expect("锁");
    if mode.structure
        && hello.is_none()
        && code == Some(clairmap_contracts::worker::exit_code::ARGS_INVALID)
    {
        return worker_call_with_mode(
            worker,
            runtime,
            kind,
            task,
            input,
            deadline,
            OutputMode {
                collect,
                structure: false,
            },
        );
    }
    // 子文件名来自 `ir-refs`，与 `child` 帧按顺序一一对应（协议保证）；给收集到的子文件补上名字。
    for child in &mut collected.children {
        if let Some(reference) = collected.child_refs.get(child.index as usize) {
            child.name = reference.name.clone();
        }
    }
    // 没有 hello 时带上退出码：worker 启动自检失败用的是契约登记的保留退出码，据此能看出是哪一步。退出码不含资料内容。
    let hello = hello.ok_or_else(|| match code {
        Some(code) => format!("没有收到 hello（worker 退出码 {code}）"),
        None => "没有收到 hello（worker 被信号结束）".to_owned(),
    })?;
    Ok(RawRun {
        hello,
        head,
        done,
        done_seen,
        code,
        stderr_bytes,
        killed,
        children: child_count,
        child_bytes,
        gbk_children,
        child_refs,
        ocr_lines,
        ir: collected,
    })
}

/// 去掉全部空白后的字符序列（OCR 的空格与换行不可靠，按字符比）。
fn ocr_chars(lines: &[String]) -> Vec<char> {
    lines
        .iter()
        .flat_map(|line| line.chars())
        .filter(|ch| !ch.is_whitespace())
        .collect()
}

/// 按 Unicode 字符的编辑距离（插入、删除、替换各算 1）。两行滚动数组，内存与较短一侧成正比。
fn edit_distance(a: &[char], b: &[char]) -> usize {
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    let mut previous: Vec<usize> = (0..=short.len()).collect();
    let mut current = vec![0_usize; short.len() + 1];
    for (i, lc) in long.iter().enumerate() {
        current[0] = i + 1;
        for (j, sc) in short.iter().enumerate() {
            let substitute = previous[j] + usize::from(lc != sc);
            current[j + 1] = substitute.min(previous[j + 1] + 1).min(current[j] + 1);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[short.len()]
}

/// 一个文件的 OCR 比对：（编辑距离，真值字符数）。距离按真值长度封顶（准确率不低于 0）。单侧至多比
/// [`OCR_COMPARE_MAX_CHARS`] 个字符（超出的截掉，报告里注明）。
fn ocr_score(truth: &[String], recognized: &[String]) -> (usize, usize) {
    let mut truth = ocr_chars(truth);
    let mut recognized = ocr_chars(recognized);
    truth.truncate(OCR_COMPARE_MAX_CHARS);
    recognized.truncate(OCR_COMPARE_MAX_CHARS);
    let distance = edit_distance(&truth, &recognized).min(truth.len());
    (distance, truth.len())
}

/// 单个文件 OCR 比对的字符上限（编辑距离是平方复杂度）。
const OCR_COMPARE_MAX_CHARS: usize = 20_000;

/// D80 的 OCR 目标（用户 2026-12-05 定）：独立图片的合计字符准确率与中文字符准确率都不低于这个百分数。
const OCR_TARGET_PERCENT: f64 = 90.0;

/// 是否达到 D80 的 OCR 目标。参数是合计与中文各自的（编辑距离，真值字符数）；没有中文真值时只看合计，
/// 没有任何真值时无法判定（`None`）。
fn ocr_meets_target(total: (usize, usize), han: (usize, usize)) -> Option<bool> {
    let rate = |(distance, chars): (usize, usize)| {
        (chars > 0).then_some((1.0 - distance as f64 / chars as f64) * 100.0)
    };
    let total = rate(total)?;
    Some(total >= OCR_TARGET_PERCENT && rate(han).is_none_or(|han| han >= OCR_TARGET_PERCENT))
}

/// 报告里按字符类别拆开时算“中文”的字符：CJK 统一表意文字（基本区、扩展 A、兼容区）。中文标点不算，归“其余”。
fn is_han(ch: char) -> bool {
    matches!(ch, '\u{4E00}'..='\u{9FFF}' | '\u{3400}'..='\u{4DBF}' | '\u{F900}'..='\u{FAFF}')
}

/// 按字符类别拆开的比对：`[中文, 其余]` 各一个（编辑距离，真值字符数）。真值与识别结果都先只留这一类字符再比，
/// 看的是这一类字符认得准不准（PRS-009 的中文基线；ADR-0037 实现回写）；距离同样按这一类的真值长度封顶。
fn ocr_score_by_class(truth: &[String], recognized: &[String]) -> [(usize, usize); 2] {
    let truth = ocr_chars(truth);
    let recognized = ocr_chars(recognized);
    [true, false].map(|han| {
        let keep = |chars: &[char]| -> Vec<char> {
            chars
                .iter()
                .copied()
                .filter(|ch| is_han(*ch) == han)
                .take(OCR_COMPARE_MAX_CHARS)
                .collect()
        };
        let (truth, recognized) = (keep(&truth), keep(&recognized));
        (
            edit_distance(&truth, &recognized).min(truth.len()),
            truth.len(),
        )
    })
}

fn send_frame(stdin: &mut impl Write, kind: FrameKind, payload: &[u8]) -> std::io::Result<()> {
    let header = FrameHeader {
        kind,
        len: u32::try_from(payload.len()).expect("长度"),
    };
    stdin.write_all(&header.encode())?;
    stdin.write_all(payload)?;
    stdin.flush()
}

fn recv_frame(stdout: &mut impl Read) -> Option<(FrameKind, Vec<u8>)> {
    let mut raw = [0_u8; FrameHeader::LEN];
    read_exact_or_eof(stdout, &mut raw)?;
    let header = FrameHeader::decode(raw, MAX_FRAME_BYTES).ok()?;
    let mut payload = vec![0_u8; header.len as usize];
    read_exact_or_eof(stdout, &mut payload)?;
    Some((header.kind, payload))
}

fn read_exact_or_eof(stdout: &mut impl Read, buf: &mut [u8]) -> Option<()> {
    let mut got = 0;
    while got < buf.len() {
        match stdout.read(&mut buf[got..]) {
            Ok(0) => return None,
            Ok(n) => got += n,
            Err(_) => return None,
        }
    }
    Some(())
}

/// 声明为文本 / 配置 / 表格格式（本切片能解析的族）的 manifest 格式名。被改派说明标注或资料有问题。
const COVERED_FORMATS: &[&str] = &[
    "txt",
    "text",
    "log",
    "out",
    "err",
    "md",
    "markdown",
    "conf",
    "cfg",
    "cnf",
    "ini",
    "json",
    "yaml",
    "yml",
    "toml",
    "xml",
    "plist",
    "properties",
    "env",
    "csv",
    "tsv",
    "netdev",
    "noext",
    "rst",
    "adoc",
    "html",
    "reg",
    "rdp",
    "xsh",
    "bat",
    "ps1",
    "cmd",
    "vbs",
    "pem",
    "known_hosts",
    "key_pem",
    "key_openssh",
    "tf",
    "tfvars",
    "tfstate",
    "har",
    "ipynb",
    "vue",
    "tsx",
    "py",
    "rs",
    "js",
    "ts",
    "go",
    "java",
    "c",
    "h",
    "cpp",
    "cs",
    "rb",
    "php",
    "sql",
    "sh",
    "bash",
    "lua",
    "pl",
    "r",
    "swift",
    "kt",
    // 切片 5 的容器类与更多 Rust 解析器（ADR-0036 D60、D66、D70）
    "zip",
    "7z",
    "rar",
    "tar",
    "gz",
    "tgz",
    "taz",
    "bz2",
    "tbz",
    "tbz2",
    "xz",
    "txz",
    "jar",
    "war",
    "ear",
    "epub",
    "xlsx",
    "xlsm",
    "xlsb",
    "xls",
    "xlt",
    "et",
    "ods",
    "eml",
    "msg",
    "mht",
    "mhtml",
    "drawio",
    "dio",
    "vsdx",
    "ofd",
    "cer",
    "crt",
    "der",
    "jks",
    "jceks",
    "p12",
    "pfx",
    "ppk",
    "ssh_pub",
    "authorized_keys",
    "kdbx",
    "ovpn",
    "wireguard",
    "ssh_config",
    "tnsnames",
    "odbc_ini",
    "evtx",
    // 切片 6 的图片（ADR-0037 D71）
    "png",
    "jpg",
    "jpeg",
    "bmp",
    "gif",
    "tif",
    "tiff",
    "webp",
];

impl Report {
    /// OCR 一节（见模块文档的“OCR 指标”）。只有计数、路径与准确率，不含识别出的文字（红线 1）。
    fn describe_ocr(&self) -> String {
        let mut out = String::from("\n## OCR（字符准确率，ADR-0037；PRS-009）\n\n");
        let with_truth: Vec<&Case> = self
            .cases
            .iter()
            .filter(|case| !case.ocr_truth.is_empty())
            .collect();
        let images: Vec<&Case> = with_truth
            .iter()
            .copied()
            .filter(|case| case.kind == "image")
            .collect();
        out.push_str(&format!(
            "- 模型：{}\n",
            if self.ocr_models {
                "已给（--ocr-models），图片真的做 OCR"
            } else {
                "没给 --ocr-models：OCR 降级为不可用，下面不评测准确率"
            }
        ));
        let pdfs: Vec<&Case> = with_truth
            .iter()
            .copied()
            .filter(|case| case.kind == "pdf")
            .collect();
        out.push_str(&format!(
            "- 有 OCR 真值（manifest 的 ocr_text）的文件 {} 个：独立图片 {} 个，PDF {} 个；评测里没有 OCR 路径的 {} 个（docx、pptx 里的嵌入截图由核心展开成子文件后才识别，评测不展开子文件）\n",
            with_truth.len(),
            images.len(),
            pdfs.len(),
            with_truth.len() - images.len() - pdfs.len()
        ));
        if self.ocr_models && !pdfs.is_empty() {
            // PDF 的 OCR 行来自扫描页、乱码页的整页识别与页面图片（ADR-0038 D85）；真值也含电子版页上的字时这里偏低。
            // 不计入下面图片的合计与 D80 的判定。
            let (distance, chars) = pdfs.iter().fold((0_usize, 0_usize), |acc, case| {
                let (distance, chars) = ocr_score(&case.ocr_truth, &case.ocr_lines);
                (acc.0 + distance, acc.1 + chars)
            });
            let rate = if chars == 0 {
                "—".to_string()
            } else {
                format!("{:.1}%", (1.0 - distance as f64 / chars as f64) * 100.0)
            };
            out.push_str(&format!(
                "- PDF 的 OCR 行（扫描页与页面图片，ADR-0038 D85；不计入下表的合计与判定）：{} 个文件，真值字符 {chars}，编辑距离 {distance}，字符准确率 {rate}\n",
                pdfs.len()
            ));
        }
        if !self.ocr_models || images.is_empty() {
            return out;
        }
        let mut by_format: BTreeMap<&str, (u64, usize, usize)> = BTreeMap::new();
        let mut scored: Vec<(f64, &str)> = Vec::new();
        let (mut distance_total, mut chars_total) = (0_usize, 0_usize);
        // [中文, 其余] 各自的（编辑距离，真值字符数）合计
        let mut by_class = [(0_usize, 0_usize); 2];
        for case in &images {
            for (total, (distance, chars)) in by_class
                .iter_mut()
                .zip(ocr_score_by_class(&case.ocr_truth, &case.ocr_lines))
            {
                total.0 += distance;
                total.1 += chars;
            }
            let (distance, chars) = ocr_score(&case.ocr_truth, &case.ocr_lines);
            let entry = by_format.entry(case.declared.as_str()).or_default();
            entry.0 += 1;
            entry.1 += chars;
            entry.2 += distance;
            distance_total += distance;
            chars_total += chars;
            if chars > 0 {
                scored.push((1.0 - distance as f64 / chars as f64, case.rel.as_str()));
            }
        }
        let accuracy = |distance: usize, chars: usize| -> String {
            if chars == 0 {
                "—".to_string()
            } else {
                format!("{:.1}%", (1.0 - distance as f64 / chars as f64) * 100.0)
            }
        };
        out.push_str(
            "\n| 格式 | 文件数 | 真值字符 | 编辑距离 | 字符准确率 |\n|---|---:|---:|---:|---:|\n",
        );
        for (format, (files, chars, distance)) in &by_format {
            out.push_str(&format!(
                "| {} | {files} | {chars} | {distance} | {} |\n",
                escape_cell(format),
                accuracy(*distance, *chars)
            ));
        }
        out.push_str(&format!(
            "| 合计 | {} | {chars_total} | {distance_total} | {} |\n",
            images.len(),
            accuracy(distance_total, chars_total)
        ));
        out.push_str(
            "\n按字符类别（真值与识别结果都只留这一类字符再比；中文 = CJK 统一表意文字，标点归“其余”）：\n\n\
             | 类别 | 真值字符 | 编辑距离 | 字符准确率 |\n|---|---:|---:|---:|\n",
        );
        for (label, (distance, chars)) in ["中文", "其余（字母、数字、标点等）"]
            .into_iter()
            .zip(by_class)
        {
            out.push_str(&format!(
                "| {label} | {chars} | {distance} | {} |\n",
                accuracy(distance, chars)
            ));
        }
        out.push_str(&format!(
            "\n目标（D80，用户 2026-12-05 定：合计与中文字符准确率都 ≥ {OCR_TARGET_PERCENT:.0}%）：{}\n",
            match ocr_meets_target((distance_total, chars_total), by_class[0]) {
                Some(true) => "达标",
                Some(false) => "未达标",
                None => "无法判定（没有真值）",
            }
        ));
        scored.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(b.1)));
        if !scored.is_empty() {
            out.push_str("\n准确率最低的文件：\n\n");
            for (rate, rel) in scored.iter().take(10) {
                out.push_str(&format!("- `{rel}`：{:.1}%\n", rate * 100.0));
            }
        }
        out
    }

    /// 渲染成 Markdown 报告。
    pub fn describe(&self) -> String {
        let mut out = String::new();
        let mut by_format: BTreeMap<&str, Tally> = BTreeMap::new();
        let mut by_parser: BTreeMap<&str, Tally> = BTreeMap::new();
        let mut by_kind: BTreeMap<&str, Tally> = BTreeMap::new();
        let mut quality: BTreeMap<&str, u64> = BTreeMap::new();
        let mut mismatches: Vec<String> = Vec::new();
        let mut observations: Vec<String> = Vec::new();
        let mut failures: Vec<String> = Vec::new();
        let mut total = Tally::default();
        for case in &self.cases {
            let annotated_non_utf8 = case
                .features
                .iter()
                .any(|feature| feature == "non_utf8_encoding");
            by_format
                .entry(case.declared.as_str())
                .or_default()
                .add(case, annotated_non_utf8);
            by_parser
                .entry(case.parser.as_str())
                .or_default()
                .add(case, annotated_non_utf8);
            by_kind
                .entry(case.kind)
                .or_default()
                .add(case, annotated_non_utf8);
            total.add(case, false);
            for flag in &case.quality {
                *quality.entry(flag_name(*flag)).or_insert(0_u64) += 1;
            }
            if annotated_non_utf8 {
                match (case.class, case.encoding) {
                    (
                        Class::Success
                        | Class::Partial
                        | Class::PasswordRequired
                        | Class::ArchiveLimit,
                        Some(encoding),
                    ) if encoding != TextEncoding::Utf8 => {}
                    (
                        Class::Success
                        | Class::Partial
                        | Class::PasswordRequired
                        | Class::ArchiveLimit,
                        Some(encoding),
                    ) => mismatches.push(format!(
                        "编码不符：`{}`（声明 {}，标注 non_utf8_encoding，判定 {}）",
                        case.rel,
                        case.declared,
                        encoding_name(encoding)
                    )),
                    (
                        Class::Success
                        | Class::Partial
                        | Class::PasswordRequired
                        | Class::ArchiveLimit,
                        None,
                    ) => observations.push(format!(
                        "编码无法核对：`{}`（声明 {}，标注 non_utf8_encoding，没有编码判定）",
                        case.rel, case.declared
                    )),
                    _ => observations.push(format!(
                        "编码无法核对：`{}`（声明 {}，标注 non_utf8_encoding，结局 {}）",
                        case.rel,
                        case.declared,
                        case.class.name()
                    )),
                }
            } else if let (
                Class::Success | Class::Partial | Class::PasswordRequired | Class::ArchiveLimit,
                Some(encoding),
            ) = (case.class, case.encoding)
                && encoding != TextEncoding::Utf8
            {
                observations.push(format!(
                    "编码未标注：`{}`（声明 {}，判定 {}，manifest 没有 non_utf8_encoding）",
                    case.rel,
                    case.declared,
                    encoding_name(encoding)
                ));
            }
            let annotated_gbk = case
                .features
                .iter()
                .any(|feature| feature == "gbk_filename");
            if annotated_gbk
                && matches!(
                    case.class,
                    Class::Success | Class::Partial | Class::PasswordRequired | Class::ArchiveLimit
                )
                && case.gbk_children == 0
            {
                mismatches.push(format!(
                    "GBK 成员名未识别：`{}`（声明 {}，manifest 标注 gbk_filename，解析器 {}）",
                    case.rel, case.declared, case.parser
                ));
            }
            if !annotated_gbk && case.gbk_children > 0 {
                observations.push(format!(
                    "成员名按 GB18030 解码但未标注：`{}`（声明 {}，{} 个）",
                    case.rel, case.declared, case.gbk_children
                ));
            }
            let annotated_mismatch = case
                .features
                .iter()
                .any(|feature| feature == "extension_mismatch");
            match (annotated_mismatch, case.class, case.extension_mismatch) {
                (true, Class::Success | Class::Partial, Some(false)) => mismatches.push(format!(
                    "扩展名不符未标记：`{}`（声明 {}，manifest 标注 extension_mismatch）",
                    case.rel, case.declared
                )),
                (true, Class::Unsupported, _) => observations.push(format!(
                    "扩展名不符无法核对：`{}`（声明 {}，改派到别的族，本切片没有该族的解析器）",
                    case.rel, case.declared
                )),
                (false, Class::Success | Class::Partial, Some(true)) => observations.push(format!(
                    "扩展名不符未标注：`{}`（声明 {}，识别出的是别的族，manifest 没有 extension_mismatch）",
                    case.rel, case.declared
                )),
                _ => {}
            }
            if COVERED_FORMATS.contains(&case.declared.as_str()) && case.class == Class::Unsupported
            {
                mismatches.push(format!(
                    "声明为可解析格式却改派：`{}`（声明 {} → {}）",
                    case.rel, case.declared, case.parser
                ));
            }
            if case.class == Class::Failed {
                failures.push(format!(
                    "解析失败：`{}`（声明 {}，解析器 {}，{}）",
                    case.rel,
                    case.declared,
                    case.parser,
                    case.note.as_deref().unwrap_or("没有说明")
                ));
            }
        }

        out.push_str("# 解析评测（cargo xtask eval-parse）\n\n");
        out.push_str(&format!(
            "- worker：`{}`（版本 {}）\n",
            self.worker.display(),
            self.worker_version
        ));
        out.push_str(&format!("- 语料：`{}`\n", self.corpus.display()));
        out.push_str(&format!(
            "- 文件：{} 个；用时 {:.1} 秒\n",
            self.cases.len(),
            self.elapsed.as_secs_f64()
        ));
        out.push_str(&format!(
            "- 候选口令：{} 个（内容不输出）\n",
            self.password_candidates
        ));
        let kinds: Vec<String> = by_kind
            .iter()
            .map(|(kind, tally)| format!("{kind} {} 个", tally.files))
            .collect();
        out.push_str(&format!("- 种类：{}\n\n", kinds.join("，")));

        out.push_str("## 汇总（D59 暂定目标：完全成功率 ≥ 90%，不失败率 ≥ 99%）\n\n");
        out.push_str(
            "| 口径 | 分母 | 成功 | partial | 需要口令 | archive_limit | failed | 完全成功率 | 不失败率 | 判定 |\n",
        );
        out.push_str("|---|---:|---:|---:|---:|---:|---:|---:|---:|---|\n");
        out.push_str(&format!(
            "| 全部已登记解析器处理 | {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
            total.judged(),
            total.success,
            total.partial,
            total.password_required,
            total.archive_limit,
            total.failed,
            rate_cell(total.success_rate()),
            rate_cell(total.non_failure_rate()),
            target_cell(total.reaches_target()),
        ));
        out.push_str(&format!(
            "| 不含“需要口令” | {} | {} | {} | — | {} | {} | {} | {} | {} |\n",
            total.judged_without_passwords(),
            total.success,
            total.partial,
            total.archive_limit,
            total.failed,
            rate_cell(total.success_rate_without_passwords()),
            rate_cell(total.non_failure_rate_without_passwords()),
            target_cell(
                total
                    .success_rate_without_passwords()
                    .zip(total.non_failure_rate_without_passwords())
                    .map(|(success, non_failure)| success >= 90.0 && non_failure >= 99.0)
            ),
        ));
        out.push_str(&format!(
            "\n`unsupported` 的 {} 个文件（改派或本切片暂不支持）不计入分母。\n\n",
            total.unsupported
        ));

        out.push_str("## 按格式\n\n");
        out.push_str(
            "| 格式 | 文件数 | 成功 | partial | 需要口令 | archive_limit | failed | unsupported | 子文件 | 块数 | 完全成功率 | 不失败率 | 不失败率达 100% | 编码符合/核对 | GBK 成员名 |\n",
        );
        out.push_str("|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|---|---|\n");
        for (format, tally) in &by_format {
            out.push_str(&format!(
                "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
                escape_cell(format),
                tally.files,
                tally.success,
                tally.partial,
                tally.password_required,
                tally.archive_limit,
                tally.failed,
                tally.unsupported,
                tally.children,
                tally.blocks,
                rate_cell(tally.success_rate()),
                rate_cell(tally.non_failure_rate()),
                target_cell(tally.format_has_no_failures()),
                tally.encoding_cell(),
                tally.gbk_cell()
            ));
        }

        out.push_str("\n## 按解析器\n\n");
        out.push_str(
            "| 解析器 | 文件数 | 成功 | partial | 需要口令 | archive_limit | failed | unsupported | 子文件 | 块数 |\n",
        );
        out.push_str("|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|\n");
        for (parser, tally) in &by_parser {
            out.push_str(&format!(
                "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
                escape_cell(parser),
                tally.files,
                tally.success,
                tally.partial,
                tally.password_required,
                tally.archive_limit,
                tally.failed,
                tally.unsupported,
                tally.children,
                tally.blocks
            ));
        }

        out.push_str("\n## 按种类\n\n");
        out.push_str("| 种类 | 文件数 | 成功 | partial | 需要口令 | archive_limit | failed | unsupported | 子文件 |\n");
        out.push_str("|---|---:|---:|---:|---:|---:|---:|---:|---:|\n");
        for (kind, tally) in &by_kind {
            out.push_str(&format!(
                "| {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
                escape_cell(kind),
                tally.files,
                tally.success,
                tally.partial,
                tally.password_required,
                tally.archive_limit,
                tally.failed,
                tally.unsupported,
                tally.children
            ));
        }

        // 部分成功也保留原因，但不扣格式的不失败率。
        let incomplete: Vec<&str> = by_format
            .iter()
            .filter(|(_, tally)| tally.judged() > tally.success)
            .map(|(format, _)| *format)
            .collect();
        out.push_str(&self.describe_ocr());
        out.push_str("\n## 部分成功或失败的格式原因\n\n");
        if incomplete.is_empty() {
            out.push_str("没有。\n");
        } else {
            for format in incomplete {
                let mut reasons: BTreeMap<String, u64> = BTreeMap::new();
                let mut unsupported = 0_u64;
                for case in &self.cases {
                    if case.declared != format || case.class == Class::Success {
                        if case.declared == format && case.class == Class::Unsupported {
                            unsupported += 1;
                        }
                        continue;
                    }
                    let reason = match case.class {
                        Class::Partial => {
                            let flags: Vec<&str> =
                                case.quality.iter().map(|flag| flag_name(*flag)).collect();
                            format!("partial（{}）", flags.join("、"))
                        }
                        Class::PasswordRequired => "需要口令（没有可用候选口令）".into(),
                        Class::ArchiveLimit => "archive_limit（炸弹判定）".into(),
                        Class::Failed => {
                            let note = case.note.as_deref().unwrap_or("没有说明");
                            let note: String = note.chars().take(80).collect();
                            format!("failed（{note}）")
                        }
                        Class::Unsupported | Class::Success => continue,
                    };
                    *reasons.entry(reason).or_insert(0) += 1;
                }
                let mut reasons: Vec<(String, u64)> = reasons.into_iter().collect();
                reasons.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                let text = reasons
                    .iter()
                    .take(5)
                    .map(|(reason, count)| format!("{reason} ×{count}"))
                    .collect::<Vec<_>>()
                    .join("；");
                out.push_str(&format!(
                    "- `{format}`：{text}{}\n",
                    if unsupported > 0 {
                        format!("；另外 {unsupported} 个暂不支持（不计入）")
                    } else {
                        String::new()
                    }
                ));
            }
            out.push('\n');
        }

        out.push_str("## 容器类的子文件\n\n");
        let with_children = self.cases.iter().filter(|case| case.children > 0).count();
        let total_children: u64 = self.cases.iter().map(|case| case.children).sum();
        let total_child_bytes: u64 = self.cases.iter().map(|case| case.child_bytes).sum();
        let unlocked = self
            .cases
            .iter()
            .filter(|case| case.password_index.is_some())
            .count();
        out.push_str(&format!(
            "- 回传了子文件的容器：{with_children} 个；子文件合计 {total_children} 个、{total_child_bytes} 字节\n"
        ));
        if self.password_candidates > 0 {
            out.push_str(&format!(
                "- 用候选口令解开的容器：{unlocked} 个（下标不列，口令内容不输出）\n"
            ));
        }
        let mut top: Vec<&Case> = self.cases.iter().filter(|case| case.children > 0).collect();
        top.sort_by_key(|case| std::cmp::Reverse(case.children));
        if !top.is_empty() {
            out.push_str("- 成员最多的容器：");
            let items: Vec<String> = top
                .iter()
                .take(5)
                .map(|case| format!("`{}`（{} 个）", case.rel, case.children))
                .collect();
            out.push_str(&items.join("、"));
            out.push('\n');
        }

        let mut detected: BTreeMap<&str, u64> = BTreeMap::new();
        for case in &self.cases {
            if let Some(name) = case.detected.as_deref() {
                *detected.entry(name).or_insert(0) += 1;
            }
        }
        out.push_str("\n## 识别结果分布\n\n");
        if detected.is_empty() {
            out.push_str("没有识别结果。\n");
        } else {
            out.push_str("| detected | 文件数 |\n|---|---:|\n");
            for (name, count) in &detected {
                out.push_str(&format!("| {} | {count} |\n", escape_cell(name)));
            }
        }

        out.push_str("\n## 质量标记分布\n\n");
        if quality.is_empty() {
            out.push_str("没有质量标记。\n");
        } else {
            for (flag, count) in &quality {
                out.push_str(&format!("- `{flag}`：{count} 个文件\n"));
            }
        }

        out.push_str("\n## 标注不符\n\n");
        if mismatches.is_empty() {
            out.push_str("没有。\n");
        } else {
            for line in &mismatches {
                out.push_str(&format!("- {line}\n"));
            }
        }

        out.push_str("\n## 观察（未标注或无法核对，不算错误）\n\n");
        if observations.is_empty() {
            out.push_str("没有。\n");
        } else {
            out.push_str(&format!("共 {} 条。\n\n", observations.len()));
            for line in &observations {
                out.push_str(&format!("- {line}\n"));
            }
        }

        let mut partial_files: Vec<&Case> = self
            .cases
            .iter()
            .filter(|case| !case.quality.is_empty())
            .collect();
        partial_files.sort_by_key(|case| case.rel.as_str());
        out.push_str("\n## 带质量标记的文件\n\n");
        if partial_files.is_empty() {
            out.push_str("没有。\n");
        } else {
            for case in &partial_files {
                let flags: Vec<&str> = case.quality.iter().map(|flag| flag_name(*flag)).collect();
                out.push_str(&format!(
                    "- `{}`（声明 {}，解析器 {}，{}）\n",
                    case.rel,
                    case.declared,
                    case.parser,
                    flags.join("、")
                ));
            }
        }

        let mut slowest: Vec<&Case> = self.cases.iter().collect();
        slowest.sort_by_key(|case| std::cmp::Reverse(case.millis));
        out.push_str("\n## 最慢的文件\n\n");
        for case in slowest.iter().take(5) {
            out.push_str(&format!(
                "- `{}`：{} ms（{}）\n",
                case.rel,
                case.millis,
                case.class.name()
            ));
        }

        out.push_str("\n## 解析失败\n\n");
        if failures.is_empty() {
            out.push_str("没有。\n");
        } else {
            for line in &failures {
                out.push_str(&format!("- {line}\n"));
            }
        }
        out
    }
}

/// 百分比单元格；没有分母时是 `—`。
fn rate_cell(rate: Option<f64>) -> String {
    rate.map_or_else(|| "—".to_string(), |rate| format!("{rate:.1}%"))
}

/// 达标判定：`✔` / `✘`；没有分母时是 `—`。
fn target_cell(reaches: Option<bool>) -> &'static str {
    match reaches {
        Some(true) => "达标",
        Some(false) => "未达标",
        None => "—",
    }
}

/// 结果是否“完全成功”（D59 的口径）：没有会扣分的质量标记，见 [`degrades`]。
fn fully_successful(quality: &[QualityFlag]) -> bool {
    let ocr_applied = quality
        .iter()
        .any(|flag| matches!(flag, QualityFlag::OcrApplied));
    !quality.iter().any(|flag| degrades(*flag, ocr_applied))
}

/// 这个质量标记是否让结果从“完全成功”降为 partial（D59 的口径）；`ocr_applied` 是这份文档是否同时带 `ocr_applied`。
///
/// - `ocr_applied` 只说明文字来自识别，不扣分（用户 2026-12-05 定）。
/// - `no_text_layer`（全是扫描页）与 `garbled_text_layer`（文本层不可信、那几页改用识别）说的是输入本身，
///   文档同时带 `ocr_applied`（确实识别出了文字）时不扣分，单独出现仍扣分（用户 2026-12-06 定）。OCR 被关掉、
///   缺模型、超预算另有 `ocr_skipped` / `partial_failure` 扣分；“单独出现仍扣分”兜住的是做了识别却一行字都没有。
/// - 其余标记都表示有内容没解出来、被截断或只识别未解开。
///
/// 逐项列出，新增标记时编译器会要求在这里表态。
fn degrades(flag: QualityFlag, ocr_applied: bool) -> bool {
    match flag {
        QualityFlag::OcrApplied => false,
        QualityFlag::NoTextLayer | QualityFlag::GarbledTextLayer => !ocr_applied,
        QualityFlag::PossiblyOutOfOrder
        | QualityFlag::PartialFailure
        | QualityFlag::UnparsedFormat
        | QualityFlag::PasswordRequired
        | QualityFlag::Truncated
        | QualityFlag::Encrypted
        | QualityFlag::MultiVolume
        | QualityFlag::OcrSkipped => true,
    }
}

fn flag_name(flag: QualityFlag) -> &'static str {
    match flag {
        QualityFlag::NoTextLayer => "no_text_layer",
        QualityFlag::PossiblyOutOfOrder => "possibly_out_of_order",
        QualityFlag::PartialFailure => "partial_failure",
        QualityFlag::UnparsedFormat => "unparsed_format",
        QualityFlag::OcrApplied => "ocr_applied",
        QualityFlag::PasswordRequired => "password_required",
        QualityFlag::Truncated => "truncated",
        QualityFlag::Encrypted => "encrypted",
        QualityFlag::MultiVolume => "multi_volume",
        QualityFlag::OcrSkipped => "ocr_skipped",
        QualityFlag::GarbledTextLayer => "garbled_text_layer",
    }
}

fn encoding_name(encoding: TextEncoding) -> &'static str {
    match encoding {
        TextEncoding::Utf8 => "utf-8",
        TextEncoding::Utf16Le => "utf-16le",
        TextEncoding::Utf16Be => "utf-16be",
        TextEncoding::Gb18030 => "gb18030",
    }
}

fn escape_cell(text: &str) -> String {
    text.replace('|', "\\|")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn core_kinds_source() -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("crates")
            .join("clairmap-core")
            .join("src")
            .join("modules")
            .join("parse")
            .join("kinds.rs");
        std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("读 {} 失败：{error}", path.display()))
    }

    #[test]
    fn prs_002_eval_follows_pdf_to_zip_and_skips_unsupported_redirects() {
        for initial in [WorkerKind::Pdf, WorkerKind::Text, WorkerKind::Image] {
            assert_eq!(
                redirect_kind(&initial, Some(MagicFamily::Zip), false),
                Some(WorkerKind::Container)
            );
        }
        assert_eq!(
            redirect_kind(&WorkerKind::Container, Some(MagicFamily::Zip), false),
            None
        );
        assert_eq!(
            redirect_kind(&WorkerKind::Pdf, Some(MagicFamily::Png), true),
            None
        );
        assert_eq!(redirect_kind(&WorkerKind::Pdf, None, false), None);
    }

    #[test]
    fn prs_003_format_non_failure_counts_partial_and_excludes_unsupported() {
        let tally = Tally {
            partial: 3,
            unsupported: 1,
            ..Tally::default()
        };
        assert_eq!(tally.format_has_no_failures(), Some(true));
        assert_eq!(tally.reaches_target(), Some(false));
        let tally = Tally {
            password_required: 1,
            ..tally
        };
        assert_eq!(tally.format_has_no_failures(), Some(false));
        assert_eq!(Tally::default().format_has_no_failures(), None);
    }

    /// D59 的口径：`ocr_applied` 不扣分；没解出来、截断、加密、OCR 被跳过等都让结果算 partial，文档带不带
    /// `ocr_applied` 都一样。
    // REQ: PRS-003
    // REQ: PRS-009
    #[test]
    fn prs_003_eval_only_ocr_applied_keeps_a_result_fully_successful() {
        for ocr_applied in [false, true] {
            assert!(!degrades(QualityFlag::OcrApplied, ocr_applied));
            for flag in [
                QualityFlag::PossiblyOutOfOrder,
                QualityFlag::PartialFailure,
                QualityFlag::UnparsedFormat,
                QualityFlag::PasswordRequired,
                QualityFlag::Truncated,
                QualityFlag::Encrypted,
                QualityFlag::MultiVolume,
                QualityFlag::OcrSkipped,
            ] {
                assert!(degrades(flag, ocr_applied), "{}", flag_name(flag));
            }
        }
    }

    /// D59 的口径（用户 2026-12-06 补充）：`no_text_layer` 与 `garbled_text_layer` 说的是输入本身，文档同时带
    /// `ocr_applied` 时不扣分；单独出现（做了识别却一行字都没有）仍算 partial；识别被跳过或没做完照旧扣分。
    // REQ: PRS-003
    // REQ: PRS-009
    #[test]
    fn prs_003_eval_scanned_or_garbled_needs_ocr_applied_to_stay_fully_successful() {
        use QualityFlag::{GarbledTextLayer, NoTextLayer, OcrApplied, OcrSkipped, PartialFailure};
        assert!(fully_successful(&[]));
        assert!(fully_successful(&[OcrApplied]));
        // 全扫描件识别出了文字；乱码页改用识别。
        assert!(fully_successful(&[OcrApplied, NoTextLayer]));
        assert!(fully_successful(&[NoTextLayer, OcrApplied]));
        assert!(fully_successful(&[GarbledTextLayer, OcrApplied]));
        // 没有识别出任何文字。
        assert!(!fully_successful(&[NoTextLayer]));
        assert!(!fully_successful(&[GarbledTextLayer]));
        // 识别被跳过或没做完：别的页识别出了文字也不算完全成功。
        assert!(!fully_successful(&[NoTextLayer, OcrSkipped]));
        assert!(!fully_successful(&[NoTextLayer, OcrApplied, OcrSkipped]));
        assert!(!fully_successful(&[
            NoTextLayer,
            OcrApplied,
            PartialFailure
        ]));
        assert!(!fully_successful(&[
            GarbledTextLayer,
            OcrApplied,
            PartialFailure
        ]));
    }

    /// `CONTAINER_EXTENSIONS` 与核心的 `EXTENSION_TABLE` 逐项一致：评测的起始种类与产品同一条规则。
    // REQ: PRS-003
    #[test]
    fn prs_003_eval_container_extensions_match_the_core_dispatch_table() {
        let source = core_kinds_source();
        let table = source
            .split("pub(crate) const EXTENSION_TABLE")
            .nth(1)
            .expect("找得到 EXTENSION_TABLE");
        let table = table.split("];").next().expect("表有结尾");
        let mut mine: Vec<String> = Vec::new();
        for line in table.lines() {
            let line = line.trim();
            let Some(rest) = line.strip_prefix("(\"") else {
                continue;
            };
            if !line.contains("WorkerKind::Container") {
                continue;
            }
            let end = rest.find('"').expect("扩展名有结尾引号");
            mine.push(rest[..end].to_string());
        }
        mine.sort();
        let mut expected: Vec<String> = CONTAINER_EXTENSIONS
            .iter()
            .map(|ext| (*ext).to_string())
            .collect();
        expected.sort();
        assert_eq!(mine, expected, "评测的容器类扩展名与核心的分派表不一致");
    }

    /// `IMAGE_EXTENSIONS` 与 `is_image_family` 与核心的 `EXTENSION_TABLE`、`FAMILY_TABLE` 的图片行一致。
    // REQ: PRS-009
    #[test]
    fn prs_009_eval_image_dispatch_matches_the_core_tables() {
        let source = core_kinds_source();
        let rows = |table: &str, prefix: &str, end: char| -> Vec<String> {
            let body = source
                .split(table)
                .nth(1)
                .expect("找得到表")
                .split("];")
                .next()
                .expect("表有结尾");
            let mut out: Vec<String> = body
                .lines()
                .map(str::trim)
                .filter(|line| line.contains("WorkerKind::Image"))
                .filter_map(|line| line.strip_prefix(prefix))
                .map(|rest| rest[..rest.find(end).expect("有结尾")].to_string())
                .collect();
            out.sort();
            out
        };
        let mut extensions: Vec<String> = IMAGE_EXTENSIONS
            .iter()
            .map(|ext| (*ext).to_string())
            .collect();
        extensions.sort();
        assert_eq!(
            rows("pub(crate) const EXTENSION_TABLE", "(\"", '"'),
            extensions,
            "评测的图片扩展名与核心的分派表不一致"
        );
        let mut families: Vec<String> = Vec::new();
        for family in [
            MagicFamily::Png,
            MagicFamily::Jpeg,
            MagicFamily::Gif,
            MagicFamily::Bmp,
            MagicFamily::Tiff,
            MagicFamily::Webp,
        ] {
            assert!(is_image_family(family) && !is_container_family(family));
            families.push(format!("{family:?}"));
        }
        families.sort();
        assert_eq!(
            rows("pub(crate) const FAMILY_TABLE", "(&MagicFamily::", ','),
            families,
            "评测的改派图片族与核心的族表不一致"
        );
        assert_eq!(initial_kind(Path::new("a/截图.PNG")), WorkerKind::Image);
        assert_eq!(kind_name(&WorkerKind::Image), "image");
    }

    /// `PDF_EXTENSIONS` 与核心的 `EXTENSION_TABLE`、`FAMILY_TABLE` 的 PDF 行一致（ADR-0038 D87 第 1、2 点）。
    // REQ: PRS-003
    #[test]
    fn prs_003_eval_pdf_dispatch_matches_the_core_tables() {
        let source = core_kinds_source();
        let body = |table: &str| -> String {
            source
                .split(table)
                .nth(1)
                .expect("找得到表")
                .split("];")
                .next()
                .expect("表有结尾")
                .to_string()
        };
        let extensions: Vec<String> = body("pub(crate) const EXTENSION_TABLE")
            .lines()
            .map(str::trim)
            .filter(|line| line.contains("WorkerKind::Pdf"))
            .filter_map(|line| line.strip_prefix("(\""))
            .map(|rest| rest[..rest.find('"').expect("有结尾")].to_string())
            .collect();
        assert_eq!(extensions, PDF_EXTENSIONS);
        assert!(
            body("pub(crate) const FAMILY_TABLE").contains("(&MagicFamily::Pdf, WorkerKind::Pdf)")
        );
        assert_eq!(initial_kind(Path::new("a/报告.PDF")), WorkerKind::Pdf);
        assert_eq!(kind_name(&WorkerKind::Pdf), "pdf");
        assert_eq!(task_limits(1, WorkerKind::Pdf).max_children, 200_000);
    }

    /// 字符准确率：去掉空白后按字符的编辑距离；距离按真值长度封顶；中文按字符而不是字节算。
    // REQ: PRS-009
    #[test]
    fn prs_009_eval_ocr_character_accuracy() {
        let lines =
            |items: &[&str]| -> Vec<String> { items.iter().map(|s| (*s).to_string()).collect() };
        assert_eq!(edit_distance(&[], &[]), 0);
        assert_eq!(
            edit_distance(
                &"kitten".chars().collect::<Vec<_>>(),
                &"sitting".chars().collect::<Vec<_>>()
            ),
            3
        );
        // 完全一致（空白不同不算错）
        assert_eq!(
            ocr_score(
                &lines(&["核心交换机 10.12.0.1"]),
                &lines(&["核心交换机10.12.0.1"])
            ),
            (0, 14)
        );
        // 一个汉字认错：距离 1
        assert_eq!(
            ocr_score(
                &lines(&["管理口令：Lc#Core2026"]),
                &lines(&["管埋口令：Lc#Core2026"])
            ),
            (1, 16)
        );
        // 什么也没认出：距离等于真值长度；认出一堆多余的字也不低于 0
        assert_eq!(ocr_score(&lines(&["abc"]), &[]), (3, 3));
        assert_eq!(ocr_score(&lines(&["abc"]), &lines(&["xxxxxxxxxx"])), (3, 3));
    }

    /// 按字符类别拆开：中文与其余各自只留本类字符再比；中文标点归“其余”。
    // REQ: PRS-009
    #[test]
    fn prs_009_eval_ocr_accuracy_split_by_character_class() {
        let lines =
            |items: &[&str]| -> Vec<String> { items.iter().map(|s| (*s).to_string()).collect() };
        // 一个汉字认错、英文数字全对：中文 4 字错 1，其余 12 个字符（含全角冒号）全对
        assert_eq!(
            ocr_score_by_class(
                &lines(&["管理口令：Lc#Core2026"]),
                &lines(&["管埋口令：Lc#Core2026"])
            ),
            [(1, 4), (0, 12)]
        );
        // 中文整行没认出来、英文认对：只扣中文
        assert_eq!(
            ocr_score_by_class(&lines(&["机务库 QY1203"]), &lines(&["QY1203"])),
            [(3, 3), (0, 6)]
        );
        // 没有中文时中文一类为空
        assert_eq!(
            ocr_score_by_class(&lines(&["abc"]), &lines(&["abd"])),
            [(0, 0), (1, 3)]
        );
        assert!(is_han('中') && is_han('㐀') && !is_han('：') && !is_han('a'));
    }

    /// D80 的目标：合计与中文字符准确率都 ≥ 90%；没有中文真值时只看合计，没有真值时无法判定。
    // REQ: PRS-009
    #[test]
    fn prs_009_eval_ocr_target_is_90_percent_overall_and_chinese() {
        // 基线的数字：合计 91.5%、中文 93.0%
        assert_eq!(ocr_meets_target((3895, 46078), (695, 9958)), Some(true));
        // 恰好 90% 算达标
        assert_eq!(ocr_meets_target((10, 100), (1, 10)), Some(true));
        // 合计够、中文不够；中文够、合计不够
        assert_eq!(ocr_meets_target((5, 100), (2, 10)), Some(false));
        assert_eq!(ocr_meets_target((11, 100), (0, 10)), Some(false));
        // 没有中文真值只看合计；没有任何真值无法判定
        assert_eq!(ocr_meets_target((5, 100), (0, 0)), Some(true));
        assert_eq!(ocr_meets_target((0, 0), (0, 0)), None);
    }

    /// `is_container_family` 与核心的 `FAMILY_TABLE` 的容器类行一致。
    // REQ: PRS-003
    #[test]
    fn prs_003_eval_redirect_families_match_the_core_family_table() {
        let source = core_kinds_source();
        let table = source
            .split("pub(crate) const FAMILY_TABLE")
            .nth(1)
            .expect("找得到 FAMILY_TABLE");
        let table = table.split("];").next().expect("表有结尾");
        let mut mine: Vec<String> = Vec::new();
        for line in table.lines() {
            let line = line.trim();
            let Some(rest) = line.strip_prefix("(&MagicFamily::") else {
                continue;
            };
            if !line.contains("WorkerKind::Container") {
                continue;
            }
            let end = rest.find(',').expect("族名后有逗号");
            mine.push(rest[..end].to_string());
        }
        mine.sort();
        let mut expected: Vec<String> = Vec::new();
        for family in [
            MagicFamily::Zip,
            MagicFamily::Ole,
            MagicFamily::SevenZip,
            MagicFamily::Rar,
            MagicFamily::Tar,
            MagicFamily::Gzip,
            MagicFamily::Bzip2,
            MagicFamily::Xz,
            MagicFamily::Wxapkg,
            MagicFamily::Docx,
            MagicFamily::Pptx,
            MagicFamily::Doc,
            MagicFamily::Ppt,
        ] {
            assert!(is_container_family(family), "{family:?}");
            expected.push(format!("{family:?}"));
        }
        expected.sort();
        assert_eq!(mine, expected, "评测的改派容器族与核心的族表不一致");
    }

    /// 候选口令文件：空行跳过、行尾 `\r` 去掉、`[行业]` 分节；一个文件拿到的超过 32 个或一个超过 256 字节是错误，错误信息不回显内容。
    // REQ: PRS-003
    #[test]
    fn prs_003_eval_password_file_is_bounded_and_never_echoed() {
        let dir = std::env::temp_dir().join(format!(
            "clairmap-eval-passwords-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("时钟")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("临时目录");
        let path = dir.join("passwords.txt");
        std::fs::write(&path, "one\r\n\r\ntwo\n").expect("写");
        let book = load_passwords(&path).expect("合法");
        assert_eq!(
            book.for_file("any/file.zip"),
            vec!["one".to_string(), "two".to_string()]
        );

        let too_many: String = (0..33).map(|i| format!("p{i}\n")).collect();
        std::fs::write(&path, too_many).expect("写");
        let error = load_passwords(&path).expect_err("超过 32 个要报错");
        assert!(error.to_string().contains("32"));
        assert!(!error.to_string().contains("p0"), "错误信息不回显口令");

        // 按行业分节：节里的口令只给该行业的文件；每节加上节外的至多 32 个，合计可以超过 32
        let sectioned: String = std::iter::once("shared\n[a]\n".to_string())
            .chain((0..31).map(|i| format!("a{i}\n")))
            .chain(std::iter::once("[b]\nb0\n".to_string()))
            .collect();
        std::fs::write(&path, sectioned).expect("写");
        let book = load_passwords(&path).expect("合法");
        assert_eq!(book.len(), 33);
        assert_eq!(book.for_file("a/x.docx").len(), 32);
        assert_eq!(
            book.for_file("b/x.pdf"),
            vec!["shared".to_string(), "b0".to_string()]
        );
        assert_eq!(book.for_file("c/x.zip"), vec!["shared".to_string()]);
        let over: String = std::iter::once("shared\n[a]\n".to_string())
            .chain((0..32).map(|i| format!("a{i}\n")))
            .collect();
        std::fs::write(&path, over).expect("写");
        let error = load_passwords(&path).expect_err("一节加节外超过 32 个要报错");
        assert!(error.to_string().contains("32"));
        assert!(!error.to_string().contains("a0"), "错误信息不回显口令");

        let long = format!("{}\n", "x".repeat(257));
        std::fs::write(&path, long).expect("写");
        let error = load_passwords(&path).expect_err("超过 256 字节要报错");
        assert!(error.to_string().contains("256"));
        assert!(!error.to_string().contains("xxx"), "错误信息不回显口令");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
