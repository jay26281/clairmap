"""其他格式入口：SQLite、ODF（odt/ods/odp）、OFD、Visio（vsdx）、draw.io、RTF。

用法：
    from fmtkit import other
    other.make_sqlite(tables={...})
    other.make_odt([...]); other.make_ods([...]); other.make_odp([...])
    other.make_ofd(paragraphs=[...])
    other.make_vsdx(nodes=[...], edges=[...]); other.make_drawio(nodes=[...], edges=[...])
    other.make_rtf([...])

各函数的详细说明见对应子模块（sqlitefmt / odf / ofd / vsdx / drawio / rtf）与 docs/other.md。
"""
from __future__ import annotations

from .drawio import decode_drawio_diagram, make_drawio, normalize_diagram
from .odf import make_odp, make_ods, make_odt
from .ofd import make_ofd
from .rtf import make_rtf, rtf_escape
from .sqlitefmt import make_sqlite, sqlite_header_info
from .vsdx import make_vsdx

__all__ = [
    "make_sqlite", "sqlite_header_info",
    "make_odt", "make_ods", "make_odp",
    "make_ofd",
    "make_vsdx",
    "make_drawio", "normalize_diagram", "decode_drawio_diagram",
    "make_rtf", "rtf_escape",
]
