"""生成 ADR-0053 的离线虚构风险样本。仅依赖标准库和仓库自带 fmtkit。"""

import hashlib
import json
import random
import sys
from pathlib import Path

TESTDATA = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TESTDATA / "tools"))

from fmtkit.ids import id_card, mobile, strong_password
from fmtkit.ooxml.docx import make_docx
from fmtkit.ooxml.xlsx import make_xlsx

ROOT = TESTDATA / "risk-samples"
MARKER = "测试样本·虚拟数据"
RNG = random.Random("clairmap-d187-risk-v1")
FILES = {}
PROJECTS = {}


def write(group, stem, extension, content):
    filename = f"{stem}.{extension}"
    path = ROOT / group / filename
    path.parent.mkdir(parents=True, exist_ok=True)
    if isinstance(content, str):
        path.write_text(content, encoding="utf-8", newline="\n")
    else:
        path.write_bytes(content.data)
    key = f"{group}/{filename}"
    FILES[key] = {"path": key, "findings": []}
    PROJECTS.setdefault(group, []).append(key)
    return key


def expectation(path, group, subkind=None, evidence=None, minimum="low", *,
                absent=False, project=False, example_severity=None):
    entry = {
        "type": group,
        "present": not absent,
        "minimum_severity": example_severity or minimum,
        "anchor": "project" if project else None,
    }
    if subkind is not None:
        entry["subkind"] = subkind
    if evidence is not None:
        entry["key_evidence"] = evidence
    if example_severity is not None:
        entry["example_only"] = True
        entry["severity"] = example_severity
    FILES[path]["findings"].append(entry)


def text(group, stem, body, extension="txt"):
    return write(group, stem, extension, f"# {MARKER} {stem}\n{body}\n")


def structured(group, stem, record):
    return write(group, stem, "json", json.dumps({"note": f"{MARKER} {stem}", **record}, ensure_ascii=False, indent=2) + "\n")


def digest(label):
    return hashlib.sha256(f"clairmap synthetic {label}".encode()).hexdigest()[:32]


def main():
    for i in range(6):
        kind = "plaintext_credential"
        secret = strong_password(RNG, 18)
        path = structured(kind, f"positive-{i}", {"password": secret})
        expectation(path, kind, "password", secret, "high")
        path = text(kind, f"example-key-{i}", "aws_access_key_id = AKIAIOSFODNN7EXAMPLE")
        if i == 0:
            expectation(path, kind, "access_key_id", "AKIAIOSFODNN7EXAMPLE", example_severity="info")
        else:
            FILES[path]["supports"] = f"{kind}/example-key-0.txt"
        path = text(kind, f"negative-{i}", "列名：账号、口令、访问密钥。记录值单独存放。")
        expectation(path, kind, absent=True)

        kind = "password_reuse"
        secret = strong_password(RNG, 18)
        for side in ("a", "b"):
            path = structured(kind, f"positive-{i}-{side}", {"username": f"lantern-{i}-{side}", "password": secret})
            # 发现跨资料归并。主标注只登记一次，第二个文档仍记录同一发现的支持。
            if side == "a":
                expectation(path, kind, "cross_account", secret, "high")
            else:
                FILES[path]["supports"] = f"{kind}/positive-{i}-a.json"
        one_account = strong_password(RNG, 18)
        for side in ("a", "b"):
            path = structured(kind, f"negative-{i}-{side}", {
                "username": f"station-review-{i}@192.0.2.{40 + i}:5432",
                "password": one_account,
            })
            expectation(path, kind, absent=True)
        unbound = strong_password(RNG, 18)
        for side in ("a", "b"):
            path = structured(kind, f"suspected-{i}-{side}", {"password": unbound})
            if side == "a":
                expectation(path, kind, "suspected", unbound, "medium")
            else:
                FILES[path]["supports"] = f"{kind}/suspected-{i}-a.json"

        kind = "privileged_account_exposure"
        account = ["root", "administrator", "admin", "sysadmin", "superadmin", "sysdba"][i]
        path = structured(kind, f"positive-{i}", {"username": account})
        expectation(path, kind, "name_only", account)
        path = structured(kind, f"negative-{i}", {"username": f"reader-{i}"})
        expectation(path, kind, absent=True)

        kind = "default_or_weak_password"
        secret = strong_password(RNG, 14)
        path = structured(kind, f"positive-{i}", {"initial_password": secret})
        expectation(path, kind, "documented_default", secret, "high")
        path = structured(kind, f"negative-{i}", {"api_token": strong_password(RNG, 36)})
        expectation(path, kind, absent=True)

        kind = "bulk_pii_exposure"
        pii_rng = random.Random(f"clairmap-doc-pii-{i}")
        numbers = [mobile(pii_rng) for _ in range(10)]
        path = text(kind, f"positive-{i}", "\n".join(f"联系电话：{v}" for v in numbers))
        expectation(path, kind, "low", numbers)
        if i == 0:
            expectation(path, kind, "low", project=True)
        numbers = [mobile(pii_rng) for _ in range(9)]
        path = text(kind, f"negative-{i}", "\n".join(f"联系电话：{v}" for v in numbers)
                    + "\n手机：138****1035\n电话：010-55550000\n职能邮箱：support@lantern-archive.example.net")
        expectation(path, kind, absent=True)

        kind = "sensitive_hidden_content"
        if i < 4:
            secret = strong_password(RNG, 18)
            path = write(kind, f"positive-{i}", "xlsx", make_xlsx([
                {"name": "说明", "rows": [[MARKER, f"合成台账 {i}"]]},
                {"name": "归档", "state": "veryHidden", "rows": [["账号", "密码"], [f"operator-{i}", secret]]},
            ]))
            expectation(path, kind, "hidden_secret", secret)
        else:
            number = id_card(RNG)
            path = write(kind, f"positive-{i}", "docx", make_docx(blocks=[
                f"{MARKER} 合成修订 {i}", {"del": f"身份证号：{number}", "author": "虚构编辑"},
            ]))
            expectation(path, kind, "hidden_pii_sensitive", number)
        path = write(kind, f"negative-{i}", "xlsx", make_xlsx([
            {"name": "说明", "rows": [[MARKER, f"公开目录 {i}"]]},
            {"name": "归档", "state": "veryHidden", "rows": [["数量", "品类"], [i + 1, "样本袋"]]},
        ]))
        expectation(path, kind, absent=True)

        kind = "external_reference_honeytoken"
        host = f"external-fixture-{i}.invalid"
        target = f"https://{host}/no-network.dotx"
        path = write(kind, f"positive-{i}", "docx", make_docx(
            blocks=[f"{MARKER} 不访问样式 {i}"], attached_template=target,
        ))
        expectation(path, kind, "remote_template", target)
        path = text(kind, f"negative-{i}", f"仅登记字符串 https://text-only-{i}.invalid/path")
        expectation(path, kind, absent=True)

        kind = "password_hash_exposure"
        lm, nt = digest(f"lm-{i}"), digest(f"nt-{i}")
        path = text(kind, f"positive-{i}", f"reviewer-{i}:1001:{lm}:{nt}:::")
        expectation(path, kind, "pass_the_hash", lm, "high")
        expectation(path, kind, "pass_the_hash", nt, "high")
        path = text(kind, f"negative-{i}", f"reviewer-{i}:1001:{lm}:{nt}::")
        expectation(path, kind, absent=True)

        kind = "bulk_credential_exposure"
        secrets = [strong_password(RNG, 18) for _ in range(20)]
        body = {"entries": [{"username": f"operator-{j}", "password": value} for j, value in enumerate(secrets)]}
        path = structured(kind, f"positive-{i}", body)
        expectation(path, kind, "bulk", secrets, "high")
        body["entries"] = body["entries"][:4]
        path = structured(kind, f"negative-{i}", body)
        expectation(path, kind, absent=True)

    kind = "plaintext_credential"
    path = structured(kind, "example-password", {"password": "xxx"})
    expectation(path, kind, "password", "xxx", example_severity="medium")

    kind = "password_hash_exposure"
    example_md5 = "123456789abcdef0" * 2
    example_lm = "abcd" * 8
    example_nt = "a1b2" * 8
    path = text(kind, "example-md5", f"md5 password hash {example_md5}")
    expectation(path, kind, "fast_hash", example_md5, example_severity="low")
    # 标记行不含哈希格式名，避免上下文摘要规则误取同一条记录。
    path = write(kind, "example-ntlm", "txt",
                 f"# {MARKER}\nsample:1001:{example_lm}:{example_nt}:::\n")
    expectation(path, kind, "pass_the_hash", example_lm, example_severity="medium")
    expectation(path, kind, "pass_the_hash", example_nt, example_severity="medium")

    kind = "bulk_pii_exposure"
    for i in range(30):
        numbers = [mobile(RNG) for _ in range(4)]
        path = text("project-pii", f"fragment-{i:02}", "\n".join(f"联系电话：{v}" for v in numbers))
        expectation(path, kind, "low", absent=True, project=False)
        if i == 0:
            expectation(path, kind, "low", None, project=True)

    manifest = {
        "version": 1,
        "marker": MARKER,
        "projects": [{"id": group, "type": "bulk_pii_exposure" if group == "project-pii" else group, "files": files}
                     for group, files in sorted(PROJECTS.items())],
        "files": [FILES[key] for key in sorted(FILES)],
    }
    (ROOT / "manifest.json").write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
