#!/usr/bin/env python3
"""Linux 每晚评测用的只登记基准（D189，缺省配置）。

用发布版 xtask 的 bench-import --files 20000 --size-mb 400 --keep 留下输入树，
再运行 python3 tests/bench_import_registration.py --clairmap "$C" --tree "$TREE"。
计时只覆盖两次 import。吞吐、内存或计数不达标时退出 1。
"""

import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile


FILES = 20_000
BYTES = 400 * 1024 * 1024
PEAK_MIB_LIMIT = 200


def run_cli(command, stage):
    result = subprocess.run(command, capture_output=True, check=False, text=True)
    if result.returncode:
        raise SystemExit(f"{stage}失败（退出码 {result.returncode}）")
    return json.loads(result.stdout)["data"]


def measure(clairmap, tree):
    with tempfile.TemporaryDirectory(prefix="clairmap-register-") as scratch:
        directory = Path(scratch)
        settings = [
            "--json", "--quiet", "--data-dir", directory / "data", "--key-dir", directory / "keys",
        ]
        run_cli([clairmap, "init", *settings], "初始化")
        all_pass = True
        for stage, imported, duplicate, floor in (("首次", FILES, 0, 200), ("再次", 0, FILES, 150)):
            timer = directory / "time"
            before = os.getloadavg()
            result = run_cli(
                [
                    "/usr/bin/time", "-o", timer, "-f", "%e %M", clairmap, "import", tree,
                    "--recursive", "--until", "none", "--max-items", "1", *settings,
                ],
                stage,
            )
            after = os.getloadavg()
            elapsed, rss_kib = timer.read_text().split()
            seconds = float(elapsed)
            peak = int(rss_kib) / 1024
            rate = FILES / seconds
            expected = {
                "files_seen": FILES,
                "imported": imported,
                "duplicate": duplicate,
                "failed": 0,
                "skipped": 0,
                "bytes_new": BYTES if imported else 0,
                "bytes_dup": BYTES if duplicate else 0,
            }
            counts = {key: result["counts"].get(key) for key in expected}
            passed = counts == expected and rate >= floor and peak <= PEAK_MIB_LIMIT
            passed &= result.get("parse") is None and result.get("pipeline") is None
            record = {
                "stage": stage,
                "seconds": seconds,
                "files_per_second": rate,
                "minimum_files_per_second": floor,
                "peak_mib": peak,
                "maximum_peak_mib": PEAK_MIB_LIMIT,
                "load_before": before,
                "load_after": after,
                "counts": counts,
                "passed": passed,
            }
            print(json.dumps(record, ensure_ascii=False), flush=True)
            all_pass &= passed
        return all_pass


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    parser.add_argument("--clairmap", required=True, type=Path, help="发布版 clairmap 的路径")
    parser.add_argument("--tree", required=True, type=Path, help="bench-import 保留的资料树")
    args = parser.parse_args()
    tree = args.tree.resolve()
    files = [path for path in tree.rglob("*") if path.is_file()]
    if len(files) != FILES or sum(path.stat().st_size for path in files) != BYTES:
        parser.error("资料树必须包含 20000 个文件，共 400 MiB")
    return 0 if measure(args.clairmap.resolve(), tree) else 1


if __name__ == "__main__":
    raise SystemExit(main())
