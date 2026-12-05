"""[MS-OXMSG] Outlook .msg 邮件写入器与独立解析器。

结构（全部字符串属性用 PT_UNICODE 0x001F，流内容是不带终止符的 UTF-16LE）：
    Root Entry（CLSID {00020D0B-0000-0000-C000-000000000046}）
    ├── __properties_version1.0          顶层头 32 字节（保留 8、NextRecipientID、NextAttachmentID、
    │                                    RecipientCount、AttachmentCount、保留 8）+ 每属性 16 字节
    ├── __substg1.0_XXXXYYYY             可变长属性（XXXX=属性 ID，YYYY=类型，大写十六进制）
    ├── __nameid_version1.0/             命名属性映射（__substg1.0_00020102/00030102/00040102 三个流，本实现为空）
    ├── __recip_version1.0_#00000000/    收件人（属性头 8 字节保留）
    └── __attach_version1.0_#00000000/   附件（属性头 8 字节保留；PidTagAttachMethod=1 ATTACH_BY_VALUE）

__properties 中可变长属性的 size：PT_UNICODE = 字节数 + 2；PT_STRING8 = 字节数 + 1；PT_BINARY = 字节数。
"""
from __future__ import annotations

import datetime as _dt
import email.header
import hashlib
import os
import struct
from typing import Dict, Iterable, List, Optional, Sequence, Tuple, Union

from .cfb import CfbReader, CfbWriter
from .common import Artifact, DEFAULT_DT, filetime, rfc2822, save, TEST_MARKER_LINE

__all__ = ["msg_file", "read_msg", "PT_UNICODE", "PT_STRING8", "PT_BINARY", "PT_LONG", "PT_BOOLEAN",
           "PT_SYSTIME", "PT_I8", "CLSID_MAIL_MESSAGE"]

PT_LONG = 0x0003
PT_BOOLEAN = 0x000B
PT_I8 = 0x0014
PT_STRING8 = 0x001E
PT_UNICODE = 0x001F
PT_SYSTIME = 0x0040
PT_BINARY = 0x0102

CLSID_MAIL_MESSAGE = "{00020D0B-0000-0000-C000-000000000046}"
PROP_FLAGS = 0x00000006  # PROPATTR_READABLE | PROPATTR_WRITABLE

RecipT = Union[str, Tuple[str, str]]


def _encode_props(props: Sequence[Tuple[int, int, object]]) -> Tuple[bytes, List[Tuple[str, bytes]]]:
    """返回 (__properties 中的 16 字节条目串, [(substg 流名, 数据)])。"""
    entries = bytearray()
    streams: List[Tuple[str, bytes]] = []
    for pid, ptype, value in sorted(props, key=lambda t: (t[0], t[1])):
        tag = (pid << 16) | ptype
        if ptype in (PT_UNICODE, PT_STRING8, PT_BINARY):
            if ptype == PT_UNICODE:
                raw = str(value).encode("utf-16-le")
                size = len(raw) + 2
            elif ptype == PT_STRING8:
                raw = value if isinstance(value, bytes) else str(value).encode("cp1252", "replace")
                size = len(raw) + 1
            else:
                raw = bytes(value)
                size = len(raw)
            streams.append(("__substg1.0_%04X%04X" % (pid, ptype), raw))
            entries += struct.pack("<IIII", tag, PROP_FLAGS, size, 0)
        elif ptype == PT_LONG:
            entries += struct.pack("<IIiI", tag, PROP_FLAGS, int(value), 0)
        elif ptype == PT_BOOLEAN:
            entries += struct.pack("<IIB7x", tag, PROP_FLAGS, 1 if value else 0)
        elif ptype == PT_SYSTIME:
            ft = filetime(value) if isinstance(value, _dt.datetime) else int(value)
            entries += struct.pack("<IIQ", tag, PROP_FLAGS, ft)
        elif ptype == PT_I8:
            entries += struct.pack("<IIq", tag, PROP_FLAGS, int(value))
        else:
            raise ValueError("不支持的属性类型 0x%04X" % ptype)
    return bytes(entries), streams


def _parse_recip(r: RecipT) -> Tuple[str, str]:
    if isinstance(r, (tuple, list)):
        return str(r[0]), str(r[1])
    import email.utils
    name, addr = email.utils.parseaddr(r)
    return name or addr, addr


def _short_name(filename: str, index: int) -> str:
    base, ext = os.path.splitext(filename)
    ext = ext[1:]
    try:
        filename.encode("ascii")
        ascii_ok = True
    except UnicodeEncodeError:
        ascii_ok = False
    if ascii_ok and len(base) <= 8 and len(ext) <= 3 and " " not in filename:
        return filename
    clean = "".join(c for c in base.upper() if c.isascii() and c.isalnum())[:6] or "ATTACH"
    e = "".join(c for c in ext.upper() if c.isascii() and c.isalnum())[:3]
    return "%s~%d%s" % (clean, index + 1, "." + e if e else "")


_MIME = {"txt": "text/plain", "csv": "text/csv", "pdf": "application/pdf", "png": "image/png",
         "jpg": "image/jpeg", "jpeg": "image/jpeg", "gif": "image/gif", "zip": "application/zip",
         "docx": "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
         "xlsx": "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
         "doc": "application/msword", "xls": "application/vnd.ms-excel", "html": "text/html",
         "xml": "application/xml", "json": "application/json", "eml": "message/rfc822"}


def _hdr(s: str) -> str:
    try:
        s.encode("ascii")
        return s
    except UnicodeEncodeError:
        return email.header.Header(s, "utf-8").encode()


def _addr(name: str, email_addr: str) -> str:
    return "%s <%s>" % (_hdr(name), email_addr) if name else email_addr


def msg_file(*, subject: str, body: str, sender_name: str, sender_email: str,
             to: Sequence[RecipT] = (), cc: Sequence[RecipT] = (), bcc: Sequence[RecipT] = (),
             attachments: Sequence[Union[Tuple[str, bytes], dict]] = (), html_body: Optional[str] = None,
             dt: Optional[_dt.datetime] = None, message_id: Optional[str] = None,
             transport_headers: Union[bool, str] = True, importance: int = 1,
             extra_props: Sequence[Tuple[int, int, object]] = (), add_marker: bool = True,
             path=None) -> Artifact:
    """生成 Outlook .msg（Unicode 格式，[MS-OXMSG]）。

    subject            主题（PidTagSubject 0x0037，同时写 NormalizedSubject 0x0E1D、ConversationTopic 0x0070）
    body               纯文本正文（PidTagBody 0x1000）
    sender_name        发件人显示名（PidTagSenderName 0x0C1A、SentRepresentingName 0x0042）
    sender_email       发件人地址（PidTagSenderEmailAddress 0x0C1F、SenderSmtpAddress 0x5D01 等，AddressType "SMTP"）
    to / cc / bcc      收件人列表：("显示名", "地址") 或 "显示名 <地址>"；生成 __recip_version1.0_#XXXXXXXX 存储，
                       PidTagRecipientType 1/2/3；同时汇总写入 DisplayTo/DisplayCc/DisplayBcc
    attachments        附件列表：(文件名, bytes) 或 dict(filename=, data=, mime=, content_id=)；
                       PidTagAttachMethod=1，写 AttachFilename(8.3)/AttachLongFilename/AttachExtension/
                       AttachDataBinary/AttachMimeTag/AttachSize/RenderingPosition
    html_body          可选 HTML 正文（PidTagHtml 0x1013，PT_BINARY，UTF-8；InternetCodepage=65001）
    dt                 发送/投递时间（ClientSubmitTime 0x0039、MessageDeliveryTime 0x0E06、Creation/LastModification）
    message_id         PidTagInternetMessageId 0x1035；None 时由主题派生的确定值 <...@example.com>
    transport_headers  True 自动生成 PidTagTransportMessageHeaders 0x007D；字符串则原样写入；False 不写
    importance         0 低 / 1 普通 / 2 高
    extra_props        额外顶层属性 [(属性ID, 类型, 值)]（如 PT_UNICODE 的 0x0E1D 等）
    add_marker         正文末尾自动追加测试标记行（正文已含 TEST SAMPLE - FICTIONAL DATA 时不追加）
    path               可选写盘路径
    返回 Artifact(ext="msg")；texts 含主题、正文、发件人/收件人、附件名与可解码的文本附件内容
    """
    dt = dt or DEFAULT_DT
    if add_marker and "TEST SAMPLE - FICTIONAL DATA" not in body:
        body = body.rstrip("\r\n") + "\r\n\r\n" + TEST_MARKER_LINE + "\r\n"
    recips: List[Tuple[str, str, int]] = []
    for lst, kind in ((to, 1), (cc, 2), (bcc, 3)):
        for r in lst:
            n, a = _parse_recip(r)
            recips.append((n, a, kind))
    atts: List[dict] = []
    for i, a in enumerate(attachments):
        if isinstance(a, dict):
            d = dict(a)
        else:
            d = {"filename": a[0], "data": a[1]}
        d.setdefault("mime", _MIME.get(os.path.splitext(d["filename"])[1][1:].lower(), "application/octet-stream"))
        atts.append(d)
    if message_id is None:
        h = hashlib.sha1((subject + sender_email + rfc2822(dt)).encode("utf-8")).hexdigest()[:16]
        message_id = "<fmtkit.%s@%s>" % (h, sender_email.split("@")[-1] if "@" in sender_email else "example.com")

    disp = {k: "; ".join(n for n, _a, t in recips if t == k) for k in (1, 2, 3)}
    props: List[Tuple[int, int, object]] = [
        (0x001A, PT_UNICODE, "IPM.Note"),                 # PidTagMessageClass
        (0x0037, PT_UNICODE, subject),                    # PidTagSubject
        (0x003D, PT_UNICODE, ""),                         # PidTagSubjectPrefix
        (0x0E1D, PT_UNICODE, subject),                    # PidTagNormalizedSubject
        (0x0070, PT_UNICODE, subject),                    # PidTagConversationTopic
        (0x1000, PT_UNICODE, body),                       # PidTagBody
        (0x0C1A, PT_UNICODE, sender_name),                # PidTagSenderName
        (0x0C1E, PT_UNICODE, "SMTP"),                     # PidTagSenderAddressType
        (0x0C1F, PT_UNICODE, sender_email),               # PidTagSenderEmailAddress
        (0x5D01, PT_UNICODE, sender_email),               # PidTagSenderSmtpAddress
        (0x0042, PT_UNICODE, sender_name),                # PidTagSentRepresentingName
        (0x0064, PT_UNICODE, "SMTP"),                     # PidTagSentRepresentingAddressType
        (0x0065, PT_UNICODE, sender_email),               # PidTagSentRepresentingEmailAddress
        (0x5D02, PT_UNICODE, sender_email),               # PidTagSentRepresentingSmtpAddress
        (0x0E04, PT_UNICODE, disp[1]),                    # PidTagDisplayTo
        (0x0E03, PT_UNICODE, disp[2]),                    # PidTagDisplayCc
        (0x0E02, PT_UNICODE, disp[3]),                    # PidTagDisplayBcc
        (0x1035, PT_UNICODE, message_id),                 # PidTagInternetMessageId
        (0x0039, PT_SYSTIME, dt),                         # PidTagClientSubmitTime
        (0x0E06, PT_SYSTIME, dt),                         # PidTagMessageDeliveryTime
        (0x3007, PT_SYSTIME, dt),                         # PidTagCreationTime
        (0x3008, PT_SYSTIME, dt),                         # PidTagLastModificationTime
        (0x0E07, PT_LONG, 0x01 | (0x10 if atts else 0)), # PidTagMessageFlags: READ | HASATTACH
        (0x0E1B, PT_BOOLEAN, bool(atts)),                 # PidTagHasAttachments
        (0x0017, PT_LONG, importance),                    # PidTagImportance
        (0x0026, PT_LONG, 0),                             # PidTagPriority
        (0x0036, PT_LONG, 0),                             # PidTagSensitivity
        (0x340D, PT_LONG, 0x00040000),                    # PidTagStoreSupportMask: STORE_UNICODE_OK
        (0x3FDE, PT_LONG, 65001),                         # PidTagInternetCodepage
        (0x3FFD, PT_LONG, 65001),                         # PidTagMessageCodepage
    ]
    if html_body is not None:
        props.append((0x1013, PT_BINARY, html_body.encode("utf-8")))
    if transport_headers:
        if isinstance(transport_headers, str):
            th = transport_headers
        else:
            lines = ["From: " + _addr(sender_name, sender_email)]
            for k, label in ((1, "To"), (2, "Cc")):
                xs = [_addr(n, a) for n, a, t in recips if t == k]
                if xs:
                    lines.append("%s: %s" % (label, ", ".join(xs)))
            lines += ["Subject: " + _hdr(subject), "Date: " + rfc2822(dt), "Message-ID: " + message_id,
                      "MIME-Version: 1.0", "X-Test-Sample: TEST SAMPLE - FICTIONAL DATA"]
            th = "\r\n".join(lines) + "\r\n\r\n"
        props.append((0x007D, PT_UNICODE, th))
    seen = {(p, t) for p, t, _ in props}
    for p in extra_props:
        if (p[0], p[1]) in seen:
            props = [q for q in props if (q[0], q[1]) != (p[0], p[1])]
        props.append(tuple(p))

    w = CfbWriter(root_clsid=CLSID_MAIL_MESSAGE)
    ent, streams = _encode_props(props)
    top = struct.pack("<8xIIII8x", len(recips), len(atts), len(recips), len(atts))
    w.add_stream("__properties_version1.0", top + ent)
    for name, data in streams:
        w.add_stream(name, data)

    w.add_storage("__nameid_version1.0")
    for s in ("__substg1.0_00020102", "__substg1.0_00030102", "__substg1.0_00040102"):
        w.add_stream("__nameid_version1.0/" + s, b"")

    texts = [subject, body, sender_name, sender_email, message_id]
    for i, (n, a, kind) in enumerate(recips):
        st = "__recip_version1.0_#%08X" % i
        w.add_storage(st)
        rp = [(0x3001, PT_UNICODE, n),           # PidTagDisplayName
              (0x3002, PT_UNICODE, "SMTP"),      # PidTagAddressType
              (0x3003, PT_UNICODE, a),           # PidTagEmailAddress
              (0x39FE, PT_UNICODE, a),           # PidTagSmtpAddress
              (0x5FF6, PT_UNICODE, n),           # PidTagRecipientDisplayName
              (0x0C15, PT_LONG, kind),           # PidTagRecipientType
              (0x3000, PT_LONG, i),              # PidTagRowid
              (0x0FFE, PT_LONG, 6),              # PidTagObjectType = MAPI_MAILUSER
              (0x3900, PT_LONG, 0)]              # PidTagDisplayType = DT_MAILUSER
        e2, s2 = _encode_props(rp)
        w.add_stream(st + "/__properties_version1.0", b"\x00" * 8 + e2)
        for name, data in s2:
            w.add_stream(st + "/" + name, data)
        texts += [n, a]
    for i, a in enumerate(atts):
        st = "__attach_version1.0_#%08X" % i
        w.add_storage(st)
        fn = a["filename"]
        ext = os.path.splitext(fn)[1]
        data = bytes(a["data"])
        ap = [(0x3704, PT_UNICODE, _short_name(fn, i)),   # PidTagAttachFilename
              (0x3707, PT_UNICODE, fn),                   # PidTagAttachLongFilename
              (0x3001, PT_UNICODE, fn),                   # PidTagDisplayName
              (0x3703, PT_UNICODE, ext),                  # PidTagAttachExtension
              (0x370E, PT_UNICODE, a["mime"]),            # PidTagAttachMimeTag
              (0x3701, PT_BINARY, data),                  # PidTagAttachDataBinary
              (0x3705, PT_LONG, 1),                       # PidTagAttachMethod = afByValue
              (0x0E20, PT_LONG, len(data)),               # PidTagAttachSize
              (0x0E21, PT_LONG, i),                       # PidTagAttachNumber
              (0x370B, PT_LONG, -1),                      # PidTagRenderingPosition
              (0x0FFE, PT_LONG, 7),                       # PidTagObjectType = MAPI_ATTACH
              (0x3007, PT_SYSTIME, dt), (0x3008, PT_SYSTIME, dt)]
        if a.get("content_id"):
            ap.append((0x3712, PT_UNICODE, a["content_id"]))  # PidTagAttachContentId
        e3, s3 = _encode_props(ap)
        w.add_stream(st + "/__properties_version1.0", b"\x00" * 8 + e3)
        for name, d in s3:
            w.add_stream(st + "/" + name, d)
        texts.append(fn)
        if a["mime"].startswith("text/") or ext.lower() in (".txt", ".csv", ".json", ".xml", ".ini", ".conf"):
            try:
                texts.append(data.decode("utf-8"))
            except UnicodeDecodeError:
                pass
    art = Artifact(data=w.to_bytes(), texts=[t for t in texts if t], ext="msg",
                   meta={"recipients": len(recips), "attachments": len(atts), "message_id": message_id})
    save(art, path)
    return art


# ===========================================================================
# 独立解析
# ===========================================================================

def _read_props(r: CfbReader, storage: str, header_len: int) -> Dict[int, object]:
    base = (storage + "/") if storage else ""
    raw = r.open(base + "__properties_version1.0")
    out: Dict[int, object] = {}
    for off in range(header_len, len(raw) - 15, 16):
        tag, _flags = struct.unpack_from("<II", raw, off)
        pid, ptype = tag >> 16, tag & 0xFFFF
        val8 = raw[off + 8:off + 16]
        if ptype in (PT_UNICODE, PT_STRING8, PT_BINARY):
            size = struct.unpack_from("<I", val8)[0]
            sname = base + "__substg1.0_%04X%04X" % (pid, ptype)
            data = r.open(sname)
            if ptype == PT_UNICODE:
                if size != len(data) + 2:
                    raise ValueError("属性 0x%04X 的 size 应为字节数+2" % pid)
                out[pid] = data.decode("utf-16-le")
            elif ptype == PT_STRING8:
                out[pid] = data.decode("cp1252", "replace")
            else:
                if size != len(data):
                    raise ValueError("二进制属性 0x%04X size 不符" % pid)
                out[pid] = data
        elif ptype == PT_LONG:
            out[pid] = struct.unpack_from("<i", val8)[0]
        elif ptype == PT_BOOLEAN:
            out[pid] = val8[0] != 0
        elif ptype in (PT_SYSTIME, PT_I8):
            out[pid] = struct.unpack_from("<Q", val8)[0]
        else:
            out[pid] = val8
    return out


def read_msg(data: bytes) -> dict:
    """按 [MS-OXMSG] 独立解析 .msg：返回主题、正文、发件人、收件人、附件与原始属性表。"""
    r = CfbReader(data)
    top = r.open("__properties_version1.0")
    next_rid, next_aid, rcount, acount = struct.unpack_from("<IIII", top, 8)
    props = _read_props(r, "", 32)
    names = [e.name for e in r.children()]
    recips = []
    for n in sorted(x for x in names if x.startswith("__recip_version1.0_#")):
        p = _read_props(r, n, 8)
        recips.append({"name": p.get(0x3001), "email": p.get(0x3003), "type": p.get(0x0C15),
                       "address_type": p.get(0x3002)})
    atts = []
    for n in sorted(x for x in names if x.startswith("__attach_version1.0_#")):
        p = _read_props(r, n, 8)
        atts.append({"filename": p.get(0x3704), "long_filename": p.get(0x3707), "data": p.get(0x3701),
                     "method": p.get(0x3705), "extension": p.get(0x3703), "mime": p.get(0x370E)})
    if len(recips) != rcount or len(atts) != acount:
        raise ValueError("收件人/附件数量与顶层头不符")
    nameid = [e.name for e in r.children("__nameid_version1.0")]
    return {"subject": props.get(0x0037), "body": props.get(0x1000), "message_class": props.get(0x001A),
            "sender_name": props.get(0x0C1A), "sender_email": props.get(0x0C1F),
            "display_to": props.get(0x0E04), "message_id": props.get(0x1035),
            "submit_time": props.get(0x0039), "delivery_time": props.get(0x0E06),
            "html": props.get(0x1013), "headers": props.get(0x007D),
            "recipients": recips, "attachments": atts, "props": props,
            "next_recipient_id": next_rid, "next_attachment_id": next_aid,
            "root_clsid": r.root.clsid, "nameid_streams": nameid}
