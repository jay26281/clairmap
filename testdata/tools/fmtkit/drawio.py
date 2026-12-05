"""draw.io / diagrams.net 文件（.drawio）写入器，以及 drawio 与 vsdx 共用的“图”描述规范化。

文件结构（默认不压缩）：
  <mxfile host=... agent=... version=... modified=... type="device">
    <diagram id=... name=...>
      <mxGraphModel ...><root>
        <mxCell id="0"/><mxCell id="1" parent="0"/>
        <mxCell id="节点id" value="主机名&lt;br&gt;IP" style="...;html=1;" vertex="1" parent="1">
          <mxGeometry x= y= width= height= as="geometry"/></mxCell>
        <object id=... label=... 自定义属性...><mxCell vertex="1" .../></object>   （带属性的节点）
        <mxCell id=... edge="1" source=... target=... parent="1"><mxGeometry relative="1" as="geometry"/></mxCell>
      </root></mxGraphModel>
    </diagram>
  </mxfile>
compressed=True 时 diagram 内容为 drawio 的压缩写法：base64(raw-deflate(encodeURIComponent(xml)))。

图描述（坐标单位为像素，原点在左上角，y 向下；drawio 与 vsdx 共用）：
  nodes: [{"id": str, "label": str（\\n 分行）, "x", "y", "w", "h"（可省略，省略时自动网格排布）,
           "shape": "rect"|"rounded"|"ellipse"|"zone"|"text", "fill": "#RRGGBB", "stroke": "#RRGGBB",
           "props": {属性名: 值}, "tooltip": str}]
  edges: [{"id": str（可省）, "source": 节点id（或 "from"）, "target": 节点id（或 "to"）, "label": str,
           "arrow": bool（默认 False）, "dashed": bool, "props": {...}}]
"""
from __future__ import annotations

import base64
import datetime as _dt
import hashlib
import html
import math
import urllib.parse
import zlib
from typing import Optional, Sequence

from .common import Artifact, DEFAULT_DT, DEFAULT_TZ, TEST_MARKER_LINE, save, xml_attr

__all__ = ["make_drawio", "normalize_diagram", "decode_drawio_diagram"]

DEFAULT_NODE_W = 140
DEFAULT_NODE_H = 60


def normalize_diagram(nodes: Sequence[dict], edges: Sequence[dict] = (), *, cols: Optional[int] = None,
                      origin: tuple = (40, 40), spacing: tuple = (200, 130)) -> tuple:
    """规范化节点与连线：补默认尺寸、自动网格坐标、edge 的 source/target、确定性 id。

    参数：nodes / edges 见模块说明；cols 自动排布的列数（默认 ceil(sqrt(需排布节点数))）；
          origin 网格起点像素；spacing 网格间距像素。
    返回：(nodes, edges) 两个新列表（dict 已复制，字段齐全）。
    """
    out_nodes = []
    ids = set()
    auto = [n for n in nodes if n.get("x") is None or n.get("y") is None]
    ncols = cols or max(1, int(math.ceil(math.sqrt(len(auto) or 1))))
    k = 0
    for i, n in enumerate(nodes):
        d = dict(n)
        nid = str(d.get("id") or "n%d" % (i + 1))
        if nid in ("0", "1"):
            raise ValueError("节点 id 不能是 '0' 或 '1'（保留给 drawio 根单元）")
        if nid in ids:
            raise ValueError("节点 id 重复：%s" % nid)
        ids.add(nid)
        d["id"] = nid
        d["label"] = "" if d.get("label") is None else str(d.get("label"))
        d["shape"] = d.get("shape") or "rect"
        d["w"] = float(d.get("w") or (DEFAULT_NODE_W if d["shape"] != "zone" else 400))
        d["h"] = float(d.get("h") or (DEFAULT_NODE_H if d["shape"] != "zone" else 300))
        if d.get("x") is None or d.get("y") is None:
            r, c = divmod(k, ncols)
            d["x"] = float(origin[0] + c * spacing[0])
            d["y"] = float(origin[1] + r * spacing[1])
            k += 1
        d["x"] = float(d["x"])
        d["y"] = float(d["y"])
        d["props"] = dict(d.get("props") or {})
        out_nodes.append(d)
    out_edges = []
    eids = set()
    for i, e in enumerate(edges):
        d = dict(e)
        d["source"] = str(d.get("source", d.get("from")))
        d["target"] = str(d.get("target", d.get("to")))
        for end in ("source", "target"):
            if d[end] not in ids:
                raise ValueError("连线 %d 的 %s 节点不存在：%s" % (i, end, d[end]))
        eid = str(d.get("id") or "e%d" % (i + 1))
        if eid in ids or eid in eids or eid in ("0", "1"):
            raise ValueError("连线 id 冲突：%s" % eid)
        eids.add(eid)
        d["id"] = eid
        d["label"] = "" if d.get("label") is None else str(d.get("label"))
        d["props"] = dict(d.get("props") or {})
        out_edges.append(d)
    return out_nodes, out_edges


_SHAPE_STYLE = {
    "rect": "rounded=0;whiteSpace=wrap;html=1;",
    "rounded": "rounded=1;whiteSpace=wrap;html=1;",
    "ellipse": "ellipse;whiteSpace=wrap;html=1;",
    "zone": "rounded=0;whiteSpace=wrap;html=1;dashed=1;fillColor=none;verticalAlign=top;align=left;spacingLeft=8;",
    "text": "text;html=1;strokeColor=none;fillColor=none;align=left;verticalAlign=middle;whiteSpace=wrap;",
}


def _html_label(label: str) -> str:
    return "<br>".join(html.escape(line, quote=False) for line in label.split("\n"))


def _uid(seed: str, n: int = 20) -> str:
    alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
    h = hashlib.sha256(seed.encode("utf-8")).digest()
    return "".join(alphabet[b % 64] for b in h[:n])


def _prop_name(k: str) -> str:
    k = str(k)
    if k and (k[0].isalpha() or k[0] == "_") and all(c.isalnum() or c in "_-." for c in k) \
            and k.lower()[:3] != "xml" and k not in ("id", "label", "placeholders"):
        return k
    raise ValueError("drawio 自定义属性名须为合法 XML 名称（字母/汉字/下划线开头，不含冒号与空格，且不是 id/label/placeholders）：%r" % k)


def decode_drawio_diagram(s: str) -> str:
    """把 drawio 压缩的 diagram 内容（base64 + raw deflate + URL 编码）还原成 mxGraphModel XML。"""
    raw = zlib.decompress(base64.b64decode(s), -15)
    return urllib.parse.unquote(raw.decode("ascii"))


def _graph_xml(nodes, edges, texts, page_w, page_h, grid) -> str:
    out = ['<mxGraphModel dx="%d" dy="%d" grid="%d" gridSize="10" guides="1" tooltips="1" connect="1" arrows="1" '
           'fold="1" page="1" pageScale="1" pageWidth="%d" pageHeight="%d" math="0" shadow="0"><root>'
           % (page_w, page_h, 1 if grid else 0, page_w, page_h),
           '<mxCell id="0"/><mxCell id="1" parent="0"/>']
    for n in nodes:
        style = _SHAPE_STYLE.get(n["shape"], _SHAPE_STYLE["rect"])
        if n.get("fill"):
            style += "fillColor=%s;" % n["fill"]
        if n.get("stroke"):
            style += "strokeColor=%s;" % n["stroke"]
        if n.get("style"):
            style = str(n["style"])
        label = _html_label(n["label"]) if "html=1" in style else n["label"]
        for line in n["label"].split("\n"):
            texts.add(line)
        geo = '<mxGeometry x="%s" y="%s" width="%s" height="%s" as="geometry"/>' % tuple(
            _n(v) for v in (n["x"], n["y"], n["w"], n["h"]))
        if n["props"] or n.get("tooltip"):
            attrs = ['label="%s"' % xml_attr(label)]
            if n.get("tooltip"):
                attrs.append('tooltip="%s"' % xml_attr(n["tooltip"]))
                texts.add(n["tooltip"])
            for k, v in n["props"].items():
                attrs.append('%s="%s"' % (_prop_name(k), xml_attr(v)))
                texts.add(k)
                texts.add(v)
            attrs.append('id="%s"' % xml_attr(n["id"]))
            out.append('<object %s><mxCell style="%s" vertex="1" parent="1">%s</mxCell></object>'
                       % (" ".join(attrs), xml_attr(style), geo))
        else:
            out.append('<mxCell id="%s" value="%s" style="%s" vertex="1" parent="1">%s</mxCell>'
                       % (xml_attr(n["id"]), xml_attr(label), xml_attr(style), geo))
    for e in edges:
        style = "edgeStyle=orthogonalEdgeStyle;rounded=0;orthogonalLoop=1;jettySize=auto;html=1;"
        style += "endArrow=classic;" if e.get("arrow") else "endArrow=none;"
        if e.get("dashed"):
            style += "dashed=1;"
        label = _html_label(e["label"])
        for line in e["label"].split("\n"):
            texts.add(line)
        geo = '<mxGeometry relative="1" as="geometry"/>'
        if e["props"]:
            attrs = ['label="%s"' % xml_attr(label)]
            for k, v in e["props"].items():
                attrs.append('%s="%s"' % (_prop_name(k), xml_attr(v)))
                texts.add(k)
                texts.add(v)
            attrs.append('id="%s"' % xml_attr(e["id"]))
            out.append('<object %s><mxCell style="%s" edge="1" parent="1" source="%s" target="%s">%s</mxCell></object>'
                       % (" ".join(attrs), xml_attr(style), xml_attr(e["source"]), xml_attr(e["target"]), geo))
        else:
            out.append('<mxCell id="%s" value="%s" style="%s" edge="1" parent="1" source="%s" target="%s">%s</mxCell>'
                       % (xml_attr(e["id"]), xml_attr(label), xml_attr(style), xml_attr(e["source"]),
                          xml_attr(e["target"]), geo))
    out.append("</root></mxGraphModel>")
    return "".join(out)


def _n(v: float) -> str:
    v = float(v)
    return str(int(v)) if v == int(v) else ("%.2f" % v).rstrip("0").rstrip(".")


class _Texts(list):
    def add(self, s) -> None:
        if s is None:
            return
        s = str(s)
        if s.strip() and s not in self:
            self.append(s)


def make_drawio(nodes: Optional[Sequence[dict]] = None, edges: Sequence[dict] = (), *,
                pages: Optional[Sequence[dict]] = None, name: str = "第 1 页",
                host: str = "fmtkit", agent: str = "fmtkit/0.1.0", version: str = "24.7.17",
                dt: Optional[_dt.datetime] = None, compressed: bool = False, grid: bool = True,
                marker: bool = True, path=None) -> Artifact:
    """生成 draw.io 图文件（.drawio）。

    参数：
      nodes / edges   单页图的节点与连线（见模块说明）；与 pages 二选一
      pages           多页：[{"name": 页名, "nodes": [...], "edges": [...]}, ...]，每页一个 <diagram>
      name            单页时的页名
      host / agent / version   <mxfile> 的 host、agent、version 属性
      dt              <mxfile modified="..."> 时间（默认 DEFAULT_DT，按 +08:00 转为 UTC）
      compressed      True 时 diagram 内容用 drawio 压缩写法（默认 False：明文 mxGraphModel）
      grid            mxGraphModel 的 grid 属性
      marker          True 时在第一页左下方加一个写有测试标记的文本节点
      path            给出时同时写盘

    返回：Artifact(ext="drawio")，texts 含所有节点 / 连线标签（按行）、自定义属性名与值、页名；
          meta["pages"] 含每页规范化后的 nodes / edges 与 diagram_id。
    """
    if (nodes is None) == (pages is None):
        raise ValueError("nodes 与 pages 必须且只能给一个")
    if pages is None:
        pages = [{"name": name, "nodes": nodes, "edges": edges}]
    dt = dt or DEFAULT_DT
    mod = (dt if dt.tzinfo else dt.replace(tzinfo=DEFAULT_TZ)).astimezone(_dt.timezone.utc)
    texts = _Texts()
    diagrams = []
    meta_pages = []
    for pi, pg in enumerate(pages):
        ns, es = normalize_diagram(pg.get("nodes") or [], pg.get("edges") or [])
        if marker and pi == 0:
            maxy = max([n["y"] + n["h"] for n in ns] + [40])
            mid = "test-sample-marker"
            while any(n["id"] == mid for n in ns):
                mid += "_"
            ns.append({"id": mid, "label": TEST_MARKER_LINE, "shape": "text", "x": 40.0, "y": maxy + 30,
                       "w": 360.0, "h": 30.0, "props": {}})
        pname = str(pg.get("name") or "第 %d 页" % (pi + 1))
        texts.add(pname)
        maxx = max([n["x"] + n["w"] for n in ns] + [0])
        maxy = max([n["y"] + n["h"] for n in ns] + [0])
        pw = max(1169, int(math.ceil(maxx + 40)))
        ph = max(827, int(math.ceil(maxy + 40)))
        gx = _graph_xml(ns, es, texts, pw, ph, grid)
        did = _uid("diagram|%d|%s" % (pi, pname))
        if compressed:
            enc = urllib.parse.quote(gx, safe="-_.!~*'()")
            co = zlib.compressobj(9, zlib.DEFLATED, -15)
            payload = base64.b64encode(co.compress(enc.encode("ascii")) + co.flush()).decode("ascii")
            diagrams.append('<diagram id="%s" name="%s">%s</diagram>' % (did, xml_attr(pname), payload))
        else:
            diagrams.append('<diagram id="%s" name="%s">%s</diagram>' % (did, xml_attr(pname), gx))
        meta_pages.append({"name": pname, "diagram_id": did, "nodes": ns, "edges": es})
    # 压缩时正文不可直接检索，额外放一个 XML 注释作为测试标记（drawio 读取时忽略注释）
    note = ("<!-- %s -->" % TEST_MARKER_LINE) if (compressed and marker) else ""
    xml = ('<mxfile host="%s" modified="%s" agent="%s" etag="%s" version="%s" type="device"%s>%s%s</mxfile>\n'
           % (xml_attr(host), mod.strftime("%Y-%m-%dT%H:%M:%S.000Z"), xml_attr(agent),
              _uid("etag|" + "".join(diagrams)), xml_attr(version),
              ' compressed="true"' if compressed else "", note, "".join(diagrams)))
    art = Artifact(data=xml.encode("utf-8"), texts=list(texts), ext="drawio",
                   meta={"pages": meta_pages, "compressed": compressed})
    save(art, path)
    return art
