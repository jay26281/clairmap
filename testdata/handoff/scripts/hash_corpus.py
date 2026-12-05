"""确定性检查：列出一个行业目录下全部文件的 sha256（按路径排序），或比较两次的清单。Linux / Windows 通用。

用法（在压缩包解开后的根目录运行）：

    python -I scripts/hash_corpus.py list testdata/corpus/<行业> <清单文件>
    python -I scripts/hash_corpus.py diff <清单1> <清单2>

典型流程（换哈希种子各生成一次再比较）：

    Linux：
      PYTHONHASHSEED=1 python testdata/generators/<行业>.py && python -I scripts/hash_corpus.py list testdata/corpus/<行业> /tmp/<行业>.1
      PYTHONHASHSEED=2 python testdata/generators/<行业>.py && python -I scripts/hash_corpus.py list testdata/corpus/<行业> /tmp/<行业>.2
      python -I scripts/hash_corpus.py diff /tmp/<行业>.1 /tmp/<行业>.2
    Windows PowerShell：
      $env:PYTHONHASHSEED=1; python testdata\\generators\\<行业>.py; python -I scripts\\hash_corpus.py list testdata\\corpus\\<行业> $env:TEMP\\<行业>.1
      $env:PYTHONHASHSEED=2; python testdata\\generators\\<行业>.py; python -I scripts\\hash_corpus.py list testdata\\corpus\\<行业> $env:TEMP\\<行业>.2
      python -I scripts\\hash_corpus.py diff $env:TEMP\\<行业>.1 $env:TEMP\\<行业>.2
"""
import hashlib
import pathlib
import sys

try:
    sys.stdout.reconfigure(encoding="utf-8")
except Exception:  # noqa: BLE001 - 旧版本或非文本流
    pass


def listing(root: pathlib.Path) -> dict:
    out = {}
    for p in sorted(root.rglob("*")):
        if p.is_file():
            out[p.relative_to(root).as_posix()] = hashlib.sha256(p.read_bytes()).hexdigest()
    return out


def main() -> int:
    if len(sys.argv) != 4 or sys.argv[1] not in ("list", "diff"):
        print(__doc__)
        return 2
    if sys.argv[1] == "list":
        root = pathlib.Path(sys.argv[2])
        d = listing(root)
        pathlib.Path(sys.argv[3]).write_text("".join("%s  %s\n" % (h, n) for n, h in d.items()), encoding="utf-8")
        print("%d 个文件 -> %s" % (len(d), sys.argv[3]))
        return 0

    def load(f):
        r = {}
        for line in pathlib.Path(f).read_text(encoding="utf-8").splitlines():
            h, n = line.split("  ", 1)
            r[n] = h
        return r
    a, b = load(sys.argv[2]), load(sys.argv[3])
    diff = sorted(n for n in set(a) | set(b) if a.get(n) != b.get(n))
    for n in diff:
        print("不一致：%s（%s / %s）" % (n, a.get(n, "缺失")[:12], b.get(n, "缺失")[:12]))
    print("共 %d 个文件，不一致 %d 个。%s" % (len(set(a) | set(b)), len(diff), "两次生成一致" if not diff else "有差异"))
    return 1 if diff else 0


if __name__ == "__main__":
    sys.exit(main())
