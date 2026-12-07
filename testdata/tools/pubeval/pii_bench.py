#!/usr/bin/env python3
"""把 pii-bench-zh 的 JSONL 转成 `cargo xtask eval-extract` 能读的语料目录。

用法（只依赖 Python 标准库；数据目录用参数给出，脚本里没有任何本机路径）：

    python3 -I pii_bench.py --input <pii-bench-zh 目录> --out <输出目录> [--batch 50]

输入是 `pii_bench_zh.jsonl`（正式文体）与 `pii_bench_zh_chat.jsonl`（口语聊天），每行：

    {"id": "...", "text": "...", "entities": [{"text", "type", "start", "end"}]}

输出四个语料目录，各自只有一个行业目录（`eval-extract` 把语料根下的第一级目录当行业）：

    <out>/pii-bench-zh-formal-dev/formal-dev/{manifest.json,batch-*.txt}
    <out>/pii-bench-zh-formal-holdout/formal-holdout/...
    <out>/pii-bench-zh-chat-dev/chat-dev/...
    <out>/pii-bench-zh-chat-holdout/chat-holdout/...

- 样本按 `sha256(id)` 最后一个字节的奇偶**固定**分成 dev（偶数，调规则用）与 holdout（奇数，只报最终数字）。
- 每 `--batch` 条样本拼成一个文本文件：正式文体一条一段（空行分隔），聊天一条一行。这样引擎看到的是正常大小的文档。
- manifest 的 `planted[]` 记埋入值：phone → phone、id_number → id_card、bank_card → bank_card、email → email、
  person → person；address / passport / license_plate 映射到 address / id_document / vehicle_id 并列入
  `unscored_types`（本阶段不抽取，命中不算对得上也不算误报、埋入不计入召回分母）。
- `bank_card` 里不满足 Luhn 的（数据集的这一类大多数如此）记进 manifest 顶层的 `unscored_values`，
  不进 `planted[]`：内置规则的 `luhn` 校验器会拒掉它们，计入只会得到一个没有意义的召回；
  满足 Luhn 的照常计分。数量在转换时打印（各语料目录分别计）。
- 不写样本 id、不写标注以外的任何文字；输出是确定性的（同一输入得到逐字节相同的文件）。
"""

from __future__ import annotations

import argparse
import hashlib
import json
import sys
from pathlib import Path
from typing import Dict, Iterable, List, Tuple

LICENSE = "Apache-2.0"
SPLIT_RULE = "sha256(sample id) 的最后一个字节为偶数 → dev，奇数 → holdout"
# 本阶段不抽取的类型：manifest 里用本体类型名，并列入 unscored_types。
UNSCORED_TYPES = ["address", "id_document", "vehicle_id"]
TYPE_MAP = {
    "phone": "phone",
    "id_number": "id_card",
    "bank_card": "bank_card",
    "email": "email",
    "person": "person",
    "address": "address",
    "passport": "id_document",
    "license_plate": "vehicle_id",
}
SUBSETS = [
    ("formal", "pii_bench_zh.jsonl", "formal"),
    ("chat", "pii_bench_zh_chat.jsonl", "chat"),
]


def split_of(sample_id: str) -> str:
    """样本的固定分组：id 的 sha256 最后一个字节为偶数时是 dev。"""
    return "dev" if hashlib.sha256(sample_id.encode("utf-8")).digest()[-1] % 2 == 0 else "holdout"


def read_samples(path: Path) -> List[dict]:
    samples = []
    with path.open("r", encoding="utf-8") as handle:
        for line_number, line in enumerate(handle, 1):
            line = line.strip()
            if not line:
                continue
            try:
                sample = json.loads(line)
            except json.JSONDecodeError as error:
                raise SystemExit(f"{path.name} 第 {line_number} 行不是合法 JSON：{error}") from error
            for key in ("id", "text", "entities"):
                if key not in sample:
                    raise SystemExit(f"{path.name} 第 {line_number} 行缺少 {key}")
            samples.append(sample)
    return samples


def luhn_valid(number: str) -> bool:
    """银行卡号的 Luhn 校验（忽略空格与横线）；不足两位、含别的字符的按不合法算。"""
    compact = number.replace(" ", "").replace("-", "")
    if len(compact) < 2 or not compact.isascii() or not compact.isdigit():
        return False
    digits = [ord(char) - ord("0") for char in compact]
    total = 0
    for position, digit in enumerate(reversed(digits)):
        if position % 2 == 1:
            digit *= 2
            if digit > 9:
                digit -= 9
        total += digit
    return total % 10 == 0


def planted_of(sample: dict) -> Tuple[List[dict], List[dict]]:
    """一条样本的期望值：只保留能对上实体类型的字段，重复值只记一次。

    返回（计分的埋入值，不计分的埋入值）；不计分的只有不满足 Luhn 的银行卡号。
    """
    planted = []
    unscored = []
    seen = set()
    for entity in sample["entities"]:
        source_type = entity.get("type")
        entity_type = TYPE_MAP.get(source_type)
        if entity_type is None:
            raise SystemExit(f"样本 {sample['id']} 有未映射的类型 {source_type!r}")
        value = entity.get("text")
        if not isinstance(value, str) or not value:
            raise SystemExit(f"样本 {sample['id']} 的实体缺少 text")
        if value not in sample["text"]:
            raise SystemExit(f"样本 {sample['id']} 的实体原文不在 text 里（标注不一致）")
        key = (entity_type, value)
        if key in seen:
            continue
        seen.add(key)
        if source_type == "bank_card" and not luhn_valid(value):
            unscored.append({"type": entity_type, "value": value})
            continue
        planted.append({"type": entity_type, "value": value})
    return planted, unscored


def write_corpus(
    out_root: Path,
    name: str,
    industry: str,
    subset: str,
    half: str,
    samples: List[dict],
    batch_size: int,
    source_file: str,
) -> Dict[str, int]:
    """写一个语料目录；返回各实体类型的埋入数（只给标准输出用）。"""
    industry_dir = out_root / name / industry
    industry_dir.mkdir(parents=True, exist_ok=True)
    files = []
    counts: Dict[str, int] = {}
    unscored_values: Dict[str, List[dict]] = {}
    separator = "\n" if subset == "chat" else "\n\n"
    for start in range(0, len(samples), batch_size):
        batch = samples[start : start + batch_size]
        relative = f"batch-{start // batch_size:04d}.txt"
        text = separator.join(sample["text"] for sample in batch) + "\n"
        (industry_dir / relative).write_text(text, encoding="utf-8")
        planted = []
        unscored = []
        for sample in batch:
            scored, unscored_of_sample = planted_of(sample)
            planted.extend(scored)
            unscored.extend(unscored_of_sample)
        for entry in planted:
            counts[entry["type"]] = counts.get(entry["type"], 0) + 1
        for entry in unscored:
            counts[f"{entry['type']}(不计分)"] = counts.get(f"{entry['type']}(不计分)", 0) + 1
        if unscored:
            unscored_values[relative] = unscored
        files.append(
            {
                "path": relative,
                "format": "txt",
                "planted": planted,
            }
        )
    manifest = {
        "industry": industry,
        "source": {
            "dataset": "pii-bench-zh",
            "file": source_file,
            "license": LICENSE,
            "subset": subset,
            "split": half,
            "split_rule": SPLIT_RULE,
        },
        "unscored_types": UNSCORED_TYPES,
        "unscored_values": unscored_values,
        "files": files,
    }
    (industry_dir / "manifest.json").write_text(
        json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    return counts


def main(argv: Iterable[str]) -> int:
    parser = argparse.ArgumentParser(description="pii-bench-zh → eval-extract 语料")
    parser.add_argument("--input", required=True, type=Path, help="含 pii_bench_zh*.jsonl 的目录")
    parser.add_argument("--out", required=True, type=Path, help="输出目录（各语料目录建在它下面）")
    parser.add_argument("--batch", type=int, default=50, help="每个文本文件的样本数（缺省 50）")
    args = parser.parse_args(list(argv))
    if args.batch <= 0:
        parser.error("--batch 必须是正整数")
    if not args.input.is_dir():
        parser.error(f"--input 不是目录：{args.input}")

    args.out.mkdir(parents=True, exist_ok=True)
    for subset, file_name, industry_base in SUBSETS:
        path = args.input / file_name
        if not path.is_file():
            parser.error(f"找不到 {path}")
        samples = read_samples(path)
        grouped = {"dev": [], "holdout": []}
        for sample in samples:
            grouped[split_of(sample["id"])].append(sample)
        for half in ("dev", "holdout"):
            industry = f"{industry_base}-{half}"
            name = f"pii-bench-zh-{industry_base}-{half}"
            counts = write_corpus(
                args.out,
                name,
                industry,
                subset,
                half,
                grouped[half],
                args.batch,
                file_name,
            )
            summary = "、".join(f"{key}={value}" for key, value in sorted(counts.items()))
            print(f"{name}: {len(grouped[half])} 条样本，埋入 {sum(counts.values())}（{summary}）")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
