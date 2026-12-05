"""Windows 路径合法性检查：语料里的文件名与压缩包成员名在 Windows 上都能创建、能解出。

用法（在 testdata/tools 下）：

    python -m fmtkit._selftest.winpath_check <行业目录> [--max-len 120]

规则：
  * 不含 < > : " \\ | ? * 与控制字符，不以空格或点结尾；
  * 不用 Windows 保留名 CON、PRN、AUX、NUL、COM1–COM9、LPT1–LPT9（带不带扩展名都算）；
  * 同一目录下没有只差大小写的两个名字；
  * 相对行业目录的路径不超过 --max-len 个字符（默认 120；Windows 路径总长有 260 的限制）。
压缩包（manifest 中 format 为 zip / tar / tgz / 7z / rar 的文件，含 zip 里嵌套的 zip）的成员名用同样规则检查。
在 Linux 上生成语料时用它提前发现 Windows 上会失败的名字。有问题时退出码为 1。
"""
from __future__ import annotations

import argparse
import io
import json
import re
import sys
import tarfile
import zipfile
from pathlib import Path
from typing import Iterator, List

BAD = re.compile(r'[<>:"\\|?*\x00-\x1f]')
RESERVED = {"CON", "PRN", "AUX", "NUL"} | {"COM%d" % i for i in range(1, 10)} | {"LPT%d" % i for i in range(1, 10)}


def problems(rel: str, max_len: int) -> List[str]:
    out = []
    if len(rel) > max_len:
        out.append("长度 %d 超过 %d" % (len(rel), max_len))
    for part in rel.split("/"):
        if not part:
            continue
        if BAD.search(part):
            out.append("含 Windows 不允许的字符：%r" % part)
        if part != part.rstrip(" ."):
            out.append("以空格或点结尾：%r" % part)
        if part.split(".")[0].upper() in RESERVED:
            out.append("Windows 保留名：%r" % part)
    return out


def _zip_members(data: bytes, depth: int = 0) -> Iterator[str]:
    with zipfile.ZipFile(io.BytesIO(data)) as z:
        for zi in z.infolist():
            name = zi.filename
            if not zi.flag_bits & 0x800:              # 没有 UTF-8 标志：按中文 Windows 压缩工具的 cp936 还原
                try:
                    name = name.encode("cp437").decode("cp936")
                except (UnicodeEncodeError, UnicodeDecodeError):
                    pass
            yield name.rstrip("/")
            if depth < 4 and not zi.is_dir() and not zi.flag_bits & 1 and name.lower().endswith(".zip"):
                for inner in _zip_members(z.read(zi), depth + 1):
                    yield name + "!" + inner


def members(data: bytes, fmt: str) -> Iterator[str]:
    """压缩包成员名（嵌套 zip 的成员写成 外层名!内层名）。"""
    if fmt == "zip":
        yield from _zip_members(data)
    elif fmt in ("tar", "tgz"):
        with tarfile.open(fileobj=io.BytesIO(data)) as t:
            for n in t.getnames():
                yield n
    elif fmt == "7z":
        from .. import extract as X
        for n, _ in X.SevenZip(data, None).files:
            yield n
    elif fmt == "rar":
        from .. import extract as X
        for n, _ in X.rar5_store_members(data):
            yield n


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(prog="python -m fmtkit._selftest.winpath_check",
                                 description="检查语料的文件名与压缩包成员名在 Windows 上是否合法")
    ap.add_argument("corpus", help="行业目录（含 manifest.json）")
    ap.add_argument("--max-len", type=int, default=120, help="相对路径的最大字符数（默认 120）")
    a = ap.parse_args(argv)
    root = Path(a.corpus)
    bad = 0
    seen = {}
    files = sorted(p for p in root.rglob("*"))
    for p in files:
        rel = p.relative_to(root).as_posix()
        for msg in problems(rel, a.max_len):
            print("文件 %s：%s" % (rel, msg))
            bad += 1
        key = rel.lower()
        if key in seen and seen[key] != rel:
            print("大小写冲突：%s 与 %s" % (rel, seen[key]))
            bad += 1
        seen.setdefault(key, rel)
    n_members = 0
    manifest = root / "manifest.json"
    entries = json.loads(manifest.read_text(encoding="utf-8")).get("files", []) if manifest.is_file() else []
    for e in entries:
        fmt = e.get("format")
        if fmt not in ("zip", "tar", "tgz", "7z", "rar") or not (root / e.get("path", "")).is_file():
            continue
        try:
            names = list(members((root / e["path"]).read_bytes(), fmt))
        except Exception as ex:  # noqa: BLE001 - 读不了的包只报告，不中断
            print("压缩包 %s：无法列出成员（%s: %s）" % (e["path"], type(ex).__name__, ex))
            continue
        lower = {}
        for n in names:
            n_members += 1
            for msg in problems(n.replace("!", "/"), a.max_len):
                print("压缩包 %s 成员 %s：%s" % (e["path"], n, msg))
                bad += 1
            k = n.lower()
            if k in lower and lower[k] != n:
                print("压缩包 %s 成员大小写冲突：%s 与 %s" % (e["path"], n, lower[k]))
                bad += 1
            lower.setdefault(k, n)
    print("路径检查：文件与目录 %d 个，压缩包成员 %d 个，问题 %d 个。%s" % (len(files), n_members, bad, "通过" if not bad else "有问题"))
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
