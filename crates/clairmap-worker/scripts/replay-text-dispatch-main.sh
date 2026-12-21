#!/usr/bin/env bash
# 在独立的 main 工作树重放真实分流器。缺省核对快照，--write 更新快照。
set -euo pipefail

mode=${1:---check}
case "$mode" in
    --check|--write) ;;
    *) printf '用法：%s [--check|--write]\n' "$0" >&2; exit 2 ;;
esac

root=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
relative=crates/clairmap-worker/src/kinds/text/dispatch
snapshot="$root/$relative/main-format.tsv"
IFS=$'\t' read -r marker revision < "$snapshot"
test "$marker" = main
test "$(git -C "$root" rev-parse --verify "$revision^{commit}")" = "$revision"
git -C "$root" merge-base --is-ancestor "$revision" origin/main

scratch=$(mktemp -d)
cleanup() {
    if test -d "$scratch/main"; then
        git -C "$root" worktree remove --force "$scratch/main"
    fi
    rm -rf -- "$scratch"
}
trap cleanup EXIT
git -C "$root" worktree add --quiet --detach "$scratch/main" "$revision"
test "$(git -C "$scratch/main" rev-parse HEAD)" = "$revision"
git -C "$scratch/main" diff --quiet "$revision"

mkdir -p "$scratch/main/$relative"
cp "$root/$relative/format_cases.rs" "$snapshot" "$scratch/main/$relative/"
cat >> "$scratch/main/$relative/format_cases.rs" <<'RS'

#[test]
fn prs_002_replay_main_format_snapshot() {
    use std::fmt::Write as _;
    let revision = std::env::var("CLAIRMAP_REPLAY_MAIN_REVISION").expect("main 提交");
    assert_eq!(revision, MAIN_REVISION);
    let mut snapshot = format!("main\t{revision}\n");
    with_cases(|cases| {
        for &(name, input, hint, _) in cases {
            writeln!(
                snapshot,
                "{}{}",
                case_key(name, input, hint),
                reading(name, input, hint)
            )
            .expect("追加快照记录");
        }
    });
    let output = std::env::var_os("CLAIRMAP_REPLAY_MAIN_OUTPUT").expect("快照输出位置");
    std::fs::write(output, snapshot).expect("写入 main 快照");
}
RS
printf '\n#[cfg(test)]\nmod format_cases;\n' >> "$scratch/main/$relative.rs"
(
    cd "$scratch/main"
    CLAIRMAP_REPLAY_MAIN_REVISION="$revision" \
    CLAIRMAP_REPLAY_MAIN_OUTPUT="$scratch/main-format.tsv" \
        cargo test --locked -p clairmap-worker --bin clairmap-worker \
        -- --exact kinds::text::dispatch::format_cases::prs_002_replay_main_format_snapshot
)
if test "$mode" = --write; then
    cp "$scratch/main-format.tsv" "$snapshot"
else
    diff -u "$snapshot" "$scratch/main-format.tsv"
fi
