"""education 七个模块共用的辅助函数：测试标记、埋设值构造、日期、学号、共享业务数据。"""
from __future__ import annotations

import datetime as _dt
import random

from fmtkit import ids
from fmtkit.common import TEST_MARKER_LINE as MARK  # noqa: F401
from fmtkit.manifest import planted as P  # noqa: F401


def dt(month: int, day: int, hour: int = 9, minute: int = 0, second: int = 0, year: int = 2026) -> _dt.datetime:
    return _dt.datetime(year, month, day, hour, minute, second)


def ts(t: _dt.datetime) -> str:
    """不依赖 locale 的时间字符串。"""
    return "%04d-%02d-%02d %02d:%02d:%02d" % (t.year, t.month, t.day, t.hour, t.minute, t.second)


def person_plants(ctx, names, where, fields=("name",)):
    """按画像给一组教职工生成 planted：fields 取 name / mobile / email / id_card / dept / account。"""
    out = []
    for n in names:
        s = ctx.person(n)
        for f in fields:
            t = {"name": "person", "mobile": "phone", "email": "email", "id_card": "id_card", "dept": "department",
                 "account": "account"}[f]
            out.append(P(t, s[f], where))
    return out


def student_no(year: int, college: int, major: int, seq: int) -> str:
    """学号：入学年 4 位 + 学院 2 位 + 专业 2 位 + 班内序号 4 位，共 12 位。"""
    return "%04d%02d%02d%04d" % (year, college, major, seq)


# 生源省 → 身份证区划码（取该省真实地级市代码，虚构个人用）
PROV_REGION = {
    "浙江": "330106", "江苏": "320106", "安徽": "340104", "江西": "360102", "河南": "410102",
    "湖北": "420106", "湖南": "430102", "四川": "510104", "山东": "370202", "福建": "350203",
    "广西": "450102", "贵州": "520102", "甘肃": "620102", "河北": "130102",
}
# 生源省 → 考生号省份代码
PROV_KSH = {
    "浙江": "33", "江苏": "32", "安徽": "34", "江西": "36", "河南": "41", "湖北": "42", "湖南": "43",
    "四川": "51", "山东": "37", "福建": "35", "广西": "45", "贵州": "52", "甘肃": "62", "河北": "13",
}


def datastruct_grades():
    """《数据结构》期末成绩 64 条（计科 2401/2402）。

    sheets.py 的成绩 xlsx 与 pdfimg.py 的成绩录入截图共用同一份数据：
    总评 = ROUND(平时*0.3 + 实验*0.2 + 期末*0.5)（Excel 四舍五入口径，缓考学生期末与总评为空）。
    """
    rng = random.Random("education/grades/CS20031-2025-2026-2")
    out = []
    for k in range(64):
        n = ids.person_name(rng)
        xh = student_no(2024, 31, 1 + k // 32, 1 + k % 32)
        ps = 60 + rng.randrange(41)
        sy = 55 + rng.randrange(46)
        make_up = k == 41  # 缓考
        qm = None if make_up else 35 + rng.randrange(66)
        zong = None if make_up else int(ps * 0.3 + sy * 0.2 + qm * 0.5 + 0.5)
        out.append({"xh": xh, "name": n, "cls": "计科 240%d" % (1 + k // 32),
                    "ps": ps, "sy": sy, "qm": qm, "zong": zong, "make_up": make_up})
    return out
