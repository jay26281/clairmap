"""PR 快档完成后估算全档分片，并把超阈值情况写进摘要。"""
import argparse
import json
from pathlib import Path
import re
import subprocess
import sys
import tomllib

ROOT = Path(__file__).resolve().parents[2]
MEASURED = tomllib.loads((ROOT / "xtask/test-shards.toml").read_text(encoding="utf-8"))["measured_tests"]
DEFAULT_NEW_SECONDS = 60.0
DEFAULT_OLD_SECONDS = 10.0


def run(args):
    proc = subprocess.run(args, cwd=ROOT, text=True, encoding="utf-8", errors="replace", capture_output=True)
    if proc.returncode:
        sys.exit(f"命令失败：{' '.join(args)}\n{proc.stdout}\n{proc.stderr}")
    return proc.stdout


def new_test_names(base):
    try:
        changed = run(["git", "diff", "--name-only", base, "HEAD", "--", "crates", "xtask"]).splitlines()
    except SystemExit:
        return set()
    names = set()
    pattern = re.compile(r"#\[(?:(?:\w+)::)*test(?:\([^\n]*\))?\][\s\S]{0,300}?fn\s+(?:r#)?(\w+)")
    for path in changed:
        if not path.endswith(".rs"):
            continue
        try:
            before = run(["git", "show", f"{base}:{path}"]) if path else ""
        except SystemExit:
            before = ""
        after = run(["git", "show", f"HEAD:{path}"])
        old = {m.group(1) for m in pattern.finditer(before)}
        names.update(m.group(1) for m in pattern.finditer(after) if m.group(1) not in old)
    return names


def measured_seconds(name):
    values = []
    for entries in MEASURED.values():
        for key, value in entries.items():
            if name == key or name.endswith("::" + key):
                values.append(float(value))
    return max(values) if values else None


def listed(args):
    output = run(["cargo", *args, "--", "--list"])
    target = None
    names = []
    for line in output.splitlines():
        line = line.strip()
        if line.startswith("Running ") and line.endswith(")"):
            target = line.rsplit(" (", 1)[-1][:-1]
        elif line.startswith("Doc-tests "):
            target = line.split()[-1] + " 文档测试"
        elif line.endswith(": test") and target is not None:
            names.append((target, line.removesuffix(": test")))
    return names


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--os", required=True, choices=["windows-2022", "ubuntu-22.04", "ubuntu-24.04"])
    parser.add_argument("--base", default="HEAD^1")
    args = parser.parse_args()
    total = 6 if args.os == "windows-2022" else 4
    added = new_test_names(args.base)
    shard_totals = []
    unknown_new = 0
    for k in range(1, total + 1):
        shard = json.loads(run(["cargo", "xtask", "ci-list-test-args", "--full", "--test-shard", f"{k}/{total}", "--timed-test-shards"]))
        entries = listed(shard["workspace"])
        seconds = 0.0
        for _, name in entries:
            value = measured_seconds(name)
            if value is None:
                leaf = name.rsplit("::", 1)[-1]
                if leaf in added:
                    value = DEFAULT_NEW_SECONDS
                    unknown_new += 1
                else:
                    value = DEFAULT_OLD_SECONDS
            seconds += value
        minutes = seconds / 60 / 4
        shard_totals.append(minutes)
    print(f"全档估算基线：24989a81，同一条 cargo test --workspace -- --list 命令，{args.os} {total} 片")
    print("| 片 | 估算分钟 |")
    print("| --- | ---: |")
    for k, minutes in enumerate(shard_totals, 1):
        print(f"| {k}/{total} | {minutes:.1f} |")
    print(f"未定份量新增测试：{unknown_new} 条，按 {DEFAULT_NEW_SECONDS:.0f} 秒偏大值计入")
    warnings = []
    for k, minutes in enumerate(shard_totals, 1):
        if minutes > 90:
            warnings.append(f"{k}/{total} 估算 {minutes:.1f} 分钟，超过 90 分钟")
    if unknown_new > 50:
        warnings.append(f"有 {unknown_new} 条新增测试未定份量，超过 50 条")
    if warnings:
        for warning in warnings:
            print(f"::warning title=CI 分片估算::{warning}")
        print("摘要提醒：" + "；".join(warnings))
    else:
        print("摘要提醒：没有超过 90 分钟的片，也没有超过 50 条未定份量新增测试。")


if __name__ == "__main__":
    main()
