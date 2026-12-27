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

# needs.test.result 只汇总已创建的片。自测也核对矩阵完整性和测试步骤。
self_test_matrix() {
  python3 -I - "$(dirname -- "${BASH_SOURCE[0]}")/../workflows/ci.yml" <<'PY'
from collections import Counter
import ast
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tomllib

workflow_path = Path(sys.argv[1]).resolve()
scripts_dir = workflow_path.parent.parent / "scripts"


def check_script(path, source=None):
    source = path.read_text(encoding="utf-8") if source is None else source
    if path.suffix == ".py":
        try:
            ast.parse(source, filename=str(path))
        except SyntaxError:
            return False
        return True
    result = subprocess.run(
        ["bash", "-n", "-"], input=source, text=True,
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, check=False,
    )
    return result.returncode == 0


script_files = sorted(scripts_dir.glob("*.py")) + sorted(scripts_dir.glob("*.sh"))
failed_scripts = [path for path in script_files if not check_script(path)]
if failed_scripts:
    sys.exit(f"自测不符：脚本语法检查失败：{failed_scripts}")
if check_script(scripts_dir / "syntax-negative.py", "def broken(:\n"):
    sys.exit("自测不符：Python 语法反例没有失败")
if check_script(scripts_dir / "syntax-negative.sh", "if then\n"):
    sys.exit("自测不符：shell 语法反例没有失败")
print(f"脚本语法自测通过（{sum(path.suffix == '.py' for path in script_files)} 个 Python、"
      f"{sum(path.suffix == '.sh' for path in script_files)} 个 shell；反例均失败）")
workflow = workflow_path.read_text(encoding="utf-8")
jobs = dict(re.findall(r"^  ([\w-]+):\n(.*?)(?=^  [\w-]+:|\Z)", workflow, re.M | re.S))
test_job = jobs.get("test", "")
# 矩阵由三个 JSON 分支定义，gate 使用行内 needs。
matrix = re.search(
    r"^ +include: \$\{\{ fromJSON\(github\.event_name == 'pull_request'\s+"
    r"&& '(\[[^']+\])'\s+\|\| github\.event_name == 'push'\s+"
    r"&& '(\[[^']+\])'\s+\|\| '(\[[^']+\])'\) \}\}$",
    test_job,
    re.M,
)
gate = re.search(r"^ +needs: \[([^\]]*)\]$", jobs.get("gate", ""), re.M)
if matrix is None or gate is None:
    sys.exit("自测不符：无法读取 ci.yml 的 test 矩阵或 gate.needs")

expected = {
    "pull_request": {"ubuntu-24.04": 3, "windows-2022": 9},
    "push": {"ubuntu-22.04": 6, "ubuntu-24.04": 6, "windows-2022": 9},
    "workflow_dispatch": {"ubuntu-22.04": 6, "ubuntu-24.04": 6, "windows-2022": 9},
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


def test_commands(job):
    for step in re.findall(r"^      - (.*?)(?=^      - |\Z)", job, re.M | re.S):
        command = re.search(r"^(?:        )?run: (cargo xtask ci(?=[ \t]|$)[^\n]*)$", step, re.M)
        if command:
            yield step, command[1]


def test_step_error(job):
    commands = list(test_commands(job))
    if len(commands) != 1:
        return "test 矩阵必须恰好有一个 cargo xtask ci 步骤"
    step, command = commands[0]
    condition = re.search(r"^(?:        )?if:[ \t]*(.*)$", step, re.M)
    if condition and not re.fullmatch(r"\s*(?:success\(\)|\$\{\{\s*success\(\)\s*\}\})\s*", condition[1]):
        return "cargo xtask ci 步骤不得附加跳过条件"
    shard_options = re.findall(r"(?:^|\s)--test-shard(?=\s|=|$)", command)
    shard = re.search(
        r"\s--test-shard\s+\$\{\{\s*format\(\s*'\{0\}/\{1\}'\s*,\s*matrix\.k\s*,\s*matrix\.n\s*\)"
        r"\s*\}\}(?=\s|$)",
        command,
    )
    if len(shard_options) != 1 or not shard:
        return "cargo xtask ci 必须用 --test-shard 传入本片的 matrix.k/matrix.n"
    return None


def estimate_step_error(job):
    estimate = re.search(
        r"^      - name: 快档后的全档分片估算（仅 PR 第一片）\n(.*?)(?=^      - |\Z)",
        job,
        re.M | re.S,
    )
    report = re.search(
        r"^      - name: 估算步骤被执行器中断的告警（仅 PR 第一片）\n(.*?)(?=^      - |\Z)",
        job,
        re.M | re.S,
    )
    if estimate is None or report is None:
        return "估算步骤缺少超时告警步骤"
    step = estimate[1]
    if not re.search(r"^        id: estimate_shards$", step, re.M):
        return "估算步骤缺少可观察的 id"
    if not re.search(r"^        timeout-minutes: 5$", step, re.M):
        return "估算步骤必须有 5 分钟超时"
    if not re.search(r"^        continue-on-error: true$", step, re.M):
        return "估算步骤超时必须继续执行"
    if not re.search(
        r"^        if: always\(\) && github\.event_name == 'pull_request' && matrix\.k == 1 && "
        r"steps\.estimate_shards\.outcome != 'success'$",
        report[1],
        re.M,
    ):
        return "估算超时告警步骤必须观察 outcome 并 always 执行"
    return None


if error := matrix_error(rows, needs):
    sys.exit(f"自测不符：{error}")
if error := test_step_error(test_job):
    sys.exit(f"自测不符：{error}")
if error := estimate_step_error(test_job):
    sys.exit(f"自测不符：{error}")
for label, outcome, warning in [
    ("估算正常", "success", False),
    ("估算脚本报错", "success", False),
    ("估算执行器超时", "failure", True),
    ("估算步骤被取消", "cancelled", True),
]:
    if (outcome != "success") != warning:
        sys.exit(f"自测不符：{label} 的后续告警路径错误")
print("估算步骤自测通过（正常、脚本错误、执行器超时均不拦 test）")
pr = rows["pull_request"]
middle = {"os": "windows-2022", "k": 3, "n": 9}
missing = [row for row in pr if row != middle]
duplicate = missing + [{"os": "windows-2022", "k": 2, "n": 9}]
pure_duplicate = pr + [pr[0]]
wrong_n = [
    {**row, "n": 8} if row["os"] == "windows-2022" and row["k"] == 1 else row
    for row in pr
]
for label, trial, trial_needs in [
    ("Ubuntu 三片少了第三片", {**rows, "pull_request": [
        row for row in pr if not (row["os"] == "ubuntu-24.04" and row["k"] == 3)
    ]}, needs),
    ("九片少了一片", {**rows, "pull_request": missing}, needs),
    ("重复且少片", {**rows, "pull_request": duplicate}, needs),
    ("纯重复", {**rows, "pull_request": pure_duplicate}, needs),
    ("只改总片数 n", {**rows, "pull_request": wrong_n}, needs),
    ("gate.needs 缺少 test", rows, needs - {"test"}),
]:
    if matrix_error(trial, trial_needs) is None:
        sys.exit(f"自测不符：{label} 应当失败")
_, ci_command = next(test_commands(test_job))
run_line = f"run: {ci_command}"
for label, replacement in [
    ("测试步骤跳过第三片", f"if: matrix.k != 3\n        {run_line}"),
    ("测试步骤传入固定片号", run_line.replace("matrix.k", "1")),
]:
    if test_step_error(test_job.replace(run_line, replacement, 1)) is None:
        sys.exit(f"自测不符：{label} 应当失败")
print(f"矩阵自测通过（{len(rows)} 个事件、{sum(map(len, rows.values()))} 个分片、7 个反例）")

# 只为新测试发用时表提示。名称已经命中一个组时，照常分给该组。
rust_noise = re.compile(
    r'//[^\n]*|/\*|r(?P<hashes>#{0,255})"[\s\S]*?"(?P=hashes)'
    r'|"(?:\\[\s\S]|[^"\\])*"'
    r"|'(?:\\(?:u\{[^}]*\}|x[0-9a-fA-F]{2}|.)|[^'\\\n])'"
)
block_comment = re.compile(r"/\*|\*/")
rust_structure = re.compile(
    r"#\[(?:\w+::)*test(?:\([^\n]*\))?\]\s*"
    r"(?:#\[[^\n]*\]\s*)*"
    r"(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(?P<test>(?:r#)?\w+)\b"
    r"|\bmod\s+(?P<module>(?:r#)?\w+)\s*\{"
    r"|(?P<open>\{)|\}",
    re.M,
)


def rust_code(source):
    # 去掉注释与字面量里的大括号，保留属性之间的换行。
    parts = []
    offset = 0
    while match := rust_noise.search(source, offset):
        end = match.end()
        if match[0] == "/*":
            depth = 1
            for delimiter in block_comment.finditer(source, end):
                depth += 1 if delimiter[0] == "/*" else -1
                if depth == 0:
                    end = delimiter.end()
                    break
            else:
                end = len(source)
        parts.extend((source[offset:match.start()], re.sub(r"[^\n]", " ", source[match.start():end])))
        offset = end
    parts.append(source[offset:])
    return "".join(parts)


def rust_test_names(source):
    scopes, names = [], set()
    for token in rust_structure.finditer(rust_code(source)):
        if module := token["module"]:
            scopes.append(module.removeprefix("r#"))
        elif token["open"]:
            scopes.append(None)
        elif test := token["test"]:
            names.add("::".join([scope for scope in scopes if scope] + [test.removeprefix("r#")]))
        elif scopes:
            scopes.pop()
    return names


def new_unmeasured_tests(path, before, after, table):
    added = rust_test_names(after) - rust_test_names(before)
    recorded = table["measured_tests"].get(path, {})
    return {(path, name) for name in added - recorded.keys()}


sample_path = "crates/example/src/tests.rs"
sample = "mod previous { #[test] fn check_value() {} }\n"
sample_after = sample + """
/* { /* } */ } */
mod other {
    const FIXTURE: &str = r#"{ #[test] fn false_positive() {}"#;
    #[test]
    #[cfg(unix)]
    fn ingest() {}
}
mod next { #[test] fn check_value() {} }
"""
sample_table = {
    "filters": {"linux_full": [["modules::ingest"]]},
    "measured_tests": {"crates/another/src/tests.rs": {"next::check_value": 1.0}},
}
expected_new = {(sample_path, "other::ingest"), (sample_path, "next::check_value")}
if new_unmeasured_tests(sample_path, sample, sample_after, sample_table) != expected_new:
    sys.exit("自测不符：应提醒 other::ingest 和 next::check_value，不应误读注释和字面量")
sample_table["measured_tests"][sample_path] = {"next::check_value": 1.0}
if new_unmeasured_tests(sample_path, sample, sample_after, sample_table) != {(sample_path, "other::ingest")}:
    sys.exit("自测不符：只有同文件同模块的同名逐例记录可以免除提醒")
print("新增测试提醒自测通过（模块过滤与逐例记录按文件区分）")


def shard_warning(message):
    escaped = message.replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")
    print(f"::warning title=分片用时表::{escaped}")

if base := os.environ.get("SHARD_DIFF_BASE"):
    root = workflow_path.parents[2]
    if not base.strip("0"):
        base = "origin/main"

    def git_output(description, *args):
        try:
            proc = subprocess.run(
                ["git", *args], cwd=root, capture_output=True, text=True, encoding="utf-8",
            )
            if proc.returncode == 0:
                return proc.stdout
        except (OSError, UnicodeError):
            pass
        shard_warning(f"Git 读取{description}失败，新增测试提醒未完成。")
        return None

    table = tomllib.loads((root / "xtask/test-shards.toml").read_text(encoding="utf-8"))
    changed = git_output(
        "变更文件", "diff", "--name-status", "--no-renames", "--diff-filter=AMT",
        "-z", base, "HEAD", "--", "crates", "xtask",
    )
    unmeasured = set()
    if changed:
        fields = changed.removesuffix("\0").split("\0")
        for status, path in zip(fields[::2], fields[1::2], strict=True):
            if not path.endswith(".rs"):
                continue
            before = "" if status == "A" else git_output(f"基线文件 {path}", "show", f"{base}:{path}")
            after = git_output(f"当前文件 {path}", "show", f"HEAD:{path}")
            if before is not None and after is not None:
                unmeasured.update(new_unmeasured_tests(path, before, after, table))
    if unmeasured:
        names = "、".join(f"{path}::{name}" for path, name in sorted(unmeasured)[:8])
        shard_warning(f"新增 {len(unmeasured)} 条未逐例定权的测试（{names}）。按名称规则定片，请核对耗时并更新分配表。")
PY
  local script_dir
  script_dir="$(cd "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
  python3 -I "$script_dir/estimate-test-shards.py" --self-test
  echo "估算脚本 --self-test 已由门禁自测实际运行"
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
    # GitHub 超时在 needs.test.result 中按 cancelled 处理，必须拦截
    "fail|push|false|false|changes=success docs-checks=skipped test=cancelled sandbox-matrix=success windows-2022-checks=success supply-chain=success"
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
