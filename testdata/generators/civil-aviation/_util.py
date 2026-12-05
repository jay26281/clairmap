"""civil-aviation 各模块共用的小工具与跨模块常量（只与本行业画像有关）。"""
from __future__ import annotations

import datetime as _dt

from fmtkit.common import TEST_MARKER_LINE as MARK  # noqa: F401
from fmtkit.manifest import planted as P  # noqa: F401

# 跨模块引用的加密文件与口令（口令写在别的文件里，作为 credential 埋设）
CHECK_DOCX = "机务工程/B-Q306飞机C检工作包与外委费用（加密）.docx"
CHECK_DOCX_PW = "Cchk#B306-Aug"
PARTS_PDF = "航材管理/衡宇航材2026年度航材采购合同（加密）.pdf"
PARTS_PDF_PW = "Hy#Parts2026pdf"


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
