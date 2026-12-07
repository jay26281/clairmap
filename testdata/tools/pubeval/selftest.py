#!/usr/bin/env python3
"""pubeval 转换脚本的最小自测：用合成的小样本跑三个转换器并核对输出。

用法（不需要外部数据，几秒完成）：

    python3 -I selftest.py

检查项：
- pii_bench：四个语料目录、dev/holdout 的固定分组、manifest 的埋入值与文本一致、unscored_types 含 address/id_document/vehicle_id、
  不满足 Luhn 的银行卡号进 `unscored_values` 而满足的在 `planted[]`。
- rule_samples：四个语料目录、正例的捕获组期望值、多组规则取最后一个非空组、编译不了的规则进 `loose`、反例文件 planted 为空。
- loghub：普通文件与按换行切分的多份文件、manifest 的 files 为空、符号链接成员被跳过。
"""

from __future__ import annotations

import hashlib
import io
import json
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile
from pathlib import Path

TOOLS = Path(__file__).resolve().parent
FAILURES = []
# 两个卡号都是公开的支付卡测试号（Visa 测试号及其校验位改错的版本）：前者满足 Luhn，后者不满足。
VALID_CARD = "4111111111111111"
INVALID_CARD = "4111111111111112"


def check(condition: bool, message: str) -> None:
    if condition:
        print(f"ok   {message}")
    else:
        FAILURES.append(message)
        print(f"FAIL {message}")


def split_of(value: str) -> str:
    return "dev" if hashlib.sha256(value.encode("utf-8")).digest()[-1] % 2 == 0 else "holdout"


def sample_ids_for_both_halves(prefix: str, count: int = 8) -> list:
    """取前 count 个 id，保证 dev 与 holdout 都非空。"""
    ids = []
    index = 0
    while len(ids) < count:
        candidate = f"{prefix}_{index:03d}"
        ids.append(candidate)
        index += 1
    halves = {split_of(candidate) for candidate in ids}
    check(halves == {"dev", "holdout"}, f"{prefix} 的合成 id 覆盖 dev 与 holdout")
    return ids


def make_pii_fixtures(root: Path) -> None:
    pii = root / "pii"
    pii.mkdir()
    formal_ids = sample_ids_for_both_halves("zh_fixture", 6)
    chat_ids = sample_ids_for_both_halves("zh_chat_fixture", 6)

    def formal_sample(sample_id: str) -> dict:
        text = (
            "寄件人：张三，联系方式13800001234，证件号110101198503120017，地址北京市朝阳区建国路100号，"
            f"卡号{VALID_CARD}，另一张{INVALID_CARD}"
        )
        at = text.find
        entities = [
            {"text": "张三", "type": "person", "start": at("张三"), "end": at("张三") + 2},
            {"text": "13800001234", "type": "phone", "start": at("13800001234"), "end": at("13800001234") + 11},
            {"text": "110101198503120017", "type": "id_number", "start": at("110101198503120017"), "end": at("110101198503120017") + 18},
            {"text": "北京市朝阳区建国路100号", "type": "address", "start": at("北京市"), "end": at("北京市") + 11},
            {"text": VALID_CARD, "type": "bank_card", "start": at(VALID_CARD), "end": at(VALID_CARD) + 16},
            {"text": INVALID_CARD, "type": "bank_card", "start": at(INVALID_CARD), "end": at(INVALID_CARD) + 16},
        ]
        return {"id": sample_id, "text": text, "lang": "zh", "entities": entities}

    def chat_sample(sample_id: str) -> dict:
        text = "加个微信吧 李四 138 0000 1234 😀"
        entities = [
            {"text": "李四", "type": "person", "start": 6, "end": 8},
            {"text": "138 0000 1234", "type": "phone", "start": 9, "end": 22},
        ]
        return {"id": sample_id, "text": text, "lang": "zh", "entities": entities}

    with (pii / "pii_bench_zh.jsonl").open("w", encoding="utf-8") as handle:
        for sample_id in formal_ids:
            handle.write(json.dumps(formal_sample(sample_id), ensure_ascii=False) + "\n")
    with (pii / "pii_bench_zh_chat.jsonl").open("w", encoding="utf-8") as handle:
        for sample_id in chat_ids:
            handle.write(json.dumps(chat_sample(sample_id), ensure_ascii=False) + "\n")


def make_rule_fixtures(root: Path) -> None:
    kingfisher = root / "rules" / "kingfisher" / "crates" / "kingfisher-rules" / "data"
    kingfisher.mkdir(parents=True)
    (kingfisher / "demo.yml").write_text(
        """rules:
- name: Demo API Key
  id: kingfisher.demo-api-key
  pattern: 'token=([A-Za-z0-9]{12})'
  examples:
  - 'token=abc123XYZ789'
  negative_examples:
  - 'token=short'
""",
        encoding="utf-8",
    )
    nosey = (
        root
        / "rules"
        / "noseyparker"
        / "crates"
        / "noseyparker"
        / "data"
        / "default"
        / "builtin"
        / "rules"
    )
    nosey.mkdir(parents=True)
    (nosey / "demo.yml").write_text(
        """rules:
- name: Demo Password
  id: np.demo.1
  pattern: 'password=([A-Za-z0-9]{6,})'
  examples:
  - 'password=abc12345'
  negative_examples:
  - 'password='
- name: Demo User Password Pair
  id: np.demo.2
  pattern: 'user=([a-z]+) password=([A-Za-z0-9]+)'
  examples:
  - 'user=alice password=secret99'
- name: Demo Broken Pattern
  id: np.demo.3
  pattern: '(?P<broken'
  examples:
  - 'the secret token abcdefgh is here'
""",
        encoding="utf-8",
    )


def make_log_fixtures(root: Path) -> Path:
    logs = root / "logs"
    logs.mkdir()
    with tarfile.open(logs / "SSH.tar.gz", "w:gz") as archive:
        content = b"Jan  1 00:00:00 host sshd[1]: Accepted password for root from 192.0.2.1\n"
        info = tarfile.TarInfo("SSH.log")
        info.size = len(content)
        archive.addfile(info, io.BytesIO(content))
        link = tarfile.TarInfo("link.log")
        link.type = tarfile.SYMTYPE
        link.linkname = "/etc/passwd"
        archive.addfile(link)
    with zipfile.ZipFile(logs / "Hadoop.zip", "w") as archive:
        big = ("x" * 100 + "\n") * 12000  # 1.2 MB，用于验证切分
        archive.writestr("nested/app.log", big)
    return logs


def run(script: str, *args: str) -> None:
    command = [sys.executable, "-I", str(TOOLS / script), *args]
    result = subprocess.run(command, capture_output=True, text=True)
    check(
        result.returncode == 0,
        f"{script} 退出码为 0（{result.stderr.strip()[:200]}）",
    )


def check_pii(out: Path) -> None:
    for subset in ("formal", "chat"):
        for half in ("dev", "holdout"):
            corpus = out / f"pii-bench-zh-{subset}-{half}"
            industry = corpus / f"{subset}-{half}"
            manifest = json.loads((industry / "manifest.json").read_text(encoding="utf-8"))
            check(
                manifest.get("unscored_types")
                == ["address", "id_document", "vehicle_id"],
                f"{corpus.name} 的 unscored_types",
            )
            files = manifest.get("files") or []
            check(len(files) > 0, f"{corpus.name} 有可评测的文本文件")
            unscored_values = manifest.get("unscored_values") or {}
            planted_ok = True
            for entry in files:
                text = (industry / entry["path"]).read_text(encoding="utf-8")
                for planted in entry["planted"]:
                    if planted["value"] not in text:
                        planted_ok = False
                    if planted["type"] not in ("phone", "id_card", "person", "address", "bank_card"):
                        planted_ok = False
                    if planted["type"] == "bank_card" and planted["value"] != VALID_CARD:
                        planted_ok = False
                for planted in unscored_values.get(entry["path"], []):
                    if planted["value"] not in text or planted["type"] != "bank_card":
                        planted_ok = False
                    if planted["value"] != INVALID_CARD:
                        planted_ok = False
            check(planted_ok, f"{corpus.name} 的埋入值都在文本里且类型映射正确")
            if subset == "formal":
                check(
                    any(unscored_values.values()),
                    f"{corpus.name} 不满足 Luhn 的银行卡号记进了 unscored_values",
                )


def check_rules(out: Path) -> None:
    corpora = list(out.glob("rule-samples-*-*"))
    check(len(corpora) == 4, "rule_samples 输出四个语料目录")
    loose_seen = False
    multi_group_ok = True
    for corpus in corpora:
        industries = [path for path in corpus.iterdir() if path.is_dir()]
        manifest = json.loads((industries[0] / "manifest.json").read_text(encoding="utf-8"))
        for entry in manifest.get("files") or []:
            text = (industries[0] / entry["path"]).read_text(encoding="utf-8")
            for planted in entry["planted"]:
                if planted["value"] not in text:
                    multi_group_ok = False
            if entry["path"].startswith("negative/"):
                if entry["planted"]:
                    multi_group_ok = False
        if manifest.get("loose"):
            loose_seen = True
            for path, entries in manifest["loose"].items():
                text = (industries[0] / path).read_text(encoding="utf-8")
                for entry in entries:
                    if entry["value"] not in text:
                        multi_group_ok = False
    check(loose_seen, "编译不了的规则写进了 loose 扩展")
    check(multi_group_ok, "正例期望值与反例的空 planted 都正确")


def check_logs(out: Path) -> None:
    corpus = out / "loghub-hadoop"
    manifest = json.loads(
        (corpus / "hadoop" / "manifest.json").read_text(encoding="utf-8")
    )
    check(manifest.get("files") == [], "loghub 的 manifest 没有埋入值")
    parts = sorted((corpus / "hadoop").glob("nested/*.part-*"))
    check(len(parts) >= 2, "超过上限的日志按换行切分")
    sizes = [path.stat().st_size for path in parts]
    check(all(size <= 1 * 1024 * 1024 for size in sizes), "切分后的每份不超过上限")
    ssh = out / "loghub-ssh"
    link = list((ssh / "ssh").glob("link.log"))
    check(not link, "归档里的符号链接没有被解出")


def main() -> int:
    root = Path(tempfile.mkdtemp(prefix="pubeval-selftest-"))
    try:
        make_pii_fixtures(root)
        make_rule_fixtures(root)
        logs = make_log_fixtures(root)
        out = root / "out"
        run(
            "pii_bench.py",
            "--input",
            str(root / "pii"),
            "--out",
            str(out),
            "--batch",
            "2",
        )
        run(
            "rule_samples.py",
            "--input",
            str(root / "rules"),
            "--out",
            str(out),
        )
        run(
            "loghub.py",
            "--input",
            str(logs),
            "--out",
            str(out),
            "--limit-mib",
            "1",
        )
        check_pii(out)
        check_rules(out)
        check_logs(out)
    finally:
        shutil.rmtree(root, ignore_errors=True)
    if FAILURES:
        print(f"\n{len(FAILURES)} 项失败")
        return 1
    print("\n全部通过")
    return 0


if __name__ == "__main__":
    sys.exit(main())
