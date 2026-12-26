"""PR 快档完成后估算全档分片，并把超阈值情况写进摘要。"""
import argparse
import ast
import json
from pathlib import Path
import re
import subprocess
import sys
import tomllib

ROOT = Path(__file__).resolve().parents[2]
TABLE = tomllib.loads((ROOT / "xtask/test-shards.toml").read_text(encoding="utf-8"))
MEASURED = TABLE["measured_tests"]
WINDOWS_ESTIMATES = TABLE["estimates"]["windows_full_minutes"]
LINUX_ESTIMATES = TABLE["estimates"]["linux_full_minutes"]
DEFAULT_NEW_SECONDS = 60.0
DEFAULT_OLD_SECONDS = 10.0
ANSI = re.compile(r"\x1b\[[0-?]*[ -/]*[@-~]")


class EstimateError(RuntimeError):
    pass


def run(args):
    proc = subprocess.run(
        args,
        cwd=ROOT,
        text=True,
        encoding="utf-8",
        errors="replace",
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        check=False,
    )
    if proc.returncode:
        raise EstimateError(f"命令失败（{proc.returncode}）：{' '.join(args)}\n{proc.stdout[-4000:]}")
    return proc.stdout


def new_test_names(base):
    changed = run(["git", "diff", "--name-only", base, "HEAD", "--", "crates", "xtask"]).splitlines()
    names = set()
    pattern = re.compile(r"#\[(?:(?:\w+)::)*test(?:\([^\n]*\))?\][\s\S]{0,300}?fn\s+(?:r#)?(\w+)")
    for path in changed:
        if not path.endswith(".rs"):
            continue
        try:
            before = run(["git", "show", f"{base}:{path}"])
        except EstimateError:
            before = ""
        after = run(["git", "show", f"HEAD:{path}"])
        old = {m.group(1) for m in pattern.finditer(before)}
        names.update(m.group(1) for m in pattern.finditer(after) if m.group(1) not in old)
    return names


def measured_seconds(name):
    matches = []
    for entries in MEASURED.values():
        for key, value in entries.items():
            if name == key or name.endswith("::" + key):
                matches.append(float(value))
    if not matches or len(set(matches)) > 1:
        return None
    return matches[0]


def list_args(args):
    # ci-list-test-args 已经把 libtest 分隔符放进参数。再加一个分隔符会把 --list 变成测试过滤词。
    return [*args, "--list"] if "--" in args else [*args, "--", "--list"]


def parse_list_output(output):
    target = None
    entries = []
    for raw in output.splitlines():
        line = ANSI.sub("", raw).strip()
        if line.startswith("Running ") and line.endswith(")"):
            target = line.rsplit(" (", 1)[-1][:-1]
        elif line.startswith("Doc-tests "):
            target = line.split()[-1] + " 文档测试"
        elif line.endswith(": test"):
            if target is None:
                raise EstimateError(f"列举输出缺少测试目标：{line}")
            entries.append((target, line.removesuffix(": test")))
    if not entries:
        raise EstimateError("列举输出为空，未找到任何测试。估算未完成")
    return entries


def listed(args):
    return parse_list_output(run(["cargo", *list_args(args)]))


def self_test():
    sample = (
        'Running unittests \"target/测试\\n目标.exe\" (target/测试\\n目标.exe)\n'
        "模块一::same: test\n"
        "模块二::same: test\n"
        "Doc-tests crate\n"
        "crate::doc: test\n"
    )
    entries = parse_list_output(sample)
    assert "测试" in entries[0][0]
    assert entries[0][1] == "模块一::same"
    assert entries[1][1] == "模块二::same"
    assert entries[2] == ("crate 文档测试", "crate::doc")
    assert list_args(["test", "--workspace", "--", "modules::x"]) == [
        "test", "--workspace", "--", "modules::x", "--list"
    ]
    assert list_args(["test", "--workspace"]) == ["test", "--workspace", "--", "--list"]
    assert WINDOWS_ESTIMATES == [51.0, 59.0, 58.0, 60.0, 25.0, 20.0, 45.0, 25.0, 40.0]
    assert len(WINDOWS_ESTIMATES) == 9 and max(WINDOWS_ESTIMATES) <= 75
    assert LINUX_ESTIMATES == [44.0, 33.0, 38.0, 40.0]
    print("估算脚本自测通过（清单参数、路径、同名函数和表头估算）")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--os", choices=["windows-2022", "ubuntu-22.04", "ubuntu-24.04"])
    parser.add_argument("--base", default="HEAD^1")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        self_test()
        return
    if args.os is None:
        parser.error("需要 --os")
    total = 9 if args.os == "windows-2022" else 4
    added = new_test_names(args.base)
    shard_totals = []
    unknown_new = 0
    estimates = WINDOWS_ESTIMATES if args.os == "windows-2022" else LINUX_ESTIMATES
    if len(estimates) != total:
        raise EstimateError("分片表头估算数量与片数不一致")
    for k in range(1, total + 1):
        shard = json.loads(run(["cargo", "xtask", "ci-list-test-args", "--full", "--test-shard", f"{k}/{total}", "--timed-test-shards"]))
        entries = listed(shard["workspace"])
        for _, name in entries:
            if measured_seconds(name) is None and name.rsplit("::", 1)[-1] in added:
                unknown_new += 1
        shard_totals.append(float(estimates[k - 1]))
    print(f"全档估算基线：24989a81，同一条列举命令与 test-shards.toml 表头，{args.os} {total} 片")
    print("| 片 | 估算分钟 |")
    print("| --- | ---: |")
    for k, minutes in enumerate(shard_totals, 1):
        print(f"| {k}/{total} | {minutes:.1f} |")
    print(f"未定份量新增测试：{unknown_new} 条，按 {DEFAULT_NEW_SECONDS:.0f} 秒偏大值计入")
    warnings = [f"{k}/{total} 估算 {minutes:.1f} 分钟，超过 90 分钟" for k, minutes in enumerate(shard_totals, 1) if minutes > 90]
    if unknown_new > 50:
        warnings.append(f"有 {unknown_new} 条新增测试未定份量，超过 50 条")
    if warnings:
        for warning in warnings:
            print(f"::warning title=CI 分片估算::{warning}")
        print("摘要提醒：" + "；".join(warnings))
    else:
        print("摘要提醒：没有超过 90 分钟的片，也没有超过 50 条未定份量新增测试。")


if __name__ == "__main__":
    try:
        main()
    except (EstimateError, OSError, ValueError, json.JSONDecodeError) as error:
        print(f"::warning title=CI 分片估算::估算未完成：{error}")
        print(f"估算未完成，结果不可信：{error}")
        sys.exit(2)
