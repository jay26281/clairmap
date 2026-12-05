"""fmtkit 公共工具：确定性时间、Artifact 返回类型、XML 转义、确定性 zip 构建。"""
from __future__ import annotations

import datetime as _dt
import io
import zipfile
from dataclasses import dataclass, field
from pathlib import Path
from typing import Iterable, Optional, Union

from .conventions import TEST_MARKER, TEST_MARKER_LINE

# 全工具包统一的固定默认时间（本地时间，无时区；需要时区时按 +08:00 解释）
DEFAULT_DT = _dt.datetime(2024, 5, 20, 9, 30, 0)
DEFAULT_TZ = _dt.timezone(_dt.timedelta(hours=8))

PathLike = Union[str, Path]


@dataclass
class Artifact:
    """所有写入函数的统一返回值。

    data   文件字节
    texts  文件中实际出现的文本片段（供调用方填写 manifest / 核验埋设值）
    ext    推荐扩展名（不带点）
    meta   其他信息（如图片的 ocr_lines、证书指纹、口令等）
    """

    data: bytes
    texts: list = field(default_factory=list)
    ext: str = ""
    meta: dict = field(default_factory=dict)

    @property
    def text(self) -> str:
        return "\n".join(str(t) for t in self.texts)

    def save(self, path: PathLike) -> Path:
        p = Path(path)
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(self.data)
        return p

    def __bytes__(self) -> bytes:  # bytes(artifact)
        return self.data


def save(data: Union[bytes, Artifact], path: Optional[PathLike]) -> Optional[Path]:
    """若给了 path 就写盘并返回路径。"""
    if path is None:
        return None
    b = data.data if isinstance(data, Artifact) else data
    p = Path(path)
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_bytes(b)
    return p


# ---------------------------------------------------------------------------
# 时间格式
# ---------------------------------------------------------------------------

def as_dt(dt: Optional[_dt.datetime]) -> _dt.datetime:
    return DEFAULT_DT if dt is None else dt


def w3cdtf(dt: Optional[_dt.datetime] = None) -> str:
    """OOXML core.xml 用的 W3CDTF（UTC，Z 结尾）。naive 时间按 +08:00 解释。"""
    dt = as_dt(dt)
    if dt.tzinfo is None:
        dt = dt.replace(tzinfo=DEFAULT_TZ)
    return dt.astimezone(_dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def iso_local(dt: Optional[_dt.datetime] = None) -> str:
    return as_dt(dt).replace(tzinfo=None).strftime("%Y-%m-%dT%H:%M:%S")


def rfc2822(dt: Optional[_dt.datetime] = None) -> str:
    import email.utils
    dt = as_dt(dt)
    if dt.tzinfo is None:
        dt = dt.replace(tzinfo=DEFAULT_TZ)
    return email.utils.format_datetime(dt)


def pdf_date(dt: Optional[_dt.datetime] = None) -> str:
    dt = as_dt(dt)
    if dt.tzinfo is None:
        dt = dt.replace(tzinfo=DEFAULT_TZ)
    off = dt.utcoffset() or _dt.timedelta(0)
    mins = int(off.total_seconds() // 60)
    sign = "+" if mins >= 0 else "-"
    mins = abs(mins)
    return "D:%s%s%02d'%02d'" % (dt.strftime("%Y%m%d%H%M%S"), sign, mins // 60, mins % 60)


def zip_dt(dt: Optional[_dt.datetime] = None) -> tuple:
    dt = as_dt(dt)
    y = max(1980, dt.year)
    return (y, dt.month, dt.day, dt.hour, dt.minute, dt.second - dt.second % 2)


def filetime(dt: Optional[_dt.datetime] = None) -> int:
    """Windows FILETIME（100ns，自 1601-01-01 UTC）。naive 按 +08:00。"""
    dt = as_dt(dt)
    if dt.tzinfo is None:
        dt = dt.replace(tzinfo=DEFAULT_TZ)
    epoch = _dt.datetime(1601, 1, 1, tzinfo=_dt.timezone.utc)
    return int((dt - epoch).total_seconds()) * 10_000_000


# ---------------------------------------------------------------------------
# XML
# ---------------------------------------------------------------------------

def xml_escape(s: str) -> str:
    s = str(s)
    s = "".join(ch for ch in s if ch in "\t\n\r" or ord(ch) >= 0x20)
    return s.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")


def xml_attr(s: str) -> str:
    return xml_escape(s).replace('"', "&quot;").replace("\n", "&#10;").replace("\r", "&#13;").replace("\t", "&#9;")


XML_DECL = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\r\n'


# ---------------------------------------------------------------------------
# 确定性 zip
# ---------------------------------------------------------------------------

class ZipBuilder:
    """按添加顺序写条目、固定时间、固定属性的 zip 构建器。

    zb = ZipBuilder(dt)
    zb.add("mimetype", b"...", compress=False)
    zb.add("content.xml", "<xml/>")
    data = zb.bytes()
    """

    def __init__(self, dt: Optional[_dt.datetime] = None, compresslevel: int = 6):
        self.dt = zip_dt(dt)
        self.level = compresslevel
        self.entries: list = []

    def add(self, name: str, data: Union[bytes, str], compress: bool = True,
            dt: Optional[_dt.datetime] = None, raw_name: Optional[bytes] = None) -> None:
        if isinstance(data, str):
            data = data.encode("utf-8")
        self.entries.append((name, data, compress, zip_dt(dt) if dt else self.dt))

    def names(self) -> list:
        return [e[0] for e in self.entries]

    def bytes(self) -> bytes:
        buf = io.BytesIO()
        with zipfile.ZipFile(buf, "w") as zf:
            for name, data, compress, dtt in self.entries:
                zi = zipfile.ZipInfo(name, date_time=dtt)
                zi.compress_type = zipfile.ZIP_DEFLATED if compress else zipfile.ZIP_STORED
                zi.create_system = 0
                zi.external_attr = 0
                if compress:
                    zf.writestr(zi, data, compresslevel=self.level)
                else:
                    zf.writestr(zi, data)
        return buf.getvalue()


def marker_text(extra: str = "") -> str:
    return TEST_MARKER_LINE + (" " + extra if extra else "")


__all__ = [
    "Artifact", "save", "DEFAULT_DT", "DEFAULT_TZ", "w3cdtf", "iso_local", "rfc2822", "pdf_date",
    "zip_dt", "filetime", "xml_escape", "xml_attr", "XML_DECL", "ZipBuilder", "TEST_MARKER",
    "TEST_MARKER_LINE", "marker_text",
]
