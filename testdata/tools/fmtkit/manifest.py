"""manifest.json 构建（格式见 testdata/README.md"manifest.json 格式"一节）。

    import random
    from fmtkit import ids
    from fmtkit.manifest import Manifest, planted

    m = Manifest("finance-bank", uscc=ids.uscc(random.Random("finance-bank/uscc")))
    m.add("office/交接文档.docx", artifact, format="docx",
          scenario="核心系统运维外包交接文档，含账号口令表",
          features=["comment", "doc_properties"],
          planted=[planted("credential", "Lc#Core2026", "第 2 节表格第 3 行", "与 vpn/x.ovpn 中的口令相同")],
          risks=["plaintext_credential", "password_reuse"])
    m.gaps_from_matrix()                   # 把支持矩阵中"不支持"的格式登记到 gaps（附原因）
    m.write(corpus_dir)                    # 写 manifest.json

- add() 传入 content（bytes 或 Artifact）时把文件写到 <root>/<path>；content=None 表示文件已由调用方写好。
- appendix_b 按 format 自动填写（附录 B 类别原名）；加密文件可传 appendix_b="只识别不解析"。
- 图片 / 含图片的文档：ocr_text 默认取 Artifact.meta["ocr_lines"]（images 模块返回的实际绘制文字）。
- 文件扩展名故意与真实格式不符时：format 写**真实格式**，features 带 extension_mismatch。
"""
from __future__ import annotations

import json
from pathlib import Path
from typing import Iterable, List, Optional, Union

from . import appendix_b as AB
from .common import Artifact
from .conventions import CONV, EXTERNAL_FEATURES, PII_TYPES, organization

# ---------------------------------------------------------------- 旧写法兼容（对齐前的大写代码）

_OLD_ENTITY = {"PERSON": "person", "ORG": "organization", "ACCOUNT": "account", "PASSWORD": "credential",
               "HOST": "host", "IP": "ip", "CIDR": "cidr", "DOMAIN": "domain", "URL": "url", "EMAIL": "email",
               "PHONE": "phone", "ID_NUMBER": "id_card", "BANK_CARD": "bank_card", "KEY": "access_key",
               "CERT": "certificate", "SYSTEM": "business_system", "DATABASE": "connection_string",
               "FILE_PATH": "url", "PROJECT": "business_system", "DOCUMENT": "business_system"}
_OLD_TYPE = {"PASSWORD": "credential", "PASSWORD_REUSE": "credential", "WEAK_PASSWORD": "credential",
             "ENCRYPTED_PASSWORD": "password_hash", "PRIVATE_KEY": "private_key", "API_TOKEN": "access_key",
             "CONNECTION_STRING": "connection_string", "SNMP_COMMUNITY": "credential", "VPN_CONFIG": "credential",
             "INTERNAL_TOPOLOGY": "ip", "PERSONAL_INFO": "person", "ID_NUMBER": "id_card", "PHONE": "phone",
             "BANK_CARD": "bank_card", "HIDDEN_CONTENT": "credential", "EXTERNAL_LINK": "url",
             "HONEYTOKEN": "url", "CERTIFICATE_INFO": "certificate", "SSH_TRUST": "host",
             "CONFIDENTIAL_DOC": "business_system", "MACRO_RISK": "url"}
_OLD_FEATURE = {"COMMENT": ["comment"], "REVISION": ["revision"], "HIDDEN_TEXT": ["hidden_text"],
                "HIDDEN_SHEET": ["hidden_sheet"], "HIDDEN_ROWCOL": ["hidden_row", "hidden_column"],
                "HIDDEN_SLIDE": ["hidden_slide"], "SPEAKER_NOTES": ["speaker_notes"],
                "DOC_PROPERTIES": ["doc_properties"], "CUSTOM_PROPERTIES": ["doc_properties"],
                "MACRO": ["macro_flag"], "MERGED_CELLS": ["merged_cells"], "EMBEDDED_IMAGE": [],
                "SCANNED_PAGE": ["image_only_pdf"], "LINK_ACTION": ["pdf_uri_action"], "UNC_PATH": ["unc_path"],
                "HONEYTOKEN": ["external_image"], "ENCRYPTED": ["password_required"],
                "NESTED_ARCHIVE": ["nested_archive"], "GBK_FILENAME": ["gbk_filename"],
                "ENCODING_GBK": ["non_utf8_encoding"], "ENCODING_UTF16": ["non_utf8_encoding"],
                "EXTENSION_MISMATCH": ["extension_mismatch"], "LARGE_TABLE": ["large_table"],
                "ATTACHMENT": ["attachment"]}
_OLD_RISK = {"PASSWORD": "plaintext_credential", "PASSWORD_REUSE": "password_reuse",
             "WEAK_PASSWORD": "default_or_weak_password", "PRIVATE_KEY": "plaintext_credential",
             "API_TOKEN": "plaintext_credential", "CONNECTION_STRING": "plaintext_credential",
             "SNMP_COMMUNITY": "plaintext_credential", "VPN_CONFIG": "plaintext_credential",
             "PERSONAL_INFO": "bulk_pii_exposure", "ID_NUMBER": "bulk_pii_exposure", "PHONE": "bulk_pii_exposure",
             "BANK_CARD": "bulk_pii_exposure", "HIDDEN_CONTENT": "sensitive_hidden_content",
             "EXTERNAL_LINK": "external_reference_honeytoken", "HONEYTOKEN": "external_reference_honeytoken"}


def _uniq(xs) -> list:
    out = []
    for x in xs:
        if x not in out:
            out.append(x)
    return out


def planted(type: str, value: str, where: Optional[str] = None, note: Optional[str] = None, *,
            location: Optional[str] = None, entity: Optional[str] = None, verify: Optional[bool] = None,
            attributes: Optional[dict] = None, fictional_grade: Optional[str] = None,
            normalized: Optional[str] = None, parts: Optional[Iterable[str]] = None) -> dict:
    """一条埋设值记录：{"type", "value", "where", "note", "attributes", "fictional_grade", "normalized", "parts"}。

    type   实体类型（62 个，见 conventions.ALL_ENTITY_TYPES 与 docs/specs/ontology.md 2.2）
    value  与文件中出现的文本完全一致（图片中的值写原文，必须是 ocr_text 某一行的子串）
    where  在文件中的位置（"第 2 节表格第 3 行"、"Sheet2!B3（隐藏表）"、"批注"、"附件 a.zip 内 b.txt"）
    note   关联说明（"与 vpn/x.ovpn 中的口令相同"）

    以下四个是可选字段，只在给出时写入 manifest：
    attributes       轻量键值（值为字符串、数字或布尔），如 {"credential_kind": "app_secret", "platform": "android"}
    fictional_grade  声明来源级别（A / B / C / N，见 testdata/README.md 第 4 条）；由检查器计算、只作记录，
                     写了就必须与 validate 算出的一致，不一致算错误，不能虚报
    normalized       期望规范值，如 value 是 "wx3a1b2c4d5e6f7081" 时写 "wechat:wx3a1b2c4d5e6f7081"；
                     validate 对规范值做命名空间与格式检查（没有就对 value 检查）
    parts            复合值的各段原文（如表格里分在两个单元格的主机与端口）；validate 核对每一段都在文件文本里，
                     此时不再要求 value 本身原样出现

    location / entity / verify 是对齐前的旧参数：location 等同 where；entity 覆盖 type；verify 已废弃
    （图片中的值现在一律对照 ocr_text 核验）。
    """
    t = type
    if entity:
        t = _OLD_ENTITY.get(entity, entity)
    elif t in _OLD_TYPE:
        t = _OLD_TYPE[t]
    d = {"type": t, "value": value, "where": where or location or ""}
    if note:
        d["note"] = note
    # 原样写入，类型错误留给 validate 报出（不在这里静默纠正）
    if attributes is not None:
        d["attributes"] = attributes
    if fictional_grade is not None:
        d["fictional_grade"] = fictional_grade
    if normalized is not None:
        d["normalized"] = normalized
    if parts is not None:
        d["parts"] = parts if isinstance(parts, (list, str)) else list(parts)
    return d


# 有"键路径"的结构化配置（ir.md §10：每个叶子键一个 key_value 块）
_KEYPATH_FORMATS = frozenset({"json", "yaml", "toml", "ini", "properties", "env"})


class Manifest:
    def __init__(self, industry: str, *, uscc: Optional[str] = None, generator: Optional[str] = None,
                 root: Union[str, Path, None] = None):
        if industry not in CONV["industries"]:
            raise ValueError("industry=%r 不是约定的行业目录名：%s" % (industry, sorted(CONV["industries"])))
        if uscc is None:
            import random
            from . import ids
            uscc = ids.uscc(random.Random("%s/uscc" % industry))
        self.industry = industry
        self.root = Path(root) if root else None
        self.doc = {"industry": industry, "organization": organization(industry, uscc),
                    "generator": generator or CONV["generator_pattern"].format(industry=industry),
                    "files": [], "gaps": []}

    @property
    def files(self) -> List[dict]:
        return self.doc["files"]

    def add(self, rel_path: str, content: Union[bytes, Artifact, None], *, format: str, scenario: str,
            features: Iterable[str] = (), planted: Iterable[dict] = (), risks: Iterable[str] = (),
            ocr_text: Optional[Iterable[str]] = None, appendix_b: Optional[str] = None,
            root: Union[str, Path, None] = None, check: bool = False,
            password: Optional[str] = None) -> dict:
        """登记一个文件（content 不为 None 时同时写到 root/rel_path）。

        check=True 时先用 validate 同一套独立抽取器（fmtkit.extract）核对每个 planted 值确实出现在文件里
        （图片对照 ocr_text；加密文件用 password 解开），不满足就抛 ValueError 且不写文件。
        password 只用于这次核对，不写进 manifest——口令必须作为 credential 埋设在另一个文件里。
        """
        rel_path = rel_path.replace("\\", "/")
        root = Path(root) if root else self.root
        planted = list(planted)
        if check and content is not None:
            self._check(rel_path, content, planted, ocr_text, password)
        if content is not None:
            if root is None:
                raise ValueError("写文件需要 root（Manifest(root=...) 或 add(root=...)）")
            p = root / rel_path
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(content.data if isinstance(content, Artifact) else content)
        fmt = AB.canonical(format)
        feats: list = []
        for f in features:
            if f == "CREDENTIAL_STORE" and AB.canonical(format) in _KEYPATH_FORMATS:
                feats.append("key_path_config")          # 旧代码：配置文件里的凭据键 → 配置键路径含敏感键
                continue
            feats.extend(_OLD_FEATURE.get(f, [f] if f == f.lower() else []))
        rs: list = []
        planted = list(planted)
        old_pii = False
        for r in risks:
            m = _OLD_RISK.get(r, r if r == r.lower() else None)
            if m == "bulk_pii_exposure" and r != r.lower():
                old_pii = True
                continue
            if r == "EXTERNAL_LINK" and not (set(feats) & EXTERNAL_FEATURES):
                continue   # 旧代码 EXTERNAL_LINK 曾泛用于任何链接文本；没有外链类结构时不算外链 / 蜜标
            if m:
                rs.append(m)
        if old_pii:
            # 旧代码 PHONE / ID_NUMBER / BANK_CARD / PERSONAL_INFO：只有大表（且埋设 ≥ 3 个个人信息值）或埋设 ≥ 10 个
            # 个人信息值时才算"大量"；否则不贴风险（risks 可以为空，validate 按文件内容核对 bulk_pii_exposure）
            npii = sum(1 for p in planted if isinstance(p, dict) and p.get("type") in PII_TYPES)
            if ("large_table" in feats and npii >= 3) or npii >= 10:
                rs.append("bulk_pii_exposure")
        if ocr_text is None and isinstance(content, Artifact) and content.meta.get("ocr_lines"):
            ocr_text = content.meta["ocr_lines"]
        e = {"path": rel_path,
             "appendix_b": appendix_b or AB.category_of_format(fmt) or "",
             "format": fmt, "scenario": scenario, "features": _uniq(feats),
             "planted": list(planted), "risks": _uniq(rs)}
        if ocr_text:
            e["ocr_text"] = [str(x) for x in ocr_text]
        self.doc["files"].append(e)
        return e

    @staticmethod
    def _check(rel_path, content, planted, ocr_text, password) -> None:
        from . import extract as X
        data = content.data if isinstance(content, Artifact) else content
        if ocr_text is None and isinstance(content, Artifact):
            ocr_text = content.meta.get("ocr_lines")
        ex = X.extract(data, rel_path, password)
        corpus = ex.corpus()
        ocr = X.normalize("\n".join(ocr_text or []))
        # 复合值（parts）核对每一段原文，其余核对 value 本身
        miss = [t for p in planted if isinstance(p, dict)
                for t in (p.get("parts") or [p.get("value", "")])
                if not (X.contains(corpus, t) or X.contains(ocr, t))]
        if miss:
            raise ValueError("%s：这些埋设值在文件可抽取文本 / ocr_text 中找不到：%s" % (rel_path, miss))

    def mark_password_reuse(self) -> List[str]:
        """给"埋设的口令也作为埋设值出现在其他文件中"的文件补上 password_reuse，返回被补的路径。

        规则与 validate 的跨文件口令复用检查一致：本文件 planted 中 type=credential 的值，
        只要在别的文件的 planted 里出现（任意类型），就是口令复用；显式标注同一台主机的文件除外。
        """
        where: dict = {}
        for e in self.doc["files"]:
            for p in e["planted"]:
                if isinstance(p, dict) and isinstance(p.get("value"), str) and p["value"]:
                    where.setdefault(p["value"], set()).add(e["path"])
        changed = []
        for e in self.doc["files"]:
            if e.get("password_reuse_exempt"):
                continue
            if "password_reuse" in e["risks"]:
                continue
            for p in e["planted"]:
                if (isinstance(p, dict) and p.get("type") == "credential"
                        and where.get(p.get("value"), set()) - {e["path"]}):
                    e["risks"].append("password_reuse")
                    changed.append(e["path"])
                    break
        return changed

    def gap(self, format: str, reason: str) -> None:
        if not any(g["format"] == format for g in self.doc["gaps"]):
            self.doc["gaps"].append({"format": format, "reason": reason})

    def gaps_from_matrix(self) -> None:
        """把支持矩阵中"不支持"的每个格式登记为 gaps（原因取矩阵说明）。"""
        for it in AB.unsupported_items():
            for f in it.formats:
                self.gap(f, it.notes or "fmtkit 不支持")

    def to_json(self) -> str:
        return json.dumps(self.doc, ensure_ascii=False, indent=2) + "\n"

    def write(self, root: Union[str, Path, None] = None) -> Path:
        root = Path(root) if root else self.root
        if root is None:
            raise ValueError("write() 需要 root")
        root.mkdir(parents=True, exist_ok=True)
        p = root / CONV["manifest_name"]
        p.write_text(self.to_json(), encoding="utf-8")
        return p


class ManifestBuilder(Manifest):
    """对齐前的接口：ManifestBuilder(root, industry) + add(..., title=, notes=, password=...)。

    title → scenario；extension_mismatch=True 加特征 extension_mismatch，real_format 给出时 format 取真实格式；
    password / notes 不再写入 manifest（加密文件的口令须作为 credential 埋设在语料的某个文件中）。
    """

    def __init__(self, root: Union[str, Path], industry: str, description: str = "", extra: Optional[dict] = None,
                 uscc: Optional[str] = None, generator: Optional[str] = None):
        super().__init__(industry, uscc=uscc, generator=generator, root=root)
        self.root.mkdir(parents=True, exist_ok=True)
        self.passwords: dict = {}

    def add(self, rel_path, content, *, format: str, title: Optional[str] = None, scenario: Optional[str] = None,
            features: Iterable[str] = (), risks: Iterable[str] = (), planted: Iterable[dict] = (),
            ocr_text=None, extension_mismatch: bool = False, real_format: Optional[str] = None,
            password: Optional[str] = None, notes: Optional[str] = None, appendix_b: Optional[str] = None,
            **_ignored) -> dict:
        features = list(features)
        if extension_mismatch and "extension_mismatch" not in features:
            features.append("extension_mismatch")
        if real_format:
            format = real_format
        if password is not None:
            self.passwords[rel_path] = password
        return super().add(rel_path, content, format=format, scenario=scenario or title or "",
                           features=features, planted=planted, risks=risks, ocr_text=ocr_text,
                           appendix_b=appendix_b)

    def write(self, root=None) -> Path:
        return super().write(root or self.root)


__all__ = ["Manifest", "ManifestBuilder", "planted"]
