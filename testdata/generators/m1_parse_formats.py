"""补齐 M1 专用解析语料。输出到 parse-samples/finance-bank。

先用 JDK 21 和 Apache POI/Jackcess 运行同目录的 m1_parse_office.java，得到
PPT 和 MDB 中间工件。随后运行 python m1_parse_formats.py --office-dir <工件目录>。
XLSB 沿用 workbook/tests.rs 的 BIFF12 单测构造。WPS/DPS 沿用 .et 的 OLE
兼容写法，调整 CompObj 应用标识。EVTX 按单测文件头和公开 EVTX/BinXML
结构写一条虚构事件。PKCS#8 用只供测试的 Ed25519 种子和 friendlyName 属性。
"""
from __future__ import annotations

import argparse
import io
import random
import struct
import sys
import zipfile
import zlib
from pathlib import Path

TESTDATA = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TESTDATA / "tools"))
from fmtkit import cfb, worddoc
from fmtkit.common import TEST_MARKER
from fmtkit.manifest import Manifest

TOPICS = ("清算对账演练", "柜面切换核对", "报表归档抽查")
REL_BASE = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
PACKAGE_REL = "http://schemas.openxmlformats.org/package/2006/relationships"


def u32(value: int) -> bytes:
    return struct.pack("<I", value)


def utf16(value: str) -> bytes:
    return value.encode("utf-16le")


def wide(value: str) -> bytes:
    encoded = utf16(value)
    return u32(len(encoded) // 2) + encoded


def varint(value: int) -> bytes:
    encoded = bytearray()
    while value >= 128:
        encoded.append((value & 127) | 128)
        value >>= 7
    encoded.append(value)
    return bytes(encoded)


def biff(kind: int, payload: bytes = b"") -> bytes:
    return varint(kind) + varint(len(payload)) + payload


def xlsb(topic: str, endpoint: str) -> bytes:
    workbook = (
        biff(0x0083)
        + biff(0x008F)
        + biff(0x009C, u32(0) + u32(1) + wide("rId1") + wide("交接清单"))
        + biff(0x0090)
        + biff(0x0084)
    )
    sheet = biff(0x0081) + biff(0x0094, struct.pack("<4I", 0, 2, 0, 1)) + biff(0x0091)
    for row, values in enumerate([("项目", "取值"), (topic, endpoint), ("声明", TEST_MARKER)]):
        sheet += biff(0, u32(row))
        for col, value in enumerate(values):
            sheet += biff(6, u32(col) + u32(0) + wide(value))
    sheet += biff(0x0092) + biff(0x0082)

    def relationship(kind: str, target: str) -> str:
        return (
            f'<Relationships xmlns="{PACKAGE_REL}"><Relationship Id="rId1" '
            f'Type="{REL_BASE}/{kind}" Target="{target}"/></Relationships>'
        )

    content = (
        '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
        '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
        '<Override PartName="/xl/workbook.bin" '
        'ContentType="application/vnd.ms-excel.sheet.binary.macroEnabled.main"/>'
        '<Override PartName="/xl/worksheets/sheet1.bin" '
        'ContentType="application/vnd.ms-excel.worksheet"/></Types>'
    )
    parts = {
        "[Content_Types].xml": content,
        "_rels/.rels": relationship("officeDocument", "xl/workbook.bin"),
        "xl/workbook.bin": workbook,
        "xl/_rels/workbook.bin.rels": relationship("worksheet", "worksheets/sheet1.bin"),
        "xl/worksheets/sheet1.bin": sheet,
    }
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w") as archive:
        for name, data in parts.items():
            archive.writestr(zipfile.ZipInfo(name, (2026, 12, 1, 0, 0, 0)), data)
    return out.getvalue()


def office_cfb(data: bytes, title: str, wps: tuple[str, str] | None = None) -> bytes:
    reader = cfb.CfbReader(data, strict=False)
    streams = []
    storages = []
    for path, entry in reader.walk():
        if entry.is_storage:
            storages.append((entry.path, entry.clsid))
            continue
        if wps and entry.path == ("\x01CompObj",):
            continue
        payload = reader.open(path)
        if entry.path == ("\x05SummaryInformation",):
            # 用样本自己的摘要替换 POI 默认模板摘要。
            payload = cfb.summary_information(title=title, subject=TEST_MARKER)
        streams.append((entry.path, payload))
    if wps:
        def ansi(value: str) -> bytes:
            encoded = value.encode("ascii") + b"\0"
            return u32(len(encoded)) + encoded

        user_type, prog_id = wps
        comp_obj = (bytes.fromhex("0100feff030a0000ffffffff") + reader.root.clsid
                    + ansi(user_type) + ansi("MSOffice") + ansi(prog_id)
                    + bytes.fromhex("f439b271") + u32(0) * 3)
        streams.append((("\x01CompObj",), comp_obj))
    return cfb.build_cfb(streams, root_clsid=reader.root.clsid, storages=storages)


def der(tag: int, content: bytes) -> bytes:
    length = len(content)
    if length < 128:
        return bytes((tag, length)) + content
    encoded = length.to_bytes((length.bit_length() + 7) // 8, "big")
    return bytes((tag, 128 + len(encoded))) + encoded + content


def pkcs8(index: int, endpoint: str) -> bytes:
    seed = random.Random(f"clairmap/m1/pkcs8/{index}").randbytes(32)
    algorithm = der(0x30, der(6, bytes.fromhex("2b6570")))  # Ed25519
    label = (TEST_MARKER + TOPICS[index - 1]).encode("utf-16be")
    friendly_name = der(6, bytes.fromhex("2a864886f70d010914"))  # PKCS#9 friendlyName
    unstructured_name = der(6, bytes.fromhex("2a864886f70d010902"))
    names = [
        der(0x30, friendly_name + der(0x31, der(0x1e, label))),
        der(0x30, unstructured_name + der(0x31, der(0x16, endpoint.encode("ascii")))),
    ]
    attributes = der(0xA0, b"".join(sorted(names)))
    return der(0x30, der(2, b"\0") + algorithm + der(4, der(4, seed)) + attributes)


def evtx(index: int, topic: str, endpoint: str) -> bytes:
    # 直接 BinXML 元素使用块内名字偏移。名字在首次引用的位置紧随指针。
    record_offset = 512
    payload = bytearray(b"\x0f\x01\x01\0")

    def open_element(name: str) -> int:
        at = len(payload)
        encoded = utf16(name)
        name_hash = 0
        for ch in name:
            name_hash = (name_hash * 65599 + ord(ch)) & 65535
        name_offset = record_offset + 24 + at + 9
        payload.extend(b"\x01" + struct.pack("<II", 0, name_offset))
        payload.extend(struct.pack("<IHH", 0, name_hash, len(encoded) // 2) + encoded + b"\0\0")
        payload.append(2)
        return at

    def close_element(at: int) -> None:
        payload.append(4)
        struct.pack_into("<I", payload, at + 1, len(payload) - at - 5)

    def leaf(name: str, value: str) -> None:
        at = open_element(name)
        encoded = utf16(value)
        payload.extend(b"\x05\x01" + struct.pack("<H", len(encoded) // 2) + encoded)
        close_element(at)

    event = open_element("Event")
    system = open_element("System")
    leaf("EventID", str(8100 + index))
    leaf("Channel", "Lanchuan-Fixture")
    leaf("Computer", endpoint)
    close_element(system)
    data = open_element("EventData")
    leaf("Data", topic + " " + TEST_MARKER)
    close_element(data)
    close_element(event)
    payload.append(0)
    payload.extend(bytes((-len(payload) - 28) % 8))
    size = 28 + len(payload)
    filetime = 134405568000000000 + index * 10_000_000
    record = struct.pack("<IIQQ", 0x2A2A, size, 1, filetime) + payload + u32(size)

    chunk = bytearray(65536)
    struct.pack_into("<8s4Q4I", chunk, 0, b"ElfChnk\0", 1, 1, 1, 1,
                     128, record_offset, record_offset + size, zlib.crc32(record))
    chunk[record_offset:record_offset + size] = record
    struct.pack_into("<I", chunk, 124, zlib.crc32(chunk[:120] + chunk[128:record_offset]))
    header = bytearray(4096)
    struct.pack_into("<8s3QI4H", header, 0, b"ElfFile\0", 0, 0, 2, 128, 1, 3, 4096, 1)
    struct.pack_into("<I", header, 124, zlib.crc32(header[:120]))
    return bytes(header + chunk)


def generate(root: Path, office: Path) -> None:
    manifest = Manifest("finance-bank", root=root,
                        generator="testdata/generators/m1_parse_formats.py")

    def add(filename: str, payload: bytes, category: str, scenario: str,
            hostname: str | None = None) -> None:
        planted = ([{"type": "domain", "value": hostname, "where": "虚构资产登记"}]
                   if hostname else [])
        manifest.add(filename, payload, format=filename.rsplit(".", 1)[1],
                     appendix_b=category, scenario=scenario, planted=planted)

    for index, topic in enumerate(TOPICS, 1):
        host = f"sheet-{index}.lanchuan.example"
        add(f"workbook-{index}.xlsb", xlsb(topic, host), "Office 新格式", topic + "工作簿", host)
        add(f"slides-{index}.ppt", office_cfb((office / f"slides-{index}.ppt").read_bytes(), topic + "交接提纲"),
            "Office 老格式与 WPS", topic + "交接提纲", f"slides-{index}.lanchuan.example")

        host = f"handover-{index}.lanchuan.example"
        document = worddoc.word_doc(paragraphs=[topic + "交接单", f"资源登记：{host}"])
        add(f"handover-{index}.wps", office_cfb(document.data, topic + "交接单", ("WPS Office Document", "WPS.Document.6")),
            "Office 老格式与 WPS", topic + "交接单", host)
        review = (office / f"dps-source-{index}.ppt").read_bytes()
        add(f"review-{index}.dps", office_cfb(review, topic + "复核记录", ("WPS Office Presentation", "WPP.Presentation.6")),
            "Office 老格式与 WPS", topic + "复核记录", f"review-{index}.lanchuan.example")

        host = f"events-{index}.lanchuan.example"
        add(f"event-{index}.evtx", evtx(index, topic, host),
            "Windows 日志与注册表", topic + "的合成事件记录", host)
        add(f"catalog-{index}.mdb", (office / f"catalog-{index}.mdb").read_bytes(),
            "只识别不解析", topic + "的 Access 归档索引", f"catalog-{index}.lanchuan.example")
        host = f"signing-{index}.lanchuan.example"
        add(f"signing-{index}.p8", pkcs8(index, host), "密钥与证书", topic + "的虚构 Ed25519 密钥", host)

    manifest.write()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--office-dir", type=Path, required=True)
    parser.add_argument("--out", type=Path, default=TESTDATA / "parse-samples" / "finance-bank")
    args = parser.parse_args()
    generate(args.out, args.office_dir)
