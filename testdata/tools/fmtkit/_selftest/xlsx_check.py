"""xlsx 模块独立验证脚本：python3 -m fmtkit._selftest.xlsx_check [输出目录]

1. 独立读取器（zipfile + xml.etree，不复用写入器代码）读回每个单元格并与输入比较；
   检查内容类型覆盖、关系目标存在、sheet 状态、bookViews、sharedStrings 计数、mergeCells、批注与 VML 对应、
   app.xml HeadingPairs / TitlesOfParts、styles 完整性、xlsm 内容类型与 vbaProject.bin。
2. LibreOffice（若可用）：导出全部工作表 CSV 比对、转 PDF 后 pdftotext 看中文、转回 xlsx / ods 并再读回。
3. 大表计时（5000 × 10、50000 × 10）与文件大小。
4. 确定性：同参数两次构建字节一致；自测 run() 两次一致。
只在云端验证环境使用；LibreOffice / pdftotext 不是 fmtkit 的运行依赖。
"""
from __future__ import annotations

import datetime as _dt
import decimal
import io
import os
import random
import re
import shutil
import subprocess
import sys
import time
import zipfile
import posixpath
import xml.etree.ElementTree as ET
from pathlib import Path

NS = {
    "m": "http://schemas.openxmlformats.org/spreadsheetml/2006/main",
    "r": "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
    "pr": "http://schemas.openxmlformats.org/package/2006/relationships",
    "ct": "http://schemas.openxmlformats.org/package/2006/content-types",
    "ep": "http://schemas.openxmlformats.org/officeDocument/2006/extended-properties",
    "vt": "http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes",
    "cp": "http://schemas.openxmlformats.org/package/2006/metadata/core-properties",
    "dc": "http://purl.org/dc/elements/1.1/",
    "v": "urn:schemas-microsoft-com:vml",
    "o": "urn:schemas-microsoft-com:office:office",
    "x": "urn:schemas-microsoft-com:office:excel",
}
R_ID = "{%s}id" % NS["r"]
TRUE = ("1", "true")   # xsd:boolean

FAILS: list = []
PASSES = [0]


def check(cond, msg):
    if cond:
        PASSES[0] += 1
    else:
        FAILS.append(msg)
        print("  FAIL:", msg)


# ---------------------------------------------------------------------------
# 独立读取器
# ---------------------------------------------------------------------------
def _unx(s: str) -> str:
    """ST_Xstring 反转义 _xHHHH_。"""
    return re.sub(r"_x([0-9A-Fa-f]{4})_", lambda m: chr(int(m.group(1), 16)), s)


def _col_num(letters: str) -> int:
    n = 0
    for ch in letters:
        n = n * 26 + ord(ch) - 64
    return n


def _split_ref(ref: str):
    m = re.fullmatch(r"([A-Z]+)([0-9]+)", ref)
    return int(m.group(2)), _col_num(m.group(1))


def _date_code(code: str) -> bool:
    c = re.sub(r'"[^"]*"|\\.|\[[^\]]*\]', "", code)
    return bool(re.search(r"[ymdhs]", c, re.I)) and "general" not in code.lower()


BUILTIN_DATE = set(range(14, 23)) | {45, 46, 47}


def _serial_to(v: float, code: str):
    s = v + 1 if v < 61 else v
    base = _dt.datetime(1899, 12, 30) + _dt.timedelta(milliseconds=round(s * 86400000))
    has_time = bool(re.search(r"[hs]", re.sub(r'"[^"]*"', "", code), re.I))
    has_date = bool(re.search(r"[yd]", re.sub(r'"[^"]*"', "", code), re.I))
    if has_time and not has_date and v < 1:
        return base.time()
    if not has_time:
        return base.date()
    return base


def _rich_text(el) -> str:
    """<si> / <is> / <text>：拼接所有 <t>（含 <r><t>，不含 <rPh> 注音）。"""
    out = []
    for child in el:
        tag = child.tag.split("}")[1]
        if tag == "t":
            out.append(child.text or "")
        elif tag == "r":
            for t in child.findall("m:t", NS):
                out.append(t.text or "")
    return _unx("".join(out))


def read_xlsx(data: bytes) -> dict:
    zf = zipfile.ZipFile(io.BytesIO(data))
    names = zf.namelist()
    res = {"names": names, "problems": []}
    prob = res["problems"]
    ct = ET.fromstring(zf.read("[Content_Types].xml"))
    defaults = {d.get("Extension").lower(): d.get("ContentType") for d in ct.findall("ct:Default", NS)}
    overrides = {o.get("PartName"): o.get("ContentType") for o in ct.findall("ct:Override", NS)}
    res["defaults"], res["overrides"] = defaults, overrides
    for n in names:
        if n == "[Content_Types].xml" or n.endswith("/"):
            continue
        pn = "/" + n
        if pn not in overrides and n.rsplit(".", 1)[-1].lower() not in defaults:
            prob.append("部件没有内容类型: " + n)
    for pn in overrides:
        if pn[1:] not in names:
            prob.append("Override 指向不存在的部件: " + pn)
    # 所有关系
    rels_all = {}
    for n in names:
        if not n.endswith(".rels"):
            continue
        d = posixpath.dirname(posixpath.dirname(n))
        src = posixpath.join(d, posixpath.basename(n)[:-5]) if posixpath.basename(n) != ".rels" else ""
        rels = {}
        for r in ET.fromstring(zf.read(n)).findall("pr:Relationship", NS):
            tgt = r.get("Target")
            ext = r.get("TargetMode") == "External"
            full = tgt if ext else posixpath.normpath(posixpath.join(posixpath.dirname(src), tgt)).lstrip("/")
            if tgt.startswith("/"):
                full = tgt.lstrip("/")
            rels[r.get("Id")] = (r.get("Type"), full, ext)
            if not ext and full not in names:
                prob.append("关系目标不存在: %s -> %s" % (n, tgt))
        rels_all[src] = rels
    res["rels"] = rels_all
    root = rels_all[""]
    wb_part = next(t for (ty, t, e) in root.values() if ty.endswith("/officeDocument"))
    res["workbook_part"] = wb_part
    res["workbook_ct"] = overrides.get("/" + wb_part)
    wbr = rels_all.get(wb_part, {})
    wb = ET.fromstring(zf.read(wb_part))
    res["workbookPr"] = dict(wb.find("m:workbookPr", NS).attrib) if wb.find("m:workbookPr", NS) is not None else {}
    bv = wb.find("m:bookViews/m:workbookView", NS)
    res["activeTab"] = int(bv.get("activeTab", "0"))
    res["firstSheet"] = int(bv.get("firstSheet", "0"))
    # sharedStrings
    sst = []
    ss_part = next((t for (ty, t, e) in wbr.values() if ty.endswith("/sharedStrings")), None)
    if ss_part:
        se = ET.fromstring(zf.read(ss_part))
        sst = [_rich_text(si) for si in se.findall("m:si", NS)]
        res["sst_count_attr"] = int(se.get("count", "-1"))
        res["sst_unique_attr"] = int(se.get("uniqueCount", "-1"))
    res["sst"] = sst
    # styles
    st_part = next(t for (ty, t, e) in wbr.values() if ty.endswith("/styles"))
    se = ET.fromstring(zf.read(st_part))
    fmts = {int(n.get("numFmtId")): n.get("formatCode") for n in se.findall("m:numFmts/m:numFmt", NS)}
    xfs = se.findall("m:cellXfs/m:xf", NS)
    fonts = se.findall("m:fonts/m:font", NS)
    res["styles"] = {
        "cellXfs": len(xfs), "cellXfs_count": int(se.find("m:cellXfs", NS).get("count")),
        "fonts": len(fonts), "fonts_count": int(se.find("m:fonts", NS).get("count")),
        "fills": len(se.findall("m:fills/m:fill", NS)), "fills_count": int(se.find("m:fills", NS).get("count")),
        "borders": len(se.findall("m:borders/m:border", NS)),
        "borders_count": int(se.find("m:borders", NS).get("count")),
        "cellStyleXfs": len(se.findall("m:cellStyleXfs/m:xf", NS)),
        "cellStyles": [c.get("name") for c in se.findall("m:cellStyles/m:cellStyle", NS)],
        "numFmts": fmts,
    }
    xf_fmt = []
    xf_bold = []
    for xf in xfs:
        fid = int(xf.get("numFmtId", "0"))
        code = fmts.get(fid, "General")
        xf_fmt.append((fid, code))
        f = fonts[int(xf.get("fontId", "0"))]
        xf_bold.append(f.find("m:b", NS) is not None)
    res["xf_bold"] = xf_bold
    # sheets
    sheets = []
    for i, s in enumerate(wb.findall("m:sheets/m:sheet", NS)):
        _, part, _ = wbr[s.get(R_ID)]
        sh = {"name": s.get("name"), "state": s.get("state", "visible"), "part": part, "cells": {},
              "styles": {}, "formulas": {}, "merges": [], "hidden_rows": set(), "hidden_cols": set(),
              "cols": [], "comments": {}, "vml": {}, "hyperlinks": {}}
        x = ET.fromstring(zf.read(part))
        sv = x.find("m:sheetViews/m:sheetView", NS)
        sh["tabSelected"] = sv is not None and sv.get("tabSelected") in TRUE
        sh["dimension"] = x.find("m:dimension", NS).get("ref")
        order = [c.tag.split("}")[1] for c in x]
        sh["order"] = order
        for c in x.findall("m:cols/m:col", NS):
            sh["cols"].append(dict(c.attrib))
            if c.get("hidden") in TRUE:
                for k in range(int(c.get("min")), int(c.get("max")) + 1):
                    sh["hidden_cols"].add(k)
        prev_r = 0
        for row in x.findall("m:sheetData/m:row", NS):
            rn = int(row.get("r"))
            if rn <= prev_r:
                prob.append("%s 行号不递增: %d" % (sh["name"], rn))
            prev_r = rn
            if row.get("hidden") in TRUE:
                sh["hidden_rows"].add(rn)
            prev_c = 0
            for c in row.findall("m:c", NS):
                ref = c.get("r")
                r_, c_ = _split_ref(ref)
                if r_ != rn or c_ <= prev_c:
                    prob.append("%s 单元格顺序 / 行号错误: %s" % (sh["name"], ref))
                prev_c = c_
                t = c.get("t", "n")
                s_idx = int(c.get("s", "0"))
                if s_idx >= len(xfs):
                    prob.append("%s!%s 样式索引越界 %d" % (sh["name"], ref, s_idx))
                    s_idx = 0
                sh["styles"][ref] = s_idx
                v = c.find("m:v", NS)
                f = c.find("m:f", NS)
                if f is not None:
                    sh["formulas"][ref] = f.text
                vt = v.text if v is not None else None
                if t == "s":
                    val = sst[int(vt)]
                elif t == "inlineStr":
                    val = _rich_text(c.find("m:is", NS))
                elif t == "str":
                    val = _unx(vt or "")
                elif t == "b":
                    val = vt == "1"
                elif t == "e":
                    val = ("#ERR", vt)
                elif vt is None:
                    val = None
                else:
                    fid, code = xf_fmt[s_idx]
                    num = float(vt)
                    if fid in BUILTIN_DATE or (fid >= 164 and _date_code(code)):
                        val = _serial_to(num, code if fid >= 164 else ("yyyy-mm-dd" if fid == 14 else "h:mm:ss" if fid in (18, 19, 20, 21, 45, 46, 47) else "yyyy-mm-dd hh:mm"))
                    else:
                        val = int(num) if re.fullmatch(r"-?[0-9]+", vt) else num
                sh["cells"][ref] = val
        mc = x.find("m:mergeCells", NS)
        if mc is not None:
            sh["merges"] = [m.get("ref") for m in mc.findall("m:mergeCell", NS)]
            sh["merge_count_attr"] = int(mc.get("count"))
        srels = rels_all.get(part, {})
        for h in x.findall("m:hyperlinks/m:hyperlink", NS):
            ty, tgt, ext = srels[h.get(R_ID)]
            sh["hyperlinks"][h.get("ref")] = tgt
            if h.get("tooltip"):
                sh["tooltips"] = sh.get("tooltips", []) + [h.get("tooltip")]
        ld = x.find("m:legacyDrawing", NS)
        cpart = next((t for (ty, t, e) in srels.values() if ty.endswith("/comments")), None)
        if cpart:
            ce = ET.fromstring(zf.read(cpart))
            authors = [a.text or "" for a in ce.findall("m:authors/m:author", NS)]
            for cm in ce.findall("m:commentList/m:comment", NS):
                sh["comments"][cm.get("ref")] = (authors[int(cm.get("authorId"))], _rich_text(cm.find("m:text", NS)))
            if ld is None:
                prob.append("%s 有批注但没有 legacyDrawing" % sh["name"])
        if ld is not None:
            ty, vpart, _ = srels[ld.get(R_ID)]
            if not ty.endswith("/vmlDrawing"):
                prob.append("legacyDrawing 关系类型错误: " + ty)
            vraw = zf.read(vpart).decode("utf-8")
            sh["vml_raw"] = vraw
            ve = ET.fromstring(vraw)
            sh["vml_has_shapelayout"] = ve.find("o:shapelayout/o:idmap", NS) is not None
            sh["vml_shapetype"] = [st.get("id") for st in ve.findall("v:shapetype", NS)]
            for shp in ve.findall("v:shape", NS):
                cd = shp.find("x:ClientData", NS)
                if cd is None:
                    continue
                rr = int(cd.find("x:Row", NS).text)
                cc = int(cd.find("x:Column", NS).text)
                sh["vml"][(rr, cc)] = {"type": shp.get("type"), "ObjectType": cd.get("ObjectType"),
                                       "id": shp.get("id"), "anchor": cd.find("x:Anchor", NS).text.strip()}
        sheets.append(sh)
    res["sheets"] = sheets
    dn = []
    for d in wb.findall("m:definedNames/m:definedName", NS):
        dn.append({"name": d.get("name"), "ref": d.text, "local": d.get("localSheetId"),
                   "hidden": d.get("hidden") in TRUE, "comment": d.get("comment")})
    res["defined_names"] = dn
    # docProps
    for ty, tgt, e in root.values():
        if ty.endswith("/extended-properties"):
            ap = ET.fromstring(zf.read(tgt))
            hpe = ap.find("ep:HeadingPairs", NS)
            hp = [el.text for el in (hpe.iter() if hpe is not None else ())
                  if el.tag in ("{%s}lpstr" % NS["vt"], "{%s}i4" % NS["vt"])]
            res["heading_pairs"] = hp
            res["titles"] = [t.text for t in ap.findall("ep:TitlesOfParts/vt:vector/vt:lpstr", NS)]
            tv = ap.find("ep:TitlesOfParts/vt:vector", NS)
            res["titles_size"] = int(tv.get("size")) if tv is not None else 0
            res["manager"] = ap.findtext("ep:Manager", default="", namespaces=NS)
            res["company"] = (ap.findtext("ep:Company", default="", namespaces=NS))
            res["application"] = ap.findtext("ep:Application", default="", namespaces=NS)
        if ty.endswith("/core-properties"):
            co = ET.fromstring(zf.read(tgt))
            res["core"] = {el.tag.split("}")[1]: el.text for el in co}
        if ty.endswith("/custom-properties"):
            cu = ET.fromstring(zf.read(tgt))
            res["custom"] = {p.get("name"): (p[0].text if len(p) else None) for p in cu}
    res["zf"] = zf
    return res


def all_text(rd: dict) -> str:
    parts = []
    for sh in rd["sheets"]:
        parts.append(sh["name"])
        for v in sh["cells"].values():
            parts.append(str(v))
        for a, t in sh["comments"].values():
            parts += [a, t]
        parts += list(sh["hyperlinks"].values()) + sh.get("tooltips", [])
    for d in rd["defined_names"]:
        parts += [d["name"], d["ref"], d["comment"] or ""]
    parts += [str(v) for v in rd.get("core", {}).values()]
    parts += [str(v) for v in rd.get("custom", {}).values()] + list(rd.get("custom", {}))
    parts += [rd.get("company", ""), rd.get("manager", "")]
    return "\n".join(parts)


# ---------------------------------------------------------------------------
# 通用结构检查
# ---------------------------------------------------------------------------
def structural_checks(label: str, rd: dict, macro: bool = False):
    print("[%s] 结构检查" % label)
    for p in rd["problems"]:
        check(False, "%s: %s" % (label, p))
    check(not rd["problems"], "%s 无结构问题" % label)
    want_ct = ("application/vnd.ms-excel.sheet.macroEnabled.main+xml" if macro else
               "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml")
    check(rd["workbook_ct"] == want_ct, "%s workbook 内容类型 %s" % (label, rd["workbook_ct"]))
    sheets = rd["sheets"]
    act = rd["activeTab"]
    check(sheets[act]["state"] == "visible", "%s activeTab 指向可见表" % label)
    check(sheets[rd["firstSheet"]]["state"] == "visible", "%s firstSheet 指向可见表" % label)
    sel = [i for i, s in enumerate(sheets) if s["tabSelected"]]
    check(sel == [act], "%s 只有激活表 tabSelected: %s" % (label, sel))
    # sharedStrings 计数
    refs = 0
    zf = rd["zf"]
    for sh in sheets:
        refs += len(re.findall(rb't="s"', zf.read(sh["part"])))
    if rd["sst"] or "sst_count_attr" in rd:
        check(rd.get("sst_count_attr") == refs, "%s sst count=%s 实际引用=%d" % (label, rd.get("sst_count_attr"), refs))
        check(rd.get("sst_unique_attr") == len(rd["sst"]), "%s sst uniqueCount" % label)
        check(len(set(rd["sst"])) == len(rd["sst"]), "%s sst 无重复" % label)
    # styles
    st = rd["styles"]
    for k in ("cellXfs", "fonts", "fills", "borders"):
        check(st[k] == st[k + "_count"], "%s styles %s count 一致" % (label, k))
    check(st["fills"] >= 2 and st["cellStyleXfs"] >= 1 and "Normal" in st["cellStyles"], "%s styles 必备项" % label)
    # merge count / comments vs VML
    for sh in sheets:
        if sh["merges"]:
            check(sh["merge_count_attr"] == len(sh["merges"]), "%s %s mergeCells count" % (label, sh["name"]))
        if sh["comments"]:
            want = {(_split_ref(r)[0] - 1, _split_ref(r)[1] - 1) for r in sh["comments"]}
            check(set(sh["vml"]) == want, "%s %s 批注与 VML x:Row/x:Column 一一对应" % (label, sh["name"]))
            check(sh["vml_has_shapelayout"], "%s %s VML 有 o:shapelayout/o:idmap" % (label, sh["name"]))
            check("_x0000_t202" in sh["vml_shapetype"], "%s %s VML v:shapetype _x0000_t202" % (label, sh["name"]))
            check(all(v["ObjectType"] == "Note" and v["type"] == "#_x0000_t202" for v in sh["vml"].values()),
                  "%s %s VML ObjectType=Note" % (label, sh["name"]))
            check(len({v["id"] for v in sh["vml"].values()}) == len(sh["vml"]), "%s VML 形状 id 唯一" % label)
        order = [t for t in sh["order"]]
        ref_order = ["sheetPr", "dimension", "sheetViews", "sheetFormatPr", "cols", "sheetData", "mergeCells",
                     "hyperlinks", "pageMargins", "legacyDrawing"]
        idx = [ref_order.index(t) for t in order if t in ref_order]
        check(idx == sorted(idx) and len(idx) == len(order), "%s %s 元素顺序符合 CT_Worksheet: %s" % (label, sh["name"], order))
    # app.xml
    names = [s["name"] for s in sheets]
    check(rd["titles"][:len(names)] == names, "%s TitlesOfParts 含全部工作表名" % label)
    hp = rd["heading_pairs"]
    total = sum(int(hp[i + 1]) for i in range(0, len(hp), 2))
    check(total == rd["titles_size"] == len(rd["titles"]), "%s HeadingPairs 计数之和 = TitlesOfParts 大小" % label)
    check(int(hp[1]) == len(names), "%s HeadingPairs 工作表数" % label)
    if macro:
        check("xl/vbaProject.bin" in rd["names"], "%s 含 xl/vbaProject.bin" % label)
        check(rd["defaults"].get("bin") == "application/vnd.ms-office.vbaProject", "%s bin 内容类型" % label)
        wbr = rd["rels"][rd["workbook_part"]]
        check(any(ty == "http://schemas.microsoft.com/office/2006/relationships/vbaProject" and t == "xl/vbaProject.bin"
                  for ty, t, e in wbr.values()), "%s vbaProject 关系" % label)
        check(rd["workbookPr"].get("codeName") == "ThisWorkbook", "%s workbookPr codeName" % label)
        try:
            from fmtkit import vba
        except ImportError:
            vba = None
        if vba is not None:
            info = vba.read_vba_project(rd["zf"].read("xl/vbaProject.bin"))
            docs = {m["name"] for m in info["modules"] if m["type"] == "document"}
            want = {"ThisWorkbook"} | {re.search(rb'codeName="([^"]+)"', rd["zf"].read(s["part"])).group(1).decode()
                                       for s in rd["sheets"]}
            check(docs == want, "%s VBA 文档模块 %s 与 codeName %s 一致" % (label, sorted(docs), sorted(want)))


def norm_expected(v):
    """把输入值规范化为读取器应读回的值。"""
    from fmtkit.ooxml.xlsx import XlsxCell, _clean
    if isinstance(v, XlsxCell):
        v = v.value
    if isinstance(v, str):
        return _clean(v)
    if isinstance(v, bool):
        return v
    if isinstance(v, int):
        return str(v) if abs(v) >= 10 ** 15 else v
    if isinstance(v, decimal.Decimal):
        f = float(v)
        return int(f) if f == int(f) else f
    if isinstance(v, float):
        return int(v) if v == int(v) and abs(v) < 1e15 else v
    if isinstance(v, _dt.datetime):
        return v.replace(tzinfo=None, microsecond=(v.microsecond // 1000) * 1000)
    return v


def compare_cells(label: str, sheet_rd: dict, rows: list):
    from fmtkit.ooxml.xlsx import cell_ref
    bad = 0
    n = 0
    for ri, row in enumerate(rows):
        for ci, v in enumerate(row or []):
            if v is None or (hasattr(v, "value") and v.value is None and getattr(v, "formula", None) is None):
                continue
            ref = cell_ref(ri + 1, ci + 1)
            exp = norm_expected(v)
            got = sheet_rd["cells"].get(ref)
            n += 1
            ok = got == exp or (isinstance(exp, float) and isinstance(got, (int, float)) and abs(got - exp) < 1e-9)
            if not ok and isinstance(got, _dt.datetime) and isinstance(exp, (int, float)):
                from fmtkit.ooxml.xlsx import excel_serial
                ok = abs(excel_serial(got) - exp) < 1e-6   # 数字 + 日期格式：按序列号比较
            if not ok:
                bad += 1
                if bad <= 5:
                    print("    差异 %s!%s 期望 %r 读回 %r" % (sheet_rd["name"], ref, exp, got))
    check(bad == 0, "%s %s 单元格往返一致（%d 个）" % (label, sheet_rd["name"], n))
    return n


# ---------------------------------------------------------------------------
# 测试工作簿
# ---------------------------------------------------------------------------
def feature_workbook(dt=None):
    from fmtkit.ooxml.xlsx import XlsxBuilder, XlsxCell, sheet_ref
    b = XlsxBuilder(dt=dt)
    rows1 = [
        ["编号", "姓名", "入职日期", "打卡时间", "在职", "工资", "比例", "备注"],
        [1, "张三", _dt.date(2023, 1, 5), _dt.datetime(2024, 5, 20, 9, 7, 3), True, 12345.67,
         XlsxCell(0.1234, style="percent"), "  前后有空格  "],
        [2, "李四", _dt.date(1900, 1, 1), _dt.datetime(1900, 2, 28, 23, 59, 59), False, -0.5,
         XlsxCell(decimal.Decimal("3.25"), style="decimal"), "多行\n第二行\r\n第三行"],
        [3, "王五\x01\x07控制字符", _dt.date(1900, 3, 1), _dt.time(13, 45, 30), True, 1e-7,
         XlsxCell(12345678901234567, style="text"), "字面 _x0041_ 不应被解码 & <tag> \"引号\""],
        [4, "大整数", 123456789012345678, 2 ** 40, 0, 0.1 + 0.2, XlsxCell(None, style="bold"), "\t制表符开头"],
        [5, XlsxCell("内联字符串", inline=True), XlsxCell(_dt.date(2024, 2, 29), style="bold"),
         XlsxCell(_dt.datetime(2024, 12, 31, 23, 59, 59, 999000)), None,
         XlsxCell(6, formula="SUM(A2:A4)"), XlsxCell("文本结果", formula='"文本"&"结果"'),
         XlsxCell(True, formula="1=1")],
        [6, "日期中文格式", XlsxCell(_dt.date(2024, 5, 20), num_fmt='yyyy"年"m"月"d"日"'),
         XlsxCell(45432.5, style="datetime"), XlsxCell(None, formula="A2*2"), "🙂 表情与 \ud800 孤立代理", "", " "],
    ]
    s1 = b.add_sheet("员工 表", rows1, col_widths={"A": 6, "B": 14, "H": 40}, hidden_rows=[3, 9],
                     hidden_cols=["D", "F", "G"], merges=["A8:C8", "D10:E12"], freeze="B2",
                     comments={"B2": ("人事 赵六", "批注正文\n第二行 TEST SAMPLE - FICTIONAL DATA"), "H3": "无作者批注",
                               "AA100": ("审计", "空单元格上的批注", True)},
                     hyperlinks={"B4": "https://www.example.com/a?b=1&c=2", "H2": ("\\\\fs.example\\共享", "UNC")},
                     row_heights={2: 30}, tab_color="FF0000", comment_author="默认作者")
    s1.set("J1", "后加的值")
    rows2 = [["键", "值"], ["k1", "隐藏表的值"]]
    b.add_sheet("隐藏表", rows2, state="hidden")
    rows3 = [["键", "值"], ["root", "VeryHidden#Pass"]]
    b.add_sheet("深度隐藏", rows3, state="veryHidden")
    rows4 = [["说明"], ["第二个可见表 O'Brien"]]
    b.add_sheet("Sheet'4", rows4)
    b.set_active("Sheet'4")
    b.define_name("全局名", sheet_ref("员工 表", "A1:H7"))
    b.define_name("局部名", sheet_ref("隐藏表", "B2"), local_sheet="隐藏表")
    b.define_name("局部名", sheet_ref("深度隐藏", "B2"), local_sheet=2, hidden=True)
    b.define_name("常量", '"常量值"', comment="名称备注")
    b.define_name("_xlnm.Print_Area", "'员工 表'!$A$1:$H$7", local_sheet=0)
    b.properties(title="功能测试", subject="主题", creator="作者甲", keywords="k1;k2", description="TEST SAMPLE - FICTIONAL DATA 备注",
                 last_modified_by="修改者乙", category="类别", content_status="草稿", company="澜川商业银行股份有限公司",
                 manager="经理丙", custom={"密级": "内部", "数字": 42, "布尔": True, "时间": _dt.datetime(2024, 1, 2, 3, 4, 5)})
    return b, {"员工 表": s1.rows, "隐藏表": rows2, "深度隐藏": rows3, "Sheet'4": rows4}


def run_feature_checks(outdir: Path):
    from fmtkit.ooxml.xlsx import XlsxBuilder
    b, rows = feature_workbook()
    art = b.build(path=outdir / "features.xlsx")
    rd = read_xlsx(art.data)
    structural_checks("features.xlsx", rd)
    sheets = {s["name"]: s for s in rd["sheets"]}
    check([s["state"] for s in rd["sheets"]] == ["visible", "hidden", "veryHidden", "visible"], "sheet 状态")
    check(rd["activeTab"] == 3, "activeTab=3（Sheet'4）")
    for name, rws in rows.items():
        compare_cells("features", sheets[name], rws)
    s1 = sheets["员工 表"]
    check(s1["hidden_rows"] == {3, 9}, "隐藏行 %s" % s1["hidden_rows"])
    check(s1["hidden_cols"] == {4, 6, 7}, "隐藏列 %s" % s1["hidden_cols"])
    check(s1["merges"] == ["A8:C8", "D10:E12"], "合并区 %s" % s1["merges"])
    check(s1["comments"]["B2"] == ("人事 赵六", "人事 赵六:\n批注正文\n第二行 TEST SAMPLE - FICTIONAL DATA"), "批注 B2 %r" % (s1["comments"]["B2"],))
    check(s1["comments"]["H3"][0] == "默认作者", "批注默认作者")
    check(s1["vml"][(99, 26)]["id"] and "visibility:visible" in s1["vml_raw"], "常显批注 visibility:visible")
    check(s1["hyperlinks"]["B4"] == "https://www.example.com/a?b=1&c=2", "超链接 URL")
    check(s1["hyperlinks"]["H2"] == "file:///\\\\fs.example\\共享", "UNC 超链接 %r" % s1["hyperlinks"]["H2"])
    check(s1["formulas"] == {"F6": "SUM(A2:A4)", "G6": '"文本"&"结果"', "H6": "1=1", "E7": "A2*2"}, "公式 %s" % s1["formulas"])
    check(rd["zf"].read("xl/workbook.xml").count(b'fullCalcOnLoad="1"') == 1, "无缓存值公式 -> fullCalcOnLoad")
    check(rd["xf_bold"][s1["styles"]["A1"]], "表头加粗")
    check(rd["xf_bold"][s1["styles"]["C6"]] and isinstance(s1["cells"]["C6"], _dt.date), "加粗 + 日期 样式合并")
    check(s1["cells"]["C3"] == _dt.date(1900, 1, 1) and s1["cells"]["C4"] == _dt.date(1900, 3, 1), "1900 年日期")
    raw1 = rd["zf"].read(s1["part"]).decode()
    check('<c r="C3" s="2"><v>1</v>' in raw1 and '<c r="C4" s="2"><v>61</v>' in raw1, "1900-01-01=1，1900-03-01=61")
    sst_raw = rd["zf"].read("xl/sharedStrings.xml").decode()
    check("_x005F_x0041_" in sst_raw, "字面 _x0041_ 转义为 _x005F_x0041_")
    check('<t xml:space="preserve">  前后有空格  </t>' in sst_raw, "前后空格 xml:space=preserve")
    check("\x01" not in sst_raw and "\x07" not in sst_raw, "控制字符已过滤")
    check(s1["cells"]["B4"] == "王五控制字符", "过滤后读回")
    check(s1["cells"]["F7"] == "🙂 表情与  孤立代理", "孤立代理项过滤 / 非 BMP 保留")
    check('<c r="D5"><v>1099511627776</v>' in raw1, "2^40 数字")
    check(s1["cells"]["C5"] == "123456789012345678", "≥10^15 整数写成文本")
    check(s1["cells"]["J1"] == "后加的值", "sheet.set 后加值")
    check(isinstance(s1["cells"]["D4"], _dt.time) and s1["cells"]["D4"] == _dt.time(13, 45, 30), "time 读回")
    check(s1["cells"]["D6"] == _dt.datetime(2024, 12, 31, 23, 59, 59, 999000), "毫秒 datetime 读回")
    check("E6" not in s1["cells"], "None 单元格不写")
    check(any(c.get("customWidth") == "1" and c.get("width") == "40" for c in s1["cols"]), "列宽 40")
    names = {(d["name"], d["local"]): d for d in rd["defined_names"]}
    check(names[("全局名", None)]["ref"] == "'员工 表'!$A$1:$H$7", "全局定义名称")
    check(names[("局部名", "1")]["ref"] == "'隐藏表'!$B$2" and names[("局部名", "2")]["hidden"], "工作表级 / 隐藏名称")
    check(names[("常量", None)]["comment"] == "名称备注", "名称备注")
    check(names[("_xlnm.Print_Area", "0")]["ref"] == "'员工 表'!$A$1:$H$7", "内置 Print_Area")
    check(rd["titles"] == ["员工 表", "隐藏表", "深度隐藏", "Sheet'4", "全局名", "'隐藏表'!局部名", "常量"],
          "TitlesOfParts %s" % rd["titles"])
    check(rd["core"]["creator"] == "作者甲" and rd["core"]["lastModifiedBy"] == "修改者乙"
          and rd["core"]["created"] == "2024-05-20T01:30:00Z", "core 属性 %s" % rd["core"])
    check(rd["company"] == "澜川商业银行股份有限公司" and rd["application"] == "Microsoft Excel", "app 属性")
    check(rd["custom"] == {"密级": "内部", "数字": "42", "布尔": "true", "时间": "2024-01-01T19:04:05Z"}, "custom 属性 %s" % rd.get("custom"))
    # Artifact.texts 覆盖读取器抽取的全部文本
    txt = all_text(rd)
    txt += "\n" + "\n".join("=" + f for s in rd["sheets"] for f in s["formulas"].values()) + "\n" + "\n".join(rd["titles"])
    disp = re.compile(r"[-+0-9.,:%E年月日 ]+|TRUE|FALSE")
    missing = [t for t in art.texts if t not in txt and t not in ("工作表", "命名范围") and not disp.fullmatch(t)]
    check(not missing, "Artifact.texts 中每项都能在文件中抽到: %s" % missing[:5])
    for must in ("VeryHidden#Pass", "隐藏表的值", "批注正文", "人事 赵六", "常量值", "功能测试", "经理丙", "内部",
                 "12.34%", "2023-01-05", "2024-05-20 09:07:03", "TRUE", "2024年5月20日", "=SUM(A2:A4)"):
        check(any(must in t for t in art.texts), "texts 含 %s" % must)

    # 内联字符串模式
    b2 = XlsxBuilder(shared_strings=False)
    b2.add_sheet("S", [["a", "b"], [" x ", 1]])
    rd2 = read_xlsx(b2.build().data)
    structural_checks("inline.xlsx", rd2)
    check(rd2["sheets"][0]["cells"] == {"A1": "a", "B1": "b", "A2": " x ", "B2": 1}, "内联字符串读回")
    check(rd2["sst_count_attr"] == 0, "内联模式 sst count=0")
    # 模板
    a3 = b2.build(template=True)
    check(a3.ext == "xltx" and b"spreadsheetml.template.main+xml" in zipfile.ZipFile(io.BytesIO(a3.data)).read("[Content_Types].xml"), "xltx 内容类型")
    # 错误输入
    for desc, fn in [
        ("全部隐藏", lambda: _bad_all_hidden()),
        ("激活隐藏表", lambda: _bad_active_hidden()),
        ("非法表名", lambda: XlsxBuilder().add_sheet("a/b")),
        ("表名过长", lambda: XlsxBuilder().add_sheet("x" * 32)),
        ("重复表名", lambda: _dup()),
        ("合并重叠", lambda: XlsxBuilder().add_sheet("a", merges=["A1:B2", "B2:C3"])),
        ("非法名称", lambda: XlsxBuilder().define_name("A1", "1")),
        ("NaN", lambda: _nan()),
    ]:
        try:
            fn()
            check(False, "应拒绝: " + desc)
        except ValueError:
            check(True, desc)
    return art


def _bad_all_hidden():
    from fmtkit.ooxml.xlsx import XlsxBuilder
    b = XlsxBuilder()
    b.add_sheet("a", [[1]], state="hidden")
    b.build()


def _bad_active_hidden():
    from fmtkit.ooxml.xlsx import XlsxBuilder
    b = XlsxBuilder()
    b.add_sheet("a", [[1]])
    b.add_sheet("b", [[1]], state="veryHidden")
    b.set_active(1)
    b.build()


def _dup():
    from fmtkit.ooxml.xlsx import XlsxBuilder
    b = XlsxBuilder()
    b.add_sheet("Abc")
    b.add_sheet("aBC")


def _nan():
    from fmtkit.ooxml.xlsx import XlsxBuilder
    b = XlsxBuilder()
    b.add_sheet("a", [[float("nan")]])
    b.build()


# ---------------------------------------------------------------------------
# LibreOffice
# ---------------------------------------------------------------------------
def soffice(args, outdir: Path):
    env = dict(os.environ, LC_ALL="C.UTF-8", LANG="C.UTF-8")
    cmd = ["soffice", "--headless", "-env:UserInstallation=file:///tmp/lo_xlsx"] + args + ["--outdir", str(outdir)]
    p = subprocess.run(cmd, capture_output=True, text=True, timeout=300, env=env)
    return p.returncode, (p.stdout + p.stderr).strip()


def lo_checks(path: Path, outdir: Path, expect_csv: dict, expect_pdf: list, expect_states: list,
              expect_comments: int):
    label = path.name
    print("[%s] LibreOffice" % label)
    d = outdir / ("lo_" + path.stem)
    shutil.rmtree(d, ignore_errors=True)
    d.mkdir(parents=True)
    rc, out = soffice(["--convert-to", "csv:Text - txt - csv (StarCalc):44,34,76,1,,0,false,true,false,false,false,-1",
                       str(path)], d)
    print("   csv:", out.splitlines()[-1] if out else rc)
    for sheet, needles in expect_csv.items():
        f = d / ("%s-%s.csv" % (path.stem, sheet))
        txt = f.read_text(encoding="utf-8") if f.exists() else ""
        for n in needles:
            check(n in txt, "%s LO CSV 工作表「%s」含 %r" % (label, sheet, n))
    rc, out = soffice(["--convert-to", "pdf", str(path)], d)
    pdf = d / (path.stem + ".pdf")
    check(pdf.exists(), "%s LO 转 PDF" % label)
    if pdf.exists() and shutil.which("pdftotext"):
        t = subprocess.run(["pdftotext", "-layout", str(pdf), "-"], capture_output=True, text=True).stdout
        for n in expect_pdf:
            check(n in t, "%s pdftotext 含 %r" % (label, n))
        print("   pdftotext 前 3 行:", [l for l in t.splitlines() if l.strip()][:3])
    for fmt in ("xlsx", "ods"):
        sub = d / fmt
        sub.mkdir(exist_ok=True)
        tgt = "xlsx:Calc MS Excel 2007 XML" if fmt == "xlsx" else "ods"
        rc, out = soffice(["--convert-to", tgt, str(path)], sub)
        outs = list(sub.glob("*." + fmt))
        check(bool(outs), "%s LO 转回 %s" % (label, fmt))
        if not outs:
            continue
        if fmt == "xlsx":
            rd = read_xlsx(outs[0].read_bytes())
            states = [s["state"] for s in rd["sheets"]]
            # LibreOffice 没有 veryHidden 概念，读入后按 hidden 处理
            exp = [("hidden" if s == "veryHidden" else s) for s in expect_states]
            check(states == exp, "%s LO 往返后工作表状态 %s" % (label, states))
            n = sum(len(s["comments"]) for s in rd["sheets"])
            check(n == expect_comments, "%s LO 往返后批注数 %d" % (label, n))
            rd["lo_xlsx"] = outs[0]
            yield ("xlsx", rd)
        else:
            z = zipfile.ZipFile(outs[0])
            c = z.read("content.xml").decode()
            if path.suffix == ".xlsm":
                mods = sorted(n for n in z.namelist() if n.startswith("Basic/VBAProject/") and not n.endswith("script-lb.xml"))
                check("Basic/VBAProject/Module1.xml" in mods, "%s LO 导入了 VBA 模块 %s" % (label, mods))
                print("   LO 导入的 VBA 模块:", mods)
            check(c.count("<office:annotation") == expect_comments, "%s ODS 批注数 %d" % (label, c.count("<office:annotation")))
            yield ("ods", c)


# ---------------------------------------------------------------------------
def main(argv=None):
    argv = argv if argv is not None else sys.argv[1:]
    sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
    from fmtkit.ooxml.xlsx import XlsxBuilder, XlsxCell, make_xlsx
    from fmtkit._selftest import xlsx as st
    from fmtkit.manifest import ManifestBuilder

    outdir = Path(argv[0] if argv else os.environ.get("FMTKIT_OUT", "/tmp/fmtkit_xlsx_check"))
    outdir.mkdir(parents=True, exist_ok=True)
    print("输出目录:", outdir)

    feat = run_feature_checks(outdir)

    # 自测样本
    mb = ManifestBuilder(outdir / "selftest", industry="finance-bank")
    st.run(mb, random.Random(20240520))
    mb.write()
    ledger_path = outdir / "selftest/xlsx/asset_ledger.xlsx"
    xlsm_path = outdir / "selftest/xlsx/monthly_report.xlsm"
    rd = read_xlsx(ledger_path.read_bytes())
    structural_checks("asset_ledger.xlsx", rd)
    rdm = read_xlsx(xlsm_path.read_bytes())
    structural_checks("monthly_report.xlsm", rdm, macro=True)
    sheets = {s["name"]: s for s in rd["sheets"]}
    check([s["state"] for s in rd["sheets"]] == ["visible", "visible", "hidden", "veryHidden"], "ledger 状态")
    b2 = st.build_ledger(random.Random(20240520))
    for name in ("资产清单", "汇总", "参数", "凭据"):
        compare_cells("ledger", sheets[name], b2.sheet(name).rows)
    check(len(sheets["资产清单"]["cells"]) >= 500 * 11, "大表 ≥500 行")
    txt = all_text(rd) + all_text(rdm)
    for e in mb.doc["files"]:
        for p in e["planted"]:
            check(p["value"] in txt, "planted %s 可被独立读取器抽出" % p["value"])
    print("   manifest 条目:", [(e["path"], e["features"]) for e in mb.doc["files"]])
    print("   xlsm vba_real:", "见 notes ->", mb.doc["files"][1].get("notes"))

    # LibreOffice
    if shutil.which("soffice"):
        list(lo_checks(outdir / "features.xlsx", outdir,
                       {"员工 表": ["张三", "2023-01-05", "12.34%"], "隐藏表": ["隐藏表的值"], "深度隐藏": ["VeryHidden#Pass"],
                        "Sheet'4": ["O'Brien"]},
                       ["第二个可见表"], ["visible", "hidden", "veryHidden", "visible"], 3))
        for kind, r in lo_checks(ledger_path, outdir,
                                 {"资产清单": ["ZC-00600", st.HIDDEN_ROW_SECRET, "srv-001.corp.example"],
                                  "汇总": ["2024 年 5 月资产汇总", "600"], "参数": [st.CONN_STRING.split(";")[0]],
                                  "凭据": [st.VERYHIDDEN_SECRET]},
                                 ["资产编号", "ZC-00001"], ["visible", "visible", "hidden", "veryHidden"], 2):
            if kind == "xlsx":
                s = {x["name"]: x for x in r["sheets"]}
                check(37 in s["资产清单"]["hidden_rows"], "LO 往返后隐藏行保留")
                check(11 in s["资产清单"]["hidden_cols"], "LO 往返后隐藏列保留")
                check(len(s["汇总"]["merges"]) == 2, "LO 往返后合并区保留")
                check(any(c[1].find(st.COMMENT_SECRET) >= 0 for c in s["资产清单"]["comments"].values()),
                      "LO 往返后批注内容保留")
                dn = {d["name"] for d in r["defined_names"]}
                check({"资产范围", "数据库连接", "备用口令"} <= dn, "LO 往返后定义名称 %s" % sorted(dn))
            else:
                check('table:visibility="collapse"' in r or 'table:visibility="filter"' in r, "ODS 隐藏行 / 列")
        list(lo_checks(xlsm_path, outdir, {"报表": ["svc_report", st.MACRO_SHEET_SECRET]}, ["宏执行账号"],
                       ["visible"], 0))
    else:
        print("（无 soffice，跳过 LibreOffice 验证）")

    # 大表计时
    print("[大表]")
    rng = random.Random(1)
    for n in (5000, 50000):
        rows = [["序号", "姓名", "部门", "日期", "金额", "比例", "布尔", "主机", "IP", "备注"]]
        base = _dt.date(2020, 1, 1)
        for i in range(n):
            rows.append([i + 1, "员工%05d" % (i % 3000), "部门%d" % (i % 17), base + _dt.timedelta(days=i % 2000),
                         round(rng.uniform(0, 1e6), 2), rng.random(), i % 3 == 0, "host-%d.example" % i,
                         "10.%d.%d.%d" % (i // 65536 % 256, i // 256 % 256, i % 256), "备注 %d" % rng.randrange(10 ** 6)])
        t0 = time.perf_counter()
        a = make_xlsx([{"name": "大表", "rows": rows, "freeze": "A2"}])
        dt_ = time.perf_counter() - t0
        print("   %d 行 × 10 列：%.2f 秒，%d 字节（%.2f MB），%.0f 字节/行" % (n, dt_, len(a.data), len(a.data) / 1048576,
                                                                 len(a.data) / n))
        check(dt_ < 10, "%d 行在 10 秒内" % n)
        if n == 5000:
            (outdir / "large_5000.xlsx").write_bytes(a.data)
            t0 = time.perf_counter()
            rdl = read_xlsx(a.data)
            check(len(rdl["sheets"][0]["cells"]) == 10 * 5001, "5000 行读回单元格数")
            compare_cells("large", rdl["sheets"][0], rows)
            print("   独立读取 5000 行：%.2f 秒；2MB 约可容纳 %d 行（本列构成）" % (time.perf_counter() - t0,
                                                                   2 * 1048576 * n // len(a.data)))
    if shutil.which("soffice"):
        rc, out = soffice(["--convert-to", "csv", str(outdir / "large_5000.xlsx")], outdir)
        lines = (outdir / "large_5000.csv").read_text(encoding="utf-8").splitlines()
        check(len(lines) == 5001, "LO 打开 5000 行大表，CSV %d 行" % len(lines))

    # 确定性
    print("[确定性]")
    b1, _ = feature_workbook()
    b2_, _ = feature_workbook()
    check(b1.build().data == b2_.build().data == feat.data, "features 两次字节一致")
    check(b1.build(macro=True).data == b2_.build(macro=True).data, "xlsm 两次字节一致")
    am = b1.build(macro=True, path=outdir / "features.xlsm")
    structural_checks("features.xlsm", read_xlsx(am.data), macro=True)
    mb2 = ManifestBuilder(outdir / "selftest2", industry="finance-bank")
    st.run(mb2, random.Random(20240520))
    for rel in ("xlsx/asset_ledger.xlsx", "xlsx/monthly_report.xlsm"):
        check((outdir / "selftest" / rel).read_bytes() == (outdir / "selftest2" / rel).read_bytes(),
              "自测 %s 两次字节一致" % rel)

    print("\n通过 %d 项，失败 %d 项" % (PASSES[0], len(FAILS)))
    for f in FAILS:
        print("  -", f)
    return 1 if FAILS else 0


if __name__ == "__main__":
    sys.exit(main())
