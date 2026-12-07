#!/usr/bin/env python3
"""把 Kingfisher 与 Nosey Parker 的规则样例转成 `cargo xtask eval-extract` 能读的语料目录。

用法（只依赖 Python 标准库与已装的 PyYAML；数据目录用参数给出，脚本里没有本机路径）：

    python3 -I rule_samples.py --input <含 kingfisher/ 与 noseyparker/ 的目录> --out <输出目录>

输入目录的布局（与两套开源规则的仓库布局一致）：

    <input>/kingfisher/crates/kingfisher-rules/{data,generated/rules}/*.yml
    <input>/noseyparker/crates/noseyparker/data/default/builtin/rules/*.yml

每条规则可带 `examples`（必须命中）与 `negative_examples`（必须不命中）。输出四个语料目录：

    <out>/rule-samples-kingfisher-dev/kingfisher-dev/{manifest.json,positive/*.txt,negative/*.txt}
    <out>/rule-samples-kingfisher-holdout/...
    <out>/rule-samples-noseyparker-dev/...
    <out>/rule-samples-noseyparker-holdout/...

- 规则按 `sha256(规则 id)` 最后一个字节的奇偶固定分成 dev（调规则用）与 holdout（只报最终数字）。
- 正例写进 `positive/<清洗后的规则 id>.txt`，每条规则一个文件、样例之间空一行；manifest 里按规则 id 映射到我们的实体类型，
  并记期望值——对方正则的捕获组（多组时取秘密值所在组，见 `SECRET_GROUP`）。
- 正则编译不了或取不出捕获组时，退而记“宽松期望”（`loose` 字段）：该类型任一提及只要原文是这一样例行的一部分就算命中，
  由 eval-extract 单独计数（这类在报告里单列，不与精确值混同）。
- 反例写进 `negative/<清洗后的规则 id>.txt`，manifest 的 `planted` 为空：那里的任何秘密类型提及都算误报。
- 类型映射：按 docs/specs/ontology.md；本阶段没有规则、也不打算在本阶段抽取的类型列入 `unscored_types`（不计分）。
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
from pathlib import Path
from typing import Dict, Iterable, List, Optional, Tuple

import yaml

LICENSE = "Apache-2.0"
SPLIT_RULE = "sha256(rule id) 的最后一个字节为偶数 → dev，奇数 → holdout"

# ---------------------------------------------------------------------------------------------
# 类型映射（docs/specs/ontology.md）
# ---------------------------------------------------------------------------------------------

# 本阶段没有规则的类型：命中不算对得上也不算误报，埋入不计入召回分母。值是本体里的类型名。
UNSCORED: Dict[str, str] = {
    "np.age.1": "public_key",
    "np.aws.3": "cloud_account",
    "np.arn.1": "cloud_resource",
    "np.s3.1": "object_bucket",
    "np.s3.2": "object_bucket",
    "np.gcs.1": "object_bucket",
    "np.gcs.2": "object_bucket",
    "np.github.5": "app_id",
    "np.google.1": "app_id",
    "np.linkedin.1": "app_id",
    "np.twitter.1": "app_id",
    "np.reactapp.1": "account",
    "np.msteams.1": "webhook",
    "np.slack.3": "webhook",
}

# 需要按语义指定类型的少数规则（其余走名字/来源的启发式）。
SPECIAL: Dict[str, str] = {
    # 连接串里取出的秘密是口令 / 账户密钥 → credential；整条连接串才是 connection_string。
    "np.azure.1": "credential",
    "np.azure.2": "credential",
    "np.mongodb.1": "credential",
    "np.postgres.1": "credential",
    "np.odbc.1": "credential",
    "np.generic.10": "connection_string",
    # 私钥类。
    "np.age.2": "private_key",
    "np.pem.1": "private_key",
    "np.pem.2": "private_key",
    "np.wireguard.1": "private_key",
    "np.wireguard.2": "credential",
    # 直接可用的 API Key / 访问密钥（本体：AccessKey ID 或可单独使用的 Key）。
    "np.aws.1": "access_key",
    "np.generic.2": "access_key",
    "np.google.5": "access_key",
    "np.heroku.1": "access_key",
    "np.mapbox.1": "access_key",
    "np.nuget.1": "access_key",
    "np.sauce.1": "access_key",
    "np.twilio.1": "access_key",
    "np.kagi.1": "access_key",
    "np.stackhawk.1": "access_key",
    "np.artifactory.1": "access_key",
    "np.dtrack.1": "access_key",
    "np.mailchimp.1": "access_key",
    "np.mailgun.1": "access_key",
    # AWS Secret Access Key 是秘密半边（credential），不要被名字里的 “Access Key” 带到 access_key。
    "np.aws.2": "credential",
    # OpenAI / Anthropic / Stripe 的 sk- 是 Bearer 令牌，与 ghp_ / xoxb_ 一样按 credential。
    "np.openai.1": "credential",
    "np.anthropic.1": "credential",
    "np.stripe.1": "credential",
    "np.stripe.2": "credential",
    # 名字里带 “API Key / API Token” 但样例是固定前缀的 Bearer 令牌：本项目的令牌规则产出 credential。
    "np.firecrawl.1": "credential",
    "np.groq.1": "credential",
    "np.jina.1": "credential",
    "np.tavily.1": "credential",
    "np.postman.1": "credential",
    "np.sendgrid.1": "credential",
    "np.rubygems.1": "credential",
    "np.appsync.1": "credential",
    "np.newrelic.1": "credential",
    "np.newrelic.2": "credential",
    "np.newrelic.3": "credential",
    "np.newrelic.4": "credential",
    "np.newrelic.5": "credential",
    "np.newrelic.6": "credential",
    "np.newrelic.7": "credential",
    "np.newrelic.8": "credential",
    "np.newrelic.9": "credential",
    # 域名是网络类型。
    "np.shopify.1": "domain",
}

# 多捕获组时秘密值所在的组（组号从 1 起；不在这里的取最后一个非空组并打印出来供复核）。
SECRET_GROUP: Dict[str, int] = {
    "np.auth0.1": 3,
    "np.azure.1": 2,
    "np.azure.2": 3,
    "np.blynk.8": 2,
    "np.blynk.9": 2,
    "np.generic.3": 2,
    "np.generic.4": 2,
    "np.generic.7": 2,
    "np.generic.8": 3,
    "np.generic.9": 2,
    "np.generic.10": 2,
    "np.generic.13": 2,
    "np.generic.14": 2,
    "np.gitalk.1": 2,
    "np.gradle.1": 2,
    "np.kubernetes.2": 2,
    "np.mongodb.1": 2,
    "np.netrc.1": 3,
    "np.odbc.1": 2,
    "np.phpmailer.1": 3,
    "np.postgres.1": 2,
    "np.psexec.1": 2,
    "np.vmware.1": 2,
    "np.aws.6": 2,
    "np.google.6": 2,
}


def map_type(source: str, rule: dict) -> str:
    """规则 → 我们的实体类型（未映射的类型进 unscored_types 的由调用方处理）。"""
    rule_id = rule["id"]
    if rule_id in UNSCORED:
        return UNSCORED[rule_id]
    if rule_id in SPECIAL:
        return SPECIAL[rule_id]
    if rule_id.startswith("kingfisher."):
        # Kingfisher 的 5 条例外规则都是连接串里的口令。
        return "credential"
    name = str(rule.get("name", "")).lower()
    if "password hash" in name:
        return "password_hash"
    if "private key" in name:
        return "private_key"
    if "preshared" in name:
        return "credential"
    if "connection string" in name or "connection uri" in name:
        return "connection_string"
    if "api key" in name or "access key" in name:
        return "access_key"
    return "credential"


# ---------------------------------------------------------------------------------------------
# 读取规则 YAML
# ---------------------------------------------------------------------------------------------


class RuleLoader(yaml.SafeLoader):
    """PyYAML 把裸 `=` 认成特殊标签；这里按普通字符串读（规则 YAML 里有 value: =）。"""


RuleLoader.add_constructor(
    "tag:yaml.org,2002:value", lambda loader, node: loader.construct_scalar(node)
)


def load_yaml(path: Path) -> dict:
    try:
        with path.open("r", encoding="utf-8") as handle:
            value = yaml.load(handle, Loader=RuleLoader)
    except yaml.YAMLError as error:
        raise SystemExit(f"{path} 不是合法 YAML：{error}") from error
    if not isinstance(value, dict):
        raise SystemExit(f"{path} 的顶层不是映射")
    return value


def collect_kingfisher(root: Path) -> List[dict]:
    """Kingfisher：data/*.yml 与 generated/rules/*.yml，按 id 去重（两份目录有重叠）。"""
    rules_dir = root / "crates" / "kingfisher-rules"
    files = sorted(rules_dir.glob("data/*.yml")) + sorted(
        rules_dir.glob("generated/rules/*.yml")
    )
    if not files:
        raise SystemExit(f"{rules_dir} 下没有找到规则 YAML")
    rules = []
    seen = set()
    for path in files:
        document = load_yaml(path)
        for rule in document.get("rules") or []:
            if not isinstance(rule, dict) or "id" not in rule:
                continue
            if rule["id"] in seen:
                continue
            seen.add(rule["id"])
            rule["_source_file"] = str(path.name)
            rules.append(rule)
    return rules


def collect_noseyparker(root: Path) -> List[dict]:
    """Nosey Parker：data/default/builtin/rules/*.yml。"""
    rules_dir = (
        root
        / "crates"
        / "noseyparker"
        / "data"
        / "default"
        / "builtin"
        / "rules"
    )
    files = sorted(rules_dir.glob("*.yml"))
    if not files:
        raise SystemExit(f"{rules_dir} 下没有找到规则 YAML")
    rules = []
    for path in files:
        document = load_yaml(path)
        for rule in document.get("rules") or []:
            if not isinstance(rule, dict) or "id" not in rule:
                continue
            rule["_source_file"] = str(path.name)
            rules.append(rule)
    return rules


# ---------------------------------------------------------------------------------------------
# 正则与期望值
# ---------------------------------------------------------------------------------------------

# 对方规则把全局标志写在模式中间（Python 的 re 只允许在开头），这里统一提到编译参数上。
GLOBAL_FLAG = re.compile(r"\(\?([a-zA-Z]+)\)")
FLAG_BITS = {"i": re.IGNORECASE, "m": re.MULTILINE, "s": re.DOTALL, "x": re.VERBOSE}
UNKNOWN_FLAGS: Dict[str, int] = {}


def compile_pattern(pattern: str) -> Optional["re.Pattern[str]"]:
    flags = 0

    def strip_flag(match: "re.Match[str]") -> str:
        nonlocal flags
        for char in match.group(1):
            bit = FLAG_BITS.get(char)
            if bit is None:
                UNKNOWN_FLAGS[char] = UNKNOWN_FLAGS.get(char, 0) + 1
            else:
                flags |= bit
        return ""

    try:
        return re.compile(GLOBAL_FLAG.sub(strip_flag, pattern), flags)
    except re.error:
        return None


def extend_jwt(example: str, value: str) -> str:
    """对方规则只捕获 JWT 的第一段时，把期望值扩到完整的点分令牌（如 AWS 会话令牌）。"""
    if not value.startswith("eyJ"):
        return value
    start = example.find(value)
    if start < 0:
        return value
    end = start + len(value)
    if end >= len(example) or example[end] != ".":
        return value
    token_chars = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz._-"
    while end < len(example) and example[end] in token_chars:
        end += 1
    return example[start:end]


def secret_group(compiled: "re.Pattern[str]", rule_id: str, example: str) -> Optional[str]:
    """从一条样例行里取秘密值：优先 `SECRET_GROUP`，否则取最后一个非空捕获组。"""
    match = compiled.search(example)
    if match is None:
        return None
    if rule_id in SECRET_GROUP:
        value = match.group(SECRET_GROUP[rule_id])
        return extend_jwt(example, value) if value else None
    if compiled.groups == 1:
        value = match.group(1)
        return extend_jwt(example, value) if value else None
    chosen = None
    for index in range(1, compiled.groups + 1):
        value = match.group(index)
        if value:
            chosen = value
    return extend_jwt(example, chosen) if chosen else None


def sanitized_name(rule_id: str) -> str:
    return re.sub(r"[^0-9A-Za-z._-]", "_", rule_id)


def split_of(rule_id: str) -> str:
    return "dev" if hashlib.sha256(rule_id.encode("utf-8")).digest()[-1] % 2 == 0 else "holdout"


# ---------------------------------------------------------------------------------------------
# 写语料
# ---------------------------------------------------------------------------------------------


def write_corpus(
    out_root: Path,
    name: str,
    industry: str,
    source: str,
    half: str,
    rules: List[dict],
    known_positives: "set[str]",
    long_positives: List[str],
) -> Tuple[Dict[str, int], int, int]:
    """写一个语料目录；返回（各类型正例数，宽松期望的条数，不计分规则数）。

    `known_positives` / `long_positives` 是**全部**规则的正例（不只本半）：反例里若有整行是别的规则的
    正例（或包含一条较长的正例），它不是“不该报的秘密”，而是跨规则的正例，写进阴性集只会制造假误报。
    """
    industry_dir = out_root / name / industry
    (industry_dir / "positive").mkdir(parents=True, exist_ok=True)
    (industry_dir / "negative").mkdir(parents=True, exist_ok=True)
    files = []
    loose: Dict[str, List[dict]] = {}
    used_names: Dict[str, str] = {}
    counts: Dict[str, int] = {}
    loose_examples = 0
    unscored_rules = 0
    for rule in rules:
        rule_id = rule["id"]
        base = sanitized_name(rule_id)
        if base in used_names and used_names[base] != rule_id:
            base = f"{base}-{hashlib.sha256(rule_id.encode()).hexdigest()[:8]}"
        used_names[base] = rule_id
        entity_type = map_type(source, rule)
        is_unscored = rule_id in UNSCORED
        if is_unscored:
            unscored_rules += 1

        examples = [str(example) for example in rule.get("examples") or []]
        if examples:
            relative = f"positive/{base}.txt"
            text = "\n\n".join(examples) + "\n"
            (industry_dir / relative).write_text(text, encoding="utf-8")
            planted = []
            seen_values = set()
            compiled = compile_pattern(str(rule.get("pattern", "")))
            for example in examples:
                value = secret_group(compiled, rule_id, example) if compiled else None
                if value is None or value not in example:
                    loose.setdefault(relative, []).append(
                        {"type": entity_type, "value": example}
                    )
                    loose_examples += 1
                    continue
                if value in seen_values:
                    continue
                seen_values.add(value)
                planted.append({"type": entity_type, "value": value})
                counts[entity_type] = counts.get(entity_type, 0) + 1
            files.append({"path": relative, "format": "txt", "planted": planted})

        negatives = [str(example) for example in rule.get("negative_examples") or []]
        negatives = [
            example
            for example in negatives
            if example.strip() not in known_positives
            and not any(positive in example for positive in long_positives)
        ]
        if negatives:
            relative = f"negative/{base}.txt"
            (industry_dir / relative).write_text(
                "\n\n".join(negatives) + "\n", encoding="utf-8"
            )
            files.append({"path": relative, "format": "txt", "planted": []})

    manifest = {
        "industry": industry,
        "source": {
            "dataset": source,
            "license": LICENSE,
            "split": half,
            "split_rule": SPLIT_RULE,
        },
        "unscored_types": sorted(set(UNSCORED.values())),
        "files": files,
    }
    if loose:
        manifest["loose"] = loose
    (industry_dir / "manifest.json").write_text(
        json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    return counts, loose_examples, unscored_rules


def main(argv: Iterable[str]) -> int:
    parser = argparse.ArgumentParser(description="Kingfisher / Nosey Parker 规则样例 → eval-extract 语料")
    parser.add_argument("--input", required=True, type=Path, help="含 kingfisher/ 与 noseyparker/ 的目录")
    parser.add_argument("--out", required=True, type=Path, help="输出目录（各语料目录建在它下面）")
    args = parser.parse_args(list(argv))
    if not args.input.is_dir():
        parser.error(f"--input 不是目录：{args.input}")

    args.out.mkdir(parents=True, exist_ok=True)
    sources = [
        ("kingfisher", collect_kingfisher(args.input / "kingfisher")),
        ("noseyparker", collect_noseyparker(args.input / "noseyparker")),
    ]
    for source, rules in sources:
        positive = [rule for rule in rules if rule.get("examples")]
        negative = [rule for rule in rules if rule.get("negative_examples")]
        known_positives = {
            str(example).strip()
            for rule in rules
            for example in rule.get("examples") or []
        }
        long_positives = [value for value in known_positives if len(value) >= 16]
        grouped = {"dev": [], "holdout": []}
        for rule in rules:
            grouped[split_of(rule["id"])].append(rule)
        for half in ("dev", "holdout"):
            industry = f"{source}-{half}"
            name = f"rule-samples-{source}-{half}"
            counts, loose_examples, unscored_rules = write_corpus(
                args.out,
                name,
                industry,
                source,
                half,
                grouped[half],
                known_positives,
                long_positives,
            )
            positive_count = sum(1 for rule in grouped[half] if rule.get("examples"))
            negative_count = sum(1 for rule in grouped[half] if rule.get("negative_examples"))
            summary = "、".join(f"{key}={value}" for key, value in sorted(counts.items()))
            print(
                f"{name}: {positive_count} 条正例规则、{negative_count} 条反例规则"
                f"（源里共 {len(positive)} / {len(negative)}）、期望 {sum(counts.values())}（{summary}）；"
                f"宽松期望 {loose_examples} 条，不计分规则 {unscored_rules} 条"
            )
    if UNKNOWN_FLAGS:
        summary = "、".join(f"{key}={value}" for key, value in sorted(UNKNOWN_FLAGS.items()))
        print(f"注意：有不在 Python re 里的全局标志，按无标志处理（{summary}）", file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
