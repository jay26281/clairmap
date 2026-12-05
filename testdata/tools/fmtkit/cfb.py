"""[MS-CFB] 复合文档（Compound File Binary，OLE2 结构化存储）写入器与独立读取器。

写入器 CfbWriter
    * 版本 3（Minor 0x003E、Major 0x0003），512 字节扇区（扇区移位 9），64 字节迷你扇区（移位 6），
      字节序标记 0xFFFE，mini stream cutoff 4096；
    * FAT、DIFAT（头中 109 项，超出时写 DIFAT 扇区链，每扇区 127 项 + 下一扇区号）；
    * 目录：128 字节目录项，名称 UTF-16LE 最多 31 个字符 + 终止符；每个存储的子项组织成
      红黑树（按 [MS-CFB] 2.6.4 的比较规则：先比名称长度，再比逐码元大写化后的 UTF-16 码元），
      平衡树最深一层染红、其余染黑，满足红黑树全部不变量；
    * 小于 4096 字节的流放入迷你流（Root Entry 的流承载 mini stream，配 MiniFAT）；
    * 存储可设置 CLSID、创建/修改时间（FILETIME），流的时间固定为 0（规范要求）；
    * 每个流的扇区（迷你扇区）连续分配，因此流内容在文件里是连续字节，便于按 UTF-16LE/ASCII 扫描；
    * 同样输入两次输出字节完全一致。

读取器 CfbReader（与写入器不共享任何代码）
    * 校验头、DIFAT、FAT、MiniFAT、目录链、扇区重复使用、链长度与流大小一致性、红黑树排序与颜色不变量；
    * list_streams() / open(path) / entries / walk()。

附带 [MS-OLEPS] 属性集：property_set_stream() 生成 \\x05SummaryInformation /
\\x05DocumentSummaryInformation 流；read_property_set() 独立解析。

路径约定：用 "/" 分隔的字符串（如 "VBA/dir"）或字符串元组；名称本身不允许含 / \\ : !。
"""
from __future__ import annotations

import datetime as _dt
import struct
import uuid
from typing import Dict, Iterable, List, Optional, Sequence, Tuple, Union

from .common import DEFAULT_DT, filetime

__all__ = [
    "CfbWriter", "CfbReader", "CfbError", "build_cfb", "clsid_bytes", "clsid_str",
    "property_set_stream", "read_property_set", "summary_information", "document_summary_information",
    "FMTID_SUMMARY", "FMTID_DOCSUMMARY", "SECTOR_SIZE", "MINI_SECTOR_SIZE", "MINI_STREAM_CUTOFF",
]

SECTOR_SIZE = 512
MINI_SECTOR_SIZE = 64
MINI_STREAM_CUTOFF = 4096
SIGNATURE = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1"

# 特殊扇区号
MAXREGSECT = 0xFFFFFFFA
DIFSECT = 0xFFFFFFFC
FATSECT = 0xFFFFFFFD
ENDOFCHAIN = 0xFFFFFFFE
FREESECT = 0xFFFFFFFF
NOSTREAM = 0xFFFFFFFF

TYPE_UNALLOCATED = 0
TYPE_STORAGE = 1
TYPE_STREAM = 2
TYPE_ROOT = 5

RED = 0
BLACK = 1

PathT = Union[str, Sequence[str]]
ClsidT = Union[None, str, bytes, uuid.UUID]


class CfbError(ValueError):
    """CFB 结构错误（写入参数非法，或读取时发现文件不符合规范）。"""


def clsid_bytes(clsid: ClsidT) -> bytes:
    """把 CLSID 转为目录项里存放的 16 字节（GUID 的混合字节序，即 uuid.bytes_le）。

    clsid  None（全 0）、"{xxxxxxxx-xxxx-...}" 字符串、uuid.UUID 或已是 16 字节的 bytes
    """
    if clsid is None:
        return b"\x00" * 16
    if isinstance(clsid, (bytes, bytearray)):
        if len(clsid) != 16:
            raise CfbError("CLSID 必须是 16 字节")
        return bytes(clsid)
    if isinstance(clsid, uuid.UUID):
        return clsid.bytes_le
    return uuid.UUID(str(clsid).strip("{}")).bytes_le


def clsid_str(b: bytes) -> str:
    """16 字节 CLSID → "{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}"（大写）。"""
    return "{" + str(uuid.UUID(bytes_le=bytes(b))).upper() + "}"


def _ft(value) -> int:
    """时间参数 → FILETIME 整数。None→0；datetime→filetime；int 原样。"""
    if value is None:
        return 0
    if isinstance(value, _dt.datetime):
        return filetime(value)
    return int(value)


# ===========================================================================
# 写入器
# ===========================================================================

def _w_upper_units(name: str) -> List[int]:
    """[MS-CFB] 2.6.4：逐 UTF-16 码元做简单大写映射（大写结果不是单个字符时保持原样）。"""
    units = []
    raw = name.encode("utf-16-le")
    for i in range(0, len(raw), 2):
        u = raw[i] | (raw[i + 1] << 8)
        if 0xD800 <= u <= 0xDFFF:
            units.append(u)
            continue
        up = chr(u).upper()
        units.append(ord(up) if len(up) == 1 and ord(up) <= 0xFFFF else u)
    return units


def _w_sort_key(name: str) -> tuple:
    units = _w_upper_units(name)
    return (len(units), tuple(units))


class _WNode:
    __slots__ = ("name", "kind", "data", "clsid", "ctime", "mtime", "state", "children",
                 "sid", "left", "right", "child", "color", "start", "size")

    def __init__(self, name: str, kind: int):
        self.name = name
        self.kind = kind
        self.data = b""
        self.clsid = b"\x00" * 16
        self.ctime = 0
        self.mtime = 0
        self.state = 0
        self.children: Dict[tuple, "_WNode"] = {}
        self.sid = 0
        self.left = NOSTREAM
        self.right = NOSTREAM
        self.child = NOSTREAM
        self.color = BLACK
        self.start = ENDOFCHAIN
        self.size = 0


class CfbWriter:
    """复合文档写入器。

    用法：
        w = CfbWriter(root_clsid="{00020D0B-0000-0000-C000-000000000046}")
        w.add_stream("__properties_version1.0", b"...")
        w.add_storage("__recip_version1.0_#00000000")
        w.add_stream("__recip_version1.0_#00000000/__substg1.0_3001001F", "张三".encode("utf-16-le"))
        data = w.to_bytes()

    参数：
        root_clsid    根存储（Root Entry）的 CLSID；None 为全 0
        dt            存储默认的创建/修改时间（datetime）；None 表示写 0（很多真实文件如此）。
                      Root Entry 的创建时间按规范恒为 0，修改时间取 dt。
    """

    def __init__(self, root_clsid: ClsidT = None, dt: Optional[_dt.datetime] = None):
        self.root = _WNode("Root Entry", TYPE_ROOT)
        self.root.clsid = clsid_bytes(root_clsid)
        self.default_time = _ft(dt)
        self.root.mtime = self.default_time

    # ---- 构建树 ----
    @staticmethod
    def _split(path: PathT) -> List[str]:
        parts = [p for p in path.split("/")] if isinstance(path, str) else list(path)
        if not parts or any(p == "" for p in parts):
            raise CfbError("非法路径: %r" % (path,))
        for p in parts:
            if len(p.encode("utf-16-le")) // 2 > 31:
                raise CfbError("目录项名称超过 31 个 UTF-16 码元: %r" % p)
            if any(c in p for c in "/\\:!"):
                raise CfbError("目录项名称含非法字符 / \\ : ! : %r" % p)
        return parts

    def _get_storage(self, parts: List[str], create: bool = True) -> _WNode:
        node = self.root
        for p in parts:
            key = _w_sort_key(p)
            ch = node.children.get(key)
            if ch is None:
                if not create:
                    raise CfbError("存储不存在: %s" % "/".join(parts))
                ch = _WNode(p, TYPE_STORAGE)
                ch.ctime = ch.mtime = self.default_time
                node.children[key] = ch
            elif ch.kind != TYPE_STORAGE:
                raise CfbError("路径中 %r 是流不是存储" % p)
            node = ch
        return node

    def add_storage(self, path: PathT, clsid: ClsidT = None, created=None, modified=None,
                    state_bits: int = 0) -> None:
        """创建（或更新）一个存储；父存储自动创建。

        path        存储路径
        clsid       该存储的 CLSID
        created     创建时间（datetime 或 FILETIME 整数）；None 用写入器默认时间
        modified    修改时间；None 用写入器默认时间
        state_bits  用户自定义状态位（一般为 0）
        """
        parts = self._split(path)
        node = self._get_storage(parts)
        if clsid is not None:
            node.clsid = clsid_bytes(clsid)
        if created is not None:
            node.ctime = _ft(created)
        if modified is not None:
            node.mtime = _ft(modified)
        node.state = state_bits & 0xFFFFFFFF

    def set_root(self, clsid: ClsidT = None, modified=None) -> None:
        """设置 Root Entry 的 CLSID 和修改时间（创建时间按规范恒为 0）。"""
        if clsid is not None:
            self.root.clsid = clsid_bytes(clsid)
        if modified is not None:
            self.root.mtime = _ft(modified)

    def add_stream(self, path: PathT, data: Union[bytes, bytearray, memoryview]) -> None:
        """添加流；父存储自动创建。同一存储下名称比较不区分大小写，重复会报错。

        path  流路径，如 "VBA/Module1"
        data  流内容（bytes）
        """
        parts = self._split(path)
        parent = self._get_storage(parts[:-1])
        key = _w_sort_key(parts[-1])
        if key in parent.children:
            raise CfbError("重复的目录项: %s" % "/".join(parts))
        node = _WNode(parts[-1], TYPE_STREAM)
        node.data = bytes(data)
        parent.children[key] = node

    def has(self, path: PathT) -> bool:
        """路径是否已存在。"""
        node = self.root
        for p in self._split(path):
            node = node.children.get(_w_sort_key(p))
            if node is None:
                return False
        return True

    # ---- 序列化 ----
    @staticmethod
    def _rb_tree(nodes: List[_WNode]) -> int:
        """把已排序的兄弟节点组织成平衡二叉树并着色，返回根的 sid。"""
        if not nodes:
            return NOSTREAM
        depth_of: Dict[int, int] = {}

        def build(lo: int, hi: int, depth: int) -> int:
            if lo > hi:
                return NOSTREAM
            mid = (lo + hi) // 2
            n = nodes[mid]
            depth_of[id(n)] = depth
            n.left = build(lo, mid - 1, depth + 1)
            n.right = build(mid + 1, hi, depth + 1)
            return n.sid

        root_sid = build(0, len(nodes) - 1, 0)
        maxd = max(depth_of.values())
        for n in nodes:
            n.color = RED if (maxd > 0 and depth_of[id(n)] == maxd) else BLACK
        return root_sid

    def to_bytes(self) -> bytes:
        """生成完整的复合文档字节串。"""
        # 1) 给目录项分配 sid：广度优先，每层按 CFB 排序规则
        order: List[_WNode] = [self.root]
        queue = [self.root]
        while queue:
            nxt = []
            for st in queue:
                kids = [st.children[k] for k in sorted(st.children)]
                for k in kids:
                    k.sid = len(order)
                    order.append(k)
                    if k.kind == TYPE_STORAGE:
                        nxt.append(k)
            queue = nxt
        for st in order:
            if st.kind in (TYPE_STORAGE, TYPE_ROOT):
                kids = [st.children[k] for k in sorted(st.children)]
                st.child = self._rb_tree(kids)

        streams = [n for n in order if n.kind == TYPE_STREAM]
        mini = [n for n in streams if 0 < len(n.data) < MINI_STREAM_CUTOFF]
        big = [n for n in streams if len(n.data) >= MINI_STREAM_CUTOFF]

        # 2) 迷你流布局
        ministream = bytearray()
        minifat: List[int] = []
        for n in mini:
            cnt = (len(n.data) + MINI_SECTOR_SIZE - 1) // MINI_SECTOR_SIZE
            first = len(minifat)
            n.start = first
            n.size = len(n.data)
            for i in range(cnt):
                minifat.append(first + i + 1 if i < cnt - 1 else ENDOFCHAIN)
            ministream += n.data + b"\x00" * (cnt * MINI_SECTOR_SIZE - len(n.data))
        for n in streams:
            if len(n.data) == 0:
                n.start = ENDOFCHAIN
                n.size = 0

        def nsec(nbytes: int) -> int:
            return (nbytes + SECTOR_SIZE - 1) // SECTOR_SIZE

        n_dir = nsec(len(order) * 128)
        n_minifat = nsec(len(minifat) * 4)
        n_ministream = nsec(len(ministream))
        n_big = sum(nsec(len(n.data)) for n in big)
        n_data = n_dir + n_minifat + n_ministream + n_big

        n_fat, n_difat = 1, 0
        while True:
            total = n_data + n_fat + n_difat
            need_fat = (total + 127) // 128
            need_difat = 0 if need_fat <= 109 else (need_fat - 109 + 126) // 127
            if need_fat == n_fat and need_difat == n_difat:
                break
            n_fat, n_difat = max(n_fat, need_fat), max(n_difat, need_difat)
        total = n_data + n_fat + n_difat

        # 3) 扇区分配：FAT | DIFAT | 目录 | MiniFAT | 迷你流 | 大流
        fat = [FREESECT] * (n_fat * 128)
        cur = 0
        fat_secs = list(range(cur, cur + n_fat))
        for s in fat_secs:
            fat[s] = FATSECT
        cur += n_fat
        difat_secs = list(range(cur, cur + n_difat))
        for s in difat_secs:
            fat[s] = DIFSECT
        cur += n_difat

        def chain(count: int) -> int:
            nonlocal cur
            if count == 0:
                return ENDOFCHAIN
            first = cur
            for i in range(count):
                fat[cur + i] = cur + i + 1 if i < count - 1 else ENDOFCHAIN
            cur += count
            return first

        dir_start = chain(n_dir)
        minifat_start = chain(n_minifat)
        ministream_start = chain(n_ministream)
        sector_payload: List[Tuple[int, bytes]] = []
        for n in big:
            n.start = chain(nsec(len(n.data)))
            n.size = len(n.data)
            sector_payload.append((n.start, n.data))
        assert cur == total
        self.root.start = ministream_start
        self.root.size = len(ministream)

        # 4) 目录项
        dirbuf = bytearray()
        for n in order:
            dirbuf += self._dir_entry(n)
        while len(dirbuf) < n_dir * SECTOR_SIZE:
            dirbuf += (b"\x00" * 64 + b"\x00\x00" + b"\x00\x00" + struct.pack("<III", NOSTREAM, NOSTREAM, NOSTREAM)
                       + b"\x00" * 16 + b"\x00" * 4 + b"\x00" * 16 + b"\x00" * 4 + b"\x00" * 8)

        # 5) 头部与 DIFAT
        header_difat = fat_secs[:109] + [FREESECT] * (109 - min(109, n_fat))
        hdr = bytearray()
        hdr += SIGNATURE
        hdr += b"\x00" * 16
        hdr += struct.pack("<HHHHH", 0x003E, 0x0003, 0xFFFE, 9, 6)
        hdr += b"\x00" * 6
        hdr += struct.pack("<I", 0)  # 目录扇区数（v3 必须为 0）
        hdr += struct.pack("<I", n_fat)
        hdr += struct.pack("<I", dir_start)
        hdr += struct.pack("<I", 0)  # 事务签名
        hdr += struct.pack("<I", MINI_STREAM_CUTOFF)
        hdr += struct.pack("<I", minifat_start)
        hdr += struct.pack("<I", n_minifat)
        hdr += struct.pack("<I", difat_secs[0] if difat_secs else ENDOFCHAIN)
        hdr += struct.pack("<I", n_difat)
        hdr += struct.pack("<109I", *header_difat)
        assert len(hdr) == 512

        out = bytearray(hdr)
        out += b"\x00" * (total * SECTOR_SIZE)

        def put(sector: int, data: bytes) -> None:
            off = SECTOR_SIZE * (sector + 1)
            out[off:off + len(data)] = data

        put(fat_secs[0], struct.pack("<%dI" % len(fat), *fat))
        rest = fat_secs[109:]
        for i, s in enumerate(difat_secs):
            items = rest[i * 127:(i + 1) * 127]
            items = items + [FREESECT] * (127 - len(items))
            nxt = difat_secs[i + 1] if i + 1 < len(difat_secs) else ENDOFCHAIN
            put(s, struct.pack("<128I", *(items + [nxt])))
        if n_dir:
            put(dir_start, bytes(dirbuf))
        if n_minifat:
            mf = minifat + [FREESECT] * (n_minifat * 128 - len(minifat))
            put(minifat_start, struct.pack("<%dI" % len(mf), *mf))
        if n_ministream:
            put(ministream_start, bytes(ministream))
        for start, data in sector_payload:
            put(start, data)
        return bytes(out)

    @staticmethod
    def _dir_entry(n: _WNode) -> bytes:
        name = n.name.encode("utf-16-le")
        nb = name + b"\x00\x00"
        e = bytearray()
        e += nb + b"\x00" * (64 - len(nb))
        e += struct.pack("<H", len(nb))
        e += struct.pack("<BB", n.kind, n.color)
        e += struct.pack("<III", n.left, n.right, n.child)
        if n.kind == TYPE_STREAM:
            e += b"\x00" * 16 + b"\x00" * 4 + b"\x00" * 16
            e += struct.pack("<IQ", n.start, n.size)
        elif n.kind == TYPE_ROOT:
            e += n.clsid + struct.pack("<I", n.state) + struct.pack("<QQ", 0, n.mtime)
            e += struct.pack("<IQ", n.start, n.size)
        else:
            e += n.clsid + struct.pack("<I", n.state) + struct.pack("<QQ", n.ctime, n.mtime)
            e += struct.pack("<IQ", 0, 0)
        assert len(e) == 128
        return bytes(e)


def build_cfb(streams: Iterable[Tuple[PathT, bytes]], root_clsid: ClsidT = None,
              storages: Iterable[Tuple[PathT, ClsidT]] = (), dt: Optional[_dt.datetime] = None) -> bytes:
    """便捷函数：一次性由 (路径, 数据) 列表生成复合文档。

    streams     [(path, data), ...]
    root_clsid  根 CLSID
    storages    [(path, clsid), ...] 需要显式 CLSID 的存储（或空存储）
    dt          存储时间戳（None 为 0）
    返回 bytes
    """
    w = CfbWriter(root_clsid=root_clsid, dt=dt)
    for p, c in storages:
        w.add_storage(p, clsid=c)
    for p, d in streams:
        w.add_stream(p, d)
    return w.to_bytes()


# ===========================================================================
# 独立读取器（不复用上面任何写入器代码）
# ===========================================================================

class CfbEntry:
    """读取器解析出的一个目录项。"""

    def __init__(self, sid: int, raw: bytes):
        self.sid = sid
        nlen = struct.unpack_from("<H", raw, 64)[0]
        self.name_len = nlen
        self.name = raw[:max(0, nlen - 2)].decode("utf-16-le", "replace") if nlen else ""
        self.type = raw[66]
        self.color = raw[67]
        self.left, self.right, self.child = struct.unpack_from("<III", raw, 68)
        self.clsid = raw[80:96]
        self.state = struct.unpack_from("<I", raw, 96)[0]
        self.ctime, self.mtime = struct.unpack_from("<QQ", raw, 100)
        self.start = struct.unpack_from("<I", raw, 116)[0]
        self.size = struct.unpack_from("<Q", raw, 120)[0]
        self.path: Tuple[str, ...] = ()
        self.children: List["CfbEntry"] = []

    @property
    def is_stream(self) -> bool:
        return self.type == 2

    @property
    def is_storage(self) -> bool:
        return self.type in (1, 5)

    def __repr__(self):
        return "<CfbEntry %d %r type=%d size=%d>" % (self.sid, "/".join(self.path), self.type, self.size)


def _r_cmp_key(name: str) -> tuple:
    """读取器自己的名称比较键（与写入器实现分开写，用于独立核对排序）。"""
    b = name.encode("utf-16-le")
    units = list(struct.unpack("<%dH" % (len(b) // 2), b))
    up = []
    for u in units:
        if 0xD800 <= u < 0xE000:
            up.append(u)
        else:
            s = chr(u).upper()
            up.append(ord(s) if len(s) == 1 and ord(s) < 0x10000 else u)
    return (len(units), tuple(up))


class CfbReader:
    """独立的复合文档读取与校验器。

    r = CfbReader(data)            # strict=True 时发现结构问题直接抛 CfbError
    r.list_streams()               # ["VBA/dir", ...]
    r.open("VBA/dir")              # bytes
    r.warnings                     # 非致命问题列表（strict=False 时收集）
    r.entry("VBA")                 # CfbEntry（含 clsid、ctime、mtime）
    """

    def __init__(self, data: bytes, strict: bool = True):
        self.data = bytes(data)
        self.strict = strict
        self.warnings: List[str] = []
        self._parse()

    def _problem(self, msg: str) -> None:
        if self.strict:
            raise CfbError(msg)
        self.warnings.append(msg)

    # ---- 头 ----
    def _parse(self) -> None:
        d = self.data
        if len(d) < 512 or d[:8] != SIGNATURE:
            raise CfbError("不是复合文档（签名不符）")
        (self.minor, self.major, bom, sshift, mshift) = struct.unpack_from("<5H", d, 24)
        if bom != 0xFFFE:
            raise CfbError("字节序标记不是 0xFFFE")
        if d[8:24] != b"\x00" * 16:
            self._problem("头部 CLSID 应为全 0")
        if self.major == 3:
            if sshift != 9:
                raise CfbError("v3 扇区移位必须为 9")
        elif self.major == 4:
            if sshift != 12:
                raise CfbError("v4 扇区移位必须为 12")
        else:
            raise CfbError("不支持的主版本 %d" % self.major)
        if self.minor != 0x003E:
            self._problem("Minor 版本应为 0x003E，实际 0x%04X" % self.minor)
        if mshift != 6:
            raise CfbError("迷你扇区移位必须为 6")
        self.ssize = 1 << sshift
        self.msize = 1 << mshift
        (n_dir_sec, self.n_fat, self.dir_start, _tx, self.cutoff, self.minifat_start, self.n_minifat,
         self.difat_start, self.n_difat) = struct.unpack_from("<9I", d, 40)
        if self.major == 3 and n_dir_sec != 0:
            self._problem("v3 的目录扇区数必须为 0")
        if self.cutoff != 4096:
            self._problem("mini stream cutoff 应为 4096")
        body = len(d) - self.ssize
        if body % self.ssize:
            self._problem("文件长度不是扇区大小的整数倍")
        self.n_sectors = body // self.ssize
        self._used: Dict[int, str] = {}

        # ---- DIFAT ----
        difat = list(struct.unpack_from("<109I", d, 76))
        fat_secs = [s for s in difat[:min(109, self.n_fat)]]
        for s in difat[min(109, self.n_fat):]:
            if s != FREESECT:
                self._problem("头部 DIFAT 未用项应为 FREESECT")
        difat_chain = []
        s = self.difat_start
        per = self.ssize // 4 - 1
        seen = set()
        while s != ENDOFCHAIN and len(fat_secs) < self.n_fat:
            if s in seen or s >= self.n_sectors:
                raise CfbError("DIFAT 链损坏")
            seen.add(s)
            difat_chain.append(s)
            vals = struct.unpack_from("<%dI" % (per + 1), d, self.ssize * (s + 1))
            need = self.n_fat - len(fat_secs)
            fat_secs += list(vals[:min(per, need)])
            s = vals[per]
        if len(difat_chain) != self.n_difat:
            self._problem("DIFAT 扇区数与头部不符：%d vs %d" % (len(difat_chain), self.n_difat))
        if len(fat_secs) != self.n_fat:
            raise CfbError("FAT 扇区数不足")
        self.fat_secs = fat_secs
        self.difat_secs = difat_chain

        # ---- FAT ----
        fat: List[int] = []
        per_fat = self.ssize // 4
        for s in fat_secs:
            if s >= self.n_sectors:
                raise CfbError("FAT 扇区号越界")
            fat += list(struct.unpack_from("<%dI" % per_fat, d, self.ssize * (s + 1)))
        self.fat = fat
        if len(fat) < self.n_sectors:
            raise CfbError("FAT 项不足以覆盖全部扇区")
        for s in fat_secs:
            if fat[s] != FATSECT:
                self._problem("FAT 扇区 %d 在 FAT 中未标记为 FATSECT" % s)
            self._mark(s, "FAT")
        for s in difat_chain:
            if fat[s] != DIFSECT:
                self._problem("DIFAT 扇区 %d 在 FAT 中未标记为 DIFSECT" % s)
            self._mark(s, "DIFAT")
        for i in range(self.n_sectors, len(fat)):
            if fat[i] != FREESECT:
                self._problem("超出文件末尾的 FAT 项 %d 不是 FREESECT" % i)

        # ---- 目录 ----
        dir_chain = self._chain(self.dir_start, "目录")
        raw = b"".join(self._sector(s) for s in dir_chain)
        self.entries: List[CfbEntry] = [CfbEntry(i, raw[i * 128:(i + 1) * 128]) for i in range(len(raw) // 128)]
        if not self.entries or self.entries[0].type != TYPE_ROOT:
            raise CfbError("第 0 个目录项不是 Root Entry")
        for e in self.entries:
            if e.type == TYPE_UNALLOCATED:
                if raw[e.sid * 128:e.sid * 128 + 64] != b"\x00" * 64:
                    self._problem("空闲目录项 %d 名称区非零" % e.sid)
                continue
            if e.type not in (1, 2, 5):
                self._problem("目录项 %d 类型非法 %d" % (e.sid, e.type))
            if e.name_len % 2 or e.name_len > 64 or e.name_len < 2:
                self._problem("目录项 %d 名称长度非法" % e.sid)
            elif raw[e.sid * 128 + e.name_len - 2:e.sid * 128 + e.name_len] != b"\x00\x00":
                self._problem("目录项 %d 名称缺少终止符" % e.sid)
            if e.color not in (0, 1):
                self._problem("目录项 %d 颜色非法" % e.sid)
            if e.type == 2 and (e.ctime or e.mtime):
                self._problem("流 %r 的时间戳必须为 0" % e.name)
            if e.type == 5 and e.ctime:
                self._problem("Root Entry 创建时间必须为 0")
            if self.major == 3 and e.size >> 32:
                self._problem("v3 流大小高 32 位必须为 0")

        # ---- MiniFAT 与迷你流 ----
        root = self.entries[0]
        mf_chain = self._chain(self.minifat_start, "MiniFAT") if self.n_minifat else []
        if len(mf_chain) != self.n_minifat:
            self._problem("MiniFAT 扇区数与头部不符")
        mfb = b"".join(self._sector(s) for s in mf_chain)
        self.minifat = list(struct.unpack("<%dI" % (len(mfb) // 4), mfb))
        if root.size:
            rc = self._chain(root.start, "迷你流")
            if len(rc) != (root.size + self.ssize - 1) // self.ssize:
                self._problem("迷你流链长度与 Root Entry 大小不符")
            self.ministream = b"".join(self._sector(s) for s in rc)[:root.size]
        else:
            self.ministream = b""
        self._mini_used: Dict[int, str] = {}

        # ---- 树遍历 ----
        self._visited = set()
        root.path = ()
        self._visited.add(0)
        self._walk_storage(root)
        for e in self.entries:
            if e.type != TYPE_UNALLOCATED and e.sid not in self._visited:
                self._problem("目录项 %d %r 不可达" % (e.sid, e.name))

        # 流链检查
        self._by_path: Dict[Tuple[str, ...], CfbEntry] = {}
        for e in self.entries:
            if e.sid in self._visited:
                self._by_path[tuple(p.upper() for p in e.path)] = e
                if e.type == 2:
                    self._check_stream(e)

        # 未使用的扇区必须是 FREESECT
        for i in range(self.n_sectors):
            if i not in self._used and fat[i] != FREESECT:
                self._problem("扇区 %d 未被任何结构使用但 FAT 值不是 FREESECT" % i)

    def _mark(self, s: int, owner: str) -> None:
        if s in self._used:
            self._problem("扇区 %d 被重复使用（%s 与 %s）" % (s, self._used[s], owner))
        self._used[s] = owner

    def _sector(self, s: int) -> bytes:
        off = self.ssize * (s + 1)
        return self.data[off:off + self.ssize]

    def _chain(self, start: int, owner: str) -> List[int]:
        out = []
        s = start
        guard = set()
        while s != ENDOFCHAIN:
            if s > MAXREGSECT or s >= self.n_sectors:
                raise CfbError("%s 链含非法扇区号 0x%X" % (owner, s))
            if s in guard:
                raise CfbError("%s 链出现环" % owner)
            guard.add(s)
            self._mark(s, owner)
            out.append(s)
            s = self.fat[s]
        return out

    def _mini_chain(self, start: int, owner: str) -> List[int]:
        out = []
        s = start
        guard = set()
        while s != ENDOFCHAIN:
            if s >= len(self.minifat) or s in guard:
                raise CfbError("%s 迷你链损坏" % owner)
            guard.add(s)
            if s in self._mini_used:
                self._problem("迷你扇区 %d 被重复使用" % s)
            self._mini_used[s] = owner
            out.append(s)
            s = self.minifat[s]
        return out

    def _walk_storage(self, st: CfbEntry) -> None:
        kids: List[CfbEntry] = []
        if st.child != NOSTREAM:
            self._black_height(st.child, st, kids)
        keys = [_r_cmp_key(k.name) for k in kids]
        for a, b in zip(keys, keys[1:]):
            if not a < b:
                self._problem("存储 %r 的子项排序违反 CFB 比较规则或重名" % "/".join(st.path))
        st.children = kids
        for k in kids:
            k.path = st.path + (k.name,)
            if k.is_storage:
                if k.type == TYPE_ROOT:
                    self._problem("非根位置出现 Root Entry")
                self._walk_storage(k)
            elif k.child != NOSTREAM:
                self._problem("流 %r 不应有子节点" % k.name)

    def _black_height(self, sid: int, parent: CfbEntry, acc: List[CfbEntry], parent_red: bool = False) -> int:
        """中序遍历兄弟树，同时检查红黑树不变量；返回黑高。"""
        if sid == NOSTREAM:
            return 1
        if sid >= len(self.entries):
            raise CfbError("目录树指针越界 %d" % sid)
        if sid in self._visited:
            raise CfbError("目录树中目录项 %d 被引用多次" % sid)
        self._visited.add(sid)
        e = self.entries[sid]
        if e.type == TYPE_UNALLOCATED:
            raise CfbError("目录树引用了空闲目录项 %d" % sid)
        red = e.color == RED
        if red and parent_red:
            self._problem("红黑树：红节点 %r 的父节点也是红色" % e.name)
        lh = self._black_height(e.left, parent, acc, red)
        acc.append(e)
        rh = self._black_height(e.right, parent, acc, red)
        if lh != rh:
            self._problem("红黑树：%r 子树黑高不一致" % e.name)
        return lh + (0 if red else 1)

    def _check_stream(self, e: CfbEntry) -> None:
        if e.size == 0:
            if e.start not in (ENDOFCHAIN, 0):
                self._problem("空流 %r 起始扇区应为 ENDOFCHAIN" % e.name)
            return
        if e.size < self.cutoff:
            ch = self._mini_chain(e.start, "/".join(e.path))
            if len(ch) != (e.size + self.msize - 1) // self.msize:
                self._problem("迷你流 %r 链长度与大小不符" % e.name)
        else:
            ch = self._chain(e.start, "/".join(e.path))
            if len(ch) != (e.size + self.ssize - 1) // self.ssize:
                self._problem("流 %r 链长度与大小不符" % e.name)

    # ---- 公共接口 ----
    @staticmethod
    def _parts(path) -> Tuple[str, ...]:
        if isinstance(path, str):
            return tuple(p for p in path.split("/") if p)
        return tuple(path)

    def entry(self, path) -> CfbEntry:
        """按路径取目录项（大小写不敏感）；不存在时抛 KeyError。"""
        key = tuple(p.upper() for p in self._parts(path))
        return self._by_path[key]

    def exists(self, path) -> bool:
        try:
            self.entry(path)
            return True
        except KeyError:
            return False

    def open(self, path) -> bytes:
        """读出一个流的全部字节。"""
        e = self.entry(path)
        if not e.is_stream:
            raise CfbError("%s 不是流" % "/".join(e.path))
        if e.size == 0:
            return b""
        if e.size < self.cutoff:
            out = bytearray()
            s = e.start
            while s != ENDOFCHAIN:
                out += self.ministream[s * self.msize:(s + 1) * self.msize]
                s = self.minifat[s]
            return bytes(out[:e.size])
        out = bytearray()
        s = e.start
        while s != ENDOFCHAIN:
            out += self._sector(s)
            s = self.fat[s]
        return bytes(out[:e.size])

    def walk(self):
        """按树顺序生成 (路径字符串, CfbEntry)，根除外。"""
        def rec(st):
            for k in st.children:
                yield "/".join(k.path), k
                if k.is_storage:
                    yield from rec(k)
        yield from rec(self.entries[0])

    def list_streams(self) -> List[str]:
        return [p for p, e in self.walk() if e.is_stream]

    def list_storages(self) -> List[str]:
        return [p for p, e in self.walk() if e.is_storage]

    def children(self, path="") -> List[CfbEntry]:
        e = self.entries[0] if not self._parts(path) else self.entry(path)
        return list(e.children)

    @property
    def root(self) -> CfbEntry:
        return self.entries[0]


# ===========================================================================
# [MS-OLEPS] 属性集（SummaryInformation / DocumentSummaryInformation）
# ===========================================================================

FMTID_SUMMARY = "{F29F85E0-4FF9-1068-AB91-08002B27B3D9}"
FMTID_DOCSUMMARY = "{D5CDD502-2E9C-101B-9397-08002B2CF9AE}"
FMTID_USERDEFINED = "{D5CDD505-2E9C-101B-9397-08002B2CF9AE}"

VT_I2, VT_I4, VT_BOOL, VT_LPSTR, VT_LPWSTR, VT_FILETIME = 0x0002, 0x0003, 0x000B, 0x001E, 0x001F, 0x0040

# SummaryInformation 属性 ID
PIDSI = {"title": 2, "subject": 3, "author": 4, "keywords": 5, "comments": 6, "template": 7,
         "last_author": 8, "revnumber": 9, "edittime": 10, "lastprinted": 11, "create_dtm": 12,
         "lastsave_dtm": 13, "pagecount": 14, "wordcount": 15, "charcount": 16, "appname": 18,
         "security": 19}
# DocumentSummaryInformation 属性 ID
PIDDSI = {"category": 2, "manager": 14, "company": 15, "linksdirty": 16, "shareddoc": 19,
          "hyperlinkschanged": 22, "version": 23}


def _ps_value(vt: int, value, codepage: int) -> bytes:
    if vt == VT_I2:
        b = struct.pack("<HHh", VT_I2, 0, int(value)) + b"\x00\x00"
    elif vt == VT_I4:
        b = struct.pack("<HHi", VT_I4, 0, int(value))
    elif vt == VT_BOOL:
        b = struct.pack("<HHH", VT_BOOL, 0, 0xFFFF if value else 0) + b"\x00\x00"
    elif vt == VT_FILETIME:
        b = struct.pack("<HHQ", VT_FILETIME, 0, _ft(value))
    elif vt == VT_LPSTR:
        if codepage == 1200:
            s = str(value).encode("utf-16-le") + b"\x00\x00"
            while len(s) % 4:
                s += b"\x00\x00"
        else:
            s = str(value).encode("cp%d" % codepage) + b"\x00"
        b = struct.pack("<HHI", VT_LPSTR, 0, len(s)) + s
    elif vt == VT_LPWSTR:
        s = str(value).encode("utf-16-le") + b"\x00\x00"
        b = struct.pack("<HHI", VT_LPWSTR, 0, len(s) // 2) + s
    else:
        raise CfbError("不支持的属性类型 0x%X" % vt)
    while len(b) % 4:
        b += b"\x00"
    return b


def property_set_stream(fmtid: str, props: Sequence[Tuple[int, int, object]], codepage: int = 1200,
                        os_version: int = 0x00020A00) -> bytes:
    """生成一个 [MS-OLEPS] PropertySetStream（单个属性集）。

    fmtid      属性集 FMTID（如 FMTID_SUMMARY）
    props      [(属性ID, VT类型, 值), ...]；会自动在最前面加 CodePage(ID 1, VT_I2)
    codepage   属性集代码页：1200（UTF-16，字符串以 UTF-16LE 存放，Size 补齐到 4 的倍数）或 936/1252 等
    os_version SystemIdentifier（默认 Windows NT 10）
    返回 bytes
    """
    items = [(1, VT_I2, codepage)] + [p for p in props if p[0] != 1]
    items.sort(key=lambda t: t[0])
    vals = [_ps_value(vt, v, codepage) for _, vt, v in items]
    hdr_len = 8 + 8 * len(items)
    offs = []
    pos = hdr_len
    for v in vals:
        offs.append(pos)
        pos += len(v)
    pset = struct.pack("<II", pos, len(items))
    for (pid, _, _), off in zip(items, offs):
        pset += struct.pack("<II", pid, off)
    pset += b"".join(vals)
    head = struct.pack("<HHI", 0xFFFE, 0, os_version) + b"\x00" * 16 + struct.pack("<I", 1)
    head += clsid_bytes(fmtid) + struct.pack("<I", 48)
    return head + pset


def summary_information(title: str = "", subject: str = "", author: str = "", keywords: str = "",
                        comments: str = "", last_author: str = "", app_name: str = "",
                        created: Optional[_dt.datetime] = None, modified: Optional[_dt.datetime] = None,
                        template: str = "", revision: str = "1", security: int = 0,
                        codepage: int = 1200) -> bytes:
    """生成 \\x05SummaryInformation 流（标题、主题、作者、关键词、备注、最后保存者、应用名、时间）。

    空字符串的属性不写入。created/modified 默认 DEFAULT_DT。
    """
    props = []
    for key, val in (("title", title), ("subject", subject), ("author", author), ("keywords", keywords),
                     ("comments", comments), ("template", template), ("last_author", last_author or author),
                     ("revnumber", revision), ("appname", app_name)):
        if val:
            props.append((PIDSI[key], VT_LPSTR, val))
    props.append((PIDSI["create_dtm"], VT_FILETIME, created or DEFAULT_DT))
    props.append((PIDSI["lastsave_dtm"], VT_FILETIME, modified or created or DEFAULT_DT))
    props.append((PIDSI["security"], VT_I4, security))
    return property_set_stream(FMTID_SUMMARY, props, codepage=codepage)


def document_summary_information(company: str = "", manager: str = "", category: str = "",
                                 app_version: int = 0x000C0000, codepage: int = 1200) -> bytes:
    """生成 \\x05DocumentSummaryInformation 流（公司、经理、类别、版本）。"""
    props = []
    if category:
        props.append((PIDDSI["category"], VT_LPSTR, category))
    if manager:
        props.append((PIDDSI["manager"], VT_LPSTR, manager))
    if company:
        props.append((PIDDSI["company"], VT_LPSTR, company))
    props.append((PIDDSI["linksdirty"], VT_BOOL, False))
    props.append((PIDDSI["shareddoc"], VT_BOOL, False))
    props.append((PIDDSI["hyperlinkschanged"], VT_BOOL, False))
    props.append((PIDDSI["version"], VT_I4, app_version))
    return property_set_stream(FMTID_DOCSUMMARY, props, codepage=codepage)


def read_property_set(data: bytes) -> Dict[str, Dict[int, object]]:
    """独立解析 PropertySetStream，返回 {fmtid字符串: {属性ID: 值}}。字符串按属性集代码页解码。"""
    bom, ver, _osv = struct.unpack_from("<HHI", data, 0)
    if bom != 0xFFFE:
        raise CfbError("属性集字节序错误")
    nsets = struct.unpack_from("<I", data, 24)[0]
    out: Dict[str, Dict[int, object]] = {}
    for i in range(nsets):
        fmt = clsid_str(data[28 + i * 20:44 + i * 20])
        off = struct.unpack_from("<I", data, 44 + i * 20)[0]
        size, n = struct.unpack_from("<II", data, off)
        ids = [struct.unpack_from("<II", data, off + 8 + 8 * j) for j in range(n)]
        cp = 1252
        for pid, po in ids:
            if pid == 1:
                cp = struct.unpack_from("<H", data, off + po + 4)[0]
        props: Dict[int, object] = {}
        for pid, po in ids:
            p = off + po
            vt = struct.unpack_from("<H", data, p)[0]
            if vt == VT_I2:
                v = struct.unpack_from("<h", data, p + 4)[0]
            elif vt == VT_I4:
                v = struct.unpack_from("<i", data, p + 4)[0]
            elif vt == VT_BOOL:
                v = struct.unpack_from("<H", data, p + 4)[0] != 0
            elif vt == VT_FILETIME:
                v = struct.unpack_from("<Q", data, p + 4)[0]
            elif vt == VT_LPSTR:
                ln = struct.unpack_from("<I", data, p + 4)[0]
                raw = data[p + 8:p + 8 + ln]
                if cp == 1200:
                    v = raw.decode("utf-16-le").split("\x00")[0]
                else:
                    v = raw.split(b"\x00")[0].decode("cp%d" % (cp & 0xFFFF), "replace")
            elif vt == VT_LPWSTR:
                ln = struct.unpack_from("<I", data, p + 4)[0]
                v = data[p + 8:p + 8 + 2 * ln].decode("utf-16-le").split("\x00")[0]
            else:
                v = ("vt", vt)
            props[pid] = v
        out[fmt] = props
    return out
