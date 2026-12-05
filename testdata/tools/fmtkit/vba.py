"""[MS-OVBA] VBA 工程容器 vbaProject.bin 写入器，以及独立的解压/解析器。

生成的是真正的 CFB 容器：
    Root
    ├── VBA/                    存储
    │   ├── dir                 MS-OVBA 压缩的 dir 结构（工程信息、引用、模块记录）
    │   ├── _VBA_PROJECT        7 字节头 CC 61 FF FF 00 00 00（版本 0xFFFF = 无性能缓存，Office 打开时按源码重新编译）
    │   ├── ThisDocument / ThisWorkbook / Sheet1 …   文档模块（MODULEOFFSET=0，整条流就是压缩源码）
    │   └── Module1             标准模块
    ├── PROJECT                 文本工程流（ID、Document=/Module=、Name、HelpContextID、VersionCompatible32、
    │                           CMG/DPB/GC（按 2.4.3 数据加密算法真实生成：未保护、无口令、可见）、
    │                           [Host Extender Info]、[Workspace]）
    └── PROJECTwm               模块名 MBCS/UTF-16 对照表

压缩：MS-OVBA 2.4.1 CompressedContainer（签名 0x01；块头 0xB000|(size-3)，最高位=1 表示压缩块；
CopyToken 的偏移/长度位数随块内位置变化；最长匹配贪心搜索）。解压器 ovba_decompress() 独立实现。

宏内容只用无害的 MsgBox "TEST SAMPLE - FICTIONAL DATA"，不要求可执行，但源码可被 oletools/olevba 一类工具解压出来。
"""
from __future__ import annotations

import hashlib
import random
import struct
from typing import Dict, List, Optional, Sequence, Tuple

from .cfb import CfbReader, CfbWriter
from .conventions import TEST_MARKER

__all__ = [
    "ovba_compress", "ovba_decompress", "vba_project_bin", "read_vba_project", "default_module_code",
    "ovba_encrypt", "ovba_decrypt",
]


# ===========================================================================
# 2.4.1 压缩
# ===========================================================================

def _copy_token_help(difference: int) -> Tuple[int, int, int]:
    """返回 (bit_count, length_mask, maximum_length)；difference = 当前位置 - 块起点。"""
    bit_count = 4
    while (1 << bit_count) < difference:
        bit_count += 1
    length_mask = 0xFFFF >> bit_count
    maximum_length = length_mask + 3
    return bit_count, length_mask, maximum_length


def _compress_chunk(chunk: bytes) -> bytes:
    """压缩一个 ≤4096 字节的解压块，返回含 2 字节块头的 CompressedChunk。"""
    n = len(chunk)
    out = bytearray()
    pos = 0
    heads: Dict[bytes, List[int]] = {}
    while pos < n:
        flag_pos = len(out)
        out.append(0)
        flags = 0
        for bit in range(8):
            if pos >= n:
                break
            best_len, best_off = 0, 0
            if pos >= 1 and n - pos >= 3:
                _bc, _lm, max_len = _copy_token_help(pos)
                limit = min(max_len, n - pos)
                for cand in reversed(heads.get(chunk[pos:pos + 3], ())[-512:]):
                    ln = 0
                    while ln < limit and chunk[cand + ln] == chunk[pos + ln]:
                        ln += 1
                    if ln > best_len:
                        best_len, best_off = ln, pos - cand
                        if ln == limit:
                            break
            if best_len >= 3:
                bc, _lm, _ml = _copy_token_help(pos)
                token = ((best_off - 1) << (16 - bc)) | (best_len - 3)
                out += struct.pack("<H", token)
                flags |= 1 << bit
                step = best_len
            else:
                out.append(chunk[pos])
                step = 1
            for i in range(pos, min(pos + step, n - 2)):
                heads.setdefault(chunk[i:i + 3], []).append(i)
            pos += step
        out[flag_pos] = flags
    if len(out) <= 4096:
        header = 0xB000 | (len(out) + 2 - 3)
        return struct.pack("<H", header) + bytes(out)
    # 无法压缩：原始块（规范要求恰好 4096 字节，不足补 0）
    raw = chunk + b"\x00" * (4096 - n)
    return struct.pack("<H", 0x3000 | (4098 - 3)) + raw


def ovba_compress(data: bytes) -> bytes:
    """MS-OVBA 2.4.1.3.6 压缩：返回 CompressedContainer（首字节 0x01）。"""
    out = bytearray(b"\x01")
    for i in range(0, len(data), 4096):
        out += _compress_chunk(data[i:i + 4096])
    return bytes(out)


def ovba_decompress(container: bytes) -> bytes:
    """MS-OVBA 2.4.1.3.1 解压（独立实现，不使用压缩器任何辅助函数）。"""
    if not container or container[0] != 0x01:
        raise ValueError("CompressedContainer 签名字节不是 0x01")
    out = bytearray()
    cur = 1
    end = len(container)
    while cur < end:
        if cur + 2 > end:
            raise ValueError("块头被截断")
        header = container[cur] | (container[cur + 1] << 8)
        size = (header & 0x0FFF) + 3
        sig = (header >> 12) & 0x7
        compressed = header >> 15
        if sig != 0b011:
            raise ValueError("块签名不是 0b011")
        chunk_end = min(end, cur + size)
        cur += 2
        dstart = len(out)
        if not compressed:
            if size != 4098:
                raise ValueError("原始块大小必须为 4098")
            out += container[cur:cur + 4096]
            cur += 4096
            continue
        while cur < chunk_end:
            flag = container[cur]
            cur += 1
            for i in range(8):
                if cur >= chunk_end:
                    break
                if not (flag >> i) & 1:
                    out.append(container[cur])
                    cur += 1
                else:
                    tok = container[cur] | (container[cur + 1] << 8)
                    cur += 2
                    diff = len(out) - dstart
                    bc = max(4, (diff - 1).bit_length()) if diff > 0 else 4
                    lmask = 0xFFFF >> bc
                    length = (tok & lmask) + 3
                    offset = (tok >> (16 - bc)) + 1
                    src = len(out) - offset
                    if src < dstart:
                        raise ValueError("CopyToken 偏移越过块起点")
                    for k in range(length):
                        out.append(out[src + k])
    return bytes(out)


# ===========================================================================
# 2.4.3 数据加密（CMG / DPB / GC）
# ===========================================================================

def ovba_encrypt(data: bytes, project_id: str, seed: int) -> str:
    """MS-OVBA 2.4.3.2 数据加密；返回大写十六进制字符串（PROJECT 流的 CMG/DPB/GC 值）。"""
    seed &= 0xFF
    version = 2
    proj_key = 0
    for ch in project_id.encode("latin-1"):
        proj_key = (proj_key + ch) & 0xFF
    out = bytearray([seed, seed ^ version, seed ^ proj_key])
    unenc1 = proj_key
    enc1 = seed ^ proj_key
    enc2 = seed ^ version
    ignored_len = (seed & 6) // 2
    plain = bytes([0] * ignored_len) + struct.pack("<I", len(data)) + bytes(data)
    for b in plain:
        be = b ^ ((enc2 + unenc1) & 0xFF)
        out.append(be)
        enc2 = enc1
        enc1 = be
        unenc1 = b
    return out.hex().upper()


def ovba_decrypt(hexstr: str) -> bytes:
    """MS-OVBA 2.4.3.3 数据解密（独立实现）；返回明文 Data。"""
    d = bytes.fromhex(hexstr)
    seed, ver_enc, pk_enc = d[0], d[1], d[2]
    if seed ^ ver_enc != 2:
        raise ValueError("版本不是 2")
    unenc = seed ^ pk_enc
    e1, e2 = pk_enc, ver_enc
    pos = 3
    res = bytearray()
    for b in d[3:]:
        x = b ^ ((e2 + unenc) & 0xFF)
        e2, e1, unenc = e1, b, x
        res.append(x)
    ign = (seed & 6) // 2
    ln = struct.unpack_from("<I", res, ign)[0]
    data = bytes(res[ign + 4:ign + 4 + ln])
    if len(data) != ln:
        raise ValueError("长度不符")
    return data


# ===========================================================================
# dir 结构
# ===========================================================================

def _rec(rid: int, payload: bytes) -> bytes:
    return struct.pack("<HI", rid, len(payload)) + payload


def _rec_pair(rid: int, mbcs: bytes, reserved_id: int, uni: bytes) -> bytes:
    return struct.pack("<HI", rid, len(mbcs)) + mbcs + struct.pack("<HI", reserved_id, len(uni)) + uni


STDOLE_LIBID = ("*\\G{00020430-0000-0000-C000-000000000046}#2.0#0#"
                "C:\\Windows\\System32\\stdole2.tlb#OLE Automation")

HOST_DOC_MODULES = {
    "word": [("ThisDocument", "1Normal.ThisDocument")],
    "excel": [("ThisWorkbook", "0{00020819-0000-0000-C000-000000000046}"),
              ("Sheet1", "0{00020820-0000-0000-C000-000000000046}")],
    "powerpoint": [],
}


def default_module_code(module_name: str = "Module1") -> str:
    """无害的示例宏源码（含测试标记）。"""
    return ('Attribute VB_Name = "%s"\r\n'
            "' %s fictional test macro: shows a message box only\r\n"
            "Sub TestSampleMacro()\r\n"
            '    MsgBox "%s"\r\n'
            "End Sub\r\n" % (module_name, TEST_MARKER, TEST_MARKER))


def _doc_module_code(name: str, base: str) -> str:
    lines = ['Attribute VB_Name = "%s"' % name,
             'Attribute VB_Base = "%s"' % base,
             "Attribute VB_GlobalNameSpace = False",
             "Attribute VB_Creatable = False",
             "Attribute VB_PredeclaredId = True",
             "Attribute VB_Exposed = True"]
    if base.startswith("1Normal"):
        lines += ["Attribute VB_TemplateDerived = True"]
    lines += ["Attribute VB_Customizable = True"]
    return "\r\n".join(lines) + "\r\n"


def _build_dir(project_name: str, modules: List[Tuple[str, str, bool]], codepage: int,
               doc_string: str = "", syskind: int = 1) -> bytes:
    """modules: [(模块名, 流名, 是否文档/类模块)]"""
    enc = "cp%d" % codepage

    def mb(s: str) -> bytes:
        return s.encode(enc)

    def uni(s: str) -> bytes:
        return s.encode("utf-16-le")

    out = bytearray()
    # PROJECTINFORMATION
    out += _rec(0x0001, struct.pack("<I", syskind))          # PROJECTSYSKIND
    out += _rec(0x0002, struct.pack("<I", 0x0409))           # PROJECTLCID
    out += _rec(0x0014, struct.pack("<I", 0x0409))           # PROJECTLCIDINVOKE
    out += _rec(0x0003, struct.pack("<H", codepage))         # PROJECTCODEPAGE
    out += _rec(0x0004, mb(project_name))                    # PROJECTNAME
    out += _rec_pair(0x0005, mb(doc_string), 0x0040, uni(doc_string))   # PROJECTDOCSTRING
    out += _rec_pair(0x0006, b"", 0x003D, b"")               # PROJECTHELPFILEPATH
    out += _rec(0x0007, struct.pack("<I", 0))                # PROJECTHELPCONTEXT
    out += _rec(0x0008, struct.pack("<I", 0))                # PROJECTLIBFLAGS
    out += struct.pack("<HI", 0x0009, 4) + struct.pack("<IH", 1, 0)   # PROJECTVERSION（Reserved=4，Major 4B，Minor 2B）
    out += _rec_pair(0x000C, b"", 0x003C, b"")               # PROJECTCONSTANTS
    # PROJECTREFERENCES：stdole
    out += _rec_pair(0x0016, b"stdole", 0x003E, uni("stdole"))           # REFERENCENAME
    lib = STDOLE_LIBID.encode("ascii")
    reg = struct.pack("<I", len(lib)) + lib + struct.pack("<IH", 0, 0)
    out += struct.pack("<HI", 0x000D, len(reg)) + reg       # REFERENCEREGISTERED
    # PROJECTMODULES
    out += struct.pack("<HIH", 0x000F, 2, len(modules))
    out += struct.pack("<HIH", 0x0013, 2, 0xFFFF)           # PROJECTCOOKIE
    for name, stream, is_doc in modules:
        out += _rec(0x0019, mb(name))                        # MODULENAME
        out += _rec(0x0047, uni(name))                       # MODULENAMEUNICODE
        out += _rec_pair(0x001A, mb(stream), 0x0032, uni(stream))       # MODULESTREAMNAME
        out += _rec_pair(0x001C, b"", 0x0048, b"")           # MODULEDOCSTRING
        out += _rec(0x0031, struct.pack("<I", 0))            # MODULEOFFSET = 0
        out += _rec(0x001E, struct.pack("<I", 0))            # MODULEHELPCONTEXT
        out += struct.pack("<HIH", 0x002C, 2, 0xFFFF)        # MODULECOOKIE
        out += struct.pack("<HI", 0x0022 if is_doc else 0x0021, 0)      # MODULETYPE
        out += struct.pack("<HI", 0x002B, 0)                 # 模块 Terminator
    out += struct.pack("<HI", 0x0010, 0)                     # dir Terminator
    return bytes(out)


def _guid_from(seed: str) -> str:
    h = hashlib.sha1(seed.encode("utf-8")).hexdigest().upper()
    return "{%s-%s-4%s-8%s-%s}" % (h[:8], h[8:12], h[13:16], h[17:20], h[20:32])


def vba_project_bin(host: str = "word", module_code: Optional[str] = None, module_name: str = "Module1",
                    project_name: str = "VBAProject", excel_sheets: Sequence[str] = ("Sheet1",),
                    codepage: Optional[int] = None, project_id: Optional[str] = None,
                    rng: Optional[random.Random] = None, extra_modules: Sequence[Tuple[str, str]] = (),
                    description: str = TEST_MARKER + " fictional VBA project") -> bytes:
    """生成真正的 vbaProject.bin（CFB 容器）。

    host           "word"（ThisDocument + 标准模块）| "excel"（ThisWorkbook + 每个工作表的文档模块 + 标准模块）
                   | "powerpoint"（只有标准模块）
    module_code    标准模块源码（不含 Attribute VB_Name 行时自动补上）；None 用无害的 MsgBox 示例
    module_name    标准模块名
    project_name   工程名（PROJECTNAME / PROJECT 流 Name=）
    excel_sheets   host="excel" 时各工作表文档模块的 codeName（xlsx 的 <sheetPr codeName=...> 应与之一致；
                   workbook.xml 的 <workbookPr codeName="ThisWorkbook"/>）
    codepage       工程代码页；None 时源码是 ASCII 就用 1252，否则用 936（GBK）
    project_id     工程 GUID 字符串 "{...}"；None 时由工程名派生的固定虚构值
    rng            用于 CMG/DPB/GC 加密种子；None 时用固定种子（输出确定）
    extra_modules  额外标准模块 [(名称, 源码), ...]
    description    工程描述：写入 dir 的 PROJECTDOCSTRING 与 PROJECT 流的 Description="..."（未压缩，可按文本扫描到）；
                   空串则不写 Description 行
    返回 bytes
    """
    host = {"docm": "word", "xlsm": "excel", "pptm": "powerpoint", "ppt": "powerpoint"}.get(host, host)
    if host not in HOST_DOC_MODULES:
        raise ValueError("host 必须是 word / excel / powerpoint")
    if module_code is None:
        module_code = default_module_code(module_name)
    if not module_code.lstrip().startswith("Attribute VB_Name"):
        module_code = 'Attribute VB_Name = "%s"\r\n' % module_name + module_code
    module_code = module_code.replace("\r\n", "\n").replace("\n", "\r\n")
    if not module_code.endswith("\r\n"):
        module_code += "\r\n"
    std_mods = [(module_name, module_code)]
    for n, c in extra_modules:
        if not c.lstrip().startswith("Attribute VB_Name"):
            c = 'Attribute VB_Name = "%s"\r\n' % n + c
        std_mods.append((n, c.replace("\r\n", "\n").replace("\n", "\r\n")))

    doc_mods: List[Tuple[str, str]] = []
    if host == "excel":
        doc_mods.append(("ThisWorkbook", _doc_module_code("ThisWorkbook", HOST_DOC_MODULES["excel"][0][1])))
        for sn in excel_sheets:
            doc_mods.append((sn, _doc_module_code(sn, HOST_DOC_MODULES["excel"][1][1])))
    elif host == "word":
        doc_mods.append(("ThisDocument", _doc_module_code("ThisDocument", HOST_DOC_MODULES["word"][0][1])))

    all_src = "".join(c for _, c in std_mods + doc_mods) + project_name + description
    if codepage is None:
        try:
            all_src.encode("ascii")
            codepage = 1252
        except UnicodeEncodeError:
            codepage = 936
    enc = "cp%d" % codepage

    modules = [(n, n, True) for n, _ in doc_mods] + [(n, n, False) for n, _ in std_mods]
    w = CfbWriter()
    w.add_storage("VBA")
    w.add_stream("VBA/dir", ovba_compress(_build_dir(project_name, modules, codepage, doc_string=description)))
    w.add_stream("VBA/_VBA_PROJECT", b"\xCC\x61\xFF\xFF\x00\x00\x00")
    for n, c in doc_mods + std_mods:
        w.add_stream("VBA/" + n, ovba_compress(c.encode(enc)))

    pid = project_id or _guid_from("fmtkit-vba-" + project_name + "-" + host)
    r = rng or random.Random(0x0BA)
    lines = ['ID="%s"' % pid]
    for n, _ in doc_mods:
        lines.append("Document=%s/&H00000000" % n)
    for n, _ in std_mods:
        lines.append("Module=%s" % n)
    lines += ['Name="%s"' % project_name, 'HelpContextID="0"']
    if description:
        lines.append('Description="%s"' % description.replace('"', "'"))
    lines += ['VersionCompatible32="393222000"',
              'CMG="%s"' % ovba_encrypt(b"\x00\x00\x00\x00", pid, r.randrange(256)),
              'DPB="%s"' % ovba_encrypt(b"\x00", pid, r.randrange(256)),
              'GC="%s"' % ovba_encrypt(b"\xFF", pid, r.randrange(256)),
              "", "[Host Extender Info]",
              "&H00000001={3832D640-CF90-11CF-8E43-00A0C911005A};VBE;&H00000000", "", "[Workspace]"]
    for n, _ in doc_mods + std_mods:
        lines.append("%s=0, 0, 0, 0, C" % n)
    w.add_stream("PROJECT", ("\r\n".join(lines) + "\r\n").encode(enc))

    wm = bytearray()
    for n, _ in doc_mods + std_mods:
        wm += n.encode(enc) + b"\x00" + n.encode("utf-16-le") + b"\x00\x00"
    wm += b"\x00\x00"
    w.add_stream("PROJECTwm", bytes(wm))
    return w.to_bytes()


# ===========================================================================
# 独立解析
# ===========================================================================

def read_vba_project(data: bytes) -> dict:
    """独立解析 vbaProject.bin：用 CfbReader 读流、ovba_decompress 解压 dir 与模块。

    返回 {"project": PROJECT 流文本, "codepage": int, "project_name": str,
          "references": [libid...], "modules": [{"name", "stream", "type", "offset", "source"}],
          "cmg"/"dpb"/"gc": 解密后的 bytes}
    """
    r = CfbReader(data)
    d = ovba_decompress(r.open("VBA/dir"))
    pos = 0
    info: dict = {"modules": [], "references": []}
    codepage = 1252
    cur_mod: Optional[dict] = None

    def u32(p):
        return struct.unpack_from("<I", d, p)[0]

    while pos < len(d):
        rid = struct.unpack_from("<H", d, pos)[0]
        size = u32(pos + 2)
        body = pos + 6
        if rid == 0x0009:          # PROJECTVERSION：size 字段固定 4，但后面还有 6 字节
            info["version"] = (u32(body), struct.unpack_from("<H", d, body + 4)[0])
            pos = body + 6
            continue
        if rid == 0x000F:
            info["module_count"] = struct.unpack_from("<H", d, body)[0]
        elif rid == 0x0003:
            codepage = struct.unpack_from("<H", d, body)[0]
            info["codepage"] = codepage
        elif rid == 0x0001:
            info["syskind"] = u32(body)
        elif rid == 0x0004:
            info["project_name"] = d[body:body + size].decode("cp%d" % codepage)
        elif rid == 0x000D:
            ln = u32(body)
            info["references"].append(d[body + 4:body + 4 + ln].decode("latin-1"))
        elif rid == 0x0019:
            cur_mod = {"name": d[body:body + size].decode("cp%d" % codepage)}
            info["modules"].append(cur_mod)
        elif rid == 0x001A and cur_mod is not None:
            cur_mod["stream"] = d[body:body + size].decode("cp%d" % codepage)
        elif rid == 0x0031 and cur_mod is not None:
            cur_mod["offset"] = u32(body)
        elif rid in (0x0021, 0x0022) and cur_mod is not None:
            cur_mod["type"] = "procedural" if rid == 0x0021 else "document"
        elif rid == 0x0010:
            info["terminated"] = True
            break
        pos = body + size
        if rid in (0x0005, 0x0006, 0x000C, 0x0016, 0x001A, 0x001C):
            # 这些记录后紧跟 Reserved + Unicode 部分
            sz2 = u32(pos + 2)
            pos = pos + 6 + sz2
    for m in info["modules"]:
        raw = r.open("VBA/" + m["stream"])
        m["source"] = ovba_decompress(raw[m.get("offset", 0):]).decode("cp%d" % codepage)
    proj = r.open("PROJECT").decode("cp%d" % codepage)
    info["project"] = proj
    for line in proj.split("\r\n"):
        for key in ("CMG", "DPB", "GC"):
            if line.startswith(key + '="'):
                info[key.lower()] = ovba_decrypt(line[len(key) + 2:-1])
    info["vba_project_header"] = r.open("VBA/_VBA_PROJECT")
    info["projectwm"] = r.open("PROJECTwm")
    return info
