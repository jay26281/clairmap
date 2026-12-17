"""internet 各模块共用的小工具与跨文件引用的路径、口令（只与本行业画像有关）。"""
from __future__ import annotations

import datetime as _dt

from fmtkit.common import TEST_MARKER_LINE as MARK  # noqa: F401
from fmtkit.manifest import planted as P  # noqa: F401

# ---- 加密文件及其打开口令（口令另外埋在别的文件里，note 写“用于打开 <路径>”）
LEGAL_DOCX = "法务部/对象存储公开桶事件法律意见书（加密）.docx"
LEGAL_DOCX_PW = "Lh#Opinion-0819"
PAY_PDF = "法务部/汇岚支付通道服务协议2026（加密）.pdf"
PAY_PDF_PW = "HlPay#2026-xy"
P12_PATH = "证书/api-gateway/api.pengyu-tech.p12"
P12_PW = "ApiGw#P12-2026"
PFX_PATH = "证书/kefu/kefu-iis.pfx"
PFX_PW = "KfPfx#2025!"
JKS_PATH = "证书/legacy-admin/keystore.jks"
JKS_PW = "changeit"
KDBX_PATH = "SRE/口令库/SRE生产口令库.kdbx"
KDBX_PW = "PySre#Kdbx-2026"
ENC_ZIP = "归档/外包交付/知微客服坐席资料与账号（加密）.zip"
ENC_ZIP_PW = "Zw#Seat1101py"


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


def stored(art, prefix):
    """取工具返回的 credentials 里 field 以 prefix 开头的那条的 stored 值（文件里实际出现的形式）。"""
    for cr in art.meta.get("credentials", []):
        if cr["field"].startswith(prefix):
            return cr["stored"]
    raise KeyError(prefix)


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
