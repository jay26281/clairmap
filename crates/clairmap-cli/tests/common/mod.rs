//! 黑盒测试的共用工具（import_e2e.rs、import_kill.rs 各自 `mod common;` 引入，用不到的部分不报 dead_code）。
//!
//! 测试运行真实的 `clairmap` 二进制（`CARGO_BIN_EXE_clairmap`）：`--key-dir`、`--data-dir` 指向沙盒里的临时目录，
//! `TEMP`、`TMP`、`TMPDIR` 指向沙盒里专设的临时目录（SEC-006 要扫描它），并清掉 `CLAIRMAP_KEY_DIR`、`CLAIRMAP_DATA_DIR`，
//! 免得本机的环境变量让测试写进真实的数据目录。
//!
//! 测试数据都是现场造的虚构内容；读取 `testdata/corpus` 是只读的（不修改、不移动）。
#![allow(dead_code)]

use std::collections::hash_map::RandomState;
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;
use tempfile::TempDir;

/// 被测的二进制。
pub const CLAIRMAP: &str = env!("CARGO_BIN_EXE_clairmap");

/// 合并两个示例实体，再按测试需要完整拆出较大或较小编号的成员。
pub fn split_entity_pair(sandbox: &Sandbox, smaller: bool) -> (String, String, String) {
    let sample = clairmap_core::commands::find("entity.merge")
        .unwrap()
        .sample
        .unwrap();
    let pair = sample(&sandbox.engine(), sandbox.root());
    let mut ids = [pair["a"].as_str().unwrap(), pair["b"].as_str().unwrap()];
    ids.sort_unstable();
    let [a, b] = ids;
    let moved = if smaller { a } else { b };
    let detail = sandbox.json_data(&["entity", "show", moved]);
    let mut split = vec!["entity", "split", a];
    for evidence in detail["evidence"].as_array().unwrap() {
        split.extend(["--mention", evidence["mention_id"].as_str().unwrap()]);
    }
    assert!(split.len() > 3);
    sandbox.json_data(&["entity", "confirm", a]);
    sandbox.json_data(&["entity", "merge", a, b]);
    let result = sandbox.json_data(&split);
    let successor = result["basis_entity_ids"][1].as_str().unwrap();
    (a.to_owned(), moved.to_owned(), successor.to_owned())
}

/// 单次命令的最长等待时间：超过就杀掉进程并让测试失败，免得循环链接之类的缺陷把整个测试挂住。
const COMMAND_TIMEOUT: Duration = Duration::from_secs(900);

// ---------------------------------------------------------------------------------------------
// 运行命令
// ---------------------------------------------------------------------------------------------

/// 一次命令的结果。
#[derive(Debug)]
pub struct Run {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Run {
    /// 标准输出与标准错误连在一起（检查“哪里都没有某个文本”时用）。
    pub fn combined(&self) -> String {
        format!("{}\n{}", self.stdout, self.stderr)
    }

    /// `--json` 的输出：标准输出恰好是一行 JSON 信封。
    pub fn envelope(&self) -> Value {
        assert_eq!(
            self.stdout.lines().count(),
            1,
            "--json 时标准输出只有一行信封：{}",
            self.stdout
        );
        serde_json::from_str(&self.stdout)
            .unwrap_or_else(|error| panic!("标准输出不是 JSON：{error}：{}", self.stdout))
    }

    /// 信封里的 `data`（带结果的失败，如 PARTIAL，也有）。
    pub fn data(&self) -> Value {
        self.envelope()["data"].clone()
    }

    /// 要求退出码为 0，返回自己，方便链式调用。
    #[track_caller]
    pub fn success(self) -> Self {
        assert_eq!(
            self.code, 0,
            "命令应成功\n标准输出：{}\n标准错误：{}",
            self.stdout, self.stderr
        );
        self
    }

    /// `doctor --json` 的结果：沙箱以外没有错误级发现。
    ///
    /// 测试用的 `clairmap` 在构建目录里，那里不是一份完整的安装（没有授了权的 `runtime` 子目录），`doctor` 如实报
    /// `SANDBOX_*` 的错误级发现并以非零退出（规范 sandbox.md 第 15.2 节）；端到端测试关心的是数据与状态类发现。
    #[track_caller]
    pub fn doctor_clean_outside_sandbox(self) -> Self {
        let envelope = self.envelope();
        let findings = envelope["data"]["findings"]
            .as_array()
            .unwrap_or_else(|| panic!("没有发现项数组：{}", self.stdout));
        let errors: Vec<&str> = findings
            .iter()
            .filter(|finding| finding["level"] == "error")
            .filter_map(|finding| finding["code"].as_str())
            .collect();
        assert!(
            errors.iter().all(|code| code.starts_with("SANDBOX_")),
            "沙箱以外不该有错误级发现：{errors:?}
标准输出：{}",
            self.stdout
        );
        assert_eq!(
            self.code == 0,
            errors.is_empty(),
            "退出码与发现项不符
标准输出：{}
标准错误：{}",
            self.stdout,
            self.stderr
        );
        self
    }

    /// 要求给定的退出码。
    #[track_caller]
    pub fn exits(self, code: i32) -> Self {
        assert_eq!(
            self.code, code,
            "退出码不符\n标准输出：{}\n标准错误：{}",
            self.stdout, self.stderr
        );
        self
    }

    /// `--json` 失败时信封里的错误码（如 `USAGE`、`NOT_FOUND`）。
    pub fn error_code(&self) -> String {
        self.envelope()["error"]["code"]
            .as_str()
            .unwrap_or_else(|| panic!("信封里没有错误码：{}", self.stdout))
            .to_string()
    }
}

/// 把子进程的输出读完并等它退出；超过 [`COMMAND_TIMEOUT`] 则杀掉。
fn finish(child: Child, stdin: Option<Vec<u8>>, what: &str) -> Run {
    finish_within(child, stdin, what, COMMAND_TIMEOUT)
}

/// 同 [`finish`]，时限由调用方给（卡住类缺陷的回归测试用较短的时限，失败得快）。
fn finish_within(mut child: Child, stdin: Option<Vec<u8>>, what: &str, limit: Duration) -> Run {
    let mut stdout = child.stdout.take().expect("标准输出已接管道");
    let mut stderr = child.stderr.take().expect("标准错误已接管道");
    let out_reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.read_to_end(&mut bytes);
        bytes
    });
    let err_reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stderr.read_to_end(&mut bytes);
        bytes
    });
    // 写标准输入的线程：子进程提前结束（如输入超限被拒）时写入会失败，忽略即可。
    let writer = child.stdin.take().map(|mut pipe| {
        let data = stdin.unwrap_or_default();
        thread::spawn(move || {
            let _ = pipe.write_all(&data);
        })
    });
    let deadline = Instant::now() + limit;
    let status = loop {
        match child.try_wait().expect("查询子进程状态") {
            Some(status) => break status,
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("命令超时（{limit:?}）：{what}");
            }
            None => thread::sleep(Duration::from_millis(10)),
        }
    };
    if let Some(writer) = writer {
        let _ = writer.join();
    }
    let stdout = out_reader.join().expect("读取标准输出的线程");
    let stderr = err_reader.join().expect("读取标准错误的线程");
    Run {
        code: status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
    }
}

// ---------------------------------------------------------------------------------------------
// 沙盒
// ---------------------------------------------------------------------------------------------

/// 一个测试用的隔离环境：`keys/`（密钥目录）、`data/`（数据目录）、`tmp/`（专设的临时目录）、`src/`（资料目录）。
pub struct Sandbox {
    dir: TempDir,
    /// 运行的 `clairmap`：缺省是被测的二进制本身（[`CLAIRMAP`]）；[`Sandbox::with_worker`] 换成沙盒里装好 worker 的副本。
    program: PathBuf,
}

impl Sandbox {
    pub fn new(tag: &str) -> Self {
        let dir = tempfile::Builder::new()
            .prefix(&format!("clairmap-e2e-{tag}-"))
            .tempdir()
            .expect("创建沙盒目录");
        for name in ["tmp", "src"] {
            fs::create_dir_all(dir.path().join(name)).expect("创建沙盒子目录");
        }
        Self {
            dir,
            program: PathBuf::from(CLAIRMAP),
        }
    }

    /// 带沙箱 worker 的沙盒：把被测的 `clairmap` 与 `worker`（一个 `clairmap-worker` 可执行文件）**复制**成沙盒里的一份安装——
    /// `install/clairmap` 与 `install/runtime/clairmap-worker`（规范第 3.3 节的布局；复制而不是移动，免得带上原来的访问控制），
    /// 之后的命令都运行这份副本，解析会真的起 worker。Windows 上运行时目录的授权由 `clairmap init` 补上。
    pub fn with_worker(tag: &str, worker: &Path) -> Self {
        let mut sandbox = Self::new(tag);
        let install = sandbox.root().join("install");
        let runtime = install.join("runtime");
        fs::create_dir_all(&runtime).expect("创建运行时目录");
        let program = install.join(format!("clairmap{}", std::env::consts::EXE_SUFFIX));
        fs::copy(CLAIRMAP, &program).expect("复制 clairmap");
        fs::copy(
            worker,
            runtime.join(format!("clairmap-worker{}", std::env::consts::EXE_SUFFIX)),
        )
        .expect("复制 clairmap-worker");
        sandbox.program = program;
        sandbox
    }

    pub fn root(&self) -> &Path {
        self.dir.path()
    }

    pub fn keys(&self) -> PathBuf {
        self.root().join("keys")
    }

    pub fn data(&self) -> PathBuf {
        self.root().join("data")
    }

    /// 专设的系统临时目录：子进程的 `TEMP`、`TMP`、`TMPDIR` 都指向它。
    pub fn tmp(&self) -> PathBuf {
        self.root().join("tmp")
    }

    /// 资料目录：测试在这里造要导入的文件。
    pub fn src(&self) -> PathBuf {
        self.root().join("src")
    }

    /// 不读 `CLAIRMAP_` 开头的进程环境变量的引擎（目录指向沙盒）：开发机或 CI 上设置的 `CLAIRMAP_…` 变量不影响结果。
    #[allow(dead_code)]
    pub fn engine(&self) -> clairmap_core::Engine {
        clairmap_core::Engine::with_overrides(clairmap_core::PathOverrides {
            key_dir: Some(self.keys()),
            data_dir: Some(self.data()),
        })
        .without_clairmap_env()
    }

    /// 配置好环境与全局目录选项的命令。
    pub fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(&self.program);
        command
            .args(args)
            .arg("--key-dir")
            .arg(self.keys())
            .arg("--data-dir")
            .arg(self.data())
            .env("TEMP", self.tmp())
            .env("TMP", self.tmp())
            .env("TMPDIR", self.tmp());
        without_clairmap_env(&mut command);
        command
    }

    fn piped(&self, args: &[&str], stdin: Stdio) -> Child {
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut command = self.command(args);
        command
            .stdin(stdin)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        loop {
            let result = command.spawn();
            match result {
                Ok(child) => return child,
                Err(error)
                    if error.kind() == std::io::ErrorKind::ExecutableFileBusy
                        && Instant::now() < deadline =>
                {
                    thread::sleep(Duration::from_millis(20));
                }
                Err(error) => panic!("启动 clairmap：{error}"),
            }
        }
    }

    /// 运行命令，标准输入为空（读到文件结尾）。
    pub fn run(&self, args: &[&str]) -> Run {
        finish(
            self.piped(args, Stdio::null()),
            None,
            args.first().copied().unwrap_or(""),
        )
    }

    /// 运行命令，标准输入为空；超过 `limit` 就杀掉进程并让测试失败。
    pub fn run_within(&self, args: &[&str], limit: Duration) -> Run {
        finish_within(
            self.piped(args, Stdio::null()),
            None,
            args.first().copied().unwrap_or(""),
            limit,
        )
    }

    /// 运行命令，并把 `stdin` 送进标准输入。
    pub fn run_stdin(&self, args: &[&str], stdin: &[u8]) -> Run {
        finish(
            self.piped(args, Stdio::piped()),
            Some(stdin.to_vec()),
            args.first().copied().unwrap_or(""),
        )
    }

    /// 启动命令但不等它：标准输入、输出、错误都丢弃（强杀测试用）。
    pub fn spawn_detached(&self, args: &[&str]) -> Child {
        self.command(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("启动 clairmap")
    }

    /// 运行 `--json` 命令，要求成功，返回信封里的 `data`。
    #[track_caller]
    pub fn json_data(&self, args: &[&str]) -> Value {
        let mut all: Vec<&str> = args.to_vec();
        all.push("--json");
        self.run(&all).success().data()
    }

    /// `clairmap init`。
    pub fn init(&self) {
        self.run(&["init", "--quiet"]).success();
    }

    /// 递归导入若干根，返回 JSON 运行结果（不要求成功：PARTIAL 与失败也要检查）。
    pub fn import(&self, roots: &[&Path], extra: &[&str]) -> Run {
        let texts: Vec<String> = roots.iter().map(|root| path_arg(root)).collect();
        let mut args: Vec<&str> = vec!["import"];
        args.extend(texts.iter().map(String::as_str));
        args.extend_from_slice(extra);
        self.run(&args)
    }

    /// 递归导入并要求成功（退出码 0），返回报告的 `data`。条目每种状态最多列 10000 条。
    #[track_caller]
    pub fn import_ok(&self, roots: &[&Path], extra: &[&str]) -> Value {
        let mut all: Vec<&str> = vec!["--recursive", "--json", "--max-items", "10000"];
        all.extend_from_slice(extra);
        self.import(roots, &all).success().data()
    }

    /// 最近一次导入批次里某种状态的全部条目（`batch show @last`）。
    pub fn items_of_last_batch(&self, status: &str) -> Vec<Value> {
        let data = self.json_data(&[
            "batch", "show", "@last", "--status", status, "--limit", "10000",
        ]);
        data["items"].as_array().cloned().unwrap_or_default()
    }

    /// 项目目录：数据目录下 `projects/` 里唯一的目录（默认项目）。
    pub fn project_dir(&self) -> PathBuf {
        let projects = self.data().join("projects");
        let mut dirs: Vec<PathBuf> = fs::read_dir(&projects)
            .unwrap_or_else(|error| panic!("读取 projects 目录：{error}"))
            .map(|entry| entry.expect("目录项").path())
            .collect();
        assert_eq!(dirs.len(), 1, "只有一个项目：{dirs:?}");
        dirs.pop().expect("有项目目录")
    }

    /// 把密钥目录与数据目录复制到一个新沙盒：两边的项目密钥相同，所以同样内容得到同样的文档 ID，结果可以逐项比较。
    /// 复制不带访问控制：新目录的权限不符合密钥目录的要求，所以复制后运行 `clairmap init`，由它按文档里的做法收紧权限
    /// （已有的密钥与数据一概保留）。只能在没有命令运行时调用。
    pub fn duplicate(&self, tag: &str) -> Sandbox {
        let copy = Sandbox::new(tag);
        self.copy_state_to(&copy);
        copy
    }

    /// 同 [`Sandbox::duplicate`]，复制进一个已经建好、还没有初始化的沙盒（如带生产 worker 的）。
    pub fn copy_state_to(&self, copy: &Sandbox) {
        copy_dir(&self.keys(), &copy.keys());
        copy_dir(&self.data(), &copy.data());
        copy.run(&["init", "--quiet"]).success();
    }
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("创建目标目录");
    for entry in fs::read_dir(from).expect("读取源目录") {
        let entry = entry.expect("目录项");
        let target = to.join(entry.file_name());
        let kind = entry.file_type().expect("文件类型");
        if kind.is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("复制文件");
        }
    }
}

/// 路径转命令行参数（测试里的路径都是合法 Unicode）。
pub fn path_arg(path: &Path) -> String {
    path.to_str().expect("路径是合法 Unicode").to_string()
}

// ---------------------------------------------------------------------------------------------
// 造资料与扫描磁盘
// ---------------------------------------------------------------------------------------------

/// 在 `root` 下写一个文件（父目录自动建），返回完整路径。
pub fn write_file(root: &Path, rel: &str, body: &[u8]) -> PathBuf {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().expect("有父目录")).expect("建目录");
    fs::write(&path, body).expect("写文件");
    path
}

/// 只有一个成员、不压缩的 zip。
pub fn stored_zip(name: &str, body: &[u8]) -> Vec<u8> {
    let mut crc = u32::MAX;
    for byte in body {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
        }
    }
    let size = u32::try_from(body.len()).unwrap();
    let mut common = vec![20, 0, 0, 0, 0, 0, 0, 0, 0x21, 0x5A];
    for value in [!crc, size, size] {
        common.extend(value.to_le_bytes());
    }
    common.extend(u16::try_from(name.len()).unwrap().to_le_bytes());
    common.extend([0, 0]);
    let mut out = b"PK\x03\x04".to_vec();
    out.extend(&common);
    out.extend(name.as_bytes());
    out.extend(body);
    let start = u32::try_from(out.len()).unwrap();
    out.extend(b"PK\x01\x02\x14\0");
    out.extend(&common);
    out.extend([0; 14]);
    out.extend(name.as_bytes());
    let length = u32::try_from(out.len()).unwrap() - start;
    out.extend(b"PK\x05\x06\0\0\0\0\x01\0\x01\0");
    out.extend(length.to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend([0, 0]);
    out
}

/// 目录下全部文件（递归，不跟随链接），按路径排序。
pub fn files_under(dir: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                walk(&entry.path(), out);
            } else if kind.is_file() {
                out.push(entry.path());
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, &mut out);
    out.sort();
    out
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

/// 目录下哪些文件的**内容**里有这些文本（UTF-8 与 UTF-16LE 两种编码都找），或者**文件名**里有这些文本。
/// 返回相对路径与命中的是内容还是名称（不返回命中的文本本身）。
pub fn find_plaintext(dir: &Path, markers: &[&str]) -> Vec<String> {
    let mut found = Vec::new();
    for file in files_under(dir) {
        let relative = file
            .strip_prefix(dir)
            .unwrap_or(&file)
            .to_string_lossy()
            .into_owned();
        let name_hit = markers.iter().any(|marker| relative.contains(marker));
        if name_hit {
            found.push(format!("{relative}（文件名）"));
        }
        let Ok(bytes) = fs::read(&file) else {
            continue;
        };
        for marker in markers {
            let utf16: Vec<u8> = marker.encode_utf16().flat_map(u16::to_le_bytes).collect();
            if contains(&bytes, marker.as_bytes()) || contains(&bytes, &utf16) {
                found.push(format!("{relative}（内容）"));
                break;
            }
        }
    }
    found
}

/// 加密对象文件的个数（`objects/` 下的全部文件）。
pub fn object_count(project_dir: &Path) -> usize {
    files_under(&project_dir.join("objects")).len()
}

/// 暂存目录里残留的文件数。
pub fn staging_count(project_dir: &Path) -> usize {
    files_under(&project_dir.join("staging")).len()
}

/// 随机数：每个进程、每次调用都不同（不需要密码学强度，只用来挑强杀的时刻与造不重复的标记）。
pub fn random_u64() -> u64 {
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default(),
    );
    hasher.finish()
}

/// `low..=high` 里的随机整数。
pub fn random_in(low: u64, high: u64) -> u64 {
    low + random_u64() % (high - low + 1)
}

/// 每次不同的标记文本，如 `PLAIN-MARK-3f9a…`：测试用它证明“磁盘上找不到明文”不是因为标记太常见而误判。
pub fn marker(label: &str) -> String {
    format!("{label}-{:016x}", random_u64())
}

// ---------------------------------------------------------------------------------------------
// 终端输出里的危险字符
// ---------------------------------------------------------------------------------------------

/// 文本里不该以原样出现在终端输出中的字符：控制字符（换行除外）、双向控制字符、零宽与行分隔字符等。
/// 终端输出必须把它们转义成 `\u{..}` 或 `\xNN`（LOG-004、command-api.md 的显示规则）。
pub fn raw_unsafe_chars(text: &str) -> Vec<char> {
    text.chars()
        .filter(|&c| {
            (c.is_control() && c != '\n')
                || matches!(
                    c,
                    '\u{00AD}'
                        | '\u{061C}'
                        | '\u{180E}'
                        | '\u{200B}'..='\u{200F}'
                        | '\u{2028}'..='\u{202E}'
                        | '\u{2060}'..='\u{2064}'
                        | '\u{2066}'..='\u{206F}'
                        | '\u{FEFF}'
                        | '\u{FFF9}'..='\u{FFFB}'
                )
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// 独立的 SHA-256（不依赖被测代码，核对 `doc show` 展示的哈希）
// ---------------------------------------------------------------------------------------------

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// 小文件用的朴素 SHA-256（一次性读入内存），返回 64 位小写十六进制。
pub fn sha256_hex(data: &[u8]) -> String {
    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    let (blocks, _) = message.as_chunks::<64>();
    for block in blocks {
        let mut w = [0u32; 64];
        for (slot, word) in w.iter_mut().zip(block.as_chunks::<4>().0) {
            *slot = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let choice = (e & f) ^ (!e & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(choice)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let majority = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(majority);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, value) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *slot = slot.wrapping_add(value);
        }
    }
    state.iter().map(|word| format!("{word:08x}")).collect()
}

// ---------------------------------------------------------------------------------------------
// 按 schemas/ 校验 JSON 输出（只实现 schemars 输出用到的那一小部分关键字）
// ---------------------------------------------------------------------------------------------

/// 读 `schemas/<契约名>.v1.schema.json`。
pub fn schema(contract: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../schemas")
        .join(format!("{contract}.v1.schema.json"));
    let text = fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("读取 Schema {}：{error}", path.display()));
    serde_json::from_str(&text).expect("Schema 是合法 JSON")
}

/// 按契约的 Schema 校验一个值；不符时返回逐条说明。
pub fn schema_errors(contract: &str, value: &Value) -> Vec<String> {
    let root = schema(contract);
    let mut errors = Vec::new();
    check_schema(&root, &root, value, "$", &mut errors);
    errors
}

/// 要求值符合契约的 Schema。
#[track_caller]
pub fn assert_matches_schema(contract: &str, value: &Value) {
    let errors = schema_errors(contract, value);
    assert!(
        errors.is_empty(),
        "输出不符合契约 {contract}：{errors:?}\n{value}"
    );
}

fn type_matches(expected: &str, value: &Value) -> bool {
    match expected {
        "null" => value.is_null(),
        "boolean" => value.is_boolean(),
        "string" => value.is_string(),
        "number" => value.is_number(),
        "integer" => value.is_i64() || value.is_u64(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        _ => true,
    }
}

fn check_schema(root: &Value, schema: &Value, value: &Value, at: &str, errors: &mut Vec<String>) {
    if let Some(reference) = schema.get("$ref").and_then(Value::as_str) {
        let target = reference
            .strip_prefix("#/")
            .and_then(|path| path.split('/').try_fold(root, |node, key| node.get(key)));
        match target {
            Some(target) => check_schema(root, target, value, at, errors),
            None => errors.push(format!("{at}：找不到引用 {reference}")),
        }
        return;
    }
    if let Some(condition) = schema.get("if") {
        let mut condition_errors = Vec::new();
        check_schema(root, condition, value, at, &mut condition_errors);
        let branch = if condition_errors.is_empty() {
            "then"
        } else {
            "else"
        };
        if let Some(branch) = schema.get(branch) {
            check_schema(root, branch, value, at, errors);
        }
    }
    for keyword in ["anyOf", "oneOf"] {
        if let Some(options) = schema.get(keyword).and_then(Value::as_array) {
            let any = options.iter().any(|option| {
                let mut inner = Vec::new();
                check_schema(root, option, value, at, &mut inner);
                inner.is_empty()
            });
            if !any {
                errors.push(format!("{at}：不符合 {keyword} 的任何一个分支"));
            }
            return;
        }
    }
    if let Some(expected) = schema.get("type") {
        let names: Vec<&str> = match expected {
            Value::String(name) => vec![name.as_str()],
            Value::Array(list) => list.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        if !names.is_empty() && !names.iter().any(|name| type_matches(name, value)) {
            errors.push(format!("{at}：类型应为 {names:?}，实际是 {value}"));
            return;
        }
    }
    if let Some(constant) = schema.get("const")
        && constant != value
    {
        errors.push(format!("{at}：应为常量 {constant}"));
    }
    if let (Some(minimum), Some(number)) = (
        schema.get("minimum").and_then(Value::as_f64),
        value.as_f64(),
    ) && number < minimum
    {
        errors.push(format!("{at}：{number} 小于下限 {minimum}"));
    }
    if let (Some(maximum), Some(number)) = (
        schema.get("maximum").and_then(Value::as_f64),
        value.as_f64(),
    ) && number > maximum
    {
        errors.push(format!("{at}：{number} 大于上限 {maximum}"));
    }
    if let Some(object) = value.as_object() {
        let mut check_required = |required: &Value| {
            for name in required
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if !object.contains_key(name) {
                    errors.push(format!("{at}：缺少必填字段 {name}"));
                }
            }
        };
        if let Some(required) = schema.get("required") {
            check_required(required);
        }
        if let Some(dependencies) = schema.get("dependentRequired").and_then(Value::as_object) {
            for (name, required) in dependencies {
                if object.contains_key(name) {
                    check_required(required);
                }
            }
        }
        let properties = schema.get("properties").and_then(Value::as_object);
        for (name, child) in object {
            match properties.and_then(|properties| properties.get(name)) {
                Some(child_schema) => {
                    check_schema(root, child_schema, child, &format!("{at}.{name}"), errors);
                }
                None if schema.get("additionalProperties") == Some(&Value::Bool(false)) => {
                    errors.push(format!("{at}：多出字段 {name}"));
                }
                None => {}
            }
        }
    }
    if let Some(list) = value.as_array() {
        if schema["minItems"]
            .as_u64()
            .is_some_and(|min| (list.len() as u64) < min)
        {
            errors.push(format!("{at}：元素少于下限"));
        }
        if schema["uniqueItems"] == true
            && list
                .iter()
                .enumerate()
                .any(|(i, item)| list[..i].contains(item))
        {
            errors.push(format!("{at}：元素重复"));
        }
        if let Some(items) = schema.get("items") {
            for (index, child) in list.iter().enumerate() {
                check_schema(root, items, child, &format!("{at}[{index}]"), errors);
            }
        }
    }
}

/// 从子进程的环境里去掉全部 `CLAIRMAP_` 开头的变量（不区分大小写：Windows 上变量名不区分大小写，
/// 小写的写法在那里同样生效）：既有从测试进程继承来的，也有之前在这个命令上设置过的。
/// 测试结果因此不受开发机或 CI 上设置的目录变量与配置的环境变量层影响（ARC-013）。
pub fn without_clairmap_env(command: &mut Command) {
    const PREFIX: &str = "CLAIRMAP_";
    let is_clairmap = |name: &std::ffi::OsStr| {
        name.to_string_lossy()
            .get(..PREFIX.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(PREFIX))
    };
    let inherited: Vec<std::ffi::OsString> = std::env::vars_os()
        .map(|(name, _)| name)
        .filter(|name| is_clairmap(name))
        .collect();
    let explicit: Vec<std::ffi::OsString> = command
        .get_envs()
        .filter(|(name, value)| value.is_some() && is_clairmap(name))
        .map(|(name, _)| name.to_os_string())
        .collect();
    for name in inherited.iter().chain(&explicit) {
        command.env_remove(name);
    }
    command
        .env_remove("CLAIRMAP_KEY_DIR")
        .env_remove("CLAIRMAP_DATA_DIR");
}
