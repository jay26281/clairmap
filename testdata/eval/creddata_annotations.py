#!/usr/bin/env python3
"""把已有 CredData 原件的值标注经管道交给 eval-extract；不复制原件。"""

import argparse
import hashlib
import json
import os
import runpy
import stat
import sys
from collections import defaultdict
from pathlib import Path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", type=Path, required=True, help="包含 data/ 和 meta/ 的目录")
    parser.add_argument("--split", required=True, choices=("dev", "holdout"))
    parser.add_argument("--limit", type=int, help="每组文件上限；按确定性哈希顺序选取")
    args = parser.parse_args()
    if args.limit is not None and args.limit < 1:
        parser.error("--limit 必须为正整数")

    # 只载入仓库里的转换代码，不执行语料中的文件。
    api = runpy.run_path(str(Path(__file__).resolve().parents[1] / "tools/pubeval/creddata.py"))
    stats = defaultdict(int)
    root = (args.input / "data").resolve(strict=True)
    files = api["index_data"](root, stats)
    by_file = defaultdict(list)
    for row in api["read_meta"](args.input / "meta"):
        key = (row["RepoName"].strip(), row["FileID"].strip())
        if api["split_of"](key[0]) == args.split:
            by_file[key].append(row)

    def order(item):
        pair = item[0]
        return hashlib.sha256(":".join(pair).encode()).digest(), pair

    emitted = 0
    for key, rows in sorted(by_file.items(), key=order):
        if args.limit is not None and emitted >= args.limit:
            break
        paths = files.get(key, ())
        if len(paths) != 1:
            continue
        path = paths[0].resolve(strict=True)
        if not path.is_relative_to(root) or not 0 < path.stat().st_size <= 4 * 1024 * 1024:
            continue
        planted, lines, _, _ = api["convert_file"](rows, path, path, stats)
        if not planted and not any(lines.values()):
            continue
        record = {
            "path": path.relative_to(root).as_posix(),
            "planted": [{"type": entry["type"], "value": entry["value"]} for entry in planted],
        }
        print(json.dumps(record, ensure_ascii=True))
        emitted += 1


if __name__ == "__main__":
    if not sys.flags.isolated or not stat.S_ISFIFO(os.fstat(sys.stdout.fileno()).st_mode):
        sys.exit("请用 python3 -I 运行，并直接把标注通过管道交给离线评测")
    try:
        main()
    except BrokenPipeError:
        sys.exit("离线评测提前关闭了标注管道")
    except Exception:
        sys.exit("CredData 的内存标注准备未完成")
