"""energy 各模块共用的小工具（只与本行业画像有关）。"""
from __future__ import annotations

import datetime as _dt
import io
import re
import zipfile

from fmtkit.common import Artifact, TEST_MARKER_LINE as MARK  # noqa: F401
from fmtkit.manifest import planted as P  # noqa: F401

# 跨模块共用的加密文件路径与口令（口令在别的文件里作为 credential 埋设）
FUEL_PDF = "燃料管理/北辰燃料2026年度电煤供应合同（加密）.pdf"
FUEL_PDF_PW = "BcFuel#2026-ht"
OVERHAUL_DOCX = "检修管理/1号机组A级检修总体计划（加密）.docx"
OVERHAUL_DOCX_PW = "Ovh#2026-Q3"


def with_data(art, data: bytes) -> Artifact:
    """同一份 Artifact 换掉文件字节（zip 后处理之后用），texts / meta / ext 原样保留。"""
    return Artifact(data=data, texts=list(art.texts), ext=art.ext, meta=dict(art.meta))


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


def staff_plants(staff, where, fields=("name", "mobile")):
    """按员工字典列表生成 planted（通讯录、排班表等名单类文件用）。"""
    out = []
    for s in staff:
        for f in fields:
            t = {"name": "person", "mobile": "phone", "email": "email", "id_card": "id_card", "dept": "department",
                 "account": "account", "ext": "phone"}[f]
            out.append(P(t, s[f], where))
    return out


def cjk_count(text: str) -> int:
    return len(re.findall(r"[\u4e00-\u9fff]", text))


# ---------------------------------------------------------------- zip 后处理
# 工具包的写入器不提供的两处结构（docx 两行表头、pptx 母版日期占位符）在生成脚本里对成品 zip 做确定性改写：
# 条目顺序、时间戳、压缩方式与属性全部沿用原文件，只有指定条目的内容变化。
def rezip(data: bytes, edit) -> bytes:
    """edit(name, body) -> 新内容（bytes）或 None（不改）。"""
    src = zipfile.ZipFile(io.BytesIO(data))
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as zf:
        for info in src.infolist():
            body = src.read(info.filename)
            new = edit(info.filename, body)
            if new is not None:
                body = new
            zi = zipfile.ZipInfo(info.filename, date_time=info.date_time)
            zi.compress_type = info.compress_type
            zi.create_system = info.create_system
            zi.external_attr = info.external_attr
            if info.compress_type == zipfile.ZIP_DEFLATED:
                zf.writestr(zi, body, compresslevel=6)
            else:
                zf.writestr(zi, body)
    return buf.getvalue()


_TBL = re.compile(r"<w:tbl>.*?</w:tbl>", re.S)
_TR = re.compile(r"<w:tr>.*?</w:tr>", re.S)


def _bold_row(row: str) -> str:
    def run(m):
        r = m.group(0)
        if "<w:rPr>" in r:
            if "<w:b" in r:
                return r
            return r.replace("<w:rPr>", "<w:rPr><w:b/>", 1)
        return r.replace("<w:r>", "<w:r><w:rPr><w:b/></w:rPr>", 1)
    row = re.sub(r"<w:r>.*?</w:r>", run, row, flags=re.S)
    row = row.replace("<w:tcPr>", '<w:tcPr><w:shd w:val="clear" w:color="auto" w:fill="D9D9D9"/>')
    return row.replace("<w:tr>", "<w:tr><w:trPr><w:tblHeader/></w:trPr>", 1)


def docx_repeat_header_rows(data: bytes, table_index: int = 0, rows: int = 2) -> bytes:
    """让 docx 中第 table_index 张表的前 rows 行都成为重复标题行（w:tblHeader），第 2 行起加粗、灰底。"""
    state = {}

    def edit(name, body):
        if name != "word/document.xml":
            return None
        xml = body.decode("utf-8")
        tables = list(_TBL.finditer(xml))
        if table_index >= len(tables):
            raise ValueError("docx 中没有第 %d 张表" % table_index)
        t = tables[table_index]
        tbl = t.group(0)
        trs = list(_TR.finditer(tbl))
        if len(trs) < rows:
            raise ValueError("表格只有 %d 行" % len(trs))
        new = tbl
        for k in range(1, rows):
            r = trs[k].group(0)
            new = new.replace(r, _bold_row(r), 1)
        state["done"] = True
        return (xml[:t.start()] + new + xml[t.end():]).encode("utf-8")

    out = rezip(data, edit)
    if not state.get("done"):
        raise ValueError("docx 中没有 word/document.xml")
    return out


def docx_header_row_count(data: bytes, table_index: int = 0) -> int:
    """自查用：第 N 张表开头连续带 w:tblHeader 的行数。"""
    xml = zipfile.ZipFile(io.BytesIO(data)).read("word/document.xml").decode("utf-8")
    tbl = list(_TBL.finditer(xml))[table_index].group(0)
    n = 0
    for tr in _TR.finditer(tbl):
        if "<w:tblHeader/>" in tr.group(0):
            n += 1
        else:
            break
    return n


def pptx_master_date(data: bytes, text: str) -> bytes:
    """把 pptx 母版 / 版式里的日期占位符文字改成指定日期（工具包写死为 2024/5/20，与 PptxBuilder(dt=…) 无关）。"""
    def edit(name, body):
        if not (name.startswith("ppt/slideMasters/") or name.startswith("ppt/slideLayouts/")):
            return None
        if b"2024/5/20" not in body:
            return None
        return body.replace("2024/5/20".encode("utf-8"), text.encode("utf-8"))
    return rezip(data, edit)
