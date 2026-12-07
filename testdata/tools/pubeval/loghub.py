#!/usr/bin/env python3
"""把 Loghub 的日志压缩包解成 `cargo xtask eval-extract` 能读的阴性语料目录。

用法（只依赖 Python 标准库；数据目录用参数给出，脚本里没有本机路径）：

    python3 -I loghub.py --input <含 SSH.tar.gz 等的目录> --out <输出目录> [--limit-mib 4]

支持 `SSH.tar.gz`、`Linux.tar.gz`、`Apache.tar.gz`、`OpenStack.tar.gz`、`Hadoop.zip`，输出：

    <out>/loghub-<名字>/<名字>/{manifest.json,<原样的日志文件>}

- 每个语料目录只有一个行业目录；manifest 的 `files` 为空——这里没有埋入值，出现的任何秘密类型与中国 PII 类型提及都算误报，
  由 eval-extract 的“阴性集”一节按类型给提及数与每 10 KB 提及数。
- 超过 `--limit-mib`（缺省 4 MiB）的文件在换行处切成多份，每份至多该大小。
- 解包只接受普通文件：拒绝绝对路径、`..` 与符号链接；成员名里的反斜杠归一并只保留安全字符。
- 日志里可能有真实 IP 与主机名：只在本机使用，输出目录不要提交、不要把内容贴进报告。
"""

from __future__ import annotations

import argparse
import json
import re
import sys
import tarfile
import zipfile
from pathlib import Path
from typing import Iterable, List, Tuple

# 缺省要解的归档；没有的跳过（只解本机有的）。
ARCHIVES = [
    ("ssh", "SSH.tar.gz"),
    ("linux", "Linux.tar.gz"),
    ("apache", "Apache.tar.gz"),
    ("openstack", "OpenStack.tar.gz"),
    ("hadoop", "Hadoop.zip"),
]

MIB = 1024 * 1024


def safe_name(name: str) -> str:
    """归档成员名 → 安全的相对路径：统一分隔符、去掉空段与 `..`、保留可读字符。"""
    name = name.replace("\\", "/")
    parts = []
    for part in name.split("/"):
        part = part.strip()
        if not part or part in (".", ".."):
            continue
        part = re.sub(r"[^0-9A-Za-z._一-鿿-]", "_", part)
        if part:
            parts.append(part)
    return "/".join(parts)


def split_bytes(data: bytes, limit: int) -> List[bytes]:
    """按换行切成每份至多 limit 字节；找不到换行时硬切。"""
    parts = []
    while len(data) > limit:
        cut = data.rfind(b"\n", 0, limit + 1)
        if cut < 0:
            cut = limit - 1
        parts.append(data[: cut + 1])
        data = data[cut + 1 :]
    parts.append(data)
    return parts


def write_log(industry_dir: Path, relative: str, data: bytes, limit: int) -> List[str]:
    """写一个日志文件（必要时切分）；返回 manifest 里的相对路径。"""
    paths = []
    parts = split_bytes(data, limit)
    target = industry_dir / relative
    target.parent.mkdir(parents=True, exist_ok=True)
    if len(parts) == 1:
        target.write_bytes(parts[0])
        paths.append(relative)
    else:
        for index, part in enumerate(parts):
            name = f"{relative}.part-{index:03d}"
            path = industry_dir / name
            path.write_bytes(part)
            paths.append(name)
    return paths


def extract_tar(path: Path, industry_dir: Path, limit: int) -> Tuple[int, int]:
    files = 0
    total = 0
    with tarfile.open(path, "r:*") as archive:
        for member in archive:
            if not member.isreg():
                continue
            relative = safe_name(member.name)
            if not relative:
                continue
            source = archive.extractfile(member)
            if source is None:
                continue
            data = source.read()
            files += len(write_log(industry_dir, relative, data, limit))
            total += len(data)
    return files, total


def extract_zip(path: Path, industry_dir: Path, limit: int) -> Tuple[int, int]:
    files = 0
    total = 0
    with zipfile.ZipFile(path) as archive:
        for info in archive.infolist():
            if info.is_dir():
                continue
            # 只接受普通文件（无外部属性里的符号链接标志）。
            mode = (info.external_attr >> 16) & 0o170000
            if mode == 0o120000:
                continue
            relative = safe_name(info.filename)
            if not relative:
                continue
            data = archive.read(info)
            files += len(write_log(industry_dir, relative, data, limit))
            total += len(data)
    return files, total


def main(argv: Iterable[str]) -> int:
    parser = argparse.ArgumentParser(description="Loghub 日志 → eval-extract 阴性语料")
    parser.add_argument("--input", required=True, type=Path, help="含 Loghub 压缩包的目录")
    parser.add_argument("--out", required=True, type=Path, help="输出目录（各语料目录建在它下面）")
    parser.add_argument("--limit-mib", type=int, default=4, help="单个文本文件的上限 MiB（缺省 4）")
    args = parser.parse_args(list(argv))
    if args.limit_mib <= 0:
        parser.error("--limit-mib 必须是正整数")
    if not args.input.is_dir():
        parser.error(f"--input 不是目录：{args.input}")
    limit = args.limit_mib * MIB

    args.out.mkdir(parents=True, exist_ok=True)
    extracted = 0
    for name, file_name in ARCHIVES:
        path = args.input / file_name
        if not path.is_file():
            print(f"跳过 {file_name}（文件不存在）")
            continue
        corpus = args.out / f"loghub-{name}"
        industry_dir = corpus / name
        industry_dir.mkdir(parents=True, exist_ok=True)
        if path.suffix.lower() == ".zip":
            files, total = extract_zip(path, industry_dir, limit)
        else:
            files, total = extract_tar(path, industry_dir, limit)
        manifest = {
            "industry": name,
            "source": {
                "dataset": "loghub",
                "file": file_name,
                "usage": "研究用途；数据本身不在仓库里",
            },
            "unscored_types": [],
            "files": [],
        }
        (industry_dir / "manifest.json").write_text(
            json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
        )
        extracted += 1
        print(f"loghub-{name}: {files} 个文件，{total / MIB:.1f} MiB（切分上限 {args.limit_mib} MiB）")
    if extracted == 0:
        print("没有解出任何日志：检查 --input 是否指向 Loghub 压缩包所在目录", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
