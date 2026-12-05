"""manufacturing 各模块共用的小工具（只与本行业画像有关）。"""
from __future__ import annotations

import datetime as _dt

from fmtkit.common import TEST_MARKER_LINE as MARK  # noqa: F401
from fmtkit.manifest import planted as P  # noqa: F401


def dt(month: int, day: int, hour: int = 9, minute: int = 0, second: int = 0) -> _dt.datetime:
    return _dt.datetime(2026, month, day, hour, minute, second)


def walk(rng, start, n, lo, hi):
    """从 start 起按随机间隔（秒）产生 n 个递增时间点。"""
    t = start
    for _ in range(n):
        t = t + _dt.timedelta(seconds=rng.randrange(lo, hi))
        yield t


def cred_plants(art, where_prefix=""):
    """工具返回的 credentials：明文存储记 credential，其余记 password_hash（note 写明文与算法）。"""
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
