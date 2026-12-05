"""docx / docm 自测样本：覆盖标题、样式、表格合并、批注、修订、隐藏文字、页眉页脚、属性、
PNG/JPEG 内嵌图片、超链接（含 UNC）、远程模板与宏。

run(mb, rng) 生成：
  docx/网络运维交接说明.docx
  docx/网络运维交接说明_宏.docm
另提供 tiny_png() / tiny_jpeg()：纯标准库生成的最小合法 PNG 与 baseline JPEG（供其他自测复用）。
"""
from __future__ import annotations

import random
import struct
import zlib
from typing import Optional, Sequence

from ..conventions import TEST_MARKER_LINE
from ..manifest import planted
from ..ooxml import docx as D
from .. import images as IMG

TOPO_LINES = ["核心交换机 CORE-SW01 10.20.0.1", "管理口令：Sw#Topo2024", "汇聚交换机 10.20.0.2"]


def topo_image():
    """拓扑截图（PNG，带文字，ocr_text = TOPO_LINES）。"""
    return IMG.render_text(TOPO_LINES, "png", size=16, marker=False, backend="python")

__all__ = ["run", "build_sample", "tiny_png", "tiny_jpeg"]


# ---------------------------------------------------------------------------
# 最小 PNG（RGB 8 位，zlib 压缩，filter 0）
# ---------------------------------------------------------------------------
def tiny_png(width: int = 64, height: int = 40) -> bytes:
    """生成一个 width×height 的彩色条纹 PNG（确定性）。"""
    colors = [(0x1F, 0x4E, 0x79), (0xC0, 0x00, 0x00), (0xFF, 0xC0, 0x00), (0x70, 0xAD, 0x47)]
    raw = bytearray()
    for y in range(height):
        raw.append(0)
        for x in range(width):
            r, g, b = colors[(x * len(colors)) // width]
            if y < 4 or y >= height - 4:
                r, g, b = 255, 255, 255
            raw += bytes((r, g, b))

    def chunk(typ: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + typ + data + struct.pack(">I", zlib.crc32(typ + data) & 0xFFFFFFFF)

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(bytes(raw), 9))
            + chunk(b"IEND", b""))


# ---------------------------------------------------------------------------
# 最小 baseline JPEG（JFIF，YCbCr 4:4:4，每个 8×8 块为纯色，因此只有 DC 系数）
# ---------------------------------------------------------------------------
_DC_BITS = (0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0)   # ITU T.81 附录 K 表 K.3（亮度 DC）
_DC_VALS = tuple(range(12))
_AC_BITS = (1,) + (0,) * 15                                   # 只含 EOB(0x00) 一个码字 "0"
_AC_VALS = (0x00,)


def _huff_codes(bits: Sequence[int], vals: Sequence[int]) -> dict:
    codes, code, k = {}, 0, 0
    for length in range(1, 17):
        for _ in range(bits[length - 1]):
            codes[vals[k]] = (code, length)
            code += 1
            k += 1
        code <<= 1
    return codes


class _BitWriter:
    def __init__(self):
        self.out = bytearray()
        self.acc = 0
        self.n = 0

    def put(self, value: int, length: int):
        for i in range(length - 1, -1, -1):
            self.acc = (self.acc << 1) | ((value >> i) & 1)
            self.n += 1
            if self.n == 8:
                self.out.append(self.acc)
                if self.acc == 0xFF:
                    self.out.append(0x00)  # 字节填充
                self.acc, self.n = 0, 0

    def flush(self) -> bytes:
        while self.n:
            self.put(1, 1)  # 用 1 补齐
        return bytes(self.out)


def tiny_jpeg(blocks: Optional[Sequence[Sequence[tuple]]] = None) -> bytes:
    """生成一个 baseline JPEG。

    blocks  二维列表，每个元素是一个 8×8 块的 (R, G, B) 颜色；默认 2 行 × 4 列彩色块（32×16 像素）。
    返回 JPEG 字节（SOI、APP0 JFIF、DQT、SOF0、DHT×2、SOS、EOI）。
    """
    if blocks is None:
        blocks = [[(0x1F, 0x4E, 0x79), (0xFF, 0xFF, 0xFF), (0xC0, 0x00, 0x00), (0x70, 0xAD, 0x47)],
                  [(0xFF, 0xC0, 0x00), (0x40, 0x40, 0x40), (0xFF, 0xFF, 0xFF), (0x5B, 0x9B, 0xD5)]]
    bh, bw = len(blocks), len(blocks[0])
    width, height = bw * 8, bh * 8
    dc = _huff_codes(_DC_BITS, _DC_VALS)
    ac = _huff_codes(_AC_BITS, _AC_VALS)
    bw_ = _BitWriter()
    pred = [0, 0, 0]
    for row in blocks:
        for (r, g, b) in row:
            ycc = (0.299 * r + 0.587 * g + 0.114 * b,
                   -0.168736 * r - 0.331264 * g + 0.5 * b + 128,
                   0.5 * r - 0.418688 * g - 0.081312 * b + 128)
            for ci, v in enumerate(ycc):
                v = min(255.0, max(0.0, v))
                q = int(round(8 * (v - 128)))          # 纯色块 DCT 的 DC 系数 = 8×(样本-128)；量化表全 1
                diff = q - pred[ci]
                pred[ci] = q
                cat = abs(diff).bit_length()
                code, ln = dc[cat]
                bw_.put(code, ln)
                if cat:
                    bw_.put(diff if diff > 0 else diff + (1 << cat) - 1, cat)
                code, ln = ac[0x00]  # EOB
                bw_.put(code, ln)
    scan = bw_.flush()

    def seg(marker: int, payload: bytes) -> bytes:
        return struct.pack(">HH", 0xFF00 | marker, len(payload) + 2) + payload

    app0 = b"JFIF\x00" + bytes((1, 1, 0)) + struct.pack(">HH", 72, 72) + b"\x00\x00"
    dqt = b"\x00" + b"\x01" * 64
    sof = struct.pack(">BHHB", 8, height, width, 3) + bytes((1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0))
    dht = (b"\x00" + bytes(_DC_BITS) + bytes(_DC_VALS) + b"\x10" + bytes(_AC_BITS) + bytes(_AC_VALS))
    sos = bytes((3, 1, 0x00, 2, 0x00, 3, 0x00, 0, 63, 0))
    return (b"\xff\xd8" + seg(0xE0, app0) + seg(0xDB, dqt) + seg(0xC0, sof) + seg(0xC4, dht)
            + seg(0xDA, sos) + scan + b"\xff\xd9")


# ---------------------------------------------------------------------------
# 样本内容
# ---------------------------------------------------------------------------
TEMPLATE_URL = "https://templates.example.com/corp/fmtkit-report.dotm"
UNC_URL = "file:///\\\\fs01.corp.example\\share\\运维\\交接清单.xlsx"
WIKI_URL = "https://wiki.example.com/net/handover?id=2024-017&lang=zh"


def build_sample(rng: random.Random, variant: str = "docx") -> tuple:
    """构造自测文档，返回 (DocxBuilder, 埋设值 dict)。variant: "docx" / "docm"。"""
    tag = "M" if variant == "docm" else "D"
    alphabet = "ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz23456789"
    psk = "PSK-Fake-" + "".join(rng.choice(alphabet) for _ in range(12))
    cmt_pwd = "Adm1n@Fake%s%04d" % (tag, rng.randrange(10000))
    old_pwd = "Old#Pass%s%04d" % (tag, rng.randrange(10000))
    secrets = {"comment": cmt_pwd, "hidden": psk, "deleted": old_pwd}

    b = D.DocxBuilder(author="张伟", track_revisions=False)
    b.title("核心网络运维交接说明（%s）" % ("宏版" if variant == "docm" else "内部"))
    b.subtitle("澜川商业银行股份有限公司 · 信息中心 · " + TEST_MARKER_LINE)
    b.heading("一、概述", 1)
    b.paragraph([
        "本文档记录数据中心网络的交接事项，",
        D.Run("密级：内部", bold=True, color="C00000"),
        "。请勿外传 & 转发 <仅限运维组>。",
        D.Run("（斜体、下划线示例）", italic=True, underline=True),
        D.Run("黑体加大示例", east_asia_font="黑体", size=14),
        D.Run("Consolas code", font="Consolas", highlight="yellow"),
    ], indent_first_chars=2)
    b.paragraph([
        "运维负责人由",
        D.Del("李娜", author="李娜"),
        D.Ins("王强", author="李娜"),
        "担任；原值班口令",
        D.Del(old_pwd, author="李娜"),
        D.Ins("已作废，见密码库", author="李娜"),
        "。",
    ])
    b.paragraph([
        "备注：VPN 网关 vpn.corp.example 的预共享密钥",
        D.Run(psk, hidden=True),
        "已按要求隐藏。",
    ])
    b.paragraph([
        "核心设备：",
        D.Comment(D.Run("核心交换机 CORE-SW01", bold=True),
                  "管理口令 %s，仅限值班人员使用。\n第二段批注：请于季度末轮换。" % cmt_pwd,
                  author="李娜", initials="LN"),
        "，部署在 A 机房。",
    ])
    b.paragraph("整段批注示例：本段落整体被批注。", comment={"text": "整段批注：请核对机房位置。",
                                                       "author": "王强"})
    b.paragraph("本段整体为隐藏文字，Word 默认不显示。", hidden=True)

    b.heading("二、设备清单", 1)
    b.table([
        ["区域", "设备", "管理地址", "备注"],
        ["数据中心 A", "核心交换机", "10.20.0.1", "双机热备"],
        ["", "汇聚交换机", "10.20.0.2", ""],
        ["数据中心 B", "边界防火墙", "198.51.100.10", "外网口 203.0.113.10"],
        ["合计：3 台设备（虚构）", "", "", ""],
    ], merges=[(1, 0, 2, 0), (1, 3, 2, 3), (4, 0, 4, 3)], col_widths_cm=[3.0, 3.6, 3.6, 4.4])

    b.heading("三、交接步骤", 2)
    b.numbered(["核对设备清单", "更新密码库（不要写在文档里）", ("二级步骤：通知安全组", 1)])
    b.bullets(["备份配置", "更新拓扑图"])

    b.heading("四、附图与链接", 2)
    b.image(topo_image().data, width_cm=6, descr="拓扑示意图（PNG）", caption="图 1 拓扑示意（虚构）")
    b.image(tiny_jpeg(), width_cm=4, descr="机柜照片（JPEG）", caption="图 2 机柜示意（虚构）")
    b.hyperlink("交接 Wiki 页面", WIKI_URL, prefix="详见：", tooltip="内部 Wiki")
    b.hyperlink("共享盘交接清单", UNC_URL, prefix="UNC 共享：")

    b.page_break()
    b.heading("五、修订记录", 2)
    b.deletion("整段删除：旧的交换机清单已作废。", author="王强")
    b.insertion("整段插入：新增灾备机房 C 的说明。", author="王强")

    b.header("澜川商业银行股份有限公司 内部资料 " + TEST_MARKER_LINE)
    b.footer(TEST_MARKER_LINE, page_number=True)
    b.properties(title="核心网络运维交接说明", subject="网络运维", author="张伟", last_modified_by="李娜",
                 company="澜川商业银行股份有限公司", manager="赵敏", keywords="运维;交接;TEST SAMPLE - FICTIONAL DATA",
                 description="虚构测试文档 " + TEST_MARKER_LINE, category="内部资料", revision=3,
                 custom={"密级": "内部", "项目编号": "PRJ-2024-017", "已审核": True})
    b.attached_template(TEMPLATE_URL)
    return b, secrets


_FEATURES = ["TABLE", "MERGED_CELLS", "COMMENT", "REVISION", "HIDDEN_TEXT", "HEADER_FOOTER",
             "DOC_PROPERTIES", "embedded_image_ocr", "HYPERLINK", "UNC_PATH", "external_template", "MULTI_PAGE"]
_RISKS = ["PASSWORD", "HIDDEN_CONTENT", "VPN_CONFIG", "INTERNAL_TOPOLOGY", "EXTERNAL_LINK", "CONFIDENTIAL_DOC"]


def _planted(secrets: dict) -> list:
    return [
        planted("PASSWORD", secrets["comment"], location="批注 comments.xml", entity="PASSWORD"),
        planted("VPN_CONFIG", secrets["hidden"], location="隐藏文字 w:vanish", entity="KEY"),
        planted("PASSWORD", secrets["deleted"], location="删除修订 w:del/w:delText", entity="PASSWORD"),
        planted("EXTERNAL_LINK", TEMPLATE_URL, location="settings.xml attachedTemplate", entity="URL"),
        planted("INTERNAL_TOPOLOGY", UNC_URL, location="超链接 UNC 路径", entity="FILE_PATH"),
        planted("credential", "Sw#Topo2024", "图 1 拓扑截图中的文字（OCR）"),
    ]


def run(mb, rng: random.Random) -> None:
    """生成 docx 与 docm 各一个样本并登记 manifest。"""
    b, secrets = build_sample(rng, "docx")
    art = b.build()
    mb.add("docx/网络运维交接说明.docx", art, format="docx", title="核心网络运维交接说明（docx 全特征）",
           features=_FEATURES, risks=_RISKS, planted=_planted(secrets), ocr_text=TOPO_LINES,
           notes="批注/隐藏文字/删除修订各埋一个口令；含 gridSpan+vMerge 表格、PNG+JPEG、UNC 超链接、远程模板")

    b, secrets = build_sample(rng, "docm")
    art = b.build(macro=True, vba_module_code='Sub AutoOpen()\r\n  \' TEST SAMPLE - FICTIONAL DATA\r\nEnd Sub\r\n')
    note = "vbaProject.bin 为%s" % ("fmtkit.vba 生成的 CFB" if art.meta.get("vba_is_real")
                                    else "占位字节（fmtkit.vba 未就绪）")
    mb.add("docx/网络运维交接说明_宏.docm", art, format="docm", title="核心网络运维交接说明（docm 宏版）",
           features=_FEATURES + ["MACRO"], risks=_RISKS + ["MACRO_RISK"], planted=_planted(secrets), ocr_text=TOPO_LINES,
           notes=note)
