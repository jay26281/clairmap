//! build.rs —— 用 cc crate 把补丁后的 UnRAR（`native/unrar/src`）与薄层（`native/shim`）编成静态库，链进 clairmap-worker
//! （ADR-0036 D65 第 4 点：RAR 用 UnRAR；UnRAR 的补丁见 `native/unrar/PATCHES.md`）。
//!
//! 目标与编译器的搭配（按编译器区分选项，不写死 gcc / clang 专有的）：
//!  - `*-linux-musl`（worker 的产品形态，静态 PIE）：用 Zig 0.17.1 编 C++。cc crate 的编译器换成 `OUT_DIR` 里的两个包装脚本
//!    （zig-cc / zig-cxx）：它们丢掉 cc 按 clang 习惯传来的 `--target=<四段三元组>`（Zig 不认双横线写法），目标由脚本自己给，
//!    其余参数原样转给 `zig cc` / `zig c++`。链接仍由工具链自带的 rust-lld 与 link-self-contained 完成（`.cargo/config.toml`
//!    不改）：Zig 编出来的 C++ 目标需要 libc++ / libc++abi，这里让 Zig 链接一个空壳程序，从它的 `ZIG_VERBOSE_LINK` 输出里
//!    读出这两个静态库在 Zig 缓存里的路径，再用 `cargo:rustc-link-search` / `rustc-link-lib` 交给 rustc。Zig 的可执行文件
//!    取自环境变量 [`ZIG_ENV`]（没设时用 PATH 上的 `zig`）；找不到时构建失败，错误里说明设哪个变量。
//!  - 宿主 Linux（gnu，`cargo test` 用）与其他非 MSVC 目标：cc crate 的缺省做法（系统的 cc / c++）。
//!  - Windows MSVC：cc crate 的缺省做法（自动找 cl.exe，`+crt-static` 时自动用 `/MT`），只另加 C++ 异常与源码编码的开关。
//!    这一侧没有在 Linux 上编过，见交付报告。
//!
//! 编译开关：`RARDLL`（UnRAR 的嵌入模式：不提示、不交互，解出的数据经 UCM_PROCESSDATA 回调交出）、`SILENT`（不打印）、
//! [`EMBEDDED`]（clairmap 的补丁开关：单线程、不取系统随机数、不加载 Crypt32.dll、Windows 上只导入 kernel32）。UnRAR 按单线程编：上游只在 Windows 上
//! 无条件定义 `RAR_SMP`，补丁用宏关掉；Unix 上本来就要 makefile 另给。解压算法没有动。
//!
//! 本文件只管编译与链接，不读任何不可信输入。

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Zig 可执行文件的环境变量（只对 `*-linux-musl` 目标有意义）。
const ZIG_ENV: &str = "CLAIRMAP_ZIG";

/// clairmap 的 UnRAR 补丁开关（见 `native/unrar/PATCHES.md`）。
const EMBEDDED: &str = "CLAIRMAP_UNRAR_EMBEDDED";

/// 要编的 UnRAR 源文件清单（上游 makefile 的 lib 目标去掉入口 `main.cpp`、命令行的目录树扫描 `scantree.cpp`（Windows 清单里
/// 补回）与 C 接口 `dll.cpp`；下面的文件把其余 .cpp 包含进来）。
const UNRAR_FILES: &str = "native/unrar/files.txt";

/// 上游的 UnRARDll.vcxproj 比 Unix makefile 多编的四个文件（Windows 专有的代码路径引用它们；isnt.cpp / motw.cpp 整个在 _WIN_ALL 下）。
const UNRAR_FILES_WINDOWS: &[&str] = &["isnt.cpp", "motw.cpp", "rs.cpp", "scantree.cpp"];

fn main() {
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let target = env::var("TARGET").expect("TARGET");
    let musl = target.contains("linux-musl");
    let msvc = target.ends_with("msvc");

    println!("cargo:rerun-if-changed=native");
    println!("cargo:rerun-if-env-changed={ZIG_ENV}");

    let zig = if musl {
        Some(Zig::new(&out_dir, &target))
    } else {
        None
    };

    // 全部 C++ 源码只走一个 cc::Build：cc 对 C++ 构建会发一条带修饰符的标准库链接指令，rustc 不接受它出现两次。
    let mut build = cc::Build::new();
    build
        .target(&target)
        .host(&env::var("HOST").expect("HOST"))
        .cpp(true)
        .opt_level(2)
        .warnings(false)
        .cargo_metadata(true)
        // UnRAR 有严格别名规则下的老写法（它自己的 makefile 也关掉它）
        .flag_if_supported("-fno-strict-aliasing")
        .define("RARDLL", None)
        .define("SILENT", None)
        .define(EMBEDDED, None)
        .include("native/unrar/src")
        .include("native/shim");
    if !msvc {
        // Rust 的 musl 目标缺省链成静态 PIE（rcrt1.o），C/C++ 目标必须是 PIC 的；Zig 自带的 libc++ 本来就是
        build.pic(true);
    }
    if msvc {
        // C++ 异常（UnRAR 靠 throw/catch 传错误）要 /EHsc 才按标准展开；源码与注释一律按 UTF-8 读
        build.flag("/EHsc").flag("/utf-8");
    }
    if let Some(zig) = &zig {
        build
            .compiler(zig.cxx())
            .cpp_link_stdlib("static:-bundle=c++");
        // Zig 自带的 compiler_rt 里 __cpu_model 只是全零占位：由薄层定义并按 cpuid 初始化（只在 x86_64 上）
        if target.contains("x86_64") {
            build.define("CLAIRMAP_DEFINE_CPU_MODEL", None);
            build.file("native/shim/rar_cpu.cpp");
        }
    }
    let unrar = Path::new("native/unrar/src");
    for name in source_names(msvc) {
        build.file(unrar.join(name));
    }
    build.file("native/shim/rar.cpp");
    build.compile("clairmap_unrar");

    if let Some(zig) = &zig {
        // c++ 在前、c++abi 在后（与 Zig 自己的链接命令一致），都排在薄层的静态库之后
        for (dir, name) in zig.find_cxx_runtime() {
            println!("cargo:rustc-link-search=native={}", dir.display());
            if let Some(name) = name {
                println!("cargo:rustc-link-lib=static:-bundle={name}");
            }
        }
    }
}

/// UnRAR 源文件名（相对 `native/unrar/src`）：清单文件里的每一行，Windows 另加四个。
fn source_names(msvc: bool) -> Vec<String> {
    let list = std::fs::read_to_string(UNRAR_FILES)
        .unwrap_or_else(|error| panic!("读取 {UNRAR_FILES} 失败：{error}"));
    let mut names: Vec<String> = list
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect();
    if msvc {
        names.extend(UNRAR_FILES_WINDOWS.iter().map(|name| (*name).to_owned()));
    }
    assert!(!names.is_empty(), "{UNRAR_FILES} 是空的");
    names
}

/// Zig 0.17.1 的包装（只在 `*-linux-musl` 目标上用）。
struct Zig {
    exe: PathBuf,
    /// Zig 写法的目标，如 x86_64-linux-musl
    target: String,
    cxx: PathBuf,
    out_dir: PathBuf,
}

impl Zig {
    fn new(out_dir: &Path, target: &str) -> Self {
        // 包装脚本是 sh 脚本：musl 目标的 C++ 只在 Unix 主机上构建，Windows 主机交叉到 musl 不在支持之列。
        if !cfg!(unix) {
            panic!(
                "构建 musl 目标的 clairmap-worker 要用 sh 包装脚本调 Zig，只在 Unix 主机上支持（目标 {target}）"
            );
        }
        let exe = env::var_os(ZIG_ENV)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("zig"));
        // 找得到、跑得起来才往下走：找不到时给出清楚的说明（说清楚设哪个环境变量）
        let version = Command::new(&exe)
            .arg("version")
            .output()
            .unwrap_or_else(|error| {
                panic!(
                    "构建 Linux musl 目标的 clairmap-worker 要用 Zig 0.17.1 编 C++（UnRAR 的 RAR 解压，ADR-0036 D65 第 4 点），\
                     但运行 `{}` 失败（{error}）。请把环境变量 {ZIG_ENV} 设为 zig 可执行文件的路径；\
                     下载地址与 SHA-256 见 .github/scripts/install-zig.sh（ci.yml 的“安装 Zig”一步用的就是它）",
                    exe.display()
                )
            });
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&version.stdout),
            String::from_utf8_lossy(&version.stderr)
        );
        if !version.status.success() || !text.trim().starts_with("0.17") {
            panic!(
                "构建 Linux musl 目标的 clairmap-worker 要用 Zig 0.17.1（验证过的版本），`{} --version` 给出：{}。\
                 请把环境变量 {ZIG_ENV} 指向 Zig 0.17.1 的 zig 可执行文件",
                exe.display(),
                text.trim()
            );
        }
        // x86_64-unknown-linux-musl → x86_64-linux-musl（Zig 不认 “unknown” 这一段）
        let ztarget = target.replace("unknown-linux-musl", "linux-musl");
        let cxx = write_wrapper(out_dir, &exe, &ztarget, "c++");
        Self {
            exe,
            target: ztarget,
            cxx,
            out_dir: out_dir.to_path_buf(),
        }
    }

    fn cxx(&self) -> &Path {
        &self.cxx
    }

    /// 让 Zig 链接一个用到 libc++ 与异常的空壳程序，从 `ZIG_VERBOSE_LINK` 的输出里读出
    /// `libc++abi.a`、`libc++.a` 所在的缓存目录。第一次会从源码编 libc++（2 核机约 3 分钟），之后走缓存。
    fn find_cxx_runtime(&self) -> Vec<(PathBuf, Option<&'static str>)> {
        let src = self.out_dir.join("zig_probe.cpp");
        std::fs::write(
            &src,
            b"#include <vector>\n#include <stdexcept>\nint probe(int n) { try { std::vector<int> v(n); return (int)v.size(); } catch (...) { return -1; } }\nint main() { return probe(3) == 3 ? 0 : 1; }\n",
        )
        .expect("write probe");
        let bin = self.out_dir.join("zig_probe");
        let output = Command::new(&self.exe)
            .args(["c++", "-target", &self.target, "-O2"])
            .arg(&src)
            .arg("-o")
            .arg(&bin)
            .env("ZIG_VERBOSE_LINK", "1")
            .output()
            .unwrap_or_else(|error| {
                panic!("运行 Zig 的探测链接失败（{ZIG_ENV} 指向的 zig 跑不起来）：{error}")
            });
        if !output.status.success() {
            panic!(
                "Zig 的探测链接失败：\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        // libc++.a 的链接行由 cc crate 发（见上面的 cpp_link_stdlib），这里只补它的搜索路径；libc++abi 由这里发
        [("libc++.a", None), ("libc++abi.a", Some("c++abi"))]
            .iter()
            .map(|(file, lib)| {
                let path = text
                    .split_whitespace()
                    .find(|token| token.ends_with(file))
                    .unwrap_or_else(|| panic!("Zig 的链接命令里没有 {file}"));
                (
                    Path::new(path)
                        .parent()
                        .expect("静态库的父目录")
                        .to_path_buf(),
                    *lib,
                )
            })
            .collect()
    }
}

/// cc crate 只认一个可执行文件，所以用脚本包一层：丢掉它按 clang 习惯加的 `--target=…`（Zig 不认双横线写法，
/// 目标由脚本自己给），其余参数原样转给 `zig cc` / `zig c++`。
fn write_wrapper(out_dir: &Path, exe: &Path, target: &str, mode: &str) -> PathBuf {
    let path = out_dir.join(format!("zig-{mode}"));
    let script = format!(
        r#"#!/bin/sh
# 由 build.rs 生成：Zig 的包装。参数里没有换行，按行拆回去是为了保留带空格的参数。
exe={}
target={}
mode={}
filtered=""
skip=0
for a in "$@"; do
  if [ "$skip" = 1 ]; then skip=0; continue; fi
  case "$a" in
    --target=*) ;;
    -target) skip=1 ;;
    *) if [ -z "$filtered" ]; then filtered="$a"; else filtered="$filtered
$a"; fi ;;
  esac
done
IFS='
'
set -f
set -- $filtered
exec "$exe" "$mode" -target "$target" "$@"
"#,
        exe.display(),
        target,
        mode
    );
    std::fs::write(&path, script).expect("write wrapper");
    // 包装脚本只在 Unix 主机上构建 musl 目标时用（Windows 主机用不着它，见 `Zig::new` 开头的检查）；
    // 设执行权限位要用 Unix 的扩展 trait，所以只在 Unix 主机上编译这一段。
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    path
}
