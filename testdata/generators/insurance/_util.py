"""insurance 各模块共用的小工具（只与本行业画像有关）。"""
from __future__ import annotations

import datetime as _dt

from fmtkit.common import TEST_MARKER_LINE as MARK  # noqa: F401
from fmtkit.manifest import planted as P  # noqa: F401


def dt(month: int, day: int, hour: int = 9, minute: int = 0, second: int = 0) -> _dt.datetime:
    return _dt.datetime(2026, month, day, hour, minute, second)


def person_plants(ctx, names, where, fields=("name",)):
    """按画像给一组员工生成 planted：fields 取 name / mobile / email / id_card / dept / account。"""
    out = []
    for n in names:
        s = ctx.person(n)
        for f in fields:
            t = {"name": "person", "mobile": "phone", "email": "email", "id_card": "id_card", "dept": "department",
                 "account": "account"}[f]
            out.append(P(t, s[f], where))
    return out


def cred_plants(art, where_prefix=""):
    """把工具返回的凭据写成 planted，FortiOS 可逆 ENC 记 credential。"""
    out = []
    for cr in art.meta.get("credentials", []):
        where = (where_prefix + cr["field"]).strip()
        if cr["stored"] == cr["plaintext"]:
            out.append(P("credential", cr["stored"], where))
        else:
            note = "明文 %s（%s）" % (cr["plaintext"], cr["algorithm"])
            if cr.get("storage") == "obfuscated":
                out.append(P("credential", cr["stored"], where, note, attributes={"storage": "obfuscated"}))
            else:
                out.append(P("password_hash", cr["stored"], where, note))
        if cr.get("account") and cr["account"] not in ("enable", "super"):
            out.append(P("account", cr["account"], where))
    seen, uniq = set(), []
    for p in out:
        k = (p["type"], p["value"])
        if k not in seen:
            seen.add(k)
            uniq.append(p)
    return uniq


def stored(art, prefix):
    for cr in art.meta.get("credentials", []):
        if cr["field"].startswith(prefix):
            return cr["stored"]
    raise KeyError(prefix)


# 跨模块引用的加密文件与口令（口令以 credential 埋设在另一个文件里，note 写“用于打开 <路径>”）
SOLV_DOCX = "精算部/2026年第三季度偿付能力报告编报计划（加密）.docx"
SOLV_DOCX_PW = "Solv#2026Q3!"
CONTRACT_PDF = "合同/核心系统外包开发合同（云帆信科2026）（加密）.pdf"
CONTRACT_PDF_PW = "YfHt#2026-core"

# ops 生成、其他模块引用的密钥库与口令库（口令同样要在别的文件里以“用于打开 <路径>”埋设）
P12_PATH = "证书/med-gw/med-gw.hengyue-life.p12"
P12_PW = "MedGw#P12-2026"
PFX_PATH = "证书/core-portal/core-portal-iis.pfx"
PFX_PW = "CorePfx#2025"
JKS_PATH = "证书/reins/keystore.jks"
JKS_PW = "changeit"
KDBX_PATH = "信息技术部/运维口令库/信息技术部运维口令库.kdbx"
KDBX_PW = "HyKeePass#2026r"
