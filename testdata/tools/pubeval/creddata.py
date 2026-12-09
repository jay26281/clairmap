#!/usr/bin/env python3
"""把 Samsung CredData 转成 `cargo xtask eval-extract` 能读的语料目录。

用法（只依赖 Python 标准库；数据目录用参数给出，脚本里没有任何本机路径）：

    python3 -I creddata.py --input <CredData 目录> --out <输出目录> [--max-mib 4]

输入是官方 `download_data.py` 生成的目录：`meta/<仓库>.csv` 每行一条标注，`data/<仓库>/…/<文件 ID>.<扩展名>` 是
混淆过的源文件（目录结构被打乱，按“仓库 + 文件 ID”找文件，不信 `FilePath`）。标注的列：

    RepoName, FileID, FilePath, LineStart, LineEnd, GroundTruth, ValueStart, ValueEnd, Category

- 仓库按 `sha256(RepoName)` 最后一个字节的奇偶**固定**分成 dev（偶数，调规则用）与 holdout（奇数，只报最终数字），
  同一仓库不跨两边。输出两个语料目录，各自只有一个行业目录，文件保留原来的扩展名：

      <out>/creddata-dev/dev/<仓库>/<文件 ID>.<扩展名>
      <out>/creddata-holdout/holdout/...

- **只收有标注的文件**（至少一行 T / F / X）；超过 `--max-mib` 的文件不收（数量在转换时打印）。
- **埋入值**：`GroundTruth = T` 且 `ValueStart` / `ValueEnd` 是区间、类别能映射的行，值按区间从文件里取
  （行号从 1 起，`ValueStart` / `ValueEnd` 是该行里的字符下标，右端不含）。多行的值只有私钥类埋第一行
  （`-----BEGIN …` 头行；评测对私钥按“提及原文包含埋入值”判）。`Category` 按 `:` 拆开，取第一个（最具体的）
  作为 `planted[].label`，映射见 `CATEGORY_MAP`。
- **按行的标注**（manifest 顶层的 `labeled_lines`）：T 行进 `true`，F 行进 `false`，X 行进 `unknown`；同一行既有 T
  又有 F / X 时按 T 算。评测据此归类没对上埋入值的提及：落在 F 行上的是误报，落在 T 行上的不算误报、也不算对上，
  落在 X 行与未标注行上的只计数（未标注的行不保证是阴性）。
- 值已由官方脚本混淆；转换不改文件内容，原样复制。不写仓库的原始信息，输出是确定性的。
"""

from __future__ import annotations

import argparse
import csv
import hashlib
import json
import os
import re
import sys
from collections import defaultdict
from pathlib import Path
from typing import Dict, Iterable, List, Optional, Tuple

LICENSE = "数据集框架 Apache-2.0（目录里的 LICENSE）；各文件沿用原项目的许可"
SPLIT_RULE = "sha256(RepoName) 的最后一个字节为偶数 → dev，奇数 → holdout"
REQUIRED_COLUMNS = ("RepoName", "FileID", "LineStart", "LineEnd", "GroundTruth", "ValueStart", "ValueEnd", "Category")
MIB = 1024 * 1024

# CredData 的 Category（按 `:` 拆开后的一个成分）→ 本体类型与理由。映射不到的在表外（见 UNMAPPED）。
CATEGORY_MAP: Dict[str, Tuple[str, str]] = {
    # ---- credential：本体的“口令、令牌与其他静态秘密”----
    "Password": ("credential", "硬编码的口令"),
    "SQL Password": ("credential", "连接串或语句里的口令"),
    "CMD Password": ("credential", "命令行里的口令"),
    "CURL User Password": ("credential", "curl 的用户名口令对"),
    "CURL Options": ("credential", "curl 的用户名口令对"),
    "URL Credentials": ("credential", "网址里的口令部分（值只是口令）"),
    "Credential": ("credential", "未细分的凭据值"),
    "Key": ("credential", "未指明服务的密钥或秘密"),
    "Secret": ("credential", "未指明服务的秘密"),
    "Token": ("credential", "未指明服务的令牌"),
    "Auth": ("credential", "未指明服务的认证值"),
    "API": ("credential", "未指明服务的 API 秘密"),
    "UUID": ("credential", "赋给密钥类变量的 UUID 形态的值（CredSweeper 的 UUID 规则）"),
    "OTP / 2FA Secret": ("credential", "双因素认证的共享秘密"),
    "Basic Authorization": ("credential", "HTTP Basic 的凭据"),
    "Bearer Authorization": ("credential", "HTTP Bearer 的令牌"),
    "NTLM Token": ("credential", "NTLM 的认证值"),
    "JSON Web Token": ("credential", "JWT"),
    "PASETO Token": ("credential", "PASETO 令牌"),
    "Azure Access Token": ("credential", "云访问令牌（JWT 形态）"),
    "Google OAuth Access Token": ("credential", "OAuth 访问令牌"),
    "Google OAuth Refresh Token": ("credential", "OAuth 刷新令牌"),
    "Dropbox App secret": ("credential", "应用秘密"),
    "CMD Token": ("credential", "命令行里的令牌"),
    "CMD Secret": ("credential", "命令行里的秘密"),
    "CMD ConvertTo-SecureString": ("credential", "PowerShell 加密前的口令"),
    "Product Activation Key": ("credential", "激活码（静态秘密）"),
    "Slack Token": ("credential", "Slack 令牌"),
    "Github Classic Token": ("credential", "GitHub 令牌"),
    "Docker Swarm Token": ("credential", "Swarm 加入令牌"),
    # ---- access_key：本体的“访问密钥（云 AK 与第三方 API Key）”----
    "AWS Client ID": ("access_key", "云访问密钥 ID"),
    "Alibaba Access Key ID": ("access_key", "云访问密钥 ID"),
    "Google API Key": ("access_key", "第三方 API Key"),
    "WunderGraph API Key": ("access_key", "第三方 API Key"),
    "MailGun API Key": ("access_key", "第三方 API Key"),
    "Grafana Provisioned API Key": ("access_key", "第三方 API Key"),
    "Grafana Service Account Token": ("access_key", "服务账号的 API 令牌（按 API Key 计）"),
    "Perplexity API Key": ("access_key", "第三方 API Key"),
    "Anthropic API Key": ("access_key", "第三方 API Key"),
    "Twilio Credentials": ("access_key", "Twilio 的账号 SID（标识部分）"),
    # ---- private_key ----
    "PEM Private Key": ("private_key", "PEM 私钥"),
    "BASE64 Private Key": ("private_key", "Base64 编码的私钥"),
    "BASE64 encoded PEM Private Key": ("private_key", "Base64 编码的 PEM 私钥"),
    "PuTTY Private Key": ("private_key", "PuTTY 私钥"),
    "NKEY Seed": ("private_key", "ed25519 私钥种子"),
    # ---- 其他有规则的本体类型 ----
    "JWK": ("public_key", "JWK 里的公钥材料"),
    "Tencent WeChat API App ID": ("app_id", "开放平台的应用标识"),
    "AWS S3 Bucket": ("object_bucket", "对象存储桶"),
    "Firebase Domain": ("domain", "Firebase 的站点域名"),
}

# 映射不到本体的 Category 与理由：这些 T 行仍进 `labeled_lines` 的 `true`，只是没有埋入值。
# 两张表里都没有的类别按未映射处理，并在转换时打印类别名（数据集以后加了新类别时能看见）。
UNMAPPED: Dict[str, str] = {
    "Nonce": "随机数不是凭据，本体没有对应类型",
    "Salt": "盐不是凭据，本体没有对应类型",
    "PASERK Keys": "密钥的序列化格式，可能是对称、公或私钥，本体的规则不覆盖",
    "AWS Multi": "同一处有多个凭据，值区间跨几行",
    "Google Multi": "同一处有多个凭据，值区间跨几行",
    "Alibaba Multi": "同一处有多个凭据，值区间跨几行",
    "Twilio Multi": "同一处有多个凭据，值区间跨几行",
    "Akamai Credentials": "标识与秘密成对，值区间不是单个秘密",
    "Salesforce Credentials": "标识与秘密成对，值区间不是单个秘密",
    "PostHog Credentials": "标识与秘密成对，值区间不是单个秘密",
    "Postman Credentials": "标识与秘密成对，值区间不是单个秘密",
}

# 多行的值只对这些类别（私钥）埋第一行。
PRIVATE_KEY_LABELS = {"PEM Private Key", "BASE64 encoded PEM Private Key", "PuTTY Private Key"}
SAFE_NAME = re.compile(r"[0-9A-Za-z_-]+")
# 数据目录里每个仓库自带的许可文件（不是源文件）。
LICENSE_FILE = "LICENSE.txt"


def split_of(repo: str) -> str:
    """仓库的固定分组：RepoName 的 sha256 最后一个字节为偶数时是 dev。"""
    return "dev" if hashlib.sha256(repo.encode("utf-8")).digest()[-1] % 2 == 0 else "holdout"


def primary_category(category: str) -> str:
    """`Category` 按 `:` 拆开后的第一个成分（最具体的那个）；没有时是空串。"""
    for part in category.split(":"):
        part = part.strip()
        if part:
            return part
    return ""


def target_type(category: str) -> Tuple[Optional[str], str]:
    """一个 Category 的（本体类型, 类别名）；映射不到时类型为 `None`。"""
    label = primary_category(category)
    mapping = CATEGORY_MAP.get(label)
    if mapping is not None:
        return mapping[0], label
    return None, label


def index_data(data_dir: Path, stats: Dict[str, int]) -> Dict[Tuple[str, str], List[Path]]:
    """`data/` 下的文件按（仓库, 文件 ID）登记；文件 ID 是去掉最后一个扩展名后的文件名。"""
    index: Dict[Tuple[str, str], List[Path]] = defaultdict(list)
    for current, _dirs, names in os.walk(data_dir):
        relative = Path(current).relative_to(data_dir)
        repo = relative.parts[0] if relative.parts else ""
        for name in names:
            if name == LICENSE_FILE:
                continue
            file_id = name.rsplit(".", 1)[0]
            if not SAFE_NAME.fullmatch(file_id):
                stats["名字不安全的文件"] += 1
                continue
            index[(repo, file_id)].append(Path(current) / name)
    return index


def read_meta(meta_dir: Path) -> List[dict]:
    """读全部 `meta/*.csv`；行按文件里的顺序返回。"""
    rows: List[dict] = []
    for path in sorted(meta_dir.glob("*.csv")):
        with path.open("r", newline="", encoding="utf-8") as handle:
            reader = csv.DictReader(handle)
            missing = [column for column in REQUIRED_COLUMNS if column not in reader.fieldnames]
            if missing:
                raise SystemExit(f"{path.name} 缺少列：{'、'.join(missing)}")
            for row in reader:
                rows.append(row)
    return rows


def parse_int(value: str) -> Optional[int]:
    """标注里的整数：空串与 -1 表示没有。"""
    value = (value or "").strip()
    if not value or value == "-1":
        return None
    try:
        return int(value)
    except ValueError:
        return None


def value_at(lines: List[str], row: dict, label: str, stats: Dict[str, int]) -> Optional[str]:
    """按区间从文件行里取埋入值；取不到时返回 `None` 并记原因。"""
    line_start = parse_int(row["LineStart"])
    line_end = parse_int(row["LineEnd"])
    value_start = parse_int(row["ValueStart"])
    value_end = parse_int(row["ValueEnd"])
    if line_start is None or line_end is None or value_start is None or value_end is None:
        stats["T 行没有值区间"] += 1
        return None
    if not 1 <= line_start <= line_end <= len(lines):
        stats["T 行的行号超出文件"] += 1
        return None
    first = lines[line_start - 1].rstrip("\r")
    if line_start == line_end:
        if not 0 <= value_start < value_end <= len(first):
            stats["T 行的值区间超出该行"] += 1
            return None
        value = first[value_start:value_end]
    else:
        if label not in PRIVATE_KEY_LABELS:
            stats["多行的值不是私钥，不埋"] += 1
            return None
        head = first[value_start:].strip()
        if not head.startswith("-----BEGIN"):
            stats["多行的私钥没有 BEGIN 头行，不埋"] += 1
            return None
        value = head
    if not value.strip():
        stats["T 行的值是空白"] += 1
        return None
    return value


def convert_file(
    rows: List[dict],
    source: Path,
    target: Path,
    stats: Dict[str, int],
) -> Tuple[List[dict], Dict[str, List[int]], Dict[str, int], int]:
    """算一个文件的埋入值与按行标注（不写盘：调用方确定要收这个文件之后才复制）。返回（埋入值, 按行标注, 各类别的计数, 行数）。"""
    data = source.read_bytes()
    try:
        lines = data.decode("utf-8").split("\n")
    except UnicodeDecodeError:
        lines = data.decode("utf-8", errors="replace").split("\n")
        stats["不是 UTF-8 的文件"] += 1
    planted: List[dict] = []
    labeled: Dict[str, List[int]] = {"true": [], "false": [], "unknown": []}
    counts: Dict[str, int] = {}
    seen = set()
    for row in rows:
        truth = row["GroundTruth"].strip().upper()
        line_start = parse_int(row["LineStart"])
        line_end = parse_int(row["LineEnd"])
        if line_start is None or line_end is None or line_start > line_end:
            stats["行号不完整的标注"] += 1
            continue
        span = range(max(line_start, 1), min(line_end, len(lines)) + 1)
        if truth == "T":
            labeled["true"].extend(span)
            entity_type, label = target_type(row["Category"])
            if entity_type is None:
                counts[f"{label or '（空）'}(未映射)"] = counts.get(f"{label or '（空）'}(未映射)", 0) + 1
                if label not in UNMAPPED:
                    stats[f"两张表里都没有的类别：{label or '（空）'}"] += 1
                continue
            value = value_at(lines, row, label, stats)
            if value is None:
                continue
            key = (entity_type, value, label)
            if key in seen:
                stats["重复的埋入值"] += 1
                continue
            seen.add(key)
            planted.append({"type": entity_type, "value": value, "label": label})
            counts[label] = counts.get(label, 0) + 1
        elif truth == "F":
            labeled["false"].extend(span)
        elif truth == "X":
            labeled["unknown"].extend(span)
        else:
            stats["GroundTruth 不是 T/F/X 的标注"] += 1
    true_lines = set(labeled["true"])
    # 同一行既有 T 又有 F / X 时按 T 算。
    labeled = {
        "true": sorted(true_lines),
        "false": sorted(set(labeled["false"]) - true_lines),
        "unknown": sorted(set(labeled["unknown"]) - true_lines),
    }
    return planted, labeled, counts, len(lines)


def write_corpus(
    out_root: Path,
    half: str,
    groups: List[Tuple[Tuple[str, str], List[dict]]],
    index: Dict[Tuple[str, str], List[Path]],
    max_bytes: int,
    stats: Dict[str, int],
) -> Dict[str, int]:
    """写一个语料目录；返回埋入值按类型的计数。"""
    industry = half
    industry_dir = out_root / f"creddata-{half}" / industry
    files = []
    labeled_lines: Dict[str, Dict[str, List[int]]] = {}
    by_type: Dict[str, int] = {}
    by_label: Dict[str, int] = {}
    for (repo, file_id), rows in groups:
        targets = index.get((repo, file_id), [])
        if not targets:
            stats["磁盘上找不到的文件"] += 1
            continue
        if len(targets) > 1:
            stats["同名的文件不止一个"] += 1
            continue
        source = targets[0]
        if not SAFE_NAME.fullmatch(repo):
            stats["名字不安全的仓库"] += 1
            continue
        size = source.stat().st_size
        if size > max_bytes:
            stats["超过大小上限的文件"] += 1
            stats["超过大小上限的文件里的标注"] += len(rows)
            continue
        if size == 0:
            stats["空文件"] += 1
            continue
        name = source.name
        if not SAFE_NAME.fullmatch(name.rsplit(".", 1)[0]) or not re.fullmatch(r"[0-9A-Za-z._-]*", name):
            stats["名字不安全的文件"] += 1
            continue
        relative = f"{repo}/{name}"
        target = industry_dir / relative
        planted, labeled, counts, line_count = convert_file(rows, source, target, stats)
        if not planted and not any(labeled.values()):
            # 既没有埋入值也没有按行标注的文件不收：也不复制，免得它留在输出目录里、却不在 manifest 里
            # （评测时会进阴性集）。
            continue
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(source.read_bytes())
        for entry in planted:
            by_type[entry["type"]] = by_type.get(entry["type"], 0) + 1
        for label, count in counts.items():
            by_label[label] = by_label.get(label, 0) + count
        files.append(
            {
                "path": relative,
                "format": name.rsplit(".", 1)[1].lower() if "." in name else "",
                "lines": line_count,
                "planted": planted,
            }
        )
        if any(labeled.values()):
            labeled_lines[relative] = labeled
    manifest = {
        "industry": industry,
        "source": {
            "dataset": "Samsung CredData",
            "license": LICENSE,
            "split": half,
            "split_rule": SPLIT_RULE,
            "note": "只有标注过的行有结论：没对上埋入值的提及按所在的行归类（见 labeled_lines）",
        },
        "unscored_types": [],
        "labeled_lines": labeled_lines,
        "files": files,
    }
    industry_dir.mkdir(parents=True, exist_ok=True)
    (industry_dir / "manifest.json").write_text(
        json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    return {"types": by_type, "labels": by_label, "files": len(files)}


def main(argv: Iterable[str]) -> int:
    parser = argparse.ArgumentParser(description="CredData → eval-extract 语料")
    parser.add_argument("--input", required=True, type=Path, help="CredData 目录（含 meta/ 与 data/）")
    parser.add_argument("--out", required=True, type=Path, help="输出目录（各语料目录建在它下面）")
    parser.add_argument("--max-mib", type=float, default=4, help="单个文件的上限 MiB（缺省 4；超过的不收）")
    args = parser.parse_args(list(argv))
    if args.max_mib <= 0:
        parser.error("--max-mib 必须是正数")
    meta_dir = args.input / "meta"
    data_dir = args.input / "data"
    if not meta_dir.is_dir() or not data_dir.is_dir():
        parser.error(f"--input 下要有 meta/ 与 data/：{args.input}")

    stats: Dict[str, int] = defaultdict(int)
    rows = read_meta(meta_dir)
    index = index_data(data_dir, stats)
    by_file: Dict[Tuple[str, str], List[dict]] = defaultdict(list)
    for row in rows:
        by_file[(row["RepoName"].strip(), row["FileID"].strip())].append(row)
    halves: Dict[str, List[Tuple[Tuple[str, str], List[dict]]]] = {"dev": [], "holdout": []}
    for key, file_rows in sorted(by_file.items()):
        halves[split_of(key[0])].append((key, file_rows))
    args.out.mkdir(parents=True, exist_ok=True)
    totals = {"T": 0, "F": 0, "X": 0}
    for row in rows:
        truth = row["GroundTruth"].strip().upper()
        if truth in totals:
            totals[truth] += 1
    print(
        f"标注 {len(rows)} 行（T {totals['T']}、F {totals['F']}、X {totals['X']}），"
        f"涉及 {len(by_file)} 个文件、{len({repo for repo, _ in by_file})} 个仓库"
    )
    for half in ("dev", "holdout"):
        result = write_corpus(
            args.out, half, halves[half], index, int(args.max_mib * MIB), stats
        )
        labels = "、".join(f"{key}={value}" for key, value in sorted(result["labels"].items(), key=lambda item: -item[1]))
        types = "、".join(f"{key}={value}" for key, value in sorted(result["types"].items(), key=lambda item: -item[1]))
        print(
            f"creddata-{half}: {len(halves[half])} 个有标注的文件，收了 {result['files']} 个；"
            f"埋入按类型（{types}）；按类别（{labels}）"
        )
    skipped = "、".join(f"{key} {value}" for key, value in sorted(stats.items()))
    print(f"没有埋入或没有收的（两边合计）：{skipped or '无'}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
