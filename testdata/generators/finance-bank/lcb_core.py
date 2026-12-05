"""生成框架：按计划路径注册生成函数、确定性随机数、统一登记（check=True）与内容统计。"""
from __future__ import annotations

import random
import re

from fmtkit.common import Artifact
from fmtkit.manifest import planted as _planted

IND = "finance-bank"
GENS: dict = {}


def gen(path: str):
    """把函数注册为 path 的生成函数；函数签名 fn(path) -> Res。"""
    def deco(fn):
        if path in GENS:
            raise ValueError("重复注册：%s" % path)
        GENS[path] = fn
        return fn
    return deco


def R(path: str, salt: str = "") -> random.Random:
    """一个文件一个种子：random.Random("finance-bank/<相对路径>[#salt]")。"""
    return random.Random("%s/%s%s" % (IND, path, ("#" + salt) if salt else ""))


def P(t: str, v: str, where: str, note: str = None) -> dict:
    return _planted(t, v, where, note)


def people(names, where: str) -> list:
    return [P("person", n, where) for n in names]


class Res:
    """生成结果：文件内容、埋设值、图片文字（ocr）、加密口令（仅用于登记核验）与内容统计 info。"""

    def __init__(self, data, planted, ocr=None, password=None, **info):
        self.data = data
        seen, pl = set(), []
        for p in planted:
            k = (p["type"], p["value"])
            if k not in seen:
                seen.add(k)
                pl.append(p)
        self.planted = pl
        self.ocr = list(ocr) if ocr else None
        self.password = password
        self.info = info


def data_of(x) -> bytes:
    return x.data if isinstance(x, Artifact) else x


def docx_body_chars(art) -> int:
    """docx 正文 + 表格的可见字符数（不含空白）。"""
    return sum(len(re.sub(r"\s", "", t)) for k, t in art.meta.get("labeled_texts", []) if k in ("body", "table"))


def run_all(m, plan, partial: bool = False) -> dict:
    """按计划顺序逐个生成并登记。partial=True（开发期 --partial）只生成已有生成函数的文件。"""
    stats = {}
    missing = [e["path"] for e in plan if e["path"] not in GENS]
    if missing and not partial:
        raise SystemExit("计划中的文件没有生成函数：%s" % missing)
    extra = sorted(set(GENS) - {e["path"] for e in plan})
    if extra:
        raise SystemExit("有生成函数但不在计划里：%s" % extra)
    for e in plan:
        if e["path"] not in GENS:
            continue
        res = GENS[e["path"]](e["path"])
        m.add(e["path"], res.data, format=e["format"], scenario=e["scenario"], features=e["features"],
              risks=e["risks"], planted=res.planted, ocr_text=res.ocr, check=True, password=res.password)
        stats[e["path"]] = dict(res.info, bytes=len(data_of(res.data)))
    return stats
