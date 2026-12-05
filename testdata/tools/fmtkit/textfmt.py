"""textfmt：按指定编码 / BOM / 换行写文本，以及常见文本格式的确定性便捷函数。

只依赖 Python 标准库；同样输入两次调用得到字节完全相同的输出。

编码（encoding 参数，大小写与下划线不敏感）：
    "utf-8"      无 BOM
    "utf-8-sig"  UTF-8 + BOM（EF BB BF）
    "gbk"        GBK（别名 cp936）；不能带 BOM
    "gb18030"    GB18030；不能带 BOM
    "utf-16-le"  UTF-16LE + BOM（FF FE），Windows 记事本"Unicode"
    "utf-16-be"  UTF-16BE + BOM（FE FF）
    其他 Python 编解码器名（如 "big5"、"latin-1"）按原样使用、不带 BOM。
换行：crlf=True 用 "\\r\\n"，否则 "\\n"；输入文本里的 \\r\\n / \\r / \\n 先统一。

常见格式：
    write_text / write_csv / write_tsv / write_json / write_jsonl / write_yaml / write_xml /
    write_ini / write_conf / write_properties / write_env / write_log / write_md / write_sql
辅助：
    encode_text / decode_text / normalize_newlines / yaml_dump / yaml_scalar / xml_serialize

运维与开发类配置（rdp、ovpn、WireGuard、网络设备配置、.reg、plist、ipynb、HAR、Postman、
OpenAPI、Terraform、Xshell、SecureCRT、MobaXterm、FinalShell、Navicat ……）在 fmtkit.opsfmt 中实现，
并在本模块重新导出（from fmtkit.textfmt import write_rdp 等价于 from fmtkit.opsfmt import write_rdp）。

每个 write_* 函数返回 fmtkit.common.Artifact：
    data   文件字节
    texts  文件中实际出现的文本片段（业务值、口令、密文、测试标记……）
    ext    推荐扩展名（不带点）
    meta   {"encoding", "bom", "newline", ...} 以及格式相关的附加信息
可选参数 path=... 时同时写盘。
"""
from __future__ import annotations

import codecs
import csv
import datetime as _dt
import io
import json
import math
import re
from typing import Any, Iterable, Mapping, Optional, Sequence, Union

from .common import Artifact, TEST_MARKER, TEST_MARKER_LINE, as_dt, save, xml_attr, xml_escape

__all__ = [
    # 编码核心
    "ENCODINGS", "BOMS", "norm_encoding", "normalize_newlines", "encode_text", "decode_text",
    "ensure_marker", "make_artifact",
    # 常见格式
    "write_text", "write_csv", "write_tsv", "write_json", "write_jsonl", "json_strings",
    "yaml_scalar", "yaml_dump", "write_yaml", "xml_serialize", "write_xml", "write_ini",
    "write_conf", "properties_escape", "write_properties", "env_quote", "write_env", "write_log",
    "write_md", "sql_literal", "sql_ident", "write_sql",
]

# 本模块显式支持并测试过的编码
ENCODINGS = ("utf-8", "utf-8-sig", "gbk", "gb18030", "utf-16-le", "utf-16-be")
BOMS = {"utf-8": codecs.BOM_UTF8, "utf-16-le": codecs.BOM_UTF16_LE, "utf-16-be": codecs.BOM_UTF16_BE}

_ALIASES = {
    "utf8": "utf-8", "utf-8": "utf-8", "u8": "utf-8",
    "utf-8-sig": "utf-8-sig", "utf8-sig": "utf-8-sig", "utf-8-bom": "utf-8-sig", "utf8bom": "utf-8-sig",
    "gbk": "gbk", "cp936": "gbk", "ms936": "gbk",
    "gb18030": "gb18030",
    "utf-16-le": "utf-16-le", "utf-16le": "utf-16-le", "utf16le": "utf-16-le", "utf-16": "utf-16-le",
    "utf16": "utf-16-le", "unicode": "utf-16-le", "ucs-2": "utf-16-le",
    "utf-16-be": "utf-16-be", "utf-16be": "utf-16-be", "utf16be": "utf-16-be",
}


# ---------------------------------------------------------------------------
# 编码核心
# ---------------------------------------------------------------------------

def norm_encoding(encoding: str) -> str:
    """规范化编码名。

    encoding  任意写法的编码名（"UTF8"、"utf_16_le"、"cp936"……）
    返回      ENCODINGS 中的规范名；不认识的名字经 codecs.lookup 校验后原样（小写）返回。
    注意："utf-16" 被解释为 "utf-16-le"（带 BOM），与 Windows 记事本的 "Unicode" 一致。
    """
    e = str(encoding).strip().lower().replace("_", "-")
    if e in _ALIASES:
        return _ALIASES[e]
    codecs.lookup(e)  # 不存在时抛 LookupError
    return e


def _codec_and_bom(encoding: str, bom: Optional[bool]):
    enc = norm_encoding(encoding)
    if enc == "utf-8-sig":
        base, default_bom = "utf-8", True
    elif enc in ("utf-16-le", "utf-16-be"):
        base, default_bom = enc, True
    else:
        base, default_bom = enc, False
    use_bom = default_bom if bom is None else bool(bom)
    if use_bom and base not in BOMS:
        raise ValueError("编码 %s 不能带 BOM" % enc)
    return enc, base, use_bom


def normalize_newlines(text: str, newline: str = "\n") -> str:
    """把 text 中的 \\r\\n、\\r、\\n 统一成 newline（"\\n" 或 "\\r\\n"）。"""
    t = str(text).replace("\r\n", "\n").replace("\r", "\n")
    return t if newline == "\n" else t.replace("\n", newline)


def encode_text(text: str, encoding: str = "utf-8", crlf: bool = False, bom: Optional[bool] = None,
                errors: str = "strict") -> bytes:
    """把文本编码成字节。

    text      文本（换行会被统一）
    encoding  见模块说明；"utf-8-sig"/"utf-16-le"/"utf-16-be" 默认带 BOM
    crlf      True 用 CRLF 换行，False 用 LF
    bom       None 按编码默认；True/False 强制（GBK/GB18030 不允许 True）
    errors    编码错误处理，默认 strict（字符无法编码时抛 UnicodeEncodeError）
    返回      bytes
    """
    _, base, use_bom = _codec_and_bom(encoding, bom)
    body = normalize_newlines(text, "\r\n" if crlf else "\n").encode(base, errors)
    return (BOMS[base] if use_bom else b"") + body


def decode_text(data: bytes, encoding: Optional[str] = None) -> str:
    """按 BOM（优先）或给定编码解码字节；无 BOM 且未给编码时依次尝试 utf-8、gb18030。

    data      字节
    encoding  可选编码名
    返回      str（不含 BOM）
    """
    for bom_bytes, enc in ((codecs.BOM_UTF8, "utf-8"), (codecs.BOM_UTF16_LE, "utf-16-le"),
                           (codecs.BOM_UTF16_BE, "utf-16-be")):
        if data.startswith(bom_bytes):
            return data[len(bom_bytes):].decode(enc)
    if encoding:
        _, base, _ = _codec_and_bom(encoding, False)
        return data.decode(base)
    try:
        return data.decode("utf-8")
    except UnicodeDecodeError:
        return data.decode("gb18030")


def ensure_marker(text: str, prefix: str = "", suffix: str = "") -> str:
    """若 text 中没有测试标记 TEST_MARKER，则在开头加一行 prefix + TEST_MARKER_LINE + suffix。"""
    if TEST_MARKER in text:
        return text
    return prefix + TEST_MARKER_LINE + suffix + "\n" + text


def _uniq(items: Iterable) -> list:
    out, seen = [], set()
    for it in items:
        if it is None or isinstance(it, bool):
            continue
        s = str(it)
        if not s.strip() or s in seen:
            continue
        seen.add(s)
        out.append(s)
    return out


def make_artifact(text: str, *, texts: Iterable = (), ext: str = "txt", encoding: str = "utf-8",
                  crlf: bool = False, bom: Optional[bool] = None, path=None, meta: Optional[dict] = None,
                  require_marker: bool = True, errors: str = "strict") -> Artifact:
    """（供本模块与 opsfmt 内部及高级调用方使用）把最终文本编码成 Artifact。

    text            完整文本
    texts           业务文本片段；测试标记会自动补进 texts
    ext             扩展名
    encoding/crlf/bom/errors  见 encode_text
    path            给出时同时写盘
    meta            附加 meta（会再加入 encoding/bom/newline）
    require_marker  True 时若文本中缺少 TEST_MARKER 抛 ValueError
    """
    if require_marker and TEST_MARKER not in text:
        raise ValueError("输出缺少测试标记 %s" % TEST_MARKER)
    enc, base, use_bom = _codec_and_bom(encoding, bom)
    data = encode_text(text, encoding, crlf, bom, errors)
    ts = list(texts)
    if TEST_MARKER_LINE in text:
        ts.append(TEST_MARKER_LINE)
    elif TEST_MARKER in text:
        ts.append(TEST_MARKER)
    m = {"encoding": enc, "bom": use_bom, "newline": "CRLF" if crlf else "LF"}
    if meta:
        m.update(meta)
    art = Artifact(data=data, texts=_uniq(ts), ext=ext, meta=m)
    save(art, path)
    return art


# ---------------------------------------------------------------------------
# 纯文本
# ---------------------------------------------------------------------------

def write_text(text: str, *, encoding: str = "utf-8", crlf: bool = False, bom: Optional[bool] = None,
               marker: bool = True, marker_prefix: str = "", ext: str = "txt", path=None) -> Artifact:
    """按指定编码写纯文本。

    text           正文
    encoding       "utf-8" / "utf-8-sig" / "gbk" / "gb18030" / "utf-16-le"（带 BOM）/ "utf-16-be" ……
    crlf           True 时用 CRLF 换行
    bom            None 按编码默认；True/False 强制
    marker         True 时若正文没有 TEST_MARKER，在首行加 marker_prefix + TEST_MARKER_LINE
                   （目标编码无法表示该行时，如 big5 / latin-1，改用纯 ASCII 的 TEST_MARKER）
    marker_prefix  标记行前缀（如 "# "、"// "、"REM "）
    ext            扩展名（默认 txt）
    path           可选，写盘路径
    返回           Artifact；texts = [正文中每个非空行]；meta 含 encoding/bom/newline
    例：
        write_text("口令：Fake@2024", encoding="gbk", crlf=True)
    """
    t = normalize_newlines(text)
    if marker and TEST_MARKER not in t:
        line = TEST_MARKER_LINE
        try:
            line.encode(_codec_and_bom(encoding, False)[1])
        except UnicodeEncodeError:  # 如 big5 / latin-1 无法编码标记行中的简体字，退回纯 ASCII 标记
            line = TEST_MARKER
        t = marker_prefix + line + "\n" + t
    return make_artifact(t, texts=[ln.strip() for ln in t.split("\n")], ext=ext, encoding=encoding,
                         crlf=crlf, bom=bom, path=path, require_marker=marker)


# ---------------------------------------------------------------------------
# CSV / TSV
# ---------------------------------------------------------------------------

def _cell(v: Any) -> str:
    if v is None:
        return ""
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, _dt.datetime):
        return v.strftime("%Y-%m-%d %H:%M:%S")
    if isinstance(v, _dt.date):
        return v.strftime("%Y-%m-%d")
    return str(v)


def write_csv(rows: Iterable[Sequence], *, header: Optional[Sequence] = None, delimiter: str = ",",
              encoding: str = "utf-8-sig", crlf: bool = True, bom: Optional[bool] = None,
              marker: Optional[str] = "comment", quote_all: bool = False, ext: Optional[str] = None,
              path=None) -> Artifact:
    """写 CSV（RFC 4180 风格，csv 模块负责引号转义）。

    rows       行序列，每行是单元格序列（None→空，bool→true/false，datetime→"YYYY-MM-DD HH:MM:SS"）
    header     可选表头行
    delimiter  分隔符（TSV 用 "\\t"）
    encoding   默认 "utf-8-sig"（Excel 直接打开不乱码）；中文 Windows Excel 也可用 "gbk"
    crlf       默认 True（RFC 4180 规定 CRLF）
    marker     "comment"：首行写 "# " + TEST_MARKER_LINE；"row"：末尾追加一行只有标记的记录；
               None：调用方保证数据里已有标记（否则抛 ValueError）
    quote_all  True 时每个单元格都加引号
    ext        扩展名，默认按分隔符取 csv/tsv
    返回       Artifact；texts = 所有非空单元格 + 标记；meta["rows"] 为数据行数
    """
    buf = io.StringIO()
    w = csv.writer(buf, delimiter=delimiter, lineterminator="\n",
                   quoting=csv.QUOTE_ALL if quote_all else csv.QUOTE_MINIMAL)
    texts: list = []
    if marker == "comment":
        w.writerow(["# " + TEST_MARKER_LINE])
    n = 0
    if header is not None:
        w.writerow([_cell(c) for c in header])
        texts += [_cell(c) for c in header]
    for r in rows:
        cells = [_cell(c) for c in r]
        texts += cells
        w.writerow(cells)
        n += 1
    if marker == "row":
        w.writerow([TEST_MARKER_LINE])
    text = buf.getvalue()
    if ext is None:
        ext = "tsv" if delimiter == "\t" else "csv"
    return make_artifact(text, texts=texts, ext=ext, encoding=encoding, crlf=crlf, bom=bom, path=path,
                         meta={"rows": n, "delimiter": delimiter})


def write_tsv(rows: Iterable[Sequence], *, header: Optional[Sequence] = None, encoding: str = "utf-8",
              crlf: bool = False, **kw) -> Artifact:
    """写 TSV（制表符分隔）；参数同 write_csv，默认 UTF-8 无 BOM、LF。"""
    return write_csv(rows, header=header, delimiter="\t", encoding=encoding, crlf=crlf, **kw)


# ---------------------------------------------------------------------------
# JSON
# ---------------------------------------------------------------------------

def _json_default(o):
    if isinstance(o, (_dt.datetime, _dt.date)):
        return o.isoformat()
    if isinstance(o, bytes):
        import base64
        return base64.b64encode(o).decode("ascii")
    raise TypeError("不能序列化为 JSON：%r" % type(o))


def json_strings(obj: Any, keys: bool = True) -> list:
    """递归收集 JSON 兼容对象中的字符串（键与值）及数字（转成字符串），用于 Artifact.texts。"""
    out: list = []

    def walk(o):
        if isinstance(o, dict):
            for k, v in o.items():
                if keys:
                    out.append(str(k))
                walk(v)
        elif isinstance(o, (list, tuple)):
            for v in o:
                walk(v)
        elif isinstance(o, bool) or o is None:
            return
        elif isinstance(o, (int, float)):
            out.append(json.dumps(o))
        elif isinstance(o, (_dt.datetime, _dt.date)):
            out.append(o.isoformat())
        elif isinstance(o, str):
            out.append(o)
    walk(obj)
    return out


def _with_marker_key(obj: Any, marker_key: str) -> Any:
    probe = json.dumps(obj, ensure_ascii=False, default=_json_default)
    if TEST_MARKER in probe:
        return obj
    if isinstance(obj, dict):
        d = {marker_key: TEST_MARKER_LINE}
        d.update(obj)
        return d
    raise ValueError("顶层不是对象，无法自动加测试标记；请在数据中放入 TEST_MARKER_LINE")


def write_json(obj: Any, *, indent: Optional[int] = 2, ensure_ascii: bool = False, sort_keys: bool = False,
               marker_key: str = "_comment", encoding: str = "utf-8", crlf: bool = False,
               bom: Optional[bool] = None, ext: str = "json", path=None) -> Artifact:
    """写 JSON（键顺序按插入顺序，输出确定）。

    obj           JSON 兼容对象（datetime→ISO 字符串，bytes→base64）
    indent        缩进；None 为紧凑单行
    ensure_ascii  True 时非 ASCII 转 \\uXXXX（此时 texts 仍给出原文字符串）
    sort_keys     是否按键排序
    marker_key    若 obj 中没有测试标记且顶层为 dict，则在最前面插入 {marker_key: TEST_MARKER_LINE}
    encoding/crlf/bom  见 encode_text
    返回          Artifact；texts = 所有字符串键、值与数字
    """
    obj = _with_marker_key(obj, marker_key)
    s = json.dumps(obj, indent=indent, ensure_ascii=ensure_ascii, sort_keys=sort_keys,
                   default=_json_default) + "\n"
    texts = json_strings(json.loads(s))
    return make_artifact(s, texts=texts, ext=ext, encoding=encoding, crlf=crlf, bom=bom, path=path)


def write_jsonl(records: Iterable[Any], *, marker_record: bool = True, ensure_ascii: bool = False,
                encoding: str = "utf-8", crlf: bool = False, ext: str = "jsonl", path=None) -> Artifact:
    """写 JSON Lines（每行一个紧凑 JSON）。

    records        记录序列
    marker_record  True 时首行写 {"_comment": TEST_MARKER_LINE}
    返回           Artifact；meta["records"] 为记录数（不含标记行）
    """
    lines = []
    if marker_record:
        lines.append(json.dumps({"_comment": TEST_MARKER_LINE}, ensure_ascii=ensure_ascii))
    texts: list = []
    n = 0
    for r in records:
        s = json.dumps(r, ensure_ascii=ensure_ascii, default=_json_default)
        lines.append(s)
        texts += json_strings(json.loads(s))
        n += 1
    return make_artifact("\n".join(lines) + "\n", texts=texts, ext=ext, encoding=encoding, crlf=crlf,
                         path=path, meta={"records": n})


# ---------------------------------------------------------------------------
# YAML（手写序列化器：块风格 + 双引号字符串，YAML 1.1 / 1.2 都能无歧义解析）
# ---------------------------------------------------------------------------

_YAML_RESERVED = {"true", "false", "yes", "no", "on", "off", "null", "y", "n", "~", ""}
_YAML_PLAIN = re.compile(r"^[A-Za-z\u00c0-\uffff][A-Za-z0-9 _./@()\-\u00c0-\uffff]*$")
_YAML_KEY_PLAIN = re.compile(r"^[A-Za-z_\u00c0-\uffff][A-Za-z0-9_.\-/\u00c0-\uffff]*$")


def yaml_scalar(v: Any, key: bool = False) -> str:
    """把标量转成 YAML 文本。

    v    None/bool/int/float/str/datetime/date
    key  True 表示用作映射键（更严格的裸写规则）
    规则：None→null，bool→true/false，数字→十进制，datetime→ISO 8601（YAML 时间戳），
          安全的字符串裸写，其余一律双引号（JSON 转义，YAML 兼容）。
    """
    if v is None:
        return "null"
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, int):
        return str(v)
    if isinstance(v, float):
        if math.isnan(v):
            return ".nan"
        if math.isinf(v):
            return ".inf" if v > 0 else "-.inf"
        return repr(v)
    if isinstance(v, _dt.datetime):
        return v.isoformat(sep="T")
    if isinstance(v, _dt.date):
        return v.isoformat()
    s = str(v)
    pat = _YAML_KEY_PLAIN if key else _YAML_PLAIN
    if (pat.match(s) and s.lower() not in _YAML_RESERVED and s == s.strip()
            and "  " not in s and not any(ch in s for ch in "\u2028\u2029\u0085\ufeff")):
        return s
    q = json.dumps(s, ensure_ascii=False)
    return q.replace("\u2028", "\\u2028").replace("\u2029", "\\u2029").replace("\u0085", "\\u0085") \
        .replace("\ufeff", "\\ufeff")


def _yaml_lines(obj: Any, indent: int, step: int) -> list:
    pad = " " * indent
    out: list = []
    if isinstance(obj, Mapping):
        for k, v in obj.items():
            ks = yaml_scalar(k, key=True)
            if isinstance(v, Mapping) and v:
                out.append("%s%s:" % (pad, ks))
                out += _yaml_lines(v, indent + step, step)
            elif isinstance(v, (list, tuple)) and v:
                out.append("%s%s:" % (pad, ks))
                out += _yaml_lines(v, indent + step, step)
            else:
                out.append("%s%s: %s" % (pad, ks, _yaml_inline_empty(v)))
    elif isinstance(obj, (list, tuple)):
        for v in obj:
            if isinstance(v, Mapping) and v:
                sub = _yaml_lines(v, indent + 2, step)
                sub[0] = pad + "- " + sub[0][indent + 2:]
                out += sub
            elif isinstance(v, (list, tuple)) and v:
                out.append(pad + "-")
                out += _yaml_lines(v, indent + 2, step)
            else:
                out.append("%s- %s" % (pad, _yaml_inline_empty(v)))
    else:
        out.append(pad + yaml_scalar(obj))
    return out


def _yaml_inline_empty(v: Any) -> str:
    if isinstance(v, Mapping):
        return "{}"
    if isinstance(v, (list, tuple)):
        return "[]"
    return yaml_scalar(v)


def yaml_dump(obj: Any, indent: int = 2) -> str:
    """把 dict/list/标量序列化为 YAML 文本（块风格，确定输出，末尾带换行）。

    obj     由 dict / list / tuple / 标量组成的对象（dict 保持插入顺序）
    indent  缩进空格数
    返回    str
    """
    return "\n".join(_yaml_lines(obj, 0, indent)) + "\n"


def write_yaml(obj: Any, *, comments: Sequence[str] = (), encoding: str = "utf-8", crlf: bool = False,
               ext: str = "yaml", path=None) -> Artifact:
    """写 YAML 文件。首行 "# " + TEST_MARKER_LINE，其后 comments 中每行一条 "# " 注释。

    obj       见 yaml_dump
    comments  额外注释行
    返回      Artifact；texts = 所有字符串键值与数字 + 注释
    """
    head = ["# " + TEST_MARKER_LINE] + ["# " + c for c in comments]
    text = "\n".join(head) + "\n" + yaml_dump(obj)
    return make_artifact(text, texts=json_strings(obj) + list(comments), ext=ext, encoding=encoding,
                         crlf=crlf, path=path)


# ---------------------------------------------------------------------------
# XML
# ---------------------------------------------------------------------------

def _xml_node_parts(node):
    if hasattr(node, "tag") and hasattr(node, "attrib"):  # ElementTree.Element
        children = []
        if node.text:
            children.append(node.text)
        for c in node:
            children.append(c)
            if c.tail:
                children.append(c.tail)
        if len(children) == 1 and isinstance(children[0], str):
            children = children[0]
        return node.tag, dict(node.attrib), children
    node = tuple(node)
    tag = node[0]
    attrs = node[1] if len(node) > 1 and node[1] is not None else {}
    children = node[2] if len(node) > 2 else None
    return tag, attrs, children


def xml_serialize(node, indent: str = "  ", level: int = 0, texts: Optional[list] = None) -> str:
    """把节点规格序列化为 XML 片段。

    节点规格：
        (tag, {attr: value}, children)   children 为 str（文本）、list（子节点 / 文本混排）或 None（空元素）
        ("#comment", "文字")              注释
        ("#cdata", "文字")                CDATA 段
        也接受 xml.etree.ElementTree.Element
    indent  缩进字符串；子节点含文本（混排）时该元素内部不缩进
    texts   可选列表，收集所有属性值与文本
    """
    tag, attrs, children = _xml_node_parts(node)
    pad = indent * level
    if tag == "#comment":
        if texts is not None:
            texts.append(str(attrs if isinstance(attrs, str) else children or attrs))
        body = attrs if isinstance(attrs, str) else str(children)
        return "%s<!-- %s -->" % (pad, body.replace("--", "- -"))
    if tag == "#cdata":
        body = attrs if isinstance(attrs, str) else str(children)
        if texts is not None:
            texts.append(body)
        return "%s<![CDATA[%s]]>" % (pad, body.replace("]]>", "]]]]><![CDATA[>"))
    a = "".join(' %s="%s"' % (k, xml_attr(_cell(v))) for k, v in attrs.items())
    if texts is not None:
        texts += [_cell(v) for v in attrs.values()]
    if children is None or children == [] or children == "":
        return "%s<%s%s/>" % (pad, tag, a)
    if isinstance(children, str) or not isinstance(children, (list, tuple)):
        if texts is not None:
            texts.append(_cell(children))
        return "%s<%s%s>%s</%s>" % (pad, tag, a, xml_escape(_cell(children)), tag)
    mixed = any(isinstance(c, str) for c in children)
    if mixed:
        inner = []
        for c in children:
            if isinstance(c, str):
                if texts is not None:
                    texts.append(c)
                inner.append(xml_escape(c))
            else:
                inner.append(xml_serialize(c, "", 0, texts))
        return "%s<%s%s>%s</%s>" % (pad, tag, a, "".join(inner), tag)
    lines = ["%s<%s%s>" % (pad, tag, a)]
    for c in children:
        lines.append(xml_serialize(c, indent, level + 1, texts))
    lines.append("%s</%s>" % (pad, tag))
    return "\n".join(lines)


def write_xml(root, *, encoding: str = "utf-8", crlf: bool = False, indent: str = "  ",
              declaration: bool = True, standalone: Optional[bool] = None, marker_comment: bool = True,
              doctype: Optional[str] = None, ext: str = "xml", path=None) -> Artifact:
    """写 XML 文档。

    root            根节点规格（见 xml_serialize）
    encoding        utf-8 / utf-8-sig / gbk / gb18030 / utf-16-le ……；声明里的 encoding 自动匹配；
                    GBK 等无法编码的字符写成 &#NNNN; 字符引用
    crlf            CRLF 换行
    indent          缩进
    declaration     是否写 <?xml ...?> 声明
    standalone      None 不写；True/False 写 standalone="yes"/"no"
    marker_comment  在声明后加 <!-- TEST_MARKER_LINE -->
    doctype         可选 DOCTYPE 行原文
    返回            Artifact；texts = 所有属性值、文本、注释
    """
    enc, base, _ = _codec_and_bom(encoding, None)
    decl_enc = {"utf-8": "UTF-8", "utf-8-sig": "UTF-8", "gbk": "GBK", "gb18030": "GB18030",
                "utf-16-le": "UTF-16", "utf-16-be": "UTF-16"}.get(enc, enc.upper())
    texts: list = []
    parts = []
    if declaration:
        sa = "" if standalone is None else (' standalone="%s"' % ("yes" if standalone else "no"))
        parts.append('<?xml version="1.0" encoding="%s"%s?>' % (decl_enc, sa))
    if marker_comment:
        parts.append("<!-- %s -->" % TEST_MARKER_LINE)
    if doctype:
        parts.append(doctype)
    parts.append(xml_serialize(root, indent, 0, texts))
    text = "\n".join(parts) + "\n"
    return make_artifact(text, texts=texts, ext=ext, encoding=encoding, crlf=crlf, path=path,
                         errors="xmlcharrefreplace" if base not in ("utf-8", "utf-16-le", "utf-16-be",
                                                                    "gb18030") else "strict")


# ---------------------------------------------------------------------------
# INI / conf / properties / env
# ---------------------------------------------------------------------------

def _pairs(d) -> list:
    if d is None:
        return []
    if isinstance(d, Mapping):
        return list(d.items())
    return [tuple(p) for p in d]


def write_ini(sections, *, defaults=None, comments: Sequence[str] = (), section_comments=None,
              sep: str = "=", comment_prefix: str = ";", encoding: str = "utf-8", crlf: bool = True,
              bom: Optional[bool] = None, blank_between: bool = True, ext: str = "ini", path=None) -> Artifact:
    """写 INI 文件。

    sections          {节名: {键: 值}} 或 [(节名, {键: 值} 或 [(键, 值)])]；值 None → "键="，bool → true/false
    defaults          第一个节之前的全局键值（部分软件支持）
    comments          文件头注释（TEST_MARKER_LINE 自动作为第一条）
    section_comments  {节名: [注释行]}，写在该节标题前
    sep               键值分隔符，"=" 或 " = "
    comment_prefix    ";" 或 "#"
    encoding/crlf/bom Windows 软件通常 crlf=True
    返回              Artifact；texts = 节名、键、值、注释
    """
    lines = [comment_prefix + " " + TEST_MARKER_LINE] + [comment_prefix + " " + c for c in comments]
    texts: list = list(comments)
    for k, v in _pairs(defaults):
        lines.append("%s%s%s" % (k, sep, _cell(v)))
        texts += [k, _cell(v)]
    sc = section_comments or {}
    for name, body in _pairs(sections):
        if blank_between and lines:
            lines.append("")
        for c in sc.get(name, ()):
            lines.append(comment_prefix + " " + c)
            texts.append(c)
        lines.append("[%s]" % name)
        texts.append(name)
        for k, v in _pairs(body):
            lines.append("%s%s%s" % (k, sep, _cell(v)))
            texts += [k, _cell(v)]
    return make_artifact("\n".join(lines) + "\n", texts=texts, ext=ext, encoding=encoding, crlf=crlf, bom=bom,
                         path=path)


def write_conf(pairs, *, sep: str = " = ", comment_prefix: str = "#", comments: Sequence[str] = (),
               sections=None, section_style: str = "ini", encoding: str = "utf-8", crlf: bool = False,
               ext: str = "conf", path=None) -> Artifact:
    """写通用键值 conf（如 sshd_config、my.cnf、redis.conf、应用配置）。

    pairs          {键: 值} 或 [(键, 值)]；值为 list 时同一键重复多行（如 sshd 的多个 ListenAddress）
    sep            分隔符："=", " = ", " "（sshd/redis 风格）, ": "
    comment_prefix 注释前缀
    comments       文件头注释（TEST_MARKER_LINE 自动作为第一条）
    sections       可选 {节名: pairs}，追加在 pairs 之后
    section_style  "ini"（[节]）或 "brace"（节名 { ... }，nginx 风格的简单块）
    返回           Artifact
    """
    lines = [comment_prefix + " " + TEST_MARKER_LINE] + [comment_prefix + " " + c for c in comments]
    texts: list = list(comments)

    def emit(ps, pad=""):
        nonlocal texts
        for k, v in _pairs(ps):
            vals = v if isinstance(v, (list, tuple)) else [v]
            for x in vals:
                lines.append("%s%s%s%s" % (pad, k, sep, _cell(x)))
                texts += [k, _cell(x)]
    emit(pairs)
    for name, body in _pairs(sections):
        lines.append("")
        texts.append(name)
        if section_style == "brace":
            lines.append("%s {" % name)
            emit(body, "    ")
            lines.append("}")
        else:
            lines.append("[%s]" % name)
            emit(body)
    return make_artifact("\n".join(lines) + "\n", texts=texts, ext=ext, encoding=encoding, crlf=crlf, path=path)


def properties_escape(s: str, is_key: bool, ascii_only: bool = True) -> str:
    """按 java.util.Properties.store 规则转义键或值。

    is_key      True 时空格全部转义；值只转义前导空格
    ascii_only  True 时非 ASCII 字符写成 \\uXXXX（ISO-8859-1 文件）；False 原样保留（UTF-8 文件）
    """
    out = []
    for i, ch in enumerate(str(s)):
        o = ord(ch)
        if ch == " ":
            out.append("\\ " if (is_key or i == 0) else " ")
        elif ch == "\\":
            out.append("\\\\")
        elif ch == "\t":
            out.append("\\t")
        elif ch == "\n":
            out.append("\\n")
        elif ch == "\r":
            out.append("\\r")
        elif ch == "\f":
            out.append("\\f")
        elif ch in "=:#!":
            out.append("\\" + ch)
        elif (o < 0x20 or o > 0x7e) and ascii_only:
            if o > 0xFFFF:
                o -= 0x10000
                out.append("\\u%04X\\u%04X" % (0xD800 + (o >> 10), 0xDC00 + (o & 0x3FF)))
            else:
                out.append("\\u%04X" % o)
        else:
            out.append(ch)
    return "".join(out)


def _ascii_only(s: str) -> str:
    """注释行：只把非 ASCII 字符写成 \\uXXXX（与 Properties.store 写注释的方式一致）。"""
    out = []
    for ch in s:
        o = ord(ch)
        if o > 0x7e:
            if o > 0xFFFF:
                o -= 0x10000
                out.append("\\u%04X\\u%04X" % (0xD800 + (o >> 10), 0xDC00 + (o & 0x3FF)))
            else:
                out.append("\\u%04X" % o)
        else:
            out.append(ch)
    return "".join(out)


def write_properties(props, *, comments: Sequence[str] = (), ascii_escape: bool = True,
                     encoding: Optional[str] = None, crlf: bool = False, ext: str = "properties",
                     path=None) -> Artifact:
    """写 Java .properties。

    props         {键: 值} 或 [(键, 值)]
    comments      头部 "#" 注释（TEST_MARKER_LINE 自动作为第一条，ascii_escape 时注释中的非 ASCII 也转义）
    ascii_escape  True（默认，Java 8 及以前 ISO-8859-1 规则）非 ASCII 写 \\uXXXX；
                  False 原样写（Java 9+ ResourceBundle / Spring Boot 读 UTF-8）
    encoding      默认 ascii_escape 时 "latin-1"，否则 "utf-8"
    返回          Artifact；texts = 原文键、值（未转义形式）与转义后形式
    """
    enc = encoding or ("latin-1" if ascii_escape else "utf-8")
    lines = []
    texts: list = []
    for c in [TEST_MARKER_LINE] + list(comments):
        lines.append("#" + (_ascii_only(c) if ascii_escape else c))
        texts.append(c)
    for k, v in _pairs(props):
        ek, ev = properties_escape(k, True, ascii_escape), properties_escape(_cell(v), False, ascii_escape)
        lines.append("%s=%s" % (ek, ev))
        texts += [k, _cell(v), ek, ev]
    text = "\n".join(lines) + "\n"
    art = make_artifact(text, texts=[t for t in texts if t in text], ext=ext, encoding=enc, crlf=crlf,
                        path=path, require_marker=False)
    # ascii_escape 时标记行被转义成 \\uXXXX，但 ASCII 部分 "TEST SAMPLE - FICTIONAL DATA" 仍原样存在
    if TEST_MARKER not in text:
        raise ValueError("properties 缺少测试标记")
    art.meta["logical_texts"] = _uniq(texts)
    return art


_ENV_SAFE = re.compile(r"^[A-Za-z0-9_./:@%+,\-]*$")


def env_quote(v: Any) -> str:
    """dotenv 值引用：安全字符裸写，否则双引号并转义 \\ " $ ` 与换行。"""
    s = _cell(v)
    if _ENV_SAFE.match(s):
        return s
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"').replace("$", "\\$").replace("`", "\\`") \
        .replace("\n", "\\n") + '"'


def write_env(variables, *, export: bool = False, comments: Sequence[str] = (), encoding: str = "utf-8",
              crlf: bool = False, ext: str = "env", path=None) -> Artifact:
    """写 .env（dotenv / shell 兼容）。

    variables  {名: 值} 或 [(名, 值)]
    export     True 时每行加 "export "
    comments   头部注释
    返回       Artifact；texts = 变量名、原值
    """
    lines = ["# " + TEST_MARKER_LINE] + ["# " + c for c in comments]
    texts: list = list(comments)
    for k, v in _pairs(variables):
        lines.append("%s%s=%s" % ("export " if export else "", k, env_quote(v)))
        texts += [k, _cell(v)]
    text = "\n".join(lines) + "\n"
    return make_artifact(text, texts=[t for t in texts if t in text], ext=ext, encoding=encoding, crlf=crlf,
                         path=path)


# ---------------------------------------------------------------------------
# 日志
# ---------------------------------------------------------------------------

def write_log(records: Iterable, *, fmt: str = "{ts} {level:<5} [{source}] {message}",
              ts_format: str = "%Y-%m-%d %H:%M:%S", millis: bool = True, marker: str = "comment",
              encoding: str = "utf-8", crlf: bool = False, ext: str = "log", path=None) -> Artifact:
    """写日志文件。时间戳全部由调用方给出（records 中的 dt）。

    records    每条为 dict（dt, level, source, message，可再带 fmt 中用到的其他字段）
               或元组 (dt, level, source, message)
    fmt        行格式（str.format），可用字段 ts/level/source/message 及 dict 中的其他键
    ts_format  strftime 格式
    millis     True 时在时间后追加 ",mmm"（取 dt.microsecond）
    marker     "comment"：首行 "# " + TEST_MARKER_LINE；"record"：首条记录前插入一条 INFO 记录写标记
    返回       Artifact；texts = 每条 message 与 source；meta["lines"] 为记录数
    """
    recs = []
    for r in records:
        if not isinstance(r, Mapping):
            r = dict(zip(("dt", "level", "source", "message"), r))
        recs.append(dict(r))
    lines = []

    def ts_of(d):
        d = as_dt(d)
        s = d.strftime(ts_format)
        return s + (",%03d" % (d.microsecond // 1000) if millis else "")
    if marker == "comment":
        lines.append("# " + TEST_MARKER_LINE)
    elif marker == "record":
        first = recs[0]["dt"] if recs else None
        lines.append(fmt.format(**{**(recs[0] if recs else {}), "ts": ts_of(first), "level": "INFO",
                                   "source": "lcbnk", "message": TEST_MARKER_LINE}))
    texts: list = []
    for r in recs:
        d = dict(r)
        d.setdefault("source", "")
        d.setdefault("level", "INFO")
        d["ts"] = ts_of(r.get("dt"))
        lines.append(fmt.format(**d))
        texts += [str(d.get("message", "")), str(d.get("source", ""))]
    return make_artifact("\n".join(lines) + "\n", texts=texts, ext=ext, encoding=encoding, crlf=crlf,
                         path=path, meta={"lines": len(recs)})


# ---------------------------------------------------------------------------
# Markdown
# ---------------------------------------------------------------------------

def _md_cell(s: Any) -> str:
    return _cell(s).replace("|", "\\|").replace("\n", "<br>")


def write_md(blocks: Sequence, *, title: Optional[str] = None, marker: str = "quote", encoding: str = "utf-8",
             crlf: bool = False, ext: str = "md", path=None) -> Artifact:
    """写 Markdown（CommonMark + GFM 表格）。

    blocks  块列表，每块为：
              "文字"                         段落
              ("h1".."h6", "标题")
              ("p", "段落")
              ("ul", ["项", ...]) / ("ol", ["项", ...])
              ("code", "代码", "语言")
              ("table", ["表头", ...], [[单元格, ...], ...])
              ("quote", "引用")
              ("hr",)
    title   可选，作为一级标题写在最前
    marker  "quote"：标题后加一行 "> " + TEST_MARKER_LINE；"comment"：HTML 注释 <!-- -->
    返回    Artifact；texts = 所有标题、段落、列表项、单元格、代码
    """
    out: list = []
    texts: list = []
    if title:
        out += ["# " + title, ""]
        texts.append(title)
    out += [("> " if marker == "quote" else "<!-- ") + TEST_MARKER_LINE + ("" if marker == "quote" else " -->"), ""]
    for b in blocks:
        if isinstance(b, str):
            b = ("p", b)
        kind = b[0]
        if kind in ("h1", "h2", "h3", "h4", "h5", "h6"):
            out.append("#" * int(kind[1]) + " " + b[1])
            texts.append(b[1])
        elif kind == "p":
            out.append(b[1])
            texts.append(b[1])
        elif kind in ("ul", "ol"):
            for i, it in enumerate(b[1], 1):
                out.append(("%d. " % i if kind == "ol" else "- ") + _cell(it))
                texts.append(_cell(it))
        elif kind == "code":
            fence = "```"
            while fence in b[1]:
                fence += "`"
            out += [fence + (b[2] if len(b) > 2 and b[2] else ""), b[1].rstrip("\n"), fence]
            texts += [ln for ln in b[1].split("\n")]
        elif kind == "table":
            header, rows = b[1], b[2]
            out.append("| " + " | ".join(_md_cell(h) for h in header) + " |")
            out.append("|" + "|".join(" --- " for _ in header) + "|")
            for r in rows:
                out.append("| " + " | ".join(_md_cell(c) for c in r) + " |")
                texts += [_md_cell(c) for c in r]
            texts += [_md_cell(h) for h in header]
        elif kind == "quote":
            out += ["> " + ln for ln in b[1].split("\n")]
            texts += b[1].split("\n")
        elif kind == "hr":
            out.append("---")
        else:
            raise ValueError("未知 Markdown 块类型：%r" % (kind,))
        out.append("")
    return make_artifact("\n".join(out).rstrip("\n") + "\n", texts=texts, ext=ext, encoding=encoding, crlf=crlf,
                         path=path)


# ---------------------------------------------------------------------------
# SQL
# ---------------------------------------------------------------------------

_SQL_DIALECTS = ("mysql", "postgres", "sqlite", "oracle", "mssql")


def sql_ident(name: str, dialect: str = "mysql") -> str:
    """按方言给标识符加引号：mysql `x`，mssql [x]，其他 "x"。"""
    if dialect == "mysql":
        return "`" + name.replace("`", "``") + "`"
    if dialect == "mssql":
        return "[" + name.replace("]", "]]") + "]"
    return '"' + name.replace('"', '""') + '"'


def sql_literal(v: Any, dialect: str = "mysql") -> str:
    """把 Python 值转成 SQL 字面量。

    None→NULL；bool→mysql/mssql/sqlite 1/0，postgres/oracle TRUE/FALSE（oracle 无布尔列时请传 int）；
    int/float→十进制；datetime/date→'YYYY-MM-DD[ HH:MM:SS]'（oracle 用 TIMESTAMP/DATE 字面量）；
    bytes→X'..'（postgres 用 '\\x..'::bytea）；str→单引号，' 双写，mysql 额外转义反斜杠，mssql 加 N 前缀。
    """
    if v is None:
        return "NULL"
    if isinstance(v, bool):
        if dialect in ("postgres", "oracle"):
            return "TRUE" if v else "FALSE"
        return "1" if v else "0"
    if isinstance(v, (int, float)):
        return repr(v)
    if isinstance(v, _dt.datetime):
        s = v.strftime("%Y-%m-%d %H:%M:%S")
        return "TIMESTAMP '%s'" % s if dialect == "oracle" else "'%s'" % s
    if isinstance(v, _dt.date):
        s = v.strftime("%Y-%m-%d")
        return "DATE '%s'" % s if dialect == "oracle" else "'%s'" % s
    if isinstance(v, (bytes, bytearray)):
        if dialect == "postgres":
            return "'\\x%s'::bytea" % bytes(v).hex()
        if dialect == "mssql":
            return "0x" + bytes(v).hex().upper()
        return "X'%s'" % bytes(v).hex().upper()
    s = str(v).replace("'", "''")
    if dialect == "mysql":
        s = s.replace("\\", "\\\\")
    return ("N'%s'" if dialect == "mssql" else "'%s'") % s


def write_sql(*, tables: Sequence[Mapping] = (), statements: Sequence[str] = (), dialect: str = "mysql",
              create: bool = True, drop: bool = False, comments: Sequence[str] = (), encoding: str = "utf-8",
              crlf: bool = False, ext: str = "sql", path=None) -> Artifact:
    """写 SQL 脚本（建表 + INSERT）。

    tables      [{"name": 表名, "columns": [(列名, 类型) 或 {"name","type","pk":bool,"comment"}],
                  "rows": [[值, ...] 或 {列名: 值}], "comment": 表注释}]
    statements  追加的原样语句（自动补分号）
    dialect     "mysql" / "postgres" / "sqlite" / "oracle" / "mssql"
    create      是否生成 CREATE TABLE；drop 是否先 DROP TABLE（IF EXISTS，oracle 不支持则略）
    comments    头部 "--" 注释（TEST_MARKER_LINE 自动作为第一条）
    返回        Artifact；texts = 表名、列名、所有字符串值与数字
    """
    if dialect not in _SQL_DIALECTS:
        raise ValueError("dialect 必须是 %s" % (_SQL_DIALECTS,))
    q = lambda n: sql_ident(n, dialect)  # noqa: E731
    lines = ["-- " + TEST_MARKER_LINE] + ["-- " + c for c in comments]
    texts: list = list(comments)
    go = "\nGO" if dialect == "mssql" else ""
    for t in tables:
        name = t["name"]
        cols = []
        for c in t.get("columns", ()):
            cols.append(dict(c) if isinstance(c, Mapping) else {"name": c[0], "type": c[1]})
        texts.append(name)
        lines.append("")
        if drop and dialect != "oracle":
            lines.append("DROP TABLE IF EXISTS %s;" % q(name))
        if create and cols:
            defs = []
            pks = [c["name"] for c in cols if c.get("pk")]
            for c in cols:
                d = "  %s %s" % (q(c["name"]), c.get("type", "VARCHAR(255)"))
                if c.get("not_null") or c.get("pk"):
                    d += " NOT NULL"
                if c.get("comment") and dialect == "mysql":
                    d += " COMMENT " + sql_literal(c["comment"], dialect)
                    texts.append(c["comment"])
                defs.append(d)
                texts.append(c["name"])
            if pks:
                defs.append("  PRIMARY KEY (%s)" % ", ".join(q(p) for p in pks))
            tail = ""
            if dialect == "mysql":
                tail = " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4"
                if t.get("comment"):
                    tail += " COMMENT=" + sql_literal(t["comment"], dialect)
                    texts.append(t["comment"])
            lines.append("CREATE TABLE %s (\n%s\n)%s;%s" % (q(name), ",\n".join(defs), tail, go))
            if t.get("comment") and dialect in ("postgres", "oracle"):
                lines.append("COMMENT ON TABLE %s IS %s;" % (q(name), sql_literal(t["comment"], dialect)))
                texts.append(t["comment"])
        colnames = [c["name"] for c in cols]
        for r in t.get("rows", ()):
            if isinstance(r, Mapping):
                names = list(r.keys())
                vals = [r[k] for k in names]
            else:
                names, vals = colnames[:len(r)], list(r)
            lines.append("INSERT INTO %s (%s) VALUES (%s);" % (
                q(name), ", ".join(q(n) for n in names), ", ".join(sql_literal(v, dialect) for v in vals)))
            for v in vals:
                if isinstance(v, (str, int, float)) and not isinstance(v, bool):
                    texts.append(str(v) if not isinstance(v, float) else repr(v))
                elif isinstance(v, (_dt.date, _dt.datetime)):
                    texts.append(sql_literal(v, dialect).split("'")[1])
    if statements:
        lines.append("")
        for s in statements:
            s = s.rstrip()
            lines.append(s if s.endswith(";") else s + ";")
            texts.append(s)
    return make_artifact("\n".join(lines) + "\n", texts=texts, ext=ext, encoding=encoding, crlf=crlf,
                         path=path, meta={"dialect": dialect})


# ---------------------------------------------------------------------------
# 运维与开发类配置：在 opsfmt 中实现，这里重新导出。
# 注意：这条导入必须放在文件末尾（opsfmt 在其文件末尾才导入本模块的核心函数），
# 这样无论先导入 textfmt 还是 opsfmt 都不会出现循环导入问题。
# ---------------------------------------------------------------------------
from .opsfmt import *  # noqa: E402,F401,F403
from . import opsfmt as _opsfmt  # noqa: E402

__all__ += list(_opsfmt.__all__)


# ---------------------------------------------------------------------------
# 源代码与脚本、reStructuredText、AsciiDoc、TOML、无扩展名文本、未识别二进制
# ---------------------------------------------------------------------------

# 语言 → (默认扩展名, 行注释前缀, 首行固定内容)
SOURCE_LANGS = {
    "java": ("java", "// ", None), "py": ("py", "# ", None), "js": ("js", "// ", None), "ts": ("ts", "// ", None),
    "go": ("go", "// ", None), "c": ("c", "// ", None), "cpp": ("cpp", "// ", None), "h": ("h", "// ", None),
    "cs": ("cs", "// ", None), "php": ("php", "// ", "<?php"), "rb": ("rb", "# ", None), "rs": ("rs", "// ", None),
    "kt": ("kt", "// ", None), "jsx": ("jsx", "// ", None), "tsx": ("tsx", "// ", None),
    "vue": ("vue", None, None),           # 单文件组件：标记写成 <!-- --> 注释
    "sql": ("sql", "-- ", None), "sh": ("sh", "# ", "#!/bin/bash"), "ps1": ("ps1", "# ", None),
    "bat": ("bat", "REM ", "@echo off"), "cmd": ("cmd", "REM ", "@echo off"), "vbs": ("vbs", "' ", None),
}


def write_source(code: str, lang: str, *, encoding: str = "utf-8", crlf: Optional[bool] = None,
                 ext: Optional[str] = None, path=None) -> Artifact:
    """写源代码 / 脚本，测试标记写成该语言的注释行。

    lang      java / py / js / ts / go / c / cpp / h / cs / php / rb / rs / kt / vue / jsx / tsx / sql / sh /
              ps1 / bat / cmd / vbs
    code      源码正文（不含标记）；sh / php / bat 若正文没有 shebang / <?php / @echo off，自动加在首行
    crlf      None 时 bat / cmd / ps1 / vbs 用 CRLF，其余 LF
    返回      Artifact；texts 为每个非空行
    """
    if lang not in SOURCE_LANGS:
        raise ValueError("不支持的语言 %r（可用：%s）" % (lang, " ".join(SOURCE_LANGS)))
    dext, pre, head = SOURCE_LANGS[lang]
    body = normalize_newlines(code).rstrip("\n") + "\n"
    if lang == "vue":
        mline = "<!-- %s -->" % TEST_MARKER_LINE
    else:
        line = TEST_MARKER_LINE
        try:
            line.encode(_codec_and_bom(encoding, False)[1])
        except UnicodeEncodeError:
            line = TEST_MARKER
        mline = pre + line
    lines = body.split("\n")
    if head and not lines[0].strip().lower().startswith(head.lower()[:5]):
        lines.insert(0, head)
    if TEST_MARKER not in body:
        at = 1 if head or lines[0].startswith("#!") else 0
        lines.insert(at, mline)
    t = "\n".join(lines)
    if crlf is None:
        crlf = lang in ("bat", "cmd", "ps1", "vbs")
    return make_artifact(t, texts=[ln.strip() for ln in t.split("\n")], ext=ext or dext, encoding=encoding,
                         crlf=crlf, path=path, meta={"lang": lang})


def _blocks_lines(blocks: Sequence, style: str) -> list:
    """write_rst / write_adoc 共用：blocks 的写法同 write_md。"""
    out: list = []
    for b in blocks:
        if isinstance(b, str):
            b = ("p", b)
        kind = b[0]
        if kind in ("h1", "h2", "h3", "h4", "h5", "h6"):
            lvl = int(kind[1])
            if style == "rst":
                ch = "=-~^\"'"[lvl - 1]
                w = sum(2 if ord(c) > 0x2E7F else 1 for c in b[1])
                out += [b[1], ch * max(w, 4), ""]
            else:
                out += ["=" * (lvl + 1) + " " + b[1], ""]
        elif kind == "p":
            out += [b[1], ""]
        elif kind in ("ul", "ol"):
            for k, it in enumerate(b[1], 1):
                if style == "rst":
                    out.append(("%d. " % k if kind == "ol" else "- ") + str(it))
                else:
                    out.append((". " if kind == "ol" else "* ") + str(it))
            out.append("")
        elif kind == "code":
            lang = b[2] if len(b) > 2 else ""
            if style == "rst":
                out += [".. code-block:: %s" % (lang or "text"), ""] + ["   " + ln for ln in b[1].split("\n")] + [""]
            else:
                out += ["[source,%s]" % (lang or "text"), "----"] + b[1].split("\n") + ["----", ""]
        elif kind == "table":
            head, rows = list(b[1]), [list(r) for r in b[2]]
            if style == "rst":
                out += [".. list-table::", "   :header-rows: 1", ""]
                for r in [head] + rows:
                    out.append("   * - " + str(r[0]))
                    out += ["     - " + str(c) for c in r[1:]]
                out.append("")
            else:
                out += ['[cols="%d*",options="header"]' % len(head), "|==="]
                out.append(" ".join("|" + str(c) for c in head))
                for r in rows:
                    out.append(" ".join("|" + str(c).replace("|", "\\|") for c in r))
                out += ["|===", ""]
        elif kind == "quote":
            out += (["   " + b[1], ""] if style == "rst" else ["____", b[1], "____", ""])
        elif kind == "hr":
            out += (["----", ""] if style == "rst" else ["'''", ""])
        else:
            raise ValueError("未知块类型 %r" % (kind,))
    return out


def write_rst(blocks: Sequence, *, title: Optional[str] = None, encoding: str = "utf-8", path=None) -> Artifact:
    """写 reStructuredText。blocks 写法同 write_md；测试标记写在开头的 `..` 注释行。"""
    lines = [".. " + TEST_MARKER_LINE, ""]
    if title:
        w = sum(2 if ord(c) > 0x2E7F else 1 for c in title)
        lines += ["=" * max(w, 4), title, "=" * max(w, 4), ""]
    lines += _blocks_lines(blocks, "rst")
    t = "\n".join(lines).rstrip("\n") + "\n"
    return make_artifact(t, texts=[ln.strip() for ln in t.split("\n")], ext="rst", encoding=encoding, path=path)


def write_adoc(blocks: Sequence, *, title: Optional[str] = None, author: Optional[str] = None,
               encoding: str = "utf-8", path=None) -> Artifact:
    """写 AsciiDoc。blocks 写法同 write_md；测试标记写在文档头后的 `//` 注释行。"""
    lines = []
    if title:
        lines.append("= " + title)
        if author:
            lines.append(author)
    lines += ["// " + TEST_MARKER_LINE, ""]
    lines += _blocks_lines(blocks, "adoc")
    t = "\n".join(lines).rstrip("\n") + "\n"
    return make_artifact(t, texts=[ln.strip() for ln in t.split("\n")], ext="adoc", encoding=encoding, path=path)


def _toml_key(k: str) -> str:
    import re as _re
    return k if _re.fullmatch(r"[A-Za-z0-9_-]+", k) else json.dumps(k, ensure_ascii=False)


def _toml_value(v: Any) -> str:
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, (int, float)):
        return repr(v)
    if isinstance(v, (list, tuple)):
        return "[" + ", ".join(_toml_value(x) for x in v) + "]"
    if isinstance(v, dict):
        return "{ " + ", ".join("%s = %s" % (_toml_key(k), _toml_value(x)) for k, x in v.items()) + " }"
    return json.dumps(str(v), ensure_ascii=False)


def toml_dump(obj: Mapping, _prefix: str = "") -> str:
    """把 dict 写成 TOML（标量与数组写在当前表，dict 写成 [子表]，dict 列表写成 [[表数组]]）。"""
    head, tail = [], []
    for k, v in obj.items():
        key = _toml_key(k)
        full = _prefix + "." + key if _prefix else key
        if isinstance(v, dict):
            tail.append("\n[%s]\n" % full + toml_dump(v, full))
        elif isinstance(v, (list, tuple)) and v and all(isinstance(x, dict) for x in v):
            for x in v:
                tail.append("\n[[%s]]\n" % full + toml_dump(x, full))
        else:
            head.append("%s = %s\n" % (key, _toml_value(v)))
    return "".join(head) + "".join(tail)


def write_toml(obj: Mapping, *, comments: Sequence[str] = (), encoding: str = "utf-8", path=None) -> Artifact:
    """写 TOML；测试标记写在开头的 `#` 注释行。用 tomllib（3.11+）回读校验。"""
    t = "# " + TEST_MARKER_LINE + "\n" + "".join("# %s\n" % c for c in comments) + toml_dump(obj)
    try:
        import tomllib
        tomllib.loads(t)
    except ImportError:
        pass
    return make_artifact(t, texts=[ln.strip() for ln in t.split("\n")] + json_strings(obj), ext="toml",
                         encoding=encoding, path=path)


def write_noext(text: str, *, comment_prefix: str = "# ", encoding: str = "utf-8", path=None) -> Artifact:
    """无扩展名文本（README、hosts、Dockerfile、crontab 等）；标记写成 comment_prefix 注释行。"""
    a = write_text(text, encoding=encoding, marker_prefix=comment_prefix, ext="")
    save(a, path)
    return a


def binary_blob(fields: Sequence[str], *, magic: bytes = b"\x89FMTBLOB\r\n\x1a\n", rng=None, size: int = 4096,
                encoding: str = "utf-16-le", path=None) -> Artifact:
    """未识别格式的二进制文件：自定义魔数 + 伪随机填充，其中按固定间隔嵌入字段字符串（UTF-8 与 UTF-16LE 各一份），
    供"strings 提取"评测（ir.md origin=strings）。测试标记总会嵌入。rng 给出时填充确定地取自 rng。"""
    import random as _random
    r = rng or _random.Random("binary_blob")
    items = [TEST_MARKER] + [f for f in fields if f]
    buf = bytearray(magic + struct_pack_u32(len(items)))
    for i, f in enumerate(items):
        buf += bytes(r.randrange(256) for _ in range(24 + 8 * (i % 3)))
        buf += b"\x00" + f.encode("utf-8") + b"\x00"
        buf += bytes(r.randrange(256) for _ in range(16))
        buf += b"\x00\x00" + f.encode(encoding) + b"\x00\x00"
    while len(buf) < size:
        buf += bytes(r.randrange(256) for _ in range(min(256, size - len(buf))))
    art = Artifact(data=bytes(buf), texts=list(items), ext="bin", meta={"magic": magic.hex()})
    save(art, path)
    return art


def struct_pack_u32(n: int) -> bytes:
    return n.to_bytes(4, "little")


__all__ += ["SOURCE_LANGS", "write_source", "write_rst", "write_adoc", "toml_dump", "write_toml", "write_noext",
            "binary_blob"]
