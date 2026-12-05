"""收尾自检：数量与篇幅下限（复用 generators/_lib/quota.py）、加密文件口令载体、场景不重复、跨文件重复文字提示。

只读磁盘上已生成的文件与 manifest，不信任各生成函数的自述。返回 False 表示有未满足的硬性要求。
"""
from __future__ import annotations

import re
from collections import defaultdict
from typing import Dict, List

from .plan import BY_KEY, PLAN

# 截图种类（quota 要求终端 / 聊天 / 表格 / 扫描件各至少 1 张）与网络设备厂商风格
IMAGE_KIND = {"I1": "chat", "I2": "terminal", "I3": "login", "I4": "table", "I5": "table", "I6": "dashboard",
              "I7": "terminal", "I8": "scan", "I9": "text", "I10": "terminal"}
VENDOR = {"N1": "huawei", "N2": "cisco", "N3": "h3c", "N4": "fortigate"}

_PLACEHOLDER = re.compile(r"lorem\s+ipsum|测试测试|\bxxx+\b|此处省略|示例文本|占位文字", re.I)


def _tags() -> Dict[str, set]:
    out: Dict[str, set] = {}
    for f in PLAN:
        t = set()
        if f.key in IMAGE_KIND:
            t.add("image:" + IMAGE_KIND[f.key])
        if f.key in VENDOR:
            t.add("vendor:" + VENDOR[f.key])
        out[f.path] = t
    return out


def _password_notes(c) -> List[str]:
    bad = []
    files = c.m.files
    for rel, pw in sorted(c.passwords.items()):
        ok = False
        for e in files:
            if e["path"] == rel:
                continue
            for p in e["planted"]:
                if p.get("type") == "credential" and p.get("value") == pw and ("用于打开 " + rel) in (p.get("note") or ""):
                    ok = True
        if not ok:
            bad.append("%s 的口令没有以 credential（note“用于打开 %s”）埋设在其他文件里" % (rel, rel))
    return bad


def _structure(c, corpus) -> List[str]:
    bad = []
    on_disk = {p.relative_to(corpus).as_posix() for p in corpus.rglob("*") if p.is_file()}
    on_disk.discard("manifest.json")
    planned = {f.path for f in PLAN}
    for p in sorted(on_disk - planned):
        bad.append("计划外的文件：" + p)
    for p in sorted(planned - on_disk):
        bad.append("计划中的文件没有生成：" + p)
    seen = {}
    for e in c.m.files:
        sc = e["scenario"]
        if sc in seen:
            bad.append("场景重复：%s 与 %s" % (e["path"], seen[sc]))
        seen[sc] = e["path"]
        if _PLACEHOLDER.search(sc):
            bad.append("场景含占位文字：" + e["path"])
    return bad


def _duplicate_lines(c, corpus, limit: int = 40) -> List[str]:
    """提示：同一行文字（≥ 22 字符）出现在多个文件里。只是提示，供人工核对是否属于刻意的跨文件一致（如同一连接串）。"""
    from fmtkit import extract as X
    seen: Dict[str, set] = defaultdict(set)
    for e in c.m.files:
        try:
            data = (corpus / e["path"]).read_bytes()
            ex = X.extract(data, e["path"], c.passwords.get(e["path"]))
        except Exception:  # noqa: BLE001
            continue
        for t in ex.texts:
            for ln in str(t).splitlines():
                ln = re.sub(r"\s+", " ", ln).strip()
                if len(ln) >= 22 and "TEST SAMPLE" not in ln and "测试样本" not in ln:
                    seen[ln].add(e["path"])
    dup = [(ln, sorted(ps)) for ln, ps in seen.items() if len(ps) > 1]
    dup.sort(key=lambda x: (-len(x[1]), x[0]))
    out = ["%d 个文件重复：%s" % (len(ps), ln[:70]) for ln, ps in dup[:limit]]
    if len(dup) > limit:
        out.append("……共 %d 条重复行" % len(dup))
    return out


def selfcheck(c, corpus) -> bool:
    from _lib import quota
    res = quota.check(corpus, _tags(), c.passwords)
    print(quota.render(res))
    problems = list(res["failures"]) + _password_notes(c) + _structure(c, corpus)
    dups = _duplicate_lines(c, corpus)
    if dups:
        print("跨文件重复行提示（只作人工核对）：")
        for d in dups:
            print("  · " + d)
    if problems:
        print("未满足的要求 %d 项：" % len(problems))
        for p in problems:
            print("  - " + p)
        return False
    print("数量与篇幅下限：全部满足")
    return True
