#!/usr/bin/env python3
"""把 ai4privacy openpii 的中文子集（`zh.jsonl`）转成 `cargo xtask eval-extract` 能读的语料目录。

用法（只依赖 Python 标准库；数据目录用参数给出，脚本里没有任何本机路径）：

    python3 -I openpii_zh.py --input <含 zh.jsonl 的目录> --out <输出目录> [--batch 50]

输入每行一条：

    {"uid": 123, "source_text": "...", "privacy_mask": [{"label", "start", "end", "value"}, ...]}

`start` / `end` 是 `source_text` 里的**字符**下标（转换时逐个核对 `source_text[start:end] == value`，
对不上就停下，不写任何值）。输出两个语料目录，各自只有一个行业目录：

    <out>/openpii-zh-dev/dev/{manifest.json,batch-*.txt}
    <out>/openpii-zh-holdout/holdout/...

- 样本按 `sha256(uid)` 最后一个字节的奇偶**固定**分成 dev（偶数，调规则用）与 holdout（奇数，只报最终数字）。
- 每 `--batch` 条样本拼成一个文本文件，一条一段（空行分隔）。
- **只映射本体里有、规则能抽的标签**，见 `LABEL_MAP`；映射到本体类型但本阶段不计分的标签列进 manifest 的
  `unscored_types`，本体里没有对应类型的标签不埋。
- **大陆格式**：这个子集是从英文语料机器翻译来的合成数据，手机号、身份证号大多不是大陆格式（邮箱的本地部分也常被翻成
  汉字）。计分的标签先过格式检查（见 `mainland_*` 与 `FORMAT_CHECK`）：不符合的记进 manifest 顶层的 `unscored_values`，
  不计分；各标签的比例在转换时打印。
- 不写 uid、不写标注以外的任何文字；输出是确定性的。
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
from pathlib import Path
from typing import Dict, Iterable, List, Tuple

LICENSE = "CC-BY-4.0"
SPLIT_RULE = "sha256(uid) 的最后一个字节为偶数 → dev，奇数 → holdout"
SOURCE_FILE = "zh.jsonl"

# 标签 → 本体类型与理由。第三项为真时计分（再过格式检查），为假时不计分（类型进 unscored_types）。
# 本体里没有对应类型的标签（日期、年龄、称谓等）不在表里，也不埋：提及不可能是这些类型，计分与否无关。
LABEL_MAP: Dict[str, Tuple[str, bool, str]] = {
    # ---- 计分 ----
    # 本体的 phone：只计大陆手机（1[3-9] 加 10 位）与大陆座机（0 加区号加本地号码）的写法，见 mainland_phone。
    "TELEPHONENUM": ("phone", True, "本体的 phone；只计符合大陆手机或大陆座机写法的值"),
    # 本体的 id_card：18 位核对校验位与出生日期，15 位转 18 位；字母开头的“证件号”不是身份证。
    "IDCARDNUM": ("id_card", True, "本体的 id_card；只计 18 位带合法校验位或 15 位的值"),
    # 本体的 bank_card：仅 PAN；内置规则带 Luhn 校验，不满足 Luhn 的值规则必然不抽，计了没有意义。
    "CREDITCARDNUMBER": ("bank_card", True, "本体的 bank_card；只计满足 Luhn 的值"),
    "EMAIL": ("email", True, "本体的 email；只计本地部分是 ASCII 的值"),
    "IPV4": ("ip", True, "本体的 ip；四个 0–255 的十进制段，全部计分"),
    "URL": ("url", True, "本体的 url；全部计分"),
    "PASSWORD": ("credential", True, "本体的 credential（口令）；全部计分"),
    # ---- 不计分（映射到本体类型，进 unscored_types：命中不算对得上也不算误报）----
    # 姓与名分开标注（GIVENNAME / SURNAME 各是一段），person 的规则抽的是完整姓名，对不上。
    "GIVENNAME": ("person", False, "只标了名，person 的规则抽完整姓名"),
    "SURNAME": ("person", False, "只标了姓，person 的规则抽完整姓名"),
    "DOCTORNAME": ("person", False, "只标了名，person 的规则抽完整姓名"),
    "CITY": ("address", False, "只标了地址的一个成分"),
    "STREET": ("address", False, "只标了地址的一个成分"),
    "BUILDINGNUM": ("address", False, "只标了地址的一个成分"),
    "ORGANISATION": ("organization", False, "合成文本里的机构名没有稳定形态，这一轮不看"),
    "BANKNAME": ("organization", False, "合成文本里的机构名没有稳定形态，这一轮不看"),
    # 驾照、护照在本体里是 id_document（M2），本阶段没有规则。
    "DRIVERLICENSENUM": ("id_document", False, "本体的 id_document；本阶段没有规则"),
    "PASSPORTNUM": ("id_document", False, "本体的 id_document；本阶段没有规则"),
    # 社保号在本体里是 member_no（kind = social_security），本阶段没有针对它的规则。
    "SOCIALNUM": ("member_no", False, "本体的 member_no；本阶段没有规则"),
    "USERNAME": ("account", False, "本体的 account；不带系统标识定不了，本阶段没有规则"),
    "ACCOUNTNUM": ("financial_account", False, "本体的 financial_account；本阶段没有规则"),
}

# 大陆手机号：可选的 +86 / 0086 前缀，1[3-9] 加 10 位。
_CN_MOBILE = re.compile(r"(?:(?:\+|00)?86)?1[3-9][0-9]{9}")
# 大陆座机：可选的国家码前缀，0 加 2–3 位区号加 7–8 位本地号码，即 0 开头共 10–12 位（不查区号表）。
_CN_LANDLINE = re.compile(r"(?:(?:\+|00)?86)?0[0-9]{9,11}")
# 大陆写法里出现的字符：数字、空格与横线，以及开头的国家码。点、括号分隔的是别的国家的写法（这个子集是从英文语料
# 翻译来的），不算大陆格式。
_CN_PHONE_FORM = re.compile(r"(?:(?:\+86|0086)[ -]?)?[0-9]+(?:[ -][0-9]+)*")
_PHONE_SEPARATORS = re.compile(r"[\s\-]")
# 大陆写法的分组（各段数字的位数）：手机不分组或 3-4-4；座机不分组，或区号（2–3 位）与本地号码（7–8 位）两组。
# 这个子集里大量 0 开头的号码其实是英文语料里的号码，按 3-3-4、3-4-4、5-6 分组，不是大陆写法。
_CN_MOBILE_GROUPS = {(11,), (3, 4, 4)}
_CN_LANDLINE_GROUPS = {(10,), (11,), (3, 7), (3, 8), (4, 7), (4, 8)}
# 邮箱的本地部分：ASCII 的 atom 字符（本体按 domain 规范化域名部分，本地部分原样）。
_ASCII_LOCAL = re.compile(r"[A-Za-z0-9!#$%&'*+/=?^_`{|}~.\-]+")
# 18 位身份证：地址码、出生日期、顺序码、校验位。
_ID_18 = re.compile(r"[1-9][0-9]{5}(?:18|19|20)[0-9]{2}(?:0[1-9]|1[0-2])(?:0[1-9]|[12][0-9]|3[01])[0-9]{3}[0-9X]")
_ID_15 = re.compile(r"[1-9][0-9]{5}[0-9]{2}(?:0[1-9]|1[0-2])(?:0[1-9]|[12][0-9]|3[01])[0-9]{3}")
_ID_WEIGHTS = (7, 9, 10, 5, 8, 4, 2, 1, 6, 3, 7, 9, 10, 5, 8, 4, 2)
_ID_CHECK = "10X98765432"
_IPV4 = re.compile(r"(?:0|[1-9][0-9]{0,2})(?:\.(?:0|[1-9][0-9]{0,2})){3}")


def split_of(uid: str) -> str:
    """样本的固定分组：uid 的 sha256 最后一个字节为偶数时是 dev。"""
    return "dev" if hashlib.sha256(uid.encode("utf-8")).digest()[-1] % 2 == 0 else "holdout"


def mainland_phone(value: str) -> bool:
    """大陆写法的手机号或座机号：只有数字、空格与横线（可带国家码前缀），去掉空格与横线后是大陆手机号或座机号，
    分组也是大陆的写法（见 `_CN_*_GROUPS`）。"""
    if not _CN_PHONE_FORM.fullmatch(value):
        return False
    digits = _PHONE_SEPARATORS.sub("", value)
    groups = tuple(len(group) for group in re.findall(r"[0-9]+", value))
    if value.startswith(("+86", "0086")):
        groups = groups[1:]
    if _CN_MOBILE.fullmatch(digits) is not None:
        return groups in _CN_MOBILE_GROUPS
    return _CN_LANDLINE.fullmatch(digits) is not None and groups in _CN_LANDLINE_GROUPS


def ascii_email(value: str) -> bool:
    """本地部分是 ASCII；域名部分由邮箱规则自己判断。"""
    local = value.rpartition("@")[0]
    return "@" in value and _ASCII_LOCAL.fullmatch(local) is not None


def mainland_id_card(value: str) -> bool:
    """18 位（校验位按 GB 11643、出生日期合法）或 15 位的公民身份号码；可带分组用的空格与横线。"""
    compact = re.sub(r"[ -]", "", value).upper()
    if _ID_18.fullmatch(compact):
        total = sum(int(digit) * weight for digit, weight in zip(compact[:17], _ID_WEIGHTS))
        return _ID_CHECK[total % 11] == compact[17]
    return _ID_15.fullmatch(compact) is not None


def luhn_valid(number: str) -> bool:
    """银行卡号的 Luhn 校验（忽略空格与横线）；不足两位、含别的字符的按不合法算。"""
    compact = number.replace(" ", "").replace("-", "")
    if len(compact) < 2 or not compact.isascii() or not compact.isdigit():
        return False
    total = 0
    for position, char in enumerate(reversed(compact)):
        digit = ord(char) - ord("0")
        if position % 2 == 1:
            digit *= 2
            if digit > 9:
                digit -= 9
        total += digit
    return total % 10 == 0


def valid_ipv4(value: str) -> bool:
    return _IPV4.fullmatch(value) is not None and all(int(part) <= 255 for part in value.split("."))


# 计分标签的格式检查；不在表里的计分标签全部计分。
FORMAT_CHECK = {
    "TELEPHONENUM": ("大陆手机或座机的写法与分组", mainland_phone),
    "IDCARDNUM": ("大陆身份证格式", mainland_id_card),
    "CREDITCARDNUMBER": ("Luhn", luhn_valid),
    "EMAIL": ("ASCII 本地部分", ascii_email),
    "IPV4": ("IPv4 格式", valid_ipv4),
}


def read_samples(path: Path) -> List[dict]:
    """读 JSONL；核对每条标注的区间与原文一致。错误里只有行号与标签，没有值。"""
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
            for key in ("uid", "source_text", "privacy_mask"):
                if key not in sample:
                    raise SystemExit(f"{path.name} 第 {line_number} 行缺少 {key}")
            for mask in sample["privacy_mask"]:
                start, end = mask.get("start"), mask.get("end")
                text = sample["source_text"]
                if (
                    not isinstance(start, int)
                    or not isinstance(end, int)
                    or not 0 <= start <= end <= len(text)
                    or text[start:end] != mask.get("value")
                ):
                    raise SystemExit(
                        f"{path.name} 第 {line_number} 行的 {mask.get('label')!r} 标注区间与原文不一致"
                    )
            samples.append(sample)
    return samples


def expectations_of(samples: Iterable[dict]) -> Tuple[List[dict], List[dict], Dict[str, int]]:
    """一批样本的（计分的埋入值，不计分的埋入值，各标签的计数）。

    计数：`<标签>` 是计分的埋入数，`<标签>(不计分)` 是不符合格式、进了 unscored_values 的数，`<标签>(未计分类型)`
    是映射到本体类型但不计分的数，`<标签>(未映射)` 是本体里没有对应类型的数。
    """
    planted: List[dict] = []
    unscored: List[dict] = []
    counts: Dict[str, int] = {}
    for sample in samples:
        seen = set()
        for mask in sample["privacy_mask"]:
            label = mask["label"]
            value = mask["value"]
            mapping = LABEL_MAP.get(label)
            if mapping is None:
                key = (label, value)
                if key in seen:
                    continue
                seen.add(key)
                counts[f"{label}(未映射)"] = counts.get(f"{label}(未映射)", 0) + 1
                continue
            entity_type, scored, _reason = mapping
            key = (entity_type, value)
            if key in seen:
                continue
            seen.add(key)
            entry = {"type": entity_type, "value": value}
            if not scored:
                counts[f"{label}(未计分类型)"] = counts.get(f"{label}(未计分类型)", 0) + 1
            elif FORMAT_CHECK.get(label) is not None and not FORMAT_CHECK[label][1](value):
                unscored.append(entry)
                counts[f"{label}(不计分)"] = counts.get(f"{label}(不计分)", 0) + 1
            else:
                planted.append(entry)
                counts[label] = counts.get(label, 0) + 1
    return planted, unscored, counts


def write_corpus(
    out_root: Path,
    name: str,
    industry: str,
    half: str,
    samples: List[dict],
    batch_size: int,
) -> Dict[str, int]:
    """写一个语料目录；返回各标签的计数（只给标准输出用）。"""
    industry_dir = out_root / name / industry
    industry_dir.mkdir(parents=True, exist_ok=True)
    files = []
    total: Dict[str, int] = {}
    unscored_values: Dict[str, List[dict]] = {}
    for start in range(0, len(samples), batch_size):
        batch = samples[start : start + batch_size]
        relative = f"batch-{start // batch_size:04d}.txt"
        text = "\n\n".join(sample["source_text"] for sample in batch) + "\n"
        (industry_dir / relative).write_text(text, encoding="utf-8")
        planted, unscored, counts = expectations_of(batch)
        for key, value in counts.items():
            total[key] = total.get(key, 0) + value
        if unscored:
            unscored_values[relative] = unscored
        files.append({"path": relative, "format": "txt", "planted": planted})
    unscored_types = sorted({entity_type for entity_type, scored, _ in LABEL_MAP.values() if not scored})
    manifest = {
        "industry": industry,
        "source": {
            "dataset": "ai4privacy/openpii（中文子集）",
            "file": SOURCE_FILE,
            "license": LICENSE,
            "split": half,
            "split_rule": SPLIT_RULE,
        },
        "unscored_types": unscored_types,
        "unscored_values": unscored_values,
        "files": files,
    }
    (industry_dir / "manifest.json").write_text(
        json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    return total


def main(argv: Iterable[str]) -> int:
    parser = argparse.ArgumentParser(description="openpii 中文子集 → eval-extract 语料")
    parser.add_argument("--input", required=True, type=Path, help="含 zh.jsonl 的目录（或 zh.jsonl 本身）")
    parser.add_argument("--out", required=True, type=Path, help="输出目录（各语料目录建在它下面）")
    parser.add_argument("--batch", type=int, default=50, help="每个文本文件的样本数（缺省 50）")
    args = parser.parse_args(list(argv))
    if args.batch <= 0:
        parser.error("--batch 必须是正整数")
    path = args.input / SOURCE_FILE if args.input.is_dir() else args.input
    if not path.is_file():
        parser.error(f"找不到 {path}")

    samples = read_samples(path)
    grouped = {"dev": [], "holdout": []}
    for sample in samples:
        grouped[split_of(str(sample["uid"]))].append(sample)
    args.out.mkdir(parents=True, exist_ok=True)
    overall: Dict[str, int] = {}
    for half in ("dev", "holdout"):
        industry = half
        name = f"openpii-zh-{half}"
        counts = write_corpus(args.out, name, industry, half, grouped[half], args.batch)
        for key, value in counts.items():
            overall[key] = overall.get(key, 0) + value
        summary = "、".join(f"{key}={value}" for key, value in sorted(counts.items()))
        print(f"{name}: {len(grouped[half])} 条样本（{summary}）")
    print("大陆格式的比例（dev 与 holdout 合计，只看计分标签）：")
    for label, (description, _check) in FORMAT_CHECK.items():
        scored = overall.get(label, 0)
        dropped = overall.get(f"{label}(不计分)", 0)
        share = scored / (scored + dropped) * 100 if scored + dropped else 0.0
        print(f"  {label}: {scored} / {scored + dropped} 符合{description}（{share:.1f}%）")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
