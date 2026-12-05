"""新实体类型样例（surface / mobileapp / cloudops / assess / assets / negative 六个自测模块）共用的小工具。

模块名以下划线开头，selftest.list_modules() 不会把它当成样本模块；newtypes_check 也从这里取公共常量。
所有样例的背景都是虚构单位"澜川商业银行"（finance-bank，lanchuan-bank.example），主机只用保留域名、文档地址段与私网段。
"""
from __future__ import annotations

from .. import ids
from ..conventions import TEST_MARKER_LINE
from ..manifest import planted as _planted

INDUSTRY = "finance-bank"
U = ids.unit_info(INDUSTRY)
DOM = U["domain"]                    # lanchuan-bank.example
PINYIN = U["pinyin"]                 # lanchuan
ABBR = U["abbr"]                     # lcb
ORG = U["full"]
SHORT = U["short"]

# 新样例模块与它们登记的路径前缀（newtypes_check 用它找文件）
NEW_MODULES = ("surface", "mobileapp", "cloudops", "assess", "assets", "negative")


def PV(etype: str, v, where: str, note=None, **kw) -> dict:
    """planted()：生成函数返回的 Val 自带 normalized 与 fictional_grade，其余关键字（parts、attributes）原样传入。"""
    d = dict(v.kw()) if hasattr(v, "kw") else {}
    d.update(kw)
    if "attributes" in d and not d["attributes"]:
        del d["attributes"]
    return _planted(etype, v, where, note, **d)


def P(etype: str, value, where: str, note=None, **kw) -> dict:
    """planted()（值不是生成函数的产物时用，如手写的口令、域名与旧类型的值）。"""
    return _planted(etype, value, where, note, **kw)


__all__ = ["INDUSTRY", "U", "DOM", "PINYIN", "ABBR", "ORG", "SHORT", "NEW_MODULES", "PV", "P", "TEST_MARKER_LINE"]
