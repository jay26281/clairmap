#!/usr/bin/env bash
# 判断 <base>..<head> 之间的变更是不是“只改了桌面界面”（可以夹带文档），在标准输出打印两行：
#   gui_only=true|false     变更全部落在 crates/clairmap-gui/ 下（至少有一个文件），其余只能是 docs/ 或根目录的 *.md
#   docs_touched=true|false 变更里有 docs/ 下的文件或根目录的 *.md（夹带文档时，嵌入文档的测试也要跑）
# 工作流的 changes 任务把两行原样写进 $GITHUB_OUTPUT。只对 PR 生效：推送到 main 与手动触发一律按全量跑（main 上的全量运行是兜底）。
#
# 拿不准的情形（base 是空的、全零、解析不到，或者没有任何变更）都答 false，让全量检查照跑。
# 注意：crates/clairmap-gui/ 下的任何文件都算界面，包括它的 Cargo.toml；根目录的 Cargo.toml、Cargo.lock、.github/、
# xtask/、其他 crate 的改动一律不算，走全量。
set -euo pipefail

base="${1:-}"
head="${2:-HEAD}"

answer() {
  echo "gui_only=$1"
  echo "docs_touched=$2"
  exit 0
}

if [ -z "$base" ] || [ -z "${base//0/}" ]; then
  answer false false
fi
if ! git rev-parse --verify --quiet "$base^{commit}" >/dev/null ||
  ! git rev-parse --verify --quiet "$head^{commit}" >/dev/null; then
  answer false false
fi

count=0
gui=0
other=false
docs=false
while IFS= read -r -d '' path; do
  count=$((count + 1))
  case "$path" in
    crates/clairmap-gui/*) gui=$((gui + 1)) ;;
    docs/*) docs=true ;;
    */*) other=true ;;
    *.md) docs=true ;;
    *) other=true ;;
  esac
done < <(git diff --name-only -z "$base" "$head")

if [ "$count" -eq 0 ]; then
  answer false false
fi
gui_only=false
if [ "$other" = false ] && [ "$gui" -gt 0 ]; then
  gui_only=true
fi
answer "$gui_only" "$docs"
