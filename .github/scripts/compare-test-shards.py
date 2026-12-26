"""手动观察用，仅由 `observe` 工作流调用，按 Cargo 目标和名称逐项比对清单。"""
from collections import Counter
import json
import os
from pathlib import Path, PurePath
import re
import subprocess
import sys


LEGACY_FILTERS = (
    "modules::ingest", "modules::extract", "doctor::tests",
    "modules::project", "infra::sandbox", "commands::rule_tests",
)
SLOW = re.compile(r"(?:^|::)slow_ci_")
CARGO_ENV = {**os.environ, "CARGO_TERM_COLOR": "never"}


def output(args, *, merge_stderr=False):
    proc = subprocess.run(
        ["cargo", *args], stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT if merge_stderr else None,
        env=CARGO_ENV, encoding="utf-8", errors="replace", check=False,
    )
    if proc.returncode:
        raise SystemExit(f"cargo {args!r} 退出 {proc.returncode}")
    return proc.stdout


def plan(full, k=None, n=None, timed=False):
    args = ["xtask", "ci-list-test-args"]
    if full:
        args.append("--full")
    if k is not None:
        args.extend(["--test-shard", f"{k}/{n}"])
    if timed:
        args.append("--timed-test-shards")
    return json.loads(output(args))


def listed(args, ignored=False):
    cmd = args.copy()
    if "--" not in cmd:
        cmd.append("--")
    cmd.append("--list")
    if ignored:
        cmd.append("--ignored")
    target = None
    entries = Counter()
    for line in output(cmd, merge_stderr=True).splitlines():
        if line.lstrip().startswith("Running ") and line.endswith(")"):
            executable = line.rsplit(" (", 1)[-1][:-1]
            target = PurePath(executable.replace("\\", "/")).name
        elif line.lstrip().startswith("Doc-tests "):
            target = line.split()[-1] + " 文档测试"
        elif line.endswith(": test"):
            if target is None:
                raise SystemExit("libtest 输出了测试名，Cargo 未报告对应测试目标")
            entries[target, line.removesuffix(": test")] += 1
    return entries


def filtered_args(args):
    return args[args.index("--") + 1:] if "--" in args else []


def inspect_partition(baseline, pieces, label):
    combined = sum(pieces, Counter())
    duplicates = Counter({entry: count - 1 for entry, count in combined.items() if count > 1})
    missing = baseline - combined
    added = combined - baseline
    print(
        f"{label} 无分片 {baseline.total()}，各片 {[part.total() for part in pieces]}，"
        f"重复 {sum(duplicates.values())}，缺失 {missing.total()}，新增 {added.total()}",
        flush=True,
    )
    print("差异原文：")
    if duplicates:
        for entry, count in sorted(duplicates.items()):
            print(f"  重复 {count} 次：{entry[0]}::{entry[1]}")
    if missing:
        for entry, count in sorted(missing.items()):
            print(f"  缺失 {count} 次：{entry[0]}::{entry[1]}")
    if added:
        for entry, count in sorted(added.items()):
            print(f"  多出 {count} 次：{entry[0]}::{entry[1]}")
    if not duplicates and not missing and not added:
        print("  无")
    if duplicates or missing or added:
        sys.exit("逐名比对失败")


def compare(os_name, full, total):
    mode = "全档" if full else "快档"
    baseline_sha = os.environ.get("TEST_INVENTORY_BASE", "24989a81")
    print(f"开始逐名比对 {os_name} {mode}，生产矩阵 {total} 片", flush=True)
    print(f"基线提交 {baseline_sha}，清单命令由 cargo xtask ci-list-test-args 生成后执行 cargo test -- --list", flush=True)
    source_diff = subprocess.run(
        ["git", "diff", "--name-only", baseline_sha, "HEAD", "--", "crates"],
        cwd=Path(__file__).resolve().parents[2], capture_output=True, text=True, check=False,
    ).stdout.splitlines()
    if source_diff:
        print("基线与当前提交的 crates 源文件差异：")
        print("\n".join(f"  {path}" for path in source_diff))
        sys.exit("当前提交含产品源文件变化，不能把当前清单冒充基线清单")
    base = plan(full)
    baseline = listed(base["workspace"])
    if not baseline:
        sys.exit("工作区基线清单为空")
    ignored = listed(base["workspace"], ignored=True) if full else Counter()
    if ignored - baseline:
        sys.exit("忽略项超出基线清单")
    first = plan(full, 1, total, timed=True)
    if base["workers"] != first["workers"]:
        sys.exit("独立 worker 测试命令与基线不一致")

    for n, timed in [(2, False), (total, True)]:
        pieces = []
        for k in range(1, n + 1):
            shard = plan(full, k, n, timed=timed)
            if shard["workers"] != (base["workers"] if k == 1 else []):
                sys.exit(f"{k}/{n} 的独立 worker 测试命令与基线不一致")
            if not timed:
                words = list(LEGACY_FILTERS)
                if os_name == "windows-2022" and not full:
                    words.extend(("modules::graph", "modules::llm", "modules::parse"))
                expected = words if k == 1 else [arg for word in words for arg in ("--skip", word)]
                if not full:
                    expected.extend(("--skip", "slow_ci_"))
                if filtered_args(shard["workspace"]) != expected:
                    sys.exit(f"{k}/2 的 libtest 参数与旧版不一致")
            pieces.append(listed(shard["workspace"]))
        suffix = "（按用时）" if timed else "（旧版过滤参数）"
        inspect_partition(baseline, pieces, f"{os_name} {mode} 工作区 {n} 片{suffix}")
        if timed and full:
            for k, piece in enumerate(pieces, 1):
                for target, name in sorted(piece):
                    if SLOW.search(name):
                        state = "已忽略" if ignored[target, name] else "应运行"
                        print(f"{os_name} {mode} 工作区 {k}/{n} {name} {state}")

    for old_args, args in zip(base["workers"], first["workers"], strict=True):
        target = args[args.index("--target") + 1] if "--target" in args else "宿主"
        entries = listed(args)
        if not entries:
            sys.exit(f"worker {target} 清单为空")
        inspect_partition(listed(old_args), [entries], f"{os_name} {mode} test-kinds worker {target}（第 1 片）")
        for _, name in sorted(entries):
            if SLOW.search(name):
                if not full:
                    sys.exit(f"快档意外选中了慢测试 {name}")
                print(f"{os_name} {mode} test-kinds worker {target} 1/{total} {name} 应运行")


def main():
    os_name = sys.argv[1]
    if os_name != "ubuntu-22.04":
        compare(os_name, False, 6 if os_name == "windows-2022" else 2)
    compare(os_name, True, {"ubuntu-22.04": 4, "ubuntu-24.04": 4, "windows-2022": 6}[os_name])


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    main()
