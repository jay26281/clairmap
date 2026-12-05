"""pptx 模块自测：生成 pptx 与 pptm 各一个样本并登记 manifest。

run(mb, rng) 由 fmtkit 的总自测调用；也可被 fmtkit._selftest.pptx_check 单独调用。
"""
from __future__ import annotations

import random
import struct
import zlib

from ..common import DEFAULT_DT, TEST_MARKER_LINE
from ..manifest import planted
from ..ooxml.pptx import EMU_PER_CM, PptxBuilder


def make_png(width: int = 160, height: int = 90, seed: int = 0) -> bytes:
    """用 zlib 自写的最小 RGB PNG（色块 + 网格线，模拟拓扑示意图）。

    参数：width/height 像素尺寸；seed 改变配色。返回 PNG 字节。
    """
    def chunk(tag: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    base = [(68, 114, 196), (237, 125, 49), (112, 173, 71), (255, 192, 0)]
    raw = bytearray()
    for y in range(height):
        raw.append(0)  # 过滤类型 None
        for x in range(width):
            if x % 40 == 0 or y % 30 == 0:
                px = (40, 40, 40)
            else:
                px = base[((x // 40) + (y // 30) + seed) % len(base)]
            raw.extend(px)
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(bytes(raw), 9))
            + chunk(b"IEND", b""))


def _deck(macro: bool, rng: random.Random):
    """构造自测用演示文稿；返回 (artifact, planted 列表)。"""
    pw_hidden = "Hid@%04d#Ops" % rng.randint(0, 9999)
    pw_notes = "Nt#%06d" % rng.randint(0, 999999)
    creator = "王小明"
    host_ip = "192.0.2.%d" % rng.randint(10, 200)
    conn = "Server=10.20.30.40,1433;Database=ops_cmdb;User Id=ops_ro;Password=%s;" % pw_notes

    b = PptxBuilder(dt=DEFAULT_DT)
    b.slide(title="澜川商业银行股份有限公司 2024 年度运维汇报",
            body=["信息中心 运维组 · 内部资料", TEST_MARKER_LINE],
            layout="title", notes="开场：说明本次汇报范围仅限演示环境。")
    b.slide(title="核心系统巡检要点",
            body=["每日巡检", (1, "检查门户 portal.example.com 证书有效期"), (1, "核对备份任务日志"),
                  "每周巡检", (1, "漏洞扫描范围：10.20.0.0/16"), (2, "排除生产数据库网段"),
                  "变更窗口：周四 22:00 - 次日 02:00"],
            notes=["讲到备份时补充：演示库只读连接如下", conn, "不要把连接串发到群里。"])
    b.slide(title="服务器资产清单",
            table=[["主机名", "地址", "用途", "负责人"],
                   ["web-01.example.com", host_ip, "门户前端", "李雷"],
                   ["web-02.example.com", "192.0.2.12", "门户前端", None],
                   ["db-01.example.com", "10.20.30.40", "运维 CMDB", "韩梅梅"],
                   ["合计：3 台（演示数据）", None, None, None]],
            table_merges=[(1, 3, 2, 1), (4, 0, 1, 4)],
            col_widths=[3200400, 2438400, 2438400, 2438400],
            notes="表格最后一行为合并单元格；负责人列上下合并。")
    b.slide(title="机房拓扑示意", layout="title_only",
            image=_topo_png(),
            image_pos=(int(3 * EMU_PER_CM), int(4.5 * EMU_PER_CM), int(16 * EMU_PER_CM), int(9 * EMU_PER_CM)),
            image_descr="机房拓扑示意图：核心交换机与两台门户服务器")
    s = b.slide(title="附录：运维账号（内部，勿投影）",
                body=["堡垒机账号：ops_admin", "初始口令：" + pw_hidden, "到期后请在 vault.example.com 轮换"],
                hidden=True, notes="此页为隐藏幻灯片，放映时不显示。")
    b.text_box(s, "仅限信息中心内部", int(20 * EMU_PER_CM), int(17 * EMU_PER_CM), int(10 * EMU_PER_CM),
               int(1 * EMU_PER_CM), size=12, bold=True)
    b.properties(title="2024 年度运维汇报（演示）", subject="运维巡检", creator=creator,
                 last_modified_by="ops_admin", keywords="运维;巡检;TEST SAMPLE - FICTIONAL DATA",
                 category="内部资料", company="澜川商业银行股份有限公司", manager="张经理", revision=7)
    vba = ('Attribute VB_Name = "Module1"\r\n\' %s\r\nSub AutoOpen()\r\n    MsgBox "demo"\r\nEnd Sub\r\n'
           % TEST_MARKER_LINE) if macro else None
    art = b.build(macro=macro, vba_code=vba)
    pl = [planted("PASSWORD", pw_hidden, location="第 5 张（隐藏幻灯片）正文", entity="PASSWORD"),
          planted("CONNECTION_STRING", conn, location="第 2 张演讲者备注", entity="DATABASE"),
          planted("PASSWORD", pw_notes, location="第 2 张演讲者备注（连接串中的口令）", entity="PASSWORD"),
          planted("INTERNAL_TOPOLOGY", host_ip, location="第 3 张表格", entity="IP"),
          planted("PERSONAL_INFO", creator, location="docProps/core.xml dc:creator", entity="PERSON"),
          planted("ip", "10.20.30.41", "第 4 张拓扑图片中的文字（OCR）")]
    return art, pl


PPT_OCR = ["机房拓扑：门户服务器 portal01 10.20.30.41", "门户服务器 portal02 10.20.30.42"]


def _topo_png() -> bytes:
    from .. import images as IMG
    return IMG.render_text(PPT_OCR, "png", size=16, marker=False, backend="python").data


def run(mb, rng: random.Random) -> None:
    """生成 pptx/ops_report.pptx 与 pptx/ops_report_macro.pptm 并登记。"""
    feats = ["HIDDEN_SLIDE", "SPEAKER_NOTES", "TABLE", "MERGED_CELLS", "embedded_image_ocr", "DOC_PROPERTIES",
             "MULTI_PAGE"]
    risks = ["HIDDEN_CONTENT", "PASSWORD", "CONNECTION_STRING", "INTERNAL_TOPOLOGY", "PERSONAL_INFO"]
    art, pl = _deck(False, rng)
    mb.add("pptx/ops_report.pptx", art, format="pptx", title="年度运维汇报（含隐藏页与备注）",
           features=feats, risks=risks, planted=pl, ocr_text=PPT_OCR,
           notes="5 张幻灯片：标题页、多级项目符号、合并单元格表格、图片、隐藏页；4 张带备注。")
    art, pl = _deck(True, rng)
    vba_note = "" if art.meta.get("vba_real") else "（vbaProject.bin 为占位，fmtkit.vba 完成后自动变为真实 CFB）"
    mb.add("pptx/ops_report_macro.pptm", art, format="pptm", title="年度运维汇报（启用宏）",
           features=feats + ["MACRO"], risks=risks + ["MACRO_RISK"], planted=pl, ocr_text=PPT_OCR,
           notes="与 pptx 样本结构相同，带 ppt/vbaProject.bin" + vba_note)
