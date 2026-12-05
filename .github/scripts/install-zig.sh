#!/usr/bin/env bash
# 安装 Zig 0.17.1（仅 Linux 的任务用）：沙箱 worker 是静态 musl 程序，里面的 UnRAR（C++）由 clairmap-worker 的 build.rs
# 用 Zig 的 clang 编成静态库（ADR-0036 D65 第 4 点）。从 ziglang.org 下载官方压缩包，核对 SHA-256 后解压到运行器的
# 临时目录，可执行文件的路径经环境变量 CLAIRMAP_ZIG 交给 build.rs（没设时 build.rs 找 PATH 上的 zig）。
# 版本与哈希和 xtask 的 sandbox_matrix.rs、build.rs 认的版本一致，`cargo xtask` 的测试核对本文件。
#
# 用法：GitHub Actions 的步骤里 `run: ./.github/scripts/install-zig.sh`，步骤带 `if: runner.os == 'Linux'`
# （Windows 上 worker 用 MSVC 编，不需要 Zig）。
set -euo pipefail

version=0.17.1
sha256=3581863e3cbcfd0fce0efc682ce7e9e93da96668a977791d356a26d2a7e9b17a
name="zig-$(uname -m)-linux-$version"
dir="${RUNNER_TEMP:-${TMPDIR:-/tmp}}/clairmap-zig-$version"

mkdir -p "$dir"
curl -fsSL --retry 3 "https://ziglang.org/download/$version/$name.tar.xz" -o "$dir/$name.tar.xz"
echo "$sha256  $dir/$name.tar.xz" | sha256sum -c -
tar -xJf "$dir/$name.tar.xz" -C "$dir"
test -x "$dir/$name/zig"
echo "CLAIRMAP_ZIG=$dir/$name/zig" >> "$GITHUB_ENV"
"$dir/$name/zig" version
