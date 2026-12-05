"""telecom 各模块共用的小工具（只与本行业画像有关）。"""
from __future__ import annotations

import datetime as _dt

from fmtkit.common import TEST_MARKER_LINE as MARK  # noqa: F401
from fmtkit.manifest import planted as P  # noqa: F401


def dt(month: int, day: int, hour: int = 9, minute: int = 0, second: int = 0) -> _dt.datetime:
    return _dt.datetime(2026, month, day, hour, minute, second)


_KIND = {"name": "person", "mobile": "phone", "email": "email", "id_card": "id_card", "dept": "department",
         "account": "account", "ext": "phone"}


def staff_plants(ctx, names, where, fields=("name",)):
    """按画像给一组员工生成 planted：fields 取 name / mobile / email / id_card / dept / account / ext。"""
    out = []
    for n in names:
        s = ctx.person(n)
        for f in fields:
            out.append(P(_KIND[f], s[f], where))
    return out


def walk(rng, start, n, lo, hi):
    """从 start 起生成 n 个递增时间点，间隔 lo..hi 秒（日志时间线用）。"""
    t = start
    for _ in range(n):
        t = t + _dt.timedelta(seconds=rng.randrange(lo, hi))
        yield t
