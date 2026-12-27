"""PR 快档完成后估算全档分片，并把超阈值情况写进摘要。"""
import argparse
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
FIRST_SHARED_MINUTES = float(TABLE["estimates"]["first_shared_minutes"])
DEFAULT_NEW_SECONDS = 60.0
DEFAULT_SLOW_SECONDS = 300.0
DEFAULT_OLD_SECONDS = 10.0
WARNING_MINUTES = 90.0
ANSI = re.compile(r"\x1b\[[0-?]*[ -/]*[@-~]|\^\[\[[0-?]*[ -/]*[@-~]")
TIMESTAMP = re.compile(r"^\d{4}-\d{2}-\d{2}T[^ ]+Z\s*")
TEST_RESULT = re.compile(r"^test (.+?) \.\.\. (?:ok|FAILED|ignored)(?:,.*)?$")
RUST_NOISE = re.compile(
    r'//[^\n]*|/\*|r(?P<hashes>#{0,255})"[\s\S]*?"(?P=hashes)'
    r'|"(?:\\[\s\S]|[^"\\])*"'
    r"|'(?:\\(?:u\{[^}]*\}|x[0-9a-fA-F]{2}|.)|[^'\\\n])'"
)
BLOCK_COMMENT = re.compile(r"/\*|\*/")
RUST_STRUCTURE = re.compile(
    r"#\[(?:\w+::)*test(?:\([^\n]*\))?\]\s*"
    r"(?:#\[[^\n]*\]\s*)*"
    r"(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(?P<test>(?:r#)?\w+)\b"
    r"|\bmod\s+(?P<module>(?:r#)?\w+)\s*\{"
    r"|(?P<open>\{)|\}"
    , re.M,
)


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


def rust_code(source):
    parts = []
    offset = 0
    while match := RUST_NOISE.search(source, offset):
        end = match.end()
        if match[0] == "/*":
            depth = 1
            for delimiter in BLOCK_COMMENT.finditer(source, end):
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
    scopes = []
    names = set()
    for token in RUST_STRUCTURE.finditer(rust_code(source)):
        if module := token["module"]:
            scopes.append(module.removeprefix("r#"))
        elif token["open"]:
            scopes.append(None)
        elif test := token["test"]:
            names.add("::".join([scope for scope in scopes if scope] + [test.removeprefix("r#")]))
        elif scopes:
            scopes.pop()
    return names


def changed_rust_files(base, head="HEAD"):
    raw = run([
        "git", "diff", "--name-status", "--no-renames", "--diff-filter=AMT", "-z",
        base, head, "--", "crates", "xtask",
    ])
    return parse_changed_rust_files(raw)


def parse_changed_rust_files(raw):
    fields = raw.rstrip("\0").split("\0") if raw else []
    if len(fields) % 2:
        raise EstimateError("Git 变更文件清单不是成对的状态和路径")
    return [
        (status, path)
        for status, path in zip(fields[::2], fields[1::2], strict=True)
        if status in {"A", "M", "T"}
    ]


def new_test_names(base, head="HEAD"):
    names = set()
    targets = workspace_target_map()
    for status, path in changed_rust_files(base, head):
        if not path.endswith(".rs"):
            continue
        target_names = source_targets(path, targets) or [""]
        before = "" if status == "A" else run(["git", "show", f"{base}:{path}"])
        after = run(["git", "show", f"{head}:{path}"])
        names.update(
            (target, path, name)
            for target in target_names
            for name in rust_test_names(after) - rust_test_names(before)
        )
    return names


def measured_seconds(name, path=None):
    matches = []
    tables = [MEASURED.get(path, {})] if path is not None else MEASURED.values()
    for entries in tables:
        for key, value in entries.items():
            if name == key or name.endswith("::" + key):
                matches.append(float(value))
    if not matches or len(set(matches)) > 1:
        return None
    return matches[0]


def workspace_target_map():
    metadata = json.loads(run(["cargo", "metadata", "--no-deps", "--format-version", "1", "--locked"]))
    root = ROOT.resolve()
    targets = []
    for package in metadata.get("packages", []):
        manifest = Path(package["manifest_path"]).resolve()
        package_root = manifest.parent
        try:
            package_prefix = package_root.relative_to(root).as_posix()
        except ValueError:
            continue
        for target in package.get("targets", []):
            source = Path(target["src_path"]).resolve()
            try:
                source_relative = source.relative_to(package_root).as_posix()
            except ValueError:
                continue
            targets.append(
                {
                    "package": package["name"],
                    "prefix": package_prefix,
                    "name": target["name"],
                    "kind": set(target.get("kind", [])),
                    "source": source_relative,
                }
            )
    if not targets:
        raise EstimateError("cargo metadata 没有工作区测试目标")
    return targets


def source_targets(path, targets):
    source = Path(path).as_posix()
    matches = []
    package_targets = []
    for target in targets:
        prefix = target["prefix"]
        if prefix == ".":
            prefix = ""
        prefix = prefix.rstrip("/")
        if prefix and not source.startswith(prefix + "/"):
            continue
        package_targets.append(target)
        relative = source[len(prefix) + 1:] if prefix else source
        source_path = Path(relative)
        target_source = Path(target["source"])
        if source_path == target_source:
            matches.append(target["name"].replace("-", "_"))
            continue
        if "test" in target["kind"]:
            if (
                len(source_path.parts) > 1
                and source_path.parts[0] == "tests"
                and len(target_source.parts) > 1
                and target_source.parts[0] == "tests"
                and source_path.parts[1] == target_source.stem
            ):
                matches.append(target["name"].replace("-", "_"))
    if matches:
        return sorted(set(matches))
    runnable = [target for target in package_targets if target["kind"] & {"lib", "bin"}]
    if any(part == "src" for part in Path(path).parts):
        return sorted({target["name"].replace("-", "_") for target in runnable})
    return []


def shard_for_name(name, filter_groups):
    for index, words in enumerate(filter_groups, 1):
        if any(word in name for word in words):
            return index
    return len(filter_groups) + 1


def is_slow_test(name):
    return name.rsplit("::", 1)[-1].startswith("slow_ci_")


def entries_by_shard(entries, filter_groups):
    shards = [[] for _ in range(len(filter_groups) + 1)]
    for target, name in entries:
        shards[shard_for_name(name, filter_groups) - 1].append((target, name))
    return shards


def normalize_target(raw):
    target = raw.replace("\\", "/").rsplit("/", 1)[-1]
    return re.sub(r"-[0-9a-f]{16}(?:\.exe)?$", "", target).replace("-", "_")


def matching_entries(target, name, entries):
    return [
        (entry_target, full_name)
        for entry_target, full_name in entries
        if entry_target == target
        and (full_name == name or full_name.endswith("::" + name))
    ]


def new_unknown_by_shard(added, entries, filter_groups, force_unknown=False):
    # entries 来自一次不带过滤的快档列举。匹配成功时按列举的完整名字定片，
    # 同一新增项匹配到多个目标或名字时保留每个命中；没有命中时落到末片。
    shards = [[] for _ in range(len(filter_groups) + 1)]
    for target, path, name in sorted(added):
        matches = [] if force_unknown else matching_entries(target, name, entries)
        if matches:
            for _, full_name in matches:
                shards[shard_for_name(full_name, filter_groups) - 1].append(
                    (target, path, full_name)
                )
        else:
            shards[-1].append((target, path, name))
    return shards


def estimate_shard_minutes(base_minutes, entries, new_unknown_tests):
    # 新增项保留目标、源文件路径和测试名，按已经定好的分片直接计数。
    # 不能只按裸名字回填 entries，否则跨文件同名会把分钟记到旧项上。
    # Cargo 的 --list 只回传目标和名字，路径仍作为新增项身份保留。
    entry_keys = {(target, name) for target, name in entries}
    new_unknown = len(new_unknown_tests)
    new_seconds = sum(
        DEFAULT_SLOW_SECONDS if is_slow_test(name) else DEFAULT_NEW_SECONDS
        for _target, _path, name in new_unknown_tests
    )
    matched_new = sum(
        (target, name) in entry_keys for target, _path, name in new_unknown_tests
    )
    historical_unknown = max(
        0, sum(measured_seconds(name) is None for _, name in entries) - matched_new
    )
    # 表头已按历史未定份量每条 10 秒计入。先拆出这部分，再按同一规则重算，
    # 这样新增未定份量测试可以明确按每条 60 秒叠加而不重复计算历史项。
    measured_base = base_minutes - historical_unknown * DEFAULT_OLD_SECONDS / 60
    minutes = measured_base + historical_unknown * DEFAULT_OLD_SECONDS / 60 + new_seconds / 60
    return minutes, historical_unknown, new_unknown


def over_warning(minutes):
    return minutes > WARNING_MINUTES


def shard_total_minutes(test_minutes, shard, shared_minutes):
    return test_minutes + (shared_minutes if shard == 1 else 0.0)


def list_args(args):
    # 估算要拿完整名单。保留 Cargo 前面的程序参数，去掉快档的 --skip 和其他 libtest 过滤词。
    return [*args[:args.index("--")], "--", "--list"] if "--" in args else [*args, "--", "--list"]


def parse_list_output(output):
    target = None
    entries = []
    for raw in output.splitlines():
        line = ANSI.sub("", raw).strip()
        if line.startswith("Running ") and line.endswith(")"):
            target = normalize_target(line.rsplit(" (", 1)[-1][:-1])
        elif line.startswith("Doc-tests "):
            target = line.split()[-1] + " 文档测试"
        elif line.endswith(": test"):
            if target is None:
                raise EstimateError(f"列举输出缺少测试目标：{line}")
            entries.append((target, line.removesuffix(": test")))
    if not entries:
        raise EstimateError("列举输出为空，未找到任何测试。估算未完成")
    return entries


def parse_log_result_line(raw):
    line = ANSI.sub("", raw.split("\t", 2)[-1]).strip()
    line = TIMESTAMP.sub("", line)
    match = TEST_RESULT.match(line)
    if match is None:
        raise EstimateError(f"日志测试行无法解析：{raw}")
    return match[1]


def listed(args):
    return parse_list_output(run(["cargo", *list_args(args)]))


def fast_workspace_args(plan):
    workspace = plan.get("workspace")
    if not isinstance(workspace, list) or "--" not in workspace:
        raise EstimateError("快档无分片列举参数缺少 libtest 分隔符")
    filters = workspace[workspace.index("--") + 1:]
    if filters != ["--skip", "slow_ci_"]:
        raise EstimateError("快档无分片列举参数只能带 --skip slow_ci_，不能带正向过滤或分片参数")
    return workspace


def self_test():
    sample = (
        'Running unittests \"target/测试\\n目标.exe\" (target/测试\\n目标.exe)\n'
        "模块一::same: test\n"
        "模块二::same: test\n"
        "Doc-tests crate\n"
        "crate::doc: test\n"
    )
    entries = parse_list_output(sample)
    assert "目标" in entries[0][0]
    assert entries[0][1] == "模块一::same"
    assert entries[1][1] == "模块二::same"
    assert entries[2] == ("crate 文档测试", "crate::doc")
    windows_list = (
        "^[[1m^[[92m     Running^[[0m unittests src\\lib.rs "
        "(target\\debug\\build\\clairmap-core/122c989bd30b3f57\\out\\clairmap_core-122c989bd30b3f57.exe)\n"
        "modules::ingest::pipeline::window_tests::nfr_001_the_estimated_cost_covers_every_copy_of_the_path: test\n"
    )
    linux_list = (
        "^[[1m^[[92m     Running^[[0m unittests src/lib.rs "
        "(target/debug/build/clairmap-core/dc7736b6c6cd0f16/out/clairmap_core-dc7736b6c6cd0f16)\n"
        "commands::rule_tests::ext_005_rule_test_text_and_samples: test\n"
    )
    windows_entries = parse_list_output(windows_list)
    linux_entries = parse_list_output(linux_list)
    assert windows_entries == [
        ("clairmap_core", "modules::ingest::pipeline::window_tests::nfr_001_the_estimated_cost_covers_every_copy_of_the_path")
    ]
    assert linux_entries == [("clairmap_core", "commands::rule_tests::ext_005_rule_test_text_and_samples")]
    metadata_targets = workspace_target_map()
    assert source_targets("crates/clairmap-cli/src/advice.rs", metadata_targets) == ["clairmap"]
    assert source_targets("crates/clairmap-gui/src/bridge.rs", metadata_targets) == ["clairmap_gui"]
    assert source_targets(
        "crates/clairmap-cli/tests/reparse_registered_e2e.rs", metadata_targets
    ) == ["reparse_registered_e2e"]
    cli_added = {
        (
            "clairmap",
            "crates/clairmap-cli/src/advice.rs",
            "key_tests::sec_002_init_on_an_ordinary_volume_has_no_location_warning",
        )
    }
    cli_entries = [("clairmap", "commands::key_tests::sec_002_init_on_an_ordinary_volume_has_no_location_warning")]
    cli_shards = new_unknown_by_shard(cli_added, cli_entries, [["commands::key_tests::"]])
    assert [len(shard) for shard in cli_shards] == [1, 0]
    windows_log_line = (
        "test (windows-2022 分片 3/9)\tUNKNOWN STEP\t"
        "2026-12-26T18:07:53.2530719Z test modules::ingest::pipeline::window_tests::"
        "nfr_001_the_estimated_cost_covers_every_copy_of_the_path ... ok"
    )
    linux_log_line = (
        "test (ubuntu-24.04 分片 1/4)\tUNKNOWN STEP\t"
        "2026-12-26T18:32:06.3197669Z test commands::rule_tests::"
        "ext_005_rule_test_text_and_samples ... ok"
    )
    assert parse_log_result_line(windows_log_line) == (
        "modules::ingest::pipeline::window_tests::nfr_001_the_estimated_cost_covers_every_copy_of_the_path"
    )
    assert parse_log_result_line(linux_log_line) == (
        "commands::rule_tests::ext_005_rule_test_text_and_samples"
    )
    linux_fast_json = (
        '{"workers":[["test","--locked","-p","clairmap-worker",'
        '"--features","test-kinds","--no-fail-fast","--target",'
        '"x86_64-unknown-linux-musl","--","--skip","slow_ci_"]],'
        '"workspace":["test","--workspace","--no-fail-fast","--locked",'
        '"--exclude","clairmap-worker","--","--skip","slow_ci_"]}'
    )
    windows_fast_json = (
        '{"workers":[["test","--locked","-p","clairmap-worker",'
        '"--features","test-kinds","--no-fail-fast","--","--skip",'
        '"slow_ci_"]],"workspace":["test","--workspace",'
        '"--no-fail-fast","--locked","--exclude","clairmap-worker",'
        '"--","--skip","slow_ci_"]}'
    )
    linux_plan = json.loads(linux_fast_json)
    windows_plan = json.loads(windows_fast_json)
    assert fast_workspace_args(linux_plan) == fast_workspace_args(windows_plan)
    assert "--target" in linux_plan["workers"][0]
    assert "--target" not in windows_plan["workers"][0]
    assert linux_plan["workers"][0][-2:] == ["--skip", "slow_ci_"]
    assert windows_plan["workers"][0][-2:] == ["--skip", "slow_ci_"]
    assert normalize_target(
        r"target\debug\build\clairmap-core/122c989bd30b3f57/out/clairmap_core-122c989bd30b3f57.exe"
    ) == "clairmap_core"
    log_added = {
        (
            "clairmap_core",
            "crates/clairmap-core/src/modules/ingest/pipeline/window_tests.rs",
            "window_tests::nfr_001_the_estimated_cost_covers_every_copy_of_the_path",
        ),
        (
            "clairmap_core",
            "crates/clairmap-core/src/commands/rule_tests.rs",
            "rule_tests::ext_005_rule_test_text_and_samples",
        ),
    }
    log_entries = [
        (
            "clairmap_core",
            parse_log_result_line(windows_log_line),
        ),
        (
            "clairmap_core",
            parse_log_result_line(linux_log_line),
        ),
    ]
    log_shards = new_unknown_by_shard(
        log_added, log_entries, [["modules::ingest"], ["commands::rule_tests"]]
    )
    assert [len(shard) for shard in log_shards] == [1, 1, 0]
    slow_added = {
        (
            "clairmap_worker",
            "crates/clairmap-worker/src/tests.rs",
            "slow_ci_new_worker_test",
        )
    }
    assert new_unknown_by_shard(slow_added, [], [["slow_ci_"]]) == [[], list(slow_added)]
    assert list_args(["test", "--workspace", "--", "modules::x"]) == [
        "test", "--workspace", "--", "--list"
    ]
    assert list_args(["test", "--workspace", "--", "--skip", "slow_ci_"]) == [
        "test", "--workspace", "--", "--list"
    ]
    assert parse_changed_rust_files("M\0crates/中文\n路径.rs\0A\0xtask/新.rs\0D\0crates/已删.rs\0") == [
        ("M", "crates/中文\n路径.rs"), ("A", "xtask/新.rs")
    ]
    assert rust_test_names(
        """mod first { #[test] fn same() {} }
        /* #[test] fn ignored() {} */
        mod second { #[test] fn same() {} }
        """
    ) == {"first::same", "second::same"}
    old_entries = [("target", "old::test")]
    old_minutes, old_unknown, old_new = estimate_shard_minutes(60.0, old_entries, [])
    assert (old_minutes, old_unknown, old_new) == (60.0, 1, 0)
    for count in (1, 5, 270):
        added = {("target", "path.rs", f"new::{index}") for index in range(count)}
        added_entries = [(target, name) for target, _path, name in added]
        with_added, _, _ = estimate_shard_minutes(
            60.0, old_entries + added_entries, list(added)
        )
        assert with_added - old_minutes == count
    assert WARNING_MINUTES == 90.0
    assert not over_warning(90.0)
    assert over_warning(90.01)
    first_entries = [("target", "path.rs", f"new::{index}") for index in range(8)]
    first_test_minutes, _, _ = estimate_shard_minutes(
        33.0,
        [(target, name) for target, _path, name in first_entries],
        first_entries,
    )
    assert first_test_minutes == 41.0
    same_name = [("target-a", "same::test"), ("target-b", "same::test")]
    same_minutes, same_unknown, same_new = estimate_shard_minutes(
        60.0, same_name, [("target-b", "path/b.rs", "same::test")]
    )
    assert (same_minutes, same_unknown, same_new) == (61.0, 1, 1)
    split_same_name = {
        ("target-a", "path/a.rs", "modules::one::same"),
        ("target-b", "path/b.rs", "modules::two::same"),
    }
    split = new_unknown_by_shard(
        split_same_name,
        [(target, name) for target, _path, name in split_same_name],
        [["modules::one"], ["modules::two"]],
    )
    assert split == [
        [("target-a", "path/a.rs", "modules::one::same")],
        [("target-b", "path/b.rs", "modules::two::same")],
        [],
    ]
    split_entries = [
        ("target-a", "modules::one::same"),
        ("target-b", "modules::two::same"),
        ("target-c", "modules::three::old"),
    ]
    split_minutes = [
        estimate_shard_minutes(60.0, split_entries, shard)[0]
        for shard in split
    ]
    assert split_minutes == [61.0, 61.0, 60.0]
    assert entries_by_shard(split_entries, [["modules::one"], ["modules::two"]]) == [
        [("target-a", "modules::one::same")],
        [("target-b", "modules::two::same")],
        [("target-c", "modules::three::old")],
    ]
    assert shard_total_minutes(first_test_minutes, 1, FIRST_SHARED_MINUTES) == 75.0
    assert shard_total_minutes(first_test_minutes, 2, FIRST_SHARED_MINUTES) == 41.0
    assert WINDOWS_ESTIMATES == [20.0, 52.0, 48.0, 65.0, 47.0, 30.0, 59.0, 65.0, 60.0]
    assert len(WINDOWS_ESTIMATES) == 9 and max(WINDOWS_ESTIMATES) <= 75
    assert shard_total_minutes(WINDOWS_ESTIMATES[0], 1, FIRST_SHARED_MINUTES) == 54.0
    assert WINDOWS_ESTIMATES[6] == 59.0
    assert LINUX_ESTIMATES == [15.0, 69.0, 55.0, 68.0, 57.0, 61.0]
    assert len(LINUX_ESTIMATES) == 6 and max(LINUX_ESTIMATES) <= 75
    assert FIRST_SHARED_MINUTES == 34.0
    legacy = new_test_names("24989a81^1", "24989a81")
    assert len(legacy) == 270
    slow_added = {("clairmap_core", "crates/clairmap-core/src/slow.rs", "modules::resolve::slow_ci_example")}
    slow_shards = new_unknown_by_shard(
        slow_added,
        [("clairmap_core", "modules::resolve::slow_ci_example")],
        [["modules::ingest"], ["modules::resolve"]],
    )
    assert [len(shard) for shard in slow_shards] == [0, 1, 0]
    slow_minutes, _, _ = estimate_shard_minutes(
        60.0,
        [("clairmap_core", "modules::resolve::slow_ci_example")],
        slow_shards[1],
    )
    assert slow_minutes == 65.0
    print("告警阈值边界自测通过（90.0 不告警，90.01 告警）")
    print("新增慢测试示例自测通过（slow_ci_example 落第 2 片，按 300 秒计，估算增加 5.0 分钟）")
    print("估算脚本自测通过（清单参数、路径、同名函数、历史与新增权重和表头估算）")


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
    added = new_test_names(args.base)
    total = 9 if args.os == "windows-2022" else 6
    shard_totals = []
    unknown_new = 0
    unknown_old = 0
    estimates = WINDOWS_ESTIMATES if args.os == "windows-2022" else LINUX_ESTIMATES
    filter_groups = TABLE["filters"]["windows" if args.os == "windows-2022" else "linux_full"]
    if len(estimates) != total:
        raise EstimateError("分片表头估算数量与片数不一致")
    plan = json.loads(run(["cargo", "xtask", "ci-list-test-args"]))
    entries = listed(fast_workspace_args(plan))
    entries_shards = entries_by_shard(entries, filter_groups)
    new_unknown_shards = new_unknown_by_shard(added, entries, filter_groups)
    unrecognized_targets = sum(not target for target, _path, _name in added)
    unmatched_names = sum(
        bool(target) and not matching_entries(target, name, entries)
        for target, _path, name in added
    )
    slow_new = sum(
        is_slow_test(name)
        for shard in new_unknown_shards
        for _target, _path, name in shard
    )
    for k in range(1, total + 1):
        test_minutes, historical_unknown, new_unknown = estimate_shard_minutes(
            float(estimates[k - 1]), entries_shards[k - 1], new_unknown_shards[k - 1]
        )
        shared_minutes = FIRST_SHARED_MINUTES if k == 1 else 0.0
        total_minutes = shard_total_minutes(test_minutes, k, FIRST_SHARED_MINUTES)
        unknown_old += historical_unknown
        unknown_new += new_unknown
        shard_totals.append((test_minutes, shared_minutes, total_minutes))
    print(f"全档估算基线：24989a81，同一条列举命令与 test-shards.toml 表头，{args.os} {total} 片")
    print("| 片 | 工作区测试估算分钟 | 共用检查分钟 | 合计估算分钟 |")
    print("| --- | ---: | ---: | ---: |")
    for k, (test_minutes, shared_minutes, total_minutes) in enumerate(shard_totals, 1):
        print(f"| {k}/{total} | {test_minutes:.1f} | {shared_minutes:.1f} | {total_minutes:.1f} |")
    print(f"共用检查单独计入首片：{FIRST_SHARED_MINUTES:.1f} 分钟，其他片为 0.0 分钟")
    print(
        f"未定份量历史测试：{unknown_old} 条，按 {DEFAULT_OLD_SECONDS:.0f} 秒计；"
        f"新增测试：{unknown_new} 条，普通按 {DEFAULT_NEW_SECONDS:.0f} 秒、慢测试按 {DEFAULT_SLOW_SECONDS:.0f} 秒计入；"
        f"其中慢测试 {slow_new} 条"
    )
    print(
        "新增测试逐片："
        + ", ".join(str(len(shard)) for shard in new_unknown_shards)
    )
    print(f"有 {unrecognized_targets} 条新增测试没认出目标，按末片处理。")
    if unmatched_names:
        print(f"有 {unmatched_names} 条新增测试的完整名字没在列举中，按末片处理。")
    warnings = [
        f"{k}/{total} 合计估算 {total_minutes:.1f} 分钟，超过 {WARNING_MINUTES:.0f} 分钟"
        for k, (_, _, total_minutes) in enumerate(shard_totals, 1)
        if over_warning(total_minutes)
    ]
    if unknown_new > 50:
        warnings.append(f"有 {unknown_new} 条新增测试，超过 50 条")
    if warnings:
        for warning in warnings:
            print(f"::warning title=CI 分片估算::{warning}")
        print("摘要提醒：" + "；".join(warnings))
    else:
        print(f"摘要提醒：没有超过 {WARNING_MINUTES:.0f} 分钟的片，也没有超过 50 条新增测试。")
    print("说明：表头之后已经合进来的测试没有计入本次估算。")


if __name__ == "__main__":
    try:
        main()
    except (EstimateError, OSError, ValueError, json.JSONDecodeError) as error:
        print(f"::warning title=CI 分片估算::估算未完成：{error}")
        print(f"估算未完成，结果不可信：{error}")
        sys.exit(2)
