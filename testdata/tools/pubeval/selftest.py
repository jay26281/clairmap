#!/usr/bin/env python3
"""pubeval 转换脚本的最小自测：用合成的小样本跑五个转换器并核对输出。

用法（不需要外部数据，几秒完成）：

    python3 -I selftest.py

检查项：
- openpii_zh：两个语料目录、dev/holdout 的固定分组、字符下标的区间核对、大陆写法的手机号与 ASCII 本地部分的邮箱计分，
  不是大陆写法的手机号、字母的证件号、不满足 Luhn 的银行卡号、非 ASCII 本地部分的邮箱进 `unscored_values`，
  没映射的标签不埋，区间与原文不一致时退出码非零且错误里不带值。
- creddata：两个语料目录、按仓库分组、T 行的值按区间取、`planted[].label`、多行私钥只埋头行、
  `labeled_lines` 的 T / F / X 与“同一行既有 T 又有 F 时按 T”、没有区间与未映射类别的 T 行没有埋入值但进 `true`、
  超过大小上限的文件不收。
- pii_bench：四个语料目录、dev/holdout 的固定分组、manifest 的埋入值与文本一致、unscored_types 含 address/id_document/vehicle_id、
  不满足 Luhn 的银行卡号进 `unscored_values` 而满足的在 `planted[]`。
- rule_samples：四个语料目录、正例的捕获组期望值、多组规则取最后一个非空组、编译不了的规则进 `loose`、反例文件 planted 为空。
- loghub：普通文件与按换行切分的多份文件、manifest 的 files 为空、符号链接成员被跳过。
"""

from __future__ import annotations

import csv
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
from typing import Tuple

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


def repo_names_for_both_halves(prefix: str) -> Tuple[str, str]:
    """找一对固定分组不同的仓库名：前者 dev，后者 holdout。"""
    dev = holdout = None
    index = 0
    while dev is None or holdout is None:
        candidate = f"{prefix}{index:02d}"
        if split_of(candidate) == "dev" and dev is None:
            dev = candidate
        if split_of(candidate) == "holdout" and holdout is None:
            holdout = candidate
        index += 1
    return dev, holdout


def make_openpii_fixtures(root: Path) -> Path:
    """`zh.jsonl`：每条样本同时有计分与不计分的标注；区间是字符下标（文本里有汉字与 emoji）。"""
    out = root / "openpii"
    out.mkdir()
    rows = []

    def row(uid: int, text: str, masks: list) -> dict:
        privacy_mask = []
        for label, value in masks:
            start = text.index(value)
            privacy_mask.append({"label": label, "start": start, "end": start + len(value), "value": value})
        rows.append({"uid": uid, "source_text": text, "privacy_mask": privacy_mask})

    def uids(count: int) -> list:
        found = []
        index = 0
        while len(found) < count:
            if split_of(str(1000 + index)) == ("dev" if len(found) % 2 == 0 else "holdout"):
                found.append(1000 + index)
            index += 1
        check({split_of(str(uid)) for uid in found} == {"dev", "holdout"}, "openpii 的合成 uid 覆盖 dev 与 holdout")
        return found

    for uid in uids(4):
        text = (
            "😀联系人张三，手机13800001234，座机 010-62345678，国外写法 415.555.0100 与 (010) 62345678，"
            "邮箱 zhang.san@example.com 与 王五@example.com，卡号 4111 1111 1111 1111 与 4111111111111112，"
            "证件号 11010519491231002X 与 ABC1234567，地址北京市朝阳区，日期2026年12月8日，"
            "网址 https://example.com/a"
        )
        row(
            uid,
            text,
            [
                ("GIVENNAME", "张三"),
                ("TELEPHONENUM", "13800001234"),
                ("TELEPHONENUM", "010-62345678"),
                ("TELEPHONENUM", "415.555.0100"),
                ("TELEPHONENUM", "(010) 62345678"),
                ("EMAIL", "zhang.san@example.com"),
                ("EMAIL", "王五@example.com"),
                ("CREDITCARDNUMBER", "4111 1111 1111 1111"),
                ("CREDITCARDNUMBER", "4111111111111112"),
                ("IDCARDNUM", "11010519491231002X"),
                ("IDCARDNUM", "ABC1234567"),
                ("CITY", "北京市朝阳区"),
                ("DATE", "2026年12月8日"),
                ("URL", "https://example.com/a"),
            ],
        )
    (out / "zh.jsonl").write_text(
        "".join(json.dumps(sample, ensure_ascii=False) + "\n" for sample in rows), encoding="utf-8"
    )
    return out


def make_creddata_fixtures(root: Path) -> Path:
    """一个 dev 仓库、一个 holdout 仓库：T 行带区间、F 行、X 行、多行私钥、没有区间的 T 行、未映射类别、超限的文件、
    标注都不完整的文件（不收，也不复制）。"""
    creddata = root / "creddata"
    dev_repo, holdout_repo = repo_names_for_both_halves("fixture")
    (creddata / "meta").mkdir(parents=True)
    header = ["Id", "RepoName", "FileID", "FilePath", "LineStart", "LineEnd", "GroundTruth", "ValueStart", "ValueEnd", "Category"]

    def write_repo(repo: str, big: bool) -> None:
        source = creddata / "data" / repo / "src"
        source.mkdir(parents=True)
        (source / "LICENSE.txt").write_text("license placeholder\n", encoding="utf-8")
        # 第 1 行：口令；第 2 行：占位符（F）；第 3 行：测试值（X）；第 4–6 行：PEM 私钥；第 7 行：盐；
        # 第 8 行：同一行有口令（T）与占位符（F）。
        lines = [
            'password = "Fixt-Pass-1234"',
            "password = <YOUR_PASSWORD>",
            'token = "test-token-value"',
            "key = '-----BEGIN PRIVATE KEY-----",
            "MIIBVAIBADANBgkqhkiG9w0BAQEFAASCAT4wggE6AgEAAkEA",
            "-----END PRIVATE KEY-----'",
            'salt = "abcdef0123456789"',
            'pwd = "Fixt-Pass-5678"; placeholder = "xxxxxxxx"',
        ]
        (source / "aaaa1111.py").write_text("\n".join(lines) + "\n", encoding="utf-8")
        # 只有行号不完整的标注：既没有埋入值也没有按行标注，不收。
        (source / "cccc3333.py").write_text("nothing labeled here\n", encoding="utf-8")
        if big:
            (source / "bbbb2222.txt").write_text(("x" * 100 + "\n") * 12000, encoding="utf-8")
        rows = [
            [1, repo, "aaaa1111", "src/aaaa1111.py", 1, 1, "T", "12", "26", "Password"],
            [2, repo, "aaaa1111", "src/aaaa1111.py", 2, 2, "F", "", "", "Password"],
            [3, repo, "aaaa1111", "src/aaaa1111.py", 3, 3, "X", "9", "25", "Token"],
            [4, repo, "aaaa1111", "src/aaaa1111.py", 4, 6, "T", "7", "34", "PEM Private Key"],
            [5, repo, "aaaa1111", "src/aaaa1111.py", 7, 7, "T", "", "", "Salt"],
            [6, repo, "aaaa1111", "src/aaaa1111.py", 8, 8, "T", "7", "21", "Password"],
            [7, repo, "aaaa1111", "src/aaaa1111.py", 8, 8, "F", "38", "46", "Password"],
            [9, repo, "cccc3333", "src/cccc3333.py", 5, 2, "T", "0", "5", "Password"],
        ]
        if big:
            rows.append([8, repo, "bbbb2222", "src/bbbb2222.txt", 3, 3, "T", "0", "5", "Key"])
        with (creddata / "meta" / f"{repo}.csv").open("w", newline="", encoding="utf-8") as handle:
            writer = csv.writer(handle)
            writer.writerow(header)
            writer.writerows(rows)

    write_repo(dev_repo, big=False)
    write_repo(holdout_repo, big=True)
    return creddata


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


def check_openpii(out: Path) -> None:
    expected_planted = {
        ("phone", "13800001234"),
        ("phone", "010-62345678"),
        ("email", "zhang.san@example.com"),
        ("bank_card", "4111 1111 1111 1111"),
        ("id_card", "11010519491231002X"),
        ("url", "https://example.com/a"),
    }
    expected_unscored = {
        ("phone", "415.555.0100"),
        ("phone", "(010) 62345678"),
        ("email", "王五@example.com"),
        ("bank_card", "4111111111111112"),
        ("id_card", "ABC1234567"),
    }
    for half in ("dev", "holdout"):
        corpus = out / f"openpii-zh-{half}"
        industry = corpus / half
        check(industry.is_dir(), f"openpii-zh-{half} 语料目录存在")
        manifest = json.loads((industry / "manifest.json").read_text(encoding="utf-8"))
        check(
            {"person", "address"} <= set(manifest.get("unscored_types") or []),
            f"{corpus.name} 的 unscored_types 含 person 与 address",
        )
        check(len(manifest["files"]) == 1, f"{corpus.name} 同一组的两个样本拼成一个文件")
        planted = {(entry["type"], entry["value"]) for entry in manifest["files"][0]["planted"]}
        unscored = manifest.get("unscored_values") or {}
        check(
            planted == expected_planted,
            f"{corpus.name} 只有大陆写法、ASCII 本地部分、Luhn 的值计分",
        )
        check(
            {(entry["type"], entry["value"]) for entries in unscored.values() for entry in entries}
            == expected_unscored,
            f"{corpus.name} 不合格式的值记进了 unscored_values",
        )


def check_creddata(out: Path) -> None:
    dev_repo, holdout_repo = repo_names_for_both_halves("fixture")
    for half, repo in (("dev", dev_repo), ("holdout", holdout_repo)):
        corpus = out / f"creddata-{half}"
        industry = corpus / half
        check(industry.is_dir(), f"creddata-{half} 语料目录存在")
        manifest = json.loads((industry / "manifest.json").read_text(encoding="utf-8"))
        files = {entry["path"]: entry for entry in manifest["files"]}
        check(f"{repo}/aaaa1111.py" in files, f"creddata-{half} 收了有标注的文件")
        text = (industry / f"{repo}/aaaa1111.py").read_text(encoding="utf-8")
        check('password = "Fixt-Pass-1234"' in text, f"creddata-{half} 的文件内容原样复制")
        planted = files[f"{repo}/aaaa1111.py"]["planted"]
        check(
            [(entry["type"], entry["label"]) for entry in planted]
            == [("credential", "Password"), ("private_key", "PEM Private Key"), ("credential", "Password")],
            f"creddata-{half} 的埋入值按区间取、带类别",
        )
        check(
            [entry["value"] for entry in planted]
            == ["Fixt-Pass-1234", "-----BEGIN PRIVATE KEY-----", "Fixt-Pass-5678"],
            f"creddata-{half} 多行私钥只埋头行",
        )
        labeled = manifest["labeled_lines"][f"{repo}/aaaa1111.py"]
        check(labeled["true"] == [1, 4, 5, 6, 7, 8], f"creddata-{half} 的 T 行（含没有区间与未映射类别的）进 true")
        check(labeled["false"] == [2], f"creddata-{half} 的 F 行进 false，同一行有 T 时按 T")
        check(labeled["unknown"] == [3], f"creddata-{half} 的 X 行进 unknown")
        check(f"{repo}/bbbb2222.txt" not in files, f"creddata-{half} 超过大小上限的文件不收")
        check(
            f"{repo}/cccc3333.py" not in files and not (industry / repo / "cccc3333.py").exists(),
            f"creddata-{half} 标注都不完整的文件不收、也不复制",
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
        openpii = make_openpii_fixtures(root)
        creddata = make_creddata_fixtures(root)
        out = root / "out"
        run(
            "openpii_zh.py",
            "--input",
            str(openpii),
            "--out",
            str(out),
            "--batch",
            "2",
        )
        # 区间与原文不一致的标注：退出码非零，错误里不带值。
        broken = root / "broken"
        broken.mkdir()
        text = "邮箱 someone@example.com"
        (broken / "zh.jsonl").write_text(
            json.dumps(
                {
                    "uid": 7,
                    "source_text": text,
                    "privacy_mask": [{"label": "EMAIL", "start": 0, "end": 6, "value": "someone@example.com"}],
                },
                ensure_ascii=False,
            )
            + "\n",
            encoding="utf-8",
        )
        result = subprocess.run(
            [
                sys.executable,
                "-I",
                str(TOOLS / "openpii_zh.py"),
                "--input",
                str(broken),
                "--out",
                str(root / "broken-out"),
            ],
            capture_output=True,
            text=True,
        )
        check(result.returncode != 0, "openpii_zh 遇到区间与原文不一致的标注时失败")
        check("someone@example.com" not in result.stderr, "openpii_zh 的错误信息里没有标注的值")
        run(
            "creddata.py",
            "--input",
            str(creddata),
            "--out",
            str(out),
            "--max-mib",
            "1",
        )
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
        check_openpii(out)
        check_creddata(out)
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
