"""邮件与网页归档格式：eml（RFC 5322 / MIME）、mht / mhtml（RFC 2557）、html（可带蜜标外链）。

全部手工拼装 MIME 结构（不使用 email 库的生成器），以保证输出逐字节确定：
  * boundary 由内容哈希（或调用方传入）生成，绝不使用随机 boundary；
  * Date 由 dt 决定，Message-ID 固定或由内容哈希生成；
  * 换行统一 CRLF；所有头部均为 7bit ASCII（非 ASCII 用 RFC 2047 / RFC 2231 编码）；
  * Content-Type 由内置扩展名表决定，不调用 mimetypes（Windows 上 mimetypes 会读注册表，结果因机器而异）。

公共函数：
    eml(...)          生成 .eml（纯文本 / HTML 正文、multipart/alternative、附件、内嵌 cid 图片、Received 链）
    mht(...)          生成 .mht（multipart/related; type="text/html"，HTML + 资源，Content-Location）
    mhtml(...)        同 mht，扩展名为 mhtml
    html_page(...)    生成独立 .html，可带指向保留域名的外链图片 / 脚本（蜜标样本）
    received_header(...)  生成一条虚构的 Received 头
    encode_header_value(...) / format_address(...)  RFC 2047 编码工具
    placeholder_png(...)  生成一个纯色小 PNG（用于内嵌图片样本）
    parse_texts(data)     用 email 标准库解析 eml/mht，返回可抽取文本（供核验）
"""
from __future__ import annotations

import base64
import binascii
import datetime as _dt
import hashlib
import html as _html
import html.parser as _hp
import re
import struct
import urllib.parse
import zlib
from typing import Iterable, Optional, Sequence, Union

from .common import Artifact, DEFAULT_DT, TEST_MARKER, TEST_MARKER_LINE, rfc2822, save

__all__ = [
    "eml", "mht", "mhtml", "html_page", "received_header", "encode_header_value", "format_address",
    "placeholder_png", "parse_texts", "content_type_for", "CRLF",
]

CRLF = "\r\n"

# 固定的扩展名 -> MIME 类型表（不使用 mimetypes，保证跨平台一致）
_CTYPES = {
    "txt": "text/plain", "csv": "text/csv", "log": "text/plain", "ini": "text/plain", "conf": "text/plain",
    "cfg": "text/plain", "md": "text/markdown", "json": "application/json", "xml": "application/xml",
    "htm": "text/html", "html": "text/html", "css": "text/css", "js": "application/javascript",
    "pdf": "application/pdf", "zip": "application/zip", "gz": "application/gzip", "tgz": "application/gzip",
    "7z": "application/x-7z-compressed", "rar": "application/vnd.rar", "tar": "application/x-tar",
    "bz2": "application/x-bzip2", "xz": "application/x-xz",
    "doc": "application/msword", "xls": "application/vnd.ms-excel", "ppt": "application/vnd.ms-powerpoint",
    "docx": "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    "docm": "application/vnd.ms-word.document.macroEnabled.12",
    "xlsx": "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    "xlsm": "application/vnd.ms-excel.sheet.macroEnabled.12",
    "pptx": "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    "odt": "application/vnd.oasis.opendocument.text", "rtf": "application/rtf",
    "png": "image/png", "jpg": "image/jpeg", "jpeg": "image/jpeg", "gif": "image/gif", "bmp": "image/bmp",
    "tif": "image/tiff", "tiff": "image/tiff", "webp": "image/webp", "svg": "image/svg+xml",
    "eml": "message/rfc822", "mht": "multipart/related", "mhtml": "multipart/related",
    "pem": "application/x-pem-file", "crt": "application/x-x509-ca-cert", "cer": "application/pkix-cert",
    "p12": "application/x-pkcs12", "pfx": "application/x-pkcs12", "kdbx": "application/octet-stream",
    "sql": "application/sql", "sqlite": "application/vnd.sqlite3", "db": "application/octet-stream",
    "ics": "text/calendar", "vcf": "text/vcard",
}


def content_type_for(filename: str, default: str = "application/octet-stream") -> str:
    """按扩展名查内置 MIME 类型表（与平台无关）。

    filename  文件名（只看最后一个扩展名，大小写不敏感）
    default   查不到时返回的类型
    返回      MIME 类型字符串
    """
    ext = filename.rsplit(".", 1)[-1].lower() if "." in filename else ""
    return _CTYPES.get(ext, default)


# ---------------------------------------------------------------------------
# RFC 2047 / RFC 2231 头部编码
# ---------------------------------------------------------------------------

def _is_plain_ascii(s: str) -> bool:
    return all(0x20 <= ord(c) < 0x7F for c in s) and "=?" not in s


def _encoded_words(s: str, charset: str = "utf-8", max_word: int = 60) -> list:
    """把字符串编码成若干个 =?CHARSET?B?...?= 词，每个词不超过 max_word 字符（RFC 2047 上限 75；取 60 以便
    头部名、参数名与编码词同处一行时仍不超过 76 字符），且不拆开多字节字符。"""
    cs = charset.upper()
    overhead = len("=?%s?B??=" % cs)
    max_b64 = max_word - overhead
    max_raw = (max_b64 // 4) * 3
    words, cur = [], b""
    for ch in s:
        b = ch.encode(charset)
        if cur and len(cur) + len(b) > max_raw:
            words.append("=?%s?B?%s?=" % (cs, base64.b64encode(cur).decode("ascii")))
            cur = b""
        cur += b
    if cur or not words:
        words.append("=?%s?B?%s?=" % (cs, base64.b64encode(cur).decode("ascii")))
    return words


def encode_header_value(s: str, charset: str = "utf-8") -> list:
    """把头部取值转成"可折行的词元"列表。

    纯可打印 ASCII 且不含 "=?" 的文本按空格切分原样保留；否则整体编码成 RFC 2047 B 编码词。
    s        原始文本
    charset  编码词使用的字符集（默认 utf-8；也可用 gbk / gb18030 生成 =?GBK?B?...?=）
    返回     词元列表（由 _fold 以空格 / CRLF+空格 连接）
    """
    if _is_plain_ascii(s):
        return s.split(" ") if s else [""]
    return _encoded_words(s, charset)


_SPECIALS = set('()<>[]:;@\\,."')


def format_address(addr, charset: str = "utf-8") -> list:
    """把一个地址格式化为词元列表。

    addr     "张三 <zhangsan@example.com>"、("张三", "zhangsan@example.com") 或 "a@example.com"
    charset  显示名的编码字符集
    返回     词元列表；显示名非 ASCII 时用 RFC 2047 编码词（不放进引号，符合 RFC 2047 §5）
    """
    import email.utils
    if isinstance(addr, (tuple, list)):
        name, mail = addr[0], addr[1]
    else:
        name, mail = email.utils.parseaddr(str(addr))
        if not mail:
            raise ValueError("无法解析地址：%r" % (addr,))
    if not name:
        return [mail]
    if _is_plain_ascii(name):
        if any(c in _SPECIALS for c in name):
            q = '"' + name.replace("\\", "\\\\").replace('"', '\\"') + '"'
            return [q, "<%s>" % mail]
        return name.split(" ") + ["<%s>" % mail]
    return _encoded_words(name, charset) + ["<%s>" % mail]


def _fold(name: str, tokens: Sequence[str], limit: int = 76) -> str:
    """把词元拼成一行头部，超过 limit 时在词元之间以 CRLF + 空格 折行。返回不带结尾 CRLF 的头部文本。"""
    line = name + ":"
    out = []
    for tok in tokens:
        if len(line) + 1 + len(tok) > limit and line.strip() != name + ":":
            out.append(line)
            line = " " + tok
        else:
            line += " " + tok
    out.append(line)
    return CRLF.join(out)


def _addr_list_tokens(addrs, charset: str) -> list:
    if isinstance(addrs, (str, tuple)):
        addrs = [addrs]
    toks: list = []
    items = list(addrs)
    for i, a in enumerate(items):
        t = format_address(a, charset)
        if i < len(items) - 1:
            t = t[:-1] + [t[-1] + ","]
        toks.extend(t)
    return toks


def _addr_texts(addrs) -> list:
    import email.utils
    if addrs is None:
        return []
    if isinstance(addrs, (str, tuple)):
        addrs = [addrs]
    out = []
    for a in addrs:
        if isinstance(a, (tuple, list)):
            name, mail = a[0], a[1]
        else:
            name, mail = email.utils.parseaddr(str(a))
        if name:
            out.append(name)
        out.append(mail)
    return out


def _param_value(name: str, value: str, charset: str = "utf-8") -> list:
    """生成 Content-Type 参数 name="..." 的词元：ASCII 直接加引号；非 ASCII 用 RFC 2047 编码词放进引号
    （RFC 2047 本不允许，但 Outlook / Thunderbird / Foxmail 等普遍如此书写，各主流解析器均支持）。"""
    if _is_plain_ascii(value) and '"' not in value and "\\" not in value:
        return ['%s="%s"' % (name, value)]
    words = _encoded_words(value, charset)
    if len(words) == 1:
        return ['%s="%s"' % (name, words[0])]
    return ['%s="%s' % (name, words[0])] + words[1:-1] + ['%s"' % words[-1]]


def _rfc2231_params(name: str, value: str, chunk: int = 60) -> list:
    """生成 RFC 2231 参数：ASCII 直接 name="v"；否则 name*=UTF-8''%XX...，过长时用 name*0*= name*1*= 续行。"""
    if _is_plain_ascii(value) and '"' not in value and "\\" not in value:
        return ['%s="%s"' % (name, value)]
    safe = "!#$&+-.^_`|~"
    enc = urllib.parse.quote(value.encode("utf-8"), safe=safe)
    first = "UTF-8''" + enc
    if len(name) + 2 + len(first) <= 70:
        return ["%s*=%s" % (name, first)]
    # 续行：只在字符边界切分（不把一个 UTF-8 多字节字符拆到两段里）
    pieces, cur = [], "UTF-8''"
    for ch in value:
        q = urllib.parse.quote(ch.encode("utf-8"), safe=safe)
        if len(cur) + len(q) > chunk and cur not in ("", "UTF-8''"):
            pieces.append(cur)
            cur = ""
        cur += q
    pieces.append(cur)
    return ["%s*%d*=%s" % (name, n, p) for n, p in enumerate(pieces)]


def _join_params(main: str, params: list) -> list:
    """把 "type/subtype" 与参数词元组合成词元列表（参数之间用 ;）。"""
    toks = [main + (";" if params else "")]
    for i, p in enumerate(params):
        if isinstance(p, list):
            seg = list(p)
        else:
            seg = [p]
        if i < len(params) - 1:
            seg[-1] = seg[-1] + ";"
        toks.extend(seg)
    return toks


# ---------------------------------------------------------------------------
# MIME 部件拼装
# ---------------------------------------------------------------------------

def _b64_body(data: bytes) -> bytes:
    return base64.encodebytes(data).replace(b"\n", b"\r\n").rstrip(b"\r\n")


def _qp_body(text_bytes: bytes) -> bytes:
    # 统一 LF 后用 b2a_qp 编码（软换行 "=\n"），再全部换成 CRLF
    norm = text_bytes.replace(b"\r\n", b"\n").replace(b"\r", b"\n")
    q = binascii.b2a_qp(norm, quotetabs=False, istext=True, header=False)
    return q.replace(b"\n", b"\r\n")


def _encode_body(data: bytes, cte: str) -> bytes:
    cte = cte.lower()
    if cte == "base64":
        return _b64_body(data)
    if cte == "quoted-printable":
        return _qp_body(data)
    if cte in ("7bit", "8bit"):
        return data.replace(b"\r\n", b"\n").replace(b"\r", b"\n").replace(b"\n", b"\r\n")
    raise ValueError("不支持的 Content-Transfer-Encoding：%s" % cte)


class _Part:
    """一个已序列化的 MIME 部件（headers 为已折行的头部文本列表，body 为已编码字节）。"""

    def __init__(self, headers: list, body: bytes):
        self.headers = headers
        self.body = body

    def bytes(self) -> bytes:
        return (CRLF.join(self.headers) + CRLF + CRLF).encode("ascii") + self.body


def _make_boundary(kind: str, children: list, seed: str) -> str:
    h = hashlib.sha256(seed.encode("utf-8"))
    h.update(kind.encode("ascii"))
    for c in children:
        h.update(c.bytes())
    # "=_" 不可能出现在 base64 / quoted-printable 编码后的内容里
    return "----=_%s_%s" % (kind, h.hexdigest()[:24].upper())


def _multipart(subtype: str, children: list, seed: str, boundary: Optional[str] = None,
               extra_params: Optional[list] = None, preamble: str = "",
               kind: Optional[str] = None) -> _Part:
    b = boundary or _make_boundary(kind or subtype.capitalize(), children, seed)
    for c in children:
        if ("--" + b).encode("ascii") in c.bytes():
            raise ValueError("boundary %r 出现在部件内容中，请换一个" % b)
    params = list(extra_params or []) + ['boundary="%s"' % b]
    headers = [_fold("Content-Type", _join_params("multipart/" + subtype, params))]
    body = b""
    if preamble:
        body += preamble.encode("ascii") + b"\r\n\r\n"
    for c in children:
        body += b"--" + b.encode("ascii") + b"\r\n" + c.bytes() + b"\r\n"
    body += b"--" + b.encode("ascii") + b"--\r\n"
    return _Part(headers, body)


def _text_part(text: str, subtype: str, charset: str, cte: str) -> _Part:
    data = text.encode(charset)
    headers = [
        _fold("Content-Type", _join_params("text/" + subtype, ['charset="%s"' % charset])),
        "Content-Transfer-Encoding: " + cte,
    ]
    return _Part(headers, _encode_body(data, cte))


# ---------------------------------------------------------------------------
# HTML 文本抽取（用于 texts）
# ---------------------------------------------------------------------------

class _TextGrab(_hp.HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.parts: list = []
        self.attrs: list = []
        self._skip = 0

    def handle_starttag(self, tag, attrs):
        if tag in ("script", "style"):
            self._skip += 1
        for k, v in attrs:
            if v and k in ("src", "href", "alt", "title", "content", "action", "data"):
                self.attrs.append(v)

    def handle_endtag(self, tag):
        if tag in ("script", "style") and self._skip:
            self._skip -= 1

    def handle_data(self, data):
        if not self._skip and data.strip():
            self.parts.append(data.strip())

    def handle_comment(self, data):
        if data.strip():
            self.attrs.append(data.strip())


def _html_texts(html: str) -> tuple:
    g = _TextGrab()
    g.feed(html)
    g.close()
    return g.parts, g.attrs


def _bytes_of(data) -> bytes:
    if isinstance(data, Artifact):
        return data.data
    if isinstance(data, str):
        return data.encode("utf-8")
    return bytes(data)


# ---------------------------------------------------------------------------
# Received 头
# ---------------------------------------------------------------------------

def received_header(*, from_host: str, from_ip: str, by_host: str, dt: Optional[_dt.datetime] = None,
                    with_proto: str = "ESMTPS", smtp_id: Optional[str] = None, for_addr: Optional[str] = None,
                    helo: Optional[str] = None) -> str:
    """生成一条虚构的 Received 头的取值（不含 "Received:"）。

    from_host  对端主机名（请用保留域名，如 mail.example.net）
    from_ip    对端 IP（请用文档地址段，如 198.51.100.25）
    by_host    本端主机名（如 mx1.example.com）
    dt         时间（默认 DEFAULT_DT）
    with_proto 协议（SMTP / ESMTP / ESMTPS / ESMTPSA / LMTP）
    smtp_id    队列 ID（默认由前几项哈希得到，确定）
    for_addr   for <...> 收件人
    helo       HELO 名（默认同 from_host）
    返回       取值字符串，可直接放进 eml(received=[...])
    """
    if smtp_id is None:
        smtp_id = hashlib.sha256(("%s|%s|%s|%s" % (from_host, from_ip, by_host, rfc2822(dt))).encode()).hexdigest()[:12].upper()
    s = "from %s (%s [%s]) by %s with %s id %s" % (helo or from_host, from_host, from_ip, by_host, with_proto, smtp_id)
    if for_addr:
        s += " for <%s>" % for_addr
    return s + "; " + rfc2822(dt)


# ---------------------------------------------------------------------------
# 小 PNG
# ---------------------------------------------------------------------------

def placeholder_png(width: int = 16, height: int = 16, rgb: tuple = (0x33, 0x66, 0x99)) -> bytes:
    """生成纯色 RGB PNG（确定性；zlib 压缩级别固定 9）。

    width, height  尺寸（像素）
    rgb            颜色三元组
    返回           PNG 字节
    """
    def chunk(t: bytes, d: bytes) -> bytes:
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    row = b"\x00" + bytes(rgb) * width
    raw = row * height
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")


# ---------------------------------------------------------------------------
# eml
# ---------------------------------------------------------------------------

_CTYPE_CHARSET_RE = re.compile(r'(?i);\s*charset\s*=\s*"?([A-Za-z0-9._:-]+)')


def _norm_attachment(a) -> dict:
    if isinstance(a, dict):
        d = dict(a)
    elif isinstance(a, (tuple, list)):
        d = {"filename": a[0], "data": a[1]}
        if len(a) > 2 and a[2]:
            d["content_type"] = a[2]
    else:
        raise TypeError("附件应为 dict 或 (filename, data[, content_type])")
    if "filename" not in d or "data" not in d:
        raise ValueError("附件必须有 filename 与 data")
    return d


def _ensure_marker(text: Optional[str], html: Optional[str], subject: str, marker: bool):
    if not marker:
        return text, html
    if TEST_MARKER in (subject or "") or (text and TEST_MARKER in text) or (html and TEST_MARKER in html):
        return text, html
    if text is not None:
        text = text.rstrip("\r\n") + "\n\n" + TEST_MARKER_LINE + "\n"
    if html is not None:
        tag = "<p>%s</p>" % _html.escape(TEST_MARKER_LINE)
        low = html.lower()
        i = low.rfind("</body>")
        html = html[:i] + tag + "\n" + html[i:] if i >= 0 else html + "\n" + tag + "\n"
    return text, html


def eml(*, subject: str, sender, to, cc=None, bcc=None, reply_to=None,
        text: Optional[str] = None, html: Optional[str] = None,
        attachments: Iterable = (), inline_images: Iterable = (),
        dt: Optional[_dt.datetime] = None, message_id: Optional[str] = None,
        in_reply_to: Optional[str] = None, references: Optional[Sequence[str]] = None,
        x_mailer: Optional[str] = None, received: Iterable[str] = (),
        extra_headers: Iterable = (), charset: str = "utf-8",
        body_encoding: str = "base64", boundary_seed: Optional[str] = None,
        boundaries: Optional[dict] = None, marker: bool = True,
        path=None) -> Artifact:
    """生成确定性的 .eml 邮件。

    subject        主题（非 ASCII 自动编码为 =?UTF-8?B?...?=）
    sender         发件人："张三 <zhangsan@example.com>" 或 ("张三", "zhangsan@example.com")
    to / cc / bcc  收件人：单个地址或地址列表（bcc 会写进头部，模拟"已发送"副本）
    reply_to       Reply-To 地址（单个或列表）
    text           纯文本正文（str）
    html           HTML 正文（str）；与 text 同时给出时生成 multipart/alternative
    attachments    附件列表：dict(filename=, data=bytes|str|Artifact, content_type=可选) 或 (filename, data[, ctype])。
                   中文文件名同时写 Content-Type 的 name="=?UTF-8?B?...?="（RFC 2047）与
                   Content-Disposition 的 filename*=UTF-8''...（RFC 2231，过长时 filename*0*= 续行）。
                   content_type="message/rfc822" 时按 7bit/8bit 原样嵌入（邮件中的邮件）。
    inline_images  内嵌图片：dict(cid=, filename=, data=, content_type=可选)；HTML 里用 src="cid:<cid>" 引用，
                   生成 multipart/related（type= 根部件类型）
    dt             Date 头时间（naive 按 +08:00）
    message_id     Message-ID（含或不含尖括号）；默认由主题/发件人/时间哈希生成 <hex.hex@发件域>
    in_reply_to / references  回复链头部
    x_mailer       X-Mailer 头，如 "Microsoft Outlook 16.0"、"Foxmail 7.2"
    received       Received 头取值列表（最新的在前），可用 received_header() 生成；须为虚构保留地址
    extra_headers  额外头部 [(name, value)]，非 ASCII 值自动 RFC 2047 编码
    charset        正文与头部编码词的字符集（utf-8 / gbk / gb18030 / big5 等）
    body_encoding  正文的 Content-Transfer-Encoding：base64 / quoted-printable / 8bit
    boundary_seed  参与 boundary 哈希的种子串（默认空）；同样内容同样 seed 得到同样 boundary
    boundaries     直接指定 boundary：{"mixed": "...", "related": "...", "alternative": "..."}
    marker         True 时若主题/正文都没有测试标记，则在正文末尾追加 TEST_MARKER_LINE
    path           给出时同时写盘
    返回           Artifact(ext="eml")；texts 含主题、发件人/收件人显示名与地址、正文文字、HTML 可见文字与
                   链接、附件文件名、文本类附件内容（Artifact 附件则并入其 texts）；
                   meta 含 message_id、boundaries、attachments、cids
    """
    if text is None and html is None:
        raise ValueError("text 与 html 至少给一个")
    dt = DEFAULT_DT if dt is None else dt
    seed = boundary_seed or ""
    boundaries = dict(boundaries or {})
    text, html = _ensure_marker(text, html, subject, marker)
    attachments = [_norm_attachment(a) for a in attachments]
    inline_images = [dict(i) for i in inline_images]
    texts: list = [subject]
    texts += _addr_texts(sender) + _addr_texts(to) + _addr_texts(cc) + _addr_texts(bcc) + _addr_texts(reply_to)

    # ---- 正文
    body_parts = []
    if text is not None:
        body_parts.append(_text_part(text, "plain", charset, body_encoding))
        texts.append(text)
    if html is not None:
        body_parts.append(_text_part(html, "html", charset, body_encoding))
        vis, attrs = _html_texts(html)
        texts += vis + attrs
    if len(body_parts) == 2:
        body = _multipart("alternative", body_parts, seed, boundaries.get("alternative"), kind="Alt")
        root_type = "multipart/alternative"
    else:
        body = body_parts[0]
        root_type = "text/plain" if text is not None else "text/html"

    # ---- 内嵌图片
    cids = []
    if inline_images:
        kids = [body]
        for img in inline_images:
            cid = str(img["cid"]).strip("<>")
            fn = img.get("filename") or cid.split("@")[0]
            ctype = img.get("content_type") or content_type_for(fn, "image/png")
            hdr = [
                _fold("Content-Type", _join_params(ctype, [_param_value("name", fn, charset)])),
                "Content-Transfer-Encoding: base64",
                "Content-ID: <%s>" % cid,
                _fold("Content-Disposition", _join_params("inline", _rfc2231_params("filename", fn))),
            ]
            kids.append(_Part(hdr, _b64_body(_bytes_of(img["data"]))))
            cids.append(cid)
            texts.append(fn)
        body = _multipart("related", kids, seed, boundaries.get("related"),
                          extra_params=['type="%s"' % root_type], kind="Rel")

    # ---- 附件
    att_meta = []
    if attachments:
        kids = [body]
        for a in attachments:
            fn = str(a["filename"])
            data = a["data"]
            raw = _bytes_of(data)
            ctype = a.get("content_type") or content_type_for(fn)
            if ctype == "message/rfc822":
                cte = "7bit" if all(b < 0x80 for b in raw) else "8bit"
                enc = _encode_body(raw, cte)
                hdr = [_fold("Content-Type", _join_params(ctype, [_param_value("name", fn, charset)])),
                       "Content-Transfer-Encoding: " + cte]
            else:
                enc = _b64_body(raw)
                params = [_param_value("name", fn, charset)]
                if ctype.startswith("text/") and not _CTYPE_CHARSET_RE.search(ctype):
                    # content_type 已自带 charset（如 "text/plain; charset=gbk"）时不再重复写，否则头部会有两个 charset 参数
                    params.insert(0, 'charset="%s"' % a.get("charset", "utf-8"))
                hdr = [_fold("Content-Type", _join_params(ctype, params)),
                       "Content-Transfer-Encoding: base64"]
            hdr.append(_fold("Content-Disposition", _join_params("attachment", _rfc2231_params("filename", fn))))
            kids.append(_Part(hdr, enc))
            texts.append(fn)
            if isinstance(data, Artifact):
                texts += [t for t in data.texts if t not in texts]
            elif ctype.startswith("text/") or ctype in ("application/json", "application/xml", "message/rfc822"):
                m_cs = _CTYPE_CHARSET_RE.search(ctype)
                try:
                    texts.append(raw.decode(a.get("charset") or (m_cs.group(1) if m_cs else "utf-8")))
                except (UnicodeDecodeError, LookupError):
                    pass
            att_meta.append({"filename": fn, "content_type": ctype, "size": len(raw)})
        body = _multipart("mixed", kids, seed, boundaries.get("mixed"), kind="Mix")

    # ---- 头部
    import email.utils
    sender_mail = email.utils.parseaddr(sender if isinstance(sender, str) else "<%s>" % sender[1])[1]
    domain = sender_mail.split("@")[-1] if "@" in sender_mail else "example.com"
    if message_id is None:
        h = hashlib.sha256(("%s|%s|%s" % (subject, sender_mail, rfc2822(dt))).encode("utf-8")).hexdigest()
        message_id = "<%s.%s@%s>" % (h[:16].upper(), h[16:24].upper(), domain)
    elif not message_id.startswith("<"):
        message_id = "<%s>" % message_id

    hdrs = []
    for r in received:
        hdrs.append(_fold("Received", str(r).split(" ")))
    hdrs.append(_fold("From", _addr_list_tokens(sender, charset)))
    hdrs.append(_fold("To", _addr_list_tokens(to, charset)))
    if cc:
        hdrs.append(_fold("Cc", _addr_list_tokens(cc, charset)))
    if bcc:
        hdrs.append(_fold("Bcc", _addr_list_tokens(bcc, charset)))
    if reply_to:
        hdrs.append(_fold("Reply-To", _addr_list_tokens(reply_to, charset)))
    hdrs.append(_fold("Subject", encode_header_value(subject, charset)))
    hdrs.append("Date: " + rfc2822(dt))
    hdrs.append("Message-ID: " + message_id)
    if in_reply_to:
        hdrs.append("In-Reply-To: " + (in_reply_to if in_reply_to.startswith("<") else "<%s>" % in_reply_to))
    if references:
        hdrs.append(_fold("References", [r if r.startswith("<") else "<%s>" % r for r in references]))
    if x_mailer:
        hdrs.append(_fold("X-Mailer", encode_header_value(x_mailer, charset)))
    for k, v in extra_headers:
        hdrs.append(_fold(k, encode_header_value(str(v), charset)))
        if not _is_plain_ascii(str(v)):
            texts.append(str(v))
    hdrs.append("MIME-Version: 1.0")
    bbody = body.body
    if body.headers[0].startswith("Content-Type: multipart/"):
        bbody = b"This is a multi-part message in MIME format.\r\n\r\n" + bbody
    msg = _Part(hdrs + body.headers, bbody)
    data = msg.bytes()
    if not data.endswith(b"\r\n"):
        data += b"\r\n"
    meta = {"message_id": message_id, "attachments": att_meta, "cids": cids,
            "boundaries": _collect_boundaries(data)}
    art = Artifact(data=data, texts=[t for t in texts if t], ext="eml", meta=meta)
    save(art, path)
    return art


def _collect_boundaries(data: bytes) -> list:
    import re
    return sorted(set(m.decode() for m in re.findall(rb'boundary="([^"]+)"', data)))


# ---------------------------------------------------------------------------
# mht / mhtml
# ---------------------------------------------------------------------------

def _norm_resource(r) -> dict:
    if isinstance(r, dict):
        d = dict(r)
    else:
        d = {"location": r[0], "data": r[1]}
        if len(r) > 2 and r[2]:
            d["content_type"] = r[2]
    if "location" not in d or "data" not in d:
        raise ValueError("资源必须有 location 与 data")
    return d


def mht(*, html: str, resources: Iterable = (), title: Optional[str] = None,
        page_url: str = "http://intranet.example.com/docs/page.htm", dt: Optional[_dt.datetime] = None,
        style: str = "ie", charset: str = "utf-8", html_encoding: str = "quoted-printable",
        boundary: Optional[str] = None, marker: bool = True, ext: str = "mht", path=None) -> Artifact:
    """生成 MHTML 网页归档（RFC 2557）。

    html          根 HTML 文本。资源可用相对路径（相对 page_url 解析）或绝对 URL 引用
    resources     资源列表：dict(location=, data=, content_type=可选, content_id=可选) 或 (location, data[, ctype])；
                  location 写进 Content-Location（相对时按 page_url 解析成绝对 URL）
    title         Subject 头（默认取 HTML 的 <title>）
    page_url      根部件的 Content-Location（请用保留域名）
    dt            Date 头时间
    style         "ie"（From: <Saved by Windows Internet Explorer 11>，----=_NextPart_ 边界，X-MimeOLE）
                  或 "blink"（From: <Saved by Blink>，Snapshot-Content-Location）
    charset       HTML 字符集
    html_encoding HTML 部件的传输编码：quoted-printable（IE/Chrome 默认）或 base64
    boundary      直接指定 boundary（默认由内容哈希生成）
    marker        True 时若 HTML 中没有测试标记，在 </body> 前追加一段
    ext           扩展名（mht 或 mhtml）
    path          给出时同时写盘
    返回          Artifact；texts 含标题、HTML 可见文字与链接、资源文件名、文本类资源内容；
                  meta 含 locations（所有 Content-Location）
    """
    _, html = _ensure_marker(None, html, title or "", marker)
    if title is None:
        import re
        m = re.search(r"<title[^>]*>(.*?)</title>", html, re.I | re.S)
        title = _html.unescape(m.group(1).strip()) if m else "MHTML Document"
    dt = DEFAULT_DT if dt is None else dt
    texts = [title]
    vis, attrs = _html_texts(html)
    texts += vis + attrs
    root = _text_part(html, "html", charset, html_encoding)
    root.headers.append("Content-Location: " + page_url)
    kids = [root]
    locations = [page_url]
    for r in (_norm_resource(x) for x in resources):
        loc = urllib.parse.urljoin(page_url, r["location"])
        raw = _bytes_of(r["data"])
        fn = urllib.parse.unquote(urllib.parse.urlsplit(loc).path.rsplit("/", 1)[-1])
        ctype = r.get("content_type") or content_type_for(fn)
        hdr = [_fold("Content-Type", [ctype]), "Content-Transfer-Encoding: base64"]
        if r.get("content_id"):
            hdr.append("Content-ID: <%s>" % str(r["content_id"]).strip("<>"))
        hdr.append("Content-Location: " + _ascii_url(loc))
        kids.append(_Part(hdr, _b64_body(raw)))
        locations.append(_ascii_url(loc))
        texts.append(fn)
        if ctype.startswith("text/") and ctype != "text/html":
            try:
                texts.append(raw.decode("utf-8"))
            except UnicodeDecodeError:
                pass
        if isinstance(r["data"], Artifact):
            texts += r["data"].texts
    if style == "ie":
        if boundary is None:
            h = hashlib.sha256(b"".join(k.bytes() for k in kids)).hexdigest().upper()
            boundary = "----=_NextPart_000_%s_%s.%s" % (h[:4], h[4:12], h[12:20])
        mp = _multipart("related", kids, "", boundary, extra_params=['type="text/html"'], preamble=
                        "This is a multi-part message in MIME format.")
        hdrs = ["From: <Saved by Windows Internet Explorer 11>",
                _fold("Subject", encode_header_value(title, charset)),
                "Date: " + rfc2822(dt), "MIME-Version: 1.0"]
        tail = ["X-MimeOLE: Produced By Microsoft MimeOLE V6.1.7601.24158"]
    elif style == "blink":
        if boundary is None:
            h = hashlib.sha256(b"".join(k.bytes() for k in kids)).hexdigest()
            boundary = "----MultipartBoundary--%s----" % h[:42]
        mp = _multipart("related", kids, "", boundary, extra_params=['type="text/html"'], preamble="")
        hdrs = ["From: <Saved by Blink>", "Snapshot-Content-Location: " + page_url,
                _fold("Subject", encode_header_value(title, charset)),
                "Date: " + rfc2822(dt), "MIME-Version: 1.0"]
        tail = []
    else:
        raise ValueError("style 只能是 ie 或 blink")
    # 多行参数格式：Content-Type: multipart/related;\r\n\ttype="text/html";\r\n\tboundary="..."
    ctype_hdr = 'Content-Type: multipart/related;\r\n\ttype="text/html";\r\n\tboundary="%s"' % boundary
    msg = _Part(hdrs + [ctype_hdr] + tail, mp.body)
    data = msg.bytes()
    art = Artifact(data=data, texts=[t for t in texts if t], ext=ext,
                   meta={"locations": locations, "boundary": boundary})
    save(art, path)
    return art


def mhtml(**kw) -> Artifact:
    """同 mht()，但扩展名为 mhtml（参数完全相同）。"""
    kw.setdefault("ext", "mhtml")
    return mht(**kw)


def _ascii_url(u: str) -> str:
    return urllib.parse.quote(u, safe=":/?#[]@!$&'()*+,;=%-._~")


# ---------------------------------------------------------------------------
# html（蜜标）
# ---------------------------------------------------------------------------

_RESERVED = ("example", "example.com", "example.net", "example.org", "test", "invalid", "localhost")


def _check_reserved(url: str) -> None:
    host = (urllib.parse.urlsplit(url).hostname or "").lower().rstrip(".")
    if not any(host == s or host.endswith("." + s) for s in _RESERVED):
        raise ValueError("外链必须指向保留域名（example.com/.net/.org、*.example、*.test、*.invalid）：%s" % url)


def html_page(*, title: str, paragraphs: Iterable[str] = (), body_html: Optional[str] = None,
              canary_id: Optional[str] = None, tracking_pixel: Optional[str] = None,
              script_src: Optional[str] = None, stylesheet: Optional[str] = None,
              links: Iterable = (), author: Optional[str] = None, comment: Optional[str] = None,
              lang: str = "zh-CN", charset: str = "utf-8", newline: str = "\r\n",
              allow_any_host: bool = False, marker: bool = True, path=None) -> Artifact:
    """生成独立 HTML 页面，可选外链图片 / 脚本 / 样式（蜜标样本）。

    title           <title> 与 <h1>
    paragraphs      段落文本列表（自动转义）
    body_html       额外的原样 HTML 片段（放在段落之后，不转义）
    canary_id       蜜标 ID；给出且未显式指定 tracking_pixel / script_src 时，自动使用
                    https://canary.example.com/t.gif?id=<id> 与 https://canary.example.com/t.js?id=<id>
    tracking_pixel  1x1 外链图片 URL（<img width=1 height=1>）
    script_src      外链脚本 URL（<script src=...>）
    stylesheet      外链样式表 URL（<link rel=stylesheet>）
    links           超链接 [(文字, URL)]
    author          <meta name="author">
    comment         HTML 注释内容（<!-- ... -->，解析器常忽略，可用来放隐藏埋设值）
    lang / charset  <html lang> 与 <meta charset>；文件按 charset 编码
    newline         换行符（默认 CRLF）
    allow_any_host  False 时所有外链必须指向保留域名，否则抛 ValueError（防止误用真实蜜标域名）
    marker          True 时若正文没有测试标记，追加一段 TEST_MARKER_LINE
    path            给出时同时写盘
    返回            Artifact(ext="html")；texts 含标题、段落、可见文字、外链 URL、注释；meta 含 external_urls
    """
    if canary_id is not None:
        q = urllib.parse.quote(canary_id, safe="")
        tracking_pixel = tracking_pixel or "https://canary.example.com/t.gif?id=" + q
        script_src = script_src or "https://canary.example.com/t.js?id=" + q
    links = list(links)
    ext_urls = [u for u in (tracking_pixel, script_src, stylesheet) if u] + [u for _, u in links]
    if not allow_any_host:
        for u in ext_urls:
            _check_reserved(u)
    paragraphs = list(paragraphs)
    if marker and TEST_MARKER not in title and not any(TEST_MARKER in p for p in paragraphs) \
            and TEST_MARKER not in (body_html or "") and TEST_MARKER not in (comment or ""):
        paragraphs.append(TEST_MARKER_LINE)
    e, a = _html.escape, (lambda s: _html.escape(s, quote=True))
    L = ["<!DOCTYPE html>", '<html lang="%s">' % a(lang), "<head>",
         '<meta charset="%s">' % a(charset), "<title>%s</title>" % e(title)]
    if author:
        L.append('<meta name="author" content="%s">' % a(author))
    if stylesheet:
        L.append('<link rel="stylesheet" href="%s">' % a(stylesheet))
    L.append("</head>")
    L.append("<body>")
    if comment:
        L.append("<!-- %s -->" % comment.replace("--", "- -"))
    L.append("<h1>%s</h1>" % e(title))
    for p in paragraphs:
        L.append("<p>%s</p>" % e(p))
    if links:
        L.append("<ul>")
        for t, u in links:
            L.append('<li><a href="%s">%s</a></li>' % (a(u), e(t)))
        L.append("</ul>")
    if body_html:
        L.append(body_html)
    if tracking_pixel:
        L.append('<img src="%s" width="1" height="1" alt="" style="border:0">' % a(tracking_pixel))
    if script_src:
        L.append('<script src="%s"></script>' % a(script_src))
    L += ["</body>", "</html>", ""]
    doc = newline.join(L)
    vis, attrs = _html_texts(doc)
    texts = [title] + paragraphs + [v for v in vis if v not in paragraphs and v != title] + attrs
    if author:
        texts.append(author)
    seen, uniq = set(), []
    for t in texts:
        if t and t not in seen:
            seen.add(t)
            uniq.append(t)
    art = Artifact(data=doc.encode(charset), texts=uniq, ext="html", meta={"external_urls": ext_urls})
    save(art, path)
    return art


# ---------------------------------------------------------------------------
# 解析（核验用）
# ---------------------------------------------------------------------------

def parse_texts(data: bytes) -> list:
    """用 email 标准库（policy.default）解析 eml / mht，返回头部解码值、正文文字、附件名与文本附件内容。

    data  eml 或 mht 字节
    返回  文本列表（供 validate 等核验埋设值）
    """
    import email
    from email import policy
    msg = email.message_from_bytes(data, policy=policy.default)
    out = []

    def heads(m):
        for k in ("Subject", "From", "To", "Cc", "Bcc", "Reply-To"):
            if m.get(k):
                out.append(str(m[k]))
                try:
                    for addr in m[k].addresses:
                        if addr.display_name:
                            out.append(addr.display_name)
                        out.append(addr.addr_spec)
                except AttributeError:
                    pass

    def walk(m):
        heads(m)
        for part in m.walk():
            if part.get_content_type() == "message/rfc822":
                for sub in part.get_payload():
                    heads(sub)
                continue
            if part.is_multipart():
                continue
            fn = part.get_filename()
            if fn:
                out.append(fn)
            ct = part.get_content_type()
            if ct.startswith("text/"):
                try:
                    s = part.get_content()
                except Exception:
                    continue
                if ct == "text/html":
                    vis, attrs = _html_texts(s)
                    out.extend(vis + attrs)
                else:
                    out.append(s)
    walk(msg)
    return out
