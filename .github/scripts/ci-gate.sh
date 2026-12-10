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
