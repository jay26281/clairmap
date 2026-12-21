#!/usr/bin/env bash
# 汇总各任务的结果，决定这次运行算不算通过（工作流的 gate 任务用；main 的分支保护只把 gate 设为必需检查）。
#
# 用法：
#   ci-gate.sh <事件名> <docs_only> <gui_only> <任务=结果>...
#   ci-gate.sh --self-test
#
# 结果是 GitHub 给的四种之一：success、failure、cancelled、skipped。
#
# 为什么不能只看“有没有失败”：被跳过的任务在 GitHub 眼里算通过。前面的任务一失败，依赖它的任务就整个被跳过，
# 只查失败的话，这种情形会被当成全绿。所以这里逐项核对“该跑的跑了，并且成功”：
#   - 任何任务失败或被取消：不通过；
#   - changes 与 supply-chain 每次都要成功；
#   - 只改了文档（docs_only 为 true）：docs-checks 要成功；
#   - 只改了桌面界面（gui_only 为 true，且事件是 pull_request；可以夹带文档）：gui 要成功；
#   - 否则：test 的全部分片都要成功；推送 main 与手动触发使用全档，另要求 sandbox-matrix 与 windows-2022-checks 成功。
#     gui_only 只对 PR 生效。
# 不该跑的任务被跳过是正常的。
set -euo pipefail

judge() {
  local event="$1" docs_only="$2" gui_only="$3"
  shift 3
  local -A result=()
  local pair name failed=0
  for pair in "$@"; do
    name="${pair%%=*}"
    result["$name"]="${pair#*=}"
    echo "  $name：${pair#*=}"
    case "${pair#*=}" in
      success | skipped) ;;
      *)
        echo "不通过：$name 的结果是 ${pair#*=}"
        failed=1
        ;;
    esac
  done

  local required=(changes supply-chain)
  if [ "$docs_only" = true ]; then
    required+=(docs-checks)
  elif [ "$gui_only" = true ] && [ "$event" = pull_request ]; then
    required+=(gui)
  else
    required+=(test)
    case "$event" in
      push | workflow_dispatch) required+=(sandbox-matrix windows-2022-checks) ;;
    esac
  fi
  for name in "${required[@]}"; do
    case "${result[$name]:-没有给出}" in
      success) ;;
      skipped | 没有给出)
        echo "不通过：$name 应当运行并成功，实际是 ${result[$name]:-没有给出}"
        failed=1
        ;;
      *) ;; # 失败与取消上面已经报过
    esac
  done
  return "$failed"
}

# needs.test.result 只汇总已创建的片。自测另外核对工作流声明的片是否齐全。
self_test_matrix() {
  python3 -I - "$(dirname -- "${BASH_SOURCE[0]}")/../workflows/ci.yml" <<'PY'
from collections import Counter
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tomllib

workflow_path = Path(sys.argv[1]).resolve()
workflow = workflow_path.read_text(encoding="utf-8")
jobs = dict(re.findall(r"^  ([\w-]+):\n(.*?)(?=^  [\w-]+:|\Z)", workflow, re.M | re.S))
# 这里只读 test 矩阵的三个 JSON 分支与 gate 的行内 needs。
matrix = re.search(
    r"^ +include: \$\{\{ fromJSON\(github\.event_name == 'pull_request'\s+"
    r"&& '(\[[^']+\])'\s+\|\| github\.event_name == 'push'\s+"
    r"&& '(\[[^']+\])'\s+\|\| '(\[[^']+\])'\) \}\}$",
    jobs.get("test", ""),
    re.M,
)
gate = re.search(r"^ +needs: \[([^\]]*)\]$", jobs.get("gate", ""), re.M)
if matrix is None or gate is None:
    sys.exit("自测不符：无法读取 ci.yml 的 test 矩阵或 gate.needs")

expected = {
    "pull_request": {"ubuntu-24.04": 2, "windows-2022": 4},
    "push": {"ubuntu-22.04": 4, "ubuntu-24.04": 4, "windows-2022": 4},
    "workflow_dispatch": {"ubuntu-24.04": 4, "windows-2022": 4},
}
rows = {
    event: json.loads(encoded)
    for event, encoded in zip(expected, matrix.groups(), strict=True)
}
needs = {job.strip() for job in gate[1].split(",")}


def matrix_error(rows, needs):
    if "test" not in needs:
        return "gate.needs 缺少 test"
    for event, platforms in expected.items():
        required = Counter(
            (os, k, n) for os, n in platforms.items() for k in range(1, n + 1)
        )
        actual = Counter((row["os"], row["k"], row["n"]) for row in rows[event])
        if actual != required:
            return f"{event} 缺少 {list((required - actual).elements())}，多出 {list((actual - required).elements())}"
    return None


if error := matrix_error(rows, needs):
    sys.exit(f"自测不符：{error}")
pr = rows["pull_request"]
middle = {"os": "windows-2022", "k": 3, "n": 4}
missing = [row for row in pr if row != middle]
duplicate = missing + [{"os": "windows-2022", "k": 2, "n": 4}]
for label, trial, trial_needs in [
    ("少了中间一片", {**rows, "pull_request": missing}, needs),
    ("有重复片", {**rows, "pull_request": duplicate}, needs),
    ("gate.needs 缺少 test", rows, needs - {"test"}),
]:
    if matrix_error(trial, trial_needs) is None:
        sys.exit(f"自测不符：{label} 应当失败")
print(f"矩阵自测通过（{len(rows)} 个事件、{sum(map(len, rows.values()))} 个分片、3 个反例）")

# 只为新测试发用时表提示。名称已经命中一个组时，照常分给该组。
test_function = re.compile(
    r"^\s*#\[(?:test|\w+::test)(?:\([^\n]*\))?\][ \t]*\n"
    r"(?:[ \t]*(?:#\[[^\n]*\]|//[^\n]*)[ \t]*\n)*"
    r"[ \t]*(?:pub(?:\([^)]*\))? +)?(?:async +)?fn +(\w+)\b",
    re.M,
)


def new_unmeasured_tests(before, after, measured_names):
    return set(test_function.findall(after)) - set(test_function.findall(before)) - measured_names


sample = "#[test]\nfn existing() {}\n"
sample_after = sample + "#[test]\n#[cfg(unix)]\nfn added() {}\nfn helper() {}\n"
if new_unmeasured_tests(sample, sample_after, set()) != {"added"}:
    sys.exit("自测不符：须识别新增测试函数")
if new_unmeasured_tests(sample, sample_after, {"added"}):
    sys.exit("自测不符：已有用时记录的测试无需提醒")

if base := os.environ.get("SHARD_DIFF_BASE"):
    root = workflow_path.parents[2]
    if not base.strip("0"):
        base = "origin/main"

    def git_output(*args):
        return subprocess.run(
            ["git", *args], cwd=root, capture_output=True, text=True, encoding="utf-8",
        ).stdout

    table = tomllib.loads((root / "xtask/test-shards.toml").read_text(encoding="utf-8"))
    measured_names = {
        word.rsplit("::", 1)[-1]
        for groups in table.values()
        for group in groups
        for word in group
    }
    before, after = [], []
    for path in git_output("diff", "--name-only", "--no-renames", "-z", base, "HEAD", "--", "crates", "xtask").split("\0"):
        if path.endswith(".rs"):
            before.append(git_output("show", f"{base}:{path}"))
            after.append(git_output("show", f"HEAD:{path}"))
    unmeasured = new_unmeasured_tests("\n".join(before), "\n".join(after), measured_names)
    if unmeasured:
        names = "、".join(sorted(unmeasured)[:8])
        print(f"::warning title=分片用时表::新增 {len(unmeasured)} 条未逐例定权的测试（{names}）。按名称规则定片，请核对耗时并更新分配表。")
PY
}

# 自测：每一行是“期望（pass / fail）| 事件 | docs_only | gui_only | 各任务的结果”。
self_test() {
  local cases=(
    # 代码 PR：快档与依赖审计成功，专用机器矩阵跳过
    "pass|pull_request|false|false|changes=success docs-checks=skipped test=success sandbox-matrix=skipped windows-2022-checks=skipped supply-chain=success"
    # 只改文档的 PR：只跑 docs-checks
    "pass|pull_request|true|false|changes=success docs-checks=success test=skipped sandbox-matrix=skipped windows-2022-checks=skipped supply-chain=success"
    # 推送到 main：代码变更跑全档与两个专用机器矩阵
    "pass|push|false|false|changes=success docs-checks=skipped test=success sandbox-matrix=success windows-2022-checks=success supply-chain=success"
    "pass|push|true|false|changes=success docs-checks=success test=skipped sandbox-matrix=skipped windows-2022-checks=skipped supply-chain=success"
    # 手动触发：按全量跑
    "pass|workflow_dispatch|false|false|changes=success docs-checks=skipped test=success sandbox-matrix=success windows-2022-checks=success supply-chain=success"
    # 任何一个失败或被取消
    "fail|pull_request|false|false|changes=success docs-checks=skipped test=failure sandbox-matrix=skipped windows-2022-checks=skipped supply-chain=success"
    "fail|workflow_dispatch|false|false|changes=success docs-checks=skipped test=cancelled sandbox-matrix=success windows-2022-checks=success supply-chain=success"
    "fail|push|false|false|changes=success docs-checks=skipped test=success sandbox-matrix=success windows-2022-checks=failure supply-chain=success"
    "fail|push|false|false|changes=success docs-checks=skipped test=success sandbox-matrix=cancelled windows-2022-checks=success supply-chain=success"
    "fail|pull_request|false|false|changes=success docs-checks=skipped test=success sandbox-matrix=skipped windows-2022-checks=skipped supply-chain=failure"
    "fail|pull_request|true|false|changes=success docs-checks=failure test=skipped sandbox-matrix=skipped windows-2022-checks=skipped supply-chain=success"
    # changes 失败：后面的任务全被跳过，不能算通过
    "fail|pull_request||false|changes=failure docs-checks=skipped test=skipped sandbox-matrix=skipped windows-2022-checks=skipped supply-chain=success"
    # 该跑的被跳过
    "fail|pull_request|false|false|changes=success docs-checks=skipped test=skipped sandbox-matrix=skipped windows-2022-checks=skipped supply-chain=success"
    "fail|push|false|false|changes=success docs-checks=skipped test=success sandbox-matrix=skipped windows-2022-checks=success supply-chain=success"
    "fail|push|false|false|changes=success docs-checks=skipped test=success sandbox-matrix=success windows-2022-checks=skipped supply-chain=success"
    "fail|workflow_dispatch|false|false|changes=success docs-checks=skipped test=success sandbox-matrix=skipped windows-2022-checks=skipped supply-chain=success"
    "fail|pull_request|true|false|changes=success docs-checks=skipped test=skipped sandbox-matrix=skipped windows-2022-checks=skipped supply-chain=success"
    "fail|push|false|false|changes=success docs-checks=skipped test=skipped sandbox-matrix=success windows-2022-checks=success supply-chain=success"
    "fail|pull_request|false|false|changes=success docs-checks=skipped test=success sandbox-matrix=skipped windows-2022-checks=skipped supply-chain=skipped"
    # 漏传了一个该跑的任务
    "fail|push|false|false|changes=success docs-checks=skipped test=success sandbox-matrix=success supply-chain=success"
    # 只改了界面的 PR：gui 成功即可，test 与两个矩阵任务跳过
    "pass|pull_request|false|true|changes=success docs-checks=skipped test=skipped sandbox-matrix=skipped windows-2022-checks=skipped gui=success supply-chain=success"
    # 只改了界面又夹带文档的 PR：同样只要 gui 成功
    "pass|pull_request|false|true|changes=success docs-checks=skipped test=skipped sandbox-matrix=skipped windows-2022-checks=skipped gui=success supply-chain=success"
    # 界面的任务失败或被取消：不通过
    "fail|pull_request|false|true|changes=success docs-checks=skipped test=skipped sandbox-matrix=skipped windows-2022-checks=skipped gui=failure supply-chain=success"
    "fail|pull_request|false|true|changes=success docs-checks=skipped test=skipped sandbox-matrix=skipped windows-2022-checks=skipped gui=cancelled supply-chain=success"
    # 只改了界面却没有跑 gui（被跳过）：不通过
    "fail|pull_request|false|true|changes=success docs-checks=skipped test=success sandbox-matrix=success windows-2022-checks=success gui=skipped supply-chain=success"
    # 推送到 main 时 gui_only 不生效：按全量跑，test 被跳过就不通过
    "fail|push|false|true|changes=success docs-checks=skipped test=skipped sandbox-matrix=success windows-2022-checks=success gui=success supply-chain=success"
    "pass|push|false|true|changes=success docs-checks=skipped test=success sandbox-matrix=success windows-2022-checks=success gui=skipped supply-chain=success"
    # 只改了文档时 gui_only 不改变要求：docs-checks 成功即可
    "pass|pull_request|true|true|changes=success docs-checks=success test=skipped sandbox-matrix=skipped windows-2022-checks=skipped gui=skipped supply-chain=success"
  )
  local line expected event docs_only gui_only results actual wrong=0
  for line in "${cases[@]}"; do
    IFS='|' read -r expected event docs_only gui_only results <<<"$line"
    # shellcheck disable=SC2086  # 结果一项一个参数，要按空格拆开
    if judge "$event" "$docs_only" "$gui_only" $results >/dev/null; then actual=pass; else actual=fail; fi
    if [ "$actual" != "$expected" ]; then
      echo "自测不符：期望 $expected，实际 $actual：$event docs_only=$docs_only gui_only=$gui_only $results"
      wrong=1
    fi
  done
  if [ "$wrong" -ne 0 ]; then
    return 1
  fi
  echo "自测通过（${#cases[@]} 例）"
  self_test_matrix
}

if [ "${1:-}" = --self-test ]; then
  self_test
  exit
fi

if [ "$#" -lt 4 ]; then
  echo "用法：ci-gate.sh <事件名> <docs_only> <gui_only> <任务=结果>..." >&2
  exit 2
fi
echo "事件：$1；只改了文档：${2:-（没有判断出来）}；只改了界面：${3:-（没有判断出来）}"
if judge "$@"; then
  echo "通过"
else
  exit 1
fi
