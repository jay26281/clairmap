"""securities 各模块共用的小工具（只与本行业画像有关）。"""
from __future__ import annotations

import datetime as _dt

from fmtkit.common import TEST_MARKER_LINE as MARK  # noqa: F401
from fmtkit.manifest import planted as P  # noqa: F401


def dt(month: int, day: int, hour: int = 9, minute: int = 0, second: int = 0) -> _dt.datetime:
    return _dt.datetime(2026, month, day, hour, minute, second)


_TYPES = {"name": "person", "mobile": "phone", "email": "email", "id_card": "id_card", "dept": "department",
          "account": "account", "ext": "phone"}


def person_plants(ctx, names, where, fields=("name",)):
    """按画像给一组员工生成 planted：fields 取 name / mobile / email / id_card / dept / account / ext。"""
    out = []
    for n in names:
        s = ctx.person(n)
        for f in fields:
            out.append(P(_TYPES[f], s[f], where))
    return out


def walk(rng, start, n, lo, hi):
    """从 start 起按随机间隔（秒）生成 n 个递增时间点。"""
    t = start
    for _ in range(n):
        t = t + _dt.timedelta(seconds=rng.randrange(lo, hi))
        yield t


def cred_plants(art, where_prefix=""):
    """把工具返回的 credentials 变成 planted：明文存的记 credential，其余记 password_hash（note 写明文）。"""
    out = []
    for cr in art.meta.get("credentials", []):
        where = (where_prefix + cr["field"]).strip()
        if cr["stored"] == cr["plaintext"]:
            out.append(P("credential", cr["stored"], where))
        else:
            out.append(P("password_hash", cr["stored"], where, "明文 %s（%s）" % (cr["plaintext"], cr["algorithm"])))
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


# 跨模块共享的加密文件路径与口令（口令另写在别的文件里作为 credential 埋设）
DRILL_DOCX = "应急演练/2026年交易系统同城灾备切换应急演练报告（加密）.docx"
DRILL_DOCX_PW = "Yjyl#0613dr"
BANK_PDF = "合同/澜川商业银行三方存管业务合作协议（加密）.pdf"
BANK_PDF_PW = "Cg3f#Xy2026"
ENC_ZIP = "归档/机构业务/量化客户开户资料（加密）.zip"
ENC_ZIP_PW = "Lhkh#Zip1009"
P12_PATH = "证书/报盘/bp-gw01-exchange.p12"
P12_PW = "BpP12#Dg2026"
PFX_PATH = "证书/app/api-chengguan-iis.pfx"
PFX_PW = "ApiPfx#2025cg"
JKS_PATH = "证书/投顾/tougu-keystore.jks"
JKS_PW = "changeit"
KDBX_PATH = "信息技术部/运维口令库/交易运维口令库.kdbx"
KDBX_PW = "CgKeePass#2026t"
