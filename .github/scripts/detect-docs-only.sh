#!/usr/bin/env bash
# 判断 <base>..<head> 之间的变更是不是“只改了文档”，在标准输出打印 true 或 false（工作流的 changes 任务用）。
#
# 算文档的只有两类路径：docs/ 下的文件，与仓库根目录下的 *.md（README、CHANGELOG、AGENTS.md 等）。
# 其余一律不算：testdata/ 里的 .md 是评测语料，crates/ 里的 .md 可能被代码引用，.github/ 的改动要跑全量来验证。
# 拿不准的情形（base 是空的、全零、解析不到，或者没有任何变更）都答 false，让全量检查照跑。
set -euo pipefail

base="${1:-}"
head="${2:-HEAD}"

if [ -z "$base" ] || [ -z "${base//0/}" ]; then
  echo false
  exit 0
fi
if ! git rev-parse --verify --quiet "$base^{commit}" >/dev/null ||
  ! git rev-parse --verify --quiet "$head^{commit}" >/dev/null; then
  echo false
  exit 0
fi

count=0
docs_only=true
while IFS= read -r -d '' path; do
  count=$((count + 1))
  case "$path" in
    docs/*) ;;
    */*) docs_only=false ;;
    *.md) ;;
    *) docs_only=false ;;
  esac
done < <(git diff --name-only -z "$base" "$head")

if [ "$count" -eq 0 ]; then
  docs_only=false
fi
echo "$docs_only"
