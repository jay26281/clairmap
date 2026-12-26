"""手动观察用，仅由 `observe` 工作流调用，按 Cargo 目标和名称逐项比对清单。"""
from collections import Counter
import io
import json
import os
from pathlib import Path, PurePath
import tarfile
import tempfile
import re
import subprocess
import sys


LEGACY_FILTERS = (
    "modules::ingest", "modules::extract", "doctor::tests",
    "modules::project", "infra::sandbox", "commands::rule_tests",
)
SLOW = re.compile(r"(?:^|::)slow_ci_")
CARGO_ENV = {**os.environ, "CARGO_TERM_COLOR": "never"}


def output(args, *, cwd=None, merge_stderr=False):
    proc = subprocess.run(
        ["cargo", *args], cwd=cwd, stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT if merge_stderr else None,
        env=CARGO_ENV, encoding="utf-8", errors="replace", check=False,
    )
    if proc.returncode:
        raise SystemExit(f"cargo {args!r} 退出 {proc.returncode}")
    return proc.stdout


def plan(full, k=None, n=None, timed=False, cwd=None):
    args = ["xtask", "ci-list-test-args"]
    if full:
        args.append("--full")
    if k is not None:
        args.extend(["--test-shard", f"{k}/{n}"])
    if timed:
        args.append("--timed-test-shards")
    return json.loads(output(args, cwd=cwd))


def listed(args, ignored=False, cwd=None):
    cmd = args.copy()
    if "--" not in cmd:
        cmd.append("--")
    cmd.append("--list")
    if ignored:
        cmd.append("--ignored")
    target = None
    entries = Counter()
    for line in output(cmd, cwd=cwd, merge_stderr=True).splitlines():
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
    if not baseline:
        sys.exit(f"{label} 基线清单为空")
    if not any(pieces):
        sys.exit(f"{label} 分片清单为空")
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


def inspect_ignored(baseline, current, label):
    missing = baseline - current
    added = current - baseline
    if not missing and not added:
        return
    print(f"{label} ignored 集合不一致：")
    for entry, count in sorted(missing.items()):
        print(f"  基线有、当前无 {count} 次：{entry[0]}::{entry[1]}")
    for entry, count in sorted(added.items()):
        print(f"  当前有、基线无 {count} 次：{entry[0]}::{entry[1]}")
    sys.exit("ignored 集合比对失败")


def baseline_checkout(sha):
    root = Path(__file__).resolve().parents[2]
    archive = subprocess.run(
        ["git", "archive", sha], cwd=root, stdout=subprocess.PIPE,
        stderr=subprocess.PIPE, check=False,
    )
    if archive.returncode:
        detail = archive.stderr.decode("utf-8", "replace")
        raise SystemExit(f"无法读取基线 {sha}（git archive 返回 {archive.returncode}）：{detail}")
    temp = tempfile.TemporaryDirectory(prefix="clairmap-test-inventory-")
    try:
        with tarfile.open(fileobj=io.BytesIO(archive.stdout), mode="r:") as bundle:
            bundle.extractall(temp.name)
    except (OSError, tarfile.TarError) as error:
        temp.cleanup()
        raise SystemExit(f"无法解出基线 {sha}：{error}") from error
    return temp, Path(temp.name)


def compare(os_name, full, total, baseline_root, baseline_sha):
    mode = "全档" if full else "快档"
    print(f"开始逐名比对 {os_name} {mode}，生产矩阵 {total} 片", flush=True)
    print(f"基线提交 {baseline_sha}，单独检出后执行 cargo test -- --list", flush=True)
    current_base_args = plan(full)
    baseline_base_args = plan(full, cwd=baseline_root)
    baseline = listed(baseline_base_args["workspace"], cwd=baseline_root)
    current_base = listed(current_base_args["workspace"])
    if not baseline:
        sys.exit("基线工作区测试清单为空")
    if not current_base:
        sys.exit("当前工作区测试清单为空")
    inspect_partition(baseline, [current_base], f"当前提交与 {baseline_sha} 的 {mode} 无分片清单")
    ignored = listed(baseline_base_args["workspace"], ignored=True, cwd=baseline_root) if full else Counter()
    current_ignored = listed(current_base_args["workspace"], ignored=True) if full else Counter()
    if ignored - baseline:
        sys.exit("基线 ignored 清单超出基线清单")
    if current_ignored - current_base:
        sys.exit("当前 ignored 清单超出当前清单")
    inspect_ignored(ignored, current_ignored, f"{os_name} {mode}")
    first = plan(full, 1, total, timed=True)
    if current_base_args["workers"] and not first["workers"]:
        sys.exit("当前首片缺少 worker 命令")

    for n, timed in [(2, False), (total, True)]:
        pieces = []
        for k in range(1, n + 1):
            shard = plan(full, k, n, timed, cwd=None)
            if shard["workers"] and k != 1:
                sys.exit(f"{k}/{n} 不应运行独立 worker")
            if k == 1 and current_base_args["workers"] != shard["workers"]:
                sys.exit(f"{k}/{n} 的独立 worker 测试命令与无分片不一致")
            if not timed:
                words = list(LEGACY_FILTERS)
                if os_name == "windows-2022" and not full:
                    words.extend(("modules::graph", "modules::llm", "modules::parse"))
                expected = words if k == 1 else [arg for word in words for arg in ("--skip", word)]
                if not full:
                    expected.extend(("--skip", "slow_ci_"))
                if filtered_args(shard["workspace"]) != expected:
                    sys.exit(f"{k}/2 的 libtest 参数与旧版不一致")
            piece = listed(shard["workspace"])
            if full and not piece:
                sys.exit(f"{os_name} {mode} {k}/{n} 工作区清单为空")
            pieces.append(piece)
        suffix = "（按用时）" if timed else "（旧版过滤参数）"
        inspect_partition(baseline, pieces, f"{os_name} {mode} 工作区 {n} 片{suffix}")
        if timed and full:
            for k, piece in enumerate(pieces, 1):
                for target, name in sorted(piece):
                    if SLOW.search(name):
                        state = "已忽略" if ignored[target, name] else "应运行"
                        print(f"{os_name} {mode} 工作区 {k}/{n} {name} {state}")

    baseline_workers = baseline_base_args["workers"]
    current_workers = current_base_args["workers"]
    if len(current_workers) != len(baseline_workers):
        sys.exit("worker 数量与基线不一致")
    for old_args, args in zip(baseline_workers, current_workers, strict=True):
        target = args[args.index("--target") + 1] if "--target" in args else "宿主"
        expected = listed(old_args, cwd=baseline_root)
        entries = listed(args)
        if not expected:
            sys.exit(f"基线 worker {target} 清单为空")
        if not entries:
            sys.exit(f"当前 worker {target} 清单为空")
        inspect_partition(expected, [entries], f"{os_name} {mode} test-kinds worker {target}")
        for _, name in sorted(entries):
            if SLOW.search(name):
                if not full:
                    sys.exit(f"快档意外选中了慢测试 {name}")
                print(f"{os_name} {mode} test-kinds worker {target} 1/{total} {name} 应运行")

def main():
    if len(sys.argv) != 2:
        raise SystemExit("用法：compare-test-shards.py <ubuntu-22.04|ubuntu-24.04|windows-2022>")
    os_name = sys.argv[1]
    baseline_sha = os.environ.get("TEST_INVENTORY_BASE", "24989a81")
    temp, baseline_root = baseline_checkout(baseline_sha)
    try:
        if os_name != "ubuntu-22.04":
            compare(os_name, False, 9 if os_name == "windows-2022" else 2, baseline_root, baseline_sha)
        compare(os_name, True, {"ubuntu-22.04": 6, "ubuntu-24.04": 6, "windows-2022": 9}[os_name], baseline_root, baseline_sha)
    finally:
        temp.cleanup()


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    main()
